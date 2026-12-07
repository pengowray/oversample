// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Compressed files held in memory and decoded packet by packet (MP3, Ogg
//! Vorbis), so any span of the file can be decoded on its own.
//!
//! When the file opens, symphonia's demuxer reads every packet once without
//! decoding it. Each packet's data goes into one buffer, and its position in
//! the decoded file goes into a list: the packet's timestamp after the frames
//! the decoder trims (MP3 encoder delay, Vorbis start), which is where a
//! straight decode from the start puts its first sample.
//!
//! To decode a span, the decoder is reset and starts a few packets before the
//! packet that holds the span's first frame. Those packets are decoded and
//! their output dropped: an MP3 frame can take its data from up to 511 bytes
//! of earlier frames (the bit reservoir) and overlaps the frame before it, and
//! a Vorbis packet overlaps the one before it. After that warm-up the samples
//! equal a straight decode from the start of the file.

use std::cell::RefCell;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::PacketRef;
use symphonia::core::units::{Duration, Timestamp};

use super::streaming_chunks::{ChunkDecoder, ChunkedSource};
use crate::audio::channel_layout::ChannelLayout;

/// A streamed MP3 or Ogg file.
pub type PacketSource = ChunkedSource<PacketStream>;

/// Largest compressed file held in memory to stream (the same limit as M4A).
/// Opening needs twice this for a moment: the file and the packets.
pub(crate) const MAX_IN_MEMORY_BYTES: u64 = 1_500_000_000;

/// Packets decoded and dropped before a span's first packet. An MP3 frame's
/// data can start up to 511 bytes back, which is up to nine frames at the
/// lowest bit rates, and its output overlaps the frame before.
pub(crate) const MP3_WARMUP_PACKETS: usize = 16;

/// Packets at the end of the file decoded when it opens to learn its exact
/// length: the last packets can be shortened to drop the encoder's padding.
const TAIL_PACKETS: usize = 8;

/// One packet of the stream.
#[derive(Clone, Copy, Debug)]
struct PacketEntry {
    /// Where the packet's data starts in [`PacketStream::data`].
    offset: u64,
    len: u32,
    /// Frame of the decoded file where the packet's first output frame goes.
    pos: u64,
    trim_start: u32,
    trim_end: u32,
}

/// The packets of one audio track, in memory, with a decoder.
pub struct PacketStream {
    label: &'static str,
    data: Vec<u8>,
    packets: Vec<PacketEntry>,
    decoder: RefCell<Box<dyn AudioDecoder>>,
    track_id: u32,
    sample_rate: u32,
    channels: usize,
    layout: Option<ChannelLayout>,
    warmup: usize,
    total_frames: u64,
}

impl std::fmt::Debug for PacketStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PacketStream")
            .field("format", &self.label)
            .field("packets", &self.packets.len())
            .field("total_frames", &self.total_frames)
            .finish()
    }
}

