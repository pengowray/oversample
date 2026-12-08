//! Keys of `.batm` and `.batproj` files that this version of the app does not
//! know. They are kept when a file is read and written back when it is
//! saved, so that a section added by a later version of the app is still
//! there after this version saves the file.
//!
//! A struct keeps its unknown keys with [`keep_unknown_fields!`]. The struct
//! derives serde with `#[serde(remote = "Self")]`, which makes the derived
//! code two inherent functions (`Type::serialize`, `Type::deserialize`)
//! instead of trait impls, and has the field
//! `#[serde(flatten, skip_deserializing)] unknown: UnknownFields`. The macro
//! writes the trait impls around the derived functions:
//! - `Serialize` writes the struct's fields, then the unknown keys in the
//!   order they were read. An empty [`UnknownFields`] writes nothing.
//! - `Deserialize` gives the derived code only the keys the struct declares
//!   (serde passes their names, aliases included, to `deserialize_struct`).
//!   Every other key is read with its value as a `yaml_serde::Value` into
//!   `unknown`. The known keys are read straight from the file's own
//!   deserializer, as before.
//!
//! `Annotation` has a flattened, internally tagged `kind`, so the derived
//! code reads it as a map and serde gives no list of names. It has its own
//! impls in `annotations.rs`.
//!
//! An unknown value is only carried as data: nothing in it is read or acted
//! on. yaml_serde's limits apply to it as to the rest of the file: at most
//! 128 levels of nesting, and a cap on alias expansion of 100 times the
//! number of events in the document.

use serde::de::{self, DeserializeSeed, IntoDeserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserializer, Serialize, Serializer};
use std::fmt;
use yaml_serde::{Mapping, Value};

/// The keys of a map that the struct reading it does not declare, with their
/// values, in the order they were read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnknownFields(Mapping);

impl UnknownFields {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// Adds or replaces `key`. A new key goes after the others.
    pub fn insert(&mut self, key: Value, value: Value) {
        self.0.insert(key, value);
    }

    /// Removes `key`, keeping the order of the others.
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        self.0.shift_remove(key)
    }

    pub fn retain(&mut self, keep: impl FnMut(&Value, &mut Value) -> bool) {
        self.0.retain(keep);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Value, &Value)> {
        self.0.iter()
    }
}

impl Serialize for UnknownFields {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

/// A key as text: a string key as it is, any other key as YAML (`1`,
/// `true`, `[a, b]`). Used to compare keys of two copies of a file.
pub fn key_text(key: &Value) -> String {
    match key {
        Value::String(s) => s.clone(),
        other => yaml_serde::to_string(other)
            .map(|t| t.trim_end().to_string())
            .unwrap_or_default(),
    }
}

/// Writes the `Serialize` and `Deserialize` impls of a struct that keeps its
/// unknown keys (see the module notes).
macro_rules! keep_unknown_fields {
    ($ty:ty) => {
        impl ::serde::Serialize for $ty {
            fn serialize<S: ::serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                // The derived inherent function, not this trait method.
                <$ty>::serialize(self, serializer)
            }
        }

        impl<'de> ::serde::Deserialize<'de> for $ty {
            fn deserialize<D: ::serde::Deserializer<'de>>(
                deserializer: D,
            ) -> Result<Self, D::Error> {
                let mut unknown = $crate::unknown_fields::UnknownFields::default();
                let mut value = <$ty>::deserialize($crate::unknown_fields::KnownFields::new(
                    deserializer,
                    &mut unknown,
                ))?;
                value.unknown = unknown;
                Ok(value)
            }
        }
    };
}
pub(crate) use keep_unknown_fields;

/// What [`KnownFields`] does with one key of a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUse {
    /// Given to the derived code, which reads the value from the file's own
    /// deserializer.
    Read,
    /// Read as a `yaml_serde::Value`, put in `unknown`, and a copy given to
    /// the derived code. For keys whose value the caller sorts out after
    /// reading (`Annotation`'s kind fields and `play`).
    ReadAndKeep,
    /// Read as a `yaml_serde::Value` and put in `unknown` only.
    Keep,
}

enum Keys {
    /// The struct's declared names: those are read, the others kept.
    Fields(&'static [&'static str]),
    ByName(fn(&str) -> KeyUse),
}

