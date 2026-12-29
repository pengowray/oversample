//! Experimental live view: a model run on the last window of audio (3 s for
//! BirdNET V2.4 and BirdNET+ V3.0, 5 s for Perch 2.0) a few times a second,
//! while a file plays or the microphone is listening. [`LiveModel`] holds
//! what differs between them; the Call detection tab's method picks one
//! ([`set_picked`]).
//!
//! It has a worker of its own (the same `birdnet-worker` WASM as the
//! classifier, started a second time), so a classifier run or the denoiser
//! never wait for it and it never waits for them. The worker holds one model
//! (BirdNET's backbone, about 300 MB, BirdNET+ V3.0, or Perch's two files). It
//! starts with the first window that has no stored reading ([`need_model`]),
//! and stops when the views close or another model is shown.
//!
//! One request is in flight at a time: the next goes out after the answer and
//! at least the model's `min_gap_ms` after the last one, so a slow device
//! updates less often instead of falling behind.
//!
//! Each answer goes straight to the chart (`live-embedding.js`) through a
//! registered element; only the status line (loading, the update interval, an
//! error) goes through the store, so nothing reactive changes per reading.
//!
//! A file's windows are shown from its stored results where there are any
//! near enough, without running the model, and what the model reads is kept,
//! so no part of a file is read twice (`classifier::played`). While a file
//! plays, the window read starts on that module's grid, so it ends up to
//! `played::GRID_S` before the playhead.
//!
//! With only the map box open, the model is one that has results for the file
//! ([`wanted`]). Another model's names, maps and components are read while
//! the last one's stay on screen, and then replace them at once
//! ([`show_model`]).

use crate::channel_choice::{measured_untracked, MeasuredChannels};
use crate::classifier::{
    self, catalog, location, ClassifierError, Method, MethodFacts, Score, SpeciesLabel,
};
use crate::format_time::format_time_display;
use crate::classifier::my_place;
use crate::recording_place::Place;
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields};
use classifier::catalog::ModelFile;
use classifier::species_map::{MapSpec, BIRDNET_MAP, BIRDNET_V3_MAP, PERCH_MAP};
use futures_channel::oneshot;
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_ipc::classifier::{
    attach, live_cut, FromWorker, ToWorker, EMBEDDING_LEN, PERCH_EMBEDDING_LEN, V3_EMBEDDING_LEN,
};
use std::rc::Rc;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{MessageEvent, Worker};

const WORKER_URL: &str = "birdnet-worker_loader.js";
/// How often the loop checks whether a request can go out.
const TICK_MS: u32 = 50;
/// Seconds of readings kept for the trail and the strip.
pub const HISTORY_S: f64 = 20.0;
/// Seconds of trail on the map.
const TRAIL_S: f64 = 15.0;
/// Placement rule of the species map (`classifier::species_map`): the top 3
/// classes pull the marker, but only those within the map's radius of the
/// top class, so the marker never sits between unrelated groups.
const PLACE_TOP: usize = 3;
/// Recordings at or above this rate are usually bats or other ultrasound,
/// which no model here hears (BirdNET V2.4 and V3.0 0 to 15 kHz, Perch 60 Hz
/// to 16 kHz).
pub const ULTRASONIC_RATE: u32 = 96_000;

/// What differs between the models the live view can run.
pub struct LiveModel {
    pub method: Method,
    /// The model's name in the view's text.
    pub name: &'static str,
    /// The files the worker loads, in this order. All must be downloaded.
    pub parts: &'static [&'static ModelFile],
    /// The label file, which must be downloaded too; `None` when the labels
    /// are served with the app (BirdNET+ V3.0's).
    pub labels: Option<&'static ModelFile>,
    /// What to download: `parts` and `labels`.
    pub choice: catalog::ModelChoice,
    /// Length of a reading, in seconds (the model's window).
    pub window_s: f64,
    pub embedding_len: usize,
    /// The t-SNE species map; its radius is the placement radius there.
    pub map: &'static MapSpec,
    /// UMAP layout of the classes (same format as the species map file).
    pub umap_file: &'static str,
    /// Placement radius on the UMAP layout.
    pub umap_radius: f32,
    /// Principal components of the class rows (the default), and of
    /// recordings' embeddings (`?pc=rec`), if made.
    pub pc_file: &'static str,
    pub pc_rec_file: Option<&'static str>,
    /// What lies at the low and high end of each class-row component, for
    /// the small maps' tooltips. Empty when not worked out.
    pub pc_ends: &'static [[&'static str; 2]],
    /// Shortest gap between two requests, in ms.
    pub min_gap_ms: f64,
    /// A request with no answer after this long (ms) is given up, and a
    /// longer gap between readings is not counted in the interval. About 25
    /// times a desktop's time per reading, so a slow phone still counts.
    pub lost_after_ms: f64,
    /// Readings averaged for the component graphs (about 1 s of them).
    pub pc_smooth: usize,
    /// Score a class needs somewhere in the history to get a row in the strip.
    pub row_min: f32,
    /// Said under the readout for bat recordings.
    pub hearing: &'static str,
}

/// Classes sit closer together on BirdNET's UMAP layout (the 10th nearest
/// neighbour is at 0.023 map units, against 0.031 on t-SNE), so the radius
/// within which the top classes pull the marker is smaller by the same share.
const BIRDNET_UMAP_RADIUS: f32 = BIRDNET_MAP.radius * 0.73;

pub const BIRDNET: LiveModel = LiveModel {
    method: Method::BirdNet,
    name: "BirdNET",
    parts: &[&catalog::BACKBONE],
    labels: Some(&catalog::BIRDNET_LABELS),
    choice: catalog::ModelChoice::BirdNet,
    window_s: 3.0,
    embedding_len: EMBEDDING_LEN,
    map: &BIRDNET_MAP,
    umap_file: "birdnet-umap.bin",
    umap_radius: BIRDNET_UMAP_RADIUS,
    pc_file: PC_FILE_ROWS,
    pc_rec_file: Some("birdnet-pc.bin"),
    pc_ends: &[
        ["Amazonian antshrikes and antbirds", "larks"],
        [
            "waterbirds: cormorants, gulls, herons",
            "Andean tanagers and warblers",
        ],
        [
            "southern seabirds and waterfowl",
            "Asian flycatchers and drongos",
        ],
        [
            "African larks and scrub robins",
            "North American woodpeckers and warblers",
        ],
        [
            "North American warblers and sparrows",
            "African and Asian forest birds",
        ],
        [
            "North American orioles and thrashers",
            "a mix: canastero, flowerpecker, bay owl, hornbill",
        ],
        [
            "dry-country thrashers, meadowlark, wheatear",
            "South Asian sunbirds, coucal, crow",
        ],
        [
            "terns and Asian forest birds",
            "African doves, turacos, coucals",
        ],
        [
            "South Asian laughingthrushes and babblers",
            "Australian and New Guinea birds: cockatoos, honeyeaters, bowerbird",
        ],
        [
            "a mix: harrier, crake, thornbird, hornero, plover",
            "European crows, jays and tits",
        ],
        [
            "South American pigeons, tinamou, motmot",
            "a mix: hummingbird, booby, avocet, grebe",
        ],
        [
            "Himalayan warblers, treecreepers and tits",
            "a mix: antpitta, frogmouth, myna, drongo",
        ],
    ],
    // Measured on a desktop (Ryzen, Chrome), one reading takes about 120 to
    // 200 ms, so 4 a second fits with room left for the classifier and the
    // spectrogram. Slower devices are held back by the one-request-in-flight
    // rule instead.
    min_gap_ms: 250.0,
    lost_after_ms: 5_000.0,
    pc_smooth: 4,
    row_min: 0.1,
    hearing: "BirdNET hears up to 15 kHz, so bat calls do not show here.",
};

pub const PERCH: LiveModel = LiveModel {
    method: Method::Perch,
    name: "Perch 2.0",
    parts: &[&catalog::PERCH_EMBEDDING, &catalog::PERCH_CLASSIFIER],
    labels: Some(&catalog::PERCH_LABELS),
    choice: catalog::ModelChoice::Perch,
    window_s: 5.0,
    embedding_len: PERCH_EMBEDDING_LEN,
    map: &PERCH_MAP,
    umap_file: "perch-umap.bin",
    umap_radius: PERCH_UMAP_RADIUS,
    pc_file: "perch-pc-rows.bin",
    pc_rec_file: None,
    // From the classes at each end in perch_live_data.txt, and the share of
    // classes with an eBird code (birds) in each outer tenth.
    pc_ends: &[
        ["mostly frogs, insects and mammals", "mostly birds"],
        ["tropical birds and frogs", "European bush-crickets"],
        [
            "Amazonian frogs and forest birds",
            "Andean hummingbirds and tanagers",
        ],
        [
            "drongos, cats and deer",
            "tropical American hummingbirds and forest birds",
        ],
        [
            "cicadas and katydids",
            "large mammals (horses, camels, deer, pigs)",
        ],
        ["drongos and other Asian forest birds", "cicadas"],
        ["wheatears, larks and shrikes", "cicadas and katydids"],
        [
            "tropical American forest birds",
            "larks and other open-country birds",
        ],
        ["cicadas", "frogs"],
        [
            "a mix (seedeaters, antwren, manakin, flamingo)",
            "owls, frogmouths and other night birds",
        ],
        ["a mix (frogs, owl, potoo, seedeaters)", "crickets"],
        [
            "cicadas and snakes",
            "a mix (hornbills, oropendola, woodpeckers)",
        ],
    ],
    // One reading took 540 to 690 ms in the app in desktop Chrome (the
    // models alone: 391 to 428 ms per window, research/perch.md), so the gap
    // rarely holds a request back; the one-request-in-flight rule does.
    min_gap_ms: 500.0,
    lost_after_ms: 15_000.0,
    pc_smooth: 2,
    // A third of Perch's default minimum confidence (0.30): above the median
    // share of the animals Perch heard in rain (0.02) and traffic (0.07),
    // below that of correct detections (0.72 birds, 0.47 insects). See
    // research/live-embedding/README.md.
    row_min: 0.1,
    hearing: "Perch 2.0 hears up to 16 kHz, so bat calls do not show here.",
};

/// Placement radius on Perch's UMAP layout: the t-SNE map's 0.09, scaled by
/// how much closer classes sit on the UMAP layout (the 10th nearest class is
/// at 0.0134 map units, against 0.0201 on t-SNE;
/// `research/live-embedding/perch_live_data.txt`).
const PERCH_UMAP_RADIUS: f32 = PERCH_MAP.radius * 0.67;

/// Placement radius on BirdNET+ V3.0's UMAP layout: the t-SNE map's radius,
/// scaled by how much closer classes sit on the UMAP layout (the 10th
/// nearest class is at 0.0151 map units, against 0.0226 on t-SNE;
/// `research/live-embedding/v3_live_data.txt`).
const BIRDNET_V3_UMAP_RADIUS: f32 = BIRDNET_V3_MAP.radius * 0.67;

pub const BIRDNET_V3: LiveModel = LiveModel {
    method: Method::BirdNetV3,
    name: "BirdNET+ V3.0",
    parts: &[&catalog::BIRDNET_V3],
    labels: None,
    choice: catalog::ModelChoice::BirdNetV3,
    window_s: 3.0,
    embedding_len: V3_EMBEDDING_LEN,
    map: &BIRDNET_V3_MAP,
    umap_file: "birdnet-v3-umap.bin",
    umap_radius: BIRDNET_V3_UMAP_RADIUS,
    pc_file: "birdnet-v3-pc-rows.bin",
    pc_rec_file: None,
    // From the classes at each end in v3_live_data.txt, and the taxon groups
    // in each outer tenth.
    pc_ends: &V3_PC_ENDS,
    // The model takes about 320 to 410 ms per window in WASM
    // (research/birdnet-v3-bench), so as for Perch the gap rarely holds a
    // request back and the one-request-in-flight rule paces the readings.
    min_gap_ms: 500.0,
    lost_after_ms: 10_000.0,
    pc_smooth: 2,
    row_min: V3_ROW_MIN,
    hearing: "BirdNET+ V3.0 hears up to 15 kHz, so bat calls do not show here.",
};

/// Score a class needs for a row in BirdNET+ V3.0's strip: 0.1, as for the
/// other models, 40% of V3.0's default minimum confidence (0.25). White
/// noise gives no class over 0.03 (research/birdnet-v3-bench), and on
/// BirdSet's HSN and POW windows the second best class reaches 0.1 in 29%
/// of windows (median 0.04), so a second call gets a row without the strip
/// filling with guesses (`research/live-embedding/v3_live_data.txt`).
const V3_ROW_MIN: f32 = 0.1;

/// What lies at each end of BirdNET+ V3.0's class-row components: the 12
/// classes at each end and the taxon groups in each outer tenth, in
/// `research/live-embedding/v3_live_data.txt`.
const V3_PC_ENDS: [[&str; 2]; 12] = [
    [
        "small forest songbirds: elaenias, tyrannulets, antwrens",
        "Pacific island birds, lemurs and monkeys",
    ],
    [
        "Southeast Asian forest birds, monkeys and squirrels",
        "Andean and desert ground birds: ground tyrants, larks, miners",
    ],
    [
        "cicadas, crickets, frogs and waterbirds",
        "New Guinea and Andean forest birds: pigeons, pihas, satinbirds",
    ],
    [
        "insects, mammals, snakes and fish (under half birds)",
        "African sunbirds, firefinches and seedeaters",
    ],
    [
        "monkeys, baboons and large loud birds",
        "tropical American tanagers, hummingbirds and euphonias",
    ],
    [
        "cicadas, frogs and Javan forest birds",
        "Pacific island birds and some mammals",
    ],
    [
        "sunbirds, flowerpeckers, white-eyes and finches",
        "mammals (kangaroos, baboons, possums) and guineafowl",
    ],
    [
        "European bush-crickets and birds-of-paradise",
        "seabirds and waterbirds: albatrosses, petrels, cormorants",
    ],
    [
        "hummingbirds, sunbirds and island doves",
        "night birds and mammals, guineafowl, frogs",
    ],
    [
        "Caribbean and Pacific island birds, small frogs",
        "European bush-crickets and grasshoppers",
    ],
    [
        "monkeys and other mammals",
        "Pacific island reed warblers and monarchs",
    ],
    [
        "Australian cicadas and parrots",
        "owls, frogmouths and other night birds",
    ],
];

/// The live view's model for `method` ([`MethodInfo::live_model`]), else
/// BirdNET V2.4 (BattyBirdNET has no live view; the tab does not offer one).
///
/// [`MethodInfo::live_model`]: crate::classifier::MethodInfo::live_model
pub fn model_for(method: Method) -> &'static LiveModel {
    method.info().live_model.unwrap_or(&BIRDNET)
}

/// The model whose readings are shown now (or were last).
pub fn active() -> &'static LiveModel {
    model_for(MODEL.with(|m| m.get()))
}

/// [`active`], or the model on its way in its place. Reactive.
pub fn shown_model() -> &'static LiveModel {
    model_for(NAMED.with(|n| n.clone()).get())
}

/// What the live view is doing, for its status line.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum LiveStatus {
    #[default]
    Off,
    /// The BirdNET model is not on this device yet.
    NeedsDownload,
    Loading,
    /// Running; `interval_ms` is the measured time between readings.
    Ready {
        interval_ms: f64,
        model_ms: f64,
    },
    Failed(String),
}

/// One reading: when it was made, and every class's score.
struct Reading {
    t: f64,
    scores: Vec<f32>,
    /// The file it is of. `None` for the microphone and a timeline.
    source: Option<MeasuredChannels>,
    /// The stored window it is, from its start to its end in the file (s).
    /// `None` for what the model has just read.
    of: Option<(f64, f64)>,
    /// Map position of the marker on the t-SNE layout, if a map is loaded.
    at: Option<(f32, f32)>,
    /// The same on the UMAP layout.
    at_umap: Option<(f32, f32)>,
    /// Percentile (0 to 1) on each component.
    pc: Vec<f32>,
}

struct Link {
    worker: Worker,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
    /// Waiting for the model to be built.
    loaded: Option<oneshot::Sender<Result<(), String>>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.worker.terminate();
    }
}

