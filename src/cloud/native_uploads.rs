//! Android: the uploads of recordings that are files. The app's Kotlin side does
//! them (`DriveUploadsPlugin.kt`), because Android stops the page some time after
//! the user leaves the app. The page
//!
//! - gives it each recording ([`add`]), and keeps the recording in the stored
//!   queue until the native side has it ([`hand_over`]),
//! - gives it the Drive folder ([`give_folder`]), which only the page looks up and
//!   makes,
//! - asks for its state while the page is visible ([`poll`]), which
//!   `recordings::publish` shows.
//!
//! Elsewhere [`on`] is false, and nothing here does anything.

use super::drive::DriveError;
use super::google_auth::{self, Provider};
use super::recordings::{self, DriveCopy, Queued};
use super::rules::upload::{Entry, Source, Stopped};
use super::{drive_library, sync};
use crate::audio::live_recording::shared_handle;
use crate::tauri_bridge::tauri_invoke_typed;
use futures_channel::oneshot;
use oversample_ipc::plugins::*;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::Serialize;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

/// Ask for the state this often.
const POLL_MS: i32 = 1_000;
/// Drive is asked for another folder, or again for the account, at most this
/// often.
const ASK_AGAIN_MS: f64 = 30_000.0;

#[derive(Default)]
struct Native {
    /// The recordings that the native side does not have yet, oldest first.
    unconfirmed: Vec<Entry>,
    handing_over: bool,
    /// What the native side answered last.
    state: DriveUploadsState,
    polling: bool,
    /// The native side had these files in its queue already: its ids, by the
    /// page's.
    same: HashMap<String, String>,
    /// Cancelled, but the native side has not answered yet.
    cancelled: HashSet<String>,
    /// The user was told that these stopped, but the native side does not know
    /// that yet.
    told: HashSet<String>,
    /// The folder was looked up for the native side in this session.
    folder_asked: bool,
    /// When it was looked up because the native side needs another one.
    folder_again_ms: f64,
    /// The session in which the folder is being looked up now, or the native side
    /// is being told.
    giving_folder: Option<u64>,
    /// The native side was given the folder that `sync` remembers.
    folder_given: bool,
    /// [`sync::check_sign_in`] was called since the page became visible, and Drive
    /// could be reached.
    sign_in_checked: bool,
    /// When it was called.
    sign_in_asked_ms: f64,
}

thread_local! {
    static NATIVE: RefCell<Native> = RefCell::new(Native::default());
    /// Ends with the last turn.
    static LAST_TURN: RefCell<Option<oneshot::Receiver<()>>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Native) -> R) -> R {
    NATIVE.with(|n| f(&mut n.borrow_mut()))
}

pub(super) fn on() -> bool {
    google_auth::provider() == Provider::Android
}

// ── Calls ───────────────────────────────────────────────────────────────

/// Held during a call to the native side.
pub(super) struct Turn {
    _ended: oneshot::Sender<()>,
}

/// Waits until the earlier calls have been answered, so that a `remove` can't
/// overtake its `add`. The place in the queue is taken at the call, before the
/// future runs.
pub(super) fn turn() -> impl Future<Output = Turn> + 'static {
    let (ended, last) = oneshot::channel();
    let before = LAST_TURN.with(|t| t.replace(Some(last)));
    async move {
        if let Some(before) = before {
            // Also ends when that turn is dropped.
            let _ = before.await;
        }
        Turn { _ended: ended }
    }
}

/// Android: wait until the calls made so far have been answered.
pub(super) async fn earlier_calls() {
    if on() {
        drop(turn().await);
    }
}

/// Call `command`, in the turn that the caller holds.
async fn call<R: DeserializeOwned>(command: &str, args: &impl Serialize) -> Result<R, String> {
    let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
    let args = args.serialize(&serializer).map_err(|e| e.to_string())?;
    tauri_invoke_typed(&format!("plugin:drive-uploads|{command}"), &args).await
}

/// Call `command`, whose answer has nothing to read. Returns whether it worked.
async fn tell(command: &str, args: &impl Serialize) -> bool {
    let turn = turn().await;
    let answer = call::<IgnoredAny>(command, args).await;
    drop(turn);
    if let Err(e) = &answer {
        log::warn!("Uploads to Google Drive: {command} failed: {e}");
    }
    answer.is_ok()
}

#[derive(Serialize)]
struct NoArgs {}

// ── The start, and the page's own list ──────────────────────────────────

