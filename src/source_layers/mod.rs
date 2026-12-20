//! Source layers (beta): a neural network's pictures of the sound in view,
//! drawn over the spectrogram in three colours: the lines of tonal sources
//! (direct sound), transients (clicks and strikes), and the level of echoes.
//!
//! A try-out of the network from `batchi-extras/synth-scenes`
//! (`app/export.py` there describes its inputs and outputs). The switch is
//! offered in desktop web browsers only: not in the Tauri apps, and not on
//! phones or tablets.
//!
//! The model file (55 MB) is not part of the repository or of any build. It
//! is a catalog file ([`MODEL_FILE`], `catalog::SOURCE_LAYERS`): the first
//! time the user turns the switch on, the app downloads it with the
//! classifier's store (`crate::classifier::store`, kept in OPFS), with the
//! progress under the switch, and then uses the stored copy. The switch
//! turns itself on at start only when the model is already stored, so a
//! download always starts from a click.
//!
//! For trying new models: when the page is served from localhost over http
//! and `dev-models/source_layers.onnx` is there (a copy or a symlink), that
//! file is used directly and nothing is downloaded. Trunk copies the folder
//! into the build, and `scripts/trunk-release.sh` leaves it out of shipped
//! builds.
//!
//! The network runs with onnxruntime-web in workers of its own
//! (`js/source-layers-worker.js`, see [`worker`]), one thread each, several
//! tiles side by side. Each worker reads the model itself (from OPFS or the
//! localhost file), so the page never holds a copy for each worker. The
//! runtime (its wasm is 15 MB) is not in the repository: the worker imports
//! version 1.31.1 from jsDelivr. The worker script itself is in every build.
//! One tile is 256 columns of 128 samples (32,768 samples), computed from
//! 384 columns with 64 columns of context on each side. A tile takes
//! seconds, so tiles are computed only after the view has been still for
//! [`STILL_MS`], from the middle of the view outwards, and kept in [`cache`]
//! while the user pans and zooms. A view of more than [`VIEW_TILE_LIMIT`]
//! tiles gets only the middle ones, with a note to zoom in.
//!
//! Zoomed in, where a network column is several pixels wide, the layers take
//! their detail from the spectrogram's own tiles ([`detail`]), unless "Detail"
//! in the View menu is set to Model ([`DetailFrom`]).
//!
//! An MP4 export can draw the layers too ([`export`]): it computes every
//! tile its frames need, with no limit, through the same workers and ahead of
//! the view's tiles, and keeps them in a store of its own.

pub mod cache;
pub mod detail;
pub mod export;
pub mod menu;
mod moving;
pub mod overlay;
mod worker;

use crate::audio::source::ChannelView;
use crate::classifier::DownloadStatus;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use reactive_stores::Store;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use wasm_bindgen_futures::spawn_local;

/// Samples the network takes: 384 columns of 128.
pub const SOURCE_LAYERS_INPUT: usize = 49_152;
/// Columns the network gives for one input.
pub const SOURCE_LAYERS_COLUMNS: usize = 384;
/// Rows of each picture, 0 Hz to half the sample rate.
pub const SOURCE_LAYERS_ROWS: usize = 1024;
/// Pictures the network gives: lines, transients, echo.
pub const SOURCE_LAYERS_COUNT: usize = 3;

/// Where a model file for local development is looked for, relative to the
/// page, when the page is served from localhost.
const DEV_MODEL_URL: &str = "dev-models/source_layers.onnx";
/// The model everywhere else: downloaded and stored like the classifiers'.
pub const MODEL_FILE: crate::classifier::catalog::ModelFile =
    crate::classifier::catalog::SOURCE_LAYERS;

/// Where the workers load the model from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelSource {
    /// [`DEV_MODEL_URL`], on localhost.
    DevFile,
    /// [`MODEL_FILE`] in the store.
    Stored,
}
/// Samples in one network column.
pub const HOP: u64 = 128;
/// Columns kept from each network run.
pub const TILE_COLUMNS: usize = 256;
/// Columns of context thrown away on each side.
pub const CONTEXT_COLUMNS: usize = 64;
/// Samples one tile covers.
pub const TILE_SAMPLES: u64 = TILE_COLUMNS as u64 * HOP;
/// How long the view must stay still before tiles are computed.
const STILL_MS: i32 = 1000;
/// Most tiles computed for one view: its middle ones, with a note to zoom in
/// for the rest. Their packed pictures fit the cache's budget even if none
/// of them packed smaller (256 tiles of 0.8 MB are 200 MB of 256 MB), so a
/// view's first tiles are never dropped to make room for its last. 256
/// tiles are 22 s of a 384 kHz recording and take 6 to 8 minutes with 4
/// workers.
pub const VIEW_TILE_LIMIT: usize = 256;
/// The network reads absolute levels. Its training scenes, and the
/// pictures made outside the app (`examples10.py`), have the loudest stretch
/// at an RMS of about 1. So every tile of a file gets the same gain: the one
/// that brings the file's loudest block ([`loudest_rms`]) to an RMS of 1. A
/// gain for each tile was tried: it raised the hiss between calls until the
/// network drew faint lines all through it, in blocks one tile wide.

