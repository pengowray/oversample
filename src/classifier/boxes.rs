//! Bird boxes: BirdBox's Just-Bird finds each bird sound as a box (start, end,
//! lowest and highest frequency), and BirdNET+ V3.0's windows name it.
//!
//! A BirdNET+ V3.0 Analyse with "Find bird boxes" on also runs Just-Bird in the
//! worker, on the same 32 kHz audio (`birdnet-worker/src/birdbox/`). Its boxes
//! of each 3 s window, kept from a score of 0.05 (`boxes::KEEP_CONF`), are
//! stored per file in a [`BoxRun`]; the boxes drawn are merged from them
//! ([`BoxRun::merged`]) with the minimum confidence and box size picked now, so
//! a change shows at once without running the model again.
//!
//! The species of a box is the rule of the BirdNET website demo (BirdBox's
//! `docs/models-and-metrics/just-bird-species-from-birdnet.md`, placement
//! `grid15`, ported from `scripts/birdnet_labels/label_windows.py`): BirdNET+
//! V3.0's windows on BirdBox's own grid, one every 1.5 s. A box up to 1.5 s
//! long takes the window that owns its centre (a window owns its middle 1.5 s);
//! a longer box takes the windows from the one round its first 1.5 s to the one
//! round its last ([`grid_windows`]). Each bird keeps its highest score over
//! those windows, and only birds count. The box is named after the highest
//! from a score of [`NAME_FROM`]; the list shows up to [`LIST_MAX`] birds from
//! [`LIST_FROM`] ([`box_species`]). The run makes sure the 1.5 s grid is
//! scored (`super::run_task`).
//!
//! Just-Bird also boxes insects, frogs and mammals. A box without a bird's
//! name is left out where BirdNET+ V3.0 names such an animal
//! ([`is_other_animal`]), so everything that shows, lists or keeps the boxes
//! leaves out the same ones.

use super::parts::Length;
use super::{ClassifierRun, Score, SpeciesLabel};
use crate::channel_choice::{measured, MeasuredChannels};
use oversample_core::erased_sort::SortErased;
use oversample_ipc::classifier::boxes::{
    fuse, limit_to_content, padded_end_s, MergedBox, RawBox, CLIP_HOP_S, CLIP_S,
};
use oversample_ipc::classifier::stretch;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

/// A box is named after its highest-scoring bird from this score on;
/// below it the box is drawn as "Bird", as the BirdNET demo does.
pub const NAME_FROM: f32 = 0.35;
/// The least confidence of an insect, a frog or another animal that takes a box
/// without a bird's name away ([`is_other_animal`]): BirdNET+ V3.0's minimum
/// confidence at the start.
const NAMES_ANIMAL_FROM: f32 = 0.25;
/// The birds listed for a box score at least this.
pub const LIST_FROM: f32 = 0.05;
/// At most this many birds are listed for a box.
pub const LIST_MAX: usize = 5;
/// The label of a box no bird reached [`NAME_FROM`] for: birders' "sp."
/// for a bird whose species is not known.
pub const UNNAMED: &str = "Bird sp.";
/// The label of a box in a file BirdNET+ V3.0 has not scored yet. Not
/// "bird": Just-Bird also boxes speech, insects and frogs.
pub const NOT_NAMED: &str = "Sound";
/// The heading the combined scan's list puts [`NOT_NAMED`] boxes under.
pub const NOT_NAMED_GROUP: &str = "Not named yet";
/// The card of a box whose windows score no bird from [`LIST_FROM`].
pub const CARD_NONE: &str = "No bird species scored 0.05 or more";
/// The card of a box in a file BirdNET+ V3.0 has not scored yet.
pub const CARD_NOT_NAMED: &str = "Analyse to name this sound";

/// True when `run` (BirdNET+ V3.0's, at the recording's present sample
/// rate) has windows from an Analyse, so the boxes are named from it.
fn scores_boxes(run: Option<&ClassifierRun>) -> bool {
    run.is_some_and(|r| r.analysed_windows() > 0)
}

/// True when BirdNET+ V3.0 has scored the channels now chosen of file `file`
/// at its present sample rate ([`DrawnBox::scored`]). Reactive.
pub fn scored_for(state: crate::state::AppState, file: u64) -> bool {
    use crate::state::store_fields::*;
    use crate::state::ClassifierStateStoreFields;
    use leptos::prelude::*;
    let rate = state.library.files().with(|files| {
        files
            .iter()
            .find(|f| f.id == file)
            .map(|f| f.audio.sample_rate)
    });
    state.classifier.results().with(|m| {
        scores_boxes(
            m.get(&super::run_key(state, file, super::Method::BirdNetV3))
                .filter(|r| Some(r.source_rate) == rate),
        )
    })
}

/// The first line of a box's card: Just-Bird's confidence for it.
pub fn card_first(confidence: f32) -> String {
    format!("Box confidence {confidence:.2}")
}

/// The rate Just-Bird hears.
pub const RATE: f64 = 32_000.0;
/// Samples in one window at [`RATE`].
const CLIP_SAMPLES: u64 = 96_000;
const HOP_SAMPLES: u64 = 48_000;

/// The bird boxes of one file and the channels read of it, as the worker
/// found them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoxRun {
    /// The recording's sample rate when they were found: a rate change
    /// (time expansion) moves every box, so they are not shown after one.
    pub source_rate: u32,
    /// Each window's boxes after NMS, from a score of 0.05.
    pub raw: Vec<RawBox>,
    /// The windows done: window `k` starts at `1.5 k` s.
    pub done: BTreeSet<u32>,
    /// Samples of 32 kHz audio in the recording, known once a pass has read
    /// its end. The other windows can still be missing then.
    pub samples: Option<u64>,
}

/// The number of the last window of a recording of `samples` samples at
/// 32 kHz: the first one that reaches the end.
pub fn last_window(samples: u64) -> u32 {
    samples.saturating_sub(CLIP_SAMPLES).div_ceil(HOP_SAMPLES) as u32
}

/// Samples of 32 kHz audio in a recording of `length`.
pub fn samples_of(length: Length) -> u64 {
    (length.total as f64 * RATE / f64::from(length.rate.max(1))).round() as u64
}

