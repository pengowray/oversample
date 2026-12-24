//! Recognises recordings made by the firmware of the Pipistrelle family of
//! bat detectors (Phil Atkin, Omenie): **Pipistrelle**, **Pipmini**,
//! **Pipnano**, **Pippyg**, the **Pipistrelle USB Microphone** and
//! **Batsynth**.
//!
//! The firmware reads the RP2040's 12-bit converter at 384 kHz and filters
//! the readings with whole-number arithmetic: a low cut, then a filter that
//! lowers a noisy band near 24 kHz. The result is a 16-bit sample, and its
//! lowest 4 bits are what the filter's arithmetic leaves there.
//!
//! The filter has no other input than the readings. So after any sample only
//! some next samples are possible, about 14 steps apart: one for each reading.
//! The test looks for a state of the filter from which readings exist that
//! give the recorded samples exactly. For another recorder's file every
//! state fails within some 15 samples; for these devices one state goes on to
//! the end of the piece.
//!
//! Two releases of the filter are known:
//!
//! - Version 8.02 and the published source of the USB microphone
//!   (`analog_microphone.hpp`), which uses the 12 dB setting of `filterInit`.
//!   All 44 known recordings of 1 s or more match it, from the USB
//!   microphone and Pippyg.
//! - Version 10 (17 September 2026), read from the compiled
//!   `pipistrelle-usb-microphone_v10_17_09_26.uf2`: a low cut in two stages
//!   and other constants. Pippyg, Pippyg Mic, Pipmini and Pipnano of that
//!   version have the same constants. No recording from it was available.

use super::firmware_test::{Unfit, MAX_WINDOWS, MIN_SAMPLES, WARMUP, WINDOW};
use crate::measure::{finish, NoPause, Pace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    V8,
    V10,
}

impl Release {
    pub const ALL: [Release; 2] = [Release::V8, Release::V10];

    /// The version as the user reads it.
    pub fn name(self) -> &'static str {
        match self {
            Release::V8 => "8.02 or earlier",
            Release::V10 => "10",
        }
    }

    /// `kib0`, `kib1`, `kib2` and `kia2`, in 1/8192.
    fn constants(self) -> [i64; 4] {
        match self {
            Release::V8 => [7_460, -13_042, 6_656, 5_924],
            Release::V10 => [7_227, -12_284, 6_469, 5_505],
        }
    }
}

/// The filter's memory between two samples. Readings are counted from the
/// middle of the converter's range, 2048.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    /// The low cut's one or two stages.
    low: [i64; 2],
    /// The last two values that went into the band filter.
    x1: i64,
    x2: i64,
}

impl State {
    /// The low cut's output for one reading, and the state after it.
    fn low_cut(self, release: Release, reading: i64) -> (i64, State) {
        let [mut a, mut b] = self.low;
        let x = match release {
            Release::V8 => {
                let out = (reading << 16) - a;
                a += out >> 4;
                out >> 12
            }
            Release::V10 => {
                let first = (reading << 6) - a;
                a += (first * 603) >> 12;
                let second = (first & !3) - b;
                b += (second * 603) >> 12;
                second >> 2
            }
        };
        let next = State {
            low: [a, b],
            x1: x,
            x2: self.x1,
        };
        (x, next)
    }

    /// The reading, not yet rounded, for which the low cut gives `x`.
    fn reading_for(self, release: Release, x: f64) -> f64 {
        let [a, b] = self.low;
        match release {
            Release::V8 => (x * 4_096.0 + a as f64) / 65_536.0,
            Release::V10 => (x * 4.0 + (a + b) as f64) / 64.0,
        }
    }
}

/// The part of the band filter's sum that does not depend on the new reading.
fn carried(k: [i64; 4], s: State, y1: i64, y2: i64) -> i64 {
    k[1] * (s.x1 - y1) + k[2] * s.x2 - k[3] * y2
}

/// The firmware's filter: 12-bit readings (0 to 4095) to 16-bit samples.
pub fn firmware_samples(release: Release, readings: &[i32]) -> Vec<i32> {
    let k = release.constants();
    let (mut s, mut y1, mut y2) = (State::default(), 0, 0);
    let one = |&reading: &i32| {
        let sum = carried(k, s, y1, y2);
        let (x, next) = s.low_cut(release, i64::from(reading) - 2_048);
        let y = (k[0] * x + sum) >> 13;
        (s, y2, y1) = (next, y1, y);
        y.clamp(-32_767, 32_767) as i32
    };
    readings.iter().map(one).collect()
}

