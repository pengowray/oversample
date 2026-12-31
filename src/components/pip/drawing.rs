//! The Line drawing box: lines that change with the kind of sound, from what
//! BirdNET+ V3.0 hears in each 1/3 s (`classifier::moments`). The details of
//! the lines come from the sound itself: its clicks, pitch, partials and
//! loudness. The scripts `js/line-*.js` measure and draw them.
//!
//! Four loops: one looks for the notes and beats around the moment shown
//! (`super::drawing_music`), one tells people from music there
//! (`super::drawing_voices`), one sends these, the sound and the readings to the
//! script, and one draws that moment in each of the browser's frames.
//! A video export draws its own moments with [`ForVideo`]. For bats and other sound over
//! 15 kHz: `super::drawing_bats`.

use super::drawing_bats::{self, Bats, Hears};
use super::drawing_music::{self, Music, Sent as MusicSent, Wants};
use super::drawing_parts::PartsMenu;
use super::drawing_voices::{hear, Voices};
use super::large::Size;
use super::sound_icons::{SoundIcon, MARK_ICONS, REGION_ICONS};
use super::video::part_from;
use super::{is_seen, now_ms, Frame, PipFrame};
use crate::classifier::moments::{self, Status};
use crate::components::line_model::VideoModel;
use crate::line_feed::{every_nth, is_partial, late, Feed, PIECE_S, TICK_MS};
use crate::live_embedding::ULTRASONIC_RATE;
use crate::pip::focus::{visible_range, Focus, SoundId, SoundKey, Why};
use crate::pip::{LinePartsOff, LineStyle};
use crate::settings::{self, keys};
use crate::sound_models;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::{call_js, every, next_frame};
use leptos::prelude::*;
use oversample_ipc::moments::{
    CALLS, DETAILS, FIRST_MARK, MARKS, MUSIC, PEOPLE, PER_SECOND, QUIET, REGIONS,
};
use oversample_ipc::sound_models::SoundModel;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{HtmlCanvasElement, HtmlElement};

/// While the microphone is on, the drawing runs at least this far behind the
/// newest sound ([`live_behind`]).
const LIVE_BEHIND_S: f64 = 0.2;
/// The pointer or view has to be still this long before the model runs on a
/// paused recording.
const STILL_MS: f64 = 250.0;

/// The regions as the text under the drawing names them, in the order of
/// `oversample_ipc::moments`.
const NAMES: [&str; REGIONS] = [
    "insects",
    "music",
    "rain",
    "a low rumble",
    "clicks",
    "a motor",
    "many birds",
    "animal calls",
    "people talking",
    "faint outdoor noise",
];
const INSECTS: usize = 0;
const RUMBLE: usize = 3;
const CLICKS: usize = 4;
const MOTORS: usize = 5;
const DAWN: usize = 6;
/// The second region is named from this share of the moment.
const NAMED_FROM: f32 = 0.25;
/// The same for the marks, in the order of [`MARKS`]. They describe the sound
/// and not a species: the model's species are often wrong.
///
/// With each name, the regions that are not named beside it: those that at
/// least 10% of its moments are in (`python bundle.py regions` in
/// `research/latent-decode`), so that "running water" is not also
/// "clicks", and those that mean the same. `QUIET` is in none of them:
/// `sounds_like` never names it beside a mark.
const MARK_NAMES: [(&str, &[usize]); MARKS.len()] = [
    ("a fluting bird song", &[DAWN, CALLS]),
    ("a two-note whistle", &[DAWN, CALLS]),
    ("sliding whistles", &[DAWN, CALLS]),
    ("cawing crows", &[DAWN, CALLS]),
    ("one person talking", &[RUMBLE, CALLS, PEOPLE]),
    ("a rising bird call", &[DAWN, CALLS]),
    ("music", &[MUSIC]),
    ("short low whistles", &[DAWN, CALLS]),
    ("machinery", &[MOTORS]),
    ("a whistle, then a buzz", &[CALLS]),
    ("steady insect noise", &[INSECTS, RUMBLE, CALLS]),
    ("a steady hiss", &[RUMBLE, MOTORS, CALLS]),
    ("running water", &[RUMBLE, CLICKS]),
    ("fast falling notes", &[DAWN, CALLS]),
    ("a noisy indoor crowd", &[PEOPLE]),
    ("rasping grasshoppers", &[INSECTS, CALLS]),
    ("chirping crickets", &[INSECTS, CALLS]),
    ("very high squeaks", &[RUMBLE, CALLS]),
    ("a high insect buzz", &[INSECTS, CALLS]),
    ("trilling frogs", &[CALLS]),
    ("a steady cricket trill", &[INSECTS, RUMBLE, CALLS]),
    ("rustling", &[CLICKS]),
    ("bursts of clicks", &[INSECTS, CLICKS, CALLS]),
    ("wind", &[RUMBLE]),
    ("high whistles", &[DAWN, CALLS]),
    ("bursts of hissing", &[INSECTS, CALLS]),
];
/// A mark is named from this value: its shape is easy to see from there on.
const MARK_NAMED_FROM: f32 = 0.3;

