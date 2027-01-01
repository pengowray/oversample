//! Microphone / audio-device IPC wire types.

use serde::{Deserialize, Serialize};

/// A contiguous supported configuration range for an input device.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SampleRateRange {
    pub min: u32,
    pub max: u32,
    pub channels: u16,
    /// cpal sample format tag, e.g. "I16", "I24", "I32", "F32".
    pub format: String,
}

/// Rates below this are not real recording rates. Some hosts report a range
/// starting at 1 Hz for a device that converts to any rate.
pub const MIN_LISTED_RATE: u32 = 1000;

/// Rates offered in lists, in this order of preference when a range allows
/// any rate between its ends.
pub const COMMON_RATES: [u32; 7] = [44100, 48000, 96000, 192000, 256000, 384000, 500000];

/// The rates to list for a device: each range's ends and the common rates
/// inside it, lowest first, leaving out anything below [`MIN_LISTED_RATE`].
pub fn listed_rates(ranges: &[SampleRateRange]) -> Vec<u32> {
    let mut rates = std::collections::BTreeSet::new();
    for range in ranges {
        rates.insert(range.min);
        rates.insert(range.max);
        for r in COMMON_RATES {
            if r >= range.min && r <= range.max {
                rates.insert(r);
            }
        }
    }
    rates
        .into_iter()
        .filter(|&r| r >= MIN_LISTED_RATE)
        .collect()
}

/// The rate a mic opens at for a maximum sample rate of `max` (0 = Auto, which
/// gives `None`), given the rates the hardware has (`rates`, from
/// [`DeviceInfo::hardware_rates`]): `max` itself when the hardware has it,
/// otherwise the highest rate below it, otherwise the lowest rate. This is
/// the rule `open_mic` follows on ALSA. `None` too when `rates` is empty.
pub fn rate_used(rates: &[u32], max: u32) -> Option<u32> {
    if max == 0 {
        return None;
    }
    if rates.contains(&max) {
        return Some(max);
    }
    rates
        .iter()
        .copied()
        .filter(|&r| r <= max)
        .max()
        .or_else(|| rates.iter().copied().min())
}

/// Bits per sample and whether the samples are float.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampleDepth {
    pub bits: u16,
    pub is_float: bool,
}

/// One enumerated audio input device.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub name: String,
    pub is_default: bool,
    /// The settings the device can open. A format here is the container the
    /// driver delivers, which may be converted from the hardware's own.
    pub sample_rate_ranges: Vec<SampleRateRange>,
    /// The rates the hardware records at without converting, lowest first.
    /// Empty when they are not known: other hosts (Android's AAudio, for
    /// one) list rates they convert to.
    #[serde(default)]
    pub hardware_rates: Vec<u32>,
    /// The hardware's own sample depth, such as 24-bit for a USB interface
    /// that cpal also offers as I16, I32 and F32. `None` when not known.
    #[serde(default)]
    pub hardware_depth: Option<SampleDepth>,
    /// The device is a USB audio interface (Linux sound cards; false when not
    /// known).
    #[serde(default)]
    pub is_usb: bool,
    /// The maker of a USB device, such as "Roland", when known.
    #[serde(default)]
    pub manufacturer: Option<String>,
    /// For the system default and the sound-server devices on Linux: the
    /// name of the device the sound server records from, such as
    /// "DUO-CAPTURE EX".
    #[serde(default)]
    pub source_name: Option<String>,
    /// Another program has the device open, so it can't be opened now (Linux
    /// sound cards).
    #[serde(default)]
    pub in_use: bool,
}

/// Result of the `mic_list_devices` command.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeviceListResult {
    pub devices: Vec<DeviceInfo>,
    /// Audio host backend: "WASAPI", "Oboe", "CoreAudio", "ALSA", "JACK", etc.
    pub host_name: String,
}

// These mirror the native command structs (snake_case wire keys — Tauri's
// default serde naming). Result types for `mic_open` / `stop_recording` /
// `mic_get_status`.

/// Result of `mic_open`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MicInfo {
    pub device_name: String,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub is_float: bool,
    pub format: String,
    pub supported_sample_rates: Vec<u32>,
    /// Audio host backend name ("Oboe", "WASAPI", "CoreAudio", "ALSA", "JACK", …).
    pub host_name: String,
    /// Channels in each `mic_pull_audio` payload and in recordings: 2 means
    /// interleaved L/R, 1 means mono or a mono mix.
    pub channels: u16,
    /// Channels in the device's widest input setting. Above 2, `channel_pick`
    /// chooses which of them are recorded. 0 when not known.
    #[serde(default)]
    pub device_channels: u16,
    /// The opened device is a USB audio interface (Linux; false when not
    /// known).
    #[serde(default)]
    pub is_usb: bool,
    /// The maker of a USB device, when known.
    #[serde(default)]
    pub manufacturer: Option<String>,
}

