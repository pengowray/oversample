//! Runs the real models on real recordings. Skipped unless these are set:
//!
//! - `BIRDNET_MODELS_DIR`: a folder with `birdnet-v2.4-embeddings-fp32.onnx`,
//!   `labels.txt`, `fp32/BattyBirdNET-{EU,UK}-256kHz_fp32.onnx` and
//!   `labels/BattyBirdNET-{EU,UK}-256kHz_Labels.txt`.
//! - `BIRDNET_SOUNDS_DIR`: the folder holding `no-bat-sounds/sounds` and
//!   `bat-demo-sounds/sounds` (the batchi-extras checkout). Defaults to
//!   `../../batchi-extras` from this crate.
//!
//! - `BIRDNET_V3_MODEL`: `BirdNET+_V3.0_Global_12K_FP16_pruned.onnx` from
//!   Zenodo record 24362980, for the BirdNET+ V3.0 test. Its labels are the
//!   app's trimmed copy in `research/birdnet-v3-bench`.
//!
//! Debug builds of tract are very slow; run with
//! `BIRDNET_MODELS_DIR=... cargo test -p birdnet-worker --release --test real_models`.

use birdnet_worker::session::{Attached, Session};
use oversample_ipc::classifier::{
    FromWorker, Method, ModelPart, Score, ToWorker, EMBEDDING_LEN, PERCH_CLASSES,
    PERCH_EMBEDDING_LEN, V3_BANDS_HZ, V3_CLASSES, V3_EMBEDDING_LEN, V3_STEPS, WindowFilter,
};
use std::path::{Path, PathBuf};

fn models_dir() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("BIRDNET_MODELS_DIR")?);
    d.is_dir().then_some(d)
}

fn sounds_dir() -> PathBuf {
    std::env::var_os("BIRDNET_SOUNDS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../batchi-extras"))
}

fn labels(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| l.split('_').next().unwrap_or(l).to_string())
        .collect()
}

/// Load a recording's mono mix, at most `max_s` seconds of it.
fn load(path: &Path, max_s: f64) -> (Vec<f32>, u32) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let audio = oversample_core::audio::loader::load_audio(&bytes).unwrap();
    let n = ((max_s * audio.sample_rate as f64) as usize).min(audio.samples.len());
    (audio.samples[..n].to_vec(), audio.sample_rate)
}

struct Out {
    windows: Vec<(f64, f64, Vec<Score>)>,
    embeddings: Vec<f32>,
    rescored: Option<Vec<Vec<Score>>>,
    errors: Vec<String>,
}

fn send(s: &mut Session, msg: ToWorker, att: Attached, out: &mut Out) {
    let mut sink = |m: FromWorker, emb: Option<&[f32]>| match m {
        FromWorker::Window {
            start_s,
            end_s,
            top,
            ..
        } => {
            out.windows.push((start_s, end_s, top));
            out.embeddings.extend_from_slice(emb.unwrap());
        }
        FromWorker::Rescored { top, .. } => out.rescored = Some(top),
        FromWorker::Error { error, .. } => out.errors.push(error.to_string()),
        _ => {}
    };
    s.handle(msg, att, &mut sink, &|| 0.0);
}

fn load_model(s: &mut Session, head: bool, path: &Path) {
    let part = if head {
        ModelPart::BatHead
    } else {
        ModelPart::Backbone
    };
    load_part(s, part, path);
}

fn load_part(s: &mut Session, part: ModelPart, path: &Path) {
    let bytes = std::fs::read(path).unwrap();
    let key = path.display().to_string();
    let msg = ToWorker::Load { key, part };
    let mut out = new_out();
    send(
        s,
        msg,
        Attached {
            bytes: Some(bytes),
            ..Default::default()
        },
        &mut out,
    );
    assert!(out.errors.is_empty(), "{:?}", out.errors);
}

fn new_out() -> Out {
    Out {
        windows: Vec::new(),
        embeddings: Vec::new(),
        rescored: None,
        errors: Vec::new(),
    }
}

/// Run a whole recording through the session in 1 s pieces.
fn analyse(s: &mut Session, method: Method, samples: &[f32], rate: u32) -> Out {
    analyse_pass(s, method, samples, rate, Vec::new())
}

/// One pass of a run (`refine_passes`) over a whole recording, in 1 s pieces.
fn analyse_pass(
    s: &mut Session,
    method: Method,
    samples: &[f32],
    rate: u32,
    offsets: Vec<u32>,
) -> Out {
    analyse_filtered(s, method, samples, rate, offsets, None)
}

/// [`analyse_pass`] scoring only the windows `filter` keeps.
fn analyse_filtered(
    s: &mut Session,
    method: Method,
    samples: &[f32],
    rate: u32,
    offsets: Vec<u32>,
    filter: Option<WindowFilter>,
) -> Out {
    let mut out = new_out();
    send(
        s,
        ToWorker::Start {
            run: 1,
            method,
            source_rate: rate,
            offsets,
            boxes: false,
            boxes_only: false,
            filter,
            skip: Vec::new(),
        },
        Attached::default(),
        &mut out,
    );
    for (seq, piece) in samples.chunks(rate as usize).enumerate() {
        send(
            s,
            ToWorker::Chunk {
                run: 1,
                seq: seq as u32,
            },
            Attached {
                samples: Some(piece.to_vec()),
                ..Default::default()
            },
            &mut out,
        );
    }
    send(
        s,
        ToWorker::Finish { run: 1 },
        Attached::default(),
        &mut out,
    );
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    out
}

/// The class with the highest confidence in any window.
fn best(windows: &[(f64, f64, Vec<Score>)]) -> Score {
    windows
        .iter()
        .filter_map(|w| w.2.first().copied())
        .max_by(|a, b| a.confidence.total_cmp(&b.confidence))
        .unwrap()
}

#[test]
fn birdnet_finds_pauraque() {
    let Some(models) = models_dir() else {
        eprintln!("BIRDNET_MODELS_DIR not set; skipped");
        return;
    };
    let names = labels(&models.join("labels.txt"));
    let mut s = Session::new();
    load_model(
        &mut s,
        false,
        &models.join("birdnet-v2.4-embeddings-fp32.onnx"),
    );
    let (samples, rate) = load(
        &sounds_dir()
            .join("no-bat-sounds/sounds/XC1083752 - Pauraque - Nyctidromus albicollis.wav"),
        30.0,
    );
    let out = analyse(&mut s, Method::BirdNet, &samples, rate);
    assert_eq!(out.embeddings.len(), out.windows.len() * EMBEDDING_LEN);
    let top = best(&out.windows);
    eprintln!(
        "{} windows at {rate} Hz; best {} {:.3}",
        out.windows.len(),
        names[top.class as usize],
        top.confidence
    );
    assert_eq!(names[top.class as usize], "Nyctidromus albicollis");
    assert!(top.confidence > 0.9);
}

