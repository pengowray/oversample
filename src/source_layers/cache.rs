//! Computed tiles: each tile's three pictures, packed ([`pack_zeros`]), and
//! a canvas with the shown pictures already coloured and blended, made when
//! the tile is first drawn.
//!
//! Two budgets, each emptied least recently used first:
//! - [`PACKED_BUDGET`] for the packed pictures. A tile's pictures are 0.8 MB
//!   unpacked and mostly zeros, so a packed tile is far smaller, and a clip
//!   computed once stays computed while the user pans and zooms.
//! - [`CANVAS_BUDGET`] for the blended canvases, counted in bytes (4 per
//!   pixel), since a zoomed-out view draws many small pooled canvases and a
//!   zoomed-in view a few large ones. Canvases drawn in the current frame
//!   ([`begin_frame`]) are never dropped, so a view that needs more than the
//!   budget still finds its canvases in the next frame.

use super::overlay::Pool;
use super::{
    Quality, Strengths, Target, SOURCE_LAYERS_COLUMNS, SOURCE_LAYERS_COUNT, SOURCE_LAYERS_ROWS,
};
use super::{CONTEXT_COLUMNS, TILE_COLUMNS};
use crate::audio::source::ChannelView;
use oversample_ipc::pack::unpack_zeros;
pub use oversample_ipc::pack::{kept_runs, pack_zeros};
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::{Clamped, JsCast};
use web_sys::HtmlCanvasElement;

/// Bytes of packed pictures kept. A tile never packs to more than its
/// unpacked 0.8 MB and a few bytes, so this holds at least 320 tiles, more
/// than [`super::VIEW_TILE_LIMIT`].
const PACKED_BUDGET: usize = 256 << 20;

/// Bytes of blended canvases kept, besides those drawn in the current frame.
/// A canvas is at most 1024 rows high (4 KB a pixel column), and is pooled
/// to at most twice the width it is drawn at, but never under 16 pixels. So
/// [`super::VIEW_TILE_LIMIT`] tiles at their narrowest take 17 MB, and
/// otherwise a view's canvases are at most twice the view's width plus 512
/// pixels for the two tiles cut at its edges: 18 MB for a view 2000 pixels
/// wide, 34 MB for 3840. So the budget keeps the canvases of at least the
/// last two views.
const CANVAS_BUDGET: usize = 96 << 20;

/// (file id, channel view, tile index, which network made it). Not the sample rate: correcting
/// for time expansion changes where a tile is drawn, not what is in it.
pub type Key = (u64, ChannelView, u64, Quality);

/// The tile in the quality the user chose.
pub fn key(t: &Target, tile: u64) -> Key {
    key_of(t, tile, t.quality)
}

pub fn key_of(t: &Target, tile: u64, quality: Quality) -> Key {
    (t.file_id, t.view, tile, quality)
}

/// The tile to draw: in the quality the user chose, or the fast one until that is there.
pub fn drawn_key(t: &Target, tile: u64) -> Option<Key> {
    let chosen = key(t, tile);
    [chosen, key_of(t, tile, Quality::Fast)]
        .into_iter()
        .find(contains)
}

/// Bytes of one tile's pictures, unpacked.
const LAYERS_BYTES: usize = SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * TILE_COLUMNS;

struct Blended {
    canvas: HtmlCanvasElement,
    /// The layers it has, and its pooling.
    strengths: Strengths,
    pool: Pool,
    /// Width times height times 4.
    bytes: usize,
    /// The frame it was last drawn in ([`begin_frame`]).
    frame: u64,
}

struct Tile {
    /// Picture by picture, row by row (row 0 at 0 Hz), [`TILE_COLUMNS`]
    /// columns each, packed by [`pack_zeros`].
    packed: Vec<u8>,
    /// When the tile was last drawn or read, from [`Cache::clock`].
    used: u64,
    canvas: Option<Blended>,
}

#[derive(Default)]
struct Cache {
    tiles: HashMap<Key, Tile>,
    packed_bytes: usize,
    canvas_bytes: usize,
    /// Goes up with every use of a tile.
    clock: u64,
    /// Goes up with every redraw of the overlay.
    frame: u64,
}

impl Cache {
    fn touch(&mut self, key: &Key) -> Option<&mut Tile> {
        self.clock += 1;
        let clock = self.clock;
        let tile = self.tiles.get_mut(key)?;
        tile.used = clock;
        Some(tile)
    }

    fn remove(&mut self, key: &Key) {
        if let Some(tile) = self.tiles.remove(key) {
            self.packed_bytes -= tile.packed.len();
            if let Some(b) = tile.canvas {
                self.canvas_bytes -= b.bytes;
            }
        }
    }

    /// Drops the least recently used tiles, but not `keep`, until the packed
    /// pictures fit [`PACKED_BUDGET`].
    fn fit_packed(&mut self, keep: &Key) {
        while self.packed_bytes > PACKED_BUDGET {
            let Some(old) = self
                .tiles
                .iter()
                .filter(|(k, _)| *k != keep)
                .min_by_key(|(_, t)| t.used)
                .map(|(k, _)| *k)
            else {
                return;
            };
            self.remove(&old);
        }
    }

