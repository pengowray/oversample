//! The app's side of the BirdNET worker: starting it, sending models and audio,
//! and turning its answers into state.
//!
//! One worker per [`Lane`], kept in a thread-local (a `Worker` handle is not
//! `Send`, so it can't live in the store). Requests that expect an answer
//! register a waiter; dropping the waiters (a new run, a cancel, a worker crash)
//! wakes every waiting task with an error, so nothing hangs.
//!
//! The Call detection tab's runs use [`Lane::Tab`], whose windows go into the
//! store as they come. A kept set's Regenerate uses [`Lane::Apart`]: a worker
//! of its own, whose windows stay in the client until
//! [`take_windows`] collects them, so the tab's runs and results never see
//! them. The Line drawing box uses [`Lane::Drawing`] and asks for single
//! windows ([`steps`]). The functions without a lane are the tab's.

use super::{ClassifierError, RunKey};
use crate::state::{AppState, ClassifierStateStoreFields};
use futures_channel::oneshot;
use leptos::prelude::*;
use oversample_ipc::classifier::boxes::{RawBox, CLIP_HOP_S};
use oversample_ipc::classifier::{
    attach, BatHeadPart, FromWorker, ModelFamily, ModelSlot, Score, ToWorker, WindowFilter,
};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{MessageEvent, Worker};

/// The loader Trunk writes next to `index.html` (`data-loader-shim`). Resolved
/// against the page's URL, so it works under any `--public-url`.
const WORKER_URL: &str = "birdnet-worker_loader.js";
/// Shortest gap between two pushes of new windows into the store.
const FLUSH_MS: f64 = 100.0;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Wait {
    Ready,
    Loaded(String),
    ChunkDone(u32, u32),
    Done(u32),
    Rescored(u32),
    Occurrence(u32),
    Steps(u32),
}

impl Wait {
    fn run(&self) -> Option<u32> {
        match self {
            Wait::ChunkDone(r, _) | Wait::Done(r) | Wait::Rescored(r) | Wait::Steps(r) => Some(*r),
            _ => None,
        }
    }
}

/// What a waiter gets back.
#[derive(Clone)]
pub enum Reply {
    Ok,
    Rescored(Vec<Vec<Score>>),
    /// The Geomodel's score for each of its species.
    Occurrence(Vec<f32>),
    /// BirdNET+ V3.0's readings of a window's 1/3 s steps, back to back.
    /// The readings, and whether `oversample_ipc::who`'s values are among them.
    Steps(Vec<f32>, bool),
}

pub type Waiter = oneshot::Receiver<Result<Reply, ClassifierError>>;

/// One window of the bird box detector: its number ([`super::boxes::BoxRun::
/// done`]) and its boxes, at their times in the recording.
pub type BoxWindow = (u32, Vec<RawBox>);

/// One window from the worker, not yet in the store: start, end, scores.
pub type Pending = (f64, f64, Vec<Score>);

/// Which worker a request goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// The Call detection tab's.
    Tab,
    /// A kept set's Regenerate: its windows never go into the store.
    Apart,
    /// The Line drawing box over the main view (`crate::moments`).
    Drawing,
}

/// Where the windows of the run in progress go.
struct Active {
    run: u32,
    key: RunKey,
    /// Where the audio sent starts in the recording, in seconds.
    origin_s: f64,
    windows: Vec<Pending>,
    /// The pending windows' embeddings, back to back.
    embeddings: Vec<f32>,
    /// The box detector's windows not yet in the store, by their number in
    /// the recording, and the recording's 32 kHz samples once the box detector
    /// has read its end.
    boxes: Vec<BoxWindow>,
    boxes_done: Option<u64>,
    /// The audio sent ends where the recording does.
    to_end: bool,
    last_flush: f64,
}

impl Active {
    /// The number of the box detector's window that the audio sent starts
    /// with.
    fn first_box_window(&self) -> u32 {
        (self.origin_s / CLIP_HOP_S).round() as u32
    }
}

struct Client {
    state: AppState,
    lane: Lane,
    worker: Worker,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
    ready: bool,
    /// The model in each slot, by file id.
    audio: Option<String>,
    head: Option<String>,
    boxer: Option<String>,
    /// The family of the models loaded last. The worker's memory never
    /// shrinks, so changing family restarts it.
    family: Option<ModelFamily>,
    waiters: Vec<(Wait, oneshot::Sender<Result<Reply, ClassifierError>>)>,
    active: Option<Active>,
}

