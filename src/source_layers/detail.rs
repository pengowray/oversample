//! Source layers drawn with the spectrogram's detail, when zoomed in.
//!
//! The network gives one column for each [`HOP`] (128) samples. In a steep
//! call a column's line is a bar over every frequency the call passed in
//! that time, so when a column is many pixels wide the line looks like
//! stairs. The spectrogram tiles on screen then have 4 to 128 columns in the
//! same time. Here each such tile gets a picture of the layers of its own,
//! as fine as the tile:
//!
//! - Lines and Transients: the network says which frequencies have a line
//!   and how bright it is, and the spectrogram says when. In each row
//!   (frequency) the layer is kept where the spectrogram is within
//!   [`FULL_DB`] to [`GONE_DB`] of its loudest level [`REACH`] samples each
//!   way. Where a row has no clear peak in that time ([`PEAK_DB`]), as in a
//!   steady tone, noise, or an FFT size that smears the call, the network's
//!   picture is used as it is.
//! - That is done only for the network's lines that move on to other
//!   frequencies from column to column ([`super::moving`]). Clicks and very
//!   short calls have no stairs, so they stay as the network gives them.
//! - Echo: not brighter just before a louder peak than it was 2 network
//!   columns earlier. The network's echo starts about a column before the
//!   sound it belongs to, and the thinner line no longer hides that.
//!
//! "Sharpen when zoomed in" in the View menu ([`super::DetailFrom`]) turns all of it off.
//!
//! The numbers were chosen on pictures of bat calls of 5 species.

use super::cache::{self, rgba_canvas};
use super::moving;
use super::overlay::{compose, strength, Placement};
use super::{Quality, Strengths};
use super::{HOP, SOURCE_LAYERS_COUNT, SOURCE_LAYERS_ROWS, TILE_COLUMNS, TILE_SAMPLES};
use crate::audio::source::ChannelView;
use crate::canvas::tile_cache::{self, LOD_CONFIGS, TILE_COLS};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

pub mod resonators;

/// Samples before and after a cell in which its row's loudest level is
/// looked for. A line can be drawn up to 2 network columns (256 samples)
/// from the call, so a shorter reach would miss the call there and take the
/// noise for the peak.
const REACH: usize = 320;
/// A line is full within this many dB of the peak, and gone at [`GONE_DB`].
const FULL_DB: f32 = 3.0;
const GONE_DB: f32 = 10.0;
/// How far a row's peak is over its mean level, in dB, where the
/// spectrogram's detail starts to be used and where only it is used.
const PEAK_DB: (f32, f32) = (8.0, 14.0);
/// How far a cell is under a louder peak that comes after it, in dB, where
/// Echo starts to be reduced and where it is reduced fully.
const BEFORE_PEAK_DB: (f32, f32) = (8.0, 20.0);

/// Pictures kept besides those of the current frame. One is 1 MB or less.
const KEPT_PICTURES: usize = 48;

/// The level of detail whose tiles are on screen at `zoom`, when they have
/// more columns than the network.
pub fn lod(zoom: f64) -> Option<u8> {
    let lod = tile_cache::select_lod(zoom);
    (hop(lod) < HOP as usize).then_some(lod)
}

fn hop(lod: u8) -> usize {
    LOD_CONFIGS[usize::from(lod)].hop_size
}

/// Columns beside a tile that its picture depends on.
fn margin(hop: usize) -> usize {
    // The peak's reach, and half of it again for the smoothed contrast.
    (REACH + REACH / 2).div_ceil(hop)
}

/// Tiles on each side of a tile that its picture depends on.
pub fn tiles_beside(lod: u8) -> usize {
    margin(hop(lod)).div_ceil(TILE_COLS)
}

