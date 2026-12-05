//! The source layers workers: `js/source-layers-worker.js`, which runs the
//! model with onnxruntime-web. Each worker loads the model itself, from the
//! localhost file or from the app's store in OPFS, so the page never holds a
//! copy of it. Several workers, each with its own copy of the
//! model and one thread, each computing one tile at a time: a tile takes
//! about 4 s on one thread, and the workers compute different tiles side by
//! side. A worker is started when a tile needs one and no worker is free, up
//! to [`pool_size`], and all of them are stopped when the overlay is turned
//! off.

use super::ModelSource;
use futures_channel::oneshot;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{MessageEvent, Worker};

/// The worker script, copied to the root of the build by index.html.
const WORKER_URL: &str = "source-layers-worker.js";

/// Most workers at once. Each holds about 335 MB (the model and the
/// network's working memory), so the number is kept below the number of
/// cores and at most 4.
pub fn pool_size() -> usize {
    let cores = web_sys::window()
        .map(|w| w.navigator().hardware_concurrency())
        .unwrap_or(1.0) as usize;
    (cores / 2).saturating_sub(1).clamp(1, 4)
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

/// True when a worker has its model loaded.
pub fn any_ready() -> bool {
    POOL.with(|p| p.borrow().iter().any(|l| l.ready))
}

/// Stops every worker. A request waiting for an answer gets an error.
pub fn stop() {
    let links = POOL.with(|p| std::mem::take(&mut *p.borrow_mut()));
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
fn spawn_worker() -> Result<u32, String> {
    let options = web_sys::WorkerOptions::new();
    options.set_type(web_sys::WorkerType::Module);
    let worker = Worker::new_with_options(WORKER_URL, &options).map_err(|e| format!("{e:?}"))?;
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

/// Starts a worker and loads the model from `source` in it. Gives the
/// worker's id; the worker is left busy.
async fn start(source: ModelSource) -> Result<u32, String> {
    let msg = load_message(source)?;
    let id = spawn_worker().map_err(|e| format!("the worker could not start: {e}"))?;
    with_link(id, |l| l.worker.post_message(&msg));
    let reply = match next(id).await {
        Ok(reply) => reply,
        Err(e) => {
            remove(id);
            return Err(e);
        }
    };
    match get_str(&reply, "type").as_str() {
        "loaded" => {
            let ms = get(&reply, "ms").and_then(|v| v.as_f64()).unwrap_or(0.0);
            web_sys::console::log_1(&format!("source layers: model built in {ms:.0} ms").into());
            with_link(id, |l| l.ready = true);
            Ok(id)
        }
        _ => {
            remove(id);
            Err(get_str(&reply, "error"))
        }
    }
}

/// A free worker with the model loaded, marked busy; or a new one, loading
/// the model from `source`, when none is free. [`run`] marks it free again.
pub async fn take(source: ModelSource) -> Result<u32, Failure> {
    let free = POOL.with(|p| {
        let mut p = p.borrow_mut();
        let link = p.iter_mut().find(|l| l.ready && !l.busy)?;
        link.busy = true;
        Some(link.id)
    });
    match free {
        Some(id) => Ok(id),
        None => start(source).await.map_err(|e| match e.as_str() {
            STOPPED => Failure::Stopped,
            _ => Failure::Load(format!("the model could not be loaded: {e}")),
        }),
    }
}

/// Runs the network on `samples` ([`super::SOURCE_LAYERS_INPUT`] of them) in
/// worker `id`, from [`take`], and marks it free again. Gives the pictures
/// and the time the network took, in ms.
pub async fn run(id: u32, samples: Vec<f32>) -> Result<(Vec<u8>, f64), Failure> {
    let req = NEXT_REQ.with(|n| {
        let r = n.get();
        n.set(r.wrapping_add(1));
        r
    });
    let array = js_sys::Float32Array::from(samples.as_slice());
    drop(samples);
    let msg = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&msg, &"type".into(), &"run".into());
    let _ = js_sys::Reflect::set(&msg, &"req".into(), &req.into());
    let _ = js_sys::Reflect::set(&msg, &"samples".into(), &array);
    with_link(id, |l| {
        l.worker
            .post_message_with_transfer(&msg, &js_sys::Array::of1(&array.buffer()))
    });
    let result = match next(id).await {
        Ok(reply) if get_str(&reply, "type") == "done" => {
            let ms = get(&reply, "ms").and_then(|v| v.as_f64()).unwrap_or(0.0);
            match get(&reply, "layers") {
                Some(layers) => Ok((layers.unchecked_into::<js_sys::Uint8Array>().to_vec(), ms)),
                None => Err(Failure::Run("the worker sent no pictures".into())),
            }
        }
        Ok(reply) => Err(Failure::Run(get_str(&reply, "error"))),
        Err(e) if e == STOPPED => Err(Failure::Stopped),
        Err(e) => Err(Failure::Run(e)),
    };
    if result.is_ok() {
        with_link(id, |l| l.busy = false);
    } else {
        remove(id);
    }
    result
}
