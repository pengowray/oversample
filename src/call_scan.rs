//! One run of the in-built call detector over a file or a part of it
//! ([`Calls`], a scan of `crate::measure`): for the Call detection tab's search
//! and for Regenerate of a kept set. The results of the newest runs are kept,
//! so going back to a recording or to earlier settings needs no new run.

use crate::channel_choice::MeasuredChannels;
use crate::dsp::call_detect::content_top::{self, ContentTopEstimator};
use crate::dsp::call_detect::{
    CallScanParams, CallScanner, ContourPoint, DetectedCall, TrainParams,
};
use crate::measure::{self, Ask, Priority};
use crate::part_of::{PartOf, Span};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::audio::source::ChannelView;
use oversample_core::erased_sort::SortErased;
use oversample_core::measure::{Block, Next, Pace, Reading, Scan};
use std::rc::Rc;
use std::sync::Arc;

/// Samples searched between two pauses.
const RUN: usize = 1 << 12;
/// A search of a part starts this long before it, for the noise floor and the
/// calls that the first ones in it are compared with.
const BEFORE_SECS: f64 = 3.0;
/// It goes on this long after the part, for the call that a last one in it is
/// compared with (0.6 s at most) and the end of that call.
const AFTER_SECS: f64 = 1.0;

/// What the Call detection tab's detections are of.
#[derive(Clone, Debug, PartialEq)]
pub struct Search {
    pub channels: MeasuredChannels,
    /// Train settings are left at their defaults here: changing them
    /// regroups without a new search.
    pub params: CallScanParams,
    /// The parts searched, each on its own: `[None]` is the whole file.
    pub parts: Vec<PartOf>,
}

/// What a run found.
#[derive(Clone)]
pub struct Found {
    pub calls: Arc<Vec<DetectedCall>>,
    /// The band searched, in Hz; `None` when the settings leave no band.
    pub band_hz: Option<(f32, f32)>,
    /// The highest frequency a lossy file holds, when it was measured.
    pub content_top_hz: Option<f32>,
}

/// What a run depends on besides the sound.
#[derive(Clone, PartialEq)]
struct How {
    /// Train settings are at their defaults, as in [`Search`].
    params: CallScanParams,
    part: PartOf,
}

/// `params` with the train settings left out: they change nothing in what a
/// run finds.
pub fn without_trains(params: &CallScanParams) -> CallScanParams {
    CallScanParams {
        trains: TrainParams::default(),
        ..params.clone()
    }
}

/// One run of the detector. For a part, the calls that are at least partly in
/// it. A lossy file holds nothing above its encoder's cutoff, and the few
/// frames that do get through read as calls, so the cutoff is looked for first
/// and only the frequencies below it are searched.
struct Calls {
    view: ChannelView,
    rate: u32,
    total: u64,
    lossy: bool,
    params: CallScanParams,
    part: PartOf,
    content_top_hz: Option<f32>,
    step: Step,
}

/// What a run is doing.
enum Step {
    Nothing,
    /// Reading short pieces from all over the file for its encoder's cutoff.
    Cutoff(ContentTopEstimator),
    /// Searching the part, with some sound round it, or the whole file.
    Search(Box<CallScanner>),
}

/// The share of the progress that looking for the cutoff takes.
const CUTOFF_SHARE: f64 = 0.02;

impl Calls {
    fn new(sound: &Sound, lossy: bool, how: How) -> Self {
        Self {
            view: sound.key.view,
            rate: sound.key.rate,
            total: sound.total,
            lossy,
            params: how.params,
            part: how.part,
            content_top_hz: None,
            step: Step::Nothing,
        }
    }

    /// The samples read for the part. `hop`: samples between two columns.
    fn span(&self, hop: u64) -> (u64, u64) {
        let Some((start, end)) = self.part else {
            return (0, self.total);
        };
        let secs = |s: f64| (s * f64::from(self.rate)) as u64;
        // On the columns that a search of the whole file has.
        let from = start.saturating_sub(secs(BEFORE_SECS)) / hop * hop;
        (from, end.saturating_add(secs(AFTER_SECS)).min(self.total))
    }

    fn read(&self, spans: Vec<(u64, u64)>, share: (f64, f64)) -> Option<Next> {
        Some(Next::Read(Reading {
            views: vec![self.view],
            spans,
            share,
        }))
    }
}

impl Scan for Calls {
    const NAME: &'static str = "bat calls";
    /// A long recording's calls take megabytes.
    const STAYS: bool = false;
    type Settings = How;
    type Out = Found;

