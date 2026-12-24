// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Progressive tile cache for spectrogram rendering.
//!
//! Google Maps-style LOD system: each LOD level has its own tile index space.
//! All tiles have the same number of columns (`TILE_COLS = 256`), but different
//! LODs cover different time ranges: (note: these change in different modes)
//!
//! - LOD 0: hop=8192, covers ~2M samples/tile (ultra-wide, quality downscaled)
//! - LOD 1: hop=2048, covers ~524K samples/tile (wide overview, quality downscaled)
//! - LOD 2: hop=512, covers ~131K samples/tile (normal — baseline)
//! - LOD 3: hop=128, covers ~33K samples/tile (zoomed in)
//! - LOD 4: hop=32, covers ~8K samples/tile (deep zoom)
//! - LOD 5: hop=8, covers ~2K samples/tile (extreme zoom)
//! - LOD 6: hop=2, covers ~512 samples/tile (sample-level zoom)
//! - LOD 7: hop=1, covers ~256 samples/tile (finest; hop cannot go below 1)
//!
//! Levels 0–6 step 4× apart; LOD 7 is 2× finer than LOD 6 (since hop must be
//! an integer ≥ 1). The renderer picks the ideal LOD
//! for the current zoom and falls back to coarser LODs when tiles aren't cached.
//! FFT size is adaptive per LOD via `FftMode::fft_for_lod()`.
//!
//! Four independent caches with separate LRU eviction budgets:
//! - Magnitude (512 MB) — standard STFT spectrogram tiles
//! - Flow (120 MB) — optical-flow tiles
//! - Reassignment: main-frequency line points (LOD 2+ only), kept in
//!   `reassign_line`
//! - Chromagram (64 MB) — chromagram tiles
//!
//! Tiles are computed asynchronously via `spawn_local` with `setTimeout(0)`
//! yielding to keep the UI responsive. Concurrency is capped at
//! `MAX_CONCURRENT_SPAWNS` across all cache types to prevent
//! wasm-bindgen-futures RefCell reentrant borrow panics. Completed tiles
//! bump `tile_ready_signal` to trigger re-rendering and schedule remaining
//! missing tiles.

use crate::audio::streaming_source;
use crate::canvas::display_dc::{self, DcTarget};
use crate::canvas::spectrogram_renderer::{self, FlowAlgo, PreRendered};
use crate::canvas::tile_work;
use crate::dsp::fft::{
    centre_lead, centre_lead_resampled, display_column_count, display_frames_len,
    display_frames_len_resampled, ColumnFrames, DelayedRead,
};
use crate::dsp::two_size::Advance;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile, PlaybackMode};
use crate::viewport;
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;

/// Number of spectrogram columns per tile (constant across all LODs).
pub const TILE_COLS: usize = 256;

/// Samples read before a tile's own when XForm shows pitch-shifted audio.
/// A multiple of the pitch shifter's grain length.
const XFORM_TILE_PAD: usize = 8192;

/// Main magnitude spectrogram cache budget.
/// Sized for adaptive FFT modes where L0/L1 tiles can be 4–8× larger than base.
const MAGNITUDE_MAX_BYTES: usize = 512 * 1024 * 1024;
/// Flow cache budget.
const FLOW_MAX_BYTES: usize = 120 * 1024 * 1024;
/// Chromagram cache budget.
const CHROMA_MAX_BYTES: usize = 64 * 1024 * 1024;
/// Resonator cache budget. Resonator tiles have the same layout as magnitude
/// tiles (dB per pixel) so this sizing mirrors the magnitude cache.
const RESONATOR_MAX_BYTES: usize = 256 * 1024 * 1024;
/// About the most bytes of magnitude tiles the background preload makes: it
/// makes tiles on each side of the view, out to as many as this holds.
/// Without a limit it made tiles for the whole file until the cache was 90%
/// full (460 MB) whenever a file was long enough, and WASM memory, once
/// grown, is never returned. Tiles the view asks for can still fill the
/// cache to `MAGNITUDE_MAX_BYTES`.
const PRELOAD_MAX_BYTES: usize = 64 * 1024 * 1024;
/// Screens past each edge of the view that the preload always makes, so
/// that scrolling a screen or two shows finished tiles even when
/// [`PRELOAD_MAX_BYTES`] holds fewer (large FFT sizes, wide windows).
const PRELOAD_MIN_SCREENS: f64 = 2.0;
/// The most bytes of tiles the preload makes for [`PRELOAD_MIN_SCREENS`].
const PRELOAD_SCREENS_MAX_BYTES: usize = 192 * 1024 * 1024;

/// How many tiles on each side of the view the preload makes, so that its
/// tiles take about [`PRELOAD_MAX_BYTES`] at FFT size `fft_size`, or reach
/// [`PRELOAD_MIN_SCREENS`] past the view when that is more. `view_tiles` is
/// the width of the view in tiles.
fn preload_max_distance(fft_size: usize, view_tiles: f64) -> usize {
    let tile_bytes = (TILE_COLS * (fft_size / 2 + 1) * std::mem::size_of::<f32>()).max(1);
    let by_bytes = (PRELOAD_MAX_BYTES / tile_bytes / 2).max(1);
    let by_screens = (view_tiles * (0.5 + PRELOAD_MIN_SCREENS)).ceil() as usize;
    let screens_cap = PRELOAD_SCREENS_MAX_BYTES / tile_bytes / 2;
    by_bytes.max(by_screens.min(screens_cap))
}

/// Most magnitude tiles in flight at once (tiles in view included) for the
/// background preload and prefetch to add more. The rest of
/// [`MAX_CONCURRENT_SPAWNS`] is left for tiles that come into view.
const PRELOAD_MAX_IN_FLIGHT: usize = 4;

/// Maximum time (ms) a tile can be in-flight before being considered stuck.
pub(crate) const IN_FLIGHT_TIMEOUT_MS: f64 = 10_000.0;

/// Maximum number of concurrent spawn_local tile tasks across all categories.
/// Prevents wasm-bindgen-futures RefCell reentrant borrow panics when many
/// tiles are scheduled simultaneously (e.g. large files).
const MAX_CONCURRENT_SPAWNS: usize = 8;

fn visible_window_for_file(state: &AppState, file_idx: usize) -> Option<(f64, f64)> {
    let files = state.library.files().get_untracked();
    let file = files.get(file_idx)?;
    let file_time_res = file.spectrogram.time_resolution;
    let file_duration = file.audio.duration_secs;
    let scroll = state.view.scroll_offset().get_untracked();
    let zoom = state.view.zoom_level().get_untracked();
    let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();

    if state.library.current_index().get_untracked() == Some(file_idx) {
        let visible_time = viewport::visible_time(canvas_w, zoom, file_time_res);
        return viewport::data_window(scroll, visible_time, file_duration);
    }

    let timeline = state.timeline.active().get_untracked();
    let tl = timeline.as_ref()?;
    let global_time_res = tl
        .primary_segment()
        .and_then(|s| files.get(s.file_index))
        .map(|f| f.spectrogram.time_resolution)
        .unwrap_or(file_time_res);
    let visible_time = viewport::visible_time(canvas_w, zoom, global_time_res);
    if visible_time <= 0.0 {
        return None;
    }
    let visible_start = scroll;
    let visible_end = scroll + visible_time;

    tl.segments
        .iter()
        .filter(|seg| seg.file_index == file_idx)
        .find_map(|seg| {
            let seg_start = seg.timeline_offset_secs;
            let seg_end = seg_start + seg.duration_secs;
            if seg_start >= visible_end || seg_end <= visible_start {
                return None;
            }
            let local_start = (visible_start - seg_start).max(0.0);
            let local_end = (visible_end - seg_start).min(seg.duration_secs);
            if local_end > local_start {
                Some((local_start, local_end))
            } else {
                None
            }
        })
}

fn visible_tile_focus_for_file(
    state: &AppState,
    file_idx: usize,
    total_cols: usize,
    time_res: f64,
) -> Option<(usize, usize, usize)> {
    if total_cols == 0 || time_res <= 0.0 {
        return None;
    }

    let (local_start, local_end) = visible_window_for_file(state, file_idx)?;
    let max_col = total_cols.saturating_sub(1) as f64;
    let start_col = (local_start / time_res).clamp(0.0, max_col);
    let end_col = ((local_end / time_res) - 0.001).clamp(0.0, max_col);
    if end_col < start_col {
        return None;
    }

    let first_tile = (start_col / TILE_COLS as f64).floor() as usize;
    let last_tile = (end_col / TILE_COLS as f64).floor() as usize;
    let center_col = ((local_start + local_end) * 0.5 / time_res).clamp(0.0, max_col);
    let center_tile = (center_col / TILE_COLS as f64).floor() as usize;
    Some((
        first_tile,
        last_tile,
        center_tile.clamp(first_tile, last_tile),
    ))
}

fn full_tile_order(n_tiles: usize, center_tile: usize) -> Vec<usize> {
    if n_tiles == 0 {
        return Vec::new();
    }

    let clamped_center = center_tile.min(n_tiles - 1);
    let mut order = Vec::with_capacity(n_tiles);
    order.push(clamped_center);

    let mut distance = 1usize;
    while order.len() < n_tiles {
        if let Some(left) = clamped_center.checked_sub(distance) {
            order.push(left);
        }
        let right = clamped_center + distance;
        if right < n_tiles {
            order.push(right);
        }
        distance += 1;
    }

    order
}

/// Check if a file is currently visible and should be prioritised.
pub(crate) fn is_current_file(state: &AppState, file_idx: usize) -> bool {
    visible_window_for_file(state, file_idx).is_some()
}

// ── LOD configuration ────────────────────────────────────────────────────────

pub struct LodConfig {
    pub fft_size: usize,
    pub hop_size: usize,
}

pub const NUM_LODS: usize = 8;

/// The LOD level used as the spatial coordinate baseline (hop=512).
/// All scroll positions, total_cols, etc. are expressed in this LOD's column space.
pub const LOD_BASELINE: u8 = 2;

/// Hop size of the baseline LOD — used for coordinate-space calculations.
pub const BASELINE_HOP: usize = 512;

pub const LOD_CONFIGS: [LodConfig; NUM_LODS] = [
    LodConfig {
        fft_size: 256,
        hop_size: 8192,
    }, // LOD 0 — ultra-wide overview (quality downscaled)
    LodConfig {
        fft_size: 256,
        hop_size: 2048,
    }, // LOD 1 — wide overview (quality downscaled)
    LodConfig {
        fft_size: 256,
        hop_size: 512,
    }, // LOD 2 — normal resolution (baseline)
    LodConfig {
        fft_size: 256,
        hop_size: 128,
    }, // LOD 3 — zoomed in
    LodConfig {
        fft_size: 256,
        hop_size: 32,
    }, // LOD 4 — deep zoom
    LodConfig {
        fft_size: 256,
        hop_size: 8,
    }, // LOD 5 — extreme zoom
    LodConfig {
        fft_size: 256,
        hop_size: 2,
    }, // LOD 6 — sample-level zoom
    LodConfig {
        fft_size: 128,
        hop_size: 1,
    }, // LOD 7 — per-sample zoom (finest possible)
];

/// Select the ideal LOD level for the current zoom.
/// `zoom` is pixels per baseline (LOD2) column.
pub fn select_lod(zoom: f64) -> u8 {
    // LOD 7 is only 2× finer than LOD 6 (hop 1 vs 2), so its threshold is 2×.
    if zoom >= 256.0 {
        7
    } else if zoom >= 128.0 {
        6
    } else if zoom >= 32.0 {
        5
    } else if zoom >= 8.0 {
        4
    } else if zoom >= 2.0 {
        3
    } else if zoom >= 0.5 {
        2
    } else if zoom >= 0.125 {
        1
    } else {
        0
    }
}

/// Ratio of baseline (LOD2) columns to LOD_L columns (how many LOD_L cols per baseline col).
/// LOD0: 0.0625, LOD1: 0.25, LOD2: 1.0, LOD3: 4.0, LOD4: 16.0, LOD5: 64.0, LOD6: 256.0, LOD7: 512.0
pub fn lod_ratio(lod: u8) -> f64 {
    BASELINE_HOP as f64 / LOD_CONFIGS[lod as usize].hop_size as f64
}

/// The first and the last tile of level `lod` over the baseline columns
/// `start` to `end`, also where the file has no such tiles.
pub fn tiles_over(lod: u8, start: f64, end: f64) -> (usize, usize) {
    let ratio = lod_ratio(lod);
    let cols = TILE_COLS as f64;
    (
        (start * ratio / cols).floor() as usize,
        ((end * ratio - 0.001).max(0.0) / cols).floor() as usize,
    )
}

/// Tile count at a given LOD for a file with `total_samples` audio samples:
/// enough for every display column, one per hop up to the last sample
/// (`fft::display_column_count`), whatever the FFT size.
pub fn tile_count_for_samples(total_samples: usize, lod: u8) -> usize {
    let config = &LOD_CONFIGS[lod as usize];
    display_column_count(total_samples, config.hop_size).div_ceil(TILE_COLS)
}

/// Resonator tile count at a given LOD: resonator columns end at the last
/// whole hop (a column is the bank's state at the end of its hop).
pub fn resonator_tile_count_for_samples(total_samples: usize, lod: u8) -> usize {
    (total_samples / LOD_CONFIGS[lod as usize].hop_size).div_ceil(TILE_COLS)
}

/// Samples in file `file_idx`'s recording, 0 when there is no such file.
pub fn file_total_samples(state: &AppState, file_idx: usize) -> usize {
    state.library.files().with_untracked(|files| {
        files
            .get(file_idx)
            .map(|f| f.audio.source.total_samples() as usize)
            .unwrap_or(0)
    })
}

