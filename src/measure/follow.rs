//! A panel's result for the part it shows, kept up to date.

use super::queue::{Priority, Slices};
use super::{join, piece, plan, store, unkept, Ended};
use crate::canvas::tile_work::now_ms;
use crate::region::{Part, Work};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::sleep_ms;
use leptos::prelude::*;
use oversample_core::measure::{Measure, Span};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Wait this long after a part or a setting last changed, so a drag does not
/// measure at each step.
const SETTLE_MS: f64 = 120.0;
/// While it keeps changing, measure at least this often.
const LONGEST_WAIT_MS: f64 = 300.0;
/// A result that is not complete is shown this often.
const SHOW_EVERY_MS: f64 = 500.0;
/// Work on one part before it stops and the user is asked, ms. A power
/// spectrum of a whole hour takes less.
const MOST_WORK_MS: f64 = 60_000.0;

/// What a panel wants measured.
pub struct Wanted<M: Measure> {
    pub part: Part,
    pub settings: M::Settings,
    pub join: M::Join,
}

impl<M: Measure> Clone for Wanted<M> {
    fn clone(&self) -> Self {
        Self {
            part: self.part.clone(),
            settings: self.settings.clone(),
            join: self.join.clone(),
        }
    }
}

impl<M: Measure> PartialEq for Wanted<M> {
    fn eq(&self, other: &Self) -> bool {
        self.part == other.part && self.settings == other.settings && self.join == other.join
    }
}

/// A result, with the part and the settings it is for.
pub struct Shown<M: Measure> {
    pub part: Part,
    pub settings: M::Settings,
    pub join: M::Join,
    pub out: M::Out,
    /// Every piece of the part is in it.
    pub complete: bool,
}

/// What [`follow`] gives.
pub struct Following<M: Measure> {
    /// The newest result. It stays when the part changes, until there is one
    /// for the new part: see [`Following::is_old`].
    pub shown: RwSignal<Option<Arc<Shown<M>>>, LocalStorage>,
    pub work: RwSignal<Work>,
    wanted: Memo<bool>,
    old: RwSignal<bool>,
}

impl<M: Measure> Clone for Following<M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: Measure> Copy for Following<M> {}

impl<M: Measure> Following<M> {
    /// The result is of a part or settings chosen before. Draw it dimmed.
    /// Tracked.
    pub fn is_old(&self) -> bool {
        self.old.get()
    }

    /// There is a part to measure. Tracked.
    pub fn has_part(&self) -> bool {
        self.wanted.get()
    }

    /// Show this measurement's progress in the bar at the top of the sidebar.
    pub fn in_part_bar(self, state: AppState) -> Self {
        Effect::new(move |_| state.region.work().set(self.work.get()));
        on_cleanup(move || state.region.work().set(Work::None));
        self
    }
}

/// The task's side of a [`Following`].
struct Runner<M: Measure> {
    state: AppState,
    shown: RwSignal<Option<Arc<Shown<M>>>, LocalStorage>,
    work: RwSignal<Work>,
    old: RwSignal<bool>,
    /// What is wanted now.
    newest: RefCell<Option<Wanted<M>>>,
    /// Goes up with each change of `newest`.
    version: Cell<u32>,
    /// When `newest` began to change after the last measurement started.
    changing_since: Cell<Option<f64>>,
    changed_ms: Cell<f64>,
    running: Cell<bool>,
    /// The panel is closed.
    gone: Cell<bool>,
}

/// Measures the part and settings that `wanted` gives, again whenever they
/// change, until the component that called this is gone. `wanted` is reactive.
/// With `None` nothing is measured, and the last result stays.
pub fn follow<M: Measure>(
    state: AppState,
    wanted: impl Fn() -> Option<Wanted<M>> + 'static,
) -> Following<M> {
    let has_part = RwSignal::new(false);
    let runner = Rc::new(Runner::<M> {
        state,
        shown: RwSignal::new_local(None),
        work: RwSignal::new(Work::None),
        old: RwSignal::new(false),
        newest: RefCell::new(None),
        version: Cell::new(0),
        changing_since: Cell::new(None),
        changed_ms: Cell::new(0.0),
        running: Cell::new(false),
        gone: Cell::new(false),
    });
    let following = Following {
        shown: runner.shown,
        work: runner.work,
        wanted: Memo::new(move |_| has_part.get()),
        old: runner.old,
    };
    let for_cleanup = StoredValue::new_local(runner.clone());
    on_cleanup(move || {
        for_cleanup.try_with_value(|r| r.gone.set(true));
    });
    Effect::new(move |_| {
        let want = wanted();
        has_part.set(want.is_some());
        if *runner.newest.borrow() == want {
            return;
        }
        runner.change(want);
        if !runner.running.replace(true) {
            leptos::task::spawn_local(run(runner.clone()));
        }
    });
    following
}

impl<M: Measure> Runner<M> {
    fn change(&self, want: Option<Wanted<M>>) {
        *self.newest.borrow_mut() = want;
        self.version.set(self.version.get().wrapping_add(1));
        let now = now_ms();
        self.changed_ms.set(now);
        if self.changing_since.get().is_none() {
            self.changing_since.set(Some(now));
        }
    }

    fn set_work(&self, to: Work) {
        if self.work.try_get_untracked().is_some_and(|w| w != to) {
            self.work.set(to);
        }
    }

    fn set_old(&self, to: bool) {
        if self.old.try_get_untracked().is_some_and(|o| o != to) {
            self.old.set(to);
        }
    }

