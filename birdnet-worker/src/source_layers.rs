//! The fast network of Source layers: sound in, packed pictures out.
//!
//! It is made and tested in `batchi-extras/synth-scenes/fast`. `feats.py` there works out the
//! same input from the sound, and `export.py` writes the model and the test's answers. The
//! model's first layer joins 2 rows and 4 of the picture's columns, and its last one gives all
//! pixels of such a cell as channels, so nothing in it runs at the size of the picture.

use oversample_ipc::pack::pack_zeros;
use oversample_ipc::source_layers::{run_samples, COLUMNS, CONTEXT, HOP, PICTURES, ROWS, TILES};
use realfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::cell::OnceCell;
use std::f32::consts::PI;
use std::sync::Arc;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::internal::*;

/// Samples in the analysis window. One size is enough: networks with two to seven others did
/// not draw better (`runs/f1.log` there).
const WINDOW: usize = 512;
/// The input has every second column of the picture, which halves the transforms and changed
/// nothing in the pictures either.
const STEP: usize = 2;
/// Rows of the input.
const IN_ROWS: usize = WINDOW / 2;
/// Columns of the input for a run of [`TILES`] tiles.
#[cfg(test)]
const IN_COLUMNS: usize = in_columns(run_samples(TILES));
/// Rows and columns of the picture in one cell of the network's output.
const CELL: (usize, usize) = (8, 4);
/// Numbers for each cell of the input: level, and where in frequency and time the sound is.
const VALUES: usize = 3;

/// Columns of the input for `samples` samples.
const fn in_columns(samples: usize) -> usize {
    samples / HOP / STEP
}

pub struct FastLayers {
    model: InferenceModel,
    /// For [`TILES`] tiles.
    net: Arc<TypedRunnableModel>,
    /// For one tile. Made for the first such run.
    short: OnceCell<Arc<TypedRunnableModel>>,
    fft: Arc<dyn Fft<f32>>,
    /// The byte of a logit: [`byte`].
    bytes: Vec<u8>,
}

/// Logits from -`LOGITS` to `LOGITS`, `STEPS` to each 1.
const LOGITS: f32 = 8.0;
const STEPS: f32 = 64.0;

impl FastLayers {
    pub fn load(bytes: &[u8]) -> TractResult<Self> {
        let model = tract_onnx::onnx().model_for_read(&mut std::io::Cursor::new(bytes))?;
        let net = runnable(&model, run_samples(TILES))?;
        let bytes = (0..=(2.0 * LOGITS * STEPS) as usize)
            .map(|i| 255.0 / (1.0 + (LOGITS - i as f32 / STEPS).exp()) + 0.5)
            .map(|v| v as u8)
            .collect();
        let fft = FftPlanner::new().plan_fft_forward(WINDOW);
        Ok(Self {
            model,
            net,
            short: OnceCell::new(),
            fft,
            bytes,
        })
    }

    /// The brightness, 0 to 255, of a logit.
    fn byte(&self, logit: f32) -> u8 {
        self.bytes[((logit + LOGITS) * STEPS).clamp(0.0, 2.0 * LOGITS * STEPS) as usize]
    }

