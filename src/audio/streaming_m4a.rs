// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Streamed M4A files (AAC or ALAC): the list of packets is held in memory,
//! and the packets of a chunk are read from the file when it is decoded.
//!
//! The list comes from the file's `moov` box ([`crate::audio::mp4_index`]),
//! which is about 1% of an audiobook. The rest of the file is read only as
//! it is played, drawn or measured.

use std::cell::RefCell;

use symphonia::core::audio::Channels;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{probe::Hint, FormatOptions};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::PacketRef;
use symphonia::core::units::{Duration, Timestamp};

use super::streaming_chunks::{ChunkDecoder, ChunkedSource};
use super::streaming_source::FileHandle;
use crate::audio::channel_layout::ChannelLayout;
use crate::audio::mp4_index::{self, AudioTrack, PacketBytes, PacketTable};
use crate::types::WavMarker;

/// A streamed M4A file.
pub type StreamingM4aSource = ChunkedSource<M4aStream>;

/// Largest `moov` or `moof` box read. The `moov` of a 10-hour audiobook with
/// cover pictures is about 7 MB.
const MAX_INDEX_BYTES: u64 = 256 * 1024 * 1024;

/// Packets decoded and dropped before a span's first packet: AAC output
/// overlaps the packet before.
const WARMUP_PACKETS: usize = 2;

/// Packets tried at the start of the file to learn what the decoder gives.
const PACKETS_TRIED: usize = 64;

/// Packets this near each other in the file are read together.
const READ_GAP: u64 = 64 * 1024;

/// The parts of an M4A file that say what is in it, without the audio.
pub struct M4aIndex {
    ftyp: Vec<u8>,
    /// The whole `moov` box, with its header.
    moov: Vec<u8>,
    moov_header: usize,
    track: AudioTrack,
}

impl M4aIndex {
    /// Read the boxes of the file behind `handle` up to the `moov` box, and
    /// to the end of the file when it is fragmented.
    pub async fn read(handle: &FileHandle, file_size: u64) -> Result<Self, String> {
        let mut ftyp = None;
        let mut moov: Option<(Vec<u8>, usize)> = None;
        let mut track: Option<AudioTrack> = None;
        let mut fragments: Vec<u64> = Vec::new();
        let mut at = 0u64;
        while at < file_size {
            let head_len = mp4_index::BOX_HEADER_BYTES.min(file_size - at);
            let head = handle.read_range(at, head_len).await?;
            let Some(header) = mp4_index::box_header(&head) else {
                log::warn!("M4A: damaged box at byte {at}");
                break;
            };
            let size = header.size.unwrap_or(file_size - at).min(file_size - at);
            let wanted = matches!(&header.kind, b"ftyp" | b"moov" | b"moof");
            if wanted && size > MAX_INDEX_BYTES {
                return Err(format!("M4A index too large: {:.0} MB", size as f64 / 1e6));
            }
            match &header.kind {
                b"ftyp" => ftyp = Some(handle.read_range(at, size).await?),
                b"moov" => {
                    let bytes = handle.read_range(at, size).await?;
                    if (bytes.len() as u64) < size {
                        return Err("M4A index is cut short".into());
                    }
                    let start = header.header_len as usize;
                    track = AudioTrack::from_moov(&bytes[start..]);
                    if track.is_none() {
                        return Err("No audio track found in M4A".into());
                    }
                    moov = Some((bytes, start));
                }
                // Read after the `moov` box, which says what they leave out.
                b"moof" => fragments.push(at),
                _ => {}
            }
            let whole = track.as_ref().is_some_and(|t| !t.is_fragmented());
            if whole && ftyp.is_some() {
                break;
            }
            at += size;
        }
        let (Some(ftyp), Some((moov, moov_header)), Some(mut track)) = (ftyp, moov, track) else {
            return Err("M4A has no moov box".into());
        };
        if track.is_fragmented() {
            for at in fragments {
                let head = handle.read_range(at, mp4_index::BOX_HEADER_BYTES).await?;
                let Some(header) = mp4_index::box_header(&head) else {
                    break;
                };
                let size = header.size.unwrap_or(file_size - at);
                let bytes = handle.read_range(at, size).await?;
                let body = bytes.get(header.header_len as usize..).unwrap_or_default();
                if track.add_moof(body, at).is_none() {
                    log::warn!("M4A: damaged fragment at byte {at}; the rest is left out");
                    break;
                }
            }
        }
        if track.packets.is_empty() {
            return Err("M4A lists no audio".into());
        }
        Ok(Self {
            ftyp,
            moov,
            moov_header,
            track,
        })
    }

