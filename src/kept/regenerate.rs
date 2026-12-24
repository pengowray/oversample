//! Regenerate: run a kept set's program again with the settings and
//! channels in its record, and keep the result in place of the set. Built
//! for the in-built call detector, the low-gain ADC scan, the four
//! classifiers and Birds and bats. The Call detection tab's own settings
//! and results stay as they are.
//!
//! A classifier runs apart from the tab's runs ([`crate::classifier::apart`]):
//! a worker of its own, its results returned instead of stored. It never
//! downloads a model.
//!
//! Birds and bats runs each stage its record has in turn (the detector, the
//! noise scan, the low-gain ADC scan, BirdNET+ V3.0 with its bird boxes, the
//! sound boxes, BattyBirdNET), apart from the tab's results, and makes the
//! boxes from them as the tab does (`classifier::combined::found_boxes_of`).
//! The low-gain ADC scan's results are the app's shared ones: they cover
//! every channel and have no settings.

use super::current::keep_low_gain_of;
use super::current::{classifier_annotations, classifier_settings, tagged};
use super::measured::Again;
use super::makers::{self, call_parts, classifier_parts, maker_of, CombinedProblem, Maker};
use super::record::{to_file_value, KeptRecord};
use super::{keep, Kept};
use crate::annotations::{now_iso8601, AnnotationId};
use crate::call_annotations::{build_call_annotations, is_from_detector};
use crate::dsp::call_detect::{group_trains, DETECTOR_ID};
use crate::channel_choice::MeasuredChannels;
use crate::classifier::apart::{self, Stopped};
use crate::classifier::method_info::MethodFacts;
use crate::classifier::{self, DownloadStatus};
use crate::low_gain_scan::{self, Status};
use crate::part_of;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use leptos::task::spawn_local;

/// A Regenerate under way.
#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    pub file: u64,
    /// The `auto` value of the set being regenerated.
    pub id: String,
    /// The part done, 0 to 1: of the step under way when there are steps.
    pub done: f64,
    /// For Birds and bats: the step under way (from 0), the number of
    /// steps, and the step's name.
    pub stage: Option<(usize, usize, &'static str)>,
    generation: u32,
}

impl Running {
    /// The progress line: "Regenerating… 45%", or for Birds and bats
    /// "Regenerating step 2 of 4, BirdNET+ V3.0: 45%".
    pub fn line(&self) -> String {
        let pct = (self.done * 100.0).floor();
        match self.stage {
            Some((i, n, name)) => format!("Regenerating step {} of {n}, {name}: {pct:.0}%", i + 1),
            None => format!("Regenerating\u{2026} {pct:.0}%"),
        }
    }
}

/// Start step `i` of `n`, named `name`, of the Regenerate `generation`.
fn set_stage(generation: u32, i: usize, n: usize, name: &'static str) {
    RUNNING.with(|r| {
        r.update(|r| {
            if let Some(r) = r.as_mut().filter(|r| r.generation == generation) {
                r.stage = Some((i, n, name));
                r.done = 0.0;
            }
        })
    });
}

