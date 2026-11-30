//! Recorders and microphones the app knows facts about: what bit depth they
//! record, at which sample rates, and how big they are.
//!
//! One table serves two features. Data analysis compares what it measured in
//! a file with what the named recorder is known to write ("12-bit samples, as
//! this recorder writes"). The Info tab draws the recorder from `shape`.
//!
//! Every fact has a basis: `measured` says what the app's own test library
//! showed, `sources` are the maker's documents. Leave a field `None` or empty
//! when neither supports it. Specs and their sources are collected in
//! `../batchi-extras/mic-analysis/09-device-specs.md`.

/// What the samples of a recorder's files look like to the bit-depth tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    /// The lowest bits are always 0: `bits`-bit samples in a wider file.
    ZeroPadded { bits: u8 },
    /// A converter of `adc_bits`, whose readings the recorder filters or
    /// scales, so the file's low bits are not empty.
    Processed { adc_bits: u8 },
    /// All bits of the file's depth are in use.
    FullDepth,
    /// 32-bit float files.
    Float,
    /// Not known.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    BatDetector,
    UsbMicrophone,
    PassiveRecorder,
    FieldRecorder,
}

/// A simple solid, for the wireframe drawing. Sizes in millimetres; the
/// origin is the centre of the body, x across, y up, z towards the viewer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// A box: centre and size. A size of 0 on one axis makes a flat
    /// rectangle, for a screen on a face other than the front.
    Box { at: [f32; 3], size: [f32; 3] },
    /// A cylinder: centre, the axis it lies along (0 x, 1 y, 2 z), radius,
    /// length. A length of 0 draws one circle (a round key pad, a speaker
    /// grille).
    Cylinder {
        at: [f32; 3],
        axis: u8,
        radius: f32,
        length: f32,
    },
    /// A flat rectangle on the front face (a screen or a label): centre and
    /// width, height. z is the face it lies on.
    Panel { at: [f32; 3], size: [f32; 2] },
    /// A round solid along any line, from the centre of one end to the centre
    /// of the other, with a radius at each end. Equal radii make a tilted
    /// cylinder (one capsule of a crossed X-Y pair); unequal radii make a
    /// horn.
    Cone {
        from: [f32; 3],
        to: [f32; 3],
        r_from: f32,
        r_to: f32,
    },
    /// A box with its edges along `axis` (0 x, 1 y, 2 z) rounded to `radius`:
    /// axis 2 rounds the corners seen from the front. A size of 0 along
    /// `axis` draws one rounded outline round the sides (a lid seam).
    Rounded {
        at: [f32; 3],
        size: [f32; 3],
        axis: u8,
        radius: f32,
    },
    /// A solid of `length` along `axis` whose cross-section is `outline`,
    /// for a body that is not a box: a sloped top, a taper, a step. Points
    /// are relative to `at`, in the two axes after `axis`: (y, z) for axis
    /// 0, (z, x) for axis 1, (x, y) for axis 2. A length of 0 draws the
    /// outline once.
    Prism {
        at: [f32; 3],
        axis: u8,
        outline: &'static [[f32; 2]],
        length: f32,
    },
    /// `count` parallel lines of `size[0]` along the axis `along`, spread
    /// evenly over `size[1]` along the axis `across` (a speaker grille,
    /// ribs, hinge knuckles). They lie on the face square to the third axis,
    /// on the side of the body where `at` is.
    Grille {
        at: [f32; 3],
        along: u8,
        across: u8,
        size: [f32; 2],
        count: u8,
    },
}

/// The two axes after `axis`, in the order `Prism` uses them.
pub fn plane_axes(axis: u8) -> (usize, usize) {
    let a = axis as usize % 3;
    ((a + 1) % 3, (a + 2) % 3)
}

