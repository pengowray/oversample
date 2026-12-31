//! The keys of `show` for the overlays: `docs/settings-inventory.md` 2.2.

use super::parts::{choice, field, float32, from_name, name_of, set, short, switch};
use super::show::MAX_HZ;
use super::{Control, Field};
use crate::bat_book::call_sketch::{FormKey, FormKind};
use crate::classifier::strips::StripSpecies;
use crate::classifier::Method;
use crate::scenes::codec::{num32, number, pair, read};
use crate::setting_table::Snapshot;
use crate::state::DetectionMethod;
use crate::voice::{VoiceSettings, FORMANTS_HZ, PAUSE_S};
use yaml_serde::{Mapping, Value as Yaml};

const BAT_BOOK: Option<Control> = Some(Control::BatBook);
const OVERLAYS: Option<Control> = Some(Control::Overlays);

const METHODS: &[(DetectionMethod, &str)] = &[
    (DetectionMethod::Combined, "birds_and_bats"),
    (DetectionMethod::Inbuilt, "in_built"),
    (DetectionMethod::BirdNet, "birdnet"),
    (DetectionMethod::Bats, "battybirdnet"),
    (DetectionMethod::Perch, "perch"),
    (DetectionMethod::BirdNetV3, "birdnet_v3"),
    (DetectionMethod::Off, "none"),
];

const STRIP_METHODS: &[(Method, &str)] = &[
    (Method::BirdNet, "birdnet"),
    (Method::Bats, "battybirdnet"),
    (Method::Perch, "perch"),
    (Method::BirdNetV3, "birdnet_v3"),
];

const FORMS: &[(FormKind, &str)] = &[
    (FormKind::Search, "search"),
    (FormKind::Approach, "approach"),
    (FormKind::Buzz, "buzz"),
    (FormKind::Social, "social"),
];

/// Longest species name or kind of call read from a file, in characters.
const MAX_TEXT: usize = 100;
/// Most score strips read from a file, as in the app's saved strips.
const MAX_STRIPS: usize = 50;
const MAX_COMPONENT: u64 = 256;

pub(super) fn fields() -> Vec<Field> {
    vec![
        choice(
            "show.annotations",
            "overlays.annotations",
            OVERLAYS,
            &[(true, "all"), (false, "none")],
        ),
        switch("show.overlays.cue_points", "overlays.cue_points", OVERLAYS),
        detections(),
        switch("show.overlays.low_gain", "overlays.low_gain", OVERLAYS),
        switch(
            "show.overlays.call_figures",
            "overlays.call_figures",
            OVERLAYS,
        ),
        switch("show.overlays.voice", "overlays.voice", OVERLAYS),
        switch("show.overlays.notes", "overlays.notes", OVERLAYS),
        switch(
            "show.overlays.notch_bands",
            "overlays.notch_bands",
            OVERLAYS,
        ),
        switch(
            "show.overlays.loudest_line",
            "overlays.loudest_line",
            OVERLAYS,
        ),
        switch("show.overlays.bat_book", "overlays.bat_book", BAT_BOOK),
        choice(
            "show.detections.method",
            "overlays.detections.method",
            OVERLAYS,
            METHODS,
        ),
        min_confidence(),
        float32(
            "show.detections.min_box_confidence",
            "overlays.detections.min_box_confidence",
            OVERLAYS,
            (0.0, 1.0),
        ),
        choice(
            "show.detections.box_per",
            "overlays.detections.box_per_call",
            OVERLAYS,
            &[(false, "phrase"), (true, "call")],
        ),
        strip_species(),
        strip_components(),
        switch(
            "show.strips.sound_groups",
            "overlays.strips.sound_groups",
            OVERLAYS,
        ),
        field(
            "show.strips.sound_group_count",
            &["overlays.strips.sound_group_count"],
            OVERLAYS,
            |s| {
                let n: usize = read(s, "overlays.strips.sound_group_count");
                Some(Yaml::from(n as u64))
            },
            |y, s| {
                let n = number(y, 2.0, 4.0)?.round() as usize;
                set(s, "overlays.strips.sound_group_count", n);
                Ok(())
            },
        ),
        formants_up_to(),
        voice_pitch(),
        float32(
            "show.voice.shortest_pause_s",
            "overlays.voice.min_pause_s",
            OVERLAYS,
            (PAUSE_S.0 as f64, PAUSE_S.1 as f64),
        ),
        call_form(),
    ]
}

