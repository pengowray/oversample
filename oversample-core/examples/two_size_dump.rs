//! Dumps the Dual FFT picture of a stretch of a recording, with the plain
//! 2048 and plain short pictures of the same columns, as raw little-endian
//! `f32` magnitudes, for looking at the combining rules outside the app.
//!
//! Run: `cargo run --release -p oversample-core --example two_size_dump --
//! <file.wav> <start s> <end s> <hop> <out prefix>`
//!
//! Writes `<prefix>.two`, `<prefix>.long` and `<prefix>.short` (columns one
//! after another, 1025 rows each; the short one has `short / 2 + 1` rows) and
//! prints the column count, the sample rate and the short window.

use std::io::Write;

use oversample_core::audio::loader::load_audio;
use oversample_core::dsp::fft::compute_centred_stft_columns;
use oversample_core::dsp::two_size::{compute_centred_two_size_columns, short_size_for_hop, LONG};
use oversample_core::types::SpectrogramColumn;

fn write(path: &str, cols: &[SpectrogramColumn]) {
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).expect("create"));
    for c in cols {
        for m in &c.magnitudes {
            out.write_all(&m.to_le_bytes()).expect("write");
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 6 {
        eprintln!("usage: two_size_dump <file.wav> <start s> <end s> <hop> <out prefix>");
        std::process::exit(2);
    }
    let bytes = std::fs::read(&args[1]).expect("read file");
    let audio = load_audio(&bytes).expect("decode");
    let sr = audio.sample_rate;
    let (t0, t1): (f64, f64) = (
        args[2].parse().expect("start"),
        args[3].parse().expect("end"),
    );
    let hop: usize = args[4].parse().expect("hop");
    let short = short_size_for_hop(hop);
    let first = (t0 * sr as f64 / hop as f64) as usize;
    let count = ((t1 - t0) * sr as f64 / hop as f64) as usize;
    let samples = &audio.samples[..];

    let two = compute_centred_two_size_columns(samples, sr, hop, short, first, count);
    let long = compute_centred_stft_columns(samples, sr, LONG, hop, first, count);
    let plain_short = compute_centred_stft_columns(samples, sr, short, hop, first, count);
    write(&format!("{}.two", args[5]), &two);
    write(&format!("{}.long", args[5]), &long);
    write(&format!("{}.short", args[5]), &plain_short);
    println!(
        "cols={} rate={} short={} first={}",
        two.len(),
        sr,
        short,
        first
    );
}
