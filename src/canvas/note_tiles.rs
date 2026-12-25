//! The Chromagram's picture: makes tiles of note levels from the recording
//! ([`crate::dsp::notes`]) and draws them.
//!
//! A tile holds levels in dB of all octaves. The range of notes, the layout,
//! the colours and the brightness are applied when it is drawn, so a change of
//! those needs no new tiles. Tiles are made one at a time, in the order that
//! [`draw`] asked for them.

use crate::audio::source::ChannelView;
use crate::audio::streaming_source;
use crate::canvas::display_dc::{self, DcTarget};
use crate::canvas::note_fit::{self, FileKey};
use crate::canvas::spectrogram_renderer::{fit_columns, new_canvas};
use crate::canvas::tile_blit::{compute_tile_blit_coords, ViewportGeometry};
use crate::canvas::tile_cache::{lod_ratio, tiles_over, LOD_BASELINE, LOD_CONFIGS, TILE_COLS};
use crate::canvas::tile_work::{next_other_slice, now_ms};
use crate::dsp::column_pool::{columns_to_join, pool_db_columns};
use crate::dsp::fft::display_column_count;
use crate::dsp::notes::{NotePlan, ROWS_PER_OCTAVE, SILENT_DB};
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;
use oversample_core::canvas::note_picture::{note_picture, NoteLayout, NoteLook};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::Clamped;
use wasm_bindgen_futures::spawn_local;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData};

/// The finest level with tiles. Its columns are 2.7 ms at 48 kHz and 0.3 ms at
/// 384 kHz, and the windows are longer than that at nearly all pitches.
const FINEST: u8 = 3;
const TILES_MAX_BYTES: usize = 64 * 1024 * 1024;
const PICTURES_MAX: usize = 48;
/// The loudest note is looked for in this many baseline columns to each side.
/// 1.4 s at 48 kHz.
const LOUDEST_REACH: f64 = 128.0;
/// Quiet parts are made brighter by as much as if they were at most this far
/// below the loudest part (dB).
const QUIETEST_DB: f32 = 40.0;
/// A tile's picture is stretched to the view's pixels up to this width.
const STRETCH_MAX_PX: f64 = 4096.0;

/// Samples in a column of the baseline level.
pub const BASELINE_HOP: usize = LOD_CONFIGS[LOD_BASELINE as usize].hop_size;

/// A tile's level and its place in the recording.
type Key = (u8, usize);

/// What the tiles are of. When it changes, they are all thrown away.
#[derive(Clone, PartialEq)]
struct Recording {
    file_id: u64,
    key: FileKey,
    sample_rate: u32,
    total: usize,
    channels: ChannelView,
    /// The tuning that the rows are for.
    cents: f32,
}

struct NoteTile {
    cols: usize,
    /// One row after another, the highest note first.
    levels: Vec<f32>,
    /// The highest level of each octave in each column, one octave after
    /// another, the lowest first.
    loudest: Vec<f32>,
}

impl NoteTile {
    fn new(cols: usize, levels: Vec<f32>) -> Self {
        let rows = levels.len() / cols.max(1);
        let mut loudest = vec![SILENT_DB; levels.len() / ROWS_PER_OCTAVE];
        for (row, line) in levels.chunks_exact(cols).enumerate() {
            let octave = (rows - 1 - row) / ROWS_PER_OCTAVE;
            for (most, level) in loudest[octave * cols..][..cols].iter_mut().zip(line) {
                *most = most.max(*level);
            }
        }
        Self {
            cols,
            levels,
            loudest,
        }
    }

    fn bytes(&self) -> usize {
        (self.levels.len() + self.loudest.len()) * std::mem::size_of::<f32>()
    }

    /// The highest level of a column in some octaves.
    fn loudest_at(&self, col: usize, first_octave: usize, octaves: usize) -> f32 {
        (first_octave..first_octave + octaves)
            .filter_map(|o| self.loudest.get(o * self.cols + col))
            .copied()
            .fold(SILENT_DB, f32::max)
    }
}

/// Everything that a tile's picture depends on but its levels.
#[derive(Clone, Copy, PartialEq)]
struct PictureOf {
    look: Look,
    join: usize,
    width: u32,
    /// The highest level in the notes shown, of all tiles made so far.
    loudest: f32,
    /// Which of the tiles are there that its brightness depends on.
    beside: u32,
}

