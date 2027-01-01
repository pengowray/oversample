//! Which drawing in `js/device-models-*.js` goes with a metadata text such as
//! "Pettersson D1000X" or "Sennheiser MKH416".
//!
//! Every device in [`crate::devices`] has a drawing. This file adds a few
//! devices that are only drawn, with no facts for Data analysis, and drawings
//! of a kind of device (a phone, a shotgun microphone) for the many models
//! that have none of their own.
//!
//! Misspellings of a device in [`crate::devices`] go in its aliases there.

use crate::devices::{self, reduce};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawing {
    /// The drawing's key in `js/device-models-*.js`.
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
    /// The drawing is of the kind of microphone inside a recorder.
    pub capsule: bool,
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
    /// As in [`devices::KnownDevice`]. The first is the full name: a text that
    /// has it needs no caption.
    aliases: &'static [&'static str],
    /// Names that count only when they are the whole text, because other
    /// texts have them inside a longer name.
    whole: &'static [&'static str],
    /// The text must also have a word from each of these lists.
    also: &'static [&'static [&'static str]],
}

impl DrawnOnly {
    /// Width, height and depth in millimetres. Leave it out when no source
    /// gives a size.
    const fn size(mut self, w: f32, h: f32, d: f32) -> Self {
        self.drawing.size_mm = Some([w, h, d]);
        self
    }
    /// As [`Self::size`], for [`Drawing::size_is_case`].
    const fn case_size(mut self, w: f32, h: f32, d: f32) -> Self {
        self.drawing.size_is_case = true;
        self.size(w, h, d)
    }
    const fn whole(mut self, names: &'static [&'static str]) -> Self {
        self.whole = names;
        self
    }
    const fn also(mut self, lists: &'static [&'static [&'static str]]) -> Self {
        self.also = lists;
        self
    }
}

const fn model(
    id: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
) -> DrawnOnly {
    let drawing = Drawing {
        id,
        name,
        typical: false,
        size_mm: None,
        size_is_case: false,
        capsule: false,
    };
    DrawnOnly {
        drawing,
        aliases,
        whole: &[],
        also: &[],
    }
}

const fn kind(id: &'static str, name: &'static str, aliases: &'static [&'static str]) -> DrawnOnly {
    let mut kind = model(id, name, aliases);
    kind.drawing.typical = true;
    kind
}

