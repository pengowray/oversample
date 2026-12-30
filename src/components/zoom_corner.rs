// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! The zoom corner: the square under the kHz strip, beside the time strip.
//! Its left half zooms the kHz scale and its right half zooms time. A drag or
//! the mouse wheel on a half zooms around the middle of the view; a click
//! opens a slider for that zoom. Also the "Full range" button that shows
//! over the spectrogram while its kHz scale is zoomed in.

use crate::components::icons::Icon;
use crate::components::layer_panel::{layer_opt_class, toggle_panel};
use crate::components::popup::{Align, PopupPanel, Side};
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel};
use crate::view_zoom::{self, TimeView, FREQ_WHEEL_STEP, MIN_FREQ_SPAN, TIME_WHEEL_STEP};
use crate::viewport::{MAX_ZOOM, MIN_ZOOM};
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// A press that moves less than this many px is a click.
const CLICK_SLOP_PX: f64 = 4.0;
/// A drag of this many px doubles or halves the zoom.
const PX_PER_DOUBLING: f64 = 100.0;
/// Steps of the sliders, from one end of the zoom range to the other. 200
/// makes an arrow key step about 2% on the kHz slider and 7% on the time one.
const SLIDER_STEPS: f64 = 200.0;

const KHZ_TIP: &str = "Zoom kHz (drag, wheel or click; double-click to reset)";
const TIME_TIP: &str = "Zoom time (drag, wheel or click; double-click to reset)";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Freq,
    Time,
}

/// The view at the start of a press on a half.
#[derive(Clone, Copy)]
struct Press {
    x: f64,
    y: f64,
    moved: bool,
    /// kHz: the range shown, `(lo, hi)`.
    freq: Option<(f64, f64)>,
    time: Option<TimeView>,
}

/// The corner square. `khz`: the view has a frequency scale, so the corner
/// has the kHz half. Without it the left half is empty, and the time half
/// stays on the right as in the other views.
#[component]
pub fn ZoomCorner(#[prop(default = true)] khz: bool) -> impl IntoView {
    view! {
        <div class="view-bottom-corner zoom-corner">
            {if khz {
                view! { <ZoomHalf axis=Axis::Freq/> }.into_any()
            } else {
                view! { <div class="zoom-half-empty"></div> }.into_any()
            }}
            <ZoomHalf axis=Axis::Time/>
        </div>
    }
}

