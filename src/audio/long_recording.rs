//! A recording of the browser's own mic or of the WebUSB mic, which is written to the
//! browser's storage while it is made.
//!
//! Its sound is handed over here in pieces, which are written ([`crate::opfs_audio`])
//! one after another. They are in a folder with [`About`], and after the stop with the
//! end of the recording ([`End`]), so that the next page can make the recording's file
//! from them when the tab was closed or the browser crashed before the recording was
//! saved ([`crate::audio::long_recovery`]).
//!
//! An ordinary recording is in memory too, and the stored one is only a copy for the
//! next page. A page has a few GB of memory at most, so a recording can't stay in it to
//! any length: when its sound in the live buffers passes [`MEMORY_MAX`], it is long, and
//! the live buffers keep only the newest sound, for the live view, as in the apps. The
//! pieces are the bytes of the recording's WAV: at the stop of a long one a `File` is
//! made of the header, the pieces, the sound after them and the metadata, without
//! reading the pieces again.
//!
//! A piece stays in memory until its file is closed. When it can't be written (the
//! storage is full, or the browser has none for a page), it stays there, and the
//! recording goes on.

use crate::audio::guano::GuanoMetadata;
use crate::audio::long_recovery::{self, About, End};
use crate::audio::wav::{encode_f32_samples, header_bytes, WavWriteFormat};
use crate::audio::wav_encoder::chunks_after_samples;
use crate::opfs_audio::{self, StoredFiles};
use crate::record_to::{self, RecordTo};
use crate::state::AppState;
use crate::types::WavMarker;
use leptos::prelude::untrack;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};

/// Bytes of sound in the live buffers from which a recording is long.
/// Up to there a stopped recording is held in memory, once more as a WAV file.
const MEMORY_MAX: usize = 128 << 20;
/// Bytes of a piece in the recording's format, at most.
const PIECE_BYTES: usize = 8 << 20;
/// Seconds of a piece, at most. The sound since the last piece is lost when the
/// browser crashes.
const PIECE_SECS: usize = 10;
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

/// Frames of a piece.
pub(super) fn piece_frames(fmt: &WavWriteFormat) -> usize {
    let align = usize::from(fmt.block_align());
    let frames = match TEST_SIZES.get() {
        Some(sizes) => sizes.piece_bytes / align,
        None => (PIECE_BYTES / align).min(PIECE_SECS * fmt.sample_rate as usize),
    };
    frames.max(1)
}

/// The pieces of one recording.
struct Pieces {
    about: About,
    /// The next page brings the recording back if it is not saved
    /// ([`record_to::keeps_unsaved`]): its folder gets `about`.
    keep: Cell<bool>,
    /// The recording's folder has `about`.
    about_written: Cell<bool>,
    /// What the `File` is made of, in order: a `File` in the browser's storage, or
    /// the bytes themselves.
    parts: RefCell<Vec<JsValue>>,
    /// The first part that no write has begun for.
    next: Cell<usize>,
    writing: Cell<bool>,
    /// The recording has stopped.
    ended: Cell<bool>,
    /// See [`StoredRecording::set_long`].
    long: Cell<bool>,
    /// What comes after the pieces, once it is known and until it is written.
    end: RefCell<Option<(End, js_sys::Uint8Array)>>,
    told: Cell<bool>,
    /// The recording's folder has [`long_recovery::NOT_STORED`].
    not_stored: Cell<bool>,
    /// The recording's folder, once a write has begun.
    files: Rc<StoredFiles>,
}

impl Pieces {
    fn new(about: About) -> Rc<Self> {
        Rc::new(Self {
            about,
            keep: Cell::new(false),
            about_written: Cell::new(false),
            parts: RefCell::default(),
            next: Cell::new(0),
            writing: Cell::new(false),
            ended: Cell::new(false),
            long: Cell::new(false),
            end: RefCell::default(),
            told: Cell::new(false),
            not_stored: Cell::new(false),
            files: Rc::default(),
        })
    }

    fn add(self: &Rc<Self>, state: AppState, bytes: &[u8]) {
        let part = js_sys::Uint8Array::from(bytes);
        if !opfs_audio::has_storage() {
            self.parts.borrow_mut().push(in_memory(part.into()));
            return;
        }
        self.parts.borrow_mut().push(part.into());
        self.write_on(state);
    }

    /// The recording is complete: `end` is its end, and `bytes` the samples after the
    /// pieces.
    fn finish(self: &Rc<Self>, state: AppState, end: End, bytes: &[u8]) {
        if opfs_audio::has_storage() {
            *self.end.borrow_mut() = Some((end, js_sys::Uint8Array::from(bytes)));
            self.write_on(state);
        }
    }

    /// The pieces, then `end`.
    fn sequence(&self, end: &[&[u8]]) -> js_sys::Array {
        let sequence: js_sys::Array = self.parts.borrow().iter().collect();
        for bytes in end.iter().filter(|bytes| !bytes.is_empty()) {
            sequence.push(&js_sys::Uint8Array::from(*bytes));
        }
        sequence
    }

