//! What each maker of a kept set records, read back from a record's YAML
//! values, and the text the Annotations tab shows for it.
//!
//! | Maker | `id` | `settings` | `kept` |
//! |---|---|---|---|
//! | In-built call detection | `calls-4` | `CallScanParams` | [`CallKeep`] |
//! | BirdNET V2.4, BattyBirdNET, Perch 2.0, BirdNET+ V3.0 | `birdnet`, `battybirdnet-<region>`, `perch2`, `birdnet-v3` | [`ClassifierSettings`] | [`ClassifierKeep`] |
//! | Birds and bats | `birds-and-bats` | [`CombinedSettings`] | [`CombinedKeep`] |
//! | Low-gain ADC | `low-gain-1` | none | none |
//! | Each of [`PROGRAMS`](super::measured::PROGRAMS) | its id | its `Saved` | none |
//!
//! A classifier's, Birds and bats' and a measured set can be of a part of the
//! recording: its samples follow the id (`crate::part_of`).

use super::measured::Program;
use super::record::{ChannelMix, ChannelsRead, KeptRecord};
use crate::call_annotations::AnnotateWhat;
use crate::classifier::{BatRegion, BatScope, Method};
use crate::dsp::call_detect::{is_detector_id, CallScanParams, DETECTOR_ID};
use crate::part_of::split_id;
use serde::{Deserialize, Serialize};
use yaml_serde::Value;

/// The `auto` tag value of the low-gain ADC stretches kept as annotations.
pub const LOW_GAIN_ID: &str = "low-gain-1";
/// The `auto` tag value of Birds and bats' kept boxes.
pub const BIRDS_AND_BATS_ID: &str = "birds-and-bats";

/// The program that made a kept set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
    /// The in-built call detector, of any version.
    Calls,
    Classifier(Method),
    BirdsAndBats,
    LowGain,
    /// A measure of a part of the recording.
    Measured(&'static Program),
    /// A program this version does not know.
    Other,
}

/// The maker of the annotations tagged `auto=<id>`.
pub fn maker_of(id: &str) -> Maker {
    if is_detector_id(id) {
        return Maker::Calls;
    }
    let (program, part) = split_id(id);
    match &*program {
        "birdnet" => Maker::Classifier(Method::BirdNet),
        "perch2" => Maker::Classifier(Method::Perch),
        "birdnet-v3" => Maker::Classifier(Method::BirdNetV3),
        BIRDS_AND_BATS_ID => Maker::BirdsAndBats,
        LOW_GAIN_ID if part.is_none() => Maker::LowGain,
        _ if program == "battybirdnet" || program.starts_with("battybirdnet-") => {
            Maker::Classifier(Method::Bats)
        }
        _ => Program::of_set(id).map_or(Maker::Other, Maker::Measured),
    }
}

/// The name a classifier has in a record's `method`: the one its `auto` tag
/// uses, without BattyBirdNET's region.
pub fn method_file_name(method: Method) -> &'static str {
    match method {
        Method::BirdNet => "birdnet",
        Method::Perch => "perch2",
        Method::BirdNetV3 => "birdnet-v3",
        Method::Bats => "battybirdnet",
    }
}

/// A record's `method` read back. `None` for a name this version does not
/// know.
pub fn method_from_file_name(name: &str) -> Option<Method> {
    match maker_of(name) {
        Maker::Classifier(m) => Some(m),
        _ => None,
    }
}

