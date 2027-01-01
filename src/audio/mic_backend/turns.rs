//! The queue for opening and closing a mic ([`Turn`]), and what it also waits for: a
//! recording that is being saved ([`Save`]) and the user's answer about a USB mic
//! ([`UsbQuestion`]). Also counts the stops, so that an open can tell that it was stopped.

use super::web::web_sound_awaited;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

/// The longest wait for an earlier open or close, in ms. One that has not ended
/// by then is not waited for, so that a call that never answers can't keep the
/// mic from opening again.
const TURN_WAIT_MS: i32 = 10_000;

/// The longest wait for a recording that is being saved, in ms. Android keeps
/// one shared-storage entry at a time, so a new recording has to wait.
const SAVE_WAIT_MS: f64 = 15.0 * 60_000.0;

/// The longest wait for the user's answer to a [`UsbQuestion`], in ms.
const USB_QUESTION_WAIT_MS: f64 = 15.0 * 60_000.0;

/// How long a save runs before the app says that it is saving, in ms.
const SAVE_NOTICE_MS: i32 = 1_000;

thread_local! {
    /// Settles when the last open or close in the queue has ended.
    static LAST_TURN: RefCell<Option<js_sys::Promise>> = const { RefCell::new(None) };
    /// When the save under way began (`Date.now`). `None`: nothing is saved now.
    static SAVE_BEGAN: Cell<Option<f64>> = const { Cell::new(None) };
    /// Goes up when a save begins and when it ends.
    static SAVE_CHANGES: Cell<u32> = const { Cell::new(0) };
    /// When the open [`UsbQuestion`] began (`Date.now`).
    static USB_ASKED: Cell<Option<f64>> = const { Cell::new(None) };
    /// Goes up when a [`UsbQuestion`] begins and when it ends.
    static USB_QUESTION_CHANGES: Cell<u32> = const { Cell::new(0) };
    /// See [`stop_count`].
    static STOP_COUNT: Cell<u32> = const { Cell::new(0) };
}

/// Held while a native mic opens or closes, until it is dropped. Both take
/// several calls to the native side, and a close that overlaps an open would
/// close the mic that the open has just made. Empty in the browser when there is no queue.
pub struct Turn(Option<js_sys::Function>);

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(done) = &self.0 {
            let _ = done.call0(&JsValue::NULL);
        }
    }
}

/// Waits for its turn to open or close a native mic. The place in the queue is
/// taken at the call, before the future runs. Ends after `TURN_WAIT_MS` at the
/// latest, not counting the time in which a recording was being saved or Android
/// asked the user about a USB mic. In the
/// browser a closed mic is gone at once (`webusb_mic` waits for its device by
/// itself), so there is a queue only while a recording is made or waits for the
/// end of its sound.
pub fn queue_turn(state: &AppState) -> impl std::future::Future<Output = Turn> + 'static {
    let queued = state.is_tauri || state.recording_now_untracked() || web_sound_awaited();
    let place = queued.then(|| {
        let mut done = None;
        let ended = js_sys::Promise::new(&mut |resolve, _| done = Some(resolve));
        let before = LAST_TURN.with(|t| t.borrow_mut().replace(ended));
        (before, Turn(done))
    });
    async move {
        let Some((before, turn)) = place else {
            return Turn(None);
        };
        if let Some(before) = before {
            loop {
                let changes = || (SAVE_CHANGES.get(), USB_QUESTION_CHANGES.get());
                let at_first = changes();
                let limit = js_sys::Promise::new(&mut |resolve, _| {
                    let _ = window().set_timeout_with_callback_and_timeout_and_arguments_1(
                        &resolve,
                        TURN_WAIT_MS,
                        &JsValue::TRUE,
                    );
                });
                let first = js_sys::Promise::race(&js_sys::Array::of2(&before, &limit));
                let timed_out = JsFuture::from(first).await.is_ok_and(|v| v.is_truthy());
                // With a save or a question in that time, the turns before this
                // one may have waited for it too: they get the whole limit again.
                if !timed_out || !(is_saving() || is_asking_about_usb() || changes() != at_first) {
                    break;
                }
            }
        }
        turn
    }
}

/// Held while a native mic's recording is stopped and saved, until it is
/// dropped. A turn that waits behind it waits for the whole save.
pub struct Save {
    state: AppState,
    /// `SAVE_CHANGES` when it began.
    number: u32,
}

/// Counts a save as begun. A save that takes longer than `SAVE_NOTICE_MS` shows
/// "Saving recording…" until it ends.
pub fn begin_save(state: &AppState) -> Save {
    let state = *state;
    let number = SAVE_CHANGES.get().wrapping_add(1);
    SAVE_CHANGES.set(number);
    SAVE_BEGAN.set(Some(js_sys::Date::now()));
    wasm_bindgen_futures::spawn_local(async move {
        crate::web_util::sleep_ms(SAVE_NOTICE_MS).await;
        if SAVE_CHANGES.get() == number {
            state.mic.slow_save().set(true);
        }
    });
    Save { state, number }
}

impl Drop for Save {
    fn drop(&mut self) {
        // A later save has begun when this one took longer than `SAVE_WAIT_MS`.
        if SAVE_CHANGES.get() != self.number {
            return;
        }
        SAVE_CHANGES.set(self.number.wrapping_add(1));
        SAVE_BEGAN.set(None);
        self.state.mic.slow_save().set(false);
    }
}

/// Held while Android asks the user for permission to use a USB mic. A turn that
/// waits behind it waits for the answer. Otherwise both would open the mic when the
/// user allows it, and the second would close the first one's connection.
pub(super) struct UsbQuestion;

impl UsbQuestion {
    pub(super) fn begin() -> Self {
        USB_QUESTION_CHANGES.set(USB_QUESTION_CHANGES.get().wrapping_add(1));
        USB_ASKED.set(Some(js_sys::Date::now()));
        Self
    }
}

impl Drop for UsbQuestion {
    fn drop(&mut self) {
        USB_QUESTION_CHANGES.set(USB_QUESTION_CHANGES.get().wrapping_add(1));
        USB_ASKED.set(None);
    }
}

/// Whether a [`UsbQuestion`] is open, for `USB_QUESTION_WAIT_MS` at most.
fn is_asking_about_usb() -> bool {
    USB_ASKED
        .get()
        .is_some_and(|asked| js_sys::Date::now() - asked < USB_QUESTION_WAIT_MS)
}

/// Whether a recording is being saved, for `SAVE_WAIT_MS` at most.
pub(crate) fn is_saving() -> bool {
    SAVE_BEGAN
        .get()
        .is_some_and(|began| js_sys::Date::now() - began < SAVE_WAIT_MS)
}

/// How often the mic has been told to stop and close. An open that finds this
/// changed was stopped while it waited for a permission or a device. A press of Monitor or
/// Record doesn't read this: `microphone::starts` says whether it goes on.
pub(crate) fn stop_count() -> u32 {
    STOP_COUNT.get()
}

/// Counts a stop: an open under way ends with no mic.
pub(crate) fn note_stop() {
    STOP_COUNT.set(STOP_COUNT.get().wrapping_add(1));
}
