//! Grouping the detections that are not bat calls into runs.
//!
//! A noisy recording gives hundreds of tones, clicks and pulses a few
//! milliseconds long. [`group_runs`] joins the ones that belong together, so
//! a view of many seconds can draw one box round them (as [`super::trains`]
//! does for bat calls). It walks the detections in time order and adds each
//! one to the run of the same kind that
//!
//! - ended at most `max_gap_s` before this detection started, and
//! - has a frequency range within `max_freq_step_hz` of this detection's
//!   range (the ranges overlap, or the space between them is that small).
//!
//! When several runs qualify, the one whose latest peak is nearest in
//! frequency wins, so two pulse trains at once at different frequencies give
//! two runs. A detection that fits no run starts one, so every detection that
//! is not a bat call is in exactly one run, alone or not.
//!
//! This changes nothing the detector finds: [`super::DETECTOR_ID`] stays.

use super::classify::CallKind;
use super::scan::DetectedCall;
use super::trains::CallTrain;

/// A run of detections of one kind.
#[derive(Clone, Debug, PartialEq)]
pub struct DetectionRun {
    pub kind: CallKind,
    /// Start of the first detection, in seconds.
    pub start_s: f64,
    /// End of the last detection, in seconds.
    pub end_s: f64,
    /// Lowest and highest frequency of any detection's range, in Hz.
    pub min_freq_hz: f32,
    pub max_freq_hz: f32,
    /// The run's detections, as indices into the slice given to
    /// [`group_runs`], in time order.
    pub calls: Vec<usize>,
    /// The usual time from the start of one detection to the start of the
    /// next, in seconds: the median, so the pauses in a long run do not
    /// count. 0 for a run of one.
    pub median_step_s: f64,
}

/// Fill in [`DetectionRun::median_step_s`]; `run.calls` must be in time
/// order.
fn set_median_step(run: &mut DetectionRun, calls: &[DetectedCall]) {
    // An echo is part of its call here: it makes the boxes no more crowded.
    let in_run = run.calls.iter().filter_map(|&i| calls.get(i));
    let starts: Vec<f64> = in_run
        .filter(|c| run.kind == CallKind::Echo || c.kind != CallKind::Echo)
        .map(|c| c.start_s)
        .collect();
    let mut steps: Vec<f64> = starts.windows(2).map(|w| w[1] - w[0]).collect();
    run.median_step_s = if steps.is_empty() {
        0.0
    } else {
        let mid = steps.len() / 2;
        *steps.select_nth_unstable_by(mid, f64::total_cmp).1
    };
}

/// Group the detections in `calls` (in time order, as a scan gives them)
/// that are not bat calls ([`CallKind::Bat`], [`CallKind::Single`]) or their
/// echoes into runs; see the module documentation.
pub fn group_runs(
    calls: &[DetectedCall],
    max_gap_s: f64,
    max_freq_step_hz: f32,
) -> Vec<DetectionRun> {
    group_runs_of(calls, max_gap_s, max_freq_step_hz, |_, c| {
        !matches!(c.kind, CallKind::Bat | CallKind::Single | CallKind::Echo)
    })
}

/// [`group_runs`] over the detections `wanted(index, detection)` picks, of
/// any kind.
pub fn group_runs_of(
    calls: &[DetectedCall],
    max_gap_s: f64,
    max_freq_step_hz: f32,
    wanted: impl Fn(usize, &DetectedCall) -> bool,
) -> Vec<DetectionRun> {
    let mut runs: Vec<DetectionRun> = Vec::new();
    // Peak frequency of each run's latest detection.
    let mut last_peak: Vec<f32> = Vec::new();
    // Runs that may still take a detection, by index into `runs`.
    let mut open: Vec<usize> = Vec::new();

    for (i, call) in calls.iter().enumerate() {
        if !wanted(i, call) {
            continue;
        }
        let peak = call.event.peak_freq_hz;
        let (lo, hi) = (call.event.min_freq_hz, call.event.max_freq_hz);
        open.retain(|&r| call.start_s - runs[r].end_s <= max_gap_s);
        let best = open
            .iter()
            .copied()
            .filter(|&r| {
                let run = &runs[r];
                run.kind == call.kind
                    && lo <= run.max_freq_hz + max_freq_step_hz
                    && hi >= run.min_freq_hz - max_freq_step_hz
            })
            .min_by(|&a, &b| {
                (last_peak[a] - peak)
                    .abs()
                    .total_cmp(&(last_peak[b] - peak).abs())
            });
        match best {
            Some(r) => {
                let run = &mut runs[r];
                run.end_s = run.end_s.max(call.end_s);
                run.min_freq_hz = run.min_freq_hz.min(lo);
                run.max_freq_hz = run.max_freq_hz.max(hi);
                run.calls.push(i);
                last_peak[r] = peak;
            }
            None => {
                open.push(runs.len());
                last_peak.push(peak);
                runs.push(DetectionRun {
                    kind: call.kind,
                    start_s: call.start_s,
                    end_s: call.end_s,
                    min_freq_hz: lo,
                    max_freq_hz: hi,
                    calls: vec![i],
                    median_step_s: 0.0,
                });
            }
        }
    }
    for run in &mut runs {
        set_median_step(run, calls);
    }
    runs
}

