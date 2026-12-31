//! The View bar's Layers menu: one row for each subject that can be shown with
//! the spectrogram, with a button for each way to show it.
//!
//! ```text
//!                          Overlay  Box  Sidebar
//!   Call detection           [≣]    [▣]    ⚙
//!   BirdNET+ V3.0  [Keep]
//!   Pitch and formants       [≣]    [▣]    ⚙
//!   ...
//! ```
//!
//! Overlay: marks over the spectrogram (`crate::overlays`). Box: a
//! picture-in-picture box (`crate::pip`). Sidebar: opens the subject's tab, or
//! the menu that has its settings. The user asked for this in place of two
//! lists (2026-12-28), because one subject was in up to three places. A new
//! overlay or box goes in the row of its subject; only a new subject gets a row.

use crate::components::icons::Icon;
use crate::components::layer_panel::toggle_panel;
use crate::components::overlay_row::keep_button;
use crate::components::pip;
use crate::components::popup::{Align, PopupPanel, Side};
use crate::off::{self, Off};
use crate::overlays::{Overlay, SettingsPlace};
use crate::pip::PipBox;
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, LayerPanel, RightSidebarTab};
use leptos::prelude::*;

/// A row of the menu.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Subject {
    /// `None`: the overlay's own name.
    name: Option<&'static str>,
    /// `None`: the overlay's own note, or none for a box alone.
    note: Option<&'static str>,
    overlay: Option<Overlay>,
    pip: Option<PipBox>,
    settings: Option<SettingsPlace>,
}

const fn overlay_only(overlay: Overlay) -> Subject {
    Subject {
        name: None,
        note: None,
        overlay: Some(overlay),
        pip: None,
        settings: None,
    }
}

const fn tab(tab: RightSidebarTab) -> Option<SettingsPlace> {
    Some(SettingsPlace::Tab(tab))
}

/// What is on the spectrogram, then the drawings that have only a box.
const SUBJECTS: [Subject; 11] = [
    overlay_only(Overlay::Annotations),
    overlay_only(Overlay::CuePoints),
    Subject {
        name: Some("Call detection"),
        note: None,
        overlay: Some(Overlay::Detections),
        pip: Some(PipBox::Birds),
        settings: tab(RightSidebarTab::CallDetection),
    },
    Subject {
        name: None,
        note: Some("Shape, frequency and length of each call"),
        overlay: Some(Overlay::CallFigures),
        pip: None,
        settings: None,
    },
    Subject {
        name: None,
        note: None,
        overlay: Some(Overlay::Voice),
        pip: Some(PipBox::Formants),
        settings: tab(RightSidebarTab::Voice),
    },
    Subject {
        name: None,
        note: Some("Typical calls, pulse close-up"),
        overlay: Some(Overlay::BatBook),
        pip: Some(PipBox::Pulse),
        settings: tab(RightSidebarTab::BatBook),
    },
    Subject {
        name: Some("Power spectrum"),
        note: Some("Loudest-frequency line, spectrum"),
        overlay: Some(Overlay::LoudestLine),
        pip: Some(PipBox::Spectrum),
        settings: tab(RightSidebarTab::Psd),
    },
    overlay_only(Overlay::SourceLayers),
    overlay_only(Overlay::LowGain),
    overlay_only(Overlay::Notes),
    overlay_only(Overlay::NotchBands),
];

const DRAWINGS: [Subject; 3] = [
    Subject {
        name: Some("Latent space"),
        note: Some("Birds that sound like the last 3\u{a0}s"),
        overlay: None,
        pip: Some(PipBox::Map),
        settings: tab(RightSidebarTab::LatentSpace),
    },
    Subject {
        name: Some("Line drawing"),
        note: Some("Shape and colour show the kind of sound"),
        overlay: None,
        pip: Some(PipBox::Drawing),
        settings: None,
    },
    Subject {
        name: Some("Garden"),
        note: Some("Plants that move with the sound"),
        overlay: None,
        pip: Some(PipBox::Garden),
        settings: None,
    },
];

