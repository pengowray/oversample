//! Checks that the table agrees with the running app. They run in the
//! browser, because `AppState::new` reads localStorage and the checks need
//! the app's Effects: `crate::test_hook` calls [`run`], and
//! `e2e/setting_table.spec.ts` calls the hook.
//!
//! The steps, by the name the spec passes:
//! - `static`: keys are unique; each entry's default and sample differ and
//!   have the type its `get` returns.
//! - `fresh`: with no file open in a new browser profile, every entry reads
//!   its default.
//! - `round_trip`: with a file open, each entry is set to its sample and read
//!   back; then the snapshot taken first is applied and read back.
//! - `order_probe`: as `round_trip`, with the entries applied in other
//!   orders; notes what each order leaves wrong.
//! - `reference`: restoring a file's settings with
//!   `FileSettings::apply_to_state` leaves the same values as the table's
//!   own `apply` of the same values, with HFR off and on.
//! - `te_prepare`, then the spec presses "Correct for ×10 time expansion",
//!   then `te_report`: which recording-unit entries the correction converted.
//! - `writes`: `FileSettings::apply_to_state` notifies every signal it
//!   writes, also when the value is the same ([`writes`]).

use super::file_fields::{differences as differences_in_fields, file_fields};
use super::{
    apply, apply_entries, apply_order, differences, entry, snapshot, table, Entry, Snapshot, Unit,
    Value,
};
use crate::dsp::notch::NoiseBand;
use crate::dsp::spectral_sub::NoiseFloor;
use crate::focus_stack::FocusRange;
use crate::state::store_fields::*;
use crate::state::{AppState, FileSettings, Selection};
use crate::te_correction::RateChange;
use leptos::prelude::*;
use std::collections::HashSet;

mod writes;

/// Recording-unit entries that a correction leaves as they are: they say which
/// animal's voice to look for, and the correction makes the recording's
/// frequencies and times that animal's.
pub const NOT_CONVERTIBLE: &[&str] = &[
    "overlays.voice.formants_up_to",
    "overlays.voice.pitch_hz",
    "overlays.voice.min_pause_s",
];

/// Recording-unit entries that the time-expansion correction is known to
/// leave unconverted (inventory 4.6), and one found by this check
/// (`view.resonators.bandwidth_hz`). `te_report` accepts these converted or
/// not, so a fix of any of them passes; any other recording-unit entry left
/// unconverted fails.
pub const KNOWN_UNCONVERTED: &[&str] = &[
    "hear.het.spacing_hz",
    "hear.het.comb.band_width_hz",
    "hear.het.comb.edge_hz",
    "overlays.voice.formants_up_to",
    "overlays.voice.pitch_hz",
    "overlays.voice.min_pause_s",
    "corrections.lowest_bat_hz",
    "view.resonators.bandwidth_hz",
];

/// `v` as a change of the file's rate would leave it, for a value in the
/// recording's Hz or seconds, with the conversions `te_correction` uses.
/// `None` for a type with no conversion.
pub fn convert_for_rate(v: &Value, unit: Unit, rc: RateChange) -> Option<Value> {
    let scalar = |x: f64| match unit {
        Unit::RecordingSecs => rc.time(x),
        _ => rc.freq(x),
    };
    if let Some(x) = v.get::<f64>() {
        return Some(Value::new(scalar(*x)));
    }
    if let Some(x) = v.get::<f32>() {
        return Some(Value::new(scalar(f64::from(*x)) as f32));
    }
    if let Some((lo, hi)) = v.get::<(Option<f64>, Option<f64>)>() {
        return Some(Value::new((lo.map(scalar), hi.map(scalar))));
    }
    if let Some((lo, hi)) = v.get::<(f64, f64)>() {
        return Some(Value::new((scalar(*lo), scalar(*hi))));
    }
    if let Some(r) = v.get::<FocusRange>() {
        return Some(Value::new(rc.focus_range(*r)));
    }
    if let Some(s) = v.get::<Option<Selection>>() {
        return Some(Value::new(s.map(|s| rc.selection(s))));
    }
    if let Some(bands) = v.get::<Vec<NoiseBand>>() {
        let mut bands = bands.clone();
        bands.iter_mut().for_each(|b| rc.noise_band(b));
        return Some(Value::new(bands));
    }
    if let Some(floor) = v.get::<Option<NoiseFloor>>() {
        let mut floor = floor.clone();
        if let Some(f) = floor.as_mut() {
            rc.noise_floor(f);
        }
        return Some(Value::new(floor));
    }
    None
}

