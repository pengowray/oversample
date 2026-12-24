//! Turns the settings on screen into a scene's `show` and `hear`, and back.
//!
//! Both directions go through [`super::keys::fields`] and work on
//! `setting_table::Snapshot`s, so nothing here reads or writes the app.
//!
//! - [`encode`] gives the value of every key, also of keys at their default.
//!   Two sets of settings are the same scene when these are equal: an Auto
//!   value is `auto`, whatever number the app has worked out, and the settings
//!   of modes other than the scene's are not in it.
//! - [`put`] writes chosen keys into `show` and `hear` and leaves every other
//!   key alone. A key at its default is taken out.
//! - [`decode`] starts at the format's defaults and lays the scene's values
//!   over them. A value it cannot read is reported and gives the default. A
//!   number outside its range is moved to the nearest allowed one.

use super::defaults::format_defaults;
use super::keys::{fields, Control, Field};
use crate::setting_table::{entry, Snapshot, Value as Setting};
use crate::state::PlaybackMode;
use crate::te_correction::RateChange;
use yaml_serde::{Mapping, Value as Yaml};

/// Facts about the open recording that some values depend on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recording {
    /// Half its sample rate: the highest frequency it holds, in Hz.
    pub nyquist: f64,
    pub duration: f64,
}

/// The setting `key` in `snap`, or the app's start value when `snap` lacks it
/// or holds another type.
pub fn read<T: Clone + 'static>(snap: &Snapshot, key: &str) -> T {
    if let Some(v) = snap.get(key).and_then(Setting::get::<T>) {
        return v.clone();
    }
    entry(key)
        .map(|e| e.default_value())
        .and_then(|v| v.get::<T>().cloned())
        .unwrap_or_else(|| panic!("{key} is not a setting of this type"))
}

/// A number as a scene holds it: 10 significant digits, and a whole number
/// without a decimal point. An `f32` goes through its shortest text, so 0.55
/// is not written as 0.550000011920929.
pub fn num(x: f64) -> Yaml {
    let x: f64 = format!("{x:.9e}").parse().unwrap_or(x);
    if x.fract() == 0.0 && x.abs() < 1e15 {
        Yaml::from(x as i64)
    } else {
        Yaml::from(x)
    }
}

pub fn num32(x: f32) -> Yaml {
    num(x.to_string().parse().unwrap_or(f64::from(x)))
}

/// The number in `y` moved into `lo..=hi`. Not for infinity or NaN.
pub fn number(y: &Yaml, lo: f64, hi: f64) -> Result<f64, String> {
    match y.as_f64() {
        Some(x) if x.is_finite() => Ok(x.clamp(lo, hi)),
        _ => Err("not a number".into()),
    }
}

/// The two items of a list of two.
pub fn pair(y: &Yaml) -> Result<(&Yaml, &Yaml), String> {
    match y.as_sequence().map(|s| s.as_slice()) {
        Some([a, b]) => Ok((a, b)),
        _ => Err("not a list of two values".into()),
    }
}

/// The value at `path` ("show.wave.below.height_pct") in `show` or `hear`.
pub fn lookup<'m>(show: &'m Mapping, hear: &'m Mapping, path: &str) -> Option<&'m Yaml> {
    let (root, rest) = path.split_once('.')?;
    let mut map = if root == "show" { show } else { hear };
    let mut parts = rest.split('.').peekable();
    while let Some(part) = parts.next() {
        let v = map.get(part)?;
        if parts.peek().is_none() {
            return (!v.is_null()).then_some(v);
        }
        map = v.as_mapping()?;
    }
    None
}

