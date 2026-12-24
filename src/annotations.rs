use crate::unknown_fields::{keep_unknown_fields, KeyUse, KnownFields, UnknownFields};
use oversample_core::erased_sort::SortErased;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Multi-layered file identity for matching annotations to audio files across sessions.
/// Layers are computed progressively — Layer 1 is instant, higher layers are lazy.
///
/// Hash algorithms:
/// - Layer 2 (spot): BLAKE3 multi-point — 16 x 1MB chunks across audio data region
/// - Layer 3 (content): BLAKE3 of entire file with header bytes zeroed
/// - Layer 4 (full): BLAKE3 root hash of entire file (= bao root hash)
/// - Layer 4-alt: SHA-256 of entire file (optional, for compatibility)
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct FileIdentity {
    /// Layer 1: filename (basename only).
    pub filename: String,
    /// Layer 1: file size in bytes.
    pub file_size: u64,

    /// Layer 2: BLAKE3 multi-point spot hash (16 x 1MB chunks across audio data).
    /// Fast even for multi-GB files (reads at most 16 MB). None until computed.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub spot_hash_b3: Option<String>,

    /// Layer 3: Content hash — BLAKE3 of entire file with header bytes zeroed.
    /// Survives metadata/header edits while preserving audio content identity.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub content_hash: Option<String>,

    /// Layer 4: Full file BLAKE3 hash (= bao root hash). Computed on demand.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub full_blake3: Option<String>,

    /// Layer 4-alt: Full file SHA-256. For compatibility and paranoid verification.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub full_sha256: Option<String>,

    /// Legacy Layer 2 spot hash (SHA-256, 3x4KB). Read from old v2 sidecars.
    /// Not written in new sidecars.
    #[serde(skip_serializing_if = "Option::is_none", default, alias = "spot_hash")]
    pub legacy_spot_hash: Option<String>,

    /// Audio data region byte offset within the file (WAV: data chunk start).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub data_offset: Option<u64>,
    /// Audio data region byte length.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub data_size: Option<u64>,

    /// File last-modified timestamp (ms since epoch, as string).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_modified: Option<String>,

    /// Original file path (Tauri only). Used for sidecar file placement and re-finding.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file_path: Option<String>,

    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(FileIdentity);

/// Confidence level when matching a FileIdentity against another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchConfidence {
    /// No match at all.
    None,
    /// Only filename + size match (fragile).
    Weak,
    /// Spot-check hash matches (very likely the same file).
    Likely,
    /// Audio-data hash matches (same audio content, possibly different metadata).
    High,
    /// Full SHA-256 matches (identical files).
    Certain,
}

impl FileIdentity {
    /// True when both identities name the same file, by the rule projects use.
    /// When both have a spot hash, the spot hashes must be equal.
    /// Otherwise the file name and the file size must both be equal.
    pub fn is_same_file(&self, other: &FileIdentity) -> bool {
        if let (Some(a), Some(b)) = (&self.spot_hash_b3, &other.spot_hash_b3) {
            return a == b;
        }
        self.filename == other.filename && self.file_size == other.file_size
    }

    /// Compare two identities and return the highest confidence match.
    pub fn match_confidence(&self, other: &FileIdentity) -> MatchConfidence {
        // Check from highest confidence downward
        // Layer 4: full file hash (BLAKE3 or SHA-256)
        if let (Some(a), Some(b)) = (&self.full_blake3, &other.full_blake3) {
            if a == b {
                return MatchConfidence::Certain;
            }
            return MatchConfidence::None;
        }
        if let (Some(a), Some(b)) = (&self.full_sha256, &other.full_sha256) {
            if a == b {
                return MatchConfidence::Certain;
            }
            return MatchConfidence::None;
        }
        // Layer 3: content hash (header-zeroed BLAKE3)
        if let (Some(a), Some(b)) = (&self.content_hash, &other.content_hash) {
            if a == b {
                return MatchConfidence::High;
            }
            // If content_hash mismatches but data_size is the same, the header may have
            // changed size (different zero-padding length → different content_hash).
            // Don't reject outright — fall through to spot hash check.
            // A full reconstruction can be attempted on-demand via
            // compute_content_hash_reconstructed().
            let same_data_size = matches!(
                (&self.data_size, &other.data_size),
                (Some(a), Some(b)) if *a == *b && *a > 0
            );
            if !same_data_size {
                return MatchConfidence::None;
            }
        }
        // Layer 2: BLAKE3 spot hash
        if let (Some(a), Some(b)) = (&self.spot_hash_b3, &other.spot_hash_b3) {
            if a == b {
                return MatchConfidence::Likely;
            }
            return MatchConfidence::None;
        }
        // Legacy Layer 2: SHA-256 spot hash (for old sidecars)
        if let (Some(a), Some(b)) = (&self.legacy_spot_hash, &other.legacy_spot_hash) {
            if a == b {
                return MatchConfidence::Likely;
            }
            return MatchConfidence::None;
        }
        // Layer 1: filename + size
        if self.filename == other.filename && self.file_size == other.file_size {
            return MatchConfidence::Weak;
        }
        MatchConfidence::None
    }
}

/// A unique annotation identifier (a UUID v4).
///
/// A newtype rather than a bare `String`, so an annotation id can't be silently
/// swapped with an arbitrary string or with some other id-shaped field.
/// `#[serde(transparent)]` keeps the on-disk/JSON form a plain string, so
/// existing `.batm` sidecars load unchanged.
///
/// Keep ids flowing as `AnnotationId` (not `String`) — the pattern to follow:
/// - make a fresh one with [`AnnotationId::new`];
/// - wrap a string crossing a boundary (a DOM dataset value, an FFI string)
///   with `AnnotationId::from(s)`;
/// - compare two ids with `==` (they are `Eq`);
/// - reach the underlying text only at the edges (DOM attributes, logging) via
///   [`AnnotationId::as_str`] or `Display`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AnnotationId(String);

impl AnnotationId {
    /// Generate a fresh random id (UUID v4).
    pub fn new() -> Self {
        Self(generate_uuid())
    }

    /// The underlying string. Use only at edges (DOM attributes, logging);
    /// pass `AnnotationId` itself everywhere else.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for AnnotationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for AnnotationId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<String> for AnnotationId {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl From<&str> for AnnotationId {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

/// A time+frequency region annotation.
/// Frequency bounds are optional — present = "region" (2D box), absent = "segment" (time-only span).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Region {
    pub time_start: f64,
    pub time_end: f64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub freq_low: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub freq_high: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub color: Option<String>,
    /// Whether this region is locked (cannot be resized/moved via handles).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub locked: Option<bool>,
}

impl Region {
    pub fn is_locked(&self) -> bool {
        self.locked.unwrap_or(false)
    }
}

/// A time-position marker (future).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Marker {
    pub time: f64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub color: Option<String>,
}

/// A measurement between two time+frequency points (future).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Measurement {
    pub start_time: f64,
    pub start_freq: f64,
    pub end_time: f64,
    pub end_freq: f64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub label: Option<String>,
}

/// A named group that can contain other annotations or nested groups.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub color: Option<String>,
    /// Whether the group is collapsed in the UI.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub collapsed: Option<bool>,
}

