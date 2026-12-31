//! Android's foreground audio service, which keeps the app running in the background, and
//! its notification.

use crate::state::store_fields::*;
use crate::state::AppState;
use crate::tauri_bridge::{tauri_invoke_no_args, tauri_invoke_typed_no_args};
use leptos::prelude::*;

/// Start (or update the notification of) the Android foreground audio service so
/// capture/monitoring survive the app being backgrounded. `mode` is "listening"
/// or "recording". No-op off mobile Tauri; best-effort (logged, not surfaced).
/// MUST be reached from a foreground user gesture — Android 14+ forbids starting
/// a microphone foreground service from the background.
pub(super) async fn start_foreground_service(state: &AppState, mode: &str) {
    if !state.is_mobile_app() {
        return;
    }
    #[derive(serde::Serialize)]
    struct ModeArgs<'a> {
        mode: &'a str,
    }
    if let Err(e) = crate::tauri_bridge::tauri_invoke_args(
        "plugin:audio-service|startForegroundAudio",
        &ModeArgs { mode },
    )
    .await
    {
        state.log_debug("warn", format!("startForegroundAudio failed: {}", e));
        return;
    }
    check_capture_notification(state).await;
}

/// Show the notice about a hidden capture notification when Android will not
/// show it (notifications off for the app or its "Audio capture" category),
/// unless the user closed that notice before.
async fn check_capture_notification(state: &AppState) {
    if state
        .dialogs
        .notif_hidden_notice_dismissed()
        .get_untracked()
    {
        return;
    }
    if let Ok(status) = tauri_invoke_typed_no_args::<
        oversample_ipc::plugins::CaptureNotificationStatus,
    >("plugin:audio-service|areCaptureNotificationsShown")
    .await
    {
        state.dialogs.notif_hidden_notice().set(!status.shown);
    }
}

/// Android's foreground audio service, which keeps the app running in the
/// background, is needed: for listening, for a recording, until that is saved, and
/// for a Monitor or Record that is under way.
pub(crate) fn foreground_service_needed(state: &AppState) -> bool {
    state.sound_in()
        || state.saves_running()
        || state.mic.file_writes().get() > 0
        || state.mic.starts_under_way().with(|starts| !starts.is_empty())
}

/// Stop the Android foreground audio service, unless it is still needed. No-op off
/// mobile Tauri.
pub(crate) async fn stop_foreground_service(state: &AppState) {
    if !state.is_mobile_app() || untrack(|| foreground_service_needed(state)) {
        return;
    }
    state.dialogs.notif_hidden_notice().set(false);
    if let Err(e) = tauri_invoke_no_args("plugin:audio-service|stopForegroundAudio").await {
        state.log_debug("warn", format!("stopForegroundAudio failed: {}", e));
    }
}

/// Persist that we've surfaced the notification-permission rationale so it never
/// re-prompts. Shared by the rationale modal and the no-op fast path below.
pub(crate) fn mark_notif_asked(state: &AppState) {
    state.dialogs.notif_perm_asked().set(true);
    crate::settings::set_bool(crate::settings::keys::NOTIF_PERM_ASKED, true);
}

/// Invoke the native POST_NOTIFICATIONS request (called after the in-app
/// rationale, so the OS prompt is never shown cold). No-op off mobile Tauri.
pub(crate) async fn request_notification_permission(state: &AppState) {
    if !state.is_mobile_app() {
        return;
    }
    let _ = tauri_invoke_no_args("plugin:audio-service|requestNotificationPermission").await;
}

/// During mic setup on mobile Tauri, decide whether to surface the notification
/// rationale before the OS asks. We ask the plugin whether a runtime request is
/// needed (API 33+) and not yet granted; only then do we show the rationale.
/// Persists `notif_perm_asked` so this happens at most once. Best-effort.
pub(super) async fn maybe_prompt_notifications(state: &AppState) {
    if !state.is_mobile_app() {
        return;
    }
    if state.dialogs.notif_perm_asked().get_untracked() {
        return;
    }
    let status = match tauri_invoke_typed_no_args::<
        oversample_ipc::plugins::NotificationPermissionStatus,
    >("plugin:audio-service|isNotificationPermissionGranted")
    .await
    {
        Ok(v) => v,
        Err(_) => return, // plugin unavailable — leave the Monitor-time path as-is
    };
    if !status.runtime_required || status.granted {
        // Older Android (no runtime permission) or already granted — nothing to
        // ask; record it so we don't re-check on every acquisition.
        mark_notif_asked(state);
        return;
    }
    state.dialogs.notif_rationale().set(true);
}
