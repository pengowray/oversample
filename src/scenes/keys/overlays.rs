//! The keys of `show` for the overlays: `docs/settings-inventory.md` 2.2.

use super::parts::{choice, field, float32, from_name, name_of, set, short, switch};
use super::show::MAX_HZ;
use super::{Control, Field};
use crate::bat_book::call_sketch::{FormKey, FormKind};
use crate::classifier::strips::StripSpecies;
use crate::classifier::Method;
use crate::scenes::codec::{number, read};
use crate::setting_table::Snapshot;
use crate::state::DetectionMethod;
use crate::voice::VoiceCeiling;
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
        switch("show.overlays.voice", "overlays.voice", OVERLAYS),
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

/// One of the frequencies in the Voice tab's "Formants up to" list. The app
/// does not convert it when the recording's rate is corrected, so neither
/// does a scene.
fn formants_up_to() -> Field {
    const KEY: &str = "overlays.voice.formants_up_to";
    field(
        "show.voice.formants_up_to_hz",
        &[KEY],
        OVERLAYS,
        |s| {
            Some(crate::scenes::codec::num32(
                read::<VoiceCeiling>(s, KEY).ceiling_hz(),
            ))
        },
        |y, s| {
            let hz = number(y, 0.0, MAX_HZ)?;
            let ceiling = VoiceCeiling::ALL
                .into_iter()
                .find(|c| f64::from(c.ceiling_hz()) == hz)
                .ok_or("not a frequency in the \"Formants up to\" list")?;
            set(s, KEY, ceiling);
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