/// The moment on show, in the sound and in the main view.
#[derive(Clone)]
struct Moment {
    hears: Hears,
    /// The sound as it was recorded.
    sound: SoundId,
    /// The sound as it is drawn: slower in [`Hears::Slowed`].
    focus: Focus,
    at_s: f64,
    /// The most that the end of the live sound has moved by at once lately, s.
    block_s: f64,
}

impl Moment {
    /// The moment in the sound as BirdNET gets it.
    fn read(&self) -> Focus {
        let mut focus = self.focus.clone();
        focus.at_s = self.at_s;
        self.hears.read(&focus)
    }

    /// The moment in seconds of the recording.
    fn recorded_s(&self) -> f64 {
        self.at_s / f64::from(self.focus.slow)
    }
}

/// What the text under the drawing says while the model runs.
#[derive(Clone, Copy, PartialEq)]
enum Said {
    /// The entry of a mic that is not on.
    NoSound,
    /// A recording that is being saved: the model waits for the whole of it.
    Saving,
    /// No reading yet.
    Waiting,
    /// A reading, and the sound it is of.
    Heard([f32; DETAILS], Heard),
    /// The picture is there without BirdNET, and nothing says what the sound is.
    Unknown,
}

/// Which of the sound BirdNET hears.
#[derive(Clone, Copy, PartialEq)]
enum Heard {
    All,
    /// Up to 15 kHz of a recording with ultrasound.
    Low,
    /// Up to 150 kHz, 10 times slower. In real time only where it is loud.
    Slower(Hears),
}

impl Heard {
    fn of(hears: Hears, rate: u32) -> Self {
        match hears {
            Hears::Low if rate >= ULTRASONIC_RATE => Self::Low,
            Hears::Low => Self::All,
            slower => Self::Slower(slower),
        }
    }
}

impl Said {
    fn now(state: AppState, m: &Moment, voices: &Voices, bats: &Bats, alone: bool) -> Self {
        let live = m.focus.why == Why::Live;
        if m.focus.end == 0 && !live {
            return Self::NoSound;
        }
        let heard = Heard::of(m.hears, m.focus.key.rate);
        let reading = match m.hears {
            Hears::Low => {
                let read = |i| voices.details(m.focus.key, i);
                match reading_of_second(read, m.at_s, live) {
                    Some(reading) => match voices.to_name(reading) {
                        Some(named) => Some(named),
                        None => return Self::Unknown,
                    },
                    None => None,
                }
            }
            hears => named_slower(hears, &m.read(), bats, m.at_s, live),
        };
        match reading {
            Some(reading) => Self::Heard(reading, heard),
            None if is_partial(state, &m.focus) => Self::Saving,
            None if m.hears != Hears::Low && alone => Self::Unknown,
            None => Self::Waiting,
        }
    }
}

/// The reading that the text names of high sound at `at_s` seconds of the picture: what
/// BirdNET hears in the sound 10 times slower.
fn named_slower(
    hears: Hears,
    slowed: &Focus,
    bats: &Bats,
    at_s: f64,
    live: bool,
) -> Option<[f32; DETAILS]> {
    match hears {
        Hears::High => bats.named(slowed, at_s),
        _ => reading_of_second(|m| moments::details(slowed.key, m), at_s, live),
    }
}

