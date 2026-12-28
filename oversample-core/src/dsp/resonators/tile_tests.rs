// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! The tiles' columns against those of [`compute_resonator_hybrid_columns`].

use super::*;

const RATE: u32 = 500_000;

/// Two sweeps, a steady tone that starts and ends, a click and noise.
fn sound() -> Vec<f32> {
    let rate = f64::from(RATE);
    let mut seed = 1u32;
    let mut out: Vec<f32> = (0..90_000)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = ((seed >> 16) as f64 / 65_536.0 - 0.5) * 2e-3;
            let t = i as f64 / rate;
            let sweep = (std::f64::consts::TAU * (95_000.0 * t - 100_000.0 * t * t)).sin();
            let fast = if (30_000..34_000).contains(&i) {
                let t = (i - 30_000) as f64 / rate;
                (std::f64::consts::TAU * (110_000.0 * t - 5e6 * t * t)).sin()
            } else {
                0.0
            };
            let tone = if (50_000..70_000).contains(&i) {
                (std::f64::consts::TAU * 86_300.0 * t).sin()
            } else {
                0.0
            };
            (0.3 * sweep + 0.3 * fast + 0.2 * tone + noise) as f32
        })
        .collect();
    out[78_000] = 1.0;
    out
}

fn columns(samples: &[f32], ask: &TileRequest) -> Vec<SpectrogramColumn> {
    let mut tile = ResonatorTile::new(samples.to_vec(), *ask);
    let mut out = Vec::new();
    loop {
        match tile.step() {
            Advance::Working => {}
            Advance::Column(c) => out.push(c),
            Advance::Done => break,
        }
    }
    assert_eq!(out.len(), tile.width());
    out
}

fn exact(samples: &[f32], ask: &TileRequest) -> Vec<SpectrogramColumn> {
    compute_resonator_hybrid_columns(
        samples,
        ask.sample_rate,
        ask.fft_size,
        ask.hop_size,
        ask.col_start,
        ask.col_count,
        ask.bandwidth_hz,
        ask.alpha_mode,
        ask.q,
        ask.layout,
        ask.freq_range,
        ask.hybrid,
    )
}

fn ask(hop: usize, range: Option<(f32, f32)>, hybrid: ResonatorHybridMode) -> TileRequest {
    TileRequest {
        sample_rate: RATE,
        fft_size: 512,
        hop_size: hop,
        col_start: 3_072 / hop,
        col_count: 80_000 / hop,
        bandwidth_hz: 200.0,
        alpha_mode: ResonatorAlphaMode::ConstBandwidth,
        q: 100.0,
        layout: ResonatorLayout::Linear,
        freq_range: range,
        hybrid,
    }
}

/// The differences in dB of the cells within `range_db` of the loudest, in
/// order of size, and how many of 1000 differ by more than 1 dB.
fn differences(a: &[SpectrogramColumn], b: &[SpectrogramColumn], range_db: f32) -> (f32, usize) {
    assert_eq!(a.len(), b.len());
    let cells = |c: &[SpectrogramColumn]| -> Vec<f32> {
        c.iter()
            .flat_map(|c| c.magnitudes.iter())
            .map(|m| 20.0 * m.max(1e-9).log10())
            .collect()
    };
    let (a, b) = (cells(a), cells(b));
    let top = b.iter().copied().fold(f32::MIN, f32::max);
    let mut off: Vec<f32> = a
        .iter()
        .zip(&b)
        .filter(|(_, b)| **b > top - range_db)
        .map(|(a, b)| (a - b).abs())
        .collect();
    off.sort_by(f32::total_cmp);
    let far = off.iter().filter(|d| **d > 1.0).count() * 1000 / off.len();
    (off[off.len() * 99 / 100], far)
}

#[test]
fn tiles_have_the_picture_of_the_whole_bank() {
    let samples = sound();
    use ResonatorHybridMode::*;
    for range in [Some((80_000.0, 94_000.0)), Some((85_000.0, 88_000.0)), None] {
        for hop in [32, 128, 512] {
            for hybrid in [Off, Clean, Adaptive] {
                let ask = ask(hop, range, hybrid);
                let (most, far) =
                    differences(&columns(&samples, &ask), &exact(&samples, &ask), 50.0);
                assert!(most < 1.2, "{range:?} hop {hop} {hybrid:?}: {most} dB");
            }
        }
    }
}

#[test]
fn log_rows_and_constant_q_have_it_too() {
    let samples = sound();
    for layout in [ResonatorLayout::Log, ResonatorLayout::Linear] {
        for hybrid in [ResonatorHybridMode::Off, ResonatorHybridMode::Clean] {
            let ask = TileRequest {
                layout,
                alpha_mode: ResonatorAlphaMode::ConstQ,
                ..ask(128, Some((60_000.0, 94_000.0)), hybrid)
            };
            let (most, far) = differences(&columns(&samples, &ask), &exact(&samples, &ask), 50.0);
            // Off by most round the click.
            assert!(most < 1.6, "{layout:?} {hybrid:?}: {most} dB");
        }
    }
}

#[test]
fn a_narrow_band_keeps_few_samples() {
    let (parts, rate) = Rate::choose(500_000.0, 14_000.0, 1_953.0, 257, 128, MOST_PARTS);
    assert!(rate.step >= 8, "{parts} parts, {rate:?}");
    // No band to thin out: the whole bank at the recording's rate.
    let (parts, rate) = Rate::choose(500_000.0, 250_000.0, 1_953.0, 257, 128, 1);
    assert_eq!((parts, rate), (1, Rate { step: 1, taps: 1 }));
}
