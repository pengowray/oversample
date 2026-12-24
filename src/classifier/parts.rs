//! The sets that Keep makes from a classifier's results: one for the whole
//! recording, or one for each part that "Analyse this part" was pressed for
//! ([`ClassifierRun::asked`]), so that Regenerate can read the same part.
//!
//! Parts that touch, or have a gap shorter than a window between them, are
//! one ([`crate::part_of::Parts`]), so no window is in two sets. A part whose
//! windows have a shorter step in some of it is one set too, with that step:
//! by itself, the inner part would have the windows round it a second time.

use super::{on_pass, passes_for, summary, types::ClassifierRun, Method};
use crate::part_of::{self, PartOf, Span};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_ipc::classifier::pass_starts;
use std::borrow::Cow;

/// How long a recording is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Length {
    pub rate: u32,
    pub total: u64,
}

impl Length {
    /// Of file `file`. Reactive.
    pub fn of(state: AppState, file: u64) -> Option<Self> {
        state.library.files().with(|files| {
            files.iter().find(|f| f.id == file).map(|f| Length {
                rate: f.audio.sample_rate,
                total: f.audio.source.total_samples(),
            })
        })
    }

    /// `secs` as samples of this recording.
    pub fn span(&self, (start, end): (f64, f64)) -> Span {
        let at = |s: f64| (s * f64::from(self.rate)).round().max(0.0) as u64;
        (at(start), at(end).min(self.total))
    }

    /// A window of `method`, in samples of this recording.
    pub fn window(&self, method: Method) -> u64 {
        (method.window_secs() * f64::from(self.rate)) as u64
    }
}

/// A set to keep.
pub struct SetOf<'r> {
    pub part: PartOf,
    /// The results in it.
    pub run: Cow<'r, ClassifierRun>,
    /// The step between its windows.
    pub step_secs: f64,
    /// Some windows of this step in the part have no results.
    pub unfinished: bool,
}

impl SetOf<'_> {
    /// The value of the `auto` tag of its annotations.
    pub fn id(&self) -> String {
        part_of::set_id(&summary::auto_tag_value(&self.run), self.part)
    }
}

/// The sets of `run`, on a recording of `length`: one for each part, or one
/// for the whole recording when all of it was asked for (also when that was
/// stopped), when it has windows end to end all over it, and when nothing was
/// asked for (the live view's readings).
pub fn sets_of(run: &ClassifierRun, length: Length) -> Vec<SetOf<'_>> {
    let whole = || SetOf {
        part: None,
        run: Cow::Borrowed(run),
        step_secs: run.step_secs,
        unfinished: !run.complete,
    };
    if run.whole_file || run.asked.whole() || run.asked.is_empty() {
        return vec![whole()];
    }
    run.asked
        .joined(length.total)
        .into_iter()
        .map(|part| match part {
            None => whole(),
            Some(span) => {
                let (step_secs, unfinished) = step_in(run, length, span);
                SetOf {
                    part,
                    run: Cow::Owned(run.within(part_of::secs(span, length.rate))),
                    step_secs,
                    unfinished,
                }
            }
        })
        .collect()
}

/// The shortest step that an Analyse of `span` used in it, and whether any
/// window it has there is missing.
fn step_in(run: &ClassifierRun, length: Length, span: Span) -> (f64, bool) {
    let method = run.method;
    let window = method.window_secs();
    let (from, to) = part_of::secs(span, length.rate);
    let in_part = |start: f64| start < to && start + window > from;
    let scored: Vec<f64> = run
        .windows
        .iter()
        .filter(|w| !w.live && in_part(w.start_s))
        .map(|w| w.start_s)
        .collect();
    // The windows on the 1.5 s grid that name bird boxes are of no step.
    let (names, _) = passes_for(method, window, method == Method::BirdNetV3);
    let mut coarser: Vec<u32> = names.into_iter().flat_map(|p| p.offsets).collect();
    let mut step = window;
    // From the longest.
    for (_, s) in summary::step_choices(method) {
        let offsets: Vec<u32> = passes_for(method, s, false)
            .0
            .into_iter()
            .flat_map(|p| p.offsets)
            .collect();
        let new: Vec<u32> = offsets
            .iter()
            .copied()
            .filter(|o| !coarser.contains(o))
            .collect();
        if !new.is_empty() && scored.iter().any(|&start| on_pass(method, &new, start)) {
            step = s;
        }
        coarser.extend(new);
    }
    (step, !has_windows(run, length, Some(span), step, false))
}

/// `run` has every window that overlaps `part` with `step_secs` between
/// them, and with `names` those that name the bird boxes in it.
pub fn has_windows(
    run: &ClassifierRun,
    length: Length,
    part: PartOf,
    step_secs: f64,
    names: bool,
) -> bool {
    let method = run.method;
    let (from, to) = part_of::secs(part.unwrap_or((0, length.total)), length.rate);
    passes_for(method, step_secs, names).0.iter().all(|p| {
        pass_starts(method, length.rate, length.total, &p.offsets)
            .into_iter()
            .map(|s| s as f64 / method.model_rate() as f64)
            .filter(|&s| s < to && s + method.window_secs() > from)
            .all(|s| run.window_at_start(s).is_some())
    })
}

