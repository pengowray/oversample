//! Display columns line up with the time axis: a single-sample click at
//! sample `t` is brightest in column `t / hop`, whatever the FFT size, the
//! hop and where the click is in the recording. Before the windows were
//! centred, a click was drawn half a window early.
//!
//! The tile tests run the same steps as `schedule_tile_lod` in the app's
//! `src/canvas/tile_cache.rs` (a `DelayedRead`, display resampling, then the
//! frame functions), without the async read and the XForm transform.

use oversample_core::dsp::column_pool::pool_columns;
use oversample_core::dsp::fft::{
    centre_lead, centre_lead_resampled, compute_centred_stft_columns, compute_stft_columns,
    stft_column_count, DelayedRead,
};
use oversample_core::dsp::filters::{decimate, decimated_rate};
use oversample_core::dsp::two_size::{
    compute_centred_two_size_columns, compute_two_size_columns, margin_cols, settled_columns,
    short_size_for_hop, total_columns, LONG,
};
use oversample_core::types::SpectrogramColumn;

const SR: u32 = 384_000;
const TILE_COLS: usize = 256;

fn click(len: usize, at: usize) -> Vec<f32> {
    let mut x = vec![0.0f32; len];
    x[at] = 1.0;
    x
}

fn peak(c: &SpectrogramColumn) -> f32 {
    c.magnitudes.iter().cloned().fold(0.0, f32::max)
}

/// Index of the brightest column.
fn brightest(cols: &[SpectrogramColumn]) -> usize {
    let mut best = 0;
    for (i, c) in cols.iter().enumerate() {
        if peak(c) > peak(&cols[best]) {
            best = i;
        }
    }
    best
}

/// Brightness-weighted mean of the column centres, in samples
/// (`first_col` is the column `cols[0]` is).
fn centroid(cols: &[SpectrogramColumn], first_col: usize, hop: usize) -> f64 {
    let (mut sum, mut w) = (0.0f64, 0.0f64);
    for (i, c) in cols.iter().enumerate() {
        let p = peak(c) as f64;
        let p = p * p;
        sum += p * (((first_col + i) * hop) as f64 + (hop as f64 - 1.0) / 2.0);
        w += p;
    }
    sum / w
}

/// How far from a column's middle a click can be and still be in that
/// column and in its window where the window is not 0: the column's ends
/// when the window is longer than the hop, else one sample inside the
/// window's ends.
fn edge_reach(window: usize, hop: usize) -> usize {
    if hop < window {
        hop / 2
    } else {
        window / 2 - 1
    }
}

/// Clicks to try for a recording of `len` samples: in column 0 (inside the
/// first half window where the window is longer than the hop), two in the
/// middle (the first and last sample a column's window covers best), and two
/// in the last column. Each is inside its own column's window.
fn click_places(len: usize, window: usize, hop: usize) -> Vec<usize> {
    let total = stft_column_count(len, window, hop);
    let half = edge_reach(window, hop);
    let in_col = |c: usize| [c * hop + hop / 2 - half, c * hop + hop / 2 + half - 1];
    let mut out = vec![hop / 2 - half.min(hop / 2).min(window / 4)];
    out.extend(in_col(total / 2));
    out.extend(in_col(total - 1));
    out.retain(|&t| t < len);
    out
}

#[test]
fn plain_fft_click_is_in_its_own_column() {
    for fft in [256usize, 2048] {
        for hop in [512usize, 128, 8, 2] {
            let len = fft + hop * 40 + 37;
            for t in click_places(len, fft, hop) {
                let x = click(len, t);
                let cols = compute_centred_stft_columns(&x, SR, fft, hop, 0, usize::MAX);
                assert_eq!(cols.len(), stft_column_count(len, fft, hop));
                assert_eq!(
                    brightest(&cols),
                    t / hop,
                    "fft {fft}, hop {hop}, click at {t}"
                );
                // As many columns as frames starting at c * hop.
                let old = compute_stft_columns(&x, SR, fft, hop, 0, usize::MAX);
                assert_eq!(old.len(), cols.len());
            }
        }
    }
}