impl Keys {
    fn use_of(&self, key: &Value) -> KeyUse {
        match (self, key) {
            (Keys::Fields(fields), Value::String(name)) if fields.contains(&name.as_str()) => {
                KeyUse::Read
            }
            (Keys::ByName(by_name), Value::String(name)) => by_name(name),
            _ => KeyUse::Keep,
        }
    }
}

/// A deserializer that gives a derived struct visitor only the keys the
/// struct declares, and puts the other keys and their values in `unknown`.
pub struct KnownFields<'a, D> {
    inner: D,
    unknown: &'a mut UnknownFields,
    by_name: Option<fn(&str) -> KeyUse>,
}

impl<'a, D> KnownFields<'a, D> {
    /// For a struct without flattened fields: the derived code calls
    /// `deserialize_struct` with the names it reads.
    pub fn new(inner: D, unknown: &'a mut UnknownFields) -> Self {
        Self {
            inner,
            unknown,
            by_name: None,
        }
    }

    /// For a struct whose derived code reads a map (it has a flattened
    /// field): `by_name` says what to do with each string key. Keys that
    /// are not strings are kept.
    pub fn by_name(inner: D, unknown: &'a mut UnknownFields, by_name: fn(&str) -> KeyUse) -> Self {
        Self {
            inner,
            unknown,
            by_name: Some(by_name),
        }
    }
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for KnownFields<'_, D> {
    type Error = D::Error;

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        let keys = match self.by_name {
            Some(f) => Keys::ByName(f),
            None => Keys::Fields(fields),
        };
        self.inner.deserialize_struct(
            name,
            fields,
            KnownVisitor {
                visitor,
                keys,
                unknown: self.unknown,
            },
        )
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        match self.by_name {
            Some(f) => self.inner.deserialize_map(KnownVisitor {
                visitor,
                keys: Keys::ByName(f),
                unknown: self.unknown,
            }),
            None => self.inner.deserialize_map(visitor),
        }
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        self.inner.deserialize_any(visitor)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct enum identifier ignored_any
    }
}

struct KnownVisitor<'a, V> {
    visitor: V,
    keys: Keys,
    unknown: &'a mut UnknownFields,
}

impl<'de, V: Visitor<'de>> Visitor<'de> for KnownVisitor<'_, V> {
    type Value = V::Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.visitor.expecting(f)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<V::Value, A::Error> {
        self.visitor.visit_map(KnownMap {
            map,
            keys: self.keys,
            unknown: self.unknown,
            pending: None,
        })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<V::Value, A::Error> {
        self.visitor.visit_seq(seq)
    }
}

struct KnownMap<'a, A> {
    map: A,
    keys: Keys,
    unknown: &'a mut UnknownFields,
    /// The value of a [`KeyUse::ReadAndKeep`] key, already read, for the
    /// next `next_value_seed`.
    pending: Option<Value>,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for KnownMap<'_, A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        while let Some(key) = self.map.next_key::<Value>()? {
            // `use_of` gives Read or ReadAndKeep only for a string key.
            let (key_use, name) = match (self.keys.use_of(&key), &key) {
                (key_use @ (KeyUse::Read | KeyUse::ReadAndKeep), Value::String(name)) => {
                    (key_use, name.clone())
                }
                _ => (KeyUse::Keep, String::new()),
            };
            if key_use != KeyUse::Read {
                let value = self.map.next_value::<Value>()?;
                if key_use == KeyUse::ReadAndKeep {
                    self.pending = Some(value.clone());
                }
                self.unknown.insert(key, value);
            }
            if key_use != KeyUse::Keep {
                let name: de::value::StringDeserializer<A::Error> = name.into_deserializer();
                return seed.deserialize(name).map(Some);
            }
        }
        Ok(None)
    }

    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<T::Value, A::Error> {
        match self.pending.take() {
            Some(value) => seed.deserialize(value).map_err(de::Error::custom),
            None => self.map.next_value_seed(seed),
        }
    }
}

/// The names of the keys a struct with derived `Deserialize` reads, aliases
/// included, as serde's derived code lists them.
pub fn struct_fields<T: de::DeserializeOwned>() -> &'static [&'static str] {
    struct Probe<'a>(&'a mut &'static [&'static str]);

    impl<'de> Deserializer<'de> for Probe<'_> {
        type Error = de::value::Error;

        fn deserialize_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            fields: &'static [&'static str],
            _visitor: V,
        ) -> Result<V::Value, Self::Error> {
            *self.0 = fields;
            Err(de::Error::custom("field names only"))
        }

        fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Self::Error> {
            Err(de::Error::custom("field names only"))
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map enum identifier ignored_any
        }
    }

    let mut fields: &'static [&'static str] = &[];
    let _ = T::deserialize(Probe(&mut fields));
    fields
}

