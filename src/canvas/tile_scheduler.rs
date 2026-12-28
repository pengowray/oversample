use crate::audio::streaming_playback::effective_ps_offset;
use crate::canvas::spectrogram_renderer::FlowAlgo;
use crate::canvas::tile_cache::TILE_COLS;
use crate::canvas::xform_picture::PictureXform;
use crate::canvas::{spectral_store, tile_cache, tile_work};
use crate::dsp::heterodyne::{CombBands, CombTuning};
use crate::dsp::pitch_shift::PitchFactor;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile, PlaybackMode};
use leptos::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

/// Tiles past the edge of the view that are asked for while it scrolls
/// toward them (see `schedule_normal_tiles`).
const SCROLL_LOOKAHEAD_TILES: usize = 2;

/// How many full tiles of the view are asked for at a time where quick ones
/// come first (`tile_cache::has_quick_tiles`): in a timeline, of all its clips
/// together. The rest of the task limit is left for quick tiles.
const FULL_TILES_AT_ONCE: usize = 2;

/// The tiles `first_tile..=last_tile` in order of their distance from
/// `middle`, which is one of them.
fn visible_tile_order(first_tile: usize, last_tile: usize, middle: usize) -> Vec<usize> {
    let mut order = Vec::with_capacity(last_tile - first_tile + 1);
    order.push(middle);

    let mut distance = 1usize;
    while order.len() < last_tile - first_tile + 1 {
        if let Some(left) = middle.checked_sub(distance) {
            if left >= first_tile {
                order.push(left);
            }
        }
        let right = middle + distance;
        if right <= last_tile {
            order.push(right);
        }
        distance += 1;
    }

    order
}

/// The part of a file with `total_cols` baseline columns that a view of
/// `display_w` pixels shows, as a start and an end in baseline columns.
/// `scroll_col` is negative when the view starts before the recording (with
/// the playhead in the middle or at the right). `None` when the view shows no
/// part of the file.
pub fn visible_columns(
    scroll_col: f64,
    display_w: f64,
    zoom: f64,
    total_cols: usize,
) -> Option<(f64, f64)> {
    let total = total_cols as f64;
    let start = scroll_col.max(0.0).min((total - 1.0).max(0.0));
    let end = (scroll_col + display_w / zoom).min(total);
    (end > start).then_some((start, end))
}

/// The tiles of one level that a view of a file shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TilesInView {
    lod: u8,
    first: usize,
    last: usize,
    /// The tile in the middle of the view.
    centre: usize,
    /// How many tiles the file has at this level.
    count: usize,
}

impl TilesInView {
    /// The tiles of level `lod` in a view of the baseline columns `start` to
    /// `end` ([`visible_columns`]), for a file with `count` tiles at that
    /// level. `None` when none of them are in view. The last baseline column
    /// can reach past the end of a finer level's last tile (by up to a
    /// baseline hop less the level's hop). A tile past that is never made, so
    /// asking for it would retry every 250 ms.
    fn new(lod: u8, (start, end): (f64, f64), count: usize) -> Option<Self> {
        let (first, last) = tile_cache::tiles_over(lod, start, end);
        let last = last.min(count.checked_sub(1)?);
        let centre = (start + end) / 2.0 * tile_cache::lod_ratio(lod) / TILE_COLS as f64;
        (last >= first).then(|| Self {
            lod,
            first,
            last,
            centre: (centre as usize).clamp(first, last),
            count,
        })
    }

    /// The tiles, the one in the middle of the view first.
    fn from_middle(&self) -> Vec<usize> {
        visible_tile_order(self.first, self.last, self.centre)
    }

    /// The next tile to come into a view that scrolls in direction `dir`.
    fn next(&self, dir: Option<i8>) -> Option<usize> {
        match dir? {
            d if d > 0 => Some(self.last + 1).filter(|&t| t < self.count),
            _ => self.first.checked_sub(1),
        }
    }

