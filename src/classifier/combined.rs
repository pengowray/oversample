//! The combined scan, the Call detection tab's Birds and bats method: every model
//! that suits the recording, one after another, so one Analyse finds bird
//! boxes, bat calls and the species of both.
//!
//! - The in-built call detector runs on its own, as for its own method
//!   (`call_detection_panel::search_when_open`); it finds bat calls, and
//!   tones, clicks and other noise, in recordings of 96 kHz or more
//!   ([`detector_runs`]). Below that, almost everything it finds is speech
//!   or noise between 15 and 22 kHz.
//! - BirdNET+ V3.0 names birds, insects, frogs and mammals, and Just-Bird
//!   finds each bird sound as a box (`super::boxes`), whatever "Find bird
//!   boxes" is set to for BirdNET+ V3.0 on its own.
//! - BattyBirdNET names the bats, for recordings of 96 kHz or more, with the
//!   region picked for it (Auto by default).
//!
//! Opening the tab runs only Just-Bird ([`super::find_boxes`]), when its model
//! is on this device: the bird boxes, without names until an Analyse, which
//! then names those boxes rather than finding them again.
//!
//! Each model's results are kept under its own method, as if it had been
//! picked on its own, so picking that method afterwards shows them in full.
//! One generation covers the whole scan, so Stop or a new run ends every
//! stage, and the status never says Done between stages.

use super::{
    bat_pick, cancel, ensure_files, finds_boxes_for, is_latest, next_generation, run_key, run_task,
    BirdBoxes, ClassifierError, Method, ModelChoice, ModelFile, RunStatus,
};
use crate::channel_choice::{measured, measured_untracked};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_ipc::classifier::BATS_MIN_SOURCE_RATE;

/// One model the combined scan runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    pub choice: ModelChoice,
    /// BirdNET+ V3.0 also finds bird boxes.
    pub boxes: bool,
}

/// True when the in-built call detector runs on file `file_id` under the
/// combined scan: its sample rate (after "Correct for ×10 time expansion",
/// if used) is at least [`BATS_MIN_SOURCE_RATE`], as for BattyBirdNET.
/// Reactive.
pub fn detector_runs(state: AppState, file_id: u64) -> bool {
    state.library.files().with(|files| {
        files
            .iter()
            .find(|f| f.id == file_id)
            .is_some_and(|f| f.audio.sample_rate >= BATS_MIN_SOURCE_RATE)
    })
}

/// The models the combined scan runs on file `file_id`, in order: BirdNET+
/// V3.0 (with bird boxes unless the file is a heterodyne recording), then
/// BattyBirdNET when the sample rate is 96 kHz or more. Reactive.
pub fn stages(state: AppState, file_id: u64) -> Vec<Stage> {
    let rate = state.library.files().with(|files| {
        files
            .iter()
            .find(|f| f.id == file_id)
            .map(|f| f.audio.sample_rate)
    });
    let Some(rate) = rate else {
        return Vec::new();
    };
    let mut out = vec![Stage {
        choice: ModelChoice::BirdNetV3,
        boxes: finds_boxes_for(state, file_id),
    }];
    if rate >= BATS_MIN_SOURCE_RATE {
        out.push(Stage {
            choice: ModelChoice::Bats(bat_pick::bat_scope(state)),
            boxes: false,
        });
    }
    out
}

/// Every model file the combined scan of `file_id` needs. Reactive.
pub fn files(state: AppState, file_id: u64) -> Vec<&'static ModelFile> {
    let mut out: Vec<&'static ModelFile> = Vec::new();
    for s in stages(state, file_id) {
        let mut f = s.choice.files();
        if s.boxes {
            f.push(&super::catalog::JUST_BIRD);
        }
        for f in f {
            if !out.iter().any(|o| o.id == f.id) {
                out.push(f);
            }
        }
    }
    out
}

