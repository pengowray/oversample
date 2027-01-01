use crate::annotations::AnnotationKind;
use crate::annotations::{AnnotationId, AnnotationStore, FileIdentity};
use crate::audio::source::ChannelView;
use crate::canvas::flow::FlowAlgo;
use crate::canvas::spectrogram_renderer::Colormap;
use crate::classifier::{Method, MethodFacts};
use crate::dsp::filters::BandMode;
use crate::dsp::pitch_shift::PitchFactor;
use crate::file_status::FileStatus;
use crate::types::{AudioData, PreviewImage, SpectrogramData};
use leptos::prelude::*;
use reactive_stores::Store;
use std::collections::VecDeque;

/// Hash data extracted from an XC sidecar JSON file.
///
/// Canonical definition lives in the dependency-light `oversample-ipc` crate
/// (shared with `xc-lib` and the Tauri backend); re-exported here so existing
/// `crate::state::SidecarHashes` references keep working.
pub use oversample_ipc::SidecarHashes;

/// The user's per-file bandpass-EQ settings (the multi-band filter curve + the
/// user's manual bandpass), part of the per-file denoise bucket. `bandpass_mode`
/// is the USER's bandpass; HFR's transient bandpass lives on the live
/// `filter.bandpass_mode` while HFR is on, so the orientation is handled in
/// `setting_table::file_fields` (like the gain off/hfr orientation).
#[derive(Clone, Debug, PartialEq)]
pub struct FilterSettings {
    pub enabled: bool,
    pub band_mode: BandMode,
    pub freq_low: f64,
    pub freq_high: f64,
    pub db_below: f64,
    pub db_selected: f64,
    pub db_harmonics: f64,
    pub db_above: f64,
    pub quality: FilterQuality,
    pub bandpass_range: BandpassRange,
    /// The user's MANUAL bandpass (the HFR-off value). When HFR is on, the live
    /// `filter.bandpass_mode` holds HFR's transient bandpass and this is sourced
    /// from the focus_stack's stashed value — see `setting_table::file_fields`.
    pub bandpass_mode: BandpassMode,
}

impl Default for FilterSettings {
    fn default() -> Self {
        // Mostly mirrors the global FilterState defaults in `AppState::new()`,
        // EXCEPT bandpass_mode: a fresh file starts with no user bandpass (Off),
        // not the global Auto.
        Self {
            enabled: false,
            band_mode: BandMode::ThreeBand,
            freq_low: 20_000.0,
            freq_high: 60_000.0,
            db_below: -60.0,
            db_selected: 0.0,
            db_harmonics: -30.0,
            db_above: -60.0,
            quality: FilterQuality::Spectral,
            bandpass_range: BandpassRange::FollowFocus,
            bandpass_mode: BandpassMode::Off,
        }
    }
}

/// Per-file settings that persist when switching between files.
/// gain + denoise (notch / spectral-sub / EQ) follow the SEQUENTIAL group
/// (same mic/session) — see the cross-file state-scoping model.
#[derive(Clone, Debug)]
pub struct FileSettings {
    pub gain_mode: GainMode,
    /// FIXED orientation: the HFR-OFF gain (always), read and written through
    /// the table entry `hear.gain.db_hfr_off`.
    pub gain_db: f64,
    /// FIXED orientation: the HFR-ON gain (always). The live signals
    /// `gain.db`/`gain.db_stash` hold active/inactive; these store off/hfr.
    pub gain_db_stash: f64,
    pub notch_enabled: bool,
    pub notch_bands: Vec<crate::dsp::notch::NoiseBand>,
    pub notch_profile_name: String,
    pub noise_reduce_enabled: bool,
    pub noise_reduce_strength: f64,
    pub noise_reduce_floor: Option<crate::dsp::spectral_sub::NoiseFloor>,
    /// Bandpass-EQ curve (denoise). See `FilterSettings`.
    pub filter: FilterSettings,
}

impl FileSettings {
    /// The app's per-file gain, noise and band-pass settings, read through
    /// the setting table: `setting_table::file_fields` lists each field and
    /// the table entry that reads it. The two gains are read as the gain with
    /// HFR off and the gain with HFR on, whichever HFR state is in force.
    /// With HFR on, the file's own PASS is the PASS that HFR returns to.
    pub fn from_state(state: &AppState) -> Self {
        crate::setting_table::file_fields::read_all(*state)
    }

    /// Writes every field to the app through the setting table
    /// (`setting_table::file_fields`), also the fields whose value the app
    /// already holds.
    pub fn apply_to_state(&self, state: &AppState) {
        crate::setting_table::file_fields::write_all(self, *state)
    }
}

impl FileSettings {
    /// Copy the gain fields from `other` and leave the rest
    /// (`scope::Setting::Gain`).
    pub fn set_gain_from(&mut self, other: &FileSettings) {
        self.gain_mode = other.gain_mode;
        self.gain_db = other.gain_db;
        self.gain_db_stash = other.gain_db_stash;
    }

    /// Copy the notch, noise-reduction and bandpass-EQ fields from `other` and
    /// leave the gain (`scope::Setting::NoiseFilters`).
    pub fn set_noise_filters_from(&mut self, other: &FileSettings) {
        *self = FileSettings {
            gain_mode: self.gain_mode,
            gain_db: self.gain_db,
            gain_db_stash: self.gain_db_stash,
            ..other.clone()
        };
    }
}

impl Default for FileSettings {
    fn default() -> Self {
        Self {
            gain_mode: GainMode::Off,
            gain_db: 0.0,
            gain_db_stash: 0.0,
            notch_enabled: false,
            notch_bands: Vec::new(),
            notch_profile_name: String::new(),
            noise_reduce_enabled: false,
            noise_reduce_strength: 1.0,
            noise_reduce_floor: None,
            filter: FilterSettings::default(),
        }
    }
}

/// Horizontal viewport position for a file. A VIEWPORT setting: shared across the
/// MULTITRACK group (switch channels → stay at the same place / zoom).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewPos {
    pub scroll_offset: f64,
    pub zoom_level: f64,
}

/// A file's frequency-focus selections (the focus-stack's per-file half). PerFile,
/// shares None — each recording keeps its own focus; the HFR on/off mode and its
/// saved playback/bandpass live globally on the focus_stack and are not snapshotted.
#[derive(Clone, Debug)]
pub struct FocusSnapshot {
    pub user_range: crate::focus_stack::FocusRange,
    pub overrides: Vec<crate::focus_stack::FocusLayer>,
    pub before_peak: Option<crate::focus_stack::BeforePeak>,
}

/// Per-file scope state held in a side-table keyed by the stable `LoadedFile.id`,
/// so we don't thread it through the ~12 `LoadedFile` constructors. `None` for a
/// field means "never set for this file" → use the current/default value.
#[derive(Clone, Debug, Default)]
pub struct PerFileScope {
    pub view: Option<ViewPos>,
    pub focus: Option<FocusSnapshot>,
    /// The file's Back/Forward history. Empty for a file not shown yet.
    pub history: ViewHistory,
    /// The file's bookmarks.
    pub bookmarks: Vec<Bookmark>,
    /// The file's selection (`interaction.selection`). None for a file not
    /// shown yet, and for a file left with nothing selected.
    pub selection: Option<Selection>,
}

/// The Back/Forward history of view positions (`viewmode.nav_history` and
/// `viewmode.nav_index`) as stored for a file that is not the open one.
#[derive(Clone, Debug, Default)]
pub struct ViewHistory {
    pub entries: VecDeque<NavEntry>,
    pub index: usize,
}

thread_local! {
    /// Monotonic source of stable per-file ids. Starts at 1 so 0 can be a
    /// sentinel if ever needed. Never reused, so a removed file's id can't
    /// collide with a later one (WASM is single-threaded, so a plain Cell
    /// is sufficient).
    static NEXT_FILE_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// Mint a fresh, process-unique stable id for a `LoadedFile`. Used as the
/// annotation-store key so annotations track their file across list
/// reordering and removal. Call once per `LoadedFile` at construction.
pub fn next_file_id() -> u64 {
    NEXT_FILE_ID.with(|c| {
        let id = c.get();
        c.set(id.wrapping_add(1));
        id
    })
}

#[derive(Clone, Debug)]
pub struct LoadedFile {
    /// Stable, process-unique id (minted via `next_file_id()` at
    /// construction). Used as the annotation-store key so annotations stay
    /// bound to this exact file regardless of its position in `files`.
    pub id: u64,
    pub name: String,
    pub audio: AudioData,
    pub spectrogram: SpectrogramData,
    pub preview: Option<PreviewImage>,
    /// Higher-resolution overview image computed after full spectrogram is ready.
    /// Falls back to `preview` when not yet available.
    pub overview_image: Option<PreviewImage>,
    /// The site this file was loaded from (Xeno-canto, iNaturalist, Wikimedia
    /// Commons, ...) with the label/value metadata it gave. `None` for local
    /// files, recordings, and demos that have no metadata sidecar.
    pub site_metadata: Option<crate::source_site::SiteMetadata>,
    /// Whether `site_metadata` says the audio is a heterodyne bat detector's
    /// output (`crate::heterodyne::file_hint`). Computed when the file is
    /// built, since the file list rebuilds every row on any file change.
    /// `site_metadata` does not change after that, except that a synthetic sound can
    /// get its species' names. The time expansion changes when the user corrects it,
    /// and `crate::te_correction` recomputes this.
    pub heterodyne_hint: Option<crate::heterodyne::HeterodyneHint>,
    /// Whether the file's sample rate is too low for the echolocation calls
    /// of the species it is labelled with (`crate::species_check::file_finding`).
    /// Computed when the file is built and when its time expansion is
    /// corrected, like `heterodyne_hint`.
    pub species_range: Option<crate::species_check::SpeciesRangeFinding>,
    /// Hash data from XC sidecar (for verification against computed identity).
    pub xc_hashes: Option<SidecarHashes>,
    /// Loaded from the bat-demo-sounds archive (not directly from XC or user's disk).
    pub is_demo: bool,
    /// A saved file, a recording that is not saved, or the mic.
    pub status: FileStatus,
    /// Per-file gain and noise filter settings.
    pub settings: FileSettings,
    /// Insertion order (index at time of push).
    pub add_order: usize,
    /// File.lastModified timestamp from the File API (ms since epoch), if available.
    pub last_modified_ms: Option<f64>,
    /// Where in an Australian Acoustic Observatory recording this file came
    /// from, for a clip opened from an A2O link. Gives the clip its start
    /// time and lets the audio before and after it be fetched.
    pub origin_clip: Option<crate::a2o::ClipRef>,
    /// Multi-layered file identity for annotation matching. Computed progressively after load.
    pub identity: Option<FileIdentity>,
    /// File handle for on-demand range reading (Layer 3/4 hash computation).
    pub file_handle: Option<crate::audio::streaming_source::FileHandle>,
    /// Cached peak level (dBFS) of first 30s. None = not yet computed (e.g. streaming still loading).
    pub cached_peak_db: Option<f64>,
    /// Cached peak level (dBFS) of entire file. None = not yet computed.
    pub cached_full_peak_db: Option<f64>,
    /// The file was closed, and Undo can still bring it back. The file list shows it as
    /// "Closed ...", and everything else that lists or counts files leaves it out.
    pub closing: Option<crate::closing::Closing>,
    /// Read-only mode: annotations are ephemeral, no auto-save to central store or sidecar.
    pub read_only: bool,
    /// A file-adjacent .batm sidecar existed when this file was loaded.
    /// When true, auto-save updates the sidecar alongside the central store.
    pub had_sidecar: bool,
    /// Desktop: the folder's `.oversample` says `annotations = "beside"`, so
    /// the .batm beside the recording is the only copy of its annotations
    /// (none in the app's folder, none in Google Drive).
    pub beside_only: bool,
    /// The hashes and size in the annotations read from disk for this file,
    /// as they were saved (`file_identity::remember_saved_hashes`). The Info
    /// panel compares the file's computed hashes with these.
    pub saved_hashes: Option<SidecarHashes>,
    /// A handle for reading the file's bytes again to compute its hashes,
    /// for a file that was decoded into memory. `file_handle` is not used
    /// for this: a file that has one is taken to be read from its file as
    /// it plays.
    pub hash_source: Option<crate::audio::streaming_source::FileHandle>,
    /// WAV cue-point markers parsed from the file (read-only display).
    pub wav_markers: Vec<crate::types::WavMarker>,
    /// Loading entry ID while this file is still loading (for inline progress display).
    /// Set when the file is pushed to `files`, cleared by `loading_done`.
    pub loading_id: Option<u64>,
    /// Per-file vertical zoom: lower frequency bound in Hz. `None` = default (0 Hz).
    /// Persisted so switching between files restores each file's view.
    pub min_display_freq: Option<f64>,
    /// Per-file vertical zoom: upper frequency bound in Hz. `None` = default (Nyquist).
    pub max_display_freq: Option<f64>,
    /// The time-expansion correction made when the file was opened: from its
    /// own metadata (GUANO's TE field, a Wildlife Acoustics `wamd` chunk) or
    /// from the site it came from (Wikimedia Commons, Find recordings). `None`
    /// for a file opened at the rate its header states. The user can remove
    /// it in the Info panel and apply it again ([`crate::te_correction`]).
    /// It is made again each time the file is opened, so annotation files
    /// use the seconds and Hz of this correction.
    pub opened_time_expansion: Option<crate::types::TimeExpansion>,
    /// Whether HFR was on when the user last pressed a button in the Info
    /// panel that corrects the file for time expansion. When the user then
    /// removes that correction, HFR is turned off again if it was off at the
    /// press and was turned on while this file was current
    /// ([`crate::te_correction::set_time_expansion`]). `None` when there is
    /// no such press to undo.
    pub hfr_on_at_correction: Option<bool>,
    /// A time expansion factor that the Recordings library guessed for the file
    /// (its entry's method label ends with "?"). The file opens at the rate its
    /// header states, and the Info panel offers the correction
    /// ([`crate::rate_notes`]). Only for this session: not saved.
    pub suggested_time_expansion: Option<f64>,
    /// The settings of the take this file belongs to, from its TASCAM X8
    /// project file (a `.bin` file beside the audio file). Read each time the
    /// file is opened (`file_sidebar::open_files`): not saved.
    pub x8_project: Option<oversample_core::audio::x8_project::X8Project>,
}

/// The file with the id `id` in a list of files.
pub fn file_with_id(files: &[LoadedFile], id: u64) -> Option<&LoadedFile> {
    files.iter().find(|f| f.id == id)
}

impl LoadedFile {
    /// A file with a new id, before anything else is known about it but its metadata,
    /// which says when the file is a synthetic sound. The caller
    /// sets `add_order` when it adds the file to the list.
    pub fn new(
        name: String,
        audio: AudioData,
        spectrogram: SpectrogramData,
        status: FileStatus,
    ) -> Self {
        let site_metadata = crate::synth_file::site_metadata(audio.metadata.guano.as_ref());
        Self {
            id: next_file_id(),
            name,
            audio,
            spectrogram,
            preview: None,
            overview_image: None,
            site_metadata,
            heterodyne_hint: None,
            species_range: None,
            xc_hashes: None,
            is_demo: false,
            status,
            settings: FileSettings::default(),
            add_order: 0,
            last_modified_ms: None,
            origin_clip: None,
            identity: None,
            file_handle: None,
            cached_peak_db: None,
            cached_full_peak_db: None,
            closing: None,
            read_only: false,
            had_sidecar: false,
            beside_only: false,
            saved_hashes: None,
            hash_source: None,
            wav_markers: Vec::new(),
            loading_id: None,
            min_display_freq: None,
            max_display_freq: None,
            opened_time_expansion: None,
            hfr_on_at_correction: None,
            suggested_time_expansion: None,
            x8_project: None,
        }
    }

    /// Seconds from the start of the recording that `preview` shows, when
    /// that is not the whole file: a streamed file's preview is made from
    /// the part held in memory, its first 30 s or so. `None` for a file
    /// held in memory.
    pub fn preview_secs(&self) -> Option<f64> {
        (!self.audio.source.is_fully_loaded())
            .then(|| self.audio.samples.len() as f64 / self.audio.sample_rate.max(1) as f64)
    }

    /// The file's full path on this computer, when it has one: a recording
    /// saved by the native app, or a file opened from disk there. `None` in
    /// the browser and for an Android content:// file.
    pub fn disk_path(&self) -> Option<&str> {
        use crate::audio::streaming_source::FileHandle;
        [&self.file_handle, &self.hash_source]
            .into_iter()
            .flatten()
            .find_map(|h| match h {
                FileHandle::TauriPath(p) => Some(p.as_str()),
                _ => None,
            })
            .filter(|p| !p.is_empty() && !p.contains("://"))
    }

    /// The recording's path that "Save .batm" saves beside: the path it was
    /// opened from, or where the desktop app saved it. Where the Android app
    /// saved it is left out: later auto-saves there don't update a .batm.
    pub fn batm_beside(&self) -> Option<String> {
        self.identity
            .as_ref()
            .and_then(|id| id.file_path.clone())
            .or_else(|| {
                let path = self.disk_path()?;
                (!crate::cloud::store::android_app()).then(|| path.to_string())
            })
    }

    /// The site this file was loaded from, when it came from one.
    pub fn site(&self) -> Option<&crate::source_site::SourceSite> {
        self.site_metadata.as_ref().map(|m| &m.site)
    }

    /// Get the recording start time as milliseconds since Unix epoch, if available.
    ///
    /// Sources (in priority order):
    /// 1. GUANO "Timestamp" field (ISO 8601) — actual recording start
    /// 2. `last_modified_ms` from the File API — file modification time as fallback,
    ///    adjusted backwards by the file duration to approximate recording start
    pub fn recording_start_epoch_ms(&self) -> Option<f64> {
        self.recording_start_info().map(|(ms, _)| ms)
    }

    /// Get the recording start time and its source description.
    ///
    /// Returns `(epoch_ms, source_label)` where `source_label` describes the
    /// origin: "GUANO Timestamp" or "File modified date (approx.)".
    pub fn recording_start_info(&self) -> Option<(f64, &'static str)> {
        // An A2O clip: the recording's start plus the clip's offset in it.
        if let Some(clip) = &self.origin_clip {
            return Some((clip.start_ms(), "A2O recording time"));
        }
        // Try GUANO Timestamp first
        if let Some(ref guano) = self.audio.metadata.guano {
            if let Some((_, ts)) = guano.fields.iter().find(|(k, _)| k == "Timestamp") {
                if let Some(epoch) = parse_iso8601_to_epoch_ms(ts) {
                    return Some((epoch, "GUANO Timestamp"));
                }
            }
        }
        // Fallback: file last-modified minus duration ≈ recording start
        self.last_modified_ms.map(|lm| {
            (
                lm - self.audio.duration_secs * 1000.0,
                "File modified date (approx.)",
            )
        })
    }
}

/// Parse a subset of ISO 8601 timestamps to epoch milliseconds.
/// Handles formats like "2023-07-15T22:30:45", "2023-07-15T22:30:45Z",
/// "2023-07-15T22:30:45.123+02:00", "2023-07-15T22:30:45-05:00".
fn parse_iso8601_to_epoch_ms(s: &str) -> Option<f64> {
    // Use js_sys::Date.parse() which handles ISO 8601 natively
    let ms = js_sys::Date::parse(s);
    if ms.is_nan() {
        None
    } else {
        Some(ms)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Selection {
    pub time_start: f64,
    pub time_end: f64,
    /// None means no frequency constraint (time-only selection).
    pub freq_low: Option<f64>,
    /// None means no frequency constraint (time-only selection).
    pub freq_high: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlaybackMode {
    Normal,
    Heterodyne,
    TimeExpansion,
    PitchShift,
    ZeroCrossing,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ExportFormat {
    #[default]
    Wav,
    Mp4,
}

/// Sample format of exported WAV files. Processing (gain, filters, heterodyne,
/// pitch shift) makes new samples, so the user picks by what the file is for.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum WavExportDepth {
    /// The file's own depth: an unprocessed export is sample-for-sample.
    #[default]
    SameAsFile,
    /// 16-bit PCM: enough for listening, and the smallest file.
    Pcm16,
    /// 32-bit float: keeps everything processing produced, including peaks
    /// above full scale, for further processing.
    Float32,
}

impl WavExportDepth {
    pub fn key(self) -> &'static str {
        match self {
            Self::SameAsFile => "same",
            Self::Pcm16 => "16",
            Self::Float32 => "float",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s {
            "16" => Self::Pcm16,
            "float" => Self::Float32,
            _ => Self::SameAsFile,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum VideoResolution {
    #[default]
    Hd720,
    Hd1080,
    MatchCanvas,
}

impl VideoResolution {
    pub fn dimensions(self, canvas_w: u32, canvas_h: u32) -> (u32, u32) {
        match self {
            Self::Hd720 => (1280, 720),
            Self::Hd1080 => (1920, 1080),
            Self::MatchCanvas => (canvas_w, canvas_h),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hd720 => "720p",
            Self::Hd1080 => "1080p",
            Self::MatchCanvas => "Match canvas",
        }
    }
}

/// Frames per second of an MP4 export.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum VideoFps {
    #[default]
    Fps30,
    Fps60,
}

impl VideoFps {
    pub fn per_second(self) -> f64 {
        match self {
            Self::Fps30 => 30.0,
            Self::Fps60 => 60.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum VideoCodec {
    #[default]
    H264,
    Av1,
}

impl VideoCodec {
    pub fn label(self) -> &'static str {
        match self {
            Self::H264 => "H.264",
            Self::Av1 => "AV1",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum AudioCodecOption {
    /// Automatically pick the best available codec (AAC preferred, then Opus).
    #[default]
    Auto,
    /// Force AAC audio.
    Aac,
    /// Force Opus audio.
    Opus,
    /// No audio track in the exported video.
    NoAudio,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum VideoViewMode {
    /// Keep the spectrogram static, only move the playhead line.
    #[default]
    StaticPlayhead,
    /// Scroll the spectrogram so the playhead stays near the left quarter.
    ScrollingView,
}

/// The frequencies an MP4 export's picture shows, the Export panel's
/// "Frequency range" choice. `video_export::picture_freq_range` gives the
/// range for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VideoFreqRange {
    /// What the spectrogram shows now.
    #[default]
    View,
    /// From the view's bottom up to the top of a 1:1 video's sound
    /// (`video_export::crop_hz`).
    Sound,
    /// The selection's or annotation's low to high frequency.
    Selection,
    /// 0 Hz to the selection's or annotation's high frequency.
    SelectionTop,
}

impl VideoFreqRange {
    pub const ALL: [VideoFreqRange; 4] = [
        VideoFreqRange::View,
        VideoFreqRange::Sound,
        VideoFreqRange::Selection,
        VideoFreqRange::SelectionTop,
    ];

    /// The choice as it is saved in the browser, and the option's value.
    pub fn key(self) -> &'static str {
        match self {
            VideoFreqRange::View => "view",
            VideoFreqRange::Sound => "sound",
            VideoFreqRange::Selection => "selection",
            VideoFreqRange::SelectionTop => "selection-top",
        }
    }

    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|c| c.key() == key)
            .unwrap_or_default()
    }

    /// The saved choice: the "Frequency range" setting, or for someone who
    /// only ever had the older "Crop picture at 24 kHz" checkbox, "Up to
    /// 24 kHz" when they had stored it as on. That checkbox was on by default
    /// without storing anything, so an unset value gives the new default.
    pub fn saved() -> Self {
        match crate::settings::get_raw(crate::settings::keys::EXPORT_VIDEO_FREQ_RANGE) {
            Some(key) => Self::from_key(&key),
            None => Self::migrated(crate::settings::get_raw(
                crate::settings::keys::EXPORT_VIDEO_CROP,
            )),
        }
    }

    /// The choice for the old checkbox's stored value.
    fn migrated(old_crop: Option<String>) -> Self {
        if old_crop.as_deref() == Some("true") {
            VideoFreqRange::Sound
        } else {
            VideoFreqRange::View
        }
    }
}

/// Which of the file's annotations an MP4 export draws.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum VideoAnnotations {
    None,
    #[default]
    All,
    /// Only annotations with this tag, as stored (`call`, `species=...`).
    Tag(String),
}

impl VideoAnnotations {
    /// The choice as it is saved in the browser: `none`, `all` or
    /// `tag:<stored tag>`. Also the Export panel's option values.
    pub fn key(&self) -> String {
        match self {
            VideoAnnotations::None => "none".to_string(),
            VideoAnnotations::All => "all".to_string(),
            VideoAnnotations::Tag(tag) => format!("tag:{tag}"),
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key.strip_prefix("tag:") {
            Some(tag) => VideoAnnotations::Tag(tag.to_string()),
            None if key == "none" => VideoAnnotations::None,
            None => VideoAnnotations::All,
        }
    }

    /// True when the export draws an annotation that has `tags`.
    pub fn shows(&self, tags: &[String]) -> bool {
        match self {
            VideoAnnotations::None => false,
            VideoAnnotations::All => true,
            VideoAnnotations::Tag(tag) => tags.contains(tag),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum SpectrogramDisplay {
    #[default]
    FlowOptical,
    PhaseCoherence,
    FlowCentroid,
    FlowGradient,
    Phase,
}

impl SpectrogramDisplay {
    pub fn flow_algo(self) -> FlowAlgo {
        match self {
            Self::FlowOptical => FlowAlgo::Optical,
            Self::PhaseCoherence => FlowAlgo::PhaseCoherence,
            Self::FlowCentroid => FlowAlgo::Centroid,
            Self::FlowGradient => FlowAlgo::Gradient,
            Self::Phase => FlowAlgo::Phase,
        }
    }
}

// FlowColorScheme is defined in oversample-core and re-exported here for backward compatibility.
pub use oversample_core::types::FlowColorScheme;

// Resonator layout lives in the DSP crate — it needs to be the same type used
// by compute_resonator_columns. Re-exported so UI code can reference it via
// `crate::state::ResonatorLayout`.
pub use oversample_core::dsp::resonators::ResonatorLayout;
// Per-bin alpha schedule (ConstBandwidth vs ConstQ) — same crate type used by
// compute_resonator_columns; re-exported so UI code can reference it via
// `crate::state::ResonatorAlphaMode`.
pub use oversample_core::dsp::resonators::ResonatorAlphaMode;
// FFT-steered hybrid post-processing (Off / Clean / Adaptive).
pub use oversample_core::dsp::resonators::ResonatorHybridMode;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum RightSidebarTab {
    #[default]
    Metadata,
    Selection,
    Export,
    Psd,
    StereoImage,
    Voice,
    Analysis,
    CallDetection,
    LatentSpace,
    LiveExplorer,
    BatBook,
    DebugLog,
}

impl RightSidebarTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Metadata => "Info",
            Self::Selection => "Annotations",
            Self::Export => "Export",
            Self::Psd => "Power spectrum",
            Self::StereoImage => "Stereo image",
            Self::Voice => "Voice (beta)",
            Self::Analysis => "Data analysis",
            Self::CallDetection => "Calls",
            Self::LatentSpace => "Latent space (beta)",
            Self::LiveExplorer => "Live explorer (beta)",
            Self::BatBook => "Bat book",
            Self::DebugLog => "Debug Log",
        }
    }

    /// Menu order.
    pub const ALL: &'static [RightSidebarTab] = &[
        Self::Metadata,
        Self::Selection,
        Self::Psd,
        Self::StereoImage,
        Self::Voice,
        Self::CallDetection,
        Self::Analysis,
        Self::LatentSpace,
        Self::LiveExplorer,
        Self::BatBook,
        Self::Export,
        Self::DebugLog,
    ];
}

/// Snap policy for drags in "Fine output adjustment" (`components/fine_output/`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum OutputSnap {
    /// Continuous — factor at 0.1 resolution, carrier at 100 Hz.
    #[default]
    Free,
    /// Powers of 2 + 10 for divide; multiples of 5 kHz for carrier.
    Standard,
    /// Powers of 2 only — preserves pitch-class / musical intervals.
    EqualChroma,
}

/// How the Info / Metadata panel renders values.
///
/// - `Formatted` pretty-prints JSON blobs, localizes dates (with a
///   humanized "X ago" hint), and shows temperatures with their °F
///   conversion in brackets.
/// - `Original` shows the raw value exactly as it appeared in the file.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum MetadataView {
    #[default]
    Formatted,
    Original,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum FilterQuality {
    #[default]
    Fast,
    Spectral,
}

// ── New enums ────────────────────────────────────────────────────────────────

/// Bandpass filter mode: Auto (from BandFF), Off, or On (manual).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum BandpassMode {
    #[default]
    Auto,
    Off,
    On,
}

/// Whether the bandpass frequency range follows the Focus or is locked
/// to an independent range that doesn't track the focus.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum BandpassRange {
    #[default]
    FollowFocus,
    Locked,
    /// Bands that move with the formants (`crate::formant_pass`).
    Formants,
}

/// Which spectrogram overlay handle is being dragged / hovered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpectrogramHandle {
    BandFfUpper,  // BandFF upper boundary
    BandFfLower,  // BandFF lower boundary
    BandFfMiddle, // BandFF midpoint (transpose whole range)
    HetCenter,    // HET center freq
    HetBandUpper, // HET upper band edge
    HetBandLower, // HET lower band edge
    /// An edge of the HET comb's bands, `index` (1 or more) bands above the
    /// lowest edge, which is at `lowest_hz`. Dragging it changes the width of
    /// the bands.
    HetCombEdge {
        lowest_hz: f64,
        index: u32,
    },
    /// The lowest edge of the comb's bands, or the middle of a band. Dragging
    /// it moves all the bands. It is `above_edge_hz` above the low edge of
    /// its band.
    HetCombMove {
        above_edge_hz: f64,
    },
}

impl SpectrogramHandle {
    /// A handle of the HFR band.
    pub fn is_band_ff(self) -> bool {
        matches!(
            self,
            Self::BandFfUpper | Self::BandFfLower | Self::BandFfMiddle
        )
    }
}

/// How the Play button initiates playback.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum PlayStartMode {
    #[default]
    Auto, // automatically choose: Selected > FromHere > All
    All,      // play from start of file
    FromHere, // play from current scroll position
    Selected, // play selection (falls back to All if no selection)
}

impl PlayStartMode {
    /// Whether this mode uses "from-here" scrolling (negative scroll allowed, "here" marker shown).
    pub fn uses_from_here(&self) -> bool {
        matches!(self, PlayStartMode::FromHere | PlayStartMode::Auto)
    }
}

/// How far across the main view the playhead belongs: where the "play here"
/// mark is while stopped, and where the playhead stays while the view follows
/// it (see [`crate::viewport::follow_scroll`]).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum PlayheadPosition {
    #[default]
    Left,
    Centre,
    Right,
}

impl PlayheadPosition {
    pub const ALL: [PlayheadPosition; 3] = [Self::Left, Self::Centre, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Centre => "Centre",
            Self::Right => "Right",
        }
    }

    /// The saved form of the setting.
    pub fn key(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Centre => "centre",
            Self::Right => "right",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == key)
    }

    /// 0 is the view's left edge, 1 its right edge.
    pub fn fraction(self) -> f64 {
        match self {
            Self::Left => crate::viewport::PLAYHEAD_LEFT_FRACTION,
            Self::Centre => crate::viewport::PLAYHEAD_CENTRE_FRACTION,
            Self::Right => crate::viewport::PLAYHEAD_RIGHT_FRACTION,
        }
    }
}

