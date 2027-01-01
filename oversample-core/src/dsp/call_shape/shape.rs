//! What a call's path looks like, and its name.
//!
//! The names are the usual ones for bat calls: FM for a sweep, CF for a
//! constant frequency, QCF for one that is nearly constant.

use super::figures::{strength, Rough};
use super::trace::Point;
use serde::{Deserialize, Serialize};

/// A part that changes by less than this is constant, kHz per ms, when it is
/// also narrow ([`CF_WIDTH`]).
const CF_RATE: f64 = 0.12;
/// The same as a share of its frequency per ms, for high calls.
const CF_RATE_SHARE: f64 = 0.004;
/// Width of a constant part against its frequency.
const CF_WIDTH: f64 = 0.012;
/// The least length of a constant part, seconds.
const CF_LENGTH_S: f64 = 0.002;
/// A part that changes by less than this is nearly constant, kHz per ms.
const QCF_RATE: f64 = 1.0;
/// The least of a call that has to be flat to be named after it.
const FLAT_SHARE: f64 = 0.2;
/// A sweep covers at least this, Hz.
const SWEEP_HZ: f64 = 5_000.0;
/// A sweep at the end of a constant call, Hz.
const TAIL_HZ: f64 = 3_000.0;
/// A call turns when it goes back by this share of its width.
const TURN: f64 = 0.35;
/// A click: its length times its bandwidth is at most this. A sweep has 10
/// or more.
const CLICK_PRODUCT: f64 = 6.0;
const CLICK_LENGTH_S: f64 = 0.000_5;
const CLICK_WIDTH_HZ: f64 = 8_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Shape {
    /// A sweep down.
    Fm,
    /// A sweep down that turns flat.
    FmQcf,
    /// Nearly constant.
    Qcf,
    /// Constant.
    Cf,
    /// Constant, with a sweep at one end or both.
    CfFm,
    /// A sweep up.
    Upsweep,
    /// Up and down, or more turns.
    Turns,
    Click,
    /// Its path could not be followed.
    Unclear,
}

/// A stretch of a path that is the flattest one.
#[derive(Clone, Copy, Debug)]
pub struct Flattest {
    pub middle: usize,
    pub hz: f64,
    /// kHz per ms.
    pub rate: f64,
}

/// A path with its rate of change at each point.
pub struct Line<'a> {
    path: &'a [Point],
    /// kHz per ms.
    rates: Vec<f64>,
    step_s: f64,
}

impl<'a> Line<'a> {
    /// `path` has at least 6 points.
    pub fn new(path: &'a [Point]) -> Self {
        let n = path.len();
        let step_s = (path[n - 1].time_s - path[0].time_s) / (n - 1) as f64;
        // A straight line through the points near each one.
        let reach = ((n as f64 * 0.05).max(0.000_15 / step_s).round() as usize).clamp(2, n / 2);
        let rates = (0..n)
            .map(|i| slope(&path[i.saturating_sub(reach)..(i + reach + 1).min(n)]))
            .collect();
        Self {
            path,
            rates,
            step_s,
        }
    }

    /// The characteristic frequency: the flattest eighth of the call in its
    /// second half.
    pub fn flattest(&self) -> Flattest {
        let n = self.path.len();
        let len = (n / 8).max(3);
        let from = (n / 2).min(n - len);
        let a = (from..=n - len)
            .min_by(|&a, &b| {
                let rate = |i: usize| slope(&self.path[i..i + len]).abs();
                rate(a).total_cmp(&rate(b))
            })
            .unwrap_or(from);
        let part = &self.path[a..a + len];
        Flattest {
            middle: a + len / 2,
            hz: part.iter().map(|p| p.hz).sum::<f64>() / len as f64,
            rate: slope(part),
        }
    }

