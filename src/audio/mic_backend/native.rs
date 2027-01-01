//! What the cpal and the raw USB mic share: which of them is open, the loop that reads
//! their sound from the native side, and the cleanup after they close, which the WebUSB
//! mic uses too.

use super::live_buffers::{
    clear_native_buffers, clear_web_buffers, NATIVE_REC_BUFFER, NATIVE_STEREO_TAIL,
    NATIVE_STEREO_TAIL_SAMPLES,
};
use super::live_output::{play_live_chunk, reset_live_dsp, stop_het_playback, HET_CTX};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::tauri_bridge::tauri_invoke_no_args;
use leptos::prelude::*;
use oversample_core::audio::stereo::{mix_stereo, split_stereo};
use std::cell::{Cell, RefCell};

thread_local! {
    /// Whether a native mic (cpal or USB) is currently open.
    pub(super) static NATIVE_MIC_OPEN: RefCell<Option<NativeMode>> = const { RefCell::new(None) };
    /// Generation counter for the native audio pull loop. Bumped each time a
    /// loop starts (on mic open) so any stale loop from a prior open exits.
    static NATIVE_PULL_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Frames pulled from the native mic since its pull loop began, also those
    /// not kept. The native side counts the same frames
    /// (`RecordingBuffer::queued_frames`).
    static NATIVE_STREAM_FRAMES: Cell<u64> = const { Cell::new(0) };
    /// The place among those frames of the first frame put in NATIVE_REC_BUFFER
    /// since it was cleared: time 0 of the live view. `None` until one is put
    /// in.
    pub(super) static NATIVE_BUFFER_START: Cell<Option<u64>> = const { Cell::new(None) };
    /// Channels in each `mic_pull_audio` payload: 2 means interleaved L/R.
    pub(super) static NATIVE_CHANNELS: std::cell::Cell<u16> = const { std::cell::Cell::new(1) };
}

/// Which native mode is active (stored in NATIVE_MIC_OPEN).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum NativeMode {
    Cpal,
    Usb,
}

/// The place of the first frame in the live buffer since it was cleared, among
/// the frames read from the native mic since its pull loop began. `None` in
/// the browser, and before a frame is put in.
pub fn native_buffer_start() -> Option<u64> {
    NATIVE_BUFFER_START.get()
}

/// Process one chunk of native mic samples: accumulate a mono mix in
/// NATIVE_REC_BUFFER for the live waterfall and, while listening, run them
/// through the DSP and schedule HET playback. Called from the frontend audio
/// pull loop (`start_audio_pull_loop`) with samples drained from the native
/// side as raw f32 bytes (replacing the old JSON `mic-audio-chunk` event).
/// `input_data` is interleaved L/R when NATIVE_CHANNELS is 2.
fn process_native_chunk(state_cb: AppState, input_data: Vec<f32>) {
    let stereo = NATIVE_CHANNELS.with(|c| c.get()) == 2;
    let stereo_input = stereo.then(|| split_stereo(&input_data));
    let mono_mix = stereo_input.as_ref().map(|(l, r)| mix_stereo(l, r));
    let mono: &[f32] = mono_mix.as_deref().unwrap_or(&input_data);
    let len = mono.len();
    if len == 0 {
        return;
    }
    let first = NATIVE_STREAM_FRAMES.get();
    NATIVE_STREAM_FRAMES.set(first + len as u64);

    // Accumulate samples for live waterfall display during recording OR listening
    if state_cb.sound_in_untracked() {
        if NATIVE_BUFFER_START.get().is_none() {
            NATIVE_BUFFER_START.set(Some(first));
        }
        NATIVE_REC_BUFFER.with(|buf| buf.borrow_mut().extend_from_slice(mono));
        if stereo {
            NATIVE_STEREO_TAIL.with(|tail| {
                let mut tail = tail.borrow_mut();
                tail.extend_from_slice(&input_data);
                let extra = tail.len().saturating_sub(NATIVE_STEREO_TAIL_SAMPLES);
                // Whole frames only, so the tail still starts on a left sample.
                tail.drain(..extra - extra % 2);
            });
        }
        if state_cb.recording_now_untracked() {
            state_cb.mic.samples_recorded().update(|n| *n += len as u64);
        }
    }

    match &stereo_input {
        Some((left, right)) => play_live_chunk(&state_cb, &[left, right]),
        None => play_live_chunk(&state_cb, &[mono]),
    }
}

/// Target wall-clock interval between native audio pulls. Matches the old 80 ms
/// event-emit cadence so each chunk holds ~the same number of samples — heavy
/// modes (pitch shift) were tuned around that chunk size, and
/// smaller/more-frequent chunks raised their per-chunk overhead enough to stutter.
const AUDIO_PULL_INTERVAL_MS: f64 = 80.0;
/// Floor on the post-processing sleep so the loop can't busy-spin when the DSP
/// nearly fills (or exceeds) the interval.
const AUDIO_PULL_MIN_SLEEP_MS: f64 = 5.0;