/// How to draw the levels.
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub notes: NoteLook,
    pub gain_db: f32,
    /// 0 to 1: how much quiet parts are made brighter.
    pub adapt: f32,
}

#[derive(Default)]
struct Tiles {
    recording: Option<Recording>,
    /// Raised when all tiles are thrown away.
    generation: u32,
    tiles: HashMap<Key, (Rc<NoteTile>, u64)>,
    pictures: HashMap<Key, (PictureOf, HtmlCanvasElement, u64)>,
    /// The highest level of each octave in the tiles made so far.
    loudest: Vec<f32>,
    plans: HashMap<u8, Rc<NotePlan>>,
    /// The tiles that the view needs, the most urgent first.
    wanted: Vec<Key>,
    working: bool,
    /// Counts up. What was used last has the highest.
    clock: u64,
}

thread_local! {
    static TILES: RefCell<Tiles> = RefCell::new(Tiles::default());
}

/// Throws all tiles away.
pub fn clear() {
    TILES.with(|t| t.borrow_mut().clear());
}

impl Tiles {
    fn clear(&mut self) {
        let old = std::mem::take(self);
        self.generation = old.generation.wrapping_add(1);
        self.working = old.working;
    }

    fn use_recording(&mut self, recording: Recording) {
        if self.recording.as_ref() != Some(&recording) {
            self.clear();
            self.recording = Some(recording);
        }
    }

    fn tile(&mut self, key: Key) -> Option<Rc<NoteTile>> {
        self.clock += 1;
        let clock = self.clock;
        let (tile, used) = self.tiles.get_mut(&key)?;
        *used = clock;
        Some(tile.clone())
    }

