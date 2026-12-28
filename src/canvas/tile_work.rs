// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Spectrogram tile computation in short slices on the main thread.
//!
//! A tile at a large FFT size (4096, 8192, Dual FFT) takes 20 to 50 ms to
//! compute in the browser. Computed in one go, each tile delayed a frame by
//! that much, so scrolling into parts not yet computed dropped frames.
//!
//! Tile tasks compute one tile at a time: a task calls [`take_turn`] before
//! its columns and waits there while another tile is being computed. When a
//! tile is done, the waiting tile that is visible and nearest the middle of
//! the view goes next, then the tiles ahead of the scroll or playback, then
//! the ones behind (see [`note_view`] and [`rank`]).
//!
//! Between columns the task calls [`Turn::pause`]. Each slice of work has a
//! time limit, shared by all tiles. While the view is moving or audio is
//! playing, tile work runs for up to [`SLICE_MOVING_MS`] after each drawn
//! frame, and stops at most [`FRAME_WORK_END_MS`] after the frame began.
//! Otherwise slices are [`SLICE_IDLE_MS`] long, with a yield to the
//! browser's event loop between them, so input is handled within that time.
//!
//! A slow device can't make the tiles of a scrolling view in that time: most
//! tiles were done only after they had left the view, which then showed the
//! blurred preview picture while audio played. So these rules apply when the
//! main view scrolls and has lacked tiles of its own level for
//! [`BEHIND_AFTER_MS`] ([`behind`], `tile_scheduler::catch_up`):
//! - The newest tiles go first ([`rank`]).
//! - Requests for tiles outside the view are dropped, except the next two to
//!   come into view.
//! - A view at a level finer than the baseline first gets baseline tiles,
//!   which cover more time for the same work.
//! - When baseline tiles have been missing for as long too, slices are
//!   [`SLICE_BEHIND_MS`] long. This lowers the frame rate.
//!
//! At the levels coarser than the baseline a "Dual FFT" tile takes 0.15 s to
//! 0.6 s even on a fast computer. Those views get quick pictures of their
//! tiles first (`tile_cache::has_quick_tiles`). A full tile that is being
//! computed lets the quick ones go before it ([`Turn::pause`]). When quick ones
//! have been missing for [`BEHIND_AFTER_MS`], slices are [`SLICE_BEHIND_MS`]
//! long, as for baseline tiles above.

use crate::canvas::tile_cache::{lod_ratio, TileKey, LOD_BASELINE, TILE_COLS};
use futures_channel::oneshot;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// Milliseconds of tile work after each drawn frame while the view is
/// moving or audio is playing. The rest of the frame (16.7 ms at 60 Hz) is
/// left for input and drawing. [`SLICE_BEHIND_MS`] replaces this limit and
/// [`FRAME_WORK_END_MS`] on a device that is too slow for them.
pub(crate) const SLICE_MOVING_MS: f64 = 7.0;
/// Milliseconds of tile work between yields to the event loop while the
/// view is still.
pub(crate) const SLICE_IDLE_MS: f64 = 12.0;
/// While the view is moving, tile work stops this long after the frame
/// began (ms), so the work, the frame's own drawing and the browser's fit in
/// one 16.7 ms frame at 60 Hz.
const FRAME_WORK_END_MS: f64 = 13.0;
/// Milliseconds of tile work after each drawn frame when parts of the
/// scrolling view have had neither a tile of its level nor a baseline tile
/// for [`BEHIND_AFTER_MS`]. Measured in 1:1 playback of a 192 kHz file with
/// the processor of a desktop slowed 4 times: with the rules for a view that
/// is behind, 97% of the view had tiles, at 45 frames a second. Without them,
/// 14%, at 58.
const SLICE_BEHIND_MS: f64 = 24.0;
/// How long the scrolling view lacks tiles before it counts as behind (ms).
/// A tile counts as lacking from when it is the next one to come into view.
/// At the baseline level, in 1:1 playback of a 192 kHz file, that is 680 ms
/// before it comes into view.
const BEHIND_AFTER_MS: f64 = 500.0;
/// The view counts as moving for this long after its scroll position or
/// zoom last changed.
const MOVING_FOR_MS: f64 = 400.0;
/// The longest wait for a frame. Hidden pages draw no frames.
const FRAME_WAIT_MAX_MS: i32 = 100;

/// Where the view is, for choosing which waiting tile goes next.
#[derive(Clone, Copy)]
struct ViewFocus {
    file_id: u64,
    lod: u8,
    /// The visible range in baseline (LOD 2) columns.
    start: f64,
    end: f64,
    /// +1 when the view last moved later in time, -1 when earlier, 0 when
    /// not known.
    dir: f64,
}