/// The methods whose results the combined scan of `file_id` makes. Reactive.
pub fn methods(state: AppState, file_id: u64) -> Vec<Method> {
    stages(state, file_id)
        .iter()
        .map(|s| s.choice.method())
        .collect()
}

/// True when every method of the combined scan has results for the channels
/// now chosen of file `file_id` from an Analyse, and the bird boxes have been
/// looked for where they apply. Reactive.
pub fn analysed(state: AppState, file_id: u64) -> bool {
    let stages = stages(state, file_id);
    if stages
        .iter()
        .any(|s| s.boxes && !super::boxes::found_for(state, file_id))
    {
        return false;
    }
    state.classifier.results().with(|m| {
        stages.iter().all(|s| {
            m.get(&run_key(state, file_id, s.choice.method()))
                .is_some_and(|r| r.analysed_windows() > 0)
        })
    })
}

/// True when the call detector and the noise scan should run on this file
/// under Birds and bats: Analyse was pressed for the channels now chosen of
/// it this session, or they have the models' results already. Opening the
/// tab starts nothing.
pub fn wanted(state: AppState, file_id: u64) -> bool {
    asked(state, file_id) || analysed(state, file_id)
}

/// True when Analyse was pressed this session for the channels now chosen of
/// file `file_id`. Reactive.
pub fn asked(state: AppState, file_id: u64) -> bool {
    let channels = measured(state, file_id);
    state
        .call_detection
        .combined_asked()
        .with(|asked| asked.contains(&channels))
}

/// Run the combined scan on file `file_id` (the current file): download what
/// is missing, then each stage in turn. Every stage reads the channels chosen
/// now. Cancels any other run.
pub fn run(state: AppState, file_id: u64) {
    let channels = measured_untracked(state, file_id);
    state.call_detection.combined_asked().update(|asked| {
        asked.insert(channels);
    });
    cancel(state);
    let generation = next_generation(state);
    let stages = untrack(|| stages(state, file_id));
    let files = untrack(|| files(state, file_id));
    let Some(first) = stages.first().copied() else {
        return;
    };
    let n = stages.len();
    state.classifier.combined_stage().set(Some((file_id, 0, n)));
    state.classifier.run().set(RunStatus::LoadingModel {
        file_id,
        method: first.choice.method(),
    });
    spawn_local(async move {
        let fail = |method: Method, error: ClassifierError| {
            state.classifier.combined_stage().set(None);
            state.classifier.run().set(RunStatus::Failed {
                file_id,
                method,
                error,
            });
        };
        if let Err(error) = ensure_files(state, files).await {
            if is_latest(state, generation) {
                fail(first.choice.method(), error);
            }
            return;
        }
        for (i, stage) in stages.iter().enumerate() {
            if !is_latest(state, generation) {
                return;
            }
            let method = stage.choice.method();
            state.classifier.combined_stage().set(Some((file_id, i, n)));
            state
                .classifier
                .run()
                .set(RunStatus::LoadingModel { file_id, method });
            // Whole windows: BirdNET+ V3.0 adds the 1.5 s grid that names the
            // bird boxes by itself, and BattyBirdNET has no step.
            let step = method.window_secs();
            // Boxes Just-Bird found on its own are named, not found again.
            let boxes = BirdBoxes::for_channels(state, channels, stage.boxes);
            let res = run_task(state, generation, channels, stage.choice, step, boxes).await;
            if !is_latest(state, generation) {
                return;
            }
            if let Err(stopped) = res {
                let res: Result<(), ClassifierError> = stopped.into();
                match res {
                    Ok(()) => state.classifier.combined_stage().set(None),
                    Err(error) => fail(method, error),
                }
                return;
            }
        }
        state.classifier.combined_stage().set(None);
        let last = stages
            .last()
            .map_or(first.choice.method(), |s| s.choice.method());
        state.classifier.run().set(RunStatus::Done {
            file_id,
            method: last,
        });
    });
}

