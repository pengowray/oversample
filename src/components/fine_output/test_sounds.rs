//! "Play tones" and "Play noise": sounds that fill the heard band, so that
//! the user hears where it is.

use leptos::prelude::*;
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;

/// "Play test tones" plays this many tones, rising from the lowest to the
/// highest frequency heard, so the user hears where the heard band sits.
const TONE_COUNT: usize = 8;
const TONE_MS: f64 = 140.0;
const TONE_GAP_MS: f64 = 30.0;
const TONE_FADE_MS: f64 = 10.0;
/// Peak level of the tones, of full scale 1.
const TONE_LEVEL: f32 = 0.2;
/// Tones are kept inside these, the frequencies people hear.
const TONE_MIN_HZ: f64 = 100.0;
const TONE_MAX_HZ: f64 = 20_000.0;

/// Whether any of the heard band `lo` to `hi` can be played as test tones.
fn test_tones_playable(lo: f64, hi: f64) -> bool {
    hi > TONE_MIN_HZ && lo < TONE_MAX_HZ
}

/// The tones for a heard band, equal musical steps apart. One tone when the
/// band is too narrow for steps.
fn test_tone_freqs(lo: f64, hi: f64, max_hz: f64) -> Vec<f64> {
    if !test_tones_playable(lo, hi) {
        return vec![];
    }
    let lo = lo.max(TONE_MIN_HZ);
    let hi = hi.min(TONE_MAX_HZ).min(max_hz).max(lo);
    if hi / lo < 1.02 {
        return vec![lo];
    }
    (0..TONE_COUNT)
        .map(|i| lo * (hi / lo).powf(i as f64 / (TONE_COUNT - 1) as f64))
        .collect()
}

/// Sine tones one after another, each faded in and out, at `rate` Hz.
fn test_tone_samples(freqs: &[f64], rate: f64) -> Vec<f32> {
    let n_tone = (TONE_MS / 1000.0 * rate) as usize;
    let n_gap = (TONE_GAP_MS / 1000.0 * rate) as usize;
    let n_fade = ((TONE_FADE_MS / 1000.0 * rate) as usize).max(1);
    let mut out = Vec::with_capacity(freqs.len() * (n_tone + n_gap));
    for &hz in freqs {
        for i in 0..n_tone {
            let edge = i.min(n_tone - 1 - i).min(n_fade) as f64 / n_fade as f64;
            let fade = 0.5 - 0.5 * (std::f64::consts::PI * edge).cos();
            let phase = std::f64::consts::TAU * hz * i as f64 / rate;
            out.push((phase.sin() * fade) as f32 * TONE_LEVEL);
        }
        out.extend(std::iter::repeat(0.0).take(n_gap));
    }
    out
}

/// "Play noise" lasts this long.
const NOISE_MS: f64 = 1200.0;
/// The noise is this many sine waves at once, equal musical steps apart
/// from the lowest to the highest frequency heard, so it has no sound
/// outside the heard band.
const NOISE_PARTS: usize = 96;

/// Noise that fills the heard band `lo` to `hi` (Hz) and nothing outside it,
/// faded in and out, at `rate` Hz. Empty when no part of the band can be
/// heard.
fn test_noise_samples(lo: f64, hi: f64, max_hz: f64, rate: f64) -> Vec<f32> {
    if !test_tones_playable(lo, hi) {
        return vec![];
    }
    let lo = lo.max(TONE_MIN_HZ);
    let hi = hi.min(TONE_MAX_HZ).min(max_hz).max(lo);
    let n = (NOISE_MS / 1000.0 * rate) as usize;
    let n_fade = ((TONE_FADE_MS / 1000.0 * rate) as usize).max(1);
    let mut sum = vec![0.0f64; n];
    // Each sine starts at its own phase, from a fixed sequence of numbers,
    // so the noise is the same every time.
    let mut seed: u32 = 0x9E37_79B9;
    for part in 0..NOISE_PARTS {
        let hz = lo * (hi / lo).powf((part as f64 + 0.5) / NOISE_PARTS as f64);
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let start = seed as f64 / u32::MAX as f64 * std::f64::consts::TAU;
        let step = std::f64::consts::TAU * hz / rate;
        for (i, v) in sum.iter_mut().enumerate() {
            *v += (start + step * i as f64).sin();
        }
    }
    let peak = sum.iter().fold(0.0f64, |m, v| m.max(v.abs())).max(1e-9);
    sum.iter()
        .enumerate()
        .map(|(i, v)| {
            let edge = i.min(n - 1 - i).min(n_fade) as f64 / n_fade as f64;
            let fade = 0.5 - 0.5 * (std::f64::consts::PI * edge).cos();
            (v / peak * fade) as f32 * TONE_LEVEL
        })
        .collect()
}

/// The two test sounds of the heard band.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TestSound {
    Tones,
    Noise,
}

thread_local! {
    /// The context of the test sound that is playing, and its number.
    static TONES: RefCell<(Option<web_sys::AudioContext>, u32)> = const { RefCell::new((None, 0)) };
}