    fn insert(&mut self, key: Key, tile: NoteTile) {
        let octaves = tile.loudest.len() / tile.cols;
        self.loudest
            .resize(octaves.max(self.loudest.len()), SILENT_DB);
        for (most, levels) in self.loudest.iter_mut().zip(tile.loudest.chunks(tile.cols)) {
            *most = levels.iter().copied().fold(*most, f32::max);
        }
        self.clock += 1;
        self.tiles.insert(key, (Rc::new(tile), self.clock));
        let mut bytes: usize = self.tiles.values().map(|(t, _)| t.bytes()).sum();
        while bytes > TILES_MAX_BYTES {
            let oldest = self
                .tiles
                .iter()
                .filter(|(k, _)| !self.wanted.contains(k))
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| *k);
            let Some((tile, _)) = oldest.and_then(|k| self.tiles.remove(&k)) else {
                break;
            };
            bytes -= tile.bytes();
        }
    }

    fn keep_picture(&mut self, key: Key, of: PictureOf, picture: HtmlCanvasElement) {
        self.clock += 1;
        self.pictures.insert(key, (of, picture, self.clock));
        if self.pictures.len() > PICTURES_MAX {
            let oldest = self.pictures.iter().min_by_key(|(_, p)| p.2);
            if let Some(key) = oldest.map(|(k, _)| *k) {
                self.pictures.remove(&key);
            }
        }
    }

    /// The highest level around each of `cols` columns from column `first` of
    /// level `lod`: the maximum over [`LOUDEST_REACH`], made smooth.
    fn loudest_around(&self, lod: u8, first: usize, cols: usize, look: &NoteLook) -> Vec<f32> {
        let reach = (LOUDEST_REACH * lod_ratio(lod)) as usize;
        let smooth = reach / 2;
        let margin = reach + smooth;
        let each: Vec<f32> = (0..cols + 2 * margin)
            .map(|i| {
                let col = (first + i).checked_sub(margin)?;
                let (tile, _) = self.tiles.get(&(lod, col / TILE_COLS))?;
                let at = col % TILE_COLS;
                (at < tile.cols).then(|| tile.loudest_at(at, look.first_octave, look.octaves))
            })
            .map(|level| level.unwrap_or(SILENT_DB))
            .collect();
        let most: Vec<f32> = each
            .windows(2 * reach + 1)
            .map(|w| w.iter().copied().fold(SILENT_DB, f32::max))
            .collect();
        most.windows(2 * smooth + 1)
            .map(|w| w.iter().sum::<f32>() / w.len() as f32)
            .collect()
    }

    /// The tiles whose levels decide a tile's brightness: its own level's, or
    /// the baseline's for a finer level, so that zooming in keeps the
    /// brightness.
    fn brightness_from(&self, (lod, tile): Key) -> (u8, usize) {
        let per_baseline_tile = lod_ratio(lod) as usize;
        let baseline = (LOD_BASELINE, tile / per_baseline_tile.max(1));
        if lod > LOD_BASELINE && self.tiles.contains_key(&baseline) {
            baseline
        } else {
            (lod, tile)
        }
    }

    /// The level that gets the full brightness, for each column of a tile.
    fn full_brightness(&self, key: Key, cols: usize, loudest: f32, look: &Look) -> Vec<f32> {
        let (from, _) = self.brightness_from(key);
        let first = key.1 * TILE_COLS;
        let around = if from == key.0 {
            self.loudest_around(from, first, cols, &look.notes)
        } else {
            let finer = lod_ratio(key.0) as usize;
            let some =
                self.loudest_around(from, first / finer, cols.div_ceil(finer) + 1, &look.notes);
            (0..cols)
                .map(|c| {
                    let part = (c % finer) as f32 / finer as f32;
                    let (a, b) = (some[c / finer], some[c / finer + 1]);
                    a + (b - a) * part
                })
                .collect()
        };
        around
            .iter()
            .map(|level| {
                let below = (loudest - level).clamp(0.0, QUIETEST_DB);
                loudest - look.adapt * below - look.gain_db
            })
            .collect()
    }

    /// The picture of a tile, `width` px wide, or as wide as its columns when
    /// that is too much.
    fn picture(&mut self, key: Key, width: f64, look: &Look) -> Option<HtmlCanvasElement> {
        let tile = self.tile(key)?;
        let join = columns_to_join(tile.cols as f64 / width);
        let (from, at) = self.brightness_from(key);
        let beside = [at.checked_sub(1), Some(at), Some(at + 1)]
            .into_iter()
            .fold(u32::from(from), |bits, t| {
                bits << 1 | u32::from(t.is_some_and(|t| self.tiles.contains_key(&(from, t))))
            });
        let notes = &look.notes;
        let loudest = self
            .loudest
            .iter()
            .skip(notes.first_octave)
            .take(notes.octaves)
            .copied()
            .fold(SILENT_DB, f32::max);
        let of = PictureOf {
            look: *look,
            join,
            width: if width <= STRETCH_MAX_PX {
                width as u32
            } else {
                0
            },
            // In steps, so that most new tiles leave the others as they are.
            loudest: loudest.ceil(),
            beside,
        };
        self.clock += 1;
        let clock = self.clock;
        if let Some((old, picture, used)) = self.pictures.get_mut(&key) {
            if *old == of {
                *used = clock;
                return Some(picture.clone());
            }
        }
        let mut full = self.full_brightness(key, tile.cols, of.loudest, look);
        let mut cols = tile.cols;
        let pooled;
        let mut levels = &tile.levels;
        if join > 1 {
            pooled = pool_db_columns(levels, cols, join);
            levels = &pooled;
            full = full
                .chunks(join)
                .map(|c| c.iter().sum::<f32>() / c.len() as f32)
                .collect();
            cols = cols.div_ceil(join);
        }
        let rgba = note_picture(levels, cols, &full, notes);
        let (canvas, ctx) = new_canvas(cols as u32, notes.rows() as u32)?;
        let image = ImageData::new_with_u8_clamped_array(Clamped(&rgba), cols as u32).ok()?;
        ctx.put_image_data(&image, 0.0, 0.0).ok()?;
        let picture = if of.width == 0 || of.width == cols as u32 {
            canvas
        } else {
            fit_columns(&canvas, of.width)?
        };
        self.keep_picture(key, of, picture.clone());
        Some(picture)
    }

    fn draw_tile(
        &mut self,
        ctx: &CanvasRenderingContext2d,
        vg: &ViewportGeometry,
        key: Key,
        (start, end): (f64, f64),
        look: &Look,
    ) -> bool {
        let Some(cols) = self.tiles.get(&key).map(|(t, _)| t.cols as f64) else {
            return false;
        };
        let rows = look.notes.rows() as f64;
        let Some(c) = compute_tile_blit_coords(vg, cols, rows, key.0, key.1, start, end) else {
            return false;
        };
        let Some(picture) = self.picture(key, c.tile_px(cols), look) else {
            return false;
        };
        let c = c.with_columns(cols, f64::from(picture.width()));
        // The picture has the view's pixels from left to right, so this mixes
        // rows only. The 12 notes are even bands with sharp edges.
        ctx.set_image_smoothing_enabled(look.notes.layout == NoteLayout::PianoRoll);
        ctx.draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
            &picture, c.src_x, c.src_y, c.src_w, c.src_h, c.dst_x, c.dst_y, c.dst_w, c.dst_h,
        )
        .is_ok()
    }

    /// Draws the tiles of the best other level that is there in place of a
    /// missing one, so that a zoom does not leave the view black.
    fn draw_instead(
        &mut self,
        ctx: &CanvasRenderingContext2d,
        vg: &ViewportGeometry,
        clip: (f64, f64),
        look: &Look,
    ) {
        for lod in (0..vg.ideal_lod).rev().chain(vg.ideal_lod + 1..=FINEST) {
            let (first, last) = tiles_over(lod, clip.0, clip.1);
            let mut drawn = false;
            for tile in first..=last {
                let cols = TILE_COLS as f64 / lod_ratio(lod);
                let start = clip.0.max(tile as f64 * cols);
                let end = clip.1.min((tile + 1) as f64 * cols);
                drawn |= self.draw_tile(ctx, vg, (lod, tile), (start, end), look);
            }
            if drawn {
                return;
            }
        }
    }
}

