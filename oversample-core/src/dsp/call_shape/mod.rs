//! Figures and names for bat calls and other short sounds: how long, from
//! which frequency to which, how steep, where it is flattest, which
//! harmonics, and what the shape is called.
//!
//! [`pulse_find`](super::pulse_find) finds the sounds, [`trace`] follows the
//! frequency of each, [`figures`] reads the numbers off that path, [`shape`]
//! names it, and [`sequence`] measures a row of calls.

pub mod figures;
pub mod sequence;
pub mod shape;
pub mod trace;

use super::pulse_find::{Pulse, PulseBand, Pulses};
use crate::measure::worker::Wire;
use crate::measure::{Cut, Measure, NoPause, Pace, PieceSound, Pieces};
use figures::{measure, Rough};
pub use figures::{CallFigures, Harmonic, PathPoint, Place, Sweep};
pub use shape::Shape;

/// A sound less than this over the noise beside it is faint, dB. Noise hides
/// so much of it that its length and name say little, and noise itself has
/// short moments up to about here.
pub const FAINT_DB: f32 = 15.0;

/// Which of the sounds found in a part are wanted.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Which {
    /// Only with their peak in these frequencies, Hz.
    pub within: Option<(f64, f64)>,
    /// Those under [`FAINT_DB`] too.
    pub faint: bool,
}

/// The calls of a part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Calls {
    pub calls: Vec<CallFigures>,
    /// How many sounds are faint. They are in `calls` only when wanted.
    pub faint: usize,
}

/// The calls of a part, found and measured.
pub struct CallsOfPart;

impl Measure for CallsOfPart {
    const NAME: &'static str = "calls of part";
    const WIRE: Option<Wire<Self>> = Some(Wire::long());
    /// Where the finder looks.
    type Settings = PulseBand;
    type Join = Which;
    type Piece = Vec<CallFigures>;
    type Out = Calls;

    fn cut(band: &PulseBand, rate: u32, total: u64) -> Cut {
        Pulses::cut(band, rate, total)
    }

    async fn piece(
        band: &PulseBand,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<Vec<CallFigures>> {
        let pulses = Pulses::piece(band, sound, pace).await?;
        let rate = f64::from(sound.rate);
        let first_s = sound.span.from as f64 / rate;
        let mut out = Vec::with_capacity(pulses.len());
        for (i, p) in pulses.iter().enumerate() {
            pace.rest().await?;
            let before = i.checked_sub(1).map(|i| &pulses[i]);
            let rough = rough(p, before, pulses.get(i + 1), first_s, band, rate);
            out.extend(measure(&sound.views[0], sound.rate, first_s, &rough));
        }
        Some(out)
    }

    fn bytes(piece: &Vec<CallFigures>) -> usize {
        piece.iter().map(CallFigures::bytes).sum()
    }

    fn join(_: &PulseBand, which: &Which, pieces: &Pieces<'_, Vec<CallFigures>>) -> Calls {
        let (from, to) = pieces.secs();
        let in_band = |c: &CallFigures| {
            let hz = f64::from(c.peak_hz);
            which.within.is_none_or(|(lo, hi)| (lo..=hi).contains(&hz))
        };
        let mut calls: Vec<CallFigures> = pieces
            .pieces
            .iter()
            .flat_map(|(_, p)| p.iter())
            .filter(|c| c.end_s > from && c.start_s < to)
            .filter(|c| in_band(c))
            .cloned()
            .collect();
        let faint = calls.iter().filter(|c| c.is_faint()).count();
        if !which.faint {
            calls.retain(|c| !c.is_faint());
        }
        Calls { calls, faint }
    }
}

/// The column of [`pulse_find`](super::pulse_find) that a pulse starts or
/// ends in has sound from this far on each side.
const FINDER_BLUR_S: f64 = 0.001;

fn rough(
    p: &Pulse,
    before: Option<&Pulse>,
    after: Option<&Pulse>,
    first_s: f64,
    band: &PulseBand,
    rate: f64,
) -> Rough {
    // Half way to the sounds beside it.
    let half = |a: f64, b: f64| (a + b) / 2.0 - first_s;
    Rough {
        start_s: p.start_s - first_s,
        end_s: p.end_s - first_s,
        lo_hz: f64::from(p.lo_hz),
        hi_hz: f64::from(p.hi_hz),
        free: (
            before.map_or(0.0, |b| half(b.end_s, p.start_s)),
            after.map_or(f64::MAX, |a| half(p.end_s, a.start_s) + FINDER_BLUR_S / 2.0),
        ),
        band: (
            f64::from(band.lo_hz),
            f64::from(band.hi_hz).min(rate / 2.0 - 500.0),
        ),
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

/// All calls of `samples`, faint ones too, for tests and tools outside the app.
pub fn calls_in(samples: Vec<f32>, rate: u32, band: PulseBand) -> Vec<CallFigures> {
    let total = samples.len() as u64;
    let views = [samples];
    let mut pieces = Vec::new();
    for span in CallsOfPart::cut(&band, rate, total).plan(0, total, total) {
        let read = [views[0][span.from as usize..span.to as usize].to_vec()];
        let sound = PieceSound {
            rate,
            total,
            span,
            alone: false,
            views: &read,
        };
        let piece = crate::measure::finish(CallsOfPart::piece(&band, &sound, &NoPause));
        pieces.push((span, std::sync::Arc::new(piece.unwrap_or_default())));
    }
    CallsOfPart::join(
        &band,
        &Which {
            within: None,
            faint: true,
        },
        &Pieces {
            rate,
            total,
            start: 0,
            end: total,
            pieces: &pieces,
        },
    )
    .calls
}

#[cfg(test)]
mod tests;
