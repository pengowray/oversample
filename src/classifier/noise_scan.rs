//! Low rumble (the detector's wind), handling noise, square waves and
//! modulated carriers in the current file, for Birds and bats
//! (`super::combined`): `oversample_core::dsp::noise_events` and
//! `oversample_core::dsp::digital_signals` run together as one scan
//! ([`Noise`]), while the Call detection tab shows Birds and bats. It reads
//! the whole file or the parts of it that were analysed
//! (`super::combined::scans`), each on its own. Regenerate asks for the same
//! scan, so it reads the file again only when there is no result.
//!
//! In a 32-bit float file that was analysed as a whole, the scan in
//! `crate::low_gain_scan` then finds where each channel was on a dual-ADC
//! recorder's low-gain ADC, which raises the background noise. Data analysis
//! uses the same scan.

use crate::audio::source::ChannelView;
use crate::canvas::overlays::LabelledBox;
use crate::channel_choice::{is_current, measured, MeasuredChannels};
use crate::measure::{self, Ask, Going, Priority};
use crate::part_of::{self, PartOf};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, RightSidebarTab};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::dsp::call_detect::content_top::sample_plan;
use oversample_core::dsp::digital_signals::{self, DigitalEvent, DigitalKind, DigitalScanner};
use oversample_core::dsp::noise_events::{NoiseEvent, NoiseKind, NoiseScanner, UsualLevels};
use oversample_core::erased_sort::SortErased;
use oversample_core::measure::{Block, Next, Pace, Reading, Scan};
use std::rc::Rc;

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
/// longer, see [`Noise`].
const ROUND_PART_S: f64 = 10.0;

/// What one scan found, in time order.
type Found = (Vec<NoiseEvent>, Vec<DigitalEvent>);

/// Samples taken in between two pauses.
const RUN: usize = 1 << 12;

/// Finds noise events and digital signals. For a part, the events in it, cut
/// at its ends; what is usual in the recording (its noise floor) comes from
/// short pieces all over it, so wind that lasts longer than the part is found
/// too.
struct Noise {
    view: ChannelView,
    rate: u32,
    total: u64,
    part: PartOf,
    reads: Reads,
    /// For a part: what the short pieces gave, and what is usual in them.
    all_over: Option<NoiseScanner>,
    usual: Option<UsualLevels>,
    scanner: NoiseScanner,
    digital: DigitalScanner,
}

/// What a scan is reading.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reads {
    Nothing,
    /// The short pieces all over the recording.
    AllOver,
    /// The part, with some sound round it, or the whole recording.
    Part,
}

impl Noise {
    fn new(sound: &Sound, part: PartOf) -> Self {
        let rate = sound.key.rate;
        Self {
            view: sound.key.view,
            rate,
            total: sound.total,
            part,
            reads: Reads::Nothing,
            all_over: part.map(|_| NoiseScanner::new(rate)),
            usual: None,
            scanner: NoiseScanner::new(rate),
            digital: DigitalScanner::new(rate),
        }
    }

    /// The samples read for the part.
    fn span(&self) -> (u64, u64) {
        let Some((start, end)) = self.part else {
            return (0, self.total);
        };
        let round = (ROUND_PART_S * f64::from(self.rate)) as u64;
        let block = self.digital.block_samples();
        let from = start.saturating_sub(round) / block * block;
        (from, end.saturating_add(round).min(self.total))
    }

    fn read(&self, spans: Vec<(u64, u64)>, share: (f64, f64)) -> Option<Next> {
        Some(Next::Read(Reading {
            views: vec![self.view],
            spans,
            share,
        }))
    }
}

impl Scan for Noise {
    const NAME: &'static str = "noise";
    const STAYS: bool = true;
    type Settings = PartOf;
    type Out = Found;

    async fn next(&mut self, _: &impl Pace) -> Option<Next> {
        let (from, to) = self.span();
        // How much of the progress the short pieces take, 30 s at most.
        let pieces = match self.part {
            Some(_) => sample_plan(self.total, self.rate),
            None => Vec::new(),
        };
        let of_pieces: u64 = pieces.iter().map(|(_, len)| *len as u64).sum();
        let before = of_pieces as f64 / (of_pieces + to.saturating_sub(from)).max(1) as f64;
        match self.reads {
            Reads::Nothing if self.all_over.is_some() => {
                self.reads = Reads::AllOver;
                let spans = pieces.iter().map(|&(at, len)| (at, at + len as u64));
                self.read(spans.collect(), (0.0, before))
            }
            Reads::Nothing | Reads::AllOver => {
                self.usual = self.all_over.take().map(|s| s.usual_levels());
                self.reads = Reads::Part;
                if from > 0 {
                    self.scanner.gap(from);
                    self.digital.gap(from);
                }
                self.read(vec![(from, to)], (before, 1.0))
            }
            Reads::Part => Some(Next::Done),
        }
    }

