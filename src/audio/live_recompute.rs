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
