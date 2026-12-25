//! The download of the beat model, under the "Beats" switch in the Show menu.

use crate::classifier::store::text;
use crate::classifier::{ClassifierError, DownloadStatus};
use crate::sound_models::bars;
use crate::source_layers::download_error_detail;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_ipc::classifier::catalog::BEATS;

fn ask_to_delete(size: &str) -> bool {
    let question = format!(
        "Delete the beat model ({size}) from this device? Beats in recordings are then less accurate."
    );
    web_sys::window()
        .and_then(|w| w.confirm_with_message(&question).ok())
        .unwrap_or(false)
}

#[component]
pub(super) fn BeatModel() -> impl IntoView {
    let state = expect_context::<AppState>();
    let size = text::size(BEATS.size);
    move || {
        let size = size.clone();
        let line = match bars::download_status(state) {
            Some(DownloadStatus::Downloading { fraction }) => {
                let percent = (fraction * 100.0).round().clamp(0.0, 100.0) as u32;
                view! { <span>{text::downloading(percent)}</span> }.into_any()
            }
            Some(DownloadStatus::Downloaded) => {
                let line = format!("Beat model on this device, {size}. ");
                view! {
                    <span>{line}</span>
                    <button
                        class="detection-link-btn"
                        role="menuitem"
                        on:click=move |_| {
                            if ask_to_delete(&size) {
                                bars::delete(state);
                            }
                        }
                    >"Delete"</button>
                }
                .into_any()
            }
            other => {
                let error = match &other {
                    Some(DownloadStatus::Failed(e)) => {
                        let what = match e {
                            ClassifierError::Storage { .. } => "saved or deleted",
                            _ => "downloaded",
                        };
                        let why = download_error_detail(e);
                        let why = why.trim_end_matches('.');
                        Some(format!(
                            "Sorry, the beat model could not be {what}: {why}. "
                        ))
                    }
                    _ => None,
                };
                let note = "Beat model: more accurate in recordings, and rings swell most on the first beat of a bar. ";
                view! {
                    <span>{error.unwrap_or_else(|| note.into())}</span>
                    <button
                        class="detection-link-btn"
                        role="menuitem"
                        on:click=move |_| bars::download(state)
                    >{format!("Download ({size})")}</button>
                }
                .into_any()
            }
        };
        view! { <div class="line-beat-model">{line}</div> }
    }
}
