//! Tests for jitter and shimmer (`dsp::voice::voice_cycles`) on synthetic
//! voices whose cycles have known lengths and strengths.

use oversample_core::dsp::voice::{
    analyze_voice, voice_cycles, VoiceCycles, VoiceParams, MIN_CYCLES,
};
use std::f64::consts::{PI, TAU};

/// Small deterministic noise source.
struct Lcg(u64);

impl Lcg {
    /// Uniform, -1 to 1.
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
    }

    /// About normal, standard deviation 1.
    fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.next()).sum::<f64>() / 2.0
    }
}

/// Where in a cycle of [`glottal_table`] the vocal cords close.
const CLOSURE: f64 = 0.95;

/// One period of the derivative of a Rosenberg glottal pulse, made of its
/// first `harmonics` harmonics, so a voice read from it does not alias. It
/// starts in the closed phase, where the derivative is near 0.
fn glottal_table(harmonics: usize) -> Vec<f64> {
    const N: usize = 4096;
    let (tp, tn) = (0.40, 0.16);
    let flow: Vec<f64> = (0..N)
        .map(|i| {
            let p = (i as f64 / N as f64 + tp + tn - CLOSURE).rem_euclid(1.0);
            if p < tp {
                0.5 * (1.0 - (PI * p / tp).cos())
            } else if p < tp + tn {
                (PI * (p - tp) / (2.0 * tn)).cos()
            } else {
                0.0
            }
        })
        .collect();
    let mut table = vec![0.0; N];
    for k in 1..=harmonics {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, f) in flow.iter().enumerate() {
            let a = TAU * (k * i % N) as f64 / N as f64;
            re += f * a.cos();
            im -= f * a.sin();
        }
        // Times i k: the derivative.
        let (re, im) = (-im * k as f64, re * k as f64);
        for (i, t) in table.iter_mut().enumerate() {
            let a = TAU * (k * i % N) as f64 / N as f64;
            *t += (re * a.cos() - im * a.sin()) * 2.0 / N as f64;
        }
    }
    table
}

struct Voice {
    x: Vec<f32>,
    /// The true RAP of the times from closure to closure, and the true APQ3
    /// of the cycles' strengths, as fractions.
    jitter: f64,
    shimmer: f64,
}

/// A vowel of `seconds` whose cycles' lengths vary by `jitter_sd` and
/// amplitudes by `shimmer_sd` (standard deviations, as fractions), at the
/// pitch `f0(t)`.
fn voice(
    sr: u32,
    seconds: f64,
    f0: impl Fn(f64) -> f64,
    jitter_sd: f64,
    shimmer_sd: f64,
    seed: u64,
) -> Voice {
    let mut rng = Lcg(seed);
    let top = f0(0.0).max(f0(seconds)) * (1.0 + 4.0 * jitter_sd);
    let table = glottal_table(((7000.0f64).min(0.45 * sr as f64) / top) as usize);
    let n = (seconds * sr as f64) as usize;
    let dt = 1.0 / sr as f64;
    let (mut closures, mut strengths) = (Vec::new(), Vec::new());
    let mut out = Vec::with_capacity(n);
    let mut from = 0.0;
    while out.len() < n {
        let length = (1.0 + jitter_sd * rng.normal()) / f0(from);
        let strength = 1.0 + shimmer_sd * rng.normal();
        closures.push(from + CLOSURE * length);
        strengths.push(strength);
        while out.len() < n {
            let phase = (out.len() as f64 * dt - from) / length;
            if phase >= 1.0 {
                break;
            }
            let x = phase * table.len() as f64;
            let i = x as usize;
            let (a, b) = (table[i % table.len()], table[(i + 1) % table.len()]);
            out.push(strength * (a + (b - a) * (x - i as f64)));
        }
        from += length;
    }
    // /a/ of an adult male voice.
    for (f, bw) in [
        (730.0, 80.0),
        (1090.0, 100.0),
        (2440.0, 150.0),
        (3500.0, 200.0),
        (4500.0, 250.0),
    ] {
        let c = -(-TAU * bw * dt).exp();
        let b = 2.0 * (-PI * bw * dt).exp() * (TAU * f * dt).cos();
        let a = 1.0 - b - c;
        let (mut y1, mut y2) = (0.0, 0.0);
        for v in out.iter_mut() {
            let y = a * *v + b * y1 + c * y2;
            y2 = y1;
            y1 = y;
            *v = y;
        }
    }
    let peak = out.iter().fold(0.0f64, |p, v| p.max(v.abs()));
    let perturbation = |v: &[f64]| {
        v.windows(3)
            .map(|w| {
                let mean = w.iter().sum::<f64>() / 3.0;
                (w[1] - mean).abs() / mean
            })
            .sum::<f64>()
            / (v.len() - 2) as f64
    };
    let lengths: Vec<f64> = closures.windows(2).map(|w| w[1] - w[0]).collect();
    Voice {
        x: out.iter().map(|v| (0.4 * v / peak) as f32).collect(),
        jitter: perturbation(&lengths),
        shimmer: perturbation(&strengths),
    }
}