#[component]
pub(super) fn DrawingBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let host = NodeRef::<leptos::html::Div>::new();
    let said = RwSignal::new(Said::Waiting);
    let hears = RwSignal::new(Hears::Low);
    let size = RwSignal::new(Size::Box);

    let shown: Rc<RefCell<Option<Moment>>> = Rc::default();
    let still = Cell::new((None::<(SoundKey, u32)>, 0.0));
    let bats: Rc<RefCell<Bats>> = Rc::default();
    let status = crate::components::line_model::run(state, {
        let (shown, bats) = (shown.clone(), bats.clone());
        move || {
            let m = shown.borrow().clone()?;
            let focus = m.read();
            let window = match m.hears {
                Hears::High => bats.borrow().wanted(&focus)?,
                Hears::Low | Hears::Slowed => moments::wanted(&focus)?,
            };
            (!is_moving(&focus, &still)).then_some((focus, window))
        }
    });
    // BirdNET is not on the device, or has stopped with an error.
    let no_birdnet = move || {
        matches!(
            status.try_get_untracked(),
            Some(Status::NeedsDownload | Status::Failed(_))
        )
    };
    // The frames.
    let gone = Rc::new(Cell::new(false));
    let flag = StoredValue::new_local(gone.clone());
    on_cleanup(move || {
        flag.try_with_value(|f| f.set(true));
        if let Some(el) = host.try_get_untracked().flatten() {
            call_js("oversampleLineDrawing", "dispose", &[&JsValue::from(el)]);
        }
    });
    leptos::task::spawn_local({
        let (shown, gone) = (shown.clone(), gone.clone());
        async move {
            let mut before = now_ms();
            // What it showed when it went out of sight, where nothing is measured for it.
            let mut left = None::<Moment>;
            loop {
                next_frame().await;
                if gone.get() {
                    return;
                }
                let now = now_ms();
                let step = (now - before) / 1000.0;
                before = now;
                let el = host.try_get_untracked().flatten();
                let large = size.get_untracked() != Size::Box;
                if !el.as_ref().is_some_and(|el| is_seen(state, el, large)) {
                    left = shown.take().or(left);
                    continue;
                }
                // Live sound goes on without it.
                left = left.filter(|m| m.focus.why != Why::Live);
                let next = moment_shown(state, shown.borrow().as_ref().or(left.as_ref()), step);
                left = None;
                if let (Some(m), Some(el)) = (&next, el) {
                    let style = state.viewmode.pip_drawing_style().get_untracked();
                    let off = state.viewmode.pip_drawing_off().get_untracked();
                    call_js(
                        "oversampleLineDrawing",
                        "frame",
                        &[
                            &JsValue::from(el),
                            &JsValue::from_f64(m.at_s),
                            &JsValue::from_str(style.key()),
                            &JsValue::from_str(&off.text()),
                        ],
                    );
                }
                shown.replace(next);
            }
        }
    });

    // How loud high sound is.
    every(TICK_MS, {
        let (shown, bats) = (shown.clone(), bats.clone());
        move || {
            let (m, bats) = (shown.borrow().clone(), bats.clone());
            async move {
                // Slowed, only the picture without BirdNET uses it.
                let used = |m: &Moment| match m.hears {
                    Hears::Low => false,
                    Hears::High => true,
                    Hears::Slowed => no_birdnet(),
                };
                if let Some(m) = m.filter(used) {
                    drawing_bats::measure(&bats, state, &m.read()).await;
                }
            }
        }
    });

    // People and music, told apart. Slower sound has neither.
    let voices: Rc<RefCell<Voices>> = Rc::default();
    every(TICK_MS, {
        let (shown, voices, gone) = (shown.clone(), voices.clone(), gone.clone());
        let still = Rc::new(Cell::new((None::<(SoundKey, u32)>, 0.0)));
        move || {
            let (shown, voices, still) = (shown.clone(), voices.clone(), still.clone());
            let gone = gone.clone();
            async move {
                let low = |m: &Moment| m.hears == Hears::Low;
                let Some(mut m) = shown.borrow().clone().filter(low) else {
                    return;
                };
                m.focus.at_s = m.at_s;
                let focus = m.focus;
                let unknown = {
                    let mut voices = voices.borrow_mut();
                    voices.alone = is_alone(state, status, &voices, &focus);
                    voices.look(state, &focus)
                };
                if is_partial(state, &focus) || is_moving(&focus, &still) {
                    return;
                }
                let Some(span) = unknown.filter(|&s| voices.borrow_mut().asks(s)) else {
                    return;
                };
                let sound = focus.sound();
                let wanted = || {
                    let near =
                        |m: &Moment| m.focus.sound() == sound && (m.at_s - focus.at_s).abs() < 3.0;
                    !gone.get() && shown.borrow().as_ref().is_some_and(near)
                };
                if !hear(state, &focus, span, false, &wanted).await {
                    voices.borrow_mut().ask_again();
                }
            }
        }
    });

    // Notes and beats.
    let still = Rc::new(Cell::new((None::<(SoundKey, u32)>, 0.0)));
    let music: Rc<RefCell<Option<Rc<Music>>>> = Rc::default();
    every(TICK_MS, {
        let (shown, music, gone) = (shown.clone(), music.clone(), gone.clone());
        let voices = voices.clone();
        move || {
            let (shown, music, still) = (shown.clone(), music.clone(), still.clone());
            let (gone, voices) = (gone.clone(), voices.clone());
            async move {
                let low = |m: &Moment| m.hears == Hears::Low;
                let Some(Moment {
                    mut focus, at_s, ..
                }) = shown.borrow().clone().filter(low)
                else {
                    return;
                };
                focus.at_s = at_s;
                if is_partial(state, &focus) || is_moving(&focus, &still) {
                    return;
                }
                let Some(style) = state.viewmode.pip_drawing_style().try_get_untracked() else {
                    return;
                };
                let wants = Wants::of(
                    state,
                    style,
                    state.viewmode.pip_drawing_off().get_untracked(),
                    &focus,
                    &voices.borrow(),
                );
                if focus.why == Why::Live {
                    let old = music.borrow().clone();
                    // Asks for more, also when there is nothing new.
                    let new = Music::live(state, &focus, wants);
                    if !old.is_some_and(|m| m.is_for(&focus, wants) && m.is_newest(state, wants)) {
                        music.replace(Some(Rc::new(new)));
                    }
                    return;
                }
                if (music.borrow().as_ref()).is_some_and(|m| m.is_for(&focus, wants)) {
                    return;
                }
                let sound = focus.sound();
                let wanted = || {
                    let near =
                        |m: &Moment| m.focus.sound() == sound && (m.at_s - focus.at_s).abs() < 3.0;
                    !gone.get() && shown.borrow().as_ref().is_some_and(near)
                };
                if let Some(new) = Music::around(state, &focus, wants, false, &wanted).await {
                    music.replace(Some(Rc::new(new)));
                }
            }
        }
    });

    // Sound, readings, notes and beats to the script.
    let sent = Rc::new(RefCell::new((Feed::default(), MusicSent::default())));
    every(TICK_MS, {
        let shown = shown.clone();
        move || {
            let (sent, moment) = (sent.clone(), shown.borrow().clone());
            let (music, voices, bats) = (music.clone(), voices.clone(), bats.clone());
            async move {
                let (Some(m), Some(el)) = (moment, host.try_get_untracked().flatten()) else {
                    return;
                };
                let el = JsValue::from(el);
                let (mut feed, mut heard) = sent.take();
                feed.set_high(m.hears == Hears::High);
                feed.send_sound(state, &m.focus, m.at_s, &el).await;
                send_readings(
                    &mut feed,
                    &m,
                    &el,
                    &voices.borrow(),
                    &bats.borrow(),
                    no_birdnet(),
                );
                if m.hears == Hears::Low {
                    heard.send(&feed, &m.focus, music.borrow().as_ref(), &el);
                }
                sent.replace((feed, heard));
                if hears.try_get_untracked().is_some_and(|old| old != m.hears) {
                    hears.set(m.hears);
                }
                let new = Said::now(state, &m, &voices.borrow(), &bats.borrow(), no_birdnet());
                if said.try_get_untracked().is_some_and(|old| old != new) {
                    said.set(new);
                }
            }
        }
    });

    // Without BirdNET the smaller network, which comes with the app, chooses the lines.
    // Strokes has nothing but what BirdNET gives.
    let style = state.viewmode.pip_drawing_style();
    // After an error the network is loaded again now and then: no picture until it works.
    let works = Memo::new(
        move |before: Option<&bool>| match state.sound_models.players().get() {
            sound_models::Status::Ready => true,
            sound_models::Status::Failed(_) => false,
            sound_models::Status::NotLoaded | sound_models::Status::Loading => {
                before.copied().unwrap_or(true)
            }
        },
    );
    let has_picture = Memo::new(move |_| {
        // High sound is an animal's calls as far as it is loud: that needs no network.
        style.get() != LineStyle::Strokes && (hears.get() != Hears::Low || works.get())
    });
    let instead = move || {
        (!has_picture.get()).then(|| {
            crate::components::line_model::missing(
                state,
                status,
                "Needs an AI model. It uses sound up to 15\u{a0}kHz, or up to 150\u{a0}kHz with HFR on.",
            )
        })?
    };
    let offer = move || {
        let why = match hears.get() {
            Hears::Low => {
                "With this AI model, more kinds of sound below 15\u{a0}kHz have their own lines."
            }
            Hears::High | Hears::Slowed => {
                "With this AI model, more kinds of sound have their own lines."
            }
        };
        (has_picture.get()).then(|| crate::components::line_model::missing(state, status, why))?
    };
    let facts = move || match (status.get(), said.get()) {
        (Status::NeedsDownload | Status::Failed(_), _) if !has_picture.get() => ().into_any(),
        (_, Said::Heard(w, heard)) => sounds_like(&w, heard).view().into_any(),
        (_, Said::Unknown) => ().into_any(),
        (_, Said::NoSound) => "No sound".into_any(),
        (_, Said::Saving) => crate::off::BEING_SAVED.into_any(),
        (Status::Loading, Said::Waiting) => "Loading BirdNET+ V3.0\u{2026}".into_any(),
        (_, Said::Waiting) => "Analysing the sound\u{2026}".into_any(),
    };
    let choose = move |s: LineStyle| choose_style(state, s);
    let styles = LineStyle::ALL.map(|s| {
        view! {
            <button
                class="pip-toggle"
                class:on=move || style.get() == s
                aria-pressed=move || (style.get() == s).to_string()
                on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
                on:click=move |_| choose(s)
            >{s.label()}</button>
        }
    });
    // The same choice in a box too narrow for the buttons, and in the Show menu
    // of one too narrow for this list (style.css).
    let tools = view! {
        <div class="pip-styles" role="group" aria-label=STYLE_NAME>{styles.collect_view()}</div>
        <select
            class="pip-toggle pip-style-list"
            aria-label=STYLE_NAME
            title=STYLE_NAME
            prop:value=move || style.get().key()
            on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
            on:change=move |ev| {
                let key = event_target_value(&ev);
                if let Some(s) = LineStyle::ALL.into_iter().find(|s| s.key() == key) {
                    choose(s);
                }
            }
        >
            {LineStyle::ALL
                .map(|s| {
                    view! { <option value=s.key() selected=move || style.get() == s>{s.label()}</option> }
                })
                .collect_view()}
        </select>
        <PartsMenu high=Signal::derive(move || hears.get() != Hears::Low)/>
    };
    view! {
        <PipFrame frame=frame tools=tools.into_any() size=size>
            <div class="pip-picture pip-drawing">
                <div class="pip-drawing-host" node_ref=host></div>
                {move || instead().map(|v| view! { <div class="pip-empty">{v}</div> })}
            </div>
            {move || offer().map(|v| view! { <div class="pip-offer">{v}</div> })}
            <div class="pip-text">
                <div class="pip-facts">{facts}</div>
            </div>
        </PipFrame>
    }
}

