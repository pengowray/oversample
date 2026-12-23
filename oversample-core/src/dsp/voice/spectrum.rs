//! Spectral centroid, harmonic tilt and harmonic count of a voiced frame.

use super::gates::R_MARGIN;
use super::signal::{Ffts, Signal};
use super::{Formant, Setup, HARMONIC_FLOOR_MAX_R};
use std::f64::consts::{PI, TAU};

/// Bandwidths of F1 to F3 in an adult's vowels, in Hz. The measured ones are
/// not used, because at high pitches they are often far too narrow.
const TYPICAL_BANDWIDTHS_HZ: [f64; 3] = [80.0, 100.0, 150.0];
/// Harmonics 1 and 2 are compared only where F1 is at least this many times
/// the pitch. See `voice_h1_h2_is_the_sources` in `tests/voice.rs`.
const MIN_F1_OVER_F0: f64 = 2.4;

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
        // Harmonics 1 and 2, when both are clear of the noise.
        let h1_h2 = match pts[..] {
            [h1, h2, ..] if h1.1.min(h2.1) >= 10.0 * noise_floor.log10() => Some(h1.1 - h2.1),
            _ => None,
        };
        Shape {
            centroid,
            tilt,
            harmonics,
            h1_h2,
        }
    }

    /// The level of harmonic 1 over harmonic 2 in the sound of the vocal
    /// cords: `measured` (from [`Shape`]) without what the formants F1 to F3
    /// add to each. That is up to 19 dB, so without this the value says more
    /// about the vowel than about the voice (Iseli and Alwan 2004).
    ///
    /// `None` when F1 is too near harmonic 2 to know how much it adds: see
    /// [`MIN_F1_OVER_F0`].
    pub(super) fn source_h1_h2(&self, measured: f64, f0: f64, formants: &[Formant]) -> Option<f32> {
        let [f1, f2, f3, ..] = formants else {
            return None;
        };
        if (f1.freq_hz as f64) < MIN_F1_OVER_F0 * f0 {
            return None;
        }
        let scale = self.params.formant_ceiling_hz as f64 / 5500.0;
        let added: f64 = [f1, f2, f3]
            .into_iter()
            .zip(TYPICAL_BANDWIDTHS_HZ)
            .map(|(f, bandwidth)| {
                let gain = |freq| self.resonance_db(f.freq_hz as f64, bandwidth * scale, freq);
                gain(f0) - gain(2.0 * f0)
            })
            .sum();
        Some((measured - added) as f32)
    }

    /// Gain at `freq` of a formant, in dB over its gain at 0 Hz.
    fn resonance_db(&self, formant_hz: f64, bandwidth_hz: f64, freq: f64) -> f64 {
        let r = (-PI * bandwidth_hz / self.fs).exp();
        let at = TAU * formant_hz / self.fs;
        let w = TAU * freq / self.fs;
        let part = |a: f64| 1.0 - 2.0 * r * a.cos() + r * r;
        10.0 * (part(at) * part(at) / (part(w - at) * part(w + at))).log10()
    }
}

/// Spectrum measures of a voiced frame.
pub(super) struct Shape {
    pub(super) centroid: Option<f32>,
    pub(super) tilt: Option<f32>,
    pub(super) harmonics: u32,
    /// Level of harmonic 1 over harmonic 2, in dB.
    pub(super) h1_h2: Option<f64>,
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
