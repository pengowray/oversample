//! "Close all" for the recordings that were brought back from closed tabs
//! ([`crate::audio::long_recovery`]): the line over the file list, and the dialog that
//! asks first, because closing them deletes them. Each of them comes back at every
//! visit until it is saved or closed.

use crate::audio::long_recovery::TAKEN;
use crate::components::file_sidebar::files_panel::remove_file_at;
use crate::components::modal::Modal;
use crate::file_status::FileStatus;
use crate::format_time::format_duration_compact;
use crate::opfs_audio::is_entry_lost;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;

/// Whether "Close all" closes `file`: it was brought back, is still not saved, and is
/// not on its way to Google Drive, because closing it would end its upload. One that
/// another tab can have taken over is left to that tab, which can be uploading it.
fn is_closed_by_it(state: AppState, file: &LoadedFile) -> bool {
    file.recovered
        && file.status == FileStatus::Unsaved
        && crate::cloud::recordings::copy_of(state, file.id).is_none()
        && !is_entry_lost(file.id)
}

/// The ids of the recordings that "Close all" closes. Reactive, except for what other
/// tabs do: a press looks again.
fn closable(state: AppState) -> Vec<u64> {
    state.library.files().with(|files| {
        let closed = files.iter().filter(|f| is_closed_by_it(state, f));
        closed.map(|f| f.id).collect()
    })
}

/// The line over the file list. One recording has its own close button, so the line is
/// there for two or more.
#[component]
pub fn RecoveredBar() -> impl IntoView {
    let state = expect_context::<AppState>();
    let ids = Memo::new(move |_| closable(state));
    move || {
        let count = ids.with(Vec::len);
        (count >= 2).then(|| {
            view! {
                <div class="recovered-bar">
                    <span>{format!("{count} recovered recordings")}</span>
                    <button
                        class="setting-btn"
                        on:click=move |_| {
                            let ids = untrack(|| closable(state));
                            if ids.is_empty() {
                                state.show_error_toast(TAKEN);
                            }
                            state.dialogs.close_recovered().set(ids);
                        }
                    >"Close all"</button>
                </div>
            }
        })
    }
}

/// The dialog for the recordings in `DialogsState::close_recovered`. It closes only
/// those that it lists, also when more have been brought back meanwhile.
#[component]
pub fn CloseRecoveredDialog() -> impl IntoView {
    let state = expect_context::<AppState>();
    let asked = state.dialogs.close_recovered();
    let ids = Memo::new(move |_| {
        let asked = asked.get();
        if asked.is_empty() {
            return asked;
        }
        let mut ids = closable(state);
        ids.retain(|id| asked.contains(id));
        ids
    });
    let dismiss = move || asked.set(Vec::new());
    let close_them = move |_| {
        for id in ids.get_untracked() {
            if is_entry_lost(id) {
                continue;
            }
            if let Some(idx) = state.file_idx_for_id(id) {
                remove_file_at(&state, idx);
            }
        }
        dismiss();
    };
    let names = move || {
        let ids = ids.get();
        state.library.files().with(|files| {
            let rows = files.iter().filter(|f| ids.contains(&f.id));
            rows.map(|f| {
                let length = format_duration_compact(f.audio.duration_secs);
                view! {
                    <li>
                        <span class="close-recovered-name">{f.name.clone()}</span>
                        <span class="close-recovered-length">{length}</span>
                    </li>
                }
            })
            .collect_view()
        })
    };
    let is_open = Memo::new(move |_| ids.with(|ids| !ids.is_empty()));
    let title = move || match ids.with(Vec::len) {
        1 => "Close 1 recovered recording?".to_string(),
        n => format!("Close {n} recovered recordings?"),
    };
    // One is left when the others have reached Google Drive meanwhile.
    let text = move || match ids.with(Vec::len) {
        1 => "It is not saved. Closing deletes it permanently.",
        _ => "They are not saved. Closing deletes them permanently.",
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
                        <ul class="close-recovered-list">{names}</ul>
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