/// The windows that find the boxes in `part` (seconds; the whole recording
/// when it is `None`), up to window `last`. One more on each side: a box
/// counts in the window that has it in its middle half (`fuse`).
fn windows_for(part: Option<(f64, f64)>, last: u32) -> std::ops::RangeInclusive<u32> {
    let Some((from, to)) = part else {
        return 0..=last;
    };
    let first = ((from - CLIP_S) / CLIP_HOP_S).floor().max(0.0) as u32;
    let end = (to / CLIP_HOP_S).ceil().max(0.0) as u32;
    first.min(last)..=end.min(last)
}

/// Just-Bird compares each window with the 60 s before its end.
const FLOOR_S: f64 = 60.0;

impl BoxRun {
    pub fn new(source_rate: u32) -> BoxRun {
        BoxRun {
            source_rate,
            ..Default::default()
        }
    }

    /// The boxes `raw` of every window of a recording of `samples` samples.
    pub fn of_whole(source_rate: u32, raw: Vec<RawBox>, samples: u64) -> BoxRun {
        BoxRun {
            source_rate,
            raw,
            done: (0..=last_window(samples)).collect(),
            samples: Some(samples),
        }
    }

    /// Add window `index` and its boxes, unless it is there.
    pub fn add(&mut self, index: u32, boxes: Vec<RawBox>) {
        if self.done.insert(index) {
            self.raw.extend(boxes);
        }
    }

    /// True once every window is done.
    pub fn complete(&self) -> bool {
        self.samples.is_some_and(|n| self.has(0..=last_window(n)))
    }

    fn has(&self, mut windows: std::ops::RangeInclusive<u32>) -> bool {
        windows.all(|k| self.done.contains(&k))
    }

    /// True once every window that finds the boxes in `part` is done, in a
    /// recording of `length`.
    pub fn complete_in(&self, part: Option<(f64, f64)>, length: Length) -> bool {
        let samples = self.samples.unwrap_or_else(|| samples_of(length));
        self.has(windows_for(part, last_window(samples)))
    }

    /// How many of the windows that find the boxes in `part` are not done.
    pub fn clips_left(&self, part: Option<(f64, f64)>, length: Length) -> usize {
        let samples = self.samples.unwrap_or_else(|| samples_of(length));
        windows_for(part, last_window(samples))
            .filter(|k| !self.done.contains(k))
            .count()
    }

    /// The boxes that a pass over `part` alone finds.
    pub fn within(&self, part: (f64, f64)) -> BoxRun {
        let windows = windows_for(Some(part), u32::MAX);
        let window = |b: &RawBox| (b.clip_start / CLIP_HOP_S).round() as u32;
        BoxRun {
            source_rate: self.source_rate,
            raw: self
                .raw
                .iter()
                .filter(|b| windows.contains(&window(b)))
                .copied()
                .collect(),
            done: self
                .done
                .iter()
                .copied()
                .filter(|k| windows.contains(k))
                .collect(),
            samples: self.samples,
        }
    }

    /// The times of the boxes that are partly in `part`, from the lowest score
    /// on and one box per phrase: no other settings give longer ones.
    pub fn spans_over(&self, part: (f64, f64)) -> Vec<(f64, f64)> {
        self.within(part)
            .merged(0.0, phrase_gap(false))
            .iter()
            .filter(|b| b.t0 < part.1 && b.t1 > part.0)
            .map(|b| (b.t0, b.t1))
            .collect()
    }

    /// What to stream to the box detector for the windows that find the boxes
    /// in `part` and are not done. `None` when they all are. `guessed`: the
    /// length of the recording is an estimate, so it is read to its end.
    pub(super) fn missing(
        &self,
        part: Option<(f64, f64)>,
        length: Length,
        guessed: bool,
    ) -> Option<super::Part> {
        use super::worker::PassSpec;
        let start = |k: u32| f64::from(k) * CLIP_HOP_S;
        let whole = |pass| super::Part {
            from: 0,
            to: length.total,
            pass,
        };
        if guessed {
            if self.complete() {
                return None;
            }
            return Some(whole(PassSpec {
                offsets: vec![0],
                // One window more on each side, as in `windows_for`.
                filter: part.map(|(from, to)| oversample_ipc::classifier::WindowFilter {
                    spans: vec![(from - CLIP_HOP_S, to + CLIP_HOP_S)],
                    inside: true,
                }),
                skip: self.done.iter().map(|&k| start(k)).collect(),
                ..Default::default()
            }));
        }
        let last = last_window(samples_of(length));
        let wanted: Vec<u32> = windows_for(part, last)
            .filter(|k| !self.done.contains(k))
            .collect();
        let (&first, &end) = (wanted.first()?, wanted.last()?);
        if wanted.len() as u32 == last + 1 {
            return Some(whole(PassSpec::all(vec![0])));
        }
        let sample = |s: f64| (s * RATE) as u64;
        let s = stretch(
            super::Method::BirdNetV3,
            length.rate,
            length.total,
            sample((start(first) - FLOOR_S).max(0.0)),
            sample(start(end)),
        );
        let origin = (s.origin / HOP_SAMPLES) as u32;
        // The stream's last window is filled up with silence.
        let sent = samples_of(Length {
            total: s.to - s.from,
            ..length
        });
        Some(super::Part {
            from: s.from,
            to: s.to,
            pass: PassSpec {
                offsets: vec![0],
                skip: (0..=last_window(sent) + 1)
                    .filter(|k| wanted.binary_search(&(k + origin)).is_err())
                    .map(start)
                    .collect(),
                origin_s: start(origin),
                ..Default::default()
            },
        })
    }

    /// The boxes merged across windows: window boxes scoring above
    /// `min_conf`, then BirdBox's window fusion, joining boxes in one band less
    /// than `phrase_gap` seconds apart (0 keeps the boxes of single calls).
    /// While windows are still coming, the newest window does not own the end
    /// of its audio yet, so a box there waits for the next window.
    pub fn merged(&self, min_conf: f32, phrase_gap: f64) -> Vec<MergedBox> {
        let keep = |b: &&RawBox| b.conf > min_conf as f64;
        match self.samples {
            Some(n) => {
                let end = padded_end_s(n);
                let raw = limit_to_content(
                    self.raw.iter().filter(keep).copied().collect(),
                    n as f64 / RATE,
                    end,
                );
                fuse(&raw, end, phrase_gap)
            }
            None => {
                let raw: Vec<RawBox> = self.raw.iter().filter(keep).copied().collect();
                fuse(&raw, f64::INFINITY, phrase_gap)
            }
        }
    }
}

