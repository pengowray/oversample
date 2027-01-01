//! Opens the mic that the Mic menu names. Nothing here knows for which press: a Record
//! that is cancelled while Monitor waits leaves the mic open for Monitor. When a function
//! here returns, `acquisition_state` is right, except after a stop: `stopped` sets it then.

use super::service::maybe_prompt_notifications;
use crate::audio::mic_backend::Opened;
use crate::state::store_fields::*;
use crate::state::{AppState, MicAcquisitionState, MicBackend, MicPendingAction, MicStrategy};
use crate::tauri_bridge::tauri_invoke_typed_no_args;
use leptos::prelude::*;

/// Why [`open_chosen`] gives no mic.
pub(super) enum NotOpen {
    /// The user has to choose a mic first ([`ask_which_mic`]).
    AskFirst,
    /// It was stopped or failed, or the Mic menu says "No microphone".
    No,
}

/// The mic that is open and ready.
pub(super) fn ready_mic(state: &AppState) -> Option<MicBackend> {
    if state.mic.acquisition_state().get_untracked() != MicAcquisitionState::Ready {
        return None;
    }
    let backend = state.mic.backend().get_untracked()?;
    if !backend.is_open() {
        // It has closed by itself.
        state.mic.acquisition_state().set(MicAcquisitionState::Idle);
        return None;
    }
    Some(backend)
}

/// The channels, "Max sample rate" or "Max bit depth" have changed since `backend` was
/// opened. The mic stays open for a few seconds after Monitor, and after "New live
/// recording", so a change can come while it is open. It takes effect at the next start.
/// False while the mic is in use.
pub(super) fn format_changed(state: &AppState, backend: MicBackend) -> bool {
    backend.format_changed(state)
        && !state.hearing_live_untracked()
        && !state.recording_now_untracked()
}

/// Closes and opens the mic for a changed Channels setting. False when it was stopped or
/// failed.
pub(super) async fn reopen_for_format(state: &AppState, backend: MicBackend) -> bool {
    // "None" or another mic chosen meanwhile stops the open (`set_strategy` looks at this
    // state).
    state.mic.acquisition_state().set(MicAcquisitionState::Acquiring);
    let now = match backend.reopen(state).await {
        Opened::Yes => MicAcquisitionState::Ready,
        Opened::No => MicAcquisitionState::Idle,
        Opened::Stopped => return false,
    };
    state.mic.acquisition_state().set(now);
    now == MicAcquisitionState::Ready
}

/// Whether the app may use a mic. Android needs the Microphone permission for every mic
/// (the raw USB one for its foreground service), and for choosing a mic to record with.
pub(super) async fn is_allowed(state: &AppState, strategy: MicStrategy) -> bool {
    if strategy == MicStrategy::None || ensure_record_permission(state).await {
        return true;
    }
    state.mic.acquisition_state().set(MicAcquisitionState::Idle);
    false
}

/// Opens the mic that `strategy` names. The caller holds a turn.
pub(super) async fn open_chosen(
    state: &AppState,
    strategy: MicStrategy,
) -> Result<MicBackend, NotOpen> {
    // The backends report a specific failure (e.g. the browser's "Microphone
    // permission denied") in the status message; keep it when there is one.
    state.status.message().set(None);

    let backend = match strategy {
        MicStrategy::None => {
            state.log_debug("info", "open_chosen: strategy=None, mic disabled");
            return Err(NotOpen::No);
        }
        MicStrategy::Ask => return Err(NotOpen::AskFirst),
        MicStrategy::Browser => MicBackend::Browser,
        MicStrategy::Selected => match state.mic.backend().get_untracked() {
            Some(backend) => backend,
            None => {
                state.mic.strategy().set(MicStrategy::Ask);
                return Err(NotOpen::AskFirst);
            }
        },
    };
    state.mic.acquisition_state().set(MicAcquisitionState::Acquiring);
    match backend.open(state).await {
        Opened::Yes => {
            if strategy == MicStrategy::Browser {
                state.mic.backend().set(Some(backend));
            }
            state.mic.acquisition_state().set(MicAcquisitionState::Ready);
            let st = *state;
            wasm_bindgen_futures::spawn_local(async move {
                maybe_prompt_notifications(&st).await;
            });
            Ok(backend)
        }
        // Another mic can have been chosen meanwhile: it stays chosen.
        Opened::Stopped => Err(NotOpen::No),
        Opened::No => {
            state.mic.strategy().set(MicStrategy::Ask);
            state.mic.backend().set(None);
            state.mic.device_info().set(None);
            state.mic.selected_device().set(None);
            let (now, text) = match strategy {
                MicStrategy::Browser => (
                    MicAcquisitionState::Failed,
                    "Browser mic failed. Please choose a microphone.",
                ),
                _ => (MicAcquisitionState::Idle, "Microphone failed. Please choose again."),
            };
            state.mic.acquisition_state().set(now);
            // The WebUSB mic's problem and its fix show in the chooser, where the mic can
            // be connected again.
            if strategy == MicStrategy::Selected
                && state.mic.webusb_problem().get_untracked().is_some()
            {
                return Err(NotOpen::AskFirst);
            }
            if state.status.message().get_untracked().is_none() {
                state.status.message().set(Some(text.into()));
            }
            Err(NotOpen::No)
        }
    }
}

/// Shows the mic chooser. `action` runs after the choice (`after_choice`).
pub(super) fn ask_which_mic(state: &AppState, action: MicPendingAction) {
    state.mic.pending_action().set(Some(action));
    state.mic.acquisition_state().set(MicAcquisitionState::AwaitingChoice);
    state.mic.show_chooser().set(true);
}

/// Ask Android for the Microphone (RECORD_AUDIO) permission before a mic is
/// opened. Android shows its prompt only while it is still willing to ask; when
/// the permission is refused, the notice with "Open settings" is shown and this
/// returns false. Returns true off Android.
///
/// Also false while Android's prompt is open for an earlier press, which goes on
/// after the answer: the plugin answers only the last request it was given. After
/// a minute the prompt is taken as gone, and the next press asks again.
async fn ensure_record_permission(state: &AppState) -> bool {
    thread_local! {
        static ASKED_AT: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
    }
    if !state.is_mobile_app() {
        return true;
    }
    let now = js_sys::Date::now();
    if ASKED_AT.get().is_some_and(|t| now - t < 60_000.0) {
        return false;
    }
    ASKED_AT.set(Some(now));
    let answer = tauri_invoke_typed_no_args::<oversample_ipc::plugins::PermissionGranted>(
        "plugin:usb-audio|requestAudioPermission",
    )
    .await;
    ASKED_AT.set(None);
    match answer {
        Ok(result) => {
            state.dialogs.mic_access_notice().set(!result.granted);
            if !result.granted {
                state.log_debug("error", "RECORD_AUDIO permission denied");
            }
            result.granted
        }
        Err(e) => {
            // The plugin only exists on Android; let the mic open report any
            // real failure.
            state.log_debug("warn", format!("requestAudioPermission failed: {}", e));
            true
        }
    }
}