/// Tagged annotation kind — extensible for future types.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum AnnotationKind {
    Region(Region),
    Marker(Marker),
    Measurement(Measurement),
    Group(Group),
}

/// A single annotation with metadata.
///
/// Its `Serialize` and `Deserialize` impls are below: they keep the keys this
/// version does not know in `unknown`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct Annotation {
    pub id: AnnotationId,
    #[serde(flatten)]
    pub kind: AnnotationKind,
    pub created_at: String,
    pub modified_at: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub notes: Option<String>,
    /// Parent group id. None = root level.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub parent_id: Option<AnnotationId>,
    /// Sort order within parent. Lower values sort first.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sort_order: Option<f64>,
    /// User-defined tags (e.g. species, call type).
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tags: Vec<String>,
    /// True when the label was auto-generated (e.g. "Region 3") rather than
    /// set by the user. UI renders default labels in italic. Omitted/None
    /// means the label (if any) is user-authored.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub label_default: Option<bool>,
    /// How the annotation's own play button plays it. None: with the app's
    /// playback settings at the time.
    #[serde(skip_serializing_if = "play_setting_is_unset", default)]
    pub play: Option<PlaySetting>,
    /// Keys this version of the app does not know, written back on save:
    /// keys a later version added, keys of another kind of annotation, and
    /// a `play` value with a mode this version does not have (written only
    /// while `play` is still [`PlaySetting::Unknown`]).
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

/// The keys of an annotation other than its kind's ([`kind_keys`]) and
/// [`KIND_TAG`].
const ANNOTATION_KEYS: [&str; 9] = [
    "id",
    "created_at",
    "modified_at",
    "notes",
    "parent_id",
    "sort_order",
    "tags",
    "label_default",
    "play",
];

/// The key that names an annotation's kind.
const KIND_TAG: &str = "type";

/// The keys of one kind of annotation, as its struct declares them.
fn kind_keys(kind: &AnnotationKind) -> &'static [&'static str] {
    use crate::unknown_fields::struct_fields;
    match kind {
        AnnotationKind::Region(_) => struct_fields::<Region>(),
        AnnotationKind::Marker(_) => struct_fields::<Marker>(),
        AnnotationKind::Measurement(_) => struct_fields::<Measurement>(),
        AnnotationKind::Group(_) => struct_fields::<Group>(),
    }
}

/// What reading an annotation does with each key. The kind is not known
/// until its fields are read, so the fields of every kind are given to the
/// derived code and also kept; those of the annotation's own kind are taken
/// out of `unknown` afterwards. `play` is kept too, for a mode this version
/// does not have.
fn annotation_key_use(name: &str) -> KeyUse {
    use crate::unknown_fields::struct_fields;
    if name == "play" {
        KeyUse::ReadAndKeep
    } else if name == KIND_TAG || ANNOTATION_KEYS.contains(&name) {
        KeyUse::Read
    } else if [
        struct_fields::<Region>(),
        struct_fields::<Marker>(),
        struct_fields::<Measurement>(),
        struct_fields::<Group>(),
    ]
    .iter()
    .any(|keys| keys.contains(&name))
    {
        KeyUse::ReadAndKeep
    } else {
        KeyUse::Keep
    }
}

impl<'de> Deserialize<'de> for Annotation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut unknown = UnknownFields::default();
        let mut a = Annotation::deserialize(KnownFields::by_name(
            deserializer,
            &mut unknown,
            annotation_key_use,
        ))?;
        let own_kind = kind_keys(&a.kind);
        let unknown_play = a.play == Some(PlaySetting::Unknown);
        unknown.retain(|key, _| match key.as_str() {
            Some("play") => unknown_play,
            Some(name) => !own_kind.contains(&name),
            None => true,
        });
        a.unknown = unknown;
        Ok(a)
    }
}

impl Serialize for Annotation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // An unknown key with the name of a key the annotation writes itself
        // is left out, so no key is written twice (the kind can change after
        // loading, and `play` can be set).
        let written_by_fields = |key: &yaml_serde::Value| match key.as_str() {
            Some("play") => self.play != Some(PlaySetting::Unknown),
            Some(name) => {
                name == KIND_TAG
                    || ANNOTATION_KEYS.contains(&name)
                    || kind_keys(&self.kind).contains(&name)
            }
            None => false,
        };
        if self.unknown.iter().any(|(key, _)| written_by_fields(key)) {
            let mut copy = self.clone();
            copy.unknown.retain(|key, _| !written_by_fields(key));
            Annotation::serialize(&copy, serializer)
        } else {
            Annotation::serialize(self, serializer)
        }
    }
}

/// The playback mode, and its main setting, that an annotation's own play
/// button uses. Saved as `play: {mode: heterodyne, freq_hz: 45000}`. Nothing
/// is added to the mode (no added pitch shift or time expansion, no PS
/// offset), and HET plays one carrier. HET's low-pass, the filters and gain
/// are the app's (`playback::apply_play_setting`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PlaySetting {
    /// 1:1.
    Direct,
    /// One carrier at `freq_hz`, which also holds for an annotation with a
    /// frequency range (playing a selection otherwise tunes to its centre).
    Heterodyne {
        freq_hz: f64,
    },
    /// Above 1 is slower, and below -1 is faster (`crate::factor`).
    TimeExpansion {
        factor: f64,
    },
    /// Signed as [`crate::dsp::pitch_shift::PitchFactor`]: positive lowers.
    PitchShift {
        factor: f64,
    },
    ZeroCrossing {
        factor: f64,
    },
    /// A mode saved by a later version of the app. Plays with the app's
    /// settings. The saved value is in [`Annotation::unknown`], which writes
    /// it back unchanged.
    #[serde(other)]
    Unknown,
}

fn play_setting_is_unset(play: &Option<PlaySetting>) -> bool {
    matches!(play, None | Some(PlaySetting::Unknown))
}

impl PlaySetting {
    /// The mode; None for [`PlaySetting::Unknown`].
    pub fn mode(self) -> Option<crate::state::PlaybackMode> {
        use crate::state::PlaybackMode as M;
        Some(match self {
            Self::Direct => M::Normal,
            Self::Heterodyne { .. } => M::Heterodyne,
            Self::TimeExpansion { .. } => M::TimeExpansion,
            Self::PitchShift { .. } => M::PitchShift,
            Self::ZeroCrossing { .. } => M::ZeroCrossing,
            Self::Unknown => return None,
        })
    }

    /// Short text for the play button and menu: "HET 45 kHz", "TE ×10",
    /// "PS ÷10", "ZC ÷8", "1:1".
    pub fn short_label(self) -> String {
        match self {
            Self::Direct => "1:1".to_string(),
            Self::Heterodyne { freq_hz } => {
                format!(
                    "HET {}",
                    crate::format_units::khz(freq_hz.round() as i64, 1)
                )
            }
            Self::TimeExpansion { factor } => {
                format!("TE \u{00D7}{}", crate::factor::text(factor))
            }
            // As the Division field shows it: ÷0.25 raises the pitch 4 times.
            Self::PitchShift { factor } => format!("PS \u{00F7}{}", crate::factor::text(factor)),
            Self::ZeroCrossing { factor } => format!("ZC \u{00F7}{}", fmt_factor(factor)),
            Self::Unknown => "?".to_string(),
        }
    }

