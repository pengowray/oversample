//! The raw USB mic of the Android app: choosing the device, opening and closing it.

use super::channels::{channel_fallback_message, usb_alts, usb_plan_for, usb_stream_channels};
use super::live_output::setup_het_context;
use super::native::{
    cleanup_native_state, start_audio_pull_loop, NativeMode, NATIVE_CHANNELS, NATIVE_MIC_OPEN,
};
use super::turns::{stop_count, UsbQuestion};
use super::usb_info::query_usb_device_info;
use super::MIC_IS_MONO_MESSAGE;
use crate::state::store_fields::*;
use crate::state::{AppState, ChannelMode};
use crate::tauri_bridge::{
    tauri_invoke_args, tauri_invoke_no_args, tauri_invoke_typed_args, tauri_invoke_typed_no_args,
};
use leptos::prelude::*;
use oversample_core::audio::channel_labels::device_channel_labels;
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

thread_local! {
    /// The `usb-stream-error` subscription while a USB stream is open.
    /// `close_usb` drops it, which unsubscribes.
    static USB_ERROR_LISTENER: RefCell<Option<crate::tauri_bridge::TauriListener>> = const { RefCell::new(None) };
}

/// The USB mic chosen in the mic list, among the USB `devices` that are connected:
/// `selected_device` has the path that Android gave it, which is another one each time
/// that it is connected. The first USB mic when none was chosen.
pub(crate) fn chosen_usb_mic(
    state: &AppState,
    devices: Vec<oversample_ipc::plugins::UsbDeviceEntry>,
) -> Option<oversample_ipc::plugins::UsbDeviceEntry> {
    let chosen = state.mic.selected_device().get_untracked();
    devices
        .into_iter()
        .find(|d| d.is_audio_device && chosen.as_ref().is_none_or(|path| *path == d.device_name))
}

