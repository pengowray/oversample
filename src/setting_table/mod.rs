//! One table of the app's display and playback settings, and two functions
//! built on it: [`snapshot`] reads a chosen set of settings, and [`apply`]
//! writes a snapshot back, in the order that `docs/settings-inventory.md`
//! section 5.1 gives, writing a setting only when its value differs.
//!
//! Each [`Entry`] says how to read and write one setting, its value when the
//! app starts, a second valid value for tests, whether it is kept per file or
//! for the whole app, where it is kept, its unit, and its place in the apply
//! order. The rows follow the inventory's sections 2.1 to 2.10; each group of
//! the inventory has its own file here.
//!
//! The keys (`view.colormap`, `hear.het.carrier_hz`) are internal working
//! names. They are not a file format: the scenes draft
//! (`docs/scenes-format-draft.md`) has not settled its key names, and no file
//! is written with these.
//!
//! Values are kept as [`Value`], a boxed [`SettingValue`]: any type that is
//! `Clone + PartialEq + Debug`. The table does not serialize anything, so the
//! names of enum values stay out of it until the file format is decided.
//!
//! `FileSettings::from_state` and `apply_to_state` read and write the
//! per-file gain, noise and band-pass settings through the entries
//! ([`file_fields`]); they do not use [`apply`], which leaves out equal
//! values and values whose Auto is on. The file-switch Effect, the
//! time-expansion correction, `track_replay_params` and the Reset buttons
//! keep their own lists; [`checks`] compares the table with them.

pub mod checks;
mod corrections;
mod export;
pub mod file_fields;
mod hear_band;
mod hear_gain;
mod hear_mode;
mod hear_noise;
mod listing;
mod overlays;
mod play;
mod view;

pub use listing::{listings, Listed, Listing, LEFT_OUT_ELSEWHERE};

use crate::state::AppState;
use std::any::{Any, TypeId};
use std::fmt::Debug;
use std::sync::OnceLock;

/// A setting's value with its type erased. Implemented for every type that is
/// `Clone + PartialEq + Debug + 'static`.
pub trait SettingValue: Any + Debug {
    fn clone_box(&self) -> Box<dyn SettingValue>;
    /// True when `other` has the same type and an equal value.
    fn eq_dyn(&self, other: &dyn SettingValue) -> bool;
    fn as_any(&self) -> &dyn Any;
    /// The Rust type name, for messages.
    fn type_name(&self) -> &'static str;
}

impl<T: Any + Clone + PartialEq + Debug> SettingValue for T {
    fn clone_box(&self) -> Box<dyn SettingValue> {
        Box::new(self.clone())
    }

    fn eq_dyn(&self, other: &dyn SettingValue) -> bool {
        other.as_any().downcast_ref::<T>() == Some(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn type_name(&self) -> &'static str {
        std::any::type_name::<T>()
    }
}

/// One setting's value. Compares equal only to a value of the same type.
pub struct Value(Box<dyn SettingValue>);

impl Value {
    pub fn new<T: SettingValue>(v: T) -> Self {
        // A `Value` is itself `Clone + PartialEq + Debug`; boxing one inside
        // another would make every comparison with the plain value fail.
        debug_assert!(TypeId::of::<T>() != TypeId::of::<Value>());
        Value(Box::new(v))
    }

    /// The value as `T`, or `None` when it has another type.
    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.0.as_any().downcast_ref::<T>()
    }

    pub fn type_id(&self) -> TypeId {
        self.0.as_any().type_id()
    }

    pub fn type_name(&self) -> &'static str {
        self.0.type_name()
    }
}

impl Clone for Value {
    fn clone(&self) -> Self {
        Value(self.0.clone_box())
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_dyn(other.0.as_ref())
    }
}

impl Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// The inventory's groups (`docs/settings-inventory.md` sections 2.1 to 2.10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// 2.1
    View,
    /// 2.2
    Overlays,
    /// 2.3
    HearMode,
    /// 2.4
    HearBand,
    /// 2.5
    HearGain,
    /// 2.6
    HearNoise,
    /// 2.7
    HearChannels,
    /// 2.8
    PlayRange,
    /// 2.9
    Export,
    /// 2.10
    Corrections,
}

/// Whether each file has its own value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Each loaded file has its own value: the file-switch Effect saves the
    /// open file's value and restores the next file's.
    PerFile,
    /// One value for every file.
    AppWide,
}