thread_local! {
    /// The method picked in the Call detection tab, for its live view.
    static PICKED: Cell<Method> = const { Cell::new(Method::BirdNet) };
    /// The model shown, whose readings are drawn: see [`wanted`].
    static MODEL: Cell<Method> = const { Cell::new(Method::BirdNet) };
    /// What [`shown_model`] returns.
    static NAMED: ArcRwSignal<Method> = ArcRwSignal::new(Method::BirdNet);
    /// The model that `LABELS`, `MAP`, `PCS` and `PC_UMAP` are for.
    static DATA_FOR: Cell<Option<Method>> = const { Cell::new(None) };
    /// [`show_model`] is done for `MODEL`, with or without its files.
    static SHOWN: Cell<bool> = const { Cell::new(false) };
    /// The files of `MODEL` are on this device.
    static ON_DEVICE: Cell<bool> = const { Cell::new(false) };
    static LINK: RefCell<Option<Link>> = const { RefCell::new(None) };
    /// [`start_worker_with_model`] is under way.
    static STARTING: Cell<bool> = const { Cell::new(false) };
    /// Why the worker stopped or did not start. It is not started again until
    /// [`restart`] or another model.
    static BROKEN: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Since when a window without a stored reading is wanted while there is
    /// no worker (ms).
    static MISSING_SINCE: Cell<Option<f64>> = const { Cell::new(None) };
    /// Videos whose map is being drawn: the model stays the same meanwhile.
    static VIDEOS: Cell<u32> = const { Cell::new(0) };
    /// Goes up with each start and stop; an older loop stops when it changes.
    static GENERATION: Cell<u32> = const { Cell::new(0) };
    static HISTORY: RefCell<VecDeque<Reading>> = const { RefCell::new(VecDeque::new()) };
    /// The charts were drawn with [`HISTORY`]'s readings.
    static HISTORY_DRAWN: Cell<bool> = const { Cell::new(false) };
    /// The file and the part of it (s) of the stored window shown last, when it
    /// is digital silence: [`HISTORY`] has only windows with scores.
    static SILENT: Cell<Option<(MeasuredChannels, (f64, f64))>> = const { Cell::new(None) };
    /// The request in flight: its number and when it went out.
    static IN_FLIGHT: Cell<Option<(u32, f64)>> = const { Cell::new(None) };
    /// A request whose file's sound has changed since: its answer is dropped.
    static OUTDATED_REQ: Cell<Option<u32>> = const { Cell::new(None) };
    static LAST_SENT: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    static NEXT_REQ: Cell<u32> = const { Cell::new(1) };
    /// The chart element, while the view is shown, and the model it is for.
    static CHART: RefCell<Option<(web_sys::HtmlElement, Method)>> = const { RefCell::new(None) };
    /// The species map box over the main view (`components::pip::map`): the
    /// chart's map without the component maps.
    static MAP_BOX_EL: RefCell<Option<web_sys::HtmlElement>> = const { RefCell::new(None) };
    static LABELS: RefCell<Option<Arc<Vec<SpeciesLabel>>>> = const { RefCell::new(None) };
    static MAP: RefCell<Option<Arc<Vec<Option<(f32, f32)>>>>> = const { RefCell::new(None) };
    /// Principal components of the class rows, for the component maps.
    static PCS: RefCell<Option<Arc<Components>>> = const { RefCell::new(None) };
    /// UMAP places of the classes: the layout the maps start on.
    static PC_UMAP: RefCell<Option<Arc<Vec<Option<(f32, f32)>>>>> = const { RefCell::new(None) };
    /// Interval between the last two readings, smoothed.
    static INTERVAL: Cell<f64> = const { Cell::new(0.0) };
    static LAST_READING: Cell<f64> = const { Cell::new(0.0) };
    /// Sample rate of the audio last sent.
    static RATE: Cell<u32> = const { Cell::new(0) };
    /// Which views want readings ([`LIVE_VIEW`], [`EXPLORER`], [`MAP_BOX`]).
    static USERS: Cell<u8> = const { Cell::new(0) };
    /// Readings of this session for the Live explorer: embedding and top
    /// classes, the newest last, at most [`SESSION_MAX`].
    static SESSION: RefCell<VecDeque<SessionPoint>> = const { RefCell::new(VecDeque::new()) };
    /// The explorer's chart element, while its tab is shown.
    static EXPLORER_EL: RefCell<Option<web_sys::HtmlElement>> = const { RefCell::new(None) };
    /// Power spectrum of the last 3 s, for the explorer.
    static SPECTRUM: RefCell<Option<Spectrum>> = const { RefCell::new(None) };
    static LAST_SPECTRUM: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    /// The paused reading: the 3 s Play would start with, while nothing plays.
    static PREVIEW: RefCell<Option<Preview>> = const { RefCell::new(None) };
    /// The paused reading's request: its number, what it reads, and when it
    /// went out. Kept after the answer, so a reading that failed is sent again
    /// only after [`PREVIEW_RETRY_MS`].
    static PREVIEW_REQ: Cell<Option<(u32, PreviewKey, f64)>> = const { Cell::new(None) };
    /// The play-start window last seen, and since when (for the debounce).
    static PREVIEW_WANT: Cell<Option<(PreviewKey, f64)>> = const { Cell::new(None) };
    /// What the chart shows for the pause now.
    static PAUSED_DRAWN: Cell<PausedView> = const { Cell::new(None) };
    /// Whether the chart's flags were drawn with a location list.
    static FLAGS_DRAWN: Cell<bool> = const { Cell::new(false) };
    /// A video export's request ([`VideoReadings`]): its number and where the
    /// answer goes. The worker answers in order, so it can wait beside the
    /// one in flight.
    #[allow(clippy::type_complexity)]
    static VIDEO_REQ: RefCell<Option<(u32, oneshot::Sender<(Vec<f32>, Vec<Score>)>)>> =
        const { RefCell::new(None) };
    /// The file window the request in flight reads, with the request's
    /// number, when it is a window of a file.
    static REQ_WINDOW: Cell<Option<(u32, FileWindow)>> = const { Cell::new(None) };
    /// The live sound that the request in flight reads, with the request's number.
    static REQ_MIC: Cell<Option<(u32, MicWindow)>> = const { Cell::new(None) };
    /// The open file at the last look ([`clear_other_track`]).
    static OPEN: Cell<Option<u64>> = const { Cell::new(None) };
    /// The entry that the last reading of the mic on the views was of.
    static MIC_TRACK: Cell<Option<u64>> = const { Cell::new(None) };
    /// All of the audio of [`REQ_WINDOW`] was there. A file whose length is
    /// still a guess can end early: such a reading is shown but not kept.
    static REQ_WHOLE: Cell<bool> = const { Cell::new(false) };
    /// The file window last read or shown while a file plays (the file, its
    /// channels and the start in ms), so the same window is not shown twice
    /// running.
    static LAST_WINDOW: Cell<Option<(MeasuredChannels, i64)>> = const { Cell::new(None) };
}

/// The part of the live mic's sound that a reading is of.
#[derive(Clone, Copy, Debug)]
struct MicWindow {
    /// The live session (`MicState::processing_gen`).
    gen: u32,
    rate: u32,
    /// Where it ends, in the live view's seconds.
    end_s: f64,
}

/// A window of a file that a reading is of.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FileWindow {
    /// The file, and the channels read of it.
    channels: MeasuredChannels,
    method: Method,
    /// The file's sample rate when the audio was read.
    source_rate: u32,
    /// In seconds. A start before 0 is a window zero-padded at the front:
    /// the beginning of the file, or a file shorter than a window.
    start_s: f64,
    end_s: f64,
}

/// The audio of a [`FileWindow`] in the file, in samples. With `at`, a cut
/// (`live_cut`) whose window starts `at` model samples in; without, all of
/// it, padded.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Audio {
    from: u64,
    len: u64,
    at: Option<u32>,
}

impl FileWindow {
    /// The window starting at `start_s` of a recording of `total` samples at
    /// `source_rate`, and its audio. `None` when it runs past the end.
    fn cut(
        channels: MeasuredChannels,
        method: Method,
        source_rate: u32,
        start_s: f64,
        total: u64,
    ) -> Option<(Self, Audio)> {
        let window = |start_s, end_s| FileWindow {
            channels,
            method,
            source_rate,
            start_s,
            end_s,
        };
        if let Some(c) = live_cut(method, source_rate, start_s, total) {
            let audio = Audio {
                from: c.from,
                len: c.len,
                at: Some(c.skip),
            };
            return Some((window(c.start_s, c.end_s), audio));
        }
        if start_s >= 0.0 || source_rate == 0 {
            return None;
        }
        let end_s = start_s + method.window_secs();
        let len = ((end_s * source_rate as f64).round().max(0.0) as u64).min(total);
        let audio = Audio {
            from: 0,
            len,
            at: None,
        };
        (len > 0).then(|| (window(start_s, end_s), audio))
    }

    fn id(&self) -> (MeasuredChannels, i64) {
        (self.channels, (self.start_s * 1000.0).round() as i64)
    }

    fn run_key(&self) -> classifier::RunKey {
        (self.channels, self.method)
    }

    /// Its part of the file, in seconds.
    fn times(&self) -> (f64, f64) {
        (self.start_s.max(0.0), self.end_s)
    }
}

/// What the chart shows while paused: `None` when something plays (or no
/// file is open, or the live view is off), `Some(None)` while the paused
/// reading for the current play start is not in yet, `Some(Some(key))` the
/// paused reading for `key`.
type PausedView = Option<Option<PreviewKey>>;

/// Wait before a paused reading that did not arrive is asked for again.
const PREVIEW_RETRY_MS: f64 = 10_000.0;

/// Which audio a paused reading is of: the file and the channels read of it,
/// and the start and end of the window in ms.
type PreviewKey = (MeasuredChannels, i64, i64);

/// A reading of the 3 s that Play would start with (see [`preview_window`]).
struct Preview {
    key: PreviewKey,
    /// The window read, in seconds: the one of `key`, or the stored window
    /// nearest to it.
    of: (f64, f64),
    /// Empty when the window is digital silence, which is not scored.
    scores: Vec<f32>,
    at: Option<(f32, f32)>,
    at_umap: Option<(f32, f32)>,
}

/// Wait after the play-start position stops changing before reading it.
const PREVIEW_DEBOUNCE_MS: f64 = 300.0;

/// The window a paused reading covers: the `window` seconds starting at
/// `start`, moved back to end at the end of the file when fewer are left,
/// and shorter only when the file is. Seconds.
fn preview_window(start: f64, duration: f64, window: f64) -> (f64, f64) {
    let duration = duration.max(0.0);
    let from = start.min(duration - window).max(0.0);
    (from, (from + window).min(duration))
}

/// "At the play position" in the Call detection tab, or the Latent space tab.
pub const LIVE_VIEW: u8 = 1;
/// The Live explorer tab.
pub const EXPLORER: u8 = 2;
/// View bit for [`set_user`]: the species map box over the main view.
pub const MAP_BOX: u8 = 4;
/// The Birds heard box, while the mic is on. For a file it lists the results of an
/// Analyse (`components::birds_in_file`).
pub const BIRDS_BOX: u8 = 8;
/// The list of birds heard under Birds and bats, while the mic is on. The list goes
/// on while another file is open, for which that method has no [`LIVE_VIEW`].
pub const BIRDS_LIST: u8 = 16;
/// Readings kept for the explorer: 5 minutes at 4 a second.
pub const SESSION_MAX: usize = 1200;
/// Shortest gap between two spectra.
const SPECTRUM_GAP_MS: f64 = 500.0;

/// One reading kept for the session.
pub struct SessionPoint {
    /// `performance.now()` in ms.
    pub t: f64,
    pub embedding: Vec<f32>,
    /// The top 5 classes and their scores.
    pub top: Vec<(usize, f32)>,
    /// All scores of the newest reading only (kept for the explorer's bars).
    pub scores: Option<Vec<f32>>,
    /// The file it is of. `None` for the microphone and a timeline.
    source: Option<MeasuredChannels>,
    /// The stored window it is, in seconds.
    of: Option<(f64, f64)>,
}

/// BirdNET's default component maps: PCA of its class rows (12 components),
/// made by `research/live-embedding/pc_bands.py`. The count comes from the
/// file's header. With `?pc=rec` in the address, the PCA of recordings'
/// embeddings (`pc_rec.py`) instead.
pub const PC_FILE_ROWS: &str = "birdnet-pc-rows.bin";

/// True for the components of the model's class rows, the default. False
/// when the address asks for the components of recordings' embeddings
/// (`?pc=rec`) and the model has them.
fn pc_rows(model: &LiveModel) -> bool {
    model.pc_rec_file.is_none()
        || !web_sys::window()
            .and_then(|w| w.location().search().ok())
            .is_some_and(|s| s.contains("pc=rec"))
}

/// The first principal components of a model's class rows (see
/// `pc_bands.py`, `perch_live_data.py`): each axis, where real recordings
/// fall on it, and each class's percentile rank on it.
pub struct Components {
    /// Values per axis: the embedding's length.
    pub dim: usize,
    /// Share of the class rows' variance, per component.
    pub variance: Vec<f32>,
    axes: Vec<Vec<f32>>,
    /// Reference recordings' projections at 0, 5, ..., 100 %.
    quantiles: Vec<Vec<f32>>,
    /// Per component, each class's rank, 0 (lowest score) up. In the
    /// recordings file ranks run to 254 and 255 means no place; in the
    /// class-row file they run to 255.
    pub ranks: Vec<Vec<u8>>,
}

impl Components {
    pub fn parse(b: &[u8]) -> Option<Components> {
        if b.get(..4)? != b"OPC1" {
            return None;
        }
        let u16_at = |i: usize| Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize);
        let (n, d, c, q) = (u16_at(4)?, u16_at(6)?, u16_at(8)?, u16_at(10)?);
        if d == 0 || b.len() != 12 + 4 * (n + n * d + n * q) + n * c {
            return None;
        }
        let mut at = 12;
        let mut floats = |len: usize| -> Vec<f32> {
            let v = b[at..at + 4 * len]
                .chunks_exact(4)
                .map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]]))
                .collect();
            at += 4 * len;
            v
        };
        let variance = floats(n);
        let axes = (0..n).map(|_| floats(d)).collect();
        let quantiles = (0..n).map(|_| floats(q)).collect();
        let ranks = b[at..].chunks_exact(c).map(<[u8]>::to_vec).collect();
        Some(Components {
            dim: d,
            variance,
            axes,
            quantiles,
            ranks,
        })
    }

    /// Where `embedding` falls on each component, as a percentile (0 to 1)
    /// among the reference recordings.
    pub fn percentiles(&self, embedding: &[f32]) -> Vec<f32> {
        let norm = embedding
            .iter()
            .map(|x| x * x)
            .sum::<f32>()
            .sqrt()
            .max(1e-9);
        self.axes
            .iter()
            .zip(&self.quantiles)
            .map(|(axis, q)| {
                let v = axis.iter().zip(embedding).map(|(a, e)| a * e).sum::<f32>() / norm;
                interp_quantile(q, v)
            })
            .collect()
    }
}

/// The percentile of `v` among values whose evenly spaced quantiles are `q`.
fn interp_quantile(q: &[f32], v: f32) -> f32 {
    let steps = (q.len() - 1) as f32;
    let i = q.partition_point(|&x| x <= v);
    if i == 0 {
        return 0.0;
    }
    if i >= q.len() {
        return 1.0;
    }
    let (a, b) = (q[i - 1], q[i]);
    let f = if b > a { (v - a) / (b - a) } else { 0.5 };
    ((i - 1) as f32 + f) / steps
}

/// Power spectrum of the last 3 s.
pub struct Spectrum {
    pub rate: u32,
    /// The file it is of. `None` for the microphone and a timeline.
    source: Option<MeasuredChannels>,
    pub psd: oversample_core::dsp::psd::PsdResult,
}

fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now())
}

fn generation() -> u32 {
    GENERATION.with(|g| g.get())
}

/// One class of the reading shown in the Call detection tab's "At the play
/// position" rows.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadoutClass {
    pub class: u16,
    pub common: String,
    pub scientific: String,
    /// A species or named sound, which can have a row above the spectrogram.
    pub is_species: bool,
    pub score: f32,
    /// A bird unlikely at the recording's place and month.
    pub unlikely: bool,
}

