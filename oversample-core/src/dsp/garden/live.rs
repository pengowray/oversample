//! The Garden's measurements of sound that is still coming in.
//!
//! [`Beds`](super::Beds) reads 1 s after a piece of 2 s, which is too late for a picture of
//! live sound. [`LiveBeds`] measures each column of 10 ms once there is 26 ms of sound after
//! it, and finds a start about 60 ms after it. The numbers are the same as in a recording,
//! with two differences: the windows for the semitones end 16 ms after their middle, and
//! what the background of a row is comes only from the sound before.

use super::*;

/// Samples after the middle of a column that its measurements use.
const AFTER: usize = FFT / 2;
/// Sound before a column that is kept: half of the longest window, and what
/// [`when`](super::when) reads.
const KEPT_COLS: usize = 40;
/// The background of a row comes from this many columns, and is looked at again after
/// [`LOOK_COLS`], or that many times [`LiveBeds::every`].
const BACK_COLS: usize = 300;
const LOOK_COLS: usize = 25;
/// Columns after one that is a start.
const PEAK_COLS: usize = 3;

/// Some new columns, in the form of a [`Bed`].
pub struct Fresh {
    /// Its first column, counted from the beginning of the sound given.
    pub first: usize,
    pub bed: Bed,
}

/// Live sound, measured as it comes in.
pub struct LiveBeds {
    resampler: Resampler,
    /// Samples at [`RATE`], from column `x_from` on.
    x: Vec<f32>,
    x_from: usize,
    /// Powers of the last two columns.
    powers: Vec<[f32; ROWS]>,
    /// `[ROWS][columns]` and for each band `[columns]`, from column `from` on.
    level: Vec<Vec<f32>>,
    rise: Vec<Vec<f32>>,
    much: Vec<Vec<f32>>,
    from: usize,
    /// The next column to measure.
    next: usize,
    back: Vec<(f32, f32)>,
    rows: Rows,
    keys: Keys,
    /// The semitones are measured in one of this many columns. They are most of the work.
    every: usize,
    keys_now: [u8; KEYS],
    bands: Vec<Band>,
    /// When the last start in each band was, s.
    last: [f64; BANDS.len()],
    ffts: Ffts,
    /// The left and the right channel, from the first time that `push` gets them.
    sides: Option<[Side; 2]>,
}

/// One channel of a stereo sound.
struct Side {
    resampler: Resampler,
    /// As `x` and `powers` in [`LiveBeds`].
    x: Vec<f32>,
    powers: Vec<[f32; ROWS]>,
}

impl LiveBeds {
    /// `rate`: the sound's sample rate. `every`: how many columns have the same
    /// semitones, 1 for each its own. More for sound that is given slower than it is, whose
    /// columns come faster.
    pub fn new(rate: u32, every: usize) -> Self {
        Self {
            sides: None,
            resampler: Resampler::new(rate),
            // Silence before the sound, as in a recording.
            x: vec![0.0; KEPT_COLS * HOP],
            x_from: 0,
            powers: Vec::new(),
            level: vec![Vec::new(); ROWS],
            rise: vec![Vec::new(); ROWS],
            much: vec![Vec::new(); BANDS.len()],
            from: 0,
            next: 0,
            back: vec![(0.0, 0.0); ROWS],
            rows: Rows::new(),
            keys: Keys::new(),
            every: every.max(1),
            keys_now: [0; KEYS],
            bands: (0..BANDS.len()).map(Band::new).collect(),
            last: [f64::NEG_INFINITY; BANDS.len()],
            ffts: Ffts::default(),
        }
    }

