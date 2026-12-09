//! Each field of `FileSettings` (the per-file gain, noise and band-pass
//! settings kept on each `LoadedFile`) and the table entry that reads and
//! writes its value in the app. `FileSettings::from_state` reads every field
//! through this list, and `FileSettings::apply_to_state` writes every field
//! through it.
//!
//! Adding a per-file setting to `FileSettings`:
//! 1. Add the field to `FileSettings` or `FilterSettings`, and its start
//!    value to their `Default`.
//! 2. Add its table entry, marked `per_file()`.
//! 3. Add the field to the `every_field!` list at the end of this file. The
//!    build fails until it is there.
//! 4. Add a line for it to [`file_fields`]. The host test
//!    `every_field_is_written` fails until a line writes it. A field read and
//!    written by its own functions instead of one entry, as
//!    `filter.bandpass_mode` is, also needs a case in `table_snapshot` in
//!    `checks.rs`: check 4 fails until it has one.
//!
//! [`file_fields`] is the only list of which entry each field goes through.
//! If two fields of the same type are swapped, each pointed at the other's
//! entry, no check finds it, because saving and restoring both use the
//! swapped entries. A field pointed at an entry that another field already
//! uses fails the host test `no_two_fields_name_the_same_entry`.
//!
//! `apply_to_state` writes every field, also when the app already holds the
//! same value, and also while an Auto switch has the app work the value out:
//! the table's [`apply`](super::apply) leaves those out, but a store field
//! written with an equal value still notifies its subscribers, and the
//! file-switch Effect has always written every field; check 6
//! (`checks/writes.rs`) fails if a field is left out. The lines are in the
//! order the hand-written `apply_to_state` wrote them, so the Effects that
//! read these signals are woken in the same order as before. One pair is
//! written the other way round with HFR on: `gain.db_stash` (the gain with
//! HFR off) before `gain.db`. No Effect tracks `gain.db_stash`, and
//! `gain.mode`, written first, has already notified Effects that track the
//! whole gain store.

use super::{entry, Entry, SettingValue, Value};
use crate::state::store_fields::*;
use crate::state::{AppState, BandpassMode, FileSettings, FilterSettings};
use leptos::prelude::*;
use std::any::TypeId;
use std::sync::OnceLock;

/// One field of `FileSettings` (both band-pass edges for `hear.band_hz`),
/// with how to read and write its value in the app.
pub struct FileField {
    /// The field's name in `FileSettings`, for messages.
    pub field: &'static str,
    /// The table entries the value is read and written through. The PASS
    /// line also reads `hear.hfr` to choose between its two entries.
    pub keys: &'static [&'static str],
    access: Box<dyn FieldAccess>,
}

impl FileField {
    /// Copies the app's value into `fs`.
    pub fn save(&self, state: AppState, fs: &mut FileSettings) {
        self.access.save(state, fs)
    }

    /// Writes the value in `fs` to the app, also when the app holds the same
    /// value.
    pub fn restore(&self, fs: &FileSettings, state: AppState) {
        self.access.restore(fs, state)
    }

    /// The key of the field's entry and the field's value in `fs`, for a
    /// field read and written through one entry. `None` for a field with its
    /// own functions (`filter.enabled`, `filter.bandpass_mode`).
    pub fn entry_value(&self, fs: &FileSettings) -> Option<(&'static str, Value)> {
        self.access.entry_value(fs)
    }
}

