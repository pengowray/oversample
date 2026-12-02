//! Pitch: candidates from the autocorrelation, the check for subharmonics of a
//! pitch above the range, and the Viterbi path through the candidates.

use super::signal::{Ffts, Signal};
use super::{
    Setup, LEVEL_FLOOR_DB, OCTAVE_COST, OCTAVE_JUMP_COST, RANGE_TOLERANCE, SINC_DEPTH,
    VOICED_UNVOICED_COST,
};
use std::f64::consts::PI;

/// Voiced candidates kept per frame.
const MAX_CANDIDATES: usize = 8;

impl Setup {
    pub(super) fn pitch_candidates(
        &self,
        sig: &Signal,
        frame: usize,
        level_db: f32,
        reference_db: f32,
        ffts: &mut Ffts,
    ) -> Candidates {
        let vt = self.params.voicing_threshold as f64;
        // Unvoiced strength (Boersma 1993, eq. 23), with the level ratio
        // taken against the loudest frame nearby.
        let ratio = 10f64.powf((level_db - reference_db) as f64 / 20.0);
        let silence = 10f64.powf(-self.params.silence_db as f64 / 20.0);
        let unvoiced = Candidate {
            freq: 0.0,
            r: 0.0,
            strength: vt + (2.0 - ratio / (silence / (1.0 + vt))).max(0.0),
            above_range: false,
        };
        let mut out = Candidates {
            list: vec![unvoiced],
            best_r: 0.0,
        };
        if level_db <= LEVEL_FLOOR_DB {
            return out;
        }

        let len = self.hann.len();
        let start = self.window_start(frame, len);
        let mean = (0..len as isize).map(|k| sig.at(start + k)).sum::<f64>() / len as f64;
        let x: Vec<f64> = (0..len)
            .map(|k| (sig.at(start + k as isize) - mean) * self.hann[k])
            .collect();
        let ac = ffts.autocorrelation(&x);
        if ac[0].is_nan() || ac[0] <= 0.0 {
            return out;
        }
        let r0 = ac[0];
        let rx = |lag: usize| ac[lag] / r0 / self.window_ac[lag];

        // Local maxima on whole lags.
        let mut peaks: Vec<(usize, f64)> = Vec::new();
        for lag in self.lag_lo..=self.lag_hi {
            let (a, b, c) = (rx(lag - 1), rx(lag), rx(lag + 1));
            if b > a && b >= c && b > 0.5 * vt {
                peaks.push((lag, b));
            }
        }
        peaks.sort_by(|a, b| b.1.total_cmp(&a.1));
        peaks.truncate(MAX_CANDIDATES * 2);

        let f0_min = self.params.f0_min_hz as f64 / (1.0 + RANGE_TOLERANCE);
        let f0_max = self.params.f0_max_hz as f64 * (1.0 + RANGE_TOLERANCE);
        let mut voiced: Vec<Candidate> = Vec::new();
        for (lag, _) in peaks {
            let (tau, r) = refine_peak(&ac, &self.window_ac, lag);
            let freq = self.fs / tau;
            if !(f0_min..=f0_max).contains(&freq) || !r.is_finite() {
                continue;
            }
            let r = r.min(1.0);
            out.best_r = out.best_r.max(r);
            if r <= 0.5 * vt {
                continue;
            }
            voiced.push(Candidate {
                freq,
                r,
                strength: r - OCTAVE_COST * (self.params.f0_min_hz as f64 / freq).log2(),
                above_range: self.above_range(&ac, tau, r),
            });
        }
        voiced.sort_by(|a, b| b.strength.total_cmp(&a.strength));
        voiced.truncate(MAX_CANDIDATES);
        out.list.extend(voiced);
        out
    }