thread_local! {
    static RUNNING: ArcRwSignal<Option<Running>> = ArcRwSignal::new(None);
    static GENERATION: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The Regenerate under way, if any. Reactive.
pub fn running() -> Option<Running> {
    RUNNING.with(|r| r.get())
}

/// Stop the Regenerate under way; the set stays as it was.
pub fn cancel() {
    GENERATION.with(|g| g.set(g.get().wrapping_add(1)));
    RUNNING.with(|r| r.set(None));
    apart::stop();
}

fn set_done(generation: u32, done: f64) {
    RUNNING.with(|r| {
        r.update(|r| {
            if let Some(r) = r.as_mut().filter(|r| r.generation == generation) {
                r.done = done;
            }
        })
    });
}

fn finish(generation: u32) {
    RUNNING.with(|r| {
        if r.with_untracked(|r| r.as_ref().is_some_and(|r| r.generation == generation)) {
            r.set(None);
        }
    });
}

/// Why `record` cannot be regenerated on file `file` now, as the line the
/// Annotations tab shows; `Ok` when it can. `Err(None)`: the program has no
/// Regenerate, and nothing is shown. Reactive.
pub fn availability(state: AppState, file: u64, record: &KeptRecord) -> Result<(), Option<String>> {
    let maker = maker_of(&record.id);
    let classifier = matches!(maker, Maker::Classifier(_));
    let combined = maker == Maker::BirdsAndBats;
    let measured = match maker {
        Maker::Measured(p) => Some(p),
        _ => None,
    };
    if maker == Maker::Other {
        return Err(None);
    }
    let cannot = |why: String| Err(Some(format!("Can't regenerate: {why}")));
    if let Some(Err(why)) = measured.map(|p| (p.check)(record)) {
        return cannot(why.unwrap_or_else(|| unreadable(record)));
    }
    let plan = if combined {
        match makers::combined_parts(record) {
            Ok(p) => Some(p),
            Err(CombinedProblem::Unreadable) => return cannot(unreadable(record)),
            Err(CombinedProblem::Missing(missing)) => {
                return cannot(format!(
                    "settings missing ({}). Analyse and Keep Birds and bats again in the Call detection tab to replace this set.",
                    missing.join(", ")
                ))
            }
            Err(CombinedProblem::Unfinished) => {
                return cannot(
                    "kept before Birds and bats had finished, so Regenerate would not give the same set.".to_string(),
                )
            }
        }
    } else {
        None
    };
    let needs_low_gain =
        maker == Maker::LowGain || plan.as_ref().is_some_and(|p| p.noise.low_gain);
    let facts = state.library.files().with(|files| {
        files.iter().find(|f| f.id == file).map(|f| {
            (
                f.audio.sample_rate,
                f.audio.channels,
                f.audio.source.channel_layout(),
                !needs_low_gain || low_gain_scan::applies(f),
                f.audio.source.total_samples(),
            )
        })
    });
    let Some((rate, count, layout, applies, total)) = facts else {
        return Err(None);
    };
    if (maker == Maker::Calls && call_parts(record).is_none())
        || (classifier && classifier_parts(record).is_none())
        || part_of::split_id(&record.id).1 != record.samples
    {
        return cannot(unreadable(record));
    }
    if !applies {
        return cannot("this recording is not a 32-bit float file".to_string());
    }
    // Made from the recording's channels at a rate it no longer has.
    let from_channels = maker == Maker::Calls || classifier || combined || measured.is_some();
    match record.sample_rate_hz {
        Some(made) if from_channels && made != rate => {
            return cannot(format!(
                "sample rate was {}, now {}",
                crate::format_units::sample_rate_khz(made),
                crate::format_units::sample_rate_khz(rate)
            ));
        }
        None if from_channels => return cannot("sample rate not recorded".to_string()),
        _ => {}
    }
    if let Some((from, _)) = record.samples.filter(|p| p.0 >= total) {
        let (from, _) = part_of::secs((from, total), rate);
        return cannot(format!(
            "the set starts at {}, and this recording is shorter",
            crate::format_time::format_time_display(from, 3)
        ));
    }
    if from_channels {
        let Some(read) = record.channels_read() else {
            return cannot(unreadable(record));
        };
        if read.view(count, layout.as_ref()).is_none() {
            let highest = read.channels.iter().copied().max().unwrap_or(1);
            return cannot(if highest > count {
                format!(
                    "made from channel {highest}, this recording has {}",
                    if count == 1 {
                        "1 channel".to_string()
                    } else {
                        format!("{count} channels")
                    }
                )
            } else {
                "these channels can't be read together".to_string()
            });
        }
    }
    // Each model the set needs, with the name the line gives it.
    let mut models: Vec<(&'static str, Vec<&'static classifier::catalog::ModelFile>)> = Vec::new();
    if let Some((choice, _, _)) = classifier_parts(record) {
        models.push((choice.method().info().name, choice.files()));
    }
    if let Some(p) = &plan {
        if p.birdnet_v3.is_some() {
            let v3 = classifier::ModelChoice::BirdNetV3;
            models.push((v3.method().info().name, v3.files()));
        }
        if p.bird_boxes.is_some() {
            models.push(("BirdBox", vec![&classifier::catalog::JUST_BIRD]));
        }
        if let Some((scope, _, _)) = p.battybirdnet {
            let bats = classifier::ModelChoice::Bats(scope);
            models.push((bats.method().info().name, bats.files()));
        }
    }
    for (name, files) in models {
        let status: Vec<DownloadStatus> = state.classifier.downloads().with(|m| {
            files
                .iter()
                .map(|f| m.get(f.id).cloned().unwrap_or_default())
                .collect()
        });
        if status.contains(&DownloadStatus::Unknown) {
            // Not checked yet: the tab checks when it opens.
            refresh_downloads_once(state);
            return Err(None);
        }
        if status.iter().any(|s| *s != DownloadStatus::Downloaded) {
            return cannot(format!(
                "the {name} model is not on this device. Download it in the Call detection tab."
            ));
        }
    }
    Ok(())
}

/// Check which models are on this device, once per session, for a
/// classifier set shown before the Call detection tab checked.
fn refresh_downloads_once(state: AppState) {
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if !DONE.with(|d| d.replace(true)) {
        classifier::refresh_downloads(state);
    }
}

/// The line for a set whose results Regenerate may not give again: made by
/// an earlier version of the detector, or with another version of the
/// classifier's model than the one Regenerate uses, or kept before its
/// Analyse was done.
pub fn may_differ(record: &KeptRecord) -> Option<String> {
    let older = |detector: &str| {
        format!("Made with detector {detector}. Regenerate uses {DETECTOR_ID}, so the results may differ.")
    };
    if makers::older_detector(&record.id) {
        return Some(older(&record.id));
    }
    let other_model = |choice: classifier::ModelChoice, s: &makers::ClassifierSettings| {
        let (backbone, head) = classifier::model_files(choice);
        let now: Vec<&str> = std::iter::once(backbone.url)
            .chain(head.map(|h| h.url))
            .collect();
        (s.model_urls.iter().map(String::as_str).collect::<Vec<_>>() != now).then(|| {
            format!(
                "Made with a different {} model file than this version of Oversample uses. Regenerate may give different results.",
                choice.method().info().name
            )
        })
    };
    if let Ok(plan) = makers::combined_parts(record) {
        let s: makers::CombinedSettings = makers::read(&record.settings)?;
        if let Some(d) = s.detector.filter(|d| d != DETECTOR_ID) {
            return Some(older(&d));
        }
        return plan
            .birdnet_v3
            .and_then(|(s, _)| other_model(classifier::ModelChoice::BirdNetV3, &s))
            .or_else(|| {
                plan.battybirdnet
                    .and_then(|(scope, s, _)| other_model(classifier::ModelChoice::Bats(scope), &s))
            });
    }
    let (choice, s, _) = classifier_parts(record)?;
    other_model(choice, &s).or_else(|| {
        s.unfinished
            .then(|| "Kept before the analysis was complete. Regenerate may find more.".to_string())
    })
}

/// The reason for settings this version cannot read.
fn unreadable(record: &KeptRecord) -> String {
    let newer = |v: &str| {
        let parts = |s: &str| -> Vec<u32> { s.split('.').filter_map(|p| p.parse().ok()).collect() };
        parts(v) > parts(crate::version::APP_VERSION)
    };
    if newer(&record.app_version) {
        format!("needs Oversample {} or later", record.app_version)
    } else {
        "settings can't be read".to_string()
    }
}

/// The toast after a Regenerate.
fn toast(state: AppState, kept: Option<Kept>, previous: usize) {
    match kept {
        Some(k) => state.show_info_toast(k.toast(state, "regenerated")),
        None => state.show_info_toast(format!(
            "Regenerate found nothing. The {} stay as they were.",
            super::annotations_text(previous)
        )),
    }
}

/// Which detector settings a Regenerate of an in-built detector set uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Using {
    /// The set's own, from its record.
    Saved,
    /// The Call detection tab's settings now. The channels and Keep options
    /// are still the record's.
    Tab,
}

