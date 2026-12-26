use crate::lost_sound::{now_ms, LossMeter};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
pub use oversample_ipc::mic::{DeviceInfo, MicInfo, MicStatus, RecordingResult, SampleRateRange};
use oversample_ipc::mic::{LostSound, RecordingSource};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// How many seconds of audio the listening pre-roll ring retains. A long-press
/// record seeds up to this much preceding audio into the recording. Capped to
/// bound memory while listening (e.g. ~23 MB at 384 kHz i32 mono, twice that in
/// stereo).
const PREROLL_RING_SECS: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[allow(dead_code)]
pub enum NativeSampleFormat {
    I16,
    I24,
    I32,
    F32,
}

impl NativeSampleFormat {
    pub fn bits_per_sample(self) -> u16 {
        match self {
            Self::I16 => 16,
            Self::I24 => 24,
            Self::I32 => 32,
            Self::F32 => 32,
        }
    }

    pub fn is_float(self) -> bool {
        matches!(self, Self::F32)
    }
}

/// Append `data` to a pre-roll ring, dropping the oldest samples beyond `cap`.
pub(crate) fn push_to_ring<T: Copy>(ring: &mut VecDeque<T>, data: &[T], cap: usize) {
    ring.extend(data.iter().copied());
    let excess = ring.len().saturating_sub(cap);
    ring.drain(..excess);
}

/// Copy the last `frames` frames of a pre-roll ring (clamped to what it holds) to
/// `out`, and return how many frames were copied.
pub(crate) fn seed_from_ring<T: Copy>(
    ring: &mut VecDeque<T>,
    out: &mut Vec<T>,
    frames: usize,
    channels: usize,
) -> usize {
    let slice = ring.make_contiguous();
    let seeded = frames.min(slice.len() / channels);
    out.extend_from_slice(&slice[slice.len() - seeded * channels..]);
    seeded
}

/// Samples bit-depth detection needs before it is trusted: ~0.25 s at 192 kHz,
/// enough to see the low-bit usage settle.
const DETECT_MIN_SAMPLES: u64 = 48_000;

/// The mean of one frame of 16-bit samples, top-aligned in an i32 as I24
/// storage holds it. Keeps the half step (or finer) that averaging adds, which
/// a 16-bit mix would round away.
pub(crate) fn mix_i16_top_aligned(frame: &[i16]) -> i32 {
    let sum: i64 = frame.iter().map(|&s| s as i64).sum();
    ((sum << 16) / frame.len().max(1) as i64) as i32
}

/// cpal's I24 holds the value in the low 24 bits of an i32; I24 storage uses
/// the top 24 bits, as I32 does.
fn i24_to_top_aligned(s: cpal::I24) -> i32 {
    s.inner() << 8
}

/// The I24/I32 capture callback: add the raw samples to the bit-depth detection
/// whenever the stream runs, then store them while listening or recording.
fn store_i32_callback(
    buf: &Mutex<RecordingBuffer>,
    rec: &AtomicBool,
    strm: &AtomicBool,
    data: &[i32],
    map: &ChannelMap,
) {
    let mut buf = buf.lock().unwrap();
    buf.note_i32_bits(data);
    let recording = rec.load(Ordering::Relaxed);
    if !recording && !strm.load(Ordering::Relaxed) {
        return;
    }
    let stored = map.store(data, |frame| {
        (frame.iter().map(|&s| s as i64).sum::<i64>() / frame.len() as i64) as i32
    });
    buf.push_i32(&stored, recording);
}

/// Which of a capture stream's channels are stored, and how.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChannelMap {
    /// Channels in each frame the device delivers.
    pub in_channels: usize,
    /// The device channels kept, 0-based: 1 or 2 of them, or all of them when
    /// averaged to mono.
    pub sources: std::ops::Range<usize>,
    /// Store one channel per frame, the mean of `sources`, instead of each.
    pub average: bool,
}

impl ChannelMap {
    /// Channels stored per frame: 1 or 2.
    pub fn out_channels(&self) -> usize {
        if self.average {
            1
        } else {
            self.sources.len()
        }
    }

    /// The map for a device opened with `in_channels` channels.
    ///
    /// `pick` applies only when the device's widest setting (`device_channels`)
    /// has more than 2 channels: a pair (1 and 2, 3 and 4, ...) is stereo, or
    /// mono when `pick_averaged`; one channel is mono; and an empty or
    /// unusable pick is channels 1 and 2 in stereo. Otherwise a 2-channel
    /// stream is kept in stereo when `stereo_requested`, and anything else is
    /// averaged to mono.
    pub fn new(
        in_channels: usize,
        device_channels: usize,
        pick: &[u32],
        pick_averaged: bool,
        stereo_requested: bool,
    ) -> Self {
        let in_channels = in_channels.max(1);
        let map = |sources: std::ops::Range<usize>, average: bool| ChannelMap {
            in_channels,
            sources,
            average,
        };
        if device_channels > 2 && in_channels >= 2 {
            let fits = |c: u32| (c as usize) < in_channels;
            return match *pick {
                [a] if fits(a) => map(a as usize..a as usize + 1, false),
                [a, b] if b == a + 1 && fits(b) => map(a as usize..b as usize + 1, pick_averaged),
                _ => map(0..2, false),
            };
        }
        if in_channels == 1 || (in_channels == 2 && stereo_requested) {
            map(0..in_channels, false)
        } else {
            map(0..in_channels, true)
        }
    }

    /// The samples a capture callback stores from interleaved `data`: as
    /// delivered when every channel is kept, otherwise the kept channels, or
    /// their mean made by `mix` from each frame's kept channels.
    pub fn store<'a, T: Copy>(&self, data: &'a [T], mix: impl Fn(&[T]) -> T) -> Cow<'a, [T]> {
        let n = self.in_channels;
        if !self.average && self.sources == (0..n) {
            return Cow::Borrowed(data);
        }
        let frames = data.chunks_exact(n);
        Cow::Owned(if self.average {
            frames.map(|f| mix(&f[self.sources.clone()])).collect()
        } else {
            let mut out = Vec::with_capacity(data.len() / n * self.sources.len());
            for f in frames {
                out.extend_from_slice(&f[self.sources.clone()]);
            }
            out
        })
    }
}

/// Channels a device needs to deliver for `pick`: one past the highest picked
/// channel, or 2 for the default (channels 1 and 2).
fn channels_needed_for_pick(pick: &[u32]) -> u16 {
    pick.iter().map(|&c| c as u16 + 1).max().unwrap_or(2)
}

/// Thread-safe sample storage that keeps raw samples in their native format.
///
/// `samples_*`, `preroll_*` and `pending_f32` hold interleaved L/R when `channels`
/// is 2. `total_samples` and `preroll_seeded` count frames: one frame is one sample
/// per channel, so their values give the duration directly.
pub struct RecordingBuffer {
    pub format: NativeSampleFormat,
    pub sample_rate: u32,
    /// 2 for a stereo recording, otherwise 1 (see `ChannelMap`).
    pub channels: u16,
    // Native-format storage (only one is active, based on format)
    pub samples_i16: Vec<i16>,
    pub samples_i32: Vec<i32>, // for I24 and I32
    pub samples_f32: Vec<f32>, // for F32 format (native)
    // f32 copies for streaming to the frontend.
    pub pending_f32: Vec<f32>,
    /// Frames put in `pending_f32` since the buffer was made. Nothing is taken
    /// out of `pending_f32` but by the page's pulls, so the page can count the
    /// same frames.
    pub queued_frames: u64,
    pub total_samples: usize,
    /// Raw POSIX fd for writing directly to shared storage (Android ContentResolver).
    /// Set before recording starts, consumed on stop.
    pub shared_fd: Option<i32>,
    /// The recording was started as "To memory": nothing is written to disk
    /// at stop. Set at record start.
    pub to_memory: bool,
    /// Effective-bit-depth detection (I24/I32 streams only). `detect_or` is the
    /// bitwise OR of every raw i32 sample seen on the current stream; the count
    /// of low bits that are ALWAYS zero across all samples (its trailing zeros)
    /// is the number of unused LSBs, so `container_bits - trailing_zeros` is the
    /// effective depth — e.g. a 24-bit interface delivering 24-bit data in a
    /// 32-bit container leaves the low 8 bits zero (effective 24). It covers
    /// everything since the stream opened (listening included), so the depth is
    /// known when a recording starts. `detect_samples` gates on having enough data.
    pub detect_or: i32,
    pub detect_samples: u64,
    /// F32 streams only: the smallest of 16, 24 and 32 bits that holds every
    /// stored sample exactly (32 means float is needed), and whether any
    /// sample was non-zero. A 16-bit converter behind a float stream gives
    /// samples on the 1/32768 grid, so they can be written as 16-bit PCM.
    pub float_fit_bits: u16,
    pub float_nonzero: bool,
    /// Per-device user override of the output bit depth (12/16/24/32). When set,
    /// the recording is written at this effective depth instead of the
    /// auto-detected one. `None` = Auto (use detection).
    pub force_bits: Option<u16>,
    /// The format written to the WAV and the `.part` file. Set at record start by
    /// [`Self::choose_write_format`], so a recording streamed to disk and one kept
    /// in memory get the same depth.
    pub write_format: NativeSampleFormat,
    /// Rolling pre-roll ring (native format), filled only while listening
    /// (`is_streaming && !is_recording`) and capped to [`PREROLL_RING_SECS`].
    /// Seeded into the recording buffer at record start so a long-press capture
    /// includes the preceding audio, written linearly to disk like the rest.
    /// Only the ring matching `format` is used.
    pub preroll_i16: VecDeque<i16>,
    pub preroll_i32: VecDeque<i32>,
    pub preroll_f32: VecDeque<f32>,
    /// Number of pre-roll frames seeded at the last record start (for GUANO /
    /// cue marker). Reset on `clear()`.
    pub preroll_seeded: usize,
    /// Measures the sound that the current recording lacks.
    pub loss: LossMeter,
}

impl RecordingBuffer {
    pub fn new(format: NativeSampleFormat, sample_rate: u32, channels: u16) -> Self {
        Self {
            format,
            sample_rate,
            channels,
            samples_i16: Vec::new(),
            samples_i32: Vec::new(),
            samples_f32: Vec::new(),
            pending_f32: Vec::new(),
            queued_frames: 0,
            total_samples: 0,
            shared_fd: None,
            to_memory: false,
            detect_or: 0,
            detect_samples: 0,
            float_fit_bits: 16,
            float_nonzero: false,
            force_bits: None,
            write_format: format,
            preroll_i16: VecDeque::new(),
            preroll_i32: VecDeque::new(),
            preroll_f32: VecDeque::new(),
            preroll_seeded: 0,
            loss: LossMeter::default(),
        }
    }

    /// Max pre-roll ring length in interleaved samples for the current sample
    /// rate. Always a whole number of frames.
    fn preroll_cap(&self) -> usize {
        (self.sample_rate as usize)
            .saturating_mul(PREROLL_RING_SECS)
            .saturating_mul(self.channels as usize)
            .max(1)
    }

    /// Append native samples to the pre-roll ring, trimming the oldest to stay
    /// within [`preroll_cap`]. `data` must be whole frames, which keeps the ring
    /// frame-aligned. Called only while listening.
    pub fn push_preroll_i16(&mut self, data: &[i16]) {
        let cap = self.preroll_cap();
        push_to_ring(&mut self.preroll_i16, data, cap);
    }
    pub fn push_preroll_i32(&mut self, data: &[i32]) {
        let cap = self.preroll_cap();
        push_to_ring(&mut self.preroll_i32, data, cap);
    }
    pub fn push_preroll_f32(&mut self, data: &[f32]) {
        let cap = self.preroll_cap();
        push_to_ring(&mut self.preroll_f32, data, cap);
    }

    /// Store whole frames in the recording when `recording` is true, otherwise in
    /// the pre-roll ring, and queue them as f32 for the live display. There is one
    /// method per storage type: `push_i32` takes I24 and I32 samples, which use the
    /// top bits of the i32 (full scale is +-2^31).
    pub fn push_i16(&mut self, data: &[i16], recording: bool) {
        if recording {
            self.count_recorded(data.len());
            self.samples_i16.extend_from_slice(data);
        } else {
            self.push_preroll_i16(data);
        }
        self.pending_f32
            .extend(data.iter().map(|&s| s as f32 / 32768.0));
        self.count_queued(data.len());
    }
    pub fn push_i32(&mut self, data: &[i32], recording: bool) {
        if recording {
            self.count_recorded(data.len());
            self.samples_i32.extend_from_slice(data);
        } else {
            self.push_preroll_i32(data);
        }
        self.pending_f32
            .extend(data.iter().map(|&s| s as f32 / 2147483648.0));
        self.count_queued(data.len());
    }
    pub fn push_f32(&mut self, data: &[f32], recording: bool) {
        if recording {
            self.count_recorded(data.len());
            self.samples_f32.extend_from_slice(data);
        } else {
            self.push_preroll_f32(data);
        }
        self.pending_f32.extend_from_slice(data);
        self.count_queued(data.len());
    }

    /// Counts `samples` interleaved samples that arrived for the recording.
    fn count_recorded(&mut self, samples: usize) {
        let frames = samples / self.channels as usize;
        self.total_samples += frames;
        self.loss.block(frames, self.sample_rate, now_ms());
    }

    /// Counts `samples` interleaved samples queued for the page.
    fn count_queued(&mut self, samples: usize) {
        self.queued_frames += (samples / self.channels.max(1) as usize) as u64;
    }

    /// The place of the recording's first frame among the frames queued for
    /// the page ([`Self::queued_frames`]), right after [`Self::seed_preroll`]:
    /// the seeded pre-roll is the newest frames of the ring, which were queued
    /// last.
    pub fn first_recorded_frame(&self) -> u64 {
        self.queued_frames
            .saturating_sub(self.preroll_seeded as u64)
    }

    /// Drop all pre-roll rings (e.g. when a fresh listen session starts).
    pub fn clear_preroll_rings(&mut self) {
        self.preroll_i16.clear();
        self.preroll_i32.clear();
        self.preroll_f32.clear();
    }