    async fn block(&mut self, block: &Block<'_>, pace: &impl Pace) -> Option<()> {
        let (samples, missing) = block.view(0);
        if self.reads == Reads::AllOver {
            let all_over = self.all_over.as_mut().expect("made for a part");
            for run in samples.chunks(RUN) {
                all_over.push(run);
                pace.rest().await?;
            }
            // The next samples do not follow on from these.
            if block.ends || missing > 0 {
                all_over.gap(1);
            }
            return Some(());
        }
        for run in samples.chunks(RUN) {
            self.scanner.push(run);
            self.digital.push(run);
            pace.rest().await?;
        }
        if missing > 0 {
            self.scanner.gap(missing);
            self.digital.gap(missing);
        }
        Some(())
    }

    fn finish(self) -> Found {
        let mut noise = match &self.usual {
            Some(usual) => self.scanner.finish_on(usual),
            None => self.scanner.finish(),
        };
        let mut digital = self.digital.finish();
        if let Some(span) = self.part {
            let part = part_of::secs(span, self.rate);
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
        (noise, digital)
    }

    fn bytes((noise, digital): &Found) -> usize {
        std::mem::size_of_val(&noise[..]) + std::mem::size_of_val(&digital[..])
    }
}

/// The events of `scans`, with a sound that goes on from one part into the
/// next as one event.
fn joined(scans: &[(PartOf, Rc<Found>)], rate: u32) -> Found {
    let mut noise: Vec<NoiseEvent> = Vec::new();
    for (part, found) in scans {
        let edge = part.map(|p| part_of::secs(p, rate).0);
        for e in &found.0 {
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
    let digital = scans.iter().flat_map(|(_, found)| found.1.iter().cloned());
    (noise, digital_signals::join_parts(digital.collect(), rate))
}

/// The times of an event that are in `part`, `None` when none are.
fn cut((start, end): (f64, f64), part: (f64, f64)) -> Option<(f64, f64)> {
    let (start, end) = (start.max(part.0), end.min(part.1));
    (start < end).then_some((start, end))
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

/// What the scans of `channels` found: of the whole recording, or of each part
/// of it that Birds and bats asked for and that was scanned, in time order.
/// Reactive. Regenerate's scans of other parts are left out.
fn found(state: AppState, channels: MeasuredChannels) -> Vec<(PartOf, Rc<Found>)> {
    let Some(sound) = channels.sound(state) else {
        return Vec::new();
    };
    let asked = super::combined::parts_asked(state, channels);
    let mut all = measure::finished::<Noise>(&sound.id());
    all.retain(|(part, _)| asked.contains(part));
    whole_or_parts(all)
}

/// Of the whole recording alone, when there is one, else the parts in time
/// order.
fn whole_or_parts(mut all: Vec<(PartOf, Rc<Found>)>) -> Vec<(PartOf, Rc<Found>)> {
    if let Some(whole) = all.iter().position(|(part, _)| part.is_none()) {
        return vec![all.swap_remove(whole)];
    }
    all.sort_erased_by_key(|(part, _)| *part);
    all
}

fn has(scans: &[(PartOf, Rc<Found>)], part: PartOf) -> bool {
    scans.iter().any(|(p, _)| p.is_none() || *p == part)
}

/// True once `part` of `channels` has been scanned. Reactive.
pub fn scanned(state: AppState, channels: MeasuredChannels, part: PartOf) -> bool {
    has(&found(state, channels), part)
}

/// The noise events and the digital signals found in `channels`, once a scan
/// has finished. Reactive.
pub fn events(state: AppState, channels: MeasuredChannels) -> Option<Found> {
    let rate = channels.sound(state)?.key.rate;
    let scans = found(state, channels);
    (!scans.is_empty()).then(|| joined(&scans, rate))
}

/// The stretches where any channel of the file of `channels` was on its
/// low-gain ADC, and the file's channel count, once the scans of all of
/// `channels` (those of `super::combined::scans`) and the low-gain scan have
/// finished. `None` when only parts are scanned. Reactive.
pub fn low_gain(state: AppState, channels: MeasuredChannels) -> Option<(u32, Vec<LowGainStretch>)> {
    let asked = super::combined::scans(state, channels.file);
    let all = asked.of_whole() && asked.parts().iter().all(|p| scanned(state, channels, *p));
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

/// The modulated carriers found in `channels`, as start and end in seconds
/// and lowest and highest frequency in Hz. Reactive.
pub fn modulated_bands(state: AppState, channels: MeasuredChannels) -> Vec<(f64, f64, f64, f64)> {
    modulated_of(&events(state, channels).unwrap_or_default().1)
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
    let (channels, low) = low_gain(state, read).unwrap_or_default();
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
    let found = events(state, measured(state, file));
    let (noise, digital) = found.unwrap_or_default();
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
        let channels = measured(state, file);
        let Some(sound) = channels.sound(state) else {
            return;
        };
        let scans = found(state, channels);
        // One part at a time. Reads the results, so this runs again when a
        // scan ends, also one that was stopped.
        if let Some(part) = asked.parts().iter().find(|p| !has(&scans, **p)) {
            if untrack(|| measure::going::<Noise>(&sound.id(), part)) == Going::No {
                scan(state, channels, sound, *part);
            }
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

/// Scan `part` of `channels`, whose sound is `sound`, while they are the
/// channels chosen in the current file. A file or channels left part-way are
/// scanned again when they are shown again.
fn scan(state: AppState, channels: MeasuredChannels, sound: Sound, part: PartOf) {
    let ask = Ask::new(sound.clone(), part, |_| ());
    spawn_local(async move {
        let wanted = || is_current(state, channels);
        let new = || Noise::new(&sound, part);
        let priority = measure::of_tab(state, RightSidebarTab::CallDetection);
        ask.scan(state, priority, &wanted, new).await;
    });
}

/// The noise events and digital signals of `part` of `channels`: those there
/// are, or from a scan. For Regenerate. `progress` gets the share done, 0 to
/// 1. `None` when it is not `wanted` any more or the sound was closed.
pub async fn read(
    state: AppState,
    channels: MeasuredChannels,
    part: PartOf,
    wanted: &dyn Fn() -> bool,
    progress: impl Fn(f64) + 'static,
) -> Option<Rc<Found>> {
    let sound = untrack(|| channels.sound(state))?;
    let ask = Ask::new(sound.clone(), part, progress);
    let new = || Noise::new(&sound, part);
    ask.scan(state, || Priority::Asked, wanted, new).await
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
        let found = |part, noise| (part, Rc::new((noise, vec![])));
        let mut parts = vec![
            found(part(20, 30), vec![wind(20.0, 24.0), wind(26.0, 27.0)]),
            found(part(10, 20), vec![wind(12.0, 20.0)]),
        ];
        let scans = whole_or_parts(parts.clone());
        let (noise, _) = joined(&scans, RATE);
        let times: Vec<_> = noise.iter().map(|e| (e.start_s, e.end_s)).collect();
        assert_eq!(times, [(12.0, 24.0), (26.0, 27.0)]);
        assert!(has(&scans, part(10, 20)));
        assert!(!has(&scans, part(10, 30)) && !has(&scans, None));
        // A scan of the whole recording takes the place of the parts'.
        parts.push(found(None, vec![wind(12.0, 24.0)]));
        let scans = whole_or_parts(parts);
        assert_eq!(joined(&scans, RATE).0.len(), 1);
        assert!(has(&scans, None) && has(&scans, part(10, 30)));
    }

    /// Hiss with a rumble from 15 to 70 s, then a square wave.
    fn recording() -> Vec<f32> {
        let mut x = 0x2545_f491_u32;
        let mut low = 0.0f32;
        (0..80 * RATE as usize)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                let white = x as f32 / u32::MAX as f32 - 0.5;
                low += (white - low) * 0.01;
                let t = i as f32 / RATE as f32;
                let rumble = if (15.0..70.0).contains(&t) { 4.0 } else { 0.0 };
                let on = (74.0..77.0).contains(&t) && i % 48 < 24;
                white * 0.002 + low * rumble + if on { 0.3 } else { 0.0 }
            })
            .collect()
    }

    fn scan_in_blocks_of(samples: &[f32], part: PartOf, len: usize) -> Found {
        let sound = Sound {
            key: crate::pip::focus::SoundKey {
                file: Some(1),
                session: 0,
                rate: RATE,
                view: ChannelView::MonoMix,
            },
            total: samples.len() as u64,
            channels: 1,
            source: None,
            slow: 1,
        };
        let read = |_| samples.to_vec();
        oversample_core::measure::testing::scan_in_blocks(Noise::new(&sound, part), read, len, &[])
    }

    #[test]
    fn what_is_found_does_not_depend_on_the_blocks() {
        let samples = recording();
        for part in [None, part(40, 50), part(60, 76)] {
            let one = scan_in_blocks_of(&samples, part, 1 << 19);
            let same = scan_in_blocks_of(&samples, part, 50_021);
            assert_eq!(same, one, "{part:?}");
        }
        // The whole recording, as the scanners alone find it.
        let (mut noise, mut digital) = (NoiseScanner::new(RATE), DigitalScanner::new(RATE));
        noise.push(&samples);
        digital.push(&samples);
        let whole = scan_in_blocks_of(&samples, None, 1 << 19);
        assert_eq!(whole, (noise.finish(), digital.finish()));
        assert!(!whole.0.is_empty() && !whole.1.is_empty(), "{whole:?}");
        // A rumble that lasts longer than the part is found in it, cut at its
        // ends.
        let (noise, _) = scan_in_blocks_of(&samples, part(40, 50), 1 << 19);
        let times: Vec<_> = noise.iter().map(|e| (e.start_s, e.end_s)).collect();
        assert_eq!(times, [(40.0, 50.0)]);
    }

    #[test]
    fn events_are_cut_at_the_ends_of_the_part() {
        assert_eq!(cut((1.0, 9.0), (2.0, 5.0)), Some((2.0, 5.0)));
        assert_eq!(cut((3.0, 4.0), (2.0, 5.0)), Some((3.0, 4.0)));
        assert_eq!(cut((5.0, 6.0), (2.0, 5.0)), None);
    }
}