thread_local! {
    static CLIENT: RefCell<Option<Client>> = const { RefCell::new(None) };
    static APART: RefCell<Option<Client>> = const { RefCell::new(None) };
    static DRAWING: RefCell<Option<Client>> = const { RefCell::new(None) };
}

fn slot(lane: Lane) -> &'static std::thread::LocalKey<RefCell<Option<Client>>> {
    match lane {
        Lane::Tab => &CLIENT,
        Lane::Apart => &APART,
        Lane::Drawing => &DRAWING,
    }
}

pub(super) fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now())
}

fn worker_err(message: impl Into<String>) -> ClassifierError {
    ClassifierError::Worker {
        message: message.into(),
    }
}

/// Start the worker if it isn't running, and wait until it takes messages.
pub async fn ensure_started(state: AppState) -> Result<(), Stopped> {
    ensure_started_in(Lane::Tab, state).await
}

/// [`ensure_started`] for `lane`'s worker.
pub async fn ensure_started_in(lane: Lane, state: AppState) -> Result<(), Stopped> {
    let waiter = slot(lane).with(|c| -> Result<Option<Waiter>, ClassifierError> {
        let mut c = c.borrow_mut();
        if let Some(client) = c.as_mut() {
            if client.ready {
                return Ok(None);
            }
            return Ok(Some(client.wait(Wait::Ready)));
        }
        let worker =
            Worker::new(WORKER_URL).map_err(|e| worker_err(format!("could not start: {e:?}")))?;
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |ev| on_message(lane, ev));
        let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev| on_error(lane, ev));
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        let mut client = Client {
            state,
            lane,
            worker,
            _on_message: on_message,
            _on_error: on_error,
            ready: false,
            audio: None,
            head: None,
            boxer: None,
            family: None,
            waiters: Vec::new(),
            active: None,
        };
        let w = client.wait(Wait::Ready);
        *c = Some(client);
        Ok(Some(w))
    })?;
    match waiter {
        Some(w) => wait(w).await.map(|_| ()),
        None => Ok(()),
    }
}

/// Await a waiter. A dropped waiter (superseded or stopped) is
/// [`Stopped::Superseded`].
pub async fn wait(w: Waiter) -> Result<Reply, Stopped> {
    match w.await {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(e)) => Err(Stopped::Failed(e)),
        Err(_) => Err(Stopped::Superseded),
    }
}

/// Why a task stopped early.
#[derive(Debug)]
pub enum Stopped {
    /// A newer run, a cancel or `unload` took over; leave the state alone.
    Superseded,
    Failed(ClassifierError),
}

impl From<ClassifierError> for Stopped {
    fn from(e: ClassifierError) -> Self {
        Stopped::Failed(e)
    }
}

impl From<Stopped> for Result<(), ClassifierError> {
    fn from(s: Stopped) -> Self {
        match s {
            Stopped::Superseded => Ok(()),
            Stopped::Failed(e) => Err(e),
        }
    }
}

impl Client {
    fn wait(&mut self, what: Wait) -> Waiter {
        let (tx, rx) = oneshot::channel();
        self.waiters.push((what, tx));
        rx
    }

    /// Answer every waiter for `what` (two tasks can wait for the same model).
    fn resolve(&mut self, what: &Wait, reply: Result<Reply, ClassifierError>) {
        let (hit, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiters)
            .into_iter()
            .partition(|(w, _)| w == what);
        self.waiters = keep;
        for (_, tx) in hit {
            let _ = tx.send(reply.clone());
        }
    }

    fn post(&self, msg: &ToWorker, extra: Option<(&str, &JsValue)>, transfer: Option<&JsValue>) {
        let Ok(inner) = serde_wasm_bindgen::to_value(msg) else {
            return;
        };
        let obj = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&obj, &attach::MSG.into(), &inner);
        if let Some((name, value)) = extra {
            let _ = js_sys::Reflect::set(&obj, &JsValue::from_str(name), value);
        }
        let _ = match transfer {
            Some(t) => self
                .worker
                .post_message_with_transfer(&obj, &js_sys::Array::of1(t)),
            None => self.worker.post_message(&obj),
        };
    }

    /// Move pending windows and boxes into the store.
    fn take_flush(&mut self) -> Option<Flush> {
        if self.lane == Lane::Apart {
            // Collected by `take_windows`, never put in the store.
            return None;
        }
        let a = self.active.as_mut()?;
        if a.windows.is_empty() && a.boxes.is_empty() && a.boxes_done.is_none() {
            return None;
        }
        a.last_flush = now_ms();
        Some(Flush {
            key: a.key,
            windows: std::mem::take(&mut a.windows),
            embeddings: std::mem::take(&mut a.embeddings),
            boxes: std::mem::take(&mut a.boxes),
            boxes_done: a.boxes_done.take(),
        })
    }
}

