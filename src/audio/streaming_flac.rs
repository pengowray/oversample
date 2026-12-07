// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Streamed FLAC files: frames are read from the file when they are needed,
//! so a file of any size can be opened without holding it in memory.
//!
//! Every FLAC frame says where it belongs: its header holds its frame number
//! (fixed block size) or its first sample number (variable block size), and
//! a CRC-8 over the header and a CRC-16 over the frame let a reader find
//! frames by searching for their sync code. To decode from sample `s`,
//! [`FlacFrames`] starts at the closest frame it knows before `s`: from the
//! file's SEEKTABLE, from earlier reads, or by probing the file. A probe
//! guesses the byte offset of `s` from the frames known on either side,
//! finds the first frame after the guess, and narrows the guess until a
//! known frame is close before `s`. Claxon decodes the frames.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::Cursor;

use claxon::frame::{Block, FrameReader};

use super::streaming_chunks::{ChunkDecoder, ChunkedSource};
use super::streaming_source::FileHandle;
use crate::audio::channel_layout::{channel_mask_comment, ChannelLayout};

/// A streamed FLAC file.
pub type StreamingFlacSource = ChunkedSource<FlacFrames>;

/// Bytes read at a time while decoding frames in order.
const READ_BYTES: u64 = 1 << 20;
/// Bytes searched for a frame by each probe, on top of one whole frame.
const PROBE_BYTES: u64 = 64 << 10;
/// A known frame this many bytes or fewer before a sample is decoded from
/// as it is. Further away, the file is probed for a closer one.
const NEAR_BYTES: u64 = 2 << 20;
/// Probes tried before decoding from the closest frame found so far.
const MAX_PROBES: usize = 48;
/// Bytes at the end of the file searched for its last frame, on top of one
/// whole frame.
const TAIL_BYTES: u64 = 256 << 10;

/// What the metadata blocks at the start of a FLAC file say.
#[derive(Clone, Debug)]
pub struct FlacInfo {
    pub sample_rate: u32,
    pub channels: u32,
    pub bits_per_sample: u32,
    /// Frames in the file, from STREAMINFO; 0 when it does not say.
    pub total_frames: u64,
    pub max_block: u32,
    /// Largest frame in bytes, from STREAMINFO; 0 when it does not say.
    pub max_frame_bytes: u32,
    /// Byte offset of the first frame.
    pub audio_start: u64,
    /// SEEKTABLE points: first sample of a frame, and its byte offset from
    /// `audio_start`.
    pub seek_points: Vec<(u64, u64)>,
    /// The channel mask in the file's tags.
    pub channel_mask: Option<u32>,
}

/// Read the metadata blocks of the FLAC file behind `handle`. Only
/// STREAMINFO, SEEKTABLE and the tags are read; other blocks (pictures) are
/// skipped without reading them.
pub async fn read_flac_info(handle: &FileHandle, file_size: u64) -> Result<FlacInfo, String> {
    let head = handle.read_range(0, (64u64 << 10).min(file_size)).await?;
    if head.len() < 42 || &head[0..4] != b"fLaC" {
        return Err("Not a FLAC file".into());
    }
    let mut info: Option<FlacInfo> = None;
    let mut seek_points = Vec::new();
    let mut channel_mask = None;
    let mut pos = 4u64;
    loop {
        let header = metadata_bytes(handle, &head, pos, 4, file_size).await?;
        let last = header[0] & 0x80 != 0;
        let kind = header[0] & 0x7f;
        let len = u32::from_be_bytes([0, header[1], header[2], header[3]]);
        let body = pos + 4;
        match kind {
            0 => {
                let bytes = metadata_bytes(handle, &head, body, u64::from(len), file_size).await?;
                let block = claxon::metadata::read_metadata_block(&mut Cursor::new(&bytes), 0, len)
                    .map_err(|e| format!("FLAC STREAMINFO: {e}"))?;
                let claxon::metadata::MetadataBlock::StreamInfo(si) = block else {
                    return Err("FLAC STREAMINFO could not be read".into());
                };
                info = Some(FlacInfo {
                    sample_rate: si.sample_rate,
                    channels: si.channels,
                    bits_per_sample: si.bits_per_sample,
                    total_frames: si.samples.unwrap_or(0),
                    max_block: u32::from(si.max_block_size),
                    max_frame_bytes: si.max_frame_size.unwrap_or(0),
                    audio_start: 0,
                    seek_points: Vec::new(),
                    channel_mask: None,
                });
            }
            3 => {
                let bytes = metadata_bytes(handle, &head, body, u64::from(len), file_size).await?;
                for point in bytes.chunks_exact(18) {
                    let sample = u64::from_be_bytes(point[0..8].try_into().unwrap());
                    let offset = u64::from_be_bytes(point[8..16].try_into().unwrap());
                    // All ones marks a placeholder point.
                    if sample != u64::MAX {
                        seek_points.push((sample, offset));
                    }
                }
            }
            // Only a file with more than 2 channels uses its channel mask.
            4 if info.as_ref().is_some_and(|i| i.channels > 2) => {
                let bytes = metadata_bytes(handle, &head, body, u64::from(len), file_size).await?;
                channel_mask = channel_mask_comment(&bytes);
            }
            127 => return Err("FLAC: invalid metadata block".into()),
            _ => {}
        }
        if pos == 4 && kind != 0 {
            return Err("FLAC: the first metadata block is not STREAMINFO".into());
        }
        pos = body + u64::from(len);
        if last {
            break;
        }
    }
    let mut info = info.ok_or("FLAC: no STREAMINFO block")?;
    if info.sample_rate == 0 {
        return Err("FLAC: sample rate is 0".into());
    }
    info.audio_start = pos;
    info.seek_points = seek_points;
    info.channel_mask = channel_mask;
    Ok(info)
}

