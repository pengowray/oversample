//! One spectrogram picture made from several FFT sizes (the "Dual FFT" FFT
//! size; it began with two, and the two outer sizes still decide most cells).
//!
//! A 2048-sample window shows flat tones sharply but smears clicks and steep
//! sweeps along time; a short window does the opposite. The short window is
//! 512 samples at the default zoom and 256 when the view is zoomed in further
//! (see [`short_size_for_hop`]), so steep sweeps stay sharp there too. This
//! module computes both sizes for every column, centred on the same sample,
//! and combines them cell by cell:
//!
//! 1. Each size's black dots are raised: a short cell to half the mean of
//!    itself and its neighbours in time ([`fill_cols`] columns), a 2048 cell
//!    to half the mean of itself and the rows above and below. A cell that is
//!    already brighter is left alone. The short size gets two more raises:
//!    - Each of its bins is first raised to half the mean of itself and the
//!      bins above and below ([`fill_bin_nulls`]). A tone leaks into far bins
//!      of a Hann window with a null at every whole bin from it, and the
//!      padded transform has bins half way between, which are not null. Left
//!      alone, a sweep draws a checkerboard, and the nulls pull the click
//!      rule's mean down so that the rule shows the short size between them.
//!    - Each bin is raised to 3 dB under the mean level in dB of the 9 bins
//!      around it ([`dip_floor`]; the level is the bin's power, averaged
//!      over [`fill_cols`] columns when zoomed in). Noise in the short size has dips 10 to
//!      20 dB deep and about a window long, too long for the fill along
//!      time. They show as dark blobs wherever the 2048 size is smeared
//!      (around a steep sweep). The mean is over frequency only, so a gap
//!      between two pulses stays as deep as it was.
//!
//!    The 2048 size is transformed at twice its length, and each of its rows
//!    is first raised to half the mean of itself and the half rows above and
//!    below ([`Transforms::long`]). That fills the nulls of a tone's leakage
//!    in the 2048 size, which drew thin stripes beside a sweep.
//! 2. The lower of the two raised values is kept, so a tone takes the 2048's
//!    narrow peak and a click takes the short size's narrow column. The
//!    sizes between the two (512 and 1024 with the 256 window, 1024 with the
//!    512 window) join in: each is transformed like the short size, its
//!    bins raised to their [`dip_floor`], and the cell takes it where it is
//!    lower ([`Transforms::lower_to_middle_sizes`]). Around a steep sweep
//!    the 2048 window is smeared for 1024 samples each way and the picture
//!    there shows a shorter size's noise, which is brighter the shorter the
//!    window (3 dB for each halving). With the middle sizes the 256 size's
//!    noise shows only within 256 samples of the sweep, not 1024.
//! 3. The click rule: where the short size is much brighter than the same
//!    row over the columns around it (about 8 short windows, see
//!    [`click_span_cols`]), the short size is shown instead, blended in by a
//!    sigmoid of how much brighter. It has two forms:
//!    - With the 512 window (columns 128 samples apart or more), the excess
//!      is averaged over 31 rows and the short size is half shown 6 dB over.
//!    - With a shorter window (zoomed in), a 31-row mean holds too few
//!      independent values and fires on noise. Instead the short level `A`
//!      is the short power averaged over [`fill_cols`] columns, its excess
//!      over the row's mean is averaged over 3 columns and one bin of the
//!      short size, and `A` is half shown 14 dB over. Zoomed in, one short
//!      window spans many columns, so its dips are many columns wide and
//!      need the wider fill.
//!
//! When the hop is more than a quarter of the short window, the short size is
//! computed several times per column, at a sub-hop of at most a quarter
//! window, and the brightest of those frames is kept for each row. Without
//! that a click half way between two columns falls between two windows that
//! do not overlap and is lost.
//!
//! The short size is transformed at twice its own length (not zero-padded to
//! 2048) and its power spread to the 2048 rows by linear interpolation. At
//! twice its length a tone between two bins loses at most 0.35 dB; at its own
//! length it would lose up to 1.4 dB, which the "lower of the two" rule would
//! show on every tone. Logs and powers of two in the combining step use short
//! polynomial approximations ([`fast_log2`], [`fast_exp2`]), within 0.005 dB.
//!
//! The rules and constants come from the studies in
//! `batchi-extras/synth-scenes/fft_combine.py` (`sharp_min`, then `clicks2`
//! with 31 rows and a 6 dB threshold) and, for the zoomed-in rule,
//! `two_zoom.py` ("256 + 2048, cell rule over 14").
//!
//! The output has 1025 rows, scaled like a plain 2048-point FFT column (a sine
//! of amplitude `a` peaks near `a * 2048 / 4`), so the renderer treats it the
//! same as `compute_stft_columns(.., 2048, ..)`.

use std::ops::Range;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::RealToComplex;

use crate::dsp::fft::{
    centre_lead, delayed_copy, display_column_count, display_frames_len, hann_window,
    plan_fft_forward,
};
use crate::types::SpectrogramColumn;

/// Long window length in samples, and the FFT length of the long size.
pub const LONG: usize = 2048;
/// Rows in each output column.
pub const ROWS: usize = LONG / 2 + 1;

/// Short windows below this length use the zoomed-in rules (see the module
/// notes). The choice follows the short size, not the hop, because callers
/// that resample the audio pass the short size for the hop before
/// resampling, and the picture should keep its character.
pub(super) const WIDE_SHORT: usize = 512;
/// Rows in the click rule's frequency mean (centred on the cell), 512 window.
const CLICK_SPAN_ROWS: usize = 31;
/// Short windows covered by the click rule's time mean.
const CLICK_SPAN_WINDOWS: usize = 8;
/// Fewest and most columns in the click rule's time mean.
const CLICK_SPAN_MIN: usize = 9;
const CLICK_SPAN_MAX: usize = 1023;
/// dB above the row's surroundings at which the short size is half shown,
/// 512 window.
const CLICK_OVER_DB: f32 = 6.0;
/// The same for shorter windows, after the 3-column mean of the excess.
const CELL_OVER_DB: f32 = 14.0;
/// Columns in the shorter windows' mean of the excess.
const CELL_COLS: usize = 3;
/// Fewest columns in the short size's dip filling.
const FILL_MIN: usize = 3;
/// Beyond this distance from `CLICK_OVER_DB` the sigmoid is within 1e-3 of 0
/// or 1 (`ln(999)`), and the blend takes one side as it is. That moves a cell
/// by at most 0.1 dB where the two sizes are 100 dB apart.
const SIGMOID_CUT: f32 = 6.906_755;
/// A dot is raised to this fraction of its neighbourhood mean.
const DIP_FILL: f32 = 0.5;
/// Bins of the short size in the mean that its dips are raised towards
/// (centred on the bin): 4.5 times the window's own bin width, a little more
/// than a tone's main lobe.
const FLOOR_BINS: usize = 9;
/// The short size's dips are raised to this many dB under that mean.
const FLOOR_UNDER_DB: f32 = 3.0;
/// Added to power before the logs of that mean: 300 dB under full scale.
const FLOOR_EPS: f32 = 1e-30;
/// Added to power before taking logs.
const EPS: f32 = 1e-9;
/// The short size's FFT is this many times its window, zero-padded.
const SHORT_PAD: usize = 2;
/// The 2048 size's FFT is this many times its window, zero-padded.
const LONG_PAD: usize = 2;
/// A cell counts as inside the 2048 size's smear from this many dB of the
/// raised 2048 power over the cell's own. In plain noise 1.5% of cells are
/// over it, by chance.
const SMEAR_FROM_DB: f32 = 6.0;
/// The smear amount is full (255) at this many dB over.
const SMEAR_FULL_DB: f32 = 18.0;

/// The short window for an output hop: 512 at hop 128 and above, 256 below.
/// Callers that resample the audio for display pass the level's hop before
/// resampling, so the picture keeps its character.
pub fn short_size_for_hop(hop: usize) -> usize {
    if hop >= 128 {
        512
    } else {
        256
    }
}

/// The short window [`compute_two_size_columns`] uses for a requested one: a
/// power of two from 8 to 1024.
fn usable_short(short: usize) -> usize {
    short.clamp(8, LONG / SHORT_PAD).next_power_of_two()
}

/// `n`, or `n - 1` when `n` is even, and at least 1.
fn odd(n: usize) -> usize {
    if n % 2 == 0 {
        n.saturating_sub(1).max(1)
    } else {
        n
    }
}

/// Columns in the short size's dip filling: 3 with the 512 window; with a
/// shorter one, about a quarter of a short window, odd and at least 3 (3 at
/// hop 32, 7 at hop 8 and 31 at hop 2 with a 256 window).
pub fn fill_cols(short: usize, hop: usize) -> usize {
    let short = usable_short(short);
    if short >= WIDE_SHORT {
        FILL_MIN
    } else {
        odd((short / (4 * hop.max(1))).max(FILL_MIN))
    }
}

/// Sub-hop of the short size: at most a quarter of the short window, and a
/// whole fraction of `hop`.
pub fn short_sub_hop(hop: usize, short: usize) -> usize {
    let hop = hop.max(1);
    let quarter = (short / 4).max(1);
    hop / hop.div_ceil(quarter)
}

/// Columns in the click rule's time mean: about 8 short windows, odd, from 9
/// to 1023. 31 at hop 128 with a 512 window.
pub fn click_span_cols(short: usize, hop: usize) -> usize {
    odd((CLICK_SPAN_WINDOWS * short / hop.max(1)).max(1)).clamp(CLICK_SPAN_MIN, CLICK_SPAN_MAX)
}

/// Columns a caller should compute on each side of the columns it shows, so
/// the click rule's means see the same neighbours in every tile, plus one
/// spare. With the 512 window that is half the time span. With a shorter one
/// the 3-column mean of the excess reaches one column further, and each
/// short level in the span is itself a mean over [`fill_cols`] columns.
pub fn margin_cols(short: usize, hop: usize) -> usize {
    let half_span = click_span_cols(short, hop) / 2;
    if usable_short(short) >= WIDE_SHORT {
        half_span + 1
    } else {
        CELL_COLS / 2 + half_span + fill_cols(short, hop) / 2 + 1
    }
}

/// Number of whole 2048-sample frames a slice of `len` samples holds at `hop`.
pub fn total_columns(len: usize, hop: usize) -> usize {
    if len < LONG || hop == 0 {
        0
    } else {
        (len - LONG) / hop + 1
    }
}

/// Columns of a recording that is still growing (live input) that more
/// samples will not change: all whole frames except the last
/// [`margin_cols`]` - 1`, whose click rule still lacks columns after them.
/// A caller that computes columns `done .. settled_columns(len, ..)` of the
/// samples so far, each time more arrive, gets the same columns as one call
/// over the finished recording. Samples dropped from the start must be a
/// whole number of hops and leave at least [`margin_cols`] columns before
/// `done`.
pub fn settled_columns(len: usize, hop: usize, short: usize) -> usize {
    total_columns(len, hop).saturating_sub(margin_cols(short, hop) - 1)
}

