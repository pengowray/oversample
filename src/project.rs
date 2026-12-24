use crate::annotations::{generate_uuid, now_iso8601, Annotation, AudioFileMetadata, FileIdentity};
use crate::dsp::notch::NoiseProfile;
use crate::unknown_fields::{keep_unknown_fields, UnknownFields};
use serde::{Deserialize, Serialize, Serializer};

/// Current `.batproj` on-disk format version. Bump when the schema changes in a
/// way older apps can't safely read. A file whose `version` exceeds this was
/// written by a newer app: we still load best-effort (serde fills defaults) but
/// warn, since keys this version knows may be misinterpreted. Keys it does
/// not know are kept (`unknown` in `BatProject` and the structs in it), and
/// saving it writes its own higher version.
pub const PROJECT_FORMAT_VERSION: u32 = 1;

/// Writes a project's format version: the version it was read with, or
/// [`PROJECT_FORMAT_VERSION`] when that is higher.
fn write_project_version<S: Serializer>(version: &u32, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32((*version).max(PROJECT_FORMAT_VERSION))
}

/// An Oversample project file (.batproj) — groups multiple audio files with their
/// annotations, sequence/multitrack definitions, and shared settings.
///
/// Serialized as YAML. Stored in OPFS on web, filesystem on Tauri.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct BatProject {
    /// Format version. See [`PROJECT_FORMAT_VERSION`].
    #[serde(serialize_with = "write_project_version")]
    pub version: u32,
    /// Unique project ID (UUID v4).
    pub id: String,
    /// App version that last wrote this file.
    #[serde(default)]
    pub app_version: String,
    /// When this project was created.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub created_at: Option<String>,
    /// When this project was last modified.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub modified_at: Option<String>,
    /// User-assigned project name.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
    /// Notes/description for the whole project.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub notes: Option<String>,

    /// Ordered list of audio files in this project.
    #[serde(default)]
    pub files: Vec<ProjectFile>,

    /// Explicitly defined sequence groupings (auto-detected ones are also stored
    /// here once confirmed, so they survive file renames).
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub sequences: Vec<SequenceDefinition>,

    /// Explicitly defined multitrack groupings.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub multitrack_groups: Vec<MultitrackGroup>,

    /// Timeline definitions (multi-file stitched views).
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub timelines: Vec<TimelineDefinition>,

    /// Shared project-level settings (playback, export, display — expanded later).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub config: Option<ProjectConfig>,

    /// Log of .batm sidecar files that were merged into this project.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub merge_history: Vec<MergeRecord>,

    /// Keys this version of the app does not know (sections added by a
    /// later version), written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(BatProject);

/// A single audio file within a project.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct ProjectFile {
    /// Multi-layer file identity for matching.
    pub identity: FileIdentity,

    /// Audio metadata snapshot.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub audio_metadata: Option<AudioFileMetadata>,

    /// Annotations for this file.
    #[serde(default)]
    pub annotations: Vec<Annotation>,

    /// Noise reduction profile.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub noise_profile: Option<NoiseProfile>,

    /// "Lowest bat frequency" for this file only, in Hz (from its .batm).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub lowest_bat_hz: Option<f32>,

    /// The time expansion factors the file is read with (from its .batm).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub time_expansion: Option<crate::annotations::SavedTimeExpansion>,

    /// Date/time adjustment in seconds. Added to the file's detected recording
    /// start time. Useful when the recorder's clock was wrong.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub time_offset_secs: f64,

    /// Override recording start time (ms since epoch). When set, takes priority
    /// over GUANO timestamps and file dates for this file.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub recording_start_override_ms: Option<f64>,

    /// Whether this file's metadata has been enriched from a Tauri/desktop session
    /// (which has access to filesystem creation dates, etc.).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub metadata_from_tauri: bool,

    /// File creation time (ms since epoch), if available. On many systems this is
    /// the recording start time (while last_modified is the end).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub creation_time_ms: Option<f64>,

    /// Where in an Australian Acoustic Observatory recording this file came
    /// from, for a clip opened from an A2O link. With it, a project whose
    /// clips are not open can fetch them again.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub origin_clip: Option<crate::a2o::ClipRef>,

    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(ProjectFile);

