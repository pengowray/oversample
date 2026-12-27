//! A panel's result for the part it shows, kept up to date.

use super::queue::{Priority, Slices, Urgency};
use super::{join, measured_now, piece, plan, store, Ended};
use crate::canvas::tile_work::now_ms;
use crate::region::{Kind, Part, Sound, Work};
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
/// While the view follows playback, the result shown is of a view a moment
/// ago. It counts as old only after this long.
const STILL_NEW_MS: f64 = 1000.0;
/// Least time between two results. A view that follows playback changes with
/// each frame.
const LEAST_SHOWN_MS: f64 = 100.0;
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
        work_in_bar(state, move || self.work.get());
        self
    }
}

/// Show `work` in the bar at the top of the sidebar, until the component that
/// called this is gone.
pub fn work_in_bar(state: AppState, work: impl Fn() -> Work + 'static) {
    Effect::new(move |_| state.region.work().set(work()));
    on_cleanup(move || state.region.work().set(Work::None));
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
    /// When `shown` was set.
    shown_ms: Cell<f64>,
    /// `RegionState::go_on` when this part was first wanted.
    go_on_before: Cell<u32>,
    running: Cell<bool>,
    /// [`look_once_settled`] is waiting.
    will_look: Cell<bool>,
    /// The panel is closed.
    gone: Cell<bool>,
    urgency: Urgency,
}

/// Measures the part and settings that `wanted` gives, again whenever they
/// change, until the component that called this is gone. `wanted` is reactive.
/// With `None` nothing is measured. The last result stays until there is a new
/// one, unless it is of another recording.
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
        shown_ms: Cell::new(0.0),
        go_on_before: Cell::new(state.region.go_on().get_untracked()),
        running: Cell::new(false),
        will_look: Cell::new(false),
        gone: Cell::new(false),
        urgency: Urgency::new(Priority::Tab),
    });
    let following = Following {
        shown: runner.shown,
        work: runner.work,
        wanted: Memo::new(move |_| has_part.get()),
        old: runner.old,
    };
    let for_cleanup = StoredValue::new_local(runner.clone());
    on_cleanup(move || {
        for_cleanup.try_with_value(|r| {
            r.gone.set(true);
            r.urgency.look_again();
        });
    });
    Effect::new(move |_| {
        let want = wanted();
        has_part.set(want.is_some());
        // The microphone can have new sound for a part of the same samples:
        // see `Sound::read`.
        let live = matches!(&want, Some(w) if w.part.kind == Kind::Microphone);
        if !live && *runner.newest.borrow() == want {
            return;
        }
        runner.change(want);
        if !runner.will_look.replace(true) {
            leptos::task::spawn_local(look_once_settled(runner.clone()));
        }
        if !runner.running.replace(true) {
            leptos::task::spawn_local(run(runner.clone()));
        }
    });
    following
}

impl<M: Measure> Runner<M> {
    fn change(&self, want: Option<Wanted<M>>) {
        let part = |w: &Option<Wanted<M>>| w.as_ref().map(|w| w.part.clone());
        let before = self.newest.replace(want);
        if part(&before) != part(&self.newest.borrow()) {
            let go_on = self.state.region.go_on().get_untracked();
            self.go_on_before.set(go_on);
        }
        if self.shows_another_sound() {
            let _ = self.shown.try_set(None);
        }
        self.version.set(self.version.get().wrapping_add(1));
        let now = now_ms();
        self.changed_ms.set(now);
        if self.changing_since.get().is_none() {
            self.changing_since.set(Some(now));
        }
        self.urgency.look_again();
    }

    /// `sound` is of a recording that was left, or of the microphone. A result
    /// for it is not shown: its buttons would act on what is open now.
    fn was_left(&self, sound: &Sound) -> bool {
        match self.newest.borrow().as_ref() {
            Some(w) => !sound.id().same_recording(&w.part.sound.id()),
            None => sound.key.file != self.state.current_file_id(),
        }
    }

    fn shows_another_sound(&self) -> bool {
        self.shown
            .with_untracked(|s| s.as_ref().is_some_and(|s| self.was_left(&s.part.sound)))
    }

