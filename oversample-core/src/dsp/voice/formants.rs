//! Formants: pre-emphasis, Gaussian window, Burg LPC, the roots of the
//! predictor polynomial, and which roots count as formants.

use super::signal::Signal;
use super::{Formant, Setup};
use realfft::num_complex::Complex64;
use std::f64::consts::{PI, TAU};

/// Formant roots this close to 0 Hz or to the ceiling are not formants.
const EDGE_HZ: f64 = 50.0;

impl Setup {
    pub(super) fn formants(&self, sig: &Signal, frame: usize) -> Vec<Formant> {
        let len = self.gauss.len();
        let start = self.window_start(frame, len);
        let x: Vec<f64> = (0..len as isize)
            .map(|k| {
                let y = sig.at(start + k) - self.pre_alpha * sig.at(start + k - 1);
                y * self.gauss[k as usize]
            })
            .collect();
        let Some(a) = burg(&x, self.order) else {
            return Vec::new();
        };
        let Some(roots) = poly_roots(&a) else {
            return Vec::new();
        };
        let lo = EDGE_HZ;
        let hi = self.top_hz - EDGE_HZ;
        let mut found: Vec<Formant> = roots
            .into_iter()
            .filter(|z| z.im > 0.0)
            .filter_map(|z| {
                // Reflect into the unit circle, as Praat does.
                let z = if z.norm() > 1.0 { 1.0 / z.conj() } else { z };
                let freq = z.arg() * self.fs / TAU;
                let bw = -z.norm().ln() * self.fs / PI;
                (freq >= lo && freq <= hi && bw < self.max_bw_hz && bw.is_finite()).then_some(
                    Formant {
                        freq_hz: freq as f32,
                        bandwidth_hz: bw as f32,
                    },
                )
            })
            .collect();
        found.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
        found.truncate(self.params.max_formants);
        if let Some(k) = found
            .iter()
            .position(|f| f.bandwidth_hz > self.params.formant_max_bandwidth_hz)
        {
            found.truncate(k);
        }
        found
    }
}

/// Burg's method: coefficients `a[0..=order]` with `a[0] = 1` of the
/// prediction-error filter `1 + a[1] z^-1 + ... + a[order] z^-order`.
/// `None` when the frame is too short or has no energy.
fn burg(x: &[f64], order: usize) -> Option<Vec<f64>> {
    let n = x.len();
    if n <= order + 1 {
        return None;
    }
    let mut f = x.to_vec();
    let mut b = x.to_vec();
    let mut a = vec![0.0; order + 1];
    a[0] = 1.0;
    let mut dk: f64 =
        2.0 * x.iter().map(|v| v * v).sum::<f64>() - x[0] * x[0] - x[n - 1] * x[n - 1];
    for k in 0..order {
        if !dk.is_finite() || dk <= 0.0 {
            return None;
        }
        let mut mu = 0.0;
        for i in 0..(n - k - 1) {
            mu += f[i + k + 1] * b[i];
        }
        mu *= -2.0 / dk;
        for i in 0..=k.div_ceil(2) {
            let t1 = a[i] + mu * a[k + 1 - i];
            let t2 = a[k + 1 - i] + mu * a[i];
            a[i] = t1;
            a[k + 1 - i] = t2;
        }
        for i in 0..(n - k - 1) {
            let t1 = f[i + k + 1] + mu * b[i];
            let t2 = b[i] + mu * f[i + k + 1];
            f[i + k + 1] = t1;
            b[i] = t2;
        }
        dk = (1.0 - mu * mu) * dk - f[k + 1] * f[k + 1] - b[n - k - 2] * b[n - k - 2];
    }
    a.iter().all(|v| v.is_finite()).then_some(a)
}

