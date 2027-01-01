//! Where new recordings go: the choice in the Record menu.
//!
//! It is kept in two places. `PlaybackState::record_mode` has how the device keeps
//! a recording, and starts anew with the app. Google Drive is a stored choice for
//! one account (`cloud::recordings`). Use [`chosen`] and [`choose`], not the two.
//!
//! The menu can be changed during a recording. What it says when the recording
//! stops then applies to that recording too, except that a recording that is being
//! written to a file stays in that file ([`on_recording`]). No file is moved or
//! deleted by a change.

use crate::cloud::recordings::{self, ForDrive};
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::{AppState, RecordMode};
use leptos::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordTo {
    /// A file on the device. Apps only.
    File,
    /// Only the app, until the user saves the recording: its memory, and in a browser the
    /// browser's storage too ([`is_browser`]).
    Memory,
    /// Google Drive. The apps keep the recording as a file on the device too: the
    /// upload can go on after a restart, and Drive can be full or out of reach.
    Drive,
    /// "Monitor only": Record is off.
    Nowhere,
}

/// The Record menu's choice. Reactive.
pub fn chosen(state: AppState) -> RecordTo {
    match state.playback.record_mode().get() {
        RecordMode::ListenOnly => RecordTo::Nowhere,
        _ if state.drive.save_recordings().get() => RecordTo::Drive,
        RecordMode::ToFile => RecordTo::File,
        RecordMode::ToMemory => RecordTo::Memory,
    }
}

/// [`RecordTo::Memory`] is "To this browser": the browser keeps the recording until it is
/// downloaded or deleted, and the next visit lists it ([`crate::audio::unsaved_list`]).
/// Reactive.
pub fn is_browser(state: AppState) -> bool {
    !state.is_tauri && crate::opfs_audio::keeps_recordings()
}

thread_local! {
    static KEEP_UNSAVED: ArcRwSignal<bool> = ArcRwSignal::new(
        settings::get_raw(keys::KEEP_UNSAVED).as_deref() != Some("false"),
    );
}

/// "Keep for next visit": whether a browser keeps the recordings made with "To this
/// browser". Like the option, it applies to a recording that is being made from when it
/// stops. Recordings that are kept already stay. Recordings for Google Drive are always
/// kept, so that their upload can go on. Reactive.
pub fn keeps_unsaved() -> bool {
    KEEP_UNSAVED.with(|keep| keep.clone()).get()
}

pub fn set_keep_unsaved(keep: bool) {
    settings::set_raw(keys::KEEP_UNSAVED, if keep { "true" } else { "false" });
    KEEP_UNSAVED.with(|signal| signal.clone()).set(keep);
}

/// The user's choice in the Record menu. Call it from a click handler: Drive can
/// open Google's sign-in.
pub fn choose(state: AppState, to: RecordTo) {
    let mode = state.playback.record_mode();
    match to {
        RecordTo::File => {
            recordings::turn_off();
            mode.set(RecordMode::ToFile);
        }
        RecordTo::Memory => {
            recordings::turn_off();
            mode.set(RecordMode::ToMemory);
        }
        RecordTo::Drive => {
            recordings::turn_on(state);
            // Signed out, it is chosen once the sign-in has succeeded.
            if state.drive.save_recordings().get_untracked() {
                keep_for_drive(state);
            }
        }
        RecordTo::Nowhere => {
            // Drive stays the stored choice, for the next start of the app. A
            // sign-in that is open no longer chooses it.
            recordings::forget_turn_on();
            if state.recording_now_untracked() {
                // Before the mode is changed: the recording that ends here is kept
                // as the option before this one says.
                let at_stop = AtStop::now(state);
                wasm_bindgen_futures::spawn_local(async move {
                    crate::audio::microphone::stop_recording_and_listen(&state, at_stop).await;
                });
            } else {
                crate::audio::microphone::cancel_record_start(&state);
            }
            mode.set(RecordMode::ListenOnly);
        }
    }
}

/// How the device keeps recordings that go to Drive: as at the start of the app.
pub(crate) fn keep_for_drive(state: AppState) {
    let mode = RecordMode::at_start(state.is_tauri);
    state.playback.record_mode().set(mode);
}

/// The Record menu's choice when a recording stops. The recording's save can take
/// minutes, and the menu can be changed meanwhile, for the next recording.
pub(crate) struct AtStop {
    pub to: RecordTo,
    pub for_drive: ForDrive,
}

impl AtStop {
    pub fn now(state: AppState) -> Self {
        Self {
            to: untrack(|| chosen(state)),
            for_drive: recordings::choice_now(),
        }
    }
}

/// Where the recording being made is when it has stopped, with an option of the
/// Record menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnRecording {
    File,
    Memory,
    FileAndDrive,
    /// In a browser, which has no files to write to.
    Drive,
    /// The option stops it.
    Stops,
}

/// `in_file`: the recording being made is written to a file. It stays in it.
pub fn on_recording(to: RecordTo, in_file: bool, is_app: bool) -> OnRecording {
    match to {
        RecordTo::Nowhere => OnRecording::Stops,
        RecordTo::Drive if is_app => OnRecording::FileAndDrive,
        RecordTo::Drive => OnRecording::Drive,
        RecordTo::Memory if !in_file => OnRecording::Memory,
        RecordTo::File | RecordTo::Memory => OnRecording::File,
    }
}

/// The recording being made is written to a file. Reactive.
pub fn recording_in_file(state: AppState) -> bool {
    state.is_tauri && !state.recording_to_memory()
}

/// A recording made in memory gets a file when it stops: "To memory" was changed
/// to an option with a file. `at_stop`: the choice at the stop.
pub fn needs_file(at_stop: RecordTo, in_memory: bool, is_app: bool) -> bool {
    is_app && in_memory && matches!(at_stop, RecordTo::File | RecordTo::Drive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_in_a_file_stays_there() {
        let on = |to| on_recording(to, true, true);
        assert_eq!(on(RecordTo::Memory), OnRecording::File);
        assert_eq!(on(RecordTo::File), OnRecording::File);
        assert_eq!(on(RecordTo::Drive), OnRecording::FileAndDrive);
        assert!(!needs_file(RecordTo::File, false, true));
    }

    #[test]
    fn a_recording_in_memory_follows_the_menu() {
        let on = |to| on_recording(to, false, true);
        assert_eq!(on(RecordTo::File), OnRecording::File);
        assert_eq!(on(RecordTo::Memory), OnRecording::Memory);
        assert_eq!(on(RecordTo::Drive), OnRecording::FileAndDrive);
        assert!(needs_file(RecordTo::File, true, true));
        assert!(needs_file(RecordTo::Drive, true, true));
        assert!(!needs_file(RecordTo::Memory, true, true));
        // A browser has no files to write to.
        assert!(!needs_file(RecordTo::Drive, true, false));
        assert_eq!(
            on_recording(RecordTo::Drive, false, false),
            OnRecording::Drive
        );
    }

    #[test]
    fn listen_only_stops_a_recording() {
        for in_file in [true, false] {
            assert_eq!(
                on_recording(RecordTo::Nowhere, in_file, true),
                OnRecording::Stops
            );
        }
    }
}
