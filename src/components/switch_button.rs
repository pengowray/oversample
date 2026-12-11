// Switch button: the bar control for something that is on or off and has
// settings (XForm, PASS, Gain, Noise).
//
//   ┌───────────────┐
//   │ Gain      ◖●  │  top row: the name and a switch. Pressing it only
//   ├───────────────┤  turns the control on or off.
//   │ Peak +12 dB ▾ │  bottom row: the setting in use. Pressing it only
//   └───────────────┘  opens the settings menu.
//
// It replaces the split ComboButton for these controls: there, one half
// toggled and the other half showed "OFF" and opened the menu, and nothing
// showed which half did what. ComboButton stays for Play, Record and Listen,
// whose left half is an action, not an on/off state.
//
// The control has a fixed width, and the bottom row keeps showing the setting
// (dimmed) while the control is off, so turning it on or off moves nothing.
//
// A control with no settings (Denoised, which only switches between a
// recording and its denoised copy) leaves out the menu. Its bottom row then
// has no caret and pressing it works the switch, like the top row.

use crate::state::store_fields::*;
use leptos::prelude::*;

use crate::components::popup::{Align, PopupPanel, Side};
use crate::off::{self, Off};
use crate::state::AppState;

#[component]
pub fn SwitchButton(
    /// Name on the top row (e.g. "Gain").
    name: &'static str,
    /// Whether the control is on.
    #[prop(into)]
    on: Signal<bool>,
    /// Called when the top row is pressed.
    toggle: Callback<()>,
    /// The setting in use, shown on the bottom row (e.g. "Peak +12 dB").
    #[prop(into)]
    value: Signal<String>,
    /// Whether the settings menu is open. Leave out for a control with no menu.
    #[prop(optional, into)]
    is_open: Option<Signal<bool>>,
    /// Called when the bottom row is pressed. Leave out for a control with no
    /// menu: pressing the bottom row then works the switch.
    #[prop(optional)]
    toggle_menu: Option<Callback<()>>,
    /// Why the whole control is off, or None while it is on: a rule from
    /// `crate::off`.
    #[prop(into, default = Signal::stored(None))]
    off: Signal<Option<Off>>,
    /// Why the switch alone is off (live gain is always applied). The bottom
    /// row still opens the menu.
    #[prop(into, default = Signal::stored(None))]
    switch_off: Signal<Option<Off>>,
    /// A problem with the setting in use: marks the bottom row with an
    /// amber "!" and becomes its tooltip (the Bat book's calls out of view).
    #[prop(optional, into)]
    alert: Option<Signal<Option<String>>>,
    /// Extra class on the control, for a control that tests, the tutorial or
    /// its own CSS need to find (the HFR switch).
    #[prop(default = "")]
    class: &'static str,
    /// CSS width of the control. Fixed so that a changing value moves nothing.
    width: &'static str,
    /// Tooltip for the top row.
    #[prop(into)]
    switch_title: Signal<&'static str>,
    /// Tooltip for the bottom row. Without a menu the bottom row shows
    /// `switch_title`.
    #[prop(default = "")]
    menu_title: &'static str,
    /// Tooltip for the bottom row in place of `menu_title`, for a value that
    /// can be cut by the control's width (the Bat book's species name).
    #[prop(optional, into)]
    value_title: Option<Signal<String>>,
    /// "left" or "right": the edge of the control the menu lines up with.
    #[prop(default = "left")]
    panel_align: &'static str,
    /// Extra inline style for the menu (e.g. "min-width: 210px;").
    #[prop(default = "")]
    panel_style: &'static str,
    /// Menu content. `ChildrenFn` because the menu is unmounted when closed.
    #[prop(optional)]
    children: Option<ChildrenFn>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let has_menu = toggle_menu.is_some();
    // The switch is off with the whole control, or alone.
    let top_off = move || off.get().or_else(|| switch_off.get());
    // Without a menu, the bottom row works the switch too.
    let bottom_off = move || if has_menu { off.get() } else { top_off() };
    let is_open = is_open.unwrap_or_else(|| Signal::derive(|| false));
    let row_ref = NodeRef::<leptos::html::Div>::new();
    let preferred_align = if panel_align == "right" {
        Align::End
    } else {
        Align::Start
    };

    view! {
        <div
            node_ref=row_ref
            class=format!("switch-btn {class}")
            class:on=move || on.get()
            class:open=move || is_open.get()
            class:disabled=move || off.get().is_some()
            // Click-through while the pointer is in the spectrogram's label
            // strip, only if this control is over that strip.
            style=move || format!(
                "width: {}; pointer-events: {};",
                width,
                if state.interaction.mouse_in_label_area().get()
                    && row_ref.get_untracked().is_some_and(|el| {
                        crate::components::spectrogram_events::covers_label_area(&el)
                    })
                { "none" } else { "auto" }
            )
            on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
            on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
        >
            <button
                class="switch-btn-top"
                class:locked=move || switch_off.get().is_some()
                role="switch"
                aria-checked=move || on.get().to_string()
                aria-disabled=move || off::aria(top_off())
                title=move || off::title(state, switch_title.get(), top_off())
                on:click=move |ev: web_sys::MouseEvent| {
                    if !off::refused(state, &ev, top_off) {
                        toggle.run(());
                    }
                }
            >
                <span class="switch-btn-name">{name}</span>
                <span class="switch-mark"></span>
            </button>
            // Without a menu this row repeats the switch for the mouse, so it
            // is left out of the tab order and the accessibility tree.
            <button
                class="switch-btn-value"
                aria-expanded=move || has_menu.then(|| is_open.get().to_string())
                aria-hidden=(!has_menu).then_some("true")
                tabindex=(!has_menu).then_some("-1")
                aria-disabled=move || off::aria(bottom_off())
                title=move || {
                    if let Some(a) = alert.and_then(|a| a.get()) {
                        return a;
                    }
                    let title = match value_title {
                        Some(t) if has_menu => t.get(),
                        _ if has_menu => menu_title.to_string(),
                        _ => switch_title.get().to_string(),
                    };
                    off::title(state, title, bottom_off())
                }
                on:click=move |ev: web_sys::MouseEvent| {
                    if off::refused(state, &ev, bottom_off) {
                        return;
                    }
                    toggle_menu.unwrap_or(toggle).run(());
                }
            >
                {move || alert.and_then(|a| a.get()).map(|_| view! {
                    <span class="switch-btn-alert" aria-hidden="true">"!"</span>
                })}
                <span class="switch-btn-value-text fit-text" data-fit-max="11" data-fit-min="8">
                    {move || value.get()}
                </span>
                {has_menu.then(|| view! { <span class="switch-btn-caret">{"\u{25BE}"}</span> })}
            </button>

            // Portalled under <body> and placed against the viewport, so a
            // scrolling bar cannot clip the menu (see popup.rs).
            {children.map(|children| view! {
                <PopupPanel
                    is_open=is_open
                    anchor=row_ref
                    preferred_side=Side::Below
                    preferred_align=preferred_align
                    extra_style=panel_style
                >
                    {children()}
                </PopupPanel>
            })}
        </div>
    }
}

/// A heading row inside a settings menu with the same switch as the bar
/// control: the section's name on the left, its on/off switch on the right.
#[component]
pub fn SwitchRow(
    name: &'static str,
    #[prop(into)] on: Signal<bool>,
    /// Why the switch is off (dimmed), or None: a rule from `crate::off`.
    #[prop(into, default = Signal::stored(None))]
    off: Signal<Option<Off>>,
    toggle: Callback<()>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    view! {
        <button
            class="switch-row"
            class:on=move || on.get()
            class:disabled=move || off.get().is_some()
            role="switch"
            aria-checked=move || on.get().to_string()
            aria-disabled=move || off::aria(off.get())
            title=move || off.get().map(|reason| off::title(state, "", Some(reason)))
            on:click=move |ev: web_sys::MouseEvent| {
                if !off::refused(state, &ev, || off.get()) {
                    toggle.run(());
                }
            }
        >
            <span class="switch-row-name">{name}</span>
            <span class="switch-mark"></span>
        </button>
    }
}