/// Map a tile index from one LOD to the corresponding tile at a lower (coarser) LOD.
/// Returns (fallback_tile_idx, sub_col_start, sub_col_end) — the sub-region within
/// the fallback tile that covers the same time range.
pub fn fallback_tile_info(
    target_lod: u8,
    target_tile: usize,
    fallback_lod: u8,
) -> (usize, f64, f64) {
    let target_hop = LOD_CONFIGS[target_lod as usize].hop_size;
    let fb_hop = LOD_CONFIGS[fallback_lod as usize].hop_size;

    // Sample range of the target tile
    let sample_start = target_tile * TILE_COLS * target_hop;
    let sample_end = sample_start + TILE_COLS * target_hop;

    // Convert to fallback tile/column space
    let fb_col_start = sample_start as f64 / fb_hop as f64;
    let fb_col_end = sample_end as f64 / fb_hop as f64;

    let fb_tile = (fb_col_start / TILE_COLS as f64).floor() as usize;
    let fb_src_start = fb_col_start - (fb_tile * TILE_COLS) as f64;
    let fb_src_end = fb_col_end - (fb_tile * TILE_COLS) as f64;

    (fb_tile, fb_src_start, fb_src_end)
}

// ── Cache data structures ────────────────────────────────────────────────────

// The tile container, `Tile`, and the in-flight timeout/spawn-count helpers
// live in `oversample-core` so their eviction / byte-accounting / timeout logic
// is host-testable (the WASM frontend crate can't be `cargo test`ed). See
// `oversample-core/src/canvas/tile_cache_core.rs`. `Tile` is re-exported so
// external callers keep using `tile_cache::Tile`; the wasm-coupled machinery
// (thread-locals, scheduling, generations, `js_sys::Date` time) stays here.
use oversample_core::canvas::tile_cache_core::{
    in_flight_active_count, in_flight_is_active, ChromaKey, TileCache,
};
pub use oversample_core::canvas::tile_cache_core::{Tile, TileKey};

thread_local! {
    /// Unified magnitude tile cache — all LOD levels in one cache.
    static CACHE: RefCell<TileCache> = RefCell::new(TileCache::new(MAGNITUDE_MAX_BYTES));
    /// Map of (file_idx, lod, tile_idx) → timestamp (ms) for tiles currently being generated.
    /// Entries older than IN_FLIGHT_TIMEOUT_MS are considered stuck and can be re-scheduled.
    static IN_FLIGHT: RefCell<HashMap<TileKey, f64>> =
        RefCell::new(HashMap::new());
    /// Generation counter — incremented on every clear_all_tiles(). In-flight
    /// async tasks capture the generation at spawn time and discard their result
    /// if a clear happened while they were computing (prevents stale tiles).
    static CACHE_GENERATION: RefCell<u64> = const { RefCell::new(0) };

    /// Flow-mode tile cache — multi-LOD, same TileKey as magnitude tiles.
    static FLOW_CACHE: RefCell<TileCache> = RefCell::new(TileCache::new(FLOW_MAX_BYTES));
    static FLOW_IN_FLIGHT: RefCell<HashMap<TileKey, f64>> =
        RefCell::new(HashMap::new());
    static FLOW_CACHE_GENERATION: RefCell<u64> = const { RefCell::new(0) };


    /// Chromagram tile cache (baseline-LOD only). 512 LRU-compaction floor
    /// matches the original ChromaTileCache (vs 1024 for the multi-LOD caches).
    static CHROMA_CACHE: RefCell<TileCache<ChromaKey>> =
        RefCell::new(TileCache::with_floor(CHROMA_MAX_BYTES, 512));
    static CHROMA_IN_FLIGHT: RefCell<HashMap<ChromaKey, f64>> =
        RefCell::new(HashMap::new());

    /// Cached per-file global chromagram normalisation maxima (max_class, max_note).
    static CHROMA_GLOBAL_MAX: RefCell<HashMap<usize, (f32, f32)>> =
        RefCell::new(HashMap::new());

    /// Resonator tile cache — multi-LOD, same TileKey as magnitude tiles.
    /// Stores absolute dB values per pixel (identical layout to magnitude tiles).
    static RESONATOR_CACHE: RefCell<TileCache> = RefCell::new(TileCache::new(RESONATOR_MAX_BYTES));
    static RESONATOR_IN_FLIGHT: RefCell<HashMap<TileKey, f64>> =
        RefCell::new(HashMap::new());
    static RESONATOR_CACHE_GENERATION: RefCell<u64> = const { RefCell::new(0) };
}

// ── IN_FLIGHT helpers ────────────────────────────────────────────────────────

/// Returns true if the total number of active in-flight tasks across all
/// categories has reached `MAX_CONCURRENT_SPAWNS`.
pub(crate) fn at_spawn_limit() -> bool {
    let now = js_sys::Date::now();
    let mag = IN_FLIGHT.with(|s| in_flight_active_count(&s.borrow(), now, IN_FLIGHT_TIMEOUT_MS));
    let flow =
        FLOW_IN_FLIGHT.with(|s| in_flight_active_count(&s.borrow(), now, IN_FLIGHT_TIMEOUT_MS));
    let reassign = crate::canvas::reassign_line::in_flight_count(now);
    let chroma =
        CHROMA_IN_FLIGHT.with(|s| in_flight_active_count(&s.borrow(), now, IN_FLIGHT_TIMEOUT_MS));
    let reson = RESONATOR_IN_FLIGHT
        .with(|s| in_flight_active_count(&s.borrow(), now, IN_FLIGHT_TIMEOUT_MS));
    mag + flow + reassign + chroma + reson >= MAX_CONCURRENT_SPAWNS
}

/// Magnitude tiles in flight (scheduled and not yet done).
fn magnitude_in_flight() -> usize {
    IN_FLIGHT
        .with(|f| in_flight_active_count(&f.borrow(), js_sys::Date::now(), IN_FLIGHT_TIMEOUT_MS))
}

pub(crate) fn has_active_in_flight<K: Eq + std::hash::Hash>(
    map: &mut HashMap<K, f64>,
    key: &K,
) -> bool {
    in_flight_is_active(map, key, js_sys::Date::now(), IN_FLIGHT_TIMEOUT_MS)
}

// ── CacheCtx: bundles one cache's thread-locals ──────────────────────────────
//
// The magnitude / flow / reassign / resonator caches each own a (TileCache,
// in-flight map, generation counter) triple and had a full set of near-identical
// get / borrow / clear / stats / still-active wrappers. CacheCtx bundles the
// three thread-local handles so that synchronous wrapper layer is written once;
// the public `*_tile` / `clear_*` functions below are thin shims that pick a
// ctx. The wasm scheduling in `schedule_*` still drives the thread-locals
// directly — only this wrapper layer is deduplicated.
//
// Chroma is intentionally excluded: its key is (file_idx, tile_idx) and it has
// bespoke global-max bookkeeping, so it keeps its own wrappers.
struct CacheCtx {
    cache: &'static std::thread::LocalKey<RefCell<TileCache>>,
    in_flight: &'static std::thread::LocalKey<RefCell<HashMap<TileKey, f64>>>,
    generation: &'static std::thread::LocalKey<RefCell<u64>>,
}

impl CacheCtx {
    fn get(&self, file_idx: usize, lod: u8, tile_idx: usize) -> Option<()> {
        self.cache
            .with(|c| c.borrow().get(file_idx, lod, tile_idx).map(|_| ()))
    }

    /// Touch (mark recently-used) then borrow a cached tile. The double-`with`
    /// dance drops the `borrow_mut` before re-borrowing shared, avoiding a
    /// reentrant RefCell panic across the thread-local boundary.
    fn borrow_tile<R>(
        &self,
        file_idx: usize,
        lod: u8,
        tile_idx: usize,
        f: impl FnOnce(&Tile) -> R,
    ) -> Option<R> {
        self.cache.with(|c| {
            let mut cache = c.borrow_mut();
            let key = TileKey {
                file_idx,
                lod,
                tile_idx,
            };
            if cache.contains_key(&key) {
                cache.touch(key);
                drop(cache);
                self.cache.with(|c| c.borrow().get_keyed(&key).map(f))
            } else {
                None
            }
        })
    }

    fn request_still_active(&self, key: &TileKey) -> bool {
        self.in_flight
            .with(|s| has_active_in_flight(&mut s.borrow_mut(), key))
    }

    fn tile_active(&self, file_idx: usize, lod: u8, tile_idx: usize) -> bool {
        self.request_still_active(&TileKey {
            file_idx,
            lod,
            tile_idx,
        })
    }

    fn bump_generation(&self) {
        self.generation.with(|g| *g.borrow_mut() += 1);
    }

    /// Clear every tile + in-flight entry for this cache and bump its generation
    /// so any still-running async task discards its result on completion.
    fn clear_all(&self) {
        self.cache.with(|c| c.borrow_mut().clear_all());
        self.in_flight.with(|s| s.borrow_mut().clear());
        self.bump_generation();
    }

    fn clear_file(&self, file_idx: usize) {
        self.cache.with(|c| c.borrow_mut().clear_for_file(file_idx));
        self.in_flight
            .with(|s| s.borrow_mut().retain(|k, _| k.file_idx != file_idx));
        self.bump_generation();
    }

    fn debug_stats(
        &self,
        file_idx: usize,
        lod: u8,
        first_tile: usize,
        last_tile: usize,
    ) -> TileDebugStats {
        self.cache.with(|c| {
            let cache = c.borrow();
            self.in_flight.with(|s| {
                let mut inflight = s.borrow_mut();
                let mut stats = collect_debug_stats(
                    cache.len(),
                    &mut inflight,
                    (first_tile..=last_tile).map(|tile_idx| TileKey {
                        file_idx,
                        lod,
                        tile_idx,
                    }),
                    |key| cache.contains_key(key),
                );
                stats.used_bytes = cache.total_bytes();
                stats.max_bytes = cache.max_bytes();
                stats
            })
        })
    }
}

fn magnitude_ctx() -> CacheCtx {
    CacheCtx {
        cache: &CACHE,
        in_flight: &IN_FLIGHT,
        generation: &CACHE_GENERATION,
    }
}
fn flow_ctx() -> CacheCtx {
    CacheCtx {
        cache: &FLOW_CACHE,
        in_flight: &FLOW_IN_FLIGHT,
        generation: &FLOW_CACHE_GENERATION,
    }
}
fn resonator_ctx() -> CacheCtx {
    CacheCtx {
        cache: &RESONATOR_CACHE,
        in_flight: &RESONATOR_IN_FLIGHT,
        generation: &RESONATOR_CACHE_GENERATION,
    }
}

// ── Public API: magnitude tile cache ─────────────────────────────────────────

pub fn get_tile(file_idx: usize, lod: u8, tile_idx: usize) -> Option<()> {
    magnitude_ctx().get(file_idx, lod, tile_idx)
}

/// True when the magnitude tile is in the cache and is the full one, not only
/// a quick picture of it ([`schedule_quick_tile`]).
pub fn has_full_tile(file_idx: usize, lod: u8, tile_idx: usize) -> bool {
    CACHE.with(|c| c.borrow().has_full(&TileKey::new(file_idx, lod, tile_idx)))
}

pub fn borrow_tile<R>(
    file_idx: usize,
    lod: u8,
    tile_idx: usize,
    f: impl FnOnce(&Tile) -> R,
) -> Option<R> {
    magnitude_ctx().borrow_tile(file_idx, lod, tile_idx, f)
}

pub fn clear_file(file_idx: usize) {
    magnitude_ctx().clear_file(file_idx);
    crate::source_layers::detail::clear();
}

/// Clear all magnitude tiles (all files, all LODs). Used when global
/// settings like FFT size change and all cached tiles become stale.
pub fn clear_all_tiles() {
    magnitude_ctx().clear_all();
    crate::canvas::spectrogram_renderer::clear_tile_canvas_cache();
}

/// Clear all tile caches (main, flow, reassign, chroma, resonator). Used when
/// a global parameter like channel_view changes and all tiles need recomputation.
pub fn clear_all_caches() {
    clear_all_tiles();
    clear_flow_cache();
    crate::canvas::reassign_line::clear_all();
    clear_chroma_cache();
    clear_resonator_cache();
}

pub fn evict_far(file_idx: usize, lod: u8, center_tile: usize, keep_radius: usize) {
    CACHE.with(|c| {
        c.borrow_mut()
            .evict_far_from(file_idx, lod, center_tile, keep_radius)
    });
}

/// Evict tiles far from ALL given centers. A tile is only evicted if it falls
/// outside every (center, radius) zone — tiles near any center are kept.
pub fn evict_far_multi(file_idx: usize, lod: u8, centers: &[(usize, usize)]) {
    CACHE.with(|c| {
        c.borrow_mut().clear_keys(|k| {
            k.file_idx == file_idx
                && k.lod == lod
                && centers
                    .iter()
                    .all(|&(center, radius)| k.tile_idx.abs_diff(center) > radius)
        });
    });
}

/// Remove IN_FLIGHT entries far from the current viewport center.
/// Prevents old in-flight computations from blocking cache resources
/// when the user scrolls fast past them.
pub fn cancel_far_in_flight(file_idx: usize, lod: u8, center_tile: usize, keep_radius: usize) {
    IN_FLIGHT.with(|s| {
        let mut map = s.borrow_mut();
        if map.is_empty() {
            return;
        }
        map.retain(|k, _| {
            k.file_idx != file_idx
                || k.lod != lod
                || k.tile_idx.abs_diff(center_tile) <= keep_radius
        });
    });
}

/// Drops the requests for tiles of file `file_idx` that are neither in the
/// main view nor among the next `ahead` tiles of their level to come into
/// view (`tile_work::near_view`).
pub fn cancel_outside_view(file_idx: usize, ahead: usize) {
    let dropped = IN_FLIGHT.with(|s| {
        let mut s = s.borrow_mut();
        let before = s.len();
        s.retain(|k, _| k.file_idx != file_idx || tile_work::near_view(k, ahead));
        s.len() < before
    });
    if dropped {
        // Some may be the background preload's, which has moved on from them.
        // It starts from the middle of the view again and passes over the
        // tiles that are made.
        BG_PRELOAD.with(|bg| {
            if let Some(s) = bg.borrow_mut().as_mut() {
                s.next_distance = 0;
            }
        });
    }
}

