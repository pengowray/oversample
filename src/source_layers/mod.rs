//! Source layers, "Echo separation" in the app: a neural network's pictures of the sound
//! in view, drawn over the spectrogram in three colours: the lines of tonal sources (direct
//! sound; "Tones" in the app), transients (clicks and strikes; "Clicks"), and the level of
//! echoes ("Echo").
//!
//! Two networks can draw them ("Quality" in the View menu, [`Quality`]). Both are made in
//! `batchi-extras/synth-scenes`.
//!
//! Fast: a network of about 1 MB that is part of the app and runs everywhere, in BirdNET
//! workers (`birdnet-worker/src/source_layers.rs`). It draws while the recording plays,
//! ahead of the play position ([`fast`]), and live sound while it comes in ([`live`]).
//!
//! Best: the network it was trained from, about 40 times slower, in desktop web browsers only.
//! What follows is about this one.
//!
//! The model file (55 MB) is not part of the repository or of any build. It
//! is a catalog file ([`MODEL_FILE`], `catalog::SOURCE_LAYERS`): when the user
//! chooses "Best", the app downloads it with the classifier's store
//! (`crate::classifier::store`, kept in OPFS), with the progress under the
//! choice, and then uses the stored copy. Without a stored model the app
//! starts with "Fast", so a download always starts from a click.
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
//! their detail from the spectrogram's own tiles ([`detail`]), unless "Sharpen
//! when zoomed in" in the View menu is off ([`DetailFrom`]).
//!
//! An MP4 export can draw the layers too ([`export`]): it computes every
//! tile its frames need, with no limit, through the same workers and ahead of
//! the view's tiles, and keeps them in a store of its own.

pub mod cache;
pub mod detail;
pub mod export;
pub mod fast;
pub mod inset;
mod level;
pub mod live;
pub mod menu;
mod moving;
pub mod overlay;
mod worker;

use crate::audio::source::ChannelView;
use crate::canvas::xform_picture::PictureXform;
use crate::classifier::DownloadStatus;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use reactive_stores::Store;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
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
/// "Quality" in the View menu: which network makes the pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Quality {
    /// The small one, which is part of the app and quick enough to run while the recording
    /// plays ([`fast`]).
    #[default]
    Fast,
    /// The large one, a download, about 40 times slower. It runs only while the view stands
    /// still, and until it has made a tile the fast one's is shown.
    Best,
}

impl Quality {
    pub const ALL: [Quality; 2] = [Self::Fast, Self::Best];

    pub fn label(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::Best => "Best",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Best => "best",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s {
            "best" => Self::Best,
            _ => Self::Fast,
        }
    }
}

/// The large network can be chosen here: desktop web browsers only. It needs about 1.3 GB of
/// memory and a runtime from another website.
pub fn best_offered(state: AppState) -> bool {
    !state.is_tauri && !state.is_mobile_platform
}

/// The quality in use. Tracks the signal it reads.
pub fn quality(state: AppState) -> Quality {
    if best_offered(state) {
        state.source_layers.quality().get()
    } else {
        Quality::Fast
    }
}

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
            Layer::Lines => "Tones",
            Layer::Transients => "Clicks",
            Layer::Echo => "Echo",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// How strongly each of [`Layer::ALL`] is drawn, in percent of its usual opacity
/// ([`overlay::STYLE`]). 0: it is not drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strengths([u8; SOURCE_LAYERS_COUNT]);

impl Strengths {
    /// The usual strength of each layer that is `shown`.
    #[cfg(test)]
    pub fn usual(shown: [bool; SOURCE_LAYERS_COUNT]) -> Self {
        Self(shown.map(|on| if on { STRENGTH_USUAL } else { 0 }))
    }

    /// Those of the Spec menu. Tracks.
    pub fn now(state: AppState) -> Self {
        let sl = state.source_layers;
        let (shown, strength) = (sl.shown().get(), sl.strength().get());
        Self(std::array::from_fn(
            |i| if shown[i] { strength[i] } else { 0 },
        ))
    }

    pub fn shown(self) -> [bool; SOURCE_LAYERS_COUNT] {
        self.0.map(|s| s > 0)
    }

    pub fn any(self) -> bool {
        self.0.iter().any(|&s| s > 0)
    }