impl Part {
    /// The smallest box, as (lowest corner, highest corner), that holds the
    /// part.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        let mut add = |p: [f32; 3], half: [f32; 3]| {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i] - half[i]);
                hi[i] = hi[i].max(p[i] + half[i]);
            }
        };
        match *self {
            Part::Box { at, size } => add(at, size.map(|s| s / 2.0)),
            Part::Cylinder {
                at,
                axis,
                radius,
                length,
            } => {
                let mut half = [radius; 3];
                half[axis as usize % 3] = length / 2.0;
                add(at, half);
            }
            Part::Panel { at, size } => add(at, [size[0] / 2.0, size[1] / 2.0, 0.0]),
            // Each end's disc fits in a cube of its radius, so this box can be
            // a little larger than the cone.
            Part::Cone {
                from,
                to,
                r_from,
                r_to,
            } => {
                add(from, [r_from; 3]);
                add(to, [r_to; 3]);
            }
            Part::Rounded { at, size, .. } => add(at, size.map(|s| s / 2.0)),
            Part::Prism {
                at,
                axis,
                outline,
                length,
            } => {
                let (j, k) = plane_axes(axis);
                for p in outline {
                    let mut c = at;
                    c[j] += p[0];
                    c[k] += p[1];
                    let mut half = [0.0; 3];
                    half[axis as usize % 3] = length / 2.0;
                    add(c, half);
                }
            }
            Part::Grille {
                at,
                along,
                across,
                size,
                ..
            } => {
                let mut half = [0.0; 3];
                half[along as usize % 3] = size[0] / 2.0;
                half[across as usize % 3] = size[1] / 2.0;
                add(at, half);
            }
        }
        (lo, hi)
    }
}

/// The solids of a device's drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// How many of the first `parts` make up the body. Together they fill
    /// `size_mm`, centred on the origin: one box for most devices; for a bare
    /// board on a battery holder, the board and the holder.
    pub body: usize,
    /// Solids drawn in full lines.
    pub parts: &'static [Part],
    /// Small marks on the faces (keys, seams, grilles), drawn in lighter
    /// lines and only on faces turned towards the viewer.
    pub detail: &'static [Part],
}

impl Shape {
    /// No drawing.
    pub const NONE: Shape = Shape {
        body: 0,
        parts: &[],
        detail: &[],
    };

    pub const fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnownDevice {
    pub id: &'static str,
    /// Maker and model, as the maker writes them.
    pub name: &'static str,
    pub kind: DeviceKind,
    /// Lower-case letters and digits only. The device is recognised when a
    /// file's device text, reduced the same way, contains one of these.
    pub aliases: &'static [&'static str],
    /// Resolution of the analogue-to-digital converter, when the maker states it.
    pub adc_bits: Option<u8>,
    /// The files it writes, in a few words: "16-bit WAV".
    pub files: &'static str,
    pub expect: Expect,
    /// Sample rates it can record at, in Hz. Empty when not known.
    pub rates: &'static [u32],
    /// Rates that few other devices use, so a file at one of them points to
    /// this device even when `rates` is not known in full.
    pub telltale_rates: &'static [u32],
    /// What the app's test library showed, in one sentence. Empty when the
    /// library has no files from this device.
    pub measured: &'static str,
    /// Maker's documents: label and address.
    pub sources: &'static [(&'static str, &'static str)],
    /// Body size in millimetres: width, height, depth.
    pub size_mm: Option<[f32; 3]>,
    /// Solids to draw. Empty when the app has no drawing.
    pub shape: Shape,
}

include!("devices_table.rs");

fn reduce(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// The known device a file's device text names, if any. `claim` is free
/// text: GUANO "Make Model", a Xeno-canto device row, a `wamd` model.
///
/// The longest matching alias wins, so "Song Meter Mini Bat 2" is not read
/// as a "Song Meter Mini Bat".
pub fn identify(claim: &str) -> Option<&'static KnownDevice> {
    let text = reduce(claim);
    DEVICES
        .iter()
        .flat_map(|d| d.aliases.iter().map(move |a| (d, *a)))
        .filter(|(_, alias)| text.contains(alias))
        .max_by_key(|(_, alias)| alias.len())
        .map(|(d, _)| d)
}

/// Whether `text` already gives the device's name, comparing letters and
/// digits only and ignoring case: "SONG METER MINI-BAT" gives "Song Meter
/// Mini Bat".
pub fn names_device(text: &str, device: &KnownDevice) -> bool {
    reduce(text).contains(&reduce(device.name))
}

pub fn by_id(id: &str) -> Option<&'static KnownDevice> {
    DEVICES.iter().find(|d| d.id == id)
}

/// Devices whose files are known to look like `expect`.
pub fn with_expectation(expect: Expect) -> impl Iterator<Item = &'static KnownDevice> {
    DEVICES.iter().filter(move |d| d.expect == expect)
}

