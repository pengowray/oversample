//! The notes and beats that the Line drawing box draws, for the sound around a
//! moment of a recording. Live sound has none yet.

use crate::beats::{self, BeatsHeard};
use crate::classifier::moments;
use crate::dsp::detected_notes::Detected;
use crate::measure;
use crate::pip::focus::{Focus, SoundId};
use crate::pip::{LinePart, LinePartsOff, LineStyle};
use crate::sound_models::{self, NotesHeard};
use crate::state::AppState;
use crate::web_util::call_js;
use leptos::prelude::untrack;
use oversample_ipc::moments::{FIRST_MARK, MARKS};
use oversample_ipc::sound_models::SoundModel;
use wasm_bindgen::JsValue;

/// What the pictures use, before and after their moment: the last 3 s, with the
/// start of a note that is held since before them.
const BEFORE_S: f64 = 10.0;
const AFTER_S: f64 = 3.0;
/// The region of music, and the mark of that name: `MUSIC` and `MARK_NAMES` in
/// `drawing.rs`.
const REGION: usize = super::drawing::MUSIC;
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
}

impl Wants {
    /// What a drawing uses at the moment of `focus`: the beats only where the
    /// model has heard music.
    pub fn of(style: LineStyle, off: LinePartsOff, focus: &Focus) -> Self {
        let has = |part: LinePart| part.is_in(style) && !off.has(part);
        let now = moments::moment_at(focus.at_s);
        let music = || {
            (moments::around(now).filter_map(|m| moments::details(focus.key, m)))
                .any(|r| r[REGION].max(r[MARK]) > LEAST_MUSIC)
        };
        Self {
            notes: has(LinePart::Played),
            beats: has(LinePart::Beats) && beats::can_find() && music(),
        }
    }
}

/// The notes and beats around a second of a sound.
pub(super) struct Music {
    sound: SoundId,
    second: u32,
    wants: Wants,
    /// `None`: not wanted, or the network can't be used.
    notes: Option<Vec<Detected>>,
    beats: Option<Vec<f64>>,
}

impl Music {
    /// These are of the sound of `focus`.
    pub fn is_of(&self, focus: &Focus) -> bool {
        self.sound == focus.sound()
    }

    /// These are the ones for `focus`.
    pub fn is_for(&self, focus: &Focus, wants: Wants) -> bool {
        self.second == focus.at_s as u32 && self.wants == wants && self.sound == focus.sound()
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
        let use_notes = wants.notes
            && if asked {
                sound_models::get_ready(state, SoundModel::Notes).await
            } else {
                untrack(|| sound_models::ready(state, SoundModel::Notes))
            };
        // Loading: again at the next tick.
        if wants.notes && !use_notes && !asked {
            let failed = untrack(|| sound_models::trouble(state, SoundModel::Notes)).is_some();
            if !failed {
                return None;
            }
        }
        let notes = if use_notes {
            let s = &sound;
            if asked {
                measure::get::<NotesHeard>(state, s, &(), &(), span, wanted).await
            } else {
                measure::get_in_view::<NotesHeard>(state, s, &(), &(), span, wanted).await
            }
        } else {
            None
        };
        let beats = if wants.beats {
            let s = &sound;
            if asked {
                measure::get::<BeatsHeard>(state, s, &(), &(), span, wanted).await
            } else {
                measure::get_in_view::<BeatsHeard>(state, s, &(), &(), span, wanted).await
            }
        } else {
            None
        };
        wanted().then(|| Self {
            sound: focus.sound(),
            second,
            wants,
            notes,
            beats,
        })
    }

    /// Gives them to the script.
    pub fn send(&self, el: &JsValue) {
        let notes = self.notes.as_ref().map_or(JsValue::NULL, |notes| {
            let numbers: Vec<f32> = (notes.iter())
                .flat_map(|n| [f32::from(n.midi), n.start_s as f32, n.end_s as f32, n.sure])
                .collect();
            js_sys::Float32Array::from(&numbers[..]).into()
        });
        let beats = (self.beats.as_ref())
            .map_or(JsValue::NULL, |b| js_sys::Float64Array::from(&b[..]).into());
        call_js("oversampleLineDrawing", "music", &[el, &notes, &beats]);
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
