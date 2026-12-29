//! BirdNET V2.4 (birds), BattyBirdNET (bats), Perch 2.0 (birds, frogs,
//! insects, some mammals and everyday sounds) and BirdNET+ V3.0 (birds,
//! insects, frogs and mammals) on the device.
//!
//! The models run in a Web Worker built from the `birdnet-worker` crate, so the
//! page never blocks and tract stays out of the app's WASM. The worker starts
//! the first time something is run. Nothing here starts on its own: downloads
//! and runs begin only from the calls below.
//!
//! # API for the panel
//!
//! Model files (see [`catalog`] for the list, sizes and attribution):
//! - [`refresh_downloads`]: check which files are on this device. Call when the
//!   panel opens; until then every status is [`DownloadStatus::Unknown`].
//! - [`download`]: download what a [`ModelChoice`] needs (the 67 MB backbone,
//!   plus labels, plus a region's head for bats, or all 11 heads, 1.1 MB, for
//!   "All regions"; Perch's three files, 136 MB; BirdNET+ V3.0's one file,
//!   72 MB, whose labels are served with the app).
//!   Progress goes to `state.classifier.downloads()`, per file id.
//! - [`is_ready`]: true when every file a choice needs is downloaded (reads
//!   `downloads`, so it is reactive).
//! - [`delete_files`]: delete stored files (e.g. `catalog::all_files()`).
//!
//! Analysis, one at a time:
//! - [`run`]: analyse a file (it must be the current file; switching files
//!   cancels the run, and so does choosing other channels of a file with more
//!   than 2). Fails with [`ClassifierError::NotDownloaded`] if a file
//!   is missing, and with [`ClassifierError::SampleRateTooLow`] for bats below
//!   96 kHz.
//! - [`rescore`]: score a file's stored BattyBirdNET results with another
//!   region's head (or every region's), without running the backbone again.
//!   Downloads the heads and labels first if needed.
//! - [`bat_pick::bat_scope`]: the region BattyBirdNET uses now: the one picked
//!   in the tab, or with "Auto" the one for the recording's place.
//! - [`cancel`]: stop the run; the windows so far are kept, marked incomplete.
//! - [`unload`]: stop the worker and free its memory (about 300 MB while a
//!   BirdNET model is loaded, about 400 MB for Perch and for BirdNET+ V3.0).
//!   The next run starts it again. Switching between BirdNET V2.4, BirdNET+
//!   V3.0 and Perch restarts it too.
//!
//! State (`state.classifier`, a [`crate::state::ClassifierState`]):
//! - `downloads()`: `HashMap<&'static str, DownloadStatus>`, keyed by
//!   [`ModelFile::id`].
//! - `run()`: [`RunStatus`]: idle, loading the model, running with a fraction,
//!   rescoring, done, or failed with a [`ClassifierError`] (its `Display` is a
//!   sentence to show).
//! - `results()`: `HashMap<RunKey, ClassifierRun>`, keyed by the file, the
//!   channels read of it and the method ([`run_key`]). Windows fill in
//!   while a run goes (about every 100 ms), kept in time order; with a step
//!   shorter than the window, later passes insert windows between earlier
//!   ones ([`ClassifierRun::insert_reading`]). The live view adds its
//!   readings of a file too, wherever it plays ([`played`]). Read with
//!   `.with(..)`, not `.get()`.
//! - `embeddings()`: `HashMap<RunKey, Vec<f32>>`, 1,024 floats per
//!   window (1,536 for Perch, 1,280 for BirdNET+ V3.0) in the order the
//!   windows arrived, which only ever grows at the end; each window's `slot`
//!   says where its embedding is (see [`types::embedding`]). For the sound
//!   groups and a later "find similar calls" feature. Kept apart from
//!   `results` so showing scores never copies them.
//!
//! Attribution: [`catalog::attribution`] gives the licence (CC BY-NC-SA 4.0 for
//! BirdNET V2.4, Apache 2.0 for Perch and BirdNET+ V3.0), the "Powered by" line and link, credits,
//! citation, source URL and revision, to show with results and in About.

pub mod apart;
pub mod asked;
pub mod bat_pick;
pub mod boxes;
pub mod combined;
pub mod kept_order;
pub mod location;
pub mod method_info;
pub mod mic_readings;
pub mod my_place;
pub mod noise_scan;
pub mod parts;
pub mod percentiles;
pub mod played;
pub mod quiet;
pub mod sound_groups;
pub mod species_map;
pub mod moments;
pub mod store;
pub mod sound_boxes;
pub mod strips;
pub mod summary;
pub mod test_hook;
pub mod types;
mod worker;

pub use bat_pick::BatPick;
pub use location::Occurrence;
pub use method_info::{MethodFacts, MethodInfo};

pub use oversample_ipc::classifier::catalog::{self, Attribution, ModelChoice, ModelFile};
pub use oversample_ipc::classifier::{
    BatRegion, BatScope, ClassifierError, Method, Score, EMBEDDING_LEN, PERCH_CLASSES, TOP_K,
    V3_CLASSES,
};
pub use types::{ClassifierRun, DownloadStatus, RunStatus, SpeciesLabel, WindowScores};

use crate::channel_choice::{is_current, measured, measured_untracked, MeasuredChannels};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::erased_sort::SortErased;
use oversample_ipc::classifier::WindowFilter;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use worker::{Reply, Stopped};

/// What a run's results are kept under: the file, the channels read of it
/// and the method.
pub type RunKey = (MeasuredChannels, Method);

/// The key of `method`'s results for file `file` with the channels now
/// chosen. Reactive.
pub fn run_key(state: AppState, file: u64, method: Method) -> RunKey {
    (measured(state, file), method)
}

/// Windows of audio per piece sent to the worker. Two windows keep a cancel
/// quick (well under a second) while the next piece is read in parallel.
const WINDOWS_PER_PIECE: f64 = 2.0;
/// Pieces sent ahead of the worker.
const IN_FLIGHT: usize = 2;

pub(crate) fn set_download(state: AppState, file: &ModelFile, status: DownloadStatus) {
    state.classifier.downloads().update(|m| {
        m.insert(file.id, status);
    });
}

/// Check which catalog files are stored, and set their download status.
/// Files that are downloading keep their status.
pub fn refresh_downloads(state: AppState) {
    spawn_local(async move {
        let stored = store::stored_sizes().await;
        state.classifier.downloads().update(|m| {
            for f in catalog::all_files() {
                if matches!(m.get(f.id), Some(DownloadStatus::Downloading { .. })) {
                    continue;
                }
                let have = stored
                    .iter()
                    .any(|(id, size)| id == f.id && *size == f.size);
                m.insert(
                    f.id,
                    if have {
                        DownloadStatus::Downloaded
                    } else {
                        DownloadStatus::NotDownloaded
                    },
                );
            }
        });
    });
}

/// True when every file `choice` needs is downloaded. Reactive.
pub fn is_ready(state: AppState, choice: ModelChoice) -> bool {
    state.classifier.downloads().with(|m| {
        choice
            .files()
            .iter()
            .all(|f| m.get(f.id) == Some(&DownloadStatus::Downloaded))
    })
}

/// Download one file unless it is stored or already downloading.
pub(crate) async fn download_file(
    state: AppState,
    file: &'static ModelFile,
) -> Result<(), ClassifierError> {
    let cancels = store::cancel_count(file);
    let status = state
        .classifier
        .downloads()
        .with_untracked(|m| m.get(file.id).cloned());
    match status {
        Some(DownloadStatus::Downloading { .. }) => {
            // Another call is downloading it; wait for that one.
            loop {
                crate::web_util::sleep_ms(200).await;
                let s = state
                    .classifier
                    .downloads()
                    .with_untracked(|m| m.get(file.id).cloned());
                match s {
                    Some(DownloadStatus::Downloading { .. }) => continue,
                    Some(DownloadStatus::Downloaded) => return Ok(()),
                    Some(DownloadStatus::Failed(e)) => return Err(e),
                    _ => break,
                }
            }
        }
        Some(DownloadStatus::Downloaded) => return Ok(()),
        _ => {}
    }
    if store::is_downloaded(file).await {
        set_download(state, file, DownloadStatus::Downloaded);
        return Ok(());
    }
    // Cancelled while the checks above waited, before there was a download
    // for [`cancel_download`] to stop.
    if store::cancel_count(file) != cancels {
        return Err(store::cancelled_error(file));
    }
    set_download(state, file, DownloadStatus::Downloading { fraction: 0.0 });
    let mut shown = 0.0;
    let res = store::download(file, move |f| {
        // About 200 updates for the backbone, not one per network chunk.
        if f - shown >= 0.005 || f >= 1.0 {
            shown = f;
            set_download(state, file, DownloadStatus::Downloading { fraction: f });
        }
    })
    .await;
    match res {
        Ok(()) => {
            set_download(state, file, DownloadStatus::Downloaded);
            Ok(())
        }
        // [`cancel_download`] has set the status already, and a new download
        // of the file may have started since.
        Err(e) if store::is_cancelled(&e) => Err(e),
        Err(e) => {
            set_download(state, file, DownloadStatus::Failed(e.clone()));
            Err(e)
        }
    }
}

