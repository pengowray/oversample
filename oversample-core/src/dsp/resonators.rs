// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Thin adapter over the [`resonators`] crate — Alexandre François's Resonate
//! algorithm.
//!
//! The upstream crate implements the paper faithfully; this module only
//! reshapes its output into the project's [`SpectrogramColumn`] layout and
//! scales magnitudes to match STFT brightness so existing gain / floor_db
//! controls behave identically in Spectrogram and Resonators views.
//!
//! # Layout
//!
//! For compatibility with the existing spectrogram pipeline, we build a
//! linear-frequency bank of `num_bins = fft_size / 2 + 1` resonators covering
//! 0..Nyquist with `f_k = k · (sr/2) / (num_bins - 1)`. Downstream code
//! (row→freq mapping, tile blit, freq markers) needs no special cases.
//!
//! # References
//!
//! - Algorithm: <https://alexandrefrancois.org/Resonate/>
//! - C++ reference: <https://github.com/alexandrefrancois/noFFT>
//! - Rust reference (this crate): <https://github.com/jhartquist/resonators>

mod tile;
pub use tile::{ResonatorTile, TileRequest};

use crate::dsp::fft::compute_stft_columns;
use crate::types::SpectrogramColumn;
use resonators::{alpha_from_tau, ResonatorBank, ResonatorConfig};

/// Frequency-bin spacing for a resonator bank.
///
/// Output always has `fft_size/2 + 1` rows (matching STFT so the rest of the
/// rendering pipeline stays linear); this enum only affects where the actual
/// resonators sit in frequency space. `Log` bins are resampled to the linear
/// output rows by nearest-bin-in-log-space mapping, which draws bat harmonics
/// as clean stripes while keeping the axis / overlay code unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ResonatorLayout {
    /// Evenly-spaced linear bins from 0 to Nyquist — same layout as the STFT.
    #[default]
    Linear,
    /// Log-spaced bins from `LOG_MIN_FREQ_HZ` to Nyquist. Gives more detail
    /// at low frequencies and concentrates bins where harmonic bat calls
    /// actually live.
    Log,
}

impl ResonatorLayout {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Log => "Log",
        }
    }

    pub const ALL: &'static [ResonatorLayout] = &[Self::Linear, Self::Log];
}

/// How each resonator's bandwidth (and thus its time/frequency tradeoff) is
/// chosen across the bank.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ResonatorAlphaMode {
    /// One global bandwidth (Hz) for every bin — uniform tradeoff at all
    /// frequencies. Q = f/bw rises with frequency, so high bins are needlessly
    /// slow. This is the original behavior the bandwidth slider is tuned for.
    #[default]
    ConstBandwidth,
    /// Constant Q: `bw_k = f_k / q`, so low bins are narrow (sharp in frequency)
    /// and high bins are wide (fast in time). Matches FM bat calls — sharp
    /// tonal/low structure, crisp tracking of fast high-frequency sweeps. The Q
    /// value is supplied separately (see `compute_resonator_columns`).
    ConstQ,
}

impl ResonatorAlphaMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::ConstBandwidth => "Const bandwidth",
            Self::ConstQ => "Const Q",
        }
    }

    pub const ALL: &'static [ResonatorAlphaMode] = &[Self::ConstBandwidth, Self::ConstQ];
}

/// FFT-steered hybrid post-processing for the resonator view. Both modes are
/// per-pixel combinations of spectrograms on the shared linear bin grid — no
/// time-varying filter coefficients, no renderer changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ResonatorHybridMode {
    /// Plain resonator output.
    #[default]
    Off,
    /// A cell is never louder than FFTs of the same moment and frequency
    /// ([`hold_to_ffts`]). The resonators give the fine frequency of a line,
    /// and the FFTs remove its skirts and the tail after a call.
    Clean,
    /// Adaptive blend: an FFT "tonalness" weight blends a SHARP bank (good
    /// frequency precision) with a FAST bank (good time precision) per pixel —
    /// sharp lines on sustained tones, crisp edges on transients.
    Adaptive,
}

impl ResonatorHybridMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Clean => "Clean (FFT-gated)",
            Self::Adaptive => "Adaptive (sharp/fast)",
        }
    }

    pub const ALL: &'static [ResonatorHybridMode] = &[Self::Off, Self::Clean, Self::Adaptive];
}

/// The window lengths that `Clean` compares with, for files. The short one
/// ends the tail after a call, the long one cuts the skirts beside a line.
pub const CLEAN_FFTS: [usize; 2] = [1024, 2048];
/// How far a cell may be over the FFTs in `Clean`: 3 dB, so that the FFTs
/// don't change the level inside a line.
const CLEAN_MARGIN: f32 = std::f32::consts::SQRT_2;
/// Every window of `Clean` is padded to this length, so that its bins are
/// near enough to each other to read a level between them.
const CLEAN_PADDED: usize = 4096;
/// Fast-bank bandwidth as a multiple of the sharp bank's, for `Adaptive`.
const HYBRID_FAST_MULT: f32 = 20.0;
/// Tonalness sensitivity for `Adaptive` (higher ⇒ switches to the fast bank on
/// smaller temporal changes).
const HYBRID_TONAL_K: f32 = 80.0;

/// Lowest frequency for log-spaced layouts. Below this the display shows the
/// lowest log bin's magnitude (no subsonic resonators).
pub const LOG_MIN_FREQ_HZ: f32 = 20.0;

/// Sample rate divided by this gives the Auto bandwidth.
pub const AUTO_BANDWIDTH_DIVISOR: f32 = 2500.0;
/// Lowest Auto bandwidth (Hz).
pub const AUTO_BANDWIDTH_MIN_HZ: f32 = 5.0;
/// Highest Auto bandwidth (Hz).
pub const AUTO_BANDWIDTH_MAX_HZ: f32 = 1000.0;

/// The bandwidth (Hz) the Resonators view uses when its bandwidth is on
/// Auto: `sample_rate / 2500`, held between 5 and 1000 Hz. Measured as the
/// useful plain bandwidth: about 154 Hz at 384 kHz, where 20 Hz smeared bat
/// calls along time, and about 18 Hz at 44.1 kHz.
pub fn auto_bandwidth_hz(sample_rate: f32) -> f32 {
    (sample_rate / AUTO_BANDWIDTH_DIVISOR).clamp(AUTO_BANDWIDTH_MIN_HZ, AUTO_BANDWIDTH_MAX_HZ)
}

/// Two equal poles, each of bandwidth `b`, are 3 dB down at `0.6436 b`:
/// `sqrt(sqrt(2) - 1)`.
const TWO_POLE_WIDTH: f32 = 0.643_594_25;

/// The smoothing factor of each of a resonator's two poles, so that the two
/// together are 3 dB down at `bandwidth_hz` from its frequency, as one pole
/// of that bandwidth is.
///
/// One pole falls by only 6 dB for each doubling of the distance, so a loud
/// call lit up every frequency in view and faded slowly after its end. Two
/// poles fall by 12 dB. They cost nothing more: the bank computes its second
/// stage in any case.
fn pole_alpha(sample_rate: f32, bandwidth_hz: f32) -> f32 {
    let tau = TWO_POLE_WIDTH / (std::f32::consts::TAU * bandwidth_hz);
    alpha_from_tau(tau, sample_rate)
}

