use crate::annotations::{AnnotationId, AnnotationKind, AnnotationSet};
use crate::canvas::overlays::{
    comb_band_px, comb_knob, comb_label_min_px, COMB_KNOB_PX, COMB_MIN_BAND_PX,
};
use crate::canvas::spectrogram_renderer;
use crate::canvas::xform_picture::PictureXform;
use crate::dsp::heterodyne::CombBands;
use crate::state::store_fields::*;
use crate::state::{AppState, PlaybackMode, ResizeHandlePosition, SpectrogramHandle};
use crate::view_3d::{self, Floor};
use leptos::prelude::*;
use oversample_core::erased_sort::SortErased;

/// Half-width of the BandFF handle interaction zone (pixels from center).
pub const FF_HANDLE_HALF_WIDTH: f64 = 50.0;

/// Width of the strip at the right edge of the spectrogram where HET's lines
/// can always be dragged. It is as wide as their labels.
pub const HET_HANDLE_STRIP_PX: f64 = 90.0;

/// How far from the middle of the comb's handle a finger takes hold of it.
const COMB_KNOB_TOUCH_PX: f64 = 22.0;

/// As [`hit_test_comb`], for a finger: only the handle that is drawn. The edges are too near
/// each other to touch one, and a finger beside them moves the picture.
fn hit_test_comb_knob(
    bands: CombBands,
    (x, y): (f64, f64),
    (min_freq, max_freq): (f64, f64),
    (right_end, canvas_height): (impl Fn(f64) -> f64, f64),
) -> Option<(SpectrogramHandle, f64)> {
    if comb_band_px(bands, min_freq, max_freq, canvas_height) < COMB_MIN_BAND_PX {
        return None;
    }
    let (knob, hz) = comb_knob(bands, (min_freq, max_freq))?;
    let knob_y = spectrogram_renderer::freq_to_y(hz, min_freq, max_freq, canvas_height);
    let off = (right_end(knob_y) - COMB_KNOB_PX - x)
        .abs()
        .max((y - knob_y).abs());
    (off <= COMB_KNOB_TOUCH_PX).then_some((knob, off))
}

