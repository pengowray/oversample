//! The browser's mic, through Web Audio: opening and closing it.

use super::live_buffers::clear_web_buffers;
use super::live_output::{reset_live_dsp, stop_het_playback, use_het_context, HET_CTX};
use super::turns::stop_count;
use super::web_recording::{play_web_chunk, process_web_chunk};
use super::MIC_IS_MONO_MESSAGE;
use crate::audio::web_capture::{BlockFor, Capture};
use crate::state::store_fields::*;
use crate::state::{AppState, ChannelMode, MicBackend};
use leptos::prelude::*;
use std::cell::RefCell;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::AudioContext;

thread_local! {
    pub(super) static WEB_MIC: RefCell<Option<WebMic>> = const { RefCell::new(None) };
}

/// Length of audio the browser mic's analysers hold for the Stereo image tab.
const LIVE_ANALYSER_SECS: f64 = 0.05;

/// The browser mic while it is open.
pub(super) struct WebMic {
    pub(super) capture: Capture,
    /// Also `HET_CTX`: live sound is played in it.
    ctx: AudioContext,
    stream: web_sys::MediaStream,
    /// Analysers on the left and right channels of a stereo mic, for the Stereo
    /// image tab. They can be read every animation frame, where
    /// MIC_STEREO_BUFFER grows by one block at a time (every 80 ms). None for a
    /// mono mic.
    pub(super) analysers: Option<(web_sys::AnalyserNode, web_sys::AnalyserNode)>,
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

/// A stopped browser recording waits for the end of its sound.
pub(super) fn web_sound_awaited() -> bool {
    WEB_MIC.with(|m| m.borrow().as_ref().is_some_and(|m| m.capture.is_awaited()))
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

pub(super) async fn open_web(state: &AppState) -> bool {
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
    let ctx = match crate::audio::context::default_if_not_started(&ctx).await {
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
        Some(rate) => crate::audio::context::new_context(rate as u32),
        None => AudioContext::new(),
    }
}

pub(super) fn close_web(state: &AppState) {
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