    /// The next `n` tiles to come into a view that scrolls in direction `dir`.
    fn ahead(&self, dir: Option<i8>, n: usize) -> Vec<usize> {
        let nth = |k| match dir? {
            d if d > 0 => Some(self.last + k).filter(|&t| t < self.count),
            _ => self.first.checked_sub(k),
        };
        (1..=n).map_while(nth).collect()
    }

    /// The tiles that `missing` says are not in the cache, out of those in view
    /// and the next one in direction `dir`. That next one is first in the list.
    fn missing(&self, dir: i8, missing: impl Fn(u8, usize) -> bool) -> Vec<usize> {
        newest_first(self.first, self.last, dir)
            .into_iter()
            .filter(|&t| t < self.count && missing(self.lod, t))
            .collect()
    }
}

/// The tiles `first..=last` and the next one in direction `dir`, starting
/// with that next one.
fn newest_first(first: usize, last: usize, dir: i8) -> Vec<usize> {
    if dir < 0 {
        (first.saturating_sub(1)..=last).collect()
    } else {
        (first..=last + 1).rev().collect()
    }
}

/// Tells `tile_work` whether the scrolling main view lacks tiles (`missing`).
/// When it has lacked them for a while (`tile_work::behind`), drops the
/// requests for tiles outside the view (`drop_outside`) and asks for the
/// missing baseline tiles (`ask`). `own` are the tiles of the view's own
/// level. `baseline` is `None` when that level is the baseline. Runs before
/// the view's own tiles are asked for, because those can fill the limit of
/// tile tasks.
fn catch_up(
    own: TilesInView,
    baseline: Option<TilesInView>,
    missing: impl Fn(u8, usize) -> bool,
    drop_outside: impl Fn(),
    ask: impl Fn(u8, usize),
) {
    let Some(dir) = tile_work::scroll_direction() else {
        return;
    };
    let own_missing = !own.missing(dir, &missing).is_empty();
    let baseline_missing = match &baseline {
        Some(b) if own_missing => b.missing(dir, &missing),
        _ => Vec::new(),
    };
    let picture_missing = own_missing && (baseline.is_none() || !baseline_missing.is_empty());
    tile_work::note_lacking(own_missing, picture_missing);
    if !tile_work::behind() {
        return;
    }
    drop_outside();
    for t in baseline_missing {
        ask(tile_cache::LOD_BASELINE, t);
    }
}

/// Drops the requests for tiles that are neither in the main view nor among
/// the next `ahead` tiles to come into it. Not during an MP4 export, which
/// asks for tiles outside the view.
fn drop_outside_view(state: AppState, file_id: u64, ahead: usize) {
    if state.export.progress().get_untracked().is_none() {
        tile_cache::cancel_outside_view(file_id, ahead);
    }
}

/// What the tiles that [`schedule_normal_tiles`] asks for are drawn in.
#[derive(Clone, Copy, PartialEq)]
pub enum TilesFor {
    /// The main view of one file, which `tile_work::note_view` describes.
    MainView,
    /// A clip of a timeline.
    TimelineClip,
    /// A frame of an MP4, which waits until its tiles are the full ones.
    Export,
}

