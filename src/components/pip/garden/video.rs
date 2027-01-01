//! The Garden in an MP4 export (`super::super::video`): a garden of its own, out of sight
//! (`js/garden/film.js`), seen from where the one on screen is seen when the export starts.
//! Each frame waits for all that its picture is made from. Without BirdNET+ V3.0, or when a
//! network stops, the picture is made without what it hears, as on screen.

use super::{around, give_bed, give_notes, give_players, give_reading, give_voice};
use super::{garden_module, slow, Garden, Module};
use crate::classifier::moments::{self, WhoInUse};
use crate::components::line_model::VideoModel;
use crate::components::pip::video::part_from;
use crate::measure;
use crate::pip::focus::Focus;
use crate::region::Sound;
use crate::settings::{self, keys};
use crate::sound_models::{self, NotesHeard, PlayersHeard, SpeechHeard};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::dsp::garden::{Beds, PIECE_S};
use oversample_core::dsp::voice::VoiceOfPart;
use oversample_core::measure::{Measure, Span};
use oversample_ipc::sound_models::SoundModel;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{HtmlCanvasElement, HtmlElement};

/// What [`Film::grow`] says that a picture needs too, added.
const NOTES: i32 = 1;
const VOICE: i32 = 2;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(method, js_name = openFilm)]
    fn open_film(this: &Module, el: &web_sys::Element) -> js_sys::Promise;

    /// A garden for a video. Its `missing` has only what the picture needs.
    #[wasm_bindgen(extends = Garden)]
    type Film;
    /// Makes the garden up to the moment. -1: some of the sound is missing. Else [`NOTES`]
    /// and [`VOICE`].
    #[wasm_bindgen(method, catch)]
    fn grow(this: &Film, at_s: f64) -> Result<i32, JsValue>;
    /// `scale`: the picture's pixels for each of the element's.
    #[wasm_bindgen(method, catch)]
    fn picture(
        this: &Film,
        at_s: f64,
        scale: f64,
        names: bool,
    ) -> Result<HtmlCanvasElement, JsValue>;
}

fn message(e: JsValue) -> String {
    js_sys::Error::from(e).message().into()
}

pub(in crate::components::pip) struct ForVideo {
    el: HtmlElement,
    film: Film,
    /// How many times slower the garden gets the sound.
    slow: u32,
    labels: bool,
    /// The moment of the picture, in the sound as the garden gets it.
    at_s: f64,
    /// The frame's time, ms.
    now: f64,
    /// The first picture is made.
    began: bool,
    /// `None`: BirdNET can't be used.
    birdnet: Option<VideoModel>,
    players: bool,
    /// What the video lacks, for the user.
    note: Option<String>,
    /// No more pictures: the garden stopped with an error.
    stopped: bool,
    _who: WhoInUse,
}

impl ForVideo {
    /// Opens the garden in `el`, which is in the page and out of sight. `rate`: the
    /// recording's. An error says why there is no garden. Never downloads a model.
    pub async fn open(state: AppState, el: HtmlElement, rate: u32) -> Result<Self, String> {
        el.set_class_name("pip-garden");
        // Before the wait for the model: closing the box on screen would stop it.
        let model = VideoModel::new();
        let who = WhoInUse::new();
        let status = |text: &str| state.export.status().set(Some(text.to_string()));
        status("Loading the Garden\u{2026}");
        let open = async {
            let module: Module = JsFuture::from(garden_module()).await?.unchecked_into();
            JsFuture::from(module.open_film(&el)).await
        };
        let film: Film = match open.await {
            Ok(film) => film.unchecked_into(),
            Err(e) => {
                el.remove();
                return Err(format!("it stopped with an error ({})", message(e)));
            }
        };
        film.reed(settings::get_bool(keys::PIP_GARDEN_SCALE, true));
        let mut video = Self {
            el,
            film,
            slow: slow(state, rate),
            labels: settings::get_bool(keys::PIP_GARDEN_LABELS, true),
            at_s: 0.0,
            now: 0.0,
            began: false,
            birdnet: None,
            players: false,
            note: None,
            stopped: false,
            _who: who,
        };
        match VideoModel::ready(state).await {
            Ok(()) => video.birdnet = Some(model),
            Err(why) => log::info!("Garden in the video without BirdNET: {why}"),
        }
        // Slower sound has no voices or instruments.
        if video.slow == 1 {
            video.players = sound_models::get_ready(state, SoundModel::Players).await;
        }
        Ok(video)
    }

    /// Gives the garden all that the picture at `focus` uses, `now` ms into the video.
    pub async fn step(&mut self, state: AppState, focus: &Focus, now: f64) {
        let focus = focus.clone().slowed(self.slow);
        let Some(sound) = focus.recording().filter(|_| !self.stopped) else {
            return;
        };
        if !self.began {
            let ends = focus.end as f64 / f64::from(focus.key.rate);
            self.film.sound(ends, self.slow);
        }
        (self.at_s, self.now) = (focus.at_s, now);
        let wanted = || !state.export.cancel().get_untracked();
        // Each turn has less missing than the one before, or a network that is not used any
        // more.
        let mut last = Vec::new();
        let needs = loop {
            self.film.hears(self.birdnet.is_some(), self.players);
            let missing = self.film.missing(focus.at_s);
            let same = missing == last;
            if missing.iter().all(|&n| n < 0) || same || !wanted() {
                break self.film.grow(focus.at_s);
            }
            self.get_missing(state, &focus, &sound, &missing, &wanted)
                .await;
            last = missing;
        };
        if !wanted() {
            return;
        }
        match needs {
            Ok(needs) if needs >= 0 => self.get_more(state, &focus, &sound, needs, &wanted).await,
            Ok(_) => self.stop("the recording could not be read".into()),
            Err(e) => self.stop(message(e)),
        }
        self.began = true;
    }