/// `run`'s results in `part` as Birds and bats makes them: its windows of
/// `step_secs`, those that name bird boxes with `names`, and the readings at
/// the play position. An earlier Analyse of the part with a shorter step has
/// more.
pub fn only_step(
    run: &ClassifierRun,
    length: Length,
    part: Span,
    step_secs: f64,
    names: bool,
) -> ClassifierRun {
    let mut out = run.within(part_of::secs(part, length.rate));
    let (passes, _) = passes_for(run.method, step_secs, names);
    out.windows.retain(|w| {
        w.live
            || passes
                .iter()
                .any(|p| on_pass(run.method, &p.offsets, w.start_s))
    });
    out.step_secs = step_secs;
    out
}

/// True when results at or above `min_confidence` are in none of the sets of
/// `run`: Keep leaves them out.
pub fn leaves_out(
    run: &ClassifierRun,
    sets: &[SetOf],
    length: Length,
    min_confidence: f32,
) -> bool {
    let parts: Option<Vec<(f64, f64)>> = sets
        .iter()
        .map(|s| s.part.map(|p| part_of::secs(p, length.rate)))
        .collect();
    let Some(parts) = parts else {
        return false;
    };
    run.windows.iter().enumerate().any(|(i, w)| {
        !parts
            .iter()
            .any(|&(from, to)| w.start_s < to && w.end_s > from)
            && summary::window_kind(run, i, min_confidence) == summary::WindowKind::Species
    })
}

#[cfg(test)]
mod tests {
    use super::super::catalog;
    use super::super::{Score, WindowScores};
    use super::*;
    use std::sync::Arc;

    const RATE: u32 = 48_000;

    fn length(secs: u64) -> Length {
        Length {
            rate: RATE,
            total: secs * u64::from(RATE),
        }
    }

    /// Results of `method` with the windows that an Analyse of each of
    /// `asked` (seconds, and the step) gives.
    fn analysed(method: Method, secs: u64, asked: &[((f64, f64), f64)]) -> ClassifierRun {
        let l = length(secs);
        let mut run = ClassifierRun::empty(
            method,
            None,
            &catalog::BACKBONE,
            None,
            RATE,
            Arc::default(),
            method.window_secs(),
        );
        let mut embeddings = Vec::new();
        for &((from, to), step) in asked {
            for p in passes_for(method, step, false).0 {
                for s in pass_starts(method, RATE, l.total, &p.offsets) {
                    let start = s as f64 / method.model_rate() as f64;
                    let end = start + method.window_secs();
                    if start < to && end > from {
                        run.insert_reading(
                            &mut embeddings,
                            start,
                            end,
                            vec![Score::new(0, 0.9)],
                            &[],
                        );
                    }
                }
            }
            run.asked.add(Some(l.span((from, to))), l, method);
        }
        run
    }

    fn starts(run: &ClassifierRun) -> Vec<f64> {
        run.windows.iter().map(|w| w.start_s).collect()
    }

    fn s(secs: f64) -> u64 {
        (secs * f64::from(RATE)) as u64
    }

    #[test]
    fn a_shorter_step_in_the_middle_of_a_part_gives_one_set() {
        for asked in [
            [((10.0, 30.0), 3.0), ((15.0, 20.0), 1.0)],
            [((15.0, 20.0), 1.0), ((10.0, 30.0), 3.0)],
        ] {
            let run = analysed(Method::BirdNet, 60, &asked);
            let sets = sets_of(&run, length(60));
            let [set] = &sets[..] else {
                panic!("{} sets", sets.len())
            };
            assert_eq!(set.part, Some((s(10.0), s(30.0))));
            assert_eq!(set.id(), "birdnet@480000-1440000");
            // Every window once, and Regenerate can find more.
            assert_eq!(starts(&set.run), starts(&run));
            assert_eq!((set.step_secs, set.unfinished), (1.0, true));
            // The step was 1 s everywhere.
            let all = analysed(Method::BirdNet, 60, &[((10.0, 30.0), 1.0)]);
            let set = &sets_of(&all, length(60))[0];
            assert_eq!((set.step_secs, set.unfinished), (1.0, false));
        }
    }

    #[test]
    fn parts_apart_are_sets_of_their_own_with_their_own_step() {
        let run = analysed(
            Method::BirdNet,
            60,
            &[((10.0, 15.0), 3.0), ((40.0, 45.0), 1.0)],
        );
        let sets = sets_of(&run, length(60));
        let [a, b] = &sets[..] else {
            panic!("{} sets", sets.len())
        };
        assert_eq!((a.step_secs, a.unfinished), (3.0, false));
        assert_eq!((b.step_secs, b.unfinished), (1.0, false));
        assert_eq!(starts(&a.run), [9.0, 12.0]);
        // No window is in both.
        let mut both = [starts(&a.run), starts(&b.run)].concat();
        both.sort_by(f64::total_cmp);
        assert_eq!(both, starts(&run));
        assert!(!leaves_out(&run, &sets, length(60), 0.25));
    }