/// Schedule missing normal/reassignment tiles for the visible viewport.
///
/// Called from the render Effect after blitting, to ensure tiles are being
/// computed for the current viewport.
pub fn schedule_normal_tiles(
    state: AppState,
    file_id: u64,
    total_cols: usize,
    scroll_col: f64,
    zoom: f64,
    display_w: f64,
    time_res: f64,
    is_playing: bool,
    line_on: bool,
    tiles_for: TilesFor,
    disposed: &Arc<AtomicBool>,
) {
    let ideal_lod = tile_cache::select_lod(zoom);
    let total_samples = tile_cache::file_total_samples(&state, file_id);
    let level = |columns, lod| {
        TilesInView::new(
            lod,
            columns,
            tile_cache::tile_count_for_samples(total_samples, lod),
        )
    };

    let Some(columns) = visible_columns(scroll_col, display_w, zoom, total_cols) else {
        return;
    };
    let Some(own) = level(columns, ideal_lod) else {
        return;
    };

    // Cancel stale in-flight entries far from viewport
    let keep_cancel = (own.last - own.first + 1).max(10) * 3;

    // During playback, also protect tiles near the pre-play scroll position
    if is_playing {
        let pre_scroll = state.view.pre_play_scroll().get_untracked();
        let pre_start = (pre_scroll / time_res).max(0.0);
        let before_play = visible_columns(pre_start, display_w, zoom, total_cols)
            .and_then(|columns| level(columns, ideal_lod));
        let centres: Vec<_> = std::iter::once(own)
            .chain(before_play)
            .map(|view| (view.centre, keep_cancel))
            .collect();
        tile_cache::cancel_far_in_flight_multi(file_id, ideal_lod, &centres);
    } else {
        tile_cache::cancel_far_in_flight(file_id, ideal_lod, own.centre, keep_cancel);
    }

    let is_loading = state.is_opening_file();
    let use_line = line_on && ideal_lod > 1;

    // Not at the levels coarser than the baseline: one of their tiles is the
    // work of 4 or 16 baseline tiles, so it takes longer than
    // `BEHIND_AFTER_MS` on a fast computer too, and it stays in view for many
    // seconds. Those levels have quick tiles instead (below). Not while the
    // mic is open: a browser's mic hands over its sound on this thread every
    // 11 to 21 ms at 384 to 192 kHz.
    let main_view = tiles_for == TilesFor::MainView;
    let no_tile = |lod, t| tile_cache::get_tile(file_id, lod, t).is_none();
    let may_catch_up = main_view && !is_loading && !state.sound_in_untracked();
    if may_catch_up && ideal_lod >= tile_cache::LOD_BASELINE {
        let baseline = (ideal_lod > tile_cache::LOD_BASELINE)
            .then(|| level(columns, tile_cache::LOD_BASELINE))
            .flatten();
        catch_up(
            own,
            baseline,
            no_tile,
            || drop_outside_view(state, file_id, SCROLL_LOOKAHEAD_TILES),
            // Not from the spectral store: that waits until playback stops.
            |lod, t| tile_cache::schedule_tile_lod(state, file_id, lod, t),
        );
    } else if main_view {
        // Called every time, or what the view lacked before would go on
        // counting.
        let quick_missing = may_catch_up
            && tile_cache::has_quick_tiles(state, ideal_lod)
            && tile_work::scroll_direction()
                .is_some_and(|dir| !own.missing(dir, no_tile).is_empty());
        tile_work::note_lacking(false, quick_missing);
    }

    let tile_order = own.from_middle();
    let mut any_missing = false;

    // Where a full tile takes long, every tile in view gets a quick picture
    // before any of them gets the full one.
    let quick_first =
        tiles_for != TilesFor::Export && tile_cache::has_quick_tiles(state, ideal_lod);
    let mut full_tiles = usize::MAX;
    if quick_first {
        let ahead = tile_work::scroll_direction().filter(|_| main_view);
        for t in tile_order.iter().copied().chain(own.next(ahead)) {
            if tile_cache::get_tile(file_id, ideal_lod, t).is_none() {
                if main_view && tile_cache::at_spawn_limit() {
                    // Requests for full tiles that a fast scroll has left
                    // behind wait for the tiles in view, and fill the task
                    // limit after a few seconds.
                    drop_outside_view(state, file_id, 1);
                }
                tile_cache::schedule_quick_tile(state, file_id, ideal_lod, t);
                any_missing = true;
            }
        }
        full_tiles = if main_view {
            // The preload's full tiles are not counted.
            let asked = |&&t: &&usize| {
                tile_cache::get_tile(file_id, ideal_lod, t).is_some()
                    && tile_cache::magnitude_tile_active(file_id, ideal_lod, t)
            };
            FULL_TILES_AT_ONCE.saturating_sub(tile_order.iter().filter(asked).count())
        } else {
            FULL_TILES_AT_ONCE.saturating_sub(tile_cache::full_tiles_in_flight())
        };
    }

    for &t in &tile_order {
        // Schedule reassignment tiles when enabled (skip coarse overview LODs 0-1)
        let line_key = tile_cache::TileKey {
            file_id,
            lod: ideal_lod,
            tile_idx: t,
        };
        if use_line && !crate::canvas::reassign_line::has_line_tile(&line_key) {
            crate::canvas::reassign_line::schedule_line_tile(state, file_id, ideal_lod, t);
            any_missing = true;
        }

        // Always schedule normal tiles (for fallback and non-reassign mode)
        if full_tiles > 0
            && (!quick_first || tile_cache::get_tile(file_id, ideal_lod, t).is_some())
            && !tile_cache::has_full_tile(file_id, ideal_lod, t)
            && !tile_cache::magnitude_tile_active(file_id, ideal_lod, t)
        {
            tile_cache::schedule_tile_lod(state, file_id, ideal_lod, t);
            full_tiles -= 1;
            any_missing = true;
        }
    }

    // The view's own tile at the baseline level. At finer levels, the baseline
    // tile that is drawn until the view's own is ready. A coarser level never
    // draws baseline tiles (`tile_blit::for_each_visible_tile`).
    if !is_loading && ideal_lod >= tile_cache::LOD_BASELINE {
        for &t in &tile_order {
            let baseline = if ideal_lod == tile_cache::LOD_BASELINE {
                t
            } else {
                tile_cache::fallback_tile_info(ideal_lod, t, tile_cache::LOD_BASELINE).0
            };
            if tile_cache::get_tile(file_id, tile_cache::LOD_BASELINE, baseline).is_none() {
                ask_for_baseline_tile(state, file_id, baseline, total_cols);
                any_missing = true;
            }
        }
    }

    // While the view scrolls, the tiles just past the edge it is moving
    // toward are asked for too, so they are ready when they come into view.
    // A tile is computed in slices over several frames (`tile_work`), and the
    // background preload stops when the cache is nearly full. Not at the
    // levels coarser than the baseline: their tiles are computed from 4 or
    // 16 baseline tiles' worth of columns, and a tile being computed keeps
    // the turn until it is done, so the tiles in view would wait for them.
    let scroll_dir = if ideal_lod >= tile_cache::LOD_BASELINE {
        tile_work::scroll_direction()
    } else {
        None
    };
    for t in own.ahead(scroll_dir, SCROLL_LOOKAHEAD_TILES) {
        if tile_cache::get_tile(file_id, ideal_lod, t).is_none() {
            tile_cache::schedule_tile_lod(state, file_id, ideal_lod, t);
        }
    }

    // Recovery: if visible tiles are missing, force a retry after 250ms.
    // Skip the expensive count_missing_visible() call when the scheduling
    // loops above found no missing tiles (common case during panning).
    if !any_missing {
        return;
    }
    let missing = tile_cache::count_missing_visible(file_id, ideal_lod, own.first, own.last);
    if missing > 0 {
        let state_recovery = state;
        let disposed_rc = disposed.clone();
        let recovery_cb = Closure::once(move || {
            if disposed_rc.load(Ordering::Relaxed) {
                return;
            }
            state_recovery
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
        });
        let _ = web_sys::window()
            .unwrap()
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                recovery_cb.as_ref().unchecked_ref(),
                250,
            );
        recovery_cb.forget();
    }
}

