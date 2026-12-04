//! Computing the live view's kept columns again after a change of FFT size.
//!
//! When FFT Size changes to or from Dual FFT while listening or recording,
//! `live_waterfall::set_fft_size` resamples the columns it holds to the new
//! row count. A [`Recompute`] then replaces those columns with ones computed
//! at the new size, for the part of the history whose audio the live buffer
//! still holds: all of it for a recording kept in memory, the last seconds
//! (the pre-roll setting plus 2 s) when only listening or when the recording
//! streams to disk. It works newest column first, a few milliseconds per tick
//! of the live processing loop, which owns the buffer, so buffer trims
//! happen only between steps.

use crate::canvas::live_waterfall::{self, RowChange};
use crate::dsp::fft::compute_centred_stft_columns;
use crate::dsp::two_size;
use oversample_core::canvas::column_ring::{first_exact_plain_column, first_exact_two_size_column};

/// Columns computed between two checks of the time budget.
const CHUNK_COLUMNS: usize = 16;
/// Most columns computed in one step when the clock is not available.
const MAX_COLUMNS_WITHOUT_CLOCK: usize = 512;

/// How the live loop makes its columns, as `spawn_live_processing_loop` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColumnKind {
    /// `compute_centred_stft_columns` at this FFT size.
    Plain { fft_size: usize },
    /// `two_size::compute_centred_two_size_columns` with this short window.
    TwoSize { short: usize },
}

impl ColumnKind {
    /// Columns of a live buffer of `len` samples that the live loop has
    /// added or will add without waiting for more samples (the loop's own
    /// counts, not `fft::stft_column_count`).
    fn settled(self, len: usize, hop: usize) -> usize {
        match self {
            ColumnKind::Plain { fft_size } => {
                if len < fft_size {
                    0
                } else {
                    (len - fft_size) / hop + 1
                }
            }
            ColumnKind::TwoSize { short } => two_size::settled_columns(len, hop, short),
        }
    }

    /// First buffer column computed the same as over the whole input once
    /// samples have been dropped from the start of the buffer.
    fn first_exact(self, hop: usize) -> usize {
        match self {
            ColumnKind::Plain { fft_size } => first_exact_plain_column(fft_size, hop),
            ColumnKind::TwoSize { short } => first_exact_two_size_column(short, hop),
        }
    }

    fn compute(
        self,
        samples: &[f32],
        sample_rate: u32,
        hop: usize,
        first: usize,
        count: usize,
    ) -> Vec<crate::types::SpectrogramColumn> {
        match self {
            ColumnKind::Plain { fft_size } => {
                compute_centred_stft_columns(samples, sample_rate, fft_size, hop, first, count)
            }
            ColumnKind::TwoSize { short } => two_size::compute_centred_two_size_columns(
                samples,
                sample_rate,
                hop,
                short,
                first,
                count,
            ),
        }
    }
}

/// What a [`Recompute::step`] did.
pub(crate) struct Step {
    /// Columns were replaced, so the view should be drawn again.
    pub replaced: bool,
    /// Columns are left to compute: call `step` again on a later tick.
    pub pending: bool,
}

/// Columns of the live waterfall still to be computed again at the new FFT
/// size, by absolute column index.
pub(crate) struct Recompute {
    layout_gen: u64,
    kind: ColumnKind,
    /// Oldest column to compute again.
    oldest: usize,
    /// Columns before this one are still to be computed again.
    next_end: usize,
}

impl Recompute {
    /// A recompute of the columns `change` reports, made with `kind`.
    pub fn new(change: RowChange, kind: ColumnKind) -> Self {
        Self {
            layout_gen: change.layout_gen,
            kind,
            oldest: change.oldest,
            next_end: change.end,
        }
    }

