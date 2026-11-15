//! The frequency range the main view shows, bottom to top.
//!
//! The spectrogram (also Flow and Resonators), the dot plot, the frequency
//! strip beside each view (`BandGutter`) and the pointer mapping all take
//! their range from here, so a frequency is drawn at the same height on the
//! strip as in the view, and a drag on the strip selects the frequencies its
//! labels show.

use crate::state::store_fields::*;
use crate::state::{AppState, MainView};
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

/// The spacings (Hz) a frequency scale's labels can have. There is no 2 or
/// 200: with 5 kHz next after 1 kHz, a 48 kHz file's 0 to 24 kHz keeps its
/// labels at 5, 10, 15 and 20 kHz, with the 1 kHz minor ticks between them.
/// 20 kHz keeps 0 to 192 kHz from jumping straight to 50 kHz labels.
const LABEL_STEPS_HZ: [f64; 7] = [100.0, 500.0, 1_000.0, 5_000.0, 10_000.0, 20_000.0, 50_000.0];

/// The smallest gap (px) between two labels on a frequency scale.
pub const MIN_LABEL_GAP_PX: f64 = 36.0;

/// Spacing (Hz) of the labelled frequencies on a scale `span` Hz tall drawn
/// `height_px` tall: the smallest of [`LABEL_STEPS_HZ`] that puts labels at
/// least [`MIN_LABEL_GAP_PX`] apart, so a short or deeply zoomed scale still
/// has labels and a tall range on a phone does not crowd them. The strip
/// and the labels inside the spectrogram both use it, so their labels are
/// at the same heights.
pub fn label_step(span: f64, height_px: f64) -> f64 {
    let min_step = span.max(0.0) * MIN_LABEL_GAP_PX / height_px.max(1.0);
    LABEL_STEPS_HZ
        .iter()
        .copied()
        .find(|&step| step >= min_step)
        .unwrap_or(LABEL_STEPS_HZ[LABEL_STEPS_HZ.len() - 1])
}

/// The labelled frequencies from `lo` up to (not including) `hi` on a scale
/// `height_px` tall: the multiples of [`label_step`], starting at one step
/// (0 Hz has no label).
pub fn label_freqs(lo: f64, hi: f64, height_px: f64) -> Vec<f64> {
    let step = label_step(hi - lo, height_px);
    let first = ((lo / step).ceil() as i64).max(1);
    (first..)
        .map(|k| k as f64 * step)
        .take_while(|&f| f < hi)
        .collect()
}

/// The text of the label at `freq` Hz on a scale whose labels are `step` Hz
/// apart, in kHz: "45", or with one decimal when the labels are less than
/// 1 kHz apart ("10.5", "11.0").
pub fn label_text(freq: f64, step: f64) -> String {
    if step < 1_000.0 {
        format!("{:.1}", freq / 1000.0)
    } else {
        format!("{}", (freq / 1000.0).round() as i64)
    }
}

/// What decides the range the main view draws: which view it is, what it
/// draws from, XForm's resampling and the frequency zoom. [`view_range`]
/// reads it from the app's state; [`range_of`] turns it into a range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisInputs {
    pub view: MainView,
    /// The live waterfall's Nyquist frequency (Hz) while listening or
    /// recording, `None` otherwise.
    pub live_top: Option<f64>,
    /// The current file's Nyquist frequency (Hz) and sample rate (in
    /// timeline mode, the first segment's file). `None` when no file is open.
    pub file: Option<(f64, u32)>,
    /// The rate XForm resamples the display to, 0 when it does not.
    pub decimate_to: u32,
    /// The frequency zoom: `None` at an end that is not zoomed.
    pub min_display: Option<f64>,
    pub max_display: Option<f64>,
}

/// True when the view draws the live waterfall rather than the current
/// file. The spectrogram-type views draw the waterfall while listening or
/// recording, whatever file is selected; the waveform and the dot plot
/// always draw the selected file.
pub fn draws_live(inputs: &AxisInputs) -> bool {
    inputs.live_top.is_some() && inputs.view.is_spectrogram()
}

