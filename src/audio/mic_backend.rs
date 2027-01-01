//! Backend-specific microphone operations.
//!
//! Abstracts the mic backends (Browser/Web Audio, cpal/Tauri native, Raw USB,
//! WebUSB) behind the `MicBackend` enum (defined in `state`) with uniform
//! open/close/record/listen methods. All thread-local state for each backend
//! lives here, except the WebUSB connection, which is in `webusb_mic`.

use super::long_recording::{self, StoredRecording, StoredSound};
use super::web_capture::{BlockFor, Capture, Rest};
use super::webusb_mic;
use crate::audio::playback::{apply_gain, snapshot_params};
use crate::audio::streaming_playback::{apply_filters, live_mover, LiveHet, PlaybackParams};
use crate::dsp::band_shift::{BandMoves, LiveBandMover};
use crate::dsp::pitch_shift::pitch_shift_realtime;
use crate::dsp::zc_divide::{zc_divide_with_level, ClickLevel};
use crate::state::store_fields::*;
use crate::state::{AppState, ChannelMode, MicBackend, PlaybackMode};
use crate::tauri_bridge::{
    tauri_invoke_args, tauri_invoke_no_args, tauri_invoke_typed_args, tauri_invoke_typed_no_args,
    tauri_invoke_with_args,
};
use leptos::prelude::*;
use oversample_core::audio::channel_labels::{
    channel_labels, device_channel_labels, ChannelLabels,
};
use oversample_core::audio::live_schedule::{plan_live_schedule, DEFAULT_MAX_LOOKAHEAD_SECS};
use oversample_core::audio::stereo::{mix_stereo, split_stereo};
use oversample_core::audio::wav::WavWriteFormat;
use oversample_ipc::mic::RecordingSource;
use std::cell::{Cell, RefCell};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::AudioContext;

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
fn build_start_recording_args(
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

// ── Thread-local state: Web Audio mode ──────────────────────────────────

thread_local! {
    static WEB_MIC: RefCell<Option<WebMic>> = const { RefCell::new(None) };
    /// Mono mix of the browser mic, for the live waterfall and mono recordings.
    static MIC_BUFFER: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// Interleaved L/R copy of the same audio as MIC_BUFFER, for stereo recordings.
    /// Empty for a mono mic; otherwise twice the length of MIC_BUFFER.
    static MIC_STEREO_BUFFER: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// Where MIC_BUFFER has silence in place of sound lost over USB (WebUSB mic).
    static WEB_LOST: RefCell<LostSpans> = const { RefCell::new(LostSpans(Vec::new())) };
    /// The recording being made from the web live buffers, once it is long: they
    /// then have only its newest sound.
    static STORED: RefCell<Option<StoredRecording>> = const { RefCell::new(None) };
}

/// The browser mic while it is open.
struct WebMic {
    capture: Capture,
    /// Also `HET_CTX`: live sound is played in it.
    ctx: AudioContext,
    stream: web_sys::MediaStream,
    /// Analysers on the left and right channels of a stereo mic, for the Stereo
    /// image tab. They can be read every animation frame, where
    /// MIC_STEREO_BUFFER grows by one block at a time (every 80 ms). None for a
    /// mono mic.
    analysers: Option<(web_sys::AnalyserNode, web_sys::AnalyserNode)>,
}

impl WebMic {
    /// Lets go of the mic. A stopped recording gets the end of its sound first.
    fn close(self) {
        self.capture.close();
        if self.capture.is_awaited() {
            wasm_bindgen_futures::spawn_local(async move {
                // Ends after the waits that began before it.
                self.capture.rest().await;
                self.let_go();
            });
        } else {
            self.let_go();
        }
    }

    fn let_go(self) {
        stop_tracks(&self.stream);
        if let Some((left, right)) = &self.analysers {
            let _ = left.disconnect();
            let _ = right.disconnect();
        }
        let _ = self.ctx.close();
    }
}

// ── Thread-local state: Native mode (shared by cpal AND USB) ────────────

thread_local! {
    /// Whether a native mic (cpal or USB) is currently open.
    static NATIVE_MIC_OPEN: RefCell<Option<NativeMode>> = const { RefCell::new(None) };
    /// The name that the cpal mic was opened with. `None` for "System default".
    static CPAL_OPENED_WITH: RefCell<Option<String>> = const { RefCell::new(None) };
    /// AudioContext for HET playback (output only, no mic input).
    static HET_CTX: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
    /// Whether a refused live-playback buffer has been logged, so the log
    /// gets one line and not one per chunk.
    static BUFFER_REFUSED_LOGGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Next scheduled playback time for HET audio buffers (the schedule cursor).
    static HET_NEXT_TIME: RefCell<f64> = const { RefCell::new(0.0) };
    /// Scheduled live-playback sources paired with their scheduled end time, so
    /// `stop_het_playback` can stop them instantly on Stop / skip-ahead and we
    /// can prune ended ones. Without this, already-scheduled buffers keep
    /// sounding for seconds after the user presses Stop.
    static HET_SOURCES: RefCell<Vec<(web_sys::AudioBufferSourceNode, f64)>> = const { RefCell::new(Vec::new()) };
    /// Count of skip-ahead (dropped-backlog) events since last read — a coarse
    /// signal that live playback is being throttled (e.g. app backgrounded).
    static HET_SKIP_COUNT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Generation counter for the native audio pull loop. Bumped each time a
    /// loop starts (on mic open) so any stale loop from a prior open exits.
    static NATIVE_PULL_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Accumulated recording samples on the frontend for native modes (cpal/USB).
    static NATIVE_REC_BUFFER: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// Frames pulled from the native mic since its pull loop began, also those
    /// not kept. The native side counts the same frames
    /// (`RecordingBuffer::queued_frames`).
    static NATIVE_STREAM_FRAMES: Cell<u64> = const { Cell::new(0) };
    /// The place among those frames of the first frame put in NATIVE_REC_BUFFER
    /// since it was cleared: time 0 of the live view. `None` until one is put
    /// in.
    static NATIVE_BUFFER_START: Cell<Option<u64>> = const { Cell::new(None) };
    /// Live DSP state for each channel, for every mic.
    static LIVE_DSP: RefCell<LiveDsp> = RefCell::new(new_live_dsp());
    /// Channels in each `mic_pull_audio` payload: 2 means interleaved L/R.
    static NATIVE_CHANNELS: std::cell::Cell<u16> = const { std::cell::Cell::new(1) };
    /// The most recent interleaved L/R of a stereo native mic, for the Stereo
    /// image tab. NATIVE_REC_BUFFER keeps only the mono mix. Holds at most
    /// NATIVE_STEREO_TAIL_SAMPLES.
    static NATIVE_STEREO_TAIL: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

thread_local! {
    /// The Channels setting the open mic was opened with.
    static OPENED_CHANNEL_MODE: std::cell::Cell<ChannelMode> = const { std::cell::Cell::new(ChannelMode::Mono) };
    /// The USB channel pick the open mic was opened with.
    static OPENED_CHANNEL_PICK: RefCell<crate::state::ChannelPick> = RefCell::new(Default::default());
}

thread_local! {
    /// The `mic-disconnected` subscription while a cpal mic is open. `close_cpal`
    /// drops it, which unsubscribes.
    static DISCONNECT_LISTENER: RefCell<Option<crate::tauri_bridge::TauriListener>> = const { RefCell::new(None) };
    /// Why the recording that is being stopped had to stop.
    static STOP_REASON: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Why the app stops a recording by itself, as the user was told. What the stop says
/// of missing sound then comes after it and does not replace it.
pub fn set_stop_reason(reason: Option<String>) {
    STOP_REASON.replace(reason);
}

// ── Thread-local state: USB-specific ────────────────────────────────────

thread_local! {
    /// The `usb-stream-error` subscription while a USB stream is open.
    /// `close_usb` drops it, which unsubscribes.
    static USB_ERROR_LISTENER: RefCell<Option<crate::tauri_bridge::TauriListener>> = const { RefCell::new(None) };
    /// The last `getUsbDeviceInfo` answer, by device name. Reused while a USB
    /// stream is open, since the query claims the device's audio interfaces.
    static USB_DEVICE_INFO: RefCell<Option<oversample_ipc::plugins::UsbDeviceInfoResult>> = const { RefCell::new(None) };
}

/// Which native mode is active (stored in NATIVE_MIC_OPEN).
#[derive(Clone, Copy, Debug, PartialEq)]
enum NativeMode {
    Cpal,
    Usb,
}

/// The silent parts of a live buffer that stand in for lost sound, as
/// (first frame, frames), in order.
struct LostSpans(Vec<(usize, usize)>);

impl LostSpans {
    /// The oldest `frames` frames were removed from the buffer.
    fn trim(&mut self, frames: usize) {
        self.0.retain_mut(|(start, len)| {
            let end = (*start + *len).saturating_sub(frames);
            *start = start.saturating_sub(frames);
            *len = end.saturating_sub(*start);
            *len > 0
        });
    }

    fn total_frames(&self) -> usize {
        self.0.iter().map(|(_, len)| len).sum()
    }

    /// Removes all, and gives how many frames they had.
    fn take_total(&mut self) -> usize {
        let total = self.total_frames();
        self.0.clear();
        total
    }
}

/// What the browser and WebUSB mics add to a recording's metadata.
#[derive(Default)]
pub struct WebRecordingMeta {
    /// WebUSB: the mic removes sound below this frequency.
    pub highpass_hz: Option<u32>,
    /// WebUSB: frames lost over USB, which are silent in the recording.
    pub lost_over_usb: usize,
    /// Browser: about how many seconds of sound the browser lost. They are cut
    /// out of the recording.
    pub lost_in_browser_secs: Option<f64>,
}

/// The sound of a browser or WebUSB recording that has just stopped.
pub struct StoppedWebSound {
    /// Mono mix of the sound that has reached the page. Empty for a long recording.
    samples: Vec<f32>,
    /// Interleaved L/R of the same sound. Empty for a mono mic.
    stereo: Vec<f32>,
    /// The same sound in the browser's storage. Of a long recording it is all there is.
    stored: Option<StoredSound>,
    /// The browser mic: the sound after it, which may still be on its way to the
    /// page.
    rest: Option<std::pin::Pin<Box<dyn std::future::Future<Output = Rest>>>>,
    sample_rate: u32,
    meta: WebRecordingMeta,
}

/// Takes the recording's sound out of the web live buffers. Called at the stop,
/// before anything is awaited: sound that comes after it is not in the
/// recording. `None` in the apps.
pub fn stopped_web_sound(state: &AppState) -> Option<StoppedWebSound> {
    if state.is_tauri {
        return None;
    }
    let mut meta = WebRecordingMeta {
        highpass_hz: webusb_mic::highpass_hz(),
        ..Default::default()
    };
    if meta.highpass_hz.is_some() {
        // The newest audio, less than one chunk.
        let (interleaved, channels) = webusb_mic::take_pending();
        store_web_audio(&interleaved, channels);
    }
    let rest = WEB_MIC.with(|m| {
        let rest = m.borrow().as_ref()?.capture.rest();
        Some(Box::pin(rest) as std::pin::Pin<Box<dyn std::future::Future<Output = Rest>>>)
    });
    let (mut samples, mut stereo) = take_web_buffers();
    meta.lost_over_usb = WEB_LOST.with(|l| l.borrow_mut().take_total());
    let stored = STORED.take().or_else(|| {
        let store = !samples.is_empty() && crate::opfs_audio::has_storage();
        store.then(|| new_stored_recording(state, samples.len(), stereo.len()))
    });
    let stored = stored.map(|stored| stored.stop(&samples, &stereo));
    if let Some(long) = stored.as_ref().filter(|stored| stored.is_long()) {
        (samples, stereo) = Default::default();
        meta.lost_over_usb += long.lost();
    }
    Some(StoppedWebSound {
        samples,
        stereo,
        stored,
        rest,
        sample_rate: state.mic.sample_rate().get_untracked(),
        meta,
    })
}

impl StoppedWebSound {
    /// Waits for the end of the sound, and gives the recording.
    pub async fn finish(self, state: &AppState) -> StopResult {
        let Self {
            mut samples,
            mut stereo,
            mut stored,
            rest,
            sample_rate,
            mut meta,
        } = self;
        let rest = match rest {
            Some(rest) => rest.await,
            None => Rest::default(),
        };
        if let Some(stored) = &mut stored {
            stored.add(&rest.samples, rest.channels);
        }
        meta.lost_in_browser_secs = rest.lost_secs;
        if let Some(secs) = rest.lost_secs {
            state.show_error_toast(lost_sound_text(secs, false, state.is_mobile_platform));
        }
        let copy = match stored {
            Some(long) if long.is_long() => {
                log::info!("Long recording stopped: {:.2} s", long.duration_secs());
                return StopResult::Long(long, meta);
            }
            stored => stored,
        };
        if rest.channels == 2 {
            let (left, right) = split_stereo(&rest.samples);
            samples.extend(mix_stereo(&left, &right));
            stereo.extend_from_slice(&rest.samples);
        } else {
            samples.extend_from_slice(&rest.samples);
        }
        if samples.is_empty() || sample_rate == 0 {
            log::warn!("No samples recorded (web)");
            return StopResult::Empty;
        }
        log::info!(
            "Recording stopped: {} samples ({:.2}s at {} Hz)",
            samples.len(),
            samples.len() as f64 / sample_rate as f64,
            sample_rate
        );
        // A length mismatch means something else fed MIC_BUFFER (the synthetic
        // test signal), so only the mono mix is complete.
        let interleaved = (stereo.len() == samples.len() * 2).then_some(stereo);
        StopResult::Samples {
            samples,
            interleaved,
            copy,
            sample_rate,
            meta,
        }
    }
}

/// The recording that is being made is long: the live buffers have only its newest
/// sound.
pub fn recording_is_long() -> bool {
    STORED.with(|s| s.borrow().as_ref().is_some_and(StoredRecording::is_long))
}

/// Frames at the start of the web live buffers that may be removed during a
/// recording, because they are in pieces of a long recording. `None` when there is
/// no long recording.
pub fn long_frames_in_buffers() -> Option<usize> {
    STORED.with(|s| {
        let stored = s.borrow();
        let long = stored.as_ref().filter(|stored| stored.is_long());
        long.map(StoredRecording::in_buffers)
    })
}

/// The long recording that is being made, as a WAV file with the sound so far.
pub fn long_recording_so_far(name: &str) -> Option<Result<web_sys::File, String>> {
    let file = |long: &StoredRecording| {
        MIC_BUFFER.with(|mono| {
            MIC_STEREO_BUFFER
                .with(|stereo| long.so_far(&mono.borrow(), &stereo.borrow(), name))
        })
    };
    STORED.with(|s| s.borrow().as_ref().filter(|s| s.is_long()).map(file))
}

/// A stopped browser recording waits for the end of its sound.
fn web_sound_awaited() -> bool {
    WEB_MIC.with(|m| m.borrow().as_ref().is_some_and(|m| m.capture.is_awaited()))
}

/// The mono mix and the interleaved L/R in the web live buffers, which are then
/// empty.
fn take_web_buffers() -> (Vec<f32>, Vec<f32>) {
    let samples = MIC_BUFFER.with(|buf| std::mem::take(&mut *buf.borrow_mut()));
    let stereo = MIC_STEREO_BUFFER.with(|buf| std::mem::take(&mut *buf.borrow_mut()));
    (samples, stereo)
}

/// What the user is told about a recording that lacks about `secs` seconds of its
/// sound. `mic_stopped`: the mic had stopped sending sound before the end.
fn lost_sound_text(secs: f64, mic_stopped: bool, on_phone: bool) -> String {
    let cause = match (mic_stopped, on_phone) {
        (true, _) => "The mic may have been disconnected.",
        (false, true) => "This can happen when the phone is busy or locked.",
        (false, false) => "This can happen when the computer is busy or asleep.",
    };
    format!("{} {cause}", missing_text(secs))
}

fn missing_text(secs: f64) -> String {
    format!("About {secs:.1} s of sound is missing from this recording.")
}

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

// ── Live listen DSP dispatch ──────────────────────────────────────────

/// Length kept in NATIVE_STEREO_TAIL: 96,000 frames, which is 0.25 s at
/// 384 kHz and 2 s at 48 kHz.
const NATIVE_STEREO_TAIL_SAMPLES: usize = 2 * 96_000;

/// Length of audio the browser mic's analysers hold for the Stereo image tab.
const LIVE_ANALYSER_SECS: f64 = 0.05;

/// Shown when Channels is set to Stereo but the mic has one channel.
const MIC_IS_MONO_MESSAGE: &str =
    "The live mic and recordings will be mono: this mic has 1 channel.";

/// Crossfade length (samples) between consecutive output chunks to
/// eliminate any residual boundary discontinuity after overlap-save.
const LISTEN_CROSSFADE: usize = 256;
/// Samples of earlier audio the pitch shifter is given before each new live
/// chunk: 8 grains, by which its grains have lined up with each other.
const PS_LISTEN_WARMUP: usize = 2048;

/// How many recent input samples to prepend to each chunk before applying
/// the bandpass/EQ filter. The IIR filters are stateless across calls, so
/// without warmup the per-chunk transients click at chunk boundaries.
const FILTER_WARMUP_SAMPLES: usize = 1024;

/// Persistent state for live pitch shift and the live filter.
struct ListenDspState {
    /// The newest input samples: the last chunk and the
    /// [`PS_LISTEN_WARMUP`] samples before it.
    context: Vec<f32>,
    /// Tail of the previous returned chunk, used for crossfade.
    prev_tail: Vec<f32>,
    /// Recent input samples kept around to seed the IIR bandpass filter
    /// at the start of each chunk so its transient settles before the
    /// audible portion. Up to FILTER_WARMUP_SAMPLES long.
    filter_tail: Vec<f32>,
    /// Highest input sample level since listening started: live ZC
    /// compresses its clicks below it, as file playback does below the
    /// file's peak.
    zc_peak: f32,
}

impl ListenDspState {
    const fn new() -> Self {
        Self {
            context: Vec::new(),
            prev_tail: Vec::new(),
            filter_tail: Vec::new(),
            zc_peak: 0.0,
        }
    }

    fn clear(&mut self) {
        self.context.clear();
        self.prev_tail.clear();
        self.filter_tail.clear();
        self.zc_peak = 0.0;
    }
}

/// Stateful live DSP for one channel. Heterodyne oscillators and filters, and
/// the pitch shifter's earlier samples, all carry over between chunks, so each channel
/// needs its own or the channels would feed into each other.
struct LiveChannelDsp {
    het: LiveHet,
    listen: ListenDspState,
    /// Raises or lowers the PS output. None while the offset is 0.
    offset: Option<LiveBandMover>,
}

impl LiveChannelDsp {
    fn new() -> Self {
        Self {
            het: LiveHet::new(),
            listen: ListenDspState::new(),
            offset: None,
        }
    }

    fn reset(&mut self) {
        self.het.reset();
        self.listen.clear();
        self.offset = None;
    }
}

/// Left and right DSP state. Mono output uses only the first entry.
type LiveDsp = [LiveChannelDsp; 2];

fn new_live_dsp() -> LiveDsp {
    [LiveChannelDsp::new(), LiveChannelDsp::new()]
}

fn reset_live_dsp() {
    LIVE_DSP.with(|d| d.borrow_mut().iter_mut().for_each(LiveChannelDsp::reset));
}

/// Apply the bandpass/EQ filter step with warmup-tail continuity so IIR
/// transients don't click at chunk boundaries. Returns input unchanged when
/// no filter is active.
fn apply_live_filter(
    input: &[f32],
    sample_rate: u32,
    params: &PlaybackParams,
    dsp_state: &mut ListenDspState,
) -> Vec<f32> {
    // Fast path: no filter / notch / spectral subtraction enabled at all.
    if !params.filter_enabled && !params.notch_enabled && !params.noise_reduce_enabled {
        // Still update the warmup tail in case the filter gets enabled later.
        let take = input.len().min(FILTER_WARMUP_SAMPLES);
        dsp_state.filter_tail = input[input.len() - take..].to_vec();
        return input.to_vec();
    }

    let warmup_len = dsp_state.filter_tail.len().min(FILTER_WARMUP_SAMPLES);
    let mut buf = Vec::with_capacity(warmup_len + input.len());
    if warmup_len > 0 {
        let start = dsp_state.filter_tail.len() - warmup_len;
        buf.extend_from_slice(&dsp_state.filter_tail[start..]);
    }
    buf.extend_from_slice(input);

    let filtered = apply_filters(&buf, sample_rate, params);

    // Save the new tail (raw input, not filtered — we want the IIR transient
    // recomputed with each chunk's actual recent past).
    let take = input.len().min(FILTER_WARMUP_SAMPLES);
    dsp_state.filter_tail = input[input.len() - take..].to_vec();

    if filtered.len() > warmup_len {
        filtered[warmup_len..].to_vec()
    } else {
        filtered
    }
}

/// Pitch shift one chunk of live audio by `factor`, continuing from the
/// chunks before it (kept in `dsp_state`). Used by PS, and by the other modes
/// when a pitch shift is added to them.
fn listen_pitch_shift(
    dsp_state: &mut ListenDspState,
    new_samples: &[f32],
    factor: crate::dsp::pitch_shift::PitchFactor,
) -> Vec<f32> {
    // The pitch shifter's cost grows with the audio it is given and
    // it needs only a few grains before the new samples, so it gets
    // the new samples and PS_LISTEN_WARMUP before them.
    dsp_state.context.extend_from_slice(new_samples);
    let needed = new_samples.len() + PS_LISTEN_WARMUP;
    if dsp_state.context.len() > needed {
        let excess = dsp_state.context.len() - needed;
        dsp_state.context.drain(..excess);
    }
    let full_output = pitch_shift_realtime(&dsp_state.context, factor);

    // Keep the output for the new samples
    let chunk_len = new_samples.len();
    let extracted = if full_output.len() >= chunk_len {
        &full_output[full_output.len() - chunk_len..]
    } else {
        &full_output[..]
    };
    let mut result = extracted.to_vec();

    // Crossfade start of this chunk with end of previous chunk
    let fade = LISTEN_CROSSFADE
        .min(result.len())
        .min(dsp_state.prev_tail.len());
    for i in 0..fade {
        let t = i as f32 / fade as f32; // 0→1
        result[i] = dsp_state.prev_tail[i] * (1.0 - t) + result[i] * t;
    }

    // Save tail of current result for next crossfade
    dsp_state.prev_tail.clear();
    let tail_start = result.len().saturating_sub(LISTEN_CROSSFADE);
    dsp_state.prev_tail.extend_from_slice(&result[tail_start..]);

    result
}

/// One buffer of one input channel through the filters and the playback mode,
/// for one output channel, or for left and right (`sides` 1 or 2).
///
/// Reads everything from the unified HFR signals via `params`. Live audio
/// can't be slowed down, so a time expansion is left out (the UI shows a toast
/// when TE is selected during live listening).
fn process_live_mode(
    input: &[f32],
    sample_rate: u32,
    channel_dsp: &mut LiveChannelDsp,
    params: &PlaybackParams,
    sides: usize,
) -> Vec<Vec<f32>> {
    let filtered = apply_live_filter(input, sample_rate, params, &mut channel_dsp.listen);
    match params.mode {
        PlaybackMode::Heterodyne => channel_dsp
            .het
            .process(&filtered, sample_rate, params, sides),
        PlaybackMode::ZeroCrossing => {
            let dsp_state = &mut channel_dsp.listen;
            let input_peak = input.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            dsp_state.zc_peak = dsp_state.zc_peak.max(input_peak);
            let out = zc_divide_with_level(
                &filtered,
                sample_rate,
                params.zc_factor as u32,
                params.filter_enabled,
                params.zc_lowest_bat_hz,
                ClickLevel::playback(dsp_state.zc_peak),
            );
            vec![out; sides]
        }
        PlaybackMode::Normal | PlaybackMode::TimeExpansion | PlaybackMode::PitchShift => {
            vec![filtered; sides]
        }
    }
}

/// The rest of the live pipeline for one output channel: the pitch shift, the
/// PS offset and the gain.
fn finish_live_output(
    mut out: Vec<f32>,
    sample_rate: u32,
    channel_dsp: &mut LiveChannelDsp,
    params: &PlaybackParams,
) -> Vec<f32> {
    let pitch = params.pitch();
    let listen = &mut channel_dsp.listen;
    if pitch.is_bypass() {
        listen.context.clear();
        listen.prev_tail.clear();
    } else {
        out = listen_pitch_shift(listen, &out, pitch);
    }
    let offset = params.offset_hz();
    if offset == 0.0 {
        channel_dsp.offset = None;
    } else {
        out = live_mover(&mut channel_dsp.offset, sample_rate, 1)
            .process(&out, &BandMoves::whole(offset, sample_rate))
            .remove(0);
    }
    // Live monitoring gain — separate from playback gain so the user can
    // tune live volume independently. AGC/AutoPeak don't apply here (no
    // file to scan, and a live AGC pass would be a future feature).
    apply_gain(&mut out, params.live_gain_db);
    out
}

/// Run each input channel through the live DSP using that channel's own state.
/// One input gives left and right when the mode makes them
/// ([`PlaybackParams::makes_stereo`]), and two inputs are then mixed first.
/// `mute_output` gives silence (the "Mic warm-up / Ready" state).
fn process_live_channels(
    inputs: &[&[f32]],
    sample_rate: u32,
    dsp: &mut LiveDsp,
    params: &PlaybackParams,
    mute_output: bool,
) -> Vec<Vec<f32>> {
    if mute_output {
        dsp.iter_mut().for_each(LiveChannelDsp::reset);
        return inputs.iter().map(|input| vec![0.0; input.len()]).collect();
    }
    let outputs = if params.makes_stereo(sample_rate) {
        match *inputs {
            [left, right, ..] => {
                let mono = mix_stereo(left, right);
                process_live_mode(&mono, sample_rate, &mut dsp[0], params, 2)
            }
            [input] => process_live_mode(input, sample_rate, &mut dsp[0], params, 2),
            [] => Vec::new(),
        }
    } else {
        inputs
            .iter()
            .zip(dsp.iter_mut())
            .flat_map(|(input, d)| process_live_mode(input, sample_rate, d, params, 1))
            .collect()
    };
    outputs
        .into_iter()
        .zip(dsp.iter_mut())
        .map(|(out, d)| finish_live_output(out, sample_rate, d, params))
        .collect()
}

// ── Opens, closes and stops that overlap ────────────────────────────

/// The longest wait for an earlier open or close, in ms. One that has not ended
/// by then is not waited for, so that a call that never answers can't keep the
/// mic from opening again.
const TURN_WAIT_MS: i32 = 10_000;

/// The longest wait for a recording that is being saved, in ms. Android keeps
/// one shared-storage entry at a time, so a new recording has to wait.
const SAVE_WAIT_MS: f64 = 15.0 * 60_000.0;

/// The longest wait for the user's answer to a [`UsbQuestion`], in ms.
const USB_QUESTION_WAIT_MS: f64 = 15.0 * 60_000.0;

/// How long a save runs before the app says that it is saving, in ms.
const SAVE_NOTICE_MS: i32 = 1_000;

thread_local! {
    /// Settles when the last open or close in the queue has ended.
    static LAST_TURN: RefCell<Option<js_sys::Promise>> = const { RefCell::new(None) };
    /// When the save under way began (`Date.now`). `None`: nothing is saved now.
    static SAVE_BEGAN: Cell<Option<f64>> = const { Cell::new(None) };
    /// Goes up when a save begins and when it ends.
    static SAVE_CHANGES: Cell<u32> = const { Cell::new(0) };
    /// When the open [`UsbQuestion`] began (`Date.now`).
    static USB_ASKED: Cell<Option<f64>> = const { Cell::new(None) };
    /// Goes up when a [`UsbQuestion`] begins and when it ends.
    static USB_QUESTION_CHANGES: Cell<u32> = const { Cell::new(0) };
    /// See [`stop_count`].
    static STOP_COUNT: Cell<u32> = const { Cell::new(0) };
}

/// Held while a native mic opens or closes, until it is dropped. Both take
/// several calls to the native side, and a close that overlaps an open would
/// close the mic that the open has just made. Empty in the browser when there is no queue.
pub struct Turn(Option<js_sys::Function>);

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(done) = &self.0 {
            let _ = done.call0(&JsValue::NULL);
        }
    }
}

/// Waits for its turn to open or close a native mic. The place in the queue is
/// taken at the call, before the future runs. Ends after `TURN_WAIT_MS` at the
/// latest, not counting the time in which a recording was being saved or Android
/// asked the user about a USB mic. In the
/// browser a closed mic is gone at once (`webusb_mic` waits for its device by
/// itself), so there is a queue only while a recording is made or waits for the
/// end of its sound.
pub fn queue_turn(state: &AppState) -> impl std::future::Future<Output = Turn> + 'static {
    let queued = state.is_tauri || state.recording_now_untracked() || web_sound_awaited();
    let place = queued.then(|| {
        let mut done = None;
        let ended = js_sys::Promise::new(&mut |resolve, _| done = Some(resolve));
        let before = LAST_TURN.with(|t| t.borrow_mut().replace(ended));
        (before, Turn(done))
    });
    async move {
        let Some((before, turn)) = place else {
            return Turn(None);
        };
        if let Some(before) = before {
            loop {
                let changes = || (SAVE_CHANGES.get(), USB_QUESTION_CHANGES.get());
                let at_first = changes();
                let limit = js_sys::Promise::new(&mut |resolve, _| {
                    let _ = window().set_timeout_with_callback_and_timeout_and_arguments_1(
                        &resolve,
                        TURN_WAIT_MS,
                        &JsValue::TRUE,
                    );
                });
                let first = js_sys::Promise::race(&js_sys::Array::of2(&before, &limit));
                let timed_out = JsFuture::from(first).await.is_ok_and(|v| v.is_truthy());
                // With a save or a question in that time, the turns before this
                // one may have waited for it too: they get the whole limit again.
                if !timed_out || !(is_saving() || is_asking_about_usb() || changes() != at_first) {
                    break;
                }
            }
        }
        turn
    }
}

