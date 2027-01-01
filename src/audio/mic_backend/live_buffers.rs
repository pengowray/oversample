//! The sound of the open mic, for the live view. There is one set of buffers for the
//! browser's and the WebUSB mic, and one for the native mics (cpal, USB). Recordings of the
//! browser's and the WebUSB mic are made from these buffers. The native side makes the
//! recordings of the native mics.

use super::native::{NATIVE_BUFFER_START, NATIVE_CHANNELS};
use super::web::WEB_MIC;
use super::web_recording::STORED;
use super::OPENED_CHANNEL_MODE;
use crate::state::store_fields::*;
use crate::state::{AppState, ChannelMode};
use leptos::prelude::*;
use oversample_core::audio::stereo::{mix_stereo, split_stereo};
use std::cell::RefCell;

thread_local! {
    /// Mono mix of the browser mic, for the live waterfall and mono recordings.
    pub(super) static MIC_BUFFER: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// Interleaved L/R copy of the same audio as MIC_BUFFER, for stereo recordings.
    /// Empty for a mono mic; otherwise twice the length of MIC_BUFFER.
    pub(super) static MIC_STEREO_BUFFER: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// Where MIC_BUFFER has silence in place of sound lost over USB (WebUSB mic).
    pub(super) static WEB_LOST: RefCell<LostSpans> = const { RefCell::new(LostSpans(Vec::new())) };
    /// Accumulated recording samples on the frontend for native modes (cpal/USB).
    pub(super) static NATIVE_REC_BUFFER: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// The most recent interleaved L/R of a stereo native mic, for the Stereo
    /// image tab. NATIVE_REC_BUFFER keeps only the mono mix. Holds at most
    /// NATIVE_STEREO_TAIL_SAMPLES.
    pub(super) static NATIVE_STEREO_TAIL: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// Absolute sample index of the live capture ring's first sample — i.e. the
    /// total samples trimmed off the front so far. The live processing loop keeps
    /// this in sync with its hop-aligned trims, letting the waveform map ring
    /// samples to absolute positions WITHOUT the (lagging, fluctuating) waterfall
    /// processed clock — which otherwise made the live waveform jump.
    static LIVE_RING_BASE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Length kept in NATIVE_STEREO_TAIL: 96,000 frames, which is 0.25 s at
/// 384 kHz and 2 s at 48 kHz.
pub(super) const NATIVE_STEREO_TAIL_SAMPLES: usize = 2 * 96_000;

/// The silent parts of a live buffer that stand in for lost sound, as
/// (first frame, frames), in order.
pub(super) struct LostSpans(Vec<(usize, usize)>);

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
    pub(super) fn take_total(&mut self) -> usize {
        let total = self.total_frames();
        self.0.clear();
        total
    }
}

/// Set the live ring's absolute base sample index (see [`live_ring_base`]).
pub fn set_live_ring_base(base: u64) {
    LIVE_RING_BASE.with(|c| c.set(base));
}

/// Absolute sample index of the live capture ring's first sample.
pub fn live_ring_base() -> u64 {
    LIVE_RING_BASE.with(|c| c.get())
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

pub(super) fn clear_native_buffers() {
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

/// The left and the right channel of frames `frames` of [`with_live_samples`]. None when the
/// live audio is mono, or when they are no longer kept: the native mics have about the last
/// 96,000 frames of them.
pub fn live_channels(
    is_tauri: bool,
    frames: std::ops::Range<usize>,
) -> Option<(Vec<f32>, Vec<f32>)> {
    let mono = with_live_samples(is_tauri, |s| s.len());
    let of = |buf: &RefCell<Vec<f32>>| {
        let buf = buf.borrow();
        // Both buffers end with the newest frame.
        let missing = mono.checked_sub(buf.len() / 2)?;
        let (from, to) = (frames.start.checked_sub(missing)?, frames.end - missing);
        let frames = buf.get(from * 2..to * 2)?.chunks_exact(2);
        Some(frames.map(|frame| (frame[0], frame[1])).unzip())
    };
    if is_tauri {
        NATIVE_STEREO_TAIL.with(of)
    } else {
        MIC_STEREO_BUFFER.with(of)
    }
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

/// The mono mix and the interleaved L/R in the web live buffers, which are then
/// empty.
pub(super) fn take_web_buffers() -> (Vec<f32>, Vec<f32>) {
    let samples = MIC_BUFFER.with(|buf| std::mem::take(&mut *buf.borrow_mut()));
    let stereo = MIC_STEREO_BUFFER.with(|buf| std::mem::take(&mut *buf.borrow_mut()));
    (samples, stereo)
}

pub(super) fn clear_web_buffers() {
    MIC_BUFFER.with(|buf| buf.borrow_mut().clear());
    MIC_STEREO_BUFFER.with(|buf| buf.borrow_mut().clear());
    WEB_LOST.with(|l| l.borrow_mut().0.clear());
    STORED.take();
}

/// Put audio from the browser or WebUSB mic in the web live buffers, which the
/// live view and recordings read. `interleaved` is L/R when `channels` is 2.
pub(super) fn store_web_audio(interleaved: &[f32], channels: u16) {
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

/// Put silence in the web live buffers for `frames` frames that were lost over
/// USB, so that the times after them stay right. Nothing is added at the start
/// of an empty buffer: a recording starts with its first sound.
pub(crate) fn store_lost_web_audio(frames: usize, channels: u16) {
    let start = MIC_BUFFER.with(|buf| buf.borrow().len());
    if start == 0 || frames == 0 {
        return;
    }
    WEB_LOST.with(|l| l.borrow_mut().0.push((start, frames)));
    store_web_audio(&vec![0.0; frames * channels as usize], channels);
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
