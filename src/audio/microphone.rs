//! Microphone control: unified record/listen API.
//!
//! This module provides the public API for microphone recording and listening.
//! Backend-specific operations (Web Audio, cpal, USB, WebUSB) are delegated to the
//! `MicBackend` methods in `mic_backend`. Finalization is handled by
//! `live_recording`.

use crate::audio::live_recording::FinalizeParams;
use crate::audio::mic_backend::{self, StopResult};
use crate::live_state::Origin;
use crate::record_to::AtStop;
use crate::state::store_fields::*;
use crate::state::{
    AppState, GpsLocation, MicAcquisitionState, MicBackend, MicPendingAction, MicStrategy, StartOf,
};
use crate::tauri_bridge::{
    tauri_invoke_no_args, tauri_invoke_typed_args, tauri_invoke_typed_no_args,
};
use leptos::prelude::*;

// ── GPS location acquisition ────────────────────────────────────────────

/// Query the current WiFi network from the native plugin.
async fn get_wifi_ssid() -> Option<oversample_ipc::plugins::WifiSsidResult> {
    tauri_invoke_typed_no_args("plugin:geolocation|getWifiSsid")
        .await
        .ok()
}

/// Fetch the Android device make/model from the native plugin.
/// Results are cached in state after first call (cached_device_make / cached_device_model).
async fn fetch_device_model(state: &AppState) {
    if state
        .recording_meta
        .cached_model()
        .get_untracked()
        .is_some()
    {
        return;
    }
    let Ok(result) = tauri_invoke_typed_no_args::<oversample_ipc::plugins::DeviceModelResult>(
        "plugin:geolocation|getDeviceModel",
    )
    .await
    else {
        return;
    };
    if !result.manufacturer.is_empty() {
        state
            .recording_meta
            .cached_make()
            .set(Some(result.manufacturer));
    }
    if !result.model.is_empty() {
        state.recording_meta.cached_model().set(Some(result.model));
    }
}

/// Request a one-shot GPS fix from the native geolocation plugin.
/// Returns None if the plugin is unavailable, permission denied, or location times out.
async fn acquire_gps_location() -> Option<GpsLocation> {
    let result: oversample_ipc::plugins::GeolocationResult =
        tauri_invoke_typed_no_args("plugin:geolocation|getCurrentLocation")
            .await
            .ok()?;
    // Error response (permission_denied, timeout, …) carries no coordinates.
    if result.error.is_some() {
        return None;
    }
    let latitude = result.latitude?;
    let longitude = result.longitude?;
    let elevation = if result.has_altitude.unwrap_or(false) {
        result.altitude
    } else {
        None
    };
    Some(GpsLocation {
        latitude,
        longitude,
        elevation,
        accuracy: result.accuracy,
    })
}

// ── Tauri IPC query helpers ─────────────────────────────────────────────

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

/// A USB mic was chosen in the mic list: its Channels row shows and stores the choice for
/// `product` from now on, not for the mic used before.
pub fn usb_mic_chosen(state: &AppState, product: &str) {
    state.mic.device_name().set(Some(product.to_string()));
    mic_backend::forget_usb_device_info(state, "");
}

/// Proactively request access to a USB audio device when it's picked in the mic
/// chooser, so a later recording starts without a permission prompt (the
/// chooser's original purpose). Idempotent — Android returns granted with no
/// dialog if access was already given. No-op off Tauri.
pub async fn ensure_usb_permission(state: &AppState, device_name: &str) {
    if !state.is_tauri {
        return;
    }
    match tauri_invoke_typed_args::<_, oversample_ipc::plugins::UsbPermissionResult>(
        "plugin:usb-audio|requestUsbPermission",
        &oversample_ipc::plugins::UsbDeviceNameArgs {
            device_name: device_name.to_string(),
        },
    )
    .await
    {
        Ok(r) => {
            state.log_debug(
                "info",
                format!(
                    "USB permission for {device_name}: {}",
                    if r.granted { "granted" } else { "denied" }
                ),
            );
            // Read the channel count, for the Channels row, once the mic used before
            // this one is closed.
            if r.granted {
                let _turn = mic_backend::queue_turn(state).await;
                if state.mic.selected_device().get_untracked().as_deref() == Some(device_name) {
                    mic_backend::query_usb_device_info(state, device_name).await;
                }
            }
        }
        Err(e) => state.log_debug("warn", format!("requestUsbPermission failed: {e}")),
    }
}

/// Query mic info without opening the mic. Populates device name/type signals.
pub async fn query_mic_info(state: &AppState) {
    if !state.is_tauri {
        return;
    }
    let backend = state.mic.backend().get_untracked();

    match backend {
        Some(MicBackend::RawUsb) => {
            if let Ok(result) = tauri_invoke_typed_no_args::<
                oversample_ipc::plugins::UsbDeviceListResult,
            >("plugin:usb-audio|listUsbDevices")
            .await
            {
                if let Some(dev) = mic_backend::chosen_usb_mic(state, result.devices) {
                    state.mic.device_name().set(Some(dev.product_name.clone()));
                    state.mic.connection_type().set(Some("USB".to_string()));
                    state.mic.usb_connected().set(true);
                    // Read the channel count, for the Channels row.
                    if dev.has_permission {
                        crate::audio::mic_backend::query_usb_device_info(state, &dev.device_name)
                            .await;
                    }
                    return;
                }
            }
            state.mic.usb_connected().set(false);
        }
        Some(MicBackend::Cpal) | None => {
            if let Ok(result) = tauri_invoke_typed_no_args::<oversample_ipc::mic::DeviceListResult>(
                "mic_list_devices",
            )
            .await
            {
                // The chosen device, or the default when none is chosen.
                let selected = state.mic.selected_device().get_untracked();
                let chosen = result.devices.iter().find(|d| match &selected {
                    Some(name) => &d.name == name,
                    None => d.is_default,
                });
                let device_channels = chosen
                    .and_then(|d| d.sample_rate_ranges.iter().map(|r| r.channels).max())
                    .unwrap_or(0);
                state.mic.cpal_device_channels().set(device_channels as u32);
                state
                    .mic
                    .hardware_rates()
                    .set(chosen.map(|d| d.hardware_rates.clone()).unwrap_or_default());
                if let Some(dev) = chosen {
                    let n = dev.name.to_lowercase();
                    let conn = if dev.is_usb || n.contains("usb") {
                        "USB"
                    } else if n.contains("bluetooth") || n.contains("bt ") {
                        "Bluetooth"
                    } else {
                        "Internal"
                    };
                    state.mic.connection_type().set(Some(conn.to_string()));
                    // The system default is named after the device behind it
                    // when the backend knows it (Linux sound servers).
                    let name = match (&selected, &dev.source_name) {
                        (None, Some(source)) => source.clone(),
                        _ => dev.name.clone(),
                    };
                    state.mic.device_name().set(Some(name));
                    state.mic.manufacturer().set(dev.manufacturer.clone());

                    let mut max_rate: u32 = 0;
                    let mut format_str: Option<String> = None;
                    for range in &dev.sample_rate_ranges {
                        if range.max > max_rate {
                            max_rate = range.max;
                            format_str = Some(range.format.clone());
                        }
                    }
                    // An open mic runs at the rate and depth it was opened with. The one
                    // that is open can also be the mic used before the chosen one.
                    let is_open = mic_backend::cpal_is_open_with(selected.as_deref());
                    if is_open {
                        max_rate = 0;
                        format_str = None;
                    }
                    if max_rate > 0 {
                        state.mic.sample_rate().set(max_rate);
                    }
                    let depth = dev.hardware_depth.filter(|_| !is_open);
                    if let Some(depth) = depth {
                        state.mic.bits_per_sample().set(depth.bits);
                        state.mic.is_float().set(depth.is_float);
                    } else if let Some(fmt) = format_str {
                        let bits: u16 = match fmt.as_str() {
                            "I16" => 16,
                            "I24" => 24,
                            "I32" => 32,
                            "F32" => 32,
                            _ => 0,
                        };
                        if bits > 0 {
                            state.mic.bits_per_sample().set(bits);
                            state.mic.is_float().set(fmt == "F32");
                        }
                    }
                }
            }
        }
        Some(MicBackend::Browser | MicBackend::WebUsb) => {}
    }

    // Also check for USB devices to update usb_connected status
    if let Ok(result) = tauri_invoke_typed_no_args::<oversample_ipc::plugins::UsbDeviceListResult>(
        "plugin:usb-audio|listUsbDevices",
    )
    .await
    {
        let found = result.devices.iter().find(|d| d.is_audio_device);
        // The notes that a mic was found show this name.
        if let Some(dev) = found.filter(|_| state.mic.backend().get_untracked().is_none()) {
            state.mic.device_name().set(Some(dev.product_name.clone()));
        }
        state.mic.usb_connected().set(found.is_some());
    }
}

