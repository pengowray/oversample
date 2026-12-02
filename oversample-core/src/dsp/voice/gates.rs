//! The rules that drop doubtful pitch and formants (steps 6 and 8 of the
//! module doc), and the levels they read: each frame's reference level, the
//! HNR limit with gap bridging, the echo-tail rules and the formant gate.
//! `Setup::run` (mod.rs) works out which frames are needed and solves the
//! pitch path; the functions here decide each frame.

use super::pitch::Candidate;
use super::{Reference, Setup, LEVEL_FLOOR_DB, TAIL_WINDOW_S};

/// Correlations are kept below 1 by this much, which caps HNR at 60 dB.
pub(super) const R_MARGIN: f64 = 1e-6;

impl Setup {
    /// Frames that [`TAIL_WINDOW_S`] spans before a frame.
    pub(super) fn tail_frames(&self) -> usize {
        (TAIL_WINDOW_S / self.hop_s).round() as usize
    }

    /// Whether frame `i` keeps its pitch: it passes `min_voiced_hnr_db` or
    /// is bridged to frames that do (`voiced_bridge_frames`), and it is not
    /// dying away (`pitch_tail_drop_db`, `pitch_tail_rise_db`).
    pub(super) fn voiced(&self, picked: &PickedFrames, levels: &Levels, i: usize) -> bool {
        let chosen = picked.at(i);
        (chosen.passes || (chosen.on_path && picked.bridged(i)))
            && !levels.dying_away(
                i,
                self.tail_frames(),
                self.params.pitch_tail_drop_db,
                self.params.pitch_tail_rise_db,
            )
    }

    /// Whether voiced frame `i`, with `harmonics` harmonics counted, gets
    /// formants: it passes `min_voiced_hnr_db` itself (bridging is not
    /// enough), has at least `formant_min_harmonics` harmonics, is no more
    /// than `silence_db` below its reference level, its pitch is at most
    /// `formant_f0_limit_hz`, and it is not dying away
    /// (`formant_tail_drop_db`, `formant_tail_rise_db`).
    pub(super) fn formants_allowed(
        &self,
        chosen: &Picked,
        harmonics: u32,
        levels: &Levels,
        i: usize,
    ) -> bool {
        chosen.passes
            && harmonics as usize >= self.params.formant_min_harmonics
            && levels.at(i) >= levels.reference_at(i) - self.params.silence_db
            && chosen.freq <= self.params.formant_f0_limit_hz as f64
            && !levels.dying_away(
                i,
                self.tail_frames(),
                self.params.formant_tail_drop_db,
                self.params.formant_tail_rise_db,
            )
    }
}

/// Levels of frames `lo .. lo + values.len()`, in dBFS, and the reference
/// level each frame is compared with.
pub(super) struct Levels {
    lo: usize,
    values: Vec<f32>,
    reference: Reference,
    /// Frames either side that [`Reference::Local`] looks at.
    ref_frames: usize,
    /// The loudest of `values`; [`LEVEL_FLOOR_DB`] when there are none.
    pub(super) whole: f32,
}

impl Levels {
    pub(super) fn new(
        lo: usize,
        values: Vec<f32>,
        reference: Reference,
        ref_frames: usize,
    ) -> Self {
        let whole = values.iter().copied().fold(LEVEL_FLOOR_DB, f32::max);
        Self {
            lo,
            values,
            reference,
            ref_frames,
            whole,
        }
    }

    pub(super) fn at(&self, i: usize) -> f32 {
        self.values[i - self.lo]
    }

    /// The level that frame `i` is `silence_db` below or not: the given
    /// level, the loudest of all the levels, or the loudest within
    /// `ref_frames` either side (only those this holds).
    pub(super) fn reference_at(&self, i: usize) -> f32 {
        match self.reference {
            Reference::Fixed(level) => level,
            Reference::WholeInput => self.whole,
            Reference::Local => {
                let lo = i.saturating_sub(self.ref_frames).max(self.lo);
                let hi = (i + self.ref_frames + 1).min(self.lo + self.values.len());
                (lo..hi).map(|j| self.at(j)).fold(LEVEL_FLOOR_DB, f32::max)
            }
        }
    }

