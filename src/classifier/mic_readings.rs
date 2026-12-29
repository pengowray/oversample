//! The live mic's readings, kept while a recording is made, so that the birds
//! heard during it are in its results as soon as it has its sound, and can be
//! kept as annotations. It works for a recording of any length, also with the
//! Call detection tab closed.
//!
//! `crate::live_embedding` gives each reading to [`add`], at its time in the live
//! view (seconds since the first sample of the live buffer). Before a recording,
//! only the last [`BEFORE_S`] are kept: a recording can begin with sound from
//! before Record was pressed. When the recording's entry gets its sound,
//! `crate::live_times` says where the recording starts in the live view, and the
//! readings go into the entry's results at the file's times ([`into_results`]),
//! as readings at the play position do (`super::played`).

use super::played::{self, Reading};
use super::{Method, Score};
use crate::channel_choice::measured_untracked;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;

/// Seconds kept while nothing is recorded: more than the longest pre-roll, 10 s,
/// and a window.
const BEFORE_S: f64 = 20.0;
/// Of the readings that start in the same second, the surest is kept. Windows
/// are 3 s or longer, so there are no gaps between those kept.
const STEP_S: f64 = 1.0;
/// Readings kept before the step is made twice as long: 2 hours, about 40 MB.
const MOST: usize = 7200;
/// A window can end this much after the end of the file (s): the two are
/// measured apart.
const END_S: f64 = 0.1;

/// A reading of the live mic. Times are in the live view's seconds, or once the
/// recording's start is known, in the file's.
#[derive(Clone, Debug, PartialEq)]
pub struct MicReading {
    pub method: Method,
    pub source_rate: u32,
    pub start_s: f64,
    pub end_s: f64,
    /// The best `TOP_K` classes, as Analyse gives them.
    pub top: Vec<Score>,
    pub embedding: Vec<f32>,
}

impl MicReading {
    fn confidence(&self) -> f32 {
        self.top.first().map_or(0.0, |s| s.confidence)
    }

    /// Later by `secs`.
    fn moved(mut self, secs: f64) -> Self {
        self.start_s += secs;
        self.end_s += secs;
        self
    }
}

/// The readings of one live session, in time order.
#[derive(Debug)]
struct Kept {
    step_s: f64,
    readings: Vec<MicReading>,
    /// Some of the sound is recorded.
    recorded: bool,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            step_s: STEP_S,
            readings: Vec::new(),
            recorded: false,
        }
    }
}

impl Kept {
    fn add(&mut self, r: MicReading, recording: bool, most: usize) {
        // For a moment after Stop, sound still comes in to the recording's entry.
        self.recorded |= recording;
        if !self.recorded {
            let from = r.end_s - BEFORE_S;
            self.readings.retain(|k| k.start_s >= from);
        }
        self.push(r);
        if self.readings.len() > most {
            self.step_s *= 2.0;
            for r in std::mem::take(&mut self.readings) {
                self.push(r);
            }
        }
    }

    /// Adds `r`, or keeps the surer of it and the one before in the same step.
    fn push(&mut self, r: MicReading) {
        let step = |r: &MicReading| (r.start_s / self.step_s).floor();
        match self.readings.last_mut() {
            Some(last) if last.method == r.method && step(last) == step(&r) => {
                if r.confidence() > last.confidence() {
                    *last = r;
                }
            }
            _ => self.readings.push(r),
        }
    }
}

/// The readings of a file `duration` seconds long: those whose window is in it.
fn in_file(readings: Vec<MicReading>, duration: f64) -> Vec<MicReading> {
    let inside = |r: &MicReading| r.start_s >= 0.0 && r.end_s <= duration + END_S;
    (readings.into_iter().filter(inside))
        .map(|r| MicReading {
            end_s: r.end_s.min(duration),
            ..r
        })
        .collect()
}

/// The stretches that `readings` of `method` cover without a gap, as the starts
/// of their first and last windows.
fn stretches(readings: &[MicReading], method: Method) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    for r in readings.iter().filter(|r| r.method == method) {
        match out.last_mut() {
            Some(last) if r.start_s - last.1 <= method.window_secs() => last.1 = r.start_s,
            _ => out.push((r.start_s, r.start_s)),
        }
    }
    out
}

thread_local! {
    /// By `MicState::processing_gen`.
    static SESSIONS: RefCell<HashMap<u32, Kept>> = RefCell::new(HashMap::new());
    /// By the recording's entry, in its file's seconds: a new live session began
    /// before the entry had its sound.
    static WAITING: RefCell<HashMap<u64, Vec<MicReading>>> = RefCell::new(HashMap::new());
}

/// A reading in the live session `gen`.
pub fn add(gen: u32, reading: MicReading, recording: bool) {
    SESSIONS.with_borrow_mut(|s| s.entry(gen).or_default().add(reading, recording, MOST));
}

