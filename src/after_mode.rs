//! A pitch shift and a time expansion added to what an HFR mode plays.
//!
//! HET, TE, PS and ZC each bring ultrasound into hearing range in their own
//! way. Any of them can then be pitch shifted and slowed down. A mode keeps
//! its own settings, so a pitch shift set for HET is not there in ZC.

use crate::dsp::pitch_shift::PitchFactor;
use crate::state::PlaybackMode;

/// What is added to one mode. Both factors are as in `crate::factor`: 10 is
/// ten times lower or slower, -2 twice as high or as fast, 1 no change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AfterMode {
    pub pitch: PitchFactor,
    pub te: f64,
}

impl AfterMode {
    pub const NONE: Self = Self {
        pitch: PitchFactor::NONE,
        te: 1.0,
    };

    /// True when it changes nothing.
    pub fn is_none(self) -> bool {
        self.pitch.is_bypass() && self.te.abs() <= 1.0
    }
}

/// Whether a pitch shift can be added to `mode`. PS is one already.
pub fn takes_pitch(mode: PlaybackMode) -> bool {
    matches!(
        mode,
        PlaybackMode::Heterodyne | PlaybackMode::TimeExpansion | PlaybackMode::ZeroCrossing
    )
}

/// Whether a time expansion can be added to `mode`. TE is one already.
pub fn takes_te(mode: PlaybackMode) -> bool {
    matches!(
        mode,
        PlaybackMode::Heterodyne | PlaybackMode::PitchShift | PlaybackMode::ZeroCrossing
    )
}

/// What is added to each mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AfterModes {
    het: AfterMode,
    te: AfterMode,
    ps: AfterMode,
    zc: AfterMode,
}

impl Default for AfterModes {
    fn default() -> Self {
        Self {
            het: AfterMode::NONE,
            te: AfterMode::NONE,
            ps: AfterMode::NONE,
            zc: AfterMode::NONE,
        }
    }
}

impl AfterModes {
    /// What is added to `mode`. Nothing to 1:1.
    pub fn of(self, mode: PlaybackMode) -> AfterMode {
        match mode {
            PlaybackMode::Normal => AfterMode::NONE,
            PlaybackMode::Heterodyne => self.het,
            PlaybackMode::TimeExpansion => self.te,
            PlaybackMode::PitchShift => self.ps,
            PlaybackMode::ZeroCrossing => self.zc,
        }
    }

    /// Sets what is added to `mode`, without what the mode does not take.
    pub fn set(&mut self, mode: PlaybackMode, after: AfterMode) {
        let after = AfterMode {
            pitch: if takes_pitch(mode) {
                after.pitch
            } else {
                PitchFactor::NONE
            },
            te: if takes_te(mode) { after.te } else { 1.0 },
        };
        match mode {
            PlaybackMode::Normal => {}
            PlaybackMode::Heterodyne => self.het = after,
            PlaybackMode::TimeExpansion => self.te = after,
            PlaybackMode::PitchShift => self.ps = after,
            PlaybackMode::ZeroCrossing => self.zc = after,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_keeps_its_own_and_only_what_it_takes() {
        let both = AfterMode {
            pitch: PitchFactor::down(2.0),
            te: 4.0,
        };
        let mut all = AfterModes::default();
        all.set(PlaybackMode::Heterodyne, both);
        assert_eq!(all.of(PlaybackMode::Heterodyne), both);
        assert!(all.of(PlaybackMode::ZeroCrossing).is_none());
        for mode in [
            PlaybackMode::Normal,
            PlaybackMode::TimeExpansion,
            PlaybackMode::PitchShift,
        ] {
            all.set(mode, both);
        }
        assert!(all.of(PlaybackMode::Normal).is_none());
        assert_eq!(all.of(PlaybackMode::TimeExpansion).te, 1.0);
        assert_eq!(all.of(PlaybackMode::TimeExpansion).pitch, both.pitch);
        assert_eq!(all.of(PlaybackMode::PitchShift).te, 4.0);
        assert!(all.of(PlaybackMode::PitchShift).pitch.is_bypass());
    }
}