/// Samples before a start that are used to estimate the filter's state.
const HISTORY: usize = 400;
/// Samples in which the state may still differ a little from the true one:
/// the low cut forgets a difference with time.
const SETTLE: usize = 400;
/// How far a sample may be from the recorded one until then.
const SETTLE_STEPS: i64 = 3;
/// Samples after that which must all be exact for a match.
pub const EXACT_RUN: usize = 1_000;
/// Fewest samples that differ from the one before, in those. Silence is what
/// the filter gives for a reading that never changes, so it shows nothing.
const FEWEST_CHANGES: usize = 100;
/// Samples from one start to the next, when a start failed.
const NEXT_START: usize = 512;
/// Most states followed at a time, after the first few samples.
const MOST_STATES: usize = 32;

/// The states that the filter may be in before sample `start`. The band
/// filter can be undone, to about one step. Undoing version 10's low cut from
/// a wrong second stage gives readings that drift, and the converter's do not:
/// the drift tells what the stage was.
fn start_states(release: Release, y: &[i64], start: usize) -> Vec<State> {
    let k = release.constants().map(|k| k as f64);
    let (mut x1, mut x2) = (0.0f64, 0.0f64);
    let part = 603.0 / 4_096.0;
    let (mut a, mut b, mut halves) = (0.0f64, 0.0f64, [0.0f64; 2]);
    let from = start - HISTORY + 2;
    let half = (start - from) / 2;
    for n in from..start {
        let (y0, y1, y2) = (y[n] as f64, y[n - 1] as f64, y[n - 2] as f64);
        let x = ((y0 + 0.5) * 8_192.0 - k[1] * (x1 - y1) - k[2] * x2 + k[3] * y2) / k[0];
        (x2, x1) = (x1, x);
        // The firmware drops 2 bits in each of two places: 1.5 on average.
        let second = 4.0 * x + 1.5;
        let first = second + b + 1.5;
        halves[usize::from(n - from >= half)] += first + a;
        b += second * part;
        a += first * part;
    }
    let drift = (halves[1] - halves[0]) / (half * half) as f64;
    b -= drift / part;
    let (x1, x2) = (x1.round() as i64, x2.round() as i64);
    let near = |low: [i64; 2]| {
        [-1, 0, 1].map(|off| State {
            low,
            x1: x1 + off,
            x2,
        })
    };
    match release {
        // A whole reading more in `low` is one more in every reading.
        Release::V8 => (0..32).flat_map(|i| near([i << 11, 0])).collect(),
        Release::V10 => {
            let b = b.round() as i64;
            (-96..=96)
                .flat_map(|j| (0..8).map(move |i| [i * 8, b + j * 8]))
                .flat_map(near)
                .collect()
        }
    }
}