    /// The next samples of the sound, and the same of its left and right channel. Without
    /// these a stereo sound is in the middle. Gives the columns that can be measured now.
    pub fn push(&mut self, samples: &[f32], channels: Option<[&[f32]; 2]>) -> Option<Fresh> {
        if channels.is_some() && self.sides.is_none() {
            // What came before is in the middle.
            self.sides = Some([(); 2].map(|()| Side {
                resampler: self.resampler.clone(),
                x: self.x.clone(),
                powers: Vec::new(),
            }));
        }
        self.resampler.push(samples, &mut self.x);
        for (side, own) in (self.sides.iter_mut().flatten()).zip(channels.unwrap_or([samples; 2])) {
            side.resampler.push(own, &mut side.x);
        }
        let first = self.next;
        // `x` begins `KEPT_COLS` before column `x_from`.
        let there = self.x.len() / HOP + self.x_from;
        // One column more than the last one measured, for the mean over 3.
        let until = there.saturating_sub(KEPT_COLS + AFTER.div_ceil(HOP) + 1);
        if until <= first {
            return None;
        }
        let cols = until - first;
        let mut keys = vec![0; KEYS * cols];
        let mut side = vec![0; if self.sides.is_some() { ROWS * cols } else { 0 }];
        let mut starts = Vec::new();
        for c in first..until {
            let middle = (KEPT_COLS + c - self.x_from) * HOP;
            if let Some(sides) = &mut self.sides {
                for s in sides.iter_mut() {
                    if s.powers.is_empty() {
                        let own = self.rows.power(&s.x, middle, &mut self.ffts);
                        s.powers = vec![own, own];
                    }
                    s.powers
                        .push(self.rows.power(&s.x, middle + HOP, &mut self.ffts));
                }
                let near = |s: &'_ Side| [s.powers[0], s.powers[1], s.powers[2]];
                let (left, right) = (near(&sides[0]), near(&sides[1]));
                let at = place(left.each_ref(), right.each_ref());
                for (r, v) in at.into_iter().enumerate() {
                    side[r * cols + c - first] = v;
                }
                for s in sides {
                    s.powers.remove(0);
                }
            }
            if self.powers.is_empty() {
                let own = self.rows.power(&self.x, middle, &mut self.ffts);
                self.powers = vec![own, own];
            }
            let after = self.rows.power(&self.x, middle + HOP, &mut self.ffts);
            let db = smooth([&self.powers[0], &self.powers[1], &after]);
            self.powers = vec![self.powers[1], after];
            for (row, v) in self.level.iter_mut().zip(db) {
                row.push(v);
            }
            if c % self.every == 0 {
                self.keys_now = self.keys.levels(&self.x, middle, AFTER, &mut self.ffts);
            }
            for (k, v) in self.keys_now.into_iter().enumerate() {
                keys[k * cols + c - first] = v;
            }
            self.next = c + 1;
            self.find(&mut starts);
        }
        let of = |row: &Vec<f32>| row[first - self.from..until - self.from].to_vec();
        let level = self.level.iter().flat_map(of);
        let wave = (KEPT_COLS + first - self.x_from) * HOP;
        let fresh = Fresh {
            first,
            bed: Bed {
                cols,
                level: level.map(|db| byte(db, LEVEL_FROM_DB)).collect(),
                keys,
                side,
                starts,
                wave: (self.x[wave..wave + cols * HOP].iter())
                    .map(|v| (v * 32_767.0) as i16)
                    .collect(),
            },
        };
        self.forget();
        Some(fresh)
    }

    /// How much starts in the newest column, and the starts that are known now.
    fn find(&mut self, starts: &mut Vec<Start>) {
        let c = self.next - 1 - self.from;
        // The first second of a sound has little before it.
        if (self.next - 1) % (LOOK_COLS * self.every) == 0 || self.next < LOOK_COLS {
            for (back, row) in self.back.iter_mut().zip(&self.level) {
                let mut near = row[(c + 1).saturating_sub(BACK_COLS)..=c].to_vec();
                *back = (quantile(&mut near, 0.1), quantile(&mut near, 0.35));
            }
        }
        for r in 0..ROWS {
            let v = if c < 5 {
                0.0
            } else {
                rise_at(&self.level, r, c, self.back[r])
            };
            self.rise[r].push(v);
        }
        for (band, much) in self.bands.iter().zip(&mut self.much) {
            much.push(band.much(&self.rise, c));
            let Some(at) = c.checked_sub(PEAK_COLS).filter(|&at| at >= 4) else {
                continue;
            };
            if !Band::has_start(much, at, at.saturating_sub(50)..c + 1) {
                continue;
            }
            // `start` counts from the first sample, and columns from `from`.
            let begins = (KEPT_COLS + self.from - self.x_from) * HOP;
            let x = &self.x[begins..];
            let Some(mut s) = band.start(x, &self.level, &self.rise, at, much[at]) else {
                continue;
            };
            s.at_s += self.from as f64 / PER_SECOND as f64;
            let last = &mut self.last[band.number];
            if s.at_s - *last >= GAP_S {
                *last = s.at_s;
                starts.push(s);
            }
        }
    }

    /// Drops what no later column needs, now and then.
    fn forget(&mut self) {
        let old = (self.next - self.from).saturating_sub(BACK_COLS);
        if old < BACK_COLS {
            return;
        }
        for row in (self.level.iter_mut())
            .chain(&mut self.rise)
            .chain(&mut self.much)
        {
            row.drain(..old);
        }
        // `x` keeps `KEPT_COLS` columns before the first column that is kept.
        self.x.drain(..old * HOP);
        for side in self.sides.iter_mut().flatten() {
            side.x.drain(..old * HOP);
        }
        self.from += old;
        self.x_from += old;
    }
}