/// The Nyquist frequency of what the view draws: the live waterfall's or the
/// current file's, before XForm's resampling. `None` when nothing is loaded.
pub fn nyquist_of(inputs: &AxisInputs) -> Option<f64> {
    if draws_live(inputs) {
        return inputs.live_top;
    }
    inputs
        .file
        .map(|(max_freq, _)| max_freq)
        .or(inputs.live_top)
}

/// The top of the view's picture: [`nyquist_of`], lowered by XForm's
/// resampling on the spectrogram-type views (the waveform and the dot plot
/// are drawn from the file's own samples).
pub fn top_of(inputs: &AxisInputs) -> Option<f64> {
    if draws_live(inputs) {
        return inputs.live_top;
    }
    match inputs.file {
        Some((max_freq, rate)) => {
            let decimate_to = if inputs.view.is_spectrogram() {
                inputs.decimate_to
            } else {
                0
            };
            Some(picture_top(max_freq, rate, decimate_to))
        }
        None => inputs.live_top,
    }
}

/// True when the view draws frequency up its height, so the frequency zoom
/// applies to it: the spectrogram, Flow, Resonators and the dot plot. The
/// waveform draws amplitude, and its frequency strip is there to pick a band
/// from, so the strip shows the whole range and does not zoom. A zoomed
/// range beside the waveform would match nothing drawn and would hide part
/// of the range the band can be picked from.
pub fn zooms(view: MainView) -> bool {
    matches!(
        view,
        MainView::Spectrogram | MainView::Flow | MainView::Resonators | MainView::ZcChart
    )
}

/// The range (lo, hi) in Hz the view draws from bottom to top: the frequency
/// zoom on the picture's top ([`shown_range`]), or the whole picture on a
/// view the zoom does not apply to ([`zooms`]). `None` when nothing is
/// loaded.
pub fn range_of(inputs: &AxisInputs) -> Option<(f64, f64)> {
    let top = top_of(inputs)?;
    if !zooms(inputs.view) {
        return Some((0.0, top));
    }
    Some(shown_range(inputs.min_display, inputs.max_display, top))
}

/// The [`AxisInputs`] for the view now shown. Reads signals with `get`, so an
/// Effect that calls it runs again when they change.
pub fn inputs(state: AppState) -> AxisInputs {
    let live = state.mic.recording().get() || state.mic.listening().get();
    let live_top = (live && crate::canvas::live_waterfall::is_active())
        .then(crate::canvas::live_waterfall::max_freq);
    let first_segment = state.timeline.active().with(|tl| {
        tl.as_ref()
            .map(|t| t.segments.first().map(|s| s.file_index))
    });
    let idx = match first_segment {
        Some(first) => first,
        None => state.library.current_index().get(),
    };
    let file = idx.and_then(|idx| {
        state.library.files().with(|files| {
            files
                .get(idx)
                .map(|f| (f.spectrogram.max_freq, f.spectrogram.sample_rate))
        })
    });
    AxisInputs {
        view: state.viewmode.main_view().get(),
        live_top,
        file,
        decimate_to: state.display.decimate_effective().get(),
        min_display: state.view.min_display_freq().get(),
        max_display: state.view.max_display_freq().get(),
    }
}

/// The top of the picture ([`top_of`]) for the view now shown. `None` when
/// nothing is loaded. Reads signals with `get`.
pub fn view_top(state: AppState) -> Option<f64> {
    top_of(&inputs(state))
}

/// The range (lo, hi) in Hz the view now shown draws from bottom to top
/// ([`range_of`]). `None` when nothing is loaded. Reads signals with `get`.
pub fn view_range(state: AppState) -> Option<(f64, f64)> {
    range_of(&inputs(state))
}

/// [`nyquist_of`] for the view now shown, for event handlers: reads without
/// subscribing.
pub fn view_nyquist_untracked(state: AppState) -> Option<f64> {
    untrack(|| nyquist_of(&inputs(state)))
}

/// [`view_top`] for event handlers: reads without subscribing.
pub fn view_top_untracked(state: AppState) -> Option<f64> {
    untrack(|| view_top(state))
}

/// [`view_range`] for event handlers: reads without subscribing.
pub fn view_range_untracked(state: AppState) -> Option<(f64, f64)> {
    untrack(|| view_range(state))
}

