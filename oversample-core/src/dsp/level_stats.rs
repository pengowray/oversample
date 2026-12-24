//! Level figures of a run of samples: lowest and highest sample and how often
//! each occurs, samples at full scale, mean (DC offset), RMS, and the level of
//! the quietest 512-sample piece.
//!
//! [`LevelAccumulator`] takes the samples in pieces of any size, so a whole
//! file can be measured while it is read. [`LevelStats::measure`] is the same
//! measurement on one slice.

/// Samples per piece for [`LevelStats::floor_rms`].
pub const FLOOR_PIECE: usize = 512;

/// A sample further from zero than this counts as at full scale: within
/// 0.01 dB of it, so that the highest value of a 16-bit file counts.
pub const FULL_SCALE_SAMPLE: f32 = 0.999;
/// The sound counts as clipped when a sample is over this...
pub(crate) const CLIPPED_PEAK: f32 = 0.9999;
/// ...and at least this many samples are at full scale.
pub(crate) const CLIPPED_SAMPLES: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct LevelStats {
    pub min: f32,
    pub max: f32,
    /// Samples whose value is exactly `min`.
    pub at_min: usize,
    /// Samples whose value is exactly `max`.
    pub at_max: usize,
    /// Samples at or above full scale, on both sides of zero
    /// ([`FULL_SCALE_SAMPLE`]).
    pub at_full_scale: usize,
    /// Largest distance of a sample from the mean, 1.0 = full scale.
    pub peak: f64,
    pub rms: f64,
    /// Mean of the samples.
    pub dc: f64,
    /// RMS of the quietest piece of 512 samples, about that piece's own
    /// mean. Pieces whose samples are all equal (digital silence) are left
    /// out. `None` when no piece qualifies.
    pub floor_rms: Option<f64>,
    pub samples: usize,
}

impl LevelStats {
    pub fn measure(samples: &[f32]) -> Option<Self> {
        let mut acc = LevelAccumulator::new();
        acc.push(samples);
        acc.stats()
    }

    /// The largest sample size from zero, 1.0 = full scale. Unlike
    /// [`peak`](Self::peak), not measured from the mean.
    pub fn raw_peak(&self) -> f32 {
        self.min.abs().max(self.max.abs())
    }

    /// Five or more samples are at full scale. The same rule as
    /// `wsnr::detect_clipping`.
    pub fn is_clipped(&self) -> bool {
        self.raw_peak() > CLIPPED_PEAK && self.at_full_scale >= CLIPPED_SAMPLES
    }

    /// The offset is large enough to mention: over 1% of full scale, or over
    /// 5% of the average level, in at least 10,000 samples.
    pub fn dc_notable(&self) -> bool {
        self.samples > 10_000
            && (self.dc.abs() > 0.01 || (self.rms > 0.0 && self.dc.abs() / self.rms > 0.05))
    }
}

/// Builds [`LevelStats`] from samples given a piece at a time. The result is
/// the same as [`LevelStats::measure`] on all the samples in one slice, for
/// any piece sizes.
#[derive(Clone, Debug)]
pub struct LevelAccumulator {
    min: f32,
    max: f32,
    at_min: usize,
    at_max: usize,
    at_full_scale: usize,
    sum: f64,
    sum_sq: f64,
    samples: usize,
    /// Smallest variance of a 512-sample piece above 0.
    floor_var: Option<f64>,
    /// The start of a 512-sample piece that the next samples complete.
    partial: Vec<f32>,
    /// Samples that could not be read, given to [`gap`](Self::gap).
    missing: u64,
}

impl Default for LevelAccumulator {
    fn default() -> Self {
        Self::new()
    }
}

impl LevelAccumulator {
    pub fn new() -> Self {
        LevelAccumulator {
            min: f32::INFINITY,
            max: f32::NEG_INFINITY,
            at_min: 0,
            at_max: 0,
            at_full_scale: 0,
            sum: 0.0,
            sum_sq: 0.0,
            samples: 0,
            floor_var: None,
            partial: Vec::with_capacity(FLOOR_PIECE),
            missing: 0,
        }
    }

