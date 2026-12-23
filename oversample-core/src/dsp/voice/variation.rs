//! How much the pitch and the loudness of a voice vary, and how fast the pitch
//! rises and falls.
//!
//! Pitch is compared in semitones (12 to an octave), so that a low and a high
//! voice with the same melody give the same values. Loudness is compared in
//! dB, so that the recording's gain changes nothing.
//!
//! The variation is the span of the middle 60% of the values: the 80th
//! percentile less the 20th, as in the eGeMAPS set of voice measures (Eyben
//! and others 2016). The standard deviation was tried on 27 clips of speech in
//! 12 languages: a few frames read an octave too low or too high raised it
//! from 1.4 to 4.1 semitones, where the span stayed at 2.1. With noise 20 dB
//! below the voice the span changed by 0.6 semitones and 1.5 dB at most
//! (typical values: 4 semitones and 6 dB).
//!
//! Rises and falls, on synthetic voices: speeds up to 40 semitones per second
//! read within 5%. At 80, a rise is read up to 15% too slow, or its middle has
//! no pitch and it is not found.

use super::rhythm::{smoothed_db, voiced_runs, SMOOTH_FRAMES};
use super::summary::percentile;
use super::{VoiceFrame, VoiceTrack};
use serde::{Deserialize, Serialize};

/// The smallest pitch change that counts as a rise or a fall, in semitones.
/// The pitch track itself wavers by a few tenths of one. With 2 semitones, 5 of
/// the 27 test clips had no rise, and with 1 semitone 2 had none.
pub const MIN_PITCH_MOVE_ST: f64 = 1.0;
/// Width of the Hann window that smooths the pitch before rises and falls are
/// looked for, in `frame_s` (31 ms at the default 25 ms).
const PITCH_SMOOTH_FRAMES: f64 = 1.25;
/// Pitch that changes by more than this from one frame to the next, in
/// semitones, has jumped to another octave or another sound. (At the default
/// 6.25 ms hop this is 320 semitones per second, about three times the
/// fastest change that people make.)
const JUMP_ST: f64 = 2.0;
/// The speed of a rise is measured between these shares of its height, as the
/// rise time of a pulse is, so that a level part before or after it does not
/// count as part of it.
const FROM_SHARE: f64 = 0.1;
const TO_SHARE: f64 = 0.9;
/// With less voice than this nothing is measured, in seconds.
const MIN_VOICED_S: f64 = 0.2;

/// How much the pitch and the loudness of a stretch vary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VoiceVariation {
    /// Span of the middle 60% of the pitch values, in semitones.
    pub pitch_span_st: Option<f32>,
    /// Rises of at least [`MIN_PITCH_MOVE_ST`], and the median of their
    /// speeds in semitones per second. The speed is `None` without a rise.
    pub rises: usize,
    pub rise_st_per_s: Option<f32>,
    /// The same for falls. The speed is positive.
    pub falls: usize,
    pub fall_st_per_s: Option<f32>,
    /// Span of the middle 60% of the voiced frames' levels, in dB.
    pub level_span_db: Option<f32>,
}

/// Measures how much the voiced frames of `track` vary.
pub fn voice_variation(track: &VoiceTrack) -> VoiceVariation {
    let frames = &track.frames;
    let hop = track.hop_s as f64;
    let runs = voiced_runs(frames, 1);
    let voiced: usize = runs.iter().map(|(a, b)| b - a + 1).sum();
    if hop <= 0.0 || (voiced as f64) * hop < MIN_VOICED_S {
        return VoiceVariation::default();
    }
    let in_frames = |x: f64| ((x * track.params.frame_s as f64 / hop).round() as usize).max(1);

    let level = smoothed_db(frames, in_frames(SMOOTH_FRAMES));
    let levels = runs.iter().flat_map(|&(a, b)| &level[a..=b]);
    let pitches = frames.iter().filter_map(semitones);

    let smooth = in_frames(PITCH_SMOOTH_FRAMES);
    let (mut rises, mut falls) = (Vec::new(), Vec::new());
    for &(a, b) in &runs {
        let pitch: Vec<f64> = frames[a..=b].iter().filter_map(semitones).collect();
        for part in pitch.chunk_by(|x, y| (x - y).abs() <= JUMP_ST) {
            let part = smoothed(part, smooth);
            for (from, to) in moves(&part, MIN_PITCH_MOVE_ST) {
                let speed = (speed(&part[from..=to]) / hop) as f32;
                if part[to] > part[from] {
                    rises.push(speed);
                } else {
                    falls.push(speed);
                }
            }
        }
    }
    let median = |speeds: &mut Vec<f32>| {
        speeds.sort_by(f32::total_cmp);
        percentile(speeds, 50.0)
    };
    VoiceVariation {
        pitch_span_st: middle_span(pitches.map(|v| v as f32).collect()),
        rises: rises.len(),
        rise_st_per_s: median(&mut rises),
        falls: falls.len(),
        fall_st_per_s: median(&mut falls),
        level_span_db: middle_span(levels.map(|v| *v as f32).collect()),
    }
}