    /// The `moov` box with its header, for the tag readers in
    /// [`crate::audio::loader`], which look for that box in a file's bytes.
    pub fn moov_box(&self) -> &[u8] {
        &self.moov
    }

    fn moov_body(&self) -> &[u8] {
        &self.moov[self.moov_header..]
    }

    /// Bytes the whole file takes as 32-bit float samples. For HE-AAC, up to
    /// twice what our decoder gives.
    pub fn decoded_bytes(&self) -> u64 {
        let (channels, _) = self.sample_entry().unwrap_or((2, 0));
        self.track
            .packets
            .end()
            .saturating_mul(channels.max(1) as u64 * 4)
    }

    /// Channels and sample rate in the audio track's description.
    fn sample_entry(&self) -> Option<(u16, u32)> {
        crate::audio::loader::parse_m4a_audio_entry(&self.moov)
    }

    /// The file's chapters, at `sample_rate`. The titles of a chapter track
    /// are read from the file.
    pub async fn chapters(&self, handle: &FileHandle, sample_rate: u32) -> Vec<WavMarker> {
        let entries = mp4_index::chapter_entries(self.moov_body());
        let places: Vec<PacketBytes> = entries.iter().map(|c| c.title).collect();
        let track = match read_packets(handle, &places).await {
            Ok(titles) => entries
                .iter()
                .enumerate()
                .map(|(i, c)| (c.start_secs, mp4_index::chapter_title(titles.get(i))))
                .collect(),
            Err(e) => {
                log::warn!("M4A: could not read the chapter titles: {e}");
                entries
                    .iter()
                    .map(|c| (c.start_secs, String::new()))
                    .collect()
            }
        };
        crate::audio::loader::chapter_markers(self.moov_body(), track, sample_rate)
    }

    /// The decoder's settings. Symphonia reads them from the start of an
    /// M4A file, so it gets one with these boxes and no audio.
    fn codec_params(&self) -> Result<AudioCodecParameters, String> {
        let mut file = Vec::with_capacity(self.ftyp.len() + self.moov.len() + 8);
        file.extend_from_slice(&self.ftyp);
        file.extend_from_slice(&self.moov);
        file.extend_from_slice(&[0, 0, 0, 8]);
        file.extend_from_slice(b"mdat");
        let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(file)), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("m4a");
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| format!("M4A probe error: {e}"))?;
        let mut params = format
            .tracks()
            .iter()
            .find(|t| t.id == self.track.id)
            .and_then(|t| t.codec_params.as_ref())
            .and_then(|p| p.audio())
            .ok_or("M4A missing audio codec parameters")?
            .clone();
        // Some files leave these out where symphonia looks for them, and the
        // decoder does not start without them.
        let entry = self.sample_entry();
        if params.channels.is_none() {
            let channels = entry
                .map(|(c, _)| c)
                .filter(|c| (1..=8).contains(c))
                .ok_or("M4A missing channel info")?;
            params.channels = Some(Channels::Discrete(channels));
        }
        if params.sample_rate.is_none() {
            params.sample_rate = entry
                .map(|(_, rate)| rate)
                .filter(|&r| r > 0)
                .or(Some(self.track.timescale));
        }
        Ok(params)
    }
}

/// The bytes of some packets.
struct PacketData {
    data: Vec<u8>,
    /// Where each packet is in `data`.
    places: Vec<std::ops::Range<usize>>,
}

