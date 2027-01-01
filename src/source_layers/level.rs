//! How loud the sound is that the networks get.
//!
//! They read absolute levels. In the scenes that they learned from, the loudest stretch has an
//! RMS of about 1 and the noise is far under it. One gain for a whole file leaves out the quiet
//! parts of a recording that is loud somewhere else: nothing was drawn for bat calls of −72 dB,
//! because someone touched the recorder two minutes later. So quiet parts get more: the gain
//! that brings the loudest of the blocks around them to an RMS of 1, or the hiss to the
//! network's limit if that is less. With still more, the networks draw the hiss as faint lines and echo.
//! No part gets less than the gain for the file. To compare the two on a recording:
//! `birdnet-worker/examples/layers_sheet.rs`.
//!
//! The gain depends only on the place in the file, never on the tile, so that tiles join up.

use realfft::RealFftPlanner;

/// Samples in a block.
pub const BLOCK: usize = 32_768;
/// How far the blocks around a moment count, in blocks: one this far away no longer does.
const REACH: i64 = 9;
/// The most that a quiet part is raised over the loudest part of the file, in dB.
const RANGE: f32 = 54.0;
/// The gain changes by at most this many dB in a block.
const SLOPE: f32 = RANGE / REACH as f32;
/// The most hiss for the fast network: the level in one row of a transform of [`WINDOW`] samples,
/// after the gain, in dB. At −55, fewer of the quiet calls and echoes were drawn. At −50, hiss was
/// drawn in none of 13 recordings but one of a toaster's electric buzz.
pub const FAST_HISS: f32 = -50.0;
/// For the large network, which draws quieter sounds: at −50, bands of hiss were echo.
pub const BEST_HISS: f32 = -62.0;
/// Rows this many dB under the loudest ones have no sound: a file's upper rows after MP3, or
/// when it was made at a lower sample rate.
const EMPTY: f32 = 40.0;
/// That of the networks' input.
const WINDOW: usize = 512;
/// Samples from one transform to the next.
const STEP: usize = 1024;
/// Under this share of the sample rate, sound is rumble: wind, handling, traffic. It has most of
/// the power in many bat recordings, and the networks draw little of it.
const RUMBLE: f32 = 0.01;

/// How loud a block is, in dB. Silence: negative infinity.
#[derive(Clone, Copy, Debug)]
pub struct Level {
    rms: f32,
    hiss: f32,
}

impl Level {
    pub fn of(samples: &[f32]) -> Self {
        Self {
            rms: db(rms_over_rumble(samples)),
            hiss: hiss(samples),
        }
    }

    /// What the gain takes away when it brings hiss to `most_hiss` at most.
    pub fn for_hiss(self, most_hiss: f32) -> f32 {
        self.rms.max(self.hiss - most_hiss)
    }
}

fn db(rms: f32) -> f32 {
    20.0 * rms.log10()
}

fn rms_over_rumble(samples: &[f32]) -> f32 {
    let keep = 1.0 / (1.0 + std::f32::consts::TAU * RUMBLE);
    let first = samples.first().copied().unwrap_or(0.0);
    // Two filters of one pole. The start is as if the first sample had been there before.
    let (mut x0, mut y0, mut z0) = (first, 0.0, 0.0);
    let mut sum = 0.0f64;
    for &x in samples {
        let y = keep * (y0 + x - x0);
        z0 = keep * (z0 + y - y0);
        (x0, y0) = (x, y);
        sum += f64::from(z0 * z0);
    }
    (sum / samples.len().max(1) as f64).sqrt() as f32
}

/// The level of steady sound in the middle one of the rows with sound. A row's level is its median
/// over time, because calls are short.
fn hiss(samples: &[f32]) -> f32 {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
    let mut out = fft.make_output_vec();
    let mut rows = vec![Vec::new(); WINDOW / 2];
    let turn = std::f32::consts::TAU / WINDOW as f32;
    let hann: Vec<f32> = (0..WINDOW)
        .map(|i| 0.5 - 0.5 * (i as f32 * turn).cos())
        .collect();
    for part in samples.windows(WINDOW).step_by(STEP) {
        let mut x: Vec<f32> = part.iter().zip(&hann).map(|(x, h)| x * h).collect();
        if fft.process(&mut x, &mut out).is_ok() {
            for (row, v) in rows.iter_mut().zip(&out[1..]) {
                row.push(v.norm_sqr());
            }
        }
    }
    let at = |v: &mut Vec<f32>, share: f32| {
        let at = (v.len() as f32 * share) as usize;
        (at < v.len()).then(|| *v.select_nth_unstable_by(at, f32::total_cmp).1)
    };
    let mut levels: Vec<f32> = rows.iter_mut().filter_map(|row| at(row, 0.5)).collect();
    let loud = at(&mut levels, 0.9).unwrap_or(0.0);
    levels.retain(|&power| power > loud * 10f32.powf(-EMPTY / 10.0));
    // A sine of 1 has 0 dB.
    let unit = (WINDOW as f32 / 4.0).powi(2);
    at(&mut levels, 0.5).map_or(f32::NEG_INFINITY, |power| 10.0 * (power / unit).log10())
}

/// The blocks whose levels [`apply`] asks for.
pub fn blocks_for(from: i64, len: usize) -> std::ops::RangeInclusive<i64> {
    let block = |at: i64| (at - BLOCK as i64 / 2).div_euclid(BLOCK as i64);
    block(from) - REACH..=block(from + len as i64) + 1 + REACH
}

