//! Small networks that run in the BirdNET worker: one hears musical notes, one
//! speech sounds and one, a download, beats. They read windows of the sound that lie side by
//! side, with some sound around each, so a moment's reading does not depend on
//! which part of a recording was asked for.
//!
//! `research/small-models/` has where they come from and how good they are. Its
//! `app_models.py` makes the files.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SoundModel {
    /// Spotify's Basic Pitch. For each frame of 256 samples (11.6 ms): how
    /// sure it is that each of the 88 notes of a piano sounds, lowest first,
    /// and then that each of them starts, 0 to 1.
    Notes,
    /// The first layer of Whisper tiny, with linear readings after it. For
    /// each 20 ms: a logit for each kind of speech sound, then how open and
    /// how far back a vowel is, 0 to 2. It knows nothing about what is not
    /// speech, and gives such sounds a kind too.
    Speech,
    /// Beat This! in its small version. For each 20 ms: a logit of a beat, then of
    /// the first beat of a bar. Its file is not part of the app:
    /// `classifier::catalog::BEATS`.
    Beats,
}

/// The lowest note of [`SoundModel::Notes`], as a MIDI number: A0.
pub const LOWEST_NOTE: usize = 21;
pub const NOTES: usize = 88;
/// The kinds of speech sound in the order of their logits: vowel, hiss, stop,
/// nasal, glide or l or r, silence.
pub const SPEECH_KINDS: usize = 6;

impl SoundModel {
    pub const ALL: [Self; 3] = [Self::Notes, Self::Speech, Self::Beats];
    /// Those whose file comes with the app.
    pub const IN_APP: [Self; 2] = [Self::Notes, Self::Speech];

    /// The file: beside the app's own, or its id in the catalogue.
    pub fn file(self) -> &'static str {
        match self {
            Self::Notes => "notes.onnx",
            Self::Speech => "speech.onnx",
            Self::Beats => crate::classifier::catalog::BEATS.id,
        }
    }

    /// The rate of the sound it reads.
    pub fn rate(self) -> u32 {
        match self {
            Self::Notes | Self::Beats => 22_050,
            Self::Speech => 16_000,
        }
    }

    /// Samples it reads for one window.
    pub fn window(self) -> usize {
        match self {
            Self::Notes => 43_844,
            Self::Speech => 32_000,
            Self::Beats => 500 * 441,
        }
    }

    /// Samples of a window that come before those its readings are used for.
    pub fn before(self) -> usize {
        match self {
            Self::Notes => 15 * 256,
            Self::Speech => 8_000,
            Self::Beats => 75 * 441,
        }
    }

    /// Readings of a window that are used. The next window's follow on.
    pub fn frames(self) -> usize {
        match self {
            Self::Notes => 142,
            Self::Speech => 50,
            Self::Beats => 350,
        }
    }

    /// Readings in a whole window.
    pub fn all_frames(self) -> usize {
        match self {
            Self::Notes => 172,
            Self::Speech => 100,
            Self::Beats => 500,
        }
    }

    /// How many later than usual the readings of a window can be taken: up to its
    /// last one, which has no sound after it.
    pub fn latest(self) -> usize {
        self.all_frames() - self.before() / self.hop() - self.frames()
    }

    /// Samples from one reading to the next.
    pub fn hop(self) -> usize {
        match self {
            Self::Notes => 256,
            Self::Speech => 320,
            Self::Beats => 441,
        }
    }

    /// Numbers in a reading.
    pub fn values(self) -> usize {
        match self {
            Self::Notes => 2 * NOTES,
            Self::Speech => SPEECH_KINDS + 2,
            Self::Beats => 2,
        }
    }

    /// Samples from one window to the next.
    pub fn step(self) -> usize {
        self.frames() * self.hop()
    }

    /// Readings a second.
    pub fn per_second(self) -> f64 {
        f64::from(self.rate()) / self.hop() as f64
    }

    /// Seconds from one window to the next.
    pub fn step_s(self) -> f64 {
        self.step() as f64 / f64::from(self.rate())
    }

    /// Seconds of sound to send before the first window's own part and after
    /// the last one's, with some more for the resampler.
    pub fn around_s(self) -> f64 {
        let after = self.window() - self.before() - self.step();
        self.before().max(after) as f64 / f64::from(self.rate()) + 0.05
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_has_sound_on_both_sides_of_the_part_that_is_used() {
        for m in SoundModel::ALL {
            let after = m.window() - m.before() - m.step();
            assert!(after > 3000 && m.before() > 3000, "{m:?}");
            assert!(m.around_s() * f64::from(m.rate()) >= after.max(m.before()) as f64);
        }
        assert!((SoundModel::Notes.step_s() - 1.649).abs() < 1e-3);
        assert_eq!(SoundModel::Speech.step_s(), 1.0);
        assert_eq!(SoundModel::Speech.per_second(), 50.0);
        assert_eq!(SoundModel::Beats.step_s(), 7.0);
        assert_eq!(SoundModel::Beats.latest(), 75);
    }
}