/// Whether `voices` choose the kinds of sound: BirdNET is not on the device, has stopped with
/// an error, or was only just downloaded and has not read the sound at `focus` yet.
fn is_alone(state: AppState, status: RwSignal<Status>, voices: &Voices, focus: &Focus) -> bool {
    let without = match status.try_get_untracked() {
        Some(Status::NeedsDownload | Status::Failed(_)) => true,
        Some(Status::Loading | Status::Ready) => {
            let now = moments::moment_at(focus.at_s);
            let mut near = (0..=late(focus.why == Why::Live)).filter_map(|n| now.checked_sub(n));
            voices.alone && !near.any(|m| moments::details(focus.key, m).is_some())
        }
        None => false,
    };
    let style = state.viewmode.pip_drawing_style().try_get_untracked();
    // `ready` also loads the network again some time after an error.
    let works = || {
        let model = SoundModel::Players;
        untrack(|| {
            sound_models::ready(state, model) || sound_models::trouble(state, model).is_none()
        })
    };
    without && style != Some(LineStyle::Strokes) && works()
}

pub(super) const STYLE_NAME: &str = "Line drawing style";

pub(super) fn choose_style(state: AppState, s: LineStyle) {
    state.viewmode.pip_drawing_style().set(s);
    settings::set_raw(keys::PIP_DRAWING_STYLE, s.key());
}