    /// Measures what the garden is `missing` and gives it.
    async fn get_missing(
        &mut self,
        state: AppState,
        focus: &Focus,
        sound: &Sound,
        missing: &[i32],
        wanted: &dyn Fn() -> bool,
    ) {
        let mut lists = missing.split(|&n| n < 0);
        let mut next = || lists.next().unwrap_or(&[]);
        let (beds, readings, players) = (next(), next(), next());
        // Of the garden before the first picture, which takes some seconds.
        let began = self.began;
        let all = missing.len() as f64;
        let progress = |done: f64| {
            if !began {
                let percent = (done / all * 100.0) as u32;
                let text = format!("Analysing the sound\u{2026} {percent}%");
                state.export.status().set(Some(text));
            }
        };
        let piece_of = |s: Span| s.start / (PIECE_S as u64 * u64::from(sound.key.rate));

        let share = |done| progress(done * beds.len() as f64);
        let heard = focus.recording_as_heard();
        let heard = heard.as_ref().unwrap_or(sound);
        for (s, bed) in pieces::<Beds>(state, heard, beds, wanted, &share).await {
            give_bed(&self.film, piece_of(s) as u32, &bed);
        }
        let before = beds.len() as f64;
        let share = |done| progress(before + done * players.len() as f64);
        let heard = pieces::<PlayersHeard>(state, sound, players, wanted, &share).await;
        if heard.is_empty() && !players.is_empty() && wanted() {
            self.players = false;
            self.add_note("voices and instruments", "their AI model stopped");
        }
        for (s, readings) in heard {
            give_players(&self.film, piece_of(s) as usize, &readings);
        }

        let before = before + players.len() as f64;
        let Some(model) = &mut self.birdnet else {
            return;
        };
        for (i, &m) in readings.iter().enumerate() {
            let m = m as u32;
            progress(before + i as f64);
            let window = || moments::wanted_with_who(focus, m, m, m);
            model.read(state, focus, self.now, window).await;
            if let Some(&window) = moments::windows_of(focus, m, m).first() {
                give_reading(&self.film, focus, m, window);
            }
            if !wanted() {
                return;
            }
        }
        if let Some((why, _)) = model.stopped() {
            let why = format!("BirdNET+ V3.0 stopped{why}");
            self.birdnet = None;
            self.add_note("animals", &why);
        }
    }

    /// The notes and the voice, when the picture `needs` them.
    async fn get_more(
        &self,
        state: AppState,
        focus: &Focus,
        sound: &Sound,
        needs: i32,
        wanted: &dyn Fn() -> bool,
    ) {
        if self.slow > 1 {
            return;
        }
        let span = around(focus);
        let done = |_| ();
        if needs & NOTES != 0 && sound_models::get_ready(state, SoundModel::Notes).await {
            measure::pieces::<NotesHeard>(state, sound, &(), span, wanted, &done).await;
            give_notes(state, &self.film, focus);
        }
        if needs & VOICE != 0 {
            let settings = state.voice.settings().get_untracked().for_people();
            let settings = settings.of_pieces();
            measure::pieces::<VoiceOfPart>(state, sound, &settings, span, wanted, &done).await;
            if sound_models::get_ready(state, SoundModel::Speech).await {
                measure::pieces::<SpeechHeard>(state, sound, &(), span, wanted, &done).await;
            }
            give_voice(state, &self.film, focus, &[]);
        }
    }

    /// The picture, `scale` px for each px of the element.
    pub fn picture(&mut self, scale: f64) -> Option<HtmlCanvasElement> {
        if self.stopped || !self.began {
            return None;
        }
        match self.film.picture(self.at_s, scale, self.labels) {
            Ok(canvas) => Some(canvas),
            Err(e) => {
                self.stop(message(e));
                None
            }
        }
    }

    pub fn element(&self) -> &HtmlElement {
        &self.el
    }

    /// What to tell the user about the video once it is made.
    pub fn note(&self) -> Option<String> {
        self.note.clone()
    }

    fn stop(&mut self, why: String) {
        self.stopped = true;
        let part = part_from(self.now);
        self.note = Some(format!("The Garden box is empty {part}: {why}."));
    }

    /// The video has no plants of `kinds` from now on.
    fn add_note(&mut self, kinds: &str, why: &str) {
        let part = part_from(self.now);
        let text = format!("The Garden box has no plants for {kinds} {part}: {why}.");
        self.note = Some(match self.note.take() {
            Some(other) => format!("{other} {text}"),
            None => text,
        });
    }
}

/// The pieces with these `numbers` and those between them, each of [`PIECE_S`]. Empty
/// when they can't be measured.
async fn pieces<M: Measure<Settings = ()>>(
    state: AppState,
    sound: &Sound,
    numbers: &[i32],
    wanted: &dyn Fn() -> bool,
    done: &dyn Fn(f64),
) -> Vec<(Span, Arc<M::Piece>)> {
    let (Some(first), Some(last)) = (numbers.iter().min(), numbers.iter().max()) else {
        return Vec::new();
    };
    let at = |k: i32| k as u64 * PIECE_S as u64 * u64::from(sound.key.rate);
    let span = (at(*first), at(*last + 1).min(sound.total));
    (measure::pieces::<M>(state, sound, &(), span, wanted, done).await).unwrap_or_default()
}

impl Drop for ForVideo {
    fn drop(&mut self) {
        self.film.dispose();
        self.el.remove();
    }
}