/// The delay of a resonator in time constants of its poles: when it has half
/// the level of a tone that starts at 0. Its loudest answer to a click comes
/// after 1. With the mean, 2, sweeps were drawn up to 0.4 ms early at 154 Hz.
const DELAY_TAUS: f64 = 1.68;

/// How many samples a sound is late in a resonator of `bandwidth_hz`.
pub fn delay_samples(sample_rate: u32, bandwidth_hz: f32) -> f64 {
    let a = f64::from(pole_alpha(sample_rate as f32, bandwidth_hz.max(0.1)));
    DELAY_TAUS * (1.0 - a) / a
}

/// No blur reaches further than this many samples in time: the shorter window
/// of `Clean` ends there.
pub const BLUR_SAMPLES: usize = CLEAN_FFTS[0] / 2;
/// Blur further under a line than this is left out.
pub const BLUR_FLOOR_DB: f32 = -45.0;

/// How far under a line's level the line's own blur is, in the bank's picture
/// (`parts[0]`) and in each FFT that `Clean` holds it to. A cell can have no
/// more of the line than the lowest of the parts.
pub struct LineBlur {
    pub parts: Vec<BlurPart>,
}

/// One of the parts of a [`LineBlur`], in dB. The blur along frequency and
/// then along time: for a sweep the two widths add.
pub struct BlurPart {
    /// `[n]`: `n` rows away.
    pub rows: Vec<f32>,
    /// From [`BLUR_SAMPLES`] before the line to as far after it. The middle one
    /// is the line's own column.
    pub cols: Vec<f32>,
}

/// The blur of a line in a picture with rows `row_hz` apart and columns `hop`
/// samples apart.
pub fn line_blur(
    sample_rate: u32,
    bandwidth_hz: f32,
    clean: bool,
    row_hz: f64,
    hop: usize,
) -> LineBlur {
    let rate = f64::from(sample_rate);
    let pole_hz = f64::from(bandwidth_hz / TWO_POLE_WIDTH);
    let reach = (BLUR_SAMPLES / hop.max(1)) as i32;
    let part = |row: &dyn Fn(f64) -> f64, col: &dyn Fn(f64) -> f64| {
        let db = |x: f64| (20.0 * x.max(1e-6).log10()) as f32;
        BlurPart {
            rows: (0..)
                .map(|n| db(row(f64::from(n) * row_hz)))
                .take_while(|&v| v > BLUR_FLOOR_DB)
                .collect(),
            cols: (-reach..=reach)
                .map(|n| db(col(f64::from(n) * hop as f64)))
                .collect(),
        }
    };
    let bank = part(&|hz| 1.0 / (1.0 + (hz / pole_hz).powi(2)), &|samples| {
        // The answer to a click, 1 where it is loudest, and 3 dB more, because
        // a line that moves is not at its loudest at the delay.
        let taus = std::f64::consts::TAU * pole_hz * samples / rate + DELAY_TAUS;
        let level = if taus > 0.0 { taus * (1.0 - taus).exp() } else { 0.0 };
        level * std::f64::consts::SQRT_2
    });
    let ffts = CLEAN_FFTS.iter().filter(|_| clean).map(|&size| {
        let window = blackman_harris(size);
        let sum: f64 = window.iter().map(|&w| f64::from(w)).sum();
        part(
            &|hz| {
                let turn = std::f64::consts::TAU * hz / rate;
                let level: f64 = window
                    .iter()
                    .enumerate()
                    .map(|(i, &w)| f64::from(w) * (turn * (i as f64 - size as f64 / 2.0)).cos())
                    .sum();
                level.abs() / sum
            },
            &|samples| {
                let at = samples + size as f64 / 2.0;
                let inside = at >= 0.0 && at < size as f64;
                if inside { f64::from(window[at as usize]) } else { 0.0 }
            },
        )
    });
    let mut parts: Vec<BlurPart> = std::iter::once(bank).chain(ffts).collect();
    // The lowest part counts, so none is needed further away than the
    // narrowest. The bank's own goes on for 5 times as many rows.
    let reach = parts.iter().map(|p| p.rows.len()).min().unwrap_or(0);
    for part in &mut parts {
        part.rows.truncate(reach);
    }
    LineBlur { parts }
}

/// The bandwidth of the resonators in the middle of the bank. With `ConstQ`
/// the others are narrower below it and wider above it.
pub fn middle_bandwidth_hz(
    sample_rate: u32,
    bandwidth_hz: f32,
    alpha_mode: ResonatorAlphaMode,
    q: f32,
    layout: ResonatorLayout,
    freq_range: Option<(f32, f32)>,
) -> f32 {
    match alpha_mode {
        ResonatorAlphaMode::ConstBandwidth => bandwidth_hz,
        ResonatorAlphaMode::ConstQ => {
            let (lo, hi) = bank_band(sample_rate, layout, freq_range);
            ((lo + hi) / 2.0 / q.max(0.1)).max(2.0)
        }
    }
}

/// `bandwidth_hz`, or half the distance between two of `rows` rows over the
/// band when that is more. Narrower resonators would leave gaps between the
/// rows, and a steady call in a gap would be too faint.
pub fn bandwidth_without_gaps(
    bandwidth_hz: f32,
    sample_rate: u32,
    layout: ResonatorLayout,
    freq_range: Option<(f32, f32)>,
    rows: usize,
) -> f32 {
    let (lo, hi) = bank_band(sample_rate, layout, freq_range);
    bandwidth_hz.max((hi - lo) / rows.saturating_sub(1).max(1) as f32 / 2.0)
}

/// The lowest and highest frequency of the bank, and of the rows it gives.
fn bank_band(
    sample_rate: u32,
    layout: ResonatorLayout,
    freq_range: Option<(f32, f32)>,
) -> (f32, f32) {
    let nyq = sample_rate as f32 * 0.5;
    freq_range
        .map(|(lo, hi)| (lo.max(0.01), hi.min(nyq).max(lo + 0.1)))
        .unwrap_or_else(|| match layout {
            ResonatorLayout::Linear => (0.01, nyq),
            ResonatorLayout::Log => (LOG_MIN_FREQ_HZ.max(0.01), nyq.max(LOG_MIN_FREQ_HZ * 2.0)),
        })
}

/// Recommended warm-up samples for a given bandwidth.
///
/// Returns ≈5τ samples, where τ = 1/(2π·bandwidth). By then the two poles
/// have converged to within 0.5% of steady state.
pub fn warmup_samples(sample_rate: u32, bandwidth_hz: f32) -> usize {
    let bw = bandwidth_hz.max(1.0);
    let tau_secs = 1.0 / (std::f32::consts::TAU * bw);
    (5.0 * tau_secs * sample_rate as f32).ceil().max(256.0) as usize
}

