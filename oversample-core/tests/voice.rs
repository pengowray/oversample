//! Tests for `dsp::voice` on synthetic vowels and tones.
//!
//! The F0 sweep prints a table of formant errors:
//! `cargo test -p oversample-core --release --test voice -- --nocapture sweep`.
//! Every test name starts with `voice_`, so `cargo test -p oversample-core
//! voice` runs them.

use oversample_core::dsp::voice::{
    analyze_voice, analyze_voice_range, summarize_voice, voice_frame_count, voice_reference_level,
    voice_reference_level_range, VoiceParams, VoiceSummary,
};
use std::f64::consts::{PI, TAU};

/// Small deterministic noise source (uniform -1..1).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
    }
}

/// Rosenberg glottal flow over one period, `phase` 0..1: opens over 40% of
/// the period, closes over 16%, then stays shut.
fn rosenberg(phase: f64) -> f64 {
    let (tp, tn) = (0.40, 0.16);
    if phase < tp {
        0.5 * (1.0 - (PI * phase / tp).cos())
    } else if phase < tp + tn {
        (PI * (phase - tp) / (2.0 * tn)).cos()
    } else {
        0.0
    }
}

/// A vowel: Rosenberg flow, differentiated (the lip radiation), plus noise
/// at `noise` x the source's RMS, through a cascade of second-order
/// resonators (Klatt's form) with the given (frequency, bandwidth) pairs.
/// `f0` gives the pitch at a time in seconds. Peak 0.5.
fn vowel(
    sr: u32,
    seconds: f64,
    f0: impl Fn(f64) -> f64,
    formants: &[(f64, f64)],
    noise: f64,
) -> Vec<f32> {
    let n = (seconds * sr as f64) as usize;
    let dt = 1.0 / sr as f64;
    let mut phase = 0.0;
    let mut prev = 0.0;
    let mut source = Vec::with_capacity(n);
    for i in 0..n {
        let flow = rosenberg(phase);
        source.push(flow - prev);
        prev = flow;
        phase += f0(i as f64 * dt) * dt;
        phase -= phase.floor();
    }
    if noise > 0.0 {
        let rms = (source.iter().map(|v| v * v).sum::<f64>() / n as f64).sqrt();
        let mut rng = Lcg(99);
        for v in source.iter_mut() {
            *v += noise * rms * rng.next() * 3f64.sqrt();
        }
    }
    let mut y = source;
    for &(f, bw) in formants {
        let c = -(-TAU * bw * dt).exp();
        let b = 2.0 * (-PI * bw * dt).exp() * (TAU * f * dt).cos();
        let a = 1.0 - b - c;
        let (mut y1, mut y2) = (0.0, 0.0);
        for v in y.iter_mut() {
            let out = a * *v + b * y1 + c * y2;
            y2 = y1;
            y1 = out;
            *v = out;
        }
    }
    let peak = y.iter().fold(0.0f64, |p, v| p.max(v.abs()));
    y.iter().map(|v| (0.5 * v / peak) as f32).collect()
}

fn sine(sr: u32, seconds: f64, freq: impl Fn(f64) -> f64, harmonics: &[usize]) -> Vec<f32> {
    let n = (seconds * sr as f64) as usize;
    let dt = 1.0 / sr as f64;
    let mut phase = 0.0;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let v: f64 = harmonics
            .iter()
            .map(|&h| (TAU * h as f64 * phase).sin())
            .sum();
        out.push((0.5 * v / harmonics.len() as f64) as f32);
        phase += freq(i as f64 * dt) * dt;
    }
    out
}

/// Textbook adult male vowels (Peterson and Barney 1952 for F1 to F3), with
/// F4 3500 Hz and F5 4500 Hz. Bandwidths 80, 100, 150, 200, 250 Hz.
fn vowel_formants(name: &str) -> Vec<(f64, f64)> {
    let f123 = match name {
        "a" => [730.0, 1090.0, 2440.0],
        "i" => [270.0, 2290.0, 3010.0],
        "u" => [300.0, 870.0, 2240.0],
        _ => unreachable!(),
    };
    let freqs = [f123[0], f123[1], f123[2], 3500.0, 4500.0];
    let bws = [80.0, 100.0, 150.0, 200.0, 250.0];
    freqs.iter().copied().zip(bws).collect()
}