trait FieldAccess: Send + Sync {
    fn save(&self, state: AppState, fs: &mut FileSettings);
    fn restore(&self, fs: &FileSettings, state: AppState);
    fn entry_value(&self, fs: &FileSettings) -> Option<(&'static str, Value)>;
    /// Writes a value other than the field's start value into `fs`. For the
    /// host tests.
    #[cfg_attr(not(test), allow(dead_code))]
    fn put_sample(&self, fs: &mut FileSettings);
    /// The type of the field, when its value goes through one entry. For the
    /// host tests.
    #[cfg_attr(not(test), allow(dead_code))]
    fn entry_type(&self) -> Option<(TypeId, &'static Entry)>;
}

/// A field whose value is the value of one table entry.
struct ByEntry<T> {
    entry: &'static Entry,
    get: fn(&FileSettings) -> T,
    set: fn(&mut FileSettings, T),
}

impl<T: SettingValue + Clone> FieldAccess for ByEntry<T> {
    fn save(&self, state: AppState, fs: &mut FileSettings) {
        let v = self.entry.get(state);
        match v.get::<T>() {
            Some(v) => (self.set)(fs, v.clone()),
            None => log::error!(
                "FileSettings: {} gave a {}, the field is a {}",
                self.entry.key,
                v.type_name(),
                std::any::type_name::<T>()
            ),
        }
    }

    fn restore(&self, fs: &FileSettings, state: AppState) {
        if let Err(e) = self.entry.set(state, &Value::new((self.get)(fs))) {
            log::error!("FileSettings: {}: {e}", self.entry.key);
        }
    }

    fn entry_value(&self, fs: &FileSettings) -> Option<(&'static str, Value)> {
        Some((self.entry.key, Value::new((self.get)(fs))))
    }

    fn put_sample(&self, fs: &mut FileSettings) {
        if let Some(v) = self.entry.sample_value().get::<T>() {
            (self.set)(fs, v.clone());
        }
    }

    fn entry_type(&self) -> Option<(TypeId, &'static Entry)> {
        Some((TypeId::of::<T>(), self.entry))
    }
}

/// A field read and written by its own functions.
struct Own<T> {
    read: fn(AppState) -> T,
    write: fn(AppState, T),
    get: fn(&FileSettings) -> T,
    set: fn(&mut FileSettings, T),
    /// For the host tests.
    #[cfg_attr(not(test), allow(dead_code))]
    sample: fn() -> T,
}

impl<T: Send + Sync + 'static> FieldAccess for Own<T> {
    fn save(&self, state: AppState, fs: &mut FileSettings) {
        (self.set)(fs, (self.read)(state))
    }

    fn restore(&self, fs: &FileSettings, state: AppState) {
        (self.write)(state, (self.get)(fs))
    }

    fn entry_value(&self, _: &FileSettings) -> Option<(&'static str, Value)> {
        None
    }

    fn put_sample(&self, fs: &mut FileSettings) {
        (self.set)(fs, (self.sample)())
    }

    fn entry_type(&self) -> Option<(TypeId, &'static Entry)> {
        None
    }
}

fn table_entry(key: &str) -> &'static Entry {
    entry(key).unwrap_or_else(|| panic!("FileSettings: no table entry {key}"))
}

fn by_entry<T: SettingValue + Clone>(
    field: &'static str,
    keys: &'static [&'static str],
    get: fn(&FileSettings) -> T,
    set: fn(&mut FileSettings, T),
) -> FileField {
    FileField {
        field,
        keys,
        access: Box::new(ByEntry {
            entry: table_entry(keys[0]),
            get,
            set,
        }),
    }
}

/// `field!(filter.db_below => "hear.eq.below_db")`: the field
/// `filter.db_below` holds the value of the entry `hear.eq.below_db`.
macro_rules! field {
    ($($path:ident).+ => $key:literal) => {
        by_entry(
            stringify!($($path).+),
            &[$key],
            |fs: &FileSettings| fs.$($path).+.clone(),
            |fs: &mut FileSettings, v| fs.$($path).+ = v,
        )
    };
}

/// Reads entry `key` as a `T`.
fn read<T: Clone + 'static>(key: &str, state: AppState) -> Option<T> {
    let v = table_entry(key).get(state);
    let out = v.get::<T>().cloned();
    if out.is_none() {
        log::error!("FileSettings: {key} gave a {}", v.type_name());
    }
    out
}

fn write<T: SettingValue>(key: &str, state: AppState, v: T) {
    if let Err(e) = table_entry(key).set(state, &Value::new(v)) {
        log::error!("FileSettings: {key}: {e}");
    }
}

fn hfr_on(state: AppState) -> bool {
    read::<bool>("hear.hfr", state).unwrap_or(false)
}

/// The file's own PASS. With HFR off it is PASS (`hear.band_pass`). With
/// HFR on, PASS is the one HFR set, and the file's own is the PASS that HFR
/// returns to (`hear.band_pass_saved`), Off when none is saved.
fn user_pass(state: AppState) -> BandpassMode {
    let pass = if hfr_on(state) {
        read::<Option<BandpassMode>>("hear.band_pass_saved", state).flatten()
    } else {
        read::<BandpassMode>("hear.band_pass", state)
    };
    pass.unwrap_or(BandpassMode::Off)
}

/// Writes the file's own PASS: with HFR on, as the PASS that HFR returns
/// to, and PASS stays as HFR set it.
fn set_user_pass(state: AppState, mode: BandpassMode) {
    if hfr_on(state) {
        write("hear.band_pass_saved", state, Some(mode));
    } else {
        write("hear.band_pass", state, mode);
    }
}

