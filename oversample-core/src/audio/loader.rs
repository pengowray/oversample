use crate::audio::channel_layout::{flac_channel_mask_tag, ChannelLayout};
use crate::audio::mp4_index;
use crate::audio::guano::{self, parse_guano, GuanoMetadata};
use crate::audio::source::decoded_source;
use crate::types::{AudioData, AudioFormat, FileMetadata, WavMarker};
use std::io::Cursor;

pub use super::wav::{parse_wav_header, parse_wav_header_with_file_size, WavHeader};

/// Parsed FLAC header — enough info to stream without loading all samples.
#[derive(Clone, Debug)]
pub struct FlacHeader {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub total_frames: u64,       // total per-channel sample frames
    pub first_frame_offset: u64, // byte offset where audio frames begin (after all metadata blocks)
    pub max_frame_size: u32,     // from STREAMINFO, 0 if unknown
}

/// Parse FLAC header from the given bytes (typically first 64KB of file).
/// Returns format metadata and the byte offset where audio frames begin.
pub fn parse_flac_header(header_bytes: &[u8]) -> Result<FlacHeader, String> {
    if header_bytes.len() < 42 {
        return Err("File too small for FLAC header".into());
    }
    if &header_bytes[0..4] != b"fLaC" {
        return Err("Not a FLAC file".into());
    }

    // First metadata block must be STREAMINFO
    let block_header = header_bytes[4];
    let is_last = (block_header & 0x80) != 0;
    let block_type = block_header & 0x7F;
    if block_type != 0 {
        return Err("First FLAC metadata block is not STREAMINFO".into());
    }
    let block_len = ((header_bytes[5] as u32) << 16)
        | ((header_bytes[6] as u32) << 8)
        | (header_bytes[7] as u32);
    if block_len < 34 || header_bytes.len() < 8 + block_len as usize {
        return Err("STREAMINFO block too small or truncated".into());
    }

    let si = &header_bytes[8..8 + 34]; // STREAMINFO is exactly 34 bytes

    // min/max block size: si[0..2], si[2..4]
    // min/max frame size: si[4..7], si[7..10]
    let max_frame_size = ((si[7] as u32) << 16) | ((si[8] as u32) << 8) | (si[9] as u32);

    // Bytes 10-17 contain packed fields:
    // sample_rate: 20 bits, channels-1: 3 bits, bps-1: 5 bits, total_samples: 36 bits
    let sr = ((si[10] as u32) << 12) | ((si[11] as u32) << 4) | ((si[12] as u32) >> 4);
    let ch = ((si[12] >> 1) & 0x07) + 1;
    let bps = (((si[12] & 0x01) as u16) << 4) | ((si[13] >> 4) as u16);
    let bps = bps + 1;
    let total_samples = ((si[13] as u64 & 0x0F) << 32)
        | ((si[14] as u64) << 24)
        | ((si[15] as u64) << 16)
        | ((si[16] as u64) << 8)
        | (si[17] as u64);

    if sr == 0 {
        return Err("FLAC: sample rate is 0".into());
    }

    // Walk metadata blocks to find first_frame_offset
    let mut pos = 4u64; // after "fLaC"
    let mut last = is_last;
    while !last {
        let p = pos as usize;
        if p + 4 > header_bytes.len() {
            break;
        }
        let hdr = header_bytes[p];
        last = (hdr & 0x80) != 0;
        let len = ((header_bytes[p + 1] as u32) << 16)
            | ((header_bytes[p + 2] as u32) << 8)
            | (header_bytes[p + 3] as u32);
        pos += 4 + len as u64;
    }

    Ok(FlacHeader {
        sample_rate: sr,
        channels: ch as u16,
        bits_per_sample: bps,
        total_frames: total_samples,
        first_frame_offset: pos,
        max_frame_size,
    })
}

/// Parsed MP3 header — enough info to decide whether streaming is needed.
#[derive(Clone, Debug)]
pub struct Mp3Header {
    pub sample_rate: u32,
    pub channels: u16,
    pub estimated_total_frames: u64, // from Xing/LAME header or bitrate estimate
    pub data_offset: u64,            // byte offset where audio frames begin (after ID3v2 tags)
}

/// Parse MP3 metadata from the given bytes (typically first 64KB of file).
/// Uses symphonia to probe the format and extract codec parameters.
/// `file_size` is needed to estimate duration when no Xing/LAME header is present.
pub fn parse_mp3_header(header_bytes: &[u8], file_size: u64) -> Result<Mp3Header, String> {
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let cursor = Cursor::new(header_bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());

    let mut hint = Hint::new();
    hint.with_extension("mp3");

    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("MP3 probe error: {e}"))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or("No audio track found in MP3")?;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or("MP3 missing audio codec parameters")?;

    let sample_rate = audio_params.sample_rate.ok_or("MP3 missing sample rate")?;
    let channels = audio_params
        .channels
        .as_ref()
        .ok_or("MP3 missing channel info")?
        .count() as u16;

    // Try to get exact frame count from the track header (Xing/LAME). In 0.6 this
    // moved out of codec_params and onto the Track itself.
    let estimated_total_frames = if let Some(n_frames) = track.num_frames {
        n_frames
    } else {
        // Estimate from file size and bitrate.
        // Typical MP3: bitrate = file_size * 8 / duration, so duration = file_size * 8 / bitrate.
        // Default to 128 kbps if we can't determine bitrate.
        let bitrate = audio_params.bits_per_coded_sample.unwrap_or(0) as u64;
        let bitrate = if bitrate > 0 { bitrate * 1000 } else { 128_000 };
        // frames = duration * sample_rate = (file_size * 8 / bitrate) * sample_rate
        file_size * 8 * sample_rate as u64 / bitrate
    };

    // Detect ID3v2 tag to determine audio data offset
    let data_offset = if header_bytes.len() >= 10 && &header_bytes[0..3] == b"ID3" {
        // ID3v2 size is stored as a 28-bit synchsafe integer in bytes 6-9
        let size = ((header_bytes[6] as u64 & 0x7F) << 21)
            | ((header_bytes[7] as u64 & 0x7F) << 14)
            | ((header_bytes[8] as u64 & 0x7F) << 7)
            | (header_bytes[9] as u64 & 0x7F);
        10 + size // 10-byte ID3v2 header + tag body
    } else {
        0
    };

    Ok(Mp3Header {
        sample_rate,
        channels,
        estimated_total_frames,
        data_offset,
    })
}

/// Load audio from raw file bytes. Detects WAV, W4V, FLAC, OGG, or MP3 by header magic bytes.
/// Extract WAV markers from raw file bytes (for non-streaming loads).
/// Returns an empty Vec for non-WAV files or files without cue markers.
pub fn parse_wav_markers(bytes: &[u8]) -> Vec<WavMarker> {
    if bytes.len() < 12 {
        return Vec::new();
    }
    match &bytes[0..4] {
        b"RIFF" | b"RF64" => {}
        _ => return Vec::new(),
    }
    parse_wav_header_with_file_size(bytes, None)
        .map(|h| h.wav_markers)
        .unwrap_or_default()
}

pub fn load_audio(bytes: &[u8]) -> Result<AudioData, String> {
    if bytes.len() < 4 {
        return Err("File too small".into());
    }

    // Anabat zero-crossing files lack a magic-byte prefix but have a
    // consistent header layout (file_type byte at offset 3, range
    // 129..=132). Check before the RIFF dispatch because the header
    // could accidentally start with the same characters.
    if super::zc::is_zc(bytes) {
        return load_zc(bytes);
    }

    match &bytes[0..4] {
        b"RIFF" | b"RF64" if is_w4v(bytes) => load_w4v(bytes),
        b"RIFF" | b"RF64" => load_wav(bytes),
        b"RIFX" => Err(super::wav::msg::RIFX.into()),
        b"fLaC" => load_flac(bytes),
        b"OggS" => load_ogg(bytes),
        _ if is_m4a(bytes) => load_m4a(bytes),
        _ if is_mp3(bytes) => load_mp3(bytes),
        _ => Err("Unknown file format (expected WAV, W4V, FLAC, OGG, MP3, M4A, or ZC)".into()),
    }
}

