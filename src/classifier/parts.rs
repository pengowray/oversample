//! The sets that Keep makes from a classifier's results: one for the whole
//! recording, or one for each part that "Analyse this part" was pressed for
//! ([`ClassifierRun::asked`]), so that Regenerate can read the same part.
//!
//! Parts that touch, or have a gap shorter than a window between them, are
//! one ([`crate::part_of::Parts`]), so no window is in two sets. A part whose
//! windows have a shorter step in some of it is one set too, with that step:
//! by itself, the inner part would have the windows round it a second time.
//!
//! A finished set has the windows of its step and no others, because those are
//! what Regenerate scores ([`finished`]). The results can have more: the
//! windows on the 1.5 s grid that name bird boxes, and the readings at the play
//! position.

use super::{on_pass, passes_for, summary, types::ClassifierRun, types::WindowScores, Method};
use crate::part_of::{self, PartOf, Span};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_ipc::classifier::{boxes::CLIP_HOP_S, pass_starts};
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
/// stopped), when it has all windows of its step, and when nothing was asked
/// for (the live view's readings).
///
/// Two parts with a gap of a few seconds between them can have windows end to
/// end over the whole recording ([`ClassifierRun::whole_file`]) without those
/// of their shorter step in the gap. They stay two sets, which are finished.
pub fn sets_of(run: &ClassifierRun, length: Length) -> Vec<SetOf<'_>> {
    let whole = || {
        let step_secs = run.step_secs;
        // One that was stopped can have them all: the windows that name bird
        // boxes are scored last.
        let done =
            run.complete || run.asked.whole() && has_windows(run, length, None, step_secs, false);
        finished(Cow::Borrowed(run), length, None, (step_secs, done))
    };
    if run.complete || run.asked.whole() || run.asked.is_empty() {
        return vec![whole()];
    }
    run.asked
        .joined(length.total)
        .into_iter()
        .map(|part| match part {
            None => whole(),
            Some(span) => {
                let step = step_in(run, length, span);
                let run = run.within(part_of::secs(span, length.rate));
                finished(Cow::Owned(run), length, part, step)
            }
        })
        .collect()
}

/// The times (seconds) that `run`, the results for a recording of `length`,
/// is of: the parts that are done, and what there are results for of the
/// others.
pub fn times_done(run: &ClassifierRun, length: Length) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    for set in sets_of(run, length) {
        let (from, to) = part_of::secs(set.part.unwrap_or((0, length.total)), length.rate);
        let cells = match set.unfinished {
            true => set.run.cells(),
            false => vec![(from, to)],
        };
        for (start, end) in cells {
            let (start, end) = (start.max(from), end.min(to));
            match out.last_mut() {
                Some(last) if start - last.1 < 1e-6 => last.1 = last.1.max(end),
                _ if end > start => out.push((start, end)),
                _ => {}
            }
        }
    }
    out
}

/// True when some of what Analyse was pressed for has no results in `run`,
/// those for a recording of `length`: it is going, was stopped or failed. With
/// `part`, only what is in that part counts. Not for a shorter step that is
/// only in some of it.
pub fn part_way(run: &ClassifierRun, length: Length, part: PartOf) -> bool {
    let step = run.method.window_secs();
    (run.asked.all(length.total).into_iter())
        .filter_map(|set| part_of::in_both(set, part))
        .any(|set| !has_windows(run, length, set, step, false))
}

/// The set of `part`, whose results are `run`, from its step and whether all
/// windows of that step are done. When they are, the set has those alone, so
/// that Regenerate gives the same annotations: each window has a part of the
/// time (`types::cells`) that depends on the windows next to it.
///
/// An Analyse with 3 s windows end to end that also names bird boxes scores
/// all windows with 1.5 s between them. Then that is the set's step.
fn finished<'r>(
    run: Cow<'r, ClassifierRun>,
    length: Length,
    part: PartOf,
    (mut step_secs, done): (f64, bool),
) -> SetOf<'r> {
    if !done {
        return SetOf {
            part,
            run,
            step_secs,
            unfinished: true,
        };
    }
    let method = run.method;
    if step_secs == method.window_secs()
        && method == Method::BirdNetV3
        && has_windows(&run, length, part, CLIP_HOP_S, false)
    {
        step_secs = CLIP_HOP_S;
    }
    SetOf {
        part,
        run: keep_step(run, step_secs, false),
        step_secs,
        unfinished: false,
    }
}

/// The shortest step that an Analyse of `span` used in it, and whether all
/// windows it has there are done.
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
    (step, has_windows(run, length, Some(span), step, false))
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