/// The page starts. `stored`: the queue from storage. Its recordings were not
/// handed over, or the answer never came, or an older version of the app was to
/// upload them from the page.
pub(super) fn start(mut stored: Vec<Entry>) {
    for e in &mut stored {
        // The native side starts sessions of its own.
        e.session = None;
    }
    with(|n| n.unconfirmed = stored);
    recordings::store();
    when_visible(|| {
        with(|n| {
            n.sign_in_checked = false;
            n.sign_in_asked_ms = 0.0;
        });
        spawn_local(async {
            hand_over().await;
            refresh().await;
            poll();
        });
    });
    spawn_local(async {
        hand_over().await;
        allow_mobile_data(recordings::mobile_data_allowed());
        refresh().await;
        if any() {
            // Stopped uploads get another try at each start.
            retry();
            // The sign-in can have failed before the native entries were known.
            recordings::wake();
        }
    });
}

fn when_visible(f: impl Fn() + 'static) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let on_change = Closure::<dyn Fn()>::new(move || {
        if visible() {
            f();
        }
    });
    let _ = document
        .add_event_listener_with_callback("visibilitychange", on_change.as_ref().unchecked_ref());
    on_change.forget();
}

fn visible() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| !d.hidden())
}

/// The recordings that have to stay in the stored queue.
pub(super) fn unconfirmed() -> Vec<Entry> {
    with(|n| n.unconfirmed.clone())
}

/// Whether recordings wait or are uploaded.
pub(super) fn any() -> bool {
    with(|n| !n.unconfirmed.is_empty() || !n.state.entries.is_empty())
}

/// [`any`], but only for `account`.
pub(super) fn any_for(account: &str) -> bool {
    let its = |a: &str| a.is_empty() || a == account;
    with(|n| {
        n.unconfirmed.iter().any(|e| its(&e.account))
            || n.state.entries.iter().any(|e| its(&e.account))
    })
}

pub(super) fn has(id: &str) -> bool {
    with(|n| n.unconfirmed.iter().any(|e| e.id == id) || n.state.entries.iter().any(|e| e.id == id))
}

/// The native side's id of the recording that the page added as `id`.
pub(super) fn id_of(id: &str) -> String {
    with(|n| n.same.get(id).cloned()).unwrap_or_else(|| id.to_string())
}

/// The recordings that nobody knows the account of.
pub(super) fn without_account() -> Vec<String> {
    with(|n| {
        let page = n.unconfirmed.iter().map(|e| (&e.id, &e.account));
        let native = n.state.entries.iter().map(|e| (&e.id, &e.account));
        page.chain(native)
            .filter(|(_, account)| account.is_empty())
            .map(|(id, _)| id.clone())
            .collect()
    })
}

/// Leave `id` out of the page's lists.
pub(super) fn forget(id: &str) {
    with(|n| {
        n.unconfirmed.retain(|e| e.id != id);
        n.state.entries.retain(|e| e.id != id);
    });
}

/// The recordings for `recordings::publish`, oldest first.
pub(super) fn queued() -> Vec<Queued> {
    with(|n| {
        let common = |id: &str, name: &str, account: &str| Queued {
            id: id.to_string(),
            name: name.to_string(),
            account: account.to_string(),
            stopped: None,
            uploading: None,
            folder_missing: n.state.hold == DriveUploadsHold::FolderMissing,
            unreachable: n.state.unreachable,
        };
        let current = n.state.current.as_ref();
        let native = n.state.entries.iter().map(|e| Queued {
            stopped: e.stopped.map(stopped),
            uploading: current.filter(|c| c.id == e.id).map(|c| c.percent),
            ..common(&e.id, &e.name, &e.account)
        });
        let page = n.unconfirmed.iter();
        native
            .chain(page.map(|e| common(&e.id, &e.name, &e.account)))
            .collect()
    })
}

fn stopped(why: DriveUploadStop) -> Stopped {
    match why {
        DriveUploadStop::Full => Stopped::Full,
        DriveUploadStop::Refused => Stopped::Refused,
        DriveUploadStop::Unreadable => Stopped::Unreadable,
    }
}

// ── Giving recordings to the native side ────────────────────────────────

pub(super) fn add(entry: Entry) {
    with(|n| n.unconfirmed.push(entry));
    recordings::store();
    spawn_local(async {
        hand_over().await;
        poll();
    });
}

