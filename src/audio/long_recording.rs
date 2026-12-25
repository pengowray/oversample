//! A long recording of the browser's own mic or of the WebUSB mic.
//!
//! A page has a few GB of memory at most, so a recording can't stay in it to any
//! length. When a recording's sound in the live buffers passes [`MEMORY_MAX`], its
//! oldest sound is handed over here in pieces, which are written to the browser's
//! storage ([`crate::opfs_audio`]) one after another. The live buffers then keep
//! only the newest sound, for the live view, as in the apps.
//!
//! A piece stays in memory until its file is closed. When it can't be written (the
//! storage is full, or the browser has none for a page), it stays there, and the
//! recording goes on. The pieces are the bytes of the recording's WAV: at the stop
//! a `File` is made of the header, the pieces, the sound after them and the
//! metadata, without reading the pieces again.

use crate::audio::wav::{encode_f32_samples, header_bytes, WavWriteFormat};
use crate::opfs_audio::{self, StoredFiles};
use crate::state::AppState;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};

/// Bytes of sound in the live buffers from which a recording is written in pieces.
/// Up to there a stopped recording is held in memory, once more as a WAV file.
const MEMORY_MAX: usize = 128 << 20;
/// Bytes of a piece in the recording's format.
const PIECE_BYTES: usize = 8 << 20;
/// Pieces handed over at one time, so that the sound held until then does not stop
/// the page while it is copied.
const PIECES_AT_ONCE: usize = 2;

/// Smaller sizes for the end-to-end tests.
#[derive(Clone, Copy)]
pub(crate) struct TestSizes {
    pub memory_max: usize,
    pub piece_bytes: usize,
    pub kept_frames: usize,
}

thread_local! {
    static TEST_SIZES: Cell<Option<TestSizes>> = const { Cell::new(None) };
}

pub(crate) fn set_test_sizes(sizes: Option<TestSizes>) {
    TEST_SIZES.set(sizes);
}

/// Frames that the live buffers keep during a long recording: as much as the live
/// view can show. `rate`: of the mic.
pub(super) fn kept_frames(rate: u32) -> usize {
    if let Some(sizes) = TEST_SIZES.get() {
        return sizes.kept_frames;
    }
    let shown = crate::canvas::live_waterfall::capacity_time() * f64::from(rate);
    (shown as usize).max(rate as usize)
}

/// Whether a recording with `bytes` of sound in the live buffers is long.
pub(super) fn is_long(bytes: usize) -> bool {
    bytes >= TEST_SIZES.get().map_or(MEMORY_MAX, |s| s.memory_max)
}

/// The pieces of one recording.
#[derive(Default)]
struct Pieces {
    /// What the `File` is made of, in order: a `File` in the browser's storage, or
    /// the bytes themselves.
    parts: RefCell<Vec<JsValue>>,
    /// The first part that no write has begun for.
    next: Cell<usize>,
    writing: Cell<bool>,
    /// The recording has stopped, and its file has been made of the parts.
    ended: Cell<bool>,
    told: Cell<bool>,
    files: Rc<StoredFiles>,
}

impl Pieces {
    fn add(self: &Rc<Self>, state: AppState, bytes: &[u8]) {
        let part = js_sys::Uint8Array::from(bytes);
        if !opfs_audio::supported() {
            self.parts.borrow_mut().push(in_memory(part.into()));
            return;
        }
        self.parts.borrow_mut().push(part.into());
        if !self.writing.replace(true) {
            wasm_bindgen_futures::spawn_local(self.clone().write(state));
        }
    }

    /// Writes the parts that are only in memory, one after another.
    async fn write(self: Rc<Self>, state: AppState) {
        while !self.ended.get() {
            let at = self.next.get();
            let Some(part) = self.parts.borrow().get(at).cloned() else {
                break;
            };
            self.next.set(at + 1);
            let part = match stored(&part, at).await {
                Ok((file, stored)) => {
                    self.files.add(stored);
                    file.into()
                }
                Err(e) => {
                    log::warn!("Piece {at} of the recording stays in memory: {e}");
                    if !self.told.replace(true) {
                        let full = opfs_audio::free_bytes()
                            .await
                            .is_some_and(|free| free < PIECE_BYTES as u64);
                        state.show_error_toast(not_stored_text(full));
                    }
                    in_memory(part)
                }
            };
            self.parts.borrow_mut()[at] = part;
        }
        self.writing.set(false);
    }
}

fn not_stored_text(full: bool) -> &'static str {
    if full {
        "Browser storage is full. The rest of this recording is kept in memory."
    } else {
        "Couldn't write to browser storage. The rest of this recording is kept in memory."
    }
}

async fn stored(
    part: &JsValue,
    number: usize,
) -> Result<(web_sys::File, opfs_audio::StoredFile), String> {
    let writer = opfs_audio::Writer::create(&format!("recording-{number}.pcm")).await?;
    if let Err(e) = writer.write(part.unchecked_ref()).await {
        writer.discard().await;
        return Err(e);
    }
    writer.finish().await
}

