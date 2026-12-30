//! The Voice tab's settings: which pitches to look for, up to which frequency
//! to look for formants, and how long a gap is a pause. "Voice of" sets all of
//! them at once ([`VoicePreset`]); the fields under it change one.

use crate::dsp::voice::{VoiceParams, VoicePieceSettings};

/// Limits of the typed fields, and of a scene's values.
pub const PITCH_HZ: (f32, f32) = (10.0, 20_000.0);
pub const FORMANTS_HZ: (f32, f32) = (1000.0, 40_000.0);
pub const PAUSE_S: (f32, f32) = (0.02, 5.0);
/// The highest pitch is at least this many times the lowest.
const MIN_PITCH_SPAN: f32 = 1.1;

/// The measurement's settings for adult speech, which the others are worked
/// out from.
const SPEECH_PITCH_HZ: (f32, f32) = (60.0, 600.0);
const SPEECH_FORMANTS_HZ: f32 = 5500.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceSettings {
    /// The lowest and highest pitch looked for.
    pub pitch_hz: (f32, f32),
    /// `None`: no formants are looked for, and the measures of the voice's
    /// single cycles (jitter, shimmer) are left out too.
    pub formants_up_to_hz: Option<f32>,
    pub min_pause_s: f32,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        VoicePreset::AdultSpeech.settings()
    }
}

/// The "Voice of" choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoicePreset {
    DeepAdult,
    AdultSpeech,
    Child,
    LargeMammal,
    MediumMammal,
    SmallMammal,
    Bird,
}

/// People and animals: no preset is compared with one of the other group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceGroup {
    People,
    Animals,
}

impl VoiceGroup {
    pub fn presets(self) -> &'static [VoicePreset] {
        match self {
            Self::People => &VoicePreset::PEOPLE,
            Self::Animals => &VoicePreset::ANIMALS,
        }
    }
}

impl VoicePreset {
    pub const PEOPLE: [Self; 3] = [Self::DeepAdult, Self::AdultSpeech, Self::Child];
    pub const ANIMALS: [Self; 4] = [
        Self::LargeMammal,
        Self::MediumMammal,
        Self::SmallMammal,
        Self::Bird,
    ];

    pub fn group(self) -> VoiceGroup {
        match self {
            Self::DeepAdult | Self::AdultSpeech | Self::Child => VoiceGroup::People,
            Self::LargeMammal | Self::MediumMammal | Self::SmallMammal | Self::Bird => {
                VoiceGroup::Animals
            }
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::DeepAdult => "Deep adult voice",
            Self::AdultSpeech => "Adult speech",
            Self::Child => "Child",
            Self::LargeMammal => "Large mammal",
            Self::MediumMammal => "Medium mammal",
            Self::SmallMammal => "Small mammal",
            Self::Bird => "Bird",
        }
    }

    /// The preset in localStorage. Never change one.
    fn key(self) -> &'static str {
        match self {
            Self::DeepAdult => "deep-adult",
            Self::AdultSpeech => "adult-speech",
            Self::Child => "child",
            Self::LargeMammal => "large-mammal",
            Self::MediumMammal => "medium-mammal",
            Self::SmallMammal => "small-mammal",
            Self::Bird => "bird",
        }
    }

    /// Animals of this kind, for the menu.
    pub fn examples(self) -> Option<&'static str> {
        match self {
            Self::LargeMammal => Some("deer, cattle"),
            Self::MediumMammal => Some("dog, monkey"),
            Self::SmallMammal => Some("squirrel, otter"),
            _ => None,
        }
    }

    /// Tried on the animal recordings in `../batchi-extras/no-bat-sounds`. A
    /// canary has a pitch in 67% of its frames with `Bird` and in 4% with the
    /// highest setting there was before, 240 to 2,400 Hz. A wide range also
    /// finds the pitch of other sounds: with `SmallMammal` a spider monkey's
    /// recording reads as the 7 kHz insect in it.
    pub fn settings(self) -> VoiceSettings {
        let (lo, hi, formants, pause) = match self {
            Self::DeepAdult => (55.0, 545.0, Some(5000.0), 0.3),
            Self::AdultSpeech => (60.0, 600.0, Some(SPEECH_FORMANTS_HZ), 0.3),
            Self::Child => (87.0, 873.0, Some(8000.0), 0.3),
            Self::LargeMammal => (30.0, 500.0, Some(2750.0), 0.3),
            Self::MediumMammal => (100.0, 2000.0, Some(8000.0), 0.2),
            Self::SmallMammal => (300.0, 8000.0, Some(22_000.0), 0.1),
            // A bird's song is mostly one or two harmonics, which show no
            // formants.
            Self::Bird => (500.0, 10_000.0, None, 0.05),
        };
        VoiceSettings {
            pitch_hz: (lo, hi),
            formants_up_to_hz: formants,
            min_pause_s: pause,
        }
    }
}

