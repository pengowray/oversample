//! Undo for closing a file with the × in its file list row.
//!
//! Closing removes the file's `LoadedFile` from `library.files`, and a toast
//! offers Undo, which puts the same `LoadedFile` back. Everything else the
//! app keeps about a file is keyed by its `LoadedFile::id` and stays in place
//! when the file closes: the annotation store, `library.per_file_view`
//! (scroll position and frequency focus), noise floors, display DC offsets,
//! and classifier results. So putting back the file with the same id also
//! brings all of that back. Code that removes id-keyed state when a file
//! closes must also put it back here.
//!
//! State keyed by a file's position in the list (current file, live capture
//! file, multi-select, timeline, tile caches) is shifted on insert the same
//! way `files_panel::remove_file_at` shifts it on removal.
//!
//! Only the most recently closed file is held, and only while its toast is
//! on screen, because recordings can take hundreds of MB.

use crate::audio::playback;
use crate::state::store_fields::*;
use crate::state::{
    ActionToast, AppState, FileSettings, FocusSnapshot, LoadedFile, Selection, ViewPos,
};
use leptos::prelude::*;
use std::cell::RefCell;
use std::sync::Arc;

/// How long the toast for a closed file stays on screen, in ms. The timer
/// pauses while the pointer is over the toast or it has keyboard focus.
///
/// 10 s: the toast is at the top of the main area and the × is in the file
/// list on the left, so the pointer has to cross most of the screen, and a
/// long file name takes a few seconds to read. The toast for an unsaved
/// recording has no time limit (see `offer_undo`).
pub const UNDO_TOAST_MS: u32 = 10_000;

/// A closed file and what is needed to put it back as it was.
pub struct ClosedFile {
    pub file: LoadedFile,
    /// Its index in `library.files` before it closed.
    pub index: usize,
    pub was_current: bool,
    /// It was in the multi-select (`timeline.selected_file_indices`).
    pub was_selected: bool,
    /// The ids of the other files in the multi-select: the multi-select that
    /// the close left. Undo adds the file back to the multi-select only if it
    /// is still this one (see [`undo_reselects`]).
    pub selection_left: Vec<u64>,
    /// A timeline view was open when it closed.
    pub timeline_was_open: bool,
    /// The timeline's multitrack track (`timeline.active_track`) when it
    /// closed, put back if Undo brings back a timeline that the close ended.
    pub active_track: Option<String>,
    /// The time/frequency selection, when the file was current.
    pub selection: Option<Selection>,
    /// The selected annotations, when the file was current.
    pub selected_annotations: Vec<crate::annotations::AnnotationId>,
}

thread_local! {
    /// The most recently closed file, while its Undo toast is on screen. Not
    /// in `AppState` because nothing is drawn from it and it can be large.
    static HELD: RefCell<Option<ClosedFile>> = const { RefCell::new(None) };
}

/// The name of the file held for Undo, if any (for the e2e test hook).
pub fn held_name() -> Option<String> {
    HELD.with(|h| h.borrow().as_ref().map(|c| c.file.name.clone()))
}

/// True while file `id` is closed and held for Undo.
pub fn is_held(id: u64) -> bool {
    HELD.with(|h| h.borrow().as_ref().map(|c| c.file.id) == Some(id))
}

/// The list index of file `id`. While the file is closed but held for Undo,
/// this waits (checking every 500 ms) until Undo puts it back or the file is
/// let go. `None` once the file is closed for good.
///
/// For background jobs that work on one file: streaming decode, the overview
/// image, the annotation sidecar load. A job that ended when its file closed
/// would leave the file without that work after Undo, since nothing starts
/// the job again.
pub async fn file_index_or_wait(state: &AppState, id: u64) -> Option<usize> {
    loop {
        if let Some(i) = state.file_idx_for_id(id) {
            return Some(i);
        }
        if !is_held(id) {
            return None;
        }
        crate::web_util::sleep_ms(500).await;
    }
}

