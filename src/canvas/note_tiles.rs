//! The Chromagram's picture: makes tiles of note levels from the recording
//! ([`crate::dsp::notes`]) and draws them.
//!
//! A tile holds levels in dB of all octaves. The range of notes, the layout,
//! the colours and the brightness are applied when it is drawn, so a change of
//! those needs no new tiles. Tiles are made one at a time, in the order that
//! [`draw`] asked for them.
//!
//! Live sound is read from the mic's buffer, and its last tile gets more
//! columns as sound comes in. While listening, the buffer has only the last
//! seconds, so a column that was not made in time is missing for good. The
//! view then has the columns of another level there, if there are any.
//!
//! When a recording has stopped and its entry gets the saved sound, the live
//! tiles are drawn until those of the saved sound are made ([`Held`]).

use crate::audio::mic_backend::{live_ring_base, with_live_samples};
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
use crate::state::{AppState, ChromaRange, LoadedFile};
use leptos::prelude::*;
use oversample_core::canvas::note_picture::{note_picture, NoteLayout, NoteLook};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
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
    sound: Sound,
    sample_rate: u32,
    /// The tuning that the rows are for.
    cents: f32,
}

#[derive(Clone, PartialEq)]
enum Sound {
    File {
        key: FileKey,
        channels: ChannelView,
    },
    /// Time 0 is the start of the session.
    Live {
        session: u32,
    },
}

#[derive(Clone)]
struct NoteTile {
    cols: usize,
    /// The columns that are measured, in order. The others are silent.
    done: Vec<Range<usize>>,
    /// The next column to measure. This is before the end of `done` when the
    /// tile is measured again.
    next: usize,
    /// Goes up when columns are measured.
    version: usize,
    /// One row after another, the highest note first.
    levels: Vec<f32>,
    /// The highest level of each octave in each column, one octave after
    /// another, the lowest first.
    loudest: Vec<f32>,
}

impl NoteTile {
    fn new(cols: usize, levels: Vec<f32>) -> Self {
        let octaves = levels.len() / ROWS_PER_OCTAVE / cols.max(1);
        let mut tile = Self {
            cols,
            done: Vec::new(),
            next: 0,
            version: 0,
            levels,
            loudest: vec![SILENT_DB; octaves * cols],
        };
        tile.measured(0..cols);
        tile
    }

    fn silent(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            done: Vec::new(),
            next: 0,
            version: 0,
            levels: vec![SILENT_DB; rows * cols],
            loudest: vec![SILENT_DB; rows / ROWS_PER_OCTAVE * cols],
        }
    }

    /// Puts in the levels of some columns.
    fn put(&mut self, at: Range<usize>, levels: &[f32]) {
        let rows = self.levels.chunks_exact_mut(self.cols);
        for (row, new) in rows.zip(levels.chunks_exact(at.len())) {
            row[at.clone()].copy_from_slice(new);
        }
        self.measured(at);
    }

    fn measured(&mut self, at: Range<usize>) {
        let octaves = self.loudest.len() / self.cols.max(1);
        for (row, line) in self.levels.chunks_exact(self.cols).enumerate() {
            let octave = octaves - 1 - row / ROWS_PER_OCTAVE;
            let most = &mut self.loudest[octave * self.cols..][at.clone()];
            if row % ROWS_PER_OCTAVE == 0 {
                most.fill(SILENT_DB);
            }
            for (most, level) in most.iter_mut().zip(&line[at.clone()]) {
                *most = most.max(*level);
            }
        }
        self.next = at.end;
        self.version += 1;
        add_range(&mut self.done, at);
    }

    /// The column after the last one that is measured.
    fn end(&self) -> usize {
        self.done.last().map_or(0, |d| d.end)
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

/// Adds a range to ranges that are in order and don't touch.
fn add_range(to: &mut Vec<Range<usize>>, mut new: Range<usize>) {
    to.retain(|r| {
        let apart = r.end < new.start || new.end < r.start;
        if !apart {
            new = r.start.min(new.start)..r.end.max(new.end);
        }
        apart
    });
    let at = to.partition_point(|r| r.end < new.start);
    to.insert(at, new);
}

/// Everything that a tile's picture depends on but its levels.
#[derive(Clone, Copy, PartialEq)]
struct PictureOf {
    look: Look,
    join: usize,
    width: u32,
    /// The highest level in the notes shown, of all tiles made so far.
    loudest: f32,
    /// Of its own levels.
    version: usize,
    /// The level of the tiles that its brightness depends on, and their
    /// versions.
    beside: (u8, [usize; 3]),
}

/// How to draw the levels.
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub notes: NoteLook,
    pub gain_db: f32,
    /// 0 to 1: how much quiet parts are made brighter.
    pub adapt: f32,
}

