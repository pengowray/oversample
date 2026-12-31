//! The presses of Monitor, Record and "New live recording" that are under way.

use crate::state::store_fields::*;
use crate::state::{AppState, MicPendingAction, MicStrategy, StartOf};
use leptos::prelude::*;

/// Keeps a press of Monitor or Record in `MicState::starts_under_way` until it is
/// dropped. Its button shows that it starts until [`StartUnderWay::began`].
pub(super) struct StartUnderWay {
    state: AppState,
    number: u32,
}

impl StartUnderWay {
    pub(super) fn new(state: &AppState, action: MicPendingAction) -> Self {
        thread_local! {
            static LAST: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        let number = LAST.get().wrapping_add(1);
        LAST.set(number);
        let start = StartOf { number, action, shown: true };
        state.mic.starts_under_way().update(|starts| starts.push(start));
        Self { state: *state, number }
    }

    /// Its sound is on. That ends every other press of Monitor too, also one that
    /// Android never answers.
    pub(super) fn began(&self) {
        hide_starts(&self.state, |start| {
            start.number == self.number || start.action == MicPendingAction::Listen
        });
    }
}

impl Drop for StartUnderWay {
    fn drop(&mut self) {
        let starts = self.state.mic.starts_under_way();
        starts.update(|starts| starts.retain(|start| start.number != self.number));
    }
}

/// The buttons no longer show that the starts chosen by `which` are under way.
pub(super) fn hide_starts(state: &AppState, which: impl Fn(&StartOf) -> bool) {
    let starts = state.mic.starts_under_way();
    if starts.with_untracked(|all| all.iter().any(|start| start.shown && which(start))) {
        starts.update(|all| {
            for start in all.iter_mut().filter(|start| which(start)) {
                start.shown = false;
            }
        });
    }
}

/// `action` was pressed and its sound is not on yet, for its button. Not while the user
/// chooses a mic.
pub(crate) fn is_starting(state: &AppState, action: MicPendingAction) -> bool {
    let starts = state.mic.starts_under_way();
    state.mic.strategy().get() != MicStrategy::None
        && starts.with(|all| all.iter().any(|start| start.shown && start.action == action))
}

/// Monitor, Record or "New live recording" was pressed and what it starts is not on yet:
/// the mic opens, Android asks for a permission, or an earlier recording is still being
/// saved. Not while the user chooses a mic.
pub(crate) fn start_under_way(state: &AppState) -> bool {
    state.mic.opening_live_file().get()
        || state
            .mic
            .starts_under_way()
            .with(|all| all.iter().any(|start| start.shown))
}

thread_local! {
    /// How often the user cancelled all starts: Monitor, Record and "New live recording".
    pub(super) static STARTS_CANCELLED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// How often the user cancelled the start of a recording, but not Monitor.
    pub(super) static RECORD_STARTS_CANCELLED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// How often the user turned Monitor off.
    pub(super) static MONITOR_TURNED_OFF: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Monitor was pressed, and live sound is not heard yet.
pub(super) fn monitor_starts(state: &AppState) -> bool {
    state.mic.starts_under_way().with_untracked(|all| {
        all.iter()
            .any(|start| start.shown && start.action == MicPendingAction::Listen)
    })
}

/// How often a start of `action` was cancelled.
pub(super) fn times_cancelled(action: MicPendingAction) -> u32 {
    let all = STARTS_CANCELLED.get();
    match action {
        MicPendingAction::Record => all.wrapping_add(RECORD_STARTS_CANCELLED.get()),
        MicPendingAction::Listen | MicPendingAction::Arm => all,
    }
}

/// The longest that the button of "New live recording" stays busy, in ms. A browser's
/// question about the mic can stay unanswered, and the button then works again.
const NEW_LIVE_LIMIT_MS: i32 = 30_000;

/// A press of "New live recording", held until its file is open or the mic chooser
/// is shown. Until then the button shows a spinner and does nothing when pressed,
/// for `NEW_LIVE_LIMIT_MS` at most. A stop ([`stopped`]) also makes it work again.
pub struct NewLive {
    state: AppState,
    /// Which press it is.
    number: u32,
}

thread_local! {
    /// The number of the last press of "New live recording".
    static LAST_NEW_LIVE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl NewLive {
    /// `None` while the button is busy with an earlier press.
    pub fn begin(state: &AppState) -> Option<Self> {
        if state.mic.opening_live_file().get_untracked() {
            return None;
        }
        state.mic.opening_live_file().set(true);
        let number = LAST_NEW_LIVE.get().wrapping_add(1);
        LAST_NEW_LIVE.set(number);
        let state = *state;
        wasm_bindgen_futures::spawn_local(async move {
            crate::web_util::sleep_ms(NEW_LIVE_LIMIT_MS).await;
            Self::ends(&state, number);
        });
        Some(Self { state, number })
    }

    /// The button is no longer busy, unless a later press made it so.
    fn ends(state: &AppState, number: u32) {
        if LAST_NEW_LIVE.get() == number && state.mic.opening_live_file().get_untracked() {
            state.mic.opening_live_file().set(false);
        }
    }
}

impl Drop for NewLive {
    fn drop(&mut self) {
        Self::ends(&self.state, self.number);
    }
}

/// A press of Record, from the press until the recording has started or won't.
///
/// Meanwhile `starting_recording` is set, and a second press does nothing (see
/// [`toggle_record`]). Dropping this clears it, on every way out of a start.
pub(super) struct StartGate {
    pub(super) start: StartUnderWay,
    /// Which press it is.
    number: u32,
}

thread_local! {
    /// The number of the last press of Record. After a stop ([`stopped`]) a new press
    /// can start a recording while an earlier one is still ending.
    static LAST_RECORD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl StartGate {
    /// `None` while an earlier press is under way.
    pub(super) fn engage(state: &AppState) -> Option<Self> {
        if state.mic.starting_recording().get_untracked() {
            return None;
        }
        state.mic.starting_recording().set(true);
        LAST_RECORD.set(LAST_RECORD.get().wrapping_add(1));
        Some(Self {
            start: StartUnderWay::new(state, MicPendingAction::Record),
            number: LAST_RECORD.get(),
        })
    }

    /// The mic was stopped since the press.
    pub(super) fn is_over(&self) -> bool {
        self.number != LAST_RECORD.get()
            || !self.start.state.mic.starting_recording().get_untracked()
    }
}

impl Drop for StartGate {
    fn drop(&mut self) {
        if !self.is_over() {
            self.start.state.mic.starting_recording().set(false);
        }
    }
}