/// Held while a native mic's recording is stopped and saved, until it is
/// dropped. A turn that waits behind it waits for the whole save.
pub struct Save {
    state: AppState,
    /// `SAVE_CHANGES` when it began.
    number: u32,
}

/// Counts a save as begun. A save that takes longer than `SAVE_NOTICE_MS` shows
/// "Saving recording…" until it ends.
pub fn begin_save(state: &AppState) -> Save {
    let state = *state;
    let number = SAVE_CHANGES.get().wrapping_add(1);
    SAVE_CHANGES.set(number);
    SAVE_BEGAN.set(Some(js_sys::Date::now()));
    wasm_bindgen_futures::spawn_local(async move {
        crate::web_util::sleep_ms(SAVE_NOTICE_MS).await;
        if SAVE_CHANGES.get() == number {
            state.mic.slow_save().set(true);
        }
    });
    Save { state, number }
}

impl Drop for Save {
    fn drop(&mut self) {
        // A later save has begun when this one took longer than `SAVE_WAIT_MS`.
        if SAVE_CHANGES.get() != self.number {
            return;
        }
        SAVE_CHANGES.set(self.number.wrapping_add(1));
        SAVE_BEGAN.set(None);
        self.state.mic.slow_save().set(false);
    }
}

/// Held while Android asks the user for permission to use a USB mic. A turn that
/// waits behind it waits for the answer. Otherwise both would open the mic when the
/// user allows it, and the second would close the first one's connection.
struct UsbQuestion;