/// Error of the median F1..F3 in percent; `None` where a formant is missing.
fn formant_errors(summary: &VoiceSummary, truth: &[(f64, f64)]) -> [Option<f64>; 3] {
    let mut out = [None; 3];
    for (i, e) in out.iter_mut().enumerate() {
        *e = summary.formant_medians[i]
            .map(|f| (f.freq_hz as f64 - truth[i].0) / truth[i].0 * 100.0);
    }
    out
}

#[test]
fn voice_f0_sweep_formant_errors() {
    let f0s = [80.0, 100.0, 150.0, 200.0, 300.0, 400.0, 500.0, 600.0];
    // Formants at every F0, so the table shows where they go wrong.
    let params = VoiceParams {
        formant_f0_limit_hz: 1e6,
        ..VoiceParams::default()
    };
    let mut worst_low = 0.0f64;
    println!("\nF0 sweep: median formant error in percent (- = no frames with that formant)");
    println!(
        "{:>7} {:>5} {:>5} {:>7} {:>8} {:>8} {:>8} {:>8}",
        "rate", "vowel", "F0", "voiced", "F0 err", "F1 err", "F2 err", "F3 err"
    );
    for sr in [16_000u32, 48_000, 192_000] {
        for name in ["a", "i", "u"] {
            let truth = vowel_formants(name);
            for &f0 in &f0s {
                let x = vowel(sr, 1.0, |_| f0, &truth, 0.0);
                let track = analyze_voice(&x, sr, &params);
                let s = summarize_voice(&track);
                let errs = formant_errors(&s, &truth);
                let cell = |e: Option<f64>| e.map_or("-".to_string(), |e| format!("{e:+.1}"));
                let f0_err = s.f0_median_hz.map(|v| (v as f64 - f0) / f0 * 100.0);
                println!(
                    "{:>7} {:>5} {:>5} {:>6.0}% {:>8} {:>8} {:>8} {:>8}",
                    sr,
                    name,
                    f0,
                    s.voiced_fraction.unwrap_or(0.0) * 100.0,
                    cell(f0_err),
                    cell(errs[0]),
                    cell(errs[1]),
                    cell(errs[2]),
                );
                // Pitch is found at every F0 in the sweep.
                let f0_err = f0_err.expect("voiced");
                assert!(
                    f0_err.abs() < 1.0,
                    "{sr} /{name}/ F0 {f0}: F0 error {f0_err}"
                );
                // Up to F0 100 Hz every formant is within 6%. Up to 300 Hz,
                // F2 and F3 are within 6% and F1 is within 0.4 x F0 in Hz:
                // LPC pulls a formant towards the nearest harmonic, and F1 of
                // /i/ and /u/ (270 and 300 Hz) sits between the first few.
                if f0 <= 300.0 {
                    for (k, e) in errs.iter().enumerate() {
                        let e = e.unwrap_or(f64::INFINITY);
                        let hz = e.abs() / 100.0 * truth[k].0;
                        let ok = if f0 <= 100.0 || k > 0 {
                            e.abs() < 6.0
                        } else {
                            hz < 0.4 * f0
                        };
                        if f0 <= 100.0 {
                            worst_low = worst_low.max(e.abs());
                        }
                        assert!(ok, "{sr} /{name}/ F0 {f0}: F{} error {e:.1}%", k + 1);
                    }
                }
            }
        }
    }
    println!("worst F1..F3 error at F0 <= 100 Hz: {worst_low:.1}%");
}

#[test]
fn voice_steady_tones_give_their_pitch() {
    for sr in [16_000u32, 48_000, 192_000] {
        for f in [70.0, 100.0, 220.0, 440.0, 590.0] {
            let x = sine(sr, 0.6, |_| f, &[1]);
            let track = analyze_voice(&x, sr, &VoiceParams::default());
            assert!(!track.frames.is_empty());
            for fr in &track.frames {
                let got = fr
                    .f0_hz
                    .unwrap_or_else(|| panic!("{sr} {f}: unvoiced at {}", fr.time_s));
                assert!((got as f64 - f).abs() / f < 0.005, "{sr} {f}: got {got}");
                assert!(fr.hnr_db.unwrap() > 20.0, "{sr} {f}: hnr {:?}", fr.hnr_db);
            }
        }
    }
}