    /// Seed the recording buffer with the last `frames` pre-roll frames (clamped
    /// to what the ring holds), prepending them to the just-cleared `samples_*`.
    /// Bumps `total_samples`, records `preroll_seeded`, and clears the rings.
    /// MUST be called right after `clear()` at record start so the pre-roll ends
    /// up at the front of the recording. Returns the number of frames seeded.
    pub fn seed_preroll(&mut self, frames: usize) -> usize {
        let channels = self.channels as usize;
        // `seed_from_ring` is a memcpy of the tail rather than an element-wise
        // iterator: this runs under the buffer lock that the audio callback also
        // takes, so keep it short to avoid a capture xrun at the pre-roll seam.
        let seeded = match self.format {
            NativeSampleFormat::I16 => seed_from_ring(
                &mut self.preroll_i16,
                &mut self.samples_i16,
                frames,
                channels,
            ),
            NativeSampleFormat::I24 | NativeSampleFormat::I32 => seed_from_ring(
                &mut self.preroll_i32,
                &mut self.samples_i32,
                frames,
                channels,
            ),
            NativeSampleFormat::F32 => seed_from_ring(
                &mut self.preroll_f32,
                &mut self.samples_f32,
                frames,
                channels,
            ),
        };
        self.total_samples += seeded;
        self.preroll_seeded = seeded;
        self.clear_preroll_rings();
        seeded
    }

    /// Effective bit depth detected from the i32 sample stream so far, or `None`
    /// until enough samples have been seen (and there is real signal — silence is
    /// all zeros and would read as 0 bits). `container_bits` is the stream's
    /// container width (32 for I24/I32). Saturates at `container_bits`.
    pub fn effective_bits(&self, container_bits: u16) -> Option<u16> {
        if self.detect_samples < DETECT_MIN_SAMPLES || self.detect_or == 0 {
            return None;
        }
        let trailing = self.detect_or.trailing_zeros().min(container_bits as u32);
        Some(container_bits.saturating_sub(trailing as u16))
    }

    pub fn clear(&mut self) {
        self.samples_i16.clear();
        self.samples_i32.clear();
        self.samples_f32.clear();
        self.total_samples = 0;
        self.preroll_seeded = 0;
        self.loss = LossMeter::default();
        // Note: shared_fd is NOT cleared here — it persists across clear()
        // because it's set before recording starts and consumed on stop.
        // Note: the pre-roll rings are NOT cleared here — clear() runs at record
        // start, immediately before `seed_preroll` reads them; seed clears them.
        // Nor is `pending_f32`: the page reads those frames, and counts them.
    }

    /// Moves the recording into a buffer of its own. This one keeps what belongs
    /// to the open mic: the settings, the bit-depth detection, the pre-roll rings
    /// and the samples waiting for the live display.
    pub fn take_recording(&mut self) -> RecordingBuffer {
        let mut taken = RecordingBuffer::new(self.format, self.sample_rate, self.channels);
        taken.samples_i16 = std::mem::take(&mut self.samples_i16);
        taken.samples_i32 = std::mem::take(&mut self.samples_i32);
        taken.samples_f32 = std::mem::take(&mut self.samples_f32);
        taken.total_samples = std::mem::take(&mut self.total_samples);
        taken.preroll_seeded = std::mem::take(&mut self.preroll_seeded);
        taken.loss = std::mem::take(&mut self.loss);
        taken.to_memory = self.to_memory;
        taken.force_bits = self.force_bits;
        taken.write_format = self.write_format;
        taken
    }

    /// Add stored F32 samples to the bit-depth detection. `float_fit_bits`
    /// rises to 24 for a sample that is not a whole number of 16-bit steps, and
    /// to 32 for one that is not a whole number of 24-bit steps or is at or past
    /// full scale (+1.0 has no PCM value). It never falls.
    pub fn note_f32_bits(&mut self, data: &[f32]) {
        for &s in data {
            if self.float_fit_bits == 32 {
                break;
            }
            self.float_nonzero |= s != 0.0;
            let needs = if !(-1.0..1.0).contains(&s) || (s * 8_388_608.0).fract() != 0.0 {
                32
            } else if (s * 32_768.0).fract() != 0.0 {
                24
            } else {
                16
            };
            self.float_fit_bits = self.float_fit_bits.max(needs);
        }
        self.detect_samples += data.len() as u64;
    }

    /// The depth an F32 stream's samples fit in exactly, or `None` until
    /// enough non-silent audio has been seen.
    pub fn float_bits(&self) -> Option<u16> {
        (self.detect_samples >= DETECT_MIN_SAMPLES && self.float_nonzero)
            .then_some(self.float_fit_bits)
    }

    /// The bits detection has seen in use for this stream's format.
    fn detected_bits(&self) -> Option<u16> {
        match self.format {
            NativeSampleFormat::F32 => self.float_bits(),
            _ => self.effective_bits(32),
        }
    }

    /// Add raw I24/I32 samples (before any mono mix) to the bit-depth detection.
    pub fn note_i32_bits(&mut self, data: &[i32]) {
        self.detect_or = data.iter().fold(self.detect_or, |or, &s| or | s);
        self.detect_samples += data.len() as u64;
    }

    /// Choose the WAV format for the recording about to start, and keep it in
    /// `write_format`. A per-device override (`force_bits`) wins. Otherwise an
    /// I24/I32 stream is narrowed to 16 or 24 bits when detection shows its low
    /// bits are always zero; until detection has seen enough audio, the stream's
    /// own format is used. An F32 stream is written as 16- or 24-bit PCM when
    /// every sample fits exactly.
    pub fn choose_write_format(&mut self) -> NativeSampleFormat {
        use NativeSampleFormat::{F32, I16, I24, I32};
        let target = self.force_bits.or_else(|| self.detected_bits());
        self.write_format = match (self.format, target) {
            (I24 | I32 | F32, Some(b)) if b <= 16 => I16,
            (I32 | F32, Some(b)) if b <= 24 => I24,
            (other, _) => other,
        };
        self.write_format
    }

    /// Log when the depth chosen at record start dropped bits that detection
    /// has since seen in use (the device's low bits stopped being zero). Only
    /// an auto-chosen depth is checked; a forced depth drops bits on purpose.
    pub fn warn_if_write_format_dropped_bits(&self, context: &str) {
        if self.force_bits.is_some() || self.write_format == self.format {
            return;
        }
        if let Some(seen) = self.detected_bits() {
            if seen > self.write_format.bits_per_sample() {
                eprintln!(
                    "{context}: wrote {:?} but the stream now uses {seen} bits; the low bits were dropped",
                    self.write_format
                );
            }
        }
    }

    /// The stored samples as WAV data bytes in `write_format`. Narrowing drops
    /// only the low bits detection found always zero (or that `force_bits` asks
    /// to drop). A forced depth below 16 bits also zeroes the surplus low bits of
    /// the 16-bit samples, so the file is honestly N-bit.
    pub fn data_bytes(&self) -> Vec<u8> {
        use crate::recovery::{encode_samples_f32, encode_samples_i24, encode_samples_i32};
        let mask16: i16 = match (self.write_format, self.force_bits) {
            (NativeSampleFormat::I16, Some(b)) if b < 16 => !((1i16 << (16 - b)) - 1),
            _ => -1,
        };
        match self.format {
            NativeSampleFormat::I16 => self
                .samples_i16
                .iter()
                .flat_map(|&s| (s & mask16).to_le_bytes())
                .collect(),
            NativeSampleFormat::I24 | NativeSampleFormat::I32 => match self.write_format {
                NativeSampleFormat::I16 => self
                    .samples_i32
                    .iter()
                    .flat_map(|&s| (((s >> 16) as i16) & mask16).to_le_bytes())
                    .collect(),
                NativeSampleFormat::I24 => encode_samples_i24(&self.samples_i32),
                _ => encode_samples_i32(&self.samples_i32),
            },
            NativeSampleFormat::F32 => match self.write_format {
                NativeSampleFormat::I16 => self
                    .samples_f32
                    .iter()
                    .flat_map(|&s| {
                        let v = (s as f64 * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16;
                        (v & mask16).to_le_bytes()
                    })
                    .collect(),
                NativeSampleFormat::I24 => {
                    let top_aligned: Vec<i32> = self
                        .samples_f32
                        .iter()
                        .map(|&s| {
                            ((s as f64 * 8_388_608.0)
                                .round()
                                .clamp(-8_388_608.0, 8_388_607.0)
                                as i32)
                                << 8
                        })
                        .collect();
                    encode_samples_i24(&top_aligned)
                }
                _ => encode_samples_f32(&self.samples_f32),
            },
        }
    }

    /// Drain pending f32 samples for streaming to frontend.
    pub fn drain_pending(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.pending_f32)
    }
}

/// RAII owner for the raw shared-storage (Android MediaStore) fd during a
/// recording stop. Kotlin's `detachFd()` hands Rust a bare fd that nothing else
/// will close, so any early return between taking it off the buffer and writing
/// to it would leak it (fd exhaustion after enough no-sample / skip-save /
/// finalize-error stops). Wrapping it means every `?`/return path closes it; the
/// write path calls [`take`](Self::take) to assume ownership (handing it to
/// `File::from_raw_fd`) and defuse the guard.
///
/// Off-Android there is never a shared fd (`try_create_shared_fd` is mobile-only,
/// so `shared_fd` is always `None`), hence the close is `target_os = "android"`
/// only — matching where `libc` is a dependency.
pub(crate) struct SharedFdGuard(Option<i32>);

impl SharedFdGuard {
    pub(crate) fn new(fd: Option<i32>) -> Self {
        Self(fd)
    }

    /// Assume ownership of the fd (for handoff to `File::from_raw_fd`), defusing
    /// the guard. Returns `None` if there was no fd.
    pub(crate) fn take(&mut self) -> Option<i32> {
        self.0.take()
    }
}

impl Drop for SharedFdGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "android")]
        if let Some(fd) = self.0.take() {
            unsafe {
                libc::close(fd);
            }
        }
    }
}

/// Wrapper to allow cpal::Stream in Tauri managed state.
/// Safe because we only store/drop the stream; we never access its internals
/// from multiple threads simultaneously.
pub(crate) struct SendStream(#[allow(dead_code)] cpal::Stream);
unsafe impl Send for SendStream {}
unsafe impl Sync for SendStream {}

/// Holds the active cpal stream and shared state.
pub struct MicState {
    #[allow(dead_code)]
    pub stream: SendStream,
    pub buffer: Arc<Mutex<RecordingBuffer>>,
    pub is_recording: Arc<AtomicBool>,
    pub is_streaming: Arc<AtomicBool>,
    pub emitter_stop: Arc<AtomicBool>,
    pub format: NativeSampleFormat,
    pub sample_rate: u32,
    /// Channels in the recording, the pre-roll ring and `pending_f32`: 2 for a
    /// stereo pick (a 2-channel device with Channels set to Stereo, or a pair
    /// from a wider device), otherwise 1.
    pub channels: u16,
    /// Channels in the device's widest input setting.
    pub device_channels: u16,
    pub device_name: String,
    /// The device that records, when the system says what it is (Linux: a
    /// USB card's name and maker, or the sound server's default source).
    pub source: Option<crate::alsa_sources::SourceIdentity>,
    /// `device_name` is a USB device (false for the PipeWire and PulseAudio
    /// rows, whose name is the sound server's, whatever `source` is).
    pub is_usb: bool,
    pub supported_sample_rates: Vec<u32>,
    /// Crash-recovery writer + shared state. Active between
    /// `mic_start_recording` and `stop_recording`.
    pub recovery: crate::recovery::RecoveryHandle,
    /// Tells when the sound server's source is unplugged (Linux).
    _watch: Option<crate::alsa_sources::SourceWatch>,
}

// `MicInfo`, `RecordingResult`, `MicStatus`, `SampleRateRange`, and `DeviceInfo`
// are shared IPC wire types — see `oversample_ipc::mic` (re-exported above).

fn detect_format(config: &cpal::SupportedStreamConfig) -> NativeSampleFormat {
    match config.sample_format() {
        cpal::SampleFormat::I16 => NativeSampleFormat::I16,
        cpal::SampleFormat::I32 => {
            // cpal reports I32 for both 24-bit and 32-bit devices.
            // Check if the config's bits per sample hint suggests 24-bit.
            // Unfortunately cpal doesn't expose this directly, so we default to I32.
            // Users with 24-bit devices will still get lossless capture since
            // 24-bit samples fit in i32.
            NativeSampleFormat::I32
        }
        cpal::SampleFormat::I24 => NativeSampleFormat::I24,
        cpal::SampleFormat::F32 => NativeSampleFormat::F32,
        _ => NativeSampleFormat::F32, // fallback for other formats
    }
}

/// The rates to list for a set of input settings (none below 1 kHz).
fn collect_supported_rates(configs: &[cpal::SupportedStreamConfigRange]) -> Vec<u32> {
    oversample_ipc::mic::listed_rates(&ranges_of(configs))
}

/// Try to find a supported config at the requested rate (or highest rate <= max).
/// Returns None if no suitable config is found.
#[allow(dead_code)]
fn negotiate_sample_rate(
    device: &cpal::Device,
    requested_max_rate: u32,
) -> Option<cpal::SupportedStreamConfig> {
    let configs: Vec<_> = match device.supported_input_configs() {
        Ok(c) => c.collect(),
        Err(_) => return None,
    };
    negotiate_sample_rate_from(&configs, requested_max_rate)
}

/// Try to find a supported config from a pre-filtered list at the requested rate
/// (or highest rate <= max). Returns None if no suitable config is found.
fn negotiate_sample_rate_from(
    configs: &[cpal::SupportedStreamConfigRange],
    requested_max_rate: u32,
) -> Option<cpal::SupportedStreamConfig> {
    if configs.is_empty() {
        return None;
    }

    // Try exact requested rate first — find a config range that contains it
    for cfg in configs {
        if requested_max_rate >= cfg.min_sample_rate()
            && requested_max_rate <= cfg.max_sample_rate()
        {
            return Some(cfg.clone().with_sample_rate(requested_max_rate));
        }
    }

    // No exact match — find the config with the highest max_rate <= requested
    let mut best: Option<(u32, cpal::SupportedStreamConfig)> = None;
    for cfg in configs {
        let rate = cfg.max_sample_rate();
        if rate <= requested_max_rate {
            if best.as_ref().map_or(true, |(b, _)| rate > *b) {
                best = Some((rate, cfg.clone().with_sample_rate(rate)));
            }
        }
    }

    best.map(|(_, config)| config)
}

fn format_tag(format: cpal::SampleFormat) -> &'static str {
    match format {
        cpal::SampleFormat::I16 => "I16",
        cpal::SampleFormat::I24 => "I24",
        cpal::SampleFormat::I32 => "I32",
        cpal::SampleFormat::F32 => "F32",
        _ => "Other",
    }
}

