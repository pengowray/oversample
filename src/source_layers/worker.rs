//! The source layers workers, of two kinds:
//!
//! - [`Quality::Fast`]: BirdNET workers (`birdnet-worker/src/source_layers.rs`) with the small
//!   network that is part of the app. One run gives [`FAST_TILES`] tiles.
//! - [`Quality::Best`]: `js/source-layers-worker.js`, which runs the large network with
//!   onnxruntime-web, one tile at a time. Each worker loads the model itself, from the
//!   localhost file or from the app's store in OPFS, so the page never holds a copy of it. A
//!   tile takes about 4 s on one thread.
//!
//! Every worker has one thread and does one run at a time, and several work side by side. A
//! worker is started when a run needs one and none is free, up to [`pool_size`]. All of them
//! are stopped when the overlay is turned off.

use super::cache::{middle_columns, pack_zeros};
use super::{ModelSource, Quality};
use futures_channel::oneshot;
use oversample_ipc::classifier::{attach, FromWorker, ToWorker};
use oversample_ipc::source_layers::FILE;
pub use oversample_ipc::source_layers::TILES as FAST_TILES;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{MessageEvent, Worker};

/// The worker script, copied to the root of the build by index.html.
const BEST_URL: &str = "source-layers-worker.js";
/// The loader Trunk writes next to `index.html` (`data-loader-shim`).
const FAST_URL: &str = "birdnet-worker_loader.js";

/// Most workers of a kind at once. One with the large network holds about 335 MB (the model
/// and the network's working memory), so the number is kept below the number of cores and at
/// most 4. Two are enough for the fast network, also on a phone, where only two cores are
/// quick ones: more made the page itself slower.
pub fn pool_size(quality: Quality) -> usize {
    let cores = web_sys::window()
        .map(|w| w.navigator().hardware_concurrency())
        .unwrap_or(1.0) as usize;
    let most = if quality == Quality::Fast { 2 } else { 4 };
    (cores / 2).saturating_sub(1).clamp(1, most)
}

/// Why a tile could not be computed.
pub enum Failure {
    /// The model could not be downloaded or loaded.
    Load(String),
    /// The worker stopped or the network failed.
    Run(String),
    /// [`stop`] ended the worker: the overlay was turned off.
    Stopped,
}

/// A message from a worker, as JavaScript sent it.
type Incoming = Result<JsValue, String>;

/// One worker's answers. It is sent one request at a time, so at most one
/// task waits.
#[derive(Default)]
struct Mailbox {
    queue: Vec<Incoming>,
    waiting: Option<oneshot::Sender<Incoming>>,
}

impl Mailbox {
    fn push(&mut self, item: Incoming) {
        match self.waiting.take() {
            Some(tx) => {
                let _ = tx.send(item);
            }
            None => self.queue.push(item),
        }
    }
}

struct Link {
    id: u32,
    quality: Quality,
    worker: Worker,
    mailbox: Rc<RefCell<Mailbox>>,
    /// The model is loaded.
    ready: bool,
    /// A tile or the model load is in progress.
    busy: bool,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.worker.terminate();
    }
}

thread_local! {
    static POOL: RefCell<Vec<Link>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: Cell<u32> = const { Cell::new(1) };
    static NEXT_REQ: Cell<u32> = const { Cell::new(1) };
}

/// True when a worker of this kind has its model loaded.
pub fn any_ready(quality: Quality) -> bool {
    POOL.with(|p| p.borrow().iter().any(|l| l.ready && l.quality == quality))
}

/// Stops the workers of one kind. A request waiting for an answer gets an error.
pub fn stop(quality: Quality) {
    let links: Vec<Link> = POOL.with(|p| {
        let all = std::mem::take(&mut *p.borrow_mut());
        let (stopped, kept) = all.into_iter().partition(|l| l.quality == quality);
        *p.borrow_mut() = kept;
        stopped
    });
    drop(links);
}

fn get(obj: &JsValue, name: &str) -> Option<JsValue> {
    js_sys::Reflect::get(obj, &JsValue::from_str(name))
        .ok()
        .filter(|v| !v.is_undefined() && !v.is_null())
}

fn get_str(obj: &JsValue, name: &str) -> String {
    get(obj, name)
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

/// Starts a worker and adds it to the pool, busy. Gives its id.
fn spawn_worker(quality: Quality) -> Result<u32, String> {
    let worker = match quality {
        Quality::Fast => Worker::new(FAST_URL),
        Quality::Best => {
            let options = web_sys::WorkerOptions::new();
            options.set_type(web_sys::WorkerType::Module);
            Worker::new_with_options(BEST_URL, &options)
        }
    }
    .map_err(|e| format!("{e:?}"))?;
    let mailbox = Rc::new(RefCell::new(Mailbox::default()));
    let inbox = mailbox.clone();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
        inbox.borrow_mut().push(Ok(ev.data()));
    });
    let inbox = mailbox.clone();
    let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
        let message = ev
            .dyn_ref::<web_sys::ErrorEvent>()
            .map(|e| e.message())
            .unwrap_or_else(|| "the worker stopped".to_string());
        inbox.borrow_mut().push(Err(message));
    });
    worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    let id = NEXT_ID.with(|n| {
        let id = n.get();
        n.set(id.wrapping_add(1));
        id
    });
    POOL.with(|p| {
        p.borrow_mut().push(Link {
            id,
            quality,
            worker,
            mailbox,
            ready: false,
            busy: true,
            _on_message: on_message,
            _on_error: on_error,
        })
    });
    Ok(id)
}

