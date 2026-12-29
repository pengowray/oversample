//! Times stored while a recording's entry showed the live view are in the live
//! view's seconds (since the first sample in the live buffer). When the entry
//! gets the saved sound they are moved to the saved file's seconds, as
//! `te_correction` does for a change of rate. What lies partly outside the
//! file is cut at its start or end, and what lies wholly outside is removed.
//! When a new live session takes the live view before that, they are moved
//! then, and cut at the file's end when the entry gets the saved sound.

use crate::annotations::{Annotation, AnnotationId, AnnotationKind, AnnotationSet};
use crate::classifier::mic_readings;
use crate::state::{AppState, NavEntry, Selection, UndoStack};

/// An annotation an entry had when a live session began, with its times then.
/// Its times are not in that session's live view, so a recording made in the
/// session leaves them as they are, until the annotation is moved: from then
/// on its times are in the live view's seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Earlier {
    id: AnnotationId,
    times: Option<(f64, f64)>,
}

impl Earlier {
    pub fn of(ann: &Annotation) -> Self {
        Self {
            id: ann.id.clone(),
            times: kind_times(&ann.kind),
        }
    }

    /// Whether `ann` is this annotation, with the same times.
    fn unchanged(&self, ann: &Annotation) -> bool {
        self.id == ann.id && self.times == kind_times(&ann.kind)
    }
}

/// The start and end time of an annotation. `None` for a group.
fn kind_times(kind: &AnnotationKind) -> Option<(f64, f64)> {
    match kind {
        AnnotationKind::Region(r) => Some((r.time_start, r.time_end)),
        AnnotationKind::Marker(m) => Some((m.time, m.time)),
        AnnotationKind::Measurement(m) => Some((m.start_time, m.end_time)),
        AnnotationKind::Group(_) => None,
    }
}

/// The move from the live view's seconds to the saved file's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeShift {
    /// Live view seconds of the file's first sample.
    pub origin: f64,
    /// The saved file's length in seconds.
    pub duration: f64,
}

impl TimeShift {
    /// A time, in the file's seconds. It can lie outside the file.
    pub fn time(self, secs: f64) -> f64 {
        secs - self.origin
    }

    /// A time, kept inside the file.
    pub fn time_in_file(self, secs: f64) -> f64 {
        self.time(secs).clamp(0.0, self.duration.max(0.0))
    }

    /// Whether the span from `a` to `b` (live view seconds, either order)
    /// has a part inside the file.
    fn overlaps(self, a: f64, b: f64) -> bool {
        let (lo, hi) = (self.time(a.min(b)), self.time(a.max(b)));
        hi > 0.0 && lo < self.duration
    }

    /// A selection cut to the file, or `None` when it lies wholly outside.
    pub fn selection(self, s: Selection) -> Option<Selection> {
        self.overlaps(s.time_start, s.time_end).then(|| Selection {
            time_start: self.time_in_file(s.time_start),
            time_end: self.time_in_file(s.time_end),
            ..s
        })
    }

    /// Moves an annotation's times. Returns false when it lies wholly outside
    /// the file and is to be removed. A group has no times and stays.
    pub fn annotation_kind(self, kind: &mut AnnotationKind) -> bool {
        match kind {
            AnnotationKind::Region(r) => {
                if !self.overlaps(r.time_start, r.time_end) {
                    return false;
                }
                r.time_start = self.time_in_file(r.time_start);
                r.time_end = self.time_in_file(r.time_end);
                true
            }
            AnnotationKind::Marker(m) => {
                let t = self.time(m.time);
                m.time = t;
                (0.0..=self.duration).contains(&t)
            }
            AnnotationKind::Measurement(m) => {
                if !self.overlaps(m.start_time, m.end_time) {
                    return false;
                }
                let (t0, t1) = (self.time(m.start_time), self.time(m.end_time));
                let (f0, f1) = (m.start_freq, m.end_freq);
                // An end that is cut moves along the line to the file's edge.
                let at = |t: f64| {
                    let tc = t.clamp(0.0, self.duration.max(0.0));
                    let f = if t1 != t0 {
                        f0 + (f1 - f0) * (tc - t0) / (t1 - t0)
                    } else {
                        f0
                    };
                    (tc, f)
                };
                (m.start_time, m.start_freq) = at(t0);
                (m.end_time, m.end_freq) = at(t1);
                true
            }
            AnnotationKind::Group(_) => true,
        }
    }

