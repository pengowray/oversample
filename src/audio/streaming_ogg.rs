// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Streamed Ogg Vorbis files: the compressed file is held in memory and any
//! part of it is decoded when it is read ([`super::streaming_packets`]).

use super::streaming_chunks::ChunkedSource;
use super::streaming_packets::{PacketSource, PacketStream, MAX_IN_MEMORY_BYTES};
use super::streaming_source::FileHandle;

/// Packets decoded and dropped before a span's first packet. A Vorbis
/// packet's output overlaps the packet before it, and the first packet after
/// a reset only primes the decoder.
const VORBIS_WARMUP_PACKETS: usize = 2;

/// A streamed Ogg file.
pub type StreamingOggSource = PacketSource;

/// Read the whole Ogg file behind `handle`, list its packets, and decode its
/// first 30 s. The length is exact from the start.
pub async fn open_ogg(handle: &FileHandle, file_size: u64) -> Result<StreamingOggSource, String> {
    if file_size > MAX_IN_MEMORY_BYTES {
        return Err(format!(
            "Ogg too large to stream: {:.1} GB (the limit is {:.1} GB)",
            file_size as f64 / 1e9,
            MAX_IN_MEMORY_BYTES as f64 / 1e9
        ));
    }
    let bytes = handle.read_range(0, file_size).await?;
    let stream = PacketStream::index(bytes, "ogg", "Ogg", VORBIS_WARMUP_PACKETS).await?;
    log::info!(
        "Ogg packets in memory: {:.1} MB of data, {:.1} MB of index, {} frames",
        stream.data_bytes() as f64 / 1e6,
        stream.index_bytes() as f64 / 1e6,
        stream.total_frames()
    );
    let (rate, channels, total) = (
        stream.sample_rate(),
        stream.channels() as u32,
        stream.total_frames(),
    );
    let layout = stream.layout();
    ChunkedSource::open(stream, "Ogg", rate, channels, layout, total).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::source::AudioSource;
    use crate::audio::streaming_chunks::block_on;
    use crate::audio::streaming_chunks::test_support::{check_every_order, Reference};
    use crate::audio::streaming_packets::test_files;
    use std::sync::Arc;

    fn open(bytes: &[u8]) -> StreamingOggSource {
        let handle = FileHandle::Bytes(Arc::new(bytes.to_vec()));
        block_on(open_ogg(&handle, bytes.len() as u64)).expect("open")
    }

    /// Largest difference allowed from the full decode. A file held in
    /// memory is decoded by lewton and a streamed one by symphonia; their
    /// floating-point results differ in the last bits (about 3e-7 on these
    /// files). A sample out of place would differ by far more.
    const TOLERANCE: f32 = 1e-5;

    /// The streamed file reads every frame, in any order and after
    /// eviction, as the full decode does.
    fn check(name: &str, secs: f64, rate: u32, channels: u32, args: &[&str]) {
        let Some(bytes) = test_files::make(name, secs, rate, channels, args) else {
            return;
        };
        let reference = Reference::full_decode(&bytes);
        let src = open(&bytes);
        assert_eq!(src.sample_rate(), rate);
        assert_eq!(src.channel_count(), channels);
        check_every_order(&src, &reference, TOLERANCE);
    }

    #[test]
    fn stereo_48k() {
        check(
            "stereo.ogg",
            75.0,
            48_000,
            2,
            &["-c:a", "libvorbis", "-q:a", "3"],
        );
    }

    #[test]
    fn mono_44k() {
        check(
            "mono.ogg",
            70.0,
            44_100,
            1,
            &["-c:a", "libvorbis", "-q:a", "5"],
        );
    }

    #[test]
    fn mono_192k() {
        // Ultrasonic recordings are often 192 kHz or more.
        check(
            "hi-rate.ogg",
            40.0,
            192_000,
            1,
            &["-c:a", "libvorbis", "-q:a", "4"],
        );
    }

    /// Any Ogg files: `STREAM_TEST_FILES` lists files or folders, separated
    /// by `:`. Run with `cargo test --release -p oversample --lib
    /// streaming_ogg::tests::files_from_env -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn files_from_env() {
        for path in crate::audio::streaming_chunks::test_support::files_from_env("ogg") {
            let bytes = std::fs::read(&path).expect("read");
            let reference = Reference::full_decode(&bytes);
            let src = open(&bytes);
            eprintln!(
                "{}: {} frames, {} ch",
                path.display(),
                reference.frames(),
                reference.channels
            );
            check_every_order(&src, &reference, TOLERANCE);
        }
    }
}