/// Explicit sequence definition — groups files into a continuous recording sequence.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct SequenceDefinition {
    pub id: String,
    /// Ordered list of file indices into `BatProject::files`.
    pub file_indices: Vec<usize>,
    /// Maximum gap (seconds) to still consider files contiguous.
    #[serde(default = "default_gap_threshold")]
    pub gap_threshold_secs: f64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub label: Option<String>,
    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(SequenceDefinition);

/// Explicit multitrack group — groups files that are simultaneous multi-channel recordings.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct MultitrackGroup {
    pub id: String,
    /// File indices into `BatProject::files`.
    pub file_indices: Vec<usize>,
    /// Group key (e.g. "260305_0058") — same as file_groups::TrackInfo::group_key.
    pub group_key: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub label: Option<String>,
    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(MultitrackGroup);

/// How the files of a timeline are placed on it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Arrangement {
    /// Each file at the time it was recorded.
    RecordingTime,
    /// One file after another, with `gap_secs` of silence between them.
    InTurn {
        #[serde(default)]
        gap_secs: f64,
    },
    /// Every file starts at the start of the timeline, each on a row of its
    /// own: for files recorded at the same time.
    Together,
}

/// A timeline positions multiple files on a shared time axis.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct TimelineDefinition {
    pub id: String,
    /// The files on the timeline. Placed one after another, they play in
    /// this order.
    pub entries: Vec<TimelineEntry>,
    /// How the files are placed. `None` in projects saved before this field
    /// existed: the app then picks an arrangement from the files' times.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub arrangement: Option<Arrangement>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub label: Option<String>,
    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(TimelineDefinition);

/// A single file's placement within a timeline.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct TimelineEntry {
    /// Index into `BatProject::files`.
    pub file_index: usize,
    /// Absolute start time (ms since epoch). From metadata or user override.
    /// Not used to place the file: the app works the place out again from
    /// the timeline's arrangement.
    pub start_epoch_ms: f64,
    /// Duration in seconds (from audio metadata).
    pub duration_secs: f64,
    /// Which multitrack group this belongs to (if any).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub multitrack_group_id: Option<String>,
    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(TimelineEntry);

/// Shared project-level settings. Expanded over time.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct ProjectConfig {
    // Future: playback mode, export settings, display preferences, etc.
    /// Settings this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(ProjectConfig);

/// Record of a .batm sidecar that was merged into this project.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct MergeRecord {
    /// When the merge happened.
    pub merged_at: String,
    /// OPFS storage key of the merged .batm file.
    pub batm_key: String,
    /// Filename of the audio file (for display).
    pub filename: String,
    /// Stable file size in bytes (part of the layer-1 identity). Paired with
    /// `filename` to dedup merges by STABLE identity, so a later hash upgrade
    /// (which changes `batm_key`) can't let the same sidecar merge twice.
    /// Defaults to 0 on records written before this field existed.
    #[serde(default)]
    pub file_size: u64,
    /// Whether the original .batm was deleted after merging.
    #[serde(default)]
    pub deleted: bool,
    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(MergeRecord);

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
fn default_gap_threshold() -> f64 {
    60.0
}

impl Default for BatProject {
    fn default() -> Self {
        Self::new()
    }
}

impl BatProject {
    /// Create a new empty project.
    pub fn new() -> Self {
        Self {
            version: PROJECT_FORMAT_VERSION,
            id: generate_uuid(),
            app_version: crate::version::APP_VERSION.to_string(),
            created_at: Some(now_iso8601()),
            modified_at: Some(now_iso8601()),
            name: None,
            notes: None,
            files: Vec::new(),
            sequences: Vec::new(),
            multitrack_groups: Vec::new(),
            timelines: Vec::new(),
            config: None,
            merge_history: Vec::new(),
            unknown: UnknownFields::default(),
        }
    }

    /// Touch the modified_at timestamp and app_version.
    pub fn touch(&mut self) {
        self.touch_at(now_iso8601());
    }

    /// [`BatProject::touch`] with the time given (ISO 8601).
    fn touch_at(&mut self, now: String) {
        self.modified_at = Some(now);
        self.app_version = crate::version::APP_VERSION.to_string();
    }