struct Flush {
    key: RunKey,
    windows: Vec<Pending>,
    embeddings: Vec<f32>,
    boxes: Vec<BoxWindow>,
    boxes_done: Option<u64>,
}

/// Put pending windows into the run's results in time order, each with its
/// embedding (`ClassifierRun::insert_reading`). A later pass's windows land
/// between the ones already there.
fn flush_into_state(state: AppState, flush: Option<Flush>) {
    let Some(Flush {
        key,
        windows,
        embeddings,
        boxes,
        boxes_done,
    }) = flush
    else {
        return;
    };
    if !boxes.is_empty() || boxes_done.is_some() {
        state.classifier.boxes().update(|m| {
            if let Some(b) = m.get_mut(&key.0) {
                for (index, found) in boxes {
                    b.add(index, found);
                }
                if boxes_done.is_some() {
                    b.samples = boxes_done;
                }
            }
        });
    }
    if windows.is_empty() {
        return;
    }
    let len = key.1.embedding_len();
    let mut stored = state
        .classifier
        .embeddings()
        .try_update_untracked(|m| std::mem::take(m.entry(key).or_default()))
        .unwrap_or_default();
    state.classifier.results().update(|m| {
        if let Some(r) = m.get_mut(&key) {
            for (i, (start_s, end_s, top)) in windows.into_iter().enumerate() {
                let e = embeddings.get(i * len..(i + 1) * len).unwrap_or(&[]);
                r.insert_reading(&mut stored, start_s, end_s, top, e);
            }
        }
    });
    state.classifier.embeddings().update(|m| {
        m.insert(key, stored);
    });
}

