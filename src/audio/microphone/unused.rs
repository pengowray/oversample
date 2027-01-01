//! Closes a mic that nothing uses. The mic stays open when Monitor is turned off, so that
//! the next Monitor or Record starts at once. It closes after [`KEEP_OPEN_MS`], and then
//! Android no longer shows its sign that an app uses the mic. A mic that "New live recording"
//! opened stays open until Monitor or Record has used it.

use super::starts::start_under_way;
use crate::audio::mic_backend;
use crate::state::store_fields::*;
use crate::state::{AppState, MicAcquisitionState, MicBackend};
use crate::web_util::sleep_ms;
use leptos::prelude::*;
use std::cell::Cell;

/// How long the mic stays open when nothing uses it, in ms.
const KEEP_OPEN_MS: i32 = 10_000;

/// How long until the next look at a start that is under way, in ms.
const LOOK_AGAIN_MS: i32 = 1_000;

thread_local! {
    /// [`KEEP_OPEN_MS`], or what a test has set.
    static KEEP_OPEN_TIME: Cell<i32> = const { Cell::new(KEEP_OPEN_MS) };
    /// The number of the last call of [`close_soon`] or [`cancel_close`]. An earlier
    /// `close_soon` does nothing more.
    static LAST_CALL: Cell<u32> = const { Cell::new(0) };
}

/// For the browser tests: a shorter time than [`KEEP_OPEN_MS`].
pub(crate) fn set_keep_open_time(ms: i32) {
    KEEP_OPEN_TIME.set(ms);
}

/// Closes the mic after [`KEEP_OPEN_MS`], unless Monitor or a recording is on by then. Call
/// it when Monitor is turned off, and when a start of Monitor or Record has ended.
pub(super) fn close_soon(state: &AppState) {
    let call = next_call();
    let state = *state;
    wasm_bindgen_futures::spawn_local(async move {
        sleep_ms(KEEP_OPEN_TIME.get()).await;
        // When the sound is on, its end closes the mic or calls this again.
        while LAST_CALL.get() == call
            && MicBackend::open_now().is_some()
            && !state.sound_in_untracked()
        {
            if close_unused(&state).await {
                return;
            }
            sleep_ms(LOOK_AGAIN_MS).await;
        }
    });
}

/// Cancels the close that [`close_soon`] has planned. For "New live recording", whose mic
/// stays open until Monitor or Record has used it.
pub(super) fn cancel_close() {
    next_call();
}

fn next_call() -> u32 {
    LAST_CALL.set(LAST_CALL.get().wrapping_add(1));
    LAST_CALL.get()
}

/// Closes the mic that is open. False when Monitor, a recording or a start uses it.
async fn close_unused(state: &AppState) -> bool {
    if in_use(state) {
        return false;
    }
    // Until this returns: Monitor or Record pressed while the mic closes waits, and then
    // opens it again.
    let _turn = mic_backend::queue_turn(state).await;
    if in_use(state) {
        return false;
    }
    if let Some(open) = MicBackend::open_now() {
        state.log_debug("info", format!("mic closed: nothing has used {open:?}"));
        let now = state.mic.acquisition_state();
        if now.get_untracked() == MicAcquisitionState::Ready {
            now.set(MicAcquisitionState::Idle);
        }
        open.close(state).await;
    }
    true
}

/// A start that is not shown doesn't count, because Android may never answer it. If it is
/// opening the mic now, it has the turn that [`close_unused`] waits for.
fn in_use(state: &AppState) -> bool {
    state.sound_in_untracked() || untrack(|| start_under_way(state))
}