/// The part of a file that the main view drew last, in any of the views with tiles.
/// In baseline columns.
#[derive(Clone, Copy)]
struct Shown {
    file_id: u64,
    start: f64,
    /// Where the view goes when playback stops. Opening another file stops it.
    after_stop: f64,
    width: f64,
}

/// Since when the main view has lacked tiles in its present scroll (ms).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Lacking {
    /// A tile of the view's own level.
    own: Option<f64>,
    /// A tile of the view's own level, and a baseline tile too. At the levels
    /// that have quick tiles, a tile that has no picture yet.
    picture: Option<f64>,
}

impl Lacking {
    /// This record after a draw at `now` that lacks a tile of the view's own
    /// level (`own`) or a picture to draw meanwhile (`picture`).
    fn updated(self, own: bool, picture: bool, now: f64) -> Self {
        Self {
            own: own.then(|| self.own.unwrap_or(now)),
            picture: picture.then(|| self.picture.unwrap_or(now)),
        }
    }
}

/// True when something has been missing since `since` for
/// [`BEHIND_AFTER_MS`] or longer.
fn late(since: Option<f64>, now: f64) -> bool {
    since.is_some_and(|t| now - t >= BEHIND_AFTER_MS)
}

/// What a tile task computes, for choosing which one goes next.
#[derive(Clone, Copy, PartialEq)]
enum Work {
    /// A quick picture of the tile.
    Quick,
    /// The full tile.
    Full,
    /// The rest of a full tile that let quick ones go first.
    RestOfFull,
}

/// Tells whether a tile is still being asked for. Each tile cache has its own.
pub(crate) type AskedFor = fn(&TileKey) -> bool;

struct Waiter {
    key: TileKey,
    work: Work,
    asked: AskedFor,
    wake: oneshot::Sender<()>,
}

thread_local! {
    static FOCUS: Cell<Option<ViewFocus>> = const { Cell::new(None) };
    static SHOWN: Cell<Option<Shown>> = const { Cell::new(None) };
    /// When the view's scroll position or zoom last changed (ms).
    static LAST_MOVE_MS: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    /// When the view last scrolled at the same zoom (ms), and the direction
    /// it scrolled in: +1 later in time, -1 earlier. A zoom ends the scroll.
    static LAST_PAN_MS: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    static PAN_DIR: Cell<i8> = const { Cell::new(0) };
    static PLAYING: Cell<bool> = const { Cell::new(false) };
    /// How late the frames that [`after_frame`] waited for began, added up
    /// since a scan last left one free.
    static LATE_MS: Cell<f64> = const { Cell::new(0.0) };
    /// When the last slice of [`next_other_slice`] began.
    static LAST_OTHER_MS: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    /// Read only while the view scrolls. [`note_view`] clears it when a new
    /// scroll begins.
    static LACKING: Cell<Lacking> = const { Cell::new(Lacking { own: None, picture: None }) };
    /// True while a tile task holds the turn.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static WAITERS: RefCell<Vec<Waiter>> = const { RefCell::new(Vec::new()) };
    /// When the last frame that [`after_frame`] waited for began (ms).
    static FRAME_START_MS: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    /// End of the current slice of tile work (ms, `performance.now()`).
    static SLICE_END_MS: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    /// The channel that [`yield_task`] posts to, and the tasks waiting for
    /// their message.
    static YIELD_CHANNEL: RefCell<Option<web_sys::MessageChannel>> = const { RefCell::new(None) };
    static YIELD_QUEUE: RefCell<VecDeque<js_sys::Function>> = const { RefCell::new(VecDeque::new()) };
}

/// `performance.now()` in ms.
pub(crate) fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map(|p| p.now())
        .unwrap_or_else(js_sys::Date::now)
}

/// Records whether audio plays. The view moves then, whichever view it is.
pub(crate) fn set_playing(playing: bool) {
    PLAYING.with(|p| p.set(playing));
}

/// Records that a view without spectrogram tiles, such as the Wave view, has
/// scrolled or zoomed. The others are recorded by [`note_view`].
pub(crate) fn note_other_view_moved() {
    LAST_MOVE_MS.with(|t| t.set(now_ms()));
}

