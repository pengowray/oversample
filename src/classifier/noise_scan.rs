//! Low rumble (the detector's wind), handling noise, square waves and
//! modulated carriers in the current file, for Birds and bats
//! (`super::combined`): `oversample_core::dsp::noise_events` and
//! `oversample_core::dsp::digital_signals` run together over the whole file a piece at a time, with the page drawing in between, while the
//! Call detection tab shows Birds and bats. Results are kept per file, and
//! per channels read of it, for this session.
//!
//! In a 32-bit float file, the scan in `crate::low_gain_scan` then finds
//! where each channel was on a dual-ADC recorder's low-gain ADC, which raises
//! the background noise. Data analysis uses the same scan.

use crate::canvas::overlays::LabelledBox;
use crate::channel_choice::{is_current, measured, MeasuredChannels};
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, RightSidebarTab};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::dsp::digital_signals::{DigitalEvent, DigitalKind, DigitalScanner};
use oversample_core::dsp::noise_events::{NoiseEvent, NoiseKind, NoiseScanner};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Samples read per piece.
const PIECE: u64 = 1 << 19;

/// A stretch where one channel was on its low-gain ADC.
#[derive(Clone, Debug, PartialEq)]
pub struct LowGainStretch {
    /// From 0.
    pub channel: u32,
    pub start_s: f64,
    pub end_s: f64,
}

thread_local! {
    /// Per file and channels read: the sample rate the file was scanned at,
    /// and the events.
    #[allow(clippy::type_complexity)]
    static FOUND: RefCell<HashMap<MeasuredChannels, (u32, Vec<NoiseEvent>, Vec<DigitalEvent>)>> =
        RefCell::new(HashMap::new());
    /// Files and channels being scanned now.
    static SCANNING: RefCell<HashSet<MeasuredChannels>> = RefCell::new(HashSet::new());
    /// Bumped when a scan finishes, so readers draw again.
    static VERSION: ArcRwSignal<u32> = ArcRwSignal::new(0);
}

fn version() -> ArcRwSignal<u32> {
    VERSION.with(|v| v.clone())
}

/// The name a kind has on screen. The detector's Wind is shown as "Low
/// rumble" (the user's choice, 2026-11-26): it also finds thunder, engines,
/// music and low animal calls, and it missed the recordings labelled as wind.
pub fn kind_name(kind: NoiseKind) -> &'static str {
    match kind {
        NoiseKind::Wind => "Low rumble",
        NoiseKind::Handling => "Handling noise",
    }
}

/// Forget what was found in file `file`.
pub fn forget_file(file: u64) {
    FOUND.with(|f| f.borrow_mut().retain(|channels, _| channels.file != file));
    version().update(|v| *v = v.wrapping_add(1));
}

/// The events found in `channels` at sample rate `rate`, once the scan has
/// finished. Reactive.
pub fn events(channels: MeasuredChannels, rate: u32) -> Option<Vec<NoiseEvent>> {
    version().track();
    FOUND.with(|f| {
        f.borrow()
            .get(&channels)
            .filter(|(r, _, _)| *r == rate)
            .map(|(_, e, _)| e.clone())
    })
}

/// The square waves and modulated carriers found in `channels` at sample
/// rate `rate`, once the scan has finished. Reactive.
pub fn digital(channels: MeasuredChannels, rate: u32) -> Option<Vec<DigitalEvent>> {
    version().track();
    FOUND.with(|f| {
        f.borrow()
            .get(&channels)
            .filter(|(r, _, _)| *r == rate)
            .map(|(_, _, d)| d.clone())
    })
}

/// The stretches where any channel of the file of `channels` at sample rate
/// `rate` was on its low-gain ADC, and the file's channel count, once the
/// scan of `channels` and the low-gain scan have both finished. Reactive.
pub fn low_gain(channels: MeasuredChannels, rate: u32) -> Option<(u32, Vec<LowGainStretch>)> {
    events(channels, rate)?;
    let each = crate::low_gain_scan::result(channels.file, rate)?;
    Some((each.len() as u32, stretches_of(&each)))
}

/// Every channel's low-gain stretches, in channel order.
fn stretches_of(each: &[crate::low_gain_scan::LowGainChannel]) -> Vec<LowGainStretch> {
    each.iter()
        .enumerate()
        .flat_map(|(c, ch)| {
            ch.stretches
                .iter()
                .flatten()
                .map(move |&(start_s, end_s)| LowGainStretch {
                    channel: c as u32,
                    start_s,
                    end_s,
                })
        })
        .collect()
}