/// `part` as a `Blob`, which the browser can move out of the page's memory.
fn in_memory(part: JsValue) -> JsValue {
    web_sys::Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&part)).map_or(part, Into::into)
}

/// A long recording that is being made.
pub(super) struct LongRecording {
    fmt: WavWriteFormat,
    /// Frames of the recording that are in pieces.
    in_pieces: u64,
    /// How many of them are still in the live buffers, at their start.
    in_buffers: usize,
    /// Frames of the recording that are no longer in the live buffers.
    trimmed: u64,
    /// Frames of silence for sound lost over USB among those.
    trimmed_lost: usize,
    pieces: Rc<Pieces>,
}

impl LongRecording {
    /// `fmt`: of the recording's WAV. The live buffers begin with its first frame.
    pub(super) fn new(fmt: WavWriteFormat) -> Self {
        Self {
            fmt,
            in_pieces: 0,
            in_buffers: 0,
            trimmed: 0,
            trimmed_lost: 0,
            pieces: Rc::default(),
        }
    }

    /// Frames at the start of the live buffers that are in pieces.
    pub(super) fn in_buffers(&self) -> usize {
        self.in_buffers
    }

    /// Frames of the recording before the live buffers.
    pub(super) fn trimmed(&self) -> u64 {
        self.trimmed
    }

    /// The live buffers lost their oldest `frames` frames, with `lost` frames of
    /// silence for lost sound.
    pub(super) fn note_trim(&mut self, frames: usize, lost: usize) {
        self.trimmed += frames as u64;
        self.in_buffers = self.in_buffers.saturating_sub(frames);
        self.trimmed_lost += lost;
    }

    /// Hands over the sound in the live buffers that makes whole pieces. `mono` is
    /// the mix, and `stereo` L and R in turn, or empty for a mono mic.
    pub(super) fn hand_over(&mut self, state: AppState, mono: &[f32], stereo: &[f32]) {
        let bytes = TEST_SIZES.get().map_or(PIECE_BYTES, |s| s.piece_bytes);
        let frames = (bytes / usize::from(self.fmt.block_align())).max(1);
        for _ in 0..PIECES_AT_ONCE {
            let start = self.in_buffers;
            let end = start + frames;
            if end > mono.len() {
                return;
            }
            let piece = encoded(&self.fmt, mono, stereo, start, end);
            self.pieces.add(state, &piece);
            self.in_pieces += frames as u64;
            self.in_buffers = end;
        }
    }

    /// The recording stops. `mono` and `stereo`: the live buffers.
    pub(super) fn stop(self, mono: &[f32], stereo: &[f32]) -> LongSound {
        let start = self.in_buffers.min(mono.len());
        let tail = encoded(&self.fmt, mono, stereo, start, mono.len());
        self.pieces.ended.set(true);
        LongSound {
            lost: self.trimmed_lost,
            frames: self.in_pieces + (mono.len() - start) as u64,
            tail,
            fmt: self.fmt,
            pieces: self.pieces,
        }
    }

    /// The recording so far as a WAV file. `mono` and `stereo`: the live buffers.
    pub(super) fn so_far(
        &self,
        mono: &[f32],
        stereo: &[f32],
        name: &str,
    ) -> Result<web_sys::File, String> {
        let start = self.in_buffers.min(mono.len());
        let tail = encoded(&self.fmt, mono, stereo, start, mono.len());
        let frames = self.in_pieces + (mono.len() - start) as u64;
        wav_file(&self.fmt, frames, &self.pieces, &tail, &[], name)
    }
}

/// Frames `start..end` of the live buffers in the format `fmt`.
fn encoded(
    fmt: &WavWriteFormat,
    mono: &[f32],
    stereo: &[f32],
    start: usize,
    end: usize,
) -> Vec<u8> {
    if fmt.channels != 2 {
        return encode_f32_samples(&mono[start..end], fmt);
    }
    if stereo.len() == mono.len() * 2 {
        return encode_f32_samples(&stereo[start * 2..end * 2], fmt);
    }
    // Something else than a stereo mic filled the buffers (a test signal).
    let both: Vec<f32> = mono[start..end].iter().flat_map(|s| [*s, *s]).collect();
    encode_f32_samples(&both, fmt)
}

