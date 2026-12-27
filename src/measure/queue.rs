//! Whose turn it is to measure, and for how long.
//!
//! The page measures one piece at a time, so that several measures together take
//! no more of each frame than one. Between two slices of its work a piece lets a
//! more urgent one go first: while audio plays, a piece of the pitch strip
//! takes seconds, and the open tab's numbers would wait for it.
//!
//! A piece can become more urgent while it waits, when it comes into view
//! ([`Urgency::raise`]). Two tasks can need the same piece: the one that has
//! begun it goes on, as urgent as the more urgent of the two and for as long
//! as one of them needs it, so nothing is measured twice.
//!
//! A piece that a worker works out passes the turn on while it waits
//! ([`Pace::lend`], and [`Slices::give`] when the worker makes all of it).
//! Tasks that need the same piece go on waiting for it.
//!
//! The scans of a whole recording take turns in the same way, but not with
//! the pieces ([`Line`]).

use super::clock::{next_other_slice, next_scan_slice, now_ms};
use super::{Ended, Worked};
use futures_channel::oneshot;
use oversample_core::measure::Pace;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::thread::LocalKey;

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
#[derive(Clone)]
pub(super) struct Urgency(Rc<dyn AnyUrgency>);

trait AnyUrgency {
    fn now(&self) -> Priority;
    fn set(&self, _: Priority) {}
}

impl AnyUrgency for Cell<Priority> {
    fn now(&self) -> Priority {
        self.get()
    }

    fn set(&self, priority: Priority) {
        Cell::set(self, priority);
    }
}

impl<F: Fn() -> Priority> AnyUrgency for F {
    fn now(&self) -> Priority {
        self()
    }
}

impl Urgency {
    pub fn new(priority: Priority) -> Self {
        Self(Rc::new(Cell::new(priority)))
    }

    /// Asked for each time the turn is passed on. For a scan that is more
    /// urgent while its recording is the one on screen.
    pub fn worked_out(priority: impl Fn() -> Priority + 'static) -> Self {
        Self(Rc::new(priority))
    }

    fn get(&self) -> Priority {
        self.0.now()
    }

    /// For the task's next piece.
    pub fn set(&self, priority: Priority) {
        self.0.set(priority);
    }

    /// At least as urgent as `priority`.
    pub fn raise(&self, priority: Priority) {
        self.0.set(self.get().min(priority));
    }

    fn is(&self, other: &Self) -> bool {
        std::ptr::addr_eq(Rc::as_ptr(&self.0), Rc::as_ptr(&other.0))
    }

    /// Something else may be wanted now. If the task waits for its turn, it
    /// looks whether its piece is still needed, and stops waiting if not.
    pub fn look_again(&self) {
        let wake = PIECES.with(|line| {
            let mut w = line.waiters.borrow_mut();
            w.iter_mut().find(|x| x.urgency.is(self))?.wake.take()
        });
        if let Some(wake) = wake {
            let _ = wake.send(Woken::Look);
        }
    }
}

/// Which piece of which measure it is.
#[derive(Clone)]
pub(super) struct PieceKey {
    key: Rc<dyn Any>,
    same: fn(&dyn Any, &dyn Any) -> bool,
}

impl PieceKey {
    pub fn new<K: Any + PartialEq>(key: K) -> Self {
        fn same<K: Any + PartialEq>(a: &dyn Any, b: &dyn Any) -> bool {
            a.downcast_ref::<K>()
                .is_some_and(|a| b.downcast_ref::<K>() == Some(a))
        }
        Self {
            key: Rc::new(key),
            same: same::<K>,
        }
    }
}