/// Cancel in-flight entries far from ALL given centers.
pub fn cancel_far_in_flight_multi(file_idx: usize, lod: u8, centers: &[(usize, usize)]) {
    IN_FLIGHT.with(|s| {
        let mut map = s.borrow_mut();
        if map.is_empty() {
            return;
        }
        map.retain(|k, _| {
            k.file_idx != file_idx
                || k.lod != lod
                || centers
                    .iter()
                    .any(|&(center, radius)| k.tile_idx.abs_diff(center) <= radius)
        });
    });
}

/// Returns the count of visible tiles that are neither cached nor in-flight.
/// Used by the render effect to detect stuck states needing recovery.
pub fn count_missing_visible(
    file_idx: usize,
    lod: u8,
    first_tile: usize,
    last_tile: usize,
) -> usize {
    CACHE.with(|c| {
        let cache = c.borrow();
        IN_FLIGHT.with(|s| {
            let mut inflight = s.borrow_mut();
            (first_tile..=last_tile)
                .filter(|&t| {
                    let key = TileKey {
                        file_idx,
                        lod,
                        tile_idx: t,
                    };
                    !cache.contains_key(&key) && !has_active_in_flight(&mut inflight, &key)
                })
                .count()
        })
    })
}

/// Returns (used_bytes, max_bytes) for the magnitude tile cache.
pub fn cache_usage() -> (usize, usize) {
    CACHE.with(|c| {
        let cache = c.borrow();
        (cache.total_bytes(), cache.max_bytes())
    })
}

#[derive(Clone, Copy)]
pub struct TileDebugStats {
    pub visible_cached: usize,
    pub visible_in_flight: usize,
    pub visible_missing: usize,
    pub total_cached: usize,
    pub total_in_flight: usize,
    pub used_bytes: usize,
    pub max_bytes: usize,
}

fn collect_debug_stats<K>(
    tiles_len: usize,
    inflight: &mut HashMap<K, f64>,
    visible_keys: impl Iterator<Item = K>,
    contains_tile: impl Fn(&K) -> bool,
) -> TileDebugStats
where
    K: Eq + std::hash::Hash + Copy,
{
    let mut visible_cached = 0usize;
    let mut visible_in_flight = 0usize;
    let mut visible_missing = 0usize;

    for key in visible_keys {
        if contains_tile(&key) {
            visible_cached += 1;
        } else if has_active_in_flight(inflight, &key) {
            visible_in_flight += 1;
        } else {
            visible_missing += 1;
        }
    }

    let inflight_keys: Vec<K> = inflight.keys().copied().collect();
    let total_in_flight = inflight_keys
        .into_iter()
        .filter(|key| has_active_in_flight(inflight, key))
        .count();

    TileDebugStats {
        visible_cached,
        visible_in_flight,
        visible_missing,
        total_cached: tiles_len,
        total_in_flight,
        used_bytes: 0,
        max_bytes: 0,
    }
}

pub fn magnitude_debug_stats(
    file_idx: usize,
    lod: u8,
    first_tile: usize,
    last_tile: usize,
) -> TileDebugStats {
    magnitude_ctx().debug_stats(file_idx, lod, first_tile, last_tile)
}

pub fn flow_debug_stats(
    file_idx: usize,
    lod: u8,
    first_tile: usize,
    last_tile: usize,
) -> TileDebugStats {
    flow_ctx().debug_stats(file_idx, lod, first_tile, last_tile)
}

pub fn magnitude_tile_active(file_idx: usize, lod: u8, tile_idx: usize) -> bool {
    magnitude_ctx().tile_active(file_idx, lod, tile_idx)
}

pub fn flow_tile_active(file_idx: usize, lod: u8, tile_idx: usize) -> bool {
    flow_ctx().tile_active(file_idx, lod, tile_idx)
}

/// How many full tiles are asked for that have a quick picture now.
pub fn full_tiles_in_flight() -> usize {
    let now = js_sys::Date::now();
    CACHE.with(|c| {
        let c = c.borrow();
        IN_FLIGHT.with(|s| {
            s.borrow()
                .iter()
                .filter(|(key, &since)| now - since < IN_FLIGHT_TIMEOUT_MS && c.contains_key(key))
                .count()
        })
    })
}

fn magnitude_request_still_active(key: &TileKey) -> bool {
    magnitude_ctx().request_still_active(key)
}

/// True while magnitude tile `key` is still being asked for.
pub(crate) fn magnitude_request_active(key: &TileKey) -> bool {
    magnitude_request_still_active(key)
}

/// After a pause in a magnitude tile's computation: true while the tile is
/// still wanted (its request is in flight and no clear has happened since
/// generation `gen`). Renews the request's start time, so a tile that waits
/// long for its turn is not taken for stuck and scheduled a second time.
fn tile_still_wanted(key: &TileKey, gen: u64) -> bool {
    if CACHE_GENERATION.with(|g| *g.borrow()) != gen {
        return false;
    }
    IN_FLIGHT.with(|s| {
        let mut s = s.borrow_mut();
        if has_active_in_flight(&mut s, key) {
            s.insert(*key, js_sys::Date::now());
            true
        } else {
            false
        }
    })
}

/// How long a magnitude tile outside the view waits at most before the
/// views are told it is ready (ms).
const OFF_VIEW_NOTIFY_MS: i32 = 250;