/// The pointer or view has moved to another moment in the last [`STILL_MS`].
/// `still` has the last moment seen, and since when.
fn is_moving(focus: &Focus, still: &Cell<(Option<(SoundKey, u32)>, f64)>) -> bool {
    let want = Some((focus.key, moments::moment_at(focus.at_s)));
    let (seen, since) = still.get();
    if seen != want {
        still.set((want, now_ms()));
    }
    let moving = seen != want || now_ms() - since < STILL_MS;
    matches!(focus.why, Why::Pointer | Why::Rest) && moving
}

/// Sends the script the readings, strokes and textures around the moment `m`.
fn send_readings(
    feed: &mut Feed,
    m: &Moment,
    el: &JsValue,
    voices: &Voices,
    bats: &Bats,
    no_birdnet: bool,
) {
    let focus = m.read();
    let layers = |i, sent| moments::layers(focus.key, i, sent);
    match m.hears {
        Hears::Low => feed.send_readings(m.at_s, el, |i| voices.details(focus.key, i), layers),
        Hears::High => {
            let all = bats.details(&focus);
            let layers = |i, sent| bats.layers(&focus, i, sent);
            feed.send_readings(m.at_s, el, |i| all.get(&i).copied(), layers);
        }
        Hears::Slowed => {
            let alone = |i| bats.details_slowed(&focus, i).filter(|_| no_birdnet);
            let read = |i| moments::details(focus.key, i).or_else(|| alone(i));
            feed.send_readings(m.at_s, el, read, layers);
        }
    }
}

