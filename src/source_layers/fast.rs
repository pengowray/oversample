//! Which tiles the fast network makes, and when.
//!
//! It needs no queue: each time a worker is free, [`next_run`] looks at where the view and the
//! play position are now. While a recording plays, the tiles at the play position come first and
//! then those after it, up to [`AHEAD_S`] past the view, so that they are there before the view
//! gets to them. When the network can't keep up, this leaves out the tiles that would be too
//! late. While the view stands still, its middle comes first, then what follows it. For live
//! sound, [`live`] says which run is next.

use super::{cache, live, worker, Quality, Target, TILE_SAMPLES};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_ipc::source_layers::{COLUMNS, CONTEXT, HOP, RUN_SAMPLES};
use std::cell::{Cell, RefCell};
use wasm_bindgen_futures::spawn_local;
use worker::FAST_TILES;

/// How much sound after the view is computed beforehand, in seconds.
const AHEAD_S: f64 = 1.0;
/// The most tiles after the view: a view of a few ms needs no more.
const AHEAD_TILES: u64 = 24;
/// The workers stop when they have had nothing to do for this long.
const IDLE_MS: i32 = 60_000;
/// A part of the recording that could not be read is tried again after this long.
const READ_AGAIN_MS: f64 = 10_000.0;

/// The tiles of one run, by the first one. A file's runs start at multiples of [`FAST_TILES`].
type Run = (Target, u64);

thread_local! {
    /// The runs being computed: file, channels, first tile.
    static UNDER_WAY: RefCell<Vec<cache::Key>> = const { RefCell::new(Vec::new()) };
    /// The runs whose sound could not be read, and when that was: a damaged part of a file.
    static UNREADABLE: RefCell<Vec<(cache::Key, f64)>> = const { RefCell::new(Vec::new()) };
    static RUNNERS: Cell<usize> = const { Cell::new(0) };
    /// Goes up with every run, for [`stop_when_idle`].
    static RUNS: Cell<u32> = const { Cell::new(0) };
    /// [`stop_when_idle`] waits.
    static WAITING: Cell<bool> = const { Cell::new(false) };
    /// The time from the start of a run to its pictures, in ms: the mean of the last few.
    static RUN_MS: Cell<f64> = const { Cell::new(200.0) };
    /// The same for the network's part of it.
    static NETWORK_MS: Cell<f64> = const { Cell::new(0.0) };
}

/// The time of a run of [`FAST_TILES`] tiles in ms, and the network's part of it, for the test
/// hook.
pub fn run_ms() -> (f64, f64) {
    (RUN_MS.get(), NETWORK_MS.get())
}

/// `tiles` in the order they are wanted while the sound plays at tile `play`: from there on, and
/// then backwards from it.
fn in_play_order(tiles: &mut [u64], play: u64) {
    tiles.sort_by_key(|&k| (k < play, k.abs_diff(play)));
}

/// The next run for the view, if a tile in it is missing. Reads without tracking.
fn next_run(state: AppState) -> Option<Run> {
    let sl = state.source_layers;
    if sl.enabled().try_get_untracked() != Some(true) {
        return None;
    }
    let t = untrack(|| super::target(state))?;
    let mut tiles = super::view_tiles(state, &t);
    if t.source.is_none() {
        let first = live::next_run(state, &t, &tiles, RUN_MS.get())?;
        return Some((t, first));
    }
    let last = tiles.iter().copied().max()?;
    let rate = f64::from(t.rate);
    let ahead = ((AHEAD_S * rate / TILE_SAMPLES as f64).ceil() as u64).min(AHEAD_TILES);
    let end = t.total.div_ceil(TILE_SAMPLES);
    tiles.truncate(super::VIEW_TILE_LIMIT);
    tiles.extend((last + 1..=last + ahead).take_while(|&k| k < end));
    if state.playback.is_playing().get_untracked() {
        // Where the sound will be when the run is done.
        let at = state.playback.playhead_time().get_untracked() + RUN_MS.get() / 1000.0;
        in_play_order(&mut tiles, (at * rate) as u64 / TILE_SAMPLES);
    }
    let first = tiles
        .into_iter()
        .map(|k| k / FAST_TILES as u64 * FAST_TILES as u64);
    first
        .into_iter()
        .find(|&first| !under_way(&t, first) && missing(&t, first) && !unreadable(&t, first))
        .map(|first| (t, first))
}

fn under_way(t: &Target, first: u64) -> bool {
    UNDER_WAY.with_borrow(|u| u.contains(&cache::key_of(t, first, Quality::Fast)))
}

fn unreadable(t: &Target, first: u64) -> bool {
    let key = cache::key_of(t, first, Quality::Fast);
    let since = js_sys::Date::now() - READ_AGAIN_MS;
    UNREADABLE.with_borrow(|u| u.iter().any(|(k, at)| *k == key && *at > since))
}

/// A tile of the run has no pictures, not even better ones that can be shown.
fn missing(t: &Target, first: u64) -> bool {
    let end = t.total.div_ceil(TILE_SAMPLES);
    (first..(first + FAST_TILES as u64).min(end)).any(|k| cache::drawn_key(t, k).is_none())
}