/// Load a `.zc` Anabat zero-crossing file as `AudioData` with the
/// parsed `ZcData` attached. A continuous waveform is also synthesised
/// from the dot frequencies so the spectrogram view and audio-playback
/// path work — the synthesised audio is phase-coherent with a 1 ms
/// raised-cosine fade at each ON-region boundary to avoid click
/// artefacts. The dot-plot view is the authoritative visualisation;
/// the synthesised audio is a reconstruction for context, not source data.
fn load_zc(bytes: &[u8]) -> Result<AudioData, String> {
    let zc = super::zc::parse_zc(bytes)?;
    let duration_secs = zc.duration_secs();
    // 384 kHz output covers the full ultrasonic range that ZC recorders
    // typically capture (up to ~192 kHz Nyquist). Higher rates aren't
    // useful — the dot frequencies don't exceed divratio*250 µs⁻¹.
    let sample_rate: u32 = 384_000;
    let channels: u32 = 1;
    let synth = super::zc::synthesise_waveform(&zc, sample_rate);
    let synth_samples = if synth.is_empty() {
        vec![0.0_f32]
    } else {
        synth
    };
    let (samples, source) = decoded_source(synth_samples, channels, sample_rate, None);
    let metadata = FileMetadata {
        file_size: bytes.len() as u64,
        format: AudioFormat::Zc,
        bits_per_sample: 16,
        is_float: false,
        guano: None,
        data_offset: None,
        data_size: None,
        zc_data: Some(std::sync::Arc::new(zc)),
        time_expansion: None,
        wav: None,
    };
    Ok(AudioData {
        samples,
        source,
        sample_rate,
        channels,
        duration_secs,
        metadata,
    })
}

pub fn is_mp3(bytes: &[u8]) -> bool {
    // ID3v2 tag header
    if bytes.len() >= 3 && &bytes[0..3] == b"ID3" {
        return true;
    }
    // MPEG sync word: 0xFF followed by 0xE0–0xFF
    if bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0 {
        return true;
    }
    false
}

/// Return the total size of the ID3v2 tag (header + body) in bytes, or 0 if none.
/// Only needs the first 10 bytes of the file.
pub fn id3v2_tag_size(bytes: &[u8]) -> u64 {
    if bytes.len() >= 10 && &bytes[0..3] == b"ID3" {
        // ID3v2 size is a 28-bit synchsafe integer in bytes 6-9
        let size = ((bytes[6] as u64 & 0x7F) << 21)
            | ((bytes[7] as u64 & 0x7F) << 14)
            | ((bytes[8] as u64 & 0x7F) << 7)
            | (bytes[9] as u64 & 0x7F);
        10 + size // 10-byte ID3v2 header + tag body
    } else {
        0
    }
}

pub fn is_ogg(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && &bytes[0..4] == b"OggS"
}

/// Detect MPEG-4 / M4A / M4B / MP4 container (ISO BMFF).
/// Looks for the `ftyp` box at byte offset 4.
pub fn is_m4a(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[4..8] == b"ftyp"
}

/// Wildlife Acoustics W4V format tag (0x5741 = "AW" in ASCII).
const W4V_FORMAT_TAG: u16 = 0x5741;
/// Samples per W4V compressed block.
const W4V_BLOCK_SAMPLES: usize = 512;
/// Size of the per-block header (predictor i16 + scale u8 + 5 reserved bytes).
const W4V_BLOCK_HEADER: usize = 8;

/// Check if RIFF/WAVE bytes use the W4V (Wildlife Acoustics) format tag.
pub fn is_w4v(bytes: &[u8]) -> bool {
    if bytes.len() < 12 || &bytes[8..12] != b"WAVE" {
        return false;
    }
    super::wav::riff_chunks(bytes, 12)
        .find(|c| c.id == b"fmt ")
        .is_some_and(|c| {
            c.body.len() >= 2 && u16::from_le_bytes([c.body[0], c.body[1]]) == W4V_FORMAT_TAG
        })
}

/// Parsed W4V header.
#[derive(Clone, Debug)]
pub struct W4vHeader {
    pub sample_rate: u32,
    pub channels: u16,
    pub block_align: u16,
    pub bits_per_coded_sample: u8,
    pub data_offset: u64,
    pub data_size: u64,
    pub total_frames: u64,
    pub guano: Option<GuanoMetadata>,
    /// Wildlife Acoustics metadata from a `wamd` chunk.
    pub wamd: Option<crate::types::RecorderBlock>,
}

/// Parse W4V (Wildlife Acoustics compressed WAV) header.
pub fn parse_w4v_header(bytes: &[u8]) -> Result<W4vHeader, String> {
    if bytes.len() < 12 || &bytes[8..12] != b"WAVE" {
        return Err("Not a RIFF/WAVE file".into());
    }

    let mut fmt_info: Option<(u32, u16, u16)> = None; // (sample_rate, channels, block_align)
    let mut data_offset: Option<u64> = None;
    let mut data_size: Option<u64> = None;
    let mut fact_samples: Option<u64> = None;
    let mut guano: Option<GuanoMetadata> = None;
    let mut wamd = None;

    for chunk in super::wav::riff_chunks(bytes, 12) {
        let body = chunk.body;
        match chunk.id {
            b"fmt " => {
                if chunk.size < 14 || !chunk.complete() {
                    return Err("fmt chunk too small or truncated".into());
                }
                let format_tag = u16::from_le_bytes([body[0], body[1]]);
                if format_tag != W4V_FORMAT_TAG {
                    return Err(format!("Not a W4V file (format tag 0x{:04X})", format_tag));
                }
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let block_align = u16::from_le_bytes([body[12], body[13]]);
                fmt_info = Some((sample_rate, channels, block_align));
            }
            b"fact" if body.len() >= 4 => {
                fact_samples =
                    Some(u32::from_le_bytes([body[0], body[1], body[2], body[3]]) as u64);
            }
            b"data" if data_offset.is_none() => {
                data_offset = Some(chunk.body_offset);
                data_size = Some(chunk.size);
            }
            b"guan" if chunk.complete() => guano = guano::parse_guano_chunk(body),
            b"wamd" if chunk.complete() => wamd = super::wamd::parse_wamd_chunk(body),
            _ => {}
        }
    }

    let (sample_rate, channels, block_align) =
        fmt_info.ok_or("No fmt chunk found in W4V header")?;
    let data_offset = data_offset.ok_or("No data chunk found in W4V header")?;
    let data_size = data_size.ok_or("No data chunk found in W4V header")?;

    if block_align as usize <= W4V_BLOCK_HEADER {
        return Err("W4V block_align too small".into());
    }
    let data_bytes_per_block = block_align as usize - W4V_BLOCK_HEADER;
    let bits_per_coded_sample = (data_bytes_per_block * 8 / W4V_BLOCK_SAMPLES) as u8;
    if bits_per_coded_sample < 2 || bits_per_coded_sample > 16 {
        return Err(format!(
            "W4V: unexpected bits per coded sample: {}",
            bits_per_coded_sample
        ));
    }

    let total_frames = if let Some(n) = fact_samples {
        n
    } else {
        let num_blocks = data_size / block_align as u64;
        num_blocks * W4V_BLOCK_SAMPLES as u64
    };

    Ok(W4vHeader {
        sample_rate,
        channels,
        block_align,
        bits_per_coded_sample,
        data_offset,
        data_size,
        total_frames,
        guano,
        wamd,
    })
}

