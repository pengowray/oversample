use crate::canvas::tile_cache::{self, TILE_COLS};

/// Viewport geometry for tile-based rendering.
/// Computed once per frame, shared across blit functions.
pub struct ViewportGeometry {
    pub cw: f64,
    pub ch: f64,
    pub ideal_lod: u8,
    pub ratio: f64,
    pub vis_start: f64,
    pub vis_end: f64,
    pub data_start: f64,
    pub data_end: f64,
    pub first_tile: usize,
    pub last_tile: usize,
    pub fc_lo: f64,
    pub fc_hi: f64,
    pub zoom: f64,
}

impl ViewportGeometry {
    /// Compute viewport geometry from scroll/zoom/canvas state.
    /// Returns None if nothing is visible.
    pub fn new(
        cw: f64,
        ch: f64,
        total_cols: usize,
        scroll_col: f64,
        zoom: f64,
        freq_crop_lo: f64,
        freq_crop_hi: f64,
    ) -> Option<Self> {
        if total_cols == 0 || zoom <= 0.0 {
            return None;
        }

        let ideal_lod = tile_cache::select_lod(zoom);
        let ratio = tile_cache::lod_ratio(ideal_lod);

        let vis_start = scroll_col;
        let vis_end = scroll_col + cw / zoom;
        let data_start = vis_start.max(0.0);
        let data_end = vis_end.min(total_cols as f64);
        if data_end <= data_start {
            return None;
        }

        let (first_tile, last_tile) = tile_cache::tiles_over(ideal_lod, data_start, data_end);

        // Keep raw values — downstream (compute_tile_blit_coords) handles
        // fc_lo < 0 or fc_hi > 1, which can happen in viewport-zoom resonator
        // mode where the tile doesn't cover the full view range.
        let fc_lo = freq_crop_lo;
        let fc_hi = freq_crop_hi.max(freq_crop_lo + 0.001);

        Some(Self {
            cw,
            ch,
            ideal_lod,
            ratio,
            vis_start,
            vis_end,
            data_start,
            data_end,
            first_tile,
            last_tile,
            fc_lo,
            fc_hi,
            zoom,
        })
    }

    /// Compute the LOD1 clip range for a tile at the ideal LOD.
    pub fn tile_clip_range(&self, tile_idx: usize) -> Option<(f64, f64)> {
        let tile_lod1_start = tile_idx as f64 * TILE_COLS as f64 / self.ratio;
        let tile_lod1_end = tile_lod1_start + TILE_COLS as f64 / self.ratio;
        let clip_start = self.data_start.max(tile_lod1_start);
        let clip_end = self.data_end.min(tile_lod1_end);
        if clip_end <= clip_start {
            None
        } else {
            Some((clip_start, clip_end))
        }
    }
}

/// Added before rounding a position in px. A position is a difference of large
/// numbers, so one that belongs exactly on an edge comes out just beside it, on
/// one side in some frames and on the other side in others.
const PX_NOISE: f64 = 1e-6;

/// The edge between two pixels that is nearest to `x`.
pub(crate) fn nearest_edge(x: f64) -> f64 {
    (x + 0.5 + PX_NOISE).floor()
}

/// Source and destination rectangles for drawing a tile onto the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileBlitCoords {
    pub src_x: f64,
    pub src_y: f64,
    pub src_w: f64,
    pub src_h: f64,
    pub dst_x: f64,
    pub dst_y: f64,
    pub dst_w: f64,
    pub dst_h: f64,
}

impl TileBlitCoords {
    /// The same place on the canvas, for a picture of the tile with `to`
    /// columns where these coordinates are for one with `from`.
    pub fn with_columns(self, from: f64, to: f64) -> Self {
        Self {
            src_x: self.src_x * to / from,
            src_w: self.src_w * to / from,
            ..self
        }
    }

    /// The width in px of the whole tile, which has `columns` columns.
    pub fn tile_px(&self, columns: f64) -> f64 {
        (self.dst_w * columns / self.src_w).round()
    }
}

