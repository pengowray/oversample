//! The Line drawing box: lines that change with the kind of sound, from what
//! BirdNET+ V3.0 hears in each 1/3 s (`classifier::moments`). The details of
//! the lines come from the sound itself: its clicks, pitch, partials and
//! loudness. `js/line-drawing.js` measures and draws them.
//!
//! Two loops: one sends the sound and the readings around the moment shown
//! to the script, and one draws that moment in each of the browser's frames.

use super::{every, now_ms, Frame, PipFrame};
use crate::classifier::moments::{self, Status, Stopped};
use crate::classifier::{self, DownloadStatus, ModelChoice};
use crate::pip::focus::{visible_range, Focus, SoundKey, Why};
use crate::pip::LineStyle;
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use crate::web_util::{call_js, next_frame};
use leptos::prelude::*;
use oversample_ipc::classifier::catalog::BIRDNET_V3;
use oversample_ipc::moments::{DETAILS, REGIONS};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsValue;

/// How often sound and readings are sent on.
const TICK_MS: i32 = 50;
/// Length of a piece of sound, and how many the script keeps (`PIECE_S`,
/// `PIECES` in `js/line-drawing.js`).
const PIECE_S: f64 = 0.1;
const PIECES: usize = 160;
/// Pieces sent before and after the moment shown: the 3 s that the drawings
/// go back and what a paused or slow page needs ahead.
const PIECES_BEHIND: u32 = 36;
const PIECES_AHEAD: u32 = 12;
/// Most pieces read at once.
const PIECES_AT_ONCE: u32 = 10;
/// The script's sample rate is at least this: BirdNET hears up to 15 kHz.
const LEAST_RATE: u32 = 32_000;
/// The microphone's sound comes in pieces, so the drawing runs this far
/// behind the newest one.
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
/// The second region is named from this share of the moment.
const NAMED_FROM: f32 = 0.25;

/// What the box remembers between ticks.
#[derive(Default)]
struct Sent {
    key: Option<SoundKey>,
    /// The piece in each of the script's places.
    pieces: Vec<Option<u32>>,
    /// The readings as last sent, for each moment.
    readings: HashMap<u32, [f32; DETAILS]>,
}

/// The moment on show, in the sound and in the main view.
#[derive(Clone)]
struct Moment {
    focus: Focus,
    at_s: f64,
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
    // The readings of the moment shown, for the text.
    let reading = RwSignal::new(None::<[f32; DETAILS]>);

