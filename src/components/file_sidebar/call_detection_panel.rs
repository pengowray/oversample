//! The Calls tab. Its first choice is the method: the in-built call detector
//! (`call_detection_panel/inbuilt.rs`), or BirdNET or BattyBirdNET
//! (`call_detection_panel/classifier_section.rs`).
//!
//! The in-built detector finds bat calls in the current file with the call
//! detector (`oversample_core::dsp::call_detect`). The tab lists the calls of
//! a part with their measurements (`call_figures_panel.rs`), and keeps them or
//! the call trains as annotations.
//!
//! The search runs when the tab is open and the file, the channels chosen of a
//! file with more than 2 or the detector settings change (`crate::call_scan`).
//! The results shown are in `AppState::call_detection`, so they survive
//! closing the tab and the overlay keeps showing them.

mod annotate;
mod bird_boxes;
mod classifier_section;
mod combined;
mod combined_annotate;
mod coverage;
mod every_window;
mod in_recording;
mod inbuilt;
mod latent_space;
mod listed;
mod live_view;
mod model_line;
mod parts;
mod rows;
pub(crate) use classifier_section::mb;
pub(in crate::components::file_sidebar) use inbuilt::kind_tooltip;
pub(crate) use latent_space::LatentSpacePanel;
pub(crate) use rows::{hidden_birds, low_tag, save_strips, unlikely_flag};
mod settings;
mod species_map;
mod species_search;

use crate::call_scan::{without_trains, Found, Search};
use crate::channel_choice::{measured, measured_untracked};
use crate::classifier::{bat_pick, BatPick, BatRegion, BatScope, MethodFacts};
use crate::dsp::call_detect::{group_trains, TrainParams};
use crate::part_of::PartOf;
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, MethodKind, RightSidebarTab};
use classifier_section::ClassifierSection;
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::sync::Arc;

/// `1 bat call`, `2 bat calls`.
pub(super) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What the in-built detector found in the current file: all detections,
/// bat calls and call trains. None while it searches, and when it has no
/// results for this file. Reactive.
fn found_counts(state: AppState) -> Option<(usize, usize, usize)> {
    let scanned = state.detected_on();
    let has_results = state.call_detection.scanning().with(|s| s.is_none())
        && scanned.is_some()
        && scanned == state.current_file_id_tracked();
    if !has_results || state.call_detection.band_hz().get().is_none() {
        return None;
    }
    let (total, bats) = state.call_detection.detected().with(|d| {
        let bats = d.iter().filter(|c| c.kind.is_bat_call()).count();
        (d.len(), bats)
    });
    let trains = state.call_detection.trains().with(|t| t.len());
    Some((total, bats, trains))
}

/// "7 bat calls, 1 call train", or "Nothing detected", for the Layers menu's
/// note. None with no results ([`found_counts`]). Reactive.
pub fn found_summary(state: AppState) -> Option<String> {
    summary_of(found_counts(state)?)
}

fn summary_of((total, bats, trains): (usize, usize, usize)) -> Option<String> {
    if total == 0 {
        return Some("Nothing detected".to_string());
    }
    Some(format!(
        "{}, {}",
        count(bats, "bat call", "bat calls"),
        count(trains, "call train", "call trains")
    ))
}

/// "3 other detections", when the detector found anything other than bat
/// calls, for the Layers menu's note. Reactive.
pub fn others_summary(state: AppState) -> Option<String> {
    others_of(found_counts(state)?)
}

fn others_of((total, bats, _): (usize, usize, usize)) -> Option<String> {
    let others = total - bats;
    (others > 0).then(|| count(others, "other detection", "other detections"))
}

/// The calls of the parts of a search as one, from what was found in each.
fn joined(found: &[(PartOf, Found)]) -> Option<Found> {
    let (part, last) = found.last()?;
    if part.is_none() {
        return Some(last.clone());
    }
    let parts = found
        .iter()
        .filter_map(|(p, f)| Some(((*p)?, &f.calls[..])));
    Some(Found {
        calls: Arc::new(crate::call_scan::joined(parts)),
        band_hz: last.band_hz,
        content_top_hz: last.content_top_hz,
    })
}

