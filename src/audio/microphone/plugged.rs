//! A mic was plugged in or unplugged, or gives no more sound.

use super::{is_starting_untracked, query_mic_info, stopped, toggle_record};
use crate::audio::mic_backend;
use crate::state::store_fields::*;
use crate::state::{AppState, MicAcquisitionState, MicBackend, MicPendingAction};
use leptos::prelude::*;

/// Handle a USB hot-plug event pushed from the Android plugin via the
/// `window.__oversampleUsbHotplug` global (see app.rs). `event` is "attached" or
/// "detached". Replaces the old 3-second `checkUsbStatus` poll, so events are no
/// longer coalesced/dropped and arrive even while recording.
pub async fn handle_usb_hotplug(state: &AppState, event: &str, product: &str, device_name: &str) {
    state.log_debug(
        "info",
        format!("USB hotplug: {event} — {product} ({device_name})"),
    );
    // Let an already-open mic chooser re-enumerate its device lists.
    state.mic.hotplug_seq().update(|n| *n = n.wrapping_add(1));
    match event {
        "attached" => {
            // Name the device so the usb_connected effect's toast is accurate,
            // badge the mic button, and mark connected (the effect re-shows the
            // "Mic detected" chip + toasts). A USB mic in use keeps its name, which its
            // recording gets.
            let has_usb_mic = state.mic.backend().get_untracked() == Some(MicBackend::RawUsb);
            if !product.is_empty() && !has_usb_mic {
                state.mic.device_name().set(Some(product.to_string()));
            }
            state.mic.new_device_available().set(true);
            state.mic.usb_connected().set(true);
            // Let the device finish enumerating, then refine device info.
            crate::web_util::sleep_ms(500).await;
            query_mic_info(state).await;
        }
        "detached" if !can_be_chosen_mic(state, product, device_name) => {
            state.mic.new_device_available().set(false);
            mic_backend::forget_usb_device_info(state, device_name);
            state.show_info_toast(format!("{product} disconnected"));
            query_mic_info(state).await;
        }
        "detached" => {
            // Was the mic we're showing/using this USB device? (Direct-USB backend, a
            // cpal mic of its name, or a device_info marked USB.) If so, reset it below
            // so the UI updates.
            let backend = state.mic.backend().get_untracked();
            let was_active_usb = backend == Some(MicBackend::RawUsb)
                || (backend == Some(MicBackend::Cpal)
                    && state.mic.selected_device().get_untracked().is_some())
                || state
                    .mic
                    .device_info()
                    .get_untracked()
                    .map(|i| i.connection_type == "USB")
                    .unwrap_or(false);

            // A mid-recording unplug can't continue — stop (and finalize) it.
            // Listening, when it is on too, ends with it: its mic is gone.
            let was_recording = state.recording_now_untracked();
            let closing = (was_active_usb && (was_recording || state.hearing_live_untracked()))
                .then(|| stopped(state));

            // Before the wait: another mic can be picked while the recording is
            // saved.
            if was_active_usb {
                forget_mic(state);
            }
            state.mic.new_device_available().set(false);
            state.mic.usb_connected().set(false);
            mic_backend::forget_usb_device_info(state, device_name);

            if let Some(closing) = closing {
                closing.await;
            } else if was_recording {
                toggle_record(state).await;
            }
            // cpal can have said first that this mic is gone, and that the recording
            // was stopped.
            if was_recording || !shows_disconnect(state) {
                let text = disconnected_text(true, was_recording);
                if was_recording {
                    state.show_lasting_toast(text);
                } else {
                    state.show_info_toast(text);
                }
            }
            query_mic_info(state).await;
        }
        other => {
            state.log_debug("warn", format!("USB hotplug: unknown event '{other}'"));
        }
    }
}

