// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! The columns of one tile of the Resonators view, one step at a time, so that
//! the app can draw frames between the steps. Same picture as
//! [`compute_resonator_hybrid_columns`], with much less work.
//!
//! A bank computes every resonator for every sample. For rows over a narrow
//! band this is far more than the band needs, so the band is moved down to
//! 0 Hz, everything outside it is filtered away and only one of every
//! [`Rate::step`] samples is kept. The resonators and the FFTs of `Clean`
//! run on those. A 14 kHz band of a 500 kHz recording keeps one of 16
//! samples. A wide band is split into parts, each with its own rate.

use super::*;
use crate::dsp::two_size::Advance;
use realfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// How far sound outside a part's band is lowered before samples are left out
/// (dB).
const STOP_DB: f64 = 80.0;
/// The most parts a band is split into.
const MOST_PARTS: usize = 16;
/// Added to the input so that the resonators' levels never get so small that
/// the processor computes them slowly. It is 300 dB under full scale.
const NOT_ZERO: f32 = 1e-15;

/// What a tile is made with: the arguments of
/// [`compute_resonator_hybrid_columns`].
#[derive(Clone, Copy, Debug)]
pub struct TileRequest {
    pub sample_rate: u32,
    pub fft_size: usize,
    pub hop_size: usize,
    pub col_start: usize,
    pub col_count: usize,
    pub bandwidth_hz: f32,
    pub alpha_mode: ResonatorAlphaMode,
    pub q: f32,
    pub layout: ResonatorLayout,
    pub freq_range: Option<(f32, f32)>,
    pub hybrid: ResonatorHybridMode,
}

/// The columns of one tile, in steps.
pub struct ResonatorTile {
    samples: Vec<f32>,
    ask: TileRequest,
    bank: Bank,
    /// The columns computed so far, with those of the warm-up.
    frame: usize,
    blend: Option<Blend>,
}

/// What `Adaptive` needs besides the sharp bank. Its weights depend on the
/// loudest cell of the whole tile, so its columns come at the end.
struct Blend {
    fast: Bank,
    sharp_cols: Vec<SpectrogramColumn>,
    fast_cols: Vec<SpectrogramColumn>,
    /// The finished columns.
    out: Option<std::vec::IntoIter<SpectrogramColumn>>,
}

impl ResonatorTile {
    pub fn new(samples: Vec<f32>, ask: TileRequest) -> Self {
        let adaptive = ask.hybrid == ResonatorHybridMode::Adaptive;
        let sharp = TileRequest {
            alpha_mode: if adaptive {
                ResonatorAlphaMode::ConstBandwidth
            } else {
                ask.alpha_mode
            },
            ..ask
        };
        let blend = adaptive.then(|| Blend {
            fast: Bank::new(&TileRequest {
                bandwidth_hz: adaptive_fast_bw(ask.bandwidth_hz),
                ..sharp
            }),
            sharp_cols: Vec::new(),
            fast_cols: Vec::new(),
            out: None,
        });
        Self {
            samples,
            bank: Bank::new(&sharp),
            ask: sharp,
            frame: 0,
            blend,
        }
    }

    /// The number of columns this tile gives.
    pub fn width(&self) -> usize {
        let whole = self.samples.len() / self.ask.hop_size.max(1);
        self.ask
            .col_count
            .min(whole.saturating_sub(self.ask.col_start))
    }

    pub fn step(&mut self) -> Advance {
        let ask = &self.ask;
        if self.frame < ask.col_start + self.width() {
            let end = (self.frame + 1) * ask.hop_size;
            let shown = self.frame >= ask.col_start;
            let run = |bank: &mut Bank| {
                bank.advance(&self.samples, end);
                shown.then(|| SpectrogramColumn {
                    magnitudes: bank.column(&self.samples, end),
                    time_offset: end as f64 / f64::from(ask.sample_rate),
                })
            };
            let column = run(&mut self.bank);
            self.frame += 1;
            if let Some(blend) = &mut self.blend {
                blend.sharp_cols.extend(column);
                blend.fast_cols.extend(run(&mut blend.fast));
                return Advance::Working;
            }
            return column.map_or(Advance::Working, Advance::Column);
        }
        let Some(blend) = &mut self.blend else {
            return Advance::Done;
        };
        let out = blend.out.get_or_insert_with(|| {
            let tonal_fft = adaptive_tonal_fft(ask.fft_size);
            let tonal = compute_stft_columns(
                &self.samples,
                ask.sample_rate,
                tonal_fft,
                ask.hop_size,
                ask.col_start,
                ask.col_count,
            );
            let grid = ResonatorGrid {
                sample_rate: ask.sample_rate,
                fft_size: ask.fft_size,
                hop_size: ask.hop_size,
                layout: ask.layout,
                freq_range: ask.freq_range,
                bandwidth_hz: ask.bandwidth_hz,
            };
            let mut cols = std::mem::take(&mut blend.sharp_cols);
            apply_adaptive_blend(&mut cols, &blend.fast_cols, &tonal, &grid, tonal_fft);
            cols.into_iter()
        });
        out.next().map_or(Advance::Done, Advance::Column)
    }
}

