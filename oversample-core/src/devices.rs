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
        }
        (lo, hi)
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
    /// What the app's test library showed, in one sentence. Empty when the
    /// library has no files from this device.
    pub measured: &'static str,
    /// Maker's documents: label and address.
    pub sources: &'static [(&'static str, &'static str)],
    /// Body size in millimetres: width, height, depth.
    pub size_mm: Option<[f32; 3]>,
    /// Solids to draw. Empty when the app has no drawing.
    pub shape: &'static [Part],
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

pub fn by_id(id: &str) -> Option<&'static KnownDevice> {
    DEVICES.iter().find(|d| d.id == id)
}

/// Devices whose files are known to look like `expect`.
pub fn with_expectation(expect: Expect) -> impl Iterator<Item = &'static KnownDevice> {
    DEVICES.iter().filter(move |d| d.expect == expect)
}

/// Devices that record at exactly `rate`, when at most three do: a rate
/// that few devices use says something about where a file came from.
pub fn with_unusual_rate(rate: u32) -> Vec<&'static KnownDevice> {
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

    /// The first part is the body at `size_mm`, and no part's centre is
    /// further from the body's centre than twice the body's largest side.
    #[test]
    fn shapes_start_with_the_body_and_stay_near_it() {
        for d in DEVICES.iter().filter(|d| !d.shape.is_empty()) {
            let size = d
                .size_mm
                .unwrap_or_else(|| panic!("{} has a shape but no size", d.id));
            let (lo, hi) = d.shape[0].bounds();
            for i in 0..3 {
                assert!(
                    (hi[i] - lo[i] - size[i]).abs() < 0.01 && (hi[i] + lo[i]).abs() < 0.01,
                    "{}: the first part is not a body of {size:?} at the centre",
                    d.id
                );
            }
            let limit = 2.0 * size.iter().cloned().fold(0.0, f32::max);
            for (n, part) in d.shape.iter().enumerate() {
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
        ];
        for (claim, id) in cases {
            assert_eq!(identify(claim).map(|d| d.id), Some(id), "{claim}");
        }
        assert_eq!(identify("iPhone 13"), None);
    }
}
