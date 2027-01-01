//! What the app knows about a mic without opening it: its name, rates and channels.

use crate::audio::mic_backend;
use crate::state::store_fields::*;
use crate::state::{AppState, MicBackend};
use crate::tauri_bridge::{tauri_invoke_typed_args, tauri_invoke_typed_no_args};
use leptos::prelude::*;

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