/// The reading the Call detection tab shows at the play position: its top
/// classes (the first always, the others at 0.05 or above; none for digital
/// silence).
#[derive(Clone, Debug, PartialEq)]
pub struct Readout {
    /// The model that made it.
    pub method: Method,
    pub top: Vec<ReadoutClass>,
    /// The part of the file it is of, in seconds, for a paused reading or a
    /// stored one. `None` for what the model has just read of the sound
    /// playing or of the microphone.
    pub range: Option<(f64, f64)>,
    /// The paused reading is of the picked window, not of the play start.
    pub picked: bool,
    /// The paused reading is of a stored window near the play start, which
    /// starts elsewhere.
    pub nearest: bool,
    /// A bat recording or other ultrasound, which the model does not hear.
    pub ultrasonic: bool,
}

thread_local! {
    /// What [`readout`] returns. Set only when the shown reading changes, a
    /// few times a second while a file plays.
    static READOUT: ArcRwSignal<Option<Readout>> = ArcRwSignal::new(None);
}

/// The reading shown at the play position, `None` before the first one (or
/// while a paused reading is on its way). Reactive.
pub fn readout() -> ArcRwSignal<Option<Readout>> {
    READOUT.with(|r| r.clone())
}

fn set_readout(value: Option<Readout>) {
    READOUT.with(|r| {
        if r.with_untracked(|old| *old != value) {
            r.set(value);
        }
    });
}

/// Draw the chart again now, for example when its map is shown after being
/// folded away (a paused file sends no new readings).
pub fn redraw(state: AppState) {
    draw(state);
}

/// Unregister `el` as the chart, if it is the one registered (a view that
/// replaced it may have registered its own first).
pub fn clear_chart(el: &web_sys::HtmlElement) {
    let ours = CHART.with(|c| c.borrow().as_ref().is_some_and(|(c, _)| c == el));
    if ours {
        set_chart(None);
    }
}

/// True when the chart's component maps are the class-row components of a
/// method whose components can be rows above the spectrogram
/// ([`MethodInfo::component_rows`]), so each map can carry a pin.
///
/// [`MethodInfo::component_rows`]: crate::classifier::MethodInfo::component_rows
pub fn component_pins_apply(method: Method) -> bool {
    method.info().component_rows && pc_rows(model_for(method))
}

/// Say whether view `who` ([`LIVE_VIEW`], [`EXPLORER`] or [`MAP_BOX`]) wants
/// readings. They start with the first view and stop with the last, which
/// clears them. When the model to show changes (see [`wanted`]), the loop
/// changes it.
pub fn set_user(state: AppState, who: u8, on: bool) {
    let before = USERS.with(|u| u.get());
    let after = if on { before | who } else { before & !who };
    USERS.with(|u| u.set(after));
    if (before == 0) != (after == 0) {
        restart(state);
    }
}

/// Note the method picked in the Call detection tab (the live view calls this
/// before [`set_user`] when it is shown).
pub fn set_picked(method: Method) {
    PICKED.with(|p| p.set(method));
}

/// The model to show: the one picked in the Call detection tab while its live
/// view is shown, and BirdNET V2.4 for the Live explorer. The map box on its
/// own shows a model that has results for the current file, or BirdNET V2.4
/// when none has.
fn wanted(state: AppState) -> Method {
    let users = USERS.with(|u| u.get());
    if users & LIVE_VIEW != 0 {
        model_for(PICKED.with(|p| p.get())).method
    } else if users & (BIRDS_BOX | BIRDS_LIST) != 0 && users & EXPLORER == 0 {
        birds_model(state).method
    } else if users & EXPLORER == 0 {
        with_results(state).unwrap_or(Method::BirdNet)
    } else {
        Method::BirdNet
    }
}

/// The model of the Birds heard box: BirdNET+ V3.0, which Birds and bats uses
/// too, or another one that is on this device when V3.0 is not.
pub fn birds_model(state: AppState) -> &'static LiveModel {
    let order = [Method::BirdNetV3, Method::BirdNet, Method::Perch];
    // Tracks the downloads for the box.
    state.classifier.downloads().track();
    let here = order.into_iter().find(|&m| !is_missing(state, m));
    model_for(here.unwrap_or(Method::BirdNetV3))
}

/// The model with the most results for the current file: one that covered all
/// of it, else one that scored a part, when that does not take away a reading
/// on screen. Of several, the one shown, then the one picked. A reading stays
/// on screen after playback stops, and so does its model until the next
/// reading. A model that scored a part is left out when it is no longer on
/// this device and BirdNET V2.4 is, which can read the rest.
fn with_results(state: AppState) -> Option<Method> {
    if not_of_a_file(state) {
        return None;
    }
    let (channels, rate) = current_channels(state)?;
    let shown = MODEL.with(|m| m.get());
    if !sound_on(state) && !nothing_drawn() {
        return Some(shown);
    }
    let order = [
        shown,
        PICKED.with(|p| p.get()),
        Method::BirdNetV3,
        Method::BirdNet,
        Method::Perch,
    ];
    let mut best = None;
    for method in order {
        if method.info().live_model.is_none() {
            continue;
        }
        let key = (channels, method);
        let covers = state.classifier.results().with_untracked(|m| {
            let run = m.get(&key).filter(|r| r.source_rate == rate)?;
            (!run.windows.is_empty()).then_some(run.whole_file)
        });
        match covers {
            Some(true) => return Some(method),
            Some(false)
                if best.is_none()
                    && (method == shown || nothing_drawn())
                    && (!is_missing(state, method) || is_missing(state, Method::BirdNet))
                    && !analysing(state, key) =>
            {
                best = Some(method);
            }
            _ => {}
        }
    }
    best
}

/// True when a file of `method`'s model is not on this device. False until the
/// files have been looked for, and while one downloads.
pub fn is_missing(state: AppState, method: Method) -> bool {
    use classifier::DownloadStatus::{Failed, NotDownloaded};
    state.classifier.downloads().with_untracked(|d| {
        model_for(method)
            .choice
            .files()
            .iter()
            .any(|f| matches!(d.get(f.id), Some(NotDownloaded | Failed(_))))
    })
}

/// The current file with the channels read of it, and its sample rate.
fn current_channels(state: AppState) -> Option<(MeasuredChannels, u32)> {
    let idx = state.library.current_index().get_untracked()?;
    let (id, rate) = state
        .library
        .files()
        .with_untracked(|f| f.get(idx).map(|f| (f.id, f.audio.sample_rate)))?;
    Some((measured_untracked(state, id), rate))
}

/// True while Analyse works on the file and method of `key`.
fn analysing(state: AppState, (channels, method): classifier::RunKey) -> bool {
    use classifier::RunStatus::{LoadingModel, Running};
    state.classifier.run().with_untracked(|r| match r {
        LoadingModel { file_id, method: m }
        | Running {
            file_id, method: m, ..
        } => *file_id == channels.file && *m == method,
        _ => false,
    })
}

/// True while the model loads for an Analyse of the file and method of `key`.
fn loading_to_analyse(state: AppState, (channels, method): classifier::RunKey) -> bool {
    state.classifier.run().with_untracked(|r| {
        *r == classifier::RunStatus::LoadingModel {
            file_id: channels.file,
            method,
        }
    })
}

/// True when no reading is on screen.
fn nothing_drawn() -> bool {
    HISTORY.with(|h| h.borrow().is_empty()) && PREVIEW.with(|p| p.borrow().is_none())
}

/// Forget the worker and what it was asked. A new one starts when a window
/// needs it.
fn drop_worker() {
    LINK.with(|l| *l.borrow_mut() = None);
    STARTING.with(|s| s.set(false));
    BROKEN.with(|b| *b.borrow_mut() = None);
    MISSING_SINCE.with(|m| m.set(None));
    IN_FLIGHT.with(|f| f.set(None));
    REQ_WINDOW.with(|r| r.set(None));
    VIDEO_REQ.with(|r| r.take());
    LAST_WINDOW.with(|w| w.set(None));
    LAST_SENT.with(|l| l.set(f64::NEG_INFINITY));
}

/// Take the last readings off the views. The Live explorer keeps the session's.
fn clear_shown(state: AppState) {
    HISTORY.with(|h| h.borrow_mut().clear());
    SILENT.with(|s| s.set(None));
    draw(state);
    crate::live_explorer::draw(state);
}

/// False when [`clear_shown`] has taken the last reading off the views.
pub fn reading_shown() -> bool {
    HISTORY.with(|h| !h.borrow().is_empty()) || SILENT.with(|s| s.get()).is_some()
}

/// The file that the reading shown last is of, with its part of the file (s)
/// when it is a stored window. `None` for a reading of the microphone or a
/// timeline, or without one.
fn file_shown() -> Option<(MeasuredChannels, Option<(f64, f64)>)> {
    if let Some((channels, of)) = SILENT.with(|s| s.get()) {
        return Some((channels, Some(of)));
    }
    HISTORY.with(|h| {
        let h = h.borrow();
        let last = h.back()?;
        Some((last.source?, last.of))
    })
}

/// While the model still has to load for what is heard now, a reading of
/// other sound is taken off the views, so that they say that the model loads:
/// a reading of another file, a stored window of another part of the file, and
/// any file's while the microphone or a timeline is heard. With the model
/// there, its first reading replaces the one shown at once.
fn clear_other_sound(state: AppState) {
    let Some((channels, of)) = file_shown() else {
        return;
    };
    if worker_ready() && wanted(state) == active().method {
        return;
    }
    if !not_of_a_file(state) {
        let Some((w, _)) = playing_window(state) else {
            // Less of the file than a step of the grid has played.
            return;
        };
        let overlaps = of.is_none_or(|(from, to)| from < w.end_s && to > w.start_s);
        if w.channels == channels && overlaps {
            return;
        }
        use classifier::played::stored_times;
        let (_, speed) = crate::audio::playback::playhead_began();
        if stored_times(state, w.run_key(), w.source_rate, w.start_s, speed).is_some() {
            return;
        }
    }
    clear_shown(state);
}

/// Forget the readings on screen.
fn clear_readings(state: AppState) {
    classifier::played::flush(state, now_ms());
    stop_filling(state);
    HISTORY.with(|h| h.borrow_mut().clear());
    SILENT.with(|s| s.set(None));
    set_readout(None);
    SESSION.with(|h| h.borrow_mut().clear());
    crate::live_explorer::reset();
    PREVIEW.with(|p| *p.borrow_mut() = None);
    PREVIEW_REQ.with(|p| p.set(None));
    PREVIEW_WANT.with(|p| p.set(None));
    PAUSED_DRAWN.with(|p| p.set(None));
    INTERVAL.with(|i| i.set(0.0));
}

/// Stop, and start again if any view wants readings (for example after the
/// model was downloaded).
pub fn restart(state: AppState) {
    let gen = next_generation();
    SHOWN.with(|s| s.set(false));
    drop_worker();
    clear_readings(state);
    SPECTRUM.with(|h| *h.borrow_mut() = None);
    if USERS.with(|u| u.get()) == 0 {
        state.classifier.live().set(LiveStatus::Off);
        return;
    }
    spawn_local(run_loop(state, gen));
}

fn next_generation() -> u32 {
    GENERATION.with(|g| {
        g.set(g.get().wrapping_add(1));
        g.get()
    })
}

/// True while the worker has the model and takes requests.
fn worker_ready() -> bool {
    !STARTING.with(|s| s.get()) && LINK.with(|l| l.borrow().is_some())
}

/// Register the explorer's element (`None` when its tab closes).
pub fn set_explorer(el: Option<web_sys::HtmlElement>) {
    EXPLORER_EL.with(|c| *c.borrow_mut() = el);
}

/// The explorer's element, while its tab is shown.
pub fn explorer_el() -> Option<web_sys::HtmlElement> {
    EXPLORER_EL.with(|c| c.borrow().clone())
}

/// Read this session's readings.
pub fn with_session<R>(f: impl FnOnce(&VecDeque<SessionPoint>) -> R) -> R {
    SESSION.with(|s| f(&s.borrow()))
}

/// Read the last spectrum.
pub fn with_spectrum<R>(f: impl FnOnce(Option<&Spectrum>) -> R) -> R {
    SPECTRUM.with(|s| f(s.borrow().as_ref()))
}

/// The name of class `c` of the active model.
pub fn class_name(c: usize) -> String {
    LABELS
        .with(|l| {
            l.borrow()
                .as_ref()
                .and_then(|l| l.get(c))
                .map(|l| l.common.clone())
        })
        .unwrap_or_else(|| format!("Class {c}"))
}

/// Register the element that the readings of `Method`'s model are drawn into
/// (`None` when it goes).
pub fn set_chart(el: Option<(web_sys::HtmlElement, Method)>) {
    CHART.with(|c| *c.borrow_mut() = el);
    // A new element shows nothing yet, so the paused reading is drawn again.
    PAUSED_DRAWN.with(|p| p.set(None));
}

/// Register the species map box's element (`None` when the box closes).
pub fn set_map_box(el: Option<web_sys::HtmlElement>) {
    MAP_BOX_EL.with(|c| *c.borrow_mut() = el);
}

/// The Latent space tab's chart, when it is for the model shown.
fn chart() -> Option<web_sys::HtmlElement> {
    let shown = MODEL.with(|m| m.get());
    CHART.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|(_, method)| *method == shown)
            .map(|(el, _)| el.clone())
    })
}

/// The elements each reading is drawn into.
fn charts() -> impl Iterator<Item = web_sys::HtmlElement> {
    chart()
        .into_iter()
        .chain(MAP_BOX_EL.with(|c| c.borrow().clone()))
}

/// What the readings of a model are shown with.
struct ModelData {
    labels: Arc<Vec<SpeciesLabel>>,
    /// Each is optional: without the map the names still show, without the
    /// components their maps do not, and without the UMAP places the maps use
    /// the t-SNE layout only.
    map: Option<Arc<Vec<Option<(f32, f32)>>>>,
    pcs: Option<Arc<Components>>,
    umap: Option<Arc<Vec<Option<(f32, f32)>>>>,
    /// The model's files are on this device.
    on_device: bool,
}

/// True when all of `model`'s files are stored on this device.
async fn is_stored(model: &LiveModel) -> bool {
    for f in model.parts.iter().copied().chain(model.labels) {
        if !classifier::store::is_downloaded(f).await {
            return false;
        }
    }
    true
}

/// Read what `model`'s readings are shown with. Not the model: its files may
/// even be gone, when a file's results are from before they were removed.
async fn load_data(state: AppState, model: &LiveModel) -> Result<ModelData, LiveStatus> {
    let on_device = is_stored(model).await;
    let labels = classifier::cached_method_labels(model.method);
    if !on_device && labels.is_none() {
        return Err(LiveStatus::NeedsDownload);
    }
    // Shown until the names and maps are here, unless a map is on screen that
    // stays until then.
    if USERS.with(|u| u.get()) & LIVE_VIEW != 0 || nothing_drawn() {
        set_status(state, LiveStatus::Loading);
    }
    let labels = match (labels, model.method) {
        (Some(labels), _) => Ok(labels),
        (None, Method::Perch) => classifier::perch_labels(state).await,
        (None, Method::BirdNetV3) => classifier::birdnet_v3_labels().await,
        (None, Method::BirdNet | Method::Bats) => classifier::birdnet_labels(state).await,
    }
    .map_err(|e| LiveStatus::Failed(e.to_string()))?;
    // What an earlier start read of the same model.
    let ours = DATA_FOR.with(|d| d.get()) == Some(model.method);
    let (mut map, mut pcs, mut umap) = (None, None, None);
    if ours {
        map = MAP.with(|m| m.borrow().clone());
        pcs = PCS.with(|p| p.borrow().clone());
        umap = PC_UMAP.with(|u| u.borrow().clone());
    }
    let fetch = crate::components::file_sidebar::fetch_bytes;
    let places = |b: Vec<u8>| Arc::new(classifier::species_map::parse_map(&b));
    if map.is_none() {
        map = fetch(model.map.file).await.ok().map(places);
    }
    if pcs.is_none() {
        let file = match model.pc_rec_file {
            Some(rec) if !pc_rows(model) => rec,
            _ => model.pc_file,
        };
        pcs = fetch(file)
            .await
            .ok()
            .and_then(|b| Components::parse(&b))
            .filter(|c| c.dim == model.embedding_len)
            .map(Arc::new);
    }
    if umap.is_none() {
        umap = fetch(model.umap_file).await.ok().map(places);
    }
    Ok(ModelData {
        labels,
        map,
        pcs,
        umap,
        on_device,
    })
}

