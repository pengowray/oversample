//! The Garden box: the sound as plants in water (`js/garden/`, `scene.js` says what is
//! drawn). Which animals and other sounds there are comes from BirdNET+ V3.0
//! (`classifier::moments`), people and instruments from a small network that comes with the
//! app (`sound_models::PlayersHeard`), and how loud they are and when they start from
//! `oversample_core::dsp::garden`.
//!
//! The script says what it is missing (`Missing`), and gets it from the stores of both, so
//! nothing here has to remember what was sent.
//!
//! Live sound is measured here as it comes in ([`Hearing`]), about 0.1 s behind it, and the
//! script shows the newest of it. What BirdNET hears in it comes when the model has it.
//!
//! The box can also fill the window or the screen (`super::large`). [`ForVideo`] is the
//! garden in an MP4 export.

mod video;

pub(super) use video::ForVideo;

use super::formants::Measured;
use super::large::Size;
use super::{is_seen, now_ms, Frame, PipFrame};
use crate::audio::mic_backend::{live_channels, with_live_samples};
use crate::classifier::moments::{self, Status};
use crate::components::menu_button::MenuButton;
use crate::components::popup::{Align, Side};
use crate::line_feed::{is_partial, TICK_MS};
use crate::live_sounds::{self, Heard};
use crate::measure::StripWanted;
use crate::pip::focus::{visible_range, Bands, Focus, SoundId, Why};
use crate::region::Sound;
use crate::settings::{self, keys};
use crate::sound_models::{self, NotesHeard, PlayersHeard, SpeechHeard};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::{every, next_frame};
use leptos::prelude::*;
use oversample_core::dsp::detected_notes::{notes_in, Detected};
use oversample_core::dsp::garden::{Bed, Beds, Fresh, LiveBeds, PER_SECOND as COLUMNS, PIECE_S};
use oversample_core::dsp::garden_voice::told;
use oversample_core::dsp::speech_sounds::timed;
use oversample_core::dsp::voice::{VoiceFrame, VoiceOfPart};
use oversample_core::measure::Span;
use oversample_ipc::classifier::V3_STEPS;
use oversample_ipc::moments::PER_SECOND;
use oversample_ipc::sound_models::SoundModel;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

/// A sound above this is given to the script and the model as 10 times slower and lower, as
/// in the Abstract view: both use sound up to 15 kHz.
const HEARD_HZ: f64 = 15_000.0;
const SLOWED: u32 = 10;
/// How much sound a picture is made from, before and after its moment, s, and how much more
/// is measured (`BEFORE_S` and `AHEAD_S` in js/garden/app.js).
const BEFORE_S: f64 = 10.0;
const AHEAD_S: f64 = 6.0;
/// The pointer has to be still this long before the garden goes to its moment: each jump
/// makes 10 s of it again.
const STILL_MS: f64 = 180.0;

