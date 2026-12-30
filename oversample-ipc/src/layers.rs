//! What two of BirdNET+ V3.0's earlier layers have of a 3 s window, for the
//! Line drawing box: strokes from the end of its 2nd stage (lines that rise,
//! fall or stay level, and clicks) and textures from the end of its 4th (stacks
//! of harmonics, pulses, noise, and where a sound starts). How they are read,
//! and how often that is right: `research/latent-decode/README.md`.
//!
//! The worker reads them with the numbers in `v3-layers.bin`, made by
//! `research/latent-decode/bundle.py layers`, and the app gets a flat list of
//! values: [`Layers::flat`] and [`Layers::of`].

use crate::classifier::V3_STEPS;

/// The model's tensors that are read, each with its values, rows (frequencies,
/// high to low) and columns (times).
pub const STROKE_GRID: (&str, [usize; 3]) = ("add_550", [48, 56, 71]);
pub const TEXTURE_GRID: (&str, [usize; 3]) = ("add_1260", [128, 14, 18]);
/// Bands of the drawings' frequency axis (100 Hz to 15 kHz, by octaves).
pub const BANDS: usize = 12;
/// Stack of harmonics, pulses, noise, start.
pub const TEXTURES: usize = 4;
/// Values in a stroke: time in s and place on the frequency axis (0 to 1) of
/// both ends, and how sure the reading is (0 to 1). A click takes no time.
pub const STROKE: usize = 5;
/// Columns of the texture grid in a step.
pub const IN_STEP: usize = 2;
/// Values of the textures of a step.
pub const STEP_TEXTURES: usize = IN_STEP * TEXTURES * BANDS;
/// How sure a stroke must be to be given.
const LEAST: f32 = 0.4;
/// Rows a click must cover.
const CLICK_ROWS: usize = 3;
const WINDOW_S: f32 = 3.0;

/// Kinds of a stroke cell (nothing, line, click, noise), then the line's height
/// in its cell and its rise.
const STROKE_OUT: usize = 6;
/// Kinds of a texture cell (nothing, tone, stack, pulses, noise), then start.
const TEXTURE_OUT: usize = 6;

/// The weights of the two readings.
pub struct Table {
    strokes: Vec<f32>,
    textures: Vec<f32>,
    /// Where the edges of the stroke grid's rows are on the frequency axis,
    /// from the top down.
    axis: Vec<f32>,
}

/// A window's strokes and textures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layers {
    /// [`STEP_TEXTURES`] values for each step: for each half of it, each
    /// texture in each band, 0 to 1.
    pub textures: Vec<f32>,
    /// [`STROKE`] values each, the times from the window's start.
    pub strokes: Vec<f32>,
}

/// `outs` sums over the grid's values at each cell: [outs][rows * columns].
pub(crate) fn weigh(
    weights: &[f32],
    outs: usize,
    grid: &[f32],
    [values, rows, cols]: [usize; 3],
) -> Vec<Vec<f32>> {
    let cells = rows * cols;
    weights
        .chunks_exact(values + 1)
        .take(outs)
        .map(|w| {
            let mut sum = vec![w[values]; cells];
            for (value, &w) in grid.chunks_exact(cells).zip(w) {
                for (s, &x) in sum.iter_mut().zip(value) {
                    *s += w * x;
                }
            }
            sum
        })
        .collect()
}

/// Turns the first `kinds` of `outs` into shares of 1 in every cell.
fn shares(outs: &mut [Vec<f32>], kinds: usize) {
    for i in 0..outs[0].len() {
        let top = (0..kinds).map(|k| outs[k][i]).fold(f32::MIN, f32::max);
        let sum: f32 = (0..kinds).map(|k| (outs[k][i] - top).exp()).sum();
        for out in &mut outs[..kinds] {
            out[i] = (out[i] - top).exp() / sum;
        }
    }
}