impl UsbQuestion {
    fn begin() -> Self {
        USB_QUESTION_CHANGES.set(USB_QUESTION_CHANGES.get().wrapping_add(1));
        USB_ASKED.set(Some(js_sys::Date::now()));
        Self
    }
}

impl Drop for UsbQuestion {
    fn drop(&mut self) {
        USB_QUESTION_CHANGES.set(USB_QUESTION_CHANGES.get().wrapping_add(1));
        USB_ASKED.set(None);
    }
}

/// Whether a [`UsbQuestion`] is open, for `USB_QUESTION_WAIT_MS` at most.
fn is_asking_about_usb() -> bool {
    USB_ASKED
        .get()
        .is_some_and(|asked| js_sys::Date::now() - asked < USB_QUESTION_WAIT_MS)
}

/// Whether a recording is being saved, for `SAVE_WAIT_MS` at most.
pub(super) fn is_saving() -> bool {
    SAVE_BEGAN
        .get()
        .is_some_and(|began| js_sys::Date::now() - began < SAVE_WAIT_MS)
}

/// How often the mic has been told to stop and close. An open that finds this
/// changed was stopped while it waited for a permission or a device. A press of Monitor or
/// Record doesn't read this: `microphone::starts` says whether it goes on.
pub(super) fn stop_count() -> u32 {
    STOP_COUNT.get()
}

/// Counts a stop: an open under way ends with no mic.
pub(super) fn note_stop() {
    STOP_COUNT.set(STOP_COUNT.get().wrapping_add(1));
}

/// A microphone stream that is let go of when dropped, unless it is kept.
struct NewStream(Option<web_sys::MediaStream>);

impl NewStream {
    fn keep(mut self) -> Option<web_sys::MediaStream> {
        self.0.take()
    }
}

impl Drop for NewStream {
    fn drop(&mut self) {
        if let Some(stream) = &self.0 {
            stop_tracks(stream);
        }
    }
}

fn stop_tracks(stream: &web_sys::MediaStream) {
    for track in stream.get_tracks() {
        if let Ok(track) = track.dyn_into::<web_sys::MediaStreamTrack>() {
            track.stop();
        }
    }
}

