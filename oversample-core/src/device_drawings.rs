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
    "anabat-swift",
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
    DrawnOnly {
        drawing: Drawing {
            id: "sony-pcm-m10",
            name: "Sony PCM-M10",
            typical: false,
            // https://www.sony-asia.com/electronics/support/digital-voice-recorders-pcm-series/pcm-m10/specifications
            size_mm: Some([62.0, 114.0, 21.8]),
            size_is_case: false,
        },
        aliases: &["sonypcmm10", "pcmm10", "sonym10"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "olympus-ls14",
            name: "Olympus LS-14",
            typical: false,
            // https://www.manualsdir.com/manuals/483024/olympus-ls-14-ls-12.html?page=95
            size_mm: Some([52.5, 138.7, 23.5]),
            size_is_case: false,
        },
        aliases: &["olympusls14"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "olympus-ls14",
            name: "Olympus LS-12",
            typical: false,
            // The LS-14 without its third microphone; the two share a manual.
            size_mm: Some([52.5, 138.7, 23.5]),
            size_is_case: false,
        },
        aliases: &["olympusls12"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "olympus-lsp5",
            name: "Olympus LS-P5",
            typical: false,
            // https://explore.omsystem.com/us/en/ls-p5-black
            size_mm: Some([39.6, 112.2, 16.1]),
            size_is_case: false,
        },
        aliases: &["olympuslsp5", "lsp5"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "olympus-lsp5",
            name: "OM System LS-P5",
            typical: false,
            // Olympus became OM System in 2021 and kept making the LS-P5.
            size_mm: Some([39.6, 112.2, 16.1]),
            size_is_case: false,
        },
        aliases: &["omsystemlsp5"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "tascam-dr07x",
            name: "TASCAM DR-07X",
            typical: false,
            // https://www.fullcompass.com/common/files/39195-DR07XDatasheet.pdf
            size_mm: Some([68.0, 158.0, 26.0]),
            size_is_case: false,
        },
        aliases: &["tascamdr07x", "dr07x"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "tascam-dr40",
            name: "TASCAM DR-40",
            typical: false,
            // The DR-40X, which has the same case: https://www.fullcompass.com/common/files/39208-DR40XDatasheet.pdf
            size_mm: Some([70.0, 155.0, 35.0]),
            size_is_case: false,
        },
        aliases: &["tascamdr40", "dr40"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "pettersson-d980",
            name: "Pettersson D980",
            typical: false,
            // https://batsound.com/inc/files/pdf/D980UsersManual.pdf
            size_mm: Some([100.0, 170.0, 65.0]),
            size_is_case: true,
        },
        aliases: &["petterssond980", "d980"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "sm3bat",
            name: "Song Meter SM3BAT",
            typical: false,
            // https://www.global.bioweb.co/products/song-meter-sm3bat (12.75 x 7.875 x 2.56 inches)
            size_mm: Some([200.0, 324.0, 65.0]),
            size_is_case: true,
        },
        aliases: &["sm3bat", "songmetersm3bat", "wildlifeacousticssm3bat"],
    },
    DrawnOnly {
        drawing: Drawing {
            id: "sm3bat",
            name: "Song Meter SM3",
            typical: false,
            // The same case as the SM3BAT.
            size_mm: Some([200.0, 324.0, 65.0]),
            size_is_case: true,
        },
        aliases: &["sm3", "songmetersm3", "songmeter3", "wildlifeacousticssm3"],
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
            id: "tablet",
            name: "tablet",
            typical: true,
            size_mm: None,
            size_is_case: false,
        },
        aliases: &["tablet", "ipad", "galaxytab", "samsungtab"],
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
    // that are only drawn. One as short as "SM3" has to be the whole text.
    let longest = |aliases: &[&'static str]| {
        aliases
            .iter()
            .filter(|a| text == **a || (a.len() > 3 && text.contains(**a)))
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

    /// The size in the caption, from here or the device table, is the one the
    /// device was drawn to, in the same order: width, height, depth.
    #[test]
    fn sizes_match_the_drawings() {
        let js = include_str!("../../js/device-models.js");
        let drawn_to = |id: &str| -> Option<Vec<f32>> {
            let line = js.lines().find(|l| l.contains(&format!("D[\"{id}\"] =")))?;
            let (size, _) = line.split_once("size: [")?.1.split_once(']')?;
            Some(size.split(", ").map(|v| v.parse().unwrap()).collect())
        };
        let table = devices::DEVICES.iter().map(|d| (d.id, d.size_mm));
        let here = MODELS.iter().map(|m| (m.drawing.id, m.drawing.size_mm));
        for (id, size) in table.chain(here) {
            // Nothing is shown for a device whose maker gives no size.
            let Some(size) = size else { continue };
            assert_eq!(Some(size.to_vec()), drawn_to(id), "{id}");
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
            ("Samsung Galaxy Tab S7", Some("tablet")),
            ("ASUS K013 Tablet", Some("tablet")),
            ("iPad with Echo Meter Touch 2 Pro", Some("emt2-pro")),
            ("Galaxy Watch", None),
            ("Sennheiser 67", Some("shotgun-mic")),
            ("sennheiser MKH8060", Some("shotgun-mic")),
            ("Sennheiser MKH8020", None),
            ("Boya BY-BM6060L", Some("shotgun-mic")),
            ("Telinga Pro-X", Some("parabolic-mic")),
            ("Telinga dish with Sennheiser ME66", Some("parabolic-mic")),
            ("Omnidirectional microphone", None),
            ("Pettersson D980", Some("pettersson-d980")),
            ("Sony PCM-M10", Some("sony-pcm-m10")),
            ("Olympus LS-12", Some("olympus-ls14")),
            ("OM System LS-P5", Some("olympus-lsp5")),
            ("Tascam DR-07X", Some("tascam-dr07x")),
            ("Tascam DR-07", None),
            ("TASCAM DR-40", Some("tascam-dr40")),
            ("TASCAM DR-40X", Some("tascam-dr40")),
            ("SM3BAT", Some("sm3bat")),
            ("SM3", Some("sm3bat")),
            ("Song Meter SM3", Some("sm3bat")),
            ("Samsung SM-G973F", Some("phone")),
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
        assert_eq!(full("Tascam DR-40X"), Some(true));
        assert_eq!(full("OM System LS-P5"), Some(true));
        let name = |t: &str| drawing_for(t).map(|(d, _)| d.name);
        assert_eq!(name("Song Meter SM3BAT"), Some("Song Meter SM3BAT"));
        assert_eq!(name("Song Meter SM3"), Some("Song Meter SM3"));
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
