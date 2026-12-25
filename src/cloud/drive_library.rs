//! The recordings that Oversample saved to the user's Google Drive, for the
//! dialog "Recordings in Google Drive" (`components::drive_recordings`).
//!
//! - [`load`] has Drive list them. The list is kept in memory only.
//! - [`open`] downloads a whole recording, in parts, and opens it like a file
//!   that the user picked. On the desktop it opens the copy in the folder for new
//!   recordings instead, when that is there.
//! - [`cancel`] stops a download.
//!
//! The list and the downloads belong to the session (`sync`). When it ends, the
//! list is dropped and the downloads stop, because the next session can be
//! another account's.

use super::drive::{self, DriveError, DriveFile};
use super::recordings::{self, DriveCopy};
use super::rules::library::{self as rules, Recording};
use super::rules::upload::{next_part, percent, Sound};
use super::sync;
use crate::components::file_sidebar::{load_native_wav, read_and_load_file};
use crate::recording_folder::{self, RecordingFolder};
use crate::state::store_fields::*;
use crate::state::{AppState, DriveListing, DriveOpening, LoadingStage};
use crate::web_util::sleep_ms;
use futures_channel::oneshot;
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{AbortController, AbortSignal, Blob, File};

struct Download {
    state: AppState,
    abort: AbortController,
    /// Its row in the file list ([`AppState::loading_start`]).
    load_id: u64,
}

