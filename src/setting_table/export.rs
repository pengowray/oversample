//! Inventory 2.9: the Export tab's choices.

use super::{plain, Entry, Stage, Unit};
use crate::settings::keys;
use crate::state::store_fields::*;
use crate::state::{
    AudioCodecOption, ExportFormat, VideoAnnotations, VideoCodec, VideoFps, VideoFreqRange,
    VideoResolution, VideoViewMode, WavExportDepth,
};
use leptos::prelude::*;

pub(super) fn entries() -> Vec<Entry> {
    vec![
        Entry::new(
            "export.format",
            "Format: WAV, MP4",
            Stage::Other,
            plain!(export.format, ExportFormat::Wav, ExportFormat::Mp4),
        ),
        Entry::new(
            "export.wav_depth",
            "Bit depth",
            Stage::Other,
            plain!(
                export.wav_depth,
                WavExportDepth::SameAsFile,
                WavExportDepth::Pcm16
            ),
        )
        .stored(keys::EXPORT_WAV_DEPTH),
        Entry::new(
            "export.normalize",
            "Normalize peak to −3 dBFS",
            Stage::Other,
            plain!(export.normalize, false, true),
        )
        .stored(keys::EXPORT_NORMALIZE),
        Entry::new(
            "export.video_view",
            "View: Fixed, Scrolling",
            Stage::Other,
            plain!(
                export.video_view_mode,
                VideoViewMode::StaticPlayhead,
                VideoViewMode::ScrollingView
            ),
        ),
        Entry::new(
            "export.video_annotations",
            "Annotations: None, All, Tagged",
            Stage::Other,
            plain!(
                export.video_annotations,
                VideoAnnotations::All,
                VideoAnnotations::None
            ),
        )
        .stored(keys::EXPORT_VIDEO_ANNOTATIONS),
        Entry::new(
            "export.video_freq_range",
            "Frequency range",
            Stage::Other,
            plain!(
                export.video_freq_range,
                VideoFreqRange::View,
                VideoFreqRange::Sound
            ),
        )
        .stored(keys::EXPORT_VIDEO_FREQ_RANGE),
        Entry::new(
            "export.video_resolution",
            "Resolution",
            Stage::Other,
            plain!(
                export.video_resolution,
                VideoResolution::Hd720,
                VideoResolution::Hd1080
            ),
        )
        .unit(Unit::Screen),
        Entry::new(
            "export.video_fps",
            "Frame rate: 30 fps, 60 fps",
            Stage::Other,
            plain!(export.video_fps, VideoFps::Fps30, VideoFps::Fps60),
        ),
        Entry::new(
            "export.video_3d",
            "3D",
            Stage::Other,
            plain!(export.video_3d, None, Some(true)),
        ),
        Entry::new(
            "export.video_wave_below",
            "Waveform below",
            Stage::Other,
            plain!(export.video_wave_below, None, Some(false)),
        ),
        Entry::new(
            "export.video_pip",
            "Picture in picture",
            Stage::Other,
            plain!(export.video_pip, None, Some(false)),
        ),
        Entry::new(
            "export.video_formants",
            "Formants",
            Stage::Other,
            plain!(export.video_formants, None, Some(false)),
        ),
        Entry::new(
            "export.video_calls",
            "Call measurements",
            Stage::Other,
            plain!(export.video_calls, None, Some(false)),
        ),
        Entry::new(
            "export.video_codec",
            "Video: H.264, AV1",
            Stage::Other,
            plain!(export.video_codec, VideoCodec::H264, VideoCodec::Av1),
        ),
        Entry::new(
            "export.video_audio_codec",
            "Audio: Auto, AAC, Opus, No audio",
            Stage::Other,
            plain!(
                export.video_audio_codec,
                AudioCodecOption::Auto,
                AudioCodecOption::Opus
            ),
        ),
    ]
}