/// Compute resonator columns over a slice of audio samples.
///
/// Parameters mirror `dsp::fft::compute_stft_columns`:
/// - `fft_size` determines `num_bins = fft_size/2 + 1` (frequency resolution).
/// - `hop_size` is the output column interval in samples.
/// - `col_start`/`col_count` select which columns to emit (0-based, counted
///   from sample 0 of the input slice). A fresh bank is built per call, so
///   the caller should pre-pad with warm-up samples and pass `col_start` =
///   the warm-up column count.
///
/// `bandwidth_hz` sets the per-bin EMA bandwidth in `ConstBandwidth` mode
/// (uniform across all bins); smaller ⇒ sharper bins, slower tracking. In
/// `ConstQ` mode `bandwidth_hz` is ignored and each bin uses `bw_k = f_k / q`.
///
/// Output magnitudes are scaled by `fft_size * 0.5` to match the one-sided
/// STFT magnitude with Hann coherent gain, so existing brightness controls
/// work the same way in both views.
pub fn compute_resonator_columns(
    samples: &[f32],
    sample_rate: u32,
    fft_size: usize,
    hop_size: usize,
    col_start: usize,
    col_count: usize,
    bandwidth_hz: f32,
    alpha_mode: ResonatorAlphaMode,
    q: f32,
    layout: ResonatorLayout,
    freq_range: Option<(f32, f32)>,
) -> Vec<SpectrogramColumn> {
    let output_bins = fft_size / 2 + 1;
    if samples.is_empty() || output_bins == 0 || col_count == 0 || hop_size == 0 {
        return vec![];
    }

    // Tile path runs full-density: density is already baked into `fft_size`
    // (the adaptive FFT shrinks output_bins for loaded files).
    let setup = build_reso_setup(
        sample_rate,
        fft_size,
        bandwidth_hz,
        alpha_mode,
        q,
        layout,
        freq_range,
        1.0,
    );
    let mut bank = ResonatorBank::new(&setup.configs, sample_rate as f32);

    let col_end = col_start + col_count;
    let total_samples = samples.len();
    let mut out: Vec<SpectrogramColumn> = Vec::with_capacity(col_count);

    // Stream hop-by-hop instead of calling `bank.resonate()` — that method
    // allocates a `Vec<Complex32>` the size of (n_frames * n_bins) up front
    // (~1 MB per baseline tile) which we'd then discard. Processing one hop
    // at a time and reading magnitudes directly from bank state avoids the
    // intermediate buffer entirely.
    let mut pos = 0usize;
    for frame in 0..col_end {
        let next = pos + hop_size;
        if next > total_samples {
            break;
        }
        bank.process_samples(&samples[pos..next]);
        pos = next;

        if frame < col_start {
            continue;
        }

        // Library state reflects end of this hop.
        let time_offset = ((frame + 1) * hop_size) as f64 / sample_rate as f64;
        out.push(SpectrogramColumn {
            magnitudes: setup.read_mags(&bank),
            time_offset,
        });
    }

    out
}

/// The fast-bank bandwidth `Adaptive` derives from the sharp (user) bandwidth.
/// Exposed so the live path can build a matching second persistent bank.
pub fn adaptive_fast_bw(bandwidth_hz: f32) -> f32 {
    (bandwidth_hz * HYBRID_FAST_MULT).clamp(200.0, 4000.0)
}

/// The short FFT size `Adaptive` uses for transient detection (good time res).
pub fn adaptive_tonal_fft(fft_size: usize) -> usize {
    256.min(fft_size).max(16)
}

/// What rows and columns of resonator output stand for.
#[derive(Clone, Copy, Debug)]
pub struct ResonatorGrid {
    pub sample_rate: u32,
    /// The FFT size that the levels are scaled to match.
    pub fft_size: usize,
    pub hop_size: usize,
    pub layout: ResonatorLayout,
    /// The band of the rows. `None`: up to half the sample rate.
    pub freq_range: Option<(f32, f32)>,
    /// The bandwidth of the resonators, for their delay
    /// ([`middle_bandwidth_hz`]).
    pub bandwidth_hz: f32,
}

impl ResonatorGrid {
    /// The first row's frequency and the distance between rows, in Hz.
    fn rows(&self, count: usize) -> (f32, f32) {
        let (lo, hi) = bank_band(self.sample_rate, self.layout, self.freq_range);
        (lo, (hi - lo) / count.saturating_sub(1).max(1) as f32)
    }

    /// The sample whose sound column `col` shows. The bank has read `hop`
    /// samples more than the column's number says, and it is late by its delay.
    fn moment(&self, col: usize) -> f64 {
        ((col + 1) * self.hop_size) as f64 - delay_samples(self.sample_rate, self.bandwidth_hz)
    }
}

/// Lowers each cell of `cols` to 3 dB over the lowest of its FFTs, one for
/// each of `sizes`, centred on the moment that the cell shows. Column `n` of
/// `cols` is column `first_col + n` counted from the start of `samples`.
/// Where a window reaches past `samples`, there is silence.
///
/// The windows are Blackman-Harris, which has no side lobes to be seen: with
/// Hann windows a loud call had stripes above and below it.
pub fn hold_to_ffts(
    cols: &mut [SpectrogramColumn],
    samples: &[f32],
    grid: &ResonatorGrid,
    first_col: usize,
    sizes: &[usize],
) {
    let Some(rows) = cols.first().map(|c| c.magnitudes.len()) else {
        return;
    };
    let (lo, step) = grid.rows(rows);
    let bins_per_hz = CLEAN_PADDED as f32 / grid.sample_rate as f32;
    let mut planner = realfft::RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(CLEAN_PADDED);
    let (mut input, mut spectrum) = (fft.make_input_vec(), fft.make_output_vec());
    let mut levels = vec![0.0f32; spectrum.len()];
    let last = levels.len() - 1;
    for &size in sizes {
        let size = size.min(CLEAN_PADDED);
        let window = blackman_harris(size);
        // The level of a tone as the resonators give it.
        let scale = CLEAN_MARGIN * grid.fft_size as f32 * 0.5 / window.iter().sum::<f32>();
        for (n, col) in cols.iter_mut().enumerate() {
            let from = grid.moment(first_col + n).round() as isize - size as isize / 2;
            input.fill(0.0);
            for (i, (x, w)) in input.iter_mut().zip(&window).enumerate() {
                let at = from + i as isize;
                if let Some(&v) = usize::try_from(at).ok().and_then(|at| samples.get(at)) {
                    *x = v * w;
                }
            }
            fft.process(&mut input, &mut spectrum).expect("FFT failed");
            for (level, c) in levels.iter_mut().zip(&spectrum) {
                *level = scale * (c.re * c.re + c.im * c.im).sqrt();
            }
            for (row, m) in col.magnitudes.iter_mut().enumerate() {
                let middle = (lo + row as f32 * step) * bins_per_hz;
                let i = (middle as usize).min(last - 1);
                let f = (middle - i as f32).clamp(0.0, 1.0);
                let mut most = levels[i] * (1.0 - f) + levels[i + 1] * f;
                // A row that several bins fall on has the loudest of them.
                let half = step * bins_per_hz / 2.0;
                let (a, b) = (
                    (middle - half).max(0.0).ceil() as usize,
                    (middle + half) as usize,
                );
                for &level in levels.get(a..=b.min(last)).unwrap_or(&[]) {
                    most = most.max(level);
                }
                *m = m.min(most);
            }
        }
    }
}

/// The one FFT size `Clean` can use on live sound, which has no samples after
/// the newest column: a window no longer than twice the resonators' delay ends
/// before the newest sample.
pub fn live_clean_fft(sample_rate: u32, bandwidth_hz: f32) -> usize {
    let most = (2.0 * delay_samples(sample_rate, bandwidth_hz)) as usize;
    let size = if most.is_power_of_two() {
        most
    } else {
        most.next_power_of_two() / 2
    };
    size.clamp(64, CLEAN_FFTS[1])
}