    /// The network's input for `x`, which starts [`CONTEXT`] columns before the first tile.
    /// Column c is the sound around sample c * [`STEP`] * [`HOP`]; there is silence outside `x`.
    fn input(&self, x: &[f32]) -> Vec<f32> {
        // One transform of x + i x t h gives both spectra, since both signals are real. The
        // spectra with the Hann window h and with its slope come from the first.
        let wave: Vec<f32> = (0..WINDOW)
            .map(|i| {
                let h = 0.5 - 0.5 * (2.0 * PI * i as f32 / WINDOW as f32).cos();
                h * (2.0 * i as f32 / WINDOW as f32 - 1.0)
            })
            .collect();
        let unit = 1.0 / (WINDOW as f32 / 4.0).powi(2);
        let columns = in_columns(x.len());
        let mut out = vec![0.0f32; VALUES * IN_ROWS * columns];
        let mut z = vec![Complex::new(0.0f32, 0.0); WINDOW];
        let mut scratch = vec![Complex::new(0.0, 0.0); self.fft.get_inplace_scratch_len()];
        let mut plain = vec![Complex::new(0.0f32, 0.0); IN_ROWS + 2];
        for c in 0..columns {
            let from = (c * STEP * HOP) as isize - WINDOW as isize / 2;
            for (i, (z, w)) in z.iter_mut().zip(&wave).enumerate() {
                let v = (usize::try_from(from + i as isize).ok()).and_then(|i| x.get(i));
                let v = v.copied().unwrap_or(0.0);
                *z = Complex::new(v, v * w);
            }
            self.fft.process_with_scratch(&mut z, &mut scratch);
            // plain[k + 1] is row k without a window.
            for (i, p) in plain.iter_mut().enumerate() {
                let k = (i + WINDOW - 1) % WINDOW;
                *p = 0.5 * (z[k] + z[(WINDOW - k) % WINDOW].conj());
            }
            for k in 0..IN_ROWS {
                let (below, here, above) = (plain[k], plain[k + 1], plain[k + 2]);
                let h = here * 0.5 - (below + above) * 0.25;
                let power = h.norm_sqr();
                let level = ((level_db(power * unit + 1e-9) + 70.0) / 76.0).clamp(0.0, 1.2);
                let q = level / power.max(1e-12);
                // The slope's spectrum is -i d (below - above), and only the imaginary part of
                // its product with h's conjugate is used. Two rows are 1.
                let d = below - above;
                let df = (d.re * h.re + d.im * h.im) * q * 0.125;
                let m = z[(WINDOW - k) % WINDOW].conj();
                let t = (z[k] - m) * Complex::new(0.0, -0.5);
                let dt = (t.re * h.re + t.im * h.im) * q;
                let mut set = |v: usize, to: f32| out[(v * IN_ROWS + k) * columns + c] = to;
                set(0, level);
                set(1, df.clamp(-level, level));
                set(2, dt.clamp(-level, level));
            }
        }
        out
    }

    /// The packed pictures of [`TILES`] tiles or of one, as the sound is long
    /// ([`run_samples`]): for each picture its rows from 0 Hz up, [`COLUMNS`] bytes each.
    pub fn run(&self, x: &[f32]) -> TractResult<Vec<Vec<u8>>> {
        let Some(tiles) = [1, TILES].into_iter().find(|&n| run_samples(n) == x.len()) else {
            bail!("{} samples; expected {}", x.len(), run_samples(TILES));
        };
        if x.iter().all(|v| *v == 0.0) {
            return Ok(vec![pack_zeros(&[0; PICTURES * ROWS * COLUMNS]); tiles]);
        }
        let net = match self.short.get() {
            _ if tiles == TILES => &self.net,
            Some(short) => short,
            None => {
                let short = runnable(&self.model, x.len())?;
                self.short.get_or_init(|| short)
            }
        };
        let shape = [1, VALUES, IN_ROWS, in_columns(x.len())];
        let input = Tensor::from_shape(&shape, &self.input(x))?;
        let out = net.run(tvec!(input.into()))?;
        let out = out[0].to_plain_array_view::<f32>()?;
        let cells = out.as_slice().context("the pictures are not one block")?;
        let (rows, columns) = CELL;
        let (high, wide) = (ROWS / rows, x.len() / HOP / columns);
        if cells.len() != PICTURES * rows * columns * high * wide {
            bail!("{} numbers in the pictures", cells.len());
        }
        Ok((0..tiles)
            .map(|tile| {
                let first = (CONTEXT + tile * COLUMNS) / columns;
                let mut picture = vec![0u8; PICTURES * ROWS * COLUMNS];
                for p in 0..PICTURES {
                    for (r, column) in (0..rows).flat_map(|r| (0..columns).map(move |c| (r, c))) {
                        let channel = (p * rows + r) * columns + column;
                        for f in 0..high {
                            let from = (channel * high + f) * wide + first;
                            let to = (p * ROWS + f * rows + r) * COLUMNS + column;
                            let cells = &cells[from..from + COLUMNS / columns];
                            for (i, v) in cells.iter().enumerate() {
                                picture[to + i * columns] = self.byte(*v);
                            }
                        }
                    }
                }
                pack_zeros(&picture)
            })
            .collect())
    }
}

/// The network for runs of `samples` samples.
fn runnable(model: &InferenceModel, samples: usize) -> TractResult<Arc<TypedRunnableModel>> {
    let shape = [1, VALUES, IN_ROWS, in_columns(samples)];
    (model.clone())
        .with_input_fact(0, f32::fact(shape).into())?
        .into_optimized()?
        .into_runnable()
}