/// A bank of resonators in one or more parts, each at its own rate.
struct Bank {
    setup: ResoSetup,
    parts: Vec<Part>,
    /// Each bank bin's magnitude at the last column.
    mags: Vec<f32>,
    /// For `Clean`: how each output row is read from the FFTs.
    hold: Option<Hold>,
}

impl Bank {
    fn new(ask: &TileRequest) -> Self {
        let rate = f64::from(ask.sample_rate);
        let setup = build_reso_setup(
            ask.sample_rate,
            ask.fft_size,
            ask.bandwidth_hz,
            ask.alpha_mode,
            ask.q,
            ask.layout,
            ask.freq_range,
            1.0,
        );
        let (lo, hi) = bank_band(ask.sample_rate, ask.layout, ask.freq_range);
        let (lo, hi) = (f64::from(lo), f64::from(hi));
        let clean = ask.hybrid == ResonatorHybridMode::Clean;
        // How far outside its rows a part must have the sound as it was: the
        // main lobe of the shorter FFT (4 of its bins) and the resonators' own
        // width. `Clean` removes what comes from further away. Without it a
        // line outside the rows can be seen in them from further, and the parts
        // of a band would not join.
        let lobe = 4.0 * rate / CLEAN_FFTS[0] as f64;
        let widest = setup
            .configs
            .iter()
            .map(|c| pole_bandwidth(f64::from(c.alpha), rate))
            .fold(0.0, f64::max);
        let guard = lobe.max(if clean { 5.0 } else { 12.0 } * widest);
        let most = if clean { MOST_PARTS } else { 1 };
        let rows = ask.fft_size / 2 + 1;
        let (count, plan) = Rate::choose(rate, hi - lo, guard, rows, ask.hop_size, most);
        let width = (hi - lo) / count as f64;
        let part_of = |hz: f64| (((hz - lo) / width) as usize).min(count - 1);
        // The middle of a part is a frequency of the FFTs of [`hold_to_ffts`], so
        // that levels are read between the same bins as there.
        let bin_hz = rate / CLEAN_PADDED as f64;
        let mut parts: Vec<Part> = (0..count)
            .map(|n| ((lo + (n as f64 + 0.5) * width) / bin_hz).round() * bin_hz)
            .map(|middle| Part::new(middle, plan, rate))
            .collect();
        for config in &setup.configs {
            let part = &mut parts[part_of(f64::from(config.freq))];
            part.add_resonator(f64::from(config.freq), f64::from(config.alpha), rate);
        }
        let hold = clean.then(|| {
            let bandwidth = middle_bandwidth_hz(
                ask.sample_rate,
                ask.bandwidth_hz,
                ask.alpha_mode,
                ask.q,
                ask.layout,
                ask.freq_range,
            );
            let step = (hi - lo) / (rows - 1).max(1) as f64;
            let row_hz = |row: usize| lo + row as f64 * step;
            // The rows are in order of frequency, so each part has a run of them.
            let mut of_part = vec![0usize; count];
            for row in 0..rows {
                of_part[part_of(row_hz(row))] += 1;
            }
            Hold::new(
                &parts,
                &of_part,
                rate,
                delay_samples(ask.sample_rate, bandwidth),
                lo,
                step,
                f64::from(CLEAN_MARGIN) * ask.fft_size as f64 * 0.5,
            )
        });
        Self {
            mags: Vec::with_capacity(setup.configs.len()),
            setup,
            parts,
            hold,
        }
    }

    /// Runs the resonators over the sound up to sample `end`.
    fn advance(&mut self, samples: &[f32], end: usize) {
        for part in &mut self.parts {
            part.advance(samples, end);
        }
    }