fn blackman_harris(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| blackman_harris_at(i as f64 / n as f64) as f32)
        .collect()
}

/// The Blackman-Harris window at `t`, from 0 to 1 over its length.
fn blackman_harris_at(t: f64) -> f64 {
    let t = std::f64::consts::TAU * t;
    0.35875 - 0.48829 * t.cos() + 0.14128 * (2.0 * t).cos() - 0.01168 * (3.0 * t).cos()
}

/// Apply the `Adaptive` hybrid IN PLACE into `sharp`: blend the sharp bank with
/// a `fast` bank (same grid, same columns) by a per-pixel tonalness weight from
/// a short `tonal` FFT. `grid` is the sharp bank's. Shared by the tile path and
/// the live path.
pub fn apply_adaptive_blend(
    sharp: &mut [SpectrogramColumn],
    fast: &[SpectrogramColumn],
    tonal: &[SpectrogramColumn],
    grid: &ResonatorGrid,
    tonal_fft: usize,
) {
    if fast.is_empty() || tonal.is_empty() {
        return;
    }
    let Some(rows) = sharp.first().map(|c| c.magnitudes.len()) else {
        return;
    };
    let tmax = tonal
        .iter()
        .flat_map(|c| c.magnitudes.iter().copied())
        .fold(0.0f32, f32::max)
        .max(1e-9);
    let tonal_nb = tonal[0].magnitudes.len();
    let (lo, step) = grid.rows(rows);
    let bin = |b: usize| {
        let hz = lo + b as f32 * step;
        ((hz * tonal_fft as f32 / grid.sample_rate as f32).round() as usize).min(tonal_nb - 1)
    };
    // The columns that show the same moment. A column of the FFT starts at its
    // number times the hop and shows the middle of its window.
    let hop = grid.hop_size as f64;
    let late = delay_samples(grid.sample_rate, grid.bandwidth_hz);
    let fast_late = delay_samples(grid.sample_rate, adaptive_fast_bw(grid.bandwidth_hz));
    let fast_shift = ((fast_late - late) / hop).round() as isize;
    let tonal_shift = (1.0 - (late + tonal_fft as f64 / 2.0) / hop).round() as isize;
    let (flen, tlen) = (fast.len() as isize, tonal.len() as isize);
    for (j, col) in sharp.iter_mut().enumerate() {
        let fastc = &fast[(j as isize + fast_shift).clamp(0, flen - 1) as usize].magnitudes;
        let ti = (j as isize + tonal_shift).clamp(0, tlen - 1) as usize;
        let tnow = &tonal[ti].magnitudes;
        let tpre = &tonal[ti.saturating_sub(1)].magnitudes;
        let n = col.magnitudes.len().min(fastc.len());
        for b in 0..n {
            let tb = bin(b);
            let d = (tnow[tb] - tpre[tb]).abs() / tmax;
            let w = 1.0 / (1.0 + HYBRID_TONAL_K * d);
            col.magnitudes[b] = w * col.magnitudes[b] + (1.0 - w) * fastc[b];
        }
    }
}

/// Resonator columns with optional FFT-steered hybrid post-processing
/// ([`ResonatorHybridMode`]). `Off` is exactly [`compute_resonator_columns`];
/// `Clean` lowers cells to the level of FFTs ([`hold_to_ffts`]); `Adaptive`
/// blends a sharp and a fast bank by an FFT tonalness weight. The live path
/// calls the same functions on its persistent bank's columns.
///
/// For `Clean`, `samples` should go on for half of the longest of
/// [`CLEAN_FFTS`] past the last column.
///
/// Extra cost over plain resonators: `Clean` adds two FFTs for each column;
/// `Adaptive` adds a second resonator bank plus a short FFT.
#[allow(clippy::too_many_arguments)]
pub fn compute_resonator_hybrid_columns(
    samples: &[f32],
    sample_rate: u32,
    fft_size: usize,
    hop_size: usize,
    col_start: usize,
    col_count: usize,
    bandwidth_hz: f32,
    alpha_mode: ResonatorAlphaMode,
    q: f32,
    layout: ResonatorLayout,
    freq_range: Option<(f32, f32)>,
    hybrid: ResonatorHybridMode,
) -> Vec<SpectrogramColumn> {
    let grid = |alpha_mode| ResonatorGrid {
        sample_rate,
        fft_size,
        hop_size,
        layout,
        freq_range,
        bandwidth_hz: middle_bandwidth_hz(
            sample_rate,
            bandwidth_hz,
            alpha_mode,
            q,
            layout,
            freq_range,
        ),
    };
    match hybrid {
        ResonatorHybridMode::Off => compute_resonator_columns(
            samples,
            sample_rate,
            fft_size,
            hop_size,
            col_start,
            col_count,
            bandwidth_hz,
            alpha_mode,
            q,
            layout,
            freq_range,
        ),
        ResonatorHybridMode::Clean => {
            let mut cols = compute_resonator_columns(
                samples,
                sample_rate,
                fft_size,
                hop_size,
                col_start,
                col_count,
                bandwidth_hz,
                alpha_mode,
                q,
                layout,
                freq_range,
            );
            hold_to_ffts(
                &mut cols,
                samples,
                &grid(alpha_mode),
                col_start,
                &CLEAN_FFTS,
            );
            cols
        }
        ResonatorHybridMode::Adaptive => {
            // Sharp bank = the user's bandwidth (sharp/slow); fast bank = wider
            // (fast/blurry). Adaptive defines its own tradeoff, so both banks use
            // ConstBandwidth regardless of `alpha_mode`.
            let mut sharp = compute_resonator_columns(
                samples,
                sample_rate,
                fft_size,
                hop_size,
                col_start,
                col_count,
                bandwidth_hz,
                ResonatorAlphaMode::ConstBandwidth,
                q,
                layout,
                freq_range,
            );
            let fast = compute_resonator_columns(
                samples,
                sample_rate,
                fft_size,
                hop_size,
                col_start,
                col_count,
                adaptive_fast_bw(bandwidth_hz),
                ResonatorAlphaMode::ConstBandwidth,
                q,
                layout,
                freq_range,
            );
            let tonal_fft = adaptive_tonal_fft(fft_size);
            let tonal = compute_stft_columns(
                samples,
                sample_rate,
                tonal_fft,
                hop_size,
                col_start,
                col_count,
            );
            apply_adaptive_blend(
                &mut sharp,
                &fast,
                &tonal,
                &grid(ResonatorAlphaMode::ConstBandwidth),
                tonal_fft,
            );
            sharp
        }
    }
}

/// Shared resonator-bank setup (frequency layout, per-bin configs, log row-map,
/// magnitude scale) — built once and reused by both the one-shot
/// [`compute_resonator_columns`] and the persistent [`StreamingResonators`].
struct ResoSetup {
    configs: Vec<ResonatorConfig>,
    bank_bins: usize,
    row_to_bank: Option<Vec<usize>>,
    mag_scale: f32,
}

impl ResoSetup {
    /// Read the bank's current per-row magnitudes (scaled to STFT brightness),
    /// gathering through the log row-map when present.
    fn read_mags(&self, bank: &ResonatorBank) -> Vec<f32> {
        if let Some(map) = &self.row_to_bank {
            map.iter()
                .map(|&k| bank.magnitude(k) * self.mag_scale)
                .collect()
        } else {
            (0..self.bank_bins)
                .map(|k| bank.magnitude(k) * self.mag_scale)
                .collect()
        }
    }
}