    /// Drops the least recently used canvases not drawn in this frame until
    /// the canvases fit [`CANVAS_BUDGET`], or only this frame's are left.
    fn fit_canvases(&mut self) {
        while self.canvas_bytes > CANVAS_BUDGET {
            let frame = self.frame;
            let Some(tile) = self
                .tiles
                .values_mut()
                .filter(|t| t.canvas.as_ref().is_some_and(|b| b.frame != frame))
                .min_by_key(|t| t.used)
            else {
                return;
            };
            if let Some(b) = tile.canvas.take() {
                self.canvas_bytes -= b.bytes;
            }
        }
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

pub fn contains(key: &Key) -> bool {
    CACHE.with(|c| c.borrow().tiles.contains_key(key))
}

pub fn clear() {
    CACHE.with(|c| *c.borrow_mut() = Cache::default());
    super::detail::clear();
}

/// Tiles kept, bytes of packed pictures and bytes of canvases, for the
/// console.
pub fn sizes() -> (usize, usize, usize) {
    CACHE.with(|c| {
        let c = c.borrow();
        (c.tiles.len(), c.packed_bytes, c.canvas_bytes)
    })
}

/// Starts a redraw of the overlay: canvases drawn from now on are kept until
/// the next call, whatever [`CANVAS_BUDGET`] says.
pub fn begin_frame() {
    CACHE.with(|c| c.borrow_mut().frame += 1);
}

/// The middle [`TILE_COLUMNS`] columns of the network's output, the part of
/// it a tile keeps.
pub fn middle_columns(output: &[u8]) -> Vec<u8> {
    let mut layers = Vec::with_capacity(LAYERS_BYTES);
    for row in output.chunks_exact(SOURCE_LAYERS_COLUMNS) {
        layers.extend_from_slice(&row[CONTEXT_COLUMNS..CONTEXT_COLUMNS + TILE_COLUMNS]);
    }
    layers
}

/// A tile's pictures from [`pack_zeros`], unpacked: picture by picture, row
/// by row (row 0 at 0 Hz), [`TILE_COLUMNS`] columns each.
pub fn unpack_layers(packed: &[u8]) -> Vec<u8> {
    unpack_zeros(packed, LAYERS_BYTES)
}

/// Runs `f` on a computed tile's pictures, packed by [`pack_zeros`]. False
/// when the tile is not computed.
pub fn with_packed(key: &Key, f: &mut dyn FnMut(&[u8])) -> bool {
    CACHE.with(|c| c.borrow_mut().touch(key).map(|t| f(&t.packed)).is_some())
}

/// Keeps a tile's pictures, packed by [`pack_zeros`].
pub fn insert(key: Key, packed: Vec<u8>) {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.remove(&key);
        c.clock += 1;
        c.packed_bytes += packed.len();
        let used = c.clock;
        c.tiles.insert(
            key,
            Tile {
                packed,
                used,
                canvas: None,
            },
        );
        c.fit_packed(&key);
    });
}

/// The tile's picture with `strengths`, pooled by `pool`, with 0 Hz at the
/// bottom. `None` when the tile is not computed, or the picture would have
/// to be made and `make` is false.
pub fn canvas(
    key: &Key,
    strengths: Strengths,
    pool: Pool,
    make: bool,
) -> Option<HtmlCanvasElement> {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let frame = c.frame;
        let tile = c.touch(key)?;
        if let Some(b) = tile.canvas.as_mut() {
            if b.strengths == strengths && b.pool == pool {
                b.frame = frame;
                return Some(b.canvas.clone());
            }
        }
        if !make {
            return None;
        }
        let old = tile.canvas.take().map_or(0, |b| b.bytes);
        let (w, h) = (TILE_COLUMNS / pool.cols, SOURCE_LAYERS_ROWS / pool.rows);
        let rgba = super::overlay::blend_packed(&tile.packed, strengths, pool);
        let Some(canvas) = rgba_canvas(&rgba, w as u32, h as u32) else {
            c.canvas_bytes -= old;
            return None;
        };
        let bytes = w * h * 4;
        tile.canvas = Some(Blended {
            canvas: canvas.clone(),
            strengths,
            pool,
            bytes,
            frame,
        });
        c.canvas_bytes = c.canvas_bytes - old + bytes;
        c.fit_canvases();
        Some(canvas)
    })
}

/// The tile's picture of the same layers at whatever pooling and strengths it
/// was last made at, for drawing while the right one waits to be made. It
/// lines up the same, only less sharp or slower to draw, or as it was before a
/// slider moved. `None` when there is none.
pub fn old_canvas(key: &Key, strengths: Strengths) -> Option<HtmlCanvasElement> {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let frame = c.frame;
        let same = |b: &&mut Blended| b.strengths.shown() == strengths.shown();
        let b = c.touch(key)?.canvas.as_mut().filter(same)?;
        b.frame = frame;
        Some(b.canvas.clone())
    })
}

/// A `w` by `h` canvas holding the RGBA pixels `rgba`.
pub fn rgba_canvas(rgba: &[u8], w: u32, h: u32) -> Option<HtmlCanvasElement> {
    let document = web_sys::window()?.document()?;
    let canvas: HtmlCanvasElement = document.create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width(w);
    canvas.set_height(h);
    let ctx = canvas
        .get_context("2d")
        .ok()??
        .dyn_into::<web_sys::CanvasRenderingContext2d>()
        .ok()?;
    let image = web_sys::ImageData::new_with_u8_clamped_array_and_sh(Clamped(rgba), w, h).ok()?;
    ctx.put_image_data(&image, 0.0, 0.0).ok()?;
    Some(canvas)
}