/// Input settings as the device list sends them.
fn ranges_of(configs: &[cpal::SupportedStreamConfigRange]) -> Vec<SampleRateRange> {
    configs
        .iter()
        .map(|cfg| SampleRateRange {
            min: cfg.min_sample_rate(),
            max: cfg.max_sample_rate(),
            channels: cfg.channels(),
            format: format_tag(cfg.sample_format()).to_string(),
        })
        .collect()
}

/// The input settings a device reports.
fn input_configs(device: &cpal::Device) -> Vec<cpal::SupportedStreamConfigRange> {
    device
        .supported_input_configs()
        .map(|c| c.collect())
        .unwrap_or_default()
}

/// The sample formats `open_mic` can open a stream in.
fn openable(format: cpal::SampleFormat) -> bool {
    use cpal::SampleFormat::{F32, I16, I24, I32};
    matches!(format, I16 | I24 | I32 | F32)
}

/// Bits per sample of a format's container, and whether it is float.
fn container_of(format: cpal::SampleFormat) -> Option<(u16, bool)> {
    use cpal::SampleFormat::{F32, I16, I24, I32};
    match format {
        I16 => Some((16, false)),
        I24 => Some((24, false)),
        I32 => Some((32, false)),
        F32 => Some((32, true)),
        _ => None,
    }
}

/// What an ALSA PCM records at without conversion, and the device behind it.
#[derive(Clone, Default)]
struct AlsaCaps {
    /// cpal's settings for the PCM, cut down to the ones the hardware has.
    configs: Vec<cpal::SupportedStreamConfigRange>,
    /// The audio bits of those settings and whether they are float, when known.
    real_bits: Option<(u16, bool)>,
    /// `configs` has the hardware's own rates. False when it is cpal's
    /// default setting only, or a PCM whose settings are not known.
    rates_real: bool,
    identity: Option<crate::alsa_sources::SourceIdentity>,
    /// The sound server's number for the source that the PCM records from.
    server_source: Option<u32>,
}

/// The cpal settings that match one of `real`: the same channel count, with
/// the rates cut down to the real ones. Every format `open_mic` can open is
/// kept, since changing only the sample format adds no audio that was not
/// recorded.
fn match_real(
    configs: &[cpal::SupportedStreamConfigRange],
    real: &[oversample_core::audio::alsa_card::CaptureFormat],
) -> Vec<cpal::SupportedStreamConfigRange> {
    let mut out: Vec<cpal::SupportedStreamConfigRange> = Vec::new();
    for c in configs.iter().filter(|c| openable(c.sample_format())) {
        for r in real.iter().filter(|r| r.channels == c.channels()) {
            for (lo, hi) in r
                .rates
                .spans_within(c.min_sample_rate(), c.max_sample_rate())
            {
                let m = cpal::SupportedStreamConfigRange::new(
                    c.channels(),
                    lo,
                    hi,
                    *c.buffer_size(),
                    c.sample_format(),
                );
                if !out.contains(&m) {
                    out.push(m);
                }
            }
        }
    }
    out
}

/// cpal's default setting for a device as its only setting, for a PCM whose
/// real settings are not known. cpal picks 48 kHz (or 44.1 kHz) stereo when
/// the device offers it, not the top of a converted range.
fn default_only(device: &cpal::Device) -> Vec<cpal::SupportedStreamConfigRange> {
    device
        .default_input_config()
        .ok()
        .map(|d| {
            cpal::SupportedStreamConfigRange::new(
                d.channels(),
                d.sample_rate(),
                d.sample_rate(),
                *d.buffer_size(),
                d.sample_format(),
            )
        })
        .into_iter()
        .collect()
}

/// `default`, `pipewire` and `pulse` record from the PulseAudio or PipeWire
/// default source. JACK does not.
fn records_default_source(pcm_id: &str) -> bool {
    use oversample_core::audio::alsa_pcm::{classify, PcmKind};
    matches!(
        classify(pcm_id),
        PcmKind::Default | PcmKind::SoundServer(0 | 1)
    )
}

/// The frames that cpal reads at once from an ALSA device: 43 ms. cpal's buffer has
/// room for two reads, and sound that does not fit is lost.
///
/// - PipeWire sends the sound of a whole cycle at once. A cycle is as long as the
///   programs that use the device make it, up to 2048 frames at 48 kHz by default.
///   With cpal's own choice of 512 frames, a recording lost half of its sound
///   (2026-12-26).
/// - For a USB interface that is opened directly, cpal's own choice was 241 frames: a
///   busy computer that kept the app waiting for 10 ms lost sound.
///
/// `None`: `supported` has no such size.
fn alsa_period(sample_rate: u32, supported: cpal::SupportedBufferSize) -> Option<u32> {
    let frames = (u64::from(sample_rate) * 2048).div_ceil(48_000) as u32;
    match supported {
        cpal::SupportedBufferSize::Range { min, max } if min <= max => Some(frames.clamp(min, max)),
        _ => None,
    }
}

/// The `pipewire` and `pulse` rows keep the sound server's name ("PipeWire
/// Sound Server"), so they are not marked as the USB device behind them;
/// System default (`default`) is shown under that device's name.
fn keeps_server_name(pcm_id: &str) -> bool {
    records_default_source(pcm_id) && pcm_id != "default"
}

/// The real settings of the ALSA PCM `pcm_id`, given what cpal reports for
/// it (`configs`).
///
/// - `default`, `pipewire` and `pulse` record from the sound server's default
///   source, so they get that source's own rate, depth and channels (from
///   `pactl`).
/// - A card's `hw:` PCM reports the hardware's settings, which are kept.
/// - A card's other names (`plughw:`, `sysdefault:`, ...) convert, so they get
///   the card's settings from `/proc/asound`: a USB card's stream file, or
///   what the device runs at while the sound server has it open.
/// - Other PCMs (a user's own `.asoundrc` device) keep what they report.
///
/// When the real settings are not known, the PCM gets cpal's default setting
/// only.
fn alsa_caps(
    pcm_id: &str,
    device: &cpal::Device,
    configs: &[cpal::SupportedStreamConfigRange],
    ctx: &mut crate::alsa_sources::AlsaContext,
) -> AlsaCaps {
    use oversample_core::audio::alsa_pcm::{classify, CardAlias, PcmKind};
    let fallback = |identity| AlsaCaps {
        configs: default_only(device),
        real_bits: None,
        rates_real: false,
        identity,
        server_source: None,
    };
    let openable_only = |configs: &[cpal::SupportedStreamConfigRange]| {
        configs
            .iter()
            .filter(|c| openable(c.sample_format()))
            .cloned()
            .collect::<Vec<_>>()
    };
    match classify(pcm_id) {
        PcmKind::Default | PcmKind::SoundServer(0 | 1) => {
            let Some(source) = ctx.default_source() else {
                return fallback(None);
            };
            let real = match_real(configs, std::slice::from_ref(&source.format));
            if real.is_empty() {
                return AlsaCaps {
                    server_source: source.index,
                    ..fallback(source.identity)
                };
            }
            AlsaCaps {
                configs: real,
                real_bits: Some((source.format.bits, source.format.is_float)),
                rates_real: true,
                identity: source.identity,
                server_source: source.index,
            }
        }
        PcmKind::Card { alias, card, dev } => {
            let number = ctx.card_number(&card);
            let identity = number.and_then(|n| ctx.usb_identity(n));
            if alias == CardAlias::Hw && !configs.is_empty() {
                return AlsaCaps {
                    configs: openable_only(configs),
                    real_bits: None,
                    rates_real: true,
                    identity,
                    server_source: None,
                };
            }
            let formats = number
                .map(|n| crate::alsa_sources::card_capture_formats(n, dev))
                .unwrap_or_default();
            let real = match_real(configs, &formats);
            if real.is_empty() {
                return fallback(identity);
            }
            let real_bits = formats
                .iter()
                .map(|f| (f.bits, f.is_float))
                .max_by_key(|&(bits, _)| bits);
            AlsaCaps {
                configs: real,
                real_bits,
                rates_real: true,
                identity,
                server_source: None,
            }
        }
        _ => AlsaCaps {
            configs: openable_only(configs),
            real_bits: None,
            rates_real: false,
            identity: None,
            server_source: None,
        },
    }
}

/// The settings of a card's capture device that is open already, from
/// `/proc/asound`: cpal reports none for it.
fn caps_while_open(
    card: u32,
    dev: u32,
    identity: Option<crate::alsa_sources::SourceIdentity>,
) -> AlsaCaps {
    let formats = crate::alsa_sources::card_capture_formats(card, dev);
    let configs: Vec<_> = formats
        .iter()
        .flat_map(|f| {
            let format = match (f.bits, f.is_float) {
                (_, true) => cpal::SampleFormat::F32,
                (..=16, _) => cpal::SampleFormat::I16,
                (..=24, _) => cpal::SampleFormat::I24,
                _ => cpal::SampleFormat::I32,
            };
            f.rates
                .spans_within(0, u32::MAX)
                .into_iter()
                .map(move |(lo, hi)| {
                    let size = cpal::SupportedBufferSize::Unknown;
                    cpal::SupportedStreamConfigRange::new(f.channels, lo, hi, size, format)
                })
        })
        .collect();
    AlsaCaps {
        rates_real: !configs.is_empty(),
        configs,
        real_bits: formats
            .iter()
            .map(|f| (f.bits, f.is_float))
            .max_by_key(|&(bits, _)| bits),
        identity,
        server_source: None,
    }
}

fn is_alsa(host: &cpal::Host) -> bool {
    format!("{:?}", host.id()) == "Alsa"
}

/// One row of the ALSA microphone list.
struct AlsaRow {
    info: DeviceInfo,
    device: cpal::Device,
    /// ALSA's description, such as "UA-22, USB Audio": the row's name before
    /// USB cards were named after the product, so a name saved then still
    /// finds the row.
    alsa_name: String,
    caps: AlsaCaps,
}

/// The name a card PCM's row shows: a USB card's product name (such as
/// "DUO-CAPTURE EX", where ALSA says "UA-22, USB Audio"), with ALSA's device
/// name added when the card has more than one capture device. `None` for
/// other cards, which keep ALSA's description.
fn usb_row_name(
    pcm_id: &str,
    alsa_name: &str,
    ctx: &mut crate::alsa_sources::AlsaContext,
) -> Option<String> {
    use oversample_core::audio::alsa_pcm::{classify, PcmKind};
    let PcmKind::Card { card, .. } = classify(pcm_id) else {
        return None;
    };
    let number = ctx.card_number(&card)?;
    let identity = ctx.usb_identity(number)?;
    let device_part = alsa_name.split_once(", ").map(|(_, d)| d.trim());
    match device_part {
        Some(d) if !d.is_empty() && crate::alsa_sources::capture_device_count(number) > 1 => {
            Some(format!("{}, {d}", identity.name))
        }
        _ => Some(identity.name),
    }
}

/// The ALSA input list as [`oversample_core::audio::alsa_pcm::arrange`] orders
/// it: `default`, one entry per card device, running sound servers, then other
/// PCMs with input settings. Plugins and a card's other PCM names are left out,
/// and plugins are not opened. Each row keeps its cpal device, so a row is
/// opened by the PCM it was listed as, and lists only the settings the
/// hardware has (see [`alsa_caps`]).
///
/// Only one program can have a card's capture device open. PipeWire and PulseAudio
/// open it while a program records from it, and PipeWire's "Pro Audio" profile also
/// while a program plays to the same interface, which can be this app. The card's row
/// then records through `default` if that is the same device, and otherwise is marked
/// as in use.
fn alsa_input_devices(host: &cpal::Host) -> Vec<AlsaRow> {
    use oversample_core::audio::alsa_pcm;
    let mut ctx = crate::alsa_sources::AlsaContext::new();
    let devices: Vec<cpal::Device> = host
        .input_devices()
        .map(|d| d.collect())
        .unwrap_or_default();
    let ids: Vec<String> = devices
        .iter()
        .map(|d| d.id().map(|id| id.id().to_string()).unwrap_or_default())
        .collect();
    let alsa_names: Vec<String> = devices
        .iter()
        .map(|d| {
            d.description()
                .map(|x| x.name().to_string())
                .unwrap_or_default()
        })
        .collect();
    let names: Vec<String> = ids
        .iter()
        .zip(&alsa_names)
        .map(|(id, name)| usb_row_name(id, name, &mut ctx).unwrap_or_else(|| name.clone()))
        .collect();
    let configs: Vec<Vec<cpal::SupportedStreamConfigRange>> = devices
        .iter()
        .zip(&ids)
        .map(|(d, id)| {
            if alsa_pcm::worth_probing(&alsa_pcm::classify(id)) {
                input_configs(d)
            } else {
                Vec::new()
            }
        })
        .collect();
    // The card and device numbers of the `hw:` PCMs that a program has open.
    let open: Vec<Option<(u32, u32)>> = ids
        .iter()
        .zip(&configs)
        .map(|(id, configs)| match alsa_pcm::classify(id) {
            alsa_pcm::PcmKind::Card {
                alias: alsa_pcm::CardAlias::Hw,
                card,
                dev,
            } if configs.is_empty() => ctx
                .card_number(&card)
                .map(|n| (n, dev))
                .filter(|&(n, dev)| crate::alsa_sources::capture_in_use(n, dev)),
            _ => None,
        })
        .collect();
    let default = ids
        .iter()
        .position(|id| id == "default")
        .filter(|&i| !configs[i].is_empty());
    let entries: Vec<alsa_pcm::PcmEntry> = (0..devices.len())
        .map(|i| alsa_pcm::PcmEntry {
            pcm_id: &ids[i],
            name: &names[i],
            has_input: !configs[i].is_empty(),
            in_use: open[i].is_some(),
        })
        .collect();
    alsa_pcm::arrange(&entries)
        .into_iter()
        .map(|l| {
            let i = l.index;
            let through_default = default.filter(|_| {
                open[i].is_some() && ctx.default_source().and_then(|s| s.open_pcm) == open[i]
            });
            let (device, caps, in_use) = match (open[i], through_default) {
                (_, Some(d)) => (
                    d,
                    alsa_caps(&ids[d], &devices[d], &configs[d], &mut ctx),
                    false,
                ),
                (Some((card, dev)), None) => (
                    i,
                    caps_while_open(card, dev, ctx.usb_identity(card)),
                    !crate::alsa_sources::opened_by_this_app(card, dev),
                ),
                (None, None) => (
                    i,
                    alsa_caps(&ids[i], &devices[i], &configs[i], &mut ctx),
                    false,
                ),
            };
            let server = records_default_source(&ids[i]);
            let ranges = ranges_of(&caps.configs);
            let info = DeviceInfo {
                name: l.name,
                is_default: l.is_default,
                hardware_rates: if caps.rates_real {
                    oversample_ipc::mic::listed_rates(&ranges)
                } else {
                    Vec::new()
                },
                hardware_depth: caps
                    .real_bits
                    .map(|(bits, is_float)| oversample_ipc::mic::SampleDepth { bits, is_float }),
                sample_rate_ranges: ranges,
                is_usb: !keeps_server_name(&ids[i])
                    && caps.identity.as_ref().is_some_and(|s| s.is_usb),
                manufacturer: caps.identity.as_ref().and_then(|s| s.manufacturer.clone()),
                source_name: server
                    .then(|| caps.identity.as_ref().map(|s| s.name.clone()))
                    .flatten(),
                in_use,
            };
            AlsaRow {
                info,
                device: devices[device].clone(),
                alsa_name: alsa_names[i].clone(),
                caps,
            }
        })
        .collect()
}