/// Sets or removes the value at `path`. Blocks on the way are made when
/// needed, and taken out when removing the value leaves them empty. A value
/// that stands where a block should be is replaced only to write into it.
fn write(map: &mut Mapping, parts: &[&str], value: Option<Yaml>) {
    let [first, rest @ ..] = parts else { return };
    if rest.is_empty() {
        match value {
            Some(v) => {
                map.insert(Yaml::from(*first), v);
            }
            None => {
                map.shift_remove(*first);
            }
        }
        return;
    }
    let is_block = map.get(*first).is_some_and(Yaml::is_mapping);
    if !is_block {
        if value.is_none() {
            return;
        }
        map.insert(Yaml::from(*first), Yaml::Mapping(Mapping::new()));
    }
    let Some(block) = map.get_mut(*first).and_then(Yaml::as_mapping_mut) else {
        return;
    };
    write(block, rest, value);
    if block.is_empty() {
        map.shift_remove(*first);
    }
}

/// Every key's value for some settings, in the order of the fields. `None`
/// for a key that does not apply: `hear.factor` in heterodyne, or a value
/// that another setting works out.
#[derive(Clone, Debug, PartialEq)]
pub struct Encoded(Vec<Option<Yaml>>);

impl Encoded {
    /// Every key at its default. `mode` is the scene's mode, which decides
    /// whether `hear.factor` and its other keys apply.
    fn defaults(mode: PlaybackMode, rec: Recording) -> Self {
        let mut d = format_defaults();
        let default_mode = d.get("hear.mode").cloned();
        d.insert("hear.mode", Setting::new(mode));
        let mut out = encode(&d, rec);
        if let Some(m) = default_mode {
            d.insert("hear.mode", m);
        }
        for (i, f) in fields().iter().enumerate() {
            if f.path == "hear.mode" {
                out.0[i] = (f.write)(&d, rec);
            }
        }
        out
    }

    /// The fields whose value differs between `self` and `other`.
    pub fn changed_from(&self, other: &Encoded) -> Vec<&'static Field> {
        fields()
            .iter()
            .enumerate()
            .filter(|(i, _)| self.0[*i] != other.0[*i])
            .map(|(_, f)| f)
            .collect()
    }

    #[cfg(test)]
    pub fn get(&self, path: &str) -> Option<&Yaml> {
        let i = fields().iter().position(|f| f.path == path)?;
        self.0[i].as_ref()
    }

    /// Takes the values of `paths` from `other`.
    pub fn take(&mut self, other: &Encoded, paths: &[&'static Field]) {
        for (i, f) in fields().iter().enumerate() {
            if paths.iter().any(|p| p.path == f.path) {
                self.0[i] = other.0[i].clone();
            }
        }
    }
}

pub fn encode(now: &Snapshot, rec: Recording) -> Encoded {
    Encoded(fields().iter().map(|f| (f.write)(now, rec)).collect())
}