    /// Whether a candidate of period `tau` (lags) and correlation `r` is a
    /// subharmonic of a pitch above the range: see `above_range_margin`.
    fn above_range(&self, ac: &[f64], tau: f64, r: f64) -> bool {
        let margin = self.params.above_range_margin as f64;
        if margin < 0.0 {
            return false;
        }
        let f0_max = self.params.f0_max_hz as f64 * (1.0 + RANGE_TOLERANCE);
        (2..=self.params.above_range_multiples).any(|k| {
            let lag = tau / k as f64;
            if self.fs / lag <= f0_max || lag < 3.0 {
                return false;
            }
            let (_, rk) = refine_peak(ac, &self.window_ac, lag.round() as usize);
            rk.is_finite() && rk >= r - margin
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct Candidate {
    /// 0 for the unvoiced candidate.
    pub(super) freq: f64,
    pub(super) r: f64,
    strength: f64,
    /// A subharmonic of a pitch above the range (see `above_range_margin`).
    pub(super) above_range: bool,
}

pub(super) struct Candidates {
    /// Index 0 is the unvoiced candidate.
    pub(super) list: Vec<Candidate>,
    /// Highest correlation among voiced candidates in the pitch range.
    pub(super) best_r: f64,
}

/// Best path through the candidates, as an index per frame.
pub(super) fn viterbi(frames: &[Candidates], hop_s: f64) -> Vec<usize> {
    if frames.is_empty() {
        return Vec::new();
    }
    // Praat scales the costs to a 10 ms time step.
    let step = 0.01 / hop_s;
    let cost = |a: &Candidate, b: &Candidate| match (a.freq > 0.0, b.freq > 0.0) {
        (false, false) => 0.0,
        (true, true) => OCTAVE_JUMP_COST * (a.freq / b.freq).log2().abs() * step,
        _ => VOICED_UNVOICED_COST * step,
    };
    let mut score: Vec<f64> = frames[0].list.iter().map(|c| c.strength).collect();
    let mut back: Vec<Vec<usize>> = vec![vec![0; frames[0].list.len()]];
    for t in 1..frames.len() {
        let prev = &frames[t - 1].list;
        let cur = &frames[t].list;
        let mut next = Vec::with_capacity(cur.len());
        let mut ptr = Vec::with_capacity(cur.len());
        for c in cur {
            let (best_j, best) = prev
                .iter()
                .enumerate()
                .map(|(j, p)| (j, score[j] - cost(p, c)))
                .fold(
                    (0, f64::NEG_INFINITY),
                    |acc, x| if x.1 > acc.1 { x } else { acc },
                );
            next.push(best + c.strength);
            ptr.push(best_j);
        }
        score = next;
        back.push(ptr);
    }
    let mut path = vec![0; frames.len()];
    let mut j = score
        .iter()
        .enumerate()
        .fold(
            (0, f64::NEG_INFINITY),
            |acc, (i, &s)| if s > acc.1 { (i, s) } else { acc },
        )
        .0;
    for t in (0..frames.len()).rev() {
        path[t] = j;
        j = back[t][j];
    }
    path
}

/// Refines a whole-lag peak of the normalized autocorrelation by
/// windowed-sinc interpolation of the signal's and the window's
/// autocorrelations, and a golden-section search within one lag either side.
/// Returns (lag, correlation).
fn refine_peak(ac: &[f64], window_ac: &[f64], lag: usize) -> (f64, f64) {
    let r0 = ac[0];
    let f = |tau: f64| {
        let w = sinc_interp(window_ac, tau);
        if w > 0.0 {
            sinc_interp(ac, tau) / r0 / w
        } else {
            f64::NEG_INFINITY
        }
    };
    let (mut a, mut b) = (lag as f64 - 1.0, lag as f64 + 1.0);
    let g = (5f64.sqrt() - 1.0) / 2.0;
    let mut c = b - g * (b - a);
    let mut d = a + g * (b - a);
    let (mut fc, mut fd) = (f(c), f(d));
    for _ in 0..40 {
        if fc > fd {
            b = d;
            d = c;
            fd = fc;
            c = b - g * (b - a);
            fc = f(c);
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + g * (b - a);
            fd = f(d);
        }
    }
    let tau = (a + b) / 2.0;
    let r = f(tau);
    // Keep the whole-lag value if interpolation did worse.
    let whole = ac[lag] / r0 / window_ac[lag];
    if r.is_finite() && r >= whole {
        (tau, r)
    } else {
        (lag as f64, whole)
    }
}

/// Value of an even sequence (`r[-k] = r[k]`, zero beyond its end) at a
/// fractional index, by a Hann-tapered sinc.
fn sinc_interp(r: &[f64], x: f64) -> f64 {
    let i0 = x.floor() as isize;
    let frac = x - i0 as f64;
    let at = |k: isize| r.get(k.unsigned_abs()).copied().unwrap_or(0.0);
    if frac == 0.0 {
        return at(i0);
    }
    let mut sum = 0.0;
    for k in (i0 - SINC_DEPTH + 1)..=(i0 + SINC_DEPTH) {
        let d = x - k as f64;
        let sinc = (PI * d).sin() / (PI * d);
        let taper = 0.5 + 0.5 * (PI * d / SINC_DEPTH as f64).cos();
        sum += at(k) * sinc * taper;
    }
    sum
}
