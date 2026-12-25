//! Characterization tests for audio decoding via
//! [`oversample_core::audio::loader::load_audio`].
//!
//! Part of the **Phase-0 refactor safety net** (1.0 foundation work). These pin
//! the *current* decode output so later refactors — notably unifying the native
//! Tauri decoder (`src-tauri/src/audio_decode.rs`) onto this shared one — cannot
//! silently change sample rate, channel mixing, or sample data.
//!
//! Two layers:
//!  - `corpus_decodes_with_invariants` — every fixture decodes and satisfies
//!    structural invariants (broad regression net).
//!  - `golden_snapshot_stable` — a deterministic subset is hashed and compared
//!    against a committed snapshot (catches subtle numeric drift).
//!
//! The golden snapshot is regenerable: delete
//! `tests/golden/decode_corpus.<os>.snapshot` or run with `UPDATE_GOLDEN=1`.
//! There is one snapshot per OS: lossy decodes differ in the last bit
//! between platforms (see `golden_snapshot_stable`).
//!
//! Fixtures come from the `bat-demo-sounds` repo, expected as a sibling of the
//! batchi checkout at `../batchi-extras/bat-demo-sounds`. If it is not present,
//! the tests SKIP (printing a notice) rather than fail.

use oversample_core::audio::loader::load_audio;
use std::path::{Path, PathBuf};

mod common;

/// The bat-demo-sounds `sounds/` directory (see `common`).
fn corpus_dir() -> PathBuf {
    common::bat_demo_sounds_dir()
}

/// Small synthetic fixtures (ffmpeg-generated) covering formats the demo corpus
/// lacks: FLAC, OGG (Vorbis), and M4A (AAC). Committed under `tests/fixtures`.
fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// FNV-1a over the raw little-endian bytes of the decoded samples.
fn fnv1a(samples: &[f32]) -> u64 {
    let mut h = common::Fnv::new();
    for s in samples {
        h.bytes(&s.to_le_bytes());
    }
    h.0
}

fn is_audio(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("wav" | "mp3" | "w4v" | "flac" | "ogg" | "m4a")
    )
}

fn read_audio_dir(dir: &Path) -> Vec<PathBuf> {
    match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| is_audio(p))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// All decodable fixtures (demo corpus + synthetic format fixtures), sorted by
/// file name, so that the order is the same wherever the two folders are.
fn audio_files() -> Vec<PathBuf> {
    let mut v = read_audio_dir(&corpus_dir());
    v.extend(read_audio_dir(&fixtures_dir()));
    v.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    v
}

#[test]
#[ignore = "exhaustive 312-fixture sweep (~6 min in debug); run with `--ignored` \
            or the nightly safety-net job. The fast golden-snapshot test is the routine net."]
