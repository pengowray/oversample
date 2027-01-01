//! The layers of live sound, while listening or recording: the fast network on the sound in the
//! mic's buffer, a short time behind the newest sound.
//!
//! A tile is up to 0.7 s of sound at a mic's lower rates, so a run of the network can't wait until
//! there is sound for all of it. The run goes up to the newest sound, with silence after
//! it, and a tile gets the columns that later sound doesn't change: those with [`CONTEXT`]
//! columns of sound after them. The next run gives the tile more columns.
//!
//! The newest sound comes first, also while the view is at older sound, because the buffer has
//! only the last seconds while listening. A device that is too slow for all of it leaves gaps.
//!
//! When a recording stops, its live tiles are drawn until the saved sound has tiles of its own
//! ([`entry_has_sound`]).

use super::{cache, level, rms, Quality, Target, RMS_BLOCK_SAMPLES, TILE_SAMPLES};
use crate::audio::mic_backend::{live_ring_base, with_live_samples};
use crate::audio::source::ChannelView;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_ipc::source_layers::{run_samples, COLUMNS, CONTEXT, HOP, TILES};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;

/// The least new sound for another run, in seconds. A run takes longer than this on a slow
/// device, and the new sound is then as long as the run took.
const LEAST_S: f64 = 0.15;
/// Up to this rate a run has one tile, which takes a third of the time. Above it, more than one
/// tile of sound comes in during a run.
const ONE_TILE_HZ: u32 = 96_000;
/// What counts as the loudest sound of the file for [`level::apply`]: that of this time.
const LOUDEST_S: f64 = 60.0;

/// The live session that the tiles are of.
#[derive(Default)]
struct Session {
    /// `MicState::processing_gen`.
    id: u32,
    rate: u32,
    /// The end of the sound so far, in samples of the session.
    end: u64,
    /// Columns of each tile that a run was started for.
    asked: HashMap<u64, usize>,
    /// Columns of each tile that has pictures.
    made: HashMap<u64, usize>,
    levels: VecDeque<Block>,
}

/// A block of [`RMS_BLOCK_SAMPLES`] samples.
#[derive(Clone, Copy)]
struct Block {
    number: u64,
    rms: f32,
    level: level::Level,
}

impl Block {
    fn of(number: u64, samples: &[f32]) -> Self {
        Self {
            number,
            rms: rms(samples),
            level: level::Level::of(samples),
        }
    }
}

/// The live tiles of a recording that has its saved sound.
#[derive(Clone, Copy)]
struct Held {
    file_id: u64,
    session: u32,
    /// Where the recording starts, in seconds of the live view.
    origin_s: f64,
    /// Of the live sound.
    rate: u32,
    /// Samples of live sound.
    end: u64,
}

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session::default());
    static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

/// Stands in for a file's id in the cache. File ids count up from 1.
fn id_of(session: u32) -> u64 {
    1 << 63 | u64::from(session)
}

/// The live sound, when the main view shows it. Tracked, but not the sound that comes in.
pub(super) fn target(state: AppState) -> Option<Target> {
    if !state.live_view_shown_tracked() {
        return None;
    }
    let session = state.mic.processing_gen().get();
    let rate = crate::canvas::live_waterfall::sample_rate();
    let end = live_ring_base() + with_live_samples(state.is_tauri, <[f32]>::len) as u64;
    let coming_in = state.sound_in_untracked();
    let total = SESSION.with_borrow_mut(|s| {
        // The buffer can be empty while a stopped recording is saved.
        if s.id != session || (coming_in && end < s.end) {
            *s = Session {
                id: session,
                rate,
                ..Session::default()
            };
        }
        s.end = s.end.max(end);
        s.end
    });
    (rate > 0).then(|| of_session(session, rate, total))
}

fn of_session(session: u32, rate: u32, total: u64) -> Target {
    Target {
        file_id: id_of(session),
        quality: Quality::Fast,
        view: ChannelView::MonoMix,
        rate,
        total,
        source: None,
    }
}

/// The session of a live target.
pub(super) fn session_of(t: &Target) -> Option<u32> {
    t.source.is_none().then_some(t.file_id as u32)
}