#[component]
fn ZoomHalf(axis: Axis) -> impl IntoView {
    let state = expect_context::<AppState>();
    let popup_anchor = NodeRef::<leptos::html::Div>::new();
    let slider_ref = NodeRef::<leptos::html::Input>::new();
    let panel = match axis {
        Axis::Freq => LayerPanel::ZoomFreq,
        Axis::Time => LayerPanel::ZoomTime,
    };
    let is_open = Signal::derive(move || state.panels.layer_panel_open().get() == Some(panel));
    let press: StoredValue<Option<Press>> = StoredValue::new(None);
    // Set when a press ended as a drag, so the click after it opens nothing.
    let dragged = StoredValue::new(false);

    let on_pointerdown = move |ev: web_sys::PointerEvent| {
        if ev.button() != 0 {
            return;
        }
        ev.prevent_default();
        dragged.set_value(false);
        if let Some(t) = ev.current_target() {
            if let Ok(el) = t.dyn_into::<web_sys::Element>() {
                let _ = el.set_pointer_capture(ev.pointer_id());
            }
        }
        press.set_value(Some(Press {
            x: ev.client_x() as f64,
            y: ev.client_y() as f64,
            moved: false,
            freq: view_zoom::freq_view(state).map(|(lo, hi, _)| (lo, hi)),
            time: view_zoom::time_view(state),
        }));
    };
    let on_pointermove = move |ev: web_sys::PointerEvent| {
        let Some(mut p) = press.get_value() else {
            return;
        };
        let dx = ev.client_x() as f64 - p.x;
        let dy = ev.client_y() as f64 - p.y;
        if !p.moved {
            if dx.abs().max(dy.abs()) <= CLICK_SLOP_PX {
                return;
            }
            p.moved = true;
            press.set_value(Some(p));
        }
        match axis {
            // Up shows a narrower range: zoom in.
            Axis::Freq => {
                if let Some((lo, hi)) = p.freq {
                    let span = (hi - lo) * (dy / PX_PER_DOUBLING).exp2();
                    view_zoom::corner_set_freq_span(state, lo, hi, span);
                }
            }
            // Right zooms in.
            Axis::Time => {
                if let Some(tv) = p.time {
                    let zoom = tv.zoom * (dx / PX_PER_DOUBLING).exp2();
                    view_zoom::corner_set_time_zoom(state, tv, zoom);
                }
            }
        }
    };
    let on_pointerup = move |_: web_sys::PointerEvent| {
        if press.get_value().is_some_and(|p| p.moved) {
            dragged.set_value(true);
        }
        press.set_value(None);
    };
    let on_click = move |ev: web_sys::MouseEvent| {
        // Clicks in the main area close its menus (MainArea's on_main_click).
        ev.stop_propagation();
        if dragged.get_value() {
            dragged.set_value(false);
            return;
        }
        toggle_panel(&state, panel);
    };
    // A double-click shows the whole kHz range or the whole recording. Its
    // two clicks have opened and closed the slider, or closed and opened it.
    let on_dblclick = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        if state.panels.layer_panel_open().get_untracked() == Some(panel) {
            state.panels.layer_panel_open().set(None);
        }
        match axis {
            Axis::Freq => view_zoom::show_full_freq(state),
            Axis::Time => view_zoom::show_whole_recording(state),
        }
    };
    let on_wheel = move |ev: web_sys::WheelEvent| {
        ev.prevent_default();
        let d = ev.delta_y();
        if d == 0.0 {
            return;
        }
        // Wheel up zooms in.
        match axis {
            Axis::Freq => view_zoom::corner_zoom_freq_by(
                state,
                if d > 0.0 {
                    FREQ_WHEEL_STEP
                } else {
                    1.0 / FREQ_WHEEL_STEP
                },
            ),
            Axis::Time => view_zoom::corner_zoom_time_by(
                state,
                if d > 0.0 {
                    1.0 / TIME_WHEEL_STEP
                } else {
                    TIME_WHEEL_STEP
                },
            ),
        }
    };

    // The slider takes the keyboard when it opens. The popup is placed a
    // frame after it is made, and a hidden slider can't take focus.
    Effect::new(move |_| {
        if !is_open.get() {
            return;
        }
        leptos::task::spawn_local(async move {
            crate::web_util::sleep_ms(50).await;
            if let Some(Some(el)) = slider_ref.try_get_untracked() {
                let _ = el.focus();
            }
        });
    });

    let (class, tip, label, icon) = match axis {
        Axis::Freq => (
            "zoom-half zoom-half-khz",
            KHZ_TIP,
            "Zoom kHz",
            Icon::ArrowsVertical,
        ),
        Axis::Time => (
            "zoom-half zoom-half-time",
            TIME_TIP,
            "Zoom time",
            Icon::ArrowsHorizontal,
        ),
    };

    view! {
        <div class=class>
            <button
                class="zoom-half-btn"
                class:open=move || is_open.get()
                title=tip
                aria-label=label
                aria-expanded=move || if is_open.get() { "true" } else { "false" }
                // The slider is placed at another element, so `PopupPanel` marks that one: this
                // button's press is not one outside the menu (`press_outside_closes`).
                data-menu-open=move || is_open.get().then_some("")
                on:pointerdown=on_pointerdown
                on:pointermove=on_pointermove
                on:pointerup=on_pointerup
                on:pointercancel=on_pointerup
                on:click=on_click
                on:dblclick=on_dblclick
                on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
                on:wheel=on_wheel
            >
                <Icon kind=icon/>
            </button>
            // The sliders open from the corner's right edge, over the
            // spectrogram, so they leave the kHz strip in view.
            <div class="zoom-popup-anchor" node_ref=popup_anchor></div>
            <PopupPanel
                is_open=is_open
                anchor=popup_anchor
                preferred_side=Side::Above
                preferred_align=Align::Start
                class="layer-panel zoom-popup"
            >
                {match axis {
                    Axis::Freq => view! { <FreqPopup slider_ref=slider_ref/> }.into_any(),
                    Axis::Time => view! { <TimePopup slider_ref=slider_ref/> }.into_any(),
                }}
            </PopupPanel>
        </div>
    }
}

