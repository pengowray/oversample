//! The methods of `MicBackend` (defined in `state`): open, close, record and listen, for
//! the browser's mic (Web Audio), cpal, raw USB and WebUSB.
//!
//! - `web`: the browser's mic. `web_recording`: its recordings, and those of the WebUSB
//!   mic, which is in `webusb_mic`, outside this module.
//! - `cpal` and `usb`: the two native mics. `native`: what they share. `native_recording`:
//!   their recordings. `shared_storage`: the entry of a recording in Android's shared
//!   storage. `channels` and `usb_info`: the channels of a USB device.
//! - `live_buffers`: the sound of the open mic, for the live view and for recordings in the
//!   browser. `live_output` plays it, after the filters and playback modes of `listen_dsp`.
//! - `turns`: the queue for opening and closing a mic. `lost_sound`: what the user is told
//!   about missing sound.

mod channels;
mod cpal;
mod listen_dsp;
mod live_buffers;
mod live_output;
mod lost_sound;
mod native;
mod native_recording;
mod shared_storage;
mod turns;
mod usb;
mod usb_info;
mod web;
mod web_recording;

pub(crate) use cpal::cpal_is_open_with;
pub(super) use live_buffers::store_lost_web_audio;
pub use live_buffers::{
    clear_live_ring, live_buffer_end_secs, live_channels, live_input_is_stereo, live_ring_base, live_stereo_tail,
    set_live_ring_base, trim_live_samples, with_live_samples, with_live_samples_mut,
};
pub(super) use live_output::setup_het_context;
pub use live_output::{
    het_context_time, resume_playback_context, stop_het_playback, take_het_skip_count,
};
pub(super) use native::cleanup_webusb_state;
pub(crate) use native::close_left_open;
pub use native::native_buffer_start;
pub use native_recording::{set_stop_reason, TauriRecordingResult};
pub(crate) use shared_storage::{
    cancel_shared_entry, create_shared_entry, finalize_shared_entry, take_shared_uri, SharedEntry,
};
pub use turns::{begin_save, queue_turn, Save, Turn};
pub(super) use turns::{is_saving, note_stop, stop_count};
pub(crate) use usb::chosen_usb_mic;
pub use usb_info::{forget_usb_device_info, query_usb_device_info, refresh_usb_input_state};
pub(super) use web_recording::process_web_chunk;
pub use web_recording::{
    long_frames_in_buffers, long_recording_so_far, recording_is_long, stopped_web_sound,
    StoppedWebSound, WebRecordingMeta,
};

use super::long_recording::StoredSound;
use super::webusb_mic;
use crate::state::store_fields::*;
use crate::state::{AppState, ChannelMode, MicBackend};
use crate::tauri_bridge::{tauri_invoke_args, tauri_invoke_with_args};
use cpal::{close_cpal, open_cpal};
use leptos::prelude::*;
use live_buffers::{clear_native_buffers, clear_web_buffers};
use live_output::reset_live_dsp;
use native::{NativeMode, NATIVE_MIC_OPEN};
use native_recording::{begins_to_memory, build_start_recording_args, stop_native_recording};
use oversample_ipc::mic::RecordingSource;
use shared_storage::shared_fd_for_recording;
use std::cell::RefCell;
use usb::{close_usb, open_usb};
use web::{close_web, open_web, WEB_MIC};

thread_local! {
    /// The Channels setting the open mic was opened with.
    static OPENED_CHANNEL_MODE: std::cell::Cell<ChannelMode> = const { std::cell::Cell::new(ChannelMode::Mono) };
    /// "Max sample rate" and "Max bit depth" when the open mic was opened.
    static OPENED_LIMITS: std::cell::Cell<(u32, u16)> = const { std::cell::Cell::new((0, 0)) };
    /// The USB channel pick the open mic was opened with.
    static OPENED_CHANNEL_PICK: RefCell<crate::state::ChannelPick> = RefCell::new(Default::default());
}

/// Shown when Channels is set to Stereo but the mic has one channel.
const MIC_IS_MONO_MESSAGE: &str =
    "The live mic and recordings will be mono: this mic has 1 channel.";