fn with_link<R>(id: u32, f: impl FnOnce(&mut Link) -> R) -> Option<R> {
    POOL.with(|p| p.borrow_mut().iter_mut().find(|l| l.id == id).map(f))
}

fn remove(id: u32) {
    let link = POOL.with(|p| {
        let mut p = p.borrow_mut();
        let at = p.iter().position(|l| l.id == id)?;
        Some(p.remove(at))
    });
    drop(link);
}

/// The error when [`stop`] ended a worker that a task was waiting for.
const STOPPED: &str = "the worker was stopped";

/// Worker `id`'s next message. An error when the worker is gone.
async fn next(id: u32) -> Incoming {
    let rx = with_link(id, |link| {
        let mut mailbox = link.mailbox.borrow_mut();
        if !mailbox.queue.is_empty() {
            return Ok(mailbox.queue.remove(0));
        }
        let (tx, rx) = oneshot::channel();
        mailbox.waiting = Some(tx);
        Err(rx)
    });
    match rx {
        None => Err(STOPPED.into()),
        Some(Ok(item)) => item,
        Some(Err(rx)) => rx.await.unwrap_or_else(|_| Err(STOPPED.into())),
    }
}

/// The model's address, in full, since the worker resolves addresses from
/// its own script.
fn model_url() -> Result<String, String> {
    let base = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.base_uri().ok().flatten())
        .ok_or("no page address")?;
    web_sys::Url::new_with_base(super::DEV_MODEL_URL, &base)
        .map(|u| u.href())
        .map_err(|e| format!("{e:?}"))
}

/// The worker's "load" message for the model from `source`.
fn load_message(source: ModelSource) -> Result<js_sys::Object, String> {
    let msg = js_sys::Object::new();
    let set = |key: &str, value: JsValue| {
        let _ = js_sys::Reflect::set(&msg, &key.into(), &value);
    };
    set("type", "load".into());
    match source {
        ModelSource::DevFile => set("model", model_url()?.into()),
        // The worker reads the stored file from OPFS itself.
        ModelSource::Stored => {
            let file = &super::MODEL_FILE;
            set("opfsDir", crate::classifier::store::OPFS_DIR.into());
            set("file", file.id.into());
            set("size", (file.size as f64).into());
        }
    }
    Ok(msg)
}

/// A message to a worker with the fast network, with an array beside it.
fn fast_message(msg: &ToWorker, name: &str, value: &JsValue) -> Result<js_sys::Object, String> {
    let obj = js_sys::Object::new();
    let inner = serde_wasm_bindgen::to_value(msg).map_err(|e| e.to_string())?;
    let _ = js_sys::Reflect::set(&obj, &attach::MSG.into(), &inner);
    let _ = js_sys::Reflect::set(&obj, &name.into(), value);
    Ok(obj)
}

/// The answer of a worker with the fast network.
async fn fast_answer(id: u32) -> Result<FromWorker, String> {
    let reply = next(id).await?;
    let inner = get(&reply, attach::MSG).unwrap_or(JsValue::UNDEFINED);
    match serde_wasm_bindgen::from_value(inner).map_err(|e| e.to_string())? {
        FromWorker::Error { error, .. } => Err(error.to_string()),
        answer => Ok(answer),
    }
}

/// Gives worker `id` its network, and the time that took in ms.
async fn load(id: u32, quality: Quality, source: ModelSource) -> Result<f64, String> {
    if quality == Quality::Best {
        let msg = load_message(source)?;
        with_link(id, |l| l.worker.post_message(&msg));
        let reply = next(id).await?;
        return match get_str(&reply, "type").as_str() {
            "loaded" => Ok(get(&reply, "ms").and_then(|v| v.as_f64()).unwrap_or(0.0)),
            _ => Err(get_str(&reply, "error")),
        };
    }
    // It drops messages sent before its WASM has started, and says when it has.
    // Without its WASM it says nothing, not even that there was an error.
    crate::web_util::within(START_MS, fast_answer(id))
        .await
        .ok_or("the worker did not start")??;
    let bytes = crate::components::file_sidebar::fetch_bytes(FILE).await?;
    let bytes = js_sys::Uint8Array::from(&bytes[..]).buffer();
    let msg = fast_message(&ToWorker::LoadLayers, attach::BYTES, &bytes)?;
    with_link(id, |l| {
        l.worker
            .post_message_with_transfer(&msg, &js_sys::Array::of1(&bytes))
    });
    // A worker from an older version of the app, which the browser may have kept, does not
    // know the message and never answers.
    match crate::web_util::within(LOAD_MS, fast_answer(id)).await {
        Some(Ok(FromWorker::Loaded { ms, .. })) => Ok(ms),
        Some(Ok(_)) => Err("an unexpected answer from the worker".into()),
        Some(Err(e)) => Err(e),
        None => Err("no answer from the worker".into()),
    }
}

