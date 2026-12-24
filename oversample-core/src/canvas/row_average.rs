//! Averages the frequency rows of a spectrogram for a view that has fewer
//! pixels than the spectrogram has rows. Drawing one row for each pixel and
//! skipping the others can leave out a steady tone, which is bright in about 3
//! rows. Tiles are averaged in dB ([`average_rows`]), the columns of the live
//! view as magnitudes ([`PixelRows`]).

use std::ops::Range;

/// How many rows to average when each pixel of the view has `rows_per_px` rows
/// of the tile. 1 means draw the rows as they are: below 2 rows for a pixel, at
/// least one of a tone's rows is always drawn.
///
/// Only some numbers are used, because all tiles have to be made again when
/// the number changes, as it can while the user drags the frequency range.
/// Each is at least `rows_per_px`, so every row is part of some pixel.
pub fn rows_to_average(rows_per_px: f64) -> usize {
    if !rows_per_px.is_finite() || rows_per_px < 2.0 {
        return 1;
    }
    let mut rows = 2usize;
    while (rows as f64) < rows_per_px {
        // 2, 3, 4, 6, 8, 12, 16, ...
        rows = if rows.is_power_of_two() {
            rows + rows / 2
        } else {
            rows / 3 * 4
        };
    }
    rows
}

/// 10^(db / 10), within 0.01 dB. Every value of every tile on screen goes
/// through this and [`power_to_db`] again when the view's height changes, and
/// the exact functions take several times as long.
pub(crate) fn db_to_power(db: f32) -> f32 {
    let x = db * (std::f32::consts::LOG2_10 / 10.0);
    // Also false for NaN and for minus infinity, which is digital silence.
    if !(x > -126.0 && x < 127.0) {
        return 0.0;
    }
    let whole = x.floor();
    let f = x - whole;
    let frac = 1.0 + f * (0.695_65 + f * (0.226_1 + f * 0.078_25));
    frac * f32::from_bits(((whole as i32 + 127) as u32) << 23)
}

/// 10 log10(power), within 0.01 dB.
pub(crate) fn power_to_db(power: f32) -> f32 {
    if power < f32::MIN_POSITIVE {
        return f32::NEG_INFINITY;
    }
    let bits = power.to_bits();
    let whole = (bits >> 23) as i32 - 127;
    // From 1 up to 2.
    let m = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000) - 1.0;
    let frac = m * (1.438_95 + m * (-0.677_24 + m * (0.318_6 - m * 0.080_31)));
    (whole as f32 + frac) * (10.0 / std::f32::consts::LOG2_10)
}

/// For each row of a tile, the mean power of the `rows` rows around it, in dB.
/// `dbs` has `width` values for each row, and `gains` has the dB to add to each
/// row first. The mean of rows with a steady noise has the noise's level, so
/// the background stays as bright as without averaging.
pub fn average_rows(dbs: &[f32], width: usize, gains: &[f32], rows: usize) -> Vec<f32> {
    if width == 0 {
        return Vec::new();
    }
    let height = dbs.len() / width;
    let power: Vec<f32> = dbs
        .chunks_exact(width)
        .zip(gains)
        .flat_map(|(row, gain)| {
            row.iter().map(move |db| db_to_power(db + gain))
        })
        .collect();
    let row = |i: usize| &power[i * width..(i + 1) * width];

    let (above, below) = ((rows - 1) / 2, rows / 2);
    // f64, so that a quiet row after a loud one is not lost in rounding.
    let mut sums = vec![0.0f64; width];
    for i in 0..below.min(height) {
        for (sum, p) in sums.iter_mut().zip(row(i)) {
            *sum += f64::from(*p);
        }
    }
    let mut out = Vec::with_capacity(width * height);
    for i in 0..height {
        if i + below < height {
            for (sum, p) in sums.iter_mut().zip(row(i + below)) {
                *sum += f64::from(*p);
            }
        }
        if i > above {
            for (sum, p) in sums.iter_mut().zip(row(i - above - 1)) {
                *sum -= f64::from(*p);
            }
        }
        let count = (i + below).min(height - 1) - i.saturating_sub(above) + 1;
        let scale = 1.0 / count as f64;
        out.extend(
            sums.iter()
                .map(|sum| power_to_db((sum * scale) as f32)),
        );
    }
    out
}

