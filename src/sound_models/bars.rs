//! The beats in a part of the sound, and which of them are the first of a bar, by
//! Beat This! (`SoundModel::Beats`). Its file is downloaded when the user asks for it
//! in the Show menu of the Line drawing box.
//!
//! On 24 made pieces of music the beats have an F of 0.86 within 70 ms and the first
//! beats 0.80 (`research/small-models/beat-app.txt`). aubio's beats have 0.66.

use super::worker::{cut, hear};
use crate::classifier::{self, DownloadStatus};
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;
use oversample_core::measure::{Cut, Measure, Pace, PieceSound, Pieces};
use oversample_ipc::classifier::catalog::{BEATS, BEATS_UPLOADED};
use oversample_ipc::sound_models::SoundModel;

/// The app offers the download.
pub fn offered() -> bool {
    BEATS_UPLOADED || crate::web_util::is_local_dev()
}

/// The state of the file on this device. Tracked.
pub fn download_status(state: AppState) -> Option<DownloadStatus> {
    (state.classifier.downloads()).with(|d| d.get(BEATS.id).cloned())
}

/// The model is on this device. Tracked.
pub fn is_stored(state: AppState) -> bool {
    download_status(state) == Some(DownloadStatus::Downloaded)
}

pub fn download(state: AppState) {
    leptos::task::spawn_local(async move {
        // The menu shows an error by the file's state.
        let _ = classifier::download_file(state, &BEATS).await;
    });
}

pub fn delete(state: AppState) {
    classifier::delete_files(state, vec![&BEATS]);
}

/// A beat, s from the sound's first sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    pub at_s: f64,
    /// It is the first of a bar.
    pub first: bool,
}

/// How sure the network is of a beat and of the first beat of a bar, every 20 ms,
/// as logits.
pub struct BarsHeard;

impl Measure for BarsHeard {
    const NAME: &'static str = "bars heard";
    type Settings = ();
    type Join = ();
    type Piece = Vec<[f32; 2]>;
    type Out = Vec<Beat>;

    /// 7 s.
    fn cut(_: &(), rate: u32, _: u64) -> Cut {
        cut(SoundModel::Beats, 1, rate)
    }

    async fn piece(_: &(), sound: &PieceSound<'_>, pace: &impl Pace) -> Option<Vec<[f32; 2]>> {
        let readings = hear(SoundModel::Beats, sound, pace).await?;
        Some(readings.chunks_exact(2).map(|r| [r[0], r[1]]).collect())
    }

    fn bytes(piece: &Vec<[f32; 2]>) -> usize {
        std::mem::size_of_val(&piece[..])
    }

    fn join(_: &(), _: &(), pieces: &Pieces<'_, Vec<[f32; 2]>>) -> Vec<Beat> {
        let (from_s, to_s) = pieces.secs();
        let step_s = 1.0 / SoundModel::Beats.per_second();
        let readings: Vec<(f64, [f32; 2])> = (pieces.pieces.iter())
            .flat_map(|(span, piece)| {
                let start_s = span.start as f64 / f64::from(pieces.rate);
                (piece.iter().enumerate()).map(move |(i, r)| (start_s + i as f64 * step_s, *r))
            })
            .collect();
        let mut beats = beats_in(&readings);
        beats.retain(|b| (from_s..to_s).contains(&b.at_s));
        beats
    }
}

/// Two peaks nearer than this are one, and a first beat is the beat this near.
const NEAR_S: f64 = 0.07;

/// The beats in readings in time order: as in the authors' own script, the peaks
/// where a beat is more likely than none.
fn beats_in(readings: &[(f64, [f32; 2])]) -> Vec<Beat> {
    let peaks = |of: usize| {
        let mut out: Vec<f64> = Vec::new();
        for (i, (at_s, r)) in readings.iter().enumerate() {
            let around = &readings[i.saturating_sub(3)..readings.len().min(i + 4)];
            let near = |(t, _): &&(f64, [f32; 2])| (t - at_s).abs() < NEAR_S;
            let is_peak = r[of] > 0.0 && around.iter().filter(near).all(|(_, o)| o[of] <= r[of]);
            if is_peak && out.last().is_none_or(|last| at_s - last >= NEAR_S) {
                out.push(*at_s);
            }
        }
        out
    };
    let firsts = peaks(1);
    (peaks(0).into_iter())
        .map(|at_s| Beat {
            at_s,
            first: firsts.iter().any(|f| (f - at_s).abs() < NEAR_S),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beats_are_the_peaks_also_across_two_pieces() {
        // Beats at 0.5 s and 1 s, where a piece ends. The second is a first one, whose
        // own peak is one reading later.
        let level = |at: i32, i: i32| 4.0 - 2.0 * (i - at).abs() as f32;
        let readings: Vec<(f64, [f32; 2])> = (0..80)
            .map(|i| {
                let beat = level(25, i).max(level(50, i));
                (f64::from(i) / 50.0, [beat, level(51, i)])
            })
            .collect();
        let found = [(0.5, false), (1.0, true)].map(|(at_s, first)| Beat { at_s, first });
        assert_eq!(beats_in(&readings), found);
        // A part that is missing between two pieces does not join them.
        let mut apart = readings.clone();
        apart.drain(30..45);
        assert_eq!(beats_in(&apart), found);
        assert!(beats_in(&[(0.0, [-1.0, -1.0])]).is_empty());
    }
}
