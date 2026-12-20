//! Finds the network's lines that look like stairs: those that move on to
//! other frequencies from one network column to the next.
//!
//! In each column, the bright cells of Lines and Transients make runs of
//! rows. A sweeping call is a chain of runs whose middles all move the same
//! way. A click is one or two tall runs at the same frequencies, and a very
//! short call moves less than its own height, so neither is a chain. They
//! have no stairs to remove, and their detail in the spectrogram is ragged.
//!
//! The numbers were chosen on pictures of 10 recordings of bats and clicks.

use super::{Layer, SOURCE_LAYERS_ROWS};

/// Columns before and after a stretch of columns that its weights depend on.
/// Each step of a chain moves at least [`STEP`] of a run's height, so a
/// chain longer than this has moved far enough ([`FAR`]).
pub const CONTEXT: usize = 32;

/// The brightness (of 255) from which a cell belongs to a run.
const BRIGHT: u8 = 77;
/// Runs of fewer rows are left out.
const SHORTEST: usize = 3;
/// Rows that may be between two runs of a chain.
const GAP: i32 = 4;
/// How far the middle of a run moves from one column to the next, at least,
/// as a part of the lower run's height.
const STEP: f32 = 0.2;
/// A chain has at least this many runs.
const FEWEST: usize = 5;
/// How far a chain moves from end to end, at least, in heights of its runs.
/// Clicks and the very short calls of a Nycteris moved 2.1 or less, and
/// sweeping calls 3.1 or more.
const FAR: f32 = 2.5;
/// Columns on each side of a chain that have its weight: the network's line
/// and the start of its echo reach 2 columns from the call.
const BESIDE: usize = 3;
/// The weights are averaged over this many rows on each side.
const SOFT_ROWS: usize = 3;

struct Run {
    col: usize,
    /// The first row, and the one after the last.
    rows: (usize, usize),
    /// The mean row, weighted by brightness.
    middle: f32,
}

impl Run {
    fn height(&self) -> f32 {
        (self.rows.1 - self.rows.0) as f32
    }

    /// Rows between this run and `other`. Negative when they overlap.
    fn gap(&self, other: &Run) -> i32 {
        let (a, b) = (self.rows, other.rows);
        (b.0 as i32 - a.1 as i32).max(a.0 as i32 - b.1 as i32)
    }
}

/// The runs of `count` columns, in the columns' order.
fn runs(bright: &impl Fn(usize, usize) -> u8, count: usize) -> Vec<Run> {
    let mut runs = Vec::new();
    for col in 0..count {
        let mut start = None;
        let (mut sum, mut moment) = (0.0f32, 0.0f32);
        for row in 0..=SOURCE_LAYERS_ROWS {
            let b = if row < SOURCE_LAYERS_ROWS {
                bright(row, col)
            } else {
                0
            };
            if b >= BRIGHT {
                start.get_or_insert(row);
                sum += f32::from(b);
                moment += f32::from(b) * row as f32;
            } else if let Some(from) = start.take() {
                if row - from >= SHORTEST {
                    runs.push(Run {
                        col,
                        rows: (from, row),
                        middle: moment / sum,
                    });
                }
                (sum, moment) = (0.0, 0.0);
            }
        }
    }
    runs
}

/// Marks in `moves` the runs of chains that go up (`way` 1) or down (-1).
fn mark_chains(runs: &[Run], way: f32, moves: &mut [bool]) {
    let mut next: Vec<Option<usize>> = vec![None; runs.len()];
    let mut first = vec![true; runs.len()];
    let mut after = 0;
    for (i, run) in runs.iter().enumerate() {
        while after < runs.len() && runs[after].col <= run.col {
            after += 1;
        }
        next[i] = runs[after..]
            .iter()
            .take_while(|r| r.col == run.col + 1)
            .enumerate()
            .filter(|(_, r)| {
                let step = way * (r.middle - run.middle);
                run.gap(r) <= GAP && step >= STEP * run.height().min(r.height())
            })
            .min_by(|(_, a), (_, b)| {
                let far = |r: &Run| (r.middle - run.middle).abs();
                far(a).total_cmp(&far(b))
            })
            .map(|(n, _)| after + n);
        if let Some(n) = next[i] {
            first[n] = false;
        }
    }
    for start in (0..runs.len()).filter(|&i| first[i]) {
        let chain: Vec<usize> = std::iter::successors(Some(start), |&i| next[i]).collect();
        let end = chain[chain.len() - 1];
        let height = chain.iter().map(|&i| runs[i].height()).sum::<f32>() / chain.len() as f32;
        let moved = (runs[end].middle - runs[start].middle).abs();
        if chain.len() >= FEWEST && moved >= FAR * height {
            for i in chain {
                moves[i] = true;
            }
        }
    }
}

