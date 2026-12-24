//! Low rumble (the detector's wind), handling noise, square waves and
//! modulated carriers in the current file, for Birds and bats
//! (`super::combined`): `oversample_core::dsp::noise_events` and
//! `oversample_core::dsp::digital_signals` run together a piece at a time,
//! with the page drawing in between, while the Call detection tab shows Birds
//! and bats. They read the whole file or the parts of it that were analysed
//! (`super::combined::scans`), each on its own. Results are kept per file,
//! per channels read of it and per part, for this session.
//!
//! In a 32-bit float file that was analysed as a whole, the scan in
//! `crate::low_gain_scan` then finds
//! where each channel was on a dual-ADC recorder's low-gain ADC, which raises
//! the background noise. Data analysis uses the same scan.

use crate::canvas::overlays::LabelledBox;
use crate::channel_choice::{is_current, measured, MeasuredChannels};
use crate::part_of::{self, PartOf};
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, RightSidebarTab};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::dsp::call_detect::content_top::sample_plan;
use oversample_core::dsp::digital_signals::{self, DigitalEvent, DigitalKind, DigitalScanner};
use oversample_core::dsp::noise_events::{NoiseEvent, NoiseKind, NoiseScanner};
use oversample_core::erased_sort::SortErased;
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

/// A scan of a part reads this long on each side of it too, so that a sound
/// at its edge is told from the same sounds round it. For wind that lasts
/// longer, see [`scan_view`].
const ROUND_PART_S: f64 = 10.0;

/// What one scan found, in time order.
type Scan = (Vec<NoiseEvent>, Vec<DigitalEvent>);

/// The scans of a file's channels.
struct Found {
    /// The sample rate the file was scanned at.
    rate: u32,
    /// Of the whole file, or of the parts of it that were analysed.
    scans: Vec<(PartOf, Scan)>,
    /// What they all found.
    all: Scan,
}

impl Found {
    fn has(&self, part: PartOf) -> bool {
        self.scans.iter().any(|(p, _)| p.is_none() || *p == part)
    }

    fn add(&mut self, part: PartOf, scan: Scan) {
        if part.is_none() {
            self.scans.clear();
        }
        self.scans.push((part, scan));
        self.scans.sort_erased_by_key(|(p, _)| *p);
        self.all = joined(&self.scans, self.rate);
    }
}

/// The events of `scans`, with a sound that goes on from one part into the
/// next as one event.
fn joined(scans: &[(PartOf, Scan)], rate: u32) -> Scan {
    let mut noise: Vec<NoiseEvent> = Vec::new();
    for (part, (events, _)) in scans {
        let edge = part.map(|p| part_of::secs(p, rate).0);
        for e in events {
            let before = noise
                .iter_mut()
                .find(|b| b.kind == e.kind && edge == Some(b.end_s) && edge == Some(e.start_s));
            match before {
                Some(b) => {
                    b.end_s = e.end_s;
                    b.lo_hz = b.lo_hz.min(e.lo_hz);
                    b.hi_hz = b.hi_hz.max(e.hi_hz);
                    b.level_db = b.level_db.max(e.level_db);
                }
                None => noise.push(e.clone()),
            }
        }
    }
    let digital = scans.iter().flat_map(|(_, (_, d))| d.iter().cloned());
    (noise, digital_signals::join_parts(digital.collect(), rate))
}

/// The times of an event that are in `part`, `None` when none are.
fn cut((start, end): (f64, f64), part: (f64, f64)) -> Option<(f64, f64)> {
    let (start, end) = (start.max(part.0), end.min(part.1));
    (start < end).then_some((start, end))
}

