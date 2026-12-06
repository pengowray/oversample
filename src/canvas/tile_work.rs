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
//! the ones behind (see [`note_view`]).
//!
//! Between columns the task calls [`Turn::pause`]. Each slice of work has a
//! time limit, shared by all tiles. While the view is moving or audio is
//! playing, tile work runs for up to [`SLICE_MOVING_MS`] after each drawn
//! frame, and stops at most [`FRAME_WORK_END_MS`] after the frame began.
//! Otherwise slices are [`SLICE_IDLE_MS`] long, with a yield to the
//! browser's event loop between them, so input is handled within that time.

use crate::canvas::tile_cache::{lod_ratio, TileKey, TILE_COLS};
use futures_channel::oneshot;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// Milliseconds of tile work after each drawn frame while the view is
/// moving or audio is playing. The rest of the frame (16.7 ms at 60 Hz) is
/// left for input and drawing.
pub(crate) const SLICE_MOVING_MS: f64 = 7.0;
/// Milliseconds of tile work between yields to the event loop while the
/// view is still.
pub(crate) const SLICE_IDLE_MS: f64 = 12.0;
/// While the view is moving, tile work stops this long after the frame
/// began (ms), so the work, the frame's own drawing and the browser's fit in
/// one 16.7 ms frame at 60 Hz.
const FRAME_WORK_END_MS: f64 = 13.0;
/// The view counts as moving for this long after its scroll position or
/// zoom last changed.
const MOVING_FOR_MS: f64 = 400.0;
/// The longest wait for a frame. Hidden pages draw no frames.
const FRAME_WAIT_MAX_MS: i32 = 100;

/// Where the view is, for choosing which waiting tile goes next.
#[derive(Clone, Copy)]
struct ViewFocus {
    file_idx: usize,
    lod: u8,
    /// The visible range in baseline (LOD 2) columns.
    start: f64,
    end: f64,
    /// +1 when the view last moved later in time, -1 when earlier, 0 when
    /// not known.
    dir: f64,
}

struct Waiter {
    key: TileKey,
    wake: oneshot::Sender<()>,
}

thread_local! {
    static FOCUS: Cell<Option<ViewFocus>> = const { Cell::new(None) };
    /// When the view's scroll position or zoom last changed (ms).
    static LAST_MOVE_MS: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    /// When the view last scrolled at the same zoom (ms), and the direction
    /// it scrolled in: +1 later in time, -1 earlier. A zoom ends the scroll.
    static LAST_PAN_MS: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    static PAN_DIR: Cell<i8> = const { Cell::new(0) };
    static PLAYING: Cell<bool> = const { Cell::new(false) };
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

/// Records the view the spectrogram has just drawn: file, ideal level, and
/// the visible range in baseline columns. Called on every draw. A scroll or
/// zoom that keeps part of the previous range on screen marks the view as
/// moving. A jump to a range that shares no columns with the previous one,
/// or a change of file, does not: nothing on screen moves smoothly then, so
/// the tiles for the new range get the larger idle slices. A scroll at the
/// same zoom also sets the direction that [`scroll_direction`] returns.
pub(crate) fn note_view(file_idx: usize, lod: u8, start_col: f64, end_col: f64, playing: bool) {
    PLAYING.with(|p| p.set(playing));
    let prev = FOCUS.with(|f| f.get());
    let mut dir = prev.map(|p| p.dir).unwrap_or(0.0);
    let moved = match prev {
        Some(p) if p.file_idx == file_idx => {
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
    } else if prev
        .is_none_or(|p| p.file_idx != file_idx || !(start_col < p.end && end_col > p.start))
    {
        // A jump or a change of file ends the scroll too.
        LAST_PAN_MS.with(|t| t.set(f64::NEG_INFINITY));
    }
    FOCUS.with(|f| {
        f.set(Some(ViewFocus {
            file_idx,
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
    if key.file_idx != f.file_idx {
        return true;
    }
    let ratio = lod_ratio(key.lod);
    let t0 = (key.tile_idx * TILE_COLS) as f64 / ratio;
    let t1 = ((key.tile_idx + 1) * TILE_COLS) as f64 / ratio;
    t1 > f.start && t0 < f.end
}

/// True while the view is moving or audio is playing.
fn moving() -> bool {
    PLAYING.with(|p| p.get()) || now_ms() - LAST_MOVE_MS.with(|t| t.get()) < MOVING_FOR_MS
}

/// Lower goes first. `active` is false for a request that has been
/// cancelled; its task only has to exit, so it goes first.
fn priority(key: &TileKey, active: bool) -> f64 {
    if !active {
        return f64::NEG_INFINITY;
    }
    let Some(f) = FOCUS.with(|f| f.get()) else {
        return 0.0;
    };
    if key.file_idx != f.file_idx {
        return 3e12;
    }
    let ratio = lod_ratio(key.lod);
    let t0 = (key.tile_idx * TILE_COLS) as f64 / ratio;
    let t1 = ((key.tile_idx + 1) * TILE_COLS) as f64 / ratio;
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
    _private: (),
}

/// Waits until no other tile is being computed and this one is next, then
/// returns its turn.
pub(crate) async fn take_turn(key: TileKey) -> Turn {
    if !BUSY.with(|b| b.replace(true)) {
        return Turn { _private: () };
    }
    let (tx, rx) = oneshot::channel();
    WAITERS.with(|w| w.borrow_mut().push(Waiter { key, wake: tx }));
    // The releasing task leaves `BUSY` set and hands the turn over. If the
    // sender is dropped instead (it never is), the turn is taken anyway.
    let _ = rx.await;
    BUSY.with(|b| b.set(true));
    Turn { _private: () }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let next = WAITERS.with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|x| !x.wake.is_canceled());
            let best = w
                .iter()
                .enumerate()
                .map(|(i, x)| {
                    let active = crate::canvas::tile_cache::magnitude_request_active(&x.key);
                    (i, priority(&x.key, active))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
            best.map(|i| w.swap_remove(i))
        });
        match next {
            Some(waiter) => {
                // BUSY stays set: the turn goes straight to the waiter. A
                // waiter that has gone passes it on.
                if waiter.wake.send(()).is_err() {
                    drop(Turn { _private: () });
                }
            }
            None => BUSY.with(|b| b.set(false)),
        }
    }
}

impl Turn {
    /// Called between columns. Returns at once while the current slice of
    /// tile work lasts; otherwise yields (after the next frame is drawn while
    /// the view is moving, else to the event loop) and starts a new slice.
    pub(crate) async fn pause(&mut self) {
        let now = now_ms();
        if now < SLICE_END_MS.with(|s| s.get()) {
            return;
        }
        let end = if moving() {
            after_frame().await;
            let now = now_ms();
            // A frame that took long to draw (new tiles, other work) leaves
            // less time before the next one, so the slice ends no later than
            // `FRAME_WORK_END_MS` after the frame began. At least one column
            // is computed per frame whatever the frame took.
            let frame_start = FRAME_START_MS.with(|f| f.get());
            if now - frame_start < FRAME_WORK_END_MS {
                (now + SLICE_MOVING_MS).min(frame_start + FRAME_WORK_END_MS)
            } else if now - frame_start < 2.0 * FRAME_WORK_END_MS {
                now
            } else {
                // No frame was drawn (a hidden page): no frame to keep to.
                now + SLICE_MOVING_MS
            }
        } else {
            yield_task().await;
            now_ms() + SLICE_IDLE_MS
        };
        SLICE_END_MS.with(|s| s.set(end));
    }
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
            FRAME_START_MS.with(|f| f.set(frame_start));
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