/// 0 at `from`, 1 at `to`, smooth between.
fn step(x: f32, from: f32, to: f32) -> f32 {
    let u = ((x - from) / (to - from)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// `out[i]` = the largest of `x[i - before ..= i + after]`, as far as `x`
/// goes.
fn sliding_max(x: &[f32], before: usize, after: usize, order: &mut Vec<usize>, out: &mut Vec<f32>) {
    out.clear();
    // Places of falling values: the first one still in reach is the largest.
    order.clear();
    let mut head = 0;
    let mut next = 0;
    for i in 0..x.len() {
        while next < x.len() && next <= i + after {
            while order.len() > head && x[order[order.len() - 1]] <= x[next] {
                order.pop();
            }
            order.push(next);
            next += 1;
        }
        while order[head] + before < i {
            head += 1;
        }
        out.push(x[order[head]]);
    }
}

/// `out[i]` = the mean of `x[i - half ..= i + half]`, as far as `x` goes.
fn sliding_mean(x: &[f32], half: usize, sums: &mut Vec<f64>, out: &mut Vec<f32>) {
    sums.clear();
    sums.push(0.0);
    let mut sum = 0.0f64;
    for &v in x {
        sum += f64::from(v);
        sums.push(sum);
    }
    out.clear();
    out.extend((0..x.len()).map(|i| {
        let from = i.saturating_sub(half);
        let to = (i + half + 1).min(x.len());
        ((sums[to] - sums[from]) / (to - from) as f64) as f32
    }));
}

/// The spectrogram's levels round one tile, in dB.
pub(super) struct Levels {
    /// Rows from 0 Hz to half the sample rate, both included.
    rows: usize,
    cols: usize,
    /// Row by row, the lowest frequency first.
    db: Vec<f32>,
    /// Where the tile's first column is, and how many columns it has.
    start: usize,
    width: usize,
}

impl Levels {
    /// The levels of a picture with nothing on either side of it.
    pub(super) fn new(rows: usize, cols: usize, db: Vec<f32>) -> Self {
        Self {
            rows,
            cols,
            db,
            start: 0,
            width: cols,
        }
    }
}

/// The network's columns round one tile.
pub(super) struct Columns {
    /// The first column's number, counted from the start of the file.
    from: i64,
    count: usize,
    /// Picture by picture, row by row (0 Hz first), `count` columns each.
    data: Vec<u8>,
}

impl Columns {
    /// The columns that a tile of `samples` samples from `first` needs:
    /// those [`Columns::near`] gives, and [`moving::CONTEXT`] more each side.
    fn range(first: i64, samples: usize) -> (i64, usize) {
        (
            first.div_euclid(HOP as i64) - 3 - moving::CONTEXT as i64,
            samples.div_ceil(HOP as usize) + 7 + 2 * moving::CONTEXT,
        )
    }

    /// The columns that a picture of `samples` samples from `first` needs, and
    /// the numbers of those that are computed: the others are copies of the
    /// nearest one.
    pub(super) fn of(
        first: f64,
        samples: f64,
        with_packed: &dyn Fn(u64, &mut dyn FnMut(&[u8])) -> bool,
    ) -> (Self, Range<i64>) {
        // One more, for a picture that starts inside a column.
        let samples = samples.ceil() as usize + HOP as usize;
        let (from, count) = Self::range(first.floor() as i64, samples);
        let mut columns = Self {
            from,
            count,
            data: vec![0u8; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * count],
        };
        let tile = |column: i64| column.div_euclid(TILE_COLUMNS as i64);
        let mut have = (count, 0);
        for t in tile(from).max(0)..=tile(from + count as i64 - 1) {
            if with_packed(t as u64, &mut |packed| columns.add(t, packed)) {
                let start = t * TILE_COLUMNS as i64 - from;
                let end = (start + TILE_COLUMNS as i64).clamp(0, count as i64);
                have = (have.0.min(start.max(0) as usize), have.1.max(end as usize));
            }
        }
        columns.extend_from(have);
        (columns, from + have.0 as i64..from + have.1 as i64)
    }

    /// The first column's number, counted from the start of the file.
    pub(super) fn first(&self) -> i64 {
        self.from
    }

    /// The part of `row` (one value for each column) that the tile's cells
    /// are between: from 3 columns before the tile to 4 after it.
    fn near<'a>(&self, row: &'a [u8]) -> &'a [u8] {
        &row[moving::CONTEXT..self.count - moving::CONTEXT]
    }

    /// Copies in network tile `tile` from its packed pictures.
    fn add(&mut self, tile: i64, packed: &[u8]) {
        let first = tile * TILE_COLUMNS as i64;
        let plane = SOURCE_LAYERS_ROWS * TILE_COLUMNS;
        for (start, run) in cache::kept_runs(packed) {
            let (mut at, mut rest) = (start, run);
            while !rest.is_empty() {
                let (layer, row) = (at / plane, at % plane / TILE_COLUMNS);
                if layer >= SOURCE_LAYERS_COUNT {
                    break;
                }
                let col = at % TILE_COLUMNS;
                let (part, tail) = rest.split_at((TILE_COLUMNS - col).min(rest.len()));
                // Where the part falls in these columns, cut to them.
                let to = first + col as i64 - self.from;
                let skip = (-to).clamp(0, part.len() as i64) as usize;
                let room = (self.count as i64 - to).clamp(0, part.len() as i64) as usize;
                if skip < room {
                    let row_at = (layer * SOURCE_LAYERS_ROWS + row) * self.count;
                    let to = row_at + (to + skip as i64) as usize;
                    self.data[to..to + room - skip].copy_from_slice(&part[skip..room]);
                }
                at += part.len();
                rest = tail;
            }
        }
    }

    /// Fills the columns outside `have` (first and past the last) with the
    /// nearest one inside.
    fn extend_from(&mut self, have: (usize, usize)) {
        let (from, to) = have;
        if from >= to || (from == 0 && to >= self.count) {
            return;
        }
        for row in self.data.chunks_exact_mut(self.count) {
            let (first, last) = (row[from], row[to - 1]);
            row[..from].fill(first);
            row[to..].fill(last);
        }
    }

    pub(super) fn row(&self, layer: usize, row: usize) -> &[u8] {
        let at = (layer * SOURCE_LAYERS_ROWS + row) * self.count;
        &self.data[at..at + self.count]
    }
}