#[wasm_bindgen]
extern "C" {
    // Defined in js/app-glue.js.
    fn garden_module() -> js_sys::Promise;

    /// The module js/garden/app.js.
    type Module;
    #[wasm_bindgen(method, js_name = openBox)]
    fn open_box(this: &Module, el: &web_sys::Element) -> js_sys::Promise;

    #[derive(Clone)]
    type Garden;
    #[wasm_bindgen(method)]
    fn sound(this: &Garden, ends_s: f64, slower: u32);
    /// Live sound, which `fresh` gives from `from_s` on.
    #[wasm_bindgen(method)]
    fn hear(this: &Garden, from_s: f64, slower: u32);
    #[wasm_bindgen(method)]
    fn fresh(
        this: &Garden,
        first: usize,
        cols: usize,
        level: &[u8],
        keys: &[u8],
        starts: &[f32],
        wave: js_sys::Int16Array,
        side: &[u8],
    );
    /// Numbers of pieces of sound, -1, moments of the model, -1, then pieces of sound whose
    /// voices and instruments are missing.
    #[wasm_bindgen(method)]
    fn missing(this: &Garden, at_s: f64) -> Vec<i32>;
    /// Which of the two networks can be used: BirdNET, and the one for voices and
    /// instruments. The script doesn't wait for the others.
    #[wasm_bindgen(method)]
    fn hears(this: &Garden, birdnet: bool, players: bool);
    /// The readings of voices and instruments from number `first` on, 25 a second
    /// (`SoundModel::Players`).
    #[wasm_bindgen(method)]
    fn players(this: &Garden, first: usize, readings: &[u8]);
    /// The notes that are known between `from_s` and `to_s`: start, end, MIDI number and how
    /// sure it is of each.
    #[wasm_bindgen(method)]
    fn notes(this: &Garden, from_s: f64, to_s: f64, notes: &[f32]);
    /// The voice between two times (`oversample_core::dsp::garden_voice`). `heard`: how
    /// many pieces of it have speech sounds.
    #[wasm_bindgen(method)]
    fn voice(
        this: &Garden,
        from_s: f64,
        to_s: f64,
        heard: usize,
        readings: &[f32],
        syllables: &[f32],
    );
    #[wasm_bindgen(method)]
    fn voiced(this: &Garden, from_s: f64, to_s: f64, heard: usize) -> bool;
    /// Someone talks or sings, or did just now.
    #[wasm_bindgen(method, getter)]
    fn speaks(this: &Garden) -> bool;
    /// It has the notes between these two times.
    #[wasm_bindgen(method)]
    fn noted(this: &Garden, from_s: f64, to_s: f64) -> bool;
    /// Music is heard, or was a moment ago.
    #[wasm_bindgen(method, getter)]
    fn music(this: &Garden) -> bool;
    #[wasm_bindgen(method)]
    fn bed(
        this: &Garden,
        piece: u32,
        cols: usize,
        level: &[u8],
        keys: &[u8],
        starts: &[f32],
        wave: js_sys::Int16Array,
        side: &[u8],
    );
    #[wasm_bindgen(method)]
    fn reading(
        this: &Garden,
        moment: u32,
        details: js_sys::Float32Array,
        textures: js_sys::Float32Array,
        window: u32,
        who: js_sys::Float32Array,
    );
    /// 0: there is no picture of this moment yet.
    #[wasm_bindgen(method, catch)]
    fn frame(this: &Garden, at_s: f64, playing: bool) -> Result<u32, JsValue>;
    /// Puts the debug view (js/garden/debug.js) in an element, or takes it away.
    #[wasm_bindgen(method)]
    fn watch(this: &Garden, el: Option<&web_sys::Element>);
    /// Shows the reed at the left (js/garden/scale.js), or leaves it out.
    #[wasm_bindgen(method)]
    fn reed(this: &Garden, on: bool);
    #[wasm_bindgen(method)]
    fn dispose(this: &Garden);
}

/// The moment on show, in the sound as the script gets it.
#[derive(Clone)]
struct Shown {
    focus: Focus,
    /// Its time in the main view.
    view_s: f64,
}

impl Shown {
    fn playing(&self) -> bool {
        self.focus.why == Why::Playing
    }
}

/// What the box has instead of a picture, or over it.
#[derive(Clone, Copy, PartialEq)]
enum Said {
    /// The scripts and models are not loaded yet.
    Opening,
    Analysing,
    /// A live entry before Monitor or Record is pressed, or after listening.
    NoSound,
    Saving,
    /// The picture is there.
    Nothing,
}

/// How many times slower the script gets the sound: 10 times while HFR is on, on a band above
/// what BirdNET hears.
pub(super) fn slow(state: AppState, rate: u32) -> u32 {
    let band = Bands::now(state).hfr;
    let high = band.is_some_and(|(lo, hi)| (lo + hi) / 2.0 > HEARD_HZ);
    if high && rate >= 2 * SLOWED * 1000 {
        SLOWED
    } else {
        1
    }
}

/// The moment to draw now, after `before`. A box that is `large` hides the main view, so
/// neither the pointer nor what is in view counts then, only the play position.
fn shown_now(
    state: AppState,
    before: Option<&Shown>,
    large: bool,
    still: &Cell<(f64, f64)>,
) -> Option<Shown> {
    let mut focus = Focus::now(state)?;
    if large && !matches!(focus.why, Why::Playing | Why::Live) {
        let at = state.playback.playhead_time().get_untracked();
        focus = Focus::at(state, Why::Rest, at)?;
    }
    let slow = slow(state, focus.key.rate);
    let before = before.filter(|b| {
        b.focus.in_stereo == focus.in_stereo
            && b.focus.sound() == focus.clone().slowed(slow).sound()
    });
    let view_s = focus.at_s + focus.view_offset_s;
    let stays = |b: &&Shown| match focus.why {
        Why::Pointer => {
            let (at, since) = still.get();
            if at != view_s {
                still.set((view_s, now_ms()));
            }
            at != view_s || now_ms() - since < STILL_MS
        }
        Why::Rest => {
            !large && visible_range(state).is_some_and(|(from, to)| (from..=to).contains(&b.view_s))
        }
        Why::Playing | Why::Live => false,
    };
    if let Some(b) = before.filter(stays) {
        let mut b = b.clone();
        b.focus.why = focus.why;
        return Some(b);
    }
    let end_s = focus.end as f64 / f64::from(focus.key.rate);
    focus.at_s = focus.at_s.clamp(0.0, end_s);
    Some(Shown {
        focus: focus.slowed(slow),
        view_s,
    })
}

