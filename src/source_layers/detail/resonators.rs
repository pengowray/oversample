//! Source layers drawn with the detail of the Resonators view, when it is
//! zoomed in to a band.
//!
//! The network has one row for each 1/1024 of the frequency axis: 188 Hz for
//! a recording at 384 kHz. The resonators of a zoomed view are all inside its
//! band, so they can be 20 times closer together, and a line of the network
//! is then a thick bar over a thin call. Here each resonator tile gets a
//! picture of the layers of its own, as fine as the tile:
//!
//! - Lines: the network says that there is a line, and the resonators say at
//!   which frequency. A line is kept within [`FULL_DB`] to [`GONE_DB`] of the
//!   loudest level [`REACH_ROWS`] network rows each way. A steep call is also
//!   made thinner in time, by the rule of [`super::refine`].
//! - Clicks: as the network gives them. They have no frequency to find.
//! - Echo: not where the picture is more than [`ECHO_UNDER_DB`] under a level
//!   within [`ECHO_REACH_ROWS`]. The network's echo is a haze round a loud line, over
//!   frequencies that are dark in the resonators' picture. Also not where the
//!   blur of a line explains the level ([`line_levels`]): that is the call
//!   itself, and without this rule each call had a violet edge.
//!
//! The numbers were chosen on pictures of 6 recordings of bats
//! (`batchi-extras/synth-scenes/reso/zoom.py`), and the last rule on synthetic
//! scenes, where it is known what each cell has (`reso/colours.py`).

use super::*;
use crate::dsp::resonators::{line_blur, LineBlur, BLUR_FLOOR_DB, BLUR_SAMPLES};
use std::rc::Rc;

/// How far from a cell the loudest level is looked for, in network rows: the
/// network's lines are 3 to 5 rows thick.
const REACH_ROWS: f64 = 3.0;
/// The same for echo: its haze reaches 7 rows or more from a loud line.
const ECHO_REACH_ROWS: f64 = 10.0;
/// A line is full within this many dB of the loudest level near it, and gone
/// at [`GONE_DB`].
const FULL_DB: f32 = 2.0;
const GONE_DB: f32 = 12.0;
/// How far a cell is under the loudest level near it where echo starts to be
/// removed, and where it is gone.
const ECHO_UNDER_DB: (f32, f32) = (30.0, 50.0);
/// Echo is not drawn in a cell up to this many dB over what the blur of the
/// lines near it gives, and drawn fully from the second number.
const OVER_BLUR_DB: (f32, f32) = (3.0, 9.0);
/// Cells within this many dB of the loudest near them are a line's ridge.
const RIDGE_DB: f32 = 1.5;
/// A line counts fully in [`line_levels`] when its strength is this much more
/// than [`ECHO_PART`] of the echo's there, and less as it comes near it, down
/// to [`WEAK_DB`]. With a threshold, the violet came and went along a call.
const SURE: f32 = 0.3;
const ECHO_PART: f32 = 0.6;
const WEAK_DB: f32 = 30.0;
/// The distance between the places in time where lines are looked for, in
/// samples: those worked out, and those looked at from each cell.
const RIDGE_EVERY: usize = 16;
const LOOK_EVERY: usize = 48;
/// How many tile rows a network row has where the resonators' detail starts to
/// be used, and where only it is used.
const ROWS_IN_ROW: (f32, f32) = (1.3, 2.6);
/// Tiles with more samples in a column get the network's own pictures.
const LONGEST_HOP: usize = 1024;

/// The frequencies of a tile's rows: from its bottom edge to its top edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub lo: f64,
    pub hi: f64,
}

/// What the resonators of the tiles are.
#[derive(Clone, Copy, Debug)]
pub struct Bank {
    pub band: Band,
    pub bandwidth_hz: f32,
    /// Held to the level of FFTs (`ResonatorHybridMode::Clean`).
    pub clean: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    sound: Sound,
    lod: u8,
    tile: usize,
    shown: [bool; SOURCE_LAYERS_COUNT],
    band: (u64, u64),
}

struct Made {
    canvas: HtmlCanvasElement,
    width: usize,
    /// Tiles before and after it, and network tiles of the best quality, that
    /// it was made from. It is made again when there are more.
    from: [usize; 3],
    /// It is made again for others.
    strengths: Strengths,
    frame: u64,
}

thread_local! {
    static MADE: RefCell<(HashMap<Key, Made>, u64)> = RefCell::default();
    /// The last blur, and what it was worked out for.
    static BLUR: RefCell<Option<(BlurKey, Rc<LineBlur>)>> = const { RefCell::new(None) };
}