/// A run with a 1 s step on the Gentoo Penguin recording: its first pass
/// gives exactly what a run without a step gives, and the second fills in the
/// starts between, 3 times as many windows in all, each scored as if the
/// whole run had gone front to back.
#[test]
fn birdnet_step_1s_on_gentoo_penguin() {
    use oversample_ipc::classifier::refine_passes;
    let Some(models) = models_dir() else {
        eprintln!("BIRDNET_MODELS_DIR not set; skipped");
        return;
    };
    let names = labels(&models.join("labels.txt"));
    let mut s = Session::new();
    load_model(
        &mut s,
        false,
        &models.join("birdnet-v2.4-embeddings-fp32.onnx"),
    );
    let (samples, rate) = load(
        &sounds_dir()
            .join("bat-demo-sounds/sounds/XC540767 - Gentoo Penguin - Pygoscelis papua.mp3"),
        18.0,
    );
    let duration = samples.len() as f64 / rate as f64;
    let plain = analyse(&mut s, Method::BirdNet, &samples, rate);
    let method = Method::BirdNet;
    let passes = refine_passes(
        method.window_samples() as u32,
        method.step_samples(1.0).unwrap(),
    );
    assert_eq!(passes.len(), 2);
    let coarse = analyse_pass(&mut s, method, &samples, rate, passes[0].offsets.clone());
    let fine = analyse_pass(&mut s, method, &samples, rate, passes[1].offsets.clone());
    // Step 3 s: the same windows and scores as before.
    assert_eq!(coarse.windows, plain.windows);
    assert_eq!(coarse.embeddings, plain.embeddings);
    let mut all: Vec<(f64, f64, Vec<Score>)> = coarse.windows.clone();
    all.extend(fine.windows.iter().cloned());
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    eprintln!(
        "{duration:.2} s at {rate} Hz: {} windows end to end, {} with a 1 s step",
        plain.windows.len(),
        all.len()
    );
    // Starts every 1 s, no start twice, every window inside the recording.
    for (k, w) in all.iter().enumerate() {
        assert_eq!(w.0, k as f64);
        assert!(w.1 <= duration + 1e-9);
    }
    assert_eq!(all.len(), 3 * plain.windows.len() - 2);
    for w in &all {
        let top = w.2[0];
        eprintln!(
            "{:>4.1} to {:>4.1} s: {} {:.3}",
            w.0, w.1, names[top.class as usize], top.confidence
        );
    }
    // Every window hears penguins, as the 3 s ones do.
    let penguin = all
        .iter()
        .filter(|w| names[w.2[0].class as usize] == "Pygoscelis papua")
        .count();
    assert!(penguin * 10 >= all.len() * 8, "{penguin} of {}", all.len());
}

/// `PERCH_MODELS_DIR`: a folder with `perch_v2_embed.tract.onnx`,
/// `perch_v2_head.int8.bin` and `labels.csv` (huggingface.co/pengowray/perch-v2-tract
/// and cgeorgiaw/Perch `assets/labels.csv`).
fn perch_dir() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("PERCH_MODELS_DIR")?);
    d.is_dir().then_some(d)
}

/// Perch through the worker's own resampling and windowing names a bird and a
/// katydid that it named in `research/perch.md`'s tests (at 0.86 and 0.88 there).
#[test]
fn perch_finds_pauraque_and_a_katydid() {
    let Some(models) = perch_dir() else {
        eprintln!("PERCH_MODELS_DIR not set; skipped");
        return;
    };
    // labels.csv: a header line, then one name per class.
    let names: Vec<String> = std::fs::read_to_string(models.join("labels.csv"))
        .unwrap()
        .lines()
        .skip(1)
        .map(str::to_string)
        .collect();
    assert_eq!(names.len(), PERCH_CLASSES);
    let mut s = Session::new();
    load_part(
        &mut s,
        ModelPart::PerchEmbedding,
        &models.join("perch_v2_embed.tract.onnx"),
    );
    load_part(
        &mut s,
        ModelPart::PerchClassifier,
        &models.join("perch_v2_head.int8.bin"),
    );
    for (file, species) in [
        (
            "XC1083752 - Pauraque - Nyctidromus albicollis.wav",
            "Nyctidromus albicollis",
        ),
        ("XC875004 -  - Mecopoda elongata.wav", "Mecopoda elongata"),
    ] {
        let (samples, rate) = load(&sounds_dir().join("no-bat-sounds/sounds").join(file), 30.0);
        let t = std::time::Instant::now();
        let out = analyse(&mut s, Method::Perch, &samples, rate);
        assert_eq!(
            out.embeddings.len(),
            out.windows.len() * PERCH_EMBEDDING_LEN
        );
        assert_eq!(out.windows[0].1, 5.0);
        for w in &out.windows {
            let total: f32 = w.2.iter().map(|s| s.confidence).sum();
            assert!(total <= 1.0001, "softmax shares add up to {total}");
        }
        let top = best(&out.windows);
        eprintln!(
            "{file}: {} windows at {rate} Hz in {:.1} s; best {} {:.3}",
            out.windows.len(),
            t.elapsed().as_secs_f64(),
            names[top.class as usize],
            top.confidence
        );
        assert_eq!(names[top.class as usize], species);
        assert!(top.confidence > 0.6);
    }
}

#[test]
fn bats_eu_finds_common_pipistrelle_and_rescore_matches_uk_run() {
    let Some(models) = models_dir() else {
        eprintln!("BIRDNET_MODELS_DIR not set; skipped");
        return;
    };
    let eu = labels(&models.join("labels/BattyBirdNET-EU-256kHz_Labels.txt"));
    let mut s = Session::new();
    load_model(
        &mut s,
        false,
        &models.join("birdnet-v2.4-embeddings-fp32.onnx"),
    );
    load_model(
        &mut s,
        true,
        &models.join("fp32/BattyBirdNET-EU-256kHz_fp32.onnx"),
    );
    let (samples, rate) = load(
        &sounds_dir().join(
            "bat-demo-sounds/sounds/XC1062064 - Common Pipistrelle - Pipistrellus pipistrellus.wav",
        ),
        6.0,
    );
    let out = analyse(&mut s, Method::Bats, &samples, rate);
    let top = best(&out.windows);
    eprintln!(
        "{} windows at {rate} Hz; best {} {:.3}",
        out.windows.len(),
        eu[top.class as usize],
        top.confidence
    );
    assert_eq!(eu[top.class as usize], "Pipistrellus pipistrellus");

    // Scoring stored embeddings with the UK head gives what a fresh UK run
    // gives, on a recording long enough for many windows.
    let (samples, rate) = load(
        &sounds_dir().join(
            "bat-demo-sounds/sounds/XC1060750 - Soprano Pipistrelle - Pipistrellus pygmaeus.wav",
        ),
        12.0,
    );
    let out = analyse(&mut s, Method::Bats, &samples, rate);
    let top = best(&out.windows);
    eprintln!(
        "{} windows at {rate} Hz; best {} {:.3}",
        out.windows.len(),
        eu[top.class as usize],
        top.confidence
    );
    assert!(out.windows.len() > 10);
    load_model(
        &mut s,
        true,
        &models.join("fp32/BattyBirdNET-UK-256kHz_fp32.onnx"),
    );
    let mut re = new_out();
    send(
        &mut s,
        ToWorker::Rescore {
            run: 2,
            windows: out.windows.len() as u32,
        },
        Attached {
            embedding: Some(out.embeddings.clone()),
            ..Default::default()
        },
        &mut re,
    );
    assert!(re.errors.is_empty(), "{:?}", re.errors);
    let rescored = re.rescored.unwrap();
    let fresh = analyse(&mut s, Method::Bats, &samples, rate);
    assert_eq!(rescored.len(), fresh.windows.len());
    for (a, b) in rescored.iter().zip(&fresh.windows) {
        assert_eq!(a, &b.2);
    }
}

