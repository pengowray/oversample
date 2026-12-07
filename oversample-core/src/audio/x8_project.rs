//! The project file of a TASCAM Portacapture X8: the 268-byte `.bin` file the
//! recorder saves beside a take's audio files, such as `261207_0179.bin`
//! beside `261207_0179_3.wav` and `261207_0179_MIX.wav`. It has the recording
//! app and the MIXER settings. Those settings change the stereo mix
//! (`_MIX.wav`, or the only file of a 2-channel app) and not the track files.
//!
//! Tascam does not document the file. The layout is in the
//! batchi-tascam-oversample-colab project's HOMEBREW.md, "The `.bin` file has
//! the mixer, not the inputs", and in qubero2's `formats/x8project.rs`. Only
//! the fields Oversample shows are read here.

/// The length of every project file, in bytes.
pub const X8_PROJECT_LEN: usize = 268;

/// The highest level.
pub const X8_MAX_LEVEL: u8 = 127;
/// The level that is 0 dB. Levels are steps, not decibels.
pub const X8_LEVEL_0_DB: u8 = 97;

/// The pan step for the centre. 0 is L20 and 40 is R20.
const PAN_CENTRE: u8 = 20;
const MAX_PAN: u8 = 40;

/// The app a take was recorded with (byte 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum X8App {
    Asmr,
    Manual,
    Music,
    Voice,
    Field,
    Podcast,
    PocketStudio,
    /// A value that no recording app is known to have.
    Other(u8),
}

impl X8App {
    fn from_byte(b: u8) -> Self {
        match b {
            1 => Self::Asmr,
            2 => Self::Manual,
            3 => Self::Music,
            4 => Self::Voice,
            5 => Self::Field,
            6 => Self::Podcast,
            9 => Self::PocketStudio,
            b => Self::Other(b),
        }
    }

    /// The name on the X8's LAUNCHER screen. `None` for an unknown app.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Self::Asmr => Some("ASMR"),
            Self::Manual => Some("MANUAL"),
            Self::Music => Some("MUSIC"),
            Self::Voice => Some("VOICE"),
            Self::Field => Some("FIELD"),
            Self::Podcast => Some("PODCAST"),
            Self::PocketStudio => Some("POCKET STUDIO"),
            Self::Other(_) => None,
        }
    }

    /// How many tracks the app's mix can have. The reference manual calls
    /// ASMR, MUSIC, VOICE and FIELD "2-channel recording apps": they record
    /// tracks 1 and 2 only.
    pub fn track_count(self) -> u8 {
        match self {
            Self::Asmr | Self::Music | Self::Voice | Self::Field => 2,
            Self::Manual | Self::Podcast | Self::PocketStudio | Self::Other(_) => 6,
        }
    }
}

/// One track's settings on the X8's MIXER screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct X8MixerTrack {
    /// LEVEL as a step from 0 to [`X8_MAX_LEVEL`]. [`X8_LEVEL_0_DB`] is 0 dB.
    pub level: u8,
    /// PAN as a step from 0 (L20) to 40 (R20).
    pub pan: u8,
    /// Whether the track is in the stereo mix. Only PODCAST can leave a track
    /// out. Other apps ignore the file's flag, so it is `true` for them.
    pub in_mix: bool,
}

impl X8MixerTrack {
    /// PAN as the X8 shows it: "L20" to "L1", "C", "R1" to "R20".
    pub fn pan_text(&self) -> String {
        match self.pan {
            PAN_CENTRE => "C".to_string(),
            p if p < PAN_CENTRE => format!("L{}", PAN_CENTRE - p),
            p => format!("R{}", p - PAN_CENTRE),
        }
    }
}

/// The settings read from a project file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct X8Project {
    pub app: X8App,
    /// MS DECODE: the pair of tracks that the mixer decodes from mid-side to
    /// left and right, 1 for tracks 1 and 2, 2 for 3 and 4, 3 for 5 and 6.
    /// `None` when off.
    pub ms_decode: Option<u8>,
    /// The MIXER settings of tracks 1 to 6.
    pub tracks: [X8MixerTrack; 6],
    /// Where AUTO PUNCH starts to record, in audio frames from the start of
    /// the take. `None` when not set. Only POCKET STUDIO has punch points. A
    /// take from another app can have the points of the project that was open
    /// before it, and those are not read.
    pub punch_in: Option<u32>,
    /// Where AUTO PUNCH stops recording, like [`Self::punch_in`].
    pub punch_out: Option<u32>,
}

impl X8Project {
    /// The MS DECODE setting as the X8 names it: "OFF" or "TRACK 1-2".
    pub fn ms_decode_text(&self) -> String {
        match self.ms_decode {
            None => "OFF".to_string(),
            Some(pair) => format!("TRACK {}-{}", 2 * pair - 1, 2 * pair),
        }
    }

    /// The settings of track `track` (1 to 6).
    pub fn track(&self, track: u8) -> Option<&X8MixerTrack> {
        self.tracks.get((track as usize).checked_sub(1)?)
    }
}