fn on_message(lane: Lane, ev: MessageEvent) {
    let data = ev.data();
    let inner = js_sys::Reflect::get(&data, &attach::MSG.into()).unwrap_or(JsValue::UNDEFINED);
    let msg: FromWorker = match serde_wasm_bindgen::from_value(inner) {
        Ok(m) => m,
        Err(e) => {
            log::warn!("birdnet worker: unreadable message: {e}");
            return;
        }
    };
    // Decide under the borrow; touch the store after it, so a store update can
    // never re-enter the client.
    let (state, flush) = slot(lane).with(|c| {
        let mut c = c.borrow_mut();
        let Some(client) = c.as_mut() else {
            return (None, None);
        };
        let state = client.state;
        let mut flush = None;
        match msg {
            FromWorker::Ready => {
                client.ready = true;
                client.resolve(&Wait::Ready, Ok(Reply::Ok));
            }
            FromWorker::Loaded { key, ms } => {
                log::info!("birdnet worker: built {key} in {ms:.0} ms");
                client.resolve(&Wait::Loaded(key), Ok(Reply::Ok));
            }
            FromWorker::Window {
                run,
                start_s,
                end_s,
                top,
                ..
            } => {
                if let Some(a) = client.active.as_mut().filter(|a| a.run == run) {
                    a.windows
                        .push((a.origin_s + start_s, a.origin_s + end_s, top));
                    // A missing embedding becomes zeros, keeping the rest in line.
                    let len = a.key.1.embedding_len();
                    let emb = js_sys::Reflect::get(&data, &attach::EMBEDDING.into())
                        .ok()
                        .and_then(|e| e.dyn_into::<js_sys::Float32Array>().ok())
                        .map(|arr| arr.to_vec())
                        .filter(|v| v.len() == len)
                        .unwrap_or_else(|| vec![0.0; len]);
                    a.embeddings.extend(emb);
                    if now_ms() - a.last_flush >= FLUSH_MS {
                        flush = client.take_flush();
                    }
                }
            }
            FromWorker::Boxes {
                run,
                index,
                mut boxes,
            } => {
                if let Some(a) = client.active.as_mut().filter(|a| a.run == run) {
                    for b in &mut boxes {
                        b.clip_start += a.origin_s;
                        b.t0 += a.origin_s;
                        b.t1 += a.origin_s;
                    }
                    a.boxes.push((index + a.first_box_window(), boxes));
                    if now_ms() - a.last_flush >= FLUSH_MS {
                        flush = client.take_flush();
                    }
                }
            }
            FromWorker::BoxesDone { run, samples, .. } => {
                let active = client.active.as_mut().filter(|a| a.run == run && a.to_end);
                if let Some(a) = active {
                    let before = a.origin_s * super::boxes::RATE;
                    a.boxes_done = Some(before.round() as u64 + samples as u64);
                }
            }
            FromWorker::ChunkDone { run, seq } => {
                flush = client.take_flush();
                client.resolve(&Wait::ChunkDone(run, seq), Ok(Reply::Ok));
            }
            FromWorker::Done { run, .. } => {
                flush = client.take_flush();
                client.resolve(&Wait::Done(run), Ok(Reply::Ok));
            }
            FromWorker::Rescored { run, top } => {
                client.resolve(&Wait::Rescored(run), Ok(Reply::Rescored(top)));
            }
            FromWorker::Occurrence { req, scores } => {
                client.resolve(&Wait::Occurrence(req), Ok(Reply::Occurrence(scores)));
            }
            FromWorker::Steps { req, who } => {
                let steps = js_sys::Reflect::get(&data, &attach::EMBEDDING.into())
                    .ok()
                    .and_then(|v| v.dyn_into::<js_sys::Float32Array>().ok())
                    .map(|a| a.to_vec())
                    .unwrap_or_default();
                client.resolve(&Wait::Steps(req), Ok(Reply::Steps(steps, who)));
            }
            // The denoiser's answers go to its own worker's client
            // (`crate::denoise`), never to this one.
            FromWorker::DenoiseProgress { .. }
            | FromWorker::Denoised { .. }
            | FromWorker::DenoiseMeasured { .. }
            | FromWorker::DenoisedPiece { .. } => {}
            // The live view's answers go to its own worker (`crate::live_embedding`).
            FromWorker::Live { .. } => {}
            // The small networks have a worker of their own (`crate::sound_models`).
            FromWorker::Heard { .. } | FromWorker::Layers { .. } => {}
            FromWorker::Error { run, error } => {
                flush = client.take_flush();
                // Fail every waiter the error concerns: the run's, or (for a
                // model that would not load) the load's.
                let (hit, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut client.waiters)
                    .into_iter()
                    .partition(|(w, _)| match run {
                        Some(r) => w.run() == Some(r),
                        None => matches!(w, Wait::Loaded(_) | Wait::Occurrence(_)),
                    });
                client.waiters = keep;
                if run.is_none() {
                    // The worker dropped the model it was replacing.
                    client.audio = None;
                    client.head = None;
                    client.boxer = None;
                }
                for (_, tx) in hit {
                    let _ = tx.send(Err(error.clone()));
                }
            }
        }
        (Some(state), flush)
    });
    if let Some(state) = state {
        flush_into_state(state, flush);
    }
}

fn on_error(lane: Lane, ev: web_sys::Event) {
    let message = ev
        .dyn_ref::<web_sys::ErrorEvent>()
        .map(|e| e.message())
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "the worker could not load or crashed".into());
    log::error!("birdnet worker: {message}");
    // Drop the client: the next request starts a fresh worker.
    let waiters = slot(lane).with(|c| {
        let mut c = c.borrow_mut();
        let client = c.take()?;
        client.worker.terminate();
        Some(client.waiters)
    });
    for (_, tx) in waiters.unwrap_or_default() {
        let _ = tx.send(Err(worker_err(message.clone())));
    }
}

/// Stop the worker if it holds models of another family (BirdNET V2.4,
/// BirdNET+ V3.0 or Perch), so loading this family starts from fresh memory.
/// Call before [`ensure_started`].
pub fn ensure_family(family: ModelFamily) {
    let other = CLIENT.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|cl| cl.family.is_some_and(|f| f != family))
    });
    if other {
        terminate();
    }
}

/// Make sure the worker holds model `file` in its slot, reading and sending it
/// if not.
pub async fn ensure_model(file: &'static super::catalog::ModelFile) -> Result<(), Stopped> {
    ensure_model_in(Lane::Tab, file).await
}