// ── Index arithmetic ─────────────────────────────────────────────────────────
// Pure functions, so they can be unit tested. `files_panel::remove_file_at`
// and `reconcile_after_file_removed` use the removal half.

/// A stored file index after the file at `removed` was removed: `None` if it
/// was that file, one lower if it was after it.
pub fn index_after_remove(idx: usize, removed: usize) -> Option<usize> {
    if idx == removed {
        None
    } else if idx > removed {
        Some(idx - 1)
    } else {
        Some(idx)
    }
}

/// A stored file index after a file was inserted at `at`: one higher if it
/// was at `at` or after it.
pub fn index_after_insert(idx: usize, at: usize) -> usize {
    if idx >= at {
        idx + 1
    } else {
        idx
    }
}

/// The multi-select after the file at `removed` was removed.
pub fn selection_after_remove(sel: &mut Vec<usize>, removed: usize) {
    let shifted: Vec<usize> = sel
        .iter()
        .filter_map(|&x| index_after_remove(x, removed))
        .collect();
    *sel = shifted;
}

/// The multi-select after a file was inserted at `at`. `select` adds the
/// inserted file to it.
pub fn selection_after_insert(sel: &mut Vec<usize>, at: usize, select: bool) {
    for x in sel.iter_mut() {
        *x = index_after_insert(*x, at);
    }
    if select && !sel.contains(&at) {
        sel.push(at);
    }
}

/// Whether Undo makes the file current: when it was current, or when no file
/// is current (the close emptied the list). Never while a timeline is open:
/// in a timeline no file is current, and a current file would put its own
/// title and frequency axis over the timeline.
pub fn undo_makes_current(was_current: bool, any_current: bool, timeline_open: bool) -> bool {
    !timeline_open && (was_current || !any_current)
}

/// Whether Undo puts the file back in the multi-select: only when it was in
/// it and the multi-select now holds the same files as the close left
/// (`left`, file ids). A plain click on a row clears the multi-select, and a
/// file put back into a multi-select the user has since left would be
/// highlighted on its own.
pub fn undo_reselects(was_selected: bool, left: &[u64], now: &[u64]) -> bool {
    if !was_selected {
        return false;
    }
    let mut a = left.to_vec();
    let mut b = now.to_vec();
    a.sort_unstable();
    b.sort_unstable();
    a == b
}

/// Where to put a closed file back: its old index, or the end of the list if
/// the list is shorter now. `busy[j]` is true for a file that async code
/// still finds by its index (one still loading, or the live capture file).
/// Inserting before a busy file would move it to another index, so the file
/// goes after the last busy file instead.
pub fn insert_position(old: usize, busy: &[bool]) -> usize {
    let at = old.min(busy.len());
    match busy.iter().rposition(|&b| b) {
        Some(last) if last >= at => last + 1,
        _ => at,
    }
}

// ── Close and Undo ───────────────────────────────────────────────────────────

/// Clear every cache keyed by a file's index. Needed whenever files move to
/// another index (a file removed or inserted before them), because a moved
/// file would otherwise get its old neighbour's tiles under the reused index.
/// The tile caches refill by drawing the visible tiles again.
pub(crate) fn clear_positional_caches(state: &AppState) {
    crate::canvas::tile_cache::clear_all_caches();
    crate::canvas::spectral_store::clear();
    state
        .gain
        .selection_peak_cache()
        .set(crate::audio::peak::PeakCache::default());
}