fn build() -> Vec<FileField> {
    vec![
        field!(gain_mode => "hear.gain.mode"),
        // The gain entries name the gain by HFR state, as `FileSettings`
        // keeps it, whichever of `gain.db` and `gain.db_stash` holds it now.
        field!(gain_db => "hear.gain.db_hfr_off"),
        field!(gain_db_stash => "hear.gain.db_hfr_on"),
        field!(notch_enabled => "hear.noise.notch"),
        field!(notch_bands => "hear.noise.notch_bands"),
        field!(notch_profile_name => "hear.noise.profile_name"),
        field!(noise_reduce_enabled => "hear.noise.reduction"),
        field!(noise_reduce_strength => "hear.noise.reduction_strength"),
        field!(noise_reduce_floor => "hear.noise.floor"),
        // No table entry: Effect D works `filter.enabled` out from PASS, the
        // mode and the HFR band. `FileSettings` has always kept it.
        FileField {
            field: "filter.enabled",
            keys: &[],
            access: Box::new(Own {
                read: |s| s.filter.enabled().get_untracked(),
                write: |s, v| s.filter.enabled().set(v),
                get: |fs| fs.filter.enabled,
                set: |fs, v| fs.filter.enabled = v,
                sample: || true,
            }),
        },
        field!(filter.band_mode => "hear.eq.bands"),
        by_entry(
            "filter.freq_low, filter.freq_high",
            &["hear.band_hz"],
            |fs| (fs.filter.freq_low, fs.filter.freq_high),
            |fs, (lo, hi)| {
                fs.filter.freq_low = lo;
                fs.filter.freq_high = hi;
            },
        ),
        field!(filter.db_below => "hear.eq.below_db"),
        field!(filter.db_selected => "hear.eq.band_db"),
        field!(filter.db_harmonics => "hear.eq.harmonics_db"),
        field!(filter.db_above => "hear.eq.above_db"),
        field!(filter.quality => "hear.band_pass_quality"),
        field!(filter.bandpass_range => "hear.band_pass_follows"),
        FileField {
            field: "filter.bandpass_mode",
            keys: &["hear.band_pass", "hear.band_pass_saved"],
            access: Box::new(Own {
                read: user_pass,
                write: set_user_pass,
                get: |fs| fs.filter.bandpass_mode,
                set: |fs, v| fs.filter.bandpass_mode = v,
                sample: || BandpassMode::On,
            }),
        },
    ]
}

/// Every field of `FileSettings`, in the order `apply_to_state` writes them.
pub fn file_fields() -> &'static [FileField] {
    static FIELDS: OnceLock<Vec<FileField>> = OnceLock::new();
    FIELDS.get_or_init(build)
}

/// The app's values of every field of `FileSettings`.
pub fn read_all(state: AppState) -> FileSettings {
    let mut fs = FileSettings::default();
    for f in file_fields() {
        f.save(state, &mut fs);
    }
    fs
}

/// Writes every field of `fs` to the app.
pub fn write_all(fs: &FileSettings, state: AppState) {
    for f in file_fields() {
        f.restore(fs, state);
    }
}

/// Per-file table entries whose values are kept somewhere other than
/// `FileSettings`, and where.
pub const KEPT_ELSEWHERE: &[(&str, &str)] = &[
    ("hear.hfr_band_hz", "PerFileScope.focus"),
    (
        "view.freq_range_hz",
        "LoadedFile.min_display_freq and max_display_freq",
    ),
    ("view.scroll_secs", "PerFileScope.view"),
    ("play.selection", "PerFileScope.selection"),
];

/// Lists every field of `FileSettings` and `FilterSettings` by name and
/// makes [`FIELD_NAMES`] and [`differences`] from the list. The
/// destructuring in `differences` names every field and has no `..`, so a
/// field added to either struct stops the build until it is in the list.
macro_rules! every_field {
    (FileSettings { $($top:ident),* $(,)? } FilterSettings { $($flt:ident),* $(,)? }) => {
        /// Every field of `FileSettings`, with `filter.` before the fields of
        /// `FilterSettings`.
        pub const FIELD_NAMES: &[&str] = &[
            $(stringify!($top),)*
            $(concat!("filter.", stringify!($flt)),)*
        ];

        /// The fields in which `a` and `b` differ, one line each:
        /// "name: value in a and value in b".
        pub fn differences(a: &FileSettings, b: &FileSettings) -> Vec<String> {
            let FileSettings { $($top: _,)* filter: FilterSettings { $($flt: _,)* } } = a;
            let mut out = Vec::new();
            $(
                if a.$top != b.$top {
                    out.push(format!("{}: {:?} and {:?}", stringify!($top), a.$top, b.$top));
                }
            )*
            $(
                if a.filter.$flt != b.filter.$flt {
                    out.push(format!(
                        "filter.{}: {:?} and {:?}",
                        stringify!($flt),
                        a.filter.$flt,
                        b.filter.$flt
                    ));
                }
            )*
            out
        }
    };
}

