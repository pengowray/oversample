//! The row that shows or hides one overlay (`crate::overlays`), and the
//! places that list them: the View bar's Overlays menu and the Annotations
//! tab's "Other overlays" section. Panels that make an overlay show the same
//! row, so every copy of a switch reads and writes the same state.
//!
//!   ┌───────────────────────────────────────────┐
//!   │ Call detection results     ◖●  [Keep]  ⚙ │  the switch and its text are
//!   │ 7 bat calls, 1 call train · In-b…        │  one button; the gear opens
//!   └───────────────────────────────────────────┘  the overlay's settings
//!
//! Keep is only on the rows whose marks are regions (`keep_button`).

use crate::components::icons::Icon;
use crate::components::layer_panel::toggle_panel;
use crate::components::popup::{Align, PopupPanel, Side};
use crate::overlays::Overlay;
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel};
use leptos::prelude::*;

/// One overlay's switch, name, note and settings button.
#[component]
pub fn OverlayRow(
    overlay: Overlay,
    /// Leave out the settings button: the row is in the place it would open.
    #[prop(optional)]
    no_settings: bool,
    /// A name for this place in place of the overlay's own, where the
    /// overlay's name would read as something else.
    #[prop(optional)]
    label: Option<&'static str>,
    /// Leave out the note: the place already shows what it says.
    #[prop(optional)]
    no_note: bool,
    /// Leave out Keep: the place has its own.
    #[prop(optional)]
    no_keep: bool,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let on = move || overlay.shown(state);
    let name = move || label.unwrap_or_else(|| overlay.name(state));
    let note = move || overlay.note(state).filter(|_| !no_note);
    let settings = overlay.settings().filter(|_| !no_settings);
    // In a list, a row with no settings keeps the gear's space so the
    // switches line up.
    let gap = !no_settings && settings.is_none();
    view! {
        <div class="overlay-row" class:on=on data-overlay=format!("{overlay:?}")>
            <button
                class="overlay-row-switch"
                role="switch"
                aria-checked=move || on().to_string()
                on:click=move |ev: web_sys::MouseEvent| {
                    ev.stop_propagation();
                    overlay.set_shown(state, !overlay.shown_untracked(state));
                }
            >
                <span class="overlay-row-text">
                    <span class="overlay-row-name">{name}</span>
                    {move || note().map(|n| {
                        let tip = n.clone();
                        view! { <span class="overlay-row-note" title=tip>{n}</span> }
                    })}
                </span>
                <span class="switch-mark"></span>
            </button>
            {(!no_keep).then(|| keep_button(state, overlay))}
            {settings.map(|place| view! {
                <button
                    class="overlay-row-settings"
                    title=place.open_label()
                    aria-label=place.open_label()
                    on:click=move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        place.open(state);
                    }
                >
                    <Icon kind=Icon::Settings />
                </button>
            })}
            {gap.then(|| view! { <span class="overlay-row-settings-gap"></span> })}
        </div>
    }
}