/// Asks for baseline tile `t` of a file with `total_cols` baseline columns,
/// made from the spectral store when that holds all its columns.
fn ask_for_baseline_tile(state: AppState, file_id: u64, t: usize, total_cols: usize) {
    let start = t * TILE_COLS;
    let end = (start + TILE_COLS).min(total_cols);
    if spectral_store::has_store(file_id) && spectral_store::tile_complete(file_id, start, end) {
        tile_cache::schedule_tile_from_store(state, file_id, t);
    } else {
        tile_cache::schedule_tile_on_demand(state, file_id, t);
    }
}

/// Schedule missing flow tiles for the visible viewport.
pub fn schedule_flow_tiles(
    state: AppState,
    file_id: u64,
    total_cols: usize,
    scroll_col: f64,
    zoom: f64,
    display_w: f64,
    algo: FlowAlgo,
) {
    let count = |lod| {
        tile_cache::tile_count_for_samples(tile_cache::file_total_samples(&state, file_id), lod)
    };
    ask_for_missing(
        visible_columns(scroll_col, display_w, zoom, total_cols),
        zoom,
        0,
        count,
        |lod, t| tile_cache::get_flow_tile(file_id, lod, t).is_none(),
        |lod, t| tile_cache::schedule_flow_tile(state, file_id, lod, t, algo),
    );
}