/// A frame's pitch in semitones over 1 Hz.
fn semitones(frame: &VoiceFrame) -> Option<f64> {
    frame.f0_hz.map(|f0| 12.0 * (f0 as f64).log2())
}

/// The 80th percentile less the 20th.
fn middle_span(mut values: Vec<f32>) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    Some(percentile(&values, 80.0)? - percentile(&values, 20.0)?)
}

/// `values` averaged under a Hann window of about `len` values. At the ends
/// the window is narrower, and the same width on both sides, so that a slope
/// keeps its height.
fn smoothed(values: &[f64], len: usize) -> Vec<f64> {
    (0..values.len())
        .map(|i| {
            let half = (len / 2).min(i).min(values.len() - 1 - i);
            let (mut sum, mut total) = (0.0, 0.0);
            for (k, v) in values[i - half..=i + half].iter().enumerate() {
                let x = (k as f64 - half as f64) / (half + 1) as f64;
                let w = 0.5 + 0.5 * (std::f64::consts::PI * x).cos();
                sum += w * v;
                total += w;
            }
            sum / total
        })
        .collect()
}

/// The rises and falls of at least `min`, as first and last index. A smaller
/// change the other way does not end a rise or a fall.
fn moves(values: &[f64], min: f64) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let (mut low, mut high) = (0, 0);
    // The current move: where it started, its furthest point so far, and
    // whether it is a rise.
    let mut current: Option<(usize, usize, bool)> = None;
    for (i, &v) in values.iter().enumerate() {
        let Some((from, tip, rise)) = current else {
            low = if v < values[low] { i } else { low };
            high = if v > values[high] { i } else { high };
            if v - values[low] >= min {
                current = Some((low, i, true));
            } else if values[high] - v >= min {
                current = Some((high, i, false));
            }
            continue;
        };
        let change = v - values[tip];
        if change != 0.0 && (change > 0.0) == rise {
            current = Some((from, i, rise));
        } else if change.abs() >= min {
            found.push((from, tip));
            current = Some((tip, i, !rise));
        }
    }
    found.extend(current.map(|(from, tip, _)| (from, tip)));
    found
}

/// The speed of the one rise or fall in `values`, per step.
fn speed(values: &[f64]) -> f64 {
    let (from, to) = (values[0], values[values.len() - 1]);
    let height = to - from;
    let share: Vec<f64> = values.iter().map(|v| (v - from) / height).collect();
    // The last time below the lower share, then the first time over the upper.
    let a = share.iter().rposition(|s| *s <= FROM_SHARE).unwrap_or(0);
    let b = (a + 1..share.len())
        .find(|&i| share[i] >= TO_SHARE)
        .unwrap_or(share.len() - 1);
    let crossing = |i: usize, level: f64| i as f64 + (level - share[i]) / (share[i + 1] - share[i]);
    let time = crossing(b - 1, TO_SHARE) - crossing(a, FROM_SHARE);
    height.abs() * (TO_SHARE - FROM_SHARE) / time
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_ignore_small_changes() {
        // Up 3 with a dip of 0.4, down 2, up 0.5.
        let v = [0.0, 1.0, 0.6, 2.0, 3.0, 2.0, 1.0, 1.5];
        assert_eq!(moves(&v, 1.0), [(0, 4), (4, 6)]);
        assert_eq!(moves(&[0.0, 0.9, 0.1, 0.8], 1.0), []);
        assert_eq!(moves(&[], 1.0), []);
    }

    #[test]
    fn speed_leaves_out_the_level_parts() {
        // Level for 5 steps, up 4 in 4 steps, level for 5.
        let v: Vec<f64> = (0..15).map(|i| (i as f64 - 5.0).clamp(0.0, 4.0)).collect();
        assert!((speed(&v) - 1.0).abs() < 1e-9, "{}", speed(&v));
        let down: Vec<f64> = v.iter().map(|x| -x).collect();
        assert!((speed(&down) - 1.0).abs() < 1e-9);
        // One step.
        assert!((speed(&[0.0, 2.0]) - 2.0).abs() < 1e-9);
    }
}
