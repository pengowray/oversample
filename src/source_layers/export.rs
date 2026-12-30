//! Source layers in an MP4 export: the Export panel's "Echo separation"
//! checkbox (whether it shows, its default tick and the wait it would mean;
//! with "Best" quality it shows only once the model is on this device)
//! and the export's own copy of every tile its frames draw.
//!
//! An export computes all its tiles before it encodes anything, through the
//! overlay's workers ([`super::begin_export_job`]), ahead of the view's
//! tiles. It keeps them in a store of its own, not in the view's cache,
//! which drops the least recently used tiles to stay within its budget. Each
//! tile is blended once at the video's size and cropped to its frequency range, and kept with its
//! runs of transparent pixels packed ([`pack`]). A frame turns the tiles it
//! draws back into canvases, keeping the last [`DRAWN_CANVASES`]. The store
//! is freed with the export.

use super::inset::{Inset, Packed};
use super::overlay::{blend_rows, Placement, Pool};
use super::{
    begin_export_job, cache, detail, end_export_job, file_target, take_export_results, tiles_for,
    worker, DetailFrom, ExportFailure, Quality, Strengths, Target, TILE_COLUMNS,
};
use crate::pip::PipBox;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// The time per tile assumed before one has been measured on this computer
/// ([`super::SourceLayersState::ms_per_tile`]).
const DEFAULT_MS_PER_TILE: f64 = 1500.0;

/// The same for the fast network, which is quick enough that a rough time will do.
const FAST_MS_PER_TILE: f64 = 50.0;

/// A wait shorter than this, in seconds, is not shown beside the checkbox.
const SHORTEST_WAIT_SHOWN: f64 = 5.0;

/// What a tick or untick of the checkbox was made for. The user's choice
/// applies while these stay the same: the file, the export's time range
/// (the selection, or the selected annotation) and the overlay switch.
#[derive(Clone, Debug, PartialEq)]
pub struct TickContext {
    file_id: u64,
    start: f64,
    end: f64,
    overlay_on: bool,
}

/// The "Echo separation" checkbox for the export the panel would start now.
pub struct Offer {
    pub checked: bool,
    /// Seconds the tiles not computed yet would take, when that is long
    /// enough to show.
    pub wait_secs: Option<f64>,
    pub context: TickContext,
}

/// The checkbox for the current export, or `None` when it is not shown: the
/// switch is not offered here, the chosen model is not on this device (an export
/// never starts the 55 MB download), or the overlay could not be drawn on
/// this file. Tracks the signals it reads.
pub fn offer(state: AppState) -> Option<Offer> {
    let sl = state.source_layers;
    if !super::model_ready(state) {
        return None;
    }
    let t = file_target(state)?;
    let src = crate::audio::video_export::video_source(&state)?;
    let rate = f64::from(t.rate);
    let overlay_on = sl.enabled().get();
    let context = TickContext {
        file_id: t.file_id,
        start: src.start,
        end: src.end,
        overlay_on,
    };
    // Not ticked until the user ticks it: the video shows the plain
    // spectrogram unless they ask for the layers.
    let checked = state
        .export
        .video_source_layers()
        .with(|choice| match choice {
            Some((c, on)) if *c == context => *on,
            _ => false,
        });

    // The wait covers every tile the video's frames draw, which for a
    // scrolling video includes the view's width around the range.
    let time_res = state.library.files().with(|files| {
        state
            .library
            .current_index()
            .get()
            .and_then(|i| files.get(i))
            .map_or(1.0, |f| f.spectrogram.time_resolution)
    });
    let app_w = state.viewmode.spectrogram_canvas_width().get();
    let (_, visible) = crate::audio::video_export::scrolling_view(
        state.view.zoom_level().get(),
        app_w,
        app_w.max(320.0),
        time_res,
    );
    let (from, to) = crate::audio::video_export::picture_time_range(
        state.export.video_view_mode().get(),
        src.start,
        src.end,
        visible,
        t.total as f64 / rate,
    );
    // In 3D the pictures go on past both sides of the view.
    let beside = if crate::audio::video_export::in_3d(state) {
        let floor = crate::view_3d::Floor::new(1000.0, 500.0, state.spect.tilt_3d().get());
        floor.side() / 1000.0 * visible
    } else {
        0.0
    };
    sl.tiles_ready().track();
    let missing = tiles_for((from - beside) * rate, (to + beside) * rate, t.total)
        .into_iter()
        .filter(|&k| !cache::contains(&cache::key(&t, k)))
        .count();
    let ms = match t.quality {
        Quality::Fast => FAST_MS_PER_TILE,
        Quality::Best => sl.ms_per_tile().get().unwrap_or(DEFAULT_MS_PER_TILE),
    };
    let wait = missing as f64 * ms / 1000.0;
    Some(Offer {
        checked,
        wait_secs: (wait >= SHORTEST_WAIT_SHOWN).then_some(wait),
        context,
    })
}