/// The mic fields of a recording's GUANO metadata, as the native side writes
/// them into a recording it saves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RecordingMic {
    /// `Oversample|Mic|Interface`: "ALSA", "WASAPI", "USB", "USB (UAC2)", ...
    pub interface: Option<String>,
    /// `Oversample|Mic|Name`, also `Model` for a USB mic. "Internal" for a mic
    /// that is not USB.
    pub name: Option<String>,
    /// `Make`, for a USB mic whose maker is known.
    pub make: Option<String>,
}

/// Sound that is missing from a recording because it never reached the app.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LostSound {
    /// The kind of mic it was lost from.
    pub source: RecordingSource,
    /// About how many seconds are missing. They are cut out of the recording.
    pub secs: f64,
    /// The mic had stopped sending sound before the recording was stopped.
    pub mic_stopped: bool,
}

/// Result of `stop_recording` (metadata only).
///
/// A "To memory" recording is not written to disk: `saved_path` and
/// `filename` are empty, `has_memory_samples` is set, and the frontend fetches
/// the audio as raw f32 bytes via the `mic_take_recorded_samples` command (an
/// ArrayBuffer) rather than receiving it inline as a JSON array of floats.
/// Those samples are interleaved L/R when `channels` is 2.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RecordingResult {
    /// The saved file's name. Empty when nothing was saved.
    pub filename: String,
    /// Where the file was saved: a path, or `shared://recording` for Android
    /// shared storage. Empty when nothing was saved.
    pub saved_path: String,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub is_float: bool,
    pub duration_secs: f64,
    /// Length of the recording in frames (one sample per channel). Not a `usize`:
    /// that is 32 bits in the page, where a larger number fails the whole result.
    pub num_samples: u64,
    pub channels: u16,
    /// True when the native side has stashed to-memory samples for pickup via
    /// `mic_take_recorded_samples`.
    pub has_memory_samples: bool,
    /// Size of the saved file. 0 when nothing was saved. Over 4 GB for a long
    /// recording, so not a `usize` either.
    pub file_size_bytes: u64,
    /// The mic fields the native side puts in the GUANO metadata of a file it
    /// saves, so a recording the frontend saves later gets the same ones.
    #[serde(default)]
    pub mic: Option<RecordingMic>,
    /// Frames of pre-roll at the start of the recording (audio from before
    /// Record was pressed).
    #[serde(default)]
    pub preroll_frames: usize,
    /// Set for a recording whose copy in shared storage is hidden: the native
    /// side's own copy, for `shared_copy_is_visible`.
    #[serde(default)]
    pub kept_part: Option<String>,
    #[serde(default)]
    pub lost: Option<LostSound>,
}

/// Result of `mic_get_status`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MicStatus {
    pub is_open: bool,
    pub is_recording: bool,
    pub is_streaming: bool,
    pub samples_recorded: usize,
    pub sample_rate: u32,
    /// Effective bit depth auto-detected from the live i32 sample stream (unused
    /// LSBs imply the real depth, e.g. a 24-bit interface in a 32-bit container).
    /// `None` until enough signal has been seen, or for non-i32 streams.
    #[serde(default)]
    pub effective_bits: Option<u16>,
}

// Arg structs (camelCase wire keys; Tauri maps them onto the snake_case command
// params). Optional fields are omitted from the wire when None, matching the
// previous "set only if present" behaviour.

/// Args for `mic_open` (cpal).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MicOpenArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_sample_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bit_depth: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    /// For a device with more than 2 channels: the channels to record,
    /// 0-based, a pair (stereo) or one (mono). Empty or out of range means
    /// channels 1 and 2 in stereo. Ignored for devices with 1 or 2 channels,
    /// which follow `channels`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_pick: Option<Vec<u32>>,
    /// Record the picked pair averaged into one channel.
    #[serde(default)]
    pub channel_pick_averaged: bool,
}

/// Args for `mic_start_recording` / `usb_start_recording`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartRecordingArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_fd: Option<i32>,
    pub enable_recovery: bool,
    /// "To memory": the recording stays in memory and no file is written at
    /// stop. The frontend sends `enable_recovery: false` with it.
    #[serde(default)]
    pub to_memory: bool,
    /// Per-device bit-depth override: force the recording to this effective depth
    /// (12/16/24/32) instead of the auto-detected one. `None` = Auto.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force_bits: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mic_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mic_make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    pub app_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc_latitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc_longitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc_elevation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc_accuracy: Option<f64>,
    /// Pre-roll length (samples) to seed from the native listening ring into the
    /// start of the recording, so a long-press capture includes the preceding
    /// audio written linearly to disk. `None`/0 = no pre-roll.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preroll_samples: Option<u32>,
}