/// `run`'s results in `part` as Birds and bats and its Regenerate make them:
/// the windows of `step_secs`, and with `names` those that name bird boxes. An
/// earlier Analyse of the part with a shorter step has more, and so do the
/// readings at the play position.
pub fn only_step(
    run: &ClassifierRun,
    length: Length,
    part: PartOf,
    step_secs: f64,
    names: bool,
) -> ClassifierRun {
    let run = match part {
        Some(span) => Cow::Owned(run.within(part_of::secs(span, length.rate))),
        None => Cow::Borrowed(run),
    };
    let mut out = keep_step(run, step_secs, names).into_owned();
    out.step_secs = step_secs;
    out
}

/// `run` without the windows that an Analyse with `step_secs` does not score,
/// with `names` one that also names bird boxes.
fn keep_step(run: Cow<ClassifierRun>, step_secs: f64, names: bool) -> Cow<ClassifierRun> {
    let method = run.method;
    let (passes, _) = passes_for(method, step_secs, names);
    let of_step = |w: &WindowScores| {
        let mut passes = passes.iter();
        passes.any(|p| on_pass(method, &p.offsets, w.start_s))
    };
    if run.windows.iter().all(of_step) {
        return run;
    }
    let mut run = run.into_owned();
    run.windows.retain(of_step);
    Cow::Owned(run)
}