impl PacketData {
    fn get(&self, i: usize) -> &[u8] {
        self.places
            .get(i)
            .and_then(|p| self.data.get(p.clone()))
            .unwrap_or_default()
    }
}

/// Read `packets` from the file, those near each other in one read.
async fn read_packets(handle: &FileHandle, packets: &[PacketBytes]) -> Result<PacketData, String> {
    let mut data = Vec::new();
    let mut places = Vec::with_capacity(packets.len());
    let mut i = 0;
    while i < packets.len() {
        let start = packets[i].offset;
        let mut end = start.saturating_add(packets[i].len as u64);
        let mut next = i + 1;
        while let Some(p) = packets.get(next) {
            if p.offset < start || p.offset > end.saturating_add(READ_GAP) {
                break;
            }
            end = end.max(p.offset.saturating_add(p.len as u64));
            next += 1;
        }
        let bytes = handle.read_range(start, end - start).await?;
        let base = data.len();
        for p in &packets[i..next] {
            // Empty for a packet past the end of a file that is cut short.
            let from = ((p.offset - start) as usize).min(bytes.len());
            let to = from.saturating_add(p.len as usize).min(bytes.len());
            places.push(base + from..base + to);
        }
        if base == 0 {
            data = bytes;
        } else {
            data.extend_from_slice(&bytes);
        }
        i = next;
    }
    Ok(PacketData { data, places })
}

/// The packets of one M4A file's audio, with a decoder.
pub struct M4aStream {
    handle: FileHandle,
    packets: PacketTable,
    timescale: u32,
    decoder: RefCell<Box<dyn AudioDecoder>>,
    track_id: u32,
    sample_rate: u32,
    channels: usize,
    total_frames: u64,
}

impl std::fmt::Debug for M4aStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("M4aStream")
            .field("packets", &self.packets.len())
            .field("total_frames", &self.total_frames)
            .finish()
    }
}

/// A streamed M4A file that was just opened.
pub struct OpenedM4a {
    pub source: StreamingM4aSource,
    /// See [`crate::types::FileMetadata`].
    pub bits_per_sample: u16,
    /// The file is HE-AAC at this rate, and our decoder gives half of it:
    /// the upper half of the frequencies is missing.
    pub he_aac_rate: Option<u32>,
}

/// Make the source of the file behind `handle`, and decode its first 30 s.
pub async fn open_m4a(handle: &FileHandle, index: &M4aIndex) -> Result<OpenedM4a, String> {
    let params = index.codec_params()?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| format!("M4A decoder error: {e}"))?;

    // The rate and channels that the decoder gives. The file's description
    // can have others: files of 22.05 kHz with 44.1 kHz in it are common, and
    // for HE-AAC it has the rate that our decoder gives half of.
    let packets = &index.track.packets;
    let tried = packets.bytes_of(0..PACKETS_TRIED);
    let data = read_packets(handle, &tried).await?;
    let mut found = None;
    let mut last_error = None;
    for i in 0..tried.len() {
        let packet = PacketRef::new(index.track.id, Timestamp::ZERO, Duration::ZERO, data.get(i));
        match decoder.decode_ref(&packet) {
            Ok(decoded) => {
                let spec = decoded.spec();
                if spec.rate() > 0 && spec.channels().count() > 0 {
                    found = Some((
                        spec.rate(),
                        spec.channels().count(),
                        ChannelLayout::symphonia(spec.channels()),
                    ));
                    break;
                }
            }
            Err(e) => last_error = Some(e),
        }
    }
    let (sample_rate, channels, layout) = found.ok_or_else(|| match last_error {
        Some(e) => format!("No M4A audio could be decoded: {e}"),
        None => "No M4A audio could be decoded".to_string(),
    })?;

    let timescale = index.track.timescale;
    let total_frames = to_frames(packets.end(), timescale, sample_rate);
    if total_frames == 0 {
        return Err("M4A lists no audio".into());
    }
    log::info!(
        "Streaming M4A: {} packets, {:.1} MB of index, {total_frames} frames, {channels} ch, {sample_rate} Hz",
        packets.len(),
        packets.memory_bytes() as f64 / 1e6,
    );
    let stream = M4aStream {
        handle: handle.clone(),
        packets: packets.clone(),
        timescale,
        decoder: RefCell::new(decoder),
        track_id: index.track.id,
        sample_rate,
        channels,
        total_frames,
    };
    let source = ChunkedSource::open(
        stream,
        "M4A",
        sample_rate,
        channels as u32,
        layout,
        total_frames,
    )
    .await?;
    Ok(OpenedM4a {
        source,
        bits_per_sample: crate::audio::loader::symphonia_pcm_bits(&params),
        he_aac_rate: (timescale == sample_rate * 2).then_some(timescale),
    })
}