#[test]
fn dual_fft_click_is_in_its_own_column() {
    for hop in [512usize, 128, 8, 2] {
        let short = short_size_for_hop(hop);
        let len = LONG + hop * 300 + 37;
        for t in click_places(len, LONG, hop) {
            let x = click(len, t);
            let n = total_columns(len, hop);
            let cols = compute_centred_two_size_columns(&x, SR, hop, short, 0, n);
            assert_eq!(cols.len(), n);
            // Zoomed in, close neighbours differ by less than the combining
            // step's rounding, so the brightest column may be the next one.
            // The old error was 1024 - hop / 2 samples.
            let b = brightest(&cols);
            assert!(
                b.abs_diff(t / hop) <= usize::from(hop < 128),
                "hop {hop}, click at {t}: brightest column {b}"
            );
            // The centre of the columns within 6 dB of the brightest, where
            // they are not cut off by the start of the recording.
            let top = peak(&cols[b]);
            let lo = (0..=b)
                .rev()
                .take_while(|&i| peak(&cols[i]) >= top / 2.0)
                .last()
                .unwrap();
            let hi = (b..n)
                .take_while(|&i| peak(&cols[i]) >= top / 2.0)
                .last()
                .unwrap();
            if lo > 0 && hi + 1 < n {
                let c = centroid(&cols[lo..=hi], lo, hop);
                assert!(
                    (c - t as f64).abs() <= hop as f64,
                    "hop {hop}, click at {t}: centre {c:.1}"
                );
            }
        }
    }
}

#[test]
fn dual_fft_short_window_is_centred_in_the_long_one() {
    // A click at the middle of a column, with the short window's response
    // only: two-size columns asked for one at a time match the plain short
    // size centred on the same column.
    let hop = 128;
    let short = short_size_for_hop(hop);
    let len = LONG + hop * 100;
    let t = 50 * hop + hop / 2;
    let x = click(len, t);
    let dual = compute_centred_two_size_columns(&x, SR, hop, short, 40, 20);
    let plain = compute_centred_stft_columns(&x, SR, short, hop, 40, 20);
    assert_eq!(brightest(&dual), brightest(&plain));
    assert_eq!(40 + brightest(&dual), 50);
}

#[test]
fn centred_dual_columns_match_one_call_over_the_delayed_recording() {
    // compute_centred_two_size_columns copies only what the columns read;
    // the result must be the same as frames of the whole delayed recording.
    for hop in [512usize, 32] {
        let len = LONG + hop * 200 + 11;
        let x: Vec<f32> = (0..len)
            .map(|i| ((i * 7919) % 1000) as f32 / 1000.0 - 0.5)
            .collect();
        let lead = centre_lead(LONG, hop);
        let delayed = oversample_core::dsp::fft::delayed_copy(&x, lead, 0, len);
        let n = total_columns(len, hop);
        let whole = compute_two_size_columns(&delayed, SR, hop, short_size_for_hop(hop), 0, n);
        for (first, count) in [(0, 30), (77, 40), (n - 25, 25)] {
            let part = compute_centred_two_size_columns(
                &x,
                SR,
                hop,
                short_size_for_hop(hop),
                first,
                count,
            );
            for (a, b) in whole[first..first + count].iter().zip(&part) {
                for (&ma, &mb) in a.magnitudes.iter().zip(&b.magnitudes) {
                    assert!((ma - mb).abs() <= 1e-4 * ma.abs().max(1e-6), "{ma} vs {mb}");
                }
            }
        }
    }
}