impl Subject {
    fn name(self, state: AppState) -> &'static str {
        self.name
            .or_else(|| self.overlay.map(|o| o.name(state)))
            .unwrap_or_default()
    }

    fn note(self, state: AppState) -> Option<String> {
        // Why its overlay is off, which a phone has no tooltip for.
        if let Some(o @ Overlay::Detections) = self.overlay.filter(|o| !o.available(state)) {
            return Some(match state.call_detection.method().get() {
                DetectionMethod::Off => "No method chosen".to_string(),
                _ => format!("{}: no results yet", o.note(state).unwrap_or_default()),
            });
        }
        match self.note {
            Some(note) => Some(note.to_string()),
            None => self.overlay.and_then(|o| o.note(state)),
        }
    }

    fn settings(self) -> Option<SettingsPlace> {
        self.settings
            .or_else(|| self.overlay.and_then(Overlay::settings))
    }

    /// Different for each row: the overlay's or the box's name in the code.
    fn key(self) -> String {
        match (self.overlay, self.pip) {
            (Some(o), _) => format!("{o:?}"),
            (None, Some(b)) => format!("{b:?}"),
            (None, None) => String::new(),
        }
    }

    /// A box can always be opened. A subject with only an overlay has a row
    /// while there is something to show. Reactive.
    fn has_row(self, state: AppState) -> bool {
        match self.pip {
            Some(_) => true,
            None => self.overlay.is_some_and(|o| o.available(state)),
        }
    }

    fn overlay_on(self, state: AppState) -> bool {
        self.overlay
            .is_some_and(|o| o.shown(state) && o.available(state))
    }

    fn box_on(self, state: AppState) -> bool {
        self.pip.is_some_and(|b| b.shown(state))
    }
}

fn subjects() -> impl Iterator<Item = Subject> {
    SUBJECTS.into_iter().chain(DRAWINGS)
}

/// What the overlay's button shows and hides, for its tooltip.
fn overlay_help(state: AppState, overlay: Overlay) -> String {
    match overlay {
        Overlay::Detections => "Call detection results on the spectrogram".into(),
        Overlay::BatBook => "Typical calls beside the recording".into(),
        Overlay::LoudestLine => "A line at the loudest frequency".into(),
        Overlay::SourceLayers => "Tones, clicks and echo in different colours".into(),
        _ => format!("{} on the spectrogram", overlay.name(state)),
    }
}

/// A button that is lit while its overlay or box is on.
#[component]
fn FormButton(
    icon: Icon,
    /// A class of its own, by which the tests find the overlay's button.
    #[prop(optional)]
    class: &'static str,
    #[prop(into)] title: Signal<String>,
    #[prop(into)] on: Signal<bool>,
    #[prop(into, default = Signal::stored(None))] off: Signal<Option<Off>>,
    on_press: Callback<()>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    view! {
        <button
            class=format!("layer-form {class}")
            class:on=move || on.get() && off.get().is_none()
            class:disabled=move || off.get().is_some()
            role="switch"
            aria-checked=move || on.get().to_string()
            aria-disabled=move || off::aria(off.get())
            aria-label=move || title.get()
            title=move || off::title(state, title.get(), off.get())
            on:click=move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                if !off::refused(state, &ev, || off.get()) {
                    on_press.run(());
                }
            }
        >
            <Icon kind=icon />
        </button>
    }
}

#[component]
fn Row(subject: Subject) -> impl IntoView {
    let state = expect_context::<AppState>();
    let overlay = subject.overlay.map(|o| {
        view! {
            <FormButton
                icon=Icon::Layers
                class="overlay-row-switch"
                title=Signal::derive(move || overlay_help(state, o))
                on=Signal::derive(move || o.shown(state))
                off=Signal::derive(move || (!o.available(state)).then_some(Off::NoOverlay(o)))
                on_press=Callback::new(move |_| o.set_shown(state, !o.shown_untracked(state)))
            />
        }
    });
    let pip = subject.pip.map(|b| {
        view! {
            <span class="layer-cell" data-pip-row=b.key()>
                <FormButton
                    icon=Icon::Pip
                    title=format!("{} box: {}", pip::name(b), pip::note(b))
                    on=Signal::derive(move || b.shown(state))
                    on_press=Callback::new(move |_| b.set_shown(state, !untrack(|| b.shown(state))))
                />
            </span>
        }
    });
    let settings = subject.settings().map(|place| {
        view! {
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
        }
    });
    let keep = subject.overlay.and_then(|o| {
        let button = keep_button(state, o)?;
        Some(view! {
            <span style:display=move || if o.available(state) { "" } else { "none" }>{button}</span>
        })
    });
    view! {
        <div
            class="layer-row overlay-row"
            class:on=move || subject.overlay_on(state) || subject.box_on(state)
            data-overlay=subject.key()
        >
            <span class="overlay-row-text">
                <span class="overlay-row-name">{move || subject.name(state)}</span>
                {move || subject.note(state).map(|n| view! { <span class="overlay-row-note">{n}</span> })}
                {keep}
            </span>
            <span class="layer-cell">{overlay}</span>
            {match pip {
                Some(pip) => pip.into_any(),
                None => view! { <span class="layer-cell"></span> }.into_any(),
            }}
            <span class="layer-cell">{settings}</span>
        </div>
    }
}