/// Models, by maker. Two that look the same share a drawing.
const MODELS: &[DrawnOnly] = &[
    // Dodotronic
    model(
        "ultramic-384k-evo",
        "Dodotronic Ultramic 384K EVO",
        &["ultramic384kevo", "ultramic384evo", "ultramicevo"],
    ),
    model(
        "ultramic-384k-evo",
        "Dodotronic Ultramic 192K EVO",
        &["ultramic192kevo", "ultramic192evo"],
    ),
    // The 200K, 250K and first 384K are tubes like the 384K BLE.
    model("ultramic-384k", "Dodotronic Ultramic", &["ultramic"]),
    // Magenta
    model("magenta-bat5", "Magenta Bat 5", &["magentabat5", "bat5"]),
    // Marantz
    // https://cdn.inmusicbrands.com/Marantz/cdn/1252/documents/PMD661mkII_datasheet.pdf
    model("marantz-pmd661", "Marantz PMD661", &["pmd661"]).size(93.0, 165.0, 36.0),
    // Olympus
    // https://www.bhphotovideo.com/c/product/642526-REG/Olympus_142570_LS_11_Compact_Stereo_Field.html
    model("olympus-ls11", "Olympus LS-11", &["olympusls11"]).size(48.0, 131.5, 22.4),
    // https://www.manualsdir.com/manuals/483024/olympus-ls-14-ls-12.html?page=95
    model("olympus-ls14", "Olympus LS-14", &["olympusls14"]).size(52.5, 138.7, 23.5),
    // The LS-14 without its third microphone; the two share a manual.
    model("olympus-ls14", "Olympus LS-12", &["olympusls12"]).size(52.5, 138.7, 23.5),
    // The maker's manual, hosted by scan.co.uk.
    model("olympus-lsp4", "Olympus LS-P4", &["olympuslsp4", "lsp4"]).size(39.6, 108.9, 14.4),
    // https://explore.omsystem.com/us/en/ls-p5-black
    model("olympus-lsp5", "Olympus LS-P5", &["olympuslsp5", "lsp5"]).size(39.6, 112.2, 16.1),
    // Olympus became OM System in 2021 and kept making the LS-P5.
    model("olympus-lsp5", "OM System LS-P5", &["omsystemlsp5"]).size(39.6, 112.2, 16.1),
    // Pettersson
    // https://batsound.com/inc/files/pdf/D980UsersManual.pdf
    model(
        "pettersson-d980",
        "Pettersson D980",
        &["petterssond980", "d980"],
    )
    .case_size(100.0, 170.0, 65.0),
    // https://batmanagement.com/products/pettersson-m500-microphone
    model(
        "pettersson-m500-384",
        "Pettersson M500",
        &["petterssonm500", "pettersonm500"],
    )
    .whole(&["m500"])
    .size(43.0, 114.0, 13.0),
    model(
        "pettersson-u384",
        "Pettersson u256",
        &["u256", "pettersson256"],
    ),
    // Sony
    // https://www.sony.jp/ic-recorder/products/archive/PCM-D50/spec.html
    model("sony-pcm-d50", "Sony PCM-D50", &["pcmd50"]).size(72.0, 154.5, 32.7),
    // https://www.sony-asia.com/electronics/support/digital-voice-recorders-pcm-series/pcm-m10/specifications
    model(
        "sony-pcm-m10",
        "Sony PCM-M10",
        &["sonypcmm10", "pcmm10", "sonym10"],
    )
    .size(62.0, 114.0, 21.8),
    // TASCAM
    // https://www.radiomuseum.org/r/teac_portable_digital_recorder_dr_07mkii_mark_2.html
    model(
        "tascam-dr07mk2",
        "TASCAM DR-07mkII",
        &["dr07mkii", "dr07mk2"],
    )
    .size(68.0, 158.0, 26.0),
    // https://www.fullcompass.com/common/files/39195-DR07XDatasheet.pdf
    model("tascam-dr07x", "TASCAM DR-07X", &["tascamdr07x", "dr07x"]).size(68.0, 158.0, 26.0),
    // The DR-40X, which has the same case: https://www.fullcompass.com/common/files/39208-DR40XDatasheet.pdf
    model("tascam-dr40", "TASCAM DR-40", &["tascamdr40", "dr40"]).size(70.0, 155.0, 35.0),
    // https://tascam.jp/int/product/fr-av2
    model("tascam-fr-av2", "TASCAM FR-AV2", &["frav2"]).size(99.0, 80.4, 40.3),
    // Teensy
    model(
        "teensy-active-recorder",
        "Teensy Active Recorder",
        &["teensyactiverecorder", "activerecorder", "teensyrecorder"],
    ),
    // Titley
    // https://www.titley-scientific.com/product/anabat-scout
    model("anabat-scout", "Titley Anabat Scout", &["anabatscout"]).size(74.0, 150.0, 38.0),
    // https://www.nhbs.com/titley-ranger
    model(
        "titley-ranger",
        "Titley Ranger",
        &["titleyranger", "anabatranger"],
    )
    .case_size(123.0, 194.0, 50.0),
    // Wildlife Acoustics
    model(
        "smm-u2",
        "Wildlife Acoustics SMM-U2",
        &["smmu2", "u2ultrasonic"],
    )
    .whole(&["u2"]),
    model(
        "sm2bat",
        "Song Meter SM2BAT",
        &["sm2bat", "songmetersm2bat", "songmeterbatdetector2"],
    ),
    model(
        "sm2bat",
        "Song Meter SM2",
        &[
            "sm2",
            "songmetersm2",
            "songmeter2",
            "sm2wildlife",
            "wildlifeacousticssm2",
        ],
    ),
    // Has the case of the Mini Bat.
    model(
        "sm-mini-bat",
        "Song Meter Mini",
        &["songmetermini", "smmini"],
    ),
    // https://www.wildcare.co.uk/song-meter-mini-2-acoustic-aa-recorder.html
    model(
        "sm-mini-2",
        "Song Meter Mini 2",
        &["songmetermini2", "smmini2"],
    )
    .size(177.0, 120.0, 40.0),
    // https://www.nhbs.com/en/song-meter-sm5-acoustic-recorder
    model(
        "sm5",
        "Song Meter SM5",
        &["songmetersm5", "sm5", "songmeter5", "wildlifeacousticssm5"],
    )
    .size(175.0, 191.0, 64.0),
    // https://www.nhbs.com/song-meter-sm5bat
    model(
        "sm5bat",
        "Song Meter SM5BAT",
        &["songmetersm5bat", "sm5bat", "wildlifeacousticssm5bat"],
    )
    .size(134.0, 191.0, 64.0),
    // https://www.global.bioweb.co/products/song-meter-sm3bat (12.75 x 7.875 x 2.56 inches)
    model(
        "sm3bat",
        "Song Meter SM3BAT",
        &["sm3bat", "songmetersm3bat", "wildlifeacousticssm3bat"],
    )
    .case_size(200.0, 324.0, 65.0),
    // The same case as the SM3BAT.
    model(
        "sm3bat",
        "Song Meter SM3",
        &["sm3", "songmetersm3", "songmeter3", "wildlifeacousticssm3"],
    )
    .case_size(200.0, 324.0, 65.0),
    // The same case as the SM4BAT FS, 186 mm wide with its microphones:
    // https://wildlabs.net/inventory/products/song-meter-sm4
    model(
        "sm4",
        "Song Meter SM4",
        &["sm4", "songmetersm4", "songmeter4", "wildlifeacousticssm4"],
    )
    .case_size(152.0, 218.0, 78.0),
    // Zoom
    // https://zoomcorp.com/media/documents/E_H1n_Specifications.pdf
    model("zoom-h1n", "Zoom H1n", &["zoomh1n", "h1n"]).size(50.0, 137.5, 32.0),
    // https://www.adorama.com/ZOZH1E.html
    model(
        "zoom-h1essential",
        "Zoom H1essential",
        &["h1essential", "zoomh1essential"],
    )
    .size(53.9, 136.6, 29.0),
    model("zoom-h1xlr", "Zoom H1 XLR", &["h1xlr", "zoomh1xlr"]),
    // https://www.manualslib.com/manual/663544/Zoom-H1.html
    model("zoom-h1", "Zoom H1", &["h1", "zoomh1"]).size(44.0, 136.0, 31.0),
    // https://device.report/zoom/h2n
    model("zoom-h2n", "Zoom H2n", &["h2n", "zoomh2n"]).size(67.6, 113.8, 42.7),
    // Without its microphone head:
    // https://zoomcorp.com/documents/3190/E_H6_Specifications.pdf
    model("zoom-h6", "Zoom H6", &["h6", "zoomh6"]).case_size(77.8, 152.8, 47.8),
    // https://www.cined.com/zoom-f6-field-recorder-now-available/
    model("zoom-f6", "Zoom F6", &["f6", "zoomf6"]).size(100.0, 62.9, 119.8),
];