    /// Moves the times of every annotation in `set` but those in `keep` that
    /// still have the same times, and removes those that lie wholly outside
    /// the file. Returns the ids of the removed ones.
    pub fn annotation_set(self, set: &mut AnnotationSet, keep: &[Earlier]) -> Vec<AnnotationId> {
        let mut removed = Vec::new();
        set.annotations.retain_mut(|ann| {
            if keep.iter().any(|e| e.unchanged(ann)) {
                return true;
            }
            let inside = self.annotation_kind(&mut ann.kind);
            if !inside {
                removed.push(ann.id.clone());
            }
            inside
        });
        removed
    }

    /// The annotation sets that undo and redo would restore for `file_id`,
    /// but the annotations in `keep` that have the same times there.
    pub fn undo_stack(self, stack: &mut UndoStack, file_id: u64, keep: &[Earlier]) {
        for entry in stack.undo.iter_mut().chain(stack.redo.iter_mut()) {
            if entry.file_id == file_id {
                if let Some(set) = entry.snapshot.as_mut() {
                    self.annotation_set(set, keep);
                }
            }
        }
    }

    /// A view position in the Back/Forward history.
    fn nav_entry(self, entry: &mut NavEntry) {
        entry.scroll_offset = self.time_in_file(entry.scroll_offset);
    }
}

/// Where the times stored on a stopped recording's entry are, until the entry
/// has the saved sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimesIn {
    /// In the live view's seconds. The file's first sample is at `origin`.
    LiveView { origin: f64 },
    /// In the file's seconds: they were moved when a new live session took
    /// the live view, and times stored since are in the file's seconds too.
    /// `cut`: seconds that the file turned out to lack at its start
    /// ([`StoppedTimes::starts_later`]).
    File { cut: f64 },
}

impl TimesIn {
    /// The move made when a new live session takes the live view before the
    /// entry has the saved sound: to the file's seconds, cut at the file's
    /// start only, because its length is not known yet. `None` when the times
    /// are in the file's seconds already.
    pub fn at_new_session(self) -> Option<TimeShift> {
        match self {
            TimesIn::LiveView { origin } => Some(TimeShift {
                origin,
                duration: f64::INFINITY,
            }),
            TimesIn::File { .. } => None,
        }
    }

    /// The move made when the entry gets the saved sound, `duration` seconds
    /// long.
    pub fn at_saved_sound(self, duration: f64) -> TimeShift {
        match self {
            TimesIn::LiveView { origin } => TimeShift { origin, duration },
            TimesIn::File { cut } => TimeShift {
                origin: cut,
                duration,
            },
        }
    }
}

/// A stopped recording whose entry does not have the saved sound yet.
struct Pending {
    id: u32,
    entry: u64,
    /// `MicState::processing_gen` of the recording's live view.
    gen: u32,
    times: TimesIn,
    /// Annotations the entry had before the recording's live session began:
    /// they are in no live view that still exists, and keep their times
    /// unless they were moved since.
    earlier: Vec<Earlier>,
}

/// The live session that draws the live view now.
struct Session {
    gen: u32,
    entry: Option<u64>,
    /// The annotations its entry had when it began.
    earlier: Vec<Earlier>,
}

thread_local! {
    static PENDING: std::cell::RefCell<Vec<Pending>> = const { std::cell::RefCell::new(Vec::new()) };
    static NEXT_ID: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static SESSION: std::cell::RefCell<Option<Session>> = const { std::cell::RefCell::new(None) };
}

/// The times stored on a stopped recording's entry in its live view's seconds.
/// They are moved to the file's once: when the entry gets the saved sound
/// ([`Self::entry_has_sound`]), or in two steps when a new live session takes
/// the live view first ([`session_begins`]). Dropped before the entry has its
/// sound (the save failed), the times are left as they are.
pub struct StoppedTimes {
    id: u32,
    /// Where the recording's first sample is in the live view's seconds.
    pub origin: f64,
}

