//! Android's permission to use a mic.

use crate::state::store_fields::*;
use crate::state::AppState;
use crate::tauri_bridge::tauri_invoke_typed_no_args;
use leptos::prelude::*;

/// Ask Android for the Microphone (RECORD_AUDIO) permission before a mic is
/// opened. Android shows its prompt only while it is still willing to ask; when
/// the permission is refused, the notice with "Open settings" is shown and this
/// returns false. Returns true off Android.
///
/// Also false while Android's prompt is open for an earlier press, which goes on
/// after the answer: the plugin answers only the last request it was given. After
/// a minute the prompt is taken as gone, and the next press asks again.
pub(super) async fn ensure_record_permission(state: &AppState) -> bool {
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
