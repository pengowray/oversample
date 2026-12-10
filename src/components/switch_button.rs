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
    /// Greys out the whole control and ignores presses (no file loaded).
    #[prop(into)]
    disabled: Signal<bool>,
    /// The switch alone cannot be changed (live gain is always applied).
    /// The bottom row still opens the menu.
    #[prop(optional, into)]
    switch_locked: Option<Signal<bool>>,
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
    /// Why the control is off, shown on the second line of both rows'
    /// tooltips while `disabled`. Empty: no reason given. The default is
    /// `off_reason::NO_RECORDING`, the reason most switches are off.
    #[prop(into, default = crate::components::off_reason::NO_RECORDING.into())]
    off_reason: Signal<&'static str>,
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
    // A row's tooltip, with the reason the control is off on a second line.
    let with_off = move |title: String| {
        let reason = off_reason.get();
        if disabled.get() && !reason.is_empty() {
            crate::components::off_reason::with_reason(&title, reason)
        } else {
            title
        }
    };
    let is_open = is_open.unwrap_or_else(|| Signal::derive(|| false));
    let locked = move || switch_locked.is_some_and(|s| s.get());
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
            class:disabled=move || disabled.get()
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
                class:locked=locked
                role="switch"
                aria-checked=move || on.get().to_string()
                aria-disabled=move || disabled.get().then_some("true")
                title=move || with_off(switch_title.get().to_string())
                on:click=move |_: web_sys::MouseEvent| {
                    if !disabled.get_untracked() && !locked() {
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
                aria-disabled=move || disabled.get().then_some("true")
                title=move || {
                    if let Some(a) = alert.and_then(|a| a.get()) {
                        return a;
                    }
                    with_off(match value_title {
                        Some(t) if has_menu => t.get(),
                        _ if has_menu => menu_title.to_string(),
                        _ => switch_title.get().to_string(),
                    })
                }
                on:click=move |_: web_sys::MouseEvent| {
                    if disabled.get_untracked() {
                        return;
                    }
                    match toggle_menu {
                        Some(toggle_menu) => toggle_menu.run(()),
                        None if !locked() => toggle.run(()),
                        None => {}
                    }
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
    toggle: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            class="switch-row"
            class:on=move || on.get()
            role="switch"
            aria-checked=move || on.get().to_string()
            on:click=move |_: web_sys::MouseEvent| toggle.run(())
        >
            <span class="switch-row-name">{name}</span>
            <span class="switch-mark"></span>
        </button>
    }
}