/// Roots of `c[0] z^p + c[1] z^(p-1) + ... + c[p]` by the Aberth-Ehrlich
/// method, polished with Newton steps on the same polynomial. `None` when a
/// root's residual stays above rounding level.
fn poly_roots(c: &[f64]) -> Option<Vec<Complex64>> {
    let p = c.len().checked_sub(1)?;
    if p == 0 || c[0] == 0.0 {
        return Some(Vec::new());
    }
    let eval = |z: Complex64| {
        let mut v = Complex64::new(c[0], 0.0);
        let mut d = Complex64::new(0.0, 0.0);
        for &ck in &c[1..] {
            d = d * z + v;
            v = v * z + ck;
        }
        (v, d)
    };
    let mut z: Vec<Complex64> = (0..p)
        .map(|k| Complex64::from_polar(0.9, TAU * k as f64 / p as f64 + 0.4))
        .collect();
    // Size of the terms of c at |z|, to judge a residual against rounding.
    let scale = |z: Complex64| {
        let r = z.norm();
        c.iter().fold(0.0, |acc, &ck| acc * r + ck.abs())
    };
    // A root is done when its residual is within rounding of zero, or its
    // step is negligible.
    let mut done = vec![false; p];
    for _ in 0..500 {
        let mut all_done = true;
        for k in 0..p {
            if done[k] {
                continue;
            }
            let (v, d) = eval(z[k]);
            if v.norm() <= 1e-13 * scale(z[k]) {
                done[k] = true;
                continue;
            }
            let ratio = v / d;
            let mut sum = Complex64::new(0.0, 0.0);
            for j in 0..p {
                if j != k {
                    sum += 1.0 / (z[k] - z[j]);
                }
            }
            let step = ratio / (1.0 - ratio * sum);
            if !step.re.is_finite() || !step.im.is_finite() {
                all_done = false;
                continue;
            }
            z[k] -= step;
            if step.norm() <= 1e-14 * z[k].norm().max(1.0) {
                done[k] = true;
            } else {
                all_done = false;
            }
        }
        if all_done {
            break;
        }
    }
    // Newton steps on the same polynomial; then every residual must be small.
    for root in z.iter_mut() {
        for _ in 0..2 {
            let (v, d) = eval(*root);
            let step = v / d;
            if step.re.is_finite() && step.im.is_finite() && step.norm() < 1e-3 {
                *root -= step;
            }
        }
    }
    let good = z
        .iter()
        .all(|&r| r.re.is_finite() && r.im.is_finite() && eval(r).0.norm() <= 1e-9 * scale(r));
    good.then_some(z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_of_known_polynomial() {
        // (z - 0.5)(z^2 - 2 r cos(w) z + r^2) with r = 0.9, w = 1.
        let (r, w) = (0.9f64, 1.0f64);
        let quad = [1.0, -2.0 * r * w.cos(), r * r];
        let c = [1.0, quad[1] - 0.5, quad[2] - 0.5 * quad[1], -0.5 * quad[2]];
        let roots = poly_roots(&c).unwrap();
        assert_eq!(roots.len(), 3);
        let upper = roots.iter().find(|z| z.im > 0.1).unwrap();
        assert!((upper.norm() - r).abs() < 1e-10);
        assert!((upper.arg() - w).abs() < 1e-10);
        assert!(roots
            .iter()
            .any(|z| (z.re - 0.5).abs() < 1e-10 && z.im.abs() < 1e-10));
    }

    #[test]
    fn burg_finds_an_ar2_resonance() {
        // x[n] = 2 r cos(w) x[n-1] - r^2 x[n-2] + e[n].
        let (r, w) = (0.95f64, 0.6f64);
        let mut seed = 12345u64;
        let mut x = vec![0.0f64; 4000];
        for n in 2..x.len() {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let e = ((seed >> 11) as f64 / (1u64 << 53) as f64) - 0.5;
            x[n] = 2.0 * r * w.cos() * x[n - 1] - r * r * x[n - 2] + e;
        }
        let a = burg(&x, 2).unwrap();
        assert!((a[1] + 2.0 * r * w.cos()).abs() < 0.02, "{a:?}");
        assert!((a[2] - r * r).abs() < 0.02, "{a:?}");
    }
}
