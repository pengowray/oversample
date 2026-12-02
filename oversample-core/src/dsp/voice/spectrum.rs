//! Spectral centroid, harmonic tilt and harmonic count of a voiced frame.

use super::gates::R_MARGIN;
use super::signal::{Ffts, Signal};
use super::{Setup, HARMONIC_FLOOR_MAX_R};

impl Setup {
    /// Spectral centroid, harmonic tilt and harmonic count of a voiced frame.
    pub(super) fn spectrum_shape(
        &self,
        sig: &Signal,
        frame: usize,
        f0: f64,
        r: f64,
        ffts: &mut Ffts,
    ) -> Shape {
        let len = self.gauss.len();
        let start = self.window_start(frame, len);
        let mean = (0..len as isize).map(|k| sig.at(start + k)).sum::<f64>() / len as f64;
        let x: Vec<f64> = (0..len)
            .map(|k| (sig.at(start + k as isize) - mean) * self.gauss[k])
            .collect();
        let power = ffts.power_spectrum(&x);
        let bin_hz = self.fs / self.spec_fft_len as f64;
        let lo_bin = (self.params.f0_min_hz as f64 / bin_hz).ceil() as usize;
        let hi_bin = ((self.top_hz / bin_hz).floor() as usize).min(power.len() - 1);
        let (mut num, mut den) = (0.0, 0.0);
        for (k, p) in power.iter().enumerate().take(hi_bin + 1).skip(lo_bin) {
            num += k as f64 * bin_hz * p;
            den += p;
        }
        let centroid = (den > 0.0).then(|| (num / den) as f32);

        // Harmonic peaks: the strongest bin within a quarter of f0 of each
        // harmonic.
        let mut pts: Vec<(f64, f64, f64)> = Vec::new();
        // Noise per bin: the share of the power that is not periodic, by
        // the HNR, spread over every bin. The HNR is capped: near 1 the
        // correlation is not exact enough to give the noise.
        let mean = power.iter().sum::<f64>() / power.len() as f64;
        let r = r.clamp(R_MARGIN, HARMONIC_FLOOR_MAX_R);
        let noise_floor = (1.0 - r) * mean * 10f64.powf(self.params.harmonic_min_db as f64 / 10.0);
        let mut harmonics = 0u32;
        let mut h = 1usize;
        while h as f64 * f0 <= self.top_hz {
            let centre = h as f64 * f0;
            let a = ((centre - f0 / 4.0) / bin_hz).ceil().max(0.0) as usize;
            let b = (((centre + f0 / 4.0) / bin_hz).floor() as usize).min(power.len() - 1);
            let peak = power[a.min(b)..=b].iter().copied().fold(0.0, f64::max);
            if peak > 0.0 {
                pts.push((centre.log2(), 10.0 * peak.log10(), 1.0 / h as f64));
            }
            // A harmonic peaks inside its range. A maximum at either end is
            // the skirt of a neighbouring harmonic (a 120 Hz tone 40 dB over
            // the noise counted its second harmonic that way).
            let a = a.min(b);
            let at = a + power[a..=b]
                .iter()
                .enumerate()
                .fold(
                    (0, 0.0),
                    |acc, (k, &p)| if p > acc.1 { (k, p) } else { acc },
                )
                .0;
            if peak >= noise_floor && peak > 0.0 && at > a && at < b {
                harmonics += 1;
            }
            h += 1;
        }
        let tilt = (pts.len() >= 3)
            .then(|| weighted_slope(&pts))
            .flatten()
            .map(|s| s as f32);
        Shape {
            centroid,
            tilt,
            harmonics,
        }
    }
}

/// Spectrum measures of a voiced frame.
pub(super) struct Shape {
    pub(super) centroid: Option<f32>,
    pub(super) tilt: Option<f32>,
    pub(super) harmonics: u32,
}

/// Slope of a weighted least-squares line through (x, y, weight) points.
fn weighted_slope(pts: &[(f64, f64, f64)]) -> Option<f64> {
    let w: f64 = pts.iter().map(|p| p.2).sum();
    let mx = pts.iter().map(|p| p.0 * p.2).sum::<f64>() / w;
    let my = pts.iter().map(|p| p.1 * p.2).sum::<f64>() / w;
    let sxx: f64 = pts.iter().map(|p| p.2 * (p.0 - mx).powi(2)).sum();
    let sxy: f64 = pts.iter().map(|p| p.2 * (p.0 - mx) * (p.1 - my)).sum();
    (sxx > 0.0).then(|| sxy / sxx).filter(|s| s.is_finite())
}