/// Kinds, most telling first: a Telinga dish often holds another maker's
/// microphone, and a phone is often named beside the microphone plugged into
/// it or the program its recordings were edited with.
const KINDS: &[DrawnOnly] = &[
    kind(
        "parabolic-mic",
        "parabolic microphone",
        &["telinga", "parabol", "wildtronics"],
    ),
    kind(
        "shotgun-mic",
        "shotgun microphone",
        &[
            "shotgun",
            "sennheiserme66",
            "sennheiserme67",
            "sennheiserem66",
            "sennheiser66",
            "sennheiser67",
            "k6me66",
            "k6me67",
            "mkh416",
            "mkh60",
            "mkh70",
            "mkh8060",
            "mkh8070",
            "mke416",
            "mke60",
            "ntg1",
            "ntg2",
            "ntg3",
            "ntg4",
            "ntg5",
            "videomic",
            "bybm6060",
        ],
    ),
    // A Batlogger whose model isn't given.
    kind("batlogger-m", "Elekon Batlogger", &[]).whole(&["batlogger", "elekonbatlogger"]),
    kind(
        "raspberry-pi",
        "Raspberry Pi recorder",
        &["raspberry", "wurb", "batpi", "cloudedbats", "birdnetpi"],
    ),
    kind(
        "laptop",
        "laptop",
        &["laptop", "notebook", "macbook", "thinkpad"],
    ),
    kind(
        "tablet",
        "tablet",
        &["tablet", "ipad", "galaxytab", "samsungtab"],
    ),
    kind(
        "phone",
        "smartphone",
        &[
            "smartphone",
            "mobilephone",
            "cellphone",
            "mobiltelefon",
            "iphone",
            "androidphone",
            "samsung",
            "galaxy",
            "motorola",
            "motog",
            "pixel",
            "xiaomi",
            "xaomi",
            "redmi",
            "oneplus",
            "huawei",
            "unihertz",
            "gigaset",
            "zenfone",
            "fairphone",
            "nokia",
            "cats75",
        ],
    )
    .whole(&["phone", "handy"]),
    kind(
        "camera",
        "camera",
        &["nikon", "canoneos", "canonpowershot", "lumix", "dslr"],
    ),
    kind(
        "voice-recorder",
        "voice recorder",
        &[
            "olympusvn",
            "olympusdm",
            "olympusws",
            "sonyicd",
            "sonypx",
            "icdpx",
            "panasonicrr",
            "voicerecorder",
            "dictaphone",
            "diktiergerät",
        ],
    ),
    kind(
        "cassette-recorder",
        "cassette recorder",
        &["sonytcm", "tcm5000", "cassette", "kassette"],
    ),
    kind(
        "tape-recorder",
        "reel-to-reel tape recorder",
        &["racal", "reeltoreel", "uher", "nagraiii", "nagraiv"],
    ),
    kind(
        "condenser-mic",
        "condenser microphone",
        &[
            "mkh20", "mkh30", "mkh40", "mkh8020", "mkh8040", "mk012", "km184", "cmc6", "nt5",
            "rodent5", "rødent5",
        ],
    ),
    kind(
        "miniature-mic-mini-xlr-pair",
        "pair of miniature microphones with mini-XLR plugs",
        MINIATURE,
    )
    .also(&[MINI_XLR, PAIR]),
    kind(
        "miniature-mic-mini-xlr",
        "miniature microphone with mini-XLR plug",
        MINIATURE,
    )
    .also(&[MINI_XLR]),
    kind(
        "miniature-mic-xlr-pair",
        "pair of miniature microphones with XLR plugs",
        MINIATURE,
    )
    .also(&[XLR, PAIR]),
    kind(
        "miniature-mic-xlr",
        "miniature microphone with XLR plug",
        MINIATURE,
    )
    .also(&[XLR]),
    kind(
        "miniature-mic-pair",
        "pair of miniature microphones",
        MINIATURE,
    )
    .also(&[PAIR]),
    kind("miniature-mic", "miniature microphone", MINIATURE),
    kind("laptop", "laptop", &["computer", "audacity"]),
];

