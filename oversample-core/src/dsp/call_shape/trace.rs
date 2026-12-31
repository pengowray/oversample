//! Follows the frequency of one short sound through time.
//!
//! 1. A spectrogram with columns about 0.05 ms apart, and the best path
//!    through it: loud all the way, without jumps. Looking for the loudest
//!    frequency of each column on its own would change between a call's
//!    harmonics wherever another one gets louder.
//! 2. The sound is multiplied by the opposite of that path, which turns the
//!    sweep into a nearly constant tone near 0 Hz. How fast its phase still
//!    turns is the path's error, and its size is the call's level at that
//!    moment. An FFT window has to choose between time and frequency for a
//!    steep sweep; this doesn't.

use crate::dsp::fft::{hann_window, plan_fft_forward};
use crate::dsp::pulse_find::matched_window_s;
use realfft::num_complex::Complex;
use std::collections::VecDeque;
use std::f64::consts::TAU;

/// Time between two points, and the most points for one call.
const STEP_S: f64 = 0.000_05;
const MOST_POINTS: usize = 600;
/// Cells this far under the loudest one count for nothing in the search.
const SEARCH_DB: f32 = 30.0;
/// How steep a call can be, Hz per second. The steepest bat sweeps fall by
/// about 50 kHz in a ms.
const STEEPEST: f64 = 60_000_000.0;
/// What a change of one bin costs in the search, in dB.
const BEND_DB: f32 = 1.5;
/// Standard deviation of the smoothing in step 2, seconds.
const BLUR_S: f64 = 0.000_12;
/// A correction larger than this is another sound.
const MOST_ERROR_HZ: f64 = 3_000.0;
/// In the search, noise counts for nothing up to this far over its middle.
const OVER_NOISE_DB: f32 = 8.0;
const LOWEST_DB: f32 = -160.0;

/// One moment of a call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Seconds from the first sample given.
    pub time_s: f64,
    pub hz: f64,
    /// Level of a sine with this strength, dB (full scale: 0).
    pub db: f32,
}

/// A stretch of sound.
pub struct Stretch<'a> {
    pub samples: &'a [f32],
    pub rate: f64,
}

/// Where a sound is looked for: times in seconds from the first sample.
#[derive(Clone, Copy, Debug)]
pub struct Search {
    pub from_s: f64,
    pub to_s: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
    /// Roughly when the sound starts and ends, and how many Hz it covers.
    pub start_s: f64,
    pub end_s: f64,
    pub width_hz: f64,
}

/// The level of every point of a path through the whole search time, before
/// its ends are cut.
pub fn trace(sound: &Stretch<'_>, search: &Search) -> Option<Vec<Point>> {
    let rate = sound.rate;
    let step_s = ((search.to_s - search.from_s) / MOST_POINTS as f64).max(STEP_S);
    let step = ((step_s * rate).round() as usize).max(1);
    let window_s =
        matched_window_s(search.end_s - search.start_s, search.width_hz).clamp(0.000_35, 0.002);
    let window = ((window_s * rate / 2.0).round() as usize * 2).max(16);
    let fft = (window * 2).next_power_of_two();
    let bin_hz = rate / fft as f64;
    let lo = ((search.lo_hz / bin_hz).ceil() as usize).max(1);
    let hi = ((search.hi_hz / bin_hz).floor() as usize).min(fft / 2 - 1);
    let first = (search.from_s * rate).max(0.0) as usize;
    let last = ((search.to_s * rate) as usize).min(sound.samples.len());
    if hi < lo + 2 || last < first + 4 * step {
        return None;
    }
    let cols = (last - first) / step;
    let bins = hi - lo + 1;
    let db = levels(sound.samples, first, step, cols, window, fft, lo, bins);
    let time = |c: usize| (first + c * step) as f64 / rate;
    let least = least(&db, bins, |c| {
        time(c) < search.start_s - 0.001 || time(c) > search.end_s + 0.001
    })?;
    let reach = (STEEPEST * step as f64 / rate / bin_hz).ceil() as usize;
    let path = best_path(&db, bins, &least, reach.clamp(1, bins));
    let mut hz: Vec<f64> = path
        .iter()
        .enumerate()
        .map(|(c, &k)| (lo as f64 + between(&db[c * bins..][..bins], k)) * bin_hz)
        .collect();
    smooth(&mut hz, 2);
    let mut level = Vec::new();
    for _ in 0..3 {
        let (error, db) = flatten(sound, first, step, &hz);
        for (f, e) in hz.iter_mut().zip(&error) {
            if e.abs() < MOST_ERROR_HZ {
                *f = (*f + e).clamp(search.lo_hz * 0.9, search.hi_hz * 1.1);
            }
        }
        smooth(&mut hz, 1);
        level = db;
    }
    Some(
        hz.iter()
            .zip(level)
            .enumerate()
            .map(|(c, (&hz, db))| Point {
                time_s: (first + c * step) as f64 / rate,
                hz,
                db,
            })
            .collect(),
    )
}

