//! Keep for each program, from the results it has now for the current file:
//! the annotations it would make, how many, and the record that goes with
//! them.

use super::makers::{
    BoxPer, BoxSettings, CallKeep, ClassifierKeep, ClassifierSettings, CombinedKeep, CombinedSettings, NoiseScanKept,
    BIRDS_AND_BATS_ID, LOW_GAIN_ID,
};
use super::record::{to_file_value, ChannelsRead, KeptRecord};
use super::{keep, options, Kept};
use crate::annotations::{now_iso8601, Annotation, AnnotationId, AnnotationKind, Region};
use crate::call_annotations::{build_call_annotations, count_call_annotations, is_from_detector};
use crate::canvas::box_class::BoxClass;
use crate::channel_choice::MeasuredChannels;
use crate::classifier::combined::{found_boxes, FoundBox};
use crate::classifier::{self, location, summary, ClassifierRun, Method, ModelChoice};
use crate::dsp::call_detect::{CallScanParams, DETECTOR_ID};
use crate::off::Off;
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields, DetectionMethod};
use leptos::prelude::*;
use oversample_core::annotation_tags::{Tag, AUTO};

/// The rate, channel count and layout of file `file`.
fn file_facts(
    state: AppState,
    file: u64,
) -> Option<(
    u32,
    u32,
    Option<oversample_core::audio::channel_layout::ChannelLayout>,
)> {
    state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file).map(|f| {
            (
                f.audio.sample_rate,
                f.audio.channels,
                f.audio.source.channel_layout(),
            )
        })
    })
}

fn channels_of(state: AppState, channels: MeasuredChannels) -> Option<(u32, ChannelsRead)> {
    let (rate, count, layout) = file_facts(state, channels.file)?;
    Some((
        rate,
        ChannelsRead::of_view(channels.view, count, layout.as_ref()),
    ))
}

/// True for an annotation tagged `auto=<id>`.
pub fn tagged(id: &str) -> impl Fn(&Annotation) -> bool + '_ {
    move |a| summary::has_auto_tag(a, id)
}

// ── In-built call detection ──────────────────────────────────────────────

/// The settings that made the detector's results for the current file, as
/// they are recorded: the search's settings and the train settings the
/// trains were grouped with. `None` with no finished results.
fn call_run(state: AppState) -> Option<(MeasuredChannels, CallScanParams)> {
    let file = state.current_file_id()?;
    if untrack(|| state.detected_on()) != Some(file) {
        return None;
    }
    let (channels, mut params) = state.call_detection.scanned().get_untracked()?;
    params.trains = state
        .call_detection
        .params()
        .with_untracked(|p| p.trains.clone());
    Some((channels, params))
}

/// How many annotations Keep makes from the detector's results with the
/// Keep options now. Reactive.
pub fn calls_count(state: AppState) -> usize {
    let Some(file) = state.current_file_id_tracked() else {
        return 0;
    };
    if state.detected_on() != Some(file) || state.call_detection.scanning().with(Option::is_some) {
        return 0;
    }
    let what = options::call_what().get();
    let bats = options::call_bat_only().get();
    let (calls, trains) = state.call_detection.detected().with(|calls| {
        state
            .call_detection
            .trains()
            .with(|trains| count_call_annotations(calls, trains, what, bats))
    });
    calls + trains
}

/// Keep the detector's results in the current file.
pub fn keep_calls(state: AppState) -> Option<Kept> {
    let (channels, params) = call_run(state)?;
    let (rate, read) = channels_of(state, channels)?;
    let kept = CallKeep {
        what: options::call_what().get_untracked(),
        bat_calls_only: options::call_bat_only().get_untracked(),
    };
    let now = now_iso8601();
    let built = state.call_detection.detected().with_untracked(|calls| {
        state.call_detection.trains().with_untracked(|trains| {
            build_call_annotations(
                calls,
                trains,
                kept.what,
                kept.bat_calls_only,
                &now,
                AnnotationId::new,
            )
        })
    });
    let record = KeptRecord::new(
        DETECTOR_ID,
        &now,
        rate,
        &read,
        to_file_value(&kept),
        to_file_value(&params),
    );
    keep(
        state,
        channels.file,
        built.annotations,
        is_from_detector,
        Some(record),
    )
}

// ── Classifiers ──────────────────────────────────────────────────────────