/// The part of the sound that is measured, in whole pieces, so that it seldom changes.
#[derive(Clone, PartialEq)]
struct Near {
    sound: Sound,
    /// The same for its levels ([`Focus::recording_as_heard`]).
    heard: Sound,
    slow: u32,
    from: u64,
    now: u64,
    to: u64,
}

impl Near {
    fn of(focus: &Focus) -> Option<Self> {
        let sound = focus.recording()?;
        let piece = PIECE_S as f64;
        let down = |s: f64| focus.sample((s / piece).floor() * piece);
        Some(Self {
            sound,
            heard: focus.recording_as_heard()?,
            slow: focus.slow,
            from: down(focus.at_s - BEFORE_S),
            now: down(focus.at_s),
            to: down(focus.at_s + AHEAD_S + piece),
        })
    }
}

/// Gives the script what it is missing of the sound around `at_s` that there is.
fn give(garden: &Garden, focus: &Focus, with_model: bool) {
    let (Some(sound), Some(heard)) = (focus.recording(), focus.recording_as_heard()) else {
        // Live: all of the newest window.
        if let Some(window) = moments::newest_who(focus.key).filter(|_| with_model) {
            for m in window..window + V3_STEPS as u32 {
                give_reading(garden, focus, m, window);
            }
        }
        return;
    };
    let missing = garden.missing(focus.at_s);
    let mut lists = missing.split(|&n| n < 0);
    let mut next = || lists.next().unwrap_or(&[]);
    let (beds, readings, players) = (next(), next(), next());
    for &k in players {
        let from = k as u64 * PIECE_S as u64 * u64::from(sound.key.rate);
        let piece = crate::measure::stored::<PlayersHeard>(&sound, &(), (from, from + 1));
        if let Some((_, r)) = piece.and_then(|all| all.into_iter().next()) {
            give_players(garden, k as usize, &r);
        }
    }
    for &k in beds {
        let from = k as u64 * PIECE_S as u64 * u64::from(sound.key.rate);
        if from >= sound.total {
            continue;
        }
        let Some((_, bed)) = crate::measure::stored::<Beds>(&heard, &(), (from, from + 1))
            .and_then(|all| all.into_iter().next())
        else {
            continue;
        };
        give_bed(garden, k as u32, &bed);
    }
    if !with_model {
        return;
    }
    for &m in readings {
        let m = m as u32;
        let Some(&window) = moments::windows_of(focus, m, m).first() else {
            continue;
        };
        give_reading(garden, focus, m, window);
    }
}

/// Gives piece `k` of the levels and starts.
fn give_bed(garden: &Garden, k: u32, bed: &Bed) {
    let (starts, wave) = of_bed(bed, f64::from(k) * PIECE_S as f64);
    garden.bed(k, bed.cols, &bed.level, &bed.keys, &starts, wave, &bed.side);
}

/// Gives piece `k` of the voices and instruments.
fn give_players(garden: &Garden, k: usize, readings: &[u8]) {
    let per_piece = PIECE_S * SoundModel::Players.per_second() as usize;
    garden.players(k * per_piece, readings);
}

/// The starts, their times from `begins`, and the wave of `bed` as the script takes them.
fn of_bed(bed: &Bed, begins: f64) -> (Vec<f32>, js_sys::Int16Array) {
    let starts = bed.starts.iter().flat_map(|s| {
        let at = (s.at_s - begins) as f32;
        [at, s.strength, s.place, s.tonal, s.band as f32]
    });
    (starts.collect(), js_sys::Int16Array::from(&bed.wave[..]))
}