/// Answer of `mic_start_recording` and `usb_start_recording`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RecordingStarted {
    /// The place of the recording's first frame (pre-roll included) among the
    /// frames queued for the page (`mic_pull_audio`) since the mic opened,
    /// counted from 0. One frame is one sample per channel. `None` when the
    /// native side does not say.
    #[serde(default)]
    pub first_frame: Option<u64>,
}

/// The native mic that records: one opened with cpal, or a USB mic that the app
/// reads by itself (Android).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingSource {
    Cpal,
    Usb,
}

/// The error of `stop_recording` for a recording that the mic gave no sound for. The native
/// side keeps no file of it.
pub const NO_SAMPLES: &str = "No samples recorded";

/// The `args` of `stop_recording`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopRecordingArgs {
    pub source: RecordingSource,
    /// The recording's file in Android's shared storage is hidden until
    /// `finalizeRecordingEntry` (Android 10 or later).
    pub shared_hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc_latitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc_longitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc_elevation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc_accuracy: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    pub app_version: String,
}

/// Args for `mic_set_listening`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SetListeningArgs {
    pub listening: bool,
}

/// One entry from `mic_recover_recordings` — a crashed-session recording found on
/// disk and recoverable.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RecoveredRecording {
    pub path: String,
    pub filename: String,
    pub had_sidecar: bool,
    pub sample_count: u64,
    pub sample_rate: u32,
    pub duration_secs: f64,
    pub file_size_bytes: u64,
}

/// Where new recordings are saved on the desktop. Result of
/// `recording_folder_get`, `recording_folder_choose` and
/// `recording_folder_reset`. On Android it is the app data folder's
/// `recordings/`, which is used only when shared storage is not.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RecordingFolder {
    /// The folder the next recording is saved in.
    pub path: String,
    /// `path` with the home folder written as `~` (not on Windows), for a
    /// one-line display.
    pub short_path: String,
    /// The folder used when the user has not chosen one: the Music folder's
    /// `Oversample`, or the app data folder's `recordings/` when there is no
    /// usable Music folder.
    pub default_path: String,
    /// The user chose a folder (it may not be usable now; see `unusable_custom`).
    pub is_custom: bool,
    /// The folder the user chose, when it can't be used now, so `path` is the
    /// default folder instead.
    pub unusable_custom: Option<String>,
    /// No usable Music folder: the default folder is the app data folder.
    pub music_missing: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_used_follows_the_hardware_rates() {
        let rates = [44100, 48000, 96000, 192000];
        assert_eq!(rate_used(&rates, 0), None);
        assert_eq!(rate_used(&rates, 96000), Some(96000));
        assert_eq!(rate_used(&rates, 384000), Some(192000));
        assert_eq!(rate_used(&rates, 50000), Some(48000));
        assert_eq!(rate_used(&rates, 22050), Some(44100));
        assert_eq!(rate_used(&[48000], 384000), Some(48000));
        assert_eq!(rate_used(&[48000], 44100), Some(48000));
        assert_eq!(rate_used(&[], 48000), None);
    }

    #[test]
    fn recording_started_without_a_first_frame_parses() {
        let r: RecordingStarted = serde_json::from_str("{}").unwrap();
        assert_eq!(r.first_frame, None);
        let r: RecordingStarted = serde_json::from_str(r#"{"first_frame":96000}"#).unwrap();
        assert_eq!(r.first_frame, Some(96_000));
    }

    #[test]
    fn device_info_without_hardware_fields_parses() {
        let json = r#"{"name":"Mic","is_default":true,"sample_rate_ranges":[
            {"min":48000,"max":48000,"channels":2,"format":"I16"}]}"#;
        let d: DeviceInfo = serde_json::from_str(json).unwrap();
        assert!(d.hardware_rates.is_empty());
        assert_eq!(d.hardware_depth, None);
        assert!(!d.is_usb);
        assert!(!d.in_use);
    }

    #[test]
    fn device_info_hardware_fields_round_trip() {
        let d = DeviceInfo {
            name: "DUO-CAPTURE EX".into(),
            is_default: false,
            sample_rate_ranges: Vec::new(),
            hardware_rates: vec![48000],
            hardware_depth: Some(SampleDepth {
                bits: 24,
                is_float: false,
            }),
            is_usb: true,
            manufacturer: Some("Roland".into()),
            source_name: None,
            in_use: true,
        };
        let json = serde_json::to_string(&d).unwrap();
        let back: DeviceInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(back.hardware_rates, vec![48000]);
        assert_eq!(back.hardware_depth, d.hardware_depth);
        assert!(back.in_use);
    }
}
