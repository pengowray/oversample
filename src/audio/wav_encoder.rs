// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
use wasm_bindgen::JsCast;

use crate::audio::wav::{encode_f32_samples, header_bytes, WavWriteFormat};
use crate::types::{AudioData, WavMarker};

/// Build WAV `cue ` and `LIST`/`adtl` chunks for the given markers.
/// Returns the raw bytes to insert into the RIFF stream (before the GUANO chunk).
pub fn encode_wav_cue_chunks(markers: &[WavMarker]) -> Vec<u8> {
    if markers.is_empty() {
        return Vec::new();
    }

    let mut buf = Vec::new();

    // ── cue chunk ──
    // cue chunk body: u32 num_cue_points, then per point:
    //   u32 id, u32 position, 4-byte data_id ("data"), u32 chunk_start, u32 block_start, u32 sample_offset
    let num_points = markers.len() as u32;
    let cue_body_size = 4 + num_points * 24;
    buf.extend_from_slice(b"cue ");
    buf.extend_from_slice(&cue_body_size.to_le_bytes());
    buf.extend_from_slice(&num_points.to_le_bytes());
    for m in markers {
        buf.extend_from_slice(&m.id.to_le_bytes()); // id
        buf.extend_from_slice(&(m.position as u32).to_le_bytes()); // position
        buf.extend_from_slice(b"data"); // fcc_chunk
        buf.extend_from_slice(&0u32.to_le_bytes()); // chunk_start
        buf.extend_from_slice(&0u32.to_le_bytes()); // block_start
        buf.extend_from_slice(&(m.position as u32).to_le_bytes()); // sample_offset
    }

    // ── LIST/adtl chunk with labl and note sub-chunks ──
    let mut adtl_body = Vec::new();
    adtl_body.extend_from_slice(b"adtl");
    for m in markers {
        if let Some(ref label) = m.label {
            let text_bytes = label.as_bytes();
            // labl sub-chunk: u32 cue_id + null-terminated string
            let sub_size = 4 + text_bytes.len() as u32 + 1; // +1 for null terminator
            adtl_body.extend_from_slice(b"labl");
            adtl_body.extend_from_slice(&sub_size.to_le_bytes());
            adtl_body.extend_from_slice(&m.id.to_le_bytes());
            adtl_body.extend_from_slice(text_bytes);
            adtl_body.push(0); // null terminator
                               // RIFF word-alignment padding
            if sub_size % 2 != 0 {
                adtl_body.push(0);
            }
        }
        if let Some(ref note) = m.note {
            let text_bytes = note.as_bytes();
            let sub_size = 4 + text_bytes.len() as u32 + 1;
            adtl_body.extend_from_slice(b"note");
            adtl_body.extend_from_slice(&sub_size.to_le_bytes());
            adtl_body.extend_from_slice(&m.id.to_le_bytes());
            adtl_body.extend_from_slice(text_bytes);
            adtl_body.push(0);
            if sub_size % 2 != 0 {
                adtl_body.push(0);
            }
        }
    }

    // Only write the LIST chunk if there are labl/note sub-chunks
    if adtl_body.len() > 4 {
        let list_size = adtl_body.len() as u32;
        buf.extend_from_slice(b"LIST");
        buf.extend_from_slice(&list_size.to_le_bytes());
        buf.extend_from_slice(&adtl_body);
        // Word-align the LIST chunk
        if list_size % 2 != 0 {
            buf.push(0);
        }
    }

    buf
}

/// The cue marker of a recording that starts with `preroll` frames of pre-roll.
pub fn recording_start_marker(preroll: usize) -> Vec<WavMarker> {
    let marker = WavMarker {
        id: 1,
        position: preroll as u64,
        label: Some("Recording start".to_string()),
        note: None,
    };
    (preroll > 0).then_some(marker).into_iter().collect()
}

/// The chunks after `data_bytes` bytes of samples in a recording's WAV: the pad byte
/// when the length is odd, the cue markers, then the GUANO metadata.
pub fn chunks_after_samples(
    data_bytes: u64,
    guano: Option<&crate::audio::guano::GuanoMetadata>,
    markers: &[WavMarker],
) -> Vec<u8> {
    let mut out = vec![0; crate::audio::wav::data_pad_len(data_bytes) as usize];
    out.extend(encode_wav_cue_chunks(markers));
    let text = guano.map(|g| g.to_text()).unwrap_or_default();
    if !text.is_empty() {
        out.extend(super::export::chunks_after_data(0, &text));
    }
    out
}

