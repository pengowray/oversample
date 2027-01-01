//! The call detector as a [`Measure`]: each piece of a recording is searched
//! on its own, after some of the sound before it.
//!
//! The detector's noise floor and its classifier carry on from call to call,
//! so a search of the whole recording in one go is not exactly the sum of its
//! pieces. With [`LEAD_S`] before each piece of [`PIECE_S`] the two agree for
//! 99.8% of the detections in 310 recordings of bats, and for 95% in 106
//! recordings of other sounds (4 s before each piece: 98% and 91%). The pieces
//! are the detector's results in the app: everything that lists or measures
//! calls gets the same ones from them.

use super::{CallScanParams, CallScanner, DetectedCall, FrameConfig, TrainParams};
use crate::measure::worker::Wire;
use crate::measure::{Cut, Edges, Measure, Pace, PieceSound, Pieces, Span};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Length of a piece, seconds.
pub const PIECE_S: f64 = 8.0;
/// Sound searched before each piece, for the noise floor, steady tones and
/// trains.
pub const LEAD_S: f64 = 8.0;
/// Sound searched after each piece: a call is a bat call when one like it
/// comes within 0.6 s.
const TRAIL_S: f64 = 1.0;
/// Samples searched between two pauses.
const RUN: usize = 1 << 12;

/// What the calls in a piece depend on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Sent", into = "Sent")]
pub struct SearchSettings(CallScanParams);

impl SearchSettings {
    /// The train settings are left out: they only group the calls.
    ///
    /// In a file decoded from a lossy codec, `params` must stop at its
    /// encoder's cutoff ([`scan_params_for`](super::scan_params_for)).
    pub fn new(params: &CallScanParams) -> Self {
        Self(CallScanParams {
            trains: TrainParams::default(),
            ..params.clone()
        })
    }

    pub fn params(&self) -> &CallScanParams {
        &self.0
    }
}

/// The settings on their way to a worker. The form for `.batm` files leaves
/// fields out, which the worker's format can't read.
#[derive(Serialize, Deserialize)]
struct Sent {
    hz: [f32; 2],
    band_hi_hz: Option<f32>,
    db: [f32; 4],
    ms: [f32; 3],
}

impl From<SearchSettings> for Sent {
    fn from(s: SearchSettings) -> Self {
        let CallScanParams {
            min_bat_hz,
            band_hi_hz,
            threshold_db,
            release_db,
            min_call_ms,
            merge_gap_ms,
            max_call_ms,
            range_db,
            contour_margin_hz,
            contour_range_db,
            trains: _,
        } = s.0;
        Self {
            hz: [min_bat_hz, contour_margin_hz],
            band_hi_hz,
            db: [threshold_db, release_db, range_db, contour_range_db],
            ms: [min_call_ms, merge_gap_ms, max_call_ms],
        }
    }
}

impl From<Sent> for SearchSettings {
    fn from(s: Sent) -> Self {
        let [min_bat_hz, contour_margin_hz] = s.hz;
        let [threshold_db, release_db, range_db, contour_range_db] = s.db;
        let [min_call_ms, merge_gap_ms, max_call_ms] = s.ms;
        Self(CallScanParams {
            min_bat_hz,
            band_hi_hz: s.band_hi_hz,
            threshold_db,
            release_db,
            min_call_ms,
            merge_gap_ms,
            max_call_ms,
            range_db,
            contour_margin_hz,
            contour_range_db,
            trains: TrainParams::default(),
        })
    }
}

/// The detections in a part: those that are at least partly in it, in time
/// order.
pub struct DetectedCalls;

impl Measure for DetectedCalls {
    const NAME: &'static str = "detected calls";
    const WIRE: Option<Wire<Self>> = Some(Wire::long());
    type Settings = SearchSettings;
    type Join = ();
    /// Those at least partly in the piece.
    type Piece = Vec<DetectedCall>;
    type Out = Vec<DetectedCall>;

    fn cut(settings: &SearchSettings, rate: u32, _: u64) -> Cut {
        let samples = |s: f64| (s * f64::from(rate)) as u64;
        // On the columns that a search of the whole recording has.
        let hop = FrameConfig::for_rate(rate).hop as u64;
        let whole = |s: f64| (samples(s) / hop).max(1) * hop;
        let params = settings.params();
        let longest_s = f64::from(params.max_call_ms.max(0.0) + params.merge_gap_ms.max(0.0)) / 1e3;
        Cut {
            len: whole(PIECE_S),
            lead: whole(LEAD_S),
            trail: samples(TRAIL_S + 2.0 * longest_s),
            edges: Edges::Whole,
        }
    }

