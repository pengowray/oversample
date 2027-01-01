//! Keep for each program, from the results it has now for the current file:
//! the annotations it would make, how many, and the record that goes with
//! them.

use super::beside::Beside;
use super::makers::{
    maker_of, BoxPer, BoxSettings, CallKeep, ClassifierKeep, ClassifierSettings, CombinedKeep,
    CombinedSettings, Maker, NoiseScanKept, BIRDS_AND_BATS_ID, LOW_GAIN_ID,
};
use super::record::{to_file_value, ChannelsRead, KeptRecord};
use super::{keep, options, Kept};
use crate::annotations::{now_iso8601, Annotation, AnnotationId, AnnotationKind, Region};
use crate::call_annotations::{build_call_annotations, count_call_annotations, is_from_detector};
use crate::call_scan::Search;
use crate::canvas::box_class::BoxClass;
use crate::channel_choice::MeasuredChannels;
use crate::classifier::combined::{found_boxes, found_boxes_in, scans, FoundBox};
use crate::classifier::parts::{has_windows, leaves_out, sets_of, Length, SetOf};
use crate::classifier::{self, location, summary, ClassifierRun, Method, ModelChoice};
use crate::dsp::call_detect::DETECTOR_ID;
use crate::off::Off;
use crate::part_of::{self, PartOf};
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

/// [`channels_of`] for the call detector, which can read one channel of two.
fn channels_searched(state: AppState, channels: MeasuredChannels) -> Option<(u32, ChannelsRead)> {
    let (rate, count, layout) = file_facts(state, channels.file)?;
    Some((
        rate,
        ChannelsRead::of_shown(channels.view, count, layout.as_ref()),
    ))
}

// ── In-built call detection ──────────────────────────────────────────────

/// The search that made the detector's results for the current file, with the
/// train settings the trains were grouped with. `None` with no finished
/// results.
fn call_run(state: AppState) -> Option<Search> {
    let file = state.current_file_id()?;
    if untrack(|| state.detected_on()) != Some(file) {
        return None;
    }
    let mut search = state.call_detection.scanned().get_untracked()?;
    search.params.trains = state
        .call_detection
        .params()
        .with_untracked(|p| p.trains.clone());
    Some(search)
}

/// How many annotations an overlay row's Keep makes from the detector's
/// results: one for each bat call. Reactive.
pub fn calls_count(state: AppState) -> usize {
    let Some(file) = state.current_file_id_tracked() else {
        return 0;
    };
    if state.detected_on() != Some(file) || state.call_detection.scanning().with(Option::is_some) {
        return 0;
    }
    let CallKeep {
        what,
        bat_calls_only,
    } = CallKeep::default();
    let (calls, trains) = state.call_detection.detected().with(|calls| {
        state
            .call_detection
            .trains()
            .with(|trains| count_call_annotations(calls, trains, what, bat_calls_only))
    });
    calls + trains
}

/// Keep the detector's results in the current file, `kept` of them.
pub fn keep_calls(state: AppState, kept: CallKeep) -> Option<Kept> {
    let search = call_run(state)?;
    // Birds and bats searches parts, and keeps them itself.
    if search.parts != [None] {
        return None;
    }
    let (channels, params) = (search.channels, search.params);
    let (rate, read) = channels_searched(state, channels)?;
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
        (DETECTOR_ID, None),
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

/// What Keep makes from a program's results.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToKeep {
    /// How many annotations.
    pub count: usize,
    /// The `auto` values of its sets.
    pub ids: Vec<String>,
    /// Some results are of no set, because their part of the recording was
    /// not analysed as a whole.
    pub leaves_out: bool,
    /// There are results in the sets, but only noise, and "Include noise" is
    /// off (Birds and bats).
    pub only_noise: bool,
    /// Where the first of the annotations to end does so, and where the last
    /// one starts, in seconds.
    first_end: f64,
    last_start: f64,
    /// The times (seconds) that a set of the whole recording has results for,
    /// when that is not all of it.
    read: Option<Vec<(f64, f64)>>,
    /// How many of the sets are of an analysis that is not complete.
    unfinished: usize,
    /// Neighbouring windows of one species make one annotation (classifiers).
    pub merges: bool,
}

