//! Closing a file with the × of its row in the file list. When that would delete a
//! recording, [`press`] asks first (`components/close_dialog.rs`).
//!
//! A closed file stays in `library.files` for [`UNDO_MS`] with a mark,
//! [`LoadedFile::closing`]: the list shows "Closed ..." with Undo in its place
//! (`file_sidebar/closed_row.rs`), and only then [`remove_file_at`] closes it. So Undo
//! has nothing to put back in the file, and what works on the file meanwhile (a save,
//! reading its annotations, a measurement) finds it as always. In exchange, code that
//! lists, counts or chooses files has to leave out a file with the mark.

use crate::components::file_sidebar::files_panel::remove_file_at;
use crate::file_status::FileStatus;
use crate::live_state::EntryPart;
use crate::record_to;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use crate::web_util::sleep_ms;
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use wasm_bindgen::prelude::*;
use web_sys::MouseEvent;

/// How long Undo can bring back a closed file.
const UNDO_MS: i32 = 10_000;
/// How long the end of that time is put off at a time while [`is_held`].
const HOLD_MS: i32 = 1_000;
const DOUBLE_CLICK_MS: f64 = 500.0;

/// The mark of a closed file that Undo can still bring back.
#[derive(Clone, Debug, PartialEq)]
pub struct Closing {
    /// Another number for each close, because a file can be closed again after Undo.
    serial: u32,
    /// The height in px that its row in the file list had.
    pub height: f64,
    /// It was the open file.
    was_open: bool,
    /// The file that was opened in its place, if there was one.
    instead: Option<u64>,
    /// It was among the files selected in the list.
    was_selected: bool,
    /// The open timeline had it.
    on_timeline: bool,
    /// The channel that was chosen for that timeline.
    track: Option<String>,
}