    /// The rows after [`Self::advance`] to `end`.
    fn column(&mut self, samples: &[f32], end: usize) -> Vec<f32> {
        self.mags.clear();
        for part in &self.parts {
            let levels = part.s_re.iter().zip(&part.s_im);
            self.mags
                .extend(levels.map(|(re, im)| (re * re + im * im).sqrt()));
        }
        let scale = self.setup.mag_scale;
        let mut rows: Vec<f32> = match &self.setup.row_to_bank {
            Some(map) => map.iter().map(|&k| self.mags[k] * scale).collect(),
            None => self.mags.iter().map(|m| m * scale).collect(),
        };
        if let Some(hold) = &mut self.hold {
            hold.lower(&mut rows, &mut self.parts, samples, end);
        }
        rows
    }
}

/// The bandwidth of a pole with smoothing factor `alpha`, in Hz.
fn pole_bandwidth(alpha: f64, rate: f64) -> f64 {
    -(1.0 - alpha).ln() * rate / std::f64::consts::TAU
}

/// How a part's samples are thinned out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rate {
    /// One of this many samples is kept.
    step: usize,
    /// The length of the filter before that, in samples. An odd number.
    taps: usize,
}

impl Rate {
    /// The number of parts, at most `most`, and the rate for each that need
    /// the least work for `rows` rows over `band` Hz.
    fn choose(
        rate: f64,
        band: f64,
        guard: f64,
        rows: usize,
        hop: usize,
        most: usize,
    ) -> (usize, Self) {
        let mut best = (1, Self { step: 1, taps: 1 });
        // Multiplications for each sample of the recording: 4 for each tap of a
        // filter, with what goes round them, and 12 for each resonator.
        let mut least = 12.0 * rows as f64;
        for parts in (0..).map(|n| 1usize << n).take_while(|&n| n <= most) {
            let pass = band / parts as f64 / 2.0 + guard;
            for step in (1..)
                .map(|n| 1usize << n)
                .take_while(|&s| hop.is_multiple_of(s))
            {
                // From the end of the part's band to where the filter must have
                // removed what would come back into it. With a steeper filter,
                // clicks are smeared: 1% of the cells were over 1 dB off.
                let fall = rate / step as f64 - 2.0 * pass;
                if fall < 1.2 * pass {
                    break;
                }
                let turn = std::f64::consts::TAU * fall / rate;
                let taps = ((STOP_DB - 7.95) / (2.285 * turn)).ceil() as usize | 1;
                let work = (parts * 4 * taps + 12 * rows) as f64 / step as f64;
                if work < least {
                    least = work;
                    best = (parts, Self { step, taps });
                }
            }
        }
        best
    }

    /// The filter: a low pass at half the kept samples' rate.
    fn filter(self) -> Vec<f64> {
        let half = (self.taps / 2) as f64;
        let beta = 0.1102 * (STOP_DB - 8.7);
        let cut = 1.0 / self.step as f64;
        let taps: Vec<f64> = (0..self.taps)
            .map(|i| {
                let x = i as f64 - half;
                let sinc = if x == 0.0 {
                    cut
                } else {
                    (std::f64::consts::PI * cut * x).sin() / (std::f64::consts::PI * x)
                };
                let r = if half == 0.0 { 0.0 } else { x / half };
                sinc * bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt())
            })
            .collect();
        let sum: f64 = taps.iter().sum();
        taps.iter().map(|t| t / sum).collect()
    }
}

/// The modified Bessel function of the first kind, order 0.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut n) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * n)).powi(2);
        sum += term;
        n += 1.0;
    }
    sum
}

/// The resonators of one part of the band.
struct Part {
    rate: Rate,
    /// The frequency that is moved to 0, in turns for each sample.
    turns: f64,
    middle_hz: f64,
    /// The filter with the move to 0 Hz in it.
    taps_re: Vec<f32>,
    taps_im: Vec<f32>,
    /// The kept samples. Number `n` is at sample `n * rate.step`.
    kept: Vec<Complex32>,
    /// How many of `kept` the resonators have had.
    fed: usize,
    // Each resonator: its pole, its input's weight, and its two stages.
    pole_re: Vec<f32>,
    pole_im: Vec<f32>,
    alpha: Vec<f32>,
    r_re: Vec<f32>,
    r_im: Vec<f32>,
    s_re: Vec<f32>,
    s_im: Vec<f32>,
}