/// Regenerate the set tagged `auto=<id>` in the current file. Nothing
/// happens while another Regenerate runs: the Annotations tab disables the
/// buttons then.
pub fn regenerate(state: AppState, id: String, using: Using) {
    if untrack(running).is_some() {
        return;
    }
    let Some(file) = state.current_file_id() else {
        return;
    };
    let found = state.annotations.store().with_untracked(|s| {
        s.get(file).and_then(|set| {
            let n = set
                .annotations
                .iter()
                .filter(|a| super::record::auto_value(a).as_deref() == Some(id.as_str()))
                .count();
            match set.generated.record_for(&id, &set.annotations)? {
                super::GeneratedEntry::Record(r) => Some((r.clone(), n)),
                super::GeneratedEntry::Unreadable(_) => None,
            }
        })
    });
    let Some((record, previous)) = found else {
        return;
    };
    if untrack(|| availability(state, file, &record)).is_err() {
        return;
    }
    let generation = GENERATION.with(|g| g.get());
    RUNNING.with(|r| {
        r.set(Some(Running {
            file,
            id: id.clone(),
            done: 0.0,
            stage: None,
            generation,
        }))
    });
    // The file at this sample rate: a time expansion correction moves every
    // time in it.
    let rate_now = move || {
        state.library.files().with_untracked(|files| {
            files
                .iter()
                .find(|f| f.id == file)
                .map(|f| f.audio.sample_rate)
        })
    };
    let rate = rate_now();
    let alive = move || {
        GENERATION.with(|g| g.get()) == generation
            && state.current_file_id() == Some(file)
            && rate_now() == rate
    };
    match maker_of(&id) {
        Maker::Calls => spawn_local(async move {
            let kept = regenerate_calls(state, file, &record, using, generation, alive).await;
            if alive() {
                if let Some(kept) = kept {
                    toast(state, kept, previous);
                }
            }
            finish(generation);
        }),
        Maker::Classifier(_) => spawn_local(async move {
            let kept = regenerate_classifier(state, file, &record, generation, alive).await;
            if alive() {
                if let Some(kept) = kept {
                    toast(state, kept, previous);
                }
            }
            finish(generation);
        }),
        Maker::BirdsAndBats => spawn_local(async move {
            let kept = regenerate_combined(state, file, &record, generation, alive).await;
            if alive() {
                if let Some(kept) = kept {
                    toast(state, kept, previous);
                }
            }
            finish(generation);
        }),
        Maker::LowGain => spawn_local(async move {
            let kept = regenerate_low_gain(state, file, generation, alive).await;
            low_gain_scan::stop_asking(file);
            if alive() {
                if let Some(kept) = kept {
                    toast(state, kept, previous);
                }
            }
            finish(generation);
        }),
        Maker::Measured(p) => spawn_local(async move {
            let kept = (p.again)(Again {
                state,
                file,
                record,
                done: Box::new(move |done| set_done(generation, done)),
                alive: Box::new(alive),
            })
            .await;
            if alive() {
                if let Some(kept) = kept {
                    toast(state, kept, previous);
                }
            }
            finish(generation);
        }),
        Maker::Other => finish(generation),
    }
}