/// The sample rate, the bandwidth and the row distance as bits, Clean, and the
/// samples in a column.
type BlurKey = (u32, u32, u64, bool, usize);

fn blur_for(rate: u32, bank: &Bank, row_hz: f64, hop: usize) -> Rc<LineBlur> {
    let key = (
        rate,
        bank.bandwidth_hz.to_bits(),
        row_hz.to_bits(),
        bank.clean,
        hop,
    );
    BLUR.with_borrow_mut(|kept| match kept {
        Some((k, blur)) if *k == key => blur.clone(),
        _ => {
            let blur = Rc::new(line_blur(rate, bank.bandwidth_hz, bank.clean, row_hz, hop));
            *kept = Some((key, blur.clone()));
            blur
        }
    })
}

/// The level that the lines near each cell of the tile have there because the
/// resonators and the FFTs blur them, in dB, column by column. `None`: there
/// are no lines. `sure(row, column)` is how strong a line is there, with the
/// echo's part taken off: columns count from the first of `levels`.
fn line_levels(
    levels: &Levels,
    blur: &LineBlur,
    reach_rows: usize,
    hop: usize,
    sure: &dyn Fn(usize, usize) -> f32,
) -> Option<Vec<f32>> {
    let rows = levels.rows;
    let every = (RIDGE_EVERY / hop).max(1);
    let look = LOOK_EVERY.div_ceil(every * hop);
    let reach = BLUR_SAMPLES / hop;
    let (mut order, mut top) = (Vec::new(), Vec::new());
    let mut line = vec![0.0f32; rows];
    let far = blur.parts.iter().map(|p| p.rows.len()).max()?;
    // For each place in time, the first row that its lines reach and each
    // part's levels from there. Nothing where there is no line.
    let mut ridge: Vec<(usize, f32)> = Vec::new();
    let places: Vec<(usize, Vec<f32>)> = (0..levels.cols)
        .step_by(every)
        .map(|c| {
            for (row, v) in line.iter_mut().enumerate() {
                *v = levels.db[row * levels.cols + c];
            }
            sliding_max(&line, reach_rows, reach_rows, &mut order, &mut top);
            ridge.clear();
            for row in 0..rows {
                if !line[row].is_finite() || top[row] - line[row] >= RIDGE_DB {
                    continue;
                }
                let sure = step(sure(row, c), 0.0, SURE);
                if sure > 0.0 {
                    ridge.push((row, line[row] - WEAK_DB * (1.0 - sure)));
                }
            }
            let (Some(first), Some(last)) = (ridge.first(), ridge.last()) else {
                return (0, Vec::new());
            };
            let from = first.0.saturating_sub(far);
            let count = (last.0 + far).min(rows) - from;
            let mut out = vec![f32::NEG_INFINITY; count * blur.parts.len()];
            for (part, out) in blur.parts.iter().zip(out.chunks_exact_mut(count)) {
                for &(row, level) in &ridge {
                    let at = row - from;
                    for (o, down) in out[at..].iter_mut().zip(&part.rows) {
                        *o = o.max(level + down);
                    }
                    for (o, down) in out[..at].iter_mut().rev().zip(&part.rows[1..]) {
                        *o = o.max(level + down);
                    }
                }
            }
            (from, out)
        })
        .collect();
    if places.iter().all(|p| p.1.is_empty()) {
        return None;
    }
    let mut all = vec![f32::NEG_INFINITY; rows * levels.width];
    let mut one = vec![0.0f32; rows];
    for (c, all) in all.chunks_exact_mut(rows).enumerate() {
        let at = levels.start + c;
        let middle = at / every;
        all.fill(f32::INFINITY);
        for (n, part) in blur.parts.iter().enumerate() {
            one.fill(f32::NEG_INFINITY);
            for place in (middle % look..places.len()).step_by(look) {
                let Some(down) = (at + reach)
                    .checked_sub(place * every)
                    .and_then(|away| part.cols.get(away))
                    .filter(|&&down| down > BLUR_FLOOR_DB)
                else {
                    continue;
                };
                let (from, lines) = &places[place];
                let count = lines.len() / blur.parts.len();
                for (o, v) in one[*from..].iter_mut().zip(&lines[n * count..][..count]) {
                    *o = o.max(v + down);
                }
            }
            for (a, o) in all.iter_mut().zip(&one) {
                *a = a.min(*o);
            }
        }
    }
    Some(all)
}