/// Brings a sound to [`RATE`] as it comes in, with a windowed sinc.
#[derive(Clone)]
struct Resampler {
    /// Samples of the sound for each one of the result.
    step: f64,
    /// `[PHASES + 1][taps]`: the weights for a place between two samples.
    table: Vec<f32>,
    /// Samples before and after a place that it is made from.
    half: usize,
    /// The sound from sample `from` on.
    input: Vec<f32>,
    from: u64,
    /// Samples of the result so far.
    made: u64,
}

const PHASES: usize = 256;

impl Resampler {
    fn new(rate: u32) -> Self {
        let step = f64::from(rate) / RATE as f64;
        // What the result can't have is left out.
        let cutoff = 0.97 / step.max(1.0);
        let half = (32.0 * step.max(1.0)).ceil() as usize;
        let mut table = Vec::with_capacity((PHASES + 1) * 2 * half);
        for phase in 0..=PHASES {
            let from = table.len();
            table.extend((0..2 * half).map(|i| {
                let d = i as f64 + 1.0 - half as f64 - phase as f64 / PHASES as f64;
                let x = std::f64::consts::PI * cutoff * d;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
                let window = 0.5 + 0.5 * (std::f64::consts::PI * d / half as f64).cos();
                (sinc * window) as f32
            }));
            let sum: f32 = table[from..].iter().sum();
            table[from..].iter_mut().for_each(|w| *w /= sum);
        }
        Self {
            step,
            table,
            half,
            // Silence before the first sample.
            input: vec![0.0; half],
            from: 0,
            made: 0,
        }
    }

    fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        self.input.extend_from_slice(samples);
        let taps = 2 * self.half;
        loop {
            let at = self.made as f64 * self.step;
            let whole = at.floor();
            // The first of its samples is `half - 1` before `whole`, and `input` has
            // `half` more at its start.
            let first = (whole as u64 + 1 - self.from) as usize;
            let Some(near) = self.input.get(first..first + taps) else {
                break;
            };
            let place = (at - whole) * PHASES as f64;
            let (phase, f) = (place as usize, place.fract() as f32);
            let a = &self.table[phase * taps..][..taps];
            let b = &self.table[(phase + 1).min(PHASES) * taps..][..taps];
            let sum = (near.iter().zip(a).zip(b)).map(|((v, a), b)| v * (a + (b - a) * f));
            out.push(sum.sum());
            self.made += 1;
        }
        let needed = (self.made as f64 * self.step).floor() as u64;
        let old = (needed.saturating_sub(self.from) as usize).min(self.input.len());
        if old > 4096 {
            self.input.drain(..old);
            self.from += old as u64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{pieces_of, side_at, tones, two_tones};
    use super::*;

    /// The sound in blocks of 80 ms, as a browser gives it, and how much there was when
    /// each start was found, s.
    fn run(rate: u32, x: &[f32], block_s: f64) -> (Vec<Fresh>, Vec<(Start, f64)>) {
        let mut live = LiveBeds::new(rate, 1);
        let (mut all, mut starts) = (Vec::new(), Vec::new());
        let mut given = 0;
        for block in x.chunks((block_s * f64::from(rate)) as usize) {
            given += block.len();
            let Some(f) = live.push(block, None) else {
                continue;
            };
            let now = given as f64 / f64::from(rate);
            starts.extend(f.bed.starts.iter().map(|s| (*s, now)));
            all.push(f);
        }
        (all, starts)
    }

    #[test]
    fn a_start_is_found_once_and_soon() {
        for rate in [9_600, 44_100, 48_000, 250_000] {
            let (x, at) = tones(rate, 14);
            // A rate of 9600 Hz has only the lower tones.
            let top = f64::from(rate) / 2.2;
            let (_, starts) = run(rate, &x, 0.01);
            let mut slowest = 0.0f64;
            for (i, t) in at.iter().enumerate() {
                if 400.0 * 2f64.powf((i * 7 % 23) as f64 / 5.0) > top || *t < 1.0 {
                    continue;
                }
                let near: Vec<_> = (starts.iter())
                    .filter(|(s, _)| (s.at_s - t).abs() < 0.008)
                    .collect();
                assert!(!near.is_empty(), "{rate} Hz: no start at {t} s: {starts:?}");
                slowest = slowest.max(near[0].1 - t);
            }
            assert!(slowest < 0.09, "{rate} Hz: found after {slowest} s");
            let wrong = |(s, _): &&(Start, f64)| {
                s.at_s > 0.5 && at.iter().all(|t| (s.at_s - t).abs() > 0.05)
            };
            let wrong: Vec<_> = starts.iter().filter(wrong).collect();
            assert!(wrong.len() <= 2, "{rate} Hz: {wrong:?}");
        }
    }

    #[test]
    fn the_columns_are_those_of_a_recording() {
        let rate = 44_100;
        // Over 6 s, so that old columns are dropped on the way.
        let (x, _) = tones(rate, 10);
        let (all, _) = run(rate, &x, 0.08);
        let pieces = pieces_of(rate, &x);
        let mut next = 0;
        let (mut far, mut keys_far, mut n) = (0.0f64, 0.0f64, 0.0f64);
        let mut at = (0, 0);
        for f in &all {
            assert_eq!(f.first, next);
            next += f.bed.cols;
            assert_eq!(f.bed.wave.len(), f.bed.cols * HOP);
            for c in 0..f.bed.cols {
                let col = f.first + c;
                let bed = &pieces[col / 200].1;
                if col < 20 || col % 200 >= bed.cols {
                    continue;
                }
                let of = |of: &[u8], r: usize, cols: usize, c: usize| f64::from(of[r * cols + c]);
                for r in 0..ROWS {
                    let (a, b) = (
                        of(&f.bed.level, r, f.bed.cols, c),
                        of(&bed.level, r, bed.cols, col % 200),
                    );
                    let off = (a - b).abs() / 2.0;
                    if off > far {
                        (far, at) = (off, (r, col));
                    }
                }
                for k in 24..KEYS {
                    let (a, b) = (
                        of(&f.bed.keys, k, f.bed.cols, c),
                        of(&bed.keys, k, bed.cols, col % 200),
                    );
                    // Only what is loud enough to be seen.
                    if a.max(b) > 120.0 {
                        keys_far += (a - b).abs() / 2.0;
                        n += 1.0;
                    }
                }
                let (a, b) = (f.bed.wave[c * HOP] as i32, bed.wave[col % 200 * HOP] as i32);
                assert!((a - b).abs() < 260, "wave at column {col}: {a}, {b}");
            }
        }
        assert!(next > 990, "{next} columns");
        assert!(
            far < 1.5,
            "the level of (row, column) {at:?} is {far} dB off"
        );
        println!("{far} dB at {at:?}, semitones {} dB", keys_far / n);
        assert!(keys_far / n < 6.0, "semitones are {} dB off", keys_far / n);
    }

    #[test]
    fn live_sound_has_its_sides() {
        let rate = 48_000;
        // Over 6 s, so that old columns are dropped on the way.
        let [left, right] = two_tones(rate, 8, -0.6, 0.3);
        let mono: Vec<f32> = left
            .iter()
            .zip(&right)
            .map(|(l, r)| (l + r) / 2.0)
            .collect();
        let mut live = LiveBeds::new(rate, 1);
        for (i, block) in mono.chunks(3840).enumerate() {
            let own = |x: &'_ [f32]| x[i * 3840..i * 3840 + block.len()].to_vec();
            let (l, r) = (own(&left), own(&right));
            // The channels are not always there.
            let missing = i < 20 || i % 50 == 49;
            let Some(f) = live.push(block, (!missing).then_some([&l, &r])) else {
                continue;
            };
            if i < 20 {
                assert!(f.bed.side.is_empty());
            }
            if missing || i < 23 || i % 50 < 3 {
                continue;
            }
            for c in [0, f.bed.cols - 1] {
                assert!((side_at(&f.bed, 500.0, c) + 0.6).abs() < 0.03, "block {i}");
                assert!((side_at(&f.bed, 4000.0, c) - 0.3).abs() < 0.03, "block {i}");
            }
        }
    }

    #[test]
    fn a_steady_tone_has_its_level_in_its_semitone() {
        let rate = 48_000;
        let x: Vec<f32> = (0..2 * rate)
            .map(|i| 0.3 * (std::f64::consts::TAU * 440.0 * i as f64 / rate as f64).sin() as f32)
            .collect();
        let (all, _) = run(rate as u32, &x, 0.08);
        let bed = &all.last().unwrap().bed;
        let at = |k: usize| f32::from(bed.keys[k * bed.cols]) / 2.0 + KEY_FROM_DB;
        let top = (0..KEYS).max_by(|&a, &b| at(a).total_cmp(&at(b))).unwrap();
        assert_eq!(top + LOW_KEY, 69);
        assert!((at(top) + 10.5).abs() < 1.0, "{} dB", at(top));
        assert!(at(top) - at(top + 1) > 6.0 && at(top) - at(top - 1) > 6.0);
        assert!(at(top) - at(top + 4) > 24.0, "{} dB", at(top + 4));
    }
}
