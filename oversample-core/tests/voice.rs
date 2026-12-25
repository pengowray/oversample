//! Tests for `dsp::voice` on synthetic vowels and tones.
//!
//! The F0 sweep prints a table of formant errors:
//! `cargo test -p oversample-core --release --test voice -- --nocapture sweep`.
//! Every test name starts with `voice_`, so `cargo test -p oversample-core
//! voice` runs them.

use oversample_core::dsp::voice::{
    analyze_voice, analyze_voice_range, summarize_voice, voice_frame_count, voice_reference_level,
    voice_reference_level_range, voice_rhythm, GrowingSpeech, PausesBy, Speech, SpeechModel, VoiceParams,
    VoiceRhythm, VoiceSummary, VoiceTrack,
};
use std::f64::consts::{PI, TAU};

/// The summary with the pauses that the app finds without the speech network.
fn summarize(track: &VoiceTrack) -> VoiceSummary {
    summarize_voice(track, &voice_rhythm(track, None))
}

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
    // Formants at every F0, and of every bandwidth, so the table shows where
    // LPC goes wrong.
    let params = VoiceParams {
        formant_f0_limit_hz: 1e6,
        formant_max_bandwidth_hz: 1e6,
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
                let s = summarize(&track);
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
                // The default bandwidth limit keeps F1 to F3 up to F0 200 Hz.
                // (At 300 Hz it drops F3 of /u/ at 48 kHz: LPC makes it wider
                // than 500 Hz.)
                if f0 <= 200.0 {
                    let capped = summarize(&analyze_voice(
                        &x,
                        sr,
                        &VoiceParams {
                            formant_f0_limit_hz: 1e6,
                            ..VoiceParams::default()
                        },
                    ));
                    assert!(
                        capped.formant_medians[..3].iter().all(|f| f.is_some()),
                        "{sr} /{name}/ F0 {f0}: {capped:?}"
                    );
                }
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
    let s = summarize(&track);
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
    let s = summarize(&track);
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
        let s = summarize(&analyze_voice(&x, sr, &params));
        let got_f0 = s.f0_median_hz.expect("voiced") as f64;
        assert!((got_f0 - f0).abs() / f0 < 0.01, "x{scale}: F0 {got_f0}");
        for (k, e) in formant_errors(&s, &truth).iter().enumerate() {
            let e = e.unwrap_or(f64::INFINITY);
            println!("x{scale}: F{} error {e:+.1}%", k + 1);
            assert!(e.abs() < 10.0, "x{scale}: F{} error {e:.1}%", k + 1);
        }
        // The human ceiling cannot see these formants' upper half.
        let human = summarize(&analyze_voice(&x, sr, &VoiceParams::default()));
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
        let s = summarize(&whole);
        assert!(s.voiced_fraction.unwrap() > 0.4);
        assert_eq!(s.voiced_stretches, 2, "{s:?}");
    }
}