/// Forgets the pictures: tiles that they were made from are gone.
pub fn clear() {
    MADE.with_borrow_mut(|m| m.0.clear());
}

/// Forgets the pictures of file `file_id`.
pub fn clear_file(file_id: u64) {
    MADE.with_borrow_mut(|m| m.0.retain(|key, _| key.sound.file_id != file_id));
}

/// The strengths of the layers in each cell of a tile, top row first.
/// `row_hz` is the distance between two rows of the network.
fn refine_rows(
    levels: &Levels,
    columns: &Columns,
    first: f64,
    hop: f64,
    band: Band,
    row_hz: f64,
    blur: &LineBlur,
    shown: [bool; SOURCE_LAYERS_COUNT],
) -> [Vec<u8>; SOURCE_LAYERS_COUNT] {
    const LINES: usize = crate::source_layers::Layer::Lines as usize;
    const ECHO: usize = crate::source_layers::Layer::Echo as usize;
    let (rows, width) = (levels.rows, levels.width);
    let step_hz = (band.hi - band.lo) / rows as f64;
    // The network row of each tile row, between two of them.
    let place = |row: usize| (band.lo + (row as f64 + 0.5) * step_hz) / row_hz;
    let low = (place(0) as usize)
        .saturating_sub(1)
        .min(SOURCE_LAYERS_ROWS - 1);
    let high = (place(rows - 1) as usize + 3).min(SOURCE_LAYERS_ROWS);
    // The network columns of each tile column: the first and last it covers,
    // or the two it is between.
    let near_from = columns.from as f64;
    let spans: Vec<(usize, usize, f32)> = (0..levels.cols)
        .map(|c| {
            let c = c as f64 - levels.start as f64;
            let at = |part: f64| (first + (c + part) * hop) / HOP as f64 - near_from;
            if hop > HOP as f64 {
                (at(0.0).round() as usize, at(1.0).round() as usize, -1.0)
            } else {
                let middle = at(0.5);
                (middle as usize, middle as usize + 1, middle.fract() as f32)
            }
        })
        .collect();
    let read = |row: &[f32], &(a, b, f): &(usize, usize, f32)| {
        if f < 0.0 {
            row[a..b.max(a + 1)].iter().copied().fold(0.0, f32::max)
        } else {
            row[a] * (1.0 - f) + row[b] * f
        }
    };
    let own = levels.start..levels.start + width;
    // `(high - low) * of.len()` strengths, 0 to 1, of a layer or its widened
    // copy in the columns `of` of the levels.
    let on_columns = |layer: usize, wide: bool, of: &Range<usize>| {
        let mut out = Vec::with_capacity((high - low) * of.len());
        let mut line = vec![0.0f32; columns.count];
        for row in low..high {
            line.fill(0.0);
            let rows = if wide {
                row.saturating_sub(1)..(row + 2).min(SOURCE_LAYERS_ROWS)
            } else {
                row..row + 1
            };
            for r in rows {
                for (v, &b) in line.iter_mut().zip(columns.row(layer, r)) {
                    *v = v.max(f32::from(b) / 255.0);
                }
            }
            line.iter_mut()
                .filter(|v| **v > 0.0)
                .for_each(|v| *v = strength(layer, *v));
            out.extend(spans[of.clone()].iter().map(|s| read(&line, s)));
        }
        out
    };
    let finer = step((row_hz / step_hz) as f32, ROWS_IN_ROW.0, ROWS_IN_ROW.1);

    let (mut order, mut top) = (Vec::new(), Vec::new());
    // Each cell's level under the loudest within `reach` network rows.
    let mut under_nearest = |reach: f64| {
        let reach = (reach * row_hz / step_hz).ceil() as usize;
        let mut under = vec![0.0f32; rows * width];
        let mut line = vec![0.0f32; rows];
        for c in 0..width {
            for (row, v) in line.iter_mut().enumerate() {
                *v = levels.db[row * levels.cols + levels.start + c];
            }
            sliding_max(&line, reach, reach, &mut order, &mut top);
            for row in 0..rows {
                under[row * width + c] = top[row] - line[row];
            }
        }
        under
    };
    let under: [Vec<f32>; SOURCE_LAYERS_COUNT] = std::array::from_fn(|layer| match layer {
        LINES if shown[LINES] => under_nearest(REACH_ROWS),
        ECHO if shown[ECHO] => under_nearest(ECHO_REACH_ROWS),
        _ => Vec::new(),
    });
    // Only steep calls are made thinner in time.
    let steep = (hop < HOP as f64 && shown[LINES]).then(|| {
        let weights = moving::weights(&columns.data, columns.count);
        let mut out = Vec::with_capacity((high - low) * width);
        let mut line = vec![0.0f32; columns.count];
        for row in low..high {
            for (v, &w) in line.iter_mut().zip(&weights[row * columns.count..]) {
                *v = f32::from(w) / 255.0;
            }
            out.extend(spans[own.clone()].iter().map(|s| read(&line, s)));
        }
        out
    });
    let time_reach = (REACH as f64 / hop) as usize;
    // The two network rows that a tile row is between, and how far.
    let between = |row: usize| {
        let at = (place(row) - low as f64).clamp(0.0, (high - low - 1) as f64);
        let a = at as usize;
        (a, (a + 1).min(high - low - 1), at.fract() as f32)
    };
    let blurred = (shown[ECHO] && finer > 0.0)
        .then(|| {
            let every = 0..levels.cols;
            let lines = on_columns(LINES, true, &every);
            let echo = on_columns(ECHO, false, &every);
            let reach = (REACH_ROWS * row_hz / step_hz).ceil() as usize;
            line_levels(levels, blur, reach, hop as usize, &|row, c| {
                let (a, b, f) = between(row);
                let of =
                    |v: &[f32]| v[a * levels.cols + c] * (1.0 - f) + v[b * levels.cols + c] * f;
                of(&lines) - ECHO_PART * of(&echo)
            })
        })
        .flatten();

    let mut out: [Vec<u8>; SOURCE_LAYERS_COUNT] = Default::default();
    for layer in (0..SOURCE_LAYERS_COUNT).filter(|&l| shown[l]) {
        let plain = on_columns(layer, false, &own);
        let wide = (layer == LINES).then(|| on_columns(layer, true, &own));
        out[layer] = vec![0u8; rows * width];
        for row in 0..rows {
            let (a, b, f) = between(row);
            let of = |values: &[f32], c: usize| {
                values[a * width + c] * (1.0 - f) + values[b * width + c] * f
            };
            let moves = steep.as_ref().filter(|s| {
                layer == LINES
                    && [a, b]
                        .iter()
                        .any(|r| s[r * width..][..width].iter().any(|&v| v > 0.0))
            });
            let db = &levels.db[row * levels.cols..][..levels.cols];
            if moves.is_some() {
                sliding_max(db, time_reach, time_reach, &mut order, &mut top);
            }
            let cells = &mut out[layer][(rows - 1 - row) * width..][..width];
            for (c, cell) in cells.iter_mut().enumerate() {
                let own = of(&plain, c);
                let under = under[layer].get(row * width + c).copied().unwrap_or(0.0);
                let v = if let Some(wide) = &wide {
                    let mut kept = 1.0 - step(under, FULL_DB, GONE_DB);
                    if let Some(moves) = moves {
                        let late = top[levels.start + c] - db[levels.start + c];
                        kept *= 1.0 - of(moves, c) * step(late, super::FULL_DB, super::GONE_DB);
                    }
                    own + (of(wide, c) * strength(layer, kept) - own) * finer
                } else if layer == ECHO {
                    let over = blurred.as_ref().map_or(1.0, |blurred| {
                        let over = db[levels.start + c] - blurred[c * rows + row];
                        step(over, OVER_BLUR_DB.0, OVER_BLUR_DB.1)
                    });
                    own * (1.0 - finer * step(under, ECHO_UNDER_DB.0, ECHO_UNDER_DB.1))
                        * (1.0 - finer * (1.0 - over))
                } else {
                    own
                };
                *cell = (255.0 * v + 0.5) as u8;
            }
        }
    }
    out
}