/// Records the view the spectrogram has just drawn: file, ideal level, and
/// the visible range in baseline columns. Called on every draw. A scroll or
/// zoom that keeps part of the previous range on screen marks the view as
/// moving. A jump to a range that shares no columns with the previous one,
/// or a change of file, does not: nothing on screen moves smoothly then, so
/// the tiles for the new range get the larger idle slices. A scroll at the
/// same zoom also sets the direction that [`scroll_direction`] returns.
pub(crate) fn note_view(file_id: u64, lod: u8, start_col: f64, end_col: f64) {
    let prev = FOCUS.with(|f| f.get());
    let mut dir = prev.map(|p| p.dir).unwrap_or(0.0);
    let moved = match prev {
        Some(p) if p.file_id == file_id => {
            let shift = start_col - p.start;
            if shift.abs() > 1e-9 {
                dir = shift.signum();
            }
            let changed = shift.abs() > 1e-9 || (end_col - p.end).abs() > 1e-9 || p.lod != lod;
            let overlaps = start_col < p.end && end_col > p.start;
            if changed && overlaps {
                let width = end_col - start_col;
                let same_zoom = p.lod == lod
                    && ((p.end - p.start) - width).abs() <= 1e-9 * width.abs().max(1.0);
                if same_zoom && shift.abs() > 1e-9 {
                    if scroll_direction().is_none() {
                        // A new scroll. A view that was still while its tiles
                        // were made has not shown that the device is slow.
                        LACKING.with(|l| l.set(Lacking::default()));
                    }
                    LAST_PAN_MS.with(|t| t.set(now_ms()));
                    PAN_DIR.with(|d| d.set(if shift > 0.0 { 1 } else { -1 }));
                } else if !same_zoom {
                    LAST_PAN_MS.with(|t| t.set(f64::NEG_INFINITY));
                }
            }
            changed && overlaps
        }
        _ => false,
    };
    if moved {
        LAST_MOVE_MS.with(|t| t.set(now_ms()));
    } else if prev.is_none_or(|p| p.file_id != file_id || !(start_col < p.end && end_col > p.start))
    {
        // A jump or a change of file ends the scroll too.
        LAST_PAN_MS.with(|t| t.set(f64::NEG_INFINITY));
    }
    FOCUS.with(|f| {
        f.set(Some(ViewFocus {
            file_id,
            lod,
            start: start_col,
            end: end_col,
            dir,
        }))
    });
}

/// While the view is scrolling at the same zoom: +1 when it scrolls later
/// in time, -1 when earlier. `None` while it is still, and after a zoom,
/// a jump or a change of file.
pub(crate) fn scroll_direction() -> Option<i8> {
    if now_ms() - LAST_PAN_MS.with(|t| t.get()) >= MOVING_FOR_MS {
        return None;
    }
    match PAN_DIR.with(|d| d.get()) {
        0 => None,
        d => Some(d),
    }
}

/// True when tile `key` covers part of the time range the spectrogram last
/// drew, at any level. Also true when that view is not known: no view
/// drawn yet, or a view of another file.
pub(crate) fn tile_in_view(key: &TileKey) -> bool {
    let Some(f) = FOCUS.with(|f| f.get()) else {
        return true;
    };
    if key.file_id != f.file_id {
        return true;
    }
    is_near(key, &f, None, 0)
}

/// Records the part of file `file_id` that the main view draws: `width` baseline
/// columns from `start`, or from `after_stop` once playback stops.
pub(crate) fn note_shown(file_id: u64, start: f64, after_stop: f64, width: f64) {
    SHOWN.with(|s| {
        s.set(Some(Shown {
            file_id,
            start,
            after_stop,
            width,
        }))
    });
}

/// False when tile `key` is of the file that the main view drew last, but not of the
/// part that is drawn first when that file is opened again.
pub(crate) fn shown_when_left(key: &TileKey) -> bool {
    let Some(s) = SHOWN.with(|s| s.get()).filter(|s| s.file_id == key.file_id) else {
        return true;
    };
    let (t0, t1) = tile_range(key);
    [s.start, s.after_stop]
        .iter()
        .any(|&from| t1 > from && t0 < from + s.width)
}

/// Records whether the main view lacks a tile of its own level (`own`), and
/// whether it lacks a baseline tile as well, or a quick one at the levels that
/// have those (`picture`). The view here includes the next tile to come into
/// view. Called when the main view is drawn, after [`note_view`].
pub(crate) fn note_lacking(own: bool, picture: bool) {
    let now = now_ms();
    LACKING.with(|l| l.set(l.get().updated(own, picture, now)));
}

/// True when the main view scrolls and has lacked tiles of its own level for
/// [`BEHIND_AFTER_MS`]. At high zoom that is so on every computer: the tiles
/// pass faster than they can be made.
pub(crate) fn behind() -> bool {
    scroll_direction().is_some() && late(LACKING.with(|l| l.get()).own, now_ms())
}

/// True when the main view scrolls and has lacked the tiles that are made
/// first, baseline or quick ones, for [`BEHIND_AFTER_MS`].
fn picture_behind() -> bool {
    scroll_direction().is_some() && late(LACKING.with(|l| l.get()).picture, now_ms())
}

/// Called when a timeline is drawn, whose clips [`note_view`] does not
/// describe. Their tiles are then not compared with the file that was shown
/// before the timeline.
pub(crate) fn forget_view() {
    FOCUS.with(|f| f.set(None));
    SHOWN.with(|s| s.set(None));
}