/// Decode W4V compressed audio blocks to f32 samples.
/// W4V uses block floating-point quantization: each block has a DC predictor
/// and a scale factor, with N-bit two's complement coded values.
/// Bit packing is MSB-first within each block's data section.
fn decode_w4v_blocks(bytes: &[u8], header: &W4vHeader) -> Vec<f32> {
    let block_align = header.block_align as usize;
    let bits = header.bits_per_coded_sample as usize;
    let num_blocks = header.data_size as usize / block_align;
    let data_start = header.data_offset as usize;
    let max_val = 32768.0f32;
    let sign_bit = 1usize << (bits - 1);
    let mask = (1usize << bits) - 1;

    let mut samples = Vec::with_capacity(num_blocks * W4V_BLOCK_SAMPLES);

    for bi in 0..num_blocks {
        let block_off = data_start + bi * block_align;
        if block_off + block_align > bytes.len() {
            break;
        }
        let block = &bytes[block_off..block_off + block_align];

        // 8-byte header: i16 predictor, u8 scale, 5 reserved bytes
        let predictor = i16::from_le_bytes([block[0], block[1]]) as i32;
        let scale = block[2] as i32;
        let data = &block[W4V_BLOCK_HEADER..];

        // Extract N-bit values, MSB-first packing
        let mut bit_pos = 0usize;
        for _ in 0..W4V_BLOCK_SAMPLES {
            let byte_idx = bit_pos / 8;
            let bit_off = bit_pos % 8;

            // Read enough bits from MSB-first packed data
            let raw = if byte_idx + 1 < data.len() {
                let two_bytes = ((data[byte_idx] as usize) << 8) | (data[byte_idx + 1] as usize);
                let shift = 16 - bits - bit_off;
                if shift < 16 {
                    (two_bytes >> shift) & mask
                } else if byte_idx + 2 < data.len() {
                    let three_bytes = (two_bytes << 8) | (data[byte_idx + 2] as usize);
                    (three_bytes >> (24 - bits - bit_off)) & mask
                } else {
                    0
                }
            } else if byte_idx < data.len() {
                let shift = 8usize.wrapping_sub(bits + bit_off);
                if shift < 8 {
                    (data[byte_idx] as usize >> shift) & mask
                } else {
                    0
                }
            } else {
                0
            };
            bit_pos += bits;

            // Two's complement: if sign bit set, value is negative
            let signed_val = if raw & sign_bit != 0 {
                raw as i32 - (1i32 << bits)
            } else {
                raw as i32
            };

            let sample_i16 = (predictor + signed_val * scale).clamp(-32768, 32767);
            samples.push(sample_i16 as f32 / max_val);
        }
    }

    samples
}

/// The position of the last OGG page in `tail`, the end of a file: for
/// Vorbis, the number of frames in the whole stream. `None` when `tail` holds
/// no page header with a position.
pub fn ogg_last_granule(tail: &[u8]) -> Option<u64> {
    // A page header is 27 bytes: "OggS", a version byte of 0, a flags byte,
    // then the position as a little-endian i64 (-1 when no packet ends on
    // the page).
    let last_start = tail.len().checked_sub(27)?;
    (0..=last_start).rev().find_map(|i| {
        if &tail[i..i + 4] != b"OggS" || tail[i + 4] != 0 {
            return None;
        }
        let granule = i64::from_le_bytes(tail[i + 6..i + 14].try_into().ok()?);
        (granule > 0).then_some(granule as u64)
    })
}

pub struct OggHeader {
    pub sample_rate: u32,
    pub channels: u16,
    pub estimated_total_frames: u64,
}

/// Parse OGG/Vorbis metadata from the given bytes (typically first 64KB of file).
/// Uses symphonia to probe the format and extract codec parameters.
/// `file_size` is needed to estimate duration when n_frames is unavailable.
pub fn parse_ogg_header(header_bytes: &[u8], file_size: u64) -> Result<OggHeader, String> {
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let cursor = Cursor::new(header_bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());

    let mut hint = Hint::new();
    hint.with_extension("ogg");

    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("OGG probe error: {e}"))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or("No audio track found in OGG")?;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or("OGG missing audio codec parameters")?;

    let sample_rate = audio_params.sample_rate.ok_or("OGG missing sample rate")?;
    let channels = audio_params
        .channels
        .as_ref()
        .ok_or("OGG missing channel info")?
        .count() as u16;

    let estimated_total_frames = if let Some(n_frames) = track.num_frames {
        n_frames
    } else {
        // Rough estimate: Vorbis typically ~128-192 kbps.
        // Use 160 kbps as default estimate.
        let bitrate = 160_000u64;
        file_size * 8 * sample_rate as u64 / bitrate
    };

    Ok(OggHeader {
        sample_rate,
        channels,
        estimated_total_frames,
    })
}

fn load_w4v(bytes: &[u8]) -> Result<AudioData, String> {
    let header = parse_w4v_header(bytes)?;
    let all_samples = decode_w4v_blocks(bytes, &header);
    let channels = header.channels as u32;
    let sample_rate = header.sample_rate;

    let (samples, source) = decoded_source(all_samples, channels, sample_rate, None);
    let duration_secs = samples.len() as f64 / sample_rate as f64;

    Ok(AudioData {
        samples,
        source,
        sample_rate,
        channels,
        duration_secs,
        metadata: FileMetadata {
            file_size: bytes.len() as u64,
            format: AudioFormat::W4v,
            bits_per_sample: 16, // original uncompressed depth
            is_float: false,
            guano: header.guano,
            data_offset: Some(header.data_offset),
            data_size: Some(header.data_size),
            zc_data: None,
            time_expansion: None,
            wav: header.wamd.map(|wamd| crate::types::WavDetails {
                wamd: Some(wamd),
                ..Default::default()
            }),
        },
    })
}

fn load_wav(bytes: &[u8]) -> Result<AudioData, String> {
    let header = parse_wav_header(bytes)?;
    let all_samples = super::wav::decode_segments(bytes, &header);
    let guano = header.guano.clone().or_else(|| parse_guano(bytes));
    let channels = header.channels as u32;
    let sample_rate = header.sample_rate;

    let layout = ChannelLayout::wav(&header);
    let (samples, source) = decoded_source(all_samples, channels, sample_rate, layout);
    let duration_secs = samples.len() as f64 / sample_rate as f64;

    Ok(AudioData {
        samples,
        source,
        sample_rate,
        channels,
        duration_secs,
        metadata: FileMetadata {
            file_size: bytes.len() as u64,
            format: AudioFormat::Wav,
            bits_per_sample: header.bits_per_sample,
            is_float: header.is_float,
            guano,
            data_offset: Some(header.data_offset),
            data_size: Some(header.data_size),
            zc_data: None,
            time_expansion: None,
            wav: Some(header.details),
        },
    })
}

fn load_flac(bytes: &[u8]) -> Result<AudioData, String> {
    // Parse header for data_offset before using claxon
    let (flac_data_offset, flac_data_size) = parse_flac_header(bytes)
        .map(|h| {
            (
                Some(h.first_frame_offset),
                Some((bytes.len() as u64).saturating_sub(h.first_frame_offset)),
            )
        })
        .unwrap_or((None, None));

    let cursor = Cursor::new(bytes);
    let mut reader = claxon::FlacReader::new(cursor).map_err(|e| format!("FLAC error: {e}"))?;
    let info = reader.streaminfo();
    let sample_rate = info.sample_rate;
    let channels = info.channels;
    let bits = info.bits_per_sample;
    let max_val = (1u32 << (bits - 1)) as f32;

    let all_samples: Vec<f32> = reader
        .samples()
        .map(|s| s.map(|v| v as f32 / max_val))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("FLAC sample error: {e}"))?;

    let layout = ChannelLayout::flac(channels, flac_channel_mask_tag(bytes));
    let (samples, source) = decoded_source(all_samples, channels, sample_rate, layout);
    let duration_secs = samples.len() as f64 / sample_rate as f64;

    Ok(AudioData {
        samples,
        source,
        sample_rate,
        channels,
        duration_secs,
        metadata: FileMetadata {
            file_size: bytes.len() as u64,
            format: AudioFormat::Flac,
            bits_per_sample: bits as u16,
            is_float: false,
            guano: None,
            data_offset: flac_data_offset,
            data_size: flac_data_size,
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    })
}