/// Check for USB audio devices and update `mic_usb_connected` signal.
pub async fn check_usb_status(state: &AppState) {
    if let Ok(result) = tauri_invoke_typed_no_args::<oversample_ipc::plugins::UsbDeviceListResult>(
        "plugin:usb-audio|listUsbDevices",
    )
    .await
    {
        if let Some(dev) = result.devices.iter().find(|d| d.is_audio_device) {
            state.mic.usb_connected().set(true);
            // Not in place of a message about recovered recordings.
            if state.status.message().get_untracked().is_none() {
                state.show_info_toast(format!("USB mic: {}", dev.product_name));
            }
            return;
        }
    }

    state.mic.usb_connected().set(false);
}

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
        || state.mic.starting_recording().get_untracked();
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

// ── Android foreground audio service ─────────────────────────────────────

/// Start (or update the notification of) the Android foreground audio service so
/// capture/monitoring survive the app being backgrounded. `mode` is "listening"
/// or "recording". No-op off mobile Tauri; best-effort (logged, not surfaced).
/// MUST be reached from a foreground user gesture — Android 14+ forbids starting
/// a microphone foreground service from the background.
async fn start_foreground_service(state: &AppState, mode: &str) {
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
async fn maybe_prompt_notifications(state: &AppState) {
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

// ── Backend resolution ──────────────────────────────────────────────────

/// The currently selected mic backend, if any.
fn resolve_active_backend(state: &AppState) -> Option<MicBackend> {
    state.mic.backend().get_untracked()
}

// ── Unified mic acquisition ─────────────────────────────────────────────

/// Unified mic acquisition. Called by both toggle_record and toggle_listen.
/// Returns the resolved MicBackend when the mic is ready, or None if the user
/// cancelled, permission was denied, or the mic failed to open.
pub async fn acquire_mic(state: &AppState, action: MicPendingAction) -> Option<MicBackend> {
    let stops = mic_backend::stop_count();
    // "Ask" only shows the mic chooser here, so it needs no turn. At the start of the
    // app and during a save, a turn can take seconds.
    let only_asks = state.mic.strategy().get_untracked() == MicStrategy::Ask
        && state.mic.acquisition_state().get_untracked() != MicAcquisitionState::Ready;
    // Until this returns: the mic does not close while it opens, and an earlier
    // close or save ends first.
    let _turn = if only_asks {
        None
    } else {
        mic_backend::turn_to_start(state).await
    };
    let stopped = || mic_backend::stop_count() != stops;
    if stopped() {
        return None;
    }

    // If mic is already open and streaming, return current backend immediately
    if state.mic.acquisition_state().get_untracked() == MicAcquisitionState::Ready {
        if let Some(backend) = state.mic.backend().get_untracked() {
            let still_open = backend.is_open();
            if still_open {
                // The mic stays open between listening sessions, so a changed
                // Channels setting takes effect here. It is left alone while
                // the mic is in use.
                if backend.channel_mode_changed(state)
                    && !state.hearing_live_untracked()
                    && !state.recording_now_untracked()
                {
                    // "None" or another mic chosen meanwhile stops the open
                    // (`set_strategy` looks at this state).
                    state
                        .mic
                        .acquisition_state()
                        .set(MicAcquisitionState::Acquiring);
                    backend.close(state).await;
                    let opened = !stopped() && backend.open(state).await;
                    if stopped() {
                        if opened {
                            backend.close(state).await;
                        }
                        return None;
                    }
                    if !opened {
                        state.mic.acquisition_state().set(MicAcquisitionState::Idle);
                        return None;
                    }
                    state
                        .mic
                        .acquisition_state()
                        .set(MicAcquisitionState::Ready);
                }
                return Some(backend);
            }
            // Backend closed unexpectedly — fall through to re-acquire
            state.mic.acquisition_state().set(MicAcquisitionState::Idle);
        }
    }

    let strategy = if only_asks {
        MicStrategy::Ask
    } else {
        state.mic.strategy().get_untracked()
    };

    // Android: every backend needs the Microphone permission (the raw USB one
    // for its foreground service), and so does choosing a mic to record with.
    if strategy != MicStrategy::None && !ensure_record_permission(state).await {
        state.mic.acquisition_state().set(MicAcquisitionState::Idle);
        return None;
    }
    // Another mic, or none, was chosen in the Mic menu meanwhile.
    if stopped() || state.mic.strategy().get_untracked() != strategy {
        return None;
    }
    // The backends report a specific failure (e.g. the browser's "Microphone
    // permission denied") in the status message; keep it when there is one.
    state.status.message().set(None);

    match strategy {
        MicStrategy::None => {
            state.log_debug("info", "acquire_mic: strategy=None, mic disabled");
            None
        }
        MicStrategy::Browser => {
            state
                .mic
                .acquisition_state()
                .set(MicAcquisitionState::Acquiring);
            let opened = MicBackend::Browser.open(state).await;
            if stopped() {
                return None;
            }
            if opened {
                state.mic.backend().set(Some(MicBackend::Browser));
                state
                    .mic
                    .acquisition_state()
                    .set(MicAcquisitionState::Ready);
                let st = *state;
                wasm_bindgen_futures::spawn_local(async move {
                    maybe_prompt_notifications(&st).await;
                });
                Some(MicBackend::Browser)
            } else {
                state
                    .mic
                    .acquisition_state()
                    .set(MicAcquisitionState::Failed);
                state.mic.strategy().set(MicStrategy::Ask);
                state.mic.backend().set(None);
                state.mic.device_info().set(None);
                state.mic.selected_device().set(None);
                if state.status.message().get_untracked().is_none() {
                    state.status.message().set(Some(
                        "Browser mic failed. Please choose a microphone.".into(),
                    ));
                }
                None
            }
        }
        MicStrategy::Selected => {
            if let Some(backend) = state.mic.backend().get_untracked() {
                state
                    .mic
                    .acquisition_state()
                    .set(MicAcquisitionState::Acquiring);
                let opened = backend.open(state).await;
                if stopped() {
                    // Closed here too: the stop does not wait for this turn
                    // without a limit (`queue_turn`).
                    if opened {
                        backend.close(state).await;
                    }
                    return None;
                }
                if opened {
                    state
                        .mic
                        .acquisition_state()
                        .set(MicAcquisitionState::Ready);
                    let st = *state;
                    wasm_bindgen_futures::spawn_local(async move {
                        maybe_prompt_notifications(&st).await;
                    });
                    return Some(backend);
                } else {
                    state.mic.strategy().set(MicStrategy::Ask);
                    state.mic.backend().set(None);
                    state.mic.device_info().set(None);
                    state.mic.selected_device().set(None);
                    // The WebUSB mic's problem and its fix show in the chooser,
                    // where the mic can be connected again.
                    if state.mic.webusb_problem().get_untracked().is_some() {
                        state.mic.pending_action().set(Some(action));
                        state
                            .mic
                            .acquisition_state()
                            .set(MicAcquisitionState::AwaitingChoice);
                        state.mic.show_chooser().set(true);
                        return None;
                    }
                    state.mic.acquisition_state().set(MicAcquisitionState::Idle);
                    if state.status.message().get_untracked().is_none() {
                        state
                            .status
                            .message()
                            .set(Some("Microphone failed. Please choose again.".into()));
                    }
                    return None;
                }
            }
            // No backend remembered despite Selected — fall back to Ask
            state.mic.strategy().set(MicStrategy::Ask);
            state.mic.pending_action().set(Some(action));
            state
                .mic
                .acquisition_state()
                .set(MicAcquisitionState::AwaitingChoice);
            state.mic.show_chooser().set(true);
            None
        }
        MicStrategy::Ask => {
            state.mic.pending_action().set(Some(action));
            state
                .mic
                .acquisition_state()
                .set(MicAcquisitionState::AwaitingChoice);
            state.mic.show_chooser().set(true);
            None
        }
    }
}

// ── Unified flows (private) ─────────────────────────────────────────────

/// Start recording with the given backend (mic already open).
///
/// `press` ends with this, whether or not the recording has started: the next press of
/// Record then stops the recording, or starts one.
async fn do_start_recording(state: &AppState, backend: MicBackend, press: StartGate) {
    warn_if_te_for_live(state);
    let at_press = AtStop::now(*state);
    let stops = mic_backend::stop_count();

    // Fetch device model on first recording (cached for future use)
    if state.is_mobile_app() && state.recording_meta.device_model_enabled().get_untracked() {
        let _ = fetch_device_model(state).await;
    }

    // Acquire GPS location if enabled (one-shot, non-blocking).
    // Skip if connected to a home WiFi network (geofencing).
    let location = if state.recording_meta.gps_enabled().get_untracked() && state.is_mobile_app() {
        let wifi = if state
            .recording_meta
            .home_wifi_ssids()
            .with_untracked(|list| !list.is_empty())
        {
            get_wifi_ssid().await
        } else {
            None
        };
        // With approximate location only, the network name can't be read, so
        // the privacy zones can't be checked: leave the location out.
        let zones_unchecked = wifi.as_ref().is_some_and(|r| !r.precise_location);
        state.dialogs.precise_location_notice().set(zones_unchecked);
        let on_home_wifi = wifi.and_then(|r| r.ssid).is_some_and(|ssid| {
            state
                .recording_meta
                .home_wifi_ssids()
                .with_untracked(|list| list.contains(&ssid))
        });
        if zones_unchecked {
            log::info!(
                "Precise location is off, so privacy zones can't be checked: not saving location"
            );
            None
        } else if on_home_wifi {
            log::info!("On home WiFi — skipping location embedding");
            None
        } else {
            acquire_gps_location().await
        }
    } else {
        None
    };

    // Until this returns: a recording that is still being saved gets its file
    // in the list first, and a stop pressed meanwhile stops this recording.
    let turn = mic_backend::turn_to_start(state).await;
    if mic_backend::stop_count() != stops || press.is_over() {
        // Stopped or cancelled before it began.
        return;
    }
    if state.recording_now_untracked() {
        return;
    }
    if !backend.is_open() {
        // The browser's mics would record nothing, with no error.
        state.status.message().set(Some(
            "Recording didn't start: the microphone was closed. Press Record again.".into(),
        ));
        return;
    }
    // Set now, because the recording saved before this one has its own location.
    state.recording_meta.location().set(location);
    let has_listen_file = state.hearing_live_untracked() && state.live_entry_untracked().is_some();

    // Detect armed-doc reuse before any backend I/O so we can rename it to the
    // proper batcap_*.wav name BEFORE start_recording runs. The recovery
    // sidecar/.wav.part filename is built from the live entry
    // inside build_start_recording_args, so promoting after start_recording
    // would leave the recovery file with the armed "Live mic (HH:MM:SS)" name.
    let armed_idx = if !has_listen_file {
        // Fresh record (not converting an active listen): collapse stale empty
        // live placeholders and reuse the surviving one (armed doc or a stale
        // listen entry) instead of spawning a second recording file.
        let keep = state.live_index_untracked();
        prune_empty_live_placeholders(state, keep);
        state
            .live_index_untracked()
            .filter(|&idx| is_reusable_live_doc(state, idx))
    } else {
        None
    };
    // By its id: the entry moves in the list, or is closed, during the awaits
    // below.
    let armed_id = armed_idx.and_then(|idx| state.file_id_at(idx));
    if let Some(idx) = armed_idx {
        // Reset a stale listen entry's accumulated display state before turning
        // it into a recording (no-op for an already-armed doc).
        convert_listen_to_armed(state);
        promote_armed_to_recording(state, idx);
    }

    // A stopped recording's entry that still shows the live view keeps the
    // buffer until the recording has started. Nothing is added to the buffer
    // before `recording_on`, because no sound comes in until then.
    let clear_at_start = !has_listen_file && state.live_picture_kept();
    if !has_listen_file {
        // Fresh recording — clear buffer, tiles, and any stale pre-roll count
        if !clear_at_start {
            backend.clear_buffer();
        }
        crate::canvas::tile_cache::clear_all_caches();
        state.mic.preroll_samples().set(0);
        crate::live_state::set_hearing(state, false);
    } else {
        // Monitor→record: listening stays on during the await so the
        // processing loop doesn't exit (it stops when no sound comes in).
        // `live_state::recording_on` turns it off as the recording starts.
        crate::canvas::tile_cache::clear_all_caches();
        // Rename the listening file from its placeholder ("Live mic") to the
        // proper batcap_*.wav name BEFORE start_recording — the recovery
        // sidecar/.wav.part and the Android MediaStore entry are both built
        // from the live entry's current name. With the placeholder, the
        // MediaStore entry ends up `DISPLAY_NAME="Live mic"` against MIME
        // `audio/wav`, which Android either rejects or saves invisibly.
        let sr = state.mic.sample_rate().get_untracked();
        rename_listen_to_recording(state, sr);
    }

    match backend.start_recording(state).await {
        Ok(first_frame) => {
            if clear_at_start {
                backend.clear_buffer();
            }
            // Reset frequency display so the waterfall shows the full mic range.
            state.view.min_display_freq().set(None);
            state.view.max_display_freq().set(None);
            state.mic.samples_recorded().set(0);
            let origin = recording_origin(state, backend, has_listen_file, first_frame);
            // Recording on and listening off in one write: the loop goes on.
            // Play is off while recording (`off::start_playback`).
            crate::audio::playback::stop_any(state);
            // Unless Record was pressed again.
            let cancelled = !state.mic.starting_recording().get_untracked();
            let monitors = state.hearing_live_untracked() || monitor_starts(state);
            crate::live_state::recording_on(state, js_sys::Date::now(), origin);
            if cancelled && monitors {
                // Monitor then goes on, or starts, when the recording is saved.
                crate::live_state::set_hearing(state, true);
            }
            press.start.began();
            // Its entry changes with it, before any await: Stop can come during one.
            let sr = state.mic.sample_rate().get_untracked();

            let armed_now = armed_id.and_then(|id| state.file_idx_for_id(id));
            let file_idx = if has_listen_file {
                // Convert the existing listening file into a recording file.
                // Don't respawn the processing loop or recreate the waterfall —
                // the listen loop is already running on the same buffer and its
                // exit condition (`!recording && !listening`) is no longer true
                // because the recording is on.  Recreating the
                // waterfall would discard all accumulated columns and cause a
                // visible flash/glitch.
                convert_listen_to_recording(state, sr)
            } else if let Some(idx) = armed_now {
                // Armed doc was renamed before start_recording above; just
                // start the live processing loop on it.
                set_live_recording_zoom(state, sr);
                spawn_live_processing_loop(*state, idx, sr);
                spawn_smooth_scroll_animation(*state);
                Some(idx)
            } else {
                let idx = start_live_recording(state, sr);
                spawn_live_processing_loop(*state, idx, sr);
                spawn_smooth_scroll_animation(*state);
                Some(idx)
            };
            // Keep capturing if the app is backgrounded (Android foreground service).
            start_foreground_service(state, "recording").await;
            log::info!(
                "Recording started ({:?}, pre-roll={}, file_idx={:?})",
                backend,
                has_listen_file,
                file_idx
            );
            if cancelled {
                drop(turn);
                if mic_backend::stop_count() == stops && state.recording_now_untracked() {
                    do_stop_recording(state, backend, at_press).await;
                }
            }
        }
        Err(e) => {
            log::error!("start_recording failed: {}", e);
            state.status.message().set(Some(format!(
                "Failed to start recording: {}",
                crate::tauri_bridge::command_error_message(&e)
            )));
            // A shared-storage (Android MediaStore) entry + fd may have been
            // reserved before start failed; delete the orphaned pending row so
            // it doesn't linger as a 0-byte file. (The detached fd itself can
            // only be reclaimed by the OS — see SharedFdGuard for the native
            // stop-path leak fix.)
            if state.is_tauri {
                mic_backend::cancel_shared_entry(mic_backend::take_shared_uri(state)).await;
            }
            // If we were listening, clean up the orphaned listen file
            if has_listen_file {
                crate::live_state::set_hearing(state, false);
                cleanup_listen_file(state);
            }
            // If we promoted an armed doc to recording above, roll it back so
            // is_reusable_live_doc() recognizes it again on the next attempt.
            if let Some(idx) = armed_id.and_then(|id| state.file_idx_for_id(id)) {
                revert_recording_to_armed(state, idx);
            }
        }
    }
}

/// Where the recording that has just started has its first sample in the live
/// view's time. `first_frame`: the native mic's place of that sample among the
/// frames the page reads from it.
fn recording_origin(
    state: &AppState,
    backend: MicBackend,
    from_listening: bool,
    first_frame: Option<u64>,
) -> Origin {
    let rate = state.mic.sample_rate().get_untracked();
    let secs = |frames: f64| {
        if rate > 0 {
            frames / f64::from(rate)
        } else {
            0.0
        }
    };
    match backend {
        // The file starts with what the browser's buffer has now: the live loop
        // removes sound from it during a recording only once that sound is in a
        // piece of the recording (`long_recording`). A fresh recording starts a
        // new live view on an empty buffer.
        MicBackend::Browser | MicBackend::WebUsb if from_listening => {
            Origin::Secs(secs(mic_backend::live_ring_base() as f64))
        }
        MicBackend::Browser | MicBackend::WebUsb => Origin::Secs(0.0),
        MicBackend::Cpal | MicBackend::RawUsb => {
            let preroll = state.mic.preroll_samples().get_untracked() as u64;
            // Without the native side's count: the recording starts about where
            // the page's buffer ends, less the pre-roll.
            let estimate = if from_listening {
                let end = mic_backend::live_ring_base()
                    + mic_backend::with_live_samples(true, |s| s.len()) as u64;
                secs(end as f64 - preroll as f64)
            } else {
                0.0
            };
            match first_frame {
                Some(first) => Origin::NativeFrame {
                    first,
                    rate,
                    preroll,
                    estimate,
                },
                None => Origin::Secs(estimate),
            }
        }
    }
}

/// Convert a Tauri recording result into FinalizeParams. Pre-roll is now seeded
/// into the on-disk recording on the native side (from the listening ring), so
/// every Tauri recording — pre-roll or not — comes back as either a saved path
/// (streaming-to-disk / shared storage) or to-memory samples, and finalizes
/// through the same path. The pre-roll cue marker is placed in
/// `finalize_streamed_recording` from `mic_preroll_samples`.
fn tauri_result_to_params(rec: crate::audio::mic_backend::TauriRecordingResult) -> FinalizeParams {
    FinalizeParams {
        samples: rec.samples,
        interleaved: rec.interleaved,
        sample_rate: rec.sample_rate,
        bits_per_sample: rec.bits_per_sample,
        is_float: rec.is_float,
        saved_path: rec.saved_path,
        file_size: rec.file_size_bytes,
        to_be_recovered: rec.to_be_recovered,
        native: rec
            .mic
            .map(|mic| crate::audio::live_recording::NativeRecordingMeta {
                mic,
                preroll_frames: rec.preroll_frames,
                lost: rec.lost,
            }),
        web: None,
        copy: None,
    }
}

/// Stop `backend`'s recording and put it in its own entry in the file list,
/// whatever live entry there is by then. The caller holds a [`mic_backend::Turn`].
/// `backend`: `None` when its mic is no longer open. `stopping`: from
/// [`recording_off`].
async fn stop_and_save(state: &AppState, backend: Option<MicBackend>, stopping: Stopping) {
    let _save = mic_backend::begin_save(state);
    let result = match (backend, stopping.web) {
        (Some(backend), web) => backend.stop_recording(state, web).await,
        (None, Some(web)) => web.finish(state).await,
        (None, None) => StopResult::Empty,
    };
    handle_stop_result(result, stopping.stopped, state);
}

/// Counts a recording in [`AppState::saves_running`] until it is dropped.
struct Stopping {
    _stop: crate::live_state::StopMark,
    /// What the save needs of the app's state. Monitor can start in a new entry before
    /// the save has its turn.
    stopped: StoppedRecording,
    /// The sound of a browser or WebUSB recording.
    web: Option<mic_backend::StoppedWebSound>,
}

/// Keeps a press of Monitor or Record in `MicState::starts_under_way` until it is
/// dropped. Its button shows that it starts until [`StartUnderWay::began`].
struct StartUnderWay {
    state: AppState,
    number: u32,
}

impl StartUnderWay {
    fn new(state: &AppState, action: MicPendingAction) -> Self {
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
    fn began(&self) {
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
fn hide_starts(state: &AppState, which: impl Fn(&StartOf) -> bool) {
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

/// Turns the recording off in the app's state, and counts it as being saved.
fn recording_off(state: &AppState, at_stop: AtStop) -> Stopping {
    let start = state.recording_started_ms_untracked();
    let length = start.map(|start| ((js_sys::Date::now() - start) / 1000.0).max(0.0));
    // Read before anything can clear the live buffer.
    let origin = state.recording_origin_untracked().and_then(|origin| {
        origin.secs(
            mic_backend::native_buffer_start(),
            mic_backend::live_buffer_end_secs(state),
        )
    });
    let gen = state.mic.processing_gen().get_untracked();
    let times = origin
        .zip(state.live_entry_untracked())
        .map(|(origin, entry)| crate::live_times::StoppedTimes::new(entry, gen, origin));
    let marks = crate::live_state::start_save(state, length);
    // Before the browser's live buffer is emptied.
    crate::audio::live_recording::give_received_sound(state);
    let web = mic_backend::stopped_web_sound(state);
    crate::live_state::recording_off(state);
    state.mic.samples_recorded().set(0);
    Stopping {
        _stop: marks.stop,
        stopped: StoppedRecording::take(state, at_stop, marks.being_saved, marks.live_view, times),
        web,
    }
}

/// Dispatch a StopResult into finalize_recording or cleanup.
fn handle_stop_result(result: StopResult, stopped: StoppedRecording, state: &AppState) {
    let bits_per_sample = state.mic.bits_per_sample().get_untracked();
    let is_float = state.mic.is_float().get_untracked();
    match result {
        StopResult::Samples {
            samples,
            interleaved,
            copy,
            sample_rate,
            meta,
        } => {
            finalize_recording(
                FinalizeParams {
                    samples,
                    interleaved,
                    sample_rate,
                    bits_per_sample,
                    is_float,
                    saved_path: String::new(),
                    file_size: None,
                    to_be_recovered: false,
                    native: None,
                    web: Some(meta),
                    copy,
                },
                stopped,
                *state,
            );
        }
        StopResult::Long(sound, meta) => finalize_long_recording(sound, meta, stopped, *state),
        StopResult::TauriResult(mut rec) => match rec.fetch_error.take() {
            None => finalize_recording(tauri_result_to_params(rec), stopped, *state),
            Some(error) => {
                log::error!("The recording's samples could not be fetched: {error}");
                let native = NativeSound {
                    duration_secs: rec.duration_secs,
                    stereo: rec.channels == 2,
                    error,
                };
                finalize_received_sound(native, tauri_result_to_params(rec), stopped, *state);
            }
        },
        StopResult::Empty => {
            log::warn!("No samples recorded");
            cleanup_failed_recording(state, stopped);
        }
        StopResult::Error(e) => {
            log::error!("stop_recording failed: {}", e);
            say_recording_failed(state, &e);
            cleanup_failed_recording(state, stopped);
        }
    }
}

/// Stop recording and finalize.
async fn do_stop_recording(state: &AppState, backend: MicBackend, at_stop: AtStop) {
    let stops = mic_backend::stop_count();
    let was_listening = state.hearing_live_untracked();
    let stopping = recording_off(state, at_stop);

    // Until this returns: Monitor or Record pressed while the recording is saved
    // waits, so that the recording goes to its own file in the list.
    let _turn = mic_backend::queue_turn(state).await;
    stop_and_save(state, Some(backend), stopping).await;

    if mic_backend::stop_count() != stops {
        // `stopped` closes the mic.
        return;
    }
    if was_listening && state.hearing_live_untracked() {
        // Monitor overlay was active during the recording. finalize_recording
        // cleared the live entry, which causes the processing loop to exit
        // and leaves listening "on" but with no live file or waterfall. Kick
        // off a fresh listen session to restore the live visualization.
        // (do_start_listening re-issues the foreground service as "listening".)
        do_start_listening(state, backend).await;
    } else {
        // In the browser, Monitor or Record may have started meanwhile.
        let in_use = state.sound_in_untracked() || state.mic.starting_recording().get_untracked();
        if !in_use {
            backend.close(state).await;
            stop_foreground_service(state).await;
        }
    }
}

/// Start listening with the given backend (mic already open).
async fn do_start_listening(state: &AppState, backend: MicBackend) {
    warn_if_te_for_live(state);
    // Reset frequency display so the waterfall shows the full mic range
    // (not a zoomed range from a previously-open high-SR file).
    state.view.min_display_freq().set(None);
    state.view.max_display_freq().set(None);
    // Clear buffer and DSP state BEFORE enabling listening to prevent stale
    // audio from a previous listen session leaking into the new one. Also stop
    // any still-scheduled playback and reset the schedule cursor so a backlog
    // from a previous (possibly backgrounded) session can't carry over.
    // A stopped recording's entry that still shows the live view keeps its
    // buffer until the new session takes the view, after the await below.
    let kept = state.live_picture_kept();
    if !kept {
        backend.clear_buffer();
    }
    backend.clear_dsp_state();
    crate::audio::mic_backend::stop_het_playback();
    // Set the frontend signal early so the chunk handler accepts data
    // as soon as the native side starts streaming.
    listening_on(state);
    backend.set_listening(state, true).await;
    if kept {
        backend.clear_buffer();
    }
    let sr = state.mic.sample_rate().get_untracked();
    // Clear tile caches so previous file's spectrogram doesn't flash
    crate::canvas::tile_cache::clear_all_caches();

    // Collapse any stale, empty live-mic placeholders so the file list never
    // accumulates more than one. Keep the current live entry (if any) as the
    // reuse candidate; a pruned live entry stops being live.
    let keep = state.live_index_untracked();
    prune_empty_live_placeholders(state, keep);
    // Reuse the existing live placeholder — an armed doc OR a stale listen
    // entry that wasn't cleanly converted — if one is present; otherwise
    // create a new transient listening file. The reuse path lets the user
    // pre-configure HFR settings before pressing Monitor, without spawning a
    // second file.
    let reuse = state
        .live_index_untracked()
        .filter(|&idx| is_reusable_live_doc(state, idx));
    let file_idx = if let Some(idx) = reuse {
        // If it's a stale listen entry, reset its accumulated display state
        // (spectrogram/overview/duration) to a clean armed shape first — a
        // no-op for an already-armed doc.
        convert_listen_to_armed(state);
        promote_armed_to_listening(state, idx);
        idx
    } else {
        start_live_listening(state, sr)
    };

    spawn_live_processing_loop(*state, file_idx, sr);
    spawn_smooth_scroll_animation(*state);
    // Keep monitoring alive if the app is backgrounded (Android foreground service).
    start_foreground_service(state, "listening").await;
}

/// Stop listening. Leaves the live file in place as an empty "armed" doc
/// (mic stays open) so the user can adjust HFR / band and press Monitor or
/// Record again without re-acquiring the mic or creating a new entry.
async fn do_stop_listening(state: &AppState, backend: MicBackend) {
    crate::live_state::set_hearing(state, false);
    // Stop scheduled playback immediately so Stop is instant (no backlog tail).
    crate::audio::mic_backend::stop_het_playback();
    // A stopped recording's entry can still show the picture.
    let kept = state.live_picture_kept();
    if !kept {
        crate::canvas::live_waterfall::clear();
    }
    convert_listen_to_armed(state);
    if !kept {
        backend.clear_buffer();
    }
    backend.set_listening(state, false).await;
    stop_foreground_service(state).await;
    // Intentionally not calling backend.maybe_close — keep the mic warm
    // for the armed doc.
}

// ── Public API ──────────────────────────────────────────────────────────

/// Turn live listening on in the app's state: the one place that turns live
/// sound heard on (`live_state::set_hearing`). One sound at a time: a recording or timeline that
/// is playing stops first, and Play is off while listening
/// (`off::start_playback`). The backend's own switch
/// (`MicBackend::set_listening`) stays with the caller.
pub(crate) fn listening_on(state: &AppState) {
    crate::audio::playback::stop_any(state);
    crate::live_state::set_hearing(state, true);
}

thread_local! {
    /// How often the user cancelled all starts: Monitor, Record and "New live recording".
    static STARTS_CANCELLED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// How often the user cancelled the start of a recording, but not Monitor.
    static RECORD_STARTS_CANCELLED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// How often the user turned Monitor off.
    static MONITOR_TURNED_OFF: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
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

/// Whether the Stop button stops live sound or cancels a start ([`stop_live`]). While a
/// recording plays or is paused, it stops that first.
pub(crate) fn stop_is_for_mic(state: &AppState) -> bool {
    let held = state.playback.held();
    let plays = state.playback.is_playing().get()
        || held.with(|held| held.as_ref().is_some_and(|held| held.paused));
    state.sound_in() || (start_under_way(state) && !plays)
}

/// Whether Space does what the Stop button does ([`stop_live`]). During a start, Space
/// plays or pauses the open recording, unless the recording is the one that the mic is for.
pub(crate) fn space_is_for_mic(state: &AppState) -> bool {
    let live = state.live_entry();
    let mic_is_open = (live.is_some() && live == state.current_file_id_tracked())
        || state.live_view_shown_tracked();
    state.sound_in()
        || (stop_is_for_mic(state) && (mic_is_open || crate::off::start_playback(*state).is_some()))
}

/// Stops the recording, or else the listening. A recording or listening that has not
/// started yet is cancelled. Never starts anything.
pub async fn stop_live(state: &AppState) {
    if state.recording_now_untracked() {
        toggle_record(state).await;
    } else if state.mic.starting_recording().get_untracked() {
        cancel_record_start(state);
    } else if state.sound_in_untracked() {
        toggle_listen(state).await;
    } else if untrack(|| start_under_way(state)) {
        cancel_starts_and_stop(state);
    }
}

/// Whether [`cancel_starts_and_stop`] has anything to do.
pub(crate) fn mic_in_use_or_starting(state: &AppState) -> bool {
    untrack(|| state.sound_in() || start_under_way(state))
}

/// Escape: [`stop_all`], and what waits to start doesn't.
pub fn cancel_starts_and_stop(state: &AppState) {
    STARTS_CANCELLED.set(STARTS_CANCELLED.get().wrapping_add(1));
    stop_all(state);
}

/// The recording that Record was pressed for does not start. Monitor stays on, or goes on
/// opening the mic. When the mic has been told to record already, [`do_start_recording`]
/// ends the recording as soon as it has begun.
pub(crate) fn cancel_record_start(state: &AppState) {
    if !state.mic.starting_recording().get_untracked() {
        return;
    }
    let monitor_starts = monitor_starts(state);
    if !monitor_starts && !state.hearing_live_untracked() {
        return cancel_starts_and_stop(state);
    }
    RECORD_STARTS_CANCELLED.set(RECORD_STARTS_CANCELLED.get().wrapping_add(1));
    state.mic.starting_recording().set(false);
    hide_starts(state, |start| start.action == MicPendingAction::Record);
    if !monitor_starts {
        state.mic.start_after_save().set(false);
    }
}

/// Monitor was pressed, and live sound is not heard yet.
fn monitor_starts(state: &AppState) -> bool {
    state.mic.starts_under_way().with_untracked(|all| {
        all.iter()
            .any(|start| start.shown && start.action == MicPendingAction::Listen)
    })
}

/// How often a start of `action` was cancelled.
fn times_cancelled(action: MicPendingAction) -> u32 {
    let all = STARTS_CANCELLED.get();
    match action {
        MicPendingAction::Record => all.wrapping_add(RECORD_STARTS_CANCELLED.get()),
        MicPendingAction::Listen | MicPendingAction::Arm => all,
    }
}

/// Toggle live HET listening on/off.
pub async fn toggle_listen(state: &AppState) {
    // If a recording is in progress, treat listen as a pure overlay: flip
    // the monitor + reset HET DSP state, but leave the recording buffer,
    // live file, and processing loop untouched. Otherwise calling
    // do_start_listening / do_stop_listening here would clear_buffer() (wiping
    // in-progress recording samples) and replace the live entry with a new
    // "Live mic" entry — corrupting the file list.
    let hearing = state.hearing_live_untracked();
    if hearing {
        MONITOR_TURNED_OFF.set(MONITOR_TURNED_OFF.get().wrapping_add(1));
    }
    if state.recording_now_untracked() {
        listen_to_recording(state, !hearing).await;
        return;
    }

    // If already listening, stop
    if state.hearing_live_untracked() {
        state.log_debug("info", "toggle_listen: stopping");
        if let Some(backend) = resolve_active_backend(state) {
            do_stop_listening(state, backend).await;
        } else {
            // Fallback: just clear signals
            crate::live_state::set_hearing(state, false);
            crate::canvas::live_waterfall::clear();
            cleanup_listen_file(state);
        }
        return;
    }

    listen(state, StartUnderWay::new(state, MicPendingAction::Listen)).await;
}

/// Turns Monitor on or off during a recording. See [`toggle_listen`].
async fn listen_to_recording(state: &AppState, on: bool) {
    let Some(backend) = resolve_active_backend(state) else {
        return;
    };
    state.log_debug(
        "info",
        format!(
            "toggle_listen: recording active, {} HET overlay only",
            if on { "enabling" } else { "disabling" },
        ),
    );
    if on {
        // Reset HET state so we don't hear stale audio from a prior session
        backend.clear_dsp_state();
        listening_on(state);
    } else {
        // Stop the listen overlay's scheduled playback immediately.
        crate::audio::mic_backend::stop_het_playback();
        crate::live_state::set_hearing(state, false);
    }
    backend.set_listening(state, on).await;
}

/// Opens the mic and starts listening, for the press `start`.
async fn listen(state: &AppState, start: StartUnderWay) {
    let turned_off = MONITOR_TURNED_OFF.get();
    let mut tries = 0;
    let (backend, _turn) = loop {
        let Some(backend) = acquire_mic(state, MicPendingAction::Listen).await else {
            state.log_debug(
                "info",
                "toggle_listen: acquire_mic returned None (chooser shown or failed)",
            );
            return;
        };
        // Until this returns: a recording started at the same time waits until the
        // listening has its entry in the file list, which then becomes the recording's.
        let stops = mic_backend::stop_count();
        let turn = mic_backend::turn_to_start(state).await;
        if mic_backend::stop_count() != stops || MONITOR_TURNED_OFF.get() != turned_off {
            return;
        }
        tries += 1;
        if backend.is_open() || tries == 2 {
            break (backend, turn);
        }
        // A recording that ended meanwhile has closed the mic.
    };
    if state.recording_now_untracked() {
        // Record was pressed too, and was first.
        start.began();
        if !state.hearing_live_untracked() {
            listen_to_recording(state, true).await;
        }
        return;
    }
    // A second press while the mic opened has started it.
    if state.sound_in_untracked() {
        return;
    }

    state.log_debug(
        "info",
        format!("toggle_listen: backend={:?}, starting listen", backend),
    );
    // Listening is on at the call.
    start.began();
    do_start_listening(state, backend).await;
}

/// Runs the action that waited for the choice of a mic, after `first`. Its button shows
/// that it starts from now on, also during `first`.
pub(crate) async fn after_choice(
    state: &AppState,
    action: MicPendingAction,
    first: impl std::future::Future<Output = ()>,
) {
    let times = times_cancelled(action);
    let is_cancelled = move || times_cancelled(action) != times;
    match action {
        MicPendingAction::Listen => {
            let waits = StartUnderWay::new(state, action);
            first.await;
            if is_cancelled() {
                return;
            }
            // A new one, because a stop has hidden `waits`: the choice of another mic
            // during `first`, which is then the one that is opened.
            let start = StartUnderWay::new(state, action);
            drop(waits);
            listen(state, start).await;
        }
        MicPendingAction::Record => {
            let Some(mut press) = StartGate::engage(state) else {
                return first.await;
            };
            first.await;
            if is_cancelled() {
                return;
            }
            if press.is_over() {
                let Some(again) = StartGate::engage(state) else {
                    return;
                };
                press = again;
            }
            record(state, press).await;
        }
        MicPendingAction::Arm => {
            let press = NewLive::begin(state);
            first.await;
            if let Some(press) = press.filter(|_| !is_cancelled()) {
                arm_live_doc(state, press).await;
            }
        }
    }
}

/// Reset the DSP state on whichever mic backend is currently active. Use this
/// when a live-audio parameter change (mode switch, filter knob) would
/// otherwise leak stale buffer contents into the new mode (PS overlap
/// buffers, HET filter delay lines, IIR warmup tail).
pub fn clear_live_dsp_state(state: &AppState) {
    if let Some(backend) = resolve_active_backend(state) {
        backend.clear_dsp_state();
    }
}

/// Show a one-shot toast if the user starts live audio while PlaybackMode is
/// TimeExpansion. TE relies on AudioContext sample-rate tricks that can't work
/// for an unbounded live stream — `process_live_audio` falls through to
/// passthrough, but the user should know it's doing nothing.
fn warn_if_te_for_live(state: &AppState) {
    if state.playback.mode().get_untracked() == crate::state::PlaybackMode::TimeExpansion {
        state.show_info_toast(
            "Time expansion applies to recordings only. Live audio plays at its own speed.",
        );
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

/// Opens the live file that has no sound yet, if there is one, ready for Monitor or
/// Record. False when there is none.
fn open_empty_live_doc(state: &AppState) -> bool {
    let Some(idx) = state
        .live_index_untracked()
        .filter(|&idx| is_reusable_live_doc(state, idx))
    else {
        return false;
    };
    convert_listen_to_armed(state); // no-op unless it's a stale listen entry
    crate::audio::live_recording::open_entry(state, idx);
    true
}

/// Open the mic and create an empty live document — but don't start listening
/// or recording. Lets the user adjust HFR mode/range/bandpass first, then
/// press Monitor or Record on the armed doc. If a non-empty live doc already
/// exists, this is a no-op (we don't want to discard in-progress audio).
///
/// Triggered from the file panel's "New live recording" button, with its `press`.
pub async fn arm_live_doc(state: &AppState, _press: NewLive) {
    // If we already have a live doc that's currently streaming, refuse — don't
    // step on an in-progress listen or recording session.
    if state.sound_in_untracked() {
        state.show_error_toast("Already listening or recording.");
        return;
    }

    // Collapse stale empty live placeholders; keep the current one (if any)
    // as the reuse candidate.
    let keep = state.live_index_untracked();
    prune_empty_live_placeholders(state, keep);
    // If a reusable live placeholder already exists, reset it to the idle
    // "armed" shape (a stale listen entry gets cleared) and navigate to it
    // instead of making a second one — pressing +New repeatedly is idempotent.
    if open_empty_live_doc(state) {
        return;
    }

    let mic_backend = match acquire_mic(state, MicPendingAction::Arm).await {
        Some(b) => b,
        None => {
            state.log_debug("info", "arm_live_doc: acquire_mic returned None");
            return;
        }
    };
    // Monitor or Record, pressed while the mic opened, has a live file of its own.
    if state.sound_in_untracked() || state.mic.starting_recording().get_untracked() {
        return;
    }
    // An earlier press that took longer than `NEW_LIVE_LIMIT_MS` has made the file.
    if open_empty_live_doc(state) {
        return;
    }
    let backend = mic_backend;
    state.log_debug(
        "info",
        format!("arm_live_doc: mic acquired ({:?})", backend),
    );

    // Reset DSP state and tile caches so the empty doc starts clean. A stopped
    // recording's entry that still shows the live view keeps the buffer: the
    // next Monitor or Record clears it.
    if !state.live_picture_kept() {
        backend.clear_buffer();
    }
    backend.clear_dsp_state();
    crate::canvas::tile_cache::clear_all_caches();

    // The mic's own rate, so the file shows the rate a recording will have
    // (a 44.1 kHz mic used to show 48 kHz here). 48 kHz only while the rate
    // is not known yet.
    let sr = match state.mic.sample_rate().get_untracked() {
        0 => 48_000,
        rate => rate,
    };
    let _ = start_live_armed(state, sr);
}

/// A press of Record, from the press until the recording has started or won't.
///
/// Meanwhile `starting_recording` is set, and a second press does nothing (see
/// [`toggle_record`]). Dropping this clears it, on every way out of a start.
struct StartGate {
    start: StartUnderWay,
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
    fn engage(state: &AppState) -> Option<Self> {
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
    fn is_over(&self) -> bool {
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

/// Toggle recording on/off. When stopping, finalizes the recording.
pub async fn toggle_record(state: &AppState) {
    // If already recording, stop
    if state.recording_now_untracked() {
        state.log_debug("info", "toggle_record: stopping");
        if let Some(backend) = resolve_active_backend(state) {
            do_stop_recording(state, backend, AtStop::now(*state)).await;
        }
        return;
    }

    // Debounce: ignore the second tap of a rapid double-press. Without this
    // guard, a user impatient with the "invisible" acquire_mic / IPC phase
    // could fire two parallel start flows — each calling
    // `mic_start_recording` and `try_create_shared_fd`, leaving Android with
    // two MediaStore entries (one stuck IS_PENDING=1 → `.pending`, the other
    // saved as "…(1).wav").
    let Some(press) = StartGate::engage(state) else {
        state.log_debug("info", "toggle_record: ignored — start already in flight");
        state.show_info_toast("Recording is starting\u{2026}");
        return;
    };
    record(state, press).await;
}

/// Opens the mic, unless it is open, and starts a recording.
async fn record(state: &AppState, press: StartGate) {
    if state.recording_now_untracked() {
        return;
    }
    // If already listening, the mic is ready.
    if state.hearing_live_untracked() {
        if let Some(backend) = resolve_active_backend(state) {
            state.log_debug(
                "info",
                format!(
                    "toggle_record: already listening, starting immediate with {:?}",
                    backend
                ),
            );
            // A long press that was stopped before it began can leave its length.
            state.mic.preroll_samples().set(0);
            do_start_recording(state, backend, press).await;
            return;
        }
    }

    // Acquire mic (unified flow)
    let Some(backend) = acquire_mic(state, MicPendingAction::Record).await else {
        state.log_debug(
            "info",
            "toggle_record: acquire_mic returned None (chooser shown or failed)",
        );
        return;
    };
    state.log_debug("info", format!("toggle_record: starting with {backend:?}"));
    // As above. After the wait for the mic, because an earlier recording's save reads it.
    state.mic.preroll_samples().set(0);
    do_start_recording(state, backend, press).await;
}

/// Record menu, "Monitor only" during a recording: ends the recording and goes on
/// listening. `at_stop`: the menu's choice before "Monitor only".
pub(crate) async fn stop_recording_and_listen(state: &AppState, at_stop: AtStop) {
    // Listening goes on by itself then, unless the user turns it off during the save.
    if state.hearing_live_untracked() {
        if let Some(backend) = resolve_active_backend(state) {
            do_stop_recording(state, backend, at_stop).await;
        }
        return;
    }
    let start = StartUnderWay::new(state, MicPendingAction::Listen);
    let stops = mic_backend::stop_count();
    if state.recording_now_untracked() {
        if let Some(backend) = resolve_active_backend(state) {
            do_stop_recording(state, backend, at_stop).await;
        }
    }
    // The mic can have been stopped while the recording was saved.
    if !state.hearing_live_untracked() && mic_backend::stop_count() == stops {
        listen(state, start).await;
    }
}

/// Toggle recording via long-press while listening. (In "Monitor only" the
/// Record button is off, `off::record`, so it takes no long press.)
/// Captures the current listen buffer as pre-roll and records the buffer length
/// so a WAV cue marker can be written at finalization time.
pub async fn toggle_record_with_preroll(state: &AppState) {
    // If already recording, just stop (same as toggle_record)
    if state.recording_now_untracked() {
        if let Some(backend) = resolve_active_backend(state) {
            do_stop_recording(state, backend, AtStop::now(*state)).await;
        }
        return;
    }

    // Must be listening to have a pre-roll buffer
    if !state.hearing_live_untracked() {
        toggle_record(state).await;
        return;
    }

    // Debounce against rapid double-press (see `toggle_record` for why).
    let Some(press) = StartGate::engage(state) else {
        state.log_debug(
            "info",
            "toggle_record_with_preroll: ignored — start already in flight",
        );
        return;
    };

    // Capture the current listen buffer length as pre-roll.
    // Compensate for audio accumulated during the hold gesture: the user's intent
    // is to capture the buffer state from when they *started* pressing, not when
    // the 400ms timeout fired.
    let raw_preroll = crate::audio::mic_backend::with_live_samples(state.is_tauri, |s| s.len());
    let gesture_start = state.mic.gesture_start_ms().get_untracked();
    state.mic.gesture_start_ms().set(None); // consume
    let sample_rate = state.mic.sample_rate().get_untracked();
    let preroll = if let Some(start_ms) = gesture_start {
        let gesture_ms = (js_sys::Date::now() - start_ms).max(0.0);
        let gesture_samples = ((gesture_ms / 1000.0) * sample_rate as f64).round() as usize;
        raw_preroll.saturating_sub(gesture_samples)
    } else {
        raw_preroll
    };
    // The listen buffer keeps ~2 s of headroom beyond the user-requested
    // duration (see trim logic in live_recording) specifically so that
    // gesture-time compensation above doesn't eat into what the user asked
    // for. Clamp back down to the requested duration here so long presses
    // don't produce *more* pre-roll than the setting promises.
    let requested_secs = state.mic.preroll_buffer_secs().get_untracked().max(2) as usize;
    let requested_samples = requested_secs.saturating_mul(sample_rate as usize);
    let preroll = preroll.min(requested_samples);
    state.mic.preroll_samples().set(preroll);

    if let Some(backend) = resolve_active_backend(state) {
        log::info!(
            "Long-press record: capturing {} pre-roll samples (raw={}, gesture compensated)",
            preroll,
            raw_preroll
        );
        do_start_recording(state, backend, press).await;
    }
}

/// Stop both listening and recording, close mic.
pub fn stop_all(state: &AppState) {
    wasm_bindgen_futures::spawn_local(stopped(state));
}

/// [`stop_all`] as a future, which ends when the recording has stopped and the
/// mic is closed; a task of its own then finishes the recording's file. The live
/// sound stops at the call. Whichever mic is open is closed, also when another
/// one has been chosen since.
pub fn stopped(state: &AppState) -> impl std::future::Future<Output = ()> + 'static {
    // Defensive: clear the start-debounce gate in case this is called
    // mid-acquisition (e.g. tab close, app teardown, error recovery).
    state.mic.starting_recording().set(false);
    state.mic.opening_live_file().set(false);
    hide_starts(state, |_| true);

    // Silence any scheduled live playback synchronously so Stop is instant,
    // independent of the async close that follows.
    mic_backend::stop_het_playback();

    // Off at the call: Monitor or Record pressed while a recording is saved opens
    // the mic again, and does not use the one that is about to close.
    let was_listening = state.hearing_live_untracked();
    crate::live_state::set_hearing(state, false);

    mic_backend::note_stop();
    // Monitor or Record pressed before this no longer starts.
    state.mic.start_after_save().set(false);
    let turn = mic_backend::queue_turn(state);
    let state = *state;
    async move {
        let _turn = turn.await;
        let open = MicBackend::open_now();
        let was_recording = state.recording_now_untracked();
        if was_recording {
            let at_stop = AtStop::now(state);
            let stopping = recording_off(&state, at_stop);
            stop_and_save(&state, open, stopping).await;
        }
        if was_listening || state.hearing_live_untracked() {
            crate::live_state::set_hearing(&state, false);
            cleanup_listen_file(&state);
        }
        // A stopped recording's entry can still show the picture.
        if !state.live_picture_kept() {
            crate::canvas::live_waterfall::clear();
        }
        if let Some(b) = open {
            b.close(&state).await;
        }
        stop_foreground_service(&state).await;
        state.mic.acquisition_state().set(MicAcquisitionState::Idle);
    }
}

/// A mic is open, or waits for a permission or for its device to open.
pub(crate) fn open_or_opening(state: &AppState) -> bool {
    MicBackend::open_now().is_some()
        || state.mic.acquisition_state().get_untracked() == MicAcquisitionState::Acquiring
}

/// Mic menu: "Ask" (choose the mic at the next Monitor or Record), "Browser" or
/// "None". As choosing another mic does, it stops a live mic, and a recording is
/// kept. The mic chosen before is forgotten.
pub async fn set_strategy(state: &AppState, strategy: MicStrategy) {
    if state.mic.strategy().get_untracked() == strategy {
        return;
    }
    let closing = open_or_opening(state).then(|| stopped(state));
    // Cleared before the wait: Monitor or Record pressed meanwhile follows the
    // new choice.
    state.mic.strategy().set(strategy);
    state.mic.backend().set(None);
    state.mic.device_info().set(None);
    state.mic.selected_device().set(None);
    // The default device's rates replace the chosen one's.
    state.mic.hardware_rates().set(Vec::new());
    if let Some(closing) = closing {
        closing.await;
    }
    if strategy != MicStrategy::None && state.mic.backend().get_untracked().is_none() {
        query_mic_info(state).await;
    }
}

// Re-export from split modules
pub(crate) use crate::audio::live_recording::{
    cleanup_failed_recording, cleanup_listen_file, convert_listen_to_armed,
    convert_listen_to_recording, finalize_long_recording, finalize_received_sound,
    finalize_recording, is_reusable_live_doc,
    promote_armed_to_listening, promote_armed_to_recording, prune_empty_live_placeholders,
    rename_listen_to_recording, revert_recording_to_armed, say_recording_failed,
    set_live_recording_zoom, spawn_live_processing_loop, spawn_smooth_scroll_animation,
    start_live_armed, start_live_listening, start_live_recording, NativeSound, StoppedRecording,
};
