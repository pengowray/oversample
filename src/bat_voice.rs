//! Batsune, the bat voice synthesizer: a physical model of a bat's larynx,
//! vocal tract and mouth, for [`species`]. The model is JavaScript, made in the
//! bat-voice-synth repository and not edited here. Two parts of it are in the
//! app:
//! - `js/bat-voice-worker.js` (`tools/bundle_oversample.mjs` there) makes the
//!   default sound of a species, for the Recordings library's preview and Load
//!   (`components/find_recordings/synth.rs`);
//! - `synths/batsune/` is the synthesizer's own page, with every setting,
//!   shown in the library's Options dialog (`find_recordings/synth_options.rs`).

use crate::synth_render::{Render, Sound};
use js_sys::{Object, Reflect, Uint8Array};
use serde::Deserialize;
use std::sync::LazyLock;
use wasm_bindgen::prelude::*;

/// The worker script, copied to the root of the build by index.html. The
/// version makes a new release load the new script instead of a cached one.
const WORKER_URL: &str = concat!("bat-voice-worker.js?v=", env!("OVERSAMPLE_VERSION"));

/// Sample rate of the sounds, Hz. The model's calls reach about 150 kHz.
pub const SAMPLE_RATE: u32 = 500_000;

// The worker's messages. `js/bat-voice-jobs.json`, written with the worker, lists the fields of
// each, and the test at the end of this file compares these names with that list. The code reads
// and sends fields only through these names.

/// The job that makes a WAV file, and the kind of its answer.
const MAKE_JOB: (&str, &str) = ("make", "made");
const MAKE_FIELDS: [&str; 6] = ["speciesId", "phrase", "flight", "distanceM", "echo", "fs"];
/// The fields read from the answer, which has more.
const MADE_READ: [&str; 2] = ["wav", "fileName"];
const ERROR_FIELDS: [&str; 1] = ["message"];

/// The distance from the bat to the microphone in the default sound, m.
const DEFAULT_DISTANCE_M: f64 = 1.0;

/// A species of the model.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Species {
    pub id: String,
    pub latin: String,
    /// The call sequence of the default sound ("Search flight").
    pub phrase: String,
}

/// The model's species, from the list written with the synthesizer's page.
pub fn species() -> &'static [Species] {
    static LIST: LazyLock<Vec<Species>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../synths/batsune/species.json"))
            .expect("synths/batsune/species.json lists the species")
    });
    &LIST
}

/// Names the search server uses for a species of the model that has another
/// name there: (server's name, model's name). Checked for every species on
/// 2026-12-25.
const OTHER_NAMES: [(&str, &str); 1] = [("Cnephaeus serotinus", "Eptesicus serotinus")];

/// The model's species with this scientific name ("Myotis daubentonii").
pub fn species_named(scientific: &str) -> Option<&'static Species> {
    let latin = OTHER_NAMES
        .iter()
        .find(|(other, _)| other.eq_ignore_ascii_case(scientific))
        .map_or(scientific, |(_, latin)| latin);
    species()
        .iter()
        .find(|s| s.latin.eq_ignore_ascii_case(latin))
}

fn get(obj: &JsValue, name: &str) -> JsValue {
    Reflect::get(obj, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

fn read(data: &JsValue) -> Option<Result<Sound, String>> {
    match get(data, "kind").as_string().unwrap_or_default().as_str() {
        "progress" => None,
        "error" => Some(Err(get(data, ERROR_FIELDS[0])
            .as_string()
            .unwrap_or_default())),
        kind if kind == MAKE_JOB.1 => {
            let [wav, file_name] = MADE_READ.map(|k| get(data, k));
            let wav = Uint8Array::new(&wav).to_vec();
            Some(if wav.is_empty() {
                Err("the synthesizer gave an empty file".to_string())
            } else {
                Ok(Sound {
                    wav,
                    file_name: file_name.as_string(),
                })
            })
        }
        kind => Some(Err(format!("the synthesizer answered with \"{kind}\""))),
    }
}

/// Starts making a species' default sound: its default call sequence, from a bat
/// that stays 1 m from the microphone, with no echoes.
pub fn make_default(species: &Species) -> Result<Render, String> {
    let values: [JsValue; 6] = [
        species.id.as_str().into(),
        species.phrase.as_str().into(),
        "none".into(),
        DEFAULT_DISTANCE_M.into(),
        "none".into(),
        SAMPLE_RATE.into(),
    ];
    let job = Object::new();
    let _ = Reflect::set(&job, &"kind".into(), &MAKE_JOB.0.into());
    let _ = Reflect::set(&job, &"id".into(), &1.into());
    for (name, value) in MAKE_FIELDS.into_iter().zip(values) {
        let _ = Reflect::set(&job, &name.into(), &value);
    }
    Render::start(WORKER_URL, &job, read)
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
        let job = &list["jobs"][MAKE_JOB.0];
        assert_eq!(sorted(&MAKE_FIELDS), listed(&job["send"]));
        assert_eq!(job["answerKind"], MAKE_JOB.1);
        let answer = listed(&job["answer"]);
        for field in MADE_READ {
            assert!(
                answer.contains(&field.to_string()),
                "the answer has no {field}"
            );
        }
        assert_eq!(sorted(&ERROR_FIELDS), listed(&list["errorFields"]));
    }

    #[test]
    fn every_species_has_an_id_a_name_and_a_sequence() {
        assert_eq!(species().len(), 39);
        for s in species() {
            assert!(!s.id.is_empty() && !s.phrase.is_empty(), "{s:?}");
            assert_eq!(s.latin.split(' ').count(), 2, "{s:?}");
            assert_eq!(species_named(&s.latin), Some(s));
        }
    }

    #[test]
    fn species_are_found_by_the_search_server_s_name() {
        let id = |name: &str| species_named(name).map(|s| s.id.as_str());
        assert_eq!(id("myotis Daubentonii"), Some("myotis-daubentonii"));
        assert_eq!(id("Cnephaeus serotinus"), Some("eptesicus-serotinus"));
        assert_eq!(id("Eptesicus serotinus"), Some("eptesicus-serotinus"));
        assert_eq!(id("Myotis"), None);
        assert_eq!(id("Myotis bechsteinii"), None);
        for (_, latin) in OTHER_NAMES {
            assert!(species().iter().any(|s| s.latin == latin), "{latin}");
        }
    }
}
