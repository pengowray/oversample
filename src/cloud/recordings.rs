//! Uploads recordings made in the app to the "recordings" folder of the
//! user's Google Drive, in the browser and in the apps.
//!
//! - [`turn_on`] and [`turn_off`]: the user's choice that new recordings go to
//!   Google Drive (`crate::record_to`). It is kept with the account it was made for, so that a recording
//!   made offline, or after the sign-in ended, goes to the right Drive.
//! - [`saved`] and [`made_in_memory`] put a finished recording in the queue. The
//!   apps keep the queue of saved files, and go on with it at their next start.
//!   A recording that is only in memory waits as long as its entry in the file
//!   list is there.
//! - [`run`] uploads one recording at a time, the oldest first, in parts
//!   (`rules::upload`). It is started by [`wake`], and ends when nothing can be
//!   uploaded.
//! - On Android, `native_uploads` has the recordings that are files. [`run`]
//!   uploads only those in memory there.
//!
//! The queue does not depend on the choice: turning it off keeps new recordings
//! out, and those in the queue still go up.

use super::drive::{self, DriveError, DriveFile};
use super::http::{Body, NoResponse};
use super::rules::upload::{self as rules, Entry, PartReply, Session, Source, Stopped};
use super::{drive_library, google_auth, native_uploads, sync};
use crate::audio::long_recovery::{self, DriveNote};
use crate::audio::streaming_source::FileHandle;
use crate::file_status::FileStatus;
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// The user's choice, as it is stored. Nothing stored: off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Choice {
    /// The Google account's id (`permissionId`). Empty: the account that is
    /// signed in, whose id is not known yet ([`Entry::account`] too).
    account: String,
    /// The user signed out. The choice is on again after signing in to the
    /// same account.
    #[serde(default)]
    signed_out: bool,
}

/// How far a recording's Drive copy is.
#[derive(Clone, Debug, PartialEq)]
pub enum CopyState {
    Waiting,
    /// Uploads wait for Wi-Fi ([`mobile_data_allowed`]).
    WaitingForWifi,
    WaitingForSignIn,
    /// It waits for an account that is not the one signed in.
    OtherAccount,
    /// Percent.
    Uploading(u8),
    /// Drive does not show its "Oversample" folder any more
    /// (`sync::uploads_held`).
    FolderMissing,
    /// The last try failed, and there will be another one.
    Unreachable,
    /// Until the user presses Retry.
    Stopped(Stopped),
    Saved(DriveCopy),
}

/// A recording's file in Google Drive.
#[derive(Clone, Debug, PartialEq)]
pub struct DriveCopy {
    /// Its id in Drive.
    pub id: String,
    /// Opens it in Google Drive.
    pub link: Option<String>,
}

impl From<DriveFile> for DriveCopy {
    fn from(file: DriveFile) -> Self {
        DriveCopy {
            id: file.id,
            link: file.web_view_link,
        }
    }
}

/// A recording in the queue, for the UI.
#[derive(Clone, Debug, PartialEq)]
pub struct Upload {
    pub id: String,
    pub name: String,
    /// Its entry in the file list, when it has one.
    pub file_id: Option<u64>,
    pub state: CopyState,
}

/// A recording that is only in this page ([`Source::Memory`]).
struct InPage {
    file: web_sys::File,
    /// Another tab can have it, and upload it ([`hold`]).
    elsewhere: bool,
    /// Another tab can have uploaded it: Drive is asked before more is sent.
    ask_first: bool,
    /// It was brought back without some of its sound. A file that an earlier page uploaded
    /// has all of it.
    lacks_sound: bool,
}

#[derive(Default)]
struct Queue {
    state: Option<AppState>,
    choice: Option<Choice>,
    /// The next sign-in turns the choice on.
    turn_on_at_sign_in: bool,
    /// How many times the user has signed out.
    sign_outs: u32,
    /// The signed-in account.
    account: Option<String>,
    /// Drive showed the "Oversample" folder, or there is none yet
    /// (`sync::uploads_held`).
    folder_checked: bool,
    /// Drive could not be reached to ask for the account or to look for the
    /// folder.
    start_failed: bool,
    /// The recordings of the last run are recovered (`crate::recovered`), which
    /// can move files of the queue.
    recovered: bool,
    /// On Android only recordings in memory (`native_uploads`).
    entries: Vec<Entry>,
    /// The ids that this run of the app has read from the stored queue or
    /// written to it (see [`store`]).
    stored: HashSet<String>,
    /// The entries that are only in memory ([`Source::Memory`]).
    memory: HashMap<String, InPage>,
    /// Ids in the file list, by entry.
    files: HashMap<String, u64>,
    /// The Drive files of uploads that ended before their entry was in the file
    /// list.
    early: HashMap<String, DriveCopy>,
    /// What is uploaded now, and the percentage.
    current: Option<(String, u8)>,
    /// Stops the part that is being sent.
    abort: Option<web_sys::AbortController>,
    /// The entry of the upload session, and how much Drive has of it.
    held: Option<(String, u64)>,
    running: bool,
    /// Tries in a row that failed.
    tries: u32,
    /// Times in a row that the current session did not answer although Drive
    /// can be reached.
    silent: u32,
    /// Times in a row that a recording's file could not be read.
    unreadable: u32,
    /// Ends the wait between two tries.
    end_wait: Option<js_sys::Function>,
}

thread_local! {
    static QUEUE: RefCell<Queue> = RefCell::new(Queue::default());
}

fn with<R>(f: impl FnOnce(&mut Queue) -> R) -> R {
    QUEUE.with(|q| f(&mut q.borrow_mut()))
}

// ── The choice ──────────────────────────────────────────────────────────

/// Called by `sync::init`, before it asks for the sign-in.
pub(super) fn init(state: AppState) {
    let choice = settings::get_raw(keys::DRIVE_RECORDINGS)
        .and_then(|text| serde_json::from_str::<Choice>(&text).ok());
    let mut entries = stored_entries();
    for e in &mut entries {
        // Another window of the desktop app can have uploaded it by now.
        e.tried = true;
    }
    with(|q| {
        q.state = Some(state);
        q.choice = choice;
        q.stored = entries.iter().map(|e| e.id.clone()).collect();
        q.recovered = !state.is_tauri;
    });
    if native_uploads::on() {
        native_uploads::start(entries);
    } else {
        with(|q| q.entries = entries);
    }
    publish_choice();
    publish();
    watch_network(state);
    // A recording that is only in memory is gone with its entry in the list.
    Effect::new(move |_| {
        let ids: Vec<u64> = state
            .library
            .files()
            .with(|files| files.iter().map(|f| f.id).collect());
        forget_closed(&ids);
    });
}

fn choose(choice: Option<Choice>) {
    match &choice {
        Some(c) => {
            if let Ok(text) = serde_json::to_string(c) {
                settings::set_raw(keys::DRIVE_RECORDINGS, &text);
            }
        }
        None => settings::remove_raw(keys::DRIVE_RECORDINGS),
    }
    with(|q| q.choice = choice);
    publish_choice();
}