    /// The stored factor of TE, PS and ZC (`crate::factor`), or None.
    pub fn factor(self) -> Option<f64> {
        match self {
            Self::TimeExpansion { factor }
            | Self::PitchShift { factor }
            | Self::ZeroCrossing { factor } => Some(factor),
            _ => None,
        }
    }

    /// The same mode with the stored factor `factor`. HET, 1:1 and unknown
    /// settings stay as they are.
    pub fn with_factor(self, factor: f64) -> Self {
        match self {
            Self::TimeExpansion { .. } => Self::TimeExpansion { factor },
            Self::PitchShift { .. } => Self::PitchShift { factor },
            Self::ZeroCrossing { .. } => Self::ZeroCrossing { factor },
            other => other,
        }
    }

    /// The frequency or factor the mode is set to, as typed in the menu:
    /// kHz for HET, the factor for the others. None for 1:1.
    pub fn value(self) -> Option<f64> {
        match self {
            Self::Heterodyne { freq_hz } => Some(freq_hz / 1000.0),
            // 0.5 for twice as fast, and for every frequency doubled.
            Self::TimeExpansion { factor } | Self::PitchShift { factor } => {
                Some(crate::factor::shown(factor))
            }
            Self::ZeroCrossing { factor } => Some(factor),
            Self::Direct | Self::Unknown => None,
        }
    }

    /// The same mode set to `value` (kHz for HET), or None when the value
    /// can't be used: HET above 0 Hz, ZC from 1 to 1000, and TE and PS from
    /// 0.001 to 1000 as their fields show them (0.25 is stored as -4: four
    /// times faster, or every frequency four times higher).
    pub fn with_value(self, value: f64) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        let factor_ok = (1.0..=1000.0).contains(&value);
        match self {
            Self::Heterodyne { .. } if value > 0.0 => Some(Self::Heterodyne {
                freq_hz: value * 1000.0,
            }),
            Self::TimeExpansion { .. } if (0.001..=1000.0).contains(&value) => {
                crate::factor::stored(value).map(|factor| Self::TimeExpansion { factor })
            }
            Self::PitchShift { .. } if (0.001..=1000.0).contains(&value) => {
                crate::factor::stored(value).map(|factor| Self::PitchShift { factor })
            }
            Self::ZeroCrossing { .. } if factor_ok => Some(Self::ZeroCrossing { factor: value }),
            _ => None,
        }
    }
}

/// A factor without a trailing ".0": "10", "2.5".
fn fmt_factor(f: f64) -> String {
    if (f - f.round()).abs() < 1e-6 {
        format!("{}", f.round() as i64)
    } else {
        format!("{:.1}", f)
    }
}

/// Human-readable kind name used as the prefix for auto-generated labels
/// ("Region 1", "Segment 2", etc.).
pub fn kind_name(kind: &AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Region(r) if r.freq_low.is_some() && r.freq_high.is_some() => "Region",
        AnnotationKind::Region(_) => "Segment",
        AnnotationKind::Marker(_) => "Marker",
        AnnotationKind::Group(_) => "Group",
        AnnotationKind::Measurement(_) => "Measurement",
    }
}

pub(crate) fn label_of(kind: &AnnotationKind) -> Option<&str> {
    match kind {
        AnnotationKind::Region(r) => r.label.as_deref(),
        AnnotationKind::Marker(m) => m.label.as_deref(),
        AnnotationKind::Group(g) => g.label.as_deref(),
        AnnotationKind::Measurement(m) => m.label.as_deref(),
    }
}

/// Generate a default label like "Region 4" by finding the highest existing
/// number among annotations whose label matches "{prefix} N" (for any kind —
/// so numbering is shared per prefix). Leaves gaps so deletions don't renumber
/// the remaining annotations. `exclude_id` skips a specific annotation (useful
/// when regenerating a label for an annotation already in the set).
pub fn generate_default_label(
    annotations: &[Annotation],
    kind: &AnnotationKind,
    exclude_id: Option<&str>,
) -> String {
    let prefix = kind_name(kind);
    let mut max_n: u32 = 0;
    for a in annotations {
        if exclude_id == Some(a.id.as_str()) {
            continue;
        }
        let Some(label) = label_of(&a.kind) else {
            continue;
        };
        let Some(rest) = label.strip_prefix(prefix) else {
            continue;
        };
        let rest = rest.trim_start();
        if let Ok(n) = rest.parse::<u32>() {
            if n > max_n {
                max_n = n;
            }
        }
    }
    format!("{} {}", prefix, max_n + 1)
}

/// Basic audio file metadata stored in the sidecar for reference.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct AudioFileMetadata {
    pub sample_rate: u32,
    pub total_samples: u64,
    pub channels: u32,
    pub duration_secs: f64,
    pub format: String,
    /// PCM bit depth. None for a file decoded from a lossy codec (MP3,
    /// Vorbis, AAC). Sidecars written before that change hold 16 for those.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub bits_per_sample: Option<u16>,
    /// Byte offset of audio data within the file (WAV: data chunk start).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub data_offset: Option<u64>,
    /// Byte length of audio data region.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub data_size: Option<u64>,
    /// Peak level (dBFS) of first 30s of unmodified audio.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub peak_db_30s: Option<f64>,
    /// Peak level (dBFS) of entire unmodified audio file.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub peak_db_full: Option<f64>,
    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(AudioFileMetadata);

impl AudioFileMetadata {
    /// The sidecar record of a loaded file's audio format and peak levels.
    pub fn from_audio(
        audio: &crate::types::AudioData,
        peak_db_30s: Option<f64>,
        peak_db_full: Option<f64>,
    ) -> Self {
        Self {
            sample_rate: audio.sample_rate,
            total_samples: audio.source.total_samples(),
            channels: audio.channels,
            duration_secs: audio.duration_secs,
            format: audio.metadata.format.as_str().to_string(),
            bits_per_sample: audio.metadata.pcm_bits(),
            data_offset: audio.metadata.data_offset,
            data_size: audio.metadata.data_size,
            peak_db_30s,
            peak_db_full,
            unknown: UnknownFields::default(),
        }
    }
}

/// The time expansion factors saved with a file's annotations, so the file
/// is read at the same sample rate when it is opened again.
///
/// The annotations of the set are in the seconds and Hz the file opens in:
/// corrected by `from_source` when there is one, or by the factor in the
/// file's own metadata (GUANO's TE field), and never by `set_by_user`
/// ([`crate::te_correction::to_file_units`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTimeExpansion {
    /// The factor the site the recording came from gives (Wikimedia Commons'
    /// P14424 statement). A copy of the recording opened from disk has no
    /// other record of it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub from_source: Option<f64>,
    /// The factor the user set, which takes the place of any other. 1 means
    /// the user set the file to be read at the rate in its header.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub set_by_user: Option<f64>,
}