/// Where the value is kept between sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// Only in memory: lost on reload.
    Memory,
    /// In localStorage under this key. The app's own controls write it there;
    /// the table's `set` writes only the value in memory.
    LocalStorage(&'static str),
    /// In the recording's `.batm` file.
    Batm,
}

/// The unit of a value, which decides how a time-expansion correction should
/// change it (inventory 4.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Hz of the recording: multiplied by the factor of a time-expansion
    /// correction.
    RecordingHz,
    /// Seconds of the recording: divided by the factor.
    RecordingSecs,
    /// A time range with an optional frequency range (the selection).
    RecordingTimeAndHz,
    /// Hz of the sound heard: a correction leaves it.
    HeardHz,
    /// Depends on the screen or the canvas (zoom, 3D tilt, playhead position).
    Screen,
    /// Decibels.
    Db,
    /// A choice, a switch, a factor or a count.
    NoUnit,
}

impl Unit {
    /// True for the units a time-expansion correction should convert.
    pub fn is_recording(self) -> bool {
        matches!(
            self,
            Unit::RecordingHz | Unit::RecordingSecs | Unit::RecordingTimeAndHz
        )
    }
}

/// Where an entry goes in the apply order. Follows
/// `docs/settings-inventory.md` section 5.1; the numbers below are its steps.
/// Steps 1 (open the file) and 2 (close the mode popup) write no setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Step 3: the channels. Auto gain's peak and the detection results shown
    /// are kept per channel choice.
    Channels,
    /// Step 4: annotation visibility and the time selection. Hiding
    /// annotations clears the annotation selection, which can pop an
    /// annotation band off the HFR band.
    Selections,
    /// Step 5: the HFR band.
    HfrBand,
    /// Step 5: HFR on or off, after the band. `toggle_hfr` also sets the
    /// mode, PASS and the two gains, which later stages write again.
    Hfr,
    /// Step 5: the mode and PASS the focus stack keeps for the next HFR
    /// switch. After HFR, because `toggle_hfr` writes them.
    HfrSaved,
    /// Step 6: the Auto switches of HET, TE and PS.
    ModeAuto,
    /// Step 6: the values those Auto switches govern, and the other values
    /// of each mode.
    ModeValue,
    /// Step 7: the playback mode.
    Mode,
    /// Step 8: the pitch shift and time expansion added to each mode.
    AfterMode,
    /// Step 9: PASS mode and Follow or Locked.
    PassMode,
    /// Step 9: the band-pass and EQ values, which Effect D rewrites in Auto.
    PassValue,
    /// Step 10: the gain mode.
    GainMode,
    /// Step 10: the gain values, after HFR (inventory 4.5).
    GainValue,
    /// Step 11: the noise switches and strength.
    Noise,
    /// Step 12: the main view.
    MainView,
    /// Step 12: the vertical frequency range.
    FreqRange,
    /// Step 12: zoom.
    Zoom,
    /// Step 12: scroll, after zoom: an Effect clamps the scroll for the zoom.
    Scroll,
    /// Step 13: XForm on or off, before its rows.
    XformOn,
    /// Step 13: the XForm rows. Before the picture's levels, because the
    /// XForm Gain row set to Off holds the spectrogram's Gain at 0.
    Xform,
    /// Step 13: the picture's Auto switches.
    PictureAuto,
    /// Step 13: colours, levels, FFT and the options of each view.
    Picture,
    /// Step 14: the other overlays.
    Overlays,
    /// Not in 5.1: export choices, transport, hint switches and corrections.
    /// No other setting depends on them.
    Other,
}

/// Whether the inventory proposes the setting for a scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The inventory proposes a scene key for it.
    Setting,
    /// A setting the inventory leaves out of scenes: how the app reacts,
    /// hints, live input, recording data.
    OutsideScenes,
    /// Not a setting by itself, but restored with one so that applying a
    /// snapshot puts the app back exactly: the gain for the other HFR state,
    /// the mode and PASS the focus stack keeps for the next HFR switch.
    Companion,
}

/// An Auto switch, or another setting, that makes the app work this entry's
/// value out by itself (inventory 4.2).
#[derive(Clone, Copy)]
pub struct Governor {
    /// Keys of the entries that decide it. They come earlier in the apply
    /// order.
    pub by: &'static [&'static str],
    /// True while the app works the value out: `apply` does not write it,
    /// and snapshots are compared without it.
    pub active: fn(AppState) -> bool,
    /// Sets the entries in `by` so that the value can be set by hand. Used by
    /// the checks.
    pub release: fn(AppState),
}

