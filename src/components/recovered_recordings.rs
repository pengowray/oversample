//! "Close all" for the recordings that were brought back from closed tabs
//! ([`crate::audio::long_recovery`]): the line over the file list. The dialog in
//! `close_dialog.rs` asks first, because closing them deletes them. Each of them comes
//! back at every visit until it is saved or closed.

use crate::audio::long_recovery::TAKEN;
use crate::closing::Asked;
use crate::file_status::FileStatus;
use crate::opfs_audio::is_entry_lost;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;

/// Whether "Close all" closes `file`: it was brought back, is still not saved, and is
/// not on its way to Google Drive, because closing it would end its upload. One that
/// another tab can have taken over is left to that tab, which can be uploading it.
fn is_closed_by_it(state: AppState, file: &LoadedFile) -> bool {
    file.recovered
        && file.closing.is_none()
        && file.status == FileStatus::Unsaved
        && crate::cloud::recordings::copy_of(state, file.id).is_none()
        && !is_entry_lost(file.id)
}

/// The ids of the recordings that "Close all" closes. Reactive, except for what other
/// tabs do: a press looks again.
pub(super) fn closable(state: AppState) -> Vec<u64> {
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
                            state.dialogs.close_asked().set(if ids.is_empty() {
                                Asked::Nothing
                            } else {
                                Asked::Recovered(ids)
                            });
                        }
                    >"Close all"</button>
                </div>
            }
        })
    }
}
