//! The frequency range the main view shows, bottom to top.
//!
//! The spectrogram (also Flow and Resonators), the dot plot, the frequency
//! strip beside each view (`BandGutter`) and the pointer mapping all take
//! their range from here, so a frequency is drawn at the same height on the
//! strip as in the view, and a drag on the strip selects the frequencies its
//! labels show.

use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// The highest frequency (Hz) in the view's picture: `max_freq` (the file's
/// Nyquist frequency), or half the display rate when XForm resamples the
/// display to `decimate_to` Hz. `decimate_to` is 0 when the display is not
/// resampled.
pub fn picture_top(max_freq: f64, sample_rate: u32, decimate_to: u32) -> f64 {
    if decimate_to > 0 && decimate_to < sample_rate {
        crate::dsp::filters::decimated_rate(sample_rate, decimate_to) as f64 / 2.0
    } else {
        max_freq
    }
}

/// The range (lo, hi) in Hz drawn from the bottom to the top of the view.
/// `min_display` and `max_display` are the frequency zoom (`None` at an end
/// that is not zoomed). The top is at most `top`, because nothing is drawn
/// above it: the 0 to 50 kHz preset on a 48 kHz file shows 0 to 24 kHz.
/// A range that is empty after that shows the whole picture.
pub fn shown_range(min_display: Option<f64>, max_display: Option<f64>, top: f64) -> (f64, f64) {
    let hi = max_display.unwrap_or(top).min(top);
    let lo = min_display.unwrap_or(0.0).max(0.0);
    if hi > lo {
        (lo, hi)
    } else {
        (0.0, top)
    }
}

/// Spacing (Hz) of the labelled frequencies on a scale `span` Hz tall:
/// 1 kHz up to a 5 kHz span, 5 kHz up to 25 kHz, then 10 kHz. The strip and
/// the labels inside the spectrogram both use it, so their labels are at the
/// same heights.
pub fn label_step(span: f64) -> f64 {
    if span <= 5_000.0 {
        1_000.0
    } else if span <= 25_000.0 {
        5_000.0
    } else {
        10_000.0
    }
}

/// The labelled frequencies from `lo` up to (not including) `hi`: the
/// multiples of [`label_step`], starting at one step (0 Hz has no label).
pub fn label_freqs(lo: f64, hi: f64) -> Vec<f64> {
    let step = label_step(hi - lo);
    let mut out = Vec::new();
    let mut f = ((lo / step).ceil() * step).max(step);
    while f < hi {
        out.push(f);
        f += step;
    }
    out
}

/// The top of the picture (see [`picture_top`]) for the view now shown: the
/// live waterfall's while listening or recording, otherwise the current
/// file's (in timeline mode, the first segment's file). `None` when nothing
/// is loaded. Reads signals with `get`, so an Effect that calls it runs again
/// when they change.
pub fn view_top(state: AppState) -> Option<f64> {
    let live = state.mic.recording().get() || state.mic.listening().get();
    if live && crate::canvas::live_waterfall::is_active() {
        return Some(crate::canvas::live_waterfall::max_freq());
    }
    let first_segment = state.timeline.active().with(|tl| {
        tl.as_ref()
            .map(|t| t.segments.first().map(|s| s.file_index))
    });
    let idx = match first_segment {
        Some(first) => first,
        None => state.library.current_index().get(),
    }?;
    let (max_freq, rate) = state.library.files().with(|files| {
        files
            .get(idx)
            .map(|f| (f.spectrogram.max_freq, f.spectrogram.sample_rate))
    })?;
    // XForm's resampling changes only the spectrogram-type views. The
    // waveform and the dot plot are drawn from the file's own samples.
    let decimate_to = if state.viewmode.main_view().get().is_spectrogram() {
        state.display.decimate_effective().get()
    } else {
        0
    };
    Some(picture_top(max_freq, rate, decimate_to))
}

/// The range (lo, hi) in Hz the view now shown draws from bottom to top.
/// `None` when nothing is loaded.
pub fn view_range(state: AppState) -> Option<(f64, f64)> {
    let top = view_top(state)?;
    Some(shown_range(
        state.view.min_display_freq().get(),
        state.view.max_display_freq().get(),
        top,
    ))
}

