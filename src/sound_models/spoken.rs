//! The speech sounds where there is speech. The network that names them gives a
//! name to any sound, so the Voice tab's speech network (Silero VAD) says first
//! where speech is, and the sounds are measured only if there is some.

use super::{get_ready, ready, while_live, SpeechHeard};
use crate::dsp::speech_sounds::{timed, Timed};
use crate::dsp::voice::{speech_near, SpeechOfPart};
use crate::live_sounds::{self, Heard};
use crate::measure::{self, ahead, StripWanted};
use crate::pip::focus::{Focus, SoundId};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::{load_speech_file, speech_net, view_secs, SpeechFile, AHEAD_S};
use leptos::prelude::*;
use oversample_ipc::sound_models::SoundModel;

/// The speech network misses the first and last tenth of a second of a word that
/// begins or ends with a quiet sound (s, f, t).
pub const NEAR_S: f64 = 0.1;

/// The speech sounds of `sound` in the main view, or of the microphone's sound while
/// `live`. Call once, in the component that has the main view.
pub fn speech_strip(
    state: AppState,
    sound: impl Fn() -> Option<Sound> + Copy + Send + Sync + 'static,
    live: impl Fn() -> bool + Copy + Send + Sync + 'static,
) -> Memo<Vec<Timed>> {
    let live = while_live(state, Heard::Speech, live);
    let sound = Memo::new(move |_| sound());
    let view = move |sound: &Sound| {
        let (from, to) = view_secs(state)?;
        let ahead = sound.sample((to - from).max(AHEAD_S));
        Some(((sound.sample(from), sound.sample(to)), ahead))
    };
    Effect::new(move |_| {
        if sound.with(Option::is_some) {
            load_speech_file(state);
        }
    });
    let speech = ahead::<SpeechOfPart>(state, move || {
        let sound = sound.get()?;
        let SpeechFile::Loaded(settings) = state.voice.speech_file().get() else {
            return None;
        };
        let (view, ahead) = view(&sound)?;
        Some(StripWanted {
            sound,
            settings,
            view,
            before: 0,
            ahead,
        })
    });
    let rate = move || sound.with(|s| s.as_ref().map_or(1, |s| s.key.rate));
    let any = Memo::new(move |_| {
        let end_s = sound.with(|s| s.as_ref().map_or(0.0, |s| s.total as f64 / s.rate()));
        speech.pieces.with(|p| speech_near(p, rate(), 0.0, end_s))
    });
    let sounds = ahead::<SpeechHeard>(state, move || {
        let sound = sound.get().filter(|_| any.get())?;
        let (view, ahead) = view(&sound)?;
        ready(state, SoundModel::Speech).then_some(StripWanted {
            sound,
            settings: (),
            view,
            before: 0,
            ahead,
        })
    });
    Memo::new(move |_| {
        if live.get() {
            state.sound_models.heard_live().track();
            return live_sounds::speech(state);
        }
        let Some(key) = sound.with(|s| s.as_ref().map(|s| s.key)) else {
            return Vec::new();
        };
        speech.pieces.with(|speech| {
            sounds.pieces.with(|p| {
                let mut found = timed(p, key.rate, SpeechHeard::per_second(), |t| {
                    speech_near(speech, key.rate, t, NEAR_S)
                });
                live_sounds::fill_speech(key, p.iter().map(|(span, _)| *span), &mut found);
                // Those heard live, where the recording has been found to have no speech.
                let listened = |t: f64| {
                    let at = (t * f64::from(key.rate)) as u64;
                    speech.iter().any(|(s, _)| (s.start..s.end).contains(&at))
                };
                found.retain(|(t, _)| {
                    !listened(*t) || speech_near(speech, key.rate, *t, NEAR_S)
                });
                found
            })
        })
    })
}

/// The speech sounds around a second of a sound, for the Formants box.
pub struct Spoken {
    sound: SoundId,
    second: u32,
    /// Empty where there is no speech.
    pub sounds: Vec<Timed>,
}

impl Spoken {
    pub fn is_for(&self, focus: &Focus) -> bool {
        self.second == focus.at_s.max(0.0) as u32 && self.sound == focus.sound()
    }

    /// These are of the sound of `focus`, and have speech between `from_s` and
    /// its moment.
    pub fn has_speech(&self, focus: &Focus, from_s: f64) -> bool {
        self.sound == focus.sound()
            && (self.sounds.iter()).any(|(t, _)| (from_s..=focus.at_s).contains(t))
    }

    /// Those of the microphone's sound so far.
    pub fn live(state: AppState, focus: &Focus) -> Self {
        live_sounds::want(state, Heard::Speech);
        Self {
            sound: focus.sound(),
            second: focus.at_s.max(0.0) as u32,
            sounds: live_sounds::speech(state),
        }
    }

    /// Measures them, or reads them from the pieces kept. `None` when `wanted`
    /// turns false first, without a network, and for live sound. `asked`: a
    /// video waits for them.
    pub async fn around(
        state: AppState,
        focus: &Focus,
        asked: bool,
        wanted: &dyn Fn() -> bool,
    ) -> Option<Self> {
        let sound = focus.recording()?;
        let second = focus.at_s.max(0.0) as u32;
        // The path has the last second.
        let span = (
            sound.sample(f64::from(second) - 1.2),
            sound.sample(f64::from(second) + 2.0),
        );
        let net = speech_net(state).await?;
        let speech = if asked {
            measure::get::<SpeechOfPart>(state, &sound, &net, &(), span, wanted).await
        } else {
            measure::get_in_view::<SpeechOfPart>(state, &sound, &net, &(), span, wanted).await
        }?;
        let from_s = span.0 as f64 / sound.rate();
        let is_speech = |t: f64| speech.near(t - from_s, NEAR_S);
        let sounds = if !speech.any() {
            Vec::new()
        } else {
            if !get_ready(state, SoundModel::Speech).await {
                return None;
            }
            let all = if asked {
                measure::get::<SpeechHeard>(state, &sound, &(), &(), span, wanted).await
            } else {
                measure::get_in_view::<SpeechHeard>(state, &sound, &(), &(), span, wanted).await
            }?;
            all.into_iter().filter(|(t, _)| is_speech(*t)).collect()
        };
        Some(Self {
            sound: focus.sound(),
            second,
            sounds,
        })
    }
}