pub(super) fn state() -> Option<AppState> {
    with(|q| q.state)
}

/// The signed-in account, once Drive has said which it is.
pub(super) fn account() -> Option<String> {
    with(|q| q.account.clone())
}

/// The signed-in account, if it needs the folder for recordings, and Drive can
/// be asked for it.
pub(super) fn account_for_folder() -> Option<String> {
    let account = account().filter(|_| with(|q| q.folder_checked) && !sync::uploads_held())?;
    (chosen_account().is_some() || native_uploads::any_for(&account)).then_some(account)
}

/// The account that new recordings go to; `None` when they are not uploaded.
fn chosen_account() -> Option<String> {
    with(|q| {
        let choice = q.choice.as_ref().filter(|c| !c.signed_out)?;
        let same = q.account.as_ref().is_none_or(|a| *a == choice.account);
        same.then(|| choice.account.clone())
    })
}

/// Whether a recording goes to Drive, and to which account: the choice at the
/// moment it stopped.
#[derive(Clone, Debug)]
pub(crate) struct ForDrive {
    /// Empty: not known yet which account is signed in.
    account: Option<String>,
    sign_outs: u32,
    earlier: Option<Earlier>,
}

/// The upload that an earlier page began, and can have ended.
#[derive(Clone, Debug)]
struct Earlier {
    id: String,
    /// This page has all of the recording's sound, as the earlier page had.
    whole: bool,
}

pub(crate) fn choice_now() -> ForDrive {
    ForDrive {
        account: chosen_account(),
        sign_outs: with(|q| q.sign_outs),
        earlier: None,
    }
}

impl ForDrive {
    /// To `account`, or to no Drive.
    pub(crate) fn to(account: Option<String>) -> Self {
        ForDrive {
            account,
            ..choice_now()
        }
    }

    /// To `account`, where an earlier page began to upload it with the id `upload`.
    /// `whole`: none of its sound is missing now.
    pub(crate) fn again(account: Option<String>, upload: Option<String>, whole: bool) -> Self {
        ForDrive {
            earlier: upload.map(|id| Earlier { id, whole }),
            ..Self::to(account)
        }
    }

    /// Whether the upload can go on without the user, as far as is known.
    pub(crate) fn can_start(&self) -> bool {
        let Some(to) = &self.account else {
            return false;
        };
        with(|q| match (&q.account, &q.choice) {
            _ if to.is_empty() => true,
            (Some(account), _) => account == to,
            (None, Some(choice)) => {
                !choice.signed_out && (choice.account.is_empty() || choice.account == *to)
            }
            (None, None) => true,
        })
    }

    /// The account the recording goes to; `None` when it is not uploaded.
    pub(crate) fn account(&self) -> Option<String> {
        let chosen = self.account.clone()?;
        if !chosen.is_empty() {
            return Some(chosen);
        }
        // After a sign-out nobody knows which account it was (`remove_without_account`).
        let same = with(|q| q.sign_outs) == self.sign_outs;
        same.then(|| account().unwrap_or_default())
    }
}

fn publish_choice() {
    let on = chosen_account().is_some();
    if let Some(state) = with(|q| q.state) {
        if state.drive.save_recordings().get_untracked() != on {
            state.drive.save_recordings().set(on);
        }
    }
}

/// Upload the recordings made from now on. Signed out, this opens Google's
/// sign-in first, so call it from a click handler.
pub fn turn_on(state: AppState) {
    if let Some(account) = account() {
        choose(Some(Choice {
            account,
            signed_out: false,
        }));
        native_uploads::give_folder();
        return;
    }
    if state.drive.signed_in().get_untracked() {
        // Drive has not said yet which account it is. The choice stays with the
        // account it was made for.
        let before = with(|q| q.choice.clone()).filter(|c| !c.signed_out);
        choose(Some(Choice {
            account: before.map(|c| c.account).unwrap_or_default(),
            signed_out: false,
        }));
        sync::retry();
        return;
    }
    sync::sign_in(state);
    // After `sign_in`, which clears it.
    with(|q| q.turn_on_at_sign_in = true);
}

pub fn turn_off() {
    with(|q| q.turn_on_at_sign_in = false);
    choose(None);
}

/// Waiting for a sign-in that will turn the choice on.
pub(crate) fn forget_turn_on() {
    with(|q| q.turn_on_at_sign_in = false);
}

/// Whether recordings go to Drive, or wait for it.
pub(super) fn wanted() -> bool {
    chosen_account().is_some() || has_uploads()
}

fn has_uploads() -> bool {
    with(|q| !q.entries.is_empty()) || native_uploads::any()
}

/// Whether uploads wait for Wi-Fi on this device is known, so that the choice
/// can be offered: Android says what the connection is, other systems don't.
pub fn knows_network() -> bool {
    connection_type().is_some()
}

pub fn mobile_data_allowed() -> bool {
    settings::get_bool(keys::DRIVE_MOBILE_DATA, false)
}

pub fn allow_mobile_data(on: bool) {
    settings::set_bool(keys::DRIVE_MOBILE_DATA, on);
    native_uploads::allow_mobile_data(on);
    publish();
    wake();
}

// ── The connection ──────────────────────────────────────────────────────

fn connection() -> Option<JsValue> {
    let navigator = web_sys::window()?.navigator();
    let connection = js_sys::Reflect::get(&navigator, &"connection".into()).ok()?;
    connection.is_object().then_some(connection)
}

/// "wifi", "cellular" and so on, where the browser says.
fn connection_type() -> Option<String> {
    js_sys::Reflect::get(&connection()?, &"type".into())
        .ok()?
        .as_string()
}

fn waits_for_wifi() -> bool {
    !mobile_data_allowed() && connection_type().as_deref() == Some("cellular")
}

fn watch_network(state: AppState) {
    let Some(target) = connection().and_then(|c| c.dyn_into::<web_sys::EventTarget>().ok()) else {
        return;
    };
    state.drive.network_known().set(knows_network());
    let on_change = Closure::<dyn Fn()>::new(move || {
        if knows_network() {
            state.drive.network_known().set(true);
        }
        publish();
        wake();
    });
    let _ = target.add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref());
    on_change.forget();
}

// ── The queue ───────────────────────────────────────────────────────────

fn stored_entries() -> Vec<Entry> {
    settings::get_raw(keys::DRIVE_RECORDING_QUEUE)
        .and_then(|text| {
            serde_json::from_str(&text)
                .map_err(|e| log::warn!("The queue of recordings for Drive can't be read: {e}"))
                .ok()
        })
        .unwrap_or_default()
}