/// The result of one step: what failed, and what the step found.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub failures: Vec<String>,
    pub notes: Vec<String>,
}

/// Runs the step named `step` (see the module doc).
pub async fn run(state: AppState, step: &str) -> Report {
    match step {
        "static" => check_static(state),
        "fresh" => check_fresh(state),
        "round_trip" => check_round_trip(state).await,
        "order_probe" => order_probe(state).await,
        "reference" => check_reference(state).await,
        "te_prepare" => te_prepare(state).await,
        "te_report" => te_report(state).await,
        "writes" => writes::check(state).await,
        _ => Report {
            failures: vec![format!("no step {step}")],
            notes: Vec::new(),
        },
    }
}

/// Lets the Effects that react to the last writes run.
async fn settle() {
    crate::web_util::sleep_ms(30).await;
}

fn file_open(state: AppState) -> bool {
    state.library.current_index().get_untracked().is_some()
}

/// Check 1.
fn check_static(state: AppState) -> Report {
    let mut r = Report::default();
    let mut seen = HashSet::new();
    for e in table() {
        if !seen.insert(e.key) {
            r.failures.push(format!("{}: in the table twice", e.key));
        }
        let (d, s, g) = (e.default_value(), e.sample_value(), e.get(state));
        if d == s {
            r.failures
                .push(format!("{}: default and sample are both {d:?}", e.key));
        }
        for (what, v) in [("default", &d), ("sample", &s), ("get", &g)] {
            if v.type_id() != e.value_type() {
                r.failures.push(format!(
                    "{}: {what} is a {}, the entry's type is {}",
                    e.key,
                    v.type_name(),
                    e.value_type_name()
                ));
            }
        }
    }
    r.notes.push(format!("{} entries", table().len()));
    r
}

/// Check 2.
fn check_fresh(state: AppState) -> Report {
    let mut r = Report::default();
    if file_open(state) {
        r.failures
            .push("a file is open: this check needs the app as it starts".to_string());
        return r;
    }
    for e in table() {
        let (got, want) = (e.get(state), e.default_value());
        if got == want {
            continue;
        }
        match e.start_differs {
            Some(why) => r.notes.push(format!(
                "{}: starts at {got:?}, default {want:?} ({why})",
                e.key
            )),
            None => r
                .failures
                .push(format!("{}: starts at {got:?}, default {want:?}", e.key)),
        }
    }
    r
}

/// Releases `e`'s governor if it is active. False when it stays active.
async fn release(state: AppState, e: &Entry, r: &mut Report) -> bool {
    let Some(g) = e.governor else {
        return true;
    };
    if !(g.active)(state) {
        return true;
    }
    (g.release)(state);
    settle().await;
    if (g.active)(state) {
        r.failures.push(format!(
            "{}: still worked out by the app after setting {:?}",
            e.key, g.by
        ));
        return false;
    }
    true
}

/// Sets `e` to its sample and reads it back after the Effects have run.
pub(crate) async fn set_sample(state: AppState, e: &Entry, r: &mut Report) {
    if !release(state, e, r).await {
        return;
    }
    let sample = e.sample_value();
    if let Err(err) = e.set(state, &sample) {
        r.failures.push(format!("{}: {err}", e.key));
        return;
    }
    settle().await;
    let got = e.get(state);
    if got != sample {
        r.failures
            .push(format!("{}: set {sample:?}, read back {got:?}", e.key));
    }
}

/// Applies `snap` and waits for the Effects. Returns the differences between
/// `snap` and what the app holds afterwards.
async fn apply_and_compare(
    state: AppState,
    snap: &Snapshot,
    r: &mut Report,
    label: &str,
) -> Vec<String> {
    let applied = apply(state, snap);
    settle().await;
    r.failures
        .extend(applied.errors.iter().map(|e| format!("{label}: {e}")));
    r.notes.push(format!(
        "{label}: wrote {} entries, left {} worked out by the app: {}",
        applied.written.len(),
        applied.governed.len(),
        applied.governed.join(", ")
    ));
    let after = snapshot(state, |e| snap.get(e.key).is_some());
    differences(state, snap, &after)
}