/// The name of the low-gain stretches of channel `channel` (from 0), on
/// boxes and list rows: "Low-gain ADC", or "Low-gain ADC, channel 2" in a
/// file with more than one channel.
pub fn low_gain_name(channel: u32, channels: u32) -> String {
    if channels > 1 {
        format!("Low-gain ADC, channel {}", channel + 1)
    } else {
        "Low-gain ADC".to_string()
    }
}

/// The modulated carriers found in `channels` at sample rate `rate`, as
/// start and end in seconds and lowest and highest frequency in Hz.
/// Reactive.
pub fn modulated_bands(channels: MeasuredChannels, rate: u32) -> Vec<(f64, f64, f64, f64)> {
    modulated_of(&digital(channels, rate).unwrap_or_default())
}

/// The modulated carriers among `digital`, as [`modulated_bands`] gives them.
pub fn modulated_of(digital: &[DigitalEvent]) -> Vec<(f64, f64, f64, f64)> {
    digital
        .iter()
        .filter(|e| e.kind == DigitalKind::Modulated)
        .map(|e| (e.start_s, e.end_s, e.lo_hz as f64, e.hi_hz as f64))
        .collect()
}

/// The name a digital kind has on screen, as a list row.
pub fn digital_kind_name(kind: DigitalKind) -> &'static str {
    match kind {
        DigitalKind::SquareWave => "Square wave",
        DigitalKind::Modulated => "Modulated signal",
    }
}

/// A digital event's box label: its kind and its fundamental or carrier
/// frequency ("Square wave 1.0 kHz", "Modulated signal 55.0 kHz").
pub fn digital_label(e: &DigitalEvent) -> String {
    let hz = match e.kind {
        DigitalKind::SquareWave => e.fundamental_hz,
        DigitalKind::Modulated => e.carrier_hz,
    };
    match hz {
        Some(hz) => format!(
            "{} {}",
            digital_kind_name(e.kind),
            crate::format_units::khz(hz.round() as i64, 1)
        ),
        None => digital_kind_name(e.kind).to_string(),
    }
}

/// The events of the current file as boxes, with its low-gain stretches,
/// for Birds and bats' annotations. Reactive.
pub fn boxes(state: AppState) -> Vec<LabelledBox> {
    let Some(file) = state.current_file_id_tracked() else {
        return Vec::new();
    };
    let Some(rate) = file_rate(state, file) else {
        return Vec::new();
    };
    let read = measured(state, file);
    let (channels, low) = low_gain(read, rate).unwrap_or_default();
    let mut out = noise_boxes(state);
    out.extend(low_gain_box_list(low, channels, rate));
    out
}

/// A low-gain stretch raises the noise at every frequency the file holds,
/// so its box is the spectrogram's full height.
fn low_gain_box_list(
    low: Vec<LowGainStretch>,
    channels: u32,
    rate: u32,
) -> impl Iterator<Item = LabelledBox> {
    low.into_iter().map(move |s| LabelledBox {
        t0: s.start_s,
        t1: s.end_s,
        f0: 0.0,
        f1: rate as f64 / 2.0,
        label: low_gain_name(s.channel, channels),
        class: crate::canvas::box_class::BoxClass::Noise,
    })
}

/// The low-gain stretches of a finished scan, as boxes, for a file at
/// sample rate `rate`.
pub fn low_gain_boxes_of(
    each: &[crate::low_gain_scan::LowGainChannel],
    rate: u32,
) -> Vec<LabelledBox> {
    low_gain_box_list(stretches_of(each), each.len() as u32, rate).collect()
}

/// The current file's low-gain stretches as boxes, once the low-gain scan
/// has finished (from Data analysis or Birds and bats). Drawn as the
/// "Low-gain ADC" overlay. Reactive.
pub fn low_gain_boxes(state: AppState) -> Vec<LabelledBox> {
    let Some(file) = state.current_file_id_tracked() else {
        return Vec::new();
    };
    let Some(rate) = file_rate(state, file) else {
        return Vec::new();
    };
    let Some(each) = crate::low_gain_scan::result(file, rate) else {
        return Vec::new();
    };
    low_gain_box_list(stretches_of(&each), each.len() as u32, rate).collect()
}

/// The noise and digital-signal events of the current file as boxes, without
/// the low-gain stretches (their own overlay). Reactive.
pub fn noise_boxes(state: AppState) -> Vec<LabelledBox> {
    let Some(file) = state.current_file_id_tracked() else {
        return Vec::new();
    };
    let Some(rate) = file_rate(state, file) else {
        return Vec::new();
    };
    let read = measured(state, file);
    let noise = events(read, rate).unwrap_or_default();
    let digital = digital(read, rate).unwrap_or_default();
    noise_boxes_of(&noise, &digital)
}