/// Each shown layer's strength ([`strength`]) for the cells of a tile that
/// starts at sample `first` and has `hop` samples in each, top row first, with
/// the strongest of `row_pool` rows in each row. Only the network's rows `rows`
/// (from 0 Hz) are worked out.
///
/// Between two network columns it is the strength that is blended, as the
/// browser does when it draws the network's own pictures. The brightness
/// would give faint areas hard edges: its step from 0 to 1 of 255 can be
/// seen.
pub(super) fn refine(
    levels: &Levels,
    columns: &Columns,
    first: f64,
    hop: f64,
    shown: [bool; SOURCE_LAYERS_COUNT],
    row_pool: usize,
    rows: Range<usize>,
) -> [Vec<u8>; SOURCE_LAYERS_COUNT] {
    const ECHO: usize = super::Layer::Echo as usize;
    let width = levels.width;
    let mut out: [Vec<u8>; SOURCE_LAYERS_COUNT] = Default::default();
    for (out, shown) in out.iter_mut().zip(shown) {
        if shown {
            *out = vec![0u8; width * (SOURCE_LAYERS_ROWS / row_pool)];
        }
    }
    // Each cell's place between two of the near network columns. Column j is
    // centred on sample j * HOP.
    let near_from = columns.from + moving::CONTEXT as i64;
    let places: Vec<(usize, f32)> = (0..width)
        .map(|c| {
            let sample = first + (c as f64 + 0.5) * hop;
            let at = sample / HOP as f64 - near_from as f64;
            (at as usize, at.fract() as f32)
        })
        .collect();
    let strengths: [[f32; 256]; SOURCE_LAYERS_COUNT] = std::array::from_fn(|layer| {
        std::array::from_fn(|v| 255.0 * strength(layer, v as f32 / 255.0))
    });
    let between = |layer: usize, row: &[u8], i: usize, f: f32| {
        let of = |v: u8| strengths[layer][usize::from(v)];
        of(row[i]) * (1.0 - f) + of(row[i + 1]) * f
    };
    let reach = (REACH as f64 / hop) as usize;
    let (mut top, mut mean, mut ahead) = (Vec::new(), Vec::new(), Vec::new());
    let (mut over, mut peaked) = (Vec::new(), Vec::new());
    let (mut order, mut sums) = (Vec::new(), Vec::new());
    let mut wide = vec![0u8; columns.near(columns.row(0, 0)).len()];
    let moving = moving::weights(&columns.data, columns.count);
    for row in rows {
        let used: [bool; SOURCE_LAYERS_COUNT] = std::array::from_fn(|i| {
            shown[i] && columns.near(columns.row(i, row)).iter().any(|&v| v > 0)
        });
        if !used.contains(&true) {
            continue;
        }
        let at = (SOURCE_LAYERS_ROWS - 1 - row) / row_pool * width;
        let moving = columns.near(&moving[row * columns.count..][..columns.count]);
        if moving.iter().all(|&v| v == 0) {
            for layer in (0..SOURCE_LAYERS_COUNT).filter(|&i| used[i]) {
                let own = columns.near(columns.row(layer, row));
                let cells = &mut out[layer][at..at + width];
                for (cell, &(i, f)) in cells.iter_mut().zip(&places) {
                    *cell = (*cell).max((between(layer, own, i, f) + 0.5) as u8);
                }
            }
            continue;
        }
        let level_row = (row * (levels.rows - 1) + SOURCE_LAYERS_ROWS / 2) / SOURCE_LAYERS_ROWS;
        let db = &levels.db[level_row * levels.cols..(level_row + 1) * levels.cols];
        sliding_max(db, reach, reach, &mut order, &mut top);
        sliding_mean(db, reach, &mut sums, &mut mean);
        over.clear();
        over.extend(top.iter().zip(&mean).map(|(t, m)| t - m));
        sliding_mean(&over, reach / 2, &mut sums, &mut peaked);
        if used[ECHO] {
            sliding_max(db, 0, 2 * reach, &mut order, &mut ahead);
        }
        for layer in 0..SOURCE_LAYERS_COUNT {
            if !used[layer] {
                continue;
            }
            let own = columns.near(columns.row(layer, row));
            for (j, w) in wide.iter_mut().enumerate() {
                let near = &own[j.saturating_sub(1)..(j + 2).min(own.len())];
                *w = near.iter().copied().max().unwrap_or(0);
            }
            let cells = &mut out[layer][at..at + width];
            for (c, (cell, &(i, f))) in cells.iter_mut().zip(&places).enumerate() {
                let at = levels.start + c;
                let plain = between(layer, own, i, f);
                let moves = f32::from(moving[i]) * (1.0 - f) + f32::from(moving[i + 1]) * f;
                let detail = step(peaked[at], PEAK_DB.0, PEAK_DB.1) * moves / 255.0;
                let v = if layer == ECHO {
                    let under = step(ahead[at] - db[at], BEFORE_PEAK_DB.0, BEFORE_PEAK_DB.1);
                    let held = plain.min(between(layer, own, i - 2, f));
                    plain + (held - plain) * detail * under
                } else {
                    let kept = 1.0 - step(top[at] - db[at], FULL_DB, GONE_DB);
                    plain + (between(layer, &wide, i, f) * strength(layer, kept) - plain) * detail
                };
                *cell = (*cell).max((v + 0.5) as u8);
            }
        }
    }
    out
}

