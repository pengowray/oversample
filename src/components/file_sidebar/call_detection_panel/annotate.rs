//! The "Keep as annotations" fold: the windows Analyse found, kept as
//! annotations.

use super::count;
use super::listed::unfinished_note;
use crate::classifier::Method;
use crate::kept::current::ToKeep;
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
    to_keep: Memo<ToKeep>,
) -> impl IntoView {
    let note = move || {
        let text = to_keep.with(|k| k.replaces_note(state))?;
        Some(view! { <div class="detection-status-note detection-annotate-row">{text}</div> })
    };
    let count_kept = move || to_keep.with(|k| k.count);
    let merge = RwSignal::from(crate::kept::options::merge(method));
    let option = move |value: bool, label: &'static str| {
        view! {
            <label class="setting-label detection-radio">
                <input
                    type="radio"
                    name="classifier-annotate-merge"
                    prop:checked=move || to_keep.with(|k| k.merges) == value
                    on:change=move |_| merge.set(Some(value))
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
            disabled=move || count_kept() == 0
            on:click=move |_| keep_annotations(state, method)
        >{move || match count_kept() {
            0 => "Keep as annotations".to_string(),
            n => format!("Keep as {}", count(n, "annotation", "annotations")),
        }}</button>
        {unfinished_note(to_keep)}
    }
}
