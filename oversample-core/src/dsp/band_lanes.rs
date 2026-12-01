//! Frequency bands for the Wave view's "Stacked bands" mode: one lane per band
//! from 0 Hz to the Nyquist frequency, each showing that band's waveform.
//!
//! [`band_lane_edges`] picks the bands. [`band_peak_frames`] measures each
//! band's level in short FFT frames, for views too wide to filter every
//! sample (the waveform itself comes from
//! [`crate::dsp::filters::split_bands_fft`]).

use crate::dsp::fft::{hann_window, plan_fft_forward};

/// Band widths to choose from, in Hz.
pub const LANE_STEPS_HZ: [f64; 6] = [1_000.0, 2_000.0, 5_000.0, 10_000.0, 20_000.0, 50_000.0];

/// The lane count to aim for, and the range that counts as close enough.
const TARGET_LANES: usize = 10;
const MIN_GOOD_LANES: usize = 8;
const MAX_GOOD_LANES: usize = 12;

/// A top band narrower than this share of a step joins the band below it,
/// so a 44.1 kHz file has 20–22.05 kHz as its top band, not 22–22.05 kHz.
const MERGE_SHARE: f64 = 0.25;

/// Number of lanes from 0 Hz to `nyquist_hz` with bands `step_hz` wide.
pub fn lane_count(nyquist_hz: f64, step_hz: f64) -> usize {
    if nyquist_hz <= 0.0 || step_hz <= 0.0 {
        return 1;
    }
    let full = (nyquist_hz / step_hz + 1e-9).floor() as usize;
    let rest = nyquist_hz - full as f64 * step_hz;
    let n = if rest >= MERGE_SHARE * step_hz {
        full + 1
    } else {
        full
    };
    n.max(1)
}

/// The band width for a file with this Nyquist frequency: the step from
/// [`LANE_STEPS_HZ`] whose lane count is in 8 to 12 and nearest 10. When no
/// step gives 8 to 12 lanes, the step whose count is nearest 10. Ties go to
/// the narrower step (more lanes).
pub fn band_lane_step_hz(nyquist_hz: f64) -> f64 {
    let score = |step: f64| {
        let n = lane_count(nyquist_hz, step);
        let in_range = (MIN_GOOD_LANES..=MAX_GOOD_LANES).contains(&n);
        (!in_range, n.abs_diff(TARGET_LANES))
    };
    let mut best = LANE_STEPS_HZ[0];
    for &step in &LANE_STEPS_HZ[1..] {
        // Strictly better only, so ties keep the narrower step.
        if score(step) < score(best) {
            best = step;
        }
    }
    best
}

/// Band edges in Hz from 0 to `nyquist_hz`, lowest first: `[0, step, 2 step,
/// ..., nyquist]`. Band `k` runs from `edges[k]` to `edges[k + 1]`.
pub fn band_lane_edges(nyquist_hz: f64) -> Vec<f64> {
    let step = band_lane_step_hz(nyquist_hz);
    let n = lane_count(nyquist_hz, step);
    let mut edges: Vec<f64> = (0..n).map(|k| k as f64 * step).collect();
    edges.push(nyquist_hz.max(0.0));
    edges
}

/// FFT frame length for [`band_peak_frames`]: at least 8 bins per band, and
/// at least 256 samples.
pub fn peak_frame_len(sample_rate: u32, edges: &[f64]) -> usize {
    let narrowest = edges
        .windows(2)
        .map(|w| w[1] - w[0])
        .fold(f64::INFINITY, f64::min);
    if !narrowest.is_finite() || narrowest <= 0.0 {
        return 256;
    }
    let want = (8.0 * sample_rate as f64 / narrowest).ceil() as usize;
    want.next_power_of_two().clamp(256, 4096)
}

