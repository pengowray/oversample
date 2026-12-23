//! Scenes: named sets of display and listening settings, kept in a
//! recording's `.batm` file (`docs/scenes-format-draft.md`, section 10).
//!
//! ```yaml
//! scenes:
//! - id: 7f3a9c21
//!   name: Two species
//!   modified_at: 2026-12-23T08:10:00.000Z
//!   show:
//!     freq_hz: [15000, 60000]
//!     time_secs: [1.2, 2.4]
//!   hear: {mode: heterodyne, hfr: true}
//!   range: [1.5, 1.9]
//! open_with: 7f3a9c21
//! ```
//!
//! - This file: the data as it is in the file, and changes to it.
//! - [`keys`]: every key of `show` and `hear`, with how it is written and
//!   read. [`defaults`]: the values of keys a scene does not state.
//! - [`codec`]: settings to a scene's keys and back.
//! - [`apply`]: opening and closing a scene. [`edit`]: saving, renaming and
//!   deleting. [`watch`]: finding changes, `open_with`, following Undo.
//! - [`stored`]: settings kept in localStorage stay as they were while a
//!   scene is open.
//!
//! `show` and `hear` are kept as the YAML that was read, so a key or value
//! this version does not know is still there after a save.

pub mod apply;
pub mod checks;
pub mod codec;
mod defaults;
pub mod edit;
pub mod keys;
pub mod stored;
#[cfg(test)]
mod tests;
pub mod watch;

use crate::te_correction::RateChange;
use crate::unknown_fields::{keep_unknown_fields, UnknownFields};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use yaml_serde::{Mapping, Value};

/// Most scenes in one file that the app lists, and most it makes.
pub const MAX_SCENES: usize = 200;
/// Longest name of a scene, in characters.
pub const MAX_NAME: usize = 100;

/// One scene. See the module notes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct Scene {
    /// Never changes. `open_with` and a merge refer to it.
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// When the scene was last changed (ISO 8601). A merge keeps the later
    /// of two changed copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Mapping::is_empty",
        deserialize_with = "block"
    )]
    pub show: Mapping,
    #[serde(
        default,
        skip_serializing_if = "Mapping::is_empty",
        deserialize_with = "block"
    )]
    pub hear: Mapping,
    /// `whole`, or `[start, end]` in seconds of the recording.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub range: Value,
    /// Keys this version of the app does not know, written back on save.
    #[serde(flatten, skip_deserializing)]
    pub unknown: UnknownFields,
}

keep_unknown_fields!(Scene);

/// A block of keys. `show:` with nothing after it is an empty block.
fn block<'de, D: Deserializer<'de>>(d: D) -> Result<Mapping, D::Error> {
    Ok(Option::<Mapping>::deserialize(d)?.unwrap_or_default())
}

impl Scene {
    /// Its name as listed: the file can come from another program, so it can
    /// be missing, long or have line breaks.
    pub fn shown_name(&self) -> String {
        match tidy_name(&self.name) {
            name if name.is_empty() => "Scene".to_string(),
            name => name,
        }
    }

    pub fn range_secs(&self) -> Option<(f64, f64)> {
        let (a, b) = codec::pair(&self.range).ok()?;
        let (a, b) = (a.as_f64()?, b.as_f64()?);
        (a.is_finite() && b.is_finite() && b > a).then_some((a, b))
    }

    /// The seconds in view, as saved.
    pub fn time_secs(&self) -> Option<(f64, f64)> {
        let (a, b) = codec::pair(self.show.get("time_secs")?).ok()?;
        let (a, b) = (a.as_f64()?, b.as_f64()?);
        (a.is_finite() && b.is_finite() && b > a).then_some((a, b))
    }

    /// Sets the seconds in view and the selected range.
    pub fn set_position(&mut self, time: Option<(f64, f64)>, range: Option<(f64, f64)>) {
        let list = |(a, b)| Value::Sequence(vec![codec::num(a), codec::num(b)]);
        if let Some(t) = time {
            self.show.insert(Value::from("time_secs"), list(t));
        }
        self.range = range.map_or_else(|| Value::from("whole"), list);
    }

    /// Converts its Hz and seconds to another reading rate.
    pub fn convert(&mut self, rc: RateChange) {
        codec::convert(&mut self.show, &mut self.hear, rc);
        codec::convert_secs(&mut self.range, rc);
    }
}

/// A name as saved: one line, no spaces at the ends, at most [`MAX_NAME`]
/// characters.
pub fn tidy_name(name: &str) -> String {
    let line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cut: String = line.trim().chars().take(MAX_NAME).collect();
    cut.trim_end().to_string()
}