impl ToKeep {
    fn new(ids: Vec<String>, leaves_out: bool, times: impl Iterator<Item = (f64, f64)>) -> Self {
        let mut out = ToKeep {
            ids,
            leaves_out,
            first_end: f64::INFINITY,
            last_start: f64::NEG_INFINITY,
            ..Default::default()
        };
        for (start, end) in times {
            out.count += 1;
            out.first_end = out.first_end.min(end);
            out.last_start = out.last_start.max(start);
        }
        out
    }

    /// Some of the annotations are outside the part from `from` to `to`.
    pub fn beyond(&self, from: f64, to: f64) -> bool {
        self.count > 0 && (self.first_end <= from || self.last_start >= to)
    }

    /// The note before the Keep button when it replaces annotations
    /// ([`super::replaces_note`]). Reactive.
    pub fn replaces_note(&self, state: AppState) -> Option<String> {
        if self.count == 0 {
            return None;
        }
        let existing = super::existing_sets(state, &self.ids, self.read.as_deref());
        super::replaces_note(state, &existing)
    }

    /// The note beside the Keep button when the analysis is not complete:
    /// what Regenerate can do with the set
    /// (`super::regenerate::availability`).
    pub fn unfinished_note(&self) -> Option<&'static str> {
        if self.count == 0 || self.unfinished == 0 {
            return None;
        }
        let combined = (self.ids.first()).is_some_and(|id| maker_of(id) == Maker::BirdsAndBats);
        Some(match (combined, self.ids.len()) {
            (false, _) => "The analysis is not complete. Regenerate may find more.",
            (true, n) if self.unfinished == n => {
                "The analysis is not complete, so annotations kept now can't be regenerated."
            }
            (true, _) => {
                "The analysis of some parts is not complete, so annotations kept from them now can't be regenerated."
            }
        })
    }

    /// All notes on it, for a button without room for them.
    fn notes(&self, state: AppState) -> Option<String> {
        let unfinished = self.unfinished_note().map(str::to_string);
        let notes: Vec<_> = self
            .replaces_note(state)
            .into_iter()
            .chain(unfinished)
            .collect();
        (!notes.is_empty()).then(|| notes.join(" "))
    }
}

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
        unfinished: false,
    }
}

/// What Keep has of a classifier's results.
struct ToSet<'r> {
    run: &'r ClassifierRun,
    /// The sets it makes.
    sets: Vec<SetOf<'r>>,
    /// The kept sets that stay beside them.
    beside: Beside,
    length: Length,
    keep: ClassifierKeep,
}

/// `method`'s results on file `file`, as the sets Keep makes of them, with
/// its options. Reactive.
fn with_classifier_sets<T>(
    state: AppState,
    file: u64,
    method: Method,
    f: impl FnOnce(ToSet) -> T,
) -> Option<T> {
    let min_confidence = classifier::min_confidence(state, method);
    let merge = options::merge(method).get();
    let mark_unlikely_here = location::applies_to(method) && location::marks(state, file);
    let length = Length::of(state, file)?;
    let key = classifier::run_key(state, file, method);
    let (_, read) = channels_of(state, key.0)?;
    state.classifier.results().with(|m| {
        let run = m.get(&key)?;
        let sets = sets_of(run, length);
        let ids: Vec<String> = sets.iter().map(SetOf::id).collect();
        Some(f(ToSet {
            run,
            beside: Beside::sets(state, file, &ids, (&read, length.rate)),
            sets,
            length,
            keep: ClassifierKeep {
                min_confidence,
                merge_neighbours: options::merges(merge, run),
                mark_unlikely_here,
            },
        }))
    })
}

/// The times that `run` has results for, when that is not the whole recording
/// ([`ToKeep::read`]).
fn times_read(run: &ClassifierRun) -> Option<Vec<(f64, f64)>> {
    (!run.whole_file).then(|| run.cells())
}

