//! Marks: temporary, numbered places in the open recording, to find a moment again.
//!
//! The Mark button and M add one at the time shown beside the play controls
//! (`playback::position`), also while recording. They are drawn as numbered flags over
//! the main view and the overview (`components::mark_flags`) and listed in the Mark
//! button's menu. "Keep as annotations" turns them into markers, which are saved with
//! the recording. Marks themselves are not saved. `state.viewmode.bookmarks` has them.

use crate::audio::playback;
use crate::components::overflow_menu::insert_markers;
use crate::state::store_fields::*;
use crate::state::{AppState, Bookmark};
use leptos::prelude::*;

/// Marks closer than this (s) are the same mark.
const SAME_S: f64 = 0.001;

/// Adds a mark at the time shown beside the play controls.
pub fn add(state: &AppState) {
    let time = playback::position(state);
    state
        .viewmode
        .bookmarks()
        .update(|marks| insert(marks, time));
}

fn insert(marks: &mut Vec<Bookmark>, time: f64) {
    let at = marks.partition_point(|m| m.time < time);
    let near = |m: Option<&Bookmark>| m.is_some_and(|m| (m.time - time).abs() < SAME_S);
    if !near(marks.get(at)) && !near(at.checked_sub(1).and_then(|i| marks.get(i))) {
        marks.insert(at, Bookmark { time });
    }
}

/// Shows the mark at `time`, and puts the playhead there. While the mic is on the view
/// only scrolls.
pub fn go_to(state: &AppState, time: f64) {
    let live = state.sound_in_untracked() && untrack(|| state.live_view_shown());
    if !live && playback::can_play_untracked(state) {
        playback::play_at(state, time);
    } else {
        playback::show_time(state, time);
    }
}

/// Removes the mark at `index` in time order.
pub fn remove(state: &AppState, index: usize) {
    state.viewmode.bookmarks().update(|marks| {
        if index < marks.len() {
            marks.remove(index);
        }
    });
}

pub fn remove_all(state: &AppState) {
    state.viewmode.bookmarks().set(Vec::new());
}

/// Turns the marks into marker annotations of the open recording.
pub fn keep_as_annotations(state: &AppState) {
    let times: Vec<f64> = state
        .viewmode
        .bookmarks()
        .with_untracked(|marks| marks.iter().map(|m| m.time).collect());
    let kept = insert_markers(state, &times).len();
    if kept == 0 {
        return;
    }
    remove_all(state);
    state.show_info_toast(if kept == 1 {
        "Kept 1 mark as an annotation".to_string()
    } else {
        format!("Kept {kept} marks as annotations")
    });
}

/// "2 marks", on the Mark button.
pub fn count_text(count: usize) -> String {
    match count {
        0 => "No marks".to_string(),
        1 => "1 mark".to_string(),
        n => format!("{n} marks"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_in_time_order_and_a_place_has_one() {
        let mut marks = Vec::new();
        for t in [2.0, 1.0, 3.0, 2.0004, 1.9996, 0.0] {
            insert(&mut marks, t);
        }
        let times: Vec<f64> = marks.iter().map(|m| m.time).collect();
        assert_eq!(times, [0.0, 1.0, 2.0, 3.0]);
    }
}
