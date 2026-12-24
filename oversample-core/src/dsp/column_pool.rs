//! Joining neighbouring spectrogram columns into one, for zoomed-out tiles.
//!
//! A zoomed-out tile shows several baseline columns per pixel column. Taking
//! the plain maximum keeps a call that fills only one of them, but the
//! maximum of several noise values is also higher than a typical one (about
//! 4 dB for 4 columns, 6.6 dB for 16), so the background drew lighter as
//! soon as the view zoomed out past a level of detail. Averaging keeps the
//! background but dims a short call by up to 10 log10(n) dB.
//!
//! [`pool_columns`] works in power and takes, per frequency bin, the larger
//! of the group's mean and its maximum divided by the expected maximum of `n`
//! noise values relative to their mean (the harmonic number H_n, for the
//! exponential distribution of noise power). Noise keeps about its level
//! (its median rises by under 2 dB, against 4.2 dB with the maximum), a
//! call that fills every column keeps its level, and a call in one column out
//! of `n` dims by 10 log10(H_n) dB: 3.2 dB for 4 columns, 5.3 dB for 16.
//!
//! The same rule joins the windows of a display column whose FFT window is
//! no longer than its hop (`fft::ColumnFrames`), through [`PoolAcc`], and the
//! columns of the coarsest tiles where several of them fall on one pixel
//! ([`pool_db_columns`]).

use crate::canvas::row_average::{db_to_power, power_to_db};
use crate::types::SpectrogramColumn;

/// H_n = 1 + 1/2 + ... + 1/n: the expected maximum of `n` independent
/// exponential values divided by their mean.
pub fn harmonic_number(n: usize) -> f32 {
    (1..=n).map(|k| 1.0 / k as f32).sum()
}

/// One group of columns being joined by the rule of [`pool_columns`]: add
/// the group's columns one at a time with [`PoolAcc::add`], then take the
/// joined column with [`PoolAcc::finish`], which also empties it for the next
/// group. Lets a caller join columns as it computes them, without keeping
/// them.
pub struct PoolAcc {
    sum: Vec<f32>,
    max: Vec<f32>,
    count: usize,
    /// The harmonic number of `bias_for` columns.
    bias: f32,
    bias_for: usize,
}

impl PoolAcc {
    /// For columns of `n_bins` magnitudes.
    pub fn new(n_bins: usize) -> Self {
        PoolAcc {
            sum: vec![0.0; n_bins],
            max: vec![0.0; n_bins],
            count: 0,
            bias: 1.0,
            bias_for: 1,
        }
    }

    /// Adds one column's magnitudes to the group.
    pub fn add(&mut self, magnitudes: &[f32]) {
        for ((s, m), &mag) in self.sum.iter_mut().zip(&mut self.max).zip(magnitudes) {
            let p = mag * mag;
            *s += p;
            if p > *m {
                *m = p;
            }
        }
        self.count += 1;
    }

    /// Columns added since the last [`PoolAcc::finish`].
    pub fn count(&self) -> usize {
        self.count
    }

    /// The joined magnitudes of the columns added since the last call, and
    /// an empty group for the next. Empty columns give zeros.
    pub fn finish(&mut self) -> Vec<f32> {
        let n = self.count.max(1);
        if n != self.bias_for {
            self.bias = harmonic_number(n);
            self.bias_for = n;
        }
        let (nf, bias) = (n as f32, self.bias);
        let out = self
            .sum
            .iter()
            .zip(&self.max)
            .map(|(&s, &m)| (s / nf).max(m / bias).sqrt())
            .collect();
        self.sum.fill(0.0);
        self.max.fill(0.0);
        self.count = 0;
        out
    }
}

/// Joins each group of `factor` columns into one (see the module docs). A
/// shorter last group (the end of the recording) is joined too, with the
/// harmonic number of its own size, so the picture reaches the end.
pub fn pool_columns(cols: &[SpectrogramColumn], factor: usize) -> Vec<SpectrogramColumn> {
    if factor <= 1 || cols.is_empty() {
        return cols.to_vec();
    }
    let mut acc = PoolAcc::new(cols[0].magnitudes.len());
    cols.chunks(factor)
        .map(|group| {
            for col in group {
                acc.add(&col.magnitudes);
            }
            SpectrogramColumn {
                magnitudes: acc.finish(),
                time_offset: group[0].time_offset,
            }
        })
        .collect()
}

