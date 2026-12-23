//! Which drawing in `js/device-models.js` goes with a metadata text such as
//! "Pettersson D1000X" or "Sennheiser MKH416".
//!
//! Every device in [`crate::devices`] has a drawing. This file adds a few
//! devices that are only drawn, with no facts for Data analysis, and drawings
//! of a kind of device (a phone, a shotgun microphone) for the many models
//! that have none of their own.

use crate::devices::{self, reduce};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawing {
    /// The drawing's key in `js/device-models.js`.
    pub id: &'static str,
    /// Maker and model, or the kind of device: "shotgun microphone".
    pub name: &'static str,
    /// The drawing shows a kind of device, not the model the text names.
    pub typical: bool,
    /// Size in millimetres: width, height, depth.
    pub size_mm: Option<[f32; 3]>,
    /// The size is the case's alone, and the drawing also has a microphone,
    /// plug or cable that sticks out of it.
    pub size_is_case: bool,
}

/// Devices with [`Drawing::size_is_case`].
const SIZE_IS_CASE: &[&str] = &[
    "avisoft-usg-116h",
    "batlogger-m",
    "emt2",
    "emt2-pro",
    "pettersson-d1000x",
    "pettersson-d500x",
    "pettersson-u384",
    "zoom-h5",
];

struct DrawnOnly {
    drawing: Drawing,
    /// As in [`devices::KnownDevice`].
    aliases: &'static [&'static str],
}

const MODELS: &[DrawnOnly] = &[
    DrawnOnly {
        drawing: Drawing {
            id: "ultramic-384k-evo",
            name: "Dodotronic Ultramic 384K EVO",
            typical: false,
            size_mm: None,
            size_is_case: false,
        },
        aliases: &["ultramic384kevo", "ultramic384evo", "ultramicevo"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "zoom-h1n",
            name: "Zoom H1n",
            typical: false,
            // https://zoomcorp.com/media/documents/E_H1n_Specifications.pdf
            size_mm: Some([50.0, 137.5, 32.0]),
            size_is_case: false,
        },
        aliases: &["zoomh1n"],
    },
];

/// Kinds, most telling first: a Telinga dish often holds another maker's
/// microphone, and a phone is often named beside the microphone plugged into it.
const KINDS: &[DrawnOnly] = &[
    DrawnOnly {
        drawing: Drawing {
            id: "parabolic-mic",
            name: "parabolic microphone",
            typical: true,
            size_mm: None,
            size_is_case: false,
        },
        aliases: &["telinga", "parabol", "wildtronics"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "shotgun-mic",
            name: "shotgun microphone",
            typical: true,
            size_mm: None,
            size_is_case: false,
        },
        aliases: &[
            "shotgun",
            "sennheiserme66",
            "sennheiserme67",
            "sennheiser66",
            "sennheiser67",
            "mkh416",
            "mkh60",
            "mkh70",
            "mkh8060",
            "mkh8070",
            "mke600",
            "ntg1",
            "ntg2",
            "ntg3",
            "ntg4",
            "ntg5",
            "bybm6060",
        ],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "phone",
            name: "smartphone",
            typical: true,
            size_mm: None,
            size_is_case: false,
        },
        aliases: &[
            "smartphone",
            "mobilephone",
            "cellphone",
            "iphone",
            "androidphone",
            "samsung",
            "galaxy",
            "motorola",
            "googlepixel",
            "xiaomi",
            "redmi",
            "oneplus",
            "huawei",
            "unihertz",
        ],
    },
];

/// Texts with one of these are not about a phone, though the maker's name
/// also matches phones.
const NOT_A_PHONE: &[&str] = &["tab", "ipad", "watch", "buds"];