/// List all available input devices and their supported sample rate ranges.
pub fn list_input_devices() -> Vec<DeviceInfo> {
    let host = cpal::default_host();
    if is_alsa(&host) {
        return alsa_input_devices(&host)
            .into_iter()
            .map(|row| row.info)
            .collect();
    }
    let default_name = host
        .default_input_device()
        .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()))
        .unwrap_or_default();

    let mut devices: Vec<DeviceInfo> = Vec::new();
    if let Ok(input_devices) = host.input_devices() {
        for device in input_devices {
            let name = device
                .description()
                .map(|d| d.name().to_string())
                .unwrap_or_else(|_| "Unknown".into());
            let is_default = name == default_name;
            let ranges = ranges_of(&input_configs(&device));
            // Deduplicate: merge ranges into existing entry with the same name
            // (Android's Oboe backend often reports the same device multiple times)
            if let Some(existing) = devices.iter_mut().find(|d| d.name == name) {
                existing.is_default |= is_default;
                for r in ranges {
                    let dominated = existing.sample_rate_ranges.iter().any(|e| {
                        e.min == r.min
                            && e.max == r.max
                            && e.channels == r.channels
                            && e.format == r.format
                    });
                    if !dominated {
                        existing.sample_rate_ranges.push(r);
                    }
                }
            } else {
                devices.push(DeviceInfo {
                    name,
                    is_default,
                    sample_rate_ranges: ranges,
                    hardware_rates: Vec::new(),
                    hardware_depth: None,
                    is_usb: false,
                    manufacturer: None,
                    source_name: None,
                    in_use: false,
                });
            }
        }
    }
    devices
}

/// How much of a sample a capture format can carry, for picking the deepest:
/// 32-bit and 24-bit integer first (detection narrows them to what the device
/// uses), then float, then 16-bit, then anything else.
fn format_depth_rank(format: cpal::SampleFormat) -> u8 {
    use cpal::SampleFormat::{F32, I16, I24, I32};
    match format {
        I32 => 4,
        I24 => 3,
        F32 => 2,
        I16 => 1,
        _ => 0,
    }
}

/// [`format_depth_rank`], except that when the hardware's depth is known
/// (`real_bits`: bits and whether float), a container of exactly that depth
/// ranks first, so a 24-bit interface opens as I24 rather than I32.
fn format_rank(format: cpal::SampleFormat, real_bits: Option<(u16, bool)>) -> u8 {
    if real_bits.is_some() && container_of(format) == real_bits {
        5
    } else {
        format_depth_rank(format)
    }
}

/// Auto rate: the setting with the highest rate, then the best format by
/// `rank`, then the fewest channels.
fn highest_rate_config(
    configs: &[cpal::SupportedStreamConfigRange],
    rank: &dyn Fn(cpal::SampleFormat) -> u8,
) -> Option<cpal::SupportedStreamConfig> {
    configs
        .iter()
        .max_by_key(|c| {
            (
                c.max_sample_rate(),
                rank(c.sample_format()),
                std::cmp::Reverse(c.channels()),
            )
        })
        .map(|c| c.clone().with_sample_rate(c.max_sample_rate()))
}

/// The settings with at most `max` channels, or all of them when none has so
/// few.
fn within_channels(
    configs: Vec<cpal::SupportedStreamConfigRange>,
    max: u16,
) -> Vec<cpal::SupportedStreamConfigRange> {
    if configs.iter().all(|c| c.channels() > max) {
        return configs;
    }
    configs
        .into_iter()
        .filter(|c| c.channels() <= max)
        .collect()
}

/// Auto rate on Android: the best format by `rank`, then the fewest channels,
/// at `rate`. The rate need not be in `configs`: what cpal lists for Android's
/// default input stops at 192 kHz (see [`crate::android_inputs`]).
fn config_at_rate(
    configs: &[cpal::SupportedStreamConfigRange],
    rank: &dyn Fn(cpal::SampleFormat) -> u8,
    rate: u32,
) -> Option<cpal::SupportedStreamConfig> {
    configs
        .iter()
        .max_by_key(|c| (rank(c.sample_format()), std::cmp::Reverse(c.channels())))
        .map(|c| {
            cpal::SupportedStreamConfig::new(
                c.channels(),
                rate,
                *c.buffer_size(),
                c.sample_format(),
            )
        })
}

/// On ALSA, the setting with the lowest real rate (deepest format first), for
/// a maximum rate below every rate the hardware has.
fn lowest_real_config(
    caps: Option<&AlsaCaps>,
    rank: &dyn Fn(cpal::SampleFormat) -> u8,
) -> Option<cpal::SupportedStreamConfig> {
    caps?
        .configs
        .iter()
        .min_by_key(|c| {
            (
                c.min_sample_rate(),
                std::cmp::Reverse(rank(c.sample_format())),
            )
        })
        .map(|c| c.clone().with_sample_rate(c.min_sample_rate()))
}

/// The cpal sample formats to look for, best first, for a user's max bit depth.
/// Empty for auto (0): accept any format. Above 16 bits, F32 is a fallback (and
/// the only deeper format Android's AAudio backend opens).
fn preferred_formats_for_bit_depth(max_bit_depth: u16) -> &'static [cpal::SampleFormat] {
    use cpal::SampleFormat::{F32, I16, I24, I32};
    match max_bit_depth {
        1..=16 => &[I16],
        17..=24 => &[I24, I32, F32],
        25..=32 => &[I32, F32, I24],
        _ => &[],
    }
}

/// Open an input device and create a capture stream.
/// If `device_name` is Some, look up that device by name; otherwise use the default.
/// If `requested_max_rate` > 0, try to negotiate the highest rate up to that value.
/// If `max_bit_depth` > 0, prefer a config with matching bit depth (16 -> I16, 24/32 -> I32).
/// If `requested_channels` > 0, prefer that channel count (1=mono, 2=stereo).
/// For a device with more than 2 channels, `pick` (0-based channels, a pair or
/// one) chooses which are recorded instead; see [`ChannelMap::new`].
pub fn open_mic(
    requested_max_rate: u32,
    device_name: Option<&str>,
    max_bit_depth: u16,
    requested_channels: u16,
    pick: &[u32],
    pick_averaged: bool,
    on_disconnect: impl Fn() + Send + Sync + 'static,
) -> Result<MicState, String> {
    let host = cpal::default_host();
    let alsa = is_alsa(&host);
    // On ALSA several PCMs share a description, so a name from the device
    // list is looked up in that same list, which knows the PCM it stands for
    // and the settings its hardware has. Building the list opens each PCM
    // (about 0.4 s).
    let mut listed_name = None;
    let mut caps: Option<AlsaCaps> = None;
    let device = if let Some(name) = device_name {
        let row = alsa
            .then(|| alsa_input_devices(&host))
            .into_iter()
            .flatten()
            .find(|row| row.info.name == name || row.alsa_name == name);
        if let Some(row) = row.as_ref().filter(|row| row.info.in_use) {
            return Err(format!(
                "{} is in use. Close other programs that record from it or play to it, \
                 or choose another microphone.",
                row.info.name
            ));
        }
        let alsa_found = row.map(|row| {
            listed_name = Some(row.info.name);
            caps = Some(row.caps);
            row.device
        });
        // Try to find the requested device by name
        let found = alsa_found.or_else(|| {
            if alsa {
                return None;
            }
            host.input_devices().ok().and_then(|mut devs| {
                devs.find(|d| {
                    d.description()
                        .ok()
                        .map(|desc| desc.name() == name)
                        .unwrap_or(false)
                })
            })
        });
        match found {
            Some(d) => d,
            None => {
                eprintln!(
                    "Requested device '{}' not found, falling back to default",
                    name
                );
                host.default_input_device()
                    .ok_or_else(|| "No microphone found. Check your audio settings.".to_string())?
            }
        }
    } else {
        host.default_input_device()
            .ok_or_else(|| "No microphone found. Check your audio settings.".to_string())?
    };

    // On ALSA the default device (`default`) records from the sound server's
    // default source, so it gets that source's settings.
    if alsa && caps.is_none() {
        let id = device
            .id()
            .map(|id| id.id().to_string())
            .unwrap_or_default();
        let mut ctx = crate::alsa_sources::AlsaContext::new();
        caps = Some(alsa_caps(&id, &device, &input_configs(&device), &mut ctx));
    }
    // The system default is named after the device behind it (such as
    // "DUO-CAPTURE EX") when the sound server says which one it is.
    let source = caps.as_ref().and_then(|c| c.identity.clone());
    let server_source = caps.as_ref().and_then(|c| c.server_source);
    let pcm_id = device
        .id()
        .map(|id| id.id().to_string())
        .unwrap_or_default();
    let is_usb = source.as_ref().is_some_and(|s| s.is_usb) && !(alsa && keeps_server_name(&pcm_id));
    let device_name = listed_name
        .or_else(|| source.as_ref().map(|s| s.name.clone()))
        .unwrap_or_else(|| {
            device
                .description()
                .map(|d| d.name().to_string())
                .unwrap_or_else(|_| "Unknown".into())
        });
    let android = if cfg!(target_os = "android") {
        crate::android_inputs::recorded_input(&host, &device)
    } else {
        None
    };
    // The settings to choose from: on ALSA only the ones the hardware has, on
    // Android the ones with as many channels as the microphone has (a rate
    // picked by hand can be any in the list), elsewhere everything the device
    // reports.
    let all_configs: Vec<cpal::SupportedStreamConfigRange> = match (&caps, &android) {
        (Some(c), _) => c.configs.clone(),
        (None, Some(real)) => within_channels(input_configs(&device), real.max_channels),
        (None, None) => input_configs(&device),
    };
    let real_bits = caps.as_ref().and_then(|c| c.real_bits);
    let rank = |f: cpal::SampleFormat| format_rank(f, real_bits);
    let supported_rates = collect_supported_rates(&all_configs);
    let device_channels = all_configs.iter().map(|c| c.channels()).max().unwrap_or(0);
    // A device with more than 2 channels opens a setting with enough channels
    // for the pick, whatever the Mono/Stereo setting.
    let wide = device_channels > 2;
    let pick: &[u32] =
        if wide && !pick.is_empty() && pick.iter().all(|&c| (c as u16) < device_channels) {
            pick
        } else {
            &[]
        };

    let pref_fmts = preferred_formats_for_bit_depth(max_bit_depth);

    let android_rate = android
        .filter(|_| requested_max_rate == 0)
        .map(|real| real.auto_rate);

    // On ALSA and Android, Auto takes the highest real rate below: the device
    // default is cpal's guess (48 kHz when offered), which would record a
    // 384 kHz bat microphone at 48 kHz.
    let config = if caps.is_none()
        && android_rate.is_none()
        && requested_max_rate == 0
        && pref_fmts.is_empty()
        && requested_channels == 0
        && !wide
    {
        // Full auto mode: use the device's preferred/native config.
        let default_cfg = device
            .default_input_config()
            .map_err(|e| format!("Failed to get mic config: {}", e))?;
        eprintln!(
            "Mic config negotiation: full auto, using device default {}Hz {:?} (supported rates: {:?})",
            default_cfg.sample_rate(),
            default_cfg.sample_format(),
            supported_rates
        );
        default_cfg
    } else {
        // At least one preference set (or ALSA, or Android) — negotiate from the configs.
        // Filter by preferred format if set
        // Keep the configs of the first preferred format the device offers.
        let preferred = pref_fmts.iter().find_map(|&fmt| {
            let filtered: Vec<_> = all_configs
                .iter()
                .filter(|c| c.sample_format() == fmt)
                .cloned()
                .collect();
            (!filtered.is_empty()).then_some(filtered)
        });
        let format_filtered: Vec<_> = match preferred {
            Some(filtered) => filtered,
            None => {
                if !pref_fmts.is_empty() {
                    eprintln!(
                        "Mic config: no configs with formats {:?}, ignoring bit depth preference",
                        pref_fmts
                    );
                }
                all_configs.clone()
            }
        };

        // Filter by channel count if set. A wide device needs enough channels
        // for the pick; the fewest that are enough come first.
        let chan_filtered: Vec<_> = if wide {
            let needed = channels_needed_for_pick(pick);
            let mut filtered: Vec<_> = format_filtered
                .iter()
                .filter(|c| c.channels() >= needed)
                .cloned()
                .collect();
            filtered.sort_by_key(|c| c.channels());
            if filtered.is_empty() {
                format_filtered
            } else {
                filtered
            }
        } else if requested_channels > 0 {
            let filtered: Vec<_> = format_filtered
                .iter()
                .filter(|c| c.channels() == requested_channels)
                .cloned()
                .collect();
            if filtered.is_empty() {
                eprintln!(
                    "Mic config: no configs with {} channels, ignoring channel preference",
                    requested_channels
                );
                format_filtered
            } else {
                filtered
            }
        } else {
            format_filtered
        };
        // With depth on Auto, try the deepest format first: the rate search
        // takes the first config that has the rate, and hosts list I16 first
        // (AAudio lists I16 before F32 at every rate). Bit-depth detection
        // writes a 16-bit device's audio as 16-bit anyway. When the hardware's
        // depth is known, a container of exactly that depth comes first.
        let mut chan_filtered = chan_filtered;
        chan_filtered.sort_by_key(|c| std::cmp::Reverse(rank(c.sample_format())));

        // Now negotiate sample rate from the filtered configs
        let negotiated = if requested_max_rate > 0 {
            negotiate_sample_rate_from(&chan_filtered, requested_max_rate)
        } else if let Some(rate) = android_rate {
            config_at_rate(&chan_filtered, &rank, rate)
        } else {
            highest_rate_config(&chan_filtered, &rank)
        };

        match negotiated {
            Some(cfg) => {
                eprintln!(
                    "Mic config negotiation: {}Hz {:?} {}ch (requested: max_rate={}, max_bits={}, channels={})",
                    cfg.sample_rate(), cfg.sample_format(), cfg.channels(),
                    requested_max_rate, max_bit_depth, requested_channels,
                );
                cfg
            }
            None => match lowest_real_config(caps.as_ref(), &rank) {
                // No real rate at or below the requested maximum: the lowest
                // real one, rather than a converted rate.
                Some(cfg) => {
                    eprintln!(
                        "Mic config negotiation: no real rate up to {}Hz, using the lowest: {}Hz {:?} {}ch",
                        requested_max_rate,
                        cfg.sample_rate(),
                        cfg.sample_format(),
                        cfg.channels()
                    );
                    cfg
                }
                None => {
                    eprintln!("Mic config negotiation: no matching config, using device default");
                    device
                        .default_input_config()
                        .map_err(|e| format!("Failed to get mic config: {}", e))?
                }
            },
        }
    };

    let format = detect_format(&config);
    let sample_rate = config.sample_rate();
    let period = alsa
        .then(|| alsa_period(sample_rate, *config.buffer_size()))
        .flatten();
    let mut stream_config: cpal::StreamConfig = config.into();
    if let Some(frames) = period {
        stream_config.buffer_size = cpal::BufferSize::Fixed(frames);
    }
    let channels = stream_config.channels as usize;
    let map = ChannelMap::new(
        channels,
        device_channels as usize,
        pick,
        pick_averaged,
        requested_channels == 2,
    );
    let stored_channels = map.out_channels();
    let map_desc = format!("{map:?}");
    // A 16-bit device with several channels mixed to mono is stored as 24-bit,
    // keeping the half steps of the mix. Detection still writes it as 16-bit
    // when every channel carries the same audio.
    let mix_i16_deeper = format == NativeSampleFormat::I16 && map.average && map.sources.len() > 1;
    let storage_format = if mix_i16_deeper {
        NativeSampleFormat::I24
    } else {
        format
    };

    let buffer = Arc::new(Mutex::new(RecordingBuffer::new(
        storage_format,
        sample_rate,
        stored_channels as u16,
    )));
    let is_recording = Arc::new(AtomicBool::new(false));
    let is_streaming = Arc::new(AtomicBool::new(false));
    let emitter_stop = Arc::new(AtomicBool::new(false));

    let buf = buffer.clone();
    let rec = is_recording.clone();
    let strm = is_streaming.clone();

    let mic_gone = {
        let (buffer, closed) = (buffer.clone(), emitter_stop.clone());
        let (recording, streaming) = (is_recording.clone(), is_streaming.clone());
        let told = AtomicBool::new(false);
        Arc::new(move || {
            if closed.load(Ordering::Relaxed) || told.swap(true, Ordering::Relaxed) {
                return;
            }
            eprintln!("The mic was disconnected");
            end_with_mic(&recording, &streaming, &buffer);
            on_disconnect();
        })
    };
    let watch = server_source.and_then(|index| {
        let mic_gone = mic_gone.clone();
        crate::alsa_sources::SourceWatch::new(index, move || mic_gone())
    });

    let failing = buffer.clone();
    let err_callback = move |err: cpal::Error| {
        eprintln!("Audio stream error: {}", err);
        match stream_error(err.kind()) {
            StreamError::Disconnected => mic_gone(),
            StreamError::Overrun => {
                if let Ok(mut buf) = failing.lock() {
                    buf.loss.overrun();
                }
            }
            StreamError::Other => {}
        }
    };

    let stream = match format {
        NativeSampleFormat::I16 => device.build_input_stream(
            stream_config,
            move |data: &[i16], _: &cpal::InputCallbackInfo| {
                if mix_i16_deeper {
                    let mixed: Vec<i32> = data
                        .chunks_exact(channels)
                        .map(|f| mix_i16_top_aligned(&f[map.sources.clone()]))
                        .collect();
                    let mut buf = buf.lock().unwrap();
                    buf.note_i32_bits(&mixed);
                    let recording = rec.load(Ordering::Relaxed);
                    if recording || strm.load(Ordering::Relaxed) {
                        buf.push_i32(&mixed, recording);
                    }
                    return;
                }
                let mut buf = buf.lock().unwrap();
                let recording = rec.load(Ordering::Relaxed);
                if !recording && !strm.load(Ordering::Relaxed) {
                    return;
                }
                // Not averaged here (that is `mix_i16_deeper`), so `mix` is unused.
                let stored = map.store(data, |f| f[0]);
                buf.push_i16(&stored, recording);
            },
            err_callback,
            None,
        ),
        NativeSampleFormat::I24 => device.build_input_stream(
            stream_config,
            move |data: &[cpal::I24], _: &cpal::InputCallbackInfo| {
                // cpal's I24 holds the value in the low 24 bits; I24 storage uses
                // the top 24 bits of the i32, as I32 does.
                let data: Vec<i32> = data.iter().map(|&s| i24_to_top_aligned(s)).collect();
                store_i32_callback(&buf, &rec, &strm, &data, &map);
            },
            err_callback,
            None,
        ),
        NativeSampleFormat::I32 => device.build_input_stream(
            stream_config,
            move |data: &[i32], _: &cpal::InputCallbackInfo| {
                store_i32_callback(&buf, &rec, &strm, data, &map);
            },
            err_callback,
            None,
        ),
        NativeSampleFormat::F32 => device.build_input_stream(
            stream_config,
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                // Detection sees the samples as stored (after any mono mix)
                // whenever the stream runs, so the depth is known when a
                // recording starts.
                let stored =
                    map.store(data, |frame| frame.iter().sum::<f32>() / frame.len() as f32);
                let mut buf = buf.lock().unwrap();
                buf.note_f32_bits(&stored);
                let recording = rec.load(Ordering::Relaxed);
                if !recording && !strm.load(Ordering::Relaxed) {
                    return;
                }
                buf.push_f32(&stored, recording);
            },
            err_callback,
            None,
        ),
    }
    .map_err(|e| format!("Failed to open microphone: {}", e))?;

    stream
        .play()
        .map_err(|e| format!("Failed to start mic stream: {}", e))?;

    eprintln!(
        "Mic opened: {} ch={} map={} sr={} fmt={:?} supported_rates={:?}",
        device_name, channels, map_desc, sample_rate, format, supported_rates
    );

    Ok(MicState {
        stream: SendStream(stream),
        buffer,
        is_recording,
        is_streaming,
        emitter_stop,
        format,
        sample_rate,
        channels: stored_channels as u16,
        device_channels,
        device_name,
        source,
        is_usb,
        supported_sample_rates: supported_rates,
        recovery: crate::recovery::RecoveryHandle::default(),
        _watch: watch,
    })
}

