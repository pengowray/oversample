//! Whose turn it is to measure, and for how long.
//!
//! One piece is measured at a time, so that several measures together take no
//! more of each frame than one.

use super::Ended;
use crate::canvas::tile_work::{next_other_slice, now_ms};
use futures_channel::oneshot;
use oversample_core::measure::Pace;
use std::cell::{Cell, RefCell};

/// Which of the waiting pieces goes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    /// The user pressed something and waits for the answer.
    Asked,
    /// In view, or about to be played.
    InView,
    /// The part that the open tab shows.
    Tab,
    /// Later than the view.
    Ahead,
}

struct Waiter {
    priority: Priority,
    wake: oneshot::Sender<()>,
}

thread_local! {
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static WAITERS: RefCell<Vec<Waiter>> = const { RefCell::new(Vec::new()) };
}

/// The right to measure a piece. Dropping it passes the turn on.
pub(super) struct Turn {
    _private: (),
}

/// Waits for the turn. Ends when the piece is not wanted any more.
pub(super) async fn take_turn(priority: Priority, slices: &Slices<'_>) -> Result<Turn, Ended> {
    if BUSY.with(|b| b.replace(true)) {
        let (wake, woken) = oneshot::channel();
        WAITERS.with(|w| w.borrow_mut().push(Waiter { priority, wake }));
        // The one before leaves `BUSY` set and hands the turn over.
        let _ = woken.await;
        BUSY.with(|b| b.set(true));
    }
    let turn = Turn { _private: () };
    if (slices.wanted)() {
        Ok(turn)
    } else {
        Err(Ended::NotWanted)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        loop {
            let next = WAITERS.with(|w| {
                let mut w = w.borrow_mut();
                w.retain(|x| !x.wake.is_canceled());
                // The first of the most urgent ones: the oldest.
                let best = (0..w.len()).min_by_key(|&i| w[i].priority)?;
                Some(w.remove(best))
            });
            match next {
                None => {
                    BUSY.with(|b| b.set(false));
                    return;
                }
                Some(waiter) => {
                    if waiter.wake.send(()).is_ok() {
                        return;
                    }
                }
            }
        }
    }
}

/// The time slices one task measures in.
pub(super) struct Slices<'a> {
    wanted: &'a dyn Fn() -> bool,
    began_ms: Cell<f64>,
    end_ms: Cell<f64>,
    worked_ms: Cell<f64>,
}

impl<'a> Slices<'a> {
    pub fn new(wanted: &'a dyn Fn() -> bool) -> Self {
        Self {
            wanted,
            began_ms: Cell::new(0.0),
            end_ms: Cell::new(f64::NEG_INFINITY),
            worked_ms: Cell::new(0.0),
        }
    }

    pub fn wanted(&self) -> bool {
        (self.wanted)()
    }

    /// Milliseconds of work done in all slices.
    pub fn worked_ms(&self) -> f64 {
        self.worked_ms.get()
    }

    /// A piece is done. The wait for the next turn, and reading the file, are
    /// not work.
    pub fn end(&self) {
        self.count(now_ms());
        self.end_ms.set(f64::NEG_INFINITY);
    }

    fn count(&self, now: f64) {
        if self.end_ms.get() > 0.0 {
            // A slice can go far past its end when the page was suspended.
            let worked = (now - self.began_ms.get()).clamp(0.0, 1000.0);
            self.worked_ms.set(self.worked_ms.get() + worked);
        }
    }
}

impl Pace for Slices<'_> {
    async fn rest(&self) -> Option<()> {
        let now = now_ms();
        if now < self.end_ms.get() {
            return Some(());
        }
        self.count(now);
        let ms = next_other_slice().await;
        let now = now_ms();
        self.began_ms.set(now);
        self.end_ms.set(now + ms);
        self.wanted().then_some(())
    }
}