/// Which entry of the Freq Range list the range drawn matches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RangeEntry {
    /// The whole picture.
    Full,
    /// The preset at this index: 0 Hz up to its top.
    Preset(usize),
    /// Any other range, such as one set with Shift+wheel or a pinch.
    Other,
}

/// The entry of the Freq Range list for the range (lo, hi) drawn on a
/// picture `top` Hz tall, given the presets' tops (Hz, each from 0 Hz). A
/// preset at or above the top draws the whole picture, so that range is
/// [`RangeEntry::Full`].
pub fn range_entry(lo: f64, hi: f64, top: f64, preset_tops: &[f64]) -> RangeEntry {
    if lo <= 1.0 && hi >= top - 1.0 {
        return RangeEntry::Full;
    }
    if lo <= 1.0 {
        if let Some(i) = preset_tops.iter().position(|&p| (p - hi).abs() < 100.0) {
            return RangeEntry::Preset(i);
        }
    }
    RangeEntry::Other
}

/// The smallest span (Hz) a wheel or pinch zoom shows.
pub const MIN_ZOOM_SPAN_HZ: f64 = 500.0;

/// The range after a zoom by `factor` (above 1 zooms out) around `anchor`
/// Hz, from the range (lo, hi) shown: `anchor` stays at the same height.
/// The span is at least [`MIN_ZOOM_SPAN_HZ`] and the range stays within
/// 0..`top`, the top of the picture. The Shift+wheel zoom on the view and on
/// the frequency strip both use it.
pub fn zoom_range(lo: f64, hi: f64, anchor: f64, factor: f64, top: f64) -> (f64, f64) {
    let span = (hi - lo).max(1.0);
    let frac = ((anchor - lo) / span).clamp(0.0, 1.0);
    let new_span = (span * factor).clamp(MIN_ZOOM_SPAN_HZ.min(top), top);
    let new_lo = (anchor - frac * new_span).clamp(0.0, (top - new_span).max(0.0));
    (new_lo, new_lo + new_span)
}

/// The range (lo, hi) moved up by `delta` Hz (down when negative), keeping
/// its span and staying within 0..`top`.
pub fn pan_range(lo: f64, hi: f64, delta: f64, top: f64) -> (f64, f64) {
    let span = (hi - lo).clamp(0.0, top);
    let new_lo = (lo + delta).clamp(0.0, (top - span).max(0.0));
    (new_lo, new_lo + span)
}

/// The frequency zoom to store for the range (lo, hi) on a picture `top` Hz
/// tall: `None` at both ends when the range is the whole picture. Storing
/// "not zoomed" rather than the top keeps a fully zoomed-out view whole when
/// the top changes, for example when XForm's resampling is turned off.
pub fn zoom_to_store(lo: f64, hi: f64, top: f64) -> (Option<f64>, Option<f64>) {
    if lo <= 1.0 && hi >= top - 1.0 {
        (None, None)
    } else {
        (Some(lo), Some(hi))
    }
}