/// What an error of an open cpal stream means for the recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamError {
    /// The mic is gone, and the stream gives no more sound.
    Disconnected,
    /// The audio system dropped sound.
    Overrun,
    /// The recording goes on. Sound that doesn't arrive is measured by `LossMeter`.
    Other,
}

fn stream_error(kind: cpal::ErrorKind) -> StreamError {
    match kind {
        cpal::ErrorKind::DeviceNotAvailable => StreamError::Disconnected,
        cpal::ErrorKind::Xrun => StreamError::Overrun,
        // `StreamInvalidated` and `DeviceChanged` also come when another mic becomes
        // the system's default while this one still records.
        _ => StreamError::Other,
    }
}

/// Ends the recording and listening of a mic that was disconnected. The recording
/// stays in `buffer` and its `.part` file until the app stops it. The sound server
/// can send another mic's sound from now on, which is not kept.
pub fn end_with_mic(
    is_recording: &AtomicBool,
    is_streaming: &AtomicBool,
    buffer: &Mutex<RecordingBuffer>,
) {
    is_recording.store(false, Ordering::Relaxed);
    is_streaming.store(false, Ordering::Relaxed);
    if let Ok(mut buffer) = buffer.lock() {
        buffer.loss.mic_gone();
    }
}

/// The whole recording as a WAV file (no GUANO), in `write_format`.
pub fn encode_native_wav(buffer: &RecordingBuffer) -> Result<Vec<u8>, String> {
    use oversample_core::audio::wav::{header_bytes, WavWriteFormat};
    let data = buffer.data_bytes();
    let format = WavWriteFormat {
        sample_rate: buffer.sample_rate,
        channels: buffer.channels,
        bits_per_sample: buffer.write_format.bits_per_sample(),
        is_float: buffer.write_format.is_float(),
    };
    let mut wav = header_bytes(&format, data.len() as u64, 0);
    wav.extend_from_slice(&data);
    Ok(wav)
}

/// What `stop_recording` does with a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopPlan {
    /// The samples were streamed to a `.part` file during the recording:
    /// finish that file and move it to the save folder (or shared storage).
    FinishStreamedFile,
    /// "To memory": hand the samples to the frontend and write nothing.
    KeepInMemory,
    /// A "To file" recording that could not stream to disk (no `.part` file
    /// could be made): write the WAV from memory at stop.
    WriteFileFromMemory,
}

/// The plan for a stopped recording. `streamed` is whether a `.part` writer
/// was installed at start; once it was, the samples are on disk and no longer
/// in memory, so the file is finished even for a "To memory" recording.
pub fn stop_plan(streamed: bool, to_memory: bool) -> StopPlan {
    match (streamed, to_memory) {
        (true, _) => StopPlan::FinishStreamedFile,
        (false, true) => StopPlan::KeepInMemory,
        (false, false) => StopPlan::WriteFileFromMemory,
    }
}

/// The samples of a recording kept in memory, for the frontend: the values a
/// WAV of this recording holds ([`RecordingBuffer::data_bytes`] in
/// `write_format`, read back as f32), interleaved L/R when stereo. Written
/// again at the same depth, 16- and 24-bit PCM and float samples give the same
/// bytes as the native WAV. 32-bit PCM keeps only f32 precision (24 bits).
pub fn memory_samples(buffer: &RecordingBuffer) -> Vec<f32> {
    use oversample_core::audio::wav::{decode_pcm, SampleEncoding};
    let encoding = match buffer.write_format {
        NativeSampleFormat::I16 => SampleEncoding::I16,
        NativeSampleFormat::I24 => SampleEncoding::I24,
        NativeSampleFormat::I32 => SampleEncoding::I32,
        NativeSampleFormat::F32 => SampleEncoding::F32,
    };
    decode_pcm(&buffer.data_bytes(), encoding)
}

/// Optional GPS location for GUANO metadata.
pub struct RecordingLocation {
    pub latitude: f64,
    pub longitude: f64,
    pub elevation: Option<f64>,
    pub accuracy: Option<f64>,
}

/// Parameters for building GUANO metadata in the Tauri backend.
/// Consolidates location, device model, mic info, and app version.
pub struct TauriGuanoParams {
    pub connection_type: Option<String>,
    pub location: Option<RecordingLocation>,
    pub device_make: Option<String>,
    pub device_model: Option<String>,
    pub mic_name: Option<String>,
    pub mic_make: Option<String>,
    pub app_version: String,
    pub is_mobile: bool,
    /// Pre-roll duration (seconds) seeded at record start, for the GUANO
    /// `OVRS|Preroll` field. `None` when no pre-roll was used.
    pub preroll_secs: Option<f64>,
    pub lost: Option<LostSound>,
}

/// The GUANO mic fields for a cpal recording: interface, name and make.
/// A USB device the system named (Linux) is "USB" with its name and maker;
/// anything else is the audio host ("ALSA", "WASAPI", ...) and "Internal".
pub fn guano_mic_fields(
    source: Option<&crate::alsa_sources::SourceIdentity>,
    host_name: String,
) -> (Option<String>, Option<String>, Option<String>) {
    match source {
        Some(s) if s.is_usb => (
            Some("USB".to_string()),
            Some(s.name.clone()),
            s.manufacturer.clone(),
        ),
        _ => (Some(host_name), Some("Internal".to_string()), None),
    }
}

/// The mic fields [`build_tauri_guano`] writes: the name and make only for a
/// USB mic, and "Internal" as the name of any other mic.
pub fn guano_mic(params: &TauriGuanoParams) -> oversample_ipc::mic::RecordingMic {
    let is_usb = params
        .connection_type
        .as_deref()
        .is_some_and(|c| c.contains("USB"));
    oversample_ipc::mic::RecordingMic {
        interface: params.connection_type.clone(),
        name: if is_usb {
            params.mic_name.clone()
        } else {
            Some("Internal".to_string())
        },
        make: if is_usb {
            params.mic_make.clone()
        } else {
            None
        },
    }
}

/// When a recording of `num_samples` frames that ended at `end` began. The
/// GUANO timestamp and the file name both use it.
pub fn recording_start(
    end: &chrono::DateTime<chrono::Local>,
    sample_rate: u32,
    num_samples: usize,
) -> chrono::DateTime<chrono::Local> {
    let duration_secs = num_samples as f64 / sample_rate.max(1) as f64;
    *end - chrono::Duration::milliseconds((duration_secs * 1000.0) as i64)
}

/// The `batcap_YYYYMMDD_HHMMSS.wav` name of a recording that began at `start`.
pub fn recording_file_name(start: &chrono::DateTime<chrono::Local>) -> String {
    start.format("batcap_%Y%m%d_%H%M%S.wav").to_string()
}

/// Build GUANO metadata for a Tauri-side recording using the shared builder.
/// `timestamp` is chrono::DateTime<chrono::Local> from the stop time;
/// the actual recording start is computed by subtracting duration.
pub fn build_tauri_guano(
    sample_rate: u32,
    num_samples: usize,
    filename: &str,
    timestamp: &chrono::DateTime<chrono::Local>,
    params: &TauriGuanoParams,
) -> oversample_core::audio::guano::GuanoMetadata {
    use oversample_core::audio::guano::{self, LostIn, RecordingGuanoExtra};

    let lost_in = |source| match source {
        RecordingSource::Cpal => LostIn::AudioSystem,
        RecordingSource::Usb => LostIn::Usb,
    };
    let duration_secs = num_samples as f64 / sample_rate as f64;
    let start_time = recording_start(timestamp, sample_rate, num_samples);
    let ts = start_time.format("%Y-%m-%dT%H:%M:%S%:z").to_string();

    let mic = guano_mic(params);
    let extra = RecordingGuanoExtra {
        mic_interface: mic.interface,
        mic_name: mic.name,
        mic_audio_device: None, // Web Audio API only — not applicable to native
        mic_make: mic.make,
        loc_position: params.location.as_ref().map(|l| (l.latitude, l.longitude)),
        loc_elevation: params.location.as_ref().and_then(|l| l.elevation),
        loc_accuracy: params.location.as_ref().and_then(|l| l.accuracy),
        device_make: if params.is_mobile {
            params.device_make.clone()
        } else {
            None
        },
        device_model: if params.is_mobile {
            params.device_model.clone()
        } else {
            None
        },
        preroll_secs: params.preroll_secs,
        // Only the web build reads a mic that filters (over WebUSB).
        mic_highpass_hz: None,
        lost_secs: None,
        cut_out: params.lost.map(|l| (lost_in(l.source), l.secs)),
    };

    guano::build_recording_guano(
        sample_rate,
        duration_secs,
        filename,
        true, // is_tauri
        params.is_mobile,
        &extra,
        &ts,
        &params.app_version,
    )
}