    /// The window from 18 to 21 s is in both 10 to 20 s and 20.5 to 30 s.
    #[test]
    fn a_window_over_a_short_gap_is_kept_once() {
        let run = analysed(
            Method::BirdNet,
            60,
            &[((10.0, 20.0), 3.0), ((20.5, 30.0), 3.0)],
        );
        let sets = sets_of(&run, length(60));
        assert_eq!(sets.len(), 1);
        assert_eq!(starts(&sets[0].run), starts(&run));
        assert!(!sets[0].unfinished);
    }

    #[test]
    fn two_halves_are_the_whole_recording() {
        let run = analysed(
            Method::BirdNet,
            200,
            &[((0.0, 100.0), 3.0), ((100.0, 200.0), 3.0)],
        );
        let sets = sets_of(&run, length(200));
        assert_eq!(sets.len(), 1);
        assert_eq!((sets[0].part, sets[0].id().as_str()), (None, "birdnet"));
        assert_eq!(sets[0].run.windows.len(), run.windows.len());
    }

    #[test]
    fn results_of_no_part_are_kept_as_unfinished() {
        // An Analyse of the whole recording that was stopped, or only the
        // live view's readings.
        let mut run = analysed(Method::BirdNet, 60, &[((0.0, 20.0), 3.0)]);
        run.asked = Default::default();
        let sets = sets_of(&run, length(60));
        assert_eq!((sets.len(), sets[0].part), (1, None));
        assert!(sets[0].unfinished);
    }

    /// The windows of a part that was stopped are that part's, not all that
    /// the recording has.
    #[test]
    fn a_part_that_was_stopped_is_a_part() {
        let mut run = analysed(Method::BirdNet, 60, &[((10.0, 40.0), 3.0)]);
        run.windows.truncate(4);
        let sets = sets_of(&run, length(60));
        let part = Some((s(10.0), s(40.0)));
        assert_eq!((sets.len(), sets[0].part), (1, part));
        assert!(sets[0].unfinished);
        assert_eq!(sets[0].run.windows.len(), 4);
    }

    /// Whichever came first, every result is in the set.
    #[test]
    fn a_stopped_analyse_of_all_of_it_and_a_part_are_one_set() {
        let mut run = analysed(Method::BirdNet, 60, &[((0.0, 60.0), 3.0)]);
        run.windows
            .retain(|w| w.start_s < 12.0 || (w.start_s >= 30.0 && w.start_s < 40.0));
        for whole_first in [true, false] {
            run.asked = Default::default();
            for whole in [whole_first, !whole_first] {
                let part = (!whole).then(|| (s(30.0), s(40.0)));
                run.asked.add(part, length(60), Method::BirdNet);
            }
            let sets = sets_of(&run, length(60));
            assert_eq!((sets.len(), sets[0].part), (1, None));
            assert!(sets[0].unfinished);
            assert_eq!(sets[0].run.windows.len(), run.windows.len());
        }
    }

    #[test]
    fn results_outside_the_parts_are_left_out() {
        let mut run = analysed(Method::BirdNet, 60, &[((10.0, 20.0), 3.0)]);
        run.labels = Arc::new(vec![super::super::SpeciesLabel {
            scientific: "Turdus merula".into(),
            common: "Common blackbird".into(),
            is_species: true,
            is_sound: false,
        }]);
        run.windows.push(WindowScores {
            start_s: 40.0,
            end_s: 43.0,
            top: vec![Score::new(0, 0.9)],
            slot: 0,
            live: true,
        });
        let sets = sets_of(&run, length(60));
        assert_eq!(sets[0].run.windows.len(), run.windows.len() - 1);
        assert!(leaves_out(&run, &sets, length(60), 0.25));
        assert!(!leaves_out(&run, &sets, length(60), 0.95));
    }

    /// Birds and bats asks for windows 3 s apart in a part that BirdNET+ V3.0
    /// alone has scored every 1 s before.
    #[test]
    fn birds_and_bats_keeps_the_windows_of_its_own_step() {
        let method = Method::BirdNetV3;
        let l = length(60);
        let part = (s(12.0), s(24.0));
        let mut run = analysed(method, 60, &[((12.0, 24.0), 1.0)]);
        assert!(has_windows(&run, l, Some(part), 3.0, false));
        assert!(!has_windows(&run, l, Some(part), 3.0, true));
        let mut embeddings = Vec::new();
        for start in [10.5, 13.5, 16.5, 19.5, 22.5] {
            let top = vec![Score::new(0, 0.9)];
            run.insert_reading(&mut embeddings, start, start + 3.0, top, &[]);
        }
        assert!(has_windows(&run, l, Some(part), 3.0, true));
        assert!(!has_windows(&run, l, None, 3.0, true));
        let kept = only_step(&run, l, part, 3.0, true);
        assert_eq!(kept.step_secs, 3.0);
        assert_eq!(
            starts(&kept),
            [10.5, 12.0, 13.5, 15.0, 16.5, 18.0, 19.5, 21.0, 22.5]
        );
    }
}