    /// Whether frame `i` is in a sound that is dying away: more than
    /// `drop_db` below the loudest frame of the window and risen less than
    /// `rise_db` since (see `formant_tail_drop_db`). Looks at frames
    /// `i - tail_frames ..= i`, or from frame 0, so the answer depends only
    /// on the samples.
    pub(super) fn dying_away(
        &self,
        i: usize,
        tail_frames: usize,
        drop_db: f32,
        rise_db: f32,
    ) -> bool {
        let lo = i.saturating_sub(tail_frames);
        debug_assert!(lo >= self.lo);
        // The first loudest frame of the window.
        let (peak_at, peak) = (lo..=i).fold((lo, f32::NEG_INFINITY), |acc, j| {
            let l = self.at(j);
            if l > acc.1 {
                (j, l)
            } else {
                acc
            }
        });
        let now = self.at(i);
        if peak - now <= drop_db {
            return false;
        }
        let lowest = (peak_at..=i)
            .map(|j| self.at(j))
            .fold(f32::INFINITY, f32::min);
        now - lowest < rise_db
    }
}

/// The path's choice for one frame, before the voicing rules.
pub(super) struct Picked {
    pub(super) freq: f64,
    pub(super) r: f64,
    pub(super) hnr: f32,
    /// Voiced on the path and not above the range.
    on_path: bool,
    /// `on_path` and HNR at least `min_voiced_hnr_db`.
    passes: bool,
}

impl Picked {
    /// The path's choice `chosen`, with its HNR. It is off the path when
    /// unvoiced or a subharmonic of a pitch above the range
    /// (`above_range_margin`), and passes when on the path with an HNR of at
    /// least `min_hnr` (`min_voiced_hnr_db`).
    pub(super) fn new(chosen: &Candidate, min_hnr: f32) -> Self {
        let r = chosen.r.clamp(R_MARGIN, 1.0 - R_MARGIN);
        let hnr = (10.0 * (r / (1.0 - r)).log10()) as f32;
        let on_path = chosen.freq > 0.0 && !chosen.above_range;
        Picked {
            freq: chosen.freq,
            r: chosen.r,
            hnr,
            on_path,
            passes: on_path && hnr >= min_hnr,
        }
    }
}

/// The path's choices for frames `lo .. lo + picked.len()`.
pub(super) struct PickedFrames {
    lo: usize,
    picked: Vec<Picked>,
    /// `voiced_bridge_frames`.
    bridge: usize,
}

impl PickedFrames {
    pub(super) fn new(lo: usize, picked: Vec<Picked>, bridge: usize) -> Self {
        Self { lo, picked, bridge }
    }

    pub(super) fn at(&self, i: usize) -> &Picked {
        &self.picked[i - self.lo]
    }

    /// The nearest passing frame within `bridge` frames in direction
    /// `step`, reached through frames on the path.
    fn passing_near(&self, i: usize, step: isize) -> Option<usize> {
        let mut j = i as isize;
        for _ in 0..self.bridge {
            j += step;
            if j < self.lo as isize || j >= (self.lo + self.picked.len()) as isize {
                return None;
            }
            let p = self.at(j as usize);
            if !p.on_path {
                return None;
            }
            if p.passes {
                return Some(j as usize);
            }
        }
        None
    }