fn corpus_decodes_with_invariants() {
    let files = audio_files();
    if files.is_empty() {
        eprintln!(
            "SKIP corpus_decodes_with_invariants: no fixtures at {:?} \
             (bat-demo-sounds repo not present at ../batchi-extras?)",
            corpus_dir()
        );
        return;
    }

    let mut failures: Vec<String> = Vec::new();
    let mut by_format: std::collections::BTreeMap<&'static str, usize> = Default::default();

    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{name}: read error: {e}"));
                continue;
            }
        };
        match load_audio(&bytes) {
            Ok(a) => {
                *by_format.entry(a.metadata.format.as_str()).or_insert(0) += 1;
                if a.sample_rate < 4_000 || a.sample_rate > 2_000_000 {
                    failures.push(format!("{name}: implausible sample_rate {}", a.sample_rate));
                }
                if a.channels == 0 || a.channels > 8 {
                    failures.push(format!("{name}: implausible channels {}", a.channels));
                }
                if a.samples.is_empty() {
                    failures.push(format!("{name}: decoded to zero samples"));
                }
                if a.samples.iter().any(|s| !s.is_finite()) {
                    failures.push(format!("{name}: non-finite sample(s)"));
                }
                // duration_secs is defined as mono_samples / sample_rate
                let expect = a.samples.len() as f64 / a.sample_rate.max(1) as f64;
                if (expect - a.duration_secs).abs() > 1e-6 * expect.max(1.0) {
                    failures.push(format!(
                        "{name}: duration_secs {} != samples/rate {expect}",
                        a.duration_secs
                    ));
                }
            }
            Err(e) => failures.push(format!("{name}: decode error: {e}")),
        }
    }

    eprintln!(
        "decoded {} fixtures across formats: {:?}",
        files.len(),
        by_format
    );
    assert!(
        failures.is_empty(),
        "decode invariant failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn golden_snapshot_stable() {
    let files = audio_files();
    // The snapshot has files of the demo corpus, so the synthetic fixtures
    // alone can't match it.
    if read_audio_dir(&corpus_dir()).is_empty() {
        eprintln!("SKIP golden_snapshot_stable: no demo sounds (bat-demo-sounds repo not present at ../batchi-extras?)");
        return;
    }

    // Deterministic subset: every non-wav fixture (rarer formats) plus the
    // first 12 wavs alphabetically. Stable as long as the submodule is.
    let mut wav_taken = 0;
    let mut lines: Vec<String> = Vec::new();
    for p in &files {
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "wav" {
            if wav_taken >= 12 {
                continue;
            }
            wav_taken += 1;
        }
        let bytes = std::fs::read(p).unwrap();
        let a = load_audio(&bytes).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        lines.push(format!(
            "{}|{}|{}|{}|{:016x}",
            p.file_name().unwrap().to_string_lossy(),
            a.sample_rate,
            a.channels,
            a.samples.len(),
            fnv1a(&a.samples)
        ));
    }
    lines.sort();
    let actual = lines.join("\n") + "\n";

    // One snapshot per OS. The MP3 and AAC decoders build their tables with
    // sin/cos/tan/powf, which come from the platform's math library (glibc,
    // the Windows CRT, ...) and can differ in the last bit, so lossy decodes
    // are not bit-identical across platforms. A missing snapshot is written.
    let snap = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "tests/golden/decode_corpus.{}.snapshot",
        std::env::consts::OS
    ));
    let regen = std::env::var_os("UPDATE_GOLDEN").is_some();
    if regen || !snap.exists() {
        std::fs::create_dir_all(snap.parent().unwrap()).unwrap();
        std::fs::write(&snap, &actual).unwrap();
        eprintln!(
            "WROTE golden snapshot ({} fixtures) -> {:?}",
            lines.len(),
            snap
        );
        return;
    }

    let expected = std::fs::read_to_string(&snap).unwrap();
    assert_eq!(
        actual, expected,
        "decode output drifted from golden snapshot.\n\
         If this change is intentional, regenerate with UPDATE_GOLDEN=1."
    );
}

/// Every corpus WAV and W4V file with a Wildlife Acoustics `wamd` chunk keeps the
/// chunk's fields in its metadata (header only, so this stays fast).
#[test]
fn wildlife_acoustics_metadata_is_read() {
    use oversample_core::audio::{loader::parse_w4v_header, wamd, wav};
    let files: Vec<PathBuf> = read_audio_dir(&corpus_dir())
        .into_iter()
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("wav") || e.eq_ignore_ascii_case("w4v"))
        })
        .collect();
    if files.is_empty() {
        eprintln!(
            "SKIP wildlife_acoustics_metadata_is_read: no corpus at {:?}",
            corpus_dir()
        );
        return;
    }
    let (mut chunks, mut shown) = (0, 0);
    for path in &files {
        let bytes = std::fs::read(path).unwrap();
        let Some(chunk) = wav::riff_chunks(&bytes, 12).find(|c| c.id == b"wamd") else {
            continue;
        };
        chunks += 1;
        let expected = wamd::parse_wamd_chunk(chunk.body);
        let got = match parse_w4v_header(&bytes) {
            Ok(h) => h.wamd,
            Err(_) => wav::parse_wav_header(&bytes).unwrap().details.wamd,
        };
        assert_eq!(got, expected, "{path:?}");
        if let Some(block) = got {
            shown += 1;
            assert!(
                block.fields.iter().all(|(k, v)| !k.is_empty()
                    && !v.is_empty()
                    && !v.chars().any(|c| c.is_control() && c != '\n')),
                "{path:?}: {:?}",
                block.fields
            );
        }
    }
    eprintln!("{chunks} corpus files have a wamd chunk; {shown} show a Wildlife Acoustics section");
    assert!(shown > 0);
}