/// The stretches that Keep makes annotations of from `run`, the results that
/// one set is of, without those that `beside` has.
fn classifier_spans(
    run: &ClassifierRun,
    beside: &Beside,
    keep: &ClassifierKeep,
) -> Vec<summary::Span> {
    summary::spans_where(run, keep.min_confidence, keep.merge_neighbours, |w| {
        let label = (w.top.first()).map_or("", |top| run.name_of(top.class));
        !beside.has_window(run.method, (w.start_s, w.end_s), label)
    })
}

/// The annotations Keep makes from `run`, the results on file `file` that
/// its set `id` is of, next to the sets `beside`, with Keep options `keep`.
/// Reactive.
pub(super) fn classifier_annotations(
    state: AppState,
    file: u64,
    (id, run, beside): (&str, &ClassifierRun, &Beside),
    keep: &ClassifierKeep,
    now: &str,
    new_id: impl FnMut() -> AnnotationId,
) -> Vec<Annotation> {
    let spans = classifier_spans(run, beside, keep);
    summary::build_annotations(run, id, &spans, now, new_id, |l| {
        keep.mark_unlikely_here && location::unlikely_at(state, file, run.method, l)
    })
}

/// What Keep makes from `method`'s results on the current file. Reactive.
pub fn classifier_to_keep(state: AppState, method: Method) -> ToKeep {
    let Some(file) = state.current_file_id_tracked() else {
        return ToKeep::default();
    };
    with_classifier_sets(state, file, method, |to| {
        let spans: Vec<summary::Span> = (to.sets.iter())
            .flat_map(|s| classifier_spans(&s.run, &to.beside, &to.keep))
            .collect();
        ToKeep {
            read: times_read(to.run),
            unfinished: to.sets.iter().filter(|s| s.unfinished).count(),
            merges: to.keep.merge_neighbours,
            ..ToKeep::new(
                to.sets.iter().map(SetOf::id).collect(),
                leaves_out(to.run, &to.sets, to.length, to.keep.min_confidence),
                spans.iter().map(|s| (s.start_s, s.end_s)),
            )
        }
    })
    .unwrap_or_default()
}

/// Keep `method`'s results in the current file.
pub fn keep_classifier(state: AppState, method: Method) -> Option<Kept> {
    let file = state.current_file_id()?;
    let now = now_iso8601();
    let (channels, _) = untrack(|| classifier::run_key(state, file, method));
    let (rate, read) = channels_of(state, channels)?;
    let made = untrack(|| {
        with_classifier_sets(state, file, method, |to| {
            (to.sets.iter())
                .map(|set| {
                    let id = set.id();
                    let settings = ClassifierSettings {
                        step_s: set.step_secs,
                        unfinished: set.unfinished,
                        ..classifier_settings(&set.run)
                    };
                    let record = KeptRecord::new(
                        (&summary::auto_tag_value(&set.run), set.part),
                        &now,
                        rate,
                        &read,
                        to_file_value(&to.keep),
                        to_file_value(&settings),
                    );
                    let annotations = classifier_annotations(
                        state,
                        file,
                        (&id, &set.run, &to.beside),
                        &to.keep,
                        &now,
                        AnnotationId::new,
                    );
                    (annotations, record)
                })
                .collect::<Vec<_>>()
        })
    })?;
    keep_sets(state, file, made)
}

/// Keep `sets` in place of those of the same program that share some of
/// their sound ([`super::replaced_by`]).
fn keep_sets(state: AppState, file: u64, sets: Vec<(Vec<Annotation>, KeptRecord)>) -> Option<Kept> {
    let (annotations, records): (Vec<_>, Vec<_>) = sets.into_iter().unzip();
    let ids: Vec<String> = records.iter().map(|r| r.id.clone()).collect();
    keep(
        state,
        file,
        annotations.concat(),
        super::replaced_by(&ids),
        records,
    )
}

