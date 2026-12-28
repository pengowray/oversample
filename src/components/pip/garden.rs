//! The Garden box: the sound as plants in water (`js/garden/`, `scene.js` says what is
//! drawn). Which sounds there are comes from BirdNET+ V3.0 (`classifier::moments`), and how
//! loud they are and when they start from `oversample_core::dsp::garden`. Without the model
//! the whole sound is one plant.
//!
//! The script says what it is missing (`Missing`), and gets it from the stores of both, so
//! nothing here has to remember what was sent.
//!
//! Live sound is measured here as it comes in ([`Hearing`]), about 0.1 s behind it, and the
//! script shows the newest of it. What BirdNET hears in it comes when the model has it.
//!
//! The box can also fill the window or the screen (`super::large`).

use super::large::{Bars, Size, SizeButtons};
use super::{now_ms, Frame, PipFrame};
use crate::audio::mic_backend::with_live_samples;
use crate::classifier::moments::{self, Status};
use crate::line_feed::{is_partial, TICK_MS};
use crate::measure::StripWanted;
use crate::pip::focus::{visible_range, Bands, Focus, SoundId, Why};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::{every, next_frame};
use leptos::prelude::*;
use oversample_core::dsp::garden::{Bed, Beds, Fresh, LiveBeds, PER_SECOND as COLUMNS, PIECE_S};
use oversample_ipc::classifier::V3_STEPS;
use oversample_ipc::moments::PER_SECOND;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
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
    );
    /// Numbers of pieces of sound, -1, then moments of the model.
    #[wasm_bindgen(method)]
    fn missing(this: &Garden, at_s: f64) -> Vec<i32>;
    #[wasm_bindgen(method)]
    fn bed(
        this: &Garden,
        piece: u32,
        cols: usize,
        level: &[u8],
        keys: &[u8],
        starts: &[f32],
        wave: js_sys::Int16Array,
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

/// How many times slower the script gets the sound.
fn slow(state: AppState, rate: u32) -> u32 {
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
    let before = before.filter(|b| b.focus.sound() == focus.clone().slowed(slow).sound());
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
            from: down(focus.at_s - BEFORE_S),
            now: down(focus.at_s),
            to: down(focus.at_s + AHEAD_S + piece),
        })
    }
}

/// Gives the script what it is missing of the sound around `at_s` that there is.
fn give(garden: &Garden, focus: &Focus, with_model: bool) {
    let Some(sound) = focus.recording() else {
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
    let (beds, readings) = (lists.next().unwrap_or(&[]), lists.next().unwrap_or(&[]));
    for &k in beds {
        let from = k as u64 * PIECE_S as u64 * u64::from(sound.key.rate);
        if from >= sound.total {
            continue;
        }
        let Some((_, bed)) = crate::measure::stored::<Beds>(&sound, &(), (from, from + 1))
            .and_then(|all| all.into_iter().next())
        else {
            continue;
        };
        let begins = f64::from(k) * PIECE_S as f64;
        let (starts, wave) = of_bed(&bed, begins);
        garden.bed(k as u32, bed.cols, &bed.level, &bed.keys, &starts, wave);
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

/// The starts, their times from `begins`, and the wave of `bed` as the script takes them.
fn of_bed(bed: &Bed, begins: f64) -> (Vec<f32>, js_sys::Int16Array) {
    let starts = bed.starts.iter().flat_map(|s| {
        let at = (s.at_s - begins) as f32;
        [at, s.strength, s.place, s.tonal, s.band as f32]
    });
    (starts.collect(), js_sys::Int16Array::from(&bed.wave[..]))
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
        }
    }

    /// Measures what has come in. False when some of it is no longer there, or is so much
    /// that it is better to begin again: the page was in the background.
    fn go_on(&mut self, state: AppState, garden: &Garden, focus: &Focus) -> bool {
        let rate = f64::from(focus.key.rate);
        let most = (2.0 * Self::BACK_S * rate) as u64;
        if self.next < focus.first() || self.next + most < focus.end {
            return false;
        }
        let began = now_ms();
        while self.next < focus.end && now_ms() - began < Self::SLICE_MS {
            let to = (self.next + (Self::STEP_S * rate) as u64 + 1).min(focus.end);
            let first = focus.first();
            let fresh = with_live_samples(state.is_tauri, |s| {
                let new = s.get((self.next - first) as usize..(to - first) as usize)?;
                Some(self.beds.push(new))
            });
            let Some(fresh) = fresh else {
                return false;
            };
            self.next = to;
            if let Some(Fresh { first, bed }) = fresh {
                let (starts, wave) = of_bed(&bed, first as f64 / COLUMNS as f64);
                garden.fresh(first, bed.cols, &bed.level, &bed.keys, &starts, wave);
            }
        }
        true
    }
}

#[component]
pub(super) fn GardenBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let host = NodeRef::<leptos::html::Div>::new();
    let size = RwSignal::new(Size::Box);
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
            sound: n.sound,
            settings: (),
            view: (n.now, n.to),
            before: n.now - n.from,
            ahead: 0,
        })
    });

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
                let mut sound = None::<SoundId>;
                let mut hearing = None::<Hearing>;
                loop {
                    next_frame().await;
                    if gone.get() {
                        return;
                    }
                    let large = size.get_untracked() != Size::Box;
                    let next = shown_now(state, shown.borrow().as_ref(), large, &still);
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
                    let id = m.focus.sound();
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
            async move {
                let new = moment.as_ref().and_then(|m| Near::of(&m.focus));
                if near.try_with_untracked(|old| *old != new) == Some(true) {
                    near.set(new);
                }
                if let (Some(m), Some(g)) = (moment, garden) {
                    give(
                        &g,
                        &m.focus,
                        status.try_get_untracked() == Some(Status::Ready),
                    );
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
                "With this AI model, each kind of sound gets its own plant.",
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
            tools=view! { <SizeButtons size=size/> }.into_any()
            size=size
        >
            <div class="pip-picture pip-garden">
                // The canvas is white until its first picture, and has that of another file later.
                <div class="pip-garden-host" class:blank=move || over().is_some() node_ref=host></div>
                {move || over().map(|v| view! { <div class="pip-empty">{v}</div> })}
            </div>
            {move || missing().map(|v| view! { <div class="pip-garden-model">{v}</div> })}
            <Bars size=size/>
        </PipFrame>
    }
}
