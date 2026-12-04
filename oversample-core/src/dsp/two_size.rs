//! One spectrogram picture made from two FFT sizes (the "Two sizes" FFT size).
//!
//! A 2048-sample window shows flat tones sharply but smears clicks and steep
//! sweeps along time; a short window does the opposite. The short window is
//! 512 samples at the default zoom and shrinks as the view zooms in (see
//! [`short_size_for_hop`]), so steep sweeps stay sharp there too. This module
//! computes both sizes for every column, centred on the same sample, and
//! combines them cell by cell:
//!
//! 1. Each size's black dots are raised: a short cell to half the mean of
//!    itself and its left and right neighbours in time, a 2048 cell to half
//!    the mean of itself and the rows above and below. A cell that is already
//!    brighter is left alone.
//! 2. The lower of the two raised values is kept, so a tone takes the 2048's
//!    narrow peak and a click takes the short size's narrow column.
//! 3. Where the short column is brighter than the same rows over the columns
//!    around it (about 8 short windows, see [`click_span_cols`]), averaged
//!    over 31 rows (a click or a steep sweep), the short size is shown as it
//!    is, blended in by a sigmoid of how much brighter.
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
//! The rules and constants come from the study in
//! `batchi-extras/synth-scenes/fft_combine.py` (`sharp_min`, then `clicks2`
//! with 31 rows and a 6 dB threshold).
//!
//! The output has 1025 rows, scaled like a plain 2048-point FFT column (a sine
//! of amplitude `a` peaks near `a * 2048 / 4`), so the renderer treats it the
//! same as `compute_stft_columns(.., 2048, ..)`.

use crate::dsp::fft::{hann_window, plan_fft_forward};
use crate::types::SpectrogramColumn;

/// Long window length in samples, and the FFT length of the long size.
pub const LONG: usize = 2048;
/// Rows in each output column.
pub const ROWS: usize = LONG / 2 + 1;

/// Rows in the click rule's frequency mean (centred on the cell).
const CLICK_SPAN_ROWS: usize = 31;
/// Short windows covered by the click rule's time mean.
const CLICK_SPAN_WINDOWS: usize = 8;
/// Fewest and most columns in the click rule's time mean.
const CLICK_SPAN_MIN: usize = 9;
const CLICK_SPAN_MAX: usize = 255;
/// dB above the row's surroundings at which the short size is half shown.
const CLICK_OVER_DB: f32 = 6.0;
/// Beyond this distance from `CLICK_OVER_DB` the sigmoid is within 1e-3 of 0
/// or 1 (`ln(999)`), and the blend takes one side as it is. That moves a cell
/// by at most 0.1 dB where the two sizes are 100 dB apart.
const SIGMOID_CUT: f32 = 6.906_755;
/// A dot is raised to this fraction of its neighbourhood mean.
const DIP_FILL: f32 = 0.5;
/// Added to power before taking logs.
const EPS: f32 = 1e-9;
/// The short size's FFT is this many times its window, zero-padded.
const SHORT_PAD: usize = 2;