/// The three pictures, in the network's output order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Lines,
    Transients,
    Echo,
}

impl Layer {
    pub const ALL: [Layer; SOURCE_LAYERS_COUNT] = [Layer::Lines, Layer::Transients, Layer::Echo];

    pub fn label(self) -> &'static str {
        match self {
            Layer::Lines => "Lines",
            Layer::Transients => "Transients",
            Layer::Echo => "Echo",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// What the overlay is doing, for the line under the switch.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Idle,
    /// Downloading and building the model.
    LoadingModel,
    /// Computing `done` of `total` tiles for the view.
    Computing { done: u32, total: u32 },
    /// The view holds more than [`VIEW_TILE_LIMIT`] tiles. The longest view,
    /// in seconds, that is always computed.
    ZoomedOut(f64),
}

/// "Detail" under the layers' checkboxes: what the layers are drawn from when
/// they are zoomed in so far that the spectrogram's columns are finer than the
/// network's. Further out the two choices look the same.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DetailFrom {
    /// The network's pictures as they are.
    Model,
    /// The network's pictures and the spectrogram's tiles ([`detail`]).
    #[default]
    Spectrogram,
}

impl DetailFrom {
    pub const ALL: [DetailFrom; 2] = [Self::Model, Self::Spectrogram];

    pub fn label(self) -> &'static str {
        match self {
            Self::Model => "Model",
            Self::Spectrogram => "Spectrogram",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Spectrogram => "spectrogram",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s {
            "model" => Self::Model,
            _ => Self::Spectrogram,
        }
    }

    /// The level of detail of the spectrogram tiles that the layers are drawn
    /// with at `zoom`. `None`: the network's pictures are used as they are.
    pub fn lod(self, zoom: f64) -> Option<u8> {
        match self {
            Self::Model => None,
            Self::Spectrogram => detail::lod(zoom),
        }
    }
}

#[derive(Clone, Debug, Store)]
pub struct SourceLayersState {
    /// The switch can be offered here (a desktop web browser). `None` until
    /// the model's place has been looked up; the switch is shown only when
    /// true.
    pub available: Option<bool>,
    /// The workers use the localhost file ([`ModelSource::DevFile`]) rather
    /// than the stored model.
    pub dev_file: bool,
    /// The stored model is on this device: a copy of the classifier's
    /// download status for [`MODEL_FILE`], which changes with every progress
    /// update of any model download, so that only a change of this flag
    /// reruns the tile Effect.
    pub model_stored: bool,
    /// "Source layers (beta)". Off at start, then turned on if it was on
    /// last time and the model is on this device.
    pub enabled: bool,
    /// Which of [`Layer::ALL`] are drawn.
    pub shown: [bool; SOURCE_LAYERS_COUNT],
    /// "Detail": kept from one visit to the next.
    pub detail_from: DetailFrom,
    pub status: Status,
    /// Why the model could not be loaded, after the switch turned itself
    /// off for that. Cleared when the switch is turned on again.
    pub load_error: Option<String>,
    /// Goes up whenever a tile is added to the cache, so the overlay redraws.
    pub tiles_ready: u32,
    /// Goes up in the frame after a redraw that left some tiles' pictures to
    /// make ([`overlay::draw`]), so that the next redraw makes more of them.
    pub pictures_left: u32,
    /// The time per tile, in ms, of the last batch of tiles that kept every
    /// worker busy: the batch's time from its first tile to its last, model
    /// loading included, over its tiles. `None` until one has run. The MP4
    /// export's wait estimate uses it.
    pub ms_per_tile: Option<f64>,
}

impl Default for SourceLayersState {
    fn default() -> Self {
        Self {
            available: None,
            dev_file: false,
            model_stored: false,
            enabled: false,
            shown: [true; SOURCE_LAYERS_COUNT],
            detail_from: crate::settings::get_raw(crate::settings::keys::SOURCE_LAYERS_DETAIL)
                .map(|v| DetailFrom::from_key(&v))
                .unwrap_or_default(),
            status: Status::Idle,
            load_error: None,
            tiles_ready: 0,
            pictures_left: 0,
            ms_per_tile: None,
        }
    }
}

/// The file the overlay is drawn on, when it can be: a single file (no
/// timeline), not a recording or live input, in the plain spectrogram view.
#[derive(Clone)]
pub struct Target {
    pub file_id: u64,
    pub view: ChannelView,
    pub rate: u32,
    pub total: u64,
    pub source: Arc<dyn crate::audio::source::AudioSource>,
}