/// The samples to read for columns `first .. first + count` at `hop`, so
/// that [`compute_two_size_columns`] gives the same columns as over the whole
/// recording: [`margin_cols`] columns before and after, where the recording
/// has them. Returns the first sample, the number of samples (a read may
/// stop short at the end of the recording), and the column in that slice
/// where `first` falls, which is the `col_start` to pass.
pub fn read_range(first: usize, count: usize, hop: usize, short: usize) -> (usize, usize, usize) {
    let hop = hop.max(1);
    let margin = margin_cols(short, hop);
    let pre = first.min(margin);
    let start = (first - pre) * hop;
    let len = (pre + count + margin) * hop + LONG;
    (start, len, pre)
}

/// Display columns `col_start .. col_start + col_count` of `samples` (a whole
/// recording, or a live buffer whose earliest samples are not needed), the
/// 2048 window centred on the middle of each column and the short windows on
/// the same sample. These are [`compute_two_size_columns`] of the recording
/// delayed by `centre_lead(LONG, hop)` samples and cut to
/// `fft::display_frames_len(samples.len(), LONG, hop)` (see
/// `fft::delayed_copy`), so there are `fft::display_column_count(samples.len(),
/// hop)` of them, the last reaching the end of `samples`. The click rule's
/// means near the end hold only the columns that exist. Only the samples the
/// columns read are copied. `time_offset` is the start of the column,
/// `c * hop / sample_rate`.
///
/// For a buffer that is still growing (live input), the columns below
/// [`settled_columns`] do not change when more samples arrive.
pub fn compute_centred_two_size_columns(
    samples: &[f32],
    sample_rate: u32,
    hop: usize,
    short: usize,
    col_start: usize,
    col_count: usize,
) -> Vec<SpectrogramColumn> {
    let hop = hop.max(1);
    let end = col_start
        .saturating_add(col_count)
        .min(display_column_count(samples.len(), hop));
    if col_start >= end {
        return vec![];
    }
    let (start, len, pre) = read_range(col_start, end - col_start, hop, short);
    let slice = delayed_copy(
        samples,
        centre_lead(LONG, hop),
        start,
        len,
        display_frames_len(samples.len(), LONG, hop),
    );
    let mut cols = compute_two_size_columns(&slice, sample_rate, hop, short, pre, end - col_start);
    for (i, c) in cols.iter_mut().enumerate() {
        c.time_offset = ((col_start + i) * hop) as f64 / sample_rate as f64;
    }
    cols
}

const FAST_LOG2_C0: f32 = 0.001_334_539_2;
const FAST_LOG2_C1: f32 = 1.413_485_4;
const FAST_LOG2_C2: f32 = -0.567_752_15;
const FAST_LOG2_C3: f32 = 0.153_913_53;
/// `10 * log10(2)`.
const DB_PER_OCTAVE: f32 = 3.010_299_9;

/// `log2(x)` for a positive, normal `x`, within 0.0014 (0.005 dB of power):
/// the float's exponent plus a cubic in its mantissa.
#[inline]
fn fast_log2(x: f32) -> f32 {
    let bits = x.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let m = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000) - 1.0;
    exp as f32 + FAST_LOG2_C0 + m * (FAST_LOG2_C1 + m * (FAST_LOG2_C2 + m * FAST_LOG2_C3))
}

/// `10 * log10(x)` from [`fast_log2`], within 0.005 dB.
#[inline]
pub(super) fn fast_db(x: f32) -> f32 {
    fast_log2(x) * DB_PER_OCTAVE
}

const FAST_EXP2_C0: f32 = 0.999_948_2;
const FAST_EXP2_C1: f32 = 0.693_127_26;
const FAST_EXP2_C2: f32 = 0.242_294_63;
const FAST_EXP2_C3: f32 = 0.055_875_535;
/// Adding this to a float of magnitude below 2^22 rounds it to a whole
/// number, which is then the low bits of the sum.
const ROUND_MAGIC: f32 = 12_582_912.0;

/// `2^x` within 0.001 dB, for `x` from -126 to 126 (clamped there): the
/// nearest whole number goes into the exponent, a cubic gives the rest.
#[inline]
pub(super) fn fast_exp2(x: f32) -> f32 {
    let x = x.clamp(-126.0, 126.0);
    let t = x + ROUND_MAGIC;
    let i = t.to_bits() as i32 - ROUND_MAGIC.to_bits() as i32;
    let f = x - (t - ROUND_MAGIC);
    let p = FAST_EXP2_C0 + f * (FAST_EXP2_C1 + f * (FAST_EXP2_C2 + f * FAST_EXP2_C3));
    f32::from_bits(((i + 127) as u32) << 23) * p
}

/// The click rule's weight for the short size, `1 / (1 + e^-x)`, within 2e-4
/// of the exact value.
#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + fast_exp2(-x * std::f32::consts::LOG2_E))
}

/// One window shorter than 2048 with its FFT, which is `SHORT_PAD` times the
/// window, zero-padded.
struct SizeFft {
    size: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    win: Vec<f32>,
    input: Vec<f32>,
    spec: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    norm: f32,
    /// Starts of the sub-frames within the 2048 frame.
    sub_starts: Vec<usize>,
}

impl SizeFft {
    fn new(hop: usize, size: usize) -> Self {
        let fft = plan_fft_forward(size * SHORT_PAD);
        let sub = short_sub_hop(hop, size);
        let n_sub = hop / sub;
        // Offsets of the sub-frames' starts from the column's start, centred
        // on the 2048 window's centre and kept inside it.
        let centre_start = (LONG - size) as isize / 2;
        let spread = ((n_sub - 1) * sub) as isize;
        let sub_starts = (0..n_sub)
            .map(|j| {
                (centre_start - spread / 2 + (j * sub) as isize).clamp(0, (LONG - size) as isize)
                    as usize
            })
            .collect();
        Self {
            size,
            win: hann_window(size),
            input: fft.make_input_vec(),
            spec: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            norm: 1.0 / (size as f32 / 4.0).powi(2),
            fft,
            sub_starts,
        }
    }

    /// Bins of this size's FFT.
    fn n_bins(&self) -> usize {
        self.size * SHORT_PAD / 2 + 1
    }

    /// Output rows per bin.
    fn rows_per_bin(&self) -> usize {
        LONG / (self.size * SHORT_PAD)
    }

    /// The fractions `j / rows_per_bin` that [`spread_bins`] takes.
    fn interp(&self) -> Vec<f32> {
        let per = self.rows_per_bin();
        (0..per).map(|j| j as f32 / per as f32).collect()
    }

    /// This size's power of `frame` (2048 samples) on its own bins,
    /// amplitude-normalised: `(|X| / (size/4))^2`, the brightest sub-frame
    /// kept for each bin, then the nulls filled ([`fill_bin_nulls`]).
    fn power(&mut self, frame: &[f32], bins: &mut [f32]) {
        let size = self.size;
        let norm = self.norm;
        for (j, &off) in self.sub_starts.iter().enumerate() {
            for ((inp, &s), &w) in self
                .input
                .iter_mut()
                .zip(&frame[off..off + size])
                .zip(&self.win)
            {
                *inp = s * w;
            }
            self.input[size..].fill(0.0);
            self.fft
                .process_with_scratch(&mut self.input, &mut self.spec, &mut self.scratch)
                .expect("FFT failed");
            if j == 0 {
                for (p, c) in bins.iter_mut().zip(&self.spec) {
                    *p = c.norm_sqr() * norm;
                }
            } else {
                for (p, c) in bins.iter_mut().zip(&self.spec) {
                    *p = p.max(c.norm_sqr() * norm);
                }
            }
        }
        fill_bin_nulls(bins);
    }
}

/// A size between the short one and 2048, with its buffers.
struct MiddleSize {
    fft: SizeFft,
    interp: Vec<f32>,
    bins: Vec<f32>,
    floor: Vec<f32>,
    prefix: Vec<f32>,
}

/// The FFTs of one column, with their buffers.
struct Transforms {
    fft_long: Arc<dyn RealToComplex<f32>>,
    win_long: Vec<f32>,
    in_long: Vec<f32>,
    spec_long: Vec<Complex<f32>>,
    scratch_long: Vec<Complex<f32>>,
    /// The 2048 size's power on its half rows.
    half_rows: Vec<f32>,
    norm_b: f32,
    short: SizeFft,
    /// The sizes between the short one and 2048, each twice the one before.
    middle: Vec<MiddleSize>,
}

impl Transforms {
    fn new(hop: usize, short: usize) -> Self {
        let fft_long = plan_fft_forward(LONG * LONG_PAD);
        let mut middle = Vec::new();
        let mut size = short * 2;
        while size < LONG {
            let fft = SizeFft::new(hop, size);
            let n = fft.n_bins();
            middle.push(MiddleSize {
                interp: fft.interp(),
                bins: vec![0.0; n],
                floor: vec![0.0; n],
                prefix: vec![0.0; n + 1],
                fft,
            });
            size *= 2;
        }
        Self {
            win_long: hann_window(LONG),
            in_long: fft_long.make_input_vec(),
            spec_long: fft_long.make_output_vec(),
            scratch_long: fft_long.make_scratch_vec(),
            half_rows: vec![0.0; LONG * LONG_PAD / 2 + 1],
            norm_b: 1.0 / (LONG as f32 / 4.0).powi(2),
            fft_long,
            short: SizeFft::new(hop, short),
            middle,
        }
    }

    /// Bins of the short size's FFT.
    fn n_bins(&self) -> usize {
        self.short.n_bins()
    }

    /// Output rows per short bin.
    fn rows_per_bin(&self) -> usize {
        self.short.rows_per_bin()
    }

    /// The fractions `j / rows_per_bin` that [`spread_bins`] takes.
    fn interp(&self) -> Vec<f32> {
        self.short.interp()
    }

    /// 2048 power of `frame` (2048 samples) on the 1025 rows,
    /// amplitude-normalised: `(|X| / (2048/4))^2`, each row raised to
    /// `DIP_FILL` of the mean of itself and the half rows above and below
    /// (the transform is `LONG_PAD` times the window, so it has them).
    fn long(&mut self, frame: &[f32], pb: &mut [f32]) {
        // realfft uses the input as scratch, so it is refilled every time.
        for ((inp, &s), &w) in self.in_long.iter_mut().zip(frame).zip(&self.win_long) {
            *inp = s * w;
        }
        self.in_long[LONG..].fill(0.0);
        self.fft_long
            .process_with_scratch(
                &mut self.in_long,
                &mut self.spec_long,
                &mut self.scratch_long,
            )
            .expect("FFT failed");
        for (p, c) in self.half_rows.iter_mut().zip(&self.spec_long) {
            *p = c.norm_sqr() * self.norm_b;
        }
        let half = &self.half_rows;
        let third = DIP_FILL / 3.0;
        for (r, p) in pb[1..ROWS - 1].iter_mut().enumerate() {
            let at = 2 * (r + 1);
            let own = half[at];
            *p = own.max(third * (half[at - 1] + own + half[at + 1]));
        }
        let top = half.len() - 1;
        pb[0] = half[0].max(DIP_FILL / 2.0 * (half[0] + half[1]));
        pb[ROWS - 1] = half[top].max(DIP_FILL / 2.0 * (half[top] + half[top - 1]));
    }

