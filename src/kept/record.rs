//! The record of a kept set, as saved in a `.batm` file under `generated`:
//!
//! ```yaml
//! generated:
//! - id: calls-4
//!   made_at: 2026-12-09T08:10:00.000Z
//!   app_version: 0.5.507
//!   sample_rate_hz: 384000
//!   channels: [1, 2]
//!   channel_mix: average
//!   kept: {what: trains_with_calls, bat_calls_only: true}
//!   settings: {lowest_bat_hz: 16000.0, threshold_db: 12.0, ...}
//! ```
//!
//! `id` is the value of the `auto` tag on the set's annotations: the program,
//! and for a set of a part of the recording the part's samples
//! (`birdnet@480000-1113600`), which are also in `samples`. A record
//! belongs to the annotations with that tag whose `created_at` is the
//! record's `made_at` (Keep writes both from one clock reading). An older
//! version that keeps `generated` as a key it does not know can replace the
//! annotations without changing the record; the times then differ, and the
//! record is ignored and dropped at the next save ([`KeptRecords::prune`]).
//!
//! `kept` and `settings` are kept as YAML values and read into the maker's
//! own types only when needed (`super::makers`), so a record written by a
//! later version, with keys or values this version does not know, still
//! loads and is written back as it was. An entry that is not a record at all
//! is kept as it was read ([`GeneratedEntry::Unreadable`]), and so is a
//! `generated` value that is not a list.
//!
//! The values are in the seconds and Hz the recording was read at when the
//! set was made (`sample_rate_hz`). A time expansion correction does not
//! convert them (`RateChange::annotation_set` leaves `generated` alone): the
//! detector's frames are a fixed length in seconds and Hz
//! (`FrameConfig::for_rate`), so scaled settings would not give the same
//! result. Regenerate is offered only at the recorded rate.

use crate::audio::source::ChannelView;
use crate::part_of::{self, PartOf};
use crate::unknown_fields::{keep_unknown_fields, UnknownFields};
use oversample_core::audio::channel_layout::{self, ChannelLayout};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use yaml_serde::Value;

/// One kept set's record. See the module notes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct KeptRecord {
    /// The `auto` tag value of the set's annotations (`calls-4`,
    /// `birdnet@480000-1113600`: [`part_of::set_id`]).
    #[serde(default)]
    pub id: String,
    /// When the set was kept (ISO 8601): the `created_at` of its annotations.
    #[serde(default)]
    pub made_at: String,
    /// The version of the app that kept it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_version: String,
    /// The sample rate the recording was read at, in Hz. The settings'
    /// seconds and Hz are at this rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate_hz: Option<u32>,
    /// The channels read, counted from 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<u32>,
    /// How the channels were combined: [`ChannelMix`] as text. Absent for
    /// one channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_mix: Option<String>,
    /// The part of the recording the set is of: its first sample, and the one
    /// after its last. Absent for the whole recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples: PartOf,
    /// The options of Keep itself (which detections, minimum confidence).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub kept: Value,
    /// The maker's settings, under the names its code uses.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub settings: Value,
    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(KeptRecord);

/// How the channels in [`KeptRecord::channels`] were combined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelMix {
    /// Their average (the mono mix, or two channels of a file with more).
    Average,
    /// The stereo mix of all channels, its two sides averaged.
    StereoMix,
    /// Each channel read on its own (the low-gain scan).
    Separate,
    /// The second subtracted from the first.
    Difference,
}

impl ChannelMix {
    pub fn as_str(self) -> &'static str {
        match self {
            ChannelMix::Average => "average",
            ChannelMix::StereoMix => "stereo_mix",
            ChannelMix::Separate => "separate",
            ChannelMix::Difference => "difference",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "average" => ChannelMix::Average,
            "stereo_mix" => ChannelMix::StereoMix,
            "separate" => ChannelMix::Separate,
            "difference" => ChannelMix::Difference,
            _ => return None,
        })
    }
}

/// The channels a maker read: numbers counted from 1, and how they were
/// combined (`None` for one channel).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelsRead {
    pub channels: Vec<u32>,
    pub mix: Option<ChannelMix>,
}

