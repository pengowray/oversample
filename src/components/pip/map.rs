//! The latent space box: where BirdNET places the last 3 s of sound among the
//! species it knows. `crate::live_embedding` runs the model and draws the
//! map, as it does for the Call detection tab. While that tab shows its own
//! live view, both show the model picked there.

use super::{Frame, PipFrame};
use crate::classifier::{self, DownloadStatus, ModelChoice};
use crate::components::file_sidebar::low_tag;
use crate::live_embedding::{self, LiveStatus, MAP_BOX};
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
        let model = live_embedding::active();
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
    let sound_on = move || state.playback.is_playing().get() || state.sound_in();
    let downloading = move || {
        state.classifier.downloads().with(|d| {
            live_embedding::active()
                .parts
                .iter()
                .any(|f| matches!(d.get(f.id), Some(DownloadStatus::Downloading { .. })))
        })
    };
    // What to show in place of the map.
    let instead = move || -> Option<AnyView> {
        let name = live_embedding::active().name;
        let text = match state.classifier.live().get() {
            LiveStatus::NeedsDownload if downloading() => format!("Downloading {name}\u{2026}"),
            LiveStatus::NeedsDownload => {
                return Some(
                    view! {
                        <span>
                            "This map uses BirdNET, an AI model for bird sounds. BirdNET does not detect bats."
                        </span>
                        <button
                            class="psd-btn"
                            title="One-time download"
                            on:click=move |_| classifier::download(state, ModelChoice::BirdNet)
                        >"Download BirdNET (67 MB)"</button>
                    }
                    .into_any(),
                )
            }
            LiveStatus::Loading => format!("Loading {name}\u{2026}"),
            LiveStatus::Failed(e) => format!("{name} stopped: {e}"),
            _ if readout.with(Option::is_some) => return None,
            _ if sound_on() => format!("Starting {name}\u{2026}"),
            _ => "Press Play, or listen with the microphone".to_string(),
        };
        Some(view! { <span>{text}</span> }.into_any())
    };
    // The reading's top class, grey and marked "low" below the minimum
    // confidence.
    let facts = move || {
        let r = readout2.get()?;
        let min = classifier::min_confidence(state, live_embedding::active().method);
        let low = r.top.first().is_none_or(|t| t.score < min);
        let text = match r.top.first() {
            _ if low && r.ultrasonic => {
                "No bird sounds. BirdNET uses sound up to 15\u{a0}kHz only.".to_string()
            }
            Some(top) => format!("Best match: {}, {:.2}", top.common, top.score),
            None => "No match".to_string(),
        };
        let tag = (low && !r.ultrasonic && !r.top.is_empty()).then(|| low_tag(min));
        Some(view! { <span class:pip-muted=low>{text}{tag}</span> })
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