#[test]
fn voice_glide_is_followed() {
    let sr = 48_000;
    let f = |t: f64| 100.0 + 200.0 * t; // 100 to 300 Hz over 1 s
    let x = vowel(sr, 1.0, f, &vowel_formants("a"), 0.0);
    let track = analyze_voice(&x, sr, &VoiceParams::default());
    let voiced = track.frames.iter().filter(|fr| fr.f0_hz.is_some()).count();
    assert_eq!(voiced, track.frames.len());
    for fr in &track.frames {
        let want = f(fr.time_s);
        let got = fr.f0_hz.unwrap() as f64;
        assert!(
            (got - want).abs() / want < 0.02,
            "t {}: want {want}, got {got}",
            fr.time_s
        );
    }
}

#[test]
fn voice_missing_fundamental_is_found() {
    // Harmonics 2 to 5 of 150 Hz, none at 150 Hz.
    for sr in [16_000u32, 48_000] {
        let x = sine(sr, 0.6, |_| 150.0, &[2, 3, 4, 5]);
        let track = analyze_voice(&x, sr, &VoiceParams::default());
        for fr in &track.frames {
            let got = fr.f0_hz.expect("voiced");
            assert!((got - 150.0).abs() < 1.0, "{sr}: got {got}");
        }
    }
}

#[test]
fn voice_noise_is_unvoiced() {
    for sr in [16_000u32, 48_000, 192_000] {
        let mut rng = Lcg(7);
        let x: Vec<f32> = (0..sr as usize * 2)
            .map(|_| (0.3 * rng.next()) as f32)
            .collect();
        let track = analyze_voice(&x, sr, &VoiceParams::default());
        assert!(!track.frames.is_empty());
        let voiced = track.frames.iter().filter(|f| f.f0_hz.is_some()).count();
        assert_eq!(voiced, 0, "{sr}: {voiced} voiced frames in noise");
        assert!(track.frames.iter().all(|f| f.formants.is_empty()));
    }
}

#[test]
fn voice_silence_has_no_pitch() {
    let x = vec![0.0f32; 48_000];
    let track = analyze_voice(&x, 48_000, &VoiceParams::default());
    assert!(!track.frames.is_empty());
    for f in &track.frames {
        assert_eq!(f.f0_hz, None);
        assert!(f.formants.is_empty());
        assert!(f.level_db.is_finite());
    }
    let s = summarize_voice(&track);
    assert_eq!(s.voiced_fraction, Some(0.0));
    assert_eq!(s.f0_median_hz, None);
    assert_eq!(s.voiced_stretches, 0);
}

#[test]
fn voice_short_and_empty_inputs() {
    let p = VoiceParams::default();
    let short = sine(48_000, 0.02, |_| 200.0, &[1]);
    let track = analyze_voice(&short, 48_000, &p);
    assert!(track.frames.is_empty());
    let s = summarize_voice(&track);
    assert_eq!(s.voiced_fraction, None);
    assert!(analyze_voice(&[], 48_000, &p).frames.is_empty());
    assert!(analyze_voice(&short, 0, &p).frames.is_empty());
    assert_eq!(voice_frame_count(0, 48_000, &p), 0);
    // Exactly long enough for one frame (two 1.5-period windows of 60 Hz
    // and a little).
    let n = (0.06 * 48_000.0) as usize;
    assert!(voice_frame_count(n, 48_000, &p) >= 1);
}

#[test]
fn voice_scaled_animal_formants() {
    for (scale, sr) in [(2.0f64, 48_000u32), (4.0, 192_000)] {
        let truth: Vec<(f64, f64)> = vowel_formants("a")
            .iter()
            .map(|&(f, b)| (f * scale, b * scale))
            .collect();
        let params = VoiceParams::default().scaled(scale as f32);
        let f0 = 110.0 * scale;
        let x = vowel(sr, 1.0, |_| f0, &truth, 0.0);
        let s = summarize_voice(&analyze_voice(&x, sr, &params));
        let got_f0 = s.f0_median_hz.expect("voiced") as f64;
        assert!((got_f0 - f0).abs() / f0 < 0.01, "x{scale}: F0 {got_f0}");
        for (k, e) in formant_errors(&s, &truth).iter().enumerate() {
            let e = e.unwrap_or(f64::INFINITY);
            println!("x{scale}: F{} error {e:+.1}%", k + 1);
            assert!(e.abs() < 10.0, "x{scale}: F{} error {e:.1}%", k + 1);
        }
        // The human ceiling cannot see these formants' upper half.
        let human = summarize_voice(&analyze_voice(&x, sr, &VoiceParams::default()));
        assert_ne!(human.formant_medians, s.formant_medians);
    }
}