/// `None` when stopped; `Some(None)` when it found nothing.
async fn regenerate_calls(
    state: AppState,
    file: u64,
    record: &KeptRecord,
    using: Using,
    generation: u32,
    alive: impl Fn() -> bool + Copy,
) -> Option<Option<Kept>> {
    let (saved, kept) = call_parts(record)?;
    let params = match using {
        Using::Saved => saved,
        Using::Tab => untrack(|| state.call_detection_params()),
    };
    let read = record.channels_read()?;
    let (source, rate, view, lossy) = state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file).and_then(|f| {
            let layout = f.audio.source.channel_layout();
            Some((
                f.audio.source.clone(),
                f.audio.sample_rate,
                read.view(f.audio.channels, layout.as_ref())?,
                f.audio.metadata.pcm_bits().is_none(),
            ))
        })
    })?;
    crate::web_util::yield_now().await;
    let result = crate::call_scan::scan(
        &*source,
        view,
        rate,
        lossy,
        &params,
        None,
        |done| set_done(generation, done),
        alive,
    )
    .await?;
    if !alive() {
        return None;
    }
    let trains = group_trains(&result.calls, &params.trains);
    let now = now_iso8601();
    let built = build_call_annotations(
        &result.calls,
        &trains,
        kept.what,
        kept.bat_calls_only,
        &now,
        AnnotationId::new,
    );
    let new_record = KeptRecord::new(
        (DETECTOR_ID, None),
        &now,
        rate,
        &read,
        to_file_value(&kept),
        to_file_value(&params),
    );
    Some(keep(
        state,
        file,
        built.annotations,
        is_from_detector,
        Some(new_record),
    ))
}