    /// Adds the next samples.
    pub fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            if s < self.min {
                self.min = s;
                self.at_min = 0;
            }
            if s > self.max {
                self.max = s;
                self.at_max = 0;
            }
            self.at_min += (s == self.min) as usize;
            self.at_max += (s == self.max) as usize;
            self.at_full_scale += (s.abs() > FULL_SCALE_SAMPLE) as usize;
            self.sum += s as f64;
            self.sum_sq += s as f64 * s as f64;
        }
        self.samples += samples.len();

        let mut rest = samples;
        if !self.partial.is_empty() {
            let take = (FLOOR_PIECE - self.partial.len()).min(rest.len());
            self.partial.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.partial.len() < FLOOR_PIECE {
                return;
            }
            let piece = std::mem::take(&mut self.partial);
            self.add_piece(&piece);
            self.partial = piece;
            self.partial.clear();
        }
        let mut pieces = rest.chunks_exact(FLOOR_PIECE);
        for piece in pieces.by_ref() {
            self.add_piece(piece);
        }
        self.partial.extend_from_slice(pieces.remainder());
    }

    /// Records `n` samples that could not be read. A 512-sample piece does
    /// not span the gap: the part before it is dropped.
    pub fn gap(&mut self, n: u64) {
        if n > 0 {
            self.missing += n;
            self.partial.clear();
        }
    }

    /// Adds the figures of `other`, measured on other samples. A 512-sample
    /// piece that neither has all of is left out.
    pub fn add(&mut self, other: &Self) {
        let take = |mine: &mut f32, at: &mut usize, theirs: f32, n: usize, better: bool| {
            if better {
                (*mine, *at) = (theirs, n);
            } else if theirs == *mine {
                *at += n;
            }
        };
        let lower = other.min < self.min;
        take(
            &mut self.min,
            &mut self.at_min,
            other.min,
            other.at_min,
            lower,
        );
        let higher = other.max > self.max;
        take(
            &mut self.max,
            &mut self.at_max,
            other.max,
            other.at_max,
            higher,
        );
        self.at_full_scale += other.at_full_scale;
        self.sum += other.sum;
        self.sum_sq += other.sum_sq;
        self.samples += other.samples;
        self.missing += other.missing;
        self.partial.clear();
        self.floor_var = match (self.floor_var, other.floor_var) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }

    /// Samples measured so far.
    pub fn samples(&self) -> usize {
        self.samples
    }

    /// Samples given to [`gap`](Self::gap).
    pub fn missing(&self) -> u64 {
        self.missing
    }

    /// The figures for the samples so far. `None` before any sample.
    pub fn stats(&self) -> Option<LevelStats> {
        if self.samples == 0 {
            return None;
        }
        let n = self.samples as f64;
        let dc = self.sum / n;
        Some(LevelStats {
            min: self.min,
            max: self.max,
            at_min: self.at_min,
            at_max: self.at_max,
            at_full_scale: self.at_full_scale,
            peak: (self.min as f64 - dc)
                .abs()
                .max((self.max as f64 - dc).abs()),
            // About the mean, so a constant offset does not count as sound.
            rms: (self.sum_sq / n - dc * dc).max(0.0).sqrt(),
            dc,
            floor_rms: self.floor_var.map(f64::sqrt),
            samples: self.samples,
        })
    }

    fn add_piece(&mut self, piece: &[f32]) {
        let mean = piece.iter().map(|&s| s as f64).sum::<f64>() / FLOOR_PIECE as f64;
        let var = piece
            .iter()
            .map(|&s| (s as f64 - mean).powi(2))
            .sum::<f64>()
            / FLOOR_PIECE as f64;
        if var > 0.0 && self.floor_var.is_none_or(|f| var < f) {
            self.floor_var = Some(var);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The measurement as it was before the accumulator, on one slice.
    fn measure_in_one_go(samples: &[f32]) -> Option<LevelStats> {
        if samples.is_empty() {
            return None;
        }
        let (mut min, mut max) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut sum, mut sum_sq) = (0.0f64, 0.0f64);
        for &s in samples {
            min = min.min(s);
            max = max.max(s);
            sum += s as f64;
            sum_sq += s as f64 * s as f64;
        }
        let count = |f: &dyn Fn(f32) -> bool| samples.iter().filter(|s| f(**s)).count();
        let n = samples.len() as f64;
        let dc = sum / n;
        let floor_rms = samples
            .chunks_exact(512)
            .filter_map(|piece| {
                let mean = piece.iter().map(|&s| s as f64).sum::<f64>() / 512.0;
                let var = piece
                    .iter()
                    .map(|&s| (s as f64 - mean).powi(2))
                    .sum::<f64>()
                    / 512.0;
                (var > 0.0).then(|| var.sqrt())
            })
            .min_by(|a, b| a.total_cmp(b));
        Some(LevelStats {
            min,
            max,
            at_min: count(&|s| s == min),
            at_max: count(&|s| s == max),
            at_full_scale: count(&|s| s.abs() > 0.999),
            peak: (min as f64 - dc).abs().max((max as f64 - dc).abs()),
            rms: (sum_sq / n - dc * dc).max(0.0).sqrt(),
            dc,
            floor_rms,
            samples: samples.len(),
        })
    }

    /// A small xorshift generator, so the test needs no crate.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn unit(&mut self) -> f32 {
            (self.next() >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
        }
    }

    /// Noise whose level changes, with an offset, a stretch of digital
    /// silence and one loud sample.
    fn test_signal(len: usize, rng: &mut Rng) -> Vec<f32> {
        (0..len)
            .map(|i| {
                if (5_000..7_000).contains(&i) {
                    0.0
                } else if i == len * 2 / 3 {
                    0.97
                } else {
                    let level = 0.01 + 0.4 * ((i as f32 / 3_000.0).sin().abs());
                    0.02 + level * rng.unit()
                }
            })
            .collect()
    }

    #[test]
    fn measure_is_unchanged() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for len in [0, 1, 511, 512, 513, 1_024, 20_000, 100_003] {
            let s = test_signal(len, &mut rng);
            assert_eq!(LevelStats::measure(&s), measure_in_one_go(&s), "len {len}");
        }
    }

    #[test]
    fn any_piece_sizes_give_the_same_figures() {
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let fine = test_signal(250_000, &mut rng);
        // On coarse steps, so that many samples share the extreme values.
        let coarse: Vec<f32> = fine.iter().map(|s| (s * 20.0).round() / 20.0).collect();
        for round in 0..40 {
            let samples = if round % 2 == 0 { &fine } else { &coarse };
            let whole = LevelStats::measure(samples).unwrap();
            assert!(whole.floor_rms.is_some());
            assert!(round % 2 == 0 || whole.at_min > 100);
            let mut acc = LevelAccumulator::new();
            let mut at = 0;
            while at < samples.len() {
                // Sizes from 0 to over two 512-sample pieces, and now and
                // then a large one.
                let size = match rng.next() % 10 {
                    0 => (rng.next() % 40_000) as usize,
                    _ => (rng.next() % 1_200) as usize,
                };
                let end = (at + size).min(samples.len());
                acc.push(&samples[at..end]);
                at = end;
            }
            assert_eq!(acc.stats().unwrap(), whole, "round {round}");
        }
    }

    #[test]
    fn extremes_are_counted_across_pieces() {
        let mut acc = LevelAccumulator::new();
        // A new extreme starts its count again; an equal one adds to it.
        for piece in [
            &[0.5f32, -0.25, 0.5][..],
            &[0.75, -0.25, 0.5],
            &[-0.25],
            &[0.75, 0.75, 0.0],
        ] {
            acc.push(piece);
        }
        let s = acc.stats().unwrap();
        assert_eq!((s.min, s.at_min), (-0.25, 3));
        assert_eq!((s.max, s.at_max), (0.75, 3));
        assert_eq!(s.at_full_scale, 0);
        // Equal samples only: each one is both the lowest and the highest.
        let flat = LevelStats::measure(&[0.0; 700]).unwrap();
        assert_eq!((flat.at_min, flat.at_max), (700, 700));
    }

    #[test]
    fn clipped_needs_five_samples_at_full_scale() {
        let top = 32767.0 / 32768.0;
        let mut samples = vec![0.1f32; 100];
        samples[..4].copy_from_slice(&[top, -1.0, top, -1.0]);
        let s = LevelStats::measure(&samples).unwrap();
        assert_eq!(s.at_full_scale, 4);
        assert!(!s.is_clipped());
        samples[4] = top;
        let s = LevelStats::measure(&samples).unwrap();
        assert_eq!((s.at_full_scale, s.at_max, s.at_min), (5, 3, 2));
        assert!(s.is_clipped());
    }

    #[test]
    fn a_gap_ends_the_piece_before_it() {
        // 300 samples of noise, a gap, then 512 silent samples: the noise
        // must not be joined to the silence into one piece.
        let mut rng = Rng(7);
        let noise: Vec<f32> = (0..300).map(|_| rng.unit()).collect();
        let mut acc = LevelAccumulator::new();
        acc.push(&noise);
        acc.gap(1_000);
        acc.push(&[0.0; 512]);
        let stats = acc.stats().unwrap();
        assert_eq!(stats.floor_rms, None);
        assert_eq!(stats.samples, 812);
        assert_eq!(acc.missing(), 1_000);
    }
}