impl PartialEq for PieceKey {
    fn eq(&self, other: &Self) -> bool {
        (self.same)(&*self.key, &*other.key)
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
    piece: PieceKey,
    /// The lowest goes first among those of the same priority. 0 for a piece
    /// that has begun.
    order: u64,
    /// `None` while the task looks whether its piece is still needed.
    wake: Option<oneshot::Sender<Woken>>,
}

/// Tasks that take turns with each other.
pub(super) struct Line {
    busy: Cell<bool>,
    waiters: RefCell<Vec<Waiter>>,
    /// Pieces that workers have. Nobody gets the turn for one of these.
    lent: RefCell<Vec<PieceKey>>,
    /// How many have asked for a turn.
    asked: Cell<u64>,
    takes: Takes,
}

/// How much of the time the tasks of a line work.
#[derive(Clone, Copy, PartialEq)]
enum Takes {
    /// A few milliseconds in each frame. The rest stays unused.
    Little,
    /// All that the screen leaves.
    All,
    /// The same while the result is on screen. Else other work goes first.
    AllOnScreen,
}

impl Line {
    const fn new(takes: Takes) -> Self {
        Self {
            takes,
            busy: Cell::new(false),
            waiters: RefCell::new(Vec::new()),
            lent: RefCell::new(Vec::new()),
            asked: Cell::new(0),
        }
    }

    fn is_lent(&self, piece: &PieceKey) -> bool {
        self.lent.borrow().contains(piece)
    }
}

thread_local! {
    /// The pieces of measures.
    pub(super) static PIECES: Line = const { Line::new(Takes::Little) };
    /// Scans of every recording that is opened. They do not take turns with
    /// the pieces: those leave most of a frame unused, and a scan that waited
    /// for them would only end later.
    pub(super) static OPENED: Line = const { Line::new(Takes::All) };
    /// Scans that a tab or a button asks for. They do not wait for those in
    /// [`OPENED`], which can take a minute for a long recording.
    pub(super) static ASKED: Line = const { Line::new(Takes::AllOnScreen) };
}

/// A piece that a worker has. Dropping it takes the piece back.
struct Lent<'a> {
    line: &'static LocalKey<Line>,
    piece: &'a PieceKey,
}

impl<'a> Lent<'a> {
    fn new(line: &'static LocalKey<Line>, piece: &'a PieceKey) -> Self {
        line.with(|line| line.lent.borrow_mut().push(piece.clone()));
        Self { line, piece }
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        let was_busy = self.line.with(|line| {
            let mut lent = line.lent.borrow_mut();
            if let Some(i) = lent.iter().position(|p| p == self.piece) {
                lent.swap_remove(i);
            }
            line.busy.replace(true)
        });
        // Tasks that wait for this piece have nobody to wake them when no
        // other piece is being measured.
        if !was_busy {
            pass_on(self.line);
        }
    }
}

/// The most urgent of `own` and the tasks that wait for `piece`.
fn most_urgent(waiters: &[Waiter], own: &Urgency, piece: &PieceKey) -> Priority {
    let for_piece = waiters.iter().filter(|x| x.piece == *piece);
    for_piece.fold(own.get(), |p, x| p.min(x.urgency.get()))
}

/// One task's piece, from the wait for the turn to its end.
pub(super) struct Task<'a> {
    line: &'static LocalKey<Line>,
    piece: PieceKey,
    urgency: &'a Urgency,
    wanted: &'a dyn Fn() -> bool,
    /// This task has the turn.
    held: &'a Cell<bool>,
}

/// The right to measure a piece. Dropping it passes the turn on.
pub(super) struct Turn<'a> {
    task: Task<'a>,
    slices: Option<&'a Slices<'a>>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        if let Some(slices) = self.slices {
            slices.piece.take();
        }
        if self.task.held.replace(false) {
            pass_on(self.task.line);
        }
    }
}

/// Waits for the turn to measure `piece`. Ends when it is not wanted any
/// more.
pub(super) async fn take_turn<'a>(
    slices: &'a Slices<'a>,
    piece: PieceKey,
) -> Result<Turn<'a>, Ended> {
    let task = Task {
        line: slices.line,
        piece: piece.clone(),
        urgency: &slices.urgency,
        wanted: slices.wanted,
        held: &slices.held,
    };
    let mut turn = turn(task).await.ok_or(Ended::NotWanted)?;
    slices.piece.replace(Some(piece));
    turn.slices = Some(slices);
    Ok(turn)
}