/// Starts work on what the view lacks. Cheap when there is nothing to do.
pub fn start(state: AppState) {
    if RUNNERS.get() >= worker::pool_size(Quality::Fast) || next_run(state).is_none() {
        return;
    }
    RUNNERS.set(RUNNERS.get() + 1);
    // A runner starts the next one when it has taken its run.
    spawn_local(async move {
        let stopped = runner(state).await;
        RUNNERS.set(RUNNERS.get() - 1);
        if stopped {
            // The overlay may have been turned on again meanwhile.
            start(state);
        }
        if RUNNERS.get() == 0 {
            stop_when_idle();
        }
    });
}

/// Stops the workers if nothing starts a run for a while.
pub(super) fn stop_when_idle() {
    // Live sound gets here several times a second.
    if WAITING.replace(true) {
        return;
    }
    spawn_local(async move {
        loop {
            let runs = RUNS.get();
            crate::web_util::sleep_ms(IDLE_MS).await;
            if RUNS.get() == runs && RUNNERS.get() == 0 {
                break;
            }
        }
        WAITING.set(false);
        worker::stop(Quality::Fast);
    });
}

/// Computes runs until the view has all its tiles. True when the workers were stopped.
async fn runner(state: AppState) -> bool {
    let on = || state.source_layers.enabled().try_get_untracked() == Some(true);
    while let Some((t, first)) = next_run(state) {
        if t.source.is_none() {
            let Some((run, samples)) = live::take_run(state, &t, first) else {
                return false;
            };
            // A second runner for a gap before the newest sound.
            start(state);
            let before = js_sys::Date::now();
            match run_network(samples).await {
                Ok(tiles) => {
                    note_time(before);
                    run.keep(tiles);
                    tiles_ready(state);
                    continue;
                }
                Err(e) => {
                    run.failed();
                    return ended(state, e);
                }
            }
        }
        let key = cache::key_of(&t, first, Quality::Fast);
        UNDER_WAY.with_borrow_mut(|u| u.push(key));
        // A second runner beside this one.
        start(state);
        let before = js_sys::Date::now();
        let made = compute(&t, first, on).await;
        UNDER_WAY.with_borrow_mut(|u| u.retain(|k| *k != key));
        match made {
            Ok(None) => UNREADABLE.with_borrow_mut(|u| {
                let now = js_sys::Date::now();
                u.retain(|(k, at)| *k != key && *at > now - READ_AGAIN_MS);
                u.push((key, now));
            }),
            Ok(Some(tiles)) => {
                note_time(before);
                // The file was closed meanwhile.
                let open = t
                    .source
                    .as_ref()
                    .is_some_and(|s| state.file_has_source(t.file_id, s));
                if !open {
                    continue;
                }
                for (tile, packed) in (first..).zip(tiles) {
                    cache::insert(cache::key_of(&t, tile, Quality::Fast), packed);
                }
                tiles_ready(state);
            }
            Err(e) => return ended(state, e),
        }
    }
    false
}

/// A run that began at `before` is done.
fn note_time(before: f64) {
    RUN_MS.set(0.7 * RUN_MS.get() + 0.3 * (js_sys::Date::now() - before).min(3000.0));
}

fn tiles_ready(state: AppState) {
    let ready = state.source_layers.tiles_ready();
    let _ = ready.try_update(|n| *n = n.wrapping_add(1));
}

/// The network can't go on. True when its workers were stopped.
fn ended(state: AppState, why: worker::Failure) -> bool {
    match why {
        worker::Failure::Stopped => true,
        worker::Failure::Load(e) | worker::Failure::Run(e) => {
            super::give_up(state, Quality::Fast, e);
            false
        }
    }
}

/// The packed pictures of the tiles in `samples`.
async fn run_network(samples: Vec<f32>) -> Result<Vec<Vec<u8>>, worker::Failure> {
    RUNS.set(RUNS.get().wrapping_add(1));
    let id = worker::take(Quality::Fast, super::ModelSource::Stored).await?;
    let (tiles, ms) = worker::run(id, samples).await?;
    NETWORK_MS.set(ms);
    Ok(tiles)
}

/// The packed pictures of [`FAST_TILES`] tiles from `first` on. `None` when the sound there can't
/// be read. `wanted` is asked once the sound is read: without it no worker is started.
pub async fn compute(
    t: &Target,
    first: u64,
    wanted: impl Fn() -> bool,
) -> Result<Option<Vec<Vec<u8>>>, worker::Failure> {
    let from = (first as i64 * COLUMNS as i64 - CONTEXT as i64) * HOP as i64;
    let Some(samples) = super::chunk(t, from, RUN_SAMPLES, super::level::FAST_HISS).await else {
        return Ok(None);
    };
    if !wanted() {
        return Err(worker::Failure::Stopped);
    }
    run_network(samples).await.map(Some)
}

#[cfg(test)]
mod tests {
    use super::in_play_order;

    #[test]
    fn tiles_after_the_play_position_come_first() {
        let mut tiles = vec![4, 5, 3, 6, 2, 7, 8, 9];
        in_play_order(&mut tiles, 5);
        assert_eq!(tiles, [5, 6, 7, 8, 9, 4, 3, 2]);
        // The play position is before the view or after it.
        in_play_order(&mut tiles, 0);
        assert_eq!(tiles, [2, 3, 4, 5, 6, 7, 8, 9]);
        in_play_order(&mut tiles, 20);
        assert_eq!(tiles, [9, 8, 7, 6, 5, 4, 3, 2]);
    }
}
