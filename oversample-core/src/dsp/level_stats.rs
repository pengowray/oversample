//! Level figures of a run of samples: lowest and highest sample, mean (DC
//! offset), RMS, and the level of the quietest 512-sample piece.
//!
//! [`LevelAccumulator`] takes the samples in pieces of any size, so a whole
//! file can be measured while it is read. [`LevelStats::measure`] is the same
//! measurement on one slice.

/// Samples per piece for [`LevelStats::floor_rms`].
pub const FLOOR_PIECE: usize = 512;

#[derive(Clone, Debug, PartialEq)]
pub struct LevelStats {
    pub min: f32,
    pub max: f32,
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
            self.min = self.min.min(s);
            self.max = self.max.max(s);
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
        let samples = test_signal(250_000, &mut rng);
        let whole = LevelStats::measure(&samples).unwrap();
        assert!(whole.floor_rms.is_some());
        for round in 0..40 {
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
