//! "Smear: Smooth" under FFT Size: the Dual FFT's columns with the cells inside the 2048
//! size's smear blurred.
//!
//! Beside a click or a steep call the Dual FFT shows a shorter window (see
//! [`super::two_size`]), whose noise is grainier than the 2048 window's
//! around it. Here each cell's level in dB is mixed, by its smear amount
//! ([`TwoSizeColumns::smear`]), with the mean level of the cells around it:
//! [`BLUR_ROWS`] rows and `2 * half_cols(hop) + 1` columns. A cell outside
//! the smear keeps its level, so calls and tones stay as sharp as they were.

use std::collections::VecDeque;

use super::two_size::{Advance, TwoSizeColumns};
use crate::types::SpectrogramColumn;

/// Rows (of 1025) the blur takes its mean over.
pub const BLUR_ROWS: usize = 33;

/// Columns before and after a column that the blur takes its mean over:
/// about one 256-sample window each way, and 2 columns at least. A caller
/// that splits a picture into tiles gives each tile's slice this many
/// columns of samples more than [`super::two_size::margin_cols`] on both
/// sides, or the tiles will not join.
pub fn half_cols(hop: usize) -> usize {
    ((256 / hop.max(1)).max(3) | 1) - 1
}

/// A magnitude as a level in dB. The floor keeps silence finite.
fn db(magnitude: f32) -> f32 {
    20.0 * magnitude.max(1e-10).log10()
}

/// A column that later columns' means still need.
struct Held {
    column: SpectrogramColumn,
    smear: Vec<u8>,
    /// Each row's mean level in dB over [`BLUR_ROWS`] rows.
    row_mean: Vec<f32>,
}

struct Blur {
    half: usize,
    /// The columns the means are taken over, oldest first.
    held: VecDeque<Held>,
    /// Index (among the columns computed) of `held[0]`.
    held_from: usize,
    /// The sum of `row_mean` over `held`.
    sum: Vec<f64>,
    /// Columns computed so far.
    computed: usize,
    /// No more columns will be computed.
    computed_all: bool,
    /// Index of the next column to give, and of the one after the last.
    next: usize,
    end: usize,
    /// The smear amounts of the column given last.
    smear: Vec<u8>,
}

/// Columns `col_start .. col_start + col_count` of the Dual FFT (see
/// [`super::two_size::compute_two_size_columns`]), a little at a time, with
/// the smear amounts and the blur when they are asked for.
pub struct SmearColumns<'a> {
    inner: TwoSizeColumns<'a>,
    blur: Option<Blur>,
}

impl<'a> SmearColumns<'a> {
    /// `with_smear` keeps each column's smear amounts for
    /// [`SmearColumns::smear`]. `blur` blurs the cells inside the smear.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        samples: &'a [f32],
        sample_rate: u32,
        hop: usize,
        short: usize,
        col_start: usize,
        col_count: usize,
        with_smear: bool,
        blur: bool,
    ) -> Self {
        if !blur {
            let inner = TwoSizeColumns::new(samples, sample_rate, hop, short, col_start, col_count);
            let inner = if with_smear { inner.with_smear() } else { inner };
            return SmearColumns { inner, blur: None };
        }
        let half = half_cols(hop);
        let before = half.min(col_start);
        let inner = TwoSizeColumns::new(
            samples,
            sample_rate,
            hop,
            short,
            col_start - before,
            col_count.saturating_add(before + half),
        )
        .with_smear();
        let end = (before + col_count).min(inner.remaining());
        SmearColumns {
            inner,
            blur: Some(Blur {
                half,
                held: VecDeque::new(),
                held_from: 0,
                sum: Vec::new(),
                computed: 0,
                computed_all: false,
                next: before,
                end,
                smear: Vec::new(),
            }),
        }
    }

    /// Columns still to come.
    pub fn remaining(&self) -> usize {
        match &self.blur {
            None => self.inner.remaining(),
            Some(b) => b.end.saturating_sub(b.next),
        }
    }

    /// The smear amounts of the column that [`SmearColumns::advance`] gave
    /// last (see [`TwoSizeColumns::smear`]).
    pub fn smear(&self) -> &[u8] {
        match &self.blur {
            None => self.inner.smear(),
            Some(b) => &b.smear,
        }
    }

    /// One step of the work: at most about one column's FFTs.
    pub fn advance(&mut self) -> Advance {
        let Some(b) = &mut self.blur else {
            return self.inner.advance();
        };
        if b.next >= b.end {
            return Advance::Done;
        }
        if b.computed_all || b.computed > b.next + b.half {
            return Advance::Column(b.give());
        }
        match self.inner.advance() {
            Advance::Column(column) => b.hold(column, self.inner.smear()),
            Advance::Working => {}
            Advance::Done => {
                b.computed_all = true;
                b.end = b.end.min(b.computed);
            }
        }
        Advance::Working
    }
}