/// How many columns of a tile to join into one when each pixel of the view has
/// `cols_per_px` of them: a power of 2, which divides the columns of a tile, so
/// no group reaches into the next tile. 1 or more and fewer than 2 joined
/// columns are left for each pixel. 1 means leave the columns as they are.
pub fn columns_to_join(cols_per_px: f64) -> usize {
    let mut join = 1usize;
    while cols_per_px.is_finite() && (join * 2) as f64 <= cols_per_px {
        join *= 2;
    }
    join
}

/// Joins each group of `factor` columns of a tile by the rule of
/// [`pool_columns`]. `dbs` has `width` values in dB for each row, and the
/// result has `width.div_ceil(factor)`.
pub fn pool_db_columns(dbs: &[f32], width: usize, factor: usize) -> Vec<f32> {
    if width == 0 || factor <= 1 {
        return dbs.to_vec();
    }
    let bias = harmonic_number(factor);
    let last = match width % factor {
        0 => bias,
        n => harmonic_number(n),
    };
    let mut out = Vec::with_capacity(dbs.len().div_ceil(width) * width.div_ceil(factor));
    for row in dbs.chunks(width) {
        out.extend(row.chunks(factor).map(|group| {
            let (sum, max) = group.iter().fold((0.0f32, 0.0f32), |(sum, max), &db| {
                let p = db_to_power(db);
                (sum + p, max.max(p))
            });
            let bias = if group.len() == factor { bias } else { last };
            power_to_db((sum / group.len() as f32).max(max / bias))
        }));
    }
    out
}