/// [`ensure_model`] for `lane`'s worker.
pub async fn ensure_model_in(
    lane: Lane,
    file: &'static super::catalog::ModelFile,
) -> Result<(), Stopped> {
    let part = file
        .part()
        .ok_or_else(|| worker_err(format!("{} is not a model", file.id)))?;
    let key = file.id.to_string();
    if part.slot() == ModelSlot::Denoise {
        // The denoiser has a worker of its own (`crate::denoise`).
        return Err(worker_err(format!("{} is not a classifier model", file.id)).into());
    }
    let loaded = slot(lane).with(|c| {
        c.borrow().as_ref().is_some_and(|cl| match part.slot() {
            ModelSlot::Audio => cl.audio.as_deref() == Some(&key),
            ModelSlot::Head => cl.head.as_deref() == Some(&key),
            ModelSlot::Boxes => cl.boxer.as_deref() == Some(&key),
            ModelSlot::Denoise => false,
        })
    });
    if loaded {
        return Ok(());
    }
    if let Some(waiter) = join_load(lane, &key) {
        wait(waiter).await?;
        set_loaded(lane, part.slot(), key);
        return Ok(());
    }
    let bytes = super::store::read_js(file).await?;
    // Another caller may have sent the model meanwhile.
    if let Some(waiter) = join_load(lane, &key) {
        wait(waiter).await?;
        set_loaded(lane, part.slot(), key);
        return Ok(());
    }
    let waiter = slot(lane).with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut()?;
        match part.slot() {
            ModelSlot::Audio => client.audio = None,
            ModelSlot::Head => client.head = None,
            ModelSlot::Boxes => client.boxer = None,
            ModelSlot::Denoise => {}
        }
        client.family = part.family();
        let buf = bytes.buffer();
        client.post(
            &ToWorker::Load {
                key: key.clone(),
                part,
            },
            Some((attach::BYTES, &buf)),
            Some(&buf),
        );
        Some(client.wait(Wait::Loaded(key.clone())))
    });
    let Some(waiter) = waiter else {
        return Err(Stopped::Superseded);
    };
    wait(waiter).await?;
    set_loaded(lane, part.slot(), key);
    Ok(())
}

/// `lane`'s worker has model `key` in `slot_of`.
fn set_loaded(lane: Lane, slot_of: ModelSlot, key: String) {
    slot(lane).with(|c| {
        if let Some(cl) = c.borrow_mut().as_mut() {
            match slot_of {
                ModelSlot::Audio => cl.audio = Some(key),
                ModelSlot::Head => cl.head = Some(key),
                ModelSlot::Boxes => cl.boxer = Some(key),
                ModelSlot::Denoise => {}
            }
        }
    });
}

/// A waiter for the load of model `key` that the Line drawing box's worker is
/// busy with, if any. Opening another recording closes the box and opens it
/// again, also while the model loads, and a second load would build the model
/// again. The other workers get models in turn for one slot, so there an
/// earlier load of `key` can be followed by another model's.
fn join_load(lane: Lane, key: &str) -> Option<Waiter> {
    if lane != Lane::Drawing {
        return None;
    }
    let wait = Wait::Loaded(key.to_string());
    slot(lane).with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut()?;
        let loading = client.waiters.iter().any(|(w, _)| *w == wait);
        loading.then(|| client.wait(wait))
    })
}

/// Make sure the head slot of `lane`'s worker holds the regional heads `files`
/// scored as one (`merged` has the class of each head's outputs), under the name `key`.
pub async fn ensure_bat_heads_in(
    lane: Lane,
    key: &'static str,
    files: &[&'static super::catalog::ModelFile],
    merged: &oversample_ipc::classifier::MergedBatLabels,
) -> Result<(), Stopped> {
    let loaded = slot(lane).with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|cl| cl.head.as_deref() == Some(key))
    });
    if loaded {
        return Ok(());
    }
    let mut heads = Vec::with_capacity(files.len());
    let mut arrays = Vec::with_capacity(files.len());
    for (file, classes) in files.iter().zip(&merged.maps) {
        let bytes = super::store::read_js(file).await?;
        heads.push(BatHeadPart {
            len: bytes.length(),
            classes: classes.clone(),
        });
        arrays.push(bytes);
    }
    // The files back to back, in the order of `heads`.
    let all = js_sys::Uint8Array::new_with_length(heads.iter().map(|h| h.len).sum());
    let mut at = 0;
    for (bytes, head) in arrays.iter().zip(&heads) {
        all.set(bytes, at);
        at += head.len;
    }
    let waiter = slot(lane).with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut()?;
        client.head = None;
        client.family = Some(ModelFamily::BirdNet);
        let buf = all.buffer();
        client.post(
            &ToWorker::LoadBatHeads {
                key: key.to_string(),
                heads,
                species: merged.species as u16,
                classes: merged.lines.len() as u16,
            },
            Some((attach::BYTES, &buf)),
            Some(&buf),
        );
        Some(client.wait(Wait::Loaded(key.to_string())))
    });
    let Some(waiter) = waiter else {
        return Err(Stopped::Superseded);
    };
    wait(waiter).await?;
    slot(lane).with(|c| {
        if let Some(cl) = c.borrow_mut().as_mut() {
            cl.head = Some(key.to_string());
        }
    });
    Ok(())
}

