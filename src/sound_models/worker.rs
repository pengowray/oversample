//! The worker that the networks run in.
//!
//! It starts when a network is first asked for, gets each network's file once,
//! and stops a minute after its last answer, which frees its memory. The next
//! question starts it again.

use crate::state::AppState;
use crate::web_util::within;
use futures_channel::oneshot;
use leptos::prelude::*;
use oversample_core::measure::{Cut, Edges, Pace, PieceSound};
use oversample_ipc::classifier::catalog::BEATS;
use oversample_ipc::classifier::{attach, FromWorker, ToWorker};
use oversample_ipc::sound_models::SoundModel;
use reactive_stores::Store;
use std::cell::{Cell, RefCell};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{MessageEvent, Worker};

/// The loader Trunk writes next to `index.html` (`data-loader-shim`).
const WORKER_URL: &str = "birdnet-worker_loader.js";
/// The worker stops when it has had no question for this long.
const IDLE_MS: i32 = 60_000;
/// The worker has read a network's file in less than this. One from an older version
/// of the app, which the browser may have kept, does not know the message and never
/// answers.
const LOAD_MS: i32 = 20_000;
const NO_ANSWER: &str = "no answer from the worker";
/// After a failure, no new try before this long.
const RETRY_MS: f64 = 30_000.0;

/// The state of the networks, in `AppState::sound_models`.
#[derive(Clone, Debug, Default, Store)]
pub struct SoundModelsState {
    pub notes: Status,
    pub speech: Status,
    pub beats: Status,
    pub players: Status,
    /// Goes up when `crate::live_sounds` has heard more.
    pub heard_live: u32,
}

/// Whether a network can be used.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    NotLoaded,
    Loading,
    /// It has worked. The worker may have stopped since, and starts again by
    /// itself.
    Ready,
    Failed(String),
}

#[derive(Clone, PartialEq)]
enum Wait {
    Started,
    Loaded(SoundModel),
    Heard(u32),
}

type Answer = Result<Vec<f32>, String>;

struct Client {
    worker: Worker,
    started: bool,
    /// The networks it has.
    has: Vec<SoundModel>,
    /// The networks whose file is on its way.
    loading: Vec<SoundModel>,
    waiters: Vec<(Wait, oneshot::Sender<Answer>)>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.worker.terminate();
    }
}

impl Client {
    fn new() -> Result<Self, String> {
        let worker = Worker::new(WORKER_URL).map_err(|e| format!("{e:?}"))?;
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(on_message);
        let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(|ev: web_sys::Event| {
            let message = (ev.dyn_ref::<web_sys::ErrorEvent>())
                .map(|e| e.message())
                .filter(|m| !m.is_empty());
            stop(&message.unwrap_or_else(|| "the worker could not load or crashed".into()));
        });
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        Ok(Self {
            worker,
            started: false,
            has: Vec::new(),
            loading: Vec::new(),
            waiters: Vec::new(),
            _on_message: on_message,
            _on_error: on_error,
        })
    }

    fn wait(&mut self, what: Wait) -> oneshot::Receiver<Answer> {
        let (tx, rx) = oneshot::channel();
        self.waiters.push((what, tx));
        rx
    }

    fn answer(&mut self, of: impl Fn(&Wait) -> bool, answer: &Answer) {
        let (hit, keep) = (std::mem::take(&mut self.waiters).into_iter()).partition(|(w, _)| of(w));
        self.waiters = keep;
        let hit: Vec<(Wait, oneshot::Sender<Answer>)> = hit;
        for (_, tx) in hit {
            let _ = tx.send(answer.clone());
        }
    }

    fn post(&self, msg: &ToWorker, name: &str, value: &JsValue, buffer: &JsValue) {
        let Ok(inner) = serde_wasm_bindgen::to_value(msg) else {
            return;
        };
        let obj = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&obj, &attach::MSG.into(), &inner);
        let _ = js_sys::Reflect::set(&obj, &name.into(), value);
        let transfer = js_sys::Array::of1(buffer);
        let _ = self.worker.post_message_with_transfer(&obj, &transfer);
    }
}

thread_local! {
    static CLIENT: RefCell<Option<Client>> = const { RefCell::new(None) };
    static NEXT_REQ: Cell<u32> = const { Cell::new(0) };
    /// When a network last failed, by `Date.now()`.
    static FAILED: Cell<[f64; 4]> = const { Cell::new([f64::NEG_INFINITY; 4]) };
}

/// Stops the worker. Whoever waits for it gets `why`.
fn stop(why: &str) {
    let client = CLIENT.with(|c| c.borrow_mut().take());
    if let Some(mut client) = client {
        client.answer(|_| true, &Err(why.to_string()));
    }
}