/// A time of the track in frames.
fn to_frames(time: u64, timescale: u32, sample_rate: u32) -> u64 {
    if timescale == sample_rate {
        return time;
    }
    (time as u128 * sample_rate as u128 / timescale.max(1) as u128) as u64
}

impl M4aStream {
    fn frame_of(&self, packet: usize) -> u64 {
        to_frames(
            self.packets.start_of(packet),
            self.timescale,
            self.sample_rate,
        )
    }

    /// The last packet that starts at or before `frame`.
    fn packet_at(&self, frame: u64) -> usize {
        let mut i = self
            .packets
            .packet_at(to_frames(frame, self.sample_rate, self.timescale));
        // The time is rounded down, so the next packet can start here too.
        while i + 1 < self.packets.len() && self.frame_of(i + 1) <= frame {
            i += 1;
        }
        i
    }

    /// Decode the packets from `from` on, whose bytes are `data`, and copy
    /// frames `[start, end)` out of them.
    fn decode(
        &self,
        from: usize,
        data: &PacketData,
        start: u64,
        end: u64,
    ) -> Result<Vec<f32>, String> {
        let ch = self.channels;
        let mut out = vec![0.0f32; (end - start) as usize * ch];
        let mut scratch: Vec<f32> = Vec::new();
        let mut skipped = 0usize;
        let mut first_error = None;
        let mut decoder = self.decoder.borrow_mut();
        decoder.reset();
        for (n, i) in (from..from + data.places.len()).enumerate() {
            let packet =
                PacketRef::new(self.track_id, Timestamp::ZERO, Duration::ZERO, data.get(n));
            let error = match decoder.decode_ref(&packet) {
                Ok(decoded) if decoded.spec().channels().count() == ch => {
                    decoded.copy_to_vec_interleaved(&mut scratch);
                    let pos = self.frame_of(i);
                    let lo = pos.max(start);
                    let hi = (pos + (scratch.len() / ch) as u64).min(end);
                    if lo < hi {
                        let src = (lo - pos) as usize * ch;
                        let dst = (lo - start) as usize * ch;
                        let n = (hi - lo) as usize * ch;
                        out[dst..dst + n].copy_from_slice(&scratch[src..src + n]);
                    }
                    continue;
                }
                Ok(decoded) => format!("it has {} channels", decoded.spec().channels().count()),
                Err(e @ (SymphoniaError::DecodeError(_) | SymphoniaError::IoError(_))) => {
                    e.to_string()
                }
                Err(e) => return Err(format!("M4A decode error: {e}")),
            };
            skipped += 1;
            first_error.get_or_insert((i, error));
        }
        if let Some((i, e)) = first_error {
            log::warn!(
                "M4A: {skipped} packets between frames {start} and {end} could not be decoded and \
                 are silent (first: packet {i}, {e})"
            );
        }
        Ok(out)
    }
}

