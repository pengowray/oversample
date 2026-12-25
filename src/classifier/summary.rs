//! What the Call detection tab shows for a BirdNET, BattyBirdNET or Perch run: the
//! windows at or above the minimum confidence, the species they name, and the
//! annotations made from them.

use super::{ClassifierRun, Method, MethodFacts, Score, SpeciesLabel, WindowScores};
use crate::annotations::{Annotation, AnnotationId, AnnotationKind, Region};
use oversample_core::annotation_tags::{self, Tag, AUTO, UNLIKELY_HERE};
use oversample_core::erased_sort::SortErased;
use oversample_ipc::classifier::V3_STEPS;

/// How a window's top class compares with the minimum confidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowKind {
    /// The top class is a species (or a named BirdNET sound) at or above the
    /// minimum confidence.
    Species,
    /// The top class is one of BattyBirdNET's classes that are not a species
    /// ("noise", "background", ...), at or above the minimum confidence.
    NotSpecies,
    /// The top class is below the minimum confidence.
    Below,
}

/// Which kind window `i` of `run` is.
pub fn window_kind(run: &ClassifierRun, i: usize, min_confidence: f32) -> WindowKind {
    let Some(top) = run.windows.get(i).and_then(|w| w.top.first()) else {
        return WindowKind::Below;
    };
    if top.confidence < min_confidence {
        WindowKind::Below
    } else if run.label(top).is_some_and(|l| l.is_species) {
        WindowKind::Species
    } else {
        WindowKind::NotSpecies
    }
}

/// Window `i`'s best match when it is below the minimum confidence: the lists
/// and the strip show it grey, marked "low". `None` at the minimum or above,
/// and for a window without scores (digital silence).
pub fn low_match(run: &ClassifierRun, i: usize, min_confidence: f32) -> Option<Score> {
    let top = *run.windows.get(i)?.top.first()?;
    (top.confidence < min_confidence).then_some(top)
}

/// A confidence with 2 decimals. One just under the minimum is not rounded up
/// to the minimum's number, as it is marked as below it.
pub fn confidence_text(confidence: f32, min_confidence: f32) -> String {
    let text = format!("{confidence:.2}");
    if confidence < min_confidence && text == format!("{min_confidence:.2}") {
        return format!("{:.2}", (f64::from(confidence) * 100.0).floor() / 100.0);
    }
    text
}

/// The species that are some window's top class, best confidence first: the
/// order their strip colours are given out in. A window shows when its top
/// confidence is at or above the minimum, so the species shown at any minimum
/// are the start of this list, and raising the minimum never recolours the
/// species that stay.
///
/// The app gives colours out by `kept_order::colour_order`, which keeps a
/// species' place as results arrive; this order is what a complete run seen
/// for the first time gets there.
pub fn colour_order(run: &ClassifierRun) -> Vec<u16> {
    let mut best: Vec<(u16, f32)> = Vec::new();
    for w in &run.windows {
        let Some(top) = w.top.first() else { continue };
        if !run.label(top).is_some_and(|l| l.is_species) {
            continue;
        }
        match best.iter_mut().find(|(c, _)| *c == top.class) {
            Some((_, b)) => *b = b.max(top.confidence),
            None => best.push((top.class, top.confidence)),
        }
    }
    best.sort_erased_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    best.into_iter().map(|(c, _)| c).collect()
}

/// One species in the "By species" list.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeciesRow {
    pub class: u16,
    /// Windows whose top class is this species, at or above the minimum.
    pub windows: usize,
    /// Windows where it is a [`low_match`], of a species in
    /// [`Summary::species`].
    pub low: usize,
    /// The length of those windows' cells (`ClassifierRun::cells`), in
    /// seconds: the time to show when windows overlap.
    pub secs: f64,
    pub best: f32,
    /// The window with the best confidence.
    pub best_window: usize,
}