/// Devices a file's sample rate points to: those with `rate` among their
/// telltale rates, or, for a rate above 192 kHz, the devices that record at
/// it when at most three do. Common rates point to no device.
pub fn with_unusual_rate(rate: u32) -> Vec<&'static KnownDevice> {
    let telltale: Vec<_> = DEVICES
        .iter()
        .filter(|d| d.telltale_rates.contains(&rate))
        .collect();
    if !telltale.is_empty() || rate <= 192_000 {
        return telltale;
    }
    let found: Vec<_> = DEVICES.iter().filter(|d| d.rates.contains(&rate)).collect();
    if found.len() <= 3 {
        found
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_are_reduced_and_ids_unique() {
        for (i, d) in DEVICES.iter().enumerate() {
            assert!(!d.aliases.is_empty(), "{} has no alias", d.id);
            for a in d.aliases {
                assert_eq!(reduce(a), *a, "{}: alias {a:?} is not reduced", d.id);
            }
            assert!(
                DEVICES[..i].iter().all(|e| e.id != d.id),
                "duplicate id {}",
                d.id
            );
        }
    }

    /// The body parts fill `size_mm` round the origin, and no part's centre
    /// is further from it than twice the body's largest side.
    #[test]
    fn shapes_start_with_the_body_and_stay_near_it() {
        for d in DEVICES.iter().filter(|d| !d.shape.is_empty()) {
            let size = d
                .size_mm
                .unwrap_or_else(|| panic!("{} has a shape but no size", d.id));
            let shape = d.shape;
            assert!(
                (1..=shape.parts.len()).contains(&shape.body),
                "{}: body is {} of {} parts",
                d.id,
                shape.body,
                shape.parts.len()
            );
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for part in &shape.parts[..shape.body] {
                let (l, h) = part.bounds();
                for i in 0..3 {
                    lo[i] = lo[i].min(l[i]);
                    hi[i] = hi[i].max(h[i]);
                }
            }
            for i in 0..3 {
                assert!(
                    (hi[i] - lo[i] - size[i]).abs() < 0.01 && (hi[i] + lo[i]).abs() < 0.01,
                    "{}: the body is not {size:?} at the centre",
                    d.id
                );
            }
            let limit = 2.0 * size.iter().cloned().fold(0.0, f32::max);
            for (n, part) in shape.parts.iter().chain(shape.detail).enumerate() {
                let (lo, hi) = part.bounds();
                let c: Vec<f32> = (0..3).map(|i| (lo[i] + hi[i]) / 2.0).collect();
                let dist = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
                assert!(dist <= limit, "{}: part {n} is {dist} mm out", d.id);
                assert!(
                    (0..3).all(|i| hi[i] >= lo[i] && hi[i].is_finite()),
                    "{}: part {n} has a negative size",
                    d.id
                );
            }
        }
    }

    #[test]
    fn identifies_library_spellings() {
        let cases = [
            (
                "Wildlife Acoustics, Inc. Song Meter Mini Bat",
                "sm-mini-bat",
            ),
            ("Song meter mini bat 2", "sm-mini-bat-2"),
            ("Petterson Ultrasound Microphone u384", "pettersson-u384"),
            ("Pettersson D1000X", "pettersson-d1000x"),
            ("petterson d1000", "pettersson-d1000x"),
            ("Audio Moth 1.2.0", "audiomoth"),
            ("BATLOGGER M", "batlogger-m"),
            ("Batlogger M2", "batlogger-m2"),
            ("Echometer Touch 2 Pro", "emt2-pro"),
            ("echo meter touch 2", "emt2"),
            (
                "Avisoft UltraSoundGate 116Hme (CM16/CMPA)",
                "avisoft-usg-116h",
            ),
            ("Wildlife Acoustics, SM4BAT-FS", "sm4bat-fs"),
            ("Apodemus PippyG", "pippyg"),
            ("Pipistrelle mini", "pipistrelle"),
        ];
        for (claim, id) in cases {
            assert_eq!(identify(claim).map(|d| d.id), Some(id), "{claim}");
        }
        assert_eq!(identify("iPhone 13"), None);
    }

    #[test]
    fn names_device_ignores_case_and_punctuation() {
        let d = by_id("sm-mini-bat").unwrap();
        assert!(names_device("SONG METER MINI-BAT", d));
        assert!(names_device("Wildlife Acoustics Song Meter Mini Bat", d));
        assert!(!names_device("Wildlife Acoustics, Inc.", d));
        assert!(!names_device("Mini Bat", d));
    }
}