/// Columns, from the start of the session, that sound after `end` does not change.
fn settled(end: u64) -> u64 {
    (end / HOP as u64).saturating_sub(CONTEXT as u64)
}

/// The columns of tile `tile` that are settled.
fn columns(tile: u64, end: u64) -> usize {
    (settled(end).saturating_sub(tile * COLUMNS as u64) as usize).min(COLUMNS)
}

/// The tiles of a run for live sound at `rate`.
fn tiles_at(rate: u32) -> usize {
    if rate <= ONE_TILE_HZ {
        1
    } else {
        TILES
    }
}

/// The first tile of the next run, if there is enough to do. `view` is the tiles in view.
/// Reads without tracking.
pub(super) fn next_run(state: AppState, t: &Target, view: &[u64], run_ms: f64) -> Option<u64> {
    if !state.sound_in_untracked() {
        return None;
    }
    let least = (LEAST_S.max(run_ms / 1000.0) * f64::from(t.rate) / HOP as f64) as usize;
    let tiles = tiles_at(t.rate);
    let heard = live_ring_base()..t.total;
    // A tile whose last columns are missing is a gap when the next one has begun.
    let least = least.min(tiles * COLUMNS);
    SESSION.with_borrow(|s| next_first(&s.asked, heard, view, tiles, least))
}

/// [`next_run`] for runs of `tiles` tiles, when the samples `heard` are in the buffer and the
/// newest run needs `least` new columns.
fn next_first(
    asked: &HashMap<u64, usize>,
    heard: Range<u64>,
    view: &[u64],
    tiles: usize,
    least: usize,
) -> Option<u64> {
    let Range { start, end } = heard;
    let others = tiles as u64 - 1;
    let newest = settled(end).checked_sub(1)? / COLUMNS as u64;
    let lacks = |k: u64| {
        if k * TILE_SAMPLES < start {
            return 0;
        }
        columns(k, end).saturating_sub(asked.get(&k).copied().unwrap_or(0))
    };
    let first = newest.saturating_sub(others);
    if (first..=newest).map(lacks).sum::<usize>() >= least {
        return Some(first);
    }
    // Then the gaps, in view or just before the newest tiles.
    let before = first.saturating_sub(TILES as u64)..first;
    let gap = before.chain(view.iter().copied().filter(|&k| k < first));
    gap.filter(|&k| lacks(k) > 0).max().map(|last| {
        // The run ends with the last tile of the gap.
        last.saturating_sub(others)
    })
}

/// A run for the live sound: its input, and how many columns of each of its tiles it gives.
pub(super) struct Run {
    session: u32,
    first: u64,
    columns: Vec<usize>,
    /// What was asked for before it.
    before: Vec<usize>,
}

/// Takes the sound for the run at tile `first`, and notes that its tiles are asked for.
pub(super) fn take_run(state: AppState, t: &Target, first: u64) -> Option<(Run, Vec<f32>)> {
    let session = session_of(t)?;
    let from = (first as i64 * COLUMNS as i64 - CONTEXT as i64) * HOP as i64;
    let base = live_ring_base();
    let mut input = vec![0.0f32; run_samples(tiles_at(t.rate))];
    with_live_samples(state.is_tauri, |ring| {
        let at = |i: i64| (i - base as i64).clamp(0, ring.len() as i64) as usize;
        let part = &ring[at(from)..at(from + input.len() as i64)];
        let offset = (base as i64 - from).max(0) as usize;
        if !part.is_empty() {
            input[offset..offset + part.len()].copy_from_slice(part);
        }
        let blocks = (LOUDEST_S * f64::from(t.rate) / RMS_BLOCK_SAMPLES as f64).ceil() as usize;
        SESSION.with_borrow_mut(|s| {
            measure(&mut s.levels, base, ring, blocks);
            // The newest block isn't whole yet.
            let newest = (base + ring.len() as u64) / RMS_BLOCK_SAMPLES;
            let newest = Block::of(newest, &ring[at((newest * RMS_BLOCK_SAMPLES) as i64)..]);
            let loudest = (s.levels.iter().map(|b| b.rms)).fold(rms(part), f32::max);
            let level = |k: i64| {
                let mut all = s.levels.iter().chain([&newest]);
                all.find(|b| b.number as i64 == k)
                    .map(|b| b.level.for_hiss(level::FAST_HISS))
            };
            level::apply(&mut input, from, loudest, level);
        });
    });
    let tiles = first..first + tiles_at(t.rate) as u64;
    let columns: Vec<usize> = (tiles.clone())
        .map(|tile| {
            // The sound of its start is gone.
            let gone = tile * TILE_SAMPLES < base;
            if gone {
                0
            } else {
                self::columns(tile, t.total)
            }
        })
        .collect();
    let before = SESSION.with_borrow_mut(|s| {
        (tiles.zip(&columns))
            .map(|(tile, &columns)| {
                let asked = s.asked.entry(tile).or_default();
                std::mem::replace(asked, columns.max(*asked))
            })
            .collect()
    });
    let run = Run {
        session,
        first,
        columns,
        before,
    };
    Some((run, input))
}