    /// Short-size power of `frame` (2048 samples) on the short size's own
    /// bins (see [`SizeFft::power`]).
    fn short(&mut self, frame: &[f32], bins: &mut [f32]) {
        self.short.power(frame, bins);
    }

    /// Lower `fa` (the short size's raised power on the 1025 rows) to each
    /// middle size's power of `frame` where that is lower. A middle size's
    /// bins are raised to their [`dip_floor`] first, and spread over the rows
    /// like the short size's.
    fn lower_to_middle_sizes(&mut self, frame: &[f32], fa: &mut [f32]) {
        for m in &mut self.middle {
            m.fft.power(frame, &mut m.bins);
            dip_floor(&m.bins, &mut m.prefix, &mut m.floor);
            for (b, &f) in m.bins.iter_mut().zip(&m.floor) {
                *b = b.max(f);
            }
            let per = m.interp.len();
            for (pair, out) in m.bins.windows(2).zip(fa.chunks_exact_mut(per)) {
                let (v0, d) = (pair[0], pair[1] - pair[0]);
                for (o, &t) in out.iter_mut().zip(&m.interp) {
                    *o = o.min(v0 + d * t);
                }
            }
            fa[ROWS - 1] = fa[ROWS - 1].min(m.bins[m.bins.len() - 1]);
        }
    }
}

/// Raise each of the short size's bins to `DIP_FILL` of the mean of itself
/// and the bins above and below (fewer at the ends). The bins are half a
/// window's bin apart, so where one is at a null of a tone's leakage its
/// neighbours are not.
fn fill_bin_nulls(bins: &mut [f32]) {
    let n = bins.len();
    // The bin below, as it was before it was raised.
    let mut below = 0.0f32;
    for j in 0..n {
        let p = bins[j];
        let above = if j + 1 < n { bins[j + 1] } else { 0.0 };
        let count = 1 + (j > 0) as usize + (j + 1 < n) as usize;
        bins[j] = p.max(DIP_FILL * (below + p + above) / count as f32);
        below = p;
    }
}

/// The power that the short size's dips are raised to, for each bin:
/// `FLOOR_UNDER_DB` under the mean in dB of `level` (the short size's power
/// on its bins) over the `FLOOR_BINS` bins centred on it, fewer at the ends.
/// The logs add `FLOOR_EPS`, not `EPS`, so a quiet recording gets the same
/// floor under its level as a loud one. `prefix` is a buffer one longer than
/// the bins.
fn dip_floor(level: &[f32], prefix: &mut [f32], floor: &mut [f32]) {
    let n = level.len();
    let half = FLOOR_BINS / 2;
    prefix[0] = 0.0;
    for (j, &v) in level.iter().enumerate() {
        prefix[j + 1] = prefix[j] + fast_log2(v + FLOOR_EPS);
    }
    let under = FLOOR_UNDER_DB / DB_PER_OCTAVE;
    for (j, f) in floor.iter_mut().enumerate() {
        let lo = j.saturating_sub(half);
        let hi = (j + half + 1).min(n);
        let mean = (prefix[hi] - prefix[lo]) / (hi - lo) as f32;
        *f = fast_exp2(mean - under);
    }
}

struct Frame {
    /// Short-size power on the 1025 rows, amplitude-normalised:
    /// `(|X| / (short/4))^2`.
    pa: Vec<f32>,
    /// 2048 power, amplitude-normalised: `(|X| / (2048/4))^2`.
    pb: Vec<f32>,
    /// `10 log10(power + EPS)` of the short size on its own bins. The click
    /// rule's sums use these and spread the result over the rows.
    a_db: Vec<f32>,
    /// The power the short size's dips are raised to ([`dip_floor`]), on the
    /// 1025 rows.
    floor: Vec<f32>,
}

/// Spread values on the short size's bins over the 1025 rows by linear
/// interpolation. `interp` holds the fractions `j / rows_per_bin`.
fn spread_bins(bins: &[f32], interp: &[f32], rows: &mut [f32]) {
    let per = interp.len();
    for (pair, out) in bins.windows(2).zip(rows.chunks_exact_mut(per)) {
        let (v0, d) = (pair[0], pair[1] - pair[0]);
        for (o, &t) in out.iter_mut().zip(interp) {
            *o = v0 + d * t;
        }
    }
    rows[ROWS - 1] = bins[bins.len() - 1];
}

/// `DIP_FILL` over the number of rows in each row's 3-row mean (fewer at
/// the ends), for raising the 2048 size's dots.
fn long_fill_weights() -> Vec<f32> {
    (0..ROWS)
        .map(|r| {
            let n = 1 + (r > 0) as usize + (r + 1 < ROWS) as usize;
            DIP_FILL / n as f32
        })
        .collect()
}

/// Steps 1 (for the 2048 size), 2 and 3 for one column, with buffers kept
/// from column to column.
struct Combine {
    bases: Vec<f32>,
    /// Rows to blend, listed in order; one spare for the unconditional write.
    band: Vec<u16>,
    /// The raised 2048 power of the last column.
    long_raised: Vec<f32>,
    /// The smear amounts of the last column, when they are wanted.
    smear: Option<Vec<u8>>,
}

impl Combine {
    fn new() -> Self {
        Self {
            bases: vec![0.0; ROWS],
            band: vec![0; ROWS + 1],
            long_raised: vec![0.0; ROWS],
            smear: None,
        }
    }

    /// The smear amount of each cell of a column, from its power `shown`
    /// and the raised 2048 power: 0 up to [`SMEAR_FROM_DB`] of the 2048 size
    /// over the cell, 255 from [`SMEAR_FULL_DB`]. The 2048 size is over the
    /// cell where its window reaches a sound that a shorter window does not,
    /// so the cell was taken from the shorter window.
    fn smear_amounts(long_raised: &[f32], shown: &[f32], out: &mut [u8]) {
        let scale = 255.0 * DB_PER_OCTAVE / (SMEAR_FULL_DB - SMEAR_FROM_DB);
        let from = SMEAR_FROM_DB / DB_PER_OCTAVE;
        for ((o, &l), &p) in out.iter_mut().zip(long_raised).zip(shown) {
            let over = fast_log2((l + FLOOR_EPS) / (p.max(0.0) + FLOOR_EPS)) - from;
            *o = (over * scale).clamp(0.0, 255.0) as u8;
        }
    }

    /// One output column of magnitudes from the short size's raised power
    /// `fa`, the 2048 power `pb`, the short level the click rule shows,
    /// `shown`, and the click rule's excess less its threshold, `xs` (the
    /// short size is half shown at 0), all on the 1025 rows. `fb_fill` is
    /// [`long_fill_weights`].
    fn column(
        &mut self,
        fa: &[f32],
        pb: &[f32],
        shown: &[f32],
        xs: &[f32],
        fb_fill: &[f32],
    ) -> Vec<f32> {
        // Power of each output cell, built in `magnitudes` and turned into
        // magnitudes at the end.
        let mut magnitudes = vec![0.0f32; ROWS];
        let mags = &mut magnitudes[..ROWS];
        let bases = &mut self.bases[..ROWS];
        let band = &mut self.band[..ROWS + 1];
        let long_raised = &mut self.long_raised[..ROWS];
        let (fa, pb, shown, xs, fb_fill) = (
            &fa[..ROWS],
            &pb[..ROWS],
            &shown[..ROWS],
            &xs[..ROWS],
            &fb_fill[..ROWS],
        );
        let mut n_band = 0;
        for r in 0..ROWS {
            // Steps 1 and 2: raise the 2048 size's dots, keep the lower.
            let b = pb[r];
            let mut sb = b;
            if r > 0 {
                sb += pb[r - 1];
            }
            if r + 1 < ROWS {
                sb += pb[r + 1];
            }
            let raised = b.max(fb_fill[r] * sb);
            long_raised[r] = raised;
            let base = fa[r].min(raised);
            bases[r] = base;
            // Far from the threshold (`SIGMOID_CUT`) one side is taken as it is;
            // where both sides are equal the blend changes nothing. Other
            // cells are listed and blended in the next loop, so this one has
            // no branch on them to mispredict.
            let a = shown[r];
            let x = xs[r];
            mags[r] = if x < 0.0 { base } else { a };
            band[n_band] = r as u16;
            n_band += (x.abs() <= SIGMOID_CUT && base != a) as usize;
        }
        // Blending in dB is a weighted geometric mean of the powers:
        // B * (A / B)^w.
        for &r in &band[..n_band] {
            let r = r as usize;
            let w = sigmoid(xs[r]);
            let b = bases[r] + EPS;
            let ratio = fast_log2((shown[r] + EPS) / b);
            mags[r] = b * fast_exp2(w * ratio) - EPS;
        }
        if let Some(smear) = &mut self.smear {
            Self::smear_amounts(long_raised, &magnitudes, smear);
        }
        let out_scale = LONG as f32 / 4.0;
        for m in magnitudes.iter_mut() {
            *m = m.max(0.0).sqrt() * out_scale;
        }
        magnitudes
    }
}

/// Compute two-size columns `[col_start, col_start + col_count)` of `samples`.
///
/// Column `k` uses `samples[k * hop .. k * hop + 2048]` for the 2048 window,
/// the same frame positions as `compute_stft_columns(samples, sample_rate,
/// 2048, hop, ..)`. The `short` window (a power of two up to 1024, normally
/// [`short_size_for_hop`]) is centred on the same sample; when `hop` is more
/// than a quarter of `short`, several short frames [`short_sub_hop`] apart and
/// centred on that sample are taken, all inside the 2048 window, and the
/// brightest is kept for each row. A `short` below 512 uses the zoomed-in
/// rules (see the module notes).
///
/// Up to [`margin_cols`]` - 1` columns before and after the range are computed
/// as well, where the slice has them, and dropped. A caller that splits a
/// picture into tiles must give each tile's slice [`margin_cols`] columns of
/// samples on both sides (where the recording has them) and pass the first
/// shown column as `col_start`, or the tiles will not join.
pub fn compute_two_size_columns(
    samples: &[f32],
    sample_rate: u32,
    hop: usize,
    short: usize,
    col_start: usize,
    col_count: usize,
) -> Vec<SpectrogramColumn> {
    TwoSizeColumns::new(samples, sample_rate, hop, short, col_start, col_count).collect()
}

/// The columns of [`compute_two_size_columns`], computed a little at a time
/// by [`TwoSizeColumns::advance`], so a caller can stop between steps (to let
/// the browser draw) and go on later. The [`Iterator`] gives the same
/// columns.
pub struct TwoSizeColumns<'a> {
    state: TwoSizeState<'a>,
}

