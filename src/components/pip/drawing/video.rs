//! The Line drawing in an MP4 export (`super::super::video`): it draws its own moments, each
//! with all that its picture uses. Without BirdNET+ V3.0, or when a network stops, the
//! picture is made without what it hears, as on screen.

use super::{named_slower, reading_of_second, send_readings, sounds_like};
use super::{Heard, Moment, SoundsLike};
use crate::classifier::moments;
use crate::components::line_model::VideoModel;
use crate::components::pip::drawing_bats::{self, Bats, Hears};
use crate::components::pip::drawing_music::{self, Music, Sent as MusicSent, Wants};
use crate::components::pip::drawing_voices::{hear, Voices};
use crate::components::pip::video::part_from;
use crate::line_feed::Feed;
use crate::pip::focus::Focus;
use crate::pip::{LinePartsOff, LineStyle};
use crate::sound_models;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::call_js;
use leptos::prelude::*;
use oversample_ipc::sound_models::SoundModel;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{HtmlCanvasElement, HtmlElement};

/// What to tell the user about a video that has no BirdNET from `at_ms` on, and from
/// `grey_from` on no network for voices either.
fn note_without(style: LineStyle, why: &str, at_ms: f64, grey_from: Option<f64>) -> String {
    let part = part_from(at_ms);
    let shows = match (style, grey_from) {
        // Strokes has nothing but what the model gives.
        (LineStyle::Strokes, _) => "is empty",
        (_, Some(from)) if part_from(from) == part => "shows only a grey line",
        _ => "has fewer kinds of lines",
    };
    let note = format!("The Line drawing box {shows} {part}: {why}.");
    match grey_from {
        Some(from) if shows == "has fewer kinds of lines" => {
            let part = part_from(from);
            format!("{note} It shows only a grey line {part}: the AI model for voices and instruments stopped.")
        }
        _ => note,
    }
}

/// The drawing in an MP4 export, in an element of its own.
pub(in crate::components::pip) struct ForVideo {
    hears: Hears,
    bats: RefCell<Bats>,
    el: HtmlElement,
    style: LineStyle,
    off: LinePartsOff,
    sent: Feed,
    music: MusicSent,
    voices: Voices,
    at_s: f64,
    /// The text under the picture.
    facts: Option<SoundsLike>,
    model: VideoModel,
    /// Why there is no BirdNET in the whole video.
    without: Option<String>,
    /// From when on, ms, the network for voices could not be used either.
    grey_from: Option<f64>,
}

impl ForVideo {
    /// `el` is in the page and out of sight.
    pub(in crate::components::pip) fn new(state: AppState, el: HtmlElement, hears: Hears) -> Self {
        Self {
            hears,
            bats: RefCell::default(),
            el,
            style: state.viewmode.pip_drawing_style().get_untracked(),
            off: state.viewmode.pip_drawing_off().get_untracked(),
            sent: Feed::default(),
            music: MusicSent::default(),
            voices: Voices::default(),
            at_s: 0.0,
            facts: None,
            model: VideoModel::new(),
            without: None,
            grey_from: None,
        }
    }

    /// Whether a video can have a drawing of `style` without BirdNET.
    pub(in crate::components::pip) async fn can_do_without(state: AppState, style: LineStyle, hears: Hears) -> bool {
        let works = async || sound_models::get_ready(state, SoundModel::Players).await;
        style != LineStyle::Strokes && (hears != Hears::Low || works().await)
    }

    /// Draws without BirdNET, which can't be used: `why`.
    pub(in crate::components::pip) fn without(&mut self, why: String) {
        self.without = Some(why);
    }

    /// Gives the script all that the picture at `focus` uses, `now` ms into the
    /// video. With the model stopped, only the readings there are.
    pub(in crate::components::pip) async fn step(&mut self, state: AppState, focus: &Focus, now: f64) {
        if self.hears != Hears::Low {
            return self.step_high(state, focus, now).await;
        }
        let wanted = || moments::wanted_for_picture(focus);
        if self.without.is_none() {
            self.model.read(state, focus, now, wanted).await;
        }
        // Once that network has stopped too, the rest of the video is without it.
        let no_birdnet = self.without.is_some() || self.model.stopped().is_some();
        if no_birdnet && self.grey_from.is_none() {
            self.voices.alone = Self::can_do_without(state, self.style, self.hears).await;
            if !self.voices.alone {
                self.voices.end(focus.key);
                self.grey_from = Some(now);
            }
        }
        if state.export.cancel().get_untracked() {
            return;
        }
        let at_s = focus.at_s;
        while (self.sent.send_sound(state, focus, at_s, &self.el)).await {}
        let wanted = || !state.export.cancel().get_untracked();
        if let Some(span) = self.voices.look(state, focus) {
            if self.voices.asks(span) {
                hear(state, focus, span, true, &wanted).await;
                self.voices.look(state, focus);
            }
        }
        let read = |m| self.voices.details(focus.key, m);
        let layers = |m, sent| moments::layers(focus.key, m, sent);
        self.sent.send_readings(at_s, &self.el, read, layers);
        drawing_music::get_ready(state, self.style, self.off).await;
        let wants = Wants::of(state, self.style, self.off, focus, &self.voices);
        if !self.music.is_for(&self.sent, focus, wants) {
            let music = Music::around(state, focus, wants, true, &wanted).await;
            self.music
                .send(&self.sent, focus, music.map(Rc::new).as_ref(), &self.el);
        }
        self.at_s = at_s;
        let read = |m| self.voices.details(focus.key, m);
        self.facts = reading_of_second(read, at_s, false)
            .and_then(|r| self.voices.to_name(r))
            .map(|r| sounds_like(&r, Heard::of(self.hears, focus.key.rate)));
    }