fn with_noise(x: &[f32], snr_db: f64, seed: u64) -> Vec<f32> {
    let rms = (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
    let mut rng = Lcg(seed);
    let amp = rms * 10f64.powf(-snr_db / 20.0);
    x.iter()
        .map(|v| (*v as f64 + amp * rng.normal()) as f32)
        .collect()
}

fn measure(x: &[f32], sr: u32) -> VoiceCycles {
    voice_cycles(x, sr, &analyze_voice(x, sr, &VoiceParams::default()))
}

/// `(jitter, shimmer)` as fractions.
fn values(c: &VoiceCycles, case: &str) -> (f64, f64) {
    let v = |v: Option<f32>| v.unwrap_or_else(|| panic!("{case}: {c:?}")) as f64;
    (v(c.jitter), v(c.shimmer))
}

#[test]
fn cycles_steady_voice_reads_zero() {
    // Periods that are not whole numbers of samples.
    for sr in [16_000u32, 44_100, 48_000] {
        for f0 in [82.3, 123.4, 217.7, 331.1] {
            let v = voice(sr, 1.0, |_| f0, 0.0, 0.0, 1);
            let c = measure(&v.x, sr);
            assert_eq!(c.measured, c.followed, "{sr} {f0}");
            let (j, s) = values(&c, "steady");
            assert!(j < 2e-4 && s < 1e-3, "{sr} {f0}: {j} {s}");
        }
    }
}

#[test]
fn cycles_pitch_glide_is_not_jitter() {
    for (a, b) in [(100.0, 300.0), (200.0, 120.0), (120.0, 150.0)] {
        let v = voice(16_000, 1.0, |t| a + (b - a) * t, 0.0, 0.0, 1);
        let (j, s) = values(&measure(&v.x, 16_000), "glide");
        assert!(j < 3e-4 && s < 3e-3, "{a} to {b} Hz: {j} {s}");
    }
}

#[test]
fn cycles_known_jitter_and_shimmer() {
    for f0 in [110.0, 210.0] {
        for (jitter, shimmer) in [(0.004, 0.0), (0.008, 0.03), (0.015, 0.06)] {
            let v = voice(16_000, 1.2, |_| f0, jitter, shimmer, 7);
            for snr in [None, Some(20.0), Some(15.0)] {
                let x = snr.map_or(v.x.clone(), |d| with_noise(&v.x, d, 9));
                let case = format!(
                    "{f0} Hz, noise {snr:?}, true {:.4} {:.4}",
                    v.jitter, v.shimmer
                );
                let (j, s) = values(&measure(&x, 16_000), &case);
                assert!((j - v.jitter).abs() < 0.12 * v.jitter + 3e-4, "{case}: {j}");
                // Jitter alone reads as up to 0.4% shimmer, with noise 20 dB
                // down as 0.7%, 15 dB down as 1.3%.
                let added = match snr {
                    None => 0.006,
                    Some(d) if d > 18.0 => 0.010,
                    Some(_) => 0.016,
                };
                assert!(
                    s > 0.9 * v.shimmer && s < 1.15 * v.shimmer + added,
                    "{case}: {s}"
                );
            }
        }
    }
}

/// The other "Formants up to" options measure other pitches the same way. The
/// same samples at `factor` times the sample rate are a voice with `factor`
/// times the pitch and formants, and the same jitter and shimmer.
#[test]
fn cycles_read_the_same_at_other_ceilings() {
    let v = voice(16_000, 1.2, |_| 110.0, 0.008, 0.03, 7);
    let (j0, s0) = values(&measure(&v.x, 16_000), "1");
    for factor in [0.5, 1.5, 2.0, 4.0] {
        let sr = (16_000.0 * factor) as u32;
        let track = analyze_voice(&v.x, sr, &VoiceParams::default().scaled(factor));
        let (j, s) = values(&voice_cycles(&v.x, sr, &track), &factor.to_string());
        assert!((j / j0 - 1.0).abs() < 0.05, "{factor}: jitter {j} ({j0})");
        assert!((s / s0 - 1.0).abs() < 0.05, "{factor}: shimmer {s} ({s0})");
    }
}

/// A rough voice reads too low, because its least regular cycles are left
/// out, but clearly higher than a normal one.
#[test]
fn cycles_rough_voice_reads_high() {
    for f0 in [110.0, 210.0] {
        let v = voice(16_000, 1.2, |_| f0, 0.03, 0.10, 7);
        let (j, s) = values(&measure(&v.x, 16_000), "rough");
        assert!(j > 0.01 && j < 1.1 * v.jitter, "{f0}: {j} ({})", v.jitter);
        assert!(s > 0.06 && s < 1.2 * v.shimmer, "{f0}: {s} ({})", v.shimmer);
    }
}

#[test]
fn cycles_without_a_clear_voice_have_no_values() {
    let v = voice(16_000, 1.0, |_| 120.0, 0.0, 0.0, 1);
    // Noise 5 dB below the voice, noise alone, 0.2 s of voice, nothing.
    let mut rng = Lcg(3);
    let noise: Vec<f32> = (0..16_000).map(|_| 0.1 * rng.normal() as f32).collect();
    for (x, case) in [
        (with_noise(&v.x, 5.0, 9), "loud noise"),
        (noise, "noise alone"),
        (v.x[..3_200].to_vec(), "short"),
        (Vec::new(), "empty"),
    ] {
        let c = measure(&x, 16_000);
        assert_eq!((c.jitter, c.shimmer), (None, None), "{case}: {c:?}");
    }
}

/// Enough clear cycles for a value, but most of the voice is not clear.
#[test]
fn cycles_mostly_unclear_voice_has_no_values() {
    let v = voice(16_000, 2.0, |_| 120.0, 0.0, 0.0, 1);
    let mut x = v.x.clone();
    x[12_800..].copy_from_slice(&with_noise(&v.x, 5.0, 9)[12_800..]);
    let c = measure(&x, 16_000);
    assert!(c.measured >= MIN_CYCLES && c.followed > 200, "{c:?}");
    assert_eq!((c.jitter, c.shimmer), (None, None), "{c:?}");
}