/// Follow the states that give the samples from `start` on. The samples given
/// exactly after [`SETTLE`], and how many of them differ from the one before.
fn follow(release: Release, y: &[i64], start: usize) -> (usize, usize) {
    let k = release.constants();
    let mut states: Vec<(State, f32)> = start_states(release, y, start)
        .into_iter()
        .map(|s| (s, 0.0))
        .collect();
    let mut next = Vec::new();
    let (mut exact, mut changes) = (0, 0);
    for n in start..y.len() {
        let settled = n - start >= SETTLE;
        let allowed = if settled { 0 } else { SETTLE_STEPS };
        next.clear();
        for &(s, cost) in &states {
            let sum = carried(k, s, y[n - 1], y[n - 2]);
            let x = ((y[n] * 8_192 + 4_096 - sum) as f64) / k[0] as f64;
            let nearest = s.reading_for(release, x).round() as i64;
            for reading in nearest - 1..=nearest + 1 {
                let (x, after) = s.low_cut(release, reading);
                let off = (((k[0] * x + sum) >> 13) - y[n]).abs();
                if off <= allowed {
                    // The same reading range for all, so that states that
                    // have become the same are found.
                    let whole = match release {
                        Release::V8 => after.low[0] >> 16 << 16,
                        Release::V10 => after.low[0] >> 6 << 6,
                    };
                    let mut after = after;
                    after.low[0] -= whole;
                    next.push((after, cost * 0.98 + off as f32));
                }
            }
        }
        if next.is_empty() {
            break;
        }
        next.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        next.dedup_by(|a, b| a.0 == b.0);
        if n - start > 4 && next.len() > MOST_STATES {
            next.sort_by(|a, b| a.1.total_cmp(&b.1));
            next.truncate(MOST_STATES);
        }
        std::mem::swap(&mut states, &mut next);
        if settled {
            exact += 1;
            changes += usize::from(y[n] != y[n - 1]);
        }
    }
    (exact, changes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipistrelleVerdict {
    /// This release's filter gives the samples exactly.
    Match(Release),
    NoMatch,
    /// Skipped, and why.
    NotApplicable(Unfit),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PipistrelleResult {
    pub verdict: PipistrelleVerdict,
    /// Pieces of the audio that were tested.
    pub pieces: usize,
    /// Pieces left out because their samples hardly change.
    pub silent_pieces: usize,
    /// Pieces with at least [`EXACT_RUN`] exact samples in a row.
    pub matching_pieces: usize,
    /// The most samples in a row that the filter gives exactly.
    pub longest_run: usize,
}

/// Test samples from -1 to 1 of one channel, never a mix: a mean of two
/// channels has other values than the firmware wrote. The sample rate does
/// not matter, so a file with a changed rate is recognised too.
pub async fn detect_with(
    samples: &[f32],
    bits_per_sample: u16,
    is_float: bool,
    pace: &impl Pace,
) -> Option<PipistrelleResult> {
    let mut result = PipistrelleResult {
        verdict: PipistrelleVerdict::NoMatch,
        pieces: 0,
        silent_pieces: 0,
        matching_pieces: 0,
        longest_run: 0,
    };
    let unfit = |why, result| {
        Some(PipistrelleResult {
            verdict: PipistrelleVerdict::NotApplicable(why),
            ..result
        })
    };
    if is_float || bits_per_sample != 16 {
        return unfit(Unfit::Format, result);
    }
    if samples.len() < MIN_SAMPLES {
        return unfit(Unfit::TooShort, result);
    }

    let usable = samples.len() - WARMUP - WINDOW;
    let count = MAX_WINDOWS.min(1 + usable / WINDOW);
    let stride = if count > 1 { usable / (count - 1) } else { 0 };
    let mut pieces: Vec<Vec<i64>> = Vec::with_capacity(count);
    for i in 0..count {
        let start = WARMUP + i * stride;
        let piece: Vec<i64> = samples[start - HISTORY..start + WINDOW]
            .iter()
            .map(|&s| (f64::from(s) * 32_768.0).round() as i64)
            .collect();
        if piece.windows(2).filter(|w| w[0] != w[1]).count() < FEWEST_CHANGES {
            result.silent_pieces += 1;
        } else {
            pieces.push(piece);
        }
    }
    result.pieces = pieces.len();
    if pieces.is_empty() {
        return unfit(Unfit::Silent, result);
    }

    for release in Release::ALL {
        for piece in &pieces {
            let mut start = HISTORY;
            while start + SETTLE + EXACT_RUN <= piece.len() {
                pace.rest().await?;
                let (exact, changes) = follow(release, piece, start);
                if changes >= FEWEST_CHANGES {
                    result.longest_run = result.longest_run.max(exact);
                    if exact >= EXACT_RUN {
                        result.matching_pieces += 1;
                        break;
                    }
                }
                start += NEXT_START;
            }
        }
        if result.matching_pieces > 0 {
            result.verdict = PipistrelleVerdict::Match(release);
            break;
        }
    }
    Some(result)
}

pub fn detect(samples: &[f32], bits_per_sample: u16, is_float: bool) -> PipistrelleResult {
    finish(detect_with(samples, bits_per_sample, is_float, &NoPause)).expect("NoPause never ends")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random(state: &mut u32) -> f64 {
        *state ^= *state << 13;
        *state ^= *state >> 17;
        *state ^= *state << 5;
        f64::from(*state) / f64::from(u32::MAX)
    }

    /// Readings with a hum, noise of a few steps and a call every 20 ms.
    fn readings(n: usize) -> Vec<i32> {
        let mut state = 2_463_534_242;
        (0..n)
            .map(|i| {
                let t = i as f64 / 384_000.0;
                let noise = (0..4).map(|_| random(&mut state) - 0.5).sum::<f64>() * 6.0;
                let hum = 30.0 * (t * 6.283 * 50.0).sin();
                let into = t % 0.02;
                let call = if into < 0.004 {
                    400.0 * (6.283 * (60_000.0 * into - 5e6 * into * into)).sin()
                } else {
                    0.0
                };
                (2_040.0 + hum + noise + call).round().clamp(0.0, 4_095.0) as i32
            })
            .collect()
    }

    fn audio(samples: &[i32]) -> Vec<f32> {
        samples.iter().map(|&y| y as f32 / 32_768.0).collect()
    }

    #[test]
    fn both_releases_are_recognised() {
        for release in Release::ALL {
            let y = audio(&firmware_samples(release, &readings(80_000)));
            let r = detect(&y, 16, false);
            assert_eq!(r.verdict, PipistrelleVerdict::Match(release), "{r:?}");
            assert_eq!((r.pieces, r.matching_pieces), (6, 6), "{r:?}");
            assert!(r.longest_run >= 5_000, "{r:?}");
        }
    }

    #[test]
    fn one_changed_sample_ends_a_run() {
        let mut y = firmware_samples(Release::V8, &readings(4_000));
        y[2_500] += 1;
        let y: Vec<i64> = y.into_iter().map(i64::from).collect();
        let (exact, _) = follow(Release::V8, &y, 1_000);
        assert_eq!(exact, 2_500 - 1_000 - SETTLE);
    }

    #[test]
    fn lost_samples_and_clipping_leave_the_other_parts_recognised() {
        let mut y = firmware_samples(Release::V8, &readings(80_000));
        for start in (3_000..70_000).step_by(6_000) {
            y.drain(start..start + 40);
        }
        let r = detect(&audio(&y), 16, false);
        assert_eq!(r.verdict, PipistrelleVerdict::Match(Release::V8), "{r:?}");
    }

    #[test]
    fn other_recordings_do_not_match() {
        let mut state = 987_654_321;
        let noise: Vec<f32> = (0..80_000)
            .map(|_| ((random(&mut state) - 0.5) * 600.0).round() as f32 / 32_768.0)
            .collect();
        // The same 12-bit readings, stored without the filter and with 4
        // empty bits, and the filter's result at another level.
        let readings = readings(80_000);
        let padded: Vec<i32> = readings.iter().map(|v| (v - 2_048) * 16).collect();
        let louder: Vec<i32> = firmware_samples(Release::V8, &readings)
            .iter()
            .map(|&y| (f64::from(y) * 1.3).round() as i32)
            .collect();
        for samples in [noise, audio(&padded), audio(&louder)] {
            let r = detect(&samples, 16, false);
            assert_eq!(r.verdict, PipistrelleVerdict::NoMatch, "{r:?}");
            assert!(r.longest_run < 5, "{r:?}");
        }
    }

    #[test]
    fn a_file_the_test_cannot_apply_to_gets_the_true_reason() {
        let y = audio(&firmware_samples(Release::V8, &readings(40_000)));
        let why = |samples: &[f32], bits, is_float| match detect(samples, bits, is_float).verdict {
            PipistrelleVerdict::NotApplicable(why) => Some(why),
            _ => None,
        };
        assert_eq!(why(&y, 32, true), Some(Unfit::Format));
        assert_eq!(why(&y, 24, false), Some(Unfit::Format));
        assert_eq!(why(&y[..MIN_SAMPLES - 1], 16, false), Some(Unfit::TooShort));
        assert_eq!(why(&y[..MIN_SAMPLES], 16, false), None);
        assert_eq!(why(&[0.0; 40_000], 16, false), Some(Unfit::Silent));
        assert_eq!(why(&[0.25; 40_000], 16, false), Some(Unfit::Silent));
    }
}
