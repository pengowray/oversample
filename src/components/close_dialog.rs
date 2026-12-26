//! The question before a recording that is not saved is closed, which deletes it: after
//! the × of its row, and after "Close all" for recovered recordings.

use super::recovered_recordings::closable;
use crate::closing::{self, Asked};
use crate::cloud::recordings::copy_of;
use crate::components::file_sidebar::file_badges::shown_duration_secs;
use crate::components::file_sidebar::files_panel::remove_file_at;
use crate::components::modal::Modal;
use crate::format_time::format_duration_compact;
use crate::opfs_audio::is_entry_lost;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// Asks about `DialogsState::close_asked`. It closes only the entries that it lists,
/// and goes when none is left: a recording can be saved, or reach Google Drive,
/// meanwhile.
#[component]
pub fn CloseDialog() -> impl IntoView {
    let state = expect_context::<AppState>();
    let asked = state.dialogs.close_asked();
    let ids = Memo::new(move |_| match asked.get() {
        Asked::Nothing => Vec::new(),
        Asked::One(id) => state.library.files().with(|files| {
            let file = files.iter().find(|f| f.id == id);
            let still = file.is_some_and(|f| closing::deletes(state, f));
            still.then_some(id).into_iter().collect()
        }),
        Asked::Recovered(asked) => {
            let mut ids = closable(state);
            ids.retain(|id| asked.contains(id));
            ids
        }
    });
    let is_open = Memo::new(move |_| ids.with(|ids| !ids.is_empty()));
    // A question that has gone does not come back with the next recording.
    Effect::new(move |_| {
        if !is_open.get() && asked.with_untracked(|a| *a != Asked::Nothing) {
            asked.set(Asked::Nothing);
        }
    });
    let dismiss = move || asked.set(Asked::Nothing);
    let close_them = move |ev: web_sys::MouseEvent| {
        let ids = ids.get_untracked();
        let one = matches!(asked.get_untracked(), Asked::One(_));
        dismiss();
        for id in ids {
            if one {
                closing::close(state, id, closing::by_key(&ev));
            } else if !is_entry_lost(id) {
                if let Some(idx) = state.file_idx_for_id(id) {
                    remove_file_at(&state, idx);
                }
            }
        }
    };
    let title = move || match (asked.get(), ids.with(Vec::len)) {
        (Asked::Recovered(_), 1) => "Close 1 recovered recording?".to_string(),
        (Asked::Recovered(_), n) => format!("Close {n} recovered recordings?"),
        _ => "Close this recording?".to_string(),
    };
    let text = move || {
        let ids = ids.get();
        match (asked.get(), ids.as_slice()) {
            // One is left when the others have reached Google Drive meanwhile.
            (Asked::Recovered(_), [_]) => "It is not saved. Closing deletes it permanently.",
            (Asked::Recovered(_), _) => "They are not saved. Closing deletes them permanently.",
            (_, [id]) if state.recording_now() && state.live_entry() == Some(*id) => {
                "It is still recording. Closing stops it and deletes it."
            }
            (_, [id]) if copy_of(state, *id).is_some() => {
                "It is not in Google Drive yet. Closing stops the upload and deletes it."
            }
            _ => "It is not saved. Closing deletes it.",
        }
    };
    let names = move || {
        let ids = ids.get();
        let recording = state.recording_now().then(|| state.live_entry()).flatten();
        state.library.files().with(|files| {
            let rows = files.iter().filter(|f| ids.contains(&f.id));
            rows.map(|f| {
                // The length of one that is being made is in its row.
                let length = (recording != Some(f.id))
                    .then(|| format_duration_compact(shown_duration_secs(state, f)));
                view! {
                    <li>
                        <span class="close-name">{f.name.clone()}</span>
                        <span class="close-length">{length}</span>
                    </li>
                }
            })
            .collect_view()
        })
    };
    move || {
        is_open.get().then(|| {
            view! {
                <Modal
                    title=Signal::derive(title)
                    on_close=move |_| dismiss()
                    class="modal-prompt"
                >
                    <div class="modal-body">
                        {text}
                        <ul class="close-list">{names}</ul>
                    </div>
                    <div class="modal-actions">
                        <button class="setting-btn" on:click=move |_| dismiss()>"Cancel"</button>
                        <button class="setting-btn modal-danger" on:click=close_them>
                            "Close and delete"
                        </button>
                    </div>
                </Modal>
            }
        })
    }
}
