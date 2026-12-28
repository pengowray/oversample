//! The waveform below the spectrogram: a pane between the spectrogram and its
//! time axis, on the same time scale, with a divider that sets its height.
//! Its switch is in the View menu of Spectrogram, Flow and Resonators.
//!
//! It is the Wave view's waveform (`Waveform` with `pane`), so Waveform Mode
//! and Waveform Gain apply to both. The spectrogram gives up the pane's
//! height, so the time axis stays where it is.

use crate::components::playhead::Playhead;
use crate::components::waveform::Waveform;
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::{AppState, MainView};
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// Height of the pane, in percent of the view's height.
pub const DEFAULT_PCT: f64 = 30.0;
pub const MIN_PCT: f64 = 10.0;
pub const MAX_PCT: f64 = 75.0;

/// Whether the view shown can have the waveform below it: the views that
/// `Spectrogram` draws. The chromagram has a component and layout of its own.
pub fn offered(state: AppState) -> bool {
    matches!(
        state.viewmode.main_view().get(),
        MainView::Spectrogram | MainView::Abstract | MainView::Flow | MainView::Resonators
    )
}

/// The switch in the View menu.
#[component]
pub fn WaveBelowSwitch() -> impl IntoView {
    let state = expect_context::<AppState>();
    let on = move || state.viewmode.wave_below().get();
    view! {
        <div class="overlay-row" class:on=on>
            <button
                class="overlay-row-switch wave-below-switch"
                role="switch"
                aria-checked=move || on().to_string()
                on:click=move |ev: web_sys::MouseEvent| {
                    ev.stop_propagation();
                    let on = !state.viewmode.wave_below().get_untracked();
                    state.viewmode.wave_below().set(on);
                    settings::set_bool(keys::WAVE_BELOW, on);
                }
            >
                <span class="overlay-row-name">"Waveform below"</span>
                <span class="switch-mark"></span>
            </button>
        </div>
    }
}

/// Stores the pane's height for the next session.
pub(crate) fn save_pct(pct: f64) {
    settings::set_raw(keys::WAVE_BELOW_PCT, &format!("{pct:.1}"));
}

/// The divider and the pane, mounted in the spectrogram's container.
#[component]
pub fn WaveBelow() -> impl IntoView {
    let state = expect_context::<AppState>();
    let row_ref = NodeRef::<leptos::html::Div>::new();
    let dragging = RwSignal::new(false);
    // From the pointer down to the pane's upper edge when the drag began, so
    // the divider doesn't jump to the pointer.
    let grab = StoredValue::new(0.0f64);

    let set_pct = move |pct: f64| {
        state
            .viewmode
            .wave_below_pct()
            .set(pct.clamp(MIN_PCT, MAX_PCT));
    };
    let save = move || save_pct(state.viewmode.wave_below_pct().get_untracked());
    let on_down = move |ev: web_sys::PointerEvent| {
        if ev.button() != 0 {
            return;
        }
        ev.prevent_default();
        if let Some(el) = ev
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        {
            let _ = el.set_pointer_capture(ev.pointer_id());
        }
        if let Some(row) = row_ref.get_untracked() {
            let row: &web_sys::HtmlDivElement = row.as_ref();
            grab.set_value(row.get_bounding_client_rect().top() - f64::from(ev.client_y()));
        }
        dragging.set(true);
    };
    // The pane's lower edge stays in place, so its height is the distance
    // from there to its upper edge, which moves with the pointer.
    let on_move = move |ev: web_sys::PointerEvent| {
        if !dragging.get_untracked() {
            return;
        }
        let Some(row) = row_ref.get_untracked() else {
            return;
        };
        let row: &web_sys::HtmlDivElement = row.as_ref();
        let Some(view) = row.parent_element() else {
            return;
        };
        let view_h = view.get_bounding_client_rect().height();
        if view_h > 0.0 {
            let top = f64::from(ev.client_y()) + grab.get_value();
            let h = row.get_bounding_client_rect().bottom() - top;
            set_pct(h / view_h * 100.0);
        }
    };
    let on_end = move |_: web_sys::PointerEvent| {
        if dragging.get_untracked() {
            dragging.set(false);
            save();
        }
    };

    move || {
        state.viewmode.wave_below().get().then(|| {
            view! {
                <div
                    class="wave-below-divider"
                    class:dragging=move || dragging.get()
                    title="Drag to resize the waveform, double-click to reset"
                    on:pointerdown=on_down
                    on:pointermove=on_move
                    on:pointerup=on_end
                    on:pointercancel=on_end
                    on:dblclick=move |_| {
                        set_pct(DEFAULT_PCT);
                        save();
                    }
                ></div>
                <div
                    node_ref=row_ref
                    class="wave-below-row"
                    style:flex-basis=move || format!("{:.1}%", state.viewmode.wave_below_pct().get())
                >
                    // As wide as the kHz strip and the Bat book lane above, so
                    // the waveform starts where the spectrogram does.
                    <div class="view-bottom-corner"></div>
                    <div class="wave-below-stage">
                        <Waveform pane=true/>
                        <Playhead/>
                        <crate::components::mark_flags::MarkFlags numbers=false/>
                    </div>
                </div>
            }
        })
    }
}