/// `len` bytes of metadata at `at`, from `head` when it holds them.
async fn metadata_bytes(
    handle: &FileHandle,
    head: &[u8],
    at: u64,
    len: u64,
    file_size: u64,
) -> Result<Vec<u8>, String> {
    let end = at + len;
    if end > file_size {
        return Err("FLAC: the metadata runs past the end of the file".into());
    }
    if end as usize <= head.len() {
        return Ok(head[at as usize..end as usize].to_vec());
    }
    let bytes = handle.read_range(at, len).await?;
    if (bytes.len() as u64) < len {
        return Err("FLAC: the metadata could not be read".into());
    }
    Ok(bytes)
}

/// Why a frame could not be read at a position.
enum NoFrame {
    /// The bytes end inside the frame.
    NeedMore,
    /// Not a frame, or a damaged one.
    Bad,
}

/// One decoded frame.
struct Frame {
    block: Block,
    /// First sample of the frame in the file.
    time: u64,
    /// Bytes the frame takes up.
    bytes: usize,
}

/// Decodes any span of a FLAC file from byte ranges read when needed.
pub struct FlacFrames {
    handle: FileHandle,
    file_size: u64,
    info: FlacInfo,
    total_frames: u64,
    /// Divides decoded integers into -1.0..1.0, as the in-memory loader does.
    scale: f32,
    /// Bytes no frame of this file can be larger than.
    frame_limit: u64,
    /// Frame starts found by decoding: first sample → byte offset.
    known: RefCell<BTreeMap<u64, u64>>,
    /// SEEKTABLE points not yet checked by decoding. All of them are dropped
    /// when one turns out wrong.
    seek_points: RefCell<BTreeMap<u64, u64>>,
    /// Damaged frames have been logged.
    damage_logged: Cell<bool>,
    /// Probes made and frames decoded so far, for the tests.
    probes: Cell<u32>,
    frames_decoded: Cell<u64>,
}

impl FlacFrames {
    /// Read the end of the file to find its length, and note the SEEKTABLE
    /// points.
    pub async fn new(handle: FileHandle, file_size: u64, info: FlacInfo) -> Result<Self, String> {
        let channels = info.channels.max(1);
        let bps = info.bits_per_sample;
        if !(4..=32).contains(&bps) {
            return Err(format!("FLAC: {bps} bits per sample is not supported"));
        }
        // A frame of uncompressed samples (the largest kind) plus headers.
        let block = u64::from(info.max_block.max(16));
        let verbatim = block * u64::from(channels) * u64::from(bps + 1) / 8 + 1024;
        let frame_limit = verbatim.max(u64::from(info.max_frame_bytes)) + 1024;
        let mut known = BTreeMap::new();
        known.insert(0, info.audio_start);
        let seek_points: BTreeMap<u64, u64> = info
            .seek_points
            .iter()
            .map(|&(sample, offset)| (sample, info.audio_start + offset))
            .filter(|&(_, at)| at < file_size)
            .collect();
        let mut frames = FlacFrames {
            handle,
            file_size,
            total_frames: info.total_frames,
            scale: (1u64 << (bps - 1)) as f32,
            frame_limit,
            known: RefCell::new(known),
            seek_points: RefCell::new(seek_points),
            damage_logged: Cell::new(false),
            probes: Cell::new(0),
            frames_decoded: Cell::new(0),
            info,
        };
        frames.total_frames = frames.find_length().await?;
        Ok(frames)
    }