enum TwoSizeState<'a> {
    Empty,
    Wide(Box<Wide<'a>>),
    Zoomed(Box<Zoomed<'a>>),
}

/// What one [`TwoSizeColumns::advance`] did.
pub enum Advance {
    /// The next column.
    Column(SpectrogramColumn),
    /// Work towards the next column, which is not done yet.
    Working,
    /// There are no more columns.
    Done,
}

impl<'a> TwoSizeColumns<'a> {
    /// Columns `col_start .. col_start + col_count` of `samples` (see
    /// [`compute_two_size_columns`]).
    pub fn new(
        samples: &'a [f32],
        sample_rate: u32,
        hop: usize,
        short: usize,
        col_start: usize,
        col_count: usize,
    ) -> Self {
        let hop = hop.max(1);
        let short = usable_short(short);
        let total = total_columns(samples.len(), hop);
        let end = col_start.saturating_add(col_count).min(total);
        let state = if col_start >= end {
            TwoSizeState::Empty
        } else if short < WIDE_SHORT {
            TwoSizeState::Zoomed(Box::new(Zoomed::new(
                samples,
                sample_rate,
                hop,
                short,
                col_start,
                end,
            )))
        } else {
            TwoSizeState::Wide(Box::new(Wide::new(
                samples,
                sample_rate,
                hop,
                short,
                col_start,
                end,
            )))
        };
        TwoSizeColumns { state }
    }

    /// Also work out each cell's smear amount (see [`TwoSizeColumns::smear`]).
    pub fn with_smear(mut self) -> Self {
        match &mut self.state {
            TwoSizeState::Empty => {}
            TwoSizeState::Wide(w) => w.combine.smear = Some(vec![0; ROWS]),
            TwoSizeState::Zoomed(z) => z.combine.smear = Some(vec![0; ROWS]),
        }
        self
    }

    /// The smear amounts of the column that [`TwoSizeColumns::advance`] gave
    /// last, one for each of the 1025 rows: 0 where the 2048 size is no
    /// brighter than the cell, up to 255 where it is 18 dB brighter or more.
    /// There the 2048 window reaches a sound that a shorter window does not
    /// (the time around a click or a steep sweep), and the cell shows the
    /// shorter window. Empty before the first column and without
    /// [`TwoSizeColumns::with_smear`].
    pub fn smear(&self) -> &[u8] {
        let combine = match &self.state {
            TwoSizeState::Empty => return &[],
            TwoSizeState::Wide(w) => &w.combine,
            TwoSizeState::Zoomed(z) => &z.combine,
        };
        combine.smear.as_deref().unwrap_or(&[])
    }

    /// Columns still to come.
    pub fn remaining(&self) -> usize {
        match &self.state {
            TwoSizeState::Empty => 0,
            TwoSizeState::Wide(w) => w.end - w.c,
            TwoSizeState::Zoomed(z) => z.end - z.c,
        }
    }

    /// One step of the work, at most about one column's FFTs, except that
    /// the first column of a range with the 512 window also computes the
    /// columns its click rule looks ahead to.
    pub fn advance(&mut self) -> Advance {
        match &mut self.state {
            TwoSizeState::Empty => Advance::Done,
            TwoSizeState::Wide(w) => match w.next_column() {
                Some(c) => Advance::Column(c),
                None => Advance::Done,
            },
            TwoSizeState::Zoomed(z) => z.advance(&mut |_| {}),
        }
    }
}

impl Iterator for TwoSizeColumns<'_> {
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

/// The columns with the 512 window (see [`compute_two_size_columns`]).
struct Wide<'a> {
    samples: &'a [f32],
    sample_rate: u32,
    hop: usize,
    /// The next column to give, and the end of the range.
    c: usize,
    end: usize,
    half_t: usize,
    k0: usize,
    k1: usize,
    ring_len: usize,
    tr: Transforms,
    n_bins: usize,
    /// Power of the short size on its own bins, brightest sub-frame kept.
    short_bins: Vec<f32>,
    rows_per_bin: usize,
    interp: Vec<f32>,
    ring: Vec<Frame>,
    /// Running sum of a_db over the columns [lo, next).
    sum_a: Vec<f64>,
    lo: usize,
    next: usize,
    fb_fill: Vec<f32>,
    ex_scale: Vec<f32>,
    no_column: Vec<f32>,
    d_bins: Vec<f32>,
    d_prefix: Vec<f32>,
    x_rows: Vec<f32>,
    fa_rows: Vec<f32>,
    floor_bins: Vec<f32>,
    floor_prefix: Vec<f32>,
    combine: Combine,
}

impl<'a> Wide<'a> {
    fn new(
        samples: &'a [f32],
        sample_rate: u32,
        hop: usize,
        short: usize,
        col_start: usize,
        end: usize,
    ) -> Self {
        let total = total_columns(samples.len(), hop);
        let span = click_span_cols(short, hop);
        let half_t = span / 2;
        let half_f = CLICK_SPAN_ROWS / 2;
        // Columns kept in memory at once: the time mean plus one on each side.
        let ring_len = span + 3;
        // Columns computed: the requested ones plus the time mean's reach.
        let k0 = col_start.saturating_sub(half_t);
        let k1 = (end + half_t).min(total);

        let tr = Transforms::new(hop, short);
        let n_bins = tr.n_bins();
        let rows_per_bin = tr.rows_per_bin();
        let interp = tr.interp();
        let ring = (0..ring_len)
            .map(|_| Frame {
                pa: vec![0.0; ROWS],
                pb: vec![0.0; ROWS],
                a_db: vec![0.0; n_bins],
                floor: vec![0.0; ROWS],
            })
            .collect();
        // The 3-row and 31-row means hold fewer rows at the ends.
        let ex_scale = (0..ROWS)
            .map(|r| 1.0 / ((r + half_f + 1).min(ROWS) - r.saturating_sub(half_f)) as f32)
            .collect();
        Wide {
            samples,
            sample_rate,
            hop,
            c: col_start,
            end,
            half_t,
            k0,
            k1,
            ring_len,
            tr,
            n_bins,
            short_bins: vec![0.0f32; n_bins],
            rows_per_bin,
            interp,
            ring,
            sum_a: vec![0.0f64; n_bins],
            lo: k0,
            next: k0,
            fb_fill: long_fill_weights(),
            ex_scale,
            no_column: vec![0.0f32; ROWS],
            d_bins: vec![0.0f32; n_bins],
            d_prefix: vec![0.0f32; ROWS + 1],
            x_rows: vec![0.0f32; ROWS],
            fa_rows: vec![0.0f32; ROWS],
            floor_bins: vec![0.0f32; n_bins],
            floor_prefix: vec![0.0f32; n_bins + 1],
            combine: Combine::new(),
        }
    }

    /// Both sizes of column `k` into its ring slot.
    fn compute(&mut self, k: usize) {
        let f = &mut self.ring[k % self.ring_len];
        let pos = k * self.hop;
        let frame = &self.samples[pos..pos + LONG];
        self.tr.long(frame, &mut f.pb);
        self.tr.short(frame, &mut self.short_bins);
        // Spread the short bins over the 1025 rows, linear in power.
        spread_bins(&self.short_bins, &self.interp, &mut f.pa);
        for (a, &p) in f.a_db.iter_mut().zip(&self.short_bins) {
            *a = fast_db(p + EPS);
        }
        dip_floor(
            &self.short_bins,
            &mut self.floor_prefix,
            &mut self.floor_bins,
        );
        spread_bins(&self.floor_bins, &self.interp, &mut f.floor);
    }

    fn next_column(&mut self) -> Option<SpectrogramColumn> {
        let c = self.c;
        if c >= self.end {
            return None;
        }
        self.c += 1;
        let (half_t, k0, k1, ring_len) = (self.half_t, self.k0, self.k1, self.ring_len);
        let half_f = CLICK_SPAN_ROWS / 2;
        let want_next = (c + half_t + 1).min(k1);
        while self.next < want_next {
            let next = self.next;
            self.compute(next);
            for (s, &a) in self.sum_a.iter_mut().zip(&self.ring[next % ring_len].a_db) {
                *s += a as f64;
            }
            self.next += 1;
        }
        let want_lo = c.saturating_sub(half_t).max(k0);
        while self.lo < want_lo {
            let slot = self.lo % ring_len;
            for (s, &a) in self.sum_a.iter_mut().zip(&self.ring[slot].a_db) {
                *s -= a as f64;
            }
            self.lo += 1;
        }
        let inv_n_time = 1.0 / (self.next - self.lo) as f64;

        let ring = &self.ring;
        let cur = &ring[c % ring_len];
        let prev = (c > 0).then(|| &ring[(c - 1) % ring_len]);
        let after = (c + 1 < k1).then(|| &ring[(c + 1) % ring_len]);
        let n_side = 1.0 + prev.is_some() as u8 as f32 + after.is_some() as u8 as f32;
        let side_fill = DIP_FILL / n_side;
        // A missing neighbour adds nothing to the sum.
        let prev_pa = &prev.map_or(&self.no_column, |p| &p.pa)[..ROWS];
        let after_pa = &after.map_or(&self.no_column, |n| &n.pa)[..ROWS];
        let pa = &cur.pa[..ROWS];
        let pb = &cur.pb[..ROWS];
        let n_bins = self.n_bins;
        let d_bins = &mut self.d_bins;
        let d_prefix = &mut self.d_prefix;
        let x_rows = &mut self.x_rows;
        let ex_scale = &self.ex_scale;

        // Step 3, first part: how much brighter the short size is than its
        // row over the time span, on its own bins, then spread over the rows.
        for ((d, &a), &s) in d_bins.iter_mut().zip(&cur.a_db).zip(&self.sum_a) {
            *d = a - (s * inv_n_time) as f32;
        }
        let mut acc = 0.0f32;
        for (pair, out) in d_bins
            .windows(2)
            .zip(d_prefix[1..].chunks_exact_mut(self.rows_per_bin))
        {
            let (d0, dd) = (pair[0], pair[1] - pair[0]);
            for (p, &t) in out.iter_mut().zip(&self.interp) {
                acc += d0 + dd * t;
                *p = acc;
            }
        }
        d_prefix[ROWS] = acc + d_bins[n_bins - 1];
        // The excess averaged over 31 rows, less the threshold. The middle
        // rows have all 31, without the end rows' table look-ups.
        let x_edge = |r: usize| {
            let r_lo = r.saturating_sub(half_f);
            let r_hi = (r + half_f + 1).min(ROWS);
            (d_prefix[r_hi] - d_prefix[r_lo]) * ex_scale[r] - CLICK_OVER_DB
        };
        let inv_rows = 1.0 / CLICK_SPAN_ROWS as f32;
        for ((x, &hi), &lo) in x_rows[half_f..ROWS - half_f]
            .iter_mut()
            .zip(&d_prefix[CLICK_SPAN_ROWS..])
            .zip(&d_prefix[..])
        {
            *x = (hi - lo) * inv_rows - CLICK_OVER_DB;
        }
        for r in (0..half_f).chain(ROWS - half_f..ROWS) {
            x_rows[r] = x_edge(r);
        }

        // Step 1 for the short size: raise its dots, to half the mean of
        // the columns beside them and to the floor from the bins around them.
        let floor_rows = &cur.floor[..ROWS];
        for (r, fa) in self.fa_rows.iter_mut().enumerate() {
            let a = pa[r];
            *fa = a
                .max(side_fill * (prev_pa[r] + a + after_pa[r]))
                .max(floor_rows[r]);
        }
        let pos = c * self.hop;
        self.tr
            .lower_to_middle_sizes(&self.samples[pos..pos + LONG], &mut self.fa_rows);
        let magnitudes = self
            .combine
            .column(&self.fa_rows, pb, pa, x_rows, &self.fb_fill);
        Some(SpectrogramColumn {
            magnitudes,
            time_offset: (c * self.hop) as f64 / self.sample_rate as f64,
        })
    }
}