/// Show the readings of `method`'s model. Its names, maps and components are
/// read first, and then replace the last model's in one go, so a map on
/// screen changes from one model to the other without an empty moment. The
/// last model's worker stops. Returns the generation to go on with, or
/// `None` when a restart came first.
async fn show_model(state: AppState, gen: u32, method: Method) -> Option<u32> {
    NAMED.with(|n| {
        if n.get_untracked() != method {
            n.set(method);
        }
    });
    let data = load_data(state, model_for(method)).await;
    if generation() != gen {
        return None;
    }
    if wanted(state) != method {
        // Another one meanwhile: the loop comes back here for it.
        return Some(gen);
    }
    // An answer of the last model's worker is not this one's.
    let gen = next_generation();
    drop_worker();
    if MODEL.with(|m| m.replace(method)) != method {
        clear_readings(state);
        for el in charts() {
            let _ = js_sys::Reflect::set(&el, &"__liveSpecies".into(), &JsValue::FALSE);
        }
    }
    SHOWN.with(|s| s.set(true));
    let (data, status) = match data {
        Ok(d) => (Some(d), None),
        Err(e) => (None, Some(e)),
    };
    ON_DEVICE.with(|d| d.set(data.as_ref().is_some_and(|d| d.on_device)));
    DATA_FOR.with(|d| d.set(data.is_some().then_some(method)));
    let (labels, map, pcs, umap) = match data {
        Some(d) => (Some(d.labels), d.map, d.pcs, d.umap),
        None => Default::default(),
    };
    LABELS.with(|l| *l.borrow_mut() = labels);
    MAP.with(|m| *m.borrow_mut() = map);
    PCS.with(|p| *p.borrow_mut() = pcs);
    PC_UMAP.with(|u| *u.borrow_mut() = umap);
    set_status(state, status.unwrap_or(READY));
    Some(gen)
}

/// Running, with no reading timed yet.
const READY: LiveStatus = LiveStatus::Ready {
    interval_ms: 0.0,
    model_ms: 0.0,
};

fn set_status(state: AppState, status: LiveStatus) {
    if state.classifier.live().with_untracked(|s| *s != status) {
        state.classifier.live().set(status);
    }
}

/// How long a window without a stored reading waits for an Analyse of the
/// same file with the same model, under way or about to start, before the
/// live view starts a worker of its own beside it. The time in which the
/// Analyse loads the model does not count: this worker needs as long.
const ANALYSE_FIRST_MS: f64 = 5_000.0;

/// True when the files of the model shown are on this device: they were when
/// its names were read, and have not been deleted since.
fn on_device(state: AppState) -> bool {
    ON_DEVICE.with(|d| d.get()) && !is_missing(state, active().method)
}

/// A window is wanted that has no stored reading, and the worker is not there
/// to read it: start it with the model, unless it is on its way, or say why
/// not.
fn need_model(state: AppState, gen: u32, now: f64) {
    if !SHOWN.with(|s| s.get()) || DATA_FOR.with(|d| d.get()).is_none() {
        return;
    }
    if let Some(e) = BROKEN.with(|b| b.borrow().clone()) {
        set_status(state, LiveStatus::Failed(e));
        return;
    }
    if !on_device(state) {
        set_status(state, LiveStatus::NeedsDownload);
        return;
    }
    let nothing_shown = READOUT.with(|r| r.with_untracked(Option::is_none));
    if STARTING.with(|s| s.get()) {
        if nothing_shown {
            set_status(state, LiveStatus::Loading);
        }
        return;
    }
    let key = current_channels(state).map(|(c, _)| (c, active().method));
    let since = MISSING_SINCE.with(|m| {
        let since = m
            .get()
            .filter(|_| !key.is_some_and(|k| loading_to_analyse(state, k)))
            .unwrap_or(now);
        m.set(Some(since));
        since
    });
    let starts_soon = crate::components::file_sidebar::call_detection_panel::analyse_starts_soon;
    if key.is_some_and(|k| analysing(state, k) || (live_view_on() && starts_soon(state, k)))
        && !not_of_a_file(state)
        && now - since < ANALYSE_FIRST_MS
    {
        if nothing_shown {
            set_status(state, LiveStatus::Loading);
        }
        return;
    }
    STARTING.with(|s| s.set(true));
    if nothing_shown {
        set_status(state, LiveStatus::Loading);
    }
    spawn_local(async move {
        let started = start_worker_with_model(state, gen).await;
        // Its files can have been deleted since its names were read.
        let deleted = started.is_err() && !is_stored(active()).await;
        if generation() != gen {
            return;
        }
        STARTING.with(|s| s.set(false));
        MISSING_SINCE.with(|m| m.set(None));
        match started {
            Ok(()) => {
                if state.classifier.live().get_untracked() == LiveStatus::Loading {
                    set_status(state, READY);
                }
            }
            Err(_) if deleted => {
                LINK.with(|l| *l.borrow_mut() = None);
                ON_DEVICE.with(|d| d.set(false));
                classifier::refresh_downloads(state);
                set_status(state, LiveStatus::NeedsDownload);
            }
            Err(e) => {
                LINK.with(|l| *l.borrow_mut() = None);
                BROKEN.with(|b| *b.borrow_mut() = Some(e.clone()));
                set_status(state, LiveStatus::Failed(e));
            }
        }
    });
}

/// Start the worker and load the model shown into it.
async fn start_worker_with_model(state: AppState, gen: u32) -> Result<(), String> {
    let model = active();
    let mut files = Vec::new();
    for f in model.parts {
        let bytes = classifier::store::read_js(f)
            .await
            .map_err(|e: ClassifierError| e.to_string())?;
        files.push((*f, bytes));
    }
    // A restart or another model while this waited: its caller drops the
    // answer.
    let stopped = || Err(String::new());
    if generation() != gen {
        return stopped();
    }
    let (tx, rx) = oneshot::channel();
    start_worker(state, gen, tx)?;
    // The worker drops messages sent before its WASM starts, so wait for Ready
    // (the first `loaded` answer) before sending the model.
    match rx.await {
        Ok(r) => r?,
        Err(_) => return stopped(),
    }
    for (file, bytes) in files {
        let Some(part) = file.part() else {
            return Err(format!("{} is not a model", file.id));
        };
        let (tx, rx) = oneshot::channel();
        LINK.with(|l| {
            if let Some(link) = l.borrow_mut().as_mut() {
                link.loaded = Some(tx);
                let buf = bytes.buffer();
                post(
                    link,
                    &ToWorker::Load {
                        key: file.id.to_string(),
                        part,
                    },
                    Some((attach::BYTES, &buf)),
                );
            }
        });
        match rx.await {
            Ok(r) => r?,
            Err(_) => return stopped(),
        }
    }
    Ok(())
}

fn post(link: &Link, msg: &ToWorker, extra: Option<(&str, &JsValue)>) {
    let Ok(inner) = serde_wasm_bindgen::to_value(msg) else {
        return;
    };
    let obj = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&obj, &attach::MSG.into(), &inner);
    let _ = match extra {
        Some((name, value)) => {
            let _ = js_sys::Reflect::set(&obj, &JsValue::from_str(name), value);
            let transfer = if value.is_instance_of::<js_sys::ArrayBuffer>() {
                value.clone()
            } else {
                value
                    .unchecked_ref::<js_sys::Float32Array>()
                    .buffer()
                    .into()
            };
            link.worker
                .post_message_with_transfer(&obj, &js_sys::Array::of1(&transfer))
        }
        None => link.worker.post_message(&obj),
    };
}

fn start_worker(
    state: AppState,
    gen: u32,
    ready: oneshot::Sender<Result<(), String>>,
) -> Result<(), String> {
    let worker = Worker::new(WORKER_URL).map_err(|e| format!("{e:?}"))?;
    let on_message =
        Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| on_message(state, gen, ev));
    let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
        let message = ev
            .dyn_ref::<web_sys::ErrorEvent>()
            .map(|e| e.message())
            .unwrap_or_else(|| "the worker stopped".to_string());
        if generation() == gen {
            LINK.with(|l| *l.borrow_mut() = None);
            BROKEN.with(|b| *b.borrow_mut() = Some(message.clone()));
            state.classifier.live().set(LiveStatus::Failed(message));
        }
    });
    worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    LINK.with(|l| {
        *l.borrow_mut() = Some(Link {
            worker,
            _on_message: on_message,
            _on_error: on_error,
            loaded: Some(ready),
        })
    });
    Ok(())
}

fn on_message(state: AppState, gen: u32, ev: MessageEvent) {
    if generation() != gen {
        return;
    }
    let data = ev.data();
    let inner = js_sys::Reflect::get(&data, &attach::MSG.into()).unwrap_or(JsValue::UNDEFINED);
    let Ok(msg) = serde_wasm_bindgen::from_value::<FromWorker>(inner) else {
        return;
    };
    let resolve = |r: Result<(), String>| {
        if let Some(tx) = LINK.with(|l| l.borrow_mut().as_mut().and_then(|l| l.loaded.take())) {
            let _ = tx.send(r);
        }
    };
    match msg {
        FromWorker::Ready | FromWorker::Loaded { .. } => resolve(Ok(())),
        FromWorker::Live { req, ms, mut top } => {
            let payload = js_sys::Reflect::get(&data, &attach::EMBEDDING.into())
                .ok()
                .and_then(|v| v.dyn_into::<js_sys::Float32Array>().ok())
                .map(|a| a.to_vec())
                .unwrap_or_default();
            if let Some((_, tx)) = VIDEO_REQ.with(|r| r.borrow_mut().take_if(|(r, _)| *r == req)) {
                let _ = tx.send((payload, top));
                return;
            }
            if IN_FLIGHT.with(|f| f.get().map(|(r, _)| r)) == Some(req) {
                IN_FLIGHT.with(|f| f.set(None));
            }
            if OUTDATED_REQ.with(|o| o.get()) == Some(req) {
                return;
            }
            let window = REQ_WINDOW
                .with(|w| w.get())
                .filter(|&(r, _)| r == req)
                .map(|(_, w)| w);
            let len = active().embedding_len;
            let preview = PREVIEW_REQ
                .with(|p| p.get())
                .filter(|&(r, ..)| r == req)
                .map(|(_, key, _)| key);
            // The reading describes the file's window whatever happens next
            // (a pause, another file), so it is kept either way. A window of
            // digital silence comes back from BirdNET+ V3.0 with no scores,
            // only an embedding of zeros, as Analyse stores it: it is kept,
            // but shows no classes.
            let whole = REQ_WHOLE.with(|w| w.get()) && payload.len() >= len;
            if let Some(w) = window.filter(|_| whole) {
                keep(state, w, std::mem::take(&mut top), &payload[..len]);
                if preview.is_none() {
                    classifier::played::read(w.run_key(), w.start_s, w.start_s);
                }
            }
            if let Some(key) = preview {
                if sound_on(state) {
                    // Playback or the microphone started meanwhile: the live
                    // readings take over, and the next pause asks again.
                    PREVIEW_REQ.with(|p| p.set(None));
                } else if payload.len() >= len {
                    let ms = |ms: i64| ms as f64 / 1000.0;
                    let of = window.map_or((ms(key.1), ms(key.2)), |w| w.times());
                    add_preview(state, key, of, payload[len..].to_vec());
                }
            } else if payload.len() > len {
                let mic = REQ_MIC.with(|m| m.take()).filter(|(r, _)| *r == req);
                if let Some((_, heard)) = mic {
                    note_birds(state, req, &payload[len..]);
                    keep_for_recording(state, heard, top, &payload[..len]);
                    if !state.mic_shown_untracked() {
                        // Another file is open: the views are about that.
                        return;
                    }
                    MIC_TRACK.with(|t| t.set(state.live_entry_untracked()));
                }
                let source = window.map(|w| w.channels);
                add_reading(state, payload, Some(ms), (source, None));
            }
        }
        FromWorker::Error { error, run } => {
            IN_FLIGHT.with(|f| f.set(None));
            VIDEO_REQ.with(|r| r.take());
            if run.is_none() {
                resolve(Err(error.to_string()));
            } else {
                state
                    .classifier
                    .live()
                    .set(LiveStatus::Failed(error.to_string()));
            }
        }
        _ => {}
    }
}

/// The newest sound of the microphone while it listens or records: a little more
/// than the model's window (mono), and its rate.
fn mic_audio(state: AppState) -> Option<(Vec<f32>, u32)> {
    let rate = state.mic.sample_rate().get_untracked();
    if rate == 0 || !state.sound_in_untracked() {
        return None;
    }
    let want = (rate as f64 * (active().window_s + 0.1)) as usize;
    let s = crate::audio::mic_backend::with_live_samples(state.is_tauri, |s| {
        s[s.len().saturating_sub(want)..].to_vec()
    });
    (!s.is_empty()).then_some((s, rate))
}

/// Where the audio comes from now: the microphone while it is what is open,
/// else the playing file. Returns the samples (mono, the model's window, from
/// the microphone a little more) and their rate.
async fn current_audio(state: AppState) -> Option<(Vec<f32>, u32)> {
    let window = active().window_s;
    if state.mic_shown_untracked() {
        return mic_audio(state);
    }
    if !state.playback.is_playing().get_untracked() {
        return None;
    }
    let idx = state.library.current_index().get_untracked()?;
    let (file_id, source, rate) = state.library.files().with_untracked(|f| {
        f.get(idx)
            .map(|f| (f.id, f.audio.source.clone(), f.audio.sample_rate))
    })?;
    if rate == 0 {
        return None;
    }
    let end = (state.playback.playhead_time().get_untracked().max(0.0) * rate as f64) as u64;
    let end = end.min(source.total_samples());
    let start = end.saturating_sub((rate as f64 * window) as u64);
    let len = (end - start) as usize;
    if len == 0 {
        return None;
    }
    let s = crate::audio::streaming_source::read_region_ready(
        &*source,
        measured_untracked(state, file_id).view,
        start,
        len,
    )
    .await?;
    Some((s, rate))
}

/// True when the readings are of the microphone, or of a timeline: not of a
/// window of a file ([`current_audio`]).
fn not_of_a_file(state: AppState) -> bool {
    state.mic_shown_untracked() || state.timeline.active().with_untracked(Option::is_some)
}

/// The window that the playhead of the playing file asks for: the one on the
/// grid (`played::snap_start`) a window before it, and its audio.
fn playing_window(state: AppState) -> Option<(FileWindow, Audio)> {
    if !state.playback.is_playing().get_untracked() {
        return None;
    }
    playhead_window(state)
}

/// [`playing_window`], also when playback has just stopped there.
fn playhead_window(state: AppState) -> Option<(FileWindow, Audio)> {
    if not_of_a_file(state) {
        return None;
    }
    let (channels, rate) = current_channels(state)?;
    let total = file_samples(state, channels.file)?;
    let playhead = state.playback.playhead_time().get_untracked();
    window_before(channels, active().method, rate, total, playhead)
}

/// Note that the file plays and asks for the window `w` (`played::playing`).
fn note_playing(w: &FileWindow, now: f64) {
    use classifier::played::{playing, snap_start};
    let (began_s, speed) = crate::audio::playback::playhead_began();
    let window_s = w.method.window_secs();
    let began = snap_start(began_s, window_s, f64::INFINITY).unwrap_or(-window_s);
    playing(w.run_key(), w.start_s, began, speed, now);
}

/// The window on the grid a window before `at_s` in a recording of `total`
/// samples at `rate`.
fn window_before(
    channels: MeasuredChannels,
    method: Method,
    rate: u32,
    total: u64,
    at_s: f64,
) -> Option<(FileWindow, Audio)> {
    let secs = total as f64 / rate.max(1) as f64;
    let start = classifier::played::snap_start(at_s, method.window_secs(), secs)?;
    FileWindow::cut(channels, method, rate, start, total)
}

/// The length of file `id` in samples.
fn file_samples(state: AppState, id: u64) -> Option<u64> {
    state.library.files().with_untracked(|f| {
        f.iter()
            .find(|f| f.id == id)
            .map(|f| f.audio.source.total_samples())
    })
}

/// The audio `audio` of the file and channels of `window`. `None` when it is
/// not decoded yet, or when the file is no longer at the window's sample rate.
async fn read_audio(state: AppState, window: &FileWindow, audio: Audio) -> Option<Vec<f32>> {
    let source = state.library.files().with_untracked(|f| {
        f.iter()
            .find(|f| f.id == window.channels.file && f.audio.sample_rate == window.source_rate)
            .map(|f| f.audio.source.clone())
    })?;
    crate::audio::streaming_source::read_region_ready(
        &*source,
        window.channels.view,
        audio.from,
        audio.len as usize,
    )
    .await
}

