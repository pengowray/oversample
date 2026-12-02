//! The echo-tail test and `Picked`, the path's choice for one frame. The
//! other rules that drop pitch and formants (HNR limit, bridging, silence,
//! harmonic count, pitch limit) are applied inline in `Setup::run` (mod.rs).

use super::{Setup, TAIL_WINDOW_S};

impl Setup {
    /// Frames that [`TAIL_WINDOW_S`] spans before a frame.
    pub(super) fn tail_frames(&self) -> usize {
        (TAIL_WINDOW_S / self.hop_s).round() as usize
    }

    /// Whether frame `i` is in a sound that is dying away: more than
    /// `drop_db` below the loudest frame of the window and risen less than
    /// `rise_db` since (see `formant_tail_drop_db`). Looks at frames
    /// `i - tail_frames ..= i`, or from frame 0, so the answer depends only
    /// on the samples.
    pub(super) fn dying_away(
        &self,
        i: usize,
        level_at: &impl Fn(usize) -> f32,
        lev_lo: usize,
        drop_db: f32,
        rise_db: f32,
    ) -> bool {
        let lo = i.saturating_sub(self.tail_frames());
        debug_assert!(lo >= lev_lo);
        // The first loudest frame of the window.
        let (peak_at, peak) = (lo..=i).fold((lo, f32::NEG_INFINITY), |acc, j| {
            let l = level_at(j);
            if l > acc.1 {
                (j, l)
            } else {
                acc
            }
        });
        let now = level_at(i);
        if peak - now <= drop_db {
            return false;
        }
        let lowest = (peak_at..=i).map(level_at).fold(f32::INFINITY, f32::min);
        now - lowest < rise_db
    }
}

/// The path's choice for one frame, before the voicing rules.
pub(super) struct Picked {
    pub(super) freq: f64,
    pub(super) r: f64,
    pub(super) hnr: f32,
    /// Voiced on the path and not above the range.
    pub(super) on_path: bool,
    /// `on_path` and HNR at least `min_voiced_hnr_db`.
    pub(super) passes: bool,
}