impl Part {
    fn new(middle_hz: f64, rate: Rate, sample_rate: f64) -> Self {
        let turns = middle_hz / sample_rate;
        let half = (rate.taps / 2) as f64;
        let turned: Vec<(f64, f64)> = rate
            .filter()
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (sin, cos) = (-std::f64::consts::TAU * turns * (i as f64 - half)).sin_cos();
                (t * cos, t * sin)
            })
            .collect();
        Self {
            rate,
            turns,
            middle_hz,
            taps_re: turned.iter().map(|t| t.0 as f32).collect(),
            taps_im: turned.iter().map(|t| t.1 as f32).collect(),
            kept: Vec::new(),
            fed: 0,
            pole_re: Vec::new(),
            pole_im: Vec::new(),
            alpha: Vec::new(),
            r_re: Vec::new(),
            r_im: Vec::new(),
            s_re: Vec::new(),
            s_im: Vec::new(),
        }
    }

    /// Adds a resonator whose poles have the smoothing factor `alpha` at the
    /// recording's own rate.
    fn add_resonator(&mut self, hz: f64, alpha: f64, sample_rate: f64) {
        let step = self.rate.step as f64;
        let stays = (1.0 - alpha).powf(step);
        let turn = std::f64::consts::TAU * (hz - self.middle_hz) * step / sample_rate;
        self.pole_re.push((stays * turn.cos()) as f32);
        self.pole_im.push((stays * turn.sin()) as f32);
        self.alpha.push((1.0 - stays) as f32);
        for v in [
            &mut self.r_re,
            &mut self.r_im,
            &mut self.s_re,
            &mut self.s_im,
        ] {
            v.push(0.0);
        }
    }

    /// Makes the kept samples up to number `count`. There is silence before
    /// and after `samples`.
    fn keep(&mut self, samples: &[f32], count: usize) {
        let taps = self.taps_re.len();
        let half = taps / 2;
        while self.kept.len() < count {
            let at = self.kept.len() * self.rate.step;
            // The tap for sample 0, or the first sample that has a tap.
            let skip = half.saturating_sub(at).min(taps);
            let from = (at + skip).saturating_sub(half).min(samples.len());
            let heard = &samples[from..(at + half + 1).clamp(from, samples.len())];
            let (mut re, mut im) = (0.0f32, 0.0f32);
            let mut chunks = heard.chunks_exact(8);
            let mut taps_re = self.taps_re[skip..].chunks_exact(8);
            let mut taps_im = self.taps_im[skip..].chunks_exact(8);
            let (mut sum_re, mut sum_im) = ([0.0f32; 8], [0.0f32; 8]);
            for ((x, a), b) in (&mut chunks).zip(&mut taps_re).zip(&mut taps_im) {
                for i in 0..8 {
                    sum_re[i] += x[i] * a[i];
                    sum_im[i] += x[i] * b[i];
                }
            }
            let done = heard.len() / 8 * 8;
            for (i, x) in chunks.remainder().iter().enumerate() {
                re += x * self.taps_re[skip + done + i];
                im += x * self.taps_im[skip + done + i];
            }
            re += sum_re.iter().sum::<f32>();
            im += sum_im.iter().sum::<f32>();
            let turn = (at as f64 * self.turns).fract();
            let (sin, cos) = (-std::f64::consts::TAU * turn).sin_cos();
            self.kept
                .push(Complex32::new(re, im) * Complex32::new(cos as f32, sin as f32));
        }
    }

    /// Runs the resonators over the kept samples up to sample `end`. A kept
    /// sample stands for the `step` samples from its own on.
    fn advance(&mut self, samples: &[f32], end: usize) {
        let count = end / self.rate.step;
        self.keep(samples, count);
        let n = self.alpha.len();
        let (pole_re, pole_im) = (&self.pole_re[..n], &self.pole_im[..n]);
        let alpha = &self.alpha[..n];
        let (r_re, r_im) = (&mut self.r_re[..n], &mut self.r_im[..n]);
        let (s_re, s_im) = (&mut self.s_re[..n], &mut self.s_im[..n]);
        for x in &self.kept[self.fed..count] {
            let (x_re, x_im) = (x.re + NOT_ZERO, x.im + NOT_ZERO);
            for k in 0..n {
                let (p, q, a) = (pole_re[k], pole_im[k], alpha[k]);
                let re = p * r_re[k] - q * r_im[k] + a * x_re;
                let im = p * r_im[k] + q * r_re[k] + a * x_im;
                r_re[k] = re;
                r_im[k] = im;
                let (u, v) = (s_re[k], s_im[k]);
                s_re[k] = p * u - q * v + a * re;
                s_im[k] = p * v + q * u + a * im;
            }
        }
        self.fed = count;
    }
}

