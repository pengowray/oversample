//! The source layers in a picture beside the spectrogram that has a scale of
//! its own: the pulse close-up of the picture-in-picture boxes, on screen and
//! in an MP4 export. Only layers that are computed for the spectrogram are
//! used: a picture never starts the network or its download.

use super::detail::{self, Columns, Levels};
use super::overlay::{self, compose, strength};
use super::{cache, DetailFrom, Strengths, Target, HOP, SOURCE_LAYERS_COUNT, SOURCE_LAYERS_ROWS};
use crate::dsp::pulse_find::{Frame, Picture};
use crate::pip::focus::SoundId;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;

/// Each network tile's pictures, packed by [`cache::pack_zeros`].
pub type Packed = HashMap<u64, Vec<u8>>;

#[derive(Clone)]
enum Tiles {
    /// The tiles kept for the main view.
    OfView(Target),
    /// Those of an export.
    Own(Rc<Packed>),
}

/// The layers of a recording, for pictures of parts of it.
#[derive(Clone)]
pub struct Inset {
    tiles: Tiles,
    strengths: Strengths,
    detail_from: DetailFrom,
    /// The brightness of the spectrogram under them ([`super::background`]).
    pub background: f64,
}

impl Inset {
    /// The layers that the main view has on `sound`. `None` when it has none:
    /// its spectrogram is then in colour. Tracks everything that changes the
    /// pictures.
    pub fn of_view(state: AppState, sound: &SoundId) -> Option<Self> {
        if !overlay::on(state) {
            return None;
        }
        let sl = state.source_layers;
        sl.tiles_ready().track();
        let (strengths, detail_from) = (Strengths::now(state), sl.detail_from().get());
        let background = super::background(state);
        let t = super::target(state)?;
        let same = match super::live::session_of(&t) {
            Some(session) => sound.session() == Some(session),
            None => sound.file() == Some(t.file_id) && sound.view() == t.view,
        };
        same.then_some(Self {
            tiles: Tiles::OfView(t),
            strengths,
            detail_from,
            background,
        })
    }

    pub fn of_export(
        tiles: Rc<Packed>,
        strengths: Strengths,
        detail_from: DetailFrom,
        background: f64,
    ) -> Self {
        Self {
            tiles: Tiles::Own(tiles),
            strengths,
            detail_from,
            background,
        }
    }

    /// Runs `f` on a tile's packed pictures, if it is computed.
    fn with(&self, tile: u64, f: &mut dyn FnMut(&[u8])) -> bool {
        match &self.tiles {
            Tiles::OfView(t) => {
                cache::drawn_key(t, tile).is_some_and(|key| cache::with_packed(&key, f))
            }
            Tiles::Own(tiles) => tiles.get(&tile).map(|p| f(p)).is_some(),
        }
    }

