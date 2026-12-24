//! The player bar at the bottom of the dialog. It shows one of two things:
//! - while a recording loads (Load): its name and stage, the amount and a progress bar;
//! - otherwise the preview, once a row's preview button was pressed: Play or Stop, the
//!   recording's name, a strip to move the playhead along (click or drag), the
//!   position and length, and Load.
//!
//! Load stops the preview, so the two never share the bar.
//!
//! The playhead is one absolutely placed `<div>`, moved by its `left` style from an
//! animation frame loop, and the time text is set the same way. Nothing reactive
//! follows the position, so the dialog does not redraw sixty times a second (the
//! "DOM overlay pattern" in CLAUDE.md).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use crate::components::icons::Icon;

use super::load;
use super::model::Find;
use super::preview::{
    position_and_length, stop_icon, tick, Engine, PreviewMode, PreviewState, SESSION, TE_FACTOR,
};
use super::preview_download::PreviewStage;
use super::text::*;

type FrameCb = Closure<dyn FnMut()>;

/// The elements the frame loop moves, and the loop's callback and frame request.
#[derive(Default)]
struct Frames {
    playhead: Option<web_sys::HtmlElement>,
    elapsed: Option<web_sys::HtmlElement>,
    time: Option<web_sys::HtmlElement>,
    /// The strip, whose `aria-valuetext` gets the time text.
    strip: Option<web_sys::HtmlElement>,
    /// The last time text set, so the text node changes only once a second.
    time_text: String,
    cb: Option<Rc<RefCell<Option<FrameCb>>>>,
    request: Option<i32>,
}

thread_local! {
    static FRAMES: RefCell<Frames> = RefCell::new(Frames::default());
}

/// "3s / 12s": the position and the length, as the Length column writes lengths.
/// "3s" alone while the length is unknown. A sound under 1 s has tenths
/// ("0.2s / 0.4s"), as most of Batsune's sequences do.
fn time_text(pos: f64, len: f64) -> String {
    if len > 0.0 && len < 1.0 {
        let tenths = |s: f64| crate::format_time::format_duration(s, 1);
        // Down, so that the position stays under the length until the end.
        let at = (pos.max(0.0) * 10.0).floor() / 10.0;
        return format!("{} / {}", tenths(at), tenths(len));
    }
    let at = crate::format_time::format_duration(pos.max(0.0).floor(), 0);
    if len > 0.0 {
        let total = crate::format_time::format_duration(len.round(), 0);
        format!("{at} / {total}")
    } else {
        at
    }
}