/// Stop a search of file `file_id` and drop its results, if there are any.
/// A later search (the in-built method's) starts again.
pub(crate) fn drop_search(state: AppState, file_id: u64) {
    let of_file = |s: &Option<Search>| s.as_ref().is_some_and(|s| s.channels.file == file_id);
    let scanned = state.call_detection.scanned().with_untracked(of_file);
    let scanning = state.call_detection.scanning().with_untracked(of_file);
    if !scanned && !scanning {
        return;
    }
    // A newer generation makes a search still going stop without writing.
    state
        .call_detection
        .scan_generation()
        .update(|g| *g = g.wrapping_add(1));
    state.call_detection.scanning().set(None);
    clear_results(state);
}

fn clear_results(state: AppState) {
    state.call_detection.scanned().set(None);
    state.call_detection.detected().set(Arc::default());
    state.call_detection.trains().set(Vec::new());
    state.call_detection.selected_index().set(None);
    state.call_detection.hovered_index().set(None);
}

/// Drop what the in-built detector found in file `file_id`, and which runs
/// started on it by themselves: they can start on its new sound. For
/// `crate::forget`.
pub(crate) fn forget_file(state: AppState, file_id: u64) {
    drop_search(state, file_id);
    classifier_section::sound_changed(file_id);
    combined::sound_changed(file_id);
}

/// True when Analyse is about to start by itself on the file, channels and
/// method of `key`, whose tab is shown.
pub(crate) fn analyse_starts_soon(state: AppState, key: crate::classifier::RunKey) -> bool {
    classifier_section::starts_soon(state, key)
}

/// Search the current file for calls. The whole search reads the channels
/// chosen now.
fn start_search(state: AppState, search: Search) {
    let channels = search.channels;
    // Yield first, so the panel is not rebuilt while the event that changed a
    // setting is still being handled.
    spawn_local(async move {
        crate::web_util::yield_now().await;
        // Other channels were chosen meanwhile, with a search of their own.
        if measured_untracked(state, channels.file) != channels {
            return;
        }
        let generation = state
            .call_detection
            .scan_generation()
            .get_untracked()
            .wrapping_add(1);
        state.call_detection.scan_generation().set(generation);
        state.call_detection.scanning().set(Some(search.clone()));
        // With other parts of the same recording, the detections there stay
        // until the new ones are ready.
        let same = state.call_detection.scanned().with_untracked(|s| {
            s.as_ref()
                .is_some_and(|s| s.channels == channels && s.params == search.params)
        });
        if !same {
            clear_results(state);
        }
        state.call_detection.progress().set(0.0);
        let is_latest =
            move || state.call_detection.scan_generation().get_untracked() == generation;
        // A part that was searched before is not searched again.
        let is_new =
            |part: &PartOf| !crate::call_scan::is_found(state, channels, (&search.params, *part));
        let n = search.parts.iter().filter(|p| is_new(p)).count().max(1) as f64;
        let mut begun = 0.0;
        let mut found = Vec::new();
        for &part in &search.parts {
            let from = begun;
            begun += if is_new(&part) { 1.0 } else { 0.0 };
            let progress = move |done| {
                if is_latest() {
                    state.call_detection.progress().set((from + done) / n);
                }
            };
            let what = (&search.params, part);
            // The search goes on in another tab, whose own scans come first.
            let priority = crate::measure::of_tab(state, RightSidebarTab::CallDetection);
            let of_part =
                crate::call_scan::read(state, channels, what, priority, &is_latest, progress).await;
            // Another search has begun, or the results were dropped.
            if !is_latest() {
                return;
            }
            let Some(of_part) = of_part else {
                // The recording was closed.
                state.call_detection.scanning().set(None);
                return;
            };
            found.push((part, of_part));
        }
        let Some(result) = joined(&found) else {
            return;
        };
        state
            .call_detection
            .content_top_hz()
            .set(result.content_top_hz);
        let train_params = state
            .call_detection
            .params()
            .with_untracked(|p| p.trains.clone());
        let trains = group_trains(&result.calls, &train_params);
        clear_results(state);
        state.call_detection.band_hz().set(result.band_hz);
        state.call_detection.detected().set(result.calls);
        state.call_detection.trains().set(trains);
        state.call_detection.scanned().set(Some(search));
        state.call_detection.scanning().set(None);
        state.call_detection.progress().set(1.0);
    });
}