/// Adds the whole blocks of `ring`, which starts at sample `base`, that are not in `levels`
/// yet, and keeps the last `most`.
fn measure(levels: &mut VecDeque<Block>, base: u64, ring: &[f32], most: usize) {
    let first = base.div_ceil(RMS_BLOCK_SAMPLES);
    let next = levels.back().map_or(first, |b| first.max(b.number + 1));
    for k in next..(base + ring.len() as u64) / RMS_BLOCK_SAMPLES {
        let at = (k * RMS_BLOCK_SAMPLES - base) as usize;
        levels.push_back(Block::of(k, &ring[at..at + RMS_BLOCK_SAMPLES as usize]));
    }
    while levels.len() > most.max(1) {
        levels.pop_front();
    }
}

impl Run {
    /// Keeps the run's pictures, without the columns that later sound changes.
    pub(super) fn keep(self, tiles: Vec<Vec<u8>>) {
        SESSION.with_borrow_mut(|s| {
            if s.id != self.session {
                return;
            }
            for ((tile, columns), packed) in (self.first..).zip(self.columns).zip(tiles) {
                // Another run can have given more of it meanwhile.
                if columns <= s.made.get(&tile).copied().unwrap_or(0) {
                    continue;
                }
                s.made.insert(tile, columns);
                let key = (
                    id_of(self.session),
                    ChannelView::MonoMix,
                    tile,
                    Quality::Fast,
                );
                cache::insert(key, first_columns(packed, columns));
            }
        });
    }

    /// The run gave nothing: its tiles can be asked for again.
    pub(super) fn failed(self) {
        SESSION.with_borrow_mut(|s| {
            if s.id == self.session {
                s.asked.extend((self.first..).zip(self.before));
            }
        });
    }
}

/// A tile's packed pictures with nothing after the first `columns` columns.
fn first_columns(packed: Vec<u8>, columns: usize) -> Vec<u8> {
    if columns >= COLUMNS {
        return packed;
    }
    let mut layers = cache::unpack_layers(&packed);
    for row in layers.chunks_exact_mut(COLUMNS) {
        row[columns..].fill(0);
    }
    cache::pack_zeros(&layers)
}

/// The entry `file_id` has the saved sound of the recording that was made in the live session
/// `session`. The recording starts at `origin_s` seconds of the live view.
pub fn entry_has_sound(file_id: u64, session: u32, origin_s: f64) {
    let held = SESSION.with_borrow(|s| {
        (s.id == session && !s.made.is_empty()).then_some(Held {
            file_id,
            session,
            origin_s,
            rate: s.rate,
            end: s.end,
        })
    });
    HELD.with_borrow_mut(|h| *h = held);
}

/// The live tiles to draw where `t` has none yet, and the start of `t` in seconds of the live
/// view.
pub(super) fn held(t: &Target) -> Option<(Target, f64)> {
    HELD.with_borrow(|h| {
        let h = h.as_ref().filter(|h| h.file_id == t.file_id)?;
        Some((of_session(h.session, h.rate, h.end), h.origin_s))
    })
}