/// Asks (`ask`) for the tiles that a view of the baseline columns `columns`
/// lacks (`missing`): those of the level for `zoom`, and at levels finer than
/// the baseline also the baseline tiles, which are drawn until those are
/// ready. While the view scrolls, also for the next `ahead` tiles of its own
/// level to come into it. `count` gives the number of tiles the file has at a level. `missing`
/// and `ask` take a level and a tile.
fn ask_for_missing(
    columns: Option<(f64, f64)>,
    zoom: f64,
    ahead: usize,
    count: impl Fn(u8) -> usize,
    missing: impl Fn(u8, usize) -> bool,
    ask: impl Fn(u8, usize),
) {
    let lod = tile_cache::select_lod(zoom);
    let Some(own) = columns.and_then(|c| TilesInView::new(lod, c, count(lod))) else {
        return;
    };
    for t in own.first..=own.last {
        if missing(lod, t) {
            ask(lod, t);
        }
        if lod > tile_cache::LOD_BASELINE {
            let (baseline, _, _) = tile_cache::fallback_tile_info(lod, t, tile_cache::LOD_BASELINE);
            if missing(tile_cache::LOD_BASELINE, baseline) {
                ask(tile_cache::LOD_BASELINE, baseline);
            }
        }
    }
    for t in own.ahead(tile_work::scroll_direction(), ahead) {
        if missing(lod, t) {
            ask(lod, t);
        }
    }
}

/// Schedule missing resonator tiles for the visible viewport.
///
/// Mirrors `schedule_flow_tiles` but targets the resonator cache. Also
/// schedules a baseline-LOD fallback so switching zoom feels smooth.
/// `main_view` is false for a clip of a timeline, which
/// `tile_work::note_view` does not describe.
pub fn schedule_resonator_tiles(
    state: AppState,
    file_id: u64,
    total_cols: usize,
    scroll_col: f64,
    zoom: f64,
    display_w: f64,
    main_view: bool,
) {
    let count = |lod| {
        tile_cache::resonator_tile_count_for_samples(
            tile_cache::file_total_samples(&state, file_id),
            lod,
        )
    };
    let columns = visible_columns(scroll_col, display_w, zoom, total_cols);
    let missing = |lod, t| tile_cache::get_resonator_tile(file_id, lod, t).is_none();
    let ask = |lod, t| tile_cache::schedule_resonator_tile(state, file_id, lod, t);
    let level = |lod| columns.and_then(|c| TilesInView::new(lod, c, count(lod)));

    // The same levels as in `schedule_normal_tiles`, and as there not while
    // the mic is open.
    let lod = tile_cache::select_lod(zoom);
    if let Some(own) = level(lod).filter(|_| main_view) {
        if lod >= tile_cache::LOD_BASELINE && !state.sound_in_untracked() {
            catch_up(
                own,
                (lod > tile_cache::LOD_BASELINE)
                    .then(|| level(tile_cache::LOD_BASELINE))
                    .flatten(),
                missing,
                || tile_cache::cancel_resonators_outside_view(file_id, SCROLL_LOOKAHEAD_TILES),
                ask,
            );
        } else {
            tile_work::note_lacking(false, false);
        }
    }
    ask_for_missing(columns, zoom, SCROLL_LOOKAHEAD_TILES, count, missing, ask);
}

