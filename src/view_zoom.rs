// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Zooming the main view's time and frequency scales around a point: used by
//! the zoom corner (`components/zoom_corner.rs`), the selection's Zoom button
//! and the Full range button. The mouse wheel handlers on the spectrogram and
//! the kHz strip share the frequency maths ([`zoomed_freq_range`]).

use crate::state::store_fields::*;
use crate::state::{AppState, Selection};
use crate::viewport;
use leptos::prelude::*;

/// Factor per mouse wheel step for the time scale, as Ctrl+wheel uses.
pub const TIME_WHEEL_STEP: f64 = 1.1;
/// Factor per mouse wheel step for the kHz scale, as Shift+wheel uses.
pub const FREQ_WHEEL_STEP: f64 = 1.15;
/// The smallest frequency range the view shows, in Hz.
pub const MIN_FREQ_SPAN: f64 = 500.0;
/// Share of a selection's length (and of its frequency band) left free on
/// each side when the view zooms to it.
const SELECTION_MARGIN: f64 = 0.05;

/// The new frequency range of a view showing `lo`..`hi` Hz when its span
/// changes to `new_span`. The frequency `anchor_frac` of the way up the view
/// (0 at the bottom, 1 at the top) stays at the same height. The range stays
/// inside 0..`ceiling`, and the span is at least [`MIN_FREQ_SPAN`] (or the
/// whole range, when that is smaller).
pub fn zoomed_freq_range(
    lo: f64,
    hi: f64,
    anchor_frac: f64,
    new_span: f64,
    ceiling: f64,
) -> (f64, f64) {
    let anchor_freq = lo + anchor_frac * (hi - lo);
    let span = new_span.clamp(MIN_FREQ_SPAN.min(ceiling), ceiling);
    let new_lo = (anchor_freq - anchor_frac * span).max(0.0);
    let new_hi = (new_lo + span).min(ceiling);
    ((new_hi - span).max(0.0), new_hi)
}

/// The kHz range the view shows and the top of the recording's range:
/// `(lo, hi, ceiling)`. None with no recording open and no live view.
pub fn freq_view(state: AppState) -> Option<(f64, f64, f64)> {
    untrack(|| freq_view_now(state))
}

/// [`freq_view`], tracked.
pub fn freq_view_now(state: AppState) -> Option<(f64, f64, f64)> {
    if state.no_recording_open() && !state.live_view_shown() {
        return None;
    }
    let ceiling = crate::components::gutter::gutter_nyquist(state);
    if ceiling <= 0.0 {
        return None;
    }
    let hi = state
        .view
        .max_display_freq()
        .get()
        .unwrap_or(ceiling)
        .min(ceiling);
    let lo = state.view.min_display_freq().get().unwrap_or(0.0).max(0.0);
    (hi > lo).then_some((lo, hi, ceiling))
}

fn set_freq_range(state: AppState, (lo, hi): (f64, f64)) {
    state.view.min_display_freq().set(Some(lo));
    state.view.max_display_freq().set(Some(hi));
}

/// Sets the kHz span to `span` Hz around `centre` Hz.
pub fn set_freq_span(state: AppState, centre: f64, span: f64) {
    let Some((_, _, ceiling)) = freq_view(state) else {
        return;
    };
    set_freq_range(state, zoomed_freq_range(centre, centre, 0.5, span, ceiling));
}

/// The frequency band the corner's kHz zoom goes to: the selection's band
/// when it has one, else the HFR band.
fn zoom_band(state: AppState) -> Option<(f64, f64)> {
    untrack(|| {
        state
            .interaction
            .selection()
            .get()
            .and_then(|sel| sel.freq_low.zip(sel.freq_high))
            .filter(|(lo, hi)| hi > lo)
            .or_else(|| state.band_ff_range_untracked())
    })
}

/// The point that stays in place when a view showing `lo`..`hi` is zoomed
/// towards the part `part_lo`..`part_hi` inside it, so that the view shows
/// exactly that part when its span is the part's span: `(value, share of
/// the way across the view)`. None when the part is not inside the view or
/// is not narrower than it.
fn point_kept_towards(lo: f64, hi: f64, part_lo: f64, part_hi: f64) -> Option<(f64, f64)> {
    let span = hi - lo;
    let part = part_hi - part_lo;
    let slack = span * 1e-9;
    if part <= 0.0 || part_lo < lo - slack || part_hi > hi + slack || span <= part * (1.0 + 1e-9) {
        return None;
    }
    let x = (part_lo * span - lo * part) / (span - part);
    Some((x, ((x - lo) / span).clamp(0.0, 1.0)))
}