/// The level along `times` times the frequency of `path` and `more` Hz, in dB,
/// for each point. For harmonics.
pub fn level_at(sound: &Stretch<'_>, path: &[Point], times: f64, more: f64) -> Vec<f32> {
    let [a, b, ..] = path else { return Vec::new() };
    let first = (a.time_s * sound.rate).round() as usize;
    let step = (((b.time_s - a.time_s) * sound.rate).round() as usize).max(1);
    let hz: Vec<f64> = path.iter().map(|p| p.hz * times + more).collect();
    flatten(sound, first, step, &hz).1
}

#[allow(clippy::too_many_arguments)]
fn levels(
    samples: &[f32],
    first: usize,
    step: usize,
    cols: usize,
    window: usize,
    fft: usize,
    lo: usize,
    bins: usize,
) -> Vec<f32> {
    let shape = hann_window(window);
    let scale = (shape.iter().sum::<f32>() / 2.0)
        .powi(2)
        .max(f32::MIN_POSITIVE);
    let plan = plan_fft_forward(fft);
    let mut buf = plan.make_input_vec();
    let mut out = plan.make_output_vec();
    let mut scratch = plan.make_scratch_vec();
    let mut db = Vec::with_capacity(cols * bins);
    for c in 0..cols {
        buf.fill(0.0);
        let at = (first + c * step) as isize - (window / 2) as isize;
        for (i, w) in shape.iter().enumerate() {
            let s = usize::try_from(at + i as isize)
                .ok()
                .and_then(|i| samples.get(i));
            buf[i] = s.map_or(0.0, |s| s * w);
        }
        if plan
            .process_with_scratch(&mut buf, &mut out, &mut scratch)
            .is_err()
        {
            out.fill(Complex::default());
        }
        db.extend(
            out[lo..lo + bins]
                .iter()
                .map(|v| (10.0 * (v.norm_sqr() / scale).max(1e-20).log10()).max(LOWEST_DB)),
        );
    }
    db
}

/// The loudest path from the first column to the last. `least`: the level in
/// each bin that counts for nothing. `reach`: bins a path can move by from one
/// column to the next.
fn best_path(db: &[f32], bins: usize, least: &[f32], reach: usize) -> Vec<usize> {
    let cols = db.len() / bins;
    let mut score = vec![0.0f32; bins];
    let mut from = vec![0u16; cols * bins];
    let mut under = Highest::new(bins);
    let mut over = Highest::new(bins);
    for c in 0..cols {
        let from = &mut from[c * bins..][..bins];
        // The best of the bins up to `k`, then of those from `k` on.
        under.clear();
        let mut best: Vec<(f32, usize)> = Vec::with_capacity(bins);
        for k in 0..bins {
            under.add(k, score[k] + BEND_DB * k as f32);
            let (v, j) = under.top(|j| j + reach >= k);
            best.push((v - BEND_DB * k as f32, j));
        }
        over.clear();
        for k in (0..bins).rev() {
            over.add(k, score[k] - BEND_DB * k as f32);
            let (v, j) = over.top(|j| j <= k + reach);
            let v = v + BEND_DB * k as f32;
            if v > best[k].0 {
                best[k] = (v, j);
            }
        }
        for k in 0..bins {
            score[k] = best[k].0 + (db[c * bins + k] - least[k]).max(0.0);
            from[k] = best[k].1 as u16;
        }
    }
    let mut k = (0..bins)
        .max_by(|&a, &b| score[a].total_cmp(&score[b]))
        .unwrap_or(0);
    let mut path = vec![0; cols];
    for c in (0..cols).rev() {
        path[c] = k;
        k = from[c * bins + k] as usize;
    }
    path
}

/// The highest of the last values added.
struct Highest {
    /// Falling values, with the place each was added at.
    kept: VecDeque<(f32, usize)>,
}

impl Highest {
    fn new(most: usize) -> Self {
        Self {
            kept: VecDeque::with_capacity(most),
        }
    }

    fn clear(&mut self) {
        self.kept.clear();
    }

    fn add(&mut self, at: usize, v: f32) {
        while self.kept.back().is_some_and(|b| b.0 <= v) {
            self.kept.pop_back();
        }
        self.kept.push_back((v, at));
    }