/// Write the queue to storage. Entries in memory only are left out. The desktop
/// app can be open twice, so entries of the other window are kept. On Android
/// these are the recordings that `native_uploads` has not handed over.
pub(super) fn store() {
    let stored = stored_entries();
    let mut mine = native_uploads::unconfirmed();
    let kept = with(|q| {
        let saved = q.entries.iter().filter(|e| e.source != Source::Memory);
        mine.extend(saved.cloned());
        q.stored.extend(mine.iter().map(|e| e.id.clone()));
        rules::merge_stored(mine, stored, &q.stored)
    });
    if kept.is_empty() {
        settings::remove_raw(keys::DRIVE_RECORDING_QUEUE);
    } else if let Ok(text) = serde_json::to_string(&kept) {
        settings::set_raw(keys::DRIVE_RECORDING_QUEUE, &text);
    }
}

/// A recording in the queue of this page or of `native_uploads`: what
/// [`copy_state`] depends on.
pub(super) struct Queued {
    pub id: String,
    pub name: String,
    /// Empty: the signed-in account.
    pub account: String,
    pub stopped: Option<Stopped>,
    /// It is uploaded now: percent.
    pub uploading: Option<u8>,
    pub folder_missing: bool,
    pub unreachable: bool,
}

fn copy_state(e: &Queued, account: Option<&str>, signed_in: bool, wifi: bool) -> CopyState {
    // First: a retry does nothing for it, and this account's Drive can have space.
    if signed_in && !e.account.is_empty() && account.is_some_and(|a| a != e.account) {
        return CopyState::OtherAccount;
    }
    if let Some(why) = e.stopped {
        return CopyState::Stopped(why);
    }
    if let Some(percent) = e.uploading {
        return CopyState::Uploading(percent);
    }
    if !signed_in {
        CopyState::WaitingForSignIn
    } else if e.folder_missing {
        CopyState::FolderMissing
    } else if wifi {
        CopyState::WaitingForWifi
    } else if e.unreachable {
        CopyState::Unreachable
    } else {
        CopyState::Waiting
    }
}

/// Show the queue in the UI.
pub(super) fn publish() {
    let Some(state) = with(|q| q.state) else {
        return;
    };
    let signed_in = state.drive.signed_in().get_untracked();
    let (held, wifi) = (sync::uploads_held(), waits_for_wifi());
    let mut queued = native_uploads::queued();
    let list: Vec<Upload> = with(|q| {
        let failed = q.tries > 0 && q.unreadable == 0;
        queued.extend(q.entries.iter().filter(|e| !is_closing(q, &e.id)).map(|e| {
            let current = q.current.as_ref().filter(|(id, _)| *id == e.id);
            let elsewhere = q.memory.get(&e.id).is_some_and(|r| r.elsewhere);
            Queued {
                id: e.id.clone(),
                name: e.name.clone(),
                account: e.account.clone(),
                stopped: e.stopped,
                uploading: current.map(|(_, percent)| *percent),
                folder_missing: false,
                unreachable: failed && !elsewhere,
            }
        }));
        queued
            .into_iter()
            .map(|mut e| {
                e.folder_missing |= held;
                e.unreachable |= q.start_failed;
                Upload {
                    file_id: q.files.get(&e.id).copied(),
                    state: copy_state(&e, q.account.as_deref(), signed_in, wifi),
                    id: e.id,
                    name: e.name,
                }
            })
            .collect()
    });
    if state
        .drive
        .recording_uploads()
        .with_untracked(|l| *l != list)
    {
        state.drive.recording_uploads().set(list);
    }
}

/// How far the Drive copy of file `file_id` is; `None` when there is none.
/// Reactive.
pub fn copy_of(state: AppState, file_id: u64) -> Option<CopyState> {
    let queued = state.drive.recording_uploads().with(|list| {
        list.iter()
            .find(|u| u.file_id == Some(file_id))
            .map(|u| u.state.clone())
    });
    queued.or_else(|| {
        state
            .drive
            .recording_copies()
            .with(|copies| copies.get(&file_id).cloned())
            .map(CopyState::Saved)
    })
}

/// The queued upload of file `file_id`.
pub fn upload_of(state: AppState, file_id: u64) -> Option<String> {
    state.drive.recording_uploads().with_untracked(|list| {
        list.iter()
            .find(|u| u.file_id == Some(file_id))
            .map(|u| u.id.clone())
    })
}

fn add(account: String, name: &str, size: u64, source: Source) -> String {
    add_with_id(None, account, name, size, source)
}

/// `earlier`: the id of its upload in an earlier page.
fn add_with_id(
    earlier: Option<String>,
    account: String,
    name: &str,
    size: u64,
    source: Source,
) -> String {
    let known = with(|q| {
        q.entries
            .iter()
            .chain(&native_uploads::unconfirmed())
            .find(|e| e.source == source && source != Source::Memory)
            .map(|e| e.id.clone())
    });
    if let Some(id) = known {
        return id;
    }
    let tried = earlier.is_some();
    let id = earlier.unwrap_or_else(crate::annotations::generate_uuid);
    let entry = Entry {
        id: id.clone(),
        account,
        name: name.to_string(),
        size,
        source,
        queued_ms: js_sys::Date::now(),
        tried,
        session: None,
        unreadable_ms: None,
        stopped: None,
    };
    if native_uploads::on() && entry.source != Source::Memory {
        native_uploads::add(entry);
    } else {
        with(|q| q.entries.push(entry));
        store();
    }
    id
}

pub(super) fn source_of(handle: &FileHandle) -> Option<Source> {
    match handle {
        FileHandle::TauriPath(path) => Some(Source::Path { path: path.clone() }),
        FileHandle::MediaStoreUri(uri) => Some(Source::Shared { uri: uri.clone() }),
        FileHandle::WebFile(_) | FileHandle::Bytes(_) => None,
    }
}

/// The apps: recording `name` is saved in `handle`. Queues it if it goes to
/// Drive, and returns its upload, for [`shown_as`].
pub(crate) fn saved(to: &ForDrive, name: &str, size: u64, handle: &FileHandle) -> Option<String> {
    let account = to.account()?;
    if size <= crate::audio::wav::WRITE_HEADER_LEN as u64 {
        return None;
    }
    let id = add(account, name, size, source_of(handle)?);
    publish();
    wake();
    Some(id)
}

/// Entry `file_id` of the file list is the recording of `upload`.
pub(crate) fn shown_as(upload: Option<&str>, file_id: Option<u64>) {
    let (Some(upload), Some(file_id)) = (upload, file_id) else {
        return;
    };
    let upload = native_uploads::id_of(upload);
    if let Some(copy) = with(|q| q.early.remove(&upload)) {
        set_copy(file_id, copy);
        return;
    }
    if with(|q| !q.entries.iter().any(|e| e.id == upload)) && !native_uploads::has(&upload) {
        return;
    }
    with(|q| q.files.insert(upload, file_id));
    publish();
}

/// Upload `id` is the same as `queued`, which was in the queue before it.
pub(super) fn is_same_upload(id: &str, queued: &str) {
    with(|q| {
        if let Some(file_id) = q.files.remove(id) {
            q.files.insert(queued.to_string(), file_id);
        }
    });
}