/// Records the user's tick or untick for the export `context` describes.
pub fn set_checked(state: AppState, context: TickContext, on: bool) {
    state.export.video_source_layers().set(Some((context, on)));
}

/// The file and the layers to draw, when the export should draw source
/// layers: the checkbox is shown and ticked, and at least one layer is
/// ticked in the View menu.
pub fn wanted(state: AppState) -> Option<(Target, Strengths)> {
    let offer = offer(state)?;
    let strengths = Strengths::now(state);
    if !offer.checked || !strengths.any() {
        return None;
    }
    Some((file_target(state)?, strengths))
}

/// A wait in seconds as the checkbox shows it, rounded to what is worth
/// knowing: "about 40 s", "about 2 min", "about 3 h". `None` under 5 s.
pub fn wait_text(secs: f64) -> Option<String> {
    if !(secs >= SHORTEST_WAIT_SHOWN) {
        return None;
    }
    let text = if secs < 55.0 {
        format!("{}\u{a0}s", ((secs / 10.0).round() * 10.0).max(10.0))
    } else if secs < 99.5 * 60.0 {
        format!("{}\u{a0}min", (secs / 60.0).round().max(1.0))
    } else {
        format!("{}\u{a0}h", (secs / 3600.0).round())
    };
    Some(format!("about {text}"))
}

/// The outcome of [`prepare`].
pub enum Prepared {
    Layers(ExportLayers),
    /// The export was cancelled.
    Cancelled,
    /// Not every tile could be computed. The note to show after the video
    /// is saved without the layers.
    Failed(String),
}

/// Tiles kept as canvases while frames are drawn, or more when a frame
/// draws more. A scrolling video moves on through the tiles in order.
const DRAWN_CANVASES: usize = 48;

/// The source layers of an export: every tile its frames draw, blended for
/// the video.
pub struct ExportLayers {
    place: Placement,
    pool: Pool,
    rows: Range<usize>,
    total: u64,
    /// Each tile's blended picture, packed.
    tiles: HashMap<u64, Vec<u8>>,
    /// Canvases of the tiles drawn last, least recently used first.
    drawn: RefCell<VecDeque<(u64, HtmlCanvasElement)>>,
    detail: Option<Detail>,
    /// Each tile's pictures, for the spectrogram's detail and for the pulse
    /// close-up. Empty when the video has neither.
    packed: Rc<Packed>,
    keep_packed: bool,
    strengths: Strengths,
    detail_from: DetailFrom,
    /// The brightness of the spectrogram under them ([`super::background`]).
    pub background: f64,
}

/// What a zoomed-in video draws its layers from, with the spectrogram's
/// detail (`detail.rs`).
struct Detail {
    sound: detail::Sound,
    lod: u8,
    quality: Quality,
}

impl ExportLayers {
    fn size(&self) -> (usize, usize) {
        (
            TILE_COLUMNS / self.pool.cols,
            self.rows.len() / self.pool.rows,
        )
    }

    /// Adds a tile's pictures, packed by [`cache::pack_zeros`].
    fn add(&mut self, tile: u64, packed: &[u8]) {
        // Nothing else has it before all tiles are added.
        if let Some(kept) = Rc::get_mut(&mut self.packed).filter(|_| self.keep_packed) {
            kept.insert(tile, packed.to_vec());
        }
        let layers = cache::unpack_layers(packed);
        let rgba = blend_rows(&layers, self.strengths, self.pool, self.rows.clone());
        self.tiles.insert(tile, pack(&rgba));
    }

    /// Tile `tile`'s canvas, made if it is not among the last `keep` drawn.
    fn canvas(&self, tile: u64, keep: usize) -> Option<HtmlCanvasElement> {
        let mut drawn = self.drawn.borrow_mut();
        if let Some(at) = drawn.iter().position(|(k, _)| *k == tile) {
            let entry = drawn.remove(at)?;
            let canvas = entry.1.clone();
            drawn.push_back(entry);
            return Some(canvas);
        }
        let (w, h) = self.size();
        let rgba = unpack(self.tiles.get(&tile)?, w * h);
        let canvas = cache::rgba_canvas(&rgba, w as u32, h as u32)?;
        while drawn.len() >= keep {
            drawn.pop_front();
        }
        drawn.push_back((tile, canvas.clone()));
        Some(canvas)
    }