    /// The point farthest from the straight line between the start and the
    /// flattest part, when the call is at least 3 times steeper before it.
    pub fn knee(&self, flat: &Flattest) -> Option<usize> {
        let (a, b) = (&self.path[0], &self.path[flat.middle]);
        let (time, fall) = (b.time_s - a.time_s, a.hz - b.hz);
        if fall < SWEEP_HZ || flat.middle < 4 {
            return None;
        }
        let under = |p: &Point| {
            let line = a.hz - fall * (p.time_s - a.time_s) / time;
            (line - p.hz) / fall
        };
        let knee = (1..flat.middle)
            .max_by(|&i, &j| under(&self.path[i]).total_cmp(&under(&self.path[j])))?;
        if under(&self.path[knee]) < 0.1 {
            return None;
        }
        let before = slope(&self.path[..=knee.max(1)]).abs();
        let after = slope(&self.path[knee..=flat.middle.max(knee + 1)]).abs();
        (before > 3.0 * after).then_some(knee)
    }

    /// The longest stretch that stays at one frequency: first and last point.
    fn constant(&self) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize)> = None;
        let mut a = 0;
        for b in 0..self.path.len() {
            loop {
                let part = &self.path[a..=b];
                let lo = part.iter().map(|p| p.hz).fold(f64::MAX, f64::min);
                let hi = part.iter().map(|p| p.hz).fold(0.0, f64::max);
                if hi - lo <= hi * CF_WIDTH {
                    break;
                }
                a += 1;
            }
            if best.is_none_or(|(x, y)| b - a > y - x) {
                best = Some((a, b));
            }
        }
        best.filter(|&(a, b)| {
            let most = CF_RATE.max(self.path[a].hz / 1000.0 * CF_RATE_SHARE);
            (b - a) as f64 * self.step_s >= CF_LENGTH_S && slope(&self.path[a..=b]).abs() < most
        })
    }
}

/// The name of a call. `line` is its whole path, and `clear` the part that is
/// loud enough to turn up or down for certain.
pub fn name(clear: &[Point], line: &Line<'_>, flat: &Flattest, knee: Option<usize>) -> Shape {
    let whole = line.path;
    // A horseshoe bat's sweeps are often much quieter than the constant part.
    if let Some((a, b)) = line.constant() {
        let share = (b - a) as f64 / whole.len() as f64;
        let at = whole[(a + b) / 2].hz;
        let tail = (at - whole[whole.len() - 1].hz).max(at - whole[0].hz);
        // In a sweep that turns flat, the flat part is the lowest one.
        let highest = whole.iter().map(|p| p.hz).fold(0.0, f64::max);
        let on_top = at > highest * 0.97;
        if tail >= TAIL_HZ && (share >= 0.5 || (on_top && share >= FLAT_SHARE)) {
            return Shape::CfFm;
        }
        if share >= 0.7 {
            return Shape::Cf;
        }
    }
    let (first, last) = (clear[0].hz, clear[clear.len() - 1].hz);
    let lo = clear.iter().map(|p| p.hz).fold(f64::MAX, f64::min);
    let hi = clear.iter().map(|p| p.hz).fold(0.0, f64::max);
    let width = hi - lo;
    if width < SWEEP_HZ {
        // The flat part alone is loud: the sweep before it is still there.
        let falls = whole[0].hz - flat.hz > SWEEP_HZ;
        return if falls && knee.is_some() {
            Shape::FmQcf
        } else {
            Shape::Qcf
        };
    }
    // Up and down by a third of its width.
    let turns = (hi - first.max(last)) / width > TURN || (first.min(last) - lo) / width > TURN;
    if turns {
        return Shape::Turns;
    }
    if last > first {
        return Shape::Upsweep;
    }
    let flat_points = line.rates.iter().filter(|r| r.abs() < QCF_RATE).count();
    let flat_share = flat_points as f64 / whole.len() as f64;
    if flat_share >= FLAT_SHARE && flat.rate.abs() < QCF_RATE && knee.is_some() {
        return Shape::FmQcf;
    }
    if flat_share >= 0.8 {
        return Shape::Qcf;
    }
    Shape::Fm
}