/// The new range of a view showing `lo`..`hi` Hz when the zoom corner
/// changes its span to `new_span`. With no band, the lowest frequency shown
/// stays. With a `band` inside the view, the view closes in on the band;
/// narrower than the band, it shows the band's low end.
pub fn corner_freq_range(
    lo: f64,
    hi: f64,
    new_span: f64,
    band: Option<(f64, f64)>,
    ceiling: f64,
) -> (f64, f64) {
    if let Some((band_lo, band_hi)) = band {
        if let Some((_, frac)) = point_kept_towards(lo, hi, band_lo, band_hi) {
            return if new_span >= band_hi - band_lo {
                zoomed_freq_range(lo, hi, frac, new_span, ceiling)
            } else {
                zoomed_freq_range(band_lo, band_lo, 0.0, new_span, ceiling)
            };
        }
    }
    zoomed_freq_range(lo, hi, 0.0, new_span, ceiling)
}

/// The zoom corner sets the kHz span of a view that showed `lo`..`hi` Hz to
/// `new_span` Hz ([`corner_freq_range`]).
pub fn corner_set_freq_span(state: AppState, lo: f64, hi: f64, new_span: f64) {
    let Some((_, _, ceiling)) = freq_view(state) else {
        return;
    };
    set_freq_range(
        state,
        corner_freq_range(lo, hi, new_span, zoom_band(state), ceiling),
    );
}

/// The zoom corner zooms the kHz scale by `factor`: a factor over 1 shows a
/// wider range.
pub fn corner_zoom_freq_by(state: AppState, factor: f64) {
    if let Some((lo, hi, _)) = freq_view(state) {
        corner_set_freq_span(state, lo, hi, (hi - lo) * factor);
    }
}

/// Shows the recording's whole frequency range, as the Range menu's "Full" did.
pub fn show_full_freq(state: AppState) {
    state.view.min_display_freq().set(None);
    state.view.max_display_freq().set(None);
}

/// What the time zoom needs to know about the main view.
#[derive(Clone, Copy, Debug)]
pub struct TimeView {
    /// Seconds per spectrogram column.
    pub time_res: f64,
    /// Length of the recording or timeline, in seconds.
    pub duration: f64,
    pub canvas_w: f64,
    pub zoom: f64,
    pub scroll: f64,
    /// The live waterfall is shown.
    pub live: bool,
    /// The live view keeps its newest sound at the right edge.
    pub following: bool,
}

impl TimeView {
    pub fn visible(&self) -> f64 {
        viewport::visible_time(self.canvas_w, self.zoom, self.time_res)
    }

    /// The time in the middle of the view.
    pub fn centre(&self) -> f64 {
        self.scroll + self.visible() / 2.0
    }
}

/// The main view's time scale now, or None with nothing to zoom.
pub fn time_view(state: AppState) -> Option<TimeView> {
    untrack(|| {
        let live = state.live_view_shown();
        let (time_res, duration) = if live {
            let tr = crate::canvas::live_waterfall::time_resolution();
            (
                tr,
                crate::canvas::live_waterfall::total_columns() as f64 * tr,
            )
        } else {
            if state.no_recording_open() {
                return None;
            }
            state.view_time_scale_untracked()
        };
        let canvas_w = state.viewmode.spectrogram_canvas_width().get();
        if canvas_w <= 0.0 || time_res <= 0.0 {
            return None;
        }
        Some(TimeView {
            time_res,
            duration,
            canvas_w,
            zoom: state.view.zoom_level().get(),
            scroll: state.view.scroll_offset().get(),
            live,
            following: live_following(state),
        })
    })
}

/// True while the live view keeps its newest sound at the right edge (no pan
/// is holding it back).
pub fn live_following(state: AppState) -> bool {
    state.mic.scroll_user_pan_until().get_untracked() <= js_sys::Date::now()
}

