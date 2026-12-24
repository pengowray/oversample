//! One run of the in-built call detector over a file or a part of it: for the
//! Call detection tab's search and for Regenerate of a kept set.

use crate::channel_choice::MeasuredChannels;
use crate::dsp::call_detect::content_top::{self, ContentTopEstimator};
use crate::dsp::call_detect::{CallScanParams, CallScanner, DetectedCall};
use crate::part_of::{PartOf, Span};
use oversample_core::audio::source::{AudioSource, ChannelView};
use oversample_core::erased_sort::SortErased;

/// Seconds of audio searched between yields to the browser.
const PIECE_SECS: f64 = 0.25;
/// A search of a part starts this long before it, for the noise floor and the
/// calls that the first ones in it are compared with.
const BEFORE_SECS: f64 = 3.0;
/// It goes on this long after the part, for the call that a last one in it is
/// compared with (0.6 s at most) and the end of that call.
const AFTER_SECS: f64 = 1.0;

/// What the Call detection tab's detections are of.
#[derive(Clone, Debug, PartialEq)]
pub struct Search {
    pub channels: MeasuredChannels,
    /// Train settings are left at their defaults here: changing them
    /// regroups without a new search.
    pub params: CallScanParams,
    /// The parts searched, each on its own: `[None]` is the whole file.
    pub parts: Vec<PartOf>,
}

/// What a run found.
#[derive(Clone)]
pub struct ScanResult {
    pub calls: Vec<DetectedCall>,
    /// The band searched, in Hz; `None` when the settings leave no band.
    pub band_hz: Option<(f32, f32)>,
    /// The highest frequency a lossy file holds, when it was measured.
    pub content_top_hz: Option<f32>,
}

/// Search `view` of `source` (at sample rate `rate`) for calls with
/// `params`, a piece at a time, yielding to the browser between pieces.
/// `lossy` files are searched below their encoder's cutoff only. For a
/// `part`, the calls that are at least partly in it. Calls `progress` with
/// the share done (0 to 1) after each piece. Stops and returns `None` as soon
/// as `alive` returns false.
#[allow(clippy::too_many_arguments)]
pub async fn scan(
    source: &dyn AudioSource,
    view: ChannelView,
    rate: u32,
    lossy: bool,
    params: &CallScanParams,
    part: PartOf,
    mut progress: impl FnMut(f64),
    alive: impl Fn() -> bool,
) -> Option<ScanResult> {
    // A lossy file holds nothing above its encoder's cutoff, and the few
    // frames that do get through read as calls: search below it only.
    let mut params = params.clone();
    let mut content_top = None;
    if lossy && params.band_hz(rate as f32).is_some() {
        let mut estimator = ContentTopEstimator::new(rate);
        for (start, len) in content_top::sample_plan(source.total_samples(), rate) {
            let read =
                crate::audio::streaming_source::read_region_ready(source, view, start, len).await;
            if !alive() {
                return None;
            }
            if let Some(samples) = read {
                estimator.push_piece(&samples);
            }
        }
        content_top = estimator.finish();
        if let Some(top) = content_top {
            params.band_hi_hz = Some(params.band_hi_hz.map_or(top, |hi| hi.min(top)));
        }
    }

    let mut scanner = CallScanner::new(rate, &params);
    if scanner.band_hz().is_some() {
        let total = source.total_samples();
        let piece = ((PIECE_SECS * rate as f64) as u64).max(4096);
        let (from, to) = match part {
            None => (0, total),
            Some((start, end)) => {
                let secs = |s: f64| (s * f64::from(rate)) as u64;
                // On the columns that a search of the whole file has.
                let hop = scanner.frame().hop as u64;
                let from = start.saturating_sub(secs(BEFORE_SECS)) / hop * hop;
                (from, end.saturating_add(secs(AFTER_SECS)).min(total))
            }
        };
        if from > 0 {
            scanner.gap(from);
        }
        let mut at = from;
        while at < to {
            let len = piece.min(to - at) as usize;
            let read =
                crate::audio::streaming_source::read_region_ready(source, view, at, len).await;
            if !alive() {
                return None;
            }
            match read {
                // A piece that could not be read: later calls keep their times.
                None => scanner.gap(len as u64),
                Some(samples) => {
                    scanner.push(&samples);
                    if samples.len() < len {
                        if source.length_is_estimated() {
                            // The end of a file whose length was a guess.
                            break;
                        }
                        scanner.gap((len - samples.len()) as u64);
                    }
                }
            }
            at += len as u64;
            progress((at - from) as f64 / (to - from) as f64);
            crate::web_util::yield_now().await;
            if !alive() {
                return None;
            }
        }
    }
    let band_hz = scanner.band_hz();
    let mut calls = scanner.finish().calls;
    if let Some((start, end)) = part {
        calls.retain(|c| c.event.start_sample < end && c.event.end_sample > start);
    }
    Some(ScanResult {
        calls,
        band_hz,
        content_top_hz: content_top,
    })
}

/// The calls of searches of `parts`, in time order. A call across the edge of
/// two parts was found in both: it is taken from the one it starts in.
pub fn joined<'a>(
    parts: impl IntoIterator<Item = (Span, &'a [DetectedCall])>,
) -> Vec<DetectedCall> {
    let parts: Vec<_> = parts.into_iter().collect();
    let mut out: Vec<DetectedCall> = Vec::new();
    for (i, (_, calls)) in parts.iter().enumerate() {
        out.extend(
            calls
                .iter()
                .filter(|c| {
                    let at = c.event.start_sample;
                    let mut others = parts.iter().enumerate().filter(|(j, _)| *j != i);
                    !others.any(|(_, ((a, b), _))| (*a..*b).contains(&at))
                })
                .cloned(),
        );
    }
    out.sort_erased_by_key(|c| c.event.start_sample);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::{CallEvent, CallKind};

    const RATE: u64 = 250_000;

    fn call(at_ms: u64) -> DetectedCall {
        let start = at_ms * RATE / 1000;
        let end = start + RATE / 100;
        DetectedCall {
            event: CallEvent {
                start_sample: start,
                end_sample: end,
                peak_freq_hz: 45_000.0,
                peak_db_above_floor: 30.0,
                audible_db_above_floor: 0.0,
                min_freq_hz: 40_000.0,
                max_freq_hz: 50_000.0,
            },
            start_s: start as f64 / RATE as f64,
            end_s: end as f64 / RATE as f64,
            kind: CallKind::Bat,
            contour: Vec::new(),
            steady_s: 0.0,
        }
    }

    /// The call from 1.995 to 2.005 s is in both parts.
    #[test]
    fn a_call_across_two_parts_is_there_once() {
        let first = [call(1500), call(1995)];
        let second = [call(1995), call(2500)];
        let parts = [
            ((2 * RATE, 3 * RATE), &second[..]),
            ((RATE, 2 * RATE), &first[..]),
        ];
        let starts: Vec<f64> = joined(parts).iter().map(|c| c.start_s).collect();
        assert_eq!(starts, [1.5, 1.995, 2.5]);
        // Alone, the second part keeps it.
        let starts: Vec<f64> = joined(parts.into_iter().take(1))
            .iter()
            .map(|c| c.start_s)
            .collect();
        assert_eq!(starts, [1.995, 2.5]);
    }
}