/// The current file when the overlay can be drawn on it. Tracks the
/// signals it reads.
pub fn target(state: AppState) -> Option<Target> {
    if state.viewmode.main_view().get() != crate::state::MainView::Spectrogram {
        return None;
    }
    file_target(state)
}

/// [`target`] without the spectrogram view: an MP4 export always draws the
/// spectrogram, whichever view is on screen. Tracks the signals it reads.
pub fn file_target(state: AppState) -> Option<Target> {
    if state.timeline.active().with(|t| t.is_some())
        || state.display.transform().get()
        || state.display.xform_enabled().get()
        || state.display.decimate_effective().get() > 0
        || state.sound_in()
    {
        return None;
    }
    let index = state.library.current_index().get()?;
    let view = state.viewmode.channel_view().get();
    state.library.files().with(|files| {
        let f = files.get(index)?;
        if f.is_recording || f.is_live_listen {
            return None;
        }
        Some(Target {
            file_id: f.id,
            view: f.audio.source.shown_view(view),
            rate: f.audio.sample_rate,
            total: f.audio.source.total_samples(),
            source: f.audio.source.clone(),
        })
    })
}

/// The longest view, in seconds, whose tiles are all computed: a view of
/// `VIEW_TILE_LIMIT - 1` tiles' length touches at most `VIEW_TILE_LIMIT`
/// tiles, wherever it starts.
pub fn longest_full_view(rate: f64) -> f64 {
    (VIEW_TILE_LIMIT as u64 - 1) as f64 * TILE_SAMPLES as f64 / rate
}

/// `Some(longest)` when the view on screen holds more than
/// [`VIEW_TILE_LIMIT`] tiles, so only its middle gets layers, with
/// [`longest_full_view`]. Reads without tracking.
pub fn partial_view(state: AppState, t: &Target) -> Option<f64> {
    (view_tiles(state, t).len() > VIEW_TILE_LIMIT).then(|| longest_full_view(f64::from(t.rate)))
}

/// The tiles of the view on screen, from the middle outwards. Reads without
/// tracking.
fn view_tiles(state: AppState, t: &Target) -> Vec<u64> {
    let scroll = state.view.scroll_offset().get_untracked();
    let width = state.viewmode.spectrogram_canvas_width().get_untracked();
    let zoom = state.view.zoom_level().get_untracked();
    let index = state.library.current_index().get_untracked();
    let time_res = state.library.files().with_untracked(|files| {
        index
            .and_then(|i| files.get(i))
            .map(|f| f.spectrogram.time_resolution)
            .unwrap_or(1.0)
    });
    let visible = crate::viewport::visible_time(width, zoom, time_res);
    let rate = f64::from(t.rate);
    tiles_for(scroll * rate, (scroll + visible) * rate, t.total)
}

/// Why nothing is drawn although the switch is on, as a note for the user.
/// `None` when the layers can be drawn. Reads without tracking.
pub fn blocked_note(state: AppState) -> Option<&'static str> {
    if state.sound_in_untracked() {
        Some("Source layers are off while recording or listening")
    } else if state.timeline.active().with_untracked(|t| t.is_some()) {
        Some("Source layers are off in a timeline")
    } else if state.display.transform().get_untracked()
        || state.display.xform_enabled().get_untracked()
        || state.display.decimate_effective().get_untracked() > 0
    {
        Some("Source layers are off while XForm is on")
    } else if state.viewmode.main_view().get_untracked() != crate::state::MainView::Spectrogram {
        Some("Source layers show in the Spec view only")
    } else {
        None
    }
}

/// The tiles that cover samples `start..end`, from the middle outwards.
pub fn tiles_for(start: f64, end: f64, total: u64) -> Vec<u64> {
    if total == 0 || end <= 0.0 {
        return Vec::new();
    }
    let last_tile = (total - 1) / TILE_SAMPLES;
    // Tile k's columns are centred on k * TILE_SAMPLES + j * HOP, each 128
    // samples wide, so it spans half a column either side of that.
    let half = (HOP / 2) as f64;
    let first = ((start.max(0.0) + half) / TILE_SAMPLES as f64).floor() as u64;
    let last = (((end - half).max(0.0)) / TILE_SAMPLES as f64).floor() as u64;
    let (first, last) = (first.min(last_tile), last.min(last_tile));
    if last < first {
        return Vec::new();
    }
    let mid = (first + last) as f64 / 2.0;
    let mut tiles: Vec<u64> = (first..=last).collect();
    tiles.sort_by(|a, b| {
        (*a as f64 - mid)
            .abs()
            .total_cmp(&(*b as f64 - mid).abs())
            .then(a.cmp(b))
    });
    tiles
}

/// Work waiting for the worker: tiles of one file, in order.
struct Queue {
    target: Target,
    tiles: VecDeque<u64>,
    total: u32,
    done: u32,
}

