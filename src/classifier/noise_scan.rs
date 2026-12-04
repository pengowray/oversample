//! Low rumble (the detector's wind), handling noise, square waves and
//! modulated carriers in the current file, for Birds and bats
//! (`super::combined`): `oversample_core::dsp::noise_events` and
//! `oversample_core::dsp::digital_signals` run together over the whole file a piece at a time, with the page drawing in between, while the
//! Call detection tab shows Birds and bats. Results are kept per file for
//! this session.
//!
//! In a 32-bit float file, the same pass also finds where each channel was
//! on a dual-ADC recorder's low-gain ADC (`float_grid::LowGainScanner`),
//! which raises the background noise. That test reads each channel on its
//! own, since a mix of channels loses the step between sample values.

use crate::canvas::overlays::LabelledBox;
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, RightSidebarTab};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::audio::source::ChannelView;
use oversample_core::dsp::digital_signals::{DigitalEvent, DigitalKind, DigitalScanner};
use oversample_core::dsp::float_grid::{self, FloatGridVerdict, LowGainScanner};
use oversample_core::dsp::noise_events::{NoiseEvent, NoiseKind, NoiseScanner};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Samples read per piece.
const PIECE: u64 = 1 << 19;
/// Samples per block read to measure a channel's two steps.
const STEP_BLOCK: u64 = 1 << 16;
/// Most blocks read to measure a channel's two steps, spread evenly over the
/// file: about 4 million samples.
const MAX_STEP_BLOCKS: u64 = 64;

/// A stretch where one channel was on its low-gain ADC.
#[derive(Clone, Debug, PartialEq)]
pub struct LowGainStretch {
    /// From 0.
    pub channel: u32,
    pub start_s: f64,
    pub end_s: f64,
}