/// The reading at `at_s` seconds.
fn reading_at(
    read: impl Fn(u32) -> Option<[f32; DETAILS]>,
    at_s: f64,
    live: bool,
) -> Option<[f32; DETAILS]> {
    let now = moments::moment_at(at_s);
    (0..=late(live)).find_map(|before| read(now.checked_sub(before)?))
}

/// The mean of the readings of one second, without those of no sound. `None`
/// when there are none yet.
fn mean_of(readings: &[[f32; DETAILS]]) -> Option<[f32; DETAILS]> {
    let first = *readings.first()?;
    let heard: Vec<_> = readings
        .iter()
        .filter(|r| r[..REGIONS].iter().sum::<f32>() > 0.0)
        .collect();
    if heard.is_empty() {
        return Some(first);
    }
    let sum = |i: usize| heard.iter().map(|r| r[i]).sum::<f32>();
    Some(std::array::from_fn(|i| sum(i) / heard.len() as f32))
}

/// The reading that the text names at `at_s` seconds: the mean over the whole
/// second (0 to 1 s, 1 to 2 s and so on), because a name for each reading
/// changes too fast to read. For the microphone it is the last second with all
/// its readings.
fn reading_of_second(
    read: impl Fn(u32) -> Option<[f32; DETAILS]>,
    at_s: f64,
    live: bool,
) -> Option<[f32; DETAILS]> {
    let readings = |second: u32| -> Vec<_> {
        let first = second * PER_SECOND;
        (first..first + PER_SECOND).filter_map(&read).collect()
    };
    let second = at_s.max(0.0) as u32;
    let mean = if live {
        (0..=moments::BEHIND / PER_SECOND)
            .map_while(|before| second.checked_sub(before))
            .map(readings)
            .find(|r| r.len() == PER_SECOND as usize)
            .and_then(|r| mean_of(&r))
    } else {
        mean_of(&readings(second))
    };
    mean.or_else(|| reading_at(read, at_s, live))
}

/// The text for a reading, with one or two icons before each kind of sound.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SoundsLike {
    /// "Sounds like", or all of the text when there are no `names`.
    start: &'static str,
    names: Vec<(&'static [SoundIcon], &'static str)>,
    /// The word between two names.
    between: &'static str,
}

impl SoundsLike {
    /// Word by word, with the icons that go before a word. A no-break space
    /// does not end a word.
    pub(super) fn words(&self) -> Vec<(&'static [SoundIcon], &'static str)> {
        const NONE: &[SoundIcon] = &[];
        let mut words: Vec<_> = self.start.split(' ').map(|w| (NONE, w)).collect();
        for (i, &(icons, name)) in self.names.iter().enumerate() {
            if i > 0 {
                words.push((NONE, self.between));
            }
            let first = words.len();
            words.extend(name.split(' ').map(|w| (NONE, w)));
            words[first].0 = icons;
        }
        words
    }

    fn view(&self) -> impl IntoView {
        self.words()
            .into_iter()
            .map(|(icons, word)| {
                if icons.is_empty() {
                    return format!("{word} ").into_any();
                }
                // The icons stay on their word's line.
                let icons = icons.iter().map(|i| i.view()).collect_view();
                view! { <span class="pip-sound">{icons}{word}</span>" " }.into_any()
            })
            .collect_view()
    }
}

/// "Sounds like insects or a motor": the one or two regions nearest the
/// reading. Or the mark that stands out most, and the region that chose the
/// kind of line when the mark's name doesn't say it: "Sounds like rain and
/// steady insect noise". With an ultrasonic recording also how much of it the
/// model uses, or how it gets it.
fn sounds_like(reading: &[f32; DETAILS], heard: Heard) -> SoundsLike {
    let shares = &reading[..REGIONS];
    let mut by_share: Vec<usize> = (0..REGIONS).collect();
    by_share.sort_by(|&a, &b| shares[b].total_cmp(&shares[a]));
    if shares[by_share[0]] <= 0.0 {
        return SoundsLike {
            start: match heard {
                Heard::Low => "No sound below 15\u{a0}kHz",
                // Not "quiet": a steady sound is its own background, however loud it is.
                Heard::Slower(Hears::High) => "Only faint or steady sound above 12\u{a0}kHz",
                Heard::Slower(_) | Heard::All => "No sound",
            },
            names: Vec::new(),
            between: "",
        };
    }
    let marks = MARK_NAMES
        .iter()
        .zip(MARK_ICONS)
        .zip(&reading[FIRST_MARK..]);
    let mark = marks
        .filter(|(_, &far)| far >= MARK_NAMED_FROM)
        .max_by(|a, b| a.1.total_cmp(b.1));
    let line = by_share[0];
    // What noise sounds like 10 times slower says nothing of where it was recorded.
    let region = |r: usize| match heard {
        Heard::Slower(_) if r == QUIET => (&[] as &[SoundIcon], "faint noise"),
        _ => (REGION_ICONS[r], NAMES[r]),
    };
    let (names, between) = match mark {
        Some((((name, known), icons), _)) if line == QUIET || known.contains(&line) => {
            (vec![(icons, *name)], "")
        }
        Some((((name, _), icons), _)) => (vec![region(line), (icons, *name)], "and"),
        None => {
            let named = by_share
                .into_iter()
                .enumerate()
                .filter(|&(i, r)| i == 0 || (i == 1 && shares[r] >= NAMED_FROM))
                .map(|(_, r)| region(r))
                .collect();
            (named, "or")
        }
    };
    let start = match heard {
        Heard::Low => "Below 15\u{a0}kHz:",
        // True of a picture in real time too.
        Heard::Slower(_) => "Slowed 10\u{d7}, sounds like",
        Heard::All => "Sounds like",
    };
    SoundsLike {
        start,
        names,
        between,
    }
}