impl StoppedTimes {
    /// The recording in the entry `entry`, whose live view is that of the
    /// session `gen`, has its first sample at `origin` in the live view's
    /// seconds.
    pub fn new(entry: u64, gen: u32, origin: f64) -> Self {
        let id = NEXT_ID.with(|n| {
            let id = n.get();
            n.set(id.wrapping_add(1));
            id
        });
        let earlier = SESSION.with_borrow(|session| match session {
            Some(s) if s.gen == gen && s.entry == Some(entry) => s.earlier.clone(),
            _ => Vec::new(),
        });
        PENDING.with_borrow_mut(|pending| {
            pending.push(Pending {
                id,
                entry,
                gen,
                times: TimesIn::LiveView { origin },
                earlier,
            })
        });
        Self { id, origin }
    }

    /// The entry will get a sound that lacks the first `secs` seconds of the
    /// recording.
    pub fn starts_later(&self, secs: f64) {
        PENDING.with_borrow_mut(|pending| {
            if let Some(p) = pending.iter_mut().find(|p| p.id == self.id) {
                match &mut p.times {
                    TimesIn::LiveView { origin } => *origin += secs,
                    TimesIn::File { cut } => *cut += secs,
                }
            }
        });
    }

    /// The entry has the saved sound, `duration` seconds long: its times are
    /// moved to the file's. Does nothing the second time.
    pub fn entry_has_sound(&self, state: AppState, duration: f64) {
        let Some(p) = PENDING.with_borrow_mut(|pending| {
            let at = pending.iter().position(|p| p.id == self.id)?;
            Some(pending.remove(at))
        }) else {
            return;
        };
        if state.file_idx_for_id(p.entry).is_some() {
            if let TimesIn::LiveView { origin } = p.times {
                crate::canvas::note_tiles::entry_has_sound(p.entry, p.gen, origin);
                crate::source_layers::live::entry_has_sound(p.entry, p.gen, origin);
                crate::live_sounds::entry_has_sound(p.entry, p.gen, origin, duration);
                mic_readings::recording_starts(p.entry, p.gen, origin);
            }
            let cut = match p.times {
                TimesIn::LiveView { .. } => 0.0,
                TimesIn::File { cut } => cut,
            };
            mic_readings::into_results(state, p.entry, cut, duration);
            shift_entry(state, p.entry, p.times.at_saved_sound(duration), &p.earlier);
        }
    }
}

impl Drop for StoppedTimes {
    fn drop(&mut self) {
        PENDING.with_borrow_mut(|pending| pending.retain(|p| p.id != self.id));
    }
}

/// Where the recording in the entry `file_id` starts, while the entry's times
/// are in the live view's seconds. Sound heard before Record was pressed comes
/// before it. `None` when the times are in the file's seconds.
pub fn recording_start(file_id: u64) -> Option<f64> {
    PENDING.with_borrow(|pending| {
        pending
            .iter()
            .filter(|p| p.entry == file_id)
            .find_map(|p| match p.times {
                TimesIn::LiveView { origin } => Some(origin),
                TimesIn::File { .. } => None,
            })
    })
}

/// The live session `gen` begins on the entry `entry`, and takes the live
/// view. The times of stopped recordings still in an older live view's
/// seconds are moved to their files' seconds now: their entries show their
/// own sound from here on. The annotations `entry` already has are noted with
/// their times, so that a recording made in this session leaves them as they
/// are unless they are moved in it.
pub fn session_begins(state: AppState, gen: u32, entry: Option<u64>) {
    use crate::state::store_fields::*;
    use leptos::prelude::*;

    let moves: Vec<(u64, TimeShift, Vec<Earlier>)> = PENDING.with_borrow_mut(|pending| {
        pending
            .iter_mut()
            .filter(|p| p.gen != gen)
            .filter_map(|p| {
                let shift = p.times.at_new_session()?;
                mic_readings::recording_starts(p.entry, p.gen, shift.origin);
                p.times = TimesIn::File { cut: 0.0 };
                Some((p.entry, shift, p.earlier.clone()))
            })
            .collect()
    });
    mic_readings::session_begins(gen);
    for (id, shift, earlier) in moves {
        if state.file_idx_for_id(id).is_some() {
            shift_entry(state, id, shift, &earlier);
            // It played the live view's sound, at the times from before the move.
            crate::audio::playback::stop_file(&state, id);
        }
    }
    let earlier = entry
        .and_then(|id| {
            state.annotations.store().with_untracked(|store| {
                store
                    .get(id)
                    .map(|set| set.annotations.iter().map(Earlier::of).collect())
            })
        })
        .unwrap_or_default();
    SESSION.with_borrow_mut(|session| {
        *session = Some(Session {
            gen,
            entry,
            earlier,
        })
    });
}