/// The scroll offset that puts the live view's newest sound at the right
/// edge, inside the part of the live sound still kept.
pub fn live_edge_scroll(visible_time: f64) -> f64 {
    let now = crate::canvas::live_waterfall::total_time();
    let oldest = crate::canvas::live_waterfall::oldest_time();
    (now - visible_time).max(oldest).max(0.0)
}

/// Sets the time zoom to `new_zoom` (clamped to the zoom limits) with
/// `centre` seconds in the middle of the view. `tv` is the view when the
/// gesture began. In the live view, a view that was following the newest
/// sound goes on following it, as a pinch does.
pub fn set_time_zoom(state: AppState, tv: TimeView, new_zoom: f64, centre: f64) {
    set_time_zoom_at(state, tv, new_zoom, centre, 0.5);
}

/// The share of the way across the element under the pointer, 0 at its left
/// edge and 1 at its right edge. 0.5 when the element has no width.
pub fn pointer_x_frac(ev: &web_sys::MouseEvent) -> f64 {
    use wasm_bindgen::JsCast;
    let Some(el) = ev
        .target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
    else {
        return 0.5;
    };
    let rect = el.get_bounding_client_rect();
    if rect.width() <= 0.0 {
        return 0.5;
    }
    ((ev.client_x() as f64 - rect.left()) / rect.width()).clamp(0.0, 1.0)
}

/// Ctrl+wheel over a view: zooms time by one wheel step, and the time under
/// the pointer stays under the pointer.
pub fn wheel_zoom_time(state: AppState, ev: &web_sys::WheelEvent) {
    let Some(tv) = time_view(state) else {
        return;
    };
    let factor = if ev.delta_y() > 0.0 { 0.9 } else { 1.1 };
    let frac = pointer_x_frac(ev);
    let time = tv.scroll + frac * tv.visible();
    set_time_zoom_at(state, tv, tv.zoom * factor, time, frac);
}

/// The playhead's share of the way across the view while the view follows it: a recording
/// plays, "Follow playhead" is on, and the user has not scrolled away from the playhead.
fn followed_playhead(state: AppState, tv: TimeView) -> Option<(f64, f64)> {
    untrack(|| {
        if tv.live || !state.playback.is_playing().get() || !state.view.follow_cursor().get() {
            return None;
        }
        let time = state.playback.playhead_time().get();
        let frac = (time - tv.scroll) / tv.visible();
        let in_view = (0.0..=1.0).contains(&frac);
        (in_view || !state.view.follow_suspended().get()).then(|| (time, frac.clamp(0.0, 1.0)))
    })
}

/// Sets the time zoom while the view follows the playhead: the playhead stays where it is
/// across the view, and the view goes on following it. False, and nothing happens, when the
/// view does not follow it. (Any other scroll makes the view stop following for a moment, in
/// which the playhead can leave a view of some milliseconds.)
pub fn zoom_at_playhead(state: AppState, new_zoom: f64) -> bool {
    // The view as it is now: during a drag it has moved on since the press.
    let Some((tv, (time, frac))) =
        time_view(state).and_then(|tv| Some((tv, followed_playhead(state, tv)?)))
    else {
        return false;
    };
    let new_zoom = new_zoom.clamp(viewport::MIN_ZOOM, viewport::MAX_ZOOM);
    let visible = viewport::visible_time(tv.canvas_w, new_zoom, tv.time_res);
    let scroll = viewport::clamp_scroll_for_mode(
        time - visible * frac,
        tv.duration,
        visible,
        state.here_fraction_untracked(),
    );
    state.view.follow_suspended().set(false);
    state.view.follow_visible_since().set(None);
    state.view.zoom_level().set(new_zoom);
    state.view.scroll_offset().set(scroll);
    true
}

/// As [`set_time_zoom`], with `time` seconds placed `frac` of the way across
/// the view (0 at the left edge, 1 at the right edge). While the view follows
/// the playhead, it zooms around that instead ([`zoom_at_playhead`]).
pub fn set_time_zoom_at(state: AppState, tv: TimeView, new_zoom: f64, time: f64, frac: f64) {
    if !zoom_at_playhead(state, new_zoom) {
        place_time_zoom(state, tv, new_zoom, time, frac);
    }
}