/// The recording in the entry `entry` starts at `origin` in the live view of the
/// session `gen`, which has ended.
pub fn recording_starts(entry: u64, gen: u32, origin: f64) {
    let Some(kept) = SESSIONS.with_borrow_mut(|s| s.remove(&gen)) else {
        return;
    };
    let readings = kept.readings.into_iter().map(|r| r.moved(-origin));
    WAITING.with_borrow_mut(|w| w.insert(entry, readings.collect()));
}

/// The live session `gen` begins: no other gets more readings.
pub fn session_begins(gen: u32) {
    SESSIONS.with_borrow_mut(|s| s.retain(|&of, _| of == gen));
}

/// The file `file` was closed.
pub fn file_closed(file: u64) {
    WAITING.with_borrow_mut(|w| w.remove(&file));
}

/// The entry `entry` has the recording's sound, `duration` seconds long, without
/// its first `cut` seconds: its readings go into its results.
pub fn into_results(state: AppState, entry: u64, cut: f64, duration: f64) {
    let Some(readings) = WAITING.with_borrow_mut(|w| w.remove(&entry)) else {
        return;
    };
    let Some((rate, channels)) = state.library.files().with_untracked(|files| {
        let f = files.iter().find(|f| f.id == entry)?;
        Some((f.audio.sample_rate, f.audio.channels))
    }) else {
        return;
    };
    // The readings are of the mono mix, which a file with more channels can be
    // measured without.
    if channels > 2 {
        return;
    }
    let readings = readings
        .into_iter()
        .filter(|r| r.source_rate == rate)
        .map(|r| r.moved(-cut))
        .collect();
    let readings = in_file(readings, duration);
    let channels = measured_untracked(state, entry);
    let mut methods: Vec<Method> = readings.iter().map(|r| r.method).collect();
    methods.dedup();
    for method in methods {
        for (from, to) in stretches(&readings, method) {
            played::read_through((channels, method), from, to, 0.0);
        }
    }
    let readings = readings.into_iter().map(|r| Reading {
        channels,
        method: r.method,
        source_rate: r.source_rate,
        start_s: r.start_s,
        end_s: r.end_s,
        top: r.top,
        embedding: r.embedding,
    });
    played::keep_all(state, readings.collect());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start_s: f64, confidence: f32) -> MicReading {
        MicReading {
            method: Method::BirdNetV3,
            source_rate: 48_000,
            start_s,
            end_s: start_s + 3.0,
            top: vec![Score::new(7, confidence)],
            embedding: Vec::new(),
        }
    }

    fn starts(readings: &[MicReading]) -> Vec<f64> {
        readings.iter().map(|r| r.start_s).collect()
    }

    #[test]
    fn the_surest_reading_of_each_second_is_kept() {
        let mut kept = Kept::default();
        for (s, c) in [(0.1, 0.2), (0.4, 0.9), (0.8, 0.5), (1.1, 0.3), (1.4, 0.3)] {
            kept.add(at(s, c), true, MOST);
        }
        assert_eq!(starts(&kept.readings), [0.4, 1.1]);
    }

    #[test]
    fn before_a_recording_only_the_last_seconds_are_kept() {
        let mut kept = Kept::default();
        for s in 0..100 {
            kept.add(at(f64::from(s), 0.5), false, MOST);
        }
        assert_eq!(
            starts(&kept.readings),
            (82..100).map(f64::from).collect::<Vec<_>>()
        );
        // All of them from Record on.
        for s in 100..160 {
            kept.add(at(f64::from(s), 0.5), true, MOST);
        }
        assert_eq!(kept.readings.len(), 78);
    }

    #[test]
    fn a_very_long_recording_gets_a_longer_step() {
        let mut kept = Kept::default();
        for s in 0..100 {
            let confidence = if s == 41 { 0.9 } else { 0.5 };
            kept.add(at(f64::from(s), confidence), true, 40);
        }
        assert!(kept.readings.len() <= 40, "{}", kept.readings.len());
        assert!(kept.readings.iter().any(|r| r.confidence() == 0.9));
        let gap = |w: &[MicReading]| w[1].start_s - w[0].start_s;
        assert!(kept
            .readings
            .windows(2)
            .all(|w| gap(w) <= 2.0 * kept.step_s));
    }

    #[test]
    fn only_windows_inside_the_file_are_of_it() {
        let readings = [-0.5, 0.0, 4.0, 7.05, 7.5].map(|s| at(s, 0.5)).to_vec();
        let kept = in_file(readings, 10.0);
        assert_eq!(starts(&kept), [0.0, 4.0, 7.05]);
        assert_eq!(kept[2].end_s, 10.0);
    }

    #[test]
    fn a_stretch_ends_where_sound_was_not_read() {
        let readings = [0.0, 1.0, 4.0, 7.5, 8.0].map(|s| at(s, 0.5));
        let of = |method| stretches(&readings, method);
        assert_eq!(of(Method::BirdNetV3), [(0.0, 4.0), (7.5, 8.0)]);
        assert!(of(Method::Perch).is_empty());
    }
}