/// A stored reading, as the views show it.
struct Stored {
    embedding: Vec<f32>,
    /// Every class's score. Empty for digital silence, which is not scored.
    scores: Vec<f32>,
    /// Its part of the file, in seconds.
    of: (f64, f64),
    /// Where its window starts (s): before 0 when it is padded with zeros.
    start_s: f64,
    /// A window of Analyse's.
    analysed: bool,
}

/// The stored reading that answers for the window starting at `start_s` at
/// the playback speed `speed`, 0 when paused (`classifier::played`), so the
/// model does not run for it. A reading kept apart from the results goes into
/// them while the live view is on.
fn stored(
    state: AppState,
    key: classifier::RunKey,
    source_rate: u32,
    start_s: f64,
    speed: f64,
) -> Option<Stored> {
    use classifier::played;
    let classes = LABELS.with(|l| l.borrow().as_ref().map(|l| l.len()))?;
    let found = played::stored(state, key, source_rate, start_s, speed)?;
    if found.apart && found.start_s >= 0.0 && live_view_on() {
        if let Some(r) = played::take_apart(key, found.start_s) {
            played::keep(state, r, now_ms());
        }
    }
    let scores = match found.top.is_empty() {
        true => Vec::new(),
        false => played::fill_scores(&found.top, classes)?,
    };
    Some(Stored {
        embedding: found.embedding,
        scores,
        of: (found.start_s.max(0.0), found.end_s),
        start_s: found.start_s,
        analysed: found.analysed,
    })
}

fn live_view_on() -> bool {
    USERS.with(|u| u.get()) & LIVE_VIEW != 0
}

/// Keep a reading of `window` (`played`): in the file's results while the live
/// view of the Call detection tab is on, else apart from them, as the Live
/// explorer and the map box on their own do not add to a file's results. No
/// top classes is BirdNET+ V3.0's answer for digital silence, which Analyse
/// keeps the same way.
fn keep(state: AppState, window: FileWindow, top: Vec<Score>, embedding: &[f32]) {
    // Not when the file's sample rate was corrected after the window was read.
    let same_rate = state.library.files().with_untracked(|f| {
        f.iter()
            .any(|f| f.id == window.channels.file && f.audio.sample_rate == window.source_rate)
    });
    if !same_rate {
        return;
    }
    let reading = classifier::played::Reading {
        channels: window.channels,
        method: window.method,
        source_rate: window.source_rate,
        start_s: window.start_s,
        end_s: window.end_s,
        top,
        embedding: embedding.to_vec(),
    };
    if !live_view_on() || window.start_s < 0.0 {
        classifier::played::keep_apart(reading);
        return;
    }
    classifier::played::keep(state, reading, now_ms());
    let key = Some(window.run_key());
    if state.playback.is_playing().get_untracked()
        && state.classifier.live_filling().get_untracked() != key
    {
        state.classifier.live_filling().set(key);
    }
}

/// Playback stopped (or the view did): put the readings kept into the
/// results now, and say no more are coming.
fn stop_filling(state: AppState) {
    if classifier::played::waiting() {
        classifier::played::flush(state, now_ms());
    }
    if state.classifier.live_filling().get_untracked().is_some() {
        state.classifier.live_filling().set(None);
    }
}

/// True while the open sound goes on: a file plays, or the microphone is what is
/// open. With the mic on and another file open, that file is paused.
fn sound_on(state: AppState) -> bool {
    state.playback.is_playing().get_untracked() || state.mic_shown_untracked()
}

thread_local! {
    /// For [`preview_key`]: the picked window's start and the play-start
    /// window as last seen, and whether the picked window is the one shown.
    static PREVIEW_SOURCE: Cell<(Option<i64>, Option<PreviewKey>, bool)> =
        const { Cell::new((None, None, false)) };
    /// Where the paused reading starts by the play position or the picked
    /// window, before it is moved to fit in the file (s): what
    /// [`preview_key`] last gave a key for.
    static PREVIEW_START: Cell<f64> = const { Cell::new(0.0) };
    /// The paused reading's window when it is the picked window
    /// (`call_detection.selected_window`), not the play start.
    static PICKED_KEY: Cell<Option<PreviewKey>> = const { Cell::new(None) };
    /// The paused reading was last drawn as the picked window's.
    static PICKED_DRAWN: Cell<bool> = const { Cell::new(false) };
}

/// The window a paused reading would cover now, in the current file: the
/// window picked in the lists or on the rows above the spectrogram, or the
/// model's window that Play would start with, whichever changed last. So a
/// click on a window shows it, and moving the play position afterwards shows
/// the play position again. `None` with no file or a timeline open.
fn preview_key(state: AppState) -> Option<PreviewKey> {
    let start = crate::audio::playback::play_start_time(&state)?;
    let idx = state.library.current_index().get_untracked()?;
    let (id, duration) = state
        .library
        .files()
        .with_untracked(|f| f.get(idx).map(|f| (f.id, f.audio.duration_secs)))?;
    let channels = measured_untracked(state, id);
    let ms = |s: f64| (s * 1000.0).round() as i64;
    let key_from = |start: f64| {
        let (from, to) = preview_window(start, duration, active().window_s);
        (to > from).then(|| (channels, ms(from), ms(to)))
    };
    let play = key_from(start);
    let picked_start = state.call_detection.selected_window().get_untracked();
    let picked_ms = picked_start.map(ms);
    let (seen_picked, seen_play, mut use_picked) = PREVIEW_SOURCE.with(|p| p.get());
    if picked_ms != seen_picked {
        use_picked = picked_ms.is_some();
    } else if play != seen_play {
        use_picked = false;
    }
    PREVIEW_SOURCE.with(|p| p.set((picked_ms, play, use_picked)));
    let picked_start = picked_start.filter(|_| use_picked);
    let picked = picked_start.and_then(key_from);
    PICKED_KEY.with(|p| p.set(picked));
    PREVIEW_START.with(|p| p.set(picked_start.unwrap_or(start)));
    picked.or(play)
}

/// What the chart should show for the pause now (see [`PausedView`]).
/// `key` is [`preview_key`], asked for only while paused.
fn paused_view(state: AppState, key: impl FnOnce() -> Option<PreviewKey>) -> PausedView {
    if sound_on(state) || !live_view_on() {
        return None;
    }
    let key = key()?;
    Some(
        PREVIEW
            .with(|p| p.borrow().as_ref().is_some_and(|p| p.key == key))
            .then_some(key),
    )
}

/// The sound of file `file` has changed: its readings are taken off the views,
/// and one asked for before is dropped.
pub fn forget_file(state: AppState, file: u64) {
    let of_it = |source: &Option<MeasuredChannels>| source.is_some_and(|c| c.file == file);
    PC_HIST_CACHE.with(|c| c.borrow_mut().take_if(|((key, ..), _)| key.0.file == file));
    REQ_WINDOW.with(|r| {
        if let Some((req, _)) = r.get().filter(|(_, w)| w.channels.file == file) {
            r.set(None);
            OUTDATED_REQ.with(|o| o.set(Some(req)));
        }
    });
    PREVIEW_REQ.with(|p| p.set(p.get().filter(|(_, key, _)| key.0.file != file)));
    PREVIEW.with(|p| p.borrow_mut().take_if(|p| p.key.0.file == file));
    let shown = HISTORY.with(|h| h.borrow().iter().any(|r| of_it(&r.source)))
        || of_it(&SILENT.with(|s| s.get()).map(|(c, _)| c));
    if shown {
        clear_shown(state);
    }
    let points = SESSION.with(|s| {
        let mut s = s.borrow_mut();
        let before = s.len();
        s.retain(|p| !of_it(&p.source));
        before != s.len()
    });
    let spectrum = SPECTRUM.with(|s| s.borrow_mut().take_if(|s| of_it(&s.source)).is_some());
    if points || spectrum {
        crate::live_explorer::reset();
        crate::live_explorer::draw(state);
    }
}

/// While nothing plays: redraw when the paused reading to show changes, and
/// read the play-start window once it has stayed put for
/// [`PREVIEW_DEBOUNCE_MS`].
async fn preview_tick(state: AppState, gen: u32, now: f64) {
    // Readings are kept with the file's results, at their times in the file. Those
    // of a part of a recording would be at other times in the whole recording, so
    // none is asked for, and the reading of the file shown before goes.
    let key = if untrack(|| crate::off::sound_is_partial(state)) {
        None
    } else {
        preview_key(state)
    };
    let view = paused_view(state, || key);
    // Redraw when the pause shows something else, or when the location list
    // for the flags has come in (it arrives after the reading).
    let flags_changed =
        view.is_some() && flag_scores(state).is_some() != FLAGS_DRAWN.with(|f| f.get());
    // Or when the same window is now shown as the picked one (or no longer).
    let picked = view.flatten().is_some() && view.flatten() == PICKED_KEY.with(|p| p.get());
    let picked_changed = PICKED_DRAWN.with(|p| p.get()) != picked;
    if PAUSED_DRAWN.with(|p| p.get()) != view || flags_changed || picked_changed {
        draw_view(state, view);
    }
    if !live_view_on() {
        // The map box or the explorer waits for playback: the model is
        // loaded meanwhile when the play position has no stored reading.
        if !worker_ready() && !place_is_stored(state) {
            need_model(state, gen, now);
        }
        return;
    }
    let Some(key) = key else {
        PREVIEW_WANT.with(|p| p.set(None));
        return;
    };
    if matches!(view, Some(Some(_))) || !SHOWN.with(|s| s.get()) {
        return;
    }
    let Some((channels, rate)) = current_channels(state).filter(|(c, _)| *c == key.0) else {
        return;
    };
    if rate == 0 {
        return;
    }
    let model = active();
    let Some(total) = file_samples(state, channels.file) else {
        return;
    };
    let starts = preview_starts(key, model.window_s, total as f64 / rate as f64);
    let run_key = (channels, model.method);
    if let Some(r) = starts
        .iter()
        .find_map(|&start| stored(state, run_key, rate, start, 0.0))
    {
        RATE.with(|r| r.set(rate));
        add_preview(state, key, r.of, r.scores);
        return;
    }
    let asked = PREVIEW_REQ
        .with(|p| p.get())
        .is_some_and(|(_, k, sent)| k == key && now - sent < PREVIEW_RETRY_MS);
    if asked {
        return;
    }
    match PREVIEW_WANT.with(|p| p.get()) {
        Some((k, since)) if k == key => {
            if now - since < PREVIEW_DEBOUNCE_MS {
                return;
            }
        }
        _ => {
            PREVIEW_WANT.with(|p| p.set(Some((key, now))));
            return;
        }
    }
    if !worker_ready() {
        need_model(state, gen, now);
        return;
    }
    let busy = IN_FLIGHT.with(|f| f.get().is_some_and(|(_, t)| now - t < model.lost_after_ms));
    if busy || now - LAST_SENT.with(|l| l.get()) < model.min_gap_ms {
        return;
    }
    // A whole window is cut so that it has the samples Analyse gives a window
    // with this start; a file shorter than a window is padded at the front.
    // The key's times are rounded to the ms, which can put the last window
    // of a file a fraction of a ms past its end: 1 ms earlier then.
    let start = starts[1];
    let Some((window, audio)) = [start, start - 0.001]
        .into_iter()
        .find_map(|s| FileWindow::cut(channels, model.method, rate, s, total))
    else {
        return;
    };
    // Not decoded yet (a long file still streaming in): tried again next tick.
    let Some(samples) = read_audio(state, &window, audio).await else {
        return;
    };
    if generation() != gen || sound_on(state) || preview_key(state) != Some(key) {
        return;
    }
    if let Some(req) = send(&samples, rate, audio, Some(window), now) {
        PREVIEW_REQ.with(|p| p.set(Some((req, key, now))));
    }
}

/// The starts, in seconds, of the windows to look for among the stored
/// readings for the paused reading of `key` in a file of `total_s` seconds:
/// from the play position itself, which near the end of the file finds a last
/// window that starts after `key`'s, and then the window `key` is of (for a
/// file shorter than a window, the one that ends with the file).
fn preview_starts(key: PreviewKey, window_s: f64, total_s: f64) -> [f64; 2] {
    let from = key.1 as f64 / 1000.0;
    let own = if total_s < window_s {
        total_s - window_s
    } else {
        from
    };
    [PREVIEW_START.with(|p| p.get()), own]
}

/// True when the window the play position asks for now has a stored reading,
/// or a file has just started and asks for none yet, so that nothing needs
/// the model. False with the microphone on, for a timeline and with no file.
fn place_is_stored(state: AppState) -> bool {
    use classifier::played::stored_times;
    if not_of_a_file(state) || untrack(|| crate::off::sound_is_partial(state)) {
        return false;
    }
    if state.playback.is_playing().get_untracked() {
        let (_, speed) = crate::audio::playback::playhead_began();
        return playing_window(state).is_none_or(|(w, _)| {
            stored_times(state, w.run_key(), w.source_rate, w.start_s, speed).is_some()
        });
    }
    let Some(key) = preview_key(state) else {
        return false;
    };
    let Some((channels, rate)) = current_channels(state) else {
        return false;
    };
    let total = file_samples(state, channels.file).unwrap_or(0);
    let model = active();
    preview_starts(key, model.window_s, total as f64 / rate.max(1) as f64)
        .iter()
        .any(|&start| stored_times(state, (channels, model.method), rate, start, 0.0).is_some())
}

/// Send `samples` for a reading: the last window of them, or with `at` the
/// window starting `at` model samples in (a cut of a file, `live_cut`).
/// `window` is the file window they hold, if any. Returns the request's
/// number, or `None` when the worker is gone.
fn send(
    samples: &[f32],
    rate: u32,
    audio: Audio,
    window: Option<FileWindow>,
    now: f64,
) -> Option<u32> {
    let req = post_live(samples, rate, audio.at)?;
    IN_FLIGHT.with(|f| f.set(Some((req, now))));
    REQ_WINDOW.with(|r| r.set(window.map(|w| (req, w))));
    REQ_WHOLE.with(|w| w.set(samples.len() as u64 == audio.len));
    RATE.with(|r| r.set(rate));
    LAST_SENT.with(|l| l.set(now));
    Some(req)
}

/// The message of [`send`], and its number.
fn post_live(samples: &[f32], rate: u32, at: Option<u32>) -> Option<u32> {
    let req = NEXT_REQ.with(|n| {
        let r = n.get();
        n.set(r.wrapping_add(1));
        r
    });
    let sent = LINK.with(|l| {
        let l = l.borrow();
        let Some(link) = l.as_ref() else {
            return false;
        };
        let arr = js_sys::Float32Array::from(samples);
        post(
            link,
            &ToWorker::Live {
                req,
                source_rate: rate,
                at,
            },
            Some((attach::SAMPLES, &arr)),
        );
        true
    });
    sent.then_some(req)
}

/// Send the newest sound of the microphone for a reading.
fn send_mic(state: AppState, now: f64) {
    let Some((samples, rate)) = mic_audio(state) else {
        return;
    };
    let heard = MicWindow {
        gen: state.mic.processing_gen().get_untracked(),
        rate,
        end_s: crate::audio::mic_backend::live_buffer_end_secs(&state),
    };
    let audio = Audio {
        from: 0,
        len: samples.len() as u64,
        at: None,
    };
    if let Some(req) = send(&samples, rate, audio, None, now) {
        REQ_MIC.with(|m| m.set(Some((req, heard))));
        crate::birds_heard::sent(req, state.live_entry_untracked(), samples, rate);
    }
}

/// The mic is on while another file is open: its sound is read for the list of
/// birds heard alone. The paused reading of the open file goes first.
fn read_mic_behind(state: AppState, gen: u32, now: f64) {
    let lists = USERS.with(|u| u.get()) & (LIVE_VIEW | BIRDS_BOX | BIRDS_LIST) != 0;
    if !lists || !state.sound_in_untracked() || state.mic_shown_untracked() {
        return;
    }
    if !worker_ready() {
        if on_device(state) {
            need_model(state, gen, now);
        }
        return;
    }
    let model = active();
    let busy = IN_FLIGHT.with(|f| f.get().is_some_and(|(_, t)| now - t < model.lost_after_ms));
    if busy || now - LAST_SENT.with(|l| l.get()) < model.min_gap_ms {
        return;
    }
    // The views have the open file's rate.
    let shown = RATE.with(|r| r.get());
    send_mic(state, now);
    RATE.with(|r| r.set(shown));
}