/// What is on, for the menu button's tooltip: "Call detection (overlay, box)".
fn switched_on(state: AppState) -> Vec<String> {
    subjects()
        .filter_map(|s| {
            let name = s.name(state);
            match (s.overlay_on(state), s.box_on(state)) {
                (false, false) => None,
                (true, true) => Some(format!("{name} (overlay, box)")),
                (true, false) if s.pip.is_some() => Some(format!("{name} (overlay)")),
                (false, true) if s.overlay.is_some() => Some(format!("{name} (box)")),
                _ => Some(name.to_string()),
            }
        })
        .collect()
}

/// The View bar's Layers button and its menu. Lit while anything in the menu is
/// on; its tooltip says what.
#[component]
pub fn LayersButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let anchor = NodeRef::<leptos::html::Div>::new();
    let off = move || off::no_recording(state).filter(|_| !state.sound_in());
    let on = Memo::new(move |_| switched_on(state));
    let is_open =
        Signal::derive(move || state.panels.layer_panel_open().get() == Some(LayerPanel::Overlays));
    let rows = move || {
        SUBJECTS
            .into_iter()
            .filter(|s| s.has_row(state))
            .collect::<Vec<_>>()
    };
    let drawings = move || {
        DRAWINGS
            .into_iter()
            .filter(|s| s.has_row(state))
            .collect::<Vec<_>>()
    };
    view! {
        <div class="overlays-control" node_ref=anchor>
            <button
                class="layer-btn overlays-btn"
                class:open=move || is_open.get()
                class:active=move || off().is_none() && on.with(|n| !n.is_empty())
                class:disabled=move || off().is_some()
                aria-haspopup="true"
                aria-expanded=move || is_open.get().to_string()
                aria-label="Layers"
                title=move || {
                    let mut title = "Layers: overlays and boxes on the spectrogram".to_string();
                    let off = off();
                    on.with(|n| if off.is_none() && !n.is_empty() {
                        title.push_str(&format!("\nOn: {}", n.join(", ")));
                    });
                    off::title(state, title, off)
                }
                aria-disabled=move || off::aria(off())
                on:click=move |ev| {
                    if !off::refused(state, &ev, off) {
                        toggle_panel(&state, LayerPanel::Overlays);
                    }
                }
            >
                <Icon kind=Icon::Layers />
                // Shown only on phones, where the bar scrolls sideways and
                // there is no tooltip.
                <span class="overlays-btn-label">"Layers"</span>
                <span class="overlays-btn-caret">{"\u{25BE}"}</span>
            </button>
            <PopupPanel
                is_open=is_open
                anchor=anchor
                preferred_side=Side::Below
                preferred_align=Align::Start
                extra_style="width: min(352px, calc(100vw - 16px));"
            >
                <div class="layers-head">
                    <span class="layer-panel-title">"Layers"</span>
                    <span title="Drawn on the spectrogram">"Overlay"</span>
                    <span title="In a small box over the spectrogram (picture in picture)">"Box"</span>
                    <span title="Opens its sidebar tab or its settings">"Sidebar"</span>
                </div>
                <div class="overlay-list">
                    <For each=rows key=|s| s.key() children=|s| view! { <Row subject=s /> } />
                    <div class="layers-line"></div>
                    <For each=drawings key=|s| s.key() children=|s| view! { <Row subject=s /> } />
                </div>
            </PopupPanel>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_overlay_and_box_is_in_one_row() {
        for o in Overlay::ALL {
            assert_eq!(subjects().filter(|s| s.overlay == Some(o)).count(), 1, "{o:?}");
        }
        for b in PipBox::ALL {
            assert_eq!(subjects().filter(|s| s.pip == Some(b)).count(), 1, "{b:?}");
        }
    }
}