async fn turn(task: Task<'_>) -> Option<Turn<'_>> {
    let order = task.line.with(|line| {
        line.asked.set(line.asked.get() + 1);
        line.asked.get()
    });
    if !wait(&task, order, task.wanted).await {
        return None;
    }
    task.held.set(true);
    let turn = Turn { task, slices: None };
    (turn.task.wanted)().then_some(turn)
}

/// A task's place in its line. Dropping it leaves the place.
struct Place<'a> {
    line: &'static LocalKey<Line>,
    urgency: &'a Urgency,
    woken: Option<oneshot::Receiver<Woken>>,
}

impl Place<'_> {
    fn leave(&self) {
        let others = |x: &Waiter| !x.urgency.is(self.urgency);
        (self.line).with(|line| line.waiters.borrow_mut().retain(others));
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.leave();
        // Handed the turn, but gone before it could take it.
        let woken = self.woken.as_mut().and_then(|w| w.try_recv().ok());
        if let Some(Some(Woken::Turn)) = woken {
            pass_on(self.line);
        }
    }
}

/// Waits until it is this task's turn. False: the piece is not `wanted` any
/// more, and the task does not have the turn.
async fn wait(task: &Task<'_>, order: u64, wanted: &dyn Fn() -> bool) -> bool {
    let mut place = Place {
        line: task.line,
        urgency: task.urgency,
        woken: None,
    };
    loop {
        if !wanted() {
            return false;
        }
        let got = (task.line).with(|line| !line.is_lent(&task.piece) && !line.busy.replace(true));
        if got {
            return true;
        }
        place.leave();
        let (wake, woken) = oneshot::channel();
        task.line.with(|line| {
            line.waiters.borrow_mut().push(Waiter {
                urgency: task.urgency.clone(),
                piece: task.piece.clone(),
                order,
                wake: Some(wake),
            });
        });
        let got = place.woken.insert(woken).await;
        place.woken = None;
        // The one before leaves the line busy and hands the turn over.
        if let Ok(Woken::Turn) = got {
            return true;
        }
    }
}

impl Task<'_> {
    /// The task needs its piece, or another one waits for it.
    fn needed(&self) -> bool {
        if (self.wanted)() {
            return true;
        }
        let others: Vec<_> = self.line.with(|line| {
            (line.waiters.borrow_mut().iter_mut())
                .filter(|x| x.piece == self.piece && !x.urgency.is(self.urgency))
                .map(|x| x.wake.take())
                .collect()
        });
        let any = !others.is_empty();
        // Those that do not need it any more either are gone the next time.
        for wake in others.into_iter().flatten() {
            let _ = wake.send(Woken::Look);
        }
        any
    }

    /// If something more urgent waits, let it go first, and wait for the turn
    /// to come back. False: nobody needs the piece any more, and the turn is
    /// gone.
    async fn give_way(&self) -> bool {
        if !self.held.get() {
            return true;
        }
        let must = self.line.with(|line| {
            let w = line.waiters.borrow();
            let own = most_urgent(&w, self.urgency, &self.piece);
            w.iter()
                .any(|x| x.wake.is_some() && x.urgency.get() < own && !line.is_lent(&x.piece))
        });
        if !must {
            return true;
        }
        self.held.set(false);
        pass_on(self.line);
        let back = wait(self, 0, &|| self.needed()).await;
        self.held.set(back);
        back
    }

    /// Passes the turn on until `work` is done, and waits for it to come back.
    /// The result is kept also when nobody needs the piece now: the work is
    /// done.
    async fn lend<T>(&self, work: impl Future<Output = T>) -> T {
        if !self.held.replace(false) {
            return work.await;
        }
        let lent = Lent::new(self.line, &self.piece);
        pass_on(self.line);
        let done = work.await;
        self.take_back(lent).await;
        done
    }

    /// Passes the turn on until `work` is done. When it gives the piece, this
    /// task needs no other turn: it doesn't wait for the one that is measured
    /// now. When it gives `None`, the turn is back, to measure the piece here.
    async fn give<T>(&self, work: impl Future<Output = Option<T>>) -> Option<T> {
        if !self.held.replace(false) {
            return work.await;
        }
        let lent = Lent::new(self.line, &self.piece);
        pass_on(self.line);
        let done = work.await;
        if done.is_none() {
            self.take_back(lent).await;
        }
        done
    }

    async fn take_back(&self, lent: Lent<'_>) {
        // This task's place comes before the others that wait for the piece.
        let mut back = std::pin::pin!(wait(self, 0, &|| true));
        let mut lent = Some(lent);
        std::future::poll_fn(|cx| {
            let got = back.as_mut().poll(cx);
            lent.take();
            got
        })
        .await;
        self.held.set(true);
    }
}