/// `density` (0..1) scales the number of *resonators actually computed* without
/// changing `output_bins` (the display row count). At density 1.0 the bank has
/// one resonator per output row (Linear ⇒ identity, no gather). Below 1.0 the
/// bank is built with proportionally fewer resonators and a `row_to_bank` gather
/// stretches them across the fixed output rows — the live-capture lever: the
/// live waterfall's bin count is fixed (513), so we can't shrink the column, but
/// we can compute far fewer resonators (Quarter ⇒ ~4× cheaper).
fn build_reso_setup(
    sample_rate: u32,
    fft_size: usize,
    bandwidth_hz: f32,
    alpha_mode: ResonatorAlphaMode,
    q: f32,
    layout: ResonatorLayout,
    freq_range: Option<(f32, f32)>,
    density: f32,
) -> ResoSetup {
    let sr_f = sample_rate as f32;
    let nyq = sr_f * 0.5;
    let output_bins = fft_size / 2 + 1;
    // Number of resonators actually run. Fewer at low density; never more than
    // one per output row, never fewer than a small floor.
    let bank_bins = if density < 0.999 {
        ((output_bins as f32 * density).round() as usize).clamp(8, output_bins)
    } else {
        output_bins
    };

    // With an explicit range (viewport zoom) all resonators are inside it:
    // the advantage over FFTs, whose bins are always spread to Nyquist.
    let (band_lo, band_hi) = bank_band(sample_rate, layout, freq_range);

    // Build the `bank_bins` resonator frequencies spread across [band_lo,
    // band_hi] per layout.
    let bank_freqs: Vec<f32> = match layout {
        ResonatorLayout::Linear => {
            let denom = (bank_bins - 1).max(1) as f32;
            (0..bank_bins)
                .map(|k| (band_lo + k as f32 * (band_hi - band_lo) / denom).max(0.01))
                .collect()
        }
        ResonatorLayout::Log => {
            let min = band_lo.max(0.01);
            let max = band_hi.max(min * 2.0);
            if bank_bins == 1 {
                vec![min]
            } else {
                let ratio = (max / min).powf(1.0 / (bank_bins - 1) as f32);
                (0..bank_bins).map(|k| min * ratio.powi(k as i32)).collect()
            }
        }
    };

    // Per-bin alpha ("alpha large = fast response"), the same for both poles.
    // ConstBandwidth gives every bin the same bandwidth — the original behavior
    // the bandwidth slider is tuned against. ConstQ sets bw_k = f_k / q, so low
    // bins are sharp in frequency and high bins are fast in time (the per-bin
    // tradeoff suited to FM bat calls). The ConstQ 2 Hz floor keeps the lowest
    // bins' EMA warm-up bounded (those sub-bat bins are rarely the focus).
    let q = q.max(0.1);
    let configs: Vec<ResonatorConfig> = bank_freqs
        .iter()
        .map(|&f| {
            let bw = match alpha_mode {
                ResonatorAlphaMode::ConstBandwidth => bandwidth_hz.clamp(0.1, nyq * 0.99),
                ResonatorAlphaMode::ConstQ => (f / q).clamp(2.0, nyq * 0.99),
            };
            let alpha = pole_alpha(sr_f, bw);
            ResonatorConfig::new(f, alpha, alpha)
        })
        .collect();

    // Map each linear output row to a bank bin (a cheap gather in `read_mags`).
    // Identity for full-density Linear (no map); a linear gather for reduced
    // Linear; the log nearest-map for Log. The output row axis is linear over
    // [band_lo, band_hi] either way, matching the tile blit / freq markers.
    let row_to_bank: Option<Vec<usize>> = match layout {
        ResonatorLayout::Linear if bank_bins == output_bins => None,
        ResonatorLayout::Linear => {
            let denom_out = (output_bins - 1).max(1) as f32;
            let last = bank_bins - 1;
            Some(
                (0..output_bins)
                    .map(|r| ((r as f32 / denom_out) * last as f32).round() as usize)
                    .collect(),
            )
        }
        ResonatorLayout::Log => Some(build_log_row_map(
            output_bins,
            &bank_freqs,
            band_lo,
            band_hi,
        )),
    };

    ResoSetup {
        configs,
        bank_bins,
        row_to_bank,
        mag_scale: (fft_size as f32) * 0.5,
    }
}

/// A persistent streaming resonator bank for live capture. Built once per
/// session/config, it processes each incoming sample exactly once and emits a
/// column per hop — avoiding the dominant cost of the live Resonators view,
/// where [`compute_resonator_columns`] otherwise re-creates and re-warms the
/// whole bank (≈5τ of samples) on every capture tick.
pub struct StreamingResonators {
    bank: ResonatorBank,
    setup: ResoSetup,
    hop_size: usize,
    sample_rate: u32,
}

impl StreamingResonators {
    /// `density` (0..1) computes proportionally fewer resonators while still
    /// emitting `fft_size/2+1` rows (the live waterfall's fixed bin count) — the
    /// live-capture perf lever. 1.0 = one resonator per row.
    pub fn new(
        sample_rate: u32,
        fft_size: usize,
        hop_size: usize,
        bandwidth_hz: f32,
        alpha_mode: ResonatorAlphaMode,
        q: f32,
        layout: ResonatorLayout,
        freq_range: Option<(f32, f32)>,
        density: f32,
    ) -> Self {
        let setup = build_reso_setup(
            sample_rate,
            fft_size,
            bandwidth_hz,
            alpha_mode,
            q,
            layout,
            freq_range,
            density,
        );
        let bank = ResonatorBank::new(&setup.configs, sample_rate as f32);
        Self {
            bank,
            setup,
            hop_size,
            sample_rate,
        }
    }

    /// Run `samples` through the bank without emitting columns — used once after
    /// a (re)build to converge the EMA state from recent buffer history so the
    /// first emitted columns are already settled.
    pub fn warm(&mut self, samples: &[f32]) {
        if !samples.is_empty() {
            self.bank.process_samples(samples);
        }
    }

    /// Feed a hop-aligned `samples` slice and emit one column per whole hop.
    /// `first_col` is the absolute column index of the first emitted column
    /// (only used to compute `time_offset`). Any trailing partial hop is
    /// ignored — callers pass whole-hop chunks.
    pub fn push_hops(&mut self, samples: &[f32], first_col: usize) -> Vec<SpectrogramColumn> {
        let n = samples.len() / self.hop_size;
        let mut out = Vec::with_capacity(n);
        for h in 0..n {
            let s = h * self.hop_size;
            self.bank.process_samples(&samples[s..s + self.hop_size]);
            let col = first_col + h;
            let time_offset = ((col + 1) * self.hop_size) as f64 / self.sample_rate as f64;
            out.push(SpectrogramColumn {
                magnitudes: self.setup.read_mags(&self.bank),
                time_offset,
            });
        }
        out
    }
}