/// The rows of a spectrogram column that each pixel of a live view shows, from
/// the top pixel to the bottom one. Row 0 is 0 Hz.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PixelRows(Vec<Range<usize>>);

impl PixelRows {
    /// `pixels` pixels that show the frequencies from `lo` (bottom) to `hi`
    /// (top), as shares of the highest frequency, of columns with `rows` rows.
    /// With fewer than 2 rows for a pixel each pixel shows 1 row
    /// ([`rows_to_average`]).
    pub fn new(pixels: usize, lo: f64, hi: f64, rows: usize) -> Self {
        let Some(last) = rows.checked_sub(1) else {
            return PixelRows::default();
        };
        let average = rows_to_average((hi - lo) * rows as f64 / pixels as f64);
        // The row at `at` pixels from the top.
        let row = |at: f64| {
            let share = hi - at / pixels as f64 * (hi - lo);
            (share * rows as f64).floor().clamp(0.0, last as f64) as usize
        };
        PixelRows(
            (0..pixels)
                .map(|y| {
                    if average == 1 {
                        let only = row(y as f64);
                        return only..only + 1;
                    }
                    let middle = row(y as f64 + 0.5);
                    middle.saturating_sub((average - 1) / 2)..(middle + average / 2 + 1).min(rows)
                })
                .collect(),
        )
    }