/// What happens when the Record button is pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RecordMode {
    ToFile,     // save to filesystem (Tauri only)
    ToMemory,   // keep in browser memory
    ListenOnly, // grey out record, user can only listen
}

impl RecordMode {
    /// The mode when the app starts.
    pub fn at_start(is_tauri: bool) -> Self {
        if is_tauri {
            RecordMode::ToFile
        } else {
            RecordMode::ToMemory
        }
    }
}

/// Waveform sub-view mode.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum WaveformView {
    /// Plain waveform (green).
    #[default]
    Simple,
    /// Full waveform behind + selected frequency band in blue overlay.
    Frequency,
    /// Stacked lanes above, inside and below the HFR band (the band HFR
    /// plays once on, also while HFR is off); a lane with no width is left
    /// out (`waveform_renderer::triple_lanes`).
    Triple,
    /// One equal-height lane per frequency band from 0 Hz to Nyquist, lowest
    /// at the bottom (bands from `dsp::band_lanes::band_lane_edges`). Shown as
    /// "Stacked bands".
    Lanes,
}

impl WaveformView {
    pub const ALL: [WaveformView; 4] = [
        WaveformView::Simple,
        WaveformView::Frequency,
        WaveformView::Triple,
        WaveformView::Lanes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WaveformView::Simple => "Simple",
            WaveformView::Frequency => "Band wave",
            WaveformView::Triple => "Triple",
            WaveformView::Lanes => "Stacked bands",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            WaveformView::Simple => "Simple",
            WaveformView::Frequency => "Band",
            WaveformView::Triple => "Triple",
            WaveformView::Lanes => "Stacked",
        }
    }

    /// The name the mode is saved under (`settings::keys::WAVE_MODE`).
    pub fn key(self) -> &'static str {
        match self {
            WaveformView::Simple => "simple",
            WaveformView::Frequency => "band",
            WaveformView::Triple => "triple",
            WaveformView::Lanes => "stacked",
        }
    }

    /// The mode saved as `key`, or `None` for a name no mode has.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == key)
    }
}

/// Active interaction tool for the main spectrogram canvas.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum CanvasTool {
    #[default]
    Hand, // drag to pan
    Selection, // drag to select
}

/// Which entity type currently has interactive focus.
/// Controls handle visibility, overflow menu display, and drag gating.
/// Only one entity can be focused at a time, but all entities persist
/// regardless of focus state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ActiveFocus {
    /// The transient drag selection (blue rectangle) is focused.
    TransientSelection,
    /// One or more annotations are focused (gold rectangles get handles).
    Annotations,
    /// The Frequency Focus overlay is focused (amber lines get drag handles).
    FrequencyFocus,
}

/// Position of a resize handle on an annotation bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResizeHandlePosition {
    TopLeft,
    Top,
    TopRight,
    Left,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// Where a dragged annotation will be dropped relative to the target tree row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DropPosition {
    /// Insert as the previous sibling of the target.
    Before,
    /// Insert as the next sibling of the target.
    After,
    /// Insert as a child of the target (only valid when the target is a group).
    Inside,
}

/// What the overview strip shows.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum OverviewView {
    Spectrogram,
    #[default]
    Waveform,
}

/// What the main panel displays.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum MainView {
    #[default]
    Spectrogram,
    Waveform,
    ZcChart,
    /// Drawn from the first layers of BirdNET+ V3.0 (`crate::abstract_view`).
    Abstract,
    Flow,
    Chromagram,
    Resonators,
}

impl MainView {
    pub fn label(self) -> &'static str {
        match self {
            Self::Spectrogram => "Spectrogram",
            Self::Waveform => "Waveform",
            Self::ZcChart => "Dot plot",
            Self::Abstract => "Abstract",
            Self::Flow => "Flow",
            Self::Chromagram => "Chromagram",
            Self::Resonators => "Resonators",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Spectrogram => "Spec",
            Self::Waveform => "Wave",
            Self::ZcChart => "Dots",
            Self::Abstract => "Abstract",
            Self::Flow => "Flow",
            Self::Chromagram => "Chroma",
            Self::Resonators => "Reson",
        }
    }

    /// Whether this view mode uses the spectrogram renderer.
    pub fn is_spectrogram(self) -> bool {
        matches!(
            self,
            Self::Spectrogram | Self::Abstract | Self::Flow | Self::Chromagram | Self::Resonators
        )
    }

    /// Whether XForm changes the picture, as in the kinds of spectrogram made from
    /// its tiles. The Abstract view is always of the recording's own sound.
    pub fn has_xform(self) -> bool {
        self.is_spectrogram() && self != Self::Abstract
    }

    /// Views that make sense for an Anabat .zc file. The recording has no
    /// continuous waveform — `audio.samples` is a synthesised reconstruction
    /// from the dot frequencies, so anything that does heavy DSP on the
    /// samples (transformed spec, flow, chromagram, resonators) just
    /// measures the synth and would mislead the user.
    pub fn is_sensible_for_zc(self) -> bool {
        matches!(self, Self::ZcChart | Self::Spectrogram | Self::Waveform)
    }

    pub const ALL: &'static [MainView] = &[
        Self::Spectrogram,
        Self::Waveform,
        Self::ZcChart,
        Self::Abstract,
        Self::Flow,
        Self::Chromagram,
        Self::Resonators,
    ];

    /// The views drawn by the spectrogram renderer (`is_spectrogram`). The
    /// View bar shows them as one button, and its menu lists them as tabs.
    pub const SPECTROGRAM_KINDS: &'static [MainView] = &[
        Self::Spectrogram,
        Self::Abstract,
        Self::Flow,
        Self::Chromagram,
        Self::Resonators,
    ];
}

// ── FFT mode ─────────────────────────────────────────────────────────────────

/// FFT window mode for spectrogram computation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FftMode {
    /// Fixed FFT size at all LOD levels (128–8192).
    Single(usize),
    /// Adaptive XS: [1024, 1024, 512, 256, 128, 64, 32, 16]
    /// Halves FFT at each LOD past baseline for maximum temporal detail.
    AdaptiveXS,
    /// Adaptive S: [1024, 1024, 512, 512, 256, 128, 64, 32]
    AdaptiveS,
    /// Adaptive M: [1024, 1024, 1024, 512, 512, 256, 128, 64]
    AdaptiveM,
    /// Adaptive L: [2048, 2048, 2048, 1024, 512, 512, 256, 128]
    AdaptiveL,
    /// Dual FFT: every column made from a 2048 FFT and a short one (512 at
    /// the default zoom, smaller when zoomed in; see
    /// `oversample_core::dsp::two_size`), so tones, sweeps and clicks are
    /// all sharp. These views make Dual FFT columns: the file tiles
    /// (`schedule_tile_lod`, which the other tile paths hand Dual FFT tiles
    /// to, so loading, streamed files and MP4 export too), the live view
    /// while listening or recording (except Resonators), Open in 3D window, and
    /// the Flow view's Optical, Centroid and Gradient methods. Other readers
    /// of `fft_for_lod` get a plain 2048 FFT: Flow's Phase and Phase
    /// coherence (they need phase), the loudest-frequency line, the
    /// chromagram, the noise floor for the Auto display range, and the
    /// tiles shown while a recording kept in memory is finished, until its
    /// Dual FFT tiles replace them. The overview strip uses its own fixed
    /// FFT sizes whatever this setting is.
    TwoSize,
}

impl FftMode {
    /// Per-LOD FFT sizes for each adaptive mode. Index = LOD level (0–7).
    /// XS halves at every step past baseline (LOD 2) — finest time, coarsest freq.
    const ADAPTIVE_XS: [usize; 8] = [1024, 1024, 512, 256, 128, 64, 32, 16];
    const ADAPTIVE_S: [usize; 8] = [1024, 1024, 512, 512, 256, 128, 64, 32];
    const ADAPTIVE_M: [usize; 8] = [1024, 1024, 1024, 512, 512, 256, 128, 64];
    const ADAPTIVE_L: [usize; 8] = [2048, 2048, 2048, 1024, 512, 512, 256, 128];
    /// The fixed sizes in the FFT Size list.
    pub const SINGLE_SIZES: [usize; 9] = [32, 64, 128, 256, 512, 1024, 2048, 4096, 8192];

    /// The actual FFT size to use for a given LOD level (0–7).
    pub fn fft_for_lod(&self, lod: u8) -> usize {
        let idx = (lod as usize).min(7);
        match self {
            FftMode::Single(sz) => *sz,
            FftMode::AdaptiveXS => Self::ADAPTIVE_XS[idx],
            FftMode::AdaptiveS => Self::ADAPTIVE_S[idx],
            FftMode::AdaptiveM => Self::ADAPTIVE_M[idx],
            FftMode::AdaptiveL => Self::ADAPTIVE_L[idx],
            FftMode::TwoSize => oversample_core::dsp::two_size::LONG,
        }
    }

    /// The name the mode is saved under (`settings::keys::FFT_MODE`), also
    /// the value of its option in the FFT Size list.
    pub fn key(&self) -> String {
        match self {
            FftMode::TwoSize => "dual".into(),
            FftMode::AdaptiveXS => "ax".into(),
            FftMode::AdaptiveS => "as".into(),
            FftMode::AdaptiveM => "am".into(),
            FftMode::AdaptiveL => "al".into(),
            FftMode::Single(sz) => sz.to_string(),
        }
    }

    /// The mode for a saved name or an option value. `None` for a name this
    /// version does not know, or a size that is not in the FFT Size list.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "dual" => Some(FftMode::TwoSize),
            "ax" => Some(FftMode::AdaptiveXS),
            "as" => Some(FftMode::AdaptiveS),
            "am" => Some(FftMode::AdaptiveM),
            "al" => Some(FftMode::AdaptiveL),
            _ => key
                .parse::<usize>()
                .ok()
                .filter(|sz| Self::SINGLE_SIZES.contains(sz))
                .map(FftMode::Single),
        }
    }

    /// True for [`FftMode::TwoSize`], whose file tiles combine two FFT sizes.
    pub fn is_two_size(&self) -> bool {
        matches!(self, FftMode::TwoSize)
    }

    /// The maximum FFT size this mode will ever produce (across all LODs).
    /// Determines the output tile height: `max_fft() / 2 + 1` bins.
    pub fn max_fft_size(&self) -> usize {
        match self {
            FftMode::Single(sz) => *sz,
            FftMode::AdaptiveXS => 1024,
            FftMode::AdaptiveS => 1024,
            FftMode::AdaptiveM => 1024,
            FftMode::AdaptiveL => 2048,
            FftMode::TwoSize => oversample_core::dsp::two_size::LONG,
        }
    }
}

// ── Resonator bandwidth slider mapping ───────────────────────────────────────

/// Minimum selectable resonator bandwidth (Hz).
pub const RESONATOR_BW_MIN: f32 = 5.0;
/// Maximum selectable resonator bandwidth (Hz).
pub const RESONATOR_BW_MAX: f32 = 100.0;
/// Slider position range (0..=RESONATOR_BW_SLIDER_MAX) mapped log-scale to
/// [RESONATOR_BW_MIN, RESONATOR_BW_MAX]. The log mapping gives a gentle bias
/// toward the low end, where differences between 5 and 20 Hz matter more than
/// differences between 80 and 100 Hz.
pub const RESONATOR_BW_SLIDER_MAX: f32 = 1000.0;

/// Convert a bandwidth in Hz to a slider position 0..RESONATOR_BW_SLIDER_MAX.
pub fn resonator_bw_to_slider(bw: f32) -> f32 {
    let bw = bw.clamp(RESONATOR_BW_MIN, RESONATOR_BW_MAX);
    (bw / RESONATOR_BW_MIN).ln() / (RESONATOR_BW_MAX / RESONATOR_BW_MIN).ln()
        * RESONATOR_BW_SLIDER_MAX
}

/// Convert a slider position 0..RESONATOR_BW_SLIDER_MAX back to a bandwidth in Hz.
pub fn resonator_slider_to_bw(pos: f32) -> f32 {
    let pos = pos.clamp(0.0, RESONATOR_BW_SLIDER_MAX);
    RESONATOR_BW_MIN * (RESONATOR_BW_MAX / RESONATOR_BW_MIN).powf(pos / RESONATOR_BW_SLIDER_MAX)
}

// ── Resonator FFT mode ───────────────────────────────────────────────────────

/// Frequency-bin count mode for the Resonators view.
///
/// Resonator compute cost scales as `O(hop × num_bins)` per column, so coarse
/// LODs (huge hops) need fewer bins to stay tractable. Unlike STFT's Adaptive
/// pattern (which gives coarse LODs *larger* FFTs for more frequency detail),
/// Adaptive here goes the other way: coarse LODs get fewer bins, fine LODs
/// get the full count.
/// Resonator-bank density relative to the display's pixel rows, for Adaptive
/// mode. Scales the per-LOD bin count: Full ≈ one resonator per pixel row, Half
/// one per two rows, Quarter one per four. Sparser banks are cheaper and
/// smoother; denser banks resolve finer frequency structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResonatorDensity {
    Full,
    Half,
    Quarter,
}

impl ResonatorDensity {
    /// Bin-count scale vs the 100% adaptive table.
    fn scale(self) -> f64 {
        match self {
            Self::Full => 1.0,
            Self::Half => 0.5,
            Self::Quarter => 0.25,
        }
    }
    /// The `<select>` value string (plain "adaptive" == 100%, for back-compat).
    pub fn as_value(self) -> &'static str {
        match self {
            Self::Full => "adaptive",
            Self::Half => "adaptive-50",
            Self::Quarter => "adaptive-25",
        }
    }
    /// Short percent label for UI ("100%", "50%", "25%").
    pub fn percent(self) -> &'static str {
        match self {
            Self::Full => "100%",
            Self::Half => "50%",
            Self::Quarter => "25%",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResonatorFftMode {
    /// Fixed equivalent-FFT size at all LOD levels (num_bins = size/2 + 1).
    Single(usize),
    /// Adaptive: fewer bins at coarse LODs for cheaper tiles, full bins when
    /// detail matters. The density scales the bank relative to pixel rows.
    Adaptive(ResonatorDensity),
}

impl ResonatorFftMode {
    /// Per-LOD equivalent FFT size for Adaptive mode. Index = LOD level (0–7).
    ///
    /// Resonator cost ≈ `hop × num_bins`, so bins are scaled inversely to hop
    /// size to keep per-tile compute roughly constant across LODs. Baseline
    /// (LOD 2, hop=512) holds 1024 eq. FFT (513 bins); coarser LODs shrink
    /// 4× per step to match, finer LODs keep the 1024 ceiling since further
    /// bins wouldn't add visible detail past the display's vertical resolution.
    const ADAPTIVE_FFT: [usize; 8] = [64, 256, 1024, 1024, 1024, 1024, 1024, 1024];

    /// The equivalent FFT size to use for a given LOD level (0–7).
    pub fn fft_for_lod(&self, lod: u8) -> usize {
        let idx = (lod as usize).min(7);
        match self {
            Self::Single(sz) => *sz,
            Self::Adaptive(d) => Self::scale_fft(Self::ADAPTIVE_FFT[idx], d.scale()),
        }
    }

    /// The maximum equivalent FFT size this mode will ever produce.
    pub fn max_fft_size(&self) -> usize {
        match self {
            Self::Single(sz) => *sz,
            Self::Adaptive(d) => {
                Self::scale_fft(*Self::ADAPTIVE_FFT.iter().max().unwrap(), d.scale())
            }
        }
    }

    /// Scale an eq-FFT size by a density factor, keeping it even and >= 16 so
    /// `num_bins = size/2 + 1` stays well-formed.
    fn scale_fft(base: usize, scale: f64) -> usize {
        (((base as f64 * scale).round() as usize).max(16) / 2) * 2
    }

    /// Resonator-bank density (0..1) for the LIVE path, where the output row
    /// count is fixed at the waterfall's bin count and only the number of
    /// resonators *computed* can shrink. Adaptive honors the 100/50/25% choice;
    /// Single keeps full density (its detail is the fixed eq-FFT bin count).
    pub fn bank_density(&self) -> f32 {
        match self {
            Self::Single(_) => 1.0,
            Self::Adaptive(d) => d.scale() as f32,
        }
    }
}

/// Display filter mode: controls how each processing stage affects the spectrogram.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum DisplayFilterMode {
    /// Stage is disabled for display.
    #[default]
    Off,
    /// Automatic/smart defaults for display.
    Auto,
    /// Use same settings as playback. Named "As heard" in the XForm menu.
    Same,
    /// Custom display-only settings (NR strength, Gain brightness).
    Custom,
}

impl DisplayFilterMode {
    pub const ALL: [DisplayFilterMode; 4] = [
        DisplayFilterMode::Off,
        DisplayFilterMode::Auto,
        DisplayFilterMode::Same,
        DisplayFilterMode::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Auto => "Auto",
            Self::Same => "As heard",
            Self::Custom => "Custom",
        }
    }
}

/// Auto-gain strategy.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum GainMode {
    /// No gain adjustment at all.
    #[default]
    Off,
    /// Manual dB boost only (from slider).
    Manual,
    /// Peak normalization: scan first N seconds, boost so peak ≈ −3 dBFS.
    /// Manual slider adds on top.
    AutoPeak,
    /// AGC (Automatic Gain Control): smooth per-sample leveler that targets
    /// −3 dBFS with attack/release envelope following, noise gate, and limiter.
    /// Manual slider adds on top.
    Adaptive,
}

impl GainMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Manual => "Manual",
            Self::AutoPeak => "Peak",
            Self::Adaptive => "AGC",
        }
    }

    pub fn is_auto(self) -> bool {
        matches!(self, Self::AutoPeak | Self::Adaptive)
    }
}

/// Where the peak is measured for AutoPeak gain mode.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum PeakSource {
    /// Raw audio, first 30 seconds (or full file if shorter).
    #[default]
    First30s,
    /// Raw audio, entire file.
    FullWave,
    /// Raw audio, current selection range only.
    Selection,
    /// Post-DSP peak (after bandpass/HFR/NR chain), computed on demand.
    Processed,
}

impl PeakSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::First30s => "30s",
            Self::FullWave => "Full",
            Self::Selection => "Sel",
            Self::Processed => "DSP",
        }
    }
}

/// Which floating layer panel is currently open (only one at a time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayerPanel {
    HfrMode,
    Tool,
    FreqRange,
    MainView,
    /// XForm display-processing combo in the View bar.
    Xform,
    /// The 3D switch's tilt and height, in the View bar.
    View3d,
    /// The Bat book's species menu, in the View bar.
    BatBook,
    /// The Layers menu, in the View bar (`crate::overlays`).
    Overlays,
    PlayMode,
    /// The Rewind button's menu: the places that it goes to.
    GoTo,
    /// The list of marks, under the Mark button.
    Marks,
    RecordMode,
    Channel,
    Gain,
    /// Band presets dropdown in the Hearing bar.
    BandPresets,
    /// Noise button menu in the Hearing bar (noise reduction + notch).
    Noise,
    /// Bandpass+EQ combo dropdown in the Hearing bar.
    Bandpass,
    /// The mic menu under Monitor: which mic, its format, and the live sound's output.
    Mic,
    /// How the files of the open timeline are placed (Transport bar).
    TimelineFiles,
    /// The kHz zoom slider, from the zoom corner under the kHz strip.
    ZoomFreq,
    /// The time zoom slider, from the zoom corner under the kHz strip.
    ZoomTime,
    /// The scenes menu, on the row under the overview (`scene_bar.rs`).
    Scenes,
}

impl LayerPanel {
    /// Which bar this panel belongs to. Each bar uses this to decide
    /// whether to lift its own z-index above sibling bars — set the
    /// `.panel-open` class only for the bar that actually owns the open
    /// panel, otherwise an unrelated bar lifts itself and (being later
    /// in DOM) hides the real popup.
    pub fn bar(self) -> Bar {
        match self {
            LayerPanel::HfrMode
            | LayerPanel::BandPresets
            | LayerPanel::Bandpass
            | LayerPanel::Noise
            | LayerPanel::Gain => Bar::Hearing,
            LayerPanel::MainView
            | LayerPanel::Tool
            | LayerPanel::Xform
            | LayerPanel::View3d
            | LayerPanel::BatBook
            | LayerPanel::Overlays => Bar::View,
            LayerPanel::PlayMode
            | LayerPanel::GoTo
            | LayerPanel::Marks
            | LayerPanel::RecordMode
            | LayerPanel::Channel
            | LayerPanel::TimelineFiles
            | LayerPanel::Mic => Bar::Transport,
            // FreqRange floats over the canvas — not anchored to a bar.
            LayerPanel::FreqRange
            | LayerPanel::ZoomFreq
            | LayerPanel::ZoomTime
            | LayerPanel::Scenes => Bar::Floating,
        }
    }
}

/// Which toolbar (if any) a `LayerPanel` is anchored to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    Hearing,
    View,
    Transport,
    /// Not anchored to a bar — opened from a floating overlay button.
    Floating,
}

/// A navigation history entry (for overview back/forward buttons).
#[derive(Clone, Copy, Debug)]
pub struct NavEntry {
    pub scroll_offset: f64,
    pub zoom_level: f64,
}

/// A snapshot of a file's annotation set for undo/redo.
#[derive(Clone, Debug)]
pub struct UndoEntry {
    /// Stable id (`LoadedFile.id`) of the file this snapshot belongs to, so
    /// undo/redo restores onto the correct file even after the list changes.
    pub file_id: u64,
    pub snapshot: Option<crate::annotations::AnnotationSet>,
}

/// Undo/redo stack for annotation operations.
#[derive(Clone, Debug, Default)]
pub struct UndoStack {
    // VecDeque so overflow-trimming the oldest entry is O(1) pop_front rather
    // than Vec::remove(0)'s O(n) shift (these are bounded ring buffers).
    pub undo: VecDeque<UndoEntry>,
    pub redo: VecDeque<UndoEntry>,
}

impl UndoStack {
    const MAX_SIZE: usize = 100;

    pub fn push_undo(&mut self, entry: UndoEntry) {
        self.undo.push_back(entry);
        if self.undo.len() > Self::MAX_SIZE {
            self.undo.pop_front();
        }
        self.redo.clear();
    }
}

/// A mark at a time in the recording, made with the Mark button or M. Marks are
/// kept in time order, and a mark's number is its place in that order
/// (`crate::marks`).
#[derive(Clone, Copy, Debug)]
pub struct Bookmark {
    pub time: f64,
}

pub use oversample_core::canvas::note_picture::{
    NoteColours as ChromaColormap, NoteLayout as ChromaLayout,
};

/// Which octaves the Chromagram shows. Octave 0 starts at C0 (16.35 Hz),
/// octave 10 at C10 (16.7 kHz), octave 13 at C13 (134 kHz).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ChromaRange {
    /// The octaves with notes in the recording (`canvas::note_fit`).
    #[default]
    Auto,
    /// From C0 to half the sample rate.
    Full,
    Audible,
    Musical,
    Ultrasound,
}

impl ChromaRange {
    /// The first octave and how many there are, all with notes below half the
    /// sample rate. `with_notes` are those with notes in the recording.
    pub fn octaves(self, sample_rate: u32, with_notes: (usize, usize)) -> (usize, usize) {
        let there = crate::dsp::notes::octaves_below_nyquist(sample_rate);
        let (first, count) = match self {
            Self::Auto => with_notes,
            Self::Full => (0, there),
            Self::Audible => (0, 11),
            Self::Musical => (0, 9),
            Self::Ultrasound => (10, there),
        };
        let first = first.min(there - 1);
        (first, count.min(there - first))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Full => "Full",
            Self::Audible => "Audible (20 Hz–20 kHz)",
            Self::Musical => "Musical (C0\u{2013}B8)",
            Self::Ultrasound => "Ultrasound (over 17 kHz)",
        }
    }

    pub const ALL: &'static [ChromaRange] = &[
        Self::Auto,
        Self::Full,
        Self::Audible,
        Self::Musical,
        Self::Ultrasound,
    ];
}

/// Which frequencies the notes of the Chromagram have.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ChromaTuning {
    /// Those of the recording's own notes (`canvas::note_fit`).
    #[default]
    Recording,
    A440,
}

