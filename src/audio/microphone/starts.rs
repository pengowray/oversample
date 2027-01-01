//! The presses of Monitor, Record and "New live recording" that are under way ([`Start`]),
//! and the one place that ends them ([`end_starts`]).
//!
//! A start waits for its turn at the mic, for a permission and for the mic to open. During
//! each wait the user can cancel it, and the mic can be stopped. So a start waits with
//! [`Start::wait`] or [`Start::turn`], which then ask whether it still goes on. The steps
//! of the starts are in `steps.rs`, and a test below checks each wait in that file.

use super::unused;
use crate::audio::mic_backend::{self, Turn};
use crate::state::store_fields::*;
use crate::state::{AppState, MicPendingAction, MicStrategy};
use leptos::prelude::*;
use std::future::Future;

/// The longest that the button of "New live recording" stays busy, in ms. A browser's
/// question about the mic can stay unanswered, and the button then works again.
const NEW_LIVE_LIMIT_MS: i32 = 30_000;

/// A press that is under way, in `MicState::starts_under_way`. Changed only in this file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StartOf {
    /// Which press it is.
    number: u32,
    action: MicPendingAction,
    /// Its button is busy: until its sound is on or it has ended. A start that is not
    /// shown can still go on (see [`Start::began`] and `NEW_LIVE_LIMIT_MS`).
    shown: bool,
    /// The user has just chosen a mic for it, and the app reads what that mic can do. It
    /// has not used a mic yet, so a stop of the mic does not end it: when another mic is
    /// chosen now, it goes on with that one.
    in_choice: bool,
    ended: Option<EndedBy>,
    /// It waits for its turn behind a recording that is being saved.
    after_save: bool,
    /// Monitor starts again after a recording, without a press.
    by_itself: bool,
}

/// Why starts end. When a start is ended twice, the later one in this list stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum EndedBy {
    /// The user plays a recording. Ends only a Monitor that starts by itself.
    PlayPressed,
    /// The user turned Monitor off. The mic closes a few seconds later ([`unused`]).
    MonitorOff,
    /// The user cancelled the recording alone, because Monitor is on or starting.
    RecordCancelled,
    /// The mic closes: another one was chosen, it was unplugged or failed, or "Stop" was
    /// pressed in Android's notification. `stopped` also saves a recording that has begun.
    MicStopped,
    /// The user cancelled everything. The mic closes too.
    AllCancelled,
}

impl EndedBy {
    fn ends(self, start: &StartOf) -> bool {
        match self {
            EndedBy::PlayPressed => start.by_itself,
            EndedBy::MonitorOff => start.action == MicPendingAction::Listen,
            EndedBy::RecordCancelled => start.action == MicPendingAction::Record,
            EndedBy::MicStopped => !start.in_choice,
            EndedBy::AllCancelled => true,
        }
    }
}

impl StartOf {
    fn after_end(self, by: EndedBy) -> Self {
        if !by.ends(&self) {
            return self;
        }
        Self { ended: self.ended.max(Some(by)), shown: false, ..self }
    }

    /// The start `number` has its sound on.
    fn after_began(self, number: u32) -> Self {
        let hides = self.number == number || self.action == MicPendingAction::Listen;
        Self { shown: self.shown && !hides, ..self }
    }
}

/// One press of Monitor, Record or "New live recording". It is in `starts_under_way` until
/// this is dropped, so keep it to the end of the start: Android's foreground service stays
/// on for it.
pub(super) struct Start {
    state: AppState,
    number: u32,
    action: MicPendingAction,
}

impl Start {
    /// `None` while an earlier press of Record or of "New live recording" is shown: the
    /// second press then does nothing. A second press of Monitor is a start of its own,
    /// because Android may never answer the first one.
    pub(super) fn press(state: &AppState, action: MicPendingAction) -> Option<Self> {
        Self::new(state, action, false)
    }

    /// Monitor, which was on before a recording and starts again after it.
    pub(super) fn monitor_again(state: &AppState) -> Option<Self> {
        let start = Self::new(state, MicPendingAction::Listen, false)?;
        change_start(state, start.number, |start| start.by_itself = true);
        Some(start)
    }

    /// As [`Self::press`], for an action that waited for the choice of a mic. Call
    /// [`Self::choice_is_over`] when what the mic can do has been read.
    pub(super) fn after_choice(state: &AppState, action: MicPendingAction) -> Option<Self> {
        Self::new(state, action, true)
    }