    pub fn total_frames(&self) -> u64 {
        self.total_frames
    }

    pub fn info(&self) -> &FlacInfo {
        &self.info
    }

    /// Frames in the file: the end of the last frame found in its last
    /// bytes. STREAMINFO's count when no frame is found there (as when tags
    /// follow the audio).
    async fn find_length(&self) -> Result<u64, String> {
        let window = TAIL_BYTES + self.frame_limit;
        let from = self
            .file_size
            .saturating_sub(window)
            .max(self.info.audio_start);
        let tail = self.handle.read_range(from, self.file_size - from).await?;
        let mut end: Option<u64> = None;
        let mut at = 0;
        while let Some(p) = find_sync(&tail, at) {
            match self.read_frame(&tail, p) {
                Ok(frame) => {
                    end = Some(frame.time + u64::from(frame.block.duration()));
                    at = p + frame.bytes;
                }
                Err(_) => at = p + 1,
            }
        }
        let streaminfo = self.info.total_frames;
        match end {
            Some(end) if streaminfo != 0 && end != streaminfo => {
                log::warn!(
                    "FLAC: STREAMINFO says {streaminfo} frames, the last frame ends at {end}; reading {end}"
                );
                Ok(end)
            }
            Some(end) => Ok(end),
            None if streaminfo != 0 => Ok(streaminfo),
            None => Err("FLAC: no frames found at the end of the file".into()),
        }
    }

    /// Decode the frame that starts at `buf[at]`.
    fn read_frame(&self, buf: &[u8], at: usize) -> Result<Frame, NoFrame> {
        let data = &buf[at..];
        if data.len() < 2 {
            return Err(NoFrame::NeedMore);
        }
        if data[0] != 0xFF || data[1] & 0xFE != 0xF8 {
            return Err(NoFrame::Bad);
        }
        let fixed_block_size = data[1] == 0xF8;
        let mut cursor = Cursor::new(data);
        let result = FrameReader::new(&mut cursor).read_next_or_eof(Vec::new());
        let block = match result {
            Ok(Some(block)) => block,
            Ok(None) => return Err(NoFrame::NeedMore),
            Err(claxon::Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Err(NoFrame::NeedMore)
            }
            Err(_) => return Err(NoFrame::Bad),
        };
        if block.channels() != self.info.channels || block.duration() == 0 {
            return Err(NoFrame::Bad);
        }
        // Claxon gives a fixed-block-size frame's position as its frame
        // number times its own size, which is wrong for a last frame shorter
        // than the others. STREAMINFO's block size is the size of the others.
        let time = if fixed_block_size && self.info.max_block > 0 {
            block.time() / u64::from(block.duration()) * u64::from(self.info.max_block)
        } else {
            block.time()
        };
        Ok(Frame {
            block,
            time,
            bytes: cursor.position() as usize,
        })
    }

    async fn read(&self, at: u64, len: u64) -> Result<Vec<u8>, String> {
        let len = len.min(self.file_size.saturating_sub(at));
        self.handle.read_range(at, len).await
    }

    /// The first frame that starts in `[at, at + PROBE_BYTES)`: its first
    /// sample and byte offset.
    async fn probe(&self, at: u64) -> Result<Option<(u64, u64)>, String> {
        self.probes.set(self.probes.get() + 1);
        let buf = self.read(at, PROBE_BYTES + self.frame_limit).await?;
        let mut from = 0;
        while let Some(p) = find_sync(&buf, from) {
            if p as u64 >= PROBE_BYTES {
                break;
            }
            match self.read_frame(&buf, p) {
                Ok(frame) if frame.time < self.total_frames => {
                    return Ok(Some((frame.time, at + p as u64)))
                }
                Ok(_) | Err(NoFrame::Bad) => from = p + 1,
                Err(NoFrame::NeedMore) => {
                    if at + buf.len() as u64 >= self.file_size {
                        from = p + 1;
                    } else {
                        break;
                    }
                }
            }
        }
        Ok(None)
    }

