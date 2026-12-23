//! "Synthetic recording": the dialog that makes a recording with the bat
//! voice synthesizer (`crate::bat_voice`) and opens it as a file.

use crate::bat_voice::{self, Species};
use crate::components::file_sidebar::load_named_bytes_id;
use crate::components::modal::Modal;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;

thread_local! {
    /// The species and phrase chosen last, for the next time the dialog opens.
    static LAST: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

#[derive(Clone, PartialEq)]
enum Status {
    Idle,
    /// Calls rendered, calls in all (0 of 0 before the first is done).
    Making(u32, u32),
    Failed(String),
}

#[component]
pub fn BatVoiceDialog() -> impl IntoView {
    let state = expect_context::<AppState>();
    let species = RwSignal::new(None::<Result<Vec<Species>, String>>);
    let chosen = RwSignal::new(String::new());
    let phrase = RwSignal::new(String::new());
    let status = RwSignal::new(Status::Idle);
    let close = move || state.dialogs.bat_voice_open().set(false);
    on_cleanup(bat_voice::stop);

    spawn_local(async move {
        let list = bat_voice::species().await;
        if let Some(first) = list.as_ref().ok().and_then(|l| l.first()) {
            let list = list.as_ref().unwrap();
            let (sp, ph) = LAST
                .with(|l| l.borrow().clone())
                .filter(|(id, _)| list.iter().any(|s| &s.id == id))
                .unwrap_or_else(|| {
                    (
                        first.id.clone(),
                        first.phrases.first().cloned().unwrap_or_default(),
                    )
                });
            chosen.set(sp);
            phrase.set(ph);
        }
        species.set(Some(list));
    });

    // the chosen species' phrases; a phrase it lacks falls back to its first
    let phrases = move || {
        species.with(|s| match s {
            Some(Ok(list)) => chosen.with(|id| {
                list.iter()
                    .find(|s| &s.id == id)
                    .map(|s| s.phrases.clone())
                    .unwrap_or_default()
            }),
            _ => Vec::new(),
        })
    };
    // the note of the chosen phrase, if it is not based on recordings of the species
    let note = move || {
        species.with(|s| match s {
            Some(Ok(list)) => chosen.with(|id| {
                let sp = list.iter().find(|s| &s.id == id)?;
                phrase.with(|p| {
                    sp.notes
                        .iter()
                        .find(|(name, _)| name == p)
                        .map(|(_, n)| n.clone())
                })
            }),
            _ => None,
        })
    };
    let making = move || matches!(status.get(), Status::Making(..));
    let on_species = move |ev: web_sys::Event| {
        chosen.set(event_target_value(&ev));
        let names = phrases();
        if !phrase.with_untracked(|p| names.contains(p)) {
            phrase.set(names.first().cloned().unwrap_or_default());
        }
    };

    let on_make = move |_| {
        if matches!(status.get_untracked(), Status::Making(..)) {
            return;
        }
        let (id, ph) = (chosen.get_untracked(), phrase.get_untracked());
        LAST.with(|l| *l.borrow_mut() = Some((id.clone(), ph.clone())));
        status.set(Status::Making(0, 0));
        spawn_local(async move {
            let made = match bat_voice::make(&id, &ph, move |done, total| {
                status.set(Status::Making(done, total))
            })
            .await
            {
                Ok(made) => made,
                Err(e) if e == bat_voice::STOPPED => return,
                Err(e) => return status.set(Status::Failed(e)),
            };
            // The model gives the same sound for the same species and phrase, so a recording
            // that is already open is selected again, not opened a second time.
            let open = state
                .library
                .files()
                .with_untracked(|f| f.iter().position(|f| f.name == made.file_name));
            if open.is_some() {
                state.library.current_index().set(open);
                state.dialogs.bat_voice_open().set(false);
                return;
            }
            let load_id = state.loading_start(&made.file_name);
            let result = load_named_bytes_id(
                made.file_name,
                &made.wav,
                None,
                None,
                None,
                state,
                load_id,
                false,
            )
            .await;
            state.loading_done(load_id);
            match result {
                Ok(file_id) => {
                    let index = state
                        .library
                        .files()
                        .with_untracked(|f| f.iter().position(|f| f.id == file_id));
                    if index.is_some() {
                        state.library.current_index().set(index);
                    }
                    state.dialogs.bat_voice_open().set(false);
                }
                Err(e) => status.set(Status::Failed(e)),
            }
        });
    };

    view! {
        <Modal title="Synthetic recording" on_close=move || close() class="modal-prompt bat-voice-dialog">
            <div class="modal-body">
                <p class="bat-voice-intro">
                    "A computer model of the bat's larynx and vocal tract makes the sound. The search calls' peak frequency and bandwidth match published measurements of the species. Everything else is estimated."
                </p>
                {move || match species.get() {
                    None => view! { <p class="bat-voice-status">"Loading the species…"</p> }.into_any(),
                    Some(Err(e)) => view! {
                        <p class="bat-voice-status bat-voice-error">{format!("Couldn't start the synthesizer: {e}")}</p>
                    }.into_any(),
                    Some(Ok(list)) => view! {
                        <div class="setting-row">
                            <label class="setting-label" for="bat-voice-species">"Species"</label>
                            <select id="bat-voice-species" class="setting-select" disabled=making on:change=on_species>
                                {list.into_iter().map(|s| {
                                    let selected = chosen.get_untracked() == s.id;
                                    view! {
                                        <option value=s.id.clone() selected=selected>
                                            {format!("{} ({})", s.name, s.latin)}
                                        </option>
                                    }
                                }).collect_view()}
                            </select>
                        </div>
                        <div class="setting-row">
                            <label class="setting-label" for="bat-voice-phrase">"Sequence"</label>
                            <select
                                id="bat-voice-phrase"
                                class="setting-select"
                                disabled=making
                                prop:value=move || phrase.get()
                                on:change=move |ev| phrase.set(event_target_value(&ev))
                            >
                                {move || phrases().into_iter().map(|p| {
                                    let selected = phrase.get_untracked() == p;
                                    view! { <option value=p.clone() selected=selected>{p.clone()}</option> }
                                }).collect_view()}
                            </select>
                        </div>
                        {move || note().map(|n| view! { <p class="bat-voice-note">{n}</p> })}
                    }.into_any(),
                }}
                // always there, so the dialog keeps its height when the render starts
                <div class="bat-voice-status-line">
                    {move || match status.get() {
                        Status::Idle => None,
                        Status::Making(done, total) => Some(view! {
                            <p class="bat-voice-status" role="status">
                                <progress max=total.max(1) value=done></progress>
                                {if total == 0 { "Making the recording…".to_string() } else { format!("Making call {} of {total}", (done + 1).min(total)) }}
                            </p>
                        }.into_any()),
                        Status::Failed(e) => Some(view! {
                            <p class="bat-voice-status bat-voice-error" role="alert">{format!("Couldn't make the recording: {e}")}</p>
                        }.into_any()),
                    }}
                </div>
            </div>
            <div class="modal-actions">
                <button class="setting-btn" on:click=move |_| close()>"Cancel"</button>
                <button
                    class="setting-btn modal-primary"
                    disabled=move || making() || !matches!(species.get(), Some(Ok(_)))
                    on:click=on_make
                >
                    {move || if making() { "Making…" } else { "Make recording" }}
                </button>
            </div>
        </Modal>
    }
}