/// Run the call detector on the current file while the Calls tab is
/// open, again when the file, the channels chosen of a file with more than 2
/// or the search settings change, and regroup the trains when only the train
/// settings change. For the in-built detector's panel and the combined scan's.
/// With `after_analyse` (the combined scan), only what Analyse was pressed for
/// is searched: the file, or parts of it.
fn search_when_open(state: AppState, after_analyse: bool) {
    // Search when the tab is open and the file, its channels or the search
    // settings change.
    Effect::new(move || {
        if state.panels.right_tab().get() != RightSidebarTab::CallDetection {
            return;
        }
        let Some(file_id) = state.current_file_id_tracked() else {
            return;
        };
        let parts = if after_analyse {
            // Birds and bats leaves ordinary-rate recordings to the models,
            // and drops the in-built method's results for them, which would
            // otherwise still be listed and drawn.
            if !crate::classifier::combined::detector_runs(state, file_id) {
                drop_search(state, file_id);
                return;
            }
            let scans = crate::classifier::combined::scans(state, file_id);
            if scans.parts().is_empty() {
                return;
            }
            scans.parts().to_vec()
        } else {
            vec![None]
        };
        let search = Search {
            channels: measured(state, file_id),
            // The train settings only regroup.
            params: without_trains(&state.call_detection_params()),
            parts,
        };
        let is_it = |s: &Option<Search>| s.as_ref() == Some(&search);
        // The results of some parts stay while others are searched.
        let running = state
            .call_detection
            .scanning()
            .with_untracked(Option::is_some);
        if state.call_detection.scanning().with_untracked(is_it)
            || (!running && state.call_detection.scanned().with_untracked(is_it))
        {
            return;
        }
        start_search(state, search);
    });

    // Regroup trains when the train settings change; no new search needed.
    let train_params = Memo::new(move |_| state.call_detection.params().with(|p| p.trains.clone()));
    Effect::new(move |prev: Option<TrainParams>| {
        let tp = train_params.get();
        if prev.is_some_and(|p| p != tp) {
            let trains = state
                .call_detection
                .detected()
                .with_untracked(|calls| group_trains(calls, &tp));
            state.call_detection.trains().set(trains);
        }
        tp
    });
}

/// The methods, in the order the drop-down lists them.
const METHODS: [DetectionMethod; 7] = [
    DetectionMethod::BirdNetV3,
    DetectionMethod::Combined,
    DetectionMethod::Inbuilt,
    DetectionMethod::BirdNet,
    DetectionMethod::Perch,
    DetectionMethod::Bats,
    DetectionMethod::Off,
];

/// The name the method drop-down shows. The classifiers' names are in
/// `classifier::MethodInfo`.
fn method_name(method: DetectionMethod) -> &'static str {
    crate::overlays::method_name(method)
}

/// The line under the method's name in the drop-down.
fn method_description(method: DetectionMethod) -> &'static str {
    match method.kind() {
        MethodKind::Combined => {
            // The models it uses are listed under its action button.
            "Finds bird, bat and other animal calls, and marks noise."
        }
        // Also the line under the menu's button while "None" is picked.
        MethodKind::Off => "Call detection is off.",
        MethodKind::Inbuilt => "Finds and measures bat calls. Runs automatically.",
        MethodKind::Classifier(m) => m.info().description,
    }
}