/// Encode f32 samples as a WAV file of `bits_per_sample` bits: 24 or 32 (32-bit
/// float when `is_float`), or 16 for any other depth, as
/// [`WavWriteFormat::for_f32_samples`](crate::audio::wav::WavWriteFormat::for_f32_samples)
/// decides. `samples` is interleaved when `channels` is more than 1.
pub fn encode_wav_at(
    samples: &[f32],
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    is_float: bool,
) -> Vec<u8> {
    let fmt = WavWriteFormat::for_f32_samples(sample_rate, channels, bits_per_sample, is_float);
    let data = encode_f32_samples(samples, &fmt);
    let mut buf = header_bytes(&fmt, data.len() as u64, 0);
    buf.extend_from_slice(&data);
    buf
}

/// Encode a complete WAV file from samples, GUANO metadata, and WAV markers.
/// This is the single source of truth for building recording WAVs — ensures
/// the downloaded/saved file matches the metadata shown in the UI. `samples` is
/// interleaved when `channels` is more than 1. The bit depth is chosen as in
/// [`encode_wav_at`].
pub fn encode_wav_complete(
    samples: &[f32],
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
    is_float: bool,
    guano: Option<&crate::audio::guano::GuanoMetadata>,
    markers: &[WavMarker],
) -> Vec<u8> {
    let fmt = WavWriteFormat::for_f32_samples(sample_rate, channels, bits_per_sample, is_float);
    let data = encode_f32_samples(samples, &fmt);
    let after = chunks_after_samples(data.len() as u64, guano, markers);
    let mut wav = header_bytes(&fmt, data.len() as u64, after.len() as u64);
    wav.extend_from_slice(&data);
    wav.extend_from_slice(&after);
    wav
}

/// Trigger a browser download of raw WAV bytes.
pub(crate) fn trigger_browser_wav_download(wav_data: &[u8], filename: &str) {
    let array = js_sys::Uint8Array::new_with_length(wav_data.len() as u32);
    array.copy_from(wav_data);

    let parts = js_sys::Array::new();
    parts.push(&array.buffer());

    let blob = match web_sys::Blob::new_with_u8_array_sequence(&parts) {
        Ok(b) => b,
        Err(e) => {
            log::error!("Failed to create Blob: {:?}", e);
            return;
        }
    };

    let url = match web_sys::Url::create_object_url_with_blob(&blob) {
        Ok(u) => u,
        Err(e) => {
            log::error!("Failed to create object URL: {:?}", e);
            return;
        }
    };

    let window = web_sys::window().unwrap();
    let document = window.document().unwrap();
    let a: web_sys::HtmlAnchorElement = document.create_element("a").unwrap().dyn_into().unwrap();
    a.set_href(&url);
    a.set_download(filename);
    a.set_attribute("style", "display:none").ok();
    document.body().unwrap().append_child(&a).ok();
    a.click();
    document.body().unwrap().remove_child(&a).ok();
    web_sys::Url::revoke_object_url(&url).ok();
}

/// Build and download a recording WAV preserving all metadata (GUANO + cue
/// markers), as [`recording_wav_bytes`] builds it.
pub fn download_recording_wav(audio: &AudioData, filename: &str, markers: &[WavMarker]) {
    trigger_browser_wav_download(&recording_wav_bytes(audio, markers), filename);
}