/// Take the reading of another track off the views, when another track was opened
/// since the last call.
fn clear_other_track(state: AppState) {
    let open = state.current_file_id();
    if OPEN.with(|o| o.replace(open)) == open {
        return;
    }
    let of_open = match file_shown() {
        Some((channels, _)) => Some(channels.file) == open,
        None => {
            MIC_TRACK.with(|t| t.get()) == open
                || state.timeline.active().with_untracked(Option::is_some)
        }
    };
    if !of_open && reading_shown() {
        clear_shown(state);
    }
}

async fn run_loop(state: AppState, mut gen: u32) {
    let mut was_playing = false;
    loop {
        clear_other_track(state);
        if sound_on(state) {
            clear_other_sound(state);
        }
        // Another model to show: at the start, for another pick in the tab,
        // and for the map box when the file has another model's results.
        let video = VIDEOS.with(|v| v.get()) > 0;
        let shown = SHOWN.with(|s| s.get());
        if !shown || (!video && wanted(state) != active().method) {
            let Some(next) = show_model(state, gen, wanted(state)).await else {
                return;
            };
            gen = next;
            if !SHOWN.with(|s| s.get()) {
                continue;
            }
            if !place_is_stored(state) {
                need_model(state, gen, now_ms());
            }
        } else {
            crate::web_util::sleep_ms(TICK_MS as i32).await;
        }
        if generation() != gen {
            return;
        }
        let now = now_ms();
        let played = std::mem::replace(
            &mut was_playing,
            state.playback.is_playing().get_untracked(),
        );
        if !sound_on(state) {
            if played {
                // The playhead went on after the last look at it.
                if let Some((w, _)) = playhead_window(state) {
                    note_playing(&w, now);
                }
            }
            classifier::played::stopped();
            stop_filling(state);
            LAST_WINDOW.with(|w| w.set(None));
            // Nothing to read live: the paused reading instead.
            preview_tick(state, gen, now).await;
            if generation() != gen {
                return;
            }
            read_mic_behind(state, gen, now);
            continue;
        }
        if PAUSED_DRAWN.with(|p| p.get()).is_some() {
            // Playback started: take the paused reading off the chart now,
            // before the first live reading.
            draw(state);
        }
        let of_file = playing_window(state);
        match &of_file {
            Some((w, _)) => note_playing(w, now),
            None => classifier::played::stopped(),
        }
        // Less of the file than a step of the grid has played.
        let too_early = of_file.is_none() && !not_of_a_file(state);
        // A request lost (the worker answered with something else) is given up
        // after the model's `lost_after_ms`, so the view never stalls for good.
        let busy = IN_FLIGHT.with(|f| {
            f.get()
                .is_some_and(|(_, t)| now - t < active().lost_after_ms)
        });
        let want_reading = !busy && now - LAST_SENT.with(|l| l.get()) >= active().min_gap_ms;
        let want_spectrum = USERS.with(|u| u.get()) & EXPLORER != 0
            && now - LAST_SPECTRUM.with(|l| l.get()) >= SPECTRUM_GAP_MS;
        if want_spectrum {
            let Some((samples, rate)) = current_audio(state).await else {
                continue;
            };
            if generation() != gen {
                return;
            }
            LAST_SPECTRUM.with(|l| l.set(now));
            // The explorer's spectrum is of the last 3 s whichever model runs.
            let tail = &samples[samples.len().saturating_sub((rate as f64 * 3.0) as usize)..];
            // About 25 Hz per bin for birds, coarser for bats, within 512 to 8192.
            let nfft = ((rate as f64 / 25.0) as usize)
                .next_power_of_two()
                .clamp(512, 8192);
            let psd = oversample_core::dsp::psd::compute_psd(tail, rate, nfft, None);
            let source = of_file.as_ref().map(|(w, _)| w.channels);
            SPECTRUM.with(|s| *s.borrow_mut() = Some(Spectrum { rate, source, psd }));
            if !want_reading {
                crate::live_explorer::draw(state);
            }
        }
        if !want_reading || too_early {
            continue;
        }
        if let Some((w, _)) = &of_file {
            if LAST_WINDOW.with(|l| l.get()) == Some(w.id()) {
                // The window shown last: nothing new yet (a slow playback
                // speed).
                continue;
            }
            let (_, speed) = crate::audio::playback::playhead_began();
            if let Some(r) = stored(state, w.run_key(), w.source_rate, w.start_s, speed) {
                // Shown at the pace the model would be asked, so the strip
                // and the interval on the status line stay as they are.
                LAST_SENT.with(|l| l.set(now));
                LAST_WINDOW.with(|l| l.set(Some(w.id())));
                RATE.with(|l| l.set(w.source_rate));
                MISSING_SINCE.with(|m| m.set(None));
                if r.analysed {
                    classifier::played::analysed();
                } else {
                    classifier::played::read(w.run_key(), w.start_s, r.start_s);
                }
                if r.scores.is_empty() {
                    add_silence(state, w.channels, r.of);
                } else {
                    let mut payload = r.embedding;
                    payload.extend(r.scores);
                    let source = Some(w.channels);
                    add_reading(state, payload, None, (source, Some(r.of)));
                }
                continue;
            }
        }
        if !worker_ready() {
            need_model(state, gen, now);
            continue;
        }
        if state.mic_shown_untracked() {
            LAST_WINDOW.with(|w| w.set(None));
            send_mic(state, now);
            continue;
        }
        let audio = match &of_file {
            Some((w, audio)) => read_audio(state, w, *audio)
                .await
                .map(|samples| (samples, w.source_rate, *audio)),
            None => current_audio(state).await.map(|(samples, rate)| {
                let len = samples.len() as u64;
                let audio = Audio {
                    from: 0,
                    len,
                    at: None,
                };
                (samples, rate, audio)
            }),
        };
        if generation() != gen {
            return;
        }
        let Some((samples, rate, audio)) = audio else {
            continue;
        };
        let window = of_file.map(|(w, _)| w);
        if send(&samples, rate, audio, window, now).is_some() {
            LAST_WINDOW.with(|w| w.set(window.map(|w| w.id())));
        }
    }
}

/// Keep the paused reading and draw it: every class's `scores` for the part
/// `of` the file (s).
fn add_preview(state: AppState, key: PreviewKey, of: (f64, f64), scores: Vec<f32>) {
    let (at, at_umap) = places(&scores);
    PREVIEW.with(|p| {
        *p.borrow_mut() = Some(Preview {
            key,
            of,
            scores,
            at,
            at_umap,
        })
    });
    if !matches!(
        state.classifier.live().get_untracked(),
        LiveStatus::Ready { .. }
    ) {
        set_status(state, READY);
    }
    MISSING_SINCE.with(|m| m.set(None));
    draw(state);
}

/// Where the birds are judged unlikely: for the microphone the place chosen in
/// the Location menu in this week, for a file see [`my_place::of_file`]. The
/// same order as [`current_audio`].
fn flag_place(state: AppState) -> Option<Place> {
    untrack(|| {
        if state.mic_shown_untracked() {
            return my_place::of_live_sound(state);
        }
        let idx = state.library.current_index().get()?;
        (state.library.files()).with(|f| my_place::of_file(state, f.get(idx)?))
    })
}

/// The location list for the marks, when there is a place. The first call for a
/// place starts working it out.
fn flag_scores(state: AppState) -> Option<Arc<Vec<f32>>> {
    location::scores_at(state, flag_place(state)?)
}

/// Put the species of a reading of the live mic in the list of birds heard:
/// those at the minimum confidence or above, and the best match from the score
/// that gives a class a row.
fn note_birds(state: AppState, req: u32, scores: &[f32]) {
    use crate::birds_heard::Match;
    let model = active();
    let Some(labels) = LABELS.with(|l| l.borrow().clone()) else {
        return;
    };
    let min = classifier::min_confidence_untracked(state, model.method);
    let found = top_classes(scores, 10)
        .into_iter()
        .enumerate()
        .filter(|&(i, (_, s))| s >= min || (i == 0 && s >= model.row_min))
        .filter_map(|(_, (class, score))| {
            let label = labels.get(class)?.clone();
            (label.is_species && !label.is_sound).then_some(Match { label, score })
        })
        .collect();
    let place = untrack(|| my_place::of_live_sound(state));
    let flags = place.and_then(|p| location::scores_at(state, p));
    crate::birds_heard::note(req, (model.method, model.window_s), min, found, |label| {
        (flags.as_ref())
            .and_then(|s| location::unlikely_in(s, label))
            .unwrap_or(false)
    });
}

/// Keep a reading of the live mic for the results of the recording that is, or
/// can be, made from this sound (`classifier::mic_readings`). Not when only the
/// map box or the Live explorer asked for it, as with a file ([`keep`]).
fn keep_for_recording(state: AppState, heard: MicWindow, top: Vec<Score>, embedding: &[f32]) {
    if USERS.with(|u| u.get()) & (LIVE_VIEW | BIRDS_BOX | BIRDS_LIST) == 0 {
        return;
    }
    let method = active().method;
    let reading = classifier::mic_readings::MicReading {
        method,
        source_rate: heard.rate,
        start_s: heard.end_s - method.window_secs(),
        end_s: heard.end_s,
        top,
        embedding: embedding.to_vec(),
    };
    classifier::mic_readings::add(heard.gen, reading, state.recording_now_untracked());
}

/// Add a reading to the history and draw it. `model_ms` is the model's time
/// for it, `None` for a stored reading. `source` is the file it is of, if any,
/// and `of` the part of the file of a stored reading.
fn add_reading(
    state: AppState,
    payload: Vec<f32>,
    model_ms: Option<f64>,
    (source, of): (Option<MeasuredChannels>, Option<(f64, f64)>),
) {
    let t = now_ms();
    let model = active();
    let (embedding, scores) = payload.split_at(model.embedding_len);
    let scores = scores.to_vec();
    let embedding = embedding.to_vec();
    let (at, at_umap) = places(&scores);
    let pc = PCS.with(|p| {
        p.borrow()
            .as_ref()
            .map_or_else(Vec::new, |p| p.percentiles(&embedding))
    });
    let last = LAST_READING.with(|l| l.replace(t));
    if last > 0.0 && t - last < model.lost_after_ms {
        INTERVAL.with(|i| {
            let prev = i.get();
            i.set(if prev == 0.0 {
                t - last
            } else {
                prev * 0.8 + (t - last) * 0.2
            })
        });
    }
    // The explorer keeps BirdNET's readings only: its views and texts are
    // BirdNET's. With Perch running it shows the spectrum alone.
    if USERS.with(|u| u.get()) & EXPLORER != 0 && model.method == Method::BirdNet {
        SESSION.with(|ss| {
            let mut ss = ss.borrow_mut();
            if let Some(last) = ss.back_mut() {
                if of.is_some() && (last.source, last.of) == (source, of) {
                    // The same stored window as the last time: one point.
                    last.t = t;
                    return;
                }
                last.scores = None;
            }
            ss.push_back(SessionPoint {
                t,
                embedding: embedding.clone(),
                top: top_classes(&scores, 5),
                scores: Some(scores.clone()),
                source,
                of,
            });
            while ss.len() > SESSION_MAX {
                ss.pop_front();
            }
        });
    }
    SILENT.with(|s| s.set(None));
    HISTORY.with(|h| {
        let mut h = h.borrow_mut();
        h.push_back(Reading {
            t,
            scores,
            source,
            of,
            at,
            at_umap,
            pc,
        });
        while h.front().is_some_and(|r| t - r.t > HISTORY_S * 1000.0) {
            h.pop_front();
        }
    });
    let interval_ms = INTERVAL.with(|i| i.get());
    // Round so the status line changes rarely.
    let interval_ms = (interval_ms / 50.0).round() * 50.0;
    let model_ms = match model_ms {
        Some(ms) => (ms / 10.0).round() * 10.0,
        None => match state.classifier.live().get_untracked() {
            LiveStatus::Ready { model_ms, .. } => model_ms,
            _ => 0.0,
        },
    };
    let status = LiveStatus::Ready {
        interval_ms,
        model_ms,
    };
    set_status(state, status);
    draw(state);
    crate::live_explorer::draw(state);
}

/// Show that the stored window of the part `of` the file `source` (s) is
/// digital silence. The charts keep the readings before it.
fn add_silence(state: AppState, source: MeasuredChannels, of: (f64, f64)) {
    SILENT.with(|s| s.set(Some((source, of))));
    if !matches!(
        state.classifier.live().get_untracked(),
        LiveStatus::Ready { .. }
    ) {
        set_status(state, READY);
    }
    draw(state);
}

/// Cosine distance between two embeddings: 0 for the same direction, 1 for
/// unrelated, up to 2 for opposite.
pub fn cosine_distance(a: &[f32], b: &[f32]) -> f32 {
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        return 1.0;
    }
    1.0 - dot / (na.sqrt() * nb.sqrt())
}

/// The marker's map position: the score-weighted mean of the top classes near
/// the top class, as the species map places a window.
pub fn place(scores: &[f32], map: &[Option<(f32, f32)>], radius: f32) -> Option<(f32, f32)> {
    let top = top_classes(scores, PLACE_TOP);
    let &(c1, _) = top.first()?;
    let (x1, y1) = (*map.get(c1)?)?;
    let (mut sx, mut sy, mut sw) = (0.0f32, 0.0f32, 0.0f32);
    for &(c, s) in &top {
        let Some(&Some((x, y))) = map.get(c) else {
            continue;
        };
        if ((x - x1).powi(2) + (y - y1).powi(2)).sqrt() > radius {
            continue;
        }
        sx += x * s;
        sy += y * s;
        sw += s;
    }
    Some(if sw > 0.0 {
        (sx / sw, sy / sw)
    } else {
        (x1, y1)
    })
}

/// The `n` highest scores, highest first.
pub fn top_classes(scores: &[f32], n: usize) -> Vec<(usize, f32)> {
    let mut top: Vec<(usize, f32)> = Vec::with_capacity(n + 1);
    for (i, &s) in scores.iter().enumerate() {
        if top.len() < n || s > top[top.len() - 1].1 {
            let at = top.partition_point(|&(_, t)| t >= s);
            top.insert(at, (i, s));
            top.truncate(n);
        }
    }
    top
}

thread_local! {
    /// [`stored_pc_hist`]'s last answer, with what it was made from: the
    /// run's key and how many windows and embedding values there
    /// were. The rows of a long file are too much work to repeat several
    /// times a second while it plays.
    #[allow(clippy::type_complexity)]
    static PC_HIST_CACHE: RefCell<Option<((classifier::RunKey, usize, usize), Rc<Vec<Vec<f32>>>)>> =
        const { RefCell::new(None) };
}

/// Every kept window of the run `run_key`, as its start in seconds and then its
/// percentile on each component: `[12.0, p1, p2, ...]`, in time order. Empty
/// without components, or before there are results.
fn stored_pc_hist(state: AppState, run_key: classifier::RunKey) -> Rc<Vec<Vec<f32>>> {
    let Some(pcs) = PCS.with(|p| p.borrow().clone()) else {
        return Rc::new(Vec::new());
    };
    state.classifier.results().with_untracked(|m| {
        let Some(run) = m.get(&run_key) else {
            return Rc::new(Vec::new());
        };
        state.classifier.embeddings().with_untracked(|e| {
            let e = e.get(&run_key).map_or(&[][..], |v| &v[..]);
            let key = (run_key, run.windows.len(), e.len());
            if let Some(rows) = PC_HIST_CACHE.with(|c| {
                c.borrow()
                    .as_ref()
                    .filter(|(k, _)| *k == key)
                    .map(|(_, rows)| rows.clone())
            }) {
                return rows;
            }
            let class_rows = pc_rows(model_for(run_key.1));
            let by_slot = classifier::percentiles::by_slot(run_key, class_rows, e, &pcs);
            let rows: Vec<Vec<f32>> = run
                .windows
                .iter()
                .filter_map(|w| {
                    let percentiles = by_slot.get(w.slot as usize)?;
                    let mut row = vec![round3(w.start_s as f32)];
                    row.extend(percentiles.iter().copied().map(round3));
                    Some(row)
                })
                .collect();
            let rows = Rc::new(rows);
            PC_HIST_CACHE.with(|c| *c.borrow_mut() = Some((key, rows.clone())));
            rows
        })
    })
}

fn draw(state: AppState) {
    draw_view(state, paused_view(state, || preview_key(state)));
}

