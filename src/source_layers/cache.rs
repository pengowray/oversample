//! Computed tiles: each tile's three pictures, and a canvas with the shown
//! pictures already coloured and blended, made when the tile is first drawn.

use super::overlay::Pool;
use super::{view_code, CONTEXT_COLUMNS, TILE_COLUMNS};
use super::{Target, SOURCE_LAYERS_COLUMNS, SOURCE_LAYERS_COUNT, SOURCE_LAYERS_ROWS};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use wasm_bindgen::{Clamped, JsCast};
use web_sys::HtmlCanvasElement;

/// Most tiles kept: about 0.8 MB of pictures and 1 MB of canvas each.
const MAX_TILES: usize = 64;

/// (file id, channel view, tile index). Not the sample rate: correcting
/// for time expansion changes where a tile is drawn, not what is in it.
pub type Key = (u64, u32, u64);

pub fn key(t: &Target, tile: u64) -> Key {
    (t.file_id, view_code(t.view), tile)
}

struct Tile {
    /// Picture by picture, row by row (row 0 at 0 Hz), [`TILE_COLUMNS`]
    /// columns each.
    layers: Vec<u8>,
    /// The blended picture, and which layers and pooling it has.
    canvas: Option<(HtmlCanvasElement, [bool; SOURCE_LAYERS_COUNT], Pool)>,
}

#[derive(Default)]
struct Cache {
    tiles: HashMap<Key, Tile>,
    /// Least recently used first.
    order: VecDeque<Key>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

pub fn contains(key: &Key) -> bool {
    CACHE.with(|c| c.borrow().tiles.contains_key(key))
}

pub fn clear() {
    CACHE.with(|c| *c.borrow_mut() = Cache::default());
}

/// The middle [`TILE_COLUMNS`] columns of the network's output, the part of
/// it a tile keeps.
pub fn middle_columns(output: &[u8]) -> Vec<u8> {
    let mut layers = Vec::with_capacity(SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * TILE_COLUMNS);
    for row in output.chunks_exact(SOURCE_LAYERS_COLUMNS) {
        layers.extend_from_slice(&row[CONTEXT_COLUMNS..CONTEXT_COLUMNS + TILE_COLUMNS]);
    }
    layers
}

/// Runs `f` on a computed tile's pictures, in the layout [`insert`] keeps.
pub fn with_layers<R>(key: &Key, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
    CACHE.with(|c| c.borrow().tiles.get(key).map(|t| f(&t.layers)))
}

/// Keeps the middle [`TILE_COLUMNS`] columns of the network's output.
pub fn insert(key: Key, output: Vec<u8>) {
    let layers = middle_columns(&output);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.order.retain(|k| *k != key);
        c.order.push_back(key);
        c.tiles.insert(
            key,
            Tile {
                layers,
                canvas: None,
            },
        );
        while c.order.len() > MAX_TILES {
            if let Some(old) = c.order.pop_front() {
                c.tiles.remove(&old);
            }
        }
    });
}

/// The tile's picture for `shown`, pooled by `pool`, with 0 Hz at the
/// bottom. `None` when the tile is not computed.
pub fn canvas(
    key: &Key,
    shown: [bool; SOURCE_LAYERS_COUNT],
    pool: Pool,
) -> Option<HtmlCanvasElement> {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let tile = c.tiles.get_mut(key)?;
        if let Some((canvas, for_shown, for_pool)) = &tile.canvas {
            if *for_shown == shown && *for_pool == pool {
                return Some(canvas.clone());
            }
        }
        let canvas = make_canvas(&tile.layers, shown, pool)?;
        tile.canvas = Some((canvas.clone(), shown, pool));
        Some(canvas)
    })
}

fn make_canvas(
    layers: &[u8],
    shown: [bool; SOURCE_LAYERS_COUNT],
    pool: Pool,
) -> Option<HtmlCanvasElement> {
    let rgba = super::overlay::blend(layers, shown, pool);
    rgba_canvas(
        &rgba,
        (TILE_COLUMNS / pool.cols) as u32,
        (SOURCE_LAYERS_ROWS / pool.rows) as u32,
    )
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
