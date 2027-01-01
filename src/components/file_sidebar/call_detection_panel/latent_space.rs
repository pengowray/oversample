//! The Latent space tab: where a model places the sound at the play position
//! among the species it knows, and the same species coloured by each of the
//! model's principal components. `crate::live_embedding` runs the model and
//! draws both. The readings are those of the Calls tab's "At the play
//! position", and the tab has a choice of model of its own.

use super::live_view::use_readings;
use super::rows::{component_picked, toggle_component};
use super::species_map::SpeciesMapDialog;
use super::{low_tag, mb};
use crate::components::accuracy_note::accuracy_note;
use crate::classifier::{self, species_map::map_spec, DownloadStatus, Method, MethodFacts};
use crate::live_embedding::{self, Grade, LiveStatus};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;
use std::cell::Cell;

/// The models with readings, in menu order.
const MODELS: [Method; 3] = [Method::BirdNet, Method::BirdNetV3, Method::Perch];

thread_local! {
    /// The model chosen in this tab.
    static CHOSEN: Cell<Option<Method>> = const { Cell::new(None) };
}

/// The model to begin with: the one chosen here before, the one of the Call
/// detection tab, else BirdNET.
fn first_model(state: AppState) -> Method {
    let of_tab = (state.call_detection.method().get_untracked().classifier())
        .filter(|m| m.info().live_model.is_some());
    CHOSEN.get().or(of_tab).unwrap_or_else(|| {
        let v3_only = live_embedding::is_missing(state, Method::BirdNet)
            && !live_embedding::is_missing(state, Method::BirdNetV3);
        if v3_only {
            Method::BirdNetV3
        } else {
            Method::BirdNet
        }
    })
}

#[component]
pub(crate) fn LatentSpacePanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    classifier::refresh_downloads(state);
    let model = RwSignal::new(first_model(state));
    let current_file = Memo::new(move |_| state.current_file_id_tracked());
    view! {
        <div class="sidebar-panel latent-space">
            <div class="setting-row latent-model-row" title="The AI model that hears the sound and has the map of species">
                <label class="setting-label" for="latent-model">"Model"</label>
                <select
                    id="latent-model"
                    class="setting-select"
                    on:change=move |ev| {
                        let name = event_target_value(&ev);
                        if let Some(m) = MODELS.into_iter().find(|m| m.info().name == name) {
                            CHOSEN.set(Some(m));
                            model.set(m);
                        }
                    }
                >
                    {MODELS.map(|m| {
                        let name = m.info().name;
                        view! { <option value=name selected=move || model.get() == m>{name}</option> }
                    }).collect_view()}
                </select>
            </div>
            {move || view! { <LatentMap method=model.get() current_file=current_file /> }}
        </div>
    }
}