/// Drive the native audio stream by polling `mic_pull_audio` for raw f32 bytes
/// (an ArrayBuffer) and feeding each chunk to [`process_native_chunk`]. Runs
/// until the mic closes (NATIVE_MIC_OPEN cleared) or a newer loop supersedes it.
/// Replaces the JSON `mic-audio-chunk` event listener.
pub(super) fn start_audio_pull_loop(state: AppState) {
    let gen = NATIVE_PULL_GEN.with(|c| {
        let g = c.get().wrapping_add(1);
        c.set(g);
        g
    });
    // The native side counts its frames from 0 for a mic it has just opened.
    NATIVE_STREAM_FRAMES.set(0);
    NATIVE_BUFFER_START.set(None);
    wasm_bindgen_futures::spawn_local(async move {
        let mut poll_tick = 0u32;
        loop {
            // Superseded by a newer loop, or mic closed → exit.
            if NATIVE_PULL_GEN.with(|c| c.get()) != gen {
                break;
            }
            let Some(mode) = NATIVE_MIC_OPEN.with(|o| *o.borrow()) else {
                break;
            };
            // Drain the source we actually opened, so a not-fully-torn-down
            // previous device can't shadow it.
            let source = if mode == NativeMode::Usb {
                "usb"
            } else {
                "cpal"
            };
            let t0 = js_sys::Date::now();
            #[derive(serde::Serialize)]
            struct PullArgs {
                source: &'static str,
            }
            match crate::tauri_bridge::tauri_invoke_bytes("mic_pull_audio", &PullArgs { source })
                .await
            {
                Ok(buf) => {
                    let samples = js_sys::Float32Array::new(&buf).to_vec();
                    if !samples.is_empty() {
                        process_native_chunk(state, samples);
                    }
                }
                Err(e) => log::warn!("mic_pull_audio failed: {}", e),
            }

            // ~once a second, poll the mic status for the auto-detected effective
            // bit depth and remember it per-device (persisted), so the chooser can
            // show "appears to be N-bit" now and ahead of time next session.
            poll_tick = poll_tick.wrapping_add(1);
            if poll_tick.is_multiple_of(12) {
                if let Ok(status) = crate::tauri_bridge::tauri_invoke_typed_no_args::<
                    oversample_ipc::mic::MicStatus,
                >("mic_get_status")
                .await
                {
                    if let (Some(bits), Some(dev)) = (
                        status.effective_bits,
                        state.mic.device_name().get_untracked(),
                    ) {
                        let changed = state
                            .mic
                            .bit_depths()
                            .with_untracked(|m| m.get(&dev) != Some(&bits));
                        if changed {
                            state.mic.bit_depths().update(|m| {
                                m.insert(dev, bits);
                            });
                            let map = state.mic.bit_depths().get_untracked();
                            crate::settings::set_mic_bit_depths(&map);
                        }
                    }
                }
            }

            // Hold a steady wall-clock cadence: subtract the time spent
            // pulling + running the DSP so a heavy chunk (e.g. pitch shift)
            // doesn't push the next pull out and starve the
            // playback buffer. Under the old event-push the native side emitted
            // every 80 ms regardless of frontend processing time; this restores
            // that decoupling for the pull model.
            let elapsed = js_sys::Date::now() - t0;
            let remaining = (AUDIO_PULL_INTERVAL_MS - elapsed).max(AUDIO_PULL_MIN_SLEEP_MS);
            crate::web_util::sleep_ms(remaining as i32).await;
        }
    });
}

/// Clean up after the WebUSB mic: its playback and the web live buffers. The
/// buffers stay while a stopped recording's entry shows them
/// ([`AppState::live_picture_kept`]).
pub(crate) fn cleanup_webusb_state(state: &AppState) {
    if !state.live_picture_kept() {
        clear_web_buffers();
    }
    cleanup_native_state(state);
}

/// Clean up all native thread-local state (HET context, buffer). The buffer
/// and the live waterfall stay while a stopped recording's entry shows them
/// ([`AppState::live_picture_kept`]).
pub(super) fn cleanup_native_state(state: &AppState) {
    // Stop any still-scheduled live playback before tearing down the context.
    stop_het_playback();

    HET_CTX.with(|c| {
        if let Some(ctx) = c.borrow_mut().take() {
            let _ = ctx.close();
        }
    });

    reset_live_dsp();
    if !state.live_picture_kept() {
        clear_native_buffers();
        crate::canvas::live_waterfall::clear();
    }
}

/// Closes the mics that a page before this one left open: the page was reloaded,
/// or Android opened the app's screen anew. A recording that was running is left
/// for recovery.
pub(crate) async fn close_left_open(state: &AppState) {
    for cmd in ["mic_close", "usb_stop_stream"] {
        if let Err(e) = tauri_invoke_no_args(cmd).await {
            log::warn!("{cmd} at the start failed: {e}");
        }
    }
    if state.is_mobile_app() {
        let _ = tauri_invoke_no_args("plugin:usb-audio|closeUsbDevice").await;
    }
}