/// How far behind the newest sound the drawing runs, s: the microphone's sound
/// comes in blocks, is sent on in whole pieces once a tick, and the script
/// needs 512 samples after a moment to measure it.
fn live_behind(block_s: f64, rate: u32) -> f64 {
    let after = 512.0 * f64::from(every_nth(rate, false)) / f64::from(rate);
    (block_s + PIECE_S + f64::from(TICK_MS + 10) / 1000.0 + after).max(LIVE_BEHIND_S)
}

/// The moment to draw now, `step` seconds after the frame that showed
/// `before`.
fn moment_shown(state: AppState, before: Option<&Moment>, step: f64) -> Option<Moment> {
    let focus = Focus::now(state)?;
    let (hears, sound) = (Hears::now(state, &focus), focus.sound());
    let focus = hears.drawn(focus);
    // Also when the sound is drawn slower now, or no longer.
    let before = before.filter(|b| b.sound == sound);
    let rate = f64::from(focus.key.rate);
    // At most 1 s: more is a page that was in the background.
    let block_s = before.map_or(0.0, |b| {
        match focus.end.saturating_sub(b.focus.end) as f64 / rate {
            0.0 => b.block_s,
            new => new.max(b.block_s * 0.95).min(1.0),
        }
    });
    let newest = focus.at_s - live_behind(block_s, focus.key.rate);
    let at_s = match (focus.why, before) {
        // In step with the clock, and towards the newest sound.
        (Why::Live, Some(b)) if b.focus.why == Why::Live => {
            let on = b.at_s + step;
            if (newest - on).abs() > 0.5 + block_s {
                newest
            } else {
                (on + (newest - on) * 0.05).min(focus.at_s)
            }
        }
        (Why::Live, _) => newest,
        // With no pointer the moment last shown stays while it is in view.
        (Why::Rest, Some(b))
            if visible_range(state).is_some_and(|(from, to)| {
                (from..=to).contains(&(b.recorded_s() + focus.view_offset_s))
            }) =>
        {
            b.recorded_s() * f64::from(focus.slow)
        }
        _ => focus.at_s,
    };
    // The view and the pointer can be past the end of a recording.
    let end_s = focus.end as f64 / rate;
    Some(Moment {
        hears,
        sound,
        at_s: at_s.min(end_s).max(0.0),
        focus,
        block_s,
    })
}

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

