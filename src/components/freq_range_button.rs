use crate::components::layer_panel::{layer_opt_class, toggle_panel};
use crate::components::popup::{Align, PopupPanel, Side};
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel};
use leptos::prelude::*;

/// The ranges that both frequency range lists offer besides "Full": this
/// button's menu and the View menu. Each is 0 Hz up to the number of Hz, with
/// the short label this button shows for it.
pub(crate) const FREQ_RANGES: [(&str, f64); 5] = [
    ("8k", 8_000.0),
    ("20k", crate::dsp::ultrasonic::HEARING_LIMIT_HZ),
    ("50k", 50_000.0),
    ("100k", 100_000.0),
    ("192k", 192_000.0),
];

/// "0 – 8 kHz"
pub(crate) fn range_option_text(top_hz: f64) -> String {
    format!("0 \u{2013} {:.0} kHz", top_hz / 1000.0)
}

/// Whether the view shows 0 Hz to `top_hz`.
pub(crate) fn is_range(min_f: Option<f64>, max_f: Option<f64>, top_hz: f64) -> bool {
    min_f.unwrap_or(0.0) == 0.0 && max_f.is_some_and(|m| (m - top_hz).abs() < 100.0)
}

/// Short label for the current freq range display.
fn range_label(min_f: Option<f64>, max_f: Option<f64>, file_max: f64) -> &'static str {
    if min_f.unwrap_or(0.0) == 0.0 && max_f.is_none_or(|m| (m - file_max).abs() < 100.0) {
        return "Full";
    }
    FREQ_RANGES
        .iter()
        .find(|(_, top)| is_range(min_f, max_f, *top))
        .map_or("Custom", |(label, _)| label)
}

#[component]
pub fn FreqRangeButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_open: Signal<bool> = Signal::derive(move || {
        state.panels.layer_panel_open().get() == Some(LayerPanel::FreqRange)
    });
    let anchor = NodeRef::<leptos::html::Div>::new();

    let file_max = move || {
        let files = state.library.files().get();
        let idx = state.library.current_index().get();
        idx.and_then(|i| files.get(i))
            .map(|f| f.spectrogram.max_freq)
            .unwrap_or(96_000.0)
    };

    let visible = move || {
        if state.viewmode.always_show_view_range().get() {
            return true;
        }
        let min_f = state.view.min_display_freq().get();
        let max_f = state.view.max_display_freq().get();
        let fm = file_max();
        let is_full = match (min_f, max_f) {
            (None, None) | (Some(0.0), None) => true,
            (_, Some(m)) if (m - fm).abs() < 100.0 => min_f.is_none() || min_f == Some(0.0),
            _ => false,
        };
        !is_full
    };

    let set_range = move |lo: Option<f64>, hi: Option<f64>| {
        move |_: web_sys::MouseEvent| {
            state.view.min_display_freq().set(lo);
            state.view.max_display_freq().set(hi);
        }
    };

    view! {
        <div
            style=move || format!("position: absolute; top: 46px; left: 56px; pointer-events: none; z-index: 20; opacity: {}; transition: opacity 0.1s;{}",
                if state.interaction.mouse_in_label_area().get() { "0" } else { "1" },
                if visible() { "" } else { " display: none;" })
            on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
            on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
        >
            <div
                node_ref=anchor
                style=move || format!("position: relative; pointer-events: {};",
                    if state.interaction.mouse_in_label_area().get() { "none" } else { "auto" })
            >
                <button
                    class=move || if is_open.get() { "layer-btn open" } else { "layer-btn" }
                    on:click=move |_| toggle_panel(&state, LayerPanel::FreqRange)
                    title="Frequency range (Shift+scroll to zoom)"
                >
                    <span class="layer-btn-category">"Range"</span>
                    <span class="layer-btn-value">{move || {
                        range_label(
                            state.view.min_display_freq().get(),
                            state.view.max_display_freq().get(),
                            file_max(),
                        )
                    }}</span>
                </button>
                <PopupPanel
                    is_open=is_open
                    anchor=anchor
                    preferred_side=Side::Below
                    preferred_align=Align::Start
                    extra_style="min-width: 140px;"
                >
                    <div class="layer-panel-title">"Freq Range"</div>
                    <button class=move || {
                        let cur_max = state.view.max_display_freq().get();
                        let fm = file_max();
                        let full = cur_max.is_none() || cur_max == Some(fm);
                        layer_opt_class(full)
                    }
                        on:click=set_range(None, None)
                    >"Full"</button>
                    {FREQ_RANGES.map(|(_, top)| view! {
                        <button class=move || layer_opt_class(is_range(
                            state.view.min_display_freq().get(),
                            state.view.max_display_freq().get(),
                            top,
                        ))
                            on:click=set_range(Some(0.0), Some(top))
                        >{range_option_text(top)}</button>
                    }).collect_view()}
                </PopupPanel>
            </div>
        </div>
    }
}