    fn set_work(&self, to: Work) {
        if self.work.try_get_untracked().is_some_and(|w| w != to) {
            self.work.set(to);
        }
    }

    /// Sets `old` for the result shown now, and returns it.
    fn check_old(&self) -> bool {
        let newest = self.newest.borrow();
        let old = self.shown.try_with_untracked(|shown| {
            let Some(s) = shown else { return false };
            let Some(w) = newest.as_ref() else {
                return true;
            };
            if s.settings != w.settings || s.join != w.join || s.part.kind != w.part.kind {
                return true;
            }
            let moves = s.part.kind == Kind::InView || s.part.kind.is_moment();
            let new = now_ms() - self.shown_ms.get() < STILL_NEW_MS;
            s.part != w.part && !(moves && new && s.part.sound == w.part.sound)
        });
        let old = old.unwrap_or(false);
        if self.old.try_get_untracked().is_some_and(|o| o != old) {
            self.old.set(old);
        }
        old
    }

    /// The bar shows progress when there is nothing to show yet, or it is
    /// old. Not for each step of a view that follows playback.
    fn tell(&self, measured: u64) {
        let old = self.check_old();
        if old || self.shown.try_with_untracked(Option::is_none) == Some(true) {
            self.set_work(Work::Measuring(measured));
        }
    }

    /// The user asked for the rest of this part.
    fn asked_for_all(&self) -> bool {
        self.state.region.go_on().get_untracked() != self.go_on_before.get()
    }

    /// `w` is wanted no more, but only because its part still moves, as a view
    /// that follows playback or a selection that is dragged does. Its result
    /// is needed: with a newer one each time, there would never be any. Not
    /// when the newest part has been measured already.
    fn still_moves(&self, w: &Wanted<M>) -> bool {
        let newest = self.newest.borrow();
        let Some(n) = newest.as_ref() else {
            return false;
        };
        // A view that follows playback moves about once in 1/32 of its length.
        // One that does not overlap the view from before was jumped to.
        let follows_playback = || {
            n.part.kind == Kind::InView
                && n.part.start < w.part.end
                && w.part.start < n.part.end
                && self.state.playback.is_playing().get_untracked()
        };
        let moving = now_ms() - self.changed_ms.get() < SETTLE_MS || follows_playback();
        moving
            && n.part.kind == w.part.kind
            && n.part.sound == w.part.sound
            && n.settings == w.settings
            && !is_stored(n)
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
        if self.gone.get() || self.was_left(&want.part.sound) {
            return;
        }
        let _ = self.shown.try_set(Some(Arc::new(Shown {
            part: want.part.clone(),
            settings: want.settings.clone(),
            join: want.join.clone(),
            out,
            complete,
        })));
        self.shown_ms.set(now_ms());
        self.check_old();
    }

    /// Wait until the last result has been there for [`LEAST_SHOWN_MS`].
    /// Moments have a pace of their own.
    async fn not_too_often(&self) {
        let is_moment = self
            .newest
            .borrow()
            .as_ref()
            .is_some_and(|w| w.part.kind.is_moment());
        let wait = self.shown_ms.get() + LEAST_SHOWN_MS - now_ms();
        if wait > 0.0 && !is_moment {
            sleep_ms(wait.ceil() as i32).await;
        }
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
        while !self.gone.get() && self.version.get() == version {
            if self.asked_for_all() {
                return true;
            }
            sleep_ms(100).await;
        }
        false
    }
}

/// Once the part has stopped changing, a piece that waits for its turn may
/// not be needed any more ([`Runner::still_moves`]).
async fn look_once_settled<M: Measure>(r: Rc<Runner<M>>) {
    loop {
        let left = r.changed_ms.get() + SETTLE_MS - now_ms();
        if left < 0.0 || r.gone.get() {
            break;
        }
        sleep_ms(left.ceil() as i32 + 1).await;
    }
    r.will_look.set(false);
    r.urgency.look_again();
}

/// Measures what is wanted until nothing new is.
async fn run<M: Measure>(r: Rc<Runner<M>>) {
    let mut done = None;
    // Outside the Effect that started this: writing signals there would run
    // it again.
    crate::web_util::yield_now().await;
    while !r.gone.get() && done != Some(r.version.get()) {
        r.not_too_often().await;
        done = Some(once(&r).await);
    }
    r.running.set(false);
}

