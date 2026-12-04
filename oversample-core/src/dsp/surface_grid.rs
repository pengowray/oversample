//! Spectrogram grid for the 3D surface view of a short selection.
//!
//! The STFT runs at a normal hop (FFT/4), then cells are merged with max
//! pooling down to a grid small enough to draw and rotate smoothly. Max rather
//! than mean, so a call a few milliseconds long keeps its peak height when many
//! columns are merged into one.
//!
//! The selection's DC offset (its mean) is removed first. Many recorders add
//! a constant offset, which lands in the lowest row as a high ridge along the
//! whole selection, hides the surface behind it, and in some recordings is
//! the loudest cell, which sets the 0 dB reference. In 127 of 293 demo
//! recordings the lowest row was over 10 dB above the rows next to it; with
//! the mean removed, 13 were.

use super::fft::compute_stft_columns;
use super::two_size;

/// How the grid's columns are computed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurfaceFft {
    /// A plain FFT of this size, at a hop of a quarter of it.
    Plain(usize),
    /// "Dual FFT" ([`two_size`]): a 2048 FFT and a 512 one combined, at hop
    /// 512 as a plain 2048 is. The selection is computed on its own, so the
    /// click rule at its first and last few columns has fewer neighbours, as
    /// at the ends of a recording.
    Dual,
}

impl SurfaceFft {
    /// Samples in each column's window.
    pub fn window(self) -> usize {
        match self {
            SurfaceFft::Plain(n) => n,
            SurfaceFft::Dual => two_size::LONG,
        }
    }
}

/// Level grid in dB relative to the loudest cell (which is 0 dB).
#[derive(Clone, Debug)]
pub struct SurfaceGrid {
    /// Row-major, `rows * cols`; row 0 is the lowest frequency.
    pub level_db: Vec<f32>,
    pub cols: usize,
    pub rows: usize,
    /// Centre time of each column, in seconds from the start of `samples`.
    pub times_s: Vec<f64>,
    /// Centre frequency of each row, in Hz.
    pub freqs_hz: Vec<f64>,
}

/// Levels below this are clamped, so silence (log of 0) stays finite.
const MIN_DB: f32 = -200.0;

