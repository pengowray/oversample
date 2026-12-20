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
use super::{Target, SOURCE_LAYERS_COLUMNS, SOURCE_LAYERS_COUNT, SOURCE_LAYERS_ROWS};
use super::{CONTEXT_COLUMNS, TILE_COLUMNS};
use crate::audio::source::ChannelView;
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

/// (file id, channel view, tile index). Not the sample rate: correcting
/// for time expansion changes where a tile is drawn, not what is in it.
pub type Key = (u64, ChannelView, u64);

pub fn key(t: &Target, tile: u64) -> Key {
    (t.file_id, t.view, tile)
}

/// Bytes of one tile's pictures, unpacked.
const LAYERS_BYTES: usize = SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * TILE_COLUMNS;

struct Blended {
    canvas: HtmlCanvasElement,
    /// Which layers it has, and its pooling.
    shown: [bool; SOURCE_LAYERS_COUNT],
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

/// Runs `f` on a computed tile's pictures, unpacked: picture by picture, row
/// by row (row 0 at 0 Hz), [`TILE_COLUMNS`] columns each.
pub fn with_layers<R>(key: &Key, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
    let layers = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.touch(key).map(|t| unpack_zeros(&t.packed, LAYERS_BYTES))
    })?;
    Some(f(&layers))
}

/// Runs `f` on a computed tile's pictures, packed by [`pack_zeros`]. False
/// when the tile is not computed.
pub fn with_packed(key: &Key, f: &mut dyn FnMut(&[u8])) -> bool {
    CACHE.with(|c| c.borrow_mut().touch(key).map(|t| f(&t.packed)).is_some())
}

/// Keeps the middle [`TILE_COLUMNS`] columns of the network's output.
pub fn insert(key: Key, output: Vec<u8>) {
    let packed = pack_zeros(&middle_columns(&output));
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

/// The tile's picture for `shown`, pooled by `pool`, with 0 Hz at the
/// bottom. `None` when the tile is not computed, or the picture would have
/// to be made and `make` is false.
pub fn canvas(
    key: &Key,
    shown: [bool; SOURCE_LAYERS_COUNT],
    pool: Pool,
    make: bool,
) -> Option<HtmlCanvasElement> {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let frame = c.frame;
        let tile = c.touch(key)?;
        if let Some(b) = tile.canvas.as_mut() {
            if b.shown == shown && b.pool == pool {
                b.frame = frame;
                return Some(b.canvas.clone());
            }
        }
        if !make {
            return None;
        }
        let old = tile.canvas.take().map_or(0, |b| b.bytes);
        let (w, h) = (TILE_COLUMNS / pool.cols, SOURCE_LAYERS_ROWS / pool.rows);
        let rgba = super::overlay::blend_packed(&tile.packed, shown, pool);
        let Some(canvas) = rgba_canvas(&rgba, w as u32, h as u32) else {
            c.canvas_bytes -= old;
            return None;
        };
        let bytes = w * h * 4;
        tile.canvas = Some(Blended {
            canvas: canvas.clone(),
            shown,
            pool,
            bytes,
            frame,
        });
        c.canvas_bytes = c.canvas_bytes - old + bytes;
        c.fit_canvases();
        Some(canvas)
    })
}

/// The tile's picture for `shown` at whatever pooling it was last made at,
/// for drawing while the picture at the right pooling waits to be made. It
/// lines up the same, only less sharp or slower to draw. `None` when there
/// is none.
pub fn canvas_any_pool(key: &Key, shown: [bool; SOURCE_LAYERS_COUNT]) -> Option<HtmlCanvasElement> {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let frame = c.frame;
        let b = c.touch(key)?.canvas.as_mut().filter(|b| b.shown == shown)?;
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

/// Shortest run of zeros [`pack_zeros`] leaves out. A shorter one costs
/// more to mark than to keep.
const SHORTEST_ZERO_RUN: usize = 3;

/// `bytes` with their runs of zeros left out: repeated groups of the length
/// of a run of zeros, the length of the bytes that follow, and those bytes,
/// each length as a LEB128 varint. A run of fewer than
/// [`SHORTEST_ZERO_RUN`] zeros stays among the bytes that follow, so the
/// packed bytes are never more than a few longer than `bytes`.
pub fn pack_zeros(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let zeros = bytes[i..].iter().take_while(|&&b| b == 0).count();
        // The kept bytes end where a long enough run of zeros starts.
        let start = i + zeros;
        let mut end = start;
        while end < bytes.len() {
            let run = bytes[end..]
                .iter()
                .take(SHORTEST_ZERO_RUN)
                .take_while(|&&b| b == 0)
                .count();
            if run == SHORTEST_ZERO_RUN || end + run == bytes.len() {
                break;
            }
            end += run.max(1);
        }
        push_varint(&mut out, zeros);
        push_varint(&mut out, end - start);
        out.extend_from_slice(&bytes[start..end]);
        i = end;
    }
    // The budget counts the length; a growing Vec can hold twice that.
    out.shrink_to_fit();
    out
}