/// Stops the browser download of `file` in progress, if there is one, and
/// marks the file not downloaded. Nothing of it is stored. A call of
/// [`download_file`] waiting for it starts the download again.
pub(crate) fn cancel_download(state: AppState, file: &'static ModelFile) {
    if store::cancel_download(file) {
        set_download(state, file, DownloadStatus::NotDownloaded);
    }
}

/// Download every file `choice` needs that is not stored yet, one after the
/// other (the small ones first).
pub fn download(state: AppState, choice: ModelChoice) {
    spawn_local(async move {
        let _ = ensure_downloaded(state, choice).await;
    });
}

/// Download every file `choice` needs that is not stored yet, and finish when
/// all are stored or one fails.
pub async fn ensure_downloaded(
    state: AppState,
    choice: ModelChoice,
) -> Result<(), ClassifierError> {
    let mut files = choice.files();
    files.sort_erased_by_key(|f| f.size);
    for f in files {
        download_file(state, f).await?;
    }
    Ok(())
}

/// The minimum confidence the tab uses for `method` (reactive). Perch has its
/// own, since its confidences are softmax shares, and so has BirdNET+ V3.0
/// (default 0.25), whose scores run differently from V2.4's.
pub fn min_confidence(state: AppState, method: Method) -> f32 {
    min_confidence_field(state, method).get()
}

/// [`min_confidence`] without tracking.
pub fn min_confidence_untracked(state: AppState, method: Method) -> f32 {
    min_confidence_field(state, method).get_untracked()
}

pub fn set_min_confidence(state: AppState, method: Method, value: f32) {
    min_confidence_field(state, method).set(value)
}

fn min_confidence_field(
    state: AppState,
    method: Method,
) -> impl leptos::reactive::traits::Get<Value = f32>
       + leptos::reactive::traits::GetUntracked<Value = f32>
       + leptos::reactive::traits::Set<Value = f32> {
    let cd = state.call_detection;
    match method {
        Method::Perch => cd.perch_min_confidence(),
        Method::BirdNetV3 => cd.v3_min_confidence(),
        Method::BirdNet | Method::Bats => cd.min_confidence(),
    }
}

/// Delete stored files.
pub fn delete_files(state: AppState, files: Vec<&'static ModelFile>) {
    spawn_local(async move {
        for f in files {
            match store::delete(f).await {
                Ok(()) => set_download(state, f, DownloadStatus::NotDownloaded),
                Err(e) => set_download(state, f, DownloadStatus::Failed(e)),
            }
        }
    });
}

thread_local! {
    static LABELS: RefCell<HashMap<&'static str, Arc<Vec<SpeciesLabel>>>> =
        RefCell::new(HashMap::new());
    /// Set once Perch's English names have been fetched from the server (or
    /// tried), so a failing server is asked once per session.
    static PERCH_NAMES_FETCHED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// BirdNET's labels, read from the stored label file.
pub async fn birdnet_labels(state: AppState) -> Result<Arc<Vec<SpeciesLabel>>, ClassifierError> {
    labels(state, &catalog::BIRDNET_LABELS).await
}

/// The labels of `file` if they have been read, as they are now (Perch's
/// get English names after a background fetch, which replaces the list).
pub fn cached_labels(file: &ModelFile) -> Option<Arc<Vec<SpeciesLabel>>> {
    LABELS.with(|m| m.borrow().get(file.id).cloned())
}

/// The labels of `method` if they have been read, as they are now: the same
/// list [`birdnet_labels`], [`perch_labels`] or [`birdnet_v3_labels`] gave.
/// `None` for BattyBirdNET, whose labels depend on the region.
pub fn cached_method_labels(method: Method) -> Option<Arc<Vec<SpeciesLabel>>> {
    let key = match method {
        Method::BirdNet => catalog::BIRDNET_LABELS.id,
        Method::Perch => catalog::PERCH_LABELS.id,
        Method::BirdNetV3 => catalog::BIRDNET_V3_LABELS_ASSET,
        Method::Bats => return None,
    };
    LABELS.with(|m| m.borrow().get(key).cloned())
}

/// Perch's labels, read from the stored label file, with English names where
/// they are known.
pub async fn perch_labels(state: AppState) -> Result<Arc<Vec<SpeciesLabel>>, ClassifierError> {
    labels(state, &catalog::PERCH_LABELS).await
}

/// BirdNET+ V3.0's labels, fetched from the app's own files (they are served
/// with it, not downloaded with the model) the first time.
pub async fn birdnet_v3_labels() -> Result<Arc<Vec<SpeciesLabel>>, ClassifierError> {
    let key = catalog::BIRDNET_V3_LABELS_ASSET;
    if let Some(l) = LABELS.with(|m| m.borrow().get(key).cloned()) {
        return Ok(l);
    }
    let bytes = crate::components::file_sidebar::fetch_bytes(key)
        .await
        .map_err(|message| ClassifierError::Download {
            file: key.to_string(),
            message,
        })?;
    let text = String::from_utf8_lossy(&bytes);
    let l = types::parse_birdnet_v3_labels(&text);
    let birds = types::parse_birdnet_v3_birds(&text);
    // A list that doesn't line up with the model would name every result
    // wrongly.
    if l.len() != V3_CLASSES || birds.len() != V3_CLASSES {
        return Err(ClassifierError::Corrupt {
            file: key.to_string(),
        });
    }
    let l = Arc::new(l);
    boxes::set_v3_birds(l.clone(), birds);
    LABELS.with(|m| m.borrow_mut().insert(key, l.clone()));
    Ok(l)
}

async fn labels(
    state: AppState,
    file: &'static ModelFile,
) -> Result<Arc<Vec<SpeciesLabel>>, ClassifierError> {
    if let Some(l) = LABELS.with(|m| m.borrow().get(file.id).cloned()) {
        return Ok(l);
    }
    let bytes = store::read(file).await?;
    let text = String::from_utf8_lossy(&bytes);
    let l = Arc::new(match file.kind {
        catalog::FileKind::PerchLabels => {
            let mut l = types::parse_perch_labels(&text);
            // A list that doesn't line up with the classifier would name every
            // result wrongly.
            if l.len() != PERCH_CLASSES {
                return Err(ClassifierError::Corrupt {
                    file: file.id.to_string(),
                });
            }
            // Perch's labels have no common names: take English names from
            // the lists already stored, and fetch any missing ones without
            // holding up the run.
            let (names, complete) = perch_english(state, &l, false).await;
            types::add_common_names(&mut l, &names);
            if !complete && !PERCH_NAMES_FETCHED.with(|f| f.replace(true)) {
                spawn_local(fetch_perch_names(state, file));
            }
            l
        }
        _ => types::parse_labels(&text),
    });
    LABELS.with(|m| m.borrow_mut().insert(file.id, l.clone()));
    Ok(l)
}

thread_local! {
    /// The label lists of every regional head as one, and the class of each
    /// head's outputs in it. Built the first time "All regions" is used.
    static ALL_REGIONS: RefCell<Option<AllRegions>> = const { RefCell::new(None) };
}

type AllRegions = (
    Arc<Vec<SpeciesLabel>>,
    std::rc::Rc<oversample_ipc::classifier::MergedBatLabels>,
);

async fn all_regions() -> Result<AllRegions, ClassifierError> {
    if let Some(all) = ALL_REGIONS.with(|a| a.borrow().clone()) {
        return Ok(all);
    }
    let mut texts = Vec::new();
    for f in catalog::bat_label_files(BatScope::All) {
        texts.push(String::from_utf8_lossy(&store::read(f).await?).into_owned());
    }
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let merged = oversample_ipc::classifier::merge_bat_labels(&texts);
    let labels = Arc::new(types::parse_labels(&merged.lines.join("\n")));
    let all = (labels, std::rc::Rc::new(merged));
    ALL_REGIONS.with(|a| *a.borrow_mut() = Some(all.clone()));
    Ok(all)
}

/// The model that takes the audio and the one that scores it, as a run of
/// `choice` records them (`ClassifierRun::backbone`, `head`).
pub fn model_files(choice: ModelChoice) -> (&'static ModelFile, Option<&'static ModelFile>) {
    match choice {
        ModelChoice::BirdNet => (&catalog::BACKBONE, None),
        ModelChoice::Bats(scope) => (&catalog::BACKBONE, single_bat_head(scope)),
        ModelChoice::Perch => (&catalog::PERCH_EMBEDDING, Some(&catalog::PERCH_CLASSIFIER)),
        ModelChoice::BirdNetV3 => (&catalog::BIRDNET_V3, None),
    }
}

/// The head of `scope` as one file; `None` for all regions.
fn single_bat_head(scope: BatScope) -> Option<&'static ModelFile> {
    match scope {
        BatScope::Region(r) => Some(catalog::bat_head(r)),
        BatScope::All => None,
    }
}

/// Put `scope`'s head (or every head, for all regions) in the worker, and
/// give the labels for the classes it scores. The files must be stored and
/// the worker started.
async fn load_bat_heads(
    state: AppState,
    scope: BatScope,
) -> Result<Arc<Vec<SpeciesLabel>>, Stopped> {
    load_bat_heads_in(worker::Lane::Tab, state, scope).await
}