/// The live view's way with centred Dual FFT columns: samples arrive in
/// pieces, the oldest are dropped a whole number of hops at a time, and the
/// settled columns of the samples held are computed after each piece.
#[test]
fn centred_dual_columns_computed_as_samples_arrive_match_the_whole() {
    for hop in [256usize, 128, 32] {
        let short = short_size_for_hop(hop);
        let margin = margin_cols(short, hop);
        let len = LONG + hop * 500;
        let x: Vec<f32> = (0..len)
            .map(|i| ((i * 104_729) % 977) as f32 / 977.0 - 0.5)
            .collect();
        let whole =
            compute_centred_two_size_columns(&x, SR, hop, short, 0, total_columns(len, hop));
        let (mut dropped, mut received, mut done) = (0usize, 0usize, 0usize);
        let mut streamed = Vec::new();
        let mut piece = 1usize;
        while received < len {
            piece = (piece * 7 + 3) % (9 * hop) + 1;
            received = (received + piece).min(len);
            let held = &x[dropped..received];
            let first = done - dropped / hop;
            let settled = settled_columns(held.len(), hop, short);
            if settled > first {
                streamed.extend(compute_centred_two_size_columns(
                    held,
                    SR,
                    hop,
                    short,
                    first,
                    settled - first,
                ));
                done = dropped / hop + settled;
            }
            // The live buffer keeps seconds of audio: far more than half a
            // 2048 window plus the margin before the next column.
            let keep_from = done.saturating_sub(margin + 40 + LONG / hop);
            if keep_from > dropped / hop {
                dropped = keep_from * hop;
            }
        }
        let held = &x[dropped..received];
        let first = done - dropped / hop;
        streamed.extend(compute_centred_two_size_columns(
            held,
            SR,
            hop,
            short,
            first,
            total_columns(held.len(), hop) - first,
        ));
        assert_eq!(whole.len(), streamed.len(), "hop {hop}");
        for (i, (a, b)) in whole.iter().zip(&streamed).enumerate() {
            for (&ma, &mb) in a.magnitudes.iter().zip(&b.magnitudes) {
                assert!(
                    (ma - mb).abs() <= 1e-4 * ma.abs().max(1e-6),
                    "hop {hop}, column {i}: {ma} vs {mb}"
                );
            }
        }
    }
}

/// How a tile is made in `schedule_tile_lod`.
#[derive(Clone, Copy)]
enum TileFft {
    Plain(usize),
    Dual,
}

/// Columns of tile `tile` at a level with hop `config_hop`, display
/// resampling by `m` (1 for none), read with XForm's padding and 256-sample
/// alignment when `xform_pad`. Coarse levels (hop over 512) compute at hop
/// 512 and pool, as the app does.
fn tile_columns(
    x: &[f32],
    fft: TileFft,
    config_hop: usize,
    m: usize,
    tile: usize,
    xform_pad: bool,
) -> Vec<SpectrogramColumn> {
    const BASELINE_HOP: usize = 512;
    let total = x.len();
    let col_start = tile * TILE_COLS;
    let coarse = config_hop > BASELINE_HOP;
    let compute_hop = if coarse { BASELINE_HOP } else { config_hop };
    let h = (compute_hop / m).max(1);
    let step = h * m;
    let (window, pre, post) = match fft {
        TileFft::Plain(n) => (n, 0, 0),
        TileFft::Dual => {
            let margin = margin_cols(short_size_for_hop(compute_hop), h);
            (LONG, margin.min(col_start * config_hop / step), margin)
        }
    };
    let sample_start = col_start * config_hop - pre * step;
    let sample_len = TILE_COLS * config_hop + window * m + (pre + post) * step;
    let lead = centre_lead_resampled(window, h, m);
    let (pad, align) = if xform_pad { (8192, 256) } else { (0, 1) };
    let plan = DelayedRead::new(sample_start, sample_len, lead, total, pad, 0, align);
    let (first, n) = plan.source_range();
    let read = &x[first as usize..first as usize + n];
    let buf = plan.assemble(read);
    let samples = plan.extract(&buf);
    let (samples, rate) = if m > 1 {
        let target = SR / m as u32;
        (decimate(&samples, SR, target), decimated_rate(SR, target))
    } else {
        (samples, SR)
    };
    let oversample = config_hop / compute_hop;
    let count = TILE_COLS * oversample;
    let dense = match fft {
        TileFft::Plain(n) => compute_stft_columns(&samples, rate, n, h, 0, count),
        TileFft::Dual => compute_two_size_columns(
            &samples,
            rate,
            h,
            short_size_for_hop(compute_hop),
            pre,
            count,
        ),
    };
    if coarse {
        pool_columns(&dense, oversample)
    } else {
        dense
    }
}

