//! The next and the previous annotation, pulse or call, and which call is
//! shown.

use super::{find, lock, locked_here, play_moment, pulses, Item, Kind, Part};
use crate::annotations::{AnnotationId, AnnotationKind};
use crate::pip::focus::visible_range;
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState};
use leptos::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Previous,
    Next,
}

/// Which of the items that start at `starts` (seconds, in time order) comes
/// `dir` of the one that starts at `from`.
fn beside(starts: impl Iterator<Item = f64>, from: f64, dir: Dir) -> Option<usize> {
    // Times go through samples, which moves them by up to half of one.
    const SAME_S: f64 = 2e-4;
    let mut last_before = None;
    for (i, s) in starts.enumerate() {
        if s > from + SAME_S {
            return match dir {
                Dir::Next => Some(i),
                Dir::Previous => last_before,
            };
        }
        if s < from - SAME_S {
            last_before = Some(i);
        }
    }
    last_before.filter(|_| dir == Dir::Previous)
}

/// The item at `t`: while playing the newest one that has begun, else the
/// nearest one. `items` (start and end) are in time order.
pub fn at_moment(items: impl Iterator<Item = (f64, f64)>, t: f64, playing: bool) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, (start, end)) in items.enumerate() {
        if playing {
            if start > t {
                break;
            }
            best = Some((i, 0.0));
        } else {
            let away = (start - t).max(t - end).max(0.0);
            if best.is_none_or(|(_, b)| away < b) {
                best = Some((i, away));
            }
        }
    }
    best.map(|(i, _)| i)
}

/// The call in the Call detection tab that is shown: while playing the newest
/// one that has begun, else the one picked in the list, else the nearest to
/// the play position. Tracked.
pub(super) fn call_now(state: AppState) -> Option<Item> {
    if !searched(state) {
        return None;
    }
    let playing = state.playback.is_playing().get();
    let picked = state.call_detection.selected_index().get();
    let index = match picked.filter(|_| !playing) {
        Some(i) => i,
        None => {
            let t = play_moment(state);
            // Before the first call has begun it is the first one.
            state
                .call_detection
                .detected()
                .with(|calls| at_moment(calls.iter().map(|c| (c.start_s, c.end_s)), t, playing))
                .unwrap_or(0)
        }
    };
    state
        .call_detection
        .detected()
        .with(|calls| calls.get(index).map(call_item))
}

/// The in-built call detection has run on the open recording. Tracked.
pub fn searched(state: AppState) -> bool {
    let open = state.current_file_id_tracked();
    open.is_some() && state.detected_on() == open
}

fn call_item(c: &crate::dsp::call_detect::DetectedCall) -> Item {
    Item {
        start_s: c.start_s,
        end_s: c.end_s,
        band: Some((
            f64::from(c.event.min_freq_hz),
            f64::from(c.event.max_freq_hz),
        )),
    }
}

/// The regions annotated in the open recording, in time order.
fn annotated(state: AppState) -> Vec<(AnnotationId, Item)> {
    let Some(file) = state.current_file_id() else {
        return Vec::new();
    };
    let mut all: Vec<_> = state.annotations.store().with_untracked(|store| {
        store.get(file).map_or(Vec::new(), |set| {
            set.annotations
                .iter()
                .filter_map(|a| match &a.kind {
                    AnnotationKind::Region(r) => Some((
                        a.id.clone(),
                        Item {
                            start_s: r.time_start,
                            end_s: r.time_end,
                            band: r.freq_low.zip(r.freq_high),
                        },
                    )),
                    _ => None,
                })
                .collect()
        })
    });
    all.sort_by(|a, b| a.1.start_s.total_cmp(&b.1.start_s));
    all
}

