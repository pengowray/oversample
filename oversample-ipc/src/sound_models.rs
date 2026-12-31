//! Small networks that run in the BirdNET worker: one hears musical notes, one
//! speech sounds, one voices and instruments, and one, a download, beats. They read windows of the sound that lie side by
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
    /// EfficientAT mn04, with a small network on its layers. For each 40 ms: the share
    /// of the sound that each of [`PLAYERS`] and "other" has in [`PLAYER_ROWS`] rows of
    /// frequencies ([`player_row_hz`]), all rows of the first one first; how sure it is
    /// that each player is there; how sure of each of [`TAGS`]; and [`SECTION`] numbers
    /// that are alike in two windows of the same part of a piece of music. The last three
    /// are of the whole window of 3 s. All but the numbers are 0 to 1.
    Players,
}

/// The voices and instruments of [`SoundModel::Players`]. "Voice" is speech too.
pub const PLAYERS: [&str; 11] = [
    "Drums", "Voice", "Strings", "Guitar", "Bass", "Piano", "Organ", "Bells", "Brass", "Woodwind",
    "Synth",
];
/// What [`SoundModel::Players`] says of a whole window: the largest of the AudioSet
/// classes of each. Those from "Rain" on are scaled so that 0.5 is the level from which
/// each one counts as heard, so they can't be compared with the first 9.
pub const TAGS: [&str; 24] = [
    "Speech", "Singing", "Music", "Birds", "Insects", "Frogs", "Mammals", "Weather", "Machines",
    "Rain", "Thunder", "Water", "Engine", "Aircraft", "Train", "Tools", "Clicks", "Alarm",
    "Laughter", "Applause", "Crowd", "Crying", "Dogs", "Cats",
];
/// The numbers of [`TAGS`] in a reading of [`SoundModel::Players`] for speech and music.
pub const SPEECH_AT: usize = (PLAYERS.len() + 1) * PLAYER_ROWS + PLAYERS.len();
pub const MUSIC_AT: usize = SPEECH_AT + 2;
/// Most are from -1 to 1. Two windows of the same part are about 1.3 apart, of two parts of
/// one song 2.4, of two recordings 5.
pub const SECTION: usize = 16;
pub const PLAYER_ROWS: usize = 32;