/// Get f32 version of all recorded samples (for frontend spectrogram/display),
/// interleaved L/R when the buffer is stereo.
pub fn get_samples_f32(buffer: &RecordingBuffer) -> Vec<f32> {
    match buffer.format {
        NativeSampleFormat::I16 => buffer
            .samples_i16
            .iter()
            .map(|&s| s as f32 / 32768.0)
            .collect(),
        NativeSampleFormat::I24 | NativeSampleFormat::I32 => buffer
            .samples_i32
            .iter()
            .map(|&s| s as f32 / 2147483648.0)
            .collect(),
        NativeSampleFormat::F32 => buffer.samples_f32.clone(),
    }
}

/// Write WAV data to a raw POSIX file descriptor (from Android ContentResolver).
/// Closes the fd after writing. Only used on Android.
#[cfg(unix)]
pub fn write_wav_to_fd(fd: i32, wav_data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::io::FromRawFd;

    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    file.write_all(wav_data)
        .map_err(|e| format!("Failed to write WAV to fd {}: {}", fd, e))?;
    // File is dropped here, which closes the fd
    Ok(())
}

/// Stub for Windows (fd-passing is Android-only).
#[cfg(not(unix))]
pub fn write_wav_to_fd(_fd: i32, _wav_data: &[u8]) -> Result<(), String> {
    Err("write_wav_to_fd is only supported on Android".into())
}

