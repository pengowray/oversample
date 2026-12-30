//! The overlay's switch in the View menu: "Echo separation", and when
//! it is on, a checkbox for each layer with its colour, the "Quality" choice, the "Sharpen when
//! zoomed in" checkbox ([`DetailFrom`]), and what the overlay is doing. "Best" quality is a download: its size is on the button until
//! the model is on this device, its progress is under the choice, and once it is stored there is
//! a line with Delete.

use super::{overlay, DetailFrom, Layer, Quality, Status};
use super::{BACKGROUND_USUAL, STRENGTH_MAX, STRENGTH_MIN, STRENGTH_USUAL};
use crate::classifier::store::text as store_text;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

fn checked(ev: &web_sys::Event) -> bool {
    ev.target()
        .map(|t| t.unchecked_into::<web_sys::HtmlInputElement>().checked())
        .unwrap_or(false)
}

/// The model file's size: "55.4 MB".
fn model_size() -> String {
    store_text::size(super::MODEL_FILE.size)
}

/// The line under the switch while the model is stored, before Delete. The
/// Call detection panel's wording.
fn stored_line(size: &str) -> String {
    format!("Model on this device, {size}. ")
}

/// What Delete asks first, in the Call detection panel's wording.
fn delete_question(size: &str) -> String {
    format!("Delete the model ({size}) from this device? Echo separation will use Fast quality.")
}

fn percent(fraction: f64) -> u32 {
    (fraction * 100.0).round().clamp(0.0, 100.0) as u32
}

/// The line under the layer checkboxes. `None` when there is nothing to say.
pub fn status_text(status: Status) -> Option<String> {
    match status {
        Status::Idle => None,
        Status::LoadingModel => Some("Loading the echo separation model\u{2026}".into()),
        Status::Computing { done, total } => Some(format!(
            "Computing the view: {done} of {total} sections done"
        )),
        Status::ZoomedOut(seconds) => Some(format!(
            "Drawn only in the middle of this view. To see them across the whole view, zoom in until it shows {}\u{a0}s or less.",
            seconds_down(seconds)
        )),
    }
}

