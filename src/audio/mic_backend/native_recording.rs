//! Recordings of the cpal and the raw USB mic, which the native side makes: the arguments
//! of the commands that start and stop one, and the result of the stop.

use super::lost_sound::{lost_sound_text, missing_text};
use super::shared_storage::{cancel_shared_entry, finish_shared_entry, take_shared_uri};
use super::StopResult;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::tauri_bridge::tauri_invoke_typed_args;
use leptos::prelude::*;
use oversample_core::audio::stereo::{mix_stereo, split_stereo};
use oversample_ipc::mic::RecordingSource;
use std::cell::RefCell;
use wasm_bindgen::JsCast;

thread_local! {
    /// Why the recording that is being stopped had to stop.
    static STOP_REASON: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Why the app stops a recording by itself, as the user was told. What the stop says
/// of missing sound then comes after it and does not replace it.
pub fn set_stop_reason(reason: Option<String>) {
    STOP_REASON.replace(reason);
}

/// Whether the recording that starts now is "To memory". Read once at record
/// start, and kept in `MicState::last_to_memory`: the Record menu can be
/// changed while recording.
pub(super) fn begins_to_memory(state: &AppState) -> bool {
    let to_memory =
        state.playback.record_mode().get_untracked() == crate::state::RecordMode::ToMemory;
    state.mic.last_to_memory().set(to_memory);
    to_memory
}

/// Build IPC args for `mic_start_recording` / `usb_start_recording`.
/// Shared between the cpal and raw-USB paths so they can't drift.
///
/// Setting `enableRecovery: true` tells the backend to stream native-format
/// PCM to a `<app_data>/recordings/.recovery/<name>.wav.part` file as the
/// audio callback fires, and to drain the in-memory Tauri buffer after each
/// flush. This bounds Tauri-side memory to ~240 ms of samples and
/// doubles as crash-recovery. At stop the partial is finalized in-place (the
/// GUANO chunk is appended and the header is patched) and moved to the
/// final destination with no large in-memory copy.
///
/// We disable this only for `record_mode == ToMemory` (`to_memory`: the user
/// asked to keep it all in RAM, and no file is written at stop either; see
/// `stop_plan` in `src-tauri/src/recording.rs`). Pre-roll now streams to disk too: the native side
/// seeds the recording with its listening pre-roll ring (`preroll_samples`), so
/// the `.wav.part` starts with the pre-roll and the whole capture is crash-safe
/// and bounded — no WASM re-encode.
pub(super) fn build_start_recording_args(
    state: &AppState,
    shared_fd: Option<i32>,
    to_memory: bool,
) -> oversample_ipc::mic::StartRecordingArgs {
    let preroll = state.mic.preroll_samples().get_untracked();
    let stream_to_disk = state.is_tauri && !to_memory;

    // Filename mirrors the one the WASM side uses for the live file so the
    // sidecar + partial match up with the final WAV name on recovery.
    let filename = state.live_index_untracked().and_then(|idx| {
        state
            .library
            .files()
            .with_untracked(|f| f.get(idx).map(|f| f.name.clone()))
    });

    let (device_make, device_model) = if state.recording_meta.device_model_enabled().get_untracked()
    {
        (
            state.recording_meta.cached_make().get_untracked(),
            state.recording_meta.cached_model().get_untracked(),
        )
    } else {
        (None, None)
    };

    let (loc_latitude, loc_longitude, loc_elevation, loc_accuracy) =
        match state.recording_meta.location().get_untracked() {
            Some(loc) => (
                Some(loc.latitude),
                Some(loc.longitude),
                loc.elevation,
                loc.accuracy,
            ),
            None => (None, None, None, None),
        };

    // Per-device manual bit-depth override for the current device (None = Auto).
    let force_bits = state.mic.device_name().get_untracked().and_then(|dev| {
        state
            .mic
            .bit_depth_override()
            .with_untracked(|m| m.get(&dev).copied())
    });

    oversample_ipc::mic::StartRecordingArgs {
        shared_fd,
        enable_recovery: stream_to_disk,
        to_memory,
        force_bits,
        filename,
        connection_type: state.mic.connection_type().get_untracked(),
        mic_name: state.mic.device_name().get_untracked(),
        mic_make: state.mic.manufacturer().get_untracked(),
        device_make,
        device_model,
        app_version: crate::version::APP_VERSION.to_string(),
        loc_latitude,
        loc_longitude,
        loc_elevation,
        loc_accuracy,
        // Seed the native listening pre-roll ring into the start of the
        // recording so a long-press capture is written linearly to disk.
        preroll_samples: (preroll > 0).then_some(preroll as u32),
    }
}

/// Build the `args` of `stop_recording`, including optional GPS location and
/// device model fields from state.
fn build_stop_recording_args(
    state: &AppState,
    source: RecordingSource,
    shared_uri: Option<&str>,
) -> oversample_ipc::mic::StopRecordingArgs {
    let (loc_latitude, loc_longitude, loc_elevation, loc_accuracy) =
        match state.recording_meta.location().get_untracked() {
            Some(loc) => (
                Some(loc.latitude),
                Some(loc.longitude),
                loc.elevation,
                loc.accuracy,
            ),
            None => (None, None, None, None),
        };
    let (device_make, device_model) = if state.recording_meta.device_model_enabled().get_untracked()
    {
        (
            state.recording_meta.cached_make().get_untracked(),
            state.recording_meta.cached_model().get_untracked(),
        )
    } else {
        (None, None)
    };
    oversample_ipc::mic::StopRecordingArgs {
        source,
        shared_hidden: shared_uri.is_some_and(|uri| uri.starts_with("content://")),
        loc_latitude,
        loc_longitude,
        loc_elevation,
        loc_accuracy,
        device_make,
        device_model,
        app_version: crate::version::APP_VERSION.to_string(),
    }
}

/// True for the error of a command that did its work and whose answer the page
/// could not read ([`tauri_invoke_typed_args`]).
fn is_unreadable_answer(error: &str) -> bool {
    error.starts_with("Failed to deserialize")
}

/// Stops a cpal or USB recording. Returns when the native side has saved its
/// file, or has its samples ready for a "To memory" recording.
pub(super) async fn stop_native_recording(state: &AppState, source: RecordingSource) -> StopResult {
    #[derive(serde::Serialize)]
    struct Args {
        args: oversample_ipc::mic::StopRecordingArgs,
    }
    let shared_uri = take_shared_uri(state);
    let args = build_stop_recording_args(state, source, shared_uri.as_deref());
    let stopped = tauri_invoke_typed_args::<_, oversample_ipc::mic::RecordingResult>(
        "stop_recording",
        &Args { args },
    )
    .await;
    let (result, kept_part) = match stopped {
        Ok(mut result) => {
            let kept_part = result.kept_part.take();
            (TauriRecordingResult::from_result(result).await, kept_part)
        }
        Err(e) => {
            // With an answer that can't be read, the recording was saved.
            if !is_unreadable_answer(&e) {
                cancel_shared_entry(shared_uri).await;
            }
            if e.contains(oversample_ipc::mic::NO_SAMPLES) {
                return StopResult::NoSound;
            }
            return StopResult::Error(e);
        }
    };
    match result {
        Some(mut r) => {
            if let Some(lost) = r.lost {
                match STOP_REASON.with_borrow(Clone::clone) {
                    Some(reason) => {
                        state.show_lasting_toast(format!("{reason}. {}", missing_text(lost.secs)));
                    }
                    None => state.show_error_toast(lost_sound_text(
                        lost.secs,
                        lost.mic_stopped,
                        state.is_mobile_platform,
                    )),
                }
            }
            r.to_be_recovered = !finish_shared_entry(shared_uri, &r.saved_path, kept_part).await;
            StopResult::TauriResult(r)
        }
        None => {
            cancel_shared_entry(shared_uri).await;
            StopResult::Empty
        }
    }
}

/// Parsed recording result returned by `stop_recording`.
pub struct TauriRecordingResult {
    pub filename: String,
    /// Where the native side saved the file. Empty for a "To memory" recording.
    pub saved_path: String,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub is_float: bool,
    pub duration_secs: f64,
    /// To-memory samples as a mono mix (empty when the recording streamed to disk).
    pub samples: Vec<f32>,
    /// Why the samples of a "To memory" recording could not be fetched: `samples`
    /// is empty then.
    pub fetch_error: Option<String>,
    /// To-memory samples as interleaved L/R, for a stereo recording.
    pub interleaved: Option<Vec<f32>>,
    /// Channels of the recording on the native side.
    pub channels: u16,
    /// Size of the saved file; `None` when nothing was saved.
    pub file_size_bytes: Option<u64>,
    /// The mic fields the native side writes in GUANO metadata.
    pub mic: Option<oversample_ipc::mic::RecordingMic>,
    /// Frames of pre-roll the native side put at the start of the recording.
    pub preroll_frames: usize,
    /// Android: the copy in shared storage could not be made visible. The next
    /// start of the app deletes it, and recovers the recording from the native
    /// side's own copy.
    pub to_be_recovered: bool,
    pub lost: Option<oversample_ipc::mic::LostSound>,
}

impl TauriRecordingResult {
    /// Build from the IPC metadata, fetching to-memory samples as raw bytes when
    /// the native side stashed them (`has_memory_samples`).
    pub async fn from_result(r: oversample_ipc::mic::RecordingResult) -> Option<Self> {
        // A successful recording can legitimately have no in-memory samples:
        // streaming-to-disk mode (Tauri default) writes the WAV during capture
        // and returns metadata only. The Rust side returns Err when there's nothing to save, so any
        // Ok with positive duration is real; no samples AND zero duration is
        // nothing.
        if r.duration_secs <= 0.0 && !r.has_memory_samples {
            return None;
        }
        let (fetched, fetch_error) = if r.has_memory_samples {
            match fetch_recorded_samples().await {
                Ok(samples) => (samples, None),
                Err(e) => (Vec::new(), Some(e)),
            }
        } else {
            (Vec::new(), None)
        };
        let (samples, interleaved) = if r.channels == 2 && !fetched.is_empty() {
            let (left, right) = split_stereo(&fetched);
            (mix_stereo(&left, &right), Some(fetched))
        } else {
            (fetched, None)
        };
        Some(TauriRecordingResult {
            filename: r.filename,
            saved_path: r.saved_path,
            sample_rate: r.sample_rate,
            bits_per_sample: r.bits_per_sample,
            is_float: r.is_float,
            duration_secs: r.duration_secs,
            samples,
            fetch_error,
            interleaved,
            channels: r.channels,
            file_size_bytes: (r.file_size_bytes > 0).then_some(r.file_size_bytes),
            mic: r.mic,
            preroll_frames: r.preroll_frames,
            to_be_recovered: false,
            lost: r.lost,
        })
    }
}

/// Fetch the to-memory recording samples the native side stashed (raw f32
/// little-endian bytes as an ArrayBuffer) and decode them. `Err`: the command
/// failed, or its answer has no samples. It can't be sent again: the native side
/// no longer has the samples after the first one.
async fn fetch_recorded_samples() -> Result<Vec<f32>, String> {
    let answer = crate::tauri_bridge::tauri_invoke_no_args("mic_take_recorded_samples").await?;
    let samples = answer
        .dyn_into::<js_sys::ArrayBuffer>()
        .map(|buf| js_sys::Float32Array::new(&buf).to_vec())
        .unwrap_or_default();
    if samples.is_empty() {
        return Err("its sound couldn't be loaded".to_string());
    }
    Ok(samples)
}