/// The view has all tiles of the saved sound.
pub(super) fn let_go() {
    HELD.with_borrow_mut(|h| *h = None);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TILE: u64 = TILE_SAMPLES;
    /// Sound after a column that is settled.
    const AFTER: u64 = (CONTEXT * HOP) as u64;

    #[test]
    fn the_newest_sound_comes_first_and_then_the_gaps() {
        let mut asked = HashMap::new();
        let next_first =
            |asked: &HashMap<u64, usize>, start: u64, end: u64, view: &[u64], least| {
                super::next_first(asked, start..end, view, TILES, least)
            };
        // Too little sound for one settled column.
        assert_eq!(next_first(&asked, 0, AFTER, &[0], 1), None);
        assert_eq!(
            next_first(&asked, 0, AFTER + 99 * HOP as u64, &[0], 100),
            None
        );
        assert_eq!(
            next_first(&asked, 0, AFTER + 100 * HOP as u64, &[0], 100),
            Some(0)
        );

        // Tiles 0 to 9, and half of tile 10.
        let end = AFTER + 10 * TILE + TILE / 2;
        assert_eq!(next_first(&asked, 0, end, &[0, 1, 2], 100), Some(7));
        asked.extend([(7, 256), (8, 256), (9, 256), (10, 128)]);
        assert_eq!(next_first(&asked, 0, end, &[0, 1, 2], 100), Some(3));
        asked.extend([(3, 256), (4, 256), (5, 256), (6, 256)]);
        assert_eq!(next_first(&asked, 0, end, &[0, 1, 2], 100), Some(0));
        // The buffer has no sound from before tile 3 any more.
        assert_eq!(next_first(&asked, 3 * TILE, end, &[0, 1, 2], 100), None);
        // More of the last tile.
        let end = end + 100 * HOP as u64;
        assert_eq!(next_first(&asked, 3 * TILE, end, &[], 100), Some(7));
    }

    #[test]
    fn a_run_of_one_tile_ends_the_tile_before_the_newest() {
        let next = |asked: &HashMap<u64, usize>, end: u64| next_first(asked, 0..end, &[], 1, 56);
        let mut asked = HashMap::from([(0, 230)]);
        // Tile 1 has only 20 columns, so tile 0 gets its last ones first.
        let end = AFTER + TILE + 20 * HOP as u64;
        assert_eq!(next(&asked, end), Some(0));
        asked.insert(0, 256);
        assert_eq!(next(&asked, end), None);
        assert_eq!(next(&asked, end + 36 * HOP as u64), Some(1));
    }

    #[test]
    fn a_tile_has_only_its_settled_columns() {
        assert_eq!(columns(0, AFTER), 0);
        assert_eq!(columns(0, AFTER + 5 * HOP as u64), 5);
        assert_eq!(columns(1, AFTER + TILE), 0);
        assert_eq!(columns(0, AFTER + 9 * TILE), COLUMNS);

        let full =
            vec![
                9u8;
                super::super::SOURCE_LAYERS_COUNT * super::super::SOURCE_LAYERS_ROWS * COLUMNS
            ];
        let part = cache::unpack_layers(&first_columns(cache::pack_zeros(&full), 5));
        for row in part.chunks_exact(COLUMNS) {
            assert!(row[..5].iter().all(|&v| v == 9) && row[5..].iter().all(|&v| v == 0));
        }
    }

    #[test]
    fn the_levels_are_those_of_the_last_blocks() {
        let loudest = |levels: &mut VecDeque<Block>, base, ring: &[f32], most| {
            measure(levels, base, ring, most);
            levels.iter().map(|b| b.rms).fold(0.0, f32::max)
        };
        let block = RMS_BLOCK_SAMPLES as usize;
        let mut levels = VecDeque::new();
        let mut ring = vec![0.5; block];
        ring.extend(vec![0.1; 2 * block]);
        assert_eq!(loudest(&mut levels, 0, &ring, 3), 0.5);
        // The buffer starts later, in the middle of a block, and has one more.
        let later = vec![0.2; 3 * block];
        let loud = loudest(&mut levels, RMS_BLOCK_SAMPLES / 2, &later, 3);
        assert_eq!((loud, levels.len()), (0.5, 3));
        let later = vec![0.2; 3 * block];
        let loud = loudest(&mut levels, RMS_BLOCK_SAMPLES, &later, 3);
        assert!((loud - 0.2).abs() < 1e-3, "{loud}");
    }
}