/// Small capsules on a cable, sold with clips or built at home. They are drawn
/// with a 3.5 mm plug unless the text names another.
const MINIATURE: &[&str] = &["em272", "em258", "aom5024", "clippy", "lavalier", "lomusi"];
const XLR: &[&str] = &["xlr"];
const MINI_XLR: &[&str] = &["minixlr", "xlrmini", "ta3f", "ta4f", "ta5f"];
/// Words for two microphones. "2x" alone would also be in "EM272 XLR".
const PAIR: &[&str] = &[
    "stereo", "pair", "paar", "paire", "binaural", "x2", "2xem", "2xaom", "2xclippy", "2xprimo",
];

const fn capsule(
    id: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
) -> DrawnOnly {
    let mut capsule = kind(id, name, aliases);
    capsule.drawing.capsule = true;
    capsule
}

/// The same, for a drawing of one part and not of a kind of microphone.
const fn part(
    id: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    [w, h, d]: [f32; 3],
) -> DrawnOnly {
    let mut part = capsule(id, name, aliases).size(w, h, d);
    part.drawing.typical = false;
    part
}

/// Drawings of the microphone inside a recorder, by what the text calls it. The
/// parts are before the kinds, because a text may have both: "Knowles FG electret".
const CAPSULES: &[DrawnOnly] = &[
    // https://www.digikey.co.uk/en/products/detail/syntiant/SPU0410LR5H-QB/2420983
    // Its height is the datasheet's 1.1 mm. DigiKey has the most it can be, 1.2.
    part(
        "knowles-spu0410",
        "Knowles SPU0410LR5H (MEMS)",
        &["spu0410"],
        [3.0, 3.76, 1.1],
    ),
    // The FG-23629-P16: https://www.digikey.hk/en/products/detail/knowles/FG-23629-P16/697725
    // Those with other endings in their names look the same, but some are 3.2 mm long.
    part(
        "knowles-fg",
        "Knowles FG (electret)",
        &["knowlesfg", "fg23"],
        [2.57, 2.57, 2.57],
    )
    .whole(&["fg"]),
    capsule("mems-chip", "MEMS microphone", &["mems"]),
    capsule(
        "electret-capsule",
        "electret microphone",
        &["electret", "elektret"],
    ),
];

/// The microphone that a recorder is made with.
struct BuiltIn {
    /// The recorder's drawing.
    recorder: &'static str,
    /// The text must have one of these. Models that share a drawing can have
    /// different microphones. Empty for any text.
    words: &'static [&'static str],
    /// The microphone's drawing, in [`CAPSULES`].
    mic: &'static str,
    /// The version that has this microphone, when the text does not say which
    /// version it is.
    version: Option<&'static str>,
}

const fn built_in(
    recorder: &'static str,
    words: &'static [&'static str],
    mic: &'static str,
) -> BuiltIn {
    BuiltIn {
        recorder,
        words,
        mic,
        version: None,
    }
}