impl PacketStream {
    /// List the packets of the default audio track of `bytes` (a whole
    /// file) and find the exact decoded length. `ext` is the file extension
    /// hint for the probe ("mp3", "ogg"), `label` names the format in errors
    /// and log lines, and `warmup` is how many packets to decode before a
    /// span's first packet.
    pub(crate) async fn index(
        bytes: Vec<u8>,
        ext: &str,
        label: &'static str,
        warmup: usize,
    ) -> Result<Self, String> {
        let file_size = bytes.len();
        // The same source as the in-memory loader, so both read the same
        // packets (see `symphonia_media_source` for why MP3 does not seek).
        let source = crate::audio::loader::symphonia_media_source(bytes, ext == "mp3");
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        hint.with_extension(ext);
        let mut format = symphonia::default::get_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| format!("{label} probe error: {e}"))?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| format!("No audio track in {label}"))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|cp| cp.audio())
            .ok_or_else(|| format!("{label} missing audio codec parameters"))?
            .clone();
        let track_id = track.id;
        let sample_rate = params
            .sample_rate
            .ok_or_else(|| format!("{label} missing sample rate"))?;
        let positions = params
            .channels
            .as_ref()
            .ok_or_else(|| format!("{label} missing channel info"))?;
        let channels = positions.count();
        let layout = ChannelLayout::symphonia(positions);
        // The same options as the in-memory loader: the decoder trims the
        // encoder's delay and padding.
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(|e| format!("{label} decoder error: {e}"))?;

        let mut data: Vec<u8> = Vec::with_capacity(file_size);
        let mut packets: Vec<PacketEntry> = Vec::new();
        // Packet start (timestamp after the start trim), before it is made
        // relative to the first packet.
        let mut starts: Vec<i64> = Vec::new();
        loop {
            let packet = match format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => break,
                Err(SymphoniaError::ResetRequired) => {
                    log::warn!(
                        "{label}: the file holds a second stream after {} packets; \
                         only the first is read",
                        packets.len()
                    );
                    break;
                }
                Err(e) => {
                    log::warn!(
                        "{label}: reading packets stopped after {} packets: {e}",
                        packets.len()
                    );
                    break;
                }
            };
            if packet.track_id != track_id {
                continue;
            }
            packets.push(PacketEntry {
                offset: data.len() as u64,
                len: packet.data.len() as u32,
                pos: 0,
                trim_start: packet.trim_start.get() as u32,
                trim_end: packet.trim_end.get() as u32,
            });
            starts.push(
                packet
                    .pts
                    .get()
                    .saturating_add(packet.trim_start.get() as i64),
            );
            data.extend_from_slice(&packet.data);
            if packets.len() % 8192 == 0 {
                crate::canvas::tile_cache::yield_to_browser().await;
            }
        }
        // Frees the file's bytes, which the demuxer held.
        drop(format);
        if packets.is_empty() {
            return Err(format!("No {label} packets found"));
        }

        // A stream can start at a time after 0 (an Ogg stream cut from a
        // longer one). A decode from the start puts its first sample at 0.
        let base = starts[0].max(0);
        let mut last = 0u64;
        let mut out_of_order = 0usize;
        for (entry, &start) in packets.iter_mut().zip(&starts) {
            let pos = (start.max(0) - base).max(0) as u64;
            if pos < last {
                out_of_order += 1;
            }
            last = last.max(pos);
            entry.pos = last;
        }
        if out_of_order > 0 {
            log::warn!("{label}: {out_of_order} packets have earlier times than the one before");
        }

        let mut stream = PacketStream {
            label,
            data,
            packets,
            decoder: RefCell::new(decoder),
            track_id,
            sample_rate,
            channels,
            layout,
            warmup,
            total_frames: 0,
        };
        stream.total_frames = stream.find_end()?;
        Ok(stream)
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(crate) fn channels(&self) -> usize {
        self.channels
    }

    pub(crate) fn layout(&self) -> Option<ChannelLayout> {
        self.layout
    }

    /// Exact decoded length of the file.
    pub(crate) fn total_frames(&self) -> u64 {
        self.total_frames
    }

    /// Bytes of packet data held in memory.
    pub(crate) fn data_bytes(&self) -> usize {
        self.data.len()
    }

    /// Bytes used by the packet list.
    pub(crate) fn index_bytes(&self) -> usize {
        self.packets.len() * std::mem::size_of::<PacketEntry>()
    }

    /// The decoded length: where the last packets' output ends. The last
    /// packets are decoded (after the warm-up) because their output can be
    /// shortened to drop the encoder's padding.
    fn find_end(&self) -> Result<u64, String> {
        let n = self.packets.len();
        let tail = n.saturating_sub(TAIL_PACKETS);
        let from = tail.saturating_sub(self.warmup);
        let mut decoder = self.decoder.borrow_mut();
        decoder.reset();
        let mut end = self.packets[tail].pos;
        let mut scratch: Vec<f32> = Vec::new();
        for i in from..n {
            let frames = match self.decode_packet(&mut **decoder, i, &mut scratch) {
                Ok(frames) => frames,
                Err(PacketError::Skip(_)) => 0,
                Err(PacketError::Fatal(e)) => return Err(e),
            };
            if i >= tail {
                end = end.max(self.packets[i].pos + frames as u64);
            }
        }
        Ok(end)
    }

    /// Decode packet `i` into `out` (interleaved). Returns the frames
    /// decoded.
    fn decode_packet(
        &self,
        decoder: &mut dyn AudioDecoder,
        i: usize,
        out: &mut Vec<f32>,
    ) -> Result<usize, PacketError> {
        let e = &self.packets[i];
        let data = &self.data[e.offset as usize..e.offset as usize + e.len as usize];
        let mut packet = PacketRef::new(self.track_id, Timestamp::ZERO, Duration::ZERO, data);
        packet.trim_start = Duration::new(e.trim_start as u64);
        packet.trim_end = Duration::new(e.trim_end as u64);
        match decoder.decode_ref(&packet) {
            Ok(decoded) => {
                let ch = decoded.spec().channels().count();
                if ch != self.channels {
                    return Err(PacketError::Fatal(format!(
                        "{}: packet {i} has {ch} channels, not {}",
                        self.label, self.channels
                    )));
                }
                decoded.copy_to_vec_interleaved(out);
                Ok(out.len() / ch.max(1))
            }
            Err(SymphoniaError::DecodeError(e)) => Err(PacketError::Skip(e.to_string())),
            Err(SymphoniaError::IoError(e)) => Err(PacketError::Skip(e.to_string())),
            Err(e) => Err(PacketError::Fatal(format!("{}: {e}", self.label))),
        }
    }

    /// Decode frames `[start, end)`. See the module notes.
    pub(crate) fn decode_span_now(&self, start: u64, end: u64) -> Result<Vec<f32>, String> {
        let ch = self.channels;
        let mut out = vec![0.0f32; (end.saturating_sub(start)) as usize * ch];
        if end <= start {
            return Ok(out);
        }
        // The last packet that starts at or before `start`.
        let first = self
            .packets
            .partition_point(|p| p.pos <= start)
            .saturating_sub(1);
        let from = first.saturating_sub(self.warmup);
        let mut decoder = self.decoder.borrow_mut();
        decoder.reset();
        let mut scratch: Vec<f32> = Vec::new();
        let mut skipped: Vec<(usize, String)> = Vec::new();
        for i in from..self.packets.len() {
            let pos = self.packets[i].pos;
            if pos >= end {
                break;
            }
            let frames = match self.decode_packet(&mut **decoder, i, &mut scratch) {
                Ok(frames) => frames,
                Err(PacketError::Skip(e)) => {
                    if i >= first {
                        skipped.push((i, e));
                    }
                    continue;
                }
                Err(PacketError::Fatal(e)) => return Err(e),
            };
            if i < first {
                continue; // warm-up
            }
            // Copy the part of [pos, pos + frames) inside [start, end).
            let lo = pos.max(start);
            let hi = (pos + frames as u64).min(end);
            if lo < hi {
                let src = (lo - pos) as usize * ch;
                let dst = (lo - start) as usize * ch;
                let n = (hi - lo) as usize * ch;
                out[dst..dst + n].copy_from_slice(&scratch[src..src + n]);
            }
        }
        if let Some((i, e)) = skipped.first() {
            log::warn!(
                "{}: {} packets between frames {start} and {end} could not be decoded and \
                 are silent (first: packet {i}, {e})",
                self.label,
                skipped.len()
            );
        }
        Ok(out)
    }
}