/// Compute source/destination rectangles for blitting a tile at a given LOD.
///
/// This is the core geometry shared by all tile blit functions (spectrogram, flow, Chromagram).
/// Returns None if the tile has zero size or the clip range doesn't intersect.
///
/// The whole tile is fitted to whole pixels, and the clip range is cut out of
/// that. So a pixel shows the same part of the tile however much of the tile is
/// in view, and in a view that scrolls by whole pixels
/// (`viewport::whole_px_scroll`) the picture does not change while it scrolls.
pub fn compute_tile_blit_coords(
    vg: &ViewportGeometry,
    tile_width: f64,
    tile_height: f64,
    tile_lod: u8,
    tile_idx: usize,
    clip_lod1_start: f64,
    clip_lod1_end: f64,
) -> Option<TileBlitCoords> {
    if tile_width == 0.0 || tile_height == 0.0 {
        return None;
    }

    let tile_ratio = tile_cache::lod_ratio(tile_lod);

    // Tile's LOD1 column range — use the actual tile pixel width rather than
    // TILE_COLS so that the final partial tile (which has fewer columns) is not
    // stretched to fill a full 256-column slot.
    let tile_lod1_start = tile_idx as f64 * TILE_COLS as f64 / tile_ratio;
    let tile_lod1_end = tile_lod1_start + tile_width / tile_ratio;

    // Clip to requested range
    let c_start = clip_lod1_start.max(tile_lod1_start);
    let c_end = clip_lod1_end.min(tile_lod1_end);
    if c_end <= c_start {
        return None;
    }

    // The pixels of the whole tile. Neighbouring tiles share an edge.
    let px = |col: f64| (col - vg.vis_start) * vg.zoom;
    let tile_x = nearest_edge(px(tile_lod1_start));
    let tile_x_end = nearest_edge(px(tile_lod1_end)).max(tile_x + 1.0);

    // The pixels of the clip range. It ends where the view or the recording
    // ends, or at the edge of another tile. A pixel that the view or the
    // recording covers only in part is drawn.
    let dst_x = if clip_lod1_start <= vg.data_start {
        (px(c_start) + PX_NOISE).floor()
    } else {
        nearest_edge(px(c_start))
    }
    .max(tile_x);
    let dst_x_end = if clip_lod1_end >= vg.data_end {
        (px(c_end) - PX_NOISE).ceil()
    } else {
        nearest_edge(px(c_end))
    }
    .min(tile_x_end);
    let dst_w = dst_x_end - dst_x;
    if dst_w <= 0.0 {
        return None;
    }

    // Source coordinates in the tile's columns.
    let cols_per_px = tile_width / (tile_x_end - tile_x);
    let src_x = (dst_x - tile_x) * cols_per_px;
    let src_w = dst_w * cols_per_px;

    // Vertical crop — generalized to handle fc_lo < 0 or fc_hi > 1, which
    // happens when the tile doesn't cover the full view (e.g. viewport-zoom
    // resonators showing bins only inside a narrow band). Areas of the
    // canvas outside the tile's range are simply left unfilled (black).
    let th = tile_height;
    let ch = vg.ch;
    let fc_lo_c = vg.fc_lo.max(0.0);
    let fc_hi_c = vg.fc_hi.min(1.0);
    if fc_hi_c <= fc_lo_c {
        return None;
    }
    let fc_span = (vg.fc_hi - vg.fc_lo).max(0.001);
    let src_y = th * (1.0 - fc_hi_c);
    let src_h = th * (fc_hi_c - fc_lo_c).max(0.001);
    let dst_y = ch * (1.0 - (fc_hi_c - vg.fc_lo) / fc_span);
    let dst_h = ch * (fc_hi_c - fc_lo_c) / fc_span;

    Some(TileBlitCoords {
        src_x,
        src_y,
        src_w,
        src_h,
        dst_x,
        dst_y,
        dst_w,
        dst_h,
    })
}