    async fn next(&mut self, _: &impl Pace) -> Option<Next> {
        let before = match &self.step {
            Step::Search(_) => return Some(Next::Done),
            Step::Nothing if self.lossy && self.params.band_hz(self.rate as f32).is_some() => {
                self.step = Step::Cutoff(ContentTopEstimator::new(self.rate));
                let pieces = content_top::sample_plan(self.total, self.rate).into_iter();
                let spans = pieces.map(|(at, len)| (at, at + len as u64));
                return self.read(spans.collect(), (0.0, CUTOFF_SHARE));
            }
            Step::Nothing => 0.0,
            Step::Cutoff(estimator) => {
                self.content_top_hz = estimator.finish();
                if let Some(top) = self.content_top_hz {
                    let hi = self.params.band_hi_hz;
                    self.params.band_hi_hz = Some(hi.map_or(top, |hi| hi.min(top)));
                }
                CUTOFF_SHARE
            }
        };
        let mut scanner = CallScanner::new(self.rate, &self.params);
        let (from, to) = self.span(scanner.frame().hop as u64);
        let has_band = scanner.band_hz().is_some();
        if has_band && from > 0 {
            scanner.gap(from);
        }
        self.step = Step::Search(Box::new(scanner));
        match has_band {
            true => self.read(vec![(from, to)], (before, 1.0)),
            false => Some(Next::Done),
        }
    }

    async fn block(&mut self, block: &Block<'_>, pace: &impl Pace) -> Option<()> {
        let (samples, missing) = block.view(0);
        for run in samples.chunks(RUN) {
            match &mut self.step {
                Step::Search(scanner) => scanner.push(run),
                Step::Cutoff(estimator) => estimator.push(run),
                Step::Nothing => {}
            }
            pace.rest().await?;
        }
        match &mut self.step {
            // Later calls keep their times.
            Step::Search(scanner) if missing > 0 => scanner.gap(missing),
            Step::Cutoff(estimator) if missing > 0 || block.ends => estimator.begin_piece(),
            _ => {}
        }
        Some(())
    }

    fn finish(self) -> Found {
        let Step::Search(scanner) = self.step else {
            unreachable!("the reading ends with a search");
        };
        let band_hz = scanner.band_hz();
        let mut calls = scanner.finish().calls;
        if let Some((start, end)) = self.part {
            calls.retain(|c| c.event.start_sample < end && c.event.end_sample > start);
        }
        Found {
            calls: Arc::new(calls),
            band_hz,
            content_top_hz: self.content_top_hz,
        }
    }

    fn bytes(out: &Found) -> usize {
        let contours = out.calls.iter().map(|c| c.contour.capacity());
        let points = contours.sum::<usize>() * std::mem::size_of::<ContourPoint>();
        std::mem::size_of_val(&out.calls[..]) + points
    }
}

/// The calls in `part` of `channels` with `params`: those there are, or from
/// a run. `progress` gets the share done, 0 to 1. `None` when it is not
/// `wanted` any more or the sound was closed.
pub async fn read(
    state: AppState,
    channels: MeasuredChannels,
    (params, part): (&CallScanParams, PartOf),
    priority: impl Fn() -> Priority + 'static,
    wanted: &dyn Fn() -> bool,
    progress: impl Fn(f64) + 'static,
) -> Option<Rc<Found>> {
    let sound = untrack(|| channels.sound(state))?;
    let lossy = state.library.files().with_untracked(|files| {
        let file = files.iter().find(|f| f.id == channels.file);
        file.is_some_and(|f| f.audio.metadata.pcm_bits().is_none())
    });
    let how = how(params, part);
    let ask = Ask::new(sound.clone(), how.clone(), progress);
    let new = || Calls::new(&sound, lossy, how);
    ask.scan(state, priority, wanted, new).await
}

fn how(params: &CallScanParams, part: PartOf) -> How {
    let params = without_trains(params);
    How { params, part }
}

/// True when [`read`] has nothing to search.
pub fn is_found(
    state: AppState,
    channels: MeasuredChannels,
    (params, part): (&CallScanParams, PartOf),
) -> bool {
    let sound = untrack(|| channels.sound(state));
    sound.is_some_and(|s| untrack(|| measure::look::<Calls>(&s.id(), &how(params, part)).finished))
}