/// `None` when `samples` is shorter than one FFT window or the band holds no bins.
pub fn surface_grid(
    samples: &[f32],
    sample_rate: u32,
    fft: SurfaceFft,
    band_hz: (f64, f64),
    max_cols: usize,
    max_rows: usize,
) -> Option<SurfaceGrid> {
    let fft_size = fft.window();
    let hop = (fft_size / 4).max(1);
    let mean = samples.iter().map(|&v| v as f64).sum::<f64>() / samples.len().max(1) as f64;
    let centred: Vec<f32> = samples.iter().map(|&v| (v as f64 - mean) as f32).collect();
    let columns = match fft {
        SurfaceFft::Plain(_) => {
            compute_stft_columns(&centred, sample_rate, fft_size, hop, 0, usize::MAX)
        }
        SurfaceFft::Dual => two_size::compute_two_size_columns(
            &centred,
            sample_rate,
            hop,
            two_size::short_size_for_hop(hop),
            0,
            two_size::total_columns(centred.len(), hop),
        ),
    };
    if columns.is_empty() || max_cols == 0 || max_rows == 0 {
        return None;
    }
    let bin_hz = sample_rate as f64 / fft_size as f64;
    let last_bin = fft_size / 2;
    let lo_bin = ((band_hz.0.max(0.0) / bin_hz).floor() as usize).min(last_bin);
    let hi_bin = ((band_hz.1 / bin_hz).ceil() as usize).min(last_bin);
    if hi_bin <= lo_bin {
        return None;
    }
    let n_bins = hi_bin - lo_bin + 1;
    let n_cols = columns.len();
    let cols = n_cols.min(max_cols);
    let rows = n_bins.min(max_rows);

    // Group boundaries: group g covers [g*n/k, (g+1)*n/k).
    let span = |g: usize, n: usize, k: usize| (g * n / k, ((g + 1) * n / k).max(g * n / k + 1));

    let mut level_db = vec![MIN_DB; rows * cols];
    for c in 0..cols {
        let (c0, c1) = span(c, n_cols, cols);
        for r in 0..rows {
            let (b0, b1) = span(r, n_bins, rows);
            let mut peak = 0.0f32;
            for col in &columns[c0..c1] {
                for &m in &col.magnitudes[lo_bin + b0..lo_bin + b1] {
                    peak = peak.max(m);
                }
            }
            level_db[r * cols + c] = (20.0 * peak.log10()).max(MIN_DB);
        }
    }
    let top = level_db.iter().copied().fold(MIN_DB, f32::max);
    for v in &mut level_db {
        *v = (*v - top).max(MIN_DB);
    }

    let half_window = fft_size as f64 / 2.0 / sample_rate as f64;
    let times_s = (0..cols)
        .map(|c| {
            let (c0, c1) = span(c, n_cols, cols);
            (columns[c0].time_offset + columns[c1 - 1].time_offset) / 2.0 + half_window
        })
        .collect();
    let freqs_hz = (0..rows)
        .map(|r| {
            let (b0, b1) = span(r, n_bins, rows);
            (lo_bin as f64 + (b0 + b1 - 1) as f64 / 2.0) * bin_hz
        })
        .collect();

    Some(SurfaceGrid {
        level_db,
        cols,
        rows,
        times_s,
        freqs_hz,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f64, sr: u32, secs: f64) -> Vec<f32> {
        (0..(secs * sr as f64) as usize)
            .map(|i| (2.0 * std::f64::consts::PI * freq * i as f64 / sr as f64).sin() as f32)
            .collect()
    }

    /// Each test runs with a plain FFT and with Dual FFT.
    const BOTH: [SurfaceFft; 2] = [SurfaceFft::Plain(512), SurfaceFft::Dual];

    #[test]
    fn peak_is_zero_db_at_the_tone() {
        let sr = 192_000;
        for fft in BOTH {
            let g = surface_grid(
                &tone(40_000.0, sr, 0.2),
                sr,
                fft,
                (20_000.0, 80_000.0),
                50,
                40,
            )
            .unwrap();
            assert_eq!(g.level_db.len(), g.rows * g.cols);
            assert!(g.cols <= 50 && g.rows <= 40);
            let (i, &max) = g
                .level_db
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            assert_eq!(max, 0.0);
            let f = g.freqs_hz[i / g.cols];
            assert!((f - 40_000.0).abs() < 2_000.0, "{fft:?}: peak at {f} Hz");
            assert!(g.freqs_hz[0] >= 19_000.0 && *g.freqs_hz.last().unwrap() <= 81_000.0);
        }
    }

    #[test]
    fn short_click_survives_pooling() {
        let sr = 192_000;
        let mut s = vec![0.0f32; sr as usize]; // 1 s of silence
        let burst = tone(50_000.0, sr, 0.003);
        s[96_000..96_000 + burst.len()].copy_from_slice(&burst);
        for fft in BOTH {
            let g = surface_grid(&s, sr, fft, (0.0, 96_000.0), 40, 40).unwrap();
            // Many STFT columns merge into each grid column; the burst still reaches 0 dB.
            let col_max = |c: usize| {
                (0..g.rows)
                    .map(|r| g.level_db[r * g.cols + c])
                    .fold(MIN_DB, f32::max)
            };
            assert!((0..g.cols).any(|c| col_max(c) == 0.0), "{fft:?}");
            assert!(
                (0..g.cols).filter(|&c| col_max(c) < -100.0).count() > g.cols / 2,
                "{fft:?}"
            );
        }
    }

    #[test]
    fn dc_offset_leaves_no_ridge_in_the_lowest_row() {
        let sr = 192_000;
        let s: Vec<f32> = tone(40_000.0, sr, 0.5)
            .iter()
            .map(|v| 0.1 * v + 0.05)
            .collect();
        for fft in [SurfaceFft::Plain(1024), SurfaceFft::Dual] {
            let g = surface_grid(&s, sr, fft, (0.0, 96_000.0), 100, 100).unwrap();
            let row_max = |r: usize| {
                g.level_db[r * g.cols..(r + 1) * g.cols]
                    .iter()
                    .copied()
                    .fold(MIN_DB, f32::max)
            };
            // The 40 kHz tone stays the loudest cell, and the lowest row is far
            // below it (with the offset left in, row 0 is 0 dB).
            assert!(row_max(0) < -60.0, "{fft:?}: row 0 at {} dB", row_max(0));
            assert!(row_max(0) <= row_max(2) + 3.0, "{fft:?}");
        }
    }

    #[test]
    fn too_short_is_none() {
        for fft in BOTH {
            assert!(surface_grid(&[0.0; 100], 48_000, fft, (0.0, 24_000.0), 10, 10).is_none());
        }
        // Dual FFT needs a whole 2048 window.
        let s = vec![0.1f32; 2047];
        assert!(
            surface_grid(&s, 48_000, SurfaceFft::Plain(512), (0.0, 24_000.0), 10, 10).is_some()
        );
        assert!(surface_grid(&s, 48_000, SurfaceFft::Dual, (0.0, 24_000.0), 10, 10).is_none());
    }
}