    /// The closest frame start at or before sample `s` and the closest one
    /// after it, from frames found by decoding and (when `seek_points`) the
    /// SEEKTABLE points not yet checked.
    fn nearest(&self, s: u64, seek_points: bool) -> ((u64, u64), (u64, u64)) {
        let mut lo = (0, self.info.audio_start);
        let mut hi = (self.total_frames, self.file_size);
        // Frames found by decoding go last, so they win over a SEEKTABLE
        // point for the same sample.
        let mut look = |map: &BTreeMap<u64, u64>| {
            if let Some((&a, &b)) = map.range(..=s).next_back() {
                if a >= lo.0 {
                    lo = (a, b);
                }
            }
            if let Some((&a, &b)) = map.range(s + 1..).next() {
                if a <= hi.0 {
                    hi = (a, b);
                }
            }
        };
        if seek_points {
            look(&self.seek_points.borrow());
        }
        look(&self.known.borrow());
        (lo, hi)
    }

    /// A frame start at or before sample `s`, close enough to decode from.
    async fn entry_for(&self, s: u64) -> Result<(u64, u64), String> {
        let ((mut lo_s, mut lo_b), (mut hi_s, mut hi_b)) = self.nearest(s, true);
        for _ in 0..MAX_PROBES {
            if hi_s <= lo_s || hi_b <= lo_b {
                break;
            }
            let per_frame = (hi_b - lo_b) as f64 / (hi_s - lo_s) as f64;
            if (s - lo_s) as f64 * per_frame <= NEAR_BYTES as f64 {
                break;
            }
            // Aim a little before `s`, so the frame found is likely before it.
            let aim = (s - lo_s) as f64 * per_frame - PROBE_BYTES as f64;
            let guess = lo_b + (aim.max(1.0) as u64).min(hi_b - lo_b - 1);
            match self.probe(guess).await? {
                Some((t, b)) if t <= s && b > lo_b => {
                    self.known.borrow_mut().insert(t, b);
                    (lo_s, lo_b) = (t, b);
                }
                Some((t, b)) if t > s && b < hi_b => {
                    self.known.borrow_mut().insert(t, b);
                    (hi_s, hi_b) = (t, b);
                }
                // A frame already known, or none: no frame starts between
                // the guess and the frame after `s` that is known.
                _ => {
                    hi_b = guess;
                    if hi_b <= lo_b + PROBE_BYTES {
                        break;
                    }
                }
            }
        }
        Ok((lo_s, lo_b))
    }