    /// Whether frame `i` is bridged: on both sides, within `bridge` frames
    /// and through frames on the path, there is a passing frame whose pitch
    /// is within 10% of frame `i`'s.
    pub(super) fn bridged(&self, i: usize) -> bool {
        let f = self.at(i).freq;
        let agrees = |j: Option<usize>| j.is_some_and(|j| (f / self.at(j).freq - 1.0).abs() < 0.1);
        agrees(self.passing_near(i, -1)) && agrees(self.passing_near(i, 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(lo: usize, values: &[f32]) -> Levels {
        Levels::new(lo, values.to_vec(), Reference::Fixed(0.0), 0)
    }

    #[test]
    fn tail_rule_needs_a_drop_and_no_rise() {
        let l = levels(0, &[-10.0, -10.0, -20.0, -30.0, -30.0]);
        // 10 dB below the peak: not more than 15.
        assert!(!l.dying_away(2, 10, 15.0, 3.0));
        // 20 dB below and not risen since.
        assert!(l.dying_away(3, 10, 15.0, 3.0));
        assert!(l.dying_away(4, 10, 15.0, 3.0));
        // The window of 1 frame back no longer sees the peak.
        assert!(!l.dying_away(4, 1, 15.0, 3.0));
        // Risen 4 dB above the quietest frame since the peak.
        let l = levels(0, &[-10.0, -30.0, -40.0, -36.0]);
        assert!(!l.dying_away(3, 10, 15.0, 3.0));
        assert!(l.dying_away(3, 10, 15.0, 5.0));
    }

    #[test]
    fn tail_rule_with_levels_that_start_later() {
        let l = levels(100, &[-10.0, -10.0, -20.0, -30.0]);
        assert!(l.dying_away(103, 3, 15.0, 3.0));
        assert!(!l.dying_away(103, 3, 25.0, 3.0));
    }

    #[test]
    fn reference_resolution() {
        let values = [-50.0, -10.0, -40.0, -60.0, -70.0];
        let fixed = Levels::new(10, values.to_vec(), Reference::Fixed(-5.0), 1);
        assert_eq!(fixed.reference_at(13), -5.0);
        let whole = Levels::new(10, values.to_vec(), Reference::WholeInput, 1);
        assert_eq!(whole.whole, -10.0);
        assert_eq!(whole.reference_at(14), -10.0);
        let local = Levels::new(10, values.to_vec(), Reference::Local, 1);
        assert_eq!(local.reference_at(13), -40.0);
        assert_eq!(local.reference_at(14), -60.0);
        // Clipped to the levels held at either end.
        assert_eq!(local.reference_at(10), -10.0);
        let empty = Levels::new(0, Vec::new(), Reference::WholeInput, 1);
        assert_eq!(empty.whole, LEVEL_FLOOR_DB);
    }

    fn pick(freq: f64, on_path: bool, passes: bool) -> Picked {
        Picked {
            freq,
            r: 0.0,
            hnr: 0.0,
            on_path,
            passes,
        }
    }
    const PASS: (bool, bool) = (true, true);
    const FAIL: (bool, bool) = (true, false);
    const OFF: (bool, bool) = (false, false);

    fn frames(lo: usize, bridge: usize, list: &[(f64, (bool, bool))]) -> PickedFrames {
        let picked = list.iter().map(|&(f, (on, p))| pick(f, on, p)).collect();
        PickedFrames::new(lo, picked, bridge)
    }

    #[test]
    fn bridging_across_a_gap() {
        let p = frames(
            0,
            16,
            &[(200.0, PASS), (200.0, FAIL), (205.0, FAIL), (210.0, PASS)],
        );
        assert!(p.bridged(1));
        assert!(p.bridged(2));
        // The first frame has no passing frame before it.
        assert!(!p.bridged(0));
    }

    #[test]
    fn bridging_needs_the_same_pitch() {
        let p = frames(0, 16, &[(200.0, PASS), (300.0, FAIL), (200.0, PASS)]);
        assert!(!p.bridged(1));
        let p = frames(0, 16, &[(200.0, PASS), (215.0, FAIL), (200.0, PASS)]);
        assert!(p.bridged(1));
    }

    #[test]
    fn bridging_stops_at_frames_off_the_path() {
        let p = frames(
            0,
            16,
            &[(200.0, PASS), (200.0, OFF), (200.0, FAIL), (200.0, PASS)],
        );
        assert!(!p.bridged(2));
    }

    #[test]
    fn bridging_distance() {
        let list = [(200.0, PASS), (200.0, FAIL), (200.0, FAIL), (200.0, PASS)];
        assert!(!frames(50, 1, &list).bridged(51));
        assert!(frames(50, 2, &list).bridged(51));
        assert!(!frames(50, 0, &list).bridged(51));
    }
}