/// The drawing in an MP4 export (`super::video`), in an element of its own.
pub(super) struct ForVideo {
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
    pub(super) fn new(state: AppState, el: HtmlElement, hears: Hears) -> Self {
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
    pub(super) async fn can_do_without(state: AppState, style: LineStyle, hears: Hears) -> bool {
        let works = async || sound_models::get_ready(state, SoundModel::Players).await;
        style != LineStyle::Strokes && (hears != Hears::Low || works().await)
    }

    /// Draws without BirdNET, which can't be used: `why`.
    pub(super) fn without(&mut self, why: String) {
        self.without = Some(why);
    }

    /// Gives the script all that the picture at `focus` uses, `now` ms into the
    /// video. With the model stopped, only the readings there are.
    pub(super) async fn step(&mut self, state: AppState, focus: &Focus, now: f64) {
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
    pub(super) fn note(&self) -> Option<String> {
        let (why, at_ms) = match (&self.without, self.model.stopped()) {
            (Some(why), _) => (why.clone(), 0.0),
            (None, Some((why, at_ms))) => (format!("BirdNET+ V3.0 stopped{why}"), at_ms),
            (None, None) => return None,
        };
        Some(note_without(self.style, &why, at_ms, self.grey_from))
    }

    /// The picture, `scale` px for each px of the element.
    pub(super) fn picture(&self, scale: f64) -> Option<HtmlCanvasElement> {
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

    pub(super) fn element(&self) -> &HtmlElement {
        &self.el
    }

    pub(super) fn facts(&self) -> Option<&SoundsLike> {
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

    fn sounds_like(reading: &[f32; DETAILS], rate: u32) -> String {
        words(reading, Heard::of(Hears::Low, rate))
    }

    fn words(reading: &[f32; DETAILS], heard: Heard) -> String {
        let words = super::sounds_like(reading, heard).words();
        words.iter().map(|w| w.1).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn each_name_has_its_icons_before_its_first_word() {
        let mut w = [0.0; DETAILS];
        w[2] = 0.5;
        w[FIRST_MARK + 5] = 0.4;
        let said = super::sounds_like(&w, Heard::All);
        let mut with = said.words();
        with.retain(|w| !w.0.is_empty());
        assert_eq!(with, [(REGION_ICONS[2], "rain"), (MARK_ICONS[5], "a")]);
        // A bird and a rising arrow.
        assert_eq!(MARK_ICONS[5].len(), 2);
    }

    #[test]
    fn the_text_names_the_nearest_regions() {
        let mut w = [0.02; DETAILS];
        w[0] = 0.5;
        w[5] = 0.3;
        assert_eq!(sounds_like(&w, 48_000), "Sounds like insects or a motor");
        let mut w = [0.1; DETAILS];
        w[9] = 0.12;
        assert_eq!(sounds_like(&w, 48_000), "Sounds like faint outdoor noise");
        assert_eq!(
            sounds_like(&w, 256_000),
            "Below 15\u{a0}kHz: faint outdoor noise"
        );
        // The mark furthest out is named instead.
        w[FIRST_MARK + 16] = 0.4;
        w[FIRST_MARK + 11] = 0.35;
        assert_eq!(sounds_like(&w, 48_000), "Sounds like chirping crickets");
        w[FIRST_MARK + 16] = 0.2;
        w[FIRST_MARK + 11] = 0.2;
        assert_eq!(sounds_like(&w, 48_000), "Sounds like faint outdoor noise");
        // A line that the mark's name doesn't tell of is named before it.
        let mut w = [0.05; DETAILS];
        w[2] = 0.5;
        w[FIRST_MARK..].fill(0.0);
        w[FIRST_MARK + 10] = 0.4;
        assert_eq!(
            sounds_like(&w, 48_000),
            "Sounds like rain and steady insect noise"
        );
        w[2] = 0.05;
        w[CALLS] = 0.5;
        assert_eq!(sounds_like(&w, 48_000), "Sounds like steady insect noise");
        let none = [0.0; DETAILS];
        assert_eq!(sounds_like(&none, 256_000), "No sound below 15\u{a0}kHz");
        assert_eq!(sounds_like(&none, 48_000), "No sound");
        // High sound, which the model hears 10 times slower.
        w[FIRST_MARK..].fill(0.0);
        let high = Heard::of(Hears::High, 256_000);
        let slowed = Heard::of(Hears::Slowed, 25_600);
        let said = "Slowed 10\u{d7}, sounds like animal calls";
        assert_eq!([words(&w, high), words(&w, slowed)], [said, said]);
        w[QUIET] = 1.0;
        assert_eq!(
            words(&w, high),
            "Slowed 10\u{d7}, sounds like faint noise or animal calls"
        );
        let said = "Only faint or steady sound above 12\u{a0}kHz";
        assert_eq!(words(&none, high), said);
        assert_eq!(words(&none, slowed), "No sound");
    }

    #[test]
    fn a_second_s_text_uses_the_mean_of_its_readings_with_sound() {
        let reading = |region: usize, mark: f32| {
            let mut w = [0.0; DETAILS];
            w[region] = 1.0;
            w[FIRST_MARK + 16] = mark;
            w
        };
        let none = [0.0; DETAILS];
        let mean = mean_of(&[reading(0, 0.9), none, reading(0, 0.0)]).unwrap();
        assert_eq!((mean[0], mean[FIRST_MARK + 16]), (1.0, 0.45));
        assert_eq!(mean_of(&[none, none]), Some(none));
        assert_eq!(mean_of(&[]), None);
    }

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

    #[test]
    fn live_sound_in_long_blocks_is_drawn_later() {
        assert_eq!(live_behind(0.01, 384_000), LIVE_BEHIND_S);
        // A browser's blocks of 4096 samples, of a headset's microphone.
        let at_8_khz = live_behind(4096.0 / 8000.0, 8000);
        assert!((0.7..0.8).contains(&at_8_khz), "{at_8_khz}");
    }
}