/// `auto` until the user has used the switch: each method then has its own
/// default.
fn detections() -> Field {
    const KEY: &str = "overlays.detections";
    field(
        "show.overlays.detections",
        &[KEY],
        OVERLAYS,
        |s| {
            Some(match read::<Option<bool>>(s, KEY) {
                Some(on) => Yaml::from(on),
                None => Yaml::from("auto"),
            })
        },
        |y, s| {
            let shown = match (y.as_bool(), y.as_str()) {
                (Some(on), _) => Some(on),
                (_, Some("auto")) => None,
                _ => return Err("not true, false or auto".into()),
            };
            set(s, KEY, shown);
            Ok(())
        },
    )
}

/// The setting that holds the minimum confidence of the scene's method.
/// `None` for a method without one.
fn confidence_key(s: &Snapshot) -> Option<&'static str> {
    let method: DetectionMethod = read(s, "overlays.detections.method");
    Some(match method.classifier()? {
        Method::BirdNet | Method::Bats => "overlays.detections.min_confidence_birdnet",
        Method::Perch => "overlays.detections.min_confidence_perch",
        Method::BirdNetV3 => "overlays.detections.min_confidence_v3",
    })
}

fn min_confidence() -> Field {
    field(
        "show.detections.min_confidence",
        &[
            "overlays.detections.min_confidence_birdnet",
            "overlays.detections.min_confidence_perch",
            "overlays.detections.min_confidence_v3",
        ],
        OVERLAYS,
        |s| Some(crate::scenes::codec::num32(read(s, confidence_key(s)?))),
        |y, s| {
            if let Some(key) = confidence_key(s) {
                set(s, key, number(y, 0.05, 0.95)? as f32);
            }
            Ok(())
        },
    )
}

fn strip_species() -> Field {
    const KEY: &str = "overlays.strips.species";
    field(
        "show.strips.species",
        &[KEY],
        OVERLAYS,
        |s| {
            let list = read::<Vec<StripSpecies>>(s, KEY);
            let items = list.into_iter().filter_map(|x| {
                let mut m = Mapping::new();
                m.insert(Yaml::from("method"), name_of(STRIP_METHODS, &x.method)?);
                m.insert(Yaml::from("scientific"), Yaml::from(x.scientific));
                Some(Yaml::Mapping(m))
            });
            Some(Yaml::Sequence(items.collect()))
        },
        |y, s| {
            let list = y.as_sequence().ok_or("not a list")?;
            let mut out: Vec<StripSpecies> = Vec::new();
            for item in list.iter().take(MAX_STRIPS) {
                let method = item.get("method").ok_or("a species without a method")?;
                let name = item.get("scientific").and_then(Yaml::as_str).unwrap_or("");
                let strip = StripSpecies {
                    method: from_name(STRIP_METHODS, method)?,
                    scientific: name.trim().chars().take(MAX_TEXT).collect(),
                };
                if !strip.scientific.is_empty() && !out.contains(&strip) {
                    out.push(strip);
                }
            }
            set(s, KEY, out);
            Ok(())
        },
    )
}

/// Principal components, counted from 1 as on screen (PC1).
fn strip_components() -> Field {
    const KEY: &str = "overlays.strips.components";
    field(
        "show.strips.components",
        &[KEY],
        OVERLAYS,
        |s| {
            let list = read::<Vec<usize>>(s, KEY);
            Some(list.iter().map(|k| Yaml::from(*k as u64 + 1)).collect())
        },
        |y, s| {
            let list = y.as_sequence().ok_or("not a list")?;
            let mut out: Vec<usize> = Vec::new();
            for item in list.iter().take(MAX_STRIPS) {
                match item.as_u64() {
                    Some(k) if (1..=MAX_COMPONENT).contains(&k) => {
                        let k = k as usize - 1;
                        if !out.contains(&k) {
                            out.push(k);
                        }
                    }
                    _ => return Err("not the number of a component".into()),
                }
            }
            set(s, KEY, out);
            Ok(())
        },
    )
}

