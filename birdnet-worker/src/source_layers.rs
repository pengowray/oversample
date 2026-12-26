//! The fast network of Source layers: sound in, packed pictures out.
//!
//! It is made and tested in `batchi-extras/synth-scenes/fast`. `feats.py` there works out the
//! same input from the sound, and `export.py` writes the model and the test's answers. The
//! model's first layer reads 2 rows and 2 columns at once, and its last one gives all pixels of
//! such a cell as channels, so nothing in it runs at the size of the picture.

use oversample_ipc::pack::pack_zeros;
use oversample_ipc::source_layers::{COLUMNS, CONTEXT, HOP, PICTURES, ROWS, RUN_SAMPLES, TILES};
use realfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::f32::consts::PI;
use std::sync::Arc;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::internal::*;

/// Rows of the input: a 512-sample window's.
const IN_ROWS: usize = 256;
/// Columns that the network reads at once.
const IN_COLUMNS: usize = TILES * COLUMNS + 2 * CONTEXT;
/// Rows and columns of the picture in one cell of the network's output.
const CELL: (usize, usize) = (8, 2);
/// Numbers for each cell of a window: level, and where in frequency and time the sound is.
const VALUES: usize = 3;

/// The analysis windows of the app's model, in samples.
pub const WINDOWS: &[usize] = &[512, 256, 1024];

/// One size of analysis window.
struct Analysis {
    fft: Arc<dyn Fft<f32>>,
    /// Samples in the window, and in the transform.
    window: usize,
    size: usize,
    /// Its first channel in the input.
    channel: usize,
}

pub struct FastLayers {
    net: Arc<TypedRunnableModel>,
    channels: usize,
    analyses: Vec<Analysis>,
    /// The byte of a logit: [`byte`].
    bytes: Vec<u8>,
}

/// Logits from -`LOGITS` to `LOGITS`, `STEPS` to each 1.
const LOGITS: f32 = 8.0;
const STEPS: f32 = 64.0;

impl FastLayers {
    /// `windows` are the analysis windows in the order of the model's channels.
    pub fn load(bytes: &[u8], windows: &[usize]) -> TractResult<Self> {
        let mut planner = FftPlanner::new();
        let mut channels = 0;
        let analyses = (windows.iter())
            .map(|&window| {
                let size = window.max(2 * IN_ROWS);
                let channel = channels;
                channels += VALUES * size / (2 * IN_ROWS);
                Analysis {
                    fft: planner.plan_fft_forward(size),
                    window,
                    size,
                    channel,
                }
            })
            .collect();
        let net = tract_onnx::onnx()
            .model_for_read(&mut std::io::Cursor::new(bytes))?
            .with_input_fact(0, f32::fact([1, channels, IN_ROWS, IN_COLUMNS]).into())?
            .into_optimized()?
            .into_runnable()?;
        let bytes = (0..=(2.0 * LOGITS * STEPS) as usize)
            .map(|i| 255.0 / (1.0 + (LOGITS - i as f32 / STEPS).exp()) + 0.5)
            .map(|v| v as u8)
            .collect();
        Ok(Self {
            net,
            channels,
            analyses,
            bytes,
        })
    }

    /// The brightness, 0 to 255, of a logit.
    fn byte(&self, logit: f32) -> u8 {
        self.bytes[((logit + LOGITS) * STEPS).clamp(0.0, 2.0 * LOGITS * STEPS) as usize]
    }