/// The click's column through the tile path: the tile it falls in, then the
/// brightest column there, counted from the file's start.
fn tile_click_column(
    x: &[f32],
    fft: TileFft,
    config_hop: usize,
    m: usize,
    t: usize,
    xform_pad: bool,
) -> usize {
    let tile = t / config_hop / TILE_COLS;
    let cols = tile_columns(x, fft, config_hop, m, tile, xform_pad);
    tile * TILE_COLS + brightest(&cols)
}

#[test]
fn tile_path_click_is_in_its_own_column() {
    for (fft, config_hop) in [
        (TileFft::Plain(256), 512usize),
        (TileFft::Plain(2048), 512),
        (TileFft::Plain(256), 128),
        (TileFft::Plain(2048), 128),
        (TileFft::Plain(256), 8),
        (TileFft::Plain(2048), 8),
        (TileFft::Plain(256), 2),
        (TileFft::Plain(2048), 2),
        (TileFft::Plain(1024), 8),
        (TileFft::Plain(1024), 2),
        (TileFft::Dual, 512),
        (TileFft::Dual, 128),
        (TileFft::Dual, 8),
        (TileFft::Dual, 2),
        // Coarse levels compute at hop 512 and pool.
        (TileFft::Plain(1024), 2048),
        (TileFft::Dual, 2048),
    ] {
        let window = match fft {
            TileFft::Plain(n) => n,
            TileFft::Dual => LONG,
        };
        let len = 2 * TILE_COLS * config_hop + window + 999;
        let total = stft_column_count(len, window, config_hop);
        let mid = TILE_COLS + 3;
        let half = edge_reach(window, config_hop);
        let mut places = vec![
            // Column 0, inside the first half window.
            config_hop / 2 - half.min(config_hop / 2).min(window / 4),
            // Either end of a column on a tile boundary and inside a tile.
            TILE_COLS * config_hop + config_hop / 2 - half,
            mid * config_hop + config_hop / 2 + half - 1,
            // The last column.
            (total - 1) * config_hop + config_hop / 2 - half,
        ];
        places.retain(|&t| t < len);
        for t in places {
            let x = click(len, t);
            for xform_pad in [false, true] {
                let col = tile_click_column(&x, fft, config_hop, 1, t, xform_pad);
                // Dual FFT zoomed in: the brightest may be the next column
                // (see `dual_fft_click_is_in_its_own_column`).
                let slack = usize::from(matches!(fft, TileFft::Dual) && config_hop < 128);
                assert!(
                    col.abs_diff(t / config_hop) <= slack,
                    "fft {window}, hop {config_hop}, click at {t}, XForm padding {xform_pad}: \
                     column {col}"
                );
            }
        }
    }
}

#[test]
fn tile_path_padding_and_alignment_do_not_change_columns() {
    let config_hop = 128;
    let len = 3 * TILE_COLS * config_hop + 5000;
    let x: Vec<f32> = (0..len)
        .map(|i| ((i * 7919) % 1013) as f32 / 1013.0 - 0.5)
        .collect();
    for fft in [TileFft::Plain(1024), TileFft::Dual] {
        for tile in 0..3 {
            let a = tile_columns(&x, fft, config_hop, 1, tile, false);
            let b = tile_columns(&x, fft, config_hop, 1, tile, true);
            assert_eq!(a.len(), b.len());
            for (ca, cb) in a.iter().zip(&b) {
                assert_eq!(ca.magnitudes, cb.magnitudes);
            }
        }
    }
}