    /// The layers for `spectrogram`, which covers `frame` of the recording: RGBA
    /// for each of its cells, transparent where they are not computed. `None`
    /// when they are not computed anywhere in it, or no layer is shown.
    pub fn picture(&self, rate: u32, spectrogram: &Picture, frame: &Frame) -> Option<Vec<u8>> {
        let (cols, rows) = (spectrogram.cols, spectrogram.rows);
        let first = frame.start_s * f64::from(rate);
        let each = frame.span_s * f64::from(rate) / cols.max(1) as f64;
        let shown = self.strengths.shown();
        if !self.strengths.any() {
            return None;
        }
        let (columns, known) =
            Columns::of(first, each * cols as f64, &|tile, f| self.with(tile, f));
        // The cells whose middle is in a computed column. Column j is centred on
        // sample j * HOP.
        let cell = |column: i64| {
            let sample = (column as f64 - 0.5) * HOP as f64;
            ((sample - first) / each - 0.5)
                .ceil()
                .clamp(0.0, cols as f64) as usize
        };
        let computed = cell(known.start)..cell(known.end.max(known.start));
        if computed.is_empty() {
            return None;
        }

        // The network's rows in the picture.
        let row_hz = f64::from(rate) / 2.0 / SOURCE_LAYERS_ROWS as f64;
        let row = |hz: f64| (hz / row_hz).clamp(0.0, SOURCE_LAYERS_ROWS as f64);
        let in_view = row(frame.lo_hz).floor() as usize..row(frame.hi_hz).ceil() as usize;
        let strengths = if self.detail_from == DetailFrom::Spectrogram && each < HOP as f64 {
            let levels = levels(spectrogram, frame, rate);
            detail::refine(&levels, &columns, first, each, shown, 1, in_view)
        } else {
            plain(&columns, first, each, cols, shown, in_view)
        };

        let hz_each = (frame.hi_hz - frame.lo_hz) / rows as f64;
        let values = strengths.map(|of_layer| {
            if of_layer.is_empty() {
                return of_layer;
            }
            let line = |r: usize| {
                let from_top = SOURCE_LAYERS_ROWS - 1 - r.min(SOURCE_LAYERS_ROWS - 1);
                &of_layer[from_top * cols..(from_top + 1) * cols]
            };
            let mut out = vec![0u8; cols * rows];
            for (y, cells) in out.chunks_exact_mut(cols).enumerate() {
                let top_hz = frame.hi_hz - y as f64 * hz_each;
                let (low, high) = (row(top_hz - hz_each), row(top_hz));
                if high - low >= 1.0 {
                    for r in low.floor() as usize..high.ceil() as usize {
                        for (cell, v) in cells.iter_mut().zip(line(r)) {
                            *cell = (*cell).max(*v);
                        }
                    }
                } else {
                    // Between the middles of two of the network's rows.
                    let at = ((low + high) / 2.0 - 0.5).max(0.0);
                    let f = at.fract() as f32;
                    let pair = line(at as usize).iter().zip(line(at as usize + 1));
                    for (cell, (a, b)) in cells.iter_mut().zip(pair) {
                        *cell = (f32::from(*a) * (1.0 - f) + f32::from(*b) * f + 0.5) as u8;
                    }
                }
            }
            out
        });
        let mut rgba = compose(&values, self.strengths, cols * rows, |_, v| v);
        for line in rgba.chunks_exact_mut(cols * 4) {
            line[..computed.start * 4].fill(0);
            line[computed.end * 4..].fill(0);
        }
        Some(rgba)
    }
}

/// The spectrogram's levels at the network's rows.
fn levels(spectrogram: &Picture, frame: &Frame, rate: u32) -> Levels {
    let (cols, rows) = (spectrogram.cols, SOURCE_LAYERS_ROWS + 1);
    let mut db = vec![-200.0f32; rows * cols];
    let range_hz = frame.hi_hz - frame.lo_hz;
    for (k, line) in db.chunks_exact_mut(cols).enumerate() {
        let hz = k as f64 / SOURCE_LAYERS_ROWS as f64 * f64::from(rate) / 2.0;
        let y = (frame.hi_hz - hz) / range_hz * spectrogram.rows as f64;
        if (-0.5..spectrogram.rows as f64 + 0.5).contains(&y) {
            let y = (y.max(0.0) as usize).min(spectrogram.rows - 1);
            line.copy_from_slice(&spectrogram.db[y * cols..(y + 1) * cols]);
        }
    }
    Levels::new(rows, cols, db)
}

