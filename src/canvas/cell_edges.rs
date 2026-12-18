//! Lines between the cells of the spectrogram (one FFT column by one
//! frequency row), so that single cells can be told apart when they are
//! drawn large. A cell's lines are at its left and top, white on a dark cell
//! and black on a light one. One grey for all cells can't be seen on the
//! middle of the Greyscale colour map.

use crate::canvas::tile_blit::TileBlitCoords;
use std::cell::RefCell;
use wasm_bindgen::{Clamped, JsCast};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData};

/// The edges start to show when a cell is this many px wide and high.
const EDGES_FROM_PX: f64 = 4.0;
/// The edges have their full strength from this size.
const EDGES_FULL_PX: f64 = 10.0;
/// The opacity of the edges at full strength.
const EDGE_ALPHA: f64 = 0.25;
/// Tiles whose edge colours are kept. At a zoom that shows edges, a view has
/// parts of 2 or 3 tiles.
const KEPT_TILES: usize = 6;

thread_local! {
    /// The picture of a tile, and the edge colour of each of its cells. A
    /// tile that is drawn again with other settings gets a new picture.
    static EDGE_COLOURS: RefCell<Vec<(HtmlCanvasElement, HtmlCanvasElement)>> =
        const { RefCell::new(Vec::new()) };
}

/// The opacity of the edges of cells of this size: 0 for none.
fn edge_alpha(cell_w: f64, cell_h: f64) -> f64 {
    let size = cell_w.min(cell_h);
    let share = (size - EDGES_FROM_PX) / (EDGES_FULL_PX - EDGES_FROM_PX);
    EDGE_ALPHA * share.clamp(0.0, 1.0)
}

/// The edge colour of a cell: 255 (white) for a dark one, 0 for a light one.
fn edge_level(rgb: &[u8]) -> u8 {
    let luma = 0.299 * rgb[0] as f32 + 0.587 * rgb[1] as f32 + 0.114 * rgb[2] as f32;
    if luma < 120.0 {
        255
    } else {
        0
    }
}

/// Where on the canvas the edges of cells fall along one axis: `src` cells
/// from cell `src_start` are drawn over `dst` px from `dst_start`.
fn edge_positions(src_start: f64, src: f64, dst_start: f64, dst: f64) -> impl Iterator<Item = f64> {
    let first = src_start.ceil() as i64;
    let last = (src_start + src).floor() as i64;
    (first..=last).map(move |cell| (dst_start + (cell as f64 - src_start) * dst / src).round())
}

/// A canvas with the edge colour of each pixel of `tile`.
fn edge_colours(tile: &HtmlCanvasElement) -> Option<HtmlCanvasElement> {
    let kept = EDGE_COLOURS.with(|kept| {
        let kept = kept.borrow();
        kept.iter()
            .find(|(of, _)| of == tile)
            .map(|(_, colours)| colours.clone())
    });
    if kept.is_some() {
        return kept;
    }
    let context = |canvas: &HtmlCanvasElement| {
        let ctx = canvas.get_context("2d").ok()??;
        ctx.dyn_into::<CanvasRenderingContext2d>().ok()
    };
    let (w, h) = (tile.width(), tile.height());
    let read = context(tile)?.get_image_data(0.0, 0.0, w as f64, h as f64);
    let mut pixels = read.ok()?.data().0;
    for px in pixels.chunks_exact_mut(4) {
        let level = edge_level(px);
        px[..3].fill(level);
    }
    let image = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&pixels[..]), w, h).ok()?;
    let canvas = web_sys::window()?
        .document()?
        .create_element("canvas")
        .ok()?;
    let canvas = canvas.dyn_into::<HtmlCanvasElement>().ok()?;
    canvas.set_width(w);
    canvas.set_height(h);
    context(&canvas)?.put_image_data(&image, 0.0, 0.0).ok()?;
    EDGE_COLOURS.with(|kept| {
        let mut kept = kept.borrow_mut();
        if kept.len() >= KEPT_TILES {
            kept.remove(0);
        }
        kept.push((tile.clone(), canvas.clone()));
    });
    Some(canvas)
}