/// What the playback mode's part of XForm makes tiles with.
#[derive(Clone, Copy, PartialEq)]
struct ModeOfTiles {
    /// The pitch shift that is added to the mode. (A time expansion that is added
    /// changes only the axis labels, as the mode TE does.)
    pitch: PitchFactor,
    own: OwnOfMode,
}

#[derive(Clone, Copy, PartialEq)]
enum OwnOfMode {
    None,
    Het {
        /// Frequency, low-pass and comb spacing, in Hz.
        hz: [f64; 3],
        carriers: u32,
        /// While Comb is chosen, also when the comb can't play the recording: then
        /// there is one carrier, whatever `carriers` is.
        comb: Option<CombTuning>,
        /// They change only when an edge of the HFR band crosses into another
        /// one, not on every step of a drag.
        bands: Option<CombBands>,
    },
    PitchShift {
        factor: PitchFactor,
        offset_hz: f64,
    },
    ZeroCrossing {
        factor: f64,
        /// ZC division filters from just below it.
        lowest_bat_hz: f32,
        /// The open file's peak.
        reference: f32,
    },
}

impl ModeOfTiles {
    /// Tracked.
    fn of(state: AppState) -> Self {
        let t = state.transform;
        let mode = state.playback.mode().get();
        let own = match mode {
            PlaybackMode::Normal | PlaybackMode::TimeExpansion => OwnOfMode::None,
            PlaybackMode::Heterodyne => OwnOfMode::Het {
                hz: [
                    t.het_frequency().get(),
                    t.het_cutoff().get(),
                    t.het_comb_spacing().get(),
                ],
                carriers: t.het_comb_count().get(),
                comb: t.het_ssb_comb().get().then(|| t.het_comb().get()),
                bands: crate::components::mode_button::ssb_bands(state),
            },
            PlaybackMode::PitchShift => {
                let factor = t.ps_factor().get();
                let offset = t.ps_offset_hz().get();
                OwnOfMode::PitchShift {
                    factor,
                    // The band's low edge limits an offset that lowers. It is
                    // read only then: it changes on every step of a drag.
                    offset_hz: if offset < 0.0 {
                        effective_ps_offset(offset, state.filter.band_ff_freq_lo().get(), factor)
                    } else {
                        offset
                    },
                }
            }
            PlaybackMode::ZeroCrossing => OwnOfMode::ZeroCrossing {
                factor: t.zc_factor().get(),
                lowest_bat_hz: state.lowest_bat_hz(),
                reference: state.zc_reference(),
            },
        };
        ModeOfTiles {
            pitch: t.after().get().of(mode).pitch,
            own,
        }
    }
}

fn draw_again(state: AppState) {
    state
        .viewmode
        .tile_ready_signal()
        .update(|n| *n = n.wrapping_add(1));
}

/// Runs `clear` and draws the view again each time that `made_with`, the settings
/// that a cache's tiles are made with, has another value.
fn clear_when_changed<T: PartialEq + Send + Sync + 'static>(
    state: AppState,
    made_with: impl Fn() -> T + Send + Sync + 'static,
    clear: impl Fn() + 'static,
) {
    let made_with = Memo::new(move |_| made_with());
    Effect::new(move |before: Option<()>| {
        made_with.with(|_| ());
        if before.is_some() {
            clear();
            draw_again(state);
        }
    });
}