/// Give the native side the recordings that it does not have yet. One that it
/// does not take stays in the stored queue, and is given to it again when the
/// page becomes visible, at Retry, at a sign-in and at the next start.
async fn hand_over() {
    if with(|n| std::mem::replace(&mut n.handing_over, true)) {
        return;
    }
    let mut failed = HashSet::new();
    loop {
        let next = with(|n| {
            let mut waiting = n.unconfirmed.iter();
            waiting.find(|e| !failed.contains(&e.id)).cloned()
        });
        let Some(entry) = next else {
            break;
        };
        let sound = recordings::sound_of(&entry).await.map(|s| s.properties());
        let turn = turn().await;
        // As it is now: it can have been cancelled or moved meanwhile.
        let now = with(|n| n.unconfirmed.iter().find(|e| e.id == entry.id).cloned());
        let Some((entry, source)) = now.and_then(|e| native_source(&e).map(|s| (e, s))) else {
            failed.insert(entry.id);
            continue;
        };
        let [seconds, sample_rate] = match sound {
            Some(properties) => properties.map(|(_, text)| Some(text)),
            None => [None, None],
        };
        let args = DriveUploadAddArgs {
            id: entry.id.clone(),
            account: entry.account.clone(),
            name: entry.name.clone(),
            size: entry.size,
            source,
            queued_ms: entry.queued_ms,
            tried: entry.tried,
            seconds,
            sample_rate,
        };
        let answer = call::<DriveUploadAddResult>("add", &args).await;
        drop(turn);
        match answer {
            // Nobody is signed in, and the account is not known. The next sign-in
            // fills it in ([`signed_in`]).
            Ok(DriveUploadAddResult {
                result: DriveUploadAdded::Dropped,
                ..
            }) => {
                failed.insert(entry.id);
            }
            Ok(answer) => handed_over(entry, answer),
            Err(e) => {
                log::warn!("{} was not queued for Google Drive: {e}", entry.name);
                with(|n| {
                    // The native side can have it in spite of the error.
                    if let Some(e) = n.unconfirmed.iter_mut().find(|e| e.id == entry.id) {
                        e.tried = true;
                    }
                });
                failed.insert(entry.id);
            }
        }
    }
    with(|n| n.handing_over = false);
}

fn native_source(entry: &Entry) -> Option<DriveUploadSource> {
    match &entry.source {
        Source::Path { path } => Some(DriveUploadSource::Path { path: path.clone() }),
        Source::Shared { uri } => Some(DriveUploadSource::Shared { uri: uri.clone() }),
        Source::Memory => None,
    }
}

/// The native side has answered that `entry` is in its hands.
fn handed_over(entry: Entry, answer: DriveUploadAddResult) {
    let waiting = with(|n| {
        let before = n.unconfirmed.len();
        n.unconfirmed.retain(|e| e.id != entry.id);
        before != n.unconfirmed.len()
    });
    if answer.id != entry.id {
        with(|n| n.same.insert(entry.id.clone(), answer.id.clone()));
        recordings::is_same_upload(&entry.id, &answer.id);
    }
    match answer.result {
        // The next state says where it is in Drive.
        DriveUploadAdded::Done | DriveUploadAdded::Dropped => {}
        // In the list until the next state. Cancelled meanwhile: not any more.
        DriveUploadAdded::Added | DriveUploadAdded::Queued => {
            if waiting && !has(&answer.id) {
                with(|n| {
                    n.state.entries.push(DriveUploadEntry {
                        id: answer.id,
                        name: entry.name,
                        account: entry.account,
                        stopped: None,
                        news: false,
                    });
                });
            }
        }
    }
    recordings::store();
    recordings::publish();
}

/// The recording `name` was moved from the app's own folder to `uri` in shared
/// storage. Returns when the native side knows it.
pub(crate) async fn moved(name: &str, uri: &str) {
    if !on() {
        return;
    }
    let source = recordings::source_of(&shared_handle(uri.to_string()));
    let is_it = |e: &Entry| match &e.source {
        Source::Path { path } => path.rsplit('/').next() == Some(name),
        _ => false,
    };
    with(|n| {
        let entry = n.unconfirmed.iter_mut().find(|e| is_it(e));
        if let Some((e, source)) = entry.zip(source) {
            e.source = source;
        }
    });
    recordings::store();
    let args = DriveUploadMovedArgs {
        name: name.to_string(),
        uri: uri.to_string(),
    };
    tell("moved", &args).await;
}