/// [`load_bat_heads`] in `lane`'s worker.
async fn load_bat_heads_in(
    lane: worker::Lane,
    state: AppState,
    scope: BatScope,
) -> Result<Arc<Vec<SpeciesLabel>>, Stopped> {
    match scope {
        BatScope::Region(r) => {
            let labels = labels(state, catalog::bat_labels(r)).await?;
            worker::ensure_model_in(lane, catalog::bat_head(r)).await?;
            Ok(labels)
        }
        BatScope::All => {
            let (labels, merged) = all_regions().await?;
            worker::ensure_bat_heads_in(
                lane,
                catalog::ALL_BAT_HEADS_KEY,
                &catalog::bat_heads(scope),
                &merged,
            )
            .await?;
            Ok(labels)
        }
    }
}

/// The Xeno-Canto groups whose English names name Perch's classes.
const XC_GROUPS: [&str; 5] = ["birds", "frogs", "grasshoppers", "land mammals", "bats"];

/// The groups taken from the server's names file as well: Xeno-Canto's lists
/// already name all of Perch's birds, but only about half of its frogs and
/// grasshoppers, and none of the species without recordings there.
const NAMES_FILE_GROUPS: [&str; 4] = ["frogs", "grasshoppers", "land mammals", "bats"];

/// English names for Perch's labels ("Genus species" to name). For each
/// label the first source that has one wins: Xeno-Canto's species lists, the
/// Oversample server's names file (IUCN, Catalogue of Life, Wikidata and
/// others), then the BirdNET Geomodel's labels, the only one with insects
/// other than grasshoppers and crickets. With `fetch`, sources not stored yet
/// are fetched (the Geomodel's labels are 672 KB). Returns the names and
/// whether every source was found.
async fn perch_english(
    state: AppState,
    labels: &[SpeciesLabel],
    fetch: bool,
) -> (HashMap<String, String>, bool) {
    let (xc, xc_all) = crate::xc_client::english_names(&XC_GROUPS, fetch).await;
    let (names_file, nf_all) =
        crate::xc_client::names_file_english(&NAMES_FILE_GROUPS, fetch).await;
    let geo = location::english_names(state, fetch).await;
    let complete = xc_all && nf_all && geo.is_some();
    let geo = geo.unwrap_or_default();
    let names = labels
        .iter()
        .filter_map(|l| {
            let key = l.scientific.to_lowercase();
            xc.get(&l.scientific)
                .or_else(|| names_file.get(&key))
                .or_else(|| geo.get(&key))
                .map(|en| (l.scientific.clone(), en.clone()))
        })
        .collect();
    (names, complete)
}

/// Fetch the English name lists missing from storage, then rename Perch's
/// labels and the results that use them.
async fn fetch_perch_names(state: AppState, file: &'static ModelFile) {
    let Some(old) = LABELS.with(|m| m.borrow().get(file.id).cloned()) else {
        return;
    };
    let (names, _) = perch_english(state, &old, true).await;
    if names.is_empty() {
        return;
    }
    let mut l = (*old).clone();
    types::add_common_names(&mut l, &names);
    let new = Arc::new(l);
    LABELS.with(|m| m.borrow_mut().insert(file.id, new.clone()));
    state.classifier.results().update(|m| {
        for r in m.values_mut() {
            if Arc::ptr_eq(&r.labels, &old) {
                r.labels = new.clone();
            }
        }
    });
}

fn next_generation(state: AppState) -> u32 {
    let g = state
        .classifier
        .generation()
        .get_untracked()
        .wrapping_add(1);
    state.classifier.generation().set(g);
    g
}

fn is_latest(state: AppState, generation: u32) -> bool {
    state.classifier.generation().get_untracked() == generation
}

fn current_file_id(state: AppState) -> Option<u64> {
    state
        .library
        .current_index()
        .get_untracked()
        .and_then(|i| state.file_id_at(i))
}

/// Stop whatever is running. The windows found so far stay in `results`, with
/// `complete` false.
pub fn cancel(state: AppState) {
    next_generation(state);
    worker::cancel_active();
    if state
        .classifier
        .combined_stage()
        .with_untracked(|s| s.is_some())
    {
        state.classifier.combined_stage().set(None);
    }
    if state.classifier.run().with_untracked(|r| r.is_busy()) {
        state.classifier.run().set(RunStatus::Idle);
    }
}

/// The classifiers now read other channels of `files`. A run on one of them
/// stops, as when the user switches files, and an error from one is cleared.
pub fn channels_changed(state: AppState, files: &[u64]) {
    let on_one = state
        .classifier
        .run()
        .with_untracked(|r| r.file().is_some_and(|f| files.contains(&f)));
    if on_one {
        cancel(state);
        state.classifier.run().set(RunStatus::Idle);
    }
}

/// Stop a run on file `file_id`, and forget all that was found in it.
pub fn forget_file(state: AppState, file_id: u64) {
    channels_changed(state, &[file_id]);
    played::forget_file(file_id);
    moments::forget_file(file_id);
    let of_file = |key: &RunKey| key.0.file == file_id;
    state.classifier.results().maybe_update(|m| {
        let before = m.len();
        m.retain(|key, _| !of_file(key));
        m.len() != before
    });
    state.classifier.embeddings().maybe_update(|m| {
        let before = m.len();
        m.retain(|key, _| !of_file(key));
        m.len() != before
    });
    state.classifier.boxes().maybe_update(|m| {
        let before = m.len();
        m.retain(|channels, _| channels.file != file_id);
        m.len() != before
    });
    state.call_detection.combined_asked().maybe_update(|asked| {
        let before = asked.len();
        asked.retain(|channels, _| channels.file != file_id);
        asked.len() != before
    });
    kept_order::forget_file(file_id);
    percentiles::forget_file(file_id);
    sound_boxes::forget_file(file_id);
}

/// Stop the worker and free its memory. Results are kept.
pub fn unload(state: AppState) {
    cancel(state);
    worker::terminate();
}

/// True while the worker is started (it holds the model in memory).
pub fn worker_running() -> bool {
    worker::is_running()
}

/// The step between window starts a run of `method` uses when `step_secs`
/// is asked for, in seconds: `step_secs` when it is shorter than the window
/// and fits a whole number of times in it, otherwise the whole window.
/// A method without the Step setting ([`MethodInfo::step_setting`]:
/// BattyBirdNET) always uses the whole window.
pub fn step_for(method: Method, step_secs: f64) -> f64 {
    if !method.info().step_setting {
        return method.window_secs();
    }
    method
        .step_samples(step_secs)
        .map_or(method.window_secs(), |s| {
            s as f64 / method.model_rate() as f64
        })
}

/// True when an Analyse of file `file_id` with `choice` also finds bird
/// boxes: BirdNET+ V3.0 with "Find bird boxes" on, on a recording they apply
/// to ([`boxes::applies_to`]).
pub fn finds_boxes(state: AppState, file_id: u64, choice: ModelChoice) -> bool {
    choice == ModelChoice::BirdNetV3
        && state.call_detection.bird_boxes().get_untracked()
        && untrack(|| finds_boxes_for(state, file_id))
}

/// True when bird boxes apply to file `file_id` ([`boxes::applies_to`]).
/// Reactive.
pub fn finds_boxes_for(state: AppState, file_id: u64) -> bool {
    state.library.files().with(|files| {
        files
            .iter()
            .find(|f| f.id == file_id)
            .is_some_and(boxes::applies_to)
    })
}

/// What an Analyse with BirdNET+ V3.0 does about bird boxes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BirdBoxes {
    /// No bird boxes.
    None,
    /// Just-Bird finds the boxes first, then the run goes on as for
    /// [`BirdBoxes::Name`].
    Find,
    /// The file has every box already (from [`find_boxes`]): the run adds
    /// BirdNET+ V3.0's windows on the 1.5 s grid that name them, and scores
    /// the windows round the boxes before the rest.
    Name,
}

impl BirdBoxes {
    /// [`BirdBoxes::Find`] or [`BirdBoxes::Name`] when `wanted`, by whether
    /// `channels` has the boxes in `part` ([`boxes::complete_for`]).
    pub fn for_channels(
        state: AppState,
        channels: MeasuredChannels,
        part: Option<(f64, f64)>,
        wanted: bool,
    ) -> BirdBoxes {
        match wanted {
            false => BirdBoxes::None,
            true if untrack(|| boxes::complete_for(state, channels, part)) => BirdBoxes::Name,
            true => BirdBoxes::Find,
        }
    }
}

/// Every file an Analyse of `file_id` with `choice` needs: the choice's,
/// and the bird box model when it finds boxes.
pub fn run_files(state: AppState, file_id: u64, choice: ModelChoice) -> Vec<&'static ModelFile> {
    let mut files = choice.files();
    if finds_boxes(state, file_id, choice) {
        files.push(&catalog::JUST_BIRD);
    }
    files
}

