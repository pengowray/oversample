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
//!   frequencies that are dark in the resonators' picture.
//!
//! The numbers were chosen on pictures of 6 recordings of bats
//! (`batchi-extras/synth-scenes/reso/zoom.py`).

use super::*;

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
    frame: u64,
}

thread_local! {
    static MADE: RefCell<(HashMap<Key, Made>, u64)> = RefCell::default();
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
    let spans: Vec<(usize, usize, f32)> = (0..width)
        .map(|c| {
            let at = |part: f64| (first + (c as f64 + part) * hop) / HOP as f64 - near_from;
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
    // `(high - low) * width` strengths, 0 to 1, of a layer or its widened copy.
    let on_columns = |layer: usize, wide: bool| {
        let mut out = Vec::with_capacity((high - low) * width);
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
            out.extend(spans.iter().map(|s| read(&line, s)));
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
            out.extend(spans.iter().map(|s| read(&line, s)));
        }
        out
    });
    let time_reach = (REACH as f64 / hop) as usize;

    let mut out: [Vec<u8>; SOURCE_LAYERS_COUNT] = Default::default();
    for layer in (0..SOURCE_LAYERS_COUNT).filter(|&l| shown[l]) {
        let plain = on_columns(layer, false);
        let wide = (layer == LINES).then(|| on_columns(layer, true));
        out[layer] = vec![0u8; rows * width];
        for row in 0..rows {
            let at = (place(row) - low as f64).clamp(0.0, (high - low - 1) as f64);
            let (a, f) = (at as usize, at.fract() as f32);
            let b = (a + 1).min(high - low - 1);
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
                    own * (1.0 - finer * step(under, ECHO_UNDER_DB.0, ECHO_UNDER_DB.1))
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
    band: Band,
    row_hz: f64,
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
            (old.canvas.clone(), old.width, more)
        })
    });
    match old {
        Some((canvas, width, more)) if !more || !make => return Ok((canvas, width, more)),
        None if !make => return Err(true),
        _ => {}
    }

    let borrow = |tile: usize, f: &mut dyn FnMut(&[f32], usize, usize)| {
        tile_cache::borrow_resonator_tile(key.sound.file_id, key.lod, tile, |t| whole(t, f))
            == Some(true)
    };
    let levels = levels(&borrow, key.tile, margin(hop), before, after).ok_or(false)?;
    let (columns, _) = Columns::of(first as f64, (TILE_COLS * hop) as f64, &|tile, f| {
        with_packed(tile, f).is_some()
    });
    let strengths = refine_rows(
        &levels,
        &columns,
        first as f64,
        hop as f64,
        band,
        row_hz,
        key.shown,
    );
    let (width, rows) = (levels.width, levels.rows);
    let rgba = compose(&strengths, key.shown, width * rows, |_, v| v);
    let canvas = rgba_canvas(&rgba, width as u32, rows as u32).ok_or(false)?;
    MADE.with_borrow_mut(|(made, frame)| {
        let frame = *frame;
        made.insert(
            key,
            Made {
                canvas: canvas.clone(),
                width,
                from,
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

/// Draws the pictures of the resonator tiles in view, whose rows cover
/// `band`. Gives what [`super::draw`] gives.
pub fn draw(
    ctx: &CanvasRenderingContext2d,
    place: &Placement,
    stretch: &Stretch,
    band: Band,
    with_packed: WithPacked,
    may_make: &dyn Fn() -> bool,
) -> (Vec<(f64, f64)>, bool) {
    MADE.with_borrow_mut(|m| m.1 += 1);
    let row_hz = place.rate / 2.0 / SOURCE_LAYERS_ROWS as f64;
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
            shown: stretch.shown,
            band: (band.lo.to_bits(), band.hi.to_bits()),
        };
        picture(key, band, row_hz, with_packed, may_make())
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
            [true; 3],
        )
    }

    #[test]
    fn a_line_is_as_thin_as_the_call_and_echo_stays_in_the_sound() {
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
            let (a, b) = lit(2, 20);
            assert!(b - a < 34, "hop {hop}: echo in rows {a} to {b}");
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