/// Those of `pieces` that join on to the one with sample `now`.
fn joined<P>(pieces: &[(Span, Arc<P>)], now: u64) -> Option<&[(Span, Arc<P>)]> {
    let at = pieces
        .iter()
        .position(|(s, _)| (s.start..s.end).contains(&now))?;
    let joins = |i: &usize| pieces[*i].0.end == pieces[i + 1].0.start;
    let first = at - (0..at).rev().take_while(joins).count();
    let end = at + (at..pieces.len() - 1).take_while(joins).count();
    Some(&pieces[first..=end])
}

/// The samples whose voice and notes the picture at `focus` uses.
fn around(focus: &Focus) -> (u64, u64) {
    let at = |s: f64| focus.sample(focus.at_s + s);
    (at(-BEFORE_S), at(AHEAD_S))
}

/// Gives what the voice around a moment does. `newest`: what was measured of the end of
/// live sound, which the network and the kept pieces don't have yet.
fn give_voice(state: AppState, garden: &Garden, focus: &Focus, newest: &[VoiceFrame]) {
    let settings = state.voice.settings().get_untracked().for_people();
    let (params, scale) = (settings.params(), settings.formant_scale());
    let (from, to, heard, frames, sounds) = match focus.recording() {
        None => {
            let from = focus.at_s - BEFORE_S;
            let first = newest.first().map_or(f64::MAX, |f| f.time_s);
            let mut frames: Vec<VoiceFrame> = (live_sounds::voice(state).iter())
                .flat_map(|(_, p)| p.frames())
                .filter(|f| (from..first).contains(&f.time_s))
                .cloned()
                .collect();
            frames.extend_from_slice(newest);
            let Some(last) = frames.last() else {
                return;
            };
            let (from, to) = (frames[0].time_s, last.time_s + f64::from(params.hop_s));
            (from, to, 0, frames, live_sounds::speech(state))
        }
        Some(sound) => {
            let rate = f64::from(sound.key.rate);
            let around = around(focus);
            let pieces =
                crate::measure::there::<VoiceOfPart>(&sound, &settings.of_pieces(), around);
            let Some(run) = joined(&pieces, focus.sample(focus.at_s)) else {
                return;
            };
            let secs = |n: u64| n as f64 / rate;
            let (from, to) = (secs(run[0].0.start), secs(run[run.len() - 1].0.end));
            let spoken = crate::measure::there::<SpeechHeard>(&sound, &(), around);
            if garden.voiced(from, to, spoken.len()) {
                return;
            }
            let sounds = timed(&spoken, sound.key.rate, SpeechHeard::per_second(), |_| true);
            let frames = run.iter().flat_map(|(_, p)| p.frames().iter().cloned());
            (from, to, spoken.len(), frames.collect(), sounds)
        }
    };
    let told = told(frames, &params, scale, &sounds, (from, to));
    garden.voice(from, to, heard, &told.readings, &told.syllables.concat());
}

/// Gives the notes around a moment.
fn give_notes(state: AppState, garden: &Garden, focus: &Focus) {
    let (from, to, notes) = match focus.recording() {
        None => {
            let from = (focus.at_s - BEFORE_S).max(0.0);
            let (notes, until) = live_sounds::notes(state, from, focus.at_s);
            (from, until, notes)
        }
        Some(sound) => {
            let rate = f64::from(sound.key.rate);
            let pieces = crate::measure::there::<NotesHeard>(&sound, &(), around(focus));
            let Some(run) = joined(&pieces, focus.sample(focus.at_s)) else {
                return;
            };
            let secs = |n: u64| n as f64 / rate;
            let (from, to) = (secs(run[0].0.start), secs(run[run.len() - 1].0.end));
            if garden.noted(from, to) {
                return;
            }
            let per_second = SoundModel::Notes.per_second();
            (from, to, notes_in(run, sound.key.rate, per_second))
        }
    };
    let flat = |n: &Detected| [n.start_s as f32, n.end_s as f32, f32::from(n.midi), n.sure];
    garden.notes(from, to, &notes.iter().flat_map(flat).collect::<Vec<_>>());
}

/// Gives the script what the model has of moment `m`, one of those of `window`, if it is
/// read.
fn give_reading(garden: &Garden, focus: &Focus, m: u32, window: u32) {
    let (Some(who), Some(details)) = (
        moments::who(focus.key, window),
        moments::details(focus.key, m),
    ) else {
        return;
    };
    // There are none where there is no sound.
    let textures = match moments::layers(focus.key, m, None) {
        Some((_, layers)) => js_sys::Float32Array::from(&layers.textures[..]),
        None => js_sys::Float32Array::new_with_length(0),
    };
    garden.reading(
        m,
        js_sys::Float32Array::from(&details[..]),
        textures,
        window,
        js_sys::Float32Array::from(&who[..]),
    );
}

