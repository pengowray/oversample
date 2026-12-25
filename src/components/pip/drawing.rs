//! The Line drawing box: lines that change with the kind of sound, from what
//! BirdNET+ V3.0 hears in each 1/3 s (`classifier::moments`). The details of
//! the lines come from the sound itself: its clicks, pitch, partials and
//! loudness. The scripts `js/line-*.js` measure and draw them.
//!
//! Two loops: one sends the sound and the readings around the moment shown
//! to the script, and one draws that moment in each of the browser's frames.
//! A video export draws its own moments with [`ForVideo`].

use super::drawing_music::{Music, Wants};
use super::drawing_parts::PartsMenu;
use super::{every, now_ms, Frame, PipFrame};
use crate::classifier::moments::{self, Status, Stopped};
use crate::classifier::{self, DownloadStatus, ModelChoice};
use crate::format_time::format_time_display;
use crate::live_embedding::ULTRASONIC_RATE;
use crate::pip::focus::{visible_range, Focus, SoundId, SoundKey, Why};
use crate::pip::{LinePartsOff, LineStyle};
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use crate::web_util::{call_js, next_frame};
use leptos::prelude::*;
use oversample_ipc::classifier::catalog::BIRDNET_V3;
use oversample_ipc::moments::{DETAILS, FIRST_MARK, MARKS, PER_SECOND, REGIONS};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{HtmlCanvasElement, HtmlElement};

/// How often sound and readings are sent on.
const TICK_MS: i32 = 50;
/// Length of a piece of sound, and how many the script keeps (`PIECE_S`,
/// `PIECES` in `js/line-sound.js`).
const PIECE_S: f64 = 0.1;
const PIECES: usize = 160;
/// Pieces sent before and after the moment shown: what the drawings use, 8.7 s,
/// and what a paused or slow page needs ahead. A file has silent pieces after
/// its end.
const PIECES_BEHIND: u32 = 90;
const PIECES_AHEAD: u32 = 12;
/// Most pieces read at once.
const PIECES_AT_ONCE: u32 = 10;
/// The script's sample rate is at least this: BirdNET hears up to 15 kHz.
const LEAST_RATE: u32 = 32_000;
/// While the microphone is on, the drawing runs at least this far behind the
/// newest sound ([`live_behind`]).
const LIVE_BEHIND_S: f64 = 0.2;
/// The live buffer drops its oldest sound all the time. The first piece sent
/// is this many after the oldest one, so it is still there when it is read.
const PIECES_SPARE: u32 = 3;
/// How often the box starts the model again after it has crashed.
const RESTARTS: u32 = 2;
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
pub(super) const MUSIC: usize = 1;
const RUMBLE: usize = 3;
const CLICKS: usize = 4;
const MOTORS: usize = 5;
const DAWN: usize = 6;
const CALLS: usize = 7;
const CROWD: usize = 8;
const QUIET: usize = 9;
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
    ("one person talking", &[RUMBLE, CALLS, CROWD]),
    ("a rising bird call", &[DAWN, CALLS]),
    ("music", &[MUSIC]),
    ("short low whistles", &[DAWN, CALLS]),
    ("machinery", &[MOTORS]),
    ("a whistle, then a buzz", &[CALLS]),
    ("steady insect noise", &[INSECTS, RUMBLE, CALLS]),
    ("a steady hiss", &[RUMBLE, MOTORS, CALLS]),
    ("running water", &[RUMBLE, CLICKS]),
    ("fast falling notes", &[DAWN, CALLS]),
    ("a noisy indoor crowd", &[CROWD]),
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

/// What the box remembers between ticks.
#[derive(Default)]
struct Sent {
    sound: Option<SoundId>,
    /// Sounds the script has been told of.
    starts: u32,
    /// The first piece of the sound that is sent.
    first: u32,
    /// The piece in each of the script's places.
    pieces: Vec<Option<u32>>,
    /// The readings as last sent, for each moment around the one shown.
    readings: HashMap<u32, [f32; DETAILS]>,
    /// For each of those moments, the number of the layers sent.
    layers: HashMap<u32, u32>,
    /// The notes and beats as last sent.
    music: Option<Rc<Music>>,
}

/// The moment on show, in the sound and in the main view.
#[derive(Clone)]
struct Moment {
    focus: Focus,
    at_s: f64,
    /// The most that the end of the live sound has moved by at once lately, s.
    block_s: f64,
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
    /// A reading, of a sound with this sample rate.
    Heard([f32; DETAILS], u32),
}