thread_local! {
    /// By the recording's id in Drive.
    static DOWNLOADS: RefCell<HashMap<String, Download>> = RefCell::new(HashMap::new());
    /// Recordings that were uploaded while Drive was listing, which can be
    /// missing in its answer.
    static UPLOADED: RefCell<Vec<Recording>> = const { RefCell::new(Vec::new()) };
    /// Settles when the last recording in the queue of [`turn`] is open.
    static LAST_TURN: RefCell<Option<oneshot::Receiver<()>>> = const { RefCell::new(None) };
    /// The rows in the file list ([`AppState::loading_start`]) of what the user has
    /// opened since the dialog was opened.
    static FROM_DIALOG: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

impl From<DriveFile> for Recording {
    fn from(file: DriveFile) -> Self {
        let date = rules::Date::of(&file.name, &file.created_time);
        Recording {
            date_ms: js_sys::Date::parse(&date.iso()),
            date,
            size: file.size(),
            sound: Sound::from_properties(&file.app_properties),
            id: file.id,
            name: file.name,
            link: file.web_view_link,
        }
    }
}

// ── The list ────────────────────────────────────────────────────────────

/// Have Drive list the recordings. The list from before stays until then.
pub fn load(state: AppState) {
    if state.drive.listing().get_untracked() == DriveListing::Loading {
        return;
    }
    state.drive.listing().set(DriveListing::Loading);
    UPLOADED.with(|u| u.borrow_mut().clear());
    let gen = sync::generation();
    spawn_local(async move {
        let result = drive::recordings().await;
        if !sync::alive(gen) {
            return;
        }
        match result {
            Ok(files) => {
                let mut list: Vec<Recording> = files.into_iter().map(Recording::from).collect();
                rules::sort(&mut list);
                for recording in UPLOADED.with(|u| u.take()) {
                    rules::put(&mut list, recording);
                }
                state.drive.recordings().set(Some(list));
                state.drive.listing().set(DriveListing::Done);
            }
            Err(DriveError::SignedOut) => sync::on_error(gen, DriveError::SignedOut),
            Err(e) => {
                log::warn!("The recordings in Google Drive can't be listed: {e:?}");
                state.drive.listing().set(DriveListing::Failed(e));
            }
        }
    });
}

/// Drive has all of a recording that was made here.
pub(super) fn uploaded(state: AppState, file: DriveFile) {
    let recording = Recording::from(file);
    if state.drive.listing().get_untracked() == DriveListing::Loading {
        UPLOADED.with(|u| u.borrow_mut().push(recording.clone()));
    }
    state.drive.recordings().update(|list| {
        if let Some(list) = list {
            rules::put(list, recording);
        }
    });
}

/// [`uploaded`] for file `id`, when only its id is known: Android's uploader does
/// not report the other details.
pub(super) fn uploaded_with_id(state: AppState, id: String) {
    let listing = state.drive.listing().get_untracked() == DriveListing::Loading;
    if !listing && state.drive.recordings().with_untracked(Option::is_none) {
        return;
    }
    let gen = sync::generation();
    spawn_local(async move {
        let result = drive::recording(&id).await;
        if !sync::alive(gen) {
            return;
        }
        match result {
            Ok(file) if !file.trashed => uploaded(state, file),
            Ok(_) => {}
            Err(DriveError::SignedOut) => sync::on_error(gen, DriveError::SignedOut),
            Err(e) => log::warn!("The details of a new recording in Google Drive: {e:?}"),
        }
    });
}

/// The session ended.
pub(super) fn session_ended(state: AppState) {
    let downloads = DOWNLOADS.with(|d| d.take());
    for (id, download) in downloads {
        stop(&id, download);
    }
    forget_failures(state);
    state.drive.recordings().set(None);
    state.drive.listing().set(DriveListing::Done);
}

// ── Opening a recording ─────────────────────────────────────────────────

/// The entry in the file list that is the recording `id` of Drive. Reactive.
pub fn open_file(state: AppState, id: &str) -> Option<u64> {
    let entries: Vec<u64> = state.drive.recording_copies().with(|copies| {
        let of_id = copies.iter().filter(|(_, copy)| copy.id == id);
        of_id.map(|(file_id, _)| *file_id).collect()
    });
    // A closed file keeps its Drive copy in that map.
    state
        .library
        .files()
        .with(|files| files.iter().map(|f| f.id).find(|id| entries.contains(id)))
}

/// The user closed the dialog and goes on with something else. What is still
/// being opened does not take the place of that when it is ready.
pub fn dialog_closed(state: AppState) {
    for load_id in FROM_DIALOG.with(|f| f.take()) {
        state.loading_in_background(load_id);
    }
    // The dialog has shown them.
    forget_failures(state);
}

/// Select entry `file_id` of the file list.
fn select(state: AppState, file_id: u64) {
    if let Some(idx) = state.file_idx_for_id(file_id) {
        crate::timeline::close(&state);
        state.library.current_index().set(Some(idx));
    }
}

fn set_opening(state: AppState, id: &str, opening: Option<DriveOpening>) {
    state.drive.openings().update(|openings| {
        match opening {
            Some(opening) => openings.insert(id.to_string(), opening),
            None => openings.remove(id),
        };
    });
}

fn forget_failures(state: AppState) {
    state
        .drive
        .openings()
        .update(|openings| openings.retain(|_, o| o.is_busy()));
}

/// Select `recording` if it is in the file list already, otherwise download and
/// open it. Nothing happens while it is being opened.
pub fn open(state: AppState, recording: Recording) {
    if let Some(file_id) = untrack(|| open_file(state, &recording.id)) {
        select(state, file_id);
        state.dialogs.drive_recordings_open().set(false);
        return;
    }
    let openings = state.drive.openings();
    if openings.with_untracked(|o| o.get(&recording.id).is_some_and(DriveOpening::is_busy)) {
        return;
    }
    let Ok(abort) = AbortController::new() else {
        return;
    };
    let signal = abort.signal();
    let load_id = state.loading_start(&recording.name);
    FROM_DIALOG.with(|f| f.borrow_mut().push(load_id));
    show_progress(state, &recording.id, load_id, 0);
    let download = Download {
        state,
        abort,
        load_id,
    };
    DOWNLOADS.with(|d| d.borrow_mut().insert(recording.id.clone(), download));
    spawn_local(run(state, sync::generation(), recording, signal, load_id));
}

fn show_progress(state: AppState, id: &str, load_id: u64, percent: u8) {
    set_opening(state, id, Some(DriveOpening::Downloading(percent)));
    state.loading_update(load_id, LoadingStage::Downloading(percent));
}

/// The user's "Cancel".
pub fn cancel(id: &str) {
    if let Some(download) = DOWNLOADS.with(|d| d.borrow_mut().remove(id)) {
        stop(id, download);
    }
}

fn stop(id: &str, download: Download) {
    download.abort.abort();
    download.state.loading_done(download.load_id);
    set_opening(download.state, id, None);
}

/// Whether a download was cancelled ([`stop`]) or its session is over.
fn stopped(gen: u64, signal: &AbortSignal) -> bool {
    signal.aborted() || !sync::alive(gen)
}

/// What there is to open.
enum Source {
    /// The parts of the file, in order.
    Downloaded(js_sys::Array),
    /// The path and size of the copy in the folder for new recordings.
    Local(String, u64),
}

async fn run(state: AppState, gen: u64, recording: Recording, signal: AbortSignal, load_id: u64) {
    let source = match local_copy(state, &recording).await {
        Some((path, size)) => Ok(Source::Local(path, size)),
        None => download(state, gen, &recording, &signal, load_id)
            .await
            .map(Source::Downloaded),
    };
    if stopped(gen, &signal) {
        return;
    }
    let source = match source {
        Ok(source) => source,
        Err(e) => {
            let gone = e == DriveError::Refused(404)
                && matches!(drive::metadata(&recording.id).await, Ok(None));
            if stopped(gen, &signal) {
                return;
            }
            DOWNLOADS.with(|d| d.borrow_mut().remove(&recording.id));
            log::warn!("{} can't be downloaded: {e:?}", recording.name);
            let has_row = !gone && e != DriveError::SignedOut;
            let why = failure_text(e, gone).into();
            failed(state, &recording, load_id, why, has_row);
            if gone {
                forget(state, &recording.id);
            }
            if e == DriveError::SignedOut {
                sync::on_error(gen, e);
            }
            return;
        }
    };
    let _turn = turn().await;
    if stopped(gen, &signal) {
        return;
    }
    // From here on the user can't cancel it.
    DOWNLOADS.with(|d| d.borrow_mut().remove(&recording.id));
    set_opening(state, &recording.id, Some(DriveOpening::Opening));
    state.loading_update(load_id, LoadingStage::Decoding);
    // Time to draw that: decoding a short file holds the page until it is done.
    sleep_ms(50).await;
    let result = match source {
        Source::Local(path, size) => load_native_wav(path, size, state, load_id).await,
        Source::Downloaded(parts) => match file_of(&parts, &recording) {
            Some(file) => read_and_load_file(file, state, load_id).await,
            None => Err("the browser can't join its parts".into()),
        },
    };
    let file_id = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.loading_id == Some(load_id))
            .map(|f| f.id)
    });
    match result.map(|()| file_id) {
        Ok(Some(file_id)) => {
            recordings::set_copy(
                file_id,
                DriveCopy {
                    id: recording.id.clone(),
                    link: recording.link,
                },
            );
            state.loading_done(load_id);
            set_opening(state, &recording.id, None);
            let from_dialog = FROM_DIALOG.with(|f| f.borrow().clone());
            if from_dialog.contains(&load_id) {
                select(state, file_id);
                let is_last = state
                    .library
                    .loading()
                    .with_untracked(|v| !v.iter().any(|e| from_dialog.contains(&e.id)));
                if is_last {
                    state.dialogs.drive_recordings_open().set(false);
                }
            } else if state.current_file_id() != Some(file_id) {
                // Another file is shown.
                state.show_info_toast(format!("{} is in the file list", recording.name));
            }
        }
        // The user closed it while it was opening.
        Ok(None) => {
            state.loading_done(load_id);
            set_opening(state, &recording.id, None);
        }
        Err(why) => {
            log::warn!("{} can't be opened: {why}", recording.name);
            failed(state, &recording, load_id, why, true);
        }
    }
}