/// The fast network is loaded in less than this.
const LOAD_MS: i32 = 20_000;
/// A worker for it has started in less than this, also when its WASM is downloaded first.
const START_MS: i32 = 120_000;
/// One run of it takes less than this.
const RUN_MS: i32 = 60_000;

/// Starts a worker and loads its model. Gives the worker's id; the worker is left busy.
async fn start(quality: Quality, source: ModelSource) -> Result<u32, String> {
    let id = spawn_worker(quality).map_err(|e| format!("the worker could not start: {e}"))?;
    match load(id, quality, source).await {
        Ok(ms) => {
            log::info!("source layers: {quality:?} model built in {ms:.0} ms");
            with_link(id, |l| l.ready = true);
            Ok(id)
        }
        Err(e) => {
            remove(id);
            Err(e)
        }
    }
}

/// A free worker with the model loaded, marked busy; or a new one, loading
/// the model (the large one from `source`), when none is free. [`run`] marks it free again.
pub async fn take(quality: Quality, source: ModelSource) -> Result<u32, Failure> {
    let free = POOL.with(|p| {
        let mut p = p.borrow_mut();
        let link = (p.iter_mut()).find(|l| l.ready && !l.busy && l.quality == quality)?;
        link.busy = true;
        Some(link.id)
    });
    match free {
        Some(id) => Ok(id),
        None => start(quality, source).await.map_err(|e| match e.as_str() {
            STOPPED => Failure::Stopped,
            _ => Failure::Load(format!("the model could not be loaded: {e}")),
        }),
    }
}

/// Runs the network on `samples` in worker `id`, from [`take`], and marks it free again. The
/// samples are [`super::SOURCE_LAYERS_INPUT`] for the large network and
/// [`oversample_ipc::source_layers::RUN_SAMPLES`] for the fast one. Gives each tile's packed
/// pictures and the time the network took, in ms.
pub async fn run(id: u32, samples: Vec<f32>) -> Result<(Vec<Vec<u8>>, f64), Failure> {
    let Some(quality) = with_link(id, |l| l.quality) else {
        return Err(Failure::Stopped);
    };
    let req = NEXT_REQ.with(|n| {
        let r = n.get();
        n.set(r.wrapping_add(1));
        r
    });
    let array = js_sys::Float32Array::from(samples.as_slice());
    drop(samples);
    let result = match quality {
        Quality::Fast => run_fast(id, req, &array).await,
        Quality::Best => run_best(id, req, &array).await,
    };
    if result.is_ok() {
        with_link(id, |l| l.busy = false);
    } else {
        remove(id);
    }
    result.map_err(|e| match e.as_str() {
        STOPPED => Failure::Stopped,
        _ => Failure::Run(e),
    })
}

type Tiles = Result<(Vec<Vec<u8>>, f64), String>;

async fn run_fast(id: u32, req: u32, samples: &js_sys::Float32Array) -> Tiles {
    let msg = fast_message(&ToWorker::Layers { req }, attach::SAMPLES, samples)?;
    with_link(id, |l| {
        l.worker
            .post_message_with_transfer(&msg, &js_sys::Array::of1(&samples.buffer()))
    });
    let answer = crate::web_util::within(RUN_MS, fast_answer(id)).await;
    match answer.ok_or("no answer from the worker")?? {
        FromWorker::Layers { tiles, ms, .. } => {
            Ok((tiles.into_iter().map(|t| t.into_vec()).collect(), ms))
        }
        _ => Err("an unexpected answer from the worker".into()),
    }
}

async fn run_best(id: u32, req: u32, samples: &js_sys::Float32Array) -> Tiles {
    let msg = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&msg, &"type".into(), &"run".into());
    let _ = js_sys::Reflect::set(&msg, &"req".into(), &req.into());
    let _ = js_sys::Reflect::set(&msg, &"samples".into(), samples);
    with_link(id, |l| {
        l.worker
            .post_message_with_transfer(&msg, &js_sys::Array::of1(&samples.buffer()))
    });
    let reply = next(id).await?;
    if get_str(&reply, "type") != "done" {
        return Err(get_str(&reply, "error"));
    }
    let ms = get(&reply, "ms").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let layers = get(&reply, "layers").ok_or("the worker sent no pictures")?;
    let layers = layers.unchecked_into::<js_sys::Uint8Array>().to_vec();
    Ok((vec![pack_zeros(&middle_columns(&layers))], ms))
}