    /// Compute columns again, newest first, until `budget_ms` has passed by
    /// `now()` or no column is left whose audio `samples` holds. Buffer
    /// column `b` of `samples` is waterfall column `col_base + b`.
    pub fn step(
        &mut self,
        samples: &[f32],
        col_base: usize,
        sample_rate: u32,
        hop: usize,
        now: impl Fn() -> Option<f64>,
        budget_ms: f64,
    ) -> Step {
        let done = |replaced| Step {
            replaced,
            pending: false,
        };
        let Some((kept_oldest, _)) = live_waterfall::kept_columns() else {
            return done(false);
        };
        // Columns whose windows read samples already dropped from the buffer
        // keep their resampled values. Until the first trim the buffer starts
        // where the session did, as when the columns were first made.
        let first_exact = if col_base == 0 {
            0
        } else {
            self.kind.first_exact(hop)
        };
        let lo = self.oldest.max(kept_oldest).max(col_base + first_exact);
        if self.next_end <= lo {
            return done(false);
        }
        // Plain to Dual FFT: the newest columns need samples that have not
        // arrived yet. Wait for them, so the order stays newest first.
        if self.next_end > col_base + self.kind.settled(samples.len(), hop) {
            return Step {
                replaced: false,
                pending: true,
            };
        }
        let start_ms = now();
        let mut columns = 0;
        let mut replaced = false;
        while self.next_end > lo {
            let spent = match (start_ms, now()) {
                (Some(a), Some(b)) => b - a >= budget_ms,
                _ => columns >= MAX_COLUMNS_WITHOUT_CLOCK,
            };
            if spent {
                return Step {
                    replaced,
                    pending: true,
                };
            }
            let count = CHUNK_COLUMNS.min(self.next_end - lo);
            let first = self.next_end - count;
            let cols = self
                .kind
                .compute(samples, sample_rate, hop, first - col_base, count);
            if cols.len() != count
                || !live_waterfall::replace_columns(self.layout_gen, first, &cols)
            {
                return done(replaced);
            }
            replaced = true;
            columns += count;
            self.next_end = first;
        }
        done(replaced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oversample_core::canvas::column_ring::resample_rows;
    use oversample_core::dsp::spectrum_level::full_scale_db;

    const RATE: u32 = 192_000;
    const HOP: usize = 256;

    /// A sweep with a click, so the Dual FFT click rule matters.
    fn signal(len: usize) -> Vec<f32> {
        let mut s: Vec<f32> = (0..len)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                (0.3 * (2.0 * std::f64::consts::PI * (20_000.0 + 150_000.0 * t) * t).sin()) as f32
            })
            .collect();
        for v in &mut s[30_000..30_008] {
            *v += 0.8;
        }
        s
    }

    fn close(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(x, y)| (x - y).abs() <= 1e-4 * y.abs().max(1e-2))
    }

    /// Plain columns pushed live, the buffer trimmed, then FFT Size changed
    /// to Dual FFT: the recompute waits for the samples the newest Dual FFT
    /// columns need, then gives every column whose audio is still held the
    /// same values as Dual FFT over the whole input, and leaves older columns
    /// resampled. After another change, the old recompute writes nothing.
    #[test]
    fn plain_to_dual_recompute_places_columns() {
        let all = signal(80_000);
        // Samples received when FFT Size changes.
        let received = 60_000;
        let plain = ColumnKind::Plain { fft_size: 1024 };
        let dual = ColumnKind::TwoSize { short: 512 };
        let n_plain = plain.settled(received, HOP);

        live_waterfall::create(1024, HOP, RATE, false);
        let plain_cols =
            compute_centred_stft_columns(&all[..received], RATE, 1024, HOP, 0, n_plain);
        live_waterfall::push_columns(&plain_cols);

        // The buffer has lost its first 40 hops.
        let col_base = 40;
        let change = live_waterfall::set_fft_size(2048).unwrap();
        assert_eq!(change.end, n_plain);
        assert_eq!(change.oldest, 0);
        let mut job = Recompute::new(change, dual);
        let mut stale_job = Recompute::new(change, dual);
        let no_clock = || None;

        // Not enough samples yet for the newest Dual FFT columns.
        let step = job.step(
            &all[col_base * HOP..received],
            col_base,
            RATE,
            HOP,
            no_clock,
            10.0,
        );
        assert!(step.pending && !step.replaced);

        // More samples arrive.
        let received = received + 20 * HOP;
        let buffer = &all[col_base * HOP..received];
        assert!(col_base + dual.settled(buffer.len(), HOP) >= change.end);
        let mut steps = 0;
        loop {
            let step = job.step(buffer, col_base, RATE, HOP, no_clock, 10.0);
            steps += 1;
            if !step.pending {
                break;
            }
            assert!(steps < 100);
        }

        let first_exact = col_base + dual.first_exact(HOP);
        let whole = two_size::compute_centred_two_size_columns(&all, RATE, HOP, 512, 0, change.end);
        for c in first_exact..change.end {
            let got = live_waterfall::column_copy(c).unwrap();
            assert!(
                close(&got, &whole[c].magnitudes),
                "column {c} not recomputed"
            );
        }
        let scale = 10f32.powf((full_scale_db(2048) - full_scale_db(1024)) / 20.0);
        for c in 0..first_exact {
            let got = live_waterfall::column_copy(c).unwrap();
            let mut want = vec![0.0; 1025];
            resample_rows(&plain_cols[c].magnitudes, &mut want, scale);
            assert_eq!(got, want, "column {c} should stay resampled");
        }

        // FFT Size changes back: the first recompute is out of date.
        let before = live_waterfall::column_copy(change.end - 1).unwrap();
        live_waterfall::set_fft_size(1024).unwrap();
        let step = stale_job.step(buffer, col_base, RATE, HOP, no_clock, 10.0);
        assert!(!step.replaced && !step.pending);
        let mut want = vec![0.0; 513];
        resample_rows(&before, &mut want, 1.0 / scale);
        assert_eq!(live_waterfall::column_copy(change.end - 1).unwrap(), want);
    }
}