/// For each linear output row (covering [band_lo, band_hi] uniformly), pick
/// the closest bank bin in log-frequency distance. Rows below the lowest
/// bank frequency use the lowest bank bin.
fn build_log_row_map(
    output_bins: usize,
    bank_freqs: &[f32],
    band_lo: f32,
    band_hi: f32,
) -> Vec<usize> {
    let denom = (output_bins - 1).max(1) as f32;
    let last_bank = bank_freqs.len() - 1;
    (0..output_bins)
        .map(|row| {
            let row_freq = (band_lo + row as f32 * (band_hi - band_lo) / denom).max(0.01);
            if row_freq <= bank_freqs[0] {
                return 0;
            }
            if row_freq >= bank_freqs[last_bank] {
                return last_bank;
            }
            let idx = bank_freqs
                .binary_search_by(|&f| {
                    f.partial_cmp(&row_freq)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .unwrap_or_else(|i| i)
                .min(last_bank);
            if idx == 0 {
                return 0;
            }
            let prev = bank_freqs[idx - 1];
            let curr = bank_freqs[idx];
            let dprev = (row_freq / prev).ln().abs();
            let dcurr = (row_freq / curr).ln().abs();
            if dprev <= dcurr {
                idx - 1
            } else {
                idx
            }
        })
        .collect()
}

/// Result of a resonator bank benchmark run.
#[derive(Clone, Copy, Debug)]
pub struct BenchResult {
    /// Number of resonator bins in the bank.
    pub num_bins: usize,
    /// Number of input samples processed per iteration.
    pub samples_per_iter: usize,
    /// Number of iterations run.
    pub iterations: usize,
    /// Wall time for the hot loop, in milliseconds.
    pub elapsed_ms: f64,
}

/// Run a fixed-workload bench timing the resonators crate hot loop. Uses a
/// caller-supplied wall-clock `now_ms` (so this works in WASM via
/// `performance.now()` and natively via `Instant`).
///
/// `num_bins` controls the bank size, `samples_per_iter` the signal length
/// per call, `iterations` how many times the signal is fed through. For
/// meaningful timings, make `samples_per_iter * iterations` large enough
/// that the workload runs for at least a few tens of milliseconds.
///
/// Upstream `process_samples` is autovectorized by LLVM (WASM simd128, x86
/// SSE/AVX, aarch64 NEON) when the target feature is enabled at compile
/// time — there is no separate scalar entry point in the public API, so
/// this bench reports a single timing rather than a SIMD-vs-scalar ratio.
pub fn bench_resonator_bank<F: FnMut() -> f64>(
    num_bins: usize,
    samples_per_iter: usize,
    iterations: usize,
    bandwidth_hz: f32,
    sample_rate: u32,
    mut now_ms: F,
) -> BenchResult {
    use resonators::{alpha_from_tau, ResonatorBank, ResonatorConfig};

    // Match the production adapter: linear freq layout, single bandwidth,
    // beta=1.0 (disables the library's output EWMA).
    let sr_f = sample_rate as f32;
    let nyq = sr_f * 0.5;
    let tau = 1.0 / (std::f32::consts::TAU * bandwidth_hz.max(0.1));
    let alpha = alpha_from_tau(tau, sr_f);
    let denom = (num_bins - 1).max(1) as f32;
    let configs: Vec<ResonatorConfig> = (0..num_bins)
        .map(|k| {
            let f = (k as f32 * nyq / denom).max(0.01);
            ResonatorConfig::new(f, alpha, 1.0)
        })
        .collect();

    let signal: Vec<f32> = (0..samples_per_iter)
        .map(|i| {
            let t = i as f32 / sr_f;
            (std::f32::consts::TAU * 1000.0 * t).sin() * 0.5
        })
        .collect();

    let mut bank = ResonatorBank::new(&configs, sr_f);
    let t0 = now_ms();
    for _ in 0..iterations {
        bank.process_samples(&signal);
    }
    let elapsed_ms = now_ms() - t0;
    // Keep the result alive so the optimizer can't eliminate the loop.
    let _sink = bank.power(num_bins / 2);

    BenchResult {
        num_bins,
        samples_per_iter,
        iterations,
        elapsed_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_bandwidth_follows_the_sample_rate() {
        assert!((auto_bandwidth_hz(384_000.0) - 153.6).abs() < 1e-3);
        assert!((auto_bandwidth_hz(44_100.0) - 17.64).abs() < 1e-3);
        assert_eq!(auto_bandwidth_hz(8_000.0), 5.0);
        assert_eq!(auto_bandwidth_hz(5_000_000.0), 1000.0);
    }

    /// A pure tone should produce a peak at the matching bin.
    #[test]
    fn peak_at_tone_frequency() {
        let sr = 48_000u32;
        let fft_size = 256;
        let hop = 64;
        let num_bins = fft_size / 2 + 1;

        // 6 kHz sine, 1 s long.
        let f = 6_000.0f32;
        let samples: Vec<f32> = (0..sr as usize)
            .map(|i| (std::f32::consts::TAU * f * i as f32 / sr as f32).sin())
            .collect();

        let cols = compute_resonator_columns(
            &samples,
            sr,
            fft_size,
            hop,
            0,
            100,
            200.0,
            ResonatorAlphaMode::ConstBandwidth,
            50.0,
            ResonatorLayout::Linear,
            None,
        );
        assert!(!cols.is_empty());

        // Look at a column well past warm-up.
        let mid = &cols[cols.len() - 1];
        let (peak_bin, _peak_val) = mid
            .magnitudes
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap();

        let nyq = (sr as f32) / 2.0;
        let expected = (f / (nyq / (num_bins - 1) as f32)).round() as usize;
        assert!(
            (peak_bin as isize - expected as isize).abs() <= 1,
            "peak at bin {peak_bin}, expected {expected}"
        );
    }

    fn test_signal(sr: u32, n: usize) -> Vec<f32> {
        // Mix of two tones so multiple bins are exercised.
        (0..n)
            .map(|i| {
                let t = i as f32 / sr as f32;
                0.6 * (std::f32::consts::TAU * 12_000.0 * t).sin()
                    + 0.4 * (std::f32::consts::TAU * 30_000.0 * t).sin()
            })
            .collect()
    }

    fn assert_cols_eq(a: &[SpectrogramColumn], b: &[SpectrogramColumn]) {
        assert_eq!(a.len(), b.len(), "column count");
        for (i, (ca, cb)) in a.iter().zip(b.iter()).enumerate() {
            assert_eq!(
                ca.magnitudes.len(),
                cb.magnitudes.len(),
                "bin count col {i}"
            );
            assert!(
                (ca.time_offset - cb.time_offset).abs() < 1e-9,
                "time_offset col {i}: {} vs {}",
                ca.time_offset,
                cb.time_offset
            );
            for (k, (x, y)) in ca.magnitudes.iter().zip(cb.magnitudes.iter()).enumerate() {
                assert!((x - y).abs() <= 1e-4, "mag col {i} bin {k}: {x} vs {y}");
            }
        }
    }

    /// Streaming a buffer from a fresh bank must match the one-shot path exactly.
    #[test]
    fn streaming_matches_oneshot() {
        let sr = 192_000u32;
        let (fft, hop, ncols) = (1024usize, 256usize, 60usize);
        for layout in [ResonatorLayout::Linear, ResonatorLayout::Log] {
            let samples = test_signal(sr, hop * ncols);
            let oneshot = compute_resonator_columns(
                &samples,
                sr,
                fft,
                hop,
                0,
                ncols,
                20.0,
                ResonatorAlphaMode::ConstBandwidth,
                50.0,
                layout,
                None,
            );
            let mut s = StreamingResonators::new(
                sr,
                fft,
                hop,
                20.0,
                ResonatorAlphaMode::ConstBandwidth,
                50.0,
                layout,
                None,
                1.0,
            );
            let streamed = s.push_hops(&samples[..ncols * hop], 0);
            assert_cols_eq(&oneshot, &streamed);
        }
    }

    /// Feeding in chunks (as the live loop does per tick) must match one feed —
    /// i.e. the bank state persists correctly across push_hops calls.
    #[test]
    fn streaming_incremental_matches_bulk() {
        let sr = 384_000u32;
        let (fft, hop, ncols) = (1024usize, 256usize, 80usize);
        let samples = test_signal(sr, hop * ncols);

        let mut bulk = StreamingResonators::new(
            sr,
            fft,
            hop,
            20.0,
            ResonatorAlphaMode::ConstBandwidth,
            50.0,
            ResonatorLayout::Linear,
            None,
            1.0,
        );
        let all = bulk.push_hops(&samples[..ncols * hop], 0);

        let mut inc = StreamingResonators::new(
            sr,
            fft,
            hop,
            20.0,
            ResonatorAlphaMode::ConstBandwidth,
            50.0,
            ResonatorLayout::Linear,
            None,
            1.0,
        );
        let mut chunked = Vec::new();
        // Uneven chunks to mimic variable per-tick column counts.
        for (start, len) in [(0usize, 17usize), (17, 31), (48, 32)] {
            chunked.extend(inc.push_hops(&samples[start * hop..(start + len) * hop], start));
        }
        assert_cols_eq(&all, &chunked);
    }

    /// ConstQ mode (the shipped per-bin-alpha path) must still localize a tone
    /// to the correct row — i.e. the per-bin bandwidth schedule doesn't disturb
    /// where energy lands, only how sharp/fast each bin is.
    #[test]
    fn const_q_localizes_tone() {
        let sr = 192_000u32;
        let (fft, hop, ncols) = (2048usize, 256usize, 200usize);
        let f = 30_000.0f32;
        let samples: Vec<f32> = (0..hop * ncols)
            .map(|i| (std::f32::consts::TAU * f * i as f32 / sr as f32).sin())
            .collect();
        let cols = compute_resonator_columns(
            &samples,
            sr,
            fft,
            hop,
            0,
            ncols,
            20.0,
            ResonatorAlphaMode::ConstQ,
            200.0,
            ResonatorLayout::Linear,
            None,
        );
        let last = cols.last().expect("columns");
        assert_eq!(last.magnitudes.len(), fft / 2 + 1);
        let expected = (f * fft as f32 / sr as f32).round() as isize; // bin = f·fft/sr
        let (peak, _) = last
            .magnitudes
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap();
        assert!(
            (peak as isize - expected).abs() <= 1,
            "ConstQ peak bin {peak} != expected {expected}"
        );
    }

    /// Clean (FFT-gated) hybrid must keep the ridge bin but cut off-ridge
    /// leakage — the ported app path reproduces the harness leakage-cleanup win.
    #[test]
    fn hybrid_clean_cuts_leakage_keeps_peak() {
        let sr = 192_000u32;
        let (fft, hop) = (2048usize, 256usize);
        let n = sr as usize / 5; // 0.2 s
        let f = 40_000.0f32;
        let s: Vec<f32> = (0..n)
            .map(|i| (std::f32::consts::TAU * f * i as f32 / sr as f32).sin())
            .collect();
        let total = n / hop;
        let plain = compute_resonator_columns(
            &s,
            sr,
            fft,
            hop,
            0,
            total,
            60.0,
            ResonatorAlphaMode::ConstBandwidth,
            50.0,
            ResonatorLayout::Linear,
            None,
        );
        let clean = compute_resonator_hybrid_columns(
            &s,
            sr,
            fft,
            hop,
            0,
            total,
            60.0,
            ResonatorAlphaMode::ConstBandwidth,
            50.0,
            ResonatorLayout::Linear,
            None,
            ResonatorHybridMode::Clean,
        );
        assert_eq!(plain.len(), clean.len());
        let peak = |c: &[f32]| {
            c.iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                .map(|(i, _)| i)
                .unwrap()
        };
        let leak = |c: &[f32], pk: usize| {
            let tot: f64 = c.iter().map(|&m| (m as f64).powi(2)).sum();
            let near: f64 = c
                .iter()
                .enumerate()
                .filter(|(i, _)| (*i as isize - pk as isize).abs() <= 3)
                .map(|(_, &m)| (m as f64).powi(2))
                .sum();
            if tot <= 0.0 {
                1.0
            } else {
                (tot - near) / tot
            }
        };
        let cp = &plain.last().unwrap().magnitudes;
        let cc = &clean.last().unwrap().magnitudes;
        let pk = peak(cp);
        assert_eq!(pk, peak(cc), "Clean moved the ridge");
        let (lp, lc) = (leak(cp, pk), leak(cc, pk));
        assert!(
            lc < lp * 0.8,
            "Clean did not cut leakage: plain={lp:.3} clean={lc:.3}"
        );
    }

    /// Adaptive blend must run and still localize a sustained tone (tonal ⇒
    /// sharp bank dominates) to the right row.
    #[test]
    fn hybrid_adaptive_runs_and_localizes() {
        let sr = 192_000u32;
        let (fft, hop) = (2048usize, 256usize);
        let n = sr as usize / 5;
        let f = 40_000.0f32;
        let s: Vec<f32> = (0..n)
            .map(|i| (std::f32::consts::TAU * f * i as f32 / sr as f32).sin())
            .collect();
        let total = n / hop;
        let out = compute_resonator_hybrid_columns(
            &s,
            sr,
            fft,
            hop,
            0,
            total,
            20.0,
            ResonatorAlphaMode::ConstBandwidth,
            50.0,
            ResonatorLayout::Linear,
            None,
            ResonatorHybridMode::Adaptive,
        );
        assert!(!out.is_empty());
        let last = &out.last().unwrap().magnitudes;
        assert_eq!(last.len(), fft / 2 + 1);
        let pk = last
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .map(|(i, _)| i)
            .unwrap();
        let expected = (f * fft as f32 / sr as f32).round() as isize;
        assert!(
            (pk as isize - expected).abs() <= 2,
            "Adaptive peak {pk} != expected {expected}"
        );
    }

    /// Reduced density must keep the full output row count (the live waterfall's
    /// fixed bin count) while still localizing a tone to the right row.
    #[test]
    fn density_keeps_output_rows_and_peak() {
        let sr = 192_000u32;
        let (fft, hop, ncols) = (1024usize, 256usize, 80usize);
        let output_bins = fft / 2 + 1; // 513
        let f = 40_000.0f32;
        let samples: Vec<f32> = (0..hop * ncols)
            .map(|i| (std::f32::consts::TAU * f * i as f32 / sr as f32).sin())
            .collect();
        let nyq = sr as f32 / 2.0;
        let expected = (f / (nyq / (output_bins - 1) as f32)).round() as isize;
        for density in [0.5f32, 0.25] {
            let mut s = StreamingResonators::new(
                sr,
                fft,
                hop,
                50.0,
                ResonatorAlphaMode::ConstBandwidth,
                50.0,
                ResonatorLayout::Linear,
                None,
                density,
            );
            let cols = s.push_hops(&samples, 0);
            let last = cols.last().expect("columns");
            assert_eq!(
                last.magnitudes.len(),
                output_bins,
                "density {density} must still emit {output_bins} rows"
            );
            let (peak_row, _) = last
                .magnitudes
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                .unwrap();
            // Fewer bank bins ⇒ coarser localization; allow a few output rows.
            let tol = (1.0 / density) as isize + 3;
            assert!(
                (peak_row as isize - expected).abs() <= tol,
                "density {density}: peak row {peak_row}, expected ~{expected} (tol {tol})"
            );
        }
    }

    /// A tone at 60 kHz from 0.1 s to 0.15 s, at 384 kHz.
    fn short_tone() -> Vec<f32> {
        (0..76_800)
            .map(|i| {
                let on = (38_400..57_600).contains(&i);
                let phase = std::f64::consts::TAU * 60_000.0 / 384_000.0 * f64::from(i);
                if on {
                    phase.sin() as f32
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn zoomed(hybrid: ResonatorHybridMode) -> Vec<SpectrogramColumn> {
        compute_resonator_hybrid_columns(
            &short_tone(),
            384_000,
            512,
            128,
            0,
            600,
            154.0,
            ResonatorAlphaMode::ConstBandwidth,
            200.0,
            ResonatorLayout::Linear,
            Some((50_000.0, 70_000.0)),
            hybrid,
        )
    }

    fn loudest(c: &SpectrogramColumn) -> usize {
        (0..c.magnitudes.len())
            .max_by(|&a, &b| c.magnitudes[a].total_cmp(&c.magnitudes[b]))
            .unwrap()
    }

    /// The hybrids looked up FFT rows as if the bank went from 0 Hz to
    /// Nyquist, so in a zoomed band they removed calls and drew false lines.
    #[test]
    fn hybrids_find_the_tone_in_a_zoomed_band() {
        let plain = &zoomed(ResonatorHybridMode::Off)[400];
        for hybrid in [ResonatorHybridMode::Clean, ResonatorHybridMode::Adaptive] {
            let col = &zoomed(hybrid)[400];
            assert_eq!(loudest(col), 128, "{hybrid:?}");
            let db = 20.0 * (col.magnitudes[128] / plain.magnitudes[128]).log10();
            assert!(db.abs() < 0.5, "{hybrid:?}: {db} dB");
        }
    }

    #[test]
    fn clean_has_no_skirts_and_no_tail() {
        let (plain, clean) = (
            zoomed(ResonatorHybridMode::Off),
            zoomed(ResonatorHybridMode::Clean),
        );
        let peak = plain[400].magnitudes[128];
        let db = |m: f32| 20.0 * (m / peak).max(1e-9).log10();
        // 2 kHz from the tone, in its middle.
        assert!(
            db(clean[400].magnitudes[154]) < -80.0,
            "{}",
            db(clean[400].magnitudes[154])
        );
        assert!(
            db(plain[400].magnitudes[154]) < -35.0,
            "{}",
            db(plain[400].magnitudes[154])
        );
        // The tone ends at column 450, and is shown late by the delay (4 columns).
        // 8 columns after that:
        assert!(
            db(clean[462].magnitudes[128]) < -60.0,
            "{}",
            db(clean[462].magnitudes[128])
        );
    }

    #[test]
    fn delay_is_where_a_tone_gets_half_its_level() {
        let cols = zoomed(ResonatorHybridMode::Off);
        let level = |j: usize| cols[j].magnitudes[128];
        let most = (0..cols.len()).map(level).fold(0.0, f32::max);
        let first = (0..cols.len()).find(|&j| level(j) > most / 2.0).unwrap();
        // Between the two columns, in samples.
        let part = (most / 2.0 - level(first - 1)) / (level(first) - level(first - 1));
        let late = (first as f64 + f64::from(part)) * 128.0 - 38_400.0;
        let want = delay_samples(384_000, 154.0);
        assert!((late - want).abs() < 40.0, "late by {late}, not {want}");
    }

    #[test]
    fn blur_is_what_the_picture_has_round_a_tone_and_a_sweep() {
        // 257 rows from 80 to 90 kHz, and columns of 32 samples.
        let (rows, hop, row_hz) = (257usize, 32usize, 10_000.0 / 256.0);
        for (sweep, reach) in [(0.0, 500.0), (1e6, 700.0)] {
            let s: Vec<f32> = (0..60_000)
                .map(|i| {
                    let t = (f64::from(i) - 30_000.0) / 384_000.0;
                    let turns = 85_000.0 * t - sweep / 2.0 * t * t;
                    (std::f64::consts::TAU * turns).sin() as f32
                })
                .collect();
            let cols = compute_resonator_hybrid_columns(
                &s,
                384_000,
                512,
                hop,
                750,
                400,
                154.0,
                ResonatorAlphaMode::ConstBandwidth,
                200.0,
                ResonatorLayout::Linear,
                Some((80_000.0, 90_000.0)),
                ResonatorHybridMode::Clean,
            );
            let db = |c: usize, r: usize| 20.0 * cols[c].magnitudes[r].max(1e-9).log10();
            let peak = |c: usize| loudest(&cols[c]);
            let blur = line_blur(384_000, 154.0, true, row_hz, hop);
            let middle = 200;
            let line = peak(middle);
            for away in [-1.0, -0.5, 0.5, 1.0] {
                let row = (line as f64 + away * reach / row_hz).round() as usize;
                assert!(row < rows);
                // The most that the line's peaks give this cell.
                let gives = |part: &BlurPart| {
                    part.cols
                        .iter()
                        .enumerate()
                        .filter_map(|(n, t)| {
                            let c = middle + BLUR_SAMPLES / hop - n;
                            let f = part.rows.get(peak(c).abs_diff(row))?;
                            Some(db(c, peak(c)) + t + f)
                        })
                        .fold(f32::NEG_INFINITY, f32::max)
                };
                let most = blur.parts.iter().map(gives).fold(f32::INFINITY, f32::min);
                let has = db(middle, row);
                assert!(
                    has < most + 5.0 && has > most - 12.0,
                    "sweep {sweep}, {away}: {has} dB, not {most}"
                );
            }
        }
    }

    #[test]
    fn a_tone_between_two_rows_keeps_its_level() {
        // 257 rows to 192 kHz are 750 Hz apart. 60,375 Hz is between two.
        let s: Vec<f32> = (0..38_400)
            .map(|i| (std::f64::consts::TAU * 60_375.0 / 384_000.0 * f64::from(i)).sin() as f32)
            .collect();
        let bw = bandwidth_without_gaps(154.0, 384_000, ResonatorLayout::Linear, None, 257);
        assert!((bw - 375.0).abs() < 0.01);
        for hybrid in [ResonatorHybridMode::Off, ResonatorHybridMode::Clean] {
            let cols = compute_resonator_hybrid_columns(
                &s,
                384_000,
                512,
                128,
                100,
                10,
                bw,
                ResonatorAlphaMode::ConstBandwidth,
                200.0,
                ResonatorLayout::Linear,
                None,
                hybrid,
            );
            let peak = cols[5].magnitudes[loudest(&cols[5])];
            let db = 20.0 * (peak / 128.0).log10();
            assert!((-3.5..0.5).contains(&db), "{hybrid:?}: {db} dB");
        }
    }
}