/// How much each cell of `count` columns belongs to a moving line, 0 to 255,
/// row by row. `layers` is the network's pictures, row by row (0 Hz first)
/// with `count` columns in each.
pub fn weights(layers: &[u8], count: usize) -> Vec<u8> {
    let plane = SOURCE_LAYERS_ROWS * count;
    let lines = &layers[Layer::Lines.index() * plane..][..plane];
    let transients = &layers[Layer::Transients.index() * plane..][..plane];
    let bright = |row: usize, col: usize| {
        let at = row * count + col;
        lines[at].max(transients[at])
    };
    let runs = runs(&bright, count);
    let mut moves = vec![false; runs.len()];
    mark_chains(&runs, 1.0, &mut moves);
    mark_chains(&runs, -1.0, &mut moves);

    let mut near = vec![0u8; plane];
    for run in runs.iter().zip(&moves).filter(|(_, m)| **m).map(|(r, _)| r) {
        let margin = 4 + (run.rows.1 - run.rows.0) / 4;
        let cols = run.col.saturating_sub(BESIDE)..(run.col + BESIDE + 1).min(count);
        for row in run.rows.0.saturating_sub(margin)..(run.rows.1 + margin).min(SOURCE_LAYERS_ROWS)
        {
            near[row * count..][cols.clone()].fill(1);
        }
    }
    let mut out = vec![0u8; plane];
    let mut sums = vec![0u16; count];
    for row in 0..SOURCE_LAYERS_ROWS + SOFT_ROWS {
        // The rows up to `row` are in the sums, for the row SOFT_ROWS back.
        if row < SOURCE_LAYERS_ROWS {
            for (s, &n) in sums.iter_mut().zip(&near[row * count..][..count]) {
                *s += u16::from(n);
            }
        }
        if let Some(gone) = row.checked_sub(2 * SOFT_ROWS + 1) {
            for (s, &n) in sums.iter_mut().zip(&near[gone * count..][..count]) {
                *s -= u16::from(n);
            }
        }
        if let Some(to) = row.checked_sub(SOFT_ROWS) {
            for (o, &s) in out[to * count..][..count].iter_mut().zip(&sums) {
                *o = (s * 255 / (2 * SOFT_ROWS as u16 + 1)) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::SOURCE_LAYERS_COUNT;
    use super::*;

    const COUNT: usize = 40;

    /// The network's pictures with a run of `layer` at each (column, first
    /// row, height).
    fn layers(layer: Layer, bars: &[(usize, usize, usize)]) -> Vec<u8> {
        let mut data = vec![0u8; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * COUNT];
        for &(col, row, height) in bars {
            for r in row..row + height {
                data[(layer.index() * SOURCE_LAYERS_ROWS + r) * COUNT + col] = 200;
            }
        }
        data
    }

    fn weight(bars: &[(usize, usize, usize)], row: usize, col: usize) -> u8 {
        let lines = weights(&layers(Layer::Lines, bars), COUNT);
        let transients = weights(&layers(Layer::Transients, bars), COUNT);
        assert_eq!(lines, transients);
        lines[row * COUNT + col]
    }

    #[test]
    fn a_sweep_moves_either_way() {
        // 30 rows high, 24 rows further in each column.
        let down: Vec<_> = (0..8).map(|i| (10 + i, 500 - 24 * i, 30)).collect();
        assert_eq!(weight(&down, 500 - 24 * 3 + 15, 13), 255);
        // Beside it, and far from it in time or in frequency.
        assert_eq!(weight(&down, 500 - 24 * 3 + 15, 16), 255);
        assert_eq!(weight(&down, 515, 20), 0);
        assert_eq!(weight(&down, 800, 13), 0);
        let up: Vec<_> = (0..8).map(|i| (10 + i, 300 + 24 * i, 30)).collect();
        assert_eq!(weight(&up, 300 + 24 * 3 + 15, 13), 255);
    }

    #[test]
    fn clicks_tones_and_very_short_calls_do_not_move() {
        // A click that is not straight.
        let click = [(10, 20, 150), (11, 30, 120), (12, 24, 90)];
        assert_eq!(weight(&click, 80, 11), 0);
        let tone: Vec<_> = (0..COUNT).map(|c| (c, 400, 5)).collect();
        assert_eq!(weight(&tone, 402, 20), 0);
        // 5 columns, but moved by one and a half times its height.
        let short: Vec<_> = (0..5).map(|i| (10 + i, 200 - 9 * i, 24)).collect();
        assert_eq!(weight(&short, 195, 12), 0);
        // Runs too far apart to be one line.
        let apart: Vec<_> = (0..8).map(|i| (10 + i, 700 - 60 * i, 20)).collect();
        assert_eq!(weight(&apart, 700 - 60 * 3 + 10, 13), 0);
    }

    #[test]
    fn a_sweep_through_a_click_keeps_its_weight() {
        let mut bars: Vec<_> = (0..8).map(|i| (10 + i, 500 - 24 * i, 30)).collect();
        bars.push((14, 20, 150));
        assert_eq!(weight(&bars, 500 - 24 * 4 + 15, 14), 255);
        assert_eq!(weight(&bars, 90, 14), 0);
    }
}
