//! The columns of a quick picture of a "Dual FFT" tile (see
//! [`two_size`](super::two_size)): the 2048 size alone, with short sounds
//! about as bright as in the full picture.
//!
//! A sound shorter than the 512 size's window has a level 12 dB lower in the
//! 2048 size, whose window is 4 times as long, and the full picture shows the
//! level of the 512 size. Without a correction such sounds get brighter when
//! the full tile replaces the quick one. A sound is that short where the
//! level is much higher than one window before and after, so there the level
//! is raised.
//!
//! The limits come from 11 recordings (10 of bats, 1 of music), joined 4 and
//! 16 to a column. In cells 15 dB or more over their row's median, the full
//! picture was 2 to 12 dB brighter than the quick one, depending on the
//! recording, and is -2 to 3 dB brighter with the correction. The other cells
//! differ by under 1 dB in the mean, as before. A lone pure tone 700 to 1500
//! samples long is raised too much, by up to 11 dB.

use std::collections::VecDeque;

use crate::dsp::column_pool::PoolAcc;
use crate::dsp::two_size::{fast_db, fast_exp2, LONG, WIDE_SHORT};
use crate::types::SpectrogramColumn;

/// The level is raised where it is over the levels one window before and
/// after, and by the full amount from this many dB over them.
const RAISE_FULL_DB: f32 = 5.0;
/// How far the level is over those is averaged over this many rows to each
/// side, because the value of a single cell changes a lot in noise. These are
/// the 31 rows of the full picture's click rule.
const RAISE_ROWS: usize = 15;
/// A row counts in that mean with at most this many dB. Where a tone starts,
/// the rows beside it are far over the levels before and after.
const OVER_MAX_DB: f32 = 12.0;
/// Added to power before the logs: a sample value under -150 dB.
const EPS: f32 = 1e-12;

/// Columns at `hop` samples before and after a tile's own that its quick
/// picture needs.
pub fn margin_cols(hop: usize) -> usize {
    LONG.div_ceil(hop.max(1))
}

/// Takes columns of the 2048 size and gives the quick picture's, each made of
/// `per` of them.
pub struct QuickColumns<I> {
    cols: I,
    margin: usize,
    per: usize,
    /// The next column of `cols` to join, and the end.
    next: usize,
    end: usize,
    /// Columns `first ..` of `cols` with their levels in dB.
    kept: VecDeque<(SpectrogramColumn, Vec<f32>)>,
    first: usize,
    over: Vec<f32>,
    acc: PoolAcc,
}

impl<I: ExactSizeIterator<Item = SpectrogramColumn>> QuickColumns<I> {
    /// `cols` are columns `hop` samples apart. The first `skip` of them are
    /// before the tile (up to [`margin_cols`]) and not part of the result,
    /// which has `count` columns, or fewer where `cols` ends.
    pub fn new(cols: I, hop: usize, skip: usize, per: usize, count: usize) -> Self {
        let per = per.max(1);
        let end = cols.len().min(skip + count * per);
        QuickColumns {
            cols,
            margin: margin_cols(hop),
            per,
            next: skip,
            end,
            kept: VecDeque::new(),
            first: 0,
            over: Vec::new(),
            acc: PoolAcc::new(LONG / 2 + 1),
        }
    }

    /// Columns still to come.
    pub fn remaining(&self) -> usize {
        self.end.saturating_sub(self.next).div_ceil(self.per)
    }