// ── Public API on MicBackend ─────────────────────────────────────────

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
        // Opening sets the device name the pick is saved under.
        let channel_pick = crate::state::current_channel_pick(state);
        OPENED_CHANNEL_PICK.with(|c| *c.borrow_mut() = channel_pick);
        Opened::Yes
    }

    /// Closes the mic and opens it again, for a changed Channels setting. The caller holds
    /// a [`Turn`].
    pub async fn reopen(&self, state: &AppState) -> Opened {
        let stops = stop_count();
        self.close(state).await;
        if stop_count() != stops {
            return Opened::Stopped;
        }
        self.open(state).await
    }

    /// Whether the Channels setting (or a USB device's channel pick) has changed
    /// since this mic was opened. The channels are fixed when the mic opens, so a
    /// change needs a reopen.
    pub fn channel_mode_changed(&self, state: &AppState) -> bool {
        OPENED_CHANNEL_MODE.with(|m| m.get()) != state.mic.channel_mode().get_untracked()
            || (matches!(self, MicBackend::RawUsb | MicBackend::Cpal)
                && OPENED_CHANNEL_PICK
                    .with(|c| *c.borrow() != crate::state::current_channel_pick(state)))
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

// ── Public helpers ──────────────────────────────────────────────────────

thread_local! {
    /// Absolute sample index of the live capture ring's first sample — i.e. the
    /// total samples trimmed off the front so far. The live processing loop keeps
    /// this in sync with its hop-aligned trims, letting the waveform map ring
    /// samples to absolute positions WITHOUT the (lagging, fluctuating) waterfall
    /// processed clock — which otherwise made the live waveform jump.
    static LIVE_RING_BASE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Set the live ring's absolute base sample index (see [`live_ring_base`]).
pub fn set_live_ring_base(base: u64) {
    LIVE_RING_BASE.with(|c| c.set(base));
}

/// Absolute sample index of the live capture ring's first sample.
pub fn live_ring_base() -> u64 {
    LIVE_RING_BASE.with(|c| c.get())
}

/// The place of the first frame in the live buffer since it was cleared, among
/// the frames read from the native mic since its pull loop began. `None` in
/// the browser, and before a frame is put in.
pub fn native_buffer_start() -> Option<u64> {
    NATIVE_BUFFER_START.get()
}

/// The end of the live buffer, in the live view's seconds.
pub fn live_buffer_end_secs(state: &AppState) -> f64 {
    let rate = state.mic.sample_rate().get_untracked();
    if rate == 0 {
        return 0.0;
    }
    let len = with_live_samples(state.is_tauri, |s| s.len()) as u64;
    (live_ring_base() + len) as f64 / f64::from(rate)
}

/// Empties the live buffer (the ring the live waveform reads) of the native
/// mics or of the browser's.
pub fn clear_live_ring(is_tauri: bool) {
    if is_tauri {
        clear_native_buffers();
    } else {
        clear_web_buffers();
    }
}

fn clear_native_buffers() {
    NATIVE_REC_BUFFER.with(|buf| buf.borrow_mut().clear());
    NATIVE_STEREO_TAIL.with(|buf| buf.borrow_mut().clear());
    NATIVE_BUFFER_START.set(None);
}

/// Borrow the live recording buffer and call `f` with a reference to the samples.
/// Works for both web (MIC_BUFFER) and Tauri (NATIVE_REC_BUFFER) modes.
pub fn with_live_samples<R>(is_tauri: bool, f: impl FnOnce(&[f32]) -> R) -> R {
    if is_tauri {
        NATIVE_REC_BUFFER.with(|buf| f(&buf.borrow()))
    } else {
        MIC_BUFFER.with(|buf| f(&buf.borrow()))
    }
}

/// Whether the live mic's audio has separate left and right channels. False
/// for a mono mic, and when the Channels setting is Mono.
pub fn live_input_is_stereo(is_tauri: bool) -> bool {
    if is_tauri {
        return NATIVE_CHANNELS.with(|c| c.get()) == 2;
    }
    // A stereo browser mic fills both buffers. Before the first audio
    // arrives both are empty, and the setting the mic was opened with is the
    // best answer there is.
    let has_stereo = MIC_STEREO_BUFFER.with(|buf| !buf.borrow().is_empty());
    let has_mono = MIC_BUFFER.with(|buf| !buf.borrow().is_empty());
    has_stereo || (!has_mono && OPENED_CHANNEL_MODE.with(|m| m.get()) == ChannelMode::Stereo)
}

/// The last `frames` frames of the live mic's left and right channels, or
/// fewer when fewer are available. Both are empty when the live audio is mono.
pub fn live_stereo_tail(is_tauri: bool, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let from_interleaved = |buf: &RefCell<Vec<f32>>| {
        let buf = buf.borrow();
        let whole = buf.len() - buf.len() % 2;
        buf[whole.saturating_sub(frames * 2)..whole]
            .chunks_exact(2)
            .map(|frame| (frame[0], frame[1]))
            .unzip()
    };
    if is_tauri {
        return NATIVE_STEREO_TAIL.with(from_interleaved);
    }
    // Both analysers are read in one task, so they hold the same frames.
    let from_analysers = WEB_MIC.with(|m| {
        let mic = m.borrow();
        let analysers = mic.as_ref().and_then(|m| m.analysers.as_ref());
        analysers.map(|(left, right)| {
            let read = |node: &web_sys::AnalyserNode| {
                let mut samples = vec![0.0f32; node.fft_size() as usize];
                node.get_float_time_domain_data(&mut samples);
                samples.split_off(samples.len().saturating_sub(frames))
            };
            (read(left), read(right))
        })
    });
    from_analysers.unwrap_or_else(|| MIC_STEREO_BUFFER.with(from_interleaved))
}

/// Connects an analyser to each channel of a stereo mic `source`, long enough
/// to hold `LIVE_ANALYSER_SECS` of audio. `None` when the browser refuses a
/// node; the Stereo image tab then reads MIC_STEREO_BUFFER.
fn connect_live_analysers(
    ctx: &AudioContext,
    source: &web_sys::MediaStreamAudioSourceNode,
) -> Option<(web_sys::AnalyserNode, web_sys::AnalyserNode)> {
    let wanted = (ctx.sample_rate() as f64 * LIVE_ANALYSER_SECS) as u32;
    // An analyser holds a power of two frames, 32768 at most.
    let fft_size = wanted.next_power_of_two().clamp(2048, 32768);
    let splitter = ctx.create_channel_splitter_with_number_of_outputs(2).ok()?;
    source.connect_with_audio_node(&splitter).ok()?;
    let analyser = |output: u32| {
        let node = ctx.create_analyser().ok()?;
        node.set_fft_size(fft_size);
        splitter
            .connect_with_audio_node_and_output(&node, output)
            .ok()?;
        Some(node)
    };
    Some((analyser(0)?, analyser(1)?))
}

/// Borrow the live recording buffer mutably (e.g. for circular-buffer trimming).
pub fn with_live_samples_mut<R>(is_tauri: bool, f: impl FnOnce(&mut Vec<f32>) -> R) -> R {
    if is_tauri {
        NATIVE_REC_BUFFER.with(|buf| f(&mut buf.borrow_mut()))
    } else {
        MIC_BUFFER.with(|buf| f(&mut buf.borrow_mut()))
    }
}

/// Drop `frames` of the oldest audio from the live recording buffer.
pub fn trim_live_samples(is_tauri: bool, frames: usize) {
    if is_tauri {
        NATIVE_REC_BUFFER.with(|buf| {
            buf.borrow_mut().drain(..frames);
        });
    } else {
        MIC_BUFFER.with(|buf| trim_front(&mut buf.borrow_mut(), frames));
        MIC_STEREO_BUFFER.with(|buf| {
            let mut buf = buf.borrow_mut();
            let stereo_samples = (frames * 2).min(buf.len());
            trim_front(&mut buf, stereo_samples);
        });
        let lost = WEB_LOST.with(|l| {
            let mut spans = l.borrow_mut();
            let before = spans.total_frames();
            spans.trim(frames);
            before - spans.total_frames()
        });
        STORED.with(|l| {
            if let Some(long) = l.borrow_mut().as_mut() {
                long.note_trim(frames, lost);
            }
        });
    }
}

/// Removes the oldest `n` samples. A buffer that was much larger, before a recording
/// got long, gives its memory back.
fn trim_front(buf: &mut Vec<f32>, n: usize) {
    buf.drain(..n);
    if buf.capacity() > buf.len() * 3 {
        buf.shrink_to(buf.len() * 2);
    }
}

/// True for the error of a command that did its work and whose answer the page
/// could not read ([`tauri_invoke_typed_args`]).
fn is_unreadable_answer(error: &str) -> bool {
    error.starts_with("Failed to deserialize")
}

/// Stops a cpal or USB recording. Returns when the native side has saved its
/// file, or has its samples ready for a "To memory" recording.
async fn stop_native_recording(state: &AppState, source: RecordingSource) -> StopResult {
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

fn clear_web_buffers() {
    MIC_BUFFER.with(|buf| buf.borrow_mut().clear());
    MIC_STEREO_BUFFER.with(|buf| buf.borrow_mut().clear());
    WEB_LOST.with(|l| l.borrow_mut().0.clear());
    STORED.take();
}

// ── ContentResolver fd-passing (mobile) ─────────────────────────────────

/// Whether the recording that starts now is "To memory". Read once at record
/// start, and kept in `MicState::last_to_memory`: the Record menu can be
/// changed while recording.
fn begins_to_memory(state: &AppState) -> bool {
    let to_memory =
        state.playback.record_mode().get_untracked() == crate::state::RecordMode::ToMemory;
    state.mic.last_to_memory().set(to_memory);
    to_memory
}

/// The shared-storage fd to record into: none for a "To memory" recording,
/// which writes no file, so no MediaStore entry is made for it.
async fn shared_fd_for_recording(state: &AppState, to_memory: bool) -> Option<i32> {
    if to_memory {
        state.mic.pending_shared_uri().set(None);
        return None;
    }
    try_create_shared_fd(state).await
}

/// On mobile Tauri, ask the MediaStore plugin to create a pending recording entry
/// and return the raw POSIX fd. Returns `None` on non-mobile, or if the call fails.
async fn try_create_shared_fd(state: &AppState) -> Option<i32> {
    if !state.is_mobile_app() {
        return None;
    }
    // Build filename from the live file if available, otherwise generate one
    let filename = state
        .live_index_untracked()
        .and_then(|idx| {
            state
                .library
                .files()
                .with_untracked(|f| f.get(idx).map(|f| f.name.clone()))
        })
        .unwrap_or_else(crate::audio::live_recording::generate_recording_name);

    match create_shared_entry(filename.clone()).await {
        Ok(result) => {
            log::info!(
                "Got shared storage fd={} uri={} for {}",
                result.fd,
                result.uri,
                filename
            );
            // Keep the content:// URI so the finalizer can read the saved file
            // back for display (the recording lives only in public storage).
            state.mic.pending_shared_uri().set(Some(result.uri));
            Some(result.fd)
        }
        Err(e) => {
            log::warn!(
                "createRecordingEntry failed (will fall back to internal storage): {}",
                e
            );
            state.mic.pending_shared_uri().set(None);
            None
        }
    }
}

/// A new MediaStore entry for a recording, which stays hidden until
/// [`finalize_shared_entry`].
pub(crate) struct SharedEntry {
    /// What the native side writes the file through, and closes.
    pub fd: i32,
    pub uri: String,
    /// The folder in shared storage, for the user.
    pub folder: String,
}

/// Makes a [`SharedEntry`]. On an error, the message is one for the user.
pub(crate) async fn create_shared_entry(filename: String) -> Result<SharedEntry, String> {
    let args = oversample_ipc::plugins::CreateRecordingEntryArgs { filename };
    // Android 8 and 9: the first answer can be that the user has just allowed
    // storage access, with no entry made.
    for _ in 0..2 {
        let made: oversample_ipc::plugins::CreateRecordingEntryResult =
            tauri_invoke_typed_args("plugin:media-store|createRecordingEntry", &args)
                .await
                .map_err(|e| crate::tauri_bridge::command_error_message(&e))?;
        if let Some(fd) = made.fd {
            return Ok(SharedEntry {
                fd,
                uri: made.uri,
                folder: made.folder,
            });
        }
    }
    Err("Storage permission denied".to_string())
}

/// After a stop: make the recording's MediaStore entry `uri` visible when the
/// recording was written to it, and delete the entry when it was not. `kept_part`:
/// the native side's own copy, which it keeps for recovery until the entry is
/// visible. Returns false when that copy will be recovered.
async fn finish_shared_entry(
    uri: Option<String>,
    saved_path: &str,
    kept_part: Option<String>,
) -> bool {
    if !saved_path.starts_with("shared://") {
        cancel_shared_entry(uri).await;
        return true;
    }
    let visible = finalize_shared_entry(uri.unwrap_or_default()).await;
    let done = visible || kept_part.is_none();
    if let Some(part) = kept_part.filter(|_| visible) {
        #[derive(serde::Serialize)]
        struct Args {
            part: String,
        }
        let args = Args { part };
        if let Err(e) = tauri_invoke_args("shared_copy_is_visible", &args).await {
            log::warn!("shared_copy_is_visible failed: {e}");
        }
    }
    done
}

/// Tell the MediaStore plugin to finalize (set IS_PENDING=0) the recording entry.
/// Returns whether the recording is now visible in shared storage.
pub(crate) async fn finalize_shared_entry(uri: String) -> bool {
    use oversample_ipc::plugins::{FinalizeRecordingEntryResult, RecordingEntryArgs};
    match tauri_invoke_typed_args::<_, FinalizeRecordingEntryResult>(
        "plugin:media-store|finalizeRecordingEntry",
        &RecordingEntryArgs { uri },
    )
    .await
    {
        Ok(result) => result.ok,
        Err(e) => {
            log::warn!("finalizeRecordingEntry failed: {}", e);
            false
        }
    }
}

/// Takes the recording's MediaStore entry out of the app's state, so that only
/// the caller finishes or deletes it.
pub(crate) fn take_shared_uri(state: &AppState) -> Option<String> {
    let uri = state.mic.pending_shared_uri().get_untracked();
    if uri.is_some() {
        state.mic.pending_shared_uri().set(None);
    }
    uri
}

/// Delete a recording's MediaStore entry that nothing was written to, or only a
/// part. Does nothing without an entry.
pub(crate) async fn cancel_shared_entry(uri: Option<String>) {
    let Some(uri) = uri else {
        return;
    };
    let args = oversample_ipc::plugins::RecordingEntryArgs { uri };
    match tauri_invoke_args("plugin:media-store|cancelRecordingEntry", &args).await {
        Ok(_) => log::info!("Cancelled pending shared storage entry"),
        Err(e) => log::warn!("cancelRecordingEntry failed: {}", e),
    }
}

// ── Shared native helpers (used by both cpal and USB) ───────────────────

/// Create and resume the HET playback AudioContext, resetting the scheduling state.
pub(super) async fn setup_het_context(state: &AppState) -> bool {
    let het_ctx = match AudioContext::new() {
        Ok(c) => c,
        Err(e) => {
            log::error!("Failed to create HET AudioContext: {:?}", e);
            state
                .status
                .message()
                .set(Some("Failed to initialize audio output".into()));
            return false;
        }
    };
    if let Ok(promise) = het_ctx.resume() {
        let _ = JsFuture::from(promise).await;
    }
    use_het_context(het_ctx);
    true
}

/// Live sound is played in `ctx` from now on.
fn use_het_context(ctx: AudioContext) {
    HET_CTX.with(|c| *c.borrow_mut() = Some(ctx));
    HET_NEXT_TIME.with(|t| *t.borrow_mut() = 0.0);
    HET_SOURCES.with(|s| s.borrow_mut().clear());
    reset_live_dsp();
}

/// Stop and drop all tracked live-playback sources. Does not touch the schedule
/// cursor — used internally by the skip-ahead path (which resets the cursor via
/// the normal scheduling math) and by `stop_het_playback`.
// `AudioBufferSourceNode::stop_with_when` is marked deprecated in web-sys (the
// canonical method lives on the AudioScheduledSourceNode parent), but it's the
// available binding and works; the parallel `start_with_when` we already use is
// not flagged. Allow it rather than pulling in another web-sys feature.
#[allow(deprecated)]
fn stop_het_sources() {
    HET_SOURCES.with(|sources| {
        for (source, _end) in sources.borrow_mut().drain(..) {
            // `when = 0` is in the past, so playback stops immediately.
            let _ = source.stop_with_when(0.0);
            let _ = source.disconnect();
        }
    });
}

/// Stop all scheduled live playback immediately and reset the schedule cursor.
/// Call on every stop/disable path and at each listen start so a previous
/// session's backlog can neither keep sounding nor carry over into a new one.
pub fn stop_het_playback() {
    stop_het_sources();
    HET_NEXT_TIME.with(|t| *t.borrow_mut() = 0.0);
}

/// Resume the live-playback (HET) and browser-mic AudioContexts if the OS
/// suspended or interrupted them (e.g. after the app was backgrounded). Safe to
/// call when they're already running or absent.
pub fn resume_playback_context() {
    HET_CTX.with(|c| {
        if let Some(ctx) = c.borrow().as_ref() {
            if ctx.state() != web_sys::AudioContextState::Running {
                let _ = ctx.resume();
            }
        }
    });
}

/// Read and reset the live-playback skip-ahead counter. A nonzero value means
/// playback fell behind and had to drop a backlog (throttling signal).
pub fn take_het_skip_count() -> u32 {
    HET_SKIP_COUNT.with(|c| {
        let n = c.get();
        c.set(0);
        n
    })
}

/// Current time of the live-playback (HET) AudioContext, if one exists. The
/// background watchdog compares this across a hide/show interval to tell whether
/// audible output kept advancing (vs. the OS having suspended the context).
pub fn het_context_time() -> Option<f64> {
    HET_CTX.with(|c| c.borrow().as_ref().map(|ctx| ctx.current_time()))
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

/// Put audio from the browser or WebUSB mic in the web live buffers, which the
/// live view and recordings read. `interleaved` is L/R when `channels` is 2.
fn store_web_audio(interleaved: &[f32], channels: u16) {
    MIC_BUFFER.with(|buf| {
        let mut buf = buf.borrow_mut();
        if channels == 2 {
            let (left, right) = split_stereo(interleaved);
            buf.extend(mix_stereo(&left, &right));
            MIC_STEREO_BUFFER.with(|s| s.borrow_mut().extend_from_slice(interleaved));
        } else {
            buf.extend_from_slice(interleaved);
        }
    });
}

/// One chunk from the browser or WebUSB mic while listening or recording: store
/// it and, while listening, play it.
pub(super) fn process_web_chunk(state: &AppState, interleaved: &[f32], channels: u16) {
    store_web_audio(interleaved, channels);
    if state.recording_now_untracked() {
        store_recording(state);
        let before = STORED.with(|l| l.borrow().as_ref().map_or(0, StoredRecording::trimmed));
        let frames = MIC_BUFFER.with(|buf| buf.borrow().len());
        state.mic.samples_recorded().set(before + frames as u64);
    }
    play_web_chunk(state, interleaved, channels);
}

/// The format of the recording's file. `mono`, `stereo`: samples in the web live
/// buffers.
fn web_format(state: &AppState, mono: usize, stereo: usize) -> WavWriteFormat {
    let channels = if stereo == mono * 2 { 2 } else { 1 };
    WavWriteFormat::for_f32_samples(
        state.mic.sample_rate().get_untracked(),
        channels,
        state.mic.bits_per_sample().get_untracked(),
        state.mic.is_float().get_untracked(),
    )
}

/// The recording whose sound so far is in the web live buffers.
fn new_stored_recording(state: &AppState, mono: usize, stereo: usize) -> StoredRecording {
    let fmt = web_format(state, mono, stereo);
    let about = crate::audio::live_recording::about_recording(state, &fmt, mono);
    StoredRecording::new(about)
}

/// Hands the recording's sound over to be stored, from when there is enough for a
/// piece. Without storage: from when the recording is long, and its pieces stay in
/// memory.
fn store_recording(state: &AppState) {
    let mono = MIC_BUFFER.with(|buf| buf.borrow().len());
    let stereo = MIC_STEREO_BUFFER.with(|buf| buf.borrow().len());
    let is_long = long_recording::is_long((mono + stereo) * 4);
    let has_piece = || {
        crate::opfs_audio::has_storage()
            && mono >= long_recording::piece_frames(&web_format(state, mono, stereo))
    };
    STORED.with(|s| {
        let mut stored = s.borrow_mut();
        if stored.is_none() && (is_long || has_piece()) {
            *stored = Some(new_stored_recording(state, mono, stereo));
        }
        let Some(stored) = stored.as_mut() else {
            return;
        };
        if is_long {
            stored.set_long();
        }
        MIC_BUFFER.with(|mono| {
            MIC_STEREO_BUFFER
                .with(|stereo| stored.hand_over(*state, &mono.borrow(), &stereo.borrow()))
        });
    });
    // The live loop removes the sound that has been handed over. It ends when the
    // recording's entry is closed.
    if state.live_entry_untracked().is_none() {
        let kept = long_recording::kept_frames(state.mic.sample_rate().get_untracked());
        let extra = long_frames_in_buffers().map_or(0, |n| n.min(mono.saturating_sub(kept)));
        if extra >= kept {
            trim_live_samples(false, extra);
        }
    }
}

/// While listening, play one chunk from the browser or WebUSB mic.
fn play_web_chunk(state: &AppState, interleaved: &[f32], channels: u16) {
    if channels == 2 {
        let (left, right) = split_stereo(interleaved);
        play_live_chunk(state, &[&left, &right]);
    } else {
        play_live_chunk(state, &[interleaved]);
    }
}

/// Put silence in the web live buffers for `frames` frames that were lost over
/// USB, so that the times after them stay right. Nothing is added at the start
/// of an empty buffer: a recording starts with its first sound.
pub(super) fn store_lost_web_audio(frames: usize, channels: u16) {
    let start = MIC_BUFFER.with(|buf| buf.borrow().len());
    if start == 0 || frames == 0 {
        return;
    }
    WEB_LOST.with(|l| l.borrow_mut().0.push((start, frames)));
    store_web_audio(&vec![0.0; frames * channels as usize], channels);
}

/// While listening, run one chunk of mic audio (one slice for each channel)
/// through the live DSP and schedule it in the HET context.
fn play_live_chunk(state_cb: &AppState, inputs: &[&[f32]]) {
    if state_cb.hearing_live_untracked() && !inputs[0].is_empty() {
        let sr = state_cb.mic.sample_rate().get_untracked();
        let params = snapshot_params(state_cb, None, sr);
        let mute = state_cb.mic.mute_output().get_untracked()
            || crate::birds_heard::is_playing();
        let out_channels = LIVE_DSP
            .with(|d| process_live_channels(inputs, sr, &mut d.borrow_mut(), &params, mute));

        // Schedule playback via AudioBuffer with bounded look-ahead so a
        // backgrounded-then-resumed burst of queued chunks can't build a
        // multi-second backlog (which would lag real time and keep sounding
        // after Stop). See `plan_live_schedule`.
        let out_len = out_channels[0].len();
        HET_CTX.with(|ctx_cell| {
            let ctx_ref = ctx_cell.borrow();
            let Some(ctx) = ctx_ref.as_ref() else { return };

            // If the OS suspended/interrupted the context (e.g. the app was
            // backgrounded), its clock is frozen — scheduling against it would
            // pile up and never play. Kick a resume and drop this chunk;
            // subsequent chunks schedule normally once it's running again.
            if ctx.state() != web_sys::AudioContextState::Running {
                let _ = ctx.resume();
                return;
            }

            let current_time = ctx.current_time();
            let next_time = HET_NEXT_TIME.with(|t| *t.borrow());
            let decision = plan_live_schedule(current_time, next_time, DEFAULT_MAX_LOOKAHEAD_SECS);

            if decision.dropped_backlog {
                // Fell behind (throttled): stop the stale scheduled tail so it
                // never sounds, jump to "now", and count the skip. Within a
                // synchronous burst the context clock is frozen, so sources
                // stopped before control returns never produce audio — the
                // audible result is "jump to the newest chunk ≈ now".
                stop_het_sources();
                HET_SKIP_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }

            let Ok(buffer) =
                ctx.create_buffer(out_channels.len() as u32, out_len as u32, sr as f32)
            else {
                // Without this the live sound would be missing with no sign why.
                if !BUFFER_REFUSED_LOGGED.with(|l| l.replace(true)) {
                    log::error!("Live listening: the browser refused an audio buffer at {sr} Hz");
                }
                return;
            };
            for (ch, samples) in out_channels.iter().enumerate() {
                let _ = buffer.copy_to_channel(samples, ch as i32);
            }
            let Ok(source) = ctx.create_buffer_source() else {
                return;
            };
            source.set_buffer(Some(&buffer));
            let _ = source.connect_with_audio_node(&ctx.destination());

            let start = decision.start;
            let _ = source.start_with_when(start);

            let duration = out_len as f64 / sr as f64;
            let end_time = start + duration;
            HET_NEXT_TIME.with(|t| *t.borrow_mut() = end_time);

            // Track the source so Stop can silence it instantly; drop refs to
            // ones that have already finished playing.
            HET_SOURCES.with(|sources| {
                let mut v = sources.borrow_mut();
                v.retain(|(_, end)| *end > current_time);
                v.push((source, end_time));
            });
        });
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
fn start_audio_pull_loop(state: AppState) {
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
pub(super) fn cleanup_webusb_state(state: &AppState) {
    if !state.live_picture_kept() {
        clear_web_buffers();
    }
    cleanup_native_state(state);
}

/// Clean up all native thread-local state (HET context, buffer). The buffer
/// and the live waterfall stay while a stopped recording's entry shows them
/// ([`AppState::live_picture_kept`]).
fn cleanup_native_state(state: &AppState) {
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

// ── Browser (Web Audio) backend ─────────────────────────────────────────

async fn open_web(state: &AppState) -> bool {
    if MicBackend::Browser.is_open() {
        return true;
    }
    let stops = stop_count();

    state.log_debug("info", "open_web: opening browser mic...");

    let window = match web_sys::window() {
        Some(w) => w,
        None => {
            state.log_debug("error", "open_web: no window object");
            return false;
        }
    };
    let navigator = window.navigator();
    let media_devices = match navigator.media_devices() {
        Ok(md) => md,
        Err(e) => {
            state.log_debug("error", format!("open_web: no media devices: {:?}", e));
            state
                .status
                .message()
                .set(Some("Microphone not available on this device".into()));
            return false;
        }
    };

    let constraints = web_sys::MediaStreamConstraints::new();
    let audio_opts = js_sys::Object::new();
    js_sys::Reflect::set(&audio_opts, &"echoCancellation".into(), &JsValue::FALSE).ok();
    js_sys::Reflect::set(&audio_opts, &"noiseSuppression".into(), &JsValue::FALSE).ok();
    js_sys::Reflect::set(&audio_opts, &"autoGainControl".into(), &JsValue::FALSE).ok();
    let stereo_requested = state.mic.channel_mode().get_untracked() == ChannelMode::Stereo;
    if stereo_requested {
        let ideal = js_sys::Object::new();
        js_sys::Reflect::set(&ideal, &"ideal".into(), &JsValue::from_f64(2.0)).ok();
        js_sys::Reflect::set(&audio_opts, &"channelCount".into(), &ideal.into()).ok();
    }
    // If a specific browser device was selected, constrain to that deviceId
    if let Some(device_id) = state.mic.selected_device().get_untracked() {
        if state.mic.backend().get_untracked() == Some(MicBackend::Browser) && !device_id.is_empty()
        {
            let exact = js_sys::Object::new();
            js_sys::Reflect::set(&exact, &"exact".into(), &JsValue::from_str(&device_id)).ok();
            js_sys::Reflect::set(&audio_opts, &"deviceId".into(), &exact.into()).ok();
        }
    }
    constraints.set_audio(&audio_opts.into());

    let promise = match media_devices.get_user_media_with_constraints(&constraints) {
        Ok(p) => p,
        Err(e) => {
            log::error!("getUserMedia failed: {:?}", e);
            state
                .status
                .message()
                .set(Some("Microphone not available".into()));
            return false;
        }
    };

    state.log_debug("info", "open_web: calling getUserMedia...");
    let stream_js = match JsFuture::from(promise).await {
        Ok(s) => {
            state.log_debug("info", "open_web: getUserMedia succeeded");
            s
        }
        Err(_) if stop_count() != stops => return false,
        Err(e) => {
            state.log_debug("error", format!("open_web: getUserMedia denied: {:?}", e));
            state
                .status
                .message()
                .set(Some("Microphone permission denied".into()));
            return false;
        }
    };

    let stream: web_sys::MediaStream = match stream_js.dyn_into() {
        Ok(s) => s,
        Err(_) => {
            log::error!("Failed to cast MediaStream");
            return false;
        }
    };
    // Not `stream.clone()`: that is JavaScript's `MediaStream.clone()`, which
    // makes a second stream that has to be stopped too.
    let new_stream = NewStream(Some(Clone::clone(&stream)));

    let ctx = match mic_audio_context(&stream) {
        Ok(c) => c,
        Err(e) => {
            log::error!("Failed to create AudioContext: {:?}", e);
            state
                .status
                .message()
                .set(Some("Failed to initialize audio".into()));
            return false;
        }
    };

    // A context that does not start would leave the mic open and silent.
    // If one at the browser's default rate does start, use that one.
    let ctx = match super::context::default_if_not_started(&ctx).await {
        Some(default_ctx) => {
            let _ = ctx.close();
            default_ctx
        }
        None => ctx,
    };

    // The waits above can be long: the browser asks for permission. This one is
    // dropped if the mic was stopped meanwhile, or opened by another press.
    if MicBackend::Browser.is_open() || stop_count() != stops {
        let _ = ctx.close();
        return MicBackend::Browser.is_open() && stop_count() == stops;
    }

    // Some browsers don't report a channel count, so only a reported 1 means mono.
    let stereo = stereo_requested && track_channel_count(&stream) != Some(1);
    let channels: u16 = if stereo { 2 } else { 1 };
    let opened = open_web_nodes(state, &ctx, &stream, channels).await;
    let already_open = MicBackend::Browser.is_open();
    let (source, capture) = match opened {
        Ok(nodes) if !already_open && stop_count() == stops => nodes,
        Ok(_) => {
            let _ = ctx.close();
            return already_open && stop_count() == stops;
        }
        Err(e) => {
            log::error!("Failed to read the microphone: {:?}", e);
            let _ = ctx.close();
            state
                .status
                .message()
                .set(Some("Failed to initialize audio".into()));
            return false;
        }
    };

    let sample_rate = ctx.sample_rate() as u32;
    state.mic.sample_rate().set(sample_rate);
    // Web Audio delivers 32-bit float samples; recordings keep them as float.
    state.mic.bits_per_sample().set(32);
    state.mic.is_float().set(true);
    // Only report a device name when the user explicitly selected a specific
    // device via the mic chooser (mic_selected_device is Some with a non-empty id).
    // "Browser default" and direct browser mode leave mic_device_name as None.
    let has_specific_device = state
        .mic
        .selected_device()
        .get_untracked()
        .as_ref()
        .is_some_and(|id| !id.is_empty());
    let dev_name = if has_specific_device {
        state
            .mic
            .device_info()
            .get_untracked()
            .map(|info| info.name.clone())
    } else {
        None
    };
    state.mic.device_name().set(dev_name);
    state.mic.manufacturer().set(None);
    state
        .mic
        .connection_type()
        .set(Some("Web Audio API".to_string()));
    if stereo_requested && !stereo {
        state.status.message().set(Some(MIC_IS_MONO_MESSAGE.into()));
    }
    let analysers = stereo
        .then(|| connect_live_analysers(&ctx, &source))
        .flatten();

    use_het_context(ctx.clone());
    let Some(stream) = new_stream.keep() else {
        return false;
    };
    WEB_MIC.with(|m| {
        *m.borrow_mut() = Some(WebMic {
            capture,
            ctx,
            stream,
            analysers,
        });
    });

    log::info!(
        "Web mic opened at {} Hz, {} channel(s)",
        sample_rate,
        channels
    );
    true
}

/// The nodes that read `stream`: its source, and the capture that gives each
/// block of sound to the live view, the recording and live listening.
async fn open_web_nodes(
    state: &AppState,
    ctx: &AudioContext,
    stream: &web_sys::MediaStream,
    channels: u16,
) -> Result<(web_sys::MediaStreamAudioSourceNode, Capture), JsValue> {
    let source = ctx.create_media_stream_source(stream)?;
    let state = *state;
    let on_block = move |samples: &[f32], whose: BlockFor| match whose {
        BlockFor::Live if state.sound_in_untracked() => {
            process_web_chunk(&state, samples, channels);
        }
        BlockFor::Live => {}
        BlockFor::StoppedRecording => play_web_chunk(&state, samples, channels),
    };
    let capture = Capture::new(ctx, &source, channels, on_block).await?;
    Ok((source, capture))
}

/// The channel count the browser reports for a capture stream's audio track.
/// A numeric field of the first audio track's `getSettings()`, if the browser reports it.
fn track_setting(stream: &web_sys::MediaStream, key: &str) -> Option<f64> {
    let track = stream.get_audio_tracks().get(0);
    let get_settings = js_sys::Reflect::get(&track, &"getSettings".into()).ok()?;
    let settings = get_settings
        .dyn_into::<js_sys::Function>()
        .ok()?
        .call0(&track)
        .ok()?;
    js_sys::Reflect::get(&settings, &key.into()).ok()?.as_f64()
}

fn track_channel_count(stream: &web_sys::MediaStream) -> Option<u32> {
    track_setting(stream, "channelCount").map(|n| n as u32)
}

/// An AudioContext running at the mic's own sample rate, so the browser doesn't
/// resample it (a default context runs at the output device's rate, often
/// 48 kHz, which would cut a bat mic's ultrasound). A mic above the highest
/// rate a context is asked for (384 kHz) gets a context at that rate, and the
/// browser resamples the mic to it. Falls back to the default rate when the
/// browser doesn't report the mic's rate or rejects it.
///
/// Everything after this reads the context's own rate, not the mic's: the
/// DSP, the live display and recordings all use `ctx.sample_rate()`.
fn mic_audio_context(stream: &web_sys::MediaStream) -> Result<AudioContext, JsValue> {
    match track_setting(stream, "sampleRate").filter(|r| *r > 0.0) {
        Some(rate) => super::context::new_context(rate as u32),
        None => AudioContext::new(),
    }
}

fn close_web(state: &AppState) {
    let mic = WEB_MIC.with(|m| m.borrow_mut().take());
    stop_het_playback();
    // The mic's own context, which closes with it.
    HET_CTX.with(|c| c.borrow_mut().take());
    if let Some(mic) = mic {
        mic.close();
    }

    reset_live_dsp();
    if !state.live_picture_kept() {
        clear_web_buffers();
        crate::canvas::live_waterfall::clear();
    }

    state.mic.samples_recorded().set(0);
    log::info!("Web mic closed");
}

// ── cpal (Tauri native) backend ─────────────────────────────────────────

async fn open_cpal(state: &AppState) -> bool {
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

async fn close_cpal(state: &AppState) {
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

// ── Raw USB backend ─────────────────────────────────────────────────────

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

async fn open_usb(state: &AppState) -> bool {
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

    // Mark open before starting the pull loop (see the cpal path).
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

/// A channel plan for a USB device with more than 2 channels, with the facts the
/// fallback message needs.
struct UsbPlan {
    plan: oversample_core::audio::usb_alt::UsbChannelPlan,
    /// Channels in the device's widest input setting.
    device_channels: u32,
    /// The rate the device will run at.
    rate: u32,
}

/// The device's input settings in the form the alt chooser takes.
fn usb_alts(
    dev: &oversample_ipc::plugins::UsbDeviceInfoResult,
) -> Vec<oversample_core::audio::usb_alt::UsbAlt> {
    dev.endpoints
        .iter()
        .filter(|e| e.address & 0x80 != 0)
        .map(|e| oversample_core::audio::usb_alt::UsbAlt {
            interface_number: e.interface_number.max(0) as u32,
            alternate_setting: e.alternate_setting.max(0) as u32,
            channels: e.channels.max(0) as u32,
            subslot_size: e.subslot_size.max(0) as u32,
            is_float: e.is_float,
            sample_rate: e.sample_rate.max(0) as u32,
            max_packet_size: e.max_packet_size.max(0) as u32,
            interval: e.interval.max(0) as u32,
        })
        .collect()
}

/// The setting and channels to stream from a device with more than 2 channels,
/// or `None` to leave the choice to the plugin (2 channels or fewer, or no
/// setting carries channels 1 and 2 at the rate).
fn usb_plan_for(
    dev: &oversample_ipc::plugins::UsbDeviceInfoResult,
    pick: &[u32],
    max_sample_rate: u32,
    max_bits: u32,
) -> Option<UsbPlan> {
    use oversample_core::audio::usb_alt::*;
    let alts = usb_alts(dev);
    let device_channels = usb_max_channels(&alts);
    if device_channels <= 2 {
        return None;
    }
    let listed: Vec<u32> = dev.sample_rates.iter().map(|&r| r.max(0) as u32).collect();
    let uac = dev.uac_version.max(0) as u32;
    let rate = usb_target_rate(max_sample_rate, uac, &listed);
    let plan = usb_channel_plan(&alts, uac, pick, rate, max_bits)?;
    Some(UsbPlan {
        plan,
        device_channels,
        rate,
    })
}

/// The channels to keep from a USB stream and whether they stay separate.
/// `picked` is the plan for a device with more than 2 channels: a pair is
/// stereo unless `averaged` (the user picked channels 1 and 2 averaged), one
/// channel mono. Without a plan, the decoder's default applies: a device
/// sending more than 2 channels records channels 1 and 2 in stereo, and a
/// 2-channel device follows the Mono/Stereo setting.
fn usb_stream_channels(
    picked: Option<&[u32]>,
    averaged: bool,
    num_channels: i32,
    stereo_requested: bool,
) -> (Vec<u32>, bool) {
    match picked {
        Some(p) => (p.to_vec(), p.len() == 2 && !averaged),
        None => (
            Vec::new(),
            num_channels > 2 || (stereo_requested && num_channels == 2),
        ),
    }
}

/// "Channels 5 and 6" or "Channel 5" for 0-based channels. On a device with
/// named channels: "Input 3 and 4 (USB channels 5 and 6)".
fn channel_names(picked: &[u32], labels: Option<&ChannelLabels>) -> String {
    let numbers = match picked {
        [a, b] => format!("hannels {} and {}", a + 1, b + 1),
        [a] => format!("hannel {}", a + 1),
        _ => return String::new(),
    };
    match labels.and_then(|l| l.pick(picked)) {
        Some(name) => format!("{name} (USB c{numbers})"),
        None => format!("C{numbers}"),
    }
}

/// The status message when the device's saved channel pick can't be used and
/// channels 1 and 2 are used instead. The saved pick is kept for next time.
/// The pick names a channel past `device_channels`, or else it is not
/// available at `rate` (USB devices, whose wider settings may lack a rate).
/// `labels` are the device's channel names, when it is a known device.
fn channel_fallback_message(
    saved: &[u32],
    device_channels: u32,
    rate: Option<u32>,
    averaged: bool,
    labels: Option<&ChannelLabels>,
) -> String {
    let saved_names = channel_names(saved, labels);
    let first_pair = match labels.and_then(|l| l.pair(0, 1)) {
        Some(name) => name.to_string(),
        None => "channels 1 and 2".to_string(),
    };
    let used = if averaged {
        format!("Using {first_pair} averaged (mono).")
    } else {
        format!("Using {first_pair} (stereo).")
    };
    match rate {
        Some(rate) if saved.iter().all(|&c| c < device_channels) => format!(
            "{saved_names} not available at {} on this device. {used}",
            crate::format_units::sample_rate_khz(rate)
        ),
        _ => format!(
            "{saved_names} not available: this device has {device_channels} channels. {used}"
        ),
    }
}

/// The connected USB device's descriptors (`getUsbDeviceInfo`), also setting
/// `usb_device_channels`. The plugin is asked once per plugged-in device: the
/// query opens the device and claims its audio interfaces, so the answer is
/// kept until the device is unplugged. `None` when the query fails (no
/// permission, or an older plugin).
pub async fn query_usb_device_info(
    state: &AppState,
    device_name: &str,
) -> Option<oversample_ipc::plugins::UsbDeviceInfoResult> {
    let cached = USB_DEVICE_INFO.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|d| d.device_name == device_name)
            .cloned()
    });
    if cached.is_some() || NATIVE_MIC_OPEN.with(|o| *o.borrow() == Some(NativeMode::Usb)) {
        return cached;
    }
    let dev = match tauri_invoke_typed_args::<_, oversample_ipc::plugins::UsbDeviceInfoResult>(
        "plugin:usb-audio|getUsbDeviceInfo",
        &oversample_ipc::plugins::UsbDeviceNameArgs {
            device_name: device_name.to_string(),
        },
    )
    .await
    {
        Ok(d) => d,
        Err(e) => {
            state.log_debug("warn", format!("getUsbDeviceInfo failed: {e}"));
            return None;
        }
    };
    let channels = oversample_core::audio::usb_alt::usb_max_channels(&usb_alts(&dev));
    state.mic.usb_device_channels().set(channels);
    if !dev.channel_names.is_empty() {
        state.log_debug(
            "info",
            format!("USB channel names: {}", dev.channel_names.join(", ")),
        );
    }
    state.mic.usb_channel_names().set(dev.channel_names.clone());
    let report = dev.x8_report.as_deref().and_then(|bytes| {
        match oversample_core::audio::x8_report::parse_x8_report(bytes) {
            Ok(r) => {
                state.log_debug("info", format!("X8 input report: {r:?}"));
                Some(r)
            }
            Err(e) => {
                state.log_debug("warn", format!("X8 input report not read: {e:?}"));
                None
            }
        }
    });
    state.mic.usb_x8_report().set(report);
    USB_DEVICE_INFO.with(|c| *c.borrow_mut() = Some(dev.clone()));
    Some(dev)
}

/// Ask the connected USB device again for its channel names and, on a patched
/// X8, its input report, and show them if they changed. They change when the
/// user changes an input's source or phantom power on the device. Called when
/// the mic menu opens its Channels row. Unlike `query_usb_device_info` this
/// claims no interface, so it also runs while the device is streaming.
///
/// Nothing is asked of a device that gave neither names nor a report when it
/// was plugged in, so a stock X8 and other devices never get these requests
/// again. A reply with a different number of names, or without a report, is a
/// failed read: what is shown stays.
pub async fn refresh_usb_input_state(state: &AppState) {
    let Some(device_name) = USB_DEVICE_INFO.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|d| !d.channel_names.is_empty() || d.x8_report.is_some())
            .map(|d| d.device_name.clone())
    }) else {
        return;
    };
    let fresh = match tauri_invoke_typed_args::<_, oversample_ipc::plugins::UsbInputStateResult>(
        "plugin:usb-audio|getUsbInputState",
        &oversample_ipc::plugins::UsbDeviceNameArgs {
            device_name: device_name.clone(),
        },
    )
    .await
    {
        Ok(s) => s,
        Err(e) => {
            state.log_debug("warn", format!("getUsbInputState failed: {e}"));
            return;
        }
    };
    // The device may have been unplugged, or another plugged in, meanwhile.
    let changed = USB_DEVICE_INFO.with(|c| {
        let mut c = c.borrow_mut();
        let dev = c.as_mut().filter(|d| d.device_name == device_name)?;
        let mut names = None;
        if fresh.channel_names.len() == dev.channel_names.len()
            && fresh.channel_names != dev.channel_names
        {
            dev.channel_names = fresh.channel_names.clone();
            names = Some(fresh.channel_names);
        }
        let mut report = None;
        if fresh.x8_report.is_some() && fresh.x8_report != dev.x8_report {
            dev.x8_report = fresh.x8_report.clone();
            report = fresh.x8_report;
        }
        Some((names, report))
    });
    let Some((names, report)) = changed else {
        return;
    };
    if let Some(names) = names {
        state.log_debug(
            "info",
            format!("USB channel names now: {}", names.join(", ")),
        );
        state.mic.usb_channel_names().set(names);
    }
    if let Some(Ok(r)) = report
        .as_deref()
        .map(oversample_core::audio::x8_report::parse_x8_report)
    {
        state.log_debug("info", format!("X8 input report now: {r:?}"));
        state.mic.usb_x8_report().set(Some(r));
    }
}

/// Forget the descriptors of the USB device at `device_name`, which was unplugged. Those
/// of another device stay.
pub fn forget_usb_device_info(state: &AppState, device_name: &str) {
    let is_other = USB_DEVICE_INFO.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|d| !device_name.is_empty() && d.device_name != device_name)
    });
    if is_other {
        return;
    }
    USB_DEVICE_INFO.with(|c| *c.borrow_mut() = None);
    state.mic.usb_device_channels().set(0);
    state.mic.usb_channel_names().set(Vec::new());
    state.mic.usb_x8_report().set(None);
}

async fn close_usb(state: &AppState) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::pitch_shift::PitchFactor;
    use crate::state::GainMode;

    const SAMPLE_RATE: u32 = 192_000;
    const CHUNK: usize = 4096;

    #[test]
    fn missing_sound_is_told_with_its_length_and_likely_cause() {
        assert_eq!(
            lost_sound_text(1.52, false, false),
            "About 1.5 s of sound is missing from this recording. \
             This can happen when the computer is busy or asleep."
        );
        assert_eq!(
            lost_sound_text(0.3, false, true),
            "About 0.3 s of sound is missing from this recording. \
             This can happen when the phone is busy or locked."
        );
        assert_eq!(
            lost_sound_text(12.0, true, false),
            "About 12.0 s of sound is missing from this recording. \
             The mic may have been disconnected."
        );
    }

    fn params(mode: PlaybackMode) -> PlaybackParams {
        PlaybackParams {
            het_freq: 40_000.0,
            het_cutoff: 15_000.0,
            zc_factor: 8.0,
            zc_lowest_bat_hz: crate::dsp::ultrasonic::DEFAULT_LOWEST_BAT_HZ,
            gain_mode: GainMode::Off,
            ..PlaybackParams::preview(mode, 10.0, PitchFactor::down(10.0), None, 0.0)
        }
    }

    fn tone(freq: f64, start: usize, len: usize) -> Vec<f32> {
        (start..start + len)
            .map(|i| {
                let t = i as f64 / SAMPLE_RATE as f64;
                (0.5 * (std::f64::consts::TAU * freq * t).sin()) as f32
            })
            .collect()
    }

    /// Runs `chunks` chunks of a tone through one channel on its own.
    fn run_mono(mode: PlaybackMode, freq: f64, chunks: usize) -> Vec<Vec<f32>> {
        let params = params(mode);
        let mut dsp = new_live_dsp();
        (0..chunks)
            .map(|c| {
                let input = tone(freq, c * CHUNK, CHUNK);
                let inputs: [&[f32]; 1] = [&input];
                process_live_channels(&inputs, SAMPLE_RATE, &mut dsp, &params, false).remove(0)
            })
            .collect()
    }

    /// The frequency of each output after a 48 kHz tone has been heard live
    /// for a while, and its level (RMS).
    fn heard_live(params: &PlaybackParams, freq: f64) -> Vec<(f64, f64)> {
        let mut dsp = new_live_dsp();
        let mut outs: Vec<Vec<f32>> = Vec::new();
        for c in 0..12 {
            let input = tone(freq, c * CHUNK, CHUNK);
            let got = process_live_channels(&[&input], SAMPLE_RATE, &mut dsp, params, false);
            outs.resize(got.len(), Vec::new());
            for (out, got) in outs.iter_mut().zip(got) {
                assert_eq!(got.len(), CHUNK);
                out.extend(got);
            }
        }
        outs.iter()
            .map(|out| {
                let rest = &out[CHUNK * 4..];
                let crossings = rest
                    .windows(2)
                    .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                    .count();
                let power: f64 = rest.iter().map(|v| (*v as f64).powi(2)).sum();
                (
                    crossings as f64 / 2.0 * SAMPLE_RATE as f64 / rest.len() as f64,
                    (power / rest.len() as f64).sqrt(),
                )
            })
            .collect()
    }

    /// Live HET at 40 kHz turns a 48 kHz tone into 8 kHz, and a pitch shift of
    /// 2 brings it to 4 kHz.
    #[test]
    fn live_het_output_can_be_pitch_shifted() {
        for (factor, heard) in [(1.0, 8_000.0), (2.0, 4_000.0)] {
            let params = PlaybackParams {
                after: crate::after_mode::AfterMode {
                    pitch: PitchFactor::from_signed(factor),
                    te: 1.0,
                },
                ..params(PlaybackMode::Heterodyne)
            };
            let out = heard_live(&params, 48_000.0);
            assert_eq!(out.len(), 1);
            assert!((out[0].0 - heard).abs() < 300.0, "{factor}: {out:?}");
        }
    }

    #[test]
    fn the_ps_offset_raises_or_lowers_live_audio() {
        for (offset, heard) in [(2_000.0, 6_800.0), (-2_000.0, 2_800.0)] {
            let params = PlaybackParams {
                ps_offset_hz: offset,
                ..params(PlaybackMode::PitchShift)
            };
            let out = heard_live(&params, 48_000.0);
            assert!((out[0].0 - heard).abs() < 200.0, "{offset}: {out:?}");
        }
    }

    #[test]
    fn a_mono_mic_gives_left_and_right_with_the_comb_spread() {
        let params = PlaybackParams {
            ssb_comb_band: Some((16_000.0, 96_000.0)),
            het_comb: crate::dsp::heterodyne::CombTuning {
                left_to_right: true,
                ..Default::default()
            },
            ..params(PlaybackMode::Heterodyne)
        };
        // In the lowest band and in the highest.
        let low = heard_live(&params, 20_500.0);
        let high = heard_live(&params, 92_500.0);
        assert_eq!((low.len(), high.len()), (2, 2));
        assert!(low[0].1 > 100.0 * low[1].1, "{low:?}");
        assert!(high[1].1 > 100.0 * high[0].1, "{high:?}");
    }

    /// Runs two different tones through left and right. Each channel must come out
    /// exactly as it does when processed alone, which fails if the channels share
    /// any oscillator, filter or context state.
    fn assert_channels_independent(mode: PlaybackMode) {
        let chunks = 6;
        let (left_freq, right_freq) = (38_000.0, 44_000.0);
        let params = params(mode);
        let mut dsp = new_live_dsp();
        let mut left_out = Vec::new();
        let mut right_out = Vec::new();
        for c in 0..chunks {
            let left = tone(left_freq, c * CHUNK, CHUNK);
            let right = tone(right_freq, c * CHUNK, CHUNK);
            let inputs: [&[f32]; 2] = [&left, &right];
            let mut out = process_live_channels(&inputs, SAMPLE_RATE, &mut dsp, &params, false);
            right_out.push(out.remove(1));
            left_out.push(out.remove(0));
        }
        assert_eq!(left_out, run_mono(mode, left_freq, chunks), "left channel");
        assert_eq!(
            right_out,
            run_mono(mode, right_freq, chunks),
            "right channel"
        );
        assert_ne!(left_out, right_out);
        assert!(left_out[chunks - 1].iter().any(|s| s.abs() > 1e-3));
    }

    #[test]
    fn heterodyne_channels_are_independent() {
        assert_channels_independent(PlaybackMode::Heterodyne);
    }

    #[test]
    fn pitch_shift_channels_are_independent() {
        assert_channels_independent(PlaybackMode::PitchShift);
    }

    #[test]
    fn silence_on_one_channel_stays_silent() {
        let params = params(PlaybackMode::Heterodyne);
        let mut dsp = new_live_dsp();
        let left = tone(38_000.0, 0, CHUNK);
        let right = vec![0.0f32; CHUNK];
        let inputs: [&[f32]; 2] = [&left, &right];
        let out = process_live_channels(&inputs, SAMPLE_RATE, &mut dsp, &params, false);
        assert!(out[0].iter().any(|s| s.abs() > 1e-3));
        assert!(out[1].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn mono_input_uses_one_channel() {
        let out = run_mono(PlaybackMode::Heterodyne, 38_000.0, 1);
        assert_eq!(out[0].len(), CHUNK);
    }
}

#[cfg(test)]
mod lost_span_tests {
    use super::LostSpans;

    #[test]
    fn trimming_the_buffer_moves_and_cuts_the_lost_parts() {
        let mut lost = LostSpans(vec![(10, 5), (100, 20)]);
        assert_eq!(lost.total_frames(), 25);
        lost.trim(12);
        assert_eq!(lost.0, [(0, 3), (88, 20)]);
        lost.trim(3);
        assert_eq!(lost.0, [(85, 20)]);
        lost.trim(200);
        assert_eq!(lost.total_frames(), 0);
    }
}

#[cfg(test)]
mod usb_channel_tests {
    use super::{channel_fallback_message, usb_stream_channels};

    #[test]
    fn the_fallback_message_says_why_the_pick_is_not_used() {
        assert_eq!(
            channel_fallback_message(&[4, 5], 4, None, false, None),
            "Channels 5 and 6 not available: this device has 4 channels. Using channels 1 and 2 (stereo)."
        );
        assert_eq!(
            channel_fallback_message(&[6], 8, Some(384_000), false, None),
            "Channel 7 not available at 384\u{a0}kHz on this device. Using channels 1 and 2 (stereo)."
        );
        let x8 = super::channel_labels("Portacapture X8", 8);
        assert_eq!(
            channel_fallback_message(&[4, 5], 8, Some(384_000), false, x8.as_ref()),
            "Input 3 and 4 (USB channels 5 and 6) not available at 384\u{a0}kHz on this device. Using Mix L and R (stereo)."
        );
        // A patched X8 names each input's source.
        let names: Vec<String> = [
            "Mix L",
            "Mix R",
            "Input 1: INT MIC",
            "Input 2: INT MIC",
            "Input 3: EXT MIC",
            "Input 4: EXT MIC",
            "Input 5: LINE IN",
            "Input 6: EXT MIC",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let reported = super::device_channel_labels(&names, "Portacapture X8", 8);
        assert_eq!(
            channel_fallback_message(&[4, 5], 8, Some(384_000), true, reported.as_ref()),
            "Input 3 and 4: EXT MIC (USB channels 5 and 6) not available at 384\u{a0}kHz on this device. Using Mix L and R averaged (mono)."
        );
    }

    #[test]
    fn a_wide_device_records_its_pick_or_channels_1_and_2_in_stereo() {
        assert_eq!(
            usb_stream_channels(Some(&[4, 5]), false, 8, false),
            (vec![4, 5], true)
        );
        assert_eq!(
            usb_stream_channels(Some(&[0, 1]), false, 8, false),
            (vec![0, 1], true)
        );
        assert_eq!(
            usb_stream_channels(Some(&[6]), false, 8, true),
            (vec![6], false)
        );
        // No plan (the plugin chose the setting): channels 1 and 2 in stereo.
        assert_eq!(usb_stream_channels(None, false, 8, false), (vec![], true));
    }

    #[test]
    fn channels_1_and_2_averaged_record_one_channel() {
        assert_eq!(
            usb_stream_channels(Some(&[0, 1]), true, 8, true),
            (vec![0, 1], false)
        );
    }

    #[test]
    fn one_and_two_channel_devices_follow_the_mono_stereo_setting() {
        assert_eq!(usb_stream_channels(None, false, 2, true), (vec![], true));
        assert_eq!(usb_stream_channels(None, false, 2, false), (vec![], false));
        assert_eq!(usb_stream_channels(None, false, 1, true), (vec![], false));
    }
}