/// Measures what is wanted now. Returns the version it was for: a change
/// after it needs another run.
async fn once<M: Measure>(r: &Runner<M>) -> u32 {
    let mut settled = false;
    let (version, want, plan, mut pieces) = loop {
        let version = r.version.get();
        let Some(want) = r.newest.borrow().clone() else {
            r.changing_since.set(None);
            r.set_work(Work::None);
            r.check_old();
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
        let pieces: Vec<_> = plan
            .iter()
            .map_while(|&(s, alone)| Some((s, store::get::<M>(&id, &want.settings, s, alone)?)))
            .collect();
        if pieces.len() == plan.len() {
            r.changing_since.set(None);
            r.show(&want, &pieces, true);
            r.set_work(Work::Done);
            return version;
        }
        if settled {
            r.changing_since.set(None);
            break (version, want, plan, pieces);
        }
        r.tell(measured::<M>(part, &pieces));
        r.settle().await;
        if r.gone.get() {
            return version;
        }
        settled = true;
    };
    let part = &want.part;

    let current = Cell::new(plan[pieces.len()]);
    let so_far = Cell::new(measured::<M>(part, &pieces));
    let wanted = || {
        if r.gone.get() {
            return false;
        }
        r.tell(so_far.get());
        // A piece that the next part needs too is finished.
        r.version.get() == version
            || r.still_moves(&want)
            || r.newest.borrow().as_ref().is_some_and(|w| {
                w.part.sound == part.sound
                    && w.settings == want.settings
                    && self::plan::<M>(&w.part.sound, &w.settings, (w.part.start, w.part.end))
                        .contains(&current.get())
            })
    };
    let slices = Slices::new(r.urgency.clone(), &wanted);
    let mut shown_ms = now_ms();
    for &(span, alone) in &plan[pieces.len()..] {
        current.set((span, alone));
        r.urgency.set(if pieces.len() + 1 == plan.len() {
            Priority::TabLast
        } else {
            Priority::Tab
        });
        let made = piece::<M>(r.state, &part.sound, &want.settings, (span, alone), &slices).await;
        match made {
            Ok(p) => pieces.push((span, p)),
            Err(Ended::NotWanted) => return version,
            Err(Ended::Unreadable) => {
                r.set_work(Work::Failed);
                return version;
            }
        }
        if r.gone.get() || (r.version.get() != version && !r.still_moves(&want)) {
            return version;
        }
        so_far.set(measured::<M>(part, &pieces));
        let complete = pieces.len() == plan.len();
        if complete || now_ms() - shown_ms >= SHOW_EVERY_MS {
            r.show(&want, &pieces, complete);
            r.set_work(if complete {
                Work::Done
            } else {
                Work::Measuring(so_far.get())
            });
            shown_ms = now_ms();
        }
        if !complete && slices.worked_ms() >= MOST_WORK_MS && !r.asked_for_all() {
            r.show(&want, &pieces, false);
            r.set_work(Work::Paused(so_far.get()));
            if !r.paused(version).await {
                return version;
            }
            r.set_work(Work::Measuring(so_far.get()));
        }
    }
    version
}

/// All its pieces are in the store.
fn is_stored<M: Measure>(w: &Wanted<M>) -> bool {
    let part = &w.part;
    super::stored::<M>(&part.sound, &w.settings, (part.start, part.end)).is_some()
}

/// Samples of `part` that `pieces` have, from its start.
fn measured<M: Measure>(part: &Part, pieces: &[(Span, Arc<M::Piece>)]) -> u64 {
    pieces
        .last()
        .map_or(0, |(s, _)| s.end.min(part.end).saturating_sub(part.start))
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
    // It is old soon, so in the worker it goes before the pieces in view.
    let slices = Slices::new(Urgency::new(Priority::Asked), &wanted);
    let made = measured_now::<M>(
        r.state,
        &p.sound,
        &want.settings,
        (span, true),
        &slices,
        |_| {},
    )
    .await;
    if let Ok(made) = made {
        r.show(want, &[(span, made)], true);
        r.set_work(Work::Done);
    }
}
