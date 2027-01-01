//! Recordings of closed tabs that are not saved: the list "Kept in this browser" in the
//! Files panel (`components/unsaved_recordings.rs`). [`crate::audio::long_recovery`]
//! finds them when the page loads. They are not opened until the user presses Open, so
//! that a visit does not begin with files that nobody asked for.
//!
//! Each has the id that its entry in the file list gets when it is opened. Its stored
//! files and its upload to Google Drive are kept under that id from the start, so an
//! upload goes on without an entry.

use crate::audio::live_recording::open_left_recording;
use crate::audio::long_recovery::{Recovered, TAKEN};
use crate::cloud::recordings;
use crate::opfs_audio::{self, StoredFiles};
use crate::state::{AppState, LoadingStage};
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct UnsavedRecording {
    /// `LoadedFile::id` once it is opened.
    pub id: u64,
    pub name: String,
    pub secs: f64,
    /// When it began (ms since 1970).
    began_ms: f64,
    /// What is missing of its sound.
    pub note: Option<String>,
    /// It was downloaded, or Google Drive has all of it: the next page does not list it.
    pub saved: bool,
    /// It is being opened: the file list shows it.
    pub opening: bool,
}

thread_local! {
    /// The newest first.
    static LIST: ArcRwSignal<Vec<UnsavedRecording>> = ArcRwSignal::new(Vec::new());
    static SOUNDS: RefCell<HashMap<u64, (Recovered, Rc<StoredFiles>)>> = RefCell::default();
}

fn signal() -> ArcRwSignal<Vec<UnsavedRecording>> {
    LIST.with(|list| list.clone())
}

/// The list, without those that are being opened. Reactive.
pub fn shown() -> Vec<UnsavedRecording> {
    signal().with(|list| list.iter().filter(|r| !r.opening).cloned().collect())
}

/// The ids of all. Reactive.
pub fn ids() -> Vec<u64> {
    signal().with(|list| list.iter().map(|r| r.id).collect())
}

/// Adds a recording that a closed tab left, and goes on with its upload.
pub(super) fn add(recording: Recovered, stored: Rc<StoredFiles>) {
    let id = crate::state::next_file_id();
    stored.mark_kept();
    opfs_audio::keep_for_entry(id, stored.clone());
    let (to, file) = (recording.for_drive.clone(), recording.file.clone());
    let row = UnsavedRecording {
        id,
        name: recording.name.clone(),
        secs: recording.secs,
        began_ms: recording.began_ms,
        note: recording.found.text(),
        saved: false,
        opening: false,
    };
    let name = row.name.clone();
    SOUNDS.with_borrow_mut(|sounds| sounds.insert(id, (recording, stored)));
    signal().update(|list| {
        let at = list.partition_point(|r| r.began_ms > row.began_ms);
        list.insert(at, row);
    });
    recordings::made_in_browser(&to, &name, Some(id), file);
}

fn update(id: u64, change: impl FnOnce(&mut UnsavedRecording)) {
    signal().update(|list| {
        if let Some(row) = list.iter_mut().find(|r| r.id == id) {
            change(row);
        }
    });
}

fn remove(id: u64) {
    SOUNDS.with_borrow_mut(|sounds| sounds.remove(&id));
    signal().update(|list| list.retain(|r| r.id != id));
}

/// Recording `id` was downloaded, or Google Drive has all of it.
pub fn set_saved(id: u64) {
    if untrack(ids).contains(&id) {
        update(id, |row| row.saved = true);
    }
}

pub fn is_saved(id: u64) -> bool {
    signal().with_untracked(|list| list.iter().any(|r| r.id == id && r.saved))
}

/// Opens recordings, one after another, and shows the first.
pub fn open(state: AppState, ids: Vec<u64>) {
    for id in &ids {
        update(*id, |row| row.opening = true);
    }
    wasm_bindgen_futures::spawn_local(async move {
        for (at, id) in ids.into_iter().enumerate() {
            open_one(state, id, at == 0).await;
        }
    });
}

async fn open_one(state: AppState, id: u64, show: bool) {
    let sound = SOUNDS.with_borrow(|sounds| sounds.get(&id).cloned());
    let Some((recording, stored)) = sound else {
        return;
    };
    let name = recording.name.clone();
    let row = state.loading_start(&name);
    state.loading_update(row, LoadingStage::Streaming);
    let opened = open_left_recording(state, recording, stored, id, show).await;
    state.loading_done(row);
    if let Err(e) = &opened {
        log::error!("{name} can't be opened: {e}");
        state.show_error_toast(format!("Couldn't open {name}: {e}"));
    }
    if opened.is_ok() || state.file_idx_for_id(id).is_some() {
        remove(id);
    } else {
        update(id, |row| row.opening = false);
    }
}

/// Downloads recording `id`. It then counts as saved, and stays in the list, because the
/// browser doesn't say whether the user cancelled the download.
pub fn download(id: u64) {
    let file = SOUNDS.with_borrow(|sounds| {
        let (recording, _) = sounds.get(&id)?;
        Some((recording.file.clone(), recording.name.clone()))
    });
    if let Some((file, name)) = file {
        opfs_audio::download_began(id);
        crate::audio::export::trigger_blob_download(&file, &name);
        opfs_audio::recording_saved(id);
        set_saved(id);
    }
}

/// Takes recordings out of the list, which deletes their files. Those that another tab
/// has taken over stay.
pub fn delete(state: AppState, ids: &[u64]) {
    let (taken, ours): (Vec<u64>, Vec<u64>) =
        ids.iter().partition(|id| opfs_audio::is_entry_lost(**id));
    for id in ours {
        remove(id);
        opfs_audio::entry_closed(id);
    }
    if !taken.is_empty() {
        state.show_error_toast(TAKEN);
    }
}