/// The live tiles of a recording that has stopped. They are drawn where the
/// view lacks tiles of the saved sound, until it has them all.
struct Held {
    tiles: Box<Tiles>,
    /// Baseline columns from the first live sound to the recording's start.
    origin: f64,
}

#[derive(Default)]
struct Tiles {
    recording: Option<Recording>,
    /// The samples there are. While listening, the start of this moves on.
    heard: Range<usize>,
    /// Octaves of live sound below this one are not measured, because they are
    /// not shown.
    first_octave: usize,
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
    held: Option<Held>,
    /// Counts up. What was used last has the highest.
    clock: u64,
}

thread_local! {
    static TILES: RefCell<Tiles> = RefCell::new(Tiles::default());
}

/// Throws all tiles away.
pub fn clear() {
    TILES.with(|t| {
        t.borrow_mut().take_out();
    });
}

/// Throws the tiles away when they are of file `file_id`, which was closed.
pub fn file_closed(file_id: u64) {
    TILES.with_borrow_mut(|t| {
        if t.recording.as_ref().is_some_and(|r| r.file_id == file_id) {
            t.take_out();
        }
    });
}

/// The entry `file_id` has the saved sound of the recording that was made in
/// the live session `session`. The recording's first sample is at `origin`
/// seconds of the live sound.
pub fn entry_has_sound(file_id: u64, session: u32, origin: f64) {
    TILES.with(|t| t.borrow_mut().hold(file_id, session, origin));
}

impl Tiles {
    /// Starts again without tiles. Returns those there were.
    fn take_out(&mut self) -> Self {
        let old = std::mem::take(self);
        self.generation = old.generation.wrapping_add(1);
        self.working = old.working;
        old
    }

    /// Throws the tiles away, but not those of [`Held`].
    fn clear(&mut self) {
        self.held = self.take_out().held;
    }

    fn hold(&mut self, file_id: u64, session: u32, origin: f64) {
        let Some(live) = self.recording.as_ref() else {
            return;
        };
        if live.file_id != file_id || live.sound != (Sound::Live { session }) {
            return;
        }
        let origin = origin * f64::from(live.sample_rate) / BASELINE_HOP as f64;
        let tiles = Box::new(self.take_out());
        self.held = Some(Held { tiles, origin });
    }

    /// Draws the live tiles of the recording in the parts `missing` of the
    /// view.
    fn draw_held(
        &mut self,
        ctx: &CanvasRenderingContext2d,
        vg: &ViewportGeometry,
        missing: &[(f64, f64)],
        look: &Look,
    ) {
        let Some(Held { tiles, origin }) = self.held.as_mut() else {
            return;
        };
        let live = |col: f64| col + *origin;
        let vg = ViewportGeometry {
            vis_start: live(vg.vis_start),
            vis_end: live(vg.vis_end),
            data_start: live(vg.data_start),
            data_end: live(vg.data_end),
            ..*vg
        };
        let mut missing: Vec<(f64, f64)> = missing
            .iter()
            .map(|&(from, to)| (live(from).max(0.0), live(to)))
            .filter(|(from, to)| from < to)
            .collect();
        for lod in levels_from(vg.ideal_lod) {
            missing = tiles.draw_level(ctx, &vg, lod, &missing, look);
        }
    }

