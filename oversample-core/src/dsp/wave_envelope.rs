//! Lowest and highest sample in each run of frames ("bucket") across a whole
//! file, for drawing the file's waveform at overview scale. Samples can be
//! added in any order and in pieces of any size, so the envelope can be
//! filled while the file is read.
//!
//! Buckets are counted from frame 0 with a fixed number of frames each, so a
//! bucket always covers the same frames even if the file's length changes
//! while it is read. When a frame past the last bucket arrives, neighbouring
//! buckets are merged in pairs and the bucket size doubles, which keeps every
//! bucket on the same frame boundaries.

/// Buckets for a whole file: more than the widest overview has pixels.
pub const OVERVIEW_BUCKETS: usize = 8192;

/// A bucket with no samples yet.
const EMPTY: (f32, f32) = (f32::INFINITY, f32::NEG_INFINITY);

#[derive(Clone, Debug, PartialEq)]
pub struct WaveEnvelope {
    frames_per_bucket: u64,
    /// `(min, max)` per bucket, [`EMPTY`] for a bucket with no samples.
    buckets: Vec<(f32, f32)>,
    max_buckets: usize,
}

impl WaveEnvelope {
    /// An empty envelope for a file of `total_frames` frames, in at most
    /// `max_buckets` buckets.
    pub fn new(total_frames: u64, max_buckets: usize) -> Self {
        let max_buckets = max_buckets.max(2);
        WaveEnvelope {
            frames_per_bucket: total_frames.div_ceil(max_buckets as u64).max(1),
            buckets: Vec::new(),
            max_buckets,
        }
    }

    pub fn frames_per_bucket(&self) -> u64 {
        self.frames_per_bucket
    }

    /// Memory that it takes.
    pub fn bytes(&self) -> usize {
        std::mem::size_of_val(&self.buckets[..])
    }

    /// Adds `samples`, the first of which is frame `start`.
    pub fn push(&mut self, start: u64, samples: &[f32]) {
        self.push_with(start, samples.len(), |i| samples[i]);
    }

    /// Adds `len` samples from frame `start`; `sample(i)` gives the sample at
    /// frame `start + i`.
    pub fn push_with(&mut self, start: u64, len: usize, mut sample: impl FnMut(usize) -> f32) {
        let mut i = 0usize;
        while i < len {
            let frame = start + i as u64;
            let b = self.bucket_for(frame);
            let bucket_end = (b as u64 + 1) * self.frames_per_bucket;
            let n = ((bucket_end - frame) as usize).min(len - i);
            let (mut lo, mut hi) = self.buckets[b];
            for k in i..i + n {
                let s = sample(k);
                if s < lo {
                    lo = s;
                }
                if s > hi {
                    hi = s;
                }
            }
            self.buckets[b] = (lo, hi);
            i += n;
        }
    }

    /// The index of the bucket holding `frame`, merging buckets first when
    /// `frame` is past the last one.
    fn bucket_for(&mut self, frame: u64) -> usize {
        while frame / self.frames_per_bucket >= self.max_buckets as u64 {
            let merged = self
                .buckets
                .chunks(2)
                .map(|pair| {
                    pair.iter()
                        .fold(EMPTY, |(lo, hi), &(l, h)| (lo.min(l), hi.max(h)))
                })
                .collect();
            self.buckets = merged;
            self.frames_per_bucket *= 2;
        }
        let b = (frame / self.frames_per_bucket) as usize;
        if self.buckets.len() <= b {
            self.buckets.resize(b + 1, EMPTY);
        }
        b
    }

    /// Lowest and highest sample of the buckets that overlap frames
    /// `from..to`, or `None` when none of them has samples.
    pub fn range(&self, from: u64, to: u64) -> Option<(f32, f32)> {
        if to <= from {
            return None;
        }
        let first = (from / self.frames_per_bucket) as usize;
        let last = ((to - 1) / self.frames_per_bucket) as usize;
        if first >= self.buckets.len() {
            return None;
        }
        let (lo, hi) = self.buckets[first..=last.min(self.buckets.len() - 1)]
            .iter()
            .fold(EMPTY, |(lo, hi), &(l, h)| (lo.min(l), hi.max(h)));
        (lo <= hi).then_some((lo, hi))
    }