#[cfg(test)]
mod tests {
    use crate::annotations::AnnotationSet;
    use crate::project::BatProject;

    const BATM: &str = r#"version: 3
id: 8948102d-7f5c-4bd9-8a8b-137b0860fc24
app_version: 0.5.485
created_at: 2026-12-07T21:06:13.745Z
modified_at: 2026-12-07T21:06:14.138Z
file_identity:
  filename: XC815138 demo.wav
  file_size: 1024044
  spot_hash_b3: 0879b1a755f06b1988fd2017a9e185edfbf0c291f1930b79bc5dddd278d11363
  content_hash: 2882257fc688e05993fbece6306c84819bc848da681fb98ebb805737cf00e3f0
  full_blake3: 2622c63e56c6c83c7e65a0a857f72b9abea23845a7ac96164b6d2848dcbc994e
  full_sha256: 04fdec242f9bfae44e56b893219a0f4f3999e482e9359a1d4a5d141abbe75bee
  data_offset: 44
  data_size: 1024000
  last_modified: '1733605573000'
  file_path: /home/user/bats/XC815138 demo.wav
audio_metadata:
  sample_rate: 25600
  total_samples: 512000
  channels: 1
  duration_secs: 20.0
  format: WAV
  bits_per_sample: 16
  data_offset: 44
  data_size: 1024000
  peak_db_30s: -12.247198959355487
  peak_db_full: -12.247198959355487
annotations:
- id: 9a0c2c4e-1d47-4b39-9b8e-0f3c1c7a1b11
  type: Group
  label: Passes
  collapsed: true
  created_at: 2026-12-07T21:06:13.700Z
  modified_at: 2026-12-07T21:06:13.700Z
  sort_order: 0.0
- id: 558fd75f-de78-40b1-a7ae-536a99e9709e
  type: Region
  time_start: 5.64
  time_end: 9.42
  freq_low: 5139.2120075046905
  freq_high: 8981.613508442777
  label: Region 1
  color: '#ff8800'
  locked: true
  created_at: 2026-12-07T21:06:13.745Z
  modified_at: 2026-12-07T21:06:13.845Z
  notes: |-
    Two calls.
    The second is fainter.
  parent_id: 9a0c2c4e-1d47-4b39-9b8e-0f3c1c7a1b11
  sort_order: 1.0
  tags:
  - call
  - species=Eptesicus nilssonii
  label_default: true
  play:
    mode: heterodyne
    freq_hz: 45000.0
- id: 0d6c1f0e-7f3a-4a63-9a43-2f7e9b0e5c21
  type: Region
  time_start: 10.0
  time_end: 10.5
  label: Segment 1
  created_at: 2026-12-07T21:06:13.900Z
  modified_at: 2026-12-07T21:06:13.900Z
  play:
    mode: time_expansion
    factor: 10.0
- id: 6b1d2a3c-4e5f-4a6b-8c7d-9e0f1a2b3c4d
  type: Marker
  time: 12.25
  label: Marker 1
  color: '#00ff00'
  created_at: 2026-12-07T21:06:14.000Z
  modified_at: 2026-12-07T21:06:14.000Z
- id: 7c2e3b4d-5f60-4b7c-9d8e-0f1a2b3c4d5e
  type: Measurement
  start_time: 1.0
  start_freq: 40000.0
  end_time: 1.01
  end_freq: 25000.0
  label: FM sweep
  created_at: 2026-12-07T21:06:14.100Z
  modified_at: 2026-12-07T21:06:14.100Z
  play:
    mode: direct
lowest_bat_hz: 11000.0
time_expansion:
  set_by_user: 10.0
file_edits:
- what: guano_te
  factor: 10.0
  made_at: 2026-12-07T21:06:14.120Z
  original:
    file_size: 1024000
    sha256: '0123456789012345678901234567890123456789012345678901234567890123'
  changed:
    file_size: 1024044
    blake3: '00'
  undo:
  - offset: 4
    old: e0030000
    new: '24000000'
  opened_rate: 256000
  key_before: b3_0879b1a7.batm
source:
  site: xc
  id: '815138'
  url: https://xeno-canto.org/815138
  recordist: Test
  fetched_at: 2026-12-07T21:06:13.748Z
  fields:
  - Species: Test bat
  - Scientific name: Eptesicus nilssonii
  - URL: https://xeno-canto.org/815138
noise_profile:
  name: XC815138 demo
  bands:
  - center_hz: 15000.0
    bandwidth_hz: 200.0
    q: 75.0
    enabled: true
    strength_db: -40.0
  source_sample_rate: 25600
  created: 2026-12-07T21:06:14.130Z
  noise_floor:
    bin_magnitudes:
    - 0.001
    - 0.0005
    - 0.00025
    fft_size: 4
    sample_rate: 25600
    analysis_duration_secs: 3.0
    frame_count: 100
"#;