impl ChannelsRead {
    /// The channels `view` reads of a file with `count` channels, as
    /// measurements read them (`AudioSource::measured_view`).
    pub fn of_view(view: ChannelView, count: u32, layout: Option<&ChannelLayout>) -> Self {
        let all = || (1..=count.max(1)).collect::<Vec<u32>>();
        if count <= 1 {
            return ChannelsRead {
                channels: vec![1],
                mix: None,
            };
        }
        if count == 2 {
            return ChannelsRead {
                channels: all(),
                mix: Some(ChannelMix::Average),
            };
        }
        match channel_layout::explicit(view, count, layout) {
            ChannelView::Channel(c) => ChannelsRead {
                channels: vec![c + 1],
                mix: None,
            },
            ChannelView::Pair(a, b) => ChannelsRead {
                channels: vec![a + 1, b + 1],
                mix: Some(ChannelMix::Average),
            },
            ChannelView::StereoMix => ChannelsRead {
                channels: all(),
                mix: Some(ChannelMix::StereoMix),
            },
            _ => ChannelsRead {
                channels: all(),
                mix: Some(ChannelMix::Average),
            },
        }
    }

    /// The channels a sidebar tab reads for `view`
    /// (`AudioSource::shown_view`): of a file with 2 channels it can also be
    /// one of them, or their difference.
    pub fn of_shown(view: ChannelView, count: u32, layout: Option<&ChannelLayout>) -> Self {
        match (view, count) {
            (ChannelView::Channel(c), 2) => ChannelsRead {
                channels: vec![c + 1],
                mix: None,
            },
            (ChannelView::Difference, 2) => ChannelsRead {
                channels: vec![1, 2],
                mix: Some(ChannelMix::Difference),
            },
            _ => Self::of_view(view, count, layout),
        }
    }

    /// Every channel, each on its own.
    pub fn each(count: u32) -> Self {
        let count = count.max(1);
        ChannelsRead {
            channels: (1..=count).collect(),
            mix: (count > 1).then_some(ChannelMix::Separate),
        }
    }

    /// The view that reads these channels of a file with `count` channels,
    /// or `None` when the file does not have them or they were not mixed
    /// into one (each channel on its own).
    pub fn view(&self, count: u32, layout: Option<&ChannelLayout>) -> Option<ChannelView> {
        let count = count.max(1);
        if self.channels.iter().any(|&c| c == 0 || c > count) {
            return None;
        }
        let all: Vec<u32> = (1..=count).collect();
        let view = match (self.channels.as_slice(), self.mix) {
            ([_], None) if count == 1 => ChannelView::MonoMix,
            ([c], None) => ChannelView::Channel(c - 1),
            (cs, Some(ChannelMix::Average)) if cs == all.as_slice() => ChannelView::MonoMix,
            ([a, b], Some(ChannelMix::Average)) if count > 2 && a != b => {
                ChannelView::Pair(a - 1, b - 1)
            }
            ([1, 2], Some(ChannelMix::Difference)) if count == 2 => ChannelView::Difference,
            (cs, Some(ChannelMix::StereoMix)) if cs == all.as_slice() && count > 2 => {
                ChannelView::StereoMix
            }
            _ => return None,
        };
        // A pair or a mix the file cannot read.
        (channel_layout::explicit(view, count, layout) == view || count <= 2).then_some(view)
    }
}

impl KeptRecord {
    /// A new record. `kept` and `settings` are written with
    /// [`to_file_value`].
    pub fn new(
        (program, samples): (&str, PartOf),
        made_at: &str,
        sample_rate_hz: u32,
        channels: &ChannelsRead,
        kept: Value,
        settings: Value,
    ) -> Self {
        KeptRecord {
            id: part_of::set_id(program, samples),
            made_at: made_at.to_string(),
            app_version: crate::version::APP_VERSION.to_string(),
            sample_rate_hz: Some(sample_rate_hz),
            channels: channels.channels.clone(),
            channel_mix: channels.mix.map(|m| m.as_str().to_string()),
            samples,
            kept,
            settings,
            unknown: UnknownFields::default(),
        }
    }

    /// The part the set is of, in seconds of a recording that is read at
    /// `rate`. `None` for the whole recording.
    pub fn part_secs(&self, rate: u32) -> Option<(f64, f64)> {
        self.samples.map(|part| part_of::secs(part, rate))
    }