impl Table {
    /// Read `v3-layers.bin`: f32 values, little-endian. For each output of a
    /// stroke cell its weights and what is added, the same for a texture cell,
    /// then the axis.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let all: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let ([a, rows, _], [b, ..]) = (STROKE_GRID.1, TEXTURE_GRID.1);
        let (a, b) = (STROKE_OUT * (a + 1), TEXTURE_OUT * (b + 1));
        if bytes.len() != 4 * (a + b + rows + 1) {
            return None;
        }
        Some(Self {
            strokes: all[..a].to_vec(),
            textures: all[a..a + b].to_vec(),
            axis: all[a + b..].to_vec(),
        })
    }

    /// The place on the axis of `row` rows from the top of the stroke grid.
    fn place(&self, row: f32) -> f32 {
        let last = self.axis.len() - 1;
        let row = row.clamp(0.0, last as f32);
        let i = (row as usize).min(last - 1);
        self.axis[i] + (self.axis[i + 1] - self.axis[i]) * (row - i as f32)
    }

    /// Reads the two grids of a window. `None` when one has another size.
    pub fn read(&self, stroke_grid: &[f32], texture_grid: &[f32]) -> Option<Layers> {
        let size = |s: [usize; 3]| s.iter().product::<usize>();
        if stroke_grid.len() != size(STROKE_GRID.1) || texture_grid.len() != size(TEXTURE_GRID.1) {
            return None;
        }
        Some(Layers {
            textures: self.read_textures(texture_grid),
            strokes: self.read_strokes(stroke_grid),
        })
    }

    fn read_strokes(&self, grid: &[f32]) -> Vec<f32> {
        let shape @ [_, rows, cols] = STROKE_GRID.1;
        let mut k = weigh(&self.strokes, STROKE_OUT, grid, shape);
        shares(&mut k, 4);
        let (line, click, height, rise) = (&k[1], &k[2], &k[4], &k[5]);
        let sure = |p: f32| (p - LEAST) / (1.0 - LEAST);
        let time = |col: usize| (col as f32 + 0.5) / cols as f32 * WINDOW_S;
        let mut out = Vec::new();
        for col in 0..cols {
            let at = |row: usize| row * cols + col;
            for row in 0..rows {
                let p = line[at(row)];
                let above = row.checked_sub(1).map_or(0.0, |r| line[at(r)]);
                let below = if row + 1 < rows {
                    line[at(row + 1)]
                } else {
                    0.0
                };
                if p <= LEAST || p < above || p <= below {
                    continue;
                }
                let y = row as f32 + 0.5 + height[at(row)].clamp(-0.7, 0.7);
                // The rise is over 0.1 s, as a share of the picture's height. A
                // line is a little longer than its cell, so it meets the next.
                let half = 0.575 * WINDOW_S / cols as f32;
                let d = (rise[at(row)] / 0.1 * half * rows as f32).clamp(-2.5, 2.5);
                let t = time(col);
                out.extend([
                    t - half,
                    self.place(y + d),
                    t + half,
                    self.place(y - d),
                    sure(p),
                ]);
            }
            // The cells of a click, one over the other, are one stroke.
            let mut row = 0;
            while row < rows {
                let first = row;
                while row < rows && click[at(row)] > LEAST {
                    row += 1;
                }
                if row - first >= CLICK_ROWS {
                    let mean =
                        (first..row).map(|r| click[at(r)]).sum::<f32>() / (row - first) as f32;
                    let t = time(col);
                    out.extend([
                        t,
                        self.place(row as f32),
                        t,
                        self.place(first as f32),
                        sure(mean),
                    ]);
                }
                row += 1;
            }
        }
        out
    }

    fn read_textures(&self, grid: &[f32]) -> Vec<f32> {
        self.textures_of(grid, 2..TEXTURE_OUT)
    }

    /// How much each cell is a tone, which [`Layers::textures`] doesn't have:
    /// [`BANDS`] values for each column of the texture grid.
    pub fn read_tones(&self, grid: &[f32]) -> Option<Vec<f32>> {
        (grid.len() == TEXTURE_GRID.1.iter().product::<usize>())
            .then(|| self.textures_of(grid, 1..2))
    }

    fn textures_of(&self, grid: &[f32], outs: std::ops::Range<usize>) -> Vec<f32> {
        let shape @ [_, _, cols] = TEXTURE_GRID.1;
        let mut k = weigh(&self.textures, TEXTURE_OUT, grid, shape);
        shares(&mut k, 5);
        for v in &mut k[5] {
            *v = 1.0 / (1.0 + (-*v).exp());
        }
        let mut out = Vec::with_capacity(cols * outs.len() * BANDS);
        for col in 0..cols {
            for texture in &k[outs.clone()] {
                out.extend((0..BANDS).map(|b| texture[self.texture_row(b) * cols + col]));
            }
        }
        out
    }

    /// The row of the texture grid that the middle of a band is in.
    pub fn texture_row(&self, band: usize) -> usize {
        let rows = TEXTURE_GRID.1[1];
        let in_row = (self.axis.len() - 1) / rows;
        let q = (band as f32 + 0.5) / BANDS as f32;
        let under = (self.axis.iter().position(|&a| a <= q)).unwrap_or(self.axis.len());
        (under.saturating_sub(1) / in_row).min(rows - 1)
    }
}