/// Counts for the summary line. Each count of windows comes with the length
/// of their cells (`ClassifierRun::cells`) in seconds, shown instead of the
/// count when `overlapping`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// Species, most time first, then by best confidence.
    pub species: Vec<SpeciesRow>,
    /// Windows whose top class is a species at or above the minimum.
    pub species_windows: usize,
    pub species_secs: f64,
    /// Windows whose top class is not a species, at or above the minimum.
    pub not_species_windows: usize,
    pub not_species_secs: f64,
    /// Species that are only ever a window's top class below the minimum
    /// ([`low_match`]), best confidence first: those are the likeliest misses.
    /// Their counts are of those windows.
    pub low: Vec<SpeciesRow>,
    /// Windows with a [`low_match`], also of species in `species` and of
    /// sounds that are not a species.
    pub low_windows: usize,
    /// Those whose low match is not a species.
    pub low_other_windows: usize,
    pub low_other_secs: f64,
    /// Windows without scores: digital silence.
    pub unscored_windows: usize,
    pub unscored_secs: f64,
    /// Some windows overlap (`ClassifierRun::overlapping`): show times, not
    /// counts of windows.
    pub overlapping: bool,
}

pub fn summarise(run: &ClassifierRun, min_confidence: f32) -> Summary {
    summarise_where(run, min_confidence, |cell| Some(cell))
}

/// [`summarise`] for a part of the recording. `cut` is given the start and end
/// in seconds of each window's cell, and gives those of what is in the part:
/// the times are of that alone. `None` leaves the window out.
pub fn summarise_where(
    run: &ClassifierRun,
    min_confidence: f32,
    cut: impl Fn((f64, f64)) -> Option<(f64, f64)>,
) -> Summary {
    let mut out = Summary {
        overlapping: run.overlapping(),
        ..Summary::default()
    };
    let cells = run.cells();
    let mut low: Vec<SpeciesRow> = Vec::new();
    for (i, w) in run.windows.iter().enumerate() {
        let cell = cells.get(i).copied().unwrap_or((w.start_s, w.start_s));
        let Some((start, end)) = cut(cell) else {
            continue;
        };
        let secs = end - start;
        match window_kind(run, i, min_confidence) {
            WindowKind::Below => match low_match(run, i, min_confidence) {
                Some(top) => {
                    out.low_windows += 1;
                    if run.label(&top).is_some_and(|l| l.is_species) {
                        add_window(&mut low, top, i, secs);
                    } else {
                        out.low_other_windows += 1;
                        out.low_other_secs += secs;
                    }
                }
                None => {
                    out.unscored_windows += 1;
                    out.unscored_secs += secs;
                }
            },
            WindowKind::NotSpecies => {
                out.not_species_windows += 1;
                out.not_species_secs += secs;
            }
            WindowKind::Species => {
                out.species_windows += 1;
                out.species_secs += secs;
                add_window(&mut out.species, w.top[0], i, secs);
            }
        }
    }
    low.retain(
        |l| match out.species.iter_mut().find(|s| s.class == l.class) {
            Some(s) => {
                s.low = l.windows;
                false
            }
            None => true,
        },
    );
    out.low = low;
    // Most windows first, or with overlapping windows most time first.
    let by_time = out.overlapping;
    let more = |a: &SpeciesRow, b: &SpeciesRow| {
        if by_time {
            b.secs.total_cmp(&a.secs)
        } else {
            b.windows.cmp(&a.windows)
        }
    };
    out.species
        .sort_erased_by(|a, b| more(a, b).then(b.best.total_cmp(&a.best)));
    out.low
        .sort_erased_by(|a, b| b.best.total_cmp(&a.best).then(more(a, b)));
    out
}

/// Add window `i`, whose top class is `top`, to its species' row.
fn add_window(rows: &mut Vec<SpeciesRow>, top: Score, i: usize, secs: f64) {
    match rows.iter_mut().find(|r| r.class == top.class) {
        Some(r) => {
            r.windows += 1;
            r.secs += secs;
            if top.confidence > r.best {
                r.best = top.confidence;
                r.best_window = i;
            }
        }
        None => rows.push(SpeciesRow {
            class: top.class,
            windows: 1,
            low: 0,
            secs,
            best: top.confidence,
            best_window: i,
        }),
    }
}

/// When window `w` heard the class of `score`, in seconds, to 1/3 s
/// (`Score::heard`). Empty when that is not known.
pub fn heard_times(w: &WindowScores, score: &Score) -> Vec<(f64, f64)> {
    let step = f64::from(oversample_ipc::moments::PER_SECOND).recip();
    let steps = (0..V3_STEPS).filter(|k| score.heard >> k & 1 == 1);
    merge_times(
        steps
            .map(|k| w.start_s + k as f64 * step)
            .map(|t| (t, (t + step).min(w.end_s)))
            .filter(|(a, b)| a < b)
            .collect(),
    )
}

