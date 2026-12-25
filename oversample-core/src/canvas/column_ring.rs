//! Spectrogram columns kept in a circular buffer, for the live view.
//!
//! The live view keeps the newest columns of the input in a [`ColumnRing`].
//! Every column has the same number of rows (`fft_size / 2 + 1`). When the
//! live view changes FFT size, [`ColumnRing::set_rows`] resamples the kept
//! columns to the new number of rows (see [`resample_rows`]), so the history
//! stays visible; the caller can then replace columns with ones computed at
//! the new size ([`ColumnRing::replace`]) where it still has their audio.
//!
//! Columns are addressed by their absolute index: the first column pushed is
//! 0, and the index keeps counting after old columns are overwritten.

use crate::dsp::fft::centre_lead;

/// Resample one column of `src.len()` rows into `dst.len()` rows, both
/// spanning 0 Hz to Nyquist (row `i` of `n` rows is at `i / (n - 1)` of
/// Nyquist), and multiply by `scale`.
///
/// With more rows (513 to 1025), the new rows are linearly interpolated, so
/// every second row of the result is a row of `src`. With fewer rows (1025 to
/// 513), each row takes the largest `src` row within half a row spacing of
/// it, so a narrow peak between two of the new rows keeps its level.
pub fn resample_rows(src: &[f32], dst: &mut [f32], scale: f32) {
    let n = src.len();
    let m = dst.len();
    if m == 0 {
        return;
    }
    if n == 0 {
        dst.fill(0.0);
        return;
    }
    if n == m {
        for (d, &s) in dst.iter_mut().zip(src) {
            *d = s * scale;
        }
        return;
    }
    if n == 1 || m == 1 {
        let v = src.iter().fold(0.0f32, |a, &b| a.max(b));
        dst.fill(v * scale);
        return;
    }
    // Twice or half the rows (513 and 1025): the same rule without the
    // position arithmetic, which is most of the time of the general case.
    if m == 2 * n - 1 {
        for (i, pair) in src.windows(2).enumerate() {
            dst[2 * i] = pair[0] * scale;
            dst[2 * i + 1] = (pair[0] + pair[1]) * 0.5 * scale;
        }
        dst[m - 1] = src[n - 1] * scale;
        return;
    }
    if n == 2 * m - 1 {
        dst[0] = src[0].max(src[1]) * scale;
        for (j, d) in dst.iter_mut().enumerate().skip(1).take(m - 2) {
            *d = src[2 * j - 1].max(src[2 * j]).max(src[2 * j + 1]) * scale;
        }
        dst[m - 1] = src[n - 2].max(src[n - 1]) * scale;
        return;
    }
    // Position of dst row j in src rows.
    let step = (n - 1) as f64 / (m - 1) as f64;
    if m > n {
        for (j, d) in dst.iter_mut().enumerate() {
            let pos = j as f64 * step;
            let i = (pos.floor() as usize).min(n - 1);
            let frac = (pos - i as f64) as f32;
            let v = if i + 1 < n && frac > 0.0 {
                src[i] + (src[i + 1] - src[i]) * frac
            } else {
                src[i]
            };
            *d = v * scale;
        }
    } else {
        let half = step / 2.0;
        for (j, d) in dst.iter_mut().enumerate() {
            let centre = j as f64 * step;
            let lo = ((centre - half).ceil().max(0.0) as usize).min(n - 1);
            let hi = ((centre + half).floor() as usize).min(n - 1);
            let v = src[lo..=hi.max(lo)]
                .iter()
                .fold(f32::NEG_INFINITY, |a, &b| a.max(b));
            *d = v * scale;
        }
    }
}

/// Spectrogram columns in a circular buffer: the newest `capacity` columns
/// pushed, each of `rows` values.
pub struct ColumnRing {
    /// `values[slot * rows .. (slot + 1) * rows]` is the column whose absolute
    /// index is `slot` modulo `capacity`.
    values: Vec<f32>,
    rows: usize,
    capacity: usize,
    /// Columns pushed so far: the absolute index of the next column.
    total: usize,
    /// No column before this one is kept, even when `capacity` would allow
    /// it (set when the capacity grows).
    first_kept: usize,
    /// Largest value pushed or kept.
    max_value: f32,
}

impl ColumnRing {
    /// An empty ring of `capacity` columns of `rows` values.
    pub fn new(rows: usize, capacity: usize) -> Self {
        let rows = rows.max(1);
        let capacity = capacity.max(1);
        Self {
            values: vec![0.0; rows * capacity],
            rows,
            capacity,
            total: 0,
            first_kept: 0,
            max_value: 0.0,
        }
    }