/// Copy the file at `i` and what Undo needs to put it back, before it is
/// removed. `None` for files that Undo does not cover: the live listening
/// file (it holds no recording) and a file still loading (its loader finds
/// it by index, and a copy taken now would be half loaded).
pub fn capture(state: &AppState, i: usize) -> Option<ClosedFile> {
    let mut file = state
        .library
        .files()
        .with_untracked(|files| files.get(i).cloned())?;
    if file.is_live_listen || file.loading_id.is_some() {
        return None;
    }
    let was_current = state.library.current_index().get_untracked() == Some(i);
    if was_current {
        // The current file's settings, scroll position and focus are in the
        // global signals. The file-switch Effect in app.rs saves them only
        // for a file that is still in the list, so save them here.
        file.settings = FileSettings::from_state(state);
        let pos = ViewPos {
            scroll_offset: state.view.scroll_offset().get_untracked(),
            zoom_level: state.view.zoom_level().get_untracked(),
        };
        let user_range = state
            .viewmode
            .focus_stack()
            .with_untracked(|s| s.user_range());
        state.library.per_file_view().update(|m| {
            let entry = m.entry(file.id).or_default();
            entry.view = Some(pos);
            entry.focus = Some(FocusSnapshot {
                user_range,
                overrides: Vec::new(),
            });
        });
    }
    let sel = state.timeline.selected_file_indices().get_untracked();
    let selection_left = state.library.files().with_untracked(|files| {
        sel.iter()
            .filter(|&&j| j != i)
            .filter_map(|&j| files.get(j).map(|f| f.id))
            .collect()
    });
    Some(ClosedFile {
        file,
        index: i,
        was_current,
        was_selected: sel.contains(&i),
        selection_left,
        timeline_was_open: state.timeline.active().with_untracked(|t| t.is_some()),
        active_track: state.timeline.active_track().get_untracked(),
        selection: if was_current {
            state.interaction.selection().get_untracked()
        } else {
            None
        },
        selected_annotations: if was_current {
            state.annotations.selected_ids().get_untracked()
        } else {
            Vec::new()
        },
    })
}

/// Hold `closed` (dropping any file held before) and show the toast that
/// offers Undo. `from_keyboard` moves focus to the Undo button, because the
/// × that had focus went with its row.
pub fn offer_undo(state: &AppState, closed: ClosedFile, from_keyboard: bool) {
    let id = closed.file.id;
    // The same rule as the "*" in the file row: on the desktop app a
    // recording is already on disk.
    let unsaved = closed.file.is_recording && !state.is_tauri;
    let text = format!("Closed {}", closed.file.name);
    HELD.with(|h| *h.borrow_mut() = Some(closed));
    let state_press = *state;
    state.show_action_toast(ActionToast {
        id: 0,
        text,
        warning: unsaved.then(|| "Not saved".to_string()),
        button: "Undo".to_string(),
        // An unsaved recording is lost for good once its toast goes, so that
        // toast stays until the user presses Undo or dismisses it.
        timeout_ms: if unsaved { None } else { Some(UNDO_TOAST_MS) },
        focus_button: from_keyboard,
        on_press: Arc::new(move |kb| undo(&state_press, id, kb)),
        on_close: Arc::new(move || drop_held(id)),
    });
}

/// Forget the held file if it is file `id`. Checked by id because the toast
/// of an earlier close runs this when a later close replaces it.
fn drop_held(id: u64) {
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        if h.as_ref().map(|c| c.file.id) == Some(id) {
            *h = None;
        }
    });
}

