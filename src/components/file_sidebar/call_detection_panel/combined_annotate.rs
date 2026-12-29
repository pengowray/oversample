//! The "Keep as annotations" fold of Birds and bats: the boxes it found
//! (`classifier::combined::found_boxes_in`) kept as annotations, each with its
//! time and frequency range, tagged `#auto=birds-and-bats` so the next Keep
//! replaces them (`crate::kept::current::keep_combined`). Before an Analyse of a
//! recording, the birds that the live mic heard during it are kept instead, as
//! BirdNET+ V3.0's own results are.

use super::annotate::annotate_body;
use super::listed::{keep_note, unfinished_note, Listed};
use super::parts::Fold;
use super::{count, event_target_checked};
use crate::classifier::Method;
use crate::kept::current::{
    birds_before_analyse, classifier_to_keep, combined_to_keep, keep_combined,
};
use crate::state::AppState;
use leptos::prelude::*;

/// The fold, for the current file; nothing before there is anything to keep.
pub(super) fn annotate_fold(
    state: AppState,
    listed: ReadSignal<Listed>,
) -> impl IntoView {
    // Shared with the Keep button of the Call detection results overlay row.
    let noise = RwSignal::from(crate::kept::options::combined_noise());
    let to_keep = Memo::new(move |_| combined_to_keep(state));
    let found = Memo::new(move |_| to_keep.with(|k| k.count > 0 || k.only_noise));
    let count_kept = move || to_keep.with(|k| k.count);
    let title = Signal::derive(|| "Keep as annotations".to_string());
    let body = move || {
        view! {
            <div class="detection-annotate-row">
                <label class="setting-label">
                    <input
                        type="checkbox"
                        prop:checked=move || noise.get()
                        on:change=move |ev| noise.set(event_target_checked(&ev))
                    />
                    " Include noise"
                </label>
            </div>
            {move || {
                let text = if count_kept() == 0 {
                    Some("Only noise to keep. Turn on \"Include noise\" to keep it.".to_string())
                } else {
                    to_keep.with(|k| k.replaces_note(state))
                };
                text.map(|text| view! {
                        <div class="detection-status-note detection-annotate-row">{text}</div>
                    })
            }}
            {keep_note(listed, to_keep)}
            <button
                class="psd-btn cd-add-btn"
                disabled=move || count_kept() == 0
                on:click=move |_| {
                    if let Some(kept) = keep_combined(state) {
                        state.show_info_toast(kept.toast(state, "kept"));
                    }
                }
            >{move || match count_kept() {
                0 => "Keep as annotations".to_string(),
                n => format!("Keep as {}", count(n, "annotation", "annotations")),
            }}</button>
            {unfinished_note(to_keep)}
        }
    };
    let birds_only = Memo::new(move |_| birds_before_analyse(state));
    let birds = move || {
        let method = Method::BirdNetV3;
        let to_keep = Memo::new(move |_| classifier_to_keep(state, method));
        view! {
            {keep_note(listed, to_keep)}
            {annotate_body(state, method, to_keep)}
        }
    };
    move || {
        let birds_only = birds_only.get();
        (birds_only || found.get()).then(|| {
            view! {
                <div class="cd-folds">
                    <Fold name="combined-annotate" title=title>
                        {if birds_only { birds().into_any() } else { body().into_any() }}
                    </Fold>
                </div>
            }
        })
    }
}
