//! The row that shows or hides one overlay (`crate::overlays`), in the panels
//! that make an overlay and in the Annotations tab's "Other overlays" section.
//! The View bar's Layers menu (`layers_menu.rs`) has rows of its own. Every copy
//! of a switch reads and writes the same state.
//!
//!   ┌───────────────────────────────────────────┐
//!   │ ≣ Call detection results   ◖●  [Keep]  ⚙ │  the switch and its text are
//!   │   7 bat calls, 1 call train · In-b…      │  one button; the gear opens
//!   └───────────────────────────────────────────┘  the overlay's settings
//!
//! The icon is the one of the Layers menu and its Overlay buttons: these
//! switches are the same as those. In a list of overlays it is in the heading.
//!
//! Keep is only on the rows whose marks are regions (`keep_button`).

use crate::components::icons::Icon;
use crate::off::{self, Off};
use crate::overlays::Overlay;
use crate::state::store_fields::*;
use crate::state::AppState;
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
    /// Leave out the icon: the list's heading has it.
    #[prop(optional)]
    no_icon: bool,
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
                {(!no_icon).then(|| view! { <Icon kind=Icon::Layers class="overlay-row-icon" /> })}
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
/// the method chosen in the Calls tab, and the low-gain ADC
/// stretches. It keeps them as annotations, in place of the ones kept from
/// the same program before (`crate::kept`).
pub(super) fn keep_button(state: AppState, overlay: Overlay) -> Option<impl IntoView> {
    use crate::kept::current::{self, DetectionsMaker};
    if !matches!(overlay, Overlay::Detections | Overlay::LowGain) {
        return None;
    }
    // The tooltip (how many annotations Keep makes, which it replaces), or
    // why Keep is off.
    let facts = move || -> Result<String, Off> {
        if overlay == Overlay::LowGain {
            let n = current::low_gain_count(state);
            if n == 0 {
                return Err(Off::NoLowGain);
            }
            let existing =
                crate::kept::existing(state, current::tagged(crate::kept::makers::LOW_GAIN_ID));
            let what = if n == 1 {
                "Keep the low-gain ADC stretch as an annotation.".to_string()
            } else {
                format!("Keep the {n} low-gain ADC stretches as annotations.")
            };
            return Ok(
                match crate::kept::replaces_note(state, &existing) {
                    Some(note) => format!("{what} {note}"),
                    None => what,
                },
            );
        }
        let Some(maker) = current::detections_maker(state) else {
            return Err(Off::NothingToKeep);
        };
        if maker == DetectionsMaker::Calls
            && state.call_detection.scanning().with(Option::is_some)
        {
            return Err(Off::Detecting);
        }
        let (n, note) = current::count_and_note(state, maker);
        if n == 0 {
            return Err(current::nothing_to_keep(state, maker));
        }
        Ok(match note {
            Some(note) => format!("Keep the call detection results as annotations. {note}"),
            None => format!(
                "Keep the call detection results as {}.",
                crate::kept::annotations_text(n)
            ),
        })
    };
    let off = move || facts().err();
    let title = move || facts().unwrap_or_else(|off| off::title(state, "", Some(off)));
    Some(view! {
        <button
            class="overlay-row-keep"
            class:disabled=move || off().is_some()
            aria-disabled=move || off::aria(off())
            title=title
            on:click=move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                if off::refused(state, &ev, off) {
                    return;
                }
                let kept = if overlay == Overlay::LowGain {
                    current::keep_low_gain(state)
                } else {
                    current::detections_maker(state).and_then(|m| current::keep_maker(state, m))
                };
                if let Some(kept) = kept {
                    state.show_info_toast(kept.toast(state, "kept"));
                }
            }
        >"Keep"</button>
    })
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
                <div class="setting-group-title">
                    <Icon kind=Icon::Layers class="overlay-title-icon" />
                    "Other overlays"
                </div>
                <div class="overlay-list">
                    <For
                        each=others
                        key=|o| *o
                        children=move |o| view! { <OverlayRow overlay=o no_icon=true /> }
                    />
                </div>
            </div>
        </Show>
    }
}
