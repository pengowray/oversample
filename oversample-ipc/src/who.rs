//! Which classes BirdNET+ V3.0 hears in a 3 s window, for the Garden (`js/garden/`): for
//! each of the surest ones, how near each 1/3 s and each of 7 frequency bands is to the best
//! one for it. Together they say where in the spectrogram a source is, so that two sources
//! at the same time can be told apart. How it was tried out: `research/salience/sources.py`.
//!
//! The worker gives a flat list of [`LEN`] values, and `js/garden/listen.js` reads it.

use crate::classifier::V3_STEPS;
use crate::layers::{BANDS as ROWS, TEXTURE_GRID};
use crate::salient;

/// Classes given for a window, at most, and the least confidence of one.
pub const TOP: usize = 24;
pub const LEAST: f32 = 0.03;
/// The model's frequency bands (`V3_BANDS_HZ`).
pub const BANDS: usize = 7;
/// Values of a class: its number, its confidence in the window, then 0 to 1 for each step
/// and each band. A number of -1: there are no more.
pub const VALUES: usize = 2 + V3_STEPS + BANDS;
/// Columns of the texture grid in a window.
pub const COLS: usize = TEXTURE_GRID.1[2];
/// How much each cell is a tone: for each column, [`ROWS`] bands. `crate::layers` has the
/// other textures.
pub const TONES: usize = COLS * ROWS;
/// The classes, the tones, then the values of [`salient`].
pub const LEN: usize = TOP * VALUES + TONES + salient::LEN;

/// One class of a window.
pub struct Heard {
    pub class: usize,
    pub confidence: f32,
    /// Its scores before the sigmoid. `None`: no sound.
    pub steps: [Option<f32>; V3_STEPS],
    pub bands: [f32; BANDS],
}

/// 1 where a score is near the best one, 0 where it is `within` under it or more.
fn near(score: f32, best: f32, within: f32, steep: f32) -> f32 {
    1.0 / (1.0 + (-(score - best + within) * steep).exp())
}

/// The flat list of a window. `tones`: [`TONES`] values, `salient`: [`salient::LEN`].
pub fn flat(heard: &[Heard], tones: &[f32], salient: &[f32]) -> Vec<f32> {
    let mut out = Vec::with_capacity(LEN);
    for h in heard.iter().take(TOP) {
        let best = h.steps.iter().flatten().fold(f32::MIN, |a, &b| a.max(b));
        let top = h.bands.iter().fold(f32::MIN, |a, &b| a.max(b));
        out.extend([h.class as f32, h.confidence]);
        out.extend(h.steps.map(|s| s.map_or(0.0, |s| near(s, best, 2.0, 2.0))));
        out.extend(h.bands.map(|s| near(s, top, 3.0, 1.0)));
    }
    while out.len() < TOP * VALUES {
        out.extend([-1.0; VALUES]);
    }
    out.extend(tones);
    out.resize(TOP * VALUES + TONES, 0.0);
    out.extend(salient);
    out.resize(LEN, 0.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_is_near_its_best_step_and_band() {
        let mut steps = [Some(-5.0); V3_STEPS];
        steps[3] = Some(2.0);
        steps[8] = None;
        let mut bands = [-6.0; BANDS];
        bands[2] = 1.0;
        let all = flat(
            &[Heard {
                class: 11_000,
                confidence: 0.8,
                steps,
                bands,
            }],
            &[0.5; TONES],
            &[0.25; salient::LEN],
        );
        assert_eq!(all.len(), LEN);
        assert_eq!(&all[..2], &[11_000.0, 0.8]);
        assert!(all[2 + 3] > 0.95 && all[2] < 0.01 && all[2 + 8] == 0.0);
        assert!(all[2 + V3_STEPS + 2] > 0.9 && all[2 + V3_STEPS] < 0.05);
        assert_eq!((all[VALUES], all[TOP * VALUES + TONES - 1]), (-1.0, 0.5));
        assert_eq!(all[LEN - 1], 0.25);
    }
}