    /// Decode frames from the frame at `entry_b` (whose first sample should
    /// be `entry_s`) into `out`, which holds frames `[start, end)`. False
    /// when no frame with that first sample starts at `entry_b`.
    async fn decode_from(
        &self,
        entry_s: u64,
        entry_b: u64,
        start: u64,
        end: u64,
        out: &mut [f32],
    ) -> Result<bool, String> {
        let channels = self.info.channels as usize;
        let mut buf_at = entry_b;
        let mut buf = self.read(entry_b, READ_BYTES).await?;
        let mut at = 0usize;
        let mut first = true;
        // Frames before this were decoded; a frame found by searching after
        // damage must start after it.
        let mut decoded_to = 0u64;
        let mut filled = 0u64;
        loop {
            let pos = buf_at + at as u64;
            if pos >= self.file_size {
                break;
            }
            match self.read_frame(&buf, at) {
                Ok(frame) => {
                    if first {
                        if frame.time != entry_s {
                            return Ok(false);
                        }
                        self.known.borrow_mut().insert(entry_s, entry_b);
                        first = false;
                    }
                    if frame.time < decoded_to {
                        // A sync code inside damaged data that passed the
                        // checks: skip it.
                        at += 1;
                        continue;
                    }
                    if frame.time >= end {
                        self.known.borrow_mut().insert(frame.time, pos);
                        break;
                    }
                    let duration = u64::from(frame.block.duration());
                    self.frames_decoded
                        .set(self.frames_decoded.get() + duration);
                    let from = frame.time.max(start);
                    let to = (frame.time + duration).min(end);
                    for c in 0..channels {
                        let samples = frame.block.channel(c as u32);
                        for t in from..to {
                            out[(t - start) as usize * channels + c] =
                                samples[(t - frame.time) as usize] as f32 / self.scale;
                        }
                    }
                    filled += to.saturating_sub(from);
                    // The frame that holds `end` is where a read from `end`
                    // starts.
                    if frame.time + duration > end {
                        self.known.borrow_mut().insert(frame.time, pos);
                    }
                    decoded_to = frame.time + duration;
                    at += frame.bytes;
                }
                Err(NoFrame::NeedMore)
                    if buf_at + (buf.len() as u64) < self.file_size
                        && ((buf.len() - at) as u64) < self.frame_limit =>
                {
                    let next = self.read(buf_at + buf.len() as u64, READ_BYTES).await?;
                    buf.drain(..at);
                    buf.extend_from_slice(&next);
                    buf_at = pos;
                    at = 0;
                }
                Err(NoFrame::NeedMore) if buf_at + (buf.len() as u64) >= self.file_size => {
                    if first && entry_b != self.info.audio_start {
                        return Ok(false);
                    }
                    log::warn!("FLAC: the file ends inside a frame, at byte {pos}");
                    break;
                }
                Err(_) => {
                    if first && entry_b != self.info.audio_start {
                        return Ok(false);
                    }
                    first = false;
                    if !self.damage_logged.replace(true) {
                        log::warn!("FLAC: damaged frame at byte {pos}; its samples are silent");
                    }
                    // Look for the next frame.
                    match find_sync(&buf, at + 1) {
                        Some(p) => at = p,
                        None => {
                            let keep = buf.len().saturating_sub(1).max(at + 1).min(buf.len());
                            let next = self.read(buf_at + buf.len() as u64, READ_BYTES).await?;
                            if next.is_empty() {
                                break;
                            }
                            buf_at += keep as u64;
                            buf.drain(..keep);
                            buf.extend_from_slice(&next);
                            at = 0;
                        }
                    }
                }
            }
        }
        if filled < end - start && decoded_to < end && !self.damage_logged.get() {
            log::warn!(
                "FLAC: frames {}..{end} were not found; they are silent",
                decoded_to.max(start)
            );
        }
        Ok(true)
    }
}

impl ChunkDecoder for FlacFrames {
    async fn decode_span(&self, start: u64, end: u64) -> Result<Vec<f32>, String> {
        let end = end.min(self.total_frames);
        let channels = self.info.channels as usize;
        let mut out = vec![0.0f32; end.saturating_sub(start) as usize * channels];
        if start >= end {
            return Ok(out);
        }
        for _ in 0..3 {
            let (entry_s, entry_b) = self.entry_for(start).await?;
            if self
                .decode_from(entry_s, entry_b, start, end, &mut out)
                .await?
            {
                return Ok(out);
            }
            // Frames found by decoding are frame starts, so this was a
            // SEEKTABLE point.
            log::warn!(
                "FLAC: the SEEKTABLE point for sample {entry_s} (byte {entry_b}) is not a frame start; the SEEKTABLE is not used"
            );
            self.seek_points.borrow_mut().clear();
        }
        Err(format!("FLAC: no frame found before sample {start}"))
    }
}