/// The comb's edge or band within `threshold` pixels of `mouse_y`, and its distance.
fn hit_test_comb(
    bands: CombBands,
    mouse_y: f64,
    (min_freq, max_freq): (f64, f64),
    canvas_height: f64,
    threshold: f64,
) -> Option<(SpectrogramHandle, f64)> {
    let band_px = comb_band_px(bands, min_freq, max_freq, canvas_height);
    if band_px < COMB_MIN_BAND_PX {
        return None;
    }
    let width = bands.tuning().width_hz;
    let (lowest_hz, _) = bands.edges_hz().next()?;
    let edges = (0..=bands.count()).map(|index| {
        let handle = match index {
            0 => SpectrogramHandle::HetCombMove { above_edge_hz: 0.0 },
            index => SpectrogramHandle::HetCombEdge { lowest_hz, index },
        };
        (handle, lowest_hz + index as f64 * width)
    });
    let middle = SpectrogramHandle::HetCombMove {
        above_edge_hz: width / 2.0,
    };
    let middles = (0..bands.count())
        .filter(|_| band_px >= comb_label_min_px())
        .map(|i| (middle, lowest_hz + (i as f64 + 0.5) * width));
    edges
        .chain(middles)
        .filter(|(_, hz)| (min_freq..=max_freq).contains(hz))
        .map(|(handle, hz)| {
            let y = spectrogram_renderer::freq_to_y(hz, min_freq, max_freq, canvas_height);
            (handle, (mouse_y - y).abs())
        })
        .filter(|(_, d)| *d <= threshold)
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Hit-test all spectrogram overlay handles (BandFF + HET).
/// Returns the closest handle within `threshold` pixels of mouse_y, or None.
/// HET handles take priority over BandFF when they overlap. They can be
/// dragged in the strip at the right edge ([`HET_HANDLE_STRIP_PX`]), and the
/// carrier and cutoff anywhere while they are set by hand.
/// BandFF hover is full-width; drag zone is checked separately via `is_in_band_ff_drag_zone`.
/// BandFF handles are only hittable when `band_ff_focused` is true (BandFF has active focus).
pub fn hit_test_spec_handles(
    state: &AppState,
    (mouse_x, mouse_y): (f64, f64),
    canvas_width: f64,
    min_freq: f64,
    max_freq: f64,
    canvas_height: f64,
    threshold: f64,
    band_ff_focused: bool,
    touch: bool,
) -> Option<SpectrogramHandle> {
    let mut candidates: Vec<(SpectrogramHandle, f64)> = Vec::new();

    // BandFF handles — only hittable when BandFF has active focus
    let band_ff_lo = state.filter.band_ff_freq_lo().get_untracked();
    let band_ff_hi = state.filter.band_ff_freq_hi().get_untracked();
    if band_ff_focused && band_ff_hi > band_ff_lo {
        let y_upper = spectrogram_renderer::freq_to_y(
            band_ff_hi.min(max_freq),
            min_freq,
            max_freq,
            canvas_height,
        );
        let y_lower = spectrogram_renderer::freq_to_y(
            band_ff_lo.max(min_freq),
            min_freq,
            max_freq,
            canvas_height,
        );
        let d_upper = (mouse_y - y_upper).abs();
        let d_lower = (mouse_y - y_lower).abs();
        if d_upper <= threshold {
            candidates.push((SpectrogramHandle::BandFfUpper, d_upper));
        }
        if d_lower <= threshold {
            candidates.push((SpectrogramHandle::BandFfLower, d_lower));
        }
        // Middle handle (midpoint between boundaries)
        let mid_freq = (band_ff_lo + band_ff_hi) / 2.0;
        let y_mid = spectrogram_renderer::freq_to_y(
            mid_freq.clamp(min_freq, max_freq),
            min_freq,
            max_freq,
            canvas_height,
        );
        let d_mid = (mouse_y - y_mid).abs();
        if d_mid <= threshold {
            candidates.push((SpectrogramHandle::BandFfMiddle, d_mid));
        }
    }

    // HET handles. The XForm picture is of the sound heard, so HET's lines
    // are not drawn on it.
    let floor = untrack(|| view_3d::floor(*state, canvas_width, canvas_height));
    let right_end = |y: f64| view_3d::seen_on(floor.as_ref(), canvas_width, y).1;
    let in_strip = right_end(mouse_y) - mouse_x <= HET_HANDLE_STRIP_PX;
    let het = state.playback.mode().get_untracked() == PlaybackMode::Heterodyne
        && !PictureXform::of_view_now(*state).on;
    let comb = untrack(|| crate::components::mode_button::ssb_bands(*state));
    if let Some(bands) = comb.filter(|_| het) {
        if touch {
            candidates.extend(hit_test_comb_knob(
                bands,
                (mouse_x, mouse_y),
                (min_freq, max_freq),
                (right_end, canvas_height),
            ));
        } else if in_strip {
            candidates.extend(hit_test_comb(
                bands,
                mouse_y,
                (min_freq, max_freq),
                canvas_height,
                threshold,
            ));
        }
    } else if het {
        let het_freq = state.transform.het_frequency().get_untracked();
        let het_cutoff = state.transform.het_cutoff().get_untracked();

        if in_strip || !state.transform.het_freq_auto().get_untracked() {
            let y_center =
                spectrogram_renderer::freq_to_y(het_freq, min_freq, max_freq, canvas_height);
            let d = (mouse_y - y_center).abs();
            if d <= threshold {
                candidates.push((SpectrogramHandle::HetCenter, d));
            }
        }
        if in_strip || !state.transform.het_cutoff_auto().get_untracked() {
            let y_upper = spectrogram_renderer::freq_to_y(
                (het_freq + het_cutoff).min(max_freq),
                min_freq,
                max_freq,
                canvas_height,
            );
            let y_lower = spectrogram_renderer::freq_to_y(
                (het_freq - het_cutoff).max(min_freq),
                min_freq,
                max_freq,
                canvas_height,
            );
            let d_upper = (mouse_y - y_upper).abs();
            let d_lower = (mouse_y - y_lower).abs();
            if d_upper <= threshold {
                candidates.push((SpectrogramHandle::HetBandUpper, d_upper));
            }
            if d_lower <= threshold {
                candidates.push((SpectrogramHandle::HetBandLower, d_lower));
            }
        }
    }

    if candidates.is_empty() {
        return None;
    }

    // Sort by distance, then prefer HET over BandFF when tied
    candidates.sort_erased_by(|a, b| {
        a.1.partial_cmp(&b.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                a.0.is_band_ff().cmp(&b.0.is_band_ff()) // HET first
            })
    });

    Some(candidates[0].0)
}