/// A file as the network saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sound {
    pub file_id: u64,
    pub view: ChannelView,
    pub total: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PictureKey {
    sound: Sound,
    lod: u8,
    tile: usize,
    shown: [bool; SOURCE_LAYERS_COUNT],
    row_pool: usize,
}

struct Picture {
    canvas: HtmlCanvasElement,
    width: usize,
    /// The spectrogram tiles and network tiles it was made from, one bit
    /// each, and one more for each network tile of the best quality. It is made
    /// again when there are more of them.
    from: u32,
    /// It is made again for others.
    strengths: Strengths,
    frame: u64,
}

#[derive(Default)]
struct Pictures {
    kept: HashMap<PictureKey, Picture>,
    frame: u64,
}

thread_local! {
    static PICTURES: RefCell<Pictures> = RefCell::new(Pictures::default());
}

/// Forgets the pictures: the spectrogram tiles or the network's tiles they
/// were made from are gone.
pub fn clear() {
    resonators::clear();
    PICTURES.with(|p| p.borrow_mut().kept.clear());
}

/// Forgets the pictures of file `file_id`, which was closed.
pub fn clear_file(file_id: u64) {
    PICTURES.with_borrow_mut(|p| p.kept.retain(|key, _| key.sound.file_id != file_id));
}

/// Runs a function on a network tile's packed pictures, if it is computed.
/// Says which quality they have.
pub type WithPacked<'a> = &'a dyn Fn(u64, &mut dyn FnMut(&[u8])) -> Option<Quality>;