    fn new(state: &AppState, action: MicPendingAction, in_choice: bool) -> Option<Self> {
        thread_local! {
            static LAST: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        if action != MicPendingAction::Listen && is_starting_untracked(state, action) {
            return None;
        }
        let number = LAST.get().wrapping_add(1);
        LAST.set(number);
        let start = StartOf {
            number,
            action,
            shown: true,
            in_choice,
            ended: None,
            after_save: false,
            by_itself: false,
        };
        state.mic.starts_under_way().update(|starts| starts.push(start));
        let state = *state;
        if action == MicPendingAction::Arm {
            wasm_bindgen_futures::spawn_local(async move {
                crate::web_util::sleep_ms(NEW_LIVE_LIMIT_MS).await;
                change_start(&state, number, |start| start.shown = false);
            });
        }
        Some(Self { state, number, action })
    }

    pub(super) fn action(&self) -> MicPendingAction {
        self.action
    }

    /// Why it has ended. `None` while it goes on.
    pub(super) fn ended_by(&self) -> Option<EndedBy> {
        self.state.mic.starts_under_way().with_untracked(|starts| {
            starts.iter().find(|start| start.number == self.number).and_then(|start| start.ended)
        })
    }

    /// Whether this start still goes on.
    pub(super) fn goes_on(&self) -> bool {
        self.ended_by().is_none()
    }

    /// Waits for `work` to end. `None` when this start has ended meanwhile. `work` is never
    /// left half done.
    pub(super) async fn wait<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let done = work.await;
        self.goes_on().then_some(done)
    }

    /// Waits for its turn to use the mic. An earlier open, close or save ends first. Its
    /// place in the queue is taken at the call. `None`: this start has ended meanwhile.
    pub(super) fn turn(&self) -> impl Future<Output = Option<Turn>> + '_ {
        let turn = mic_backend::queue_turn(&self.state);
        let after_save = mic_backend::is_saving();
        change_start(&self.state, self.number, |start| start.after_save = after_save);
        async move {
            let turn = self.wait(turn).await;
            change_start(&self.state, self.number, |start| start.after_save = false);
            turn
        }
    }

    /// The app has read what the chosen mic can do. From now on a stop of the mic ends this.
    pub(super) fn choice_is_over(&self) {
        change_start(&self.state, self.number, |start| start.in_choice = false);
    }

    /// Its sound is on, so its button is no longer busy. Nor is Monitor's for any other
    /// press, also one that Android never answers. Those presses still go on: Monitor
    /// pressed after Record turns the sound on during the recording.
    pub(super) fn began(&self) {
        change_starts(&self.state, |start| start.after_began(self.number));
    }
}

impl Drop for Start {
    fn drop(&mut self) {
        let ended_by = self.ended_by();
        let starts = self.state.mic.starts_under_way();
        starts.update(|starts| starts.retain(|start| start.number != self.number));
        // It can have opened the mic and then been cancelled, or failed to record. After a
        // stop, the mic that is open now belongs to a later start.
        let stopped = matches!(ended_by, Some(EndedBy::MicStopped | EndedBy::AllCancelled));
        if self.action != MicPendingAction::Arm && !stopped {
            unused::close_soon(&self.state);
        }
    }
}

/// Ends the starts that `by` ends. They find out at the end of their wait.
pub(super) fn end_starts(state: &AppState, by: EndedBy) {
    let ends = state.mic.starts_under_way().with_untracked(|starts| {
        let ends = starts.iter().filter(|start| start.ended.is_none() && by.ends(start));
        ends.map(|start| format!("{:?}", start.action)).collect::<Vec<_>>()
    });
    if !ends.is_empty() {
        state.log_debug("info", format!("starts ended by {by:?}: {}", ends.join(", ")));
    }
    change_starts(state, |start| start.after_end(by));
}

/// Changes the list. Writes it only when `change` changes a start.
fn change_starts(state: &AppState, change: impl Fn(StartOf) -> StartOf) {
    let starts = state.mic.starts_under_way();
    if starts.with_untracked(|all| all.iter().any(|start| change(*start) != *start)) {
        starts.update(|all| all.iter_mut().for_each(|start| *start = change(*start)));
    }
}

/// [`change_starts`] for the start `number`.
fn change_start(state: &AppState, number: u32, change: impl Fn(&mut StartOf)) {
    change_starts(state, |mut start| {
        if start.number == number {
            change(&mut start);
        }
        start
    });
}

fn any_start(state: &AppState, is: impl Fn(&StartOf) -> bool) -> bool {
    state.mic.starts_under_way().with(|starts| starts.iter().any(is))
}

/// `action` was pressed, and its sound is not on yet (for "New live recording": its file is
/// not open yet). Not while the user chooses a mic. Tracked.
pub(crate) fn is_starting(state: &AppState, action: MicPendingAction) -> bool {
    any_start(state, |start| start.shown && start.action == action)
}

/// [`is_starting`] for code outside Effects and views.
pub(crate) fn is_starting_untracked(state: &AppState, action: MicPendingAction) -> bool {
    untrack(|| is_starting(state, action))
}