#[test]
fn voice_pieces_equal_the_whole() {
    for sr in [16_000u32, 192_000] {
        // Vowel glide, silence, noise, then a louder vowel: about 4 s.
        let mut x = vowel(sr, 1.5, |t| 110.0 + 80.0 * t, &vowel_formants("a"), 0.05);
        x.extend(std::iter::repeat_n(0.0, sr as usize / 2));
        let mut rng = Lcg(3);
        x.extend((0..sr as usize / 2).map(|_| (0.05 * rng.next()) as f32));
        x.extend(
            vowel(sr, 1.5, |_| 200.0, &vowel_formants("i"), 0.0)
                .iter()
                .map(|v| v * 1.8),
        );
        let p = VoiceParams::default();
        let whole = analyze_voice(&x, sr, &p);
        let n = voice_frame_count(x.len(), sr, &p);
        assert_eq!(whole.frames.len(), n);
        assert!(n > 600);

        // The whole input's reference level, from pieces.
        let reference = voice_reference_level(&x, sr, &p).unwrap();
        assert_eq!(whole.params.reference_level_db, Some(reference));
        let from_pieces = (0..n)
            .step_by(100)
            .filter_map(|first| voice_reference_level_range(&x, sr, &p, first, 100))
            .fold(f32::MIN, f32::max);
        assert_eq!(from_pieces, reference);
        let given = VoiceParams {
            reference_level_db: Some(reference),
            ..p.clone()
        };
        assert_eq!(analyze_voice(&x, sr, &given), whole);

        // Pieces given that reference equal the whole. Pieces with no
        // reference (the local one) equal one range call over everything.
        let local = analyze_voice_range(&x, sr, &p, 0, n);
        for (params, target) in [(&given, &whole), (&p, &local)] {
            let splits = if params.reference_level_db.is_some() {
                vec![vec![1usize, 7, 100], vec![333], vec![255, 2, 300]]
            } else {
                vec![vec![255usize, 2, 300]]
            };
            for sizes in splits {
                let mut frames = Vec::new();
                let mut first = 0;
                let mut k = 0;
                while first < n {
                    let count = sizes[k % sizes.len()];
                    let piece = analyze_voice_range(&x, sr, params, first, count);
                    assert_eq!(piece.frames.len(), count.min(n - first));
                    frames.extend(piece.frames);
                    first += count;
                    k += 1;
                }
                assert_eq!(frames.len(), target.frames.len());
                for (a, b) in frames.iter().zip(&target.frames) {
                    assert_eq!(
                        a, b,
                        "{sr} Hz, reference {:?}, pieces {sizes:?}, t {}",
                        params.reference_level_db, a.time_s
                    );
                }
            }
        }
        // The track measures something.
        let s = summarize_voice(&whole);
        assert!(s.voiced_fraction.unwrap() > 0.4);
        assert_eq!(s.voiced_stretches, 2, "{s:?}");
    }
}

#[test]
fn voice_summary_of_a_steady_vowel() {
    let sr = 16_000;
    let x = vowel(sr, 1.0, |_| 120.0, &vowel_formants("a"), 0.02);
    let s = summarize_voice(&analyze_voice(&x, sr, &VoiceParams::default()));
    println!("{s:#?}");
    assert!((s.f0_median_hz.unwrap() - 120.0).abs() < 1.0);
    assert!(s.f0_p5_hz.unwrap() <= s.f0_median_hz.unwrap());
    assert!(s.f0_p95_hz.unwrap() >= s.f0_median_hz.unwrap());
    assert!(s.hnr_median_db.unwrap() > 10.0);
    assert!(s.formant_spacing_hz.is_some());
    assert!(s.vocal_tract_cm.unwrap() > 10.0 && s.vocal_tract_cm.unwrap() < 25.0);
    // Glottal source -12 dB per octave, lip radiation +6: about -6 overall,
    // with the formants on top.
    let tilt = s.tilt_db_per_octave.unwrap();
    assert!(tilt < 0.0 && tilt > -20.0, "tilt {tilt}");
    let c = s.centroid_hz.unwrap();
    assert!(c > 300.0 && c < 2500.0, "centroid {c}");
    assert_eq!(s.voiced_stretches, 1);
}

