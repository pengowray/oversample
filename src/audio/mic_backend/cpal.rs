//! The cpal mic, which the desktop and Android apps open on the native side: opening and
//! closing it.

use super::channels::channel_fallback_message;
use super::live_output::setup_het_context;
use super::native::{
    cleanup_native_state, start_audio_pull_loop, NativeMode, NATIVE_CHANNELS, NATIVE_MIC_OPEN,
};
use super::turns::stop_count;
use super::MIC_IS_MONO_MESSAGE;
use crate::state::store_fields::*;
use crate::state::{AppState, ChannelMode, MicBackend};
use crate::tauri_bridge::{tauri_invoke_no_args, tauri_invoke_typed_args};
use leptos::prelude::*;
use oversample_core::audio::channel_labels::channel_labels;
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

thread_local! {
    /// The name that the cpal mic was opened with. `None` for "System default".
    static CPAL_OPENED_WITH: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The `mic-disconnected` subscription while a cpal mic is open. `close_cpal`
    /// drops it, which unsubscribes.
    static DISCONNECT_LISTENER: RefCell<Option<crate::tauri_bridge::TauriListener>> = const { RefCell::new(None) };
}

pub(super) async fn open_cpal(state: &AppState) -> bool {
    if NATIVE_MIC_OPEN.with(|o| *o.borrow() == Some(NativeMode::Cpal)) {
        return true;
    }

    let max_sr = state.mic.max_sample_rate().get_untracked();
    let max_bits = state.mic.max_bit_depth().get_untracked();
    let channel_mode = state.mic.channel_mode().get_untracked();
    let selected_device = state.mic.selected_device().get_untracked();
    let channels: u16 = {
        match channel_mode {
            ChannelMode::Mono => 1,
            ChannelMode::Stereo => 2,
        }
    };
    let pick = state.mic.channel_picks().with_untracked(|p| {
        let device = selected_device
            .clone()
            .or_else(|| state.mic.device_name().get_untracked());
        crate::state::channel_pick_for(p, device.as_deref())
    });
    let opened_with = selected_device.clone();
    let open_args = oversample_ipc::mic::MicOpenArgs {
        max_sample_rate: (max_sr > 0).then_some(max_sr),
        device_name: selected_device,
        max_bit_depth: (max_bits > 0).then_some(max_bits as u16),
        channels: Some(channels),
        channel_pick: (!pick.channels.is_empty()).then(|| pick.channels.clone()),
        channel_pick_averaged: pick.averaged,
    };
    // Before the mic opens, so that no disconnect is missed.
    let state_gone = *state;
    let stops = stop_count();
    let listener = crate::tauri_bridge::tauri_listen_scoped(
        "mic-disconnected",
        Closure::<dyn FnMut(JsValue)>::new(move |_| {
            // The mic is closing already: Android said first that it is gone, or
            // another one was chosen.
            if stop_count() != stops {
                return;
            }
            wasm_bindgen_futures::spawn_local(async move {
                crate::audio::microphone::handle_mic_disconnected(&state_gone).await;
            });
        }),
    );
    let info =
        match tauri_invoke_typed_args::<_, oversample_ipc::mic::MicInfo>("mic_open", &open_args)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                log::warn!("Native mic failed: {}", e);
                state
                    .status
                    .message()
                    .set(Some(format!("Native mic unavailable: {}", e)));
                return false;
            }
        };

    if info.device_channels > 0 {
        state
            .mic
            .cpal_device_channels()
            .set(info.device_channels as u32);
    }
    if info.device_channels > 2 {
        if pick
            .channels
            .iter()
            .any(|&c| c >= info.device_channels as u32)
        {
            state.status.message().set(Some(channel_fallback_message(
                &pick.channels,
                info.device_channels as u32,
                None,
                false,
                channel_labels(&info.device_name, info.device_channels as u32).as_ref(),
            )));
        }
    } else if channels == 2 && info.channels != 2 {
        state.status.message().set(Some(MIC_IS_MONO_MESSAGE.into()));
    }
    NATIVE_CHANNELS.with(|c| c.set(info.channels));
    let sample_rate = info.sample_rate;
    let bits_per_sample = info.bits_per_sample;
    let device_name = if info.device_name.is_empty() {
        "Unknown".to_string()
    } else {
        info.device_name
    };
    let host_label: Option<String> = (!info.host_name.is_empty()).then_some(info.host_name);
    // `info.supported_sample_rates` is not used for the Max sample rate list:
    // on Android it lists rates AAudio converts to. The list takes
    // `hardware_rates` from the device list (`query_mic_info`).

    state.mic.sample_rate().set(sample_rate);
    state.mic.bits_per_sample().set(bits_per_sample);
    state.mic.is_float().set(info.is_float);
    state.mic.device_name().set(Some(device_name.clone()));
    state.mic.manufacturer().set(info.manufacturer.clone());
    // Determine mic interface from the cpal host backend.
    // The host_label comes from the Tauri backend via mic_info. On Linux the
    // backend says when the device is USB, since a USB card is named after
    // its product ("DUO-CAPTURE EX"), which need not contain "USB".
    let conn_type = if info.is_usb || device_name.to_lowercase().contains("usb") {
        "USB"
    } else if device_name.to_lowercase().contains("bluetooth")
        || device_name.to_lowercase().contains("bt ")
    {
        "Bluetooth"
    } else {
        // Use the audio host name for native audio interfaces
        host_label.as_deref().unwrap_or("Internal")
    };
    state.mic.connection_type().set(Some(conn_type.to_string()));

    // Setup HET playback AudioContext and chunk handler
    if !setup_het_context(state).await {
        return false;
    }

    DISCONNECT_LISTENER.with(|c| *c.borrow_mut() = listener);
    // Mark open BEFORE starting the pull loop so its first tick sees the mic
    // as open (the loop exits when NATIVE_MIC_OPEN is cleared on close).
    NATIVE_MIC_OPEN.with(|o| *o.borrow_mut() = Some(NativeMode::Cpal));
    CPAL_OPENED_WITH.replace(opened_with);
    start_audio_pull_loop(*state);
    log::info!(
        "Native mic opened: {} at {} Hz, {}-bit",
        device_name,
        sample_rate,
        bits_per_sample
    );
    true
}

pub(super) async fn close_cpal(state: &AppState) {
    if let Err(e) = tauri_invoke_no_args("mic_close").await {
        log::error!("mic_close failed: {}", e);
    }
    // Unsubscribe from mic-disconnected.
    DISCONNECT_LISTENER.with(|c| {
        c.borrow_mut().take();
    });

    cleanup_native_state(state);
    NATIVE_MIC_OPEN.with(|o| *o.borrow_mut() = None);

    state.mic.samples_recorded().set(0);
    log::info!("Native mic closed");
}

/// Whether the cpal mic of that name in the mic list is open. `None`: "System default".
pub(crate) fn cpal_is_open_with(name: Option<&str>) -> bool {
    MicBackend::Cpal.is_open() && CPAL_OPENED_WITH.with_borrow(|n| n.as_deref() == name)
}