    fn use_recording(&mut self, recording: Recording, heard: Range<usize>, first_octave: usize) {
        self.held.take_if(|held| {
            let of = held.tiles.recording.as_ref().map(|r| r.file_id);
            of != Some(recording.file_id) || matches!(recording.sound, Sound::Live { .. })
        });
        let same_sound = self.recording.as_ref().is_some_and(|r| {
            let tuned = Recording {
                cents: r.cents,
                ..recording.clone()
            };
            *r == tuned
        });
        let retuned = self.recording.as_ref().map(|r| r.cents) != Some(recording.cents);
        let is_live = matches!(recording.sound, Sound::Live { .. });
        if !same_sound || (retuned && !is_live) {
            self.clear();
            self.first_octave = first_octave;
        } else if retuned || first_octave < self.first_octave {
            self.measure_again();
            self.first_octave = first_octave.min(self.first_octave);
        }
        self.recording = Some(recording);
        // The mic's buffer is emptied when a recording stops.
        self.heard = if heard.is_empty() {
            self.heard.end..self.heard.end
        } else {
            heard
        };
    }

    /// Measures all tiles of live sound again, for another tuning or more
    /// octaves. They are drawn as they were until then, and stay so where the
    /// sound is gone.
    fn measure_again(&mut self) {
        // What is being measured now is thrown away.
        self.generation = self.generation.wrapping_add(1);
        self.plans.clear();
        for (tile, _) in self.tiles.values_mut() {
            Rc::make_mut(tile).next = 0;
        }
    }

    fn is_live(&self) -> bool {
        self.recording
            .as_ref()
            .is_some_and(|r| matches!(r.sound, Sound::Live { .. }))
    }

    fn plan(&mut self, lod: u8) -> Option<Rc<NotePlan>> {
        let recording = self.recording.as_ref()?;
        let plan = self.plans.entry(lod).or_insert_with(|| {
            Rc::new(NotePlan::from_octave(
                recording.sample_rate,
                hop_of(lod),
                recording.cents,
                self.first_octave,
            ))
        });
        Some(plan.clone())
    }

    /// The columns of a level that can be measured now, counted from the start
    /// of the sound.
    fn columns(&mut self, lod: u8) -> Range<usize> {
        if !self.is_live() {
            return 0..display_column_count(self.heard.end, hop_of(lod));
        }
        let Some(plan) = self.plan(lod) else {
            return 0..0;
        };
        plan.first_after(self.heard.start)..plan.settled(self.heard.end)
    }

    /// The columns of a tile to measure next. `None` when it has all that
    /// there are.
    fn lacks(&mut self, (lod, tile): Key) -> Option<Range<usize>> {
        let next = self.tiles.get(&(lod, tile)).map(|(t, _)| t.next);
        if next.is_some() && !self.is_live() {
            return None;
        }
        let all = self.columns(lod);
        let first = tile * TILE_COLS;
        let from = all.start.max(first + next.unwrap_or(0)) - first;
        let to = all.end.saturating_sub(first).min(TILE_COLS);
        (from < to).then_some(from..to)
    }

    fn tile(&mut self, key: Key) -> Option<Rc<NoteTile>> {
        self.clock += 1;
        let clock = self.clock;
        let (tile, used) = self.tiles.get_mut(&key)?;
        *used = clock;
        Some(tile.clone())
    }

