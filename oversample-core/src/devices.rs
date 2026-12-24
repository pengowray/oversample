//! Recorders and microphones the app knows facts about: what bit depth they
//! record, at which sample rates, and how big they are.
//!
//! Data analysis compares what it measured in a file with what the named
//! recorder is known to write ("12-bit samples, as this recorder writes").
//! The Info tab shows a drawing of each one ([`crate::device_drawings`]).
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

/// Where the resolution of a device's converter is known from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdcSource {
    Maker,
    /// Its published firmware takes readings of this size; the maker's
    /// documents don't say.
    Firmware,
}

/// A device's analogue-to-digital converter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adc {
    pub bits: u8,
    pub source: AdcSource,
}

const fn stated(bits: u8) -> Option<Adc> {
    Some(Adc {
        bits,
        source: AdcSource::Maker,
    })
}

const fn from_firmware(bits: u8) -> Option<Adc> {
    Some(Adc {
        bits,
        source: AdcSource::Firmware,
    })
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
    /// The converter's resolution. `None` when neither the maker nor the
    /// firmware says; a file's own bit depth is not evidence of it.
    pub adc: Option<Adc>,
    /// The files it writes, in a few words: "16-bit WAV".
    pub files: &'static str,
    pub expect: Expect,
    /// Sample rates it can record at, in Hz. Empty when not known.
    pub rates: &'static [u32],
    /// Rates that few other devices use, so a file at one of them points to
    /// this device even when `rates` is not known in full.
    pub telltale_rates: &'static [u32],
    /// What the app's test recordings showed, in a sentence or two. Empty when
    /// there are none from this device.
    pub measured: &'static str,
    /// Maker's documents: label and address. The first one is shown in Data
    /// analysis. It must support an `adc` that the maker states.
    pub sources: &'static [(&'static str, &'static str)],
    /// Body size in millimetres: width, height and depth, standing as in its
    /// drawing.
    pub size_mm: Option<[f32; 3]>,
}

include!("devices_table.rs");

/// Texts that name a device only when they are the whole text, because longer
/// ones contain them by chance.
const WHOLE_NAMES: &[(&str, &str)] = &[("em3", "em3"), ("f3", "zoom-f3")];

pub(crate) fn reduce(text: &str) -> String {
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
    if let Some((_, id)) = WHOLE_NAMES.iter().find(|(name, _)| *name == text) {
        return by_id(id);
    }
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

    #[test]
    fn a_converter_stated_by_the_maker_has_a_source() {
        for d in DEVICES {
            let stated = d.adc.is_some_and(|a| a.source == AdcSource::Maker);
            assert!(!stated || !d.sources.is_empty(), "{} has no source", d.id);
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
            ("EM3", "em3"),
            ("F3", "zoom-f3"),
            ("SM Micro2", "sm-micro-2"),
            ("SoundDevice Mix 3", "mixpre-3-ii"),
        ];
        for (claim, id) in cases {
            assert_eq!(identify(claim).map(|d| d.id), Some(id), "{claim}");
        }
        assert_eq!(identify("iPhone 13"), None);
    }
}
