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
        let call = |p: &Found, before: Option<&Pulse>, after: Option<&Pulse>| {
            let mut rough = rough(&p.pulse, before, after, first_s, band, rate);
            let gaps = p.gaps.iter();
            rough.gaps = gaps.map(|g| (g.0 - first_s, g.1 - first_s)).collect();
            measure(&sound.views[0], sound.rate, first_s, &rough)
        };
        let mut out: Vec<(Found, CallFigures)> = Vec::with_capacity(pulses.len());
        let mut before: Option<Pulse> = None;
        for (i, p) in pulses.iter().enumerate() {
            pace.rest().await?;
            let after = pulses.get(i + 1);
            let found = Found::new(*p);
            let own = call(&found, before.as_ref(), after);
            before = Some(*p);
            let Some(own) = own else { continue };
            if let Some((first, figures)) = out.last().filter(|(_, c)| goes_on(c, &own)) {
                let whole = first.with(p, (figures.end_s, own.start_s));
                let earlier = out.len().checked_sub(2).map(|i| out[i].0.pulse);
                pace.rest().await?;
                // An echo that overlaps the call ends it earlier. Then the
                // rest is echo.
                let least_ms = figures.length_ms().max(own.length_ms()) * 0.9;
                let latest_s = figures.start_s + 0.002;
                let all = call(&whole, earlier.as_ref(), after);
                if let Some(all) = all.filter(|c| c.start_s < latest_s && c.length_ms() > least_ms)
                {
                    out.pop();
                    out.push((whole, all));
                    continue;
                }
            }
            out.push((found, own));
        }
        Some(out.into_iter().map(|(_, c)| c).collect())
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

/// The longest gap that an echo makes in a call, seconds. Calls of a feeding
/// buzz are further apart.
const ECHO_GAP_S: f64 = 0.003_5;
/// How much the frequency can differ on the two sides of it.
const ECHO_GAP_SHARE: f32 = 0.03;
/// The frequency is not clear this near to a gap either, seconds.
const GAP_EDGE_S: f64 = 0.000_3;

/// Whether `b` is the rest of the call `a`: an echo that cancels a call for a
/// moment leaves a gap, and the same frequency goes on after it. A new call
/// starts at another frequency than the one before ended at, or later.
///
/// The rest can have been measured at another harmonic, because the call
/// before it counts as noise beside it. Then the harmonic at the call's
/// frequency is the louder one.
fn goes_on(a: &CallFigures, b: &CallFigures) -> bool {
    let (Some(x), Some(y)) = (&a.sweep, &b.sweep) else {
        return false;
    };
    let is_same = |hz: f32| (x.end_hz / hz - 1.0).abs() < ECHO_GAP_SHARE;
    let traced = f32::from(y.harmonic.unwrap_or(1));
    let mut louder = y.harmonics.iter().filter(|h| h.db > 0.0);
    b.start_s - a.end_s < ECHO_GAP_S
        && (is_same(y.start_hz)
            || louder.any(|h| is_same(y.start_hz * f32::from(h.number) / traced)))
}

/// A pulse, or several that are one call.
struct Found {
    pulse: Pulse,
    /// The gaps between them, seconds.
    gaps: Vec<(f64, f64)>,
}

impl Found {
    fn new(pulse: Pulse) -> Self {
        Self {
            pulse,
            gaps: Vec::new(),
        }
    }

    /// With `b`, which goes on after the gap.
    fn with(&self, b: &Pulse, gap: (f64, f64)) -> Self {
        let a = &self.pulse;
        let louder = if b.peak_db > a.peak_db { b } else { a };
        let mut gaps = self.gaps.clone();
        gaps.push((gap.0.min(gap.1) - GAP_EDGE_S, gap.0.max(gap.1) + GAP_EDGE_S));
        Self {
            pulse: Pulse {
                start_s: a.start_s.min(b.start_s),
                end_s: a.end_s.max(b.end_s),
                lo_hz: a.lo_hz.min(b.lo_hz),
                hi_hz: a.hi_hz.max(b.hi_hz),
                unfinished: b.unfinished,
                ..*louder
            },
            gaps,
        }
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