/// The microphone's sound, measured as it comes in.
struct Hearing {
    beds: LiveBeds,
    /// The next sample to measure.
    next: u64,
    /// The next reading of voices and instruments to give.
    players: usize,
}

impl Hearing {
    /// Sound from before the garden was opened that it begins with, s.
    const BACK_S: f64 = 10.0;
    /// Work in one frame, ms. More than this only comes at the start, or on a slow device.
    const SLICE_MS: f64 = 8.0;
    /// Sound measured between two looks at the time, s.
    const STEP_S: f64 = 0.1;

    /// Begins with the last seconds of the sound that `focus` is the newest moment of.
    fn begin(garden: &Garden, focus: &Focus) -> Self {
        let rate = f64::from(focus.key.rate);
        // The script's frames are of 1/25 s.
        let oldest = (focus.first() as f64 / rate * 25.0).ceil();
        let from_s = oldest.max(((focus.at_s - Self::BACK_S) * 25.0).floor()) / 25.0;
        garden.hear(from_s, focus.slow);
        Self {
            beds: LiveBeds::new(focus.key.rate, if focus.slow > 1 { 4 } else { 1 }),
            next: (from_s * rate).round() as u64,
            players: 0,
        }
    }

    /// Measures what has come in. False when some of it is no longer there, or is so much
    /// that it is better to begin again: the page was in the background.
    fn go_on(&mut self, state: AppState, garden: &Garden, focus: &Focus) -> bool {
        if focus.slow == 1 {
            let (first, readings) = live_sounds::players(state, self.players);
            if !readings.is_empty() {
                garden.players(first, &readings);
                self.players = first + readings.len() / SoundModel::Players.values();
            }
        }
        let rate = f64::from(focus.key.rate);
        let most = (2.0 * Self::BACK_S * rate) as u64;
        if self.next < focus.first() || self.next + most < focus.end {
            return false;
        }
        let began = now_ms();
        while self.next < focus.end && now_ms() - began < Self::SLICE_MS {
            let to = (self.next + (Self::STEP_S * rate) as u64 + 1).min(focus.end);
            let first = focus.first();
            let new = (self.next - first) as usize..(to - first) as usize;
            let sides = live_channels(state.is_tauri, new.clone());
            let sides = sides.as_ref().map(|(l, r)| [&l[..], &r[..]]);
            let fresh =
                with_live_samples(state.is_tauri, |s| Some(self.beds.push(s.get(new)?, sides)));
            let Some(fresh) = fresh else {
                return false;
            };
            self.next = to;
            if let Some(Fresh { first, bed }) = fresh {
                let (starts, wave) = of_bed(&bed, first as f64 / COLUMNS as f64);
                garden.fresh(
                    first, bed.cols, &bed.level, &bed.keys, &starts, wave, &bed.side,
                );
            }
        }
        true
    }
}

/// The voice at the end of live sound, measured before the kept pieces have it.
#[derive(Default)]
struct Newest {
    measured: Measured,
    at_ms: f64,
    took_ms: f64,
}

impl Newest {
    /// Measures what is new, at most this often, ms, and in a tenth of the time.
    const EVERY_MS: f64 = 80.0;

    /// False when it was not time for it.
    async fn measure(&mut self, state: AppState) -> bool {
        let began = now_ms();
        if began - self.at_ms < Self::EVERY_MS.max(10.0 * self.took_ms) {
            return false;
        }
        let Some(focus) = Focus::now(state).filter(|f| f.why == Why::Live) else {
            return false;
        };
        let settings = state.voice.settings().get_untracked().for_people();
        self.at_ms = began;
        let new = self.measured.step(state, &focus, settings, None).await;
        self.took_ms = now_ms() - began;
        new.is_some()
    }
}