/// Sets every entry to its sample, in the apply order, and notes the
/// entries that no longer read their sample once all are set.
async fn set_all_samples(state: AppState, r: &mut Report) {
    for e in apply_order() {
        set_sample(state, e, r).await;
    }
    let after = snapshot(state, |_| true);
    let moved: Vec<String> = table()
        .iter()
        .filter(|e| after.get(e.key) != Some(&e.sample_value()))
        .map(|e| format!("{} ({:?})", e.key, after.get(e.key)))
        .collect();
    r.notes.push(format!(
        "after setting every sample, {} of {} entries no longer read their sample: {}",
        moved.len(),
        table().len(),
        moved.join(", ")
    ));
}

/// Notes the entries whose Auto is on now and whose value is not the one in
/// `first`. `apply` does not write these and `differences` leaves them out;
/// this shows whether the app worked the same value out again.
fn note_governed_values(state: AppState, first: &Snapshot, r: &mut Report) {
    let now = snapshot(state, |e| e.is_governed_now(state));
    let changed: Vec<String> = now
        .iter()
        .filter(|(key, v)| first.get(key) != Some(v))
        .map(|(key, v)| {
            format!(
                "{key}: {} then {}",
                first.get(key).map(short).unwrap_or_default(),
                short(v)
            )
        })
        .collect();
    r.notes.push(format!(
        "values worked out by the app ({} entries) that differ from the first snapshot: {}",
        now.len(),
        if changed.is_empty() {
            "none".to_string()
        } else {
            changed.join("; ")
        }
    ));
}

/// Check 3.
async fn check_round_trip(state: AppState) -> Report {
    let mut r = Report::default();
    if !file_open(state) {
        r.failures.push("no file is open".to_string());
        return r;
    }
    let first = snapshot(state, |_| true);
    // `FileSettings` also holds `filter.enabled`, which no entry writes:
    // Effect D works it out. Comparing it shows that applying the entries
    // brings back what the app works out from them.
    let first_file = FileSettings::from_state(&state);
    set_all_samples(state, &mut r).await;
    let diffs = apply_and_compare(state, &first, &mut r, "apply").await;
    note_governed_values(state, &first, &mut r);
    let file_diffs = differences_in_fields(&first_file, &FileSettings::from_state(&state));
    r.failures.extend(
        file_diffs
            .iter()
            .map(|d| format!("FileSettings not restored: {d}")),
    );
    if diffs.is_empty() {
        r.notes.push("one apply restored every entry".to_string());
        return r;
    }
    // A second apply tells an order problem (fixed the second time) from a
    // value that does not go back at all.
    let again = apply_and_compare(state, &first, &mut r, "second apply").await;
    for d in &diffs {
        let key = d.split(':').next().unwrap_or_default();
        if again.iter().any(|a| a.starts_with(&format!("{key}:"))) {
            r.failures.push(format!("not restored by apply: {d}"));
        } else {
            r.failures
                .push(format!("restored only by a second apply (order): {d}"));
        }
    }
    r
}

/// Not a pass or fail: applies snapshots with the stages in the apply order,
/// reversed, and in the table's own order with no sorting, and notes what
/// each leaves wrong. Both ways: from every sample back to the first
/// snapshot, and from the first snapshot to the samples (HFR on, Autos off,
/// PASS locked). Shows which parts of the stage order matter.
async fn order_probe(state: AppState) -> Report {
    let mut r = Report::default();
    if !file_open(state) {
        r.failures.push("no file is open".to_string());
        return r;
    }
    let first = snapshot(state, |_| true);
    let mut scratch = Report::default();
    set_all_samples(state, &mut scratch).await;
    let samples = snapshot(state, |_| true);
    let _ = apply_and_compare(state, &first, &mut scratch, "restore").await;
    let orders = || -> [(&'static str, Vec<&'static Entry>); 3] {
        let mut reversed = apply_order();
        reversed.sort_by_key(|e| std::cmp::Reverse(e.stage));
        [
            ("stage order", apply_order()),
            ("stages reversed", reversed),
            ("table order, not sorted", table().iter().collect()),
        ]
    };
    for (from, to, way) in [
        (&samples, &first, "samples to first"),
        (&first, &samples, "first to samples"),
    ] {
        for (name, order) in orders() {
            // Start from `from`, applied in the stage order.
            let _ = apply_and_compare(state, from, &mut scratch, "start").await;
            let applied = apply_entries(state, to, order);
            settle().await;
            r.failures
                .extend(applied.errors.iter().map(|e| format!("{way}, {name}: {e}")));
            let after = snapshot(state, |_| true);
            let diffs = differences(state, to, &after);
            r.notes.push(format!(
                "{way}, {name}: {} entries wrong after one apply{}{}",
                diffs.len(),
                if diffs.is_empty() { "" } else { ": " },
                diffs.join("; ")
            ));
        }
    }
    let left = apply_and_compare(state, &first, &mut r, "back to the start").await;
    r.failures.extend(
        left.into_iter()
            .map(|d| format!("not restored after the order probe: {d}")),
    );
    r
}