/// [`view_top`] for event handlers: reads without subscribing.
pub fn view_top_untracked(state: AppState) -> Option<f64> {
    untrack(|| view_top(state))
}

/// [`view_range`] for event handlers: reads without subscribing.
pub fn view_range_untracked(state: AppState) -> Option<(f64, f64)> {
    untrack(|| view_range(state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{gutter_renderer, spectrogram_renderer};

    #[test]
    fn unzoomed_view_shows_the_whole_picture() {
        assert_eq!(shown_range(None, None, 24_000.0), (0.0, 24_000.0));
    }

    #[test]
    fn zoomed_view_shows_the_zoomed_range() {
        assert_eq!(
            shown_range(Some(27_000.0), Some(100_000.0), 128_000.0),
            (27_000.0, 100_000.0)
        );
        assert_eq!(
            shown_range(Some(2_000.0), None, 12_800.0),
            (2_000.0, 12_800.0)
        );
    }

    #[test]
    fn a_preset_above_the_top_stops_at_the_top() {
        // The 0 to 50 kHz preset on a 48 kHz file.
        assert_eq!(
            shown_range(Some(0.0), Some(50_000.0), 24_000.0),
            (0.0, 24_000.0)
        );
    }

    #[test]
    fn an_empty_or_inverted_range_shows_the_whole_picture() {
        assert_eq!(
            shown_range(Some(30_000.0), Some(50_000.0), 24_000.0),
            (0.0, 24_000.0)
        );
        assert_eq!(
            shown_range(Some(-500.0), Some(8_000.0), 24_000.0),
            (0.0, 8_000.0)
        );
    }

    #[test]
    fn resampled_display_lowers_the_top() {
        assert_eq!(picture_top(96_000.0, 192_000, 0), 96_000.0);
        assert_eq!(picture_top(96_000.0, 192_000, 48_000), 24_000.0);
        // Resampling to the file's own rate or above changes nothing.
        assert_eq!(picture_top(24_000.0, 48_000, 48_000), 24_000.0);
        assert_eq!(picture_top(24_000.0, 48_000, 96_000), 24_000.0);
    }

    #[test]
    fn label_step_follows_the_span() {
        assert_eq!(label_step(5_000.0), 1_000.0);
        assert_eq!(label_step(5_001.0), 5_000.0);
        assert_eq!(label_step(25_000.0), 5_000.0);
        assert_eq!(label_step(25_001.0), 10_000.0);
    }

    #[test]
    fn label_freqs_cover_the_range() {
        assert_eq!(
            label_freqs(0.0, 24_000.0),
            vec![5_000.0, 10_000.0, 15_000.0, 20_000.0]
        );
        assert_eq!(
            label_freqs(27_000.0, 100_000.0),
            (3..10).map(|k| k as f64 * 10_000.0).collect::<Vec<_>>()
        );
        assert_eq!(
            label_freqs(2_700.0, 6_000.0),
            vec![3_000.0, 4_000.0, 5_000.0]
        );
    }

    /// The strip and the spectrogram map each labelled frequency of a zoomed
    /// range to the same height, and the strip maps that height back to the
    /// same frequency (what a drag on the strip selects).
    #[test]
    fn strip_and_spectrogram_put_labels_at_the_same_height() {
        let h = 517.0;
        for (min_display, max_display, top) in [
            (None, None, 12_800.0),
            (Some(2_700.0), Some(10_000.0), 12_800.0),
            (Some(27_000.0), Some(100_000.0), 128_000.0),
            (Some(0.0), Some(50_000.0), 24_000.0),
        ] {
            let (lo, hi) = shown_range(min_display, max_display, top);
            for f in label_freqs(lo, hi) {
                let strip_y = gutter_renderer::freq_to_y(f, lo, hi, h);
                let view_y = spectrogram_renderer::freq_to_y(f, lo, hi, h);
                assert!(
                    (strip_y - view_y).abs() < 1e-9,
                    "{f} Hz: {strip_y} vs {view_y}"
                );
                let back = gutter_renderer::y_to_freq(strip_y, lo, hi, h);
                assert!((back - f).abs() < 1e-6, "{f} Hz read back as {back}");
            }
        }
    }
}