impl ChunkDecoder for M4aStream {
    async fn decode_span(&self, start: u64, end: u64) -> Result<Vec<f32>, String> {
        if end <= start {
            return Ok(Vec::new());
        }
        let from = self.packet_at(start).saturating_sub(WARMUP_PACKETS);
        let to = self.packet_at(end - 1) + 1;
        let data = read_packets(&self.handle, &self.packets.bytes_of(from..to)).await?;
        // No await from here on: the decoder is shared.
        self.decode(from, &data, start, end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::source::AudioSource;
    use crate::audio::streaming_chunks::block_on;
    use crate::audio::streaming_chunks::test_support::{
        check_every_order, files_from_env, Reference,
    };
    use crate::audio::streaming_packets::test_files;
    use std::sync::Arc;

    fn open(bytes: &[u8]) -> (M4aIndex, OpenedM4a, FileHandle) {
        let handle = FileHandle::Bytes(Arc::new(bytes.to_vec()));
        let index = block_on(M4aIndex::read(&handle, bytes.len() as u64)).expect("index");
        let opened = block_on(open_m4a(&handle, &index)).expect("open");
        (index, opened, handle)
    }

    /// The streamed file reads as the full decode does, which has each
    /// packet's frames one after the other. The last packet can be shorter by
    /// the packet list, so the reference is cut to the streamed length.
    fn check(bytes: &[u8], rate: u32, channels: u32) -> OpenedM4a {
        let mut reference = Reference::full_decode(bytes);
        let (_, opened, _) = open(bytes);
        let src = &opened.source;
        assert_eq!((src.sample_rate(), src.channel_count()), (rate, channels));
        let total = src.total_samples();
        let extra = reference.frames().checked_sub(total).expect("not longer");
        assert!(extra < 4096, "{extra} frames missing");
        reference
            .interleaved
            .truncate(total as usize * channels as usize);
        check_every_order(src, &reference, 1e-6);
        opened
    }

    /// AAC without noise substitution, whose noise differs with where the
    /// decoder starts.
    const AAC: [&str; 6] = ["-c:a", "aac", "-aac_pns", "0", "-b:a", "96k"];

    #[test]
    fn aac_stereo() {
        let Some(bytes) = test_files::make("aac.m4a", 75.0, 44_100, 2, &AAC) else {
            return;
        };
        let opened = check(&bytes, 44_100, 2);
        assert_eq!(opened.he_aac_rate, None);
    }

    #[test]
    fn aac_with_the_index_first() {
        let args = [&AAC[..], &["-movflags", "+faststart"]].concat();
        let Some(bytes) = test_files::make("aac-fast.m4a", 70.0, 48_000, 1, &args) else {
            return;
        };
        check(&bytes, 48_000, 1);
    }

    #[test]
    fn aac_in_fragments() {
        let args = [
            &AAC[..],
            &[
                "-movflags",
                "frag_keyframe+empty_moov",
                "-frag_duration",
                "2000000",
            ],
        ]
        .concat();
        let Some(bytes) = test_files::make("aac-frag.m4a", 70.0, 48_000, 2, &args) else {
            return;
        };
        check(&bytes, 48_000, 2);
    }

    #[test]
    fn alac() {
        let Some(bytes) = test_files::make("alac.m4a", 70.0, 44_100, 2, &["-c:a", "alac"]) else {
            return;
        };
        let opened = check(&bytes, 44_100, 2);
        assert!(opened.bits_per_sample >= 16);
    }

    /// Audible books of 22.05 kHz have 44.1 kHz in the track's description.
    /// Until 0.5.616 they were not streamed: the app tried to decode the
    /// whole book into memory.
    #[test]
    fn a_wrong_rate_in_the_description() {
        let Some(mut bytes) = test_files::make("aac-22k.m4a", 70.0, 22_050, 2, &AAC) else {
            return;
        };
        let at = bytes
            .windows(4)
            .rposition(|w| w == b"mp4a")
            .expect("mp4a entry");
        // Type (4), then 24 bytes of the entry before the rate.
        let rate = at + 4 + 24;
        assert_eq!(bytes[rate..rate + 2], 22_050u16.to_be_bytes());
        bytes[rate..rate + 2].copy_from_slice(&44_100u16.to_be_bytes());
        let opened = check(&bytes, 22_050, 2);
        assert_eq!(opened.he_aac_rate, None);
    }

    #[test]
    fn chapters_of_a_chapter_track_and_of_a_nero_list() {
        let dir = std::env::temp_dir().join(format!("oversample-chapters-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("chapters.txt");
        std::fs::write(
            &list,
            ";FFMETADATA1\n\
             [CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=20500\ntitle=Opening Credits\n\
             [CHAPTER]\nTIMEBASE=1/1000\nSTART=20500\nEND=70000\ntitle=Café 2\n",
        )
        .unwrap();
        let list = list.to_str().unwrap();
        for (name, flags) in [("both.m4b", "+faststart"), ("track.m4b", "+disable_chpl")] {
            let args = [
                &["-i", list, "-map_metadata", "1", "-map_chapters", "1"][..],
                &AAC,
                &["-f", "ipod", "-movflags", flags],
            ]
            .concat();
            let Some(bytes) = test_files::make(name, 70.0, 44_100, 1, &args) else {
                return;
            };
            assert_eq!(
                bytes.windows(4).any(|w| w == b"chpl"),
                name == "both.m4b",
                "{name}"
            );
            let (index, opened, handle) = open(&bytes);
            let rate = opened.source.sample_rate();
            let found = block_on(index.chapters(&handle, rate));
            let got: Vec<(u64, Option<&str>)> = found
                .iter()
                .map(|m| (m.position, m.label.as_deref()))
                .collect();
            let second = (20.5 * rate as f64) as u64;
            assert_eq!(
                got,
                [(0, Some("Opening Credits")), (second, Some("Café 2"))],
                "{name}"
            );
            // The same from a file in memory.
            let whole = crate::audio::loader::parse_m4a_chapters(&bytes, rate);
            assert_eq!(whole.len(), 2, "{name}");
            assert_eq!(whole[1].label, found[1].label);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Any M4A files: `STREAM_TEST_FILES` lists files or folders, separated
    /// by `:`. Opens each one and decodes it from start to end. Run with
    /// `cargo test --release -p oversample --lib streaming_m4a::tests::
    /// files_from_env -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn files_from_env_open_and_decode() {
        for path in [files_from_env("m4b"), files_from_env("m4a")].concat() {
            let bytes = Arc::new(std::fs::read(&path).expect("read"));
            let handle = FileHandle::Bytes(bytes.clone());
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let started = std::time::Instant::now();
            let opened = block_on(async {
                let index = M4aIndex::read(&handle, bytes.len() as u64).await?;
                let opened = open_m4a(&handle, &index).await?;
                let chapters = index.chapters(&handle, opened.source.sample_rate()).await;
                Ok::<_, String>((opened, chapters))
            });
            let (opened, chapters) = match opened {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("FAILED {name}: {e}");
                    continue;
                }
            };
            let src = &opened.source;
            let secs = src.total_samples() as f64 / src.sample_rate() as f64;
            eprintln!(
                "{name}: {} Hz, {} ch, {:.0} s, {} chapters, opened in {:.2} s",
                src.sample_rate(),
                src.channel_count(),
                secs,
                chapters.len(),
                started.elapsed().as_secs_f64()
            );
            if std::env::var("STREAM_TEST_DECODE").is_ok() {
                let started = std::time::Instant::now();
                let d = src.decoder();
                let step = super::super::streaming_source::CHUNK_FRAMES as u64;
                let mut peak = 0.0f32;
                for at in (0..src.total_samples()).step_by(step as usize) {
                    let end = (at + step).min(src.total_samples());
                    let s = block_on(d.decode_span(at, end)).expect("decode");
                    peak = s.iter().fold(peak, |p, v| p.max(v.abs()));
                }
                eprintln!(
                    "  decoded in {:.1} s, peak {peak}",
                    started.elapsed().as_secs_f64()
                );
            }
        }
    }
}
