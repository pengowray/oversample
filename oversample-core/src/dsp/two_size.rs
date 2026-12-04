//! One spectrogram picture made from two FFT sizes, 512 and 2048 (the "Auto"
//! FFT size).
//!
//! A 2048-sample window shows flat tones sharply but smears clicks and steep
//! sweeps along time; a 512-sample window does the opposite. This module
//! computes both for every column, with both windows centred on the same
//! sample, and combines them cell by cell:
//!
//! 1. Each size's black dots are raised: a 512 cell to half the mean of itself
//!    and its left and right neighbours in time, a 2048 cell to half the mean
//!    of itself and the rows above and below. A cell that is already brighter
//!    is left alone.
//! 2. The lower of the two raised values is kept, so a tone takes the 2048's
//!    narrow peak and a click takes the 512's narrow column.
//! 3. Where the 512's column is brighter than the same rows over the 31
//!    columns around it, averaged over 31 rows (a click or a steep sweep), the
//!    512 is shown as it is, blended in by a sigmoid of how much brighter.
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

/// Short window length in samples.
pub const SHORT: usize = 512;
/// Long window length in samples, and the FFT length of both sizes.
pub const LONG: usize = 2048;
/// Rows in each output column.
pub const ROWS: usize = LONG / 2 + 1;
/// Columns a caller should compute on each side of the columns it shows, so
/// the 31-column means see the same neighbours in every tile. The function
/// itself needs 15; 16 leaves one spare.
pub const MARGIN_COLS: usize = 16;

/// Columns in the click rule's time mean (centred on the cell).
const CLICK_SPAN_COLS: usize = 31;
/// Rows in the click rule's frequency mean (centred on the cell).
const CLICK_SPAN_ROWS: usize = 31;
/// dB above the row's surroundings at which the 512 is half shown.
const CLICK_OVER_DB: f32 = 6.0;
/// A dot is raised to this fraction of its neighbourhood mean.
const DIP_FILL: f32 = 0.5;
/// Added to power before taking logs.
const EPS: f32 = 1e-9;
/// Columns kept in memory at once: 31 for the time mean plus one on each side.
const RING: usize = CLICK_SPAN_COLS + 3;

/// Number of whole 2048-sample frames a slice of `len` samples holds at `hop`.
pub fn total_columns(len: usize, hop: usize) -> usize {
    if len < LONG || hop == 0 {
        0
    } else {
        (len - LONG) / hop + 1
    }
}

struct Frame {
    /// 512 power, amplitude-normalised: `(|X| / (512/4))^2`.
    pa: Vec<f32>,
    /// 2048 power, amplitude-normalised: `(|X| / (2048/4))^2`.
    pb: Vec<f32>,
    /// `10 log10(pa + EPS)`.
    a_db: Vec<f32>,
}