/// True while the combined scan of `file_id` is running, or Just-Bird on its
/// own ([`super::find_boxes`]). Reactive.
pub fn busy(state: AppState, file_id: u64) -> bool {
    let finding_boxes = state
        .classifier
        .run()
        .with(|r| matches!(r, RunStatus::FindingBoxes { file_id: f, .. } if *f == file_id));
    finding_boxes
        || (state
            .classifier
            .combined_stage()
            .with(|s| s.is_some_and(|(f, _, _)| f == file_id))
            && state.classifier.run().with(|r| r.is_busy()))
}

/// The list row and box label of the detector's bat calls that are inside
/// a modulated carrier (see [`calls_in_modulated`]).
pub const IN_MODULATED: &str = "Bat calls in modulated signals";

/// For each of the call detector's detections on file `file`, true when it is
/// a bat call (single or not) whose peak frequency is inside a modulated
/// carrier's band (`noise_scan::modulated_bands`) while that carrier is on:
/// electronic noise, not a bat. Empty when the detector's results are for
/// another file or other channels, or the detector does not run on it
/// ([`detector_runs`]). Reactive.
pub fn calls_in_modulated(state: AppState, file: u64) -> Vec<bool> {
    if state.detected_on() != Some(file) || !detector_runs(state, file) {
        return Vec::new();
    }
    let rate = state.library.files().with(|fs| {
        fs.iter().find(|f| f.id == file).map(|f| f.audio.sample_rate)
    });
    let channels = measured(state, file);
    let bands = rate.map_or_else(Vec::new, |r| {
        super::noise_scan::modulated_bands(channels, r)
    });
    state
        .call_detection
        .detected()
        .with(|calls| in_modulated(calls, &bands))
}

/// For each of `calls`, true when it is a bat call (single or not) whose
/// peak frequency is inside one of the modulated carriers `bands` (start and
/// end in seconds, lowest and highest frequency in Hz) while it is on.
pub fn in_modulated(
    calls: &[crate::dsp::call_detect::DetectedCall],
    bands: &[(f64, f64, f64, f64)],
) -> Vec<bool> {
    calls
        .iter()
        .map(|c| {
            if crate::canvas::box_class::call_class(c.kind)
                != crate::canvas::box_class::BoxClass::Animal
            {
                return false;
            }
            let peak = c.event.peak_freq_hz as f64;
            bands
                .iter()
                .any(|&(t0, t1, lo, hi)| c.end_s >= t0 && c.start_s <= t1 && peak >= lo && peak <= hi)
        })
        .collect()
}

/// The call detector's detections grouped for drawing as one box per group
/// when their own boxes would crowd (`overlays::draw_calls`), with the gap
/// and frequency step that group bat calls into trains
/// (`oversample_core::dsp::call_detect::runs`):
///
/// - noise detections in runs of one kind;
/// - bat calls by overlapping trains, with the bat calls and single calls
///   inside each group's box;
/// - the other single calls and bat calls in no train, in runs
///   (`CallKind::Single`).
///
/// Reactive.
pub fn box_groups(state: AppState) -> Vec<crate::dsp::call_detect::DetectionRun> {
    use crate::dsp::call_detect::{
        classify::DEFAULT_TRAIN_FREQ_HZ, group_bat_calls, group_runs, group_runs_of,
        trains::DEFAULT_MAX_GAP_S, CallKind,
    };
    state.call_detection.detected().with(|calls| {
        let mut out = group_runs(calls, DEFAULT_MAX_GAP_S, DEFAULT_TRAIN_FREQ_HZ);
        let bats = state
            .call_detection
            .trains()
            .with(|trains| group_bat_calls(calls, trains));
        let mut grouped = vec![false; calls.len()];
        for &i in bats.iter().flat_map(|g| &g.calls) {
            grouped[i] = true;
        }
        let mut loose = group_runs_of(calls, DEFAULT_MAX_GAP_S, DEFAULT_TRAIN_FREQ_HZ, |i, c| {
            !grouped[i] && matches!(c.kind, CallKind::Bat | CallKind::Single)
        });
        for g in &mut loose {
            g.kind = CallKind::Single;
        }
        out.extend(bats);
        out.extend(loose);
        out
    })
}