impl Layers {
    /// All values, the textures first.
    pub fn flat(&self) -> impl Iterator<Item = f32> + '_ {
        self.textures.iter().chain(&self.strokes).copied()
    }

    /// From the values of [`Layers::flat`].
    pub fn of(flat: &[f32]) -> Option<Self> {
        let (textures, strokes) = flat.split_at_checked(V3_STEPS * STEP_TEXTURES)?;
        (strokes.len() % STROKE == 0).then(|| Self {
            textures: textures.to_vec(),
            strokes: strokes.to_vec(),
        })
    }

    /// What is in step `step`: its textures, and the strokes of the grid's
    /// columns that start in it, their times from the step's start. By a
    /// column's start, because the columns of two windows do not line up: by its
    /// middle, the columns over the boundary between one window's steps and
    /// another's were in neither. Now a few are in both, up to 30 ms apart
    /// (`strokesIn` in js/line-moment.js leaves one out).
    pub fn step(&self, step: usize) -> Layers {
        let start = step as f32 / crate::moments::PER_SECOND as f32;
        let half = 1.5 / STROKE_GRID.1[2] as f32;
        let textures = self.textures.chunks_exact(STEP_TEXTURES).nth(step);
        Layers {
            textures: textures.unwrap_or_default().to_vec(),
            strokes: (self.strokes.chunks_exact(STROKE))
                .filter(|s| {
                    let from = (s[0] + s[2]) / 2.0 - half;
                    (from * crate::moments::PER_SECOND as f32 + 1e-3) as usize == step
                })
                .flat_map(|s| [s[0] - start, s[1], s[2] - start, s[3], s[4]])
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[u8] = include_bytes!("../../research/latent-decode/v3-layers.bin");

    /// A table that reads value 0 of a cell as a line, value 1 as a click and
    /// (textures) value 0 as a stack, and gives nothing without them.
    fn plain() -> Table {
        let mut t = Table::parse(TABLE).unwrap();
        let ([a, ..], [b, ..]) = (STROKE_GRID.1, TEXTURE_GRID.1);
        t.strokes.fill(0.0);
        t.textures.fill(0.0);
        t.strokes[a] = 5.0;
        t.strokes[(a + 1) + 0] = 20.0;
        t.strokes[2 * (a + 1) + 1] = 20.0;
        t.textures[b] = 5.0;
        t.textures[2 * (b + 1)] = 20.0;
        t.textures[5 * (b + 1) + b] = -5.0;
        t
    }

    #[test]
    fn the_table_has_an_axis_that_falls_from_16_khz() {
        let t = Table::parse(TABLE).unwrap();
        assert!(t.axis.windows(2).all(|w| w[0] >= w[1]), "{:?}", t.axis);
        assert!((1.0..1.05).contains(&t.axis[0]) && t.axis[56] < 0.1);
        assert!(Table::parse(&TABLE[4..]).is_none());
    }

    #[test]
    fn a_line_and_a_click_are_strokes_at_their_time_and_frequency() {
        let ([_, rows, cols], t) = (STROKE_GRID.1, plain());
        let mut grid = vec![0.0; STROKE_GRID.1.iter().product()];
        grid[20 * cols + 10] = 1.0;
        for row in 30..40 {
            grid[rows * cols + row * cols + 50] = 1.0;
        }
        let s = t.read_strokes(&grid);
        assert_eq!(s.len(), 2 * STROKE);
        let (line, click) = s.split_at(STROKE);
        assert!(((line[0] + line[2]) / 2.0 - 10.5 / cols as f32 * 3.0).abs() < 1e-5);
        assert_eq!(line[1], line[3]);
        assert!((line[1] - t.place(20.5)).abs() < 1e-6);
        assert!((click[0] - 50.5 / cols as f32 * 3.0).abs() < 1e-5);
        assert_eq!(
            (click[0], click[1], click[3]),
            (click[2], t.axis[40], t.axis[30])
        );
        assert!(line[4] > 0.9 && click[4] > 0.9);
    }

    #[test]
    fn a_step_has_its_own_strokes_and_textures() {
        let t = plain();
        let [_, _, cols] = TEXTURE_GRID.1;
        let mut grid = vec![0.0; TEXTURE_GRID.1.iter().product()];
        // The top row, in the first half of the third step.
        grid[4] = 1.0;
        let all = Layers {
            textures: t.read_textures(&grid),
            strokes: vec![0.7, 0.5, 0.75, 0.5, 1.0, 1.2, 0.0, 1.2, 1.0, 0.5],
        };
        assert_eq!(all.textures.len(), cols * TEXTURES * BANDS);
        let step = all.step(2);
        assert!(
            step.textures[BANDS - 1] > 0.9 && step.textures[STEP_TEXTURES / 2 + BANDS - 1] < 0.1
        );
        assert_eq!(step.strokes.len(), STROKE);
        assert!((step.strokes[0] - (0.7 - 2.0 / 3.0)).abs() < 1e-6);
        assert_eq!(all.step(3).strokes[4], 0.5);
        assert!(all.step(0).strokes.is_empty());
        let flat: Vec<f32> = all.flat().collect();
        assert_eq!(Layers::of(&flat), Some(all));
        assert_eq!(Layers::of(&flat[..flat.len() - 1]), None);
    }

    #[test]
    fn a_click_between_two_windows_steps_is_in_one_of_them() {
        // A click in each column of a window that starts at moment `window`:
        // the times, from the sound's start, of those in moment `moment`.
        let cols = STROKE_GRID.1[2];
        let clicks = |window: u32, moment: u32| -> Vec<f32> {
            let at = |c: usize| (c as f32 + 0.5) / cols as f32 * 3.0;
            let all = Layers {
                textures: Vec::new(),
                strokes: (0..cols)
                    .flat_map(|c| [at(c), 0.2, at(c), 0.4, 1.0])
                    .collect(),
            };
            let step = all.step((moment - window) as usize);
            let of = |s: &[f32]| s[0] + moment as f32 / 3.0;
            step.strokes.chunks_exact(STROKE).map(of).collect()
        };
        // Moment 12 is from the window at 10, moment 13 from the one at 12.
        let (last, first) = (clicks(10, 12), clicks(12, 13));
        let gap = first[0] - last[last.len() - 1];
        assert!(gap <= 3.0 / cols as f32 + 1e-4, "{gap}");
        // All of a window's columns are in its steps, each once.
        let all: usize = (10..19).map(|m| clicks(10, m).len()).sum();
        assert_eq!(all, cols);
    }
}