/// The view's kHz range as a slider position: 0 shows the whole range, the
/// top of the slider shows [`MIN_FREQ_SPAN`]. On a log scale.
fn freq_slider_value(span: f64, ceiling: f64) -> f64 {
    let min = MIN_FREQ_SPAN.min(ceiling);
    if ceiling <= min {
        return 0.0;
    }
    (SLIDER_STEPS * (span / ceiling).ln() / (min / ceiling).ln()).clamp(0.0, SLIDER_STEPS)
}

fn freq_slider_span(value: f64, ceiling: f64) -> f64 {
    let min = MIN_FREQ_SPAN.min(ceiling);
    ceiling * (min / ceiling).powf(value / SLIDER_STEPS)
}

/// The time zoom as a slider position, on a log scale from the widest view
/// (0) to the closest (the slider's right end).
fn time_slider_value(zoom: f64) -> f64 {
    (SLIDER_STEPS * (zoom / MIN_ZOOM).ln() / (MAX_ZOOM / MIN_ZOOM).ln()).clamp(0.0, SLIDER_STEPS)
}

fn time_slider_zoom(value: f64) -> f64 {
    MIN_ZOOM * (MAX_ZOOM / MIN_ZOOM).powf(value / SLIDER_STEPS)
}

/// The view's width in time: "35 ms", "2.50 s", "4 min 10 s". With a space
/// before each unit, as the app writes lengths of time.
fn span_text(secs: f64) -> String {
    if secs < 0.01 {
        format!("{:.1}\u{a0}ms", secs * 1000.0)
    } else if secs < 1.0 {
        format!("{:.0}\u{a0}ms", secs * 1000.0)
    } else if secs < 10.0 {
        format!("{:.2}\u{a0}s", secs)
    } else if secs < 90.0 {
        format!("{:.1}\u{a0}s", secs)
    } else {
        let whole = secs.round() as u64;
        format!("{}\u{a0}min {}\u{a0}s", whole / 60, whole % 60)
    }
}

/// The top of the recording's frequency range, tracked, as the kHz strip
/// shows it, or None with nothing open.
fn whole_top(state: AppState) -> Option<f64> {
    if state.no_recording_open() && !state.live_view_shown() {
        return None;
    }
    // The live view has no file to take the rate from.
    let top = if state.live_view_shown() {
        crate::canvas::live_waterfall::max_freq()
    } else {
        crate::components::gutter::strip_whole_top(state)
    };
    (top > 0.0).then_some(top)
}

/// The view's kHz range, tracked: `(lo, hi, top)`.
pub(crate) fn shown_freq(state: AppState) -> Option<(f64, f64, f64)> {
    let top = whole_top(state)?;
    let hi = state.view.max_display_freq().get().unwrap_or(top).min(top);
    let lo = state.view.min_display_freq().get().unwrap_or(0.0).max(0.0);
    (hi > lo).then_some((lo, hi, top))
}

/// "Show 0 to 96 kHz"
fn full_range_tip(top: f64) -> String {
    format!(
        "Show 0 to {}",
        crate::format_units::khz(top.round() as i64, 3)
    )
}

#[component]
fn FreqPopup(slider_ref: NodeRef<leptos::html::Input>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let shown = Memo::new(move |_| shown_freq(state));
    let full = Memo::new(move |_| {
        shown
            .get()
            .is_none_or(|(lo, hi, top)| !crate::canvas::gutter_renderer::is_zoomed(lo, hi, top))
    });
    let on_input = move |ev: web_sys::Event| {
        let value: f64 = event_target_value(&ev).parse().unwrap_or(0.0);
        if let Some((lo, hi, top)) = shown.get_untracked() {
            view_zoom::corner_set_freq_span(state, lo, hi, freq_slider_span(value, top));
        }
    };
    let range_text = move || {
        shown.get().map_or_else(String::new, |(lo, hi, _)| {
            crate::format_units::khz_range(lo.round() as i64, hi.round() as i64, 1)
        })
    };
    view! {
        // The title is in capitals; the unit keeps its own case.
        <div class="layer-panel-title">"Zoom "<span class="unit">"kHz"</span></div>
        <div class="zoom-popup-freq">
            <input
                type="range"
                class="zoom-slider-vertical"
                node_ref=slider_ref
                min="0"
                max=SLIDER_STEPS
                step="1"
                aria-label="Zoom kHz"
                aria-valuetext=range_text
                prop:value=move || {
                    shown.get().map_or(0.0, |(lo, hi, top)| freq_slider_value(hi - lo, top)).to_string()
                }
                on:input=on_input
            />
            <div class="zoom-popup-side">
                <span class="zoom-popup-value">"Showing " {range_text}</span>
                <button
                    class=move || format!("{} zoom-popup-btn", layer_opt_class(full.get()))
                    title=move || shown.get().map(|(_, _, top)| full_range_tip(top))
                    on:click=move |_| view_zoom::show_full_freq(state)
                >
                    "Full range"
                </button>
            </div>
        </div>
    }
}

