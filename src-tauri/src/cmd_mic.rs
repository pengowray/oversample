use crate::recording::{self, MicInfo, MicStatus};
use crate::recovery;
use crate::MicMutex;
use oversample_ipc::mic::DeviceListResult;
use std::sync::atomic::Ordering;
use tauri::Manager;

/// Get the human-readable cpal audio host name for the current platform.
/// Returns names like "Oboe", "WASAPI", "ASIO", "CoreAudio", "ALSA", "JACK".
pub(crate) fn cpal_host_name() -> String {
    let raw = format!("{:?}", cpal::default_host().id());
    // Normalize common host names to match GUANO conventions
    match raw.as_str() {
        "Wasapi" => "WASAPI".to_string(),
        "Asio" => "ASIO".to_string(),
        "Alsa" => "ALSA".to_string(),
        "Jack" => "JACK".to_string(),
        other => other.to_string(), // "Oboe", "CoreAudio", etc. already good
    }
}

/// Copy the finalized `.wav.part` → `shared_fd` (Android MediaStore) using
/// `std::io::copy`, so even a multi-GB file streams without a big in-memory
/// blob. `shared_fd` is set only on Android.
#[cfg(unix)]
pub fn stream_finalized_to_shared_fd(
    finalized_path: &std::path::Path,
    fd: i32,
) -> Result<(), String> {
    use std::os::unix::io::FromRawFd;
    let mut src = std::fs::File::open(finalized_path)
        .map_err(|e| format!("recovery: open finalized for copy: {}", e))?;
    let mut dst = unsafe { std::fs::File::from_raw_fd(fd) };
    // On the disk before the `.part` file is deleted.
    std::io::copy(&mut src, &mut dst)
        .and_then(|_| dst.sync_all())
        .map_err(|e| format!("recovery: copy to shared fd: {}", e))
}

#[cfg(not(unix))]
pub fn stream_finalized_to_shared_fd(
    _finalized_path: &std::path::Path,
    _fd: i32,
) -> Result<(), String> {
    Err("shared_fd only supported on Android".into())
}

fn mic_info(m: &recording::MicState) -> MicInfo {
    MicInfo {
        device_name: m.device_name.clone(),
        sample_rate: m.sample_rate,
        bits_per_sample: m.format.bits_per_sample(),
        is_float: m.format.is_float(),
        format: format!("{:?}", m.format),
        supported_sample_rates: m.supported_sample_rates.clone(),
        host_name: cpal_host_name(),
        channels: m.channels,
        device_channels: m.device_channels,
        is_usb: m.is_usb,
        manufacturer: m.source.as_ref().and_then(|s| s.manufacturer.clone()),
    }
}

#[tauri::command]
pub fn mic_open(
    state: tauri::State<MicMutex>,
    max_sample_rate: Option<u32>,
    device_name: Option<String>,
    max_bit_depth: Option<u16>,
    channels: Option<u16>,
    channel_pick: Option<Vec<u32>>,
    channel_pick_averaged: Option<bool>,
) -> Result<MicInfo, String> {
    let mut mic = state.lock().map_err(|e| e.to_string())?;
    if mic.is_some() {
        // Already open — return current info
        return Ok(mic_info(mic.as_ref().unwrap()));
    }

    let requested = max_sample_rate.unwrap_or(0);
    let m = recording::open_mic(
        requested,
        device_name.as_deref(),
        max_bit_depth.unwrap_or(0),
        channels.unwrap_or(0),
        channel_pick.as_deref().unwrap_or(&[]),
        channel_pick_averaged.unwrap_or(false),
    )?;
    let info = mic_info(&m);

    // Start the emitter thread for streaming audio chunks to the frontend
    // (also does best-effort disk flushing for crash-recovery).
    recording::start_emitter(m.buffer.clone(), m.emitter_stop.clone(), m.recovery.clone());

    *mic = Some(m);
    Ok(info)
}

#[tauri::command]
pub fn mic_list_devices() -> DeviceListResult {
    DeviceListResult {
        devices: recording::list_input_devices(),
        host_name: cpal_host_name(),
    }
}