fn failure_text(e: DriveError, gone: bool) -> &'static str {
    match e {
        _ if gone => "it is not in Google Drive any more",
        DriveError::Unreachable => "can't reach Google Drive",
        DriveError::SignedOut => "signed out of Google Drive",
        DriveError::Refused(_) | DriveError::Full => "Google Drive refused the request",
    }
}

/// `has_row`: the recording stays in the dialog's list, whose row shows why.
fn failed(state: AppState, recording: &Recording, load_id: u64, why: String, has_row: bool) {
    state.loading_done(load_id);
    if !has_row || !state.dialogs.drive_recordings_open().get_untracked() {
        state.show_error_toast(format!("Couldn't open {}: {why}", recording.name));
    }
    set_opening(state, &recording.id, Some(DriveOpening::Failed(why)));
}

/// Take a recording that is not in Drive any more out of the list.
fn forget(state: AppState, id: &str) {
    set_opening(state, id, None);
    state.drive.recordings().update(|list| {
        if let Some(list) = list {
            list.retain(|r| r.id != id);
        }
    });
}

/// Waits until the recordings that were downloaded before are open, and holds the
/// queue until the result is dropped. The code that opens a file takes the last
/// one in the file list for the file that it added.
async fn turn() -> oneshot::Sender<()> {
    let (done, ended) = oneshot::channel();
    if let Some(before) = LAST_TURN.with(|l| l.replace(Some(ended))) {
        let _ = before.await;
    }
    done
}