/// The calls of searches of `parts`, in time order. A call across the edge of
/// two parts was found in both: it is taken from the one it starts in.
pub fn joined<'a>(
    parts: impl IntoIterator<Item = (Span, &'a [DetectedCall])>,
) -> Vec<DetectedCall> {
    let parts: Vec<_> = parts.into_iter().collect();
    let mut out: Vec<DetectedCall> = Vec::new();
    for (i, (_, calls)) in parts.iter().enumerate() {
        out.extend(
            calls
                .iter()
                .filter(|c| {
                    let at = c.event.start_sample;
                    let mut others = parts.iter().enumerate().filter(|(j, _)| *j != i);
                    !others.any(|(_, ((a, b), _))| (*a..*b).contains(&at))
                })
                .cloned(),
        );
    }
    out.sort_erased_by_key(|c| c.event.start_sample);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::{CallEvent, CallKind};

    const RATE: u64 = 250_000;

    fn call(at_ms: u64) -> DetectedCall {
        let start = at_ms * RATE / 1000;
        let end = start + RATE / 100;
        DetectedCall {
            event: CallEvent {
                start_sample: start,
                end_sample: end,
                peak_freq_hz: 45_000.0,
                peak_db_above_floor: 30.0,
                audible_db_above_floor: 0.0,
                min_freq_hz: 40_000.0,
                max_freq_hz: 50_000.0,
            },
            start_s: start as f64 / RATE as f64,
            end_s: end as f64 / RATE as f64,
            kind: CallKind::Bat,
            contour: Vec::new(),
            steady_s: 0.0,
            gaps: Vec::new(),
        }
    }

    /// Sweeps from 60 to 40 kHz of 5 ms, ten a second, in faint hiss.
    fn recording(secs: u64) -> Vec<f32> {
        let mut x = 0x2545_f491_u32;
        (0..secs * RATE)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                let hiss = (x as f32 / u32::MAX as f32 - 0.5) * 0.002;
                let t = (i % (RATE / 10)) as f64 / RATE as f64;
                let phase = std::f64::consts::TAU * (60_000.0 * t - 2_000_000.0 * t * t);
                let on = t < 0.005;
                hiss + if on { 0.2 * phase.sin() as f32 } else { 0.0 }
            })
            .collect()
    }

    fn run(samples: &[f32], (lossy, part): (bool, PartOf), len: usize) -> Found {
        let sound = Sound {
            key: crate::pip::focus::SoundKey {
                file: Some(1),
                session: 0,
                rate: RATE as u32,
                view: ChannelView::MonoMix,
            },
            total: samples.len() as u64,
            channels: 1,
            source: None,
            slow: 1,
        };
        let scan = Calls::new(&sound, lossy, how(&CallScanParams::default(), part));
        let read = |_| samples.to_vec();
        oversample_core::measure::testing::scan_in_blocks(scan, read, len, &[])
    }

    #[test]
    fn what_is_found_does_not_depend_on_the_blocks() {
        let samples = recording(7);
        let part = Some((4 * RATE, 6 * RATE));
        for what in [(false, None), (true, None), (false, part), (true, part)] {
            let one = run(&samples, what, 1 << 19);
            assert!(one.calls.len() >= 19, "{what:?}: {}", one.calls.len());
            let same = run(&samples, what, 50_021);
            assert_eq!(same.calls, one.calls, "{what:?}");
            assert_eq!(same.band_hz, one.band_hz);
        }
        // The whole recording, as the scanner alone finds it, and the part's
        // calls as they are in the whole.
        let mut scanner = CallScanner::new(RATE as u32, &how(&Default::default(), None).params);
        scanner.push(&samples);
        let whole = scanner.finish().calls;
        assert_eq!(*run(&samples, (false, None), 1 << 19).calls, whole);
        let in_part = |c: &&DetectedCall| c.start_s >= 4.0 && c.end_s <= 6.0;
        let times = |calls: &[DetectedCall]| {
            let found = calls.iter().filter(in_part);
            found.map(|c| c.event.start_sample).collect::<Vec<_>>()
        };
        assert_eq!(
            times(&run(&samples, (false, part), 1 << 19).calls),
            times(&whole)
        );
    }

    /// The call from 1.995 to 2.005 s is in both parts.
    #[test]
    fn a_call_across_two_parts_is_there_once() {
        let first = [call(1500), call(1995)];
        let second = [call(1995), call(2500)];
        let parts = [
            ((2 * RATE, 3 * RATE), &second[..]),
            ((RATE, 2 * RATE), &first[..]),
        ];
        let starts: Vec<f64> = joined(parts).iter().map(|c| c.start_s).collect();
        assert_eq!(starts, [1.5, 1.995, 2.5]);
        // Alone, the second part keeps it.
        let starts: Vec<f64> = joined(parts.into_iter().take(1))
            .iter()
            .map(|c| c.start_s)
            .collect();
        assert_eq!(starts, [1.995, 2.5]);
    }
}