/// Size of the trailing MP3 metadata (ID3v1 + Lyrics3v2 + APEv2) at the end of `bytes`.
/// Used so `data_size = file_size - data_offset - trailer` covers only audio frames.
pub fn mp3_trailer_size(bytes: &[u8]) -> u64 {
    let mut end = bytes.len();
    if end >= 128 && &bytes[end - 128..end - 125] == b"TAG" {
        end -= 128;
    }
    if end >= 15 && &bytes[end - 9..end] == b"LYRICS200" {
        if let Ok(s) = std::str::from_utf8(&bytes[end - 15..end - 9]) {
            if let Ok(sz) = s.parse::<usize>() {
                end = end.saturating_sub(sz + 15);
            }
        }
    }
    if end >= 32 && &bytes[end - 32..end - 24] == b"APETAGEX" {
        let tag_size = u32::from_le_bytes([
            bytes[end - 20],
            bytes[end - 19],
            bytes[end - 18],
            bytes[end - 17],
        ]) as usize;
        let flags = u32::from_le_bytes([
            bytes[end - 12],
            bytes[end - 11],
            bytes[end - 10],
            bytes[end - 9],
        ]);
        let has_header = (flags & 0x8000_0000) != 0;
        let total = if has_header { tag_size + 32 } else { tag_size };
        end = end.saturating_sub(total);
    }
    (bytes.len() - end) as u64
}

/// Return the byte range `(offset, size)` covered by complete Ogg pages.
/// Returns `(None, None)` if the file doesn't start with a valid Ogg page.
pub fn ogg_page_region(bytes: &[u8]) -> (Option<u64>, Option<u64>) {
    if bytes.len() < 27 || &bytes[0..4] != b"OggS" {
        return (None, None);
    }
    let mut pos = 0usize;
    let mut last_end = 0usize;
    while pos + 27 <= bytes.len() && &bytes[pos..pos + 4] == b"OggS" {
        let n_segs = bytes[pos + 26] as usize;
        let table_end = pos + 27 + n_segs;
        if table_end > bytes.len() {
            break;
        }
        let segs_sum: usize = bytes[pos + 27..table_end].iter().map(|&b| b as usize).sum();
        let page_end = table_end + segs_sum;
        if page_end > bytes.len() {
            break;
        }
        last_end = page_end;
        pos = page_end;
    }
    if last_end == 0 {
        (None, None)
    } else {
        (Some(0), Some(last_end as u64))
    }
}

fn load_ogg(bytes: &[u8]) -> Result<AudioData, String> {
    use lewton::inside_ogg::OggStreamReader;

    let cursor = Cursor::new(bytes);
    let mut reader = match OggStreamReader::new(cursor) {
        Ok(reader) => reader,
        // lewton reads only a file whose first stream is Vorbis. A video
        // file (.ogv) starts with its Theora stream, so its Vorbis track is
        // read with symphonia, which skips the streams it has no decoder for.
        Err(e) => {
            // A video with no sound track gets symphonia's "No audio track
            // found"; any other failure keeps lewton's reason.
            return load_ogg_multiplexed(bytes).map_err(|sym| {
                if sym.starts_with("No audio track") {
                    sym
                } else {
                    format!("OGG error: {e}")
                }
            });
        }
    };

    let sample_rate = reader.ident_hdr.audio_sample_rate;
    let channels = reader.ident_hdr.audio_channels as u32;

    // Float output, as the streaming OGG path gives: lewton's i16 output
    // rounds every sample and clips the peaks Vorbis decodes past full scale.
    let mut all_samples: Vec<f32> = Vec::new();
    loop {
        match reader.read_dec_packet_generic::<lewton::samples::InterleavedSamples<f32>>() {
            Ok(Some(packet)) => {
                all_samples.extend_from_slice(&packet.samples);
            }
            Ok(None) => break,
            Err(e) => return Err(format!("OGG decode error: {e}")),
        }
    }

    let (samples, source) = decoded_source(
        all_samples,
        channels,
        sample_rate,
        ChannelLayout::vorbis(channels),
    );
    let duration_secs = samples.len() as f64 / sample_rate as f64;

    Ok(AudioData {
        samples,
        source,
        sample_rate,
        channels,
        duration_secs,
        metadata: FileMetadata {
            file_size: bytes.len() as u64,
            format: AudioFormat::Ogg,
            // lewton decodes only Vorbis, which is lossy: there is no PCM
            // depth stored in the file.
            bits_per_sample: FileMetadata::LOSSY_BITS,
            is_float: false,
            guano: None,
            data_offset: ogg_page_region(bytes).0,
            data_size: ogg_page_region(bytes).1,
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    })
}

/// The first audio track of an Ogg file that holds other streams too, such as
/// the Vorbis track of an .ogv video.
fn load_ogg_multiplexed(bytes: &[u8]) -> Result<AudioData, String> {
    let (all_samples, channels, sample_rate, layout) = symphonia_decode_all(bytes, "OGG")?;
    let (samples, source) = decoded_source(all_samples, channels, sample_rate, layout);
    let duration_secs = samples.len() as f64 / sample_rate as f64;
    let (data_offset, data_size) = ogg_page_region(bytes);
    Ok(AudioData {
        samples,
        source,
        sample_rate,
        channels,
        duration_secs,
        metadata: FileMetadata {
            file_size: bytes.len() as u64,
            format: AudioFormat::Ogg,
            bits_per_sample: FileMetadata::LOSSY_BITS,
            is_float: false,
            guano: None,
            data_offset,
            data_size,
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    })
}

/// The source symphonia reads a whole file from.
///
/// An MP3 file is given as a stream that cannot seek. Given a seekable source,
/// symphonia 0.6 estimates the length of an MP3 that has no Xing or VBRI
/// header from its first frame's bit rate, and drops every sample after that
/// estimate: a variable-bit-rate file loses its end (a 70 s test file read
/// as 52 s). Without seeking it reads every frame. The MP3 reader does not
/// need to seek to decode the file from the start.
pub fn symphonia_media_source(
    bytes: Vec<u8>,
    is_mp3: bool,
) -> Box<dyn symphonia::core::io::MediaSource> {
    if is_mp3 {
        Box::new(symphonia::core::io::ReadOnlySource::new(Cursor::new(bytes)))
    } else {
        Box::new(Cursor::new(bytes))
    }
}

/// Decode every packet of a file's default audio track with symphonia.
/// Returns the interleaved samples, the channel count, the sample rate and
/// which speaker each channel is for.
/// `label` names the format in error messages ("MP3", "OGG").
fn symphonia_decode_all(
    bytes: &[u8],
    label: &str,
) -> Result<(Vec<f32>, u32, u32, Option<ChannelLayout>), String> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error as SymphoniaError;
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let source = symphonia_media_source(bytes.to_vec(), label == "MP3");
    let mss = MediaSourceStream::new(source, Default::default());

    let hint = Hint::new();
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
        .ok_or_else(|| format!("No audio track found in {label}"))?;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or_else(|| format!("{label} missing audio codec parameters"))?;

    let sample_rate = audio_params
        .sample_rate
        .ok_or_else(|| format!("{label} missing sample rate"))?;
    let positions = audio_params
        .channels
        .as_ref()
        .ok_or_else(|| format!("{label} missing channel info"))?;
    let channels = positions.count() as u32;
    let layout = ChannelLayout::symphonia(positions);
    let track_id = track.id;

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(audio_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("{label} decoder error: {e}"))?;

    let mut all_samples: Vec<f32> = Vec::new();
    let mut scratch: Vec<f32> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(format!("{label} packet error: {e}")),
        };

        if packet.track_id != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                decoded.copy_to_vec_interleaved(&mut scratch);
                all_samples.extend_from_slice(&scratch);
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(format!("{label} decode error: {e}")),
        }
    }
    Ok((all_samples, channels, sample_rate, layout))
}