/// Starts the Effects that clear the tiles when a setting they are made with
/// changes, and those that keep the tiles of other files within limits. Call once
/// at startup, not from a view: tiles are kept while no view shows them, and a
/// setting can change then too. So the tiles in a cache always fit the present
/// settings, whichever file they are of.
pub fn install(state: AppState) {
    // In a timeline several files are open.
    let open_file = Memo::new(move |_| {
        if state.timeline.active().with(Option::is_some) {
            None
        } else {
            state.current_file_id_tracked()
        }
    });
    Effect::new(move || {
        if let Some(id) = open_file.get() {
            tile_cache::file_opened(id);
        }
    });

    clear_when_changed(
        state,
        move || (state.spect.display().get(), state.flow.enabled().get()),
        tile_cache::clear_flow_cache,
    );

    // "Smear" too: a Dual FFT tile holds smear amounts only for Rose, and smoothed
    // levels only for Smooth.
    clear_when_changed(
        state,
        move || (state.spect.fft_mode().get(), state.spect.smear().get()),
        || {
            tile_cache::clear_all_tiles();
            tile_cache::clear_flow_cache();
            crate::canvas::reassign_line::clear_all();
        },
    );

    // XForm's part of the picture.
    clear_when_changed(
        state,
        move || {
            let PictureXform { mode, resample, .. } = PictureXform::of_tiles(state);
            (resample, mode.then(|| ModeOfTiles::of(state)))
        },
        tile_cache::clear_all_tiles,
    );

    // The HET display retunes to the selection's frequency band, like
    // playback. Redraw once the band is drawn (pointer released), not on
    // every step of the drag.
    {
        let drawn_band = StoredValue::new(None::<(Option<f64>, Option<f64>)>);
        Effect::new(move || {
            let _ = (
                state.interaction.selection().get(),
                state.interaction.active_focus().get(),
                state.annotations.selected_ids().get(),
            );
            // The band of a selected annotation can change.
            state.annotations.store().track();
            if state.interaction.pointer_is_down().get() {
                return;
            }
            let band = crate::audio::playback::effective_selection(&state)
                .map(|sel| (sel.freq_low, sel.freq_high))
                .filter(|(lo, hi)| lo.is_some() || hi.is_some());
            if band == drawn_band.get_value() {
                return;
            }
            drawn_band.set_value(band);
            let het_display = PictureXform::of_tiles_now(state).mode
                && state.playback.mode().get_untracked() == crate::state::PlaybackMode::Heterodyne;
            if het_display {
                tile_cache::clear_all_tiles();
                draw_again(state);
            }
        });
    }

    // The lowest bat frequency is the line's lower limit.
    clear_when_changed(
        state,
        move || (state.spect.loudest_freq_line().get(), state.lowest_bat_hz()),
        crate::canvas::reassign_line::clear_all,
    );

    clear_when_changed(
        state,
        move || {
            let r = state.resonator;
            (
                (r.bandwidth_hz().get(), r.bandwidth_auto().get()),
                (r.alpha_mode().get(), r.q().get()),
                (r.hybrid_mode().get(), r.fft_mode().get(), r.layout().get()),
            )
        },
        tile_cache::clear_resonator_cache,
    );

    // Viewport-zoom: debounce view-freq-range changes for 500ms, then commit
    // the new range to resonator_viewport_range and clear the resonator
    // cache so tiles recompute with bins concentrated on the new viewport.
    //
    // The debouncer uses a monotonically-increasing generation so every view
    // change invalidates all pending timers; only the most recent timer
    // gets to commit.
    thread_local! {
        static VIEWPORT_DEBOUNCE_GEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    // Of the open file, or of a timeline that is open without one.
    let top_hz = Memo::new(move |_| {
        let of_file = state.library.current_index().get().and_then(|idx| {
            let top = |files: &Vec<LoadedFile>| files.get(idx).map(|f| f.spectrogram.max_freq);
            state.library.files().with(top)
        });
        let in_timeline = state.timeline.active().with(Option::is_some);
        of_file.or(in_timeline.then_some(192_000.0))
    });
    Effect::new(move || {
        let enabled = state.resonator.viewport_bins().get();
        let min = state.view.min_display_freq().get();
        let max = state.view.max_display_freq().get();

        if !enabled {
            // Disabling reverts to full-Nyquist bins immediately.
            if state.resonator.viewport_range().get_untracked().is_some() {
                state.resonator.viewport_range().set(None);
                tile_cache::clear_resonator_cache();
                draw_again(state);
            }
            // Even with the feature off, bump the generation so any
            // already-scheduled timer becomes stale.
            VIEWPORT_DEBOUNCE_GEN.with(|g| g.set(g.get().wrapping_add(1)));
            return;
        }

        // Target range at the moment of this change.
        let target_lo = min.unwrap_or(0.0);
        let Some(file_max) = top_hz.get() else {
            return;
        };
        let target_hi = max.unwrap_or(file_max).min(file_max);
        if target_hi <= target_lo + 1.0 {
            return;
        }
        let target = (target_lo, target_hi);

        // Bump generation — any in-flight timers are now stale.
        let my_gen = VIEWPORT_DEBOUNCE_GEN.with(|g| {
            let next = g.get().wrapping_add(1);
            g.set(next);
            next
        });

        // Skip if already matches current committed range.
        if state.resonator.viewport_range().get_untracked() == Some(target) {
            return;
        }

        let cb = Closure::once(move || {
            if VIEWPORT_DEBOUNCE_GEN.with(|g| g.get()) != my_gen {
                return;
            }
            // Verify the viewport is still what we want to commit (the
            // user might have toggled the feature off mid-debounce).
            if !state.resonator.viewport_bins().get_untracked() {
                return;
            }
            let min_now = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
            let max_now = state
                .view
                .max_display_freq()
                .get_untracked()
                .unwrap_or(file_max)
                .min(file_max);
            if (min_now - target_lo).abs() > 0.5 || (max_now - target_hi).abs() > 0.5 {
                // View shifted after the last settled point — don't
                // commit a stale target; the current Effect run will
                // schedule a fresh timer for the new value.
                return;
            }
            state.resonator.viewport_range().set(Some(target));
            tile_cache::clear_resonator_cache();
            draw_again(state);
        });

        if let Some(win) = web_sys::window() {
            let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(
                cb.as_ref().unchecked_ref(),
                500,
            );
        }
        cb.forget();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_that_starts_before_the_recording_shows_only_its_first_part() {
        assert_eq!(
            visible_columns(500.0, 1000.0, 1.0, 9000),
            Some((500.0, 1500.0))
        );
        // 600 of the 1000 pixels are before 0 s.
        assert_eq!(
            visible_columns(-600.0, 1000.0, 1.0, 9000),
            Some((0.0, 400.0))
        );
        assert_eq!(visible_columns(-600.0, 1000.0, 2.0, 9000), None);
        // A view that ends after the recording.
        assert_eq!(
            visible_columns(8500.0, 1000.0, 1.0, 9000),
            Some((8500.0, 9000.0))
        );
        assert_eq!(visible_columns(0.0, 1000.0, 1.0, 0), None);
    }

    #[test]
    fn a_view_has_the_tiles_its_columns_are_in() {
        let own = |lod, start: f64, end: f64, count| {
            TilesInView::new(lod, (start, end), count).map(|v| (v.first, v.centre, v.last))
        };
        let cols = TILE_COLS as f64;
        let baseline = tile_cache::LOD_BASELINE;
        assert_eq!(own(baseline, 2.5 * cols, 5.5 * cols, 9), Some((2, 4, 5)));
        // A view that ends where a tile begins does not show that tile.
        assert_eq!(own(baseline, 2.0 * cols, 5.0 * cols, 9), Some((2, 3, 4)));
        // The same view one level coarser and one level finer.
        assert_eq!(own(1, 2.5 * cols, 5.5 * cols, 3), Some((0, 1, 1)));
        assert_eq!(own(3, 2.5 * cols, 5.5 * cols, 36), Some((10, 16, 21)));
        // No tiles past the file's last one.
        assert_eq!(own(baseline, 2.5 * cols, 5.5 * cols, 4), Some((2, 3, 3)));
        assert_eq!(own(baseline, 2.5 * cols, 5.5 * cols, 2), None);
        assert_eq!(own(baseline, 0.0, cols, 0), None);
    }

    #[test]
    fn the_next_tile_comes_first() {
        assert_eq!(newest_first(3, 5, 1), [6, 5, 4, 3]);
        assert_eq!(newest_first(3, 5, -1), [2, 3, 4, 5]);
        assert_eq!(newest_first(0, 2, -1), [0, 1, 2]);
    }
}
