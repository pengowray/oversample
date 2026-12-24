//! Whose turn it is to measure, and for how long.
//!
//! One piece is measured at a time, so that several measures together take no
//! more of each frame than one. Between two slices of its work a piece lets a
//! more urgent one go first: while audio plays, a piece of the pitch strip
//! takes seconds, and the open tab's numbers would wait for it.
//!
//! A piece can become more urgent while it waits: when it comes into view
//! ([`Urgency::raise`]), or when another panel needs it too ([`Begun`]).

use super::Ended;
use crate::canvas::tile_work::{next_other_slice, now_ms};
use futures_channel::oneshot;
use oversample_core::measure::Pace;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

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

/// The priority of one task's piece. The task and whoever may raise it have
/// clones of the same one.
#[derive(Clone, Debug)]
pub(super) struct Urgency(Rc<Cell<Priority>>);

impl Urgency {
    pub fn new(priority: Priority) -> Self {
        Self(Rc::new(Cell::new(priority)))
    }

    /// For the task's next piece.
    pub fn set(&self, priority: Priority) {
        self.0.set(priority);
    }

    /// At least as urgent as `priority`.
    pub fn raise(&self, priority: Priority) {
        self.0.set(self.0.get().min(priority));
    }

    fn get(&self) -> Priority {
        self.0.get()
    }

    /// Something else may be wanted now. If the task waits for its turn, it
    /// looks whether its piece is still needed, and stops waiting if not.
    pub fn look_again(&self) {
        let waiter = WAITERS.with(|w| {
            let mut w = w.borrow_mut();
            let at = w.iter().position(|x| Rc::ptr_eq(&x.urgency.0, &self.0))?;
            Some(w.remove(at))
        });
        if let Some(waiter) = waiter {
            let _ = waiter.wake.send(Woken::Look);
        }
    }
}

enum Woken {
    /// It has the turn.
    Turn,
    /// See [`Urgency::look_again`].
    Look,
}

struct Waiter {
    urgency: Urgency,
    /// The lowest goes first among those of the same priority. 0 for a piece
    /// that has begun.
    order: u64,
    wake: oneshot::Sender<Woken>,
}

thread_local! {
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static WAITERS: RefCell<Vec<Waiter>> = const { RefCell::new(Vec::new()) };
    static ORDER: Cell<u64> = const { Cell::new(0) };
    static BEGUN: RefCell<Vec<(Box<dyn Any>, Urgency)>> = const { RefCell::new(Vec::new()) };
}

/// The right to measure a piece. Dropping it passes the turn on.
pub(super) struct Turn<'s> {
    held: &'s Cell<bool>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        if self.held.replace(false) {
            pass_on();
        }
    }
}

/// Waits for the turn. Ends when the piece is not wanted any more.
pub(super) async fn take_turn<'s>(slices: &'s Slices<'_>) -> Result<Turn<'s>, Ended> {
    turn(&slices.urgency, &slices.held, slices.wanted)
        .await
        .ok_or(Ended::NotWanted)
}

async fn turn<'s>(
    urgency: &Urgency,
    held: &'s Cell<bool>,
    wanted: &dyn Fn() -> bool,
) -> Option<Turn<'s>> {
    let order = ORDER.with(|o| {
        o.set(o.get() + 1);
        o.get()
    });
    if !wait(urgency, order, wanted).await {
        return None;
    }
    held.set(true);
    let turn = Turn { held };
    wanted().then_some(turn)
}

/// Waits until it is this task's turn. False: the piece is not wanted any
/// more, and the task does not have the turn.
async fn wait(urgency: &Urgency, order: u64, wanted: &dyn Fn() -> bool) -> bool {
    loop {
        if !wanted() {
            return false;
        }
        if !BUSY.with(|b| b.replace(true)) {
            return true;
        }
        let (wake, woken) = oneshot::channel();
        WAITERS.with(|w| {
            w.borrow_mut().push(Waiter {
                urgency: urgency.clone(),
                order,
                wake,
            });
        });
        // The one before leaves `BUSY` set and hands the turn over.
        if let Ok(Woken::Turn) = woken.await {
            return true;
        }
    }
}