/// Recorders whose maker says what microphone is in them. The first that fits
/// counts. The Pettersson D500X is left out: the first one has an electret
/// microphone inside, and the Mk II has none. So are the Song Meters and the Echo
/// Meter Touch 2, because Wildlife Acoustics does not say, and the Magenta Bat 5,
/// because the maker's pages disagree.
const BUILT_IN_MICS: &[BuiltIn] = &[
    // https://bioacoustics.stackexchange.com, "What is the AudioMoth absolute
    // sensitivity in V/Pa?". That 1.0.0 and 1.1.0 have the SPM0408LE5H was seen only in
    // a search result, from the maker's support pages.
    built_in("audiomoth", &["100", "110"], "mems-chip"),
    built_in("audiomoth", &["120"], "knowles-spu0410"),
    BuiltIn {
        version: Some("AudioMoth 1.2.0"),
        ..built_in("audiomoth", &[], "knowles-spu0410")
    },
    // https://www.batlogger.com/en/products/batlogger_m/ ("FG black/green")
    built_in("batlogger-m", &["batloggerm"], "knowles-fg"),
    // https://www.batlogger.com/en/accessories/mic_m2_sisonic/
    built_in("batlogger-m2", &[], "mems-chip"),
    // https://batsound.com/?p=9
    built_in("pettersson-d240x", &[], "electret-capsule"),
    // https://batsound.com/product/m500-384-usb-ultrasound-microphone/ and .../m500-...
    built_in("pettersson-m500-384", &[], "electret-capsule"),
    // https://batsound.com/product/u384-usb-ultrasound-microphone/ and .../u256-...
    built_in("pettersson-u384", &[], "mems-chip"),
    // The parts lists for both have an "analogue MEMS" microphone:
    // https://docs.google.com/presentation/d/1EOspr2wLLszOsEDd4SiU39Nzjzlm8I_I/htmlpresent
    built_in("pippyg", &[], "mems-chip"),
    built_in("pipistrelle", &[], "mems-chip"),
    // The user manual, and a shop's diagram of the parts.
    built_in("anabat-walkabout", &[], "knowles-fg"),
    // https://www.dodotronic.com/product/ultramic-um250k/ compares them.
    built_in("ultramic-384k", &["384"], "knowles-fg"),
    built_in("ultramic-384k", &["192", "200", "250"], "mems-chip"),
    // https://www.dodotronic.com/microphone-comparison/ ("Double MEMS")
    built_in("ultramic-384k-evo", &[], "mems-chip"),
];

/// A drawing of the microphone inside a recorder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    pub drawing: Drawing,
    /// "AudioMoth 1.2.0", when other versions of the recorder have another
    /// microphone and the text does not say which version it is.
    pub version: Option<&'static str>,
}

/// The microphone inside the recorder that a file's device text names, when its
/// maker says what it is. `None` when the text says it had an external one.
fn built_in_mic(recorder: &str) -> Option<Capsule> {
    let id = drawing_for(recorder)?.0.id;
    let text = reduce(recorder);
    if text.contains("extern") {
        return None;
    }
    let found = BUILT_IN_MICS.iter().find(|b| {
        b.recorder == id && (b.words.is_empty() || b.words.iter().any(|w| text.contains(w)))
    })?;
    let drawing = CAPSULES.iter().find(|c| c.drawing.id == found.mic)?.drawing;
    Some(Capsule {
        drawing,
        version: found.version,
    })
}

/// Words that say a microphone is part of the recorder, in English, French,
/// German and Dutch: "built-in", "internal omni", "interne".
const BUILT_IN: &[&str] = &[
    "builtin",
    "inbuilt",
    "intern",
    "integr",
    "intégr",
    "onboard",
    "eingebaut",
    "ingebouwd",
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
    let longest = |aliases: &[&'static str], whole: &[&'static str]| {
        let inside = aliases
            .iter()
            .filter(|a| text == **a || (a.len() > 3 && text.contains(**a)));
        let is = whole.iter().filter(|w| text == **w);
        inside.chain(is).map(|a| a.len()).max()
    };
    let drawn_only = MODELS
        .iter()
        .filter_map(|m| Some((longest(m.aliases, m.whole)?, m.drawing, m.aliases[0])))
        .max_by_key(|(len, ..)| *len);
    let known = devices::identify(&text).map(|d| {
        let drawing = Drawing {
            id: d.id,
            name: d.name,
            typical: false,
            size_mm: d.size_mm,
            size_is_case: SIZE_IS_CASE.contains(&d.id),
            capsule: false,
        };
        (longest(d.aliases, &[]).unwrap_or(0), drawing, d.aliases[0])
    });
    // At the same length, the last one: the device table has "Song Meter Mini 2"
    // among the names of the Mini Bat 2, and there is a drawing of its own here.
    if let Some((_, drawing, full_name)) = known
        .into_iter()
        .chain(drawn_only)
        .max_by_key(|(len, ..)| *len)
    {
        // The SM4BAT FS and ZC look the same, so "SM4BAT" is name enough.
        let full = text.contains(full_name) || drawing.id == "sm4bat-fs";
        return Some((drawing, full));
    }
    KINDS
        .iter()
        .filter(|k| longest(k.aliases, k.whole).is_some())
        .filter(|k| {
            k.also
                .iter()
                .all(|list| list.iter().any(|w| text.contains(w)))
        })
        .find(|k| k.drawing.id != "phone" || !NOT_A_PHONE.iter().any(|w| text.contains(w)))
        .map(|k| (k.drawing, false))
}

/// Whether a recorder is used with its own microphone, as a bat detector is. A field
/// recorder may have any microphone plugged in.
fn records_with_its_own(id: &str) -> bool {
    devices::DEVICES
        .iter()
        .find(|d| d.id == id)
        .is_some_and(|d| d.kind != devices::DeviceKind::FieldRecorder)
}