/// Draws the part of a file in view and asks for the tiles it lacks. True when
/// it has all tiles of the level for this zoom.
///
/// `scroll_col` and `zoom` are in baseline columns, and the scroll is a whole
/// number of pixels (`viewport::whole_px_scroll`).
pub fn draw(
    state: AppState,
    ctx: &CanvasRenderingContext2d,
    canvas: &HtmlCanvasElement,
    file: &LoadedFile,
    scroll_col: f64,
    zoom: f64,
    look: &Look,
) -> bool {
    let (cw, ch) = (f64::from(canvas.width()), f64::from(canvas.height()));
    ctx.set_fill_style_str("#000");
    ctx.fill_rect(0.0, 0.0, cw, ch);
    let total = file.audio.source.total_samples() as usize;
    let hop = |lod: u8| LOD_CONFIGS[lod as usize].hop_size;
    let total_cols = display_column_count(total, BASELINE_HOP);
    let Some(mut vg) = ViewportGeometry::new(cw, ch, total_cols, scroll_col, zoom, 0.0, 1.0) else {
        return true;
    };
    let ideal = vg.ideal_lod.min(FINEST);
    vg.ideal_lod = ideal;
    vg.ratio = lod_ratio(ideal);
    (vg.first_tile, vg.last_tile) = tiles_over(ideal, vg.data_start, vg.data_end);

    let (ready, start_work) = TILES.with(|t| {
        let mut t = t.borrow_mut();
        t.use_recording(Recording {
            file_id: file.id,
            key: FileKey::of(file),
            sample_rate: file.audio.sample_rate,
            total,
            channels: state.viewmode.channel_view().get_untracked(),
            cents: look.notes.cents,
        });
        t.wanted = wanted(&vg, |lod| {
            display_column_count(total, hop(lod)).div_ceil(TILE_COLS)
        });
        let mut ready = true;
        for tile in vg.first_tile..=vg.last_tile {
            let Some(clip) = vg.tile_clip_range(tile) else {
                continue;
            };
            if !t.draw_tile(ctx, &vg, (ideal, tile), clip, look) {
                ready = false;
                t.draw_instead(ctx, &vg, clip, look);
            }
        }
        let missing = t.wanted.iter().any(|k| !t.tiles.contains_key(k));
        let start_work = missing && !t.working;
        t.working |= start_work;
        (ready, start_work)
    });
    if start_work {
        spawn_local(work(state));
    }
    ready
}