/// Each band's peak level in Hann-windowed frames of `frame_len` samples,
/// one frame every `frame_len / 2` samples starting at sample 0. Returns
/// `[band][frame]`, with `edges.len() - 1` bands and
/// `(len - frame_len) / hop + 1` frames (none when `len < frame_len`). Frame
/// `k` is centred on sample `k * hop + frame_len / 2`.
///
/// The level is the band's RMS within the frame times √2, which equals the
/// amplitude of a steady tone. It reads lower than the true peak for a sound
/// much shorter than the frame.
pub fn band_peak_frames(
    samples: &[f32],
    sample_rate: u32,
    edges: &[f64],
    frame_len: usize,
) -> Vec<Vec<f32>> {
    let n_bands = edges.len().saturating_sub(1).max(1);
    let hop = (frame_len / 2).max(1);
    if samples.len() < frame_len || frame_len < 2 || edges.len() < 2 {
        return vec![Vec::new(); n_bands];
    }
    let frames = (samples.len() - frame_len) / hop + 1;
    let window = hann_window(frame_len);
    let window_power: f32 = window.iter().map(|w| w * w).sum();
    let fft = plan_fft_forward(frame_len);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let num_bins = frame_len / 2 + 1;
    let freq_per_bin = sample_rate as f64 / frame_len as f64;
    // Band of each bin, by its centre frequency (as in split_bands_fft).
    let bin_band: Vec<usize> = (0..num_bins)
        .map(|b| {
            let f = b as f64 * freq_per_bin;
            edges[1..edges.len() - 1]
                .iter()
                .filter(|&&e| e <= f)
                .count()
                .min(n_bands - 1)
        })
        .collect();
    // Parseval: sum of (x w)^2 = (|X0|^2 + 2 sum |Xk|^2 + |XN/2|^2) / N.
    let bin_weight = |b: usize| {
        if b == 0 || b == num_bins - 1 {
            1.0
        } else {
            2.0
        }
    };
    let scale = 1.0 / (frame_len as f32 * window_power);

    let mut out = vec![Vec::with_capacity(frames); n_bands];
    let mut energy = vec![0.0f32; n_bands];
    for k in 0..frames {
        let start = k * hop;
        for (i, (dst, &w)) in input.iter_mut().zip(&window).enumerate() {
            *dst = samples[start + i] * w;
        }
        fft.process(&mut input, &mut spectrum)
            .expect("FFT forward failed");
        energy.fill(0.0);
        for (b, c) in spectrum.iter().enumerate() {
            energy[bin_band[b]] += bin_weight(b) * c.norm_sqr();
        }
        for (band, e) in out.iter_mut().zip(&energy) {
            // mean square = e * scale; peak of a tone = sqrt(2 * mean square)
            band.push((2.0 * e * scale).sqrt());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_for_common_rates() {
        // (sample rate, expected step in kHz, expected lanes)
        let cases = [
            (384_000, 20.0, 10),
            (256_000, 10.0, 13),
            (250_000, 10.0, 13),
            (192_000, 10.0, 10),
            (96_000, 5.0, 10),
            (48_000, 2.0, 12),
            (44_100, 2.0, 11),
            (22_050, 1.0, 11),
            (16_000, 1.0, 8),
            (8_000, 1.0, 4),
            (500_000, 20.0, 13),
        ];
        for (sr, step_khz, lanes) in cases {
            let nyq = sr as f64 / 2.0;
            let step = band_lane_step_hz(nyq);
            assert_eq!(step, step_khz * 1000.0, "{sr} Hz step");
            assert_eq!(band_lane_edges(nyq).len() - 1, lanes, "{sr} Hz lanes");
        }
    }

    #[test]
    fn narrow_top_band_merges_into_the_one_below() {
        let edges = band_lane_edges(22_050.0);
        assert_eq!(edges[edges.len() - 2], 20_000.0);
        assert_eq!(*edges.last().unwrap(), 22_050.0);
        // 192 kHz: 90-96 kHz is 60% of a step, so it stays its own band.
        let edges = band_lane_edges(96_000.0);
        assert_eq!(edges[edges.len() - 2], 90_000.0);
    }

    #[test]
    fn edges_start_at_zero_and_rise() {
        for sr in [8_000u32, 44_100, 96_000, 250_000, 384_000, 500_000] {
            let edges = band_lane_edges(sr as f64 / 2.0);
            assert_eq!(edges[0], 0.0);
            assert!(edges.windows(2).all(|w| w[1] > w[0]), "{sr}: {edges:?}");
        }
    }

    #[test]
    fn peak_frames_measure_a_tone_in_its_band() {
        let sr = 96_000u32;
        let x: Vec<f32> = (0..20_000)
            .map(|i| (0.5 * (std::f64::consts::TAU * 12_500.0 * i as f64 / sr as f64).sin()) as f32)
            .collect();
        let edges = band_lane_edges(sr as f64 / 2.0);
        let frame = peak_frame_len(sr, &edges);
        let peaks = band_peak_frames(&x, sr, &edges, frame);
        assert_eq!(peaks.len(), edges.len() - 1);
        let band = edges.iter().rposition(|&e| e <= 12_500.0).unwrap();
        for (k, frames) in peaks.iter().enumerate() {
            assert_eq!(frames.len(), (x.len() - frame) / (frame / 2) + 1);
            let max = frames.iter().cloned().fold(0.0f32, f32::max);
            if k == band {
                assert!((max - 0.5).abs() < 0.05, "tone band: {max}");
            } else {
                assert!(max < 0.02, "band {k}: {max}");
            }
        }
    }
}