/// `x` in `lo..=hi`, also when the limits have crossed.
fn within(x: f32, lo: f32, hi: f32) -> f32 {
    x.min(hi).max(lo)
}

impl VoiceSettings {
    /// What the kept pieces depend on: all but the shortest pause.
    pub fn of_pieces(self) -> VoicePieceSettings {
        VoicePieceSettings {
            params: VoiceParams {
                min_pause_s: VoiceParams::default().min_pause_s,
                ..self.params()
            },
            cycles: self.formants_up_to_hz.is_some(),
        }
    }

    /// The settings that `pieces` and the shortest pause were made from: the
    /// opposite of [`Self::of_pieces`].
    pub fn of_measured(pieces: &VoicePieceSettings, min_pause_s: f32) -> Self {
        let p = &pieces.params;
        Self {
            pitch_hz: (p.f0_min_hz, p.f0_max_hz),
            formants_up_to_hz: pieces.cycles.then_some(p.formant_ceiling_hz),
            min_pause_s,
        }
    }

    /// These, or those of adult speech when they are set to an animal's voice.
    pub fn for_people(self) -> Self {
        let animal = |p: VoicePreset| p.group() == VoiceGroup::Animals;
        if self.formants_up_to_hz.is_none() || self.preset().is_some_and(animal) {
            return Self::default();
        }
        self
    }

    /// The preset with these values, or `None` for "Custom".
    pub fn preset(self) -> Option<VoicePreset> {
        VoicePreset::PEOPLE
            .into_iter()
            .chain(VoicePreset::ANIMALS)
            .find(|p| p.settings() == self)
    }