    /// The network's input for `x`, which starts [`CONTEXT`] columns before the first tile.
    /// Column c is the sound around sample c * [`HOP`]; there is silence outside `x`.
    fn input(&self, x: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0f32; self.channels * IN_ROWS * IN_COLUMNS];
        for a in &self.analyses {
            let (n, size) = (a.window, a.size);
            // One transform of x + i x t h gives both spectra, since both signals are real.
            // The spectra with the Hann window h and with its slope come from the first.
            let wave: Vec<f32> = (0..n)
                .map(|i| {
                    let h = 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos();
                    h * (2.0 * i as f32 / n as f32 - 1.0)
                })
                .collect();
            let side = size / n;
            let interleaved = size / (2 * IN_ROWS);
            let unit = 1.0 / (n as f32 / 4.0).powi(2);
            let mut z = vec![Complex::new(0.0f32, 0.0); size];
            let mut scratch = vec![Complex::new(0.0, 0.0); a.fft.get_inplace_scratch_len()];
            let mut plain = vec![Complex::new(0.0f32, 0.0); size / 2 + 2 * side];
            for c in 0..IN_COLUMNS {
                let from = (c * HOP) as isize - n as isize / 2;
                z.fill(Complex::new(0.0, 0.0));
                for (i, (z, w)) in z.iter_mut().zip(&wave).enumerate() {
                    let v = (usize::try_from(from + i as isize).ok())
                        .and_then(|i| x.get(i))
                        .copied();
                    let v = v.unwrap_or(0.0);
                    *z = Complex::new(v, v * w);
                }
                a.fft.process_with_scratch(&mut z, &mut scratch);
                // plain[k + side] is bin k without a window.
                for (i, p) in plain.iter_mut().enumerate() {
                    let k = (i + size - side) % size;
                    *p = 0.5 * (z[k] + z[(size - k) % size].conj());
                }
                for k in 0..size / 2 {
                    let (below, here, above) = (plain[k], plain[k + side], plain[k + 2 * side]);
                    let h = here * 0.5 - (below + above) * 0.25;
                    let power = h.norm_sqr();
                    let level = ((level_db(power * unit + 1e-9) + 70.0) / 76.0).clamp(0.0, 1.2);
                    let q = level / power.max(1e-12);
                    // The slope's spectrum is -i d (below - above), and only the imaginary part
                    // of its product with h's conjugate is used.
                    let d = below - above;
                    let slope = -(d.re * h.re + d.im * h.im);
                    let df = -slope * q * (PI / n as f32) * 0.5 * (512.0 / (2.0 * PI)) * 0.5;
                    let m = z[(size - k) % size].conj();
                    let t = (z[k] - m) * Complex::new(0.0, -0.5);
                    let dt = (t.re * h.re + t.im * h.im) * q;
                    let channel = a.channel + VALUES * (k % interleaved);
                    let row = k / interleaved;
                    let at = |v: usize| ((channel + v) * IN_ROWS + row) * IN_COLUMNS + c;
                    out[at(0)] = level;
                    out[at(1)] = df.clamp(-level, level);
                    out[at(2)] = dt.clamp(-level, level);
                }
            }
        }
        out
    }

    /// The packed pictures of [`TILES`] tiles: for each picture its rows from 0 Hz up,
    /// [`COLUMNS`] bytes each.
    pub fn run(&self, x: &[f32]) -> TractResult<Vec<Vec<u8>>> {
        if x.len() != RUN_SAMPLES {
            bail!("{} samples; expected {RUN_SAMPLES}", x.len());
        }
        if x.iter().all(|v| *v == 0.0) {
            return Ok(vec![pack_zeros(&[0; PICTURES * ROWS * COLUMNS]); TILES]);
        }
        let input = Tensor::from_shape(&[1, self.channels, IN_ROWS, IN_COLUMNS], &self.input(x))?;
        let out = self.net.run(tvec!(input.into()))?;
        let out = out[0].to_plain_array_view::<f32>()?;
        let cells = out.as_slice().context("the pictures are not one block")?;
        let (rows, columns) = CELL;
        let (high, wide) = (ROWS / rows, IN_COLUMNS / columns);
        if cells.len() != PICTURES * rows * columns * high * wide {
            bail!("{} numbers in the pictures", cells.len());
        }
        Ok((0..TILES)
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
        let net = FastLayers::load(&read(oversample_ipc::source_layers::FILE), WINDOWS).unwrap();
        let test: Vec<f32> = (read("source-layers-fast.test").chunks_exact(4))
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let (x, answers) = test.split_at(RUN_SAMPLES);
        let input = net.input(x);
        let (inputs, outputs) = answers.split_at(input.len().div_ceil(101));
        for (i, (got, want)) in input.iter().step_by(101).zip(inputs).enumerate() {
            if (8..IN_COLUMNS - 8).contains(&(i * 101 % IN_COLUMNS)) {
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
        let (high, wide) = (ROWS / CELL.0, IN_COLUMNS / CELL.1);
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

    #[test]
    fn levels_are_right() {
        for i in 0..4000 {
            let x = 1e-9 * 1.01f32.powi(i % 2400);
            assert!((level_db(x) - 10.0 * x.log10()).abs() < 0.012, "{x}");
        }
    }
}