/// The windows on BirdBox's 1.5 s grid whose BirdNET+ V3.0 scores name a box
/// from `t0` to `t1` (seconds), in a recording of `samples` samples at 32 kHz:
/// window `k` starts at `1.5 k` s. A box up to 1.5 s long takes the window
/// that owns its centre; a longer box the windows from the one that owns the
/// point 0.75 s after its start to the one that owns the point 0.75 s before
/// its end. A window owns its middle 1.5 s; the first also owns the start, the
/// last (the first that reaches the end) the end.
pub fn grid_windows(t0: f64, t1: f64, samples: u64) -> std::ops::RangeInclusive<usize> {
    let last = last_window(samples) as usize;
    let margin = (CLIP_S - CLIP_HOP_S) / 2.0;
    let owner = |time: f64| {
        let k = ((time - margin) / CLIP_HOP_S).floor();
        (k.max(0.0) as usize).min(last)
    };
    if t1 - t0 <= CLIP_S - CLIP_HOP_S {
        let k = owner((t0 + t1) / 2.0);
        k..=k
    } else {
        owner(t0 + margin)..=owner(t1 - margin)
    }
}

/// The birds of a box: for each class `is_bird` accepts, its highest score
/// over the scores of `windows` (each window's top classes; a window with no
/// scores adds nothing), from [`LIST_FROM`] on, highest first, at most
/// [`LIST_MAX`].
pub fn box_species<'a>(
    windows: impl IntoIterator<Item = &'a [Score]>,
    is_bird: impl Fn(u16) -> bool,
) -> Vec<Score> {
    let mut best: Vec<Score> = Vec::new();
    for top in windows {
        for s in top.iter().filter(|s| is_bird(s.class)) {
            match best.iter_mut().find(|b| b.class == s.class) {
                Some(b) => b.confidence = b.confidence.max(s.confidence),
                None => best.push(*s),
            }
        }
    }
    best.retain(|s| s.confidence >= LIST_FROM);
    best.sort_erased_by(|a, b| b.confidence.total_cmp(&a.confidence));
    best.truncate(LIST_MAX);
    best
}

/// The bird a box is named after: its highest, from [`NAME_FROM`] on.
pub fn named(species: &[Score]) -> Option<Score> {
    species
        .first()
        .copied()
        .filter(|s| s.confidence >= NAME_FROM)
}

/// The scores of `run`'s windows on the grid that name a box from `t0` to
/// `t1` ([`grid_windows`]). A window the run does not have (one not done yet,
/// or the last one, which BirdNET+ V3.0 drops when it holds less than a
/// second) is left out.
pub fn grid_scores<'a>(
    run: &'a ClassifierRun,
    t0: f64,
    t1: f64,
    samples: u64,
) -> impl Iterator<Item = &'a [Score]> + 'a {
    grid_tops(run, grid_windows(t0, t1, samples))
}

/// The scores of these windows of the 1.5 s grid, without those that the run
/// does not have.
fn grid_tops<'a>(
    run: &'a ClassifierRun,
    windows: impl Iterator<Item = usize> + 'a,
) -> impl Iterator<Item = &'a [Score]> + 'a {
    windows.filter_map(move |k| {
        run.window_at_start(k as f64 * CLIP_HOP_S)
            .map(|i| run.windows[i].top.as_slice())
    })
}

thread_local! {
    /// BirdNET+ V3.0's labels as read, and which of their classes are birds
    /// (taxon group Aves). Only birds name a box.
    static V3_BIRDS: RefCell<Option<(Arc<Vec<SpeciesLabel>>, Rc<Vec<bool>>)>> =
        const { RefCell::new(None) };
    /// The boxes drawn last, for finding the one under the pointer without
    /// merging them again.
    static DRAWN: RefCell<Arc<Vec<DrawnBox>>> = RefCell::new(Arc::new(Vec::new()));
}

/// Remember which of BirdNET+ V3.0's classes `labels` are birds.
pub fn set_v3_birds(labels: Arc<Vec<SpeciesLabel>>, birds: Vec<bool>) {
    V3_BIRDS.with(|b| *b.borrow_mut() = Some((labels, Rc::new(birds))));
}

/// A test for "is this class of `labels` a bird": BirdNET+ V3.0's taxon groups
/// for its own labels; every class for other lists (the test hook's made-up
/// results).
pub fn bird_test(labels: &Arc<Vec<SpeciesLabel>>) -> impl Fn(u16) -> bool {
    let mask = V3_BIRDS.with(|b| {
        b.borrow()
            .as_ref()
            .filter(|(l, _)| Arc::ptr_eq(l, labels))
            .map(|(_, m)| m.clone())
    });
    move |c| {
        mask.as_ref()
            .is_none_or(|m| m.get(c as usize).copied().unwrap_or(false))
    }
}

/// One box as the spectrogram draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnBox {
    pub t0: f64,
    pub t1: f64,
    pub f0: f64,
    pub f1: f64,
    /// Just-Bird's highest confidence for the box.
    pub confidence: f32,
    /// The bird it is named after, from [`NAME_FROM`].
    pub name: Option<String>,
    /// Its birds, highest first ([`box_species`]): English name and score.
    pub species: Vec<(String, f32)>,
    /// BirdNET+ V3.0 has scored this box's stretch of the file (or its
    /// Analyse has passed it): a box without a name is then a bird no
    /// species was named for ([`UNNAMED`]); before, a sound not named yet
    /// ([`NOT_NAMED`]).
    pub scored: bool,
}

impl DrawnBox {
    /// What picks it out: start time and lowest frequency.
    pub fn key(&self) -> (f64, f64) {
        (self.t0, self.f0)
    }

