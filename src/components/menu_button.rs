//! A button that opens a menu under it, with the keys of a native menu.
//!
//! The menu is a [`PopupPanel`], so it can be wider than a sidebar. Its
//! options are buttons with `role="option"`; one that chooses something calls
//! [`MenuOpen::close`], which it gets from the context.

use crate::components::popup::{Align, PopupPanel, Side};
use leptos::context::Provider;
use leptos::prelude::*;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, KeyboardEvent};

/// The menu that an option is in.
#[derive(Clone, Copy)]
pub struct MenuOpen {
    open: RwSignal<bool>,
    anchor: NodeRef<leptos::html::Div>,
}

impl MenuOpen {
    /// Close the menu and give the keyboard focus back to its button.
    pub fn close(self) {
        self.open.set(false);
        let button = self
            .anchor
            .get_untracked()
            .and_then(|a| a.query_selector("button").ok().flatten())
            .and_then(|b| b.dyn_into::<HtmlElement>().ok());
        if let Some(button) = button {
            let _ = button.focus();
        }
    }
}

fn focused() -> Option<Element> {
    web_sys::window()?.document()?.active_element()
}

/// Move the focus `by` options.
fn step_focus(menu: &Element, by: i32) {
    // The choices, and any other button under them.
    let Ok(options) = menu.query_selector_all("button") else {
        return;
    };
    let now = focused();
    let count = options.length() as i32;
    let at =
        (0..count).find(|&i| options.get(i as u32).as_ref() == now.as_ref().map(|f| f.as_ref()));
    let to = at.map_or(0, |i| (i + by).clamp(0, count - 1));
    let option = options
        .get(to as u32)
        .and_then(|o| o.dyn_into::<HtmlElement>().ok());
    if let Some(option) = option {
        let _ = option.focus();
    }
}

#[component]
pub fn MenuButton(
    /// Class of the button.
    class: &'static str,
    /// Class of the menu, after `layer-panel`. No other menu may have it.
    menu_class: &'static str,
    /// What the menu is for, for screen readers and the tooltip.
    #[prop(into)]
    title: Signal<String>,
    /// `listbox` for a choice, `menu` for switches that leave it open.
    #[prop(default = "listbox")]
    role: &'static str,
    /// Where the menu opens if there is room, and which of its sides stays in
    /// line with the button's.
    #[prop(default = Side::Below)]
    side: Side,
    #[prop(default = Align::Start)]
    align: Align,
    /// The button's content.
    label: ChildrenFn,
    /// The menu's content.
    children: ChildrenFn,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let anchor = NodeRef::<leptos::html::Div>::new();
    let menu = MenuOpen { open, anchor };
    let selector = format!(".{menu_class}");
    let find_menu = {
        let selector = selector.clone();
        move || {
            web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.query_selector(&selector).ok().flatten())
        }
    };
    // In the capture phase, so that a press whose handler stops the event (the
    // title bar of a picture-in-picture box) closes the menu too.
    let outside = Closure::<dyn Fn(web_sys::PointerEvent)>::new({
        let selector = selector.clone();
        move |ev: web_sys::PointerEvent| {
            if open.try_get_untracked() != Some(true) {
                return;
            }
            let target = ev.target().and_then(|t| t.dyn_into::<Element>().ok());
            let inside = target.is_some_and(|el| {
                el.closest(&selector).ok().flatten().is_some()
                    || anchor
                        .get_untracked()
                        .is_some_and(|a| a.contains(Some(el.as_ref())))
            });
            if !inside {
                open.try_set(false);
            }
        }
    });
    let press = outside.as_ref().unchecked_ref::<js_sys::Function>().clone();
    let _ = window().add_event_listener_with_callback_and_bool("pointerdown", &press, true);
    let listener = StoredValue::new_local((outside, press));
    on_cleanup(move || {
        listener.try_with_value(|(_, press)| {
            let _ = window().remove_event_listener_with_callback_and_bool("pointerdown", press, true);
        });
    });
    let on_key = {
        let find_menu = find_menu.clone();
        move |ev: KeyboardEvent| {
            let by = match ev.key().as_str() {
                "Escape" | "Tab" if open.get_untracked() => {
                    menu.close();
                    0
                }
                "ArrowDown" => 1,
                "ArrowUp" => -1,
                _ => return,
            };
            ev.prevent_default();
            ev.stop_propagation();
            if by == 0 {
                return;
            }
            if !open.get_untracked() {
                open.set(true);
            } else if let Some(menu) = find_menu() {
                step_focus(&menu, by);
            }
        }
    };
    // The menu is at the end of the page, far from the button in the tab
    // order, and hidden until it has been placed, one frame after it opens.
    Effect::new(move |_| {
        if !open.get() {
            return;
        }
        let find_menu = find_menu.clone();
        leptos::task::spawn_local(async move {
            crate::web_util::sleep_ms(50).await;
            let option = find_menu().and_then(|m| {
                m.query_selector("[aria-selected=true]")
                    .ok()
                    .flatten()
                    .or_else(|| m.query_selector("button").ok().flatten())
            });
            if let Some(option) = option.and_then(|o| o.dyn_into::<HtmlElement>().ok()) {
                let _ = option.focus();
            }
        });
    });
    let panel_class: &'static str =
        Box::leak(format!("layer-panel menu-button-panel {menu_class}").into_boxed_str());
    let children = StoredValue::new(children);
    let menu_key = on_key.clone();
    view! {
        <div node_ref=anchor class="menu-button">
            <button
                class=class
                aria-haspopup=role
                aria-expanded=move || open.get().to_string()
                title=move || title.get()
                on:click=move |_| open.update(|o| *o = !*o)
                on:keydown=on_key
            >
                {label()}
                <span class="menu-button-caret" aria-hidden="true"></span>
            </button>
        </div>
        <PopupPanel
            is_open=Signal::derive(move || open.get())
            anchor=anchor
            preferred_side=side
            preferred_align=align
            class=panel_class
        >
            <div role=role aria-label=move || title.get() on:keydown=menu_key.clone()>
                <Provider value=menu>{children.with_value(|c| c())}</Provider>
            </div>
        </PopupPanel>
    }
}
