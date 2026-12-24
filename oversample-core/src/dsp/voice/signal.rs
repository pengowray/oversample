//! The decimated signal and the FFT plans that every measure reads from.

use super::Setup;
use crate::dsp::filters::decimate;
use crate::measure::testing::finish;
use crate::measure::{NoPause, Pace};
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

    /// Decimated samples `lo..hi`, or those of them that there are.
    pub(super) fn slice(&self, lo: usize, hi: usize) -> Vec<f32> {
        (lo..hi).map(|j| self.at(j as isize) as f32).collect()
    }
}

/// A recording's samples, or the part of them that a measurement reads.
#[derive(Clone, Copy)]
pub(super) struct Sound<'a> {
    samples: &'a [f32],
    /// Where `samples` starts in the recording.
    offset: usize,
    /// Samples in the recording.
    pub(super) total: usize,
    pub(super) rate: u32,
}

impl<'a> Sound<'a> {
    pub(super) fn whole(samples: &'a [f32], rate: u32) -> Self {
        Self {
            samples,
            offset: 0,
            total: samples.len(),
            rate,
        }
    }

    pub(super) fn part(samples: &'a [f32], offset: u64, total: u64, rate: u32) -> Self {
        Self {
            samples,
            offset: offset as usize,
            total: total as usize,
            rate,
        }
    }

    /// Samples `lo..hi` of the recording.
    fn slice(&self, lo: usize, hi: usize) -> &'a [f32] {
        let at = |i: usize| i.saturating_sub(self.offset).min(self.samples.len());
        debug_assert!(lo >= self.offset && hi <= self.offset + self.samples.len());
        &self.samples[at(lo)..at(hi)]
    }

    /// Every `m`-th sample after a low-pass: `d0..d1` of the decimated
    /// signal. Computed in fixed blocks of the output, so the values do not
    /// depend on `d0` and `d1`.
    pub(super) fn decimated(&self, m: usize, d0: usize, d1: usize) -> Vec<f32> {
        finish(self.decimated_in_turns(m, d0, d1, &NoPause)).unwrap_or_default()
    }

    /// [`Sound::decimated`], with a pause after each block.
    pub(super) async fn decimated_in_turns(
        &self,
        m: usize,
        d0: usize,
        d1: usize,
        pace: &impl Pace,
    ) -> Option<Vec<f32>> {
        if m <= 1 {
            return Some(self.slice(d0, d1).to_vec());
        }
        let target = self.rate / m as u32;
        let mut out = Vec::with_capacity(d1 - d0);
        let mut k = d0 / DECIM_BLOCK;
        while k * DECIM_BLOCK < d1 {
            let b_lo = k * DECIM_BLOCK;
            let b_hi = (k + 1) * DECIM_BLOCK;
            let in_lo = b_lo.saturating_sub(DECIM_WARMUP) * m;
            // The end of a block does not change what is before it.
            let in_hi = (b_hi.min(d1) * m).min(self.total);
            let dec = decimate(self.slice(in_lo, in_hi), self.rate, target);
            let first = in_lo / m;
            for j in b_lo.max(d0)..b_hi.min(d1) {
                // Shorter only when the sound has fewer samples than it says.
                out.push(dec.get(j - first).copied().unwrap_or(0.0));
            }
            k += 1;
            pace.rest().await?;
        }
        Some(out)
    }
}

/// Samples of the recording before a stretch that [`Sound::decimated`] reads
/// for it.
pub(super) fn decimation_lead(m: usize) -> usize {
    if m <= 1 {
        0
    } else {
        (DECIM_BLOCK + DECIM_WARMUP) * m
    }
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