/// Recording `file_id` is only in memory; `wav` is its file. Queues it if it goes
/// to Drive.
pub(crate) fn made_in_memory(to: &ForDrive, name: &str, file_id: Option<u64>, wav: &[u8]) {
    if let (Some(account), Some(file_id)) = (to.account(), file_id) {
        add_from_memory(account, name, file_id, wav);
    }
}

/// Recording `file_id` is a long recording of the browser, in `file`. Queues it if it
/// goes to Drive.
pub(crate) fn made_in_browser(
    to: &ForDrive,
    name: &str,
    file_id: Option<u64>,
    file: web_sys::File,
) {
    let Some(file_id) = file_id else {
        return;
    };
    match to.account() {
        Some(account) => add_web_file(account, name, file_id, file, to.earlier.clone()),
        // It waits in another tab until the account is known.
        None if to.earlier.is_some() => {}
        None => long_recovery::note_drive(file_id, DriveNote::default()),
    }
}

fn add_from_memory(account: String, name: &str, file_id: u64, wav: &[u8]) {
    // The browser can keep a File outside the page's memory.
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(wav));
    match web_sys::File::new_with_u8_array_sequence(&parts, name) {
        Ok(file) => add_web_file(account, name, file_id, file, None),
        Err(e) => log::error!("{name} can't be uploaded: {e:?}"),
    }
}

/// Queues recording `file_id`, whose file is `file` in this page only.
fn add_web_file(
    account: String,
    name: &str,
    file_id: u64,
    file: web_sys::File,
    earlier: Option<Earlier>,
) {
    // "Save" was pressed just before it was queued by itself.
    if with(|q| q.files.values().any(|f| *f == file_id)) {
        return;
    }
    let size = file.size() as u64;
    let recording = InPage {
        file,
        elsewhere: crate::opfs_audio::is_entry_lost(file_id),
        ask_first: false,
        lacks_sound: earlier.as_ref().is_some_and(|e| !e.whole),
    };
    let earlier = earlier.map(|e| e.id);
    let id = add_with_id(earlier, account.clone(), name, size, Source::Memory);
    let note = DriveNote {
        account: Some(account),
        upload: Some(id.clone()),
    };
    long_recovery::note_drive(file_id, note);
    with(|q| {
        q.memory.insert(id.clone(), recording);
        q.files.insert(id, file_id);
    });
    publish();
    wake();
}

/// Recording `file_id`, which was only in memory, is saved in `handle`. If it is
/// in the queue, it is uploaded from there, also after a restart of the app.
pub(crate) fn now_in_file(file_id: u64, handle: &FileHandle, size: u64) {
    let Some(source) = source_of(handle) else {
        return;
    };
    let moved = with(|q| {
        let (id, _) = q
            .files
            .iter()
            .find(|(id, f)| **f == file_id && q.memory.contains_key(*id))?;
        let id = id.clone();
        // Android: the page's upload goes on, as the native side would start anew.
        if native_uploads::on() && q.current.as_ref().is_some_and(|(c, _)| *c == id) {
            return None;
        }
        let at = q.entries.iter().position(|e| e.id == id)?;
        let e = &mut q.entries[at];
        if e.size != size {
            e.size = size;
            e.session = None;
        }
        e.source = source;
        q.memory.remove(&id);
        if native_uploads::on() {
            let mut entry = q.entries.remove(at);
            entry.session = None;
            entry.stopped = None;
            return Some(entry);
        }
        None
    });
    match moved {
        Some(entry) => native_uploads::add(entry),
        None => store(),
    }
    publish();
    // It was held back if the user had closed the recording (`closing_changed`).
    wake();
}

/// Whether [`save_file`] can upload `file`: a recording that is complete, in a
/// file or in memory.
pub fn can_save(file: &crate::state::LoadedFile) -> bool {
    // A running recording has a part of its sound in memory, and so has one
    // whose file could not be finished. Neither has a data size.
    let whole = file.audio.metadata.data_size.is_some();
    file.audio.metadata.format == crate::types::AudioFormat::Rec
        && match (&file.file_handle, file.status) {
            // A long recording of the browser.
            (Some(FileHandle::WebFile(_)), FileStatus::Unsaved | FileStatus::Saved) => whole,
            (Some(handle), FileStatus::Saved) => source_of(handle).is_some(),
            (None, FileStatus::Unsaved) => whole,
            // A recording downloaded in a browser is still in memory.
            (None, FileStatus::Saved) => whole && !file.audio.samples.is_empty(),
            _ => false,
        }
}

/// The user's "Save": upload a recording that was made while recordings did not
/// go to Drive.
pub fn save_file(state: AppState, file_id: u64) {
    // Without a connection at the start, the account is not known yet.
    let account = account().unwrap_or_default();
    let Some(file) = state
        .library
        .files()
        .with_untracked(|files| files.iter().find(|f| f.id == file_id).cloned())
        .filter(can_save)
    else {
        return;
    };
    if let Some(FileHandle::WebFile(web_file)) = &file.file_handle {
        add_web_file(account, &file.name, file_id, web_file.clone(), None);
        return;
    }
    // `hash_source`: it was made in memory, and saved to a file later.
    let handle = file.file_handle.as_ref().or(file.hash_source.as_ref());
    let Some(source) = handle.and_then(source_of) else {
        let wav = crate::audio::wav_encoder::recording_wav_bytes(&file.audio, &file.wav_markers);
        add_from_memory(account, &file.name, file_id, &wav);
        return;
    };
    let known = file.identity.as_ref().map(|i| i.file_size);
    wasm_bindgen_futures::spawn_local(async move {
        let size = match &source {
            Source::Path { path } => crate::tauri_bridge::file_size(path).await.ok(),
            _ => None,
        };
        let size = size.or(known).unwrap_or(file.audio.metadata.file_size);
        let id = add(account, &file.name, size, source);
        shown_as(Some(&id), Some(file_id));
        publish();
        wake();
    });
}

/// The user's "Cancel": take `id` out of the queue. A copy that is complete in
/// Drive by then goes to the trash there.
pub fn cancel(id: &str) {
    // The button can be older than the native side's answer to `add`.
    let id = native_uploads::id_of(id);
    if native_uploads::has(&id) {
        native_uploads::cancel(id);
        return;
    }
    let discarded = with(|q| {
        let entry = q.entries.iter().find(|e| e.id == id && e.tried)?;
        match q.memory.get(&id) {
            // What another tab has uploaded stays in Drive.
            Some(r) if r.elsewhere || r.ask_first => None,
            // So does a file with all of its sound.
            Some(r) if r.lacks_sound => Some(Some(entry.size)),
            _ => Some(None),
        }
    });
    if let Some(file_id) = with(|q| q.files.get(&id).copied()) {
        long_recovery::note_drive(file_id, DriveNote::default());
    }
    remove(&id);
    publish();
    if let Some(size) = discarded {
        discard(id, size);
    }
}