/// Reads, writes and gives the values of one entry, with the type erased.
trait Access: Send + Sync {
    fn get(&self, state: AppState) -> Value;
    /// Writes `v`. Fails when `v` has another type.
    fn set(&self, state: AppState, v: &Value) -> Result<(), String>;
    fn default_value(&self) -> Value;
    fn sample_value(&self) -> Value;
    /// Not named `type_id`: on a `Box<dyn Access>` that name would call
    /// `Any::type_id` of the box.
    fn value_type_id(&self) -> TypeId;
    fn type_name(&self) -> &'static str;
}

/// How to read and write one setting of type `T`, its value when the app
/// starts (`default`) and a second valid value for the checks (`sample`).
pub struct Typed<T> {
    pub get: fn(AppState) -> T,
    pub set: fn(AppState, T),
    pub default: fn() -> T,
    pub sample: fn() -> T,
}

impl<T: SettingValue + Clone> Access for Typed<T> {
    fn get(&self, state: AppState) -> Value {
        Value::new((self.get)(state))
    }

    fn set(&self, state: AppState, v: &Value) -> Result<(), String> {
        let Some(v) = v.get::<T>() else {
            return Err(format!(
                "value of type {} for a setting of type {}",
                v.type_name(),
                std::any::type_name::<T>()
            ));
        };
        (self.set)(state, v.clone());
        Ok(())
    }

    fn default_value(&self) -> Value {
        Value::new((self.default)())
    }

    fn sample_value(&self) -> Value {
        Value::new((self.sample)())
    }

    fn value_type_id(&self) -> TypeId {
        TypeId::of::<T>()
    }

    fn type_name(&self) -> &'static str {
        std::any::type_name::<T>()
    }
}

/// A store field read with `get_untracked` and written with `set`, as
/// [`Typed`]. `plain!(spect.gamma, 1.0, 1.5)` reads and writes
/// `state.spect.gamma()`, starts at 1.0 and has 1.5 as its sample.
macro_rules! plain {
    ($group:ident . $field:ident, $default:expr, $sample:expr) => {
        $crate::setting_table::Typed {
            get: |s: $crate::state::AppState| s.$group.$field().get_untracked(),
            set: |s: $crate::state::AppState, v| s.$group.$field().set(v),
            default: || $default,
            sample: || $sample,
        }
    };
}
pub(crate) use plain;

/// One setting.
pub struct Entry {
    /// Working name, unique in the table. Not a file format.
    pub key: &'static str,
    /// The name on screen, from the inventory.
    pub label: &'static str,
    pub group: Group,
    pub scope: Scope,
    pub kept: Kept,
    pub unit: Unit,
    pub stage: Stage,
    pub role: Role,
    pub governor: Option<Governor>,
    /// Why the value the app starts with can differ from `default`, when it
    /// can.
    pub start_differs: Option<&'static str>,
    access: Box<dyn Access>,
}

impl Entry {
    /// An app-wide setting kept in memory, with no unit and the role
    /// [`Role::Setting`]. The builder methods below change those.
    pub fn new<T: SettingValue + Clone>(
        key: &'static str,
        label: &'static str,
        stage: Stage,
        typed: Typed<T>,
    ) -> Self {
        Entry {
            key,
            label,
            // Each group's file sets its group.
            group: Group::View,
            scope: Scope::AppWide,
            kept: Kept::Memory,
            unit: Unit::NoUnit,
            stage,
            role: Role::Setting,
            governor: None,
            start_differs: None,
            access: Box::new(typed),
        }
    }

    pub fn per_file(mut self) -> Self {
        self.scope = Scope::PerFile;
        self
    }

    pub fn kept(mut self, kept: Kept) -> Self {
        self.kept = kept;
        self
    }

    /// Kept in localStorage under `key`.
    pub fn stored(self, key: &'static str) -> Self {
        self.kept(Kept::LocalStorage(key))
    }

    pub fn unit(mut self, unit: Unit) -> Self {
        self.unit = unit;
        self
    }

    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    pub fn governed(mut self, governor: Governor) -> Self {
        self.governor = Some(governor);
        self
    }