/// Whether a run finds bird boxes with BirdBox's Just-Bird.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxPass {
    /// No bird boxes.
    None,
    /// Bird boxes only: BirdNET+ V3.0 is not run, and need not be loaded.
    /// The filter and the starts to leave out are then of the box detector's
    /// windows.
    Only {
        /// The audio sent ends where the recording does.
        to_end: bool,
    },
}

/// What one pass of a run scores.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PassSpec {
    /// The windows at these offsets in each window length
    /// (`ToWorker::Start`).
    pub offsets: Vec<u32>,
    /// Only those it keeps, when there is one.
    pub filter: Option<WindowFilter>,
    /// The starts of windows to leave out, in seconds into the audio sent, in
    /// order.
    pub skip: Vec<f64>,
    /// Where the audio sent starts in the recording, in seconds. The windows
    /// come back at their times in the recording.
    pub origin_s: f64,
}

impl PassSpec {
    /// Every window at `offsets`.
    pub fn all(offsets: Vec<u32>) -> Self {
        Self {
            offsets,
            ..Default::default()
        }
    }
}

/// Start run `run`, or one pass of it. Windows go to the results under `key`;
/// with `boxes`, bird boxes go to the `BoxRun` of its file and channels.
pub fn start(
    run: u32,
    key: RunKey,
    source_rate: u32,
    pass: PassSpec,
    boxes: BoxPass,
) -> Result<(), Stopped> {
    start_in(Lane::Tab, run, key, source_rate, pass, boxes)
}

/// [`start`] in `lane`'s worker.
pub fn start_in(
    lane: Lane,
    run: u32,
    key: RunKey,
    source_rate: u32,
    pass: PassSpec,
    boxes: BoxPass,
) -> Result<(), Stopped> {
    slot(lane).with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut().ok_or(Stopped::Superseded)?;
        client.active = Some(Active {
            run,
            key,
            origin_s: pass.origin_s,
            windows: Vec::new(),
            embeddings: Vec::new(),
            boxes: Vec::new(),
            boxes_done: None,
            to_end: boxes == BoxPass::Only { to_end: true },
            last_flush: now_ms(),
        });
        client.post(
            &ToWorker::Start {
                run,
                method: key.1,
                source_rate,
                offsets: pass.offsets,
                boxes: boxes != BoxPass::None,
                boxes_only: matches!(boxes, BoxPass::Only { .. }),
                filter: pass.filter,
                skip: pass.skip,
            },
            None,
            None,
        );
        Ok(())
    })
}

/// Send a piece of audio to `lane`'s worker; the waiter resolves when the
/// worker has used it.
pub fn send_chunk_in(lane: Lane, run: u32, seq: u32, samples: &[f32]) -> Result<Waiter, Stopped> {
    slot(lane).with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut().ok_or(Stopped::Superseded)?;
        let arr = js_sys::Float32Array::from(samples);
        let buf = arr.buffer();
        client.post(
            &ToWorker::Chunk { run, seq },
            Some((attach::SAMPLES, &arr)),
            Some(&buf),
        );
        Ok(client.wait(Wait::ChunkDone(run, seq)))
    })
}

/// No more audio for `lane`'s worker; the waiter resolves when the last
/// window is out.
pub fn finish_in(lane: Lane, run: u32) -> Result<Waiter, Stopped> {
    slot(lane).with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut().ok_or(Stopped::Superseded)?;
        client.post(&ToWorker::Finish { run }, None, None);
        Ok(client.wait(Wait::Done(run)))
    })
}