/// Hand the turn to the most urgent piece that waits.
fn pass_on(line: &'static LocalKey<Line>) {
    loop {
        let wake = line.with(|line| {
            let mut w = line.waiters.borrow_mut();
            let best = (0..w.len())
                .filter(|&i| w[i].wake.is_some() && !line.is_lent(&w[i].piece))
                .min_by_key(|&i| (most_urgent(&w, &w[i].urgency, &w[i].piece), w[i].order))?;
            w.remove(best).wake
        });
        match wake {
            None => {
                line.with(|line| line.busy.set(false));
                return;
            }
            Some(wake) => {
                if wake.send(Woken::Turn).is_ok() {
                    return;
                }
            }
        }
    }
}

/// The time slices one task measures in.
pub(super) struct Slices<'a> {
    line: &'static LocalKey<Line>,
    wanted: &'a dyn Fn() -> bool,
    urgency: Urgency,
    /// The piece this task has the turn for.
    piece: RefCell<Option<PieceKey>>,
    held: Cell<bool>,
    began_ms: Cell<f64>,
    /// How long the slice may last.
    slice_ms: Cell<f64>,
    end_ms: Cell<f64>,
    worked: Cell<Worked>,
}

impl<'a> Slices<'a> {
    pub fn new(urgency: Urgency, wanted: &'a dyn Fn() -> bool) -> Self {
        Self::in_line(&PIECES, urgency, wanted)
    }

    pub fn in_line(
        line: &'static LocalKey<Line>,
        urgency: Urgency,
        wanted: &'a dyn Fn() -> bool,
    ) -> Self {
        Self {
            line,
            wanted,
            urgency,
            piece: RefCell::new(None),
            held: Cell::new(false),
            began_ms: Cell::new(0.0),
            slice_ms: Cell::new(0.0),
            end_ms: Cell::new(f64::NEG_INFINITY),
            worked: Cell::default(),
        }
    }

    /// Milliseconds of work done in all slices, and in the worker.
    pub fn worked_ms(&self) -> f64 {
        let Worked { page_ms, worker_ms } = self.worked.get();
        page_ms + worker_ms
    }

    pub fn worked(&self) -> Worked {
        self.worked.get()
    }

    pub fn add_worker_ms(&self, ms: f64) {
        let worked = self.worked.get();
        self.worked.set(Worked {
            worker_ms: worked.worker_ms + ms,
            ..worked
        });
    }

    /// A piece is done. The wait for the next turn, and reading the file, are
    /// not work.
    pub fn end(&self) {
        self.count(now_ms());
        self.end_ms.set(f64::NEG_INFINITY);
    }

    /// Waits for the next slice now, also when this one has time left.
    /// `None` as for [`Pace::rest`].
    pub async fn pause(&self) -> Option<()> {
        self.end();
        self.rest().await
    }

    /// The file has been read, which is not work. The slice begins here.
    pub fn go_on(&self) {
        let now = now_ms();
        self.began_ms.set(now);
        self.end_ms.set(now + self.slice_ms.get());
    }

