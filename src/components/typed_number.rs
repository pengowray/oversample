//! The typed field after a slider (`FactorRow`, `KhzRow`).

use leptos::prelude::*;

/// A short text field for a number. Enter sets what was typed and leaves the
/// field, so that the next Space plays; Escape leaves it as it was.
#[component]
pub(crate) fn TypedNumber<F>(
    id: &'static str,
    #[prop(into)] title: Signal<&'static str>,
    /// The setting, as the field shows it.
    #[prop(into)]
    text: Signal<String>,
    /// Called with the text the user typed. Text it does not understand it
    /// ignores: the field then shows the setting again.
    set: F,
) -> impl IntoView
where
    F: Fn(&str) + Copy + 'static,
{
    let input = NodeRef::<leptos::html::Input>::new();
    // `prop:value` does not update when the setting stays the same, so text
    // that was limited or not understood would stay on screen.
    let show_setting = move || {
        if let Some(el) = input.get_untracked() {
            el.set_value(&text.get_untracked());
        }
    };
    let on_key = move |ev: web_sys::KeyboardEvent| {
        match ev.key().as_str() {
            "Enter" => {}
            "Escape" => show_setting(),
            _ => return,
        }
        ev.prevent_default();
        if let Some(el) = input.get_untracked() {
            let _ = el.blur();
        }
    };
    view! {
        <input type="text" id=id class="factor-input"
            node_ref=input
            title=title
            inputmode="decimal"
            prop:value=text
            on:change=move |ev: web_sys::Event| {
                set(&event_target_value(&ev));
                show_setting();
            }
            on:keydown=on_key
            on:focus=move |_| if let Some(el) = input.get_untracked() { el.select() }
        />
    }
}