/// The time range of tile `key` in baseline columns.
fn tile_range(key: &TileKey) -> (f64, f64) {
    let ratio = lod_ratio(key.lod);
    (
        (key.tile_idx * TILE_COLS) as f64 / ratio,
        ((key.tile_idx + 1) * TILE_COLS) as f64 / ratio,
    )
}

/// True when tile `key` is in the view that was last drawn, or is one of the
/// next `ahead` tiles of its level to come into view.
pub(crate) fn near_view(key: &TileKey, ahead: usize) -> bool {
    FOCUS
        .with(|f| f.get())
        .is_none_or(|f| is_near(key, &f, scroll_direction(), ahead))
}

fn is_near(key: &TileKey, f: &ViewFocus, scroll: Option<i8>, ahead: usize) -> bool {
    let (t0, t1) = tile_range(key);
    let more = (t1 - t0) * ahead as f64;
    let (before, after) = match scroll {
        Some(d) if d > 0 => (0.0, more),
        Some(_) => (more, 0.0),
        None => (0.0, 0.0),
    };
    t1 > f.start - before && t0 < f.end + after
}

/// True while the view is moving or audio is playing.
fn moving() -> bool {
    PLAYING.with(|p| p.get()) || now_ms() - LAST_MOVE_MS.with(|t| t.get()) < MOVING_FOR_MS
}

/// Lower goes first. `active` is false for a request that has been
/// cancelled; its task only has to exit, so it goes first.
fn priority(key: &TileKey, work: Work, active: bool) -> f64 {
    if !active {
        return f64::NEG_INFINITY;
    }
    let view = FOCUS.with(|f| f.get());
    let rank = |behind| view.map_or(0.0, |f| rank(key, &f, behind));
    match work {
        Work::Quick if goes_first(key) => QUICK_RANK + rank(None),
        // A tile keeps its turn until it is done, but for quick ones.
        Work::RestOfFull => REST_RANK,
        _ => rank(scroll_direction().filter(|_| self::behind())),
    }
}

/// Added to the [`rank`] of a quick picture that [`goes_first`]. The sum is
/// below [`REST_RANK`].
const QUICK_RANK: f64 = -1e13;
/// [`priority`] of the rest of a full tile. Below every value of [`rank`].
const REST_RANK: f64 = -2e12;

/// True when a quick picture of tile `key` goes before all full tiles: the
/// tile is in the view and of its level, or is the next one to come into it.
/// True for every tile of a timeline ([`forget_view`]).
fn goes_first(key: &TileKey) -> bool {
    FOCUS.with(|f| f.get()).is_none_or(|f| {
        f.file_id == key.file_id && f.lod == key.lod && is_near(key, &f, scroll_direction(), 1)
    })
}

/// True when a quick picture that [`goes_first`] waits for its turn.
fn quick_tile_waits() -> bool {
    WAITERS.with(|w| {
        w.borrow()
            .iter()
            .any(|x| x.work == Work::Quick && goes_first(&x.key) && (x.asked)(&x.key))
    })
}

/// [`priority`] of an active request for a view at `f`. `behind` is the
/// scroll direction of a view that is [`behind`], else `None`.
fn rank(key: &TileKey, f: &ViewFocus, behind: Option<i8>) -> f64 {
    if key.file_id != f.file_id {
        return 3e12;
    }
    let (t0, t1) = tile_range(key);
    if let Some(dir) = behind.filter(|_| is_near(key, f, behind, 1)) {
        // Columns from the end of the tile to the edge where tiles come into
        // view, negative when it ends past the edge. The tiles there stay in
        // view longest. In order from the middle, a slow device finished
        // tiles just before they left the view.
        let from_new_edge = if dir > 0 { f.end - t1 } else { t0 - f.start };
        if key.lod == f.lod {
            return from_new_edge;
        }
        if key.lod == LOD_BASELINE && key.lod < f.lod {
            // A baseline tile covers more time for the same work, so baseline
            // tiles go before the view's own level: the one at the edge
            // first.
            return -1e12 + from_new_edge.abs();
        }
    }
    if t1 > f.start && t0 < f.end {
        // Visible: tiles at the level drawn first, then fallback levels,
        // each nearest the middle first.
        let mid = (f.start + f.end) * 0.5;
        let d = ((t0 + t1) * 0.5 - mid).abs();
        return if key.lod == f.lod { d } else { 1e12 + d };
    }
    // Columns from the nearest edge of the view, doubled behind the motion.
    let (gap, ahead) = if t0 >= f.end {
        (t0 - f.end, f.dir >= 0.0)
    } else {
        (f.start - t1, f.dir <= 0.0)
    };
    2e12 + if ahead { gap } else { gap * 2.0 }
}