thread_local! {
    /// True while a notice for tiles outside the view is waiting.
    static OFF_VIEW_NOTIFY_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tells the views that magnitude tile `key` is in the cache. A tile in
/// view (`tile_work::tile_in_view`) is drawn on the next frame. Tiles
/// outside it, mostly from the background preload, are announced together
/// at most every [`OFF_VIEW_NOTIFY_MS`]: each notice redraws the
/// spectrogram, which takes several ms at large FFT sizes, and the tiles
/// are now finished one at a time.
fn notify_tile_ready(state: AppState, key: &TileKey) {
    let bump = move || {
        state
            .viewmode
            .tile_ready_signal()
            .update(|n| *n = n.wrapping_add(1));
    };
    if tile_work::tile_in_view(key) {
        bump();
        return;
    }
    if OFF_VIEW_NOTIFY_PENDING.with(|p| p.replace(true)) {
        return;
    }
    let cb = Closure::once(move || {
        OFF_VIEW_NOTIFY_PENDING.with(|p| p.set(false));
        bump();
    });
    let scheduled = web_sys::window().is_some_and(|w| {
        w.set_timeout_with_callback_and_timeout_and_arguments_0(
            cb.as_ref().unchecked_ref(),
            OFF_VIEW_NOTIFY_MS,
        )
        .is_ok()
    });
    if scheduled {
        cb.forget();
    } else {
        OFF_VIEW_NOTIFY_PENDING.with(|p| p.set(false));
        bump();
    }
}

/// A magnitude tile's image from `step`, which gives its columns one step
/// at a time, pausing between steps for the browser (`tile_work`). `width` is
/// the number of columns `step` gives. Columns are also added to `keep` when
/// given. `None` when the tile stops being wanted on the way.
async fn build_tile_sliced(
    turn: &mut tile_work::Turn,
    key: &TileKey,
    gen: u64,
    width: usize,
    mut step: impl FnMut(&mut Vec<u8>) -> Advance,
    mut keep: Option<&mut Vec<crate::types::SpectrogramColumn>>,
) -> Option<PreRendered> {
    let mut tile = spectrogram_renderer::DbTileBuilder::new(width);
    // The smear amounts of the column the step gave, when it has them.
    let mut smear = Vec::new();
    loop {
        if !tile_still_wanted(key, gen) {
            return None;
        }
        match step(&mut smear) {
            Advance::Column(col) => {
                tile.push(&col, &smear);
                if let Some(k) = keep.as_mut() {
                    k.push(col);
                }
            }
            Advance::Working => {}
            Advance::Done => break,
        }
        turn.pause().await;
    }
    Some(tile.finish())
}

/// The steps of an iterator of columns, one column per step.
fn column_steps(
    mut cols: impl Iterator<Item = crate::types::SpectrogramColumn>,
) -> impl FnMut(&mut Vec<u8>) -> Advance {
    move |_| match cols.next() {
        Some(c) => Advance::Column(c),
        None => Advance::Done,
    }
}

fn flow_request_still_active(key: &TileKey) -> bool {
    flow_ctx().request_still_active(key)
}

fn resonator_request_still_active(key: &TileKey) -> bool {
    resonator_ctx().request_still_active(key)
}

/// Display samples `start .. start + len` for columns whose windows are
/// centred on them: the recording read `lead` samples earlier (see
/// `fft::DelayedRead` and `fft::centre_lead`), less its offset `dc`, with
/// zeros before sample 0 and past the end. Stops at `end` samples of the
/// delayed recording: `fft::display_frames_len(total, window, hop)` gives
/// frames up to the last display column, the one that holds the recording's
/// last sample.
pub(crate) async fn read_delayed(
    source: &dyn crate::audio::source::AudioSource,
    cv: crate::audio::source::ChannelView,
    dc: f32,
    start: usize,
    len: usize,
    lead: isize,
    end: usize,
) -> Option<Vec<f32>> {
    let total = source.total_samples() as usize;
    let plan = DelayedRead::new(start, len, lead, total, end, 0, 0, 1);
    let (first, n) = plan.source_range();
    let mut read = streaming_source::read_region_ready(source, cv, first, n).await?;
    display_dc::subtract_dc(&mut read, dc);
    Some(plan.extract(&plan.assemble(&read)))
}

fn active_baseline_fft(state: AppState) -> usize {
    state
        .spect
        .fft_mode()
        .get_untracked()
        .fft_for_lod(LOD_BASELINE)
}

fn spectrogram_fft_size(data: &crate::types::SpectrogramData) -> Option<usize> {
    if let Some(first) = data.columns.first() {
        return Some(first.magnitudes.len().saturating_sub(1) * 2);
    }
    if data.freq_resolution > 0.0 {
        return Some((data.sample_rate as f64 / data.freq_resolution).round() as usize);
    }
    None
}

/// Returns the number of complete baseline-LOD tiles for a file currently in the cache.
pub fn tiles_ready(file_idx: usize, n_tiles: usize) -> usize {
    CACHE.with(|c| {
        let cache = c.borrow();
        (0..n_tiles)
            .filter(|&i| {
                cache.contains_key(&TileKey {
                    file_idx,
                    lod: LOD_BASELINE,
                    tile_idx: i,
                })
            })
            .count()
    })
}

// ── Generic LOD tile scheduling ──────────────────────────────────────────────

/// Columns a "Dual FFT" tile computes on each side of its own, `step`
/// original samples apart: at least `two_size::margin_cols(short, hop)` for
/// the short size and hop the columns are computed with. With pitch-shift
/// XForm the margin is also a whole number of 256-sample blocks, so the read
/// still starts on a multiple of 256 and the pitch shifter's grains fall on
/// the same samples in every tile.
fn two_size_margin_cols(
    short: usize,
    hop: usize,
    step: usize,
    align_256: bool,
    more: usize,
) -> usize {
    let margin = crate::dsp::two_size::margin_cols(short, hop) + more;
    if !align_256 || step == 0 {
        return margin;
    }
    (margin..margin + 256)
        .find(|n| (n * step) % 256 == 0)
        .unwrap_or(margin)
}

/// "Dual FFT" makes its columns only in [`schedule_tile_lod`]. The
/// baseline paths that copy plain columns from memory or the spectral store
/// hand their tile to it instead. True when the tile was handed over.
fn hand_two_size_tile_to_lod_path(state: AppState, file_idx: usize, tile_idx: usize) -> bool {
    if !state.spect.fft_mode().get_untracked().is_two_size() {
        return false;
    }
    schedule_tile_lod(state, file_idx, LOD_BASELINE, tile_idx);
    true
}

/// True when tiles of level `lod` are drawn as a quick picture first
/// ([`schedule_quick_tile`]). A "Dual FFT" tile coarser than the baseline
/// joins 4 or 16 columns into each of its own, and takes about 10 times as
/// long as the same tile with a plain FFT.
pub fn has_quick_tiles(state: AppState, lod: u8) -> bool {
    lod < LOD_BASELINE && state.spect.fft_mode().get_untracked().is_two_size()
}

/// Asks for a quick picture of a "Dual FFT" tile, unless the tile has a
/// picture: the same columns from the long FFT alone. Only at the levels of
/// [`has_quick_tiles`].
pub fn schedule_quick_tile(state: AppState, file_idx: usize, lod: u8, tile_idx: usize) {
    schedule_tile_from_samples(state, TileKey::new(file_idx, lod, tile_idx), true);
}

/// Schedule a tile at any LOD level. Computes STFT from audio samples.
/// Uses the user's chosen FFT mode (from `state.spect.fft_mode()`).
/// An FFT no longer than the hop the columns are computed at takes several
/// windows per column, joined (`fft::ColumnFrames`), so the whole column is
/// looked at. Replaces a quick picture of the tile.
pub fn schedule_tile_lod(state: AppState, file_idx: usize, lod: u8, tile_idx: usize) {
    schedule_tile_from_samples(state, TileKey::new(file_idx, lod, tile_idx), false);
}

/// Asks for the next picture that tile `key` lacks: a quick one first at the
/// levels of [`has_quick_tiles`], then the full one.
fn schedule_next_picture(state: AppState, key: TileKey) {
    let quick =
        has_quick_tiles(state, key.lod) && !CACHE.with(|c| c.borrow().contains_key(&key));
    schedule_tile_from_samples(state, key, quick);
}

fn schedule_tile_from_samples(state: AppState, key: TileKey, quick: bool) {
    use crate::dsp::two_size::short_size_for_hop;
    use oversample_core::dsp::column_pool::PoolAcc;

    let TileKey {
        file_idx,
        lod,
        tile_idx,
    } = key;
    let made = CACHE.with(|c| {
        let c = c.borrow();
        c.has_full(&key) || (quick && c.contains_key(&key))
    });
    if made {
        return;
    }
    if IN_FLIGHT.with(|s| has_active_in_flight(&mut s.borrow_mut(), &key)) {
        return;
    }
    if at_spawn_limit() {
        return;
    }

    // Bounds check: reject tiles that are entirely past the audio data.
    // This prevents futile async work and IN_FLIGHT entries that never resolve.
    let total_samples = state.library.files().with_untracked(|files| {
        files
            .get(file_idx)
            .map(|f| f.audio.source.total_samples() as usize)
            .unwrap_or(0)
    });
    let max_tiles = tile_count_for_samples(total_samples, lod);
    if tile_idx >= max_tiles {
        return;
    }

    IN_FLIGHT.with(|s| s.borrow_mut().insert(key, js_sys::Date::now()));

    // Capture generation so we can discard the result if a clear happened mid-compute
    let gen = CACHE_GENERATION.with(|g| *g.borrow());

    let config_hop = LOD_CONFIGS[lod as usize].hop_size;
    let fft_mode = state.spect.fft_mode().get_untracked();
    let actual_fft = fft_mode.fft_for_lod(lod);
    // The quick picture has the rows of the "Dual FFT" tile, which are those
    // of its long FFT.
    let two_size = fft_mode.is_two_size() && !quick;
    // Tiles are made again when the switch changes (`tile_scheduler`).
    let smear_shown = state.spect.smear().get_untracked();
    let with_smear = two_size && smear_shown == crate::state::SmearShown::Rose;
    let blur_smear = two_size && smear_shown == crate::state::SmearShown::Smooth;

    spawn_local(async move {
        yield_to_browser().await;

        if !magnitude_request_still_active(&key) {
            return;
        }

        // Extra yields for expensive LODs (LOD3+) and non-current files
        if lod >= 3 {
            yield_to_browser().await;
            if !magnitude_request_still_active(&key) {
                return;
            }
        }
        let is_current = is_current_file(&state, file_idx);
        if !is_current {
            for _ in 0..3 {
                yield_to_browser().await;
                if !magnitude_request_still_active(&key) {
                    return;
                }
            }
        }

        let file = state.library.files().with_untracked(|files| {
            files
                .get(file_idx)
                .map(|f| (DcTarget::of(f), f.audio.clone()))
        });
        let Some((dc_target, audio)) = file else {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };

        // Compute STFT columns for this tile using channel-aware samples
        let cv = state.viewmode.channel_view().get_untracked();
        let Some(dc) = display_dc::offset(dc_target, audio.source.as_ref(), cv).await else {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };
        let col_start = tile_idx * TILE_COLS;

        // Display resampling keeps every m-th sample, so the STFT below steps
        // by hop / m on the resampled audio and still makes TILE_COLS columns
        // at the same times. (With the full hop it made 1/m of them, drawn as
        // a thin strip at the start of each tile.)
        let decim_target = state.display.decimate_effective().get_untracked();
        let decim_m = if decim_target > 0 && decim_target < audio.sample_rate {
            (audio.sample_rate as f64 / decim_target as f64)
                .round()
                .max(1.0) as usize
        } else {
            1
        };

        // A pitch shift and HET's comb give other output near the ends of a
        // piece than inside it, so with those in XForm more is read before and
        // after the tile and cut off again.
        let transform = state
            .display
            .transform()
            .get_untracked()
            .then(|| display_transform_params(state, audio.sample_rate));
        let needs_padding = transform.as_ref().is_some_and(|p| p.needs_audio_after());

        // "Dual FFT" averages each cell over the columns around it, so it
        // also reads columns before and after the tile (see
        // `two_size_margin_cols`). `two_pre_cols` is where the tile's own
        // columns start. The short size follows the level's hop before
        // resampling, so the picture keeps its character; the margin follows
        // the hop the columns are computed at, which is what the column span
        // is counted in.
        let coarse = config_hop > BASELINE_HOP;
        let compute_hop = if coarse { BASELINE_HOP } else { config_hop };
        // Hops in resampled samples. At the deepest zooms the hop is already
        // shorter than m samples, so a resampled tile there has fewer columns.
        let tile_dec_hop = (config_hop / decim_m).max(1);
        let baseline_dec_hop = (BASELINE_HOP / decim_m).max(1);
        let two_hop = (compute_hop / decim_m).max(1);
        let step = two_hop * decim_m;
        let two_short = short_size_for_hop(compute_hop);
        let (two_pre_cols, two_post_cols) = if two_size {
            // "Smooth" also reads the columns its means are taken over.
            let blur_cols = if blur_smear {
                crate::dsp::smear_blur::half_cols(two_hop)
            } else {
                0
            };
            let margin =
                two_size_margin_cols(two_short, two_hop, step, needs_padding, blur_cols);
            (margin.min(col_start * config_hop / step), margin)
        } else {
            (0, 0)
        };

        // Plain FFT: the frames each column joins. Coarse levels join the
        // frames of the baseline hop's columns; a window no longer than the hop
        // the frames are computed for takes several frames per hop of it
        // (`fft::ColumnFrames`).
        let frames = if coarse {
            ColumnFrames::pooled(
                fft_mode.fft_for_lod(LOD_BASELINE),
                baseline_dec_hop,
                config_hop / BASELINE_HOP,
            )
        } else {
            ColumnFrames::new(actual_fft, tile_dec_hop)
        };

        // The display samples this tile needs (the FFT window is m times
        // longer in original samples when resampling). They are the
        // recording delayed by `lead`, so each window is centred on its
        // column, or on its step of the column (see `fft::DelayedRead` and
        // `fft::ColumnFrames`). The lead follows the window and the step the
        // frames are computed at.
        let sample_start = col_start * config_hop - two_pre_cols * step;
        let sample_len =
            TILE_COLS * config_hop + actual_fft * decim_m + (two_pre_cols + two_post_cols) * step;
        // The delayed recording is cut where its last whole frame is in the
        // last display column, the one that holds the recording's last
        // sample, so the picture reaches the end. A last column with fewer
        // frames than the others joins the frames there are.
        let (lead, end) = if two_size {
            let window = crate::dsp::two_size::LONG;
            let compute_dec_hop = if coarse {
                baseline_dec_hop
            } else {
                tile_dec_hop
            };
            (
                centre_lead_resampled(window, compute_dec_hop, decim_m),
                display_frames_len_resampled(total_samples, window, compute_dec_hop, decim_m),
            )
        } else {
            (
                frames.lead(decim_m),
                frames.frames_len(total_samples, decim_m),
            )
        };
        // Pad by XFORM_TILE_PAD so the shifter has settled before the
        // tile's actual samples begin. The read starts on a multiple of 256
        // recording samples (zeros before the recording count), which puts
        // the pitch shifter's grains at the same samples in every tile.
        let xform_pad = if needs_padding { XFORM_TILE_PAD } else { 0 };
        let post_pad = if needs_padding {
            crate::audio::chunk_params::FILTER_WARMUP
        } else {
            0
        };
        let align = if needs_padding { 256 } else { 1 };
        let plan = DelayedRead::new(
            sample_start,
            sample_len,
            lead,
            total_samples,
            end,
            xform_pad,
            post_pad,
            align,
        );
        let (read_start, read_len) = plan.source_range();

        let read =
            streaming_source::read_views_ready(audio.source.as_ref(), &[cv], read_start, read_len)
                .await;

        if !magnitude_request_still_active(&key) {
            return;
        }

        let Some(mut raw_samples) = read.into_first() else {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };
        // One tile is computed at a time, in slices (`tile_work`).
        let mut turn = tile_work::take_turn(key, quick).await;
        if !tile_still_wanted(&key, gen) {
            return;
        }
        // The offset comes off what was read, before the zeros around it.
        display_dc::subtract_dc(&mut raw_samples, dc);
        let buffer = plan.assemble(&raw_samples);

        // Apply DSP transform (heterodyne, pitch shift, etc.) when display_transform is active
        let samples = match &transform {
            Some(params) => plan.extract(&crate::audio::streaming_playback::apply_dsp_mode(
                &buffer,
                audio.sample_rate,
                params,
                // The buffer of the first tile starts before the recording.
                // Only the position in a cycle matters, and those are powers
                // of two.
                plan.buf_start.rem_euclid(1 << 40) as u64,
                0,
            )),
            None => plan.extract(&buffer),
        };

        // Apply decimation if active; hops shrink by the same factor below.
        let (samples, effective_rate) = if decim_m > 1 {
            let decimated =
                crate::dsp::filters::decimate(&samples, audio.sample_rate, decim_target);
            let rate = crate::dsp::filters::decimated_rate(audio.sample_rate, decim_target);
            (decimated, rate)
        } else {
            (samples, audio.sample_rate)
        };
        // For coarse LODs (hop > baseline), use quality downscaling: compute
        // at baseline resolution (or finer, for a window no longer than the
        // baseline hop) and join each group of columns so a short call stays
        // visible and the background keeps its level. Plain FFT joins all of
        // a column's frames in one group (`fft::ColumnFrames`); "Dual FFT"
        // joins each group of `oversample` columns as they are made, by the
        // rule of `column_pool::pool_columns`.
        let rendered = if !two_size {
            let cols = frames.columns_iter(&samples, effective_rate, 0, TILE_COLS);
            let width = cols.remaining();
            build_tile_sliced(&mut turn, &key, gen, width, column_steps(cols), None).await
        } else if coarse {
            let oversample = config_hop / BASELINE_HOP;
            let mut dense = crate::dsp::smear_blur::SmearColumns::new(
                &samples,
                effective_rate,
                baseline_dec_hop,
                two_short,
                two_pre_cols,
                TILE_COLS * oversample,
                with_smear,
                blur_smear,
            );
            // The smear amounts of a group's columns, added up. A group's
            // smear amount is the mean of its columns'.
            let mut smear_sum: Vec<u32> = Vec::new();
            fn mean_smear(sum: &mut [u32], n: usize, out: &mut Vec<u8>) {
                out.clear();
                out.extend(sum.iter().map(|&s| (s / n.max(1) as u32) as u8));
                sum.fill(0);
            }
            let width = dense.remaining().div_ceil(oversample);
            let mut acc = None::<oversample_core::dsp::column_pool::PoolAcc>;
            let mut group = (0usize, 0.0f64);
            let step = move |smear: &mut Vec<u8>| match dense.advance() {
                Advance::Column(c) => {
                    if with_smear {
                        smear_sum.resize(c.magnitudes.len(), 0);
                        for (s, &v) in smear_sum.iter_mut().zip(dense.smear()) {
                            *s += v as u32;
                        }
                    }
                    let acc = acc.get_or_insert_with(|| PoolAcc::new(c.magnitudes.len()));
                    if group.0 == 0 {
                        group.1 = c.time_offset;
                    }
                    acc.add(&c.magnitudes);
                    group.0 += 1;
                    if group.0 < oversample {
                        return Advance::Working;
                    }
                    mean_smear(&mut smear_sum, group.0, smear);
                    group.0 = 0;
                    Advance::Column(crate::types::SpectrogramColumn {
                        magnitudes: acc.finish(),
                        time_offset: group.1,
                    })
                }
                Advance::Working => Advance::Working,
                Advance::Done => match acc.as_mut() {
                    // A shorter last group (the end of the recording).
                    Some(acc) if group.0 > 0 => {
                        mean_smear(&mut smear_sum, group.0, smear);
                        group.0 = 0;
                        Advance::Column(crate::types::SpectrogramColumn {
                            magnitudes: acc.finish(),
                            time_offset: group.1,
                        })
                    }
                    _ => Advance::Done,
                },
            };
            build_tile_sliced(&mut turn, &key, gen, width, step, None).await
        } else {
            let mut cols = crate::dsp::smear_blur::SmearColumns::new(
                &samples,
                effective_rate,
                tile_dec_hop,
                two_short,
                two_pre_cols,
                TILE_COLS,
                with_smear,
                blur_smear,
            );
            let width = cols.remaining();
            let step = move |smear: &mut Vec<u8>| {
                let step = cols.advance();
                if with_smear && matches!(step, Advance::Column(_)) {
                    smear.clear();
                    smear.extend_from_slice(cols.smear());
                }
                step
            };
            build_tile_sliced(&mut turn, &key, gen, width, step, None).await
        };
        drop(turn);
        let Some(rendered) = rendered else {
            // No longer wanted: cancelled, or the cache was cleared.
            return;
        };
        IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));

        if rendered.width == 0 {
            // Still bump the signal so the render effect re-evaluates
            // (e.g. to schedule tiles at clamped positions after fast scrolling)
            state
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
            return;
        }

        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if quick {
                c.insert_quick(key, rendered);
            } else {
                c.insert(file_idx, lod, tile_idx, rendered);
            }
        });
        notify_tile_ready(state, &key);
    });
}

// ── Baseline-LOD scheduling (from in-memory columns / spectral store) ───────