/// Result of stopping a recording.
pub enum StopResult {
    /// Browser and WebUSB: samples from the web live buffers. `samples`
    /// is a mono mix; `interleaved` has L/R for a stereo recording.
    Samples {
        samples: Vec<f32>,
        interleaved: Option<Vec<f32>>,
        /// The same sound in the browser's storage.
        copy: Option<StoredSound>,
        sample_rate: u32,
        meta: WebRecordingMeta,
    },
    /// Browser and WebUSB: a recording that got too long for the live buffers.
    Long(StoredSound, WebRecordingMeta),
    /// Native (cpal/USB) mode: parsed result from Tauri command.
    TauriResult(TauriRecordingResult),
    /// Recording produced no usable data.
    Empty,
    /// The native mic gave no sound between the start and the stop, and there is no file.
    NoSound,
    /// An error occurred while stopping.
    Error(String),
}

/// "Max sample rate" and "Max bit depth" in the Mic menu. 0: Auto.
fn mic_limits(state: &AppState) -> (u32, u16) {
    (state.mic.max_sample_rate().get_untracked(), state.mic.max_bit_depth().get_untracked())
}

/// How [`MicBackend::open`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    Yes,
    /// The mic was told to close meanwhile ([`note_stop`]). It is closed.
    Stopped,
    /// It failed. The status message says why, when the reason is known.
    No,
}

impl MicBackend {
    /// The backend whose mic is open now. It differs from the chosen one
    /// (`mic.backend`) while another mic has just been chosen.
    pub fn open_now() -> Option<MicBackend> {
        [
            MicBackend::RawUsb,
            MicBackend::Cpal,
            MicBackend::WebUsb,
            MicBackend::Browser,
        ]
        .into_iter()
        .find(MicBackend::is_open)
    }

    /// Check if this backend's mic is currently open.
    pub fn is_open(&self) -> bool {
        match self {
            MicBackend::Browser => WEB_MIC.with(|m| m.borrow().is_some()),
            MicBackend::Cpal => NATIVE_MIC_OPEN.with(|o| *o.borrow() == Some(NativeMode::Cpal)),
            MicBackend::RawUsb => NATIVE_MIC_OPEN.with(|o| *o.borrow() == Some(NativeMode::Usb)),
            MicBackend::WebUsb => webusb_mic::is_open(),
        }
    }

    /// Clear the live sample buffer for this backend.
    pub fn clear_buffer(&self) {
        match self {
            MicBackend::Browser => clear_web_buffers(),
            MicBackend::WebUsb => {
                webusb_mic::take_pending();
                clear_web_buffers();
            }
            MicBackend::Cpal | MicBackend::RawUsb => clear_native_buffers(),
        }
    }

    /// Reset DSP state (heterodyne, pitch shift, filter warmup)
    /// to prevent stale audio from a previous session leaking into a new one.
    pub fn clear_dsp_state(&self) {
        reset_live_dsp();
    }

    /// Opens the mic. The caller holds a [`Turn`].
    pub async fn open(&self, state: &AppState) -> Opened {
        let stops = stop_count();
        let channel_mode = state.mic.channel_mode().get_untracked();
        let limits = mic_limits(state);
        let opened = match self {
            MicBackend::Browser => open_web(state).await,
            MicBackend::Cpal => open_cpal(state).await,
            MicBackend::RawUsb => open_usb(state).await,
            MicBackend::WebUsb => webusb_mic::open(state).await,
        };
        if stop_count() != stops {
            // The stop can have given up waiting for this turn (`TURN_WAIT_MS`).
            if opened {
                self.close(state).await;
            }
            return Opened::Stopped;
        }
        if !opened {
            return Opened::No;
        }
        OPENED_CHANNEL_MODE.with(|m| m.set(channel_mode));
        OPENED_LIMITS.set(limits);
        // Opening sets the device name the pick is saved under.
        let channel_pick = crate::state::current_channel_pick(state);
        OPENED_CHANNEL_PICK.with(|c| *c.borrow_mut() = channel_pick);
        Opened::Yes
    }