#[component]
fn TimePopup(slider_ref: NodeRef<leptos::html::Input>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let zoom = move || state.view.zoom_level().get();
    let visible = move || {
        let canvas_w = state.viewmode.spectrogram_canvas_width().get();
        let _ = zoom();
        view_zoom::time_view(state)
            .map(|tv| crate::viewport::visible_time(canvas_w, tv.zoom, tv.time_res))
    };
    let on_input = move |ev: web_sys::Event| {
        let value: f64 = event_target_value(&ev).parse().unwrap_or(0.0);
        if let Some(tv) = view_zoom::time_view(state) {
            view_zoom::corner_set_time_zoom(state, tv, time_slider_zoom(value));
        }
    };
    let span = move || visible().map_or_else(String::new, |s| format!("Showing {}", span_text(s)));
    view! {
        <div class="layer-panel-title">"Zoom time"</div>
        <div class="layer-panel-slider-row zoom-popup-time">
            <input
                type="range"
                node_ref=slider_ref
                min="0"
                max=SLIDER_STEPS
                step="1"
                aria-label="Zoom time"
                aria-valuetext=span
                prop:value=move || time_slider_value(zoom()).to_string()
                on:input=on_input
            />
        </div>
        <div class="zoom-popup-value zoom-popup-time-value">{span}</div>
        {move || (!state.live_view_shown()).then(|| view! {
            <button
                class="layer-panel-opt zoom-popup-btn"
                title="Fit the whole recording in the view"
                on:click=move |_| view_zoom::show_whole_recording(state)
            >
                "Whole recording"
            </button>
        })}
    }
}

/// "Full range" over the top-left of the spectrogram while its kHz scale is
/// zoomed in. A press shows the whole range.
#[component]
pub fn FullRangeButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    // The same rule as the kHz strip's overview bar, so the two show together.
    let zoomed_top = Memo::new(move |_| {
        let (lo, hi, top) = shown_freq(state)?;
        let heard_picture = crate::heard_axis::heard_axis(&state)
            .is_some_and(|h| h.picture == crate::heard_axis::Picture::Shifted);
        (!heard_picture && crate::canvas::gutter_renderer::is_zoomed(lo, hi, top)).then_some(top)
    });
    move || {
        zoomed_top.get().map(|top| {
            view! {
                <button
                    class="full-range-btn"
                    title=full_range_tip(top)
                    on:click=move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        view_zoom::show_full_freq(state);
                    }
                    on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
                    on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
                >
                    "Full range"
                </button>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliders_go_both_ways() {
        for v in [0.0, 50.0, 199.0, SLIDER_STEPS] {
            assert!((freq_slider_value(freq_slider_span(v, 96_000.0), 96_000.0) - v).abs() < 1e-6);
            assert!((time_slider_value(time_slider_zoom(v)) - v).abs() < 1e-6);
        }
        assert_eq!(freq_slider_span(0.0, 96_000.0), 96_000.0);
        assert!((freq_slider_span(SLIDER_STEPS, 96_000.0) - 500.0).abs() < 1e-6);
    }

    #[test]
    fn span_texts() {
        assert_eq!(span_text(0.0042), "4.2\u{a0}ms");
        assert_eq!(span_text(0.35), "350\u{a0}ms");
        assert_eq!(span_text(2.5), "2.50\u{a0}s");
        assert_eq!(span_text(42.0), "42.0\u{a0}s");
        assert_eq!(span_text(250.0), "4\u{a0}min 10\u{a0}s");
    }
}