/// Check whether a given x position is within the BandFF handle drag zone (center strip).
pub fn is_in_band_ff_drag_zone(mouse_x: f64, canvas_width: f64) -> bool {
    let center_x = canvas_width / 2.0;
    (mouse_x - center_x).abs() <= FF_HANDLE_HALF_WIDTH
}

/// Pixel radius for annotation resize handle hit detection (mouse).
pub const ANNOTATION_HANDLE_HIT_RADIUS: f64 = 8.0;
/// Pixel radius for annotation resize handle hit detection (touch/mobile).
pub const ANNOTATION_HANDLE_HIT_RADIUS_TOUCH: f64 = 22.0;

/// Compute the 8 (or 2 for segments) resize handle positions in pixel space for an annotation.
/// Returns a list of (handle_position, px_x, px_y).
fn annotation_handle_positions(
    time_start: f64,
    time_end: f64,
    freq_low: Option<f64>,
    freq_high: Option<f64>,
    _scroll_offset: f64,
    px_per_sec: f64,
    start_time: f64,
    min_freq: f64,
    max_freq: f64,
    canvas_height: f64,
) -> Vec<(ResizeHandlePosition, f64, f64)> {
    let x0 = (time_start - start_time) * px_per_sec;
    let x1 = (time_end - start_time) * px_per_sec;
    let mx = (x0 + x1) / 2.0;

    match (freq_high, freq_low) {
        (Some(fh), Some(fl)) => {
            let y0 = spectrogram_renderer::freq_to_y(fh, min_freq, max_freq, canvas_height);
            let y1 = spectrogram_renderer::freq_to_y(fl, min_freq, max_freq, canvas_height);
            let my = (y0 + y1) / 2.0;
            vec![
                (ResizeHandlePosition::TopLeft, x0, y0),
                (ResizeHandlePosition::Top, mx, y0),
                (ResizeHandlePosition::TopRight, x1, y0),
                (ResizeHandlePosition::Left, x0, my),
                (ResizeHandlePosition::Right, x1, my),
                (ResizeHandlePosition::BottomLeft, x0, y1),
                (ResizeHandlePosition::Bottom, mx, y1),
                (ResizeHandlePosition::BottomRight, x1, y1),
            ]
        }
        _ => {
            // Segment (time-only): only left/right handles at vertical midpoint
            let my = canvas_height / 2.0;
            vec![
                (ResizeHandlePosition::Left, x0, my),
                (ResizeHandlePosition::Right, x1, my),
            ]
        }
    }
}

/// Hit-test annotation resize handles for currently selected annotations.
/// Returns the closest handle within `hit_radius` pixels of (px_x, px_y), or None.
pub fn hit_test_annotation_handles(
    annotation_set: &AnnotationSet,
    selected_ids: &[AnnotationId],
    px_x: f64,
    px_y: f64,
    min_freq: f64,
    max_freq: f64,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
    hit_radius: f64,
) -> Option<(AnnotationId, ResizeHandlePosition)> {
    if selected_ids.is_empty() {
        return None;
    }
    let visible_time = (canvas_width / zoom) * time_resolution;
    let start_time = scroll_offset;
    let px_per_sec = canvas_width / visible_time;

    let mut best: Option<(AnnotationId, ResizeHandlePosition, f64)> = None;

    for ann in &annotation_set.annotations {
        if !selected_ids.contains(&ann.id) {
            continue;
        }
        let region = match &ann.kind {
            AnnotationKind::Region(r) => r,
            _ => continue,
        };

        let handles = annotation_handle_positions(
            region.time_start,
            region.time_end,
            region.freq_low,
            region.freq_high,
            scroll_offset,
            px_per_sec,
            start_time,
            min_freq,
            max_freq,
            canvas_height,
        );

        for (pos, hx, hy) in &handles {
            let d = ((px_x - hx).powi(2) + (px_y - hy).powi(2)).sqrt();
            if d <= hit_radius && best.as_ref().is_none_or(|(_, _, bd)| d < *bd) {
                best = Some((ann.id.clone(), *pos, d));
            }
        }
    }

    best.map(|(id, pos, _)| (id, pos))
}