/// True when every file in `files` is downloaded. Reactive.
pub fn files_ready(state: AppState, files: &[&'static ModelFile]) -> bool {
    state.classifier.downloads().with(|m| {
        files
            .iter()
            .all(|f| m.get(f.id) == Some(&DownloadStatus::Downloaded))
    })
}

/// Download every file in `files` that is not stored yet, smallest first,
/// and finish when all are stored or one fails.
pub async fn ensure_files(
    state: AppState,
    mut files: Vec<&'static ModelFile>,
) -> Result<(), ClassifierError> {
    files.sort_erased_by_key(|f| f.size);
    for f in files {
        download_file(state, f).await?;
    }
    Ok(())
}

/// Analyse file `file_id` (the current file) with `choice`, with `step_secs`
/// between window starts ([`step_for`]). Reads the channels chosen now to the
/// end of the run. Replaces their earlier results for the same method, and
/// cancels any other run. Windows scored before are not scored again: those of
/// an earlier Analyse that this step has too, and the readings the live view
/// made ([`played`]).
///
/// With a step shorter than the window the run goes over the recording more
/// than once (`oversample_ipc::classifier::refine_passes`): first the windows
/// end to end, so the whole recording has results soon, then passes that
/// each add windows between those already done, over the whole recording.
/// With bird boxes ([`BirdBoxes`]), the windows end to end and on the 1.5 s
/// grid that overlap a box come first ([`plan_steps`]).
pub fn run(state: AppState, file_id: u64, choice: ModelChoice, step_secs: f64) {
    let channels = measured_untracked(state, file_id);
    let wanted = finds_boxes(state, file_id, choice);
    let boxes = BirdBoxes::for_channels(state, channels, None, wanted);
    start_run(state, channels, choice.method(), None, move |generation| {
        run_task(state, generation, channels, choice, step_secs, boxes)
    });
}

/// Show that a run with `method` starts on `part` (seconds) of `channels`,
/// `None` for the whole recording.
pub fn show_start(
    state: AppState,
    channels: MeasuredChannels,
    method: Method,
    part: Option<(f64, f64)>,
) {
    let file_id = channels.file;
    let of_part = part.filter(|&p| {
        let Some(length) = untrack(|| parts::Length::of(state, file_id)) else {
            return true;
        };
        let mut asked = state.classifier.results().with_untracked(|m| {
            m.get(&(channels, method))
                .map(|r| r.asked.clone())
                .unwrap_or_default()
        });
        asked.add(Some(length.span(p)), length, method);
        asked.joined(length.total) != [None]
    });
    state.classifier.run_part().set(of_part);
    state
        .classifier
        .run()
        .set(RunStatus::LoadingModel { file_id, method });
}

/// Cancel any other run and do `task` on `part` (seconds) of `channels`,
/// `None` for the whole recording. `task` gets this run's number, and `run()`
/// shows how it goes.
fn start_run<F>(
    state: AppState,
    channels: MeasuredChannels,
    method: Method,
    part: Option<(f64, f64)>,
    task: impl FnOnce(u32) -> F + 'static,
) where
    F: std::future::Future<Output = Result<(), Stopped>> + 'static,
{
    cancel(state);
    let generation = next_generation(state);
    show_start(state, channels, method, part);
    let file_id = channels.file;
    spawn_local(async move {
        let res = task(generation).await;
        if !is_latest(state, generation) {
            return;
        }
        let res: Result<(), ClassifierError> = match res {
            Ok(()) => Ok(()),
            Err(s) => s.into(),
        };
        state.classifier.run().set(match res {
            Ok(()) => RunStatus::Done { file_id, method },
            Err(error) => RunStatus::Failed {
                file_id,
                method,
                error,
            },
        });
    });
}

/// Score the part of `channels` from `start_s` to `end_s` (seconds) with
/// `choice`: the windows that overlap it, of those a whole Analyse with
/// `step_secs` between window starts has. They are added to the results
/// `channels` has for the method; windows that have results are not scored
/// again. `channels` must be of the current file, as for [`run`]. Finds no
/// bird boxes. Cancels any other run.
///
/// The part goes into [`ClassifierRun::asked`] before it is scored, so it is
/// there after a Stop too. The results cover the whole recording
/// ([`ClassifierRun::whole_file`]), and are complete, only once every part of
/// it has been scored.
pub fn analyse_range(
    state: AppState,
    channels: MeasuredChannels,
    choice: ModelChoice,
    start_s: f64,
    end_s: f64,
    step_secs: f64,
) {
    let part = (start_s, end_s);
    start_run(state, channels, choice.method(), Some(part), move |generation| {
        range_task(
            state,
            generation,
            channels,
            choice,
            part,
            step_secs,
            BirdBoxes::None,
        )
    });
}

/// [`analyse_range`]. With `boxes` (BirdNET+ V3.0 only), also the bird boxes
/// in the part, with their names.
async fn range_task(
    state: AppState,
    generation: u32,
    channels: MeasuredChannels,
    choice: ModelChoice,
    span: (f64, f64),
    step_secs: f64,
    boxes: BirdBoxes,
) -> Result<(), Stopped> {
    let method = choice.method();
    let finds = boxes == BirdBoxes::Find;
    let names = boxes != BirdBoxes::None;
    let ready = load_for_run(state, generation, channels, choice, finds).await?;
    let (source, rate, region) = (ready.source.clone(), ready.rate, ready.region);
    let key = (channels, method);
    played::flush(state, worker::now_ms());
    let step_secs = step_for(method, step_secs);
    // The region of the results that this part is added to.
    let had = state.classifier.results().with_untracked(|m| {
        m.get(&key)
            .filter(|r| r.source_rate == rate && r.analysed_windows() > 0)
            .map(|r| r.region)
    });
    if let (Some(had), Some(scope)) = (had, region) {
        // Windows of other parts, scored for another region: their
        // embeddings are here, so they get this region's scores.
        if had != Some(scope) {
            rescore_task(state, generation, key, scope).await?;
        }
    }
    if had.is_none() {
        begin_run(state, key, choice, ready, step_secs, |w| w.live);
    }
    let length = parts::Length {
        rate,
        total: source.total_samples(),
    };
    state.classifier.results().update(|m| {
        if let Some(r) = m.get_mut(&key) {
            r.asked.add(Some(length.span(span)), length, method);
        }
    });
    let running = |fraction, finding_boxes| {
        state.classifier.run().set(RunStatus::Running {
            file_id: channels.file,
            method,
            fraction,
            refining: None,
            naming_boxes: false,
            finding_boxes,
            of_part: true,
        })
    };
    let (passes, _) = passes_for(method, step_secs, names);
    let mut spans = vec![span];
    // The share of the run's windows that are BirdBox's.
    let mut boxes_share = 0.0;
    if finds {
        let part = Some(span);
        let filter = WindowFilter {
            spans: spans.clone(),
            inside: true,
        };
        let clips = clips_left(state, channels, length, part);
        let windows = (passes.iter())
            .map(|p| windows_left(state, key, length, &p.offsets, Some(&filter)))
            .sum::<usize>();
        boxes_share = clips as f64 / (clips + windows).max(1) as f64;
        let progress = |fraction| running(boxes_share * fraction, true);
        progress(0.0);
        box_pass(state, generation, channels, &*source, rate, part, progress).await?;
    }
    if names {
        // The windows that name a box reach out of the part with it.
        state.classifier.boxes().with_untracked(|m| {
            if let Some(b) = m.get(&channels) {
                spans.extend(b.spans_over(span));
            }
        });
    }
    let filter = WindowFilter {
        spans,
        inside: true,
    };
    let left: Vec<usize> = (passes.iter())
        .map(|p| windows_left(state, key, length, &p.offsets, Some(&filter)))
        .collect();
    for (pass, (from, to)) in passes.iter().zip(shares(boxes_share, &left)) {
        let part = missing_part(state, key, &*source, rate, &pass.offsets, Some(&filter));
        if let Some(part) = part {
            let progress = |fraction| running(from + (to - from) * fraction, false);
            progress(0.0);
            score_part(state, generation, key, &*source, rate, part, progress).await?;
        }
        state.classifier.results().update(|m| {
            if let Some(r) = m.get_mut(&key) {
                r.pass_done(|start| {
                    on_pass(method, &pass.offsets, start)
                        && filter.keeps(start, start + method.window_secs())
                });
            }
        });
    }
    state.classifier.results().update(|m| {
        if let Some(r) = m.get_mut(&key) {
            if step_secs < r.step_secs {
                r.step_secs = step_secs;
                r.complete = false;
            }
        }
    });
    note_whole_passes(state, key, &*source, rate);
    Ok(())
}

/// After parts of the recording were scored: the results cover the whole
/// recording with each pass of their step that has no window left to score.
fn note_whole_passes(
    state: AppState,
    key: RunKey,
    source: &dyn oversample_core::audio::source::AudioSource,
    rate: u32,
) {
    let method = key.1;
    let Some(step_secs) = state
        .classifier
        .results()
        .with_untracked(|m| m.get(&key).map(|r| r.step_secs))
    else {
        return;
    };
    let (passes, _) = passes_for(method, step_secs, false);
    let whole = passes
        .iter()
        .take_while(|p| missing_part(state, key, source, rate, &p.offsets, None).is_none())
        .count();
    let Some(last) = whole.checked_sub(1).map(|i| &passes[i]) else {
        return;
    };
    state.classifier.results().update(|m| {
        if let Some(r) = m.get_mut(&key) {
            r.whole_file = true;
            r.spacing_secs = last.spacing as f64 / method.model_rate() as f64;
            r.complete |= whole == passes.len();
        }
    });
}

/// `channels` has results of `method` for every window that overlaps `span`
/// (seconds) with `step_secs` between window starts, so [`analyse_range`]
/// would score nothing. Tracked.
pub fn range_is_scored(
    state: AppState,
    channels: MeasuredChannels,
    method: Method,
    span: (f64, f64),
    step_secs: f64,
) -> bool {
    state.classifier.results().track();
    let sound = state.library.files().with(|files| {
        let file = files.iter().find(|f| f.id == channels.file)?;
        Some((file.audio.source.clone(), file.audio.sample_rate))
    });
    let Some((source, rate)) = sound else {
        return false;
    };
    let filter = WindowFilter {
        spans: vec![span],
        inside: true,
    };
    let (passes, _) = passes_for(method, step_for(method, step_secs), false);
    let key = (channels, method);
    passes
        .iter()
        .all(|p| missing_part(state, key, &*source, rate, &p.offsets, Some(&filter)).is_none())
}

/// One Analyse of `channels` with `choice`. With `boxes` (BirdNET+ V3.0
/// only), Just-Bird also finds bird boxes, or the boxes found already are
/// named; the caller decides, so the combined scan can find them whatever
/// "Find bird boxes" is set to.
async fn run_task(
    state: AppState,
    generation: u32,
    channels: MeasuredChannels,
    choice: ModelChoice,
    step_secs: f64,
    boxes: BirdBoxes,
) -> Result<(), Stopped> {
    let finds = boxes == BirdBoxes::Find;
    let names = boxes != BirdBoxes::None;
    let method = choice.method();
    let ready = load_for_run(state, generation, channels, choice, finds).await?;
    let (source, rate) = (ready.source.clone(), ready.rate);

    let step_secs = step_for(method, step_secs);
    let model_rate = method.model_rate() as f64;
    // Bird boxes are named from windows every 1.5 s. A step that does not
    // give them (3 s or 1 s) gets a pass of its own for them, right after the
    // windows end to end, so the boxes have names soon. It leaves the step
    // the results report as it was.
    let (passes, naming_pass) = passes_for(method, step_secs, names);
    let key = (channels, method);
    // The new run starts with the windows of these channels that are scored
    // already: the readings the live view made (`played`), which are the
    // windows Analyse gives for their starts, and those of an earlier Analyse
    // that one of the passes would give. Each pass then leaves them out.
    let wanted = |w: &WindowScores| {
        w.live
            || passes
                .iter()
                .any(|p| on_pass(method, &p.offsets, w.start_s))
    };
    begin_run(state, key, choice, ready, step_secs, wanted);
    let length = parts::Length {
        rate,
        total: source.total_samples(),
    };
    state.classifier.results().update(|m| {
        if let Some(r) = m.get_mut(&key) {
            r.asked.add(None, length, method);
        }
    });
    let running = |fraction, refining, naming_boxes, finding_boxes| {
        state.classifier.run().set(RunStatus::Running {
            file_id: channels.file,
            method,
            fraction,
            refining,
            naming_boxes,
            finding_boxes,
            of_part: false,
        })
    };
    // Bird boxes are named first: Just-Bird finds them if the file does not
    // have them yet, then the windows round them are scored before the rest.
    let mut spans = Vec::new();
    // The share of the run's windows that are BirdBox's.
    let mut boxes_share = 0.0;
    if names {
        if finds {
            let clips = clips_left(state, channels, length, None);
            let windows = (passes.iter())
                .map(|p| windows_left(state, key, length, &p.offsets, None))
                .sum::<usize>();
            boxes_share = clips as f64 / (clips + windows).max(1) as f64;
            let progress = |fraction| running(boxes_share * fraction, None, false, true);
            progress(0.0);
            box_pass(state, generation, channels, &*source, rate, None, progress).await?;
        }
        spans = boxes::box_spans(state, channels);
    }
    let steps = plan_steps(&passes, naming_pass, &spans, model_rate);
    let left: Vec<usize> = (steps.iter())
        .map(|s| windows_left(state, key, length, &s.offsets, s.filter.as_ref()))
        .collect();
    for (step, (from, to)) in steps.into_iter().zip(shares(boxes_share, &left)) {
        let Step {
            offsets,
            filter,
            refining,
            naming_boxes,
            done,
        } = step;
        let part = missing_part(state, key, &*source, rate, &offsets, filter.as_ref());
        if let Some(part) = part {
            let progress = |fraction| {
                running(from + (to - from) * fraction, refining, naming_boxes, false)
            };
            progress(0.0);
            score_part(state, generation, key, &*source, rate, part, progress).await?;
        }
        if let Some(spacing) = done {
            state.classifier.results().update(|m| {
                if let Some(r) = m.get_mut(&key) {
                    r.pass_done(|start| on_pass(method, &offsets, start));
                    r.whole_file = true;
                    if let Some(spacing) = spacing {
                        r.spacing_secs = spacing as f64 / model_rate;
                    }
                }
            });
        }
    }
    state.classifier.results().update(|m| {
        if let Some(r) = m.get_mut(&key) {
            r.complete = true;
        }
    });
    Ok(())
}

/// What a run needs to begin: the file, and the names of the classes. The
/// worker has the model.
struct Ready {
    source: Arc<dyn oversample_core::audio::source::AudioSource>,
    rate: u32,
    region: Option<BatScope>,
    labels: Arc<Vec<SpeciesLabel>>,
}

/// Check that a run of `choice` on `channels` can go ahead, and load its model
/// (with `finds`, the bird box model too).
async fn load_for_run(
    state: AppState,
    generation: u32,
    channels: MeasuredChannels,
    choice: ModelChoice,
    finds: bool,
) -> Result<Ready, Stopped> {
    let method = choice.method();
    let file = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.id == channels.file)
            .map(|f| (f.audio.source.clone(), f.audio.sample_rate))
    });
    let (source, rate) = file.ok_or(ClassifierError::FileNotFound)?;
    if let Some(min) = method.min_source_rate() {
        if rate < min {
            return Err(ClassifierError::SampleRateTooLow { rate, min }.into());
        }
    }
    let mut needed = choice.files();
    if finds {
        needed.push(&catalog::JUST_BIRD);
    }
    for f in needed {
        if !store::is_downloaded(f).await {
            let downloading = state.classifier.downloads().with_untracked(|m| {
                matches!(m.get(f.id), Some(DownloadStatus::Downloading { .. }))
            });
            if !downloading {
                set_download(state, f, DownloadStatus::NotDownloaded);
            }
            return Err(ClassifierError::NotDownloaded {
                file: f.id.to_string(),
            }
            .into());
        }
    }
    worker::ensure_family(method.family());
    worker::ensure_started(state).await?;
    let (region, labels) = match choice {
        ModelChoice::BirdNet => {
            let labels = labels(state, &catalog::BIRDNET_LABELS).await?;
            worker::ensure_model(&catalog::BACKBONE).await?;
            (None, labels)
        }
        ModelChoice::Bats(scope) => {
            worker::ensure_model(&catalog::BACKBONE).await?;
            (Some(scope), load_bat_heads(state, scope).await?)
        }
        ModelChoice::Perch => {
            let labels = labels(state, &catalog::PERCH_LABELS).await?;
            worker::ensure_model(&catalog::PERCH_EMBEDDING).await?;
            worker::ensure_model(&catalog::PERCH_CLASSIFIER).await?;
            (None, labels)
        }
        ModelChoice::BirdNetV3 => {
            let labels = birdnet_v3_labels().await?;
            worker::ensure_model(&catalog::BIRDNET_V3).await?;
            if finds {
                worker::ensure_model(&catalog::JUST_BIRD).await?;
            }
            (None, labels)
        }
    };
    if !is_latest(state, generation) {
        return Err(Stopped::Superseded);
    }
    Ok(Ready {
        source,
        rate,
        region,
        labels,
    })
}