thread_local! {
    static UNDO_TIME: Cell<i32> = const { Cell::new(UNDO_MS) };
    static LAST_SERIAL: Cell<u32> = const { Cell::new(0) };
    static LAST_PRESS: Cell<Option<(f64, i32, i32)>> = const { Cell::new(None) };
    /// The live entries that will be closed when the mic has stopped.
    static STOPPING: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// The closed file over whose row the mouse was last moved.
    static POINTED_AT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// For tests: how long Undo can bring back a file that is closed from now on.
pub(crate) fn set_undo_time(ms: i32) {
    UNDO_TIME.set(ms);
}

/// What the dialog asks about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Asked {
    #[default]
    Nothing,
    /// The recording of this entry, whose × was pressed.
    One(u64),
    /// These recordings of the list "Kept in this browser"
    /// ([`crate::audio::unsaved_list`]).
    Unsaved(Vec<u64>),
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

/// Notes a press on a × or on Undo, for [`ignore_second_clicks`].
fn note_press(ev: &MouseEvent) {
    LAST_PRESS.set(Some((js_sys::Date::now(), ev.client_x(), ev.client_y())));
}

/// Nothing gets the second click of a double-click on a × or on Undo. The two are at the
/// same place, so each would take back what the other did. After a × that asks, the
/// second click is beside the dialog and would close it.
fn ignore_second_clicks() {
    const PX: i32 = 10;
    let on_click = Closure::<dyn Fn(MouseEvent)>::new(move |ev: MouseEvent| {
        let is_second = LAST_PRESS.get().is_some_and(|(at, x, y)| {
            js_sys::Date::now() - at < DOUBLE_CLICK_MS
                && (ev.client_x() - x).abs() <= PX
                && (ev.client_y() - y).abs() <= PX
        });
        if is_second && !by_key(&ev) {
            ev.stop_immediate_propagation();
            ev.prevent_default();
        }
    });
    if let Some(window) = web_sys::window() {
        let on_click = on_click.as_ref().unchecked_ref();
        let _ = window.add_event_listener_with_callback_and_bool("click", on_click, true);
    }
    on_click.forget();
}

/// The × of the entry `file_id` was pressed.
pub fn press(state: AppState, file_id: u64, ev: &MouseEvent) {
    note_press(ev);
    if is_stopping(file_id) {
        return;
    }
    let asks = untrack(|| {
        state.library.files().with(|files| {
            let file = files.iter().find(|f| f.id == file_id);
            file.is_some_and(|f| deletes(state, f))
        })
    });
    if asks {
        state.dialogs.close_asked().set(Asked::One(file_id));
    } else {
        close(state, file_id, by_key(ev));
    }
}

/// Undo was pressed in the row of the closed file `file_id`.
pub fn press_undo(state: AppState, file_id: u64, ev: &MouseEvent) {
    note_press(ev);
    undo(state, file_id);
    if by_key(ev) {
        focus_soon(format!("[data-file-id='{file_id}'] .file-item-close"));
    }
}

/// Whether a button was pressed with the keyboard.
pub fn by_key(ev: &MouseEvent) -> bool {
    ev.detail() == 0
}

/// Closes the entry `file_id`. The mic is stopped first when the entry is live: the end
/// of a recording and of listening need their entry. `by_key`: Undo gets the focus.
pub fn close(state: AppState, file_id: u64, by_key: bool) {
    if is_stopping(file_id) {
        return;
    }
    if state.live_entry_untracked() != Some(file_id) || !state.sound_in_untracked() {
        mark(state, file_id, by_key);
        return;
    }
    STOPPING.with_borrow_mut(|ids| ids.push(file_id));
    leptos::task::spawn_local(async move {
        if state.recording_now_untracked() {
            if state.monitor_waits_untracked() {
                // Monitor would start again in a new entry.
                crate::live_state::set_hearing(&state, false);
            }
            crate::audio::microphone::toggle_record(&state).await;
        } else if state.hearing_live_untracked() {
            // This takes the entry out of the list.
            crate::audio::microphone::toggle_listen(&state).await;
        }
        STOPPING.with_borrow_mut(|ids| ids.retain(|id| *id != file_id));
        mark(state, file_id, by_key);
    });
}

/// Whether × was pressed for the live entry `file_id` and the mic has not stopped yet.
/// Saving a long recording takes some time, and its row still has the ×.
fn is_stopping(file_id: u64) -> bool {
    STOPPING.with_borrow(|ids| ids.contains(&file_id))
}

/// Closes the entry `file_id` for the user, and for good after [`UNDO_MS`]. An entry that
/// only shows the mic has nothing that Undo could bring back.
fn mark(state: AppState, file_id: u64, by_key: bool) {
    let Some(idx) = state.file_idx_for_id(file_id) else {
        return;
    };
    if serial_of(state, file_id).is_some() {
        return;
    }
    let status = state
        .library
        .files()
        .with_untracked(|files| files.get(idx).map(|f| f.status));
    if status.is_some_and(FileStatus::is_mic_only) {
        remove_file_at(&state, idx);
        return;
    }
    let was_open = state.library.current_index().get_untracked() == Some(idx);
    let on_timeline = state.timeline.active().with_untracked(|t| {
        t.as_ref()
            .is_some_and(|t| t.segments.iter().any(|s| s.file_index == idx))
    });
    if was_open || on_timeline {
        crate::audio::playback::stop_any(&state);
    }
    let instead = was_open
        .then(|| nearest_open(state, idx, Some(idx)))
        .flatten();
    let selected = state.timeline.selected_file_indices();
    let serial = LAST_SERIAL.get() + 1;
    LAST_SERIAL.set(serial);
    let closing = Closing {
        serial,
        height: find(&format!("[data-file-id='{file_id}']"))
            .map_or(0.0, |row| row.get_bounding_client_rect().height()),
        was_open,
        instead: instead.and_then(|i| state.file_id_at(i)),
        was_selected: selected.with_untracked(|s| s.contains(&idx)),
        on_timeline,
        track: state.timeline.active_track().get_untracked(),
    };
    state.library.files().update(|files| {
        // Undo of a file closed before this one: the user has not chosen the file that is
        // opened now either.
        for before in files.iter_mut().filter_map(|f| f.closing.as_mut()) {
            if was_open && before.instead == Some(file_id) {
                before.instead = closing.instead;
            }
        }
        if let Some(f) = files.get_mut(idx) {
            f.closing = Some(closing);
        }
    });
    selected.update(|s| s.retain(|&i| i != idx));
    if on_timeline {
        crate::timeline::rebuild_active(&state);
    }
    if was_open {
        state.library.current_index().set(instead);
    }
    crate::cloud::recordings::closing_changed(file_id);
    if by_key {
        focus_soon(format!("[data-closing='{file_id}'] button"));
    }
    leptos::task::spawn_local(async move {
        sleep_ms(UNDO_TIME.get()).await;
        while serial_of(state, file_id) == Some(serial) {
            if !is_held(state, file_id) {
                if let Some(idx) = state.file_idx_for_id(file_id) {
                    remove_file_at(&state, idx);
                }
                return;
            }
            sleep_ms(HOLD_MS).await;
        }
    });
}

/// Brings back the closed file `file_id`. It is opened if it was open, unless the user has
/// opened another one since, or a timeline. Does nothing when the file is not closed.
pub fn undo(state: AppState, file_id: u64) {
    let Some(idx) = state.file_idx_for_id(file_id) else {
        return;
    };
    let mut closing = None;
    if serial_of(state, file_id).is_some() {
        state.library.files().update(|files| {
            closing = files.get_mut(idx).and_then(|f| f.closing.take());
        });
    }
    let Some(closing) = closing else {
        return;
    };
    let selected = state.timeline.selected_file_indices();
    if closing.was_selected && selected.with_untracked(|s| !s.is_empty()) {
        selected.update(|s| s.push(idx));
    }
    let has_timeline = state.timeline.active().with_untracked(Option::is_some);
    let open = state.library.current_index().get_untracked();
    if closing.on_timeline && (has_timeline || open.is_none()) {
        // The channel is no longer chosen when only this file had it.
        let track = state.timeline.active_track();
        if closing.track.is_some() && track.with_untracked(Option::is_none) {
            track.set(closing.track);
        }
        crate::timeline::rebuild_active(&state);
    }
    let open = open.and_then(|i| state.file_id_at(i));
    if closing.was_open && !has_timeline && (open.is_none() || open == closing.instead) {
        state.library.current_index().set(Some(idx));
    }
    crate::cloud::recordings::closing_changed(file_id);
}

/// Whether file `file_id` was closed, and Undo can still bring it back. Not tracked.
pub fn is_closing(state: AppState, file_id: u64) -> bool {
    serial_of(state, file_id).is_some()
}

fn serial_of(state: AppState, file_id: u64) -> Option<u32> {
    state.library.files().with_untracked(|files| {
        let file = files.iter().find(|f| f.id == file_id)?;
        file.closing.as_ref().map(|c| c.serial)
    })
}

/// The place in the list of the file to open where the one at `idx` was to be opened:
/// `idx`, or the nearest one before it that is not closed, or else the nearest one after.
/// Never `except`.
pub fn nearest_open(state: AppState, idx: usize, except: Option<usize>) -> Option<usize> {
    state.library.files().with_untracked(|files| {
        let is_open =
            |i: &usize| except != Some(*i) && files.get(*i).is_some_and(|f| f.closing.is_none());
        let before = (0..=idx).rev().find(is_open);
        before.or_else(|| (idx + 1..files.len()).find(is_open))
    })
}

/// Whether the closed file `file_id` can't leave the list yet. The user is at its row, or
/// something still works on it or on places in the list.
fn is_held(state: AppState, file_id: u64) -> bool {
    let row = find(&format!("[data-closing='{file_id}']"));
    let is = |selector: &str| {
        let row = row.as_ref();
        row.is_some_and(|row| row.matches(selector).unwrap_or(false))
    };
    // After the press on ×, the mouse is over the row without the user being at it.
    let is_pointed_at = POINTED_AT.get() == Some(file_id) && is(":hover");
    let is_loading = state.library.files().with_untracked(|files| {
        let file = files.iter().find(|f| f.id == file_id);
        file.is_some_and(|f| f.loading_id.is_some())
    });
    let saving = state.library.saving_recordings();
    // With the keyboard, the rows under this one would move away from the focus.
    let in_list = find(".file-item :focus-visible, .file-closed :focus-visible").is_some();
    is_pointed_at
        || in_list
        || is(":focus-within")
        || is_loading
        || state.being_saved_untracked(file_id)
        || saving.with_untracked(|ids| ids.contains(&file_id))
        || state.export.progress().with_untracked(Option::is_some)
}

/// The mouse moved over the row of the closed file `file_id`.
pub fn pointed_at(file_id: u64) {
    POINTED_AT.set(Some(file_id));
}

/// A closed file that is opened again, from any list or menu, is no longer closed.
pub fn watch(state: AppState) {
    ignore_second_clicks();
    Effect::new(move |_| {
        let open = state.library.current_index().get();
        if let Some(id) = open.and_then(|i| state.file_id_at(i)) {
            undo(state, id);
        }
    });
}

fn find(selector: &str) -> Option<web_sys::Element> {
    let document = web_sys::window()?.document()?;
    document.query_selector(selector).ok().flatten()
}

/// Gives the focus to `selector` once the list is drawn again.
fn focus_soon(selector: String) {
    request_animation_frame(move || {
        let element = find(&selector).and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
        if let Some(element) = element {
            let _ = element.focus();
        }
    });
}
