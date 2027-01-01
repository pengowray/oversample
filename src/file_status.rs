//! What an entry in the file list is ([`FileStatus`]): a saved file, a recording
//! that is not saved, or the mic. What the mic is doing at this moment is in
//! [`crate::live_state`], and whether an entry has all of its sound yet in
//! [`crate::off::sound_is_partial`].

use crate::audio::export::trigger_blob_download;
use crate::audio::streaming_source::FileHandle;
use crate::live_state::EntryPart;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use crate::types::AudioFormat;
use leptos::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileStatus {
    /// The sound is kept outside the app: a file that was opened, or a recording
    /// that has been saved or downloaded.
    Saved,
    /// A recording that is not saved. It is being made, or it has stopped and is
    /// only in memory or in the browser's own storage ("To memory", or any
    /// recording in a browser). A "To file"
    /// recording is in a file from its start, and has this status until it stops
    /// and the file is complete.
    Unsaved,
    /// Sound from the mic that is heard and not recorded. When listening stops,
    /// the entry becomes [`FileStatus::Empty`] or is removed.
    Listening,
    /// An empty entry ("Live mic (12:00:00)") that waits for Monitor or Record.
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

/// The unsaved recording that the banner over the main view is about. While the live mic is
/// open, the recording that stopped last: Monitor goes on after it, and takes its place in
/// the views. Otherwise the open file, in the browser only: the apps have Save in the
/// heading. Tracked.
pub fn offered_unsaved(state: AppState) -> Option<u64> {
    let open = state.library.current_index().get()?;
    let id = state.library.files().with(|files| {
        let open = files.get(open)?;
        let offered = if open.status.is_mic_only() {
            let last = state.mic.last_recording().get()?;
            files
                .iter()
                .find(|file| file.id == last && file.closing.is_none())?
        } else if state.is_tauri {
            return None;
        } else {
            open
        };
        (offered.status == FileStatus::Unsaved).then_some(offered.id)
    })?;
    // The apps get the whole sound, or the file, at the end of the save.
    let being_saved = state.is_tauri
        && (state.being_saved(id)
            || state
                .library
                .saving_recordings()
                .with(|ids| ids.contains(&id)));
    // The heading or the file list shows its upload to Google Drive.
    (!being_saved && !crate::components::recording_uploads::is_kept_in_drive(state, id))
        .then_some(id)
}

/// The text of the banner for `file_id` ([`offered_unsaved`]). Tracked.
pub fn offer_text(state: AppState, file_id: u64) -> &'static str {
    match (state.is_tauri, state.is_mobile_platform) {
        (false, _) if crate::opfs_audio::is_kept(file_id) => {
            "Kept only in this browser. Click to download"
        }
        (false, _) => "Unsaved recording. Click to download",
        (true, false) => "Unsaved recording. Click to save",
        (true, true) => "Unsaved recording. Tap to save",
    }
}

/// The banner was pressed.
pub fn save_offered(state: AppState, file_id: u64) {
    if state.is_tauri {
        leptos::task::spawn_local(crate::audio::live_recording::save_unsaved_recording(
            state, file_id,
        ));
    } else {
        download_recording(state, file_id);
    }
}

/// Whether `file` has a Download button: a recording of the browser. One that was
/// downloaded keeps it, because the browser doesn't say whether the user cancelled the
/// download.
pub fn has_download(state: AppState, file: &LoadedFile) -> bool {
    !state.is_tauri && file.audio.metadata.format == AudioFormat::Rec
}

/// Downloads a recording as a WAV file, in a browser. It then counts as saved,
/// unless it is still being made: the download has only the sound so far.
pub fn download_recording(state: AppState, file_id: u64) {
    let Some(idx) = state.file_idx_for_id(file_id) else {
        return;
    };
    let live = state.live_entry_untracked() == Some(file_id);
    if state.saved_part_untracked(file_id) == Some(EntryPart::LastSeconds) {
        state.show_info_toast(crate::off::BEING_SAVED);
        return;
    }
    let Some(f) = state
        .library
        .files()
        .with_untracked(|files| files.get(idx).cloned())
    else {
        return;
    };
    // The entry has only a part of a long recording in memory.
    let so_far = live.then(|| crate::audio::mic_backend::long_recording_so_far(&f.name));
    match (so_far.flatten(), &f.file_handle) {
        (Some(Ok(file)), _) => trigger_blob_download(&file, &f.name),
        (Some(Err(e)), _) => {
            state.show_error_toast(format!("Download failed: {e}"));
            return;
        }
        (None, Some(FileHandle::WebFile(file))) => {
            crate::opfs_audio::download_began(file_id);
            trigger_blob_download(file, &f.name);
        }
        (None, _) => {
            crate::audio::wav_encoder::download_recording_wav(&f.audio, &f.name, &f.wav_markers);
        }
    }
    // A recording that has stopped is no longer the live entry for a moment
    // before its entry has all of its sound.
    let being_made = live
        || state
            .library
            .saving_recordings()
            .with_untracked(|ids| ids.contains(&file_id));
    if being_made {
        return;
    }
    crate::opfs_audio::recording_saved(file_id);
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            f.status = FileStatus::Saved;
        }
    });
}