/// True when an Analyse with `step_secs` scores the window of `method` that
/// starts at `start_s`.
pub fn on_step(method: Method, step_secs: f64, start_s: f64) -> bool {
    let (passes, _) = passes_for(method, step_secs, false);
    (passes.iter()).any(|p| on_pass(method, &p.offsets, start_s))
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

    /// The windows with `step` that overlap `part` (seconds), with `names`
    /// those that name bird boxes too.
    fn scored(method: Method, l: Length, part: (f64, f64), step: f64, names: bool) -> Vec<f64> {
        let mut out: Vec<f64> = (passes_for(method, step, names).0.iter())
            .flat_map(|p| pass_starts(method, l.rate, l.total, &p.offsets))
            .map(|s| s as f64 / f64::from(method.model_rate()))
            .filter(|s| *s < part.1 && s + method.window_secs() > part.0)
            .collect();
        out.sort_by(f64::total_cmp);
        out
    }

    fn add(run: &mut ClassifierRun, starts: &[f64], live: bool) {
        for &start in starts {
            let end = start + run.window_secs;
            let top = vec![Score::new(0, 0.9)];
            if let Some(at) = run.insert_reading(&mut Vec::new(), start, end, top, &[]) {
                run.windows[at].live = live;
            }
        }
    }

    /// Every method and every step the app has, with and without bird boxes,
    /// for the whole recording and a part, also with readings at the play
    /// position from before: the set has the windows that Regenerate scores,
    /// so its annotations are the same.
    #[test]
    fn a_finished_set_has_the_windows_that_regenerate_scores() {
        let l = length(20);
        let v3 = Method::BirdNetV3;
        for method in [Method::BirdNet, v3, Method::Perch, Method::Bats] {
            let mut steps: Vec<f64> = summary::step_choices(method).iter().map(|s| s.1).collect();
            if steps.is_empty() {
                steps.push(method.window_secs());
            }
            for (step, names, part, live) in steps.iter().flat_map(|&step| {
                [false, true].into_iter().flat_map(move |names| {
                    [None, Some((s(4.0), s(13.0)))]
                        .into_iter()
                        .flat_map(move |part| {
                            [false, true].map(move |live| (step, names, part, live))
                        })
                })
            }) {
                if names && method != v3 {
                    continue;
                }
                let secs = part_of::secs(part.unwrap_or((0, l.total)), l.rate);
                let mut run = analysed(method, 20, &[]);
                if live {
                    add(&mut run, &[4.25, 5.0, 6.75, 7.0], true);
                }
                // A box over the end of a part has windows outside it.
                let boxes = (secs.0, secs.1 + 2.0);
                let analyse = scored(method, l, if names { boxes } else { secs }, step, names);
                add(&mut run, &analyse, false);
                run.pass_done(|start| analyse.contains(&start));
                run.asked.add(part, l, method);
                run.step_secs = step;
                run.complete = part.is_none();

                let sets = sets_of(&run, l);
                let what = format!("{method:?}, step {step}, names {names}, {part:?}, live {live}");
                let [set] = &sets[..] else {
                    panic!("{what}: {} sets", sets.len())
                };
                assert_eq!((set.part, set.unfinished), (part, false), "{what}");
                let kept_step = if names && step == 3.0 { 1.5 } else { step };
                assert_eq!(set.step_secs, kept_step, "{what}");
                let again = super::super::step_for(method, set.step_secs);
                assert_eq!(
                    starts(&set.run),
                    scored(method, l, secs, again, false),
                    "{what}"
                );
            }
        }
    }

    /// Stop after the windows end to end, with some of those that name bird
    /// boxes: a set with 3 s between its windows that is not missing any.
    #[test]
    fn the_times_done_are_the_parts_and_what_the_others_have() {
        let (m, l) = (Method::BirdNetV3, length(60));
        // Its windows start at 6 s and end at 15 s.
        let mut r = analysed(m, 60, &[((6.5, 12.25), 3.0)]);
        assert_eq!(times_done(&r, l), [(6.5, 12.25)]);
        // Stopped after its first window.
        r.asked.add(Some(l.span((30.0, 40.0))), l, m);
        add(&mut r, &[30.0], false);
        // Not of a part.
        add(&mut r, &[50.0], true);
        assert_eq!(times_done(&r, l), [(6.5, 12.25), (30.0, 33.0)]);
    }

    #[test]
    fn some_windows_that_name_boxes_do_not_make_a_step() {
        let method = Method::BirdNetV3;
        let l = length(20);
        for part in [None, Some((s(3.0), s(12.0)))] {
            let secs = part_of::secs(part.unwrap_or((0, l.total)), l.rate);
            let mut run = analysed(method, 20, &[]);
            add(&mut run, &scored(method, l, secs, 3.0, false), false);
            add(&mut run, &[4.5, 7.5], false);
            run.asked.add(part, l, method);
            let sets = sets_of(&run, l);
            assert_eq!((sets[0].step_secs, sets[0].unfinished), (3.0, false));
            assert_eq!(starts(&sets[0].run), scored(method, l, secs, 3.0, false));
            // Without all of those, it keeps what there is.
            run.windows.remove(0);
            let sets = sets_of(&run, l);
            assert!(sets[0].unfinished);
            assert_eq!(starts(&sets[0].run), starts(&run));
        }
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

    /// The windows from 9 to 12 s and 12 to 15 s are over the gap from 10 to
    /// 14 s, so the recording has windows end to end, but not every 1 s.
    #[test]
    fn parts_with_a_shorter_step_and_a_short_gap_stay_two_sets() {
        for method in [Method::BirdNet, Method::BirdNetV3] {
            let mut run = analysed(method, 20, &[((1.0, 10.0), 1.0), ((14.0, 20.0), 1.0)]);
            assert!(has_windows(&run, length(20), None, 3.0, false));
            run.whole_file = true;
            run.step_secs = 1.0;
            run.spacing_secs = 3.0;
            let sets = sets_of(&run, length(20));
            let found: Vec<_> = (sets.iter())
                .map(|set| (set.part, set.step_secs, set.unfinished))
                .collect();
            let first = (Some((s(1.0), s(10.0))), 1.0, false);
            let second = (Some((s(14.0), s(20.0))), 1.0, false);
            assert_eq!(found, [first, second], "{method:?}");
            assert!(!leaves_out(&run, &sets, length(20), 0.25));
            // With all windows of the step, it is the whole recording.
            run.complete = true;
            assert_eq!(sets_of(&run, length(20)).len(), 1);
        }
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

    /// The windows from 9 s to 21 s are there.
    #[test]
    fn a_stopped_part_is_part_way_only_where_it_has_no_results() {
        let (m, l) = (Method::BirdNet, length(60));
        let mut run = analysed(m, 60, &[((10.0, 40.0), 3.0)]);
        run.windows.truncate(4);
        let way = |run: &ClassifierRun, part: Option<(f64, f64)>| {
            part_way(run, l, part.map(|p| l.span(p)))
        };
        assert!(way(&run, None));
        assert!(way(&run, Some((30.0, 35.0))));
        // All of it was done before the stop.
        assert!(!way(&run, Some((12.0, 20.0))));
        // Not asked for.
        assert!(!way(&run, Some((45.0, 50.0))));
        // Another part that is done.
        run.asked.add(Some(l.span((50.0, 56.0))), l, m);
        add(&mut run, &scored(m, l, (50.0, 56.0), 3.0, false), false);
        assert!(!way(&run, Some((50.0, 56.0))));
        assert!(way(&run, None));
        // A shorter step in some of it is not a stop.
        let steps = analysed(m, 60, &[((10.0, 30.0), 3.0), ((15.0, 20.0), 1.0)]);
        assert!(!way(&steps, None));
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
        let kept = only_step(&run, l, Some(part), 3.0, true);
        assert_eq!(kept.step_secs, 3.0);
        assert_eq!(
            starts(&kept),
            [10.5, 12.0, 13.5, 15.0, 16.5, 18.0, 19.5, 21.0, 22.5]
        );
    }
}