/// If something more urgent waits, let it go first, and wait for the turn to
/// come back. False: the piece is not wanted any more, and the turn is gone.
async fn give_way(urgency: &Urgency, held: &Cell<bool>, wanted: &dyn Fn() -> bool) -> bool {
    if !held.get() {
        return true;
    }
    let must = WAITERS.with(|w| {
        w.borrow()
            .iter()
            .any(|x| x.urgency.get() < urgency.get() && !x.wake.is_canceled())
    });
    if !must {
        return true;
    }
    held.set(false);
    pass_on();
    let back = wait(urgency, 0, wanted).await;
    held.set(back);
    back
}

/// Hand the turn to the most urgent piece that waits.
fn pass_on() {
    loop {
        let next = WAITERS.with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|x| !x.wake.is_canceled());
            let best = (0..w.len()).min_by_key(|&i| (w[i].urgency.get(), w[i].order))?;
            Some(w.remove(best))
        });
        match next {
            None => {
                BUSY.with(|b| b.set(false));
                return;
            }
            Some(waiter) => {
                if waiter.wake.send(Woken::Turn).is_ok() {
                    return;
                }
            }
        }
    }
}

/// A piece that is being measured, or has given way half done. Another task
/// that needs the same piece makes it as urgent as its own request and waits,
/// so that nothing is measured twice.
pub(super) struct Begun(Urgency);

impl Begun {
    /// `piece` says which piece it is. Dropping what this returns says that
    /// the piece is done or given up.
    pub fn new(piece: impl Any, slices: &Slices<'_>) -> Self {
        let urgency = slices.urgency.clone();
        BEGUN.with(|b| {
            b.borrow_mut().push((Box::new(piece), urgency.clone()));
        });
        Self(urgency)
    }
}

impl Drop for Begun {
    fn drop(&mut self) {
        BEGUN.with(|b| {
            b.borrow_mut()
                .retain(|(_, urgency)| !Rc::ptr_eq(&urgency.0, &self.0 .0));
        });
    }
}

/// If another task has begun `piece`, it is as urgent as the piece of
/// `slices` from now on.
pub(super) fn raise_begun<K: Any + PartialEq>(piece: &K, slices: &Slices<'_>) {
    BEGUN.with(|b| {
        for (begun, urgency) in b.borrow().iter() {
            if begun.downcast_ref::<K>() == Some(piece) {
                urgency.raise(slices.urgency.get());
            }
        }
    });
}

/// The time slices one task measures in.
pub(super) struct Slices<'a> {
    wanted: &'a dyn Fn() -> bool,
    urgency: Urgency,
    /// This task has the turn.
    held: Cell<bool>,
    began_ms: Cell<f64>,
    end_ms: Cell<f64>,
    worked_ms: Cell<f64>,
}

impl<'a> Slices<'a> {
    pub fn new(urgency: Urgency, wanted: &'a dyn Fn() -> bool) -> Self {
        Self {
            wanted,
            urgency,
            held: Cell::new(false),
            began_ms: Cell::new(0.0),
            end_ms: Cell::new(f64::NEG_INFINITY),
            worked_ms: Cell::new(0.0),
        }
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
        if !give_way(&self.urgency, &self.held, self.wanted).await {
            self.end_ms.set(f64::NEG_INFINITY);
            return None;
        }
        let ms = next_other_slice().await;
        let now = now_ms();
        self.began_ms.set(now);
        self.end_ms.set(now + ms);
        (self.wanted)().then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    type Log = Rc<RefCell<Vec<&'static str>>>;

    fn always() -> Rc<dyn Fn() -> bool> {
        Rc::new(|| true)
    }

    /// Measures a piece in `slices` slices, and writes each down.
    async fn piece(
        name: &'static str,
        slices: usize,
        urgency: Urgency,
        wanted: Rc<dyn Fn() -> bool>,
        log: Log,
    ) {
        let held = Cell::new(false);
        let Some(_turn) = turn(&urgency, &held, &*wanted).await else {
            log.borrow_mut().push("given up");
            return;
        };
        for _ in 0..slices {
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
            if !give_way(&urgency, &held, &*wanted).await {
                log.borrow_mut().push("given up");
                return;
            }
        }
    }

    type Task = std::pin::Pin<Box<dyn Future<Output = ()>>>;

    /// Polls each task once, `rounds` times.
    fn poll(tasks: &mut Vec<Task>, rounds: usize) {
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..rounds {
            tasks.retain_mut(|t| !t.as_mut().poll(&mut cx).is_ready());
        }
    }

    fn finish(mut tasks: Vec<Task>, log: &Log) -> Vec<&'static str> {
        poll(&mut tasks, 50);
        assert!(tasks.is_empty(), "a piece never ended");
        assert!(!BUSY.with(|b| b.get()));
        assert!(WAITERS.with(|w| w.borrow().is_empty()));
        log.borrow().clone()
    }

