// The View bar's 3D switch, with Tilt, Spin, Height, See-through and Front
// opacity in its menu.

use crate::components::layer_panel::toggle_panel;
use crate::components::switch_button::SwitchButton;
use crate::format_units::khz_range;
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel};
use crate::view_3d::{self, Spin};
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
    /// The value as text.
    #[prop(into)]
    text: Signal<String>,
    #[prop(optional)] title: &'static str,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <div class="dsp-custom-slider-row" title=title>
            <span class="dsp-slider-label">{label}</span>
            <input
                type="range"
                class="setting-range"
                aria-label=label
                aria-valuetext=move || text.get()
                min=min
                max=max
                step="1"
                prop:disabled=move || disabled.get()
                prop:value=move || value.get().to_string()
                on:input=move |ev| {
                    if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                        set.run(v);
                    }
                }
                on:dblclick=move |_| set.run(default)
            />
            <span class="view-3d-value">{move || text.get()}</span>
        </div>
    }
}

/// Spins the surface while it is held, as Shift+drag does, and goes back with it. Not a
/// setting: it is always at the middle when nobody holds it.
#[component]
fn SpinSlider() -> impl IntoView {
    let deg = RwSignal::new(0.0f64);
    let spin = StoredValue::new(None::<Spin>);
    // While an arrow key is down, each of its steps ends with a `change`.
    let key_down = StoredValue::new(false);
    let hold = move |to: f64| {
        if spin.with_value(Option::is_none) {
            spin.set_value(Some(Spin::start(None)));
        }
        spin.with_value(|s| {
            if let Some(s) = s {
                s.to(to);
            }
        });
        deg.set(to);
    };
    let release = move || {
        if spin.with_value(Option::is_none) {
            return;
        }
        spin.set_value(None);
        leptos::task::spawn_local(async move {
            loop {
                crate::web_util::next_frame().await;
                // Held again, or the menu is closed.
                if spin.try_with_value(Option::is_none) != Some(true) {
                    return;
                }
                let now = view_3d::spin_deg();
                deg.set(now);
                if now == 0.0 {
                    return;
                }
            }
        });
    };
    // + 0.0 makes 0 of -0.
    let text = move || format!("{:.0}\u{b0}", deg.get().round() + 0.0);

    view! {
        <div class="dsp-custom-slider-row view-3d-spin">
            <span class="dsp-slider-label">"Spin"</span>
            <input
                type="range"
                class="setting-range"
                aria-label="Spin"
                aria-valuetext=text
                min="-180"
                max="180"
                step="1"
                prop:value=move || deg.get().to_string()
                on:input=move |ev| {
                    if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                        hold(v);
                    }
                }
                on:change=move |_| {
                    if !key_down.get_value() {
                        release();
                    }
                }
                on:pointerup=move |_| release()
                on:pointercancel=move |_| release()
                on:keydown=move |_| key_down.set_value(true)
                on:keyup=move |_| {
                    key_down.set_value(false);
                    release();
                }
                on:blur=move |_| {
                    key_down.set_value(false);
                    release();
                }
            />
            <span class="view-3d-value">{text}</span>
        </div>
    }
}

#[component]
pub fn View3dButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_open =
        Signal::derive(move || state.panels.layer_panel_open().get() == Some(LayerPanel::View3d));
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
    let set_see_through = Callback::new(move |v: f64| {
        state.spect.see_through_3d().set(v);
        settings::set_raw(keys::SEE_THROUGH_3D, &v.to_string());
    });
    let set_front_opacity = Callback::new(move |v: f64| {
        state.spect.front_opacity_3d().set(v);
        settings::set_raw(keys::FRONT_OPACITY_3D, &v.to_string());
    });
    // In kHz, as on the frequency strip. The setting is a share of the range in
    // view, because what hides the rest is always at the front of the picture.
    let see_through_text = Signal::derive(move || {
        let pct = state.spect.see_through_3d().get();
        if pct <= 0.0 {
            return "Off".to_string();
        }
        match crate::view_zoom::freq_view_now(state) {
            Some((lo, hi, _)) => {
                let to = lo + (hi - lo) * pct / 100.0;
                let decimals = if hi - lo < 30_000.0 { 1 } else { 0 };
                khz_range(lo.round() as i64, to.round() as i64, decimals)
            }
            None => format!("{pct:.0}%"),
        }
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
            off=Signal::derive(move || crate::off::view_3d(state))
            width="72px"
            switch_title="3D spectrogram: louder sounds are higher. Shift+drag to tilt or spin it."
            menu_title="3D settings"
            panel_style="width: min(300px, calc(100vw - 16px));"
        >
            <div class="layer-panel-title">"3D spectrogram"</div>
            <Slider
                label="Tilt"
                value=Signal::derive(move || state.spect.tilt_3d().get())
                set=set_tilt
                min=view_3d::MIN_TILT_DEG
                max=view_3d::MAX_TILT_DEG
                default=view_3d::DEFAULT_TILT_DEG
                text=Signal::derive(move || format!("{:.0}\u{b0}", state.spect.tilt_3d().get()))
            />
            <SpinSlider/>
            <Slider
                label="Height"
                value=Signal::derive(move || state.spect.height_3d().get())
                set=set_height
                min=view_3d::MIN_HEIGHT_PCT
                max=view_3d::MAX_HEIGHT_PCT
                default=view_3d::DEFAULT_HEIGHT_PCT
                text=Signal::derive(move || format!("{:.0}%", state.spect.height_3d().get()))
            />
            <Slider
                label="See-through"
                value=Signal::derive(move || state.spect.see_through_3d().get())
                set=set_see_through
                min=0.0
                max=view_3d::MAX_SEE_THROUGH_PCT
                default=0.0
                text=see_through_text
                title="See through loud low frequencies to the sounds behind them"
            />
            // "Off" in the row above says why this one is off.
            <Slider
                label="Front opacity"
                value=Signal::derive(move || state.spect.front_opacity_3d().get())
                set=set_front_opacity
                min=0.0
                max=view_3d::MAX_FRONT_OPACITY_PCT
                default=view_3d::DEFAULT_FRONT_OPACITY_PCT
                text=Signal::derive(move || {
                    format!("{:.0}%", state.spect.front_opacity_3d().get())
                })
                title="Opacity of the lowest frequencies, at the front edge"
                disabled=Signal::derive(move || state.spect.see_through_3d().get() <= 0.0)
            />
        </SwitchButton>
    }
}