/// True for the entries that `FileSettings` holds: those its fields are
/// read and written through.
fn in_file_settings(e: &Entry) -> bool {
    file_fields().iter().any(|f| f.keys.contains(&e.key))
}

/// The table's values that `FileSettings::apply_to_state` writes for `fs`,
/// with HFR `hfr_on`, for the table's own `apply`. Each field read through
/// one entry gives that entry its value. With HFR on, the file's PASS goes
/// to the focus stack's saved PASS (`hear.band_pass_saved`), as
/// `apply_to_state` does. `filter.enabled` is left out: Effect D works it
/// out. Any other field with no entry is a failure.
fn table_snapshot(fs: &FileSettings, hfr_on: bool, r: &mut Report) -> Snapshot {
    let mut s = Snapshot::default();
    for f in file_fields() {
        if let Some((key, v)) = f.entry_value(fs) {
            s.insert(key, v);
            continue;
        }
        match f.field {
            "filter.enabled" => {}
            "filter.bandpass_mode" if hfr_on => s.insert(
                "hear.band_pass_saved",
                Value::new(Some(fs.filter.bandpass_mode)),
            ),
            "filter.bandpass_mode" => {
                s.insert("hear.band_pass", Value::new(fs.filter.bandpass_mode))
            }
            other => r.failures.push(format!(
                "{other}: has no entry, and table_snapshot in checks.rs has no case for it"
            )),
        }
    }
    s
}

async fn set_hfr(state: AppState, on: bool) {
    if let Some(e) = entry("hear.hfr") {
        let _ = e.set(state, &Value::new(on));
        settle().await;
    }
}

/// Sets every entry `FileSettings` holds to its sample.
async fn set_file_settings_samples(state: AppState, r: &mut Report) {
    for e in apply_order().into_iter().filter(|e| in_file_settings(e)) {
        set_sample(state, e, r).await;
    }
}

/// Check 4, with HFR off and on: restoring a file's settings with
/// `FileSettings::apply_to_state` leaves the app in the same state as the
/// table's own `apply` of the same values. The two write differently:
/// `apply_to_state` writes every field in the order of `file_fields`,
/// including values the app already holds and values whose Auto is on;
/// `apply` writes in the apply order and skips both kinds. The check
/// compares every entry and every field of `FileSettings` after each. Both
/// take each field's entry from `file_fields`, so the check does not show
/// whether a field goes through the right entry.
async fn check_reference(state: AppState) -> Report {
    let mut r = Report::default();
    if !file_open(state) {
        r.failures.push("no file is open".to_string());
        return r;
    }
    let start = snapshot(state, |_| true);
    for hfr in [false, true] {
        let label = if hfr { "HFR on" } else { "HFR off" };
        set_hfr(state, hfr).await;
        let before = snapshot(state, |_| true);
        set_file_settings_samples(state, &mut r).await;
        let reference = FileSettings::from_state(&state);
        let _ = apply_and_compare(state, &before, &mut r, &format!("{label}, back to start")).await;
        reference.apply_to_state(&state);
        settle().await;
        let by_reference = snapshot(state, |_| true);
        let fs_by_reference = FileSettings::from_state(&state);
        let _ = apply_and_compare(state, &before, &mut r, &format!("{label}, back to start")).await;
        let applied = apply(state, &table_snapshot(&reference, hfr, &mut r));
        settle().await;
        r.failures
            .extend(applied.errors.iter().map(|e| format!("{label}: {e}")));
        let by_table = snapshot(state, |_| true);
        let fs_by_table = FileSettings::from_state(&state);
        let diffs = differences(state, &by_reference, &by_table);
        r.notes.push(format!(
            "{label}: apply_to_state and the table's apply differ in {} entries",
            diffs.len()
        ));
        r.failures.extend(
            diffs
                .into_iter()
                .map(|d| format!("{label}, apply_to_state then the table's apply: {d}")),
        );
        // `differences` leaves out the values the app works out now (with
        // HFR on, PASS is Auto and Effect D sets the band and the EQ), so
        // the two paths are also compared as `FileSettings`, every field.
        let fs_diffs = differences_in_fields(&fs_by_reference, &fs_by_table);
        r.notes.push(format!(
            "{label}: FileSettings after apply_to_state and after the table's apply differ in {} fields",
            fs_diffs.len()
        ));
        r.failures.extend(fs_diffs.into_iter().map(|d| {
            format!("{label}, FileSettings after apply_to_state then after the table's apply: {d}")
        }));
        let _ = apply_and_compare(state, &before, &mut r, &format!("{label}, back to start")).await;
    }
    let left = apply_and_compare(state, &start, &mut r, "back to the start of the check").await;
    r.failures.extend(
        left.into_iter()
            .map(|d| format!("not restored after check 4: {d}")),
    );
    r
}