    /// The same for bats and other high sound, which has no people, notes or beats.
    async fn step_high(&mut self, state: AppState, focus: &Focus, now: f64) {
        let sound = focus.sound();
        let focus = self.hears.drawn(focus.clone());
        let slowed = self.hears.read(&focus);
        while drawing_bats::measure(&self.bats, state, &slowed).await {}
        if self.without.is_none() {
            let wanted = || match self.hears {
                Hears::High => self.bats.borrow().wanted_for_picture(&slowed),
                _ => moments::wanted_for_picture(&slowed),
            };
            self.model.read(state, &slowed, now, wanted).await;
        }
        if state.export.cancel().get_untracked() {
            return;
        }
        let at_s = focus.at_s;
        self.sent.set_high(self.hears == Hears::High);
        while (self.sent.send_sound(state, &focus, at_s, &self.el)).await {}
        let no_birdnet = self.without.is_some() || self.model.stopped().is_some();
        let bats = self.bats.borrow();
        self.facts = named_slower(self.hears, &slowed, &bats, at_s, false)
            .map(|r| sounds_like(&r, Heard::of(self.hears, focus.key.rate)));
        let m = Moment {
            hears: self.hears,
            sound,
            focus,
            at_s,
            block_s: 0.0,
        };
        send_readings(
            &mut self.sent,
            &m,
            &self.el,
            &self.voices,
            &bats,
            no_birdnet,
        );
        self.at_s = at_s;
    }

    /// What to tell the user about the video once it is made.
    pub(in crate::components::pip) fn note(&self) -> Option<String> {
        let (why, at_ms) = match (&self.without, self.model.stopped()) {
            (Some(why), _) => (why.clone(), 0.0),
            (None, Some((why, at_ms))) => (format!("BirdNET+ V3.0 stopped{why}"), at_ms),
            (None, None) => return None,
        };
        Some(note_without(self.style, &why, at_ms, self.grey_from))
    }

    /// The picture, `scale` px for each px of the element.
    pub(in crate::components::pip) fn picture(&self, scale: f64) -> Option<HtmlCanvasElement> {
        call_js(
            "oversampleLineDrawing",
            "picture",
            &[
                &self.el,
                &JsValue::from_f64(self.at_s),
                &JsValue::from_str(self.style.key()),
                &JsValue::from_f64(scale),
                &JsValue::from_str(&self.off.text()),
            ],
        )?
        .dyn_into()
        .ok()
    }

    pub(in crate::components::pip) fn element(&self) -> &HtmlElement {
        &self.el
    }

    pub(in crate::components::pip) fn facts(&self) -> Option<&SoundsLike> {
        self.facts.as_ref()
    }
}

impl Drop for ForVideo {
    fn drop(&mut self) {
        call_js("oversampleLineDrawing", "dispose", &[&self.el]);
        self.el.remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_s_note_says_what_is_missing_and_from_when() {
        let why = "BirdNET+ V3.0 is not downloaded";
        let rings = LineStyle::ALL[0];
        assert_eq!(
            note_without(rings, why, 0.0, None),
            format!("The Line drawing box has fewer kinds of lines in the whole video: {why}.")
        );
        assert_eq!(
            note_without(rings, why, 0.0, Some(0.0)),
            format!("The Line drawing box shows only a grey line in the whole video: {why}.")
        );
        assert_eq!(
            note_without(rings, why, 0.0, Some(5000.0)),
            format!(
                "The Line drawing box has fewer kinds of lines in the whole video: {why}. It shows \
                 only a grey line after 5s in the video: the AI model for voices and instruments \
                 stopped."
            )
        );
        assert_eq!(
            note_without(
                LineStyle::Strokes,
                "BirdNET+ V3.0 stopped",
                5000.0,
                Some(5000.0)
            ),
            "The Line drawing box is empty after 5s in the video: BirdNET+ V3.0 stopped."
        );
    }
}