/// Show the item `dir` of `part`, which is an annotation, a pulse or a call.
/// While the recording plays it is also locked, as the next moment would
/// bring another one.
pub fn step(state: AppState, part: &Part, dir: Dir) {
    let from = part.secs().0;
    match part.kind {
        Kind::Annotation => {
            let all = annotated(state);
            let Some(i) = beside(all.iter().map(|a| a.1.start_s), from, dir) else {
                return;
            };
            let (id, item) = all[i].clone();
            state.annotations.selected_ids().set(vec![id]);
            state
                .interaction
                .active_focus()
                .set(Some(ActiveFocus::Annotations));
            stepped_to(state, part, item);
        }
        Kind::Call => {
            let found = state.call_detection.detected().with_untracked(|calls| {
                let i = beside(calls.iter().map(|c| c.start_s), from, dir)?;
                Some((i, call_item(&calls[i])))
            });
            if let Some((i, item)) = found {
                state.call_detection.selected_index().set(Some(i));
                stepped_to(state, part, item);
            }
        }
        Kind::Pulse => pulses::step(state, part.clone(), dir),
        _ => {}
    }
}

/// `item` is the one shown now, in place of `part`.
pub(super) fn stepped_to(state: AppState, part: &Part, item: Item) {
    show(state, &item);
    if untrack(|| locked_here(state)).is_some() || state.playback.is_playing().get_untracked() {
        lock(state, &Part::of_item(part.kind, part.sound.clone(), &item));
    }
}

/// Scroll the main view to `item` when it is not in view. A view that follows
/// the play position stays.
pub fn show(state: AppState, item: &Item) {
    if state.playback.is_playing().get_untracked() {
        return;
    }
    let Some((from, to)) = visible_range(state) else {
        return;
    };
    if item.start_s < from || item.end_s.min(item.start_s + (to - from)) > to {
        let middle = (item.start_s + item.end_s) / 2.0;
        let scroll = (middle - (to - from) / 2.0).max(0.0);
        state.view.scroll_offset().set(scroll);
    }
}

/// Whether there is an item `dir` of `part`. `None` when that is not known
/// without a search (pulses). Tracked.
pub fn has(state: AppState, part: &Part, dir: Dir) -> Option<bool> {
    let from = part.secs().0;
    match part.kind {
        Kind::Annotation => {
            state.annotations.store().track();
            let all = annotated(state);
            Some(beside(all.iter().map(|a| a.1.start_s), from, dir).is_some())
        }
        Kind::Call => Some(
            state
                .call_detection
                .detected()
                .with(|calls| beside(calls.iter().map(|c| c.start_s), from, dir).is_some()),
        ),
        Kind::Pulse => state.region.no_more().with(|n| {
            let n = n.as_ref()?;
            let here = n.dir == dir
                && n.start == part.start
                && n.sound == part.sound.id()
                && n.band == pulses::band(state, part.sound.key.rate);
            here.then_some(false)
        }),
        _ => None,
    }
}

/// The part to select, annotate or zoom to now. Not tracked.
pub fn part_now(state: AppState) -> Option<Part> {
    untrack(|| {
        let needs = super::tabs::needs(state.panels.right_tab().get())?;
        find(state, needs).ok().map(|f| f.part)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_and_previous() {
        let starts = [1.0, 2.0, 2.0, 5.0];
        let go = |from, dir| beside(starts.into_iter(), from, dir);
        assert_eq!(go(1.0, Dir::Next), Some(1));
        assert_eq!(go(2.00001, Dir::Next), Some(3));
        assert_eq!(go(5.0, Dir::Next), None);
        assert_eq!(go(5.0, Dir::Previous), Some(2));
        assert_eq!(go(1.0, Dir::Previous), None);
        assert_eq!(go(9.0, Dir::Previous), Some(3));
    }

    #[test]
    fn the_item_at_a_moment() {
        let items = [(1.0, 1.1), (2.0, 2.1), (3.0, 3.1)];
        let at = |t, playing| at_moment(items.into_iter(), t, playing);
        assert_eq!(at(2.05, true), Some(1));
        assert_eq!(at(2.9, true), Some(1));
        assert_eq!(at(2.9, false), Some(2));
        assert_eq!(at(0.5, true), None);
        assert_eq!(at(0.5, false), Some(0));
    }
}
