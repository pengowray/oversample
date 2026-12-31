//! The figures of every call in recordings, one JSON object for each call.
//!
//! Build: `cargo build --release -p oversample-core --example call_figures`
//! Run:   `target/release/examples/call_figures [--from S] [--secs S] file.wav ...`
//!
//! Reads the first channel. Scored against the bat book by
//! `research/call-figures/score.py`.

use oversample_core::audio::loader;
use oversample_core::dsp::call_shape::calls_in;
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
                    let band = PulseBand {
                        lo_hz: 10_000.0,
                        hi_hz: rate as f32 / 2.0,
                    };
                    let began = std::time::Instant::now();
                    let calls = calls_in(part, rate, band);
                    let took = began.elapsed().as_secs_f64();
                    for c in &calls {
                        println!("{}", json!({ "file": path, "rate": rate, "call": c }));
                    }
                    eprintln!("{path}: {} calls in {took:.2} s", calls.len());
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