// ── The user's choices ──────────────────────────────────────────────────

/// Take `id` out of the queue. A copy that Drive has by then goes to its trash.
pub(super) fn cancel(id: String) {
    let name = queued().into_iter().find(|q| q.id == id).map(|q| q.name);
    with(|n| n.cancelled.insert(id.clone()));
    forget(&id);
    recordings::store();
    recordings::publish();
    spawn_local(async move {
        let turn = turn().await;
        // The answer to its `add` can have given it another id.
        let args = DriveUploadRemoveArgs { id: id_of(&id) };
        let answer = call::<DriveUploadRemoveResult>("remove", &args).await;
        drop(turn);
        with(|n| n.cancelled.remove(&id));
        match answer {
            Ok(answer) => {
                recordings::remove(&args.id);
                recordings::publish();
                if answer.may_be_in_drive {
                    recordings::discard(args.id, None);
                }
            }
            Err(e) => {
                log::warn!("An upload to Google Drive could not be cancelled: {e}");
                recordings::tell_not_cancelled(&name.unwrap_or_default());
                // It is still in the queue: show it again.
                refresh().await;
                poll();
            }
        }
    });
}

/// Upload the stopped recordings, and don't wait for the next try.
pub(super) fn retry() {
    if !any() {
        return;
    }
    with(|n| {
        for e in &mut n.state.entries {
            e.stopped = None;
        }
        n.state.unreachable = false;
    });
    spawn_local(async {
        hand_over().await;
        tell("retry", &NoArgs {}).await;
        refresh().await;
        poll();
    });
}

pub(super) fn allow_mobile_data(allowed: bool) {
    configure(DriveUploadsConfigureArgs {
        mobile_data: Some(allowed),
        ..Default::default()
    });
}

fn configure(args: DriveUploadsConfigureArgs) {
    if on() {
        spawn_local(async move {
            tell("configure", &args).await;
        });
    }
}

// ── The session and the folder ──────────────────────────────────────────

/// The session is for `account`. Returns whether that was not known for some of
/// the page's recordings.
pub(super) fn signed_in(account: &str) -> bool {
    let filled = with(|n| {
        let mut filled = false;
        for e in n.unconfirmed.iter_mut().filter(|e| e.account.is_empty()) {
            e.account = account.to_string();
            filled = true;
        }
        filled
    });
    if filled {
        spawn_local(async {
            hand_over().await;
            poll();
        });
    }
    filled
}

/// The session ended. The native side has stopped its uploads.
pub(super) fn session_ended() {
    with(|n| {
        n.state.current = None;
        n.folder_asked = false;
        n.folder_given = false;
    });
}

/// Drive shows the "Oversample" folder, or there is none yet.
pub(super) fn folder_checked() {
    with(|n| {
        n.folder_asked = false;
        n.folder_again_ms = 0.0;
    });
    give_folder();
}

/// Drive does not show the "Oversample" folder any more. The native side
/// uploads nothing until it is given a folder.
pub(super) fn folder_missing() {
    configure(DriveUploadsConfigureArgs {
        folder_missing: Some(true),
        ..Default::default()
    });
}

/// Give the native side the folder for recordings, if there is a use for it: once
/// in a session, and when the native side needs another one.
pub(super) fn give_folder() {
    if !on() {
        return;
    }
    let Some(account) = recordings::account_for_folder() else {
        return;
    };
    let now = js_sys::Date::now();
    let gen = sync::generation();
    let needed = with(|n| n.state.hold == DriveUploadsHold::FolderNeeded);
    let look = with(|n| {
        if n.giving_folder == Some(gen) {
            // The native side said that it needs one before it got this one.
            false
        } else if needed {
            now - n.folder_again_ms > ASK_AGAIN_MS
        } else {
            !n.folder_asked
        }
    });
    if !look {
        return;
    }
    with(|n| {
        n.folder_asked = true;
        n.giving_folder = Some(gen);
        if needed {
            n.folder_again_ms = now;
        }
    });
    // Drive does not have the one that the native side was given. One that it was
    // not given can be too new for Drive's search, which would make a second one.
    if needed && with(|n| std::mem::take(&mut n.folder_given)) {
        sync::forget_folders();
    }
    spawn_local(async move {
        let given = look_up_folder(gen, account).await;
        with(|n| {
            if n.giving_folder != Some(gen) {
                return;
            }
            n.giving_folder = None;
            if given {
                n.folder_given = true;
                // As the native side did.
                if n.state.hold != DriveUploadsHold::NeedsSignIn {
                    n.state.hold = DriveUploadsHold::None;
                }
            }
        });
    });
}