/// Serde for [`ClassifierSettings::method`] through [`method_file_name`].
mod method_name {
    use super::{method_file_name, method_from_file_name, Method};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(m: &Option<Method>, s: S) -> Result<S::Ok, S::Error> {
        match m {
            Some(m) => s.serialize_str(method_file_name(*m)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Method>, D::Error> {
        // Anything else (a later name, another type) reads as no method, so
        // the rest of the settings can still be read.
        let v = yaml_serde::Value::deserialize(d)?;
        Ok(v.as_str().and_then(method_from_file_name))
    }
}

/// The in-built detector's Keep options.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CallKeep {
    pub what: AnnotateWhat,
    pub bat_calls_only: bool,
}

impl Default for CallKeep {
    fn default() -> Self {
        CallKeep {
            what: AnnotateWhat::Calls,
            bat_calls_only: true,
        }
    }
}

/// A classifier's Keep options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClassifierKeep {
    pub min_confidence: f32,
    /// Neighbouring windows of one species merged into one annotation.
    pub merge_neighbours: bool,
    /// Birds the location list says are unlikely at the recording's place
    /// were tagged `#unlikely-here` ("Mark birds unlikely here"). Written
    /// only when on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mark_unlikely_here: bool,
}

/// What a classifier run used: from its `ClassifierRun`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClassifierSettings {
    /// Written with the name its `auto` tag uses: `birdnet`, `perch2`,
    /// `birdnet-v3` or `battybirdnet`.
    #[serde(skip_serializing_if = "Option::is_none", with = "method_name")]
    pub method: Option<Method>,
    /// The model files' URLs, which hold their pinned revisions.
    pub model_urls: Vec<String>,
    /// The step between window starts that the Analyse asked for.
    pub step_s: f64,
    /// BattyBirdNET's regional heads: `all`, or a region's file name part
    /// (`UK`, `USA-EAST`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// Birds and bats only: BattyBirdNET's minimum confidence for naming
    /// call trains, and BirdNET+ V3.0's for the sounds that are not birds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_confidence: Option<f32>,
    /// True when the set was kept without every window that this step has in
    /// its part of the recording: an Analyse stopped or still going, or only
    /// the live view's readings. Regenerate can then find more.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unfinished: bool,
}

/// Bird boxes: the model that found them, and the Call detection tab's
/// settings that picked and merged them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxSettings {
    pub model_urls: Vec<String>,
    /// "Minimum box confidence".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_confidence: Option<f32>,
    /// "One box per": call or phrase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub one_box_per: Option<BoxPer>,
}

/// One bird box per call or per phrase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BoxPer {
    Call,
    Phrase,
}

/// Which of the noise scan's results were in a Birds and bats set: each is
/// there only once its scan has finished.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseScanKept {
    /// Low rumble, handling noise, square waves and modulated signals.
    pub finished: bool,
    /// The low-gain ADC stretches of a 32-bit float file.
    pub low_gain: bool,
}

/// What each stage of Birds and bats used. A stage whose results were not
/// in the set (it does not run on the recording, or had not finished) is
/// left out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CombinedSettings {
    /// The in-built detector's version (`calls-4`), with `calls`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detector: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calls: Option<CallScanParams>,
    /// Written by every version with Regenerate for Birds and bats.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub noise_scan: Option<NoiseScanKept>,
    /// With `min_confidence`, the minimum confidence of the sounds that
    /// are not birds (sound boxes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub birdnet_v3: Option<ClassifierSettings>,
    /// Written only when the boxes had been found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bird_boxes: Option<BoxSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battybirdnet: Option<ClassifierSettings>,
    /// True when the set was kept before every stage had finished: a run
    /// stopped or still going, or sounds not measured yet. Regenerate would
    /// not give the same set, so it is not offered.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unfinished: bool,
}

/// What Regenerate of a Birds and bats set runs: every stage its record
/// has, with the settings recorded for it.
#[derive(Clone, Debug, PartialEq)]
pub struct CombinedPlan {
    pub calls: Option<CallScanParams>,
    pub noise: NoiseScanKept,
    /// BirdNET+ V3.0's settings, with its minimum confidence.
    pub birdnet_v3: Option<(ClassifierSettings, f32)>,
    /// Bird boxes' minimum box confidence and box size.
    pub bird_boxes: Option<(f32, BoxPer)>,
    /// BattyBirdNET's region, settings and minimum confidence.
    pub battybirdnet: Option<(crate::classifier::BatScope, ClassifierSettings, f32)>,
    pub keep: CombinedKeep,
}

