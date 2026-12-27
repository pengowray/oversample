//! Pieces measured in a worker, so that the page keeps its time for drawing.
//!
//! The worker (`js/measure-worker.js`) runs the app's own WebAssembly module,
//! with a memory of its own. Which measures it does is up to
//! `oversample_core::measure::worker`.
//!
//! It starts when the first piece could go there, and stops when it has had none
//! for a minute. While it starts, the page measures short pieces itself, and long
//! ones wait. Where it can't start, the page measures all of them.

use super::now_ms;
use super::queue::Priority;
use crate::web_util::{sleep_ms, within};
use futures_channel::oneshot;
use js_sys::{Array, Float32Array, Float64Array, Function, Object, Promise, Reflect, Uint8Array};
use oversample_core::measure::{worker, Measure, Pace, PieceSound, Span};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::marker::PhantomData;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{MessageEvent, Worker};

const SCRIPT: &str = include_str!("../../js/measure-worker.js");
/// The worker stops when it has had no piece for this long.
const IDLE_MS: i32 = 60_000;
/// After it failed, it is not started again before this long.
const RETRY_MS: f64 = 60_000.0;
/// A worker with a piece that has sent nothing for this long is taken for lost:
/// a phone can end one without an error. It sends something every second.
const SILENT_MS: i32 = 10_000;
/// One that has not started after this long too.
const START_MS: i32 = 5_000;
const START_LOOK_MS: i32 = 10;
/// While a piece is in the worker, the page looks this often whether it still
/// needs it.
const LOOK_MS: i32 = 100;

/// A piece that the worker measured, and the time it took, ms.
pub struct Made<P> {
    pub piece: P,
    pub ms: f64,
}

type Answer = Option<Made<Vec<u8>>>;

struct Client {
    worker: Worker,
    /// The address of [`SCRIPT`].
    script: String,
    ready: bool,
    /// The pieces sent to it and not answered yet, by the message's id.
    asked: Vec<(u32, oneshot::Sender<Answer>)>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.worker.terminate();
        let _ = web_sys::Url::revoke_object_url(&self.script);
    }
}

thread_local! {
    static CLIENT: RefCell<Option<Client>> = const { RefCell::new(None) };
    static NEXT_ID: Cell<u32> = const { Cell::new(0) };
    /// How many messages came from it.
    static HEARD: Cell<u32> = const { Cell::new(0) };
    /// When it last failed.
    static FAILED_MS: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
}

#[wasm_bindgen]
extern "C" {
    type ImportMeta;

    #[wasm_bindgen(method, getter)]
    fn url(this: &ImportMeta) -> String;

    /// `import.meta` of the app's own script, for its address.
    #[wasm_bindgen(thread_local_v2, js_namespace = import, js_name = meta)]
    static IMPORT_META: ImportMeta;
}

fn object(fields: &[(&str, &JsValue)]) -> Object {
    let o = Object::new();
    for (name, value) in fields {
        let _ = Reflect::set(&o, &(*name).into(), value);
    }
    o
}

fn field(of: &JsValue, name: &str) -> JsValue {
    Reflect::get(of, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

impl Client {
    fn new() -> Result<Self, JsValue> {
        let parts = Array::of1(&SCRIPT.into());
        let how = web_sys::BlobPropertyBag::new();
        how.set_type("text/javascript");
        let script = web_sys::Blob::new_with_str_sequence_and_options(&parts, &how)?;
        let script = web_sys::Url::create_object_url_with_blob(&script)?;
        let worker = Worker::new(&script)?;
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(on_message);
        let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(|ev: web_sys::Event| {
            let why = ev.dyn_ref::<web_sys::ErrorEvent>().map(|e| e.message());
            failed(&why.unwrap_or_default());
        });
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        let url = IMPORT_META.with(ImportMeta::url);
        let fields = [("module", &wasm_bindgen::module()), ("url", &url.into())];
        worker.post_message(&object(&fields))?;
        Ok(Self {
            worker,
            script,
            ready: false,
            asked: Vec::new(),
            _on_message: on_message,
            _on_error: on_error,
        })
    }
}

/// Ends the worker. The page measures the pieces that it had.
fn stop() {
    // Out of the cell first: whoever waits for an answer goes on at once.
    let client = CLIENT.with(|c| c.borrow_mut().take());
    drop(client);
}

fn failed(why: &str) {
    log::warn!("The measuring worker stopped: {why}");
    FAILED_MS.set(now_ms());
    stop();
}

fn on_message(ev: MessageEvent) {
    HEARD.set(HEARD.get().wrapping_add(1));
    let data = ev.data();
    let ready = field(&data, "ready");
    if ready.is_falsy() && !ready.is_undefined() {
        failed(&field(&data, "why").as_string().unwrap_or_default());
        return;
    }
    let answered = CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut()?;
        if ready.is_truthy() {
            client.ready = true;
            return None;
        }
        let id = field(&data, "id").as_f64()? as u32;
        let i = client.asked.iter().position(|(of, _)| *of == id)?;
        Some(client.asked.swap_remove(i).1)
    });
    if let Some(answered) = answered {
        let piece = field(&data, "piece").dyn_into::<Uint8Array>().ok();
        let _ = answered.send(piece.map(|bytes| Made {
            piece: bytes.to_vec(),
            ms: field(&data, "ms").as_f64().unwrap_or(0.0),
        }));
    }
}