/// Move the file of the cancelled upload `id`, if Drive has it, to its trash. `size`: only
/// a file of this size.
pub(super) fn discard(id: String, size: Option<u64>) {
    let gen = sync::generation();
    wasm_bindgen_futures::spawn_local(async move {
        // Drive can still be working on the last part.
        crate::web_util::sleep_ms(DISCARD_DELAY_MS).await;
        let discarded = match drive::uploaded(&id).await {
            Ok(Some(file)) if size.is_none() || file.size() == size => drive::trash(&file.id).await,
            other => other.map(|_| ()),
        };
        if let Err(e) = discarded {
            log::warn!("A cancelled upload can still be in Google Drive: {e:?}");
            if e == DriveError::SignedOut {
                sync::on_error(gen, e);
            }
        }
    });
}

const DISCARD_DELAY_MS: i32 = 3_000;

pub(super) fn remove(id: &str) {
    native_uploads::forget(id);
    with(|q| {
        q.entries.retain(|e| e.id != id);
        q.memory.remove(id);
        q.files.remove(id);
        if q.current.as_ref().is_some_and(|(c, _)| c == id) {
            q.current = None;
            if let Some(abort) = q.abort.take() {
                abort.abort();
            }
        }
    });
    store();
}

/// Another tab can have taken over the recordings in these entries of the file list, and
/// upload them: nothing more is sent from here until [`go_on`].
pub(crate) fn hold(file_ids: &[u64]) {
    with(|q| {
        for (id, recording) in &mut q.memory {
            if q.files.get(id).is_some_and(|f| file_ids.contains(f)) {
                recording.elsewhere = true;
            }
        }
    });
}

/// This page has the recording in entry `file_id` again. `upload`: the id of its upload in
/// the other tab. `cancelled`: its upload was cancelled there.
pub(crate) fn go_on(file_id: u64, upload: Option<String>, cancelled: bool) {
    let held = with(|q| {
        let files = &q.files;
        let held = |(id, r): &(&String, &InPage)| r.elsewhere && files.get(*id) == Some(&file_id);
        let id = q.memory.iter().find(held)?.0.clone();
        let mut recording = q.memory.remove(&id)?;
        recording.elsewhere = false;
        recording.ask_first = true;
        let entry = q.entries.iter_mut().find(|e| e.id == id)?;
        // The other tab can have cancelled this page's upload and begun another.
        if let Some(upload) = upload.filter(|upload| *upload != id) {
            q.files.remove(&id);
            q.files.insert(upload.clone(), file_id);
            entry.id = upload;
            entry.session = None;
        }
        q.memory.insert(entry.id.clone(), recording);
        Some(entry.clone())
    });
    let Some(entry) = held else {
        return;
    };
    if cancelled {
        remove(&entry.id);
    } else {
        // The account can have become known while nothing could be written there.
        let note = DriveNote {
            account: Some(entry.account),
            upload: Some(entry.id),
        };
        long_recovery::note_drive(file_id, note);
    }
    publish();
    wake();
}

/// Whether the user has closed the entry of a recording that is only in this page, and
/// can still press Undo (`crate::closing`).
fn is_closing(q: &Queue, id: &str) -> bool {
    let file_id = q.files.get(id).filter(|_| q.memory.contains_key(id));
    (q.state.zip(file_id)).is_some_and(|(state, id)| crate::closing::is_closing(state, *id))
}

/// Nothing of recording `id` is sent now, and it stays in the queue.
fn is_held_back(q: &Queue, id: &str) -> bool {
    q.memory.get(id).is_some_and(|r| r.elsewhere) || is_closing(q, id)
}

/// Entry `file_id` of the file list was closed, or Undo was pressed. Until Undo, the
/// upload of a recording that is only in this page waits.
pub(crate) fn closing_changed(file_id: u64) {
    let is_here = with(|q| q.memory.keys().any(|id| q.files.get(id) == Some(&file_id)));
    if !is_here {
        return;
    }
    let stops = with(|q| {
        let current = q.current.as_ref().is_some_and(|(id, _)| is_closing(q, id));
        q.abort.take_if(|_| current)
    });
    if let Some(abort) = stops {
        abort.abort();
    }
    publish();
    wake();
}

/// The user's "Retry": upload the stopped recordings, and don't wait for the
/// next try.
pub fn retry() {
    with(|q| {
        for e in &mut q.entries {
            e.stopped = None;
        }
        q.unreadable = 0;
    });
    native_uploads::retry();
    publish();
    wake();
}

/// `open`: the ids in the file list.
fn forget_closed(open: &[u64]) {
    let closed: Vec<String> = with(|q| {
        q.entries
            .iter()
            .filter(|e| e.source == Source::Memory)
            .filter(|e| q.files.get(&e.id).is_none_or(|f| !open.contains(f)))
            .map(|e| e.id.clone())
            .collect()
    });
    if closed.is_empty() {
        return;
    }
    for id in &closed {
        remove(id);
    }
    publish();
}

/// The file at `path` was changed, and has `size` bytes now: what Drive has of
/// it is of no use.
pub(crate) fn file_changed(path: &str, size: u64) {
    with(|q| {
        for e in &mut q.entries {
            if matches!(&e.source, Source::Path { path: p } if p == path) {
                e.size = size;
                e.session = None;
            }
        }
    });
    store();
}

/// The recordings of the last run are recovered: their files stay where they
/// are now.
pub(crate) fn after_recovery() {
    with(|q| q.recovered = true);
    wake();
}

// ── The session (`sync`) ────────────────────────────────────────────────

pub(super) fn signed_in(account: &str) {
    let native_filled = native_uploads::signed_in(account);
    let (turn_on, filled) = with(|q| {
        q.account = Some(account.to_string());
        let mut filled = Vec::new();
        for e in q.entries.iter_mut().filter(|e| e.account.is_empty()) {
            e.account = account.to_string();
            filled.push(q.files.get(&e.id).map(|file_id| (*file_id, e.id.clone())));
        }
        (std::mem::take(&mut q.turn_on_at_sign_in), filled)
    });
    for (file_id, upload) in filled.iter().flatten() {
        let note = DriveNote {
            account: Some(account.to_string()),
            upload: Some(upload.clone()),
        };
        long_recovery::note_drive(*file_id, note);
    }
    if !filled.is_empty() || native_filled {
        store();
    }
    let same = with(|q| {
        let choice = q.choice.as_ref();
        choice.is_some_and(|c| c.account == account || c.account.is_empty())
    });
    if turn_on || same {
        choose(Some(Choice {
            account: account.to_string(),
            signed_out: false,
        }));
        if let Some(state) = state().filter(|_| turn_on) {
            crate::record_to::keep_for_drive(state);
        }
    } else {
        publish_choice();
    }
    publish();
}

/// Drive can take files: its "Oversample" folder is there, or is not needed.
pub(super) fn folder_checked() {
    with(|q| {
        q.folder_checked = true;
        q.start_failed = false;
    });
    native_uploads::folder_checked();
    wake();
}

/// Drive does not show its "Oversample" folder any more. An upload would make a
/// new one, so none starts until [`folder_checked`].
pub(super) fn folder_missing() {
    with(|q| {
        q.folder_checked = false;
        q.start_failed = false;
    });
    native_uploads::folder_missing();
    publish();
}