/// Stores the frequency zoom for the range (lo, hi) on the picture of the
/// view now shown ([`zoom_to_store`]).
pub fn set_zoom(state: AppState, lo: f64, hi: f64) {
    let top = view_top_untracked(state).unwrap_or(hi);
    let (min, max) = zoom_to_store(lo, hi, top);
    state.view.min_display_freq().set(min);
    state.view.max_display_freq().set(max);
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
    fn label_step_keeps_labels_apart_on_any_span_and_height() {
        // A 48 kHz file on a desktop or a phone: every 5 kHz.
        assert_eq!(label_step(24_000.0, 532.0), 5_000.0);
        assert_eq!(label_step(24_000.0, 370.0), 5_000.0);
        // A 192 kHz file: every 10 kHz.
        assert_eq!(label_step(96_000.0, 532.0), 10_000.0);
        assert_eq!(label_step(96_000.0, 370.0), 10_000.0);
        // A 500 kHz file on a phone: every 50 kHz, not 24 labels 15 px apart.
        assert_eq!(label_step(250_000.0, 370.0), 50_000.0);
        // Just past a 5 kHz span, and the smallest span the zoom allows.
        assert_eq!(label_step(5_400.0, 533.0), 500.0);
        assert_eq!(label_step(500.0, 533.0), 100.0);
    }

    /// Any span on any height gets at least 2 labels at least
    /// MIN_LABEL_GAP_PX apart. The fewest come just after a 5x jump in
    /// LABEL_STEPS_HZ (1 to 5 kHz, 100 to 500 Hz).
    #[test]
    fn every_zoom_has_labels_at_least_36_px_apart() {
        for h in [370.0, 533.0, 800.0] {
            for (lo, hi) in [
                (10_320.0, 10_820.0),
                (2_300.0, 7_800.0),
                (5_400.0, 10_850.0),
                (0.0, 12_800.0),
                (0.0, 24_000.0),
                (36_000.0, 60_000.0),
                (0.0, 96_000.0),
                (0.0, 250_000.0),
            ] {
                let freqs = label_freqs(lo, hi, h);
                assert!(freqs.len() >= 2, "{lo}-{hi} Hz on {h} px: {freqs:?}");
                let gap = (freqs[1] - freqs[0]) / (hi - lo) * h;
                assert!(gap >= MIN_LABEL_GAP_PX, "{lo}-{hi} Hz on {h} px: {gap} px");
            }
        }
        // The two cases the old span-only rule got wrong on a 533 px strip:
        // no label at the deepest zoom, and one just past a 5 kHz span.
        assert_eq!(label_freqs(10_320.0, 10_820.0, 533.0).len(), 5);
        assert_eq!(label_freqs(2_300.0, 7_800.0, 533.0).len(), 11);
    }

    #[test]
    fn labels_closer_than_1_khz_have_one_decimal() {
        assert_eq!(label_text(45_000.0, 5_000.0), "45");
        assert_eq!(label_text(10_500.0, 500.0), "10.5");
        assert_eq!(label_text(11_000.0, 500.0), "11.0");
        assert_eq!(label_text(10_400.0, 100.0), "10.4");
    }

    #[test]
    fn label_freqs_cover_the_range() {
        assert_eq!(
            label_freqs(0.0, 24_000.0, 532.0),
            vec![5_000.0, 10_000.0, 15_000.0, 20_000.0]
        );
        assert_eq!(
            label_freqs(27_000.0, 100_000.0, 300.0),
            (3..10).map(|k| k as f64 * 10_000.0).collect::<Vec<_>>()
        );
        assert_eq!(
            label_freqs(2_700.0, 6_000.0, 200.0),
            vec![3_000.0, 4_000.0, 5_000.0]
        );
    }

    fn with_file(view: MainView) -> AxisInputs {
        AxisInputs {
            view,
            live_top: None,
            file: Some((96_000.0, 192_000)),
            decimate_to: 0,
            min_display: None,
            max_display: None,
        }
    }

    /// While listening, the spectrogram-type views draw the live waterfall,
    /// and the waveform and the dot plot draw the selected file. Each view's
    /// range comes from what that view draws.
    #[test]
    fn while_listening_each_view_gets_the_range_of_what_it_draws() {
        let listening = |view| AxisInputs {
            live_top: Some(22_050.0),
            ..with_file(view)
        };
        for view in [MainView::Spectrogram, MainView::Flow, MainView::Resonators] {
            assert_eq!(
                range_of(&listening(view)),
                Some((0.0, 22_050.0)),
                "{view:?}"
            );
        }
        for view in [MainView::Waveform, MainView::ZcChart] {
            assert_eq!(
                range_of(&listening(view)),
                Some((0.0, 96_000.0)),
                "{view:?}"
            );
            assert_eq!(nyquist_of(&listening(view)), Some(96_000.0), "{view:?}");
        }
        // With no file open, every view shows the waterfall's range.
        let no_file = AxisInputs {
            file: None,
            ..listening(MainView::ZcChart)
        };
        assert_eq!(range_of(&no_file), Some((0.0, 22_050.0)));
        assert_eq!(
            range_of(&AxisInputs {
                live_top: None,
                ..no_file
            }),
            None
        );
    }

    /// The Freq Range list names the range drawn: the 0 to 50 kHz preset on
    /// a 48 kHz file draws the whole file, and a Shift+wheel zoom is neither
    /// the whole file nor a preset.
    #[test]
    fn the_freq_range_list_names_the_range_drawn() {
        let presets = [20_000.0, 50_000.0, 100_000.0, 192_000.0];
        assert_eq!(
            range_entry(0.0, 24_000.0, 24_000.0, &presets),
            RangeEntry::Full
        );
        assert_eq!(
            range_entry(0.0, 50_000.0, 96_000.0, &presets),
            RangeEntry::Preset(1)
        );
        assert_eq!(
            range_entry(0.0, 20_000.0, 24_000.0, &presets),
            RangeEntry::Preset(0)
        );
        assert_eq!(
            range_entry(5_700.0, 16_100.0, 24_000.0, &presets),
            RangeEntry::Other
        );
        assert_eq!(
            range_entry(0.0, 12_000.0, 24_000.0, &presets),
            RangeEntry::Other
        );
    }

    /// The waveform's strip shows the whole range; the views that draw
    /// frequency show the zoom.
    #[test]
    fn only_views_that_draw_frequency_are_zoomed() {
        let zoomed = |view| AxisInputs {
            min_display: Some(5_000.0),
            max_display: Some(15_000.0),
            ..with_file(view)
        };
        assert_eq!(range_of(&zoomed(MainView::Waveform)), Some((0.0, 96_000.0)));
        for view in [
            MainView::Spectrogram,
            MainView::Flow,
            MainView::Resonators,
            MainView::ZcChart,
        ] {
            assert_eq!(
                range_of(&zoomed(view)),
                Some((5_000.0, 15_000.0)),
                "{view:?}"
            );
        }
    }

    /// XForm's resampling lowers the top of the spectrogram-type views only.
    #[test]
    fn resampling_lowers_only_the_spectrogram_views() {
        let resampled = |view| AxisInputs {
            decimate_to: 48_000,
            ..with_file(view)
        };
        assert_eq!(top_of(&resampled(MainView::Spectrogram)), Some(24_000.0));
        assert_eq!(top_of(&resampled(MainView::ZcChart)), Some(96_000.0));
        // The Nyquist frequency is the file's either way.
        assert_eq!(
            nyquist_of(&resampled(MainView::Spectrogram)),
            Some(96_000.0)
        );
    }

    #[test]
    fn zoom_keeps_the_anchor_and_stays_within_the_picture() {
        // Zoom in by half around 10 kHz on 0-24 kHz: 10 kHz stays 5/12 of
        // the way up.
        let (lo, hi) = zoom_range(0.0, 24_000.0, 10_000.0, 0.5, 24_000.0);
        assert!(
            (lo - 5_000.0).abs() < 1e-6 && (hi - 17_000.0).abs() < 1e-6,
            "{lo}-{hi}"
        );
        // Zooming out never goes past the top: on XForm's 0-24 kHz picture of
        // a 192 kHz file the top is 24 kHz, not 96 kHz.
        assert_eq!(
            zoom_range(5_000.0, 17_000.0, 10_000.0, 4.0, 24_000.0),
            (0.0, 24_000.0)
        );
        assert_eq!(
            zoom_range(20_000.0, 24_000.0, 23_000.0, 1.15, 24_000.0).1,
            24_000.0
        );
        // Zooming in stops at the smallest span.
        let (lo, hi) = zoom_range(10_000.0, 10_600.0, 10_300.0, 0.5, 24_000.0);
        assert!((hi - lo - MIN_ZOOM_SPAN_HZ).abs() < 1e-6);
    }

    #[test]
    fn pan_keeps_the_span_and_stays_within_the_picture() {
        assert_eq!(
            pan_range(5_000.0, 15_000.0, 2_000.0, 24_000.0),
            (7_000.0, 17_000.0)
        );
        assert_eq!(
            pan_range(5_000.0, 15_000.0, 20_000.0, 24_000.0),
            (14_000.0, 24_000.0)
        );
        assert_eq!(
            pan_range(5_000.0, 15_000.0, -20_000.0, 24_000.0),
            (0.0, 10_000.0)
        );
    }

    #[test]
    fn a_zoom_to_the_whole_picture_is_stored_as_not_zoomed() {
        assert_eq!(zoom_to_store(0.0, 24_000.0, 24_000.0), (None, None));
        assert_eq!(
            zoom_to_store(0.0, 12_000.0, 24_000.0),
            (Some(0.0), Some(12_000.0))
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
            for f in label_freqs(lo, hi, h) {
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