pub(super) async fn open_usb(state: &AppState) -> bool {
    if NATIVE_MIC_OPEN.with(|o| *o.borrow() == Some(NativeMode::Usb)) {
        return true;
    }

    // Step 1: list USB devices via the Kotlin plugin and find the chosen one.
    let list = match tauri_invoke_typed_no_args::<oversample_ipc::plugins::UsbDeviceListResult>(
        "plugin:usb-audio|listUsbDevices",
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            log::warn!("USB device listing failed: {}", e);
            state.status.message().set(Some(format!("USB: {}", e)));
            return false;
        }
    };
    let Some(audio_dev) = chosen_usb_mic(state, list.devices) else {
        state
            .status
            .message()
            .set(Some("USB mic not found. Connect it again, or choose another mic.".into()));
        return false;
    };
    let device_name = audio_dev.device_name.clone();
    // `manufacturerName` is emitted by listUsbDevices (NOT by openUsbDevice), so
    // capture it here; the Kotlin "Unknown" placeholder counts as absent.
    let manufacturer_name = (!audio_dev.manufacturer_name.is_empty()
        && audio_dev.manufacturer_name != "Unknown")
        .then_some(audio_dev.manufacturer_name.clone());

    // Step 2: request permission if needed.
    if !audio_dev.has_permission {
        let question = UsbQuestion::begin();
        let answer = tauri_invoke_typed_args::<_, oversample_ipc::plugins::UsbPermissionResult>(
            "plugin:usb-audio|requestUsbPermission",
            &oversample_ipc::plugins::UsbDeviceNameArgs {
                device_name: device_name.clone(),
            },
        )
        .await;
        drop(question);
        match answer {
            Ok(result) => {
                if !result.granted {
                    state
                        .status
                        .message()
                        .set(Some("USB permission denied".into()));
                    return false;
                }
            }
            Err(e) => {
                state
                    .status
                    .message()
                    .set(Some(format!("USB permission error: {}", e)));
                return false;
            }
        }
    }

    // Step 3: choose the input setting for the picked channels (devices with
    // more than 2 channels), then open the device via the Kotlin plugin.
    let max_sr = state.mic.max_sample_rate().get_untracked();
    let max_bits = state.mic.max_bit_depth().get_untracked() as u32;
    let saved_pick = state
        .mic
        .channel_picks()
        .with_untracked(|p| crate::state::channel_pick_for(p, Some(&audio_dev.product_name)));
    let dev_info = query_usb_device_info(state, &device_name).await;
    let plan = dev_info
        .as_ref()
        .and_then(|dev| usb_plan_for(dev, &saved_pick.channels, max_sr, max_bits));
    if let Some(dev) = &dev_info {
        let alts: Vec<String> = usb_alts(dev)
            .iter()
            .map(|a| {
                format!(
                    "alt {}: {} ch x {} B{} pkt {} int {}",
                    a.alternate_setting,
                    a.channels,
                    a.subslot_size,
                    if a.is_float { " float" } else { "" },
                    a.max_packet_size,
                    a.interval
                )
            })
            .collect();
        state.log_debug(
            "info",
            format!(
                "USB inputs: {}; pick {:?} -> {}",
                alts.join(", "),
                saved_pick,
                match &plan {
                    Some(p) => format!(
                        "alt {} channels {:?} at {} Hz{}",
                        p.plan.alternate_setting,
                        p.plan.picked,
                        p.rate,
                        if p.plan.fell_back { " (fallback)" } else { "" }
                    ),
                    None => "plugin's choice".to_string(),
                }
            ),
        );
    }
    let info = match tauri_invoke_typed_args::<_, oversample_ipc::plugins::UsbOpenResult>(
        "plugin:usb-audio|openUsbDevice",
        &oversample_ipc::plugins::UsbOpenArgs {
            device_name: device_name.clone(),
            sample_rate: max_sr as i32,
            max_bit_depth: max_bits as i32,
            interface_number: plan.as_ref().map_or(-1, |p| p.plan.interface_number as i32),
            alternate_setting: plan
                .as_ref()
                .map_or(-1, |p| p.plan.alternate_setting as i32),
        },
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            state
                .status
                .message()
                .set(Some(format!("USB open failed: {}", e)));
            return false;
        }
    };

    let sample_rate = info.sample_rate as u32;
    // Friendly product name, falling back to the device path only if the device
    // reported no product string. Used for both the app display and the native
    // GUANO mic name so they match (the raw "/dev/bus/usb/…" path is not useful).
    let product_name = if info.product_name.is_empty() {
        device_name.clone()
    } else {
        info.product_name.clone()
    };
    if info.fd < 0 || info.endpoint_address == 0 || info.max_packet_size == 0 {
        state
            .status
            .message()
            .set(Some("USB device: invalid fd or endpoint".into()));
        return false;
    }

    // Step 4: start the USB stream in the Rust backend.
    let stereo_requested = state.mic.channel_mode().get_untracked() == ChannelMode::Stereo;
    // The plugin opens the requested setting unless it can't find it.
    let plan = plan.filter(|p| {
        p.plan.alternate_setting as i32 == info.alternate_setting
            && p.plan.interface_number as i32 == info.interface_number
    });
    if let Some(p) = plan.as_ref().filter(|p| p.plan.fell_back) {
        state.status.message().set(Some(channel_fallback_message(
            &saved_pick.channels,
            p.device_channels,
            Some(p.rate),
            saved_pick.averaged,
            device_channel_labels(
                dev_info
                    .as_ref()
                    .map_or(&[][..], |d| d.channel_names.as_slice()),
                &info.product_name,
                p.device_channels,
            )
            .as_ref(),
        )));
    }
    let (channels, stereo) = usb_stream_channels(
        plan.as_ref().map(|p| p.plan.picked.as_slice()),
        saved_pick.averaged,
        info.num_channels,
        stereo_requested,
    );
    if stereo_requested && !stereo && plan.is_none() {
        state.status.message().set(Some(MIC_IS_MONO_MESSAGE.into()));
    }
    let stream_args = oversample_ipc::plugins::UsbStartStreamArgs {
        fd: info.fd,
        endpoint_address: info.endpoint_address as u32,
        max_packet_size: info.max_packet_size as u32,
        sample_rate,
        num_channels: info.num_channels as u32,
        channels,
        stereo,
        // Friendly name (not the /dev/bus/usb/… path) so the native GUANO mic
        // name matches what the app displays.
        device_name: product_name.clone(),
        interface_number: info.interface_number as u32,
        alternate_setting: info.alternate_setting as u32,
        uac_version: info.uac_version as u32,
        subslot_size: if info.subslot_size > 0 {
            info.subslot_size as u32
        } else {
            2
        },
        is_float: info.is_float,
    };
    let payload = oversample_ipc::plugins::UsbStartStreamPayload { args: &stream_args };
    if let Err(e) = tauri_invoke_args("usb_start_stream", &payload).await {
        state
            .status
            .message()
            .set(Some(format!("USB stream failed: {}", e)));
        let _ = tauri_invoke_no_args("plugin:usb-audio|closeUsbDevice").await;
        return false;
    }

    NATIVE_CHANNELS.with(|c| c.set(if stereo { 2 } else { 1 }));
    state.mic.sample_rate().set(sample_rate);
    // Recordings are written with the bytes per sample the device sends (the
    // Portacapture X8 sends 3), whatever its bitResolution says.
    let usb_bits = match info.subslot_size {
        3 => 24,
        4 => 32,
        _ => 16,
    };
    state
        .mic
        .bits_per_sample()
        .set(if info.is_float { 32 } else { usb_bits });
    state.mic.is_float().set(info.is_float);

    // Setup HET playback AudioContext and chunk handler (same as cpal)
    if !setup_het_context(state).await {
        return false;
    }

    // Listen for USB stream errors (disconnect / ENODEV). The native side still has the
    // whole recording then: its file, and the last samples that are not in it yet.
    let state_err = *state;
    let stops = stop_count();
    let error_handler = Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
        // The mic is closing already: Android said first that it is gone, or another one
        // was chosen.
        if stop_count() != stops {
            return;
        }
        let message = js_sys::Reflect::get(&event, &JsValue::from_str("payload"))
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_else(|| "USB stream error".into());
        wasm_bindgen_futures::spawn_local(async move {
            crate::audio::microphone::handle_usb_stream_error(&state_err, &message).await;
        });
    });
    let listener = crate::tauri_bridge::tauri_listen_scoped("usb-stream-error", error_handler);
    USB_ERROR_LISTENER.with(|c| *c.borrow_mut() = listener);

    // Mark open before starting the pull loop (see `open_cpal` in `cpal`).
    NATIVE_MIC_OPEN.with(|o| *o.borrow_mut() = Some(NativeMode::Usb));
    start_audio_pull_loop(*state);
    state.mic.device_name().set(Some(product_name.clone()));
    state.mic.manufacturer().set(manufacturer_name);
    state
        .mic
        .connection_type()
        .set(Some("USB (Raw)".to_string()));
    log::info!("USB mic opened: {} at {} Hz", product_name, sample_rate);
    true
}

pub(super) async fn close_usb(state: &AppState) {
    if let Err(e) = tauri_invoke_no_args("usb_stop_stream").await {
        log::error!("usb_stop_stream failed: {}", e);
    }

    let _ = tauri_invoke_no_args("plugin:usb-audio|closeUsbDevice").await;

    // Unsubscribe from usb-stream-error.
    USB_ERROR_LISTENER.with(|c| {
        c.borrow_mut().take();
    });

    cleanup_native_state(state);
    NATIVE_MIC_OPEN.with(|o| *o.borrow_mut() = None);

    state.mic.samples_recorded().set(0);
    log::info!("USB mic closed");
}