impl ChromaTuning {
    pub const ALL: &'static [ChromaTuning] = &[Self::Recording, Self::A440];

    pub fn label(self) -> &'static str {
        match self {
            Self::Recording => "Match recording",
            Self::A440 => "A4 = 440\u{a0}Hz",
        }
    }
}

/// "Smear" under FFT Size: how the Dual FFT draws the cells beside a click
/// or a steep call, where the 2048 window is smeared and a shorter window
/// is shown.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum SmearShown {
    /// As the Dual FFT gives them.
    Plain,
    /// In rose (`spectrogram_renderer::tile_to_rgba`).
    Rose,
    /// Smoothed (`oversample_core::dsp::smear_blur`).
    #[default]
    Smooth,
}

impl SmearShown {
    pub const ALL: [SmearShown; 3] = [Self::Plain, Self::Rose, Self::Smooth];

    pub fn label(self) -> &'static str {
        match self {
            Self::Plain => "Plain",
            Self::Rose => "Rose",
            Self::Smooth => "Smooth",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Rose => "rose",
            Self::Smooth => "smooth",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s {
            "plain" => Self::Plain,
            "rose" => Self::Rose,
            _ => Self::Smooth,
        }
    }
}

/// Style for frequency shield/flag color bars on the spectrogram edge.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ShieldStyle {
    /// Single solid color per band based on the changing digit.
    #[default]
    Solid,
    /// Three-band resistor color encoding (heraldic bend shield).
    Resistor,
    /// No shields — frequency color bars are hidden.
    Off,
}

impl ShieldStyle {
    pub const ALL: [ShieldStyle; 3] = [Self::Solid, Self::Resistor, Self::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Resistor => "Resistor bands",
            Self::Off => "Off",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Resistor => "resistor",
            Self::Off => "off",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s {
            "resistor" => Self::Resistor,
            "off" => Self::Off,
            _ => Self::Solid,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum FileSortMode {
    #[default]
    GroupedAdded,
    AddOrder,
    ByName,
    ByDate,
    ByMetadataDate,
    Grouped,
    ByDateGrouped,
}

impl FileSortMode {
    pub const ALL: &[FileSortMode] = &[
        Self::GroupedAdded,
        Self::AddOrder,
        Self::ByName,
        Self::ByDate,
        Self::ByMetadataDate,
        Self::Grouped,
        Self::ByDateGrouped,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::GroupedAdded => "Grouped + added",
            Self::AddOrder => "Added",
            Self::ByName => "Name",
            Self::ByDate => "Date",
            Self::ByMetadataDate => "Meta date",
            Self::Grouped => "Grouped",
            Self::ByDateGrouped => "Date, grouped",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum LeftSidebarTab {
    #[default]
    Files,
    Project,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum StatusLevel {
    #[default]
    Error,
    Info,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MicMode {
    Auto,
    Browser,
    Cpal,
    RawUsb,
}

/// Microphone acquisition strategy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MicStrategy {
    Ask,
    Selected,
    Browser,
    None,
}

/// Which backend is handling mic audio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MicBackend {
    Browser,
    Cpal,
    RawUsb,
    /// The Batchi Bat Mic in its Chrome USB mode, read over WebUSB. Web build
    /// only (`audio::webusb_mic`).
    WebUsb,
}

/// Why the Batchi Bat Mic could not be connected over WebUSB. Shown in Choose
/// Microphone.
#[derive(Clone, Debug, PartialEq)]
pub enum WebUsbProblem {
    /// The browser's device list was closed without a choice.
    NotChosen,
    /// The browser or the system refused access.
    Denied,
    /// The mic was chosen earlier and is not plugged in now.
    NotPluggedIn,
    /// The mic did not open, with the browser's error message.
    OpenFailed(String),
    /// The mic opened, but its stream format is not one this app reads. With
    /// the error message.
    UnknownFormat(String),
}

/// State of mic acquisition lifecycle.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum MicAcquisitionState {
    #[default]
    Idle,
    AwaitingChoice,
    Acquiring,
    Ready,
    Failed,
}

/// Pending mic action (what to do once mic is acquired).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MicPendingAction {
    Listen,
    Record,
    /// Open the mic and create an empty live document, but don't start
    /// streaming yet. The user adjusts HFR settings before pressing Monitor
    /// or Record on the armed doc.
    Arm,
}

/// Mono or stereo channel mode for mic recording.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ChannelMode {
    #[default]
    Mono,
    Stereo,
}

/// The channels to record from a device with more than 2 channels (USB or
/// native).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelPick {
    /// 0-based, 1 or 2 of them. Empty means channels 1 and 2 in stereo.
    pub channels: Vec<u32>,
    /// Record the 2 channels averaged into one (mono) instead of in stereo.
    pub averaged: bool,
}

/// The `MIC_CHANNEL_PICK` setting: "5,6" or "5" (1-based), or "avg" for
/// channels 1 and 2 averaged. Anything else, including an empty value and the
/// old "mix", is the default (channels 1 and 2 in stereo).
pub fn parse_channel_pick(v: &str) -> ChannelPick {
    if v == "avg" {
        return ChannelPick {
            channels: vec![0, 1],
            averaged: true,
        };
    }
    let picked: Option<Vec<u32>> = v
        .split(',')
        .map(|c| {
            c.trim()
                .parse::<u32>()
                .ok()
                .filter(|&c| c >= 1)
                .map(|c| c - 1)
        })
        .collect();
    match picked {
        Some(p) if (1..=2).contains(&p.len()) => ChannelPick {
            channels: p,
            averaged: false,
        },
        _ => ChannelPick::default(),
    }
}

/// A pick as saved in the `MIC_CHANNEL_PICKS` setting.
pub fn format_channel_pick(pick: &ChannelPick) -> String {
    if pick.averaged {
        return "avg".to_string();
    }
    pick.channels
        .iter()
        .map(|c| (c + 1).to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// The Channels pick saved for `device`, or the default (channels 1 and 2 in
/// stereo) for a device with none or no name.
pub fn channel_pick_for(
    picks: &std::collections::HashMap<String, ChannelPick>,
    device: Option<&str>,
) -> ChannelPick {
    device
        .and_then(|d| picks.get(d))
        .cloned()
        .unwrap_or_default()
}

/// The Channels pick for the mic's current device (untracked).
pub fn current_channel_pick(state: &AppState) -> ChannelPick {
    let device = state.mic.device_name().get_untracked();
    state
        .mic
        .channel_picks()
        .with_untracked(|p| channel_pick_for(p, device.as_deref()))
}

/// Save `pick` for `device`, in the app state and in settings.
pub fn set_channel_pick(state: &AppState, device: &str, pick: ChannelPick) {
    state.mic.channel_picks().update(|p| {
        p.insert(device.to_string(), pick);
    });
    let saved = state.mic.channel_picks().with_untracked(|p| {
        p.iter()
            .map(|(d, pick)| (d.clone(), format_channel_pick(pick)))
            .collect()
    });
    crate::settings::set_mic_channel_picks(&saved);
}

impl ChannelMode {
    pub fn key(self) -> &'static str {
        match self {
            Self::Mono => "mono",
            Self::Stereo => "stereo",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s {
            "stereo" => Self::Stereo,
            _ => Self::Mono,
        }
    }
}

/// Information about the selected mic device.
#[derive(Clone, Debug)]
pub struct MicDeviceInfo {
    pub name: String,
    pub connection_type: String,
    pub supported_rates: Vec<u32>,
    pub supported_bit_depths: Vec<u16>,
    pub max_channels: u16,
}

/// GPS location fix for embedding in recording GUANO metadata.
#[derive(Clone, Debug)]
pub struct GpsLocation {
    pub latitude: f64,
    pub longitude: f64,
    pub elevation: Option<f64>,
    pub accuracy: Option<f64>,
}

// ── Loading progress ─────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub enum LoadingStage {
    /// From Google Drive. 0–99 %
    Downloading(u8),
    Decoding,
    Preview,
    Spectrogram(u16), // 0–100 %
    Finalizing,
    Streaming,
}

#[derive(Clone, Debug)]
pub struct LoadingEntry {
    pub id: u64,
    pub name: String,
    pub stage: LoadingStage,
    /// The user has gone on to something else ([`AppState::show_loaded`]).
    pub in_background: bool,
}

// ── Reactive-store groups ────────────────────────────────────────────────────
//
// Cohesive slices of former `AppState` signals, grouped into `#[derive(Store)]`
// plain-data structs and held as `Store<…>` fields on `AppState`. Each field is
// still independently reactive (subscribing to `state.flow.gate()` only re-runs
// on `gate` changes, exactly like the old per-`RwSignal` model), but the struct
// is now organized rather than 290 flat signals. Access pattern:
//
//     state.flow.gate().get()           // was state.flow_gate.get()
//     state.flow.enabled().set(true)    // was state.flow_enabled.set(true)
//
// Consumers must bring the generated `*StoreFields` accessor trait into scope;
// the [`store_fields`] prelude re-exports them all for a single glob import.
//
// NB: `Store::new` requires the inner type to be `Send + Sync + 'static`. Groups
// that hold non-`Send` values (JS/web-sys handles, etc.) need a different
// storage; `FlowState` is all plain `Copy` data so the default storage applies.

/// Optical-flow overlay settings (the "Flow" spectrogram view).
#[derive(Clone, Debug, Default, Store)]
pub struct FlowState {
    pub enabled: bool,
    pub intensity_gate: f32,
    pub gate: f32,
    pub opacity: f32,
    pub shift_gain: f32,
    pub color_gamma: f32,
    pub color_scheme: FlowColorScheme,
}

/// Chromagram view settings.
#[derive(Clone, Debug, Store)]
pub struct ChromaState {
    pub layout: ChromaLayout,
    pub colormap: ChromaColormap,
    /// Added to the levels (dB).
    pub gain: f32,
    /// Display gamma curve (1.0 = linear in dB).
    pub gamma: f32,
    pub range: ChromaRange,
    pub tuning: ChromaTuning,
    /// How much of a quiet passage's difference from the loudest note is made
    /// up for: 0 = none, 1 = all.
    pub adapt: f32,
    /// How much darker notes are that can be overtones of a louder one (dB,
    /// 0 or below).
    pub overtones_db: f32,
    /// A level this far below the loudest is black (dB, below 0).
    pub floor_db: f32,
    /// The overlay "Music notes".
    pub notes: bool,
}

/// Resonator (per-bin EMA) view settings.
#[derive(Clone, Debug, Store)]
pub struct ResonatorState {
    /// Per-bin EMA bandwidth in Hz (controls time-frequency tradeoff in the
    /// `ConstBandwidth` alpha mode; ignored in `ConstQ`). Used only while
    /// `bandwidth_auto` is off. Read the bandwidth in use with
    /// [`AppState::resonator_bandwidth_hz`].
    pub bandwidth_hz: f32,
    /// Bandwidth from the sample rate of the file or live input
    /// (`resonators::auto_bandwidth_hz`) instead of `bandwidth_hz`.
    pub bandwidth_auto: bool,
    /// How each bin's bandwidth is chosen: one global bandwidth (`ConstBandwidth`)
    /// or constant Q = f/bw (`ConstQ`, sharp lows + fast highs, suits FM calls).
    pub alpha_mode: ResonatorAlphaMode,
    /// Q for `ConstQ` mode (`bw_k = f_k / q`). Higher Q ⇒ sharper, slower bins.
    pub q: f32,
    /// FFT-steered hybrid post-processing: Off, Clean (gate leakage), or
    /// Adaptive (blend a sharp + fast bank by FFT tonalness). Tile path only.
    pub hybrid_mode: ResonatorHybridMode,
    /// Bin-count mode (fixed or adaptive-per-LOD).
    pub fft_mode: ResonatorFftMode,
    /// Auto-quality fps governor for the LIVE Resonators view: when on, the live
    /// loop dials the bank density BELOW `fft_mode`'s density (treated as a
    /// ceiling) to keep per-tick resonator compute in budget, and back up when
    /// there's headroom. No effect on loaded files.
    pub auto_quality: bool,
    /// Frequency-bin spacing (linear or log).
    pub layout: ResonatorLayout,
    /// Concentrate the bank's range on the visible viewport instead of 0..Nyquist.
    pub viewport_bins: bool,
    /// Freq range (Hz) of tiles currently in the resonator cache; `None` = default.
    pub viewport_range: Option<(f64, f64)>,
}

/// Notch noise filtering.
#[derive(Clone, Debug, Store)]
pub struct NotchState {
    pub enabled: bool,
    pub bands: Vec<crate::dsp::notch::NoiseBand>,
    pub detecting: bool,
    pub profile_name: String,
    pub hovering_band: Option<usize>,
    /// Whether the bands are marked on the spectrogram (the "Notch filter
    /// bands" overlay). Session only.
    pub shown: bool,
}

/// Spectral-subtraction noise reduction.
#[derive(Clone, Debug, Store)]
pub struct NoiseReduceState {
    pub enabled: bool,
    pub strength: f64,
    pub floor: Option<crate::dsp::spectral_sub::NoiseFloor>,
    pub learning: bool,
}

/// The learned denoiser (`crate::denoise`).
#[derive(Clone, Debug, Store)]
pub struct DenoiseState {
    pub status: DenoiseStatus,
    /// Whether the model file is on this device. `None` until checked.
    pub model_stored: Option<bool>,
    /// The Strength picked in the menu, for the next copy. Saved in the
    /// browser (`settings::keys::DENOISE_STRENGTH`).
    pub strength: DenoiseStrength,
}

/// How much noise a denoised copy has taken out (`crate::denoise`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DenoiseStrength {
    /// The smoothed gain: at least -20 dB.
    #[default]
    Normal,
    /// The heavy gain: at least -40 dB, and faint sounds may cut in and out.
    Heavy,
}

impl DenoiseStrength {
    pub const ALL: [Self; 2] = [Self::Normal, Self::Heavy];

    /// The value saved in the browser.
    pub fn key(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Heavy => "heavy",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s {
            "heavy" => Self::Heavy,
            _ => Self::Normal,
        }
    }
}

/// Where the denoiser is with the recording it was asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum DenoiseStatus {
    Idle,
    /// Fetching the model; the fraction downloaded, 0 to 1.
    Downloading(f64),
    /// Reading the recording and starting the worker.
    Starting,
    /// The fraction of the recording done, 0 to 1, and an estimate of the
    /// seconds the rest will take, once there is one.
    Running {
        fraction: f64,
        seconds_left: Option<u64>,
    },
    /// The last recording failed, with the message to show.
    Failed(String),
}

/// Bat call detection (the Calls tab) and its spectrogram overlay.
#[derive(Clone, Debug, Store)]
pub struct CallDetectionState {
    /// Detector settings, kept while the tab is closed.
    pub params: crate::dsp::call_detect::CallScanParams,
    /// The search `detected` came from: see [`AppState::detected_on`].
    pub scanned: Option<crate::call_scan::Search>,
    /// The band searched, or `None` when the file's sample rate was too low.
    pub band_hz: Option<(f32, f32)>,
    /// Where a lossy file's sound stops (its encoder's cutoff), in Hz, when
    /// the last search found one. The search stopped there.
    pub content_top_hz: Option<f32>,
    /// Files, with the channels read of them, Analyse was pressed for under
    /// Birds and bats this session, and which parts of them. The call
    /// detector and the noise scan run on these only.
    pub combined_asked: std::collections::HashMap<
        crate::channel_choice::MeasuredChannels,
        crate::classifier::asked::Asked,
    >,
    /// Detections in time order, with their kinds.
    pub detected: std::sync::Arc<Vec<crate::dsp::call_detect::DetectedCall>>,
    /// Bat calls grouped into trains; indices point into `detected`.
    pub trains: Vec<crate::dsp::call_detect::CallTrain>,
    /// The "Call detection" overlay's switch (`crate::overlays`), once the
    /// user has used it: one value for every method. `None` until then, when
    /// each method has its own default (see [`AppState::boxes_on`]).
    /// Session only.
    pub boxes_shown: Option<bool>,
    /// Index into `detected`.
    pub selected_index: Option<usize>,
    /// Index into `detected` of the row under the pointer in the Call
    /// detection tab's list: its box is outlined on the spectrogram.
    pub hovered_index: Option<usize>,
    /// The search going on now.
    pub scanning: Option<crate::call_scan::Search>,
    /// Bumped by each new search; a running search stops when it changes.
    pub scan_generation: u32,
    /// Share of the file searched so far, 0 to 1, while `scanning`.
    pub progress: f64,
    /// The method picked in the tab. Picking one never downloads or runs
    /// anything; the in-built detector runs on its own, the others on request.
    pub method: DetectionMethod,
    /// The user picked `method`. Until then it follows the open recording
    /// (`crate::detection_method`). Session only.
    pub method_picked: bool,
    /// The BattyBirdNET region picked in the tab: "Auto" (the region for the
    /// recording's place), all regions, or one region.
    pub bat_pick: crate::classifier::BatPick,
    /// BirdNET and BattyBirdNET: windows whose top class is below this are left
    /// out of the summary, the lists, the annotations and the overlay.
    pub min_confidence: f32,
    /// The same for Perch, whose confidences are softmax shares and run lower.
    /// The defaults and their sources are in `MethodInfo::default_min_confidence`.
    pub perch_min_confidence: f32,
    /// The same for BirdNET+ V3.0.
    pub v3_min_confidence: f32,
    /// BirdNET and Perch: birds that the BirdNET+ Geomodel does not expect are
    /// marked in recordings with a GPS position. Location is Off for those
    /// recordings when this is false. For other sound see
    /// `ClassifierState::place_choice`.
    pub use_own_place: bool,
    /// The birds that would be marked are left out of the lists and off the
    /// spectrogram.
    pub hide_unlikely: bool,
    /// BirdNET, BattyBirdNET and Perch: the window picked in the lists, by
    /// its start in seconds (`ClassifierRun::window_at_start` finds it). A
    /// window's place in the run's list changes as a run with a shorter step
    /// adds windows between the others; its start does not.
    pub selected_window: Option<f64>,
    /// The "Annotate Calls and Trains" choice under the pointer or keyboard
    /// focus. The spectrogram outlines the regions it would add.
    pub preview: Option<crate::call_annotations::AnnotatePreview>,
    /// Score strips above the spectrogram (`crate::classifier::strips`): the
    /// species picked, each with its method, in the order picked. Saved in
    /// localStorage (`settings::keys::SCORE_STRIPS`) with `strip_components`.
    pub strip_species: Vec<crate::classifier::strips::StripSpecies>,
    /// Species whose row the user removed although the file's results would
    /// show it without a pin (`classifier::strips::auto_species`).
    pub strip_hidden: Vec<crate::classifier::strips::StripSpecies>,
    /// The BirdNET principal components picked for strips, 0 for PC1.
    pub strip_components: Vec<usize>,
    /// The "Sound groups" row above the spectrogram is on
    /// (`crate::classifier::sound_groups`). Saved with the strips.
    pub sound_groups: bool,
    /// Number of sound groups: 2, 3 or 4. Saved with the strips.
    pub sound_group_count: usize,
    /// BirdNET+ V3.0: Analyse also finds bird boxes (BirdBox's Just-Bird) and
    /// names each from V3.0's windows (`crate::classifier::boxes`). Saved
    /// (`settings::keys::BIRD_BOXES`); on until switched off (the user's
    /// choice, 2026-12-02), though it downloads another 21 MB.
    pub bird_boxes: bool,
    /// Window boxes below this are left out before they are merged, as
    /// BirdBox's `--conf` does. BirdBox's default is 0.15; 0.30 leaves out
    /// rain and most of the false boxes on voices
    /// (`research/birdbox-bench/README.md`, "What the boxes show").
    pub box_min_confidence: f32,
    /// Boxes of single calls (phrase gap 0) rather than of phrases (BirdBox's
    /// default gap of 0.05 s, which joins calls in one band into one box).
    pub box_calls: bool,
    /// The bird box under the pointer, and the one picked by a click or tap,
    /// by start time and lowest frequency (a box's place in the list changes
    /// with the settings). Both show the box's species scores.
    pub hover_box: Option<(f64, f64)>,
    pub picked_box: Option<(f64, f64)>,
}

/// The methods in the Calls tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DetectionMethod {
    /// Every method that suits the recording, one after another
    /// (`crate::classifier::combined`): the call detector, BirdNET+ V3.0 with
    /// bird boxes, and BattyBirdNET at 96 kHz or more.
    Combined,
    /// The call detector (`oversample_core::dsp::call_detect`).
    Inbuilt,
    /// BirdNET V2.4, birds and some other sounds.
    BirdNet,
    /// BattyBirdNET, bats for one region.
    Bats,
    /// Perch 2.0: birds, frogs, insects, some mammals and everyday sounds.
    Perch,
    /// BirdNET+ V3.0: birds, insects, frogs, mammals and some other sounds.
    /// The method for recordings under 96 kHz and for live sound, until the
    /// user picks one (`crate::detection_method`; the user's choice, 2026-12-02:
    /// Birds and bats stays an option until its bat boxes improve).
    #[default]
    BirdNetV3,
    /// "None" in the method menu: nothing is detected, and no results are
    /// listed or drawn. Results the other methods have for the file are held.
    Off,
}

/// What a [`DetectionMethod`] runs. Code that treats the kinds differently
/// matches on this, so a new kind does not compile until it has a case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodKind {
    /// "None": nothing runs.
    Off,
    /// The call detector.
    Inbuilt,
    /// Birds and bats: the call detector and two classifiers.
    Combined,
    /// One classifier.
    Classifier(Method),
}

impl DetectionMethod {
    pub fn kind(self) -> MethodKind {
        match self {
            DetectionMethod::Off => MethodKind::Off,
            DetectionMethod::Inbuilt => MethodKind::Inbuilt,
            DetectionMethod::Combined => MethodKind::Combined,
            DetectionMethod::BirdNet => MethodKind::Classifier(Method::BirdNet),
            DetectionMethod::Bats => MethodKind::Classifier(Method::Bats),
            DetectionMethod::Perch => MethodKind::Classifier(Method::Perch),
            DetectionMethod::BirdNetV3 => MethodKind::Classifier(Method::BirdNetV3),
        }
    }

    /// The classifier, for a method that is one classifier
    /// ([`MethodKind::Classifier`]).
    pub fn classifier(self) -> Option<Method> {
        match self.kind() {
            MethodKind::Classifier(m) => Some(m),
            MethodKind::Off | MethodKind::Inbuilt | MethodKind::Combined => None,
        }
    }
}

/// BirdNET and BattyBirdNET: model downloads, the run in progress, and results.
/// See `crate::classifier` for the calls that change it.
#[derive(Clone, Debug, Default, Store)]
pub struct ClassifierState {
    /// Download status per model file, keyed by `ModelFile::id`.
    pub downloads: std::collections::HashMap<&'static str, crate::classifier::DownloadStatus>,
    /// What the classifier is doing.
    pub run: crate::classifier::RunStatus,
    /// The part (seconds) that Analyse was pressed for in the run that `run`
    /// is of. `None`: the whole recording, or a part that makes the parts
    /// analysed all of it. Set together with `run` when a run starts.
    pub run_part: Option<(f64, f64)>,
    /// Results per file, channels read and method
    /// (`crate::classifier::run_key`). Read with `.with(..)`: runs are large.
    pub results:
        std::collections::HashMap<crate::classifier::RunKey, crate::classifier::ClassifierRun>,
    /// Embeddings per file, channels read and method: `EMBEDDING_LEN` floats
    /// per window, in window order.
    pub embeddings: std::collections::HashMap<crate::classifier::RunKey, Vec<f32>>,
    /// The location list per file id: the place and week from its metadata and
    /// the Geomodel's score per species there (`None` while being worked out).
    pub occurrence: std::collections::HashMap<u64, crate::classifier::Occurrence>,
    /// This device's latitude and longitude, once asked for (here, in the Bat
    /// book menu or in the Recordings library). Kept in memory for this session
    /// only; never saved or sent.
    pub device_position: Option<(f32, f32)>,
    /// The place for sound that has none of its own.
    pub place_choice: crate::classifier::my_place::PlaceChoice,
    /// The point last chosen on a map, here or in the Recordings library.
    pub map_point: Option<(f32, f32)>,
    pub locating: crate::classifier::my_place::Locating,
    /// Bumped by each run, rescore and cancel; older tasks stop when it changes.
    pub generation: u32,
    /// Bird boxes per file and channels read (`crate::classifier::boxes`),
    /// from the last BirdNET+ V3.0 Analyse that found them.
    pub boxes: std::collections::HashMap<
        crate::channel_choice::MeasuredChannels,
        crate::classifier::boxes::BoxRun,
    >,
    /// While a combined scan runs (`crate::classifier::combined`): its file,
    /// and which of its models is running, counted from 0, of how many.
    pub combined_stage: Option<(u64, usize, usize)>,
    /// What the live view is doing, for its status line.
    pub live: crate::live_embedding::LiveStatus,
    /// The file, channels and method whose results the live view is adding
    /// readings to while the file plays (`crate::classifier::played`); `None`
    /// once playback stops.
    pub live_filling: Option<crate::classifier::RunKey>,
}

/// Power-spectral-density panel settings.
#[derive(Clone, Debug, Store)]
pub struct PsdState {
    pub nfft: usize,
    pub apply_eq: bool,
    pub apply_notch: bool,
    pub apply_nr: bool,
    /// "Peak kHz".
    pub peak_range: crate::power_spectrum::PeakRange,
    /// Temporary frequency overlays from PSD hover: (freq_hz, label, color_css).
    pub hover_freqs: Vec<(f64, String, String)>,
}

/// The Voice tab, the pitch strip and the formant dots (`crate::voice`).
#[derive(Clone, Debug, Default, Store)]
pub struct VoiceState {
    /// The switch "Pitch and formants". Off at the start, and turned on when
    /// the Voice tab is first opened. Lasts for the session.
    pub show_on_spectrogram: bool,
    /// "Voice of" and the fields under it. Change it with
    /// `crate::voice::choose_settings`, which also stores it.
    pub settings: crate::voice::VoiceSettings,
    /// The Voice tab has been opened.
    pub used: bool,
    /// The Voice tab's latest measurement. Cleared when another sound is
    /// opened.
    pub result: Option<std::sync::Arc<crate::voice::VoiceResult>>,
    pub speech_file: crate::voice::SpeechFile,
}

/// The Calls tab and its marks (`crate::call_figures`).
#[derive(Clone, Debug, Default, Store)]
pub struct CallFiguresState {
    /// The marks over the spectrogram. Off at the start, and turned on when
    /// the tab is first opened. Lasts for the session.
    pub show_on_spectrogram: bool,
    /// The tab has been opened.
    pub used: bool,
    /// The calls that the tab lists. `None` while it is closed.
    pub listed: Option<crate::call_figures::Listed>,
    /// The call that the user chose. `None`: the loudest one.
    pub chosen: Option<crate::call_figures::Chosen>,
    /// The bat book species to compare with, and the file they were chosen for.
    /// `None`: the one that the recording is labelled with.
    pub species: Option<crate::call_figures::compared::Compared>,
    /// Sounds that are no bat calls are listed and drawn too. For the session.
    pub others: bool,
    /// The recording for which the tab lists other sounds because it found no
    /// bat call in the part.
    pub without_bats: Option<crate::pip::focus::SoundId>,
    /// The call that was last open in the tab. Kept when another tab is shown,
    /// for the Bat book tab.
    pub open_call: Option<std::sync::Arc<crate::call_figures::link::OpenCall>>,
    /// The call shown in the tab, with the species' typical call over it.
    pub shown: Option<std::sync::Arc<crate::call_figures::ShownCall>>,
    /// The figure in the tab that the pointer is on, shown in the picture.
    pub pointed: Option<std::sync::Arc<crate::call_figures::Pointed>>,
}