    pub fn start_differs(mut self, why: &'static str) -> Self {
        self.start_differs = Some(why);
        self
    }

    fn in_group(mut self, group: Group) -> Self {
        self.group = group;
        self
    }

    pub fn get(&self, state: AppState) -> Value {
        self.access.get(state)
    }

    pub fn set(&self, state: AppState, v: &Value) -> Result<(), String> {
        self.access.set(state, v)
    }

    pub fn default_value(&self) -> Value {
        self.access.default_value()
    }

    pub fn sample_value(&self) -> Value {
        self.access.sample_value()
    }

    /// The type `get`, `set`, `default` and `sample` use.
    pub fn value_type(&self) -> TypeId {
        self.access.value_type_id()
    }

    pub fn value_type_name(&self) -> &'static str {
        self.access.type_name()
    }

    /// True while the app works this entry's value out by itself.
    pub fn is_governed_now(&self, state: AppState) -> bool {
        self.governor.is_some_and(|g| (g.active)(state))
    }
}

fn build() -> Vec<Entry> {
    let groups: [(Group, fn() -> Vec<Entry>); 10] = [
        (Group::View, view::entries),
        (Group::Overlays, overlays::entries),
        (Group::HearMode, hear_mode::entries),
        (Group::HearBand, hear_band::entries),
        (Group::HearGain, hear_gain::entries),
        (Group::HearNoise, hear_noise::entries),
        (Group::HearChannels, hear_band::channel_entries),
        (Group::PlayRange, play::entries),
        (Group::Export, export::entries),
        (Group::Corrections, corrections::entries),
    ];
    groups
        .into_iter()
        .flat_map(|(group, entries)| entries().into_iter().map(move |e| e.in_group(group)))
        .collect()
}

/// Every entry, in the inventory's order.
pub fn table() -> &'static [Entry] {
    static TABLE: OnceLock<Vec<Entry>> = OnceLock::new();
    TABLE.get_or_init(build)
}

/// The entry with this key.
pub fn entry(key: &str) -> Option<&'static Entry> {
    table().iter().find(|e| e.key == key)
}

/// Every entry in the order `apply` writes them: by stage, then in the
/// table's order.
pub fn apply_order() -> Vec<&'static Entry> {
    let mut order: Vec<&Entry> = table().iter().collect();
    // A stable sort keeps the table's order within a stage.
    order.sort_by_key(|e| e.stage);
    order
}

/// Values of some settings, by key, in the table's order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    values: Vec<(&'static str, Value)>,
}