/// Draw, with `view` the pause's part of the chart (see [`PausedView`]).
fn draw_view(state: AppState, view: PausedView) {
    // The Call detection tab has only the names ([`readout`]).
    let no_chart = charts().next().is_none();
    if no_chart && !live_view_on() {
        return;
    }
    let main = chart();
    let with_components = main.is_some();
    let model = active();
    let min = classifier::min_confidence_untracked(state, model.method);
    if let Some(fresh) = classifier::cached_method_labels(model.method) {
        let replaced = LABELS.with(|l| {
            let mut l = l.borrow_mut();
            let old = l.as_ref().is_some_and(|l| !Arc::ptr_eq(l, &fresh));
            if old {
                *l = Some(fresh);
            }
            old
        });
        if replaced {
            // English names came in after the start (Perch's labels): send
            // the map's species again, with the new names.
            for el in charts() {
                let _ = js_sys::Reflect::set(&el, &"__liveSpecies".into(), &JsValue::FALSE);
            }
        }
    }
    let labels = LABELS.with(|l| l.borrow().clone());
    let name = |c: usize| -> String {
        labels
            .as_ref()
            .and_then(|l| l.get(c))
            .map_or_else(|| format!("Class {c}"), |l| l.common.clone())
    };
    // "Unlikely here" flags, by class.
    let flags = flag_scores(state);
    let unlikely = |c: usize| -> bool {
        flags
            .as_ref()
            .zip(labels.as_ref().and_then(|l| l.get(c)))
            .and_then(|(s, l)| location::unlikely_in(s, l))
            .unwrap_or(false)
    };
    FLAGS_DRAWN.with(|f| f.set(flags.is_some()));
    let shown = view.flatten();
    // Paused, with the paused reading not in yet: the live reading from
    // before the pause is hidden, so it is not taken for the play start.
    let pending = matches!(view, Some(None));
    let was_shown = PAUSED_DRAWN.with(|p| p.replace(view)).flatten();
    PICKED_DRAWN.with(|p| p.set(shown.is_some() && shown == PICKED_KEY.with(|p| p.get())));
    // The paused reading: its top classes and its place on both layouts.
    let preview = shown.and_then(|_| {
        PREVIEW.with(|p| {
            let p = p.borrow();
            let p = p.as_ref()?;
            let (x, y) = p.at.unwrap_or((0.0, 0.0));
            let (ux, uy) = p.at_umap.or(p.at).unwrap_or((0.0, 0.0));
            let s = top_classes(&p.scores, 1).first().map_or(0.0, |t| t.1);
            Some((
                p.scores.clone(),
                // No place on the map (the map file did not load): text only.
                p.at.map(|_| {
                    serde_json::json!({
                        "x": round3(x), "y": round3(y), "ux": round3(ux), "uy": round3(uy),
                        "s": round3(s),
                    })
                }),
                p.of,
            ))
        })
    });
    let mut shown_readout = None;
    let json = HISTORY.with(|h| {
        let h = h.borrow();
        // Nothing heard and no paused reading: nothing to draw, unless a
        // reading is on the chart and has to go.
        let drawn = HISTORY_DRAWN.with(|d| d.replace(!h.is_empty()));
        if h.is_empty() && preview.is_none() && was_shown.is_none() && !pending && !drawn {
            return None;
        }
        let now = h.back().map_or(0.0, |r| r.t);
        let top_scores = match &preview {
            Some(p) => p.0.as_slice(),
            None if pending => &[],
            None => h.back().map_or(&[][..], |r| r.scores.as_slice()),
        };
        let top_kept: Vec<(usize, f32)> = top_classes(top_scores, 3)
            .into_iter()
            .enumerate()
            .filter(|&(i, (_, s))| i == 0 || s >= 0.05)
            .map(|(_, t)| t)
            .collect();
        let top: Vec<_> = top_kept
            .iter()
            .map(|&(c, s)| (name(c), round3(s), unlikely(c)))
            .collect();
        // The part of the file the reading shown is of, when it is a paused
        // reading or a stored one.
        let of = match &preview {
            Some(p) => Some(p.2),
            None if pending => None,
            None => h.back().and_then(|r| r.of),
        };
        // The same classes for the tab's rows, which need the scientific
        // name (for the pin) as well.
        shown_readout = (!top_kept.is_empty() || preview.is_some()).then(|| Readout {
            method: model.method,
            top: top_kept
                .iter()
                .map(|&(c, s)| {
                    let label = labels.as_ref().and_then(|l| l.get(c));
                    ReadoutClass {
                        class: c as u16,
                        common: name(c),
                        scientific: label.map_or_else(String::new, |l| l.scientific.clone()),
                        is_species: label.is_some_and(|l| l.is_species),
                        score: round3(s),
                        unlikely: unlikely(c),
                    }
                })
                .collect(),
            range: of,
            picked: shown.is_some() && shown == PICKED_KEY.with(|p| p.get()),
            nearest: shown
                .zip(preview.as_ref())
                .is_some_and(|(key, p)| (p.2 .0 - key.1 as f64 / 1000.0).abs() > 0.01),
            ultrasonic: RATE.with(|r| r.get()) >= ULTRASONIC_RATE,
        });
        if no_chart {
            return None;
        }
        let ago = |r: &Reading| round3(((r.t - now) / 1000.0) as f32);
        let trail = trail_of(&h);
        // Each reading's percentile on each component, as the mean of the
        // last few readings so a line does not jump from one reading to the
        // next: [secondsAgo, p1, p2, ...].
        let readings: Vec<&Reading> = h.iter().collect();
        let pc_hist: Vec<Vec<f32>> = (0..readings.len())
            .filter(|&i| with_components && !readings[i].pc.is_empty())
            .map(|i| {
                let from = (i + 1).saturating_sub(model.pc_smooth);
                let group: Vec<&Reading> = readings[from..=i]
                    .iter()
                    .copied()
                    .filter(|r| r.pc.len() == readings[i].pc.len())
                    .collect();
                let mut row = vec![ago(readings[i])];
                for k in 0..readings[i].pc.len() {
                    let sum: f32 = group.iter().map(|r| r.pc[k]).sum();
                    row.push(round3(sum / group.len() as f32));
                }
                row
            })
            .collect();
        // For a file, the values kept for all its windows instead: the
        // graphs are then a fixed picture of the whole recording, with a
        // marker at the place shown (the paused reading's window, or the
        // window ending at the playhead). Only the microphone's graphs move.
        let file_at = match shown {
            Some(key) => Some((key.0, of.map_or(key.1 as f64 / 1000.0, |of| of.0))),
            None if !pending && state.playback.is_playing().get_untracked() => {
                state.current_file_id().map(|id| {
                    let t = state.playback.playhead_time().get_untracked();
                    let from = of.map_or(t - model.window_s, |of| of.0);
                    (measured_untracked(state, id), from.max(0.0))
                })
            }
            None => None,
        };
        let file_len = file_at.and_then(|(channels, _)| {
            state.library.files().with_untracked(|f| {
                f.iter()
                    .find(|f| f.id == channels.file)
                    .map(|f| f.audio.duration_secs)
            })
        });
        // The graphs' time range and the place shown on it, in the rows'
        // seconds: the recording and a time in it, or the history and now.
        let (pc_hist, pc_span, pc_at) = match (file_at, file_len) {
            (Some((channels, at)), Some(len)) if with_components && len > 0.0 => (
                stored_pc_hist(state, (channels, model.method)),
                (0.0, len),
                at,
            ),
            _ if pending => (Rc::new(Vec::new()), (-HISTORY_S, 0.0), 0.0),
            _ => (Rc::new(pc_hist), (-HISTORY_S, 0.0), 0.0),
        };
        // The value at the place shown: the row nearest to it.
        let pc: Vec<f32> = pc_hist
            .iter()
            .min_by(|a, b| {
                (a[0] as f64 - pc_at)
                    .abs()
                    .total_cmp(&(b[0] as f64 - pc_at).abs())
            })
            .map_or_else(Vec::new, |r| r[1..].to_vec());
        Some(serde_json::json!({
            "pc": pc,
            "pcHist": &*pc_hist,
            "pcSpan": [pc_span.0, pc_span.1],
            "pcAt": pc_at,
            // The graphs are of a file's kept windows.
            "fileAt": file_at.is_some(),
            "min": min,
            "top": top,
            "trail": trail,
            "heard": !h.is_empty(),
            "preview": preview.as_ref().map(|p| serde_json::json!({
                "at": p.1,
                "range": format!(
                    "{} to {}",
                    format_time_display(p.2 .0, 1),
                    format_time_display(p.2 .1, 1)
                ),
                "picked": shown == PICKED_KEY.with(|p| p.get()),
            })),
            "pending": pending,
            "ultrasonic": RATE.with(|r| r.get()) >= ULTRASONIC_RATE,
            "model": model_json(model),
        }))
    });
    if let Some((_, of)) = SILENT.with(|s| s.get()) {
        if preview.is_none() && !pending {
            shown_readout = Some(Readout {
                method: model.method,
                top: Vec::new(),
                range: Some(of),
                picked: false,
                nearest: false,
                ultrasonic: false,
            });
        }
    }
    set_readout(shown_readout);
    let Some(json) = json else { return };
    // The species are sent to an element once.
    let has_species = |el: &web_sys::HtmlElement| {
        js_sys::Reflect::get(el, &"__liveSpecies".into()).is_ok_and(|v| v.is_truthy())
    };
    let species = MAP
        .with(|m| m.borrow().clone())
        .filter(|_| charts().any(|el| !has_species(&el)));
    let texts = species.map(|m| species_texts(&m, labels.as_deref()));
    let (species_json, places_json, pc_json) = match texts {
        Some(t) => (Some(t.species), Some(t.places), Some(t.components)),
        None => (None, None, None),
    };
    let str_or_null = |s: Option<String>| s.map_or(JsValue::NULL, |s| JsValue::from_str(&s));
    let json = JsValue::from_str(&json.to_string());
    let species_json = str_or_null(species_json);
    let (pc_json, places_json) = (str_or_null(pc_json), str_or_null(places_json));
    for el in charts() {
        let (species, pcs) = if has_species(&el) {
            (&JsValue::NULL, &JsValue::NULL)
        } else if main.as_ref() == Some(&el) {
            (&species_json, &pc_json)
        } else {
            (&species_json, &places_json)
        };
        call("update", &[&el, &json, species, pcs]);
    }
}

/// What `live-embedding.js` is sent once for each element, as json.
struct SpeciesTexts {
    /// Place on the t-SNE layout, name and scientific name of each species.
    species: String,
    /// The species' places on the UMAP layout and no components, for the map
    /// box.
    places: String,
    /// The same with the components.
    components: String,
}

/// The species with a place on the map `m`.
fn species_texts(m: &[Option<(f32, f32)>], labels: Option<&Vec<SpeciesLabel>>) -> SpeciesTexts {
    let model = active();
    let pcs = PCS.with(|p| p.borrow().clone());
    let kept: Vec<usize> = (0..m.len()).filter(|&i| m[i].is_some()).collect();
    let species: Vec<_> = kept
        .iter()
        .map(|&i| {
            let (x, y) = m[i].expect("kept");
            let label = labels.and_then(|l| l.get(i));
            let name = label.map_or_else(|| format!("Class {i}"), |l| l.common.clone());
            let sci = label.map_or_else(String::new, |l| l.scientific.clone());
            (round3(x), round3(y), name, sci)
        })
        .collect();
    // The UMAP places and each component's ranks, in the same order as the
    // points. Either can be missing (its file did not load).
    let umap: Option<Vec<(f32, f32)>> = PC_UMAP.with(|u| {
        u.borrow().as_ref().map(|u| {
            kept.iter()
                .map(|&i| {
                    let (x, y) = u.get(i).copied().flatten().unwrap_or((0.0, 0.0));
                    (round3(x), round3(y))
                })
                .collect()
        })
    });
    let (variance, ranks) = pcs.as_ref().map_or((Vec::new(), Vec::new()), |p| {
        let ranks: Vec<Vec<u8>> = p
            .ranks
            .iter()
            .map(|r| {
                kept.iter()
                    .map(|&i| r.get(i).copied().unwrap_or(0))
                    .collect()
            })
            .collect();
        (p.variance.clone(), ranks)
    });
    let rows = pc_rows(model);
    SpeciesTexts {
        species: serde_json::json!(species).to_string(),
        places: serde_json::json!({
            "variance": [], "ranks": [], "basis": "rows", "umap": umap, "ends": [],
        })
        .to_string(),
        components: serde_json::json!({
            "variance": variance,
            "ranks": ranks,
            "basis": if rows { "rows" } else { "recordings" },
            "umap": umap,
            "ends": if rows { model.pc_ends } else { &[] },
        })
        .to_string(),
    }
}

/// The readings of the trail's length, oldest first: the place on the t-SNE
/// layout, seconds from the newest, the top score and the place on the UMAP
/// layout.
fn trail_of(h: &VecDeque<Reading>) -> Vec<(f32, f32, f32, f32, f32, f32)> {
    let now = h.back().map_or(0.0, |r| r.t);
    h.iter()
        .filter(|r| now - r.t <= TRAIL_S * 1000.0)
        .filter_map(|r| {
            let (x, y) = r.at?;
            let s = top_classes(&r.scores, 1).first().map_or(0.0, |t| t.1);
            // The UMAP place follows; the t-SNE place stands in for it when
            // the UMAP file did not load.
            let (ux, uy) = r.at_umap.unwrap_or((x, y));
            Some((
                round3(x),
                round3(y),
                round3(((r.t - now) / 1000.0) as f32),
                round3(s),
                round3(ux),
                round3(uy),
            ))
        })
        .collect()
}

fn model_json(model: &LiveModel) -> serde_json::Value {
    serde_json::json!({
        "name": model.name,
        "hearing": model.hearing,
        // Trail jumps longer than this are not joined: the placement radius
        // on each layout.
        "jump": [model.map.radius, model.umap_radius],
    })
}

/// The map box's text.
#[derive(Clone, Default)]
pub struct Facts {
    pub text: String,
    pub grade: Grade,
}

/// How the map box's text is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grade {
    /// A match at the minimum confidence or above.
    Sure,
    /// A match below it: grey, with "low" after it.
    Low,
    /// No match: grey.
    #[default]
    None,
}

/// The text for a reading's best class and its score, with the minimum
/// confidence `min`.
pub fn facts(best: Option<(&str, f32)>, ultrasonic: bool, min: f32) -> Facts {
    let (text, grade) = match best {
        Some((_, score)) if ultrasonic && score < min => (NO_BIRDS.to_string(), Grade::None),
        Some((name, score)) => (
            format!(
                "Best match: {name}, {}",
                crate::classifier::summary::confidence_text(score, min)
            ),
            if score >= min { Grade::Sure } else { Grade::Low },
        ),
        None if ultrasonic => (NO_BIRDS.to_string(), Grade::None),
        None => ("No match".to_string(), Grade::None),
    };
    Facts { text, grade }
}

const NO_BIRDS: &str = "No bird sounds. BirdNET uses sound up to 15\u{a0}kHz only.";

/// Where the marker goes on the t-SNE and on the UMAP layout for `scores`.
#[allow(clippy::type_complexity)]
fn places(scores: &[f32]) -> (Option<(f32, f32)>, Option<(f32, f32)>) {
    let model = active();
    let on = |map: &RefCell<Option<Arc<Vec<Option<(f32, f32)>>>>>, radius| {
        map.borrow().as_ref().and_then(|m| place(scores, m, radius))
    };
    (
        MAP.with(|m| on(m, model.map.radius)),
        PC_UMAP.with(|m| on(m, model.umap_radius)),
    )
}

// ── The map in an MP4 export (`components::pip::video`) ──────────────────