/// The method drop-down: a button with the picked method's name, and a menu
/// of the methods with their descriptions. The menu sits over the panel
/// inside the sidebar (not in a portal), so it is in the sidebar's layer on
/// phones too. It closes on a pick, on Escape and on a press outside it.
#[component]
fn MethodPicker() -> impl IntoView {
    let state = expect_context::<AppState>();
    let method = move || state.call_detection.method().get();
    let open = RwSignal::new(false);
    let wrap = NodeRef::<leptos::html::Div>::new();
    let outside = window_event_listener(leptos::ev::pointerdown, move |ev| {
        use wasm_bindgen::JsCast;
        if !open.get_untracked() {
            return;
        }
        let inside = wrap.get_untracked().is_some_and(|w| {
            let w: &web_sys::Node = w.as_ref();
            ev.target()
                .and_then(|t| t.dyn_into::<web_sys::Node>().ok())
                .is_some_and(|t| w.contains(Some(&t)))
        });
        if !inside {
            open.set(false);
        }
    });
    on_cleanup(move || outside.remove());
    let on_key = move |ev: web_sys::KeyboardEvent| {
        if ev.key() == "Escape" && open.get_untracked() {
            ev.stop_propagation();
            open.set(false);
        }
    };
    let options = METHODS
        .iter()
        .map(|&value| {
            let (label, help) = (method_name(value), method_description(value));
            let sel = move || method() == value;
            view! {
                <button
                    class="layer-panel-opt cd-method-opt"
                    class:sel=sel
                    role="option"
                    aria-selected=move || sel().to_string()
                    on:click=move |_| {
                        state.call_detection.method().set(value);
                        state.call_detection.selected_window().set(None);
                        open.set(false);
                    }
                >
                    <span class="preset-main">{label}</span>
                    <span class="preset-sub">{help}</span>
                </button>
            }
        })
        .collect::<Vec<_>>();
    view! {
        <div class="cd-method" node_ref=wrap on:keydown=on_key>
            <button
                class="cd-method-btn"
                aria-haspopup="listbox"
                aria-expanded=move || open.get().to_string()
                title="Method"
                on:click=move |_| open.update(|v| *v = !*v)
            >
                <span class="cd-method-name">{move || method_name(method())}</span>
                <span class="cd-caret">{"\u{25BE}"}</span>
            </button>
            <div
                class="layer-panel cd-method-menu"
                role="listbox"
                aria-label="Method"
                style:display=move || if open.get() { "" } else { "none" }
            >
                {options}
            </div>
            // The in-built method starts by itself and shows its result.
            {move || (method() != DetectionMethod::Inbuilt).then(|| view! {
                <div class="detection-status-note cd-method-help">{method_description(method())}</div>
            })}
        </div>
    }
}

/// The Calls tab: a choice of method, then that method's panel.
#[component]
pub(crate) fn CallDetectionPanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    listed::provide(state);
    let method = move || state.call_detection.method().get();
    let is_inbuilt = Memo::new(move |_| method() == DetectionMethod::Inbuilt);
    // The in-built detector's settings. Each other method has its own button.
    let settings_open = RwSignal::new(false);

    // What "Auto" gives the current recording, and where that came from.
    let auto = Memo::new(move |_| bat_pick::current_auto_scope(state));
    let region_select = move || {
        // BattyBirdNET's region: for it on its own, and for the combined
        // scan of a recording it runs on (96 kHz or more).
        let ultrasonic = move || {
            let idx = state.library.current_index().get();
            state.library.files().with(|files| {
                idx.and_then(|i| files.get(i)).is_some_and(|f| {
                    f.audio.sample_rate >= oversample_ipc::classifier::BATS_MIN_SOURCE_RATE
                })
            })
        };
        let shown = method() == DetectionMethod::Bats
            || (method() == DetectionMethod::Combined && ultrasonic());
        shown.then(|| {
            let busy = move || state.classifier.run().with(|r| r.is_busy());
            let pick = move || state.call_detection.bat_pick().get();
            // Option values: "auto", "all", or a region's place in `BatRegion::ALL`.
            let fixed = move |scope: BatScope, value: String, species: usize| {
                view! {
                    <option
                        value=value
                        prop:selected=move || pick() == BatPick::Fixed(scope)
                    >{format!("{}: {species} species", scope.label())}</option>
                }
            };
            view! {
                <label class="detection-region">
                    <span class="setting-label">"Region"</span>
                    <select
                        class="setting-select"
                        prop:disabled=busy
                        on:change=move |ev| {
                            let value = event_target_select_value(&ev);
                            let new = match value.as_str() {
                                "auto" => Some(BatPick::Auto),
                                "all" => Some(BatPick::Fixed(BatScope::All)),
                                i => i
                                    .parse::<usize>()
                                    .ok()
                                    .and_then(|i| BatRegion::ALL.get(i))
                                    .map(|r| BatPick::Fixed(BatScope::Region(*r))),
                            };
                            if let Some(new) = new {
                                state.call_detection.bat_pick().set(new);
                            }
                        }
                    >
                        <option value="auto" prop:selected=move || pick() == BatPick::Auto>
                            {move || format!("Auto: {}", auto.get().scope.label())}
                        </option>
                        {fixed(BatScope::All, "all".to_string(), ALL_REGIONS_SPECIES)}
                        {BatRegion::ALL
                            .iter()
                            .enumerate()
                            .map(|(i, r)| fixed(BatScope::Region(*r), i.to_string(), region_species(*r)))
                            .collect::<Vec<_>>()}
                    </select>
                    // Why Auto picked this region.
                    {move || (pick() == BatPick::Auto).then(|| view! {
                        <span class="detection-status-note">{auto.get().note}</span>
                    })}
                </label>
            }
        })
    };

    view! {
        <div class="sidebar-panel cd-panel">
            <div class="cd-top">
                <div class="cd-method-row">
                    <MethodPicker />
                    {move || is_inbuilt.get().then(|| parts::settings_button(settings_open))}
                </div>
                {region_select}
            </div>
            {move || match method().kind() {
                MethodKind::Combined => view! { <combined::CombinedSection /> }.into_any(),
                // "None": only the method menu.
                MethodKind::Off => ().into_any(),
                MethodKind::Inbuilt => view! { <inbuilt::InbuiltDetection settings_open /> }.into_any(),
                MethodKind::Classifier(m) => view! { <ClassifierSection method=m /> }.into_any(),
            }}
        </div>
    }
}