/// `None` when stopped or failed (a failure is shown as a toast);
/// `Some(None)` when it found nothing.
async fn regenerate_classifier(
    state: AppState,
    file: u64,
    record: &KeptRecord,
    generation: u32,
    alive: impl Fn() -> bool + Copy,
) -> Option<Option<Kept>> {
    let (choice, saved, kept) = classifier_parts(record)?;
    let read = record.channels_read()?;
    let view = state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file).and_then(|f| {
            let layout = f.audio.source.channel_layout();
            read.view(f.audio.channels, layout.as_ref())
        })
    })?;
    let what = apart::What {
        channels: MeasuredChannels { file, view },
        choice,
        step_secs: saved.step_s,
        part: record.part_secs(),
    };
    let run = match apart::run(state, what, |done| set_done(generation, done), alive).await {
        Ok(run) => run,
        Err(Stopped::Superseded) => return None,
        Err(Stopped::Failed(e)) => {
            if alive() {
                state.show_info_toast(format!(
                    "Couldn't regenerate the {} set: {e}. The set is unchanged.",
                    choice.method().info().name
                ));
            }
            return None;
        }
    };
    if !alive() {
        return None;
    }
    let now = now_iso8601();
    let program = classifier::summary::auto_tag_value(&run);
    let id = part_of::set_id(&program, record.samples);
    let annotations =
        classifier_annotations(state, file, (&id, &run), &kept, &now, AnnotationId::new);
    let new_record = KeptRecord::new(
        (&program, record.samples),
        &now,
        run.source_rate,
        &read,
        to_file_value(&kept),
        to_file_value(&classifier_settings(&run)),
    );
    Some(keep(
        state,
        file,
        annotations,
        tagged(&id),
        Some(new_record),
    ))
}

async fn regenerate_low_gain(
    state: AppState,
    file: u64,
    generation: u32,
    alive: impl Fn() -> bool,
) -> Option<Option<Kept>> {
    let rate = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.id == file)
            .map(|f| f.audio.sample_rate)
    })?;
    let each = low_gain_result(state, file, rate, generation, alive).await?;
    Some(keep_low_gain_of(state, file, &each, rate))
}

/// The low-gain scan's result for file `file` at sample rate `rate`, from
/// the scan the app shares (started if it has not run). `None` when
/// stopped or when the scan does not apply. The caller stops asking for
/// it (`low_gain_scan::stop_asking`).
async fn low_gain_result(
    state: AppState,
    file: u64,
    rate: u32,
    generation: u32,
    alive: impl Fn() -> bool,
) -> Option<std::rc::Rc<Vec<low_gain_scan::LowGainChannel>>> {
    low_gain_scan::ensure_asked(state, file);
    let each = loop {
        if !alive() {
            return None;
        }
        match untrack(|| low_gain_scan::status(file, rate)) {
            Status::Done(each) => break each,
            Status::NotStarted => return None,
            Status::Measuring => {}
            Status::Checking(p) => set_done(generation, f64::from(p) / 100.0),
        }
        crate::web_util::sleep_ms(100).await;
    };
    alive().then_some(each)
}