#[tauri::command]
pub fn mic_close(state: tauri::State<MicMutex>) -> Result<(), String> {
    let mut mic = state.lock().map_err(|e| e.to_string())?;
    if let Some(m) = mic.take() {
        m.emitter_stop.store(true, Ordering::Relaxed);
        m.is_recording.store(false, Ordering::Relaxed);
        m.is_streaming.store(false, Ordering::Relaxed);
        drop(m); // drops the cpal::Stream, closing the mic
    }
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn mic_start_recording(
    app: tauri::AppHandle,
    state: tauri::State<MicMutex>,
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
    force_bits: Option<u16>,
    preroll_samples: Option<u32>,
) -> Result<(), String> {
    let mic = state.lock().map_err(|e| e.to_string())?;
    let m = mic.as_ref().ok_or("Microphone not open")?;
    let write_format = {
        let mut buf = m.buffer.lock().unwrap();
        buf.clear();
        buf.shared_fd = shared_fd;
        buf.force_bits = force_bits;
        buf.to_memory = to_memory.unwrap_or(false);
        let write_format = buf.choose_write_format();
        // Seed the just-cleared buffer with the listening pre-roll ring, then
        // flip is_recording while still holding the buffer lock so the next
        // audio callback appends live frames immediately after the pre-roll —
        // no gap, no duplication. The recovery writer is installed just below;
        // the emitter only flushes once it exists, so nothing reaches disk
        // before the placeholder header.
        let seeded = buf.seed_preroll(preroll_samples.unwrap_or(0) as usize);
        m.is_recording.store(true, Ordering::Relaxed);
        if seeded > 0 {
            eprintln!(
                "mic_start_recording: seeded {} pre-roll frames to disk",
                seeded
            );
        }
        write_format
    };

    // The crash-recovery file gets the same mic fields as the finished file
    // when the backend knows the device (Linux).
    let (connection_type, mic_name, mic_make) = match &m.source {
        Some(_) => recording::guano_mic_fields(m.source.as_ref(), cpal_host_name()),
        None => (connection_type, mic_name, mic_make),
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
    if let Some(writer) = recovery::start_writer(
        &app,
        &args,
        write_format,
        m.sample_rate,
        m.channels,
        "batcap",
    ) {
        if let Ok(mut guard) = m.recovery.writer.lock() {
            *guard = Some(writer);
        }
    }

    // is_recording was set under the buffer lock above (with the pre-roll seed).
    Ok(())
}

/// Scan the crash-recovery directory and finalize any leftover `.wav.part`
/// files. Call once on app startup. Returns the list of recovered recordings;
/// files have already been moved into the save folder (`save_folder`).
///
/// Waits for a recording that is being saved: the page has then been reloaded
/// during the save, and nothing finishes the recording's shared-storage entry.
#[tauri::command]
pub async fn mic_recover_recordings(
    app: tauri::AppHandle,
    saves: tauri::State<'_, crate::cmd_stop::Saves>,
    kept: tauri::State<'_, crate::cmd_stop::KeptParts>,
) -> Result<Vec<recovery::RecoveredRecording>, String> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let (saves, kept) = (saves.inner().clone(), kept.inner().clone());
    let page = kept.new_page();
    tauri::async_runtime::spawn_blocking(move || {
        saves.wait(crate::cmd_stop::SAVE_LIMIT);
        let _turn = ONE_AT_A_TIME.lock();
        // Reloaded again: the list is for the page that is open now.
        if kept.page() != page {
            return Vec::new();
        }
        recover_recordings(&app)
    })
    .await
    .map_err(|e| e.to_string())
}

fn recover_recordings(app: &tauri::AppHandle) -> Vec<recovery::RecoveredRecording> {
    let app_data = match app.path().app_data_dir() {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let dirs =
        crate::save_folder::dirs(app).unwrap_or_else(|_| vec![recovery::recordings_dir(&app_data)]);
    recovery::recover_leftover_recordings(&app_data, &dirs)
}

#[tauri::command]
pub fn mic_set_listening(state: tauri::State<MicMutex>, listening: bool) -> Result<(), String> {
    let mic = state.lock().map_err(|e| e.to_string())?;
    let m = mic.as_ref().ok_or("Microphone not open")?;
    m.is_streaming.store(listening, Ordering::Relaxed);
    // Start the pre-roll ring fresh each time listening begins so a long-press
    // record can't pick up stale audio from a previous listen session.
    if listening {
        if let Ok(mut buf) = m.buffer.lock() {
            buf.clear_preroll_rings();
        }
    }
    Ok(())
}

/// Drain the pending streamed samples of the source the frontend is actively
/// using (`source == "usb"` → USB engine, else the cpal mic), returned to the
/// pull loop as raw little-endian f32 bytes (an ArrayBuffer). Replaces the JSON
/// `mic-audio-chunk` event push (an array of numbers is ~5x the bytes and parses
/// element-by-element in WASM).
///
/// Draining the explicitly-selected source (rather than guessing by which mutex
/// is `Some`) avoids reading a stale device's buffer if a previous backend
/// wasn't fully torn down during a device switch. Returns an empty buffer when
/// nothing is pending or the selected source isn't open.
#[tauri::command]
pub fn mic_pull_audio(
    source: String,
    mic: tauri::State<MicMutex>,
    usb: tauri::State<crate::UsbStreamMutex>,
) -> tauri::ipc::Response {
    let samples: Vec<f32> = if source == "usb" {
        usb.lock()
            .ok()
            .and_then(|g| {
                g.as_ref()
                    .and_then(|u| u.buffer.lock().ok().map(|mut b| b.drain_pending()))
            })
            .unwrap_or_default()
    } else {
        mic.lock()
            .ok()
            .and_then(|g| {
                g.as_ref()
                    .and_then(|m| m.buffer.lock().ok().map(|mut b| b.drain_pending()))
            })
            .unwrap_or_default()
    };

    let mut bytes = Vec::with_capacity(samples.len() * 4);
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    tauri::ipc::Response::new(bytes)
}

/// Take the to-memory recording samples stashed by `stop_recording`, returned as raw little-endian f32 bytes (an
/// ArrayBuffer to the frontend) and clearing the stash. Empty when no
/// to-memory recording is awaiting pickup.
#[tauri::command(async)]
pub fn mic_take_recorded_samples(
    recorded: tauri::State<crate::RecordedMemoryMutex>,
) -> tauri::ipc::Response {
    let samples = recorded
        .lock()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default();
    let mut bytes = Vec::with_capacity(samples.len() * 4);
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    tauri::ipc::Response::new(bytes)
}

#[tauri::command]
pub fn mic_get_status(state: tauri::State<MicMutex>) -> MicStatus {
    let mic = state.lock().unwrap_or_else(|e| e.into_inner());
    match mic.as_ref() {
        Some(m) => {
            use crate::recording::NativeSampleFormat;
            let (samples, effective_bits) = m
                .buffer
                .lock()
                .map(|b| {
                    // Detection describes the device's own samples, so it is
                    // reported for 24-bit, 32-bit and float devices only (not
                    // for a 16-bit device whose mono mix is stored as 24-bit).
                    let eff = match m.format {
                        NativeSampleFormat::I24 | NativeSampleFormat::I32 => b.effective_bits(32),
                        NativeSampleFormat::F32 => b.float_bits(),
                        NativeSampleFormat::I16 => None,
                    };
                    (b.total_samples, eff)
                })
                .unwrap_or((0, None));
            MicStatus {
                is_open: true,
                is_recording: m.is_recording.load(Ordering::Relaxed),
                is_streaming: m.is_streaming.load(Ordering::Relaxed),
                samples_recorded: samples,
                sample_rate: m.sample_rate,
                effective_bits,
            }
        }
        None => MicStatus {
            is_open: false,
            is_recording: false,
            is_streaming: false,
            samples_recorded: 0,
            sample_rate: 0,
            effective_bits: None,
        },
    }
}
