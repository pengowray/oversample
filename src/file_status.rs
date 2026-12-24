//! What an entry in the file list is ([`FileStatus`]): a saved file, a recording
//! that is not saved, or the mic. What the mic is doing at this moment is in
//! [`crate::live_state`], and whether an entry has all of its sound yet in
//! [`crate::off::sound_is_partial`].

use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileStatus {
    /// The sound is kept outside the app: a file that was opened, or a recording
    /// that has been saved or downloaded.
    Saved,
    /// A recording that is not saved. It is being made, or it has stopped and is
    /// only in memory ("To memory", or any recording in a browser). A "To file"
    /// recording is in a file from its start, and has this status until it stops
    /// and the file is complete.
    Unsaved,
    /// Sound from the mic that is heard and not recorded. When listening stops,
    /// the entry becomes [`FileStatus::Empty`] or is removed.
    Listening,
    /// An empty entry ("Live mic (12:00:00)") that waits for Listen or Record.
    Empty,
}

impl FileStatus {
    /// The entry only shows the mic, and nothing in it is kept.
    pub fn is_mic_only(self) -> bool {
        matches!(self, FileStatus::Listening | FileStatus::Empty)
    }
}

/// Whether `file` is shown as unsaved, with a Save or Download button.
/// `live_entry`: the id of the live entry ([`AppState::live_entry`]). The apps
/// save a recording only after it has stopped.
pub fn shown_unsaved(state: AppState, file: &LoadedFile, live_entry: Option<u64>) -> bool {
    file.status == FileStatus::Unsaved && !(state.is_tauri && live_entry == Some(file.id))
}

/// Downloads a recording as a WAV file, in a browser. It then counts as saved,
/// unless it is still being made: the download has only the sound so far.
pub fn download_recording(state: AppState, file_id: u64) {
    let Some(idx) = state.file_idx_for_id(file_id) else {
        return;
    };
    state.library.files().with_untracked(|files| {
        if let Some(f) = files.get(idx) {
            crate::audio::wav_encoder::download_recording_wav(&f.audio, &f.name, &f.wav_markers);
        }
    });
    // A recording that has stopped is no longer the live entry for a moment
    // before its entry has all of its sound.
    let being_made = state.live_entry_untracked() == Some(file_id)
        || state
            .library
            .saving_recordings()
            .with_untracked(|ids| ids.contains(&file_id));
    if being_made {
        return;
    }
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            f.status = FileStatus::Saved;
        }
    });
}
