//! The latent space box: where BirdNET places the last 3 s of sound among the
//! species it knows. `crate::live_embedding` finds the reading among the
//! file's results or runs the model, and draws the map, as it does for the
//! Call detection tab. While that tab shows its own live view, both show the
//! model picked there. Without it the box shows a model that has results for
//! the file, and BirdNET V2.4 when none has, or when the one with results for a
//! part is not on this device any more.

use super::{Frame, PipFrame};
use crate::classifier::{self, DownloadStatus, Method, MethodFacts};
use crate::components::file_sidebar::{low_tag, mb};
use crate::format_units::khz;
use crate::live_embedding::{self, Grade, LiveStatus, MAP_BOX};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;

#[component]
pub(super) fn MapBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let map_ref = NodeRef::<leptos::html::Div>::new();
    let drawn = StoredValue::new_local(None::<web_sys::HtmlElement>);
    Effect::new(move |_| {
        if let Some(el) = map_ref.get().map(web_sys::HtmlElement::from) {
            live_embedding::set_map_box(Some(el.clone()));
            drawn.set_value(Some(el));
            live_embedding::redraw(state);
        }
    });
    live_embedding::set_user(state, MAP_BOX, true);
    on_cleanup(move || {
        live_embedding::set_map_box(None);
        live_embedding::set_user(state, MAP_BOX, false);
        if let Some(el) = drawn.get_value() {
            live_embedding::call("dispose", &[&el]);
        }
    });
    classifier::refresh_downloads(state);
    // Start once the model has been downloaded.
    Effect::new(move |_| {
        let model = live_embedding::shown_model();
        let ready = state.classifier.downloads().with(|d| {
            model
                .parts
                .iter()
                .chain(&model.labels)
                .all(|f| matches!(d.get(f.id), Some(DownloadStatus::Downloaded)))
        });
        let waiting = state
            .classifier
            .live()
            .with_untracked(|s| *s == LiveStatus::NeedsDownload);
        if ready && waiting {
            live_embedding::restart(state);
        }
    });

    let readout = live_embedding::readout();
    let readout2 = readout.clone();
    let sound_on = move || state.playback.is_playing().get() || state.mic_shown();
    let downloading = move || {
        state.classifier.downloads().with(|d| {
            live_embedding::shown_model()
                .parts
                .iter()
                .any(|f| matches!(d.get(f.id), Some(DownloadStatus::Downloading { .. })))
        })
    };
    // What to show in place of the map.
    let instead = move || -> Option<AnyView> {
        let name = live_embedding::shown_model().name;
        let text = match state.classifier.live().get() {
            LiveStatus::NeedsDownload if downloading() => format!("Downloading {name}\u{2026}"),
            LiveStatus::NeedsDownload => {
                let model = live_embedding::shown_model();
                let about = match model.method {
                    Method::BirdNet => "This map uses BirdNET, an AI model for bird sounds. BirdNET does not detect bats.".to_string(),
                    // The Line drawing box says the same of BirdNET+ V3.0.
                    m => format!(
                        "Needs an AI model. It uses sound up to {}; most bat calls are higher.",
                        khz(m.info().band.1 as i64, 1),
                    ),
                };
                let size: u64 = model.choice.files().iter().map(|f| f.size).sum();
                return Some(
                    view! {
                        <span>{about}</span>
                        <button
                            class="psd-btn"
                            title="One-time download"
                            on:click=move |_| classifier::download(state, model.choice)
                        >{format!("Download {name} ({})", mb(size))}</button>
                    }
                    .into_any(),
                );
            }
            LiveStatus::Failed(e) => format!("{name} stopped: {e}"),
            // A map on screen stays until the next model's takes its place.
            _ if readout.with(Option::is_some) => return None,
            LiveStatus::Loading => format!("Loading {name}\u{2026}"),
            _ if sound_on() => format!("Starting {name}\u{2026}"),
            _ => "Press Play, or turn on Monitor to use the live mic".to_string(),
        };
        Some(view! { <span>{text}</span> }.into_any())
    };
    // The reading's top class, grey and marked "low" below the minimum
    // confidence.
    let facts = move || {
        if matches!(
            state.classifier.live().get(),
            LiveStatus::NeedsDownload | LiveStatus::Failed(_)
        ) {
            return None;
        }
        let r = readout2.get()?;
        let min = classifier::min_confidence(state, r.method);
        let best = r.top.first().map(|top| (top.common.as_str(), top.score));
        let f = live_embedding::facts(best, r.ultrasonic, min);
        let tag = (f.grade == Grade::Low).then(low_tag);
        Some(view! { <span class:pip-muted=f.grade != Grade::Sure>{f.text}{tag}</span> })
    };
    view! {
        <PipFrame frame=frame>
            <div class="pip-picture pip-map">
                <div class="pip-map-host" node_ref=map_ref></div>
                {move || instead().map(|v| view! { <div class="pip-empty">{v}</div> })}
            </div>
            <div class="pip-text">
                <div class="pip-facts">{facts}</div>
            </div>
        </PipFrame>
    }
}
