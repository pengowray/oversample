//! Tells people from music for the Line drawing box, with the network for voices and
//! instruments (`sound_models::PlayersHeard`), which the Garden box uses too. BirdNET, which
//! chooses the kind of line, hears music in most talking (`moments::tell_apart`). While
//! BirdNET can't be used, this network chooses the kind of line (`moments::from_tags`).

use super::drawing_music::{can_use, measured};
use crate::classifier::moments;
use crate::live_sounds::{self, Heard};
use crate::measure;
use crate::pip::focus::{Focus, SoundId, SoundKey, Why};
use crate::sound_models::PlayersHeard;
use crate::state::AppState;
use oversample_ipc::moments::{
    DETAILS, PER_SECOND, QUIET, REGIONS, from_tags, has_talk_or_music, tell_apart,
};
use oversample_ipc::sound_models::{MUSIC_AT, SPEECH_AT, SoundModel, TAGS};
use std::collections::HashMap;

/// What the network says of a moment.
struct Told {
    /// How sure it is of speech and of music, 0 to 1.
    speech: f32,
    music: f32,
    /// The kinds of sound by its tags.
    alone: [f32; DETAILS],
}

fn told(reading: &[u8]) -> Told {
    let sure = |i: usize| f32::from(reading[i]) / 255.0;
    // The first of the tags is speech.
    let tag = |name: &str| {
        let n = TAGS.iter().position(|t| *t == name);
        n.map_or(0.0, |n| sure(SPEECH_AT + n))
    };
    Told {
        speech: sure(SPEECH_AT),
        music: sure(MUSIC_AT),
        alone: from_tags(tag),
    }
}

/// The network's reading in the middle of moment `m`.
fn reading_of(m: u32) -> usize {
    let at_s = (f64::from(m) + 0.5) / f64::from(PER_SECOND);
    (at_s * SoundModel::Players.per_second()) as usize
}

/// What the network says of the moments around the one shown.
#[derive(Default)]
pub(super) struct Voices {
    sound: Option<SoundId>,
    told: HashMap<u32, Told>,
    /// The moments that were last measured for, first and last.
    asked: Option<(u32, u32)>,
    /// BirdNET can't be used: it is not on the device, or has stopped with an error.
    pub alone: bool,
}

impl Voices {
    /// BirdNET's reading of moment `m`, with people and music told apart where the
    /// network has been asked. Without BirdNET's, the kinds of sound by the network.
    pub fn details(&self, key: SoundKey, m: u32) -> Option<[f32; DETAILS]> {
        let told = self.told.get(&m);
        match moments::details(key, m) {
            Some(heard) => {
                Some(told.map_or(heard, |t| tell_apart(&heard, t.speech, t.music)))
            }
            None => told.map(|t| t.alone),
        }
    }

    /// What the text names of `reading`. Without BirdNET the quiet region only says that no
    /// tag is sure, so it has no name, and `None` when it is the largest.
    pub fn to_name(&self, reading: [f32; DETAILS]) -> Option<[f32; DETAILS]> {
        if !self.alone {
            return Some(reading);
        }
        let quiet = reading[QUIET];
        let mut named = reading;
        named[QUIET] = 0.0;
        named[..REGIONS].iter().any(|w| *w > quiet).then_some(named)
    }

    /// Takes over what the network has said by now around the moment of `focus`. Returns
    /// the first and last moment with people or music that it has not been asked about, or
    /// of all moments while BirdNET can't be used.
    pub fn look(&mut self, state: AppState, focus: &Focus) -> Option<(u32, u32)> {
        if self.sound.as_ref() != Some(&focus.sound()) {
            *self = Self {
                sound: Some(focus.sound()),
                alone: self.alone,
                ..Self::default()
            };
        }
        let around = moments::around(moments::moment_at(focus.at_s));
        self.told.retain(|m, _| around.contains(m));
        let unknown: Vec<u32> = around
            .filter(|m| !self.told.contains_key(m))
            .filter(|&m| match moments::details(focus.key, m) {
                Some(r) => has_talk_or_music(&r),
                None => self.alone,
            })
            .collect();
        let ends = |of: &[u32]| Some((*of.first()?, *of.last()?));
        let Some(span) = ends(&unknown) else {
            self.asked = None;
            return None;
        };
        if focus.why == Why::Live {
            live_sounds::want(state, Heard::Players);
            for m in unknown {
                if let Some(t) = live_sounds::players_at(state, reading_of(m), told) {
                    self.told.insert(m, t);
                }
            }
            return None;
        }
        let sound = focus.recording()?;
        let pieces = measure::there::<PlayersHeard>(&sound, &(), samples(focus, span));
        let rate = f64::from(focus.key.rate);
        let each = SoundModel::Players.values();
        for &m in &unknown {
            let n = reading_of(m);
            let reading = pieces.iter().find_map(|(span, piece)| {
                let first = span.start as f64 / rate * SoundModel::Players.per_second();
                let at = n.checked_sub(first.round() as usize)? * each;
                piece.get(at..at + each)
            });
            if let Some(r) = reading {
                self.told.insert(m, told(r));
            }
        }
        let left: Vec<u32> = (unknown.into_iter())
            .filter(|m| !self.told.contains_key(m))
            .collect();
        let span = ends(&left);
        if span.is_none() {
            self.asked = None;
        }
        span
    }

    /// Whether to measure for `span`, which [`Self::look`] gave: not again for the same
    /// one, as the end of a recording and a network that stops have no readings.
    pub fn asks(&mut self, span: (u32, u32)) -> bool {
        self.asked.replace(span) != Some(span)
    }

    /// The network was not loaded yet.
    pub fn ask_again(&mut self) {
        self.asked = None;
    }
}

fn samples(focus: &Focus, (first, last): (u32, u32)) -> (u64, u64) {
    let at = |m: u32| focus.sample(f64::from(m) / f64::from(PER_SECOND));
    (at(first), at(last + 1))
}

/// Has the network hear the moments `span` of a recording. False when it still loads.
/// `asked`: a video waits for it.
pub(super) async fn hear(
    state: AppState,
    focus: &Focus,
    span: (u32, u32),
    asked: bool,
    wanted: &dyn Fn() -> bool,
) -> bool {
    let Some(sound) = focus.recording() else {
        return true;
    };
    match can_use(state, SoundModel::Players, asked).await {
        Some(true) => {
            measured::<PlayersHeard>(state, &sound, samples(focus, span), asked, wanted).await;
            true
        }
        Some(false) => true,
        None => false,
    }
}