/// Schedule generation of a baseline-LOD tile from in-memory spectrogram columns.
/// Used during initial file loading when LoadedFile.spectrogram.columns is available.
pub fn schedule_tile(state: AppState, file: LoadedFile, file_idx: usize, tile_idx: usize) {
    if hand_two_size_tile_to_lod_path(state, file_idx, tile_idx) {
        return;
    }
    let expected_fft = active_baseline_fft(state);
    if spectrogram_fft_size(&file.spectrogram) != Some(expected_fft) {
        schedule_tile_on_demand(state, file_idx, tile_idx);
        return;
    }

    let key = TileKey {
        file_idx,
        lod: LOD_BASELINE,
        tile_idx,
    };
    if CACHE.with(|c| c.borrow().contains_key(&key)) {
        return;
    }
    if IN_FLIGHT.with(|s| has_active_in_flight(&mut s.borrow_mut(), &key)) {
        return;
    }
    IN_FLIGHT.with(|s| s.borrow_mut().insert(key, js_sys::Date::now()));

    let gen = CACHE_GENERATION.with(|g| *g.borrow());

    spawn_local(async move {
        yield_to_browser().await;

        if !magnitude_request_still_active(&key) {
            return;
        }

        let is_current = is_current_file(&state, file_idx);
        if !is_current {
            for _ in 0..3 {
                yield_to_browser().await;
                if !magnitude_request_still_active(&key) {
                    return;
                }
            }
        }

        let still_loaded = state.library.files().with_untracked(|files| {
            files
                .get(file_idx)
                .map(|f| f.name == file.name)
                .unwrap_or(false)
        });
        if !still_loaded {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }

        let col_start = tile_idx * TILE_COLS;
        let col_end = (col_start + TILE_COLS).min(file.spectrogram.columns.len());
        if col_start >= col_end {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }

        // One tile is made at a time, in slices (`tile_work`).
        let mut turn = tile_work::take_turn(key, false).await;
        let columns = file.spectrogram.columns.clone();
        let rendered = build_tile_sliced(
            &mut turn,
            &key,
            gen,
            col_end - col_start,
            column_steps(columns[col_start..col_end].iter().cloned()),
            None,
        )
        .await;
        drop(turn);
        let Some(rendered) = rendered else {
            // No longer wanted: cancelled, or the cache was cleared.
            state
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
            return;
        };

        CACHE.with(|c| {
            c.borrow_mut()
                .insert(file_idx, LOD_BASELINE, tile_idx, rendered)
        });
        IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
        notify_tile_ready(state, &key);
    });
}

/// Schedule generation of all baseline-LOD tiles for a file (called after file load).
pub fn schedule_all_tiles(state: AppState, file: LoadedFile, file_idx: usize) {
    let total_cols = if file.spectrogram.total_columns > 0 {
        file.spectrogram.total_columns
    } else {
        file.spectrogram.columns.len()
    };
    if total_cols == 0 {
        return;
    }
    let n_tiles = total_cols.div_ceil(TILE_COLS);

    let tile_order = visible_tile_focus_for_file(
        &state,
        file_idx,
        total_cols,
        file.spectrogram.time_resolution,
    )
    .map(|(_, _, center_tile)| full_tile_order(n_tiles, center_tile))
    .unwrap_or_else(|| (0..n_tiles).collect());

    for tile_idx in tile_order {
        schedule_tile(state, file.clone(), file_idx, tile_idx);
    }
}

/// Render a baseline-LOD tile synchronously from the spectral column store.
/// With FFT size "Dual FFT" these are plain 2048 columns; the one caller (recording
/// finalize) clears them and schedules the tiles again when it is done.
pub fn render_tile_from_store_sync(file_idx: usize, tile_idx: usize, expected_fft: usize) -> bool {
    use crate::canvas::spectral_store;

    let key = TileKey {
        file_idx,
        lod: LOD_BASELINE,
        tile_idx,
    };
    if CACHE.with(|c| c.borrow().contains_key(&key)) {
        return true;
    }
    if !spectral_store::fft_matches(file_idx, expected_fft) {
        return false;
    }

    let col_start = tile_idx * TILE_COLS;
    let col_end = col_start + TILE_COLS;

    let rendered = spectral_store::with_columns(file_idx, col_start, col_end, |cols, _max_mag| {
        spectrogram_renderer::pre_render_columns(cols)
    });

    if let Some(rendered) = rendered {
        CACHE.with(|c| {
            c.borrow_mut()
                .insert(file_idx, LOD_BASELINE, tile_idx, rendered)
        });
        true
    } else {
        false
    }
}

/// Render a partial (live) baseline-LOD tile from the spectral store.
pub fn render_live_tile_sync(
    file_idx: usize,
    tile_idx: usize,
    col_start: usize,
    available_cols: usize,
    expected_fft: usize,
) -> bool {
    use crate::canvas::spectral_store;

    if !spectral_store::fft_matches(file_idx, expected_fft) {
        return false;
    }

    let col_end = col_start + available_cols;
    let rendered = spectral_store::with_columns(file_idx, col_start, col_end, |cols, _max_mag| {
        let partial = spectrogram_renderer::pre_render_columns(cols);

        if partial.width == 0 || partial.height == 0 {
            return partial;
        }

        if available_cols >= TILE_COLS {
            return partial;
        }

        let full_width = TILE_COLS as u32;
        let height = partial.height;

        if !partial.db_data.is_empty() {
            let mut full_db = vec![f32::NEG_INFINITY; (full_width * height) as usize];
            for y in 0..height {
                let src_start = (y * partial.width) as usize;
                let src_end = src_start + partial.width as usize;
                let dst_start = (y * full_width) as usize;
                let dst_end = dst_start + partial.width as usize;
                if src_end <= partial.db_data.len() {
                    full_db[dst_start..dst_end]
                        .copy_from_slice(&partial.db_data[src_start..src_end]);
                }
            }
            PreRendered {
                width: full_width,
                height,
                pixels: Vec::new(),
                db_data: full_db,
                flow_shifts: Vec::new(),
                smear: Vec::new(),
            }
        } else {
            let mut full_pixels = vec![0u8; (full_width * height * 4) as usize];
            for y in 0..height {
                let src_start = (y * partial.width * 4) as usize;
                let src_end = src_start + (partial.width * 4) as usize;
                let dst_start = (y * full_width * 4) as usize;
                let dst_end = dst_start + (partial.width * 4) as usize;
                if src_end <= partial.pixels.len() {
                    full_pixels[dst_start..dst_end]
                        .copy_from_slice(&partial.pixels[src_start..src_end]);
                }
            }
            PreRendered {
                width: full_width,
                height,
                pixels: full_pixels,
                db_data: Vec::new(),
                flow_shifts: Vec::new(),
                smear: Vec::new(),
            }
        }
    });

    if let Some(rendered) = rendered {
        CACHE.with(|c| {
            c.borrow_mut()
                .insert(file_idx, LOD_BASELINE, tile_idx, rendered)
        });
        true
    } else {
        false
    }
}

/// Schedule baseline-LOD tile generation from the spectral column store.
pub fn schedule_tile_from_store(state: AppState, file_idx: usize, tile_idx: usize) {
    use crate::canvas::spectral_store;

    if hand_two_size_tile_to_lod_path(state, file_idx, tile_idx) {
        return;
    }
    let expected_fft = active_baseline_fft(state);
    if !spectral_store::fft_matches(file_idx, expected_fft) {
        schedule_tile_on_demand(state, file_idx, tile_idx);
        return;
    }

    let key = TileKey {
        file_idx,
        lod: LOD_BASELINE,
        tile_idx,
    };
    if CACHE.with(|c| c.borrow().contains_key(&key)) {
        return;
    }
    if IN_FLIGHT.with(|s| has_active_in_flight(&mut s.borrow_mut(), &key)) {
        return;
    }
    if at_spawn_limit() {
        return;
    }
    IN_FLIGHT.with(|s| s.borrow_mut().insert(key, js_sys::Date::now()));

    let gen = CACHE_GENERATION.with(|g| *g.borrow());

    spawn_local(async move {
        yield_to_browser().await;

        if !magnitude_request_still_active(&key) {
            return;
        }

        // Defer while audio is playing — playback chunk processing needs
        // uncontested CPU and I/O to avoid gaps
        if state.playback.is_playing().get_untracked() {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }

        let is_current = is_current_file(&state, file_idx);
        if !is_current {
            for _ in 0..3 {
                yield_to_browser().await;
                if !magnitude_request_still_active(&key) {
                    return;
                }
            }
        }

        let still_loaded = state
            .library
            .files()
            .with_untracked(|files| file_idx < files.len());
        if !still_loaded {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }

        let col_start = tile_idx * TILE_COLS;
        let col_end = col_start + TILE_COLS;

        // One tile is made at a time, in slices (`tile_work`). The store
        // must hold every column of the tile, as it did when this was
        // scheduled; a column gone on the way leaves the tile unmade.
        let width =
            spectral_store::with_columns(file_idx, col_start, col_end, |cols, _| cols.len());
        let rendered = match width {
            Some(width) => {
                let mut turn = tile_work::take_turn(key, false).await;
                let mut next = col_start;
                let mut missing = false;
                let step = |_: &mut Vec<u8>| {
                    if next >= col_start + width {
                        return Advance::Done;
                    }
                    let col = spectral_store::with_columns(file_idx, next, next + 1, |cols, _| {
                        cols.first().map(|c| (*c).clone())
                    })
                    .flatten();
                    next += 1;
                    match col {
                        Some(c) => Advance::Column(c),
                        None => {
                            missing = true;
                            Advance::Done
                        }
                    }
                };
                let tile = build_tile_sliced(&mut turn, &key, gen, width, step, None).await;
                match tile {
                    Some(_) if missing => None,
                    Some(t) => Some(t),
                    None => {
                        // No longer wanted: cancelled, or the cache was cleared.
                        state
                            .viewmode
                            .tile_ready_signal()
                            .update(|n| *n = n.wrapping_add(1));
                        return;
                    }
                }
            }
            None => None,
        };

        IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));

        if let Some(rendered) = rendered {
            CACHE.with(|c| {
                c.borrow_mut()
                    .insert(file_idx, LOD_BASELINE, tile_idx, rendered)
            });
            notify_tile_ready(state, &key);
        } else {
            // Bump the signal so the render effect retries when the store
            // had no data.
            state
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
        }
    });
}

/// Schedule visible baseline-LOD tiles from the spectral store.
pub fn schedule_visible_tiles_from_store(state: AppState, file_idx: usize, total_cols: usize) {
    if total_cols == 0 {
        return;
    }
    let n_tiles = total_cols.div_ceil(TILE_COLS);

    let time_res = state.library.files().with_untracked(|files| {
        files
            .get(file_idx)
            .map(|f| f.spectrogram.time_resolution)
            .unwrap_or(0.01)
    });
    let center_tile = visible_tile_focus_for_file(&state, file_idx, total_cols, time_res)
        .map(|(_, _, center_tile)| center_tile)
        .unwrap_or(0);

    let max_schedule = 20.min(n_tiles);
    let mut scheduled = 0;
    let mut dist = 0usize;
    while scheduled < max_schedule {
        let tiles: Vec<usize> = if dist == 0 {
            vec![center_tile]
        } else {
            let mut v = Vec::new();
            if let Some(l) = center_tile.checked_sub(dist) {
                if l < n_tiles {
                    v.push(l);
                }
            }
            if center_tile + dist < n_tiles {
                v.push(center_tile + dist);
            }
            v
        };
        if tiles.is_empty() {
            break;
        }
        for t in tiles {
            schedule_tile_from_store(state, file_idx, t);
            scheduled += 1;
        }
        dist += 1;
    }
}

/// Pre-fetch tiles around a target time position and from the start of the file.
///
/// Schedules tiles covering `ahead_secs` seconds ahead of `center_time`, plus
/// `initial_secs` from the start, at the ideal LOD for the current zoom level.
///
/// The existing `IN_FLIGHT` sets prevent duplicate work with viewport scheduling.
pub fn schedule_prefetch_tiles(
    state: AppState,
    file_idx: usize,
    total_samples: usize,
    sample_rate: u32,
    center_time: f64,
    ahead_secs: f64,
    initial_secs: f64,
    zoom: f64,
    flow_algo: Option<FlowAlgo>,
    line_on: bool,
    max_prefetch: usize,
) {
    let lod = select_lod(zoom);
    let hop = LOD_CONFIGS[lod as usize].hop_size;
    let max_tiles = tile_count_for_samples(total_samples, lod);
    if max_tiles == 0 {
        return;
    }

    let time_to_tile = |t: f64| -> usize {
        let sample = (t * sample_rate as f64) as usize;
        let col = sample / hop;
        col / TILE_COLS
    };

    let mut tiles: Vec<usize> = Vec::with_capacity(max_prefetch + 10);

    // Region 1: ahead of center_time
    let center_tile = time_to_tile(center_time);
    let ahead_end = time_to_tile(center_time + ahead_secs).min(max_tiles.saturating_sub(1));
    for t in center_tile..=ahead_end {
        if tiles.len() >= max_prefetch {
            break;
        }
        tiles.push(t);
    }

    // Region 2: first initial_secs from file start
    let initial_end = time_to_tile(initial_secs).min(max_tiles.saturating_sub(1));
    for t in 0..=initial_end {
        if tiles.len() >= max_prefetch {
            break;
        }
        if !tiles.contains(&t) {
            tiles.push(t);
        }
    }

    for t in tiles {
        // Magnitude tiles (base layer / fallback), leaving room in the task
        // limit for the tiles in view (see `PRELOAD_MAX_IN_FLIGHT`).
        if magnitude_in_flight() < PRELOAD_MAX_IN_FLIGHT {
            schedule_next_picture(state, TileKey::new(file_idx, lod, t));
        }

        if let Some(algo) = flow_algo {
            schedule_flow_tile(state, file_idx, lod, t, algo);
        }

        if line_on && lod > 1 {
            crate::canvas::reassign_line::schedule_line_tile(state, file_idx, lod, t);
        }
    }
}