/// The tile's picture, as [`super::picture`] gives it.
fn picture(
    key: Key,
    strengths: Strengths,
    bank: &Bank,
    rate: f64,
    with_packed: WithPacked,
    make: bool,
) -> Result<(HtmlCanvasElement, usize, bool), bool> {
    let hop = hop(key.lod);
    let has =
        |tile: usize| tile_cache::get_resonator_tile(key.sound.file_id, key.lod, tile).is_some();
    if !has(key.tile) {
        return Err(false);
    }
    let beside = tiles_beside(key.lod);
    let before = (1..=beside)
        .take_while(|&n| n <= key.tile && has(key.tile - n))
        .count();
    let after = (1..=beside).take_while(|&n| has(key.tile + n)).count();
    let first = key.tile * TILE_COLS * hop;
    let end = (first + TILE_COLS * hop).min(key.sound.total as usize);
    let mut best = 0;
    for tile in first as u64 / TILE_SAMPLES..=(end as u64 - 1) / TILE_SAMPLES {
        match with_packed(tile, &mut |_| {}) {
            Some(quality) => best += usize::from(quality == Quality::Best),
            None => return Err(false),
        }
    }
    let from = [before, after, best];
    let old = MADE.with_borrow_mut(|(made, frame)| {
        made.get_mut(&key).map(|old| {
            old.frame = *frame;
            let more = from.iter().zip(old.from).any(|(now, then)| *now > then);
            (
                old.canvas.clone(),
                old.width,
                more || old.strengths != strengths,
            )
        })
    });
    match old {
        Some((canvas, width, again)) if !again || !make => return Ok((canvas, width, again)),
        None if !make => return Err(true),
        _ => {}
    }

    let borrow = |tile: usize, f: &mut dyn FnMut(&[f32], usize, usize)| {
        tile_cache::borrow_resonator_tile(key.sound.file_id, key.lod, tile, |t| whole(t, f))
            == Some(true)
    };
    let levels = levels(
        &borrow,
        key.tile,
        margin(hop).max(BLUR_SAMPLES / hop),
        before,
        after,
    )
    .ok_or(false)?;
    let (columns, _) = Columns::of(first as f64, (TILE_COLS * hop) as f64, &|tile, f| {
        with_packed(tile, f).is_some()
    });
    let step_hz = (bank.band.hi - bank.band.lo) / levels.rows as f64;
    let blur = blur_for(rate as u32, bank, step_hz, hop);
    let values = refine_rows(
        &levels,
        &columns,
        first as f64,
        hop as f64,
        bank.band,
        rate / 2.0 / SOURCE_LAYERS_ROWS as f64,
        &blur,
        key.shown,
    );
    let (width, rows) = (levels.width, levels.rows);
    let rgba = compose(&values, strengths, width * rows, |_, v| v);
    let canvas = rgba_canvas(&rgba, width as u32, rows as u32).ok_or(false)?;
    MADE.with_borrow_mut(|(made, frame)| {
        let frame = *frame;
        made.insert(
            key,
            Made {
                canvas: canvas.clone(),
                width,
                from,
                strengths,
                frame,
            },
        );
        while made.len() > KEPT_PICTURES {
            let oldest = made
                .iter()
                .filter(|(_, m)| m.frame != frame)
                .min_by_key(|(_, m)| m.frame)
                .map(|(k, _)| *k);
            let Some(oldest) = oldest else { break };
            made.remove(&oldest);
        }
    });
    Ok((canvas, width, false))
}