/// `times` (starts and ends) in order, those that touch as one.
pub fn merge_times(mut times: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    times.sort_erased_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in times {
        match out.last_mut() {
            Some(last) if a <= last.1 + 1e-6 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// A stretch of windows with the same top species, over their cells
/// (`ClassifierRun::cells`).
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub class: u16,
    pub start_s: f64,
    pub end_s: f64,
    pub best: f32,
    pub windows: usize,
    /// Start of the first window and end of the last one, in seconds: windows
    /// are longer than their cells when they overlap.
    pub reach: (f64, f64),
    /// When the windows heard it ([`heard_times`]): this can be outside their
    /// cells, where another window's top match is a different one. Empty when
    /// it is not known for all of them.
    pub heard: Vec<(f64, f64)>,
}

/// One span per species window at or above the minimum, or, with `merge`, one
/// per run of neighbouring windows with the same top species and no gap
/// between their cells. Each span
/// covers its windows' cells, so spans never overlap, even when the windows
/// do; for windows end to end the cells are the windows.
pub fn spans(run: &ClassifierRun, min_confidence: f32, merge: bool) -> Vec<Span> {
    spans_where(run, min_confidence, merge, |_, _| true)
}

/// [`spans`] of the windows whose cells (start and end in seconds) `takes`
/// picks.
pub fn spans_where(
    run: &ClassifierRun,
    min_confidence: f32,
    merge: bool,
    takes: impl Fn(f64, f64) -> bool,
) -> Vec<Span> {
    let cells = run.cells();
    let mut out: Vec<Span> = Vec::new();
    let mut last: Option<usize> = None;
    // The time heard is known for all windows of the last span.
    let mut known = true;
    for (i, w) in run.windows.iter().enumerate() {
        if window_kind(run, i, min_confidence) != WindowKind::Species {
            continue;
        }
        let top = w.top[0];
        let (start_s, end_s) = cells[i];
        if !takes(start_s, end_s) {
            continue;
        }
        let heard = heard_times(w, &top);
        // Neighbours only: windows next to each other in the list whose cells
        // touch. Readings made while parts of a file played can have long
        // stretches with none between them.
        let joins = merge
            && last == Some(i.wrapping_sub(1))
            && out
                .last()
                .is_some_and(|s| s.class == top.class && start_s <= s.end_s + 1e-6);
        if joins {
            let s = out.last_mut().expect("checked above");
            s.end_s = end_s;
            s.best = s.best.max(top.confidence);
            s.windows += 1;
            s.reach.1 = s.reach.1.max(w.end_s);
            known &= !heard.is_empty();
            if known {
                s.heard.extend(heard);
            } else {
                s.heard.clear();
            }
        } else {
            known = !heard.is_empty();
            out.push(Span {
                class: top.class,
                start_s,
                end_s,
                best: top.confidence,
                windows: 1,
                reach: (w.start_s, w.end_s),
                heard,
            });
        }
        last = Some(i);
    }
    for s in &mut out {
        s.heard = merge_times(std::mem::take(&mut s.heard));
    }
    out
}

/// An amount of time for the lists, with a space before the unit: "2.5 s"
/// (one decimal under 10 s), "14 s", "1 min 4 s", "2 h 5 min".
pub fn time_amount(secs: f64) -> String {
    let secs = secs.max(0.0);
    if secs < 10.0 {
        let t = (secs * 10.0).round() / 10.0;
        if t.fract() == 0.0 {
            format!("{t:.0} s")
        } else {
            format!("{t:.1} s")
        }
    } else if secs < 59.5 {
        format!("{secs:.0} s")
    } else if secs < 3570.0 {
        let s = secs.round() as u64;
        match (s / 60, s % 60) {
            (m, 0) => format!("{m} min"),
            (m, r) => format!("{m} min {r} s"),
        }
    } else {
        let m = (secs / 60.0).round() as u64;
        match (m / 60, m % 60) {
            (h, 0) => format!("{h} h"),
            (h, r) => format!("{h} h {r} min"),
        }
    }
}

/// A step or window length as on the Step buttons: "3 s", "1 s", "0.5 s",
/// "1.5 s", "0.5625 s".
pub fn step_text(secs: f64) -> String {
    let t = (secs * 10_000.0).round() / 10_000.0;
    format!("{t} s")
}

/// The whole recording has windows every `has` seconds, not every `asked`.
pub fn step_note(has: f64, asked: f64) -> String {
    format!(
        "Results use a {} step. Analyse again for a {} step.",
        step_text(has),
        step_text(asked)
    )
}

/// The Step picked above the Analyse button, as saved
/// (`settings::keys::CLASSIFIER_STEP`): the model's whole window, or a step
/// in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepPick {
    Window,
    Secs(f64),
}

impl StepPick {
    /// The saved value: "window", or seconds ("1", "0.5"). Anything else is
    /// the whole window.
    pub fn from_stored(raw: Option<&str>) -> StepPick {
        match raw.map(str::trim).and_then(|r| r.parse::<f64>().ok()) {
            Some(s) if s.is_finite() && s > 0.0 => StepPick::Secs(s),
            _ => StepPick::Window,
        }
    }

    pub fn to_stored(self) -> String {
        match self {
            StepPick::Window => "window".to_string(),
            StepPick::Secs(s) => s.to_string(),
        }
    }

    /// The step this pick gives `method`, in seconds (`super::step_for`): a
    /// step that is not shorter than the method's window, or does not fit a
    /// whole number of times in it, is the whole window.
    pub fn secs(self, method: Method) -> f64 {
        match self {
            StepPick::Window => method.window_secs(),
            StepPick::Secs(s) => super::step_for(method, s),
        }
    }
}

/// The Step buttons for `method`: the whole window, 1 s and 0.5 s, as picks
/// with their step in seconds. None for BattyBirdNET, which always steps a
/// whole window.
pub fn step_choices(method: Method) -> Vec<(StepPick, f64)> {
    if !method.info().step_setting {
        return Vec::new();
    }
    let mut out = vec![(StepPick::Window, method.window_secs())];
    for s in [1.0, 0.5] {
        if super::step_for(method, s) == s {
            out.push((StepPick::Secs(s), s));
        }
    }
    out
}

/// The `auto` tag value on annotations from this run, when they are of the
/// whole recording: `birdnet` (V2.4),
/// `birdnet-v3`, `perch2`, or
/// `battybirdnet-uk` (one per region and `battybirdnet-all` for all regions,
/// so adding another region's results keeps the first region's annotations).
pub fn auto_tag_value(run: &ClassifierRun) -> String {
    match (run.method, run.region) {
        (Method::BirdNet, _) => "birdnet".to_string(),
        (Method::Perch, _) => "perch2".to_string(),
        (Method::BirdNetV3, _) => "birdnet-v3".to_string(),
        (Method::Bats, Some(r)) => format!("battybirdnet-{}", r.stem().to_lowercase()),
        (Method::Bats, None) => "battybirdnet".to_string(),
    }
}

/// True for an annotation tagged `auto=<value>`.
pub fn has_auto_tag(annotation: &Annotation, value: &str) -> bool {
    annotation_tags::value_of(&annotation.tags, None, AUTO).is_some_and(|v| v == value)
}

/// Annotations of the set `id` for `spans`: a time region labelled with the species and its
/// best confidence ("Song thrush 0.91"), with the scientific name in the notes.
/// A species `unlikely` returns true for also gets the `#unlikely-here` tag.
pub fn build_annotations(
    run: &ClassifierRun,
    id: &str,
    spans: &[Span],
    now: &str,
    mut new_id: impl FnMut() -> AnnotationId,
    unlikely: impl Fn(&SpeciesLabel) -> bool,
) -> Vec<Annotation> {
    let tag = Tag::with_value(AUTO, id).to_stored();
    let unlikely_tag = Tag::flag(UNLIKELY_HERE).to_stored();
    spans
        .iter()
        .enumerate()
        .map(|(order, s)| {
            let label = run.labels.get(s.class as usize);
            let common = label.map_or("Unknown", |l| l.common.as_str());
            let mut tags = vec![tag.clone()];
            if label.is_some_and(&unlikely) {
                tags.push(unlikely_tag.clone());
            }
            Annotation {
                id: new_id(),
                kind: AnnotationKind::Region(Region {
                    time_start: s.start_s,
                    time_end: s.end_s,
                    freq_low: None,
                    freq_high: None,
                    label: Some(format!("{common} {:.2}", s.best)),
                    color: None,
                    locked: None,
                }),
                created_at: now.to_string(),
                modified_at: now.to_string(),
                notes: label
                    .filter(|l| l.scientific != l.common)
                    .map(|l| l.scientific.clone()),
                parent_id: None,
                sort_order: Some(order as f64),
                tags,
                label_default: None,
                play: None,
                unknown: Default::default(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classifier::types::{parse_labels, WindowScores};
    use crate::classifier::{catalog, BatRegion, BatScope, Score};
    use std::sync::Arc;

    fn run(tops: &[(u16, f32)]) -> ClassifierRun {
        ClassifierRun {
            method: Method::Bats,
            region: Some(BatScope::Region(BatRegion::Uk)),
            backbone: &catalog::BACKBONE,
            head: None,
            source_rate: 384_000,
            model_rate: 256_000,
            window_secs: 0.5,
            step_secs: 0.5,
            spacing_secs: 0.5,
            labels: Arc::new(parse_labels(
                "Pipistrellus pipistrellus_Common pipistrelle\nPipistrellus pygmaeus_Soprano pipistrelle\nnoise\n",
            )),
            windows: tops
                .iter()
                .enumerate()
                .map(|(i, &(class, confidence))| WindowScores {
                    start_s: i as f64 * 0.5,
                    end_s: (i + 1) as f64 * 0.5,
                    slot: i as u32,
                    live: false,
                    top: vec![Score::new(class, confidence)],
                })
                .collect(),
            whole_file: true,
            asked: Default::default(),
            complete: true,
        }
    }

    #[test]
    fn colour_order_is_best_confidence_first_and_skips_noise() {
        let r = run(&[(0, 0.6), (2, 0.99), (1, 0.8), (0, 0.7)]);
        assert_eq!(colour_order(&r), vec![1, 0]);
    }

    #[test]
    fn summary_counts_each_kind() {
        let r = run(&[(0, 0.9), (0, 0.6), (1, 0.4), (2, 0.95), (1, 0.7)]);
        let s = summarise(&r, 0.5);
        assert_eq!(s.species_windows, 3);
        assert_eq!(s.not_species_windows, 1);
        assert_eq!(s.species.len(), 2);
        assert_eq!(s.species[0].class, 0);
        assert_eq!(s.species[0].windows, 2);
        assert_eq!(s.species[0].best_window, 0);
        // Species 1 has a window at 0.7, so its window at 0.4 gives no row of
        // its own.
        assert!(s.low.is_empty());
        let one = &s.species[1];
        assert_eq!((one.class, one.windows, one.low), (1, 1, 1));
        assert_eq!(s.species[0].low, 0);
    }

    /// 3 s windows every 3 s whose top class is 0, with the steps that heard it.
    fn heard_in(steps: &[u16]) -> ClassifierRun {
        let mut r = run(&vec![(0, 0.9); steps.len()]);
        (r.window_secs, r.step_secs, r.spacing_secs) = (3.0, 3.0, 3.0);
        for (i, (w, &heard)) in r.windows.iter_mut().zip(steps).enumerate() {
            (w.start_s, w.end_s) = (3.0 * i as f64, 3.0 * i as f64 + 3.0);
            w.top[0].heard = heard;
        }
        r
    }

    /// `times` in thirds of a second.
    fn thirds(times: &[(f64, f64)]) -> Vec<(i32, i32)> {
        let t = |s: f64| (3.0 * s).round() as i32;
        times.iter().map(|&(a, b)| (t(a), t(b))).collect()
    }

    #[test]
    fn the_steps_that_heard_a_class_are_times() {
        let mut r = heard_in(&[0b1_0000_0110]);
        let w = &r.windows[0];
        assert_eq!(thirds(&heard_times(w, &w.top[0])), [(1, 3), (8, 9)]);
        assert!(heard_times(w, &Score::new(0, 0.9)).is_empty());
        // The end of the recording is in the window: the rest is padding.
        r.windows[0].end_s = 0.8;
        let w = &r.windows[0];
        let cut = heard_times(w, &w.top[0]);
        assert_eq!(cut.len(), 1);
        assert_eq!(cut[0].1, 0.8);
    }

    #[test]
    fn a_stretch_has_the_times_of_all_its_windows() {
        let r = heard_in(&[0b1_1000_0000, 0b0_0001_0001]);
        let s = spans(&r, 0.5, true);
        assert_eq!(s.len(), 1);
        // The last steps of a window and the first of the next one touch.
        assert_eq!(thirds(&s[0].heard), [(7, 10), (13, 14)]);
        // Not known for one of them: not known for the stretch.
        assert!(spans(&heard_in(&[0b11, 0, 0b11]), 0.5, true)[0]
            .heard
            .is_empty());
    }

    #[test]
    fn species_under_the_minimum_are_listed_apart() {
        let r = run(&[(0, 0.9), (1, 0.2), (1, 0.4), (2, 0.3), (0, 0.1)]);
        let s = summarise(&r, 0.5);
        assert_eq!((s.species.len(), s.species_windows), (1, 1));
        assert_eq!(s.low.len(), 1);
        assert_eq!((s.low[0].class, s.low[0].windows), (1, 2));
        assert_eq!((s.low[0].best, s.low[0].best_window), (0.4, 2));
        // All 4 windows under the minimum, also the one of the species above it.
        assert_eq!((s.low_windows, s.unscored_windows), (4, 0));
        // Class 2 is not a species, so no row names it.
        assert_eq!(s.low_other_windows, 1);
        assert_eq!(low_match(&r, 0, 0.5), None);
        assert_eq!(low_match(&r, 1, 0.5).map(|t| t.class), Some(1));
        // The annotations and colours leave them out.
        assert_eq!(spans(&r, 0.5, true).len(), 1);
        // The best one first, also with fewer windows.
        let r = run(&[(1, 0.1), (1, 0.2), (0, 0.3)]);
        let low = summarise(&r, 0.5).low;
        assert_eq!(low.iter().map(|l| l.class).collect::<Vec<_>>(), [0, 1]);
    }

    #[test]
    fn a_confidence_under_the_minimum_does_not_read_as_the_minimum() {
        assert_eq!(confidence_text(0.2496, 0.25), "0.24");
        assert_eq!(confidence_text(0.25, 0.25), "0.25");
        assert_eq!(confidence_text(0.2496, 0.2), "0.25");
        assert_eq!(confidence_text(0.126, 0.25), "0.13");
    }

    #[test]
    fn spans_merge_only_neighbours() {
        let r = run(&[(0, 0.9), (0, 0.6), (1, 0.4), (0, 0.7), (1, 0.8)]);
        let merged = spans(&r, 0.5, true);
        assert_eq!(merged.len(), 3);
        assert_eq!((merged[0].start_s, merged[0].end_s), (0.0, 1.0));
        assert_eq!(merged[0].windows, 2);
        assert_eq!(spans(&r, 0.5, false).len(), 4);
    }

    /// BirdNET windows (3 s) starting at `starts`, each with one top class.
    fn overlapping(starts: &[f64], tops: &[(u16, f32)]) -> ClassifierRun {
        let mut r = run(tops);
        r.method = Method::BirdNet;
        r.window_secs = 3.0;
        r.step_secs = 1.0;
        for (w, &s) in r.windows.iter_mut().zip(starts) {
            w.start_s = s;
            w.end_s = s + 3.0;
        }
        r
    }

    #[test]
    fn overlapping_windows_merge_over_their_cells() {
        // Every 1 s from 0 to 5; cells 0-2, 2-3, 3-4, 4-5, 5-6, 6-8.
        let r = overlapping(
            &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0],
            &[(0, 0.9), (0, 0.8), (1, 0.7), (1, 0.95), (1, 0.6), (0, 0.6)],
        );
        let merged = spans(&r, 0.5, true);
        let got: Vec<(u16, f64, f64)> = merged
            .iter()
            .map(|s| (s.class, s.start_s, s.end_s))
            .collect();
        assert_eq!(got, vec![(0, 0.0, 3.0), (1, 3.0, 6.0), (0, 6.0, 8.0)]);
        assert_eq!(merged[1].windows, 3);
        assert_eq!(merged[1].best, 0.95);
        // One per window: each window's cell, side by side, none overlapping.
        let single = spans(&r, 0.5, false);
        assert_eq!(single.len(), 6);
        for p in single.windows(2) {
            assert_eq!(p[0].end_s, p[1].start_s);
        }
        assert_eq!((single[0].start_s, single[0].end_s), (0.0, 2.0));
        assert_eq!(spans(&r, 0.65, true).len(), 2);
    }

    #[test]
    fn overlapping_windows_count_time() {
        let r = overlapping(
            &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0],
            &[(0, 0.9), (0, 0.8), (1, 0.7), (1, 0.95), (2, 0.2), (2, 0.99)],
        );
        let s = summarise(&r, 0.5);
        assert!(s.overlapping);
        assert_eq!(s.species_windows, 4);
        // Cells 0-2 and 2-3 for species 0, 3-4 and 4-5 for species 1.
        assert_eq!(s.species_secs, 5.0);
        assert_eq!(s.not_species_secs, 2.0);
        assert_eq!(s.species[0].class, 0);
        assert_eq!(s.species[0].secs, 3.0);
        assert_eq!(s.species[1].secs, 2.0);
        // Windows end to end do not overlap; their cells are the windows.
        let s = summarise(&run(&[(0, 0.9), (0, 0.6)]), 0.5);
        assert!(!s.overlapping);
        assert_eq!(s.species_secs, 1.0);
    }

    #[test]
    fn overlapping_windows_give_annotations_side_by_side() {
        let r = overlapping(&[0.0, 1.0, 2.0], &[(0, 0.9), (1, 0.8), (0, 0.7)]);
        let new_id = || AnnotationId::from("a".to_string());
        let a = build_annotations(
            &r,
            &auto_tag_value(&r),
            &spans(&r, 0.5, false),
            "now",
            new_id,
            |_| false,
        );
        let times: Vec<(f64, f64)> = a
            .iter()
            .map(|a| match &a.kind {
                AnnotationKind::Region(r) => (r.time_start, r.time_end),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(times, vec![(0.0, 2.0), (2.0, 3.0), (3.0, 5.0)]);
    }

    /// Readings made while two stretches of a file played, every 0.25 s,
    /// with a minute not played between them: no cell, span or count reaches
    /// into the minute that was not played.
    #[test]
    fn played_stretches_keep_the_gap_between_them() {
        let mut starts: Vec<f64> = (0..8).map(|k| 10.0 + k as f64 * 0.25).collect();
        starts.extend((0..4).map(|k| 80.0 + k as f64 * 0.25));
        let tops = vec![(0, 0.9); starts.len()];
        let mut r = overlapping(&starts, &tops);
        r.windows.iter_mut().for_each(|w| w.live = true);
        let c = r.cells();
        // Each cell lies inside its own window: never more than half a window
        // past the window's middle.
        for (w, (s, e)) in r.windows.iter().zip(&c) {
            let mid = w.start_s + 1.5;
            assert!(*s >= mid - 1.5 - 1e-9 && *e <= mid + 1.5 + 1e-9, "{c:?}");
        }
        // The first stretch ends with its last window (11.75 + 3 s), the
        // second starts with its first.
        assert_eq!(c[7].1, 14.75);
        assert_eq!(c[8].0, 80.0);
        let merged = spans(&r, 0.5, true);
        let got: Vec<(f64, f64)> = merged.iter().map(|s| (s.start_s, s.end_s)).collect();
        assert_eq!(got, vec![(10.0, 14.75), (80.0, 83.75)]);
        // Time counted: the two stretches, nothing between.
        let s = summarise(&r, 0.5);
        assert!(s.overlapping);
        assert!((s.species_secs - (4.75 + 3.75)).abs() < 1e-9);
    }

    /// Windows of 5 s from 0, 2.5 and 5 s, and the part from 3 to 6 s.
    #[test]
    fn times_in_a_part_are_not_longer_than_it() {
        let mut r = run(&[(0, 0.9), (0, 0.8), (1, 0.7)]);
        r.window_secs = 5.0;
        for (w, start) in r.windows.iter_mut().zip([0.0, 2.5, 5.0]) {
            (w.start_s, w.end_s) = (start, start + 5.0);
        }
        // The cells are 0 to 3.75, 3.75 to 6.25 and 6.25 to 10 s.
        let cut = |(from, to): (f64, f64)| {
            let part = (from.max(3.0), to.min(6.0));
            (part.0 < part.1).then_some(part)
        };
        let s = summarise_where(&r, 0.5, cut);
        assert_eq!((s.species.len(), s.species[0].windows), (1, 2));
        assert!((s.species[0].secs - 3.0).abs() < 1e-9);
        assert!((s.species_secs - 3.0).abs() < 1e-9);
    }

    #[test]
    fn time_amounts() {
        assert_eq!(time_amount(0.0), "0 s");
        assert_eq!(time_amount(2.5), "2.5 s");
        assert_eq!(time_amount(3.0), "3 s");
        assert_eq!(time_amount(9.96), "10 s");
        assert_eq!(time_amount(14.25), "14 s");
        assert_eq!(time_amount(60.0), "1 min");
        assert_eq!(time_amount(64.4), "1 min 4 s");
        assert_eq!(time_amount(3599.0), "1 h");
        assert_eq!(time_amount(7500.0), "2 h 5 min");
        assert_eq!(step_text(3.0), "3 s");
        assert_eq!(step_text(0.5), "0.5 s");
        assert_eq!(step_text(1.5), "1.5 s");
        assert_eq!(step_text(0.5625), "0.5625 s");
    }

    #[test]
    fn saved_steps_fall_back_to_the_whole_window() {
        let pick = |raw: Option<&str>| StepPick::from_stored(raw);
        assert_eq!(pick(None), StepPick::Window);
        assert_eq!(pick(Some("window")), StepPick::Window);
        assert_eq!(pick(Some("junk")), StepPick::Window);
        assert_eq!(pick(Some("-1")), StepPick::Window);
        assert_eq!(pick(Some("1")), StepPick::Secs(1.0));
        for p in [StepPick::Window, StepPick::Secs(0.5), StepPick::Secs(1.0)] {
            assert_eq!(pick(Some(&p.to_stored())), p);
        }
        assert_eq!(StepPick::Window.secs(Method::Perch), 5.0);
        assert_eq!(StepPick::Secs(1.0).secs(Method::Perch), 1.0);
        assert_eq!(StepPick::Secs(0.5).secs(Method::BirdNetV3), 0.5);
        // Longer than the window, not fitting it, or bats: the whole window.
        assert_eq!(StepPick::Secs(4.0).secs(Method::BirdNet), 3.0);
        assert_eq!(StepPick::Secs(0.7).secs(Method::BirdNet), 3.0);
        assert_eq!(StepPick::Secs(0.5).secs(Method::Bats), 0.5625);
        let steps = |m| step_choices(m).iter().map(|c| c.1).collect::<Vec<_>>();
        assert_eq!(steps(Method::BirdNet), vec![3.0, 1.0, 0.5]);
        assert_eq!(steps(Method::Perch), vec![5.0, 1.0, 0.5]);
        assert!(steps(Method::Bats).is_empty());
    }

    #[test]
    fn annotations_carry_region_tag() {
        let r = run(&[(1, 0.8)]);
        let new_id = || AnnotationId::from("a".to_string());
        let a = build_annotations(
            &r,
            &auto_tag_value(&r),
            &spans(&r, 0.5, true),
            "now",
            new_id,
            |_| false,
        );
        assert_eq!(a.len(), 1);
        assert!(has_auto_tag(&a[0], "battybirdnet-uk"));
        assert!(!annotation_tags::has_flag(&a[0].tags, UNLIKELY_HERE));
        let a = build_annotations(
            &r,
            &auto_tag_value(&r),
            &spans(&r, 0.5, true),
            "now",
            new_id,
            |_| true,
        );
        assert!(annotation_tags::has_flag(&a[0].tags, UNLIKELY_HERE));
        assert!(has_auto_tag(&a[0], "battybirdnet-uk"));
        assert_eq!(a[0].notes.as_deref(), Some("Pipistrellus pygmaeus"));
    }

    /// BirdNET+ V3.0 gives a window of digital silence no scores: it counts
    /// as below the minimum and splits a span, and its annotations get their
    /// own tag, so they never replace BirdNET V2.4's.
    #[test]
    fn unscored_windows_are_not_low() {
        let mut r = run(&[(0, 0.9), (0, 0.8), (0, 0.9)]);
        r.method = Method::BirdNetV3;
        r.region = None;
        r.windows[1].top.clear();
        assert_eq!(window_kind(&r, 1, 0.0), WindowKind::Below);
        let s = summarise(&r, 0.25);
        assert_eq!((s.species_windows, s.unscored_windows), (2, 1));
        assert!(s.low.is_empty() && low_match(&r, 1, 0.25).is_none());
        assert_eq!(s.low_windows, 0);
        assert_eq!(spans(&r, 0.25, true).len(), 2);
        assert_eq!(auto_tag_value(&r), "birdnet-v3");
        r.method = Method::BirdNet;
        assert_eq!(auto_tag_value(&r), "birdnet");
    }
}
