//! Figures and names for bat calls and other short sounds: how long, from
//! which frequency to which, how steep, where it is flattest, which
//! harmonics, and what the shape is called.
//!
//! [`call_detect`](super::call_detect) finds the sounds, [`trace`] follows the
//! frequency of each, [`figures`] reads the numbers off that path, [`shape`]
//! names it, and [`sequence`] measures a row of calls. Measuring never adds,
//! removes, joins or splits a sound, so every list of calls in the app has the
//! same ones. Sounds under the detector's band come from
//! [`pulse_find`](super::pulse_find).

pub mod figures;
pub mod groups;
pub mod sequence;
pub mod shape;
pub mod trace;

use super::call_detect::pieces::{in_order, is_in, DetectedCalls, PARTS};
use super::call_detect::{CallScanParams, DetectedCall, SearchSettings};
use super::pulse_find::{Pulse, PulseBand, Pulses};
use crate::measure::worker::Wire;
use crate::measure::{Cut, Measure, NoPause, Pace, PieceSound, Pieces, Span};
use figures::{measure, of_quiet, Rough};
pub use figures::{CallFigures, Harmonic, PathPoint, Place, Sweep};
use serde::{Deserialize, Serialize};
pub use shape::Shape;
use std::sync::Arc;

/// A sound under the detector's band that is less than this over the noise
/// beside it is left out, dB. The detector has a threshold of its own.
const LEAST_LOW_DB: f32 = 15.0;
/// Lower sounds are looked for in a band at least this wide, Hz.
const LEAST_LOW_HZ: f32 = 1_000.0;
/// A low sound that reaches this near to the detector's band is the lower end
/// of a sound that the detector has found, Hz.
const NEAR_BAND_HZ: f32 = 1_000.0;

/// What the calls of a part depend on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallSettings {
    pub search: SearchSettings,
    /// Where sounds under the detector's band are looked for.
    pub low: Option<PulseBand>,
}

impl CallSettings {
    /// `seen`: the frequencies on screen. Under the detector's band only those
    /// are searched.
    pub fn new(search: SearchSettings, seen: PulseBand, rate: u32) -> Self {
        let band = search.params().band_hz(rate as f32);
        let low = PulseBand {
            lo_hz: seen.lo_hz,
            hi_hz: band.map_or(seen.hi_hz, |(lo, _)| seen.hi_hz.min(lo)),
        };
        Self {
            search,
            low: (low.hi_hz - low.lo_hz >= LEAST_LOW_HZ).then_some(low),
        }
    }

    /// The lowest and highest frequency searched, Hz.
    pub fn range_hz(&self, rate: u32) -> Option<(f32, f32)> {
        let band = self.search.params().band_hz(rate as f32);
        let low = self.low.map(|l| (l.lo_hz, l.hi_hz));
        match (low, band) {
            (Some(l), Some(b)) => Some((l.0, b.1)),
            (one, other) => one.or(other),
        }
    }
}

/// Which of the sounds found in a part are wanted.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Which {
    /// Only with their peak in these frequencies, Hz.
    pub within: Option<(f64, f64)>,
    /// Also those that are probably no bat calls and no echoes of one. Without
    /// any bat call they are all there is, and always wanted.
    pub others: bool,
}

/// The calls of a part, in time order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Calls {
    pub calls: Vec<CallFigures>,
    /// How many sounds are probably no bat calls and no echoes of one.
    pub others: usize,
    /// They are in `calls`.
    pub with_others: bool,
}

/// A detected sound, with the samples it is at. They tell whether two pieces
/// have the same one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Detected {
    at: (u64, u64),
    figures: CallFigures,
}

/// The sounds of a piece.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CallPiece {
    detected: Vec<Detected>,
    /// Those under the detector's band.
    low: Vec<CallFigures>,
}

/// The calls of a part, found and measured.
pub struct CallsOfPart;