/// Drive could not be reached to look for the folder of `native_uploads`. The
/// start of the session is tried again ([`run`]), which asks for it anew.
pub(super) fn folder_unreachable() {
    with(|q| q.folder_checked = false);
}

/// The session ended. The queue stays.
pub(super) fn session_ended() {
    with(|q| {
        q.account = None;
        q.folder_checked = false;
        q.start_failed = false;
        q.current = None;
        if let Some(abort) = q.abort.take() {
            abort.abort();
        }
    });
    native_uploads::session_ended();
    publish_choice();
    publish();
}

/// The user signed out: new recordings are not uploaded until the same account
/// signs in.
pub(super) fn signed_out() {
    with(|q| q.sign_outs += 1);
    if let Some(mut choice) = with(|q| q.choice.clone()) {
        choice.signed_out = true;
        choose(Some(choice).filter(|c| !c.account.is_empty()));
    }
    remove_without_account();
}

/// Nobody knows which account these recordings were for.
fn remove_without_account() {
    let mut nowhere = native_uploads::without_account();
    with(|q| {
        let empty = q.entries.iter().filter(|e| e.account.is_empty());
        nowhere.extend(empty.map(|e| e.id.clone()));
    });
    for id in &nowhere {
        remove(id);
    }
}

// ── Uploading ───────────────────────────────────────────────────────────

/// Go on with the queue now, for example because the connection is back.
pub(crate) fn wake() {
    // It could not be given while uploads were held (`sync::uploads_held`). Also
    // without recordings: the next one can be made without a connection.
    native_uploads::give_folder();
    if !has_uploads() {
        return;
    }
    if start_failed() {
        sync::retry();
        return;
    }
    with(|q| q.tries = 0);
    if let Some(end_wait) = with(|q| q.end_wait.take()) {
        let _ = end_wait.call0(&JsValue::NULL);
    }
    wasm_bindgen_futures::spawn_local(run());
}

/// Signed in, but Drive could not be reached to ask for the account or to look
/// for the "Oversample" folder.
fn start_failed() -> bool {
    with(|q| q.start_failed)
        && with(|q| q.state).is_some_and(|state| state.drive.signed_in().get_untracked())
}

/// `sync` could not reach Drive. With recordings in the queue, [`run`] has the
/// start of the session tried again after a while.
pub(super) fn unreachable() {
    with(|q| q.start_failed |= q.account.is_none() || !q.folder_checked);
    if has_uploads() {
        wasm_bindgen_futures::spawn_local(run());
    }
}

/// Wait `ms`, or until [`wake`].
async fn wait(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
        with(|q| q.end_wait = Some(resolve));
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
    with(|q| q.end_wait = None);
}

/// A try failed: wait before the next one.
async fn wait_for_next_try() {
    let tries = with(|q| {
        q.tries += 1;
        q.tries
    });
    publish();
    wait(rules::retry_delay_ms(tries)).await;
}

/// How one try of an upload ended.
enum End {
    Saved(DriveFile),
    Stopped(Stopped),
    /// The file can't be read.
    Unreadable,
    /// It was taken out of the queue.
    Cancelled,
    /// Worth another try after a while.
    Later,
    /// Uploads are not possible for now: signed out, on mobile data, or the
    /// Drive folder is missing.
    NotNow,
}

impl From<DriveError> for End {
    fn from(e: DriveError) -> Self {
        match e {
            DriveError::Unreachable => End::Later,
            DriveError::Full => End::Stopped(Stopped::Full),
            DriveError::Refused(_) => End::Stopped(Stopped::Refused),
            DriveError::SignedOut => End::NotNow,
        }
    }
}

/// Whether anything may be uploaded in session `gen`.
fn possible(gen: u64) -> bool {
    sync::alive(gen)
        && with(|q| q.account.is_some() && q.folder_checked && q.recovered)
        && !sync::uploads_held()
        && !waits_for_wifi()
}

/// Uploads until nothing is left or possible.
async fn run() {
    if with(|q| std::mem::replace(&mut q.running, true)) {
        return;
    }
    loop {
        let gen = sync::generation();
        if !possible(gen) {
            if !start_failed() || !has_uploads() {
                break;
            }
            wait_for_next_try().await;
            if start_failed() {
                // Calls `folder_checked` or `unreachable` when it ends.
                sync::retry();
            }
            continue;
        }
        let next = with(|q| {
            let account = q.account.clone()?;
            let here = q.entries.iter().filter(|e| !is_held_back(q, &e.id));
            rules::next_entry(here, &account).cloned()
        });
        let Some(entry) = next else {
            break;
        };
        let id = entry.id;
        with(|q| q.current = Some((id.clone(), 0)));
        publish();
        let end = upload(gen, &id).await;
        with(|q| q.current = None);
        match end {
            End::Saved(file) => {
                if let Some(state) = state() {
                    drive_library::uploaded(state, file.clone());
                }
                uploaded(&id, file.into());
            }
            End::Cancelled => {}
            // The loop ends, unless uploads are possible again by now.
            End::NotNow => continue,
            End::Unreadable => {
                // Another program can have it open.
                let times = with(|q| {
                    q.unreadable += 1;
                    q.unreadable
                });
                if times < UNREADABLE_TRIES {
                    wait_for_next_try().await;
                    continue;
                }
                unreadable(&id, &entry.name);
            }
            End::Stopped(why) => stop(&id, &entry.name, why),
            End::Later => {
                wait_for_next_try().await;
                continue;
            }
        }
        with(|q| {
            q.tries = 0;
            q.unreadable = 0;
        });
        publish();
    }
    with(|q| q.running = false);
    publish();
}

/// How often in a row a file is tried before the next recording has its turn.
const UNREADABLE_TRIES: u32 = 3;

/// The file of `id` can't be read. Its folder can be on a disk that is not
/// connected, so the recording is tried again at the next start of the app, for
/// a week. The user is told the first time.
fn unreadable(id: &str, name: &str) {
    let now = js_sys::Date::now();
    let (first, gone) = with(|q| {
        let Some(e) = q.entries.iter_mut().find(|e| e.id == id) else {
            return (false, false);
        };
        let first = e.unreadable_ms.is_none();
        e.unreadable_ms.get_or_insert(now);
        e.stopped = Some(Stopped::Unreadable);
        (first, e.is_gone(now))
    });
    if gone {
        log::warn!("{name} could not be read for a week and is not uploaded");
        remove(id);
        return;
    }
    store();
    if first {
        tell_stopped(name, Stopped::Unreadable, 1);
    }
}

fn toast(text: String) {
    if let Some(state) = with(|q| q.state) {
        state.show_error_toast(text);
    }
}

/// `copy` is the file in Drive of entry `file_id` in the file list.
pub(super) fn set_copy(file_id: u64, copy: DriveCopy) {
    if let Some(state) = with(|q| q.state) {
        state.drive.recording_copies().update(|copies| {
            copies.insert(file_id, copy);
        });
    }
}