/// The mean of each group of `factor` columns, for amounts with `width` values
/// in each row, such as the smear amounts of a tile.
pub fn mean_columns(amounts: &[u8], width: usize, factor: usize) -> Vec<u8> {
    if width == 0 || factor <= 1 {
        return amounts.to_vec();
    }
    amounts
        .chunks(width)
        .flat_map(|row| {
            row.chunks(factor).map(|group| {
                let sum: u32 = group.iter().map(|&a| u32::from(a)).sum();
                (sum / group.len() as u32) as u8
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_to_two_joined_columns_are_left_for_each_pixel() {
        for (per_px, join) in [
            (0.5, 1),
            (1.99, 1),
            (2.0, 2),
            (3.125, 2),
            (4.0, 4),
            (12.5, 8),
        ] {
            assert_eq!(columns_to_join(per_px), join, "{per_px}");
        }
        assert_eq!(columns_to_join(f64::INFINITY), 1);
        assert_eq!(columns_to_join(f64::NAN), 1);
    }

    #[test]
    fn a_tiles_columns_are_joined_like_spectrogram_columns() {
        // 7 columns of 5 rows, so the last group is shorter than the others.
        let cols: Vec<SpectrogramColumn> = (0..7)
            .map(|c| SpectrogramColumn {
                magnitudes: (0..5)
                    .map(|r| 0.001 + ((c * 31 + r * 17) as f32).sin().abs())
                    .collect(),
                time_offset: c as f64,
            })
            .collect();
        let dbs: Vec<f32> = (0..5)
            .flat_map(|r| cols.iter().map(move |c| 20.0 * c.magnitudes[r].log10()))
            .collect();
        for factor in [2, 4] {
            let want = pool_columns(&cols, factor);
            let got = pool_db_columns(&dbs, 7, factor);
            assert_eq!(got.len(), 5 * want.len());
            for (i, db) in got.iter().enumerate() {
                let (r, c) = (i / want.len(), i % want.len());
                let level = 20.0 * want[c].magnitudes[r].log10();
                assert!(
                    (db - level).abs() < 0.05,
                    "row {r} column {c}: {db}, {level}"
                );
            }
        }
        assert_eq!(pool_db_columns(&dbs, 7, 1), dbs);
    }

    #[test]
    fn digital_silence_stays_silent_when_joined() {
        let got = pool_db_columns(&[f32::NEG_INFINITY; 8], 4, 2);
        assert!(got.iter().all(|db| *db < -300.0), "{got:?}");
        assert_eq!(mean_columns(&[0, 100, 7, 9, 5], 5, 2), [50, 8, 5]);
    }

    /// Noise magnitudes: the length of a complex Gaussian (Rayleigh), from a
    /// fixed-seed generator.
    fn noise_columns(n_cols: usize, n_bins: usize) -> Vec<SpectrogramColumn> {
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut uniform = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        (0..n_cols)
            .map(|i| SpectrogramColumn {
                magnitudes: (0..n_bins)
                    .map(|_| {
                        // Box-Muller for two Gaussians, then the length.
                        let (u1, u2) = (uniform(), uniform());
                        let r = (-2.0 * u1.ln()).sqrt();
                        let re = r * (std::f64::consts::TAU * u2).cos();
                        let im = r * (std::f64::consts::TAU * u2).sin();
                        (re.hypot(im) * 1e-3) as f32
                    })
                    .collect(),
                time_offset: i as f64,
            })
            .collect()
    }

    fn median_db(cols: &[SpectrogramColumn]) -> f32 {
        let mut v: Vec<f32> = cols
            .iter()
            .flat_map(|c| c.magnitudes.iter().map(|&m| 20.0 * m.max(1e-12).log10()))
            .collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    }

    fn max_pool(cols: &[SpectrogramColumn], factor: usize) -> Vec<SpectrogramColumn> {
        cols.chunks_exact(factor)
            .map(|g| SpectrogramColumn {
                magnitudes: (0..g[0].magnitudes.len())
                    .map(|b| g.iter().map(|c| c.magnitudes[b]).fold(0.0, f32::max))
                    .collect(),
                time_offset: g[0].time_offset,
            })
            .collect()
    }

    #[test]
    fn noise_keeps_about_its_level() {
        let cols = noise_columns(1024, 256);
        let base = median_db(&cols);
        for factor in [4, 16] {
            let pooled = median_db(&pool_columns(&cols, factor));
            let maxed = median_db(&max_pool(&cols, factor));
            // Joining columns evens out the speckle, which moves the median
            // toward the mean: 1.6 dB above the median for noise power.
            assert!(
                (pooled - base).abs() < 2.0,
                "factor {factor}: pooled noise median {pooled:.2} dB vs {base:.2} dB"
            );
            // The plain maximum is what made zoomed-out views lighter.
            assert!(
                maxed - base > 3.5,
                "factor {factor}: max lifts {:.2} dB",
                maxed - base
            );
        }
    }

    #[test]
    fn a_call_in_one_column_dims_by_the_harmonic_number() {
        let mut cols = vec![
            SpectrogramColumn {
                magnitudes: vec![0.0; 4],
                time_offset: 0.0,
            };
            16
        ];
        cols[5].magnitudes[2] = 1.0;
        for factor in [4, 16] {
            let pooled = pool_columns(&cols, factor);
            let got = pooled[5 / factor].magnitudes[2];
            let want = (1.0 / harmonic_number(factor)).sqrt();
            assert!(
                (got - want).abs() < 1e-6,
                "factor {factor}: {got} vs {want}"
            );
        }
    }

    #[test]
    fn a_steady_tone_keeps_its_level() {
        let cols = vec![
            SpectrogramColumn {
                magnitudes: vec![0.5, 0.25],
                time_offset: 0.0,
            };
            8
        ];
        for col in pool_columns(&cols, 4) {
            assert!((col.magnitudes[0] - 0.5).abs() < 1e-6);
            assert!((col.magnitudes[1] - 0.25).abs() < 1e-6);
        }
    }

    #[test]
    fn factor_one_and_short_groups() {
        let cols = noise_columns(10, 3);
        assert_eq!(pool_columns(&cols, 1).len(), 10);
        // 10 columns in groups of 4: the last 2 make a third column.
        let pooled = pool_columns(&cols, 4);
        assert_eq!(pooled.len(), 3);
        assert_eq!(pooled[1].time_offset, cols[4].time_offset);
        assert_eq!(pooled[2].time_offset, cols[8].time_offset);
        // A steady value in a short group keeps its level.
        let steady = vec![
            SpectrogramColumn {
                magnitudes: vec![0.5],
                time_offset: 0.0,
            };
            6
        ];
        let pooled = pool_columns(&steady, 4);
        assert_eq!(pooled.len(), 2);
        assert!((pooled[1].magnitudes[0] - 0.5).abs() < 1e-6);
    }
}