/// Tiles an MP4 export needs ([`export`]). Runners take these before the
/// view's tiles, and the view's Effect never replaces them.
struct ExportJob {
    id: u32,
    target: Target,
    tiles: VecDeque<u64>,
    /// Tiles computed and not yet collected by the export: the kept columns
    /// ([`cache::middle_columns`]), or `None` when the audio could not be
    /// read.
    results: Vec<(u64, Option<Vec<u8>>)>,
    failure: Option<ExportFailure>,
}

/// Why an export's tiles could not all be computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFailure {
    /// The model could not be loaded.
    Load,
    /// A worker stopped or the network failed.
    Run,
}

/// One tile for a runner, from the export's job (with its id) or the view's
/// queue.
struct Work {
    target: Target,
    tile: u64,
    export: Option<u32>,
}

thread_local! {
    static QUEUE: RefCell<Option<Queue>> = const { RefCell::new(None) };
    static EXPORT_JOB: RefCell<Option<ExportJob>> = const { RefCell::new(None) };
    static NEXT_EXPORT_ID: Cell<u32> = const { Cell::new(1) };
    /// Tasks working through the queue ([`runner`]), each with a worker.
    static RUNNERS: Cell<usize> = const { Cell::new(0) };
    /// When the runners started, from none running, and the tiles they have
    /// computed since: logged when the last one stops.
    static BATCH: Cell<(f64, u32)> = const { Cell::new((0.0, 0)) };
    /// Goes up with every view change; a waiting task that finds it changed
    /// stops.
    static GENERATION: Cell<u32> = const { Cell::new(0) };
    /// The RMS of each file's loudest block, by (file id, channel view).
    static FILE_RMS: RefCell<Vec<((u64, ChannelView), f32)>> = const { RefCell::new(Vec::new()) };
}