fn stop_test_tones() {
    if let Some(ctx) = TONES.with(|t| t.borrow_mut().0.take()) {
        let _ = ctx.close();
    }
}

/// Play a test sound of the heard band `lo` to `hi` (Hz). It plays in a
/// context of its own, beside whatever the recording is playing.
fn play_test_sound(kind: TestSound, lo: f64, hi: f64) {
    stop_test_tones();
    let Ok(ctx) = crate::audio::context::new_context(48_000) else {
        return;
    };
    let rate = ctx.sample_rate() as f64;
    let samples = match kind {
        TestSound::Tones => test_tone_samples(&test_tone_freqs(lo, hi, rate * 0.45), rate),
        TestSound::Noise => test_noise_samples(lo, hi, rate * 0.45, rate),
    };
    if samples.is_empty() {
        let _ = ctx.close();
        return;
    }
    let started = (|| {
        let buffer = ctx.create_buffer(1, samples.len() as u32, rate as f32)?;
        buffer.copy_to_channel(&samples, 0)?;
        let source = ctx.create_buffer_source()?;
        source.set_buffer(Some(&buffer));
        source.connect_with_audio_node(&ctx.destination())?;
        source.start()
    })();
    if started.is_err() {
        let _ = ctx.close();
        return;
    }
    let _ = ctx.resume();
    let n = TONES.with(|t| {
        let mut t = t.borrow_mut();
        t.0 = Some(ctx);
        t.1 = t.1.wrapping_add(1);
        t.1
    });
    let ms = (samples.len() as f64 / rate * 1000.0) as i32 + 300;
    spawn_local(async move {
        crate::web_util::sleep_ms(ms).await;
        if TONES.with(|t| t.borrow().1) == n {
            stop_test_tones();
        }
    });
}

/// The row under each diagram: "Play tones" and "Play noise" for the heard
/// band, and "Reset".
pub(super) fn footer_row(
    heard: Signal<(f64, f64)>,
    is_default: Signal<bool>,
    reset_title: &'static str,
    on_reset: impl Fn() + 'static,
) -> impl IntoView {
    on_cleanup(stop_test_tones);
    let playable = move || {
        let (lo, hi) = heard.get();
        test_tones_playable(lo, hi)
    };
    view! {
        <div class="fine-out-row">
            {[
                (TestSound::Tones, "Play tones", "Plays 8 tones rising from the lowest to the highest frequency heard"),
                (TestSound::Noise, "Play noise", "Plays noise that fills the band from the lowest to the highest frequency heard"),
            ].map(|(kind, label, title)| view! {
                <button class="fine-out-btn"
                    disabled=move || !playable()
                    title=move || if playable() {
                        title
                    } else {
                        "The heard range is above 20 kHz, too high to hear"
                    }
                    on:click=move |_| {
                        let (lo, hi) = heard.get_untracked();
                        play_test_sound(kind, lo, hi);
                    }
                >{label}</button>
            }).collect_view()}
            <span class="fine-out-gap"></span>
            <button class="fine-out-btn"
                disabled=move || is_default.get()
                title=reset_title
                on:click=move |_| on_reset()
            >"Reset"</button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tones_rise_across_the_heard_band() {
        let f = test_tone_freqs(4_200.0, 5_100.0, 21_600.0);
        assert_eq!(f.len(), TONE_COUNT);
        assert!((f[0] - 4_200.0).abs() < 1e-6 && (f[TONE_COUNT - 1] - 5_100.0).abs() < 1e-6);
        assert!(f.windows(2).all(|w| w[1] > w[0]));
        // No band: 0 Hz to the top becomes 100 Hz to 20 kHz at most.
        let f = test_tone_freqs(0.0, 48_000.0, 21_600.0);
        assert!((f[0] - 100.0).abs() < 1e-6 && (f[TONE_COUNT - 1] - 20_000.0).abs() < 1e-6);
        // A band above hearing has no tones.
        assert!(test_tone_freqs(25_000.0, 40_000.0, 21_600.0).is_empty());
        assert_eq!(test_tone_freqs(3_000.0, 3_001.0, 21_600.0), vec![3_000.0]);
    }

    #[test]
    fn test_tone_samples_stay_under_the_level_and_start_and_end_silent() {
        let s = test_tone_samples(&[1_000.0, 2_000.0], 48_000.0);
        assert!(s.iter().all(|v| v.abs() <= TONE_LEVEL + 1e-6));
        assert_eq!(s[0], 0.0);
        assert_eq!(*s.last().unwrap(), 0.0);
        assert!(s.iter().any(|v| v.abs() > TONE_LEVEL * 0.9));
    }

    #[test]
    fn test_noise_fills_the_heard_band_at_the_test_level() {
        let s = test_noise_samples(2_500.0, 7_600.0, 21_600.0, 48_000.0);
        assert_eq!(s.len(), 57_600);
        let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak <= TONE_LEVEL + 1e-6 && peak > TONE_LEVEL * 0.9);
        assert_eq!(s[0], 0.0);
        assert!(test_noise_samples(25_000.0, 40_000.0, 21_600.0, 48_000.0).is_empty());
    }
}