    /// Layer `i`'s strength as a factor: 1 is the usual one.
    pub fn factor(self, i: usize) -> f32 {
        f32::from(self.0[i]) / f32::from(STRENGTH_USUAL)
    }
}

/// The sliders beside the layers' checkboxes, in percent. At 200, a part that is half
/// transparent at the usual strength is opaque.
pub const STRENGTH_USUAL: u8 = 100;
pub const STRENGTH_MIN: u8 = 10;
pub const STRENGTH_MAX: u8 = 200;
/// "Background", in percent: the brightness of the grey spectrogram under the layers. At 0,
/// only the layers are seen.
pub const BACKGROUND_USUAL: u8 = 55;

fn stored_strengths() -> [u8; SOURCE_LAYERS_COUNT] {
    let stored = crate::settings::get_raw(crate::settings::keys::SOURCE_LAYERS_STRENGTH);
    let stored = stored.as_deref().unwrap_or_default();
    let mut each = stored.split(',').map(|v| v.parse::<u8>().ok());
    std::array::from_fn(|_| {
        each.next()
            .flatten()
            .map_or(STRENGTH_USUAL, |v| v.clamp(STRENGTH_MIN, STRENGTH_MAX))
    })
}

pub fn set_strength(state: AppState, layer: Layer, percent: u8) {
    let strength = state.source_layers.strength();
    strength.update(|s| s[layer.index()] = percent.clamp(STRENGTH_MIN, STRENGTH_MAX));
    let text = strength.get_untracked().map(|s| s.to_string()).join(",");
    crate::settings::set_raw(crate::settings::keys::SOURCE_LAYERS_STRENGTH, &text);
}

pub fn set_background(state: AppState, percent: u8) {
    let percent = percent.min(100);
    state.source_layers.background().set(percent);
    crate::settings::set_raw(
        crate::settings::keys::SOURCE_LAYERS_BACKGROUND,
        &percent.to_string(),
    );
}

