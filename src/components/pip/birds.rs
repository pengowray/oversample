//! The Birds heard box: the species that the live mic heard for the open track,
//! newest first, with a button to play each one's sound again
//! (`crate::birds_heard`). The live model runs while the box is open and the mic is
//! on. For a file, the box has the species that an Analyse found in it
//! (`components::birds_in_file`).

use super::{Frame, PipFrame};
use crate::classifier::{self, DownloadStatus};
use crate::components::accuracy_note::accuracy_note;
use crate::components::birds_heard::short_list;
use crate::components::birds_in_file::birds_in_file;
use crate::components::file_sidebar::mb;
use crate::live_embedding::{self, LiveStatus, BIRDS_BOX};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;

#[component]
pub(super) fn BirdsBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    // The box is about the live mic: no model runs for a recording.
    Effect::new(move |_| live_embedding::set_user(state, BIRDS_BOX, state.sound_in()));
    on_cleanup(move || live_embedding::set_user(state, BIRDS_BOX, false));
    classifier::refresh_downloads(state);
    let on_device = Memo::new(move |_| {
        let model = live_embedding::birds_model(state);
        state.classifier.downloads().with(|d| {
            (model.choice.files().iter())
                .all(|f| matches!(d.get(f.id), Some(DownloadStatus::Downloaded)))
        })
    });
    // Start once the model has been downloaded.
    Effect::new(move |_| {
        let ready = on_device.get();
        let waiting = (state.classifier.live()).with_untracked(|s| *s == LiveStatus::NeedsDownload);
        if ready && waiting {
            live_embedding::restart(state);
        }
    });
    let list = short_list(state);
    // The open file, when it is not the mic's.
    let file = Memo::new(move |_| {
        if state.timeline.active().with(Option::is_some) || state.mic_shown() {
            return None;
        }
        let at = state.library.current_index().get()?;
        state.library.files().with(|files| {
            let file = files.get(at)?;
            (!file.status.is_mic_only()).then_some(file.id)
        })
    });
    let instead = move || -> AnyView {
        let model = live_embedding::birds_model(state);
        let name = model.name;
        let downloading = state.classifier.downloads().with(|d| {
            (model.parts.iter())
                .any(|f| matches!(d.get(f.id), Some(DownloadStatus::Downloading { .. })))
        });
        if !state.sound_in() {
            return view! { <span>"Turn on Monitor to list the birds that the mic hears"</span> }
                .into_any();
        }
        let text = match state.classifier.live().get() {
            LiveStatus::NeedsDownload if downloading => format!("Downloading {name}\u{2026}"),
            LiveStatus::NeedsDownload => {
                let size: u64 = model.choice.files().iter().map(|f| f.size).sum();
                return view! {
                    <span>"Needs an AI model that names birds by their sound."</span>
                    <button
                        class="psd-btn"
                        title="One-time download"
                        on:click=move |_| classifier::download(state, model.choice)
                    >{format!("Download {name} ({})", mb(size))}</button>
                }
                .into_any();
            }
            LiveStatus::Failed(e) => format!("{name} stopped: {e}"),
            LiveStatus::Loading => format!("Loading {name}\u{2026}"),
            _ => "No birds yet".to_string(),
        };
        view! { <span>{text}</span> }.into_any()
    };
    view! {
        <PipFrame frame=frame>
            <div class="pip-picture pip-birds">
                {move || match (list(), file.get()) {
                    (Some(table), _) => view! { {table} {accuracy_note()} }.into_any(),
                    (None, Some(file)) => {
                        view! { {birds_in_file(state, file)} {accuracy_note()} }.into_any()
                    }
                    (None, None) => view! { <div class="pip-empty">{instead()}</div> }.into_any(),
                }}
            </div>
        </PipFrame>
    }
}