/// [`hold_to_ffts`] on the kept samples of a bank's parts.
struct Hold {
    fft: Arc<dyn Fft<f32>>,
    /// The FFTs' length: [`CLEAN_PADDED`] samples of the recording.
    len: usize,
    windows: Vec<HoldWindow>,
    /// How many samples later than the sound it shows a column is.
    late: f64,
    parts: Vec<HoldPart>,
    /// The loudest of the bins on a row is taken this far each way, in bins.
    half: f64,
    buffer: Vec<Complex32>,
    scratch: Vec<Complex32>,
    levels: Vec<f32>,
}

struct HoldWindow {
    /// The first kept sample in the window, from the one at the column's end.
    from: isize,
    weights: Vec<f32>,
    /// The level of a tone as the resonators give it.
    scale: f32,
}

struct HoldPart {
    /// Each row's place among the FFT's bins, from the lowest frequency.
    rows: Vec<f64>,
}

impl Hold {
    #[allow(clippy::too_many_arguments)]
    fn new(
        parts: &[Part],
        rows_of_part: &[usize],
        rate: f64,
        late: f64,
        lo: f64,
        row_hz: f64,
        level: f64,
    ) -> Self {
        let step = parts[0].rate.step;
        let len = CLEAN_PADDED / step;
        let fft = FftPlanner::new().plan_fft_forward(len);
        let windows = CLEAN_FFTS
            .iter()
            .map(|&size| {
                // In kept samples from the column's end.
                let (middle, half) = (-late / step as f64, size as f64 / 2.0 / step as f64);
                let from = (middle - half).ceil();
                let weights: Vec<f64> = (0..)
                    .map(|i| (from + i as f64 - middle + half) / (2.0 * half))
                    .take_while(|&t| t < 1.0)
                    .map(blackman_harris_at)
                    .collect();
                HoldWindow {
                    from: from as isize,
                    scale: (level / weights.iter().sum::<f64>()) as f32,
                    weights: weights.iter().map(|&w| w as f32).collect(),
                }
            })
            .collect();
        let bins_per_hz = CLEAN_PADDED as f64 / rate;
        let mut row = 0;
        let parts = parts
            .iter()
            .zip(rows_of_part)
            .map(|(part, &count)| {
                let rows = (row..row + count)
                    .map(|r| {
                        let hz = lo + r as f64 * row_hz - part.middle_hz;
                        hz * bins_per_hz + (len / 2) as f64
                    })
                    .collect();
                row += count;
                HoldPart { rows }
            })
            .collect();
        Self {
            buffer: vec![Complex32::default(); len],
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            levels: vec![0.0; len],
            fft,
            len,
            windows,
            late,
            parts,
            // A bit more, so that a bin halfway between two rows is in both.
            half: row_hz * bins_per_hz / 2.0 + 0.001,
        }
    }

    /// Lowers the rows of the column that ends at sample `end`.
    fn lower(&mut self, rows: &mut [f32], parts: &mut [Part], samples: &[f32], end: usize) {
        debug_assert!(self.late >= 0.0);
        let mut row = 0;
        for (part, place) in parts.iter_mut().zip(&self.parts) {
            let rows = &mut rows[row..row + place.rows.len()];
            row += place.rows.len();
            let at_end = (end / part.rate.step) as isize;
            for window in &self.windows {
                let from = at_end + window.from;
                let to = (from + window.weights.len() as isize).max(0) as usize;
                part.keep(samples, to);
                self.buffer.fill(Complex32::default());
                for (i, (x, w)) in self.buffer.iter_mut().zip(&window.weights).enumerate() {
                    if let Ok(n) = usize::try_from(from + i as isize) {
                        *x = part.kept[n] * w;
                    }
                }
                self.fft
                    .process_with_scratch(&mut self.buffer, &mut self.scratch);
                // The FFT gives 0 Hz first, then up, then the negative ones.
                let (up, down) = self.buffer.split_at(self.len / 2);
                for (level, c) in self.levels.iter_mut().zip(down.iter().chain(up)) {
                    *level = window.scale * (c.re * c.re + c.im * c.im).sqrt();
                }
                let last = self.len - 1;
                for (m, &middle) in rows.iter_mut().zip(&place.rows) {
                    let i = (middle.max(0.0) as usize).min(last - 1);
                    let f = (middle - i as f64).clamp(0.0, 1.0) as f32;
                    let mut most = self.levels[i] * (1.0 - f) + self.levels[i + 1] * f;
                    let a = (middle - self.half).max(0.0).ceil() as usize;
                    let b = (middle + self.half) as usize;
                    for &level in self.levels.get(a..=b.min(last)).unwrap_or(&[]) {
                        most = most.max(level);
                    }
                    *m = m.min(most);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "tile_tests.rs"]
mod tests;