impl Said {
    fn now(state: AppState, m: &Moment) -> Self {
        let live = m.focus.why == Why::Live;
        if m.focus.end == 0 && !live {
            return Self::NoSound;
        }
        let rate = m.focus.key.rate;
        match reading_of_second(m.focus.key, m.at_s, live) {
            Some(reading) => Self::Heard(reading, rate),
            None if is_partial(state, &m.focus) => Self::Saving,
            None => Self::Waiting,
        }
    }
}

#[component]
pub(super) fn DrawingBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let host = NodeRef::<leptos::html::Div>::new();
    let status = RwSignal::new(Status::Loading);
    let start = move || {
        leptos::task::spawn_local(async move {
            let s = moments::start(state).await;
            let _ = status.try_set(s);
        });
    };
    start();
    classifier::refresh_downloads(state);
    // Start once the model has been downloaded, here or in the Call
    // detection tab.
    Effect::new(move |_| {
        let here = state
            .classifier
            .downloads()
            .with(|d| matches!(d.get(BIRDNET_V3.id), Some(DownloadStatus::Downloaded)));
        if here && status.get_untracked() == Status::NeedsDownload {
            status.set(Status::Loading);
            start();
        }
    });
    let said = RwSignal::new(Said::Waiting);

    let shown: Rc<RefCell<Option<Moment>>> = Rc::default();
    // The frames.
    let gone = Rc::new(Cell::new(false));
    let flag = StoredValue::new_local(gone.clone());
    let in_use = StoredValue::new_local(Some(moments::InUse::new()));
    on_cleanup(move || {
        flag.try_with_value(|f| f.set(true));
        in_use.try_update_value(Option::take);
        if let Some(el) = host.try_get_untracked().flatten() {
            call_js("oversampleLineDrawing", "dispose", &[&JsValue::from(el)]);
        }
    });
    leptos::task::spawn_local({
        let (shown, gone) = (shown.clone(), gone.clone());
        async move {
            let mut before = now_ms();
            loop {
                next_frame().await;
                if gone.get() {
                    return;
                }
                let now = now_ms();
                let step = (now - before) / 1000.0;
                before = now;
                let next = moment_shown(state, shown.borrow().as_ref(), step);
                if let (Some(m), Some(el)) = (&next, host.try_get_untracked().flatten()) {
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

    // Notes and beats.
    let still = Rc::new(Cell::new((None::<(SoundKey, u32)>, 0.0)));
    let music: Rc<RefCell<Option<Rc<Music>>>> = Rc::default();
    every(TICK_MS, {
        let (shown, music, gone) = (shown.clone(), music.clone(), gone.clone());
        move || {
            let (shown, music, still) = (shown.clone(), music.clone(), still.clone());
            let gone = gone.clone();
            async move {
                let Some(Moment {
                    mut focus, at_s, ..
                }) = shown.borrow().clone()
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
                let wants = Wants::of(style, state.viewmode.pip_drawing_off().get_untracked(), &focus);
                if (music.borrow().as_ref()).is_some_and(|m| m.is_for(&focus, wants)) {
                    return;
                }
                let sound = focus.sound();
                let wanted = || {
                    let near = |m: &Moment| {
                        m.focus.sound() == sound && (m.at_s - focus.at_s).abs() < 3.0
                    };
                    !gone.get() && shown.borrow().as_ref().is_some_and(near)
                };
                if let Some(new) = Music::around(state, &focus, wants, false, &wanted).await {
                    music.replace(Some(Rc::new(new)));
                }
            }
        }
    });

    // Sound, readings, notes and beats to the script.
    let sent = Rc::new(RefCell::new(Sent::default()));
    every(TICK_MS, {
        let shown = shown.clone();
        move || {
            let (sent, moment) = (sent.clone(), shown.borrow().clone());
            let music = music.clone();
            async move {
                let (Some(m), Some(el)) = (moment, host.try_get_untracked().flatten()) else {
                    return;
                };
                let el = JsValue::from(el);
                let mut s = sent.take();
                s.send_sound(state, &m, &el).await;
                s.send_readings(&m, &el);
                s.send_music(&m, music.borrow().as_ref(), &el);
                sent.replace(s);
                let new = Said::now(state, &m);
                if said.try_get_untracked().is_some_and(|old| old != new) {
                    said.set(new);
                }
            }
        }
    });

    // The model.
    let still = Rc::new(Cell::new((None::<(SoundKey, u32)>, 0.0)));
    let restarts = Rc::new(Cell::new(0));
    every(TICK_MS, move || {
        let (still, moment) = (still.clone(), shown.borrow().clone());
        let restarts = restarts.clone();
        async move {
            let Some(m) = moment.filter(|_| status.try_get_untracked() == Some(Status::Ready))
            else {
                return;
            };
            let mut focus = m.focus;
            focus.at_s = m.at_s;
            // A recording that is not whole yet would give readings of other
            // windows than the whole one has.
            if is_partial(state, &focus) {
                return;
            }
            let Some(window) = moments::wanted(&focus) else {
                return;
            };
            if is_moving(&focus, &still) {
                return;
            }
            match moments::read(state, &focus, window).await {
                Ok(_) => {}
                Err(Stopped::Failed(e)) => {
                    let _ = status.try_set(Status::Failed(e.to_string()));
                }
                // Its worker is gone: it crashed while nothing waited for it
                // here, for example in a video export.
                Err(Stopped::Superseded) if restarts.get() < RESTARTS => {
                    restarts.set(restarts.get() + 1);
                    if status.try_set(Status::Loading).is_none() {
                        start();
                    }
                }
                Err(Stopped::Superseded) => {
                    let times = RESTARTS + 1;
                    let _ = status.try_set(Status::Failed(format!("it crashed {times} times")));
                }
            }
        }
    });

    let downloading = move || {
        state.classifier.downloads().with(|d| {
            matches!(
                d.get(BIRDNET_V3.id),
                Some(DownloadStatus::Downloading { .. })
            )
        })
    };
    // What to show in place of the drawing.
    let instead = move || -> Option<AnyView> {
        match status.get() {
            Status::NeedsDownload if downloading() => {
                Some(view! { <span>"Downloading BirdNET+ V3.0\u{2026}"</span> }.into_any())
            }
            Status::NeedsDownload => Some(
                view! {
                    <span>"Needs an AI model. It uses sound up to 15\u{a0}kHz; most bat calls are higher."</span>
                    <button
                        class="psd-btn"
                        title="One-time download"
                        on:click=move |_| classifier::download(state, ModelChoice::BirdNetV3)
                    >"Download BirdNET+ V3.0 (72 MB)"</button>
                }
                .into_any(),
            ),
            Status::Failed(e) => {
                Some(view! { <span>{format!("BirdNET+ V3.0 stopped with an error: {e}")}</span> }.into_any())
            }
            Status::Loading | Status::Ready => None,
        }
    };
    let facts = move || match (status.get(), said.get()) {
        (Status::NeedsDownload | Status::Failed(_), _) => String::new(),
        (_, Said::Heard(w, rate)) => sounds_like(&w, rate),
        (_, Said::NoSound) => "No sound".to_string(),
        (_, Said::Saving) => crate::off::BEING_SAVED.to_string(),
        (Status::Loading, Said::Waiting) => "Loading BirdNET+ V3.0\u{2026}".to_string(),
        (Status::Ready, Said::Waiting) => "Analysing the sound\u{2026}".to_string(),
    };
    let style = state.viewmode.pip_drawing_style();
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
        <PartsMenu/>
    };
    view! {
        <PipFrame frame=frame tools=tools.into_any()>
            <div class="pip-picture pip-drawing">
                <div class="pip-drawing-host" node_ref=host></div>
                {move || instead().map(|v| view! { <div class="pip-empty">{v}</div> })}
            </div>
            <div class="pip-text">
                <div class="pip-facts">{facts}</div>
            </div>
        </PipFrame>
    }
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

/// The open recording has only a part of its sound until it is saved.
fn is_partial(state: AppState, focus: &Focus) -> bool {
    focus.key.file.is_some() && untrack(|| crate::off::sound_is_partial(state))
}

/// The moments before one without a reading of its own whose reading is used
/// for it. The microphone's readings come some time after its sound; the part
/// of a moment at a file's end has none.
fn late(live: bool) -> u32 {
    if live {
        moments::BEHIND
    } else {
        1
    }
}

/// The reading at `at_s` seconds.
fn reading_at(key: SoundKey, at_s: f64, live: bool) -> Option<[f32; DETAILS]> {
    let now = moments::moment_at(at_s);
    (0..=late(live)).find_map(|before| moments::details(key, now.checked_sub(before)?))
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
fn reading_of_second(key: SoundKey, at_s: f64, live: bool) -> Option<[f32; DETAILS]> {
    let readings = |second: u32| -> Vec<_> {
        let first = second * PER_SECOND;
        (first..first + PER_SECOND)
            .filter_map(|m| moments::details(key, m))
            .collect()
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
    mean.or_else(|| reading_at(key, at_s, live))
}

/// "Sounds like insects or a motor": the one or two regions nearest the
/// reading. Or the mark that stands out most, and the region that chose the
/// kind of line when the mark's name doesn't say it: "Sounds like rain and
/// steady insect noise". With an ultrasonic recording also how much of it the
/// model uses.
fn sounds_like(reading: &[f32; DETAILS], rate: u32) -> String {
    let shares = &reading[..REGIONS];
    let mut by_share: Vec<usize> = (0..REGIONS).collect();
    by_share.sort_by(|&a, &b| shares[b].total_cmp(&shares[a]));
    if shares[by_share[0]] <= 0.0 {
        return if rate >= ULTRASONIC_RATE {
            "No sound below 15\u{a0}kHz".to_string()
        } else {
            "No sound".to_string()
        };
    }
    let marks = MARK_NAMES.iter().zip(&reading[FIRST_MARK..]);
    let mark = marks
        .filter(|(_, &far)| far >= MARK_NAMED_FROM)
        .max_by(|a, b| a.1.total_cmp(b.1));
    let line = by_share[0];
    let names = match mark {
        Some(((name, known), _)) if line == QUIET || known.contains(&line) => name.to_string(),
        Some(((name, _), _)) => format!("{} and {name}", NAMES[line]),
        None => by_share
            .into_iter()
            .enumerate()
            .filter(|&(i, r)| i == 0 || (i == 1 && shares[r] >= NAMED_FROM))
            .map(|(_, r)| NAMES[r])
            .collect::<Vec<_>>()
            .join(" or "),
    };
    if rate >= ULTRASONIC_RATE {
        format!("Below 15\u{a0}kHz: {names}")
    } else {
        format!("Sounds like {names}")
    }
}

/// The script gets every so many samples of a sound of `rate` Hz.
fn every_nth(rate: u32) -> u32 {
    (rate / LEAST_RATE).max(1)
}

/// How far behind the newest sound the drawing runs, s: the microphone's sound
/// comes in blocks, is sent on in whole pieces once a tick, and the script
/// needs 512 samples after a moment to measure it.
fn live_behind(block_s: f64, rate: u32) -> f64 {
    let after = 512.0 * f64::from(every_nth(rate)) / f64::from(rate);
    (block_s + PIECE_S + f64::from(TICK_MS + 10) / 1000.0 + after).max(LIVE_BEHIND_S)
}

/// The moment to draw now, `step` seconds after the frame that showed
/// `before`.
fn moment_shown(state: AppState, before: Option<&Moment>, step: f64) -> Option<Moment> {
    let focus = Focus::now(state)?;
    let before = before.filter(|b| b.focus.key == focus.key);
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
                (from..=to).contains(&(b.at_s + focus.view_offset_s))
            }) =>
        {
            b.at_s
        }
        _ => focus.at_s,
    };
    // The view and the pointer can be past the end of a recording.
    let end_s = focus.end as f64 / rate;
    Some(Moment {
        at_s: at_s.min(end_s).max(0.0),
        focus,
        block_s,
    })
}

impl Sent {
    /// Send the script the sound around the moment that it does not have,
    /// [`PIECES_AT_ONCE`] at most. False when it has all of it, or the rest
    /// cannot be read now.
    async fn send_sound(&mut self, state: AppState, m: &Moment, el: &JsValue) -> bool {
        let key = m.focus.key;
        // Every `by`th sample, after a low-pass filter.
        let by = every_nth(key.rate);
        let rate = f64::from(key.rate) / f64::from(by);
        // Where piece `p` starts, in the script's samples.
        let start = |p: u32| (f64::from(p) * PIECE_S * rate).round() as u64;
        // The first piece that can be read, and the end of the sound.
        let oldest = (m.focus.first() as f64 / f64::from(key.rate) / PIECE_S).ceil() as u32;
        let end = m.focus.end / u64::from(by);
        let sound = m.focus.sound();
        let live = m.focus.why == Why::Live;
        if self.sound.as_ref() != Some(&sound) {
            *self = Sent {
                sound: Some(sound),
                starts: self.starts + 1,
                first: if oldest > 0 { oldest + PIECES_SPARE } else { 0 },
                pieces: vec![None; PIECES],
                readings: HashMap::new(),
                layers: HashMap::new(),
                music: None,
            };
            call_js(
                "oversampleLineDrawing",
                "start",
                &[
                    el,
                    &JsValue::from_f64(f64::from(self.starts)),
                    &JsValue::from_f64(rate),
                    &JsValue::from_f64(f64::from(self.first)),
                    // A file's reading can be this late while the model runs.
                    &JsValue::from_f64(f64::from(if live { late(true) } else { 6 })),
                ],
            );
        }
        // The microphone's newest piece waits until it is whole.
        let there = |p: u32| {
            if live {
                start(p + 1) <= end
            } else {
                end > 0 && start(p) < end + start(PIECES_AHEAD)
            }
        };
        let missing = |p: &u32| self.pieces[*p as usize % PIECES] != Some(*p) && there(*p);
        let now = (m.at_s / PIECE_S) as u32;
        let oldest = oldest.max(self.first);
        let Some(first) = (now.max(oldest)..=now + PIECES_AHEAD)
            .chain(now.saturating_sub(PIECES_BEHIND).max(oldest)..now)
            .find(missing)
        else {
            return false;
        };
        let pieces: Vec<u32> = (first..first + PIECES_AT_ONCE)
            .take_while(missing)
            .collect();
        let last = first + pieces.len() as u32;
        // The filter needs a little of the sound before.
        let by = u64::from(by);
        let lead = if by > 1 { 100.min(start(first)) } else { 0 };
        let from = (start(first) - lead) * by;
        let to = (start(last) * by).min(m.focus.end);
        let samples = if from < to {
            let len = (to - from) as usize;
            let Some(samples) = m.focus.read(state, from, len).await else {
                return false;
            };
            samples
        } else {
            Vec::new()
        };
        let samples = if by > 1 && !samples.is_empty() {
            let target = (f64::from(key.rate) / by as f64).round() as u32;
            crate::dsp::filters::decimate(&samples, key.rate, target)
        } else {
            samples
        };
        for p in pieces {
            let at = |p: u32| (start(p) - start(first) + lead) as usize;
            // A file ends in silence.
            let mut piece = samples
                .get(at(p)..at(p + 1).min(samples.len()))
                .unwrap_or_default()
                .to_vec();
            piece.resize(at(p + 1) - at(p), 0.0);
            call_js(
                "oversampleLineDrawing",
                "sound",
                &[
                    el,
                    &JsValue::from_f64(f64::from(p)),
                    &js_sys::Float32Array::from(&piece[..]),
                ],
            );
            self.pieces[p as usize % PIECES] = Some(p);
        }
        true
    }

    /// Send the script the readings around the moment that are new or have
    /// changed.
    fn send_readings(&mut self, m: &Moment, el: &JsValue) {
        let around = moments::around(moments::moment_at(m.at_s));
        let first = *around.start();
        let mut new = false;
        let mut all = Vec::new();
        // The script forgets old ones, so they are sent again when the play
        // position comes back.
        self.readings.retain(|m, _| around.contains(m));
        for i in around {
            let w = moments::details(m.focus.key, i);
            if let Some(w) = w {
                new |= self.readings.insert(i, w) != Some(w);
            }
            all.extend(w.unwrap_or([f32::NAN; DETAILS]));
        }
        if new {
            call_js(
                "oversampleLineDrawing",
                "readings",
                &[
                    el,
                    &JsValue::from_f64(f64::from(first)),
                    &js_sys::Float32Array::from(&all[..]),
                ],
            );
        }
        let around = moments::around(moments::moment_at(m.at_s));
        self.layers.retain(|m, _| around.contains(m));
        for i in around {
            let sent = self.layers.get(&i).copied();
            if let Some((number, layers)) = moments::layers(m.focus.key, i, sent) {
                self.layers.insert(i, number);
                call_js(
                    "oversampleLineDrawing",
                    "layers",
                    &[
                        el,
                        &JsValue::from_f64(f64::from(i)),
                        &js_sys::Float32Array::from(&layers.strokes[..]),
                        &js_sys::Float32Array::from(&layers.textures[..]),
                    ],
                );
            }
        }
    }
}

impl Sent {
    /// Send the script the notes and beats, if they are new and of this sound.
    fn send_music(&mut self, m: &Moment, music: Option<&Rc<Music>>, el: &JsValue) {
        let Some(new) = music.filter(|n| n.is_of(&m.focus)) else {
            return;
        };
        if !(self.music.as_ref()).is_some_and(|old| Rc::ptr_eq(old, new)) {
            new.send(el);
            self.music = Some(new.clone());
        }
    }
}

/// The drawing in an MP4 export (`super::video`), in an element of its own.
pub(super) struct ForVideo {
    el: HtmlElement,
    style: LineStyle,
    off: LinePartsOff,
    sent: Sent,
    at_s: f64,
    /// The text under the picture.
    facts: Option<String>,
    /// The model has been started again after an error.
    restarted: bool,
    /// Why the model stopped, and when in the video, ms.
    failed: Option<(String, f64)>,
    _in_use: moments::InUse,
}

impl ForVideo {
    /// Waits until the model takes requests. An error says why it does not.
    /// Never downloads anything.
    pub(super) async fn ready(state: AppState) -> Result<(), String> {
        let name = "BirdNET+ V3.0";
        state
            .export
            .status()
            .set(Some(format!("Loading {name}\u{2026}")));
        match moments::start(state).await {
            Status::Ready => Ok(()),
            Status::NeedsDownload => Err(format!("{name} is not downloaded")),
            Status::Failed(e) => Err(format!("{name} stopped ({e})")),
            Status::Loading => Err(format!("{name} is not running")),
        }
    }

    /// `el` is in the page and out of sight.
    pub(super) fn new(state: AppState, el: HtmlElement) -> Self {
        Self {
            el,
            style: state.viewmode.pip_drawing_style().get_untracked(),
            off: state.viewmode.pip_drawing_off().get_untracked(),
            sent: Sent::default(),
            at_s: 0.0,
            facts: None,
            restarted: false,
            failed: None,
            _in_use: moments::InUse::new(),
        }
    }

    /// Gives the script all that the picture at `focus` uses, `now` ms into the
    /// video. With the model stopped, only the readings there are.
    pub(super) async fn step(&mut self, state: AppState, focus: &Focus, now: f64) {
        while let Some(window) =
            moments::wanted_for_picture(focus).filter(|_| self.failed.is_none())
        {
            match moments::read(state, focus, window).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(_) if !self.restarted => {
                    self.restarted = true;
                    moments::start(state).await;
                }
                Err(Stopped::Failed(e)) => self.failed = Some((format!(" ({e})"), now)),
                Err(Stopped::Superseded) => self.failed = Some((String::new(), now)),
            }
            if state.export.cancel().get_untracked() {
                return;
            }
        }
        let m = Moment {
            focus: focus.clone(),
            at_s: focus.at_s,
            block_s: 0.0,
        };
        while self.sent.send_sound(state, &m, &self.el).await {}
        self.sent.send_readings(&m, &self.el);
        let wants = Wants::of(self.style, self.off, focus);
        if !(self.sent.music.as_ref()).is_some_and(|m| m.is_for(focus, wants)) {
            let wanted = || !state.export.cancel().get_untracked();
            let music = Music::around(state, focus, wants, true, &wanted).await;
            let music = music.map(Rc::new);
            self.sent.send_music(&m, music.as_ref(), &self.el);
        }
        self.at_s = m.at_s;
        self.facts =
            reading_of_second(focus.key, m.at_s, false).map(|r| sounds_like(&r, focus.key.rate));
    }

    /// What to tell the user about the video once it is made.
    pub(super) fn note(&self) -> Option<String> {
        let (why, at_ms) = self.failed.as_ref()?;
        let part = match at_ms / 1000.0 {
            0.0..1.0 => "in the whole video".to_string(),
            at_s => format!("after {} in the video", format_time_display(at_s, 0)),
        };
        // Strokes has nothing but what the model gives.
        let shows = match self.style {
            LineStyle::Strokes => "is empty",
            _ => "shows only a grey line",
        };
        Some(format!(
            "The Line drawing box {shows} {part}: BirdNET+ V3.0 stopped{why}."
        ))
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

    pub(super) fn facts(&self) -> Option<&str> {
        self.facts.as_deref()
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
    fn live_sound_in_long_blocks_is_drawn_later() {
        assert_eq!(live_behind(0.01, 384_000), LIVE_BEHIND_S);
        // A browser's blocks of 4096 samples, of a headset's microphone.
        let at_8_khz = live_behind(4096.0 / 8000.0, 8000);
        assert!((0.7..0.8).contains(&at_8_khz), "{at_8_khz}");
    }
}