/// Project (.batproj) state.
#[derive(Clone, Debug, Store)]
pub struct ProjectState {
    /// Currently loaded .batproj project (None = no project open).
    pub current: Option<crate::project::BatProject>,
    /// Whether the project has unsaved changes.
    pub dirty: bool,
    /// Save status for UI feedback: "", "Saving...", "Saved".
    pub save_status: &'static str,
}

/// Google Drive copies of annotation and project files (`crate::cloud`).
/// Browser build only; in Tauri `available` stays false.
#[derive(Clone, Debug, Default, Store)]
pub struct DriveState {
    /// The server offers Google sign-in. False hides the settings block.
    pub available: bool,
    /// Whether it is known if sign-in is offered and if the user is signed in.
    pub sign_in_status: SignInStatus,
    pub signed_in: bool,
    /// A sign-in window is open and the app is waiting for it to finish.
    pub signing_in: bool,
    /// The browser did not open the sign-in window.
    pub popup_blocked: bool,
    /// The signed-in account's email address.
    pub email: Option<String>,
    /// Files whose changes have not reached Google Drive yet.
    pub waiting: usize,
    /// An upload is running.
    pub uploading: bool,
    /// Why the last Drive request failed, until one succeeds.
    pub problem: Option<DriveProblem>,
    /// The sign-in ended without the user signing out (the server answered
    /// 401, for example after access was withdrawn in the Google account).
    pub session_ended: bool,
    /// Goes up by one each time a project arrives from Drive, so that an
    /// open project list loads again.
    pub projects_changed: u32,
    /// Drive copies are off here (the desktop app for now):
    /// once signed in, only the read-only check runs.
    pub check_only: bool,
    /// The sign-in is kept after the app closes. False on a desktop with no
    /// credential store.
    pub persistent: bool,
    /// How the last desktop sign-in ended without signing in (cleared at
    /// the next attempt).
    pub sign_in_problem: Option<DriveSignInProblem>,
    /// While copies are off (`check_only`): what the read-only check of
    /// the account's Drive found.
    pub read_only_check: Option<DriveCheck>,
    /// Signed in: what is still only in the device store (made while signed
    /// out), which "Move to Google Drive" moves into the account. `None`
    /// until counted.
    pub device_only: Option<DeviceOnly>,
    /// "Move to Google Drive" is running.
    pub moving: bool,
    /// Files the last move could not move.
    pub move_failed: usize,
    /// The search server says the signed-in account is a site admin (Find
    /// recordings' Hide from search and its lists). Asked at each sign-in
    /// (`find_recordings::watch_site_admin`).
    pub search_admin: bool,
    /// The "Admin tools" setting: a site admin sees the admin rows, buttons and
    /// quality tags in Find recordings. Off, the dialog looks as it does for
    /// everyone else and sends no admin request. Kept in localStorage.
    pub admin_tools_on: bool,
    /// Recordings are uploaded when they are finished
    /// (`cloud::recordings::turn_on`).
    pub save_recordings: bool,
    /// Recordings that are uploaded now, wait, or have stopped.
    pub recording_uploads: Vec<crate::cloud::recordings::Upload>,
    /// Drive was full at the last upload that ended. Recordings that stopped
    /// before that stay stopped until Retry.
    pub full: bool,
    /// The files in the file list that are recordings in Google Drive, by their
    /// id in the list.
    pub recording_copies: std::collections::HashMap<u64, crate::cloud::recordings::DriveCopy>,
    /// The recordings in the account's Drive, newest first
    /// (`cloud::drive_library`). `None` until Drive has listed them.
    pub recordings: Option<Vec<crate::cloud::rules::library::Recording>>,
    /// Whether they are being listed.
    pub listing: DriveListing,
    /// Recordings from Drive that are being opened, or that could not be, by
    /// their id in Drive.
    pub openings: std::collections::BTreeMap<String, DriveOpening>,
    /// The system says whether the connection is Wi-Fi or mobile data (Android).
    pub network_known: bool,
}

impl DriveState {
    /// The "Admin tools" setting from localStorage; on by default.
    fn new() -> Self {
        Self {
            admin_tools_on: crate::settings::get_bool(
                crate::settings::keys::FIND_ADMIN_TOOLS,
                true,
            ),
            ..Self::default()
        }
    }
}

/// The answer to "is Google sign-in offered here, and is the user signed in?".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SignInStatus {
    /// Asked, no answer yet.
    #[default]
    Asked,
    /// The server could not be reached.
    NoAnswer,
    Known,
}

/// The request for the list of recordings in Google Drive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DriveListing {
    #[default]
    Done,
    Loading,
    Failed(crate::cloud::drive::DriveError),
}

/// How far the opening of a recording from Google Drive is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriveOpening {
    /// Percent.
    Downloading(u8),
    /// All of it is here.
    Opening,
    /// Why it could not be opened. It can be tried again.
    Failed(String),
}

impl DriveOpening {
    pub fn is_busy(&self) -> bool {
        matches!(self, DriveOpening::Downloading(_) | DriveOpening::Opening)
    }
}

/// Annotation sets and projects in the device store (see `DriveState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceOnly {
    pub annotations: usize,
    pub projects: usize,
}

impl DeviceOnly {
    pub fn is_empty(&self) -> bool {
        self.annotations == 0 && self.projects == 0
    }
}

/// What the read-only check of Google Drive found (the desktop app, while
/// it makes no copies): whether this app's client can see the
/// "Oversample" folder and the files the web app made (all under
/// `drive.file`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveCheck {
    Checking,
    Found { annotations: usize, projects: usize },
    NotFound,
    Failed,
}

/// How a desktop sign-in ended without signing in. (Cancel in the app is
/// not a problem and is not shown.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveSignInProblem {
    /// The user declined on Google's page.
    Denied,
    /// Android: Google does not know the app's package name and signing key.
    NotRegistered,
    /// The browser did not come back within the time limit.
    TimedOut,
    /// Anything else: no network, a refused request.
    Failed,
}

/// Why a Google Drive request failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveProblem {
    /// No answer, a server error or rate limiting.
    Unreachable,
    /// The Drive storage is full.
    Full,
    /// Drive refused the request.
    Refused,
    /// Drive no longer shows the "Oversample" folder, though files were
    /// synced with it before: nothing was compared or removed.
    FolderMissing,
    /// Most of the files synced before came back as deleted in one
    /// comparison (this many): nothing was removed.
    FilesMissing(usize),
}

/// Timeline / multi-file selection state.
#[derive(Clone, Debug, Store)]
pub struct TimelineState {
    /// Multi-selected file indices for timeline creation (separate from current_file_index).
    pub selected_file_indices: Vec<usize>,
    /// Active timeline view (when Some, spectrogram/waveform render in timeline mode).
    pub active: Option<crate::timeline::TimelineView>,
    /// Currently selected multitrack track label (None = primary/default).
    pub active_track: Option<String>,
    /// The Files tab's Select mode: a press on a file card selects it
    /// instead of opening it, as a Ctrl-click does. For phones and for
    /// anyone who does not know the Ctrl-click.
    pub selecting: bool,
    /// The files on the open timeline (indices into the loaded files).
    /// Placed one after another, they play in this order. Separate from
    /// `selected_file_indices`, which a Ctrl-click in the Files list changes.
    pub clip_file_indices: Vec<usize>,
    /// The one row of the open timeline that plays (`None`: all rows play,
    /// averaged). Only used while the timeline has several rows.
    pub only_row: Option<usize>,
    /// How the open timeline's clips are placed.
    pub arrangement: crate::project::Arrangement,
    /// `TimelineDefinition::id` of the open timeline in the project.
    pub active_definition_id: Option<String>,
    /// Show wall-clock time instead of file-relative time.
    pub show_clock_time: bool,
}

/// The spectrogram's size, CSS px. All zero until measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpectSize {
    pub w: f64,
    pub h: f64,
}

/// Bat Book reference subsystem state.
#[derive(Clone, Debug, Store)]
pub struct BatBookState {
    /// The drawn typical calls are shown: the lane between the kHz scale and
    /// the spectrogram, or the floating drawing on phones. The View bar's
    /// "Bat book" switch, the B key and the lane's close button set it. Also
    /// gates the once-per-file auto-select of the recording's species.
    pub open: bool,
    /// Auto or Manual(region). Drives `region` via an Effect.
    pub mode: crate::bat_book::types::BatBookMode,
    /// Effective region — set by the auto-resolve Effect or manual selection.
    pub region: crate::bat_book::types::BatBookRegion,
    /// Result of auto-resolution (None when in Manual mode).
    pub auto_resolved: Option<crate::bat_book::types::AutoResolved>,
    /// User's starred/favourite bat book regions.
    pub favourites: Vec<crate::bat_book::types::BatBookRegion>,
    /// Currently selected bat book entry IDs (several with Ctrl or Cmd).
    pub selected_ids: Vec<String>,
    /// A species is chosen to show: its calls in the lane and its text in
    /// the Bat book tab or the species card. Set when a species is
    /// selected, cleared when the last one is removed.
    pub ref_open: bool,
    /// Which kind of call the species panel shows and draws (search,
    /// approach, buzz or a social call). Falls back to search calls for a
    /// species without it.
    pub call_form: crate::bat_book::call_sketch::FormKey,
    /// With several species selected, the one the panel shows. None (or an
    /// id no longer selected) means the last selected.
    pub shown_id: Option<String>,
    /// The width the lane and the spectrogram share, and the spectrogram's
    /// height, CSS px. All zero while no spectrogram is shown. Decides
    /// whether there is a lane at all (`species_panel::text_below`).
    pub spect_size: SpectSize,
    /// Width of the lane of drawn calls, CSS px; 0 when there is no lane.
    /// The spectrogram's container passes it to CSS (`--bat-lane-w`), so
    /// the rows over and under the spectrogram keep lining up with it.
    pub lane_px: f64,
    /// On phones, the floating drawing's left edge in the spectrogram, CSS
    /// px, once the user has dragged it. None: at the right of the view.
    pub float_left: Option<f64>,
    /// The species card (the shown species' facts, description and a large
    /// drawing of its calls) is open: the species text on phones and in
    /// small windows (`species_panel::text_in_card`).
    pub info_open: bool,
    /// Why the drawn calls can't be seen at this zoom, if they can't. Set
    /// by the drawing, shown by the View bar control and the species text.
    pub panel_warning: Option<String>,
    /// Species the user added to the species menu's "Chosen species" list,
    /// kept in localStorage (`settings::keys::BAT_BOOK_CHOSEN`).
    pub chosen_ids: Vec<String>,
    /// Id (`LoadedFile::id`) of the file open when the user last chose a
    /// species from the species menu. The recording's own species is then
    /// not selected for that file, so turning the Bat book on doesn't
    /// replace the choice.
    pub picked_for_file: Option<u64>,
    /// Last-clicked bat book entry ID.
    pub last_clicked_id: Option<String>,
    /// When true, selecting bat book entries pushes their frequency focus override.
    pub auto_focus: bool,
}

/// Export / video-export UI state.
#[derive(Clone, Debug, Store)]
pub struct ExportState {
    /// Whether the export section is expanded/collapsed.
    pub section_open: bool,
    /// Selected export format: WAV or MP4.
    pub format: ExportFormat,
    /// Bit depth of WAV exports.
    pub wav_depth: WavExportDepth,
    /// Scale each exported file so its processed peak is -3 dBFS.
    pub normalize: bool,
    /// Progress of the WAV or MP4 export that is running (0.0 to 1.0), None = not exporting.
    pub progress: Option<f64>,
    /// The running export's status line, or its error for 10 s after it failed.
    pub status: Option<String>,
    /// Set to true to ask the running export to stop.
    pub cancel: bool,
    pub video_resolution: VideoResolution,
    pub video_fps: VideoFps,
    /// The user's own tick or untick of "3D". `None` until they change it:
    /// the video is then in 3D when the main view is
    /// (`video_export::in_3d`).
    pub video_3d: Option<bool>,
    /// The user's own tick or untick of "Waveform below" and of "Picture in
    /// picture", and of "Formants". `None` until they change it. Each is offered while the main
    /// view shows the thing, and is then ticked unless they untick it
    /// (`video_export::wave_pane`, `components::pip::video`,
    /// `video_export::formants`).
    pub video_wave_below: Option<bool>,
    pub video_pip: Option<bool>,
    pub video_formants: Option<bool>,
    pub video_calls: Option<bool>,
    pub video_codec: VideoCodec,
    /// Selected audio codec for video export.
    pub video_audio_codec: AudioCodecOption,
    /// Video view mode: static playhead vs scrolling.
    pub video_view_mode: VideoViewMode,
    /// Annotations drawn in the video.
    pub video_annotations: VideoAnnotations,
    /// The "Frequency range" choice as saved. An export uses "Same as the
    /// view" when this one is not offered for it
    /// (`video_export::effective_freq_range`).
    pub video_freq_range: VideoFreqRange,
    /// The user's own tick or untick of "Echo separation", and the export it
    /// was made for. It applies while that export's file, selection,
    /// selected annotations and the overlay switch stay the same; otherwise
    /// the default applies (`source_layers::export::checked`).
    pub video_source_layers: Option<(crate::source_layers::export::TickContext, bool)>,
}

/// Transform / DSP playback parameters (heterodyne, time-expansion, pitch
/// shift, zero-crossing) plus their BandFF-derived auto flags.
#[derive(Clone, Debug, Store)]
pub struct TransformState {
    pub het_frequency: f64,
    pub het_cutoff: f64,
    /// HET uses the comb of bands that covers the HFR band
    /// (`dsp::heterodyne::CombBands`, "Comb" in the HET panel), tuned by
    /// `het_comb`. The carrier, LP cutoff, count and spacing then have no
    /// effect.
    pub het_ssb_comb: bool,
    /// The comb's band width, the frequencies its bands are heard at, and
    /// whether they are spread out.
    pub het_comb: crate::dsp::heterodyne::CombTuning,
    /// Number of carriers when `het_ssb_comb` is off: 1, or 2 to 5 for a comb
    /// whose carriers each hear both sides (|call - carrier|).
    pub het_comb_count: u32,
    /// Spacing (Hz) between those carriers.
    pub het_comb_spacing: f64,
    /// When true, `het_ssb_comb`, the count and the spacing follow the HFR
    /// band and the LP cutoff.
    pub het_comb_auto: bool,
    pub het_interacting: bool,
    pub het_freq_auto: bool,
    pub het_cutoff_auto: bool,
    pub te_factor: f64,
    pub te_factor_auto: bool,
    pub ps_factor: PitchFactor,
    pub ps_factor_auto: bool,
    /// Added to every frequency after pitch shifting in PS mode, in Hz.
    /// Negative lowers.
    pub ps_offset_hz: f64,
    pub zc_factor: f64,
    /// The pitch shift and time expansion added to each mode.
    pub after: crate::after_mode::AfterModes,
    /// When true, the pitch shift added to HET is set by
    /// `mode_button::auto_het_pitch`.
    pub het_pitch_auto: bool,
}

/// Viewport: zoom, scroll, display frequency bounds, follow-cursor behaviour.
#[derive(Clone, Debug, Store)]
pub struct ViewState {
    pub zoom_level: f64,
    pub scroll_offset: f64,
    pub min_display_freq: Option<f64>,
    pub max_display_freq: Option<f64>,
    pub follow_cursor: bool,
    pub playhead_position: PlayheadPosition,
    pub follow_suspended: bool,
    pub follow_visible_since: Option<f64>,
    pub pre_play_scroll: f64,
    pub user_panned_during_playback: bool,
}

/// Bandpass / EQ filter + BandFF gutter settings.
#[derive(Clone, Debug, Store)]
pub struct FilterState {
    pub enabled: bool,
    pub band_mode: BandMode,
    pub freq_low: f64,
    pub freq_high: f64,
    pub db_below: f64,
    pub db_selected: f64,
    pub db_harmonics: f64,
    pub db_above: f64,
    pub hovering_band: Option<u8>,
    pub quality: FilterQuality,
    pub bandpass_mode: BandpassMode,
    pub bandpass_range: BandpassRange,
    /// Which formants PASS follows with [`BandpassRange::Formants`], and how.
    /// The same for all recordings.
    pub formants: crate::dsp::formant_follow::FormantPass,
    /// The last fixed band of PASS, in Hz, for when it is chosen again
    /// (`crate::pass_band`). While it is in use its edges are `freq_low` and
    /// `freq_high`.
    pub fixed_band: Option<(f64, f64)>,
    /// BandFF frequency range. SENTINEL INVARIANT: the focus is "active" iff
    /// `band_ff_freq_hi > band_ff_freq_lo`; the inactive state is encoded as a
    /// zero-width range (typically `0.0 == 0.0`). Do NOT test `lo == 0.0` raw —
    /// read the pair through [`AppState::band_ff_range`] /
    /// [`AppState::band_ff_range_untracked`], which return `Some((lo, hi))` only
    /// when active. (Mirrors `FocusRange::is_active`.)
    pub band_ff_freq_lo: f64,
    pub band_ff_freq_hi: f64,
    /// The peak the band was set around, while the band is active and the
    /// peak is inside it (`FocusRange::mark`).
    pub band_ff_mark: Option<f64>,
    /// True while the user is live-dragging the band gutter.
    pub band_ff_dragging: bool,
}

/// The gain (dB) that the Gain switch gives the live mic the first time.
pub const LIVE_GAIN_DB: f64 = 12.0;

/// Gain settings: audio playback/live gain + waveform-view (visual) gain.
#[derive(Clone, Debug, Store)]
pub struct GainState {
    pub db: f64,
    /// Stashed gain for the other HFR state (swapped on HFR toggle).
    pub db_stash: f64,
    /// Whether the live mic is heard with `live_db`: the Gain switch while the mic is on.
    pub live_on: bool,
    /// Manual gain (dB) applied while live listening / recording.
    pub live_db: f64,
    pub auto: bool,
    pub mode: GainMode,
    /// Remembers last auto-gain mode so toggle restores it.
    pub mode_last_auto: GainMode,
    /// Where to measure peak for AutoPeak gain mode.
    pub peak_source: PeakSource,
    /// Cache for recently computed selection peak values.
    pub selection_peak_cache: crate::audio::peak::PeakCache,
    /// Peak of the first 30 s after the playback filters and mode, for the
    /// "DSP" peak source.
    pub processed_peak_cache: crate::audio::peak::ProcessedPeakCache,
    /// Whether a peak scan is currently in progress (for UI indicator).
    pub peak_scanning: bool,
    /// The Full-wave Auto gain in dB that the playing stream of file `.0`
    /// keeps, because the whole-file peak that arrived while it played
    /// would raise it. Auto gain only comes down during playback; the
    /// higher gain applies from the next play. `None` once playback ends.
    pub held_auto_db: Option<(u64, f64)>,
    /// Waveform-view gain (visual only, independent of audio gain).
    pub wave_view_db: f64,
    pub wave_view_auto: bool,
}

/// Single-import prelude for the generated `#[derive(Store)]` accessor traits.
/// Consumers `use crate::state::store_fields::*;` once instead of importing each
/// `FooStateStoreFields` trait individually. Extend as more groups migrate.
pub mod store_fields {
    pub use super::{
        AnnotationsStateStoreFields, BatBookStateStoreFields, CallDetectionStateStoreFields,
        ChromaStateStoreFields, DialogsStateStoreFields, DisplayStateStoreFields,
        ExportStateStoreFields, FilterStateStoreFields, FlowStateStoreFields, GainStateStoreFields,
        InteractionStateStoreFields, LibraryStateStoreFields, MicStateStoreFields,
        NoiseReduceStateStoreFields, NotchStateStoreFields, PanelsStateStoreFields,
        PlaybackStateStoreFields, ProjectStateStoreFields, PsdStateStoreFields,
        RecordingMetaStateStoreFields, ResonatorStateStoreFields, SpectStateStoreFields,
        StatusStateStoreFields, TimelineStateStoreFields, TransformStateStoreFields,
        ViewModeStateStoreFields, ViewStateStoreFields,
    };
    // Its own line, so adding it did not reflow the list above.
    pub use super::ClassifierStateStoreFields;
    pub use super::DriveStateStoreFields;
    pub use super::CallFiguresStateStoreFields;
    pub use super::VoiceStateStoreFields;
    pub use crate::region::RegionStateStoreFields;
    pub use crate::scenes::apply::SceneStateStoreFields;
    pub use crate::sound_models::SoundModelsStateStoreFields;
    pub use crate::source_layers::SourceLayersStateStoreFields;
}

/// Microphone capture + recording lifecycle (independent listen + record).
#[derive(Clone, Debug, Store)]
pub struct MicState {
    /// What the mic is doing, and which entry shows it. Read it through the
    /// questions in `crate::live_state`, and change it only there.
    pub live: crate::live_state::Live,
    pub sample_rate: u32,
    pub samples_recorded: u64,
    pub bits_per_sample: u16,
    /// Samples are IEEE float (with `bits_per_sample` 32), not integer PCM.
    pub is_float: bool,
    /// 0 = auto (device default).
    pub max_sample_rate: u32,
    /// Maximum seconds of listen buffer to capture on long-press record.
    pub preroll_buffer_secs: u32,
    pub mode: MicMode,
    /// The rates the chosen native mic's hardware records at, lowest first,
    /// from the device list's `hardware_rates`. Empty when not known (no mic
    /// queried yet, a host that lists converted rates, Direct USB, browser).
    /// The Max sample rate list offers only these when there are any.
    pub hardware_rates: Vec<u32>,
    /// Generation counter for the live processing loop (older loops self-exit).
    pub processing_gen: u32,
    /// Number of pre-roll samples captured from the listen buffer on long-press.
    pub preroll_samples: usize,
    /// Wall-clock ms when the long-press gesture started.
    pub gesture_start_ms: Option<f64>,
    /// Wrapping counter incremented by setInterval(100ms) while recording.
    pub timer_tick: u32,
    /// Current mic device name (populated on open or query).
    pub device_name: Option<String>,
    /// Per-device auto-detected effective bit depth (device name -> bits),
    /// loaded from + persisted to localStorage. Lets the UI show "appears to be
    /// N-bit" for a device seen in any prior session, and record at that depth.
    pub bit_depths: std::collections::HashMap<String, u16>,
    /// Per-device MANUAL bit-depth override (device name -> forced bits). Absent
    /// = Auto (use detection). Set via the chooser, applied on record.
    pub bit_depth_override: std::collections::HashMap<String, u16>,
    /// Connection type: "USB", "Internal", "Bluetooth", etc.
    pub connection_type: Option<String>,
    /// USB mic manufacturer name (from USB descriptors), if available.
    pub manufacturer: Option<String>,
    /// Whether a USB audio device is currently connected.
    pub usb_connected: bool,
    /// What Auto mode resolved to (Cpal or RawUsb).
    pub effective_mode: MicMode,
    /// Target scroll offset during recording (rAF interpolates toward it).
    pub recording_target_scroll: f64,
    /// Epoch ms until which the waterfall smooth-scroll leaves scroll alone.
    pub scroll_user_pan_until: f64,
    /// Rightmost spectrogram column with actual data during recording.
    pub live_data_cols: usize,
    /// User's preferred device name for mic input. None = system default.
    pub selected_device: Option<String>,
    /// Whether the mic chooser modal dialog is visible.
    pub show_chooser: bool,
    /// User dismissed the "Mic detected" chip for this session.
    pub chip_dismissed: bool,
    /// A USB device was just hot-plugged and the user hasn't opened the chooser
    /// yet — drives a "new device" badge on the mic button. Cleared when the
    /// chooser opens or the device detaches.
    pub new_device_available: bool,
    /// Bumped on every USB hot-plug (attach or detach) so an already-open mic
    /// chooser can re-enumerate its device lists.
    pub hotplug_seq: u32,
    /// content:// URI (Android MediaStore) of the recording reserved at record
    /// start, kept so the streaming finalizer can read the saved file back for
    /// display (the file lives only in public storage). `None` off-mobile or
    /// when the shared entry wasn't created. Taken out at the stop.
    pub pending_shared_uri: Option<String>,
    /// Peak audio level from mic (0.0..1.0).
    pub peak_level: f32,
    /// Mic acquisition strategy (Ask, Selected, Browser, None).
    pub strategy: MicStrategy,
    /// Which backend is handling mic audio.
    pub backend: Option<MicBackend>,
    /// State of mic acquisition lifecycle.
    pub acquisition_state: MicAcquisitionState,
    /// Pending mic action (Monitor or Record).
    pub pending_action: Option<MicPendingAction>,
    /// The recordings that are being stopped and saved. A save is added before
    /// the recording turns off, so that Android's foreground service, which
    /// keeps the app running in the background, stays on until the file is
    /// saved. Changed only in `crate::live_state`.
    pub saves: Vec<crate::live_state::Save>,
    /// The presses of Monitor, Record and "New live recording" that are under way.
    /// Android's foreground service stays on for Monitor and Record: it can't be started
    /// again while the app is in the background. Changed only in `microphone/starts.rs`.
    pub starts_under_way: Vec<crate::audio::microphone::StartOf>,
    /// How many "To memory" recordings are being written to a file after their
    /// stop (`record_to::needs_file`). Android's foreground service stays on for
    /// them: `saves` ends when the native side has given the samples.
    pub file_writes: u32,
    /// The recording under way, or else the last one, is "To memory". The Record
    /// menu is for the next one. Native mics only.
    pub last_to_memory: bool,
    /// The entry of the recording that stopped last, for
    /// `file_status::offered_unsaved`.
    pub last_recording: Option<u64>,
    /// A recording has been saving for more than a second (the apps only):
    /// "Saving recording…" shows until the save ends. See `mic_backend::begin_save`.
    pub slow_save: bool,
    /// Maximum bit depth for mic recording (0 = auto).
    pub max_bit_depth: u16,
    /// Mono or stereo channel mode for mic recording.
    pub channel_mode: ChannelMode,
    /// The channels to record from each device with more than 2 channels, by
    /// device name. A device with no entry records channels 1 and 2 in stereo.
    pub channel_picks: std::collections::HashMap<String, ChannelPick>,
    /// Channels in the widest input setting of the native (cpal) mic, from
    /// its device list entry or from opening it. 0 when not known.
    pub cpal_device_channels: u32,
    /// Channels in the widest input setting of the connected USB device, as
    /// read from its descriptors. 0 when not known.
    pub usb_device_channels: u32,
    /// The names the connected USB device gives its channels (one for each of
    /// `usb_device_channels`), read once per plug. Empty when it names none.
    pub usb_channel_names: Vec<String>,
    /// The input report of a connected Portacapture X8 on the patched
    /// firmware, read once per plug. `None` on any other device.
    pub usb_x8_report: Option<oversample_core::audio::x8_report::X8Report>,
    /// Why the last attempt to connect the Batchi Bat Mic over WebUSB failed.
    pub webusb_problem: Option<WebUsbProblem>,
    /// Information about the selected mic device.
    pub device_info: Option<MicDeviceInfo>,
    /// When true, mic input is processed but the speakers stay silent.
    pub mute_output: bool,
}

/// Recording metadata / privacy: GPS, device id, home-wifi suppression.
#[derive(Clone, Debug, Store)]
pub struct RecordingMetaState {
    /// Whether GPS location embedding is enabled (persisted).
    pub gps_enabled: bool,
    /// GPS location acquired at recording start (cleared after finalization).
    pub location: Option<GpsLocation>,
    /// WiFi SSIDs where location embedding is suppressed (persisted).
    pub home_wifi_ssids: Vec<String>,
    /// Whether to include phone model in recording metadata (persisted).
    pub device_model_enabled: bool,
    /// Cached device manufacturer (Android only).
    pub cached_make: Option<String>,
    /// Cached device model (Android only).
    pub cached_model: Option<String>,
}

