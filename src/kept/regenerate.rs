//! Regenerate: run a kept set's program again with the settings and
//! channels in its record, and keep the result in place of the set. Built
//! for the in-built call detector, the low-gain ADC scan and the four
//! classifiers. The Call detection tab's own settings and results stay as
//! they are.
//!
//! A classifier runs apart from the tab's runs ([`crate::classifier::apart`]):
//! a worker of its own, its results returned instead of stored. It never
//! downloads a model.
//!
//! Birds and bats is not regenerated: the boxes it keeps
//! (`classifier::combined::found_boxes`) are read from the tab's own results
//! (the detector's calls and trains, BirdNET+ V3.0's bird boxes and
//! results, BattyBirdNET's results, the noise scan and the sound boxes),
//! and its stages are started by the tab's Analyse.

use super::current::keep_low_gain_of;
use super::current::{classifier_annotations, classifier_settings, tagged};
use super::makers::{self, call_parts, classifier_parts, maker_of, Maker};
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
    /// The part done, 0 to 1.
    pub done: f64,
    generation: u32,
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
    if !matches!(maker, Maker::Calls | Maker::LowGain) && !classifier {
        return Err(None);
    }
    let facts = state.library.files().with(|files| {
        files.iter().find(|f| f.id == file).map(|f| {
            (
                f.audio.sample_rate,
                f.audio.channels,
                f.audio.source.channel_layout(),
                maker != Maker::LowGain || low_gain_scan::applies(f),
            )
        })
    });
    let Some((rate, count, layout, applies)) = facts else {
        return Err(None);
    };
    let cannot = |why: String| Err(Some(format!("Can't regenerate: {why}")));
    if (maker == Maker::Calls && call_parts(record).is_none())
        || (classifier && classifier_parts(record).is_none())
    {
        return cannot(unreadable(record));
    }
    if !applies {
        return cannot("this recording is not a 32-bit float file".to_string());
    }
    // Made from the recording's channels at a rate it no longer has.
    let from_channels = maker == Maker::Calls || classifier;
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
    if let Some((choice, _, _)) = classifier_parts(record) {
        let files = choice.files();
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
                "the {} model is not on this device. Download it in the Call detection tab.",
                choice.method().info().name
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
/// classifier's model than the one Regenerate uses.
pub fn may_differ(record: &KeptRecord) -> Option<String> {
    if makers::older_detector(&record.id) {
        return Some(format!(
            "Made with detector {}. Regenerate uses {}, so the results may differ.",
            record.id, DETECTOR_ID
        ));
    }
    let (choice, s, _) = classifier_parts(record)?;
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
}

/// The reason for settings this version cannot read.
fn unreadable(record: &KeptRecord) -> String {
    let newer = |v: &str| {
        let parts = |s: &str| -> Vec<u32> { s.split('.').filter_map(|p| p.parse().ok()).collect() };
        parts(v) > parts(env!("CARGO_PKG_VERSION"))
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
            generation,
        }))
    });
    let alive =
        move || GENERATION.with(|g| g.get()) == generation && state.current_file_id() == Some(file);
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
        _ => finish(generation),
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
        DETECTOR_ID,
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
    let channels = MeasuredChannels { file, view };
    let run = match apart::run(
        state,
        channels,
        choice,
        saved.step_s,
        |done| set_done(generation, done),
        alive,
    )
    .await
    {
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
    let annotations = classifier_annotations(state, file, &run, &kept, &now, AnnotationId::new);
    let tag = classifier::summary::auto_tag_value(&run);
    let new_record = KeptRecord::new(
        &tag,
        &now,
        run.source_rate,
        &read,
        to_file_value(&kept),
        to_file_value(&classifier_settings(&run)),
    );
    Some(keep(state, file, annotations, tagged(&tag), Some(new_record)))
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
    if !alive() {
        return None;
    }
    Some(keep_low_gain_of(state, file, &each, rate))
}