/// Why a Birds and bats set's record can't be regenerated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CombinedProblem {
    /// Not a Birds and bats record, or settings this version can't read.
    Unreadable,
    /// Settings the record does not have (sets kept before Birds and bats
    /// had Regenerate), by the names the Settings list uses.
    Missing(Vec<&'static str>),
    /// Kept before every stage had finished ([`CombinedSettings::unfinished`]).
    Unfinished,
}

/// What Regenerate of the Birds and bats set of `record` runs.
pub fn combined_parts(record: &KeptRecord) -> Result<CombinedPlan, CombinedProblem> {
    use CombinedProblem::*;
    if maker_of(&record.id) != Maker::BirdsAndBats {
        return Err(Unreadable);
    }
    let s: CombinedSettings = read(&record.settings).ok_or(Unreadable)?;
    let keep: CombinedKeep = read(&record.kept).ok_or(Unreadable)?;
    let mut missing = Vec::new();
    if s.calls.is_some() && s.detector.is_none() {
        missing.push("Detector");
    }
    if s.noise_scan.is_none() {
        missing.push("Noise scan");
    }
    let v3_min = s.birdnet_v3.as_ref().map(|c| c.min_confidence);
    if v3_min == Some(None) {
        missing.push("BirdNET+ V3.0 minimum confidence");
    }
    let boxes = s
        .bird_boxes
        .as_ref()
        .map(|b| b.min_confidence.zip(b.one_box_per));
    if boxes == Some(None) {
        missing.push("Bird box settings");
    }
    if !missing.is_empty() {
        return Err(Missing(missing));
    }
    if s.unfinished {
        return Err(Unfinished);
    }
    let battybirdnet = match &s.battybirdnet {
        Some(b) => Some((
            scope_of(b.region.as_deref().ok_or(Unreadable)?).ok_or(Unreadable)?,
            b.clone(),
            b.min_confidence.ok_or(Unreadable)?,
        )),
        None => None,
    };
    Ok(CombinedPlan {
        calls: s.calls,
        noise: s.noise_scan.unwrap_or_default(),
        birdnet_v3: s
            .birdnet_v3
            .and_then(|c| c.min_confidence.map(|m| (c, m))),
        bird_boxes: boxes.flatten(),
        battybirdnet,
        keep,
    })
}


/// Birds and bats' Keep options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CombinedKeep {
    pub include_noise: bool,
}

/// `value` read as `T`, or `None` when it is missing or this version cannot
/// read it. Missing keys inside it take their defaults.
pub fn read<T: for<'de> Deserialize<'de>>(value: &Value) -> Option<T> {
    if value.is_null() {
        return None;
    }
    yaml_serde::from_value(value.clone()).ok()
}

/// The classifier `record`'s settings name, with the settings and Keep
/// options. `None` when they can't be read, and for BattyBirdNET without a
/// region this version knows.
pub fn classifier_parts(
    record: &KeptRecord,
) -> Option<(crate::classifier::ModelChoice, ClassifierSettings, ClassifierKeep)> {
    use crate::classifier::ModelChoice;
    let Maker::Classifier(method) = maker_of(&record.id) else {
        return None;
    };
    let s: ClassifierSettings = read(&record.settings)?;
    let k: ClassifierKeep = read(&record.kept)?;
    let choice = match s.method.unwrap_or(method) {
        Method::BirdNet => ModelChoice::BirdNet,
        Method::Perch => ModelChoice::Perch,
        Method::BirdNetV3 => ModelChoice::BirdNetV3,
        Method::Bats => ModelChoice::Bats(scope_of(s.region.as_deref()?)?),
    };
    Some((choice, s, k))
}

