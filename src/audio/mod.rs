// Re-export modules from oversample-core.
pub use oversample_core::audio::{channel_layout, guano, loader, mp4_index, source, wamd, wav};

pub mod browser_decode;
pub mod chunk_params;
pub mod context;
pub mod export;
pub mod live_recompute;
pub mod live_recording;
pub mod long_recording;
pub mod long_recovery;
pub mod mic_backend;
pub mod microphone;
#[cfg(test)]
mod multichannel_tests;
pub mod peak;
pub mod piece_read;
pub mod playback;
pub mod streaming_chunks;
pub mod streaming_flac;
pub mod streaming_m4a;
pub mod streaming_mp3;
pub mod streaming_ogg;
pub mod streaming_packets;
pub mod streaming_playback;
pub mod streaming_source;
pub mod synth_bench;
pub mod synthetic_mic;
pub mod unsaved_list;
pub mod video_export;
pub mod wav_encoder;
mod web_capture;
pub mod webcodecs_bindings;
pub mod webusb_mic;