    /// Closes the mic and opens it again, for a changed format. The caller holds a
    /// [`Turn`].
    pub async fn reopen(&self, state: &AppState) -> Opened {
        let stops = stop_count();
        self.close(state).await;
        if stop_count() != stops {
            return Opened::Stopped;
        }
        self.open(state).await
    }

    /// Whether the Channels setting (or a USB device's channel pick), "Max sample rate" or
    /// "Max bit depth" has changed since this mic was opened. They are fixed when the mic
    /// opens, so a change needs a reopen.
    pub fn format_changed(&self, state: &AppState) -> bool {
        OPENED_CHANNEL_MODE.with(|m| m.get()) != state.mic.channel_mode().get_untracked()
            || (matches!(self, MicBackend::RawUsb | MicBackend::Cpal)
                && (OPENED_LIMITS.get() != mic_limits(state)
                    || OPENED_CHANNEL_PICK
                        .with(|c| *c.borrow() != crate::state::current_channel_pick(state))))
    }

    /// Close the mic unconditionally. The caller holds a [`Turn`].
    pub async fn close(&self, state: &AppState) {
        match self {
            MicBackend::Browser => close_web(state),
            MicBackend::Cpal => close_cpal(state).await,
            MicBackend::RawUsb => close_usb(state).await,
            MicBackend::WebUsb => webusb_mic::close(state),
        }
    }

    /// Signal the backend to start recording. For browser mode and WebUSB this
    /// is a no-op because their callbacks are already accumulating samples.
    /// On mobile Tauri, acquires a ContentResolver fd for direct shared storage
    /// write, except for a "To memory" recording. For a native mic, gives the
    /// place of the recording's first frame among the frames the pull loop
    /// reads (counted in `NATIVE_STREAM_FRAMES`), when the native side says it.
    pub async fn start_recording(&self, state: &AppState) -> Result<Option<u64>, String> {
        let command = match self {
            MicBackend::Browser => {
                WEB_MIC.with(|m| {
                    if let Some(mic) = m.borrow().as_ref() {
                        mic.capture.recording_begins();
                    }
                });
                return Ok(None);
            }
            MicBackend::WebUsb => return Ok(None),
            MicBackend::Cpal => "mic_start_recording",
            MicBackend::RawUsb => "usb_start_recording",
        };
        let to_memory = begins_to_memory(state);
        let fd = shared_fd_for_recording(state, to_memory).await;
        let args = build_start_recording_args(state, fd, to_memory);
        let answer = tauri_invoke_with_args(command, &args).await?;
        // The recording has started: an answer without the place only means
        // that it is not known.
        Ok(
            serde_wasm_bindgen::from_value::<oversample_ipc::mic::RecordingStarted>(answer)
                .ok()
                .and_then(|started| started.first_frame),
        )
    }

    /// Stop recording and return the result. The sound is from `web`
    /// ([`stopped_web_sound`]) for the browser's mics. For native modes, calls the
    /// Tauri command.
    pub async fn stop_recording(
        &self,
        state: &AppState,
        web: Option<StoppedWebSound>,
    ) -> StopResult {
        match self {
            MicBackend::Browser | MicBackend::WebUsb => {
                crate::live_state::recording_off(state);
                state.mic.samples_recorded().set(0);
                match web {
                    Some(web) => web.finish(state).await,
                    None => StopResult::Empty,
                }
            }
            MicBackend::Cpal => stop_native_recording(state, RecordingSource::Cpal).await,
            MicBackend::RawUsb => stop_native_recording(state, RecordingSource::Usb).await,
        }
    }

    /// Enable or disable live listening. For browser mode this is a no-op
    /// (the callback that gets the sound checks the signal). For cpal, issues
    /// the `mic_set_listening` command. For USB, no backend command needed.
    pub async fn set_listening(&self, _state: &AppState, enabled: bool) {
        match self {
            MicBackend::Browser | MicBackend::WebUsb => { /* callback checks hearing_live */ }
            MicBackend::Cpal => {
                let _ = tauri_invoke_args(
                    "mic_set_listening",
                    &oversample_ipc::mic::SetListeningArgs { listening: enabled },
                )
                .await;
            }
            MicBackend::RawUsb => { /* USB streams continuously once open */ }
        }
    }
}