/// Draws the edges of the cells of `tile`, which was just drawn at `coords`
/// (source in cells, destination in px), if the cells are large enough.
pub fn draw(ctx: &CanvasRenderingContext2d, tile: &HtmlCanvasElement, coords: &TileBlitCoords) {
    let c = coords;
    if !(c.src_w > 0.0 && c.src_h > 0.0) {
        return;
    }
    let alpha = edge_alpha(c.dst_w / c.src_w, c.dst_h / c.src_h);
    if alpha <= 0.0 {
        return;
    }
    let Some(colours) = edge_colours(tile) else {
        return;
    };
    ctx.save();
    ctx.begin_path();
    for x in edge_positions(c.src_x, c.src_w, c.dst_x, c.dst_w) {
        ctx.rect(x, c.dst_y, 1.0, c.dst_h);
    }
    for y in edge_positions(c.src_y, c.src_h, c.dst_y, c.dst_h) {
        ctx.rect(c.dst_x, y, c.dst_w, 1.0);
    }
    ctx.clip();
    ctx.set_global_alpha(alpha);
    ctx.set_image_smoothing_enabled(false);
    let _ = ctx.draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
        &colours, c.src_x, c.src_y, c.src_w, c.src_h, c.dst_x, c.dst_y, c.dst_w, c.dst_h,
    );
    ctx.restore();
}

/// Draws the edges into a picture of `width` px rows of RGBA pixels, whose
/// cells are at `coords`. For the live view, which has no tiles.
pub fn draw_into(pixels: &mut [u8], width: usize, coords: &TileBlitCoords) {
    let c = coords;
    if width == 0 || !(c.src_w > 0.0 && c.src_h > 0.0) {
        return;
    }
    let alpha = edge_alpha(c.dst_w / c.src_w, c.dst_h / c.src_h) as f32;
    if alpha <= 0.0 {
        return;
    }
    let height = pixels.len() / 4 / width;
    let mark = |positions: &mut dyn Iterator<Item = f64>, len: usize| {
        let mut marked = vec![false; len];
        for at in positions {
            if at >= 0.0 && (at as usize) < len {
                marked[at as usize] = true;
            }
        }
        marked
    };
    let columns = mark(
        &mut edge_positions(c.src_x, c.src_w, c.dst_x, c.dst_w),
        width,
    );
    let rows = mark(
        &mut edge_positions(c.src_y, c.src_h, c.dst_y, c.dst_h),
        height,
    );
    let inside = c.dst_x.max(0.0) as usize..((c.dst_x + c.dst_w).max(0.0) as usize).min(width);
    for (row, line) in rows.iter().zip(pixels.chunks_exact_mut(width * 4)) {
        for x in inside.clone() {
            if *row || columns[x] {
                let px = &mut line[x * 4..x * 4 + 3];
                let level = edge_level(px) as f32;
                for v in px {
                    *v = (*v as f32 + (level - *v as f32) * alpha) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_need_cells_that_are_large_both_ways() {
        assert_eq!(edge_alpha(3.9, 60.0), 0.0);
        assert_eq!(edge_alpha(60.0, 3.0), 0.0);
        assert!(edge_alpha(6.0, 60.0) > 0.0);
        assert!(edge_alpha(6.0, 60.0) < edge_alpha(9.0, 9.0));
        assert_eq!(edge_alpha(10.0, 12.0), EDGE_ALPHA);
    }

    #[test]
    fn edges_are_at_whole_cells() {
        // Half of cell 2, cell 3 and half of cell 4, at 10 px for a cell.
        let at: Vec<f64> = edge_positions(2.5, 2.0, 100.0, 20.0).collect();
        assert_eq!(at, [105.0, 115.0]);
    }

    #[test]
    fn dark_cells_get_lighter_edges_and_light_cells_darker_ones() {
        // Two cells of 10 x 10 px: one dark, one light.
        let mut pixels: Vec<u8> = (0..200)
            .flat_map(|i| {
                if i % 20 < 10 {
                    [20, 20, 20, 255]
                } else {
                    [220, 220, 220, 255]
                }
            })
            .collect();
        let coords = TileBlitCoords {
            src_x: 0.0,
            src_y: 0.0,
            src_w: 2.0,
            src_h: 1.0,
            dst_x: 0.0,
            dst_y: 0.0,
            dst_w: 20.0,
            dst_h: 10.0,
        };
        draw_into(&mut pixels, 20, &coords);
        let at = |x: usize, y: usize| pixels[(y * 20 + x) * 4];
        assert!(at(0, 5) > 60 && at(5, 0) > 60);
        assert!(at(10, 5) < 180 && at(15, 0) < 180);
        assert_eq!((at(5, 5), at(15, 5)), (20, 220));
    }
}