/// Desktop: the file with the name and size of `recording` in the folder for new
/// recordings.
async fn local_copy(state: AppState, recording: &Recording) -> Option<(String, u64)> {
    if !recording_folder::is_desktop(state) {
        return None;
    }
    let folder: RecordingFolder =
        crate::tauri_bridge::tauri_invoke_typed_no_args("recording_folder_get")
            .await
            .ok()?;
    let path = rules::path_in(&folder.path, &recording.name)?;
    let size = crate::tauri_bridge::file_size(&path).await.ok()?;
    (Some(size) == recording.size).then_some((path, size))
}

/// All parts of the recording. The browser can keep them on disk.
async fn download(
    state: AppState,
    gen: u64,
    recording: &Recording,
    signal: &AbortSignal,
    load_id: u64,
) -> Result<js_sys::Array, DriveError> {
    let size = recording.size.unwrap_or(0);
    let parts = js_sys::Array::new();
    let mut have = 0;
    while have < size {
        let (start, len) = next_part(have, size);
        let part = read_part(gen, &recording.id, start, len, size, signal).await?;
        if stopped(gen, signal) {
            return Err(DriveError::SignedOut);
        }
        parts.push(&part);
        have += len;
        show_progress(state, &recording.id, load_id, percent(have, size));
    }
    Ok(parts)
}

/// One part, asked for again after a while when there is no answer.
async fn read_part(
    gen: u64,
    id: &str,
    start: u64,
    len: u64,
    size: u64,
    signal: &AbortSignal,
) -> Result<Blob, DriveError> {
    let mut waits = rules::RETRY_MS.iter();
    loop {
        let part = drive::read_range(id, start, len, size, signal).await;
        if !matches!(part, Err(DriveError::Unreachable)) || stopped(gen, signal) {
            return part;
        }
        let Some(ms) = waits.next() else {
            return part;
        };
        sleep_ms(*ms).await;
        if stopped(gen, signal) {
            return part;
        }
    }
}

/// `new File(parts, name, {lastModified})`.
fn file_of(parts: &js_sys::Array, recording: &Recording) -> Option<File> {
    let options = js_sys::Object::new();
    let time = JsValue::from_f64(rules::file_time_ms(recording));
    js_sys::Reflect::set(&options, &"lastModified".into(), &time).ok()?;
    let constructor: js_sys::Function = js_sys::Reflect::get(&js_sys::global(), &"File".into())
        .ok()?
        .dyn_into()
        .ok()?;
    let arguments = js_sys::Array::of3(parts, &recording.name.as_str().into(), &options);
    js_sys::Reflect::construct(&constructor, &arguments)
        .ok()?
        .dyn_into()
        .ok()
}