/// The worker can take a piece now. If there is none, it is started.
fn ready() -> bool {
    CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(client) = c.as_ref() {
            return client.ready;
        }
        if now_ms() - FAILED_MS.get() > RETRY_MS {
            match Client::new() {
                Ok(client) => {
                    *c = Some(client);
                    stop_when_idle();
                }
                Err(e) => {
                    log::warn!("The measuring worker did not start: {e:?}");
                    FAILED_MS.set(now_ms());
                }
            }
        }
        false
    })
}

/// Stops the worker in [`IDLE_MS`], unless it gets another piece.
fn stop_when_idle() {
    let last = NEXT_ID.get();
    spawn_local(async move {
        crate::web_util::sleep_ms(IDLE_MS).await;
        let busy = CLIENT.with(|c| c.borrow().as_ref().is_some_and(|c| !c.asked.is_empty()));
        if NEXT_ID.get() == last && !busy {
            stop();
        }
    });
}

/// Whether [`piece`] can give the pieces of `M`: now, or soon for long ones.
/// Starts the worker if there is none.
pub fn takes<M: Measure>() -> bool {
    let Some(wire) = M::WIRE else {
        return false;
    };
    ready() || wire.is_long() && starting()
}

fn starting() -> bool {
    CLIENT.with(|c| c.borrow().as_ref().is_some_and(|c| !c.ready))
}

/// Why the worker did not make a piece.
pub enum NotMade {
    /// It has to be measured here.
    NoWorker,
    /// Nobody needs it any more.
    NotNeeded,
}

/// Waits for `done`, looking every [`LOOK_MS`] whether the piece is still
/// `needed` and the worker still there.
async fn wait_for<T>(
    done: impl Future<Output = T>,
    mut needed: impl FnMut() -> bool,
    silent_ms: i32,
) -> Result<T, NotMade> {
    let mut done = std::pin::pin!(done);
    let mut heard = HEARD.get();
    let mut silent = 0;
    loop {
        if let Some(done) = within(LOOK_MS, done.as_mut()).await {
            return Ok(done);
        }
        if !needed() {
            return Err(NotMade::NotNeeded);
        }
        // Counted in looks, not in time: a page that was asleep looks once.
        silent = if HEARD.get() == heard { silent + 1 } else { 0 };
        heard = HEARD.get();
        if silent * LOOK_MS >= silent_ms {
            failed("no answer");
            return Err(NotMade::NoWorker);
        }
    }
}

/// A piece that the worker has been asked for.
pub struct Asked<M> {
    id: u32,
    answer: oneshot::Receiver<Answer>,
    urgent: Priority,
    of: PhantomData<M>,
}

/// Asks the worker for a piece, once it has started. The samples are not needed
/// after this. The worker does the most urgent piece first: `needed` gives how
/// urgent this one is now, or `None` when nobody needs it any more.
pub async fn ask<M: Measure>(
    settings: &M::Settings,
    sound: &PieceSound<'_>,
    needed: &dyn Fn() -> Option<Priority>,
) -> Result<Asked<M>, NotMade> {
    let started = async {
        while starting() {
            sleep_ms(START_LOOK_MS).await;
        }
    };
    wait_for(started, || needed().is_some(), START_MS).await?;
    let urgent = needed().ok_or(NotMade::NotNeeded)?;
    let (id, answer) = send::<M>(settings, sound, urgent).ok_or(NotMade::NoWorker)?;
    Ok(Asked {
        id,
        answer,
        urgent,
        of: PhantomData,
    })
}