/// The drawing for a file's device or microphone text, and whether the text
/// gives the device's full name (so a caption need not repeat it). The drawing
/// of the model comes before one of its kind: "Samsung with Echo Meter Touch 2"
/// is an Echo Meter Touch 2.
pub fn drawing_for(text: &str) -> Option<(Drawing, bool)> {
    let text = reduce(text);
    // The longest alias in the text, among the known devices and the ones
    // that are only drawn.
    let longest = |aliases: &[&'static str]| {
        aliases
            .iter()
            .filter(|a| text.contains(**a))
            .map(|a| a.len())
            .max()
    };
    let drawn_only = MODELS
        .iter()
        .filter_map(|m| Some((longest(m.aliases)?, m.drawing, m.aliases[0])))
        .max_by_key(|(len, ..)| *len);
    let known = devices::identify(&text).map(|d| {
        let drawing = Drawing {
            id: d.id,
            name: d.name,
            typical: false,
            size_mm: d.size_mm,
            size_is_case: SIZE_IS_CASE.contains(&d.id),
        };
        (longest(d.aliases).unwrap_or(0), drawing, d.aliases[0])
    });
    if let Some((_, drawing, full_name)) = drawn_only
        .into_iter()
        .chain(known)
        .max_by_key(|(len, ..)| *len)
    {
        // The SM4BAT FS and ZC look the same, so "SM4BAT" is name enough.
        let full = text.contains(full_name) || drawing.id == "sm4bat-fs";
        return Some((drawing, full));
    }
    KINDS
        .iter()
        .filter(|k| longest(k.aliases).is_some() || (k.drawing.id == "phone" && text == "phone"))
        .find(|k| k.drawing.id != "phone" || !NOT_A_PHONE.iter().any(|w| text.contains(w)))
        .map(|k| (k.drawing, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> Option<&'static str> {
        drawing_for(text).map(|(d, _)| d.id)
    }

    /// Every device this file or the device table can name has a drawing, and
    /// every drawing can be reached.
    #[test]
    fn drawings_and_devices_match() {
        let js = include_str!("../../js/device-models.js");
        let drawn: Vec<&str> = js
            .lines()
            .filter_map(|l| l.trim_start().strip_prefix("D[\"")?.split_once("\"] ="))
            .map(|(id, _)| id)
            .collect();
        let named: Vec<&str> = devices::DEVICES
            .iter()
            .map(|d| d.id)
            .chain(MODELS.iter().chain(KINDS).map(|m| m.drawing.id))
            .collect();
        for id in &named {
            assert!(drawn.contains(id), "no drawing of {id}");
        }
        for id in SIZE_IS_CASE {
            assert!(named.contains(id), "no device {id}");
        }
        for id in &drawn {
            assert!(named.contains(id), "nothing shows the drawing {id}");
        }
    }

    /// Device and microphone texts as they are in Xeno-canto recordings.
    #[test]
    fn finds_the_drawing_for_real_texts() {
        let cases = [
            ("Pettersson D1000X", Some("pettersson-d1000x")),
            (
                "DODOTRONIC UltraMic384K_EVO 16bit r0",
                Some("ultramic-384k-evo"),
            ),
            ("Ultramic 384K EVO", Some("ultramic-384k-evo")),
            ("Dodotronic Ultramic 384K BLE", Some("ultramic-384k")),
            ("SM Micro2", Some("sm-micro-2")),
            ("EM3", Some("em3")),
            ("F3", Some("zoom-f3")),
            ("Echometer PRO", Some("emt2-pro")),
            ("Zoom H1n", Some("zoom-h1n")),
            ("Samsung S9 with Echo Meter Touch 2", Some("emt2")),
            ("Samsung J4+", Some("phone")),
            (
                "Unihertz Jelly_Star_EEA (Unihertz Jelly Star)",
                Some("phone"),
            ),
            ("Mobile phone with a JBL microphone", Some("phone")),
            ("phone", Some("phone")),
            ("Samsung Galaxy Tab S7", None),
            ("ASUS K013 Tablet", None),
            ("Sennheiser 67", Some("shotgun-mic")),
            ("sennheiser MKH8060", Some("shotgun-mic")),
            ("Sennheiser MKH8020", None),
            ("Boya BY-BM6060L", Some("shotgun-mic")),
            ("Telinga Pro-X", Some("parabolic-mic")),
            ("Telinga dish with Sennheiser ME66", Some("parabolic-mic")),
            ("Omnidirectional microphone", None),
            ("Pettersson D980", None),
            ("built-in", None),
            ("Nikon D7000", None),
            ("", None),
        ];
        for (text, want) in cases {
            assert_eq!(id(text), want, "{text}");
        }
    }

    #[test]
    fn knows_when_the_text_gives_the_full_name() {
        let full = |t: &str| drawing_for(t).map(|(_, full)| full);
        assert_eq!(full("Wildlife Acoustics SM4BAT-FS"), Some(true));
        assert_eq!(full("SM4BAT"), Some(true));
        assert_eq!(full("Petterson D1000"), Some(false));
        assert_eq!(full("Samsung J4+"), Some(false));
    }

    #[test]
    fn aliases_are_reduced() {
        for m in MODELS.iter().chain(KINDS) {
            for a in m.aliases {
                assert_eq!(
                    reduce(a),
                    *a,
                    "{}: alias {a:?} is not reduced",
                    m.drawing.id
                );
            }
        }
    }
}
