//! Jitter and shimmer: how much the length and the strength of one cycle of
//! the voice differ from the cycles next to it.
//!
//! The pitch track cannot give these: each of its values is an average over
//! about 50 ms. Here each voiced stretch is followed cycle by cycle, from its
//! middle outwards, as Praat's "To PointProcess (cc)" does: the signal round
//! one cycle is matched with the signal one pitch period later. The lag with
//! the highest normalized correlation is the cycle's length, to a fraction of
//! a sample, and the ratio of the two energies gives the change in strength.
//!
//! Jitter is the relative average perturbation (RAP) and shimmer the
//! three-point amplitude perturbation quotient (APQ3), as Praat names them:
//! the mean difference between a cycle's length (or amplitude) and the mean
//! of it and its two neighbours, over the mean. A steady rise or fall in
//! pitch or loudness cancels out, so intonation adds little.
//!
//! Known limits:
//!
//! - The vowel rings on from one cycle into the next, which changes both
//!   values. On 54 synthetic steady vowels (3 vowels, 85 to 330 Hz) 8 in 10
//!   read 0.5 to 1.0 times the true jitter and 0.5 to 1.4 times the true
//!   shimmer. Another window centre or width changed this little. Matching
//!   the pre-emphasized signal helped clean voices, but found no clear cycles
//!   with noise 20 dB below the voice.
//! - Noise adds shimmer. With noise 30 dB below recorded speech shimmer read
//!   0.3 points higher (2.4% without the noise), at 20 dB 1.4 points. Jitter
//!   read 0.1 points higher at 20 dB. See [`MIN_CLEAR_SHARE`].
//! - Echo mixes cycles together: in a synthetic room with a 0.4 s echo as
//!   strong as the voice, jitter read about half of its true value.
//! - A very rough voice (jitter over about 1.5%) reads too low, because its
//!   least regular cycles are left out.

use super::signal::{Signal, Sound};
use super::{Setup, VoiceFrame, VoiceTrack};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

/// Width of the Hann window put round each cycle, in periods.
const WINDOW_PERIODS: f64 = 1.5;
/// Lags searched, as a share of the pitch track's period there (Praat: 0.8
/// to 1.25).
const LAG_LO: f64 = 0.8;
const LAG_HI: f64 = 1.25;
/// Neighbouring cycles must match this well (normalized correlation) to be
/// used. Noise lowers the match. A rough voice lowers it too, so a higher
/// limit drops its cycles: at 0.98 a jitter of 0.8% read 0.4 to 0.55%.
pub const MIN_CYCLE_MATCH: f64 = 0.90;
/// Neighbouring cycles whose lengths differ by more than this factor, or
/// whose amplitudes differ by more than the second, are not used (Praat's
/// limits): one of them was not followed correctly.
const MAX_PERIOD_FACTOR: f64 = 1.3;
const MAX_AMPLITUDE_FACTOR: f64 = 1.6;
/// Values are given only with at least this many cycles measured.
pub const MIN_CYCLES: usize = 30;
/// Values are given only when at least this share of the cycles is measured,
/// so that noisy sound has no values. Of 47 stretches of recorded speech 44
/// have values. Of 30 with noise added, 30 have values with the noise 30 dB
/// below the voice, 25 at 20 dB, 4 at 15 dB and 1 at 10 dB.
pub const MIN_CLEAR_SHARE: f64 = 0.7;
/// Longer voiced stretches are measured in pieces of up to this length, in
/// seconds, so that each takes little time. The two cycles at each
/// cut are not measured.
const PIECE_S: f64 = 0.5;
/// Half-width, in lags, of the windowed sinc that refines the best lag.
const TAPS: isize = 8;

/// Jitter and shimmer of a stretch.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VoiceCycles {
    /// Cycles followed in the voiced stretches that have a neighbour on both
    /// sides, so that they can be measured if they are clear.
    pub followed: usize,
    /// Cycles that matched both neighbours well enough for the jitter to be
    /// measured from them.
    pub measured: usize,
    /// The same for the shimmer, which has a limit of its own.
    pub measured_shimmer: usize,
    /// Relative average perturbation of the cycles' lengths, as a fraction.
    /// `None` with too few measured: [`MIN_CYCLES`], [`MIN_CLEAR_SHARE`].
    pub jitter: Option<f32>,
    /// Three-point amplitude perturbation quotient, as a fraction. `None` as
    /// for `jitter`.
    pub shimmer: Option<f32>,
}

