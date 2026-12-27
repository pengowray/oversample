// A button that says why it is off.

use leptos::prelude::*;

use crate::off::{self, Off};
use crate::state::AppState;

/// A plain button with a rule from `crate::off`: while it is off it is dimmed,
/// refuses presses, and shows the reason in its tooltip and, after a tap, in a
/// bubble.
#[component]
pub fn OffButton(
    /// CSS class. While the button is off it also has the class `disabled`.
    #[prop(into)]
    class: Signal<String>,
    /// What the button does.
    #[prop(into, default = Signal::stored(String::new()))]
    title: Signal<String>,
    /// Why the button is off, or None while it is on.
    #[prop(into)]
    off: Signal<Option<Off>>,
    /// Off, and its label or the text beside it already says why (work that is
    /// running).
    #[prop(into, default = Signal::stored(false))]
    disabled: Signal<bool>,
    /// ARIA role, for one of a group of choices: "radio", with `checked`.
    #[prop(optional)]
    role: Option<&'static str>,
    #[prop(into, default = Signal::stored(None))] checked: Signal<Option<bool>>,
    on_press: Callback<web_sys::MouseEvent>,
    children: Children,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    view! {
        <button
            class=move || format!("{}{}", class.get(), off::class(off.get()))
            aria-disabled=move || off::aria(off.get())
            disabled=disabled
            role=role
            aria-checked=move || checked.get().map(|on| on.to_string())
            title=move || {
                let title = off::title(state, title.get(), off.get());
                (!title.is_empty()).then_some(title)
            }
            on:click=move |ev: web_sys::MouseEvent| {
                if off::refused(state, &ev, || off.get()) {
                    // A menu that the button is in stays open under the bubble.
                    ev.stop_propagation();
                } else {
                    on_press.run(ev);
                }
            }
        >
            {children()}
        </button>
    }
}