thread_local! {
    /// Per file and channels read.
    static FOUND: RefCell<HashMap<MeasuredChannels, Found>> = RefCell::new(HashMap::new());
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

/// `f` of the scans of `channels` at sample rate `rate`. Reactive.
fn with_found<T>(channels: MeasuredChannels, rate: u32, f: impl FnOnce(&Found) -> T) -> Option<T> {
    version().track();
    FOUND.with(|all| {
        all.borrow()
            .get(&channels)
            .filter(|x| x.rate == rate)
            .map(f)
    })
}

/// True once `part` of `channels` at sample rate `rate` has been scanned.
/// Reactive.
pub fn scanned(channels: MeasuredChannels, rate: u32, part: PartOf) -> bool {
    with_found(channels, rate, |f| f.has(part)).unwrap_or(false)
}

/// The events found in `channels` at sample rate `rate`, once a scan has
/// finished. Reactive.
pub fn events(channels: MeasuredChannels, rate: u32) -> Option<Vec<NoiseEvent>> {
    with_found(channels, rate, |f| f.all.0.clone())
}

/// The square waves and modulated carriers found in `channels` at sample
/// rate `rate`, once a scan has finished. Reactive.
pub fn digital(channels: MeasuredChannels, rate: u32) -> Option<Vec<DigitalEvent>> {
    with_found(channels, rate, |f| f.all.1.clone())
}

/// The stretches where any channel of the file of `channels` at sample rate
/// `rate` was on its low-gain ADC, and the file's channel count, once the
/// scans of all of `channels` (those of `super::combined::scans`) and the
/// low-gain scan have finished. `None` when only parts are scanned. Reactive.
pub fn low_gain(
    state: AppState,
    channels: MeasuredChannels,
    rate: u32,
) -> Option<(u32, Vec<LowGainStretch>)> {
    let asked = super::combined::scans(state, channels.file);
    let all = asked.of_whole() && asked.parts().iter().all(|p| scanned(channels, rate, *p));
    if !all {
        return None;
    }
    let each = crate::low_gain_scan::result(state, channels.file)?;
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
    let (channels, low) = low_gain(state, read, rate).unwrap_or_default();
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
    let Some(each) = crate::low_gain_scan::result(state, file) else {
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

/// Scan the current file, or the parts of it that were analysed, while the
/// Call detection tab shows Birds and bats, unless the channels now chosen
/// have been scanned at its present sample rate.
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
        let asked = super::combined::scans(state, file);
        if asked.parts().is_empty() {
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
        let next = (asked.parts().iter()).find(|p| !scanned(channels, rate, **p));
        if let Some(part) = next {
            scan(state, channels, *part);
            return;
        }
        // After this file's scan, so the two do not read the file at once.
        // Tracked, so a low-gain scan that stopped part-way starts again.
        if asked.of_whole()
            && crate::low_gain_scan::status(state, file) == crate::low_gain_scan::Status::NotStarted
        {
            untrack(|| crate::low_gain_scan::ensure(state, file));
        }
    });
}

fn scan(state: AppState, channels: MeasuredChannels, part: PartOf) {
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
            part,
            |_| {},
            || is_current(state, channels) && same_sound(),
        )
        .await
        .filter(|_| same_sound());
        SCANNING.with(|s| s.borrow_mut().remove(&channels));
        // A file or channels left part-way are scanned again when they are
        // shown again.
        let Some(found) = found else {
            if !same_sound() {
                // Start on the new sound.
                version().update(|v| *v = v.wrapping_add(1));
            }
            return;
        };
        FOUND.with(|f| {
            let mut all = f.borrow_mut();
            all.retain(|c, f| *c != channels || f.rate == rate);
            let of_file = all.entry(channels).or_insert_with(|| Found {
                rate,
                scans: Vec::new(),
                all: Default::default(),
            });
            of_file.add(part, found);
        });
        version().update(|v| *v = v.wrapping_add(1));
    });
}

