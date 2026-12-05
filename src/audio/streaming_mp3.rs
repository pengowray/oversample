// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Streamed MP3 files: the compressed file is held in memory and any part of
//! it is decoded when it is read ([`super::streaming_packets`]).

use super::streaming_chunks::ChunkedSource;
use super::streaming_packets::{PacketStream, MAX_IN_MEMORY_BYTES, MP3_WARMUP_PACKETS};
use super::streaming_source::FileHandle;

/// A streamed MP3 file.
pub type StreamingMp3Source = ChunkedSource<PacketStream>;

/// Read the whole MP3 file behind `handle`, list its packets, and decode its
/// first 30 s. The length is exact from the start.
pub async fn open_mp3(handle: &FileHandle, file_size: u64) -> Result<StreamingMp3Source, String> {
    if file_size > MAX_IN_MEMORY_BYTES {
        return Err(format!(
            "MP3 too large to stream: {:.1} GB (the limit is {:.1} GB)",
            file_size as f64 / 1e9,
            MAX_IN_MEMORY_BYTES as f64 / 1e9
        ));
    }
    let bytes = handle.read_range(0, file_size).await?;
    let stream = PacketStream::index(bytes, "mp3", "MP3", MP3_WARMUP_PACKETS).await?;
    log::info!(
        "MP3 packets in memory: {:.1} MB of data, {:.1} MB of index, {} frames",
        stream.data_bytes() as f64 / 1e6,
        stream.index_bytes() as f64 / 1e6,
        stream.total_frames()
    );
    let (rate, channels, total) = (
        stream.sample_rate(),
        stream.channels() as u32,
        stream.total_frames(),
    );
    ChunkedSource::open(stream, "MP3", rate, channels, total).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::loader::load_audio;
    use crate::audio::source::{AudioSource, ChannelView};
    use crate::audio::streaming_chunks::block_on;
    use crate::audio::streaming_chunks::test_support::{check_every_order, Reference};
    use crate::audio::streaming_packets::test_files;
    use std::sync::Arc;

    /// Every channel of a full in-memory decode, interleaved.
    fn reference(bytes: &[u8]) -> Reference {
        let audio = load_audio(bytes).expect("full decode");
        let ch = audio.source.channel_count() as usize;
        let n = audio.source.total_samples() as usize;
        let per: Vec<Vec<f32>> = (0..ch as u32)
            .map(|c| audio.source.read_region(ChannelView::Channel(c), 0, n))
            .collect();
        let mut interleaved = Vec::with_capacity(n * ch);
        for i in 0..n {
            for p in &per {
                interleaved.push(p[i]);
            }
        }
        Reference {
            interleaved,
            channels: ch,
        }
    }

    fn open(bytes: &[u8]) -> StreamingMp3Source {
        let handle = FileHandle::Bytes(Arc::new(bytes.to_vec()));
        block_on(open_mp3(&handle, bytes.len() as u64)).expect("open")
    }

    /// The streamed file reads every frame, in any order and after
    /// eviction, as the full decode does. Samples must be equal, not close:
    /// after the warm-up packets the decoder's state is the same as in a
    /// straight decode.
    fn check(name: &str, secs: f64, rate: u32, channels: u32, args: &[&str]) {
        let Some(bytes) = test_files::make(name, secs, rate, channels, args) else {
            return;
        };
        let reference = reference(&bytes);
        let src = open(&bytes);
        assert_eq!(src.sample_rate(), rate);
        assert_eq!(src.channel_count(), channels);
        check_every_order(&src, &reference, 0.0);
    }

    #[test]
    fn cbr_stereo_44k_with_lame_header() {
        check(
            "cbr-stereo.mp3",
            75.0,
            44_100,
            2,
            &["-c:a", "libmp3lame", "-b:a", "128k"],
        );
    }

    #[test]
    fn vbr_mono_48k_with_id3v2_tag() {
        check(
            "vbr-mono-id3.mp3",
            70.0,
            48_000,
            1,
            &[
                "-c:a",
                "libmp3lame",
                "-q:a",
                "4",
                "-metadata",
                "title=A title long enough to make a tag",
                "-id3v2_version",
                "3",
            ],
        );
    }

    #[test]
    fn vbr_stereo_without_xing_header() {
        // No Xing/LAME frame: no delay or padding to trim, and no frame count.
        let args = ["-c:a", "libmp3lame", "-q:a", "6", "-write_xing", "0"];
        let Some(bytes) = test_files::make("vbr-noxing.mp3", 70.0, 48_000, 2, &args) else {
            return;
        };
        // The in-memory decode reads the whole file. Read from a seekable
        // source, symphonia stopped at a length estimated from the first
        // frame (about 52 s of this file).
        assert!(reference(&bytes).frames() >= 70 * 48_000);
        check("vbr-noxing.mp3", 70.0, 48_000, 2, &args);
    }

    /// Any MP3 files: `STREAM_TEST_FILES` lists files or folders, separated
    /// by `:`. Run with `cargo test --release -p oversample --lib
    /// streaming_mp3::tests::files_from_env -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn files_from_env() {
        for path in crate::audio::streaming_chunks::test_support::files_from_env("mp3") {
            let bytes = std::fs::read(&path).expect("read");
            let started = std::time::Instant::now();
            let reference = reference(&bytes);
            let decoded_in = started.elapsed();
            let started = std::time::Instant::now();
            let src = open(&bytes);
            let opened_in = started.elapsed();
            eprintln!(
                "{}: {} frames, {} ch; full decode {:.2} s, streamed open {:.2} s",
                path.display(),
                reference.frames(),
                reference.channels,
                decoded_in.as_secs_f64(),
                opened_in.as_secs_f64()
            );
            check_every_order(&src, &reference, 0.0);
        }
    }

    #[test]
    fn low_rate_mono_22k() {
        // MPEG-2 frames of 576 samples; small frames lean on the bit
        // reservoir the most.
        check(
            "low-22k.mp3",
            70.0,
            22_050,
            1,
            &["-c:a", "libmp3lame", "-b:a", "24k"],
        );
    }

    /// Until 0.5.455 each window decoded 32 KB twice and keyed chunks by
    /// a start that was not chunk-aligned: frames after the first 30 s were
    /// late by thousands of frames and some read as silence.
    #[test]
    fn frames_after_the_head_are_in_place() {
        let Some(bytes) = test_files::make(
            "place.mp3",
            70.0,
            48_000,
            1,
            &["-c:a", "libmp3lame", "-b:a", "96k"],
        ) else {
            return;
        };
        let reference = reference(&bytes);
        let src = open(&bytes);
        let at = 60 * 48_000u64 + 1234;
        let got = block_on(crate::audio::streaming_source::read_region_ready(
            &src,
            ChannelView::MonoMix,
            at,
            4096,
        ))
        .expect("ready");
        let want = &reference.interleaved[at as usize..at as usize + 4096];
        assert_eq!(got, want);
    }
}