/// What `run` used, as its record writes it.
pub(super) fn classifier_settings(run: &ClassifierRun) -> ClassifierSettings {
    let mut model_urls = vec![run.backbone.url.to_string()];
    if let Some(head) = run.head {
        model_urls.push(head.url.to_string());
    }
    ClassifierSettings {
        method: Some(run.method),
        model_urls,
        step_s: run.step_secs,
        region: run.region.map(|r| r.stem().to_string()),
        min_confidence: None,
    }
}

/// The annotations Keep makes from `method`'s results on the current file,
/// and their `auto` tag value. Reactive.
fn classifier_built(
    state: AppState,
    file: u64,
    method: Method,
    now: &str,
    new_id: impl FnMut() -> AnnotationId,
) -> Option<(
    Vec<Annotation>,
    String,
    MeasuredChannels,
    ClassifierKeep,
    ClassifierSettings,
)> {
    let key = classifier::run_key(state, file, method);
    let keep_opts = ClassifierKeep {
        min_confidence: classifier::min_confidence(state, method),
        merge_neighbours: options::merge(method).get(),
        mark_unlikely_here: location::applies_to(method)
            && state.call_detection.mark_unexpected().get(),
    };
    state.classifier.results().with(|m| {
        let run = m.get(&key)?;
        let annotations = classifier_annotations(state, file, run, &keep_opts, now, new_id);
        Some((
            annotations,
            summary::auto_tag_value(run),
            key.0,
            keep_opts,
            classifier_settings(run),
        ))
    })
}

/// The annotations Keep makes from `run`, a run on file `file`, with Keep
/// options `keep`. Reactive.
pub(super) fn classifier_annotations(
    state: AppState,
    file: u64,
    run: &ClassifierRun,
    keep: &ClassifierKeep,
    now: &str,
    new_id: impl FnMut() -> AnnotationId,
) -> Vec<Annotation> {
    let spans = summary::spans(run, keep.min_confidence, keep.merge_neighbours);
    summary::build_annotations(run, &spans, now, new_id, |l| {
        keep.mark_unlikely_here && location::unlikely_at(state, file, run.method, l)
    })
}

/// How many annotations Keep makes from `method`'s results, and their tag
/// value. Reactive.
pub fn classifier_count(state: AppState, method: Method) -> (usize, String) {
    let Some(file) = state.current_file_id_tracked() else {
        return (0, String::new());
    };
    let min = classifier::min_confidence(state, method);
    let merge = options::merge(method).get();
    state.classifier.results().with(|r| {
        r.get(&classifier::run_key(state, file, method))
            .map(|run| {
                (
                    summary::spans(run, min, merge).len(),
                    summary::auto_tag_value(run),
                )
            })
            .unwrap_or_default()
    })
}

/// Keep `method`'s results in the current file.
pub fn keep_classifier(state: AppState, method: Method) -> Option<Kept> {
    let file = state.current_file_id()?;
    let now = now_iso8601();
    let (annotations, tag, channels, kept, settings) =
        untrack(|| classifier_built(state, file, method, &now, AnnotationId::new))?;
    let (rate, read) = channels_of(state, channels)?;
    let record = KeptRecord::new(
        &tag,
        &now,
        rate,
        &read,
        to_file_value(&kept),
        to_file_value(&settings),
    );
    keep(state, file, annotations, tagged(&tag), Some(record))
}

// ── Birds and bats ───────────────────────────────────────────────────────

/// The boxes Birds and bats keeps with "Include noise" as it is now.
/// Reactive.
fn combined_boxes(state: AppState, file: u64) -> Vec<FoundBox> {
    let noise = options::combined_noise().get();
    found_boxes(state, file)
        .into_iter()
        .filter(|b| noise || b.class == BoxClass::Animal)
        .collect()
}

/// How many annotations Keep makes from Birds and bats' results. Reactive.
pub fn combined_count(state: AppState) -> usize {
    state
        .current_file_id_tracked()
        .map_or(0, |f| combined_boxes(state, f).len())
}

pub(super) fn combined_annotations(boxes: &[FoundBox], now: &str) -> Vec<Annotation> {
    let tag = Tag::with_value(AUTO, BIRDS_AND_BATS_ID).to_stored();
    boxes
        .iter()
        .enumerate()
        .map(|(order, b)| Annotation {
            id: AnnotationId::new(),
            kind: AnnotationKind::Region(Region {
                time_start: b.t0,
                time_end: b.t1,
                freq_low: Some(b.f0),
                freq_high: Some(b.f1),
                label: Some(b.label.clone()),
                color: None,
                locked: None,
            }),
            created_at: now.to_string(),
            modified_at: now.to_string(),
            notes: b.scientific.clone(),
            parent_id: None,
            sort_order: Some(order as f64),
            tags: vec![tag.clone()],
            label_default: None,
            play: None,
            unknown: Default::default(),
        })
        .collect()
}