    /// Adds column `next` to the group, raised where it is a short sound.
    /// Gives the column's time.
    fn add_next(&mut self) -> Option<f64> {
        while self.first + self.kept.len() <= self.next + self.margin {
            let Some(col) = self.cols.next() else { break };
            let levels = col.magnitudes.iter().map(|m| fast_db(m * m + EPS));
            let levels = levels.collect();
            self.kept.push_back((col, levels));
        }
        while self.first + self.margin < self.next {
            self.kept.pop_front();
            self.first += 1;
        }
        let at = self.next - self.first;
        self.next += 1;
        // At the ends of the recording the column itself takes the place of
        // the one that is missing, so nothing is raised there.
        let before = &self
            .kept
            .get(at.wrapping_sub(self.margin))
            .or(self.kept.get(at))?
            .1;
        let after = &self.kept.get(at + self.margin).or(self.kept.get(at))?.1;
        let levels = &self.kept[at].1;
        self.over.clear();
        self.over.extend(
            levels
                .iter()
                .zip(before.iter().zip(after))
                .map(|(level, (b, a))| (level - b.max(*a)).clamp(-OVER_MAX_DB, OVER_MAX_DB)),
        );
        let time = self.kept[at].0.time_offset;
        let mags = &mut self.kept[at].0.magnitudes;
        let rows = mags.len();
        let most = (LONG / WIDE_SHORT) as f32;
        let mut sum: f32 = self.over[..RAISE_ROWS.min(rows)].iter().sum();
        for (row, mag) in mags.iter_mut().enumerate() {
            sum += self.over.get(row + RAISE_ROWS).unwrap_or(&0.0);
            if row > RAISE_ROWS {
                sum -= self.over[row - RAISE_ROWS - 1];
            }
            let of = (row + RAISE_ROWS + 1).min(rows) - row.saturating_sub(RAISE_ROWS);
            // The row's own level too: a tone that goes on is not raised
            // where it starts.
            let part = (sum / of as f32).min(self.over[row]) / RAISE_FULL_DB;
            if part > 0.0 {
                *mag *= fast_exp2(part.min(1.0) * most.log2());
            }
        }
        self.acc.add(mags);
        Some(time)
    }
}

impl<I: ExactSizeIterator<Item = SpectrogramColumn>> Iterator for QuickColumns<I> {
    type Item = SpectrogramColumn;

    fn next(&mut self) -> Option<SpectrogramColumn> {
        let end = (self.next + self.per).min(self.end);
        let mut time_offset = None;
        while self.next < end {
            let time = self.add_next();
            time_offset = time_offset.or(time);
        }
        Some(SpectrogramColumn {
            time_offset: time_offset?,
            magnitudes: self.acc.finish(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::column_pool::pool_columns;
    use crate::dsp::fft::ColumnFrames;
    use crate::dsp::two_size::compute_two_size_columns;

    const SR: u32 = 48_000;
    const HOP: usize = 512;

    fn quick(x: &[f32], skip: usize, per: usize, count: usize) -> Vec<SpectrogramColumn> {
        let cols = ColumnFrames::new(LONG, HOP).columns_iter(x, SR, 0, usize::MAX);
        QuickColumns::new(cols, HOP, skip, per, count).collect()
    }

    /// The highest level of each picture in rows `rows`, in dB.
    fn most(cols: &[SpectrogramColumn], rows: std::ops::Range<usize>) -> f32 {
        let most = cols
            .iter()
            .flat_map(|c| c.magnitudes[rows.clone()].iter())
            .fold(0.0f32, |a, b| a.max(*b));
        20.0 * most.log10()
    }

    fn tone(len: usize, from: usize, to: usize) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let on = (from..to).contains(&i);
                // Row 200 of the 2048 size, over a quiet noise.
                let hiss = (i.wrapping_mul(2_654_435_761) >> 7 & 1023) as f32 / 1023.0 - 0.5;
                let phase = std::f32::consts::TAU * 200.0 * i as f32 / LONG as f32;
                f32::from(u8::from(on)) * 0.2 * phase.sin() + 1e-4 * hiss
            })
            .collect()
    }

    #[test]
    fn short_sounds_are_about_as_bright_as_in_the_full_picture() {
        for (len, limit) in [(150, 2.0), (400, 5.0), (3000, 1.5), (30_000, 0.5)] {
            let x = tone(65_536, 20_000, 20_000 + len);
            let dual = compute_two_size_columns(&x, SR, HOP, 512, 0, 128);
            for per in [4, 16] {
                let full = most(&pool_columns(&dual, per), 190..211);
                let quick = most(&quick(&x, 0, per, 128), 190..211);
                assert!(
                    (full - quick).abs() < limit,
                    "{len} samples, {per} joined: {full} dB, quick {quick} dB"
                );
            }
        }
    }

    #[test]
    fn two_tiles_give_the_columns_of_one() {
        let x = tone(131_072, 60_000, 60_700);
        let whole = quick(&x, 0, 4, usize::MAX / 4);
        let (at, margin) = (28, margin_cols(HOP));
        let part = quick(&x[(at * 4 - margin) * HOP..], margin, 4, 1000);
        assert_eq!(part.len(), whole.len() - at);
        for (a, b) in whole[at..].iter().zip(&part) {
            assert_eq!(a.magnitudes, b.magnitudes);
        }
    }
}