/// Keep, on the rows whose marks are regions: the call detection results of
/// the method chosen in the Call detection tab, and the low-gain ADC
/// stretches. It keeps them as annotations, in place of the ones kept from
/// the same program before (`crate::kept`).
fn keep_button(state: AppState, overlay: Overlay) -> Option<impl IntoView> {
    use crate::kept::current::{self, DetectionsMaker};
    if !matches!(overlay, Overlay::Detections | Overlay::LowGain) {
        return None;
    }
    // How many annotations Keep makes, which it replaces, and why it is off.
    let facts = move || -> (usize, Option<String>, &'static str) {
        if overlay == Overlay::LowGain {
            let n = current::low_gain_count(state);
            let (existing, made) = crate::kept::existing(
                state,
                current::tagged(crate::kept::makers::LOW_GAIN_ID),
            );
            let what = if n == 1 {
                "Keep the low-gain ADC stretch as an annotation.".to_string()
            } else {
                format!("Keep the {n} low-gain ADC stretches as annotations.")
            };
            let tip = match crate::kept::replaces_note(
                state,
                existing,
                made.as_deref(),
                &format!("#auto={}", crate::kept::makers::LOW_GAIN_ID),
            ) {
                Some(note) => format!("{what} {note}"),
                None => what,
            };
            return (n, Some(tip), "No low-gain ADC stretches in this recording");
        }
        let maker = current::detections_maker(state);
        if maker == DetectionsMaker::Calls
            && state.call_detection.scanning().with(Option::is_some)
        {
            return (0, None, "Call detection is still running");
        }
        let (n, tag) = current::count_and_tag(state, maker);
        if n == 0 {
            return (0, None, "No results to keep");
        }
        let (existing, made) = crate::kept::existing(state, current::replaced_by(maker, &tag));
        let tip = match crate::kept::replaces_note(state, existing, made.as_deref(), &format!("#auto={tag}")) {
            Some(note) => format!("Keep the call detection results as annotations. {note}"),
            None => format!(
                "Keep the call detection results as {}.",
                crate::kept::annotations_text(n)
            ),
        };
        (n, Some(tip), "")
    };
    let off = move || facts().0 == 0;
    let title = move || {
        let (_, tip, why) = facts();
        tip.unwrap_or_else(|| why.to_string())
    };
    Some(view! {
        <button
            class="overlay-row-keep"
            disabled=off
            title=title
            on:click=move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                let kept = if overlay == Overlay::LowGain {
                    current::keep_low_gain(state)
                } else {
                    current::keep_maker(state, current::detections_maker(state))
                };
                if let Some(kept) = kept {
                    state.show_info_toast(kept.toast(state, "kept"));
                }
            }
        >"Keep"</button>
    })
}

/// The View bar's Overlays control: an icon button that opens a menu with a
/// row for each overlay that has something to show for the open file.
#[component]
pub fn OverlaysButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let anchor = NodeRef::<leptos::html::Div>::new();
    let no_file = move || state.no_recording_open();
    let is_open =
        Signal::derive(move || state.panels.layer_panel_open().get() == Some(LayerPanel::Overlays));
    view! {
        <div class="overlays-control" node_ref=anchor>
            <button
                class="layer-btn overlays-btn"
                class:open=move || is_open.get()
                class:disabled=no_file
                aria-haspopup="true"
                aria-expanded=move || is_open.get().to_string()
                aria-label="Overlays"
                title=move || {
                    let title = "Show or hide overlays on the spectrogram";
                    if no_file() {
                        crate::components::off_reason::with_reason(
                            title,
                            crate::components::off_reason::NO_RECORDING,
                        )
                    } else {
                        title.to_string()
                    }
                }
                aria-disabled=move || no_file().then_some("true")
                on:click=move |_| {
                    if !no_file() {
                        toggle_panel(&state, LayerPanel::Overlays);
                    }
                }
            >
                <Icon kind=Icon::Layers />
                // Shown only on phones, where the bar scrolls sideways and
                // there is no tooltip.
                <span class="overlays-btn-label">"Overlays"</span>
                <span class="overlays-btn-caret">{"\u{25BE}"}</span>
            </button>
            <PopupPanel
                is_open=is_open
                anchor=anchor
                preferred_side=Side::Below
                preferred_align=Align::Start
                extra_style="width: min(320px, calc(100vw - 16px));"
            >
                <div class="layer-panel-title">"Overlays"</div>
                <div class="overlay-list">
                    <For
                        each=move || Overlay::available_list(state)
                        key=|o| *o
                        children=move |o| view! { <OverlayRow overlay=o /> }
                    />
                </div>
            </PopupPanel>
        </div>
    }
}

/// The Annotations tab's last section: a row for each overlay with something
/// to show, other than annotations and cue points (which have their own
/// groups above it). Nothing when there are none.
#[component]
pub fn OtherOverlays() -> impl IntoView {
    let state = expect_context::<AppState>();
    let others = move || {
        Overlay::available_list(state)
            .into_iter()
            .filter(|o| !matches!(o, Overlay::Annotations | Overlay::CuePoints))
            .collect::<Vec<_>>()
    };
    view! {
        <Show when=move || !others().is_empty()>
            <div class="setting-group other-overlays">
                <div class="setting-group-title">"Other overlays"</div>
                <div class="overlay-list">
                    <For
                        each=others
                        key=|o| *o
                        children=move |o| view! { <OverlayRow overlay=o /> }
                    />
                </div>
            </div>
        </Show>
    }
}