/// A WAV file of `frames` frames: `pieces`, then `tail`, then the chunks in
/// `after`, which begin with the pad byte if there is one.
fn wav_file(
    fmt: &WavWriteFormat,
    frames: u64,
    pieces: &Pieces,
    tail: &[u8],
    after: &[u8],
    name: &str,
) -> Result<web_sys::File, String> {
    let header = header_bytes(fmt, data_bytes(fmt, frames), after.len() as u64);
    let sequence = js_sys::Array::of1(&js_sys::Uint8Array::from(header.as_slice()));
    for part in pieces.parts.borrow().iter() {
        sequence.push(part);
    }
    for bytes in [tail, after] {
        if !bytes.is_empty() {
            sequence.push(&js_sys::Uint8Array::from(bytes));
        }
    }
    let file = web_sys::File::new_with_blob_sequence(&sequence, name)
        .map_err(|e| format!("the file could not be made: {e:?}"))?;
    let expected = header.len() as u64 + data_bytes(fmt, frames) + after.len() as u64;
    if file.size() as u64 != expected {
        // The size comes from the parts, so a part is missing or there twice.
        log::error!("The recording has {} bytes, not {expected}", file.size());
    }
    Ok(file)
}

fn data_bytes(fmt: &WavWriteFormat, frames: u64) -> u64 {
    frames * u64::from(fmt.block_align())
}

/// The sound of a long recording that has stopped.
pub struct LongSound {
    fmt: WavWriteFormat,
    frames: u64,
    /// Frames of silence for lost sound that were in the pieces only.
    lost: usize,
    pieces: Rc<Pieces>,
    tail: Vec<u8>,
}

/// The file of a long recording.
pub(crate) struct LongFile {
    pub file: web_sys::File,
    /// Where the samples end in it.
    pub data_end: u64,
    /// Its pieces in the browser's storage. The file can't be read without them.
    pub pieces: Rc<StoredFiles>,
}

impl LongSound {
    pub(super) fn lost(&self) -> usize {
        self.lost
    }

    /// Adds the end of the recording, which reached the page after the stop. L and
    /// R in turn when `channels` is 2.
    pub(super) fn add(&mut self, samples: &[f32], channels: u16) {
        if samples.is_empty() {
            return;
        }
        let (mono, stereo) = if channels == 2 {
            let (left, right) = oversample_core::audio::stereo::split_stereo(samples);
            let mono = oversample_core::audio::stereo::mix_stereo(&left, &right);
            (mono, samples)
        } else {
            (samples.to_vec(), &[][..])
        };
        let end = encoded(&self.fmt, &mono, stereo, 0, mono.len());
        self.tail.extend_from_slice(&end);
        self.frames += mono.len() as u64;
    }

    pub(super) fn format(&self) -> &WavWriteFormat {
        &self.fmt
    }

    pub(super) fn duration_secs(&self) -> f64 {
        self.frames as f64 / f64::from(self.fmt.sample_rate)
    }

    /// The recording's WAV file, with `after`, the chunks that follow its samples
    /// (`wav_encoder::chunks_after_samples`).
    pub(super) fn into_file(self, name: &str, after: &[u8]) -> Result<LongFile, String> {
        let file = wav_file(
            &self.fmt,
            self.frames,
            &self.pieces,
            &self.tail,
            after,
            name,
        )?;
        Ok(LongFile {
            file,
            data_end: crate::audio::wav::WRITE_HEADER_LEN as u64 + self.data_bytes(),
            pieces: self.pieces.files.clone(),
        })
    }

    pub(super) fn data_bytes(&self) -> u64 {
        data_bytes(&self.fmt, self.frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(channels: u16, bits: u16, float: bool) -> WavWriteFormat {
        WavWriteFormat::for_f32_samples(48_000, channels, bits, float)
    }

    #[test]
    fn pieces_of_the_buffers_join_up() {
        let mono: Vec<f32> = (0..100).map(|i| i as f32 / 200.0).collect();
        let stereo: Vec<f32> = (0..200).map(|i| i as f32 / 400.0).collect();
        for (fmt, stereo) in [
            (fmt(1, 32, true), &[][..]),
            (fmt(2, 32, true), &stereo[..]),
            (fmt(2, 16, false), &stereo[..]),
            (fmt(1, 16, false), &[][..]),
        ] {
            let whole = encoded(&fmt, &mono, stereo, 0, 100);
            let mut joined = encoded(&fmt, &mono, stereo, 0, 37);
            joined.extend(encoded(&fmt, &mono, stereo, 37, 100));
            assert_eq!(whole, joined);
            assert_eq!(whole.len() as u64, data_bytes(&fmt, 100));
        }
    }

    #[test]
    fn a_stereo_recording_stays_stereo_without_a_stereo_buffer() {
        let fmt = fmt(2, 32, true);
        let bytes = encoded(&fmt, &[0.25, 0.5], &[], 0, 2);
        assert_eq!(bytes, encode_f32_samples(&[0.25, 0.25, 0.5, 0.5], &fmt));
    }

    #[test]
    fn frames_in_the_buffer_follow_trims() {
        let mut long = LongRecording::new(fmt(1, 32, true));
        (long.in_pieces, long.in_buffers) = (500, 500);
        long.note_trim(300, 20);
        assert_eq!((long.in_pieces, long.in_buffers()), (500, 200));
        assert_eq!((long.trimmed(), long.trimmed_lost), (300, 20));
    }
}
