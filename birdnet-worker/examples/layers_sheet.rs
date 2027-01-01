//! What the fast echo separation network draws in a part of a recording, with one gain for the
//! file (top) and with the gain that the app uses (bottom), over a grey spectrogram.
//!
//! ```text
//! cargo run --release --example layers_sheet -- <out.ppm> <recording> <from s> <tiles / 4>
//! ```
//!
//! Lines are green, clicks yellow and echo violet. It prints the levels of both.

#[path = "../../src/source_layers/level.rs"]
#[allow(dead_code)]
mod level;

use birdnet_worker::source_layers::FastLayers;
use oversample_ipc::source_layers::{run_samples, COLUMNS, CONTEXT, HOP, PICTURES, ROWS, TILES};
use rustfft::num_complex::Complex;
use std::f32::consts::TAU;
use std::io::Write;

/// Rows of the sheet for each half: 2 rows of the network's pictures in one.
const HIGH: usize = ROWS / 2;
const COLORS: [[f32; 3]; 3] = [
    [80.0, 255.0, 120.0],
    [255.0, 225.0, 60.0],
    [190.0, 110.0, 255.0],
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let audio = oversample_core::audio::loader::load_audio(&std::fs::read(&args[1]).unwrap());
    let audio = audio.unwrap();
    let (sound, rate) = (&audio.samples[..], f64::from(audio.sample_rate));
    let runs: usize = args[3].parse().unwrap();
    let wide = runs * TILES * COLUMNS;
    let first = (args[2].parse::<f64>().unwrap() * rate) as usize / HOP * HOP;

    let model = concat!(env!("CARGO_MANIFEST_DIR"), "/../research/source-layers/");
    let model = std::fs::read(format!("{model}{}", oversample_ipc::source_layers::FILE)).unwrap();
    let net = FastLayers::load(&model).unwrap();

    let whole = || {
        sound
            .chunks(level::BLOCK)
            .filter(|b| b.len() * 2 >= level::BLOCK)
    };
    let rms = |b: &[f32]| (b.iter().map(|s| s * s).sum::<f32>() / b.len() as f32).sqrt();
    let one = whole().map(rms).fold(1e-9, f32::max);
    let levels: Vec<f32> = whole()
        .map(|b| level::Level::of(b).for_hiss(level::FAST_HISS))
        .collect();
    println!(
        "{}: one gain {:+.1} dB; levels from here {:.1?}",
        args[1].rsplit('/').next().unwrap(),
        -20.0 * one.log10(),
        levels
            .iter()
            .skip(first / level::BLOCK)
            .take(6)
            .collect::<Vec<_>>(),
    );

    let mut sheet = vec![[0u8; 3]; wide * (2 * HIGH + 6)];
    let grey = spectrogram(sound, first, wide);
    for (half, local) in [false, true].into_iter().enumerate() {
        for run in 0..runs {
            let from = (first + run * TILES * COLUMNS * HOP) as i64 - (CONTEXT * HOP) as i64;
            // Before the start: the sound after it, backwards.
            let at = |i: i64| sound.get((from + i).unsigned_abs() as usize);
            let mut x: Vec<f32> = (0..run_samples(TILES) as i64)
                .map(|i| at(i).copied().unwrap_or(0.0))
                .collect();
            if local {
                let level = |k: i64| levels.get(usize::try_from(k).ok()?).copied();
                level::apply(&mut x, from, one, level);
            } else {
                x.iter_mut().for_each(|s| *s /= one);
            }
            for (i, tile) in net.run(&x).unwrap().iter().enumerate() {
                let tile = oversample_ipc::pack::unpack_zeros(tile, PICTURES * ROWS * COLUMNS);
                for (y, c) in (0..HIGH).flat_map(|y| (0..COLUMNS).map(move |c| (y, c))) {
                    let column = (run * TILES + i) * COLUMNS + c;
                    let mut rgb = [f32::from(grey[y * wide + column]) * 0.5; 3];
                    for (p, color) in COLORS.iter().enumerate() {
                        let v = |r: usize| tile[(p * ROWS + 2 * y + r) * COLUMNS + c];
                        let share = f32::from(v(0).max(v(1))) / 255.0;
                        for (to, c) in rgb.iter_mut().zip(color) {
                            *to += (c - *to) * share;
                        }
                    }
                    let row = half * (HIGH + 6) + HIGH - 1 - y;
                    sheet[row * wide + column] = rgb.map(|v| v as u8);
                }
            }
        }
    }
    let mut out = std::fs::File::create(&args[0]).unwrap();
    write!(out, "P6 {wide} {} 255\n", sheet.len() / wide).unwrap();
    out.write_all(&sheet.concat()).unwrap();
}

/// 70 dB under the loudest sound of the part, in grey.
fn spectrogram(sound: &[f32], first: usize, wide: usize) -> Vec<u8> {
    let n = 2 * HIGH;
    let fft = rustfft::FftPlanner::new().plan_fft_forward(n);
    let mut out = vec![0.0f32; HIGH * wide];
    for c in 0..wide {
        let at = |i: usize| {
            sound
                .get((first + c * HOP + i).wrapping_sub(n / 2))
                .copied()
        };
        let hann = |i: usize| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos();
        let mut z: Vec<Complex<f32>> = (0..n)
            .map(|i| Complex::new(at(i).unwrap_or(0.0) * hann(i), 0.0))
            .collect();
        fft.process(&mut z);
        for y in 0..HIGH {
            out[y * wide + c] = 10.0 * (z[y].norm_sqr() + 1e-12).log10();
        }
    }
    // Without the rumble.
    let top = out[HIGH / 50 * wide..]
        .iter()
        .copied()
        .fold(-120.0, f32::max);
    let byte = |v: &f32| ((v - top + 70.0) / 70.0 * 255.0).clamp(0.0, 255.0) as u8;
    out.iter().map(byte).collect()
}