/// One entry of `scenes`: a scene, or anything else, kept as it was read.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneEntry {
    Scene(Scene),
    /// An entry this version cannot read as a scene: no `id`, or a `show`
    /// that is not a block.
    Unreadable(Value),
}

impl SceneEntry {
    pub fn id(&self) -> Option<&str> {
        match self {
            SceneEntry::Scene(s) => Some(&s.id),
            SceneEntry::Unreadable(v) => v.get("id").and_then(Value::as_str),
        }
    }

    pub fn modified_at(&self) -> Option<&str> {
        match self {
            SceneEntry::Scene(s) => s.modified_at.as_deref(),
            SceneEntry::Unreadable(v) => v.get("modified_at").and_then(Value::as_str),
        }
    }
}

impl Serialize for SceneEntry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            SceneEntry::Scene(s) => Serialize::serialize(s, serializer),
            SceneEntry::Unreadable(v) => v.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for SceneEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(match <Scene as Deserialize>::deserialize(value.clone()) {
            Ok(s) => SceneEntry::Scene(s),
            Err(e) => {
                log::warn!("A scene was not read: {e}");
                SceneEntry::Unreadable(value)
            }
        })
    }
}

/// Reads `open_with`. A value that is not text is no scene's id.
pub fn read_open_with<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<Value>::deserialize(d)?.and_then(|v| v.as_str().map(str::to_string)))
}

/// The `scenes` list of an annotation set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scenes {
    pub entries: Vec<SceneEntry>,
    /// A `scenes` value that is not a list, kept as it was read and written
    /// back in place of `entries`.
    pub other: Option<Value>,
}

impl Scenes {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.other.is_none()
    }

    /// The scenes the app lists, in the file's order.
    pub fn list(&self) -> impl Iterator<Item = &Scene> {
        self.entries
            .iter()
            .filter_map(|e| match e {
                SceneEntry::Scene(s) => Some(s),
                SceneEntry::Unreadable(_) => None,
            })
            .take(MAX_SCENES)
    }

    pub fn get(&self, id: &str) -> Option<&Scene> {
        self.list().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Scene> {
        self.entries.iter_mut().find_map(|e| match e {
            SceneEntry::Scene(s) if s.id == id => Some(s),
            _ => None,
        })
    }

    /// Whether another scene can be saved. Not when the file is full, or its
    /// `scenes` is in a form this version cannot read.
    pub fn has_room(&self) -> bool {
        self.other.is_none() && self.entries.len() < MAX_SCENES
    }

    /// Adds `scene` at `at`, or at the end.
    pub fn add(&mut self, scene: Scene, at: Option<usize>) {
        let at = at.unwrap_or(usize::MAX).min(self.entries.len());
        self.entries.insert(at, SceneEntry::Scene(scene));
    }

    /// Takes the scene `id` out. Gives it back with its place in the list.
    pub fn remove(&mut self, id: &str) -> Option<(usize, Scene)> {
        let at = self
            .entries
            .iter()
            .position(|e| matches!(e, SceneEntry::Scene(s) if s.id == id))?;
        match self.entries.remove(at) {
            SceneEntry::Scene(s) => Some((at, s)),
            SceneEntry::Unreadable(_) => None,
        }
    }

    /// "Scene 1", or the next number that no scene has.
    pub fn next_name(&self) -> String {
        (1..)
            .map(|n| format!("Scene {n}"))
            .find(|name| self.list().all(|s| s.shown_name() != *name))
            .unwrap_or_default()
    }

    /// Adds the scenes of `other` (an imported file's) whose id is not here.
    pub fn add_missing(&mut self, other: Scenes) {
        if self.other.is_some() {
            return;
        }
        for entry in other.entries {
            let have = entry
                .id()
                .is_some_and(|id| self.entries.iter().any(|e| e.id() == Some(id)));
            if !have {
                self.entries.push(entry);
            }
        }
        if self.entries.is_empty() {
            self.other = other.other;
        }
    }

    pub fn convert(&mut self, rc: RateChange) {
        for entry in &mut self.entries {
            if let SceneEntry::Scene(s) = entry {
                s.convert(rc);
            }
        }
    }
}

impl Serialize for Scenes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.other {
            Some(v) => v.serialize(serializer),
            None => self.entries.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Scenes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let mut out = Scenes::default();
        match value {
            Value::Null => {}
            Value::Sequence(items) => {
                for item in items {
                    let entry = SceneEntry::deserialize(item).map_err(serde::de::Error::custom)?;
                    out.entries.push(entry);
                }
            }
            other => out.other = Some(other),
        }
        Ok(out)
    }
}