/// The short window for an output hop: 512 at hop 128 and above, 256 at hop
/// 32, 128 at hop 8, 64 at hop 2 and below. Callers that resample the audio
/// for display pass the level's hop before resampling, so the picture keeps
/// its character.
pub fn short_size_for_hop(hop: usize) -> usize {
    match hop {
        h if h >= 128 => 512,
        h if h >= 32 => 256,
        h if h >= 8 => 128,
        _ => 64,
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
/// to 255. 31 at hop 128 with a 512 window.
pub fn click_span_cols(short: usize, hop: usize) -> usize {
    let n = (CLICK_SPAN_WINDOWS * short / hop.max(1)).max(1);
    let odd = if n % 2 == 0 { n - 1 } else { n };
    odd.clamp(CLICK_SPAN_MIN, CLICK_SPAN_MAX)
}

/// Columns a caller should compute on each side of the columns it shows, so
/// the click rule's time mean sees the same neighbours in every tile: half
/// the span, plus one spare.
pub fn margin_cols(short: usize, hop: usize) -> usize {
    click_span_cols(short, hop) / 2 + 1
}

/// Number of whole 2048-sample frames a slice of `len` samples holds at `hop`.
pub fn total_columns(len: usize, hop: usize) -> usize {
    if len < LONG || hop == 0 {
        0
    } else {
        (len - LONG) / hop + 1
    }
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
fn fast_db(x: f32) -> f32 {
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
fn fast_exp2(x: f32) -> f32 {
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

struct Frame {
    /// Short-size power on the 1025 rows, amplitude-normalised:
    /// `(|X| / (short/4))^2`.
    pa: Vec<f32>,
    /// 2048 power, amplitude-normalised: `(|X| / (2048/4))^2`.
    pb: Vec<f32>,
    /// `10 log10(power + EPS)` of the short size on its own bins. The click
    /// rule's sums use these and spread the result over the rows.
    a_db: Vec<f32>,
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

/// Compute two-size columns `[col_start, col_start + col_count)` of `samples`.
///
/// Column `k` uses `samples[k * hop .. k * hop + 2048]` for the 2048 window,
/// the same frame positions as `compute_stft_columns(samples, sample_rate,
/// 2048, hop, ..)`. The `short` window (a power of two up to 1024, normally
/// [`short_size_for_hop`]) is centred on the same sample; when `hop` is more
/// than a quarter of `short`, several short frames [`short_sub_hop`] apart and
/// centred on that sample are taken, all inside the 2048 window, and the
/// brightest is kept for each row.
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
    let hop = hop.max(1);
    let short = short.clamp(8, LONG / SHORT_PAD).next_power_of_two();
    let total = total_columns(samples.len(), hop);
    let end = (col_start + col_count).min(total);
    if col_start >= end {
        return vec![];
    }
    let span = click_span_cols(short, hop);
    let half_t = span / 2;
    let half_f = CLICK_SPAN_ROWS / 2;
    // Columns kept in memory at once: the time mean plus one on each side.
    let ring_len = span + 3;
    // Columns computed: the requested ones plus the time mean's reach.
    let k0 = col_start.saturating_sub(half_t);
    let k1 = (end + half_t).min(total);

    let fft_long = plan_fft_forward(LONG);
    let win_long = hann_window(LONG);
    let mut in_long = fft_long.make_input_vec();
    let mut spec_long = fft_long.make_output_vec();
    let mut scratch_long = fft_long.make_scratch_vec();
    let norm_b = 1.0 / (LONG as f32 / 4.0).powi(2);

    let short_fft_len = short * SHORT_PAD;
    let fft_short = plan_fft_forward(short_fft_len);
    let win_short = hann_window(short);
    let mut in_short = fft_short.make_input_vec();
    let mut spec_short = fft_short.make_output_vec();
    let mut scratch_short = fft_short.make_scratch_vec();
    let norm_a = 1.0 / (short as f32 / 4.0).powi(2);
    // Power of the short size on its own bins, brightest sub-frame kept.
    let n_bins = short_fft_len / 2 + 1;
    let mut short_bins = vec![0.0f32; n_bins];
    // Output rows per short bin.
    let rows_per_bin = LONG / short_fft_len;
    let interp: Vec<f32> = (0..rows_per_bin)
        .map(|j| j as f32 / rows_per_bin as f32)
        .collect();

    let sub = short_sub_hop(hop, short);
    let n_sub = hop / sub;
    // Offsets of the sub-frames' starts from the column's start, centred on
    // the 2048 window's centre and kept inside it.
    let centre_start = (LONG - short) as isize / 2;
    let spread = ((n_sub - 1) * sub) as isize;
    let sub_starts: Vec<usize> = (0..n_sub)
        .map(|j| {
            (centre_start - spread / 2 + (j * sub) as isize).clamp(0, (LONG - short) as isize)
                as usize
        })
        .collect();

    let mut compute = |k: usize, f: &mut Frame| {
        let pos = k * hop;
        let frame = &samples[pos..pos + LONG];
        // realfft uses the input as scratch, so it is refilled every time.
        for ((inp, &s), &w) in in_long.iter_mut().zip(frame).zip(&win_long) {
            *inp = s * w;
        }
        fft_long
            .process_with_scratch(&mut in_long, &mut spec_long, &mut scratch_long)
            .expect("FFT failed");
        for (p, c) in f.pb.iter_mut().zip(&spec_long) {
            *p = c.norm_sqr() * norm_b;
        }

        for (j, &off) in sub_starts.iter().enumerate() {
            for ((inp, &s), &w) in in_short
                .iter_mut()
                .zip(&frame[off..off + short])
                .zip(&win_short)
            {
                *inp = s * w;
            }
            in_short[short..].fill(0.0);
            fft_short
                .process_with_scratch(&mut in_short, &mut spec_short, &mut scratch_short)
                .expect("FFT failed");
            if j == 0 {
                for (p, c) in short_bins.iter_mut().zip(&spec_short) {
                    *p = c.norm_sqr() * norm_a;
                }
            } else {
                for (p, c) in short_bins.iter_mut().zip(&spec_short) {
                    *p = p.max(c.norm_sqr() * norm_a);
                }
            }
        }

        // Spread the short bins over the 1025 rows, linear in power.
        spread_bins(&short_bins, &interp, &mut f.pa);
        for (a, &p) in f.a_db.iter_mut().zip(&short_bins) {
            *a = fast_db(p + EPS);
        }
    };

    let mut ring: Vec<Frame> = (0..ring_len)
        .map(|_| Frame {
            pa: vec![0.0; ROWS],
            pb: vec![0.0; ROWS],
            a_db: vec![0.0; n_bins],
        })
        .collect();

    // Running sum of a_db over the columns [lo, next).
    let mut sum_a = vec![0.0f64; n_bins];
    let mut lo = k0;
    let mut next = k0;

    // The 3-row and 31-row means hold fewer rows at the ends.
    let fb_fill: Vec<f32> = (0..ROWS)
        .map(|r| {
            let n = 1 + (r > 0) as usize + (r + 1 < ROWS) as usize;
            DIP_FILL / n as f32
        })
        .collect();
    let ex_scale: Vec<f32> = (0..ROWS)
        .map(|r| 1.0 / ((r + half_f + 1).min(ROWS) - r.saturating_sub(half_f)) as f32)
        .collect();
    let no_column = vec![0.0f32; ROWS];
    let mut d_bins = vec![0.0f32; n_bins];
    let mut d_prefix = vec![0.0f32; ROWS + 1];
    let mut base_rows = vec![0.0f32; ROWS];
    let mut x_rows = vec![0.0f32; ROWS];
    // Rows to blend, listed in order; one spare for the unconditional write.
    let mut band = vec![0u16; ROWS + 1];
    let out_scale = LONG as f32 / 4.0;

    let mut out = Vec::with_capacity(end - col_start);
    for c in col_start..end {
        let want_next = (c + half_t + 1).min(k1);
        while next < want_next {
            let slot = next % ring_len;
            compute(next, &mut ring[slot]);
            for (s, &a) in sum_a.iter_mut().zip(&ring[slot].a_db) {
                *s += a as f64;
            }
            next += 1;
        }
        let want_lo = c.saturating_sub(half_t).max(k0);
        while lo < want_lo {
            let slot = lo % ring_len;
            for (s, &a) in sum_a.iter_mut().zip(&ring[slot].a_db) {
                *s -= a as f64;
            }
            lo += 1;
        }
        let inv_n_time = 1.0 / (next - lo) as f64;

        let cur = &ring[c % ring_len];
        let prev = (c > 0).then(|| &ring[(c - 1) % ring_len]);
        let after = (c + 1 < k1).then(|| &ring[(c + 1) % ring_len]);
        let n_side = 1.0 + prev.is_some() as u8 as f32 + after.is_some() as u8 as f32;
        let side_fill = DIP_FILL / n_side;
        // A missing neighbour adds nothing to the sum.
        let prev_pa = &prev.map_or(&no_column, |p| &p.pa)[..ROWS];
        let after_pa = &after.map_or(&no_column, |n| &n.pa)[..ROWS];
        let pa = &cur.pa[..ROWS];
        let pb = &cur.pb[..ROWS];

        // Step 3, first part: how much brighter the short size is than its
        // row over the time span, on its own bins, then spread over the rows.
        for ((d, &a), &s) in d_bins.iter_mut().zip(&cur.a_db).zip(&sum_a) {
            *d = a - (s * inv_n_time) as f32;
        }
        let mut acc = 0.0f32;
        for (pair, out) in d_bins
            .windows(2)
            .zip(d_prefix[1..].chunks_exact_mut(rows_per_bin))
        {
            let (d0, dd) = (pair[0], pair[1] - pair[0]);
            for (p, &t) in out.iter_mut().zip(&interp) {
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

        // Power of each output cell, built in `magnitudes` and turned into
        // magnitudes at the end.
        let mut magnitudes = vec![0.0f32; ROWS];
        let mags = &mut magnitudes[..ROWS];
        let bases = &mut base_rows[..ROWS];
        let xs = &x_rows[..ROWS];
        let fb_fill = &fb_fill[..ROWS];
        let mut n_band = 0;
        for r in 0..ROWS {
            // Steps 1 and 2: raise the dots of each size, keep the lower.
            let a = pa[r];
            let fa = a.max(side_fill * (prev_pa[r] + a + after_pa[r]));
            let b = pb[r];
            let mut sb = b;
            if r > 0 {
                sb += pb[r - 1];
            }
            if r + 1 < ROWS {
                sb += pb[r + 1];
            }
            let base = fa.min(b.max(fb_fill[r] * sb));
            bases[r] = base;
            // Far from the threshold (`SIGMOID_CUT`) one side is taken as it is;
            // where both sides are equal the blend changes nothing. Other
            // cells are listed and blended in the next loop, so this one has
            // no branch on them to mispredict.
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
            let ratio = fast_log2((pa[r] + EPS) / b);
            mags[r] = b * fast_exp2(w * ratio) - EPS;
        }
        for m in magnitudes.iter_mut() {
            *m = m.max(0.0).sqrt() * out_scale;
        }
        out.push(SpectrogramColumn {
            magnitudes,
            time_offset: (c * hop) as f64 / sample_rate as f64,
        });
    }
    out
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
            [8192, 2048, 512, 128, 32, 8, 2, 1].map(short_size_for_hop),
            [512, 512, 512, 512, 256, 128, 64, 64]
        );
        assert_eq!(click_span_cols(512, 128), 31);
        assert_eq!(click_span_cols(512, 512), 9);
        assert_eq!(click_span_cols(256, 32), 63);
        assert_eq!(click_span_cols(128, 8), 127);
        assert_eq!(click_span_cols(64, 2), 255);
        assert_eq!(click_span_cols(64, 1), 255);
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
        for hop in [512, 128, 8] {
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
        let margin = margin_cols(short, hop);
        let len = LONG + hop * (3 * tile + 20);
        let x = busy_signal(len);
        let whole = two_size(&x, hop, 0, 3 * tile);
        let mut parts = Vec::new();
        for t in 0..3 {
            let first = t * tile;
            let pre = first.min(margin);
            let start = (first - pre) * hop;
            let stop = ((first + tile + margin) * hop + LONG).min(len);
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

    #[test]
    fn tile_slices_with_margins_match_the_whole() {
        assert_tiles_match_whole(64, 60);
    }

    #[test]
    fn tile_slices_with_margins_match_the_whole_at_hop_8() {
        assert_tiles_match_whole(8, 300);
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
}