    /// The magnitude each pixel shows of `columns`, which are drawn in the same
    /// column of pixels: the mean over the columns of the mean power of the
    /// pixel's rows. `out` is cleared first.
    pub fn magnitudes<'a>(&self, columns: impl Iterator<Item = &'a [f32]>, out: &mut Vec<f32>) {
        out.clear();
        out.resize(self.0.len(), 0.0);
        let mut count = 0usize;
        for column in columns {
            count += 1;
            for (sum, rows) in out.iter_mut().zip(&self.0) {
                let shown = &column[rows.clone()];
                *sum += match shown {
                    [only] => *only,
                    _ => (shown.iter().map(|m| m * m).sum::<f32>() / shown.len() as f32).sqrt(),
                };
            }
        }
        if count > 1 {
            for sum in out {
                *sum /= count as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_conversions_are_close_to_the_exact_ones() {
        for i in -20_000..4_000 {
            let db = i as f32 / 100.0;
            let power = 10f32.powf(db / 10.0);
            let there = 10.0 * (db_to_power(db) / power).log10();
            assert!(there.abs() < 0.01, "{db} dB: {there}");
            let back = power_to_db(power) - db;
            assert!(back.abs() < 0.01, "{db} dB: {back}");
        }
        for silence in [f32::NEG_INFINITY, f32::NAN, -500.0] {
            assert_eq!(db_to_power(silence), 0.0);
        }
        assert_eq!(power_to_db(0.0), f32::NEG_INFINITY);
        assert_eq!(power_to_db(-1e-20), f32::NEG_INFINITY);
    }

    #[test]
    fn the_number_of_rows_is_at_least_the_rows_of_a_pixel() {
        let picked: Vec<usize> = [0.5, 1.74, 2.0, 2.1, 3.5, 5.1, 6.9, 12.5, 41.0]
            .map(rows_to_average)
            .to_vec();
        assert_eq!(picked, [1, 1, 2, 3, 4, 6, 8, 16, 48]);
        assert_eq!(rows_to_average(f64::NAN), 1);
        assert_eq!(rows_to_average(f64::INFINITY), 1);
    }

    #[test]
    fn each_row_is_the_mean_power_of_the_rows_around_it() {
        // One column: silence, with one row at 0 dB.
        let mut dbs = vec![f32::NEG_INFINITY; 12];
        dbs[5] = 0.0;
        let got = average_rows(&dbs, 1, &[0.0; 12], 4);
        let quarter = 10.0 * 0.25f32.log10();
        for (i, db) in got.iter().enumerate() {
            // Rows i - 1 to i + 2.
            if (3..=6).contains(&i) {
                assert!((db - quarter).abs() < 1e-3, "row {i}: {db}");
            } else {
                assert!(*db < -120.0, "row {i}: {db}");
            }
        }
    }

    #[test]
    fn an_even_level_stays_the_same_up_to_the_edges() {
        let dbs = vec![-70.0f32; 9 * 3];
        // A gain that differs between rows is added before averaging.
        let gains = [10.0f32; 9];
        for rows in [2, 3, 8, 32] {
            for db in average_rows(&dbs, 3, &gains, rows) {
                assert!((db + 60.0).abs() < 1e-3, "{rows} rows: {db}");
            }
        }
    }

    #[test]
    fn a_quiet_row_after_a_loud_one_keeps_its_level() {
        let mut dbs = vec![-110.0f32; 40];
        dbs[10] = 0.0;
        let got = average_rows(&dbs, 1, &[0.0; 40], 4);
        assert!((got[30] + 110.0).abs() < 0.01, "{}", got[30]);
    }

    #[test]
    fn a_tone_is_in_the_picture_wherever_it_is() {
        // A tone as a Hann window shows it, over noise at -60 dB, in 1025 rows
        // drawn 200 pixels high.
        let rows_per_px = 1025.0 / 200.0;
        let rows = rows_to_average(rows_per_px);
        for tone in 400..420 {
            let mut dbs = vec![-60.0f32; 1025];
            dbs[tone] = 0.0;
            dbs[tone - 1] = -6.0;
            dbs[tone + 1] = -6.0;
            let averaged = average_rows(&dbs, 1, &[0.0; 1025], rows);
            let drawn = (0..200)
                .map(|y| averaged[((y as f64 + 0.5) * rows_per_px) as usize])
                .fold(f32::MIN, f32::max);
            assert!(drawn > -9.0, "tone in row {tone}: {drawn} dB");
        }
    }

    fn magnitudes(pixels: &PixelRows, columns: &[&[f32]]) -> Vec<f32> {
        let mut out = vec![9.0; 3];
        pixels.magnitudes(columns.iter().copied(), &mut out);
        out
    }

    #[test]
    fn a_live_tone_is_in_the_picture_wherever_it_is() {
        // 1025 rows drawn 71 pixels high, as in the live overview.
        let pixels = PixelRows::new(71, 0.0, 1.0, 1025);
        for tone in 400..430 {
            let mut column = vec![0.001f32; 1025];
            column[tone] = 1.0;
            column[tone - 1] = 0.5;
            column[tone + 1] = 0.5;
            let drawn = magnitudes(&pixels, &[&column]).into_iter().fold(0.0, f32::max);
            // The tone's power is spread over at most 16 rows, of which at
            // least two thirds is in one pixel.
            assert!(drawn > 0.24, "tone in row {tone}: {drawn}");
        }
    }

    #[test]
    fn every_row_is_in_some_pixel() {
        for (pixels, lo, hi, rows) in [(71, 0.0, 1.0, 1025), (223, 0.0, 1.0, 1025), (100, 0.2, 0.7, 4097)] {
            let mut seen = vec![false; rows];
            for r in PixelRows::new(pixels, lo, hi, rows).0 {
                assert!(r.start < r.end && r.end <= rows, "{r:?}");
                seen[r].fill(true);
            }
            let shown = (lo * rows as f64).ceil() as usize..(hi * rows as f64) as usize;
            assert!(seen[shown].iter().all(|s| *s), "{pixels} pixels of {rows} rows");
        }
    }

    #[test]
    fn with_less_than_two_rows_a_pixel_shows_one_row() {
        // 1025 rows drawn 590 pixels high.
        let pixels = PixelRows::new(590, 0.0, 1.0, 1025);
        let a: Vec<f32> = (0..1025).map(|i| i as f32 * 0.37).collect();
        let b: Vec<f32> = (0..1025).map(|i| (i as f32).sin().abs()).collect();
        let got = magnitudes(&pixels, &[&a, &b]);
        assert_eq!(got.len(), 590);
        for (y, m) in got.into_iter().enumerate() {
            let row = (((1.0 - y as f64 / 590.0) * 1025.0).floor() as usize).min(1024);
            assert_eq!(m, (a[row] + b[row]) / 2.0, "pixel {y}");
        }
        assert_eq!(magnitudes(&pixels, &[&a])[589], a[1]);
    }

    #[test]
    fn an_even_live_level_stays_the_same() {
        let column = vec![0.25f32; 1025];
        for pixels in [40, 71, 223, 349] {
            for m in magnitudes(&PixelRows::new(pixels, 0.0, 1.0, 1025), &[&column, &column]) {
                assert!((m - 0.25).abs() < 1e-5, "{pixels} pixels: {m}");
            }
        }
        assert!(magnitudes(&PixelRows::new(10, 0.0, 1.0, 0), &[]).is_empty());
    }
}