    fn slices_of(pieces: &[(&'static str, Priority)]) -> Vec<&'static str> {
        let log = Log::default();
        let tasks = pieces
            .iter()
            .map(|&(name, priority)| {
                Box::pin(piece(
                    name,
                    2,
                    Urgency::new(priority),
                    always(),
                    log.clone(),
                )) as Task
            })
            .collect();
        finish(tasks, &log)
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

    #[test]
    fn a_waiting_piece_that_comes_into_view_goes_before_the_tab() {
        let log = Log::default();
        let strip = Urgency::new(Priority::Ahead);
        let task = |name, n, urgency: &Urgency| {
            Box::pin(piece(name, n, urgency.clone(), always(), log.clone())) as Task
        };
        let mut tasks = vec![
            task("strip", 2, &strip),
            task("tab", 4, &Urgency::new(Priority::Tab)),
            task("other tab", 1, &Urgency::new(Priority::Tab)),
        ];
        poll(&mut tasks, 3);
        assert_eq!(*log.borrow(), ["strip", "tab", "tab"]);
        strip.raise(Priority::InView);
        assert_eq!(
            finish(tasks, &log),
            ["strip", "tab", "tab", "strip", "tab", "tab", "other tab"]
        );
    }

    #[test]
    fn a_waiting_piece_ends_at_once_when_it_is_not_wanted_any_more() {
        let log = Log::default();
        let wanted = Rc::new(Cell::new(true));
        let is_wanted = {
            let wanted = wanted.clone();
            Rc::new(move || wanted.get())
        };
        let (first, second) = (Urgency::new(Priority::Tab), Urgency::new(Priority::Tab));
        let mut tasks: Vec<Task> = vec![
            Box::pin(piece("long", 5, first, always(), log.clone())),
            Box::pin(piece("old", 1, second.clone(), is_wanted, log.clone())),
        ];
        poll(&mut tasks, 2);
        // Still wanted: it goes on waiting.
        second.look_again();
        poll(&mut tasks, 1);
        assert_eq!(*log.borrow(), ["long", "long", "long"]);
        wanted.set(false);
        second.look_again();
        poll(&mut tasks, 1);
        assert_eq!(tasks.len(), 1);
        assert_eq!(
            finish(tasks, &log),
            ["long", "long", "long", "long", "given up", "long"]
        );
    }

    #[test]
    fn a_piece_another_task_needs_too_becomes_as_urgent() {
        let nothing = || true;
        let strip = Slices::new(Urgency::new(Priority::InView), &nothing);
        let tab = Slices::new(Urgency::new(Priority::TabLast), &nothing);
        let begun = Begun::new((1u64, "pitch"), &strip);
        raise_begun(&(2u64, "pitch"), &tab);
        assert_eq!(strip.urgency.get(), Priority::InView);
        raise_begun(&(1u64, "pitch"), &tab);
        assert_eq!(strip.urgency.get(), Priority::TabLast);
        drop(begun);
        assert!(BEGUN.with(|b| b.borrow().is_empty()));
    }
}