thread_local! {
    /// The snapshot and the file's rate that `te_prepare` took.
    static BEFORE_CORRECTION: std::cell::RefCell<Option<(Snapshot, u32)>> =
        const { std::cell::RefCell::new(None) };
}

fn current_rate(state: AppState) -> Option<u32> {
    let idx = state.library.current_index().get_untracked()?;
    state
        .library
        .files()
        .with_untracked(|files| files.get(idx).map(|f| f.audio.sample_rate))
}

/// Check 5, before the correction: every entry in the recording's Hz or
/// seconds gets its sample (with its Auto off, so Effect B does not work the
/// HET carrier out again from the converted band), and the values are kept.
///
/// PASS is set to Locked first. The correction converts the PASS band only
/// when it is Locked (`RateChange::bandpass`): a band that follows the HFR
/// band is not the user's own, and the app replaces it with the HFR band
/// when PASS turns on.
async fn te_prepare(state: AppState) -> Report {
    let mut r = Report::default();
    let Some(rate) = current_rate(state) else {
        r.failures.push("no file is open".to_string());
        return r;
    };
    if let Some(e) = entry("hear.band_pass_follows") {
        set_sample(state, e, &mut r).await;
    }
    for e in apply_order().into_iter().filter(|e| e.unit.is_recording()) {
        set_sample(state, e, &mut r).await;
    }
    let snap = snapshot(state, |_| true);
    BEFORE_CORRECTION.with(|b| *b.borrow_mut() = Some((snap, rate)));
    r.notes
        .push(format!("rate before the correction: {rate} Hz"));
    r
}

/// `v` as Debug text, cut to 160 characters (a noise floor has hundreds
/// of numbers).
fn short(v: &Value) -> String {
    let text = format!("{v:?}");
    match text.char_indices().nth(160) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text,
    }
}

/// Check 5, after the correction: for each recording-unit entry, whether the
/// correction converted it.
async fn te_report(state: AppState) -> Report {
    let mut r = Report::default();
    settle().await;
    let Some((before, old_rate)) = BEFORE_CORRECTION.with(|b| b.borrow_mut().take()) else {
        r.failures.push("te_prepare did not run".to_string());
        return r;
    };
    let Some(new_rate) = current_rate(state) else {
        r.failures.push("no file is open".to_string());
        return r;
    };
    if new_rate == old_rate {
        r.failures.push(format!(
            "the file's rate is still {old_rate} Hz: no correction"
        ));
        return r;
    }
    let rc = RateChange::new(old_rate, new_rate);
    r.notes
        .push(format!("rate {old_rate} Hz then {new_rate} Hz"));
    let after = snapshot(state, |_| true);
    for e in table() {
        let (Some(b), Some(a)) = (before.get(e.key), after.get(e.key)) else {
            continue;
        };
        if !e.unit.is_recording() {
            if a != b {
                r.notes.push(format!(
                    "{} ({:?}): changed from {} to {}",
                    e.key,
                    e.unit,
                    short(b),
                    short(a)
                ));
            }
            continue;
        }
        let converted = convert_for_rate(b, e.unit, rc);
        let known = KNOWN_UNCONVERTED.contains(&e.key);
        let line = if converted.as_ref() == Some(a) && a != b {
            format!("converted: {} ({} to {})", e.key, short(b), short(a))
        } else if a == b {
            format!("not converted: {} (stays {})", e.key, short(b))
        } else {
            format!(
                "changed otherwise: {} ({} to {}, conversion gives {converted:?})",
                e.key,
                short(b),
                short(a)
            )
        };
        let ok = known || line.starts_with("converted");
        r.notes.push(format!(
            "{line}{}",
            if known && !line.starts_with("converted") {
                " [known]"
            } else {
                ""
            }
        ));
        if !ok {
            r.failures.push(line);
        }
    }
    r
}
