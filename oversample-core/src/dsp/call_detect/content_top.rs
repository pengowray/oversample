//! Finding where a recording's content stops below its Nyquist frequency.
//!
//! MP3 and AAC encoders drop everything above a cutoff (often 15 to 19 kHz),
//! and an upsampled recording holds nothing above its first Nyquist
//! frequency. Above such a cutoff the level is far below the rest of the
//! recording, so the few stray frames an encoder lets through stand a long
//! way above the noise floor there and the detector reports them as calls.
//! [`ContentTopEstimator`] finds the cutoff so the scan can stop its
//! detection band below it.
//!
//! The estimator takes each bin's median level over time, which the stray
//! frames do not move, and looks for the lowest frequency `c` where every bin
//! from `c` up to Nyquist is at least [`DROP_DB`] below the median of the
//! bins just under `c` (a stretch [`BELOW_FRACTION`] of Nyquist wide). A
//! cutoff filter gives a drop like that within a few bins. A microphone's
//! falling response does not: it loses that much only over a much wider
//! stretch. That `c` is where the drop ends. The frames an encoder lets
//! through are as common on the way down, so the cutoff reported is where
//! the drop starts: the lowest bin below `c` that is [`KNEE_DB`] under the
//! stretch below it.
//!
//! A long recording does not need reading in full: [`sample_plan`] gives
//! short pieces spread evenly over it.

use super::scan::CallScanParams;
use super::spectrum::{SpectrumAnalyzer, MIN_DB};
use super::FrameConfig;

/// How far below the bins under the cutoff every bin above it must be, in dB.
pub const DROP_DB: f32 = 25.0;
/// Width of the stretch under the cutoff whose median is compared, as a
/// fraction of Nyquist.
pub const BELOW_FRACTION: f32 = 0.15;
/// A bin this far below the stretch under it is part of the drop, in dB.
pub const KNEE_DB: f32 = 6.0;
/// Columns needed before a cutoff is reported.
const MIN_COLUMNS: u32 = 50;
/// Length of each piece [`sample_plan`] gives, in seconds.
const PIECE_SECS: f64 = 0.25;
/// Most pieces [`sample_plan`] gives.
const MAX_PIECES: u64 = 120;

const DB_BUCKETS: usize = 256;
const DB_TOP: f32 = 56.0;

/// The pieces of a recording to feed the estimator, as (start sample,
/// length): the whole recording when it is short, otherwise
/// [`MAX_PIECES`] pieces of [`PIECE_SECS`] spread evenly over it.
pub fn sample_plan(total_samples: u64, sample_rate: u32) -> Vec<(u64, usize)> {
    let piece = ((PIECE_SECS * sample_rate as f64) as u64).max(1);
    if total_samples <= piece * MAX_PIECES {
        if total_samples == 0 {
            return Vec::new();
        }
        return vec![(0, total_samples as usize)];
    }
    let stride = (total_samples - piece) / (MAX_PIECES - 1);
    (0..MAX_PIECES)
        .map(|i| (i * stride, piece as usize))
        .collect()
}

/// Collects each bin's levels over time and reports where content stops.
pub struct ContentTopEstimator {
    analyzer: SpectrumAnalyzer,
    bins: usize,
    /// Per bin, a count of columns at each whole dB.
    counts: Vec<u32>,
    columns: u32,
}

impl ContentTopEstimator {
    pub fn new(sample_rate: u32) -> Self {
        let frame = FrameConfig::for_rate(sample_rate);
        let mut analyzer = SpectrumAnalyzer::new(sample_rate as f32, frame.fft_size);
        analyzer.set_hop(frame.hop);
        let bins = frame.fft_size / 2 + 1;
        Self {
            analyzer,
            bins,
            counts: vec![0; bins * DB_BUCKETS],
            columns: 0,
        }
    }

    /// Add one piece. Pieces need not follow on from each other.
    pub fn push_piece(&mut self, samples: &[f32]) {
        self.begin_piece();
        self.push(samples);
    }