/// Readings of [`SoundModel::Players`] with one byte for each number. 0 to 255 is 0 to 1, and
/// for the numbers of [`SECTION`] -5 to 5.
pub fn player_bytes(readings: &[f32]) -> Vec<u8> {
    let n = SoundModel::Players.values();
    let byte = |(i, v): (usize, &f32)| {
        let v = if i % n < n - SECTION {
            *v
        } else {
            v / 10.0 + 0.5
        };
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    readings.iter().enumerate().map(byte).collect()
}

/// Where row `r` of [`PLAYER_ROWS`] begins, Hz. The last one ends at 15 kHz.
pub fn player_row_hz(r: usize) -> f64 {
    let top = (1.0f64 + 15_000.0 / 700.0).ln();
    700.0 * ((top * r as f64 / PLAYER_ROWS as f64).exp() - 1.0)
}

/// The lowest note of [`SoundModel::Notes`], as a MIDI number: A0.
pub const LOWEST_NOTE: usize = 21;
pub const NOTES: usize = 88;
/// The kinds of speech sound in the order of their logits: vowel, hiss, stop,
/// nasal, glide or l or r, silence.
pub const SPEECH_KINDS: usize = 6;

impl SoundModel {
    pub const ALL: [Self; 4] = [Self::Notes, Self::Speech, Self::Beats, Self::Players];
    /// Those whose file comes with the app.
    pub const IN_APP: [Self; 3] = [Self::Notes, Self::Speech, Self::Players];

    /// The file: beside the app's own, or its id in the catalogue.
    pub fn file(self) -> &'static str {
        match self {
            Self::Notes => "notes.onnx",
            Self::Speech => "speech.onnx",
            Self::Beats => crate::classifier::catalog::BEATS.id,
            Self::Players => "players.onnx",
        }
    }

    /// The rate of the sound it reads.
    pub fn rate(self) -> u32 {
        match self {
            Self::Notes | Self::Beats => 22_050,
            Self::Speech => 16_000,
            Self::Players => 32_000,
        }
    }

    /// Samples it reads for one window.
    pub fn window(self) -> usize {
        match self {
            Self::Notes => 43_844,
            Self::Speech => 32_000,
            Self::Beats => 500 * 441,
            Self::Players => 96_000,
        }
    }

    /// Samples of a window that come before those its readings are used for.
    pub fn before(self) -> usize {
        match self {
            Self::Notes => 15 * 256,
            Self::Speech => 8_000,
            Self::Beats => 75 * 441,
            Self::Players => 32_000,
        }
    }

    /// Readings of a window that are used. The next window's follow on.
    pub fn frames(self) -> usize {
        match self {
            Self::Notes => 142,
            Self::Speech => 50,
            Self::Beats => 350,
            Self::Players => 25,
        }
    }

    /// Readings in a whole window.
    pub fn all_frames(self) -> usize {
        match self {
            Self::Notes => 172,
            Self::Speech => 100,
            Self::Beats => 500,
            Self::Players => 75,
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
            Self::Players => 1280,
        }
    }

    /// Numbers in a reading.
    pub const fn values(self) -> usize {
        match self {
            Self::Notes => 2 * NOTES,
            Self::Speech => SPEECH_KINDS + 2,
            Self::Beats => 2,
            Self::Players => {
                (PLAYERS.len() + 1) * PLAYER_ROWS + PLAYERS.len() + TAGS.len() + SECTION
            }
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
        assert_eq!(SoundModel::Players.step_s(), 1.0);
        assert_eq!(SoundModel::Players.latest(), 25);
        assert_eq!(SoundModel::Players.values(), 435);
        assert_eq!((TAGS[0], TAGS[MUSIC_AT - SPEECH_AT]), ("Speech", "Music"));
        assert_eq!(SPEECH_AT + TAGS.len() + SECTION, 435);
        let bytes = player_bytes(&[0.5; 435]);
        assert_eq!((bytes[0], bytes[418], bytes[419]), (128, 128, 140));
        assert!((player_row_hz(PLAYER_ROWS) - 15_000.0).abs() < 1e-6);
    }

    /// The part of `text` from after `from` up to `to`.
    fn between<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
        let (_, rest) = text
            .split_once(from)
            .unwrap_or_else(|| panic!("no {from:?}"));
        rest.split_once(to)
            .unwrap_or_else(|| panic!("no {to:?} after {from:?}"))
            .0
    }

    /// The first text in quotes after each `mark`.
    fn firsts<'a>(list: &'a str, mark: &str, quote: char) -> Vec<&'a str> {
        let after = list.split(mark).skip(1);
        after.filter_map(|s| s.split(quote).nth(1)).collect()
    }

    /// The Garden (js/garden/listen.js) and the script that makes the network
    /// (research/small-models/families.py) have these lists too. In another order, the
    /// Garden would show a guitar for a piano.
    #[test]
    fn the_garden_and_the_training_have_the_same_lists() {
        let read = |path: &str| {
            let path = format!("{}/../{path}", env!("CARGO_MANIFEST_DIR"));
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
        };
        let js = read("js/garden/listen.js");
        assert_eq!(
            firsts(between(&js, "const PLAYERS = [", "]]"), "[", '\''),
            PLAYERS
        );
        let mut tags: Vec<String> = between(&js, "const TAG = {", "}")
            .split(", ")
            .enumerate()
            .map(|(i, entry)| {
                let (name, at) = entry.split_once(": ").expect("name: place");
                assert_eq!(at.parse(), Ok(i), "{name}");
                name.to_string()
            })
            .collect();
        let sounds = firsts(between(&js, "const SOUNDS = [", "\n]"), "\n  [", '\'');
        // Those two have the names that BirdNET gives them.
        tags.extend(sounds.iter().map(|name| match *name {
            "Domestic Dog" => "dogs".to_string(),
            "Domestic Cat" => "cats".to_string(),
            name => name.to_lowercase(),
        }));
        assert_eq!(tags, TAGS.map(str::to_lowercase));
        assert!(js.contains(&format!("SOUND = TAGS + {}", TAGS.len() - sounds.len())));
        assert!(js.contains(&format!("PROWS = {PLAYER_ROWS},")));
        assert!(js.contains(&format!("export const SECTION = {SECTION}\n")));

        let py = read("research/small-models/families.py");
        let families = between(&py, "\nFAMILIES = [", "]");
        let families: Vec<_> = families.split(", ").map(|s| s.trim_matches('"')).collect();
        assert_eq!(families, PLAYERS);
        let keys: Vec<_> = ["\nTAGS = {", "\nMORE = {"]
            .iter()
            .flat_map(|from| between(&py, from, "\n}").lines())
            .filter_map(|l| l.strip_prefix("    \"")?.split_once("\": "))
            .map(|(name, _)| name)
            .collect();
        assert_eq!(keys, TAGS);
    }
}