    /// Find the project file entry matching a FileIdentity, returning its index.
    pub fn find_file(&self, identity: &FileIdentity) -> Option<usize> {
        self.files
            .iter()
            .position(|pf| pf.identity.is_same_file(identity))
    }

    /// The project's entry for an open file: the entry with the same
    /// identity ([`BatProject::find_file`]), or, for an A2O clip, the entry
    /// saved for the same clip. A clip fetched again can arrive as different
    /// bytes, so its identity can differ from the saved one.
    pub fn find_open_file(
        &self,
        identity: Option<&FileIdentity>,
        origin_clip: Option<&crate::a2o::ClipRef>,
    ) -> Option<usize> {
        identity.and_then(|id| self.find_file(id)).or_else(|| {
            let clip = origin_clip?;
            self.files
                .iter()
                .position(|pf| pf.origin_clip.as_ref() == Some(clip))
        })
    }

    /// Merge a .batm AnnotationSet into the corresponding project file entry.
    /// Returns true if annotations were merged, false if no matching file found.
    ///
    /// Each annotation is copied whole, with the keys this version does not
    /// know (`Annotation::unknown`). The keys the .batm itself has that this
    /// version does not know (`AnnotationSet::unknown`) are not copied: a
    /// project file entry has sections of its own, and a section of a .batm
    /// is not one of them.
    pub fn merge_batm(&mut self, set: &crate::annotations::AnnotationSet, batm_key: &str) -> bool {
        self.merge_batm_at(set, batm_key, now_iso8601())
    }

    /// [`BatProject::merge_batm`] with the time of the merge given (ISO 8601).
    fn merge_batm_at(
        &mut self,
        set: &crate::annotations::AnnotationSet,
        batm_key: &str,
        now: String,
    ) -> bool {
        let Some(idx) = self.find_file(&set.file_identity) else {
            return false;
        };
        let pf = &mut self.files[idx];

        // Merge annotations (append, skip duplicates by id)
        for ann in &set.annotations {
            if !pf.annotations.iter().any(|a| a.id == ann.id) {
                pf.annotations.push(ann.clone());
            }
        }

        // Take noise profile if the project file doesn't have one
        if pf.noise_profile.is_none() {
            pf.noise_profile = set.noise_profile.clone();
        }
        if pf.lowest_bat_hz.is_none() {
            pf.lowest_bat_hz = set.lowest_bat_hz;
        }
        if pf.time_expansion.is_none() {
            pf.time_expansion = set.time_expansion;
        }

        // Update audio metadata if missing
        if pf.audio_metadata.is_none() {
            pf.audio_metadata = set.audio_metadata.clone();
        }

        // Record the merge
        self.merge_history.push(MergeRecord {
            merged_at: now.clone(),
            batm_key: batm_key.to_string(),
            filename: set.file_identity.filename.clone(),
            file_size: set.file_identity.file_size,
            deleted: false,
            unknown: UnknownFields::default(),
        });

        self.touch_at(now);
        true
    }

    /// Check if a .batm has already been merged (avoids re-prompting + duplicate
    /// merges). Matches by the current OPFS key OR — crucially — by the file's
    /// STABLE identity (filename + size), so a hash upgrade that changed the key
    /// since the merge can't let the same sidecar merge again. (Old records have
    /// `file_size == 0` and are matched by key only, as before.)
    pub fn was_merged(&self, batm_key: &str, identity: &FileIdentity) -> bool {
        self.merge_history.iter().any(|r| {
            r.batm_key == batm_key
                || (r.file_size != 0
                    && r.file_size == identity.file_size
                    && r.filename == identity.filename)
        })
    }