fn on_message(ev: MessageEvent) {
    let data = ev.data();
    let inner = js_sys::Reflect::get(&data, &attach::MSG.into()).unwrap_or(JsValue::UNDEFINED);
    let Ok(msg) = serde_wasm_bindgen::from_value::<FromWorker>(inner) else {
        return;
    };
    CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        let Some(client) = c.as_mut() else {
            return;
        };
        match msg {
            FromWorker::Ready => {
                client.started = true;
                client.answer(|w| *w == Wait::Started, &Ok(Vec::new()));
            }
            FromWorker::Loaded { key, .. } => {
                let model = SoundModel::ALL.into_iter().find(|m| m.file() == key);
                if let Some(model) = model {
                    client.has.push(model);
                    client.loading.retain(|m| *m != model);
                    client.answer(|w| *w == Wait::Loaded(model), &Ok(Vec::new()));
                }
            }
            FromWorker::Heard { req } => {
                let readings = js_sys::Reflect::get(&data, &attach::EMBEDDING.into())
                    .ok()
                    .and_then(|v| v.dyn_into::<js_sys::Float32Array>().ok())
                    .map(|a| a.to_vec())
                    .unwrap_or_default();
                client.answer(|w| *w == Wait::Heard(req), &Ok(readings));
            }
            FromWorker::Error { run, error } => {
                let failed = |w: &Wait| match run {
                    Some(req) => *w == Wait::Heard(req),
                    None => matches!(w, Wait::Loaded(_)),
                };
                if run.is_none() {
                    client.loading.clear();
                }
                client.answer(failed, &Err(error.to_string()));
            }
            _ => {}
        }
    });
}

async fn answer(rx: oneshot::Receiver<Answer>) -> Answer {
    rx.await
        .unwrap_or_else(|_| Err("the worker stopped".into()))
}

/// Starts the worker and gives it `model`, unless it has it.
async fn load(model: SoundModel) -> Result<(), String> {
    let started = CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            *c = Some(Client::new()?);
        }
        Ok::<_, String>(
            c.as_mut()
                .filter(|c| !c.started)
                .map(|c| c.wait(Wait::Started)),
        )
    })?;
    if let Some(rx) = started {
        answer(rx).await?;
    }
    enum Next {
        Done,
        Wait(oneshot::Receiver<Answer>),
        Fetch,
    }
    let next = CLIENT.with(|c| {
        let mut c = c.borrow_mut();
        let client = c.as_mut().ok_or("the worker stopped")?;
        Ok::<_, String>(if client.has.contains(&model) {
            Next::Done
        } else if client.loading.contains(&model) {
            Next::Wait(client.wait(Wait::Loaded(model)))
        } else {
            client.loading.push(model);
            Next::Fetch
        })
    })?;
    let rx = match next {
        Next::Done => return Ok(()),
        Next::Wait(rx) => rx,
        Next::Fetch => {
            let bytes = match model {
                SoundModel::Beats => (crate::classifier::store::read(&BEATS).await)
                    .map_err(|e| e.to_string()),
                _ => crate::components::file_sidebar::fetch_bytes(model.file()).await,
            };
            let rx = CLIENT.with(|c| {
                let mut c = c.borrow_mut();
                let client = c.as_mut().ok_or("the worker stopped")?;
                match bytes {
                    Ok(bytes) => {
                        let bytes = js_sys::Uint8Array::from(&bytes[..]);
                        let buffer = bytes.buffer();
                        let msg = ToWorker::LoadSound { model };
                        client.post(&msg, attach::BYTES, &buffer, &buffer);
                        Ok(client.wait(Wait::Loaded(model)))
                    }
                    Err(e) => {
                        let e = format!("{}: {e}", model.file());
                        client.loading.retain(|m| *m != model);
                        client.answer(|w| *w == Wait::Loaded(model), &Err(e.clone()));
                        Err(e)
                    }
                }
            })?;
            let Some(answer) = within(LOAD_MS, answer(rx)).await else {
                stop(NO_ANSWER);
                return Err(NO_ANSWER.into());
            };
            return answer.map(|_| ());
        }
    };
    answer(rx).await.map(|_| ())
}

fn status(state: AppState, model: SoundModel) -> Status {
    match model {
        SoundModel::Notes => state.sound_models.notes().get(),
        SoundModel::Speech => state.sound_models.speech().get(),
        SoundModel::Beats => state.sound_models.beats().get(),
        SoundModel::Players => state.sound_models.players().get(),
    }
}

fn set_status(state: AppState, model: SoundModel, to: Status) {
    match model {
        SoundModel::Notes => state.sound_models.notes().set(to),
        SoundModel::Speech => state.sound_models.speech().set(to),
        SoundModel::Beats => state.sound_models.beats().set(to),
        SoundModel::Players => state.sound_models.players().set(to),
    }
}

fn failed(state: AppState, model: SoundModel, why: String) {
    state.log_debug("warn", format!("{}: {why}", model.file()));
    let mut at = FAILED.get();
    at[model as usize] = js_sys::Date::now();
    FAILED.set(at);
    set_status(state, model, Status::Failed(why));
}

/// It is too early to load `model` again after it failed.
fn failed_just_now(model: SoundModel) -> bool {
    js_sys::Date::now() - FAILED.get()[model as usize] <= RETRY_MS
}

