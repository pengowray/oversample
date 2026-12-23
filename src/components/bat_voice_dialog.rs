//! "Synthetic recording": the dialog that makes a recording with the bat
//! voice synthesizer (`crate::bat_voice`) and opens it as a file.

use crate::bat_voice::{self, Catalog, Choice, Plan, Recipe};
use crate::components::file_sidebar::load_named_bytes_id;
use crate::components::modal::Modal;
use crate::components::typed_number::TypedNumber;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;

thread_local! {
    /// What was made last, for the next time the dialog opens.
    static LAST: RefCell<Option<Recipe>> = const { RefCell::new(None) };
}

#[derive(Clone, PartialEq)]
enum Status {
    Idle,
    /// Calls rendered, calls in all (0 of 0 before the first is done).
    Making(u32, u32),
    Failed(String),
}

/// `x` with `places` decimals, less any zeros at the end: "0.5", "3".
fn trimmed(x: f64, places: usize) -> String {
    let text = format!("{x:.places$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

/// A typed distance as the field shows it: at most two decimals, "0.75", "12.5".
fn typed(x: f64) -> String {
    trimmed(x, 2)
}

/// A length or a distance in the status line: two decimals under 1, one under 10, none
/// from 10 up: "0.41", "6.8", "12".
fn rounded(x: f64) -> String {
    let places = if x < 1.0 {
        2
    } else if x < 10.0 {
        1
    } else {
        0
    };
    trimmed(x, places)
}

/// "2.5 s recording · 59 calls · 3 to 6.8 m from the microphone"
fn plan_text(p: &Plan) -> String {
    let distance = if rounded(p.near_m) == rounded(p.far_m) {
        format!("{}\u{a0}m", rounded(p.near_m))
    } else {
        format!("{} to {}\u{a0}m", rounded(p.near_m), rounded(p.far_m))
    };
    let calls = if p.calls == 1 {
        "1 call".to_string()
    } else {
        format!("{} calls", p.calls)
    };
    format!(
        "{}\u{a0}s recording · {calls} · {distance} from the microphone",
        rounded(p.seconds)
    )
}

fn options(choices: Vec<Choice>) -> impl IntoView {
    choices
        .into_iter()
        .map(|c| view! { <option value=c.id>{c.name}</option> })
        .collect_view()
}

#[component]
pub fn BatVoiceDialog() -> impl IntoView {
    let state = expect_context::<AppState>();
    let catalog = RwSignal::new(None::<Result<Catalog, String>>);
    let recipe = RwSignal::new(None::<Recipe>);
    let plan = RwSignal::new(None::<Result<Plan, String>>);
    let status = RwSignal::new(Status::Idle);
    let close = move || state.dialogs.bat_voice_open().set(false);
    on_cleanup(bat_voice::stop);

    spawn_local(async move {
        let got = bat_voice::catalog().await;
        if let Ok(c) = &got {
            if let Some(first) = c.species.first() {
                let r = LAST
                    .with(|l| l.borrow().clone())
                    .filter(|r| c.species.iter().any(|s| s.id == r.species))
                    .unwrap_or_else(|| Recipe {
                        species: first.id.clone(),
                        phrase: first.phrases.first().cloned().unwrap_or_default(),
                        flight: "none".to_string(),
                        distance_m: 1.0,
                        echo: "none".to_string(),
                    });
                recipe.set(Some(r));
            }
        }
        catalog.set(Some(got));
    });

    // The status line shows what the recipe gives. The last plan stays on screen
    // until the next one comes, so the line does not flicker.
    Effect::new(move |_| {
        let Some(r) = recipe.get() else { return };
        spawn_local(async move {
            let got = bat_voice::plan(&r).await;
            if matches!(&got, Err(e) if e == bat_voice::STOPPED) {
                return;
            }
            // the dialog may have closed, or the recipe changed, while the worker worked
            if recipe.try_with_untracked(|now| now.as_ref() == Some(&r)) == Some(true) {
                plan.set(Some(got));
            }
        });
    });

    let field = move |f: fn(&Recipe) -> String| {
        move || recipe.with(|r| r.as_ref().map(f).unwrap_or_default())
    };
    let edit = move |f: Box<dyn FnOnce(&mut Recipe)>| {
        recipe.update(|r| {
            if let Some(r) = r {
                f(r)
            }
        })
    };
    let with_catalog = move |f: fn(&Catalog) -> Vec<Choice>| {
        catalog.with(|c| {
            c.as_ref()
                .and_then(|c| c.as_ref().ok())
                .map(f)
                .unwrap_or_default()
        })
    };
    // the chosen species' call sequences
    let phrases = move || {
        catalog.with(|c| match c {
            Some(Ok(c)) => recipe.with(|r| {
                let id = r.as_ref().map(|r| r.species.as_str()).unwrap_or_default();
                c.species
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.phrases.clone())
                    .unwrap_or_default()
            }),
            _ => Vec::new(),
        })
    };
    // what the chosen call sequence is based on: (the line on what is measured, its sources,
    // and the note of a sequence that no recording of the species backs)
    let about = move || {
        catalog.with(|c| match c {
            Some(Ok(c)) => recipe.with(|r| {
                let r = r.as_ref()?;
                let sp = c.species.iter().find(|s| s.id == r.species)?;
                let of = |list: &[(String, String)]| {
                    list.iter()
                        .find(|(name, _)| *name == r.phrase)
                        .map(|(_, text)| text.clone())
                };
                Some((
                    of(&sp.basis).unwrap_or_default(),
                    of(&sp.sources).unwrap_or_default(),
                    of(&sp.notes),
                ))
            }),
            _ => None,
        })
    };
    let flight = field(|r| r.flight.clone());
    let making = move || matches!(status.get(), Status::Making(..));
    let on_species = move |ev: web_sys::Event| {
        let id = event_target_value(&ev);
        edit(Box::new(move |r| r.species = id));
        let names = phrases();
        if !recipe.with_untracked(|r| r.as_ref().is_some_and(|r| names.contains(&r.phrase))) {
            let first = names.first().cloned().unwrap_or_default();
            edit(Box::new(move |r| r.phrase = first));
        }
    };
    let on_distance = move |text: &str| {
        let Ok(d) = text
            .trim()
            .trim_end_matches('m')
            .trim()
            .replace(',', ".")
            .parse::<f64>()
        else {
            return;
        };
        let (near, far) = catalog.with_untracked(|c| match c {
            Some(Ok(c)) => (c.near_m, c.far_m),
            _ => (0.5, 50.0),
        });
        if d.is_finite() {
            edit(Box::new(move |r| r.distance_m = d.clamp(near, far)));
        }
    };

    let on_make = move |_| {
        if matches!(status.get_untracked(), Status::Making(..)) {
            return;
        }
        let Some(r) = recipe.get_untracked() else {
            return;
        };
        LAST.with(|l| *l.borrow_mut() = Some(r.clone()));
        status.set(Status::Making(0, 0));
        spawn_local(async move {
            let made = match bat_voice::make(&r, move |done, total| {
                status.set(Status::Making(done, total))
            })
            .await
            {
                Ok(made) => made,
                Err(e) if e == bat_voice::STOPPED => return,
                Err(e) => return status.set(Status::Failed(e)),
            };
            // The model gives the same sound for the same recipe, and the file name
            // names the recipe, so a recording that is already open is selected again.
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

                {move || match catalog.with(|c| c.as_ref().map(|c| c.as_ref().map(|_| ()).map_err(|e| e.clone()))) {
                    None => view! { <p class="bat-voice-status">"Loading the species…"</p> }.into_any(),
                    Some(Err(e)) => view! {
                        <p class="bat-voice-status bat-voice-error">{format!("Couldn't start the synthesizer: {e}")}</p>
                    }.into_any(),
                    Some(Ok(())) => view! {
                        // disabled while a recording is made
                        <fieldset class="bat-voice-fields" disabled=making>
                            <div class="setting-row">
                                <label class="setting-label" for="bat-voice-species">"Species"</label>
                                <select id="bat-voice-species" class="setting-select"
                                    prop:value=field(|r| r.species.clone())
                                    on:change=on_species
                                >
                                    {catalog.with_untracked(|c| match c {
                                        Some(Ok(c)) => c.species.iter().map(|s| view! {
                                            <option value=s.id.clone()>{format!("{} ({})", s.name, s.latin)}</option>
                                        }).collect_view().into_any(),
                                        _ => ().into_any(),
                                    })}
                                </select>
                            </div>
                            <div class="setting-row">
                                <label class="setting-label" for="bat-voice-phrase">"Sequence"</label>
                                <select id="bat-voice-phrase" class="setting-select"
                                    prop:value=field(|r| r.phrase.clone())
                                    on:change=move |ev| { let p = event_target_value(&ev); edit(Box::new(move |r| r.phrase = p)) }
                                >
                                    {move || phrases().into_iter().map(|p| {
                                        let selected = recipe.with_untracked(|r| r.as_ref().is_some_and(|r| r.phrase == p));
                                        view! { <option value=p.clone() selected=selected>{p.clone()}</option> }
                                    }).collect_view()}
                                </select>
                            </div>
                            {move || about().map(|(line, sources, note)| view! {
                                <p class="bat-voice-basis" title=sources>{line}</p>
                                {note.map(|n| view! { <p class="bat-voice-note">{n}</p> })}
                            })}
                            <div class="setting-row">
                                <label class="setting-label" for="bat-voice-flight">"Movement"</label>
                                <select id="bat-voice-flight" class="setting-select"
                                    prop:value=flight
                                    on:change=move |ev| { let f = event_target_value(&ev); edit(Box::new(move |r| r.flight = f)) }
                                >
                                    {options(with_catalog(|c| c.flights.clone()))}
                                </select>
                            </div>
                            <div class="setting-row">
                                <label class="setting-label" for="bat-voice-distance">
                                    {move || if flight() == "pass" || flight() == "circle" { "Closest distance" } else { "Distance" }}
                                </label>
                                {move || if flight() == "chase" {
                                    view! { <span class="bat-voice-muted">"Changes during the chase"</span> }.into_any()
                                } else {
                                    view! {
                                        <TypedNumber id="bat-voice-distance" unit="m"
                                            title=Signal::derive(move || if flight() == "none" {
                                                "From the bat to the microphone"
                                            } else {
                                                "From the bat to the microphone when the bat is straight above it"
                                            })
                                            text=Signal::derive(move || recipe.with(|r| r.as_ref().map(|r| typed(r.distance_m)).unwrap_or_default()))
                                            set=on_distance
                                        />
                                    }.into_any()
                                }}
                            </div>
                            <div class="setting-row">
                                <label class="setting-label" for="bat-voice-echo">"Echoes"</label>
                                <select id="bat-voice-echo" class="setting-select"
                                    prop:value=field(|r| r.echo.clone())
                                    on:change=move |ev| { let e = event_target_value(&ev); edit(Box::new(move |r| r.echo = e)) }
                                >
                                    {options(with_catalog(|c| c.echoes.clone()))}
                                </select>
                            </div>
                        </fieldset>
                    }.into_any(),
                }}
                // always there, so the dialog keeps its height when the render starts
                <div class="bat-voice-status-line">
                    {move || match status.get() {
                        Status::Idle => plan.get().map(|p| match p {
                            Ok(p) => view! { <p class="bat-voice-status bat-voice-plan">{plan_text(&p)}</p> }.into_any(),
                            Err(e) => view! { <p class="bat-voice-status bat-voice-error">{e}</p> }.into_any(),
                        }),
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
                // both labels take the same place, so the button keeps the width of the longer one
                <button
                    class="setting-btn modal-primary bat-voice-make"
                    disabled=move || making() || recipe.with(|r| r.is_none())
                    on:click=on_make
                >
                    <span class:bat-voice-unseen=making>"Make recording"</span>
                    <span class:bat-voice-unseen=move || !making()>"Making…"</span>
                </button>
            </div>
        </Modal>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_plans_read_short() {
        assert_eq!(rounded(0.413), "0.41");
        assert_eq!(rounded(1.0), "1");
        assert_eq!(rounded(6.77), "6.8");
        assert_eq!(rounded(12.34), "12");
        assert_eq!(typed(12.5), "12.5");
        assert_eq!(typed(0.75), "0.75");
        let p = Plan {
            seconds: 2.46,
            calls: 59,
            near_m: 3.0,
            far_m: 6.75,
        };
        assert_eq!(
            plan_text(&p),
            "2.5\u{a0}s recording · 59 calls · 3 to 6.8\u{a0}m from the microphone"
        );
        let still = Plan {
            seconds: 0.413,
            calls: 5,
            near_m: 1.0,
            far_m: 1.0,
        };
        assert_eq!(
            plan_text(&still),
            "0.41\u{a0}s recording · 5 calls · 1\u{a0}m from the microphone"
        );
    }
}