    /// Add a file to the project from a FileIdentity and optional audio metadata.
    pub fn add_file(
        &mut self,
        identity: FileIdentity,
        audio_metadata: Option<AudioFileMetadata>,
    ) -> usize {
        let idx = self.files.len();
        self.files.push(ProjectFile {
            identity,
            audio_metadata,
            annotations: Vec::new(),
            noise_profile: None,
            lowest_bat_hz: None,
            time_expansion: None,
            time_offset_secs: 0.0,
            recording_start_override_ms: None,
            metadata_from_tauri: false,
            creation_time_ms: None,
            origin_clip: None,
            unknown: UnknownFields::default(),
        });
        self.touch();
        idx
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(arrangement: Option<Arrangement>) -> TimelineDefinition {
        TimelineDefinition {
            id: "t1".into(),
            entries: vec![TimelineEntry {
                file_index: 0,
                start_epoch_ms: 0.0,
                duration_secs: 2.0,
                multitrack_group_id: None,
                unknown: UnknownFields::default(),
            }],
            arrangement,
            label: None,
            unknown: UnknownFields::default(),
        }
    }

    #[test]
    fn a_file_keeps_its_a2o_clip_when_saved_and_loaded() {
        let clip = crate::a2o::ClipRef {
            recording_id: 55743,
            start_secs: 1516.0,
            end_secs: 1546.5,
            recording_start_ms: 1_585_641_600_000.0,
            recording_secs: 14389.685,
        };
        let file = |name: &str, origin_clip| ProjectFile {
            identity: crate::file_identity::identity_layer1(name, 1234),
            audio_metadata: None,
            annotations: Vec::new(),
            noise_profile: None,
            lowest_bat_hz: None,
            time_expansion: None,
            time_offset_secs: 0.0,
            recording_start_override_ms: None,
            metadata_from_tauri: false,
            creation_time_ms: None,
            origin_clip,
            unknown: UnknownFields::default(),
        };
        let files = vec![
            file("clip.flac", Some(clip.clone())),
            file("other.wav", None),
        ];
        let yaml = yaml_serde::to_string(&files).unwrap();
        let loaded: Vec<ProjectFile> = yaml_serde::from_str(&yaml).unwrap();
        assert_eq!(loaded[0].origin_clip, Some(clip));
        assert_eq!(loaded[1].origin_clip, None);
        // A file that is not an A2O clip writes no key for it.
        assert_eq!(yaml.matches("origin_clip").count(), 1, "{yaml}");
    }

    /// `merge_batm` copies an annotation with its unknown keys, and leaves
    /// out the unknown keys of the .batm itself.
    #[test]
    fn merging_a_batm_copies_unknown_annotation_keys_only() {
        let set: crate::annotations::AnnotationSet = yaml_serde::from_str(
            "version: 3\nid: s\nfile_identity:\n  filename: a.wav\n  file_size: 10\n\
             annotations:\n- id: a1\n  type: Region\n  time_start: 1.0\n  time_end: 2.0\n  \
             created_at: x\n  modified_at: x\n  future_note: kept\nfuture_section:\n- 1\n",
        )
        .unwrap();
        assert_eq!(set.unknown.len(), 1);
        let mut project: BatProject = yaml_serde::from_str(
            "version: 1\nid: p\nfiles:\n- identity:\n    filename: a.wav\n    file_size: 10\n",
        )
        .unwrap();
        assert!(project.merge_batm_at(&set, "b3_a.batm", "2026-12-08T00:00:00.000Z".into()));
        let yaml = yaml_serde::to_string(&project).unwrap();
        assert!(yaml.contains("    future_note: kept\n"), "{yaml}");
        assert!(!yaml.contains("future_section"), "{yaml}");
    }

    #[test]
    fn a_timeline_keeps_its_arrangement_when_saved_and_loaded() {
        for arrangement in [
            Arrangement::RecordingTime,
            Arrangement::InTurn { gap_secs: 0.0 },
            Arrangement::InTurn { gap_secs: 1.5 },
            Arrangement::Together,
        ] {
            let yaml = yaml_serde::to_string(&definition(Some(arrangement))).unwrap();
            let loaded: TimelineDefinition = yaml_serde::from_str(&yaml).unwrap();
            assert_eq!(loaded.arrangement, Some(arrangement), "{yaml}");
        }
    }

    #[test]
    fn a_timeline_saved_before_arrangements_existed_loads_without_one() {
        let yaml =
            "id: t1\nentries:\n- file_index: 0\n  start_epoch_ms: 0.0\n  duration_secs: 2.0\n";
        let loaded: TimelineDefinition = yaml_serde::from_str(yaml).unwrap();
        assert_eq!(loaded.arrangement, None);
        assert_eq!(loaded.entries.len(), 1);
        // And a definition without one writes no arrangement key.
        let written = yaml_serde::to_string(&definition(None)).unwrap();
        assert!(!written.contains("arrangement"), "{written}");
    }
}
