//! Ways to write and read the common kinds of value.

use super::{Control, Field};
use crate::scenes::codec::{num, num32, number, read};
use crate::setting_table::{Snapshot, Value as Setting};
use std::fmt::Debug;
use yaml_serde::Value as Yaml;

impl Field {
    pub(super) fn hz(mut self) -> Self {
        self.recording_hz = true;
        self
    }

    /// The key applies only while `when` is true of the settings: it is
    /// written then, and read then. A value read at another time stays in
    /// the file and does nothing.
    pub(super) fn when(mut self, when: fn(&Snapshot) -> bool) -> Self {
        let (write, read) = (self.write, self.read);
        self.write = Box::new(move |s, rec| when(s).then(|| write(s, rec)).flatten());
        self.read = Box::new(move |y, s| if when(s) { read(y, s) } else { Ok(()) });
        self
    }
}

pub(super) fn field(
    path: &'static str,
    entries: &[&'static str],
    control: Option<Control>,
    write: impl Fn(&Snapshot) -> Option<Yaml> + Send + Sync + 'static,
    read: impl Fn(&Yaml, &mut Snapshot) -> Result<(), String> + Send + Sync + 'static,
) -> Field {
    Field {
        path,
        entries: entries.to_vec(),
        control,
        recording_hz: false,
        write: Box::new(move |s, _| write(s)),
        read: Box::new(read),
    }
}

pub(super) fn set<T: crate::setting_table::SettingValue>(
    snap: &mut Snapshot,
    key: &'static str,
    v: T,
) {
    snap.insert(key, Setting::new(v));
}

fn boolean(y: &Yaml) -> Result<bool, String> {
    y.as_bool().ok_or_else(|| "not true or false".into())
}

pub(super) fn switch(path: &'static str, key: &'static str, control: Option<Control>) -> Field {
    field(
        path,
        &[key],
        control,
        move |s| Some(Yaml::from(read::<bool>(s, key))),
        move |y, s| {
            set(s, key, boolean(y)?);
            Ok(())
        },
    )
}

pub(super) fn float(
    path: &'static str,
    key: &'static str,
    control: Option<Control>,
    range: (f64, f64),
) -> Field {
    field(
        path,
        &[key],
        control,
        move |s| Some(num(read::<f64>(s, key))),
        move |y, s| {
            set(s, key, number(y, range.0, range.1)?);
            Ok(())
        },
    )
}

pub(super) fn float32(
    path: &'static str,
    key: &'static str,
    control: Option<Control>,
    range: (f64, f64),
) -> Field {
    field(
        path,
        &[key],
        control,
        move |s| Some(num32(read::<f32>(s, key))),
        move |y, s| {
            set(s, key, number(y, range.0, range.1)? as f32);
            Ok(())
        },
    )
}

/// `auto`, or what `value` writes and reads. `auto_key` is the setting's Auto
/// switch.
pub(super) fn or_auto(auto_key: &'static str, value: Field) -> Field {
    let Field {
        path,
        mut entries,
        control,
        recording_hz,
        write,
        read: read_value,
    } = value;
    entries.push(auto_key);
    Field {
        path,
        entries,
        control,
        recording_hz,
        write: Box::new(move |s, rec| {
            if read::<bool>(s, auto_key) {
                Some(Yaml::from("auto"))
            } else {
                write(s, rec)
            }
        }),
        read: Box::new(move |y, s| {
            let auto = y.as_str() == Some("auto");
            if !auto {
                read_value(y, s)?;
            }
            set(s, auto_key, auto);
            Ok(())
        }),
    }
}

/// One of a fixed list of words.
pub(super) fn choice<T>(
    path: &'static str,
    key: &'static str,
    control: Option<Control>,
    names: &'static [(T, &'static str)],
) -> Field
where
    T: Copy + PartialEq + Debug + Send + Sync + 'static,
{
    field(
        path,
        &[key],
        control,
        move |s| name_of(names, &read::<T>(s, key)),
        move |y, s| {
            set(s, key, from_name(names, y)?);
            Ok(())
        },
    )
}

/// The word for `v`. `None` for a value the format has no word for: the key
/// is then left out.
pub(super) fn name_of<T: PartialEq>(names: &[(T, &'static str)], v: &T) -> Option<Yaml> {
    let (_, name) = names.iter().find(|(x, _)| x == v)?;
    Some(Yaml::from(*name))
}

pub(super) fn from_name<T: Copy>(names: &[(T, &'static str)], y: &Yaml) -> Result<T, String> {
    let text = y.as_str().ok_or("not a word")?;
    names
        .iter()
        .find(|(_, name)| *name == text)
        .map(|(v, _)| *v)
        .ok_or_else(|| format!("{:?} is not a value this version knows", short(text)))
}

/// The start of a text from a file, for a log line.
pub(super) fn short(text: &str) -> String {
    text.chars().take(40).collect()
}