/// Hit-test annotation bodies (click inside an annotation region).
/// Prioritizes: (1) label area clicks, (2) smallest-area annotation when overlapping.
/// Returns the annotation ID if the click is inside any annotation. `floor`: the 3D
/// picture's.
pub fn hit_test_annotation_body(
    annotation_set: &AnnotationSet,
    px_x: f64,
    px_y: f64,
    min_freq: f64,
    max_freq: f64,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
    floor: Option<&Floor>,
) -> Option<AnnotationId> {
    let visible_time = (canvas_width / zoom) * time_resolution;
    let start_time = scroll_offset;
    let px_per_sec = canvas_width / visible_time;

    let mut label_hit: Option<AnnotationId> = None;
    let mut best_body: Option<(AnnotationId, f64)> = None; // (id, area)

    for ann in &annotation_set.annotations {
        let region = match &ann.kind {
            AnnotationKind::Region(r) => r,
            _ => continue,
        };

        let (y0, y1) = match (region.freq_high, region.freq_low) {
            (Some(fh), Some(fl)) => {
                let y0 =
                    spectrogram_renderer::freq_to_y(fh, min_freq, max_freq, canvas_height).max(0.0);
                let y1 = spectrogram_renderer::freq_to_y(fl, min_freq, max_freq, canvas_height)
                    .min(canvas_height);
                if y1 <= y0 {
                    continue;
                }
                (y0, y1)
            }
            _ => (0.0, canvas_height),
        };

        // In 3D the most of it is in view at its top.
        let (left, right) = view_3d::seen_on(floor, canvas_width, y0);
        let x0 = ((region.time_start - start_time) * px_per_sec).max(left);
        let x1 = ((region.time_end - start_time) * px_per_sec).min(right);
        if x1 <= x0 {
            continue;
        }

        // Check if click is inside the annotation bounding box
        if px_x >= x0 && px_x <= x1 && px_y >= y0 && px_y <= y1 {
            // Check label area (top-left ~80x16px)
            if region.label.is_some() && px_x <= x0 + 80.0 && px_y <= y0 + 16.0 {
                // Label hit — highest priority
                label_hit = Some(ann.id.clone());
            }

            let area = (x1 - x0) * (y1 - y0);
            if best_body.as_ref().is_none_or(|(_, ba)| area < *ba) {
                best_body = Some((ann.id.clone(), area));
            }
        }
    }

    // Label hits take priority
    label_hit.or_else(|| best_body.map(|(id, _)| id))
}

/// Get the pixel positions of resize handles for a specific annotation.
/// Used by both hit-testing and rendering.
pub fn get_annotation_handle_positions(
    time_start: f64,
    time_end: f64,
    freq_low: Option<f64>,
    freq_high: Option<f64>,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    min_freq: f64,
    max_freq: f64,
    canvas_height: f64,
) -> Vec<(ResizeHandlePosition, f64, f64)> {
    let visible_time = (canvas_width / zoom) * time_resolution;
    let start_time = scroll_offset;
    let px_per_sec = canvas_width / visible_time;
    annotation_handle_positions(
        time_start,
        time_end,
        freq_low,
        freq_high,
        scroll_offset,
        px_per_sec,
        start_time,
        min_freq,
        max_freq,
        canvas_height,
    )
}

/// Hit-test whether a pixel Y coordinate falls within the BandFF band.
/// Used for click-to-select the BandFF overlay.
pub fn hit_test_band_ff_body(
    px_y: f64,
    band_ff_lo: f64,
    band_ff_hi: f64,
    min_freq: f64,
    max_freq: f64,
    canvas_height: f64,
) -> bool {
    if band_ff_hi <= band_ff_lo {
        return false;
    }
    let y_top = spectrogram_renderer::freq_to_y(
        band_ff_hi.min(max_freq),
        min_freq,
        max_freq,
        canvas_height,
    );
    let y_bottom = spectrogram_renderer::freq_to_y(
        band_ff_lo.max(min_freq),
        min_freq,
        max_freq,
        canvas_height,
    );
    px_y >= y_top && px_y <= y_bottom
}
