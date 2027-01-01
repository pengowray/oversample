//! The question before a recording that is not saved is closed, which deletes it: after
//! the × of its row, and before recordings are deleted from the list "Kept in this
//! browser".

use crate::audio::unsaved_list;
use crate::closing::{self, Asked};
use crate::cloud::recordings::copy_of;
use crate::components::file_sidebar::file_badges::shown_duration_secs;
use crate::components::modal::Modal;
use crate::format_time::format_duration_compact;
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
        Asked::Unsaved(asked) => {
            let rows = unsaved_list::shown();
            let still = rows.iter().filter(|r| !r.saved && asked.contains(&r.id));
            still.map(|r| r.id).collect()
        }
    });
    let is_open = Memo::new(move |_| ids.with(|ids| !ids.is_empty()));
    // A question that has gone does not come back with the next recording.
    Effect::new(move |_| {
        if !is_open.get() && asked.with_untracked(|a| *a != Asked::Nothing) {
            asked.set(Asked::Nothing);
        }
    });
    // A recording of the list, which is not open.
    let is_listed = move || asked.with_untracked(|a| matches!(a, Asked::Unsaved(_)));
    let dismiss = move || asked.set(Asked::Nothing);
    let close_them = move |ev: web_sys::MouseEvent| {
        let ids = ids.get_untracked();
        let listed = is_listed();
        dismiss();
        if listed {
            unsaved_list::delete(state, &ids);
            return;
        }
        for id in ids {
            closing::close(state, id, closing::by_key(&ev));
        }
    };
    let title = move || match (asked.get(), ids.with(Vec::len)) {
        (Asked::Unsaved(_), 1) => "Delete this recording?".to_string(),
        (Asked::Unsaved(_), n) => format!("Delete {n} recordings?"),
        _ => "Close this recording?".to_string(),
    };
    let text = move || {
        let ids = ids.get();
        match (asked.get(), ids.as_slice()) {
            (Asked::Unsaved(_), [id]) if copy_of(state, *id).is_some() => {
                "It is not in Google Drive yet. Deleting it stops the upload."
            }
            (Asked::Unsaved(_), [_]) => "It is only in this browser. Deleting it is permanent.",
            (Asked::Unsaved(_), _) => "They are only in this browser. Deleting them is permanent.",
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
        // The length of one that is being made is in its row.
        let length =
            |id: u64, secs: f64| (recording != Some(id)).then(|| format_duration_compact(secs));
        let mut rows: Vec<(String, Option<String>)> = state.library.files().with(|files| {
            let asked = files.iter().filter(|f| ids.contains(&f.id));
            asked
                .map(|f| (f.name.clone(), length(f.id, shown_duration_secs(state, f))))
                .collect()
        });
        let listed = unsaved_list::shown();
        let asked = listed.iter().filter(|r| ids.contains(&r.id));
        rows.extend(asked.map(|r| (r.name.clone(), length(r.id, r.secs))));
        rows.into_iter()
            .map(|(name, length)| {
                view! {
                    <li>
                        <span class="close-name">{name}</span>
                        <span class="close-length">{length}</span>
                    </li>
                }
            })
            .collect_view()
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
                            {if is_listed() { "Delete" } else { "Close and delete" }}
                        </button>
                    </div>
                </Modal>
            }
        })
    }
}