    /// What is pushed next does not follow on from what was pushed before.
    pub fn begin_piece(&mut self) {
        self.analyzer.reset();
    }

    /// Add more of a piece.
    pub fn push(&mut self, samples: &[f32]) {
        let Self {
            analyzer,
            bins,
            counts,
            columns,
        } = self;
        analyzer.push(samples, |column| {
            // Digital silence says nothing about where content stops.
            if column.is_silent() {
                return;
            }
            *columns += 1;
            for (k, &db) in column.db.iter().enumerate().take(*bins) {
                let bucket = (DB_TOP - db.max(MIN_DB)).clamp(0.0, (DB_BUCKETS - 1) as f32);
                counts[k * DB_BUCKETS + bucket as usize] += 1;
            }
        });
    }

    /// Each bin's median level, in dB (to the nearest dB).
    fn medians(&self) -> Vec<f32> {
        let half = self.columns / 2;
        (0..self.bins)
            .map(|k| {
                let row = &self.counts[k * DB_BUCKETS..(k + 1) * DB_BUCKETS];
                // Buckets run from loud to quiet; walk up from the quiet end.
                let mut seen = 0u32;
                for (bucket, &n) in row.iter().enumerate().rev() {
                    seen += n;
                    if seen > half {
                        return DB_TOP - bucket as f32;
                    }
                }
                MIN_DB
            })
            .collect()
    }

    /// The frequency content stops at, in Hz, or `None` when it reaches
    /// Nyquist (or too little was pushed to tell).
    pub fn finish(&self) -> Option<f32> {
        if self.columns < MIN_COLUMNS {
            return None;
        }
        content_top_bin(&self.medians()).map(|c| c as f32 * self.analyzer.bin_hz())
    }
}

/// The lowest bin `c` where every bin from `c` up is at least [`DROP_DB`]
/// below the median of the stretch of bins just under `c`.
fn content_top_bin(medians: &[f32]) -> Option<usize> {
    let last = medians.len().checked_sub(1)?;
    let width = ((last as f32 * BELOW_FRACTION).round() as usize).max(3);
    if last < width + 2 {
        return None;
    }
    // Loudest median from each bin up to Nyquist.
    let mut max_above = vec![MIN_DB; medians.len()];
    let mut running = f32::NEG_INFINITY;
    for k in (0..=last).rev() {
        running = running.max(medians[k]);
        max_above[k] = running;
    }
    let mut window = Vec::with_capacity(width);
    let mut below = |c: usize| {
        window.clear();
        window.extend_from_slice(&medians[c - width..c]);
        window.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        window[width / 2]
    };
    let bottom = (width..=last).find(|&c| below(c) - max_above[c] >= DROP_DB)?;
    // `bottom` is where the drop ends. Go down to where it starts: past each
    // bin that is already [`KNEE_DB`] below the stretch under it, at most one
    // stretch's width, so a spectrum that only slopes is not followed down.
    let mut top = bottom;
    while top > width && bottom - top < width && below(top - 1) - medians[top - 1] >= KNEE_DB {
        top -= 1;
    }
    Some(top)
}

/// Where content stops in samples already in memory; see [`sample_plan`].
pub fn content_top_hz(samples: &[f32], sample_rate: u32) -> Option<f32> {
    let mut estimator = ContentTopEstimator::new(sample_rate);
    for (start, len) in sample_plan(samples.len() as u64, sample_rate) {
        let start = start as usize;
        estimator.push_piece(&samples[start..(start + len).min(samples.len())]);
    }
    estimator.finish()
}