#[component]
pub(super) fn GardenBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let host = NodeRef::<leptos::html::Div>::new();
    let size = RwSignal::new(Size::Box);
    // The debug view, which has room beside a large picture only.
    let debug = RwSignal::new(false);
    let debug_el = NodeRef::<leptos::html::Div>::new();
    let phone = Memo::new(move |_| state.status.is_mobile().get());
    let has_room = Memo::new(move |_| size.get() != Size::Box && !phone.get());
    let has_debug = Memo::new(move |_| debug.get() && has_room.get());
    let labels = stored_switch(keys::PIP_GARDEN_LABELS);
    let scale = stored_switch(keys::PIP_GARDEN_SCALE);
    let said = RwSignal::new(Said::Opening);
    let failed = RwSignal::new(None::<String>);
    let near = RwSignal::new(None::<Near>);
    let say = move |new: Said| {
        if said.try_get_untracked().is_some_and(|old| old != new) {
            said.set(new);
        }
    };

    let shown: Rc<RefCell<Option<Shown>>> = Rc::default();
    let garden: Rc<RefCell<Option<Garden>>> = Rc::default();
    let gone = Rc::new(Cell::new(false));
    let parts = StoredValue::new_local((garden.clone(), gone.clone()));
    let who = StoredValue::new_local(Some(moments::WhoInUse::new()));
    on_cleanup(move || {
        who.try_update_value(Option::take);
        parts.try_with_value(|(garden, gone)| {
            gone.set(true);
            if let Some(g) = garden.take() {
                g.dispose();
            }
        });
    });

    // The model.
    let status = crate::components::line_model::run(state, {
        let shown = shown.clone();
        move || {
            let focus = shown.borrow().as_ref()?.focus.clone();
            let around = |s: f64| (s.max(0.0) * f64::from(PER_SECOND)) as u32;
            let last = moments::last_moment(&focus);
            let window = moments::wanted_with_who(
                &focus,
                around(focus.at_s).min(last),
                around(focus.at_s - BEFORE_S).min(last),
                around(focus.at_s + AHEAD_S).min(last),
            )?;
            Some((focus, window))
        }
    });

    // The levels and starts, measured before they are needed. Only the store is read.
    crate::measure::ahead::<Beds>(state, move || {
        near.get().map(|n| StripWanted {
            sound: n.heard,
            settings: (),
            view: (n.now, n.to),
            before: n.now - n.from,
            ahead: 0,
        })
    });

    // The voices and instruments. Sound that is given slower has none.
    crate::measure::ahead::<PlayersHeard>(state, move || {
        let n = near.get().filter(|n| n.slow == 1)?;
        sound_models::ready(state, SoundModel::Players).then_some(StripWanted {
            sound: n.sound,
            settings: (),
            view: (n.now, n.to),
            before: n.now - n.from,
            ahead: 0,
        })
    });

    // The notes, while there is music.
    let music = RwSignal::new(false);
    crate::measure::ahead::<NotesHeard>(state, move || {
        let n = near.get().filter(|n| n.slow == 1 && music.get())?;
        sound_models::ready(state, SoundModel::Notes).then_some(StripWanted {
            sound: n.sound,
            settings: (),
            view: (n.now, n.to),
            before: 0,
            ahead: 0,
        })
    });

    // The voice, while there is one.
    let speaks = RwSignal::new(false);
    crate::measure::ahead::<VoiceOfPart>(state, move || {
        let n = near.get().filter(|n| n.slow == 1 && speaks.get())?;
        Some(StripWanted {
            sound: n.sound,
            settings: state.voice.settings().get().for_people().of_pieces(),
            view: (n.now, n.to),
            before: n.now - n.from,
            ahead: 0,
        })
    });
    crate::measure::ahead::<SpeechHeard>(state, move || {
        let n = near.get().filter(|n| n.slow == 1 && speaks.get())?;
        sound_models::ready(state, SoundModel::Speech).then_some(StripWanted {
            sound: n.sound,
            settings: (),
            view: (n.now, n.to),
            before: n.now - n.from,
            ahead: 0,
        })
    });
    let newest = Rc::new(RefCell::new(Newest::default()));

    // The frames.
    Effect::new({
        let (shown, garden, gone) = (shown.clone(), garden.clone(), gone.clone());
        move |opened: Option<bool>| {
            let Some(el) = host.get().filter(|_| opened != Some(true)) else {
                return opened.unwrap_or(false);
            };
            let (shown, garden, gone) = (shown.clone(), garden.clone(), gone.clone());
            leptos::task::spawn_local(async move {
                let open = async {
                    let module: Module = JsFuture::from(garden_module()).await?.unchecked_into();
                    JsFuture::from(module.open_box(&el)).await
                };
                let g: Garden = match open.await {
                    Ok(g) => g.unchecked_into(),
                    Err(e) => {
                        let why = js_sys::Error::from(e).message();
                        let _ = failed.try_set(Some(String::from(why)));
                        return;
                    }
                };
                if gone.get() {
                    g.dispose();
                    return;
                }
                *garden.borrow_mut() = Some(g.clone());
                let still = Cell::new((-1.0, 0.0));
                // With whether it is heard in stereo.
                let mut sound = None::<(SoundId, bool)>;
                let mut hearing = None::<Hearing>;
                // What it showed when it went out of sight, where nothing is measured for it.
                let mut left = None::<Shown>;
                loop {
                    next_frame().await;
                    if gone.get() {
                        return;
                    }
                    let large = size.get_untracked() != Size::Box;
                    if !is_seen(state, &el, large) {
                        left = shown.take().or(left);
                        continue;
                    }
                    let before = shown.take().or(left.take());
                    let next = shown_now(state, before.as_ref(), large, &still);
                    shown.replace(before);
                    let Some(m) = &next else {
                        shown.replace(None);
                        say(Said::Analysing);
                        continue;
                    };
                    let live = m.focus.why == Why::Live;
                    if !live && untrack(|| crate::off::nothing_recorded(state)) {
                        shown.replace(None);
                        say(Said::NoSound);
                        continue;
                    }
                    if is_partial(state, &m.focus) {
                        shown.replace(None);
                        // The last live picture stays while the recording is saved.
                        if hearing.is_none() {
                            say(Said::Saving);
                        }
                        continue;
                    }
                    let id = (m.focus.sound(), m.focus.in_stereo);
                    if live {
                        let same = sound.as_ref() == Some(&id);
                        let on = hearing.as_mut().filter(|_| same);
                        if !on.is_some_and(|h| h.go_on(state, &g, &m.focus)) {
                            if !same {
                                say(Said::Analysing);
                            }
                            hearing = Some(Hearing::begin(&g, &m.focus));
                            sound = Some(id);
                        }
                    } else if sound.as_ref() != Some(&id) {
                        let ends = m.focus.end as f64 / f64::from(m.focus.key.rate);
                        g.sound(ends, m.focus.slow);
                        sound = Some(id);
                        // After live sound its last picture stays until there is a new one.
                        if hearing.take().is_none() {
                            say(Said::Analysing);
                        }
                    }
                    g.reed(scale.get_untracked());
                    match g.frame(m.focus.at_s, m.playing()) {
                        Ok(0) => {}
                        Ok(_) => say(Said::Nothing),
                        Err(e) => {
                            let why = String::from(js_sys::Error::from(e).message());
                            let _ = failed.try_set(Some(why));
                            return;
                        }
                    }
                    shown.replace(next);
                }
            });
            true
        }
    });

    // What the script is missing.
    every(TICK_MS, {
        let (shown, garden) = (shown.clone(), garden.clone());
        move || {
            let (moment, garden) = (shown.borrow().clone(), garden.borrow().clone());
            let newest = newest.clone();
            async move {
                let new = moment.as_ref().and_then(|m| Near::of(&m.focus));
                if near.try_with_untracked(|old| *old != new) == Some(true) {
                    near.set(new);
                }
                if let (Some(m), Some(g)) = (moment, garden) {
                    if m.focus.why == Why::Live && m.focus.slow == 1 {
                        live_sounds::want(state, Heard::Players);
                    }
                    let Some(status) = status.try_get_untracked() else {
                        return;
                    };
                    let el = debug_el.try_get_untracked().flatten();
                    g.watch(el.as_ref().map(AsRef::as_ref));
                    let failed = untrack(|| sound_models::trouble(state, SoundModel::Players));
                    g.hears(
                        matches!(status, Status::Loading | Status::Ready),
                        m.focus.slow == 1 && failed.is_none(),
                    );
                    give(&g, &m.focus, status == Status::Ready);
                    let plays = m.focus.slow == 1 && g.music();
                    if music.try_get_untracked().is_some_and(|old| old != plays) {
                        music.set(plays);
                    }
                    if plays {
                        if m.focus.why == Why::Live {
                            live_sounds::want(state, Heard::Notes);
                        }
                        give_notes(state, &g, &m.focus);
                    }
                    let voice = m.focus.slow == 1 && g.speaks();
                    if speaks.try_get_untracked().is_some_and(|old| old != voice) {
                        speaks.set(voice);
                    }
                    if voice && m.focus.why == Why::Live {
                        live_sounds::want(state, Heard::Pitch);
                        live_sounds::want(state, Heard::Speech);
                        // Out of the cell while awaiting: a step never runs beside another.
                        let mut n = newest.take();
                        if n.measure(state).await {
                            give_voice(state, &g, &m.focus, n.measured.frames());
                        }
                        newest.replace(n);
                    } else if voice {
                        give_voice(state, &g, &m.focus, &[]);
                    }
                }
            }
        }
    });

    let over = move || {
        if let Some(why) = failed.get() {
            return Some(format!("The Garden stopped with an error: {why}"));
        }
        let text = match said.get() {
            Said::Opening => "Loading the Garden\u{2026}",
            Said::Analysing => "Analysing the sound\u{2026}",
            Said::NoSound => "No sound",
            Said::Saving => crate::off::BEING_SAVED,
            Said::Nothing => return None,
        };
        Some(text.to_string())
    };
    // Not offered for sound that the box can't show.
    let of_use = Memo::new(move |_| !matches!(said.get(), Said::NoSound | Said::Saving));
    let missing = move || {
        of_use.get().then(|| {
            crate::components::line_model::missing(
                state,
                status,
                "With this AI model, birds, frogs and other animals get their own plants.",
            )
        })?
    };
    let detail = Signal::derive(move || match status.get() {
        Status::Loading => "Loading BirdNET+ V3.0\u{2026}".to_string(),
        _ => String::new(),
    });
    view! {
        <PipFrame
            frame=frame
            detail=detail
            tools=view! {
                <ShowMenu labels=labels scale=scale debug=debug has_room=has_room/>
            }.into_any()
            size=size
        >
            <div class="pip-picture pip-garden" class:no-labels=move || !labels.get()>
                // The canvas is white until its first picture, and has that of another file later.
                <div class="pip-garden-host" class:blank=move || over().is_some() node_ref=host></div>
                {move || over().map(|v| view! { <div class="pip-empty">{v}</div> })}
                <Show when=move || has_debug.get()>
                    <div class="garden-debug" node_ref=debug_el></div>
                </Show>
            </div>
            {move || missing().map(|v| view! { <div class="pip-offer">{v}</div> })}
        </PipFrame>
    }
}