// ── Birds and bats ───────────────────────────────────────────────────────

/// The parts of file `file` that Birds and bats makes a set of each: those
/// analysed, or the whole recording. Reactive.
fn combined_sets(state: AppState, file: u64) -> Vec<PartOf> {
    match scans(state, file).sets() {
        [] => vec![None],
        sets => sets.to_vec(),
    }
}

/// `b` is kept with "Include noise" as it is now. Reactive.
fn keeps_box(b: &FoundBox) -> bool {
    options::combined_noise().get() || b.class == BoxClass::Animal
}

/// The kept sets that stay beside those that Keep makes of `sets` on file
/// `file`, and the `auto` values of these. Reactive.
fn beside_combined(state: AppState, file: u64, sets: &[PartOf]) -> (Beside, Vec<String>) {
    let ids: Vec<String> = (sets.iter())
        .map(|s| part_of::set_id(BIRDS_AND_BATS_ID, *s))
        .collect();
    let channels = crate::channel_choice::measured(state, file);
    let beside = channels_of(state, channels)
        .map(|(rate, read)| Beside::sets(state, file, &ids, (&read, rate)))
        .unwrap_or_default();
    (beside, ids)
}

/// What Keep makes from Birds and bats' results on the current file.
/// Reactive.
pub fn combined_to_keep(state: AppState) -> ToKeep {
    let file = state.current_file_id_tracked();
    let Some((file, length)) = file.and_then(|f| Some((f, Length::of(state, f)?))) else {
        return ToKeep::default();
    };
    let sets = combined_sets(state, file);
    let found: Vec<FoundBox> = sets
        .iter()
        .flat_map(|set| found_boxes_in(state, file, *set))
        .collect();
    let in_sets = |b: &FoundBox| {
        let mut parts = sets
            .iter()
            .map(|s| s.map(|s| part_of::secs(s, length.rate)));
        parts.any(|p| p.is_none_or(|(from, to)| b.t0 < to && b.t1 > from))
    };
    let leaves_out = !sets.contains(&None)
        && found_boxes(state, file)
            .iter()
            .any(|b| keeps_box(b) && !in_sets(b));
    let (beside, ids) = beside_combined(state, file, &sets);
    let kept = found.iter().filter(|b| keeps_box(b) && !beside.has_box(b));
    let mut out = ToKeep::new(ids, leaves_out, kept.map(|b| (b.t0, b.t1)));
    out.only_noise = !found.is_empty() && !found.iter().any(keeps_box);
    let settings = |set: &&PartOf| combined_settings(state, file, **set);
    out.unfinished = sets.iter().filter(|set| settings(set).unfinished).count();
    // An Analyse of the whole recording that was stopped, or runs.
    if sets.contains(&None) && classifier::combined::asked(state, file) {
        let key = classifier::run_key(state, file, Method::BirdNetV3);
        out.read = (state.classifier.results())
            .with(|m| m.get(&key).map_or_else(|| Some(Vec::new()), times_read));
    }
    out
}

/// Birds and bats has only BirdNET+ V3.0's birds to keep: those that the live mic
/// heard while the current file was recorded. They are of windows until an
/// Analyse names the bird boxes. Reactive.
pub fn birds_before_analyse(state: AppState) -> bool {
    let Some(file) = state.current_file_id_tracked() else {
        return false;
    };
    let named = |b: &FoundBox| b.label != classifier::boxes::NOT_NAMED;
    !classifier::combined::asked(state, file)
        && !classifier::boxes::scored_for(state, file)
        && !(found_boxes(state, file).iter()).any(|b| b.class == BoxClass::Animal && named(b))
        && classifier_to_keep(state, Method::BirdNetV3).count > 0
}