/// Each shown layer's strength from the network's columns alone, as
/// [`detail::refine`] gives it: the strongest of the columns in a cell, or
/// between two columns where a cell is narrower than one.
fn plain(
    columns: &Columns,
    first: f64,
    each: f64,
    cols: usize,
    shown: [bool; SOURCE_LAYERS_COUNT],
    rows: std::ops::Range<usize>,
) -> [Vec<u8>; SOURCE_LAYERS_COUNT] {
    std::array::from_fn(|layer| {
        if !shown[layer] {
            return Vec::new();
        }
        let of: [f32; 256] = std::array::from_fn(|v| 255.0 * strength(layer, v as f32 / 255.0));
        let mut out = vec![0u8; cols * SOURCE_LAYERS_ROWS];
        for r in rows.clone() {
            let own = columns.row(layer, r);
            if own.iter().all(|&v| v == 0) {
                continue;
            }
            let value = |j: usize| own.get(j).map_or(0.0, |&v| of[usize::from(v)]);
            // Column j is centred on sample j * HOP.
            let place = |sample: f64| (sample / HOP as f64 - columns.first() as f64).max(0.0);
            let line = &mut out[(SOURCE_LAYERS_ROWS - 1 - r) * cols..][..cols];
            for (c, cell) in line.iter_mut().enumerate() {
                let start = first + c as f64 * each;
                let v = if each < HOP as f64 {
                    let at = place(start + each / 2.0);
                    let f = at.fract() as f32;
                    value(at as usize) * (1.0 - f) + value(at as usize + 1) * f
                } else {
                    let (a, b) = (place(start).round(), place(start + each).round());
                    (a as usize..=b as usize).map(value).fold(0.0, f32::max)
                };
                *cell = (v + 0.5) as u8;
            }
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_layers::{Layer, TILE_COLUMNS};

    const RATE: u32 = 384_000;

    /// One tile with a steady line at about 48 kHz (row 256 of 1024).
    fn inset(detail_from: DetailFrom) -> Inset {
        let mut layers = vec![0u8; SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * TILE_COLUMNS];
        let row = (Layer::Lines.index() * SOURCE_LAYERS_ROWS + 256) * TILE_COLUMNS;
        layers[row..row + TILE_COLUMNS].fill(255);
        let tiles = Rc::new(HashMap::from([(0, cache::pack_zeros(&layers))]));
        Inset::of_export(tiles, Strengths::usual([true; 3]), detail_from, 0.55)
    }

    fn picture(cols: usize) -> Picture {
        Picture {
            cols,
            rows: 120,
            db: vec![-90.0; cols * 120],
        }
    }

    fn frame(start_s: f64, span_s: f64) -> Frame {
        Frame {
            start_s,
            span_s,
            lo_hz: 20_000.0,
            hi_hz: 80_000.0,
        }
    }

    #[test]
    fn a_line_is_at_its_frequency_in_the_picture() {
        for from in [DetailFrom::Model, DetailFrom::Spectrogram] {
            // Columns narrower and wider than the network's.
            for cols in [200, 20] {
                let layers = inset(from);
                let rgba = layers
                    .picture(RATE, &picture(cols), &frame(0.01, 0.02))
                    .expect("computed");
                let line = |y: usize| rgba[(y * cols + cols / 2) * 4 + 3];
                // 48 kHz is 32 of 60 kHz from the top: row 64.
                let strongest = (0..120).max_by_key(|&y| line(y)).unwrap_or(0);
                assert!(
                    (63..=65).contains(&strongest),
                    "{from:?} {cols}: {strongest}"
                );
                assert_eq!(line(20), 0);
            }
        }
    }

    #[test]
    fn a_part_that_is_not_computed_has_no_layers() {
        // The tile is 85 ms.
        let layers = inset(DetailFrom::Spectrogram);
        let of = |start_s: f64| layers.picture(RATE, &picture(200), &frame(start_s, 0.02));
        assert!(of(0.1).is_none());
        // The first picture has the tile's end at 27% of its width. In the second, the
        // sound before the recording's start has no layers.
        for (start_s, inside, outside) in [(0.08, 20, 100), (-0.01, 180, 50)] {
            let rgba = of(start_s).expect("partly computed");
            let line = |x: usize| (0..120).map(|y| rgba[(y * 200 + x) * 4 + 3]).max();
            assert!(line(inside) > Some(0), "{start_s}");
            assert_eq!(line(outside), Some(0), "{start_s}");
        }
    }
}