/// The piece, when the worker has made it. `needed`: as for [`ask`].
pub async fn answer<M: Measure>(
    asked: Asked<M>,
    needed: &dyn Fn() -> Option<Priority>,
) -> Result<Made<M::Piece>, NotMade> {
    let Asked {
        id,
        answer,
        mut urgent,
        ..
    } = asked;
    let look = || {
        let now = needed();
        if now != Some(urgent) {
            tell(id, now);
            urgent = now.unwrap_or(urgent);
        }
        now.is_some()
    };
    let answer = wait_for(answer, look, SILENT_MS).await;
    stop_when_idle();
    let read = |Made { piece, ms }: Made<Vec<u8>>| {
        let piece = M::WIRE?.piece(&piece)?;
        Some(Made { piece, ms })
    };
    // An error: the worker was ended.
    let made = answer?.ok().flatten().and_then(read);
    made.ok_or(NotMade::NoWorker)
}

/// Tells the worker how urgent a piece is now. `None`: nobody needs it.
fn tell(id: u32, urgent: Option<Priority>) {
    CLIENT.with(|c| {
        if let Some(client) = c.borrow_mut().as_mut() {
            if urgent.is_none() {
                client.asked.retain(|(of, _)| *of != id);
            }
            let rank = urgent.map_or(-1, |p| p as i32);
            let message = object(&[("change", &id.into()), ("rank", &rank.into())]);
            let _ = client.worker.post_message(&message);
        }
    });
}

/// Sends a piece to the worker. `None`: there is none, or it can't be sent.
fn send<M: Measure>(
    settings: &M::Settings,
    sound: &PieceSound<'_>,
    urgent: Priority,
) -> Option<(u32, oneshot::Receiver<Answer>)> {
    let settings = M::WIRE?.settings(settings)?;
    let views = Array::new();
    let transfer = Array::new();
    for view in sound.views {
        let samples = Float32Array::from(&view[..]);
        transfer.push(&samples.buffer());
        views.push(&samples);
    }
    let Span {
        start,
        end,
        from,
        to,
    } = sound.span;
    let numbers = [sound.total, start, end, from, to].map(|n| n as f64);
    let numbers = [&[f64::from(sound.rate)][..], &numbers].concat();
    let id = NEXT_ID.get().wrapping_add(1);
    NEXT_ID.set(id);
    let message = object(&[
        ("id", &id.into()),
        ("rank", &(urgent as i32).into()),
        ("name", &M::NAME.into()),
        ("settings", &Uint8Array::from(&settings[..])),
        ("numbers", &Float64Array::from(&numbers[..])),
        ("alone", &sound.alone.into()),
        ("views", &views),
    ]);
    CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut().filter(|c| c.ready)?;
        (client.worker)
            .post_message_with_transfer(&message, &transfer)
            .ok()?;
        let (tx, rx) = oneshot::channel();
        client.asked.push((id, tx));
        Some((id, rx))
    })
}

/// The pauses of a piece in the worker: `rest` in `js/measure-worker.js`.
struct WorkerPace(Function);

impl Pace for WorkerPace {
    async fn rest(&self) -> Option<()> {
        let pause = self.0.call0(&JsValue::NULL).ok()?;
        match pause.dyn_into::<Promise>() {
            Ok(pause) => JsFuture::from(pause).await.ok()?.is_truthy().then_some(()),
            Err(_) => Some(()),
        }
    }
}

/// Runs in the worker: one piece for the measure `name`. `numbers`: the sample
/// rate, the samples in the whole sound, and the piece's [`Span`].
#[wasm_bindgen]
pub async fn measure_piece(
    name: String,
    settings: Vec<u8>,
    numbers: Vec<f64>,
    alone: bool,
    views: Array,
    rest: Function,
) -> Option<Uint8Array> {
    let &[rate, total, start, end, from, to] = &numbers[..] else {
        return None;
    };
    // Taken out of the array: a long piece can have 17 MB of samples, and the
    // script still has the array while it is measured.
    let samples: Vec<Vec<f32>> = (0..views.length())
        .map(|_| views.shift().unchecked_into::<Float32Array>().to_vec())
        .collect();
    let sound = PieceSound {
        rate: rate as u32,
        total: total as u64,
        span: Span {
            start: start as u64,
            end: end as u64,
            from: from as u64,
            to: to as u64,
        },
        alone,
        views: &samples,
    };
    let piece = worker::answer(&name, &settings, &sound, &WorkerPace(rest)).await?;
    Some(Uint8Array::from(&piece[..]))
}