/// Drive has all of recording `id`.
pub(super) fn uploaded(id: &str, copy: DriveCopy) {
    let (state, file_id) = with(|q| (q.state, q.files.get(id).copied()));
    set_full(false);
    let in_memory = with(|q| q.memory.contains_key(id));
    remove(id);
    let Some(file_id) = file_id else {
        with(|q| q.early.insert(id.to_string(), copy));
        return;
    };
    set_copy(file_id, copy);
    let Some(state) = state.filter(|_| in_memory) else {
        return;
    };
    crate::opfs_audio::recording_saved(file_id);
    let unsaved = state.library.files().with_untracked(|files| {
        files
            .iter()
            .any(|f| f.id == file_id && f.status == FileStatus::Unsaved)
    });
    if unsaved {
        state.library.files().update(|files| {
            if let Some(f) = files.iter_mut().find(|f| f.id == file_id) {
                f.status = FileStatus::Saved;
            }
        });
    }
}

/// Whether Drive was full at the last upload that ended.
fn set_full(full: bool) {
    if let Some(state) = state() {
        if state.drive.full().get_untracked() != full {
            state.drive.full().set(full);
        }
    }
}

fn stop(id: &str, name: &str, why: Stopped) {
    // A full Drive takes none of the others either.
    let stopped = with(|q| {
        let account = q.account.clone();
        let mut n = 0;
        for e in &mut q.entries {
            let also = why == Stopped::Full && Some(&e.account) == account.as_ref();
            if e.id == id || also {
                e.stopped = Some(why);
                n += 1;
            }
        }
        n
    });
    tell_stopped(name, why, stopped);
}

/// Tell the user why the upload of `name` stopped. `stopped`: how many stopped
/// because Drive is full.
pub(super) fn tell_stopped(name: &str, why: Stopped, stopped: usize) {
    if why == Stopped::Full {
        set_full(true);
    }
    toast(match why {
        Stopped::Full if stopped > 1 => {
            format!("Google Drive is full. {stopped} recordings are not uploaded.")
        }
        Stopped::Full => format!("Google Drive is full. {name} is not uploaded."),
        Stopped::Refused => format!("Google Drive did not accept {name}"),
        Stopped::Unreadable => format!("Couldn't upload {name}: can't read the file"),
    });
}

/// The user pressed Cancel for `name`, and the native side could not do it.
pub(super) fn tell_not_cancelled(name: &str) {
    toast(format!("Couldn't cancel the upload of {name}"));
}

/// The entry `id` as it is now, if its upload may go on.
fn current_entry(gen: u64, id: &str) -> Result<Entry, End> {
    let entry = with(|q| q.entries.iter().find(|e| e.id == id).cloned()).ok_or(End::Cancelled)?;
    if possible(gen) && !with(|q| is_held_back(q, id)) {
        Ok(entry)
    } else {
        Err(End::NotNow)
    }
}

fn set_session(id: &str, session: Option<Session>) {
    with(|q| {
        q.silent = 0;
        q.held = session.is_some().then(|| (id.to_string(), 0));
        if let Some(e) = q.entries.iter_mut().find(|e| e.id == id) {
            // Drive can have the file from now on.
            e.tried |= session.is_some();
            e.session = session;
        }
    });
    store();
}

fn show_progress(id: &str, percent: u8) {
    with(|q| {
        if let Some((_, p)) = q.current.as_mut().filter(|(c, _)| c == id) {
            *p = percent;
        }
    });
    publish();
}

async fn upload(gen: u64, id: &str) -> End {
    match upload_parts(gen, id).await {
        Ok(file) => End::Saved(file),
        Err(end) => end,
    }
}

/// Send a part of `id`, or ask how much Drive has ([`drive::send_part`]).
/// [`remove`] and the end of the session stop it.
async fn send(
    url: &str,
    range: String,
    part: Option<Body>,
) -> Result<(PartReply, String), NoResponse> {
    let abort = web_sys::AbortController::new().ok();
    let signal = abort.as_ref().map(|a| a.signal());
    with(|q| q.abort = abort);
    let reply = drive::send_part(url, range, part, signal.as_ref()).await;
    with(|q| q.abort = None);
    reply
}

/// How often in a row an upload may get no further before it stops.
const STUCK_MAX: u32 = 3;
/// After this many tries in a row that failed, the upload starts from its
/// beginning, in a new session.
const SESSION_TRIES: u32 = 5;