/// For each column `k` in `cols`, the mean of `src` over the columns
/// `k - half ..= k + half` that lie in `0..total`, written to `out` (`n`
/// values per column, the first column `cols.start`). `src` holds `n` values
/// per column from column `src_first` and must cover every column the means
/// reach. Clipping only at the recording's ends keeps a column's mean the
/// same in whichever range it is computed.
fn sliding_means(
    src: &[f32],
    src_first: usize,
    n: usize,
    cols: Range<usize>,
    half: usize,
    total: usize,
    out: &mut [f32],
) {
    let col = |k: usize| &src[(k - src_first) * n..(k - src_first + 1) * n];
    let mut sum = vec![0.0f64; n];
    let mut lo = cols.start.saturating_sub(half);
    let mut hi = lo;
    for (k, o) in cols.zip(out.chunks_exact_mut(n)) {
        let want_hi = (k + half + 1).min(total);
        while hi < want_hi {
            for (s, &v) in sum.iter_mut().zip(col(hi)) {
                *s += v as f64;
            }
            hi += 1;
        }
        let want_lo = k.saturating_sub(half);
        while lo < want_lo {
            for (s, &v) in sum.iter_mut().zip(col(lo)) {
                *s -= v as f64;
            }
            lo += 1;
        }
        let inv = 1.0 / (hi - lo) as f64;
        for (o, &s) in o.iter_mut().zip(&sum) {
            *o = (s * inv) as f32;
        }
    }
}

/// [`compute_two_size_columns`] with a short window below 512, for columns
/// `[col_start, end)` with `end` at most the slice's column count.
/// `on_excess` is given each output column's click-rule input on the 1025
/// rows: the 3-column mean of the excess less [`CELL_OVER_DB`], so the short
/// level is more than half shown where it is above 0.
///
/// The click rule works on the short size's own bins: its 3-column mean
/// covers 1 bin by 3 columns, about the 3 by 3 cells of the 1025-row study.
#[cfg(test)]
fn compute_zoomed(
    samples: &[f32],
    sample_rate: u32,
    hop: usize,
    short: usize,
    col_start: usize,
    end: usize,
    mut on_excess: impl FnMut(&[f32]),
) -> Vec<SpectrogramColumn> {
    let mut z = Zoomed::new(samples, sample_rate, hop, short, col_start, end);
    let mut out = Vec::with_capacity(end - col_start);
    loop {
        match z.advance(&mut on_excess) {
            Advance::Column(c) => out.push(c),
            Advance::Working => {}
            Advance::Done => return out,
        }
    }
}

/// The zoomed-in columns of [`compute_zoomed`], a step at a time: first the
/// short size of every column the means reach, one column per step, then
/// the means in one step, then one output column per step.
struct Zoomed<'a> {
    samples: &'a [f32],
    sample_rate: u32,
    hop: usize,
    total: usize,
    col_start: usize,
    end: usize,
    half_span: usize,
    half_fill: usize,
    half_cell: usize,
    e0: usize,
    e1: usize,
    a0: usize,
    s0: usize,
    s1: usize,
    tr: Transforms,
    n: usize,
    interp: Vec<f32>,
    /// Short power on its own bins, `n` values per column from s0.
    power: Vec<f32>,
    /// The next column whose short power is computed.
    next_s: usize,
    /// The short level and the click rule's input, once the means are made.
    means: Option<(Vec<f32>, Vec<f32>)>,
    /// The next output column.
    c: usize,
    fb_fill: Vec<f32>,
    combine: Combine,
    pa: Vec<f32>,
    pb: Vec<f32>,
    shown: Vec<f32>,
    xs: Vec<f32>,
    floor_bins: Vec<f32>,
    floor_prefix: Vec<f32>,
    floor_rows: Vec<f32>,
}

impl<'a> Zoomed<'a> {
    fn new(
        samples: &'a [f32],
        sample_rate: u32,
        hop: usize,
        short: usize,
        col_start: usize,
        end: usize,
    ) -> Self {
        let total = total_columns(samples.len(), hop);
        let half_span = click_span_cols(short, hop) / 2;
        let half_fill = fill_cols(short, hop) / 2;
        let half_cell = CELL_COLS / 2;
        // Columns whose excess, short level and short power are needed.
        let e0 = col_start.saturating_sub(half_cell);
        let e1 = (end + half_cell).min(total);
        let a0 = e0.saturating_sub(half_span);
        let a1 = (e1 + half_span).min(total);
        let s0 = a0.saturating_sub(half_fill);
        let s1 = (a1 + half_fill).min(total);
        let tr = Transforms::new(hop, short);
        let n = tr.n_bins();
        let interp = tr.interp();
        Zoomed {
            samples,
            sample_rate,
            hop,
            total,
            col_start,
            end,
            half_span,
            half_fill,
            half_cell,
            e0,
            e1,
            a0,
            s0,
            s1,
            tr,
            n,
            interp,
            power: vec![0.0f32; (s1 - s0) * n],
            next_s: s0,
            means: None,
            c: col_start,
            fb_fill: long_fill_weights(),
            combine: Combine::new(),
            pa: vec![0.0f32; ROWS],
            pb: vec![0.0f32; ROWS],
            shown: vec![0.0f32; ROWS],
            xs: vec![0.0f32; ROWS],
            floor_bins: vec![0.0f32; n],
            floor_prefix: vec![0.0f32; n + 1],
            floor_rows: vec![0.0f32; ROWS],
        }
    }

    /// The means of the short power: the short level `A` (power averaged
    /// over the fill columns, from a0) and the 3-column mean of its excess
    /// over the row's mean, for the shown columns.
    fn make_means(&self) -> (Vec<f32>, Vec<f32>) {
        let (n, total) = (self.n, self.total);
        let a1 = (self.e1 + self.half_span).min(total);
        let mut level = vec![0.0f32; (a1 - self.a0) * n];
        sliding_means(
            &self.power,
            self.s0,
            n,
            self.a0..a1,
            self.half_fill,
            total,
            &mut level,
        );
        let level_db: Vec<f32> = level
            .iter_mut()
            .map(|v| {
                // A running sum can leave a hair below zero.
                *v = v.max(0.0);
                fast_db(*v + EPS)
            })
            .collect();
        // The excess: A less its row's mean over the span, from e0.
        let mut excess = vec![0.0f32; (self.e1 - self.e0) * n];
        sliding_means(
            &level_db,
            self.a0,
            n,
            self.e0..self.e1,
            self.half_span,
            total,
            &mut excess,
        );
        for (x, &a) in excess.iter_mut().zip(&level_db[(self.e0 - self.a0) * n..]) {
            *x = a - *x;
        }
        // Its 3-column mean, for the shown columns.
        let mut cell = vec![0.0f32; (self.end - self.col_start) * n];
        sliding_means(
            &excess,
            self.e0,
            n,
            self.col_start..self.end,
            self.half_cell,
            total,
            &mut cell,
        );
        (level, cell)
    }

