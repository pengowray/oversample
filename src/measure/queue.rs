//! Whose turn it is to measure, and for how long.
//!
//! One piece is measured at a time, so that several measures together take no
//! more of each frame than one. Between two slices of its work a piece lets a
//! more urgent one go first: while audio plays, a piece of the pitch strip
//! takes seconds, and the open tab's numbers would wait for it.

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
    /// The only piece still missing in the part that the open tab shows.
    TabLast,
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
pub(super) struct Turn<'s> {
    held: &'s Cell<Option<Priority>>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        if self.held.take().is_some() {
            pass_on();
        }
    }
}

/// Waits for the turn. Ends when the piece is not wanted any more.
pub(super) async fn take_turn<'s>(
    priority: Priority,
    slices: &'s Slices<'_>,
) -> Result<Turn<'s>, Ended> {
    let turn = turn(priority, &slices.turn).await;
    if (slices.wanted)() {
        Ok(turn)
    } else {
        Err(Ended::NotWanted)
    }
}

async fn turn(priority: Priority, held: &Cell<Option<Priority>>) -> Turn<'_> {
    if BUSY.with(|b| b.replace(true)) {
        let (wake, woken) = oneshot::channel();
        WAITERS.with(|w| w.borrow_mut().push(Waiter { priority, wake }));
        // The one before leaves `BUSY` set and hands the turn over.
        let _ = woken.await;
        BUSY.with(|b| b.set(true));
    }
    held.set(Some(priority));
    Turn { held }
}

/// If something more urgent waits, let it go first, and wait for the turn to
/// come back.
async fn give_way(held: &Cell<Option<Priority>>) {
    let Some(priority) = held.get() else {
        return;
    };
    let must = WAITERS.with(|w| {
        w.borrow()
            .iter()
            .any(|x| x.priority < priority && !x.wake.is_canceled())
    });
    if !must {
        return;
    }
    let (wake, woken) = oneshot::channel();
    // Before the others of its priority: it has begun.
    WAITERS.with(|w| w.borrow_mut().insert(0, Waiter { priority, wake }));
    held.set(None);
    pass_on();
    let _ = woken.await;
    BUSY.with(|b| b.set(true));
    held.set(Some(priority));
}

/// Hand the turn to the most urgent piece that waits.
fn pass_on() {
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

/// The time slices one task measures in.
pub(super) struct Slices<'a> {
    wanted: &'a dyn Fn() -> bool,
    /// While this task has the turn: the priority it has it with.
    turn: Cell<Option<Priority>>,
    began_ms: Cell<f64>,
    end_ms: Cell<f64>,
    worked_ms: Cell<f64>,
}

impl<'a> Slices<'a> {
    pub fn new(wanted: &'a dyn Fn() -> bool) -> Self {
        Self {
            wanted,
            turn: Cell::new(None),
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
        give_way(&self.turn).await;
        let ms = next_other_slice().await;
        let now = now_ms();
        self.began_ms.set(now);
        self.end_ms.set(now + ms);
        self.wanted().then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::rc::Rc;
    use std::task::{Context, Poll, Waker};

    type Log = Rc<RefCell<Vec<&'static str>>>;

    /// Measures a piece in two slices, and writes each down.
    async fn piece(name: &'static str, priority: Priority, log: Log) {
        let held = Cell::new(None);
        let _turn = turn(priority, &held).await;
        for _ in 0..2 {
            log.borrow_mut().push(name);
            // The end of a slice: other tasks run.
            let mut waited = false;
            std::future::poll_fn(|_| {
                if std::mem::replace(&mut waited, true) {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            give_way(&held).await;
        }
    }

    fn slices_of(pieces: &[(&'static str, Priority)]) -> Vec<&'static str> {
        let log = Log::default();
        let mut tasks: Vec<_> = pieces
            .iter()
            .map(|&(name, priority)| Some(Box::pin(piece(name, priority, log.clone()))))
            .collect();
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..50 {
            for task in &mut tasks {
                if let Some(t) = task {
                    if t.as_mut().poll(&mut cx).is_ready() {
                        *task = None;
                    }
                }
            }
        }
        assert!(tasks.iter().all(Option::is_none), "a piece never ended");
        assert!(!BUSY.with(|b| b.get()));
        let log = log.borrow().clone();
        log
    }

    #[test]
    fn an_urgent_piece_goes_between_the_slices_of_another() {
        assert_eq!(
            slices_of(&[
                ("strip", Priority::Ahead),
                ("tab", Priority::TabLast),
                ("asked", Priority::Asked),
            ]),
            ["strip", "asked", "asked", "tab", "tab", "strip"]
        );
    }

    #[test]
    fn a_piece_that_has_begun_goes_before_others_of_its_priority() {
        assert_eq!(
            slices_of(&[
                ("first", Priority::Tab),
                ("second", Priority::Tab),
                ("view", Priority::InView),
            ]),
            ["first", "view", "view", "first", "second", "second"]
        );
    }
}
