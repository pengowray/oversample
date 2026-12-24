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

// The worker's messages. `js/bat-voice-jobs.json`, written with the worker, lists the fields of
// each, and the test at the end of this file compares these names with that list. The code reads
// and sends fields only through these names.

/// Each job's kind and the kind of its answer.
const SPECIES_JOB: (&str, &str) = ("species", "species");
const PLAN_JOB: (&str, &str) = ("plan", "plan");
const MAKE_JOB: (&str, &str) = ("make", "made");
/// What a recipe sends, to 'plan' and 'make'; 'make' also sends the sample rate.
const RECIPE_FIELDS: [&str; 5] = ["speciesId", "phrase", "flight", "distanceM", "echo"];
const SAMPLE_RATE_FIELD: &str = "fs";
const SPECIES_ANSWER: [&str; 5] = ["list", "flights", "echoes", "nearM", "farM"];
const SPECIES_FIELDS: [&str; 7] = [
    "id", "name", "latin", "phrases", "notes", "basis", "sources",
];
const CHOICE_FIELDS: [&str; 2] = ["id", "name"];
const PLAN_ANSWER: [&str; 4] = ["seconds", "calls", "nearM", "farM"];
/// The fields read from the answer to 'make', which has more.
const MADE_READ: [&str; 2] = ["wav", "fileName"];
const PROGRESS_FIELDS: [&str; 2] = ["done", "total"];
const ERROR_FIELDS: [&str; 1] = ["message"];