/// What each stage of Birds and bats used on the current file.
fn combined_settings(state: AppState, file: u64) -> CombinedSettings {
    let mut out = CombinedSettings::default();
    if classifier::combined::detector_runs(state, file) {
        out.calls = call_run(state).map(|(_, p)| p);
        out.detector = out.calls.as_ref().map(|_| DETECTOR_ID.to_string());
    }
    // As `noise_scan::boxes` reads them: the low-gain stretches only after
    // the noise scan of the channels read.
    let channels = crate::channel_choice::measured(state, file);
    let rate = file_facts(state, file).map_or(0, |(r, _, _)| r);
    let finished = classifier::noise_scan::events(channels, rate).is_some();
    out.noise_scan = Some(NoiseScanKept {
        finished,
        low_gain: finished && crate::low_gain_scan::result(file, rate).is_some(),
    });
    // Results still coming in when the set was kept: Regenerate runs each
    // stage to its end, so it would not give the same set.
    let mut unfinished = state.call_detection.scanning().with(Option::is_some);
    for stage in classifier::combined::stages(state, file) {
        let method = stage.choice.method();
        let key = classifier::run_key(state, file, method);
        let (run, complete) = state.classifier.results().with(|m| {
            let r = m.get(&key);
            (r.map(classifier_settings), r.is_some_and(|r| r.complete))
        });
        unfinished |= run.is_some() && !complete;
        match stage.choice {
            ModelChoice::BirdNetV3 => {
                if run.is_some() {
                    unfinished |= !classifier::sound_boxes::all_measured(state, file);
                }
                out.birdnet_v3 = run.map(|mut s| {
                    s.min_confidence =
                        Some(classifier::min_confidence(state, Method::BirdNetV3));
                    s
                });
                if stage.boxes && classifier::boxes::found_for(state, file) {
                    unfinished |= !classifier::boxes::complete_for(state, channels);
                    let cd = state.call_detection;
                    out.bird_boxes = Some(BoxSettings {
                        model_urls: vec![classifier::catalog::JUST_BIRD.url.to_string()],
                        min_confidence: Some(cd.box_min_confidence().get()),
                        one_box_per: Some(if cd.box_calls().get() {
                            BoxPer::Call
                        } else {
                            BoxPer::Phrase
                        }),
                    });
                }
            }
            ModelChoice::Bats(_) => {
                out.battybirdnet = run.map(|mut s| {
                    s.min_confidence = Some(classifier::min_confidence(state, Method::Bats));
                    s
                });
            }
            _ => {}
        }
    }
    out.unfinished = unfinished;
    out
}

/// Keep Birds and bats' results in the current file.
pub fn keep_combined(state: AppState) -> Option<Kept> {
    let file = state.current_file_id()?;
    let boxes = untrack(|| combined_boxes(state, file));
    let now = now_iso8601();
    let annotations = combined_annotations(&boxes, &now);
    let settings = untrack(|| combined_settings(state, file));
    let channels = untrack(|| crate::channel_choice::measured(state, file));
    let (rate, read) = channels_of(state, channels)?;
    let kept = CombinedKeep {
        include_noise: options::combined_noise().get_untracked(),
    };
    let record = KeptRecord::new(
        BIRDS_AND_BATS_ID,
        &now,
        rate,
        &read,
        to_file_value(&kept),
        to_file_value(&settings),
    );
    keep(
        state,
        file,
        annotations,
        tagged(BIRDS_AND_BATS_ID),
        Some(record),
    )
}

// ── Low-gain ADC ─────────────────────────────────────────────────────────

/// The current file's low-gain stretches. Reactive.
pub fn low_gain_count(state: AppState) -> usize {
    crate::classifier::noise_scan::low_gain_boxes(state).len()
}