/// A change the app made to the audio file itself, saved so it can be seen
/// and taken back: which field was set, the file's size and hashes before
/// and after, and the bytes that put the original file back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileEdit {
    /// What was changed. [`crate::guano_write::KIND_GUANO_TE`]: the TE field
    /// of the file's GUANO metadata.
    pub what: String,
    /// The time expansion factor written.
    pub factor: f64,
    /// When the file was changed (ISO 8601).
    pub made_at: String,
    /// The file before the change.
    pub original: oversample_ipc::file_edit::FileHashes,
    /// The file after the change.
    pub changed: oversample_ipc::file_edit::FileHashes,
    /// Applied to the changed file, gives the original file's bytes.
    pub undo: Vec<oversample_ipc::file_edit::SavedSplice>,
    /// The sample rate the original file opened at, which its saved
    /// annotations were in: the rate in its header, or that rate corrected
    /// by a factor in its own metadata. 0 in a record without it.
    #[serde(default)]
    pub opened_rate: u32,
    /// The key the original file's annotations were stored under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_before: Option<String>,
}

/// Current `.batm` sidecar on-disk format version. A file whose `version`
/// exceeds this was written by a newer app: still loaded best-effort (serde
/// fills defaults). Keys this version does not know are kept
/// ([`AnnotationSet::unknown`]), and saving it writes its own higher version.
pub const ANNOTATION_FORMAT_VERSION: u32 = 4;

/// The version of a file with no scenes. Scenes came with version 4, and a
/// file that has none is written as before, so older versions of the app read
/// it without a warning.
pub const VERSION_WITHOUT_SCENES: u32 = 3;

/// Writes a set's format version: the version it was read with, or
/// [`VERSION_WITHOUT_SCENES`] when that is higher.
fn write_set_version<S: Serializer>(version: &u32, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32((*version).max(VERSION_WITHOUT_SCENES))
}

/// Per-file annotation collection — serialized to .batm sidecar files (YAML).
/// Field order matters: serde serializes in declaration order, and we want
/// noise_profile (with its large bin_magnitudes) at the end for readability.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct AnnotationSet {
    /// Sidecar format version. See [`ANNOTATION_FORMAT_VERSION`].
    #[serde(serialize_with = "write_set_version")]
    pub version: u32,
    /// Unique ID for this sidecar file (UUID v4).
    #[serde(default = "generate_uuid")]
    pub id: String,
    /// App version that last wrote this file.
    #[serde(default)]
    pub app_version: String,
    /// When this sidecar was created.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub created_at: Option<String>,
    /// When this sidecar was last modified.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub modified_at: Option<String>,

    pub file_identity: FileIdentity,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub audio_metadata: Option<AudioFileMetadata>,

    #[serde(default)]
    pub annotations: Vec<Annotation>,

    /// "Lowest bat frequency" for this file only, in Hz. None: use the app
    /// setting (`AppState::lowest_bat_hz`).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub lowest_bat_hz: Option<f32>,

    /// The time expansion factors the file is read with, other than one in
    /// the audio file's own metadata.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub time_expansion: Option<SavedTimeExpansion>,

    /// Changes the app made to the audio file, oldest first
    /// ([`crate::guano_write`]).
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub file_edits: Vec<FileEdit>,

    /// The site the recording was loaded from, when it was (Xeno-canto,
    /// Wikimedia Commons, ...). Written when the set is saved for any other
    /// reason; loading a site recording does not by itself create a file.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source: Option<crate::source_site::RecordingSource>,

    /// A record of each set of annotations kept from a program's results:
    /// what made it, when, from which channels and with which settings
    /// ([`crate::kept`]).
    #[serde(skip_serializing_if = "crate::kept::KeptRecords::is_empty", default)]
    pub generated: crate::kept::KeptRecords,

    /// Named display and listening settings ([`crate::scenes`]). A change goes
    /// through [`AnnotationSet::set_scenes_version`] afterwards.
    #[serde(skip_serializing_if = "crate::scenes::Scenes::is_empty", default)]
    pub scenes: crate::scenes::Scenes,
    /// The id of the scene to open the file with.
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        deserialize_with = "crate::scenes::read_open_with"
    )]
    pub open_with: Option<String>,

    /// Keys this version of the app does not know (sections added by a
    /// later version), written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,

    /// Noise reduction profile (notch bands + spectral floor). Kept near the end
    /// because noise_floor.bin_magnitudes can be very long.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub noise_profile: Option<crate::dsp::notch::NoiseProfile>,
}

keep_unknown_fields!(AnnotationSet);

impl AnnotationSet {
    /// Warn (don't fail) if this sidecar was written by a newer app whose format
    /// version exceeds what we support: keys this version knows may be
    /// misread. Keys it does not know are kept.
    pub fn warn_if_future_version(&self) {
        if self.version > ANNOTATION_FORMAT_VERSION {
            log::warn!(
                "Annotation sidecar {} is format version {} but this app supports {}; \
                 loading best-effort.",
                self.id,
                self.version,
                ANNOTATION_FORMAT_VERSION
            );
        }
    }

    /// Version 4 for a set with scenes, and 3 again when the last one is gone.
    /// A higher version, from a newer app, stays.
    pub fn set_scenes_version(&mut self) {
        if self.version > ANNOTATION_FORMAT_VERSION {
            return;
        }
        self.version = if self.scenes.is_empty() && self.open_with.is_none() {
            VERSION_WITHOUT_SCENES
        } else {
            ANNOTATION_FORMAT_VERSION
        };
    }

    /// Create a new empty AnnotationSet for a file.
    pub fn new(file_identity: FileIdentity) -> Self {
        Self {
            version: VERSION_WITHOUT_SCENES,
            id: generate_uuid(),
            app_version: crate::version::APP_VERSION.to_string(),
            created_at: Some(now_iso8601()),
            modified_at: Some(now_iso8601()),
            file_identity,
            audio_metadata: None,
            annotations: Vec::new(),
            lowest_bat_hz: None,
            time_expansion: None,
            file_edits: Vec::new(),
            source: None,
            generated: Default::default(),
            scenes: Default::default(),
            open_with: None,
            unknown: UnknownFields::default(),
            noise_profile: None,
        }
    }

    /// Create a new AnnotationSet with audio metadata populated from a LoadedFile.
    pub fn new_with_metadata(
        file_identity: FileIdentity,
        audio: &crate::types::AudioData,
        peak_db_30s: Option<f64>,
        peak_db_full: Option<f64>,
    ) -> Self {
        let mut set = Self::new(file_identity);
        set.audio_metadata = Some(AudioFileMetadata::from_audio(
            audio,
            peak_db_30s,
            peak_db_full,
        ));
        set
    }

    /// Touch the modified_at timestamp and app_version.
    pub fn touch(&mut self) {
        self.modified_at = Some(now_iso8601());
        self.app_version = crate::version::APP_VERSION.to_string();
    }
}

/// In-memory annotation store, keyed by each `LoadedFile`'s stable `id`
/// (a process-unique, never-reused u64 — NOT the file's list position).
/// Keying by id means annotations always track their own file across list
/// reordering, insertion, and removal, instead of silently shifting onto a
/// neighbouring file when the list changes (the old parallel-Vec design did
/// the latter, which let annotations leak between recordings).
#[derive(Clone, Debug, Default)]
pub struct AnnotationStore {
    pub sets: std::collections::HashMap<u64, AnnotationSet>,
}