/// What the user is told when `removed` annotations lay wholly outside the
/// saved recording.
pub fn removed_annotations_text(removed: usize) -> String {
    if removed == 1 {
        "Removed 1 annotation that was outside the saved recording.".to_string()
    } else {
        format!("Removed {removed} annotations that were outside the saved recording.")
    }
}

/// Moves the times of the entry `file_id`: its annotations but those in
/// `keep` that were not moved, their undo and redo, and its view, selection,
/// bookmarks and Back/Forward history. Those are in the view signals when the
/// entry's view is there ([`crate::components::app::view_file_id`]), and
/// stored for it otherwise; the stored ones are always moved, as the
/// file-switch Effect may not have stored the signals yet. While a timeline
/// is open no file's view is in the signals, once that Effect has run. Says
/// how many annotations were removed.
fn shift_entry(state: AppState, file_id: u64, shift: TimeShift, keep: &[Earlier]) {
    use crate::state::store_fields::*;
    use leptos::prelude::*;

    let mut removed = Vec::new();
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(file_id) {
            removed = shift.annotation_set(set, keep);
        }
    });
    state
        .annotations
        .undo_stack()
        .update(|stack| shift.undo_stack(stack, file_id, keep));
    if !removed.is_empty() {
        state
            .annotations
            .selected_ids()
            .update(|ids| ids.retain(|id| !removed.contains(id)));
    }
    // Each store field is written on its own, never inside another's update
    // closure.
    state.library.per_file_view().update(|m| {
        if let Some(scope) = m.get_mut(&file_id) {
            if let Some(view) = scope.view.as_mut() {
                view.scroll_offset = shift.time_in_file(view.scroll_offset);
            }
            for entry in scope.history.entries.iter_mut() {
                shift.nav_entry(entry);
            }
            scope.bookmarks.retain_mut(|bm| {
                bm.time = shift.time(bm.time);
                (0.0..=shift.duration).contains(&bm.time)
            });
            scope.selection = scope.selection.take().and_then(|s| shift.selection(s));
        }
    });
    if crate::components::app::view_file_id() == Some(file_id) {
        shift_open_view(state, shift);
    }
    if !removed.is_empty() {
        state.show_info_toast(removed_annotations_text(removed.len()));
    }
}

