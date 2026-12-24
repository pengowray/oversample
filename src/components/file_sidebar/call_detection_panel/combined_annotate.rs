//! The "Keep as annotations" fold of Birds and bats: the boxes it found
//! (`classifier::combined::found_boxes`) kept as annotations, each with its
//! time and frequency range, tagged `#auto=birds-and-bats` so the next Keep
//! replaces them (`crate::kept::current::keep_combined`).

use super::listed::{keep_note, Listed};
use super::parts::Fold;
use super::{count, event_target_checked};
use crate::classifier::summary::has_auto_tag;
use crate::kept::current::{combined_count, keep_combined};
use crate::kept::makers::BIRDS_AND_BATS_ID;
use crate::state::AppState;
use leptos::prelude::*;

/// The fold, for the current file; nothing before anything is found.
pub(super) fn annotate_fold(
    state: AppState,
    current_file: Memo<Option<u64>>,
    listed: ReadSignal<Listed>,
) -> impl IntoView {
    // Shared with the Keep button of the Call detection results overlay row.
    let noise = RwSignal::from(crate::kept::options::combined_noise());
    let found = Memo::new(move |_| {
        current_file
            .get()
            .is_some_and(|f| !crate::classifier::combined::found_boxes(state, f).is_empty())
    });
    let to_add = Memo::new(move |_| combined_count(state));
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
                let text = if to_add.get() == 0 {
                    Some("Only noise to keep. Turn on \"Include noise\" to keep it.".to_string())
                } else {
                    let (e, made_at) =
                        crate::kept::existing(state, |a| has_auto_tag(a, BIRDS_AND_BATS_ID));
                    crate::kept::replaces_note(state, e, made_at.as_deref(), &format!("#auto={BIRDS_AND_BATS_ID}"))
                };
                text.map(|text| view! {
                        <div class="detection-status-note detection-annotate-row">{text}</div>
                    })
            }}
            {keep_note(listed)}
            <button
                class="psd-btn cd-add-btn"
                disabled=move || to_add.get() == 0
                on:click=move |_| {
                    if let Some(kept) = keep_combined(state) {
                        state.show_info_toast(kept.toast(state, "kept"));
                    }
                }
            >{move || match to_add.get() {
                0 => "Keep as annotations".to_string(),
                n => format!("Keep as {}", count(n, "annotation", "annotations")),
            }}</button>
        }
    };
    move || {
        found.get().then(|| {
            view! {
                <div class="cd-folds">
                    <Fold name="combined-annotate" title=title>{body()}</Fold>
                </div>
            }
        })
    }
}