async fn upload_parts(gen: u64, id: &str) -> Result<DriveFile, End> {
    let drive_error = |e: DriveError| {
        if e == DriveError::SignedOut {
            sync::on_error(gen, e);
        }
        End::from(e)
    };
    // How much Drive has; not known when an earlier try is taken up.
    let mut have: Option<u64> = None;
    let mut stuck = 0;
    let mut sessions_lost = 0;
    loop {
        if sessions_lost > 1 {
            return Err(End::Later);
        }
        if have.is_none() {
            // Taken up again: the file can have changed.
            check_file(&current_entry(gen, id)?).await?;
        }
        let entry = current_entry(gen, id)?;
        if stuck >= STUCK_MAX {
            log::warn!("Google Drive: the upload of {} gets no further", entry.name);
            return Err(End::Stopped(Stopped::Refused));
        }
        let size = entry.size;
        if with(|q| q.memory.get(id).is_some_and(|r| r.ask_first)) {
            if let Some(file) = already_uploaded(&entry).await.map_err(drive_error)? {
                return Ok(file);
            }
            with(|q| {
                if let Some(recording) = q.memory.get_mut(id) {
                    recording.ask_first = false;
                }
            });
            continue;
        }
        let Some(session) = entry.usable_session(js_sys::Date::now()).cloned() else {
            if entry.tried {
                if let Some(file) = already_uploaded(&entry).await.map_err(drive_error)? {
                    return Ok(file);
                }
            }
            let folder = sync::recordings_folder().await.map_err(drive_error)?;
            // Drive takes files into a folder that is in its trash.
            let there = drive::metadata(&folder).await.map_err(drive_error)?;
            if there.is_none() {
                sync::forget_folders();
                stuck += 1;
                continue;
            }
            let sound = sound_of(&entry).await;
            // Looked up again after the waits: the size can have changed.
            let size = current_entry(gen, id)?.size;
            match drive::start_upload(id, &folder, &entry.name, size, sound).await {
                Ok(url) if current_entry(gen, id)?.size == size => {
                    set_session(
                        id,
                        Some(Session {
                            url,
                            started_ms: js_sys::Date::now(),
                        }),
                    );
                    have = Some(0);
                }
                Ok(_) => {}
                // The folder was deleted during this session.
                Err(DriveError::Refused(404)) => {
                    sync::forget_folders();
                    stuck += 1;
                }
                Err(e) => return Err(drive_error(e)),
            }
            continue;
        };

        let next = have
            .map(|have| rules::next_part(have, size))
            .filter(|p| p.1 > 0);
        let reply = match next {
            Some((start, len)) => {
                let bytes = read(&entry, start, len).await?;
                let range = rules::content_range(start, len, size);
                // What Drive has of a part whose answer is lost is asked at
                // the next try.
                match send(&session.url, range, Some(Body::Bytes(bytes))).await {
                    Ok(reply) => reply,
                    Err(NoResponse) => {
                        current_entry(gen, id)?;
                        return Err(End::Later);
                    }
                }
            }
            None => {
                match send(&session.url, rules::status_range(size), None).await {
                    Ok(reply) => reply,
                    // The browser reports no answer also for a session that
                    // Drive has forgotten, because its answer to the CORS
                    // question has no headers. So ask Drive something else.
                    Err(NoResponse) => {
                        current_entry(gen, id)?;
                        if let Some(file) = already_uploaded(&entry).await.map_err(drive_error)? {
                            return Ok(file);
                        }
                        let silent = with(|q| {
                            q.silent += 1;
                            q.silent
                        });
                        if silent < 2 {
                            return Err(End::Later);
                        }
                        set_session(id, None);
                        have = None;
                        sessions_lost += 1;
                        continue;
                    }
                }
            }
        };
        // Cancelled, or the file has changed (`file_changed`).
        if current_entry(gen, id)?.session.as_ref() != Some(&session) {
            have = None;
            continue;
        }
        with(|q| q.silent = 0);
        let (meaning, body) = reply;
        match meaning {
            PartReply::Have(n) => {
                // The count can be from an earlier try. After a restart of the
                // app there is none, and nothing says whether it got further.
                let before = with(|q| q.held.replace((id.to_string(), n)));
                match before.filter(|(held, _)| held == id) {
                    Some((_, before)) if n > before => {
                        stuck = 0;
                        with(|q| q.tries = 0);
                    }
                    // A part was sent, and Drive kept nothing of it.
                    _ if have.is_some() => stuck += 1,
                    _ => {}
                }
                if n >= size {
                    // All of it, but Drive has not said that it is complete.
                    stuck += 1;
                }
                have = Some(n);
                show_progress(id, rules::percent(n, size));
            }
            PartReply::Done => {
                // An upload that an older version of the app started is answered with
                // fewer details.
                let file = drive::uploaded_from(&body)
                    .filter(|f| f.size().is_some() && !f.name.is_empty());
                let file = match file {
                    Some(file) => Some(file),
                    None => drive::uploaded(id).await.map_err(drive_error)?,
                };
                return match file {
                    Some(file) if file.trashed => {
                        // Its folder went to the trash: upload it again.
                        set_session(id, None);
                        sync::forget_folders();
                        have = None;
                        stuck += 1;
                        continue;
                    }
                    Some(file) if file.size() == Some(size) => Ok(file),
                    _ => {
                        log::error!("Google Drive has another size for {}", entry.name);
                        set_session(id, None);
                        Err(End::Stopped(Stopped::Refused))
                    }
                };
            }
            PartReply::SessionGone => {
                set_session(id, None);
                have = None;
                sessions_lost += 1;
            }
            PartReply::TokenRefused => {
                google_auth::drop_token();
                set_session(id, None);
                have = None;
                sessions_lost += 1;
            }
            PartReply::TryLater => {
                if with(|q| q.tries) >= SESSION_TRIES {
                    set_session(id, None);
                }
                return Err(End::Later);
            }
            PartReply::Full => return Err(End::Stopped(Stopped::Full)),
            PartReply::Refused(status) => {
                log::warn!("Google Drive refused a part of {}: {status}", entry.name);
                set_session(id, None);
                return Err(End::Stopped(Stopped::Refused));
            }
        }
    }
}

/// The file that an earlier try of `entry` made in Drive. One of another size
/// (the recording was changed since, or another tab lacked some of its sound) goes to
/// the trash, unless this page is the one that lacks sound.
async fn already_uploaded(entry: &Entry) -> Result<Option<DriveFile>, DriveError> {
    let Some(file) = drive::uploaded(&entry.id).await? else {
        return Ok(None);
    };
    // Its upload can have been cancelled, or the entry closed, during the request.
    let lacks_sound = |q: &mut Queue| q.memory.get(&entry.id).is_none_or(|r| r.lacks_sound);
    let keeps = entry.source == Source::Memory && with(lacks_sound);
    if keeps || file.size() == Some(entry.size) {
        return Ok(Some(file));
    }
    drive::trash(&file.id).await?;
    Ok(None)
}

/// Whether the file is there, and has the size that Drive was told or will be.
async fn check_file(entry: &Entry) -> Result<(), End> {
    let Source::Path { path } = &entry.source else {
        return Ok(());
    };
    match crate::tauri_bridge::file_size(path).await {
        Ok(size) => {
            if size != entry.size {
                file_changed(path, size);
            }
            Ok(())
        }
        Err(e) => {
            log::warn!("{path} can't be uploaded: {e}");
            Err(End::Unreadable)
        }
    }
}

/// The file of `entry`; `None` when it is not in the queue any more.
fn handle_of(entry: &Entry) -> Option<FileHandle> {
    Some(match &entry.source {
        Source::Path { path } => FileHandle::TauriPath(path.clone()),
        Source::Shared { uri } => FileHandle::MediaStoreUri(uri.clone()),
        Source::Memory => {
            FileHandle::WebFile(with(|q| Some(q.memory.get(&entry.id)?.file.clone()))?)
        }
    })
}

/// The length and rate of `entry`, from its file.
pub(super) async fn sound_of(entry: &Entry) -> Option<rules::Sound> {
    const HEAD_BYTES: u64 = 64 * 1024;
    let head = handle_of(entry)?
        .read_range(0, HEAD_BYTES.min(entry.size))
        .await
        .ok()?;
    rules::Sound::from_wav(&head, entry.size)
}

async fn read(entry: &Entry, start: u64, len: u64) -> Result<js_sys::Uint8Array, End> {
    let handle = handle_of(entry).ok_or(End::Cancelled)?;
    match handle.read_range(start, len).await {
        Ok(bytes) if bytes.len() as u64 == len => {
            readable(&entry.id);
            Ok(js_sys::Uint8Array::from(bytes.as_slice()))
        }
        result => {
            let why = result.err().unwrap_or_else(|| "it is too short".into());
            log::warn!("{} can't be read for the upload: {why}", entry.name);
            if let Source::Path { path } = &entry.source {
                // Changed: the next try starts with the new size.
                if let Ok(size) = crate::tauri_bridge::file_size(path).await {
                    if size != entry.size {
                        file_changed(path, size);
                        return Err(End::Later);
                    }
                }
            }
            Err(End::Unreadable)
        }
    }
}

/// The file of `id` was read.
fn readable(id: &str) {
    let before = with(|q| {
        q.unreadable = 0;
        let entry = q.entries.iter_mut().find(|e| e.id == id);
        entry.and_then(|e| e.unreadable_ms.take())
    });
    if before.is_some() {
        store();
    }
}