    const BATPROJ: &str = r#"version: 1
id: 3f1e2d3c-4b5a-4968-8776-655443322110
app_version: 0.5.485
created_at: 2026-12-01T10:00:00.000Z
modified_at: 2026-12-07T21:06:14.138Z
name: Survey
notes: Two nights at the pond.
files:
- identity:
    filename: night1.wav
    file_size: 1024044
    spot_hash_b3: 0879b1a755f06b1988fd2017a9e185edfbf0c291f1930b79bc5dddd278d11363
  audio_metadata:
    sample_rate: 256000
    total_samples: 512000
    channels: 1
    duration_secs: 2.0
    format: WAV
    bits_per_sample: 16
  annotations:
  - id: 558fd75f-de78-40b1-a7ae-536a99e9709e
    type: Region
    time_start: 0.5
    time_end: 0.9
    label: Region 1
    created_at: 2026-12-07T21:06:13.745Z
    modified_at: 2026-12-07T21:06:13.845Z
  lowest_bat_hz: 15000.0
  time_offset_secs: 3600.0
  recording_start_override_ms: 1733605573000.0
  metadata_from_tauri: true
  creation_time_ms: 1733605571000.0
- identity:
    filename: clip.flac
    file_size: 4096
  annotations: []
  origin_clip:
    recording_id: 55743
    start_secs: 1516.0
    end_secs: 1546.5
    recording_start_ms: 1585641600000.0
    recording_secs: 14389.685
sequences:
- id: s1
  file_indices:
  - 0
  - 1
  gap_threshold_secs: 60.0
  label: Night 1
multitrack_groups:
- id: m1
  file_indices:
  - 0
  group_key: 260305_0058
timelines:
- id: t1
  entries:
  - file_index: 0
    start_epoch_ms: 1733605573000.0
    duration_secs: 2.0
    multitrack_group_id: m1
  arrangement:
    kind: in_turn
    gap_secs: 1.5
  label: Both nights
config: {}
merge_history:
- merged_at: 2026-12-07T21:06:14.000Z
  batm_key: b3_0879b1a7.batm
  filename: night1.wav
  file_size: 1024044
  deleted: false
"#;

    /// A file with no unknown keys is written exactly as before, and its
    /// fingerprints, which the Google Drive copy compares and keeps as merge
    /// bases, are the ones this version computed before it kept unknown
    /// keys.
    #[test]
    fn a_file_without_unknown_keys_is_written_as_before() {
        use crate::cloud::rules::{
            annotation_fingerprint, content_fingerprint, merge::MergeBase, project_fingerprint,
        };
        let set: AnnotationSet = yaml_serde::from_str(BATM).unwrap();
        assert!(set.unknown.is_empty());
        assert_eq!(yaml_serde::to_string(&set).unwrap(), BATM);
        let project: BatProject = yaml_serde::from_str(BATPROJ).unwrap();
        assert!(project.unknown.is_empty());
        assert_eq!(yaml_serde::to_string(&project).unwrap(), BATPROJ);

        assert_eq!(
            content_fingerprint(&set),
            "07c5505257504c08b744de0e011002ae"
        );
        assert_eq!(
            annotation_fingerprint(&set),
            "9e4cbbe44a5e0f5667dad29c8987dbc3"
        );
        assert_eq!(
            project_fingerprint(&project),
            "3d0a4a2f5537d7b47fd61a76b8955385"
        );
        let base = serde_json::to_string(&MergeBase::of(&set)).unwrap();
        assert!(base.contains(
            r#""558fd75f-de78-40b1-a7ae-536a99e9709e":["872432558c7a6c44","4b84175d50e4c3b7"]"#
        ));
        assert!(!base.contains("unknown"), "{base}");
    }

