//! The notes and beats that the Line drawing box draws, for the sound around a
//! moment.

use super::drawing_voices::Voices;
use crate::beats::{self, BeatsHeard};
use crate::classifier::moments;
use crate::dsp::detected_notes::Detected;
use crate::line_feed::Feed;
use crate::live_sounds::{self, Heard};
use crate::measure;
use crate::pip::focus::{Focus, SoundId};
use crate::pip::{LinePart, LinePartsOff, LineStyle};
use crate::sound_models::bars::{self, Beat};
use crate::sound_models::{self, BarsHeard, NotesHeard, SoundModelsStateStoreFields};
use crate::region::Sound;
use crate::state::AppState;
use crate::web_util::call_js;
use leptos::prelude::*;
use oversample_core::measure::Measure;
use oversample_ipc::moments::{FIRST_MARK, MARKS};
use oversample_ipc::sound_models::SoundModel;
use std::rc::Rc;
use wasm_bindgen::JsValue;

/// What the pictures use, before and after their moment: the last 3 s, with the
/// start of a note that is held since before them.
const BEFORE_S: f64 = 10.0;
const AFTER_S: f64 = 3.0;
/// Longer than until the next notes of live sound.
const GOES_ON_S: f64 = 1.0;
/// The region of music, and the mark of that name: `MARK_NAMES` in `drawing.rs`.
const REGION: usize = oversample_ipc::moments::MUSIC;
const MARK: usize = FIRST_MARK + 6;
const _: () = assert!(MARKS.len() > 6);
/// With less music than this the script has no beat (`tune` in
/// `js/line-regions.js`).
const LEAST_MUSIC: f32 = 0.15;

/// What to measure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Wants {
    notes: bool,
    beats: bool,
    /// The beats of the model that also finds bars: only for a recording, and when
    /// the user has downloaded it.
    bars: bool,
}

impl Wants {
    /// What a drawing uses at the moment of `focus`: the beats only where the
    /// model has heard music.
    pub fn of(
        state: AppState,
        style: LineStyle,
        off: LinePartsOff,
        focus: &Focus,
        voices: &Voices,
    ) -> Self {
        let has = |part: LinePart| part.is_in(style) && !off.has(part);
        let now = moments::moment_at(focus.at_s);
        let music = || {
            (moments::around(now).filter_map(|m| voices.details(focus.key, m)))
                .any(|r| r[REGION].max(r[MARK]) > LEAST_MUSIC)
        };
        let in_music = has(LinePart::Beats) && music();
        // Until the model is loaded aubio's beats are drawn. A video has loaded it
        // (`get_ready`).
        let bars = in_music
            && focus.recording().is_some()
            && untrack(|| bars::is_stored(state) && sound_models::ready(state, SoundModel::Beats));
        Self {
            notes: has(LinePart::Played),
            beats: in_music && (bars || beats::can_find()),
            bars,
        }
    }
}

/// Loads the beat model for a video, if the user has downloaded it and `off` has no
/// beats in it.
pub(super) async fn get_ready(state: AppState, style: LineStyle, off: LinePartsOff) {
    let shown = LinePart::Beats.is_in(style) && !off.has(LinePart::Beats);
    if shown && untrack(|| bars::is_stored(state)) {
        sound_models::get_ready(state, SoundModel::Beats).await;
    }
}

/// Whether `model` can be used. `None` while it loads: again at the next tick. A
/// video waits for it (`asked`).
pub(super) async fn can_use(state: AppState, model: SoundModel, asked: bool) -> Option<bool> {
    if asked {
        return Some(sound_models::get_ready(state, model).await);
    }
    let can = untrack(|| sound_models::ready(state, model));
    let failed = || untrack(|| sound_models::trouble(state, model)).is_some();
    (can || failed()).then_some(can)
}

pub(super) async fn measured<M: Measure<Settings = (), Join = ()>>(
    state: AppState,
    sound: &Sound,
    span: (u64, u64),
    asked: bool,
    wanted: &dyn Fn() -> bool,
) -> Option<M::Out> {
    if asked {
        measure::get::<M>(state, sound, &(), &(), span, wanted).await
    } else {
        measure::get_in_view::<M>(state, sound, &(), &(), span, wanted).await
    }
}

/// aubio's beats: which of them start a bar is not known.
fn no_bars(beats: Vec<f64>) -> Vec<Beat> {
    let beat = |at_s| Beat { at_s, first: false };
    beats.into_iter().map(beat).collect()
}

/// The notes and beats around a second of a sound.
pub(super) struct Music {
    sound: SoundId,
    second: u32,
    /// Counts the results of live sound. 0 for a recording.
    heard: u32,
    wants: Wants,
    /// `None`: not wanted, or the network can't be used.
    notes: Option<Vec<Detected>>,
    beats: Option<Vec<Beat>>,
}

impl Music {
    /// These are the ones for `focus`.
    pub fn is_for(&self, focus: &Focus, wants: Wants) -> bool {
        self.second == focus.at_s as u32 && self.wants == wants && self.sound == focus.sound()
    }