/// Whether the USB device `product` at `device_name` can be the mic that the user chose.
/// "System default" can be any device. A mic of Android's own list has a name with the
/// product's in it ("USB-Audio - DUO-CAPTURE EX"). If one has not, and was unplugged, cpal
/// says so (`handle_mic_disconnected`).
fn can_be_chosen_mic(state: &AppState, product: &str, device_name: &str) -> bool {
    let Some(chosen) = state.mic.selected_device().get_untracked() else {
        return true;
    };
    match state.mic.backend().get_untracked() {
        Some(MicBackend::RawUsb) => device_name.is_empty() || chosen == device_name,
        Some(MicBackend::Cpal) => chosen.to_lowercase().contains(&product.to_lowercase()),
        _ => true,
    }
}

/// The open USB mic gives no more sound (the native event `usb-stream-error`). When it was
/// unplugged, Android's "detached" comes before or after this.
pub async fn handle_usb_stream_error(state: &AppState, message: &str) {
    state.log_debug("error", format!("USB stream error: {message}"));
    if message.contains("device disconnected") {
        state.mic.usb_connected().set(false);
        return handle_mic_disconnected(state).await;
    }
    let was_recording = state.recording_now_untracked();
    let closing = stopped(state);
    forget_mic(state);
    if was_recording {
        let reason = format!("{NO_MORE_SOUND} — recording stopped");
        state.show_lasting_toast(reason.clone());
        mic_backend::set_stop_reason(Some(reason));
    } else {
        state.show_error_toast(NO_MORE_SOUND);
    }
    closing.await;
    mic_backend::set_stop_reason(None);
    query_mic_info(state).await;
}

/// The mic that is open through cpal was disconnected (the native event
/// `mic-disconnected`), which has ended its sound. A recording is stopped and saved
/// and listening ends, as when a USB mic is unplugged ([`handle_usb_hotplug`]).
pub async fn handle_mic_disconnected(state: &AppState) {
    state.log_debug("error", "The mic was disconnected");
    // "USB (Raw)" for a mic that the app reads itself.
    let connection = state.mic.connection_type().get_untracked();
    let is_usb = connection.is_some_and(|c| c.starts_with("USB"));
    let was_recording = state.recording_now_untracked();
    let was_in_use = was_recording
        || state.hearing_live_untracked()
        || is_starting_untracked(state, MicPendingAction::Record);
    let closing = stopped(state);
    // Before the wait, as in `handle_usb_hotplug`.
    forget_mic(state);
    // An open mic chooser lists the mics again.
    state.mic.hotplug_seq().update(|n| *n = n.wrapping_add(1));
    let reason = disconnected_text(is_usb, was_recording);
    if was_recording {
        state.show_lasting_toast(reason);
        mic_backend::set_stop_reason(Some(reason.into()));
    } else if was_in_use {
        state.show_info_toast(reason);
    }
    closing.await;
    mic_backend::set_stop_reason(None);
    query_mic_info(state).await;
}

/// The mic in use is gone: the mic button no longer shows it, and the next Monitor or
/// Record asks which mic to use.
fn forget_mic(state: &AppState) {
    state.mic.backend().set(None);
    state.mic.selected_device().set(None);
    state.mic.device_info().set(None);
    state.mic.acquisition_state().set(MicAcquisitionState::Idle);
}

/// What the user is told when the open USB mic gives no more sound and Android has not
/// said that it was unplugged.
const NO_MORE_SOUND: &str = "USB mic stopped sending sound";

/// What the user is told when the open mic is disconnected.
fn disconnected_text(is_usb: bool, was_recording: bool) -> &'static str {
    match (is_usb, was_recording) {
        (true, true) => "USB mic disconnected — recording stopped",
        (true, false) => "USB mic disconnected",
        (false, true) => "Mic disconnected — recording stopped",
        (false, false) => "Mic disconnected",
    }
}

/// The message on screen says that the mic was disconnected or gives no more sound, and
/// perhaps that its recording was stopped and how much of it is missing.
fn shows_disconnect(state: &AppState) -> bool {
    let starts = [disconnected_text(true, false), disconnected_text(false, false), NO_MORE_SOUND];
    state.status.message().with_untracked(|shown| {
        shown
            .as_deref()
            .is_some_and(|text| starts.iter().any(|start| text.starts_with(start)))
    })
}