/// Annotations for the low-gain stretches of a finished scan: one per
/// stretch, over all frequencies, named as their boxes are.
pub fn low_gain_annotations(
    each: &[crate::low_gain_scan::LowGainChannel],
    rate: u32,
    now: &str,
) -> Vec<Annotation> {
    let tag = Tag::with_value(AUTO, LOW_GAIN_ID).to_stored();
    crate::classifier::noise_scan::low_gain_boxes_of(each, rate)
        .into_iter()
        .enumerate()
        .map(|(order, b)| Annotation {
            id: AnnotationId::new(),
            kind: AnnotationKind::Region(Region {
                time_start: b.t0,
                time_end: b.t1,
                freq_low: None,
                freq_high: None,
                label: Some(b.label),
                color: None,
                locked: None,
            }),
            created_at: now.to_string(),
            modified_at: now.to_string(),
            notes: None,
            parent_id: None,
            sort_order: Some(order as f64),
            tags: vec![tag.clone()],
            label_default: None,
            play: None,
            unknown: Default::default(),
        })
        .collect()
}

/// Keep low-gain stretches `each` of file `file` (the current file), found
/// at sample rate `rate`.
pub fn keep_low_gain_of(
    state: AppState,
    file: u64,
    each: &[crate::low_gain_scan::LowGainChannel],
    rate: u32,
) -> Option<Kept> {
    let now = now_iso8601();
    let annotations = low_gain_annotations(each, rate, &now);
    let record = KeptRecord::new(
        LOW_GAIN_ID,
        &now,
        rate,
        &ChannelsRead::each(each.len() as u32),
        yaml_serde::Value::Null,
        yaml_serde::Value::Null,
    );
    keep(state, file, annotations, tagged(LOW_GAIN_ID), Some(record))
}

/// Keep the current file's low-gain stretches.
pub fn keep_low_gain(state: AppState) -> Option<Kept> {
    let file = state.current_file_id()?;
    let (rate, _, _) = file_facts(state, file)?;
    let each = untrack(|| crate::low_gain_scan::result(file, rate))?;
    keep_low_gain_of(state, file, &each, rate)
}

// ── The Detections overlay row ───────────────────────────────────────────

/// What the Call detection results row keeps: the method chosen in the Call
/// detection tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectionsMaker {
    Calls,
    Classifier(Method),
    Combined,
}

/// The maker of the Call detection results row's marks: `None` while the
/// method is "None". Reactive.
pub fn detections_maker(state: AppState) -> Option<DetectionsMaker> {
    Some(match state.call_detection.method().get() {
        DetectionMethod::Off => return None,
        DetectionMethod::Inbuilt => DetectionsMaker::Calls,
        DetectionMethod::Combined => DetectionsMaker::Combined,
        DetectionMethod::BirdNet => DetectionsMaker::Classifier(Method::BirdNet),
        DetectionMethod::Bats => DetectionsMaker::Classifier(Method::Bats),
        DetectionMethod::Perch => DetectionsMaker::Classifier(Method::Perch),
        DetectionMethod::BirdNetV3 => DetectionsMaker::Classifier(Method::BirdNetV3),
    })
}

/// How many annotations Keep makes for `maker`, and which annotations it
/// replaces. Reactive.
pub fn count_and_tag(state: AppState, maker: DetectionsMaker) -> (usize, String) {
    match maker {
        DetectionsMaker::Calls => (calls_count(state), DETECTOR_ID.to_string()),
        DetectionsMaker::Classifier(m) => classifier_count(state, m),
        DetectionsMaker::Combined => (combined_count(state), BIRDS_AND_BATS_ID.to_string()),
    }
}

/// Why Keep has nothing to keep from `maker`'s results. Reactive.
pub fn nothing_to_keep(state: AppState, maker: DetectionsMaker) -> Off {
    let only_noise = maker == DetectionsMaker::Combined
        && state
            .current_file_id_tracked()
            .is_some_and(|f| !found_boxes(state, f).is_empty());
    if only_noise {
        Off::NoiseLeftOut
    } else {
        Off::NothingToKeep
    }
}

/// Keep `maker`'s results in the current file.
pub fn keep_maker(state: AppState, maker: DetectionsMaker) -> Option<Kept> {
    match maker {
        DetectionsMaker::Calls => keep_calls(state),
        DetectionsMaker::Classifier(m) => keep_classifier(state, m),
        DetectionsMaker::Combined => keep_combined(state),
    }
}

/// True for the annotations Keep of `maker` replaces.
pub fn replaced_by(maker: DetectionsMaker, tag: &str) -> impl Fn(&Annotation) -> bool + '_ {
    move |a| match maker {
        DetectionsMaker::Calls => is_from_detector(a),
        _ => summary::has_auto_tag(a, tag),
    }
}