/// Iterate visible tiles with LOD fallback. Calls `draw_fn` for each visible tile,
/// trying the ideal LOD first, then falling back to coarser LODs.
///
/// `borrow_ideal` and `borrow_fallback` are called to access tiles from the cache.
/// They should call `draw_fn` with the tile if found.
/// Returns true if any tile was drawn.
pub fn for_each_visible_tile<F, G>(
    vg: &ViewportGeometry,
    mut borrow_ideal: F,
    mut borrow_fallback: G,
) -> bool
where
    F: FnMut(usize, f64, f64) -> bool, // (tile_idx, clip_start, clip_end) -> drawn
    G: FnMut(usize, u8, f64, f64) -> bool, // (tile_idx, fb_lod, clip_start, clip_end) -> drawn
{
    let mut any_drawn = false;

    for tile_idx in vg.first_tile..=vg.last_tile {
        let Some((clip_start, clip_end)) = vg.tile_clip_range(tile_idx) else {
            continue;
        };

        let mut tile_drawn = false;

        // Try ideal LOD first
        if borrow_ideal(tile_idx, clip_start, clip_end) {
            tile_drawn = true;
        }

        // Fallback to coarser LODs
        if !tile_drawn {
            for fb_lod in (0..vg.ideal_lod).rev() {
                let (fb_tile, _, _) =
                    tile_cache::fallback_tile_info(vg.ideal_lod, tile_idx, fb_lod);
                if borrow_fallback(fb_tile, fb_lod, clip_start, clip_end) {
                    tile_drawn = true;
                    break;
                }
            }
        }

        if tile_drawn {
            any_drawn = true;
        }
    }

    any_drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: f64 = 304.0;
    /// Baseline columns of the recording: 70 s at 96 kHz.
    const COLS: usize = 13_125;

    /// What each pixel of the view shows, with `px` px scrolled away: the tile
    /// and the place in it, in columns. `None` outside the recording.
    fn shown(zoom: f64, px: f64) -> Vec<Option<(usize, f64)>> {
        let scroll_col = px / zoom;
        let mut out = vec![None; WIDTH as usize];
        let Some(vg) = ViewportGeometry::new(WIDTH, 100.0, COLS, scroll_col, zoom, 0.0, 1.0) else {
            return out;
        };
        let per_tile = TILE_COLS as f64 / vg.ratio;
        for tile in vg.first_tile..=vg.last_tile {
            let Some((start, end)) = vg.tile_clip_range(tile) else {
                continue;
            };
            let columns = ((COLS as f64 - tile as f64 * per_tile).min(per_tile) * vg.ratio).ceil();
            let Some(c) =
                compute_tile_blit_coords(&vg, columns, 10.0, vg.ideal_lod, tile, start, end)
            else {
                continue;
            };
            assert_eq!((c.dst_x.fract(), c.dst_w.fract()), (0.0, 0.0));
            assert!(
                c.src_x >= 0.0 && c.src_x + c.src_w <= columns + 1e-9,
                "{c:?}"
            );
            for i in 0..c.dst_w as usize {
                let x = c.dst_x as i64 + i as i64;
                if (0..out.len() as i64).contains(&x) {
                    let at = c.src_x + (i as f64 + 0.5) * c.src_w / c.dst_w;
                    let old = out[x as usize].replace((tile, at));
                    assert_eq!(old, None, "tiles overlap at {x} px, zoom {zoom}");
                }
            }
        }
        out
    }

    #[test]
    fn a_pixel_shows_the_same_columns_wherever_it_is_in_the_view() {
        for zoom in [
            0.02, 0.0371, 0.1249, 0.3, 0.5, 0.77, 1.3, 3.1, 40.0, 300.0, 9000.0,
        ] {
            // At the smallest zooms the view reaches the recording's end.
            let from = (COLS as f64 * zoom * 0.6).round();
            let first = shown(zoom, from);
            for by in 1..200usize {
                let moved = shown(zoom, from + by as f64);
                for (x, now) in moved.iter().take(WIDTH as usize - by).enumerate() {
                    match (first[x + by], now) {
                        (Some((t0, a)), Some((t1, b))) => {
                            assert!(t0 == *t1 && (a - b).abs() < 1e-3, "zoom {zoom}, {by} px")
                        }
                        (a, b) => assert_eq!(a, *b, "zoom {zoom}, {by} px, at {x}"),
                    }
                }
            }
        }
    }

    #[test]
    fn tiles_leave_no_gap_and_show_the_right_time() {
        for zoom in [0.02, 0.0371, 0.3, 0.77, 3.1, 40.0] {
            for px in [0.0, 1.0, 7.0, 100.0] {
                let recording = (COLS as f64 * zoom - px).min(WIDTH);
                for (x, at) in shown(zoom, px).into_iter().enumerate() {
                    if (x as f64) < recording - 1.0 {
                        let (tile, column) = at.expect("a gap");
                        let ratio = tile_cache::lod_ratio(tile_cache::select_lod(zoom));
                        let col = (tile as f64 * TILE_COLS as f64 + column) / ratio;
                        let off = (col * zoom - px) - (x as f64 + 0.5);
                        assert!(off.abs() <= 1.0, "zoom {zoom}: {off} px off at {x}");
                    }
                }
            }
        }
    }
}