fn place_time_zoom(state: AppState, tv: TimeView, new_zoom: f64, time: f64, frac: f64) {
    let new_zoom = new_zoom.clamp(viewport::MIN_ZOOM, viewport::MAX_ZOOM);
    let visible = viewport::visible_time(tv.canvas_w, new_zoom, tv.time_res);
    let scroll = time - visible * frac;
    if tv.live {
        let edge = live_edge_scroll(visible);
        state.view.zoom_level().set(new_zoom);
        if tv.following {
            state.mic.recording_target_scroll().set(edge);
            state.view.scroll_offset().set(edge);
            state.resume_waterfall_follow();
        } else {
            let oldest = crate::canvas::live_waterfall::oldest_time();
            state
                .view
                .scroll_offset()
                .set(scroll.clamp(oldest.min(edge), edge));
            state.suspend_waterfall_follow(2000.0);
        }
    } else {
        state.suspend_follow();
        state.view.zoom_level().set(new_zoom);
        state
            .view
            .scroll_offset()
            .set(viewport::clamp_scroll_for_mode(
                scroll,
                tv.duration,
                visible,
                state.here_fraction_untracked(),
            ));
    }
}

/// The time of the play cursor and its share of the way across the view:
/// the playhead while playing or paused, else the "play here" mark, else the playhead
/// where playback stopped. None when it is outside the view.
fn play_cursor(state: AppState, tv: TimeView) -> Option<(f64, f64)> {
    let visible = tv.visible();
    let time = untrack(|| {
        if crate::audio::playback::has_position(&state) || state.here_fraction().is_none() {
            state.playback.playhead_time().get()
        } else {
            state.play_mark_time(tv.scroll, visible)
        }
    });
    let frac = (time - tv.scroll) / visible;
    (0.0..=1.0).contains(&frac).then_some((time, frac))
}

/// The zoom corner sets the time zoom of the view `tv` to `new_zoom`. While the
/// view follows the playhead, that stays in place. Else, with a
/// selection inside the view, the view closes in on the selection; zoomed in
/// further, the play cursor stays in place when it is in the selection, else
/// the selection's middle. With no selection the play cursor stays in place,
/// or the middle of the view when the cursor is outside it.
pub fn corner_set_time_zoom(state: AppState, tv: TimeView, new_zoom: f64) {
    let new_zoom = new_zoom.clamp(viewport::MIN_ZOOM, viewport::MAX_ZOOM);
    let visible = tv.visible();
    let new_visible = viewport::visible_time(tv.canvas_w, new_zoom, tv.time_res);
    let cursor = play_cursor(state, tv);
    let selection = untrack(|| state.interaction.selection().get())
        .map(|sel| (sel.time_start, sel.time_end))
        .filter(|(start, end)| end > start);
    if let Some((start, end)) = selection {
        if let Some((time, frac)) = point_kept_towards(tv.scroll, tv.scroll + visible, start, end) {
            if new_visible >= end - start {
                set_time_zoom_at(state, tv, new_zoom, time, frac);
            } else {
                let time = cursor
                    .map(|(t, _)| t)
                    .filter(|t| (start..=end).contains(t))
                    .unwrap_or((start + end) / 2.0);
                set_time_zoom_at(state, tv, new_zoom, time, (time - start) / (end - start));
            }
            return;
        }
    }
    let (time, frac) = cursor.unwrap_or((tv.centre(), 0.5));
    set_time_zoom_at(state, tv, new_zoom, time, frac);
}

/// The zoom corner zooms time by `factor`: a factor over 1 zooms in.
pub fn corner_zoom_time_by(state: AppState, factor: f64) {
    if let Some(tv) = time_view(state) {
        corner_set_time_zoom(state, tv, tv.zoom * factor);
    }
}

/// Fits the whole recording (or timeline) in the view. Does nothing in the
/// live view, which has no end.
pub fn show_whole_recording(state: AppState) {
    let Some(tv) = time_view(state) else {
        return;
    };
    if tv.live || tv.duration <= 0.0 {
        return;
    }
    let zoom = viewport::fit_zoom(tv.canvas_w, tv.time_res, tv.duration);
    set_time_zoom(state, tv, zoom, tv.duration / 2.0);
}