/// The right to compute one tile's columns. Dropping it passes the turn to
/// the next waiting tile.
pub(crate) struct Turn {
    key: TileKey,
    quick: bool,
    asked: AskedFor,
}

/// Waits until no other tile is being computed and this one is next, then
/// returns its turn. `quick` is true for a quick picture of the tile.
pub(crate) async fn take_turn(key: TileKey, quick: bool) -> Turn {
    take_turn_while(
        key,
        quick,
        crate::canvas::tile_cache::magnitude_request_active,
    )
    .await
}

/// [`take_turn`] for a tile of another cache than the magnitude tiles'.
pub(crate) async fn take_turn_while(key: TileKey, quick: bool, asked: AskedFor) -> Turn {
    if BUSY.with(|b| b.replace(true)) {
        wait_for_turn(key, if quick { Work::Quick } else { Work::Full }, asked).await;
    }
    Turn { key, quick, asked }
}

/// Resolves when a task that has the turn passes it to this one.
fn wait_for_turn(
    key: TileKey,
    work: Work,
    asked: AskedFor,
) -> impl std::future::Future<Output = ()> {
    let (wake, woken) = oneshot::channel();
    WAITERS.with(|w| {
        w.borrow_mut().push(Waiter {
            key,
            work,
            asked,
            wake,
        })
    });
    async move {
        // The task that passes the turn on leaves `BUSY` set. If the sender is
        // dropped instead (it never is), the turn is taken anyway.
        let _ = woken.await;
        BUSY.with(|b| b.set(true));
    }
}

/// Gives the turn to the waiting task that goes next. A task that has gone
/// is passed over.
fn pass_turn_on() {
    loop {
        let next = WAITERS.with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|x| !x.wake.is_canceled());
            let best = w
                .iter()
                .enumerate()
                .map(|(i, x)| (i, priority(&x.key, x.work, (x.asked)(&x.key))))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
            best.map(|i| w.swap_remove(i))
        });
        match next {
            // BUSY stays set: the turn goes straight to the waiter.
            Some(waiter) => {
                if waiter.wake.send(()).is_ok() {
                    return;
                }
            }
            None => {
                BUSY.with(|b| b.set(false));
                return;
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        pass_turn_on();
    }
}

impl Turn {
    /// Called between columns. Returns at once while the current slice of
    /// tile work lasts; otherwise yields (after the next frame is drawn while
    /// the view is moving, else to the event loop) and starts a new slice.
    /// The task of a full tile also waits here while quick pictures of tiles
    /// in view are computed.
    pub(crate) async fn pause(&mut self) {
        if !self.quick && quick_tile_waits() {
            let rest = wait_for_turn(self.key, Work::RestOfFull, self.asked);
            pass_turn_on();
            rest.await;
        }
        let now = now_ms();
        if now < SLICE_END_MS.with(|s| s.get()) {
            return;
        }
        let end = if moving() {
            after_frame().await;
            let now = now_ms();
            moving_slice_end(now, FRAME_START_MS.with(|f| f.get()), picture_behind())
        } else {
            yield_task().await;
            now_ms() + SLICE_IDLE_MS
        };
        SLICE_END_MS.with(|s| s.set(end));
    }
}

/// When a slice of tile work that begins at `now` ends, while the view moves
/// (ms). `frame_start` is when the frame drawn last began, and
/// `picture_behind` what [`picture_behind`] returns.
fn moving_slice_end(now: f64, frame_start: f64, picture_behind: bool) -> f64 {
    if picture_behind {
        return now + SLICE_BEHIND_MS;
    }
    // A frame that took long to draw (new tiles, other work) leaves less time
    // before the next one, so the slice ends no later than
    // `FRAME_WORK_END_MS` after the frame began. At least one column is
    // computed per frame whatever the frame took.
    if now - frame_start < FRAME_WORK_END_MS {
        (now + SLICE_MOVING_MS).min(frame_start + FRAME_WORK_END_MS)
    } else if now - frame_start < 2.0 * FRAME_WORK_END_MS {
        now
    } else {
        // No frame was drawn (a hidden page): no frame to keep to.
        now + SLICE_MOVING_MS
    }
}

/// Milliseconds of work that is not for tiles, such as a measurement for the
/// sidebar, between two yields while the view is still.
const OTHER_IDLE_MS: f64 = 8.0;
/// The most after each drawn frame while the view moves or audio plays. The
/// pitch of a second of voiced sound takes about 100 ms, so this keeps the
/// pitch strip ahead of playback.
const OTHER_MOVING_MS: f64 = 5.0;
/// The same while tiles are being computed too, or when drawing the frame
/// has taken most of its time.
const OTHER_LEAST_MS: f64 = 1.5;
/// While the page is hidden. A slice then begins only every
/// [`FRAME_WAIT_MAX_MS`].
const OTHER_HIDDEN_MS: f64 = 30.0;
/// The least share of a frame's time on a device that draws few a second.
/// A few ms after each frame would be next to nothing there, and the pitch
/// strip would fall behind the play position.
const OTHER_SHARE: f64 = 0.15;
/// Frames further apart than this are of a device that draws few.
const SLOW_FRAME_MS: f64 = 25.0;
/// Slices further apart than this are of different work.
const OTHER_WORK_MS: f64 = 300.0;
/// While the view lacks even baseline tiles, other work gets one slice in
/// this many frames.
const OTHER_BEHIND_FRAMES: u32 = 10;