/// The boxes of noise events `noise` and digital signals `digital`.
pub fn noise_boxes_of(noise: &[NoiseEvent], digital: &[DigitalEvent]) -> Vec<LabelledBox> {
    noise
        .iter()
        .map(|e| LabelledBox {
            t0: e.start_s,
            t1: e.end_s,
            f0: e.lo_hz as f64,
            f1: e.hi_hz as f64,
            label: kind_name(e.kind).to_string(),
            class: crate::canvas::box_class::BoxClass::Noise,
        })
        .chain(digital.iter().map(|e| LabelledBox {
            t0: e.start_s,
            t1: e.end_s,
            f0: e.lo_hz as f64,
            f1: e.hi_hz as f64,
            label: digital_label(e),
            class: crate::canvas::box_class::BoxClass::Noise,
        }))
        .collect()
}

fn file_rate(state: AppState, file: u64) -> Option<u32> {
    state.library.files().with(|files| {
        files
            .iter()
            .find(|f| f.id == file)
            .map(|f| f.audio.sample_rate)
    })
}

/// Scan the current file while the Call detection tab shows Birds and bats
/// and Analyse was pressed for the file, unless the channels now chosen have
/// been scanned at its present sample rate.
pub fn scan_when_shown(state: AppState) {
    Effect::new(move || {
        if state.panels.right_tab().get() != RightSidebarTab::CallDetection
            || state.call_detection.method().get() != DetectionMethod::Combined
        {
            return;
        }
        let Some(file) = state.current_file_id_tracked() else {
            return;
        };
        if !super::combined::wanted(state, file) {
            return;
        }
        let Some(rate) = file_rate(state, file) else {
            return;
        };
        let channels = measured(state, file);
        // Before the return below: a run that ends there has to see the scan end.
        version().track();
        if SCANNING.with(|s| s.borrow().contains(&channels)) {
            return;
        }
        // After this file's scan, so the two do not read the file at once.
        // Tracked, so a low-gain scan that stopped part-way starts again.
        if events(channels, rate).is_some() {
            if crate::low_gain_scan::status(file, rate) == crate::low_gain_scan::Status::NotStarted
            {
                untrack(|| crate::low_gain_scan::ensure(state, file));
            }
            return;
        }
        scan(state, channels);
    });
}

fn scan(state: AppState, channels: MeasuredChannels) {
    let found = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.id == channels.file)
            .map(|f| (f.audio.source.clone(), f.audio.sample_rate))
    });
    let Some((source, rate)) = found else {
        return;
    };
    SCANNING.with(|s| s.borrow_mut().insert(channels));
    spawn_local(async move {
        crate::web_util::yield_now().await;
        let same_sound = || state.file_has_source(channels.file, &source);
        let found = scan_view(
            &*source,
            channels.view,
            rate,
            |_| {},
            || is_current(state, channels) && same_sound(),
        )
        .await
        .filter(|_| same_sound());
        SCANNING.with(|s| s.borrow_mut().remove(&channels));
        // A file or channels left part-way are scanned again when they are
        // shown again.
        let Some((events, digital)) = found else {
            if !same_sound() {
                // Start on the new sound.
                version().update(|v| *v = v.wrapping_add(1));
            }
            return;
        };
        FOUND.with(|f| f.borrow_mut().insert(channels, (rate, events, digital)));
        version().update(|v| *v = v.wrapping_add(1));
    });
}

/// Scan `view` of `source` (at sample rate `rate`) for noise events and
/// digital signals, a piece at a time with the page drawing in between.
/// `progress` gets the part done, 0 to 1. Returns `None` once `alive` is
/// false.
pub async fn scan_view(
    source: &dyn oversample_core::audio::source::AudioSource,
    view: crate::audio::source::ChannelView,
    rate: u32,
    progress: impl Fn(f64),
    alive: impl Fn() -> bool,
) -> Option<(Vec<NoiseEvent>, Vec<DigitalEvent>)> {
    let mut scanner = NoiseScanner::new(rate);
    let mut digital = DigitalScanner::new(rate);
    let total = source.total_samples();
    let mut at = 0u64;
    while at < total {
        let len = PIECE.min(total - at) as usize;
        let read =
            crate::audio::streaming_source::read_region_ready(source, view, at, len).await;
        if !alive() {
            return None;
        }
        match read {
            None => {
                scanner.gap(len as u64);
                digital.gap(len as u64);
            }
            Some(samples) => {
                scanner.push(&samples);
                digital.push(&samples);
                if samples.len() < len {
                    if source.length_is_estimated() {
                        break;
                    }
                    let rest = (len - samples.len()) as u64;
                    scanner.gap(rest);
                    digital.gap(rest);
                }
            }
        }
        at += len as u64;
        progress(at as f64 / total.max(1) as f64);
        crate::web_util::yield_now().await;
    }
    Some((scanner.finish(), digital.finish()))
}