/// `params` for a scan of these samples: for a file decoded from a lossy
/// codec, the detection band stops where the file's content stops.
///
/// Only lossy files get this. A recorder's own filter near Nyquist gives the
/// same drop, but real calls reach into that filter's edge and stand out
/// there, and stopping the band below it lost most of the calls in two
/// uncompressed 96 kHz fruit bat recordings (XC1064985, XC1064996).
pub fn scan_params_for(
    samples: &[f32],
    sample_rate: u32,
    lossy: bool,
    params: &CallScanParams,
) -> CallScanParams {
    let mut params = params.clone();
    if lossy {
        if let Some(top) = content_top_hz(samples, sample_rate) {
            params.band_hi_hz = Some(params.band_hi_hz.map_or(top, |hi| hi.min(top)));
        }
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::test_util::noise;

    /// Noise with everything above `cutoff_hz` removed by an FFT brick wall,
    /// plus noise 100 dB lower across the whole band.
    fn cut_noise(rate: u32, cutoff_hz: f32, seconds: usize) -> Vec<f32> {
        use realfft::RealFftPlanner;
        let n = rate as usize * seconds;
        let mut x = noise(0.1, n, 7);
        let mut planner = RealFftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(n);
        let inv = planner.plan_fft_inverse(n);
        let mut spec = fwd.make_output_vec();
        fwd.process(&mut x, &mut spec).unwrap();
        let first = (cutoff_hz / (rate as f32 / n as f32)) as usize;
        for v in &mut spec[first..] {
            *v = Default::default();
        }
        inv.process(&mut spec, &mut x).unwrap();
        let floor = noise(1e-6, n, 11);
        x.iter()
            .zip(&floor)
            .map(|(a, b)| a / n as f32 + b)
            .collect()
    }

    #[test]
    fn a_cutoff_is_found_within_a_bin_or_two() {
        for (rate, cutoff) in [(44_100, 16_000.0), (48_000, 19_000.0), (44_100, 10_000.0)] {
            let top = content_top_hz(&cut_noise(rate, cutoff, 3), rate)
                .unwrap_or_else(|| panic!("{rate} Hz, cutoff {cutoff}: none found"));
            assert!(
                (top - cutoff).abs() <= 1_200.0,
                "{rate} Hz, cutoff {cutoff}: found {top}"
            );
        }
    }

    #[test]
    fn noise_up_to_nyquist_has_no_cutoff() {
        for rate in [44_100, 192_000, 384_000] {
            assert_eq!(
                content_top_hz(&noise(0.1, rate as usize * 2, 3), rate),
                None
            );
        }
    }

    #[test]
    fn a_falling_spectrum_has_no_cutoff() {
        // 12 dB per octave, as a microphone's response might fall.
        let rate = 192_000;
        let mut x = noise(0.1, rate as usize * 2, 5);
        let (mut a, mut b) = (0.0f32, 0.0f32);
        for v in &mut x {
            a += 0.05 * (*v - a);
            b += 0.05 * (a - b);
            *v = b;
        }
        assert_eq!(content_top_hz(&x, rate), None);
    }

    #[test]
    fn silence_and_short_input_have_no_cutoff() {
        assert_eq!(content_top_hz(&vec![0.0; 44_100], 44_100), None);
        assert_eq!(content_top_hz(&[], 44_100), None);
        assert_eq!(content_top_hz(&noise(0.1, 500, 1), 44_100), None);
    }

    #[test]
    fn only_lossy_files_get_a_lower_band_top() {
        let x = cut_noise(44_100, 16_000.0, 3);
        let params = CallScanParams::default();
        assert_eq!(scan_params_for(&x, 44_100, false, &params), params);
        let lossy = scan_params_for(&x, 44_100, true, &params);
        assert!(lossy.band_hi_hz.is_some_and(|hi| hi < 17_500.0));
    }

    #[test]
    fn the_plan_covers_a_short_file_whole_and_spreads_over_a_long_one() {
        assert_eq!(sample_plan(0, 44_100), vec![]);
        assert_eq!(sample_plan(44_100, 44_100), vec![(0, 44_100)]);
        let total = 44_100 * 3_600;
        let plan = sample_plan(total, 44_100);
        assert_eq!(plan.len(), 120);
        assert_eq!(plan[0].0, 0);
        let (start, len) = plan[119];
        assert!(start + len as u64 <= total && start + len as u64 > total - 44_100);
    }
}