impl AnnotationStore {
    /// The annotation set for file `id`, if any.
    pub fn get(&self, id: u64) -> Option<&AnnotationSet> {
        self.sets.get(&id)
    }

    /// Mutable annotation set for file `id`, if any.
    pub fn get_mut(&mut self, id: u64) -> Option<&mut AnnotationSet> {
        self.sets.get_mut(&id)
    }

    /// Whether file `id` has an annotation set.
    pub fn contains(&self, id: u64) -> bool {
        self.sets.contains_key(&id)
    }

    /// Insert/replace the annotation set for file `id`.
    pub fn insert(&mut self, id: u64, set: AnnotationSet) {
        self.sets.insert(id, set);
    }

    /// Remove (and return) the annotation set for file `id`.
    pub fn remove(&mut self, id: u64) -> Option<AnnotationSet> {
        self.sets.remove(&id)
    }

    /// Get the set for file `id`, inserting one built by `f` if absent.
    pub fn entry_or_insert_with(
        &mut self,
        id: u64,
        f: impl FnOnce() -> AnnotationSet,
    ) -> &mut AnnotationSet {
        self.sets.entry(id).or_insert_with(f)
    }
}

/// Generate a UUID v4 string using js_sys::Math::random().
pub fn generate_uuid() -> String {
    let random_bytes: Vec<u8> = (0..16)
        .map(|_| (js_sys::Math::random() * 256.0) as u8)
        .collect();

    // Set version (4) and variant (10xx) bits
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&random_bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // variant 10xx

    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5],
        bytes[6], bytes[7],
        bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

/// Get the current time as an ISO 8601 string using js_sys::Date.
pub fn now_iso8601() -> String {
    let date = js_sys::Date::new_0();
    date.to_iso_string().as_string().unwrap_or_default()
}

/// A node in the annotation tree (used for rendering).
#[derive(Clone, Debug)]
pub struct AnnotationNode {
    pub annotation: Annotation,
    pub children: Vec<AnnotationNode>,
    pub depth: usize,
}

/// Build a tree from a flat annotation list using parent_id references.
/// Annotations with unknown parent_ids are placed at root.
pub fn build_annotation_tree(annotations: &[Annotation]) -> Vec<AnnotationNode> {
    use std::collections::HashMap;

    // Index annotations by id
    let id_set: std::collections::HashSet<&str> =
        annotations.iter().map(|a| a.id.as_str()).collect();

    // Collect children per parent_id (None = root)
    let mut children_map: HashMap<Option<&str>, Vec<&Annotation>> = HashMap::new();
    for a in annotations {
        // If parent_id references a non-existent id, treat as root
        let parent = match &a.parent_id {
            Some(pid) if id_set.contains(pid.as_str()) => Some(pid.as_str()),
            _ => None,
        };
        children_map.entry(parent).or_default().push(a);
    }

    // Sort each group by sort_order then by created_at
    for list in children_map.values_mut() {
        list.sort_erased_by(|a, b| {
            let oa = a.sort_order.unwrap_or(f64::MAX);
            let ob = b.sort_order.unwrap_or(f64::MAX);
            oa.partial_cmp(&ob)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.created_at.cmp(&b.created_at))
        });
    }

    fn build_children(
        parent_key: Option<&str>,
        children_map: &HashMap<Option<&str>, Vec<&Annotation>>,
        depth: usize,
    ) -> Vec<AnnotationNode> {
        let Some(children) = children_map.get(&parent_key) else {
            return Vec::new();
        };
        children
            .iter()
            .map(|a| {
                let kids = build_children(Some(a.id.as_str()), children_map, depth + 1);
                AnnotationNode {
                    annotation: (*a).clone(),
                    children: kids,
                    depth,
                }
            })
            .collect()
    }

    build_children(None, &children_map, 0)
}

/// Flatten a tree back into a depth-first ordered list (for display).
pub fn flatten_tree(nodes: &[AnnotationNode]) -> Vec<(AnnotationId, usize)> {
    let mut out = Vec::new();
    for node in nodes {
        out.push((node.annotation.id.clone(), node.depth));
        out.extend(flatten_tree(&node.children));
    }
    out
}

/// Collect all descendant ids of an annotation (for recursive deletion / grouping).
pub fn collect_descendants(
    annotations: &[Annotation],
    parent_id: &AnnotationId,
) -> Vec<AnnotationId> {
    let mut result = Vec::new();
    for a in annotations {
        if a.parent_id.as_ref() == Some(parent_id) {
            result.push(a.id.clone());
            result.extend(collect_descendants(annotations, &a.id));
        }
    }
    result
}