const VOICE_FORMANTS: &str = "overlays.voice.formants_up_to";
const VOICE_PITCH: &str = "overlays.voice.pitch_hz";

/// The Voice tab's settings in `s`, without the shortest pause.
fn voice_settings(s: &Snapshot) -> VoiceSettings {
    VoiceSettings {
        pitch_hz: read(s, VOICE_PITCH),
        formants_up_to_hz: read(s, VOICE_FORMANTS),
        ..VoiceSettings::default()
    }
}

/// The Voice tab's "Formants up to", or `none` for a voice without formants.
/// The app does not convert the tab's settings when the recording's rate is
/// corrected (`setting_table::checks::NOT_CONVERTIBLE`), so neither does a
/// scene.
fn formants_up_to() -> Field {
    field(
        "show.voice.formants_up_to_hz",
        &[VOICE_FORMANTS],
        OVERLAYS,
        |s| {
            Some(match read::<Option<f32>>(s, VOICE_FORMANTS) {
                Some(hz) => num32(hz),
                None => Yaml::from("none"),
            })
        },
        |y, s| {
            let (lo, hi) = FORMANTS_HZ;
            let up_to = match y.as_str() {
                Some("none") => None,
                _ => Some(number(y, f64::from(lo), f64::from(hi))? as f32),
            };
            set(s, VOICE_FORMANTS, up_to);
            // A scene without `pitch_hz` has the range that goes with this
            // limit: until version 0.5.588 there was no other.
            set(s, VOICE_PITCH, VoiceSettings::pitch_for_formants(up_to));
            Ok(())
        },
    )
}

/// The Voice tab's pitch range, or `auto` for the one that goes with
/// `formants_up_to_hz`, which is read before this key.
fn voice_pitch() -> Field {
    field(
        "show.voice.pitch_hz",
        &[VOICE_PITCH],
        OVERLAYS,
        |s| {
            let v = voice_settings(s);
            if v.pitch_hz == VoiceSettings::pitch_for_formants(v.formants_up_to_hz) {
                return Some(Yaml::from("auto"));
            }
            Some(
                [v.pitch_hz.0, v.pitch_hz.1]
                    .into_iter()
                    .map(num32)
                    .collect(),
            )
        },
        |y, s| {
            if y.as_str() == Some("auto") {
                return Ok(());
            }
            let (lo, hi) = pair(y)?;
            let hz = |y| number(y, 0.0, MAX_HZ).map(|x| x as f32);
            let pitch = voice_settings(s).with_pitch(hz(lo)?, hz(hi)?).pitch_hz;
            set(s, VOICE_PITCH, pitch);
            Ok(())
        },
    )
}

/// `search`, `approach`, `buzz` or `social`; `{kind, label}` for one of
/// several social calls.
fn call_form() -> Field {
    const KEY: &str = "overlays.bat_book.call_form";
    field(
        "show.bat_book.call_form",
        &[KEY],
        BAT_BOOK,
        |s| {
            let form = read::<FormKey>(s, KEY);
            let kind = name_of(FORMS, &form.kind)?;
            Some(match form.label {
                None => kind,
                Some(label) => {
                    let mut m = Mapping::new();
                    m.insert(Yaml::from("kind"), kind);
                    m.insert(Yaml::from("label"), Yaml::from(label));
                    Yaml::Mapping(m)
                }
            })
        },
        |y, s| {
            let label = match y.get("label") {
                None => None,
                Some(l) => {
                    let text = l.as_str().ok_or("a label that is not text")?;
                    if text.chars().count() > MAX_TEXT {
                        return Err(format!("the label {:?} is too long", short(text)));
                    }
                    Some(text.to_string())
                }
            };
            let kind = from_name(FORMS, y.get("kind").unwrap_or(y))?;
            set(s, KEY, FormKey { kind, label });
            Ok(())
        },
    )
}