    /// These are the last ones heard in live sound.
    pub fn is_newest(&self, state: AppState, wants: Wants) -> bool {
        self.wants == wants
            && state.sound_models.heard_live().try_get_untracked() == Some(self.heard)
    }

    /// What has been heard of the microphone's sound, up to half a second behind it.
    /// A note that goes on at the end is taken to go on until more is heard: how loud
    /// it is drawn comes from the sound itself.
    pub fn live(state: AppState, focus: &Focus, wants: Wants) -> Self {
        for (wanted, what) in [(wants.notes, Heard::Notes), (wants.beats, Heard::Beats)] {
            if wanted {
                live_sounds::want(state, what);
            }
        }
        let from_s = focus.at_s - BEFORE_S;
        Self {
            sound: focus.sound(),
            second: focus.at_s as u32,
            heard: state.sound_models.heard_live().get_untracked(),
            wants,
            notes: wants.notes.then(|| {
                let (mut notes, until_s) = live_sounds::notes(state, from_s, f64::INFINITY);
                for n in notes.iter_mut().filter(|n| n.end_s > until_s - 0.03) {
                    n.end_s += GOES_ON_S;
                }
                notes
            }),
            beats: wants.beats.then(|| no_bars(live_sounds::beats(state, from_s))),
        }
    }

    /// Measures them, or reads them from the pieces kept. `None` when `wanted`
    /// turns false first, and for live sound. `asked`: a video waits for them.
    pub async fn around(
        state: AppState,
        focus: &Focus,
        wants: Wants,
        asked: bool,
        wanted: &dyn Fn() -> bool,
    ) -> Option<Self> {
        let sound = focus.recording()?;
        let second = focus.at_s as u32;
        let span = (
            sound.sample(f64::from(second) - BEFORE_S),
            sound.sample(f64::from(second) + 1.0 + AFTER_S),
        );
        let use_notes = wants.notes && can_use(state, SoundModel::Notes, asked).await?;
        let s = &sound;
        let notes = if use_notes {
            measured::<NotesHeard>(state, s, span, asked, wanted).await
        } else {
            None
        };
        let bars = if wants.bars {
            measured::<BarsHeard>(state, s, span, asked, wanted).await
        } else {
            None
        };
        // Without the model, and when it stops with an error.
        let beats = if wants.beats && bars.is_none() && wanted() {
            measured::<BeatsHeard>(state, s, span, asked, wanted).await.map(no_bars)
        } else {
            bars
        };
        wanted().then(|| Self {
            sound: focus.sound(),
            second,
            heard: 0,
            wants,
            notes,
            beats,
        })
    }

    /// Gives them to the script.
    fn send(&self, el: &JsValue) {
        let notes = self.notes.as_ref().map_or(JsValue::NULL, |notes| {
            let numbers: Vec<f32> = (notes.iter())
                .flat_map(|n| [f32::from(n.midi), n.start_s as f32, n.end_s as f32, n.sure])
                .collect();
            js_sys::Float32Array::from(&numbers[..]).into()
        });
        // Two numbers for each beat: when, and 1 for the first of a bar.
        let beats = self.beats.as_ref().map_or(JsValue::NULL, |beats| {
            let numbers: Vec<f64> = (beats.iter())
                .flat_map(|b| [b.at_s, f64::from(u8::from(b.first))])
                .collect();
            js_sys::Float64Array::from(&numbers[..]).into()
        });
        call_js("oversampleLineDrawing", "music", &[el, &notes, &beats]);
    }
}

/// The notes and beats that the script has, and the count of the sounds it had been
/// told of then: it forgets them at a new one.
#[derive(Default)]
pub(super) struct Sent(Option<(u32, Rc<Music>)>);

impl Sent {
    /// The script has the ones for `focus`.
    pub fn is_for(&self, feed: &Feed, focus: &Focus, wants: Wants) -> bool {
        (self.0.as_ref()).is_some_and(|(n, m)| *n == feed.starts() && m.is_for(focus, wants))
    }

    /// Sends the script `music`, if it is new and of this sound.
    pub fn send(&mut self, feed: &Feed, focus: &Focus, music: Option<&Rc<Music>>, el: &JsValue) {
        let Some(new) = music.filter(|n| n.sound == focus.sound()) else {
            return;
        };
        let is_old = |(n, old): &(u32, Rc<Music>)| *n == feed.starts() && Rc::ptr_eq(old, new);
        if !self.0.as_ref().is_some_and(is_old) {
            new.send(el);
            self.0 = Some((feed.starts(), new.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use oversample_core::canvas::note_picture::note_colour;

    /// The script draws notes in the Chromagram's colours.
    #[test]
    fn the_script_has_the_note_colours() {
        let script = include_str!("../../../js/line-music.js");
        let colours: Vec<_> = (0..12).map(|n| format!("{:?}", note_colour(n))).collect();
        let line = format!("const NOTE_RGB = [{}];", colours.join(", "));
        assert!(script.contains(&line), "{line}");
    }
}