/// Schedule baseline-LOD on-demand tile computation from audio samples.
pub fn schedule_tile_on_demand(state: AppState, file_idx: usize, tile_idx: usize) {
    use crate::canvas::spectral_store;

    // Auto tiles don't fill the spectral store; it keeps plain columns from
    // loading for the readers that use it.
    if hand_two_size_tile_to_lod_path(state, file_idx, tile_idx) {
        return;
    }

    let key = TileKey {
        file_idx,
        lod: LOD_BASELINE,
        tile_idx,
    };
    if CACHE.with(|c| c.borrow().contains_key(&key)) {
        return;
    }
    if IN_FLIGHT.with(|s| has_active_in_flight(&mut s.borrow_mut(), &key)) {
        return;
    }
    if at_spawn_limit() {
        return;
    }

    // Bounds check: reject tiles past the audio data
    let total_samples = state.library.files().with_untracked(|files| {
        files
            .get(file_idx)
            .map(|f| f.audio.source.total_samples() as usize)
            .unwrap_or(0)
    });
    let max_tiles = tile_count_for_samples(total_samples, LOD_BASELINE);
    if tile_idx >= max_tiles {
        return;
    }

    IN_FLIGHT.with(|s| s.borrow_mut().insert(key, js_sys::Date::now()));

    let gen = CACHE_GENERATION.with(|g| *g.borrow());

    spawn_local(async move {
        yield_to_browser().await;

        if !magnitude_request_still_active(&key) {
            return;
        }

        // Defer while audio is playing — playback needs uncontested I/O and CPU
        if state.playback.is_playing().get_untracked() {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }

        let is_current = is_current_file(&state, file_idx);
        if !is_current {
            for _ in 0..3 {
                yield_to_browser().await;
                if !magnitude_request_still_active(&key) {
                    return;
                }
            }
        }

        let file = state.library.files().with_untracked(|files| {
            files
                .get(file_idx)
                .map(|f| (DcTarget::of(f), f.audio.clone()))
        });
        let Some((dc_target, audio)) = file else {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };

        let cv = state.viewmode.channel_view().get_untracked();
        let Some(dc) = display_dc::offset(dc_target, audio.source.as_ref(), cv).await else {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };
        let col_start = tile_idx * TILE_COLS;
        let hop_size = BASELINE_HOP;
        let fft_size = state
            .spect
            .fft_mode()
            .get_untracked()
            .fft_for_lod(LOD_BASELINE);

        // Read only the sample region needed for this tile, delayed so each
        // window is centred on its column, or its step of the column (see
        // `fft::DelayedRead` and `fft::ColumnFrames`), up to the last display
        // column.
        let frames = ColumnFrames::new(fft_size, hop_size);
        let sample_start = col_start * hop_size;
        let sample_len = TILE_COLS * hop_size + fft_size;
        let plan = DelayedRead::new(
            sample_start,
            sample_len,
            frames.lead(1),
            total_samples,
            frames.frames_len(total_samples, 1),
            0,
            0,
            1,
        );
        let (read_start, read_len) = plan.source_range();

        let read =
            streaming_source::read_views_ready(audio.source.as_ref(), &[cv], read_start, read_len)
                .await;

        if !magnitude_request_still_active(&key) {
            return;
        }

        let Some(mut raw) = read.into_first() else {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };
        // The spectral store keeps these columns for other display reads
        // (store tiles, Chromagram, the display's loudest point), so they
        // too are without the offset.
        display_dc::subtract_dc(&mut raw, dc);
        let samples = plan.extract(&plan.assemble(&raw));
        // One tile is computed at a time, in slices (`tile_work`).
        let mut turn = tile_work::take_turn(key, false).await;
        let it = frames.columns_iter(&samples, audio.sample_rate, 0, TILE_COLS);
        let width = it.remaining();
        let mut cols = Vec::with_capacity(width);
        let rendered = build_tile_sliced(
            &mut turn,
            &key,
            gen,
            width,
            column_steps(it),
            Some(&mut cols),
        )
        .await;
        drop(turn);
        let Some(rendered) = rendered else {
            // No longer wanted: cancelled, or the cache was cleared.
            return;
        };
        if cols.is_empty() {
            IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            // Bump signal so render effect retries (e.g. after fast scroll clamping)
            state
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
            return;
        }

        spectral_store::insert_columns(file_idx, col_start, &cols);

        CACHE.with(|c| {
            c.borrow_mut()
                .insert(file_idx, LOD_BASELINE, tile_idx, rendered)
        });
        IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
        notify_tile_ready(state, &key);
    });
}

// ── Flow tile cache ─────────────────────────────────────────────────────────

pub fn get_flow_tile(file_idx: usize, lod: u8, tile_idx: usize) -> Option<()> {
    flow_ctx().get(file_idx, lod, tile_idx)
}

pub fn borrow_flow_tile<R>(
    file_idx: usize,
    lod: u8,
    tile_idx: usize,
    f: impl FnOnce(&Tile) -> R,
) -> Option<R> {
    flow_ctx().borrow_tile(file_idx, lod, tile_idx, f)
}

pub fn clear_flow_cache() {
    flow_ctx().clear_all();
}

pub fn clear_flow_file(file_idx: usize) {
    flow_ctx().clear_file(file_idx);
}

/// Schedule a flow tile for background generation at any LOD.
///
/// All algorithms (Optical, Centroid, Gradient, PhaseCoherence, Phase) compute
/// from raw audio using the user's FFT size and the LOD's hop size, so FFT
/// changes and LOD selection both work correctly. With an FFT no longer than
/// the hop, Optical, Centroid and Gradient join several windows per column
/// as the spectrogram does (`fft::ColumnFrames`); Phase and Phase coherence
/// compare the phase of single frames, so they keep one window per column,
/// which gives the outer part of the column little or no weight.
pub fn schedule_flow_tile(
    state: AppState,
    file_idx: usize,
    lod: u8,
    tile_idx: usize,
    algo: FlowAlgo,
) {
    let key = TileKey {
        file_idx,
        lod,
        tile_idx,
    };
    if FLOW_CACHE.with(|c| c.borrow().contains_key(&key)) {
        return;
    }
    if FLOW_IN_FLIGHT.with(|s| has_active_in_flight(&mut s.borrow_mut(), &key)) {
        return;
    }
    if at_spawn_limit() {
        return;
    }

    let total_samples = state.library.files().with_untracked(|files| {
        files
            .get(file_idx)
            .map(|f| f.audio.source.total_samples() as usize)
            .unwrap_or(0)
    });
    let max_tiles = tile_count_for_samples(total_samples, lod);
    if tile_idx >= max_tiles {
        return;
    }

    FLOW_IN_FLIGHT.with(|s| s.borrow_mut().insert(key, js_sys::Date::now()));

    let gen = FLOW_CACHE_GENERATION.with(|g| *g.borrow());

    let config_hop = LOD_CONFIGS[lod as usize].hop_size;
    let fft_mode = state.spect.fft_mode().get_untracked();
    let actual_fft = fft_mode.fft_for_lod(lod);
    let two_size = fft_mode.is_two_size();

    spawn_local(async move {
        yield_to_browser().await;

        if !flow_request_still_active(&key) {
            return;
        }

        // Extra yields for expensive LODs (LOD3+) and non-current files
        if lod >= 3 {
            yield_to_browser().await;
            if !flow_request_still_active(&key) {
                return;
            }
        }
        let is_current = is_current_file(&state, file_idx);
        if !is_current {
            for _ in 0..3 {
                yield_to_browser().await;
                if !flow_request_still_active(&key) {
                    return;
                }
            }
        }

        let file = state.library.files().with_untracked(|files| {
            files
                .get(file_idx)
                .map(|f| (DcTarget::of(f), f.audio.clone()))
        });
        let Some((dc_target, audio)) = file else {
            FLOW_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };

        let cv = state.viewmode.channel_view().get_untracked();
        let Some(dc) = display_dc::offset(dc_target, audio.source.as_ref(), cv).await else {
            FLOW_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };
        let col_start = tile_idx * TILE_COLS;

        let rendered = match algo {
            FlowAlgo::Phase | FlowAlgo::PhaseCoherence => {
                use crate::dsp::phase_tiles;

                let sample_start = col_start * config_hop;
                let extra = if algo == FlowAlgo::PhaseCoherence {
                    TILE_COLS + 1
                } else {
                    TILE_COLS
                };
                let sample_len = extra * config_hop + actual_fft;
                // Each window centred on its column. Phase coherence makes
                // column `c` from frames `c` and `c + 1` of what it is given,
                // so it is given samples one hop earlier: its column `c` is
                // then display column `c` and the one before, as in the
                // other Flow methods.
                let earlier = if algo == FlowAlgo::PhaseCoherence {
                    config_hop
                } else {
                    0
                };
                let lead = centre_lead(actual_fft, config_hop) + earlier as isize;
                // Up to the last display column (one hop more for phase
                // coherence, which reads one frame past its column).
                let end = display_frames_len(total_samples, actual_fft, config_hop) + earlier;

                let read = read_delayed(
                    audio.source.as_ref(),
                    cv,
                    dc,
                    sample_start,
                    sample_len,
                    lead,
                    end,
                )
                .await;

                if !flow_request_still_active(&key) {
                    return;
                }

                // Reads stop at the end of the file, so a tile starting past it reads empty.
                let Some(ch_samples) = read.filter(|v| !v.is_empty()) else {
                    FLOW_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
                    return;
                };
                let samples = &ch_samples[..];

                yield_to_browser().await;

                if !flow_request_still_active(&key) {
                    return;
                }

                if algo == FlowAlgo::Phase {
                    phase_tiles::compute_tile_phase_angle_data(
                        samples, TILE_COLS, actual_fft, config_hop,
                    )
                } else {
                    phase_tiles::compute_tile_phase_data(samples, TILE_COLS, actual_fft, config_hop)
                }
            }
            // "Dual FFT" for the algorithms that use magnitudes only. The
            // column before the tile (for the shift at its first column) and
            // the tile's own columns come from one `compute_two_size_columns`
            // call over a slice read with `two_size::read_range`, so they
            // match the columns of the neighbouring tiles.
            FlowAlgo::Optical | FlowAlgo::Centroid | FlowAlgo::Gradient if two_size => {
                use crate::dsp::two_size::{
                    compute_two_size_columns, read_range, short_size_for_hop,
                };

                let short = short_size_for_hop(config_hop);
                let extra_cols = usize::from(tile_idx > 0);
                let count = TILE_COLS + extra_cols;
                let (start, len, pre) =
                    read_range(col_start - extra_cols, count, config_hop, short);

                // Delayed so each window is centred on its column.
                let read = read_delayed(
                    audio.source.as_ref(),
                    cv,
                    dc,
                    start,
                    len,
                    centre_lead(crate::dsp::two_size::LONG, config_hop),
                    display_frames_len(total_samples, crate::dsp::two_size::LONG, config_hop),
                )
                .await;

                if !flow_request_still_active(&key) {
                    return;
                }

                let Some(region_samples) = read else {
                    FLOW_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
                    return;
                };

                yield_to_browser().await;

                if !flow_request_still_active(&key) {
                    return;
                }

                let cols = compute_two_size_columns(
                    &region_samples,
                    audio.sample_rate,
                    config_hop,
                    short,
                    pre,
                    count,
                );
                let (prev_col, cols) = match cols.split_first() {
                    Some((first, rest)) if extra_cols > 0 => {
                        (Some(first.magnitudes.as_slice()), rest)
                    }
                    _ => (None, cols.as_slice()),
                };
                if cols.is_empty() {
                    FLOW_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
                    return;
                }

                spectrogram_renderer::pre_render_flow_columns(cols, prev_col, algo)
            }
            FlowAlgo::Optical | FlowAlgo::Centroid | FlowAlgo::Gradient => {
                // Read the sample region needed (including one previous column for flow diff)
                let extra_cols = if tile_idx > 0 { 1 } else { 0 };
                let region_col_start = col_start.saturating_sub(extra_cols);
                let region_sample_start = region_col_start * config_hop;
                let region_cols = TILE_COLS + extra_cols;
                let region_sample_len = region_cols * config_hop + actual_fft;
                // Several frames per column when the window is no longer than
                // the hop, as the spectrogram's tiles make them.
                let frames = ColumnFrames::new(actual_fft, config_hop);

                // Delayed so each window is centred on its column, or its
                // step of the column.
                let read = read_delayed(
                    audio.source.as_ref(),
                    cv,
                    dc,
                    region_sample_start,
                    region_sample_len,
                    frames.lead(1),
                    frames.frames_len(total_samples, 1),
                )
                .await;

                if !flow_request_still_active(&key) {
                    return;
                }

                let Some(region_samples) = read else {
                    FLOW_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
                    return;
                };

                yield_to_browser().await;

                if !flow_request_still_active(&key) {
                    return;
                }

                // The column before the tile (for the shift at its first
                // column) and the tile's own columns.
                let cols = frames.columns(&region_samples, audio.sample_rate, 0, region_cols);
                let (prev_col, cols) = match cols.split_first() {
                    Some((first, rest)) if extra_cols > 0 => {
                        (Some(first.magnitudes.as_slice()), rest)
                    }
                    _ => (None, cols.as_slice()),
                };
                if cols.is_empty() {
                    FLOW_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
                    return;
                }

                spectrogram_renderer::pre_render_flow_columns(cols, prev_col, algo)
            }
        };

        let current_gen = FLOW_CACHE_GENERATION.with(|g| *g.borrow());
        if current_gen != gen {
            FLOW_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            state
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
            return;
        }

        FLOW_CACHE.with(|c| c.borrow_mut().insert(file_idx, lod, tile_idx, rendered));
        FLOW_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
        state
            .viewmode
            .tile_ready_signal()
            .update(|n| *n = n.wrapping_add(1));
    });
}

// ── Chromagram tile cache (baseline-LOD only) ───────────────────────────────

pub fn get_chroma_tile(file_idx: usize, tile_idx: usize) -> Option<()> {
    CHROMA_CACHE.with(|c| c.borrow().get(file_idx, tile_idx).map(|_| ()))
}

pub fn borrow_chroma_tile<R>(
    file_idx: usize,
    tile_idx: usize,
    f: impl FnOnce(&Tile) -> R,
) -> Option<R> {
    CHROMA_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        let key = ChromaKey { file_idx, tile_idx };
        if cache.contains_key(&key) {
            cache.touch(key);
            drop(cache);
            CHROMA_CACHE.with(|c| c.borrow().get_keyed(&key).map(f))
        } else {
            None
        }
    })
}

pub fn clear_chroma_cache() {
    CHROMA_CACHE.with(|c| c.borrow_mut().clear_all());
    CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().clear());
    CHROMA_GLOBAL_MAX.with(|m| m.borrow_mut().clear());
}