    /// Draws the layers of `scroll` to `scroll + visible` seconds, in the
    /// place the export's [`Placement`] gives.
    pub fn draw(&self, ctx: &CanvasRenderingContext2d, scroll: f64, visible: f64) {
        ctx.save();
        ctx.set_image_smoothing_enabled(true);
        match &self.detail {
            Some(d) => {
                let stretch = detail::Stretch {
                    sound: d.sound,
                    lod: d.lod,
                    scroll,
                    visible,
                    strengths: self.strengths,
                };
                let with_packed = |tile: u64, f: &mut dyn FnMut(&[u8])| {
                    self.packed.get(&tile).map(|p| f(p)).map(|_| d.quality)
                };
                let (rest, _) = detail::draw(ctx, &self.place, &stretch, &with_packed, &|| true);
                detail::draw_in_parts(ctx, &rest, self.place.height, || {
                    self.draw_own(ctx, scroll, visible)
                });
            }
            None => self.draw_own(ctx, scroll, visible),
        }
        ctx.restore();
    }

    /// Draws the network's own pictures.
    fn draw_own(&self, ctx: &CanvasRenderingContext2d, scroll: f64, visible: f64) {
        let rate = self.place.rate;
        let tiles = tiles_for(scroll * rate, (scroll + visible) * rate, self.total);
        // Enough for a whole frame, so the next frame finds them.
        let keep = DRAWN_CANVASES.max(tiles.len() + 8);
        for tile in tiles {
            if let Some(img) = self.canvas(tile, keep) {
                self.place.draw(ctx, &img, tile, self.rows.clone(), scroll);
            }
        }
    }

    /// The layers for the pulse close-up.
    pub fn inset(&self) -> Inset {
        Inset::of_export(
            self.packed.clone(),
            self.strengths,
            self.detail_from,
            self.background,
        )
    }

    /// Spectrogram tiles on each side of the frame that its layers depend on.
    pub fn spectrogram_tiles_beside(&self) -> usize {
        self.detail
            .as_ref()
            .map_or(0, |d| detail::tiles_beside(d.lod))
    }
}

/// Computes every tile of `t` that `from` to `to` seconds touch, for an
/// export drawn at `place`, with the progress in the export's status line.
/// Tiles already in the view's cache are taken from it. `zoom` is
/// the video's.
pub async fn prepare(
    state: AppState,
    t: Target,
    zoom: f64,
    from: f64,
    to: f64,
    place: Placement,
    strengths: Strengths,
) -> Prepared {
    let rate = f64::from(t.rate);
    let quality = t.quality;
    let pool = place.pool();
    let detail_from = state.source_layers.detail_from().get_untracked();
    let mut layers = ExportLayers {
        place,
        pool,
        rows: place.rows(pool),
        total: t.total,
        tiles: HashMap::new(),
        drawn: RefCell::default(),
        detail: detail_from.lod(zoom).map(|lod| Detail {
            sound: detail::Sound {
                file_id: t.file_id,
                view: t.view,
                total: t.total,
            },
            lod,
            quality: t.quality,
        }),
        packed: Rc::default(),
        keep_packed: detail_from.lod(zoom).is_some() || untrack(|| PipBox::Pulse.shown(state)),
        strengths,
        detail_from,
        background: untrack(|| super::background(state)),
    };
    let mut missing = Vec::new();
    for (n, tile) in tiles_for(from * rate, to * rate, t.total)
        .into_iter()
        .enumerate()
    {
        let key = cache::key(&t, tile);
        if !cache::with_packed(&key, &mut |p| layers.add(tile, p)) {
            missing.push(tile);
        }
        // The cache can hold hundreds of this export's tiles: let the page
        // draw between them.
        if n % 16 == 15 {
            crate::web_util::yield_now().await;
        }
    }
    // In time order, so the first frames' tiles come first.
    missing.sort_unstable();
    let total = missing.len();
    let id = (total > 0).then(|| begin_export_job(state, t, missing));
    let mut done = 0usize;
    let failure = loop {
        let Some(id) = id else {
            break None;
        };
        if state.export.cancel().try_get_untracked() != Some(false) {
            end_export_job(state);
            return Prepared::Cancelled;
        }
        let (results, failure) = take_export_results(state, id);
        for (tile, computed) in results {
            done += 1;
            if let Some(computed) = computed {
                layers.add(tile, &computed);
            }
        }
        if failure.is_some() || done >= total {
            break failure;
        }
        let status = if worker::any_ready(quality) {
            format!("Computing echo separation: {done} of {total} sections done")
        } else {
            "Loading the echo separation model...".to_string()
        };
        let _ = state.export.status().try_set(Some(status));
        let _ = state
            .export
            .progress()
            .try_set(Some(done as f64 / total as f64));
        crate::web_util::sleep_ms(200).await;
    };
    if id.is_some() {
        end_export_job(state);
    }
    match failure {
        None => {
            let packed: usize = layers.tiles.values().map(Vec::len).sum();
            log::info!(
                "Source layers for export: {} tiles, {} KB packed",
                layers.tiles.len(),
                packed / 1024
            );
            Prepared::Layers(layers)
        }
        Some(ExportFailure::Load) => Prepared::Failed(
            "Exported without echo separation: the model failed to load".to_string(),
        ),
        Some(ExportFailure::Run) => Prepared::Failed(
            "Exported without echo separation: computing a section failed".to_string(),
        ),
    }
}