    /// One `range` per pixel column for a strip `width` pixels wide showing
    /// frames `0..total_frames`. Column `x` covers frames
    /// `x * total / width .. (x + 1) * total / width`.
    pub fn columns(&self, total_frames: u64, width: usize) -> Vec<Option<(f32, f32)>> {
        let w = width as u128;
        let t = total_frames as u128;
        (0..width)
            .map(|x| {
                let from = (x as u128 * t / w) as u64;
                let to = (((x as u128 + 1) * t / w) as u64).max(from + 1);
                self.range(from, to)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_match_direct_min_max() {
        let total = 100_000u64;
        let samples: Vec<f32> = (0..total)
            .map(|i| ((i * 7919) % 1000) as f32 / 1000.0 - 0.5)
            .collect();
        let mut env = WaveEnvelope::new(total, 1000);
        // Pieces of odd sizes, out of order.
        let cuts = [0usize, 333, 9_999, 50_001, 77_777, 100_000];
        for w in cuts.windows(2).rev() {
            env.push(w[0] as u64, &samples[w[0]..w[1]]);
        }
        // With bucket edges on pixel edges the columns are exact.
        let cols = env.columns(total, 100);
        for (x, col) in cols.iter().enumerate() {
            let s = &samples[x * 1000..(x + 1) * 1000];
            let lo = s.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = s.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            assert_eq!(*col, Some((lo, hi)), "column {x}");
        }
    }

    #[test]
    fn a_loud_stretch_lands_in_its_own_columns() {
        // 200 s at 1 kHz with one loud second at 150 s.
        let total = 200_000u64;
        let mut env = WaveEnvelope::new(total, OVERVIEW_BUCKETS);
        env.push_with(0, total as usize, |i| {
            if (150_000..151_000).contains(&i) {
                0.75
            } else {
                0.3
            }
        });
        let width = 1440;
        let cols = env.columns(total, width);
        for (x, col) in cols.iter().enumerate() {
            let (_, hi) = col.unwrap();
            let secs = x as f64 * 200.0 / width as f64;
            let loud = hi > 0.5;
            // A column may share a bucket with the loud second's edge.
            if !(149.8..151.2).contains(&secs) {
                assert!(!loud, "column {x} ({secs:.2} s) loud");
            }
            if (150.1..150.9).contains(&secs) {
                assert!(loud, "column {x} ({secs:.2} s) not loud");
            }
        }
    }

    #[test]
    fn unread_frames_have_no_columns() {
        let total = 10_000u64;
        let mut env = WaveEnvelope::new(total, 100);
        env.push(0, &vec![0.5; 4_000]);
        let cols = env.columns(total, 10);
        assert!(cols[..4].iter().all(|c| *c == Some((0.5, 0.5))));
        assert!(cols[4..].iter().all(|c| c.is_none()));
    }

    #[test]
    fn a_longer_file_than_expected_keeps_frames_in_place() {
        // Made for 1000 frames, then 4000 arrive.
        let mut env = WaveEnvelope::new(1_000, 10);
        assert_eq!(env.frames_per_bucket(), 100);
        let samples: Vec<f32> = (0..4_000)
            .map(|i| if i == 2_345 { 1.0 } else { 0.0 })
            .collect();
        env.push(0, &samples[..1_000]);
        env.push(1_000, &samples[1_000..]);
        assert_eq!(env.frames_per_bucket(), 400);
        assert_eq!(env.range(2_000, 2_400), Some((0.0, 1.0)));
        assert_eq!(env.range(2_400, 2_800), Some((0.0, 0.0)));
        assert_eq!(env.range(1_600, 2_000), Some((0.0, 0.0)));
    }

    #[test]
    fn columns_narrower_than_a_bucket_show_the_bucket() {
        let mut env = WaveEnvelope::new(100, 10);
        env.push(0, &(0..100).map(|i| i as f32).collect::<Vec<_>>());
        let cols = env.columns(100, 50);
        assert_eq!(cols[0], Some((0.0, 9.0)));
        assert_eq!(cols[49], Some((90.0, 99.0)));
    }
}