/// Zooms the view to `sel`: its time span fills the view's width, and its
/// frequency band (when it has one) fills the view's height, each with a
/// small margin.
pub fn zoom_to_selection(state: AppState, sel: Selection) {
    if let Some(tv) = time_view(state) {
        let span = (sel.time_end - sel.time_start).max(0.0);
        if span > 0.0 {
            let shown = span * (1.0 + 2.0 * SELECTION_MARGIN);
            let zoom = tv.canvas_w * tv.time_res / shown;
            // A view parked on the selection stops following the live sound.
            let tv = TimeView {
                following: false,
                ..tv
            };
            place_time_zoom(state, tv, zoom, (sel.time_start + sel.time_end) / 2.0, 0.5);
        }
    }
    if let (Some(lo), Some(hi)) = (sel.freq_low, sel.freq_high) {
        if hi > lo {
            set_freq_span(
                state,
                (lo + hi) / 2.0,
                (hi - lo) * (1.0 + 2.0 * SELECTION_MARGIN),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{corner_freq_range, zoomed_freq_range};

    #[test]
    fn the_corner_keeps_the_lowest_frequency_or_goes_to_the_band() {
        let top = 96_000.0;
        // No band: the lowest frequency shown stays.
        assert_eq!(
            corner_freq_range(10_000.0, 50_000.0, 20_000.0, None, top),
            (10_000.0, 30_000.0)
        );
        // A band inside the view: at the band's span the view is the band.
        let band = Some((40_000.0, 60_000.0));
        let (lo, hi) = corner_freq_range(0.0, top, 20_000.0, band, top);
        assert!((lo - 40_000.0).abs() < 1e-6 && (hi - 60_000.0).abs() < 1e-6);
        // Wider than the band, the band is inside the view.
        let (lo, hi) = corner_freq_range(0.0, top, 48_000.0, band, top);
        assert!(lo < 40_000.0 && hi > 60_000.0 && (hi - lo - 48_000.0).abs() < 1e-6);
        // Narrower than the band: the band's low end.
        assert_eq!(
            corner_freq_range(0.0, top, 5_000.0, band, top),
            (40_000.0, 45_000.0)
        );
        // A band outside the view is not used.
        assert_eq!(
            corner_freq_range(0.0, 30_000.0, 15_000.0, band, top),
            (0.0, 15_000.0)
        );
    }

    #[test]
    fn the_anchor_stays_and_the_range_stays_inside() {
        // Zoom in around the middle of 0..96 kHz.
        let (lo, hi) = zoomed_freq_range(0.0, 96_000.0, 0.5, 48_000.0, 96_000.0);
        assert_eq!((lo, hi), (24_000.0, 72_000.0));
        // Zoom out past the top: the range moves down to fit.
        let (lo, hi) = zoomed_freq_range(60_000.0, 90_000.0, 0.5, 60_000.0, 96_000.0);
        assert_eq!((lo, hi), (36_000.0, 96_000.0));
        // Past the bottom: it starts at 0.
        let (lo, hi) = zoomed_freq_range(0.0, 10_000.0, 0.5, 30_000.0, 96_000.0);
        assert_eq!((lo, hi), (0.0, 30_000.0));
        // Never narrower than 500 Hz, never wider than the whole range.
        let (lo, hi) = zoomed_freq_range(40_000.0, 41_000.0, 0.5, 10.0, 96_000.0);
        assert_eq!((lo, hi), (40_250.0, 40_750.0));
        assert_eq!(
            zoomed_freq_range(0.0, 96_000.0, 0.5, 1e9, 96_000.0),
            (0.0, 96_000.0)
        );
        // A range under 500 Hz wide is shown whole.
        assert_eq!(
            zoomed_freq_range(0.0, 300.0, 0.5, 10.0, 300.0),
            (0.0, 300.0)
        );
    }

    #[test]
    fn a_span_around_a_centre() {
        // The form set_freq_span uses: the centre stays in the middle.
        let (lo, hi) = zoomed_freq_range(30_000.0, 30_000.0, 0.5, 10_000.0, 96_000.0);
        assert_eq!((lo, hi), (25_000.0, 35_000.0));
    }
}