/// RGBA pixels with their runs of transparent pixels (alpha 0) left out:
/// repeated groups of a little-endian u32 count of transparent pixels, a u32
/// count of the pixels that follow, and those pixels' bytes. Most of a
/// tile's picture is transparent.
fn pack(rgba: &[u8]) -> Vec<u8> {
    let pixels: Vec<&[u8]> = rgba.chunks_exact(4).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < pixels.len() {
        let clear = pixels[i..].iter().take_while(|p| p[3] == 0).count();
        i += clear;
        let shown = pixels[i..].iter().take_while(|p| p[3] != 0).count();
        out.extend_from_slice(&(clear as u32).to_le_bytes());
        out.extend_from_slice(&(shown as u32).to_le_bytes());
        for p in &pixels[i..i + shown] {
            out.extend_from_slice(p);
        }
        i += shown;
    }
    out
}

/// The `pixels` RGBA pixels [`pack`] packed, transparent ones as zeros.
fn unpack(packed: &[u8], pixels: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels * 4);
    let mut at = 0;
    let word = |at: usize| -> usize {
        packed
            .get(at..at + 4)
            .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    while at + 8 <= packed.len() {
        let (clear, shown) = (word(at), word(at + 4));
        at += 8;
        out.resize(out.len() + clear * 4, 0);
        let end = (at + shown * 4).min(packed.len());
        out.extend_from_slice(&packed[at..end]);
        at = end;
    }
    out.resize(pixels * 4, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_are_rounded_to_what_is_worth_knowing() {
        assert_eq!(wait_text(4.0), None);
        assert_eq!(wait_text(6.0).as_deref(), Some("about 10\u{a0}s"));
        assert_eq!(wait_text(37.0).as_deref(), Some("about 40\u{a0}s"));
        assert_eq!(wait_text(58.0).as_deref(), Some("about 1\u{a0}min"));
        assert_eq!(wait_text(130.0).as_deref(), Some("about 2\u{a0}min"));
        assert_eq!(wait_text(12.4 * 60.0).as_deref(), Some("about 12\u{a0}min"));
        assert_eq!(wait_text(99.0 * 60.0).as_deref(), Some("about 99\u{a0}min"));
        assert_eq!(wait_text(2.6 * 3600.0).as_deref(), Some("about 3\u{a0}h"));
        assert_eq!(wait_text(f64::NAN), None);
    }

    #[test]
    fn packing_keeps_every_visible_pixel() {
        let mut rgba = vec![0u8; 4 * 1000];
        for (i, px) in rgba.chunks_exact_mut(4).enumerate() {
            if i % 97 < 5 || i > 990 {
                px.copy_from_slice(&[i as u8, 2, 3, 200]);
            }
        }
        // A transparent pixel with colour comes back as zeros.
        rgba[4 * 50..4 * 51].copy_from_slice(&[9, 9, 9, 0]);
        let packed = pack(&rgba);
        assert!(packed.len() < rgba.len() / 3, "{}", packed.len());
        let mut expected = rgba.clone();
        expected[4 * 50..4 * 51].copy_from_slice(&[0, 0, 0, 0]);
        assert_eq!(unpack(&packed, 1000), expected);
        assert_eq!(unpack(&pack(&[]), 0), Vec::<u8>::new());
    }
}