#[test]
fn voice_noise_lowers_hnr() {
    let sr = 16_000;
    let f = vowel_formants("a");
    let clean = summarize_voice(&analyze_voice(
        &vowel(sr, 1.0, |_| 120.0, &f, 0.0),
        sr,
        &VoiceParams::default(),
    ));
    let noisy = summarize_voice(&analyze_voice(
        &vowel(sr, 1.0, |_| 120.0, &f, 1.0),
        sr,
        &VoiceParams::default(),
    ));
    println!(
        "HNR clean {:?}, noisy {:?}",
        clean.hnr_median_db, noisy.hnr_median_db
    );
    assert!(clean.hnr_median_db.unwrap() > noisy.hnr_median_db.unwrap() + 5.0);
}

#[test]
fn voice_pitch_at_the_range_limits() {
    let p = VoiceParams::default();
    for sr in [16_000u32, 48_000, 192_000] {
        for f in [60.0, 600.0] {
            let x = sine(sr, 0.6, |_| f, &[1]);
            let s = summarize_voice(&analyze_voice(&x, sr, &p));
            assert_eq!(s.voiced_fraction, Some(1.0), "{sr} tone {f}");
            assert!(
                (s.f0_median_hz.unwrap() as f64 - f).abs() < 0.5,
                "{sr} tone {f}: {s:?}"
            );
        }
        for name in ["a", "i", "u"] {
            let x = vowel(sr, 1.0, |_| 600.0, &vowel_formants(name), 0.0);
            let s = summarize_voice(&analyze_voice(&x, sr, &p));
            let got = s.f0_median_hz.expect("voiced");
            assert!((got - 600.0).abs() < 1.0, "{sr} /{name}/ at 600 Hz: {got}");
        }
    }
}

#[test]
fn voice_quiet_hum_after_a_vowel_is_silence() {
    // A vowel, then 2 s of a 100 Hz hum with 5 harmonics, 40 dB quieter.
    let sr = 48_000;
    let mut x = vowel(sr, 1.0, |_| 120.0, &vowel_formants("a"), 0.0);
    let hum = sine(sr, 2.0, |_| 100.0, &[1, 2, 3, 4, 5]);
    x.extend(hum.iter().map(|v| v * 0.01));
    let track = analyze_voice(&x, sr, &VoiceParams::default());
    let vowel_frames: Vec<_> = track.frames.iter().filter(|f| f.time_s < 0.95).collect();
    assert!(vowel_frames.iter().all(|f| f.f0_hz.is_some()));
    let hum_frames: Vec<_> = track.frames.iter().filter(|f| f.time_s > 1.05).collect();
    assert!(hum_frames.len() > 250);
    for f in hum_frames {
        assert_eq!(f.f0_hz, None, "t {}", f.time_s);
        assert!(f.formants.is_empty(), "t {}", f.time_s);
    }
}

#[test]
fn voice_no_formants_above_the_f0_limit() {
    let sr = 16_000;
    let x = vowel(sr, 0.6, |_| 400.0, &vowel_formants("a"), 0.0);
    let p = VoiceParams::default();
    let track = analyze_voice(&x, sr, &p);
    assert!(track.frames.iter().all(|f| f.f0_hz.is_some()));
    assert!(track.frames.iter().all(|f| f.formants.is_empty()));
    let raised = VoiceParams {
        formant_f0_limit_hz: 450.0,
        ..p
    };
    let track = analyze_voice(&x, sr, &raised);
    assert!(track.frames.iter().all(|f| !f.formants.is_empty()));
    assert_eq!(
        VoiceParams::default().scaled(2.0).formant_f0_limit_hz,
        700.0
    );
}