/// The first position at or after `from` that starts with a FLAC frame sync
/// code (0xFFF8 or 0xFFF9).
fn find_sync(buf: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 1 < buf.len() {
        if buf[i] == 0xFF && buf[i + 1] & 0xFE == 0xF8 {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Read the metadata of the FLAC file behind `handle`, find its length and
/// decode its first 30 s.
pub async fn open_flac(
    handle: &FileHandle,
    file_size: u64,
) -> Result<(StreamingFlacSource, FlacInfo), String> {
    let info = read_flac_info(handle, file_size).await?;
    let frames = FlacFrames::new(handle.clone(), file_size, info.clone()).await?;
    let total = frames.total_frames();
    let (rate, channels) = (info.sample_rate, info.channels);
    let layout = ChannelLayout::flac(channels, info.channel_mask);
    let source = ChunkedSource::open(frames, "FLAC", rate, channels, layout, total).await?;
    Ok((source, info))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::source::AudioSource;
    use crate::audio::streaming_chunks::block_on;
    use crate::audio::streaming_chunks::test_support::{check_every_order, Reference};
    use crate::audio::streaming_packets::test_files;
    use std::sync::Arc;

    fn open(bytes: &[u8]) -> StreamingFlacSource {
        let handle = FileHandle::Bytes(Arc::new(bytes.to_vec()));
        block_on(open_flac(&handle, bytes.len() as u64))
            .expect("open")
            .0
    }

    /// The streamed file reads every frame, in any order and after
    /// eviction, exactly as the full decode does.
    fn check_bytes(bytes: &[u8]) {
        let reference = Reference::full_decode(bytes);
        let src = open(bytes);
        check_every_order(&src, &reference, 0.0);
    }

    /// A FLAC file made in the test: 16-bit samples stored uncompressed
    /// (verbatim subframes), the test tone of [`test_files::marker_expr`]
    /// without its loud second.
    struct Writer {
        rate: u32,
        channels: u32,
        frames: u64,
        /// Block sizes, used in turn.
        blocks: Vec<u32>,
        /// Frame headers give the first sample (variable block size) rather
        /// than the frame number.
        variable: bool,
        /// A SEEKTABLE point every this many frames.
        seek_every: Option<u64>,
    }

    fn crc8(data: &[u8]) -> u8 {
        let mut crc = 0u8;
        for &b in data {
            crc ^= b;
            for _ in 0..8 {
                crc = if crc & 0x80 != 0 {
                    (crc << 1) ^ 0x07
                } else {
                    crc << 1
                };
            }
        }
        crc
    }

    fn crc16(data: &[u8]) -> u16 {
        let mut crc = 0u16;
        for &b in data {
            crc ^= u16::from(b) << 8;
            for _ in 0..8 {
                crc = if crc & 0x8000 != 0 {
                    (crc << 1) ^ 0x8005
                } else {
                    crc << 1
                };
            }
        }
        crc
    }

    /// FLAC's variable-length number coding (like UTF-8, up to 36 bits).
    fn coded_number(n: u64, out: &mut Vec<u8>) {
        if n < 0x80 {
            out.push(n as u8);
            return;
        }
        let extra = match n {
            0..=0x7ff => 1,
            0x800..=0xffff => 2,
            0x1_0000..=0x1f_ffff => 3,
            0x20_0000..=0x3ff_ffff => 4,
            0x400_0000..=0x7fff_ffff => 5,
            _ => 6,
        };
        let lead: u8 = !(0xffu8 >> (extra + 1));
        out.push(lead | (n >> (6 * extra)) as u8 & (0x7f >> (extra + 1)));
        for i in (0..extra).rev() {
            out.push(0x80 | ((n >> (6 * i)) & 0x3f) as u8);
        }
    }

    fn sample(t: u64, rate: u32, channel: u32) -> i16 {
        let secs = t as f64 / f64::from(rate);
        let hz = 1000.0 + 250.0 * ((secs.floor() as u64) % 40) as f64;
        let gain = if channel == 1 { 0.5 } else { 1.0 };
        (0.3 * gain * (2.0 * std::f64::consts::PI * hz * secs).sin() * 32767.0).round() as i16
    }

    impl Writer {
        fn write(&self) -> Vec<u8> {
            let mut audio = Vec::new();
            let mut points = Vec::new();
            let (mut t, mut n, mut min_block, mut max_block) = (0u64, 0usize, u32::MAX, 0u32);
            while t < self.frames {
                let size = self.blocks[n % self.blocks.len()].min((self.frames - t) as u32);
                if let Some(every) = self.seek_every {
                    if points
                        .last()
                        .map_or(true, |&(s, _): &(u64, u64)| t >= s + every)
                    {
                        points.push((t, audio.len() as u64));
                    }
                }
                let at = audio.len();
                audio.extend_from_slice(&[0xFF, if self.variable { 0xF9 } else { 0xF8 }]);
                // Block size from 16 bits after the number; rate from STREAMINFO.
                audio.push(0x70);
                // Independent channels, 16 bits.
                audio.push((((self.channels - 1) as u8) << 4) | 0x08);
                coded_number(if self.variable { t } else { n as u64 }, &mut audio);
                audio.extend_from_slice(&((size - 1) as u16).to_be_bytes());
                let crc = crc8(&audio[at..]);
                audio.push(crc);
                for c in 0..self.channels {
                    audio.push(0x02); // verbatim subframe
                    for i in 0..u64::from(size) {
                        audio.extend_from_slice(&sample(t + i, self.rate, c).to_be_bytes());
                    }
                }
                let crc = crc16(&audio[at..]);
                audio.extend_from_slice(&crc.to_be_bytes());
                // STREAMINFO's block sizes leave out the last, shorter, block.
                if t + u64::from(size) < self.frames || n == 0 {
                    min_block = min_block.min(size);
                    max_block = max_block.max(size);
                }
                t += u64::from(size);
                n += 1;
            }
            let mut file = b"fLaC".to_vec();
            let mut streaminfo = Vec::new();
            streaminfo.extend_from_slice(&(min_block as u16).to_be_bytes());
            streaminfo.extend_from_slice(&(max_block as u16).to_be_bytes());
            streaminfo.extend_from_slice(&[0; 6]); // frame sizes unknown
            let packed: u64 = (u64::from(self.rate) << 44)
                | (u64::from(self.channels - 1) << 41)
                | (15u64 << 36)
                | self.frames;
            streaminfo.extend_from_slice(&packed.to_be_bytes());
            streaminfo.extend_from_slice(&[0; 16]); // no MD5
            let last = points.is_empty();
            file.push(if last { 0x80 } else { 0x00 });
            file.extend_from_slice(&(streaminfo.len() as u32).to_be_bytes()[1..]);
            file.extend_from_slice(&streaminfo);
            if !points.is_empty() {
                file.push(0x83);
                file.extend_from_slice(&((points.len() * 18) as u32).to_be_bytes()[1..]);
                for (sample, offset) in points {
                    file.extend_from_slice(&sample.to_be_bytes());
                    file.extend_from_slice(&offset.to_be_bytes());
                    file.extend_from_slice(&0u16.to_be_bytes());
                }
            }
            file.extend_from_slice(&audio);
            file
        }
    }

    #[test]
    fn ffmpeg_stereo_blocks_that_do_not_divide_chunks() {
        // ffmpeg writes no SEEKTABLE: every far read probes the file.
        let args = ["-c:a", "flac", "-frame_size", "4000"];
        if let Some(bytes) = test_files::make("odd-blocks.flac", 75.0, 48_000, 2, &args) {
            check_bytes(&bytes);
        }
    }

    #[test]
    fn ffmpeg_mono_192k_24_bit() {
        let args = [
            "-c:a",
            "flac",
            "-sample_fmt",
            "s32",
            "-bits_per_raw_sample",
            "24",
        ];
        if let Some(bytes) = test_files::make("hi-rate.flac", 40.0, 192_000, 1, &args) {
            check_bytes(&bytes);
        }
    }

    #[test]
    fn variable_block_sizes_with_seektable() {
        let bytes = Writer {
            rate: 44_100,
            channels: 2,
            frames: 44_100 * 50 + 123,
            blocks: vec![4096, 1000, 16_384, 333, 4608],
            variable: true,
            seek_every: Some(441_000),
        }
        .write();
        check_bytes(&bytes);
    }

    #[test]
    fn variable_block_sizes_without_seektable() {
        let bytes = Writer {
            rate: 48_000,
            channels: 1,
            frames: 48_000 * 60,
            blocks: vec![1152, 8192, 4095],
            variable: true,
            seek_every: None,
        }
        .write();
        check_bytes(&bytes);
    }

    #[test]
    fn fixed_block_size_with_a_short_last_frame() {
        // 4100 does not divide the length: the last frame is shorter, and
        // its frame number times its own size would place it wrongly.
        let bytes = Writer {
            rate: 32_000,
            channels: 2,
            frames: 32_000 * 45 + 77,
            blocks: vec![4100],
            variable: false,
            seek_every: Some(320_000),
        }
        .write();
        check_bytes(&bytes);
    }

    #[test]
    fn wrong_seektable_points_are_not_used() {
        let mut bytes = Writer {
            rate: 48_000,
            channels: 1,
            frames: 48_000 * 50,
            blocks: vec![4096],
            variable: false,
            seek_every: Some(240_000),
        }
        .write();
        // Move every point's offset 5 bytes into its frame.
        let table = 4 + 4 + 34 + 4;
        let points = u32::from_be_bytes([0, bytes[table - 3], bytes[table - 2], bytes[table - 1]])
            as usize
            / 18;
        for p in 0..points {
            let at = table + p * 18 + 8;
            let offset = u64::from_be_bytes(bytes[at..at + 8].try_into().unwrap()) + 5;
            bytes[at..at + 8].copy_from_slice(&offset.to_be_bytes());
        }
        check_bytes(&bytes);

        // A decoder that knows only the first frame and the SEEKTABLE starts
        // a read at 45.5 s from the point at 45 s, which is wrong.
        let reference = Reference::full_decode(&bytes);
        let handle = FileHandle::Bytes(Arc::new(bytes.clone()));
        let info = block_on(read_flac_info(&handle, bytes.len() as u64)).unwrap();
        let frames = block_on(FlacFrames::new(handle, bytes.len() as u64, info)).unwrap();
        let start = 48_000 * 45 + 24_000;
        let got = block_on(frames.decode_span(start, start + 4096)).unwrap();
        let want = &reference.interleaved[start as usize..start as usize + 4096];
        assert_eq!(got, want);
        assert!(frames.seek_points.borrow().is_empty());
    }

    #[test]
    fn reading_in_order_decodes_each_frame_about_once() {
        let bytes = Writer {
            rate: 96_000,
            channels: 1,
            frames: 96_000 * 60,
            blocks: vec![4608, 1152],
            variable: true,
            seek_every: None,
        }
        .write();
        let src = open(&bytes);
        let total = src.total_samples();
        let mut at = 0;
        while at < total {
            let len = (total - at).min(100_000) as usize;
            block_on(crate::audio::streaming_source::read_region_ready(
                &src,
                crate::audio::source::ChannelView::MonoMix,
                at,
                len,
            ))
            .expect("ready");
            at += len as u64;
        }
        // Each chunk starts at the frame that holds its first sample, which
        // the read of the chunk before found: no probes. Decoded twice: the
        // frames that cross chunk boundaries, and the chunk that holds the
        // end of the first 30 s (decoded for the first 30 s, then as a
        // chunk).
        assert_eq!(src.decoder().probes.get(), 0);
        let chunk = crate::audio::streaming_source::CHUNK_FRAMES as u64;
        let most = total + chunk + total.div_ceil(chunk) * 4608;
        let decoded = src.decoder().frames_decoded.get();
        assert!(decoded <= most, "{decoded} frames decoded for {total}");
    }

    #[test]
    fn a_damaged_frame_reads_as_silence_and_the_rest_reads() {
        let good = Writer {
            rate: 48_000,
            channels: 1,
            frames: 48_000 * 50,
            blocks: vec![4096],
            variable: false,
            seek_every: None,
        }
        .write();
        let mut reference = Reference::full_decode(&good);
        // Find frame 500 (42.7 s, after the first 30 s) by walking the frames.
        let handle = FileHandle::Bytes(Arc::new(good.clone()));
        let info = block_on(read_flac_info(&handle, good.len() as u64)).unwrap();
        let frames = block_on(FlacFrames::new(handle, good.len() as u64, info.clone())).unwrap();
        let mut at = info.audio_start as usize;
        for _ in 0..500 {
            at += frames.read_frame(&good, at).ok().expect("frame").bytes;
        }
        // Change one sample byte: the frame's CRC-16 no longer matches.
        let mut bad = good.clone();
        bad[at + 200] ^= 0x55;
        for s in &mut reference.interleaved[500 * 4096..501 * 4096] {
            *s = 0.0;
        }
        let src = open(&bad);
        check_every_order(&src, &reference, 0.0);
    }

    /// Any FLAC files: `STREAM_TEST_FILES` lists files or folders, separated
    /// by `:`. Run with `cargo test --release -p oversample --lib
    /// streaming_flac::tests::files_from_env -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn files_from_env() {
        for path in crate::audio::streaming_chunks::test_support::files_from_env("flac") {
            let bytes = std::fs::read(&path).expect("read");
            let started = std::time::Instant::now();
            let reference = Reference::full_decode(&bytes);
            let decoded_in = started.elapsed();
            let started = std::time::Instant::now();
            let src = open(&bytes);
            eprintln!(
                "{}: {} frames, {} ch; full decode {:.2} s, streamed open {:.2} s",
                path.display(),
                reference.frames(),
                reference.channels,
                decoded_in.as_secs_f64(),
                started.elapsed().as_secs_f64()
            );
            check_every_order(&src, &reference, 0.0);
        }
    }
}