/// Annotations of `boxes`, the set with the `auto` value `id`.
pub(super) fn combined_annotations(id: &str, boxes: &[FoundBox], now: &str) -> Vec<Annotation> {
    let tag = Tag::with_value(AUTO, id).to_stored();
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

/// BirdNET+ V3.0's results under `key` have all windows that name the bird
/// boxes of the whole recording, as far as its length is known.
fn names_done(state: AppState, key: classifier::RunKey) -> bool {
    let Some(length) = Length::of(state, key.0.file) else {
        return false;
    };
    let guessed = state.library.files().with(|files| {
        (files.iter().find(|f| f.id == key.0.file))
            .is_some_and(|f| f.audio.source.length_is_estimated())
    });
    guessed
        || state.classifier.results().with(|m| {
            m.get(&key)
                .is_some_and(|r| has_windows(r, length, None, r.step_secs, true))
        })
}

/// What each stage of Birds and bats used on `set`, one of [`combined_sets`]
/// of the current file.
fn combined_settings(state: AppState, file: u64, set: PartOf) -> CombinedSettings {
    let mut out = CombinedSettings::default();
    let asked = scans(state, file);
    let mut parts = asked.parts_of(set).peekable();
    // Analysed a part at a time, also when the parts are all of it.
    let by_parts = parts.peek().is_some_and(Option::is_some);
    let parts: Vec<PartOf> = parts.collect();
    // Results still coming in when the set was kept: Regenerate runs each
    // stage to its end, so it would not give the same set.
    let mut unfinished = state.call_detection.scanning().with(Option::is_some);
    if classifier::combined::detector_runs(state, file) {
        let search = call_run(state);
        let searched = |p: &PartOf| {
            let done = search.as_ref().map_or(&[][..], |s| &s.parts[..]);
            done.contains(p) || done.contains(&None)
        };
        unfinished |= by_parts && !parts.iter().all(searched);
        out.calls = search.map(|s| s.params);
        out.detector = out.calls.as_ref().map(|_| DETECTOR_ID.to_string());
    }
    let channels = crate::channel_choice::measured(state, file);
    let finished = match by_parts {
        true => (parts.iter()).all(|p| classifier::noise_scan::scanned(state, channels, *p)),
        false => classifier::noise_scan::events(state, channels).is_some(),
    };
    unfinished |= by_parts && !finished;
    out.noise_scan = Some(NoiseScanKept {
        finished,
        low_gain: set.is_none() && classifier::noise_scan::low_gain(state, channels).is_some(),
    });
    if by_parts {
        // Not `complete`, which is of a whole Analyse, and can be of a shorter
        // step that BirdNET+ V3.0 was run with on its own.
        unfinished |= !classifier::combined::models_done(state, file, set);
    }
    for stage in classifier::combined::stages(state, file) {
        let method = stage.choice.method();
        let key = classifier::run_key(state, file, method);
        let (run, complete) = state.classifier.results().with(|m| {
            let r = m.get(&key);
            (r.map(classifier_settings), r.is_some_and(|r| r.complete))
        });
        let run = run.map(|s| match by_parts {
            true => ClassifierSettings {
                step_s: method.window_secs(),
                ..s
            },
            false => s,
        });
        unfinished |= run.is_some() && !complete && !by_parts;
        // BirdNET+ V3.0 alone, without "Find bird boxes", has scored only some
        // of the windows that name the boxes. Regenerate scores them all.
        unfinished |= run.is_some() && stage.boxes && !by_parts && !names_done(state, key);
        match stage.choice {
            ModelChoice::BirdNetV3 => {
                if run.is_some() {
                    unfinished |= !classifier::sound_boxes::all_measured(state, file, set);
                }
                out.birdnet_v3 = run.map(|mut s| {
                    s.min_confidence = Some(classifier::min_confidence(state, Method::BirdNetV3));
                    s
                });
                if stage.boxes && classifier::boxes::found_for(state, file) {
                    unfinished |=
                        !by_parts && !classifier::boxes::complete_for(state, channels, None);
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
    let now = now_iso8601();
    let channels = untrack(|| crate::channel_choice::measured(state, file));
    let (rate, read) = channels_of(state, channels)?;
    let kept = CombinedKeep {
        include_noise: options::combined_noise().get_untracked(),
    };
    let made = untrack(|| {
        let sets = combined_sets(state, file);
        let (beside, _) = beside_combined(state, file, &sets);
        sets.into_iter()
            .map(|set| {
                let mut boxes = found_boxes_in(state, file, set);
                boxes.retain(|b| keeps_box(b) && !beside.has_box(b));
                let record = KeptRecord::new(
                    (BIRDS_AND_BATS_ID, set),
                    &now,
                    rate,
                    &read,
                    to_file_value(&kept),
                    to_file_value(&combined_settings(state, file, set)),
                );
                (combined_annotations(&record.id, &boxes, &now), record)
            })
            .collect()
    });
    keep_sets(state, file, made)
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
        (LOW_GAIN_ID, None),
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
    let each = untrack(|| crate::low_gain_scan::result(state, file))?;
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
        DetectionMethod::Combined if birds_before_analyse(state) => {
            DetectionsMaker::Classifier(Method::BirdNetV3)
        }
        DetectionMethod::Combined => DetectionsMaker::Combined,
        DetectionMethod::BirdNet => DetectionsMaker::Classifier(Method::BirdNet),
        DetectionMethod::Bats => DetectionsMaker::Classifier(Method::Bats),
        DetectionMethod::Perch => DetectionsMaker::Classifier(Method::Perch),
        DetectionMethod::BirdNetV3 => DetectionsMaker::Classifier(Method::BirdNetV3),
    })
}

/// How many annotations Keep makes for `maker`, and the notes on them: those it
/// replaces, and that the analysis is not complete. Reactive.
pub fn count_and_note(state: AppState, maker: DetectionsMaker) -> (usize, Option<String>) {
    let to_keep = match maker {
        DetectionsMaker::Calls => {
            let existing = super::existing(state, is_from_detector);
            return (calls_count(state), super::replaces_note(state, &existing));
        }
        DetectionsMaker::Classifier(m) => classifier_to_keep(state, m),
        DetectionsMaker::Combined => combined_to_keep(state),
    };
    (to_keep.count, to_keep.notes(state))
}

/// Why Keep has nothing to keep from `maker`'s results. Reactive.
pub fn nothing_to_keep(state: AppState, maker: DetectionsMaker) -> Off {
    if maker == DetectionsMaker::Combined && combined_to_keep(state).only_noise {
        Off::NoiseLeftOut
    } else {
        Off::NothingToKeep
    }
}

/// Keep `maker`'s results in the current file.
pub fn keep_maker(state: AppState, maker: DetectionsMaker) -> Option<Kept> {
    match maker {
        DetectionsMaker::Calls => keep_calls(state, CallKeep::default()),
        DetectionsMaker::Classifier(m) => keep_classifier(state, m),
        DetectionsMaker::Combined => keep_combined(state),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As Regenerate has it: a set of Birds and bats from an analysis that was
    /// not complete can't be made again, one of a classifier can.
    #[test]
    fn the_note_beside_keep_says_what_regenerate_can_do() {
        let note = |ids: &[&str], unfinished: usize, count: usize| {
            let to_keep = ToKeep {
                count,
                ids: ids.iter().map(|id| id.to_string()).collect(),
                unfinished,
                ..Default::default()
            };
            to_keep.unfinished_note()
        };
        // It is read before there is a set, so it is about the annotations.
        let one = note(&["birds-and-bats"], 1, 3).unwrap();
        assert!(one.contains("annotations kept now can't be regenerated"));
        let parts = ["birds-and-bats@0-10", "birds-and-bats@50-60"];
        assert!(note(&parts, 1, 3).unwrap().contains("some parts"));
        assert_eq!(note(&parts, 2, 3).unwrap(), one);
        let single = note(&["birdnet-v3@0-10"], 1, 3).unwrap();
        assert!(single.ends_with("Regenerate may find more."));
        assert_eq!(note(&["birdnet-v3"], 0, 3), None);
        // Nothing to keep.
        assert_eq!(note(&["birdnet-v3"], 1, 0), None);
    }
}