    fn write_on(self: &Rc<Self>, state: AppState) {
        if !self.writing.replace(true) {
            wasm_bindgen_futures::spawn_local(self.clone().write(state));
        }
    }

    /// Nothing reads the files any more, or the next page need not bring them back.
    fn is_done_with(self: &Rc<Self>) -> bool {
        let closed = Rc::strong_count(self) == 1 && Rc::strong_count(&self.files) == 1;
        self.ended.get() && (closed || self.files.is_settled())
    }

    /// Writes the parts that are only in memory, one after another, then the end.
    async fn write(self: Rc<Self>, state: AppState) {
        while !self.is_done_with() {
            let at = self.next.get();
            let Some(part) = self.parts.borrow().get(at).cloned() else {
                let Some((end, bytes)) = self.end.take() else {
                    break;
                };
                self.write_end(&end, &bytes).await;
                continue;
            };
            self.next.set(at + 1);
            let part = match self.write_part(at, part.unchecked_ref()).await {
                Ok(file) => file.into(),
                Err(e) => {
                    log::warn!("Piece {at} of the recording stays in memory: {e}");
                    self.note_not_stored().await;
                    // Of a short one, all is in memory.
                    if self.long.get() && !self.ended.get() && !self.told.replace(true) {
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

    async fn write_part(
        &self,
        at: usize,
        bytes: &js_sys::Uint8Array,
    ) -> Result<web_sys::File, String> {
        self.write_about().await?;
        self.write_file(&long_recovery::piece_name(at), bytes).await
    }

    /// Call before any other file is written: the others are of no use to the next page
    /// without it.
    async fn write_about(&self) -> Result<(), String> {
        if self.keep.get() && !self.about_written.get() && !self.files.is_settled() {
            let about = serde_json::to_string(&self.about).map_err(|e| e.to_string())?;
            self.write_file(opfs_audio::MARK, &text_bytes(&about))
                .await?;
            self.about_written.set(true);
            // Settled during the write, so the file may not have been there to delete.
            if self.files.is_settled() {
                self.files.settle();
            }
        }
        Ok(())
    }

    async fn write_end(&self, end: &End, bytes: &js_sys::Uint8Array) {
        let written = async {
            let text = serde_json::to_string(end).map_err(|e| e.to_string())?;
            self.write_about().await?;
            self.write_file(long_recovery::END_SOUND, bytes).await?;
            // Last: it says that the other is whole.
            self.write_file(long_recovery::END, &text_bytes(&text))
                .await
        };
        if let Err(e) = written.await {
            log::warn!("The end of the recording is only in memory: {e}");
            self.note_not_stored().await;
        } else if !self.not_stored.get() {
            self.files.mark_kept();
        }
    }

    /// A few bytes often fit where a piece does not.
    async fn note_not_stored(&self) {
        if !self.not_stored.replace(true) {
            let _ = self
                .write_file(long_recovery::NOT_STORED, &text_bytes("1"))
                .await;
        }
    }

    async fn write_file(
        &self,
        name: &str,
        bytes: &js_sys::Uint8Array,
    ) -> Result<web_sys::File, String> {
        opfs_audio::write_file(&self.files.folder().await, name, bytes).await
    }
}

fn text_bytes(text: &str) -> js_sys::Uint8Array {
    js_sys::Uint8Array::from(text.as_bytes())
}

fn not_stored_text(full: bool) -> &'static str {
    if full {
        "Browser storage is full. The rest of this recording is kept in memory."
    } else {
        "Couldn't write to browser storage. The rest of this recording is kept in memory."
    }
}

/// `part` as a `Blob`, which the browser can move out of the page's memory.
fn in_memory(part: JsValue) -> JsValue {
    web_sys::Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&part)).map_or(part, Into::into)
}

/// A recording that is being made.
pub(super) struct StoredRecording {
    fmt: WavWriteFormat,
    piece_frames: usize,
    /// Frames of the recording that are in pieces.
    in_pieces: u64,
    /// How many of them are still in the live buffers, at their start.
    in_buffers: usize,
    /// Frames of the recording that are no longer in the live buffers.
    trimmed: u64,
    /// Frames of silence for sound lost over USB among those.
    trimmed_lost: usize,
    long: bool,
    pieces: Rc<Pieces>,
}

impl StoredRecording {
    /// `about` gets the size of the pieces. The live buffers begin with the
    /// recording's first frame.
    pub(super) fn new(mut about: About) -> Self {
        let fmt = about.format();
        let piece_frames = piece_frames(&fmt);
        about.piece_bytes = data_bytes(&fmt, piece_frames as u64);
        Self {
            fmt,
            piece_frames,
            in_pieces: 0,
            in_buffers: 0,
            trimmed: 0,
            trimmed_lost: 0,
            long: false,
            pieces: Pieces::new(about),
        }
    }

    /// The live buffers no longer keep all of the recording.
    pub(super) fn set_long(&mut self) {
        self.long = true;
        self.pieces.long.set(true);
    }

    pub(super) fn is_long(&self) -> bool {
        self.long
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
        let keep =
            untrack(|| record_to::keeps_unsaved() || record_to::chosen(state) == RecordTo::Drive);
        self.pieces.keep.set(keep);
        // A short one that is not kept stays in the live buffers.
        if !keep && !self.long {
            return;
        }
        let frames = self.piece_frames;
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
    pub(super) fn stop(self, mono: &[f32], stereo: &[f32]) -> StoredSound {
        let start = self.in_buffers.min(mono.len());
        let tail = encoded(&self.fmt, mono, stereo, start, mono.len());
        self.pieces.ended.set(true);
        StoredSound {
            lost: self.trimmed_lost,
            frames: self.in_pieces + (mono.len() - start) as u64,
            tail,
            fmt: self.fmt,
            long: self.long,
            pieces: self.pieces,
        }
    }

    /// The recording so far as a WAV file to download. `mono` and `stereo`: the live
    /// buffers.
    pub(super) fn so_far(
        &self,
        mono: &[f32],
        stereo: &[f32],
        name: &str,
    ) -> Result<web_sys::File, String> {
        let start = self.in_buffers.min(mono.len());
        let tail = encoded(&self.fmt, mono, stereo, start, mono.len());
        let frames = self.in_pieces + (mono.len() - start) as u64;
        let file = wav_file(&self.fmt, frames, &self.pieces.sequence(&[&tail]), 0, name)?;
        opfs_audio::keep_for_download(self.pieces.files.clone());
        Ok(file)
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

/// A WAV file of `frames` frames. `parts`: its samples, then the chunks after them,
/// of `after_bytes` bytes, which begin with the pad byte if there is one.
pub(super) fn wav_file(
    fmt: &WavWriteFormat,
    frames: u64,
    parts: &js_sys::Array,
    after_bytes: u64,
    name: &str,
) -> Result<web_sys::File, String> {
    let header = header_bytes(fmt, data_bytes(fmt, frames), after_bytes);
    parts.unshift(&js_sys::Uint8Array::from(header.as_slice()));
    let file = web_sys::File::new_with_blob_sequence(parts, name)
        .map_err(|e| format!("the file could not be made: {e:?}"))?;
    let expected = header.len() as u64 + data_bytes(fmt, frames) + after_bytes;
    if file.size() as u64 != expected {
        // The size comes from the parts, so a part is missing or there twice.
        log::error!("The recording has {} bytes, not {expected}", file.size());
    }
    Ok(file)
}

pub(super) fn data_bytes(fmt: &WavWriteFormat, frames: u64) -> u64 {
    frames * u64::from(fmt.block_align())
}

/// The sound of a recording that has stopped. Its files are deleted when it is dropped.
pub struct StoredSound {
    fmt: WavWriteFormat,
    /// This is all there is of it: the live buffers had only its newest sound.
    long: bool,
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

impl StoredSound {
    pub(super) fn is_long(&self) -> bool {
        self.long
    }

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

    /// The recording's entry was closed: its files are deleted, or when a download that
    /// reads them has ended.
    pub(super) fn discard(self) {
        self.pieces.files.settle();
    }

    pub(super) fn format(&self) -> &WavWriteFormat {
        &self.fmt
    }

    pub(super) fn duration_secs(&self) -> f64 {
        self.frames as f64 / f64::from(self.fmt.sample_rate)
    }

    /// The WAV file of a long recording. `drive`: the account it is uploaded to.
    pub(super) fn into_file(
        self,
        state: AppState,
        name: &str,
        guano: GuanoMetadata,
        markers: &[WavMarker],
        drive: Option<String>,
    ) -> Result<LongFile, String> {
        let after = chunks_after_samples(self.data_bytes(), Some(&guano), markers);
        let data_end = crate::audio::wav::WRITE_HEADER_LEN as u64 + self.data_bytes();
        let parts = self.pieces.sequence(&[&self.tail, &after]);
        let file = wav_file(&self.fmt, self.frames, &parts, after.len() as u64, name)?;
        Ok(LongFile {
            file,
            data_end,
            pieces: self.into_copy(state, name, guano, drive),
        })
    }

    /// Writes the end of the recording if it is kept, and gives its files.
    pub(super) fn into_copy(
        self,
        state: AppState,
        name: &str,
        guano: GuanoMetadata,
        drive: Option<String>,
    ) -> Rc<StoredFiles> {
        let keep = drive.is_some() || untrack(record_to::keeps_unsaved);
        let end = End {
            name: name.to_string(),
            pieces: self.pieces.parts.borrow().len(),
            sound_bytes: self.tail.len() as u64,
            guano: guano.fields,
            drive: long_recovery::known_account(drive),
        };
        self.pieces.keep.set(keep);
        if keep {
            self.pieces.finish(state, end, &self.tail);
        } else {
            self.pieces.files.settle();
        }
        self.pieces.files.clone()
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
        let mut long = StoredRecording::new(About::of(&fmt(1, 32, true)));
        (long.in_pieces, long.in_buffers) = (500, 500);
        long.note_trim(300, 20);
        assert_eq!((long.in_pieces, long.in_buffers()), (500, 200));
        assert_eq!((long.trimmed(), long.trimmed_lost), (300, 20));
    }
}