    /// The same, but the slice ends when it would have without the reading.
    /// For long blocks: a chunk of a streamed file is decoded in one go, and
    /// takes as long as a slice.
    pub fn go_on_after_reading(&self) {
        let end = self.began_ms.get() + self.slice_ms.get();
        self.began_ms.set(now_ms());
        self.end_ms.set(end);
    }

    /// Waits for the time of the next slice, and returns its length in ms.
    async fn next(&self) -> f64 {
        let takes = self.line.with(|line| line.takes);
        if takes == Takes::Little {
            return next_other_slice().await;
        }
        // Its tab or its recording is not on screen. The open tab's pieces
        // get nearly all the time.
        let unseen = takes == Takes::AllOnScreen && self.urgency.get() == Priority::Ahead;
        let pieces = PIECES.with(|line| line.busy.get());
        next_scan_slice(unseen.then_some(if pieces { 100 } else { 0 })).await
    }

    fn count(&self, now: f64) {
        if self.end_ms.get() > 0.0 {
            // A slice can go far past its end when the page was suspended.
            let ms = (now - self.began_ms.get()).clamp(0.0, 1000.0);
            let worked = self.worked.get();
            self.worked.set(Worked {
                page_ms: worked.page_ms + ms,
                ..worked
            });
        }
    }
}

