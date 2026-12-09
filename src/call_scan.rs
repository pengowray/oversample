//! One run of the in-built call detector over a whole file: for the Call
//! detection tab's search and for Regenerate of a kept set.

use crate::dsp::call_detect::content_top::{self, ContentTopEstimator};
use crate::dsp::call_detect::{CallScanParams, CallScanner, DetectedCall};
use oversample_core::audio::source::{AudioSource, ChannelView};

/// Seconds of audio searched between yields to the browser.
const PIECE_SECS: f64 = 0.25;

/// What a run found.
pub struct ScanResult {
    pub calls: Vec<DetectedCall>,
    /// The band searched, in Hz; `None` when the settings leave no band.
    pub band_hz: Option<(f32, f32)>,
    /// The highest frequency a lossy file holds, when it was measured.
    pub content_top_hz: Option<f32>,
}

/// Search `view` of `source` (at sample rate `rate`) for calls with
/// `params`, a piece at a time, yielding to the browser between pieces.
/// `lossy` files are searched below their encoder's cutoff only. Calls
/// `progress` with the part done (0 to 1) after each piece. Stops and
/// returns `None` as soon as `alive` returns false.
pub async fn scan(
    source: &dyn AudioSource,
    view: ChannelView,
    rate: u32,
    lossy: bool,
    params: &CallScanParams,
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
        let mut at = 0u64;
        while at < total {
            let len = piece.min(total - at) as usize;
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
            progress(at as f64 / total as f64);
            crate::web_util::yield_now().await;
            if !alive() {
                return None;
            }
        }
    }
    let band_hz = scanner.band_hz();
    let result = scanner.finish();
    Some(ScanResult {
        calls: result.calls,
        band_hz,
        content_top_hz: content_top,
    })
}
