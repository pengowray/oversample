//! The "Keep as annotations" fold: the windows Analyse found, kept as
//! annotations.

use super::count;
use crate::classifier::{summary, Method};
use crate::state::AppState;
use leptos::prelude::*;

/// Keep the windows at or above the minimum confidence, of the channels now
/// chosen, as annotations, in place of the ones this method (and region)
/// made before.
fn keep_annotations(state: AppState, method: Method) {
    if let Some(kept) = crate::kept::current::keep_classifier(state, method) {
        state.show_info_toast(kept.toast(state, "kept"));
    }
}

/// The inside of the "Keep as annotations" fold: one per window or merged,
/// what keeping replaces, and the button.
pub(super) fn annotate_body(
    state: AppState,
    method: Method,
    current_file: Memo<Option<u64>>,
    merge: RwSignal<bool>,
    to_add: Memo<(usize, String)>,
) -> impl IntoView {
    let note = move || {
        let (n, tag) = to_add.get();
        current_file.get()?;
        if n == 0 {
            return None;
        }
        let (existing, made_at) =
            crate::kept::existing(state, |a| summary::has_auto_tag(a, &tag));
        crate::kept::replaces_note(state, existing, made_at.as_deref(), &format!("#auto={tag}")).map(
            |text| view! { <div class="detection-status-note detection-annotate-row">{text}</div> },
        )
    };
    let option = move |value: bool, label: &'static str| {
        view! {
            <label class="setting-label detection-radio">
                <input
                    type="radio"
                    name="classifier-annotate-merge"
                    prop:checked=move || merge.get() == value
                    on:change=move |_| merge.set(value)
                />
                {label}
            </label>
        }
    };
    view! {
        <div class="detection-annotate-row detection-radio-group">
            {option(false, "One per window")}
            {option(true, "Merge neighbours")}
        </div>
        {note}
        <button
            class="psd-btn cd-add-btn"
            disabled=move || to_add.get().0 == 0
            on:click=move |_| keep_annotations(state, method)
        >{move || match to_add.get().0 {
            0 => "Keep as annotations".to_string(),
            n => format!("Keep as {}", count(n, "annotation", "annotations")),
        }}</button>
    }
}