thread_local! {
    /// Per file id: the sample rate the file was scanned at, and the events.
    static FOUND: RefCell<HashMap<u64, (u32, Vec<NoiseEvent>, Vec<DigitalEvent>)>> =
        RefCell::new(HashMap::new());
    /// Per file id: the sample rate, the channel count and the stretches on
    /// the low-gain ADC. Set with `FOUND`.
    static LOW_GAIN: RefCell<HashMap<u64, (u32, u32, Vec<LowGainStretch>)>> =
        RefCell::new(HashMap::new());
    /// Files being scanned now.
    static SCANNING: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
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

/// The events found in file `file` at sample rate `rate`, once its scan has
/// finished. Reactive.
pub fn events(file: u64, rate: u32) -> Option<Vec<NoiseEvent>> {
    version().track();
    FOUND.with(|f| {
        f.borrow()
            .get(&file)
            .filter(|(r, _, _)| *r == rate)
            .map(|(_, e, _)| e.clone())
    })
}

/// The square waves and modulated carriers found in file `file` at sample
/// rate `rate`, once its scan has finished. Reactive.
pub fn digital(file: u64, rate: u32) -> Option<Vec<DigitalEvent>> {
    version().track();
    FOUND.with(|f| {
        f.borrow()
            .get(&file)
            .filter(|(r, _, _)| *r == rate)
            .map(|(_, _, d)| d.clone())
    })
}

/// The stretches where a channel of file `file` at sample rate `rate` was on
/// its low-gain ADC, and the file's channel count, once its scan has
/// finished. Reactive.
pub fn low_gain(file: u64, rate: u32) -> Option<(u32, Vec<LowGainStretch>)> {
    version().track();
    LOW_GAIN.with(|f| {
        f.borrow()
            .get(&file)
            .filter(|(r, _, _)| *r == rate)
            .map(|(_, channels, s)| (*channels, s.clone()))
    })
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

/// The modulated carriers found in file `file` at sample rate `rate`, as
/// start and end in seconds and lowest and highest frequency in Hz.
/// Reactive.
pub fn modulated_bands(file: u64, rate: u32) -> Vec<(f64, f64, f64, f64)> {
    digital(file, rate)
        .unwrap_or_default()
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

/// The events of the current file as boxes. Reactive.
pub fn boxes(state: AppState) -> Vec<LabelledBox> {
    let Some(file) = state.current_file_id_tracked() else {
        return Vec::new();
    };
    let Some(rate) = file_rate(state, file) else {
        return Vec::new();
    };
    let noise = events(file, rate).unwrap_or_default();
    let digital = digital(file, rate).unwrap_or_default();
    let (channels, low) = low_gain(file, rate).unwrap_or_default();
    // A low-gain stretch raises the noise at every frequency the file holds,
    // so its box is the spectrogram's full height.
    let low_boxes = low.into_iter().map(move |s| LabelledBox {
        t0: s.start_s,
        t1: s.end_s,
        f0: 0.0,
        f1: rate as f64 / 2.0,
        label: low_gain_name(s.channel, channels),
        class: crate::canvas::box_class::BoxClass::Noise,
    });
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
        .chain(low_boxes)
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
/// and Analyse was pressed for the file, unless it has been scanned at its
/// present sample rate.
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
        if untrack(|| events(file, rate)).is_some() || SCANNING.with(|s| s.borrow().contains(&file))
        {
            return;
        }
        scan(state, file);
    });
}

fn scan(state: AppState, file: u64) {
    let found = state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file).map(|f| {
            let float32 = f.audio.metadata.is_float && f.audio.metadata.bits_per_sample == 32;
            (
                f.audio.source.clone(),
                f.audio.sample_rate,
                f.audio.channels,
                float32,
            )
        })
    });
    let Some((source, rate, channels, float32)) = found else {
        return;
    };
    SCANNING.with(|s| s.borrow_mut().insert(file));
    spawn_local(async move {
        crate::web_util::yield_now().await;
        let mut scanner = NoiseScanner::new(rate);
        let mut digital = DigitalScanner::new(rate);
        let total = source.total_samples();
        let channel_view = |c: u32| {
            if channels == 1 {
                ChannelView::MonoMix
            } else {
                ChannelView::Channel(c)
            }
        };
        // Per channel with two steps: its view and its low-gain scanner.
        let mut low_gain: Vec<(u32, LowGainScanner)> = Vec::new();
        if float32 && !source.length_is_estimated() {
            for c in 0..channels {
                if let Some((fine, coarse)) = two_steps(&*source, channel_view(c), total).await {
                    low_gain.push((c, LowGainScanner::new(rate, fine, coarse)));
                }
                if state.current_file_id() != Some(file) {
                    SCANNING.with(|s| s.borrow_mut().remove(&file));
                    return;
                }
            }
        }
        let mut views = vec![ChannelView::MonoMix];
        views.extend(low_gain.iter().map(|(c, _)| channel_view(*c)));
        let mut at = 0u64;
        let mut left = false;
        while at < total {
            let len = PIECE.min(total - at) as usize;
            let read = crate::audio::streaming_source::read_views_ready(&*source, &views, at, len)
                .await
                .views;
            if state.current_file_id() != Some(file) {
                left = true;
                break;
            }
            match read {
                None => {
                    scanner.gap(len as u64);
                    digital.gap(len as u64);
                    for (_, l) in &mut low_gain {
                        l.gap(len as u64);
                    }
                }
                Some(mut read) => {
                    let samples = read.remove(0);
                    scanner.push(&samples);
                    digital.push(&samples);
                    for ((_, l), channel) in low_gain.iter_mut().zip(&read) {
                        l.push(channel);
                    }
                    if samples.len() < len {
                        if source.length_is_estimated() {
                            break;
                        }
                        let rest = (len - samples.len()) as u64;
                        scanner.gap(rest);
                        digital.gap(rest);
                        for (_, l) in &mut low_gain {
                            l.gap(rest);
                        }
                    }
                }
            }
            at += len as u64;
            crate::web_util::yield_now().await;
        }
        SCANNING.with(|s| s.borrow_mut().remove(&file));
        // A file left part-way is scanned again when it is shown again.
        if left {
            return;
        }
        let events = scanner.finish();
        let digital = digital.finish();
        let secs = |n: u64| n as f64 / rate as f64;
        let low: Vec<LowGainStretch> = low_gain
            .into_iter()
            .flat_map(|(channel, l)| {
                l.finish().into_iter().map(move |r| LowGainStretch {
                    channel,
                    start_s: secs(r.start),
                    end_s: secs(r.end),
                })
            })
            .collect();
        LOW_GAIN.with(|f| f.borrow_mut().insert(file, (rate, channels, low)));
        FOUND.with(|f| f.borrow_mut().insert(file, (rate, events, digital)));
        version().update(|v| *v = v.wrapping_add(1));
    });
}

/// The two steps of one channel (`float_grid::detect`), measured on blocks
/// spread evenly over the file, so that a loud passage late in a long file
/// is included. `None` unless the channel has two steps.
async fn two_steps(
    source: &dyn oversample_core::audio::source::AudioSource,
    view: ChannelView,
    total: u64,
) -> Option<(f64, f64)> {
    let blocks = total.div_ceil(STEP_BLOCK);
    let every = blocks.div_ceil(MAX_STEP_BLOCKS).max(1);
    let mut samples: Vec<f32> = Vec::new();
    for b in (0..blocks).step_by(every as usize) {
        let at = b * STEP_BLOCK;
        let len = STEP_BLOCK.min(total - at) as usize;
        if let Some(read) =
            crate::audio::streaming_source::read_region_ready(source, view, at, len).await
        {
            samples.extend(read);
        }
        crate::web_util::yield_now().await;
    }
    let grid = float_grid::detect(&samples, 32, true);
    match (grid.verdict, grid.fine, grid.coarse) {
        (FloatGridVerdict::TwoSteps, Some(fine), Some(coarse)) => Some((fine.step, coarse.step)),
        _ => None,
    }
}
