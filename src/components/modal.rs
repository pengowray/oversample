//! The app's dialog window: a backdrop, a title row with a close button, and
//! one set of rules for closing. Every dialog window of the app uses it but
//! these, which call [`close_on_back`] themselves:
//! - the map picker (`map_pick.rs`), which opens over the Recordings library;
//! - "Ready to record" (`app.rs`), where the R, L and Space keys still work;
//! - About (`toolbar.rs`), which has no title row.
//!
//! A `Modal` closes (it calls `on_close`) on:
//! - its close button;
//! - Escape, also while one of its inputs has the focus. With two open, only
//!   the one opened last closes;
//! - a click on the backdrop. When the mouse button went down inside the
//!   window (a slider drag, a text selection) and came up over the backdrop,
//!   the window stays open;
//! - the phone's Back gesture or button, and the browser's Back
//!   ([`close_on_back`], [`back_pressed`]).
//!
//! While a `Modal` is open the app's keyboard shortcuts do nothing
//! ([`any_open`], checked in `app.rs`).
//!
//! CSS (style.css, "Modal"): `.modal-overlay`, `.modal-dialog`,
//! `.modal-header`, `.modal-title`, `.modal-close`, and `.modal-body` for
//! padded content that scrolls, `.modal-actions` for a row of buttons at the
//! foot of a short message.

use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

thread_local! {
    /// The open modals, in the order they opened. The last one is on top.
    static OPEN: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: Cell<u32> = const { Cell::new(0) };
    /// What Back closes, in the order the dialogs opened. The last one goes
    /// first.
    static ON_BACK: RefCell<Vec<(u32, Callback<()>)>> = const { RefCell::new(Vec::new()) };
}

fn next_id() -> u32 {
    NEXT_ID.with(|next| {
        let id = next.get();
        next.set(id.wrapping_add(1));
        id
    })
}

/// Makes Back (the phone's Back gesture or button, the browser's Back) run
/// `close` while the calling component is mounted. Call it in the component
/// of a dialog that is not a [`Modal`]; a `Modal` calls it itself. With
/// several open, Back closes the one mounted last.
pub fn close_on_back(close: Callback<()>) {
    let id = next_id();
    ON_BACK.with(|on_back| on_back.borrow_mut().push((id, close)));
    on_cleanup(move || {
        ON_BACK.with(|on_back| on_back.borrow_mut().retain(|(other, _)| *other != id));
    });
}

/// For the `popstate` listener in `app.rs`: closes the dialog opened last and
/// returns true, or returns false when no dialog is open.
pub fn back_pressed() -> bool {
    let Some(close) = ON_BACK.with(|on_back| on_back.borrow().last().map(|(_, c)| *c)) else {
        return false;
    };
    close.run(());
    true
}

/// True while at least one [`Modal`] is open.
pub fn any_open() -> bool {
    OPEN.with(|open| !open.borrow().is_empty())
}

/// A dialog window over the page.
///
/// - `title`: text of the title row, and the dialog's accessible name.
/// - `on_close`: called for the close button, Escape, Back and a backdrop
///   click. It must hide the modal (unmount this component).
/// - `class`: extra classes for the window, for its size.
/// - `overlay_class`: extra classes for the backdrop, for where the window sits.
/// - `icon`: drawn before the title, in the title row.
/// - `header`: more of the title row, between the title and the close button.
#[component]
pub fn Modal(
    #[prop(into)] title: TextProp,
    #[prop(into)] on_close: Callback<()>,
    #[prop(optional)] class: &'static str,
    #[prop(optional)] overlay_class: &'static str,
    #[prop(optional, into)] icon: Option<ViewFn>,
    #[prop(optional, into)] header: Option<ViewFn>,
    children: Children,
) -> impl IntoView {
    let id = next_id();
    OPEN.with(|open| open.borrow_mut().push(id));
    close_on_back(on_close);

    // Escape. The listener is on the window in the bubble phase, so a control
    // inside the modal that uses Escape itself (the Xeno-canto search box
    // clears its text) handles the key first and stops it there, and Escape
    // works when the focus is outside the modal. Every open modal has this
    // listener: only the top one acts, and it marks the event handled so the
    // modal under it stays open.
    let escape =
        Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
            if ev.key() != "Escape" || ev.default_prevented() {
                return;
            }
            if OPEN.with(|open| open.borrow().last() == Some(&id)) {
                ev.prevent_default();
                on_close.run(());
            }
        });
    let escape_fn: js_sys::Function = escape.as_ref().clone().unchecked_into();
    if let Some(window) = web_sys::window() {
        let _ = window.add_event_listener_with_callback("keydown", &escape_fn);
    }
    let escape = StoredValue::new_local(Some(escape));
    on_cleanup(move || {
        OPEN.with(|open| open.borrow_mut().retain(|&other| other != id));
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback("keydown", &escape_fn);
        }
        escape.try_update_value(|e| e.take());
    });

    // A click on the backdrop closes the modal only when the mouse button
    // also went down on the backdrop. After a slider is dragged and let go
    // outside the window, the browser sends the click to the backdrop.
    let pressed_backdrop = StoredValue::new(false);
    let on_backdrop = |ev: &web_sys::MouseEvent| ev.target() == ev.current_target();

    // Keyboard focus moves into the window when it opens, so Tab goes to its
    // controls first and not to the page under it. A control inside that
    // already took the focus keeps it.
    let window_ref = NodeRef::<leptos::html::Div>::new();
    Effect::new(move || {
        let Some(el) = window_ref.get() else { return };
        let active = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.active_element());
        if !active.is_some_and(|a| el.contains(Some(&a))) {
            let _ = el.focus();
        }
    });

    let label = title.clone();
    view! {
        <div
            class=format!("modal-overlay {overlay_class}")
            on:mousedown=move |ev: web_sys::MouseEvent| pressed_backdrop.set_value(on_backdrop(&ev))
            on:click=move |ev: web_sys::MouseEvent| {
                if on_backdrop(&ev) && pressed_backdrop.get_value() {
                    on_close.run(());
                }
            }
        >
            <div
                class=format!("modal-dialog {class}")
                role="dialog"
                aria-modal="true"
                aria-label=move || label.get().to_string()
                tabindex="-1"
                node_ref=window_ref
            >
                <div class="modal-header">
                    <span class="modal-title">
                        {icon.map(|icon| icon.run())}
                        {move || title.get().to_string()}
                    </span>
                    {header.map(|header| header.run())}
                    <button
                        class="modal-close"
                        title="Close"
                        aria-label="Close"
                        on:click=move |_| on_close.run(())
                    >{"\u{00D7}"}</button>
                </div>
                {children()}
            </div>
        </div>
    }
}