/// Spectrogram display + colormap settings (applied at render time).
#[derive(Clone, Debug, Store)]
pub struct SpectState {
    /// Spectrogram display mode (linear / optical-flow / etc).
    pub display: SpectrogramDisplay,
    /// dB floor. Values below this map to black.
    pub floor_db: f32,
    /// dB range. floor + range = ceiling.
    pub range_db: f32,
    /// Gamma curve (1.0 = linear).
    pub gamma: f32,
    /// Additive dB gain offset.
    pub gain_db: f32,
    /// Show tile debug overlay (borders, LOD labels).
    pub debug_tiles: bool,
    /// FFT window mode (single size or multi-resolution).
    pub fft_mode: FftMode,
    /// Draw the loudest-frequency line over the spectrogram (placed by the
    /// reassignment method; see `canvas::reassign_line`).
    pub loudest_freq_line: bool,
    /// "Smear" under FFT Size, for the Dual FFT.
    pub smear: SmearShown,
    /// The 3D switch. [`crate::view_3d::shown`] says whether the picture is
    /// in 3D now.
    pub view_3d: bool,
    /// How far the 3D picture leans back, in degrees. 0 is seen from straight
    /// above.
    pub tilt_3d: f64,
    /// Height of the loudest sound in the 3D picture, in percent of the
    /// picture's height.
    pub height_3d: f64,
    /// How far up the 3D picture the low frequencies are see-through, in percent
    /// of the kHz range in view. 0 is off.
    pub see_through_3d: f64,
    /// How solid the see-through part of the 3D picture is at the front edge, in
    /// percent.
    pub front_opacity_3d: f64,
    /// Colormap preference (when not overridden by HFR/flow).
    pub colormap_preference: Colormap,
    /// Colormap preference used when HFR mode is active.
    pub hfr_colormap_preference: Colormap,
    /// Range follows the selected file's noise floor (see
    /// `AppState::spect_floor_range`). Moving the Range slider turns it off.
    pub auto_range: bool,
    /// Each file's measured noise floor, by `LoadedFile::id`. Measured once
    /// per file, so the Auto range doesn't move while tiles load.
    pub noise_floors: std::collections::HashMap<u64, NoiseFloorEstimate>,
}

/// A file's noise floor in dBFS per FFT bin, at the FFT size it was measured
/// with (per-bin noise moves 3 dB per doubling of FFT size). `dbfs` is NaN
/// when the file had no sound to measure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoiseFloorEstimate {
    pub fft_size: usize,
    pub dbfs: f32,
}

/// Annotation subsystem: store, selection, drag/drop, resize, undo, editing.
#[derive(Clone, Debug, Store)]
pub struct AnnotationsState {
    pub store: AnnotationStore,
    pub dirty: bool,
    pub selected_ids: Vec<AnnotationId>,
    /// Anchor for shift-click range selection in the annotation tree.
    pub last_clicked_id: Option<AnnotationId>,
    /// When true, finalizing a transient selection sets the frequency focus to match.
    pub selection_auto_focus: bool,
    /// When true, clicking an annotation pushes its frequency focus override.
    pub auto_focus: bool,
    /// When true, export uses each region's own freq bounds for DSP (else global HFR).
    pub export_use_region_focus: bool,
    /// Id of annotation currently being dragged in the sidebar tree.
    pub dragging_id: Option<AnnotationId>,
    /// Drop target: (target_id, position "before"/"after"/"inside").
    pub drop_target: Option<(AnnotationId, DropPosition)>,
    /// Undo/redo stack for annotation operations.
    pub undo_stack: UndoStack,
    /// Active annotation resize drag: (annotation_id, handle position).
    pub drag_handle: Option<(AnnotationId, ResizeHandlePosition)>,
    /// Hovered annotation resize handle (for cursor + highlight).
    pub hover_handle: Option<(AnnotationId, ResizeHandlePosition)>,
    /// Snapshot of original bounds before resize drag.
    pub drag_original: Option<(f64, f64, Option<f64>, Option<f64>)>,
    /// Whether the annotation label editing panel is active.
    pub editing: bool,
    /// True when editing a just-created annotation (Escape = cancel/delete).
    pub is_new_edit: bool,
    /// Whether saved annotations are drawn on the spectrogram.
    pub visible: bool,
    /// Whether the audio file's own cue points or chapters are drawn (the
    /// "Cue points" overlay). Session only.
    pub cues_shown: bool,
}

/// Display-DSP / spectrogram-processing settings: the XForm toggle + its
/// per-stage display-processing panel, decimation, and saved ZC/normal states.
#[derive(Clone, Debug, Store)]
pub struct DisplayState {
    // Display-affecting checkboxes (spectrogram intensity).
    pub auto_gain: bool,
    pub eq: bool,
    pub noise_filter: bool,
    /// Compute spectrogram tiles from DSP-transformed audio (pitch shift, het, …).
    pub transform: bool,
    // Saved display settings restored on ZC enter/leave.
    pub zc_saved_auto_gain: bool,
    pub zc_saved_eq: bool,
    pub zc_saved_noise_filter: bool,
    pub normal_saved_auto_gain: bool,
    pub normal_saved_eq: bool,
    pub normal_saved_noise_filter: bool,
    /// Master toggle for the XForm display-processing panel. When on, the
    /// spectro-like view is computed from DSP-transformed audio and the
    /// per-stage filter modes below drive the effective display_* signals.
    pub xform_enabled: bool,
    pub filter_eq: DisplayFilterMode,
    pub filter_notch: DisplayFilterMode,
    pub filter_nr: DisplayFilterMode,
    pub filter_transform: DisplayFilterMode,
    pub filter_gain: DisplayFilterMode,
    pub filter_decimate: DisplayFilterMode,
    /// Extra dB boost applied to spectrogram display from Auto/Same gain modes.
    pub gain_boost: f32,
    /// Target decimation sample rate in Hz (Custom mode; Auto derives from transform).
    pub decimate_rate: u32,
    /// Effective decimation target rate resolved from `filter_decimate` (0 = none).
    pub decimate_effective: u32,
    /// Browser's default audio output sample rate.
    pub browser_sample_rate: u32,
    /// Auto-learned noise floor for display (from first ~500ms of file).
    pub auto_noise_floor: Option<crate::dsp::spectral_sub::NoiseFloor>,
}

/// Sidebar / panel chrome (left + right sidebars, layer panel, status bar).
#[derive(Clone, Debug, Store)]
pub struct PanelsState {
    pub right_tab: RightSidebarTab,
    pub right_collapsed: bool,
    pub right_width: f64,
    pub right_dropdown_open: bool,
    pub metadata_view: MetadataView,
    /// Left (main) sidebar collapsed.
    pub left_collapsed: bool,
    /// Left (main) sidebar width.
    pub left_width: f64,
    pub left_tab: LeftSidebarTab,
    /// Which floating layer panel is currently open.
    pub layer_panel_open: Option<LayerPanel>,
    /// Mobile-only "Hear" bottom sheet (playback mode + band + level).
    pub hear_sheet_open: bool,
    /// Whether the analysis/status bar is visible (persisted).
    pub show_status_bar: bool,
}

/// Modal dialogs / one-time hint visibility flags.
#[derive(Clone, Debug, Store)]
pub struct DialogsState {
    /// The Settings window (`components/settings_modal.rs`) is open.
    pub settings_open: bool,
    pub privacy_settings: bool,
    pub about: bool,
    pub background_audio_hint: bool,
    /// Persisted: background-audio guidance already dismissed.
    pub background_hint_dismissed: bool,
    pub notif_rationale: bool,
    /// Persisted: notification rationale already surfaced.
    pub notif_perm_asked: bool,
    /// The notice that Android hides the capture notification (notifications
    /// off) is showing.
    pub notif_hidden_notice: bool,
    /// Persisted: that notice was closed; it is not shown again.
    pub notif_hidden_notice_dismissed: bool,
    /// The notice that Android's Microphone permission is refused is showing.
    pub mic_access_notice: bool,
    /// The notice that the last recording was saved without a location
    /// because privacy zones are set and precise location is off is showing.
    pub precise_location_notice: bool,
    pub xc_browser_open: bool,
    pub wiki_browser_open: bool,
    /// The "Find recordings" dialog (combined species search).
    pub find_recordings_open: bool,
    /// The recordings in the user's Google Drive.
    pub drive_recordings_open: bool,
    /// The unsaved recordings that `components/close_dialog.rs` asks about.
    pub close_asked: crate::closing::Asked,
    /// Region shown in the 3D spectrogram dialog; `None` when it is closed.
    pub surface_3d: Option<Selection>,
    /// A synthesizer's Options with a file's settings; `None` when they are closed.
    /// Set by `components::synth_options::open_page`.
    pub synth_page: Option<crate::components::synth_options::SynthPage>,
    /// The HFR tutorial step on screen; `None` when the tutorial is closed.
    pub hfr_tour_step: Option<crate::components::hfr_tour::TourStep>,
    /// The "play without HFR" card above the Play button is showing.
    pub hfr_nudge: bool,
    /// The card has been shown this session (it shows at most once).
    pub hfr_nudge_shown: bool,
    /// Persisted: the card may show (Settings > Playback). "Don't show again"
    /// turns it off.
    pub hfr_nudge_enabled: bool,
    /// The "quiet playback" card above the Play button is showing
    /// (`components::gain_nudge`).
    pub gain_nudge: bool,
    /// That card has been shown this session (it shows at most once).
    pub gain_nudge_shown: bool,
    /// Persisted: that card may show (Settings > Playback).
    pub gain_nudge_enabled: bool,
}

/// Loaded-file library + load queue.
#[derive(Clone, Store)]
pub struct LibraryState {
    pub files: Vec<LoadedFile>,
    pub current_index: Option<usize>,
    pub sort_mode: FileSortMode,
    pub show_previews: bool,
    pub loading: Vec<LoadingEntry>,
    pub loading_next_id: u64,
    /// Per-file viewport, focus selections, view history, bookmarks and
    /// selection, keyed by `LoadedFile.id` (cross-file state-scoping side-table). A closed
    /// file's entry is removed.
    pub per_file_view: std::collections::HashMap<u64, PerFileScope>,
    /// Ids (`LoadedFile.id`) of the recordings whose Save is running
    /// (`live_recording::save_unsaved_recording`). A second Save of the same
    /// recording does nothing until the first one ends.
    pub saving_recordings: Vec<u64>,
}

/// Playback / transport state.
#[derive(Clone, Store)]
pub struct PlaybackState {
    pub mode: PlaybackMode,
    /// Extra ctrl-click-selected modes (in addition to `mode`).
    pub modes_extra: Vec<PlaybackMode>,
    /// HFR temporarily paused for a 1:1 play in a multi-mode selection.
    pub paused_hfr_for_normal: bool,
    pub is_playing: bool,
    /// Frozen waiting for streaming chunks to decode.
    pub is_buffering: bool,
    pub playhead_time: f64,
    pub active_selection: Option<Selection>,
    /// The next Play goes on from `playhead_time` (`playback::pause`,
    /// `playback::go_to`). None while playing and after Stop.
    pub held: Option<HeldPlayback>,
    /// Where playback last started, in the main view's seconds: "Last play
    /// start" in the Rewind menu. A start at the beginning of the recording
    /// does not replace another one.
    pub last_start: Option<f64>,
    /// Where the Stop button goes back to: the time at which what plays began, or was
    /// moved to by a press on the picture. `None` for the play button of an annotation.
    pub stop_returns_to: Option<f64>,
    /// Where Rewind last put a playhead that was moving, and when (`now_ms`): another
    /// press soon after it goes back further (`playback::rewind_to`).
    pub rewound: Option<(f64, f64)>,
    pub start_mode: PlayStartMode,
    pub record_mode: RecordMode,
    pub from_here_time: f64,
    /// What a play button on the selection or an annotation is playing.
    /// None for any other playback.
    pub item: Option<PlayingItem>,
}

/// Playback that waits at the playhead for the next Play.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldPlayback {
    /// Pause was pressed. False when the playhead was put somewhere while
    /// nothing played (Rewind, or a mark).
    pub paused: bool,
    /// The playhead was moved after the pause: the next Play is a new start.
    pub moved: bool,
    /// The range that plays, whose end stops playback. None: to the end.
    pub range: Option<Selection>,
    /// What the play button beside a "..." button was playing.
    pub item: Option<PlayingItem>,
}

/// What a play button beside a selection's or annotation's "..." button
/// plays.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayingItem {
    /// The annotation; None for the selection, and for a bird.
    pub annotation: Option<crate::annotations::AnnotationId>,
    /// The scientific name of a row of `components::birds_in_file`.
    pub bird: Option<String>,
    /// The annotation's own play setting, used instead of the app's.
    pub setting: Option<crate::annotations::PlaySetting>,
}

/// Transient status / debug log / platform + viewport detection / file-hash.
#[derive(Clone, Debug, Store)]
pub struct StatusState {
    pub message: Option<String>,
    pub level: StatusLevel,
    /// The message that is shown until the user closes it
    /// (`AppState::show_lasting_toast`). Another message takes its place.
    pub lasting: Option<String>,
    /// Debug log entries: (timestamp_ms, level, message).
    pub debug_log: Vec<(f64, String, String)>,
    pub is_mobile: bool,
    /// A phone held sideways (`is_sideways_phone`). `is_mobile` is then true
    /// too. The buttons of the bottom toolbar are in a column at the left.
    pub sideways: bool,
    /// True when the browser viewport is pinch-zoomed in.
    pub viewport_zoomed: bool,
    /// (offset_top, offset_left, vp_width, scale) for placing the zoom-out button.
    pub visual_viewport_rect: (f64, f64, f64, f64),
    /// Whether a full hash computation (Layer 3/4) is running.
    pub hash_computing: bool,
    /// Why the control just tapped is off (`crate::off`), shown beside it.
    pub off_bubble: Option<crate::off::Bubble>,
}

/// Pointer / selection / drag interaction state.
#[derive(Clone, Store)]
pub struct InteractionState {
    pub selection: Option<Selection>,
    pub last_selection: Option<Selection>,
    pub is_dragging: bool,
    /// True while any pointer button is held down on the spectrogram canvas.
    pub pointer_is_down: bool,
    pub mouse_freq: Option<f64>,
    pub mouse_canvas_x: f64,
    pub mouse_in_label_area: bool,
    pub label_hover_opacity: f64,
    pub canvas_tool: CanvasTool,
    pub spec_drag_handle: Option<SpectrogramHandle>,
    pub spec_hover_handle: Option<SpectrogramHandle>,
    pub axis_drag_start_freq: Option<f64>,
    pub axis_drag_current_freq: Option<f64>,
    pub cursor_time: Option<f64>,
    pub active_focus: Option<ActiveFocus>,
    pub selection_overflow_open: bool,
    pub annotation_overflow_open: bool,
}

/// View mode / navigation / overview / focus-stack / misc render state.
#[derive(Clone, Store)]
pub struct ViewModeState {
    pub channel_view: ChannelView,
    pub hfr_enabled: bool,
    pub waveform_view: WaveformView,
    /// Wave view, Simple mode, 2-channel files: draw the left and right
    /// channels overlaid instead of their mono mix. Display only; playback
    /// keeps the Channels setting.
    pub wave_overlay_lr: bool,
    /// Wave view, Stacked bands mode: draw every lane at the loudest lane's
    /// scale, so loudness can be compared between bands. Off: each lane is
    /// scaled on its own and shows how many dB it is magnified.
    pub wave_lanes_shared: bool,
    /// Show the waveform under the spectrogram. `wave_below::shown` says
    /// whether it is shown now.
    pub wave_below: bool,
    /// Height of the waveform under the spectrogram, in percent of the
    /// view's height.
    pub wave_below_pct: f64,
    /// The picture-in-picture boxes that are switched on (`crate::pip`).
    pub pip_pulse: bool,
    pub pip_spectrum: bool,
    pub pip_map: bool,
    pub pip_formants: bool,
    pub pip_drawing: bool,
    pub pip_garden: bool,
    pub pip_birds: bool,
    /// One of them fills the window or the screen, so nothing under it needs drawing. The
    /// play position when it began to, seconds.
    pub pip_covers: Option<f64>,
    /// Which of the drawings the Line drawing box has.
    pub pip_drawing_style: crate::pip::LineStyle,
    /// The parts of the drawings that are turned off.
    pub pip_drawing_off: crate::pip::LinePartsOff,
    /// The parts of the Abstract view that are turned off.
    pub abstract_off: crate::pip::LinePartsOff,
    /// Which frequencies the Abstract view shows.
    pub abstract_hears: crate::abstract_view::Hears,
    /// The pulse box draws the Bat book's typical call on top of the pulse,
    /// not beside it.
    pub pip_call_on_pulse: bool,
    /// Where each picture-in-picture box is and how large.
    pub pip_places: crate::pip::place::PipPlaces,
    /// The part of the spectrogram that the pulse box shows enlarged.
    pub pip_pulse_mark: Option<crate::pip::Marked>,
    /// The seconds across the pulse box's picture that the user has chosen,
    /// and what was open then.
    pub pip_pulse_zoom: Option<(crate::pip::focus::Opened, f64)>,
    pub overview_view: OverviewView,
    pub nav_history: VecDeque<NavEntry>,
    pub nav_index: usize,
    pub bookmarks: Vec<Bookmark>,
    /// Incrementing this triggers a spectrogram redraw.
    pub tile_ready_signal: u32,
    /// Generation counter for background preload.
    pub bg_preload_gen: u32,
    /// Actual pixel width of the main spectrogram canvas.
    pub spectrogram_canvas_width: f64,
    pub main_view: MainView,
    /// The spectrogram kind (`MainView::SPECTROGRAM_KINDS`) shown most
    /// recently. The View bar's first button returns to it from Wave or Dots.
    pub last_spectrogram_kind: MainView,
    /// The view shown before a .zc file switched to Dots by itself. When a
    /// file that is not .zc becomes current while Dots is still shown, this
    /// view comes back. Cleared when the user picks a view.
    pub zc_auto_from: Option<MainView>,
    /// Output frequency range to highlight (set by hover in HFR panel).
    pub output_freq_highlight: Option<(f64, f64)>,
    pub output_snap: OutputSnap,
    /// Whether "Fine output adjustment" is open in the mode settings panels.
    pub fine_output_open: bool,
    /// When false, the Range button is hidden at full range.
    pub always_show_view_range: bool,
    pub shield_style: ShieldStyle,
    /// Layered frequency-focus stack.
    pub focus_stack: crate::focus_stack::FocusStack,
    /// Hide all overlays while holding backtick.
    pub clean_view: bool,
    /// Whether the low-gain ADC stretches are drawn on the spectrogram (the
    /// "Low-gain ADC" overlay). Session only.
    pub low_gain_shown: bool,
}

// ── AppState ─────────────────────────────────────────────────────────────────

/// Global application state — a `Copy` context handle whose fields are all
/// cohesive `#[derive(Store)]` groups (reactive_stores). Access a field via
/// `state.<group>.<subfield>().get()/.set()` etc. (the former ~290 flat
/// `RwSignal`s now live as subfields of these groups). Shared via Leptos
/// context; `provide_context`/`expect_context::<AppState>()`.
///
/// NB (reactive_stores): all subfields of one group share one borrow cell —
/// never access a sibling subfield inside a `.update()/.with()/.read()` guard
/// on the same group (the inner write silently no-ops). Hoist it out.
#[derive(Clone, Copy)]
pub struct AppState {
    /// Loaded-file library + load queue.
    pub library: Store<LibraryState>,
    /// Playback / transport state.
    pub playback: Store<PlaybackState>,
    /// Pointer / selection / drag interaction state.
    pub interaction: Store<InteractionState>,
    /// View mode / navigation / focus-stack / misc render state.
    pub viewmode: Store<ViewModeState>,
    /// Viewport: zoom, scroll, display freq bounds, follow-cursor.
    pub view: Store<ViewState>,
    /// Spectrogram display + colormap settings.
    pub spect: Store<SpectState>,
    /// Display-DSP / spectrogram-processing settings.
    pub display: Store<DisplayState>,
    /// Optical-flow overlay settings.
    pub flow: Store<FlowState>,
    /// Chromagram view settings.
    pub chroma: Store<ChromaState>,
    /// Resonator-view settings.
    pub resonator: Store<ResonatorState>,
    /// Transform / DSP playback parameters (het, TE, PS, ZC + auto flags).
    pub transform: Store<TransformState>,
    /// Bandpass / EQ filter + BandFF gutter settings.
    pub filter: Store<FilterState>,
    /// Gain (audio + waveform-view) settings.
    pub gain: Store<GainState>,
    /// Notch noise-filtering settings.
    pub notch: Store<NotchState>,
    /// Spectral-subtraction noise-reduction settings.
    pub noise_reduce: Store<NoiseReduceState>,
    pub denoise: Store<DenoiseState>,
    /// Bat call detection results and settings.
    pub call_detection: Store<CallDetectionState>,
    /// BirdNET / BattyBirdNET downloads, runs and results (`crate::classifier`).
    pub classifier: Store<ClassifierState>,
    /// PSD (Power Spectral Density) panel settings.
    pub psd: Store<PsdState>,
    /// Mic capture + recording lifecycle.
    pub mic: Store<MicState>,
    /// The tracked answers about `mic.live` and `mic.saves` (`crate::live_state`).
    pub live_memos: crate::live_state::LiveMemos,
    /// Recording metadata / privacy: GPS, device id, home-wifi.
    pub recording_meta: Store<RecordingMetaState>,
    /// Annotation subsystem (store / selection / drag / resize / undo).
    pub annotations: Store<AnnotationsState>,
    /// Project (.batproj) state.
    pub project: Store<ProjectState>,
    /// Google Drive copies of annotation and project files.
    pub drive: Store<DriveState>,
    /// Voice tab: settings and the latest measurement.
    /// Which part of the sound the sidebar's tabs are about (`crate::region`).
    pub region: Store<crate::region::RegionState>,
    pub voice: Store<VoiceState>,
    pub call_figures: Store<CallFiguresState>,
    /// Whether the networks for notes and speech sounds are there.
    pub sound_models: Store<crate::sound_models::SoundModelsState>,
    /// Source layers overlay (beta, local development only).
    pub source_layers: Store<crate::source_layers::SourceLayersState>,
    /// The open scene, its changes and the scene notice (`crate::scenes`).
    pub scenes: Store<crate::scenes::apply::SceneState>,
    /// Timeline / multi-file selection state.
    pub timeline: Store<TimelineState>,
    /// Bat Book reference subsystem state.
    pub bat_book: Store<BatBookState>,
    /// Export / video-export UI state.
    pub export: Store<ExportState>,
    /// Sidebar / panel chrome (left + right sidebars, layer panel, status bar).
    pub panels: Store<PanelsState>,
    /// Modal dialogs / one-time hint flags.
    pub dialogs: Store<DialogsState>,
    /// Transient status / debug log / platform + viewport detection / file-hash.
    pub status: Store<StatusState>,

    // ── Non-signal platform flags (fixed at startup, never change) ──
    pub is_tauri: bool,
    /// Stable "running on a mobile platform" flag, fixed at startup from the
    /// user-agent only (NOT viewport width). Unlike the `status.is_mobile`
    /// layout signal (which flips when a desktop window narrows below the mobile
    /// breakpoint), this stays put — the correct discriminator for platform
    /// behaviour like Android MediaStore vs a desktop save dialog.
    pub is_mobile_platform: bool,
}

fn detect_tauri() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    js_sys::Reflect::get(
        &window,
        &wasm_bindgen::JsValue::from_str("__TAURI_INTERNALS__"),
    )
    .map(|v| !v.is_undefined())
    .unwrap_or(false)
}

/// Returns true if the user-agent string indicates a mobile device.
/// This is a one-time check (UA doesn't change during the session).
fn detect_mobile_ua() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    if let Ok(ua) = window.navigator().user_agent() {
        let ua_lower = ua.to_lowercase();
        if ua_lower.contains("android")
            || ua_lower.contains("iphone")
            || ua_lower.contains("ipad")
            || ua_lower.contains("mobile")
        {
            return true;
        }
    }
    false
}

/// The window's width and height, CSS px.
fn window_size() -> (f64, f64) {
    let px = |v: Option<Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>>| {
        v.and_then(Result::ok)
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    };
    let window = web_sys::window();
    (
        px(window.as_ref().map(|w| w.inner_width())),
        px(window.as_ref().map(|w| w.inner_height())),
    )
}

/// Returns true if the window should have the phone layout: narrower than the
/// mobile breakpoint, or a phone held sideways, which can be 900 px wide.
pub fn is_mobile_viewport() -> bool {
    let (w, _) = window_size();
    (w > 0.0 && w < 768.0) || is_sideways_phone()
}

/// A phone held sideways: a touch screen, wider than high, and under 500 px
/// high. Tablets are higher. The bars above and below the spectrogram need
/// about 380 px, so this has a layout of its own (`.app.sideways` in
/// style.css).
pub fn is_sideways_phone() -> bool {
    let (w, h) = window_size();
    if h <= 0.0 || h >= 500.0 || w <= h {
        return false;
    }
    let touch = detect_mobile_ua() || crate::web_util::media_matches("(pointer: coarse)");
    touch && !screen_is_upright()
}

/// The screen itself is higher than wide. An open on-screen keyboard can make
/// the window of an upright phone wider than high.
fn screen_is_upright() -> bool {
    let get = |of: &wasm_bindgen::JsValue, key: &str| js_sys::Reflect::get(of, &key.into()).ok();
    web_sys::window()
        .and_then(|w| get(&w, "screen"))
        .and_then(|s| get(&s, "orientation"))
        .filter(|o| o.is_object())
        .and_then(|o| get(&o, "type"))
        .and_then(|t| t.as_string())
        .is_some_and(|t| t.starts_with("portrait"))
}

