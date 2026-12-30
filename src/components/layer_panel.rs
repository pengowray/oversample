// Helpers shared by the bar buttons that open a menu (a "layer panel").

use crate::state::store_fields::*;
use leptos::prelude::*;

use crate::off::Off;
use crate::state::{AppState, LayerPanel};
use wasm_bindgen::JsCast;

/// Open `panel`, or close it if it is the one open. Only one layer panel is
/// open at a time.
pub fn toggle_panel(state: &AppState, panel: LayerPanel) {
    state.panels.layer_panel_open().update(|p| {
        *p = if *p == Some(panel) { None } else { Some(panel) };
    });
}

/// Closes the open menu when a press is outside it and its button: also in a bar that keeps
/// its presses to itself. The press then does what it does. Called for every press in the
/// window, before the controls' own handlers.
pub fn press_outside_closes(state: &AppState, ev: &web_sys::PointerEvent) {
    if state.panels.layer_panel_open().get_untracked().is_none() {
        return;
    }
    let inside = ev
        .target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|el| el.closest(MENU_OR_ITS_BUTTON).ok().flatten())
        .is_some();
    if !inside {
        state.panels.layer_panel_open().set(None);
    }
}

/// A menu, and what `PopupPanel` marks as the button of an open one. The last is the button
/// of the two menus of the bottom bar that are not a `PopupPanel`.
const MENU_OR_ITS_BUTTON: &str = ".layer-panel, [data-menu-open], .layer-btn.open";

/// Closes a menu when its button goes off (`crate::off`): what it offers can't be done then,
/// and the button would refuse the press that closes it.
pub fn close_when_off(is_open: Signal<bool>, off: Signal<Option<Off>>, toggle: Callback<()>) {
    Effect::new(move |_| {
        if off.get().is_some() && is_open.get_untracked() {
            toggle.run(());
        }
    });
}

/// Class for a menu option, marked when it is the one selected.
pub fn layer_opt_class(active: bool) -> &'static str {
    if active {
        "layer-panel-opt sel"
    } else {
        "layer-panel-opt"
    }
}

/// [`layer_opt_class`] for an option that can be off (`crate::off`).
pub fn menu_opt_class(active: bool, off: Option<Off>) -> &'static str {
    if off.is_some() {
        "layer-panel-opt disabled"
    } else {
        layer_opt_class(active)
    }
}