/// Put held file `id` back in the list.
fn undo(state: &AppState, id: u64, from_keyboard: bool) {
    let Some(closed) = HELD.with(|h| {
        let mut h = h.borrow_mut();
        if h.as_ref().map(|c| c.file.id) == Some(id) {
            h.take()
        } else {
            None
        }
    }) else {
        return;
    };
    let ClosedFile {
        file,
        index,
        was_current,
        was_selected,
        selection_left,
        timeline_was_open,
        active_track,
        selection,
        selected_annotations,
    } = closed;

    let live_idx = state.mic.live_file_idx().get_untracked();
    let busy: Vec<bool> = state.library.files().with_untracked(|files| {
        files
            .iter()
            .enumerate()
            .map(|(j, f)| f.loading_id.is_some() || f.is_live_listen || live_idx == Some(j))
            .collect()
    });
    let at = insert_position(index, &busy);
    let current = state.library.current_index().get_untracked();
    let timeline_open = state.timeline.active().with_untracked(|t| t.is_some());
    let make_current = undo_makes_current(was_current, current.is_some(), timeline_open);
    let selected_now: Vec<u64> = state
        .timeline
        .selected_file_indices()
        .with_untracked(|sel| {
            state.library.files().with_untracked(|files| {
                sel.iter()
                    .filter_map(|&j| files.get(j).map(|f| f.id))
                    .collect()
            })
        });
    let reselect = undo_reselects(was_selected, &selection_left, &selected_now);
    // Playback belongs to the current file, as when the file was closed.
    if make_current && state.playback.is_playing().get_untracked() {
        playback::stop(state);
    }

    state.library.files().update(|files| files.insert(at, file));
    state.library.current_index().set(if make_current {
        Some(at)
    } else {
        current.map(|c| index_after_insert(c, at))
    });
    if let Some(l) = live_idx {
        state
            .mic
            .live_file_idx()
            .set(Some(index_after_insert(l, at)));
    }
    reconcile_after_file_inserted(
        state,
        at,
        reselect,
        (timeline_was_open && reselect).then_some(active_track),
    );

    // The file-switch Effect in app.rs restores the file's settings, scroll
    // position and focus, and clears the annotation selection. Put the
    // selections back after it has run: Effects run before a timeout.
    let state = *state;
    leptos::task::spawn_local(async move {
        crate::web_util::yield_now().await;
        if was_current {
            state.interaction.selection().set(selection);
            state.annotations.selected_ids().set(selected_annotations);
        }
        // Give keyboard focus back to the row's ×, where it was before the
        // close: the Undo button that had it has gone with the toast.
        if from_keyboard {
            focus_close_button(id);
        }
    });
}

/// Reconcile index-keyed state after a file was inserted at `at`: the
/// positional caches, the multi-select and the timeline. Does for an insert
/// what `files_panel::reconcile_after_file_removed` does for a removal.
/// `current_index` and `mic.live_file_idx` are the caller's job.
///
/// `select` adds the inserted file to the multi-select. `reopen_timeline`
/// is `Some(track)` when the file was in a timeline that should come back
/// with it, with the timeline's track when it closed.
fn reconcile_after_file_inserted(
    state: &AppState,
    at: usize,
    select: bool,
    reopen_timeline: Option<Option<String>>,
) {
    clear_positional_caches(state);
    state
        .timeline
        .selected_file_indices()
        .update(|sel| selection_after_insert(sel, at, select));
    // Timeline segments hold file indices, so rebuild it. A timeline that
    // the close took down (fewer than 2 files left) comes back too, with the
    // track it had.
    let open = state.timeline.active().with_untracked(|t| t.is_some());
    if open || reopen_timeline.is_some() {
        let sel = state.timeline.selected_file_indices().get_untracked();
        let rebuilt = state
            .library
            .files()
            .with_untracked(|files| crate::timeline::TimelineView::from_files(&sel, files));
        if rebuilt.is_none() {
            state.timeline.active_track().set(None);
        } else if let (false, Some(track)) = (open, reopen_timeline) {
            state.timeline.active_track().set(track);
        }
        state.timeline.active().set(rebuilt);
    }
}