/// Species in the 11 regional label files together, by scientific name
/// (`merge_bat_labels` in `oversample-ipc`).
const ALL_REGIONS_SPECIES: usize = 74;

/// Bat species in each region's BattyBirdNET classifier (lines of its label
/// file with a scientific and a common name; crickets count as one).
fn region_species(region: BatRegion) -> usize {
    match region {
        BatRegion::Bavaria | BatRegion::BavariaHigh => 22,
        BatRegion::Eu => 29,
        BatRegion::Scotland => 10,
        BatRegion::SouthWales => 28,
        BatRegion::Sweden => 18,
        BatRegion::Uk => 15,
        BatRegion::Usa => 33,
        BatRegion::UsaEast | BatRegion::UsaEastHigh => 17,
        BatRegion::UsaWest => 23,
    }
}

fn event_target_select_value(ev: &web_sys::Event) -> String {
    use wasm_bindgen::JsCast;
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok())
        .map(|el| el.value())
        .unwrap_or_default()
}

pub(super) fn event_target_value(ev: &web_sys::Event) -> String {
    use wasm_bindgen::JsCast;
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|el| el.value())
        .unwrap_or_default()
}

pub(super) fn event_target_checked(ev: &web_sys::Event) -> bool {
    use wasm_bindgen::JsCast;
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|el| el.checked())
        .unwrap_or(false)
}

/// Analyse the whole of the current file, `file_id`, with `method`, after
/// downloading what it needs. For a button outside the tab.
pub(crate) fn analyse_file(state: AppState, file_id: u64, method: crate::classifier::Method) {
    let choice = crate::live_embedding::model_for(method).choice;
    let step = crate::settings::get_classifier_step().secs(method);
    classifier_section::analyse(state, file_id, choice, step, None);
}

/// The status of the files that `method` needs to analyse file `file_id`, and their
/// size. Reactive.
fn files_status(
    state: AppState,
    file_id: u64,
    method: crate::classifier::Method,
) -> (crate::classifier::DownloadStatus, u64) {
    let choice = crate::live_embedding::model_for(method).choice;
    let files = crate::classifier::run_files(state, file_id, choice);
    let downloads = state.classifier.downloads();
    let status = downloads.with(|d| classifier_section::combined_status(d, &files));
    (status, files.iter().map(|f| f.size).sum())
}

/// What the run on file `file_id` is doing, `None` without one. Reactive.
pub(crate) fn run_text(state: AppState, file_id: u64) -> Option<String> {
    use crate::classifier::{DownloadStatus, RunStatus};
    if !combined::run_on(state, file_id) {
        return None;
    }
    if let RunStatus::LoadingModel { method, .. } = state.classifier.run().get() {
        let (status, size) = files_status(state, file_id, method);
        if let DownloadStatus::Downloading { fraction } = status {
            return Some(classifier_section::downloading_text(
                "model", fraction, size,
            ));
        }
    }
    Some(combined::run_progress(state, None).text)
}

/// Why the last run on file `file_id` failed, `None` when it did not. Reactive.
pub(crate) fn run_error(state: AppState, file_id: u64) -> Option<String> {
    use crate::classifier::RunStatus;
    match state.classifier.run().get() {
        RunStatus::Failed {
            file_id: failed,
            error,
            ..
        } if failed == file_id => Some(error.to_string()),
        _ => None,
    }
}