/// Waits until work that is not for tiles can go on, and returns how long its
/// next slice may last (ms).
pub(crate) async fn next_other_slice() -> f64 {
    if !moving() {
        yield_task().await;
        return OTHER_IDLE_MS;
    }
    let mut frames = 0;
    while frames < OTHER_BEHIND_FRAMES && (frames == 0 || picture_behind()) {
        after_frame().await;
        frames += 1;
    }
    if page_hidden() {
        return OTHER_HIDDEN_MS;
    }
    let now = now_ms();
    let since_last = now - LAST_OTHER_MS.with(|t| t.replace(now));
    let since_frame = now - FRAME_START_MS.with(|f| f.get());
    let frame = since_last / f64::from(frames);
    other_slice_ms(since_frame, frame, BUSY.with(|b| b.get()))
}

/// Milliseconds of work on a whole recording between two yields while the
/// view is still, and the most after each drawn frame while it moves.
const SCAN_MS: f64 = 12.0;
/// The least after a drawn frame, however long the frame took. Less would
/// make minutes of what takes seconds on a slow device.
const SCAN_LEAST_MS: f64 = 4.0;
/// When frames have begun this much too late, added up, a scan leaves the
/// next one free. One step of a scan can take longer than a frame leaves:
/// decoding a chunk of an MP3 file takes 15 ms on a fast computer.
const SCAN_LATE_MS: f64 = 20.0;

/// Waits until a scan of a whole recording can go on, and returns how long
/// its next slice may last (ms). While the view moves it takes the time that
/// each frame leaves, else nearly all the time. With `wait_ms`, for a scan
/// whose result is not on screen, other work gets at least that much between
/// two slices while the view is still.
#[cfg_attr(test, allow(dead_code))]
pub(crate) async fn next_scan_slice(wait_ms: Option<i32>) -> f64 {
    if !moving() || page_hidden() {
        if let Some(ms) = wait_ms {
            crate::web_util::sleep_ms(ms).await;
            return SCAN_LEAST_MS;
        }
        yield_task().await;
        return SCAN_MS;
    }
    after_frame().await;
    if LATE_MS.with(|l| l.get()) >= SCAN_LATE_MS {
        after_frame().await;
        LATE_MS.with(|l| l.set(0.0));
    }
    let since_frame = now_ms() - FRAME_START_MS.with(|f| f.get());
    scan_slice_ms(since_frame, BUSY.with(|b| b.get()))
}

/// How long a slice of a scan may last that begins `since_frame` ms after the
/// frame began, while the view moves.
fn scan_slice_ms(since_frame: f64, beside_tiles: bool) -> f64 {
    if beside_tiles {
        SCAN_LEAST_MS
    } else {
        (FRAME_WORK_END_MS - since_frame).clamp(SCAN_LEAST_MS, SCAN_MS)
    }
}

fn page_hidden() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| d.hidden())
}

/// How long a slice of other work may last that begins `since_frame` ms after
/// the frame began, while the view moves. `frame` is the time from one frame
/// to the next, since the slice before.
fn other_slice_ms(since_frame: f64, frame: f64, beside_tiles: bool) -> f64 {
    let slow = (SLOW_FRAME_MS..OTHER_WORK_MS).contains(&frame);
    let share = if slow { OTHER_SHARE * frame } else { 0.0 };
    let after_frame = if beside_tiles {
        OTHER_LEAST_MS
    } else {
        (FRAME_WORK_END_MS - since_frame).clamp(OTHER_LEAST_MS, OTHER_MOVING_MS)
    };
    after_frame.max(share)
}

/// Resolves after the browser has drawn its next frame, or after
/// [`FRAME_WAIT_MAX_MS`] when it draws none (a hidden page).
async fn after_frame() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let Some(window) = web_sys::window() else {
            let _ = resolve.call0(&JsValue::NULL);
            return;
        };
        let r = resolve.clone();
        let w = window.clone();
        // The frame callback runs before the browser draws; a zero timer set
        // from it runs after.
        let on_frame = Closure::once_into_js(move |frame_start: f64| {
            let before = FRAME_START_MS.with(|f| f.replace(frame_start));
            if before < frame_start {
                let late = (now_ms() - frame_start).max(0.0);
                LATE_MS.with(|l| l.set(l.get() + late));
            }
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&r, 0);
        });
        let _ = window.request_animation_frame(on_frame.unchecked_ref());
        let _ = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, FRAME_WAIT_MAX_MS);
    });
    let _ = JsFuture::from(promise).await;
}