/// Whether tiles of `rows` rows over `band` have more detail than the network
/// at level of detail `lod`.
pub fn is_finer(lod: u8, band: Band, rows: usize, rate: f64) -> bool {
    let row_hz = rate / 2.0 / SOURCE_LAYERS_ROWS as f64;
    let step_hz = (band.hi - band.lo) / rows.max(1) as f64;
    hop(lod) <= LONGEST_HOP && row_hz / step_hz > f64::from(ROWS_IN_ROW.0)
}

/// Draws the pictures of the tiles in view, which `bank` made. Gives what [`super::draw`] gives.
pub fn draw(
    ctx: &CanvasRenderingContext2d,
    place: &Placement,
    stretch: &Stretch,
    bank: &Bank,
    with_packed: WithPacked,
    may_make: &dyn Fn() -> bool,
) -> (Vec<(f64, f64)>, bool) {
    MADE.with_borrow_mut(|m| m.1 += 1);
    let band = bank.band;
    let y = |hz: f64| {
        crate::canvas::spectrogram_renderer::freq_to_y(
            hz,
            place.min_freq,
            place.max_freq,
            place.height,
        )
    };
    draw_tiles(ctx, place, stretch, (y(band.hi), y(band.lo)), |tile| {
        let key = Key {
            sound: stretch.sound,
            lod: stretch.lod,
            tile,
            shown: stretch.strengths.shown(),
            band: (band.lo.to_bits(), band.hi.to_bits()),
        };
        picture(
            key,
            stretch.strengths,
            bank,
            place.rate,
            with_packed,
            may_make(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: usize = 257;
    const ROW_HZ: f64 = 187.5;
    /// 257 rows of 31 Hz, so 6 of them in a network row.
    const BAND: Band = Band {
        lo: 80_000.0,
        hi: 88_000.0,
    };

    /// A steady call at 84 kHz that is 125 Hz wide, over noise 70 dB lower,
    /// and the network's line and echo for it: 5 and 13 rows.
    fn of_a_call(hop: usize) -> [Vec<u8>; SOURCE_LAYERS_COUNT] {
        let hz = |row: usize| BAND.lo + (row as f64 + 0.5) * (BAND.hi - BAND.lo) / ROWS as f64;
        let mut db = Vec::new();
        for row in 0..ROWS {
            let off = (hz(row) - 84_000.0) / 125.0;
            db.extend(std::iter::repeat_n(
                (-20.0 - 3.0 * off * off).max(-90.0) as f32,
                256,
            ));
        }
        let (from, count) = Columns::range(0, 256 * hop + HOP as usize);
        let mut data = vec![0u8; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * count];
        for row in 442..=454usize {
            if row.abs_diff(448) <= 2 {
                data[row * count..][..count].fill(255);
            }
            data[(2 * SOURCE_LAYERS_ROWS + row) * count..][..count].fill(255);
        }
        refine_rows(
            &Levels::new(ROWS, 256, db),
            &Columns { from, count, data },
            0.0,
            hop as f64,
            BAND,
            ROW_HZ,
            &line_blur(384_000, 154.0, true, 8_000.0 / ROWS as f64, hop),
            [true; 3],
        )
    }

    /// The violet edge of each call was the call itself.
    #[test]
    fn a_call_has_no_echo_at_its_edges_and_keeps_the_echo_after_it() {
        let hop = 32;
        let hz = |row: usize| BAND.lo + (row as f64 + 0.5) * (BAND.hi - BAND.lo) / ROWS as f64;
        // The call ends at column 128. Its echo, 15 dB lower, goes on.
        let mut db = Vec::new();
        for row in 0..ROWS {
            let off = (hz(row) - 84_000.0) / 125.0;
            let shape = -3.0 * off * off;
            db.extend((0..256).map(|c| {
                let level = if c < 128 { -20.0 } else { -35.0 };
                (level + shape).max(-90.0) as f32
            }));
        }
        let (from, count) = Columns::range(0, 256 * hop + HOP as usize);
        let mut data = vec![0u8; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * count];
        for row in 442..=454usize {
            if row.abs_diff(448) <= 2 {
                let end = (32 - from) as usize;
                data[row * count..][..end].fill(255);
            }
            data[(2 * SOURCE_LAYERS_ROWS + row) * count..][..count].fill(255);
        }
        let out = refine_rows(
            &Levels::new(ROWS, 256, db),
            &Columns { from, count, data },
            0.0,
            hop as f64,
            BAND,
            ROW_HZ,
            &line_blur(384_000, 154.0, true, 8_000.0 / ROWS as f64, hop),
            [true; 3],
        );
        let echo = |hz_away: f64, c: usize| {
            let row = 128 + (hz_away * ROWS as f64 / 8_000.0) as usize;
            out[2][(ROWS - 1 - row) * 256 + c]
        };
        for away in [150.0, 250.0, 350.0] {
            assert!(echo(away, 60) < 20, "{away} Hz: {}", echo(away, 60));
        }
        assert!(echo(0.0, 200) > 200, "{}", echo(0.0, 200));
        assert!(echo(150.0, 200) > 200, "{}", echo(150.0, 200));
    }

    #[test]
    fn a_line_is_as_thin_as_the_call_and_has_no_echo_round_it() {
        for hop in [16, 128, 512] {
            let out = of_a_call(hop);
            let lit = |layer: usize, over: u8| {
                let rows: Vec<usize> = (0..ROWS)
                    .filter(|&y| out[layer][(ROWS - 1 - y) * 256 + 100] > over)
                    .collect();
                (rows[0], rows[rows.len() - 1])
            };
            let (a, b) = lit(0, 128);
            // The network's line has 5 rows, which are 30 rows of the tile.
            assert!(b - a < 16, "hop {hop}: rows {a} to {b}");
            assert!((a + b).abs_diff(256) <= 2, "hop {hop}: rows {a} to {b}");
            // Its echo is only haze, or the call's own blur.
            assert!(out[2].iter().all(|&v| v < 60), "hop {hop}: echo");
        }
    }

    #[test]
    fn only_a_zoomed_band_has_more_detail_than_the_network() {
        let all = Band {
            lo: 0.0,
            hi: 192_000.0,
        };
        assert!(!is_finer(3, all, ROWS, 384_000.0));
        assert!(is_finer(3, BAND, ROWS, 384_000.0));
    }
}