    const UNKNOWN_TOP: &str = "future_scalar: 3\nfuture_list:\n- a\n- 2\nfuture_map:\n  \
        nested:\n    list:\n    - x: 1\n    - null\n  flag: false\nfuture_tagged: !Scene\n  \
        name: Dusk\n";

    #[test]
    fn unknown_top_level_keys_survive_saving_and_loading() {
        let text = format!("{BATM}{UNKNOWN_TOP}");
        let set: AnnotationSet = yaml_serde::from_str(&text).unwrap();
        assert_eq!(set.unknown.len(), 4);
        let yaml = yaml_serde::to_string(&set).unwrap();
        // Written before the noise profile, which stays at the end.
        let (before, after) = yaml.split_once("noise_profile:").unwrap();
        assert!(before.ends_with(UNKNOWN_TOP), "{yaml}");
        assert!(!after.contains("future"));
        let back: AnnotationSet = yaml_serde::from_str(&yaml).unwrap();
        assert_eq!(back.unknown, set.unknown);
        assert_eq!(yaml_serde::to_string(&back).unwrap(), yaml);
        // As JSON too.
        let json = serde_json::to_string(&set).unwrap();
        let back: AnnotationSet = serde_json::from_str(&json).unwrap();
        assert_eq!(back.unknown.len(), 4);
        assert_eq!(
            back.unknown.get("future_map"),
            set.unknown.get("future_map")
        );
        assert_eq!(back.annotations.len(), set.annotations.len());
    }

    #[test]
    fn unknown_keys_in_the_identity_and_metadata_are_kept() {
        let text = BATM
            .replace(
                "  file_path: /home/user/bats/XC815138 demo.wav\n",
                "  file_path: /home/user/bats/XC815138 demo.wav\n  future_hash: abc\n",
            )
            .replace(
                "  peak_db_full: -12.247198959355487\n",
                "  peak_db_full: -12.247198959355487\n  future_level: -3.0\n",
            );
        let set: AnnotationSet = yaml_serde::from_str(&text).unwrap();
        assert!(set.unknown.is_empty());
        assert_eq!(set.file_identity.unknown.len(), 1);
        assert_eq!(set.audio_metadata.as_ref().unwrap().unknown.len(), 1);
        assert_eq!(yaml_serde::to_string(&set).unwrap(), text);
        // The old name of the legacy spot hash is read, not kept.
        let id: crate::annotations::FileIdentity =
            yaml_serde::from_str("filename: a.wav\nfile_size: 1\nspot_hash: abc\n").unwrap();
        assert_eq!(id.legacy_spot_hash.as_deref(), Some("abc"));
        assert!(id.unknown.is_empty());
    }

    #[test]
    fn a_later_format_version_is_written_back() {
        let later = BATM.replacen("version: 3", "version: 7", 1);
        let set: AnnotationSet = yaml_serde::from_str(&later).unwrap();
        assert_eq!(yaml_serde::to_string(&set).unwrap(), later);
        // An earlier one is written as this version's.
        let earlier = BATM.replacen("version: 3", "version: 2", 1);
        let set: AnnotationSet = yaml_serde::from_str(&earlier).unwrap();
        assert_eq!(yaml_serde::to_string(&set).unwrap(), BATM);

        let later = BATPROJ.replacen("version: 1", "version: 4", 1);
        let project: BatProject = yaml_serde::from_str(&later).unwrap();
        assert_eq!(yaml_serde::to_string(&project).unwrap(), later);
    }

