//! Recordings of the browser's and the WebUSB mic: each chunk of sound as it comes in, the
//! recording in the browser's storage, and the sound at the stop.

use super::live_buffers::{
    store_web_audio, take_web_buffers, trim_live_samples, MIC_BUFFER, MIC_STEREO_BUFFER, WEB_LOST,
};
use super::live_output::play_live_chunk;
use super::web::WEB_MIC;
use super::lost_sound::lost_sound_text;
use super::StopResult;
use crate::audio::long_recording::{self, StoredRecording, StoredSound};
use crate::audio::web_capture::Rest;
use crate::audio::webusb_mic;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::audio::stereo::{mix_stereo, split_stereo};
use oversample_core::audio::wav::WavWriteFormat;
use std::cell::RefCell;

thread_local! {
    /// The recording being made from the web live buffers, once it is long: they
    /// then have only its newest sound.
    pub(super) static STORED: RefCell<Option<StoredRecording>> = const { RefCell::new(None) };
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

/// One chunk from the browser or WebUSB mic while listening or recording: store
/// it and, while listening, play it.
pub(crate) fn process_web_chunk(state: &AppState, interleaved: &[f32], channels: u16) {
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
pub(super) fn play_web_chunk(state: &AppState, interleaved: &[f32], channels: u16) {
    if channels == 2 {
        let (left, right) = split_stereo(interleaved);
        play_live_chunk(state, &[&left, &right]);
    } else {
        play_live_chunk(state, &[interleaved]);
    }
}