/// The tile's picture, made or made again when it has to be and `make` is
/// true. `Err(true)` when it could be made, and `Err(false)` when the
/// spectrogram tile or the network's tile is missing. The second part of
/// `Ok` is true when the picture should be made again.
fn picture(
    key: PictureKey,
    strengths: Strengths,
    with_packed: WithPacked,
    make: bool,
) -> Result<(HtmlCanvasElement, usize, bool), bool> {
    let hop = hop(key.lod);
    let beside = tiles_beside(key.lod);
    let first = (key.tile * TILE_COLS * hop) as u64;
    let has = |tile: usize| tile_cache::get_tile(key.sound.file_id, key.lod, tile).is_some();
    if !has(key.tile) {
        return Err(false);
    }
    // The spectrogram tiles in one stretch round this one.
    let before = (1..=beside)
        .take_while(|&n| n <= key.tile && has(key.tile - n))
        .count();
    let after = (1..=beside).take_while(|&n| has(key.tile + n)).count();
    let (from, count) = Columns::range(first as i64, TILE_COLS * hop);
    let network = |column: i64| column.div_euclid(TILE_COLUMNS as i64);
    let own = (first / TILE_SAMPLES) as i64;
    let network_tiles = network(from)..=network(from + count as i64 - 1);
    let mut columns = Columns {
        from,
        count,
        data: Vec::new(),
    };
    let mut have = (count, 0);
    let mut bits = 0u32;
    let mut best = 0u32;
    for (n, tile) in network_tiles.clone().enumerate() {
        let quality = u64::try_from(tile)
            .ok()
            .and_then(|t| with_packed(t, &mut |_| {}));
        if let Some(quality) = quality {
            bits |= 1 << n;
            best |= u32::from(quality == Quality::Best) << (24 + n);
            let start = tile * TILE_COLUMNS as i64 - from;
            have.0 = have.0.min(start.max(0) as usize);
            have.1 = have
                .1
                .max((start + TILE_COLUMNS as i64).clamp(0, count as i64) as usize);
        } else if tile == own {
            return Err(false);
        }
    }
    let made_from = bits | best | 1 << (8 + before) | 1 << (16 + after);
    let better = |old: u32| {
        let side = |v: u32, shift: u32| (v >> shift & 0xff).checked_ilog2().unwrap_or(0);
        (bits | best) & !old != 0
            || side(made_from, 8) > side(old, 8)
            || side(made_from, 16) > side(old, 16)
    };
    let old = PICTURES.with(|p| {
        let mut p = p.borrow_mut();
        let frame = p.frame;
        p.kept.get_mut(&key).map(|old| {
            old.frame = frame;
            let again = better(old.from) || old.strengths != strengths;
            (old.canvas.clone(), old.width, again)
        })
    });
    match old {
        Some((canvas, width, false)) => return Ok((canvas, width, false)),
        Some((canvas, width, true)) if !make => return Ok((canvas, width, true)),
        None if !make => return Err(true),
        _ => {}
    }

    columns.data = vec![0u8; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * count];
    for tile in network_tiles {
        if tile >= 0 {
            with_packed(tile as u64, &mut |packed| columns.add(tile, packed));
        }
    }
    columns.extend_from(have);
    let borrow = |tile: usize, f: &mut dyn FnMut(&[f32], usize, usize)| {
        tile_cache::borrow_tile(key.sound.file_id, key.lod, tile, |t| whole(t, f)) == Some(true)
    };
    let levels = levels(&borrow, key.tile, margin(hop), before, after).ok_or(false)?;
    let width = levels.width;
    let values = refine(
        &levels,
        &columns,
        first as f64,
        hop as f64,
        key.shown,
        key.row_pool,
        0..SOURCE_LAYERS_ROWS,
    );
    let rows = SOURCE_LAYERS_ROWS / key.row_pool;
    let rgba = compose(&values, strengths, width * rows, |_, v| v);
    let canvas = rgba_canvas(&rgba, width as u32, rows as u32).ok_or(false)?;
    PICTURES.with(|p| {
        let mut p = p.borrow_mut();
        let frame = p.frame;
        let picture = Picture {
            canvas: canvas.clone(),
            width,
            from: made_from,
            strengths,
            frame,
        };
        p.kept.insert(key, picture);
        while p.kept.len() > KEPT_PICTURES {
            let oldest = p
                .kept
                .iter()
                .filter(|(_, old)| old.frame != frame)
                .min_by_key(|(_, old)| old.frame)
                .map(|(k, _)| *k);
            match oldest {
                Some(k) => p.kept.remove(&k),
                None => break,
            };
        }
    });
    Ok((canvas, width, false))
}

/// Runs `f` on a tile's levels, its width and its height, if it has them all.
fn whole(t: &tile_cache::Tile, f: &mut dyn FnMut(&[f32], usize, usize)) -> bool {
    let r = &t.rendered;
    let (w, h) = (r.width as usize, r.height as usize);
    let whole = w > 0 && h > 1 && r.db_data.len() == w * h;
    if whole {
        f(&r.db_data, w, h);
    }
    whole
}

/// Runs a function on a tile's levels, as [`whole`] does.
type Borrow<'a> = &'a dyn Fn(usize, &mut dyn FnMut(&[f32], usize, usize)) -> bool;

/// The levels of tile `own` and of up to `margin` columns on each side of it,
/// from `before` tiles before it and `after` tiles after it.
fn levels(
    borrow: Borrow,
    own: usize,
    margin: usize,
    before: usize,
    after: usize,
) -> Option<Levels> {
    let (mut width, mut rows) = (0, 0);
    if !borrow(own, &mut |_, w, h| (width, rows) = (w, h)) {
        return None;
    }
    let start = margin.min(before * TILE_COLS);
    // A tile with fewer columns is the file's last.
    let room = if width == TILE_COLS { margin } else { 0 };
    let mut cols = start + width;
    let mut last = after;
    if room > 0 {
        let mut more = 0;
        for n in 1..=after {
            let mut w2 = 0;
            if !borrow(own + n, &mut |_, w, h| w2 = if h == rows { w } else { 0 }) || w2 == 0 {
                last = n - 1;
                break;
            }
            more += w2;
        }
        cols += more.min(room);
    } else {
        last = 0;
    }
    let mut db = vec![f32::NEG_INFINITY; rows * cols];
    for tile in own - before..=own + last {
        // The tile's first column, counted from the first one kept.
        let to = (tile as i64 - own as i64) * TILE_COLS as i64 + start as i64;
        let ok = borrow(tile, &mut |data, w, h| {
            if h != rows {
                return;
            }
            let skip = (-to).clamp(0, w as i64) as usize;
            let end = (cols as i64 - to).clamp(0, w as i64) as usize;
            if skip >= end {
                return;
            }
            let to = (to + skip as i64) as usize;
            for (y, line) in data.chunks_exact(w).enumerate() {
                let at = (rows - 1 - y) * cols + to;
                db[at..at + end - skip].copy_from_slice(&line[skip..end]);
            }
        });
        if !ok {
            return None;
        }
    }
    // Silence can be minus infinity, which has no mean.
    for v in &mut db {
        *v = v.max(-200.0);
    }
    Some(Levels {
        rows,
        cols,
        db,
        start,
        width,
    })
}