    #[test]
    fn unknown_project_keys_survive_saving_and_loading() {
        let text = BATPROJ
            .replace(
                "  creation_time_ms: 1733605571000.0\n",
                "  creation_time_ms: 1733605571000.0\n  future_file: 1\n",
            )
            .replace(
                "    file_size: 4096\n",
                "    file_size: 4096\n    future_hash: abc\n",
            )
            .replace(
                "  label: Night 1\n",
                "  label: Night 1\n  future_sequence: 2\n",
            )
            .replace(
                "  group_key: 260305_0058\n",
                "  group_key: 260305_0058\n  future_group: 3\n",
            )
            .replace(
                "    multitrack_group_id: m1\n",
                "    multitrack_group_id: m1\n    future_entry: 4\n",
            )
            .replace(
                "  label: Both nights\n",
                "  label: Both nights\n  future_timeline: 5\n",
            )
            .replace("config: {}\n", "config:\n  future_setting: 6\n")
            .replace(
                "  deleted: false\n",
                &format!("  deleted: false\n  future_record: 7\n{UNKNOWN_TOP}"),
            );
        let project: BatProject = yaml_serde::from_str(&text).unwrap();
        assert_eq!(project.unknown.len(), 4);
        assert_eq!(project.files[0].unknown.len(), 1);
        assert_eq!(project.files[1].identity.unknown.len(), 1);
        assert_eq!(project.sequences[0].unknown.len(), 1);
        assert_eq!(project.multitrack_groups[0].unknown.len(), 1);
        assert_eq!(project.timelines[0].unknown.len(), 1);
        assert_eq!(project.timelines[0].entries[0].unknown.len(), 1);
        assert_eq!(project.config.as_ref().unwrap().unknown.len(), 1);
        assert_eq!(project.merge_history[0].unknown.len(), 1);
        assert_eq!(yaml_serde::to_string(&project).unwrap(), text);
        let json = serde_json::to_string(&project).unwrap();
        let back: BatProject = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }

    /// Values this version reads as text still load when written without
    /// quotes, as before, and an unknown value with a YAML tag loads.
    #[test]
    fn values_that_loaded_before_still_load() {
        let set: AnnotationSet = yaml_serde::from_str(
            "version: 3\nid: 123\napp_version: 3\nfile_identity:\n  filename: 2024\n  \
             file_size: 1\nfuture: !Thing {a: 1}\n",
        )
        .unwrap();
        assert_eq!(set.id, "123");
        assert_eq!(set.file_identity.filename, "2024");
        let project: BatProject = yaml_serde::from_str(
            "version: 1\nid: 123\nname: 2024\nfiles:\n- identity:\n    filename: a\n    \
             file_size: 1\n  future: !Thing {a: 1}\n",
        )
        .unwrap();
        assert_eq!(project.name.as_deref(), Some("2024"));
        assert_eq!(project.files[0].unknown.len(), 1);
    }

    /// A deep, large or repeated unknown value is carried as data or
    /// refused with an error: loading never panics or runs on.
    #[test]
    fn hostile_unknown_values_load_or_fail_without_a_crash() {
        let head = "version: 3\nid: s\nfile_identity:\n  filename: a.wav\n  file_size: 1\n";
        let nested = |depth: usize| {
            format!(
                "{head}future: {}1{}\n",
                "[".repeat(depth),
                "]".repeat(depth)
            )
        };

        let set: AnnotationSet = yaml_serde::from_str(&nested(100)).unwrap();
        let yaml = yaml_serde::to_string(&set).unwrap();
        let back: AnnotationSet = yaml_serde::from_str(&yaml).unwrap();
        assert_eq!(back.unknown, set.unknown);
        // Deeper than yaml_serde's limit of 128 levels: an error.
        assert!(yaml_serde::from_str::<AnnotationSet>(&nested(400)).is_err());

        // Many items.
        let big = format!("{head}future:\n{}", "- 1.5\n".repeat(50_000));
        let set: AnnotationSet = yaml_serde::from_str(&big).unwrap();
        assert_eq!(
            set.unknown
                .get("future")
                .and_then(|v| v.as_sequence())
                .map(Vec::len),
            Some(50_000)
        );

        // Aliases that expand to a billion items: refused by yaml_serde's
        // cap on alias expansion.
        let mut bomb = format!("{head}a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
        for i in 1..9 {
            let p = i - 1;
            bomb.push_str(&format!("a{i}: &a{i} [*a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}, *a{p}]\n"));
        }
        assert!(yaml_serde::from_str::<AnnotationSet>(&bomb).is_err());

        // Keys JSON cannot hold still give distinct fingerprints.
        let odd = |k: &str| {
            let set: AnnotationSet =
                yaml_serde::from_str(&format!("{head}future:\n  {k}: 1\n")).unwrap();
            crate::cloud::rules::content_fingerprint(&set)
        };
        assert_eq!(odd("[a, b]"), odd("[a, b]"));
        assert_ne!(odd("[a, b]"), odd("[a, c]"));
        assert_ne!(odd("null"), odd("[a, c]"));
    }
}