    /// The label drawn on it, listed and given to its annotation: the bird
    /// it is named after, [`UNNAMED`], or [`NOT_NAMED`].
    pub fn label(&self) -> &str {
        match &self.name {
            Some(n) => n,
            None if self.scored => UNNAMED,
            None => NOT_NAMED,
        }
    }

    /// Its card's text when it has no species: [`CARD_NONE`], or
    /// [`CARD_NOT_NAMED`] before BirdNET+ V3.0 has scored the file.
    pub fn card_none(&self) -> &'static str {
        if self.scored {
            CARD_NONE
        } else {
            CARD_NOT_NAMED
        }
    }
}

/// True when a box without a bird's name is taken for the sound of an
/// insect, a frog, a mammal or another animal, so it is left out:
/// - a window that overlaps the box has such an animal as its best match,
///   from a confidence of `min` (from there the list and the strip name it),
///   and
/// - each of the box's own windows ([`grid_scores`]) has such an animal as
///   its best match, at any confidence. So no bird scores higher there.
///
/// A `min` under [`NAMES_ANIMAL_FROM`] counts as that, so that a lower minimum
/// confidence, set to see more, never takes a box away.
///
/// A named sound such as wind or an engine ([`SpeciesLabel::is_sound`]) is
/// not an animal. The rule also leaves out some birds that call at the same
/// time as another animal: `research/latent-decode/bird_boxes.txt` has the
/// counts for this rule and for others.
fn is_other_animal(
    run: &ClassifierRun,
    is_bird: impl Fn(u16) -> bool,
    b: &MergedBox,
    samples: u64,
    min: f32,
) -> bool {
    let animal_from = |top: &[Score], min: f32| {
        top.first().is_some_and(|best| {
            best.confidence >= min
                && !is_bird(best.class)
                && run.label(best).is_some_and(|l| !l.is_sound)
        })
    };
    let min = min.max(NAMES_ANIMAL_FROM);
    // The windows of the 1.5 s grid that overlap the box.
    let first = ((b.t0 - CLIP_S) / CLIP_HOP_S + 1.0).floor().max(0.0) as usize;
    let end = (b.t1 / CLIP_HOP_S).ceil() as usize;
    // A window of digital silence has no scores.
    let mut own = grid_scores(run, b.t0, b.t1, samples)
        .filter(|top| !top.is_empty())
        .peekable();
    own.peek().is_some()
        && own.all(|top| animal_from(top, 0.0))
        && grid_tops(run, first..end).any(|top| animal_from(top, min))
}

/// The boxes of a file, named.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NamedBoxes {
    pub drawn: Vec<DrawnBox>,
    /// Those that are another animal's sound ([`is_other_animal`]). Their best
    /// birds are still listed, as low matches.
    pub left_out: Vec<DrawnBox>,
}

/// Name each merged box from a run's windows, and leave out those that are
/// another animal's sound. `run` is BirdNET+ V3.0's at the recording's present
/// sample rate, with its minimum confidence; without a run, no box has a name
/// or is left out.
pub fn name_boxes(
    merged: &[MergedBox],
    run: Option<(&ClassifierRun, f32)>,
    samples: u64,
) -> NamedBoxes {
    let (run, min) = run.unzip();
    let is_bird = run.map(|r| bird_test(&r.labels));
    // An Analyse scores the windows round the boxes first, in no order of
    // time (`super::run_task`), so how far it has got says nothing about
    // one box. A finished Analyse has tried every window: a box with none
    // of its own then (BirdNET+ V3.0 drops a last window that holds less
    // than a second) has no name to wait for.
    let finished = run.is_some_and(|r| scores_boxes(Some(r)) && r.complete);
    let (left_out, drawn) = (merged.iter())
        .map(|b| {
            // Scored once one of the box's own windows is there, or the
            // Analyse has finished. Until then a box added by a lower
            // minimum confidence reads "Sound", not "Bird sp.".
            let scored = run.is_some_and(|r| {
                scores_boxes(Some(r))
                    && (finished || grid_scores(r, b.t0, b.t1, samples).next().is_some())
            });
            let species = match (run, &is_bird) {
                (Some(r), Some(test)) => box_species(grid_scores(r, b.t0, b.t1, samples), test),
                _ => Vec::new(),
            };
            let name = named(&species);
            let other_animal = match (name, scored, run, &is_bird, min) {
                (None, true, Some(r), Some(test), Some(min)) => {
                    is_other_animal(r, test, b, samples, min)
                }
                _ => false,
            };
            let name_of = |s: &Score| {
                run.and_then(|r| r.label(s))
                    .map_or_else(|| "Unknown".to_string(), |l| l.common.clone())
            };
            let named = DrawnBox {
                t0: b.t0,
                t1: b.t1,
                f0: b.f0,
                f1: b.f1,
                confidence: b.max_conf as f32,
                name: name.map(|s| name_of(&s)),
                species: species.iter().map(|s| (name_of(s), s.confidence)).collect(),
                scored,
            };
            (other_animal, named)
        })
        .partition::<Vec<_>, _>(|(other_animal, _)| *other_animal);
    let boxes = |v: Vec<(bool, DrawnBox)>| v.into_iter().map(|(_, b)| b).collect();
    NamedBoxes {
        drawn: boxes(drawn),
        left_out: boxes(left_out),
    }
}

/// The phrase gap for the box size picked: 0 for single calls, BirdBox's
/// 0.05 s for phrases.
pub fn phrase_gap(calls: bool) -> f64 {
    if calls {
        0.0
    } else {
        oversample_ipc::classifier::boxes::DEFAULT_PHRASE_GAP
    }
}

/// True when bird boxes are made and shown for this recording: not for a
/// heterodyne recording, whose sounds are shifted down from the bats' calls.
pub fn applies_to(file: &crate::state::LoadedFile) -> bool {
    !file
        .heterodyne_hint
        .as_ref()
        .is_some_and(crate::heterodyne::shows_badge)
}

/// The boxes to draw on the current file, named and without those of other
/// animals ([`name_boxes`]): in the combined scan, and when BirdNET+ V3.0 is the
/// method picked, "Find bird boxes" is on and the file has boxes found in the
/// channels now chosen at its present sample rate. Reactive. Also kept for
/// [`box_at`].
pub fn drawn(state: crate::state::AppState) -> Arc<Vec<DrawnBox>> {
    let out = Arc::new(named_boxes(state).drawn);
    DRAWN.with(|d| *d.borrow_mut() = out.clone());
    out
}