/// One box the combined scan found, as it is added as an annotation.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundBox {
    pub t0: f64,
    pub t1: f64,
    pub f0: f64,
    pub f1: f64,
    /// "European Robin 0.60", "Bat calls", "Tone".
    pub label: String,
    /// The scientific name, when the box is named after a species.
    pub scientific: Option<String>,
    pub class: crate::canvas::box_class::BoxClass,
}

/// Everything [`found_boxes_of`] reads: the results of each stage of the
/// combined scan on one file and channels, and the settings that pick from
/// them. The Call detection tab fills it from its own results
/// ([`found_boxes`]); Regenerate of a kept set from runs of its own
/// (`crate::kept::regenerate`).
#[derive(Clone, Copy)]
pub struct FoundInputs<'a> {
    /// The bird boxes as drawn ([`super::boxes::drawn`], [`super::boxes::name_boxes`]).
    pub bird_boxes: &'a [super::boxes::DrawnBox],
    /// The call detector's detections and trains; `None` where the detector
    /// does not run ([`detector_runs`]) or has no results for the file.
    pub detector: Option<(
        &'a [crate::dsp::call_detect::DetectedCall],
        &'a [crate::dsp::call_detect::CallTrain],
    )>,
    /// BattyBirdNET's run, which names the trains, with the minimum
    /// confidence for that.
    pub bats: Option<(&'a super::ClassifierRun, f32)>,
    /// The modulated carriers ([`super::noise_scan::modulated_bands`]): bat
    /// calls inside one are noise.
    pub modulated: &'a [(f64, f64, f64, f64)],
    /// The noise scan's boxes and low-gain stretches ([`super::noise_scan::boxes`]).
    pub noise: &'a [crate::canvas::overlays::LabelledBox],
    /// The boxes round the sounds BirdNET+ V3.0 names that are not birds
    /// ([`super::sound_boxes::boxes`]).
    pub sounds: &'a [crate::canvas::overlays::LabelledBox],
}

/// The boxes the combined scan found on file `file`, in time order: the
/// bird boxes (as drawn), the call detector's bat call trains (named after
/// the BattyBirdNET species whose windows cover the train's middle) and bat
/// calls in no train, and the detector's other detections (noise), where the
/// detector runs ([`detector_runs`]). Reactive.
pub fn found_boxes(state: AppState, file: u64) -> Vec<FoundBox> {
    let bird_boxes = super::boxes::drawn(state);
    let runs = state.detected_on() == Some(file) && detector_runs(state, file);
    let modulated = if runs {
        let rate = state.library.files().with(|fs| {
            fs.iter()
                .find(|f| f.id == file)
                .map(|f| f.audio.sample_rate)
        });
        rate.map_or_else(Vec::new, |r| {
            super::noise_scan::modulated_bands(measured(state, file), r)
        })
    } else {
        Vec::new()
    };
    let min = super::min_confidence(state, Method::Bats);
    let bats_key = run_key(state, file, Method::Bats);
    let sounds = super::sound_boxes::boxes(state);
    let noise = super::noise_scan::boxes(state);
    state.classifier.results().with(|results| {
        state.call_detection.detected().with(|calls| {
            state.call_detection.trains().with(|trains| {
                found_boxes_of(FoundInputs {
                    bird_boxes: &bird_boxes,
                    detector: runs.then_some((calls.as_slice(), trains.as_slice())),
                    bats: if runs {
                        results.get(&bats_key).map(|r| (r, min))
                    } else {
                        None
                    },
                    modulated: &modulated,
                    noise: &noise,
                    sounds: &sounds,
                })
            })
        })
    })
}

