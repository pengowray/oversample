//! The source layers worker: the classifier worker's WASM, started on its
//! own, with the source layers model loaded. One request at a time; the
//! caller waits for each answer before sending the next.

use futures_channel::oneshot;
use oversample_ipc::classifier::{attach, FromWorker, ModelPart, ToWorker};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{MessageEvent, Worker};

/// The loader Trunk writes for the model worker.
const WORKER_URL: &str = "birdnet-worker_loader.js";
const MODEL_KEY: &str = "source-layers";

/// What the worker sent: a message and the pictures that came with it.
type Incoming = Result<(FromWorker, Option<js_sys::Uint8Array>), String>;

#[derive(Default)]
struct Mailbox {
    queue: VecDeque<Incoming>,
    waiting: Option<oneshot::Sender<Incoming>>,
}

impl Mailbox {
    fn push(&mut self, item: Incoming) {
        match self.waiting.take() {
            Some(tx) => {
                let _ = tx.send(item);
            }
            None => self.queue.push_back(item),
        }
    }
}

struct Link {
    worker: Worker,
    mailbox: Rc<RefCell<Mailbox>>,
    /// The model is loaded and requests can be sent.
    ready: bool,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.worker.terminate();
    }
}

thread_local! {
    static LINK: RefCell<Option<Link>> = const { RefCell::new(None) };
    static NEXT_REQ: Cell<u32> = const { Cell::new(1) };
}

pub fn is_ready() -> bool {
    LINK.with(|l| l.borrow().as_ref().is_some_and(|l| l.ready))
}

/// Stops the worker. A request waiting for an answer gets an error.
pub fn stop() {
    LINK.with(|l| *l.borrow_mut() = None);
}

fn get(obj: &JsValue, name: &str) -> Option<JsValue> {
    js_sys::Reflect::get(obj, &JsValue::from_str(name))
        .ok()
        .filter(|v| !v.is_undefined() && !v.is_null())
}

fn spawn_worker() -> Result<(), String> {
    let worker = Worker::new(WORKER_URL).map_err(|e| format!("{e:?}"))?;
    let mailbox = Rc::new(RefCell::new(Mailbox::default()));
    let inbox = mailbox.clone();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
        let data = ev.data();
        let inner = get(&data, attach::MSG).unwrap_or(JsValue::UNDEFINED);
        let item = match serde_wasm_bindgen::from_value::<FromWorker>(inner) {
            Ok(msg) => Ok((
                msg,
                get(&data, attach::LAYERS).map(|v| v.unchecked_into::<js_sys::Uint8Array>()),
            )),
            Err(e) => Err(format!("unreadable message: {e}")),
        };
        inbox.borrow_mut().push(item);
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
    LINK.with(|l| {
        *l.borrow_mut() = Some(Link {
            worker,
            mailbox,
            ready: false,
            _on_message: on_message,
            _on_error: on_error,
        })
    });
    Ok(())
}

fn post(msg: &ToWorker, extra: Option<(&str, &JsValue, &JsValue)>) {
    LINK.with(|l| {
        let l = l.borrow();
        let Some(link) = l.as_ref() else {
            return;
        };
        let Ok(inner) = serde_wasm_bindgen::to_value(msg) else {
            return;
        };
        let obj = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&obj, &attach::MSG.into(), &inner);
        let _ = match extra {
            Some((name, value, buffer)) => {
                let _ = js_sys::Reflect::set(&obj, &JsValue::from_str(name), value);
                link.worker
                    .post_message_with_transfer(&obj, &js_sys::Array::of1(buffer))
            }
            None => link.worker.post_message(&obj),
        };
    });
}

/// The worker's next message. An error when the worker is gone.
async fn next() -> Incoming {
    let rx = LINK.with(|l| {
        let l = l.borrow();
        let link = l.as_ref()?;
        let mut mailbox = link.mailbox.borrow_mut();
        if let Some(item) = mailbox.queue.pop_front() {
            return Some(Ok(item));
        }
        let (tx, rx) = oneshot::channel();
        mailbox.waiting = Some(tx);
        Some(Err(rx))
    });
    match rx {
        None => Err("the worker was stopped".into()),
        Some(Ok(item)) => item,
        Some(Err(rx)) => rx
            .await
            .unwrap_or_else(|_| Err("the worker was stopped".into())),
    }
}

/// The model file as an `ArrayBuffer`. It stays on the JavaScript side, so
/// the app's WASM memory, which never shrinks, does not hold a copy.
async fn fetch_model() -> Result<js_sys::ArrayBuffer, String> {
    use wasm_bindgen_futures::JsFuture;
    let window = web_sys::window().ok_or("no window")?;
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str(super::MODEL_URL))
        .await
        .map_err(|e| format!("fetch error: {e:?}"))?
        .dyn_into()
        .map_err(|_| "not a response".to_string())?;
    if !resp.ok() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let body = resp.array_buffer().map_err(|e| format!("{e:?}"))?;
    JsFuture::from(body)
        .await
        .map_err(|e| format!("{e:?}"))?
        .dyn_into()
        .map_err(|_| "not an ArrayBuffer".to_string())
}

/// Starts the worker, downloads the model and loads it.
pub async fn start() -> Result<(), String> {
    stop();
    let model = fetch_model()
        .await
        .map_err(|e| format!("model download failed: {e}"))?;
    spawn_worker().map_err(|e| format!("the worker could not start: {e}"))?;
    let mut model = Some(model);
    loop {
        let (msg, _) = next().await?;
        match msg {
            FromWorker::Ready => {
                let Some(m) = model.take() else { continue };
                let buffer: JsValue = m.into();
                post(
                    &ToWorker::Load {
                        key: MODEL_KEY.into(),
                        part: ModelPart::SourceLayers,
                    },
                    Some((attach::BYTES, &buffer, &buffer)),
                );
            }
            FromWorker::Loaded { ms, .. } => {
                web_sys::console::log_1(
                    &format!("source layers: model built in {ms:.0} ms").into(),
                );
                LINK.with(|l| {
                    if let Some(l) = l.borrow_mut().as_mut() {
                        l.ready = true;
                    }
                });
                return Ok(());
            }
            FromWorker::Error { error, .. } => {
                stop();
                return Err(error.to_string());
            }
            _ => {}
        }
    }
}

/// Runs the network on `samples` ([`super::SOURCE_LAYERS_INPUT`] of them).
/// Gives the pictures and the time the network took, in ms.
pub async fn run(samples: Vec<f32>) -> Result<(Vec<u8>, f64), String> {
    let req = NEXT_REQ.with(|n| {
        let r = n.get();
        n.set(r.wrapping_add(1));
        r
    });
    let array = js_sys::Float32Array::from(samples.as_slice());
    drop(samples);
    let buffer: JsValue = array.buffer().into();
    let value: JsValue = array.into();
    post(
        &ToWorker::SourceLayers { req },
        Some((attach::SAMPLES, &value, &buffer)),
    );
    loop {
        let (msg, layers) = next().await?;
        match msg {
            FromWorker::SourceLayers { req: r, ms } if r == req => {
                let layers = layers.ok_or("the worker sent no pictures")?;
                return Ok((layers.to_vec(), ms));
            }
            FromWorker::Error { error, .. } => return Err(error.to_string()),
            _ => {}
        }
    }
}