/// The boxes of [`drawn`], and those left out for being another animal's
/// sound. Reactive.
pub fn named_boxes(state: crate::state::AppState) -> NamedBoxes {
    if !method_has_boxes(state) {
        return NamedBoxes::default();
    }
    drawn_in(state, None)
}

/// True when the method picked draws bird boxes: the combined scan always, and
/// BirdNET+ V3.0 on its own when "Find bird boxes" is on. Reactive.
fn method_has_boxes(state: crate::state::AppState) -> bool {
    use crate::state::store_fields::*;
    use leptos::prelude::*;
    let cd = state.call_detection;
    match cd.method().get() {
        crate::state::DetectionMethod::Combined => true,
        crate::state::DetectionMethod::BirdNetV3 => cd.bird_boxes().get(),
        _ => false,
    }
}

/// True when the method picked has a bird box of at least the minimum confidence
/// on file `file`, also before BirdNET+ V3.0 has scored any of the recording.
/// Takes much less time than [`drawn`]. Reactive.
pub fn any_for(state: crate::state::AppState, file: u64) -> bool {
    use crate::state::store_fields::*;
    use crate::state::ClassifierStateStoreFields;
    use leptos::prelude::*;
    if !method_has_boxes(state) {
        return false;
    }
    let rate = state.library.files().with(|files| {
        files
            .iter()
            .find(|f| f.id == file && applies_to(f))
            .map(|f| f.audio.sample_rate)
    });
    let min = f64::from(state.call_detection.box_min_confidence().get());
    state.classifier.boxes().with(|m| {
        m.get(&measured(state, file))
            .is_some_and(|b| Some(b.source_rate) == rate && b.raw.iter().any(|b| b.conf > min))
    })
}

/// [`named_boxes`] for `part` (seconds) alone: the boxes at least partly in it, as a
/// pass over only that part finds them. `None` is the whole recording.
/// Reactive.
pub fn drawn_in(state: crate::state::AppState, part: Option<(f64, f64)>) -> NamedBoxes {
    use crate::state::store_fields::*;
    use crate::state::ClassifierStateStoreFields;
    use leptos::prelude::*;
    let cd = state.call_detection;
    let Some(file) = state.current_file_id_tracked() else {
        return NamedBoxes::default();
    };
    let info = state.library.files().with(|files| {
        files
            .iter()
            .find(|f| f.id == file)
            .map(|f| (f.audio.sample_rate, f.audio.duration_secs, applies_to(f)))
    });
    let Some((rate, duration, true)) = info else {
        return NamedBoxes::default();
    };
    let min = cd.box_min_confidence().get();
    let gap = phrase_gap(cd.box_calls().get());
    let channels = measured(state, file);
    let merged = state.classifier.boxes().with(|m| {
        m.get(&channels)
            .filter(|b| b.source_rate == rate)
            .map(|b| match part {
                Some(part) => (b.within(part).merged(min, gap), b.samples),
                None => (b.merged(min, gap), b.samples),
            })
    });
    let Some((merged, samples)) = merged else {
        return NamedBoxes::default();
    };
    let samples = samples.unwrap_or((duration * RATE).round() as u64);
    let named_from = super::min_confidence(state, super::Method::BirdNetV3);
    state.classifier.results().with(|m| {
        let run = m
            .get(&(channels, super::Method::BirdNetV3))
            .filter(|r| r.source_rate == rate)
            .map(|r| (r, named_from));
        let mut boxes = name_boxes(&merged, run, samples);
        if let Some((from, to)) = part {
            let inside = |b: &DrawnBox| b.t0 < to && b.t1 > from;
            boxes.drawn.retain(inside);
            boxes.left_out.retain(inside);
        }
        if let Some((run, _)) = run.filter(|_| cd.hide_unlikely().get()) {
            // Each name looked up once: a run has thousands of labels.
            let mut hidden: std::collections::HashMap<String, bool> = Default::default();
            boxes.drawn.retain(|b| {
                let Some(name) = &b.name else { return true };
                !*hidden.entry(name.clone()).or_insert_with(|| {
                    (run.labels.iter().find(|l| l.common == *name)).is_some_and(|l| {
                        super::location::hidden(state, file, super::Method::BirdNetV3, l)
                    })
                })
            });
        }
        boxes
    })
}

/// True when file `file` has bird boxes from an Analyse of the channels now
/// chosen at its present sample rate (none found counts). Reactive.
pub fn found_for(state: crate::state::AppState, file: u64) -> bool {
    use crate::state::store_fields::*;
    use crate::state::ClassifierStateStoreFields;
    use leptos::prelude::*;
    let rate = state.library.files().with(|files| {
        files
            .iter()
            .find(|f| f.id == file)
            .map(|f| f.audio.sample_rate)
    });
    let channels = measured(state, file);
    state
        .classifier
        .boxes()
        .with(|m| m.get(&channels).is_some_and(|b| Some(b.source_rate) == rate))
}

/// True when `channels` has the bird boxes in `part` (seconds; `None` is the
/// whole recording) at the file's present sample rate, from an Analyse or
/// from Just-Bird on its own (`super::find_boxes`). Reactive.
pub fn complete_for(
    state: crate::state::AppState,
    channels: MeasuredChannels,
    part: Option<(f64, f64)>,
) -> bool {
    use crate::state::ClassifierStateStoreFields;
    use leptos::prelude::*;
    let Some(length) = Length::of(state, channels.file) else {
        return false;
    };
    state.classifier.boxes().with(|m| {
        m.get(&channels).is_some_and(|b| {
            b.source_rate == length.rate
                && match part {
                    None => b.complete(),
                    Some(_) => b.complete_in(part, length),
                }
        })
    })
}

