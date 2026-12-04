//! Low-gain stretches in a TASCAM Portacapture X8 test recording (LEVEL 20),
//! checked against the times found by listening and by a separate script.
//! The steps are measured as the app does, with `StepSampler` on the channel
//! read in pieces.
//!
//! The recording is not in this repository. The test skips when it is missing.
//! It knows two files: the 16 s excerpt (the default) and the whole 369 s
//! recording it was cut from, told apart by length:
//!
//! ```text
//! cargo test -p oversample-core --release --test low_gain_x8 -- --ignored --nocapture
//! ```
//!
//! Set `X8_LOW_GAIN_FILE` to read another copy of it.

use oversample_core::audio::wav::{decode_segments, parse_wav_header};
use oversample_core::dsp::float_grid::{self, FloatGridVerdict};

mod common;

const DEFAULT: &str = "../batchi-extras/x8-low-gain/261202_0171_3-4_218s-234s.wav";

#[test]
#[ignore]
fn x8_low_gain_stretches() {
    let path = std::env::var("X8_LOW_GAIN_FILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| common::workspace_root().join(DEFAULT));
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!("skipping: {} not found", path.display());
        return;
    };
    let header = parse_wav_header(&bytes).unwrap();
    let all = decode_segments(&bytes, &header);
    let channels = header.channels as usize;
    let rate = header.sample_rate;
    let secs = |n: usize| n as f64 / rate as f64;

    let frames = all.len() / channels;
    let excerpt: [&[(f64, f64)]; 2] = [&[(4.51, 5.86), (10.60, 11.03), (11.50, 12.72)], &[]];
    let whole: [&[(f64, f64)]; 2] = [
        &[
            (222.51, 223.86),
            (228.60, 229.03),
            (229.50, 230.73),
            (365.39, 366.57),
            (367.28, 369.19),
        ],
        &[],
    ];
    let expected = if secs(frames) < 60.0 { excerpt } else { whole };
    // As in the app: a channel with one step is checked with channel 1's
    // two steps.
    let mut steps: Option<(f64, f64)> = None;
    for (ch, want) in expected.iter().enumerate() {
        let samples: Vec<f32> = all.iter().skip(ch).step_by(channels).copied().collect();
        let mut sampler = float_grid::StepSampler::new(samples.len() as u64);
        for piece in samples.chunks(1 << 19) {
            sampler.push(piece);
        }
        let grid = sampler.detect();
        println!(
            "channel {ch}: {:?} fine {:?} coarse {:?}",
            grid.verdict, grid.fine, grid.coarse
        );
        let found = match (grid.verdict, grid.fine, grid.coarse) {
            (FloatGridVerdict::TwoSteps, Some(f), Some(c)) => {
                println!("  step ratio {:.3} dB", grid.step_ratio_db().unwrap());
                steps = Some((f.step, c.step));
                float_grid::find_low_gain(&samples, rate, f.step, c.step)
            }
            (FloatGridVerdict::OneStep, Some(f), _) => {
                let (tf, tc) = steps.expect("channel 1 has two steps");
                assert!((f.step / tf - 1.0).abs() < 1e-3);
                float_grid::find_low_gain(&samples, rate, f.step, tc)
            }
            _ => Vec::new(),
        };
        let total: f64 = found.iter().map(|r| secs(r.len())).sum();
        println!("  {} stretches, {total:.2} s", found.len());
        for r in &found {
            println!("  {:.3} to {:.3} s", secs(r.start), secs(r.end));
        }
        assert_eq!(found.len(), want.len(), "channel {ch}");
        for (r, (t0, t1)) in found.iter().zip(want.iter()) {
            assert!(
                (secs(r.start) - t0).abs() <= 0.02,
                "channel {ch} start {}",
                secs(r.start)
            );
            assert!(
                (secs(r.end) - t1).abs() <= 0.02,
                "channel {ch} end {}",
                secs(r.end)
            );
        }
    }
}