    /// The channels, when this version can read their form.
    pub fn channels_read(&self) -> Option<ChannelsRead> {
        if self.channels.is_empty() {
            return None;
        }
        let mix = match &self.channel_mix {
            None => None,
            Some(text) => Some(ChannelMix::parse(text)?),
        };
        Some(ChannelsRead {
            channels: self.channels.clone(),
            mix,
        })
    }
}

/// `value` as a YAML value for a record. A number that came from an `f32`
/// (`1.3` held as 1.2999999523…) is written with the digits it was set with.
pub fn to_file_value<T: Serialize>(value: &T) -> Value {
    let mut v = yaml_serde::to_value(value).unwrap_or(Value::Null);
    tidy_floats(&mut v);
    v
}

fn tidy_floats(v: &mut Value) {
    match v {
        Value::Number(n) if n.is_f64() => {
            if let Some(x) = n.as_f64() {
                let short = x as f32;
                if f64::from(short) == x && short.is_finite() {
                    if let Ok(back) = format!("{short}").parse::<f64>() {
                        *v = Value::from(back);
                    }
                }
            }
        }
        Value::Sequence(items) => items.iter_mut().for_each(tidy_floats),
        Value::Mapping(map) => map.iter_mut().for_each(|(_, x)| tidy_floats(x)),
        Value::Tagged(t) => tidy_floats(&mut t.value),
        _ => {}
    }
}

/// One entry of `generated`: a record, or anything else, kept as it was
/// read.
#[derive(Clone, Debug, PartialEq)]
pub enum GeneratedEntry {
    Record(KeptRecord),
    /// An entry this version cannot read as a record.
    Unreadable(Value),
}

impl GeneratedEntry {
    /// The `auto` tag value it is for, when readable.
    pub fn id(&self) -> Option<&str> {
        match self {
            GeneratedEntry::Record(r) => Some(r.id.as_str()),
            GeneratedEntry::Unreadable(v) => v.get("id").and_then(Value::as_str),
        }
    }

    /// When the set was kept, when readable.
    pub fn made_at(&self) -> Option<&str> {
        match self {
            GeneratedEntry::Record(r) => Some(r.made_at.as_str()),
            GeneratedEntry::Unreadable(v) => v.get("made_at").and_then(Value::as_str),
        }
    }
}

impl Serialize for GeneratedEntry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            GeneratedEntry::Record(r) => Serialize::serialize(r, serializer),
            GeneratedEntry::Unreadable(v) => v.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for GeneratedEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(
            match <KeptRecord as Deserialize>::deserialize(value.clone()) {
                Ok(r) => GeneratedEntry::Record(r),
                Err(_) => GeneratedEntry::Unreadable(value),
            },
        )
    }
}

/// The `generated` list of an annotation set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptRecords {
    pub entries: Vec<GeneratedEntry>,
    /// A `generated` value that is not a list, kept as it was read and
    /// written back in place of `entries`.
    pub other: Option<Value>,
}