/// The in-built detector's settings and Keep options in a record.
pub fn call_parts(record: &KeptRecord) -> Option<(CallScanParams, CallKeep)> {
    Some((read(&record.settings)?, read(&record.kept)?))
}

// ── Text ───────────────────────────────────────────────────────────────────

const NBSP: char = '\u{a0}';

/// A number with no trailing zeros, at most `decimals` places, then a
/// no-break space and `unit`.
pub fn with_unit(value: f64, decimals: usize, unit: &str) -> String {
    let mut s = format!("{value:.decimals$}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    format!("{s}{NBSP}{unit}")
}

fn khz(hz: f64) -> String {
    crate::format_units::khz(hz.round() as i64, 2)
}

fn on_off(b: bool) -> String {
    if b { "On" } else { "Off" }.to_string()
}

fn what_name(what: AnnotateWhat) -> &'static str {
    match what {
        AnnotateWhat::Calls => "Calls",
        AnnotateWhat::Trains => "Trains",
        AnnotateWhat::TrainsWithCalls => "Trains with nested calls",
    }
}

/// One setting: its label, and its value with its unit.
pub type Row = (&'static str, String);

/// How many of [`call_rows`] the Call detection tab has sliders for: they
/// come first.
const TAB_ROWS: usize = 5;

/// The detector's settings as rows, in the order the Call detection tab
/// shows the ones it has, then the others.
pub fn call_rows(p: &CallScanParams) -> Vec<Row> {
    let mut rows = vec![
        ("Lowest bat frequency", khz(p.min_bat_hz.into())),
        ("Threshold", with_unit(p.threshold_db.into(), 1, "dB")),
        ("Min duration", with_unit(p.min_call_ms.into(), 2, "ms")),
        ("Max duration", with_unit(p.max_call_ms.into(), 1, "ms")),
        ("Train gap", with_unit(p.trains.max_gap_s, 3, "s")),
        ("End threshold", with_unit(p.release_db.into(), 1, "dB")),
        (
            "Min gap between calls",
            with_unit(p.merge_gap_ms.into(), 2, "ms"),
        ),
        // Each label and its value fit one line of the sidebar at its
        // default width (about 27 characters), so the shorter names.
        (
            FREQ_RANGE,
            format!("\u{2212}{}", with_unit(p.range_db.into(), 1, "dB")),
        ),
        (
            CONTOUR_MARGIN,
            format!("\u{b1}{}", khz(p.contour_margin_hz.into())),
        ),
        (
            "Contour dynamic range",
            with_unit(p.contour_range_db.into(), 1, "dB"),
        ),
        (MAX_FREQ_STEP, khz(p.trains.max_freq_step_hz.into())),
        ("Min calls in a train", p.trains.min_calls.to_string()),
    ];
    if let Some(hi) = p.band_hi_hz {
        rows.push(("Highest frequency", khz(hi.into())));
    }
    rows
}

const FREQ_RANGE: &str = "Frequency range at";
const CONTOUR_MARGIN: &str = "Contour margin";
const MAX_FREQ_STEP: &str = "Max freq step in a train";

/// The hover text of the detector's settings whose labels need more than
/// their name, by label.
pub fn call_tips(p: &CallScanParams) -> Vec<(&'static str, String)> {
    vec![
        (
            "End threshold",
            format!(
                "A call continues while its level is at least {} above the noise floor.",
                with_unit(p.release_db.into(), 1, "dB")
            ),
        ),
        (
            "Min gap between calls",
            format!(
                "Quiet gaps shorter than {} join the calls on either side into one call.",
                with_unit(p.merge_gap_ms.into(), 2, "ms")
            ),
        ),
        (
            FREQ_RANGE,
            format!(
                "A call's lowest and highest frequency are measured where its level is {} below its peak.",
                with_unit(p.range_db.into(), 1, "dB")
            ),
        ),
        (
            CONTOUR_MARGIN,
            format!(
                "The contour is searched in the call's frequency range plus {} above and below.",
                khz(p.contour_margin_hz.into())
            ),
        ),
        (
            MAX_FREQ_STEP,
            format!(
                "Largest change in peak frequency from one call to the next that still counts as the same train: {}.",
                khz(p.trains.max_freq_step_hz.into())
            ),
        ),
    ]
}

/// The rows of the settings the Call detection tab shows that differ
/// between `recorded` and `now`: label, recorded value, value now.
pub fn call_differences(
    recorded: &CallScanParams,
    now: &CallScanParams,
) -> Vec<(&'static str, String, String)> {
    call_rows(recorded)
        .into_iter()
        .zip(call_rows(now))
        .take(TAB_ROWS)
        .filter(|((_, a), (_, b))| a != b)
        .map(|((label, a), (_, b))| (label, a, b))
        .collect()
}

/// The file name at the end of a model's URL.
fn file_name(url: &str) -> String {
    url.rsplit('/').next().unwrap_or(url).to_string()
}

/// The label of the row of the model file `url` in a list of `count` model
/// files: "Model" for a method's only file; for a method with two, what the
/// file is. BattyBirdNET's are named as the Call detection tab names them
/// ("Model on this device, … used by BirdNET and BattyBirdNET"; the credits'
/// "BattyBirdNET bat classifiers").
fn model_label(url: &str, count: usize) -> &'static str {
    use crate::classifier::catalog::{self, FileKind};
    if count < 2 {
        return "Model";
    }
    let name = file_name(url);
    match catalog::all_files().find(|f| f.id == name).map(|f| f.kind) {
        Some(FileKind::Backbone) => "BirdNET V2.4 model",
        Some(FileKind::BatHead(_)) => "Bat classifier",
        Some(FileKind::PerchEmbedding) => "Embedding model",
        Some(FileKind::PerchClassifier) => "Classifier",
        _ => "Model",
    }
}