/// The passes of a run of `method` with `step_secs` between window starts
/// (`refine_passes`). With `names` (BirdNET+ V3.0's bird boxes), the windows
/// on the 1.5 s grid that name them are a pass of their own, the second, when
/// the step does not give them; true then.
fn passes_for(
    method: Method,
    step_secs: f64,
    names: bool,
) -> (Vec<oversample_ipc::classifier::Pass>, bool) {
    let window = method.window_samples() as u32;
    let mut passes = oversample_ipc::classifier::refine_passes(
        window,
        method.step_samples(step_secs).unwrap_or(window),
    );
    let grid = (oversample_ipc::classifier::boxes::CLIP_HOP_S * method.model_rate() as f64) as u32;
    let naming_pass = names && !passes.iter().any(|p| p.offsets.contains(&grid));
    if naming_pass {
        passes.insert(
            1.min(passes.len()),
            oversample_ipc::classifier::Pass {
                offsets: vec![grid],
                spacing: window,
            },
        );
    }
    (passes, naming_pass)
}

/// A time in the recording in model samples, if it is at one.
fn model_sample(method: Method, secs: f64) -> Option<u64> {
    let at = secs * method.model_rate() as f64;
    let near = at.round();
    (near >= 0.0 && (at - near).abs() < 0.01).then_some(near as u64)
}