impl Slices<'_> {
    /// The piece this task has the turn for.
    fn task(&self) -> Option<Task<'_>> {
        Some(Task {
            line: self.line,
            piece: self.piece.borrow().clone()?,
            urgency: &self.urgency,
            wanted: self.wanted,
            held: &self.held,
        })
    }

    /// How urgent the piece is that this task has the turn for: for this task, or
    /// for one that waits for it. `None`: nobody needs it any more.
    pub fn needed_as(&self) -> Option<Priority> {
        let Some(task) = self.task() else {
            return (self.wanted)().then(|| self.urgency.get());
        };
        let as_urgent = || {
            let line = task.line;
            line.with(|line| most_urgent(&line.waiters.borrow(), &self.urgency, &task.piece))
        };
        task.needed().then(as_urgent)
    }

    /// Lets other tasks measure while `work`, in a worker, makes the piece.
    /// With `None` from it, the piece is measured here after this. Whoever
    /// waits for the piece looks for it in the store when `work` ends.
    pub async fn give<T>(&self, work: impl Future<Output = Option<T>>) -> Option<T> {
        // Waiting is not work, and the next slice starts after it.
        self.end();
        match self.task() {
            Some(task) => task.give(work).await,
            None => work.await,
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
        let task = self.task();
        if let Some(task) = &task {
            if !task.give_way().await {
                self.end_ms.set(f64::NEG_INFINITY);
                return None;
            }
        }
        let ms = self.next().await;
        self.slice_ms.set(ms);
        self.go_on();
        task.map_or_else(self.wanted, |t| t.needed()).then_some(())
    }

    async fn lend<T>(&self, work: impl Future<Output = T>) -> T {
        // Waiting is not work, and the next slice starts after it.
        self.end();
        match self.task() {
            Some(task) => task.lend(work).await,
            None => work.await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        // The same piece for "tab: x" and "strip: x".
        let key = PieceKey::new(name.rsplit(": ").next().unwrap());
        let task = || Task {
            line: &PIECES,
            piece: key.clone(),
            urgency: &urgency,
            wanted: &*wanted,
            held: &held,
        };
        let Some(_turn) = turn(task()).await else {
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
            if !task().give_way().await || !task().needed() {
                log.borrow_mut().push("given up");
                return;
            }
        }
    }

    type Running = std::pin::Pin<Box<dyn Future<Output = ()>>>;

    /// Polls each task once, `rounds` times.
    fn poll(tasks: &mut Vec<Running>, rounds: usize) {
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..rounds {
            tasks.retain_mut(|t| !t.as_mut().poll(&mut cx).is_ready());
        }
    }

    fn finish(mut tasks: Vec<Running>, log: &Log) -> Vec<&'static str> {
        poll(&mut tasks, 50);
        assert!(tasks.is_empty(), "a piece never ended");
        assert!(!PIECES.with(|line| line.busy.get()));
        assert!(PIECES.with(|line| line.waiters.borrow().is_empty()));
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
                )) as Running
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
            Box::pin(piece(name, n, urgency.clone(), always(), log.clone())) as Running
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
        let mut tasks: Vec<Running> = vec![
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
    fn a_piece_another_task_needs_too_is_as_urgent_as_that_task() {
        let log = Log::default();
        let strip = Urgency::new(Priority::Ahead);
        let task = |name, n, urgency: &Urgency| {
            Box::pin(piece(name, n, urgency.clone(), always(), log.clone())) as Running
        };
        let mut tasks = vec![
            task("tab: x", 3, &Urgency::new(Priority::Tab)),
            task("strip: x", 1, &strip),
            task("other", 1, &Urgency::new(Priority::TabLast)),
        ];
        poll(&mut tasks, 1);
        // It comes into view while the tab has it half done.
        strip.raise(Priority::InView);
        assert_eq!(
            finish(tasks, &log),
            ["tab: x", "other", "tab: x", "tab: x", "strip: x"]
        );
    }

    #[test]
    fn a_piece_another_task_waits_for_is_finished() {
        for other_waits in [true, false] {
            let log = Log::default();
            let wanted = Rc::new(Cell::new(true));
            let is_wanted = {
                let wanted = wanted.clone();
                Rc::new(move || wanted.get())
            };
            let other = if other_waits { "tab: x" } else { "tab: y" };
            let mut tasks: Vec<Running> = vec![
                Box::pin(piece(
                    "strip: x",
                    3,
                    Urgency::new(Priority::InView),
                    is_wanted,
                    log.clone(),
                )),
                Box::pin(piece(
                    other,
                    1,
                    Urgency::new(Priority::Tab),
                    always(),
                    log.clone(),
                )),
            ];
            poll(&mut tasks, 1);
            // The view has gone past it.
            wanted.set(false);
            let all = finish(tasks, &log);
            if other_waits {
                assert_eq!(all, ["strip: x", "strip: x", "strip: x", "tab: x"]);
            } else {
                assert_eq!(all, ["strip: x", "given up", "tab: y"]);
            }
        }
    }

    #[test]
    fn a_task_that_goes_away_leaves_the_turn_to_the_others() {
        let log = Log::default();
        let task = |name| {
            let urgency = Urgency::new(Priority::Tab);
            Box::pin(piece(name, 1, urgency, always(), log.clone())) as Running
        };
        let mut tasks = vec![task("first"), task("second"), task("third")];
        let mut cx = Context::from_waker(Waker::noop());
        for t in &mut tasks {
            assert!(t.as_mut().poll(&mut cx).is_pending());
        }
        // "first" ends and hands the turn to "second", which never runs again.
        assert!(tasks[0].as_mut().poll(&mut cx).is_ready());
        tasks.drain(..2);
        assert_eq!(finish(tasks, &log), ["first", "third"]);
    }

    /// A piece that a worker has until `answer` comes.
    async fn lent(name: &'static str, answer: oneshot::Receiver<()>, urgency: Urgency, log: Log) {
        let held = Cell::new(false);
        let wanted = always();
        let task = || Task {
            line: &PIECES,
            piece: PieceKey::new(name.rsplit(": ").next().unwrap()),
            urgency: &urgency,
            wanted: &*wanted,
            held: &held,
        };
        let _turn = turn(task()).await;
        log.borrow_mut().push("sent");
        let _ = task().lend(answer).await;
        assert!(held.get());
        log.borrow_mut().push(name);
    }

    #[test]
    fn others_are_measured_while_a_worker_has_a_piece() {
        let log = Log::default();
        let (answer, wait) = oneshot::channel();
        let ahead = || Urgency::new(Priority::Ahead);
        let mut tasks: Vec<Running> = vec![
            Box::pin(lent("strip: x", wait, ahead(), log.clone())),
            Box::pin(piece("other", 2, ahead(), always(), log.clone())),
            // The same piece: it waits for the one that is on its way.
            Box::pin(piece(
                "tab: x",
                1,
                Urgency::new(Priority::Tab),
                always(),
                log.clone(),
            )),
        ];
        poll(&mut tasks, 6);
        assert_eq!(*log.borrow(), ["sent", "other", "other"]);
        assert!(!PIECES.with(|line| line.busy.get()));
        // One that comes later doesn't get the piece either.
        tasks.push(Box::pin(piece(
            "late: x",
            1,
            Urgency::new(Priority::Asked),
            always(),
            log.clone(),
        )));
        poll(&mut tasks, 3);
        assert_eq!(log.borrow().len(), 3);
        answer.send(()).unwrap();
        // The two only read the kept piece, in the order they came.
        assert_eq!(
            finish(tasks, &log),
            ["sent", "other", "other", "strip: x", "tab: x", "late: x"]
        );
        assert!(PIECES.with(|line| line.lent.borrow().is_empty()));
    }

    /// A piece that a worker makes: `answer` says whether it could.
    async fn given(
        name: &'static str,
        answer: oneshot::Receiver<bool>,
        urgency: Urgency,
        log: Log,
    ) {
        let held = Cell::new(false);
        let wanted = always();
        let task = || Task {
            line: &PIECES,
            piece: PieceKey::new(name),
            urgency: &urgency,
            wanted: &*wanted,
            held: &held,
        };
        let _turn = turn(task()).await;
        log.borrow_mut().push("sent");
        let work = async { answer.await.unwrap().then_some(()) };
        let made = task().give(work).await;
        assert_eq!(held.get(), made.is_none());
        log.borrow_mut().push(name);
    }

    /// The log when a worker answers `made` while another piece, just as
    /// urgent, has 4 of its slices to go.
    fn answer_during_another_piece(made: bool) -> Vec<&'static str> {
        let log = Log::default();
        let (answer, wait) = oneshot::channel();
        let ahead = || Urgency::new(Priority::Ahead);
        let mut tasks: Vec<Running> = vec![
            Box::pin(given("picture", wait, ahead(), log.clone())),
            Box::pin(piece("pitch", 5, ahead(), always(), log.clone())),
        ];
        poll(&mut tasks, 1);
        assert_eq!(*log.borrow(), ["sent", "pitch"]);
        answer.send(made).unwrap();
        let order = finish(tasks, &log);
        assert!(PIECES.with(|line| line.lent.borrow().is_empty()));
        order
    }

    #[test]
    fn a_piece_from_a_worker_does_not_wait_for_the_one_measured_now() {
        assert_eq!(
            answer_during_another_piece(true),
            ["sent", "pitch", "picture", "pitch", "pitch", "pitch", "pitch"]
        );
    }

    #[test]
    fn a_piece_that_a_worker_could_not_make_waits_for_its_turn() {
        assert_eq!(
            answer_during_another_piece(false),
            ["sent", "pitch", "pitch", "pitch", "pitch", "pitch", "picture"]
        );
    }

    #[test]
    fn a_piece_whose_task_goes_away_is_measured_by_the_next() {
        let log = Log::default();
        let (_answer, wait) = oneshot::channel();
        let mut tasks: Vec<Running> = vec![
            Box::pin(lent(
                "strip: x",
                wait,
                Urgency::new(Priority::Ahead),
                log.clone(),
            )),
            Box::pin(piece(
                "tab: x",
                1,
                Urgency::new(Priority::Tab),
                always(),
                log.clone(),
            )),
        ];
        poll(&mut tasks, 3);
        tasks.remove(0);
        assert_eq!(finish(tasks, &log), ["sent", "tab: x"]);
    }
}