/// Assign consecutive sort_order values to annotations at a given parent level.
pub fn renumber_children(annotations: &mut [Annotation], parent_id: Option<&AnnotationId>) {
    let mut indices: Vec<usize> = annotations
        .iter()
        .enumerate()
        .filter(|(_, a)| a.parent_id.as_ref() == parent_id)
        .map(|(i, _)| i)
        .collect();
    // Sort by existing sort_order then created_at
    indices.sort_erased_by(|&i, &j| {
        let a = &annotations[i];
        let b = &annotations[j];
        let oa = a.sort_order.unwrap_or(f64::MAX);
        let ob = b.sort_order.unwrap_or(f64::MAX);
        oa.partial_cmp(&ob)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    for (rank, &idx) in indices.iter().enumerate() {
        annotations[idx].sort_order = Some(rank as f64);
    }
}

#[cfg(test)]
mod play_setting_tests {
    use super::*;

    const REGION: &str = "id: a1\ntype: Region\ntime_start: 1.0\ntime_end: 1.5\n\
        created_at: x\nmodified_at: x\n";

    #[test]
    fn an_annotation_without_a_play_setting_is_saved_as_before() {
        let a: Annotation = yaml_serde::from_str(REGION).unwrap();
        assert_eq!(a.play, None);
        assert!(!yaml_serde::to_string(&a).unwrap().contains("play"));
    }

    #[test]
    fn a_play_setting_survives_saving_and_loading() {
        let mut a: Annotation = yaml_serde::from_str(REGION).unwrap();
        for play in [
            PlaySetting::Direct,
            PlaySetting::Heterodyne { freq_hz: 45_000.0 },
            PlaySetting::TimeExpansion { factor: 10.0 },
            PlaySetting::PitchShift { factor: -4.0 },
            PlaySetting::ZeroCrossing { factor: 8.0 },
        ] {
            a.play = Some(play);
            let yaml = yaml_serde::to_string(&a).unwrap();
            let back: Annotation = yaml_serde::from_str(&yaml).unwrap();
            assert_eq!(back.play, Some(play), "{yaml}");
            let json = serde_json::to_string(&a).unwrap();
            let back: Annotation = serde_json::from_str(&json).unwrap();
            assert_eq!(back.play, Some(play), "{json}");
        }
    }

    #[test]
    fn a_mode_from_a_later_version_is_written_back_unchanged() {
        let text = format!("{REGION}play:\n  mode: spectral_warp\n  amount: 3\n");
        let a: Annotation = yaml_serde::from_str(&text).unwrap();
        assert_eq!(a.play, Some(PlaySetting::Unknown));
        // It plays with the app's settings.
        assert_eq!(a.play.and_then(PlaySetting::mode), None);
        assert_eq!(yaml_serde::to_string(&a).unwrap(), text);
        let json = serde_json::to_string(&a).unwrap();
        assert!(
            json.contains(r#""play":{"mode":"spectral_warp","amount":3}"#),
            "{json}"
        );
        let back: Annotation = serde_json::from_str(&json).unwrap();
        assert_eq!(yaml_serde::to_string(&back).unwrap(), text);

        // A mode set in this version replaces it; so does clearing it.
        let mut set = a.clone();
        set.play = Some(PlaySetting::Heterodyne { freq_hz: 45_000.0 });
        let yaml = yaml_serde::to_string(&set).unwrap();
        assert_eq!(yaml.matches("play:").count(), 1, "{yaml}");
        assert!(yaml.contains("mode: heterodyne") && !yaml.contains("spectral_warp"));
        let mut cleared = a;
        cleared.play = None;
        assert!(!yaml_serde::to_string(&cleared).unwrap().contains("play"));
    }

    #[test]
    fn labels_and_values() {
        let het = PlaySetting::Heterodyne { freq_hz: 45_000.0 };
        assert_eq!(het.short_label(), "HET 45\u{a0}kHz");
        assert_eq!(het.value(), Some(45.0));
        assert_eq!(
            het.with_value(41.5),
            Some(PlaySetting::Heterodyne { freq_hz: 41_500.0 })
        );
        assert_eq!(het.with_value(0.0), None);
        let te = PlaySetting::TimeExpansion { factor: 10.0 };
        assert_eq!(te.short_label(), "TE \u{d7}10");
        assert_eq!(te.with_value(0.0), None);
        // 0.5 is twice as fast.
        let fast = te.with_value(0.5).unwrap();
        assert_eq!(fast, PlaySetting::TimeExpansion { factor: -2.0 });
        assert_eq!(
            (fast.value(), fast.short_label()),
            (Some(0.5), "TE \u{d7}0.5".into())
        );
        assert_eq!(
            PlaySetting::PitchShift { factor: 2.5 }.short_label(),
            "PS \u{f7}2.5"
        );
        let raised = PlaySetting::PitchShift { factor: 2.0 }.with_value(0.25).unwrap();
        assert_eq!(raised, PlaySetting::PitchShift { factor: -4.0 });
        assert_eq!(
            (raised.value(), raised.short_label()),
            (Some(0.25), "PS \u{f7}0.25".into())
        );
        assert_eq!(
            PlaySetting::ZeroCrossing { factor: 8.0 }.short_label(),
            "ZC \u{f7}8"
        );
    }
}

#[cfg(test)]
mod unknown_key_tests {
    use super::*;

    /// One annotation of each kind, with every field set.
    const KINDS: [&str; 4] = [
        "type: Region\ntime_start: 1.0\ntime_end: 1.5\nfreq_low: 20000.0\nfreq_high: 40000.0\n\
         label: R\ncolor: '#ff0000'\nlocked: true\n",
        "type: Marker\ntime: 2.0\nlabel: M\ncolor: '#00ff00'\n",
        "type: Measurement\nstart_time: 1.0\nstart_freq: 40000.0\nend_time: 1.1\n\
         end_freq: 20000.0\nlabel: Sweep\n",
        "type: Group\nlabel: G\ncolor: '#0000ff'\ncollapsed: true\n",
    ];

    const OWN: &str = "created_at: x\nmodified_at: y\nnotes: n\nparent_id: p\nsort_order: 1.0\n\
        tags:\n- call\nlabel_default: true\nplay:\n  mode: direct\n";

    const UNKNOWN: &str = "future_scalar: 3\nfuture_list:\n- 1\n- two\n- null\n\
        future_map:\n  nested:\n    deeper:\n    - 1\n    - 2.5\n    flag: true\n  empty: {}\n";

    fn top_level_keys(yaml: &str) -> Vec<&str> {
        yaml.lines()
            .filter(|l| !l.starts_with(' ') && !l.starts_with('-'))
            .filter_map(|l| l.split(':').next())
            .collect()
    }

    fn assert_each_key_once(yaml: &str) {
        let keys = top_level_keys(yaml);
        for k in &keys {
            assert_eq!(
                keys.iter().filter(|x| x == &k).count(),
                1,
                "{k} twice in\n{yaml}"
            );
        }
    }

    #[test]
    fn unknown_keys_of_each_kind_survive_saving_and_loading() {
        for kind in KINDS {
            let text = format!("id: a1\n{kind}{OWN}{UNKNOWN}");
            let a: Annotation = yaml_serde::from_str(&text).unwrap();
            assert_eq!(a.unknown.len(), 3, "{text}");
            let yaml = yaml_serde::to_string(&a).unwrap();
            assert_eq!(yaml, text);
            assert_each_key_once(&yaml);
            // JSON (the merge's hashes, and tests) keeps them too.
            let json = serde_json::to_string(&a).unwrap();
            let back: Annotation = serde_json::from_str(&json).unwrap();
            assert_eq!(back.unknown, a.unknown);
            assert_eq!(yaml_serde::to_string(&back).unwrap(), text);
        }
    }

    /// Every key a fully set annotation writes is one this version reads:
    /// none ends up in `unknown`. Fails when a field is added to
    /// `Annotation` without adding it to `ANNOTATION_KEYS`.
    #[test]
    fn every_key_this_version_writes_is_a_known_key() {
        for kind in KINDS {
            let text = format!("id: a1\n{kind}{OWN}");
            let a: Annotation = yaml_serde::from_str(&text).unwrap();
            assert!(a.unknown.is_empty(), "{:?}", a.unknown);
            let yaml = yaml_serde::to_string(&a).unwrap();
            assert_eq!(yaml, text);
            let own_kind = kind_keys(&a.kind);
            for key in top_level_keys(&yaml) {
                assert!(
                    key == KIND_TAG || ANNOTATION_KEYS.contains(&key) || own_kind.contains(&key),
                    "{key}"
                );
            }
        }
        // And every name in the list is one the struct writes.
        let a: Annotation = yaml_serde::from_str(&format!("id: a1\n{}{OWN}", KINDS[0])).unwrap();
        let json = serde_json::to_value(&a).unwrap();
        for key in ANNOTATION_KEYS {
            assert!(json.get(key).is_some(), "{key}");
        }
    }

    #[test]
    fn a_key_of_another_kind_is_kept_and_never_written_twice() {
        let text = "id: a1\ntype: Marker\ntime: 2.0\ncreated_at: x\nmodified_at: x\n\
            freq_low: 5000.0\n";
        let a: Annotation = yaml_serde::from_str(text).unwrap();
        assert_eq!(a.unknown.len(), 1);
        assert_eq!(yaml_serde::to_string(&a).unwrap(), text);
        // The annotation becomes a region with its own low frequency: that
        // one is written, the kept one is not.
        let mut b = a.clone();
        b.kind = AnnotationKind::Region(Region {
            time_start: 1.0,
            time_end: 2.0,
            freq_low: Some(30_000.0),
            freq_high: Some(40_000.0),
            label: None,
            color: None,
            locked: None,
        });
        let yaml = yaml_serde::to_string(&b).unwrap();
        assert_each_key_once(&yaml);
        assert!(yaml.contains("freq_low: 30000.0"), "{yaml}");
        // A null in a key of its own kind is not kept: a colour set later is
        // written once.
        let text = "id: a1\ntype: Region\ntime_start: 1.0\ntime_end: 2.0\ncolor: null\n\
            created_at: x\nmodified_at: x\n";
        let mut c: Annotation = yaml_serde::from_str(text).unwrap();
        assert!(c.unknown.is_empty());
        if let AnnotationKind::Region(r) = &mut c.kind {
            r.color = Some("#123456".into());
        }
        assert_each_key_once(&yaml_serde::to_string(&c).unwrap());
    }

    /// Values this version reads as text still load when written without
    /// quotes, as before; an unknown value with a YAML tag, which failed to
    /// load before, is kept.
    #[test]
    fn values_that_loaded_before_still_load() {
        let text = "id: 12\ntype: Region\ntime_start: 1\ntime_end: 2\ncreated_at: x\n\
            modified_at: x\nnotes: 2024\ntags:\n- 5\n";
        let a: Annotation = yaml_serde::from_str(text).unwrap();
        assert_eq!(a.id.as_str(), "12");
        assert_eq!(a.notes.as_deref(), Some("2024"));
        assert_eq!(a.tags, vec!["5".to_string()]);
        let text = "id: a1\ntype: Group\ncreated_at: x\nmodified_at: x\nfuture: !Thing\n  a: 1\n";
        let a: Annotation = yaml_serde::from_str(text).unwrap();
        assert_eq!(yaml_serde::to_string(&a).unwrap(), text);
    }
}

#[cfg(test)]
mod tests {

    fn identity_with_spot(name: &str, size: u64, spot: Option<&str>) -> FileIdentity {
        let mut id = crate::file_identity::identity_layer1(name, size);
        id.spot_hash_b3 = spot.map(str::to_string);
        id
    }

    #[test]
    fn is_same_file_when_both_spot_hashes_match() {
        let a = identity_with_spot("a.wav", 1000, Some("abc"));
        let b = identity_with_spot("renamed.wav", 2000, Some("abc"));
        assert!(a.is_same_file(&b));
    }

    #[test]
    fn is_not_same_file_when_spot_hashes_differ_even_with_same_name_and_size() {
        let a = identity_with_spot("a.wav", 1000, Some("abc"));
        let b = identity_with_spot("a.wav", 1000, Some("def"));
        assert!(!a.is_same_file(&b));
    }

    #[test]
    fn is_same_file_by_name_and_size_when_one_has_no_spot_hash() {
        let a = identity_with_spot("a.wav", 1000, Some("abc"));
        let b = identity_with_spot("a.wav", 1000, None);
        assert!(a.is_same_file(&b));
        assert!(b.is_same_file(&a));
    }

    #[test]
    fn is_not_same_file_when_name_matches_but_size_differs() {
        let a = identity_with_spot("a.wav", 1000, None);
        let b = identity_with_spot("a.wav", 1001, None);
        assert!(!a.is_same_file(&b));
    }

    #[test]
    fn lowest_bat_hz_is_optional_in_batm_files() {
        // Built by hand: AnnotationSet::new reads the browser clock.
        let set = AnnotationSet {
            version: VERSION_WITHOUT_SCENES,
            id: "test".to_string(),
            app_version: String::new(),
            created_at: None,
            modified_at: None,
            file_identity: crate::file_identity::identity_layer1("a.wav", 1000),
            audio_metadata: None,
            annotations: Vec::new(),
            lowest_bat_hz: None,
            time_expansion: None,
            file_edits: Vec::new(),
            source: None,
            generated: Default::default(),
            scenes: Default::default(),
            open_with: None,
            unknown: UnknownFields::default(),
            noise_profile: None,
        };
        let yaml = yaml_serde::to_string(&set).unwrap();
        assert!(!yaml.contains("lowest_bat_hz"), "written only when set");
        let back: AnnotationSet = yaml_serde::from_str(&yaml).unwrap();
        assert_eq!(back.lowest_bat_hz, None);

        // A change to the audio file reads back as it was written. Hex that
        // is all digits, or looks like a number, must stay text: undo needs
        // the exact bytes.
        use oversample_ipc::file_edit::{FileHashes, SavedSplice};
        let edit = FileEdit {
            what: "guano_te".to_string(),
            factor: 2.5,
            made_at: "2026-11-22T05:00:00.000Z".to_string(),
            original: FileHashes {
                file_size: 966,
                sha256: Some("0123456789".repeat(6) + "0123"),
                blake3: None,
            },
            changed: FileHashes {
                file_size: 1000,
                sha256: Some("1e5".to_string()),
                blake3: Some("00".to_string()),
            },
            undo: vec![
                SavedSplice {
                    offset: 4,
                    old: "e0030000".to_string(),
                    new: "24000000".to_string(),
                },
                SavedSplice {
                    offset: 966,
                    old: "00".to_string(),
                    new: String::new(),
                },
                SavedSplice {
                    offset: 970,
                    old: "1e5".to_string(),
                    new: "0x10".to_string(),
                },
            ],
            opened_rate: 38_400,
            key_before: Some("b3_0123.batm".to_string()),
        };
        let with_edit = AnnotationSet {
            file_edits: vec![edit.clone()],
            ..set.clone()
        };
        let yaml = yaml_serde::to_string(&with_edit).unwrap();
        let back: AnnotationSet = yaml_serde::from_str(&yaml).unwrap();
        assert_eq!(back.file_edits, vec![edit], "{yaml}");
        assert!(!yaml_serde::to_string(&set).unwrap().contains("file_edits"));

        // The time expansion factors are written only when there are some.
        assert!(!yaml.contains("time_expansion"));
        let with_factor = AnnotationSet {
            time_expansion: Some(SavedTimeExpansion {
                from_source: Some(20.0),
                set_by_user: None,
            }),
            ..set.clone()
        };
        let yaml = yaml_serde::to_string(&with_factor).unwrap();
        assert!(yaml.contains("from_source: 20"), "{yaml}");
        assert!(!yaml.contains("set_by_user"), "{yaml}");
        let back: AnnotationSet = yaml_serde::from_str(&yaml).unwrap();
        assert_eq!(back.time_expansion, with_factor.time_expansion);

        let own = AnnotationSet {
            lowest_bat_hz: Some(11_000.0),
            ..set
        };
        let yaml = yaml_serde::to_string(&own).unwrap();
        let back: AnnotationSet = yaml_serde::from_str(&yaml).unwrap();
        assert_eq!(back.lowest_bat_hz, Some(11_000.0));
    }
    use super::*;

    #[test]
    fn the_source_block_round_trips_and_old_files_load_without_it() {
        use crate::source_site::{RecordingSource, SiteMetadata, SourceSite};
        let old = "version: 3\nid: old\nfile_identity:\n  filename: bat.wav\n  file_size: 1000\nannotations: []\n";
        let set: AnnotationSet = yaml_serde::from_str(old).unwrap();
        assert_eq!(set.source, None);
        assert!(!yaml_serde::to_string(&set).unwrap().contains("source"));

        let meta = SiteMetadata::new(
            SourceSite::XenoCanto,
            vec![
                ("Species".into(), "Lesser horseshoe bat".into()),
                ("Recordist".into(), "Ann Bee".into()),
                (
                    "License".into(),
                    "//creativecommons.org/licenses/by-nc-sa/4.0/".into(),
                ),
                (
                    "Attribution".into(),
                    "Ann Bee, XC928094. Accessible at www.xeno-canto.org/928094".into(),
                ),
                ("URL".into(), "https://xeno-canto.org/928094".into()),
            ],
        );
        let mut with = set.clone();
        with.source = Some(RecordingSource::from_site(
            &meta,
            "2026-11-18T10:00:00.000Z".into(),
        ));
        let yaml = yaml_serde::to_string(&with).unwrap();
        assert!(yaml.contains("site: xc"), "{yaml}");
        assert!(
            yaml.contains("id: '928094'") || yaml.contains("id: \"928094\""),
            "{yaml}"
        );
        assert!(yaml.contains("- Species: Lesser horseshoe bat"), "{yaml}");
        let back: AnnotationSet = yaml_serde::from_str(&yaml).unwrap();
        let source = back.source.unwrap();
        assert_eq!(source.recordist.as_deref(), Some("Ann Bee"));
        assert_eq!(source.to_site_metadata(), meta);

        // Wikipedia has no search key but comes back as Wikipedia.
        let wiki = SiteMetadata::new(SourceSite::Wikipedia, vec![("Author".into(), "Cy".into())]);
        let saved = RecordingSource::from_site(&wiki, String::new());
        assert_eq!(saved.to_site_metadata(), wiki);
    }

    #[test]
    fn the_saved_source_keeps_its_fetch_time_until_the_site_data_changes() {
        use crate::source_site::{RecordingSource, SiteMetadata, SourceSite};
        let meta =
            |q: &str| SiteMetadata::new(SourceSite::XenoCanto, vec![("Quality".into(), q.into())]);
        let saved = RecordingSource::from_site(&meta("A"), "T1".into());
        let now = || "T2".to_string();
        assert_eq!(RecordingSource::to_save(None, None, now), None);
        assert_eq!(
            RecordingSource::to_save(Some(&saved), None, now),
            Some(saved.clone())
        );
        assert_eq!(
            RecordingSource::to_save(Some(&saved), Some(&meta("A")), now),
            Some(saved.clone())
        );
        let fresh = RecordingSource::to_save(Some(&saved), Some(&meta("B")), now).unwrap();
        assert_eq!(fresh.fetched_at, "T2");
        assert_eq!(
            RecordingSource::to_save(None, Some(&meta("A")), now)
                .unwrap()
                .fetched_at,
            "T2"
        );
    }

    /// `AnnotationId` must serialize as a BARE string (serde `transparent`), so
    /// `.batm` sidecars written before the newtype existed still load unchanged.
    #[test]
    fn annotation_id_is_serde_transparent() {
        let id = AnnotationId::from("11111111-2222-4333-8444-555555555555");
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, "\"11111111-2222-4333-8444-555555555555\"");

        // A pre-newtype bare string deserializes straight into the newtype.
        let back: AnnotationId = serde_json::from_str("\"abc-123\"").unwrap();
        assert_eq!(back, AnnotationId::from("abc-123"));
        assert_eq!(back.as_str(), "abc-123");
    }

    /// The forms ids actually persist in (`Option` for parent_id, `Vec` for
    /// selection) also stay bare strings / arrays of bare strings.
    #[test]
    fn optional_and_listed_ids_stay_bare() {
        let parent: Option<AnnotationId> = Some(AnnotationId::from("p1"));
        assert_eq!(serde_json::to_string(&parent).unwrap(), "\"p1\"");
        assert_eq!(
            serde_json::to_string(&Option::<AnnotationId>::None).unwrap(),
            "null"
        );

        let ids = vec![AnnotationId::from("a"), AnnotationId::from("b")];
        assert_eq!(serde_json::to_string(&ids).unwrap(), "[\"a\",\"b\"]");
        let back: Vec<AnnotationId> = serde_json::from_str("[\"a\",\"b\"]").unwrap();
        assert_eq!(back, ids);
    }

    fn audio_with(
        format: crate::types::AudioFormat,
        bits_per_sample: u16,
    ) -> crate::types::AudioData {
        use std::sync::Arc;
        let samples = Arc::new(vec![0.0f32; 48]);
        crate::types::AudioData {
            samples: samples.clone(),
            source: Arc::new(oversample_core::audio::source::InMemorySource {
                samples,
                raw_samples: None,
                sample_rate: 48_000,
                channels: 1,
            }),
            sample_rate: 48_000,
            channels: 1,
            duration_secs: 0.001,
            metadata: crate::types::FileMetadata {
                format,
                bits_per_sample,
                ..Default::default()
            },
        }
    }

    /// A lossy file's sidecar leaves out the bit depth; a PCM file's keeps it.
    #[test]
    fn sidecar_bit_depth_is_omitted_for_lossy_files() {
        use crate::types::AudioFormat;
        let mp3 = AudioFileMetadata::from_audio(&audio_with(AudioFormat::Mp3, 0), None, None);
        assert_eq!(mp3.bits_per_sample, None);
        let json = serde_json::to_value(&mp3).unwrap();
        assert!(json.get("bits_per_sample").is_none(), "{json}");

        let wav = AudioFileMetadata::from_audio(&audio_with(AudioFormat::Wav, 24), None, None);
        let json = serde_json::to_value(&wav).unwrap();
        assert_eq!(json["bits_per_sample"], 24);
    }

    /// The sidecar stores the format as the same text the app has always
    /// written, and reads it back unchanged.
    #[test]
    fn sidecar_format_text_round_trips() {
        use crate::types::AudioFormat;
        let expected = [
            (AudioFormat::Unknown, ""),
            (AudioFormat::Wav, "WAV"),
            (AudioFormat::W4v, "W4V"),
            (AudioFormat::Flac, "FLAC"),
            (AudioFormat::Ogg, "OGG"),
            (AudioFormat::Mp3, "MP3"),
            (AudioFormat::M4a, "M4A"),
            (AudioFormat::Zc, "ZC"),
            (AudioFormat::Rec, "REC"),
            (AudioFormat::Mic, "MIC"),
        ];
        assert_eq!(expected.len(), AudioFormat::ALL.len());
        for (format, text) in expected {
            let meta = AudioFileMetadata::from_audio(&audio_with(format, 16), None, None);
            let json = serde_json::to_string(&meta).unwrap();
            let value: serde_json::Value = serde_json::from_str(&json).unwrap();
            assert_eq!(value["format"], text, "{format:?}");
            let back: AudioFileMetadata = serde_json::from_str(&json).unwrap();
            assert_eq!(back.format, text, "{format:?}");
        }
    }
}