/// Clear rendered chroma tiles for a single file while preserving the
/// running global-max cache. Used by the resonator chroma path when a
/// freshly-computed tile raises the global max enough that previously
/// rendered (over-bright) tiles need to be redone with the new max.
/// In-flight requests are left alone — they'll overwrite when they finish
/// and any still-stale tiles will be caught by the next growth event.
fn clear_chroma_tiles_for_file_keep_max(file_idx: usize) {
    CHROMA_CACHE.with(|c| c.borrow_mut().clear_keys(|k| k.file_idx == file_idx));
}

/// Schedule a chromagram tile for background generation (baseline LOD).
///
/// The compute source is selected by `state.chroma.source()`:
/// - [`ChromaSource::Fft`] re-bins linear STFT magnitudes into notes,
///   reusing cached STFT columns from `spectral_store` when available.
/// - [`ChromaSource::Resonators`] (default) builds a constant-Q resonator
///   bank with one resonator per note and reads its magnitudes directly,
///   giving uniform pitch selectivity from sub-bass to ultrasound.
pub fn schedule_chroma_tile(state: AppState, file_idx: usize, tile_idx: usize) {
    use crate::state::ChromaSource;

    let key = ChromaKey { file_idx, tile_idx };
    if CHROMA_CACHE.with(|c| c.borrow().contains_key(&key)) {
        return;
    }
    if CHROMA_IN_FLIGHT.with(|s| has_active_in_flight(&mut s.borrow_mut(), &key)) {
        return;
    }
    if at_spawn_limit() {
        return;
    }
    CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().insert(key, js_sys::Date::now()));

    match state.chroma.source().get_untracked() {
        ChromaSource::Fft => schedule_chroma_tile_fft(state, file_idx, tile_idx, key),
        ChromaSource::Resonators => schedule_chroma_tile_resonator(state, file_idx, tile_idx, key),
    }
}

/// FFT-sourced chromagram tile: re-bins linear STFT magnitudes into notes.
/// Reuses `spectral_store` columns when present, falls back to file-embedded
/// columns, then to on-demand STFT computation from audio samples.
fn schedule_chroma_tile_fft(state: AppState, file_idx: usize, tile_idx: usize, key: ChromaKey) {
    use crate::canvas::spectral_store;
    use crate::dsp::chromagram;

    spawn_local(async move {
        yield_to_browser().await;

        let is_current = is_current_file(&state, file_idx);
        if !is_current {
            for _ in 0..3 {
                yield_to_browser().await;
            }
        }

        let still_loaded = state
            .library
            .files()
            .with_untracked(|files| file_idx < files.len());
        if !still_loaded {
            CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }

        let col_start = tile_idx * TILE_COLS;

        let freq_res = state
            .library
            .files()
            .with_untracked(|files| files.get(file_idx).map(|f| f.spectrogram.freq_resolution))
            .unwrap_or(1.0);

        let (min_octave, num_octaves) = state.chroma.range().get_untracked().octave_params();
        let gain_db = state.chroma.gain().get_untracked();
        let adapt = state.chroma.adapt().get_untracked();
        let floor_db = state.chroma.floor_db().get_untracked();

        // Try spectral_store first, then file columns, then compute on-demand from audio
        // This path needs OWNED columns (used later, outside the store borrow),
        // so clone here — unlike the immediate-use tile renders above.
        let cols_from_store =
            spectral_store::with_columns(file_idx, col_start, col_start + TILE_COLS, |cols, _| {
                cols.iter()
                    .map(|&c| c.clone())
                    .collect::<Vec<crate::types::SpectrogramColumn>>()
            });
        let cols_from_file = if cols_from_store.is_some() {
            None
        } else {
            state.library.files().with_untracked(|files| {
                files.get(file_idx).and_then(|f| {
                    if f.spectrogram.columns.is_empty() {
                        return None;
                    }
                    let end = (col_start + TILE_COLS).min(f.spectrogram.columns.len());
                    if col_start >= end {
                        return None;
                    }
                    Some(f.spectrogram.columns[col_start..end].to_vec())
                })
            })
        };

        let stft_cols = if let Some(c) = cols_from_store {
            c
        } else if let Some(c) = cols_from_file {
            c
        } else {
            // On-demand: compute STFT from audio samples (same as schedule_tile_on_demand)
            let file = state.library.files().with_untracked(|files| {
                files
                    .get(file_idx)
                    .map(|f| (DcTarget::of(f), f.audio.clone()))
            });
            let Some((dc_target, audio)) = file else {
                CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
                return;
            };

            let cv = state.viewmode.channel_view().get_untracked();
            let Some(dc) = display_dc::offset(dc_target, audio.source.as_ref(), cv).await else {
                CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
                return;
            };
            let hop_size = BASELINE_HOP;
            let fft_size = active_baseline_fft(state);
            let sample_start = col_start * hop_size;
            let sample_len = TILE_COLS * hop_size + fft_size;
            let frames = ColumnFrames::new(fft_size, hop_size);

            // Made as the spectral store's other columns are
            // (`schedule_tile_on_demand`): delayed so each window is centred
            // on its column, or its step of the column.
            let Some(samples) = read_delayed(
                audio.source.as_ref(),
                cv,
                dc,
                sample_start,
                sample_len,
                frames.lead(1),
                frames.frames_len(audio.source.total_samples() as usize, 1),
            )
            .await
            else {
                CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
                return;
            };
            if state.viewmode.channel_view().get_untracked() != cv {
                // Other channels were chosen during the read, which cleared
                // the cache and the request.
                return;
            }
            let cols = frames.columns(&samples, audio.sample_rate, 0, TILE_COLS);
            if cols.is_empty() {
                CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
                return;
            }

            // Cache in spectral_store for future use
            spectral_store::insert_columns(file_idx, col_start, &cols);
            cols
        };

        // Compute global normalization max (needed for consistent brightness)
        let global_max = CHROMA_GLOBAL_MAX.with(|m| m.borrow().get(&file_idx).copied());
        let (max_class, max_note) = if let Some(gm) = global_max {
            gm
        } else {
            let from_store = spectral_store::compute_chroma_global_max(
                file_idx,
                freq_res,
                min_octave,
                num_octaves,
            );
            let gm = from_store.unwrap_or_else(|| {
                chromagram::compute_chroma_max(&stft_cols, freq_res, min_octave, num_octaves)
            });
            if gm.0 > 0.0 {
                CHROMA_GLOBAL_MAX.with(|m| m.borrow_mut().insert(file_idx, gm));
            }
            gm
        };

        let rendered = chromagram::pre_render_chromagram_columns(
            &stft_cols,
            freq_res,
            max_class,
            max_note,
            min_octave,
            num_octaves,
            gain_db,
            adapt,
            floor_db,
        );

        CHROMA_CACHE.with(|c| c.borrow_mut().insert(file_idx, tile_idx, rendered));
        CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
        state
            .viewmode
            .tile_ready_signal()
            .update(|n| *n = n.wrapping_add(1));
    });
}

/// Resonator-sourced chromagram tile: one constant-Q resonator per note.
///
/// Pre-pads with warm-up samples derived from the lowest in-range note's
/// bandwidth so the EMA has converged by the first emitted column (same
/// pattern as [`schedule_resonator_tile`]). Warm-up is capped at 0.25 s of
/// audio so the deepest octaves don't make every tile prohibitively
/// expensive — they remain usable, just not fully converged.
///
/// The global normalisation max is tracked progressively: each new tile may
/// raise it, and a large jump (≥1.5×) invalidates previously rendered tiles
/// so they get re-normalised to the new ceiling. Convergence is fast because
/// the max only grows.
fn schedule_chroma_tile_resonator(
    state: AppState,
    file_idx: usize,
    tile_idx: usize,
    key: ChromaKey,
) {
    use crate::dsp::chromagram::{
        self, compute_chroma_columns_resonators, compute_chroma_max_from_columns,
        CHROMA_RESONATOR_Q, CHROMA_RESONATOR_TAU_MAX_SECS,
    };
    use crate::dsp::resonators::warmup_samples;

    spawn_local(async move {
        yield_to_browser().await;

        let is_current = is_current_file(&state, file_idx);
        if !is_current {
            for _ in 0..3 {
                yield_to_browser().await;
            }
        }

        let file = state.library.files().with_untracked(|files| {
            files
                .get(file_idx)
                .map(|f| (DcTarget::of(f), f.audio.clone()))
        });
        let Some((dc_target, audio)) = file else {
            CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };

        let (min_octave, num_octaves) = state.chroma.range().get_untracked().octave_params();
        let gain_db = state.chroma.gain().get_untracked();
        let adapt = state.chroma.adapt().get_untracked();
        let floor_db = state.chroma.floor_db().get_untracked();
        let cv = state.viewmode.channel_view().get_untracked();
        let sr = audio.sample_rate;
        let hop_size = BASELINE_HOP;

        // Warm-up: dominated by the slowest resonator in the bank, which is
        // the lowest in-range note — but its bandwidth is floored by the τ
        // cap in `compute_chroma_columns_resonators`, so warm-up follows the
        // floored bandwidth (not the unbounded constant-Q value). This keeps
        // every tile a sane size regardless of how low the range goes.
        let low_note_freq = {
            let midi = ((min_octave + 1) * 12) as f32; // pitch class 0 = C
            440.0_f32 * 2.0_f32.powf((midi - 69.0) / 12.0)
        }
        .max(1.0);
        let bw_floor = 1.0 / (std::f32::consts::TAU * CHROMA_RESONATOR_TAU_MAX_SECS);
        let low_bw = (low_note_freq / CHROMA_RESONATOR_Q).max(bw_floor);
        let warmup = warmup_samples(sr, low_bw);
        let warmup_cols = warmup.div_ceil(hop_size);
        let warmup_samples_aligned = warmup_cols * hop_size;

        let tile_sample_start = tile_idx * TILE_COLS * hop_size;
        let padded_start = tile_sample_start.saturating_sub(warmup_samples_aligned);
        let pre_pad_cols = (tile_sample_start - padded_start) / hop_size;
        let padded_len = (pre_pad_cols + TILE_COLS) * hop_size;

        let Some(dc) = display_dc::offset(dc_target, audio.source.as_ref(), cv).await else {
            CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };
        let read = streaming_source::read_region_ready(
            audio.source.as_ref(),
            cv,
            padded_start as u64,
            padded_len,
        )
        .await;

        let still_loaded = state
            .library
            .files()
            .with_untracked(|files| file_idx < files.len());
        if !still_loaded {
            CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }

        let Some(mut samples) = read else {
            CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };
        if samples.is_empty() {
            CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }
        display_dc::subtract_dc(&mut samples, dc);

        yield_to_browser().await;

        if state.viewmode.channel_view().get_untracked() != cv {
            // Other channels were chosen during the read, which cleared the
            // cache and the request.
            return;
        }

        let chromas = compute_chroma_columns_resonators(
            &samples,
            sr,
            hop_size,
            pre_pad_cols,
            TILE_COLS,
            min_octave,
            num_octaves,
            CHROMA_RESONATOR_Q,
        );

        if chromas.is_empty() {
            CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }

        // Progressive global max: merge this tile's local max into the
        // per-file running max. The tile is always rendered against the
        // most-recent (largest) max so it's never over-bright; if the
        // running max jumped notably, evict earlier (over-bright) tiles
        // so they get redone with the new ceiling.
        let local = compute_chroma_max_from_columns(&chromas, min_octave, num_octaves);
        let prev = CHROMA_GLOBAL_MAX.with(|m| m.borrow().get(&file_idx).copied());
        let merged_class = prev.map(|p| p.0.max(local.0)).unwrap_or(local.0);
        let merged_note = prev.map(|p| p.1.max(local.1)).unwrap_or(local.1);
        let merged = (merged_class, merged_note);

        let grew_significantly = match prev {
            None => merged_class > 0.0,
            Some((pc, pn)) => {
                let pc = pc.max(f32::MIN_POSITIVE);
                let pn = pn.max(f32::MIN_POSITIVE);
                (merged_class / pc) >= 1.5 || (merged_note / pn) >= 1.5
            }
        };

        if merged_class > 0.0 {
            CHROMA_GLOBAL_MAX.with(|m| m.borrow_mut().insert(file_idx, merged));
        }
        if grew_significantly && prev.is_some() {
            clear_chroma_tiles_for_file_keep_max(file_idx);
        }

        let rendered = chromagram::pre_render_chroma_from_columns(
            &chromas,
            merged.0,
            merged.1,
            min_octave,
            num_octaves,
            gain_db,
            adapt,
            floor_db,
        );

        CHROMA_CACHE.with(|c| c.borrow_mut().insert(file_idx, tile_idx, rendered));
        CHROMA_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
        state
            .viewmode
            .tile_ready_signal()
            .update(|n| *n = n.wrapping_add(1));
    });
}

// ── Background preload ───────────────────────────────────────────────────────

struct BgPreloadState {
    file_idx: usize,
    lod: u8,
    center_tile: usize,
    max_tiles: usize,
    /// Farthest tile from `center_tile` to make.
    max_distance: usize,
    next_distance: usize,
    /// True while only quick pictures are made ([`has_quick_tiles`]). The
    /// full tiles are made after all of those.
    quick_pass: bool,
    generation: u32,
    batch_timer: Option<i32>,
}

thread_local! {
    static BG_PRELOAD: RefCell<Option<BgPreloadState>> = const { RefCell::new(None) };
}