/// Loads `model` if it has not been. False when it can't be used, also for
/// [`RETRY_MS`] after it failed.
pub async fn get_ready(state: AppState, model: SoundModel) -> bool {
    STATE.set(Some(state));
    match untrack(|| status(state, model)) {
        Status::Ready => return true,
        Status::Failed(_) if failed_just_now(model) => return false,
        _ => {}
    }
    set_status(state, model, Status::Loading);
    let loaded = load(model).await;
    stop_when_idle();
    match loaded {
        Ok(()) => set_status(state, model, Status::Ready),
        Err(why) => {
            failed(state, model, why);
            return false;
        }
    }
    true
}

/// `model` can be used now. If not, loading it begins, and this changes when it
/// is there. Tracked.
pub fn ready(state: AppState, model: SoundModel) -> bool {
    let start = match status(state, model) {
        Status::Ready => return true,
        Status::Loading => false,
        Status::NotLoaded => true,
        Status::Failed(_) => !failed_just_now(model),
    };
    if start {
        spawn_local(async move {
            get_ready(state, model).await;
        });
    }
    false
}

/// Why `model` can't be used, if it failed. Tracked.
pub fn trouble(state: AppState, model: SoundModel) -> Option<String> {
    match status(state, model) {
        Status::Failed(why) => Some(why),
        _ => None,
    }
}

/// Stops the worker in [`IDLE_MS`], unless it gets another question.
fn stop_when_idle() {
    let last = NEXT_REQ.get();
    spawn_local(async move {
        crate::web_util::sleep_ms(IDLE_MS).await;
        let busy = CLIENT.with(|c| {
            (c.borrow().as_ref()).is_some_and(|c| !c.waiters.is_empty() || !c.loading.is_empty())
        });
        if NEXT_REQ.get() == last && !busy {
            stop("not used");
        }
    });
}

/// How the sound is cut for `model`: `windows` of its windows in a piece.
pub(super) fn cut(model: SoundModel, windows: u32, rate: u32) -> Cut {
    let samples = |s: f64| (s * f64::from(rate)).round() as u64;
    let around = samples(model.around_s());
    Cut {
        len: samples(f64::from(windows) * model.step_s()),
        lead: around,
        trail: around,
        edges: Edges::Whole,
    }
}

/// The readings of the first view of `sound`: [`SoundModel::values`] numbers for
/// each. `None` when the network can't be used, which [`trouble`] then says.
pub(super) async fn hear(
    model: SoundModel,
    sound: &PieceSound<'_>,
    pace: &impl Pace,
) -> Option<Vec<f32>> {
    pace.rest().await?;
    let secs = sound.span.len() as f64 / f64::from(sound.rate);
    let frames = (secs * model.per_second()).round().max(1.0) as usize;
    let windows = frames.div_ceil(model.frames()) as u32;
    let samples = sound.views.first()?;
    let lead = (sound.span.start - sound.span.from) as i32;
    let heard = pace.lend(ask(model, samples, sound.rate, lead, windows, 0));
    let mut readings = heard.await?;
    readings.truncate(frames * model.values());
    Some(readings)
}

/// The readings of one window in sound from the microphone, up to its last one:
/// `samples` end there. The first of the [`SoundModel::frames`] is at sample `lead`,
/// which can be before the first one.
pub(crate) async fn hear_live(
    model: SoundModel,
    samples: &[f32],
    rate: u32,
    lead: i32,
) -> Option<Vec<f32>> {
    // Longer than any device takes.
    let ask = ask(model, samples, rate, lead, 1, model.latest() as u32);
    let heard = within(LOAD_MS, ask).await;
    if heard.is_none() {
        stop(NO_ANSWER);
        failed(STATE.get()?, model, NO_ANSWER.into());
    }
    heard?
}

/// Asks the worker for `windows` windows of readings ([`ToWorker::Hear`]).
async fn ask(
    model: SoundModel,
    samples: &[f32],
    source_rate: u32,
    lead: i32,
    windows: u32,
    late: u32,
) -> Option<Vec<f32>> {
    let samples = js_sys::Float32Array::from(samples);
    let heard = async {
        load(model).await?;
        let req = NEXT_REQ.get().wrapping_add(1);
        NEXT_REQ.set(req);
        let msg = ToWorker::Hear {
            req,
            model,
            source_rate,
            lead,
            windows,
            late,
        };
        let rx = CLIENT.with(|c| {
            let mut c = c.borrow_mut();
            let client = c.as_mut().ok_or("the worker stopped")?;
            client.post(&msg, attach::SAMPLES, &samples, &samples.buffer());
            Ok::<_, String>(client.wait(Wait::Heard(req)))
        })?;
        answer(rx).await
    };
    let heard = heard.await;
    stop_when_idle();
    match heard {
        Ok(readings) => Some(readings),
        Err(why) => {
            failed(STATE.get()?, model, why);
            None
        }
    }
}

thread_local! {
    /// The app's state, for [`failed`]: a measure has no access to it.
    static STATE: Cell<Option<AppState>> = const { Cell::new(None) };
}