/// Moves the playhead and the elapsed part of the strip, and sets the time text.
fn draw_position() {
    let (pos, len) = position_and_length();
    let frac = if len > 0.0 {
        (pos / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    FRAMES.with(|f| {
        let mut f = f.borrow_mut();
        let left = format!("{:.3}%", frac * 100.0);
        if let Some(el) = &f.playhead {
            let _ = el.style().set_property("left", &left);
        }
        if let Some(el) = &f.elapsed {
            let _ = el.style().set_property("width", &left);
        }
        let text = time_text(pos, len);
        if text != f.time_text {
            if let Some(el) = &f.time {
                el.set_text_content(Some(&text));
            }
            if let Some(el) = &f.strip {
                let _ = el.set_attribute("aria-valuetext", &text);
            }
            f.time_text = text;
        }
    });
}

fn request_frame(cb: &FrameCb) -> Option<i32> {
    web_sys::window()?
        .request_animation_frame(cb.as_ref().unchecked_ref())
        .ok()
}

/// Starts the frame loop, which runs until [`stop_frames`]. The callback holds only a
/// weak reference to itself, so dropping [`Frames::cb`] ends it.
fn start_frames() {
    if FRAMES.with(|f| f.borrow().cb.is_some()) {
        return;
    }
    let slot: Rc<RefCell<Option<FrameCb>>> = Rc::new(RefCell::new(None));
    let weak: Weak<RefCell<Option<FrameCb>>> = Rc::downgrade(&slot);
    *slot.borrow_mut() = Some(Closure::new(move || {
        let Some(slot) = weak.upgrade() else {
            return;
        };
        tick();
        draw_position();
        let id = slot.borrow().as_ref().and_then(request_frame);
        FRAMES.with(|f| f.borrow_mut().request = id);
    }));
    let id = slot.borrow().as_ref().and_then(request_frame);
    FRAMES.with(|f| {
        let mut f = f.borrow_mut();
        f.request = id;
        f.cb = Some(slot);
    });
}

fn stop_frames() {
    let (request, cb) = FRAMES.with(|f| {
        let mut f = f.borrow_mut();
        f.playhead = None;
        f.elapsed = None;
        f.time = None;
        f.strip = None;
        f.time_text.clear();
        (f.request.take(), f.cb.take())
    });
    if let (Some(id), Some(w)) = (request, web_sys::window()) {
        let _ = w.cancel_animation_frame(id);
    }
    drop(cb);
}

/// The fraction of the strip's width at the pointer, 0 to 1.
fn pointer_fraction(ev: &web_sys::PointerEvent) -> Option<f64> {
    let el: web_sys::Element = ev.current_target()?.dyn_into().ok()?;
    let rect = el.get_bounding_client_rect();
    (rect.width() > 0.0)
        .then(|| ((ev.client_x() as f64 - rect.left()) / rect.width()).clamp(0.0, 1.0))
}

/// The strip: a timeline the playhead moves along. A click moves the playhead there;
/// a drag moves only the line until the pointer is let go.
fn strip(f: Find) -> impl IntoView {
    let playhead = NodeRef::<html::Div>::new();
    let elapsed = NodeRef::<html::Div>::new();
    let strip_el = NodeRef::<html::Div>::new();
    let canvas = NodeRef::<html::Canvas>::new();
    Effect::new(move |_| {
        if let (Some(p), Some(e), Some(s)) = (playhead.get(), elapsed.get(), strip_el.get()) {
            FRAMES.with(|fr| {
                let mut fr = fr.borrow_mut();
                fr.playhead = Some(p.into());
                fr.elapsed = Some(e.into());
                fr.strip = Some(s.into());
                fr.time_text.clear();
            });
            draw_position();
        }
    });
    // A downloaded preview's spectrogram, drawn once at its own size; the page
    // scales it to the strip.
    let image = f.preview_image;
    let has_image = Memo::new(move |_| image.with(Option::is_some));
    Effect::new(move |_| {
        let Some(c) = canvas.get() else {
            return;
        };
        image.with(|img| {
            let Some(img) = img else {
                return;
            };
            c.set_width(img.width);
            c.set_height(img.height);
            let ctx = c
                .get_context("2d")
                .ok()
                .flatten()
                .and_then(|x| x.dyn_into::<web_sys::CanvasRenderingContext2d>().ok());
            if let (Some(ctx), Ok(data)) = (
                ctx,
                web_sys::ImageData::new_with_u8_clamped_array_and_sh(
                    wasm_bindgen::Clamped(&img.pixels[..]),
                    img.width,
                    img.height,
                ),
            ) {
                let _ = ctx.put_image_data(&data, 0.0, 0.0);
            }
        });
    });
    let drag_to = |frac: f64| {
        let (_, len) = position_and_length();
        SESSION.with(|s| s.borrow_mut().drag = Some(frac * len));
        draw_position();
    };
    let on_down = move |ev: web_sys::PointerEvent| {
        if ev.button() != 0 {
            return;
        }
        if let Some(el) = ev
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        {
            let _ = el.set_pointer_capture(ev.pointer_id());
        }
        if let Some(frac) = pointer_fraction(&ev) {
            drag_to(frac);
        }
    };
    let on_move = move |ev: web_sys::PointerEvent| {
        if SESSION.with(|s| s.borrow().drag.is_none()) {
            return;
        }
        if let Some(frac) = pointer_fraction(&ev) {
            drag_to(frac);
        }
    };
    let on_up = move |_: web_sys::PointerEvent| {
        if let Some(secs) = SESSION.with(|s| s.borrow_mut().drag.take()) {
            f.seek_preview(secs);
        }
    };
    let on_cancel = move |_: web_sys::PointerEvent| {
        SESSION.with(|s| s.borrow_mut().drag = None);
    };
    // Arrow keys move the playhead 5 s; Home and End go to the ends.
    let on_key = move |ev: web_sys::KeyboardEvent| {
        let (pos, len) = position_and_length();
        let to = match ev.key().as_str() {
            "ArrowLeft" | "ArrowDown" => pos - 5.0,
            "ArrowRight" | "ArrowUp" => pos + 5.0,
            "Home" => 0.0,
            "End" => len,
            _ => return,
        };
        ev.prevent_default();
        f.seek_preview(if len > 0.0 {
            to.clamp(0.0, len)
        } else {
            to.max(0.0)
        });
    };
    view! {
        <div
            class="find-strip"
            class:with-image=move || has_image.get()
            node_ref=strip_el
            role="slider"
            tabindex="0"
            aria-label=STRIP_LABEL
            aria-valuemin="0"
            on:pointerdown=on_down
            on:pointermove=on_move
            on:pointerup=on_up
            on:pointercancel=on_cancel
            on:keydown=on_key
        >
            <canvas class="find-strip-image" node_ref=canvas aria-hidden="true"></canvas>
            <div class="find-strip-track">
                <div class="find-strip-elapsed" node_ref=elapsed></div>
            </div>
            <div class="find-playhead" node_ref=playhead></div>
        </div>
    }
}

/// "8", "10.5": a factor as the mode labels write it.
fn factor_text(f: f64) -> String {
    if f.fract().abs() < 1e-9 {
        format!("{}", f as i64)
    } else {
        format!("{:.1}", f)
    }
}

/// A mode button's label: "1:1", "Pitch shift ÷16", "Time expansion ×8".
pub(super) fn mode_label(mode: PreviewMode, ps_factor: f64) -> String {
    match mode {
        PreviewMode::Normal => MODE_NORMAL.to_string(),
        PreviewMode::PitchShift => fill(MODE_PS, &[("factor", &factor_text(ps_factor))]),
        PreviewMode::TimeExpansion => fill(MODE_TE, &[("factor", &factor_text(TE_FACTOR))]),
    }
}

fn mode_tip(mode: PreviewMode) -> &'static str {
    match mode {
        PreviewMode::Normal => MODE_NORMAL_TIP,
        PreviewMode::PitchShift => MODE_PS_TIP,
        PreviewMode::TimeExpansion => MODE_TE_TIP,
    }
}

/// The mode buttons of a downloaded preview: 1:1, pitch shift, time expansion.
fn mode_buttons(f: Find) -> impl IntoView {
    let preview = f.preview;
    let current = Memo::new(move |_| preview.with(|p| p.as_ref().map(|p| (p.mode, p.ps_factor))));
    view! {
        <div class="find-player-modes" role="radiogroup" aria-label=MODE_GROUP_LABEL>
            {PreviewMode::ALL
                .into_iter()
                .map(|m| {
                    let on = move || current.get().is_some_and(|(c, _)| c == m);
                    view! {
                        <button
                            class="find-player-mode"
                            class:active=on
                            role="radio"
                            aria-checked=move || if on() { "true" } else { "false" }
                            title=mode_tip(m)
                            data-mode=m.key()
                            on:click=move |_| f.set_preview_mode(m)
                        >
                            {move || current.get().map(|(_, ps)| mode_label(m, ps))}
                        </button>
                    }
                })
                .collect::<Vec<_>>()}
        </div>
    }
}

/// In the strip's place while a downloaded preview gets ready, or when it is too long
/// to preview: what is happening, with the download's amount and bar.
fn strip_note(f: Find) -> impl IntoView {
    let stage = f.preview_stage;
    let state = Memo::new(move |_| f.preview.with(|p| p.as_ref().map(|p| p.state)));
    let percent = Memo::new(move |_| match stage.get() {
        Some(PreviewStage::Downloading(p)) => p.percent(),
        _ => None,
    });
    move || {
        if state.get() == Some(PreviewState::TooLong) {
            return Some(view! { <div class="find-player-note">{TOO_LONG}</div> }.into_any());
        }
        let s = stage.get()?;
        Some(match s {
            PreviewStage::Downloading(p) => view! {
                <div class="find-player-note">
                    <span role="status">{DOWNLOADING_WHOLE}</span>
                    <span class="find-load-amount">{amount_text(p)}</span>
                    <div
                        class="export-progress-bar find-load-bar"
                        class:indeterminate=move || percent.get().is_none()
                        role="progressbar"
                        aria-valuemin="0"
                        aria-valuemax="100"
                        aria-valuenow=move || percent.get().map(|p| p.to_string())
                    >
                        <div
                            class="export-progress-fill"
                            style:width=move || percent.get().map(|p| format!("{p}%"))
                        ></div>
                    </div>
                </div>
            }
            .into_any(),
            PreviewStage::Making => view! {
                <div class="find-player-note">
                    <span role="status">{MAKING_SOUND}</span>
                    <div
                        class="export-progress-bar find-load-bar indeterminate"
                        role="progressbar"
                        aria-valuemin="0"
                        aria-valuemax="100"
                    >
                        <div class="export-progress-fill"></div>
                    </div>
                </div>
            }
            .into_any(),
            PreviewStage::Decoding => view! {
                <div class="find-player-note"><span role="status">{DECODING}</span></div>
            }
            .into_any(),
        })
    }
}

/// The preview half of the bar.
fn preview_player(f: Find) -> impl IntoView {
    let preview = f.preview;
    let state = Memo::new(move |_| preview.with(|p| p.as_ref().map(|p| p.state)));
    let engine = Memo::new(move |_| preview.with(|p| p.as_ref().map(|p| p.engine)));
    let mode = Memo::new(move |_| preview.with(|p| p.as_ref().map(|p| p.mode)));
    let modes = Memo::new(move |_| preview.with(|p| p.as_ref().is_some_and(|p| p.modes)));
    let name = Memo::new(move |_| preview.with(|p| p.as_ref().map(|p| p.name.clone())));
    let noted = Memo::new(move |_| {
        f.preview_stage.with(Option::is_some) || state.get() == Some(PreviewState::TooLong)
    });
    let time = NodeRef::<html::Span>::new();
    Effect::new(move |_| {
        if let Some(t) = time.get() {
            FRAMES.with(|fr| {
                let mut fr = fr.borrow_mut();
                fr.time = Some(t.into());
                fr.time_text.clear();
            });
        }
    });
    let busy = move || {
        matches!(
            state.get(),
            Some(PreviewState::Loading | PreviewState::Playing)
        )
    };
    let label = move || if busy() { PREVIEW_STOP } else { PREVIEW_PLAY };
    let load = move |_| {
        if let Some(item) = preview.with_untracked(|p| p.as_ref().map(|p| p.item.clone())) {
            f.start_load(item.id.clone(), item);
        }
    };
    view! {
        <div
            class="find-player"
            data-engine=move || engine.get().map(Engine::key)
            data-mode=move || mode.get().map(PreviewMode::key)
            data-state=move || state.get().map(PreviewState::key)
        >
            <button
                class="xc-btn find-player-play"
                class:loading=move || state.get() == Some(PreviewState::Loading)
                aria-label=label
                title=label
                disabled=move || state.get() == Some(PreviewState::TooLong)
                on:click=move |_| f.toggle_current()
            >
                {move || match state.get() {
                    Some(PreviewState::Loading) => view! {
                        <span class="find-spinner" aria-hidden="true"></span>
                        {stop_icon()}
                    }
                    .into_any(),
                    Some(PreviewState::Playing) => stop_icon().into_any(),
                    _ => view! { <Icon kind=Icon::Play /> }.into_any(),
                }}
            </button>
            <span class="find-player-name" title=move || name.get()>{move || name.get()}</span>
            {move || (modes.get() && state.get() != Some(PreviewState::TooLong))
                .then(|| mode_buttons(f))}
            {move || if noted.get() {
                strip_note(f).into_any()
            } else {
                view! {
                    {strip(f)}
                    <span class="find-player-time" node_ref=time></span>
                }
                .into_any()
            }}
            <button
                class="xc-btn xc-btn-small find-rec-load find-player-load"
                disabled=move || f.loading.get().is_some()
                on:click=load
            >
                {LOAD}
            </button>
        </div>
    }
}

/// While a recording loads (Load): the name and stage, the amount, and a bar (moving
/// back and forth while the size is unknown). In the bar, so it stays in view when
/// the row scrolls away or the phone shows the other pane.
fn load_status(f: Find) -> impl IntoView {
    let status = f.load_status;
    let percent = Memo::new(move |_| {
        status.with(|s| match s.as_ref().map(|s| s.stage) {
            Some(load::LoadStage::Downloading(p)) => p.percent(),
            Some(load::LoadStage::Opening) => Some(100),
            _ => None,
        })
    });
    view! {
        <div class="find-load-status">
            // The live region gets the stage only: the amount changes too often to
            // be read out.
            <span class="find-load-text" role="status">
                {move || status.with(|s| s.as_ref().map(status_head))}
            </span>
            <span class="find-load-amount">
                {move || status.with(|s| s.as_ref().and_then(status_amount))}
            </span>
            <div
                class="export-progress-bar find-load-bar"
                class:indeterminate=move || percent.get().is_none()
                role="progressbar"
                aria-valuemin="0"
                aria-valuemax="100"
                aria-valuenow=move || percent.get().map(|p| p.to_string())
            >
                <div
                    class="export-progress-fill"
                    style:width=move || percent.get().map(|p| format!("{p}%"))
                ></div>
            </div>
        </div>
    }
}

/// Space plays or stops the preview while the dialog is open, unless a text box, a
/// menu, a button or a link has the focus: those keep their own use of Space. It
/// does nothing while the location map or a synthesizer's options are open over the
/// dialog.
fn on_space(f: Find, ev: &web_sys::KeyboardEvent) {
    if ev.key() != " " || ev.ctrl_key() || ev.alt_key() || ev.meta_key() {
        return;
    }
    if f.map_open.get_untracked() || f.synth_options.with_untracked(Option::is_some) {
        return;
    }
    if let Some(el) = ev
        .target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
    {
        if matches!(
            el.tag_name().as_str(),
            "INPUT" | "SELECT" | "TEXTAREA" | "BUTTON" | "A"
        ) || el.is_content_editable()
        {
            return;
        }
    }
    ev.prevent_default();
    f.toggle_current();
}

/// The bar, shown while a recording loads or a preview is in it.
pub(super) fn player_bar(f: Find) -> impl IntoView {
    start_frames();
    SESSION.with(|s| {
        s.borrow_mut().on_stopped = Some(Rc::new(move |_at_end| {
            f.set_preview_state(PreviewState::Stopped);
        }))
    });
    let key = Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
        on_space(f, &ev)
    });
    if let Some(w) = web_sys::window() {
        let _ = w.add_event_listener_with_callback("keydown", key.as_ref().unchecked_ref());
    }
    let key = send_wrapper::SendWrapper::new(key);
    on_cleanup(move || {
        if let Some(w) = web_sys::window() {
            let _ = w.remove_event_listener_with_callback("keydown", key.as_ref().unchecked_ref());
        }
        stop_frames();
    });
    let loading = Memo::new(move |_| f.load_status.with(Option::is_some));
    let previewing = Memo::new(move |_| f.preview.with(Option::is_some));
    move || {
        if loading.get() {
            Some(load_status(f).into_any())
        } else if previewing.get() {
            Some(preview_player(f).into_any())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_and_length_text() {
        assert_eq!(time_text(3.7, 12.0), "3s / 12s");
        assert_eq!(time_text(65.0, 400.0), "1m05s / 6m40s");
        assert_eq!(time_text(2.0, 0.0), "2s");
        assert_eq!(time_text(0.29, 0.37), "0.2s / 0.4s");
    }
}