#[test]
fn voice_summary_of_a_steady_vowel() {
    let sr = 16_000;
    let x = vowel(sr, 1.0, |_| 120.0, &vowel_formants("a"), 0.02);
    let s = summarize(&analyze_voice(&x, sr, &VoiceParams::default()));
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
    let clean = summarize(&analyze_voice(
        &vowel(sr, 1.0, |_| 120.0, &f, 0.0),
        sr,
        &VoiceParams::default(),
    ));
    let noisy = summarize(&analyze_voice(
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
            let s = summarize(&analyze_voice(&x, sr, &p));
            assert_eq!(s.voiced_fraction, Some(1.0), "{sr} tone {f}");
            assert!(
                (s.f0_median_hz.unwrap() as f64 - f).abs() < 0.5,
                "{sr} tone {f}: {s:?}"
            );
        }
        for name in ["a", "i", "u"] {
            let x = vowel(sr, 1.0, |_| 600.0, &vowel_formants(name), 0.0);
            let s = summarize(&analyze_voice(&x, sr, &p));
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

/// `x` plus white noise at `snr_db` below `x`'s RMS (uniform noise, seed
/// `seed`).
fn with_noise(x: &[f32], snr_db: f64, seed: u64) -> Vec<f32> {
    let rms = (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
    let amp = rms * 10f64.powf(-snr_db / 20.0) * 3f64.sqrt();
    let mut rng = Lcg(seed);
    x.iter()
        .map(|v| (*v as f64 + amp * rng.next()) as f32)
        .collect()
}

#[test]
fn voice_tone_in_noise() {
    // A steady tone is a periodic sound, so the rule is the same as for a
    // voice: it is voiced, at its own frequency, in the frames where its HNR
    // is at least `min_voiced_hnr_db` (3 dB), and unvoiced elsewhere. For a
    // tone in white noise the HNR is about the SNR, so a tone 1 dB above the
    // noise is unvoiced, though Praat's voicing threshold alone (0.45, about
    // -1 dB) calls it voiced. A pure tone has no formants: it has one
    // harmonic, under `formant_min_harmonics`.
    let sr = 16_000;
    let p = VoiceParams::default();
    let open = VoiceParams {
        min_voiced_hnr_db: -1e6,
        ..p.clone()
    };
    let voiced_share = |t: &oversample_core::dsp::voice::VoiceTrack| {
        t.frames.iter().filter(|fr| fr.f0_hz.is_some()).count() as f64 / t.frames.len() as f64
    };
    for (snr, f) in [
        (20.0, 220.0),
        (6.0, 220.0),
        (1.0, 220.0),
        (0.0, 220.0),
        (20.0, 500.0),
    ] {
        let x = with_noise(&sine(sr, 2.0, |_| f, &[1]), snr, 5);
        let track = analyze_voice(&x, sr, &p);
        let share = voiced_share(&track);
        let share_open = voiced_share(&analyze_voice(&x, sr, &open));
        let marks: usize = track.frames.iter().map(|fr| fr.formants.len()).sum();
        println!(
            "tone {f} Hz at {snr} dB SNR: {:.0}% voiced ({:.0}% without the HNR limit), {marks} formant marks",
            share * 100.0,
            share_open * 100.0
        );
        assert_eq!(marks, 0, "{f} at {snr} dB");
        for fr in track.frames.iter().filter(|fr| fr.f0_hz.is_some()) {
            assert!(fr.hnr_db.unwrap() >= p.min_voiced_hnr_db);
            let got = fr.f0_hz.unwrap() as f64;
            assert!((got - f).abs() / f < 0.05, "{f} at {snr} dB: pitch {got}");
        }
        if snr >= 6.0 {
            assert!(share > 0.95, "{f} at {snr} dB: {share}");
        } else {
            assert_eq!(share, 0.0, "{f} at {snr} dB");
            assert!(
                share_open > 0.9,
                "{f} at {snr} dB without the limit: {share_open}"
            );
        }
    }
}

#[test]
fn voice_vowel_in_10_db_noise_keeps_its_pitch() {
    for sr in [16_000u32, 48_000] {
        for (f0, name) in [(110.0, "a"), (220.0, "i"), (300.0, "u")] {
            let x = with_noise(
                &vowel(sr, 1.0, |_| f0, &vowel_formants(name), 0.0),
                10.0,
                11,
            );
            let track = analyze_voice(&x, sr, &VoiceParams::default());
            let right = track
                .frames
                .iter()
                .filter(|fr| {
                    fr.f0_hz
                        .is_some_and(|g| ((g as f64) - f0).abs() / f0 < 0.02)
                })
                .count();
            let share = right as f64 / track.frames.len() as f64;
            println!(
                "{sr} /{name}/ F0 {f0} in 10 dB noise: pitch right in {:.1}% of frames",
                share * 100.0
            );
            assert!(share > 0.97, "{sr} /{name}/ F0 {f0}: {share}");
            let with_formants = track
                .frames
                .iter()
                .filter(|fr| fr.formants.len() >= 3)
                .count();
            let s = summarize(&track);
            assert_eq!(s.frames_with_f1_to_f3, with_formants);
        }
    }
}

#[test]
fn voice_tones_of_one_or_two_harmonics_have_no_formants() {
    // A formant shapes several harmonics. Tones of one or two harmonics in
    // noise are voiced but count fewer than `formant_min_harmonics` (3), so
    // they get no formants.
    let sr = 16_000;
    let p = VoiceParams::default();
    for f in [120.0, 220.0, 330.0] {
        for harmonics in [&[1usize][..], &[1, 2], &[1, 3]] {
            for snr in [40.0, 20.0, 10.0] {
                let x = with_noise(&sine(sr, 1.0, |_| f, harmonics), snr, 9);
                let track = analyze_voice(&x, sr, &p);
                let voiced = track.frames.iter().filter(|fr| fr.f0_hz.is_some()).count();
                let marks: usize = track.frames.iter().map(|fr| fr.formants.len()).sum();
                let off = analyze_voice(
                    &x,
                    sr,
                    &VoiceParams {
                        formant_min_harmonics: 0,
                        ..p.clone()
                    },
                );
                let marks_off: usize = off.frames.iter().map(|fr| fr.formants.len()).sum();
                println!("{f} Hz, harmonics {harmonics:?}, {snr} dB: {voiced} voiced, marks {marks_off} -> {marks}");
                assert!(voiced as f64 > 0.9 * track.frames.len() as f64);
                // A noise peak can make a third harmonic in a frame or two.
                assert!(
                    marks * 50 <= marks_off.max(1) || marks <= 3,
                    "{f} Hz {harmonics:?} at {snr} dB: {marks_off} -> {marks}"
                );
                let s = summarize(&track);
                assert!(s.share_with_f1_to_f3.unwrap() < 0.02, "{s:?}");
            }
        }
    }
}

#[test]
fn voice_echo_tail_has_no_formants() {
    // A vowel that stops at 0.8 s, in a reverb that decays exponentially
    // (60 dB in 0.8 s), with as much echo energy as direct sound.
    let sr = 16_000;
    let dry = vowel(sr, 0.8, |t| 120.0 + 20.0 * t, &vowel_formants("a"), 0.0);
    let n_ir = (1.2 * sr as f64) as usize;
    let tau = 0.8 / 6.91;
    let mut rng = Lcg(21);
    let mut ir: Vec<f64> = (0..n_ir)
        .map(|k| rng.next() * (-(k as f64) / sr as f64 / tau).exp())
        .collect();
    let e: f64 = ir.iter().map(|v| v * v).sum();
    ir.iter_mut().for_each(|v| *v /= e.sqrt());
    ir[0] = 1.0;
    let mut wet = vec![0.0f64; dry.len() + n_ir];
    for (i, &d) in dry.iter().enumerate() {
        if d != 0.0 {
            for (k, &h) in ir.iter().enumerate() {
                wet[i + k] += d as f64 * h;
            }
        }
    }
    let x: Vec<f32> = wet.iter().map(|v| *v as f32).collect();
    let count = |p: &VoiceParams| {
        let track = analyze_voice(&x, sr, p);
        let share = |lo: f64, hi: f64| {
            let fr: Vec<_> = track
                .frames
                .iter()
                .filter(|f| f.time_s > lo && f.time_s < hi)
                .collect();
            fr.iter().filter(|f| !f.formants.is_empty()).count() as f64 / fr.len() as f64
        };
        (share(0.1, 0.7), share(0.9, 2.0))
    };
    // The formant rule on its own: the pitch tail rule off in both.
    let on = count(&VoiceParams {
        pitch_tail_drop_db: 1e6,
        ..VoiceParams::default()
    });
    let off = count(&VoiceParams {
        formant_tail_drop_db: 1e6,
        pitch_tail_drop_db: 1e6,
        ..VoiceParams::default()
    });
    println!("frames with formants (voice, tail): gate on {on:?}, gate off {off:?}");
    assert!(on.0 > 0.95, "{on:?}");
    assert!(on.1 < 0.5 * off.1, "{on:?} {off:?}");
    // The pitch tail rule: fewer voiced tail frames, the voice untouched.
    let voiced = |p: &VoiceParams| {
        let track = analyze_voice(&x, sr, p);
        let share = |lo: f64, hi: f64| {
            let fr: Vec<_> = track
                .frames
                .iter()
                .filter(|f| f.time_s > lo && f.time_s < hi)
                .collect();
            fr.iter().filter(|f| f.f0_hz.is_some()).count() as f64 / fr.len() as f64
        };
        (share(0.1, 0.7), share(0.9, 2.0))
    };
    let on = voiced(&VoiceParams::default());
    let off = voiced(&VoiceParams {
        pitch_tail_drop_db: 1e6,
        ..VoiceParams::default()
    });
    println!("frames voiced (voice, tail): pitch tail rule on {on:?}, off {off:?}");
    assert_eq!(on.0, 1.0);
    assert!(on.1 < off.1, "{on:?} {off:?}");
}

#[test]
fn voice_noisy_vowel_is_not_split_into_pieces() {
    // A vowel 3 dB above white noise: its frames' HNR wanders round the 3 dB
    // limit. Bridging keeps the stretch whole without adding wrong pitch.
    let sr = 16_000;
    let f0 = 140.0;
    let x = with_noise(&vowel(sr, 1.5, |_| f0, &vowel_formants("a"), 0.0), 3.0, 17);
    let p = VoiceParams::default();
    let no_bridge = VoiceParams {
        voiced_bridge_frames: 0,
        ..p.clone()
    };
    let measure = |p: &VoiceParams| {
        let t = analyze_voice(&x, sr, p);
        let s = summarize(&t);
        let wrong = t
            .frames
            .iter()
            .filter(|f| f.f0_hz.is_some_and(|g| ((g as f64) - f0).abs() / f0 > 0.1))
            .count();
        (s.voiced_stretches, s.voiced_fraction.unwrap(), wrong)
    };
    let (n0, v0, w0) = measure(&no_bridge);
    let (n1, v1, w1) = measure(&p);
    println!("stretches {n0} -> {n1}, voiced {v0:.2} -> {v1:.2}, wrong pitch frames {w0} -> {w1}");
    assert!(n0 >= 4, "the test needs a split track: {n0}");
    assert!(n1 * 2 <= n0, "{n0} -> {n1}");
    assert!(v1 > v0);
    assert_eq!(w1, w0);
}

#[test]
fn voice_tone_above_the_range_is_not_read_at_half() {
    // A steady 1 kHz tone with f0_max 600 Hz: the path's best candidate is
    // 500 Hz, its subharmonic. The frame is unvoiced instead.
    let sr = 16_000;
    let x = with_noise(&sine(sr, 1.0, |_| 1000.0, &[1]), 30.0, 3);
    let share = |p: &VoiceParams| {
        let t = analyze_voice(&x, sr, p);
        t.frames.iter().filter(|f| f.f0_hz.is_some()).count() as f64 / t.frames.len() as f64
    };
    let p = VoiceParams::default();
    let off = VoiceParams {
        above_range_margin: -1.0,
        ..p.clone()
    };
    println!(
        "1 kHz tone voiced: {:.2} with the check, {:.2} without",
        share(&p),
        share(&off)
    );
    assert!(share(&off) > 0.9);
    assert_eq!(share(&p), 0.0);
    // With the range raised to include it, the tone is read at 1 kHz.
    let wide = VoiceParams {
        f0_max_hz: 1200.0,
        ..p.clone()
    };
    let t = analyze_voice(&x, sr, &wide);
    assert!(t
        .frames
        .iter()
        .all(|f| f.f0_hz.is_some_and(|g| (g - 1000.0).abs() < 5.0)));
    // A 1200 Hz tone has subharmonics at 600, 400 and 300 Hz, all in the
    // range; the check reaches the fourth.
    let x = with_noise(&sine(sr, 1.0, |_| 1200.0, &[1]), 30.0, 4);
    let t = analyze_voice(&x, sr, &p);
    let voiced: Vec<f32> = t.frames.iter().filter_map(|f| f.f0_hz).collect();
    println!(
        "1200 Hz tone: {} of {} frames voiced, {:?}",
        voiced.len(),
        t.frames.len(),
        &voiced[..voiced.len().min(5)]
    );
    assert!(voiced.len() * 20 <= t.frames.len(), "{voiced:?}");
}

#[test]
fn voice_vowels_keep_their_formants_under_the_harmonics_rule() {
    // Vowels have many harmonics: the rule takes few of their formant frames.
    for sr in [16_000u32, 48_000] {
        for (f0, name) in [(110.0, "a"), (220.0, "i"), (300.0, "u")] {
            for snr in [None, Some(20.0)] {
                let clean = vowel(sr, 1.0, |_| f0, &vowel_formants(name), 0.0);
                let x = snr.map_or(clean.clone(), |s| with_noise(&clean, s, 13));
                let count = |p: &VoiceParams| {
                    analyze_voice(&x, sr, p)
                        .frames
                        .iter()
                        .filter(|fr| fr.formants.len() >= 3)
                        .count()
                };
                let on = count(&VoiceParams::default());
                let off = count(&VoiceParams {
                    formant_min_harmonics: 0,
                    ..VoiceParams::default()
                });
                println!(
                    "{sr} /{name}/ F0 {f0}, noise {snr:?}: frames with F1 to F3 {off} -> {on}"
                );
                assert!(
                    on as f64 >= 0.9 * off as f64,
                    "{sr} /{name}/ {f0} {snr:?}: {off} -> {on}"
                );
            }
        }
    }
}

/// A train of `n` syllables: vowels of `on` seconds, each rising and falling
/// over 40 ms, `gap` seconds apart, falling `depth_db` between them. Silence
/// for `pause` seconds after every `per_group`. Half a second of silence at
/// both ends. Returns the samples and the number of syllables.
fn syllable_train(
    sr: u32,
    f0: f64,
    groups: usize,
    per_group: usize,
    shape: (f64, f64, f64, f64),
) -> Vec<f32> {
    syllable_train_of(sr, f0, &vowel_formants("a"), groups, per_group, shape)
}

/// [`syllable_train`] with the vowel's formants given.
fn syllable_train_of(
    sr: u32,
    f0: f64,
    formants: &[(f64, f64)],
    groups: usize,
    per_group: usize,
    shape: (f64, f64, f64, f64),
) -> Vec<f32> {
    let pitch = |t: f64| f0 * (1.0 + 0.05 * (TAU * 0.7 * t).sin());
    syllable_train_with(sr, &pitch, formants, groups, per_group, shape)
}

/// [`syllable_train_of`] with the pitch at each time given.
fn syllable_train_with(
    sr: u32,
    pitch: &dyn Fn(f64) -> f64,
    formants: &[(f64, f64)],
    groups: usize,
    per_group: usize,
    (on, gap, depth_db, pause): (f64, f64, f64, f64),
) -> Vec<f32> {
    let each = on + gap;
    let group = per_group as f64 * each - gap;
    let total = 1.0 + groups as f64 * group + (groups - 1) as f64 * pause;
    let floor = 10f64.powf(-depth_db / 20.0);
    let carrier = vowel(sr, total, pitch, formants, 0.0);
    let ramp = 0.04;
    carrier
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let t = i as f64 / sr as f64 - 0.5;
            let g = (t / (group + pause)).floor();
            let in_group = t - g * (group + pause);
            if t < 0.0 || g >= groups as f64 || in_group > group {
                return 0.0;
            }
            let x = in_group % each;
            // 1 inside the syllable, 0 in the gap, with cosine ramps.
            let e = (x / ramp).min((on - x) / ramp).clamp(0.0, 1.0);
            let e = 0.5 - 0.5 * (PI * e).cos();
            *v * (floor + (1.0 - floor) * e) as f32
        })
        .collect()
}

#[test]
fn voice_syllable_trains_are_counted() {
    for sr in [16_000u32, 48_000] {
        for f0 in [75.0, 120.0, 320.0] {
            for (on, gap) in [(0.20, 0.10), (0.10, 0.05)] {
                for depth in [6.0, 60.0] {
                    for snr in [None, Some(10.0)] {
                        let x = syllable_train(sr, f0, 3, 5, (on, gap, depth, 0.6));
                        let x = snr.map_or(x.clone(), |s| with_noise(&x, s, 31));
                        let s = summarize(&analyze_voice(&x, sr, &VoiceParams::default()));
                        let case = format!("{sr} {f0} {on}/{gap} {depth} {snr:?}");
                        assert_eq!((s.syllables, s.pauses), (15, 2), "{case}");
                        let group = 5.0 * (on + gap) - gap;
                        let span = 3.0 * group + 1.2;
                        let near = |v: Option<f32>, truth: f64, within: f64, name: &str| {
                            let v = v.expect(name) as f64;
                            assert!((v - truth).abs() < within, "{case}: {name} {v} ({truth})");
                        };
                        near(s.syllables_per_s, 15.0 / span, 0.06, "rate");
                        near(s.syllable_len_s, 3.0 * group / 15.0, 0.012, "length");
                        near(s.paused_share, 1.2 / span, 0.03, "paused share");
                        near(s.pause_median_s, 0.6, 0.06, "pause");
                    }
                }
            }
        }
    }
}

/// The same syllables at the other "Formants up to" options, with the pitch
/// and the formants scaled as the option scales the analysis.
#[test]
fn voice_syllable_trains_are_counted_at_other_ceilings() {
    let sr = 96_000;
    for factor in [0.5, 1.5, 2.0, 4.0] {
        let params = VoiceParams::default().scaled(factor as f32);
        for depth in [6.0, 60.0] {
            let formants: Vec<_> = vowel_formants("a")
                .iter()
                .map(|(f, b)| (f * factor, b * factor))
                .collect();
            let x = syllable_train_of(
                sr,
                120.0 * factor,
                &formants,
                3,
                5,
                (0.20, 0.10, depth, 0.6),
            );
            let s = summarize(&analyze_voice(&x, sr, &params));
            assert_eq!((s.syllables, s.pauses), (15, 2), "{factor} {depth}");
        }
    }
}

/// Syllables and pauses are marked as unreliable when the background is close
/// to the voice, and only then.
#[test]
fn voice_noisy_background_is_reported() {
    let clean = syllable_train(16_000, 120.0, 3, 5, (0.20, 0.10, 60.0, 0.6));
    let rhythm = |x: &[f32]| voice_rhythm(&analyze_voice(x, 16_000, &VoiceParams::default()), None);
    assert_eq!(rhythm(&clean).too_noisy_db(), None);
    for (snr, noisy) in [(40.0, false), (30.0, false), (12.0, true), (6.0, true)] {
        let r = rhythm(&with_noise(&clean, snr, 31));
        let db = r.over_background_db.expect("has pauses");
        // The voice's loud frames are a little over its mean level, and the
        // noise above the analysed band is not counted.
        assert!(db > snr && db < snr + 12.0, "{snr}: {db}");
        assert_eq!(r.too_noisy_db().is_some(), noisy, "{snr}: {db}");
    }
    // Noise that falls silent now and then is as bad as steady noise.
    let steady = with_noise(&clean, 12.0, 31);
    let on_and_off: Vec<f32> = (0..clean.len())
        .map(|i| if i % 4_000 < 600 { clean[i] } else { steady[i] })
        .collect();
    assert!(rhythm(&on_and_off).too_noisy_db().is_some());
    // Under a second there may be no quiet moment to measure.
    assert_eq!(rhythm(&steady[..14_400]).over_background_db, None);
    // A vowel from start to end has no background to compare with.
    let vowel = vowel(16_000, 2.0, |_| 120.0, &vowel_formants("a"), 0.0);
    assert_eq!(rhythm(&vowel).over_background_db, None);
}

#[test]
fn voice_steady_vowels_are_one_syllable() {
    for sr in [16_000u32, 48_000] {
        for f0 in [70.0, 83.0, 120.0, 220.0, 400.0] {
            for snr in [None, Some(20.0), Some(10.0)] {
                let x = vowel(sr, 2.0, |_| f0, &vowel_formants("a"), 0.0);
                let x = snr.map_or(x.clone(), |s| with_noise(&x, s, 41));
                let s = summarize(&analyze_voice(&x, sr, &VoiceParams::default()));
                assert_eq!(s.syllables, 1, "{sr} {f0} {snr:?}");
                assert_eq!(s.pauses, 0, "{sr} {f0} {snr:?}");
                assert!(s.paused_share.unwrap().is_sign_positive());
                assert_eq!(s.syllables_per_s, None);
            }
        }
    }
}

/// The network's weights, as the app serves them.
fn speech_model() -> SpeechModel {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../research/silero-vad/silero-vad-6.3-16k.bin"
    );
    SpeechModel::from_bytes(&std::fs::read(path).expect("weights")).expect("right size")
}

/// Three groups of five syllables with the vowel and the pitch changing, 0.6 s
/// of silence between the groups. The speech network hears it as speech; one
/// vowel repeated ([`syllable_train`]) it does not.
fn babble(sr: u32) -> Vec<f32> {
    let f0 = |t: f64| 140.0 + 40.0 * (TAU * 0.9 * t).sin() + 15.0 * (TAU * 2.3 * t).sin();
    let shape = (0.16, 0.08, 40.0, 0.6);
    let vowels: Vec<Vec<f32>> = ["a", "i", "u"]
        .iter()
        .map(|v| {
            let x = syllable_train_with(sr, &f0, &vowel_formants(v), 3, 5, shape);
            let rms = (x.iter().map(|v| (v * v) as f64).sum::<f64>() / x.len() as f64).sqrt();
            x.iter().map(|v| v * (0.05 / rms) as f32).collect()
        })
        .collect();
    // The vowels follow each other within 60 ms, all the time.
    let weight = |t: f64, k: usize| {
        let at = (t / 0.12).floor();
        let next = ((t - at * 0.12) / 0.06).min(1.0);
        let is = |n: f64| f64::from(u8::from((n as usize * 2 + n as usize / 3) % 3 == k));
        is(at) * (1.0 - next) + is(at + 1.0) * next
    };
    (0..vowels[0].len())
        .map(|i| {
            let t = i as f64 / sr as f64;
            (0..3).map(|k| vowels[k][i] * weight(t, k) as f32).sum()
        })
        .collect()
}

/// Every eighth result for [`babble`] is the one that the original network
/// gives (silero_vad_16k_op15.onnx of silero-vad 6.3, in onnxruntime).
#[test]
fn voice_speech_network_equals_the_original() {
    let original = [
        0.011, 0.030, 0.925, 0.997, 0.986, 1.000, 1.000, 0.007, 0.001, 1.000, 1.000, 0.999, 0.997,
        0.879, 0.006, 0.002, 0.731, 0.935, 0.982, 0.805, 0.027, 0.003,
    ];
    let ours = Speech::measure(&speech_model(), &babble(16_000), 16_000).results;
    assert_eq!(ours.len().div_ceil(8), original.len());
    for (i, original) in original.iter().enumerate() {
        let ours = ours[i * 8];
        assert!((ours - original).abs() < 0.06, "{i}: {ours} {original}");
    }
}

/// Sound that comes in from the microphone, in parts of any length and with only
/// the samples that are asked for, gives the same as the whole.
#[test]
fn voice_growing_speech_is_that_of_the_whole() {
    let model = speech_model();
    for sr in [8_000u32, 16_000, 48_000, 192_000] {
        let x = babble(sr);
        let whole = Speech::measure(&model, &x, sr);
        for part_s in [0.02, 0.31, 1.7] {
            let part = (part_s * f64::from(sr)) as usize;
            let mut g = GrowingSpeech::new(sr, 0.0);
            let mut end = 0;
            while end < x.len() {
                end = (end + part).min(x.len());
                g.hear(&model, &x[g.from() as usize..end]);
                assert!(g.until_s() > end as f64 / f64::from(sr) - 0.04, "{sr} {part_s}");
            }
            let steps = (g.until_s() / 0.032).round() as usize;
            for i in 0..steps {
                let t = (i as f64 + 0.5) * 0.032;
                assert_eq!(g.near(t, 0.0), whole.results[i] > 0.5, "{sr} {part_s} {t}");
            }
        }
        // From the middle on, it soon agrees.
        let mut g = GrowingSpeech::new(sr, 3.0);
        assert!(g.from() as f64 >= 3.0 * f64::from(sr) && g.until_s() < 3.7, "{sr}");
        g.hear(&model, &x[g.from() as usize..]);
        assert!(!g.near(1.0, 0.1));
        let steps = (3.0 / 0.032) as usize..(g.until_s() / 0.032).round() as usize;
        let other = steps.filter(|i| {
            let t = (*i as f64 + 0.5) * 0.032;
            t > 4.0 && g.near(t, 0.0) != (whole.results[*i] > 0.5)
        });
        assert!(other.count() <= 4, "{sr}");
    }
}

/// The pauses come from the network at any sample rate, also in noise that
/// hides them from the level. In a voice that is not speech they do not.
#[test]
fn voice_pauses_come_from_the_speech_network() {
    let model = speech_model();
    let measure = |x: &[f32], sr: u32| {
        let track = analyze_voice(x, sr, &VoiceParams::default());
        voice_rhythm(&track, Some(&Speech::measure(&model, x, sr)))
    };
    for sr in [8_000u32, 16_000, 44_100, 192_000] {
        for snr in [None, Some(10.0)] {
            let x = babble(sr);
            let r = measure(&snr.map_or(x.clone(), |s| with_noise(&x, s, 31)), sr);
            let case = format!("{sr} {snr:?}: {:?} {:?}", r.pauses_s, r.span_s);
            assert_eq!(r.pauses_by, PausesBy::Speech, "{case}");
            assert_eq!(r.pauses_s.len(), 2, "{case}");
            let (from, to) = r.span_s.expect("speech");
            let found = [from, r.pauses_s[0].0, r.pauses_s[0].1, r.pauses_s[1].0];
            for (found, truth) in found.into_iter().zip([0.5, 1.62, 2.22, 3.34]) {
                assert!((found - truth).abs() < 0.13, "{case}: {found} {truth}");
            }
            assert!((to - 5.06).abs() < 0.13, "{case}");
            assert!(r
                .syllables_s
                .iter()
                .all(|t| !r.pauses_s.iter().any(|(a, b)| a <= t && t < b)));
        }
    }
    // One vowel again and again is no speech to the network.
    let same = syllable_train(16_000, 120.0, 3, 5, (0.20, 0.10, 60.0, 0.6));
    let track = analyze_voice(&same, 16_000, &VoiceParams::default());
    let r = measure(&same, 16_000);
    assert_eq!(r.pauses_by, PausesBy::Loudness);
    assert_eq!(r, voice_rhythm(&track, None));
}

/// A sound with a pitch before the speech, here a 500 Hz hum that gets louder
/// and softer three times a second, is not counted as syllables.
#[test]
fn voice_sounds_outside_the_speech_are_not_syllables() {
    let (sr, model) = (16_000u32, speech_model());
    let measure = |x: &[f32]| {
        let track = analyze_voice(x, sr, &VoiceParams::default());
        let by_level = voice_rhythm(&track, None).syllables_s.len();
        let r = voice_rhythm(&track, Some(&Speech::measure(&model, x, sr)));
        assert_eq!(r.pauses_by, PausesBy::Speech);
        (by_level, r)
    };
    let speech = babble(sr);
    let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let before_s = 2.0;
    let mut x: Vec<f32> = (0..(before_s * f64::from(sr)) as usize)
        .map(|i| {
            let t = i as f64 / f64::from(sr);
            let tones = (1..=4).map(|k| (TAU * 500.0 * k as f64 * t).sin() / f64::from(1 << k));
            (tones.sum::<f64>() * (0.55 - 0.45 * (TAU * 3.0 * t).cos())) as f32
        })
        .collect();
    let scale = peak(&speech) / peak(&x);
    x.iter_mut().for_each(|v| *v *= scale);
    x.extend(&speech);

    let (_, alone) = measure(&speech);
    let (by_level, both) = measure(&x);
    assert!(by_level >= alone.syllables_s.len() + 5, "{by_level}");
    assert_eq!(both.syllables_s.len(), alone.syllables_s.len(), "{both:?}");
    assert!(both.syllables_s[0] > before_s, "{both:?}");
    let rate = |r: &VoiceRhythm| r.syllables_per_s().expect("enough syllables");
    assert!((rate(&both) / rate(&alone) - 1.0).abs() < 0.05, "{both:?}");
}

/// With the pauses from the speech network, only noise close enough to spoil
/// the syllables is warned of.
#[test]
fn voice_noise_warning_starts_later_with_the_speech_network() {
    let rhythm = |by, db| VoiceRhythm {
        pauses_by: by,
        over_background_db: Some(db),
        ..VoiceRhythm::default()
    };
    for (by, db, warned) in [
        (PausesBy::Loudness, 19.0, true),
        (PausesBy::Loudness, 21.0, false),
        (PausesBy::Speech, 11.0, true),
        (PausesBy::Speech, 13.0, false),
    ] {
        assert_eq!(
            rhythm(by, db).too_noisy_db().is_some(),
            warned,
            "{by:?} {db}"
        );
    }
}

/// Level of harmonic `h` of the Rosenberg source in [`vowel`], in dB, after
/// the lip radiation.
fn source_harmonic_db(h: usize) -> f64 {
    let n = 20_000;
    let (re, im) = (0..n).fold((0.0, 0.0), |(re, im), i| {
        let phase = i as f64 / n as f64;
        let (sin, cos) = (TAU * h as f64 * phase).sin_cos();
        (re + rosenberg(phase) * cos, im + rosenberg(phase) * sin)
    });
    20.0 * (re.hypot(im) * h as f64).log10()
}

/// The first harmonic over the second is the same in every vowel, because the
/// source is the same. Without the correction for the formants /i/ at 85 Hz
/// reads 3 dB lower than /a/, and other pitches up to 19 dB off.
#[test]
fn voice_h1_h2_is_the_sources() {
    let truth = source_harmonic_db(1) - source_harmonic_db(2);
    let h1_h2 = |name: &str, f0: f64| {
        let x = vowel(44_100, 0.8, |_| f0, &vowel_formants(name), 0.02);
        summarize(&analyze_voice(&x, 44_100, &VoiceParams::default())).h1_h2_db
    };
    for (name, f0s) in [
        ("a", &[85.0, 110.0, 135.0, 170.0, 210.0, 250.0][..]),
        ("i", &[85.0]),
        ("u", &[85.0, 110.0]),
    ] {
        for &f0 in f0s {
            let got = h1_h2(name, f0).expect("F1 is high enough") as f64;
            assert!(
                (got - truth).abs() < 1.5,
                "{name} {f0}: {got:.1}, not {truth:.1}"
            );
        }
    }
    // F1 is at or under the second harmonic.
    assert_eq!(h1_h2("i", 170.0), None);
    assert_eq!(h1_h2("u", 210.0), None);
}

/// Pitch that is level, rises by `st` semitones in `rise_s`, is level again,
/// and falls in twice the time.
fn up_and_down(base: f64, st: f64, rise_s: f64) -> (f64, impl Fn(f64) -> f64) {
    let cycle = 0.4 + 3.0 * rise_s;
    let f0 = move |t: f64| {
        let x = t % cycle;
        let up = ((x - 0.2) / rise_s).clamp(0.0, 1.0);
        let down = ((x - 0.4 - rise_s) / (2.0 * rise_s)).clamp(0.0, 1.0);
        base * 2f64.powf(st * (up - down) / 12.0)
    };
    (4.0 * cycle, f0)
}

#[test]
fn voice_pitch_rises_and_falls_have_their_speed() {
    for base in [100.0, 200.0] {
        for (st, rise_s) in [(4.0, 0.4), (4.0, 0.1), (2.0, 0.1), (8.0, 0.2)] {
            let (seconds, f0) = up_and_down(base, st, rise_s);
            let x = vowel(44_100, seconds, f0, &vowel_formants("a"), 0.05);
            let track = analyze_voice(&x, 44_100, &VoiceParams::default());
            let v = summarize(&track).variation;
            let label = format!("{st} semitones in {rise_s} s from {base} Hz: {v:?}");
            assert_eq!((v.rises, v.falls), (4, 4), "{label}");
            let near = |got: Option<f32>, truth: f64| {
                got.is_some_and(|got| (got as f64 / truth - 1.0).abs() < 0.08)
            };
            assert!(near(v.rise_st_per_s, st / rise_s), "{label}");
            assert!(near(v.fall_st_per_s, st / rise_s / 2.0), "{label}");
        }
    }
}

#[test]
fn voice_variation_of_a_steady_vowel_is_small() {
    let x = vowel(44_100, 1.0, |_| 120.0, &vowel_formants("a"), 0.02);
    let measure =
        |x: &[f32]| summarize(&analyze_voice(x, 44_100, &VoiceParams::default())).variation;
    let steady = measure(&x);
    assert_eq!((steady.rises, steady.falls), (0, 0));
    assert_eq!(steady.rise_st_per_s, None);
    assert!(steady.pitch_span_st.is_some_and(|v| v < 0.1), "{steady:?}");
    assert!(steady.level_span_db.is_some_and(|v| v < 0.3), "{steady:?}");

    // Half of the time 10 dB softer. The recording's gain changes nothing.
    let changing: Vec<f32> = x
        .iter()
        .enumerate()
        .map(|(i, v)| if i / 11_025 % 2 == 0 { *v } else { *v * 0.3162 })
        .collect();
    let changing_softly: Vec<f32> = changing.iter().map(|v| v * 0.1).collect();
    let (loud, soft) = (measure(&changing), measure(&changing_softly));
    for v in [loud, soft] {
        let span = v.level_span_db.expect("voiced");
        assert!((span - 10.0).abs() < 1.0, "{v:?}");
    }

    // No voice, no values.
    assert_eq!(measure(&vec![0.0; 44_100]), Default::default());
}

/// The app keeps the windows of adult speech for higher voices
/// (`VoicePieceSettings::params`). Formants are then as right as with windows
/// scaled as the frequencies are.
#[test]
fn voice_formants_of_higher_voices_with_speech_windows() {
    let speech = VoiceParams::default();
    for (factor, sr) in [(8.0 / 5.5, 48_000u32), (4.0, 96_000)] {
        let scaled = speech.scaled(factor as f32);
        let long = VoiceParams {
            frame_s: speech.frame_s,
            hop_s: speech.hop_s,
            ..scaled.clone()
        };
        let (mut with_scaled, mut with_long) = (Vec::new(), Vec::new());
        for name in ["a", "i", "u"] {
            let truth: Vec<(f64, f64)> = vowel_formants(name)
                .iter()
                .map(|&(f, b)| (f * factor, b * factor))
                .collect();
            for f0 in [110.0, 160.0, 220.0, 280.0] {
                let glide = |t: f64| f0 * factor * (1.0 + 0.1 * (TAU * t).sin());
                let x = with_noise(&vowel(sr, 1.0, glide, &truth, 0.0), 25.0, 7);
                for (p, out) in [(&scaled, &mut with_scaled), (&long, &mut with_long)] {
                    let s = summarize(&analyze_voice(&x, sr, p));
                    let errors = formant_errors(&s, &truth);
                    out.extend(errors.iter().take(3).map(|e| e.map_or(100.0, f64::abs)));
                }
            }
        }
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let (a, b) = (mean(&with_scaled), mean(&with_long));
        println!("x{factor:.2}: mean error of F1 to F3 {a:.1}% scaled, {b:.1}% long");
        assert!(b < a + 1.0, "x{factor}: {a} {b}");
    }
}

#[test]
fn voice_shortest_pause_decides_what_a_pause_is() {
    let sr = 48_000;
    // Two groups with 0.18 s of silence between them.
    let x = syllable_train(sr, 200.0, 2, 4, (0.20, 0.10, 6.0, 0.18));
    for (min_pause_s, pauses) in [(0.3, 0), (0.1, 1), (0.05, 1)] {
        let p = VoiceParams {
            min_pause_s,
            ..VoiceParams::default()
        };
        let s = summarize(&analyze_voice(&x, sr, &p));
        assert_eq!((s.syllables, s.pauses), (8, pauses), "{min_pause_s}");
    }
}

/// Any part of a recording gives the frames, cycles and speech that the same
/// moments have in every other part, and pieces give what one piece gives.
#[test]
fn voice_of_a_part_is_that_of_the_whole() {
    use oversample_core::dsp::voice::{SpeechNet, SpeechOfPart, VoiceOfPart, VoicePieceSettings};
    use oversample_core::measure::testing::{run, run_in_one};
    let settings = VoicePieceSettings {
        params: VoiceParams::default(),
        cycles: true,
    };
    // 22,051 Hz: a piece is no whole number of samples.
    for sr in [16_000u32, 22_051, 192_000] {
        let one = babble(sr);
        let mut x = one.clone();
        x.extend(one.iter().map(|v| v * 0.5));
        x.extend(&one);
        let len = x.len() as u64;
        let views = [x];
        let at = |s: f64| (s * f64::from(sr)).round() as u64;
        let whole = run::<VoiceOfPart>(&settings, &0.3, &views, sr, (0, len));
        let once = run_in_one::<VoiceOfPart>(&settings, &0.3, &views, sr, (0, len));
        assert_eq!(whole.track.frames.len(), once.track.frames.len(), "{sr}");
        for (a, b) in whole.track.frames.iter().zip(&once.track.frames) {
            assert_eq!(a, b, "{sr}");
        }
        // Each piece cuts one voiced sound at most, which leaves out 2 cycles.
        let (a, b) = (whole.cycles, once.cycles);
        assert!(
            a.followed > 500 && a.followed.abs_diff(b.followed) <= 12,
            "{a:?} {b:?}"
        );
        assert!(
            (a.jitter.unwrap() - b.jitter.unwrap()).abs() < 2e-4,
            "{a:?} {b:?}"
        );

        let net = SpeechNet(std::sync::Arc::new(speech_model()));
        let speech = run::<SpeechOfPart>(&net, &(), &views, sr, (0, len));
        let speech_once = run_in_one::<SpeechOfPart>(&net, &(), &views, sr, (0, len));
        assert_eq!(speech.results.len(), speech_once.results.len(), "{sr}");
        // The network remembers a little of all that came before, so a few
        // steps at the ends of the speech come out the other way.
        let changed = (speech.results.iter())
            .zip(&speech_once.results)
            .filter(|(a, b)| (**a > 0.5) != (**b > 0.5))
            .count();
        assert!(changed <= speech.results.len() / 50, "{sr}: {changed}");
        let rhythm = voice_rhythm(&whole.track, Some(&speech));
        assert_eq!(rhythm.pauses_by, PausesBy::Speech, "{sr}");
        assert_eq!(rhythm.pauses_s.len(), 8, "{sr}: {:?}", rhythm.pauses_s);

        for (from, to) in [(0.7, 3.0), (5.0, 9.33), (6.39, 6.43)] {
            let part = run::<VoiceOfPart>(&settings, &0.3, &views, sr, (at(from), at(to)));
            let from = at(from) as f64 / f64::from(sr);
            let same: Vec<_> = whole
                .track
                .frames
                .iter()
                .filter(|f| (from..at(to) as f64 / f64::from(sr)).contains(&f.time_s))
                .collect();
            assert_eq!(part.track.frames.len(), same.len(), "{sr} {from}");
            assert!(!same.is_empty());
            for (a, b) in part.track.frames.iter().zip(same) {
                assert!((a.time_s + from - b.time_s).abs() < 1e-9);
                assert_eq!((a.f0_hz, &a.formants), (b.f0_hz, &b.formants));
            }
        }
        let part = run::<SpeechOfPart>(&net, &(), &views, sr, (at(5.75), at(12.0)));
        let track = run::<VoiceOfPart>(&settings, &0.3, &views, sr, (at(5.75), at(12.0))).track;
        let rhythm = voice_rhythm(&track, Some(&part));
        // The second babble begins at 5.62 s: its first pause is at 7.24 s,
        // and the pause before the third one is in the part too.
        assert_eq!(rhythm.pauses_s.len(), 3, "{sr}: {:?}", rhythm.pauses_s);
        assert!(
            (rhythm.pauses_s[0].0 - (7.24 - 5.75)).abs() < 0.15,
            "{sr}: {:?}",
            rhythm.pauses_s
        );
    }
}

/// The trials of several settings: pieces give what one piece gives, and a
/// trial finds the pitch and formants that the full measurement finds.
#[test]
fn trials_of_a_part_are_those_of_the_whole() {
    use oversample_core::dsp::voice::{VoiceTrial, VoiceTrials};
    use oversample_core::measure::testing::{run, run_in_one};
    let settings = vec![
        VoiceParams::default(),
        VoiceParams {
            formant_ceiling_hz: 8000.0,
            f0_min_hz: 87.0,
            f0_max_hz: 873.0,
            ..VoiceParams::default()
        },
    ];
    for sr in [16_000u32, 22_051, 192_000] {
        let one = babble(sr);
        let mut x = one.clone();
        x.extend(one.iter().map(|v| v * 0.5));
        x.extend(&one);
        let len = x.len() as u64;
        let views = [x];
        let whole = run::<VoiceTrials>(&settings, &(), &views, sr, (0, len));
        let once = run_in_one::<VoiceTrials>(&settings, &(), &views, sr, (0, len));
        assert_eq!(whole, once, "{sr}");
        assert_eq!(whole.len(), settings.len());
        let track = analyze_voice(&views[0], sr, &settings[0]);
        let full = summarize(&track);
        // The trial's pitch is of the frames with F1 to F3 only.
        let mut pitches: Vec<f32> = (track.frames.iter())
            .filter(|f| f.formants.len() >= 3)
            .filter_map(|f| f.f0_hz)
            .collect();
        pitches.sort_by(f32::total_cmp);
        let pitch = pitches.get(pitches.len() / 2).copied();
        let VoiceTrial {
            voiced_s,
            pitch_median_hz,
            formant_spacing_hz,
            ..
        } = whole[0];
        let near = |a: Option<f32>, b: Option<f32>, by: f32| {
            let (a, b) = (a.unwrap(), b.unwrap());
            assert!((a / b - 1.0).abs() < by, "{sr}: {a} and {b}");
        };
        near(pitch_median_hz, pitch, 0.03);
        near(formant_spacing_hz, full.formant_spacing_hz, 0.05);
        let full_voiced = full.voiced_fraction.map(|v| v * full.duration_s as f32);
        near(Some(voiced_s), full_voiced, 0.08);
    }
}