/// The part of the recording to draw.
pub struct Stretch {
    pub sound: Sound,
    pub lod: u8,
    pub scroll: f64,
    /// Seconds in view.
    pub visible: f64,
    pub strengths: Strengths,
}

/// Draws the pictures of the spectrogram tiles in view, from the middle
/// outwards, while `may_make` says that there is time to make them. Gives
/// the parts (in pixels, left and right) that have none yet, for the
/// network's own pictures, and whether pictures are left to make.
pub fn draw(
    ctx: &CanvasRenderingContext2d,
    place: &Placement,
    stretch: &Stretch,
    with_packed: WithPacked,
    may_make: &dyn Fn() -> bool,
) -> (Vec<(f64, f64)>, bool) {
    PICTURES.with(|p| p.borrow_mut().frame += 1);
    let row_pool = place.pool().rows;
    draw_tiles(ctx, place, stretch, place.y_range(), |tile| {
        let key = PictureKey {
            sound: stretch.sound,
            lod: stretch.lod,
            tile,
            shown: stretch.strengths.shown(),
            row_pool,
        };
        picture(key, stretch.strengths, with_packed, may_make())
    })
}

/// Draws the picture that `picture` gives for each tile of `stretch`, from
/// `y_top` to `y_bottom`. Gives what [`draw`] gives.
fn draw_tiles(
    ctx: &CanvasRenderingContext2d,
    place: &Placement,
    stretch: &Stretch,
    (y_top, y_bottom): (f64, f64),
    picture: impl Fn(usize) -> Result<(HtmlCanvasElement, usize, bool), bool>,
) -> (Vec<(f64, f64)>, bool) {
    let &Stretch {
        sound,
        lod,
        scroll,
        visible,
        ..
    } = stretch;
    let tile_samples = (TILE_COLS * hop(lod)) as f64;
    let end = ((scroll + visible) * place.rate).min(sound.total as f64);
    let start = (scroll * place.rate).max(0.0);
    if end <= start {
        return (Vec::new(), false);
    }
    let (from, to) = (
        (start / tile_samples) as usize,
        ((end - 1e-6) / tile_samples) as usize,
    );
    let x_of = |sample: f64| (sample / place.rate - scroll) * place.px_per_sec;
    let mut tiles: Vec<usize> = (from..=to).collect();
    tiles.sort_by_key(|&t| (2 * t).abs_diff(from + to));
    let (mut without, mut left) = (Vec::new(), false);
    for tile in tiles {
        // Whole pixels, so that tiles neither overlap nor leave a gap.
        let x0 = x_of(tile as f64 * tile_samples).round();
        match picture(tile) {
            Ok((canvas, width, again)) => {
                left |= again;
                let x1 = x_of(tile as f64 * tile_samples + (width * hop(lod)) as f64).round();
                let _ = ctx.draw_image_with_html_canvas_element_and_dw_and_dh(
                    &canvas,
                    x0,
                    y_top,
                    x1 - x0,
                    y_bottom - y_top,
                );
            }
            Err(could) => {
                left |= could;
                without.push((x0, x_of((tile + 1) as f64 * tile_samples).round()));
            }
        }
    }
    (without, left)
}