impl VoiceCycles {
    /// The values for a stretch with these cycles.
    pub fn of<'a>(cycles: impl Iterator<Item = &'a Cycle>) -> Self {
        let mut followed = 0;
        let (mut jitter, mut shimmer) = ((0.0, 0usize), (0.0, 0usize));
        for c in cycles {
            followed += usize::from(c.followed);
            for (sum, value) in [(&mut jitter, c.jitter), (&mut shimmer, c.shimmer)] {
                if let Some(v) = value {
                    sum.0 += f64::from(v);
                    sum.1 += 1;
                }
            }
        }
        let needed = MIN_CYCLES.max((MIN_CLEAR_SHARE * followed as f64).ceil() as usize);
        let mean = |(sum, n): (f64, usize)| (n >= needed).then(|| (sum / n as f64) as f32);
        Self {
            followed,
            measured: jitter.1,
            // Shimmer also takes the first cycle of each piece.
            measured_shimmer: shimmer.1.min(followed),
            jitter: mean(jitter),
            shimmer: mean(shimmer),
        }
    }
}

/// How one cycle of the voice differs from its two neighbours.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cycle {
    /// Seconds from the recording's start.
    pub time_s: f64,
    /// It has a neighbour on both sides.
    pub followed: bool,
    /// The difference between its length and the mean of the three, over that
    /// mean. `None` when it is not clear.
    pub jitter: Option<f32>,
    /// The same for its amplitude.
    pub shimmer: Option<f32>,
}

/// One cycle and the next: the first one's length in samples, how well the
/// two match, and the second one's amplitude over the first one's.
#[derive(Clone, Copy, Debug)]
struct Pair {
    /// Where the first one is, in decimated samples.
    at: f64,
    period: f64,
    matched: f64,
    ratio: f64,
}

/// The pieces of voiced sound in `frames`: the first and the last frame of
/// each.
pub(super) fn voiced_pieces(frames: &[VoiceFrame], hop_s: f64) -> Vec<(usize, usize)> {
    let longest = ((PIECE_S / hop_s) as usize).max(2);
    let mut pieces = Vec::new();
    for (lo, hi) in super::rhythm::voiced_runs(frames, 2) {
        let n = (hi - lo).div_ceil(longest);
        let cut = |i: usize| lo + (hi - lo) * i / n;
        pieces.extend((0..n).map(|i| (cut(i), cut(i + 1))));
    }
    pieces
}

/// Each of the cycles in `pairs`, which follow each other.
fn compared(pairs: &[Pair], fs: f64) -> impl Iterator<Item = Cycle> + '_ {
    let good = |p: &Pair| p.matched >= MIN_CYCLE_MATCH;
    let near = |a: f64, b: f64, factor: f64| a / b < factor && b / a < factor;
    pairs.iter().enumerate().map(move |(i, p)| {
        let before = i.checked_sub(1).map(|j| &pairs[j]);
        let after = pairs.get(i + 1);
        let jitter = before.zip(after).and_then(|(b, a)| {
            let (x, y, z) = (b.period, p.period, a.period);
            let mean = (x + y + z) / 3.0;
            (good(b)
                && good(p)
                && good(a)
                && near(x, y, MAX_PERIOD_FACTOR)
                && near(y, z, MAX_PERIOD_FACTOR))
            .then(|| ((y - mean).abs() / mean) as f32)
        });
        let shimmer = before.and_then(|b| {
            // This cycle's amplitude is 1.
            let (x, z) = (1.0 / b.ratio, p.ratio);
            let mean = (x + 1.0 + z) / 3.0;
            (good(b)
                && good(p)
                && near(x, 1.0, MAX_AMPLITUDE_FACTOR)
                && near(z, 1.0, MAX_AMPLITUDE_FACTOR))
            .then(|| ((1.0 - mean).abs() / mean) as f32)
        });
        Cycle {
            time_s: p.at / fs,
            followed: before.is_some() && after.is_some(),
            jitter,
            shimmer,
        }
    })
}

