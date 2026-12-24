// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
/// How far across the view the "play here" mark is, for each
/// [`crate::state::PlayheadPosition`].
pub const PLAYHEAD_LEFT_FRACTION: f64 = 0.10;
pub const PLAYHEAD_CENTRE_FRACTION: f64 = 0.50;
pub const PLAYHEAD_RIGHT_FRACTION: f64 = 0.90;

/// Maximum zoom level (pixels per baseline column).
/// At zoom=512 one sample is 1 px wide, and so is a column of the finest
/// spectrogram tiles (hop 1). Here both are 24 px wide, so that the single
/// cells of the spectrogram can be seen.
pub const MAX_ZOOM: f64 = 24.0 * 512.0;
pub const MIN_ZOOM: f64 = 0.02;

pub fn visible_time(canvas_width: f64, zoom: f64, time_resolution: f64) -> f64 {
    if canvas_width <= 0.0 || zoom <= 0.0 || time_resolution <= 0.0 {
        0.0
    } else {
        (canvas_width / zoom) * time_resolution
    }
}

/// The time at the "play here" mark, `fraction` of the way across the view.
pub fn play_from_here_time(scroll_offset: f64, visible_time: f64, fraction: f64) -> f64 {
    scroll_offset + visible_time * fraction
}

pub fn scroll_for_play_from_here(target_time: f64, visible_time: f64, fraction: f64) -> f64 {
    target_time - visible_time * fraction
}

/// How far the view may scroll when playback can start from the "play here"
/// mark: far enough for the mark, `fraction` of the way across, to reach both
/// ends of the recording. 0 is always allowed, so a recording shorter than
/// the view stays at the left edge.
fn scroll_bounds(duration: f64, visible_time: f64, fraction: f64) -> (f64, f64) {
    if visible_time <= 0.0 {
        return (0.0, duration.max(0.0));
    }

    let lead_in = visible_time * fraction;
    let min_scroll = -lead_in;
    let max_scroll = (duration - lead_in).max(0.0);
    (min_scroll, max_scroll)
}

pub fn standard_scroll_bounds(duration: f64, visible_time: f64) -> (f64, f64) {
    if visible_time <= 0.0 {
        return (0.0, duration.max(0.0));
    }
    (0.0, (duration - visible_time).max(0.0))
}

/// `here_fraction` is where the "play here" mark is across the view, or
/// `None` when playback doesn't start from it
/// ([`crate::state::AppState::here_fraction`]).
pub fn scroll_bounds_for_mode(
    duration: f64,
    visible_time: f64,
    here_fraction: Option<f64>,
) -> (f64, f64) {
    match here_fraction {
        Some(fraction) => scroll_bounds(duration, visible_time, fraction),
        None => standard_scroll_bounds(duration, visible_time),
    }
}

pub fn clamp_scroll_for_mode(
    scroll_offset: f64,
    duration: f64,
    visible_time: f64,
    here_fraction: Option<f64>,
) -> f64 {
    let (min_scroll, max_scroll) = scroll_bounds_for_mode(duration, visible_time, here_fraction);
    scroll_offset.clamp(min_scroll, max_scroll)
}

/// The scroll position that follows the playhead, before clamping, or `None`
/// while the picture should stand still. The playhead stays `fraction` of the
/// way across the view and the picture scrolls under it. Before it gets there
/// (at the start of a recording) the picture stands still and the playhead
/// moves.
pub fn follow_scroll(
    fraction: f64,
    playhead: f64,
    scroll_offset: f64,
    visible_time: f64,
) -> Option<f64> {
    let rel = playhead - scroll_offset;
    (rel < 0.0 || rel > visible_time * fraction).then(|| playhead - visible_time * fraction)
}

/// How far the picture has scrolled, moved to a whole pixel. A spectrogram is
/// drawn at such a scroll. At a part of a pixel, each pixel would show slightly
/// different columns in every frame, and short calls would flicker while the
/// picture scrolls. In 3D the heights of the surface would change too (see
/// `level` in the vertex shader).
pub fn whole_px_scroll(scroll: f64, px_per_sec: f64) -> f64 {
    if px_per_sec > 0.0 {
        (scroll * px_per_sec).round() / px_per_sec
    } else {
        scroll
    }
}

pub fn data_window(scroll_offset: f64, visible_time: f64, duration: f64) -> Option<(f64, f64)> {
    if visible_time <= 0.0 || duration <= 0.0 {
        return None;
    }

    let data_start = scroll_offset.max(0.0);
    let data_end = (scroll_offset + visible_time).min(duration);
    if data_end <= data_start {
        None
    } else {
        Some((data_start, data_end))
    }
}

/// Compute zoom level for live recording so that a comfortable duration is visible.
/// Uses sqrt(canvas_width) scaling: ~8s on mobile (320px), ~15s on desktop (1200px).
pub fn recording_zoom(canvas_width: f64, time_resolution: f64) -> f64 {
    if canvas_width <= 0.0 || time_resolution <= 0.0 {
        return 1.0;
    }
    let target_secs = (canvas_width.sqrt() * 0.45).clamp(8.0, 20.0);
    (canvas_width * time_resolution / target_secs).max(0.005)
}

/// Compute zoom level that fits `duration` seconds into the canvas.
pub fn fit_zoom(canvas_width: f64, time_resolution: f64, duration: f64) -> f64 {
    if canvas_width <= 0.0 || time_resolution <= 0.0 || duration <= 0.0 {
        return 1.0;
    }
    (canvas_width * time_resolution / duration).clamp(MIN_ZOOM, MAX_ZOOM)
}

pub fn data_region_px(
    scroll_offset: f64,
    visible_time: f64,
    duration: f64,
    canvas_width: f64,
) -> Option<(f64, f64, f64, f64)> {
    let (data_start, data_end) = data_window(scroll_offset, visible_time, duration)?;
    let px_per_sec = canvas_width / visible_time;
    let dst_x = (data_start - scroll_offset) * px_per_sec;
    let dst_w = (data_end - data_start) * px_per_sec;
    Some((data_start, data_end, dst_x, dst_w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_reaches_both_ends_of_the_recording() {
        for fraction in [
            PLAYHEAD_LEFT_FRACTION,
            PLAYHEAD_CENTRE_FRACTION,
            PLAYHEAD_RIGHT_FRACTION,
        ] {
            let (lo, hi) = scroll_bounds_for_mode(10.0, 2.0, Some(fraction));
            assert!((play_from_here_time(lo, 2.0, fraction) - 0.0).abs() < 1e-9);
            assert!((play_from_here_time(hi, 2.0, fraction) - 10.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_recording_shorter_than_the_view_can_stay_at_the_left_edge() {
        let scroll = clamp_scroll_for_mode(0.0, 1.0, 4.0, Some(PLAYHEAD_RIGHT_FRACTION));
        assert_eq!(scroll, 0.0);
    }

    #[test]
    fn playhead_moves_to_its_place_and_then_the_picture_scrolls() {
        assert_eq!(follow_scroll(0.5, 0.4, 0.0, 2.0), None);
        assert_eq!(follow_scroll(0.5, 1.5, 0.0, 2.0), Some(0.5));
        // The playhead is left of the view.
        assert_eq!(follow_scroll(0.5, 3.0, 5.0, 2.0), Some(2.0));
    }
}
