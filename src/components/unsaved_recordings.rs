//! "Kept in this browser", over the file list: the recordings of earlier visits that are
//! not saved ([`crate::audio::unsaved_list`]). The Record menu's "To this browser" and the
//! label over an unsaved recording use the same words, so that the user has read them
//! before the next visit. Deleting asks first (`close_dialog.rs`).

use crate::audio::unsaved_list::{self, UnsavedRecording};
use crate::closing::Asked;
use crate::cloud::recordings::{copy_of, CopyState};
use crate::components::recording_uploads::state_text;
use crate::format_time::format_duration_compact;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// Rows shown before "Show all", so that the file list stays in view.
const ROWS: usize = 3;

/// The ids of the recordings that "Delete all" deletes: not saved, and not on their way
/// to Google Drive, because that would end their upload. Reactive.
fn deletable(state: AppState) -> Vec<u64> {
    let rows = unsaved_list::shown();
    let deleted = rows
        .iter()
        .filter(|r| !r.saved && copy_of(state, r.id).is_none());
    deleted.map(|r| r.id).collect()
}

#[component]
pub fn UnsavedRecordings(
    /// "Show all" was pressed. The file panel has it, because this is made again when a
    /// file opens.
    all: RwSignal<bool>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let rows = Memo::new(|_| unsaved_list::shown());
    let count = Memo::new(move |_| rows.with(Vec::len));
    let can_delete = Memo::new(move |_| deletable(state).len());
    let listed = move || {
        let mut rows = rows.get();
        if !all.get() {
            rows.truncate(ROWS);
        }
        rows
    };
    let delete_all = move |_| {
        state
            .dialogs
            .close_asked()
            .set(Asked::Unsaved(untrack(|| deletable(state))))
    };
    let open_all = move |_| {
        let ids = rows.with_untracked(|rows| rows.iter().map(|r| r.id).collect());
        unsaved_list::open(state, ids);
    };
    view! {
        <Show when=move || count.get() != 0>
            <section class="unsaved-list" aria-label="Recordings kept in this browser">
                <div class="unsaved-list-title">
                    {move || match count.get() {
                        1 => "1 recording kept in this browser".to_string(),
                        n => format!("{n} recordings kept in this browser"),
                    }}
                </div>
                <For
                    each=listed
                    // A row is made again when it changes.
                    key=|row| (row.id, row.saved)
                    children=move |row| view! { <Row row /> }
                />
                <Show when=move || { count.get() > ROWS }>
                    <button
                        class="setting-btn unsaved-list-more"
                        aria-expanded=move || all.get().to_string()
                        on:click=move |_| all.update(|all| *all = !*all)
                    >
                        {move || if all.get() {
                            "Show fewer".to_string()
                        } else {
                            format!("Show all {}", count.get())
                        }}
                    </button>
                </Show>
                <Show when=move || { count.get() > 1 }>
                    <div class="unsaved-list-all">
                        <button class="setting-btn" on:click=open_all>"Open all"</button>
                        <Show when=move || { can_delete.get() > 1 }>
                            <button class="setting-btn" on:click=delete_all>"Delete all"</button>
                        </Show>
                    </div>
                </Show>
            </section>
        </Show>
    }
}

#[component]
fn Row(row: UnsavedRecording) -> impl IntoView {
    let state = expect_context::<AppState>();
    let UnsavedRecording {
        id,
        name,
        secs,
        note,
        saved,
        ..
    } = row;
    let copy = Memo::new(move |_| copy_of(state, id));
    let status = move || match copy.get() {
        Some(CopyState::Saved(_)) => Some("Saved to Google Drive".to_string()),
        Some(copy) => Some(format!("Google Drive: {}", state_text(&copy))),
        None => saved.then(|| "Downloaded".to_string()),
    };
    let facts = move || {
        let length = Some(format_duration_compact(secs));
        let facts = [length, note.clone(), status()];
        facts
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" \u{b7} ")
    };
    let delete = move |_| {
        if saved {
            unsaved_list::delete(state, &[id]);
        } else {
            state.dialogs.close_asked().set(Asked::Unsaved(vec![id]));
        }
    };
    view! {
        <div class="unsaved-row" data-file-id=id.to_string()>
            // On its own line: names differ only in their last digits.
            <div class="unsaved-row-name" title=name.clone()>{name.clone()}</div>
            <div class="unsaved-row-note">{facts}</div>
            <div class="unsaved-row-buttons">
                <button
                    class="setting-btn"
                    on:click=move |_| unsaved_list::open(state, vec![id])
                >"Open"</button>
                <button
                    class="setting-btn"
                    on:click=move |_| unsaved_list::download(id)
                >"Download"</button>
                <button class="setting-btn" on:click=delete>
                    {if saved { "Remove" } else { "Delete" }}
                </button>
            </div>
        </div>
    }
}