/// Moves the times of the view in the view signals, with those of playback.
/// Playback of a selection that lies wholly outside the file is stopped. The
/// caller stops other playback or starts it again in the new sound.
fn shift_open_view(state: AppState, shift: TimeShift) {
    use crate::state::store_fields::*;
    use leptos::prelude::*;

    let playing = state.playback.is_playing().get_untracked();
    let scroll = state.view.scroll_offset().get_untracked();
    state.view.scroll_offset().set(shift.time_in_file(scroll));
    if playing || state.playback.held().with_untracked(Option::is_some) {
        let pre = state.view.pre_play_scroll().get_untracked();
        state.view.pre_play_scroll().set(shift.time_in_file(pre));
    }
    let sel = state.interaction.selection().get_untracked();
    state
        .interaction
        .selection()
        .set(sel.and_then(|s| shift.selection(s)));
    let last = state.interaction.last_selection().get_untracked();
    state
        .interaction
        .last_selection()
        .set(last.and_then(|s| shift.selection(s)));
    let active = state.playback.active_selection().get_untracked();
    let active_in_file = active.and_then(|s| shift.selection(s));
    state.playback.active_selection().set(active_in_file);
    let playhead = state.playback.playhead_time().get_untracked();
    state
        .playback
        .playhead_time()
        .set(shift.time_in_file(playhead));
    if let Some(last) = state.playback.last_start().get_untracked() {
        let last = shift.time_in_file(last);
        state.playback.last_start().set(Some(last));
    }
    if let Some(to) = state.playback.stop_returns_to().get_untracked() {
        let to = shift.time_in_file(to);
        state.playback.stop_returns_to().set(Some(to));
    }
    state.playback.held().update(|held| {
        if let Some(held) = held {
            held.range = held.range.and_then(|s| shift.selection(s));
        }
    });
    let from_here = state.playback.from_here_time().get_untracked();
    state
        .playback
        .from_here_time()
        .set(shift.time_in_file(from_here));
    state.viewmode.bookmarks().update(|bms| {
        bms.retain_mut(|bm| {
            bm.time = shift.time(bm.time);
            (0.0..=shift.duration).contains(&bm.time)
        });
    });
    state.viewmode.nav_history().update(|hist| {
        for entry in hist.iter_mut() {
            shift.nav_entry(entry);
        }
    });
    if playing && active.is_some() && active_in_file.is_none() {
        crate::audio::playback::stop(&state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::{Annotation, Marker, Measurement, Region};

    const SHIFT: TimeShift = TimeShift {
        origin: 50.0,
        duration: 40.0,
    };

    fn region(t0: f64, t1: f64) -> AnnotationKind {
        AnnotationKind::Region(Region {
            time_start: t0,
            time_end: t1,
            freq_low: Some(20_000.0),
            freq_high: Some(40_000.0),
            label: None,
            color: None,
            locked: None,
        })
    }

    fn times(kind: &AnnotationKind) -> (f64, f64) {
        match kind {
            AnnotationKind::Region(r) => (r.time_start, r.time_end),
            AnnotationKind::Marker(m) => (m.time, m.time),
            AnnotationKind::Measurement(m) => (m.start_time, m.end_time),
            AnnotationKind::Group(_) => (0.0, 0.0),
        }
    }

    #[test]
    fn a_region_inside_the_recording_moves_by_the_origin() {
        let mut kind = region(83.0, 83.5);
        assert!(SHIFT.annotation_kind(&mut kind));
        assert_eq!(times(&kind), (33.0, 33.5));
    }

    #[test]
    fn a_region_partly_outside_is_cut_at_the_start_or_end() {
        let mut before = region(45.0, 55.0);
        assert!(SHIFT.annotation_kind(&mut before));
        assert_eq!(times(&before), (0.0, 5.0));
        let mut after = region(88.0, 95.0);
        assert!(SHIFT.annotation_kind(&mut after));
        assert_eq!(times(&after), (38.0, 40.0));
    }

    #[test]
    fn annotations_wholly_outside_are_removed() {
        assert!(!SHIFT.annotation_kind(&mut region(10.0, 49.0)));
        assert!(!SHIFT.annotation_kind(&mut region(10.0, 50.0)));
        assert!(!SHIFT.annotation_kind(&mut region(91.0, 99.0)));
        let mut marker = AnnotationKind::Marker(Marker {
            time: 49.0,
            label: None,
            color: None,
        });
        assert!(!SHIFT.annotation_kind(&mut marker));
        let mut marker = AnnotationKind::Marker(Marker {
            time: 60.0,
            label: None,
            color: None,
        });
        assert!(SHIFT.annotation_kind(&mut marker));
        assert_eq!(times(&marker), (10.0, 10.0));
    }

    #[test]
    fn a_measurement_cut_at_the_start_keeps_its_line() {
        let mut kind = AnnotationKind::Measurement(Measurement {
            start_time: 48.0,
            start_freq: 60_000.0,
            end_time: 52.0,
            end_freq: 20_000.0,
            label: None,
        });
        assert!(SHIFT.annotation_kind(&mut kind));
        let AnnotationKind::Measurement(m) = kind else {
            unreachable!()
        };
        assert_eq!((m.start_time, m.end_time), (0.0, 2.0));
        assert_eq!((m.start_freq, m.end_freq), (40_000.0, 20_000.0));
    }

    #[test]
    fn a_negative_origin_moves_times_later() {
        let shift = TimeShift {
            origin: -0.125,
            duration: 3.0,
        };
        let mut kind = region(1.0, 2.0);
        assert!(shift.annotation_kind(&mut kind));
        assert_eq!(times(&kind), (1.125, 2.125));
    }

    fn ann(id: &str, kind: AnnotationKind) -> Annotation {
        Annotation {
            id: AnnotationId::from(id),
            kind,
            created_at: String::new(),
            modified_at: String::new(),
            notes: None,
            parent_id: None,
            sort_order: None,
            tags: Vec::new(),
            label_default: None,
            play: None,
            unknown: Default::default(),
        }
    }

    fn set_of(annotations: Vec<Annotation>) -> AnnotationSet {
        AnnotationSet {
            version: crate::annotations::ANNOTATION_FORMAT_VERSION,
            id: "set".into(),
            app_version: String::new(),
            created_at: None,
            modified_at: None,
            file_identity: crate::file_identity::identity_layer1("rec.wav", 1_000),
            audio_metadata: None,
            annotations,
            lowest_bat_hz: None,
            time_expansion: None,
            file_edits: Vec::new(),
            source: None,
            unknown: Default::default(),
            generated: Default::default(),
            scenes: Default::default(),
            open_with: None,
            noise_profile: None,
        }
    }

    #[test]
    fn a_set_loses_the_annotations_outside_and_says_which() {
        let mut set = set_of(vec![
            ann("a", region(10.0, 20.0)),
            ann("b", region(60.0, 61.0)),
        ]);
        let removed = SHIFT.annotation_set(&mut set, &[]);
        assert_eq!(removed, vec![AnnotationId::from("a")]);
        assert_eq!(set.annotations.len(), 1);
        assert_eq!(times(&set.annotations[0].kind), (10.0, 11.0));
    }

    #[test]
    fn annotations_kept_from_an_earlier_session_keep_their_times() {
        let mut set = set_of(vec![
            ann("old", region(10.0, 20.0)),
            ann("new", region(60.0, 61.0)),
        ]);
        let keep = [Earlier::of(&set.annotations[0])];
        let removed = SHIFT.annotation_set(&mut set, &keep);
        assert!(removed.is_empty());
        assert_eq!(times(&set.annotations[0].kind), (10.0, 20.0));
        assert_eq!(times(&set.annotations[1].kind), (10.0, 11.0));
    }

    /// An earlier annotation moved during the new session has times in its
    /// live view's seconds, and is moved with the rest. A copy in undo that
    /// still has the old times keeps them.
    #[test]
    fn an_earlier_annotation_moved_in_the_session_is_shifted() {
        let before = set_of(vec![
            ann("moved", region(10.0, 20.0)),
            ann("still", region(5.0, 6.0)),
        ]);
        let keep: Vec<Earlier> = before.annotations.iter().map(Earlier::of).collect();
        let mut now = before.clone();
        now.annotations[0].kind = region(60.0, 61.0);
        let removed = SHIFT.annotation_set(&mut now, &keep);
        assert!(removed.is_empty());
        assert_eq!(times(&now.annotations[0].kind), (10.0, 11.0));
        assert_eq!(times(&now.annotations[1].kind), (5.0, 6.0));

        // A label change alone keeps the times.
        let mut relabelled = before.clone();
        if let AnnotationKind::Region(r) = &mut relabelled.annotations[1].kind {
            r.label = Some("call".into());
        }
        SHIFT.annotation_set(&mut relabelled, &keep);
        assert_eq!(times(&relabelled.annotations[1].kind), (5.0, 6.0));

        let mut stack = UndoStack::default();
        stack.undo.push_back(crate::state::UndoEntry {
            file_id: 7,
            snapshot: Some(before.clone()),
        });
        stack.redo.push_back(crate::state::UndoEntry {
            file_id: 7,
            snapshot: Some(set_of(vec![ann("moved", region(60.0, 61.0))])),
        });
        SHIFT.undo_stack(&mut stack, 7, &keep);
        let undo = stack.undo[0].snapshot.as_ref().unwrap();
        assert_eq!(times(&undo.annotations[0].kind), (10.0, 20.0));
        let redo = stack.redo[0].snapshot.as_ref().unwrap();
        assert_eq!(times(&redo.annotations[0].kind), (10.0, 11.0));
    }

    /// Moved in the session, then shifted in two steps: the same times as one
    /// shift. The first step moves it, and the second only cuts it.
    #[test]
    fn a_moved_earlier_annotation_gives_the_same_times_in_two_steps() {
        let before = set_of(vec![ann("moved", region(10.0, 20.0))]);
        let keep: Vec<Earlier> = before.annotations.iter().map(Earlier::of).collect();
        let mut once = before.clone();
        once.annotations[0].kind = region(85.0, 95.0);
        let mut twice = once.clone();
        SHIFT.annotation_set(&mut once, &keep);
        let live = TimesIn::LiveView { origin: 50.0 };
        live.at_new_session()
            .unwrap()
            .annotation_set(&mut twice, &keep);
        TimesIn::File { cut: 0.0 }
            .at_saved_sound(40.0)
            .annotation_set(&mut twice, &keep);
        assert_eq!(times(&once.annotations[0].kind), (35.0, 40.0));
        assert_eq!(times(&twice.annotations[0].kind), (35.0, 40.0));
    }

    /// The file lacks the recording's first 2 s, before or after a new session
    /// has taken the live view.
    #[test]
    fn times_move_by_what_the_file_lacks_at_its_start() {
        for new_session in [false, true] {
            let stopped = StoppedTimes::new(1, 1, 50.0);
            if new_session {
                PENDING.with_borrow_mut(|p| p[0].times = TimesIn::File { cut: 0.0 });
            }
            stopped.starts_later(2.0);
            let times = PENDING.with_borrow(|p| p[0].times);
            let origin = if new_session { 2.0 } else { 52.0 };
            assert_eq!(times.at_saved_sound(38.0).origin, origin);
        }
    }

    /// The times stored in the live view, moved when a new session takes it
    /// and then when the entry gets its sound, land where one move puts them.
    #[test]
    fn two_steps_give_the_times_of_one() {
        let live = TimesIn::LiveView { origin: 50.0 };
        let first = live.at_new_session().unwrap();
        assert_eq!(TimesIn::File { cut: 0.0 }.at_new_session(), None);
        let last = TimesIn::File { cut: 0.0 }.at_saved_sound(40.0);
        assert_eq!(live.at_saved_sound(40.0), SHIFT);
        let kinds = [
            region(83.0, 83.5),
            region(45.0, 55.0),
            region(88.0, 95.0),
            region(10.0, 49.0),
            region(91.0, 99.0),
            AnnotationKind::Marker(Marker {
                time: 60.0,
                label: None,
                color: None,
            }),
            AnnotationKind::Measurement(Measurement {
                start_time: 48.0,
                start_freq: 60_000.0,
                end_time: 95.0,
                end_freq: 20_000.0,
                label: None,
            }),
        ];
        for kind in kinds {
            let mut once = kind.clone();
            let kept_once = SHIFT.annotation_kind(&mut once);
            let mut twice = kind.clone();
            let kept_twice = first.annotation_kind(&mut twice) && last.annotation_kind(&mut twice);
            assert_eq!(kept_twice, kept_once, "{kind:?}");
            if kept_once {
                let (a, b) = (times(&once), times(&twice));
                assert!(
                    (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9,
                    "{kind:?}"
                );
            }
        }
    }

    #[test]
    fn the_first_step_cuts_only_at_the_files_start() {
        let first = TimesIn::LiveView { origin: 50.0 }.at_new_session().unwrap();
        let mut before = region(45.0, 55.0);
        assert!(first.annotation_kind(&mut before));
        assert_eq!(times(&before), (0.0, 5.0));
        // The file's length is not known yet: nothing is cut at an end.
        let mut late = region(500.0, 600.0);
        assert!(first.annotation_kind(&mut late));
        assert_eq!(times(&late), (450.0, 550.0));
        assert!(!first.annotation_kind(&mut region(10.0, 49.0)));
    }

    #[test]
    fn times_stored_after_the_first_step_are_only_cut_at_the_end() {
        // Made on the entry's own sound, in the file's seconds.
        let last = TimesIn::File { cut: 0.0 }.at_saved_sound(40.0);
        let mut inside = region(3.0, 4.0);
        assert!(last.annotation_kind(&mut inside));
        assert_eq!(times(&inside), (3.0, 4.0));
        let mut over = region(38.0, 45.0);
        assert!(last.annotation_kind(&mut over));
        assert_eq!(times(&over), (38.0, 40.0));
        assert!(!last.annotation_kind(&mut region(41.0, 45.0)));
    }

    #[test]
    fn a_selection_is_cut_or_dropped() {
        let sel = |a, b| Selection {
            time_start: a,
            time_end: b,
            freq_low: None,
            freq_high: None,
        };
        assert_eq!(SHIFT.selection(sel(40.0, 45.0)), None);
        let cut = SHIFT.selection(sel(45.0, 60.0)).unwrap();
        assert_eq!((cut.time_start, cut.time_end), (0.0, 10.0));
    }

    #[test]
    fn the_message_counts_the_removed_annotations() {
        assert_eq!(
            removed_annotations_text(1),
            "Removed 1 annotation that was outside the saved recording."
        );
        assert_eq!(
            removed_annotations_text(3),
            "Removed 3 annotations that were outside the saved recording."
        );
    }
}