#[test]
fn tile_path_matches_whole_recording_columns() {
    // Without resampling the tile path gives the same columns as one call
    // over the whole recording, so tiles and zoom levels agree.
    let config_hop = 128;
    let len = 3 * TILE_COLS * config_hop + 3000;
    let x: Vec<f32> = (0..len)
        .map(|i| ((i * 104_729) % 991) as f32 / 991.0 - 0.5)
        .collect();
    let fft = 512;
    let whole = compute_centred_stft_columns(&x, SR, fft, config_hop, 0, usize::MAX);
    let mut tiles = Vec::new();
    for tile in 0..whole.len().div_ceil(TILE_COLS) {
        tiles.extend(tile_columns(
            &x,
            TileFft::Plain(fft),
            config_hop,
            1,
            tile,
            false,
        ));
    }
    assert_eq!(whole.len(), tiles.len());
    for (a, b) in whole.iter().zip(&tiles) {
        assert_eq!(a.magnitudes, b.magnitudes);
    }
    let n = total_columns(len, config_hop);
    let whole = compute_centred_two_size_columns(&x, SR, config_hop, 512, 0, n);
    let mut tiles = Vec::new();
    for tile in 0..n.div_ceil(TILE_COLS) {
        tiles.extend(tile_columns(&x, TileFft::Dual, config_hop, 1, tile, false));
    }
    assert_eq!(whole.len(), tiles.len());
    for (a, b) in whole.iter().zip(&tiles) {
        for (&ma, &mb) in a.magnitudes.iter().zip(&b.magnitudes) {
            assert!((ma - mb).abs() <= 1e-4 * ma.abs().max(1e-6));
        }
    }
}

#[test]
fn resampled_tile_path_click_is_in_its_own_column() {
    // Display resampling by 4 (384 kHz shown as 96 kHz). The hops are
    // multiples of 4; the click is at the middle of its column, as the
    // resampling filter delays it by about two resampled samples.
    let m = 4;
    for (fft, config_hop) in [
        (TileFft::Plain(256), 512usize),
        (TileFft::Plain(2048), 512),
        (TileFft::Plain(256), 128),
        (TileFft::Dual, 512),
        (TileFft::Dual, 128),
    ] {
        let window = match fft {
            TileFft::Plain(n) => n,
            TileFft::Dual => LONG,
        };
        let len = 2 * TILE_COLS * config_hop + window * m + 999;
        for col in [0usize, TILE_COLS - 1, TILE_COLS + 40] {
            let t = col * config_hop + config_hop / 2;
            let x = click(len, t);
            for xform_pad in [false, true] {
                assert_eq!(
                    tile_click_column(&x, fft, config_hop, m, t, xform_pad),
                    col,
                    "fft {window}, hop {config_hop}, click at {t}, XForm padding {xform_pad}"
                );
            }
        }
    }
}

#[test]
fn delayed_read_counts_and_zeros() {
    // A read that starts before sample 0 and runs past the end.
    let x: Vec<f32> = (1..=100).map(|v| v as f32).collect();
    let plan = DelayedRead::new(0, 120, 30, x.len(), 0, 0, 1);
    assert_eq!(plan.buf_start, -30);
    assert_eq!(plan.source_range(), (0, 90));
    let (first, n) = plan.source_range();
    let buf = plan.assemble(&x[first as usize..first as usize + n]);
    let out = plan.extract(&buf);
    // The delayed copy keeps the recording's length.
    assert_eq!(out.len(), 100);
    assert!(out[..30].iter().all(|&v| v == 0.0));
    assert_eq!(out[30], 1.0);
    assert_eq!(out[99], 70.0);
    // A negative lead: past the end comes zeros.
    let plan = DelayedRead::new(50, 100, -20, x.len(), 0, 0, 1);
    let (first, n) = plan.source_range();
    let out = plan.extract(&plan.assemble(&x[first as usize..first as usize + n]));
    assert_eq!(out.len(), 50);
    assert_eq!(out[0], 71.0);
    assert_eq!(out[29], 100.0);
    assert!(out[30..].iter().all(|&v| v == 0.0));
    // Alignment rounds the buffer's start down, counting zeros before 0.
    let plan = DelayedRead::new(1000, 10, 300, 5000, 100, 0, 256);
    assert_eq!(plan.buf_start, 512);
    assert_eq!(plan.offset, 188);
    let plan = DelayedRead::new(0, 10, 300, 5000, 100, 0, 256);
    assert_eq!(plan.buf_start, -512);
}