    /// The highest one whose place is `near`. The one added last always is.
    fn top(&mut self, near: impl Fn(usize) -> bool) -> (f32, usize) {
        while self.kept.len() > 1 && !near(self.kept[0].1) {
            self.kept.pop_front();
        }
        self.kept[0]
    }
}

/// The level that counts for nothing in each bin: [`SEARCH_DB`] under the
/// loudest one, or over the noise where that is higher. The noise is measured
/// in the columns for which `beside` is true.
fn least(db: &[f32], bins: usize, beside: impl Fn(usize) -> bool) -> Option<Vec<f32>> {
    let top = db.iter().copied().fold(LOWEST_DB, f32::max);
    if top <= LOWEST_DB {
        return None;
    }
    let quiet: Vec<&[f32]> = db
        .chunks_exact(bins)
        .enumerate()
        .filter(|(c, _)| beside(*c))
        .map(|(_, col)| col)
        .collect();
    let mut levels = Vec::with_capacity(quiet.len());
    Some(
        (0..bins)
            .map(|k| {
                levels.clear();
                levels.extend(quiet.iter().map(|c| c[k]));
                let noise = if levels.len() < 6 {
                    LOWEST_DB
                } else {
                    let at = levels.len() / 2;
                    *levels.select_nth_unstable_by(at, f32::total_cmp).1
                };
                (top - SEARCH_DB).max(noise + OVER_NOISE_DB).min(top)
            })
            .collect(),
    )
}

/// The top of the parabola through bin `k` and its neighbours.
fn between(col: &[f32], k: usize) -> f64 {
    if k == 0 || k + 1 >= col.len() {
        return k as f64;
    }
    let (a, b, c) = (col[k - 1], col[k], col[k + 1]);
    let bend = a - 2.0 * b + c;
    let off = if bend < -1e-6 {
        0.5 * (a - c) / bend
    } else {
        0.0
    };
    k as f64 + f64::from(off.clamp(-0.5, 0.5))
}

/// A mean over `reach` points on each side, fewer at the ends so that they
/// stay where they are.
fn smooth(v: &mut [f64], reach: usize) {
    let old = v.to_vec();
    let n = old.len();
    for (i, v) in v.iter_mut().enumerate() {
        let r = reach.min(i).min(n - 1 - i);
        let near = &old[i - r..=i + r];
        *v = near.iter().sum::<f64>() / near.len() as f64;
    }
}

/// Step 2: how far the sound's frequency is from `hz`, and its level in dB, at
/// each point.
fn flatten(sound: &Stretch<'_>, first: usize, step: usize, hz: &[f64]) -> (Vec<f64>, Vec<f32>) {
    let rate = sound.rate;
    let blur = (BLUR_S * rate).max(2.0);
    let reach = (3.0 * blur).ceil() as usize;
    let taps: Vec<f64> = (0..=2 * reach)
        .map(|i| (-0.5 * ((i as f64 - reach as f64) / blur).powi(2)).exp())
        .collect();
    let sum: f64 = taps.iter().sum();
    let len = (hz.len() - 1) * step + 2 * reach + 2;
    // The sound times the opposite of the path.
    let mut phase = 0.0f64;
    let flat: Vec<Complex<f64>> = (0..len)
        .map(|i| {
            let at = (i as f64 - reach as f64) / step as f64;
            let k = (at.floor().max(0.0) as usize).min(hz.len() - 1);
            let part = (at - k as f64).clamp(0.0, 1.0);
            let f = hz[k] + (hz[(k + 1).min(hz.len() - 1)] - hz[k]) * part;
            phase = (phase + f / rate).fract();
            let s = (first + i)
                .checked_sub(reach)
                .and_then(|i| sound.samples.get(i))
                .map_or(0.0, |&s| f64::from(s));
            Complex::from_polar(s, -phase * TAU)
        })
        .collect();
    let at = |i: usize| -> Complex<f64> {
        let sum: Complex<f64> = flat[i..].iter().zip(&taps).map(|(v, t)| v * *t).sum();
        sum
    };
    hz.iter()
        .enumerate()
        .map(|(c, _)| {
            let (a, b) = (at(c * step), at(c * step + 1));
            let turn = (b * a.conj()).arg();
            // A sine of size 1 has half its size here.
            let power = (a.norm_sqr() * 4.0 / (sum * sum)).max(1e-20);
            (
                turn / TAU * rate,
                (10.0 * power.log10() as f32).max(LOWEST_DB),
            )
        })
        .unzip()
}