/// Score `windows` embeddings with the loaded head.
pub fn rescore(run: u32, windows: u32, embeddings: &[f32]) -> Result<Waiter, Stopped> {
    CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut().ok_or(Stopped::Superseded)?;
        let arr = js_sys::Float32Array::from(embeddings);
        let buf = arr.buffer();
        client.post(
            &ToWorker::Rescore { run, windows },
            Some((attach::EMBEDDING, &arr)),
            Some(&buf),
        );
        Ok(client.wait(Wait::Rescored(run)))
    })
}

/// Score a place and week with the Geomodel (`bytes`, its file), which the
/// worker builds and drops for this one query. `week` 0 is the whole year.
pub fn occurrence(
    req: u32,
    lat: f32,
    lon: f32,
    week: u32,
    bytes: &js_sys::Uint8Array,
) -> Result<Waiter, Stopped> {
    CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut().ok_or(Stopped::Superseded)?;
        let buf = bytes.buffer();
        client.post(
            &ToWorker::Occurrence {
                req,
                lat,
                lon,
                week,
            },
            Some((attach::BYTES, &buf)),
            Some(&buf),
        );
        Ok(client.wait(Wait::Occurrence(req)))
    })
}

/// Ask the Line drawing box's worker for the readings of a window's 1/3 s
/// steps: the window that starts `at` model samples into `samples`
/// (`oversample_ipc::classifier::live_cut`). `Superseded` while no model has
/// been sent to the worker: one that is starting drops what it is asked.
/// `who`: also which classes the model hears.
pub fn steps(
    req: u32,
    source_rate: u32,
    at: u32,
    who: bool,
    samples: &[f32],
) -> Result<Waiter, Stopped> {
    slot(Lane::Drawing).with(|c| {
        let mut c = c.borrow_mut();
        // `family` is set when the model is posted, and the worker takes messages
        // in order.
        let client = (c.as_mut())
            .filter(|c| c.family.is_some())
            .ok_or(Stopped::Superseded)?;
        let arr = js_sys::Float32Array::from(samples);
        let buf = arr.buffer();
        client.post(
            &ToWorker::Steps {
                req,
                source_rate,
                at,
                who,
            },
            Some((attach::SAMPLES, &arr)),
            Some(&buf),
        );
        Ok(client.wait(Wait::Steps(req)))
    })
}

/// Stop any run in the worker and wake its waiters as superseded. The models
/// stay loaded.
pub fn cancel_active() {
    let state_flush = CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut()?;
        let flush = client.take_flush();
        if let Some(a) = client.active.take() {
            client.post(&ToWorker::Cancel { run: a.run }, None, None);
        }
        // Dropping the senders wakes their tasks with "superseded".
        client
            .waiters
            .retain(|(w, _)| matches!(w, Wait::Ready | Wait::Loaded(_)));
        Some((client.state, flush))
    });
    if let Some((state, flush)) = state_flush {
        flush_into_state(state, flush);
    }
}

/// Stop the worker and free its memory (about 300 MB with the model loaded).
pub fn terminate() {
    terminate_in(Lane::Tab);
}

/// [`terminate`] `lane`'s worker.
pub fn terminate_in(lane: Lane) {
    let client = slot(lane).with(|c| c.borrow_mut().take());
    if let Some(client) = client {
        client.worker.terminate();
        // Dropping `client` drops its waiters, waking their tasks.
    }
}

/// True while a worker exists.
pub fn is_running() -> bool {
    CLIENT.with(|c| c.borrow().is_some())
}

/// The windows and embeddings `lane`'s run has sent since the last call, in
/// the order they came. For [`Lane::Apart`], whose windows never go into the
/// store.
pub fn take_windows(lane: Lane) -> (Vec<Pending>, Vec<f32>) {
    slot(lane).with(|c| {
        c.borrow_mut()
            .as_mut()
            .and_then(|cl| cl.active.as_mut())
            .map(|a| {
                (
                    std::mem::take(&mut a.windows),
                    std::mem::take(&mut a.embeddings),
                )
            })
            .unwrap_or_default()
    })
}

/// The windows `lane`'s box pass has sent since the last call, and the
/// recording's 32 kHz samples once the pass has read its end. For
/// [`Lane::Apart`], whose boxes never go into the store.
pub fn take_boxes(lane: Lane) -> (Vec<BoxWindow>, Option<u64>) {
    slot(lane).with(|c| {
        c.borrow_mut()
            .as_mut()
            .and_then(|cl| cl.active.as_mut())
            .map(|a| (std::mem::take(&mut a.boxes), a.boxes_done.take()))
            .unwrap_or_default()
    })
}