fn detect_mobile() -> bool {
    detect_mobile_ua() || is_mobile_viewport()
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// The Android app. `status.is_mobile` is the phone layout: it is false in
    /// the app on a wide screen, as when a phone is turned to landscape.
    pub fn is_mobile_app(&self) -> bool {
        self.is_tauri && self.is_mobile_platform
    }

    /// True when no recording is open: no file is selected and no timeline
    /// is active. The bar controls are disabled while this holds. Reads the
    /// signals with tracking, so a caller re-runs when a recording opens.
    pub fn no_recording_open(&self) -> bool {
        self.library.current_index().get().is_none() && self.timeline.active().get().is_none()
    }

    /// Where the "play here" mark is across the view, 0 to 1, or `None` when
    /// playback never starts from it (Play set to All or Selected).
    pub fn here_fraction(&self) -> Option<f64> {
        let fraction = self.view.playhead_position().get().fraction();
        self.playback
            .start_mode()
            .get()
            .uses_from_here()
            .then_some(fraction)
    }

    /// [`Self::here_fraction`] without tracking.
    pub fn here_fraction_untracked(&self) -> Option<f64> {
        untrack(|| self.here_fraction())
    }

    /// The time playback starts from at the "play here" mark. Tracked.
    ///
    /// Auto plays from the start of the recording while the view is at its
    /// start (`playback::start_rule`). With the mark at 10% of the
    /// view the two are close, and the mark stays put. With the mark in the
    /// centre or at the right it goes to the recording's start, where
    /// playback will start.
    pub fn play_mark_time(&self, scroll: f64, visible_time: f64) -> f64 {
        let position = self.view.playhead_position().get();
        if scroll <= 0.0
            && position != PlayheadPosition::Left
            && self.playback.start_mode().get() == PlayStartMode::Auto
        {
            return 0.0;
        }
        crate::viewport::play_from_here_time(scroll, visible_time, position.fraction())
    }

    /// Seconds per column and length of what the main view shows: the open
    /// timeline, or the open file.
    pub fn view_time_scale_untracked(&self) -> (f64, f64) {
        self.library.files().with_untracked(|files| {
            self.timeline.active().with_untracked(|tl| match tl {
                Some(tl) => (
                    tl.primary_segment()
                        .and_then(|s| files.get(s.file_index))
                        .map_or(1.0, |f| f.spectrogram.time_resolution),
                    tl.total_duration_secs,
                ),
                None => self
                    .library
                    .current_index()
                    .get_untracked()
                    .and_then(|i| files.get(i))
                    .map_or((1.0, 0.0), |f| {
                        (f.spectrogram.time_resolution, f.audio.duration_secs)
                    }),
            })
        })
    }

    pub fn new() -> Self {
        let saved_strips = crate::settings::get_score_strips();
        let library = Store::new(LibraryState {
            files: Vec::new(),
            current_index: None,
            sort_mode: FileSortMode::AddOrder,
            show_previews: false,
            loading: Vec::new(),
            loading_next_id: 0,
            per_file_view: std::collections::HashMap::new(),
            saving_recordings: Vec::new(),
        });
        let mic = Store::new(MicState {
            live: crate::live_state::Live::Off,
            sample_rate: 0,
            samples_recorded: 0,
            bits_per_sample: 16,
            is_float: false,
            max_sample_rate: 0,
            preroll_buffer_secs: 10,
            mode: if detect_tauri() {
                MicMode::Auto
            } else {
                MicMode::Browser
            },
            hardware_rates: Vec::new(),
            processing_gen: 0,
            preroll_samples: 0,
            gesture_start_ms: None,
            timer_tick: 0,
            device_name: None,
            bit_depths: crate::settings::get_mic_bit_depths(),
            bit_depth_override: crate::settings::get_mic_bit_depth_overrides(),
            connection_type: None,
            manufacturer: None,
            usb_connected: false,
            effective_mode: if detect_tauri() {
                MicMode::Cpal
            } else {
                MicMode::Browser
            },
            recording_target_scroll: 0.0,
            scroll_user_pan_until: 0.0,
            live_data_cols: 0,
            selected_device: None,
            show_chooser: false,
            chip_dismissed: false,
            new_device_available: false,
            hotplug_seq: 0,
            pending_shared_uri: None,
            peak_level: 0.0,
            strategy: if detect_tauri() {
                MicStrategy::Ask
            } else {
                MicStrategy::Browser
            },
            backend: None,
            acquisition_state: MicAcquisitionState::Idle,
            pending_action: None,
            saves: Vec::new(),
            starts_under_way: Vec::new(),
            file_writes: 0,
            last_to_memory: false,
            last_recording: None,
            slow_save: false,
            max_bit_depth: 0,
            channel_mode: crate::settings::get_raw(crate::settings::keys::MIC_CHANNEL_MODE)
                .map(|v| ChannelMode::from_key(&v))
                .unwrap_or_default(),
            channel_picks: crate::settings::get_mic_channel_picks()
                .into_iter()
                .map(|(device, v)| (device, parse_channel_pick(&v)))
                .collect(),
            usb_device_channels: 0,
            usb_channel_names: Vec::new(),
            usb_x8_report: None,
            webusb_problem: None,
            cpal_device_channels: 0,
            device_info: None,
            mute_output: false,
        });
        let timeline = Store::new(TimelineState {
            selected_file_indices: Vec::new(),
            active: None,
            active_track: None,
            selecting: false,
            clip_file_indices: Vec::new(),
            only_row: None,
            arrangement: crate::project::Arrangement::RecordingTime,
            active_definition_id: None,
            show_clock_time: false,
        });
        let s = Self {
            live_memos: crate::live_state::LiveMemos::new(mic, library, timeline),
            spect: Store::new(SpectState {
                display: SpectrogramDisplay::FlowOptical,
                floor_db: -120.0,
                range_db: 120.0,
                gamma: 1.0,
                gain_db: 0.0,
                debug_tiles: false,
                fft_mode: crate::settings::get_raw(crate::settings::keys::FFT_MODE)
                    .and_then(|k| FftMode::from_key(&k))
                    .unwrap_or(FftMode::TwoSize),
                loudest_freq_line: false,
                smear: crate::settings::get_raw(crate::settings::keys::SMEAR)
                    .map(|v| SmearShown::from_key(&v))
                    .unwrap_or_default(),
                view_3d: crate::settings::get_bool(crate::settings::keys::VIEW_3D, false),
                tilt_3d: crate::settings::get_f64(
                    crate::settings::keys::TILT_3D,
                    crate::view_3d::DEFAULT_TILT_DEG,
                )
                .clamp(crate::view_3d::MIN_TILT_DEG, crate::view_3d::MAX_TILT_DEG),
                height_3d: crate::settings::get_f64(
                    crate::settings::keys::HEIGHT_3D,
                    crate::view_3d::DEFAULT_HEIGHT_PCT,
                )
                .clamp(
                    crate::view_3d::MIN_HEIGHT_PCT,
                    crate::view_3d::MAX_HEIGHT_PCT,
                ),
                see_through_3d: crate::settings::get_f64(
                    crate::settings::keys::SEE_THROUGH_3D,
                    0.0,
                )
                .clamp(0.0, crate::view_3d::MAX_SEE_THROUGH_PCT),
                front_opacity_3d: crate::settings::get_f64(
                    crate::settings::keys::FRONT_OPACITY_3D,
                    crate::view_3d::DEFAULT_FRONT_OPACITY_PCT,
                )
                .clamp(0.0, crate::view_3d::MAX_FRONT_OPACITY_PCT),
                colormap_preference: Colormap::Viridis,
                hfr_colormap_preference: Colormap::Inferno,
                auto_range: true,
                noise_floors: std::collections::HashMap::new(),
            }),

            transform: Store::new(TransformState {
                het_frequency: 45_000.0,
                het_cutoff: 15_000.0,
                het_ssb_comb: false,
                het_comb: Default::default(),
                het_comb_count: 1,
                het_comb_spacing: 30_000.0,
                het_comb_auto: true,
                het_interacting: false,
                het_freq_auto: true,
                het_cutoff_auto: true,
                te_factor: 10.0,
                te_factor_auto: true,
                ps_factor: PitchFactor::down(10.0),
                ps_factor_auto: true,
                ps_offset_hz: 0.0,
                zc_factor: 8.0,
                after: Default::default(),
                het_pitch_auto: true,
            }),
            view: Store::new(ViewState {
                zoom_level: 1.0,
                scroll_offset: 0.0,
                min_display_freq: None,
                max_display_freq: None,
                follow_cursor: true,
                playhead_position: crate::settings::get_raw(
                    crate::settings::keys::PLAYHEAD_POSITION,
                )
                .and_then(|k| PlayheadPosition::from_key(&k))
                .unwrap_or_default(),
                follow_suspended: false,
                follow_visible_since: None,
                pre_play_scroll: 0.0,
                user_panned_during_playback: false,
            }),
            filter: Store::new(FilterState {
                enabled: false,
                band_mode: BandMode::ThreeBand,
                freq_low: 20_000.0,
                freq_high: 60_000.0,
                db_below: -60.0,
                db_selected: 0.0,
                db_harmonics: -30.0,
                db_above: -60.0,
                hovering_band: None,
                quality: FilterQuality::Spectral,
                bandpass_mode: BandpassMode::Auto,
                bandpass_range: BandpassRange::FollowFocus,
                formants: Default::default(),
                fixed_band: None,
                band_ff_freq_lo: 0.0,
                band_ff_freq_hi: 0.0,
                band_ff_mark: None,
                band_ff_dragging: false,
            }),
            gain: Store::new(GainState {
                db: 0.0,
                db_stash: 0.0,
                live_on: false,
                live_db: LIVE_GAIN_DB,
                auto: false,
                mode: GainMode::Off,
                mode_last_auto: GainMode::AutoPeak,
                peak_source: PeakSource::First30s,
                selection_peak_cache: crate::audio::peak::PeakCache::default(),
                processed_peak_cache: crate::audio::peak::ProcessedPeakCache::default(),
                peak_scanning: false,
                held_auto_db: None,
                wave_view_db: 0.0,
                wave_view_auto: false,
            }),

            library,
            playback: Store::new(PlaybackState {
                mode: PlaybackMode::Normal,
                modes_extra: Vec::new(),
                paused_hfr_for_normal: false,
                item: None,
                is_playing: false,
                is_buffering: false,
                playhead_time: 0.0,
                active_selection: None,
                start_mode: PlayStartMode::Auto,
                record_mode: RecordMode::at_start(detect_tauri()),
                from_here_time: 0.0,
                held: None,
                last_start: None,
                rewound: None,
                stop_returns_to: None,
            }),
            status: Store::new(StatusState {
                message: None,
                level: StatusLevel::Error,
                lasting: None,
                debug_log: Vec::new(),
                is_mobile: detect_mobile(),
                sideways: is_sideways_phone(),
                viewport_zoomed: false,
                visual_viewport_rect: (0.0, 0.0, 0.0, 1.0),
                hash_computing: false,
                off_bubble: None,
            }),
            flow: Store::new(FlowState {
                enabled: false,
                intensity_gate: 0.5,
                gate: 0.75,
                opacity: 0.75,
                shift_gain: 3.0,
                color_gamma: 1.0,
                color_scheme: FlowColorScheme::default(),
            }),
            mic,
            recording_meta: Store::new(RecordingMetaState {
                gps_enabled: crate::settings::get_bool(crate::settings::keys::GPS_ENABLED, false),
                location: None,
                home_wifi_ssids: crate::settings::get_raw(crate::settings::keys::HOME_WIFI)
                    .map(|v| {
                        v.split('\n')
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .collect()
                    })
                    .unwrap_or_default(),
                device_model_enabled: crate::settings::get_bool(
                    crate::settings::keys::DEVICE_MODEL,
                    true, // default on
                ),
                cached_make: None,
                cached_model: None,
            }),
            dialogs: Store::new(DialogsState {
                settings_open: false,
                privacy_settings: false,
                about: false,
                background_audio_hint: false,
                background_hint_dismissed: crate::settings::get_bool(
                    crate::settings::keys::BG_AUDIO_HINT_DISMISSED,
                    false,
                ),
                notif_rationale: false,
                notif_perm_asked: crate::settings::get_bool(
                    crate::settings::keys::NOTIF_PERM_ASKED,
                    false,
                ),
                notif_hidden_notice: false,
                mic_access_notice: false,
                precise_location_notice: false,
                notif_hidden_notice_dismissed: crate::settings::get_bool(
                    crate::settings::keys::NOTIF_HIDDEN_NOTICE_DISMISSED,
                    false,
                ),
                xc_browser_open: false,
                wiki_browser_open: false,
                find_recordings_open: false,
                drive_recordings_open: false,
                close_asked: crate::closing::Asked::Nothing,
                surface_3d: None,
                synth_page: None,
                hfr_tour_step: None,
                hfr_nudge: false,
                hfr_nudge_shown: false,
                hfr_nudge_enabled: crate::settings::get_bool(
                    crate::settings::keys::HFR_NUDGE_ENABLED,
                    true,
                ),
                gain_nudge: false,
                gain_nudge_shown: false,
                gain_nudge_enabled: crate::settings::get_bool(
                    crate::settings::keys::GAIN_NUDGE_ENABLED,
                    true,
                ),
            }),
            is_tauri: detect_tauri(),
            is_mobile_platform: detect_mobile_ua(),
            chroma: Store::new(ChromaState {
                layout: ChromaLayout::PianoRoll,
                colormap: ChromaColormap::Name,
                gain: 0.0,
                gamma: 1.0,
                range: ChromaRange::Auto,
                tuning: ChromaTuning::Recording,
                adapt: 0.5,
                overtones_db: -12.0,
                floor_db: -35.0,
                notes: true,
            }),
            resonator: Store::new(ResonatorState {
                bandwidth_hz: 20.0,
                bandwidth_auto: true,
                alpha_mode: ResonatorAlphaMode::ConstBandwidth,
                q: 200.0,
                hybrid_mode: ResonatorHybridMode::Clean,
                fft_mode: ResonatorFftMode::Single(512),
                auto_quality: false,
                layout: ResonatorLayout::Linear,
                viewport_bins: true,
                viewport_range: None,
            }),

            notch: Store::new(NotchState {
                enabled: false,
                bands: Vec::new(),
                detecting: false,
                profile_name: String::new(),
                hovering_band: None,
                shown: true,
            }),

            denoise: Store::new(DenoiseState {
                status: DenoiseStatus::Idle,
                model_stored: None,
                strength: crate::settings::get_raw(crate::settings::keys::DENOISE_STRENGTH)
                    .map(|v| DenoiseStrength::from_key(&v))
                    .unwrap_or_default(),
            }),
            noise_reduce: Store::new(NoiseReduceState {
                enabled: false,
                strength: 1.0,
                floor: None,
                learning: false,
            }),

            call_detection: Store::new(CallDetectionState {
                params: crate::dsp::call_detect::CallScanParams {
                    min_bat_hz: crate::settings::get_lowest_bat_hz(),
                    ..Default::default()
                },
                scanned: None,
                band_hz: None,
                content_top_hz: None,
                combined_asked: Default::default(),
                detected: Default::default(),
                trains: Vec::new(),
                boxes_shown: None,
                selected_index: None,
                hovered_index: None,
                scanning: None,
                scan_generation: 0,
                progress: 0.0,
                method: DetectionMethod::default(),
                method_picked: false,
                bat_pick: crate::classifier::BatPick::Auto,
                min_confidence: Method::BirdNet.info().default_min_confidence,
                perch_min_confidence: Method::Perch.info().default_min_confidence,
                v3_min_confidence: Method::BirdNetV3.info().default_min_confidence,
                use_own_place: true,
                hide_unlikely: crate::settings::get_bool(
                    crate::settings::keys::HIDE_UNLIKELY,
                    false,
                ),
                selected_window: None,
                preview: None,
                strip_species: saved_strips.species,
                strip_hidden: saved_strips.hidden,
                strip_components: saved_strips.components,
                sound_groups: saved_strips.sound_groups,
                sound_group_count: saved_strips.groups,
                bird_boxes: crate::settings::get_bool(crate::settings::keys::BIRD_BOXES, true),
                box_min_confidence: 0.3,
                box_calls: false,
                hover_box: None,
                picked_box: None,
            }),

            classifier: Store::new(ClassifierState {
                place_choice: crate::classifier::my_place::PlaceChoice::stored(),
                map_point: crate::classifier::my_place::stored_point(),
                ..Default::default()
            }),
            drive: Store::new(DriveState::new()),
            region: Store::new(crate::region::RegionState::default()),
            call_figures: Store::new(CallFiguresState::default()),
            voice: Store::new(VoiceState {
                settings: crate::voice::saved_settings(),
                ..VoiceState::default()
            }),
            sound_models: Store::new(Default::default()),
            source_layers: Store::new(crate::source_layers::SourceLayersState::default()),
            scenes: Store::new(Default::default()),

            annotations: Store::new(AnnotationsState {
                store: AnnotationStore::default(),
                dirty: false,
                selected_ids: Vec::new(),
                last_clicked_id: None,
                selection_auto_focus: false,
                auto_focus: false,
                export_use_region_focus: true,
                dragging_id: None,
                drop_target: None,
                undo_stack: UndoStack::default(),
                drag_handle: None,
                hover_handle: None,
                drag_original: None,
                editing: false,
                is_new_edit: false,
                visible: true,
                cues_shown: true,
            }),

            project: Store::new(ProjectState {
                current: None,
                dirty: false,
                save_status: "",
            }),

            timeline,

            display: Store::new(DisplayState {
                auto_gain: false,
                eq: false,
                noise_filter: false,
                transform: false,
                zc_saved_auto_gain: false,
                zc_saved_eq: true,
                zc_saved_noise_filter: true,
                normal_saved_auto_gain: false,
                normal_saved_eq: false,
                normal_saved_noise_filter: false,
                xform_enabled: false,
                // Every stage starts on Same (mirror playback). The rows are
                // only read while XForm is on, and switching XForm on or off
                // leaves them as the user set them.
                filter_eq: DisplayFilterMode::Same,
                filter_notch: DisplayFilterMode::Same,
                filter_nr: DisplayFilterMode::Same,
                filter_transform: DisplayFilterMode::Same,
                filter_gain: DisplayFilterMode::Same,
                filter_decimate: DisplayFilterMode::Same,
                gain_boost: 0.0,
                decimate_rate: 48000,
                decimate_effective: 0,
                browser_sample_rate: 0,
                auto_noise_floor: None,
            }),

            psd: Store::new(PsdState {
                nfft: 1024,
                apply_eq: false,
                apply_notch: false,
                apply_nr: false,
                peak_range: crate::power_spectrum::PeakRange::Auto,
                hover_freqs: Vec::new(),
            }),

            bat_book: Store::new(BatBookState {
                open: false,
                mode: {
                    use crate::bat_book::types::{BatBookMode, BatBookRegion};
                    use crate::settings::{get_raw, keys};
                    // Try new-format key first
                    match get_raw(keys::BAT_BOOK_MODE) {
                        Some(k) => BatBookMode::from_storage_key(&k),
                        None => {
                            // Migration: fall back to the legacy region key
                            match get_raw(keys::BAT_BOOK_REGION) {
                                Some(k) => BatBookRegion::from_storage_key(&k)
                                    .map(BatBookMode::Manual)
                                    .unwrap_or(BatBookMode::Auto),
                                None => BatBookMode::Auto, // brand new user
                            }
                        }
                    }
                },
                region: crate::bat_book::types::BatBookRegion::Global,
                auto_resolved: None,
                favourites: crate::settings::get_raw(crate::settings::keys::BAT_BOOK_FAVOURITES)
                    .map(|v| {
                        v.split(',')
                            .filter_map(|k| {
                                crate::bat_book::types::BatBookRegion::from_storage_key(k.trim())
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                selected_ids: Vec::new(),
                ref_open: false,
                call_form: Default::default(),
                shown_id: None,
                spect_size: SpectSize::default(),
                panel_warning: None,
                info_open: false,
                lane_px: 0.0,
                float_left: None,
                picked_for_file: None,
                chosen_ids: crate::settings::get_raw(crate::settings::keys::BAT_BOOK_CHOSEN)
                    .map(|v| {
                        v.split(',')
                            .map(str::trim)
                            .filter(|k| !k.is_empty())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                last_clicked_id: None,
                auto_focus: true,
            }),
            interaction: Store::new(InteractionState {
                selection: None,
                last_selection: None,
                is_dragging: false,
                pointer_is_down: false,
                mouse_freq: None,
                mouse_canvas_x: 0.0,
                mouse_in_label_area: false,
                label_hover_opacity: 0.0,
                canvas_tool: CanvasTool::Hand,
                spec_drag_handle: None,
                spec_hover_handle: None,
                axis_drag_start_freq: None,
                axis_drag_current_freq: None,
                cursor_time: None,
                active_focus: None,
                selection_overflow_open: false,
                annotation_overflow_open: false,
            }),
            viewmode: Store::new(ViewModeState {
                channel_view: ChannelView::Stereo,
                hfr_enabled: false,
                waveform_view: crate::settings::get_raw(crate::settings::keys::WAVE_MODE)
                    .and_then(|k| WaveformView::from_key(&k))
                    .unwrap_or(WaveformView::Frequency),
                wave_overlay_lr: crate::settings::get_bool(
                    crate::settings::keys::WAVE_OVERLAY_LR,
                    false,
                ),
                wave_lanes_shared: crate::settings::get_bool(
                    crate::settings::keys::WAVE_LANES_SHARED,
                    false,
                ),
                wave_below: crate::settings::get_bool(crate::settings::keys::WAVE_BELOW, false),
                wave_below_pct: crate::settings::get_f64(
                    crate::settings::keys::WAVE_BELOW_PCT,
                    crate::components::wave_below::DEFAULT_PCT,
                )
                .clamp(
                    crate::components::wave_below::MIN_PCT,
                    crate::components::wave_below::MAX_PCT,
                ),
                pip_pulse: crate::settings::get_bool(crate::settings::keys::PIP_PULSE, false),
                pip_spectrum: crate::settings::get_bool(crate::settings::keys::PIP_SPECTRUM, false),
                pip_map: crate::settings::get_bool(crate::settings::keys::PIP_MAP, false),
                pip_formants: crate::settings::get_bool(crate::settings::keys::PIP_FORMANTS, false),
                pip_drawing: crate::settings::get_bool(crate::settings::keys::PIP_DRAWING, false),
                pip_garden: crate::settings::get_bool(crate::settings::keys::PIP_GARDEN, false),
                pip_birds: crate::settings::get_bool(crate::settings::keys::PIP_BIRDS, false),
                pip_drawing_style: crate::settings::get_raw(
                    crate::settings::keys::PIP_DRAWING_STYLE,
                )
                .map(|v| crate::pip::LineStyle::from_key(&v))
                .unwrap_or_default(),
                pip_drawing_off: crate::settings::get_raw(crate::settings::keys::PIP_DRAWING_OFF)
                    .map(|v| crate::pip::LinePartsOff::from_text(&v))
                    .unwrap_or_default(),
                abstract_off: crate::settings::get_raw(crate::settings::keys::ABSTRACT_OFF)
                    .map(|v| crate::pip::LinePartsOff::from_text(&v))
                    .unwrap_or_default(),
                abstract_hears: crate::settings::get_raw(crate::settings::keys::ABSTRACT_HEARS)
                    .map(|v| crate::abstract_view::Hears::from_key(&v))
                    .unwrap_or_default(),
                pip_call_on_pulse: crate::settings::get_bool(
                    crate::settings::keys::PIP_CALL_ON_PULSE,
                    false,
                ),
                pip_places: crate::pip::place::PipPlaces::load(),
                pip_pulse_mark: None,
                pip_pulse_zoom: None,
                overview_view: OverviewView::Waveform,
                nav_history: VecDeque::new(),
                nav_index: 0,
                bookmarks: Vec::new(),
                tile_ready_signal: 0,
                bg_preload_gen: 0,
                spectrogram_canvas_width: 1000.0,
                main_view: MainView::Spectrogram,
                last_spectrogram_kind: MainView::Spectrogram,
                zc_auto_from: None,
                output_freq_highlight: None,
                output_snap: OutputSnap::Free,
                fine_output_open: false,
                always_show_view_range: false,
                shield_style: crate::settings::get_raw(crate::settings::keys::SHIELD_STYLE)
                    .map(|v| ShieldStyle::from_key(&v))
                    .unwrap_or_default(),
                focus_stack: crate::focus_stack::FocusStack::new(),
                clean_view: false,
                pip_covers: None,
                low_gain_shown: true,
            }),
            panels: Store::new(PanelsState {
                right_tab: RightSidebarTab::Metadata,
                right_collapsed: true,
                right_width: 220.0,
                right_dropdown_open: false,
                metadata_view: MetadataView::default(),
                left_collapsed: false,
                left_width: 220.0,
                left_tab: LeftSidebarTab::default(),
                layer_panel_open: None,
                hear_sheet_open: false,
                show_status_bar: crate::settings::get_bool(
                    crate::settings::keys::SHOW_STATUS_BAR,
                    false,
                ),
            }),

            // Export UI
            export: Store::new(ExportState {
                section_open: false,
                format: ExportFormat::default(),
                wav_depth: crate::settings::get_raw(crate::settings::keys::EXPORT_WAV_DEPTH)
                    .map(|v| WavExportDepth::from_key(&v))
                    .unwrap_or_default(),
                normalize: crate::settings::get_bool(
                    crate::settings::keys::EXPORT_NORMALIZE,
                    false,
                ),
                progress: None,
                status: None,
                cancel: false,
                video_resolution: VideoResolution::default(),
                video_fps: VideoFps::default(),
                video_3d: None,
                video_wave_below: None,
                video_pip: None,
                video_formants: None,
                video_calls: None,
                video_codec: VideoCodec::default(),
                video_audio_codec: AudioCodecOption::default(),
                video_view_mode: VideoViewMode::default(),
                video_freq_range: VideoFreqRange::saved(),
                video_source_layers: None,
                video_annotations: crate::settings::get_raw(
                    crate::settings::keys::EXPORT_VIDEO_ANNOTATIONS,
                )
                .map(|v| VideoAnnotations::from_key(&v))
                .unwrap_or_default(),
            }),
        };

        // The Files sidebar starts open on every screen size, phones and
        // tablets included: no recording is open yet, and the sidebar is
        // where recordings are opened. `App` closes it on a phone or tablet
        // once a recording opens (see "Files sidebar follows" in app.rs).

        s
    }

    /// Returns the single selected annotation ID, or None if zero or multiple are selected.
    pub fn selected_annotation_id(&self) -> Option<AnnotationId> {
        let ids = self.annotations.selected_ids().get();
        if ids.len() == 1 {
            Some(ids[0].clone())
        } else {
            None
        }
    }

    /// The file whose levels set the spectrogram's colours: the selected
    /// file, or on a timeline (which has no selected file) the file of the
    /// clip with the highest sample rate, as the spectrogram's other display
    /// levels use. Reactive.
    pub fn display_file_index(&self) -> Option<usize> {
        match self.timeline.active().with(|tl| {
            tl.as_ref()
                .map(|tl| tl.primary_segment().map(|s| s.file_index))
        }) {
            Some(primary) => primary,
            None => self.library.current_index().get(),
        }
    }

    /// The `(bits_per_sample, is_float)` of [`Self::display_file_index`]. Reactive.
    pub fn current_sample_format(&self) -> Option<(u16, bool)> {
        let idx = self.display_file_index()?;
        self.library.files().with(|files| {
            files
                .get(idx)
                .map(|f| (f.audio.metadata.bits_per_sample, f.audio.metadata.is_float))
        })
    }

    /// Top of the spectrogram Range for [`Self::display_file_index`]: 120 dB for 16-bit
    /// audio, 170 dB for 24-bit, 32-bit and float. Reactive.
    pub fn spect_max_range_db(&self) -> f32 {
        let (bits, is_float) = self.current_sample_format().unwrap_or((16, false));
        oversample_core::dsp::depth_range::max_display_range_db(bits, is_float)
    }

    /// The Resonators view's bandwidth (Hz) for audio at `sample_rate`: from
    /// the rate while Auto is on, otherwise the slider's value. Reactive.
    pub fn resonator_bandwidth_hz(&self, sample_rate: f64) -> f32 {
        if self.resonator.bandwidth_auto().get() {
            crate::dsp::resonators::auto_bandwidth_hz(sample_rate as f32)
        } else {
            self.resonator.bandwidth_hz().get()
        }
    }

    /// [`Self::resonator_bandwidth_hz`] without subscribing.
    pub fn resonator_bandwidth_hz_untracked(&self, sample_rate: f64) -> f32 {
        if self.resonator.bandwidth_auto().get_untracked() {
            crate::dsp::resonators::auto_bandwidth_hz(sample_rate as f32)
        } else {
            self.resonator.bandwidth_hz().get_untracked()
        }
    }

    /// The noise floor of [`Self::display_file_index`] in dBFS per bin at the
    /// current baseline FFT size. `None` until it is measured, or when the file
    /// had no sound to measure. Reactive.
    pub fn current_noise_floor_dbfs(&self) -> Option<f32> {
        let idx = self.display_file_index()?;
        let id = self
            .library
            .files()
            .with(|files| files.get(idx).map(|f| f.id))?;
        let est = self.spect.noise_floors().with(|m| m.get(&id).copied())?;
        let fft = self
            .spect
            .fft_mode()
            .get()
            .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);
        let dbfs =
            oversample_core::dsp::spectrum_level::noise_at_fft_size(est.dbfs, est.fft_size, fft);
        dbfs.is_finite().then_some(dbfs)
    }

    /// The spectrogram's display floor and range. With Auto on, the range
    /// reaches 10 dB below the noise floor of [`Self::display_file_index`]. Either way it is
    /// limited to what the file's format can show: a Range raised to 170 dB for
    /// a 24-bit file shows a 16-bit file at 120 dB. Reactive.
    pub fn spect_floor_range(&self) -> (f32, f32) {
        let max = self.spect_max_range_db();
        if self.spect.auto_range().get() {
            let range = oversample_core::dsp::spectrum_level::auto_range_db(
                self.current_noise_floor_dbfs(),
                max,
            );
            return (-range, range);
        }
        (
            self.spect.floor_db().get().max(-max),
            self.spect.range_db().get().min(max),
        )
    }

    /// Measure the selected file's noise floor for the Auto range, once per
    /// file. Waits while the file is still being recorded or listened to, and
    /// while a file is still loading if too little of it is in memory.
    pub fn measure_current_noise_floor(&self) {
        /// Frames sampled across the file: enough for a stable percentile,
        /// few enough to run in a few milliseconds.
        const FRAMES: usize = 400;
        let Some(idx) = self.display_file_index() else {
            return;
        };
        // Tracked, so the measurement runs again when the sound stops.
        if self.sound_in() && self.live_index() == Some(idx) {
            return;
        }
        let job = self.library.files().with(|files| {
            let f = files.get(idx)?;
            if self
                .spect
                .noise_floors()
                .with_untracked(|m| m.contains_key(&f.id))
            {
                return None;
            }
            // The mono mix, or the channels chosen of a file with more than 2
            // (`channel_choice` has this measured again for another choice).
            let view = f
                .audio
                .source
                .measured_view(self.viewmode.channel_view().get_untracked());
            Some((f.id, f.audio.samples_of(view), f.loading_id.is_some()))
        });
        let Some((id, samples, loading)) = job else {
            return;
        };
        let fft_size = self
            .spect
            .fft_mode()
            .get_untracked()
            .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);
        let dbfs = match oversample_core::dsp::spectrum_level::estimate_noise_floor_dbfs(
            &samples, fft_size, FRAMES,
        ) {
            Some(db) => db,
            None if loading => return,
            None => f32::NAN,
        };
        self.spect.noise_floors().update(|m| {
            m.insert(id, NoiseFloorEstimate { fft_size, dbfs });
        });
    }

    pub fn current_file(&self) -> Option<LoadedFile> {
        let files = self.library.files().get();
        let idx = self.library.current_index().get()?;
        files.get(idx).cloned()
    }

    /// True when the currently selected file is an Anabat zero-crossing
    /// (`.zc`) recording. Reactive — subscribes to `files` and
    /// `current_file_index`. Use to gate options/views that don't make
    /// sense on a dot-plot recording (the underlying samples are a
    /// synthesised reconstruction, not the original data).
    pub fn current_is_zc(&self) -> bool {
        let Some(idx) = self.library.current_index().get() else {
            return false;
        };
        self.library.files().with(|files| {
            files
                .get(idx)
                .map(|f| f.audio.metadata.zc_data.is_some())
                .unwrap_or(false)
        })
    }

    /// Read (and thus reactively subscribe to) EVERY signal whose change should
    /// restart live playback with fresh parameters. The live-replay Effect (and
    /// any future consumer) calls this, so a new playback/DSP parameter is added
    /// in exactly ONE place — forgetting it can't silently break param-replay.
    /// Relationship info (multitrack, sequence, denoised pair) for every
    /// loaded file, from the file names. Does not subscribe.
    pub fn file_groups_untracked(
        &self,
    ) -> Vec<crate::components::file_sidebar::file_groups::FileGroupInfo> {
        self.library.files().with_untracked(|files| {
            let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
            crate::components::file_sidebar::file_groups::compute_all_groups(&names, files)
        })
    }

    /// Indices of the files that share `setting` with the file at `idx`,
    /// including `idx` (see `scope::share_members`). Does not subscribe.
    pub fn share_members(&self, setting: crate::scope::Setting, idx: usize) -> Vec<usize> {
        crate::scope::share_members(setting, &self.file_groups_untracked(), idx)
    }

    /// For the open file, the index of the other file of its original +
    /// denoised copy pair, if that file is loaded. Subscribes to the file
    /// list and the open file.
    pub fn denoise_partner(&self) -> Option<usize> {
        let idx = self.library.current_index().get()?;
        self.library.files().with(|files| {
            let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
            let is_open = |i: usize| files.get(i).is_some_and(|f| f.closing.is_none());
            let links = crate::components::file_sidebar::file_groups::compute_denoise_links(
                &names, is_open,
            );
            links.get(idx)?.partner(is_open)
        })
    }

    /// `denoise_partner` without subscribing. `None` while a timeline is
    /// open, because the timeline is then what is shown and played.
    pub fn denoise_partner_untracked(&self) -> Option<usize> {
        if self.timeline.active().with_untracked(|t| t.is_some()) {
            return None;
        }
        untrack(|| self.denoise_partner())
    }

    /// Switch between the open file and the other file of its original +
    /// denoised copy pair. The pair shares the view, gain, focus selections
    /// and playhead (`scope.rs`), so only the audio changes; while playing,
    /// playback carries on in the other file. Does nothing when the open file
    /// has no loaded partner or a timeline is open.
    pub fn flip_denoise_pair(&self) {
        if let Some(partner) = self.denoise_partner_untracked() {
            self.library.current_index().set(Some(partner));
        }
    }

    /// Give a file that was just added to the list (at `idx`) the settings it
    /// shares with files already loaded: its denoised pair, the other channels
    /// of its recording, and its sequence, each for the settings `scope.rs`
    /// lists. Call it before the new file becomes the open file. Does nothing
    /// for a file with no loaded relative.
    ///
    /// Without this the new file holds defaults, and the file-switch Effect
    /// copies them over its relatives' values when the user leaves it.
    ///
    /// If a relative is the open file, its scroll, gain, focus, view history,
    /// bookmarks and selection are still in the live signals; the file-switch Effect
    /// writes those to its relatives when the new file opens. The vertical
    /// range is only stored when it changes, so it must be copied here.
    pub fn adopt_shared_settings(&self, idx: usize) {
        use crate::scope::Setting;
        let groups = self.file_groups_untracked();
        // For each setting, a loaded file that shares it with the new one.
        let source = |s: Setting| {
            crate::scope::share_members(s, &groups, idx)
                .into_iter()
                .find(|&m| m != idx)
        };
        let range_from = source(Setting::VerticalRange);
        let gain_from = source(Setting::Gain);
        let noise_from = source(Setting::NoiseFilters);
        let scroll_from = source(Setting::HorizontalScroll);
        let focus_from = source(Setting::FocusSelections);
        let history_from = source(Setting::ViewHistory);
        let bookmarks_from = source(Setting::Bookmarks);
        let selection_from = source(Setting::Selection);
        let mut ids = None;
        self.library.files().update(|files| {
            let range = range_from
                .and_then(|m| files.get(m))
                .map(|s| (s.min_display_freq, s.max_display_freq));
            let gain = gain_from
                .and_then(|m| files.get(m))
                .map(|s| s.settings.clone());
            let noise = noise_from
                .and_then(|m| files.get(m))
                .map(|s| s.settings.clone());
            let id_of = |m: Option<usize>| m.and_then(|m| files.get(m)).map(|s| s.id);
            let (scroll_id, focus_id) = (id_of(scroll_from), id_of(focus_from));
            let (history_id, bookmarks_id) = (id_of(history_from), id_of(bookmarks_from));
            let selection_id = id_of(selection_from);
            let Some(f) = files.get_mut(idx) else {
                return;
            };
            if let Some((min, max)) = range {
                f.min_display_freq = min;
                f.max_display_freq = max;
            }
            if let Some(src) = gain {
                f.settings.set_gain_from(&src);
            }
            if let Some(src) = noise {
                f.settings.set_noise_filters_from(&src);
            }
            ids = Some((
                f.id,
                scroll_id,
                focus_id,
                history_id,
                bookmarks_id,
                selection_id,
            ));
        });
        // Outside the `files` update: `per_file_view` is a sibling field of
        // the same store.
        if let Some((to_id, scroll_id, focus_id, history_id, bookmarks_id, selection_id)) = ids {
            self.library.per_file_view().update(|m| {
                let view = scroll_id.and_then(|id| m.get(&id)).map(|v| v.view.clone());
                let focus = focus_id.and_then(|id| m.get(&id)).map(|v| v.focus.clone());
                let history = history_id
                    .and_then(|id| m.get(&id))
                    .map(|v| v.history.clone());
                let bookmarks = bookmarks_id
                    .and_then(|id| m.get(&id))
                    .map(|v| v.bookmarks.clone());
                let selection = selection_id
                    .and_then(|id| m.get(&id))
                    .map(|v| v.selection.clone());
                if view.is_none()
                    && focus.is_none()
                    && history.is_none()
                    && bookmarks.is_none()
                    && selection.is_none()
                {
                    return;
                }
                let entry = m.entry(to_id).or_default();
                if let Some(view) = view {
                    entry.view = view;
                }
                if let Some(focus) = focus {
                    entry.focus = focus;
                }
                if let Some(history) = history {
                    entry.history = history;
                }
                if let Some(bookmarks) = bookmarks {
                    entry.bookmarks = bookmarks;
                }
                if let Some(selection) = selection {
                    entry.selection = selection;
                }
            });
        }
    }

    pub fn track_replay_params(&self) {
        let _ = self.playback.mode().get();
        let _ = self.transform.te_factor().get();
        let _ = self.transform.ps_factor().get();
        let _ = self.transform.ps_offset_hz().get();
        let _ = self.transform.after().get();
        // The band's lower edge limits how far PS can lower its output.
        let _ = self.filter.band_ff_freq_lo().get();
        let _ = self.transform.zc_factor().get();
        let _ = self.transform.het_frequency().get();
        let _ = self.transform.het_cutoff().get();
        let _ = self.transform.het_comb_count().get();
        let _ = self.transform.het_comb_spacing().get();
        if self.transform.het_ssb_comb().get() {
            // The comb covers the HFR band (its low edge is tracked above).
            let _ = self.filter.band_ff_freq_hi().get();
            let _ = self.transform.het_comb().get();
        }
        let _ = self.gain.db().get();
        let _ = self.gain.auto().get();
        let _ = self.gain.mode().get();
        let _ = self.filter.enabled().get();
        let _ = self.filter.freq_low().get();
        let _ = self.filter.freq_high().get();
        let _ = self.filter.db_below().get();
        let _ = self.filter.db_selected().get();
        let _ = self.filter.db_harmonics().get();
        let _ = self.filter.db_above().get();
        let _ = self.filter.band_mode().get();
        let _ = self.filter.quality().get();
        let _ = self.filter.bandpass_mode().get();
        if crate::formant_pass::following(*self) {
            self.filter.formants().track();
            self.voice.settings().track();
        }
        let _ = self.viewmode.channel_view().get();
        let _ = self.notch.enabled().get();
        let _ = self.notch.bands().get();
        let _ = self.noise_reduce.enabled().get();
        let _ = self.noise_reduce.strength().get();
        let _ = self.noise_reduce.floor().get();
    }

    /// Read (and subscribe to) the params whose change requires clearing live
    /// DSP state (PS overlap buffers, HET delay lines, IIR bandpass warmup)
    /// so the previous mode's artefacts don't carry into the new one. A SUBSET
    /// of `track_replay_params` — deliberately separate, because gain / notch /
    /// channel changes must NOT clear the live buffers. Returns the current
    /// playback mode (the live-clear Effect needs it for the TE toast).
    pub fn track_live_reset_params(&self) -> PlaybackMode {
        let mode = self.playback.mode().get();
        let _ = self.filter.enabled().get();
        let _ = self.filter.freq_low().get();
        let _ = self.filter.freq_high().get();
        let _ = self.filter.quality().get();
        let _ = self.filter.band_mode().get();
        let _ = self.filter.bandpass_mode().get();
        let _ = self.transform.het_frequency().get();
        let _ = self.transform.het_cutoff().get();
        let _ = self.transform.het_ssb_comb().get();
        mode
    }

    /// Push current scroll/zoom onto the navigation history stack.
    pub fn push_nav(&self) {
        let entry = NavEntry {
            scroll_offset: self.view.scroll_offset().get_untracked(),
            zoom_level: self.view.zoom_level().get_untracked(),
        };
        let idx = self.viewmode.nav_index().get_untracked();
        self.viewmode.nav_history().update(|hist| {
            hist.truncate(idx + 1);
            if hist
                .back()
                .map(|e: &NavEntry| (e.scroll_offset - entry.scroll_offset).abs() < 0.05)
                .unwrap_or(false)
            {
                return;
            }
            hist.push_back(entry);
            if hist.len() > 100 {
                hist.pop_front();
            }
        });
        let new_len = self.viewmode.nav_history().get_untracked().len();
        self.viewmode.nav_index().set(new_len.saturating_sub(1));
    }

    /// Stable annotation key for the file at list position `idx` (untracked).
    pub fn file_id_at(&self, idx: usize) -> Option<u64> {
        self.library
            .files()
            .with_untracked(|files| files.get(idx).map(|f| f.id))
    }

    /// True while `source` is the sound of the file with stable id `id`
    /// (untracked). A recording's entry gets another one when it is finished.
    pub fn file_has_source(
        &self,
        id: u64,
        source: &std::sync::Arc<dyn oversample_core::audio::source::AudioSource>,
    ) -> bool {
        self.library.files().with_untracked(|files| {
            files
                .iter()
                .any(|f| f.id == id && std::sync::Arc::ptr_eq(&f.audio.source, source))
        })
    }

    /// List position of the file with stable id `id`, if it's still loaded.
    pub fn file_idx_for_id(&self, id: u64) -> Option<usize> {
        self.library
            .files()
            .with_untracked(|files| files.iter().position(|f| f.id == id))
    }

    /// Stable annotation key for the currently-selected file (untracked).
    pub fn current_file_id(&self) -> Option<u64> {
        let idx = self.library.current_index().get_untracked()?;
        self.file_id_at(idx)
    }

    /// The file the call detector's results are of, when they were read from
    /// the channels now chosen of it. Reactive.
    pub fn detected_on(&self) -> Option<u64> {
        let channels = self
            .call_detection
            .scanned()
            .with(|s| s.as_ref().map(|s| s.channels))?;
        (crate::channel_choice::searched(*self, channels.file) == channels).then_some(channels.file)
    }

    /// True when the "Call detection" overlay is shown for the method picked
    /// in the Calls tab. Until the user uses its switch, the
    /// in-built detector's boxes are off and the classifiers' (and Birds and
    /// bats') are on, as they were when each had its own switch. Always
    /// false while the method is "None". Reactive.
    pub fn boxes_on(&self) -> bool {
        let method = self.call_detection.method().get();
        method != DetectionMethod::Off
            && self
                .call_detection
                .boxes_shown()
                .get()
                .unwrap_or(method != DetectionMethod::Inbuilt)
    }

    /// [`Self::boxes_on`] without tracking.
    pub fn boxes_on_untracked(&self) -> bool {
        untrack(|| self.boxes_on())
    }

    /// Reactive variant of [`current_file_id`] — tracks `files` and
    /// `current_file_index` so callers inside Effects/views re-run when the
    /// active file changes.
    pub fn current_file_id_tracked(&self) -> Option<u64> {
        let idx = self.library.current_index().get()?;
        self.library
            .files()
            .with(|files| files.get(idx).map(|f| f.id))
    }

    /// Apply a snapshot to the annotation store: `Some` inserts/replaces,
    /// `None` (the file had no annotation set before the first change) empties
    /// the file's set. Used by undo/redo restore.
    ///
    /// The set is emptied, not removed, so that the save below writes it:
    /// with no set in the store `save_annotations` writes nothing, and the
    /// saved file (and its Google Drive copy) would keep the annotations the
    /// undo took away.
    fn restore_annotation_snapshot(
        &self,
        file_id: u64,
        snapshot: Option<crate::annotations::AnnotationSet>,
    ) {
        self.annotations.store().update(|store| match snapshot {
            Some(set) => store.insert(file_id, set),
            None => {
                if let Some(set) = store.get_mut(file_id) {
                    set.annotations.clear();
                    set.lowest_bat_hz = None;
                    set.generated = Default::default();
                    set.scenes = Default::default();
                    set.open_with = None;
                    set.set_scenes_version();
                }
            }
        });
        // Persist the file we actually mutated. The global autosave Effect only
        // saves the currently-DISPLAYED file, so undoing/redoing a change on a
        // file the user has since switched away from would otherwise never reach
        // disk. If that file is no longer loaded, skip — its orphaned snapshot
        // can't be persisted meaningfully.
        if let Some(idx) = self.file_idx_for_id(file_id) {
            crate::opfs::save_annotations(*self, idx);
        }
    }

    /// Snapshot the current file's annotation set onto the undo stack.
    /// Call this BEFORE making any annotation mutation.
    pub fn snapshot_annotations(&self) {
        let file_id = match self.current_file_id() {
            Some(id) => id,
            None => return,
        };
        let store = self.annotations.store().get_untracked();
        let snapshot = store.get(file_id).cloned();
        self.annotations.undo_stack().update(|stack| {
            stack.push_undo(UndoEntry { file_id, snapshot });
        });
    }

    /// Frequency bounds to restore when converting a segment back to a region:
    /// the active BandFF/focus range if any, else the current display range
    /// (falling back to the file's max frequency). Shared by `toggle_q_freq_bounds`.
    fn region_freq_bounds(&self, file_idx: usize) -> (f64, f64) {
        let ff = self
            .viewmode
            .focus_stack()
            .get_untracked()
            .effective_range_ignoring_hfr();
        if ff.is_active() {
            (ff.lo, ff.hi)
        } else {
            let files = self.library.files().get_untracked();
            let file_max = files
                .get(file_idx)
                .map(|f| f.spectrogram.max_freq)
                .unwrap_or(96_000.0);
            (
                self.view.min_display_freq().get_untracked().unwrap_or(0.0),
                self.view
                    .max_display_freq()
                    .get_untracked()
                    .unwrap_or(file_max),
            )
        }
    }

    /// Q-key: toggle frequency bounds (region ↔ segment) on the transient
    /// selection if one exists, otherwise on the selected annotations. Returns
    /// true if it acted (so the caller can `prevent_default`). Lives here, next
    /// to `snapshot_annotations`, to keep annotation-store mutation out of the
    /// global keydown handler.
    pub fn toggle_q_freq_bounds(&self) -> bool {
        if let Some(sel) = self.interaction.selection().get_untracked() {
            // Transient selection exists — toggle it.
            if sel.freq_low.is_some() && sel.freq_high.is_some() {
                // Strip freq bounds: region → segment.
                self.interaction.selection().set(Some(Selection {
                    freq_low: None,
                    freq_high: None,
                    ..sel
                }));
                self.show_info_toast("Region → Segment (Q)");
            } else {
                // Restore freq bounds from BandFF range: segment → region.
                let idx = self.library.current_index().get_untracked().unwrap_or(0);
                let (lo, hi) = self.region_freq_bounds(idx);
                self.interaction.selection().set(Some(Selection {
                    freq_low: Some(lo),
                    freq_high: Some(hi),
                    ..sel
                }));
                self.show_info_toast("Segment → Region (Q)");
            }
            return true;
        }

        // No transient selection — toggle the selected annotations.
        let sel_ids = self.annotations.selected_ids().get_untracked();
        let Some(idx) = self.library.current_index().get_untracked() else {
            return false;
        };
        if sel_ids.is_empty() {
            return false;
        }
        let file_id = self.current_file_id();
        // Check if all selected annotations are regions (have freq bounds).
        let store = self.annotations.store().get_untracked();
        let all_have_freq = if let Some(set) = file_id.and_then(|id| store.get(id)) {
            sel_ids.iter().all(|id| {
                set.annotations.iter().find(|a| &a.id == id).is_some_and(|a| {
                    matches!(&a.kind, AnnotationKind::Region(r) if r.freq_low.is_some() && r.freq_high.is_some())
                })
            })
        } else {
            false
        };
        drop(store);
        self.snapshot_annotations();
        if all_have_freq {
            // Region → Segment: strip freq bounds, don't reset BandFF.
            self.annotations.store().update(|store| {
                if let Some(set) = file_id.and_then(|id| store.get_mut(id)) {
                    for ann in set.annotations.iter_mut() {
                        if sel_ids.contains(&ann.id) {
                            if let AnnotationKind::Region(ref mut r) = ann.kind {
                                r.freq_low = None;
                                r.freq_high = None;
                                ann.modified_at = js_sys::Date::new_0()
                                    .to_iso_string()
                                    .as_string()
                                    .unwrap_or_default();
                            }
                        }
                    }
                }
            });
            self.annotations.dirty().set(true);
            self.show_info_toast("Region → Segment (Q)");
        } else {
            // Segment → Region: use BandFF height.
            let (lo, hi) = self.region_freq_bounds(idx);
            self.annotations.store().update(|store| {
                if let Some(set) = file_id.and_then(|id| store.get_mut(id)) {
                    for ann in set.annotations.iter_mut() {
                        if sel_ids.contains(&ann.id) {
                            if let AnnotationKind::Region(ref mut r) = ann.kind {
                                if r.freq_low.is_none() || r.freq_high.is_none() {
                                    r.freq_low = Some(lo);
                                    r.freq_high = Some(hi);
                                    ann.modified_at = js_sys::Date::new_0()
                                        .to_iso_string()
                                        .as_string()
                                        .unwrap_or_default();
                                }
                            }
                        }
                    }
                }
            });
            self.annotations.dirty().set(true);
            self.show_info_toast("Segment → Region (Q)");
        }
        true
    }

    /// Undo the last annotation operation. When its file was closed since, this only
    /// brings the file back: the change would not be seen.
    pub fn undo_annotations(&self) {
        let stack = self.annotations.undo_stack();
        let last = stack.with_untracked(|s| s.undo.back().map(|e| e.file_id));
        if let Some(id) = last.filter(|id| crate::closing::is_closing(*self, *id)) {
            crate::closing::undo(*self, id);
            return;
        }
        let entry = {
            let mut popped = None;
            self.annotations.undo_stack().update(|stack| {
                popped = stack.undo.pop_back();
            });
            match popped {
                Some(e) => e,
                None => return,
            }
        };

        // Save current state to redo before restoring
        let store = self.annotations.store().get_untracked();
        let current = store.get(entry.file_id).cloned();
        self.annotations.undo_stack().update(|stack| {
            stack.redo.push_back(UndoEntry {
                file_id: entry.file_id,
                snapshot: current,
            });
        });

        // Restore the snapshot
        self.restore_annotation_snapshot(entry.file_id, entry.snapshot);
        self.annotations.dirty().set(true);
    }

    /// Redo the last undone annotation operation, unless its file was closed since.
    pub fn redo_annotations(&self) {
        let stack = self.annotations.undo_stack();
        let last = stack.with_untracked(|s| s.redo.back().map(|e| e.file_id));
        if last.is_some_and(|id| crate::closing::is_closing(*self, id)) {
            return;
        }
        let entry = {
            let mut popped = None;
            self.annotations.undo_stack().update(|stack| {
                popped = stack.redo.pop_back();
            });
            match popped {
                Some(e) => e,
                None => return,
            }
        };

        // Save current state to undo before restoring
        let store = self.annotations.store().get_untracked();
        let current = store.get(entry.file_id).cloned();
        self.annotations.undo_stack().update(|stack| {
            stack.undo.push_back(UndoEntry {
                file_id: entry.file_id,
                snapshot: current,
            });
        });

        // Restore the snapshot
        self.restore_annotation_snapshot(entry.file_id, entry.snapshot);
        self.annotations.dirty().set(true);
    }

    /// Whether there's something to undo.
    pub fn can_undo(&self) -> bool {
        !self.annotations.undo_stack().get().undo.is_empty()
    }

    /// Whether there's something to redo.
    pub fn can_redo(&self) -> bool {
        !self.annotations.undo_stack().get().redo.is_empty()
    }

    pub fn show_info_toast(&self, msg: impl Into<String>) {
        self.status.level().set(StatusLevel::Info);
        self.status.message().set(Some(msg.into()));
    }

    pub fn show_error_toast(&self, msg: impl Into<String>) {
        self.status.level().set(StatusLevel::Error);
        self.status.message().set(Some(msg.into()));
    }

    /// Shows an error until the user closes it, for what happens while the user may
    /// be looking elsewhere: the mic was unplugged, and the recording has stopped.
    pub fn show_lasting_toast(&self, msg: impl Into<String>) {
        let msg = msg.into();
        self.status.lasting().set(Some(msg.clone()));
        self.show_error_toast(msg);
    }

    /// Start tracking a loading file. Returns a unique ID for updates.
    pub fn loading_start(&self, name: &str) -> u64 {
        let id = self.library.loading_next_id().get_untracked();
        self.library.loading_next_id().set(id + 1);
        self.library.loading().update(|v| {
            v.push(LoadingEntry {
                id,
                name: name.to_string(),
                stage: LoadingStage::Decoding,
                in_background: false,
            });
        });
        id
    }

    /// The user has gone on to something else while file `id` loads.
    pub fn loading_in_background(&self, id: u64) {
        self.library.loading().update(|v| {
            if let Some(entry) = v.iter_mut().find(|e| e.id == id) {
                entry.in_background = true;
            }
        });
    }

    /// Show the file at `idx` of the file list, which load `load_id` has just
    /// added. A file that was loaded in the background is shown only when nothing
    /// is open. Returns whether it is shown.
    pub fn show_loaded(&self, load_id: u64, idx: usize) -> bool {
        let in_background = self
            .library
            .loading()
            .with_untracked(|v| v.iter().any(|e| e.id == load_id && e.in_background));
        let show = !in_background || untrack(|| self.no_recording_open());
        if show {
            self.library.current_index().set(Some(idx));
        }
        show
    }

    /// Whether a file is being opened, which takes much of the processor's time.
    /// A download from Google Drive does not, and can take many minutes.
    pub fn is_opening_file(&self) -> bool {
        self.library.loading().with_untracked(|v| {
            v.iter()
                .any(|e| !matches!(e.stage, LoadingStage::Downloading(_)))
        })
    }

    /// Update the stage for a loading file by ID.
    pub fn loading_update(&self, id: u64, stage: LoadingStage) {
        self.library.loading().update(|v| {
            if let Some(entry) = v.iter_mut().find(|e| e.id == id) {
                entry.stage = stage;
            }
        });
    }

    /// Remove a loading entry (finished or failed) and clear the loading_id on the file.
    pub fn loading_done(&self, id: u64) {
        self.library.loading().update(|v| v.retain(|e| e.id != id));
        self.library.files().update(|files| {
            if let Some(f) = files.iter_mut().find(|f| f.loading_id == Some(id)) {
                f.loading_id = None;
            }
        });
    }

    pub fn log_debug(&self, level: &str, msg: impl Into<String>) {
        let timestamp = js_sys::Date::now();
        let msg_str = msg.into();
        log::info!("[{}] {}", level, &msg_str);
        self.status.debug_log().update(|entries| {
            entries.push((timestamp, level.to_string(), msg_str));
            if entries.len() > 500 {
                entries.drain(0..entries.len() - 500);
            }
        });
    }

    /// Temporarily suspend follow-cursor when the user scrolls or pans.
    /// Re-engagement happens automatically once the playhead is on-screen
    /// and 200ms have passed since the last scroll action.
    pub fn suspend_follow(&self) {
        if self.playback.is_playing().get_untracked() {
            self.view.user_panned_during_playback().set(true);
        }
        if self.view.follow_cursor().get_untracked() && self.playback.is_playing().get_untracked() {
            self.view.follow_suspended().set(true);
            self.view
                .follow_visible_since()
                .set(Some(js_sys::Date::now()));
        }
    }

    /// Suspend the waterfall smooth-scroll animation for `delay_ms` from now so
    /// the user can drag backwards during live listening/recording without
    /// the display immediately snapping back to the live edge. Called on every
    /// pan tick so the timer always extends past the last gesture.
    pub fn suspend_waterfall_follow(&self, delay_ms: f64) {
        if self.sound_in_untracked() {
            let until = js_sys::Date::now() + delay_ms;
            self.mic.scroll_user_pan_until().set(until);
        }
    }

    /// Immediately re-engage the waterfall smooth-scroll animation, cancelling
    /// any pan grace window. Called when the user pans/flicks to the live edge
    /// so the view keeps scrolling with incoming audio instead of freezing.
    pub fn resume_waterfall_follow(&self) {
        self.mic.scroll_user_pan_until().set(0.0);
    }

    pub fn compute_auto_gain(&self) -> f64 {
        let files = self.library.files().get();
        let idx = self.library.current_index().get();
        self.compute_auto_gain_inner(&files, idx)
    }

    /// Untracked version for use inside render Effects that already subscribe
    /// to `files` and `current_file_index`. Avoids redundant Vec clone + subscription.
    pub fn compute_auto_gain_untracked(&self) -> f64 {
        self.library.files().with_untracked(|files| {
            let idx = self.library.current_index().get_untracked();
            self.compute_auto_gain_inner(files, idx)
        })
    }

    fn compute_auto_gain_inner(&self, files: &[LoadedFile], idx: Option<usize>) -> f64 {
        let Some(file_index) = idx else { return 0.0 };
        let Some(file) = files.get(file_index) else {
            return 0.0;
        };

        let first_30s_db = crate::channel_choice::first_30s_peak_db(self, file);
        let peak_db = match self.gain.peak_source().get() {
            PeakSource::First30s => first_30s_db,
            // The first-30 s peak until the whole file has been read
            // (`level_pass`). When the whole-file peak arrives while playing,
            // a lower gain is applied to the playing stream smoothly, and a
            // higher one is held back until the next play
            // (`playback::whole_file_peak_changed`).
            PeakSource::FullWave => {
                if let Some((id, held_db)) = self.gain.held_auto_db().get() {
                    if id == file.id {
                        return held_db;
                    }
                }
                crate::channel_choice::whole_file_peak_db(self, file).or(first_30s_db)
            }
            PeakSource::Selection => self.lookup_selection_peak(file).or(first_30s_db),
            // Until the processed peak is measured (and while playing, when
            // no scan starts), use the raw first-30 s peak.
            PeakSource::Processed => self.lookup_processed_peak(file).flatten().or(first_30s_db),
        };
        let Some(peak_db) = peak_db else { return 0.0 };
        // Cap at +60 dB to avoid extreme amplification of very quiet recordings
        (-3.0 - peak_db).min(60.0)
    }

    /// True peak of what playback would play (the selection with its
    /// frequency band, or the first 30 s), after the playback filters and
    /// mode and before gain. `None` until measured; `Some(None)` when it was silent.
    /// Starts a scan when the settings differ from the last measurement.
    /// Re-runs when the measurement arrives and when the main DSP settings
    /// or the selection change.
    fn lookup_processed_peak(&self, file: &LoadedFile) -> Option<Option<f64>> {
        // Subscribe to the settings that most often change the processed
        // audio, so the gain follows them (the snapshot below is untracked).
        let _ = (
            self.playback.mode().get(),
            self.filter.enabled().get(),
            self.filter.freq_low().get(),
            self.filter.freq_high().get(),
            self.notch.enabled().get(),
            self.noise_reduce.enabled().get(),
            self.noise_reduce.strength().get(),
            self.transform.het_frequency().get(),
            self.transform.het_ssb_comb().get(),
            self.transform.het_comb().get(),
            self.transform.after().get(),
            self.viewmode.channel_view().get(),
            self.interaction.selection().get(),
            self.interaction.active_focus().get(),
            self.filter.band_ff_mark().get(),
            self.annotations.selected_ids().get(),
        );
        let view = self.viewmode.channel_view().get_untracked();
        let selection = crate::audio::playback::selection_to_play(self);
        let range_secs = match selection {
            Some(sel) => (sel.time_start, sel.time_end),
            None => (0.0, crate::audio::peak::PROCESSED_PEAK_SECS),
        };
        let params =
            crate::audio::playback::snapshot_dsp_params(self, selection, file.audio.sample_rate);
        let fingerprint = crate::audio::peak::processed_fingerprint(&params, view, range_secs);
        if let Some(peak) = self
            .gain
            .processed_peak_cache()
            .with(|c| c.get(file.id, fingerprint))
        {
            return Some(peak);
        }
        // Tracked, so a scan held back during playback starts when it stops.
        if !self.playback.is_playing().get() {
            crate::audio::peak::start_processed_peak_scan(
                *self,
                file.id,
                view,
                range_secs,
                fingerprint,
                params,
            );
        }
        None
    }

    /// True while Auto gain waits for the DSP peak of the current file, and
    /// uses the raw peak meanwhile. Reactive.
    pub fn processed_peak_measuring(&self) -> bool {
        if self.gain.peak_source().get() != PeakSource::Processed {
            return false;
        }
        let Some(idx) = self.library.current_index().get() else {
            return false;
        };
        self.library.files().with(|files| {
            files
                .get(idx)
                .is_some_and(|f| self.lookup_processed_peak(f).is_none())
        })
    }

    /// Look up cached selection peak, or trigger an async scan if not cached.
    /// Returns None if no selection or not yet computed.
    /// Does not start new scans while audio is playing to avoid mid-play gain jumps.
    fn lookup_selection_peak(&self, file: &LoadedFile) -> Option<f64> {
        let sel = self.interaction.selection().get()?;
        let sr = file.audio.sample_rate as f64;
        let start_sample = (sel.time_start * sr) as u64;
        let end_sample = (sel.time_end * sr) as u64;
        if end_sample <= start_sample {
            return None;
        }

        let view = file
            .audio
            .source
            .measured_view(self.viewmode.channel_view().get());
        let key = (file.id, start_sample, end_sample, view);

        // Check cache (reactive read so we re-run when cache updates)
        if let Some(&peak_db) = self.gain.selection_peak_cache().get().get(&key) {
            return peak_db;
        }

        // Don't start new scans while playing — avoid mid-play gain jumps
        if self.playback.is_playing().get_untracked() {
            return None;
        }

        // Not cached — kick off async scan
        crate::audio::peak::start_selection_peak_scan(
            *self,
            file.id,
            start_sample,
            end_sample,
            view,
        );

        // Return None for now; will re-run when cache is updated
        None
    }

    // ── Focus Stack helpers ─────────────────────────────────────────────

    /// The active BandFF focus range as `(lo, hi)`, or `None` when inactive.
    /// Single source of the `hi > lo` sentinel that the `band_ff_freq_lo/hi`
    /// signal pair encodes — prefer this over reading the pair and testing
    /// `hi > lo` (or `lo == 0.0`) inline. Subscribes to both signals.
    pub fn band_ff_range(&self) -> Option<(f64, f64)> {
        let lo = self.filter.band_ff_freq_lo().get();
        let hi = self.filter.band_ff_freq_hi().get();
        (hi > lo).then_some((lo, hi))
    }

    /// Untracked variant of [`Self::band_ff_range`] for event handlers / one-shot reads.
    pub fn band_ff_range_untracked(&self) -> Option<(f64, f64)> {
        let lo = self.filter.band_ff_freq_lo().get_untracked();
        let hi = self.filter.band_ff_freq_hi().get_untracked();
        (hi > lo).then_some((lo, hi))
    }

    /// Called by drag handles, axis drag, input fields.
    /// Updates the focus stack and syncs output signals immediately.
    pub fn set_band_ff_range(&self, lo: f64, hi: f64) {
        use crate::focus_stack::FocusRange;
        self.viewmode.focus_stack().update(|s| {
            s.set_user_range(FocusRange::new(lo, hi));
        });
        self.sync_focus_outputs();
    }

    /// Called when an edge or the whole of the band in force is dragged. A
    /// marked peak stays marked while it is inside the band.
    pub fn move_band_ff_edges(&self, lo: f64, hi: f64) {
        self.viewmode.focus_stack().update(|s| s.move_edges(lo, hi));
        self.sync_focus_outputs();
    }

    /// Whether the HFR band is being dragged, in the main view or on the
    /// frequency strip. Tracked.
    pub fn band_ff_in_drag(&self) -> bool {
        let handle = self.interaction.spec_drag_handle().get();
        self.filter.band_ff_dragging().get() || handle.is_some_and(SpectrogramHandle::is_band_ff)
    }

    /// Push a bat book BandFF override. Enables HFR if not already on.
    pub fn push_bat_book_ff(&self, lo: f64, hi: f64) {
        self.push_ff_layer(crate::focus_stack::FocusSource::BatBook, lo, hi);
    }

    fn push_ff_layer(&self, source: crate::focus_stack::FocusSource, lo: f64, hi: f64) {
        use crate::focus_stack::{AppMode, FocusRange};
        let stack = self.viewmode.focus_stack();
        let mode = self.playback.mode().get_untracked();
        let (was_on, for_band, own_mode, own_pass) = stack.with_untracked(|s| {
            (
                s.hfr_enabled(),
                matches!(s.app_mode(mode), Some(AppMode::ForBand(_))),
                s.saved_playback_mode(),
                s.saved_bandpass_mode(),
            )
        });
        stack.update(|s| {
            s.push_override(source, FocusRange::new(lo, hi));
            s.set_hfr_enabled(true);
        });
        if !was_on {
            self.swap_gains();
        }
        // Ensure playback mode is not Normal when HFR is on. A mode chosen
        // because of a peak is chosen again in `sync_focus_outputs`.
        if mode == PlaybackMode::Normal && !for_band {
            let start = own_mode.unwrap_or(PlaybackMode::PitchShift);
            stack.update(|s| s.set_app_mode(own_mode.is_none().then_some(AppMode::Start(start))));
            self.playback.mode().set(start);
        }
        if self.filter.bandpass_mode().get_untracked() == BandpassMode::Off {
            self.filter
                .bandpass_mode()
                .set(own_pass.unwrap_or(BandpassMode::Auto));
        }
        self.sync_focus_outputs();
    }

    /// Takes the band of `source` off the focus stack
    /// (`FocusStack::pop_override`). Without one the stack is not written:
    /// each change of any annotation comes here, and a write runs all Effects
    /// of the HFR band again.
    fn pop_ff_layer(
        &self,
        source: crate::focus_stack::FocusSource,
    ) -> Option<crate::focus_stack::FocusRange> {
        let stack = self.viewmode.focus_stack();
        if !stack.with_untracked(|s| s.has_override(source)) {
            return None;
        }
        let mut restore = None;
        stack.update(|s| restore = s.pop_override(source));
        restore
    }

    /// Pop the bat book BandFF override. Restores previous state if not adopted.
    pub fn pop_bat_book_ff(&self) {
        use crate::focus_stack::FocusSource;
        if let Some(range) = self.pop_ff_layer(FocusSource::BatBook) {
            if !range.is_active() {
                // No active focus to restore — turn off HFR
                self.turn_off_layers_hfr();
            }
        }
        // If adopted (restore is None): user range is correct, HFR stays as-is
        self.sync_focus_outputs();
    }

    /// Turns HFR off when it was on only for the band of a species or an
    /// annotation. The caller writes the outputs.
    fn turn_off_layers_hfr(&self) {
        let stack = self.viewmode.focus_stack();
        if !stack.with_untracked(|s| s.hfr_enabled()) {
            return;
        }
        stack.update(|s| s.set_hfr_enabled(false));
        self.swap_gains();
        self.playback.mode().set(PlaybackMode::Normal);
        self.filter.bandpass_mode().set(BandpassMode::Off);
    }

    /// Push an annotation BandFF override. Only for annotations with freq bounds.
    pub fn push_annotation_ff(&self, lo: f64, hi: f64) {
        self.push_ff_layer(crate::focus_stack::FocusSource::Annotation, lo, hi);
    }

    /// Pop the annotation BandFF override.
    pub fn pop_annotation_ff(&self) {
        use crate::focus_stack::FocusSource;
        if let Some(range) = self.pop_ff_layer(FocusSource::Annotation) {
            if !range.is_active()
                && !self
                    .viewmode
                    .focus_stack()
                    .get_untracked()
                    .has_override(FocusSource::BatBook)
            {
                self.turn_off_layers_hfr();
            }
        }
        self.sync_focus_outputs();
    }

    /// Frequency bounds implied by the current annotation selection, if any.
    pub fn selected_annotation_focus_range(&self) -> Option<(f64, f64)> {
        let file_id = self.current_file_id()?;
        let ids = self.annotations.selected_ids().get_untracked();
        if ids.is_empty() {
            return None;
        }

        let store = self.annotations.store().get_untracked();
        let set = store.get(file_id)?;

        let mut freq_lo = f64::MAX;
        let mut freq_hi = f64::MIN;
        let mut found = false;

        for ann in &set.annotations {
            if !ids.contains(&ann.id) {
                continue;
            }

            let range = match &ann.kind {
                AnnotationKind::Region(region) => match (region.freq_low, region.freq_high) {
                    (Some(lo), Some(hi)) => Some((lo.min(hi), lo.max(hi))),
                    _ => None,
                },
                AnnotationKind::Measurement(measurement) => Some((
                    measurement.start_freq.min(measurement.end_freq),
                    measurement.start_freq.max(measurement.end_freq),
                )),
                _ => None,
            };

            if let Some((lo, hi)) = range {
                freq_lo = freq_lo.min(lo);
                freq_hi = freq_hi.max(hi);
                found = true;
            }
        }

        if found && freq_hi - freq_lo > 100.0 {
            Some((freq_lo, freq_hi))
        } else {
            None
        }
    }

    /// Keep the annotation focus override in sync with the current selection.
    pub fn sync_annotation_auto_focus(&self) {
        if !self.annotations.auto_focus().get_untracked() {
            self.pop_annotation_ff();
            return;
        }

        if let Some((lo, hi)) = self.selected_annotation_focus_range() {
            self.push_annotation_ff(lo, hi);
        } else {
            self.pop_annotation_ff();
        }
    }

    /// Set the playback gain mode, keeping `gain.auto` and the mode the Gain
    /// switch turns back on in step.
    pub fn set_gain_mode(&self, mode: GainMode) {
        if mode.is_auto() {
            self.gain.mode_last_auto().set(mode);
        }
        self.gain.mode().set(mode);
        self.gain.auto().set(mode.is_auto());
    }

    /// The Gain switch: off, or back to the last auto mode. While the mic is on it is about
    /// the live sound, which has a gain of its own.
    pub fn toggle_gain(&self) {
        if self.sound_in_untracked() {
            self.gain.live_on().update(|on| *on = !*on);
            return;
        }
        let mode = self.gain.mode().get_untracked();
        if mode == GainMode::Off {
            self.set_gain_mode(self.gain.mode_last_auto().get_untracked());
        } else {
            if mode.is_auto() {
                self.gain.mode_last_auto().set(mode);
            }
            self.gain.mode().set(GainMode::Off);
            self.gain.auto().set(false);
        }
    }

    /// The mode HFR starts in: `saved`, the one it was last used with, else
    /// pitch shift for a file that can hold ultrasound. `now` is the mode
    /// before HFR is turned on.
    pub(crate) fn hfr_start_mode(
        &self,
        saved: Option<PlaybackMode>,
        now: PlaybackMode,
    ) -> PlaybackMode {
        if let Some(mode) = saved {
            return mode;
        }
        // For ≤48 kHz files, keep 1:1 — HF is used for bandpass only.
        let sample_rate = self.library.files().with_untracked(|files| {
            self.library
                .current_index()
                .get_untracked()
                .and_then(|i| files.get(i))
                .map(|f| f.audio.sample_rate)
                .unwrap_or(0)
        });
        let ultrasonic =
            sample_rate == 0 || crate::dsp::ultrasonic::is_ultrasonic_rate(sample_rate);
        if now == PlaybackMode::Normal && ultrasonic {
            PlaybackMode::PitchShift
        } else {
            now
        }
    }

    /// Swap gain_db between HFR-on and HFR-off so we don't blast eardrums.
    /// Every way of turning HFR on or off calls this: files and scenes read the
    /// two gains by whether HFR is on.
    fn swap_gains(&self) {
        let current_gain = self.gain.db().get_untracked();
        let stashed_gain = self.gain.db_stash().get_untracked();
        self.gain.db().set(stashed_gain);
        self.gain.db_stash().set(current_gain);
    }

    /// Toggle HFR on/off. Saves/restores playback mode, bandpass, and gain.
    pub fn toggle_hfr(&self) {
        self.swap_gains();
        let stack = self.viewmode.focus_stack().get_untracked();
        if stack.hfr_enabled() {
            // Turning off: save current mode
            let current_mode = self.playback.mode().get_untracked();
            let current_bp = self.filter.bandpass_mode().get_untracked();
            self.viewmode
                .focus_stack()
                .update(|s| s.turn_hfr_off(current_mode, current_bp));
            self.filter.bandpass_mode().set(BandpassMode::Off);
            self.playback.mode().set(PlaybackMode::Normal);
        } else {
            // Turning on
            let now = self.playback.mode().get_untracked();
            let mode = self.hfr_start_mode(stack.saved_playback_mode(), now);
            if stack.saved_playback_mode().is_some() || mode != now {
                self.playback.mode().set(mode);
            }
            let pass = stack.saved_bandpass_mode().unwrap_or(BandpassMode::Auto);
            // At a peak `sync_focus_outputs` below chooses both for the band.
            self.viewmode
                .focus_stack()
                .update(|s| s.turn_hfr_on(now, mode, pass));
            self.filter.bandpass_mode().set(pass);
        }
        self.sync_focus_outputs();
    }

    /// Public re-sync of focus outputs. Call this when the active Nyquist
    /// changes (mic opened, listen/record toggled, current file changed) so
    /// the band-FF output signals re-clamp without losing user intent stored
    /// in the focus stack.
    pub fn resync_focus_outputs(&self) {
        self.sync_focus_outputs();
    }

    /// Sync the focus stack's effective range to the output signals
    /// (band_ff_freq_lo, band_ff_freq_hi, band_ff_mark, hfr_enabled). The
    /// output is clamped to the active Nyquist (mic SR/2 when listening or
    /// recording, file SR/2 otherwise) so the band can never exceed what the
    /// source can resolve. The unclamped user intent stays in the focus stack
    /// and re-applies when the source changes back. A playback mode and PASS
    /// that were chosen because of a peak are chosen again for the band.
    pub fn sync_focus_outputs(&self) {
        let stack = self.viewmode.focus_stack().get_untracked();
        let eff = stack.effective_range();
        let hfr = stack.hfr_enabled();
        let nyq = self.active_nyquist();
        let clamped_lo = eff.lo.clamp(0.0, nyq);
        let clamped_hi = eff.hi.clamp(clamped_lo, nyq);
        if self.filter.band_ff_freq_lo().get_untracked() != clamped_lo {
            self.filter.band_ff_freq_lo().set(clamped_lo);
        }
        if self.filter.band_ff_freq_hi().get_untracked() != clamped_hi {
            self.filter.band_ff_freq_hi().set(clamped_hi);
        }
        let mark = eff.with_edges(clamped_lo, clamped_hi).mark;
        if self.filter.band_ff_mark().get_untracked() != mark {
            self.filter.band_ff_mark().set(mark);
        }
        if self.viewmode.hfr_enabled().get_untracked() != hfr {
            self.viewmode.hfr_enabled().set(hfr);
        }
        crate::listen::sync_with_band(*self);
    }

    /// The app's "Lowest bat frequency" setting (Settings > Bats): where bat
    /// calls start for call detection, the loudest-frequency line, ZC division
    /// and the default HFR band, unless a file has its own value. Tracked.
    pub fn lowest_bat_hz_setting(&self) -> f32 {
        self.call_detection.params().with(|p| p.min_bat_hz)
    }

    /// Change the app's lowest bat frequency and save it.
    pub fn set_lowest_bat_hz(&self, hz: f32) {
        self.call_detection.params().update(|p| p.min_bat_hz = hz);
        crate::settings::set_lowest_bat_hz(hz);
    }

    /// The lowest bat frequency saved in one file's .batm, if it has its own.
    /// Untracked.
    pub fn file_lowest_bat_hz(&self, file_id: u64) -> Option<f32> {
        self.annotations
            .store()
            .with_untracked(|s| s.get(file_id).and_then(|set| set.lowest_bat_hz))
    }

    /// The lowest bat frequency in force for one file: its own, or the app
    /// setting. Untracked.
    pub fn lowest_bat_hz_for(&self, file_id: u64) -> f32 {
        self.file_lowest_bat_hz(file_id).unwrap_or_else(|| {
            self.call_detection
                .params()
                .with_untracked(|p| p.min_bat_hz)
        })
    }

    /// The current file's own lowest bat frequency, if it has one. Tracked.
    pub fn current_file_lowest_bat_hz(&self) -> Option<f32> {
        let id = self.current_file_id_tracked()?;
        self.annotations
            .store()
            .with(|s| s.get(id).and_then(|set| set.lowest_bat_hz))
    }

    /// The lowest bat frequency in force for the current file. Tracked: it
    /// changes with the file, its .batm value and the app setting.
    pub fn lowest_bat_hz(&self) -> f32 {
        let setting = self.lowest_bat_hz_setting();
        self.current_file_lowest_bat_hz().unwrap_or(setting)
    }

    /// Call-detection settings for the current file, with its lowest bat
    /// frequency in force. Tracked.
    pub fn call_detection_params(&self) -> crate::dsp::call_detect::CallScanParams {
        crate::dsp::call_detect::CallScanParams {
            min_bat_hz: self.lowest_bat_hz(),
            ..self.call_detection.params().get()
        }
    }

    /// The current file's peak sample level (linear), from the whole file
    /// when it has been scanned and else the first 30 s; 0 when unknown.
    /// ZC playback compresses its clicks below this level. Tracked.
    pub fn zc_reference(&self) -> f32 {
        let Some(idx) = self.library.current_index().get() else {
            return 0.0;
        };
        self.library.files().with(|files| {
            files
                .get(idx)
                .and_then(|f| {
                    crate::channel_choice::whole_file_peak_db(self, f)
                        .or_else(|| crate::channel_choice::first_30s_peak_db(self, f))
                })
                .map_or(0.0, |db| 10f64.powf(db / 20.0) as f32)
        })
    }

    /// [`Self::zc_reference`] without tracking.
    pub fn zc_reference_untracked(&self) -> f32 {
        untrack(|| self.zc_reference())
    }

    /// [`Self::lowest_bat_hz`] without tracking.
    pub fn lowest_bat_hz_untracked(&self) -> f32 {
        match self.current_file_id() {
            Some(id) => self.lowest_bat_hz_for(id),
            None => self
                .call_detection
                .params()
                .with_untracked(|p| p.min_bat_hz),
        }
    }

    /// Give one file its own lowest bat frequency, or `None` to go back to the
    /// app setting, and save it to the file's .batm.
    pub fn set_file_lowest_bat_hz(&self, file_idx: usize, hz: Option<f32>) {
        let Some(file_id) = self.file_id_at(file_idx) else {
            return;
        };
        let new_set = self.library.files().with_untracked(|files| {
            files.get(file_idx).map(|f| {
                let id = f.identity.clone().unwrap_or_else(|| {
                    crate::file_identity::identity_layer1(&f.name, f.audio.metadata.file_size)
                });
                crate::annotations::AnnotationSet::new_with_metadata(
                    id,
                    &f.audio,
                    f.cached_peak_db,
                    f.cached_full_peak_db,
                )
            })
        });
        let Some(new_set) = new_set else {
            return;
        };
        self.annotations.store().update(|store| {
            let set = store.entry_or_insert_with(file_id, || new_set);
            set.lowest_bat_hz = hz;
            set.touch();
        });
        crate::opfs::save_annotations(*self, file_idx);
    }

    /// Highest frequency the active source can carry. When the current file
    /// is the live mic document (armed, listening, or recording), this is the
    /// mic's Nyquist. Otherwise it's the file's spectrogram max_freq. Falls
    /// back to 96 kHz if neither source has reported a sample rate.
    pub fn active_nyquist(&self) -> f64 {
        let cur = self.library.current_index().get_untracked();
        let live = self.live_index_untracked();
        let is_live_doc = matches!((cur, live), (Some(c), Some(l)) if c == l);
        if is_live_doc {
            let sr = self.mic.sample_rate().get_untracked();
            if sr > 0 {
                return sr as f64 / 2.0;
            }
        }
        let files = self.library.files().get_untracked();
        cur.and_then(|i| files.get(i))
            .map(|f| f.spectrogram.max_freq)
            .filter(|m| *m > 0.0)
            .unwrap_or(96_000.0)
    }
}

#[cfg(test)]
mod usb_channel_setting_tests {
    #[test]
    fn video_annotations_choice_filters_by_tag() {
        use super::VideoAnnotations;
        let tags = vec!["call".to_string(), "species=Myotis".to_string()];
        assert!(!VideoAnnotations::None.shows(&tags));
        assert!(VideoAnnotations::All.shows(&[]));
        assert!(VideoAnnotations::Tag("call".into()).shows(&tags));
        assert!(VideoAnnotations::Tag("species=Myotis".into()).shows(&tags));
        // The whole stored tag has to match, not part of it.
        assert!(!VideoAnnotations::Tag("species".into()).shows(&tags));
        assert!(!VideoAnnotations::Tag("call".into()).shows(&[]));
        for choice in [
            VideoAnnotations::None,
            VideoAnnotations::All,
            VideoAnnotations::Tag("species=Myotis".into()),
        ] {
            assert_eq!(VideoAnnotations::from_key(&choice.key()), choice);
        }
        assert_eq!(VideoAnnotations::default(), VideoAnnotations::All);
    }

    #[test]
    fn frequency_range_choice_is_saved_and_migrated() {
        use super::VideoFreqRange;
        for choice in VideoFreqRange::ALL {
            assert_eq!(VideoFreqRange::from_key(choice.key()), choice);
        }
        assert_eq!(VideoFreqRange::from_key("junk"), VideoFreqRange::View);
        // The old "Crop picture at 24 kHz" checkbox, stored as on.
        assert_eq!(
            VideoFreqRange::migrated(Some("true".into())),
            VideoFreqRange::Sound
        );
        assert_eq!(
            VideoFreqRange::migrated(Some("false".into())),
            VideoFreqRange::View
        );
        assert_eq!(VideoFreqRange::migrated(None), VideoFreqRange::View);
    }

    use super::{channel_pick_for, format_channel_pick, parse_channel_pick, ChannelPick};

    fn pick(channels: &[u32], averaged: bool) -> ChannelPick {
        ChannelPick {
            channels: channels.to_vec(),
            averaged,
        }
    }

    #[test]
    fn reads_a_pair_one_channel_or_averaged_and_defaults_the_rest() {
        assert_eq!(parse_channel_pick("5,6"), pick(&[4, 5], false));
        assert_eq!(parse_channel_pick("7"), pick(&[6], false));
        assert_eq!(parse_channel_pick("avg"), pick(&[0, 1], true));
        // An empty value and the old "mix" are the default: 1 and 2 in stereo.
        for v in ["", "mix", "0", "1,2,3", "x"] {
            assert_eq!(parse_channel_pick(v), ChannelPick::default(), "{v}");
        }
        assert_eq!(format_channel_pick(&pick(&[4, 5], false)), "5,6");
        assert_eq!(format_channel_pick(&pick(&[0, 1], true)), "avg");
        assert_eq!(format_channel_pick(&ChannelPick::default()), "");
    }

    #[test]
    fn each_device_keeps_its_own_pick() {
        let picks = std::collections::HashMap::from([("X8".to_string(), pick(&[4, 5], false))]);
        assert_eq!(channel_pick_for(&picks, Some("X8")), pick(&[4, 5], false));
        assert_eq!(
            channel_pick_for(&picks, Some("Other")),
            ChannelPick::default()
        );
        assert_eq!(channel_pick_for(&picks, None), ChannelPick::default());
    }
}