fn focus_close_button(file_id: u64) {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let selector = format!(".file-item[data-file-id=\"{file_id}\"] .file-item-close");
    if let Ok(Some(el)) = doc.query_selector(&selector) {
        use wasm_bindgen::JsCast;
        if let Ok(el) = el.dyn_into::<web_sys::HtmlElement>() {
            let _ = el.focus();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list after removing `removed` from `0..n` and putting it back at
    /// `insert_position(removed, ..)` with no busy files is the original list.
    #[test]
    fn remove_then_insert_restores_every_index() {
        for n in 1..6 {
            for removed in 0..n {
                let at = insert_position(removed, &vec![false; n - 1]);
                assert_eq!(at, removed);
                for idx in 0..n {
                    let back = index_after_remove(idx, removed).map(|i| index_after_insert(i, at));
                    if idx == removed {
                        assert_eq!(back, None);
                    } else {
                        assert_eq!(back, Some(idx), "n={n} removed={removed} idx={idx}");
                    }
                }
            }
        }
    }

    #[test]
    fn multi_select_round_trip() {
        let original = vec![4, 0, 2, 3];
        let mut sel = original.clone();
        selection_after_remove(&mut sel, 2);
        assert_eq!(sel, vec![3, 0, 2]);
        selection_after_insert(&mut sel, 2, true);
        let mut got = sel.clone();
        got.sort_unstable();
        let mut want = original.clone();
        want.sort_unstable();
        assert_eq!(got, want);
    }

    #[test]
    fn multi_select_insert_without_select_only_shifts() {
        let mut sel = vec![0, 1, 2];
        selection_after_insert(&mut sel, 1, false);
        assert_eq!(sel, vec![0, 2, 3]);
    }

    #[test]
    fn multi_select_insert_shifts_before_adding() {
        let mut sel = vec![1];
        selection_after_insert(&mut sel, 1, true);
        // The old 1 moved to 2, and the inserted file is 1.
        assert_eq!(sel, vec![2, 1]);
    }

    #[test]
    fn index_after_insert_shifts_at_and_after() {
        assert_eq!(index_after_insert(0, 1), 0);
        assert_eq!(index_after_insert(1, 1), 2);
        assert_eq!(index_after_insert(5, 1), 6);
        assert_eq!(index_after_insert(3, 0), 4);
    }

    #[test]
    fn index_after_remove_drops_the_removed_file() {
        assert_eq!(index_after_remove(2, 2), None);
        assert_eq!(index_after_remove(3, 2), Some(2));
        assert_eq!(index_after_remove(1, 2), Some(1));
    }

    #[test]
    fn undo_makes_current_only_outside_a_timeline() {
        // It was current: it is current again.
        assert!(undo_makes_current(true, true, false));
        // The close emptied the list: it becomes current.
        assert!(undo_makes_current(false, false, false));
        // Another file is current: that file stays current.
        assert!(!undo_makes_current(false, true, false));
        // A timeline is open, where no file is current: none becomes current.
        assert!(!undo_makes_current(false, false, true));
        assert!(!undo_makes_current(true, false, true));
    }

    #[test]
    fn undo_reselects_only_into_the_multi_select_the_close_left() {
        // A 3-file timeline lost file 2; files 1 and 3 are still selected.
        assert!(undo_reselects(true, &[1, 3], &[3, 1]));
        // The user clicked a row, which cleared the multi-select.
        assert!(!undo_reselects(true, &[1], &[]));
        // The user made another multi-select.
        assert!(!undo_reselects(true, &[1], &[1, 4]));
        // It was not in the multi-select.
        assert!(!undo_reselects(false, &[1, 3], &[1, 3]));
        // It was the only file selected, and nothing has been selected since.
        assert!(undo_reselects(true, &[], &[]));
    }

    #[test]
    fn insert_position_uses_old_index_or_end_of_list() {
        assert_eq!(insert_position(0, &[]), 0);
        assert_eq!(insert_position(3, &[false, false]), 2);
        assert_eq!(insert_position(1, &[false, false, false]), 1);
    }

    #[test]
    fn insert_position_goes_after_busy_files() {
        // A file still loading at index 2: the old index 1 would move it.
        assert_eq!(insert_position(1, &[false, false, true]), 3);
        // A busy file before the old index does not move.
        assert_eq!(insert_position(2, &[true, false, false]), 2);
        // A busy file exactly at the old index moves too.
        assert_eq!(insert_position(1, &[false, true, false]), 2);
        // Several busy files: after the last one.
        assert_eq!(insert_position(0, &[true, false, true, false]), 3);
    }
}
