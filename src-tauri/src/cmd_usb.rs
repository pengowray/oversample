use crate::recovery;
use crate::usb_audio::{self, UsbStartStreamArgs, UsbStreamInfo, UsbStreamStatus};
use crate::UsbStreamMutex;
use std::sync::atomic::Ordering;

#[tauri::command]
pub fn usb_start_stream(
    app: tauri::AppHandle,
    state: tauri::State<UsbStreamMutex>,
    args: UsbStartStreamArgs,
) -> Result<UsbStreamInfo, String> {
    let usb = state.lock().map_err(|e| e.to_string())?;
    // Stop existing stream if any
    if let Some(existing) = usb.as_ref() {
        usb_audio::stop_usb_stream(existing);
        crate::cmd_stop::leave_for_recovery(
            &existing.is_recording,
            &existing.buffer,
            &existing.recovery,
        );
    }
    drop(usb);

    let info = UsbStreamInfo {
        sample_rate: args.sample_rate,
        device_name: args.device_name.clone(),
    };
    let stream_state = usb_audio::start_usb_stream(args, app)?;

    let mut usb = state.lock().map_err(|e| e.to_string())?;
    *usb = Some(stream_state);
    Ok(info)
}

/// Closes the USB mic. A recording that is still running (the page was reloaded)
/// is left for recovery.
#[tauri::command]
pub fn usb_stop_stream(state: tauri::State<UsbStreamMutex>) -> Result<(), String> {
    let is_streaming = {
        let usb = state.lock().map_err(|e| e.to_string())?;
        let Some(s) = usb.as_ref() else {
            return Ok(());
        };
        usb_audio::stop_usb_stream(s);
        crate::cmd_stop::leave_for_recovery(&s.is_recording, &s.buffer, &s.recovery);
        s.is_streaming.clone()
    };
    usb_audio::wait_for_end(&is_streaming);
    let mut usb = state.lock().map_err(|e| e.to_string())?;
    *usb = None;
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn usb_start_recording(
    app: tauri::AppHandle,
    state: tauri::State<UsbStreamMutex>,
    shared_fd: Option<i32>,
    filename: Option<String>,
    connection_type: Option<String>,
    mic_name: Option<String>,
    mic_make: Option<String>,
    device_make: Option<String>,
    device_model: Option<String>,
    app_version: Option<String>,
    loc_latitude: Option<f64>,
    loc_longitude: Option<f64>,
    loc_elevation: Option<f64>,
    loc_accuracy: Option<f64>,
    enable_recovery: Option<bool>,
    to_memory: Option<bool>,
    preroll_samples: Option<u32>,
) -> Result<oversample_ipc::mic::RecordingStarted, String> {
    let usb = state.lock().map_err(|e| e.to_string())?;
    let s = usb.as_ref().ok_or("USB stream not open")?;
    if !s.is_streaming.load(Ordering::Relaxed) {
        return Err("USB stream is not actively streaming — cannot start recording".into());
    }
    let (channels, write_format, first_frame) = {
        let mut buf = s.buffer.lock().unwrap();
        buf.clear();
        buf.shared_fd = shared_fd;
        buf.to_memory = to_memory.unwrap_or(false);
        let write_format = buf.choose_write_format();
        // Seed the pre-roll ring into the recording, then flip is_recording while
        // still holding the buffer lock so the isochronous thread appends live
        // frames right after the pre-roll (gapless seam).
        let seeded = buf.seed_preroll(preroll_samples.unwrap_or(0) as usize);
        s.is_recording.store(true, Ordering::Relaxed);
        if seeded > 0 {
            eprintln!(
                "usb_start_recording: seeded {} pre-roll frames to disk",
                seeded
            );
        }
        (buf.channels, write_format, buf.first_recorded_frame())
    };

    let args = recovery::StartArgs {
        filename,
        connection_type,
        mic_name,
        mic_make,
        device_make,
        device_model,
        app_version,
        loc_latitude,
        loc_longitude,
        loc_elevation,
        loc_accuracy,
        enable_recovery,
    };
    // The .part file is written in the same format as a recording kept in
    // memory.
    if let Some(writer) =
        recovery::start_writer(&app, &args, write_format, s.sample_rate, channels, "batcap")
    {
        if let Ok(mut guard) = s.recovery.writer.lock() {
            *guard = Some(writer);
        }
    }

    // is_recording was set under the buffer lock above (with the pre-roll seed).
    Ok(oversample_ipc::mic::RecordingStarted {
        first_frame: Some(first_frame),
    })
}

#[tauri::command]
pub fn usb_stream_status(state: tauri::State<UsbStreamMutex>) -> UsbStreamStatus {
    let usb = state.lock().unwrap_or_else(|e| e.into_inner());
    match usb.as_ref() {
        Some(s) => usb_audio::get_usb_status(s),
        None => UsbStreamStatus {
            is_open: false,
            is_streaming: false,
            samples_recorded: 0,
            sample_rate: 0,
        },
    }
}
