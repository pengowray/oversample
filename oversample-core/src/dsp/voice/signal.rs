//! The decimated signal and the FFT plans that every measure reads from.

use super::Setup;
use crate::dsp::filters::decimate;
use realfft::num_complex::Complex64;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Decimated samples per decimation block.
pub(super) const DECIM_BLOCK: usize = 8192;
/// Decimated samples of warm-up before each decimation block. The 8th-order
/// Butterworth in `decimate` settles in about 30.
const DECIM_WARMUP: usize = 256;

/// Part of the decimated signal; zero outside the recording.
pub(super) struct Signal {
    pub(super) start: usize,
    pub(super) data: Vec<f32>,
    pub(super) n_dec: usize,
}

impl Signal {
    pub(super) fn at(&self, j: isize) -> f64 {
        if j < 0 || j as usize >= self.n_dec {
            return 0.0;
        }
        let j = j as usize;
        debug_assert!(j >= self.start && j < self.start + self.data.len());
        self.data
            .get(j.wrapping_sub(self.start))
            .copied()
            .unwrap_or(0.0) as f64
    }
}

/// Decimated samples `d0..d1`, computed in fixed blocks of the output so the
/// values do not depend on `d0` and `d1`.
pub(super) fn decimated_span(
    samples: &[f32],
    sample_rate: u32,
    m: usize,
    d0: usize,
    d1: usize,
) -> Vec<f32> {
    if m <= 1 {
        return samples[d0..d1].to_vec();
    }
    let target = sample_rate / m as u32;
    let mut out = Vec::with_capacity(d1 - d0);
    let mut k = d0 / DECIM_BLOCK;
    while k * DECIM_BLOCK < d1 {
        let b_lo = k * DECIM_BLOCK;
        let b_hi = (k + 1) * DECIM_BLOCK;
        let in_lo = b_lo.saturating_sub(DECIM_WARMUP) * m;
        let in_hi = (b_hi * m).min(samples.len());
        let dec = decimate(&samples[in_lo..in_hi], sample_rate, target);
        let first = in_lo / m;
        for j in b_lo.max(d0)..b_hi.min(d1) {
            out.push(dec[j - first]);
        }
        k += 1;
    }
    out
}

/// FFT plans and buffers for one call.
pub(super) struct Ffts {
    pitch_fwd: Arc<dyn RealToComplex<f64>>,
    pitch_inv: Arc<dyn ComplexToReal<f64>>,
    spec_fwd: Arc<dyn RealToComplex<f64>>,
    pitch_len: usize,
    spec_len: usize,
}

impl Ffts {
    pub(super) fn new(setup: &Setup) -> Self {
        let mut planner = RealFftPlanner::<f64>::new();
        Self {
            pitch_fwd: planner.plan_fft_forward(setup.pitch_fft_len),
            pitch_inv: planner.plan_fft_inverse(setup.pitch_fft_len),
            spec_fwd: planner.plan_fft_forward(setup.spec_fft_len),
            pitch_len: setup.pitch_fft_len,
            spec_len: setup.spec_fft_len,
        }
    }

    /// Autocorrelation of `x` (zero-padded), for the lags that the circular
    /// FFT leaves exact: 0 to FFT length minus `x.len()`.
    pub(super) fn autocorrelation(&mut self, x: &[f64]) -> Vec<f64> {
        let n = self.pitch_len;
        let mut buf = vec![0.0; n];
        buf[..x.len()].copy_from_slice(x);
        let mut spec = self.pitch_fwd.make_output_vec();
        let _ = self.pitch_fwd.process(&mut buf, &mut spec);
        for c in spec.iter_mut() {
            *c = Complex64::new(c.norm_sqr(), 0.0);
        }
        let mut out = vec![0.0; n];
        let _ = self.pitch_inv.process(&mut spec, &mut out);
        out.truncate(n - x.len());
        out.iter_mut().for_each(|v| *v /= n as f64);
        out
    }

    /// Power in each bin from 0 Hz to Nyquist.
    pub(super) fn power_spectrum(&mut self, x: &[f64]) -> Vec<f64> {
        let mut buf = vec![0.0; self.spec_len];
        buf[..x.len()].copy_from_slice(x);
        let mut spec = self.spec_fwd.make_output_vec();
        let _ = self.spec_fwd.process(&mut buf, &mut spec);
        spec.iter().map(|c| c.norm_sqr()).collect()
    }
}