impl Snapshot {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// Sets the value of `key`, replacing any value it had.
    pub fn insert(&mut self, key: &'static str, value: Value) {
        match self.values.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.values.push((key, value)),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &Value)> {
        self.values.iter().map(|(k, v)| (*k, v))
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// Reads every entry that `pick` accepts.
pub fn snapshot(state: AppState, pick: impl Fn(&Entry) -> bool) -> Snapshot {
    Snapshot {
        values: table()
            .iter()
            .filter(|e| pick(e))
            .map(|e| (e.key, e.get(state)))
            .collect(),
    }
}

/// What [`apply`] did.
#[derive(Clone, Debug, Default)]
pub struct Applied {
    /// Entries whose value differed and was written, in the order written.
    pub written: Vec<&'static str>,
    /// Entries not written because the app works their value out now.
    pub governed: Vec<&'static str>,
    /// Keys in the snapshot that the table does not have, and values of the
    /// wrong type.
    pub errors: Vec<String>,
}

/// Writes the values in `snap`, in the apply order. A value equal to the
/// current one is not written, and a value whose Auto is on (or that another
/// setting works out) is not written either.
///
/// Writes are synchronous; the Effects that react to them run afterwards, so
/// a caller that reads the settings back has to wait for them first.
pub fn apply(state: AppState, snap: &Snapshot) -> Applied {
    apply_entries(state, snap, apply_order())
}

/// [`apply`] with the entries in the order given. The checks use it to try
/// other orders.
pub(super) fn apply_entries(
    state: AppState,
    snap: &Snapshot,
    order: Vec<&'static Entry>,
) -> Applied {
    let mut out = Applied::default();
    for (key, _) in snap.iter() {
        if entry(key).is_none() {
            out.errors.push(format!("{key}: not in the table"));
        }
    }
    for e in order {
        let Some(v) = snap.get(e.key) else {
            continue;
        };
        if e.is_governed_now(state) {
            out.governed.push(e.key);
            continue;
        }
        if &e.get(state) == v {
            continue;
        }
        match e.set(state, v) {
            Ok(()) => out.written.push(e.key),
            Err(err) => out.errors.push(format!("{}: {err}", e.key)),
        }
    }
    out
}

/// The keys whose values differ between `a` and `b`, one line each. A key
/// whose value the app works out now (its Auto is on) is left out: that value
/// is not part of what a snapshot says.
pub fn differences(state: AppState, a: &Snapshot, b: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    for e in table() {
        let (va, vb) = (a.get(e.key), b.get(e.key));
        if va == vb || e.is_governed_now(state) {
            continue;
        }
        out.push(format!("{}: {:?} then {:?}", e.key, va, vb));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn values_compare_by_type_and_value() {
        assert_eq!(Value::new(1.0_f64), Value::new(1.0_f64));
        assert_ne!(Value::new(1.0_f64), Value::new(2.0_f64));
        // Same number, other type.
        assert_ne!(Value::new(1.0_f64), Value::new(1.0_f32));
        assert_eq!(Value::new(Some(3_u32)).get::<Option<u32>>(), Some(&Some(3)));
        assert_eq!(Value::new(Some(3_u32)).get::<u32>(), None);
        let v = Value::new(vec![1_usize, 2]);
        assert_eq!(v.clone(), v);
        assert_eq!(format!("{v:?}"), "[1, 2]");
    }

    #[test]
    fn keys_are_unique() {
        let mut seen = HashSet::new();
        for e in table() {
            assert!(seen.insert(e.key), "{} is in the table twice", e.key);
        }
    }

    #[test]
    fn default_and_sample_differ_and_have_the_entrys_type() {
        for e in table() {
            let (d, s) = (e.default_value(), e.sample_value());
            assert_ne!(d, s, "{}: default and sample are both {d:?}", e.key);
            assert_eq!(d.type_id(), e.value_type(), "{}", e.key);
            assert_eq!(s.type_id(), e.value_type(), "{}", e.key);
        }
    }

    #[test]
    fn governors_come_earlier_in_the_apply_order() {
        for e in table() {
            let Some(g) = e.governor else { continue };
            assert!(!g.by.is_empty(), "{}: governor names no entry", e.key);
            for key in g.by {
                let by = entry(key).unwrap_or_else(|| panic!("{}: no entry {key}", e.key));
                assert!(
                    by.stage < e.stage,
                    "{}: governed by {key}, which is applied at {:?}, not before {:?}",
                    e.key,
                    by.stage,
                    e.stage
                );
            }
        }
    }

    #[test]
    fn apply_order_is_by_stage() {
        let order = apply_order();
        assert_eq!(order.len(), table().len());
        for pair in order.windows(2) {
            assert!(pair[0].stage <= pair[1].stage);
        }
    }

    #[test]
    fn every_entry_has_a_label() {
        for e in table() {
            assert!(!e.label.is_empty(), "{}", e.key);
        }
    }

    #[test]
    fn units_of_recording_values_can_be_converted() {
        for e in table().iter().filter(|e| e.unit.is_recording()) {
            let converted = checks::convert_for_rate(
                &e.sample_value(),
                e.unit,
                crate::te_correction::RateChange::new(1_000, 10_000),
            );
            assert!(
                converted.is_some() || checks::NOT_CONVERTIBLE.contains(&e.key),
                "{}: no conversion for {}",
                e.key,
                e.value_type_name()
            );
        }
    }

    #[test]
    fn listings_name_existing_entries_and_cover_the_table() {
        let mut named = HashSet::new();
        for listing in listings() {
            for (field, listed) in &listing.fields {
                match listed {
                    Listed::In(keys) => {
                        for key in *keys {
                            assert!(
                                entry(key).is_some(),
                                "{}.{field}: no entry {key}",
                                listing.name
                            );
                            named.insert(*key);
                        }
                    }
                    Listed::NotSetting(why) | Listed::LeftOut(why) => {
                        assert!(!why.is_empty(), "{}.{field}: no reason", listing.name)
                    }
                }
            }
        }
        for e in table() {
            assert!(
                named.contains(e.key),
                "{} is not named by any listing",
                e.key
            );
        }
    }
}