/// The map and the component maps of one model.
#[component]
fn LatentMap(method: Method, current_file: Memo<Option<u64>>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let model = live_embedding::model_for(method);
    let name = method.info().name;
    use_readings(state, method, current_file);
    let results_open = RwSignal::new(false);

    let map_ref = NodeRef::<leptos::html::Div>::new();
    let drawn = StoredValue::new_local(None::<web_sys::HtmlElement>);
    let pins_on = live_embedding::component_pins_apply(method);
    let send_pins = move |el: &web_sys::HtmlElement| {
        let json = pins_on.then(|| {
            let n = crate::components::score_strips::components_for(method)
                .map_or(12, |p| p.variance.len());
            let pins: Vec<bool> = (0..n).map(|k| component_picked(state, k)).collect();
            serde_json::json!(pins).to_string()
        });
        let json = json.map_or(wasm_bindgen::JsValue::NULL, |s| s.into());
        live_embedding::call("setPins", &[el, &json]);
    };
    Effect::new(move |_| {
        let Some(el) = map_ref.get().map(web_sys::HtmlElement::from) else {
            return;
        };
        untrack(|| send_pins(&el));
        live_embedding::set_chart(Some((el.clone(), method)));
        drawn.set_value(Some(el));
        live_embedding::redraw(state);
    });
    // The pins on the component maps follow the picks, without waiting for
    // a reading (a paused file sends none).
    Effect::new(move |_| {
        state.call_detection.strip_components().track();
        if let Some(el) = drawn.get_value() {
            send_pins(&el);
        }
    });
    on_cleanup(move || {
        if let Some(el) = drawn.get_value() {
            live_embedding::clear_chart(&el);
            live_embedding::call("dispose", &[&el]);
        }
    });

    // "Find recordings" beside a species in the map's list: live-embedding.js
    // sends the species' scientific name in an `oversample-find-species` event.
    let on_find = window_event_listener(
        leptos::ev::Custom::<web_sys::CustomEvent>::new("oversample-find-species"),
        move |ev| {
            if let Some(name) = ev.detail().as_string() {
                crate::components::find_recordings::open_with_search(state, &name);
            }
        },
    );
    on_cleanup(move || on_find.remove());
    // The pin on a component map.
    let on_pin = window_event_listener(
        leptos::ev::Custom::<web_sys::CustomEvent>::new("oversample-pc-pin"),
        move |ev| {
            if let Some(k) = ev.detail().as_f64() {
                toggle_component(state, k as usize);
            }
        },
    );
    on_cleanup(move || on_pin.remove());

    let any = live_embedding::readout();
    let readout = Memo::new(move |_| any.get().filter(|r| r.method == method));
    let sound_on = move || state.playback.is_playing().get() || state.mic_shown();
    let downloading = move || {
        state.classifier.downloads().with(|d| {
            (model.parts.iter())
                .any(|f| matches!(d.get(f.id), Some(DownloadStatus::Downloading { .. })))
        })
    };
    let nothing_open = move || current_file.get().is_none() && !state.mic_shown();
    // One line, always there, so the map keeps its place: the best match, or
    // why there is none.
    let line = move || -> AnyView {
        let note = |text: String| view! { <span class="pip-muted">{text}</span> }.into_any();
        if nothing_open() {
            return note("Open a recording, or turn on Monitor to use the live mic".to_string());
        }
        match state.classifier.live().get() {
            LiveStatus::NeedsDownload if downloading() => {
                return note(format!("Downloading {name}\u{2026}"));
            }
            LiveStatus::NeedsDownload => {
                let size: u64 = model.choice.files().iter().map(|f| f.size).sum();
                return view! {
                    <button
                        class="psd-btn"
                        title="One-time download"
                        on:click=move |_| classifier::download(state, model.choice)
                    >{format!("Download {name} ({})", mb(size))}</button>
                }
                .into_any();
            }
            LiveStatus::Failed(e) => return note(format!("{name} stopped: {e}")),
            _ => {}
        }
        let Some(r) = readout.get() else {
            return note(match state.classifier.live().get() {
                LiveStatus::Loading => format!("Loading {name}\u{2026}"),
                _ if sound_on() => format!("Starting {name}\u{2026}"),
                _ => "\u{a0}".to_string(),
            });
        };
        let min = classifier::min_confidence(state, method);
        let best = r.top.first().map(|top| (top.common.as_str(), top.score));
        let f = live_embedding::facts(best, r.ultrasonic, min);
        let tag = (f.grade == Grade::Low).then(low_tag);
        view! { <span class:pip-muted=f.grade != Grade::Sure>{f.text}{tag}</span> }.into_any()
    };
    let has_results = Memo::new(move |_| {
        current_file.get().is_some_and(|f| {
            let key = classifier::run_key(state, f, method);
            (state.classifier.results()).with(|m| m.get(&key).is_some_and(|r| !r.windows.is_empty()))
        })
    });
    view! {
        // One element, for "Full screen".
        <div class="live-emb">
            <div class="latent-line">{line}</div>
            <div class="live-emb-maphost" class:waiting=nothing_open node_ref=map_ref></div>
        </div>
        {move || (has_results.get() && map_spec(method).is_some()).then(|| view! {
            <div class="cd-map-btn-row">
                <button class="psd-btn" on:click=move |_| results_open.set(true)>"Show this recording\u{2019}s results on a map"</button>
            </div>
        })}
        {accuracy_note()}
        // In a portal on <body>: the sidebar is hidden when closed on phones,
        // and the dialog must not go with it.
        {move || results_open.get().then(|| view! {
            <leptos::portal::Portal>
                <SpeciesMapDialog open=results_open current_file=current_file method=method />
            </leptos::portal::Portal>
        })}
    }
}
