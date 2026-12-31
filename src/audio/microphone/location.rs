//! What a recording says about the phone and the place it was made at: the phone's model,
//! and its location, unless the phone is in a privacy zone (a Wi-Fi of the user's home).

use crate::state::store_fields::*;
use crate::state::{AppState, GpsLocation};
use crate::tauri_bridge::tauri_invoke_typed_no_args;
use leptos::prelude::*;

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

/// The place for the recording that starts, when the app may save one. Asks for the phone's
/// model too, which is kept for all recordings.
pub(super) async fn device_and_place(state: &AppState) -> Option<GpsLocation> {
    // Fetch device model on first recording (cached for future use)
    if state.is_mobile_app() && state.recording_meta.device_model_enabled().get_untracked() {
        let _ = fetch_device_model(state).await;
    }

    // Acquire GPS location if enabled (one-shot, non-blocking).
    // Skip if connected to a home WiFi network (geofencing).
    if state.recording_meta.gps_enabled().get_untracked() && state.is_mobile_app() {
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
    }
}