every_field!(
    FileSettings {
        gain_mode,
        gain_db,
        gain_db_stash,
        notch_enabled,
        notch_bands,
        notch_profile_name,
        noise_reduce_enabled,
        noise_reduce_strength,
        noise_reduce_floor,
    }
    FilterSettings {
        enabled,
        band_mode,
        freq_low,
        freq_high,
        db_below,
        db_selected,
        db_harmonics,
        db_above,
        quality,
        bandpass_range,
        bandpass_mode,
    }
);

#[cfg(test)]
mod tests {
    use super::super::{table, Scope};
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_field_is_written() {
        let start = FileSettings::default();
        let mut filled = FileSettings::default();
        for f in file_fields() {
            f.access.put_sample(&mut filled);
        }
        let changed: Vec<&str> = differences(&start, &filled)
            .iter()
            .map(|d| {
                FIELD_NAMES
                    .iter()
                    .find(|n| d.starts_with(&format!("{n}:")))
                    .copied()
            })
            .map(|n| n.expect("a line of differences names a field"))
            .collect();
        for name in FIELD_NAMES {
            assert!(
                changed.contains(name),
                "FileSettings.{name}: no line of file_fields writes it"
            );
        }
    }

    /// A line pointed at the wrong entry of the same type usually names an
    /// entry that another line already names.
    #[test]
    fn no_two_fields_name_the_same_entry() {
        let mut named: Vec<(&str, &str)> = Vec::new();
        for f in file_fields() {
            for key in f.keys {
                if let Some((other, _)) = named.iter().find(|(_, k)| k == key) {
                    panic!("{} and {other} both name the entry {key}", f.field);
                }
                named.push((f.field, key));
            }
        }
    }

    #[test]
    fn fields_have_the_type_of_their_entry() {
        for f in file_fields() {
            for key in f.keys {
                assert!(entry(key).is_some(), "{}: no table entry {key}", f.field);
            }
            if let Some((ty, e)) = f.access.entry_type() {
                assert_eq!(
                    ty,
                    e.value_type(),
                    "{}: the entry {} is a {}",
                    f.field,
                    e.key,
                    e.value_type_name()
                );
                assert_eq!(
                    e.scope,
                    Scope::PerFile,
                    "{}: {} is not per file",
                    f.field,
                    e.key
                );
            }
        }
    }

    /// `RateChange::file_settings` names the fields it converts. This
    /// checks its list against the entries' units: it converts each field
    /// whose entry is in the recording's Hz or seconds (with PASS Locked,
    /// the only case in which the band-pass edges are converted), and no
    /// other field.
    #[test]
    fn rate_change_converts_the_fields_in_recording_units() {
        let mut fs = FileSettings::default();
        for f in file_fields() {
            f.access.put_sample(&mut fs);
        }
        assert_eq!(
            fs.filter.bandpass_range,
            crate::state::BandpassRange::Locked
        );
        let mut converted = fs.clone();
        crate::te_correction::RateChange::new(1_000, 10_000).file_settings(&mut converted);
        let changed = differences(&fs, &converted);
        for f in file_fields() {
            let first = f.field.split(", ").next().unwrap_or(f.field);
            let is_changed = changed.iter().any(|d| d.starts_with(&format!("{first}:")));
            let in_recording_units = f
                .access
                .entry_type()
                .is_some_and(|(_, e)| e.unit.is_recording());
            assert_eq!(
                is_changed, in_recording_units,
                "{}: converted {is_changed}, in the recording's units {in_recording_units}",
                f.field
            );
        }
    }

    #[test]
    fn every_per_file_entry_is_kept_somewhere() {
        let named: HashSet<&str> = file_fields()
            .iter()
            .flat_map(|f| f.keys.iter().copied())
            .chain(KEPT_ELSEWHERE.iter().map(|(k, _)| *k))
            .collect();
        for e in table().iter().filter(|e| e.scope == Scope::PerFile) {
            assert!(
                named.contains(e.key),
                "{} is per file, but neither FileSettings nor KEPT_ELSEWHERE names it",
                e.key
            );
        }
        for (key, _) in KEPT_ELSEWHERE {
            assert!(entry(key).is_some(), "KEPT_ELSEWHERE: no table entry {key}");
        }
    }
}