    /// One step. `on_excess` is given each output column's click-rule input
    /// (see [`compute_zoomed`]).
    fn advance(&mut self, on_excess: &mut dyn FnMut(&[f32])) -> Advance {
        let n = self.n;
        if self.next_s < self.s1 {
            let k = self.next_s;
            self.next_s += 1;
            let pos = k * self.hop;
            let at = (k - self.s0) * n;
            self.tr
                .short(&self.samples[pos..pos + LONG], &mut self.power[at..at + n]);
            return Advance::Working;
        }
        if self.means.is_none() {
            self.means = Some(self.make_means());
            return Advance::Working;
        }
        let c = self.c;
        if c >= self.end {
            return Advance::Done;
        }
        self.c += 1;
        let Some((level, cell)) = self.means.as_mut() else {
            return Advance::Done;
        };
        let pos = c * self.hop;
        self.tr.long(&self.samples[pos..pos + LONG], &mut self.pb);
        let at = |first: usize| (c - first) * n..(c - first + 1) * n;
        spread_bins(&self.power[at(self.s0)], &self.interp, &mut self.pa);
        let level = &level[at(self.a0)];
        spread_bins(level, &self.interp, &mut self.shown);
        dip_floor(level, &mut self.floor_prefix, &mut self.floor_bins);
        spread_bins(&self.floor_bins, &self.interp, &mut self.floor_rows);
        let cell = &mut cell[at(self.col_start)];
        for x in cell.iter_mut() {
            *x -= CELL_OVER_DB;
        }
        spread_bins(cell, &self.interp, &mut self.xs);
        on_excess(&self.xs);
        // Step 1 for the short size: raise its dots to half the short level
        // and to the floor from the bins around them.
        for ((p, &a), &f) in self.pa.iter_mut().zip(&self.shown).zip(&self.floor_rows) {
            *p = p.max(DIP_FILL * a).max(f);
        }
        self.tr
            .lower_to_middle_sizes(&self.samples[pos..pos + LONG], &mut self.pa);
        Advance::Column(SpectrogramColumn {
            magnitudes: self.combine.column(
                &self.pa,
                &self.pb,
                &self.shown,
                &self.xs,
                &self.fb_fill,
            ),
            time_offset: (c * self.hop) as f64 / self.sample_rate as f64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::fft::compute_stft_columns;

    const SR: u32 = 48_000;

    /// Deterministic white noise of the given amplitude.
    fn noise(len: usize, amp: f32, seed: u32) -> Vec<f32> {
        let mut s = seed.wrapping_mul(2_654_435_761).max(1);
        (0..len)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s as f32 / u32::MAX as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    fn db(mag: f32, n: usize) -> f32 {
        20.0 * (mag / (n as f32 / 4.0) + 1e-12).log10()
    }

    fn two_size(x: &[f32], hop: usize, start: usize, count: usize) -> Vec<SpectrogramColumn> {
        compute_two_size_columns(x, SR, hop, short_size_for_hop(hop), start, count)
    }

    /// Width in Hz of the peak around its highest row, down to `drop_db`.
    fn peak_width_hz(col: &SpectrogramColumn, fft: usize, drop_db: f32) -> f32 {
        let m = &col.magnitudes;
        let (peak, &pm) = m
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap();
        let floor = pm * 10f32.powf(-drop_db / 20.0);
        let mut lo = peak;
        while lo > 0 && m[lo - 1] >= floor {
            lo -= 1;
        }
        let mut hi = peak;
        while hi + 1 < m.len() && m[hi + 1] >= floor {
            hi += 1;
        }
        (hi - lo + 1) as f32 * SR as f32 / fft as f32
    }

    #[test]
    fn fast_db_is_within_0_005_db() {
        let mut x = 1e-30f32;
        while x < 1e30 {
            let d = (fast_db(x) - 10.0 * x.log10()).abs();
            assert!(d < 0.005, "{x}: {} vs {}", fast_db(x), 10.0 * x.log10());
            x *= 1.000_37;
        }
    }

    #[test]
    fn sigmoid_is_within_2e_4() {
        let mut x = -SIGMOID_CUT;
        while x <= SIGMOID_CUT {
            let exact = 1.0 / (1.0 + (-x).exp());
            assert!((sigmoid(x) - exact).abs() < 2e-4, "{x}");
            x += 0.003;
        }
    }

    #[test]
    fn fast_exp2_is_within_0_001_db() {
        let mut x = -100.0f32;
        while x < 100.0 {
            let ratio = fast_exp2(x) / x.exp2();
            assert!((10.0 * ratio.log10()).abs() < 0.001, "{x}: {ratio}");
            x += 0.0137;
        }
        assert_eq!(fast_exp2(0.0), FAST_EXP2_C0);
        assert!(fast_exp2(-1000.0) > 0.0 && fast_exp2(1000.0).is_finite());
    }

    #[test]
    fn sizes_spans_and_sub_hops() {
        assert_eq!(
            [8192, 2048, 512, 128, 127, 32, 8, 2, 1].map(short_size_for_hop),
            [512, 512, 512, 512, 256, 256, 256, 256, 256]
        );
        assert_eq!(fill_cols(512, 128), 3);
        assert_eq!(fill_cols(512, 32), 3);
        assert_eq!(fill_cols(256, 32), 3);
        assert_eq!(fill_cols(256, 8), 7);
        assert_eq!(fill_cols(256, 2), 31);
        assert_eq!(fill_cols(256, 1), 63);
        assert_eq!(click_span_cols(256, 8), 255);
        assert_eq!(click_span_cols(256, 2), 1023);
        assert_eq!(margin_cols(512, 32), 64);
        assert_eq!(margin_cols(256, 32), 1 + 31 + 1 + 1);
        assert_eq!(margin_cols(256, 8), 1 + 127 + 3 + 1);
        assert_eq!(margin_cols(256, 2), 1 + 511 + 15 + 1);
        assert_eq!(click_span_cols(512, 128), 31);
        assert_eq!(click_span_cols(512, 512), 9);
        assert_eq!(click_span_cols(256, 32), 63);
        assert_eq!(click_span_cols(128, 8), 127);
        assert_eq!(click_span_cols(64, 2), 255);
        assert_eq!(click_span_cols(64, 1), 511);
        assert_eq!(short_sub_hop(512, 512), 128);
        assert_eq!(short_sub_hop(128, 512), 128);
        assert_eq!(short_sub_hop(32, 256), 32);
        assert_eq!(short_sub_hop(8, 128), 8);
        // A hop that a quarter window does not divide.
        assert_eq!(short_sub_hop(170, 512), 85);
        assert_eq!(margin_cols(512, 128), 16);
    }

    #[test]
    fn steady_tone_is_as_narrow_as_plain_2048() {
        let hop = 128;
        let len = LONG + hop * 80;
        let mut x = noise(len, 1e-4, 1);
        for (i, s) in x.iter_mut().enumerate() {
            *s += 0.5 * (2.0 * std::f32::consts::PI * 6010.0 * i as f32 / SR as f32).sin();
        }
        let both = two_size(&x, hop, 30, 20);
        let plain_long = compute_stft_columns(&x, SR, LONG, hop, 30, 20);
        let plain_short = compute_stft_columns(&x, SR, 512, hop, 30, 20);
        for i in [0, 10, 19] {
            let wa = peak_width_hz(&both[i], LONG, 20.0);
            let wl = peak_width_hz(&plain_long[i], LONG, 20.0);
            let ws = peak_width_hz(&plain_short[i], 512, 20.0);
            assert!(
                wa <= wl * 1.25 + SR as f32 / LONG as f32,
                "two sizes {wa} Hz, 2048 {wl} Hz"
            );
            assert!(wa < ws, "two sizes {wa} Hz, 512 {ws} Hz");
            let pa = both[i].magnitudes.iter().cloned().fold(0.0, f32::max);
            let pl = plain_long[i].magnitudes.iter().cloned().fold(0.0, f32::max);
            assert!(
                (db(pa, LONG) - db(pl, LONG)).abs() < 1.0,
                "two sizes peak {} dB, 2048 peak {} dB",
                db(pa, LONG),
                db(pl, LONG)
            );
        }
    }

    #[test]
    fn click_keeps_the_512_level_and_width() {
        let hop = 128;
        let len = LONG + hop * 100;
        let mut x = noise(len, 1e-4, 2);
        // Centre of two-size column 40, and of plain-512 column 46.
        let click_at = 40 * hop + LONG / 2;
        x[click_at] += 1.0;
        let both = two_size(&x, hop, 20, 40);
        let short = compute_stft_columns(&x, SR, 512, hop, 26, 40);
        assert_eq!((click_at - 512 / 2) / hop, 46);

        let col_peak =
            |c: &SpectrogramColumn, n| db(c.magnitudes.iter().cloned().fold(0.0, f32::max), n);
        let a_peak = col_peak(&both[20], LONG);
        let s_peak = col_peak(&short[20], 512);
        assert!(
            (a_peak - s_peak).abs() <= 3.0,
            "two sizes {a_peak} dB, 512 {s_peak} dB"
        );

        // Columns within 10 dB of the click, at 12 kHz.
        let row_a = ROWS / 2;
        let row_s = 512 / 4;
        let width = |cols: &[SpectrogramColumn], row: usize, n: usize| {
            let lv: Vec<f32> = cols.iter().map(|c| db(c.magnitudes[row], n)).collect();
            let top = lv.iter().cloned().fold(f32::MIN, f32::max);
            lv.iter().filter(|&&v| v >= top - 10.0).count()
        };
        let wa = width(&both, row_a, LONG);
        let ws = width(&short, row_s, 512);
        assert!(wa <= ws, "two sizes {wa} columns, 512 {ws} columns");
    }

    /// Brightest 12 kHz cell of a click at `off` samples past a column's
    /// centre: (two sizes, plain 512, plain at the short size), in dB.
    fn click_peaks(hop: usize, off: usize) -> (f32, f32, f32) {
        let short = short_size_for_hop(hop);
        let len = LONG + hop * 120;
        let mut x = noise(len, 1e-4, 5);
        let click_at = 60 * hop + LONG / 2 + off;
        x[click_at] += 1.0;
        let peak = |cols: &[SpectrogramColumn], n: usize| {
            cols.iter()
                .map(|c| db(c.magnitudes[c.magnitudes.len() / 2], n))
                .fold(f32::MIN, f32::max)
        };
        // Plain frames of size n start (2048 - n) / 2 samples later for the
        // same centre, so they are asked for from a later column.
        let plain = |n: usize| {
            let first = 40 + (LONG - n) / 2 / hop;
            peak(&compute_stft_columns(&x, SR, n, hop, first, 40), n)
        };
        (
            peak(&two_size(&x, hop, 40, 40), LONG),
            plain(512),
            plain(short),
        )
    }

    /// A click stays visible wherever it falls between two columns: at least
    /// as bright as plain 512 at its best, less 3 dB, and within 3 dB of a
    /// plain picture at the short size at its best.
    #[test]
    fn a_click_between_columns_stays_visible() {
        for hop in [512usize, 128, 32] {
            let steps = 16;
            let offs: Vec<usize> = (0..steps).map(|s| s * hop / steps).collect();
            let peaks: Vec<_> = offs.iter().map(|&o| click_peaks(hop, o)).collect();
            let best_512 = peaks.iter().map(|p| p.1).fold(f32::MIN, f32::max);
            let best_short = peaks.iter().map(|p| p.2).fold(f32::MIN, f32::max);
            for (&off, &(both, _, _)) in offs.iter().zip(&peaks) {
                assert!(
                    both >= best_512 - 3.0,
                    "hop {hop}, offset {off}: {both:.1} dB, plain 512 at best {best_512:.1} dB"
                );
                assert!(
                    (both - best_short).abs() <= 3.0,
                    "hop {hop}, offset {off}: {both:.1} dB, plain {} at best {best_short:.1} dB",
                    short_size_for_hop(hop)
                );
            }
        }
    }

    fn busy_signal(len: usize) -> Vec<f32> {
        let mut x = noise(len, 1e-3, 3);
        for (i, s) in x.iter_mut().enumerate() {
            let t = i as f32 / SR as f32;
            *s += 0.3 * (2.0 * std::f32::consts::PI * 3000.0 * t).sin();
            // A sweep from 20 kHz down, restarting every 4096 samples.
            let u = (i % 4096) as f32 / SR as f32;
            *s += 0.2 * (2.0 * std::f32::consts::PI * (20_000.0 * u - 1.0e6 * u * u)).sin();
        }
        for k in (500..len).step_by(3001) {
            x[k] += 0.8;
        }
        x
    }

    fn assert_same(a: &[SpectrogramColumn], b: &[SpectrogramColumn]) {
        assert_eq!(a.len(), b.len());
        for (ca, cb) in a.iter().zip(b) {
            assert_eq!(ca.time_offset, cb.time_offset);
            for (&ma, &mb) in ca.magnitudes.iter().zip(&cb.magnitudes) {
                let d = (db(ma, LONG) - db(mb, LONG)).abs();
                assert!(d < 1e-3, "{ma} vs {mb}");
            }
        }
    }

    #[test]
    fn ranges_computed_apart_join_without_seams() {
        for hop in [512, 128, 32, 8, 2] {
            let len = LONG + hop * 400;
            let x = busy_signal(len);
            for (start, split, end) in [(10, 150, 290), (0, 140, 280), (180, 300, 401)] {
                let whole = two_size(&x, hop, start, end - start);
                let mut parts = two_size(&x, hop, start, split - start);
                parts.extend(two_size(&x, hop, split, end - split));
                assert_same(&whole, &parts);
            }
        }
    }

    /// The tile path reads its own slice of samples: `margin_cols` columns
    /// before and after, then asks for the middle.
    fn assert_tiles_match_whole(hop: usize, tile: usize) {
        let short = short_size_for_hop(hop);
        let len = LONG + hop * (3 * tile + 20);
        let x = busy_signal(len);
        let whole = two_size(&x, hop, 0, 3 * tile);
        let mut parts = Vec::new();
        for t in 0..3 {
            let (start, n, pre) = read_range(t * tile, tile, hop, short);
            let stop = (start + n).min(len);
            parts.extend(compute_two_size_columns(
                &x[start..stop],
                SR,
                hop,
                short,
                pre,
                tile,
            ));
        }
        // time_offset is relative to each slice, so compare magnitudes only.
        assert_eq!(whole.len(), parts.len());
        for (ca, cb) in whole.iter().zip(&parts) {
            for (&ma, &mb) in ca.magnitudes.iter().zip(&cb.magnitudes) {
                assert!((db(ma, LONG) - db(mb, LONG)).abs() < 1e-3);
            }
        }
    }

    /// The live view's way: samples arrive in pieces of uneven length, the
    /// oldest are dropped a whole number of hops at a time, and after each
    /// piece the columns that have settled are computed from the samples
    /// held. Those columns must equal one call over the whole recording.
    fn assert_streamed_matches_whole(hop: usize) {
        let short = short_size_for_hop(hop);
        let margin = margin_cols(short, hop);
        let len = LONG + hop * 700;
        let x = busy_signal(len);
        let whole = two_size(&x, hop, 0, total_columns(len, hop));

        // Held samples are x[dropped..received].
        let (mut dropped, mut received) = (0usize, 0usize);
        // Columns computed so far, counted from the start of the recording.
        let mut done = 0usize;
        let mut streamed = Vec::new();
        let mut piece = 1usize;
        while received < len {
            // Pieces of 1 to about 9 hops, not whole hops.
            piece = (piece * 7 + 3) % (9 * hop) + 1;
            received = (received + piece).min(len);
            let held = &x[dropped..received];
            let first = done - dropped / hop;
            let settled = settled_columns(held.len(), hop, short);
            if settled > first {
                streamed.extend(compute_two_size_columns(
                    held,
                    SR,
                    hop,
                    short,
                    first,
                    settled - first,
                ));
                done = dropped / hop + settled;
            }
            // Keep about 40 columns before the next one to compute, as the
            // live buffer keeps seconds of audio.
            let keep_from = done.saturating_sub(margin + 40);
            if keep_from > dropped / hop {
                dropped = keep_from * hop;
            }
        }
        // Once the recording ends, its last columns are computed as well.
        let held = &x[dropped..received];
        let first = done - dropped / hop;
        streamed.extend(compute_two_size_columns(
            held,
            SR,
            hop,
            short,
            first,
            total_columns(held.len(), hop) - first,
        ));

        assert_eq!(whole.len(), streamed.len(), "hop {hop}");
        for (i, (ca, cb)) in whole.iter().zip(&streamed).enumerate() {
            for (&ma, &mb) in ca.magnitudes.iter().zip(&cb.magnitudes) {
                let d = (db(ma, LONG) - db(mb, LONG)).abs();
                assert!(d < 1e-3, "hop {hop}, column {i}: {ma} vs {mb}");
            }
        }
    }

    #[test]
    fn columns_computed_as_samples_arrive_match_the_whole() {
        // 256 is the live view's hop; 128 and 32 check the other rules.
        for hop in [256, 512, 128, 32] {
            assert_streamed_matches_whole(hop);
        }
    }

    #[test]
    fn tile_slices_with_margins_match_the_whole() {
        assert_tiles_match_whole(64, 60);
    }

    #[test]
    fn tile_slices_with_margins_match_the_whole_at_hop_8() {
        assert_tiles_match_whole(8, 300);
    }

    #[test]
    fn tile_slices_with_margins_match_the_whole_zoomed_in() {
        assert_tiles_match_whole(32, 100);
        assert_tiles_match_whole(2, 300);
    }

    /// Columns 30 to 69 of `busy_signal` at hops 512 and 128, as they were
    /// when the 2048 size got its null fill and the 1024 size joined the
    /// lower-of rule (v0.5.553): the mean and the highest level of every fourth column, and
    /// 16 cells, in dB.
    #[test]
    fn hops_from_128_keep_their_picture() {
        type Golden = ([(f64, f32); 10], [(usize, usize, f32); 16]);
        let golden: [(usize, Golden); 2] = [
            (
                512,
                (
                    [
                        (-43.2199, -10.4747),
                        (-41.1574, -10.5350),
                        (-44.2444, -10.4761),
                        (-41.2189, -10.4724),
                        (-42.4439, -10.5396),
                        (-41.2099, -10.4721),
                        (-43.2359, -10.4754),
                        (-41.2191, -10.4916),
                        (-44.3358, -10.4763),
                        (-41.7216, -10.4743),
                    ],
                    [
                        (38, 625, -42.1150),
                        (28, 813, -46.6211),
                        (28, 443, -38.2432),
                        (31, 738, -42.1315),
                        (39, 325, -46.3131),
                        (28, 562, -40.2112),
                        (26, 676, -47.7769),
                        (25, 261, -40.2695),
                        (3, 503, -41.2589),
                        (8, 48, -29.3577),
                        (12, 640, -41.2124),
                        (22, 388, -45.3009),
                        (2, 651, -47.2418),
                        (30, 311, -39.4088),
                        (16, 546, -46.5850),
                        (14, 238, -38.7805),
                    ],
                ),
            ),
            (
                128,
                (
                    [
                        (-39.7011, -10.5770),
                        (-41.1129, -10.4733),
                        (-44.8282, -10.8546),
                        (-41.0615, -10.4255),
                        (-55.0605, -10.5866),
                        (-53.7871, -10.4767),
                        (-43.7379, -10.3467),
                        (-41.8627, -10.4647),
                        (-39.6251, -10.5776),
                        (-38.8044, -10.5415),
                    ],
                    [
                        (38, 625, -45.8298),
                        (28, 813, -42.7221),
                        (28, 443, -31.7179),
                        (31, 738, -45.2771),
                        (39, 325, -40.2658),
                        (28, 562, -34.4587),
                        (26, 676, -34.4919),
                        (25, 261, -35.7198),
                        (3, 503, -40.8561),
                        (8, 48, -35.9600),
                        (12, 640, -36.4478),
                        (22, 388, -39.5393),
                        (2, 651, -46.8879),
                        (30, 311, -39.0663),
                        (16, 546, -47.5619),
                        (14, 238, -35.4062),
                    ],
                ),
            ),
        ];
        for (hop, (columns, cells)) in golden {
            let x = busy_signal(LONG + hop * 120);
            let cols = two_size(&x, hop, 30, 40);
            for (i, (mean, top)) in (0..40).step_by(4).zip(columns) {
                let lv: Vec<f32> = cols[i].magnitudes.iter().map(|&m| db(m, LONG)).collect();
                let m = lv.iter().map(|&v| v as f64).sum::<f64>() / ROWS as f64;
                let t = lv.iter().cloned().fold(f32::MIN, f32::max);
                assert!(
                    (m - mean).abs() < 0.001,
                    "hop {hop}, column {i}: mean {m}, was {mean}"
                );
                assert!(
                    (t - top).abs() < 0.01,
                    "hop {hop}, column {i}: top {t}, was {top}"
                );
            }
            for (i, r, v) in cells {
                let now = db(cols[i].magnitudes[r], LONG);
                assert!(
                    (now - v).abs() < 0.01,
                    "hop {hop}, cell {i}, {r}: {now}, was {v}"
                );
            }
        }
    }

    /// Fraction of cells of white noise where the click rule shows the short
    /// size more than half: 40 strips of 32 columns, 16384 samples apart.
    fn fleck_fraction(hop: usize) -> f64 {
        let strips = 40;
        let x = noise(LONG + strips * 16384, 0.1, 11);
        let (mut fired, mut cells) = (0, 0);
        for i in 0..strips {
            let start = (i * 16384 + 4096) / hop;
            let end = (start + 32).min(total_columns(x.len(), hop));
            compute_zoomed(&x, SR, hop, 256, start, end, |xs| {
                fired += xs.iter().filter(|&&v| v > 0.0).count();
                cells += xs.len();
            });
        }
        fired as f64 / cells as f64
    }

    /// The click rule must not fire on plain noise, which drew vertical
    /// flecks all over it when zoomed in.
    #[test]
    fn white_noise_has_no_flecks_zoomed_in() {
        for hop in [32, 8, 2] {
            let f = fleck_fraction(hop);
            assert!(f < 0.0005, "hop {hop}: {:.4}% of cells", f * 100.0);
        }
    }

    #[test]
    fn steady_tone_at_hop_8_is_as_narrow_as_plain_2048() {
        let hop = 8;
        let len = LONG + hop * 400;
        let mut x = noise(len, 1e-4, 1);
        for (i, s) in x.iter_mut().enumerate() {
            *s += 0.5 * (2.0 * std::f32::consts::PI * 6010.0 * i as f32 / SR as f32).sin();
        }
        let both = two_size(&x, hop, 150, 100);
        let plain = compute_stft_columns(&x, SR, LONG, hop, 150, 100);
        let row_hz = SR as f32 / LONG as f32;
        for i in [0, 50, 99] {
            let wa = peak_width_hz(&both[i], LONG, 3.0) / row_hz;
            let wl = peak_width_hz(&plain[i], LONG, 3.0) / row_hz;
            assert!(wa <= wl + 1.0, "two sizes {wa} rows, 2048 {wl} rows");
            let pa = both[i].magnitudes.iter().cloned().fold(0.0, f32::max);
            let pl = plain[i].magnitudes.iter().cloned().fold(0.0, f32::max);
            assert!(
                (db(pa, LONG) - db(pl, LONG)).abs() < 1.0,
                "two sizes peak {} dB, 2048 peak {} dB",
                db(pa, LONG),
                db(pl, LONG)
            );
        }
    }

    /// A call's steep end sweep, zoomed in, keeps the level and the
    /// sharpness along time of a plain 256 picture.
    #[test]
    fn steep_sweep_at_hop_8_is_as_sharp_as_plain_256() {
        let sr = 384_000u32;
        let hop = 8;
        let len = LONG + hop * 900;
        let mut x = noise(len, 1e-4, 4);
        // 100 kHz down to 60 kHz in 2 ms, from sample 2000.
        let (f0, rate, dur) = (100_000.0f64, 40_000.0 / 0.002, 0.002);
        let start = 2000;
        for (i, s) in x.iter_mut().enumerate().skip(start) {
            let t = (i - start) as f64 / sr as f64;
            if t > dur {
                break;
            }
            let phase = 2.0 * std::f64::consts::PI * (f0 * t - 0.5 * rate * t * t);
            *s += 0.5 * phase.sin() as f32;
        }
        // 81 kHz falls on row 432 of 2048 and bin 54 of 256.
        let (row_long, row_short) = (432, 54);
        assert_eq!(row_long * sr as usize / LONG, 81_000);
        assert_eq!(row_short * sr as usize / 256, 81_000);
        let first = 100;
        let count = 600;
        let both = compute_two_size_columns(&x, sr, hop, 256, first, count);
        // Plain 256 frames with the same centres start (2048 - 256) / 2
        // samples later.
        let plain = compute_stft_columns(&x, sr, 256, hop, first + (LONG - 256) / 2 / hop, count);
        // Highest level along the row, and the columns within 3 dB of it
        // around the highest.
        let ridge = |cols: &[SpectrogramColumn], row: usize, n: usize| {
            let lv: Vec<f32> = cols.iter().map(|c| db(c.magnitudes[row], n)).collect();
            let (top_i, &top) = lv
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                .unwrap();
            let mut lo = top_i;
            while lo > 0 && lv[lo - 1] >= top - 3.0 {
                lo -= 1;
            }
            let mut hi = top_i;
            while hi + 1 < lv.len() && lv[hi + 1] >= top - 3.0 {
                hi += 1;
            }
            (top, hi - lo + 1)
        };
        let (level_both, width_both) = ridge(&both, row_long, LONG);
        let (level_plain, width_plain) = ridge(&plain, row_short, 256);
        assert!(
            (level_both - level_plain).abs() <= 3.0,
            "two sizes {level_both:.1} dB, plain 256 {level_plain:.1} dB"
        );
        assert!(
            width_both as f32 <= 1.5 * width_plain as f32,
            "two sizes {width_both} columns, plain 256 {width_plain} columns"
        );
    }

    #[test]
    fn silence_stays_black_and_short_input_is_empty() {
        let x = vec![0.0f32; LONG + 10 * 128];
        let cols = two_size(&x, 128, 0, 11);
        assert_eq!(cols.len(), 11);
        // Below -110 dB against a full-scale sine.
        assert!(cols
            .iter()
            .all(|c| c.magnitudes.iter().all(|&m| m < 1.6e-3)));
        assert!(two_size(&x[..LONG - 1], 128, 0, 4).is_empty());
        assert!(two_size(&x, 128, 11, 4).is_empty());
    }

    /// Time per tile against a plain 2048 tile.
    /// `cargo test -p oversample-core --release two_size_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn two_size_timing() {
        // 4096 columns at hop 512 is one LOD 0 tile (256 columns, each
        // pooled from 16).
        for (hop, cols) in [
            (512usize, 256usize),
            // The live view's hop.
            (256, 256),
            (128, 256),
            (32, 256),
            (8, 256),
            (2, 256),
            (512, 4096),
        ] {
            let short = short_size_for_hop(hop);
            let margin = margin_cols(short, hop);
            let len = LONG + hop * (cols + 2 * margin);
            let x = busy_signal(len);
            let reps = 25;
            let mut plain = f64::MAX;
            let mut both = f64::MAX;
            // Best of several runs, alternating, so a busy machine affects
            // both alike.
            for _ in 0..reps {
                let t0 = std::time::Instant::now();
                std::hint::black_box(compute_stft_columns(&x, SR, LONG, hop, margin, cols));
                plain = plain.min(t0.elapsed().as_secs_f64() * 1000.0);
                let t0 = std::time::Instant::now();
                std::hint::black_box(compute_two_size_columns(&x, SR, hop, short, margin, cols));
                both = both.min(t0.elapsed().as_secs_f64() * 1000.0);
            }
            println!(
                "hop {hop} (short {short}): plain 2048 {plain:.2} ms, two sizes {both:.2} ms per {cols}-column tile ({:.2}x)",
                both / plain
            );
        }
    }

    #[test]
    fn bin_nulls_are_raised_and_nothing_is_lowered() {
        let mut bins = [4.0, 0.0, 2.0, 2.0, 0.0];
        fill_bin_nulls(&mut bins);
        assert_eq!(bins, [4.0, 1.0, 2.0, 2.0, 0.5]);
    }

    /// A quiet recording gets the same floor under its level as a loud one.
    #[test]
    fn dip_floor_is_3_db_under_a_flat_level_at_any_loudness() {
        for level in [1e-2f32, 1e-9, 1e-16, 1e-22] {
            let bins = [level; 40];
            let mut prefix = [0.0f32; 41];
            let mut floor = [0.0f32; 40];
            dip_floor(&bins, &mut prefix, &mut floor);
            for f in floor {
                let under = 10.0 * (level / f).log10();
                assert!((under - FLOOR_UNDER_DB).abs() < 0.02, "{level}: {under} dB");
            }
        }
    }

    /// A clean sweep's leakage is as bright all along the sweep. The short
    /// size's leakage has nulls, which made the click rule show the short
    /// size between them: stripes and a checkerboard beside the line.
    #[test]
    fn clean_sweep_has_even_leakage_along_its_line() {
        let hop = 128;
        let len = LONG + hop * 400;
        let mut x = noise(len, 1e-6, 5);
        // 5 kHz up to 7 kHz over the signal: the line crosses a bin of the
        // 512 size every 19 columns.
        let rate = 2000.0 / (len as f64 / SR as f64);
        for (i, s) in x.iter_mut().enumerate() {
            let t = i as f64 / SR as f64;
            let phase = 2.0 * std::f64::consts::PI * (5000.0 * t + 0.5 * rate * t * t);
            *s += 0.5 * phase.sin() as f32;
        }
        let (first, count) = (100, 200);
        let both = two_size(&x, hop, first, count);
        let plain = compute_stft_columns(&x, SR, LONG, hop, first, count);
        // The level 40 rows above the line (10 bins of the 512 size), in
        // every column.
        let lv: Vec<f32> = (0..count)
            .map(|i| {
                let m = &plain[i].magnitudes;
                let line = (0..ROWS)
                    .max_by(|&a, &b| m[a].partial_cmp(&m[b]).unwrap())
                    .unwrap();
                db(both[i].magnitudes[line + 40], LONG)
            })
            .collect();
        let hi = lv.iter().cloned().fold(f32::MIN, f32::max);
        let lo = lv.iter().cloned().fold(f32::MAX, f32::min);
        assert!(hi - lo < 10.0, "{} dB between columns", hi - lo);
    }

    /// A click in noise: the cells just before and after it, which the 2048
    /// window smears the click over, have a high smear amount; cells far
    /// from it and the click's own cells have a low one.
    #[test]
    fn smear_amount_is_high_beside_a_click_and_low_elsewhere() {
        for hop in [128usize, 8] {
            let at = 20_000;
            let mut x = noise(40_000, 1e-3, 5);
            for (i, s) in x[at..at + 8].iter_mut().enumerate() {
                *s += if i % 2 == 0 { 0.8 } else { -0.8 };
            }
            let col_of = |sample: usize| (sample - LONG / 2) / hop;
            let mean_smear = |from: usize, to: usize| {
                let (c0, c1) = (col_of(from), col_of(to).max(col_of(from) + 1));
                let mut cols =
                    TwoSizeColumns::new(&x, SR, hop, short_size_for_hop(hop), c0, c1 - c0)
                        .with_smear();
                let (mut sum, mut n) = (0u64, 0u64);
                loop {
                    match cols.advance() {
                        Advance::Column(_) => {
                            sum += cols.smear().iter().map(|&v| v as u64).sum::<u64>();
                            n += ROWS as u64;
                        }
                        Advance::Working => {}
                        Advance::Done => break,
                    }
                }
                sum as f64 / n as f64
            };
            let beside = mean_smear(at - 800, at - 600);
            let far = mean_smear(at - 6000, at - 4000);
            let on = mean_smear(at, at + 8);
            assert!(beside > 100.0, "hop {hop}: beside the click {beside}");
            assert!(far < 8.0, "hop {hop}: far from the click {far}");
            assert!(on < 40.0, "hop {hop}: on the click {on}");
        }
    }

    /// Where the 2048 window reaches a steep sweep and the 1024 window does
    /// not, the picture shows the 1024 size's noise, about 3 dB over the
    /// 2048 size's. With only the 256 size to fall back on it was 9 dB over.
    #[test]
    fn halo_beside_a_steep_sweep_is_near_the_noise_level() {
        let sr = 384_000u32;
        let hop = 8;
        let start = 8000;
        let len = start + 6000;
        let mut over = vec![];
        for seed in 1..=6 {
            let mut x = noise(len, 1e-3, seed);
            // 100 kHz down to 60 kHz in 2 ms.
            let (f0, rate, dur) = (100_000.0f64, 40_000.0 / 0.002, 0.002);
            for (i, s) in x.iter_mut().enumerate().skip(start) {
                let t = (i - start) as f64 / sr as f64;
                if t > dur {
                    break;
                }
                let phase = 2.0 * std::f64::consts::PI * (f0 * t - 0.5 * rate * t * t);
                *s += 0.5 * phase.sin() as f32;
            }
            let (r0, r1) = (85_000 * LONG / sr as usize, 98_000 * LONG / sr as usize);
            let median = |from: usize, to: usize| {
                let c0 = (start - from - LONG / 2) / hop;
                let c1 = (start - to - LONG / 2) / hop;
                let cols = compute_two_size_columns(&x, sr, hop, 256, c0, c1 - c0);
                let mut lv: Vec<f32> = cols
                    .iter()
                    .flat_map(|c| c.magnitudes[r0..r1].iter().map(|&m| db(m, LONG)))
                    .collect();
                lv.sort_by(|a, b| a.partial_cmp(b).unwrap());
                lv[lv.len() / 2]
            };
            // Columns centred 900 to 600 samples before the sweep, against
            // columns that no window reaches the sweep from.
            over.push(median(900, 600) - median(3000, 2000));
        }
        let mean = over.iter().sum::<f32>() / over.len() as f32;
        assert!(mean < 5.0, "halo {mean} dB over the noise: {over:?}");
    }

    /// Around a steep sweep the 2048 size is smeared and the picture shows
    /// the shorter sizes' noise. Its dips, left alone, are dark blobs.
    #[test]
    fn noise_beside_a_steep_sweep_has_shallow_dips() {
        let sr = 384_000u32;
        let hop = 8;
        let start = 6000;
        let len = start + 6000;
        let mut depths = vec![];
        for seed in 1..=6 {
            let mut x = noise(len, 1e-3, seed);
            // 100 kHz down to 60 kHz in 2 ms.
            let (f0, rate, dur) = (100_000.0f64, 40_000.0 / 0.002, 0.002);
            for (i, s) in x.iter_mut().enumerate().skip(start) {
                let t = (i - start) as f64 / sr as f64;
                if t > dur {
                    break;
                }
                let phase = 2.0 * std::f64::consts::PI * (f0 * t - 0.5 * rate * t * t);
                *s += 0.5 * phase.sin() as f32;
            }
            // Columns centred 480 to 300 samples before the sweep starts: the
            // 2048 and 1024 windows reach the sweep, the 512 and 256 windows
            // do not. Rows from 85 to 98 kHz, which the sweep crosses in its
            // first 0.6 ms.
            let c0 = (start - 480 - LONG / 2) / hop;
            let c1 = (start - 300 - LONG / 2) / hop;
            let cols = compute_two_size_columns(&x, sr, hop, 256, c0, c1 - c0);
            let (r0, r1) = (85_000 * LONG / sr as usize, 98_000 * LONG / sr as usize);
            let mut lv: Vec<f32> = cols
                .iter()
                .flat_map(|c| c.magnitudes[r0..r1].iter().map(|&m| db(m, LONG)))
                .collect();
            lv.sort_by(|a, b| a.partial_cmp(b).unwrap());
            depths.push(lv[lv.len() / 2] - lv[lv.len() / 50]);
        }
        let mean = depths.iter().sum::<f32>() / depths.len() as f32;
        assert!(mean < 9.0, "dips {mean} dB under the median: {depths:?}");
    }
}