impl Iterator for SmearColumns<'_> {
    type Item = SpectrogramColumn;

    fn next(&mut self) -> Option<SpectrogramColumn> {
        loop {
            match self.advance() {
                Advance::Column(c) => return Some(c),
                Advance::Working => {}
                Advance::Done => return None,
            }
        }
    }
}

impl Blur {
    fn hold(&mut self, column: SpectrogramColumn, smear: &[u8]) {
        let rows = column.magnitudes.len();
        // Sums of the levels up to each row, for the mean over rows.
        let mut upto = Vec::with_capacity(rows + 1);
        let mut total = 0.0f64;
        upto.push(0.0);
        for &m in &column.magnitudes {
            total += db(m) as f64;
            upto.push(total);
        }
        let reach = BLUR_ROWS / 2;
        let row_mean: Vec<f32> = (0..rows)
            .map(|r| {
                let from = r.saturating_sub(reach);
                let to = (r + reach + 1).min(rows);
                ((upto[to] - upto[from]) / (to - from) as f64) as f32
            })
            .collect();
        self.sum.resize(rows, 0.0);
        for (s, &v) in self.sum.iter_mut().zip(&row_mean) {
            *s += v as f64;
        }
        self.held.push_back(Held {
            column,
            smear: smear.to_vec(),
            row_mean,
        });
        self.computed += 1;
    }

