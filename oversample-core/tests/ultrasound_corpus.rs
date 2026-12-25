//! Which recordings of the corpora have sound above hearing range, by
//! `UltrasoundCheck`: every one in bat-demo-sounds with a sample rate above
//! 48 kHz, and in the no-bat set (see `common`) all but those upsampled from
//! 48 kHz and those with only rounding noise up there. The app suggests HFR
//! only for recordings that have it, so a bat recording must not be missed.
//!
//! Run in release; a debug build takes many minutes:
//!
//! ```text
//! cargo test -p oversample-core --release --test ultrasound_corpus -- --ignored
//! ```

use std::path::{Path, PathBuf};

use oversample_core::audio::loader::load_audio;
use oversample_core::dsp::ultrasonic::{is_ultrasonic_rate, UltrasoundCheck};

mod common;

/// The recordings of the no-bat set without ultrasound: the first two were
/// upsampled, the other two have rounding noise only.
const WITHOUT: [&str; 4] = [
    "XC1048203 - Pallas's Squirrel",
    "XC1053609 - Cave Swiftlet",
    "XC1086259 - Common Scoter",
    "XC1100511 - Common Toad",
];

/// Names of the recordings in `dir` with a sample rate above 48 kHz: those
/// with sound above hearing range, and those without.
fn sort_folder(dir: &Path) -> (Vec<String>, Vec<String>) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e != "json"))
        .collect();
    files.sort();
    let (mut with, mut without) = (Vec::new(), Vec::new());
    for path in files {
        let Ok(audio) = load_audio(&std::fs::read(&path).unwrap()) else {
            continue;
        };
        if !is_ultrasonic_rate(audio.sample_rate) {
            continue;
        }
        let (bits, is_float) = (audio.metadata.bits_per_sample, audio.metadata.is_float);
        let mut check = UltrasoundCheck::new(audio.sample_rate, bits, is_float);
        check.push(&audio.samples);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if check.found() {
            &mut with
        } else {
            &mut without
        }
        .push(name);
    }
    (with, without)
}

#[test]
#[ignore = "reads the whole corpus; run in release"]
fn every_bat_recording_has_ultrasound() {
    let dir = common::bat_demo_sounds_dir();
    if !dir.is_dir() {
        eprintln!("SKIP: no {}", dir.display());
        return;
    }
    let (with, without) = sort_folder(&dir);
    assert_eq!(without, Vec::<String>::new());
    assert!(with.len() > 200, "only {} recordings", with.len());
}

#[test]
#[ignore = "reads the whole corpus; run in release"]
fn upsampled_recordings_have_none() {
    let dir = common::no_bat_sounds_dir();
    if !dir.is_dir() {
        eprintln!("SKIP: no {}", dir.display());
        return;
    }
    let (_, without) = sort_folder(&dir);
    let same = without.len() == WITHOUT.len()
        && without
            .iter()
            .zip(WITHOUT)
            .all(|(name, want)| name.starts_with(want));
    assert!(same, "without ultrasound: {without:#?}");
}