/// True when the pass at `offsets` has a window starting at `start_s`.
fn on_pass(method: Method, offsets: &[u32], start_s: f64) -> bool {
    model_sample(method, start_s).is_some_and(|s| {
        let into = (s % method.window_samples() as u64) as u32;
        offsets.contains(&into) || (offsets.is_empty() && into == 0)
    })
}

/// Put a run in the results under `key` in place of the one there, starting
/// with the windows of that one that `wanted` picks, if it read the same audio
/// with the same model.
fn begin_run(
    state: AppState,
    key: RunKey,
    choice: ModelChoice,
    ready: Ready,
    step_secs: f64,
    wanted: impl Fn(&WindowScores) -> bool,
) {
    let Ready {
        source,
        rate,
        region,
        labels,
    } = ready;
    let secs = source.total_samples() as f64 / rate.max(1) as f64;
    // The zero-padded last window of a recording whose length was a guess at
    // the time can end before the recording does.
    let whole = |w: &WindowScores| {
        (w.end_s - (w.start_s + key.1.window_secs()).min(secs)).abs() < types::SAME_WINDOW_S
    };
    played::flush(state, worker::now_ms());
    let old_embeddings = state
        .classifier
        .embeddings()
        .try_update_untracked(|m| m.remove(&key))
        .flatten()
        .unwrap_or_default();
    let (kept, kept_embeddings) = state.classifier.results().with_untracked(|m| {
        m.get(&key)
            .filter(|r| r.source_rate == rate && r.region == region)
            .map(|r| r.picked_windows(&old_embeddings, |w| wanted(w) && whole(w)))
            .unwrap_or_default()
    });
    let (backbone, head) = model_files(choice);
    state.classifier.results().update(|m| {
        let mut run = ClassifierRun::empty(key.1, region, backbone, head, rate, labels, step_secs);
        run.windows = kept;
        m.insert(key, run);
    });
    state.classifier.embeddings().update(|m| {
        m.insert(key, kept_embeddings);
    });
}

/// A part of the recording to stream for one pass: from this sample to that.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    from: u64,
    to: u64,
    pass: worker::PassSpec,
}