    /// Values in each column.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Most columns the ring keeps.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Columns pushed so far, which is also the absolute index of the next
    /// column.
    pub fn total(&self) -> usize {
        self.total
    }

    /// Absolute index of the oldest column kept.
    pub fn oldest(&self) -> usize {
        self.first_kept
            .max(self.total.saturating_sub(self.capacity))
            .min(self.total)
    }

    /// Number of columns kept: `total() - oldest()`.
    pub fn len(&self) -> usize {
        self.total - self.oldest()
    }

    /// Whether no column is kept.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Largest value among the columns pushed or kept.
    pub fn max_value(&self) -> f32 {
        self.max_value
    }

    /// The column with absolute index `col`. The caller makes sure it is
    /// kept (`oldest() <= col < total()`); for other columns this returns
    /// whatever its slot holds.
    #[inline]
    pub fn column(&self, col: usize) -> &[f32] {
        let at = (col % self.capacity) * self.rows;
        &self.values[at..at + self.rows]
    }

    /// Add a column after the newest one. Values past `rows()` are dropped;
    /// missing ones are 0.
    pub fn push(&mut self, col: &[f32]) {
        let slot = self.total % self.capacity;
        self.write_slot(slot, col);
        self.total += 1;
    }

    /// Go on `count` columns without values. No column before the new
    /// `total()` is kept.
    pub fn skip(&mut self, count: usize) {
        self.total += count;
        self.first_kept = self.total;
    }

    /// Replace the kept column with absolute index `col`. Returns false, and
    /// changes nothing, when that column is not kept.
    pub fn replace(&mut self, col: usize, values: &[f32]) -> bool {
        if col < self.oldest() || col >= self.total {
            return false;
        }
        self.write_slot(col % self.capacity, values);
        true
    }

    fn write_slot(&mut self, slot: usize, col: &[f32]) {
        let at = slot * self.rows;
        let dst = &mut self.values[at..at + self.rows];
        let n = col.len().min(dst.len());
        dst[..n].copy_from_slice(&col[..n]);
        dst[n..].fill(0.0);
        for &v in &col[..n] {
            if v > self.max_value {
                self.max_value = v;
            }
        }
    }

    /// Change the ring to `capacity` columns of `rows` values. The kept
    /// columns are resampled to the new number of rows and multiplied by
    /// `scale` ([`resample_rows`]); when the new capacity is smaller, only
    /// the newest `capacity` of them are kept. The absolute column indexes,
    /// and so `total()`, do not change.
    pub fn set_rows(&mut self, rows: usize, capacity: usize, scale: f32) {
        let rows = rows.max(1);
        let capacity = capacity.max(1);
        if rows == self.rows && capacity == self.capacity {
            if scale != 1.0 {
                self.values.iter_mut().for_each(|v| *v *= scale);
                self.max_value *= scale;
            }
            return;
        }
        let first = self.oldest().max(self.total.saturating_sub(capacity));
        let old_rows = self.rows;
        let mut max_value = 0.0f32;
        if capacity == self.capacity {
            // Same slots: convert in place. Shrinking needs no second
            // buffer; growing, `resize` may still move the buffer, which
            // holds the old and new ones for the copy. Growing, slot s's new
            // place starts at or after the old places of slots below s, so
            // slots go from the last down; shrinking, the other way round.
            let mut tmp = vec![0.0f32; old_rows];
            let mut convert = |values: &mut Vec<f32>, col: usize| {
                let slot = col % capacity;
                tmp.copy_from_slice(&values[slot * old_rows..(slot + 1) * old_rows]);
                let dst = &mut values[slot * rows..(slot + 1) * rows];
                resample_rows(&tmp, dst, scale);
                for &v in dst.iter() {
                    max_value = max_value.max(v);
                }
            };
            // Kept columns ordered by slot.
            let mut cols: Vec<usize> = (first..self.total).collect();
            cols.sort_unstable_by_key(|&c| c % capacity);
            if rows > old_rows {
                self.values.resize(rows * capacity, 0.0);
                for &c in cols.iter().rev() {
                    convert(&mut self.values, c);
                }
            } else {
                for &c in &cols {
                    convert(&mut self.values, c);
                }
                self.values.truncate(rows * capacity);
                self.values.shrink_to_fit();
            }
        } else {
            // Other slots. Copy the kept columns, at the smaller of the two
            // row counts, to a buffer of just those columns, and free the
            // old buffer before making the new one, so at most the old
            // buffer and the copy, or the copy and the new buffer, are held
            // at once.
            let small = rows.min(old_rows);
            let kept = self.total - first;
            let mut copy = vec![0.0f32; kept * small];
            for (i, c) in (first..self.total).enumerate() {
                let from = (c % self.capacity) * old_rows;
                let src = &self.values[from..from + old_rows];
                let dst = &mut copy[i * small..(i + 1) * small];
                if rows < old_rows {
                    resample_rows(src, dst, scale);
                } else {
                    dst.copy_from_slice(src);
                }
            }
            self.values = Vec::new();
            let mut values = vec![0.0f32; rows * capacity];
            for (i, c) in (first..self.total).enumerate() {
                let src = &copy[i * small..(i + 1) * small];
                let to = (c % capacity) * rows;
                let dst = &mut values[to..to + rows];
                if rows < old_rows {
                    dst.copy_from_slice(src);
                } else {
                    resample_rows(src, dst, scale);
                }
                for &v in dst.iter() {
                    max_value = max_value.max(v);
                }
            }
            self.values = values;
        }
        self.rows = rows;
        self.capacity = capacity;
        self.first_kept = first;
        self.max_value = max_value;
    }
}