    fn show(&self, want: &Wanted<M>, pieces: &[(Span, Arc<M::Piece>)], complete: bool) {
        let p = &want.part;
        let out = join::<M>(
            &p.sound,
            &want.settings,
            &want.join,
            (p.start, p.end),
            pieces,
        );
        self.put(want, out, complete);
    }

    fn put(&self, want: &Wanted<M>, out: M::Out, complete: bool) {
        if self.gone.get() {
            return;
        }
        let _ = self.shown.try_set(Some(Arc::new(Shown {
            part: want.part.clone(),
            settings: want.settings.clone(),
            join: want.join.clone(),
            out,
            complete,
        })));
        self.set_old(false);
    }

    /// Wait until the part has stopped changing, but not for long.
    async fn settle(&self) {
        loop {
            let now = now_ms();
            let since = self.changing_since.get().unwrap_or(now);
            let until = (self.changed_ms.get() + SETTLE_MS).min(since + LONGEST_WAIT_MS);
            if now >= until || self.gone.get() {
                return;
            }
            sleep_ms((until - now).ceil() as i32).await;
        }
    }

    /// Wait until the user asks to go on, or something else is wanted.
    async fn paused(&self, version: u32) -> bool {
        let asked = self.state.region.go_on().get_untracked();
        while !self.gone.get() && self.version.get() == version {
            if self.state.region.go_on().get_untracked() != asked {
                return true;
            }
            sleep_ms(100).await;
        }
        false
    }
}

/// Measures what is wanted until nothing new is.
async fn run<M: Measure>(r: Rc<Runner<M>>) {
    let mut done = None;
    // Outside the Effect that started this: writing signals there would run
    // it again.
    crate::web_util::yield_now().await;
    while !r.gone.get() && done != Some(r.version.get()) {
        done = Some(once(&r).await);
    }
    r.running.set(false);
}

/// Measures what is wanted now. Returns the version it ended with: a change
/// after it needs another run.
async fn once<M: Measure>(r: &Runner<M>) -> u32 {
    let version = r.version.get();
    let Some(want) = r.newest.borrow().clone() else {
        r.changing_since.set(None);
        r.set_work(Work::None);
        r.set_old(r.shown.with_untracked(Option::is_some));
        return version;
    };
    let part = &want.part;
    if part.kind.is_moment() {
        r.changing_since.set(None);
        moment(r, &want).await;
        return version;
    }
    let id = part.sound.id();
    let plan = plan::<M>(&part.sound, &want.settings, (part.start, part.end));
    let mut pieces: Vec<_> = plan
        .iter()
        .map_while(|&(s, alone)| Some((s, store::get::<M>(&id, &want.settings, s, alone)?)))
        .collect();
    if pieces.len() == plan.len() {
        r.changing_since.set(None);
        r.show(&want, &pieces, true);
        r.set_work(Work::Done);
        return version;
    }
    r.set_old(r.shown.with_untracked(Option::is_some));
    let measured = |pieces: &[(Span, Arc<M::Piece>)]| {
        pieces
            .last()
            .map_or(0, |(s, _)| s.end.min(part.end).saturating_sub(part.start))
    };
    r.set_work(Work::Measuring(measured(&pieces)));
    r.settle().await;
    r.changing_since.set(None);
    if r.version.get() != version || r.gone.get() {
        return version;
    }

    // A piece that the next part needs too is finished.
    let current = Cell::new(plan[pieces.len()]);
    let wanted = || {
        if r.gone.get() {
            return false;
        }
        if r.version.get() == version {
            return true;
        }
        r.newest.borrow().as_ref().is_some_and(|w| {
            w.part.sound == part.sound
                && w.settings == want.settings
                && self::plan::<M>(&w.part.sound, &w.settings, (w.part.start, w.part.end))
                    .contains(&current.get())
        })
    };
    let slices = Slices::new(&wanted);
    let mut allowed = MOST_WORK_MS;
    let mut shown_ms = now_ms();
    for &(span, alone) in &plan[pieces.len()..] {
        current.set((span, alone));
        let made = piece::<M>(
            r.state,
            &part.sound,
            &want.settings,
            (span, alone),
            Priority::Tab,
            &slices,
        )
        .await;
        match made {
            Ok(p) => pieces.push((span, p)),
            Err(Ended::NotWanted) => return version,
            Err(Ended::Unreadable) => {
                r.set_work(Work::Failed);
                return version;
            }
        }
        if r.version.get() != version || r.gone.get() {
            return version;
        }
        let complete = pieces.len() == plan.len();
        if complete || now_ms() - shown_ms >= SHOW_EVERY_MS {
            r.show(&want, &pieces, complete);
            r.set_work(if complete {
                Work::Done
            } else {
                Work::Measuring(measured(&pieces))
            });
            shown_ms = now_ms();
        }
        if !complete && slices.worked_ms() >= allowed {
            r.show(&want, &pieces, false);
            r.set_work(Work::Paused(measured(&pieces)));
            if !r.paused(version).await {
                return version;
            }
            allowed = f64::INFINITY;
            r.set_work(Work::Measuring(measured(&pieces)));
        }
    }
    version
}

/// Measure the sound at the play position or the microphone's newest: as one
/// piece, at once, and not kept.
async fn moment<M: Measure>(r: &Runner<M>, want: &Wanted<M>) {
    let p = &want.part;
    if p.is_empty() {
        return;
    }
    let span = Span {
        start: p.start,
        end: p.end,
        from: p.start,
        to: p.end,
    };
    let wanted = || !r.gone.get();
    let slices = Slices::new(&wanted);
    let made = unkept::<M>(r.state, &p.sound, &want.settings, (span, true), &slices).await;
    if let Ok(made) = made {
        r.show(want, &[(span, Arc::new(made))], true);
        r.set_work(Work::Done);
    }
}