/// Seconds rounded down to two significant figures, so a view of the length
/// shown is short enough: "1.2", "0.08", "11".
pub(super) fn seconds_down(seconds: f64) -> String {
    if seconds >= 10.0 {
        format!("{}", seconds.floor())
    } else if seconds >= 1.0 {
        format!("{:.1}", (seconds * 10.0).floor() / 10.0)
    } else {
        format!("{:.2}", (seconds * 100.0).floor() / 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::seconds_down;

    #[test]
    fn seconds_round_down() {
        assert_eq!(seconds_down(1.28), "1.2");
        assert_eq!(seconds_down(0.0853), "0.08");
        assert_eq!(seconds_down(10.24), "10");
    }
}

/// "Quality", and under it the model of "Best": its download, or that it is stored.
#[component]
fn QualityRow() -> impl IntoView {
    let state = expect_context::<AppState>();
    let sl = state.source_layers;
    let label = move |choice: Quality| match choice {
        Quality::Best if !super::best_ready(state) => {
            format!("{} ({})", choice.label(), model_size())
        }
        _ => choice.label().to_string(),
    };
    let title = move |choice: Quality| match choice {
        Quality::Fast => "Less accurate, but also drawn while the recording plays.".to_string(),
        Quality::Best if super::best_ready(state) => BEST_TITLE.to_string(),
        Quality::Best => format!(
            "Downloads {} once. More accurate, but drawn only while playback is stopped.",
            model_size()
        ),
    };
    view! {
        <div class="source-layers-quality">
            <span>"Quality"</span>
            <div class="psd-btn-group" role="group" aria-label="Echo separation quality">
                {Quality::ALL.into_iter().map(|choice| view! {
                    <button
                        class=move || if super::quality(state) == choice { "psd-btn psd-btn-active" } else { "psd-btn" }
                        aria-pressed=move || (super::quality(state) == choice).to_string()
                        title=move || title(choice)
                        on:click=move |ev: web_sys::MouseEvent| {
                            ev.stop_propagation();
                            super::choose_quality(state, choice);
                        }
                    >{move || label(choice)}</button>
                }).collect_view()}
            </div>
        </div>
        {move || match super::download_fraction(state) {
            Some(fraction) => Some(view! {
                <div class="export-progress source-layers-download">
                    <div class="export-progress-bar">
                        <div class="export-progress-fill"
                            style:width=format!("{:.1}%", fraction * 100.0)></div>
                    </div>
                    <div class="export-progress-text">
                        {store_text::downloading(percent(fraction))}
                    </div>
                </div>
            }.into_any()),
            // The stored model, with Delete as in the Call detection
            // panel's model line. The localhost file is not offered.
            None => (!sl.dev_file().get() && sl.model_stored().get()).then(|| view! {
                <div class="source-layers-status">
                    {stored_line(&model_size())}
                    <button
                        class="detection-link-btn"
                        on:click=move |_| {
                            let ok = web_sys::window()
                                .and_then(|w| w.confirm_with_message(&delete_question(&model_size())).ok())
                                .unwrap_or(false);
                            if ok {
                                super::delete_model(state);
                            }
                        }
                    >"Delete"</button>
                </div>
            }.into_any()),
        }}
    }
}

/// What "Best" does, once its model is stored.
const BEST_TITLE: &str =
    "More accurate, but takes a few seconds and is drawn only while playback is stopped.";

const SHARPEN_TITLE: &str =
    "Fits the colours to sounds that change pitch. When off, the colours can look like blocks.";

/// A slider in steps of 5 percent, with its value. A double-click sets the `usual` value.
#[component]
fn PercentSlider(
    /// For screen readers, and in the tooltip.
    name: String,
    range: (u8, u8),
    usual: u8,
    value: Signal<u8>,
    set: impl Fn(u8) + Copy + 'static,
    /// The checkbox beside it is off.
    off: Signal<bool>,
) -> impl IntoView {
    view! {
        <input
            type="range"
            class="setting-range"
            min=range.0.to_string()
            max=range.1.to_string()
            step="5"
            title=format!("{name}. Double-click for {usual}\u{a0}%.")
            aria-label=name
            aria-valuetext=move || format!("{}\u{a0}%", value.get())
            prop:value=move || value.get().to_string()
            prop:disabled=off
            on:input=move |ev: web_sys::Event| {
                let input: Option<web_sys::HtmlInputElement> =
                    ev.target().and_then(|t| t.dyn_into().ok());
                if let Some(v) = input.and_then(|i| i.value().parse().ok()) {
                    set(v);
                }
            }
            on:dblclick=move |_| set(usual)
        />
        <span class="dsp-custom-value" class:off=off>{move || format!("{}\u{a0}%", value.get())}</span>
    }
}

#[component]
pub fn SourceLayersOption() -> impl IntoView {
    let state = expect_context::<AppState>();
    let sl = state.source_layers;
    view! {
                <div class="source-layers-switch">
                    <crate::components::overlay_row::OverlayRow
                        overlay=crate::overlays::Overlay::SourceLayers
                        no_settings=true
                    />
                </div>
                {move || sl.enabled().get().then(|| view! {
                    <div class="source-layers-legend">
                        {Layer::ALL.into_iter().map(|layer| {
                            let i = layer.index();
                            view! {
                                <div class="source-layers-row">
                                    <label class="source-layers-layer">
                                        <input
                                            type="checkbox"
                                            prop:checked=move || sl.shown().get()[i]
                                            on:change=move |ev: web_sys::Event| {
                                                let on = checked(&ev);
                                                sl.shown().update(|s| s[i] = on);
                                            }
                                        />
                                        <span
                                            class="source-layers-swatch"
                                            style:background-color=overlay::css_color(layer)
                                        ></span>
                                        {layer.label()}
                                    </label>
                                    <PercentSlider
                                        name=format!("{} strength", layer.label())
                                        range=(STRENGTH_MIN, STRENGTH_MAX)
                                        usual=STRENGTH_USUAL
                                        value=Signal::derive(move || sl.strength().get()[i])
                                        set=move |v| super::set_strength(state, layer, v)
                                        off=Signal::derive(move || !sl.shown().get()[i])
                                    />
                                </div>
                            }
                        }).collect_view()}
                        <div class="source-layers-row">
                            <span class="source-layers-layer source-layers-background">"Background"</span>
                            <PercentSlider
                                name="Background brightness".to_string()
                                range=(0, 100)
                                usual=BACKGROUND_USUAL
                                value=Signal::derive(move || sl.background().get())
                                set=move |v| super::set_background(state, v)
                                off=Signal::derive(|| false)
                            />
                        </div>
                        {super::best_offered(state).then(|| view! { <QualityRow/> })}
                        <label class="source-layers-layer source-layers-sharpen" title=SHARPEN_TITLE>
                            <input
                                type="checkbox"
                                prop:checked=move || sl.detail_from().get() == DetailFrom::Spectrogram
                                on:change=move |ev: web_sys::Event| {
                                    let from = if checked(&ev) { DetailFrom::Spectrogram } else { DetailFrom::Model };
                                    sl.detail_from().set(from);
                                    crate::settings::set_raw(crate::settings::keys::SOURCE_LAYERS_DETAIL, from.key());
                                }
                            />
                            "Sharpen when zoomed in"
                        </label>
                        {move || status_text(sl.status().get()).map(|text| view! {
                            <div class="source-layers-status">{text}</div>
                        })}
                    </div>
                })}
                // Under the choices, so that a failed press on "Best" moves none of them.
                {move || sl.load_error().get().map(|e| view! {
                    <div class="source-layers-status">{format!("Sorry, {e}")}</div>
                })}
    }
}
