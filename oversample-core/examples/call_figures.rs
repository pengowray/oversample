//! The figures of every call in recordings, one JSON object for each call.
//!
//! Build: `cargo build --release -p oversample-core --example call_figures`
//! Run:   `target/release/examples/call_figures [--from S] [--secs S] file.wav ...`
//!
//! Reads the first channel. `kind` is what the call detector takes the sound for
//! (none under its band). Scored against the bat book by
//! `research/call-figures/score.py`.

use oversample_core::audio::loader;
use oversample_core::dsp::call_detect::{scan_params_for, CallScanParams, SearchSettings};
use oversample_core::dsp::call_shape::sequence::Sequence;
use oversample_core::dsp::call_shape::{calls_in, CallSettings};
use oversample_core::dsp::pulse_find::PulseBand;
use serde_json::json;

fn main() {
    let (mut from, mut secs) = (0.0f64, f64::MAX);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--from" => from = args.next().and_then(|v| v.parse().ok()).unwrap_or(from),
            "--secs" => secs = args.next().and_then(|v| v.parse().ok()).unwrap_or(secs),
            path => match read(path) {
                Ok((samples, rate)) => {
                    let at = |s: f64| ((s * f64::from(rate)) as usize).min(samples.len());
                    let part = samples[at(from)..at(from + secs)].to_vec();
                    let is_lossy = path.ends_with(".mp3") || path.ends_with(".ogg");
                    let params = CallScanParams::default();
                    let params = scan_params_for(&part, rate, is_lossy, &params);
                    let seen = PulseBand {
                        lo_hz: 10_000.0,
                        hi_hz: rate as f32 / 2.0,
                    };
                    let settings = CallSettings::new(SearchSettings::new(&params), seen, rate);
                    let began = std::time::Instant::now();
                    let calls = calls_in(part, rate, &settings);
                    let took = began.elapsed().as_secs_f64();
                    for c in &calls {
                        println!("{}", json!({ "file": path, "rate": rate, "call": c }));
                    }
                    let groups = Sequence::of(&calls).groups;
                    let size = |g| groups.of.iter().filter(|o| **o == Some(g)).count();
                    let sizes: Vec<usize> = (0..groups.count).map(size).collect();
                    eprintln!(
                        "{path}: {} calls in {took:.2} s, in groups of {sizes:?}",
                        calls.len()
                    );
                }
                Err(e) => eprintln!("{path}: {e}"),
            },
        }
    }
}

fn read(path: &str) -> Result<(Vec<f32>, u32), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let audio = loader::load_audio(&bytes)?;
    let raw = audio.source.read_region(
        oversample_core::audio::source::ChannelView::Channel(0),
        0,
        audio.source.total_samples() as usize,
    );
    Ok((raw, audio.sample_rate))
}