    let shown: Rc<RefCell<Option<Moment>>> = Rc::default();
    // The frames.
    let gone = Rc::new(Cell::new(false));
    let flag = StoredValue::new_local(gone.clone());
    on_cleanup(move || {
        flag.try_with_value(|f| f.set(true));
        moments::stop();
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
                    call_js(
                        "oversampleLineDrawing",
                        "frame",
                        &[
                            &JsValue::from(el),
                            &JsValue::from_f64(m.at_s),
                            &JsValue::from_str(style.key()),
                        ],
                    );
                }
                shown.replace(next);
            }
        }
    });

    // Sound and readings to the script.
    let sent = Rc::new(RefCell::new(Sent::default()));
    every(TICK_MS, {
        let shown = shown.clone();
        move || {
            let (sent, moment) = (sent.clone(), shown.borrow().clone());
            async move {
                let (Some(m), Some(el)) = (moment, host.try_get_untracked().flatten()) else {
                    return;
                };
                let el = JsValue::from(el);
                let mut s = sent.take();
                s.send_sound(state, &m, &el).await;
                s.send_readings(&m, &el);
                sent.replace(s);
                let _ = reading.try_update(|v| {
                    // The part of a moment at a file's end has no reading of
                    // its own.
                    let now = moments::moment_at(m.at_s);
                    let new = moments::details(m.focus.key, now)
                        .or_else(|| moments::details(m.focus.key, now.checked_sub(1)?));
                    // The microphone's readings come after its sound: the
                    // last ones stay until then.
                    if new.is_some() || m.focus.why != Why::Live {
                        *v = new;
                    }
                });
            }
        }
    });

    // The model.
    let still = Rc::new(Cell::new((None::<(SoundKey, u32)>, 0.0)));
    every(TICK_MS, move || {
        let (still, moment) = (still.clone(), shown.borrow().clone());
        async move {
            let Some(m) = moment.filter(|_| status.try_get_untracked() == Some(Status::Ready))
            else {
                return;
            };
            let mut focus = m.focus;
            focus.at_s = m.at_s;
            // A recording that is not whole yet would give readings of other
            // windows than the whole one has.
            if focus.key.file.is_some() && untrack(|| crate::off::sound_is_partial(state)) {
                return;
            }
            let Some(window) = moments::wanted(&focus) else {
                return;
            };
            let want = Some((focus.key, moments::moment_at(focus.at_s)));
            let (seen, since) = still.get();
            if seen != want {
                still.set((want, now_ms()));
            }
            let moving = seen != want || now_ms() - since < STILL_MS;
            if matches!(focus.why, Why::Pointer | Why::Rest) && moving {
                return;
            }
            if let Err(Stopped::Failed(e)) = moments::read(state, &focus, window).await {
                let _ = status.try_set(Status::Failed(e.to_string()));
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
                    <span>"Line drawing needs the AI model BirdNET+ V3.0, which runs on your device."</span>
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
    let facts = move || match (status.get(), reading.get()) {
        (Status::Ready | Status::Loading, Some(w)) => sounds_like(&w),
        (Status::Loading, None) => "Loading BirdNET+ V3.0\u{2026}".to_string(),
        (Status::Ready, None) => "Analysing the sound\u{2026}".to_string(),
        _ => String::new(),
    };
    let style = state.viewmode.pip_drawing_style();
    let styles = LineStyle::ALL.map(|s| {
        view! {
            <button
                class="pip-toggle"
                class:on=move || style.get() == s
                aria-pressed=move || (style.get() == s).to_string()
                on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
                on:click=move |_| {
                    style.set(s);
                    settings::set_raw(keys::PIP_DRAWING_STYLE, s.key());
                }
            >{s.label()}</button>
        }
    });
    view! {
        <PipFrame frame=frame tools=styles.collect_view().into_any()>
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

/// "Sounds like insects or a motor": the one or two regions nearest the
/// moment.
fn sounds_like(reading: &[f32; DETAILS]) -> String {
    let shares = &reading[..REGIONS];
    let mut by_share: Vec<usize> = (0..REGIONS).collect();
    by_share.sort_by(|&a, &b| shares[b].total_cmp(&shares[a]));
    if shares[by_share[0]] <= 0.0 {
        return "Digital silence: all samples are 0".to_string();
    }
    let names: Vec<&str> = by_share
        .into_iter()
        .enumerate()
        .filter(|&(i, r)| i == 0 || (i == 1 && shares[r] >= NAMED_FROM))
        .map(|(_, r)| NAMES[r])
        .collect();
    format!("Sounds like {}", names.join(" or "))
}

/// The moment to draw now, `step` seconds after the frame that showed
/// `before`.
fn moment_shown(state: AppState, before: Option<&Moment>, step: f64) -> Option<Moment> {
    let focus = Focus::now(state)?;
    let before = before.filter(|b| b.focus.key == focus.key);
    let at_s = match (focus.why, before) {
        // In step with the clock, and towards the newest sound.
        (Why::Live, Some(b)) if b.focus.why == Why::Live => {
            let newest = focus.at_s - LIVE_BEHIND_S;
            let on = b.at_s + step;
            if (newest - on).abs() > 0.5 {
                newest
            } else {
                (on + (newest - on) * 0.05).min(focus.at_s)
            }
        }
        (Why::Live, _) => focus.at_s - LIVE_BEHIND_S,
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
    Some(Moment {
        at_s: at_s.max(0.0),
        focus,
    })
}

impl Sent {
    /// Send the script the sound around the moment that it does not have.
    async fn send_sound(&mut self, state: AppState, m: &Moment, el: &JsValue) {
        let key = m.focus.key;
        // Every `by`th sample, after a low-pass filter.
        let by = (key.rate / LEAST_RATE).max(1);
        let rate = f64::from(key.rate) / f64::from(by);
        if self.key != Some(key) {
            *self = Sent {
                key: Some(key),
                pieces: vec![None; PIECES],
                readings: HashMap::new(),
            };
            let name = format!("{key:?}");
            call_js(
                "oversampleLineDrawing",
                "start",
                &[el, &JsValue::from_str(&name), &JsValue::from_f64(rate)],
            );
        }
        // Where piece `p` starts, in the script's samples.
        let start = |p: u32| (f64::from(p) * PIECE_S * rate).round() as u64;
        let end = m.focus.end / u64::from(by);
        let live = m.focus.why == Why::Live;
        // The microphone's newest piece waits until it is whole.
        let there = |p: u32| {
            if live {
                start(p + 1) <= end
            } else {
                start(p) < end
            }
        };
        let missing = |p: &u32| self.pieces[*p as usize % PIECES] != Some(*p) && there(*p);
        let now = (m.at_s / PIECE_S) as u32;
        let Some(first) = (now..=now + PIECES_AHEAD)
            .chain(now.saturating_sub(PIECES_BEHIND)..now)
            .find(missing)
        else {
            return;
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
        let Some(samples) = m
            .focus
            .read(state, from, to.saturating_sub(from) as usize)
            .await
        else {
            return;
        };
        let samples = if by > 1 {
            let target = (f64::from(key.rate) / by as f64).round() as u32;
            crate::dsp::filters::decimate(&samples, key.rate, target)
        } else {
            samples
        };
        for p in pieces {
            let at = |p: u32| (start(p) - start(first) + lead) as usize;
            // The last piece of a file ends in silence.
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
    }

    /// Send the script the readings around the moment that are new or have
    /// changed.
    fn send_readings(&mut self, m: &Moment, el: &JsValue) {
        let around = moments::around(moments::moment_at(m.at_s));
        let first = *around.start();
        let mut new = false;
        let mut all = Vec::new();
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
        assert_eq!(sounds_like(&w), "Sounds like insects or a motor");
        let mut w = [0.1; DETAILS];
        w[9] = 0.12;
        assert_eq!(sounds_like(&w), "Sounds like faint outdoor noise");
        assert!(sounds_like(&[0.0; DETAILS]).starts_with("Digital silence"));
    }
}
