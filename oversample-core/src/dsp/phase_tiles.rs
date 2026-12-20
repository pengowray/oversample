//! The data of spectrogram tiles coloured by phase: the phase of each bin, or
//! how much it differs from the phase expected after the last frame.

use crate::dsp::fft::{hann_window, plan_fft_forward};
use realfft::num_complex::Complex;
use std::f32::consts::PI;

type Complex32 = Complex<f32>;

/// `x` radians as the same angle from -PI to PI.
fn wrap_to_pi(x: f32) -> f32 {
    let tau = 2.0 * PI;
    let x = x % tau;
    if x > PI {
        x - tau
    } else if x < -PI {
        x + tau
    } else {
        x
    }
}

/// Compute phase coherence tile data for a range of audio samples.
///
/// Returns a `PreRendered` with absolute dB values and phase deviation shifts
/// for deferred compositing at render time.
///
/// `samples`: raw audio covering at least `(col_count + 1) * hop_size + fft_size` samples.
/// `col_count`: number of output columns (typically 256 / TILE_COLS).
/// `fft_size`, `hop_size`: STFT parameters matching the main spectrogram.
pub fn compute_tile_phase_data(
    samples: &[f32],
    col_count: usize,
    fft_size: usize,
    hop_size: usize,
) -> crate::types::PreRendered {
    use crate::canvas::colors::magnitude_to_db;

    // Compute complex STFT frames. We need col_count + 1 frames to produce
    // col_count phase-deviation columns (deviation between consecutive frames).
    let n_frames_needed = col_count + 1;
    let fft = plan_fft_forward(fft_size);
    let window = hann_window(fft_size);
    let n_bins = fft_size / 2 + 1;

    let mut frames: Vec<Vec<Complex32>> = Vec::with_capacity(n_frames_needed);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();

    for f_idx in 0..n_frames_needed {
        let pos = f_idx * hop_size;
        if pos + fft_size > samples.len() {
            break;
        }
        for (inp, (&s, &w)) in input
            .iter_mut()
            .zip(samples[pos..pos + fft_size].iter().zip(window.iter()))
        {
            *inp = s * w;
        }
        fft.process(&mut input, &mut spectrum).expect("FFT failed");
        frames.push(spectrum.to_vec());
    }

    let actual_cols = if frames.len() >= 2 {
        frames.len() - 1
    } else {
        0
    };
    let width = actual_cols.max(1) as u32;
    let height = n_bins as u32;
    let total = (width as usize) * (height as usize);
    let mut db_data = vec![f32::NEG_INFINITY; total];
    let mut flow_shifts = vec![0.0f32; total];

    for col in 0..actual_cols {
        let frame_prev = &frames[col];
        let frame_curr = &frames[col + 1];

        for k in 0..n_bins {
            let mag = frame_curr[k].norm();
            let mag_prev = frame_prev[k].norm();

            let row = n_bins - 1 - k;
            let idx = row * width as usize + col;

            // Store magnitude as absolute dB
            db_data[idx] = magnitude_to_db(mag);

            // Gate: skip very quiet bins — phase is undefined there
            if mag < 1e-8 || mag_prev < 1e-8 {
                flow_shifts[idx] = 0.0; // neutral
            } else {
                // Expected phase advance at bin k per hop
                let expected = 2.0 * PI * k as f32 * hop_size as f32 / fft_size as f32;
                // Actual phase advance: arg(X[t+1] · conj(X[t]))
                let cross = frame_curr[k] * frame_prev[k].conj();
                let actual = cross.arg();
                let deviation = wrap_to_pi(actual - expected);

                // Normalize deviation from [-PI, PI] to [-1.0, 1.0]
                flow_shifts[idx] = deviation / PI;
            }
        }
    }

    crate::types::PreRendered {
        width,
        height,
        pixels: Vec::new(),
        db_data,
        flow_shifts,
        smear: Vec::new(),
    }
}

/// Compute instantaneous phase angle tile data.
///
/// Unlike `compute_tile_phase_data` which stores inter-frame phase *deviation*,
/// this stores the raw phase angle of each bin in each frame, normalized to
/// [-1.0, 1.0] (from [-PI, PI]). Hue is mapped from the phase angle.
pub fn compute_tile_phase_angle_data(
    samples: &[f32],
    col_count: usize,
    fft_size: usize,
    hop_size: usize,
) -> crate::types::PreRendered {
    use crate::canvas::colors::magnitude_to_db;

    let fft = plan_fft_forward(fft_size);
    let window = hann_window(fft_size);
    let n_bins = fft_size / 2 + 1;

    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();

    let mut actual_cols = 0usize;
    let width = col_count.max(1) as u32;
    let height = n_bins as u32;
    let total = (width as usize) * (height as usize);
    let mut db_data = vec![f32::NEG_INFINITY; total];
    let mut flow_shifts = vec![0.0f32; total];

    for col in 0..col_count {
        let pos = col * hop_size;
        if pos + fft_size > samples.len() {
            break;
        }
        for (inp, (&s, &w)) in input
            .iter_mut()
            .zip(samples[pos..pos + fft_size].iter().zip(window.iter()))
        {
            *inp = s * w;
        }
        fft.process(&mut input, &mut spectrum).expect("FFT failed");

        for (k, spec_bin) in spectrum.iter().enumerate().take(n_bins) {
            let mag = spec_bin.norm();
            let row = n_bins - 1 - k;
            let idx = row * width as usize + col;

            db_data[idx] = magnitude_to_db(mag);

            // Store instantaneous phase normalized to [-1, 1]
            if mag < 1e-8 {
                flow_shifts[idx] = 0.0;
            } else {
                flow_shifts[idx] = spec_bin.arg() / PI;
            }
        }
        actual_cols += 1;
    }

    let final_width = actual_cols.max(1) as u32;
    // If we computed fewer columns than expected, truncate
    if final_width < width {
        let fw = final_width as usize;
        let fh = height as usize;
        let mut new_db = vec![f32::NEG_INFINITY; fw * fh];
        let mut new_shifts = vec![0.0f32; fw * fh];
        for row in 0..fh {
            for col in 0..fw {
                new_db[row * fw + col] = db_data[row * (width as usize) + col];
                new_shifts[row * fw + col] = flow_shifts[row * (width as usize) + col];
            }
        }
        db_data = new_db;
        flow_shifts = new_shifts;
    }

    crate::types::PreRendered {
        width: final_width,
        height,
        pixels: Vec::new(),
        db_data,
        flow_shifts,
        smear: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_to_pi_clamps_into_canonical_range() {
        assert!((wrap_to_pi(0.0) - 0.0).abs() < 1e-6);
        assert!((wrap_to_pi(PI - 0.01) - (PI - 0.01)).abs() < 1e-5);
        // 3π/2 → -π/2 after wrap.
        assert!((wrap_to_pi(1.5 * PI) - (-0.5 * PI)).abs() < 1e-5);
        // -3π/2 → π/2.
        assert!((wrap_to_pi(-1.5 * PI) - 0.5 * PI).abs() < 1e-5);
    }
}