/// Read an X8 project file. `None` when `b` is not one.
///
/// The file has no signature, so it is recognised by its length and by every
/// field with a known range being inside that range. At least one level has
/// to be above 0, because a file of zeros passes every other check.
pub fn parse_x8_project(b: &[u8]) -> Option<X8Project> {
    let b: &[u8; X8_PROJECT_LEN] = b.try_into().ok()?;
    let u32_at = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    // Six mixer channels of 4 bytes: level, pan, unknown (0 to 100), and 1
    // when the track is left out of the mix.
    let channels = b[0x10..0x28].chunks_exact(4);
    let valid = u32_at(0) <= 1
        && b[0x0c] <= 3
        && b[0x0d] <= 100
        && b[0x0e] <= 100
        && channels
            .clone()
            .all(|c| c[0] <= X8_MAX_LEVEL && c[1] <= MAX_PAN && c[2] <= 100 && c[3] <= 1)
        && channels.clone().any(|c| c[0] > 0)
        && b[0x30] <= X8_MAX_LEVEL
        && b[0x32] <= 1
        && b[0x34..0x37] == [0, 0, 0]
        && b[0x37] <= 3;
    if !valid {
        return None;
    }
    let app = X8App::from_byte(b[8]);
    let punch =
        |bit: u8, at: usize| (app == X8App::PocketStudio && b[0x37] & bit != 0).then(|| u32_at(at));
    Some(X8Project {
        app,
        ms_decode: (b[0x0c] != 0).then_some(b[0x0c]),
        tracks: std::array::from_fn(|i| {
            let c = &b[0x10 + 4 * i..];
            X8MixerTrack {
                level: c[0],
                pan: c[1],
                in_mix: !(app == X8App::Podcast && c[3] == 1),
            }
        }),
        punch_in: punch(1, 0x38),
        punch_out: punch(2, 0x3c),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 261207_0176, recorded in MANUAL.
    const MANUAL: &[u8] = include_bytes!("../../tests/fixtures/x8/x8-manual-ms-decode-solo.bin");
    /// 261207_0179, recorded in PODCAST.
    const PODCAST: &[u8] = include_bytes!("../../tests/fixtures/x8/x8-podcast-usb-mix-minus.bin");
    /// 261207_0180, recorded in POCKET STUDIO.
    const POCKET_STUDIO: &[u8] =
        include_bytes!("../../tests/fixtures/x8/x8-pocket-studio-punch-points.bin");

    fn levels_and_pans(p: &X8Project) -> Vec<(u8, String)> {
        p.tracks.iter().map(|t| (t.level, t.pan_text())).collect()
    }

    fn pairs(want: [(u8, &str); 6]) -> Vec<(u8, String)> {
        want.map(|(l, p)| (l, p.to_string())).to_vec()
    }

    #[test]
    fn reads_a_manual_take() {
        let p = parse_x8_project(MANUAL).unwrap();
        assert_eq!(p.app.name(), Some("MANUAL"));
        assert_eq!(p.ms_decode_text(), "TRACK 1-2");
        assert_eq!(
            levels_and_pans(&p),
            pairs([
                (11, "L20"),
                (11, "R20"),
                (23, "L17"),
                (23, "R17"),
                (35, "L20"),
                (35, "R20"),
            ])
        );
        // The file has track 3's "out of the mix" flag, which MANUAL ignores.
        assert_eq!(MANUAL[0x1b], 1);
        assert!(p.tracks.iter().all(|t| t.in_mix));
        assert_eq!((p.punch_in, p.punch_out), (None, None));
    }

    #[test]
    fn reads_a_podcast_take_with_a_track_left_out_of_the_mix() {
        let p = parse_x8_project(PODCAST).unwrap();
        assert_eq!(p.app.name(), Some("PODCAST"));
        assert_eq!(p.ms_decode_text(), "OFF");
        assert_eq!(
            p.tracks.map(|t| t.in_mix),
            [true, false, true, true, true, true]
        );
        assert_eq!(
            p.track(3).map(|t| (t.level, t.pan_text())),
            Some((59, "C".into()))
        );
        assert_eq!((p.track(0), p.track(7)), (None, None));
    }

    #[test]
    fn punch_points_count_only_when_set_in_pocket_studio() {
        let p = parse_x8_project(POCKET_STUDIO).unwrap();
        assert_eq!(p.app.name(), Some("POCKET STUDIO"));
        assert_eq!((p.punch_in, p.punch_out), (Some(48_384), Some(96_768)));
        let points = |app: u8, set: u8| {
            let mut b = POCKET_STUDIO.to_vec();
            b[0x08] = app;
            b[0x37] = set;
            let p = parse_x8_project(&b).unwrap();
            (p.punch_in, p.punch_out)
        };
        assert_eq!(points(9, 1), (Some(48_384), None));
        assert_eq!(points(9, 2), (None, Some(96_768)));
        // Cleared points keep their old values in the file.
        assert_eq!(points(9, 0), (None, None));
        // Left from the project that was open before a MANUAL take.
        assert_eq!(points(2, 3), (None, None));
    }

    #[test]
    fn an_unknown_app_is_read_without_a_name() {
        let mut b = MANUAL.to_vec();
        b[0x08] = 200;
        let p = parse_x8_project(&b).unwrap();
        assert_eq!((p.app, p.app.name()), (X8App::Other(200), None));
    }

    #[test]
    fn other_files_are_refused() {
        assert_eq!(parse_x8_project(&[]), None);
        assert_eq!(parse_x8_project(&[0; X8_PROJECT_LEN]), None);
        assert_eq!(parse_x8_project(&[0xff; X8_PROJECT_LEN]), None);
        assert_eq!(parse_x8_project(&MANUAL[..X8_PROJECT_LEN - 1]), None);
        let longer = [MANUAL, &[0]].concat();
        assert_eq!(parse_x8_project(&longer), None);
        // One byte outside its range: version, MS DECODE, a level, a pan, the
        // master level, an unused byte, the punch flags.
        for (at, value) in [
            (0x00, 2),
            (0x0c, 4),
            (0x10, 128),
            (0x11, 41),
            (0x30, 128),
            (0x34, 1),
            (0x37, 4),
        ] {
            let mut b = MANUAL.to_vec();
            b[at] = value;
            assert_eq!(parse_x8_project(&b), None, "{value} at {at:#x}");
        }
    }
}