/// Brings `samples` to the level for the networks. They start at sample `from` of the file.
/// `loudest`: the RMS of the file's loudest block. `level`: [`Level::for_hiss`] by the
/// block's number, `None` outside the file.
pub fn apply(samples: &mut [f32], from: i64, loudest: f32, level: impl Fn(i64) -> Option<f32>) {
    let block = BLOCK as i64;
    let loudest = db(loudest);
    // The level around the middle of a block.
    let around = |k: i64| {
        (k - REACH..=k + REACH)
            .filter_map(|other| Some(level(other)? - SLOPE * (other - k).abs() as f32))
            .fold(loudest - RANGE, f32::max)
            .min(loudest)
    };
    let middle = |k: i64| k * block + block / 2;
    let mut k = (from - block / 2).div_euclid(block);
    let mut ends = (around(k), around(k + 1));
    for (i, s) in samples.iter_mut().enumerate() {
        let at = from + i as i64;
        if at >= middle(k + 1) {
            k += 1;
            ends = (ends.1, around(k + 1));
        }
        let share = (at - middle(k)) as f32 / block as f32;
        let level = ends.0 + (ends.1 - ends.0) * share;
        // Silence everywhere has no level.
        if level.is_finite() {
            *s *= 10f32.powf(-level / 20.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise of about `rms`, the same each time.
    fn noise(rms: f32, len: usize) -> Vec<f32> {
        let mut seed = 1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
        };
        (0..len).map(|_| next() * rms * 3f32.sqrt()).collect()
    }

    fn tone(every: f32, amplitude: f32, len: usize) -> Vec<f32> {
        let turn = std::f32::consts::TAU / every;
        (0..len)
            .map(|i| amplitude * (i as f32 * turn).sin())
            .collect()
    }

    fn levels(sound: &[f32]) -> Vec<f32> {
        let level = |b: &[f32]| Level::of(b).for_hiss(FAST_HISS);
        sound.chunks(BLOCK).map(level).collect()
    }

    fn raised(sound: &[f32], from: usize, len: usize) -> Vec<f32> {
        let levels = levels(sound);
        let rms = |b: &[f32]| (b.iter().map(|s| s * s).sum::<f32>() / b.len() as f32).sqrt();
        let loudest = sound.chunks(BLOCK).map(rms).fold(0.0, f32::max);
        let mut part = sound[from..from + len].to_vec();
        let level = |k: i64| levels.get(usize::try_from(k).ok()?).copied();
        apply(&mut part, from as i64, loudest, level);
        part
    }

    #[test]
    fn rumble_is_left_out_of_the_level() {
        let mut sound = tone(6.0, 0.001, BLOCK);
        let quiet = Level::of(&sound).for_hiss(FAST_HISS);
        for (s, r) in sound.iter_mut().zip(tone(1900.0, 0.03, BLOCK)) {
            *s += r;
        }
        assert!((Level::of(&sound).for_hiss(FAST_HISS) - quiet).abs() < 1.0);
    }

    #[test]
    fn hiss_is_not_raised_to_the_level_of_calls() {
        let mut sound = noise(1e-4, 40 * BLOCK);
        sound[..BLOCK].iter_mut().for_each(|s| *s *= 5e3);
        let out = raised(&sound, 29 * BLOCK, BLOCK);
        assert!((hiss(&out) - FAST_HISS).abs() < 1.0, "{}", hiss(&out));
    }

    /// Steady tones in most rows can look like hiss.
    #[test]
    fn no_part_gets_less_than_the_gain_for_the_file() {
        let sound = noise(0.5, 4 * BLOCK);
        let out = raised(&sound, BLOCK, BLOCK);
        assert!((db(rms_over_rumble(&out)) - db(1.0)).abs() < 1.0);
    }

    /// As in a file made at a third of its sample rate.
    #[test]
    fn rows_without_sound_are_not_hiss() {
        let mut sound = noise(0.01, BLOCK);
        let all = hiss(&sound);
        for _ in 0..40 {
            let mut before = 0.0;
            for s in &mut sound {
                before += 0.5 * (*s - before);
                *s = before;
            }
        }
        assert!(all - hiss(&sound) < 45.0, "{all} {}", hiss(&sound));
    }

    #[test]
    fn a_quiet_call_is_raised_when_a_loud_sound_is_far_away() {
        let mut sound = noise(1e-5, 40 * BLOCK);
        let call = BLOCK + 9_000..BLOCK + 10_000;
        for (s, c) in sound[call.clone()].iter_mut().zip(tone(6.0, 2.5e-4, 1000)) {
            *s += c;
        }
        for s in &mut sound[35 * BLOCK..36 * BLOCK] {
            *s *= 5e4;
        }
        let peak = |x: &[f32]| db(x.iter().fold(0.0, |m, s| s.abs().max(m)));
        let out = raised(&sound, call.start, call.len());
        assert!(peak(&out) - peak(&sound[call]) > 35.0);
        // The loud sound has an RMS of about 1, or less where its hiss has the limit.
        assert!(db(rms_over_rumble(&raised(&sound, 35 * BLOCK, BLOCK))) < 1.0);
    }

    /// Neighbouring tiles read the same sound for their edges, and must get the same.
    #[test]
    fn the_gain_does_not_depend_on_where_the_samples_start() {
        let mut sound = noise(1e-4, 12 * BLOCK);
        sound[6 * BLOCK..7 * BLOCK]
            .iter_mut()
            .for_each(|s| *s *= 300.0);
        let (a, b) = (
            raised(&sound, 50_000, 90_000),
            raised(&sound, 70_000, 90_000),
        );
        for (a, b) in a[20_000..].iter().zip(&b) {
            assert!((a - b).abs() <= a.abs() * 1e-4);
        }
    }

    #[test]
    fn silence_stays_silent() {
        assert!(raised(&vec![0.0; 2 * BLOCK], 0, BLOCK)
            .iter()
            .all(|&s| s == 0.0));
    }
}