impl Setup {
    /// The cycles in the piece of voiced sound `lo..=hi` of `frames`.
    /// `first` is the number of the first of `frames` in the recording, and
    /// `decimated` gives a stretch of the decimated signal.
    pub(super) fn cycles(
        &self,
        frames: &[VoiceFrame],
        first: usize,
        (lo, hi): (usize, usize),
        decimated: impl Fn(usize, usize) -> Vec<f32>,
    ) -> Vec<Cycle> {
        let pairs = self.follow(frames, first, lo, hi, decimated);
        compared(&pairs, self.fs).collect()
    }

    /// The cycles of the voiced frames `lo..=hi`, in time order.
    fn follow(
        &self,
        frames: &[VoiceFrame],
        first: usize,
        lo: usize,
        hi: usize,
        decimated: impl Fn(usize, usize) -> Vec<f32>,
    ) -> Vec<Pair> {
        let s = self;
        let (t0, t1) = (s.time(first + lo) * s.fs, s.time(first + hi) * s.fs);
        let period_at = |t: f64| -> f64 {
            let x = (t / s.fs - s.half_s) / s.hop_s - first as f64;
            let x = x.clamp(lo as f64, hi as f64);
            let i = x.floor() as usize;
            let a = frames[i].f0_hz.unwrap_or(0.0) as f64;
            let b = frames[(i + 1).min(hi)].f0_hz.unwrap_or(0.0) as f64;
            s.fs / (a + (b - a) * (x - i as f64))
        };
        let longest = (lo..=hi)
            .filter_map(|i| frames[i].f0_hz)
            .fold(f32::INFINITY, f32::min) as f64;
        let margin = (s.fs / longest * (LAG_HI + WINDOW_PERIODS) + 2.0 * TAPS as f64).ceil();
        let d0 = (t0 - margin).max(0.0) as usize;
        let d1 = ((t1 + margin).ceil() as usize).min(s.n_dec);
        if d0 >= d1 {
            return Vec::new();
        }
        let mut data = decimated(d0, d1);
        let mean = data.iter().map(|v| *v as f64).sum::<f64>() / data.len() as f64;
        data.iter_mut().for_each(|v| *v -= mean as f32);
        let sig = Signal {
            start: d0,
            data,
            n_dec: s.n_dec,
        };

        // Start on the strongest sample of the middle cycle.
        let mid = (t0 + t1) / 2.0;
        let half = (period_at(mid) / 2.0) as isize;
        let start = (-half..=half)
            .map(|k| mid.round() as isize + k)
            .max_by(|a, b| at(&sig, *a).abs().total_cmp(&at(&sig, *b).abs()))
            .unwrap_or(mid.round() as isize) as f64;

        let mut pairs = Vec::new();
        for direction in [-1.0, 1.0] {
            let mut t = start;
            loop {
                let Some(mut p) = pair(&sig, t.round() as isize, period_at(t), direction) else {
                    break;
                };
                let from = t;
                t += direction * p.period;
                if t < t0 || t > t1 {
                    break;
                }
                p.at = from.min(t);
                pairs.push(p);
            }
            if direction < 0.0 {
                pairs.reverse();
            }
        }
        pairs
    }
}

/// Measures the whole of a track's cycles. `samples` are those `track` was
/// measured from, and it must hold every frame.
pub fn voice_cycles(samples: &[f32], sample_rate: u32, track: &VoiceTrack) -> VoiceCycles {
    let Some(setup) = Setup::new(samples.len(), sample_rate, &track.params) else {
        return VoiceCycles::default();
    };
    let sound = Sound::whole(samples, sample_rate);
    let frames = &track.frames;
    let all: Vec<Cycle> = voiced_pieces(frames, setup.hop_s)
        .into_iter()
        .flat_map(|piece| setup.cycles(frames, 0, piece, |a, b| sound.decimated(setup.m, a, b)))
        .collect();
    VoiceCycles::of(all.iter())
}