/// The runs of bytes [`pack_zeros`] kept: (where each run starts in the
/// unpacked bytes, its bytes).
pub fn kept_runs(packed: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut at = 0;
    let mut pos = 0;
    std::iter::from_fn(move || {
        let zeros = read_varint(packed, &mut at)?;
        let len = read_varint(packed, &mut at)?;
        pos += zeros;
        let end = (at + len).min(packed.len());
        let run = (pos, &packed[at..end]);
        pos += len;
        at = end;
        Some(run)
    })
}

/// The `len` bytes [`pack_zeros`] packed.
pub fn unpack_zeros(packed: &[u8], len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    for (pos, run) in kept_runs(packed) {
        let end = (pos + run.len()).min(len);
        if pos < end {
            out[pos..end].copy_from_slice(&run[..end - pos]);
        }
    }
    out
}

fn push_varint(out: &mut Vec<u8>, mut n: usize) {
    while n >= 0x80 {
        out.push((n as u8 & 0x7f) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn read_varint(bytes: &[u8], at: &mut usize) -> Option<usize> {
    let mut n = 0usize;
    let mut shift = 0;
    loop {
        let b = *bytes.get(*at)?;
        *at += 1;
        n |= usize::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(n);
        }
        shift += 7;
        if shift >= usize::BITS as usize {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(bytes: &[u8]) -> Vec<u8> {
        let packed = pack_zeros(bytes);
        assert_eq!(unpack_zeros(&packed, bytes.len()), bytes);
        packed
    }

    #[test]
    fn packing_round_trips() {
        let mut bytes = vec![0u8; 5000];
        for (i, b) in bytes.iter_mut().enumerate() {
            if i % 97 < 5 || (i > 4000 && i % 3 != 0) || i == 4999 {
                *b = (i % 250) as u8 + 1;
            }
        }
        let packed = round_trip(&bytes);
        assert!(packed.len() < bytes.len() / 2, "{}", packed.len());
        assert_eq!(round_trip(&[]), Vec::<u8>::new());
        round_trip(&[0, 0, 7]);
        round_trip(&[7, 0, 0]);
        round_trip(&[0, 7, 0, 0, 0, 7, 0]);
    }

    #[test]
    fn all_zeros_pack_to_one_group() {
        let bytes = vec![0u8; LAYERS_BYTES];
        let packed = round_trip(&bytes);
        assert!(packed.len() <= 4, "{}", packed.len());
    }

    #[test]
    fn no_zeros_or_short_runs_grow_by_a_few_bytes() {
        let full: Vec<u8> = (0..LAYERS_BYTES).map(|i| (i % 255) as u8 + 1).collect();
        assert!(round_trip(&full).len() <= full.len() + 8);
        // Zeros and other bytes in turn, the worst case for a packer that
        // left out every zero.
        let alternate: Vec<u8> = (0..LAYERS_BYTES)
            .map(|i| if i % 2 == 0 { 0 } else { 9 })
            .collect();
        assert!(round_trip(&alternate).len() <= alternate.len() + 8);
        let pairs: Vec<u8> = (0..10_000).map(|i| if i % 4 < 2 { 0 } else { 9 }).collect();
        assert!(round_trip(&pairs).len() <= pairs.len() + 8);
    }

    #[test]
    fn kept_runs_say_where_each_run_goes() {
        let bytes = [0, 0, 0, 0, 5, 6, 0, 7, 0, 0, 0, 0, 0, 8];
        let runs: Vec<(usize, Vec<u8>)> = kept_runs(&pack_zeros(&bytes))
            .map(|(p, r)| (p, r.to_vec()))
            .collect();
        assert_eq!(runs, vec![(4, vec![5, 6, 0, 7]), (13, vec![8])]);
    }
}