/// Yields to the event loop with a `MessageChannel` message. Unlike a chain
/// of zero `setTimeout`s, which browsers hold back to 4 ms each after a few,
/// a message runs as soon as the event loop is free.
async fn yield_task() {
    let posted = YIELD_CHANNEL.with(|p| {
        let mut p = p.borrow_mut();
        if p.is_none() {
            let Ok(channel) = web_sys::MessageChannel::new() else {
                return false;
            };
            let on_message = Closure::<dyn FnMut()>::new(|| {
                if let Some(f) = YIELD_QUEUE.with(|q| q.borrow_mut().pop_front()) {
                    let _ = f.call0(&JsValue::NULL);
                }
            });
            channel
                .port1()
                .set_onmessage(Some(on_message.as_ref().unchecked_ref()));
            on_message.forget();
            *p = Some(channel);
        }
        true
    });
    if !posted {
        crate::web_util::yield_now().await;
        return;
    }
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        YIELD_QUEUE.with(|q| q.borrow_mut().push_back(resolve));
        YIELD_CHANNEL.with(|p| {
            if let Some(channel) = p.borrow().as_ref() {
                let _ = channel.port2().post_message(&JsValue::NULL);
            }
        });
    });
    let _ = JsFuture::from(promise).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A view of file 0 that shows tiles 10 to 13 of the baseline level, at
    /// level `lod`, and last moved later in time.
    fn view(lod: u8) -> ViewFocus {
        ViewFocus {
            file_id: 0,
            lod,
            start: 10.0 * TILE_COLS as f64,
            end: 14.0 * TILE_COLS as f64,
            dir: 1.0,
        }
    }

    fn key(lod: u8, tile_idx: usize) -> TileKey {
        TileKey {
            file_id: 0,
            lod,
            tile_idx,
        }
    }

    /// The level and number of each tile, in the order they are made.
    fn order(tiles: &[TileKey], f: &ViewFocus, behind: Option<i8>) -> Vec<(u8, usize)> {
        let mut t = tiles.to_vec();
        t.sort_by(|a, b| rank(a, f, behind).total_cmp(&rank(b, f, behind)));
        t.iter().map(|k| (k.lod, k.tile_idx)).collect()
    }

    #[test]
    fn of_a_file_that_is_left_the_tiles_it_opens_with_are_kept() {
        let cols = TILE_COLS as f64;
        // Tiles 20 and 21 while it plays, 3 and 4 before.
        note_shown(0, 20.5 * cols, 3.5 * cols, cols);
        let kept = |t| shown_when_left(&key(LOD_BASELINE, t));
        let tiles: Vec<usize> = (0..40).filter(|&t| kept(t)).collect();
        assert_eq!(tiles, [3, 4, 20, 21]);
        // Nothing is known of what another file showed.
        assert!(shown_when_left(&TileKey::new(1, LOD_BASELINE, 9)));
        forget_view();
        assert!(kept(9));
    }

    #[test]
    fn a_view_that_keeps_up_is_filled_from_the_middle() {
        let l = LOD_BASELINE;
        // Tiles 8 and 15 are each one tile away from the view.
        let tiles = [8, 10, 11, 12, 13, 15].map(|t| key(l, t));
        let got = order(&tiles, &view(l), None);
        // Then the tile ahead, then the one that was passed.
        assert_eq!(got, [11, 12, 10, 13, 15, 8].map(|t| (l, t)));
    }

    #[test]
    fn a_view_that_is_behind_gets_the_newest_tiles_first() {
        let l = LOD_BASELINE;
        let tiles: Vec<_> = (9..=15).map(|t| key(l, t)).collect();
        let got = |dir| {
            order(&tiles, &view(l), Some(dir))
                .iter()
                .map(|k| k.1)
                .collect::<Vec<_>>()
        };
        // From the next tile to come into view.
        assert_eq!(got(1)[..5], [14, 13, 12, 11, 10]);
        assert_eq!(got(-1)[..5], [9, 10, 11, 12, 13]);
    }

    #[test]
    fn a_zoomed_in_view_that_is_behind_gets_baseline_tiles_first() {
        let l = LOD_BASELINE;
        // Level 3 has 4 tiles in the time of one baseline tile.
        let tiles = [key(3, 55), key(3, 41), key(l, 10), key(l, 13), key(l, 14)];
        assert_eq!(
            order(&tiles, &view(3), Some(1)),
            [(l, 13), (l, 14), (l, 10), (3, 55), (3, 41)]
        );
        // A request left from a zoomed-out view (level 1, 4 baseline tiles of
        // work) does not go before the view's own tiles.
        assert_eq!(
            order(&[key(1, 3), key(3, 41), key(l, 10)], &view(3), Some(1)),
            [(l, 10), (3, 41), (1, 3)]
        );
        // A view that keeps up gets the tiles of its own level first.
        let got = order(&tiles, &view(3), None);
        assert_eq!([got[0].0, got[1].0], [3, 3]);
    }

    #[test]
    fn quick_tiles_and_the_rest_of_a_tile_go_before_all_others() {
        let l = LOD_BASELINE;
        // The lowest rank: a baseline tile of a zoomed-in view that is behind.
        let first = rank(&key(l, 13), &view(3), Some(1));
        assert!(first < rank(&key(l, 13), &view(l), Some(1)));
        assert!(REST_RANK < first);
        // The highest rank: a tile of another file.
        let other_file = TileKey::new(1, l, 0);
        assert!(QUICK_RANK + rank(&other_file, &view(l), None) < REST_RANK);
    }

    #[test]
    fn near_the_view_includes_only_the_side_it_moves_to() {
        let l = LOD_BASELINE;
        let near = |scroll| {
            (0..30)
                .filter(|&t| is_near(&key(l, t), &view(l), scroll, 2))
                .collect::<Vec<_>>()
        };
        assert_eq!(near(None), [10, 11, 12, 13]);
        assert_eq!(near(Some(1)), [10, 11, 12, 13, 14, 15]);
        assert_eq!(near(Some(-1)), [8, 9, 10, 11, 12, 13]);
    }

    #[test]
    fn missing_tiles_are_late_after_half_a_second() {
        let start = Lacking::default().updated(true, false, 1000.0);
        let later = start.updated(true, false, 1400.0);
        assert!(!late(later.own, 1499.0));
        assert!(late(later.own, 1500.0));
        // A draw with all its tiles starts the time again.
        let full = later.updated(false, false, 1600.0);
        assert_eq!(full, Lacking::default());
        assert!(!late(full.updated(true, false, 1700.0).own, 2100.0));
    }

    #[test]
    fn slices_stay_short_until_a_baseline_tile_is_late_too() {
        // At high zoom the view always lacks tiles of its own level. The
        // slices stay short unless the baseline tiles are late too.
        let zoomed_in = Lacking::default().updated(true, false, 0.0);
        let next_baseline_tile = zoomed_in.updated(true, true, 5000.0);
        assert!(late(next_baseline_tile.own, 5100.0));
        assert!(!late(next_baseline_tile.picture, 5100.0));
        assert!(late(next_baseline_tile.picture, 5500.0));
    }

    #[test]
    fn other_work_leaves_time_for_the_frame() {
        assert_eq!(other_slice_ms(3.0, 16.7, false), OTHER_MOVING_MS);
        assert_eq!(other_slice_ms(10.0, 16.7, false), FRAME_WORK_END_MS - 10.0);
        assert_eq!(other_slice_ms(20.0, 16.7, false), OTHER_LEAST_MS);
        assert_eq!(other_slice_ms(3.0, 16.7, true), OTHER_LEAST_MS);
        // Work that has just begun.
        assert_eq!(other_slice_ms(3.0, 5000.0, true), OTHER_LEAST_MS);
    }

    #[test]
    fn a_scan_takes_the_time_a_frame_leaves() {
        assert_eq!(scan_slice_ms(0.5, false), SCAN_MS);
        assert_eq!(scan_slice_ms(5.0, false), FRAME_WORK_END_MS - 5.0);
        assert_eq!(scan_slice_ms(40.0, false), SCAN_LEAST_MS);
        assert_eq!(scan_slice_ms(0.5, true), SCAN_LEAST_MS);
    }

    #[test]
    fn a_slow_device_gives_other_work_a_share() {
        for beside_tiles in [false, true] {
            let slice = other_slice_ms(60.0, 140.0, beside_tiles);
            assert!((slice - 21.0).abs() < 1e-9, "{slice}");
        }
    }

    #[test]
    fn slices_are_short_unless_the_picture_is_behind() {
        // From 4 ms into a frame, late in a frame, after a slow frame, and
        // on a hidden page.
        let length =
            |after: f64, behind| moving_slice_end(1000.0 + after, 1000.0, behind) - 1000.0 - after;
        assert_eq!(length(4.0, false), SLICE_MOVING_MS);
        assert_eq!(length(10.0, false), FRAME_WORK_END_MS - 10.0);
        assert_eq!(length(20.0, false), 0.0);
        assert_eq!(length(100.0, false), SLICE_MOVING_MS);
        for after in [4.0, 10.0, 20.0, 100.0] {
            assert_eq!(length(after, true), SLICE_BEHIND_MS);
        }
    }
}