/// First column of a live buffer that [`crate::dsp::fft::compute_centred_stft_columns`]
/// computes the same as over the whole input, when samples were dropped from
/// the start of the buffer (a whole number of hops): the first column whose
/// window starts at or after the buffer's first sample.
pub fn first_exact_plain_column(fft_size: usize, hop: usize) -> usize {
    let lead = centre_lead(fft_size, hop).max(0) as usize;
    lead.div_ceil(hop.max(1))
}

/// The same as [`first_exact_plain_column`] for
/// [`crate::dsp::two_size::compute_centred_two_size_columns`]: the 2048
/// window's lead, and [`crate::dsp::two_size::margin_cols`] columns before
/// it for the click rule.
pub fn first_exact_two_size_column(short: usize, hop: usize) -> usize {
    use crate::dsp::two_size::{margin_cols, LONG};
    first_exact_plain_column(LONG, hop) + margin_cols(short, hop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::fft::compute_centred_stft_columns;
    use crate::dsp::spectrum_level::full_scale_db;
    use crate::dsp::two_size::{compute_centred_two_size_columns, short_size_for_hop};

    const RATE: u32 = 192_000;
    const HOP: usize = 256;

    fn tone(freq: f64, amp: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|i| {
                amp * (2.0 * std::f64::consts::PI * freq * i as f64 / RATE as f64).sin() as f32
            })
            .collect()
    }

    fn peak_row(col: &[f32]) -> usize {
        col.iter()
            .enumerate()
            .fold((0, f32::MIN), |b, (i, &v)| if v > b.1 { (i, v) } else { b })
            .0
    }

    fn row_hz(row: usize, rows: usize) -> f64 {
        row as f64 * (RATE as f64 / 2.0) / (rows - 1) as f64
    }

    fn db(v: f32) -> f32 {
        20.0 * v.log10()
    }

    /// Scale that keeps a full-scale tone at the same dBFS when columns of
    /// `from` points become columns of `to` points.
    fn level_scale(from: usize, to: usize) -> f32 {
        10f32.powf((full_scale_db(to) - full_scale_db(from)) / 20.0)
    }

    /// A tone's peak stays at the same frequency, and at about the same
    /// level, when 513 rows become 1025 and when 1025 become 513, for tones
    /// on a bin and between bins.
    #[test]
    fn resampled_tone_keeps_frequency_and_level() {
        let len = 8192;
        // On a 1024 bin (also a 2048 bin), on an odd 2048 bin (between two
        // 1024 bins), and between two 2048 bins.
        for &freq in &[30_000.0, 30_093.75, 41_234.0] {
            let samples = tone(freq, 0.5, len);
            let c1024 = &compute_centred_stft_columns(&samples, RATE, 1024, HOP, 10, 1)[0];
            let c2048 = &compute_centred_stft_columns(&samples, RATE, 2048, HOP, 10, 1)[0];

            // 513 to 1025.
            let mut up = vec![0.0; 1025];
            resample_rows(&c1024.magnitudes, &mut up, level_scale(1024, 2048));
            let up_hz = row_hz(peak_row(&up), 1025);
            let src_hz = row_hz(peak_row(&c1024.magnitudes), 513);
            assert!(
                (up_hz - src_hz).abs() < 1e-6,
                "{freq} Hz: 1025-row peak at {up_hz} Hz, 513-row peak at {src_hz} Hz"
            );
            assert!((up_hz - freq).abs() <= RATE as f64 / 1024.0);
            let up_db = db(up[peak_row(&up)]) - full_scale_db(2048);
            let src_db = db(c1024.magnitudes[peak_row(&c1024.magnitudes)]) - full_scale_db(1024);
            assert!((up_db - src_db).abs() < 0.01, "{up_db} vs {src_db} dBFS");

            // 1025 to 513.
            let mut down = vec![0.0; 513];
            resample_rows(&c2048.magnitudes, &mut down, level_scale(2048, 1024));
            let down_hz = row_hz(peak_row(&down), 513);
            let src_hz = row_hz(peak_row(&c2048.magnitudes), 1025);
            // Within half a 513-row spacing of the 1025-row peak.
            assert!(
                (down_hz - src_hz).abs() <= RATE as f64 / 2048.0 + 1e-6,
                "{freq} Hz: 513-row peak at {down_hz} Hz, 1025-row peak at {src_hz} Hz"
            );
            let down_db = db(down[peak_row(&down)]) - full_scale_db(1024);
            let src_db = db(c2048.magnitudes[peak_row(&c2048.magnitudes)]) - full_scale_db(2048);
            assert!(
                (down_db - src_db).abs() < 0.01,
                "{down_db} vs {src_db} dBFS"
            );
        }
    }

    /// Row counts other than twice or half: a single peak keeps its value
    /// and lands within half a row spacing of its frequency.
    #[test]
    fn resample_other_row_counts() {
        for &(from, to) in &[(257, 1025), (1025, 257), (513, 700), (700, 513)] {
            for &row in &[0, 1, from / 3, from / 2 + 1, from - 2, from - 1] {
                let mut src = vec![0.01f32; from];
                src[row] = 1.0;
                let mut dst = vec![0.0f32; to];
                resample_rows(&src, &mut dst, 2.0);
                let got = row_hz(peak_row(&dst), to);
                let want = row_hz(row, from);
                let spacing = RATE as f64 / 2.0 / (to - 1) as f64;
                assert!(
                    (got - want).abs() <= spacing / 2.0 + 1e-6,
                    "{from} to {to} rows, row {row}: peak at {got} Hz, was {want} Hz"
                );
                if to < from {
                    assert_eq!(dst[peak_row(&dst)], 2.0, "{from} to {to}, row {row}");
                }
            }
        }
    }

    fn filled_ring(rows: usize, capacity: usize, pushes: usize) -> ColumnRing {
        let mut ring = ColumnRing::new(rows, capacity);
        for c in 0..pushes {
            // Each column has one peak whose row depends on the column.
            let mut col = vec![0.0f32; rows];
            col[(c * 2) % rows] = 1.0 + c as f32;
            ring.push(&col);
        }
        ring
    }

    /// Changing the number of rows keeps the column count, the absolute
    /// indexes and each column's content (its peak), at the same capacity
    /// and at a smaller or larger one, after the buffer has wrapped.
    #[test]
    fn set_rows_keeps_columns() {
        for &(capacity, new_capacity, pushes) in &[
            (100, 100, 40),
            (100, 100, 250),
            (100, 50, 250),
            (100, 50, 30),
            (50, 100, 250),
        ] {
            for &(from, to) in &[(513, 1025), (1025, 513)] {
                let mut ring = filled_ring(from, capacity, pushes);
                let total = ring.total();
                let oldest = ring.oldest();
                ring.set_rows(to, new_capacity, 1.0);
                assert_eq!(ring.rows(), to);
                assert_eq!(ring.capacity(), new_capacity);
                assert_eq!(ring.total(), total, "total kept");
                let want_oldest = oldest.max(total.saturating_sub(new_capacity));
                assert_eq!(ring.oldest(), want_oldest, "{capacity}->{new_capacity}");
                for c in ring.oldest()..total {
                    let col = ring.column(c);
                    let want_row = (c * 2) % from;
                    let want = row_hz(want_row, from);
                    let got = row_hz(peak_row(col), to);
                    assert!(
                        (got - want).abs() <= RATE as f64 / 2.0 / (to - 1) as f64 / 2.0 + 1e-6,
                        "column {c}: peak at {got} Hz, was {want} Hz"
                    );
                    assert_eq!(col[peak_row(col)], 1.0 + c as f32);
                }
                assert_eq!(ring.max_value(), total as f32);
                // Pushing after the change carries on from the same index.
                ring.push(&vec![0.5; to]);
                assert_eq!(ring.total(), total + 1);
                assert_eq!(ring.column(total)[0], 0.5);
            }
        }
    }

    /// When the capacity grows, columns that were overwritten before the
    /// change are not counted as kept.
    #[test]
    fn growing_capacity_does_not_claim_lost_columns() {
        let mut ring = filled_ring(513, 50, 120);
        assert_eq!(ring.oldest(), 70);
        ring.set_rows(1025, 100, 1.0);
        assert_eq!(ring.oldest(), 70);
        assert_eq!(ring.len(), 50);
        for _ in 0..30 {
            ring.push(&[0.0; 1025]);
        }
        assert_eq!(ring.oldest(), 70);
        for _ in 0..30 {
            ring.push(&[0.0; 1025]);
        }
        assert_eq!(ring.oldest(), 80);
    }

    #[test]
    fn skipped_columns_are_not_kept() {
        let mut ring = ColumnRing::new(1, 4);
        for v in 0..6 {
            ring.push(&[v as f32]);
        }
        ring.skip(3);
        assert_eq!((ring.oldest(), ring.total()), (9, 9));
        for v in 9..15 {
            ring.push(&[v as f32]);
        }
        assert_eq!((ring.oldest(), ring.total()), (11, 15));
        for v in 11..15 {
            assert_eq!(ring.column(v), [v as f32]);
        }
    }

    #[test]
    fn replace_only_kept_columns() {
        let mut ring = filled_ring(4, 10, 25);
        assert!(!ring.replace(14, &[9.0; 4]), "overwritten column");
        assert!(!ring.replace(25, &[9.0; 4]), "column not pushed yet");
        assert!(ring.replace(15, &[9.0; 4]));
        assert_eq!(ring.column(15), &[9.0; 4]);
        // Its slot is not shared with a newer column.
        assert_eq!(ring.column(24)[(24 * 2) % 4], 25.0);
    }

    /// Columns computed from a buffer whose start was dropped (a whole
    /// number of hops) match the ones computed from the whole input, from
    /// the first exact column on.
    #[test]
    fn suffix_columns_match_from_first_exact_column() {
        let len = 40_000;
        // A sweep with a click, so the dual columns' click rule matters.
        let mut samples: Vec<f32> = (0..len)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                (0.3 * (2.0 * std::f64::consts::PI * (20_000.0 + 200_000.0 * t) * t).sin()) as f32
            })
            .collect();
        for s in &mut samples[20_000..20_010] {
            *s += 0.8;
        }
        let dropped_cols = 30;
        let suffix = &samples[dropped_cols * HOP..];

        let plain_first = first_exact_plain_column(1024, HOP);
        let whole = compute_centred_stft_columns(&samples, RATE, 1024, HOP, 0, 200);
        let part = compute_centred_stft_columns(suffix, RATE, 1024, HOP, plain_first, 100);
        for (i, c) in part.iter().enumerate() {
            assert_eq!(
                c.magnitudes,
                whole[dropped_cols + plain_first + i].magnitudes,
                "plain column {i}"
            );
        }
        // One column earlier reads dropped samples.
        let early = compute_centred_stft_columns(suffix, RATE, 1024, HOP, plain_first - 1, 1);
        assert_ne!(
            early[0].magnitudes,
            whole[dropped_cols + plain_first - 1].magnitudes
        );

        let short = short_size_for_hop(HOP);
        let dual_first = first_exact_two_size_column(short, HOP);
        let whole = compute_centred_two_size_columns(&samples, RATE, HOP, short, 0, 120);
        let part = compute_centred_two_size_columns(
            suffix,
            RATE,
            HOP,
            short,
            dual_first,
            120 - 30 - dual_first,
        );
        assert!(!part.is_empty());
        for (i, c) in part.iter().enumerate() {
            let w = &whole[dropped_cols + dual_first + i].magnitudes;
            for (a, b) in c.magnitudes.iter().zip(w) {
                assert!(
                    (a - b).abs() <= 1e-5 * b.abs().max(1e-3),
                    "dual column {i}: {a} vs {b}"
                );
            }
        }
    }
}