/// The signal's value, 0 outside the part held.
fn at(sig: &Signal, j: isize) -> f64 {
    usize::try_from(j - sig.start as isize)
        .ok()
        .and_then(|k| sig.data.get(k))
        .copied()
        .unwrap_or(0.0) as f64
}

/// Matches the cycle centred on sample `base` with the one after it
/// (`direction` 1) or before it (-1), looking near `period` samples away.
fn pair(sig: &Signal, base: isize, period: f64, direction: f64) -> Option<Pair> {
    if !period.is_finite() || period < 4.0 {
        return None;
    }
    let step = direction as isize;
    let half = (period * WINDOW_PERIODS / 2.0).round() as isize;
    let window: Vec<f64> = (-half..=half)
        .map(|k| 0.5 + 0.5 * (PI * k as f64 / (half + 1) as f64).cos())
        .collect();
    let here: Vec<f64> = (-half..=half).map(|k| at(sig, base + k)).collect();
    let energy: f64 = here.iter().zip(&window).map(|(x, w)| w * x * x).sum();
    if energy <= 0.0 {
        return None;
    }
    let (lag_lo, lag_hi) = (
        (period * LAG_LO).floor() as isize,
        (period * LAG_HI).ceil() as isize,
    );
    // Correlation and energy at whole lags, with room for the interpolation.
    let from = lag_lo - TAPS;
    let (product, other): (Vec<f64>, Vec<f64>) = (from..=lag_hi + TAPS)
        .map(|lag| {
            let (mut c, mut e) = (0.0, 0.0);
            for ((k, x), w) in (-half..=half).zip(&here).zip(&window) {
                let y = at(sig, base + step * lag + k);
                c += w * x * y;
                e += w * y * y;
            }
            (c, e)
        })
        .unzip();
    let matched = |c: f64, e: f64| {
        if e > 0.0 {
            c / (energy * e).sqrt()
        } else {
            -1.0
        }
    };
    let best = (lag_lo..=lag_hi).max_by(|a, b| {
        let m = |lag: isize| matched(product[(lag - from) as usize], other[(lag - from) as usize]);
        m(*a).total_cmp(&m(*b))
    })?;
    let near = |lag: f64| {
        let x = lag - from as f64;
        (interpolate(&product, x), interpolate(&other, x))
    };
    let value = |lag: f64| {
        let (c, e) = near(lag);
        matched(c, e)
    };
    // Golden-section search within one lag either side, to 0.0004 lags.
    let g = (5f64.sqrt() - 1.0) / 2.0;
    let (mut a, mut b) = (best as f64 - 1.0, best as f64 + 1.0);
    let (mut c, mut d) = (b - g * (b - a), a + g * (b - a));
    let (mut fc, mut fd) = (value(c), value(d));
    for _ in 0..18 {
        if fc > fd {
            (b, d, fd) = (d, c, fc);
            c = b - g * (b - a);
            fc = value(c);
        } else {
            (a, c, fc) = (c, d, fd);
            d = a + g * (b - a);
            fd = value(d);
        }
    }
    let lag = (a + b) / 2.0;
    let (product, other) = near(lag);
    let grown = (other.max(0.0) / energy).sqrt();
    if grown <= 0.0 {
        return None;
    }
    Some(Pair {
        at: 0.0,
        period: lag,
        matched: matched(product, other),
        ratio: if step > 0 { grown } else { 1.0 / grown },
    })
}

/// Value of `r` at the fractional index `x`, by a Hann-tapered sinc.
fn interpolate(r: &[f64], x: f64) -> f64 {
    let i0 = x.floor() as isize;
    let frac = x - i0 as f64;
    let at = |k: isize| {
        usize::try_from(k)
            .ok()
            .and_then(|k| r.get(k))
            .copied()
            .unwrap_or(0.0)
    };
    if frac == 0.0 {
        return at(i0);
    }
    (1 - TAPS..=TAPS)
        .map(|n| {
            let d = frac - n as f64;
            at(i0 + n) * (PI * d).sin() / (PI * d)
                * (0.5 + 0.5 * (TAU * d / (2 * TAPS) as f64).cos())
        })
        .sum()
}