    /// The name shown under "Voice of".
    pub fn name(self) -> &'static str {
        self.preset().map_or("Custom", VoicePreset::name)
    }

    /// The text kept in localStorage: a preset's key, so that the choice
    /// follows the preset if its values change, or the values as
    /// "500,10000,off,0.05".
    pub fn to_stored(self) -> String {
        if let Some(preset) = self.preset() {
            return preset.key().to_string();
        }
        let (lo, hi) = self.pitch_hz;
        let formants = self
            .formants_up_to_hz
            .map_or("off".to_string(), |f| f.to_string());
        format!("{lo},{hi},{formants},{}", self.min_pause_s)
    }

    /// The settings from [`Self::to_stored`]'s text, moved to the nearest
    /// allowed ones. `None` for a text it does not understand.
    pub fn from_stored(text: &str) -> Option<Self> {
        let mut presets = VoicePreset::PEOPLE.into_iter().chain(VoicePreset::ANIMALS);
        if let Some(preset) = presets.find(|p| p.key() == text) {
            return Some(preset.settings());
        }
        let number = |s: &str| s.parse::<f32>().ok().filter(|x| x.is_finite());
        let parts: Vec<&str> = text.split(',').collect();
        let [lo, hi, formants, pause] = parts[..] else {
            return None;
        };
        let formants = match formants {
            "off" => None,
            f => Some(number(f)?),
        };
        let pitch = (number(lo)?, number(hi)?);
        Some(Self::nearest(pitch, formants, number(pause)?))
    }

    /// The allowed settings that are nearest to these.
    pub fn nearest(pitch_hz: (f32, f32), formants_hz: Option<f32>, min_pause_s: f32) -> Self {
        // The lowest pitches first, so that they don't limit the formants.
        let any = Self {
            pitch_hz: PITCH_HZ,
            formants_up_to_hz: None,
            min_pause_s: PAUSE_S.0,
        }
        .with_pitch(PITCH_HZ.0, PITCH_HZ.0);
        match formants_hz {
            Some(hz) => any.with_formants_up_to(hz),
            None => any,
        }
        .with_pitch(pitch_hz.0, pitch_hz.1)
        .with_min_pause(min_pause_s)
    }

    /// The highest pitch that can be looked for: pitch and formants are
    /// measured on the same signal, which ends at the formant limit.
    fn pitch_top_hz(self) -> f32 {
        self.formants_up_to_hz
            .map_or(PITCH_HZ.1, |f| f.min(PITCH_HZ.1))
    }

    /// With a new lowest pitch, moved to the nearest allowed one.
    pub fn with_pitch_min(mut self, hz: f32) -> Self {
        self.pitch_hz.0 = within(hz, PITCH_HZ.0, self.pitch_hz.1 / MIN_PITCH_SPAN);
        self
    }

    /// With a new highest pitch, moved to the nearest allowed one.
    pub fn with_pitch_max(mut self, hz: f32) -> Self {
        let lowest = self.pitch_hz.0 * MIN_PITCH_SPAN;
        self.pitch_hz.1 = within(hz, lowest, self.pitch_top_hz());
        self
    }

    /// With a new pitch range, moved to the nearest allowed one.
    pub fn with_pitch(mut self, lo: f32, hi: f32) -> Self {
        let top = self.pitch_top_hz();
        self.pitch_hz.0 = within(lo, PITCH_HZ.0, top / MIN_PITCH_SPAN);
        self.with_pitch_max(hi)
    }

    /// With a new formant limit, moved to the nearest allowed one.
    pub fn with_formants_up_to(mut self, hz: f32) -> Self {
        let lowest = FORMANTS_HZ.0.max(self.pitch_hz.1);
        self.formants_up_to_hz = Some(within(hz, lowest, FORMANTS_HZ.1));
        self
    }

    pub fn without_formants(mut self) -> Self {
        self.formants_up_to_hz = None;
        self
    }

    pub fn with_min_pause(mut self, secs: f32) -> Self {
        self.min_pause_s = within(secs, PAUSE_S.0, PAUSE_S.1);
        self
    }

    /// The pitch range that goes with a formant limit when nothing else is
    /// said: adult speech's, in proportion. Scenes saved before the pitch
    /// range was a setting have this one.
    pub fn pitch_for_formants(up_to_hz: Option<f32>) -> (f32, f32) {
        let scale = up_to_hz.map_or(1.0, |f| f / SPEECH_FORMANTS_HZ);
        let (lo, hi) = SPEECH_PITCH_HZ;
        ((lo * scale).round(), (hi * scale).round())
    }

    /// How many times higher the formants are than in adult speech.
    pub fn formant_scale(self) -> f32 {
        self.formants_up_to_hz.unwrap_or(SPEECH_FORMANTS_HZ) / SPEECH_FORMANTS_HZ
    }

    /// The highest frequency that the measurement uses.
    pub fn top_hz(self) -> f32 {
        self.formants_up_to_hz.unwrap_or(self.pitch_hz.1)
    }

    pub fn params(self) -> VoiceParams {
        let speech = VoiceParams::default();
        let mut p = speech.scaled(self.formant_scale());
        (p.f0_min_hz, p.f0_max_hz) = self.pitch_hz;
        p.min_pause_s = self.min_pause_s;
        // The windows are speech's, and longer for a lower pitch. Shorter ones
        // for a higher pitch count the echoes of a call as syllables: an otter
        // recording with 20 whistles gave 20 syllables with these, 41 with
        // windows half as long and 133 with a fifth.
        let longer = (speech.f0_min_hz / self.pitch_hz.0).clamp(1.0, 4.0);
        p.frame_s = speech.frame_s * longer;
        p.hop_s = speech.hop_s * longer;
        match self.formants_up_to_hz {
            Some(top) => p.formant_ceiling_hz = top.max(self.pitch_hz.1),
            None => {
                // No pitch is under 0 Hz, so no frame gets formants.
                p.formant_f0_limit_hz = 0.0;
                // Room for the second harmonic of most of the range, for the
                // centroid and the tilt.
                p.formant_ceiling_hz = (self.pitch_hz.1 * 1.6).max(SPEECH_FORMANTS_HZ);
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> impl Iterator<Item = VoicePreset> {
        VoicePreset::PEOPLE.into_iter().chain(VoicePreset::ANIMALS)
    }

    #[test]
    fn every_preset_is_found_by_its_values_and_is_allowed() {
        for p in all() {
            let s = p.settings();
            assert_eq!(s.preset(), Some(p));
            assert_eq!(s.with_pitch(s.pitch_hz.0, s.pitch_hz.1), s, "{p:?}");
            assert_eq!(s.with_min_pause(s.min_pause_s), s, "{p:?}");
            if let Some(f) = s.formants_up_to_hz {
                assert_eq!(s.with_formants_up_to(f), s, "{p:?}");
            }
            let measured = VoiceSettings::of_measured(&s.of_pieces(), s.min_pause_s);
            assert_eq!(measured, s, "{p:?}");
        }
        assert_eq!(VoiceSettings::default().name(), "Adult speech");
        assert_eq!(
            VoiceSettings::default().with_min_pause(0.4).name(),
            "Custom"
        );
    }

    #[test]
    fn stored_settings_come_back() {
        let custom = VoiceSettings::default().with_min_pause(0.15);
        let settings = [
            custom,
            custom.without_formants(),
            VoicePreset::Bird.settings().with_pitch_max(20_000.0),
            VoicePreset::Bird.settings().with_formants_up_to(12_500.0),
        ];
        for s in all().map(VoicePreset::settings).chain(settings) {
            assert_eq!(VoiceSettings::from_stored(&s.to_stored()), Some(s));
        }
        let from = VoiceSettings::from_stored;
        assert_eq!(VoicePreset::Bird.settings().to_stored(), "bird");
        assert_eq!(custom.to_stored(), "60,600,5500,0.15");
        for bad in ["", "horse", "60,600", "60,600,NaN,0.3", "a,b,c,d"] {
            assert_eq!(from(bad), None, "{bad}");
        }
        // Out of range.
        let s = from("0,90000,3000,99").unwrap();
        assert_eq!((s.pitch_hz, s.min_pause_s), ((10.0, 3000.0), 5.0));
    }

    #[test]
    fn adult_speech_is_the_measurements_default() {
        assert_eq!(VoiceSettings::default().params(), VoiceParams::default());
    }

    #[test]
    fn typed_values_stay_measurable() {
        let s = VoiceSettings::default();
        assert_eq!(s.with_pitch_max(90_000.0).pitch_hz, (60.0, 5500.0));
        assert_eq!(s.with_pitch_max(1.0).pitch_hz, (60.0, 66.0));
        assert_eq!(s.with_pitch_min(0.0).pitch_hz, (10.0, 600.0));
        assert!(s.with_pitch_min(5000.0).pitch_hz.0 < 600.0);
        assert_eq!(s.with_formants_up_to(10.0).formants_up_to_hz, Some(1000.0));
        let bird = VoicePreset::Bird.settings();
        assert_eq!(bird.with_pitch_max(90_000.0).pitch_hz, (500.0, 20_000.0));
        for s in [
            s.with_pitch(10.0, 11.0),
            s.with_formants_up_to(40_000.0)
                .with_pitch(18_000.0, 20_000.0),
            bird.with_pitch(1e30, -5.0),
            s.with_formants_up_to(1000.0).with_pitch(1e30, 1e30),
        ] {
            let samples = vec![0.0_f32; 96_000];
            let frames = crate::dsp::voice::voice_frame_count(samples.len(), 96_000, &s.params());
            assert!(frames > 0, "{s:?}");
        }
    }

    #[test]
    fn the_old_formant_choices_keep_their_pitch_range() {
        let f = VoiceSettings::pitch_for_formants;
        assert_eq!(f(Some(5000.0)), VoicePreset::DeepAdult.settings().pitch_hz);
        assert_eq!(f(Some(8000.0)), VoicePreset::Child.settings().pitch_hz);
        assert_eq!(f(Some(22_000.0)), (240.0, 2400.0));
        assert_eq!(f(None), (60.0, 600.0));
    }
}