/// The tiles for a view, the most urgent first.
fn wanted(vg: &ViewportGeometry, tiles_in: impl Fn(u8) -> usize) -> Vec<Key> {
    let middle = (vg.data_start + vg.data_end) / 2.0;
    let over = |lod: u8, beside: usize| {
        let (first, last) = tiles_over(lod, vg.data_start, vg.data_end);
        let centre = middle * lod_ratio(lod) / TILE_COLS as f64 - 0.5;
        let mut tiles: Vec<Key> = (first.saturating_sub(beside)..=last + beside)
            .filter(|&t| t < tiles_in(lod))
            .map(|t| (lod, t))
            .collect();
        tiles.sort_by(|a, b| {
            let far = |k: &Key| (k.1 as f64 - centre).abs();
            far(a).total_cmp(&far(b))
        });
        tiles
    };
    // Zoomed in, the baseline's tiles take a quarter of the work and are drawn
    // until the finer ones are done. The tiles beside the view come into view
    // next, and its brightness depends on them.
    let mut out = over(vg.ideal_lod.min(LOD_BASELINE), 0);
    out.extend(over(vg.ideal_lod, 0));
    out.extend(over(vg.ideal_lod.min(LOD_BASELINE), 1));
    out.extend(over(vg.ideal_lod, 1));
    let mut seen = std::collections::HashSet::new();
    out.retain(|k| seen.insert(*k));
    out
}

/// Makes the wanted tiles until there are none left.
async fn work(state: AppState) {
    loop {
        let next = TILES.with(|t| {
            let mut t = t.borrow_mut();
            let next = t.wanted.iter().copied().find(|k| !t.tiles.contains_key(k));
            t.working = next.is_some();
            next.map(|key| (key, t.generation))
        });
        let Some((key, generation)) = next else {
            return;
        };
        let tile = make(state, key, generation).await;
        let made = TILES.with(|t| {
            let mut t = t.borrow_mut();
            match tile {
                Some(tile) if t.generation == generation => {
                    t.insert(key, tile);
                    true
                }
                // The next draw asks for it again if it is in view.
                _ => {
                    if t.generation == generation {
                        t.wanted.retain(|k| *k != key);
                    }
                    false
                }
            }
        });
        if made {
            state
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
        }
    }
}

fn still_wanted(key: Key, generation: u32) -> bool {
    TILES.with(|t| {
        let t = t.borrow();
        t.generation == generation && t.wanted.contains(&key)
    })
}

/// Reads and measures one tile. `None` when it can't be read or is no longer
/// wanted.
async fn make(state: AppState, key: Key, generation: u32) -> Option<NoteTile> {
    let (lod, tile) = key;
    let recording = TILES.with(|t| t.borrow().recording.clone())?;
    let (target, audio) = state.library.files().with_untracked(|files| {
        let file = files.iter().find(|f| f.id == recording.file_id)?;
        Some((DcTarget::of(file), file.audio.clone()))
    })?;
    let hop = LOD_CONFIGS[lod as usize].hop_size;
    let plan = TILES.with(|t| {
        t.borrow_mut()
            .plans
            .entry(lod)
            .or_insert_with(|| Rc::new(NotePlan::new(recording.sample_rate, hop, recording.cents)))
            .clone()
    });
    let first = tile * TILE_COLS;
    let cols = display_column_count(recording.total, hop)
        .checked_sub(first)?
        .min(TILE_COLS);
    let read = plan.samples_for(first, cols, recording.total);
    let source = audio.source.as_ref();
    let dc = display_dc::offset(target, source, recording.channels).await?;
    let mut samples = streaming_source::read_region_ready(
        source,
        recording.channels,
        read.start as u64,
        read.len(),
    )
    .await?;
    display_dc::subtract_dc(&mut samples, dc);

    let mut run = plan.run(samples, first * hop - read.start, cols);
    loop {
        let slice = next_other_slice().await;
        if !still_wanted(key, generation) {
            return None;
        }
        let end = now_ms() + slice;
        while now_ms() < end {
            if !run.step() {
                let levels = run.into_picture();
                if lod <= LOD_BASELINE {
                    note_fit::hear(recording.key, &levels, cols, hop);
                }
                return Some(NoteTile::new(cols, levels));
            }
        }
    }
}
