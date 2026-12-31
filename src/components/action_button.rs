//! Action button: the bar control for something to do that has options (Play, Mark,
//! Monitor, Record).
//!
//!   ┌───────────────┐
//!   │ ▶ Play        │  top row: the action.
//!   ├───────────────┤
//!   │ From here   ▾ │  bottom row: the option in use. It only opens the menu.
//!   └───────────────┘
//!
//! It has the look and the classes of `SwitchButton`, which is for something that is on or
//! off. The width is fixed by CSS, so that a text that changes moves nothing.

use crate::components::icons::Icon;
use crate::components::layer_panel::close_when_off;
use crate::components::popup::{Align, PopupPanel, Side};
use crate::off::{self, Off};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::leptos_dom::helpers::TimeoutHandle;
use leptos::prelude::*;
use std::time::Duration;
use web_sys::{MouseEvent, PointerEvent};

/// How long a press is held for `hold`.
const HOLD: Duration = Duration::from_millis(400);

#[component]
pub fn ActionButton(
    /// Class of the whole control.
    class: &'static str,
    /// Class of the top row, which tests, the tutorial and shortcut keys look for.
    #[prop(into)]
    top_class: Signal<String>,
    /// Class of the bottom row.
    #[prop(default = "")]
    menu_class: &'static str,
    #[prop(into)] icon: Signal<Option<Icon>>,
    /// The action's name.
    #[prop(into)]
    name: Signal<String>,
    /// A short word at the right of the top row (the playback mode, on Play).
    #[prop(into, default = Signal::stored(String::new()))]
    tag: Signal<String>,
    /// Marks `tag` with the amber line of a mode that can't be heard.
    #[prop(into, default = Signal::stored(false))]
    tag_warning: Signal<bool>,
    /// What the action does goes on now: the top row is lit.
    #[prop(into, default = Signal::stored(false))]
    on: Signal<bool>,
    /// The press is still being carried out: a spinner takes the icon's place.
    #[prop(into, default = Signal::stored(false))]
    busy: Signal<bool>,
    #[prop(into)] title: Signal<String>,
    press: Callback<()>,
    /// Called in place of `press` for a press of 0.4 s.
    #[prop(optional)]
    hold: Option<Callback<()>>,
    /// Why the action is off: a rule from `crate::off`.
    #[prop(into, default = Signal::stored(None))]
    off: Signal<Option<Off>>,
    /// The option in use.
    #[prop(into)]
    value: Signal<String>,
    /// Drawn before `value`.
    #[prop(optional)]
    value_mark: Option<ViewFn>,
    #[prop(into)] menu_title: Signal<String>,
    #[prop(into, default = Signal::stored(None))] menu_off: Signal<Option<Off>>,
    #[prop(into)] is_open: Signal<bool>,
    toggle_menu: Callback<()>,
    #[prop(default = Align::Start)] align: Align,
    #[prop(default = "")] panel_style: &'static str,
    children: ChildrenFn,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let row = NodeRef::<leptos::html::Div>::new();
    let timer = StoredValue::new(None::<TimeoutHandle>);
    // The press was held, so the click that ends it does nothing.
    let was_held = StoredValue::new(false);
    close_when_off(is_open, menu_off, toggle_menu);
    let cancel = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    on_cleanup(cancel);
    let down = move |ev: PointerEvent| {
        cancel();
        was_held.set_value(false);
        let Some(hold) = hold.filter(|_| ev.button() == 0) else {
            return;
        };
        if untrack(|| off.get()).is_some() {
            return;
        }
        let began = js_sys::Date::now();
        let fire = move || {
            if was_held.try_update_value(|h| *h = true).is_some() {
                state.mic.gesture_start_ms().set(Some(began));
                hold.run(());
            }
        };
        timer.set_value(set_timeout_with_handle(fire, HOLD).ok());
    };
    view! {
        <div
            node_ref=row
            class=format!("switch-btn action-btn {class}")
            class:on=move || on.get()
            class:open=move || is_open.get()
        >
            <button
                class=move || format!("switch-btn-top {}{}", top_class.get(), off::class(off.get()))
                class:active=on
                aria-disabled=move || off::aria(off.get())
                aria-busy=move || busy.get().then_some("true")
                title=move || off::title(state, title.get(), off.get())
                on:keydown=crate::web_util::no_key_repeat
                on:pointerdown=down
                on:pointerup=move |_| cancel()
                on:pointerleave=move |_| cancel()
                on:pointercancel=move |_| cancel()
                on:contextmenu=move |ev: MouseEvent| {
                    // A finger held on the button.
                    if hold.is_some() {
                        ev.prevent_default();
                    }
                }
                on:click=move |ev: MouseEvent| {
                    if was_held.get_value() {
                        was_held.set_value(false);
                    } else if !off::refused(state, &ev, || off.get()) {
                        if is_open.get_untracked() {
                            toggle_menu.run(());
                        }
                        press.run(());
                    }
                }
            >
                {move || if busy.get() {
                    Some(view! { <span class="find-spinner" aria-hidden="true"></span> }.into_any())
                } else {
                    icon.get().map(|kind| view! { <Icon kind=kind/> }.into_any())
                }}
                <span class="action-btn-name">{move || name.get()}</span>
                {move || Some(tag.get()).filter(|t| !t.is_empty()).map(|tag| view! {
                    <span class="action-btn-tag" class:inaudible-warning=move || tag_warning.get()>
                        {tag}
                    </span>
                })}
            </button>
            <button
                class=move || format!("switch-btn-value {menu_class}{}", off::class(menu_off.get()))
                aria-haspopup="true"
                aria-expanded=move || is_open.get().to_string()
                aria-disabled=move || off::aria(menu_off.get())
                title=move || off::title(state, menu_title.get(), menu_off.get())
                on:click=move |ev: MouseEvent| {
                    if !off::refused(state, &ev, || menu_off.get()) {
                        toggle_menu.run(());
                    }
                }
            >
                {value_mark.map(|v| v.run())}
                <span class="switch-btn-value-text fit-text" data-fit-max="11" data-fit-min="9">
                    {move || value.get()}
                </span>
                <span class="switch-btn-caret">{"\u{25BE}"}</span>
            </button>
            <PopupPanel
                is_open=is_open
                anchor=row
                preferred_side=Side::Above
                preferred_align=align
                extra_style=panel_style
            >
                {children()}
            </PopupPanel>
        </div>
    }
}