/// The stretches that the bird boxes of `channels` cover, as drawn now
/// (minimum confidence and box size as picked), start and end in seconds;
/// empty when there are no boxes at the file's present sample rate. Every
/// window on the 1.5 s grid that names a box ([`grid_windows`]) overlaps its
/// box, so an Analyse scores the windows that overlap these first
/// (`super::run_task`) and every box has its name early.
pub fn box_spans(state: crate::state::AppState, channels: MeasuredChannels) -> Vec<(f64, f64)> {
    use crate::state::store_fields::*;
    use crate::state::ClassifierStateStoreFields;
    use leptos::prelude::*;
    let cd = state.call_detection;
    let min = cd.box_min_confidence().get_untracked();
    let gap = phrase_gap(cd.box_calls().get_untracked());
    let rate = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.id == channels.file)
            .map(|f| f.audio.sample_rate)
    });
    state.classifier.boxes().with_untracked(|m| {
        m.get(&channels)
            .filter(|b| Some(b.source_rate) == rate)
            .map(|b| b.merged(min, gap).iter().map(|b| (b.t0, b.t1)).collect())
            .unwrap_or_default()
    })
}

/// The boxes drawn last ([`drawn`]), without tracking.
pub fn last_drawn() -> Arc<Vec<DrawnBox>> {
    DRAWN.with(|d| d.borrow().clone())
}