#[test]
fn bats_refuse_low_sample_rate() {
    let mut s = Session::new();
    let mut out = new_out();
    send(
        &mut s,
        ToWorker::Start {
            run: 1,
            method: Method::Bats,
            source_rate: 48_000,
            offsets: Vec::new(),
            boxes: false,
            boxes_only: false,
            filter: None,
            skip: Vec::new(),
        },
        Attached::default(),
        &mut out,
    );
    assert_eq!(
        out.errors,
        vec!["Bat analysis needs a sample rate of at least 96 kHz. This file is 48 kHz."]
    );
}

/// Every regional head in the catalog that is in `BIRDNET_MODELS_DIR` gives one
/// output per line of its label file.
#[test]
fn heads_match_their_labels() {
    use birdnet_worker::engine::Head;
    use oversample_ipc::classifier::{catalog, BatRegion};
    let Some(models) = models_dir() else {
        eprintln!("BIRDNET_MODELS_DIR not set; skipped");
        return;
    };
    let mut checked = 0;
    for r in BatRegion::ALL {
        let head = models.join("fp32").join(catalog::bat_head(r).id);
        let lab = models.join("labels").join(catalog::bat_labels(r).id);
        if !head.exists() || !lab.exists() {
            eprintln!("{r:?}: not in BIRDNET_MODELS_DIR; skipped");
            continue;
        }
        let h = Head::load(&std::fs::read(&head).unwrap()).unwrap();
        let n = h.run(&[0.0; EMBEDDING_LEN]).unwrap().len();
        let names = labels(&lab);
        assert_eq!(n, names.len(), "{r:?}");
        checked += 1;
    }
    eprintln!("{checked} heads checked");
}