/// Waits until the map can be drawn for a video of `file` from `range.0` to
/// `range.1` seconds, with the map box open: until its model has loaded, or
/// only its names and maps when stored readings cover the range. `speed` is
/// the video's, as a multiple of normal speed. The map stays the same model's
/// while the value returned is there. An error says why it cannot. Never
/// downloads anything.
pub async fn ready_for_video(
    state: AppState,
    file: &crate::state::LoadedFile,
    range: (f64, f64),
    speed: f64,
) -> Result<KeepModel, String> {
    // A reading on screen can be of a model without results for the file,
    // from before another one's Analyse: the video is made from the results.
    if wanted_for_video(state, file, range, speed) {
        clear_readings(state);
    }
    let mut waited_ms = 0;
    while !state.export.cancel().get_untracked() {
        let name = active().name;
        let shown = SHOWN.with(|s| s.get()) && wanted(state) == active().method;
        if shown && DATA_FOR.with(|d| d.get()).is_none() {
            return Err(match state.classifier.live().get_untracked() {
                LiveStatus::Failed(e) => format!("{name} stopped ({e})"),
                _ => format!("{name} is not downloaded"),
            });
        }
        if shown {
            if worker_ready() || range_is_stored(state, file, range, speed) {
                return Ok(KeepModel::new());
            }
            if let Some(e) = BROKEN.with(|b| b.borrow().clone()) {
                return Err(format!("{name} stopped ({e})"));
            }
            if !on_device(state) {
                return Err(format!("{name} is not downloaded"));
            }
            need_model(state, generation(), now_ms());
            state
                .export
                .status()
                .set(Some(format!("Loading {name}\u{2026}")));
        } else if waited_ms > 10_000 {
            return Err(format!("{name} is not running"));
        } else {
            // It looks for the model's files, or starts again.
            waited_ms += TICK_MS;
        }
        crate::web_util::sleep_ms(TICK_MS as i32).await;
    }
    Err(format!("{} is not running", active().name))
}

/// True when the map box is alone, the model on screen lacks readings for a
/// video of `file` from `range.0` to `range.1` seconds, and another model has
/// analysed all of the file.
fn wanted_for_video(
    state: AppState,
    file: &crate::state::LoadedFile,
    range: (f64, f64),
    speed: f64,
) -> bool {
    let channels = measured_untracked(state, file.id);
    let shown = MODEL.with(|m| m.get());
    USERS.with(|u| u.get()) == MAP_BOX
        && !range_is_stored(state, file, range, speed)
        && state.classifier.results().with_untracked(|m| {
            m.iter().any(|((c, method), run)| {
                *c == channels
                    && *method != shown
                    && method.info().live_model.is_some()
                    && run.whole_file
                    && run.source_rate == file.audio.sample_rate
            })
        })
}

/// True when a video of `file` from `range.0` to `range.1` seconds, at `speed`
/// times normal speed, needs no reading that is not stored.
fn range_is_stored(
    state: AppState,
    file: &crate::state::LoadedFile,
    range: (f64, f64),
    speed: f64,
) -> bool {
    let (rate, total) = (file.audio.sample_rate, file.audio.source.total_samples());
    let (channels, method) = (measured_untracked(state, file.id), active().method);
    let mut at = range.0;
    loop {
        let window = window_before(channels, method, rate, total, at.min(range.1));
        let stored = window.is_none_or(|(w, _)| {
            classifier::played::stored_times(state, w.run_key(), rate, w.start_s, speed).is_some()
        });
        if !stored {
            return false;
        }
        if at >= range.1 {
            return true;
        }
        at += classifier::played::GRID_S;
    }
}

/// The map for one moment of a video.
pub struct VideoMap {
    /// What `live-embedding.js` draws.
    pub json: String,
    /// The text under the map.
    pub facts: Facts,
}

/// The readings of a video: of the window that ends at the playhead, as while
/// the file plays, and from the stored ones where there are any. What the
/// model reads goes neither into the file's results nor on the map on screen,
/// but is kept for the next time (`played::keep_apart`).
pub struct VideoReadings {
    channels: MeasuredChannels,
    /// The video's, as a multiple of normal speed.
    speed: f64,
    history: VecDeque<Reading>,
    /// The window asked for last.
    last_window: Option<FileWindow>,
    /// The start of the last window with a reading, when it is not one of
    /// Analyse's.
    last_read: Option<f64>,
    _keep: KeepModel,
}

/// While one of these is there, the map on screen does not change to another
/// model, which a video being made uses too.
pub struct KeepModel(());

impl KeepModel {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        VIDEOS.with(|v| v.set(v.get() + 1));
        Self(())
    }
}

impl Drop for KeepModel {
    fn drop(&mut self) {
        VIDEOS.with(|v| v.set(v.get().saturating_sub(1)));
    }
}

impl VideoReadings {
    pub fn new(state: AppState, file: &crate::state::LoadedFile, speed: f64) -> Self {
        Self {
            channels: measured_untracked(state, file.id),
            speed,
            history: VecDeque::new(),
            last_window: None,
            last_read: None,
            _keep: KeepModel::new(),
        }
    }

    /// The window starting at `start_s` has a reading.
    fn read(&mut self, key: classifier::RunKey, start_s: f64) {
        let from = self.last_read.replace(start_s).unwrap_or(start_s);
        classifier::played::read_through(key, from, start_s, self.speed);
    }

    /// The map at `now` ms of the video, when it has changed. `focus` has the
    /// playhead's place in the file.
    pub async fn step(
        &mut self,
        state: AppState,
        focus: &crate::pip::focus::Focus,
        now: f64,
    ) -> Option<VideoMap> {
        let model = active();
        // A ms less: the frames' times are a hair to either side of it.
        if self
            .history
            .back()
            .is_some_and(|r| now - r.t < model.min_gap_ms - 1.0)
        {
            return None;
        }
        let rate = focus.key.rate;
        let (window, audio) =
            window_before(self.channels, model.method, rate, focus.end, focus.at_s)?;
        let last = self.last_window.replace(window);
        if last.is_some_and(|w| w.id() == window.id()) {
            return None;
        }
        let key = window.run_key();
        let (scores, of) = match stored(state, key, rate, window.start_s, self.speed) {
            Some(r) => {
                if r.analysed {
                    self.last_read = None;
                } else {
                    self.read(key, r.start_s);
                }
                (r.scores, Some(r.of))
            }
            None => {
                let samples = read_audio(state, &window, audio).await?;
                let (payload, top) = ask(state, &samples, rate, audio.at).await?;
                let (embedding, scores) = payload.split_at_checked(model.embedding_len)?;
                if samples.len() as u64 == audio.len {
                    classifier::played::keep_apart(classifier::played::Reading {
                        channels: self.channels,
                        method: model.method,
                        source_rate: rate,
                        start_s: window.start_s,
                        end_s: window.end_s,
                        top,
                        embedding: embedding.to_vec(),
                    });
                    self.read(key, window.start_s);
                }
                (scores.to_vec(), None)
            }
        };
        // Digital silence: the map stays as it was.
        if scores.is_empty() {
            return None;
        }
        let (at, at_umap) = places(&scores);
        self.history.push_back(Reading {
            t: now,
            scores,
            source: Some(self.channels),
            of,
            at,
            at_umap,
            pc: Vec::new(),
        });
        while self
            .history
            .front()
            .is_some_and(|r| now - r.t > HISTORY_S * 1000.0)
        {
            self.history.pop_front();
        }
        let ultrasonic = rate >= ULTRASONIC_RATE;
        let scores = self.history.back().map_or(&[][..], |r| &r.scores);
        let best = top_classes(scores, 1).first().copied();
        let min = classifier::min_confidence_untracked(state, model.method);
        let name = best.map_or(String::new(), |(c, _)| class_name(c));
        Some(VideoMap {
            json: video_json(state, trail_of(&self.history), ultrasonic),
            facts: facts(best.map(|(_, s)| (name.as_str(), s)), ultrasonic, min),
        })
    }
}

/// The model's answer for `samples` (the embedding with every class's score
/// after it, and the top classes), or `None` without one: no answer in the
/// model's time, or the export was cancelled.
async fn ask(
    state: AppState,
    samples: &[f32],
    rate: u32,
    at: Option<u32>,
) -> Option<(Vec<f32>, Vec<Score>)> {
    let (tx, mut rx) = oneshot::channel();
    let req = post_live(samples, rate, at)?;
    VIDEO_REQ.with(|r| *r.borrow_mut() = Some((req, tx)));
    let sent = now_ms();
    loop {
        match rx.try_recv() {
            Ok(Some(answer)) => return Some(answer),
            Ok(None) => {}
            Err(_) => return None,
        }
        if now_ms() - sent > active().lost_after_ms || state.export.cancel().get_untracked() {
            VIDEO_REQ.with(|r| r.take());
            return None;
        }
        crate::web_util::sleep_ms(4).await;
    }
}

fn video_json(
    state: AppState,
    trail: Vec<(f32, f32, f32, f32, f32, f32)>,
    ultrasonic: bool,
) -> String {
    let model = active();
    serde_json::json!({
        "pc": [],
        "pcHist": [],
        "pcSpan": [-HISTORY_S, 0.0],
        "pcAt": 0.0,
        "fileAt": false,
        "min": classifier::min_confidence_untracked(state, model.method),
        "top": [],
        "heard": !trail.is_empty(),
        "trail": trail,
        "preview": null,
        "pending": false,
        "ultrasonic": ultrasonic,
        "model": model_json(model),
    })
    .to_string()
}

/// The map before the video's first reading: the species alone.
pub fn no_reading_for_video(state: AppState) -> String {
    video_json(state, Vec::new(), false)
}

/// The species and their places, for the first `update` of a video's map.
pub fn species_for_video() -> Option<(JsValue, JsValue)> {
    let m = MAP.with(|m| m.borrow().clone())?;
    let labels = LABELS.with(|l| l.borrow().clone());
    let texts = species_texts(&m, labels.as_deref());
    Some((texts.species.into(), texts.places.into()))
}

/// Shows on the map `el` the part that the map box on screen shows.
pub fn copy_map_view(el: &web_sys::HtmlElement) {
    if let Some(from) = MAP_BOX_EL.with(|c| c.borrow().clone()) {
        call("copyView", &[&from, el]);
    }
}

fn round3(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// Call `oversampleLiveEmbedding.<name>(args...)`.
pub fn call(name: &str, args: &[&JsValue]) -> Option<JsValue> {
    crate::web_util::call_js("oversampleLiveEmbedding", name, args)
}

/// Labels for the view's text, shared so the status line and the chart agree.
pub fn labels() -> Option<Arc<Vec<SpeciesLabel>>> {
    LABELS.with(|l| l.borrow().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_classes_in_order() {
        let t = top_classes(&[0.1, 0.9, 0.5, 0.7], 3);
        assert_eq!(t, vec![(1, 0.9), (3, 0.7), (2, 0.5)]);
    }

    #[test]
    fn place_ignores_far_classes() {
        let map = [Some((0.0, 0.0)), Some((0.1, 0.0)), Some((0.9, 0.9))];
        let (x, y) = place(&[0.8, 0.8, 0.8], &map, BIRDNET_MAP.radius).unwrap();
        assert!((x - 0.05).abs() < 1e-6 && y == 0.0, "{x} {y}");
    }

    #[test]
    fn quantile_interpolation() {
        let q = [0.0, 1.0, 2.0];
        assert_eq!(interp_quantile(&q, -1.0), 0.0);
        assert_eq!(interp_quantile(&q, 3.0), 1.0);
        assert!((interp_quantile(&q, 0.5) - 0.25).abs() < 1e-6);
        assert!((interp_quantile(&q, 1.5) - 0.75).abs() < 1e-6);
    }

    #[test]
    fn preview_window_starts_at_play_start() {
        assert_eq!(preview_window(12.4, 60.0, 3.0), (12.4, 15.4));
        assert_eq!(preview_window(0.0, 60.0, 3.0), (0.0, 3.0));
        assert_eq!(preview_window(12.5, 60.0, 5.0), (12.5, 17.5));
    }

    #[test]
    fn preview_window_near_the_end_is_the_last_window() {
        assert_eq!(preview_window(59.0, 60.0, 3.0), (57.0, 60.0));
        assert_eq!(preview_window(60.0, 60.0, 3.0), (57.0, 60.0));
        assert_eq!(preview_window(59.0, 60.0, 5.0), (55.0, 60.0));
    }

    #[test]
    fn preview_window_of_a_short_file_is_the_whole_file() {
        assert_eq!(preview_window(1.0, 2.0, 3.0), (0.0, 2.0));
        assert_eq!(preview_window(0.0, 0.0, 3.0), (0.0, 0.0));
        assert_eq!(preview_window(1.0, 4.0, 5.0), (0.0, 4.0));
    }

    #[test]
    fn models_match_their_methods() {
        for m in [&BIRDNET, &PERCH, &BIRDNET_V3] {
            assert_eq!(m.embedding_len, m.method.embedding_len());
            assert_eq!(m.window_s, m.method.window_secs());
            assert!(m.parts.iter().all(|f| f.part().is_some()));
            let ids = |files: Vec<&'static ModelFile>| {
                let mut ids: Vec<_> = files.iter().map(|f| f.id).collect();
                ids.sort_unstable();
                ids
            };
            let files = m.parts.iter().copied().chain(m.labels).collect();
            assert_eq!(ids(m.choice.files()), ids(files));
            assert_eq!(m.choice.method(), m.method);
            assert!(m.pc_smooth >= 1);
            assert_eq!(model_for(m.method).method, m.method);
        }
        assert_eq!(model_for(Method::Bats).method, Method::BirdNet);
    }

    /// BirdNET+ V3.0's live view: 3 s at 32 kHz, the model file alone (its
    /// labels come with the app), paced like Perch's, and its own maps.
    #[test]
    fn birdnet_v3_live_model() {
        let m = model_for(Method::BirdNetV3);
        assert_eq!(m.window_s, 3.0);
        assert_eq!(Method::BirdNetV3.model_rate(), 32_000);
        assert_eq!(m.embedding_len, V3_EMBEDDING_LEN);
        assert_eq!(m.parts, &[&catalog::BIRDNET_V3]);
        assert!(m.labels.is_none());
        assert_eq!(m.map.file, BIRDNET_V3_MAP.file);
        // Readings take 320 to 410 ms in WASM: not V2.4's 250 ms gap.
        assert!(m.min_gap_ms >= 400.0 && m.lost_after_ms >= 20.0 * 400.0);
        assert!(m.umap_radius > 0.0 && m.umap_radius < m.map.radius);
        assert!(m.pc_ends.iter().flatten().all(|e| !e.is_empty()));
        let umap = classifier::species_map::parse_map(include_bytes!(
            "../research/live-embedding/birdnet-v3-umap.bin"
        ));
        assert_eq!(umap.len(), oversample_ipc::classifier::V3_CLASSES);
        assert!(umap
            .iter()
            .all(|p| p.is_some_and(|(x, y)| x.is_finite() && y.is_finite())));
    }

    #[test]
    fn component_files_parse() {
        let rows = Components::parse(include_bytes!(
            "../research/live-embedding/birdnet-pc-rows.bin"
        ))
        .expect("class-row components");
        assert_eq!(rows.variance.len(), 12);
        assert_eq!(rows.ranks.len(), 12);
        assert!(rows.ranks.iter().all(|r| r.len() == 6522));
        assert_eq!(rows.dim, EMBEDDING_LEN);
        assert_eq!(rows.variance.len(), BIRDNET.pc_ends.len());
        let rec = Components::parse(include_bytes!("../research/live-embedding/birdnet-pc.bin"))
            .expect("recording components");
        assert_eq!(rec.variance.len(), 8);
        let perch = Components::parse(include_bytes!(
            "../research/live-embedding/perch-pc-rows.bin"
        ))
        .expect("Perch's class-row components");
        assert_eq!(perch.dim, PERCH_EMBEDDING_LEN);
        assert_eq!(perch.variance.len(), PERCH.pc_ends.len());
        assert!(perch
            .ranks
            .iter()
            .all(|r| r.len() == oversample_ipc::classifier::PERCH_CLASSES));
        let v3 = Components::parse(include_bytes!(
            "../research/live-embedding/birdnet-v3-pc-rows.bin"
        ))
        .expect("BirdNET+ V3.0's class-row components");
        assert_eq!(v3.dim, V3_EMBEDDING_LEN);
        assert_eq!(v3.variance.len(), 12);
        assert_eq!(v3.variance.len(), BIRDNET_V3.pc_ends.len());
        assert!(v3
            .ranks
            .iter()
            .all(|r| r.len() == oversample_ipc::classifier::V3_CLASSES));
        assert!(v3.variance.iter().all(|v| v.is_finite() && *v > 0.0));
        // A reading lands somewhere between the ends on every component.
        let p = v3.percentiles(&[0.1; V3_EMBEDDING_LEN]);
        assert!(p.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn cosine_distance_basics() {
        assert!(cosine_distance(&[1.0, 0.0], &[2.0, 0.0]).abs() < 1e-6);
        assert!((cosine_distance(&[1.0, 0.0], &[0.0, 1.0]) - 1.0).abs() < 1e-6);
    }
}