impl CallsOfPart {
    /// All sounds of `pieces` that are in the samples `start..end`, each once:
    /// the detected ones, then the lower ones.
    fn of(
        pieces: &[(Span, Arc<CallPiece>)],
        (start, end): (u64, u64),
        rate: u32,
    ) -> impl Iterator<Item = &CallFigures> {
        let secs = |at: u64| at as f64 / f64::from(rate);
        let (from, to) = (secs(start), secs(end));
        let detected = in_order(pieces, searched(rate), |p| &p.detected, |d| d.at);
        detected
            .filter(move |d| is_in(d.at, start, end))
            .map(|d| &d.figures)
            .chain(
                pieces
                    .iter()
                    .flat_map(|(_, p)| &p.low)
                    .filter(move |c| c.end_s > from && c.start_s < to),
            )
    }

    /// All sounds of `pieces`, each once. `rate`: the sound's sample rate.
    pub fn all(pieces: &[(Span, Arc<CallPiece>)], rate: u32) -> impl Iterator<Item = &CallFigures> {
        Self::of(pieces, (0, u64::MAX), rate)
    }
}

impl Measure for CallsOfPart {
    const NAME: &'static str = "calls of part";
    const WIRE: Option<Wire<Self>> = Some(Wire::long());
    type Settings = CallSettings;
    type Join = Which;
    type Piece = CallPiece;
    type Out = Calls;

    /// A piece is a part of one of the detector's, so that the figures of a
    /// short selection don't wait for those of 8 s. Each reads all that the detector needs for the piece of
    /// [`DetectedCalls`] around it, so the calls are the same ones.
    fn cut(settings: &CallSettings, rate: u32, total: u64) -> Cut {
        let whole = DetectedCalls::cut(&settings.search, rate, total);
        let len = whole.len / PARTS;
        Cut {
            len,
            lead: whole.lead + whole.len - len,
            trail: whole.trail + whole.len - len,
            edges: whole.edges,
        }
    }