/// Scan `view` of `source` (at sample rate `rate`) for noise events and
/// digital signals, a piece at a time with the page drawing in between. For a
/// `part`, the events in it, cut at its ends; what is usual in the recording
/// (its noise floor) comes from short pieces all over it, so wind that lasts
/// longer than the part is found too. `progress` gets the share done, 0 to 1.
/// Returns `None` once `alive` is false.
pub async fn scan_view(
    source: &dyn oversample_core::audio::source::AudioSource,
    view: crate::audio::source::ChannelView,
    rate: u32,
    part: PartOf,
    progress: impl Fn(f64),
    alive: impl Fn() -> bool,
) -> Option<Scan> {
    use crate::audio::streaming_source::read_region_ready;
    let mut scanner = NoiseScanner::new(rate);
    let mut digital = DigitalScanner::new(rate);
    let total = source.total_samples();
    let (from, to, usual) = match part {
        None => (0, total, None),
        Some((start, end)) => {
            let mut all_over = NoiseScanner::new(rate);
            for (at, len) in sample_plan(total, rate) {
                let read = read_region_ready(source, view, at, len).await;
                if !alive() {
                    return None;
                }
                for samples in read.unwrap_or_default().chunks(PIECE as usize) {
                    all_over.push(samples);
                    crate::web_util::yield_now().await;
                }
                all_over.gap(1);
            }
            let round = (ROUND_PART_S * f64::from(rate)) as u64;
            let block = digital.block_samples();
            let from = start.saturating_sub(round) / block * block;
            let to = end.saturating_add(round).min(total);
            (from, to, Some(all_over.usual_levels()))
        }
    };
    if from > 0 {
        scanner.gap(from);
        digital.gap(from);
    }
    let mut at = from;
    while at < to {
        let len = PIECE.min(to - at) as usize;
        let read = read_region_ready(source, view, at, len).await;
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
        progress((at - from) as f64 / (to - from) as f64);
        crate::web_util::yield_now().await;
    }
    let mut noise = match &usual {
        Some(usual) => scanner.finish_on(usual),
        None => scanner.finish(),
    };
    let mut digital = digital.finish();
    if let Some(span) = part {
        let part = part_of::secs(span, rate);
        noise.retain_mut(|e| {
            let times = cut((e.start_s, e.end_s), part);
            (e.start_s, e.end_s) = times.unwrap_or_default();
            times.is_some()
        });
        digital.retain_mut(|e| {
            let times = cut((e.start_s, e.end_s), part);
            (e.start_s, e.end_s) = times.unwrap_or_default();
            times.is_some()
        });
    }
    Some((noise, digital))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn part(from: u64, to: u64) -> PartOf {
        Some((from * u64::from(RATE), to * u64::from(RATE)))
    }

    fn wind(start_s: f64, end_s: f64) -> NoiseEvent {
        NoiseEvent {
            kind: NoiseKind::Wind,
            start_s,
            end_s,
            lo_hz: 0.0,
            hi_hz: 1000.0,
            level_db: 20.0,
        }
    }

    #[test]
    fn wind_across_two_parts_is_one_event() {
        let mut found = Found {
            rate: RATE,
            scans: Vec::new(),
            all: Default::default(),
        };
        found.add(
            part(20, 30),
            (vec![wind(20.0, 24.0), wind(26.0, 27.0)], vec![]),
        );
        found.add(part(10, 20), (vec![wind(12.0, 20.0)], vec![]));
        let times: Vec<_> = found.all.0.iter().map(|e| (e.start_s, e.end_s)).collect();
        assert_eq!(times, [(12.0, 24.0), (26.0, 27.0)]);
        assert!(found.has(part(10, 20)) && !found.has(part(10, 30)) && !found.has(None));
        // A scan of the whole recording takes the place of the parts'.
        found.add(None, (vec![wind(12.0, 24.0)], vec![]));
        assert_eq!(found.all.0.len(), 1);
        assert!(found.has(None) && found.has(part(10, 30)));
    }

    #[test]
    fn events_are_cut_at_the_ends_of_the_part() {
        assert_eq!(cut((1.0, 9.0), (2.0, 5.0)), Some((2.0, 5.0)));
        assert_eq!(cut((3.0, 4.0), (2.0, 5.0)), Some((3.0, 4.0)));
        assert_eq!(cut((5.0, 6.0), (2.0, 5.0)), None);
    }
}