/// Compute two-size columns `[col_start, col_start + col_count)` of `samples`.
///
/// Column `k` uses `samples[k * hop .. k * hop + 2048]` for the 2048 window
/// and the middle 512 samples of that span for the 512 window, the same frame
/// positions as `compute_stft_columns(samples, sample_rate, 2048, hop, ..)`.
///
/// Up to 15 columns before and after the range are computed as well, where
/// the slice has them, and dropped. A caller that splits a picture into tiles
/// must give each tile's slice [`MARGIN_COLS`] columns of samples on both
/// sides (where the recording has them) and pass the first shown column as
/// `col_start`, or the tiles will not join.
pub fn compute_two_size_columns(
    samples: &[f32],
    sample_rate: u32,
    hop: usize,
    col_start: usize,
    col_count: usize,
) -> Vec<SpectrogramColumn> {
    let hop = hop.max(1);
    let total = total_columns(samples.len(), hop);
    let end = (col_start + col_count).min(total);
    if col_start >= end {
        return vec![];
    }
    let half_t = CLICK_SPAN_COLS / 2;
    let half_f = CLICK_SPAN_ROWS / 2;
    // Columns computed: the requested ones plus the time mean's reach.
    let k0 = col_start.saturating_sub(half_t);
    let k1 = (end + half_t).min(total);

    let fft = plan_fft_forward(LONG);
    let win_long = hann_window(LONG);
    let win_short = hann_window(SHORT);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let mut scratch = fft.make_scratch_vec();
    let short_off = (LONG - SHORT) / 2;
    let norm_a = 1.0 / (SHORT as f32 / 4.0).powi(2);
    let norm_b = 1.0 / (LONG as f32 / 4.0).powi(2);

    let mut compute = |k: usize, f: &mut Frame| {
        let pos = k * hop;
        let frame = &samples[pos..pos + LONG];
        // realfft uses `input` as scratch, so it is refilled every time.
        for ((inp, &s), &w) in input.iter_mut().zip(frame).zip(&win_long) {
            *inp = s * w;
        }
        fft.process_with_scratch(&mut input, &mut spectrum, &mut scratch)
            .expect("FFT failed");
        for (p, c) in f.pb.iter_mut().zip(&spectrum) {
            *p = c.norm_sqr() * norm_b;
        }
        input.fill(0.0);
        for ((inp, &s), &w) in input[short_off..short_off + SHORT]
            .iter_mut()
            .zip(&frame[short_off..short_off + SHORT])
            .zip(&win_short)
        {
            *inp = s * w;
        }
        fft.process_with_scratch(&mut input, &mut spectrum, &mut scratch)
            .expect("FFT failed");
        for ((p, a), c) in f.pa.iter_mut().zip(f.a_db.iter_mut()).zip(&spectrum) {
            *p = c.norm_sqr() * norm_a;
            *a = 10.0 * (*p + EPS).log10();
        }
    };

    let mut ring: Vec<Frame> = (0..RING)
        .map(|_| Frame {
            pa: vec![0.0; ROWS],
            pb: vec![0.0; ROWS],
            a_db: vec![0.0; ROWS],
        })
        .collect();

    // Running sum of a_db over the columns [lo, next).
    let mut sum_a = vec![0.0f64; ROWS];
    let mut lo = k0;
    let mut next = k0;

    let mut d_prefix = vec![0.0f64; ROWS + 1];
    let mut base = vec![0.0f32; ROWS];
    let out_scale = LONG as f32 / 4.0;
    let ln10_over_10 = std::f32::consts::LN_10 / 10.0;

    let mut out = Vec::with_capacity(end - col_start);
    for c in col_start..end {
        let want_next = (c + half_t + 1).min(k1);
        while next < want_next {
            let slot = next % RING;
            compute(next, &mut ring[slot]);
            for (s, &a) in sum_a.iter_mut().zip(&ring[slot].a_db) {
                *s += a as f64;
            }
            next += 1;
        }
        let want_lo = c.saturating_sub(half_t).max(k0);
        while lo < want_lo {
            let slot = lo % RING;
            for (s, &a) in sum_a.iter_mut().zip(&ring[slot].a_db) {
                *s -= a as f64;
            }
            lo += 1;
        }
        let n_time = (next - lo) as f64;

        let cur = &ring[c % RING];
        let prev = (c > 0).then(|| &ring[(c - 1) % RING]);
        let after = (c + 1 < k1).then(|| &ring[(c + 1) % RING]);
        let n_side = 1.0 + prev.is_some() as u8 as f32 + after.is_some() as u8 as f32;

        // Steps 1 and 2: raise the dots of each size, keep the lower.
        for r in 0..ROWS {
            let pa = cur.pa[r];
            let mut sa = pa;
            if let Some(p) = prev {
                sa += p.pa[r];
            }
            if let Some(n) = after {
                sa += n.pa[r];
            }
            let fa = pa.max(DIP_FILL * sa / n_side);

            let pb = cur.pb[r];
            let lo_r = r.saturating_sub(1);
            let hi_r = (r + 1).min(ROWS - 1);
            let sb: f32 = cur.pb[lo_r..=hi_r].iter().sum();
            let fb = pb.max(DIP_FILL * sb / (hi_r - lo_r + 1) as f32);
            base[r] = fa.min(fb);
        }

        // Step 3: how much brighter the 512 is than its row over 31 columns,
        // averaged over 31 rows.
        d_prefix[0] = 0.0;
        for r in 0..ROWS {
            let d = cur.a_db[r] as f64 - sum_a[r] / n_time;
            d_prefix[r + 1] = d_prefix[r] + d;
        }

        let mut magnitudes = Vec::with_capacity(ROWS);
        for r in 0..ROWS {
            let r_lo = r.saturating_sub(half_f);
            let r_hi = (r + half_f + 1).min(ROWS);
            let ex = ((d_prefix[r_hi] - d_prefix[r_lo]) / (r_hi - r_lo) as f64) as f32;
            let w = 1.0 / (1.0 + (-(ex - CLICK_OVER_DB)).exp());
            let b = base[r];
            // Blending in dB is a weighted geometric mean of the powers. Near
            // w = 0 or 1 the blend is within 0.01 dB of one side, so the logs
            // are skipped.
            let p = if w < 1e-4 {
                b
            } else if w > 1.0 - 1e-4 {
                cur.pa[r]
            } else {
                let ln_a = cur.a_db[r] * ln10_over_10;
                let ln_b = (b + EPS).ln();
                (w * ln_a + (1.0 - w) * ln_b).exp() - EPS
            };
            magnitudes.push(p.max(0.0).sqrt() * out_scale);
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
    fn steady_tone_is_as_narrow_as_plain_2048() {
        let hop = 128;
        let len = LONG + hop * 80;
        let mut x = noise(len, 1e-4, 1);
        for (i, s) in x.iter_mut().enumerate() {
            *s += 0.5 * (2.0 * std::f32::consts::PI * 6010.0 * i as f32 / SR as f32).sin();
        }
        let auto = compute_two_size_columns(&x, SR, hop, 30, 20);
        let plain_long = compute_stft_columns(&x, SR, LONG, hop, 30, 20);
        let plain_short = compute_stft_columns(&x, SR, SHORT, hop, 30, 20);
        for i in [0, 10, 19] {
            let wa = peak_width_hz(&auto[i], LONG, 20.0);
            let wl = peak_width_hz(&plain_long[i], LONG, 20.0);
            let ws = peak_width_hz(&plain_short[i], SHORT, 20.0);
            assert!(
                wa <= wl * 1.25 + SR as f32 / LONG as f32,
                "auto {wa} Hz, 2048 {wl} Hz"
            );
            assert!(wa < ws, "auto {wa} Hz, 512 {ws} Hz");
            let pa = auto[i].magnitudes.iter().cloned().fold(0.0, f32::max);
            let pl = plain_long[i].magnitudes.iter().cloned().fold(0.0, f32::max);
            assert!(
                (db(pa, LONG) - db(pl, LONG)).abs() < 1.0,
                "auto peak {} dB, 2048 peak {} dB",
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
        // Centre of auto column 40, and of plain-512 column 46.
        let click_at = 40 * hop + LONG / 2;
        x[click_at] += 1.0;
        let auto = compute_two_size_columns(&x, SR, hop, 20, 40);
        let short = compute_stft_columns(&x, SR, SHORT, hop, 26, 40);
        assert_eq!((click_at - SHORT / 2) / hop, 46);

        let col_peak =
            |c: &SpectrogramColumn, n| db(c.magnitudes.iter().cloned().fold(0.0, f32::max), n);
        let a_peak = col_peak(&auto[20], LONG);
        let s_peak = col_peak(&short[20], SHORT);
        assert!(
            (a_peak - s_peak).abs() <= 3.0,
            "auto {a_peak} dB, 512 {s_peak} dB"
        );

        // Columns within 10 dB of the click, at 12 kHz.
        let row_a = ROWS / 2;
        let row_s = SHORT / 4;
        let width = |cols: &[SpectrogramColumn], row: usize, n: usize| {
            let lv: Vec<f32> = cols.iter().map(|c| db(c.magnitudes[row], n)).collect();
            let top = lv.iter().cloned().fold(f32::MIN, f32::max);
            lv.iter().filter(|&&v| v >= top - 10.0).count()
        };
        let wa = width(&auto, row_a, LONG);
        let ws = width(&short, row_s, SHORT);
        assert!(wa <= ws, "auto {wa} columns, 512 {ws} columns");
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
        let hop = 128;
        let len = LONG + hop * 140;
        let x = busy_signal(len);
        for (start, split, end) in [(10, 50, 90), (0, 40, 80), (60, 100, 141)] {
            let whole = compute_two_size_columns(&x, SR, hop, start, end - start);
            let mut parts = compute_two_size_columns(&x, SR, hop, start, split - start);
            parts.extend(compute_two_size_columns(&x, SR, hop, split, end - split));
            assert_same(&whole, &parts);
        }
    }

    #[test]
    fn tile_slices_with_margins_match_the_whole() {
        // The tile path reads its own slice of samples: MARGIN_COLS columns
        // before and after, then asks for the middle.
        let hop = 64;
        let len = LONG + hop * 200;
        let x = busy_signal(len);
        let whole = compute_two_size_columns(&x, SR, hop, 0, 180);
        let tile = 60;
        let mut parts = Vec::new();
        for t in 0..3 {
            let first = t * tile;
            let pre = first.min(MARGIN_COLS);
            let start = (first - pre) * hop;
            let stop = ((first + tile + MARGIN_COLS) * hop + LONG).min(len);
            parts.extend(compute_two_size_columns(
                &x[start..stop],
                SR,
                hop,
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
    fn silence_stays_black_and_short_input_is_empty() {
        let x = vec![0.0f32; LONG + 10 * 128];
        let cols = compute_two_size_columns(&x, SR, 128, 0, 11);
        assert_eq!(cols.len(), 11);
        // Below -110 dB against a full-scale sine.
        assert!(cols
            .iter()
            .all(|c| c.magnitudes.iter().all(|&m| m < 1.6e-3)));
        assert!(compute_two_size_columns(&x[..LONG - 1], SR, 128, 0, 4).is_empty());
        assert!(compute_two_size_columns(&x, SR, 128, 11, 4).is_empty());
    }

    /// Time per tile against a plain 2048 tile.
    /// `cargo test -p oversample-core --release two_size_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn two_size_timing() {
        // 4096 columns at hop 512 is one LOD 0 tile (256 columns, each
        // pooled from 16).
        for (hop, cols) in [(512usize, 256usize), (128, 256), (8, 256), (512, 4096)] {
            let len = LONG + hop * (cols + 2 * MARGIN_COLS);
            let x = busy_signal(len);
            let reps = 5;
            let t0 = std::time::Instant::now();
            for _ in 0..reps {
                std::hint::black_box(compute_stft_columns(&x, SR, LONG, hop, MARGIN_COLS, cols));
            }
            let plain = t0.elapsed().as_secs_f64() * 1000.0 / reps as f64;
            let t0 = std::time::Instant::now();
            for _ in 0..reps {
                std::hint::black_box(compute_two_size_columns(&x, SR, hop, MARGIN_COLS, cols));
            }
            let auto = t0.elapsed().as_secs_f64() * 1000.0 / reps as f64;
            println!(
                "hop {hop}: plain 2048 {plain:.2} ms, two sizes {auto:.2} ms per {cols}-column tile ({:.2}x)",
                auto / plain
            );
        }
    }

    /// How bright a click stays as it moves across one hop, against plain
    /// 2048 and plain 512 at the same hop.
    /// `cargo test -p oversample-core --release two_size_click_sweep -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn two_size_click_sweep() {
        for hop in [512usize, 128, 32, 8] {
            let mut worst_vs_long = f32::MAX;
            let mut worst_vs_short = f32::MAX;
            let mut by_offset = Vec::new();
            let steps = 16;
            for s in 0..steps {
                let off = s * hop / steps;
                let len = LONG + hop * 120;
                let mut x = noise(len, 1e-4, 5);
                let click_at = 60 * hop + LONG / 2 + off;
                x[click_at] += 1.0;
                let peak = |cols: &[SpectrogramColumn], n: usize| {
                    cols.iter()
                        .map(|c| db(c.magnitudes[c.magnitudes.len() / 2], n))
                        .fold(f32::MIN, f32::max)
                };
                let auto = peak(&compute_two_size_columns(&x, SR, hop, 40, 40), LONG);
                let long = peak(&compute_stft_columns(&x, SR, LONG, hop, 40, 40), LONG);
                // Plain 512 frames start 768 samples later for the same centre.
                let short_first = 40 + (LONG - SHORT) / 2 / hop;
                let short = peak(
                    &compute_stft_columns(&x, SR, SHORT, hop, short_first, 40),
                    SHORT,
                );
                by_offset.push(format!("{off}:{:+.0}", auto - long));
                worst_vs_long = worst_vs_long.min(auto - long);
                worst_vs_short = worst_vs_short.min(auto - short);
            }
            println!(
                "hop {hop}: brightest click column at 12 kHz, worst over click positions: {worst_vs_long:+.1} dB against plain 2048, {worst_vs_short:+.1} dB against plain 512"
            );
            println!(
                "  against plain 2048 by click offset (samples:dB): {}",
                by_offset.join(" ")
            );
        }
    }
}
