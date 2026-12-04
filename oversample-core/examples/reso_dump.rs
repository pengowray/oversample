//! Write the app's resonator and FFT pictures of a sound as raw numbers, for
//! scoring outside Rust (`../batchi-extras/synth-scenes/reso_app.py`).
//!
//! `cargo run -p oversample-core --release --example reso_dump -- <in.f32> <sample rate> <out dir>`
//!
//! The input is mono 32-bit float samples, little-endian. Each output file is
//! `<name>.f32`: 1024 magnitudes per column (rows 0 to 1023 of 1025), columns
//! 128 samples apart.

use oversample_core::dsp::fft::compute_stft_columns;
use oversample_core::dsp::resonators::{
    compute_resonator_hybrid_columns, ResonatorAlphaMode as A, ResonatorHybridMode as H,
    ResonatorLayout,
};
use oversample_core::types::SpectrogramColumn;

fn write(dir: &str, name: &str, cols: &[SpectrogramColumn]) {
    let mut out = Vec::with_capacity(cols.len() * 1024 * 4);
    for c in cols {
        for m in &c.magnitudes[..1024] {
            out.extend_from_slice(&m.to_le_bytes());
        }
    }
    std::fs::write(format!("{dir}/{name}.f32"), out).expect("write output");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (path, rate, dir) = (
        &args[1],
        args[2].parse::<u32>().expect("sample rate"),
        &args[3],
    );
    let bytes = std::fs::read(path).expect("read input");
    let x: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let n = x.len() / 128;
    write(
        dir,
        "fft1024",
        &compute_stft_columns(&x, rate, 2048, 128, 0, n),
    );
    for bw in [20.0f32, 50.0, 100.0, 250.0, 600.0] {
        for (h, hn) in [
            (H::Off, "off"),
            (H::Clean, "clean"),
            (H::Adaptive, "adaptive"),
        ] {
            let cols = compute_resonator_hybrid_columns(
                &x,
                rate,
                2048,
                128,
                0,
                n,
                bw,
                A::ConstBandwidth,
                200.0,
                ResonatorLayout::Linear,
                None,
                h,
            );
            write(dir, &format!("bw{bw}_{hn}"), &cols);
        }
    }
    for q in [50.0f32, 200.0, 800.0] {
        for (h, hn) in [(H::Off, "off"), (H::Clean, "clean")] {
            let cols = compute_resonator_hybrid_columns(
                &x,
                rate,
                2048,
                128,
                0,
                n,
                20.0,
                A::ConstQ,
                q,
                ResonatorLayout::Linear,
                None,
                h,
            );
            write(dir, &format!("q{q}_{hn}"), &cols);
        }
    }
}