/// Whether the button of `action` shows that it starts: [`is_starting`], but not with
/// "No microphone". Tracked.
pub(crate) fn shows_starting(state: &AppState, action: MicPendingAction) -> bool {
    state.mic.strategy().get() != MicStrategy::None && is_starting(state, action)
}

/// [`is_starting`] for any action. Tracked.
pub(crate) fn start_under_way(state: &AppState) -> bool {
    any_start(state, |start| start.shown)
}

/// A start waits for a recording that is being saved, for the notice about the save.
/// Tracked.
pub(crate) fn start_waits_for_save(state: &AppState) -> bool {
    any_start(state, |start| start.after_save && start.ended.is_none())
}

/// A Monitor or Record is in the list, also one that has ended and not returned yet.
/// Tracked. "New live recording" makes no sound and does not count.
pub(super) fn keeps_service_on(state: &AppState) -> bool {
    any_start(state, |start| start.action != MicPendingAction::Arm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use MicPendingAction::{Arm, Listen, Record};

    fn start(action: MicPendingAction) -> StartOf {
        StartOf {
            number: 1,
            action,
            shown: true,
            in_choice: false,
            ended: None,
            after_save: false,
            by_itself: false,
        }
    }

    fn in_choice(action: MicPendingAction) -> StartOf {
        StartOf { in_choice: true, ..start(action) }
    }

    fn ended(of: StartOf, by: EndedBy) -> bool {
        let after = of.after_end(by);
        assert_eq!(after.shown, after.ended.is_none());
        after.ended.is_some()
    }

    #[test]
    fn monitor_off_and_a_cancelled_recording_end_only_their_own_starts() {
        for of in [start, in_choice] {
            assert!(ended(of(Listen), EndedBy::MonitorOff));
            assert!(!ended(of(Record), EndedBy::MonitorOff));
            assert!(!ended(of(Arm), EndedBy::MonitorOff));
            assert!(ended(of(Record), EndedBy::RecordCancelled));
            assert!(!ended(of(Listen), EndedBy::RecordCancelled));
            assert!(!ended(of(Arm), EndedBy::RecordCancelled));
        }
    }

    #[test]
    fn play_ends_only_a_monitor_that_starts_by_itself() {
        for action in [Listen, Record, Arm] {
            assert!(!ended(start(action), EndedBy::PlayPressed));
        }
        let again = StartOf { by_itself: true, ..start(Listen) };
        for by in [EndedBy::PlayPressed, EndedBy::MonitorOff, EndedBy::MicStopped] {
            assert!(ended(again, by));
        }
        assert!(!ended(again, EndedBy::RecordCancelled));
    }

    #[test]
    fn a_stop_of_the_mic_leaves_the_starts_whose_mic_was_just_chosen() {
        for action in [Listen, Record, Arm] {
            assert!(ended(start(action), EndedBy::MicStopped));
            assert!(!ended(in_choice(action), EndedBy::MicStopped));
            assert!(ended(in_choice(action), EndedBy::AllCancelled));
        }
    }

    #[test]
    fn a_stop_of_the_mic_counts_more_than_a_cancelled_recording() {
        use EndedBy::*;
        for (first, second, stays) in [
            (RecordCancelled, MicStopped, MicStopped),
            (MicStopped, RecordCancelled, MicStopped),
            (AllCancelled, MicStopped, AllCancelled),
        ] {
            assert_eq!(start(Record).after_end(first).after_end(second).ended, Some(stays));
        }
    }

    #[test]
    fn monitor_goes_on_unseen_when_a_recording_has_begun() {
        let after = StartOf { number: 2, ..start(Listen) }.after_began(1);
        assert_eq!((after.shown, after.ended), (false, None));
        assert!(!start(Record).after_began(1).shown);
        // Another press of Record, after this one was cancelled.
        assert!(StartOf { number: 2, ..start(Record) }.after_began(1).shown);
        assert!(StartOf { number: 2, ..start(Arm) }.after_began(1).shown);
    }

    /// A wait in `steps.rs` that forgets to ask whether its start goes on.
    #[test]
    fn each_wait_in_a_start_asks_whether_it_goes_on() {
        let source = include_str!("steps.rs");
        let waits: Vec<&str> = source.split(".await").collect();
        for before in &waits[..waits.len() - 1] {
            let statement = before.rsplit([';', '{', '}']).next().unwrap_or_default();
            let text: String = statement.split_whitespace().collect();
            let asks = ["start.wait(", "start.turn(", "&start", ",start)", ",start,", "//Nocheck:"];
            assert!(asks.iter().any(|a| text.contains(a)), "Use start.wait here:{statement}.await");
        }
        assert!(!source.contains("stop_count"));
    }
}