/// "All regions": the 11 heads loaded as one give each species the highest
/// confidence any single head gives it. Scored on made-up embeddings, so it
/// needs the heads and label lists but not the backbone.
#[test]
fn all_regions_take_each_species_highest_score() {
    use oversample_ipc::classifier::{catalog, merge_bat_labels, BatHeadPart, BatRegion, TOP_K};
    let Some(models) = models_dir() else {
        eprintln!("BIRDNET_MODELS_DIR not set; skipped");
        return;
    };
    let head_path = |r| models.join("fp32").join(catalog::bat_head(r).id);
    let label_path = |r| models.join("labels").join(catalog::bat_labels(r).id);
    if BatRegion::ALL
        .iter()
        .any(|&r| !head_path(r).exists() || !label_path(r).exists())
    {
        eprintln!("not every region is in BIRDNET_MODELS_DIR; skipped");
        return;
    }
    let texts: Vec<String> = BatRegion::ALL
        .iter()
        .map(|&r| std::fs::read_to_string(label_path(r)).unwrap())
        .collect();
    let merged = merge_bat_labels(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    eprintln!(
        "{} merged classes, {} of them species",
        merged.lines.len(),
        merged.species
    );

    // Embeddings like the backbone's: most values 0, the rest positive.
    let windows = 40usize;
    let mut seed = 0x2545_f491_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let emb: Vec<f32> = (0..windows * EMBEDDING_LEN)
        .map(|_| (next() * 4.0 - 2.5).max(0.0))
        .collect();
    let rescore = |s: &mut Session| {
        let mut out = new_out();
        send(
            s,
            ToWorker::Rescore {
                run: 1,
                windows: windows as u32,
            },
            Attached {
                embedding: Some(emb.clone()),
                ..Default::default()
            },
            &mut out,
        );
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        out.rescored.unwrap()
    };

    // Each head on its own: the best confidence per merged species.
    let mut best = vec![vec![0f32; merged.species]; windows];
    for (r, map) in BatRegion::ALL.iter().zip(&merged.maps) {
        let mut s = Session::new();
        load_model(&mut s, true, &head_path(*r));
        for (w, top) in rescore(&mut s).iter().enumerate() {
            for score in top {
                let class = map[score.class as usize] as usize;
                if class < merged.species {
                    best[w][class] = best[w][class].max(score.confidence);
                }
            }
        }
    }

    let mut bytes = Vec::new();
    let mut heads = Vec::new();
    for (r, map) in BatRegion::ALL.iter().zip(&merged.maps) {
        let file = std::fs::read(head_path(*r)).unwrap();
        heads.push(BatHeadPart {
            len: file.len() as u32,
            classes: map.clone(),
        });
        bytes.extend(file);
    }
    let (all_bytes, all_heads) = (bytes.clone(), heads.clone());
    let mut s = Session::new();
    let mut out = new_out();
    send(
        &mut s,
        ToWorker::LoadBatHeads {
            key: "all".into(),
            heads,
            species: merged.species as u16,
            classes: merged.lines.len() as u16,
        },
        Attached {
            bytes: Some(bytes),
            ..Default::default()
        },
        &mut out,
    );
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let all = rescore(&mut s);
    assert_eq!(all.len(), windows);
    let mut species_on_top = 0;
    for (w, top) in all.iter().enumerate() {
        assert_eq!(top.len(), TOP_K);
        assert!(top.windows(2).all(|p| p[0].confidence >= p[1].confidence));
        species_on_top += usize::from((top[0].class as usize) < merged.species);
        for score in top {
            let class = score.class as usize;
            // A head's own top 10 can leave a species out, so only a species
            // some head listed can be compared exactly.
            if class < merged.species && best[w][class] > 0.0 {
                assert!(
                    (score.confidence - best[w][class]).abs() < 1e-5,
                    "window {w}, {}: {} merged, {} best single",
                    merged.lines[class],
                    score.confidence,
                    best[w][class]
                );
            }
        }
        // The best species of any single head is the best merged species.
        let single = best[w].iter().copied().fold(0f32, f32::max);
        let merged_best = top
            .iter()
            .filter(|s| (s.class as usize) < merged.species)
            .map(|s| s.confidence)
            .fold(0f32, f32::max);
        assert!((single - merged_best).abs() < 1e-5, "window {w}");
    }
    eprintln!("a species is the top class in {species_on_top} of {windows} windows");
    // "noise" and the like still get a score: one head has no such class,
    // and it must not set them all to 0. They seldom reach a top 10, so read
    // every merged logit.
    let merged_heads = birdnet_worker::engine::MergedHeads::load(
        &all_bytes,
        &all_heads,
        merged.species,
        merged.lines.len(),
    )
    .unwrap();
    let logits = merged_heads.run(&emb[..EMBEDDING_LEN]).unwrap();
    assert_eq!(logits.len(), merged.lines.len());
    let scored = logits[merged.species..]
        .iter()
        .filter(|l| l.is_finite())
        .count();
    eprintln!(
        "{scored} of {} non-species classes have a score",
        merged.lines.len() - merged.species
    );
    assert_eq!(scored, merged.lines.len() - merged.species);
}

/// The live view's `Live` request on the 3 s ending at a window's end gives the
/// same top class and nearly the same score as the run's window, so the live
/// view and the classifier agree. Also prints the time per reading.
#[test]
fn live_matches_the_run() {
    let Some(models) = models_dir() else {
        eprintln!("BIRDNET_MODELS_DIR not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_model(
        &mut s,
        false,
        &models.join("birdnet-v2.4-embeddings-fp32.onnx"),
    );
    let (samples, rate) = load(
        &sounds_dir()
            .join("no-bat-sounds/sounds/XC1083752 - Pauraque - Nyctidromus albicollis.wav"),
        30.0,
    );
    let out = analyse(&mut s, Method::BirdNet, &samples, rate);
    for (k, (start, end, top)) in out.windows.iter().enumerate().take(4) {
        let a = (start * rate as f64) as usize;
        let b = ((end * rate as f64) as usize).min(samples.len());
        if b - a < 3 * rate as usize {
            continue;
        }
        let mut live: Option<Vec<f32>> = None;
        let mut sink = |m: FromWorker, emb: Option<&[f32]>| {
            if let FromWorker::Live { .. } = m {
                live = emb.map(<[f32]>::to_vec);
            }
        };
        let t = std::time::Instant::now();
        s.handle(
            ToWorker::Live {
                req: k as u32,
                source_rate: rate,
                at: None,
            },
            Attached {
                samples: Some(samples[a..b].to_vec()),
                ..Default::default()
            },
            &mut sink,
            &|| 0.0,
        );
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let live = live.expect("a Live answer");
        let scores = &live[EMBEDDING_LEN..];
        let (best, score) = scores
            .iter()
            .enumerate()
            .max_by(|x, y| x.1.total_cmp(y.1))
            .unwrap();
        eprintln!(
            "window {k}: run {} {:.3}, live {best} {score:.3}, {ms:.0} ms",
            top[0].class, top[0].confidence
        );
        assert_eq!(best, top[0].class as usize);
        assert!((score - top[0].confidence).abs() < 0.05);
    }
}

/// The live view's reading of a file window (`Live` with `at`, on a cut made
/// by `live_cut`) is the run's window with the same start: the same top 10
/// classes and confidences and the same embedding, to float rounding. For
/// the windows end to end and those a 1 s step adds between them.
fn kept_reading_matches(s: &mut Session, method: Method, samples: &[f32], rate: u32) -> usize {
    use oversample_ipc::classifier::{live_cut, refine_passes};
    let win = method.window_samples() as u32;
    let mut run = new_out();
    for pass in refine_passes(win, method.step_samples(1.0).unwrap()) {
        let out = analyse_pass(s, method, samples, rate, pass.offsets);
        run.windows.extend(out.windows);
        run.embeddings.extend(out.embeddings);
    }
    let len = method.embedding_len();
    let mut checked = 0;
    for (k, (start, end, top)) in run.windows.iter().enumerate() {
        if end - start < method.window_secs() - 1e-9 {
            continue;
        }
        let cut = live_cut(method, rate, *start, samples.len() as u64).expect("inside");
        assert_eq!(cut.start_s, *start);
        let from = cut.from as usize;
        let mut live = None;
        let mut sink = |m: FromWorker, emb: Option<&[f32]>| {
            if let FromWorker::Live { top, .. } = m {
                live = Some((top, emb.unwrap().to_vec()));
            }
        };
        s.handle(
            ToWorker::Live {
                req: k as u32,
                source_rate: rate,
                at: Some(cut.skip),
            },
            Attached {
                samples: Some(samples[from..from + cut.len as usize].to_vec()),
                ..Default::default()
            },
            &mut sink,
            &|| 0.0,
        );
        let (live_top, payload) = live.expect("a Live answer");
        let run_emb = &run.embeddings[k * len..(k + 1) * len];
        let emb_diff = payload[..len]
            .iter()
            .zip(run_emb)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        let conf_diff = live_top
            .iter()
            .zip(top)
            .map(|(a, b)| (a.confidence - b.confidence).abs())
            .fold(0.0f32, f32::max);
        eprintln!(
            "{method:?} {start:>5.2} s: top {} {:.4}, largest difference: embedding {emb_diff:.1e}, confidence {conf_diff:.1e}",
            top[0].class, top[0].confidence
        );
        let classes = |t: &[Score]| t.iter().map(|s| s.class).collect::<Vec<_>>();
        assert_eq!(classes(&live_top), classes(top), "{method:?} at {start} s");
        assert!(conf_diff < 1e-4, "{method:?} at {start} s: {conf_diff}");
        assert!(emb_diff < 1e-3, "{method:?} at {start} s: {emb_diff}");
        // The full scores sent with it agree with the top 10.
        for t in &live_top {
            assert!((payload[len + t.class as usize] - t.confidence).abs() < 1e-6);
        }
        checked += 1;
    }
    checked
}

#[test]
fn birdnet_kept_reading_is_the_run_window() {
    let Some(models) = models_dir() else {
        eprintln!("BIRDNET_MODELS_DIR not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_model(
        &mut s,
        false,
        &models.join("birdnet-v2.4-embeddings-fp32.onnx"),
    );
    let (samples, rate) = load(
        &sounds_dir()
            .join("no-bat-sounds/sounds/XC1083752 - Pauraque - Nyctidromus albicollis.wav"),
        12.0,
    );
    let checked = kept_reading_matches(&mut s, Method::BirdNet, &samples, rate);
    eprintln!("{checked} windows at {rate} Hz");
    assert!(checked >= 8);
}

#[test]
fn perch_kept_reading_is_the_run_window() {
    let Some(models) = perch_dir() else {
        eprintln!("PERCH_MODELS_DIR not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_part(
        &mut s,
        ModelPart::PerchEmbedding,
        &models.join("perch_v2_embed.tract.onnx"),
    );
    load_part(
        &mut s,
        ModelPart::PerchClassifier,
        &models.join("perch_v2_head.int8.bin"),
    );
    let (samples, rate) = load(
        &sounds_dir()
            .join("bat-demo-sounds/sounds/XC540767 - Gentoo Penguin - Pygoscelis papua.mp3"),
        9.0,
    );
    let checked = kept_reading_matches(&mut s, Method::Perch, &samples, rate);
    eprintln!("{checked} windows at {rate} Hz");
    assert!(checked >= 4);
}

/// Perch's `Live` request on the 5 s of a run's window gives the same top
/// class and nearly the same softmax share as the run, and the same embedding.
/// Also prints the time per reading.
#[test]
fn perch_live_matches_the_run() {
    let Some(models) = perch_dir() else {
        eprintln!("PERCH_MODELS_DIR not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_part(
        &mut s,
        ModelPart::PerchEmbedding,
        &models.join("perch_v2_embed.tract.onnx"),
    );
    load_part(
        &mut s,
        ModelPart::PerchClassifier,
        &models.join("perch_v2_head.int8.bin"),
    );
    let (samples, rate) = load(
        &sounds_dir()
            .join("no-bat-sounds/sounds/XC1083752 - Pauraque - Nyctidromus albicollis.wav"),
        30.0,
    );
    let out = analyse(&mut s, Method::Perch, &samples, rate);
    let mut checked = 0;
    for (k, (start, end, top)) in out.windows.iter().enumerate().take(4) {
        let a = (start * rate as f64) as usize;
        let b = ((end * rate as f64) as usize).min(samples.len());
        if b - a < 5 * rate as usize {
            continue;
        }
        let mut live: Option<Vec<f32>> = None;
        let mut sink = |m: FromWorker, emb: Option<&[f32]>| {
            if let FromWorker::Live { .. } = m {
                live = emb.map(<[f32]>::to_vec);
            }
        };
        let t = std::time::Instant::now();
        s.handle(
            ToWorker::Live {
                req: k as u32,
                source_rate: rate,
                at: None,
            },
            Attached {
                samples: Some(samples[a..b].to_vec()),
                ..Default::default()
            },
            &mut sink,
            &|| 0.0,
        );
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let live = live.expect("a Live answer");
        assert_eq!(live.len(), PERCH_EMBEDDING_LEN + PERCH_CLASSES);
        let (embedding, scores) = live.split_at(PERCH_EMBEDDING_LEN);
        let total: f32 = scores.iter().sum();
        assert!(
            (total - 1.0).abs() < 1e-3,
            "softmax shares add up to {total}"
        );
        let (best, score) = scores
            .iter()
            .enumerate()
            .max_by(|x, y| x.1.total_cmp(y.1))
            .unwrap();
        let run_emb = &out.embeddings[k * PERCH_EMBEDDING_LEN..(k + 1) * PERCH_EMBEDDING_LEN];
        let dot: f32 = embedding.iter().zip(run_emb).map(|(x, y)| x * y).sum();
        let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let cos = dot / (norm(embedding) * norm(run_emb));
        eprintln!(
            "window {k}: run {} {:.3}, live {best} {score:.3}, embedding cosine {cos:.5}, {ms:.0} ms",
            top[0].class, top[0].confidence
        );
        assert_eq!(best, top[0].class as usize);
        assert!((score - top[0].confidence).abs() < 0.05);
        assert!(cos > 0.99);
        checked += 1;
    }
    assert!(checked > 0, "no whole 5 s window to check");
}

/// BirdNET+ V3.0 (the official pruned float16 file, patched to float32 as it
/// loads) names the Gentoo Penguin in each of the 6 windows that
/// `research/birdnet-v3-bench/results/ref-pruned.txt` lists for onnxruntime,
/// at about the same confidence (the reference used Python's decoder and
/// resampler, so the scores differ a little). The confidences are the model's
/// own: a second sigmoid would turn 0.90 into 0.71. Windows of digital silence
/// get no scores and an embedding of zeros.
#[test]
fn birdnet_v3_finds_gentoo_penguin_and_skips_digital_silence() {
    let Some(model) = std::env::var_os("BIRDNET_V3_MODEL").map(PathBuf::from) else {
        eprintln!("BIRDNET_V3_MODEL not set; skipped");
        return;
    };
    let names: Vec<String> = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../research/birdnet-v3-bench/birdnet-v3-labels.tsv"),
    )
    .unwrap()
    .lines()
    .map(|l| l.split('\t').nth(1).unwrap().to_string())
    .collect();
    assert_eq!(names.len(), V3_CLASSES);
    let mut s = Session::new();
    let t = std::time::Instant::now();
    load_part(&mut s, ModelPart::BirdNetV3, &model);
    eprintln!("loaded in {:.1} s", t.elapsed().as_secs_f64());
    let (mut samples, rate) = load(
        &sounds_dir()
            .join("bat-demo-sounds/sounds/XC540767 - Gentoo Penguin - Pygoscelis papua.mp3"),
        18.0,
    );
    // 9 s of digital silence after the 6 windows of the recording.
    samples.resize(samples.len() + 9 * rate as usize, 0.0);
    let t = std::time::Instant::now();
    let out = analyse(&mut s, Method::BirdNetV3, &samples, rate);
    eprintln!(
        "{} windows at {rate} Hz in {:.1} s",
        out.windows.len(),
        t.elapsed().as_secs_f64()
    );
    assert_eq!(out.windows.len(), 9);
    assert_eq!(out.embeddings.len(), 9 * V3_EMBEDDING_LEN);
    assert_eq!(out.windows[0].1, 3.0);
    // onnxruntime, ref-pruned.txt windows 0 to 5.
    let reference = [0.725, 0.871, 0.902, 0.772, 0.461, 0.869];
    for (i, (w, want)) in out.windows.iter().zip(reference).enumerate() {
        let top = w.2[0];
        eprintln!(
            "window {i}: {} {:.3} (reference {want:.3})",
            names[top.class as usize], top.confidence
        );
        assert_eq!(names[top.class as usize], "Pygoscelis papua");
        assert!(
            (top.confidence - want).abs() < 0.15,
            "window {i}: {:.3}, reference {want:.3}",
            top.confidence
        );
        assert!(w.2.windows(2).all(|p| p[0].confidence >= p[1].confidence));
    }
    // Window 6 starts where the silence does; the resampler's filter may
    // leave the recording's last echo in its first samples.
    if let Some(top) = out.windows[6].2.first() {
        eprintln!(
            "window 6 (starts at the silence): {} {:.3}",
            names[top.class as usize], top.confidence
        );
    }
    for i in 7..9 {
        assert!(out.windows[i].2.is_empty(), "window {i} was scored");
        let e = &out.embeddings[i * V3_EMBEDDING_LEN..(i + 1) * V3_EMBEDDING_LEN];
        assert!(e.iter().all(|&v| v == 0.0));
    }
    assert!(out.embeddings[..V3_EMBEDDING_LEN].iter().any(|&v| v != 0.0));
}

fn v3_model() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("BIRDNET_V3_MODEL")?);
    p.is_file().then_some(p)
}

/// A pass scoring only the windows that overlap some spans, then one
/// scoring only the others, give the windows of the pass without a filter
/// between them, each once, with the same scores and embeddings: for the
/// windows end to end (with the zero-padded last one) and for the 1.5 s
/// grid's.
#[test]
fn birdnet_v3_filtered_passes_add_up_to_the_whole_pass() {
    let Some(model) = v3_model() else {
        eprintln!("BIRDNET_V3_MODEL not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_part(&mut s, ModelPart::BirdNetV3, &model);
    let (samples, rate) = load(
        &sounds_dir()
            .join("bat-demo-sounds/sounds/XC540767 - Gentoo Penguin - Pygoscelis papua.mp3"),
        13.5,
    );
    let spans = vec![(4.0, 4.2), (9.0, 13.4)];
    for offsets in [vec![0], vec![48_000]] {
        let whole = analyse_pass(&mut s, Method::BirdNetV3, &samples, rate, offsets.clone());
        let part = |s: &mut Session, inside| {
            let filter = WindowFilter {
                spans: spans.clone(),
                inside,
            };
            analyse_filtered(s, Method::BirdNetV3, &samples, rate, offsets.clone(), Some(filter))
        };
        let inside = part(&mut s, true);
        let outside = part(&mut s, false);
        assert!(!inside.windows.is_empty() && !outside.windows.is_empty());
        let mut both: Vec<(f64, f64, Vec<Score>, &[f32])> = Vec::new();
        for out in [&inside, &outside] {
            for (i, w) in out.windows.iter().enumerate() {
                let e = &out.embeddings[i * V3_EMBEDDING_LEN..(i + 1) * V3_EMBEDDING_LEN];
                both.push((w.0, w.1, w.2.clone(), e));
            }
        }
        both.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(both.len(), whole.windows.len(), "offsets {offsets:?}");
        for (i, (w, b)) in whole.windows.iter().zip(&both).enumerate() {
            assert_eq!((w.0, w.1), (b.0, b.1));
            assert_eq!(w.2, b.2, "scores of the window at {} s", w.0);
            let e = &whole.embeddings[i * V3_EMBEDDING_LEN..(i + 1) * V3_EMBEDDING_LEN];
            assert_eq!(e, b.3);
        }
    }
}

/// The readings of the 9 steps of a window are of the tensor the embedding is
/// averaged from: averaged over time the same way, they are the embedding.
#[test]
fn birdnet_v3_steps_average_to_the_embedding() {
    let Some(model) = v3_model() else {
        eprintln!("BIRDNET_V3_MODEL not set; skipped");
        return;
    };
    let model = birdnet_worker::v3::Model::load(&std::fs::read(model).unwrap()).unwrap();
    let (samples, rate) = load(
        &sounds_dir()
            .join("bat-demo-sounds/sounds/XC540767 - Gentoo Penguin - Pygoscelis papua.mp3"),
        3.0,
    );
    let window = birdnet_worker::session::live_window(&samples, rate, Method::BirdNetV3);
    let birdnet_worker::v3::StepsOut {
        embedding, steps, ..
    } = model.run_steps(&window, false).unwrap();
    assert_eq!(steps.len(), V3_STEPS * V3_EMBEDDING_LEN);
    let (power, mut worst) = (6.635_971_5f32, 0f32);
    for (v, &want) in embedding.iter().enumerate() {
        let sum: f32 = (0..V3_STEPS)
            .map(|s| steps[s * V3_EMBEDDING_LEN + v].powf(power))
            .sum();
        worst = worst.max(((sum / V3_STEPS as f32).powf(1.0 / power) - want).abs());
    }
    eprintln!("largest difference from the embedding: {worst:.5}");
    assert!(worst < 1e-3);
}

/// With `V3_MOMENTS_DIR` set, writes windows of three recordings and what the
/// app reads in them, for `research/latent-decode/bundle.py check`, which
/// compares them with onnxruntime and the scripts the regions come from.
#[test]
fn birdnet_v3_moments_for_the_python_check() {
    let (Some(model), Some(dir)) = (v3_model(), std::env::var_os("V3_MOMENTS_DIR")) else {
        eprintln!("BIRDNET_V3_MODEL or V3_MOMENTS_DIR not set; skipped");
        return;
    };
    let model = birdnet_worker::v3::Model::load(&std::fs::read(model).unwrap()).unwrap();
    let table = oversample_ipc::moments::Table::parse(include_bytes!(
        "../../research/latent-decode/v3-moments.bin"
    ))
    .unwrap();
    let (mut windows, mut places, mut details) = (Vec::new(), Vec::new(), Vec::new());
    // For each window the number of strokes, then the flat values.
    let mut earlier = Vec::new();
    for name in [
        "bat-demo-sounds/sounds/XC540767 - Gentoo Penguin - Pygoscelis papua.mp3",
        "no-bat-sounds/sounds/XC1184660 - Two-spotted Cricket - Gryllus bimaculatus.wav",
        "no-bat-sounds/sounds/XC1083971 - American Bullfrog - Aquarana catesbeiana.wav",
    ] {
        let (samples, rate) = load(&sounds_dir().join(name), 6.0);
        let window = birdnet_worker::session::live_window(&samples, rate, Method::BirdNetV3);
        let birdnet_worker::v3::StepsOut { steps, layers, .. } =
            model.run_steps(&window, false).unwrap();
        for (k, reading) in steps.chunks_exact(V3_EMBEDDING_LEN).enumerate() {
            let place = table.place(k, reading).unwrap();
            places.extend(place);
            details.extend(table.details(&place));
        }
        windows.extend(window);
        earlier.push((layers.strokes.len() / oversample_ipc::layers::STROKE) as f32);
        earlier.extend(layers.flat());
    }
    for (name, v) in [
        ("windows", windows),
        ("places", places),
        ("details", details),
        ("layers", earlier),
    ] {
        let bytes: Vec<u8> = v.iter().flat_map(|x: &f32| x.to_le_bytes()).collect();
        std::fs::write(Path::new(&dir).join(format!("{name}.f32")), bytes).unwrap();
    }
}

/// A window's top class comes with the steps of 1/3 s and the frequency bands
/// that heard it: in a window of quiet noise with one cricket song in it, those
/// at the song.
#[test]
fn birdnet_v3_says_when_it_heard_a_sound() {
    let Some(model) = v3_model() else {
        eprintln!("BIRDNET_V3_MODEL not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_part(&mut s, ModelPart::BirdNetV3, &model);
    let (song, rate) = load(
        &sounds_dir()
            .join("no-bat-sounds/sounds/XC1184660 - Two-spotted Cricket - Gryllus bimaculatus.wav"),
        4.0,
    );
    let second = rate as usize;
    // The loudest second of the first 4.
    let energy = |at: usize| song[at..at + second].iter().map(|x| x * x).sum::<f32>();
    let at = (0..song.len() - second)
        .step_by(second / 10)
        .max_by(|&a, &b| energy(a).total_cmp(&energy(b)))
        .unwrap();
    let peak = song[at..at + second].iter().fold(0f32, |m, x| m.max(x.abs()));
    for start in [0.7, 1.7] {
        let mut seed = 1u32;
        let mut sound: Vec<f32> = (0..3 * second)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as f32 / 65_536.0 * 0.002 - 0.001
            })
            .collect();
        let first = (start * f64::from(rate)) as usize;
        for (x, v) in sound[first..].iter_mut().zip(&song[at..at + second]) {
            *x += 0.3 * v / peak;
        }
        let out = analyse(&mut s, Method::BirdNetV3, &sound, rate);
        let top = out.windows[0].2[0];
        let heard: Vec<usize> = (0..V3_STEPS).filter(|k| top.heard >> k & 1 == 1).collect();
        eprintln!(
            "song at {start} to {} s: class {}, {:.2}, steps {heard:?}",
            start + 1.0,
            top.class,
            top.confidence
        );
        assert!(!heard.is_empty());
        // The song is between 4 and 6 kHz.
        let at_hz: Vec<_> = (V3_BANDS_HZ.iter().enumerate())
            .filter(|(b, _)| top.bands >> b & 1 == 1)
            .map(|(_, hz)| *hz)
            .collect();
        assert_eq!(at_hz, [(3_000.0, 6_800.0)]);
        for k in heard {
            let (a, b) = (k as f64 / 3.0, (k + 1) as f64 / 3.0);
            assert!(b > start && a < start + 1.0, "step {k}");
        }
    }
}

/// A bullfrog's low calls, with louder insects between 4 and 15 kHz at the same
/// time: the box is of the calls.
#[test]
fn birdnet_v3_bands_find_a_bullfrog_under_louder_insects() {
    use oversample_core::dsp::sound_box::estimate_heard;
    let Some(model) = v3_model() else {
        eprintln!("BIRDNET_V3_MODEL not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_part(&mut s, ModelPart::BirdNetV3, &model);
    let (sound, rate) = load(
        &sounds_dir()
            .join("no-bat-sounds/sounds/XC1083971 - American Bullfrog - Aquarana catesbeiana.wav"),
        9.0,
    );
    let out = analyse(&mut s, Method::BirdNetV3, &sound, rate);
    let mut boxes = 0;
    for (start, end, top) in &out.windows {
        let best = top[0];
        let at_hz: Vec<_> = (V3_BANDS_HZ.iter().enumerate())
            .filter(|(b, _)| best.bands >> b & 1 == 1)
            .map(|(_, hz)| *hz)
            .collect();
        let steps = (0..V3_STEPS).filter(|k| best.heard >> k & 1 == 1);
        let heard: Vec<_> = steps
            .map(|k| (k as f64 / 3.0, (k + 1) as f64 / 3.0))
            .collect();
        let samples = &sound[(start * f64::from(rate)) as usize..];
        let samples = &samples[..samples.len().min(3 * rate as usize)];
        let estimate =
            |at_hz: &[_]| estimate_heard(samples, rate, (250.0, 15_000.0), &heard, at_hz);
        let (before, now) = (estimate(&[]), estimate(&at_hz));
        eprintln!(
            "{start} to {end} s: class {}, {:.2}, {at_hz:?}\n  without the bands {before:?}\n  with them {now:?}",
            best.class, best.confidence
        );
        if best.confidence >= 0.25 {
            assert!(now.iter().all(|b| b.lo_hz < 1_000.0 && b.hi_hz < 4_000.0));
            boxes += now.len();
        }
    }
    assert!(boxes > 0);
}

/// BirdNET+ V3.0's `Live` request on the 3 s of a run's window gives the same
/// top class and nearly the same confidence as the run, and the same
/// embedding; on digital silence it gives no scores and an embedding of
/// zeros, as the run does. Also prints the time per reading.
#[test]
fn birdnet_v3_live_matches_the_run() {
    let Some(model) = v3_model() else {
        eprintln!("BIRDNET_V3_MODEL not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_part(&mut s, ModelPart::BirdNetV3, &model);
    let (samples, rate) = load(
        &sounds_dir()
            .join("no-bat-sounds/sounds/XC1083752 - Pauraque - Nyctidromus albicollis.wav"),
        30.0,
    );
    let out = analyse(&mut s, Method::BirdNetV3, &samples, rate);
    let live = |s: &mut Session, req: u32, audio: Vec<f32>| {
        let mut got = None;
        let mut sink = |m: FromWorker, emb: Option<&[f32]>| {
            if let FromWorker::Live { top, .. } = m {
                got = Some((top, emb.map(<[f32]>::to_vec).unwrap_or_default()));
            }
        };
        s.handle(
            ToWorker::Live {
                req,
                source_rate: rate,
                at: None,
            },
            Attached {
                samples: Some(audio),
                ..Default::default()
            },
            &mut sink,
            &|| 0.0,
        );
        got.expect("a Live answer")
    };
    let mut checked = 0;
    for (k, (start, end, top)) in out.windows.iter().enumerate().take(4) {
        let a = (start * rate as f64) as usize;
        let b = ((end * rate as f64) as usize).min(samples.len());
        if b - a < 3 * rate as usize {
            continue;
        }
        let t = std::time::Instant::now();
        let (live_top, payload) = live(&mut s, k as u32, samples[a..b].to_vec());
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(payload.len(), V3_EMBEDDING_LEN + V3_CLASSES);
        let (embedding, scores) = payload.split_at(V3_EMBEDDING_LEN);
        // The model's own confidences: no second sigmoid.
        assert!(scores.iter().all(|&c| (0.0..=1.0).contains(&c)));
        assert!((scores[live_top[0].class as usize] - live_top[0].confidence).abs() < 1e-6);
        let (best, score) = scores
            .iter()
            .enumerate()
            .max_by(|x, y| x.1.total_cmp(y.1))
            .unwrap();
        let run_emb = &out.embeddings[k * V3_EMBEDDING_LEN..(k + 1) * V3_EMBEDDING_LEN];
        let dot: f32 = embedding.iter().zip(run_emb).map(|(x, y)| x * y).sum();
        let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let cos = dot / (norm(embedding) * norm(run_emb));
        eprintln!(
            "window {k}: run {} {:.3}, live {best} {score:.3}, embedding cosine {cos:.5}, {ms:.0} ms",
            top[0].class, top[0].confidence
        );
        assert_eq!(best, top[0].class as usize);
        assert!((score - top[0].confidence).abs() < 0.05);
        assert!(cos > 0.99);
        checked += 1;
    }
    assert!(checked > 0, "no whole 3 s window to check");
    let (top, payload) = live(&mut s, 99, vec![0.0; 3 * rate as usize]);
    assert!(top.is_empty(), "digital silence was scored");
    assert_eq!(payload.len(), V3_EMBEDDING_LEN);
    assert!(payload.iter().all(|&v| v == 0.0));
}

/// The live view's reading of a file window for BirdNET+ V3.0 (resampled to
/// 32 kHz on a cut made by `live_cut`) is the run's window with the same
/// start, as for BirdNET V2.4 and Perch.
#[test]
fn birdnet_v3_kept_reading_is_the_run_window() {
    let Some(model) = v3_model() else {
        eprintln!("BIRDNET_V3_MODEL not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_part(&mut s, ModelPart::BirdNetV3, &model);
    let (samples, rate) = load(
        &sounds_dir()
            .join("bat-demo-sounds/sounds/XC540767 - Gentoo Penguin - Pygoscelis papua.mp3"),
        9.0,
    );
    let checked = kept_reading_matches(&mut s, Method::BirdNetV3, &samples, rate);
    eprintln!("{checked} windows at {rate} Hz");
    assert!(checked >= 4);
}

/// BirdBox's Just-Bird beside BirdNET+ V3.0 in one run, on the Gentoo Penguin
/// demo at 32 kHz (so the resampler passes it through): the merged boxes
/// match BirdBox's own CLI (`research/birdbox-bench`, fixture in
/// `oversample-ipc`), and V3.0's windows still come.
#[test]
fn birdbox_boxes_match_birdbox_cli_on_gentoo_penguins() {
    use oversample_ipc::classifier::boxes;
    let (Some(model), Some(audio), Some(v3)) = (
        std::env::var_os("BIRDBOX_MODEL").map(PathBuf::from),
        std::env::var_os("BIRDBOX_AUDIO").map(PathBuf::from),
        v3_model(),
    ) else {
        eprintln!("BIRDBOX_MODEL, BIRDBOX_AUDIO or BIRDNET_V3_MODEL not set; skipped");
        return;
    };
    let mut s = Session::new();
    let t = std::time::Instant::now();
    load_part(&mut s, ModelPart::JustBird, &model);
    eprintln!("box model loaded in {:.1} s", t.elapsed().as_secs_f64());
    load_part(&mut s, ModelPart::BirdNetV3, &v3);
    let (samples, rate) = load(&audio, 1e9);
    assert_eq!(rate, 32_000);
    let mut raw = Vec::new();
    let mut windows = 0;
    let mut done = None;
    let mut errors = Vec::new();
    let mut sink = |m: FromWorker, _: Option<&[f32]>| match m {
        FromWorker::Boxes { boxes, .. } => raw.extend(boxes),
        FromWorker::Window { .. } => windows += 1,
        FromWorker::BoxesDone {
            windows, samples, ..
        } => done = Some((windows, samples)),
        FromWorker::Error { error, .. } => errors.push(error.to_string()),
        _ => {}
    };
    let t = std::time::Instant::now();
    s.handle(
        ToWorker::Start {
            run: 1,
            method: Method::BirdNetV3,
            source_rate: rate,
            offsets: Vec::new(),
            boxes: true,
            boxes_only: false,
            filter: None,
            skip: Vec::new(),
        },
        Attached::default(),
        &mut sink,
        &|| 0.0,
    );
    for (seq, piece) in samples.chunks(rate as usize).enumerate() {
        s.handle(
            ToWorker::Chunk {
                run: 1,
                seq: seq as u32,
            },
            Attached {
                samples: Some(piece.to_vec()),
                ..Default::default()
            },
            &mut sink,
            &|| 0.0,
        );
    }
    s.handle(
        ToWorker::Finish { run: 1 },
        Attached::default(),
        &mut sink,
        &|| 0.0,
    );
    eprintln!(
        "{:.1} s of audio in {:.1} s",
        samples.len() as f64 / rate as f64,
        t.elapsed().as_secs_f64()
    );
    assert!(errors.is_empty(), "{errors:?}");
    let (box_windows, n) = done.expect("BoxesDone");
    assert_eq!(n as usize, samples.len());
    assert_eq!(box_windows, 31);
    assert_eq!(windows, 16);
    let content = n / 32_000.0;
    let end = boxes::padded_end_s(n as u64);
    let raw = boxes::limit_to_content(raw, content, end);
    let raw: Vec<_> = raw
        .into_iter()
        .filter(|b| b.conf > boxes::DEFAULT_CONF as f64)
        .collect();
    let got = boxes::fuse(&raw, end, boxes::DEFAULT_PHRASE_GAP);
    let want: Vec<Vec<f64>> =
        include_str!("../../oversample-ipc/src/classifier/boxes_fixtures/gentoo.cli.boxes.tsv")
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| l.split('\t').map(|x| x.parse().unwrap()).collect())
            .collect();
    assert_eq!(raw.len(), 76, "window boxes");
    assert_eq!(got.len(), want.len());
    let iou = |g: &boxes::MergedBox, w: &[f64]| {
        let t = (g.t1.min(w[1]) - g.t0.max(w[0])).max(0.0);
        let f = (g.f1.min(w[3]) - g.f0.max(w[2])).max(0.0);
        let inter = t * f;
        inter / ((g.t1 - g.t0) * (g.f1 - g.f0) + (w[1] - w[0]) * (w[3] - w[2]) - inter)
    };
    for (g, w) in got.iter().zip(&want) {
        let i = iou(g, w);
        assert!(i > 0.75, "{g:?} vs {w:?}: IoU {i:.3}");
        assert!((g.max_conf - w[5]).abs() < 0.01, "{g:?} vs {w:?}");
    }
}

/// BirdBox's Just-Bird alone (`boxes_only`), without BirdNET+ V3.0 loaded:
/// the same window boxes as the run beside V3.0 above, and no windows scored.
#[test]
fn birdbox_runs_alone_without_birdnet_v3() {
    let (Some(model), Some(audio)) = (
        std::env::var_os("BIRDBOX_MODEL").map(PathBuf::from),
        std::env::var_os("BIRDBOX_AUDIO").map(PathBuf::from),
    ) else {
        eprintln!("BIRDBOX_MODEL or BIRDBOX_AUDIO not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_part(&mut s, ModelPart::JustBird, &model);
    let (samples, rate) = load(&audio, 1e9);
    let mut raw = 0;
    let mut windows = 0;
    let mut done = None;
    let mut finished = false;
    let mut errors = Vec::new();
    let mut sink = |m: FromWorker, _: Option<&[f32]>| match m {
        FromWorker::Boxes { boxes, .. } => raw += boxes.len(),
        FromWorker::Window { .. } => windows += 1,
        FromWorker::BoxesDone {
            windows, samples, ..
        } => done = Some((windows, samples)),
        FromWorker::Done { .. } => finished = true,
        FromWorker::Error { error, .. } => errors.push(error.to_string()),
        _ => {}
    };
    s.handle(
        ToWorker::Start {
            run: 1,
            method: Method::BirdNetV3,
            source_rate: rate,
            offsets: Vec::new(),
            boxes: true,
            boxes_only: true,
            filter: None,
            skip: Vec::new(),
        },
        Attached::default(),
        &mut sink,
        &|| 0.0,
    );
    for (seq, piece) in samples.chunks(rate as usize).enumerate() {
        s.handle(
            ToWorker::Chunk {
                run: 1,
                seq: seq as u32,
            },
            Attached {
                samples: Some(piece.to_vec()),
                ..Default::default()
            },
            &mut sink,
            &|| 0.0,
        );
    }
    s.handle(
        ToWorker::Finish { run: 1 },
        Attached::default(),
        &mut sink,
        &|| 0.0,
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert!(finished, "Done");
    assert_eq!(windows, 0);
    let (box_windows, n) = done.expect("BoxesDone");
    assert_eq!(n as usize, samples.len());
    assert_eq!(box_windows, 31);
    // Before the merge that keeps boxes inside the audio: at least the 76
    // the run beside V3.0 keeps after it.
    assert!(raw >= 76, "{raw} window boxes");
}

/// Just-Bird over a part of a recording gives each window in it the boxes that
/// a run over all of it gives, when the 60 s before the first of them are sent
/// too: a window is compared with that much sound before its end. The windows
/// it is told to leave out send nothing.
#[test]
fn birdbox_on_a_part_finds_what_the_whole_run_finds_there() {
    use oversample_ipc::classifier::boxes::{RawBox, CLIP_HOP_S};
    use std::collections::BTreeMap;
    let (Some(model), Some(audio)) = (
        std::env::var_os("BIRDBOX_MODEL").map(PathBuf::from),
        std::env::var_os("BIRDBOX_AUDIO").map(PathBuf::from),
    ) else {
        eprintln!("BIRDBOX_MODEL or BIRDBOX_AUDIO not set; skipped");
        return;
    };
    let mut s = Session::new();
    load_part(&mut s, ModelPart::JustBird, &model);
    let (once, rate) = load(&audio, 1e9);
    // Quiet, loud, quiet: the level before a window matters.
    let mut samples = Vec::new();
    for gain in [0.2, 1.0, 0.1] {
        samples.extend(once.iter().map(|x| x * gain));
    }
    let mut run = |samples: &[f32], skip: Vec<f64>| {
        let mut found: BTreeMap<u32, Vec<RawBox>> = BTreeMap::new();
        let mut errors = Vec::new();
        let mut sink = |m: FromWorker, _: Option<&[f32]>| match m {
            FromWorker::Boxes { index, boxes, .. } => {
                found.insert(index, boxes);
            }
            FromWorker::Error { error, .. } => errors.push(error.to_string()),
            _ => {}
        };
        let start = ToWorker::Start {
            run: 1,
            method: Method::BirdNetV3,
            source_rate: rate,
            offsets: Vec::new(),
            boxes: true,
            boxes_only: true,
            filter: None,
            skip,
        };
        s.handle(start, Attached::default(), &mut sink, &|| 0.0);
        for (seq, piece) in samples.chunks(rate as usize).enumerate() {
            let chunk = ToWorker::Chunk {
                run: 1,
                seq: seq as u32,
            };
            let samples = Attached {
                samples: Some(piece.to_vec()),
                ..Default::default()
            };
            s.handle(chunk, samples, &mut sink, &|| 0.0);
        }
        s.handle(
            ToWorker::Finish { run: 1 },
            Attached::default(),
            &mut sink,
            &|| 0.0,
        );
        assert!(errors.is_empty(), "{errors:?}");
        found
    };
    let whole = run(&samples, Vec::new());
    // Windows 60 to 65 start at 90 to 97.5 s; the audio from 30 s on.
    let (first, last, origin) = (60u32, 65u32, 20u32);
    let at = |k: u32| (f64::from(k) * CLIP_HOP_S * f64::from(rate)) as usize;
    let to = at(last) + 3 * rate as usize;
    let skip: Vec<f64> = (0..first - origin)
        .chain([last + 1 - origin, last + 2 - origin])
        .map(|k| f64::from(k) * CLIP_HOP_S)
        .collect();
    let part = run(&samples[at(origin)..to], skip);
    let done: Vec<u32> = part.keys().map(|k| k + origin).collect();
    assert_eq!(done, (first..=last).collect::<Vec<_>>());
    let shift = f64::from(origin) * CLIP_HOP_S;
    let mut boxes = 0;
    for (k, got) in &part {
        let want = &whole[&(k + origin)];
        assert_eq!(got.len(), want.len(), "window {k}");
        for (g, w) in got.iter().zip(want) {
            assert!((g.t0 + shift - w.t0).abs() < 0.02, "{g:?} vs {w:?}");
            assert!((g.f1 - w.f1).abs() < 60.0, "{g:?} vs {w:?}");
            assert!((g.conf - w.conf).abs() < 0.02, "{g:?} vs {w:?}");
        }
        boxes += got.len();
    }
    assert!(boxes > 5, "{boxes} boxes");
}