    async fn piece(
        settings: &CallSettings,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<CallPiece> {
        let whole = DetectedCalls::cut(&settings.search, sound.rate, sound.total);
        let own = sound.span;
        let around = whole.plan(own.start, own.end, sound.total);
        let found = match around.first() {
            Some(&span) => {
                let part = part_of(sound, span);
                let part = PieceSound {
                    span,
                    views: &part,
                    ..*sound
                };
                DetectedCalls::piece(&settings.search, &part, pace).await?
            }
            None => Vec::new(),
        };
        let rate = f64::from(sound.rate);
        let first_s = sound.span.from as f64 / rate;
        let samples = &sound.views[0];
        let band = settings.search.params().band_hz(sound.rate as f32);
        let band = band.map_or((0.0, 0.0), |(lo, hi)| (f64::from(lo), f64::from(hi)));
        let mut detected = Vec::with_capacity(found.len());
        for (i, c) in found.iter().enumerate() {
            let at = (c.event.start_sample, c.event.end_sample);
            if !is_in(at, own.start, own.end) {
                continue;
            }
            pace.rest().await?;
            let beside = (i.checked_sub(1).map(|i| &found[i]), found.get(i + 1));
            if let Some(figures) = c.quiet.then(|| of_quiet(c)).flatten() {
                detected.push(Detected { at, figures });
                continue;
            }
            let rough = rough_of_call(c, beside, first_s, band, rate);
            let measured = measure(samples, sound.rate, first_s, &rough);
            detected.push(Detected {
                at,
                figures: match measured {
                    Some(figures) => CallFigures {
                        kind: Some(c.kind),
                        ..figures
                    },
                    None => unmeasured(c),
                },
            });
        }
        let low = match settings.low {
            Some(band) => lower(band, &found, sound, pace).await?,
            None => Vec::new(),
        };
        Some(CallPiece { detected, low })
    }

    fn bytes(piece: &CallPiece) -> usize {
        let detected = piece.detected.iter().map(|d| &d.figures);
        detected.chain(&piece.low).map(CallFigures::bytes).sum()
    }

    fn join(_: &CallSettings, which: &Which, pieces: &Pieces<'_, CallPiece>) -> Calls {
        let in_band = |c: &&CallFigures| {
            let hz = f64::from(c.peak_hz);
            which.within.is_none_or(|(lo, hi)| (lo..=hi).contains(&hz))
        };
        let all: Vec<&CallFigures> =
            Self::of(pieces.pieces, (pieces.start, pieces.end), pieces.rate)
                .filter(in_band)
                .collect();
        let others = all.iter().filter(|c| c.is_other()).count();
        let with_others = which.others || !all.iter().any(|c| c.is_bat_call());
        let mut calls: Vec<CallFigures> = all
            .into_iter()
            .filter(|c| with_others || !c.is_other())
            .cloned()
            .collect();
        calls.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
        Calls {
            calls,
            others,
            with_others,
        }
    }
}

/// Samples that the detector searches in one go. They depend on the rate alone.
fn searched(rate: u32) -> u64 {
    let any = SearchSettings::new(&CallScanParams::default());
    DetectedCalls::cut(&any, rate, 0).len
}

/// The samples of `span`, which are all in `sound`.
fn part_of(sound: &PieceSound<'_>, span: Span) -> [Vec<f32>; 1] {
    let at = |sample: u64| (sample - sound.span.from) as usize;
    [sound.views[0][at(span.from)..at(span.to)].to_vec()]
}

/// The frequency is not clear this near to a gap in a call either, seconds.
const GAP_EDGE_S: f64 = 0.000_3;
/// The column that a sound starts or ends in has sound from about this far on
/// each side.
const COLUMN_BLUR_S: f64 = 0.000_5;

/// `first_s`: time of the first sample that there is.
fn rough_of_call(
    c: &DetectedCall,
    (before, after): (Option<&DetectedCall>, Option<&DetectedCall>),
    first_s: f64,
    band: (f64, f64),
    rate: f64,
) -> Rough {
    // Half way to the sounds beside it.
    let half = |a: f64, b: f64| (a + b) / 2.0 - first_s;
    let gaps = c.gaps.iter();
    Rough {
        start_s: c.start_s - first_s,
        end_s: c.end_s - first_s,
        lo_hz: f64::from(c.event.min_freq_hz),
        hi_hz: f64::from(c.event.max_freq_hz),
        free: (
            before.map_or(0.0, |b| half(b.end_s, c.start_s)),
            after.map_or(f64::MAX, |a| half(c.end_s, a.start_s) + COLUMN_BLUR_S),
        ),
        band: (band.0, band.1.min(rate / 2.0 - 500.0)),
        gaps: gaps
            .map(|g| (g.0 - first_s - GAP_EDGE_S, g.1 - first_s + GAP_EDGE_S))
            .collect(),
    }
}

/// A sound whose path could not be followed has what the detector knows.
fn unmeasured(c: &DetectedCall) -> CallFigures {
    CallFigures {
        kind: Some(c.kind),
        start_s: c.start_s,
        end_s: c.end_s,
        shape: Shape::Unclear,
        peak_hz: c.event.peak_freq_hz,
        lo_hz: c.event.min_freq_hz,
        hi_hz: c.event.max_freq_hz,
        loudest_at_s: ((c.end_s - c.start_s) / 2.0) as f32,
        level_db: None,
        over_noise_db: c.event.peak_db_above_floor,
        ends_in_noise: true,
        sweep: None,
        quiet: false,
    }
}

/// The sounds in `band`, under the detector's, without the lower ends of those
/// that it has found.
async fn lower(
    band: PulseBand,
    found: &[DetectedCall],
    sound: &PieceSound<'_>,
    pace: &impl Pace,
) -> Option<Vec<CallFigures>> {
    let cut = Pulses::cut(&band, sound.rate, sound.total);
    let Span { start, end, .. } = sound.span;
    let span = Span {
        from: start.saturating_sub(cut.lead).max(sound.span.from),
        to: (end + cut.trail).min(sound.span.to),
        ..sound.span
    };
    let views = part_of(sound, span);
    let part = PieceSound {
        span,
        views: &views,
        ..*sound
    };
    let pulses = Pulses::piece(&band, &part, pace).await?;
    let rate = f64::from(sound.rate);
    let first_s = span.from as f64 / rate;
    let is_found = |p: &Pulse| {
        p.hi_hz > band.hi_hz - NEAR_BAND_HZ
            && found
                .iter()
                .any(|c| c.start_s < p.end_s && c.end_s > p.start_s)
    };
    let mut out = Vec::new();
    for (i, p) in pulses.iter().enumerate() {
        pace.rest().await?;
        if is_found(p) {
            continue;
        }
        let beside = (i.checked_sub(1).map(|i| &pulses[i]), pulses.get(i + 1));
        let rough = rough_of_pulse(p, beside, first_s, &band, rate);
        let measured = measure(&views[0], sound.rate, first_s, &rough);
        out.extend(measured.filter(|c| c.over_noise_db >= LEAST_LOW_DB));
    }
    Some(out)
}

fn rough_of_pulse(
    p: &Pulse,
    (before, after): (Option<&Pulse>, Option<&Pulse>),
    first_s: f64,
    band: &PulseBand,
    rate: f64,
) -> Rough {
    let half = |a: f64, b: f64| (a + b) / 2.0 - first_s;
    Rough {
        start_s: p.start_s - first_s,
        end_s: p.end_s - first_s,
        lo_hz: f64::from(p.lo_hz),
        hi_hz: f64::from(p.hi_hz),
        free: (
            before.map_or(0.0, |b| half(b.end_s, p.start_s)),
            after.map_or(f64::MAX, |a| half(p.end_s, a.start_s) + COLUMN_BLUR_S),
        ),
        band: (
            f64::from(band.lo_hz),
            f64::from(band.hi_hz).min(rate / 2.0 - 500.0),
        ),
        gaps: Vec::new(),
    }
}

/// The one sound that the user has marked, whether or not the finder would
/// take it for a pulse. The part is the sound's time.
pub struct MarkedSound;

impl Measure for MarkedSound {
    const NAME: &'static str = "marked sound";
    type Settings = PulseBand;
    type Join = ();
    type Piece = Option<CallFigures>;
    type Out = Option<CallFigures>;