/// Returns whether the native side has been given the folder.
async fn look_up_folder(gen: u64, account: String) -> bool {
    let folder = match sync::recordings_folder().await {
        Ok(folder) => folder,
        Err(e) => {
            if e == DriveError::Unreachable && sync::alive(gen) {
                recordings::folder_unreachable();
            }
            sync::on_error(gen, e);
            return false;
        }
    };
    if !sync::alive(gen) || sync::uploads_held() {
        return false;
    }
    let args = DriveUploadsConfigureArgs {
        account: Some(account),
        folder_id: Some(folder),
        ..Default::default()
    };
    tell("configure", &args).await
}

/// Drive could not be reached for [`sync::check_sign_in`].
pub(super) fn sign_in_unknown() {
    with(|n| n.sign_in_checked = false);
}

// ── The state ───────────────────────────────────────────────────────────

/// Ask for the state every second, as long as the page is visible and there are
/// recordings.
fn poll() {
    if !visible() || !any() || with(|n| std::mem::replace(&mut n.polling, true)) {
        return;
    }
    spawn_local(async {
        while visible() && any() {
            refresh().await;
            crate::web_util::sleep_ms(POLL_MS).await;
        }
        with(|n| n.polling = false);
    });
}

async fn refresh() {
    let turn = turn().await;
    let answer = call::<DriveUploadsState>("state", &NoArgs {}).await;
    drop(turn);
    match answer {
        Ok(state) => take(state),
        Err(e) => log::warn!("The state of the uploads to Google Drive is not known: {e}"),
    }
}

/// The native side's state is `new`.
fn take(mut new: DriveUploadsState) {
    let confirmed = with(|n| {
        new.entries.retain(|e| !n.cancelled.contains(&e.id));
        new.done.retain(|d| !n.cancelled.contains(&d.id));
        let known = |id: &str| {
            new.entries.iter().any(|e| e.id == id) || new.done.iter().any(|d| d.id == id)
        };
        let before = n.unconfirmed.len();
        n.unconfirmed.retain(|e| !known(&e.id));
        before != n.unconfirmed.len()
    });
    if confirmed {
        recordings::store();
    }
    let done = std::mem::take(&mut new.done);
    let news: Vec<DriveUploadEntry> = new.entries.iter().filter(|e| e.news).cloned().collect();
    let hold = new.hold;
    with(|n| n.state = new);

    let mut seen: Vec<String> = news.iter().map(|e| e.id.clone()).collect();
    tell_user(&news);
    for d in done {
        seen.push(d.id.clone());
        if let Some(state) = recordings::state() {
            drive_library::uploaded_with_id(state, d.drive_id.clone());
        }
        let copy = DriveCopy {
            id: d.drive_id,
            link: d.link,
        };
        recordings::uploaded(&d.id, copy);
    }
    recordings::publish();
    if !seen.is_empty() {
        spawn_local(async move {
            let args = DriveUploadsSeenArgs { ids: seen };
            if tell("seen", &args).await {
                with(|n| n.told.retain(|id| !args.ids.contains(id)));
            }
        });
    }

    give_folder();
    if hold == DriveUploadsHold::NeedsSignIn && recordings::account().is_some() {
        let now = js_sys::Date::now();
        let ask = with(|n| !n.sign_in_checked && now - n.sign_in_asked_ms > ASK_AGAIN_MS);
        if ask {
            with(|n| {
                n.sign_in_checked = true;
                n.sign_in_asked_ms = now;
            });
            sync::check_sign_in();
        }
    }
}

/// Say why the uploads in `news` stopped, those that stopped because Drive is
/// full in one message.
fn tell_user(news: &[DriveUploadEntry]) {
    let new: Vec<(&str, Stopped)> = news
        .iter()
        .filter(|e| with(|n| n.told.insert(e.id.clone())))
        .filter_map(|e| Some((e.name.as_str(), stopped(e.stopped?))))
        .collect();
    let (full, others): (Vec<_>, Vec<_>) = new.into_iter().partition(|(_, w)| *w == Stopped::Full);
    if let Some((name, why)) = full.first() {
        recordings::tell_stopped(name, *why, full.len());
    }
    for (name, why) in others {
        recordings::tell_stopped(name, why, 1);
    }
}