thread_local! {
    static PRELOAD_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For tests of the tiles that the view itself asks for: no background
/// preload starts after this call.
pub(crate) fn turn_preload_off() {
    PRELOAD_OFF.with(|p| p.set(true));
}

/// Start (or restart) background preloading of tiles at the given LOD,
/// expanding outward from `center_tile`. Tiles are scheduled in small batches
/// with 50ms delays to avoid blocking the UI. Stops after the tiles that
/// [`PRELOAD_MAX_BYTES`] allows, or at 90% cache capacity.
/// The `generation` counter is checked each step to cancel stale jobs.
pub fn start_background_preload(
    state: AppState,
    file_idx: usize,
    lod: u8,
    center_tile: usize,
    max_tiles: usize,
    view_tiles: f64,
    generation: u32,
) {
    if PRELOAD_OFF.with(|p| p.get()) {
        return;
    }
    let fft_size = state.spect.fft_mode().get_untracked().fft_for_lod(lod);
    let max_distance = preload_max_distance(fft_size, view_tiles);
    // Cancel any existing preload
    BG_PRELOAD.with(|bg| {
        let mut bg = bg.borrow_mut();
        if let Some(old) = bg.as_ref() {
            if let Some(h) = old.batch_timer {
                web_sys::window().unwrap().clear_timeout_with_handle(h);
            }
        }
        *bg = Some(BgPreloadState {
            file_idx,
            lod,
            center_tile,
            max_tiles,
            max_distance,
            next_distance: 0,
            quick_pass: has_quick_tiles(state, lod),
            generation,
            batch_timer: None,
        });
    });

    schedule_preload_batch(state, generation);
}

/// Stop any in-progress background preload.
pub fn stop_background_preload() {
    BG_PRELOAD.with(|bg| {
        let mut bg = bg.borrow_mut();
        if let Some(ref s) = *bg {
            if let Some(h) = s.batch_timer {
                web_sys::window().unwrap().clear_timeout_with_handle(h);
            }
        }
        *bg = None;
    });
}

fn schedule_preload_batch(state: AppState, generation: u32) {
    let cb = Closure::once(move || {
        run_preload_batch(state, generation);
    });
    let h = web_sys::window()
        .unwrap()
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            cb.as_ref().unchecked_ref(),
            50, // 50ms between batches (low priority)
        )
        .unwrap_or(0);
    cb.forget();

    BG_PRELOAD.with(|bg| {
        if let Some(ref mut s) = *bg.borrow_mut() {
            if s.generation == generation {
                s.batch_timer = Some(h);
            }
        }
    });
}

fn run_preload_batch(state: AppState, generation: u32) {
    // Check generation (cancel if stale)
    let current_gen = state.viewmode.bg_preload_gen().get_untracked();
    if current_gen != generation {
        return;
    }

    let batch = BG_PRELOAD.with(|bg| {
        let mut bg = bg.borrow_mut();
        let s = match bg.as_mut() {
            Some(s) if s.generation == generation => s,
            _ => return None,
        };

        // Check if cache is near capacity (stop at 90%)
        let cache_full = CACHE.with(|c| {
            let cache = c.borrow();
            cache.total_bytes() >= cache.max_bytes() / 10 * 9
        });
        if cache_full {
            return None;
        }

        // Tiles are computed one at a time (`tile_work`), so a few waiting
        // are enough, and the rest of the task limit stays free for the
        // tiles in view. While the view is behind, the preload asks for
        // nothing, because its requests would be dropped
        // (`cancel_outside_view`).
        let mut room = if tile_work::behind() {
            0
        } else {
            PRELOAD_MAX_IN_FLIGHT.saturating_sub(magnitude_in_flight())
        };
        let mut tiles_to_schedule = Vec::new();

        // `next_distance` moves past a distance only once each of its tiles
        // is cached, being computed, or scheduled here, so a tile is not
        // skipped while the task limit is reached.
        while room > 0 && !at_spawn_limit() {
            if s.next_distance > s.max_tiles.min(s.max_distance) {
                if s.quick_pass {
                    s.quick_pass = false;
                    s.next_distance = 0;
                    break;
                }
                if tiles_to_schedule.is_empty() {
                    return None; // all distances covered
                }
                break;
            }
            let dist = s.next_distance;

            // Expand outward from center
            let candidates = if dist == 0 {
                vec![s.center_tile]
            } else {
                let mut v = Vec::new();
                if s.center_tile + dist < s.max_tiles {
                    v.push(s.center_tile + dist);
                }
                if let Some(idx) = s.center_tile.checked_sub(dist) {
                    if idx < s.max_tiles {
                        v.push(idx);
                    }
                }
                v
            };

            let mut done = true;
            for t in candidates {
                let key = TileKey {
                    file_idx: s.file_idx,
                    lod: s.lod,
                    tile_idx: t,
                };
                let made = CACHE.with(|c| {
                    let c = c.borrow();
                    c.has_full(&key) || (s.quick_pass && c.contains_key(&key))
                });
                if made || tiles_to_schedule.contains(&key) {
                    continue;
                }
                if magnitude_request_still_active(&key) {
                    // The request may be for the quick picture. The full pass
                    // waits here until that is done.
                    if !s.quick_pass
                        && has_quick_tiles(state, s.lod)
                        && !CACHE.with(|c| c.borrow().contains_key(&key))
                    {
                        done = false;
                    }
                    continue;
                }
                if room == 0 {
                    done = false;
                    break;
                }
                tiles_to_schedule.push(key);
                room -= 1;
            }
            if !done {
                break;
            }
            s.next_distance += 1;
        }

        Some(tiles_to_schedule)
    });

    if let Some(tiles) = batch {
        for &k in &tiles {
            // In the full pass too, a tile may have no picture: a changed
            // setting clears the cache, and the preload goes on.
            schedule_next_picture(state, k);
        }
        // Schedule next batch
        schedule_preload_batch(state, generation);
    }
    // else: cache full or all tiles done — preload stops naturally
}

// ── Internal helpers ─────────────────────────────────────────────────────────

/// Yield once to the browser event loop via a zero-duration setTimeout.
pub async fn yield_to_browser() {
    // On wasm, yield a macrotask so the browser can paint / handle input.
    // Off-wasm (host tests of the streaming sources) there is nothing to yield
    // to, so this is a no-op.
    #[cfg(target_arch = "wasm32")]
    {
        let promise = js_sys::Promise::new(&mut |resolve, _reject| {
            let win = web_sys::window().unwrap();
            let cb = Closure::once_into_js(move || {
                let _ = resolve.call0(&JsValue::NULL);
            });
            let _ =
                win.set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), 0);
        });
        let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
    }
}

/// Playback's own parameters, for a spectrogram of what the playback mode
/// makes of the recording (XForm's Xform row).
fn display_transform_params(
    state: AppState,
    sample_rate: u32,
) -> crate::audio::streaming_playback::PlaybackParams {
    // HET is retuned to the selection's band when it has one (tile_scheduler
    // redraws once the band is drawn).
    let selection = (state.playback.mode().get_untracked() == PlaybackMode::Heterodyne)
        .then(|| crate::audio::playback::effective_selection(&state))
        .flatten();
    let mut params = crate::audio::playback::snapshot_dsp_params(&state, selection, sample_rate);
    // The picture is of all the comb's bands, not of the left ones.
    params.het_comb.left_to_right = false;
    // The samples have not been through the user's filter, so ZC uses its own.
    params.filter_enabled = false;
    params
}

// ── Resonator tile cache ─────────────────────────────────────────────────────

pub fn get_resonator_tile(file_idx: usize, lod: u8, tile_idx: usize) -> Option<()> {
    resonator_ctx().get(file_idx, lod, tile_idx)
}

pub fn borrow_resonator_tile<R>(
    file_idx: usize,
    lod: u8,
    tile_idx: usize,
    f: impl FnOnce(&Tile) -> R,
) -> Option<R> {
    resonator_ctx().borrow_tile(file_idx, lod, tile_idx, f)
}

pub fn clear_resonator_cache() {
    resonator_ctx().clear_all();
    // Offscreen tile canvases are keyed by (file_idx, lod, tile_idx) without
    // an underlying-tile-dimension component, so resizing bin counts would
    // otherwise reuse old canvases (rendered at the previous height) and draw
    // them squished into the new destination rect.
    crate::canvas::spectrogram_renderer::clear_tile_canvas_cache();
}

pub fn clear_resonator_file(file_idx: usize) {
    resonator_ctx().clear_file(file_idx);
}

pub fn resonator_tile_active(file_idx: usize, lod: u8, tile_idx: usize) -> bool {
    resonator_ctx().tile_active(file_idx, lod, tile_idx)
}

pub fn resonator_debug_stats(
    file_idx: usize,
    lod: u8,
    first_tile: usize,
    last_tile: usize,
) -> TileDebugStats {
    resonator_ctx().debug_stats(file_idx, lod, first_tile, last_tile)
}

/// Schedule a resonator tile for background generation at any LOD.
///
/// Produces a spectral tile using the Resonate algorithm instead of STFT.
/// Output layout is identical to magnitude tiles (linear frequency axis,
/// `num_bins = fft_size/2+1`), so standard dB-blit / colormap code applies.
///
/// The algorithm is stateful, so this reads extra pre-padding samples to let
/// the resonator EMA converge before the tile's first column.
pub fn schedule_resonator_tile(state: AppState, file_idx: usize, lod: u8, tile_idx: usize) {
    use crate::dsp::resonators::{compute_resonator_hybrid_columns, warmup_samples};

    let key = TileKey {
        file_idx,
        lod,
        tile_idx,
    };
    if RESONATOR_CACHE.with(|c| c.borrow().contains_key(&key)) {
        return;
    }
    if RESONATOR_IN_FLIGHT.with(|s| has_active_in_flight(&mut s.borrow_mut(), &key)) {
        return;
    }
    if at_spawn_limit() {
        return;
    }

    let total_samples = state.library.files().with_untracked(|files| {
        files
            .get(file_idx)
            .map(|f| f.audio.source.total_samples() as usize)
            .unwrap_or(0)
    });
    // Resonator columns end at the last whole hop, so a tile that would hold
    // only the last partial hop's column has none and is not scheduled.
    if tile_idx >= resonator_tile_count_for_samples(total_samples, lod) {
        return;
    }

    RESONATOR_IN_FLIGHT.with(|s| s.borrow_mut().insert(key, js_sys::Date::now()));

    let gen = RESONATOR_CACHE_GENERATION.with(|g| *g.borrow());

    let config_hop = LOD_CONFIGS[lod as usize].hop_size;
    let reson_fft = state
        .resonator
        .fft_mode()
        .get_untracked()
        .fft_for_lod(lod)
        .max(16);
    let alpha_mode = state.resonator.alpha_mode().get_untracked();
    let q = state.resonator.q().get_untracked();
    let hybrid_mode = state.resonator.hybrid_mode().get_untracked();
    let layout = state.resonator.layout().get_untracked();
    // Viewport-zoom mode: concentrate bins on the committed viewport range
    // (the debouncer in tile_scheduler updates this signal). `None` keeps
    // the default full-Nyquist (or full-log) range.
    let freq_range = state
        .resonator
        .viewport_range()
        .get_untracked()
        .map(|(lo, hi)| (lo as f32, hi as f32));

    spawn_local(async move {
        yield_to_browser().await;

        if !resonator_request_still_active(&key) {
            return;
        }

        // Resonators are O(samples * num_bins) — yield extra for expensive LODs.
        if lod >= 2 {
            yield_to_browser().await;
            if !resonator_request_still_active(&key) {
                return;
            }
        }
        let is_current = is_current_file(&state, file_idx);
        if !is_current {
            for _ in 0..3 {
                yield_to_browser().await;
                if !resonator_request_still_active(&key) {
                    return;
                }
            }
        }

        let file = state.library.files().with_untracked(|files| {
            files
                .get(file_idx)
                .map(|f| (DcTarget::of(f), f.audio.clone()))
        });
        let Some((dc_target, audio)) = file else {
            RESONATOR_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };

        let cv = state.viewmode.channel_view().get_untracked();
        let Some(dc) = display_dc::offset(dc_target, audio.source.as_ref(), cv).await else {
            RESONATOR_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };

        let bandwidth_hz = state
            .resonator_bandwidth_hz_untracked(audio.sample_rate as f64)
            .max(1.0);
        // Warmup samples before the tile's first column so the EMA state has
        // converged by the time we emit output.
        let warmup = warmup_samples(audio.sample_rate, bandwidth_hz);
        let warmup_cols = warmup.div_ceil(config_hop);
        let warmup_samples_aligned = warmup_cols * config_hop;

        let tile_sample_start = tile_idx * TILE_COLS * config_hop;
        let padded_start = tile_sample_start.saturating_sub(warmup_samples_aligned);
        let pre_pad_cols = (tile_sample_start - padded_start) / config_hop;
        let padded_len = (pre_pad_cols + TILE_COLS) * config_hop;

        let read = streaming_source::read_region_ready(
            audio.source.as_ref(),
            cv,
            padded_start as u64,
            padded_len,
        )
        .await;

        if !resonator_request_still_active(&key) {
            return;
        }

        let Some(mut samples) = read else {
            RESONATOR_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        };
        if samples.is_empty() {
            RESONATOR_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));
            return;
        }
        display_dc::subtract_dc(&mut samples, dc);

        yield_to_browser().await;
        if !resonator_request_still_active(&key) {
            return;
        }

        let cols = compute_resonator_hybrid_columns(
            &samples,
            audio.sample_rate,
            reson_fft,
            config_hop,
            pre_pad_cols,
            TILE_COLS,
            bandwidth_hz,
            alpha_mode,
            q,
            layout,
            freq_range,
            hybrid_mode,
        );

        RESONATOR_IN_FLIGHT.with(|s| s.borrow_mut().remove(&key));

        let current_gen = RESONATOR_CACHE_GENERATION.with(|g| *g.borrow());
        if current_gen != gen {
            state
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
            return;
        }

        if cols.is_empty() {
            state
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
            return;
        }

        let rendered = spectrogram_renderer::pre_render_columns(&cols);
        RESONATOR_CACHE.with(|c| c.borrow_mut().insert(file_idx, lod, tile_idx, rendered));
        state
            .viewmode
            .tile_ready_signal()
            .update(|n| *n = n.wrapping_add(1));
    });
}