fn classifier_rows(s: &ClassifierSettings) -> Vec<Row> {
    let mut rows = Vec::new();
    for url in &s.model_urls {
        rows.push((model_label(url, s.model_urls.len()), file_name(url)));
    }
    rows.push(("Step", with_unit(s.step_s, 4, "s")));
    if let Some(r) = &s.region {
        rows.push(("Region", region_value(r)));
    }
    if let Some(m) = s.min_confidence {
        rows.push(("Minimum confidence", format!("{m:.2}")));
    }
    rows
}

/// The scope a region's stem names.
pub fn scope_of(stem: &str) -> Option<BatScope> {
    if stem == BatScope::All.stem() {
        return Some(BatScope::All);
    }
    BatRegion::ALL
        .into_iter()
        .map(BatScope::Region)
        .find(|s| s.stem() == stem)
}

/// A region as the value of the Settings list's "Region" row: "All" for
/// all regions, else the region's name as the Call detection tab's Region
/// list has it ("UK", "USA East").
fn region_value(stem: &str) -> String {
    match scope_of(stem) {
        Some(BatScope::All) => "All".to_string(),
        Some(s) => s.label().to_string(),
        None => stem.to_string(),
    }
}

/// A region on the summary line: "All regions" as the tab's Region list has
/// it, or "Region UK".
fn region_summary(stem: &str) -> String {
    match scope_of(stem) {
        Some(BatScope::All) => BatScope::All.label().to_string(),
        _ => format!("Region {}", region_value(stem)),
    }
}

