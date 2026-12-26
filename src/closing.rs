//! Closing a file with the × of its row in the file list. When that would delete a
//! recording, [`press`] asks first (`components/close_dialog.rs`).

use crate::components::file_sidebar::files_panel::remove_file_at;
use crate::file_status::FileStatus;
use crate::live_state::EntryPart;
use crate::record_to;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;

/// What the dialog asks about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Asked {
    #[default]
    Nothing,
    /// The recording of this entry, whose × was pressed.
    One(u64),
    /// The recordings of these entries, which were brought back ("Close all").
    Recovered(Vec<u64>),
}

/// Whether the sound of `file` is lost when it is closed. Reactive.
pub fn deletes(state: AppState, file: &LoadedFile) -> bool {
    if file.status != FileStatus::Unsaved {
        return false;
    }
    if !state.is_tauri {
        return true;
    }
    // The apps write a recording to its file also when its entry is closed.
    if state.live_entry() == Some(file.id) && state.recording_now() {
        let at_stop = record_to::chosen(state);
        return state.recording_to_memory() && !record_to::needs_file(at_stop, true, true);
    }
    state.saved_part(file.id) != Some(EntryPart::LastSeconds)
}

/// The × of the entry `file_id` was pressed.
pub fn press(state: AppState, file_id: u64) {
    let asks = untrack(|| {
        state.library.files().with(|files| {
            let file = files.iter().find(|f| f.id == file_id);
            file.is_some_and(|f| deletes(state, f))
        })
    });
    if asks {
        state.dialogs.close_asked().set(Asked::One(file_id));
    } else {
        close(state, file_id);
    }
}

/// Closes the entry `file_id`. The mic is stopped first when the entry is live: the end
/// of a recording and of listening need their entry.
pub fn close(state: AppState, file_id: u64) {
    let remove = move || {
        if let Some(idx) = state.file_idx_for_id(file_id) {
            remove_file_at(&state, idx);
        }
    };
    if state.live_entry_untracked() != Some(file_id) || !state.sound_in_untracked() {
        remove();
        return;
    }
    leptos::task::spawn_local(async move {
        if state.recording_now_untracked() {
            crate::audio::microphone::toggle_record(&state).await;
        } else if state.hearing_live_untracked() {
            // This takes the entry out of the list.
            crate::audio::microphone::toggle_listen(&state).await;
        }
        remove();
    });
}