/// True when the page is served from this computer over http, the only
/// place the development model file can be (`trunk serve`).
fn is_local_dev() -> bool {
    let Some(loc) = web_sys::window().map(|w| w.location()) else {
        return false;
    };
    let host = loc.hostname().unwrap_or_default();
    loc.protocol().ok().as_deref() == Some("http:")
        && matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

/// Looks for the model file. A dev server answers a missing file with the
/// page itself, so an HTML answer or a small one counts as missing.
async fn dev_model_present(log_missing: bool) -> bool {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let Some(window) = web_sys::window() else {
        return false;
    };
    let init = web_sys::RequestInit::new();
    init.set_method("HEAD");
    let Ok(resp) = JsFuture::from(window.fetch_with_str_and_init(DEV_MODEL_URL, &init)).await
    else {
        return false;
    };
    let Ok(resp) = resp.dyn_into::<web_sys::Response>() else {
        return false;
    };
    let headers = resp.headers();
    let kind = headers
        .get("content-type")
        .ok()
        .flatten()
        .unwrap_or_default();
    let len: u64 = headers
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    let found = resp.ok() && !kind.contains("html") && len > 1_000_000;
    if !found && log_missing {
        web_sys::console::log_1(
            &format!(
                "source layers: no model at {DEV_MODEL_URL} (HTTP {}, {kind}, {len} bytes), using the stored model",
                resp.status()
            )
            .into(),
        );
    }
    found
}

/// The stored model's download status, as the classifier keeps it. Tracks.
fn download_status(state: AppState) -> Option<DownloadStatus> {
    state
        .classifier
        .downloads()
        .with(|m| m.get(MODEL_FILE.id).cloned())
}

/// True when the workers can load the model without a download: the
/// localhost file is used, or the stored model is on this device. Tracks the
/// signals it reads.
pub fn model_ready(state: AppState) -> bool {
    state.source_layers.dev_file().get() || state.source_layers.model_stored().get()
}

/// How much of the model has been downloaded (0 to 1), while it downloads.
/// Tracks.
pub fn download_fraction(state: AppState) -> Option<f64> {
    match download_status(state) {
        Some(DownloadStatus::Downloading { fraction }) => Some(fraction),
        _ => None,
    }
}

/// Where new workers load the model from. Reads without tracking.
fn model_source(state: AppState) -> ModelSource {
    if state.source_layers.dev_file().get_untracked() {
        ModelSource::DevFile
    } else {
        ModelSource::Stored
    }
}

/// Turns the switch on when it was on last time and the model can be loaded
/// without a download.
fn restore_switch(state: AppState) {
    if untrack(|| model_ready(state))
        && crate::settings::get_bool(crate::settings::keys::SOURCE_LAYERS_ON, false)
    {
        let _ = state.source_layers.enabled().try_set(true);
    }
}

/// Uses the localhost model file from now on. Workers that loaded the stored
/// model, and their tiles, are dropped; the tile Effect starts new ones.
fn use_dev_file(state: AppState) {
    let sl = state.source_layers;
    if sl.enabled().try_get_untracked() == Some(true) {
        stop();
        cache::clear();
    }
    let _ = sl.dev_file().try_set(true);
    let _ = sl.available().try_set(Some(true));
    restore_switch(state);
}

/// Finds the model and offers the switch: the localhost file when there is
/// one, else the stored model, which is downloaded when the switch is turned
/// on.
async fn find_model(state: AppState) {
    let local = is_local_dev();
    if local && dev_model_present(true).await {
        use_dev_file(state);
        return;
    }
    let stored = crate::classifier::store::is_downloaded(&MODEL_FILE).await;
    // A status set meanwhile (the classifier panel's check) is left alone.
    if untrack(|| download_status(state)).is_none() {
        let status = if stored {
            DownloadStatus::Downloaded
        } else {
            DownloadStatus::NotDownloaded
        };
        crate::classifier::set_download(state, &MODEL_FILE, status);
    }
    // Set here as well as by the copying Effect, which runs later, so that
    // `restore_switch` sees it.
    let downloaded = untrack(|| download_status(state)) == Some(DownloadStatus::Downloaded);
    let _ = state.source_layers.model_stored().try_set(downloaded);
    let _ = state.source_layers.available().try_set(Some(true));
    restore_switch(state);
    if !local {
        return;
    }
    // A page that reloads at the end of a `trunk serve` rebuild can ask
    // before the model file has been copied into place, so on localhost a
    // missing file is looked for again for as long as the page is open:
    // every 5 s for 2 minutes, then every 30 s (a release build can take 10
    // minutes).
    for attempt in 0u32.. {
        crate::web_util::sleep_ms(if attempt < 24 { 5000 } else { 30_000 }).await;
        if dev_model_present(false).await {
            use_dev_file(state);
            return;
        }
    }
}

/// What went wrong with a download, for the line under the switch.
fn download_error_detail(e: &crate::classifier::ClassifierError) -> String {
    match e {
        crate::classifier::ClassifierError::Download { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// Downloads the model after the switch was turned on, with the progress
/// under the switch. When the download fails the switch turns itself off and
/// shows why. Turning the switch off stops the download
/// ([`crate::classifier::cancel_download`]), with no error shown.
async fn download_model(state: AppState) {
    let sl = state.source_layers;
    if let Err(e) = crate::classifier::download_file(state, &MODEL_FILE).await {
        if crate::classifier::store::is_cancelled(&e) {
            web_sys::console::log_1(&"source layers: model download cancelled".into());
            return;
        }
        web_sys::console::warn_1(&format!("source layers: {e}").into());
        if sl.enabled().try_get_untracked() == Some(true) && !untrack(|| model_ready(state)) {
            let _ = sl.enabled().try_set(false);
            let _ = sl.load_error().try_set(Some(format!(
                "the model could not be downloaded: {}",
                download_error_detail(&e)
            )));
        }
    }
}

/// Deletes the stored model from this device. Turns the switch off first,
/// which stops the workers and frees their copies of the model; the menu
/// then offers the download again.
pub fn delete_model(state: AppState) {
    let _ = state.source_layers.enabled().try_set(false);
    crate::classifier::delete_files(state, vec![&MODEL_FILE]);
}

/// Starts the overlay's Effects. Call once at startup.
pub fn install(state: AppState) {
    let sl = state.source_layers;
    if state.is_tauri || state.is_mobile_platform {
        sl.available().set(Some(false));
    } else {
        spawn_local(find_model(state));
    }

    // Copies the classifier's download status into `model_stored`.
    Effect::new(move || {
        let stored = download_status(state) == Some(DownloadStatus::Downloaded);
        if sl.model_stored().get_untracked() != stored {
            sl.model_stored().set(stored);
        }
    });

    // On: download the model if it is not on this device. Off: stop the
    // worker, which gives its memory back, and forget the tiles.
    Effect::new(move |was_on: Option<bool>| {
        let on = sl.enabled().get();
        // The switch is remembered once the model has been found, so the
        // start-up value (off) never overwrites the saved one.
        if was_on.is_some() && was_on != Some(on) {
            crate::settings::set_bool(crate::settings::keys::SOURCE_LAYERS_ON, on);
        }
        if on {
            sl.load_error().set(None);
            if !untrack(|| model_ready(state)) {
                spawn_local(download_model(state));
            }
        }
        if was_on == Some(true) && !on {
            crate::classifier::cancel_download(state, &MODEL_FILE);
            // The computed tiles are kept, so switching back on draws them
            // at once. The cache drops the least recently used ones when it
            // is full, and all of them when the model changes.
            stop();
            sl.status().set(Status::Idle);
        }
        on
    });

    Effect::new(move || {
        if !sl.enabled().get() || sl.available().get() != Some(true) || !model_ready(state) {
            return;
        }
        let Some(t) = target(state) else {
            set_queue(None);
            set_status(state, Status::Idle);
            return;
        };
        // The view has changed: drop the tiles waiting for the old view. The
        // tile being computed is finished and kept.
        GENERATION.with(|g| g.set(g.get().wrapping_add(1)));
        set_queue(None);
        // Wait for playback to stop: the view moves every frame while it
        // follows the playhead.
        if state.playback.is_playing().get() {
            return;
        }
        state.view.scroll_offset().track();
        state.view.zoom_level().track();
        state.viewmode.spectrogram_canvas_width().track();
        let rate = f64::from(t.rate);
        let mut tiles = view_tiles(state, &t);
        // A view of more than the limit gets the tiles round its middle
        // (`view_tiles` lists them from the middle outwards); the note drawn
        // over the picture says how far to zoom in for all of it.
        let partial = tiles.len() > VIEW_TILE_LIMIT;
        tiles.truncate(VIEW_TILE_LIMIT);
        let missing: VecDeque<u64> = tiles
            .into_iter()
            .filter(|&k| !cache::contains(&cache::key(&t, k)))
            .collect();
        if missing.is_empty() {
            if RUNNERS.with(|r| r.get()) == 0 {
                set_status(
                    state,
                    if partial {
                        Status::ZoomedOut(longest_full_view(rate))
                    } else {
                        Status::Idle
                    },
                );
            }
            return;
        }
        let generation = GENERATION.with(|g| g.get());
        spawn_local(async move {
            crate::web_util::sleep_ms(STILL_MS).await;
            if GENERATION.with(|g| g.get()) != generation {
                return;
            }
            let total = missing.len() as u32;
            set_queue(Some(Queue {
                target: t,
                tiles: missing,
                total,
                done: 0,
            }));
            start_runners(state);
        });
    });
}

fn set_queue(queue: Option<Queue>) {
    QUEUE.with(|q| *q.borrow_mut() = queue);
}

fn set_status(state: AppState, status: Status) {
    if state.source_layers.status().try_get_untracked() != Some(status) {
        let _ = state.source_layers.status().try_set(status);
    }
}

/// Drops the view's waiting tiles and stops the workers, which gives their
/// memory back. While an export computes tiles the workers are left running,
/// and [`end_export_job`] stops them.
fn stop() {
    GENERATION.with(|g| g.set(g.get().wrapping_add(1)));
    set_queue(None);
    if EXPORT_JOB.with(|j| j.borrow().is_none()) {
        worker::stop();
    }
}

/// Queues an export's tiles ahead of the view's and starts runners for
/// them. Gives the job's id for [`take_export_results`].
pub(crate) fn begin_export_job(state: AppState, target: Target, tiles: Vec<u64>) -> u32 {
    let id = NEXT_EXPORT_ID.with(|n| {
        let id = n.get();
        n.set(id.wrapping_add(1));
        id
    });
    EXPORT_JOB.with(|j| {
        *j.borrow_mut() = Some(ExportJob {
            id,
            target,
            tiles: tiles.into(),
            results: Vec::new(),
            failure: None,
        })
    });
    start_runners(state);
    id
}

/// The export job's computed tiles since the last call, and its failure.
/// Also starts runners again if fewer than the pool's size are left with
/// tiles waiting, so the export never waits on a queue nobody works through.
pub(crate) fn take_export_results(
    state: AppState,
    id: u32,
) -> (Vec<(u64, Option<Vec<u8>>)>, Option<ExportFailure>) {
    let taken = EXPORT_JOB.with(|j| {
        let mut j = j.borrow_mut();
        match j.as_mut() {
            Some(job) if job.id == id => (std::mem::take(&mut job.results), job.failure),
            _ => (Vec::new(), Some(ExportFailure::Run)),
        }
    });
    start_runners(state);
    taken
}

/// Forgets the export's job; tiles still in a worker are thrown away when
/// they finish. Stops the workers when the overlay is off.
pub(crate) fn end_export_job(state: AppState) {
    EXPORT_JOB.with(|j| *j.borrow_mut() = None);
    if state.source_layers.enabled().try_get_untracked() != Some(true) {
        worker::stop();
    }
}

/// Records a computed tile for export job `id`, if it is still running.
fn export_result(id: u32, tile: u64, layers: Option<Vec<u8>>) {
    EXPORT_JOB.with(|j| {
        if let Some(job) = j.borrow_mut().as_mut().filter(|job| job.id == id) {
            job.results.push((tile, layers));
        }
    });
}

/// Marks export job `id` as failed and drops its waiting tiles.
fn fail_export(id: u32, failure: ExportFailure) {
    EXPORT_JOB.with(|j| {
        if let Some(job) = j.borrow_mut().as_mut().filter(|job| job.id == id) {
            job.tiles.clear();
            job.failure.get_or_insert(failure);
        }
    });
}

/// The next tile to compute: the export's first, then the view's.
fn next_work() -> Option<Work> {
    let export = EXPORT_JOB.with(|j| {
        let mut j = j.borrow_mut();
        let job = j.as_mut()?;
        let tile = job.tiles.pop_front()?;
        Some(Work {
            target: job.target.clone(),
            tile,
            export: Some(job.id),
        })
    });
    export.or_else(|| {
        QUEUE.with(|q| {
            let mut q = q.borrow_mut();
            let q = q.as_mut()?;
            let tile = q.tiles.pop_front()?;
            Some(Work {
                target: q.target.clone(),
                tile,
                export: None,
            })
        })
    })
}

/// Starts runners, one for each waiting tile and at most one for each
/// worker the pool may have ([`worker::pool_size`]). Runners already going
/// count towards that, and keep going on the new queue.
fn start_runners(state: AppState) {
    let waiting = QUEUE.with(|q| q.borrow().as_ref().map_or(0, |q| q.tiles.len()))
        + EXPORT_JOB.with(|j| j.borrow().as_ref().map_or(0, |j| j.tiles.len()));
    let running = RUNNERS.with(|r| r.get());
    let new = worker::pool_size().saturating_sub(running).min(waiting);
    for _ in 0..new {
        if RUNNERS.with(|r| r.get()) == 0 {
            BATCH.with(|b| b.set((js_sys::Date::now(), 0)));
        }
        RUNNERS.with(|r| r.set(r.get() + 1));
        spawn_local(async move {
            runner(state).await;
            let left = RUNNERS.with(|r| {
                r.set(r.get() - 1);
                r.get()
            });
            if left == 0 {
                finish_batch(state);
            }
        });
    }
}

/// Called when the last runner stops: logs how long the tiles took
/// together, and clears the status line unless it says to zoom in.
fn finish_batch(state: AppState) {
    let (started, tiles) = BATCH.with(|b| b.get());
    if tiles > 0 {
        let ms = js_sys::Date::now() - started;
        // A batch smaller than the pool leaves workers idle, so its time per
        // tile is longer than a long export would see.
        if tiles as usize >= worker::pool_size() {
            let _ = state
                .source_layers
                .ms_per_tile()
                .try_set(Some(ms / f64::from(tiles)));
        }
        web_sys::console::log_1(
            &format!(
                "source layers: {tiles} tiles in {ms:.0} ms, {:.0} ms per tile ({} workers at most)",
                ms / f64::from(tiles),
                worker::pool_size()
            )
            .into(),
        );
        let (kept, packed, canvases) = cache::sizes();
        web_sys::console::log_1(
            &format!(
                "source layers: {kept} tiles kept, {:.1} MB packed, {:.1} MB of canvases",
                packed as f64 / 1e6,
                canvases as f64 / 1e6
            )
            .into(),
        );
    }
    if matches!(
        state.source_layers.status().try_get_untracked(),
        Some(Status::Computing { .. } | Status::LoadingModel)
    ) {
        set_status(state, Status::Idle);
    }
}

/// The status line while tiles are computed: loading until a worker has the
/// model, then how many tiles are done. Left alone when the queue was
/// dropped (the view changed, or it says to zoom in).
fn show_progress(state: AppState) {
    let Some((done, total)) = QUEUE.with(|q| q.borrow().as_ref().map(|q| (q.done, q.total))) else {
        return;
    };
    if worker::any_ready() {
        set_status(state, Status::Computing { done, total });
    } else {
        set_status(state, Status::LoadingModel);
    }
}

/// Takes tiles from the queue one at a time and computes each in a worker
/// of its own, until the queue is empty. The queue can be replaced while a
/// tile is computed; the tile in progress is still finished and kept.
async fn runner(state: AppState) {
    let sl = state.source_layers;
    loop {
        let Some(Work {
            target: t,
            tile,
            export,
        }) = next_work()
        else {
            return;
        };
        let key = cache::key(&t, tile);
        if export.is_none() && cache::contains(&key) {
            bump_done();
            continue;
        }
        let Some(samples) = chunk(&t, tile).await else {
            match export {
                Some(id) => export_result(id, tile, None),
                None => bump_done(),
            }
            continue;
        };
        // Turned off while the samples were read: start no worker for the
        // view, since nothing would stop it.
        if export.is_none() && sl.enabled().try_get_untracked() != Some(true) {
            continue;
        }
        if export.is_none() {
            show_progress(state);
        }
        let result = match worker::take(model_source(state)).await {
            Ok(id) => {
                if export.is_none() {
                    show_progress(state);
                }
                worker::run(id, samples).await
            }
            Err(e) => Err(e),
        };
        match result {
            Ok((layers, ms)) => {
                web_sys::console::log_1(
                    &format!("source layers: tile {tile} took {ms:.0} ms").into(),
                );
                BATCH.with(|b| {
                    let (started, n) = b.get();
                    b.set((started, n + 1));
                });
                match export {
                    Some(id) => export_result(id, tile, Some(cache::middle_columns(&layers))),
                    None => {
                        cache::insert(key, layers);
                        bump_done();
                        let _ = sl.tiles_ready().try_update(|n| *n = n.wrapping_add(1));
                        show_progress(state);
                    }
                }
            }
            Err(worker::Failure::Load(e)) => {
                // The switch turns itself off and the menu shows the reason
                // under it. An export goes on without the layers.
                web_sys::console::warn_1(&format!("source layers: {e}").into());
                if let Some(id) = export {
                    fail_export(id, ExportFailure::Load);
                }
                stop();
                let _ = sl.enabled().try_set(false);
                let _ = sl.load_error().try_set(Some(e));
                return;
            }
            // The workers were stopped: the overlay was turned off, or an
            // export that was using them ended.
            Err(worker::Failure::Stopped) => {
                if let Some(id) = export {
                    fail_export(id, ExportFailure::Run);
                }
                return;
            }
            Err(worker::Failure::Run(e)) => {
                web_sys::console::warn_1(&format!("source layers: {e}").into());
                match export {
                    // The other runners finish their tiles; the export stops
                    // waiting for the rest.
                    Some(id) => fail_export(id, ExportFailure::Run),
                    None => {
                        stop();
                        set_status(state, Status::Idle);
                    }
                }
                return;
            }
        }
    }
}

fn bump_done() {
    QUEUE.with(|q| {
        if let Some(q) = q.borrow_mut().as_mut() {
            q.done += 1;
        }
    });
}

/// The network's input for `tile`: 384 columns starting 64 columns before
/// the tile, zeros outside the file, scaled by the file's gain.
async fn chunk(t: &Target, tile: u64) -> Option<Vec<f32>> {
    use crate::audio::streaming_source::read_region_ready;
    let from = tile as i64 * TILE_SAMPLES as i64 - (CONTEXT_COLUMNS as i64 * HOP as i64);
    let to = from + SOURCE_LAYERS_INPUT as i64;
    let read_from = from.max(0) as u64;
    let read_to = (to.max(0) as u64).min(t.total);
    let mut samples = vec![0.0f32; SOURCE_LAYERS_INPUT];
    // The RMS of the samples read. It sets the gain only for a tile louder
    // than every block [`loudest_rms`] looked at in a long file.
    let mut chunk_rms = 0.0;
    if read_to > read_from {
        let got = read_region_ready(
            &*t.source,
            t.view,
            read_from,
            (read_to - read_from) as usize,
        )
        .await?;
        let at = (read_from as i64 - from) as usize;
        let n = got.len().min(SOURCE_LAYERS_INPUT - at);
        samples[at..at + n].copy_from_slice(&got[..n]);
        chunk_rms = rms(&samples[at..at + n]);
    }
    let level = chunk_rms.max(loudest_rms(t).await);
    if level > 1e-9 {
        let gain = 1.0 / level;
        samples.iter_mut().for_each(|s| *s *= gain);
    }
    Some(samples)
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

/// Blocks of a long file that [`loudest_rms`] reads.
const RMS_BLOCKS: u64 = 64;
const RMS_BLOCK_SAMPLES: u64 = 32_768;

/// The RMS of the file's loudest block of [`RMS_BLOCK_SAMPLES`] samples:
/// of all its blocks for a short file, of [`RMS_BLOCKS`] blocks spread
/// through it for a long one.
async fn loudest_rms(t: &Target) -> f32 {
    use crate::audio::streaming_source::read_region_ready;
    let key = (t.file_id, t.view);
    if let Some(v) = FILE_RMS.with(|m| m.borrow().iter().find(|(k, _)| *k == key).map(|e| e.1)) {
        return v;
    }
    let mut loudest = 0.0f32;
    if t.total <= RMS_BLOCKS * RMS_BLOCK_SAMPLES {
        if let Some(s) = read_region_ready(&*t.source, t.view, 0, t.total as usize).await {
            for block in s.chunks(RMS_BLOCK_SAMPLES as usize) {
                // A short last block would count a single click as loud.
                if block.len() * 2 >= RMS_BLOCK_SAMPLES as usize
                    || s.len() < RMS_BLOCK_SAMPLES as usize
                {
                    loudest = loudest.max(rms(block));
                }
            }
        }
    } else {
        let step = (t.total - RMS_BLOCK_SAMPLES) / (RMS_BLOCKS - 1);
        for b in 0..RMS_BLOCKS {
            if let Some(s) =
                read_region_ready(&*t.source, t.view, b * step, RMS_BLOCK_SAMPLES as usize).await
            {
                loudest = loudest.max(rms(&s));
            }
        }
    }
    FILE_RMS.with(|m| m.borrow_mut().push((key, loudest)));
    loudest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_cover_the_view_from_the_middle_out() {
        // Samples 40,000 to 140,000 touch tiles 1 to 4.
        assert_eq!(tiles_for(40_000.0, 140_000.0, 1_000_000), vec![2, 3, 1, 4]);
        // Past the end of the file: only the last tile.
        assert_eq!(tiles_for(90_000.0, 500_000.0, 100_000), vec![2, 3]);
        assert!(tiles_for(0.0, 100.0, 0).is_empty());
    }
}