/// Regenerate a Birds and bats set: each stage its record has, run apart
/// from the Call detection tab with the record's settings and channels, then
/// the boxes made from them as the tab makes them
/// (`classifier::combined::found_boxes_of`). `None` when stopped or failed
/// (a failure is shown as a toast); `Some(None)` when it found nothing.
async fn regenerate_combined(
    state: AppState,
    file: u64,
    record: &KeptRecord,
    generation: u32,
    alive: impl Fn() -> bool + Copy,
) -> Option<Option<Kept>> {
    use crate::classifier::{boxes, noise_scan, sound_boxes, ModelChoice};
    use makers::{BoxPer, BoxSettings, CombinedSettings};
    let plan = makers::combined_parts(record).ok()?;
    let read = record.channels_read()?;
    let (source, rate, view, lossy, duration) = state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file).and_then(|f| {
            let layout = f.audio.source.channel_layout();
            Some((
                f.audio.source.clone(),
                f.audio.sample_rate,
                read.view(f.audio.channels, layout.as_ref())?,
                f.audio.metadata.pcm_bits().is_none(),
                f.audio.duration_secs,
            ))
        })
    })?;
    let channels = MeasuredChannels { file, view };
    let (part, part_secs) = (record.samples, record.part_secs());

    const DETECTOR: &str = "bat call detector";
    const NOISE: &str = "noise scan";
    const LOW_GAIN: &str = "low-gain ADC scan";
    const SOUNDS: &str = "measuring non-bird sounds";
    const BOXES: &str = "finding sounds with BirdBox";
    let v3_name = ModelChoice::BirdNetV3.method().info().name;
    let mut steps: Vec<&'static str> = Vec::new();
    if plan.calls.is_some() {
        steps.push(DETECTOR);
    }
    if plan.noise.finished {
        steps.push(NOISE);
    }
    if plan.noise.low_gain {
        steps.push(LOW_GAIN);
    }
    if plan.birdnet_v3.is_some() {
        steps.push(v3_name);
        steps.push(SOUNDS);
    } else if plan.bird_boxes.is_some() {
        // Just-Bird alone, as the tab runs it when it opens.
        steps.push(BOXES);
    }
    if let Some((scope, _, _)) = plan.battybirdnet {
        steps.push(ModelChoice::Bats(scope).method().info().name);
    }
    let n = steps.len();
    let step_of = |name: &'static str| steps.iter().position(|s| *s == name).unwrap_or(0);
    let start = |name: &'static str| set_stage(generation, step_of(name), n, name);
    let progress = move |done: f64| set_done(generation, done);
    let what = |choice, step_secs| apart::What {
        channels,
        choice,
        step_secs,
        part: part_secs,
    };
    // A classifier that could not run: the toast names the step.
    let failed = |name: &'static str, e: String| {
        if alive() {
            state.show_info_toast(format!(
                "Couldn't regenerate the Birds and bats set. Step {} of {n}, {name}: {e}. The set is unchanged.",
                step_of(name) + 1
            ));
        }
    };
    crate::web_util::yield_now().await;

    let mut settings = CombinedSettings {
        noise_scan: Some(plan.noise),
        ..Default::default()
    };
    let detector = match &plan.calls {
        Some(params) => {
            start(DETECTOR);
            let result =
                crate::call_scan::scan(&*source, view, rate, lossy, params, part, progress, alive)
                    .await?;
            let trains = group_trains(&result.calls, &params.trains);
            settings.calls = Some(params.clone());
            settings.detector = Some(DETECTOR_ID.to_string());
            Some((result.calls, trains))
        }
        None => None,
    };
    let (noise, digital) = if plan.noise.finished {
        start(NOISE);
        noise_scan::scan_view(&*source, view, rate, part, progress, alive).await?
    } else {
        Default::default()
    };
    let mut noise_boxes = noise_scan::noise_boxes_of(&noise, &digital);
    if plan.noise.low_gain {
        start(LOW_GAIN);
        let each = low_gain_result(state, file, rate, generation, alive).await;
        low_gain_scan::stop_asking(file);
        let Some(each) = each else {
            failed(LOW_GAIN, "the scan did not start".to_string());
            return None;
        };
        noise_boxes.extend(noise_scan::low_gain_boxes_of(&each, rate));
    }
    let modulated = noise_scan::modulated_of(&digital);

    // The windows that name a box reach out of the part with it: they are of
    // no other use.
    let in_part = |run: classifier::ClassifierRun| match part_secs {
        Some(part) => run.within(part),
        None => run,
    };
    let mut bird_boxes = Vec::new();
    let mut sounds = Vec::new();
    if let Some((saved, min)) = &plan.birdnet_v3 {
        start(v3_name);
        let found = apart::run_with_boxes(
            state,
            what(ModelChoice::BirdNetV3, saved.step_s),
            plan.bird_boxes.is_some(),
            progress,
            alive,
        )
        .await;
        let (run, box_run) = match found {
            Ok(found) => found,
            Err(Stopped::Superseded) => return None,
            Err(Stopped::Failed(e)) => {
                failed(v3_name, e.to_string());
                return None;
            }
        };
        if let (Some(b), Some((box_min, per))) = (&box_run, plan.bird_boxes) {
            let merged = b.merged(box_min, boxes::phrase_gap(per == BoxPer::Call));
            let samples = b.samples.unwrap_or((duration * boxes::RATE).round() as u64);
            bird_boxes = boxes::name_boxes(&merged, Some(&run), samples);
            settings.bird_boxes = Some(BoxSettings {
                model_urls: vec![classifier::catalog::JUST_BIRD.url.to_string()],
                min_confidence: Some(box_min),
                one_box_per: Some(per),
            });
        }
        let run = in_part(run);
        start(SOUNDS);
        sounds =
            sound_boxes::boxes_of_run(&*source, channels, rate, &run, *min, progress, alive)
                .await?;
        let mut s = classifier_settings(&run);
        s.min_confidence = Some(*min);
        settings.birdnet_v3 = Some(s);
    } else if let Some((box_min, per)) = plan.bird_boxes {
        start(BOXES);
        let b = match apart::find_boxes(state, channels, part_secs, progress, alive).await {
            Ok(b) => b,
            Err(Stopped::Superseded) => return None,
            Err(Stopped::Failed(e)) => {
                failed(BOXES, e.to_string());
                return None;
            }
        };
        let merged = b.merged(box_min, boxes::phrase_gap(per == BoxPer::Call));
        let samples = b.samples.unwrap_or((duration * boxes::RATE).round() as u64);
        bird_boxes = boxes::name_boxes(&merged, None, samples);
        settings.bird_boxes = Some(BoxSettings {
            model_urls: vec![classifier::catalog::JUST_BIRD.url.to_string()],
            min_confidence: Some(box_min),
            one_box_per: Some(per),
        });
    }
    let mut bats = None;
    if let Some((scope, saved, min)) = &plan.battybirdnet {
        let choice = ModelChoice::Bats(*scope);
        let name = choice.method().info().name;
        start(name);
        let run = match apart::run(state, what(choice, saved.step_s), progress, alive).await {
            Ok(run) => run,
            Err(Stopped::Superseded) => return None,
            Err(Stopped::Failed(e)) => {
                failed(name, e.to_string());
                return None;
            }
        };
        let mut s = classifier_settings(&run);
        s.min_confidence = Some(*min);
        settings.battybirdnet = Some(s);
        bats = Some((in_part(run), *min));
    }
    if !alive() {
        return None;
    }

    let found = classifier::combined::found_boxes_of(classifier::combined::FoundInputs {
        bird_boxes: &bird_boxes,
        detector: detector
            .as_ref()
            .map(|(calls, trains)| (calls.as_slice(), trains.as_slice())),
        bats: bats.as_ref().map(|(run, min)| (run, *min)),
        modulated: &modulated,
        noise: &noise_boxes,
        sounds: &sounds,
    });
    let boxes: Vec<_> = classifier::combined::cut_to(found, part_secs)
        .into_iter()
        .filter(|b| plan.keep.include_noise || b.class == crate::canvas::box_class::BoxClass::Animal)
        .collect();
    let now = now_iso8601();
    let new_record = KeptRecord::new(
        (makers::BIRDS_AND_BATS_ID, part),
        &now,
        rate,
        &read,
        to_file_value(&plan.keep),
        to_file_value(&settings),
    );
    let id = new_record.id.clone();
    let annotations = super::current::combined_annotations(&id, &boxes, &now);
    Some(keep(
        state,
        file,
        annotations,
        tagged(&id),
        Some(new_record),
    ))
}