/// A species of the model, with the names of its call sequences ("phrases"
/// in the model's code).
#[derive(Clone, Debug, PartialEq)]
pub struct Species {
    pub id: String,
    pub name: String,
    pub latin: String,
    pub phrases: Vec<String>,
    /// A phrase that no recording of the species backs, and what it is based on: (phrase, note).
    pub notes: Vec<(String, String)>,
    /// One line on which parts of each phrase are measured: (phrase, line).
    pub basis: Vec<(String, String)>,
    /// Where those measurements come from, for the line's tooltip: (phrase, text).
    pub sources: Vec<(String, String)>,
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
    fn fields(&self) -> Vec<(&'static str, JsValue)> {
        let values: [JsValue; 5] = [
            self.species.as_str().into(),
            self.phrase.as_str().into(),
            self.flight.as_str().into(),
            self.distance_m.into(),
            self.echo.as_str().into(),
        ];
        RECIPE_FIELDS.into_iter().zip(values).collect()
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

/// Sends `job` to a new worker and waits for its answer, which has the kind
/// `answer_kind`. `on_progress` gets (calls done, calls in all) while the
/// worker renders.
async fn run(
    job: Object,
    answer_kind: &'static str,
    on_progress: impl Fn(u32, u32) + 'static,
) -> Result<JsValue, String> {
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
                let [done, total] = PROGRESS_FIELDS.map(|k| number(&data, k) as u32);
                on_progress(done, total);
            }
            "error" => send(&to, Err(get_str(&data, ERROR_FIELDS[0]))),
            kind if kind == answer_kind => send(&to, Ok(data)),
            kind => send(
                &to,
                Err(format!("the synthesizer answered with \"{kind}\"")),
            ),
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

fn job(kind: &str, fields: &[(&'static str, JsValue)]) -> Object {
    let job = Object::new();
    let _ = Reflect::set(&job, &"kind".into(), &kind.into());
    let _ = Reflect::set(&job, &"id".into(), &1.into());
    for (k, v) in fields {
        let _ = Reflect::set(&job, &(*k).into(), v);
    }
    job
}

fn choices(list: &JsValue) -> Vec<Choice> {
    Array::from(list)
        .iter()
        .map(|c| {
            let [id, name] = CHOICE_FIELDS.map(|k| get_str(&c, k));
            Choice { id, name }
        })
        .collect()
}

/// An object of texts as (key, text) pairs, in the object's order.
fn pairs(obj: &JsValue) -> Vec<(String, String)> {
    if !obj.is_object() {
        return Vec::new();
    }
    Object::entries(obj.unchecked_ref())
        .iter()
        .filter_map(|pair| {
            let pair = Array::from(&pair);
            Some((pair.get(0).as_string()?, pair.get(1).as_string()?))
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
    let (kind, answer) = SPECIES_JOB;
    let data = run(job(kind, &[]), answer, |_, _| {}).await?;
    let [list, flights, echoes, near_m, far_m] = SPECIES_ANSWER.map(|k| get(&data, k));
    let species: Vec<Species> = Array::from(&list)
        .iter()
        .map(|s| {
            let [id, name, latin, phrases, notes, basis, sources] =
                SPECIES_FIELDS.map(|k| get(&s, k));
            Species {
                id: id.as_string().unwrap_or_default(),
                name: name.as_string().unwrap_or_default(),
                latin: latin.as_string().unwrap_or_default(),
                phrases: Array::from(&phrases)
                    .iter()
                    .filter_map(|p| p.as_string())
                    .collect(),
                notes: pairs(&notes),
                basis: pairs(&basis),
                sources: pairs(&sources),
            }
        })
        .collect();
    let catalog = Catalog {
        species,
        flights: choices(&flights),
        echoes: choices(&echoes),
        near_m: near_m.as_f64().unwrap_or(0.0),
        far_m: far_m.as_f64().unwrap_or(0.0),
    };
    CATALOG.with(|c| *c.borrow_mut() = Some(catalog.clone()));
    Ok(catalog)
}

/// The length, calls and distances that `make` would give, in a few
/// milliseconds (a chase: a few hundred).
pub async fn plan(recipe: &Recipe) -> Result<Plan, String> {
    let (kind, answer) = PLAN_JOB;
    let data = run(job(kind, &recipe.fields()), answer, |_, _| {}).await?;
    let [seconds, calls, near_m, far_m] = PLAN_ANSWER.map(|k| number(&data, k));
    Ok(Plan {
        seconds,
        calls: calls as u32,
        near_m,
        far_m,
    })
}

/// Renders a recipe as a WAV file.
pub async fn make(
    recipe: &Recipe,
    on_progress: impl Fn(u32, u32) + 'static,
) -> Result<Made, String> {
    let mut fields = recipe.fields();
    fields.push((SAMPLE_RATE_FIELD, SAMPLE_RATE.into()));
    let (kind, answer) = MAKE_JOB;
    let data = run(job(kind, &fields), answer, on_progress).await?;
    let [wav, file_name] = MADE_READ.map(|k| get(&data, k));
    let wav = Uint8Array::new(&wav).to_vec();
    if wav.is_empty() {
        return Err("the synthesizer gave an empty file".to_string());
    }
    Ok(Made {
        wav,
        file_name: file_name.as_string().unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// The worker's own list of its jobs and their fields (bat-voice-synth's embed/jobs.js),
    /// written with the worker by `tools/bundle_oversample.mjs`.
    const LIST: &str = include_str!("../js/bat-voice-jobs.json");

    fn sorted(names: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        v.sort();
        v
    }

    fn listed(v: &Value) -> Vec<String> {
        let mut v: Vec<String> = v
            .as_array()
            .expect("a list of field names")
            .iter()
            .map(|s| s.as_str().expect("a field name").to_string())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn fields_are_the_ones_the_worker_lists() {
        let list: Value = serde_json::from_str(LIST).expect("js/bat-voice-jobs.json is JSON");
        let make_sends = [&RECIPE_FIELDS[..], &[SAMPLE_RATE_FIELD]].concat();
        // (job, fields sent, fields read, whether every field of the answer is read)
        let jobs: [((&str, &str), &[&str], &[&str], bool); 3] = [
            (SPECIES_JOB, &[], &SPECIES_ANSWER, true),
            (PLAN_JOB, &RECIPE_FIELDS, &PLAN_ANSWER, true),
            (MAKE_JOB, &make_sends, &MADE_READ, false),
        ];
        for ((kind, answer_kind), sends, reads, all) in jobs {
            let job = &list["jobs"][kind];
            assert_eq!(
                sorted(sends),
                listed(&job["send"]),
                "fields sent to \"{kind}\""
            );
            assert_eq!(
                job["answerKind"], answer_kind,
                "kind of the answer to \"{kind}\""
            );
            let answer = listed(&job["answer"]);
            for field in reads {
                assert!(
                    answer.contains(&field.to_string()),
                    "\"{kind}\" does not answer with {field}"
                );
            }
            if all {
                assert_eq!(
                    sorted(reads),
                    answer,
                    "fields read from the answer to \"{kind}\""
                );
            }
        }
        assert_eq!(sorted(&SPECIES_FIELDS), listed(&list["speciesFields"]));
        assert_eq!(sorted(&CHOICE_FIELDS), listed(&list["choiceFields"]));
        assert_eq!(sorted(&PROGRESS_FIELDS), listed(&list["progressFields"]));
        assert_eq!(sorted(&ERROR_FIELDS), listed(&list["errorFields"]));
    }
}