/// A switch that is on at first and is stored.
fn stored_switch(key: &'static str) -> RwSignal<bool> {
    let switch = RwSignal::new(settings::get_bool(key, true));
    Effect::new(move |before: Option<bool>| {
        let on = switch.get();
        if before.is_some_and(|b| b != on) {
            settings::set_bool(key, on);
        }
        on
    });
    switch
}

/// With the text of [`crate::components::accuracy_note`].
const LABELS_NOTE: &str = "Names of the sounds. Species identification may be inaccurate";

/// The Show menu, as in the Line drawing box.
#[component]
fn ShowMenu(
    labels: RwSignal<bool>,
    scale: RwSignal<bool>,
    debug: RwSignal<bool>,
    /// Whether the debug view has room beside the picture.
    has_room: Memo<bool>,
) -> impl IntoView {
    let row = move |on: RwSignal<bool>, name: &'static str, note: &'static str| {
        view! {
            <div class="overlay-row" class:on=move || on.get()>
                <button
                    class="overlay-row-switch"
                    role="menuitemcheckbox"
                    aria-checked=move || on.get().to_string()
                    on:click=move |_| on.update(|on| *on = !*on)
                >
                    <span class="overlay-row-text">
                        <span class="overlay-row-name">{name}</span>
                        <span class="overlay-row-note">{note}</span>
                    </span>
                    <span class="switch-mark"></span>
                </button>
            </div>
        }
    };
    view! {
        <div class="garden-show" on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()>
            <MenuButton
                class="pip-toggle garden-show-button"
                menu_class="garden-show-menu"
                role="menu"
                side=Side::Above
                align=Align::End
                title="What the Garden shows"
                label=ToChildren::to_children(|| "Show")
            >
                {row(labels, "Labels", LABELS_NOTE)}
                {row(scale, "Frequency scale", "The reed at the left, and notes that drift from it")}
                <Show when=move || has_room.get()>
                    {row(debug, "Debug view", "Measurements that the picture reacts to")}
                </Show>
            </MenuButton>
        </div>
    }
}