    async fn piece(
        settings: &SearchSettings,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<Vec<DetectedCall>> {
        let mut scanner = CallScanner::new(sound.rate, settings.params());
        if scanner.band_hz().is_none() {
            return Some(Vec::new());
        }
        let Span {
            start, end, from, ..
        } = sound.span;
        if from > 0 {
            scanner.gap(from);
        }
        for run in sound.views[0].chunks(RUN) {
            scanner.push(run);
            pace.rest().await?;
        }
        let mut calls = scanner.finish().calls;
        calls.retain(|c| is_in(c, start, end));
        Some(calls)
    }

    fn bytes(piece: &Vec<DetectedCall>) -> usize {
        piece.iter().map(DetectedCall::bytes).sum()
    }

    fn join(
        _: &SearchSettings,
        _: &(),
        pieces: &Pieces<'_, Vec<DetectedCall>>,
    ) -> Vec<DetectedCall> {
        let all = in_order(pieces.pieces, |c| {
            (c.event.start_sample, c.event.end_sample)
        });
        all.filter(|c| is_in(c, pieces.start, pieces.end))
            .cloned()
            .collect()
    }
}

fn is_in(c: &DetectedCall, start: u64, end: u64) -> bool {
    c.event.start_sample < end && c.event.end_sample > start
}

/// The calls of all pieces in time order, each once: one that goes on into the
/// next piece is in both. `at`: a call's first and last sample.
pub(crate) fn in_order<'a, T>(
    pieces: &'a [(Span, Arc<Vec<T>>)],
    at: impl Fn(&T) -> (u64, u64) + 'a,
) -> impl Iterator<Item = &'a T> {
    let mut last_end = 0;
    pieces.iter().flat_map(move |(_, calls)| {
        let before = last_end;
        let new: Vec<&T> = calls
            .iter()
            .filter(|c| before == 0 || at(c).0 > before)
            .collect();
        last_end = calls.iter().map(|c| at(c).1).fold(before, u64::max);
        new
    })
}

/// The calls of samples that are all in memory, as the app finds them.
pub fn detected_in(samples: &[f32], rate: u32, params: &CallScanParams) -> Vec<DetectedCall> {
    let total = samples.len() as u64;
    let settings = SearchSettings::new(params);
    let views = [samples.to_vec()];
    crate::measure::testing::run::<DetectedCalls>(&settings, &(), &views, rate, (0, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::test_util::{add, faded_chirp, noise};
    use crate::dsp::call_detect::{scan_calls, CallKind};
    use crate::measure::testing::run;

    const RATE: u32 = 192_000;

    fn at(s: f64) -> usize {
        (s * f64::from(RATE)) as usize
    }

    /// Sweeps of 5 ms every 0.1 s or so, and one across the end of the first
    /// piece.
    fn recording(secs: f64) -> Vec<f32> {
        let mut x = noise(0.003, at(secs), 5);
        let call = faded_chirp(RATE as f32, 80_000.0, 40_000.0, 0.1, at(0.005));
        for i in 0..((secs - 0.5) / 0.1) as usize {
            let t = 0.3 + i as f64 * 0.1 + 0.003 * (i * 7 % 5) as f64;
            if (t - PIECE_S).abs() > 0.05 {
                add(&mut x, at(t), &call);
            }
        }
        add(&mut x, at(PIECE_S - 0.0025), &call);
        x
    }

    #[test]
    fn the_pieces_have_what_the_whole_has() {
        let x = recording(20.0);
        let params = CallScanParams::default();
        let whole = scan_calls(&x, RATE, &params).calls;
        let pieces = detected_in(&x, RATE, &params);
        assert!(whole.len() > 180, "{}", whole.len());
        let times = |calls: &[DetectedCall]| -> Vec<(u64, u64, CallKind)> {
            let each = calls.iter();
            each.map(|c| (c.event.start_sample, c.event.end_sample, c.kind))
                .collect()
        };
        assert_eq!(times(&pieces), times(&whole));
        for (a, b) in pieces.iter().zip(&whole) {
            assert!((a.event.peak_freq_hz - b.event.peak_freq_hz).abs() < 1_000.0);
        }
    }

    #[test]
    fn a_part_has_the_calls_of_the_whole() {
        let x = recording(20.0);
        let settings = SearchSettings::new(&CallScanParams::default());
        let all = detected_in(&x, RATE, settings.params());
        for (from, to) in [(7.0, 9.0), (8.0, 8.05), (0.0, 1.0), (16.5, 20.0)] {
            let part = (at(from) as u64, at(to) as u64);
            let found = run::<DetectedCalls>(&settings, &(), &[x.clone()], RATE, part);
            let own: Vec<_> = all.iter().filter(|c| is_in(c, part.0, part.1)).collect();
            assert!(!own.is_empty());
            assert_eq!(found.iter().collect::<Vec<_>>(), own, "{from} to {to} s");
        }
    }

    #[test]
    fn settings_come_back_from_a_worker() {
        let params = CallScanParams {
            min_bat_hz: 1.0,
            band_hi_hz: None,
            threshold_db: 2.0,
            release_db: 3.0,
            min_call_ms: 4.0,
            merge_gap_ms: 5.0,
            max_call_ms: 6.0,
            range_db: 7.0,
            contour_margin_hz: 8.0,
            contour_range_db: 9.0,
            trains: TrainParams::default(),
        };
        for band_hi_hz in [None, Some(10.0)] {
            let settings = SearchSettings::new(&CallScanParams {
                band_hi_hz,
                ..params.clone()
            });
            let bytes = postcard::to_allocvec(&settings).unwrap();
            assert_eq!(postcard::from_bytes(&bytes), Ok(settings));
        }
    }
}
