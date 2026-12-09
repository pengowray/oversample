//! Regenerate: run a kept set's program again with the settings and
//! channels in its record, and keep the result in place of the set. Built
//! for the in-built call detector and the low-gain ADC scan. The Call
//! detection tab's own settings and results stay as they are.
//!
//! The classifiers and Birds and bats are not regenerated: their run
//! (`classifier::run`) cancels the tab's run, reads the channels chosen now
//! and writes its results in place of the tab's, under the same key.

use super::current::keep_low_gain_of;
use super::makers::{self, call_parts, maker_of, Maker};
use super::record::{to_file_value, KeptRecord};
use super::{keep, Kept};
use crate::annotations::{now_iso8601, AnnotationId};
use crate::call_annotations::{build_call_annotations, is_from_detector};
use crate::dsp::call_detect::{group_trains, DETECTOR_ID};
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
/// Regenerate, and nothing is shown.
pub fn availability(state: AppState, file: u64, record: &KeptRecord) -> Result<(), Option<String>> {
    let maker = maker_of(&record.id);
    if !matches!(maker, Maker::Calls | Maker::LowGain) {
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
    if maker == Maker::Calls && call_parts(record).is_none() {
        return cannot(unreadable(record));
    }
    if !applies {
        return cannot("this recording is not a 32-bit float file".to_string());
    }
    match record.sample_rate_hz {
        Some(made) if maker == Maker::Calls && made != rate => {
            return cannot(format!(
                "sample rate was {}, now {}",
                crate::format_units::sample_rate_khz(made),
                crate::format_units::sample_rate_khz(rate)
            ));
        }
        None if maker == Maker::Calls => return cannot("sample rate not recorded".to_string()),
        _ => {}
    }
    if maker == Maker::Calls {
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
    Ok(())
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
        Some(k) => state.show_info_toast(k.toast("regenerated")),
        None => state.show_info_toast(format!(
            "Regenerate found nothing. The {} stay as they were.",
            super::annotations_text(previous)
        )),
    }
}

/// Regenerate the set tagged `auto=<id>` in the current file.
pub fn regenerate(state: AppState, id: String) {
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
    cancel();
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
            let kept = regenerate_calls(state, file, &record, generation, alive).await;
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
    generation: u32,
    alive: impl Fn() -> bool + Copy,
) -> Option<Option<Kept>> {
    let (params, kept) = call_parts(record)?;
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

/// True when the record was made by an earlier version of the detector, so
/// Regenerate may give a different result.
pub fn older_detector(record: &KeptRecord) -> bool {
    makers::older_detector(&record.id)
}