/// The controls that `changed` fields belong to, each once, in bar order.
/// Fields with no control on the bars are counted one by one.
pub fn controls_of(changed: &[&'static Field]) -> (Vec<Control>, usize) {
    let mut controls: Vec<Control> = changed.iter().filter_map(|f| f.control).collect();
    controls.sort();
    controls.dedup();
    let others = changed.iter().filter(|f| f.control.is_none()).count();
    let count = controls.len() + others;
    (controls, count)
}

/// "Pitch and formants". A scene always states it, also when it is on, which is
/// the format's default. Up to v0.5.595 it was on for everybody and showed
/// nothing before the Voice tab was opened, so a scene without this key says
/// nothing about it (`apply::settings_of`).
pub const VOICE_OVERLAY: &str = "show.overlays.voice";

/// Writes the values of `paths` from `now` into `show` and `hear`.
pub fn put(
    show: &mut Mapping,
    hear: &mut Mapping,
    now: &Snapshot,
    rec: Recording,
    pick: impl Fn(&Field) -> bool,
) {
    let values = encode(now, rec);
    let defaults = Encoded::defaults(read(now, "hear.mode"), rec);
    for (i, f) in fields().iter().enumerate() {
        if !pick(f) {
            continue;
        }
        let value = values.0[i]
            .clone()
            .filter(|v| f.path == VOICE_OVERLAY || defaults.0[i].as_ref() != Some(v));
        let parts: Vec<&str> = f.path.split('.').collect();
        let map = if parts[0] == "show" {
            &mut *show
        } else {
            &mut *hear
        };
        write(map, &parts[1..], value);
    }
}

/// The settings of a scene, and a line for each value that could not be used.
pub fn decode(show: &Mapping, hear: &Mapping, rec: Recording) -> (Snapshot, Vec<String>) {
    let mut out = format_defaults();
    let mut problems = Vec::new();
    for f in fields() {
        if let Some(y) = lookup(show, hear, f.path) {
            if let Err(why) = (f.read)(y, &mut out) {
                problems.push(format!("{}: {why}", f.path));
            }
        }
        // The app has no HET, TE, PS or ZC without HFR: its mode buttons turn
        // HFR on. Before `hear.gain.db`, which is the gain for the HFR state.
        if f.path == "hear.hfr" && read::<PlaybackMode>(&out, "hear.mode") != PlaybackMode::Normal {
            out.insert("hear.hfr", Setting::new(true));
        }
    }
    fit(&mut out, rec);
    (out, problems)
}

/// Keeps the frequencies inside what the recording holds. A band with
/// nothing left becomes no band, and HFR then picks its usual one.
fn fit(snap: &mut Snapshot, rec: Recording) {
    use crate::focus_stack::FocusRange;
    if !(rec.nyquist > 0.0) {
        return;
    }
    let top = rec.nyquist;
    let (lo, hi): (Option<f64>, Option<f64>) = read(snap, "view.freq_range_hz");
    let (l, h) = (lo.unwrap_or(0.0).max(0.0), hi.unwrap_or(top).min(top));
    let range = if h - l < MIN_FREQ_SPAN_HZ.min(top) {
        (None, None)
    } else {
        (lo, hi.map(|x| x.min(top)))
    };
    snap.insert("view.freq_range_hz", Setting::new(range));

    let band: FocusRange = read(snap, "hear.hfr_band_hz");
    let band = band.clip_to(top);
    let band = if band.is_active() {
        band
    } else {
        FocusRange::inactive()
    };
    snap.insert("hear.hfr_band_hz", Setting::new(band));

    let carrier: f64 = read(snap, "hear.het.carrier_hz");
    snap.insert("hear.het.carrier_hz", Setting::new(carrier.min(top)));

    let (lo, hi): (f64, f64) = read(snap, "hear.band_hz");
    let edges = (lo.max(0.0), hi.min(top));
    if edges.1 > edges.0 {
        snap.insert("hear.band_hz", Setting::new(edges));
    } else {
        snap.insert("hear.band_hz", Setting::new((0.0, top)));
    }
}

/// The narrowest frequency range the view's gestures allow.
const MIN_FREQ_SPAN_HZ: f64 = 500.0;

/// A number, or each number in a list, given to `f`. Words such as `auto`
/// and `none` stay.
fn each_number(y: &mut Yaml, f: &impl Fn(f64) -> f64) {
    match y {
        Yaml::Number(_) => {
            if let Some(x) = y.as_f64().filter(|x| x.is_finite()) {
                *y = num(f(x));
            }
        }
        Yaml::Sequence(items) => items.iter_mut().for_each(|v| each_number(v, f)),
        _ => {}
    }
}

/// Converts the seconds of a list or number to another reading rate.
pub fn convert_secs(y: &mut Yaml, rc: RateChange) {
    each_number(y, &|x| rc.time(x));
}

/// Converts every key in Hz or seconds of the recording to another reading
/// rate. Keys this version does not know stay as they are: their unit is not
/// known.
pub fn convert(show: &mut Mapping, hear: &mut Mapping, rc: RateChange) {
    for f in fields().iter().filter(|f| f.recording_hz) {
        if let Some(mut y) = lookup(show, hear, f.path).cloned() {
            each_number(&mut y, &|x| rc.freq(x));
            let parts: Vec<&str> = f.path.split('.').collect();
            let map = if parts[0] == "show" {
                &mut *show
            } else {
                &mut *hear
            };
            write(map, &parts[1..], Some(y));
        }
    }
    if let Some(y) = show.get_mut("time_secs") {
        convert_secs(y, rc);
    }
}
