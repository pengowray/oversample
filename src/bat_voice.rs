//! Synthetic recordings from the bat voice synthesizer: a physical model of a
//! bat's larynx, vocal tract and mouth. The model is JavaScript and runs in
//! its own worker, `js/bat-voice-worker.js`, which is made in the
//! bat-voice-synth repository (`tools/bundle_oversample.mjs`) and not edited
//! here. The worker gives a WAV file, which opens like any other recording
//! (`components/bat_voice_dialog.rs`).
//!
//! One job at a time. A new job, or [`stop`], ends the job before it: the
//! model's render cannot be interrupted, so its worker is terminated.

use futures_channel::oneshot;
use js_sys::{Array, Object, Reflect, Uint8Array};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{MessageEvent, Worker};

/// The worker script, copied to the root of the build by index.html. The
/// version makes a new release load the new script instead of a cached one.
const WORKER_URL: &str = concat!("bat-voice-worker.js?v=", env!("OVERSAMPLE_VERSION"));

/// Sample rate of the recordings, Hz. The model's calls reach about 150 kHz.
pub const SAMPLE_RATE: u32 = 500_000;
/// A species of the model, with the names of its call sequences ("phrases"
/// in the model's code).
#[derive(Clone, Debug, PartialEq)]
pub struct Species {
    pub id: String,
    pub name: String,
    pub latin: String,
    pub phrases: Vec<String>,
    /// What a phrase is based on, where it is not recordings of the species: (phrase, note).
    pub notes: Vec<(String, String)>,
}

/// One of the model's flights or places for echoes: the id the worker takes
/// and the name shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

/// What the model offers: its species, flights ("none" first: the bat stays
/// in one place) and places for echoes ("none" first), and the range of
/// distances, m.
#[derive(Clone, Debug, PartialEq)]
pub struct Catalog {
    pub species: Vec<Species>,
    pub flights: Vec<Choice>,
    pub echoes: Vec<Choice>,
    pub near_m: f64,
    pub far_m: f64,
}

/// What to make. `distance_m` is the closest distance of a flight; a chase
/// has its own distances.
#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub species: String,
    pub phrase: String,
    pub flight: String,
    pub distance_m: f64,
    pub echo: String,
}

impl Recipe {
    fn fields(&self) -> [(&'static str, JsValue); 5] {
        [
            ("speciesId", self.species.as_str().into()),
            ("phrase", self.phrase.as_str().into()),
            ("flight", self.flight.as_str().into()),
            ("distanceM", self.distance_m.into()),
            ("echo", self.echo.as_str().into()),
        ]
    }
}

/// What a recipe gives, worked out without the sound.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub seconds: f64,
    pub calls: u32,
    /// Nearest and farthest distance of a call from the microphone, m.
    pub near_m: f64,
    pub far_m: f64,
}

/// A finished recording.
pub struct Made {
    pub wav: Vec<u8>,
    pub file_name: String,
}

type Answer = Rc<RefCell<Option<oneshot::Sender<Result<JsValue, String>>>>>;

/// The job that is running: its worker, the handlers it needs while it runs,
/// and where its answer goes.
struct Running {
    worker: Worker,
    answer: Answer,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
    /// The catalog, kept after the first time it is read.
    static CATALOG: RefCell<Option<Catalog>> = const { RefCell::new(None) };
}

/// Ends the running job. Its caller gets `Err(STOPPED)`.
pub fn stop() {
    if let Some(running) = RUNNING.with(|r| r.borrow_mut().take()) {
        running.worker.terminate();
        // dropping the sender ends the wait in `run`
        running.answer.borrow_mut().take();
    }
}

/// The error of a job that [`stop`] or a newer job ended.
pub const STOPPED: &str = "stopped";