/// The brightness of the grey spectrogram under the layers, 0 to 1. Tracks.
pub fn background(state: AppState) -> f64 {
    f64::from(state.source_layers.background().get()) / 100.0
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

/// "Sharpen when zoomed in" under the layers' checkboxes (on: `Spectrogram`,
/// off: `Model`): what the layers are drawn from when they are zoomed in so far that the spectrogram's columns are finer than the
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
    /// "Quality": kept from one visit to the next. Read it with [`quality`].
    pub quality: Quality,
    /// The workers use the localhost file ([`ModelSource::DevFile`]) rather
    /// than the stored model.
    pub dev_file: bool,
    /// The stored model is on this device: a copy of the classifier's
    /// download status for [`MODEL_FILE`], which changes with every progress
    /// update of any model download, so that only a change of this flag
    /// reruns the tile Effect.
    pub model_stored: bool,
    /// "Echo separation": kept from one visit to the next.
    pub enabled: bool,
    /// Which of [`Layer::ALL`] are drawn.
    pub shown: [bool; SOURCE_LAYERS_COUNT],
    /// The slider beside each of them, in percent. Read both with [`Strengths::now`].
    pub strength: [u8; SOURCE_LAYERS_COUNT],
    /// "Background", in percent ([`background`]).
    pub background: u8,
    /// "Sharpen when zoomed in": kept from one visit to the next.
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
            quality: crate::settings::get_raw(crate::settings::keys::SOURCE_LAYERS_QUALITY)
                .map(|v| Quality::from_key(&v))
                .unwrap_or_default(),
            dev_file: false,
            model_stored: false,
            enabled: crate::settings::get_bool(crate::settings::keys::SOURCE_LAYERS_ON, false),
            shown: [true; SOURCE_LAYERS_COUNT],
            strength: stored_strengths(),
            background: crate::settings::get_raw(crate::settings::keys::SOURCE_LAYERS_BACKGROUND)
                .and_then(|v| v.parse::<u8>().ok())
                .map_or(BACKGROUND_USUAL, |v| v.min(100)),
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

/// The sound the overlay is drawn on, when it can be: a single file (no timeline), or live
/// sound ([`live`]), in a view that [`has_layers`].
#[derive(Clone)]
pub struct Target {
    /// Live sound has an id of its own ([`live`]).
    pub file_id: u64,
    /// The chosen network's.
    pub quality: Quality,
    pub view: ChannelView,
    pub rate: u32,
    pub total: u64,
    /// `None`: live sound, which is in the mic's buffer.
    pub source: Option<Arc<dyn crate::audio::source::AudioSource>>,
}

/// The main views that the layers are drawn over: the spectrogram, and the
/// resonators, which have the same axes.
pub fn has_layers(view: crate::state::MainView) -> bool {
    use crate::state::MainView;
    matches!(view, MainView::Spectrogram | MainView::Resonators)
}

/// The live sound or the current file, when the overlay can be drawn on it. Tracks the
/// signals it reads.
pub fn target(state: AppState) -> Option<Target> {
    if !has_layers(state.viewmode.main_view().get()) {
        return None;
    }
    live::target(state).or_else(|| file_target(state))
}

/// [`target`] for an MP4 export, which has the spectrogram in every view but
/// Abstract. Tracks the signals it reads.
pub fn file_target(state: AppState) -> Option<Target> {
    if crate::audio::video_export::is_abstract(state)
        || state.timeline.active().with(|t| t.is_some())
        || PictureXform::of_tiles(state).on
        || crate::off::sound_is_partial(state)
    {
        return None;
    }
    let index = state.library.current_index().get()?;
    let view = state.viewmode.channel_view().get();
    let quality = quality(state);
    state.library.files().with(|files| {
        let f = files.get(index)?;
        Some(Target {
            file_id: f.id,
            quality,
            view: f.audio.source.shown_view(view),
            rate: f.audio.sample_rate,
            total: f.audio.source.total_samples(),
            source: Some(f.audio.source.clone()),
        })
    })
}

/// How many tiles the view on screen has, and how many of them have pictures of either network.
/// For the test hook: reads without tracking.
pub fn tiles_in_view(state: AppState) -> (u32, u32) {
    let Some(t) = untrack(|| target(state)) else {
        return (0, 0);
    };
    let tiles = view_tiles(state, &t);
    let drawn = tiles.iter().filter(|&&k| cache::drawn_key(&t, k).is_some());
    (tiles.len() as u32, drawn.count() as u32)
}

/// The longest view, in seconds, whose tiles are all computed: a view of
/// `VIEW_TILE_LIMIT - 1` tiles' length touches at most `VIEW_TILE_LIMIT`
/// tiles, wherever it starts.
pub fn longest_full_view(rate: f64) -> f64 {
    (VIEW_TILE_LIMIT as u64 - 1) as f64 * TILE_SAMPLES as f64 / rate
}

/// `Some(longest)` when the view on screen holds more than
/// [`VIEW_TILE_LIMIT`] tiles, so only its middle gets layers, with
/// [`longest_full_view`]. Live sound has them everywhere. Reads without tracking.
pub fn partial_view(state: AppState, t: &Target) -> Option<f64> {
    (t.source.is_some() && tiles_over(state, t, 0.0).len() > VIEW_TILE_LIMIT)
        .then(|| longest_full_view(f64::from(t.rate)))
}

/// Seconds in one column of the spectrogram on screen. Reads without tracking.
fn column_secs(state: AppState) -> f64 {
    if state.live_view_shown() {
        return crate::canvas::live_waterfall::time_resolution();
    }
    let index = state.library.current_index().get_untracked();
    state.library.files().with_untracked(|files| {
        index
            .and_then(|i| files.get(i))
            .map_or(1.0, |f| f.spectrogram.time_resolution)
    })
}

/// The tiles of the picture on screen, from the middle outwards. In 3D it goes on past
/// both sides of the view. Reads without tracking.
fn view_tiles(state: AppState, t: &Target) -> Vec<u64> {
    let width = state.viewmode.spectrogram_canvas_width().get_untracked();
    tiles_over(state, t, untrack(|| crate::view_3d::side(state, width)))
}

/// The tiles of the view on screen and of `side` px more at each side of it.
fn tiles_over(state: AppState, t: &Target, side: f64) -> Vec<u64> {
    let scroll = state.view.scroll_offset().get_untracked();
    let width = state.viewmode.spectrogram_canvas_width().get_untracked();
    let zoom = state.view.zoom_level().get_untracked();
    let secs = |px: f64| crate::viewport::visible_time(px, zoom, column_secs(state));
    let rate = f64::from(t.rate);
    let (from, to) = (scroll - secs(side), scroll + secs(width + side));
    tiles_for(from * rate, to * rate, t.total)
}

/// Why nothing is drawn on a view that [`has_layers`] although the switch is on, as a
/// note for the user.
/// `None` when the layers can be drawn. Reads without tracking.
pub fn blocked_note(state: AppState) -> Option<&'static str> {
    if state.timeline.active().with_untracked(|t| t.is_some()) {
        Some("Echo separation is off in a timeline")
    } else if PictureXform::of_tiles_now(state).on {
        Some("Echo separation is off while XForm is on")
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
    /// Tiles computed and not yet collected by the export, packed
    /// ([`cache::pack_zeros`]), or `None` when the audio could not be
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
    /// [`find_model`] has looked for the stored model.
    static LOOKED_UP: Cell<bool> = const { Cell::new(false) };
    /// "Best" was wanted before that ([`get_best`]).
    static PRESSED: Cell<bool> = const { Cell::new(false) };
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
    /// Those of the blocks read so far, by their number.
    static BLOCK_LEVELS: RefCell<HashMap<(u64, ChannelView, i64), level::Level>> =
        RefCell::default();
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

/// True when the chosen network is on this device: the fast one always is, and the large one
/// when the localhost file is used or the model is stored. Tracks the signals it reads.
pub fn model_ready(state: AppState) -> bool {
    quality(state) == Quality::Fast || best_ready(state)
}

/// [`model_ready`] for the large network.
fn best_ready(state: AppState) -> bool {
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

/// Uses the localhost model file from now on. Workers that loaded the stored
/// model, and their tiles, are dropped; the tile Effect starts new ones.
fn use_dev_file(state: AppState) {
    let sl = state.source_layers;
    if sl.enabled().try_get_untracked() == Some(true) {
        stop();
        cache::clear();
    }
    let _ = sl.dev_file().try_set(true);
}

/// Finds the large network's model: the localhost file when there is one, else the stored
/// model, which is downloaded when "Best" is chosen.
async fn find_model(state: AppState) {
    let local = crate::web_util::is_local_dev();
    if local && dev_model_present(true).await {
        use_dev_file(state);
        return;
    }
    let stored = crate::classifier::store::is_downloaded(&MODEL_FILE).await;
    LOOKED_UP.with(|l| l.set(true));
    // A status set meanwhile (the classifier panel's check) is left alone.
    if untrack(|| download_status(state)).is_none() {
        let status = if stored {
            DownloadStatus::Downloaded
        } else {
            DownloadStatus::NotDownloaded
        };
        crate::classifier::set_download(state, &MODEL_FILE, status);
    }
    if PRESSED.with(|p| p.get()) {
        get_best(state);
    } else if !stored {
        without_best(state);
    }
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
pub(crate) fn download_error_detail(e: &crate::classifier::ClassifierError) -> String {
    match e {
        crate::classifier::ClassifierError::Download { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// Downloads the large network's model after "Best" was chosen, with the progress under the
/// choice. When the download fails the choice goes back to "Fast" and the reason is shown.
/// Choosing "Fast" stops the download ([`crate::classifier::cancel_download`]), with no error
/// shown.
async fn download_model(state: AppState) {
    if let Err(e) = crate::classifier::download_file(state, &MODEL_FILE).await {
        let had_best = without_best(state);
        if crate::classifier::store::is_cancelled(&e) {
            web_sys::console::log_1(&"source layers: model download cancelled".into());
            return;
        }
        web_sys::console::warn_1(&format!("source layers: {e}").into());
        if had_best {
            let _ = state.source_layers.load_error().try_set(Some(format!(
                "the model could not be downloaded: {}",
                download_error_detail(&e)
            )));
        }
    }
}

/// After a press on "Best" or on the switch: downloads the large network's model if "Best" is
/// in use and the model is not on this device.
fn get_best(state: AppState) {
    let wanted = untrack(|| state.source_layers.enabled().get() && quality(state) == Quality::Best);
    if !wanted || untrack(|| best_ready(state) || download_fraction(state).is_some()) {
        return;
    }
    if LOOKED_UP.with(|l| l.get()) {
        spawn_local(download_model(state));
    } else {
        // [`find_model`] goes on from here.
        PRESSED.with(|p| p.set(true));
    }
}

/// Goes back to "Fast" when "Best" is chosen and its model is not on this device. True when it
/// was. The choice kept for the next visit stays.
fn without_best(state: AppState) -> bool {
    let quality = state.source_layers.quality();
    let missing =
        quality.try_get_untracked() == Some(Quality::Best) && !untrack(|| best_ready(state));
    if missing {
        let _ = quality.try_set(Quality::Fast);
    }
    missing
}

/// Sets "Quality" and keeps it for the next visit.
pub fn choose_quality(state: AppState, quality: Quality) {
    crate::settings::set_raw(crate::settings::keys::SOURCE_LAYERS_QUALITY, quality.key());
    let _ = state.source_layers.load_error().try_set(None);
    let _ = state.source_layers.quality().try_set(quality);
}

/// Stops the fast network's workers, unless an export needs them: [`end_export_job`] stops them
/// then.
fn stop_fast() {
    let exporting = EXPORT_JOB.with(|j| {
        let j = j.borrow();
        j.as_ref()
            .is_some_and(|job| job.target.quality == Quality::Fast)
    });
    if !exporting {
        worker::stop(Quality::Fast);
    }
}

/// A network can't be used. The large one gives way to the fast one. Without the fast one the
/// switch turns itself off. The menu shows the reason.
fn give_up(state: AppState, failed: Quality, why: String) {
    web_sys::console::warn_1(&format!("source layers: {why}").into());
    let sl = state.source_layers;
    if failed == Quality::Best {
        stop();
        choose_quality(state, Quality::Fast);
    } else {
        stop();
        stop_fast();
        let _ = sl.enabled().try_set(false);
    }
    let _ = sl.load_error().try_set(Some(why));
}

/// Deletes the stored model from this device. Goes back to "Fast" first, which stops the
/// workers and frees their copies of the model.
pub fn delete_model(state: AppState) {
    choose_quality(state, Quality::Fast);
    crate::classifier::delete_files(state, vec![&MODEL_FILE]);
}

/// Starts the overlay's Effects. Call once at startup.
pub fn install(state: AppState) {
    let sl = state.source_layers;
    if best_offered(state) {
        spawn_local(find_model(state));
    }

    // Copies the classifier's download status into `model_stored`.
    Effect::new(move || {
        let stored = download_status(state) == Some(DownloadStatus::Downloaded);
        if sl.model_stored().get_untracked() != stored {
            sl.model_stored().set(stored);
        }
    });

    // Off: stop the workers, which gives their memory back. The computed tiles are kept, so
    // switching back on draws them at once. The cache drops the least recently used ones when
    // it is full, and all of them when the model changes.
    Effect::new(move |was_on: Option<bool>| {
        let on = sl.enabled().get();
        if was_on.is_some() && was_on != Some(on) {
            crate::settings::set_bool(crate::settings::keys::SOURCE_LAYERS_ON, on);
        }
        if on && was_on == Some(false) {
            sl.load_error().set(None);
        }
        if was_on == Some(true) && !on {
            stop();
            stop_fast();
            sl.status().set(Status::Idle);
        }
        on
    });

    // "Best" with the switch on: download the model if it is not on this device. A download
    // starts from a press on the choice or the switch only, so not at the start of the app.
    Effect::new(move |was: Option<(bool, Quality)>| {
        let now = (sl.enabled().get(), quality(state));
        if was.is_none_or(|was| was == now) {
            return now;
        }
        // The pictures at high zoom are made from the tiles of the network in use.
        detail::clear();
        if now == (true, Quality::Best) {
            get_best(state);
        } else {
            crate::classifier::cancel_download(state, &MODEL_FILE);
            stop();
            set_status(state, Status::Idle);
        }
        now
    });

    // The fast network's tiles: at once, and while the recording plays.
    Effect::new(move || {
        if !sl.enabled().get() || target(state).is_none() {
            return;
        }
        state.playback.is_playing().track();
        state.view.scroll_offset().track();
        state.view.zoom_level().track();
        state.viewmode.spectrogram_canvas_width().track();
        if state.sound_in() {
            // Goes up as sound comes in.
            state.mic.live_data_cols().track();
        }
        fast::start(state);
    });

    Effect::new(move || {
        if !sl.enabled().get() || quality(state) != Quality::Best || !best_ready(state) {
            return;
        }
        // Live sound has the fast network only.
        let Some(t) = target(state).filter(|t| t.source.is_some()) else {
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
        let width = state.viewmode.spectrogram_canvas_width().get();
        let _ = crate::view_3d::side(state, width);
        let rate = f64::from(t.rate);
        let mut tiles = view_tiles(state, &t);
        // A view of more than the limit gets the tiles round its middle
        // (`view_tiles` lists them from the middle outwards); the note drawn
        // over the picture says how far to zoom in for all of it.
        let partial = partial_view(state, &t).is_some();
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
        worker::stop(Quality::Best);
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
    let on = state.source_layers.enabled().try_get_untracked() == Some(true);
    if on {
        fast::stop_when_idle();
    } else {
        worker::stop(Quality::Fast);
    }
    if !on || untrack(|| quality(state)) != Quality::Best {
        worker::stop(Quality::Best);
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
    // The view's queue is only for the large network; an export has the one it was asked for.
    let quality = EXPORT_JOB.with(|j| j.borrow().as_ref().map(|j| j.target.quality));
    let most = worker::pool_size(quality.unwrap_or(Quality::Best));
    let new = most.saturating_sub(running).min(waiting);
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
        if tiles as usize >= worker::pool_size(Quality::Best) {
            let _ = state
                .source_layers
                .ms_per_tile()
                .try_set(Some(ms / f64::from(tiles)));
        }
        web_sys::console::log_1(
            &format!(
                "source layers: {tiles} tiles in {ms:.0} ms, {:.0} ms per tile ({} workers at most)",
                ms / f64::from(tiles),
                worker::pool_size(Quality::Best)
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
    if worker::any_ready(Quality::Best) {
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
        if let (Quality::Fast, Some(id)) = (t.quality, export) {
            if export_fast(id, &t, tile).await.is_err() {
                return;
            }
            continue;
        }
        let from = tile as i64 * TILE_SAMPLES as i64 - (CONTEXT_COLUMNS as i64 * HOP as i64);
        let Some(samples) = chunk(&t, from, SOURCE_LAYERS_INPUT, level::BEST_HISS).await else {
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
        let result = match worker::take(Quality::Best, model_source(state)).await {
            Ok(id) => {
                if export.is_none() {
                    show_progress(state);
                }
                worker::run(id, samples).await
            }
            Err(e) => Err(e),
        };
        match result {
            Ok((tiles, ms)) => {
                let packed = tiles.into_iter().next().unwrap_or_default();
                web_sys::console::log_1(
                    &format!("source layers: tile {tile} took {ms:.0} ms").into(),
                );
                BATCH.with(|b| {
                    let (started, n) = b.get();
                    b.set((started, n + 1));
                });
                match export {
                    Some(id) => export_result(id, tile, Some(packed)),
                    None => {
                        cache::insert(key, packed);
                        bump_done();
                        let _ = sl.tiles_ready().try_update(|n| *n = n.wrapping_add(1));
                        show_progress(state);
                    }
                }
            }
            Err(worker::Failure::Load(e)) => {
                // The menu shows the reason. An export goes on without the layers.
                if let Some(id) = export {
                    fail_export(id, ExportFailure::Load);
                }
                give_up(state, Quality::Best, e);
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

/// Computes the fast network's run that has `tile`, for export job `id`, and takes the run's
/// other tiles from the job's list.
async fn export_fast(id: u32, t: &Target, tile: u64) -> Result<(), ()> {
    let first = tile / worker::FAST_TILES as u64 * worker::FAST_TILES as u64;
    let others: Vec<u64> = EXPORT_JOB.with(|j| {
        let mut j = j.borrow_mut();
        let Some(job) = j.as_mut().filter(|job| job.id == id) else {
            return Vec::new();
        };
        let run = first..first + worker::FAST_TILES as u64;
        let (same, rest): (Vec<u64>, Vec<u64>) = job.tiles.drain(..).partition(|k| run.contains(k));
        job.tiles = rest.into();
        same
    });
    let running = || EXPORT_JOB.with(|j| j.borrow().as_ref().is_some_and(|job| job.id == id));
    match fast::compute(t, first, running).await {
        Ok(tiles) => {
            // The sound of these tiles can't be read: the video has no layers there.
            let mut tiles = tiles.map(Vec::into_iter);
            for k in first..first + worker::FAST_TILES as u64 {
                let packed = tiles.as_mut().and_then(Iterator::next);
                if k == tile || others.contains(&k) {
                    export_result(id, k, packed);
                }
            }
            Ok(())
        }
        Err(e) => {
            fail_export(
                id,
                match e {
                    worker::Failure::Load(_) => ExportFailure::Load,
                    _ => ExportFailure::Run,
                },
            );
            Err(())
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

/// A network's input: `len` samples from sample `from` on, at the level of [`level::apply`]
/// with `most_hiss`.
/// Zeros after the file. Before it the sound after its start, backwards: after silence, the
/// networks drew the hiss at the start as an echo.
async fn chunk(t: &Target, from: i64, len: usize, most_hiss: f32) -> Option<Vec<f32>> {
    use crate::audio::streaming_source::read_region_ready;
    let source = t.source.as_ref()?;
    let to = from + len as i64;
    let read_from = from.max(0) as u64;
    let read_to = (to.max(0) as u64).min(t.total);
    let mut samples = vec![0.0f32; len];
    // The RMS of the samples read. It counts only for a tile louder than
    // every block [`loudest_rms`] looked at in a long file.
    let mut chunk_rms = 0.0;
    if read_to > read_from {
        let got =
            read_region_ready(&**source, t.view, read_from, (read_to - read_from) as usize).await?;
        let at = (read_from as i64 - from) as usize;
        let n = got.len().min(len - at);
        samples[at..at + n].copy_from_slice(&got[..n]);
        if from < 0 {
            for i in 1..=at.min(n.saturating_sub(1)) {
                samples[at - i] = got[i];
            }
        }
        chunk_rms = rms(&samples[at..at + n]);
    }
    let loudest = chunk_rms.max(loudest_rms(t, &**source).await);
    for block in level::blocks_for(from, len) {
        measure_block(t, &**source, block).await;
    }
    BLOCK_LEVELS.with_borrow(|levels| {
        let level = |block| {
            let level = levels.get(&(t.file_id, t.view, block))?;
            Some(level.for_hiss(most_hiss))
        };
        level::apply(&mut samples, from, loudest, level);
    });
    Some(samples)
}

/// Forgets how loud the file is: it was closed, or has another sound.
pub fn forget_file(file_id: u64) {
    FILE_RMS.with_borrow_mut(|all| all.retain(|((id, _), _)| *id != file_id));
    BLOCK_LEVELS.with_borrow_mut(|all| all.retain(|(id, ..), _| *id != file_id));
}

/// Puts the level of a block into [`BLOCK_LEVELS`], unless it is there or outside the file.
async fn measure_block(t: &Target, source: &dyn crate::audio::source::AudioSource, block: i64) {
    use crate::audio::streaming_source::read_region_ready;
    let key = (t.file_id, t.view, block);
    let Ok(from) = u64::try_from(block * level::BLOCK as i64) else {
        return;
    };
    let len = t.total.saturating_sub(from).min(level::BLOCK as u64) as usize;
    if len == 0 || BLOCK_LEVELS.with_borrow(|levels| levels.contains_key(&key)) {
        return;
    }
    if let Some(samples) = read_region_ready(source, t.view, from, len).await {
        let level = level::Level::of(&samples);
        BLOCK_LEVELS.with_borrow_mut(|levels| levels.insert(key, level));
    }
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
const RMS_BLOCK_SAMPLES: u64 = level::BLOCK as u64;

/// The RMS of the file's loudest block of [`RMS_BLOCK_SAMPLES`] samples:
/// of all its blocks for a short file, of [`RMS_BLOCKS`] blocks spread
/// through it for a long one.
async fn loudest_rms(t: &Target, source: &dyn crate::audio::source::AudioSource) -> f32 {
    use crate::audio::streaming_source::read_region_ready;
    let key = (t.file_id, t.view);
    if let Some(v) = FILE_RMS.with(|m| m.borrow().iter().find(|(k, _)| *k == key).map(|e| e.1)) {
        return v;
    }
    let mut loudest = 0.0f32;
    if t.total <= RMS_BLOCKS * RMS_BLOCK_SAMPLES {
        if let Some(s) = read_region_ready(source, t.view, 0, t.total as usize).await {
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
                read_region_ready(source, t.view, b * step, RMS_BLOCK_SAMPLES as usize).await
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