impl KeptRecords {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.other.is_none()
    }

    /// The record of the annotations tagged `auto=<id>`: the one whose
    /// `made_at` is the `created_at` of one of them.
    pub fn record_for<'s>(
        &'s self,
        id: &str,
        annotations: &[crate::annotations::Annotation],
    ) -> Option<&'s GeneratedEntry> {
        self.entries
            .iter()
            .find(|e| e.id() == Some(id) && describes(e, annotations))
    }

    /// Put `record` in, in place of any record with its id. Not when
    /// `generated` is in a form this version cannot read ([`Self::other`]):
    /// that is kept as it was, and the set has no record.
    pub fn put(&mut self, record: KeptRecord) {
        if self.other.is_some() {
            return;
        }
        self.entries.retain(|e| e.id() != Some(record.id.as_str()));
        self.entries.push(GeneratedEntry::Record(record));
    }

    /// Add the records of `other` (an imported file's) whose sets have no
    /// record here, then drop the ones that describe none of `annotations`.
    pub fn add_missing(
        &mut self,
        other: KeptRecords,
        annotations: &[crate::annotations::Annotation],
    ) {
        if self.other.is_some() {
            return;
        }
        for entry in other.entries {
            let have = entry
                .id()
                .is_some_and(|id| self.record_for(id, annotations).is_some());
            if !have {
                if let Some(id) = entry.id() {
                    let id = id.to_string();
                    self.remove(&id);
                }
                self.entries.push(entry);
            }
        }
        self.prune(annotations);
    }

    /// Take out the records with id `id`.
    pub fn remove(&mut self, id: &str) {
        self.entries.retain(|e| e.id() != Some(id));
    }

    /// Drop the records that describe none of `annotations`: no annotation
    /// carries their id, or none made at their time does. An entry this
    /// version cannot read stays unless it has an id no annotation carries.
    pub fn prune(&mut self, annotations: &[crate::annotations::Annotation]) {
        self.entries.retain(|e| match e {
            GeneratedEntry::Record(_) => describes(e, annotations),
            GeneratedEntry::Unreadable(_) => match e.id() {
                Some(id) => annotations
                    .iter()
                    .any(|a| auto_value(a).as_deref() == Some(id)),
                None => true,
            },
        });
    }

    /// The records of a merge of two copies whose annotations merged into
    /// `annotations`: for each id, the record that describes the annotations
    /// kept (the side whose run the merge kept); when both or neither do,
    /// the one made later. In order of id, so the result does not depend on
    /// which copy is `a`.
    pub fn merged(
        a: &KeptRecords,
        b: &KeptRecords,
        annotations: &[crate::annotations::Annotation],
    ) -> KeptRecords {
        use std::collections::BTreeMap;
        let text = |e: &GeneratedEntry| yaml_serde::to_string(e).unwrap_or_default();
        let mut by_id: BTreeMap<String, &GeneratedEntry> = BTreeMap::new();
        let mut other: BTreeMap<String, &GeneratedEntry> = BTreeMap::new();
        for e in a.entries.iter().chain(&b.entries) {
            let Some(id) = e.id() else {
                other.insert(text(e), e);
                continue;
            };
            let rank = |x: &GeneratedEntry| {
                (
                    describes(x, annotations),
                    x.made_at().unwrap_or("").to_string(),
                    text(x),
                )
            };
            match by_id.get(id) {
                Some(have) if rank(have) >= rank(e) => {}
                _ => {
                    by_id.insert(id.to_string(), e);
                }
            }
        }
        let other_value = match (&a.other, &b.other) {
            (Some(x), Some(y)) => {
                let t = |v: &Value| yaml_serde::to_string(v).unwrap_or_default();
                Some(if t(x) >= t(y) { x.clone() } else { y.clone() })
            }
            (x, y) => x.clone().or_else(|| y.clone()),
        };
        KeptRecords {
            entries: by_id
                .into_values()
                .chain(other.into_values())
                .cloned()
                .collect(),
            other: other_value,
        }
    }
}

/// The value of an annotation's `auto` tag.
pub fn auto_value(a: &crate::annotations::Annotation) -> Option<String> {
    use oversample_core::annotation_tags::{value_of, AUTO};
    value_of(&a.tags, None, AUTO)
}

/// True when `entry` is the record of some of `annotations`: one carries its
/// id and was made at its time. An entry without a time matches by id.
fn describes(entry: &GeneratedEntry, annotations: &[crate::annotations::Annotation]) -> bool {
    let Some(id) = entry.id() else {
        return false;
    };
    let made_at = entry.made_at().filter(|t| !t.is_empty());
    annotations
        .iter()
        .any(|a| auto_value(a).as_deref() == Some(id) && made_at.is_none_or(|t| t == a.created_at))
}

impl Serialize for KeptRecords {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.other {
            Some(v) => v.serialize(serializer),
            None => self.entries.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for KeptRecords {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(match value {
            Value::Null => KeptRecords::default(),
            Value::Sequence(items) => KeptRecords {
                entries: items
                    .into_iter()
                    .map(|v| {
                        GeneratedEntry::deserialize(v.clone())
                            .unwrap_or(GeneratedEntry::Unreadable(v))
                    })
                    .collect(),
                other: None,
            },
            other => KeptRecords {
                entries: Vec::new(),
                other: Some(other),
            },
        })
    }
}