fn get(obj: &JsValue, name: &str) -> JsValue {
    Reflect::get(obj, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

fn get_str(obj: &JsValue, name: &str) -> String {
    get(obj, name).as_string().unwrap_or_default()
}

/// Sends `job` to a new worker and waits for its last message. `on_progress`
/// gets (calls done, calls in all) while the worker renders.
async fn run(job: Object, on_progress: impl Fn(u32, u32) + 'static) -> Result<JsValue, String> {
    stop();
    let worker = Worker::new(WORKER_URL).map_err(|e| format!("{e:?}"))?;
    let (tx, rx) = oneshot::channel();
    let answer: Answer = Rc::new(RefCell::new(Some(tx)));
    let send = |answer: &Answer, value: Result<JsValue, String>| {
        if let Some(tx) = answer.borrow_mut().take() {
            let _ = tx.send(value);
        }
    };
    let to = answer.clone();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
        let data = ev.data();
        match get_str(&data, "kind").as_str() {
            "progress" => {
                let n = |k| get(&data, k).as_f64().unwrap_or(0.0) as u32;
                on_progress(n("done"), n("total"));
            }
            "error" => send(&to, Err(get_str(&data, "message"))),
            _ => send(&to, Ok(data)),
        }
    });
    let to = answer.clone();
    let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
        let message = ev
            .dyn_ref::<web_sys::ErrorEvent>()
            .map(|e| e.message())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "bat-voice-worker.js did not load".to_string());
        send(&to, Err(message));
    });
    worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    worker.post_message(&job).map_err(|e| format!("{e:?}"))?;
    RUNNING.with(|r| {
        *r.borrow_mut() = Some(Running {
            worker,
            answer,
            _on_message: on_message,
            _on_error: on_error,
        })
    });
    let result = rx.await.unwrap_or_else(|_| Err(STOPPED.to_string()));
    // this job's worker, unless a newer job has replaced it
    RUNNING.with(|r| {
        let mut r = r.borrow_mut();
        if r.as_ref()
            .is_some_and(|running| running.answer.borrow().is_none())
        {
            if let Some(running) = r.take() {
                running.worker.terminate();
            }
        }
    });
    result
}

fn job(kind: &str, fields: &[(&str, JsValue)]) -> Object {
    let job = Object::new();
    let _ = Reflect::set(&job, &"kind".into(), &kind.into());
    let _ = Reflect::set(&job, &"id".into(), &1.into());
    for (k, v) in fields {
        let _ = Reflect::set(&job, &(*k).into(), v);
    }
    job
}

fn choices(data: &JsValue, name: &str) -> Vec<Choice> {
    Array::from(&get(data, name))
        .iter()
        .map(|c| Choice {
            id: get_str(&c, "id"),
            name: get_str(&c, "name"),
        })
        .collect()
}

fn number(data: &JsValue, name: &str) -> f64 {
    get(data, name).as_f64().unwrap_or(0.0)
}

/// The model's species (in the model's order), flights and places for echoes.
pub async fn catalog() -> Result<Catalog, String> {
    if let Some(catalog) = CATALOG.with(|c| c.borrow().clone()) {
        return Ok(catalog);
    }
    let data = run(job("species", &[]), |_, _| {}).await?;
    let species: Vec<Species> = Array::from(&get(&data, "list"))
        .iter()
        .map(|s| Species {
            id: get_str(&s, "id"),
            name: get_str(&s, "name"),
            latin: get_str(&s, "latin"),
            phrases: Array::from(&get(&s, "phrases"))
                .iter()
                .filter_map(|p| p.as_string())
                .collect(),
            notes: Object::entries(&get(&s, "notes").unchecked_into())
                .iter()
                .filter_map(|pair| {
                    let pair = Array::from(&pair);
                    Some((pair.get(0).as_string()?, pair.get(1).as_string()?))
                })
                .collect(),
        })
        .collect();
    let catalog = Catalog {
        species,
        flights: choices(&data, "flights"),
        echoes: choices(&data, "echoes"),
        near_m: number(&data, "nearM"),
        far_m: number(&data, "farM"),
    };
    CATALOG.with(|c| *c.borrow_mut() = Some(catalog.clone()));
    Ok(catalog)
}

/// The length, calls and distances that `make` would give, in a few
/// milliseconds (a chase: a few hundred).
pub async fn plan(recipe: &Recipe) -> Result<Plan, String> {
    let data = run(job("plan", &recipe.fields()), |_, _| {}).await?;
    Ok(Plan {
        seconds: number(&data, "seconds"),
        calls: number(&data, "calls") as u32,
        near_m: number(&data, "nearM"),
        far_m: number(&data, "farM"),
    })
}

/// Renders a recipe as a WAV file.
pub async fn make(
    recipe: &Recipe,
    on_progress: impl Fn(u32, u32) + 'static,
) -> Result<Made, String> {
    let mut fields = recipe.fields().to_vec();
    fields.push(("fs", SAMPLE_RATE.into()));
    let data = run(job("make", &fields), on_progress).await?;
    let wav = get(&data, "wav");
    let wav = Uint8Array::new(&wav).to_vec();
    if wav.is_empty() {
        return Err("the synthesizer gave an empty file".to_string());
    }
    Ok(Made {
        wav,
        file_name: get_str(&data, "fileName"),
    })
}