enum PacketError {
    /// The packet cannot be decoded; the next one can.
    Skip(String),
    /// Decoding cannot go on.
    Fatal(String),
}

impl ChunkDecoder for PacketStream {
    async fn decode_span(&self, start: u64, end: u64) -> Result<Vec<f32>, String> {
        self.decode_span_now(start, end)
    }
}

#[cfg(test)]
pub(crate) mod test_files {
    //! Small MP3 and Ogg files made with ffmpeg for the host tests. Each
    //! second of the signal is a tone at its own frequency, so a sample read
    //! from the wrong time shows.

    use std::path::PathBuf;
    use std::process::Command;

    /// A tone per second: 1 kHz + 250 Hz × (second mod 40) at 0.3, as an
    /// ffmpeg `aevalsrc` expression. The right channel (when there is one)
    /// is the same tone at half the level.
    pub fn marker_expr(channels: u32) -> String {
        // The comma inside mod() is escaped for the filter graph.
        let left = "0.3*sin(2*PI*(1000+250*mod(floor(t)\\,40))*t)";
        if channels == 1 {
            left.to_string()
        } else {
            format!("{left}|0.5*{left}")
        }
    }

    /// Make a file with ffmpeg. `args` are the encoder arguments. `None`
    /// (and a note on stderr) when ffmpeg is not installed.
    pub fn make(name: &str, secs: f64, rate: u32, channels: u32, args: &[&str]) -> Option<Vec<u8>> {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            eprintln!("SKIPPED: ffmpeg is not installed, so {name} cannot be made");
            return None;
        }
        let dir =
            std::env::temp_dir().join(format!("oversample-stream-tests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        let path: PathBuf = dir.join(name);
        let src = format!("aevalsrc={}:s={rate}:d={secs}", marker_expr(channels));
        let status = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                &src,
            ])
            .args(args)
            .arg(&path)
            .status()
            .ok()?;
        assert!(status.success(), "ffmpeg could not make {name}");
        let bytes = std::fs::read(&path).ok();
        let _ = std::fs::remove_file(&path);
        bytes
    }
}