    /// Column `next`, blurred. The columns held reach `half` columns past
    /// it, or to the last column there is.
    fn give(&mut self) -> SpectrogramColumn {
        while self.held_from + self.half < self.next {
            if let Some(old) = self.held.pop_front() {
                for (s, &v) in self.sum.iter_mut().zip(&old.row_mean) {
                    *s -= v as f64;
                }
            }
            self.held_from += 1;
        }
        let n = self.held.len() as f64;
        let own = &self.held[self.next - self.held_from];
        let mut column = own.column.clone();
        for ((m, &amount), &sum) in column.magnitudes.iter_mut().zip(&own.smear).zip(&self.sum) {
            if amount > 0 {
                let part = amount as f32 / 255.0;
                let level = db(*m) * (1.0 - part) + (sum / n) as f32 * part;
                *m = 10f32.powf(level / 20.0);
            }
        }
        self.smear.clear();
        self.smear.extend_from_slice(&own.smear);
        self.next += 1;
        column
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::two_size::{margin_cols, short_size_for_hop};

    /// Noise with a click in the middle.
    fn noise_with_click(len: usize) -> Vec<f32> {
        let mut state = 0x2545_f491u32;
        let mut samples: Vec<f32> = (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state as f32 / u32::MAX as f32 - 0.5) * 0.002
            })
            .collect();
        samples[len / 2] = 0.9;
        samples
    }

    fn columns(samples: &[f32], hop: usize, from: usize, count: usize, blur: bool) -> Vec<Vec<f32>> {
        let short = short_size_for_hop(hop);
        SmearColumns::new(samples, 256_000, hop, short, from, count, false, blur)
            .map(|c| c.magnitudes)
            .collect()
    }

    /// A tile computed from its own slice of the samples, with the margin
    /// and the blur's columns on both sides, has the columns of one call
    /// over the whole recording.
    #[test]
    fn tiles_join() {
        for hop in [128usize, 16] {
            let samples = noise_with_click(60_000);
            let whole = columns(&samples, hop, 0, usize::MAX / 2, true);
            let short = short_size_for_hop(hop);
            let around = margin_cols(short, hop) + half_cols(hop);
            let (first, count) = (whole.len() / 2 - 40, 60);
            let before = around.min(first);
            let from = (first - before) * hop;
            let to = ((first + count + around) * hop + 2048).min(samples.len());
            let tile = columns(&samples[from..to], hop, before, count, true);
            assert_eq!(tile.len(), count);
            for (c, (a, b)) in tile.iter().zip(&whole[first..first + count]).enumerate() {
                for (r, (x, y)) in a.iter().zip(b).enumerate() {
                    let d = (db(*x) - db(*y)).abs();
                    assert!(d < 0.01, "hop {hop} column {c} row {r}: {d} dB apart");
                }
            }
        }
    }

    /// Beside a click, where the 2048 size is smeared, the blurred levels
    /// vary less than the plain ones. Far from it nothing changes.
    #[test]
    fn levels_beside_a_click_vary_less_and_far_cells_keep_theirs() {
        let hop = 16;
        let samples = noise_with_click(60_000);
        let plain = columns(&samples, hop, 0, usize::MAX / 2, false);
        let blurred = columns(&samples, hop, 0, usize::MAX / 2, true);
        assert_eq!(plain.len(), blurred.len());
        // Columns are counted from the first whole 2048 frame, so the click
        // (sample 30 000) is 1024 samples into column (30 000 - 1024) / hop.
        let click = (30_000 - 1024) / hop;
        let spread = |cols: &[Vec<f32>], from: usize, to: usize| {
            let levels: Vec<f32> = cols[from..to]
                .iter()
                .flat_map(|c| c[200..800].iter().map(|&m| db(m)))
                .collect();
            let mean = levels.iter().sum::<f32>() / levels.len() as f32;
            (levels.iter().map(|l| (l - mean).powi(2)).sum::<f32>() / levels.len() as f32).sqrt()
        };
        let beside = (click - 50, click - 30);
        let (before, after) = (
            spread(&plain, beside.0, beside.1),
            spread(&blurred, beside.0, beside.1),
        );
        assert!(after < before * 0.6, "{before} dB before, {after} dB after");
        let far = (click - 600, click - 400);
        let changed = plain[far.0..far.1]
            .iter()
            .zip(&blurred[far.0..far.1])
            .flat_map(|(a, b)| a.iter().zip(b))
            .filter(|(a, b)| (db(**a) - db(**b)).abs() > 0.5)
            .count();
        let cells = (far.1 - far.0) * plain[0].len();
        assert!(changed * 50 < cells, "{changed} of {cells} cells changed");
    }

    /// Prints the time a 256-column tile takes, plain and smoothed.
    /// `cargo test --release -p oversample-core --lib smooth_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn smooth_timing() {
        let samples = noise_with_click(400_000);
        for hop in [512usize, 128, 32, 8, 2] {
            let short = short_size_for_hop(hop);
            let around = margin_cols(short, hop) + half_cols(hop);
            let time = |blur: bool| {
                let start = std::time::Instant::now();
                let runs = 5;
                for _ in 0..runs {
                    let n = SmearColumns::new(&samples, 256_000, hop, short, around, 256, false, blur)
                        .count();
                    assert_eq!(n, 256);
                }
                start.elapsed().as_secs_f64() * 1000.0 / runs as f64
            };
            println!("hop {hop}: plain {:.1} ms, smooth {:.1} ms", time(false), time(true));
        }
    }
}