    fn cut(_: &PulseBand, _rate: u32, total: u64) -> Cut {
        // All in one piece.
        Cut::exact(total.max(1))
    }

    async fn piece(
        band: &PulseBand,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<Option<CallFigures>> {
        pace.rest().await?;
        let rate = f64::from(sound.rate);
        let own = sound.own(0);
        let first_s = sound.span.start as f64 / rate;
        let length = own.len() as f64 / rate;
        let edge = (length * 0.2).min(0.002);
        let rough = Rough {
            start_s: edge,
            end_s: length - edge,
            lo_hz: f64::from(band.lo_hz),
            hi_hz: f64::from(band.hi_hz),
            free: (0.0, length),
            band: (f64::from(band.lo_hz), f64::from(band.hi_hz)),
            gaps: Vec::new(),
        };
        Some(measure(own, sound.rate, first_s, &rough))
    }

    fn bytes(piece: &Option<CallFigures>) -> usize {
        piece.as_ref().map_or(0, CallFigures::bytes)
    }

    fn join(
        _: &PulseBand,
        _: &(),
        pieces: &Pieces<'_, Option<CallFigures>>,
    ) -> Option<CallFigures> {
        pieces.pieces.first().and_then(|(_, p)| (**p).clone())
    }
}

/// All sounds of `samples`, for tests and tools outside the app.
pub fn calls_in(samples: Vec<f32>, rate: u32, settings: &CallSettings) -> Vec<CallFigures> {
    let total = samples.len() as u64;
    let views = [samples];
    let mut pieces = Vec::new();
    for span in CallsOfPart::cut(settings, rate, total).plan(0, total, total) {
        let read = [views[0][span.from as usize..span.to as usize].to_vec()];
        let sound = PieceSound {
            rate,
            total,
            span,
            alone: false,
            views: &read,
        };
        let piece = crate::measure::finish(CallsOfPart::piece(settings, &sound, &NoPause));
        pieces.push((span, Arc::new(piece.unwrap_or_default())));
    }
    let all = Which {
        within: None,
        others: true,
    };
    let pieces = Pieces {
        rate,
        total,
        start: 0,
        end: total,
        pieces: &pieces,
    };
    CallsOfPart::join(settings, &all, &pieces).calls
}

#[cfg(test)]
mod tests;
