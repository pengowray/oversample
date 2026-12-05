//! Display columns line up with the time axis: a single-sample click at
//! sample `t` is brightest in column `t / hop`, whatever the FFT size, the
//! hop and where the click is in the recording. Before the windows were
//! centred, a click was drawn half a window early.
//!
//! There is a column for every hop that holds a sample, `ceil(len / hop)`,
//! so a click in the last hop of the recording is drawn in the last column,
//! and a recording shorter than the FFT still has columns.
//!
//! The tile tests run the same steps as `schedule_tile_lod` in the app's
//! `src/canvas/tile_cache.rs` (a `DelayedRead`, display resampling, then the
//! frame functions), without the async read and the XForm transform.

use oversample_core::dsp::column_pool::pool_columns;
use oversample_core::dsp::fft::{
    centre_lead, centre_lead_resampled, column_step, compute_centred_stft_columns,
    compute_stft_columns, delayed_copy, display_column_count, display_frames_len,
    display_frames_len_resampled, stft_column_count, ColumnFrames, DelayedRead,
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
/// in the last column, where the recording has them. Each is inside its own
/// column's window.
fn click_places(len: usize, window: usize, hop: usize) -> Vec<usize> {
    let total = display_column_count(len, hop);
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
                assert_eq!(cols.len(), display_column_count(len, hop));
                assert_eq!(
                    brightest(&cols),
                    t / hop,
                    "fft {fft}, hop {hop}, click at {t}"
                );
                // The frame functions keep counting whole frames.
                let old = compute_stft_columns(&x, SR, fft, hop, 0, usize::MAX);
                assert_eq!(old.len(), stft_column_count(len, fft, hop));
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
            let n = display_column_count(len, hop);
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
        let end = display_frames_len(len, LONG, hop);
        let delayed = oversample_core::dsp::fft::delayed_copy(&x, lead, 0, end, end);
        let n = display_column_count(len, hop);
        assert_eq!(total_columns(delayed.len(), hop), n);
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
/// 512 (or the smaller step of a shorter window) and pool, as the app does.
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
    let oversample = config_hop / compute_hop;
    // Plain FFT: the frames each column joins (one per hop of `h` when the
    // window is at least that long, more when it is shorter).
    let frames = if coarse {
        ColumnFrames::pooled(window, h, oversample)
    } else {
        ColumnFrames::new(window, h)
    };
    let sample_start = col_start * config_hop - pre * step;
    let sample_len = TILE_COLS * config_hop + window * m + (pre + post) * step;
    let (lead, end) = match fft {
        TileFft::Plain(_) => (frames.lead(m), frames.frames_len(total, m)),
        TileFft::Dual => (
            centre_lead_resampled(window, h, m),
            display_frames_len_resampled(total, window, h, m),
        ),
    };
    let (pad, align) = if xform_pad { (8192, 256) } else { (0, 1) };
    let plan = DelayedRead::new(sample_start, sample_len, lead, total, end, pad, 0, align);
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
    match fft {
        TileFft::Plain(_) => frames.columns(&samples, rate, 0, TILE_COLS),
        TileFft::Dual => {
            let dense = compute_two_size_columns(
                &samples,
                rate,
                h,
                short_size_for_hop(compute_hop),
                pre,
                TILE_COLS * oversample,
            );
            if coarse {
                pool_columns(&dense, oversample)
            } else {
                dense
            }
        }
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
        let total = display_column_count(len, config_hop);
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
    let n = display_column_count(len, config_hop);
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
    let plan = DelayedRead::new(0, 120, 30, x.len(), 100, 0, 0, 1);
    assert_eq!(plan.buf_start, -30);
    assert_eq!(plan.source_range(), (0, 90));
    let (first, n) = plan.source_range();
    let buf = plan.assemble(&x[first as usize..first as usize + n]);
    let out = plan.extract(&buf);
    // The delayed copy is cut at `end`.
    assert_eq!(out.len(), 100);
    assert!(out[..30].iter().all(|&v| v == 0.0));
    assert_eq!(out[30], 1.0);
    assert_eq!(out[99], 70.0);
    // Cut later, it holds the end of the recording, then zeros.
    let plan = DelayedRead::new(0, 140, 30, x.len(), 135, 0, 0, 1);
    let (first, n) = plan.source_range();
    let out = plan.extract(&plan.assemble(&x[first as usize..first as usize + n]));
    assert_eq!(out.len(), 135);
    assert_eq!(out[129], 100.0);
    assert!(out[130..].iter().all(|&v| v == 0.0));
    // A negative lead: past the end comes zeros.
    let plan = DelayedRead::new(50, 100, -20, x.len(), x.len(), 0, 0, 1);
    let (first, n) = plan.source_range();
    let out = plan.extract(&plan.assemble(&x[first as usize..first as usize + n]));
    assert_eq!(out.len(), 50);
    assert_eq!(out[0], 71.0);
    assert_eq!(out[29], 100.0);
    assert!(out[30..].iter().all(|&v| v == 0.0));
    // Alignment rounds the buffer's start down, counting zeros before 0.
    let plan = DelayedRead::new(1000, 10, 300, 5000, 5000, 100, 0, 256);
    assert_eq!(plan.buf_start, 512);
    assert_eq!(plan.offset, 188);
    let plan = DelayedRead::new(0, 10, 300, 5000, 5000, 100, 0, 256);
    assert_eq!(plan.buf_start, -512);
}

/// Columns `first ..` of a whole recording for `fft`, centred.
fn centred_columns(x: &[f32], fft: TileFft, hop: usize, first: usize) -> Vec<SpectrogramColumn> {
    match fft {
        TileFft::Plain(n) => compute_centred_stft_columns(x, SR, n, hop, first, usize::MAX),
        TileFft::Dual => {
            compute_centred_two_size_columns(x, SR, hop, short_size_for_hop(hop), first, usize::MAX)
        }
    }
}

fn window_of(fft: TileFft) -> usize {
    match fft {
        TileFft::Plain(n) => n,
        TileFft::Dual => LONG,
    }
}

/// Clicks in the last column of a recording of `len` samples that the
/// column's window reaches (with a hop longer than the window, the window
/// covers only the middle of its column). `reach_hop` is the hop the columns
/// are computed at: coarse levels compute at 512 and pool.
fn last_column_clicks(len: usize, window: usize, hop: usize, reach_hop: usize) -> Vec<usize> {
    let s = (display_column_count(len, hop) - 1) * hop;
    let half = edge_reach(window, reach_hop) as isize;
    let mut out = vec![
        s,
        s + reach_hop / 2,
        s + hop / 2,
        s + hop / 2 + reach_hop / 2,
        len - 1,
    ];
    out.sort_unstable();
    out.dedup();
    out.retain(|&t| {
        let mid = ((t / reach_hop) * reach_hop + reach_hop / 2) as isize;
        let d = t as isize - mid;
        t < len && d >= -half && d < half.max(1)
    });
    out
}

/// Lengths whose last hop holds 1 sample, just over half a hop, and a whole
/// hop, after `cols` whole hops.
fn end_lengths(cols: usize, hop: usize) -> Vec<usize> {
    let mut v: Vec<usize> = [1, hop / 2 + 1, hop]
        .iter()
        .map(|r| cols * hop + r)
        .collect();
    v.dedup();
    v
}

#[test]
fn click_in_the_last_hop_is_in_the_last_column() {
    for fft in [TileFft::Plain(256), TileFft::Plain(2048), TileFft::Dual] {
        let window = window_of(fft);
        for hop in [512usize, 128, 8, 2] {
            // Dual FFT zoomed in: the brightest may be the column before
            // (see `dual_fft_click_is_in_its_own_column`).
            let slack = usize::from(matches!(fft, TileFft::Dual) && hop < 128);
            let mut tried = 0;
            for len in end_lengths((2 * LONG / hop).max(40) + 3, hop) {
                let n = display_column_count(len, hop);
                assert_eq!(n, len.div_ceil(hop));
                for t in last_column_clicks(len, window, hop, hop) {
                    tried += 1;
                    let x = click(len, t);
                    // Only the last columns: the click is in one of them.
                    let first = n - 40;
                    let cols = centred_columns(&x, fft, hop, first);
                    assert_eq!(first + cols.len(), n, "fft {window}, hop {hop}, len {len}");
                    let b = first + brightest(&cols);
                    assert!(
                        b + slack >= n - 1 && b < n,
                        "fft {window}, hop {hop}, len {len}, click at {t}: column {b} of {n}"
                    );
                    // The same through the tile path.
                    let col = tile_click_column(&x, fft, hop, 1, t, false);
                    assert!(
                        col + slack >= n - 1 && col < n,
                        "tile path: fft {window}, hop {hop}, len {len}, click at {t}: \
                         column {col} of {n}"
                    );
                }
            }
            assert!(tried >= 2, "fft {window}, hop {hop}: {tried} clicks tried");
        }
    }
}

#[test]
fn click_in_the_last_hop_through_coarse_and_resampled_tiles() {
    // Coarse levels compute at hop 512 and pool; the pooled last column is
    // made from the dense columns that exist.
    for fft in [TileFft::Plain(256), TileFft::Plain(2048), TileFft::Dual] {
        let window = window_of(fft);
        let hop = 2048;
        let mut tried = 0;
        for len in end_lengths(TILE_COLS + 7, hop) {
            let n = display_column_count(len, hop);
            for t in last_column_clicks(len, window, hop, 512) {
                tried += 1;
                let x = click(len, t);
                let tile = (n - 1) / TILE_COLS;
                let cols = tile_columns(&x, fft, hop, 1, tile, false);
                assert_eq!(tile * TILE_COLS + cols.len(), n, "fft {window}, len {len}");
                assert_eq!(
                    tile * TILE_COLS + brightest(&cols),
                    n - 1,
                    "fft {window}, len {len}, click at {t}"
                );
            }
        }
        assert!(tried >= 2, "fft {window}: {tried} clicks tried");
    }
    // Display resampling by 4: a click at the middle of the last column (see
    // `resampled_tile_path_click_is_in_its_own_column`).
    let m = 4;
    for fft in [TileFft::Plain(256), TileFft::Plain(2048), TileFft::Dual] {
        let window = window_of(fft);
        for hop in [512usize, 128] {
            for r in [hop / 2 + 1, hop] {
                let len = 2 * TILE_COLS * hop + r;
                let n = display_column_count(len, hop);
                let t = (n - 1) * hop + hop / 2;
                let x = click(len, t);
                let tile = (n - 1) / TILE_COLS;
                let cols = tile_columns(&x, fft, hop, m, tile, false);
                assert_eq!(tile * TILE_COLS + cols.len(), n, "fft {window}, hop {hop}");
                assert_eq!(
                    tile * TILE_COLS + brightest(&cols),
                    n - 1,
                    "fft {window}, hop {hop}, len {len}, click at {t}"
                );
            }
        }
    }
}

#[test]
fn recording_shorter_than_the_fft_has_columns() {
    let len: usize = 300;
    for fft in [TileFft::Plain(256), TileFft::Plain(2048), TileFft::Dual] {
        let window = window_of(fft);
        for hop in [512usize, 128, 8, 2] {
            let n = len.div_ceil(hop);
            let slack = usize::from(matches!(fft, TileFft::Dual) && hop < 128);
            // The middle of a column the window reaches.
            let t = (len / 2 / hop) * hop + hop / 2;
            let t = if t < len { t } else { len - 1 };
            let x = click(len, t);
            let cols = centred_columns(&x, fft, hop, 0);
            assert_eq!(cols.len(), n, "fft {window}, hop {hop}");
            let b = brightest(&cols);
            assert!(
                b.abs_diff(t / hop) <= slack,
                "fft {window}, hop {hop}, click at {t}: column {b}"
            );
            // The tile path gives the same columns.
            let mut tiles = Vec::new();
            for tile in 0..n.div_ceil(TILE_COLS) {
                tiles.extend(tile_columns(&x, fft, hop, 1, tile, false));
            }
            assert_eq!(tiles.len(), n, "tile path: fft {window}, hop {hop}");
            for (a, b) in cols.iter().zip(&tiles) {
                for (&ma, &mb) in a.magnitudes.iter().zip(&b.magnitudes) {
                    assert!((ma - mb).abs() <= 1e-4 * ma.abs().max(1e-6));
                }
            }
        }
    }
}

// ── Windows no longer than the hop ──────────────────────────────────────────
//
// A column whose window is no longer than its hop joins several windows a
// quarter window apart or less (`ColumnFrames`), so a click anywhere in the
// column is drawn there at about the same level. Before, the one window
// covered only the middle of its column: with FFT 256 at hop 512 a click in
// the outer half of a column was not drawn at all, and with FFT 512 at hop
// 512 a click on a column's first sample was not drawn.

/// Window and hop pairs that join several windows per column: windows
/// shorter than the hop, and as long as it. Hops over 512 pool hop 512.
const JOINED_PAIRS: [(usize, usize); 12] = [
    (32, 512),
    (64, 512),
    (128, 512),
    (256, 512),
    (32, 2048),
    (64, 2048),
    (128, 2048),
    (256, 2048),
    (512, 512),
    (512, 2048),
    (256, 256),
    (128, 128),
];

/// Columns as they were made before: one window per column at `hop`, or at
/// hops over 512, one window per 512 samples, pooled.
fn single_window_columns(x: &[f32], fft: usize, hop: usize) -> Vec<SpectrogramColumn> {
    let base = hop.min(512);
    let end = display_frames_len(x.len(), fft, base);
    let delayed = delayed_copy(x, centre_lead(fft, base), 0, end, end);
    pool_columns(
        &compute_stft_columns(&delayed, SR, fft, base, 0, usize::MAX),
        hop / base,
    )
}

/// The whole recording's columns as the tiles make them now: hops over 512
/// pool the frames of hop 512's columns.
fn joined_columns(x: &[f32], fft: usize, hop: usize) -> Vec<SpectrogramColumn> {
    let frames = if hop > 512 {
        ColumnFrames::pooled(fft, 512, hop / 512)
    } else {
        ColumnFrames::new(fft, hop)
    };
    let end = frames.frames_len(x.len(), 1);
    let delayed = delayed_copy(x, frames.lead(1), 0, end, end);
    frames.columns(&delayed, SR, 0, usize::MAX)
}

fn db(mag: f32) -> f32 {
    20.0 * mag.max(1e-12).log10()
}

/// The biggest difference between two levels in a list, in dB.
fn spread_db(levels: &[f32]) -> f32 {
    let hi = levels.iter().cloned().fold(f32::MIN, f32::max);
    let lo = levels.iter().cloned().fold(f32::MAX, f32::min);
    hi - lo
}

/// Clicks anywhere in a column are drawn within this many dB of each other.
const CLICK_SPREAD_DB: f32 = 1.5;

#[test]
fn column_step_is_a_whole_fraction_of_the_hop() {
    assert_eq!(column_step(256, 512), 64);
    assert_eq!(column_step(128, 512), 32);
    assert_eq!(column_step(64, 512), 16);
    assert_eq!(column_step(32, 512), 8);
    assert_eq!(column_step(512, 512), 128);
    assert_eq!(column_step(256, 256), 64);
    for window in [1024usize, 2048] {
        assert_eq!(column_step(window, 512), 512);
    }
    // Resampled hops that are not powers of two.
    assert_eq!(column_step(32, 170), 5);
    assert_eq!(column_step(512, 170), 170);
    for window in [8usize, 16, 32, 64, 128, 256] {
        for hop in [512usize, 2048, 170, 682, 73, 102, 85, 9] {
            let step = column_step(window, hop);
            assert_eq!(hop % step, 0, "window {window}, hop {hop}: step {step}");
            if window <= hop {
                assert!(step <= (window / 4).max(1), "window {window}, hop {hop}");
            } else {
                assert_eq!(step, hop);
            }
        }
    }
}

#[test]
fn short_window_click_anywhere_in_a_column_is_drawn_there() {
    for (fft, hop) in JOINED_PAIRS {
        // A column at the start of the second tile, so the column before
        // it is in another tile.
        let col = TILE_COLS;
        let len = 2 * TILE_COLS * hop + 999;
        let s = col * hop;
        // The first and last sample, a quarter, the middle and three
        // quarters of the way through. Those are each the first or last
        // sample of one of the column's windows' steps, the furthest from
        // any window's centre; `+ step / 2` is at a window's centre.
        let step = column_step(fft, hop.min(512));
        let places = [
            s,
            s + step / 2,
            s + hop / 4,
            s + hop / 2,
            s + hop / 2 + step / 2,
            s + 3 * hop / 4,
            s + hop - 1,
        ];
        let mut levels = vec![];
        for t in places {
            let x = click(len, t);
            let whole = joined_columns(&x, fft, hop);
            assert_eq!(whole.len(), display_column_count(len, hop));
            assert_eq!(
                brightest(&whole),
                col,
                "fft {fft}, hop {hop}, click at +{}",
                t - s
            );
            if hop <= 512 {
                let centred = compute_centred_stft_columns(&x, SR, fft, hop, 0, usize::MAX);
                assert_eq!(brightest(&centred), col, "fft {fft}, hop {hop}");
            }
            let tile = tile_columns(&x, TileFft::Plain(fft), hop, 1, col / TILE_COLS, false);
            assert_eq!(brightest(&tile), 0, "tile path: fft {fft}, hop {hop}");
            assert_eq!(tile[0].magnitudes, whole[col].magnitudes);
            // 0 dB is a click at the centre of one window.
            levels.push(db(peak(&whole[col])));
        }
        eprintln!(
            "fft {fft:>3}, hop {hop:>4}: click levels at +{:?} in a column (dB): \
                 {levels:.2?}",
            places.map(|t| t - s)
        );
        assert!(
            spread_db(&levels) <= CLICK_SPREAD_DB,
            "fft {fft}, hop {hop}: levels {levels:?}"
        );
    }
}

#[test]
fn short_window_click_through_resampled_tiles() {
    // Display resampling by 4. The resampling filter delays a click by about
    // two resampled samples, so the clicks are inside the column.
    let m = 4;
    for fft in [32usize, 64] {
        for hop in [512usize, 2048] {
            let len = 2 * TILE_COLS * hop + fft * m + 999;
            let col = TILE_COLS + 40;
            let s = col * hop;
            let mut levels = vec![];
            for t in [s + hop / 4, s + hop / 2, s + 3 * hop / 4] {
                let x = click(len, t);
                let tile = col / TILE_COLS;
                let cols = tile_columns(&x, TileFft::Plain(fft), hop, m, tile, false);
                assert_eq!(
                    tile * TILE_COLS + brightest(&cols),
                    col,
                    "fft {fft}, hop {hop}, click at +{}",
                    t - s
                );
                levels.push(db(peak(&cols[col % TILE_COLS])));
            }
            assert!(
                spread_db(&levels) <= CLICK_SPREAD_DB,
                "fft {fft}, hop {hop}: levels {levels:?}"
            );
        }
    }
}

/// Mean power over every cell of `cols[from..to]`, and the median cell, in dB.
fn mean_and_median_db(cols: &[SpectrogramColumn], from: usize, to: usize) -> (f32, f32) {
    let cells: Vec<f32> = cols[from..to]
        .iter()
        .flat_map(|c| c.magnitudes.iter().map(|&m| m * m))
        .collect();
    let mean = cells.iter().map(|&p| p as f64).sum::<f64>() / cells.len() as f64;
    let mut sorted = cells.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    (
        10.0 * (mean as f32).log10(),
        10.0 * sorted[sorted.len() / 2].max(1e-24).log10(),
    )
}

/// Mean power of the loudest cell of each column in `cols[from..to]`, in dB.
fn tone_db(cols: &[SpectrogramColumn], from: usize, to: usize) -> f32 {
    let p = cols[from..to]
        .iter()
        .map(|c| (peak(c) as f64).powi(2))
        .sum::<f64>()
        / (to - from) as f64;
    10.0 * (p as f32).log10()
}

#[test]
fn short_window_columns_keep_tone_and_noise_levels() {
    let mut seed = 0x1234_5678u32;
    let mut uniform = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
    };
    for (fft, hop) in JOINED_PAIRS {
        let n_cols = 400;
        let len = n_cols * hop;
        let noise: Vec<f32> = (0..len).map(|_| 0.1 * uniform()).collect();
        let tone: Vec<f32> = (0..len)
            .map(|i| 0.5 * (std::f32::consts::TAU * 40_000.0 * i as f32 / SR as f32).sin())
            .collect();
        // Away from the ends, where the windows read zeros.
        let (from, to) = (4, n_cols - 4);
        let (old_mean, old_median) =
            mean_and_median_db(&single_window_columns(&noise, fft, hop), from, to);
        let (new_mean, new_median) =
            mean_and_median_db(&joined_columns(&noise, fft, hop), from, to);
        let old_tone = tone_db(&single_window_columns(&tone, fft, hop), from, to);
        let new_tone = tone_db(&joined_columns(&tone, fft, hop), from, to);
        eprintln!(
            "fft {fft:>3}, hop {hop:>4}: noise mean power {:+.2} dB, median cell {:+.2} dB; \
                 tone {:+.2} dB",
            new_mean - old_mean,
            new_median - old_median,
            new_tone - old_tone,
        );
        assert!(
            (new_mean - old_mean).abs() <= 0.5,
            "fft {fft}, hop {hop}: noise {new_mean} dB vs {old_mean} dB"
        );
        assert!(
            (new_tone - old_tone).abs() <= 0.5,
            "fft {fft}, hop {hop}: tone {new_tone} dB vs {old_tone} dB"
        );
    }
}

#[test]
fn windows_longer_than_the_hop_are_unchanged() {
    let len = 40 * 2048 + 777;
    let x: Vec<f32> = (0..len)
        .map(|i| ((i * 7919) % 1013) as f32 / 1013.0 - 0.5)
        .collect();
    for (fft, hop) in [
        (1024usize, 512usize),
        (2048, 512),
        (256, 128),
        (64, 32),
        (1024, 2048),
        (2048, 8192),
        // The live view's size and hop.
        (1024, 256),
    ] {
        let old = single_window_columns(&x, fft, hop);
        let new = joined_columns(&x, fft, hop);
        assert_eq!(old.len(), new.len(), "fft {fft}, hop {hop}");
        for (a, b) in old.iter().zip(&new) {
            assert_eq!(a.magnitudes, b.magnitudes, "fft {fft}, hop {hop}");
        }
        if hop <= 512 {
            let centred = compute_centred_stft_columns(&x, SR, fft, hop, 0, usize::MAX);
            for (a, b) in old.iter().zip(&centred) {
                assert_eq!(a.magnitudes, b.magnitudes, "fft {fft}, hop {hop}");
            }
        }
    }
}

#[test]
fn short_window_tiles_match_the_whole_recording() {
    for hop in [512usize, 2048] {
        // Not a whole number of hops, so the last column joins fewer frames.
        let len = 2 * TILE_COLS * hop + 5 * hop + hop / 3 + 7;
        let x: Vec<f32> = (0..len)
            .map(|i| ((i * 104_729) % 991) as f32 / 991.0 - 0.5)
            .collect();
        for fft in [32usize, 256, 512] {
            let whole = joined_columns(&x, fft, hop);
            assert_eq!(whole.len(), display_column_count(len, hop));
            let mut tiles = Vec::new();
            for tile in 0..whole.len().div_ceil(TILE_COLS) {
                for xform_pad in [false, true] {
                    let cols = tile_columns(&x, TileFft::Plain(fft), hop, 1, tile, xform_pad);
                    if !xform_pad {
                        tiles.extend(cols);
                    } else {
                        let start = tile * TILE_COLS;
                        for (a, b) in cols.iter().zip(&whole[start..]) {
                            assert_eq!(a.magnitudes, b.magnitudes);
                        }
                    }
                }
            }
            assert_eq!(whole.len(), tiles.len(), "fft {fft}, hop {hop}");
            for (a, b) in whole.iter().zip(&tiles) {
                assert_eq!(a.magnitudes, b.magnitudes, "fft {fft}, hop {hop}");
            }
            if hop <= 512 {
                // Any range of columns from the centred function.
                let centred = compute_centred_stft_columns(&x, SR, fft, hop, 300, 50);
                for (a, b) in whole[300..].iter().zip(&centred) {
                    assert_eq!(a.magnitudes, b.magnitudes);
                }
                let n = whole.len();
                let last = compute_centred_stft_columns(&x, SR, fft, hop, n - 3, 10);
                assert_eq!(last.len(), 3);
                for (a, b) in whole[n - 3..].iter().zip(&last) {
                    assert_eq!(a.magnitudes, b.magnitudes);
                }
            }
        }
    }
}

/// One tile's columns, timed, before (one window per column, or per 512
/// samples pooled at hops over 512) and now. Run with
/// `cargo test -p oversample-core --release --test display_column_alignment
/// short_window_timing -- --ignored --nocapture`.
#[test]
#[ignore]
fn short_window_timing() {
    for hop in [512usize, 2048, 8192] {
        let base = hop.min(512);
        let len = TILE_COLS * hop + 4096;
        let x: Vec<f32> = (0..len)
            .map(|i| ((i * 104_729) % 991) as f32 / 991.0 - 0.5)
            .collect();
        for fft in [32usize, 64, 128, 256, 512, 2048] {
            let frames = if hop > 512 {
                ColumnFrames::pooled(fft, 512, hop / 512)
            } else {
                ColumnFrames::new(fft, hop)
            };
            let reps = 15;
            let (mut before, mut after) = (f64::MAX, f64::MAX);
            for _ in 0..reps {
                let t0 = std::time::Instant::now();
                let dense = compute_stft_columns(&x, SR, fft, base, 0, TILE_COLS * hop / base);
                std::hint::black_box(pool_columns(&dense, hop / base));
                before = before.min(t0.elapsed().as_secs_f64() * 1000.0);
                let t0 = std::time::Instant::now();
                std::hint::black_box(frames.columns(&x, SR, 0, TILE_COLS));
                after = after.min(t0.elapsed().as_secs_f64() * 1000.0);
            }
            println!(
                "hop {hop:>4}, fft {fft:>4}: {:>4} windows per column ({}x before), \
                 {before:.2} ms before, {after:.2} ms now per {TILE_COLS}-column tile",
                frames.per_column(),
                frames.per_column() * base / hop,
            );
        }
    }
}