/// Bat calls for one box each: trains whose boxes overlap in time and in
/// frequency are joined (two bats calling over each other, or one train the
/// grouping split), and each bat call outside every train
/// ([`CallKind::Single`] included) whose middle is inside a group's box
/// joins that group, and so do their echoes. A group's kind is [`CallKind::Bat`], and its `calls`
/// are in time order. Calls that end up in no group are left out.
///
/// `trains` index into `calls`, as [`super::group_trains`] gives them.
pub fn group_bat_calls(calls: &[DetectedCall], trains: &[CallTrain]) -> Vec<DetectionRun> {
    let mut order: Vec<&CallTrain> = trains.iter().collect();
    order.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    let mut groups: Vec<DetectionRun> = Vec::new();
    let mut in_train = vec![false; calls.len()];
    // Groups a later train may still overlap, by index into `groups`.
    let mut open: Vec<usize> = Vec::new();
    for t in order {
        for &i in &t.calls {
            if let Some(x) = in_train.get_mut(i) {
                *x = true;
            }
        }
        open.retain(|&g| groups[g].end_s >= t.start_s);
        let hit = open.iter().copied().find(|&g| {
            t.min_freq_hz <= groups[g].max_freq_hz && t.max_freq_hz >= groups[g].min_freq_hz
        });
        match hit {
            Some(g) => {
                let g = &mut groups[g];
                g.end_s = g.end_s.max(t.end_s);
                g.min_freq_hz = g.min_freq_hz.min(t.min_freq_hz);
                g.max_freq_hz = g.max_freq_hz.max(t.max_freq_hz);
                g.calls.extend_from_slice(&t.calls);
            }
            None => {
                open.push(groups.len());
                groups.push(DetectionRun {
                    kind: CallKind::Bat,
                    start_s: t.start_s,
                    end_s: t.end_s,
                    min_freq_hz: t.min_freq_hz,
                    max_freq_hz: t.max_freq_hz,
                    calls: t.calls.clone(),
                    median_step_s: 0.0,
                });
            }
        }
    }
    // Groups are in start order: for each stray call, look at the groups
    // that start before its middle.
    for (i, c) in calls.iter().enumerate() {
        if in_train[i] || !matches!(c.kind, CallKind::Bat | CallKind::Single | CallKind::Echo) {
            continue;
        }
        let mid = 0.5 * (c.start_s + c.end_s);
        let peak = c.event.peak_freq_hz;
        let before = groups.partition_point(|g| g.start_s <= mid);
        if let Some(g) = groups[..before]
            .iter_mut()
            .rev()
            .find(|g| g.end_s >= mid && g.min_freq_hz <= peak && peak <= g.max_freq_hz)
        {
            g.calls.push(i);
        }
    }
    for g in &mut groups {
        g.calls.sort_unstable();
        set_median_step(g, calls);
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::detector::CallEvent;

    const FS: f64 = 192_000.0;

    /// A 3 ms detection at `at_s`, 4 kHz wide round `peak_khz`.
    fn call(at_s: f64, peak_khz: f32, kind: CallKind) -> DetectedCall {
        let start = (at_s * FS) as u64;
        let end = start + (0.003 * FS) as u64;
        DetectedCall {
            event: CallEvent {
                start_sample: start,
                end_sample: end,
                peak_freq_hz: peak_khz * 1000.0,
                peak_db_above_floor: 30.0,
                audible_db_above_floor: -3.0,
                min_freq_hz: (peak_khz - 2.0) * 1000.0,
                max_freq_hz: (peak_khz + 2.0) * 1000.0,
            },
            start_s: start as f64 / FS,
            end_s: end as f64 / FS,
            kind,
            contour: Vec::new(),
            steady_s: 0.0,
            gaps: Vec::new(),
            quiet: false,
        }
    }

    fn runs(calls: &[DetectedCall]) -> Vec<DetectionRun> {
        group_runs(calls, 0.5, 5_000.0)
    }

    #[test]
    fn pulses_close_in_time_and_frequency_are_one_run() {
        let calls: Vec<_> = (0..20)
            .map(|i| call(1.0 + i as f64 * 0.05, 30.0, CallKind::PeriodicPulse))
            .collect();
        let r = runs(&calls);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].calls, (0..20).collect::<Vec<_>>());
        assert_eq!(r[0].start_s, calls[0].start_s);
        assert_eq!(r[0].end_s, calls[19].end_s);
        assert_eq!((r[0].min_freq_hz, r[0].max_freq_hz), (28_000.0, 32_000.0));
        assert!((r[0].median_step_s - 0.05).abs() < 1e-4);
    }

    #[test]
    fn a_pause_longer_than_the_gap_starts_a_new_run() {
        let calls = [
            call(1.0, 30.0, CallKind::Tone),
            call(1.2, 30.0, CallKind::Tone),
            call(2.0, 30.0, CallKind::Tone),
        ];
        let r = runs(&calls);
        assert_eq!(
            r.iter().map(|r| r.calls.clone()).collect::<Vec<_>>(),
            [vec![0, 1], vec![2]]
        );
    }

    #[test]
    fn kinds_are_kept_apart() {
        let calls = [
            call(1.0, 30.0, CallKind::Tone),
            call(1.1, 30.0, CallKind::Broadband),
            call(1.2, 30.0, CallKind::Tone),
        ];
        let r = runs(&calls);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].calls, [0, 2]);
        assert_eq!(r[1].calls, [1]);
    }

    #[test]
    fn two_bands_at_once_give_two_runs() {
        let calls = [
            call(1.0, 30.0, CallKind::PeriodicPulse),
            call(1.05, 80.0, CallKind::PeriodicPulse),
            call(1.1, 30.0, CallKind::PeriodicPulse),
            call(1.15, 80.0, CallKind::PeriodicPulse),
        ];
        let r = runs(&calls);
        assert_eq!(
            r.iter().map(|r| r.calls.clone()).collect::<Vec<_>>(),
            [vec![0, 2], vec![1, 3]]
        );
    }

    fn bat_groups(calls: &[DetectedCall]) -> Vec<Vec<usize>> {
        let trains = crate::dsp::call_detect::group_trains(calls, &Default::default());
        group_bat_calls(calls, &trains)
            .into_iter()
            .map(|g| g.calls)
            .collect()
    }

    #[test]
    fn trains_that_overlap_in_time_and_frequency_are_one_group() {
        // Two trains 8 kHz apart (too far for one train), calls interleaved.
        let two = |half_width_khz: f32| {
            let mut calls = [
                call(1.0, 40.0, CallKind::Bat),
                call(1.05, 48.0, CallKind::Bat),
                call(1.1, 40.0, CallKind::Bat),
                call(1.15, 48.0, CallKind::Bat),
            ];
            for c in &mut calls {
                c.event.min_freq_hz = c.event.peak_freq_hz - half_width_khz * 1000.0;
                c.event.max_freq_hz = c.event.peak_freq_hz + half_width_khz * 1000.0;
            }
            calls
        };
        // Ranges 38 to 42 and 46 to 50 kHz: apart.
        assert_eq!(bat_groups(&two(2.0)), [vec![0, 2], vec![1, 3]]);
        // Ranges 34 to 46 and 42 to 54 kHz: one group.
        assert_eq!(bat_groups(&two(6.0)), [vec![0, 1, 2, 3]]);
    }

    #[test]
    fn a_single_call_inside_a_group_joins_it_and_one_outside_does_not() {
        let calls = [
            call(1.0, 40.0, CallKind::Bat),
            call(1.1, 41.0, CallKind::Single),
            call(1.15, 90.0, CallKind::Single),
            call(1.2, 40.0, CallKind::Bat),
            call(3.0, 40.0, CallKind::Single),
            call(3.1, 40.0, CallKind::Tone),
        ];
        assert_eq!(bat_groups(&calls), [vec![0, 1, 3]]);
    }

    #[test]
    fn picked_detections_of_any_kind_can_be_grouped() {
        let calls = [
            call(1.0, 95.0, CallKind::Single),
            call(1.3, 30.0, CallKind::Tone),
            call(1.4, 95.0, CallKind::Single),
            call(1.8, 96.0, CallKind::Single),
        ];
        let r = group_runs_of(&calls, 0.5, 5_000.0, |i, c| {
            c.kind == CallKind::Single && i != 3
        });
        assert_eq!(r.len(), 1);
        assert_eq!(
            (r[0].kind, r[0].calls.clone()),
            (CallKind::Single, vec![0, 2])
        );
    }

    #[test]
    fn bat_calls_are_left_out_and_every_other_detection_is_in_one_run() {
        let calls = [
            call(1.0, 45.0, CallKind::Bat),
            call(1.1, 30.0, CallKind::Audible),
            call(1.2, 45.0, CallKind::Single),
            call(5.0, 60.0, CallKind::TooLow),
        ];
        let r = runs(&calls);
        assert_eq!(
            r.iter().map(|r| r.calls.clone()).collect::<Vec<_>>(),
            [vec![1], vec![3]]
        );
    }
}