/// The drawn box at `t` seconds and `freq` Hz, the smallest when boxes
/// overlap.
pub fn box_at(t: f64, freq: f64) -> Option<(f64, f64)> {
    let boxes = last_drawn();
    boxes
        .iter()
        .filter(|b| b.t0 <= t && t <= b.t1 && b.f0 <= freq && freq <= b.f1)
        .min_by(|a, b| ((a.t1 - a.t0) * (a.f1 - a.f0)).total_cmp(&((b.t1 - b.t0) * (b.f1 - b.f0))))
        .map(DrawnBox::key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sc(class: u16, confidence: f32) -> Score {
        Score::new(class, confidence)
    }

    #[test]
    fn a_short_box_takes_the_window_that_owns_its_centre() {
        let n = 60 * 32_000;
        // Window k owns 1.5 k + 0.75 to 1.5 k + 2.25 s.
        assert_eq!(grid_windows(1.0, 1.4, n), 0..=0);
        assert_eq!(grid_windows(2.1, 2.5, n), 1..=1);
        assert_eq!(grid_windows(3.7, 3.8, n), 2..=2);
        assert_eq!(grid_windows(3.0, 4.5, n), 2..=2);
        // The first window owns the start of the file.
        assert_eq!(grid_windows(0.0, 0.2, n), 0..=0);
    }

    #[test]
    fn a_long_box_takes_the_windows_round_its_first_and_last_1_5_s() {
        let n = 60 * 32_000;
        // 2 s from 3 s: 3.75 s is in window 2, 4.25 s also in window 2.
        assert_eq!(grid_windows(3.0, 5.0, n), 2..=2);
        // 16 s from 10 s: 10.75 s is in window 6, 25.25 s in window 16.
        assert_eq!(grid_windows(10.0, 26.0, n), 6..=16);
        // The last window owns the end: 60 s has its last window at 57 s (38).
        assert_eq!(grid_windows(50.0, 60.0, n), 33..=38);
        assert_eq!(grid_windows(59.5, 59.9, n), 38..=38);
        // A recording shorter than a window has one.
        assert_eq!(grid_windows(0.5, 2.5, 50_000), 0..=0);
    }

    #[test]
    fn every_window_that_names_a_box_overlaps_it() {
        use oversample_ipc::classifier::WindowFilter;
        // A 60 s recording and one 61.3 s long, whose last window is padded.
        for n in [60 * 32_000, 1_961_600] {
            let mut t0 = 0.0;
            while t0 < n as f64 / RATE {
                for len in [0.05, 0.4, 1.4, 1.6, 2.9, 4.0, 9.3] {
                    let t1 = (t0 + len).min(n as f64 / RATE);
                    let inside = WindowFilter {
                        spans: vec![(t0, t1)],
                        inside: true,
                    };
                    for k in grid_windows(t0, t1, n) {
                        let start = k as f64 * CLIP_HOP_S;
                        assert!(
                            inside.keeps(start, start + CLIP_S),
                            "box {t0} to {t1}: window {k}"
                        );
                    }
                }
                t0 += 0.13;
            }
        }
    }

    #[test]
    fn each_bird_keeps_its_highest_score_and_only_birds_count() {
        let w1 = [sc(1, 0.30), sc(2, 0.20), sc(9, 0.90)];
        let w2 = [sc(2, 0.60), sc(3, 0.04), sc(4, 0.10)];
        let empty: [Score; 0] = [];
        let birds = |c: u16| c != 9; // class 9 is a frog
        let s = box_species([&w1[..], &w2[..], &empty[..]], birds);
        assert_eq!(s, vec![sc(2, 0.60), sc(1, 0.30), sc(4, 0.10)]);
        assert_eq!(named(&s), Some(sc(2, 0.60)));
        // Below 0.35 the box has no name.
        let s = box_species([&w1[..]], birds);
        assert_eq!(named(&s), None);
        assert_eq!(s[0], sc(1, 0.30));
        // At most five.
        let many: Vec<Score> = (0..8).map(|c| sc(c, 0.5 - c as f32 * 0.01)).collect();
        assert_eq!(box_species([&many[..]], |_| true).len(), 5);
        assert!(box_species(std::iter::empty::<&[Score]>(), |_| true).is_empty());
    }

    #[test]
    fn boxes_are_named_from_the_runs_grid_windows() {
        use oversample_ipc::classifier::Method;
        let labels = Arc::new(vec![
            SpeciesLabel::parse("Turdus merula_Common Blackbird"),
            SpeciesLabel::parse("Erithacus rubecula_European Robin"),
        ]);
        let mut run = ClassifierRun::empty(
            Method::BirdNetV3,
            None,
            &super::super::catalog::BIRDNET_V3,
            None,
            32_000,
            labels,
            3.0,
        );
        let mut e = Vec::new();
        // Windows at 0, 1.5, 3 and 4.5 s; 1.5 s has the robin.
        for (start, top) in [
            (0.0, vec![sc(0, 0.8)]),
            (1.5, vec![sc(1, 0.5), sc(0, 0.2)]),
            (3.0, vec![sc(0, 0.1)]),
            (4.5, vec![]),
        ] {
            run.insert_reading(&mut e, start, start + 3.0, top, &[]);
        }
        let mb = |t0: f64, t1: f64| MergedBox {
            t0,
            t1,
            f0: 2000.0,
            f1: 4000.0,
            avg_conf: 0.6,
            max_conf: 0.7,
            merged: 1.0,
        };
        let n = 9 * 32_000;
        let d = name_boxes(
            &[mb(2.4, 2.8), mb(0.2, 0.6), mb(3.9, 4.2), mb(6.5, 6.9)],
            Some((&run, 0.25)),
            n,
        )
        .drawn;
        assert_eq!(d[0].name.as_deref(), Some("European Robin"));
        assert_eq!(
            d[0].species,
            vec![
                ("European Robin".to_string(), 0.5),
                ("Common Blackbird".to_string(), 0.2)
            ]
        );
        assert_eq!(d[1].name.as_deref(), Some("Common Blackbird"));
        // Window 2 (3 s) scores the blackbird 0.10: listed, not named.
        assert_eq!(d[2].name, None);
        assert_eq!(d[2].species.len(), 1);
        // Its window, 3 (4.5 s), has no scores.
        assert!(d[3].species.is_empty());
        assert_eq!(d[3].confidence, 0.7);
        // A box without a name, in a file BirdNET+ V3.0 has scored: a bird.
        assert_eq!(d[2].label(), UNNAMED);
        assert_eq!(d[3].card_none(), CARD_NONE);
        assert_eq!(d[0].label(), "European Robin");
        // Without a run, boxes have no names, and are not called birds.
        let alone = &name_boxes(&[mb(2.4, 2.8)], None, n).drawn[0];
        assert!(alone.name.is_none());
        assert_eq!(alone.label(), NOT_NAMED);
        assert_eq!(alone.card_none(), CARD_NOT_NAMED);
        // An Analyse still running, with windows at 0 and 1.5 s and round a
        // box at 24 s (the windows round the boxes come first, in no order
        // of time): a box with no window of its own is not named yet, also
        // when later windows are there.
        let mut part = ClassifierRun::empty(
            Method::BirdNetV3,
            None,
            &super::super::catalog::BIRDNET_V3,
            None,
            32_000,
            run.labels.clone(),
            3.0,
        );
        for start in [0.0, 1.5, 24.0, 25.5] {
            part.insert_reading(&mut e, start, start + 3.0, vec![], &[]);
        }
        let long = 30 * 32_000;
        let boxes = [mb(0.2, 0.6), mb(20.0, 20.4), mb(25.0, 25.4)];
        let d = name_boxes(&boxes, Some((&part, 0.25)), long).drawn;
        assert_eq!(d[0].label(), UNNAMED);
        assert_eq!(d[1].label(), NOT_NAMED);
        assert_eq!(d[1].card_none(), CARD_NOT_NAMED);
        assert_eq!(d[2].label(), UNNAMED);
        // Once the Analyse has finished, every box has been tried.
        part.complete = true;
        let d = name_boxes(&boxes, Some((&part, 0.25)), long).drawn;
        assert_eq!(d[1].label(), UNNAMED);
    }

    /// What is left of two boxes in a run with these windows: one at 2.0 to
    /// 2.4 s (named from window 0, and window 1 overlaps it too) and one at
    /// 2.0 to 5.4 s (named from windows 1 and 2; window 0 overlaps it too).
    fn left(windows: &[&[(u16, f32)]], min: f32) -> Vec<String> {
        use oversample_ipc::classifier::Method;
        let mut labels: Vec<_> = [
            "Turdus merula_Blackbird",
            "Gryllus campestris_Field Cricket",
            "Wind_Wind",
        ]
        .map(SpeciesLabel::parse)
        .into();
        labels[2].is_sound = true;
        let labels = Arc::new(labels);
        set_v3_birds(labels.clone(), vec![true, false, false]);
        let mut run = ClassifierRun::empty(
            Method::BirdNetV3,
            None,
            &super::super::catalog::BIRDNET_V3,
            None,
            32_000,
            labels,
            3.0,
        );
        let mut e = Vec::new();
        for (k, w) in windows.iter().enumerate() {
            let start = k as f64 * CLIP_HOP_S;
            let top = w.iter().map(|&(c, p)| sc(c, p)).collect();
            run.insert_reading(&mut e, start, start + CLIP_S, top, &[]);
        }
        let mb = |t1: f64| MergedBox {
            t0: 2.0,
            t1,
            f0: 2000.0,
            f1: 4000.0,
            avg_conf: 0.6,
            max_conf: 0.7,
            merged: 1.0,
        };
        let d = name_boxes(&[mb(2.4), mb(5.4)], Some((&run, min)), 9 * 32_000);
        assert_eq!(d.drawn.len() + d.left_out.len(), 2);
        d.drawn
            .iter()
            .map(|b| format!("{} to {}", b.label(), b.t1))
            .collect()
    }

    const BIRD: u16 = 0;
    const CRICKET: u16 = 1;
    const WIND: u16 = 2;

    #[test]
    fn a_box_without_a_name_is_left_out_where_another_animal_is_named() {
        let both = ["Bird sp. to 2.4", "Bird sp. to 5.4"];
        let cricket: &[(u16, f32)] = &[(CRICKET, 0.6), (BIRD, 0.1)];
        assert!(left(&[cricket; 3], 0.25).is_empty());
        // The minimum confidence at the cricket's score, then above it.
        assert!(left(&[cricket; 3], 0.6).is_empty());
        assert_eq!(left(&[cricket; 3], 0.65), both);
        // Named only in a window beside the boxes' own.
        let low: &[(u16, f32)] = &[(CRICKET, 0.2), (BIRD, 0.1)];
        assert_eq!(left(&[low, cricket, low], 0.25), [""; 0]);
        assert_eq!(left(&[low; 3], 0.25), both);
        // A minimum under the usual one takes no more boxes away.
        assert_eq!(left(&[low; 3], 0.05), both);
    }

    #[test]
    fn a_bird_with_a_name_or_the_best_match_keeps_its_box() {
        // Named, although the cricket scores higher.
        let named: &[(u16, f32)] = &[(CRICKET, 0.9), (BIRD, 0.35)];
        let both = ["Blackbird to 2.4", "Blackbird to 5.4"];
        assert_eq!(left(&[named; 3], 0.25), both);
        // Not named, but the best match of one of the long box's own windows.
        let cricket: &[(u16, f32)] = &[(CRICKET, 0.9), (BIRD, 0.02)];
        let bird: &[(u16, f32)] = &[(BIRD, 0.1)];
        assert_eq!(left(&[cricket, cricket, bird], 0.25), ["Bird sp. to 5.4"]);
    }

    #[test]
    fn a_named_sound_hides_no_box() {
        let both = ["Bird sp. to 2.4", "Bird sp. to 5.4"];
        let wind: &[(u16, f32)] = &[(WIND, 0.9), (CRICKET, 0.3)];
        assert_eq!(left(&[wind; 3], 0.25), both);
        let silence: &[(u16, f32)] = &[];
        assert_eq!(left(&[silence; 3], 0.25), both);
    }

    #[test]
    fn a_box_not_scored_yet_stays() {
        // Neither without results of BirdNET+ V3.0 nor before its first window.
        let mb = MergedBox {
            t0: 0.2,
            t1: 0.6,
            f0: 2000.0,
            f1: 4000.0,
            avg_conf: 0.6,
            max_conf: 0.7,
            merged: 1.0,
        };
        let d = name_boxes(&[mb], None, 9 * 32_000).drawn;
        assert_eq!(d[0].label(), NOT_NAMED);
        assert_eq!(left(&[], 0.25), ["Sound to 2.4", "Sound to 5.4"]);
    }

    #[test]
    fn merging_follows_the_minimum_and_the_box_size() {
        let b = |t0: f64, t1: f64, conf: f64| RawBox {
            clip_start: 0.0,
            t0,
            t1,
            f0: 1000.0,
            f1: 2000.0,
            conf,
        };
        let run = BoxRun::of_whole(
            48_000,
            vec![b(0.2, 0.5, 0.4), b(0.52, 0.8, 0.4), b(1.5, 1.7, 0.1)],
            80_000,
        );
        // The two calls 0.02 s apart are one phrase; single calls keep two.
        assert_eq!(run.merged(0.05, phrase_gap(false)).len(), 2);
        assert_eq!(run.merged(0.05, phrase_gap(true)).len(), 3);
        assert_eq!(run.merged(0.3, phrase_gap(true)).len(), 2);
        assert!(run.complete());
    }

    fn length(secs: f64) -> Length {
        Length {
            rate: 48_000,
            total: (secs * 48_000.0) as u64,
        }
    }

    /// The windows a pass over `part` runs the detector on.
    fn found_by(p: &super::super::Part) -> Vec<u32> {
        let origin = (p.pass.origin_s / CLIP_HOP_S).round() as u32;
        let sent = samples_of(Length {
            rate: 48_000,
            total: p.to - p.from,
        });
        (0..=last_window(sent))
            .filter(|&k| {
                let at = f64::from(k) * CLIP_HOP_S;
                !p.pass.skip.iter().any(|s| (s - at).abs() < 0.001)
            })
            .map(|k| k + origin)
            .collect()
    }

    #[test]
    fn a_part_runs_the_windows_that_find_its_boxes() {
        let run = BoxRun::new(48_000);
        let l = length(300.0);
        let p = run.missing(Some((120.0, 126.0)), l, false).unwrap();
        // From one window before those that overlap 120 to 126 s to one after.
        assert_eq!(found_by(&p), (78..=84).collect::<Vec<_>>());
        // The 60 s that the first one is compared with are read too.
        assert!(p.pass.origin_s <= 78.0 * 1.5 - 60.0 && p.from > 0);
        assert!(p.to < l.total);
        // Near the start there is nothing to leave out before the part.
        let p = run.missing(Some((0.0, 1.0)), l, false).unwrap();
        assert_eq!((p.from, found_by(&p)), (0, vec![0, 1]));
        // The whole recording.
        let p = run.missing(None, l, false).unwrap();
        assert_eq!((p.from, p.to, p.pass.skip.len()), (0, l.total, 0));
        assert_eq!(found_by(&p).len(), 199);
    }

    #[test]
    fn a_whole_pass_after_a_part_runs_only_the_other_windows() {
        let mut run = BoxRun::new(48_000);
        let l = length(300.0);
        for k in 78..=84 {
            run.add(k, Vec::new());
        }
        assert!(run.complete_in(Some((120.0, 126.0)), l));
        assert!(run.missing(Some((120.0, 126.0)), l, false).is_none());
        assert!(!run.complete_in(Some((120.0, 130.0)), l) && !run.complete());
        let p = run.missing(None, l, false).unwrap();
        let rest: Vec<u32> = (0..=198).filter(|k| !(78..=84).contains(k)).collect();
        assert_eq!(found_by(&p), rest);
        for k in rest {
            run.add(k, Vec::new());
        }
        assert!(run.missing(None, l, false).is_none());
        // Whole once a pass has read the end.
        assert!(!run.complete());
        run.samples = Some(samples_of(l));
        assert!(run.complete());
    }

    /// A box in the last 0.75 s belongs to the last window, once the end of
    /// the recording is known.
    #[test]
    fn a_part_at_the_end_keeps_the_boxes_there() {
        let l = length(100.0);
        let last = last_window(samples_of(l));
        let mut run = BoxRun::new(48_000);
        let part = (95.0, 100.0);
        for k in windows_for(Some(part), last) {
            let start = f64::from(k) * CLIP_HOP_S;
            let raw = (k == last).then_some(RawBox {
                clip_start: start,
                t0: 99.6,
                t1: 99.9,
                f0: 1000.0,
                f1: 2000.0,
                conf: 0.9,
            });
            run.add(k, raw.into_iter().collect());
        }
        assert!(run.within(part).merged(0.15, 0.0).is_empty());
        run.samples = Some(samples_of(l));
        assert!(run.complete_in(Some(part), l) && !run.complete());
        let found = run.within(part).merged(0.15, 0.0);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].t0, found[0].t1), (99.6, 99.9));
    }
}