/// The window starts (in model samples) that the results under `key` have.
fn stored_starts(state: AppState, key: RunKey, rate: u32) -> std::collections::HashSet<u64> {
    state.classifier.results().with_untracked(|m| {
        m.get(&key)
            .filter(|r| r.source_rate == rate)
            .map(|r| {
                r.windows
                    .iter()
                    .filter_map(|w| model_sample(key.1, w.start_s))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// How many windows [`missing_part`] has the worker score.
fn windows_left(
    state: AppState,
    key: RunKey,
    length: parts::Length,
    offsets: &[u32],
    filter: Option<&WindowFilter>,
) -> usize {
    let method = key.1;
    let stored = stored_starts(state, key, length.rate);
    let secs = |s: u64| s as f64 / method.model_rate() as f64;
    oversample_ipc::classifier::pass_starts(method, length.rate, length.total, offsets)
        .into_iter()
        .filter(|s| !stored.contains(s))
        .filter(|&s| filter.is_none_or(|f| f.keeps(secs(s), secs(s) + method.window_secs())))
        .count()
}

/// How many of BirdBox's windows in `part` (seconds) of `channels` are not
/// done.
fn clips_left(
    state: AppState,
    channels: MeasuredChannels,
    length: parts::Length,
    part: Option<(f64, f64)>,
) -> usize {
    state.classifier.boxes().with_untracked(|m| {
        let new = boxes::BoxRun::new(length.rate);
        (m.get(&channels).filter(|b| b.source_rate == length.rate))
            .unwrap_or(&new)
            .clips_left(part, length)
    })
}

/// Where the progress is at the start and at the end of each stream of a run,
/// by the windows it scores (`left`). Together they go from `from` to 1.
fn shares(from: f64, left: &[usize]) -> Vec<(f64, f64)> {
    let all = left.iter().sum::<usize>().max(1) as f64;
    let mut done = 0;
    let at = |done: usize| from + (1.0 - from) * done as f64 / all;
    (left.iter())
        .map(|n| {
            let start = at(done);
            done += n;
            (start, at(done))
        })
        .collect()
}

/// The part to stream for the windows at `offsets` that `filter` keeps and
/// that the results under `key` do not have. `None` when they have them all.
fn missing_part(
    state: AppState,
    key: RunKey,
    source: &dyn oversample_core::audio::source::AudioSource,
    rate: u32,
    offsets: &[u32],
    filter: Option<&WindowFilter>,
) -> Option<Part> {
    let stored = stored_starts(state, key, rate);
    part_for(
        key.1,
        rate,
        source.total_samples(),
        source.length_is_estimated(),
        offsets,
        filter,
        |start| stored.contains(&start),
    )
}

/// [`missing_part`] of a recording of `total` samples at `rate`; `stored` says
/// which window starts (in model samples) have results. While `guessed` (the
/// length is an estimate), the recording is always streamed to its end.
fn part_for(
    method: Method,
    rate: u32,
    total: u64,
    guessed: bool,
    offsets: &[u32],
    filter: Option<&WindowFilter>,
    stored: impl Fn(u64) -> bool,
) -> Option<Part> {
    use oversample_ipc::classifier::{pass_starts, stretch};
    let secs = |s: u64| s as f64 / method.model_rate() as f64;
    let whole = |filter: Option<&WindowFilter>, skip| Part {
        from: 0,
        to: total,
        pass: worker::PassSpec {
            offsets: offsets.to_vec(),
            filter: filter.cloned(),
            skip,
            origin_s: 0.0,
        },
    };
    let mut starts = pass_starts(method, rate, total, offsets);
    if guessed {
        starts.retain(|&s| stored(s));
        return Some(whole(filter, starts.into_iter().map(secs).collect()));
    }
    let all = starts.len();
    starts.retain(|&s| {
        !stored(s) && filter.is_none_or(|f| f.keeps(secs(s), secs(s) + method.window_secs()))
    });
    let (&first, &last) = (starts.first()?, starts.last()?);
    if starts.len() == all {
        return Some(whole(None, Vec::new()));
    }
    let s = stretch(method, rate, total, first, last);
    let skip = pass_starts(method, rate, s.to - s.from, offsets)
        .into_iter()
        .filter(|&c| starts.binary_search(&(c + s.origin)).is_err())
        .map(secs)
        .collect();
    Some(Part {
        from: s.from,
        to: s.to,
        pass: worker::PassSpec {
            offsets: offsets.to_vec(),
            skip,
            origin_s: secs(s.origin),
            ..Default::default()
        },
    })
}

/// Score the windows of `part` in the tab's worker.
async fn score_part(
    state: AppState,
    generation: u32,
    key: RunKey,
    source: &dyn oversample_core::audio::source::AudioSource,
    rate: u32,
    part: Part,
    progress: impl Fn(f64),
) -> Result<(), Stopped> {
    // About two windows per piece, as for the windows end to end, so a
    // Stop never waits behind many slow windows.
    let piece_secs =
        WINDOWS_PER_PIECE * key.1.window_secs() / part.pass.offsets.len().max(1) as f64;
    let piece = ((piece_secs * rate as f64) as u64).max(4096);
    worker::start(generation, key, rate, part.pass, worker::BoxPass::None)?;
    stream_pass(
        state,
        generation,
        key.0,
        source,
        generation,
        piece,
        (part.from, part.to),
        progress,
    )
    .await
}

/// One stream of the recording through the worker in an Analyse.
#[derive(Clone, Debug, PartialEq)]
struct Step {
    /// The windows it cuts (`oversample_ipc::classifier::Pass::offsets`).
    offsets: Vec<u32>,
    /// The ones of those it scores; all without a filter.
    filter: Option<WindowFilter>,
    /// For [`RunStatus::Running`].
    refining: Option<f64>,
    naming_boxes: bool,
    /// `Some` when it completes a pass over the whole recording, with the
    /// spacing the results then have between window starts, in model
    /// samples (`None` leaves the spacing as it was).
    done: Option<Option<u32>>,
}

/// The steps of an Analyse with `passes` (`refine_passes`, with the 1.5 s
/// grid's pass second when `naming_pass` added it). With bird box `spans`,
/// the windows end to end and the 1.5 s grid's (the first two passes) that
/// overlap a box are scored first, and then the rest of each. The windows
/// scored are the same as without spans, each once.
fn plan_steps(
    passes: &[oversample_ipc::classifier::Pass],
    naming_pass: bool,
    spans: &[(f64, f64)],
    model_rate: f64,
) -> Vec<Step> {
    let filter = |inside| {
        (!spans.is_empty()).then(|| WindowFilter {
            spans: spans.to_vec(),
            inside,
        })
    };
    let mut steps = Vec::new();
    for (p, pass) in passes.iter().enumerate() {
        let naming = naming_pass && p == 1;
        // The extra pass for the bird boxes does not change the spacing.
        let done = Some((!naming).then_some(pass.spacing));
        let refining = (p > 0 && !naming).then(|| pass.spacing as f64 / model_rate);
        if p < 2 && !spans.is_empty() {
            steps.insert(
                p,
                Step {
                    offsets: pass.offsets.clone(),
                    filter: filter(true),
                    refining: None,
                    naming_boxes: true,
                    done: None,
                },
            );
            // The boxes have their names by now: the rest of the grid is
            // more 3 s windows over the whole recording. Not "refining":
            // the step the results report stays as it was.
            steps.push(Step {
                offsets: pass.offsets.clone(),
                filter: filter(false),
                refining,
                naming_boxes: false,
                done,
            });
        } else {
            steps.push(Step {
                offsets: pass.offsets.clone(),
                filter: None,
                refining,
                naming_boxes: naming,
                done,
            });
        }
    }
    steps
}

/// Find the bird boxes of file `file_id` (the current file) with BirdBox's
/// Just-Bird alone: no BirdNET+ V3.0 scores, so the boxes have no names
/// until an Analyse. Runs only when the box model is on this device, and
/// never downloads. Cancels any other run; Stop ends it as any run. The
/// status is [`RunStatus::FindingBoxes`] while it runs, then `Idle`, or
/// [`RunStatus::FindingBoxesFailed`] when it fails.
pub fn find_boxes(state: AppState, file_id: u64) {
    cancel(state);
    let generation = next_generation(state);
    state.classifier.run().set(RunStatus::FindingBoxes {
        file_id,
        fraction: None,
    });
    let channels = measured_untracked(state, file_id);
    spawn_local(async move {
        let res = find_boxes_task(state, generation, channels).await;
        if !is_latest(state, generation) {
            return;
        }
        state.classifier.run().set(match res {
            Err(Stopped::Failed(error)) => {
                log::warn!("bird boxes of file {file_id}: {error}");
                RunStatus::FindingBoxesFailed { file_id, error }
            }
            _ => RunStatus::Idle,
        });
    });
}

async fn find_boxes_task(
    state: AppState,
    generation: u32,
    channels: MeasuredChannels,
) -> Result<(), Stopped> {
    let file_id = channels.file;
    let method = Method::BirdNetV3;
    let file = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.id == file_id)
            .map(|f| (f.audio.source.clone(), f.audio.sample_rate))
    });
    let (source, rate) = file.ok_or(ClassifierError::FileNotFound)?;
    if !store::is_downloaded(&catalog::JUST_BIRD).await {
        return Err(ClassifierError::NotDownloaded {
            file: catalog::JUST_BIRD.id.to_string(),
        }
        .into());
    }
    worker::ensure_family(method.family());
    worker::ensure_started(state).await?;
    worker::ensure_model(&catalog::JUST_BIRD).await?;
    if !is_latest(state, generation) {
        return Err(Stopped::Superseded);
    }
    let progress = |fraction| {
        state.classifier.run().set(RunStatus::FindingBoxes {
            file_id,
            fraction: Some(fraction),
        })
    };
    progress(0.0);
    box_pass(state, generation, channels, &*source, rate, None, progress).await
}

/// Find the bird boxes of `channels` in `part` (seconds; `None` is the whole
/// recording) with Just-Bird alone. The boxes they have at this sample rate
/// stay, and their windows are not run again. Just-Bird must be loaded in the
/// worker. `progress` gets the share of the audio done.
async fn box_pass(
    state: AppState,
    generation: u32,
    channels: MeasuredChannels,
    source: &dyn oversample_core::audio::source::AudioSource,
    rate: u32,
    part: Option<(f64, f64)>,
    progress: impl Fn(f64),
) -> Result<(), Stopped> {
    let method = Method::BirdNetV3;
    state.classifier.boxes().maybe_update(|m| {
        let have = m.get(&channels).is_some_and(|b| b.source_rate == rate);
        if !have {
            m.insert(channels, boxes::BoxRun::new(rate));
        }
        !have
    });
    let length = parts::Length {
        rate,
        total: source.total_samples(),
    };
    let missing = state.classifier.boxes().with_untracked(|m| {
        m.get(&channels)?
            .missing(part, length, source.length_is_estimated())
    });
    let Some(missing) = missing else {
        return Ok(());
    };
    let run_id = generation;
    worker::start(
        run_id,
        (channels, method),
        rate,
        missing.pass,
        worker::BoxPass::Only {
            to_end: missing.to == length.total,
        },
    )?;
    let piece_secs = WINDOWS_PER_PIECE * method.window_secs();
    let piece = ((piece_secs * rate as f64) as u64).max(4096);
    stream_pass(
        state,
        generation,
        channels,
        source,
        run_id,
        piece,
        (missing.from, missing.to),
        progress,
    )
    .await
}

/// Send `part` of the recording (samples from and to), read as `channels`, to
/// the worker for one pass that [`worker::start`] began, `piece` samples at a
/// time, and wait until the worker has scored its last window. `progress` gets
/// the share of the part done. Stops when the user switches files or chooses
/// other channels.
#[allow(clippy::too_many_arguments)]
async fn stream_pass(
    state: AppState,
    generation: u32,
    channels: MeasuredChannels,
    source: &dyn oversample_core::audio::source::AudioSource,
    run_id: u32,
    piece: u64,
    part: (u64, u64),
    progress: impl Fn(f64),
) -> Result<(), Stopped> {
    let still_wanted = || is_latest(state, generation) && is_current(state, channels);
    let res = stream_in(
        worker::Lane::Tab,
        source,
        channels.view,
        run_id,
        piece,
        part,
        progress,
        still_wanted,
    )
    .await;
    if res.is_err() && !still_wanted() && is_latest(state, generation) {
        cancel(state);
    }
    res
}

/// Send samples `from` to `to` of the recording, read as `view`, to `lane`'s
/// worker for one pass that [`worker::start_in`] began, `piece` samples at a
/// time, and wait until the worker has scored its last window. `progress` gets
/// the share of them done. Stops, as [`Stopped::Superseded`], once
/// `still_wanted` is false.
#[allow(clippy::too_many_arguments)]
async fn stream_in(
    lane: worker::Lane,
    source: &dyn oversample_core::audio::source::AudioSource,
    view: crate::audio::source::ChannelView,
    run_id: u32,
    piece: u64,
    (from, to): (u64, u64),
    progress: impl Fn(f64),
    still_wanted: impl Fn() -> bool,
) -> Result<(), Stopped> {
    let mut acks: std::collections::VecDeque<(worker::Waiter, u64)> = Default::default();
    let mut at = from;
    let mut seq = 0u32;
    let set_progress = |done: u64| {
        progress(if to > from {
            (done - from) as f64 / (to - from) as f64
        } else {
            1.0
        })
    };
    while at < to {
        let len = piece.min(to - at) as usize;
        let read =
            crate::audio::streaming_source::read_region_ready(source, view, at, len).await;
        if !still_wanted() {
            return Err(Stopped::Superseded);
        }
        // A piece that could not be read becomes silence, so later windows keep
        // their times.
        let mut samples = read.unwrap_or_else(|| vec![0.0; len]);
        if samples.len() < len {
            if source.length_is_estimated() {
                // The end of a file whose length was a guess.
                if !samples.is_empty() {
                    let done = at + samples.len() as u64;
                    acks.push_back((worker::send_chunk_in(lane, run_id, seq, &samples)?, done));
                }
                break;
            }
            // A piece that could not be read: silence, so later times hold.
            samples.resize(len, 0.0);
        }
        acks.push_back((
            worker::send_chunk_in(lane, run_id, seq, &samples)?,
            at + len as u64,
        ));
        seq += 1;
        at += len as u64;
        while acks.len() >= IN_FLIGHT {
            let (w, done) = acks.pop_front().expect("non-empty");
            worker::wait(w).await?;
            set_progress(done);
        }
    }
    while let Some((w, done)) = acks.pop_front() {
        worker::wait(w).await?;
        set_progress(done);
    }
    if !still_wanted() {
        return Err(Stopped::Superseded);
    }
    worker::wait(worker::finish_in(lane, run_id)?).await?;
    Ok(())
}

/// Score file `file_id`'s stored BattyBirdNET results for the channels now
/// chosen with `scope`'s head (or every head), replacing their scores and
/// labels. Downloads the heads and labels if needed. Fails at once with
/// [`ClassifierError::Busy`] while a run is going and with
/// [`ClassifierError::NoResults`] when the file has no bat results; later
/// errors go to `run()` as [`RunStatus::Failed`].
pub fn rescore(state: AppState, file_id: u64, scope: BatScope) -> Result<(), ClassifierError> {
    if state.classifier.run().with_untracked(|r| r.is_busy()) {
        return Err(ClassifierError::Busy);
    }
    let key = (measured_untracked(state, file_id), Method::Bats);
    let windows = state
        .classifier
        .results()
        .with_untracked(|m| m.get(&key).map(|r| r.windows.len()));
    if windows.unwrap_or(0) == 0 {
        return Err(ClassifierError::NoResults);
    }
    let generation = next_generation(state);
    state
        .classifier
        .run()
        .set(RunStatus::Rescoring { file_id, scope });
    spawn_local(async move {
        let res = rescore_task(state, generation, key, scope).await;
        if !is_latest(state, generation) {
            return;
        }
        let res: Result<(), ClassifierError> = match res {
            Ok(()) => Ok(()),
            Err(s) => s.into(),
        };
        state.classifier.run().set(match res {
            Ok(()) => RunStatus::Done {
                file_id,
                method: Method::Bats,
            },
            Err(error) => RunStatus::Failed {
                file_id,
                method: Method::Bats,
                error,
            },
        });
    });
    Ok(())
}

async fn rescore_task(
    state: AppState,
    generation: u32,
    key: RunKey,
    scope: BatScope,
) -> Result<(), Stopped> {
    for f in catalog::bat_label_files(scope)
        .into_iter()
        .chain(catalog::bat_heads(scope))
    {
        download_file(state, f).await?;
    }
    worker::ensure_family(Method::Bats.family());
    worker::ensure_started(state).await?;
    let labels = load_bat_heads(state, scope).await?;
    if !is_latest(state, generation) {
        return Err(Stopped::Superseded);
    }
    // Copy the embeddings into the message without cloning the Vec.
    let len = Method::Bats.embedding_len();
    let waiter = state.classifier.embeddings().with_untracked(|m| {
        let e = m.get(&key).map(Vec::as_slice).unwrap_or_default();
        let windows = (e.len() / len) as u32;
        worker::rescore(generation, windows, &e[..windows as usize * len])
    })?;
    let Reply::Rescored(top) = worker::wait(waiter).await? else {
        return Err(Stopped::Superseded);
    };
    if !is_latest(state, generation) {
        return Err(Stopped::Superseded);
    }
    state.classifier.results().update(|m| {
        if let Some(r) = m.get_mut(&key) {
            // The scores come in the embeddings' order, the order the windows
            // arrived.
            for w in r.windows.iter_mut() {
                if let Some(t) = top.get(w.slot as usize) {
                    w.top = t.clone();
                }
            }
            r.region = Some(scope);
            r.head = single_bat_head(scope);
            r.labels = labels;
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{on_pass, part_for, passes_for, plan_steps, shares, Method, Step, WindowFilter};
    use oversample_ipc::classifier::Pass;

    const RATE: f64 = 32_000.0;
    const WINDOW: u32 = 96_000;
    const GRID: u32 = 48_000;

    /// BirdNET+ V3.0's passes for `step` samples, with the 1.5 s grid's pass
    /// second.
    fn passes(step: u32) -> (Vec<Pass>, bool) {
        passes_for(Method::BirdNetV3, step as f64 / RATE, true)
    }

    type Brief = (Vec<u32>, Option<bool>, bool, Option<Option<u32>>);

    fn brief(s: &Step) -> Brief {
        (
            s.offsets.clone(),
            s.filter.as_ref().map(|f| f.inside),
            s.naming_boxes,
            s.done,
        )
    }

    #[test]
    fn without_boxes_the_steps_are_the_passes() {
        let (p, naming) = passes(WINDOW);
        let steps = plan_steps(&p, naming, &[], RATE);
        let got: Vec<_> = steps.iter().map(brief).collect();
        assert_eq!(
            got,
            vec![
                (vec![0], None, false, Some(Some(WINDOW))),
                (vec![GRID], None, true, Some(None)),
            ]
        );
        assert_eq!(steps[0].refining, None);
    }

    #[test]
    fn the_windows_round_the_boxes_come_first_then_the_rest() {
        let spans = [(4.0, 4.2)];
        // Step 3 s: the grid's pass is the extra one.
        let (p, naming) = passes(WINDOW);
        let steps = plan_steps(&p, naming, &spans, RATE);
        let got: Vec<_> = steps.iter().map(brief).collect();
        assert_eq!(
            got,
            vec![
                (vec![0], Some(true), true, None),
                (vec![GRID], Some(true), true, None),
                (vec![0], Some(false), false, Some(Some(WINDOW))),
                (vec![GRID], Some(false), false, Some(None)),
            ]
        );
        // The step stays 3 s, so neither is "refining".
        assert_eq!(steps[2].refining, None);
        assert_eq!(steps[3].refining, None);
        // Step 0.5 s: the grid's pass is the first refine pass, and the
        // later ones follow unchanged.
        let (p, naming) = passes(16_000);
        let steps = plan_steps(&p, naming, &spans, RATE);
        let got: Vec<_> = steps.iter().map(brief).collect();
        assert_eq!(got.len(), 5);
        assert_eq!(got[0], (vec![0], Some(true), true, None));
        assert_eq!(got[1], (vec![GRID], Some(true), true, None));
        assert_eq!(
            got[3],
            (vec![GRID], Some(false), false, Some(Some(GRID)))
        );
        assert_eq!(steps[3].refining, Some(1.5));
        assert_eq!(steps[4].filter, None);
        assert_eq!(steps[4].done, Some(Some(16_000)));
        assert_eq!(steps[4].offsets, p[2].offsets);
    }

    /// BirdBox had 20 of 80 windows. The bar goes from there to the end once.
    #[test]
    fn the_progress_of_a_run_goes_from_0_to_1_once() {
        let got = shares(0.25, &[10, 0, 40, 10]);
        let want = [(0.25, 0.375), (0.375, 0.375), (0.375, 0.875), (0.875, 1.0)];
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert!((g.0 - w.0).abs() < 1e-9 && (g.1 - w.1).abs() < 1e-9, "{got:?}");
        }
        // Nothing left to score.
        assert_eq!(shares(0.0, &[0, 0]), [(0.0, 0.0), (0.0, 0.0)]);
    }

    /// The window starts (s) that `part` has the worker score.
    fn scored(part: &super::Part, rate: u32) -> Vec<f64> {
        let pass = &part.pass;
        oversample_ipc::classifier::pass_starts(
            Method::BirdNetV3,
            rate,
            part.to - part.from,
            &pass.offsets,
        )
        .into_iter()
        .map(|s| s as f64 / RATE)
        .filter(|s| !pass.skip.iter().any(|k| (k - s).abs() < 1e-9))
        .map(|s| s + pass.origin_s)
        .collect()
    }

    /// Each pass streams what the results lack, and nothing when they lack
    /// nothing.
    #[test]
    fn a_pass_scores_only_the_windows_without_results() {
        const HZ: u32 = 48_000;
        // The last half second is too short for a window of its own.
        let total = 60 * HZ as u64 + HZ as u64 / 2;
        let part = |offsets: &[u32], filter: Option<&WindowFilter>, stored: &[f64]| {
            let stored: Vec<u64> = stored.iter().map(|s| (s * RATE) as u64).collect();
            part_for(Method::BirdNetV3, HZ, total, false, offsets, filter, |s| {
                stored.contains(&s)
            })
        };
        let end_to_end: Vec<f64> = (0..20).map(|k| k as f64 * 3.0).collect();
        // Nothing stored: the whole recording, as one pass.
        let p = part(&[0], None, &[]).unwrap();
        assert_eq!((p.from, p.to), (0, total));
        assert!(p.pass.skip.is_empty() && p.pass.filter.is_none());
        assert_eq!(scored(&p, HZ), end_to_end);
        // All stored (the same step again, or a finer one's first pass).
        assert_eq!(part(&[0], None, &end_to_end), None);
        // A 0.5 s step after a 1 s step: only the half seconds.
        let ones: Vec<f64> = (0..59).map(f64::from).collect();
        let halves = [16_000, 32_000, 64_000, 80_000];
        let p = part(&halves, None, &ones).unwrap();
        let got = scored(&p, HZ);
        assert!(got.iter().all(|s| (s - s.floor() - 0.5).abs() < 1e-9));
        assert_eq!(got.len(), 39);
        // Stopped part way: from a little before the first window missing.
        let p = part(&[0], None, &end_to_end[..12]).unwrap();
        assert_eq!(scored(&p, HZ), end_to_end[12..].to_vec());
        assert!(p.from > 30 * HZ as u64 && p.from <= 36 * HZ as u64);
        assert!(p.to >= 60 * HZ as u64 && p.to <= total);
        // Part of the recording: the windows that overlap 20 to 25 s.
        let range = WindowFilter {
            spans: vec![(20.0, 25.0)],
            inside: true,
        };
        let p = part(&[0], Some(&range), &[21.0]).unwrap();
        assert_eq!(scored(&p, HZ), vec![18.0, 24.0]);
        assert!((p.to - p.from) < 13 * HZ as u64);
        assert_eq!(part(&[0], Some(&range), &end_to_end), None);
    }

    #[test]
    fn windows_of_an_earlier_step_on_the_grid_of_a_pass() {
        let m = Method::BirdNetV3;
        assert!(on_pass(m, &[0], 0.0) && on_pass(m, &[0], 33.0));
        assert!(!on_pass(m, &[0], 1.0));
        assert!(on_pass(m, &[32_000, 64_000], 31.0));
        assert!(!on_pass(m, &[32_000, 64_000], 30.0));
        assert!(!on_pass(m, &[0, 32_000, 64_000], 30.25));
        assert!(!on_pass(m, &[0], -3.0));
        assert!(on_pass(Method::Bats, &[0], 0.5625 * 7.0));
    }
}