/// Start the background emitter thread that sends audio chunks to the frontend.
///
/// The thread also does best-effort disk flushing for crash-recovery: when a
/// `RecoveryWriter` is installed (by `mic_start_recording`), any native-format
/// samples appended since the last tick are written to the `.wav.part` file.
/// Disk I/O happens outside the buffer lock to avoid stalling the audio callback.
pub fn start_emitter(
    buffer: Arc<Mutex<RecordingBuffer>>,
    stop_flag: Arc<AtomicBool>,
    recovery: crate::recovery::RecoveryHandle,
) {
    std::thread::spawn(move || {
        let mut tick: u32 = 0;
        while !stop_flag.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(80));
            // Streamed samples are pulled by the frontend via the
            // `mic_pull_audio` command (raw f32 bytes) instead of being pushed
            // as a JSON "mic-audio-chunk" event: `pending_f32` accumulates until
            // the frontend drains it. This thread only does crash-recovery disk
            // flushing below.

            // Flush new samples to disk every ~240 ms (every 3rd tick) to
            // amortize open/write cost. Only happens when a recovery writer
            // is installed (i.e. streaming-to-disk mode). We hold the writer
            // lock across the drain+write so the stop command can't race us
            // and consume the writer mid-flush (which would silently drop
            // the bytes we just drained).
            tick = tick.wrapping_add(1);
            if tick % 3 == 0 {
                if let Ok(mut wg) = recovery.writer.lock() {
                    if wg.is_some() {
                        let bytes = {
                            let mut buf = match buffer.lock() {
                                Ok(b) => b,
                                Err(_) => continue,
                            };
                            crate::recovery::drain_buffer_bytes(&mut buf)
                        };
                        if !bytes.is_empty() {
                            if let Some(writer) = wg.as_mut() {
                                if let Err(e) = writer.append_bytes(&bytes) {
                                    eprintln!("recovery flush failed: {}", e);
                                }
                            }
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use oversample_core::audio::wav::parse_wav_header;

    /// Prints the microphone list this machine gives, in order. Opens real
    /// audio devices, so it only runs when asked for:
    /// `cargo test -p oversample-desktop print_input_devices -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn print_input_devices() {
        let start = std::time::Instant::now();
        let devices = list_input_devices();
        let took = start.elapsed();
        for d in &devices {
            let ranges = &d.sample_rate_ranges;
            let mut spans: Vec<(u32, u32)> = ranges.iter().map(|r| (r.min, r.max)).collect();
            spans.sort_unstable();
            spans.dedup();
            let spans: Vec<String> = spans
                .iter()
                .map(|&(a, b)| {
                    if a == b {
                        a.to_string()
                    } else {
                        format!("{a}-{b}")
                    }
                })
                .collect();
            let mut formats: Vec<&str> = ranges.iter().map(|r| r.format.as_str()).collect();
            formats.sort_unstable();
            formats.dedup();
            let mut channels: Vec<u16> = ranges.iter().map(|r| r.channels).collect();
            channels.sort_unstable();
            channels.dedup();
            println!(
                "{}{} | {} settings | rates {} | formats {} | channels {:?}",
                d.name,
                if d.is_default { " [default]" } else { "" },
                ranges.len(),
                spans.join(", "),
                formats.join(", "),
                channels
            );
        }
        println!("{} devices in {:?}", devices.len(), took);
        let host = cpal::default_host();
        if is_alsa(&host) {
            for row in alsa_input_devices(&host) {
                println!(
                    "{}{} opens {:?} (ALSA name {:?}; usb={} maker={:?} source={:?}; rates {:?}; hardware rates {:?} depth {:?})",
                    row.info.name,
                    if row.info.in_use { " [in use]" } else { "" },
                    row.device.id().map(|id| id.id().to_string()),
                    row.alsa_name,
                    row.info.is_usb,
                    row.info.manufacturer,
                    row.info.source_name,
                    oversample_ipc::mic::listed_rates(&row.info.sample_rate_ranges),
                    row.info.hardware_rates,
                    row.info.hardware_depth,
                );
            }
        }
    }

    /// Records 9 s from the real microphone. After 3 s the app does not take its
    /// sound for 2 s, as when the computer is too busy. Prints how much sound is
    /// missing, by the length of the recording and by `LossMeter`. No sound is
    /// kept. It only runs when asked for:
    /// `cargo test -p oversample-desktop stalled_capture -- --ignored --nocapture`
    /// `scripts/pipewire-block-test.sh` runs it without the stall, on a virtual mic,
    /// for each length of PipeWire's cycle.
    #[test]
    #[ignore]
    fn stalled_capture_is_reported() {
        let name = std::env::var("OVERSAMPLE_TEST_MIC").ok();
        let m = open_mic(0, name.as_deref(), 0, 1, &[], false, || {}).expect("open the mic");
        let secs = |s: f64| std::thread::sleep(std::time::Duration::from_secs_f64(s));
        let stall = std::env::var("OVERSAMPLE_TEST_STALL").map_or(2.0, |s| s.parse().unwrap());
        secs(1.0);
        let start = now_ms();
        m.is_recording.store(true, Ordering::Relaxed);
        secs(3.0);
        let buffer = m.buffer.lock().unwrap();
        secs(stall);
        drop(buffer);
        secs(4.0);
        let now = now_ms();
        m.is_recording.store(false, Ordering::Relaxed);
        let buf = m.buffer.lock().unwrap();
        let recorded = buf.total_samples as f64 / f64::from(buf.sample_rate);
        let lost = buf
            .loss
            .at_stop(RecordingSource::Cpal, buf.sample_rate, now);
        let missing = (now - start) / 1000.0 - recorded;
        println!(
            "{} at {} Hz: {recorded:.2} s recorded, {missing:.2} s missing, reported: {lost:?}",
            m.device_name, m.sample_rate
        );
        let reported = lost.map_or(0.0, |l| l.secs);
        assert!((reported - missing).abs() < 0.3);
    }

    #[test]
    fn only_a_disconnect_ends_the_recording() {
        use cpal::ErrorKind as Kind;
        for kind in [
            Kind::Xrun,
            Kind::StreamInvalidated,
            Kind::DeviceChanged,
            Kind::DeviceBusy,
            Kind::BackendError,
            Kind::RealtimeDenied,
        ] {
            assert_ne!(stream_error(kind), StreamError::Disconnected, "{kind:?}");
        }
        assert_eq!(
            stream_error(Kind::DeviceNotAvailable),
            StreamError::Disconnected
        );
        assert_eq!(stream_error(Kind::Xrun), StreamError::Overrun);
    }

    #[test]
    fn the_alsa_buffer_holds_two_of_pipewires_longest_cycles() {
        use cpal::SupportedBufferSize::{Range, Unknown};
        let any = Range {
            min: 1,
            max: 1 << 20,
        };
        assert_eq!(alsa_period(48_000, any), Some(2048));
        assert_eq!(alsa_period(192_000, any), Some(8192));
        assert_eq!(alsa_period(44_100, any), Some(1882));
        assert_eq!(
            alsa_period(48_000, Range { min: 64, max: 1024 }),
            Some(1024)
        );
        assert_eq!(alsa_period(48_000, Unknown), None);
    }

    /// Records from the real microphone until it is unplugged, for up to 20 s, and
    /// checks that the recording ends then. No sound is kept. It only runs when
    /// asked for:
    /// `cargo test -p oversample-desktop unplugged_mic -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn unplugged_mic() {
        let name = std::env::var("OVERSAMPLE_TEST_MIC").ok();
        let (tell, told) = std::sync::mpsc::channel();
        let m = open_mic(0, name.as_deref(), 0, 1, &[], false, move || {
            tell.send(now_ms()).unwrap();
        })
        .expect("open the mic");
        let start = now_ms();
        m.is_recording.store(true, Ordering::Relaxed);
        let secs = std::time::Duration::from_secs;
        let unplugged = told.recv_timeout(secs(20)).expect("not unplugged");
        // The sound server goes on with another mic, which is not recorded.
        std::thread::sleep(secs(2));
        let buf = m.buffer.lock().unwrap();
        let recorded = buf.total_samples as f64 / f64::from(buf.sample_rate);
        let lost = buf
            .loss
            .at_stop(RecordingSource::Cpal, buf.sample_rate, now_ms());
        let until = (unplugged - start) / 1000.0;
        println!(
            "{}: unplugged at {until:.2} s, {recorded:.2} s recorded, {lost:?}",
            m.device_name
        );
        assert!((until - recorded).abs() < 0.3);
        assert_eq!(lost, None);
        assert!(told.try_recv().is_err(), "told twice");
    }

    /// Opens "System default" with every setting on Auto and Channels on Mono
    /// (as the app does), records about one second, prints what was opened and
    /// what each sound card's capture device is running at, then closes it.
    /// Uses the real microphone, so it only runs when asked for:
    /// `cargo test -p oversample-desktop capture_system_default -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn capture_system_default() {
        // OVERSAMPLE_TEST_MIC=<row name> opens that row instead.
        let name = std::env::var("OVERSAMPLE_TEST_MIC").ok();
        let m = open_mic(0, name.as_deref(), 0, 1, &[], false, || {}).expect("open the mic");
        println!(
            "opened: name={:?} sr={} fmt={:?} channels stored={} device_channels={} supported_rates={:?}",
            m.device_name, m.sample_rate, m.format, m.channels, m.device_channels,
            m.supported_sample_rates
        );
        println!(
            "GUANO mic fields (interface, name, make): {:?}",
            guano_mic_fields(m.source.as_ref(), "ALSA".into())
        );
        m.is_recording.store(true, Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(1000));
        if let Ok(cards) = std::fs::read_dir("/proc/asound") {
            let mut paths: Vec<_> = cards
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("card"))
                })
                .collect();
            paths.sort();
            for card in paths {
                for pcm in std::fs::read_dir(&card).into_iter().flatten().flatten() {
                    let name = pcm.file_name().to_string_lossy().to_string();
                    if name.starts_with("pcm") && name.ends_with('c') {
                        let hw = std::fs::read_to_string(pcm.path().join("sub0/hw_params"))
                            .unwrap_or_default();
                        println!(
                            "{}/{}: {}",
                            card.display(),
                            name,
                            hw.lines()
                                .filter(|l| !l.starts_with("period") && !l.starts_with("buffer"))
                                .collect::<Vec<_>>()
                                .join("; ")
                        );
                    }
                }
            }
        }
        m.is_recording.store(false, Ordering::Relaxed);
        let mut buf = m.buffer.lock().unwrap();
        let frames = buf.total_samples;
        let detected = buf.detected_bits();
        let write = buf.choose_write_format();
        drop(buf);
        println!(
            "recorded {frames} frames ({:.2} s); bits in use {:?}; would write {:?}",
            frames as f64 / m.sample_rate.max(1) as f64,
            detected,
            write
        );
        drop(m);
    }

    /// Hardware test: a "To memory" recording from a real mic, done the way
    /// `mic_start_recording` and `stop_recording` do it, writes no file and
    /// hands over samples that a later save writes as the native WAV's bytes.
    /// Run with `cargo test -p oversample-desktop to_memory_capture -- --ignored
    /// --nocapture`; OVERSAMPLE_TEST_MIC=<row name> picks the device.
    #[test]
    #[ignore]
    fn to_memory_capture() {
        let name = std::env::var("OVERSAMPLE_TEST_MIC").ok();
        let m = open_mic(0, name.as_deref(), 0, 2, &[], false, || {}).expect("open the mic");
        start_emitter(m.buffer.clone(), m.emitter_stop.clone(), m.recovery.clone());
        std::thread::sleep(std::time::Duration::from_millis(300));
        {
            let mut buf = m.buffer.lock().unwrap();
            buf.clear();
            buf.to_memory = true;
            buf.choose_write_format();
            m.is_recording.store(true, Ordering::Relaxed);
        }
        std::thread::sleep(std::time::Duration::from_millis(1000));
        m.is_recording.store(false, Ordering::Relaxed);
        // Recording to memory installs no recovery writer, so nothing reaches
        // disk while recording either.
        let streamed = m.recovery.writer.lock().unwrap().is_some();
        let buf = m.buffer.lock().unwrap();
        assert_eq!(stop_plan(streamed, buf.to_memory), StopPlan::KeepInMemory);
        let samples = memory_samples(&buf);
        println!(
            "{}: {} frames x {} channels at {} Hz, written as {:?}",
            m.device_name, buf.total_samples, buf.channels, buf.sample_rate, buf.write_format
        );
        assert!(buf.total_samples > 0);
        assert_eq!(samples.len(), buf.total_samples * buf.channels as usize);
        if buf.write_format != NativeSampleFormat::I32 {
            assert_eq!(frontend_data_bytes(&buf), buf.data_bytes());
        }
        drop(buf);
        m.emitter_stop.store(true, Ordering::Relaxed);
        drop(m);
    }

    fn range(
        channels: u16,
        min: u32,
        max: u32,
        format: cpal::SampleFormat,
    ) -> cpal::SupportedStreamConfigRange {
        cpal::SupportedStreamConfigRange::new(
            channels,
            min,
            max,
            cpal::SupportedBufferSize::Unknown,
            format,
        )
    }

    /// What a converting PCM (plughw:, or PipeWire's `default`) reports: any
    /// rate from `min`, 1 to 64 channels, several formats.
    fn converted(min: u32) -> Vec<cpal::SupportedStreamConfigRange> {
        use cpal::SampleFormat::{F32, I16, I24, I32, U8};
        (1..=64)
            .flat_map(|ch| [U8, I16, I24, I32, F32].map(|f| range(ch, min, 384_000, f)))
            .collect()
    }

    fn real(
        rates: oversample_core::audio::alsa_card::Rates,
        channels: u16,
        bits: u16,
    ) -> oversample_core::audio::alsa_card::CaptureFormat {
        oversample_core::audio::alsa_card::CaptureFormat {
            rates,
            channels,
            bits,
            is_float: false,
        }
    }

    #[test]
    fn a_converted_pcm_offers_only_the_hardwares_settings() {
        use oversample_core::audio::alsa_card::Rates;
        let ua22 = real(Rates::List(vec![48_000]), 2, 24);
        let configs = match_real(&converted(1), &[ua22]);
        assert!(configs.iter().all(|c| c.channels() == 2
            && c.min_sample_rate() == 48_000
            && c.max_sample_rate() == 48_000));
        assert!(configs.iter().all(|c| openable(c.sample_format())));
        assert_eq!(collect_supported_rates(&configs), vec![48_000]);
        assert_eq!(configs.iter().map(|c| c.channels()).max(), Some(2));

        // Auto: 48 kHz, in a 24-bit container.
        let rank = |f| format_rank(f, Some((24, false)));
        let auto = highest_rate_config(&configs, &rank).unwrap();
        assert_eq!(auto.sample_rate(), 48_000);
        assert_eq!(auto.channels(), 2);
        assert_eq!(auto.sample_format(), cpal::SampleFormat::I24);
        // A maximum below 48 kHz gets 48 kHz, not a converted rate.
        assert!(negotiate_sample_rate_from(&configs, 44_100).is_none());
        let caps = AlsaCaps {
            configs: configs.clone(),
            real_bits: Some((24, false)),
            rates_real: true,
            identity: None,
            server_source: None,
        };
        assert_eq!(
            lowest_real_config(Some(&caps), &rank).map(|c| c.sample_rate()),
            Some(48_000)
        );
    }

    #[test]
    fn auto_records_a_bat_mic_at_its_highest_real_rate() {
        use oversample_core::audio::alsa_card::Rates;
        let bat = real(Rates::List(vec![384_000]), 1, 16);
        let configs = match_real(&converted(4_000), &[bat]);
        let rank = |f| format_rank(f, Some((16, false)));
        let auto = highest_rate_config(&configs, &rank).unwrap();
        assert_eq!(
            (auto.sample_rate(), auto.channels(), auto.sample_format()),
            (384_000, 1, cpal::SampleFormat::I16)
        );
        // A continuous range is cut to its overlap.
        let webcam = real(
            Rates::Range {
                min: 8_000,
                max: 48_000,
            },
            1,
            16,
        );
        let configs = match_real(&converted(1), &[webcam]);
        assert_eq!(
            collect_supported_rates(&configs),
            vec![8_000, 44_100, 48_000]
        );
    }

    /// What cpal lists for Android's default input, whatever the microphone.
    fn android_default() -> Vec<cpal::SupportedStreamConfigRange> {
        use cpal::SampleFormat::{F32, I16};
        [I16, F32]
            .into_iter()
            .flat_map(|f| [1, 2, 4, 6, 8].map(|ch| (f, ch)))
            .flat_map(|(f, ch)| [8_000, 48_000, 96_000, 192_000].map(|r| range(ch, r, r, f)))
            .collect()
    }

    #[test]
    fn auto_on_android_records_at_the_microphones_rate() {
        let rank = |f| format_rank(f, None);
        let stereo: Vec<_> = android_default()
            .into_iter()
            .filter(|c| c.channels() >= 2)
            .collect();
        // The list alone gives 192 kHz, which a 48 kHz microphone doesn't have.
        let highest = highest_rate_config(&stereo, &rank).unwrap();
        assert_eq!(highest.sample_rate(), 192_000);
        let at = |rate| {
            let c = config_at_rate(&stereo, &rank, rate).unwrap();
            (c.sample_rate(), c.channels(), c.sample_format())
        };
        assert_eq!(at(48_000), (48_000, 2, cpal::SampleFormat::F32));
        // A USB microphone above every rate in the list.
        assert_eq!(at(384_000), (384_000, 2, cpal::SampleFormat::F32));
        assert!(config_at_rate(&[], &rank, 48_000).is_none());
    }

    /// More than 2 channels makes `open_mic` ignore the Mono/Stereo setting
    /// and record channels 1 and 2, so the list for Android's default input
    /// must not have more than the microphone.
    #[test]
    fn a_stereo_phone_mic_offers_only_mono_and_stereo() {
        let channels = |max| {
            let mut c: Vec<u16> = within_channels(android_default(), max)
                .iter()
                .map(|c| c.channels())
                .collect();
            c.sort_unstable();
            c.dedup();
            c
        };
        assert_eq!(channels(2), [1, 2]);
        assert_eq!(channels(1), [1]);
        assert_eq!(channels(8), [1, 2, 4, 6, 8]);
        // Mono opens one channel and stores one.
        let map = ChannelMap::new(1, 2, &[], false, false);
        assert_eq!(map.out_channels(), 1);
        // A device that offers only more channels keeps its settings.
        let wide = vec![range(8, 48_000, 48_000, cpal::SampleFormat::F32)];
        assert_eq!(within_channels(wide.clone(), 2), wide);
    }

    #[test]
    fn a_rate_picked_by_hand_is_used_on_android() {
        let picked = |max| negotiate_sample_rate_from(&android_default(), max).unwrap();
        assert_eq!(picked(192_000).sample_rate(), 192_000);
        assert_eq!(picked(96_000).sample_rate(), 96_000);
    }

    fn guano_for(source: Option<&crate::alsa_sources::SourceIdentity>) -> String {
        let (connection_type, mic_name, mic_make) = guano_mic_fields(source, "ALSA".into());
        let params = TauriGuanoParams {
            connection_type,
            location: None,
            device_make: None,
            device_model: None,
            mic_name,
            mic_make,
            app_version: "0.0.0".into(),
            is_mobile: false,
            preroll_secs: None,
            lost: None,
        };
        build_tauri_guano(48_000, 48_000, "t.wav", &chrono::Local::now(), &params).to_text()
    }

    #[test]
    fn a_recording_is_named_for_when_it_began() {
        use chrono::TimeZone;
        let end = chrono::Local
            .with_ymd_and_hms(2026, 11, 29, 0, 11, 52)
            .unwrap();
        // 60 s at 44.1 kHz, stopped at 00:11:52.
        let start = recording_start(&end, 44_100, 60 * 44_100);
        assert_eq!(recording_file_name(&start), "batcap_20261129_001052.wav");
    }

    #[test]
    fn guano_names_the_usb_interface_behind_the_system_default() {
        let duo = crate::alsa_sources::SourceIdentity {
            name: "DUO-CAPTURE EX".into(),
            manufacturer: Some("Roland".into()),
            is_usb: true,
        };
        let text = guano_for(Some(&duo));
        for line in [
            "Oversample|Mic|Interface: USB",
            "Oversample|Mic|Name: DUO-CAPTURE EX",
            "Make: Roland",
            "Model: DUO-CAPTURE EX",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} in\n{text}");
        }
        // An unknown or built-in device keeps the host and "Internal".
        let internal = crate::alsa_sources::SourceIdentity {
            name: "HD-Audio Generic".into(),
            manufacturer: None,
            is_usb: false,
        };
        for text in [guano_for(None), guano_for(Some(&internal))] {
            assert!(text.lines().any(|l| l == "Oversample|Mic|Interface: ALSA"));
            assert!(text.lines().any(|l| l == "Oversample|Mic|Name: Internal"));
            assert!(!text.lines().any(|l| l.starts_with("Model:")));
        }
    }

    #[test]
    fn rate_lists_never_show_1_hz() {
        assert_eq!(
            collect_supported_rates(&converted(1)),
            vec![44_100, 48_000, 96_000, 192_000, 256_000, 384_000]
        );
    }

    /// L = 100, 101, ... and R = 200, 201, ...
    fn stereo_frames(first: i16, count: i16) -> Vec<i16> {
        (first..first + count)
            .flat_map(|i| [100 + i, 200 + i])
            .collect()
    }

    #[test]
    fn stored_samples_are_a_mix_only_when_stereo_is_not_kept() {
        let data = [10i16, 20, 30, 40];
        let mix = |f: &[i16]| (f.iter().map(|&s| s as i32).sum::<i32>() / 2) as i16;
        let stereo = ChannelMap::new(2, 2, &[], false, true);
        assert_eq!(&*stereo.store(&data, mix), &data);
        let mono = ChannelMap::new(2, 2, &[], false, false);
        assert_eq!(&*mono.store(&data, mix), &[15, 35]);
        let one = ChannelMap::new(1, 1, &[], false, true);
        assert_eq!(&*one.store(&data, mix), &data);
    }

    #[test]
    fn a_wide_device_records_its_pick_or_channels_1_and_2_in_stereo() {
        // 2 frames of 4 channels: channel c of frame f is 10 * f + c.
        let data = [0, 1, 2, 3, 10, 11, 12, 13];
        let mix = |f: &[i32]| f.iter().sum::<i32>() / f.len() as i32;
        let store = |pick: &[u32], averaged: bool, stereo: bool| {
            let map = ChannelMap::new(4, 4, pick, averaged, stereo);
            (map.out_channels(), map.store(&data, mix).into_owned())
        };
        // No pick, whatever Mono/Stereo says: channels 1 and 2 in stereo.
        assert_eq!(store(&[], false, false), (2, vec![0, 1, 10, 11]));
        assert_eq!(store(&[2, 3], false, false), (2, vec![2, 3, 12, 13]));
        assert_eq!(store(&[3], false, true), (1, vec![3, 13]));
        assert_eq!(store(&[0, 1], true, true), (1, vec![0, 10]));
        // A channel the stream does not have: channels 1 and 2.
        assert_eq!(store(&[6, 7], false, false), (2, vec![0, 1, 10, 11]));
        // A wide device opened in a 2-channel setting keeps the pair.
        let pair = ChannelMap::new(2, 8, &[0, 1], false, false);
        assert_eq!(&*pair.store(&[5, 6], mix), &[5, 6]);
    }

    #[test]
    fn preroll_ring_keeps_whole_recent_stereo_frames() {
        // Cap: 1 Hz x 15 s = 15 frames.
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I16, 1, 2);
        buf.push_preroll_i16(&stereo_frames(0, 10));
        buf.push_preroll_i16(&stereo_frames(10, 10));
        assert_eq!(buf.preroll_i16.len(), 30);
        assert_eq!(buf.preroll_i16.front(), Some(&105));
    }

    #[test]
    fn seed_preroll_counts_frames_and_keeps_left_and_right_in_order() {
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I16, 48_000, 2);
        buf.push_preroll_i16(&stereo_frames(0, 5));
        assert_eq!(buf.seed_preroll(2), 2);
        assert_eq!(buf.total_samples, 2);
        assert_eq!(buf.preroll_seeded, 2);
        assert_eq!(buf.samples_i16, stereo_frames(3, 2));
        assert!(buf.preroll_i16.is_empty());
    }

    #[test]
    fn the_first_recorded_frame_is_where_the_page_reads_it() {
        // Stereo: frames are counted, not samples.
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I16, 48_000, 2);
        // Listening: 7 frames queued for the page, all in the pre-roll ring.
        buf.push_i16(&stereo_frames(0, 7), false);
        let pulled = buf.drain_pending().len() / 2;
        buf.push_i16(&stereo_frames(7, 3), false);
        assert_eq!(buf.queued_frames, 10);
        // Record with 4 frames of pre-roll: the frames 6 to 9.
        buf.clear();
        assert_eq!(buf.seed_preroll(4), 4);
        assert_eq!(buf.first_recorded_frame(), 6);
        assert_eq!(buf.samples_i16, stereo_frames(6, 4));
        // The frames not yet pulled at the start still reach the page.
        let still_queued = buf.drain_pending().len() / 2;
        assert_eq!(pulled + still_queued, 10);
        // Recorded frames are queued too, after the pre-roll.
        buf.push_i16(&stereo_frames(10, 5), true);
        assert_eq!(buf.queued_frames, 15);
        assert_eq!(buf.total_samples, 9);
        assert_eq!(buf.drain_pending().len() / 2, 5);
    }

    #[test]
    fn a_fresh_recording_starts_at_the_next_queued_frame() {
        let mut buf = RecordingBuffer::new(NativeSampleFormat::F32, 48_000, 1);
        buf.push_f32(&[0.1; 12], true);
        let _ = buf.take_recording();
        buf.clear();
        assert_eq!(buf.seed_preroll(0), 0);
        assert_eq!(buf.first_recorded_frame(), 12);
    }

    #[test]
    fn seed_preroll_is_clamped_to_the_frames_in_the_ring() {
        let mut buf = RecordingBuffer::new(NativeSampleFormat::F32, 48_000, 2);
        buf.push_preroll_f32(&[0.1, 0.2, 0.3, 0.4]);
        assert_eq!(buf.seed_preroll(100), 2);
        assert_eq!(buf.samples_f32, vec![0.1, 0.2, 0.3, 0.4]);
    }

    #[test]
    fn native_wav_header_matches_the_buffer_channels() {
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I16, 48_000, 2);
        buf.samples_i16 = stereo_frames(0, 3);
        buf.total_samples = 3;
        let wav = encode_native_wav(&buf).unwrap();
        let h = parse_wav_header(&wav).unwrap();
        assert_eq!(h.channels, 2);
        assert_eq!(h.total_frames, 3);
        let start = h.data_offset as usize;
        assert_eq!(i16::from_le_bytes([wav[start], wav[start + 1]]), 100);
        assert_eq!(i16::from_le_bytes([wav[start + 2], wav[start + 3]]), 200);

        let mut mono = RecordingBuffer::new(NativeSampleFormat::I16, 48_000, 1);
        mono.samples_i16 = vec![1, 2, 3];
        let h = parse_wav_header(&encode_native_wav(&mono).unwrap()).unwrap();
        assert_eq!(h.channels, 1);
        assert_eq!(h.total_frames, 3);
    }

    #[test]
    fn stereo_i32_recording_stays_interleaved_when_written_at_a_lower_depth() {
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I32, 48_000, 2);
        buf.force_bits = Some(16);
        buf.choose_write_format();
        buf.samples_i32 = vec![1 << 16, 2 << 16, 3 << 16, 4 << 16];
        let wav = encode_native_wav(&buf).unwrap();
        let h = parse_wav_header(&wav).unwrap();
        assert_eq!((h.channels, h.total_frames, h.bits_per_sample), (2, 2, 16));
    }

    /// An I32 stream whose low byte is always zero, with enough audio seen for
    /// detection to settle.
    fn i32_stream_with_24_bit_audio() -> RecordingBuffer {
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I32, 48_000, 2);
        let listened: Vec<i32> = (0..60_000_i32)
            .map(|i| i.wrapping_mul(0x1234_5671) & !0xFF)
            .collect();
        buf.note_i32_bits(&listened);
        buf
    }

    #[test]
    fn detection_from_listening_survives_record_start() {
        let mut buf = i32_stream_with_24_bit_audio();
        buf.clear();
        assert_eq!(buf.choose_write_format(), NativeSampleFormat::I24);
    }

    #[test]
    fn write_format_is_the_container_until_detection_settles() {
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I32, 48_000, 2);
        buf.note_i32_bits(&[0x100, -0x200]);
        assert_eq!(buf.choose_write_format(), NativeSampleFormat::I32);
        let mut forced = RecordingBuffer::new(NativeSampleFormat::I24, 48_000, 1);
        forced.force_bits = Some(16);
        assert_eq!(forced.choose_write_format(), NativeSampleFormat::I16);
        let mut float = RecordingBuffer::new(NativeSampleFormat::F32, 48_000, 1);
        float.note_f32_bits(&[0.5, 1.0 / 32_768.0]);
        assert_eq!(float.choose_write_format(), NativeSampleFormat::F32);
        float.force_bits = Some(16);
        assert_eq!(float.choose_write_format(), NativeSampleFormat::I16);
    }

    /// An F32 stream with enough audio seen, every sample `step` times an integer.
    fn f32_stream_on_grid(step: f32) -> RecordingBuffer {
        let mut buf = RecordingBuffer::new(NativeSampleFormat::F32, 48_000, 1);
        let listened: Vec<f32> = (0..60_000_i32)
            .map(|i| ((i * 7919) % 20_001 - 10_000) as f32 * step)
            .collect();
        buf.note_f32_bits(&listened);
        buf
    }

    #[test]
    fn a_16_bit_mono_mix_keeps_its_half_steps() {
        assert_eq!(mix_i16_top_aligned(&[-2, -1]), -3 << 15);
        assert_eq!(mix_i16_top_aligned(&[100, 100]), 100 << 16);
        // Identical channels mix to whole 16-bit steps, so detection writes
        // them as 16-bit; different channels need 24-bit.
        let mut same = RecordingBuffer::new(NativeSampleFormat::I24, 48_000, 1);
        let mixes: Vec<i32> = (0..60_000_i32)
            .map(|i| mix_i16_top_aligned(&[(i % 3000) as i16, (i % 3000) as i16]))
            .collect();
        same.note_i32_bits(&mixes);
        assert_eq!(same.choose_write_format(), NativeSampleFormat::I16);
        let mut differ = RecordingBuffer::new(NativeSampleFormat::I24, 48_000, 1);
        let mixes: Vec<i32> = (0..60_000_i32)
            .map(|i| mix_i16_top_aligned(&[(i % 3000) as i16, (i % 3001) as i16]))
            .collect();
        differ.note_i32_bits(&mixes);
        assert_eq!(differ.choose_write_format(), NativeSampleFormat::I24);
    }

    #[test]
    fn float_stream_from_a_16_bit_converter_is_written_as_16_bit_exactly() {
        let mut buf = f32_stream_on_grid(1.0 / 32_768.0);
        assert_eq!(buf.choose_write_format(), NativeSampleFormat::I16);
        let samples: Vec<f32> = [-32_768, -1, 0, 1, 12_345, 32_767]
            .iter()
            .map(|&v| v as f32 / 32_768.0)
            .collect();
        buf.samples_f32 = samples;
        let decoded: Vec<i16> = buf
            .data_bytes()
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(decoded, vec![-32_768, -1, 0, 1, 12_345, 32_767]);
    }

    #[test]
    fn float_stream_written_as_24_bit_or_kept_float() {
        let mut deeper = f32_stream_on_grid(1.0 / 8_388_608.0);
        assert_eq!(deeper.choose_write_format(), NativeSampleFormat::I24);
        deeper.samples_f32 = vec![-1.0, 3.0 / 8_388_608.0];
        assert_eq!(deeper.data_bytes(), vec![0, 0, 0x80, 3, 0, 0]);

        let mut float = f32_stream_on_grid(1.0 / 8_388_608.0);
        float.note_f32_bits(&[0.1]);
        assert_eq!(float.choose_write_format(), NativeSampleFormat::F32);
        let mut over = f32_stream_on_grid(1.0 / 32_768.0);
        over.note_f32_bits(&[1.0]);
        assert_eq!(over.choose_write_format(), NativeSampleFormat::F32);
    }

    #[test]
    fn streamed_and_unstreamed_recordings_get_the_same_bytes() {
        let samples = vec![0x7FFF_FF00_u32 as i32, -0x1234_5600, 0x0000_0100, -0x100];
        let mut buf = i32_stream_with_24_bit_audio();
        buf.clear();
        let format = buf.choose_write_format();
        buf.samples_i32 = samples.clone();

        // Not streamed: the whole WAV written from memory at stop.
        let wav = encode_native_wav(&buf).unwrap();
        let h = parse_wav_header(&wav).unwrap();
        assert_eq!((h.bits_per_sample, h.is_float, h.channels), (24, false, 2));
        let memory_data = &wav[h.data_offset as usize..];

        // Streamed: the .part header uses the format chosen at start, and the
        // flushes carry the same data bytes.
        assert_eq!((format.bits_per_sample(), format.is_float()), (24, false));
        let streamed_data = crate::recovery::drain_buffer_bytes(&mut buf);
        assert_eq!(streamed_data, memory_data);
        assert_eq!(&streamed_data[..3], &[0xFF, 0xFF, 0x7F]);
        assert!(buf.samples_i32.is_empty());
    }

    #[test]
    fn to_memory_writes_nothing_unless_it_was_streamed() {
        assert_eq!(stop_plan(false, true), StopPlan::KeepInMemory);
        assert_eq!(stop_plan(false, false), StopPlan::WriteFileFromMemory);
        assert_eq!(stop_plan(true, false), StopPlan::FinishStreamedFile);
        // A streamed recording's samples are on disk only.
        assert_eq!(stop_plan(true, true), StopPlan::FinishStreamedFile);
    }

    #[test]
    fn to_memory_survives_the_clear_at_record_start() {
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I16, 48_000, 1);
        buf.to_memory = true;
        buf.clear();
        assert!(buf.to_memory);
    }

    /// The `data` bytes the frontend writes for a recording kept in memory:
    /// `memory_samples` encoded at the depth `stop_recording` reports, as
    /// `wav_encoder::encode_wav_at` does.
    fn frontend_data_bytes(buf: &RecordingBuffer) -> Vec<u8> {
        use oversample_core::audio::wav::{encode_f32_samples, WavWriteFormat};
        let fmt = WavWriteFormat::for_f32_samples(
            buf.sample_rate,
            buf.channels,
            buf.write_format.bits_per_sample(),
            buf.write_format.is_float(),
        );
        encode_f32_samples(&memory_samples(buf), &fmt)
    }

    #[test]
    fn memory_samples_saved_later_give_the_native_wav_bytes() {
        // 16-bit device, auto and forced to 12 bits (low 4 bits zeroed).
        let mut i16_buf = RecordingBuffer::new(NativeSampleFormat::I16, 48_000, 2);
        i16_buf.choose_write_format();
        i16_buf.samples_i16 = vec![-32_768, -1, 0, 1, 12_345, 32_767];
        assert_eq!(frontend_data_bytes(&i16_buf), i16_buf.data_bytes());
        i16_buf.force_bits = Some(12);
        i16_buf.choose_write_format();
        assert_eq!(frontend_data_bytes(&i16_buf), i16_buf.data_bytes());
        assert_eq!(&memory_samples(&i16_buf)[..2], &[-1.0, -16.0 / 32_768.0]);

        // 24-bit audio in a 32-bit container, written as 24-bit.
        let mut i32_buf = i32_stream_with_24_bit_audio();
        i32_buf.clear();
        assert_eq!(i32_buf.choose_write_format(), NativeSampleFormat::I24);
        i32_buf.samples_i32 = vec![0x7FFF_FF00_u32 as i32, -0x1234_5600, 0x100, i32::MIN];
        assert_eq!(frontend_data_bytes(&i32_buf), i32_buf.data_bytes());

        // 24-bit device forced to 16 bits.
        let mut i24_buf = RecordingBuffer::new(NativeSampleFormat::I24, 48_000, 1);
        i24_buf.force_bits = Some(16);
        assert_eq!(i24_buf.choose_write_format(), NativeSampleFormat::I16);
        i24_buf.samples_i32 = vec![0x1234_5600, -0x0000_0100, i32::MIN];
        assert_eq!(frontend_data_bytes(&i24_buf), i24_buf.data_bytes());

        // Float stream on the 16-bit grid, on the 24-bit grid, and kept float.
        let mut f16 = f32_stream_on_grid(1.0 / 32_768.0);
        assert_eq!(f16.choose_write_format(), NativeSampleFormat::I16);
        f16.samples_f32 = vec![-1.0, 1.0 / 32_768.0, 12_345.0 / 32_768.0];
        assert_eq!(frontend_data_bytes(&f16), f16.data_bytes());
        let mut f24 = f32_stream_on_grid(1.0 / 8_388_608.0);
        assert_eq!(f24.choose_write_format(), NativeSampleFormat::I24);
        f24.samples_f32 = vec![-1.0, 3.0 / 8_388_608.0];
        assert_eq!(frontend_data_bytes(&f24), f24.data_bytes());
        let mut float = f32_stream_on_grid(1.0 / 8_388_608.0);
        float.note_f32_bits(&[0.1]);
        assert_eq!(float.choose_write_format(), NativeSampleFormat::F32);
        float.samples_f32 = vec![0.1, -0.333, 1.5];
        assert_eq!(frontend_data_bytes(&float), float.data_bytes());
    }

    #[test]
    fn guano_mic_names_only_a_usb_mic() {
        let params = |interface: &str| TauriGuanoParams {
            connection_type: Some(interface.to_string()),
            location: None,
            device_make: None,
            device_model: None,
            mic_name: Some("DUO-CAPTURE EX".to_string()),
            mic_make: Some("Roland".to_string()),
            app_version: "0".to_string(),
            is_mobile: false,
            preroll_secs: None,
            lost: None,
        };
        let usb = guano_mic(&params("USB (UAC2)"));
        assert_eq!(usb.name.as_deref(), Some("DUO-CAPTURE EX"));
        assert_eq!(usb.make.as_deref(), Some("Roland"));
        let alsa = guano_mic(&params("ALSA"));
        assert_eq!(alsa.interface.as_deref(), Some("ALSA"));
        assert_eq!(alsa.name.as_deref(), Some("Internal"));
        assert_eq!(alsa.make, None);
    }

    #[test]
    fn cpal_i24_lands_in_the_top_24_bits() {
        let top = i24_to_top_aligned(cpal::I24::new(0x12_3456).unwrap());
        assert_eq!(top, 0x1234_5600);
        assert_eq!(
            crate::recovery::encode_samples_i24(&[top]),
            [0x56, 0x34, 0x12]
        );
        let min = i24_to_top_aligned(cpal::I24::new(-(1 << 23)).unwrap());
        assert_eq!(min, i32::MIN);
    }

    /// Every format an open mic can have, with every depth it is written at:
    /// what is made of the recording is the same after it is moved out.
    #[test]
    fn take_recording_moves_all_of_it_and_leaves_the_mic_its_settings() {
        use NativeSampleFormat::{F32, I16, I24, I32};
        for (format, write_format, force_bits) in [
            (I16, I16, None),
            (I16, I16, Some(12)),
            (I24, I24, None),
            (I24, I16, Some(16)),
            (I32, I32, None),
            (I32, I24, None),
            (F32, F32, None),
            (F32, I24, None),
        ] {
            let case = format!("{format:?} written as {write_format:?}, {force_bits:?}");
            let mut mic = RecordingBuffer::new(format, 48_000, 2);
            mic.write_format = write_format;
            mic.force_bits = force_bits;
            mic.to_memory = true;
            match format {
                I16 => mic.push_i16(&[0x1234, -0x1234, 0x55, -1], true),
                I24 | I32 => mic.push_i32(&[0x1234_5678, -0x1234_5678, 0x5555, -1], true),
                F32 => mic.push_f32(&[0.25, -0.25, 0.123_456_7, -0.9], true),
            }
            mic.preroll_seeded = 1;
            let made = |b: &RecordingBuffer| {
                (
                    b.data_bytes(),
                    encode_native_wav(b).unwrap(),
                    memory_samples(b),
                    get_samples_f32(b),
                    (b.total_samples, b.preroll_seeded, b.to_memory),
                    (b.sample_rate, b.channels),
                )
            };
            let before = made(&mic);
            assert!(!before.0.is_empty() && !before.2.is_empty(), "{case}");
            let taken = mic.take_recording();
            assert_eq!(made(&taken), before, "{case}");
            assert!(mic.data_bytes().is_empty(), "{case}");
            assert_eq!((mic.total_samples, mic.preroll_seeded), (0, 0), "{case}");
            assert_eq!(
                (mic.write_format, mic.force_bits, mic.to_memory),
                (write_format, force_bits, true),
                "{case}"
            );
        }
    }
}