    /// Puts the levels of some columns in a tile.
    fn put(&mut self, key: Key, at: Range<usize>, levels: Vec<f32>) {
        if !self.is_live() {
            self.insert(key, NoteTile::new(at.len(), levels));
            return;
        }
        let rows = levels.len() / at.len().max(1);
        let mut tile = match self.tiles.remove(&key) {
            Some((tile, _)) => Rc::try_unwrap(tile).unwrap_or_else(|t| (*t).clone()),
            None => NoteTile::silent(TILE_COLS, rows),
        };
        tile.put(at, &levels);
        self.insert(key, tile);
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
    /// level `lod`: the maximum over [`LOUDEST_REACH`], made smooth. For live
    /// sound only the columns before it count, so that the brightness stays the
    /// same when more sound comes.
    fn loudest_around(&self, lod: u8, first: usize, cols: usize, look: &NoteLook) -> Vec<f32> {
        let reach = (LOUDEST_REACH * lod_ratio(lod)) as usize;
        let smooth = reach / 2;
        let margin = reach + smooth;
        let before = if self.is_live() { 2 * margin } else { margin };
        // Below every level where nothing is measured.
        let each: Vec<f32> = (0..cols + 2 * margin)
            .map(|i| {
                let col = (first + i).checked_sub(before)?;
                let (tile, _) = self.tiles.get(&(lod, col / TILE_COLS))?;
                let at = col % TILE_COLS;
                (at < tile.end()).then(|| tile.loudest_at(at, look.first_octave, look.octaves))
            })
            .map(|level| level.unwrap_or(f32::NEG_INFINITY))
            .collect();
        let most: Vec<f32> = each
            .windows(2 * reach + 1)
            .map(|w| w.iter().copied().fold(f32::NEG_INFINITY, f32::max))
            .collect();
        most.windows(2 * smooth + 1)
            .map(|w| {
                let (sum, n) = w
                    .iter()
                    .filter(|level| level.is_finite())
                    .fold((0.0, 0), |(sum, n), level| (sum + level, n + 1));
                if n == 0 {
                    SILENT_DB
                } else {
                    sum / n as f32
                }
            })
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
        let next = (!self.is_live()).then_some(at + 1);
        let beside = [at.checked_sub(1), Some(at), next].map(|t| {
            t.and_then(|t| self.tiles.get(&(from, t)))
                .map_or(0, |(t, _)| t.version)
        });
        let notes = &look.notes;
        // As bright as the live tiles beside it, if there are any.
        let held = self.held.as_ref().map(|h| &h.tiles.loudest);
        let loudest = std::iter::once(&self.loudest)
            .chain(held)
            .flat_map(|l| l.iter().skip(notes.first_octave).take(notes.octaves))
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
            version: tile.version,
            beside: (from, beside),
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
        let col_secs = self.recording.as_ref().map_or(0.0, |r| {
            (hop_of(key.0) * join) as f64 / f64::from(r.sample_rate)
        });
        let rgba = note_picture(levels, cols, col_secs, &full, notes);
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

    /// The next columns to measure.
    fn next(&mut self) -> Option<(Key, Range<usize>)> {
        let wanted = std::mem::take(&mut self.wanted);
        let next = wanted.iter().find_map(|&key| Some((key, self.lacks(key)?)));
        self.wanted = wanted;
        next
    }

    /// The parts of a tile that are measured, in baseline columns.
    fn parts(&self, (lod, tile): Key) -> Vec<(f64, f64)> {
        let Some((t, _)) = self.tiles.get(&(lod, tile)) else {
            return Vec::new();
        };
        let at = |col: usize| (tile * TILE_COLS + col) as f64 / lod_ratio(lod);
        t.done
            .iter()
            .map(|d| {
                // The last column of a file can be a part of a baseline one.
                let end = if d.end == t.cols { TILE_COLS } else { d.end };
                (at(d.start), at(end))
            })
            .collect()
    }

    /// Draws what one level has of the parts `missing` of the view, and
    /// returns the parts that it does not have. Both are in baseline columns.
    fn draw_level(
        &mut self,
        ctx: &CanvasRenderingContext2d,
        vg: &ViewportGeometry,
        lod: u8,
        missing: &[(f64, f64)],
        look: &Look,
    ) -> Vec<(f64, f64)> {
        let mut still = Vec::new();
        for &(from, to) in missing {
            let mut at = from;
            let (first, last) = tiles_over(lod, from, to);
            for tile in first..=last {
                for (start, end) in self.parts((lod, tile)) {
                    let (start, end) = (start.max(at), end.min(to));
                    if end <= start || !self.draw_tile(ctx, vg, (lod, tile), (start, end), look) {
                        continue;
                    }
                    if start > at {
                        still.push((at, start));
                    }
                    at = end;
                }
            }
            if to > at {
                still.push((at, to));
            }
        }
        still
    }
}

/// The levels to draw in a view for which `ideal` is best, the best first.
fn levels_from(ideal: u8) -> impl Iterator<Item = u8> {
    std::iter::once(ideal)
        .chain((0..ideal).rev())
        .chain(ideal + 1..=FINEST)
}

fn hop_of(lod: u8) -> usize {
    LOD_CONFIGS[lod as usize].hop_size
}

/// What there is of the sound on screen: the file's samples, or those in the
/// mic's buffer, counted from the start of the session.
fn sound_of(state: AppState, file: &LoadedFile) -> (Sound, Range<usize>) {
    if state.live_view_shown() {
        let session = state.mic.processing_gen().get_untracked();
        let start = live_ring_base() as usize;
        let len = with_live_samples(state.is_tauri, <[f32]>::len);
        return (Sound::Live { session }, start..start + len);
    }
    let sound = Sound::File {
        key: FileKey::of(file),
        channels: state.viewmode.channel_view().get_untracked(),
    };
    (sound, 0..file.audio.source.total_samples() as usize)
}

/// Draws the part of a recording in view and asks for the tiles it lacks. True
/// when it has all that there are of the level for this zoom.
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
    let (sound, heard) = sound_of(state, file);
    let live = matches!(sound, Sound::Live { .. });
    // Before a file has been looked at, the tuning of its rows is not known.
    let measurable = match &sound {
        Sound::File { key, .. } => note_fit::was_looked_at(key),
        Sound::Live { .. } => true,
    };
    let first_octave = match sound {
        Sound::File { .. } => 0,
        Sound::Live { session } => {
            note_fit::listen(state, file, session, heard.clone());
            // The Auto range can get lower octaves later. Their sound could be
            // gone then.
            match state.chroma.range().get_untracked() {
                ChromaRange::Auto => note_fit::searched(file.audio.sample_rate).start,
                _ => look.notes.first_octave,
            }
        }
    };
    let recording = Recording {
        file_id: file.id,
        sound,
        sample_rate: file.audio.sample_rate,
        cents: look.notes.cents,
    };

    let (ready, start_work) = TILES.with(|t| {
        let mut t = t.borrow_mut();
        t.use_recording(recording, heard, first_octave);
        let total_cols = display_column_count(t.heard.end, BASELINE_HOP);
        let vg = ViewportGeometry::new(cw, ch, total_cols, scroll_col, zoom, 0.0, 1.0);
        // New live sound is measured also when the view is at older sound, or
        // it could be gone before the view gets there.
        let newest = |lod: u8| {
            (
                lod,
                (total_cols as f64 * lod_ratio(lod)) as usize / TILE_COLS,
            )
        };
        let Some(mut vg) = vg else {
            return (true, false);
        };
        let ideal = vg.ideal_lod.min(FINEST);
        vg.ideal_lod = ideal;
        vg.ratio = lod_ratio(ideal);
        (vg.first_tile, vg.last_tile) = tiles_over(ideal, vg.data_start, vg.data_end);

        t.wanted = if measurable {
            wanted(&vg, |lod| {
                display_column_count(t.heard.end, hop_of(lod)).div_ceil(TILE_COLS)
            })
        } else {
            Vec::new()
        };
        if live {
            for lod in [ideal, ideal.min(LOD_BASELINE)] {
                let (lod, last) = newest(lod);
                // The one before it can lack its last columns.
                for tile in [Some(last), last.checked_sub(1)].into_iter().flatten() {
                    t.wanted.retain(|k| *k != (lod, tile));
                    t.wanted.insert(0, (lod, tile));
                }
            }
        }
        let mut missing = vec![(vg.data_start, vg.data_end)];
        for lod in levels_from(ideal) {
            missing = t.draw_level(ctx, &vg, lod, &missing, look);
            if missing.is_empty() {
                break;
            }
        }
        let ready = (vg.first_tile..=vg.last_tile).all(|tile| t.lacks((ideal, tile)).is_none());
        if ready {
            t.held = None;
        } else {
            t.draw_held(ctx, &vg, &missing, look);
        }
        let start_work = t.next().is_some() && !t.working;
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
            let next = t.next();
            t.working = next.is_some();
            next.map(|(key, cols)| (key, cols, t.generation))
        });
        let Some((key, cols, generation)) = next else {
            return;
        };
        let levels = make(state, key, cols.clone(), generation).await;
        let made = TILES.with(|t| {
            let mut t = t.borrow_mut();
            match levels {
                Some(levels) if t.generation == generation => {
                    t.put(key, cols, levels);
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

/// Reads and measures some columns of a tile. `None` when they can't be read or
/// are no longer wanted.
async fn make(state: AppState, key: Key, cols: Range<usize>, generation: u32) -> Option<Vec<f32>> {
    let (lod, tile) = key;
    let (recording, heard, plan) = TILES.with(|t| {
        let mut t = t.borrow_mut();
        Some((t.recording.clone()?, t.heard.clone(), t.plan(lod)?))
    })?;
    let hop = hop_of(lod);
    let first = tile * TILE_COLS + cols.start;
    let read = plan.samples_for(first, cols.len(), heard.end);
    let samples = match recording.sound {
        Sound::Live { .. } => live_samples(state, read.clone()),
        Sound::File { channels, .. } => {
            let (target, audio) = state.library.files().with_untracked(|files| {
                let file = files.iter().find(|f| f.id == recording.file_id)?;
                Some((DcTarget::of(file), file.audio.clone()))
            })?;
            let source = audio.source.as_ref();
            let dc = display_dc::offset(target, source, channels).await?;
            let mut samples = streaming_source::read_region_ready(
                source,
                channels,
                read.start as u64,
                read.len(),
            )
            .await?;
            display_dc::subtract_dc(&mut samples, dc);
            samples
        }
    };

    let mut run = plan.run(samples, first * hop - read.start, cols.len());
    loop {
        let slice = next_other_slice().await;
        if !still_wanted(key, generation) {
            return None;
        }
        let end = now_ms() + slice;
        while now_ms() < end {
            if !run.step() {
                let levels = run.into_picture();
                if let (true, Sound::File { key, .. }) = (lod <= LOD_BASELINE, recording.sound) {
                    note_fit::hear(key, &levels, cols.len(), hop);
                }
                return Some(levels);
            }
        }
    }
}

/// Samples of the live sound, silent where the mic's buffer does not have them.
pub fn live_samples(state: AppState, read: Range<usize>) -> Vec<f32> {
    let base = live_ring_base() as usize;
    with_live_samples(state.is_tauri, |ring| {
        read.map(|i| i.checked_sub(base).and_then(|i| ring.get(i)))
            .map(|s| s.copied().unwrap_or(0.0))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_that_touch_are_joined() {
        let mut done = Vec::new();
        for (new, all) in [
            (16..32, vec![16..32]),
            (32..48, vec![16..48]),
            (64..80, vec![16..48, 64..80]),
            (0..8, vec![0..8, 16..48, 64..80]),
            // Measured again.
            (24..40, vec![0..8, 16..48, 64..80]),
            (40..72, vec![0..8, 16..80]),
            (0..256, vec![0..256]),
        ] {
            add_range(&mut done, new);
            assert_eq!(done, all);
        }
    }

    fn live(cents: f32) -> Recording {
        Recording {
            file_id: 1,
            sound: Sound::Live { session: 1 },
            sample_rate: 48_000,
            cents,
        }
    }

    #[test]
    fn live_tiles_are_kept_until_they_are_measured_again() {
        const KEY: Key = (LOD_BASELINE, 0);
        let secs = |s: usize| s * 48_000;
        let mut t = Tiles::default();
        t.use_recording(live(0.0), 0..secs(10), 1);
        assert_eq!(t.lacks(KEY), Some(0..TILE_COLS));
        let rows = 10 * ROWS_PER_OCTAVE;
        t.put(KEY, 0..TILE_COLS, vec![-20.0; rows * TILE_COLS]);
        assert_eq!(t.lacks(KEY), None);
        // A higher first octave changes nothing.
        t.use_recording(live(0.0), 0..secs(10), 3);
        assert_eq!((t.lacks(KEY), t.first_octave), (None, 1));

        // Another tuning. The sound of the first second is gone.
        let before = t.generation;
        t.use_recording(live(30.0), secs(1)..secs(11), 1);
        assert_ne!(t.generation, before);
        assert_eq!(t.parts(KEY), [(0.0, TILE_COLS as f64)]);
        let again = t.lacks(KEY).unwrap();
        assert!(again.start > 48_000 / BASELINE_HOP && again.end == TILE_COLS);
        t.put(KEY, again.clone(), vec![-40.0; rows * again.len()]);
        let tile = t.tile(KEY).unwrap();
        assert_eq!(tile.loudest_at(0, 0, 10), -20.0);
        assert_eq!(tile.loudest_at(again.start, 0, 10), -40.0);
        assert_eq!(
            (tile.done.clone(), t.lacks(KEY)),
            (vec![0..TILE_COLS], None)
        );

        // The buffer is empty after the recording: the tiles stay.
        t.use_recording(live(20.0), 0..0, 1);
        assert_eq!(t.lacks(KEY), None);
        assert_eq!(t.parts(KEY).len(), 1);
    }

    #[test]
    fn live_tiles_are_held_for_their_own_recording_only() {
        let held = |file_id, session, next: Recording| {
            let mut t = Tiles::default();
            t.use_recording(live(0.0), 0..480_000, 1);
            let levels = vec![-20.0; ROWS_PER_OCTAVE * TILE_COLS];
            t.put((LOD_BASELINE, 0), 0..TILE_COLS, levels);
            t.hold(file_id, session, 2.0);
            t.use_recording(next, 0..480_000, 0);
            t.held.map(|h| (h.tiles.tiles.len(), h.origin))
        };
        let file = |file_id| Recording {
            file_id,
            sound: Sound::File {
                key: FileKey::of_nothing(),
                channels: ChannelView::MonoMix,
            },
            ..live(0.0)
        };
        assert_eq!(held(1, 1, file(1)), Some((1, 187.5)));
        // Another entry or session, another file open, or live sound again.
        assert_eq!(held(2, 1, file(2)), None);
        assert_eq!(held(1, 2, file(1)), None);
        assert_eq!(held(1, 1, file(2)), None);
        assert_eq!(held(1, 1, live(0.0)), None);
    }

    #[test]
    fn the_tiles_of_another_session_are_thrown_away() {
        let mut t = Tiles::default();
        t.use_recording(live(0.0), 0..480_000, 1);
        let levels = vec![-20.0; ROWS_PER_OCTAVE * TILE_COLS];
        t.put((LOD_BASELINE, 0), 0..TILE_COLS, levels);
        let next = Recording {
            sound: Sound::Live { session: 2 },
            ..live(0.0)
        };
        t.use_recording(next, 0..480_000, 1);
        assert!(t.tiles.is_empty());
    }
}