/// Slope of the straight line that fits `path` best, kHz per ms.
fn slope(path: &[Point]) -> f64 {
    let n = path.len() as f64;
    let (t, f) = path
        .iter()
        .fold((0.0, 0.0), |(t, f), p| (t + p.time_s / n, f + p.hz / n));
    let (mut both, mut time) = (0.0, 0.0);
    for p in path {
        both += (p.time_s - t) * (p.hz - f);
        time += (p.time_s - t).powi(2);
    }
    if time > 0.0 {
        both / time / 1e6
    } else {
        0.0
    }
}

/// A sound with all its frequencies at the same moment.
pub struct Click {
    pub start_s: f64,
    pub end_s: f64,
    pub loudest_s: f64,
    pub peak_hz: f32,
    pub lo_hz: f32,
    pub hi_hz: f32,
    pub level_db: f32,
    pub over_noise_db: f32,
}

/// The click between `from` and `to`, when the sound there is one.
pub fn click(samples: &[f32], rate: u32, (from, to): (f64, f64), rough: &Rough) -> Option<Click> {
    let rate_f = f64::from(rate);
    let a = (from * rate_f) as usize;
    let b = ((to * rate_f) as usize).min(samples.len());
    let own = samples.get(a..b)?;
    let power = strength(own, rate_f, rough.band);
    let loudest = (0..power.len()).max_by(|&i, &j| power[i].total_cmp(&power[j]))?;
    let mut sorted = power.clone();
    let mid = sorted.len() / 2;
    let noise = *sorted.select_nth_unstable_by(mid, f32::total_cmp).1;
    // The time that has 90% of the energy over the noise.
    let over: Vec<f64> = power
        .iter()
        .map(|&p| f64::from((p - 2.0 * noise).max(0.0)))
        .collect();
    let all: f64 = over.iter().sum();
    if all <= 0.0 {
        return None;
    }
    let at = |share: f64| {
        let mut sum = 0.0;
        over.iter()
            .position(|v| {
                sum += v;
                sum >= all * share
            })
            .unwrap_or(0)
    };
    let (first, last) = (at(0.05), at(0.95));
    let length = ((last - first).max(1)) as f64 / rate_f;
    if length > CLICK_LENGTH_S {
        return None;
    }
    // Its spectrum, of the part around it.
    let room = (0.000_1 * rate_f) as usize;
    let part = &own[first.saturating_sub(room)..(last + room).min(own.len())];
    let fft = part.len().max(256).next_power_of_two();
    let plan = crate::dsp::fft::plan_fft_forward(fft);
    let mut buf = plan.make_input_vec();
    let mut out = plan.make_output_vec();
    buf[..part.len()].copy_from_slice(part);
    plan.process(&mut buf, &mut out).ok()?;
    let bin = rate_f / fft as f64;
    let lo = (rough.band.0 / bin).ceil() as usize;
    let hi = ((rough.band.1 / bin) as usize).min(out.len() - 1);
    let levels: Vec<f32> = out.iter().map(|v| v.norm_sqr()).collect();
    let peak = (lo..=hi).max_by(|&i, &j| levels[i].total_cmp(&levels[j]))?;
    // Within 10 dB of the peak.
    let least = levels[peak] / 10.0;
    let low = (lo..=peak)
        .rev()
        .take_while(|&k| levels[k] >= least)
        .last()?;
    let high = (peak..=hi).take_while(|&k| levels[k] >= least).last()?;
    let width = (high - low + 1) as f64 * bin;
    if width < CLICK_WIDTH_HZ || width * length > CLICK_PRODUCT {
        return None;
    }
    let db = |p: f32| 10.0 * p.max(1e-16).log10();
    let time = |i: usize| (a + i) as f64 / rate_f;
    Some(Click {
        start_s: time(first),
        end_s: time(last.max(first + 1)),
        loudest_s: time(loudest),
        peak_hz: (peak as f64 * bin) as f32,
        lo_hz: (low as f64 * bin) as f32,
        hi_hz: (high as f64 * bin) as f32,
        level_db: db(power[loudest]),
        over_noise_db: db(power[loudest]) - db(noise),
    })
}
