// The View bar's 3D switch, with Tilt and Height in its menu.

use crate::components::layer_panel::toggle_panel;
use crate::components::switch_button::SwitchButton;
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel};
use crate::view_3d;
use leptos::prelude::*;

/// One slider of the menu. A double-click sets the default value.
#[component]
fn Slider(
    label: &'static str,
    #[prop(into)] value: Signal<f64>,
    set: Callback<f64>,
    min: f64,
    max: f64,
    default: f64,
    unit: &'static str,
) -> impl IntoView {
    view! {
        <div class="dsp-custom-slider-row">
            <span class="dsp-slider-label">{label}</span>
            <input
                type="range"
                class="setting-range"
                aria-label=label
                min=min
                max=max
                step="1"
                prop:value=move || value.get().to_string()
                on:input=move |ev| {
                    if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                        set.run(v);
                    }
                }
                on:dblclick=move |_| set.run(default)
            />
            <span class="view-3d-value">{move || format!("{:.0}{unit}", value.get())}</span>
        </div>
    }
}

#[component]
pub fn View3dButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_open =
        Signal::derive(move || state.panels.layer_panel_open().get() == Some(LayerPanel::View3d));
    let disabled = Signal::derive(move || state.no_recording_open() || !view_3d::available(state));
    let on = Signal::derive(move || view_3d::shown(state));
    let toggle = Callback::new(move |()| {
        let on = !state.spect.view_3d().get_untracked();
        state.spect.view_3d().set(on);
        settings::set_bool(keys::VIEW_3D, on);
    });
    let toggle_menu = Callback::new(move |()| toggle_panel(&state, LayerPanel::View3d));
    let set_tilt = Callback::new(move |v: f64| {
        state.spect.tilt_3d().set(v);
        view_3d::save_tilt(state);
    });
    let set_height = Callback::new(move |v: f64| {
        state.spect.height_3d().set(v);
        settings::set_raw(keys::HEIGHT_3D, &v.to_string());
    });

    view! {
        <SwitchButton
            name="3D"
            class="view-3d-switch"
            on=on
            toggle=toggle
            value=Signal::derive(move || format!("Tilt {:.0}\u{b0}", state.spect.tilt_3d().get()))
            is_open=is_open
            toggle_menu=toggle_menu
            disabled=disabled
            off_reason=Signal::derive(move || {
                if state.no_recording_open() {
                    crate::components::off_reason::NO_RECORDING
                } else if view_3d::view_has_3d(state) {
                    "3D isn't available while recordings are shown one above the other."
                } else {
                    "3D is available in the Spectrogram and Resonators views."
                }
            })
            width="72px"
            switch_title="3D spectrogram: louder sounds are higher. Shift+drag up or down to tilt it."
            menu_title="3D settings"
            panel_style="width: min(260px, calc(100vw - 16px));"
        >
            <div class="layer-panel-title">"3D spectrogram"</div>
            <Slider
                label="Tilt"
                value=Signal::derive(move || state.spect.tilt_3d().get())
                set=set_tilt
                min=view_3d::MIN_TILT_DEG
                max=view_3d::MAX_TILT_DEG
                default=view_3d::DEFAULT_TILT_DEG
                unit="\u{b0}"
            />
            <Slider
                label="Height"
                value=Signal::derive(move || state.spect.height_3d().get())
                set=set_height
                min=view_3d::MIN_HEIGHT_PCT
                max=view_3d::MAX_HEIGHT_PCT
                default=view_3d::DEFAULT_HEIGHT_PCT
                unit="%"
            />
        </SwitchButton>
    }
}