/// The boxes of [`found_boxes`], from `inputs`, in time order.
pub fn found_boxes_of(inputs: FoundInputs) -> Vec<FoundBox> {
    use crate::canvas::box_class::{call_class, BoxClass};
    use crate::dsp::call_detect::{
        classify::DEFAULT_TRAIN_FREQ_HZ, group_runs, trains::DEFAULT_MAX_GAP_S,
    };
    let mut out = Vec::new();
    for b in inputs.bird_boxes {
        let score = b
            .name
            .as_ref()
            .and_then(|n| b.species.iter().find(|(s, _)| s == n))
            .map(|(_, s)| *s);
        out.push(FoundBox {
            t0: b.t0,
            t1: b.t1,
            f0: b.f0,
            f1: b.f1,
            label: match score {
                Some(s) => format!("{} {s:.2}", b.label()),
                None => b.label().to_string(),
            },
            scientific: None,
            class: BoxClass::Animal,
        });
    }
    if let Some((calls, trains)) = inputs.detector {
        // BattyBirdNET's species stretches, to name the trains.
        let named: Vec<(f64, f64, String, Option<String>)> = inputs
            .bats
            .map(|(run, min)| {
                super::summary::spans(run, min, true)
                    .iter()
                    .filter_map(|s| {
                        let l = run.labels.get(s.class as usize)?;
                        Some((
                            s.start_s,
                            s.end_s,
                            format!("{} {:.2}", super::strips::display_name(l), s.best),
                            (l.scientific != l.common).then(|| l.scientific.clone()),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let digital = in_modulated(calls, inputs.modulated);
        let is_digital = |i: usize| digital.get(i).copied().unwrap_or(false);
        let mut in_train = vec![false; calls.len()];
        for t in trains {
            // A train mostly inside a modulated carrier is left to its
            // calls, added one by one as noise below.
            let digital_calls = t.calls.iter().filter(|&&i| is_digital(i)).count();
            if digital_calls * 2 > t.calls.len() {
                continue;
            }
            for &i in &t.calls {
                if let Some(x) = in_train.get_mut(i) {
                    *x = true;
                }
            }
            let mid = 0.5 * (t.start_s + t.end_s);
            let species = named.iter().find(|n| n.0 <= mid && mid < n.1);
            out.push(FoundBox {
                t0: t.start_s,
                t1: t.end_s,
                f0: t.min_freq_hz as f64,
                f1: t.max_freq_hz as f64,
                label: species.map_or_else(|| "Bat calls".to_string(), |s| s.2.clone()),
                scientific: species.and_then(|s| s.3.clone()),
                class: BoxClass::Animal,
            });
        }
        // The other detections: one box per run.
        for r in group_runs(calls, DEFAULT_MAX_GAP_S, DEFAULT_TRAIN_FREQ_HZ) {
            out.push(FoundBox {
                t0: r.start_s,
                t1: r.end_s,
                f0: r.min_freq_hz as f64,
                f1: r.max_freq_hz as f64,
                label: crate::call_annotations::kind_label(r.kind).to_string(),
                scientific: None,
                class: BoxClass::Noise,
            });
        }
        for (i, c) in calls.iter().enumerate() {
            if in_train[i] || call_class(c.kind) != BoxClass::Animal {
                continue;
            }
            let (label, class) = if is_digital(i) {
                (IN_MODULATED.to_string(), BoxClass::Noise)
            } else {
                (
                    crate::call_annotations::kind_label(c.kind).to_string(),
                    call_class(c.kind),
                )
            };
            out.push(FoundBox {
                t0: c.start_s,
                t1: c.end_s,
                f0: c.event.min_freq_hz as f64,
                f1: c.event.max_freq_hz as f64,
                label,
                scientific: None,
                class,
            });
        }
    }
    for b in inputs.noise.iter().chain(inputs.sounds) {
        out.push(FoundBox {
            t0: b.t0,
            t1: b.t1,
            f0: b.f0,
            f1: b.f1,
            label: b.label.clone(),
            scientific: None,
            class: b.class,
        });
    }
    out.sort_by(|a, b| a.t0.total_cmp(&b.t0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::box_class::BoxClass;
    use crate::canvas::overlays::LabelledBox;
    use crate::dsp::call_detect::{CallEvent, CallKind, CallTrain, DetectedCall};

    fn call(start_s: f64, peak_khz: f32, kind: CallKind) -> DetectedCall {
        let rate = 192_000.0;
        DetectedCall {
            event: CallEvent {
                start_sample: (start_s * rate) as u64,
                end_sample: ((start_s + 0.005) * rate) as u64,
                peak_freq_hz: peak_khz * 1000.0,
                peak_db_above_floor: 30.0,
                audible_db_above_floor: 0.0,
                min_freq_hz: (peak_khz - 5.0) * 1000.0,
                max_freq_hz: (peak_khz + 10.0) * 1000.0,
            },
            start_s,
            end_s: start_s + 0.005,
            kind,
            contour: Vec::new(),
            steady_s: 0.0,
        }
    }

    fn labelled(t0: f64, label: &str, class: BoxClass) -> LabelledBox {
        LabelledBox {
            t0,
            t1: t0 + 0.5,
            f0: 1000.0,
            f1: 5000.0,
            label: label.to_string(),
            class,
        }
    }

    /// Every kind of box the combined scan keeps, from inputs given by hand,
    /// as the tab's `found_boxes` and Regenerate both make them.
    #[test]
    fn found_boxes_of_makes_each_kind_of_box_in_time_order() {
        let calls = vec![
            call(1.00, 45.0, CallKind::Bat),
            call(1.10, 45.0, CallKind::Bat),
            call(1.20, 45.0, CallKind::Bat),
            call(5.00, 55.0, CallKind::Bat),
            call(8.00, 22.0, CallKind::Tone),
        ];
        let trains = vec![CallTrain {
            start_s: 1.0,
            end_s: 1.205,
            min_freq_hz: 40_000.0,
            max_freq_hz: 55_000.0,
            calls: vec![0, 1, 2],
        }];
        let bird = super::super::boxes::DrawnBox {
            t0: 0.5,
            t1: 0.9,
            f0: 2000.0,
            f1: 6000.0,
            confidence: 0.8,
            name: Some("European Robin".to_string()),
            species: vec![("European Robin".to_string(), 0.6)],
            scored: true,
        };
        let noise = vec![labelled(3.0, "Low rumble", BoxClass::Noise)];
        let sounds = vec![labelled(2.0, "House Cricket 0.40", BoxClass::Animal)];
        let modulated = vec![(4.5, 6.0, 50_000.0, 60_000.0)];
        let found = found_boxes_of(FoundInputs {
            bird_boxes: std::slice::from_ref(&bird),
            detector: Some((&calls, &trains)),
            bats: None,
            modulated: &modulated,
            noise: &noise,
            sounds: &sounds,
        });
        let got: Vec<(f64, &str, BoxClass)> =
            found.iter().map(|b| (b.t0, b.label.as_str(), b.class)).collect();
        assert_eq!(
            got,
            vec![
                (0.5, "European Robin 0.60", BoxClass::Animal),
                (1.0, "Bat calls", BoxClass::Animal),
                (2.0, "House Cricket 0.40", BoxClass::Animal),
                (3.0, "Low rumble", BoxClass::Noise),
                (5.0, IN_MODULATED, BoxClass::Noise),
                (8.0, crate::call_annotations::kind_label(CallKind::Tone), BoxClass::Noise),
            ]
        );

        // Without the detector's results, only the other stages' boxes.
        let found = found_boxes_of(FoundInputs {
            bird_boxes: &[],
            detector: None,
            bats: None,
            modulated: &modulated,
            noise: &noise,
            sounds: &[],
        });
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "Low rumble");
    }
}
