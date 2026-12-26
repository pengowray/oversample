//! The Voice tab's Keep: the pitch, each formant and each pause as
//! annotations, which Regenerate can make again (`crate::kept::measured`).
//!
//! Syllables are left out. They are moments without a length, and there can be
//! thousands of them.

use super::text::{hz, hz_value, khz_text, pitch_text, secs_text as short_secs};
use super::{secs_text, speech_net_asked, VoiceSettings};
use crate::canvas::voice_marks::{formant_colors, PAUSE_COLOR, PITCH_COLOR};
use crate::dsp::voice::{
    summarize_voice, voice_rhythm, Speech, SpeechOfPart, VoiceOfPart, VoicePart, VoicePieceSettings,
};
use crate::kept::makers::Row;
use crate::kept::measured::{Again, KeptMeasure, Measured, NewSet};
use crate::measure;
use serde::{Deserialize, Serialize};

/// The network that finds speech, in a `.batm` file.
const SPEECH_DETECTOR: &str = "silero-vad-6.3";

/// [`VoiceSettings`] in a `.batm` file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// The lowest and highest pitch looked for.
    pitch_hz: (f32, f32),
    /// Left out when no formants were looked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    formants_up_to_hz: Option<f32>,
    shortest_pause_s: f32,
    /// [`SPEECH_DETECTOR`]. Left out when its file could not be loaded: the
    /// pauses are then from the loudness, also in speech.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    speech_detector: Option<String>,
}

impl Saved {
    fn settings(&self) -> VoiceSettings {
        VoiceSettings::nearest(self.pitch_hz, self.formants_up_to_hz, self.shortest_pause_s)
    }
}

impl KeptMeasure for VoiceOfPart {
    const ID: &'static str = "voice-1";
    const TITLE: &'static str = "Voice";
    type Saved = Saved;
    /// Where there is speech. `None` without the network.
    type Extra = Option<Speech>;

    fn save(pieces: &VoicePieceSettings, min_pause_s: &f32, speech: &Option<Speech>) -> Saved {
        let s = VoiceSettings::of_measured(pieces, *min_pause_s);
        Saved {
            pitch_hz: s.pitch_hz,
            formants_up_to_hz: s.formants_up_to_hz,
            shortest_pause_s: s.min_pause_s,
            speech_detector: speech.is_some().then(|| SPEECH_DETECTOR.to_string()),
        }
    }

    fn load(saved: Saved) -> Result<(VoicePieceSettings, f32), String> {
        if let Some(other) = saved.speech_detector.as_ref() {
            if other != SPEECH_DETECTOR {
                return Err(format!(
                    "made with the speech detector {other}, which this version doesn't have"
                ));
            }
        }
        let s = saved.settings();
        Ok((s.of_pieces(), s.min_pause_s))
    }

    fn rows(saved: &Saved) -> Vec<Row> {
        let s = saved.settings();
        let mut rows = vec![
            ("Voice of", s.name().to_string()),
            ("Pitch looked for", pitch_text(s)),
        ];
        if let Some(top) = s.formants_up_to_hz {
            rows.push(("Formants up to", format!("{}\u{a0}kHz", khz_text(top))));
        }
        let pause = format!("{}\u{a0}s", short_secs(s.min_pause_s));
        rows.push(("Shortest pause", pause));
        rows
    }

    // The network takes about as long as the pitch and formants.
    fn extra_share(saved: &Saved) -> f64 {
        match saved.speech_detector {
            Some(_) => 0.5,
            None => 0.0,
        }
    }

    async fn extra(
        saved: &Saved,
        again: &Again,
        part: &Measured,
        done: impl Fn(f64),
    ) -> Option<Option<Speech>> {
        if saved.speech_detector.is_none() {
            return Some(None);
        }
        let Some(net) = speech_net_asked(again.state, &again.alive).await else {
            if (again.alive)() {
                again.state.show_error_toast(
                    "Couldn't regenerate: the speech detector couldn't be loaded.",
                );
            }
            return None;
        };
        let speech = measure::get_with_progress::<SpeechOfPart>(
            again.state,
            &part.sound,
            &net,
            &(),
            part.span,
            &again.alive,
            &done,
        );
        Some(Some(speech.await?))
    }

    fn annotate(voice: &VoicePart, speech: &Option<Speech>, set: &mut NewSet) {
        let rhythm = voice_rhythm(&voice.track, speech.as_ref());
        let sum = summarize_voice(&voice.track, &rhythm);
        let (Some(pitch), Some(lo), Some(hi)) = (sum.f0_median_hz, sum.f0_p5_hz, sum.f0_p95_hz)
        else {
            return;
        };
        let part = set.part;
        set.group(Self::TITLE);
        // A steady pitch gets some height, so that its box can be selected.
        let band = (lo.min(pitch * 0.99), hi.max(pitch * 1.01));
        set.region(
            part,
            Some((band.0.into(), band.1.into())),
            format!("Pitch {} ({} to {})", hz(pitch), hz_value(lo), hz(hi)),
            Some(PITCH_COLOR),
        );
        for (i, f) in sum.formant_medians.iter().enumerate() {
            let Some(f) = f else { continue };
            let half = f.bandwidth_hz / 2.0;
            set.region(
                part,
                Some((
                    (f.freq_hz - half).max(0.0).into(),
                    (f.freq_hz + half).into(),
                )),
                format!("F{} {}", i + 1, hz(f.freq_hz)),
                Some(formant_colors()[i]),
            );
        }
        if rhythm.pauses_s.is_empty() {
            return;
        }
        // A group of its own: there can be many.
        set.group("Pauses");
        for (from, to) in rhythm.pauses_s {
            set.region(
                (part.0 + from, part.0 + to),
                None,
                format!("Pause {}", secs_text(to - from)),
                Some(PAUSE_COLOR),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::VoicePreset;

    #[test]
    fn saved_settings_are_read_back() {
        for preset in [VoicePreset::AdultSpeech, VoicePreset::Bird] {
            let s = preset.settings();
            for speech in [None, Some(Speech::default())] {
                let saved = VoiceOfPart::save(&s.of_pieces(), &s.min_pause_s, &speech);
                let value = crate::kept::record::to_file_value(&saved);
                let back: Saved = crate::kept::makers::read(&value).unwrap();
                assert_eq!(back, saved);
                assert_eq!(VoiceOfPart::load(back), Ok((s.of_pieces(), s.min_pause_s)));
            }
        }
        let text = "pitch_hz: [500, 10000]\nshortest_pause_s: 0.05\nspeech_detector: other-2";
        let other: Saved = yaml_serde::from_str(text).unwrap();
        let rows = VoiceOfPart::rows(&other);
        assert_eq!(rows[0], ("Voice of", "Bird".to_string()));
        assert_eq!(rows.len(), 3);
        assert!(VoiceOfPart::load(other).is_err());
    }
}