/// A recording kept in memory as a WAV file, with its GUANO metadata and cue
/// markers, at its own bit depth and the rate it was recorded at (not the one of
/// a time expansion correction). A 2-channel file keeps left and right
/// separate. Any other channel count is written as a mono mix.
pub fn recording_wav_bytes(audio: &AudioData, markers: &[WavMarker]) -> Vec<u8> {
    use crate::audio::source::ChannelView;
    let source = &audio.source;
    let total = source.total_samples() as usize;
    let (samples, channels) = if source.channel_count() == 2 {
        let left = source.read_region(ChannelView::Channel(0), 0, total);
        let right = source.read_region(ChannelView::Channel(1), 0, total);
        let mut interleaved = Vec::new();
        oversample_core::audio::stereo::interleave_stereo(&left, &right, &mut interleaved);
        (interleaved, 2)
    } else {
        (source.read_region(ChannelView::MonoMix, 0, total), 1)
    };
    encode_wav_complete(
        &samples,
        channels,
        audio.stored_rate(),
        // A lossy file has no PCM depth; it is saved as 16-bit.
        audio.metadata.pcm_bits().unwrap_or(16),
        audio.metadata.is_float,
        audio.metadata.guano.as_ref(),
        markers,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::source::InMemorySource;
    use crate::types::{AudioFormat, FileMetadata};
    use std::sync::Arc;

    /// A recording kept in memory as `finalize_in_memory_recording` builds it,
    /// and the WAV it hashes for the file's identity.
    fn recording(
        mono: Vec<f32>,
        interleaved: Option<Vec<f32>>,
        bits: u16,
        is_float: bool,
        markers: &[WavMarker],
    ) -> (AudioData, Vec<u8>) {
        let mut guano = crate::audio::guano::GuanoMetadata::new();
        guano.add("GUANO|Version", "1.0");
        guano.add("Oversample|Mic|Name", "DUO-CAPTURE EX");
        let channels: u32 = if interleaved.is_some() { 2 } else { 1 };
        let hashed = encode_wav_complete(
            interleaved.as_deref().unwrap_or(&mono),
            channels as u16,
            48_000,
            bits,
            is_float,
            Some(&guano),
            markers,
        );
        let samples = Arc::new(mono);
        let duration_secs = samples.len() as f64 / 48_000.0;
        let audio = AudioData {
            samples: samples.clone(),
            source: Arc::new(InMemorySource {
                samples,
                raw_samples: interleaved.map(Arc::new),
                sample_rate: 48_000,
                channels,
            }),
            sample_rate: 48_000,
            channels,
            duration_secs,
            metadata: FileMetadata {
                format: AudioFormat::Rec,
                bits_per_sample: bits,
                is_float,
                guano: Some(guano),
                ..Default::default()
            },
        };
        (audio, hashed)
    }

    #[test]
    fn a_recording_saved_later_is_the_wav_its_hashes_were_taken_from() {
        let markers = [WavMarker {
            id: 1,
            position: 2,
            label: Some("Recording start".to_string()),
            note: None,
        }];
        let left = [0.5, -0.25, 1.0 / 32_768.0, 0.0];
        let right = [-1.0, 0.125, 0.75, 3.0 / 8_388_608.0];
        let mut interleaved = Vec::new();
        oversample_core::audio::stereo::interleave_stereo(&left, &right, &mut interleaved);
        let mono: Vec<f32> = left
            .iter()
            .zip(&right)
            .map(|(l, r)| (l + r) / 2.0)
            .collect();
        for (bits, is_float) in [(16, false), (24, false), (32, true)] {
            let (audio, hashed) = recording(
                mono.clone(),
                Some(interleaved.clone()),
                bits,
                is_float,
                &markers,
            );
            assert_eq!(
                recording_wav_bytes(&audio, &markers),
                hashed,
                "stereo {bits}"
            );
            let (audio, hashed) = recording(left.to_vec(), None, bits, is_float, &[]);
            assert_eq!(recording_wav_bytes(&audio, &[]), hashed, "mono {bits}");
        }
    }

    /// A long recording's file is made of its header, its samples and the chunks after
    /// them, and must be the file that a short one gets.
    #[test]
    fn a_wav_made_of_parts_is_the_same_file() {
        let markers = [WavMarker {
            id: 1,
            position: 2,
            label: Some("Recording start".to_string()),
            note: None,
        }];
        // An odd number of 24-bit samples needs the pad byte.
        for (bits, is_float, n) in [(16, false, 4), (24, false, 3), (32, true, 5)] {
            let samples: Vec<f32> = (0..n).map(|i| i as f32 / 8.0).collect();
            for text in ["even", "odd"] {
                let mut guano = crate::audio::guano::GuanoMetadata::new();
                guano.add("GUANO|Version", "1.0");
                guano.add("Note", text);
                for markers in [&markers[..], &[]] {
                    let whole = encode_wav_complete(
                        &samples,
                        1,
                        48_000,
                        bits,
                        is_float,
                        Some(&guano),
                        markers,
                    );
                    let fmt = WavWriteFormat::for_f32_samples(48_000, 1, bits, is_float);
                    let data = encode_f32_samples(&samples, &fmt);
                    let after = chunks_after_samples(data.len() as u64, Some(&guano), markers);
                    let mut parts = header_bytes(&fmt, data.len() as u64, after.len() as u64);
                    parts.extend(data);
                    parts.extend(after);
                    assert_eq!(parts, whole, "{bits} bits, {text}");
                    let ids: Vec<_> = crate::audio::wav::riff_chunks(&whole, 12)
                        .map(|c| c.id)
                        .filter(|id| id != b"JUNK" && id != b"fmt ")
                        .collect();
                    let expected: &[&[u8; 4]] = if markers.is_empty() {
                        &[b"data", b"guan"]
                    } else {
                        &[b"data", b"cue ", b"LIST", b"guan"]
                    };
                    assert!(ids.iter().eq(expected.iter().copied()), "{ids:?}");
                }
            }
        }
    }

    #[test]
    fn a_time_expansion_correction_does_not_change_the_saved_wav() {
        use crate::types::TimeExpansionOrigin;
        let (mut audio, hashed) = recording(vec![0.5, -0.25, 0.0], None, 16, false, &[]);
        assert!(audio.set_time_expansion(Some(10.0), TimeExpansionOrigin::User));
        assert_eq!(audio.sample_rate, 480_000);
        assert_eq!(recording_wav_bytes(&audio, &[]), hashed);
    }
}