/// The recorder's own microphone, for a file that says nothing about the
/// microphone. `recorder` is the file's device text.
pub fn unnamed_mic(recorder: &str) -> Option<OwnMic> {
    let id = drawing_for(recorder)?.0.id;
    let capsule = built_in_mic(recorder);
    let own = records_with_its_own(id) && !reduce(recorder).contains("extern");
    (own || capsule.is_some()).then_some(OwnMic {
        in_recorder: true,
        capsule,
    })
}

/// What a microphone text says about a microphone that has no picture of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnMic {
    /// It is part of the recorder.
    pub in_recorder: bool,
    /// A drawing of it, or of its kind, when the text says what it is or the
    /// recorder's maker does.
    pub capsule: Option<Capsule>,
}

/// Reads a file's microphone text, such as "built-in", "MEMS" or "Advanced
/// electret", with the text that names its recorder. `None` when the text names
/// another microphone, or says nothing that can be shown.
pub fn own_mic(text: &str, recorder: Option<&str>) -> Option<OwnMic> {
    let built_in = recorder.and_then(built_in_mic);
    let recorder = recorder.and_then(drawing_for).map(|(d, _)| d);
    let reduced = reduce(text);
    let has = |words: &[&str]| words.iter().any(|w| reduced.contains(w));
    if has(&["extern"]) {
        return None;
    }
    let named = drawing_for(text).map(|(d, _)| d.id);
    if named.is_some_and(|id| recorder.is_none_or(|r| r.id != id)) {
        return None;
    }
    let capsule = CAPSULES
        .iter()
        .find(|c| has(c.aliases) || c.whole.contains(&reduced.as_str()))
        .map(|c| Capsule {
            drawing: c.drawing,
            version: None,
        });
    // A drawing of a kind of recorder can't show where the microphone is on this
    // one.
    let in_recorder = recorder.filter(|r| !r.typical).is_some_and(|r| {
        named.is_some() || has(BUILT_IN) || (capsule.is_some() && records_with_its_own(r.id))
    });
    // The text may say only "MEMS" when the maker names the part.
    let electret = |c: Capsule| c.drawing.name.contains("electret");
    let capsule = match (capsule, built_in.filter(|_| in_recorder)) {
        (Some(said), Some(made)) if said.drawing.typical && electret(said) == electret(made) => {
            Some(made)
        }
        (said, made) => said.or(made),
    };
    (in_recorder || capsule.is_some()).then_some(OwnMic {
        in_recorder,
        capsule,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAWINGS: &str = concat!(
        include_str!("../../js/device-models-recorders.js"),
        include_str!("../../js/device-models-bats.js"),
        include_str!("../../js/device-models-outdoors.js"),
        include_str!("../../js/device-models-kinds.js"),
    );

    fn id(text: &str) -> Option<&'static str> {
        drawing_for(text).map(|(d, _)| d.id)
    }

    /// Every device this file or the device table can name has a drawing, and
    /// every drawing can be reached.
    #[test]
    fn drawings_and_devices_match() {
        let drawn: Vec<&str> = DRAWINGS
            .lines()
            .filter_map(|l| l.trim_start().strip_prefix("D[\"")?.split_once("\"] ="))
            .map(|(id, _)| id)
            .collect();
        let named: Vec<&str> = devices::DEVICES
            .iter()
            .map(|d| d.id)
            .chain(
                MODELS
                    .iter()
                    .chain(KINDS)
                    .chain(CAPSULES)
                    .map(|m| m.drawing.id),
            )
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
        let drawn_to = |id: &str| -> Option<Vec<f32>> {
            let line = DRAWINGS
                .lines()
                .find(|l| l.contains(&format!("D[\"{id}\"] =")))?;
            let (size, _) = line.split_once("size: [")?.1.split_once(']')?;
            Some(size.split(", ").map(|v| v.parse().unwrap()).collect())
        };
        let table = devices::DEVICES.iter().map(|d| (d.id, d.size_mm));
        let here = MODELS
            .iter()
            .chain(CAPSULES)
            .map(|m| (m.drawing.id, m.drawing.size_mm));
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
            ("Sennheiser MKH8020", Some("condenser-mic")),
            ("Sennheiser EM-66 EM-62", Some("shotgun-mic")),
            ("Rode NTG-2", Some("shotgun-mic")),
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
            ("Tascam DR07mkII", Some("tascam-dr07mk2")),
            ("Tascam Portcapture X8", Some("tascam-x8")),
            ("Tascam X8", Some("tascam-x8")),
            ("TASCAM Portacapture X6", Some("tascam-x6")),
            ("Tascam X6", Some("tascam-x6")),
            ("TASCAM DR-40", Some("tascam-dr40")),
            ("TASCAM DR-40X", Some("tascam-dr40")),
            ("SM3BAT", Some("sm3bat")),
            ("SM Mini", Some("sm-mini-bat")),
            ("SM Mini 2", Some("sm-mini-2")),
            ("Song Meter Mini 2", Some("sm-mini-2")),
            ("Wildlife Acoustics Song Meter Mini 2 AA", Some("sm-mini-2")),
            ("SM Mini 2 Bat", Some("sm-mini-bat-2")),
            ("SM5", Some("sm5")),
            ("Song Meter SM5", Some("sm5")),
            ("Wildlife Acoustics SM5BAT", Some("sm5bat")),
            ("Song Meter SM5BAT", Some("sm5bat")),
            ("Song Meter Mini 2 Bat", Some("sm-mini-bat-2")),
            ("SM3", Some("sm3bat")),
            ("Song Meter SM3", Some("sm3bat")),
            ("Samsung SM-G973F", Some("phone")),
            ("built-in", None),
            ("Nikon D7000", Some("camera")),
            ("U2", Some("smm-u2")),
            ("SMM-U2 ultrasonic microphone", Some("smm-u2")),
            ("Pettersson u256", Some("pettersson-u384")),
            // Typed into a list that counted up from u384.
            ("Pettersson u391", Some("pettersson-u384")),
            (
                "Pettersson M500 + Windows computer",
                Some("pettersson-m500-384"),
            ),
            ("Pettersson M500-384", Some("pettersson-m500-384")),
            ("DX500", Some("pettersson-d500x")),
            ("Dodotronic Ultramic 250K", Some("ultramic-384k")),
            ("Dodotronic Ultramic192K EVO", Some("ultramic-384k-evo")),
            ("SMMicra", Some("sm-micro-2")),
            ("EMT Pro", Some("emt2-pro")),
            ("SM4", Some("sm4")),
            ("Song Meter SM4", Some("sm4")),
            ("Song Meter SM4BAT FS", Some("sm4bat-fs")),
            ("SM2 Wildlife", Some("sm2bat")),
            ("Wildlife Acoustics SM2", Some("sm2bat")),
            ("Song Meter Bat Detector 2 +", Some("sm2bat")),
            ("Anabat Scout", Some("anabat-scout")),
            ("Titley Ranger", Some("titley-ranger")),
            ("Tensy ActiveRecorder", Some("teensy-active-recorder")),
            ("Teensy Passive Recorder", None),
            ("WURB autobox", Some("raspberry-pi")),
            ("Batlogger", Some("batlogger-m")),
            ("Batlogger A+", None),
            ("Zoom H1", Some("zoom-h1")),
            ("Zoom H1 Essential", Some("zoom-h1essential")),
            ("Zoom H1 XLR", Some("zoom-h1xlr")),
            ("Zoom H2n", Some("zoom-h2n")),
            ("ZoomH2", None),
            ("Zoom F6 …", Some("zoom-f6")),
            ("LS-P4", Some("olympus-lsp4")),
            ("Marantz PMD661 MKIII", Some("marantz-pmd661")),
            ("Marantz PMD-660", None),
            ("Gigaset GX4", Some("phone")),
            ("Handy", Some("phone")),
            ("Handy Recorder", None),
            ("iPhone voice recorder app", Some("phone")),
            ("Lenovo tablet", Some("tablet")),
            ("Samsung laptop", Some("laptop")),
            ("Laptop/Audacity", Some("laptop")),
            ("Samsung A52, edited in Audacity", Some("phone")),
            ("Olympus VN-8600PC", Some("voice-recorder")),
            ("Sony TCM-5.000 EV K7", Some("cassette-recorder")),
            ("Racal (tape)", Some("tape-recorder")),
            ("Clippy EM272", Some("miniature-mic")),
            ("Micbooster stereo Clippy EM272", Some("miniature-mic-pair")),
            ("EM272 x 2", Some("miniature-mic-pair")),
            ("Clippy XLR EM272Z1", Some("miniature-mic-xlr")),
            ("Clippy EM272XLR Stereo", Some("miniature-mic-xlr-pair")),
            ("Primo EM258 + Rode VXLR Plus", Some("miniature-mic-xlr")),
            ("Lavalier, mini-XLR (TA4F)", Some("miniature-mic-mini-xlr")),
            ("2 x EM272 mini XLR", Some("miniature-mic-mini-xlr-pair")),
            ("Telinga with Clippy XLR stereo", Some("parabolic-mic")),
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
        assert_eq!(full("SM4"), Some(true));
        assert_eq!(full("Zoom H1 XLR"), Some(true));
        assert_eq!(full("U2"), Some(false));
        assert_eq!(full("Active recorder"), Some(false));
        let name = |t: &str| drawing_for(t).map(|(d, _)| d.name);
        assert_eq!(name("Song Meter SM3BAT"), Some("Song Meter SM3BAT"));
        assert_eq!(name("Song Meter SM3"), Some("Song Meter SM3"));
        assert_eq!(name("Song Meter SM4BAT"), Some("Song Meter SM4BAT FS"));
        assert_eq!(name("SM2BAT+"), Some("Song Meter SM2BAT"));
        assert_eq!(name("Pettersson M500-384"), Some("Pettersson M500-384"));
        assert_eq!(name("Pettersson M500"), Some("Pettersson M500"));
        assert_eq!(name("U2"), Some("Wildlife Acoustics SMM-U2"));
    }

    /// Microphone and device texts as they are in Xeno-canto recordings.
    #[test]
    fn reads_the_text_for_a_microphone_that_is_part_of_the_recorder() {
        let read = |device: &str, mic: &str| {
            own_mic(mic, Some(device))
                .map(|m| (m.in_recorder, m.capsule.map_or("", |c| c.drawing.id)))
        };
        const MEMS: &str = "mems-chip";
        const ELECTRET: &str = "electret-capsule";
        const SPU0410: &str = "knowles-spu0410";
        const FG: &str = "knowles-fg";
        for (device, mic, want) in [
            ("Audio Moth 1.2.0", "MEMS", Some((true, SPU0410))),
            ("AudioMoth 1.1.0", "MEMS", Some((true, MEMS))),
            ("AudioMoth 192 kHz", "AudioMoth MEMS", Some((true, SPU0410))),
            ("AudioMoth", "Analog MEMS microphone", Some((true, SPU0410))),
            // Not what the maker says, so the text counts.
            ("AudioMoth", "electret", Some((true, ELECTRET))),
            ("AudioMoth 1.2.0", "internal", Some((true, SPU0410))),
            (
                "Pettersson D500x",
                "Advanced electret",
                Some((true, ELECTRET)),
            ),
            ("Pettersson u384", "MEMS", Some((true, MEMS))),
            (
                "Titley Walkabout",
                "omnidirectional Knowles FG",
                Some((true, FG)),
            ),
            (
                "Song Meter Mini Bat 2",
                "integrated microphone",
                Some((true, "")),
            ),
            (
                "Wildlife Acoustics Song Meter Mini Bat 2 AA",
                "Wildlife Acoustics Song Meter Mini Bat 2 AA built in microphone",
                Some((true, "")),
            ),
            ("Apodemus Pippyg 2", "interne", Some((true, MEMS))),
            ("Tascam DR-100 mk3", "internal omni", Some((true, ""))),
            // A field recorder with another microphone plugged in.
            ("Tascam DR100 mk3", "FG23652", Some((false, FG))),
            ("SM4 wildlife sound 384kHz", "external electret", None),
            // Its place on a phone of any make is not known.
            ("iPhone 16", "internal", None),
            ("Samsung J4+", "MEMS", Some((false, MEMS))),
            (
                "Teensy bat detector",
                "Knowles SPU0410LR5H-QB",
                Some((false, SPU0410)),
            ),
            ("", "electret", Some((false, ELECTRET))),
            // These have a picture of their own, or say nothing to show.
            ("Sony PCM-A10", "Clippy EM272", None),
            ("Zoom F3", "Primo EM272 electret", None),
            ("AudioMoth", "", None),
            ("Pettersson D500x", "good", None),
        ] {
            assert_eq!(read(device, mic), want, "{device} / {mic}");
        }
    }

    #[test]
    fn knows_the_microphone_inside_a_recorder() {
        let read = |text: &str| built_in_mic(text).map(|c| (c.drawing.id, c.version));
        let version = Some("AudioMoth 1.2.0");
        for (text, want) in [
            ("AudioMoth", Some(("knowles-spu0410", version))),
            ("AudioMoth 1.2.0", Some(("knowles-spu0410", None))),
            ("AudioMoth 1.0.0", Some(("mems-chip", None))),
            ("AudioMoth, external microphone", None),
            ("UltraMic384K_EVO 16bit r0", Some(("mems-chip", None))),
            ("Ultramic 384K BLE", Some(("knowles-fg", None))),
            ("Dodotronic Ultramic 250K", Some(("mems-chip", None))),
            ("Dodotronic Ultramic", None),
            ("Pettersson u256", Some(("mems-chip", None))),
            ("Pettersson M500", Some(("electret-capsule", None))),
            ("Pettersson D500X", None),
            ("Batlogger M", Some(("knowles-fg", None))),
            ("Batlogger M2", Some(("mems-chip", None))),
            ("Batlogger", None),
            ("Song Meter Mini Bat 2", None),
            ("iPhone 16", None),
        ] {
            assert_eq!(read(text), want, "{text}");
        }
        for b in BUILT_IN_MICS {
            assert!(DRAWINGS.contains(&format!("D[\"{}\"] =", b.recorder)));
            assert!(CAPSULES.iter().any(|c| c.drawing.id == b.mic));
        }
    }

    #[test]
    fn aliases_are_reduced() {
        for m in MODELS.iter().chain(KINDS).chain(CAPSULES) {
            for a in m.aliases.iter().chain(m.whole) {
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