fn load_mp3(bytes: &[u8]) -> Result<AudioData, String> {
    // Parse header for data_offset and estimated size before decoding
    let mp3_header = parse_mp3_header(bytes, bytes.len() as u64).ok();
    let mp3_data_offset = mp3_header.as_ref().map(|h| h.data_offset).unwrap_or(0);

    // Safety: reject files whose decoded size would exceed WASM's 32-bit address space.
    // ~1.5 billion f32 samples ≈ 6 GB — well beyond the ~4 GB WASM limit.
    if let Some(ref h) = mp3_header {
        let estimated_samples = h.estimated_total_frames as u128 * h.channels as u128;
        if estimated_samples > 1_500_000_000 {
            let hours = h.estimated_total_frames as f64 / h.sample_rate as f64 / 3600.0;
            return Err(format!(
                "MP3 too large for in-memory decode (~{:.1} hours, ~{:.1} GB decoded). \
                 This file should use the streaming path.",
                hours,
                estimated_samples as f64 * 4.0 / 1_073_741_824.0,
            ));
        }
    }

    let (all_samples, channels, sample_rate, layout) = symphonia_decode_all(bytes, "MP3")?;

    let (samples, source) = decoded_source(all_samples, channels, sample_rate, layout);
    let duration_secs = samples.len() as f64 / sample_rate as f64;

    Ok(AudioData {
        samples,
        source,
        sample_rate,
        channels,
        duration_secs,
        metadata: FileMetadata {
            file_size: bytes.len() as u64,
            format: AudioFormat::Mp3,
            bits_per_sample: FileMetadata::LOSSY_BITS,
            is_float: false,
            guano: None,
            data_offset: Some(mp3_data_offset),
            data_size: Some(
                (bytes.len() as u64)
                    .saturating_sub(mp3_data_offset)
                    .saturating_sub(mp3_trailer_size(bytes)),
            ),
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    })
}

/// `FileMetadata::bits_per_sample` for a track symphonia decodes: the stored
/// depth for a lossless codec (FLAC, ALAC), and [`FileMetadata::LOSSY_BITS`]
/// for every other codec. The enabled decoders for those (MP3, AAC, Vorbis)
/// are all lossy.
pub fn symphonia_pcm_bits(params: &symphonia::core::codecs::audio::AudioCodecParameters) -> u16 {
    use symphonia::core::codecs::audio::well_known::{CODEC_ID_ALAC, CODEC_ID_FLAC};
    let declared = params
        .bits_per_sample
        .and_then(|b| u16::try_from(b).ok())
        .filter(|&b| b > 0);
    if params.codec == CODEC_ID_ALAC {
        // The MP4 reader leaves `bits_per_sample` unset for ALAC; the depth
        // is in the magic cookie. 16 if neither has it (the decoder then
        // fails anyway, as it needs the cookie).
        params
            .extra_data
            .as_deref()
            .and_then(alac_cookie_bits)
            .or(declared)
            .unwrap_or(16)
    } else if params.codec == CODEC_ID_FLAC {
        declared.unwrap_or(16)
    } else {
        FileMetadata::LOSSY_BITS
    }
}

/// Bit depth from an ALAC magic cookie (`ALACSpecificConfig`: frame length
/// u32, version u8, bit depth u8, ...), which may follow 12-byte `frma` and
/// `alac` atom headers.
fn alac_cookie_bits(mut cookie: &[u8]) -> Option<u16> {
    for tag in [b"frma", b"alac"] {
        if cookie.len() >= 12 && &cookie[4..8] == tag {
            cookie = &cookie[12..];
        }
    }
    if cookie.len() < 24 {
        return None;
    }
    Some(cookie[5] as u16).filter(|bits| (1..=32).contains(bits))
}

/// Parsed M4A (MP4 container) header — format metadata extracted by symphonia.
#[derive(Clone, Debug)]
pub struct M4aHeader {
    pub sample_rate: u32,
    pub channels: u16,
    pub codec: &'static str,
    /// Per-channel total frames, from mdhd/tkhd duration. 0 if unknown.
    pub total_frames: u64,
    /// Text tags (title, artist, album, etc.) stored in the ilst/meta box.
    /// Reused as a GuanoMetadata container since both are just `Vec<(String, String)>`.
    pub tags: GuanoMetadata,
    /// Nero-style chapter markers from the `chpl` atom, if present.
    /// `position` holds the sample index (computed from chapter time × sample_rate).
    pub chapters: Vec<WavMarker>,
}

/// The chapters of an M4A file, given all its bytes: those of its chapter
/// track, or else its Nero chapter list. `sample_rate` is used to convert
/// chapter times (seconds) to sample positions.
pub fn parse_m4a_chapters(bytes: &[u8], sample_rate: u32) -> Vec<WavMarker> {
    let Some(moov) = find_top_level_atom(bytes, *b"moov") else {
        return Vec::new();
    };
    let track: Vec<(f64, String)> = mp4_index::chapter_entries(moov)
        .iter()
        .map(|c| {
            let start = c.title.offset.min(bytes.len() as u64) as usize;
            let end = start.saturating_add(c.title.len as usize).min(bytes.len());
            (c.start_secs, mp4_index::chapter_title(&bytes[start..end]))
        })
        .collect();
    chapter_markers(moov, track, sample_rate)
}

/// Markers for the chapters `track` (start in seconds and title) of a chapter
/// track, or when it is empty, for the Nero chapter list (`chpl`) in `moov`.
pub fn chapter_markers(
    moov: &[u8],
    track: Vec<(f64, String)>,
    sample_rate: u32,
) -> Vec<WavMarker> {
    let chapters = if track.is_empty() {
        find_chpl_chapters(moov).unwrap_or_default()
    } else {
        track
    };
    chapters
        .into_iter()
        .enumerate()
        .map(|(i, (secs, title))| WavMarker {
            id: (i + 1) as u32,
            position: (secs * sample_rate as f64).max(0.0).round() as u64,
            label: (!title.is_empty()).then_some(title),
            note: None,
        })
        .collect()
}

/// Read the audio track's duration (in timescale units) from `mdhd`.
/// For audio tracks the timescale usually equals the sample rate, so the
/// returned value is roughly the total output-sample count.
pub fn parse_m4a_track_duration(bytes: &[u8]) -> Option<u64> {
    let moov = find_top_level_atom(bytes, *b"moov")?;
    let mut pos = 0usize;
    while pos + 8 <= moov.len() {
        let size = u32::from_be_bytes(moov[pos..pos + 4].try_into().ok()?) as u64;
        let id = &moov[pos + 4..pos + 8];
        let (body_start, body_end) = mp4_box_body_range(moov, pos, size)?;
        if id == b"trak" {
            let trak = &moov[body_start..body_end];
            if let Some(mdia) = find_child_atom(trak, *b"mdia") {
                let is_audio = find_child_atom(mdia, *b"hdlr")
                    .map(|h| h.len() >= 12 && &h[8..12] == b"soun")
                    .unwrap_or(false);
                if is_audio {
                    if let Some(mdhd) = find_child_atom(mdia, *b"mdhd") {
                        if mdhd.len() >= 4 {
                            let version = mdhd[0];
                            if version == 1 && mdhd.len() >= 32 {
                                let b: [u8; 8] = mdhd[24..32].try_into().ok()?;
                                return Some(u64::from_be_bytes(b));
                            } else if version == 0 && mdhd.len() >= 20 {
                                let b: [u8; 4] = mdhd[16..20].try_into().ok()?;
                                return Some(u32::from_be_bytes(b) as u64);
                            }
                        }
                    }
                }
            }
        }
        pos = body_end;
    }
    None
}

/// Estimate decoded PCM byte size for an M4A file, given bytes that contain
/// `moov`. Returns `None` if moov isn't parseable from the provided bytes —
/// common for files where moov is at the end (read the whole file then).
/// The estimate is an upper bound (ignores HE-AAC SBR halving), which biases
/// routing slightly toward streaming — correct behaviour for the gate.
pub fn estimate_m4a_decoded_bytes(bytes: &[u8]) -> Option<u64> {
    let (channels, _) = parse_m4a_audio_entry(bytes)?;
    let duration = parse_m4a_track_duration(bytes)?;
    Some(duration.saturating_mul(channels as u64).saturating_mul(4))
}

/// Find the audio-track `mp4a` / `enca` sample entry and return its
/// `(channel_count, sample_rate)`. Some ffmpeg/Audible files have a malformed
/// AudioSpecificConfig which leaves symphonia's `codec_params.channels` as
/// `None`; this walker reads the values straight from the sample description.
pub fn parse_m4a_audio_entry(bytes: &[u8]) -> Option<(u16, u32)> {
    find_m4a_audio_sample_entries(bytes, parse_first_audio_sample_entry)
}

/// `FileMetadata::bits_per_sample` for an M4A file, read from its audio
/// sample description: the stored depth of an ALAC track, and
/// [`FileMetadata::LOSSY_BITS`] for AAC and every other codec. For decoders
/// that give float samples whatever the codec, such as the browser's.
pub fn m4a_pcm_bits(bytes: &[u8]) -> u16 {
    find_m4a_audio_sample_entries(bytes, alac_sample_entry_bits).unwrap_or(FileMetadata::LOSSY_BITS)
}

/// The bit depth of an `alac` first sample entry in a stsd body: the depth
/// in its magic cookie (which the decoder uses), else its sample size field,
/// else 16. `None` when the entry isn't ALAC.
fn alac_sample_entry_bits(entries_body: &[u8]) -> Option<u16> {
    if entries_body.len() < 8 || &entries_body[4..8] != b"alac" {
        return None;
    }
    let size = u32::from_be_bytes(entries_body[0..4].try_into().ok()?) as u64;
    let (body_start, body_end) = mp4_box_body_range(entries_body, 0, size)?;
    let body = &entries_body[body_start..body_end];
    if body.len() < 28 {
        return Some(16);
    }
    // Child boxes follow the AudioSampleEntry fields: 28 bytes, plus 16 or 36
    // more in QuickTime sound description versions 1 and 2.
    let children_start = match u16::from_be_bytes([body[8], body[9]]) {
        1 => 44,
        2 => 64,
        _ => 28,
    };
    let from_cookie = body
        .get(children_start..)
        .and_then(|children| find_child_atom(children, *b"alac"))
        // The `alac` child box: 4 bytes of version and flags, then the cookie.
        .and_then(|alac| alac_cookie_bits(alac.get(4..)?));
    let sample_size = u16::from_be_bytes([body[18], body[19]]);
    Some(from_cookie.unwrap_or(if (1..=32).contains(&sample_size) {
        sample_size
    } else {
        16
    }))
}

/// Call `parse` on the stsd entries of each audio track in an MP4 (the stsd
/// body after its version, flags and entry count) and return the first
/// `Some`.
fn find_m4a_audio_sample_entries<T>(bytes: &[u8], parse: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    let moov = find_top_level_atom(bytes, *b"moov")?;
    let mut pos = 0usize;
    while pos + 8 <= moov.len() {
        let size = u32::from_be_bytes(moov[pos..pos + 4].try_into().ok()?) as u64;
        let id = &moov[pos + 4..pos + 8];
        let (body_start, body_end) = mp4_box_body_range(moov, pos, size)?;
        if id == b"trak" {
            let trak = &moov[body_start..body_end];
            if let Some(mdia) = find_child_atom(trak, *b"mdia") {
                // Confirm audio track via hdlr.
                let is_audio = find_child_atom(mdia, *b"hdlr")
                    .map(|h| h.len() >= 12 && &h[8..12] == b"soun")
                    .unwrap_or(false);
                if is_audio {
                    if let Some(minf) = find_child_atom(mdia, *b"minf") {
                        if let Some(stbl) = find_child_atom(minf, *b"stbl") {
                            if let Some(stsd) = find_child_atom(stbl, *b"stsd") {
                                // stsd: 1B version + 3B flags + 4B entry_count, then entries
                                if stsd.len() >= 8 {
                                    if let Some(entry) = parse(&stsd[8..]) {
                                        return Some(entry);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        pos = body_end;
    }
    None
}

/// Parse the first audio sample entry (mp4a/enca/etc.) in a stsd body.
/// Returns (channel_count, sample_rate). Sample rate is stored in the upper 16
/// bits for rates <= 65535; higher rates live in esds/AudioSpecificConfig and
/// this function may return 0 or a truncated value for those.
fn parse_first_audio_sample_entry(entries_body: &[u8]) -> Option<(u16, u32)> {
    if entries_body.len() < 8 {
        return None;
    }
    // First entry: 4B size + 4B type + body
    let size = u32::from_be_bytes(entries_body[0..4].try_into().ok()?) as u64;
    let type_code = &entries_body[4..8];
    let (body_start, body_end) = mp4_box_body_range(entries_body, 0, size)?;
    // Recognize any audio sample entry type — we only read the fixed-layout fields.
    // mp4a/enca/alac/opus/Opus/fLaC/etc. all share the same AudioSampleEntry prefix.
    let _ = type_code;
    let body = &entries_body[body_start..body_end];
    // AudioSampleEntry layout (version 0):
    //   6B reserved + 2B data_ref_idx + 8B reserved(0) + 2B channel_count
    //   + 2B sample_size + 4B pre_defined/reserved + 4B sample_rate (upper 16 = integer)
    if body.len() < 28 {
        return None;
    }
    let channels = u16::from_be_bytes(body[16..18].try_into().ok()?);
    // sample_rate is at offset 24, upper 16 bits = integer part
    let sr_int = u16::from_be_bytes(body[24..26].try_into().ok()?);
    Some((channels, sr_int as u32))
}

/// Read the audio track's native sample rate from the MP4's `mdhd` atom timescale.
/// Returns `None` if the sample table can't be walked. Used so the browser's
/// AudioContext can be instantiated at the source rate instead of the default
/// output rate (otherwise high-frequency content above 24 kHz gets discarded).
pub fn parse_m4a_sample_rate(bytes: &[u8]) -> Option<u32> {
    let moov = find_top_level_atom(bytes, *b"moov")?;
    let mut pos = 0usize;
    while pos + 8 <= moov.len() {
        let size = u32::from_be_bytes(moov[pos..pos + 4].try_into().ok()?) as u64;
        let id = &moov[pos + 4..pos + 8];
        let (body_start, body_end) = mp4_box_body_range(moov, pos, size)?;
        if id == b"trak" {
            let trak = &moov[body_start..body_end];
            let mdia = find_child_atom(trak, *b"mdia")?;
            // Require this track to be audio ("soun"). hdlr layout:
            // 1B version + 3B flags + 4B pre_defined + 4B handler_type + ...
            if let Some(hdlr) = find_child_atom(mdia, *b"hdlr") {
                if hdlr.len() >= 12 && &hdlr[8..12] == b"soun" {
                    if let Some(mdhd) = find_child_atom(mdia, *b"mdhd") {
                        if mdhd.len() >= 4 {
                            let version = mdhd[0];
                            let ts_off = if version == 1 { 4 + 8 + 8 } else { 4 + 4 + 4 };
                            if mdhd.len() >= ts_off + 4 {
                                let ts_bytes: [u8; 4] = mdhd[ts_off..ts_off + 4].try_into().ok()?;
                                let ts = u32::from_be_bytes(ts_bytes);
                                if ts > 0 {
                                    return Some(ts);
                                }
                            }
                        }
                    }
                }
            }
        }
        pos = body_end;
    }
    None
}

/// Parse iTunes-style metadata (`moov/udta/meta/ilst`) from raw bytes.
/// Returns key/value pairs where keys are the fourcc (e.g. "©nam" for title,
/// "©ART" for artist) rendered as UTF-8 where possible. Empty if nothing found.
pub fn parse_m4a_tags(bytes: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(moov) = find_top_level_atom(bytes, *b"moov") else {
        return out;
    };
    let Some(udta) = find_child_atom(moov, *b"udta") else {
        return out;
    };
    let Some(meta) = find_child_atom(udta, *b"meta") else {
        return out;
    };
    // `meta` is a full box: 1 byte version + 3 bytes flags, then children.
    if meta.len() < 4 {
        return out;
    }
    let meta_body = &meta[4..];
    let Some(ilst) = find_child_atom(meta_body, *b"ilst") else {
        return out;
    };

    // Walk ilst children: each child has a fourcc key + nested `data` atom.
    let mut pos = 0usize;
    while pos + 8 <= ilst.len() {
        let size_bytes: [u8; 4] = match ilst[pos..pos + 4].try_into() {
            Ok(b) => b,
            Err(_) => break,
        };
        let size = u32::from_be_bytes(size_bytes) as u64;
        let key_bytes = &ilst[pos + 4..pos + 8];
        let Some((body_start, body_end)) = mp4_box_body_range(ilst, pos, size) else {
            break;
        };
        if let Some(data) = find_child_atom(&ilst[body_start..body_end], *b"data") {
            // `data` body: 1 byte version + 3 bytes type_indicator + 4 bytes locale + payload.
            if data.len() > 8 {
                let type_indicator =
                    u32::from_be_bytes(data[0..4].try_into().unwrap_or([0; 4])) & 0x00FF_FFFF;
                let payload = &data[8..];
                let key_raw: [u8; 4] = key_bytes.try_into().unwrap_or([0; 4]);
                // Skip binary blob tags (cover art, preview jpeg, etc.)
                if matches!(&key_raw, b"covr" | b"----") {
                    pos = body_end;
                    continue;
                }
                let key = friendly_ilst_key(key_raw).unwrap_or_else(|| render_fourcc(key_bytes));
                let value = render_ilst_value(type_indicator, key_raw, payload);
                if !value.is_empty() {
                    out.push((key, value));
                }
            }
        }
        pos = body_end;
    }

    out
}

/// Render an iTunes ilst value according to its type_indicator:
/// 1 = UTF-8 text, 21 = signed integer BE, 0 = implicit (guess).
/// Some keys use structured binary payloads (`trkn`, `disk`) that we format
/// specially.
fn render_ilst_value(type_indicator: u32, key: [u8; 4], payload: &[u8]) -> String {
    // `trkn` and `disk` payloads are 8 bytes: 2 reserved + u16 BE index + u16 BE total.
    if (&key == b"trkn" || &key == b"disk") && payload.len() >= 6 {
        let index = u16::from_be_bytes(payload[2..4].try_into().unwrap_or([0; 2]));
        let total = u16::from_be_bytes(payload[4..6].try_into().unwrap_or([0; 2]));
        return if total > 0 {
            format!("{index}/{total}")
        } else {
            index.to_string()
        };
    }
    // `gnre` (legacy genre): 2-byte BE index into ID3 genre list.
    if &key == b"gnre" && payload.len() >= 2 {
        let idx = u16::from_be_bytes(payload[0..2].try_into().unwrap_or([0; 2]));
        return format!("Genre #{idx}");
    }
    match type_indicator {
        1 => String::from_utf8_lossy(payload).into_owned(),
        21 | 22 => match payload.len() {
            1 => (payload[0] as i8).to_string(),
            2 => i16::from_be_bytes(payload.try_into().unwrap_or([0; 2])).to_string(),
            4 => i32::from_be_bytes(payload.try_into().unwrap_or([0; 4])).to_string(),
            8 => i64::from_be_bytes(payload.try_into().unwrap_or([0; 8])).to_string(),
            _ => String::new(),
        },
        _ => {
            // Implicit: only surface if it parses as valid UTF-8 and looks
            // text-like (no control bytes except common whitespace).
            if let Ok(s) = std::str::from_utf8(payload) {
                if s.chars()
                    .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
                {
                    return s.to_string();
                }
            }
            String::new()
        }
    }
}

/// Translate a well-known iTunes fourcc to a friendlier display label.
/// Returns `None` for unknown keys so the caller can fall back to the raw fourcc.
fn friendly_ilst_key(key: [u8; 4]) -> Option<String> {
    let name = match &key {
        b"\xA9nam" => "Title",
        b"\xA9ART" => "Artist",
        b"aART" => "Album Artist",
        b"\xA9alb" => "Album",
        b"\xA9day" => "Year",
        b"\xA9gen" => "Genre",
        b"gnre" => "Genre",
        b"\xA9cmt" => "Comment",
        b"\xA9wrt" => "Composer",
        b"\xA9too" => "Encoder",
        b"\xA9grp" => "Grouping",
        b"\xA9lyr" => "Lyrics",
        b"trkn" => "Track",
        b"disk" => "Disc",
        b"cprt" => "Copyright",
        b"desc" => "Description",
        b"ldes" => "Long Description",
        b"tvsh" => "TV Show",
        b"tven" => "TV Episode ID",
        b"tvsn" => "TV Season",
        b"tves" => "TV Episode",
        b"pcst" => "Podcast",
        b"catg" => "Category",
        b"keyw" => "Keywords",
        b"purd" => "Purchase Date",
        b"rtng" => "Rating",
        b"stik" => "Media Kind",
        _ => return None,
    };
    Some(name.to_string())
}

/// Best-effort fourcc rendering — replaces the leading `©` byte (0xA9) so
/// keys display as `©nam`/`©ART` etc. Other non-ASCII bytes become `?`.
fn render_fourcc(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(4);
    for &b in bytes.iter().take(4) {
        if b == 0xA9 {
            s.push('©');
        } else if (0x20..=0x7E).contains(&b) {
            s.push(b as char);
        } else {
            s.push('?');
        }
    }
    s
}

/// Find the Nero chapter list, `udta/chpl`, in `moov` (the box's contents).
/// Returns `Vec<(start_time_seconds, title)>` or `None` if not found.
fn find_chpl_chapters(moov: &[u8]) -> Option<Vec<(f64, String)>> {
    let udta = find_child_atom(moov, *b"udta")?;
    let chpl = find_child_atom(udta, *b"chpl")?;
    parse_chpl_atom(chpl)
}

/// Parse a Nero `chpl` atom body. Layout:
/// - 1 byte version + 3 bytes flags
/// - (version >= 1): 4 bytes reserved
/// - 1 byte chapter count (some writers use 4 bytes — accept both)
/// - entries: u64 BE (100-ns units) + u8 title length + UTF-8 title
fn parse_chpl_atom(body: &[u8]) -> Option<Vec<(f64, String)>> {
    if body.len() < 5 {
        return None;
    }
    let version = body[0];
    let mut pos = 4; // skip version + flags
    if version >= 1 {
        if body.len() < pos + 4 {
            return None;
        }
        pos += 4; // reserved
    }
    // Count: try u8 first. If a u32 BE count makes more sense (when u8 count
    // would underflow the buffer), fall back to u32.
    let (count, after_count) = if pos < body.len() {
        let c = body[pos] as usize;
        // Quick sanity: if the u8 count × 9 exceeds remaining bytes, try u32.
        let remaining = body.len() - pos - 1;
        if c > 0 && c * 9 <= remaining + c * 256 {
            (c, pos + 1)
        } else if body.len() >= pos + 4 {
            let c32 = u32::from_be_bytes(body[pos..pos + 4].try_into().ok()?) as usize;
            (c32, pos + 4)
        } else {
            (c, pos + 1)
        }
    } else {
        return None;
    };
    pos = after_count;

    let mut out = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        if pos + 9 > body.len() {
            break;
        }
        let time100ns = u64::from_be_bytes(body[pos..pos + 8].try_into().ok()?);
        let title_len = body[pos + 8] as usize;
        pos += 9;
        if pos + title_len > body.len() {
            break;
        }
        let title = String::from_utf8_lossy(&body[pos..pos + title_len]).into_owned();
        pos += title_len;
        let secs = time100ns as f64 / 10_000_000.0;
        out.push((secs, title));
    }
    Some(out)
}

/// Find a top-level atom in the MP4 file with the given fourcc.
/// Returns the atom body (excluding the 8-byte header).
fn find_top_level_atom(bytes: &[u8], fourcc: [u8; 4]) -> Option<&[u8]> {
    let mut pos = 0usize;
    while pos + 8 <= bytes.len() {
        let size = u32::from_be_bytes(bytes[pos..pos + 4].try_into().ok()?) as u64;
        let id = &bytes[pos + 4..pos + 8];
        let (body_start, body_end) = mp4_box_body_range(bytes, pos, size)?;
        if id == fourcc {
            return Some(&bytes[body_start..body_end]);
        }
        pos = body_end;
    }
    None
}

/// Find a child atom within a parent's body. Most container atoms start their
/// children immediately; `meta` is the exception — it has a 4-byte full-box
/// header (version+flags) before its children.
pub(super) fn find_child_atom(parent: &[u8], fourcc: [u8; 4]) -> Option<&[u8]> {
    let mut pos = 0usize;
    while pos + 8 <= parent.len() {
        let size = u32::from_be_bytes(parent[pos..pos + 4].try_into().ok()?) as u64;
        let id = &parent[pos + 4..pos + 8];
        let (body_start, body_end) = mp4_box_body_range(parent, pos, size)?;
        if id == fourcc {
            return Some(&parent[body_start..body_end]);
        }
        pos = body_end;
    }
    None
}

/// Given an atom header at `pos` with declared `size`, return (body_start, body_end).
/// Handles size==1 (64-bit extended size) and size==0 (extends to end of container).
pub(super) fn mp4_box_body_range(container: &[u8], pos: usize, size: u64) -> Option<(usize, usize)> {
    let end = if size == 1 {
        if pos + 16 > container.len() {
            return None;
        }
        let large = u64::from_be_bytes(container[pos + 8..pos + 16].try_into().ok()?);
        (pos as u64).saturating_add(large)
    } else if size == 0 {
        container.len() as u64
    } else {
        pos as u64 + size
    };
    let body_start = if size == 1 { pos + 16 } else { pos + 8 };
    let end_usize = end.min(container.len() as u64) as usize;
    if body_start > end_usize {
        return None;
    }
    Some((body_start, end_usize))
}

fn load_m4a(bytes: &[u8]) -> Result<AudioData, String> {
    use symphonia::core::audio::Channels;
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error as SymphoniaError;
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let cursor = Cursor::new(bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());

    let mut hint = Hint::new();
    hint.with_extension("m4a");

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("M4A probe error: {e}"))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or("No audio track found in M4A")?;
    let track_audio = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or("M4A missing audio codec parameters")?;

    // Fall back to the mp4a sample entry for files where symphonia can't
    // derive channels/sample_rate from the AudioSpecificConfig.
    let atom_entry = parse_m4a_audio_entry(bytes);
    let sample_rate = track_audio
        .sample_rate
        .or_else(|| atom_entry.map(|(_, sr)| sr).filter(|&sr| sr > 0))
        .or_else(|| parse_m4a_sample_rate(bytes))
        .ok_or("M4A missing sample rate")?;
    let channels = match track_audio.channels.as_ref() {
        Some(c) => c.count() as u32,
        None => atom_entry
            .map(|(c, _)| c as u32)
            .filter(|&c| (1..=8).contains(&c))
            .ok_or("M4A missing channel info (not in codec_params nor mp4a atom)")?,
    };
    let track_id = track.id;

    let mut audio_params = track_audio.clone();
    if audio_params.channels.is_none() {
        audio_params.channels = Some(Channels::Discrete(channels as u16));
    }
    if audio_params.sample_rate.is_none() {
        audio_params.sample_rate = Some(sample_rate);
    }
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("M4A decoder error: {e}"))?;

    // Collect iTunes-style tags from the format reader's metadata. In 0.6 the
    // probe queues any pre-format tags onto the reader, so a single source is
    // authoritative.
    let mut tags = GuanoMetadata::new();
    if let Some(rev) = format.metadata().current() {
        for t in &rev.media.tags {
            tags.add(&t.raw.key, &t.raw.value.to_string());
        }
    }

    let mut all_samples: Vec<f32> = Vec::new();
    let mut scratch: Vec<f32> = Vec::new();
    // Authoritative from the decoder — mp4a can report pre-SBR/PS values that
    // don't match what symphonia's AAC decoder actually emits.
    let mut actual_rate: Option<u32> = None;
    let mut actual_channels: Option<u32> = None;
    let mut layout: Option<ChannelLayout> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(format!("M4A packet error: {e}")),
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                if actual_rate.is_none() {
                    let spec = decoded.spec();
                    actual_rate = Some(spec.rate());
                    actual_channels = Some(spec.channels().count() as u32);
                    layout = ChannelLayout::symphonia(spec.channels());
                }
                decoded.copy_to_vec_interleaved(&mut scratch);
                all_samples.extend_from_slice(&scratch);
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(format!("M4A decode error: {e}")),
        }
    }

    let sample_rate = actual_rate.unwrap_or(sample_rate);
    let channels = actual_channels.unwrap_or(channels);
    let (samples, source) = decoded_source(all_samples, channels, sample_rate, layout);
    let duration_secs = samples.len() as f64 / sample_rate as f64;

    Ok(AudioData {
        samples,
        source,
        sample_rate,
        channels,
        duration_secs,
        metadata: FileMetadata {
            file_size: bytes.len() as u64,
            format: AudioFormat::M4a,
            bits_per_sample: symphonia_pcm_bits(&audio_params),
            is_float: false,
            guano: if tags.fields.is_empty() {
                None
            } else {
                Some(tags)
            },
            data_offset: None,
            data_size: None,
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn ogg_last_granule_reads_the_last_page_with_a_position() {
        fn page(granule: i64) -> Vec<u8> {
            let mut p = b"OggS\0\0".to_vec();
            p.extend_from_slice(&granule.to_le_bytes());
            p.extend_from_slice(&[0u8; 13]); // serial, sequence, checksum, segment count
            p.extend_from_slice(&[7u8; 40]); // packet data
            p
        }
        let mut tail = vec![1u8; 100];
        tail.extend(page(1_000));
        tail.extend(page(317_520_000));
        tail.extend(page(-1));
        assert_eq!(super::ogg_last_granule(&tail), Some(317_520_000));
        assert_eq!(super::ogg_last_granule(&[0u8; 500]), None);
        assert_eq!(super::ogg_last_granule(b"OggS"), None);
    }

    use super::*;
    use symphonia::core::codecs::audio::well_known::{
        CODEC_ID_AAC, CODEC_ID_ALAC, CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_VORBIS,
    };
    use symphonia::core::codecs::audio::AudioCodecParameters;

    /// A 24-byte ALAC magic cookie with the given bit depth.
    fn alac_cookie(bits: u8) -> Vec<u8> {
        let mut c = vec![0u8; 24];
        c[0..4].copy_from_slice(&4096u32.to_be_bytes());
        c[5] = bits;
        c[9] = 2; // channels
        c[20..24].copy_from_slice(&48_000u32.to_be_bytes());
        c
    }

    #[test]
    fn lossy_codecs_have_no_pcm_bits() {
        for codec in [CODEC_ID_MP3, CODEC_ID_AAC, CODEC_ID_VORBIS] {
            let mut p = AudioCodecParameters::new();
            p.for_codec(codec).with_bits_per_sample(16);
            assert_eq!(
                symphonia_pcm_bits(&p),
                FileMetadata::LOSSY_BITS,
                "{codec:?}"
            );
        }
    }

    #[test]
    fn lossless_codecs_keep_their_depth() {
        let mut flac = AudioCodecParameters::new();
        flac.for_codec(CODEC_ID_FLAC).with_bits_per_sample(24);
        assert_eq!(symphonia_pcm_bits(&flac), 24);

        let mut alac = AudioCodecParameters::new();
        alac.for_codec(CODEC_ID_ALAC)
            .with_extra_data(alac_cookie(24).into_boxed_slice());
        assert_eq!(symphonia_pcm_bits(&alac), 24);
    }

    #[test]
    fn alac_cookie_after_atom_headers() {
        let mut wrapped = Vec::new();
        for tag in [b"frma", b"alac"] {
            wrapped.extend_from_slice(&12u32.to_be_bytes());
            wrapped.extend_from_slice(tag);
            wrapped.extend_from_slice(&[0; 4]);
        }
        wrapped.extend_from_slice(&alac_cookie(20));
        assert_eq!(alac_cookie_bits(&wrapped), Some(20));
        assert_eq!(alac_cookie_bits(&alac_cookie(16)), Some(16));
        assert_eq!(alac_cookie_bits(&alac_cookie(0)), None);
        assert_eq!(alac_cookie_bits(&[0; 10]), None);
    }
}