/// 10 log10(x) within 0.01 dB, for normal positive numbers. Several times faster than `log10`,
/// which WASM has no instruction for.
fn level_db(x: f32) -> f32 {
    let bits = x.to_bits();
    let exponent = ((bits >> 23) as i32 - 127) as f32;
    let m = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000);
    // log2 on 1..2, with no step where one power of 2 meets the next.
    let y = (m - 1.0) / (m + 1.0);
    let y2 = y * y;
    let log2 = y * (2.885_39 + y2 * (0.961_47 + y2 * (0.598_97)));
    3.010_3 * (exponent + log2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app's model on a synthetic sound, against `export.py`'s answers. The columns near the
    /// ends differ: `feats.py` mirrors the sound there, and the app never shows them.
    #[test]
    fn same_as_the_reference() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../research/source-layers/");
        let read = |file: &str| std::fs::read(format!("{folder}{file}")).unwrap();
        let net = FastLayers::load(&read(oversample_ipc::source_layers::FILE)).unwrap();
        let test: Vec<f32> = (read("source-layers-fast.test").chunks_exact(4))
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let (x, answers) = test.split_at(run_samples(TILES));
        let input = net.input(x);
        let (inputs, outputs) = answers.split_at(input.len().div_ceil(101));
        for (i, (got, want)) in input.iter().step_by(101).zip(inputs).enumerate() {
            if (4..IN_COLUMNS - 4).contains(&(i * 101 % IN_COLUMNS)) {
                assert!(
                    (got - want).abs() < 0.01,
                    "input {}: {got}, not {want}",
                    i * 101
                );
            }
        }
        let tiles: Vec<Vec<u8>> = (net.run(x).unwrap().iter())
            .map(|t| oversample_ipc::pack::unpack_zeros(t, PICTURES * ROWS * COLUMNS))
            .collect();
        let (high, wide) = (ROWS / CELL.0, run_samples(TILES) / HOP / CELL.1);
        let mut off = Vec::new();
        for (i, want) in outputs.iter().enumerate() {
            let (rest, column) = (i * 101 / wide, i * 101 % wide * CELL.1);
            let (channel, row) = (rest / high, rest % high * CELL.0);
            let column = column + channel % CELL.1;
            let (picture, row) = (channel / CELL.1 / CELL.0, row + channel / CELL.1 % CELL.0);
            let Some(column) = column.checked_sub(CONTEXT).filter(|c| *c < TILES * COLUMNS) else {
                continue;
            };
            let at = (picture * ROWS + row) * COLUMNS + column % COLUMNS;
            off.push(
                (f32::from(tiles[column / COLUMNS][at]) - 255.0 / (1.0 + (-want).exp())).abs(),
            );
        }
        let mean = off.iter().sum::<f32>() / off.len() as f32;
        let bright = tiles.iter().flatten().filter(|v| **v > 128).count();
        assert!(
            bright > 1000,
            "{bright} bright pixels: the pictures are empty"
        );
        assert!(mean < 0.6, "{mean} of 255 off on average");
        assert!(off.iter().filter(|v| **v > 20.0).count() < off.len() / 500);
    }

    /// A run of one tile gives what a long run gives for it.
    #[test]
    fn one_tile_is_the_same_as_in_a_long_run() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../research/source-layers/");
        let read = |file: &str| std::fs::read(format!("{folder}{file}")).unwrap();
        let net = FastLayers::load(&read(oversample_ipc::source_layers::FILE)).unwrap();
        let x: Vec<f32> = (read("source-layers-fast.test").chunks_exact(4))
            .take(run_samples(TILES))
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let unpack = |t: &Vec<u8>| oversample_ipc::pack::unpack_zeros(t, PICTURES * ROWS * COLUMNS);
        let long = net.run(&x).unwrap();
        for (tile, want) in long.iter().enumerate() {
            let from = tile * COLUMNS * HOP;
            let short = net.run(&x[from..from + run_samples(1)]).unwrap();
            assert_eq!(short.len(), 1);
            let (got, want) = (unpack(&short[0]), unpack(want));
            let far = got.iter().zip(&want).filter(|(a, b)| a.abs_diff(**b) > 40);
            let far = far.count();
            assert!(far < got.len() / 1000, "tile {tile}: {far} cells differ");
        }
    }

    #[test]
    fn levels_are_right() {
        for i in 0..4000 {
            let x = 1e-9 * 1.01f32.powi(i % 2400);
            assert!((level_db(x) - 10.0 * x.log10()).abs() < 0.012, "{x}");
        }
    }
}