/// A group of rows under a heading (`None`: no heading).
pub type RowGroup = (Option<&'static str>, Vec<Row>);

/// Every setting in `record`, for "All settings": the maker's settings, the
/// Keep options, then the sample rate, detector and app version. `None` when
/// this version cannot read the maker's settings.
pub fn all_rows(record: &KeptRecord) -> Option<Vec<RowGroup>> {
    let mut groups: Vec<RowGroup> = Vec::new();
    match maker_of(&record.id) {
        Maker::Calls => {
            let (p, k) = call_parts(record)?;
            let mut rows = call_rows(&p);
            rows.push(("Kept", what_name(k.what).to_string()));
            rows.push(("Bat calls only", on_off(k.bat_calls_only)));
            rows.push(("Detector", record.id.clone()));
            groups.push((None, rows));
        }
        Maker::Classifier(_) => {
            let s: ClassifierSettings = read(&record.settings)?;
            let k: ClassifierKeep = read(&record.kept)?;
            let mut rows = classifier_rows(&s);
            rows.push(("Minimum confidence", format!("{:.2}", k.min_confidence)));
            if k.mark_unlikely_here {
                rows.push(("Mark birds unlikely here", on_off(true)));
            }
            rows.push((
                "Kept",
                if k.merge_neighbours {
                    "Merge neighbours"
                } else {
                    "One per window"
                }
                .to_string(),
            ));
            groups.push((None, rows));
        }
        Maker::BirdsAndBats => {
            let s: CombinedSettings = read(&record.settings)?;
            let k: CombinedKeep = read(&record.kept).unwrap_or_default();
            if let Some(p) = &s.calls {
                let mut rows = call_rows(p);
                if let Some(d) = &s.detector {
                    rows.push(("Detector", d.clone()));
                }
                groups.push((Some("In-built bat call detection"), rows));
            }
            if let Some(c) = &s.birdnet_v3 {
                groups.push((Some("BirdNET+ V3.0"), classifier_rows(c)));
            }
            if let Some(b) = &s.bird_boxes {
                let mut rows: Vec<Row> = b
                    .model_urls
                    .iter()
                    .map(|u| ("Model", file_name(u)))
                    .collect();
                if let Some(m) = b.min_confidence {
                    rows.push(("Minimum box confidence", format!("{m:.2}")));
                }
                if let Some(per) = b.one_box_per {
                    rows.push((
                        "One box per",
                        match per {
                            BoxPer::Call => "Call",
                            BoxPer::Phrase => "Phrase",
                        }
                        .to_string(),
                    ));
                }
                groups.push((Some("Bird boxes"), rows));
            }
            if let Some(c) = &s.battybirdnet {
                groups.push((Some("BattyBirdNET"), classifier_rows(c)));
            }
            let mut rows = Vec::new();
            if let Some(n) = s.noise_scan {
                let done = |d: bool| if d { "Done" } else { "Not done" }.to_string();
                rows.push(("Noise scan", done(n.finished)));
                if n.low_gain {
                    rows.push(("Low-gain ADC scan", done(true)));
                }
            }
            rows.push(("Include noise", on_off(k.include_noise)));
            groups.push((None, rows));
        }
        Maker::LowGain => groups.push((None, Vec::new())),
        Maker::Measured(p) => groups.push((None, (p.rows)(record)?)),
        Maker::Other => return None,
    }
    let mut last = Vec::new();
    if let Some(rate) = record.sample_rate_hz {
        last.push(("Sample rate", crate::format_units::sample_rate_khz(rate)));
    }
    if !record.app_version.is_empty() {
        last.push(("App version", record.app_version.clone()));
    }
    groups.push((None, last));
    Some(groups)
}

/// The part of the recording a set is of, and the two or three settings that
/// matter most, on one line: "1.250s–2.900s · Minimum confidence 0.25 · Step
/// 3 s". The times are at `rate`, the recording's sample rate now, as those of
/// the annotations are (a time expansion correction changes it). `None` for a
/// maker without settings, and when this version cannot read them.
pub fn summary(record: &KeptRecord, rate: u32) -> Option<String> {
    let part = record
        .part_secs(rate)
        .map(|(from, to)| crate::format_time::format_time_range(from, to, 3));
    let settings: Vec<String> = match maker_of(&record.id) {
        Maker::Calls => {
            let (p, _) = call_parts(record)?;
            vec![
                format!("Lowest bat frequency {}", khz(p.min_bat_hz.into())),
                format!("Threshold {}", with_unit(p.threshold_db.into(), 1, "dB")),
            ]
        }
        Maker::Classifier(_) => {
            let s: ClassifierSettings = read(&record.settings)?;
            let k: ClassifierKeep = read(&record.kept)?;
            let mut v = vec![format!("Minimum confidence {:.2}", k.min_confidence)];
            v.push(format!("Step {}", with_unit(s.step_s, 4, "s")));
            if let Some(r) = &s.region {
                v.push(region_summary(r));
            }
            v
        }
        Maker::BirdsAndBats => {
            let s: CombinedSettings = read(&record.settings)?;
            let mut v = Vec::new();
            if let Some(p) = &s.calls {
                v.push(format!("Lowest bat frequency {}", khz(p.min_bat_hz.into())));
            }
            if let Some(r) = s.battybirdnet.as_ref().and_then(|b| b.region.as_ref()) {
                v.push(region_summary(r));
            }
            let k: CombinedKeep = read(&record.kept).unwrap_or_default();
            v.push(format!(
                "Include noise {}",
                on_off(k.include_noise).to_lowercase()
            ));
            v
        }
        Maker::Measured(p) => return p.summary(record, rate),
        Maker::LowGain | Maker::Other => return None,
    };
    let line: Vec<String> = part.into_iter().chain(settings).collect();
    Some(line.join(" \u{00B7} "))
}

/// The channels part of the "Made" line: "Channels 1 + 2 mixed", "Channel
/// 3", "Stereo mix of 6 channels", "Channels 1 and 2 separately". `None` for
/// a recording with one channel, and when the form cannot be read.
pub fn channels_text(c: &ChannelsRead) -> Option<String> {
    let list = |sep: &str| {
        c.channels
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(sep)
    };
    Some(match (c.channels.len(), c.mix) {
        (0, _) => return None,
        (1, None) if c.channels == [1] => return None,
        (1, _) => format!("Channel {}", c.channels[0]),
        (n, Some(ChannelMix::StereoMix)) => format!("Stereo mix of {n} channels"),
        (_, Some(ChannelMix::Difference)) => "Left minus right".to_string(),
        (_, Some(ChannelMix::Separate)) => format!("Channels {} separately", list(" and ")),
        _ => format!("Channels {} mixed", list(" + ")),
    })
}

/// A record's date as "9 Dec 2026", from its ISO 8601 time; the text as it
/// is when it is not one.
pub fn date_text(iso: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = iso.get(..10).unwrap_or("");
    let mut parts = date.split('-');
    let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else {
        return iso.to_string();
    };
    match (y.parse::<u32>(), m.parse::<usize>(), d.parse::<u32>()) {
        (Ok(y), Ok(m @ 1..=12), Ok(d)) => format!("{d} {} {y}", MONTHS[m - 1]),
        _ => iso.to_string(),
    }
}

/// A record's time of day as "14:32", from its ISO 8601 time (as written, in
/// UTC). `None` when it has none.
pub fn time_text(iso: &str) -> Option<String> {
    let t = iso.get(11..16)?;
    let ok = matches!(iso.as_bytes().get(10), Some(b'T') | Some(b' '))
        && t.as_bytes()[2] == b':'
        && t[..2].parse::<u32>().is_ok()
        && t[3..].parse::<u32>().is_ok();
    ok.then(|| t.to_string())
}

/// True when the record was made by an earlier version of the in-built
/// detector than this one.
pub fn older_detector(id: &str) -> bool {
    let version = |v: &str| v.rsplit('-').next().and_then(|n| n.parse::<u32>().ok());
    is_detector_id(id) && version(id) < version(DETECTOR_ID)
}