/// Runs `draw_rest` with only `parts` of the canvas open to it: the parts
/// [`draw`] gave, where the network's own pictures go.
pub fn draw_in_parts(
    ctx: &CanvasRenderingContext2d,
    parts: &[(f64, f64)],
    height: f64,
    draw_rest: impl FnOnce(),
) {
    if parts.is_empty() {
        return;
    }
    ctx.save();
    ctx.begin_path();
    for &(x0, x1) in parts {
        ctx.rect(x0, 0.0, x1 - x0, height);
    }
    ctx.clip();
    draw_rest();
    ctx.restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: usize = SOURCE_LAYERS_ROWS + 1;
    const HOP_FINE: usize = 8;

    /// Where the test's call is at row `row`, in samples: it falls 1 row
    /// each 2 samples.
    fn call_at(row: usize) -> f32 {
        4096.0 - 2.0 * row as f32
    }

    /// The levels of columns `from..from + cols`: noise at -80 dB, a call
    /// about 40 samples long in each row, and a steady tone in row 1000.
    fn levels(from: usize, cols: usize, start: usize, width: usize) -> Levels {
        let mut db = vec![-80.0f32; ROWS * cols];
        for row in 0..ROWS {
            for c in 0..cols {
                let sample = ((from + c) as f32 + 0.5) * HOP_FINE as f32;
                let off = (sample - call_at(row)) / 20.0;
                let v = &mut db[row * cols + c];
                *v = v.max(-20.0 - 3.0 * off * off);
                if row == 1000 {
                    *v = -30.0;
                }
            }
        }
        Levels {
            rows: ROWS,
            cols,
            db,
            start,
            width,
        }
    }

    /// The network's columns: a bar over the rows the call passes in each
    /// column, echo from a column before it, and the tone.
    fn columns(first: u64, samples: usize) -> Columns {
        let (from, count) = Columns::range(first as i64, samples);
        let mut data = vec![0u8; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * count];
        for row in 0..SOURCE_LAYERS_ROWS {
            for j in 0..count {
                let centre = (from + j as i64) as f32 * HOP as f32;
                let off = centre - call_at(row);
                if off.abs() <= 64.0 || row == 1000 {
                    data[row * count + j] = 200;
                }
                if off >= -192.0 && row != 1000 {
                    data[(2 * SOURCE_LAYERS_ROWS + row) * count + j] = 150;
                }
            }
        }
        Columns { from, count, data }
    }

    fn row_of(out: &[u8], width: usize, row: usize) -> &[u8] {
        let y = SOURCE_LAYERS_ROWS - 1 - row;
        &out[y * width..(y + 1) * width]
    }

    /// The strength of a brightness of 0 to 255.
    fn strong(brightness: u8) -> u8 {
        (255.0 * strength(0, f32::from(brightness) / 255.0) + 0.5) as u8
    }

    #[test]
    fn a_steep_line_follows_the_call_and_a_tone_stays_as_it_was() {
        let width = 1024;
        let out = refine(
            &levels(0, width, 0, width),
            &columns(0, width * HOP_FINE),
            0.0,
            HOP_FINE as f64,
            [true, false, true],
            1,
            0..SOURCE_LAYERS_ROWS,
        );
        assert!(out[1].is_empty());
        for row in [300, 301, 333, 400, 700] {
            let line = row_of(&out[0], width, row);
            let lit: Vec<usize> = (0..width).filter(|&c| line[c] > strong(60)).collect();
            let (a, b) = (lit[0], lit[lit.len() - 1]);
            let middle = (a + b + 1) as f32 / 2.0 * HOP_FINE as f32;
            // The network's bar is 128 samples or more.
            assert!((b + 1 - a) * HOP_FINE <= 96, "row {row}: {a} to {b}");
            assert!((middle - call_at(row)).abs() <= 8.0, "row {row}: {middle}");
            assert!(line.iter().any(|&v| v >= strong(190)), "row {row}");
            // No echo before the call, and echo after it.
            let echo = row_of(&out[2], width, row);
            let call = call_at(row) as usize / HOP_FINE;
            assert!(
                echo[..call - 8].iter().all(|&v| v < strong(20)),
                "row {row}"
            );
            assert_eq!(echo[call + 8], strong(150), "row {row}");
        }
        assert!(row_of(&out[0], width, 1000)
            .iter()
            .all(|&v| v == strong(200)));
    }

    #[test]
    fn a_click_stays_as_the_network_gives_it() {
        // A click that is 20 samples long, at a slightly other time in each
        // row, and the network's bar over 2 columns.
        let width = 1024;
        let click = |row: usize| 4150.0 + (row * 7 % 23) as f32;
        let mut db = vec![-80.0f32; ROWS * width];
        for row in 0..ROWS {
            for c in 0..width {
                let off = ((c as f32 + 0.5) * HOP_FINE as f32 - click(row)) / 10.0;
                let v = &mut db[row * width + c];
                *v = v.max(-20.0 - 3.0 * off * off);
            }
        }
        let levels = Levels {
            rows: ROWS,
            cols: width,
            db,
            start: 0,
            width,
        };
        let (from, count) = Columns::range(0, width * HOP_FINE);
        let mut data = vec![0u8; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * count];
        for row in 100..800 {
            for column in [32, 33] {
                data[(SOURCE_LAYERS_ROWS + row) * count + (column - from) as usize] = 200;
            }
        }
        let columns = Columns { from, count, data };
        let out = refine(
            &levels,
            &columns,
            0.0,
            HOP_FINE as f64,
            [true; 3],
            1,
            0..SOURCE_LAYERS_ROWS,
        );
        for row in [100, 301, 450, 799] {
            let line = row_of(&out[1], width, row);
            for sample in [4100, 4150, 4220] {
                assert_eq!(
                    line[sample / HOP_FINE],
                    strong(200),
                    "row {row} at {sample}"
                );
            }
        }
    }

    #[test]
    fn tiles_join() {
        let width = 1024;
        let shown = [true, false, true];
        let whole = refine(
            &levels(0, width, 0, width),
            &columns(0, width * HOP_FINE),
            0.0,
            HOP_FINE as f64,
            shown,
            1,
            0..SOURCE_LAYERS_ROWS,
        );
        let m = margin(HOP_FINE);
        for tile in 1..3 {
            let from = tile * TILE_COLS;
            let first = (from * HOP_FINE) as u64;
            let part = refine(
                &levels(from - m, TILE_COLS + 2 * m, m, TILE_COLS),
                &columns(first, TILE_COLS * HOP_FINE),
                first as f64,
                HOP_FINE as f64,
                shown,
                1,
                0..SOURCE_LAYERS_ROWS,
            );
            for layer in [0, 2] {
                for row in (0..SOURCE_LAYERS_ROWS).step_by(7) {
                    assert_eq!(
                        row_of(&part[layer], TILE_COLS, row),
                        &row_of(&whole[layer], width, row)[from..from + TILE_COLS],
                        "tile {tile} layer {layer} row {row}"
                    );
                }
            }
        }
    }

    #[test]
    fn columns_come_from_the_tiles_they_are_in() {
        let plane = SOURCE_LAYERS_ROWS * TILE_COLUMNS;
        // Row 5 of Transients: each column's number, and 100 more in the
        // second tile.
        let tile = |add: usize| {
            let mut layers = vec![0u8; SOURCE_LAYERS_COUNT * plane];
            for c in 0..TILE_COLUMNS {
                layers[plane + 5 * TILE_COLUMNS + c] = (c % 100 + add + 1) as u8;
            }
            cache::pack_zeros(&layers)
        };
        let mut columns = Columns {
            from: 250,
            count: 12,
            data: vec![0; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * 12],
        };
        columns.add(0, &tile(0));
        assert_eq!(
            columns.row(1, 5),
            [51, 52, 53, 54, 55, 56, 0, 0, 0, 0, 0, 0]
        );
        let mut alone = Columns {
            data: columns.data.clone(),
            ..columns
        };
        alone.extend_from((0, 6));
        assert_eq!(alone.row(1, 5)[6..], [56; 6]);
        columns.add(1, &tile(100));
        assert_eq!(
            columns.row(1, 5)[4..],
            [55, 56, 101, 102, 103, 104, 105, 106]
        );
        assert!(columns.row(0, 5).iter().all(|&v| v == 0));
    }

    /// Prints the time one spectrogram tile's layers take.
    /// `cargo test --release --lib detail_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn detail_timing() {
        for hop in [32usize, 8, 2, 1] {
            let m = margin(hop);
            let cols = TILE_COLS + 2 * m;
            let levels = Levels {
                rows: ROWS,
                cols,
                db: (0..ROWS * cols).map(|i| -((i * 31 % 90) as f32)).collect(),
                start: m,
                width: TILE_COLS,
            };
            let (from, count) = Columns::range(8192, TILE_COLS * hop);
            let columns = Columns {
                from,
                count,
                data: vec![90; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * count],
            };
            let start = std::time::Instant::now();
            for _ in 0..5 {
                let out = refine(
                    &levels,
                    &columns,
                    8192.0,
                    hop as f64,
                    [true; 3],
                    1,
                    0..SOURCE_LAYERS_ROWS,
                );
                assert_eq!(out[0].len(), TILE_COLS * SOURCE_LAYERS_ROWS);
            }
            println!(
                "hop {hop}: {:.1} ms",
                start.elapsed().as_secs_f64() * 1000.0 / 5.0
            );
        }
    }

    #[test]
    fn sliding_values_match_a_plain_count() {
        let x: Vec<f32> = (0..50).map(|i| ((i * 37) % 23) as f32).collect();
        let (mut order, mut sums, mut out) = (Vec::new(), Vec::new(), Vec::new());
        for (before, after) in [(0, 0), (3, 3), (0, 9), (60, 60)] {
            sliding_max(&x, before, after, &mut order, &mut out);
            for (i, &v) in out.iter().enumerate() {
                let near = &x[i.saturating_sub(before)..(i + after + 1).min(x.len())];
                assert_eq!(v, near.iter().copied().fold(f32::MIN, f32::max));
            }
        }
        sliding_mean(&x, 4, &mut sums, &mut out);
        assert!((out[20] - x[16..25].iter().sum::<f32>() / 9.0).abs() < 1e-4);
        assert!((out[0] - x[..5].iter().sum::<f32>() / 5.0).abs() < 1e-4);
    }
}
