//! The Data analysis report: every test result as a row with its answer
//! first, then how the test works, which samples it used and its raw numbers.
//!
//! The panel and "Copy report" both render this one structure, so they
//! cannot disagree. Wording lives here, not in the panel.

use crate::audio::source::DEFAULT_ANALYSIS_WINDOW_SECS;
use crate::bit_charts::{self, samples_text, share_text, BitCharts, BitView};
use crate::bit_depth_certainty::{
    self, pieces_text, BitDepthCertainty, BitDepthKind, CertaintyLevel, FactKind, AUDIOMOTH_HOW,
    PIPISTRELLE_HOW,
};
use crate::device_hint;
use crate::devices::{self, AdcSource, Expect, KnownDevice};
use crate::dsp::audiomoth::{self, AudioMothResult, AudioMothVerdict};
use crate::dsp::bit_analysis::{BitAnalysis, BitCaution};
use crate::dsp::effective_nyquist::{EffectiveNyquistResult, EffectiveNyquistVerdict};
use crate::dsp::firmware_test::{Unfit, MIN_SAMPLES};
use crate::dsp::float_grid::{FloatGridResult, FloatGridVerdict, LowGainChannel};
use crate::dsp::lsb_autocorr::{LsbAutocorrResult, LsbVerdict};
use crate::dsp::pipistrelle::{self, PipistrelleResult, PipistrelleVerdict};
use crate::dsp::wsnr::WsnrResult;
use crate::types::AudioFormat;

/// How a row should be marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// A measurement agrees with what is known about the recorder.
    Confirmed,
    /// Something the reader should look at.
    Warning,
    /// No result: not tested, or not known.
    Muted,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// What the row is about. Empty for a row that is one statement.
    pub label: String,
    /// The answer.
    pub value: String,
    pub tone: Tone,
    /// How sure the result is: "certain", "likely", "a hint".
    pub badge: Option<String>,
    /// A second line under the answer.
    pub note: Option<String>,
    /// Why there is no result. Empty when there is one.
    pub reason: String,
    /// How the test works. Empty when there is nothing to explain.
    pub how: String,
    /// Which samples the test used, when not all the analysed samples.
    pub data: String,
    /// Raw numbers: label and value.
    pub numbers: Vec<(String, String)>,
    /// A link to a source: label and address.
    pub link: Option<(String, String)>,
    /// The result is from part of the file and can change when a check of
    /// the whole file that is still running ends. The panel shows it in a
    /// lighter style until then.
    pub provisional: bool,
}

impl Row {
    fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Row {
            label: label.into(),
            value: value.into(),
            tone: Tone::Plain,
            badge: None,
            note: None,
            reason: String::new(),
            how: String::new(),
            data: String::new(),
            numbers: Vec::new(),
            link: None,
            provisional: false,
        }
    }
    fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
    fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }
    fn reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = reason.into();
        self
    }
    fn how(mut self, how: impl Into<String>) -> Self {
        self.how = how.into();
        self
    }
    fn data(mut self, data: impl Into<String>) -> Self {
        self.data = data.into();
        self
    }
    fn number(mut self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.numbers.push((label.into(), value.into()));
        self
    }
    fn badge(mut self, certainty: CertaintyLevel) -> Self {
        self.badge = Some(certainty.label().to_string());
        self
    }
    /// The row has something to show when opened.
    pub fn has_detail(&self) -> bool {
        !self.reason.is_empty()
            || !self.how.is_empty()
            || !self.data.is_empty()
            || !self.numbers.is_empty()
    }
}

/// Stable names for the groups, so the panel can place its own widgets
/// (the bit charts go in `SampleValues`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKey {
    Recorder,
    /// Tests that look for one recorder's firmware in the audio.
    RecorderTests,
    /// Above and below zero, and how often each bit is 1.
    SampleValues,
    Bits,
    Level,
    Frequency,
    Quality,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub key: GroupKey,
    pub title: &'static str,
    /// A line under the heading that applies to every row: which part of
    /// the file the group's figures cover, when that differs from the line
    /// at the top of the report.
    pub note: Option<String>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataReport {
    /// Which part of the file every test read, in one line.
    pub scope: String,
    pub groups: Vec<Group>,
    /// The end of the `SampleValues` group. `None` for a lossy file.
    pub bit_charts: Option<BitCharts>,
    /// The known device the file names, for the panel to draw or link.
    pub device: Option<&'static KnownDevice>,
}

/// Which samples were analysed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scope {
    pub analysed_secs: f64,
    pub total_secs: f64,
    pub samples: usize,
    pub channels: u32,
}

impl Scope {
    pub fn whole_file(&self) -> bool {
        self.analysed_secs >= self.total_secs - 1e-6
    }

    /// The whole file was analysed with "Analyse whole file": it is longer
    /// than the part the tests read at first. The group notes that said
    /// "Whole file" before still say it, so the rows under them stay put.
    pub fn whole_on_request(&self) -> bool {
        self.whole_file() && self.total_secs > DEFAULT_ANALYSIS_WINDOW_SECS + 1e-6
    }

    pub fn line(&self) -> String {
        let mut line = if self.whole_file() {
            format!(
                "Analysed: the whole file, {} ({} samples)",
                secs_text(self.total_secs),
                count(self.samples as u64)
            )
        } else {
            format!(
                "Analysed: the first {} of {} ({} samples)",
                secs_text(self.analysed_secs),
                secs_text(self.total_secs),
                count(self.samples as u64)
            )
        };
        if self.channels > 1 {
            line.push_str(&format!(", channel 1 of {}", self.channels));
        }
        line
    }
}

/// Peak, average and offset of the analysed samples.
pub use crate::dsp::level_stats::LevelStats;

/// Where the recorder's name came from.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceClaim {
    /// The name as the metadata gives it.
    pub text: String,
    /// "the file's GUANO metadata", "Xeno-canto".
    pub source: String,
}

pub struct ReportInput<'a> {
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub is_float: bool,
    pub format: AudioFormat,
    pub scope: Scope,
    pub claim: Option<DeviceClaim>,
    pub levels: Option<&'a LevelStats>,
    pub bit: Option<&'a BitAnalysis>,
    pub lsb: Option<&'a LsbAutocorrResult>,
    pub pip: Option<&'a PipistrelleResult>,
    pub am: Option<&'a AudioMothResult>,
    pub nyq: Option<&'a EffectiveNyquistResult>,
    pub float_grid: &'a [FloatGridResult],
    /// Where each channel was on a dual-ADC recorder's low-gain ADC, from a
    /// scan of the whole file (not only the analysed samples).
    pub low_gain: LowGainInput<'a>,
    /// The analysed channel's levels from the reading of the whole file that
    /// starts when the file is opened.
    pub whole_levels: WholeLevels<'a>,
    pub wsnr: Option<&'a WsnrResult>,
    /// Xeno-canto's A to E quality rating, for Xeno-canto files.
    pub xc_rating: Option<char>,
    /// How the bit charts show samples below zero.
    pub bit_view: BitView,
}

/// The scan of a 32-bit float file's whole file: each channel's steps, and
/// where a dual-ADC recorder used its low-gain ADC. Its steps also replace
/// the analysed part's in the Bit depth group once it is done, when only
/// part of the file was analysed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LowGainInput<'a> {
    /// Not a 32-bit float file, or the scan has not started.
    None,
    /// Started, with no progress yet.
    Measuring,
    /// Running: the percent of the scan done (both of its passes, the
    /// steps and then the stretches).
    Checking(u32),
    /// Per channel.
    Done(&'a [LowGainChannel]),
}

/// The analysed channel's levels over the whole file, measured while the
/// file is read from start to end. The Level group shows them in place of
/// the analysed part's once they cover more of the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WholeLevels<'a> {
    /// No reading.
    None,
    /// The reading ended without reading every sample (a part could not be
    /// read, or the file's length was only estimated). The group keeps the
    /// analysed part's figures.
    Stopped,
    /// The reading is running: the figures for the first `secs` seconds of
    /// the file, when there are any yet.
    Reading {
        levels: Option<&'a LevelStats>,
        secs: f64,
    },
    /// Every sample was read.
    Done(&'a LevelStats),
}

/// Which samples the float step results in the Bit depth group came from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FloatScope {
    Analysed,
    /// The analysed part, while the whole file is being scanned.
    Checking,
    WholeFile,
}

/// The float step results the Bit depth group uses, per channel, and which
/// samples they came from.
fn float_steps<'b>(
    input: &'b ReportInput,
) -> (std::borrow::Cow<'b, [FloatGridResult]>, FloatScope) {
    use std::borrow::Cow;
    if input.float_grid.is_empty() || input.scope.whole_file() {
        return (Cow::Borrowed(input.float_grid), FloatScope::Analysed);
    }
    match input.low_gain {
        LowGainInput::Done(channels) if channels.len() == input.float_grid.len() => (
            Cow::Owned(channels.iter().map(|c| c.grid.clone()).collect()),
            FloatScope::WholeFile,
        ),
        LowGainInput::Measuring | LowGainInput::Checking(_) => {
            (Cow::Borrowed(input.float_grid), FloatScope::Checking)
        }
        _ => (Cow::Borrowed(input.float_grid), FloatScope::Analysed),
    }
}

/// "", ", channels 1 and 2", ", channels 1 to 4".
fn channels_text(n: usize) -> String {
    match n {
        0 | 1 => String::new(),
        2 => ", channels 1 and 2".to_string(),
        n => format!(", channels 1 to {n}"),
    }
}

/// The "Samples used" line of the float step results.
fn float_data(input: &ReportInput, grids: &[FloatGridResult], scope: FloatScope) -> String {
    let n = grids.len();
    let per = if n > 1 { " per channel" } else { "" };
    let channels = channels_text(n);
    let total = secs_text(input.scope.total_secs);
    match scope {
        FloatScope::WholeFile => {
            let samples = (input.scope.total_secs * input.sample_rate as f64).round() as u64;
            format!(
                "Whole file: {total} ({} samples{per}){channels}",
                count(samples)
            )
        }
        _ if input.scope.whole_file() => format!(
            "Whole file: {total} ({} samples{per}){channels}",
            count(input.scope.samples as u64)
        ),
        _ => format!(
            "First {} of {total} ({} samples{per}){channels}",
            secs_text(input.scope.analysed_secs),
            count(input.scope.samples as u64)
        ),
    }
}

pub fn build(input: &ReportInput) -> DataReport {
    let device = input
        .claim
        .as_ref()
        .and_then(|c| devices::identify(&c.text));
    let (float_grid, float_scope) = float_steps(input);
    let bdc = match (input.bit, input.lsb) {
        (Some(bit), Some(lsb)) => Some(bit_depth_certainty::compose(
            input.bits_per_sample,
            input.is_float,
            input.format,
            bit,
            lsb,
            input.pip,
            input.am,
            &float_grid,
        )),
        _ => None,
    };

    // Bit depth is last because everything the whole-file step scan of a
    // 32-bit float file adds is in it: its list of facts grows from about 2
    // to 7 when the scan ends, and the Low-gain ADC rows are at its end. Any
    // group under it would move down while being read.
    let mut groups = vec![recorder_group(input, device, bdc.as_ref(), &float_grid)];
    if let Some(group) = input.bit.and_then(|bit| sample_values_group(input, bit)) {
        groups.push(group);
    }
    if let Some(levels) = input.levels {
        groups.push(level_group(input, levels, bdc.as_ref()));
    }
    if let Some(nyq) = input.nyq {
        if let Some(group) = frequency_group(input, nyq) {
            groups.push(group);
        }
    }
    if let Some(wsnr) = input.wsnr {
        groups.push(quality_group(wsnr, input.xc_rating));
    }
    let mut tests = Vec::new();
    if let Some(p) = input.pip {
        tests.push(pipistrelle_row(p, device, input));
    }
    if let Some(a) = input.am {
        tests.push(audiomoth_row(a, device, input));
    }
    if !tests.is_empty() {
        groups.push(Group {
            key: GroupKey::RecorderTests,
            title: "Firmware signature",
            rows: tests,
            note: None,
        });
    }
    if let (Some(bdc), Some(bit)) = (bdc.as_ref(), input.bit) {
        groups.push(bits_group(
            input,
            device,
            bdc,
            bit,
            &float_grid,
            float_scope,
        ));
    }
    DataReport {
        scope: input.scope.line(),
        groups,
        bit_charts: input
            .bit
            .filter(|_| !is_lossy(input))
            .and_then(|bit| bit_charts::bit_charts(bit, input.bit_view)),
        device,
    }
}

// ── Recorder ────────────────────────────────────────────────────────────

fn recorder_group(
    input: &ReportInput,
    device: Option<&'static KnownDevice>,
    bdc: Option<&BitDepthCertainty>,
    float_grid: &[FloatGridResult],
) -> Group {
    let mut rows = Vec::new();
    match &input.claim {
        Some(claim) => rows.push(
            Row::new("Recorder", claim.text.clone()).note(format!("Named in {}.", claim.source)),
        ),
        None => {
            rows.push(Row::new("Recorder", "Not named in the file's metadata").tone(Tone::Muted))
        }
    }

    if let Some(d) = device {
        let mut row = Row::new("Known to write", d.files);
        if !d.measured.is_empty() {
            row = row.note(d.measured);
        }
        if let Some(adc) = d.adc {
            let source = match adc.source {
                AdcSource::Maker => "stated by maker",
                AdcSource::Firmware => "from its firmware",
            };
            row = row.number("Converter (ADC)", format!("{}-bit ({source})", adc.bits));
        }
        if !d.rates.is_empty() {
            row = row.number(
                "Sample rates",
                d.rates
                    .iter()
                    .map(|r| rate_text(*r))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        if let Some((label, url)) = d.sources.first() {
            row.link = Some((label.to_string(), url.to_string()));
        }
        rows.push(row);

        if !d.rates.is_empty() && !d.rates.contains(&input.sample_rate) {
            rows.push(
                Row::new(
                    "Sample rate",
                    format!(
                        "{} is not a known rate for the {}",
                        rate_text(input.sample_rate),
                        d.name
                    ),
                )
                .note(
                    "The file may have been resampled or slowed down, or the known rates may \
                     be incomplete.",
                ),
            );
        }
    }

    // With no recorder to compare, name the known recorders that write files like this.
    // Only when no known recorder is named, or the named one does not fit.
    let other_recorders = match device.zip(bdc) {
        Some((d, b)) => compare(d, b).0 == Tone::Warning,
        None => device.is_none(),
    };
    if other_recorders {
        if let Some(bdc) = bdc {
            if let Some((label, names)) = recorders_like(bdc.kind) {
                rows.push(Row::new(label, names.join(", ")));
            }
        }
        let by_rate = devices::with_unusual_rate(input.sample_rate);
        if device.is_none() && !by_rate.is_empty() {
            rows.push(Row::new(
                format!("Recorders known to use {}", rate_text(input.sample_rate)),
                by_rate
                    .iter()
                    .map(|d| d.name)
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
    }

    // The analysed part's steps as well as the whole file's: once the
    // whole-file scan replaces them, a row shown from the first 30 s stays,
    // so the groups below do not move up. (It can still appear late, when
    // only the whole file has the step.)
    if input
        .float_grid
        .iter()
        .chain(float_grid)
        .any(device_hint::has_x8_fine_step)
    {
        rows.push(
            Row::new(
                "Step size",
                "Matches test recordings from a TASCAM Portacapture X8",
            )
            .badge(CertaintyLevel::Suggestive)
            .how(
                "The smallest step between sample values is within 0.01% of 2^-21. Test \
                 recordings from a TASCAM Portacapture X8 (firmware 2.03) with external \
                 microphones have this step. Other 32-bit float recorders were not compared.",
            ),
        );
    }

    Group {
        key: GroupKey::Recorder,
        title: "Recorder",
        rows,
        note: None,
    }
}

/// The known recorders whose files look like `kind`, and what they have in
/// common.
fn recorders_like(kind: BitDepthKind) -> Option<(String, Vec<&'static str>)> {
    let (label, want) = match kind {
        BitDepthKind::ZeroPadded { bits } => (
            format!("Recorders known to write {bits}-bit samples"),
            Expect::ZeroPadded { bits: bits as u8 },
        ),
        BitDepthKind::Processed { bits: 12 } => (
            "Recorders known to have a 12-bit converter".to_string(),
            Expect::Processed { adc_bits: 12 },
        ),
        _ => return None,
    };
    let names: Vec<_> = devices::with_expectation(want).map(|d| d.name).collect();
    (!names.is_empty()).then_some((label, names))
}

// ── Firmware signature ──────────────────────────────────────────────────

/// What the two firmware tests need, for the reason a test can't apply.
struct FirmwareTest {
    /// "a sample rate from 8 to 384 kHz"
    rate: String,
    /// The quietest piece the test uses: its RMS, 1.0 = one 16-bit step.
    quietest_steps: f64,
}

/// Why a firmware test does not apply to this file, in a sentence or two.
fn unfit_text(why: Unfit, test: &FirmwareTest, skipped: usize, input: &ReportInput) -> String {
    match why {
        Unfit::Format => {
            let has = match (input.is_float, input.bits_per_sample) {
                (true, bits) => format!("This file is {bits}-bit float."),
                (false, bits) => format!("This file is {bits}-bit."),
            };
            format!("The test needs a 16-bit file. {has}")
        }
        Unfit::SampleRate => format!(
            "The test needs {}. This file's sample rate is {}.",
            test.rate,
            rate_text(input.sample_rate)
        ),
        Unfit::TooShort => format!(
            "The test needs at least {}. Only {} analysed.",
            samples_text(MIN_SAMPLES),
            match input.scope.samples {
                1 => "1 was".to_string(),
                n => format!("{} were", count(n as u64)),
            }
        ),
        // Without this check, 34 of 35 demo recordings with empty low bits
        // match, and nearly all of the 35 are from other recorders.
        Unfit::EmptyLowBits => {
            let empty = match input.lsb.map(|l| &l.verdict) {
                Some(LsbVerdict::ZeroPaddedNBit { padding_bits, .. }) if *padding_bits > 1 => {
                    format!("The lowest {padding_bits} bits of every analysed sample are 0")
                }
                _ => "The lowest bit of every analysed sample is 0".to_string(),
            };
            format!("{empty}, so the test can match even if the file is not from an AudioMoth.")
        }
        Unfit::TooQuiet => format!(
            "The sound is too quiet. The test tried {} spread over the analysed audio, and the \
             level (RMS) of each was under {}.",
            pieces_text(skipped),
            dbfs_text(db(test.quietest_steps / 32_768.0)),
        ),
    }
}

/// A firmware test's row: one word, with everything else in its detail.
/// `Err` holds why the test does not apply.
fn firmware_row(label: &str, answer: Result<(&str, Tone), String>) -> Row {
    match answer {
        Ok((value, tone)) => Row::new(label, value).tone(tone),
        Err(reason) => Row::new(label, "Not applicable")
            .tone(Tone::Muted)
            .reason(reason),
    }
}

/// The file does not store sample values: the samples are the decoder's. A
/// W4V file is lossy too, though it is decoded to 16-bit samples.
fn is_lossy(input: &ReportInput) -> bool {
    bit_depth_certainty::is_lossy_compressed(input.format, input.bits_per_sample)
}

/// Lossy compression changes the exact sample values that the firmware tests
/// need. `None` for a lossless file.
fn lossy_reason(input: &ReportInput) -> Option<String> {
    is_lossy(input).then(|| {
        format!(
            "The test needs the exact sample values that the recorder wrote. {} is a lossy \
             format, which does not keep them.",
            input.format
        )
    })
}

/// The number that says that recorders without the firmware match its test
/// too, with examples.
const OTHER_MATCHES: &str = "Other recorders";

/// A tick only when the file names a device with this firmware: files from
/// other recorders match these tests too.
fn match_tone(device: Option<&KnownDevice>, with_firmware: &[&str]) -> Tone {
    if device.is_some_and(|d| with_firmware.contains(&d.id)) {
        Tone::Confirmed
    } else {
        Tone::Plain
    }
}

fn pipistrelle_row(
    p: &PipistrelleResult,
    device: Option<&KnownDevice>,
    input: &ReportInput,
) -> Row {
    let test = FirmwareTest {
        rate: format!(
            "a sample rate within {:.0}% of {}",
            pipistrelle::SAMPLE_RATE_HARD_GATE * 100.0,
            rate_text(pipistrelle::NATIVE_SAMPLE_RATE)
        ),
        quietest_steps: pipistrelle::SIGNAL_STDEV_GATE,
    };
    let answer = match (&p.verdict, lossy_reason(input)) {
        (_, Some(lossy)) => Err(lossy),
        (PipistrelleVerdict::Match, _) => {
            Ok(("Match", match_tone(device, &["pippyg", "pipistrelle"])))
        }
        (PipistrelleVerdict::Possible, _) => Ok(("Partial match", Tone::Plain)),
        (PipistrelleVerdict::NoMatch, _) => Ok(("No match", Tone::Muted)),
        (PipistrelleVerdict::NotApplicable(why), _) => {
            Err(unfit_text(*why, &test, p.windows_skipped_silent, input))
        }
    };
    let tested = answer.is_ok();
    let mut row = firmware_row("Pipistrelle", answer).how(format!(
        "{PIPISTRELLE_HOW} Devices with this firmware: {}.",
        device_hint::PIPISTRELLE_FAMILY.join(", ")
    ));
    if tested {
        let pct = |share: f64| format!("{:.0}%", share * 100.0);
        row = row
            .data(bit_depth_certainty::firmware_data(
                p.windows_used,
                p.windows_skipped_silent,
            ))
            .number(
                "Difference after filtering again",
                format!(
                    "{:.2}% of the signal's level (a match is under {}, a partial match under {})",
                    p.best_normalized_residual * 100.0,
                    pct(pipistrelle::RESIDUAL_MATCH_THRESHOLD),
                    pct(pipistrelle::RESIDUAL_POSSIBLE_THRESHOLD),
                ),
            )
            .number(
                "Results inside 0 to 4095",
                format!(
                    "{} (a match needs 100%, a partial match over {})",
                    ratio_text(p.best_in_range_frac),
                    pct(pipistrelle::IN_RANGE_POSSIBLE_THRESHOLD),
                ),
            );
        if p.verdict != PipistrelleVerdict::NoMatch {
            row = row.number(
                OTHER_MATCHES,
                format!(
                    "Many 16-bit files at {} match too, for example from AudioMoth and \
                     Pettersson D1000X.",
                    rate_text(pipistrelle::NATIVE_SAMPLE_RATE)
                ),
            );
        }
        if let Some(cut) = p.best_db_cut {
            row = row.number(
                "Best-fitting filter setting",
                format!(
                    "dBcut {cut} (a match needs dBcut {}, the firmware's default)",
                    pipistrelle::DEFAULT_DB_CUT
                ),
            );
        }
        // The firmware has one filter setting per dBcut value.
        for score in &p.per_preset {
            row = row.number(
                format!("Setting dBcut {}", score.db_cut),
                format!(
                    "difference {:.2}%, inside 0 to 4095 {}",
                    score.normalized_residual * 100.0,
                    ratio_text(score.in_range_frac)
                ),
            );
        }
    }
    row
}

fn audiomoth_row(a: &AudioMothResult, device: Option<&KnownDevice>, input: &ReportInput) -> Row {
    let test = FirmwareTest {
        rate: format!(
            "a sample rate from {} to {}, the range AudioMoth records at",
            rate_text(audiomoth::MIN_SAMPLE_RATE),
            rate_text(audiomoth::MAX_SAMPLE_RATE)
        ),
        quietest_steps: audiomoth::SIGNAL_STDEV_GATE,
    };
    let answer = match (&a.verdict, lossy_reason(input)) {
        (_, Some(lossy)) => Err(lossy),
        (AudioMothVerdict::Match, _) => Ok(("Match", match_tone(device, &["audiomoth"]))),
        (AudioMothVerdict::Possible, _) => Ok(("Partial match", Tone::Plain)),
        (AudioMothVerdict::NoMatch, _) => Ok(("No match", Tone::Muted)),
        (AudioMothVerdict::NotApplicable(why), _) => {
            Err(unfit_text(*why, &test, a.windows_skipped_silent, input))
        }
    };
    let tested = answer.is_ok();
    let mut row = firmware_row("AudioMoth", answer).how(AUDIOMOTH_HOW);
    if let Some(best) = a.best.as_ref().filter(|_| tested) {
        row = row
            .data(bit_depth_certainty::firmware_data(
                a.windows_used,
                a.windows_skipped_silent,
            ))
            .number(
                "Best-fitting setting",
                format!("cut-off {} Hz, gain {:.1}", best.cutoff_hz, best.gain_total),
            )
            .number(
                "Average distance from a whole number",
                format!(
                    "{:.3} (a match is under {:.2}, a partial match under {:.2}; unrelated \
                     audio gives 0.25)",
                    best.mean_abs_frac,
                    audiomoth::MATCH_THRESHOLD,
                    audiomoth::POSSIBLE_THRESHOLD
                ),
            );
        if a.verdict != AudioMothVerdict::NoMatch {
            row = row.number(
                OTHER_MATCHES,
                "Some files match too, for example from Song Meter Mini Bat (firmware 2 or \
                 later) and Song Meter Mini Bat 2.",
            );
        }
    }
    row
}

// ── Bit depth ───────────────────────────────────────────────────────────

/// How the measured bit depth compares with what the named device writes.
/// `Tone::Confirmed` when they agree, `Warning` when they differ.
fn compare(d: &KnownDevice, bdc: &BitDepthCertainty) -> (Tone, String) {
    let c = bdc.container_bits;
    let name = d.name;
    match (d.expect, bdc.kind) {
        (Expect::Unknown, _) | (_, BitDepthKind::Lossy) => (Tone::Plain, String::new()),
        (_, BitDepthKind::Unresolved) => (
            Tone::Muted,
            format!("The tests could not check this against the {name}."),
        ),
        (Expect::Processed { .. } | Expect::ZeroPadded { .. }, _) if c != 16 => (
            Tone::Plain,
            format!(
                "The {name} writes 16-bit files, so this {c}-bit file was converted after \
                 recording."
            ),
        ),
        (Expect::ZeroPadded { bits }, BitDepthKind::ZeroPadded { bits: found })
            if bits as u16 == found =>
        {
            (
                Tone::Confirmed,
                format!("Matches the {name}, which writes {bits}-bit samples."),
            )
        }
        (Expect::ZeroPadded { bits }, BitDepthKind::ZeroPadded { bits: found }) => (
            Tone::Warning,
            format!("The {name} writes {bits}-bit samples, not {found}-bit."),
        ),
        (Expect::ZeroPadded { bits }, BitDepthKind::FullDepth) => (
            Tone::Warning,
            format!(
                "The {name} writes {bits}-bit samples, but this file uses all {c} bits. \
                 The file may have been edited or converted, or it came from another recorder."
            ),
        ),
        (Expect::ZeroPadded { bits }, _) => (
            Tone::Plain,
            format!(
                "The {name} writes {bits}-bit samples. This file's low bits are filled in, \
                 which later firmware or editing can do."
            ),
        ),
        // A tick only for a 16-bit file whose measured converter size is the
        // recorder's, give or take a bit.
        (
            Expect::Processed { adc_bits },
            BitDepthKind::Processed { bits }
            | BitDepthKind::ZeroPadded { bits }
            | BitDepthKind::QuietZeroPadded { bits },
        ) if c == 16 && bits.abs_diff(adc_bits as u16) <= 1 => (
            Tone::Confirmed,
            format!("Matches the {name}, which has a {adc_bits}-bit converter."),
        ),
        (Expect::Processed { adc_bits }, _) => (
            Tone::Plain,
            format!(
                "The {name} has a {adc_bits}-bit converter and filters its readings, \
                 so its files can use all {c} bits."
            ),
        ),
        (Expect::FullDepth, BitDepthKind::FullDepth) => (
            Tone::Confirmed,
            format!("Matches the {name}, which records all {c} bits."),
        ),
        (Expect::FullDepth, BitDepthKind::ZeroPadded { bits }) => (
            Tone::Warning,
            format!("The {name} records all {c} bits, but this file has {bits}-bit samples."),
        ),
        (Expect::FullDepth, _) => (Tone::Plain, String::new()),
        (Expect::Float, BitDepthKind::Float | BitDepthKind::FloatOfIntegers { .. }) => (
            Tone::Confirmed,
            format!("The {name} writes 32-bit float files."),
        ),
        (Expect::Float, _) => (Tone::Plain, String::new()),
    }
}

const WHOLE_FILE_STEPS_HOW: &str = "For the whole file, the step sizes are measured on \
    blocks spread over the file and on the loudest blocks. Clipped samples are counted across \
    the whole file.";

fn bits_group(
    input: &ReportInput,
    device: Option<&'static KnownDevice>,
    bdc: &BitDepthCertainty,
    bit: &BitAnalysis,
    float_grid: &[FloatGridResult],
    float_scope: FloatScope,
) -> Group {
    let mut rows = Vec::new();
    let mut head = Row::new("", bdc.headline.clone());
    let mut how = String::new();
    if !matches!(bdc.kind, BitDepthKind::Lossy | BitDepthKind::Float) {
        head = head.badge(bdc.certainty);
        how.push_str(
            "How sure each result is: \"certain\" follows from counting the analysed samples, \
             \"likely\" means a statistical test passed its threshold, and \"a hint\" is weak \
             evidence.",
        );
    }
    // The note under the heading says which part of the file the figures
    // cover. While the whole file is checked it also carries the check's
    // progress, right above the verdict, so the verdict reads as covering
    // the first 30 s with the rest still to come: the verdict can change
    // when the check ends (one fixed step can become two). No separate
    // progress row, and nothing that appears only once the check ends.
    // Which channels were used is in the "Samples used" line and in the
    // "Showing channel N only" fact, so the note gives only the time.
    let scope_note = match float_scope {
        FloatScope::Checking => {
            let percent = match input.low_gain {
                LowGainInput::Checking(p) => p,
                _ => 0,
            };
            if !how.is_empty() {
                how.push(' ');
            }
            how.push_str(&format!(
                "This line and the results under it cover the first {}. The whole file \
                 is being checked for step sizes and clipped samples. When that check \
                 ends, the results switch to the whole file and may change.",
                secs_text(input.scope.analysed_secs)
            ));
            Some(checking_note(input.scope.analysed_secs, percent))
        }
        FloatScope::WholeFile => Some("Whole file".to_string()),
        // A long float file's note said "Whole file" or "Checking the rest"
        // before "Analyse whole file".
        FloatScope::Analysed
            if input.scope.whole_on_request() && input.low_gain != LowGainInput::None =>
        {
            Some("Whole file".to_string())
        }
        FloatScope::Analysed => None,
    };
    head = head.how(how);
    // The verdict and the float step results can change when the whole-file
    // check ends. Set from the check itself rather than from `float_scope`,
    // which is `Analysed` until the float step results arrive.
    let provisional = !input.scope.whole_file()
        && matches!(
            input.low_gain,
            LowGainInput::Measuring | LowGainInput::Checking(_)
        );
    head.provisional = provisional;
    if let Some((tone, note)) = device
        .map(|d| compare(d, bdc))
        .filter(|(_, n)| !n.is_empty())
    {
        head = head.tone(tone).note(note);
    }
    let float_data = (!float_grid.is_empty()).then(|| float_data(input, float_grid, float_scope));
    if head.has_detail() && bit.effective_bits_f64 > 0.0 {
        head = head.number(
            "Information per sample, estimated",
            format!(
                "{:.1} bits (the entropy of each bit, added up; too high when some bits depend on \
                 others)",
                bit.effective_bits_f64
            ),
        );
    }
    rows.push(head);

    // A whole-file scan reads every sample but keeps only some of them for
    // the step sizes; the How text and the numbers say which.
    let whole_file_steps = (float_scope == FloatScope::WholeFile).then(|| {
        let checked = float_grid
            .iter()
            .map(|g| g.samples_checked)
            .max()
            .unwrap_or(0);
        let per = if float_grid.len() > 1 {
            " per channel"
        } else {
            ""
        };
        format!("up to {} samples{per}", count(checked as u64))
    });
    for fact in &bdc.facts {
        let float = fact.kind == FactKind::Float;
        let data = match (&float_data, float) {
            (Some(d), true) => d.clone(),
            _ => fact.data.clone(),
        };
        let how = match (&whole_file_steps, float) {
            (Some(_), true) => format!("{} {WHOLE_FILE_STEPS_HOW}", fact.how),
            _ => fact.how.clone(),
        };
        let mut row = Row::new("", fact.statement.clone())
            .badge(fact.certainty)
            .how(how)
            .data(data);
        row.numbers = fact.numbers.clone();
        row.provisional = provisional && float;
        if let (Some(n), true) = (&whole_file_steps, float) {
            row = row.number("Step sizes measured on", n.clone());
        }
        rows.push(row);
    }

    if !is_lossy(input) && bit.total_samples > 0 {
        if !input.is_float && bit.headroom_bits > 0 {
            rows.push(
                Row::new(
                    "Unused top bits",
                    format!(
                        "{} of {}: no sample is within {:.0} dB of full scale",
                        bit.headroom_bits,
                        input.bits_per_sample,
                        bit.headroom_bits as f64 * 6.02
                    ),
                )
                .how(
                    "Loud sound needs the top bits of a sample. Sound could be 6 dB louder for \
                     each unused bit before it clips. An unused top bit is 0 in samples above \
                     zero and 1 in samples below zero, by definition (two's complement).",
                ),
            );
        }
        for warning in &bit.warnings {
            rows.push(Row::new("", warning.clone()).tone(Tone::Warning));
        }
    }
    // Last, so the rows that arrive when the whole-file scan ends push
    // nothing down. The progress row only when the note above has no
    // progress (the whole file was analysed, and the scan only adds rows).
    rows.extend(low_gain_rows(input, float_scope != FloatScope::Checking));

    Group {
        key: GroupKey::Bits,
        title: "Bit depth",
        note: scope_note,
        rows,
    }
}

// ── Sample values ───────────────────────────────────────────────────────

/// Above and below zero, and the bits that behave oddly. The panel adds the
/// bit charts under these rows. A lossy file has the first row only, counted
/// on its decoded samples.
fn sample_values_group(input: &ReportInput, bit: &BitAnalysis) -> Option<Group> {
    if bit.total_samples == 0 {
        return None;
    }
    let pct = |n: usize| share_text(n, bit.total_samples);
    let skewed = bit
        .bit_cautions
        .first()
        .is_some_and(|c| c.iter().any(|x| matches!(x, BitCaution::SignBitSkewed)));
    let mut sign = Row::new(
        "Above and below zero",
        format!(
            "{} above, {} below, {} exactly zero",
            pct(bit.positive_total),
            pct(bit.negative_total),
            pct(bit.zero_total)
        ),
    )
    .how(
        "Sound swings above and below zero, so about half of the samples are expected on each \
         side. An uneven split usually means that the signal is shifted up or down (see Offset \
         under Level). Samples at exactly zero can be digital silence.",
    )
    .number("Samples above zero", count(bit.positive_total as u64))
    .number("Samples below zero", count(bit.negative_total as u64))
    .number("Samples exactly zero", count(bit.zero_total as u64));
    if skewed {
        sign = sign
            .tone(Tone::Warning)
            .note("Uneven. The signal may be shifted away from zero.");
    }
    let lossy = is_lossy(input);
    if lossy {
        sign = sign.data("The decoded samples. A lossy file does not store sample values.");
    }
    let mut rows = vec![sign];
    // The odd bits, whose cells in the charts are amber too.
    if !lossy {
        rows.extend(
            bit_caution_lines(bit)
                .into_iter()
                .map(|line| Row::new("", line).tone(Tone::Warning)),
        );
    }
    Some(Group {
        key: GroupKey::SampleValues,
        title: "Sample values",
        note: None,
        rows,
    })
}

/// Bits that behave oddly: "Bit 9: only 1 in the first or last second".
/// The sign bit's own caution is the "Above and below zero" row, so it is
/// left out here.
fn bit_caution_lines(a: &BitAnalysis) -> Vec<String> {
    a.bit_cautions
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(i, cs)| {
            let names: Vec<&str> = cs
                .iter()
                .filter_map(|c| match c {
                    BitCaution::SignBitSkewed => None,
                    BitCaution::Always1 => Some("always 1"),
                    BitCaution::OnlyInFade => Some("only 1 in the first or last second"),
                    BitCaution::VeryLowUsage => Some("rarely 1"),
                })
                .collect();
            let label = crate::dsp::bit_analysis::bit_label(i, a.bits_per_sample, a.is_float);
            (!names.is_empty()).then(|| format!("Bit {label}: {}", names.join(", ")))
        })
        .collect()
}

// ── Level ───────────────────────────────────────────────────────────────

/// The levels the Level group shows, and the note under the group's heading
/// that says which part of the file they cover. `None` for the note when the
/// analysed part is the whole file, or is all there is.
fn level_figures<'a>(
    input: &ReportInput<'a>,
    analysed: &'a LevelStats,
) -> (&'a LevelStats, Option<String>) {
    let first = |secs: f64| so_far_text(secs, input.scope.total_secs);
    let whole_analysed = input.scope.whole_file();
    match input.whole_levels {
        // Also when the whole file was analysed: the reading is the one
        // that reads every part of a streamed file.
        WholeLevels::Done(whole) => (
            whole,
            (!whole_analysed || input.scope.whole_on_request()).then(|| "Whole file".to_string()),
        ),
        _ if whole_analysed => (
            analysed,
            input
                .scope
                .whole_on_request()
                .then(|| "Whole file".to_string()),
        ),
        WholeLevels::Reading {
            levels: Some(part),
            secs,
        } if secs > input.scope.analysed_secs => (part, Some(first(secs))),
        WholeLevels::Reading { .. } => (analysed, Some(first(input.scope.analysed_secs))),
        // Still a note, so the group keeps the height it had while reading.
        WholeLevels::Stopped => (
            analysed,
            Some(format!(
                "First {} of {}",
                secs_text(input.scope.analysed_secs),
                secs_text(input.scope.total_secs)
            )),
        ),
        WholeLevels::None => (analysed, None),
    }
}

/// "1 min 57 s of 6 min 9 s so far": the figures cover the file from its
/// start to `secs`, and a reading of the whole file is still going. "so far"
/// says so without a trailing "…" that looks cut off. The longest real case,
/// "72 min 30 s of 125 min 10 s so far", fits one line of the 220 px sidebar.
fn so_far_text(secs: f64, total_secs: f64) -> String {
    format!("{} of {} so far", secs_text(secs), secs_text(total_secs))
}

fn level_group(
    input: &ReportInput,
    analysed: &LevelStats,
    bdc: Option<&BitDepthCertainty>,
) -> Group {
    let mut rows = Vec::new();
    let (lv, scope_note) = level_figures(input, analysed);
    let peak_db = db(lv.peak);
    let raw_peak = lv.raw_peak() as f64;
    // Above full scale (32-bit float files): amber, at the same point where
    // `dbfs_text` starts showing a plus sign, so colour and sign agree. The
    // words say it too, since the count of such samples only covers the
    // analysed part and may not be shown. They go on the value line, not in
    // a note, so the row keeps its height when the whole-file peak arrives
    // and nothing below it moves.
    let above = db(raw_peak) >= 0.05;
    let mut peak = Row::new(
        "Peak",
        if above {
            format!("{}, above full scale", dbfs_text(db(raw_peak)))
        } else {
            dbfs_text(db(raw_peak))
        },
    );
    if above {
        peak = peak.tone(Tone::Warning);
    }
    rows.push(
        peak.how(
            "The largest sample, compared with the largest the file can hold (full scale, 0 \
             dBFS). Every 6 dB below full scale is half the size. Many samples at exactly the \
             highest or the lowest value can mean that loud sound was cut off there.",
        )
        .number(
            "Largest swing from the signal's centre",
            format!("{} (used for Range)", dbfs_text(peak_db)),
        )
        .number(
            "Lowest sample",
            format!(
                "{}, in {}",
                of_full_scale(lv.min as f64, 4),
                samples_text(lv.at_min)
            ),
        )
        .number(
            "Highest sample",
            format!(
                "{}, in {}",
                of_full_scale(lv.max as f64, 4),
                samples_text(lv.at_max)
            ),
        ),
    );
    rows.push(full_scale_row(input, lv));
    rows.push(Row::new("Average level (RMS)", dbfs_text(db(lv.rms))).how(
        "The RMS level: the square root of the average of the squared samples, each \
             measured from the signal's centre. The average includes quiet \
             stretches.",
    ));

    if let Some(floor) = lv.floor_rms.map(db) {
        rows.push(Row::new("Quietest part", dbfs_text(floor)).how(
            "The audio is cut into pieces of 512 samples. This is the average (RMS) \
                 level of the quietest piece. Pieces where every sample is the same are \
                 left out as digital silence. In a recording with no silent gaps this is \
                 the background noise.",
        ));
        let range = peak_db - floor;
        let mut row = Row::new("Range", format!("{range:.0} dB from quietest part to peak")).how(
            "The largest swing from the signal's centre, minus the level of the quietest \
             part: how far the loudest sound \
             in this recording is above its background. The most a file can hold depends \
             on its bit depth: about 6 dB for each bit.",
        );
        if let Some(bdc) = bdc.filter(|b| !input.is_float && b.sample_bits > 0) {
            row = row.note(format!(
                "{}-bit samples can hold about {:.0} dB, from the smallest step to full scale.",
                bdc.sample_bits,
                bdc.sample_bits as f64 * 6.02
            ));
        }
        rows.push(row);
    }

    let dc_db = db(lv.dc.abs());
    let side = if lv.dc > 0.0 {
        ", above zero"
    } else if lv.dc < 0.0 {
        ", below zero"
    } else {
        ""
    };
    // Under -90 dBFS an offset is smaller than one step of a 16-bit file.
    // A large offset says so on the value line, in amber, like Peak above
    // full scale: a note under it would appear or go as the whole-file
    // figures arrive, and move every group below. "Large: −88.8 dBFS, below
    // zero" fits one line of the 219 px panel. The comparison with the
    // average level is in the numbers, for every offset, so an opened row
    // keeps its height too.
    let mut dc = if dc_db < -90.0 {
        Row::new("Offset", "None (under \u{2212}90 dBFS)")
    } else if lv.dc_notable() {
        Row::new("Offset", format!("Large: {}{side}", dbfs_text(dc_db))).tone(Tone::Warning)
    } else {
        Row::new("Offset", format!("{}{side}", dbfs_text(dc_db)))
    }
    .how(
        "The average of all the samples (the DC offset). It is 0 when the signal is \
             centred on zero. A recorder's electronics can shift it. A large offset \
             leaves less room for loud sound on one side of zero. The offset is marked \
             Large when it is more than 1% of full scale (\u{2212}40 dBFS) or more than \
             5% of the average level (RMS), so in a quiet recording a small offset can \
             be marked Large.",
    )
    .number("Average sample", of_full_scale(lv.dc, 6));
    if lv.rms > 0.0 {
        let pct = lv.dc.abs() / lv.rms * 100.0;
        dc = dc.number(
            "Offset as % of average level (RMS)",
            if pct < 10.0 {
                format!("{pct:.1}%")
            } else {
                format!("{pct:.0}%")
            },
        );
    }
    rows.push(dc);

    Group {
        key: GroupKey::Level,
        title: "Level",
        note: scope_note,
        rows,
    }
}

/// How many samples are at full scale. From the same figures as the Peak row,
/// so the two agree. Shown with no such samples too, so that the rows under it
/// stay in place when the reading of the whole file finds some.
fn full_scale_row(input: &ReportInput, lv: &LevelStats) -> Row {
    let n = match lv.at_full_scale {
        0 => "No samples".to_string(),
        n => samples_text(n),
    };
    // A 32-bit float file can go past full scale, so its sound was not
    // necessarily cut off there. The Bit depth group's "Clipped" fact counts
    // the samples at the recorder's own limit.
    let row = if input.is_float {
        Row::new("At or above full scale", n).how(
            "A 32-bit float file can hold samples above full scale (0 dBFS). This counts the \
             samples above it or within 0.01 dB of it, on both sides of zero. Samples cut off \
             at the recorder's own limit, if any, are in the Clipped line under Bit depth.",
        )
    } else {
        Row::new("Clipping", format!("{n} at full scale")).how(
            "Sound louder than the file can store is cut off at full scale (0 dBFS). This \
             counts the samples within 0.01 dB of full scale, on both sides of zero.",
        )
    };
    if lv.is_clipped() {
        row.tone(Tone::Warning)
    } else {
        row
    }
}

/// Stretches shown in a row's note; the numbers list more.
const LOW_GAIN_IN_NOTE: usize = 3;
const LOW_GAIN_IN_NUMBERS: usize = 20;

const LOW_GAIN_HOW: &str = "Dual-ADC recorders, such as the TASCAM Portacapture X8, record each \
    input through two analogue-to-digital converters (ADCs) at once: a high-gain ADC for quiet \
    sound and a low-gain ADC for loud sound. The file has the high-gain ADC's samples until the \
    sound gets loud, then the low-gain ADC's samples until the sound is quieter again. Sample \
    values from each ADC are whole multiples of a fixed step, and the low-gain ADC's step is \
    larger. Each channel is checked in 10 ms pieces. A piece whose values fit the larger step, \
    and not the smaller one, was recorded through the low-gain ADC. Pieces next to each other \
    are joined into stretches, with the crossfade at each end included (up to 20 ms). \
    Stretches shorter than 20 ms are left out. Clipped samples (flat tops) inside a stretch \
    count as part of it. This works only on 32-bit float files with the recorder's original \
    values; editing, mixing or filtering a file changes them.";

/// The How text of the progress row, shown only when the whole file was
/// analysed (otherwise the progress is in the group's note).
const CHECKING_HOW: &str = "Reads every sample of the file to measure the step sizes of the \
    sample values and count clipped samples. If a channel has two step sizes, as on dual-ADC \
    recorders such as the TASCAM Portacapture X8, a second pass finds the stretches recorded \
    through the low-gain ADC, and Low-gain ADC rows are added for each channel when the check \
    ends. The percent counts both passes, so it goes from 50% to done when there is no second \
    pass.";

/// The Bit depth group's note while the whole file is checked: "First
/// 30.0 s. Checking the rest: 20%". One line at the narrowest panel (219 px)
/// with "95%", so the verdict under it does not move up when the note
/// becomes "Whole file". The file's length is in the line at the top of the
/// panel and in Level's note.
fn checking_note(analysed_secs: f64, percent: u32) -> String {
    format!(
        "First {}. Checking the rest: {percent}%",
        secs_text(analysed_secs)
    )
}

/// One row per channel when any channel has two steps: when that channel was
/// on its low-gain ADC. A channel with one step was never on it.
fn low_gain_rows(input: &ReportInput, progress_row: bool) -> Vec<Row> {
    let channels = match input.low_gain {
        LowGainInput::None | LowGainInput::Measuring => return Vec::new(),
        LowGainInput::Checking(_) if !progress_row => return Vec::new(),
        // No label: on a float file from a recorder with one ADC, the scan
        // finds one step and adds no Low-gain ADC rows, so the row does not
        // name them.
        LowGainInput::Checking(percent) => {
            return vec![
                Row::new("", format!("Checking the whole file: {percent}% done"))
                    .tone(Tone::Muted)
                    .how(CHECKING_HOW),
            ];
        }
        LowGainInput::Done(channels) => channels,
    };
    if !channels.iter().any(|c| c.stretches.is_some()) {
        return Vec::new();
    }
    // From a channel with two steps: a channel with one step can still have
    // stretches, found with the other channel's steps.
    let ratio_db = channels.iter().find_map(|c| c.grid.step_ratio_db());
    let mut rows = Vec::new();
    for (i, channel) in channels.iter().enumerate() {
        let grid = &channel.grid;
        // The rows are in the Bit depth group, whose note (or, when the
        // whole file was analysed, the line at the top of the panel) says
        // they cover the whole file. Named as in Birds and bats' noise list.
        let label = if channels.len() > 1 {
            format!("Low-gain ADC, channel {}", i + 1)
        } else {
            "Low-gain ADC".to_string()
        };
        let mut data = format!(
            "Whole file: {} ({} samples)",
            secs_text(input.scope.total_secs),
            count((input.scope.total_secs * input.sample_rate as f64).round() as u64)
        );
        if channels.len() > 1 {
            data.push_str(&format!(", channel {} of {}", i + 1, channels.len()));
        }
        let row = match &channel.stretches {
            // A channel with one step whose samples were all checked
            // against the other channel's two steps.
            Some(stretches)
                if stretches.is_empty() && grid.verdict == FloatGridVerdict::OneStep =>
            {
                // The value answers the label in the form of the rows with
                // stretches ("5 stretches, 6.1 s in total"). No note: it
                // would say the same again. ("Not used" alone read as if
                // the check had not run.)
                Row::new(label, "No stretches, high-gain ADC only")
            }
            Some(stretches) if stretches.is_empty() => {
                Row::new(label, "No stretches of 20 ms or longer")
            }
            Some(stretches) => {
                let total: f64 = stretches.iter().map(|(a, b)| b - a).sum();
                let value = format!(
                    "{}, {} in total",
                    count_of(stretches.len(), "stretch", "stretches"),
                    secs_text(total)
                );
                let mut times: Vec<String> = stretches
                    .iter()
                    .take(LOW_GAIN_IN_NOTE)
                    .map(|&(a, b)| span_text(a, b))
                    .collect();
                let more = stretches.len().saturating_sub(LOW_GAIN_IN_NOTE);
                let times = if more > 0 {
                    let last = times.pop().unwrap_or_default();
                    format!(
                        "{}, {last} and {} more {}",
                        times.join(", "),
                        count(more as u64),
                        if more == 1 { "stretch" } else { "stretches" }
                    )
                } else {
                    times.join(", ")
                };
                let noise = match ratio_db {
                    Some(db) => format!(
                        "Background noise is up to {db:.0} dB higher in these stretches, \
                         mostly at high frequencies."
                    ),
                    None => "Background noise is higher in these stretches, mostly at high \
                             frequencies."
                        .to_string(),
                };
                let mut row = Row::new(label, value)
                    .tone(Tone::Warning)
                    .note(format!("{times}. {noise}"));
                if let Some(db) = ratio_db {
                    row = row.number("Gain difference between the ADCs", format!("{db:.1} dB"));
                }
                for (n, &(a, b)) in stretches.iter().take(LOW_GAIN_IN_NUMBERS).enumerate() {
                    row = row.number(format!("Stretch {}", n + 1), span_text(a, b));
                }
                if stretches.len() > LOW_GAIN_IN_NUMBERS {
                    row = row.number(
                        "Stretches listed",
                        format!("{LOW_GAIN_IN_NUMBERS} of {}", stretches.len()),
                    );
                }
                row
            }
            None => continue,
        };
        rows.push(row.how(LOW_GAIN_HOW).data(data));
    }
    rows
}

/// "1 stretch", "3 stretches".
fn count_of(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", count(n as u64), if n == 1 { one } else { many })
}

/// "4.5–5.9 s", or "2:05.3–2:06.1" from 90 s on. A word joiner after the
/// dash keeps a line from breaking inside the range.
fn span_text(start: f64, end: f64) -> String {
    if end < 90.0 {
        format!("{start:.1}\u{2013}\u{2060}{end:.1}\u{a0}s")
    } else {
        let clock = |t: f64| {
            let tenths = (t * 10.0).round() as u64;
            format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
        };
        format!("{}\u{2013}\u{2060}{}", clock(start), clock(end))
    }
}

// ── Frequency range ─────────────────────────────────────────────────────

fn frequency_group(input: &ReportInput, nyq: &EffectiveNyquistResult) -> Option<Group> {
    let limit = input.sample_rate as f64 / 2.0;
    let how = "The app measures how much sound each of 32 frequency bands holds, from 0 up \
        to half the sample rate (the highest frequency the file can store). A band counts \
        as empty when it is more than 50 dB below the loudest band and no louder than the \
        noise that rounding samples to the file's bit depth makes. Empty bands at the top \
        mean the audio was recorded at a lower sample rate than the file's, or was \
        filtered. The result is accurate to the width of one band.";
    let numbers = |row: Row| {
        let row = row
            .number("Highest band with sound", khz_text(nyq.effective_hz))
            .number("Top of the file's range", khz_text(limit))
            .number("Width of one band", khz_text(limit / 32.0));
        // The top band has none above it.
        if nyq.effective_hz >= limit {
            return row;
        }
        row.number(
            "Level of the bands above it",
            minus_signs(format!("{:.0} dB/Hz", nyq.upper_band_floor_db)),
        )
    };
    let row = match nyq.verdict {
        EffectiveNyquistVerdict::NotApplicable => return None,
        EffectiveNyquistVerdict::FullBandwidth { .. } => numbers(
            Row::new(
                "Highest sound",
                format!("{}, the top of the file's range", khz_text(limit)),
            )
            .note(format!(
                "Half the {} sample rate.",
                rate_text(input.sample_rate)
            ))
            .how(how),
        ),
        EffectiveNyquistVerdict::BandLimited {
            effective_hz,
            ratio,
            ..
        } => numbers(
            Row::new(
                "Highest sound",
                format!(
                    "{}. The file's range goes to {}",
                    khz_text(effective_hz),
                    khz_text(limit)
                ),
            )
            .tone(Tone::Warning)
            .badge(CertaintyLevel::HighConfidence)
            .note(format!(
                "The top {:.0}% of the file's frequency range is empty. The audio may have \
                 been converted from a lower sample rate, or the recorder filters out the top.",
                (1.0 - ratio) * 100.0
            ))
            .how(how),
        ),
    };
    Some(Group {
        key: GroupKey::Frequency,
        title: "Frequency range",
        rows: vec![row],
        note: None,
    })
}

// ── Recording quality ───────────────────────────────────────────────────

fn quality_group(w: &WsnrResult, xc_rating: Option<char>) -> Group {
    let how = "wSNR (weighted signal-to-noise ratio) compares the loudest parts of the \
        recording with its background, both weighted by how well people hear each \
        frequency: the signal by ISO 226 loudness, the noise by ITU-R 468. The grade runs \
        from A (clean) to E (noisy). It measures the audible range only, so it says little \
        about an ultrasonic recording.";
    let mut rows = Vec::new();
    match &w.measurement {
        Ok(m) => rows.push(
            Row::new(
                "Signal over noise (wSNR)",
                format!("Grade {}, {:.1} dB", m.grade.label(), m.snr_db),
            )
            .how(how)
            .number(
                "Signal",
                minus_signs(format!("{:.1} dB (ISO 226 weighted)", m.signal_db)),
            )
            .number(
                "Noise",
                format!(
                    "{} (ITU-R 468 weighted)",
                    minus_signs(format!("{:.1} dB", m.noise_db))
                ),
            ),
        ),
        Err(reason) => rows.push(
            Row::new("Signal over noise (wSNR)", "Not measured")
                .tone(Tone::Muted)
                .note(reason.clone())
                .how(how),
        ),
    }
    for warning in &w.warnings {
        rows.push(Row::new("", warning.clone()).tone(Tone::Warning));
    }
    if let Some(letter) = xc_rating {
        rows.push(
            Row::new("Xeno-canto quality rating", letter.to_string())
                .note("Xeno-canto's rating of the sound quality, from A (best) to E."),
        );
    }
    Group {
        key: GroupKey::Quality,
        title: "Recording quality",
        rows,
        note: None,
    }
}

// ── Plain text ──────────────────────────────────────────────────────────

/// The report as plain text, with every row opened. Leaves out how each test
/// works, which is the same for every file.
pub fn to_text(report: &DataReport) -> String {
    let mut out = format!("=== Data analysis ===\n{}\n", report.scope);
    for group in &report.groups {
        match &group.note {
            Some(note) => out.push_str(&format!("\n{} ({note})\n", group.title)),
            None => out.push_str(&format!("\n{}\n", group.title)),
        }
        for row in &group.rows {
            let mark = match row.tone {
                Tone::Confirmed => "\u{2713} ",
                Tone::Warning => "! ",
                _ => "",
            };
            let badge = row
                .badge
                .as_ref()
                .map(|b| format!(" [{b}]"))
                .unwrap_or_default();
            if row.label.is_empty() {
                out.push_str(&format!("  {mark}{}{badge}\n", row.value));
            } else {
                out.push_str(&format!("  {mark}{}: {}{badge}\n", row.label, row.value));
            }
            if let Some(note) = &row.note {
                out.push_str(&format!("      {note}\n"));
            }
            if !row.reason.is_empty() {
                out.push_str(&format!("      {}\n", row.reason));
            }
            if !row.data.is_empty() {
                out.push_str(&format!("      Samples used: {}\n", row.data));
            }
            for (label, value) in &row.numbers {
                out.push_str(&format!("      {label}: {value}\n"));
            }
            if let Some((label, url)) = &row.link {
                out.push_str(&format!("      Source: {label}, {url}\n"));
            }
        }
        if let (GroupKey::SampleValues, Some(charts)) = (group.key, &report.bit_charts) {
            out.push_str("  How often each bit is 1\n");
            for line in bit_charts::to_lines(charts) {
                out.push_str(&format!("      {line}\n"));
            }
        }
    }
    out
}

// ── Formatting ──────────────────────────────────────────────────────────

fn db(amplitude: f64) -> f64 {
    if amplitude > 0.0 {
        20.0 * amplitude.log10()
    } else {
        f64::NEG_INFINITY
    }
}

/// "−24.4 dBFS", or "none" for an amplitude of exactly 0.
fn dbfs_text(db: f64) -> String {
    if db.is_finite() {
        // No "−0.0": a level within 0.05 dB of full scale is shown as 0.0.
        // Above full scale (32-bit float files) has a plus sign.
        if db.abs() < 0.05 {
            "0.0 dBFS".to_string()
        } else {
            format!("{db:+.1} dBFS").replace('-', "\u{2212}")
        }
    } else {
        "0 (\u{2212}\u{221e} dBFS)".to_string()
    }
}

/// The hyphens of a formatted number as minus signs. `text` has no other
/// hyphens.
fn minus_signs(text: String) -> String {
    text.replace('-', "\u{2212}")
}

/// "+0.53", "\u{2212}0.53". No sign when it rounds to 0.
pub(crate) fn signed(value: f64, decimals: usize) -> String {
    let text = format!("{value:+.decimals$}");
    if text.contains(|c: char| ('1'..='9').contains(&c)) {
        minus_signs(text)
    } else {
        text[1..].to_string()
    }
}

/// "+0.5312 of full scale".
fn of_full_scale(value: f64, decimals: usize) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    format!("{} of full scale", signed(value, decimals))
}

/// A share from 0 to 1, with one decimal. "100%" means all.
fn ratio_text(share: f64) -> String {
    if share >= 1.0 {
        "100%".to_string()
    } else if share > 0.999 {
        "over 99.9%".to_string()
    } else {
        format!("{:.1}%", share * 100.0)
    }
}

fn khz_text(hz: f64) -> String {
    let khz = hz / 1000.0;
    if (khz - khz.round()).abs() < 0.05 {
        format!("{khz:.0}\u{a0}kHz")
    } else {
        format!("{khz:.1}\u{a0}kHz")
    }
}

fn rate_text(hz: u32) -> String {
    khz_text(hz as f64)
}

fn secs_text(secs: f64) -> String {
    if secs < 90.0 {
        format!("{secs:.1}\u{a0}s")
    } else {
        let whole = secs.round() as u64;
        format!("{}\u{a0}min {}\u{a0}s", whole / 60, whole % 60)
    }
}

/// "1,234,567".
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(container_bits: u16, kind: BitDepthKind) -> BitDepthCertainty {
        BitDepthCertainty {
            container_bits,
            upper_bound: container_bits,
            best_estimate: container_bits,
            sample_bits: container_bits,
            kind,
            certainty: CertaintyLevel::HighConfidence,
            headline: String::new(),
            facts: Vec::new(),
        }
    }

    #[test]
    fn a_tick_needs_the_recorders_own_bit_depth_and_file_depth() {
        use BitDepthKind as K;
        let cases = [
            (
                "sm-mini-bat",
                16,
                K::ZeroPadded { bits: 12 },
                Tone::Confirmed,
            ),
            ("sm-mini-bat", 16, K::ZeroPadded { bits: 14 }, Tone::Warning),
            ("sm-mini-bat", 16, K::FullDepth, Tone::Warning),
            ("sm-mini-bat", 16, K::Processed { bits: 12 }, Tone::Plain),
            ("sm-mini-bat", 16, K::Unresolved, Tone::Muted),
            (
                "pettersson-u384",
                16,
                K::ZeroPadded { bits: 15 },
                Tone::Confirmed,
            ),
            ("audiomoth", 16, K::Processed { bits: 12 }, Tone::Confirmed),
            ("audiomoth", 16, K::ZeroPadded { bits: 12 }, Tone::Confirmed),
            ("audiomoth", 16, K::ZeroPadded { bits: 8 }, Tone::Plain),
            ("audiomoth", 16, K::FullDepth, Tone::Plain),
            // A 24-bit file is not what an AudioMoth writes, whatever its low bits do.
            ("audiomoth", 24, K::LowBitPattern, Tone::Plain),
            ("audiomoth", 24, K::ZeroPadded { bits: 12 }, Tone::Plain),
            ("avisoft-usg-116h", 16, K::FullDepth, Tone::Confirmed),
            (
                "avisoft-usg-116h",
                16,
                K::ZeroPadded { bits: 12 },
                Tone::Warning,
            ),
            ("pettersson-d1000x", 16, K::FullDepth, Tone::Plain),
        ];
        for (id, bits, kind, tone) in cases {
            let d = devices::by_id(id).unwrap();
            assert_eq!(
                compare(d, &verdict(bits, kind)).0,
                tone,
                "{id} {bits} {kind:?}"
            );
        }
    }

    #[test]
    fn scope_line_names_the_part_and_the_channel() {
        let whole = Scope {
            analysed_secs: 10.8,
            total_secs: 10.8,
            samples: 5_398_784,
            channels: 1,
        };
        assert_eq!(
            whole.line(),
            "Analysed: the whole file, 10.8\u{a0}s (5,398,784 samples)"
        );
        let part = Scope {
            analysed_secs: 30.0,
            total_secs: 130.0,
            samples: 11_520_000,
            channels: 2,
        };
        assert_eq!(
            part.line(),
            "Analysed: the first 30.0\u{a0}s of 2\u{a0}min 10\u{a0}s (11,520,000 samples), channel 1 of 2"
        );
    }

    #[test]
    fn low_gain_rows_name_the_channel_and_the_stretches() {
        use crate::dsp::float_grid::GridStep;
        let step = |s: f64| Some(GridStep { step: s, fit: 1.0 });
        let two = FloatGridResult {
            verdict: FloatGridVerdict::TwoSteps,
            fine: step(1e-6),
            coarse: step(1e-6 * 10f64.powf(0.5)),
            flat_ceiling: None,
            path_bits: None,
            negative_zeros: 0,
            samples_checked: 0,
        };
        let one = FloatGridResult {
            verdict: FloatGridVerdict::OneStep,
            coarse: None,
            ..two.clone()
        };
        // One step, but the larger one: no row, since it may have been on
        // the low-gain ADC throughout.
        let one_coarse = FloatGridResult {
            fine: two.coarse,
            ..one.clone()
        };
        let channel = |grid: &FloatGridResult, stretches: Option<Vec<(f64, f64)>>| LowGainChannel {
            grid: grid.clone(),
            stretches,
        };
        let low_gain = [
            channel(
                &two,
                Some(vec![
                    (4.51, 5.86),
                    (10.6, 11.03),
                    (11.5, 12.72),
                    (100.0, 101.25),
                ]),
            ),
            channel(&one, Some(Vec::new())),
            channel(&one_coarse, None),
        ];
        // The analysed first 30 s have one step on every channel: the rows
        // follow the whole file.
        let grid = [one.clone(), one.clone(), one_coarse.clone()];
        let mut input = ReportInput {
            sample_rate: 192_000,
            bits_per_sample: 32,
            is_float: true,
            format: AudioFormat::Wav,
            scope: Scope {
                analysed_secs: 120.0,
                total_secs: 120.0,
                samples: 1,
                channels: 3,
            },
            claim: None,
            levels: None,
            bit: None,
            lsb: None,
            pip: None,
            am: None,
            nyq: None,
            float_grid: &grid,
            low_gain: LowGainInput::Done(&low_gain),
            whole_levels: WholeLevels::None,
            wsnr: None,
            xc_rating: None,
            bit_view: BitView::Separate,
        };
        let rows = low_gain_rows(&input, true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "Low-gain ADC, channel 1");
        assert_eq!(
            rows[0].data,
            "Whole file: 2\u{a0}min 0\u{a0}s (23,040,000 samples), channel 1 of 3"
        );
        assert_eq!(rows[0].value, "4 stretches, 4.3\u{a0}s in total");
        assert_eq!(
            rows[0].note.as_deref(),
            Some(
                "4.5\u{2013}\u{2060}5.9\u{a0}s, 10.6\u{2013}\u{2060}11.0\u{a0}s, 11.5\u{2013}\u{2060}12.7\u{a0}s and 1 more stretch. \
                 Background noise is up to 10 dB higher in these stretches, mostly at high frequencies."
            )
        );
        assert!(rows[0].numbers.contains(&(
            "Stretch 4".to_string(),
            "1:40.0\u{2013}\u{2060}1:41.3".to_string()
        )));
        assert_eq!(rows[1].label, "Low-gain ADC, channel 2");
        assert_eq!(rows[1].value, "No stretches, high-gain ADC only");
        assert_eq!(rows[1].note, None);

        input.low_gain = LowGainInput::Checking(40);
        // Without a progress row when the group's note has the progress.
        assert!(low_gain_rows(&input, false).is_empty());
        let rows = low_gain_rows(&input, true);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].tone, Tone::Muted);
        assert_eq!(rows[0].label, "");
        assert_eq!(rows[0].value, "Checking the whole file: 40% done");

        // A channel with one step can have stretches found with the other
        // channel's steps; the dB figure comes from that channel.
        let found = [
            channel(&two, Some(Vec::new())),
            channel(&one, Some(vec![(1.0, 2.0)])),
        ];
        input.low_gain = LowGainInput::Done(&found);
        let rows = low_gain_rows(&input, true);
        assert_eq!(rows[0].value, "No stretches of 20 ms or longer");
        assert_eq!(rows[1].value, "1 stretch, 1.0\u{a0}s in total");
        assert!(rows[1]
            .note
            .as_deref()
            .unwrap()
            .contains("up to 10 dB higher"));

        // No channel with two steps: no rows.
        let plain = [channel(&one, None), channel(&one, None)];
        input.low_gain = LowGainInput::Done(&plain);
        assert!(low_gain_rows(&input, true).is_empty());

        // One channel: no channel number. A lone channel with one step has
        // no other channel's steps to be checked with, so the scan leaves
        // its stretches unset and "high-gain ADC only" never shows.
        let mono_one = [channel(&one, None)];
        input.low_gain = LowGainInput::Done(&mono_one);
        assert!(low_gain_rows(&input, true).is_empty());
        let mono_two = [channel(&two, Some(Vec::new()))];
        input.low_gain = LowGainInput::Done(&mono_two);
        let rows = low_gain_rows(&input, true);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Low-gain ADC");
        assert_eq!(rows[0].value, "No stretches of 20 ms or longer");
    }

    #[test]
    fn bit_depth_group_uses_the_whole_file_steps_once_scanned() {
        use crate::dsp::float_grid::{FlatCeiling, GridStep};
        use crate::dsp::{bit_analysis, lsb_autocorr};
        let fine = 0.99998 / (1u64 << 21) as f64;
        // Noise on the fine step, as in the first 30 s of an X8 file.
        let mut x = 1u64;
        let samples: Vec<f32> = (0..200_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                ((x % 2001) as f64 - 1000.0) as f32 * fine as f32
            })
            .collect();
        let bit = bit_analysis::analyze_bits(&samples, 32, true, 1.0);
        let lsb = lsb_autocorr::analyze_lsb_autocorr(&samples, 32, true);
        let step = |s: f64| Some(GridStep { step: s, fit: 1.0 });
        let one = FloatGridResult {
            verdict: FloatGridVerdict::OneStep,
            fine: step(fine),
            coarse: None,
            flat_ceiling: None,
            path_bits: None,
            negative_zeros: 0,
            samples_checked: 200_000,
        };
        let two = FloatGridResult {
            verdict: FloatGridVerdict::TwoSteps,
            coarse: step(fine * 10f64.powf(0.5)),
            flat_ceiling: Some(FlatCeiling {
                value: 1.0,
                samples: 12,
            }),
            samples_checked: 4_000_000,
            ..one.clone()
        };
        let grid = [one.clone(), one.clone()];
        let whole = [
            LowGainChannel {
                grid: two,
                stretches: Some(vec![(222.5, 223.9)]),
            },
            LowGainChannel {
                grid: one,
                stretches: Some(Vec::new()),
            },
        ];
        let mut input = ReportInput {
            sample_rate: 192_000,
            bits_per_sample: 32,
            is_float: true,
            format: AudioFormat::Wav,
            scope: Scope {
                analysed_secs: 30.0,
                total_secs: 369.0,
                samples: 5_760_000,
                channels: 2,
            },
            claim: None,
            levels: None,
            bit: Some(&bit),
            lsb: Some(&lsb),
            pip: None,
            am: None,
            nyq: None,
            float_grid: &grid,
            low_gain: LowGainInput::Measuring,
            whole_levels: WholeLevels::None,
            wsnr: None,
            xc_rating: None,
            bit_view: BitView::Separate,
        };
        let group = |input: &ReportInput| {
            build(input)
                .groups
                .into_iter()
                .find(|g| g.key == GroupKey::Bits)
                .unwrap()
        };
        let bits = |input: &ReportInput| group(input).rows;

        let rows = bits(&input);
        assert!(rows[0].value.contains("one fixed step"));
        // The note under the heading says the results cover the first 30 s
        // and that the rest is being checked; no progress row at the end.
        assert_eq!(
            group(&input).note.as_deref(),
            Some("First 30.0\u{a0}s. Checking the rest: 0%")
        );
        assert_eq!(rows[0].note, None);
        // The verdict's How text says it may change, also for a plain
        // float verdict, which has no badge.
        assert!(rows[0]
            .how
            .contains("cover the first 30.0\u{a0}s. The whole file is being checked"));
        assert!(rows[0].how.contains("may change"));
        let fact = rows
            .iter()
            .find(|r| r.value.contains("integer resolution"))
            .unwrap();
        assert_eq!(
            fact.data,
            "First 30.0\u{a0}s of 6\u{a0}min 9\u{a0}s (5,760,000 samples per channel), \
             channels 1 and 2"
        );
        // While the check runs, the verdict and the float step results are
        // shown in a lighter style, because they can change.
        assert!(rows[0].provisional);
        assert!(fact.provisional);
        input.low_gain = LowGainInput::Checking(40);
        assert!(bits(&input)
            .iter()
            .filter(|r| r.value.contains("integer resolution") || r.label.is_empty())
            .take(2)
            .all(|r| r.provisional));
        // Before the float step results arrive the verdict is already
        // lighter, so it does not go from full strength to lighter and back.
        let no_grid: [FloatGridResult; 0] = [];
        input.float_grid = &no_grid;
        assert!(bits(&input)[0].provisional);
        input.float_grid = &grid;

        input.low_gain = LowGainInput::Done(&whole);
        let rows = bits(&input);
        assert!(rows[0].value.contains("two fixed steps"));
        assert!(rows.iter().all(|r| !r.provisional));
        assert_eq!(group(&input).note.as_deref(), Some("Whole file"));
        // The Low-gain ADC rows end the group.
        assert_eq!(rows[rows.len() - 2].label, "Low-gain ADC, channel 1");
        assert_eq!(rows[rows.len() - 1].label, "Low-gain ADC, channel 2");
        let clipped = rows
            .iter()
            .find(|r| r.value.starts_with("Clipped: 12 samples"))
            .unwrap();
        assert_eq!(
            clipped.data,
            "Whole file: 6\u{a0}min 9\u{a0}s (70,848,000 samples per channel), channels 1 and 2"
        );
        assert!(clipped.how.ends_with(WHOLE_FILE_STEPS_HOW));
        assert!(clipped.numbers.contains(&(
            "Step sizes measured on".to_string(),
            "up to 4,000,000 samples per channel".to_string()
        )));

        // Only the Bit depth group changes while the scan runs and when it
        // ends, so no other group moves.
        let levels = LevelStats::measure(&[0.5, -0.25, 0.1, -0.1]).unwrap();
        input.levels = Some(&levels);
        let others = |input: &ReportInput| {
            let mut groups = build(input).groups;
            assert_eq!(groups.last().unwrap().key, GroupKey::Bits);
            groups.pop();
            groups
        };
        input.low_gain = LowGainInput::Measuring;
        let measuring = others(&input);
        assert!(measuring.iter().any(|g| g.key == GroupKey::Level));
        input.low_gain = LowGainInput::Checking(40);
        assert_eq!(others(&input), measuring);
        assert_eq!(
            group(&input).note.as_deref(),
            Some("First 30.0\u{a0}s. Checking the rest: 40%")
        );
        assert!(!bits(&input).iter().any(|r| r.value.starts_with("Checking")));
        input.low_gain = LowGainInput::Done(&whole);
        assert_eq!(others(&input), measuring);
        assert!(!bits(&input)[0].how.contains("may change"));

        // A file analysed whole keeps its own results, and its progress
        // row is at the end of the group.
        input.scope.analysed_secs = 369.0;
        let rows = bits(&input);
        assert!(rows[0].value.contains("one fixed step"));
        // Analysed whole with "Analyse whole file": the note it had before.
        assert_eq!(group(&input).note.as_deref(), Some("Whole file"));
        input.low_gain = LowGainInput::Checking(40);
        // Its results are from every sample, so they are never lighter.
        assert!(bits(&input).iter().all(|r| !r.provisional));
        assert_eq!(
            bits(&input).last().unwrap().value,
            "Checking the whole file: 40% done"
        );
    }

    #[test]
    fn a_large_offset_is_marked_on_its_value_line() {
        let tone: Vec<f32> = (0..20_000).map(|i| (i as f32 * 0.1).sin() * 0.1).collect();
        let shifted: Vec<f32> = tone.iter().map(|x| x - 0.2).collect();
        let centred = LevelStats::measure(&tone).unwrap();
        let large = LevelStats::measure(&shifted).unwrap();
        let mut input = ReportInput {
            sample_rate: 48_000,
            bits_per_sample: 16,
            is_float: false,
            format: AudioFormat::Wav,
            scope: Scope {
                analysed_secs: 30.0,
                total_secs: 369.0,
                samples: 1_440_000,
                channels: 1,
            },
            claim: None,
            levels: Some(&centred),
            bit: None,
            lsb: None,
            pip: None,
            am: None,
            nyq: None,
            float_grid: &[],
            low_gain: LowGainInput::None,
            whole_levels: WholeLevels::Reading {
                levels: None,
                secs: 0.0,
            },
            wsnr: None,
            xc_rating: None,
            bit_view: BitView::Separate,
        };
        let offset = |input: &ReportInput| {
            build(input)
                .groups
                .into_iter()
                .find(|g| g.key == GroupKey::Level)
                .unwrap()
                .rows
                .into_iter()
                .find(|r| r.label == "Offset")
                .unwrap()
        };
        let row = offset(&input);
        assert_eq!(row.tone, Tone::Plain);
        assert!(!row.value.starts_with("Large"));
        assert_eq!(row.note, None);
        let numbers = row.numbers.len();

        // The whole-file reading finds a large offset: the value line says
        // so, and the row gets no second line.
        input.whole_levels = WholeLevels::Done(&large);
        let row = offset(&input);
        assert_eq!(row.value, "Large: \u{2212}14.0 dBFS, below zero");
        assert_eq!(row.tone, Tone::Warning);
        assert_eq!(row.note, None);
        // Same numbers as before, so an opened row keeps its height.
        assert_eq!(row.numbers.len(), numbers);
        assert!(row.numbers.contains(&(
            "Offset as % of average level (RMS)".to_string(),
            "283%".to_string()
        )));
    }

    #[test]
    fn level_group_follows_the_whole_file_reading() {
        let quiet: Vec<f32> = (0..20_000).map(|i| (i as f32 * 0.1).sin() * 0.01).collect();
        let loud: Vec<f32> = (0..20_000).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        let analysed = LevelStats::measure(&quiet).unwrap();
        let part = LevelStats::measure(&loud).unwrap();
        let mut input = ReportInput {
            sample_rate: 48_000,
            bits_per_sample: 16,
            is_float: false,
            format: AudioFormat::Wav,
            scope: Scope {
                analysed_secs: 30.0,
                total_secs: 369.0,
                samples: 1_440_000,
                channels: 2,
            },
            claim: None,
            levels: Some(&analysed),
            bit: None,
            lsb: None,
            pip: None,
            am: None,
            nyq: None,
            float_grid: &[],
            low_gain: LowGainInput::None,
            whole_levels: WholeLevels::Reading {
                levels: None,
                secs: 0.0,
            },
            wsnr: None,
            xc_rating: None,
            bit_view: BitView::Separate,
        };
        // The Peak row's value, and the note under the group's heading.
        let peak = |input: &ReportInput| {
            let group = build(input)
                .groups
                .into_iter()
                .find(|g| g.key == GroupKey::Level)
                .unwrap();
            let row = group.rows.into_iter().next().unwrap();
            assert_eq!(row.note, None);
            (row.value, group.note)
        };
        let quiet_peak = dbfs_text(db(analysed.raw_peak() as f64));
        let loud_peak = dbfs_text(db(part.raw_peak() as f64));

        // Before the reading has passed the analysed part.
        assert_eq!(
            peak(&input),
            (
                quiet_peak.clone(),
                Some("30.0\u{a0}s of 6\u{a0}min 9\u{a0}s so far".to_string())
            )
        );
        input.whole_levels = WholeLevels::Reading {
            levels: Some(&part),
            secs: 20.0,
        };
        assert_eq!(peak(&input).0, quiet_peak);
        // Past it: the part read so far.
        input.whole_levels = WholeLevels::Reading {
            levels: Some(&part),
            secs: 130.0,
        };
        assert_eq!(
            peak(&input),
            (
                loud_peak.clone(),
                Some("2\u{a0}min 10\u{a0}s of 6\u{a0}min 9\u{a0}s so far".to_string())
            )
        );
        input.whole_levels = WholeLevels::Done(&part);
        assert_eq!(
            peak(&input),
            (loud_peak.clone(), Some("Whole file".to_string()))
        );
        // A reading that could not read every sample: back to the analysed
        // part, still with a note.
        input.whole_levels = WholeLevels::Stopped;
        assert_eq!(
            peak(&input),
            (
                quiet_peak.clone(),
                Some("First 30.0\u{a0}s of 6\u{a0}min 9\u{a0}s".to_string())
            )
        );
        input.whole_levels = WholeLevels::Done(&part);
        // The clipping row is there in every state and counts the same samples
        // as the Peak row, so it neither moves the rows below nor disagrees.
        let clipped: Vec<f32> = (0..96_000)
            .map(|i| ((i as f32 * 0.05).sin() * 2.0).clamp(-1.0, 1.0))
            .collect();
        let clipped = LevelStats::measure(&clipped).unwrap();
        let rows = |input: &ReportInput| {
            build(input)
                .groups
                .into_iter()
                .find(|g| g.key == GroupKey::Level)
                .unwrap()
                .rows
        };
        let clip = |input: &ReportInput| {
            let row = rows(input).remove(1);
            assert_eq!((row.label.as_str(), &row.note), ("Clipping", &None));
            (row.value, row.tone)
        };
        let none = ("No samples at full scale".to_string(), Tone::Plain);
        assert_eq!(clip(&input), none);
        input.whole_levels = WholeLevels::Reading {
            levels: None,
            secs: 0.0,
        };
        assert_eq!(clip(&input), none);
        input.whole_levels = WholeLevels::Done(&clipped);
        // Also the samples just inside full scale.
        assert!(clipped.at_full_scale > clipped.at_min + clipped.at_max);
        let n = count(clipped.at_full_scale as u64);
        assert_eq!(
            clip(&input),
            (format!("{n} samples at full scale"), Tone::Warning)
        );
        let numbers = &rows(&input)[0].numbers;
        assert!(numbers.contains(&(
            "Lowest sample".to_string(),
            format!(
                "\u{2212}1.0000 of full scale, in {} samples",
                count(clipped.at_min as u64)
            )
        )));
        assert!(numbers.contains(&(
            "Highest sample".to_string(),
            format!(
                "+1.0000 of full scale, in {} samples",
                count(clipped.at_max as u64)
            )
        )));
        input.whole_levels = WholeLevels::Done(&part);

        // A reading that missed samples: the analysed part, no note.
        input.whole_levels = WholeLevels::None;
        assert_eq!(peak(&input), (quiet_peak.clone(), None));
        // A long file analysed whole with "Analyse whole file": the
        // reading's figures when it is done, and the analysed part's before.
        // The note still says "Whole file", as it did before the press, so
        // the rows under it do not move up.
        input.scope.analysed_secs = 369.0;
        let whole = Some("Whole file".to_string());
        input.whole_levels = WholeLevels::Done(&part);
        assert_eq!(peak(&input), (loud_peak.clone(), whole.clone()));
        input.whole_levels = WholeLevels::Reading {
            levels: Some(&part),
            secs: 130.0,
        };
        assert_eq!(peak(&input), (quiet_peak.clone(), whole));
        // A file no longer than the first part has no note: the line at the
        // top says "the whole file".
        input.scope = Scope {
            analysed_secs: 20.0,
            total_secs: 20.0,
            samples: 3_840_000,
            channels: 1,
        };
        input.whole_levels = WholeLevels::Done(&part);
        assert_eq!(peak(&input).1, None);
        input.whole_levels = WholeLevels::Reading {
            levels: Some(&part),
            secs: 10.0,
        };
        assert_eq!(peak(&input), (quiet_peak, None));
    }

    #[test]
    fn groups_end_with_bit_depth_and_clipping_rows_fit_the_format() {
        use crate::dsp::{bit_analysis, lsb_autocorr, wsnr};
        // A tone that goes 6 dB over full scale.
        let loud: Vec<f32> = (0..96_000).map(|i| (i as f32 * 0.05).sin() * 2.0).collect();
        let levels = LevelStats::measure(&loud).unwrap();
        let w = wsnr::analyze_wsnr(&loud, 48_000);
        assert!(w.is_clipped);
        let mut bit = bit_analysis::analyze_bits(&loud, 32, true, 2.0);
        bit.bit_cautions[12] = vec![BitCaution::VeryLowUsage];
        let lsb = lsb_autocorr::analyze_lsb_autocorr(&loud, 32, true);
        let mut input = ReportInput {
            sample_rate: 48_000,
            bits_per_sample: 32,
            is_float: true,
            format: AudioFormat::Wav,
            scope: Scope {
                analysed_secs: 2.0,
                total_secs: 2.0,
                samples: loud.len(),
                channels: 1,
            },
            claim: None,
            levels: Some(&levels),
            bit: Some(&bit),
            lsb: Some(&lsb),
            pip: None,
            am: None,
            nyq: None,
            float_grid: &[],
            low_gain: LowGainInput::None,
            whole_levels: WholeLevels::None,
            wsnr: Some(&w),
            xc_rating: None,
            bit_view: BitView::Separate,
        };
        let report = build(&input);
        let keys: Vec<GroupKey> = report.groups.iter().map(|g| g.key).collect();
        assert_eq!(
            keys,
            [
                GroupKey::Recorder,
                GroupKey::SampleValues,
                GroupKey::Level,
                GroupKey::Quality,
                GroupKey::Bits
            ]
        );
        // The odd bit is a row of Sample values, in the panel and the text.
        let caution = format!("Bit {}: rarely 1", bit_analysis::bit_label(12, 32, true));
        assert!(report.groups[1].rows.iter().any(|r| r.value == caution));
        let text = to_text(&report);
        let at = |s: &str| text.find(s).unwrap();
        assert!(at("\nSample values\n  Above and below zero: ") < at(&caution));
        assert!(at(&caution) < at("\nLevel\n"));
        let level = &report.groups[2].rows;
        assert_eq!(level[0].value, "+6.0 dBFS, above full scale");
        assert_eq!(level[0].tone, Tone::Warning);
        assert_eq!(level[0].note, None);
        assert_eq!(level[1].label, "At or above full scale");
        assert!(level[1].value.ends_with(" samples"));
        // The Quality group no longer repeats the count.
        assert!(report.groups[3]
            .rows
            .iter()
            .all(|r| !r.value.contains("clipped")));

        // The same samples cut off at full scale, in a 16-bit file.
        let cut: Vec<f32> = loud.iter().map(|s| s.clamp(-1.0, 1.0)).collect();
        let levels = LevelStats::measure(&cut).unwrap();
        input.is_float = false;
        input.bits_per_sample = 16;
        input.levels = Some(&levels);
        let report = build(&input);
        let level = &report
            .groups
            .iter()
            .find(|g| g.key == GroupKey::Level)
            .unwrap()
            .rows;
        assert_eq!(level[0].value, "0.0 dBFS");
        assert_eq!(level[0].tone, Tone::Plain);
        assert_eq!(level[1].label, "Clipping");
        assert!(level[1].value.ends_with(" samples at full scale"));
    }

    /// A made-up file, for `report`.
    struct File {
        rate: u32,
        bits: u16,
        is_float: bool,
        format: AudioFormat,
        recorder: Option<&'static str>,
        view: BitView,
    }

    const WAV_384: File = File {
        rate: 384_000,
        bits: 16,
        is_float: false,
        format: AudioFormat::Wav,
        recorder: None,
        view: BitView::Separate,
    };

    fn report(file: &File, samples: &[f32]) -> DataReport {
        use crate::dsp::{bit_analysis, lsb_autocorr};
        let secs = samples.len() as f64 / file.rate as f64;
        let bit = bit_analysis::analyze_bits(samples, file.bits, file.is_float, secs);
        let lsb = lsb_autocorr::analyze_lsb_autocorr(samples, file.bits, file.is_float);
        let padded = matches!(lsb.verdict, lsb_autocorr::LsbVerdict::ZeroPaddedNBit { .. });
        let pip = pipistrelle::detect(samples, file.rate, file.bits, file.is_float);
        let am = audiomoth::detect(samples, file.rate, file.bits, file.is_float, padded);
        build(&ReportInput {
            sample_rate: file.rate,
            bits_per_sample: file.bits,
            is_float: file.is_float,
            format: file.format,
            scope: Scope {
                analysed_secs: secs,
                total_secs: secs,
                samples: samples.len(),
                channels: 1,
            },
            claim: file.recorder.map(|text| DeviceClaim {
                text: text.to_string(),
                source: "Xeno-canto".to_string(),
            }),
            levels: LevelStats::measure(samples).as_ref(),
            bit: Some(&bit),
            lsb: Some(&lsb),
            pip: Some(&pip),
            am: Some(&am),
            nyq: None,
            float_grid: &[],
            low_gain: LowGainInput::None,
            whole_levels: WholeLevels::None,
            wsnr: None,
            xc_rating: None,
            bit_view: file.view,
        })
    }

    fn group(report: &DataReport, key: GroupKey) -> &Group {
        report.groups.iter().find(|g| g.key == key).unwrap()
    }

    /// 16-bit samples of white noise up to `size`.
    fn noise(n: usize, size: f32) -> Vec<f32> {
        let mut x = 1u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (((x % 65_536) as f32 - 32_768.0) * size).round() / 32_768.0
            })
            .collect()
    }

    #[test]
    fn firmware_rows_answer_in_a_word_and_give_the_true_reason() {
        let rows = |file: &File, samples: &[f32]| -> Vec<(String, String, String)> {
            let report = report(file, samples);
            let group = group(&report, GroupKey::RecorderTests);
            assert_eq!(group.title, "Firmware signature");
            group
                .rows
                .iter()
                .map(|r| {
                    assert_eq!((&r.note, &r.badge), (&None, &None));
                    assert_eq!(r.reason.is_empty(), r.value != "Not applicable");
                    (r.label.clone(), r.value.clone(), r.reason.clone())
                })
                .collect()
        };
        let loud = noise(40_000, 0.5);
        let found = rows(&WAV_384, &loud);
        assert_eq!(found[0].0, "Pipistrelle");
        assert_eq!(found[1].0, "AudioMoth");
        assert_eq!((&*found[0].1, &*found[1].1), ("No match", "No match"));
        let tested = report(&WAV_384, &loud);
        let first = &group(&tested, GroupKey::RecorderTests).rows[0];
        assert!(!first.numbers.iter().any(|(k, _)| k == OTHER_MATCHES));

        let reasons = |file: &File, samples: &[f32]| {
            let found = rows(file, samples);
            assert!(found.iter().any(|r| r.1 == "Not applicable"));
            found.into_iter().map(|r| r.2).collect::<Vec<_>>()
        };
        let needs = "The test needs a 16-bit file.";
        assert_eq!(
            reasons(
                &File {
                    bits: 24,
                    ..WAV_384
                },
                &loud
            ),
            vec![format!("{needs} This file is 24-bit."); 2]
        );
        assert_eq!(
            reasons(
                &File {
                    bits: 32,
                    is_float: true,
                    ..WAV_384
                },
                &loud
            ),
            vec![format!("{needs} This file is 32-bit float."); 2]
        );
        // 2.3% from 384 kHz: AudioMoth's test applies, the Pipistrelle one not.
        assert_eq!(
            reasons(
                &File {
                    rate: 375_000,
                    ..WAV_384
                },
                &loud
            ),
            [
                "The test needs a sample rate within 1% of 384\u{a0}kHz. This file's sample rate \
                 is 375\u{a0}kHz.",
                ""
            ]
        );
        assert_eq!(
            reasons(
                &File {
                    rate: 500_000,
                    ..WAV_384
                },
                &loud
            )[1],
            "The test needs a sample rate from 8\u{a0}kHz to 384\u{a0}kHz, the range AudioMoth \
             records at. This file's sample rate is 500\u{a0}kHz."
        );
        assert_eq!(
            reasons(&WAV_384, &loud[..9_000]),
            ["The test needs at least 17,408 samples. Only 9,000 were analysed."; 2]
        );
        let quiet = reasons(&WAV_384, &noise(80_000, 0.000_3));
        assert_eq!(
            quiet[0],
            "The sound is too quiet. The test tried 6 pieces spread over the analysed audio, and \
             the level (RMS) of each was under \u{2212}64.3 dBFS."
        );
        assert!(quiet[1].contains("under \u{2212}60.8 dBFS"), "{}", quiet[1]);
        for (steps, empty) in [
            (2_048.0, "The lowest 4 bits of every analysed sample are 0"),
            (16_384.0, "The lowest bit of every analysed sample is 0"),
        ] {
            let padded: Vec<f32> = loud.iter().map(|s| (s * steps).round() / steps).collect();
            assert_eq!(
                reasons(&WAV_384, &padded),
                [
                    "".to_string(),
                    format!(
                        "{empty}, so the test can match even if the file is not from an AudioMoth."
                    )
                ]
            );
        }
        assert_eq!(
            reasons(
                &File {
                    bits: 0,
                    format: AudioFormat::Mp3,
                    ..WAV_384
                },
                &loud
            ),
            ["The test needs the exact sample values that the recorder wrote. MP3 is a lossy \
              format, which does not keep them."; 2]
        );
    }

    #[test]
    fn a_firmware_match_gets_a_tick_only_for_a_device_with_it() {
        let coeffs = pipistrelle::PRESETS
            .iter()
            .find(|c| c.db_cut == pipistrelle::DEFAULT_DB_CUT)
            .unwrap();
        let readings: Vec<i32> = noise(60_000, 0.03)
            .iter()
            .map(|s| 2_048 + (s * 32_768.0) as i32)
            .collect();
        let samples: Vec<f32> = pipistrelle::forward_filter_chain(&readings, coeffs)
            .iter()
            .map(|y| (y.round() / 32_768.0) as f32)
            .collect();
        for (recorder, tone) in [
            (Some("PippyG"), Tone::Confirmed),
            (Some("Pettersson D1000X"), Tone::Plain),
            (None, Tone::Plain),
        ] {
            let report = report(
                &File {
                    recorder,
                    ..WAV_384
                },
                &samples,
            );
            let row = &group(&report, GroupKey::RecorderTests).rows[0];
            assert_eq!((row.value.as_str(), row.tone), ("Match", tone));
            assert!(row.numbers.iter().any(|(k, _)| k == OTHER_MATCHES));
        }
    }

    #[test]
    fn numbers_that_round_to_zero_have_no_sign() {
        assert_eq!(signed(-0.5, 3), "\u{2212}0.500");
        assert_eq!(signed(0.0104, 3), "+0.010");
        assert_eq!(signed(-0.000_4, 3), "0.000");
        assert_eq!(signed(0.0, 1), "0.0");
    }

    #[test]
    fn a_known_recorder_shows_its_converter_and_where_that_is_from() {
        let row = |recorder| {
            let report = report(
                &File {
                    recorder: Some(recorder),
                    ..WAV_384
                },
                &noise(20_000, 0.5),
            );
            let rows = &group(&report, GroupKey::Recorder).rows;
            rows.iter()
                .find(|r| r.label == "Known to write")
                .unwrap()
                .clone()
        };
        let adc = |row: &Row| {
            let (_, v) = row
                .numbers
                .iter()
                .find(|(k, _)| k == "Converter (ADC)")
                .unwrap();
            v.clone()
        };
        let mix = row("SoundDevice Mix 3");
        assert_eq!(adc(&mix), "32-bit (stated by maker)");
        assert!(mix.link.is_some());
        assert!(mix.how.is_empty());
        assert_eq!(adc(&row("AudioMoth 1.2.0")), "12-bit (from its firmware)");
        assert_eq!(adc(&row("PippyG")), "12-bit (from its firmware)");
    }

    #[test]
    fn exact_zeros_are_reported_for_every_kind_of_file() {
        let mut samples = noise(20_000, 0.5);
        samples
            .iter_mut()
            .filter(|s| **s == 0.0)
            .for_each(|s| *s = 0.1);
        let sign = |file: &File, samples: &[f32]| {
            let report = report(file, samples);
            let row = group(&report, GroupKey::SampleValues).rows[0].clone();
            let charts = report.bit_charts.map(|c| c.zero);
            (row, charts)
        };
        let files = [
            WAV_384,
            File {
                bits: 24,
                ..WAV_384
            },
            File {
                bits: 32,
                is_float: true,
                ..WAV_384
            },
            File {
                bits: 0,
                format: AudioFormat::Mp3,
                ..WAV_384
            },
        ];
        for file in &files {
            let (row, charts) = sign(file, &samples);
            assert!(row.value.ends_with(", 0% exactly zero"), "{}", row.value);
            assert!(row
                .numbers
                .contains(&("Samples exactly zero".to_string(), "0".to_string())));
            let expected = (file.bits > 0).then(|| "Exactly zero: 0 samples".to_string());
            assert_eq!(charts, expected);
        }
        samples[..1_000].fill(0.0);
        for file in &files {
            let (row, charts) = sign(file, &samples);
            assert!(row.value.ends_with(", 5.0% exactly zero"), "{}", row.value);
            let expected = (file.bits > 0)
                .then(|| "Exactly zero: 1,000 samples, in neither chart".to_string());
            assert_eq!(charts, expected);
        }
    }

    #[test]
    fn copied_text_has_the_reasons_the_sources_and_the_chosen_charts() {
        let samples = noise(20_000, 0.25);
        let file = File {
            rate: 500_000,
            recorder: Some("AudioMoth"),
            ..WAV_384
        };
        let text = to_text(&report(&file, &samples));
        for part in [
            "\n  AudioMoth: Not applicable\n      The test needs a sample rate from",
            "\n      Converter (ADC): 12-bit (from its firmware)\n",
            "\n      Source: AudioMoth firmware source, https://github.com/",
            "\n  How often each bit is 1\n      Above zero: ",
            "\n      Below zero: ",
            "\n      Exactly zero: ",
        ] {
            assert!(text.contains(part), "{part:?} is not in\n{text}");
        }
        let flipped = to_text(&report(
            &File {
                view: BitView::Flipped,
                ..file
            },
            &samples,
        ));
        assert!(flipped.contains("\n      All 20,000 samples, below zero flipped\n"));
        assert!(!flipped.contains("Above zero: "));
    }

    #[test]
    fn a_w4v_file_is_reported_as_lossy_in_every_group() {
        // W4V is decoded to 16-bit samples, unlike MP3, but the file does not
        // store them. Quiet, so the top bits are unused; one odd low bit.
        let mut samples: Vec<f32> = noise(40_000, 0.05)
            .iter()
            .map(|s| (s * 16_384.0).round() / 16_384.0)
            .collect();
        samples[20_000] = 101.0 / 32_768.0;
        let wav = report(&WAV_384, &samples);
        let odd = |r: &DataReport| group(r, GroupKey::SampleValues).rows.len() > 1;
        assert!(wav.bit_charts.is_some() && odd(&wav));
        assert!(to_text(&wav).contains("Unused top bits: "));
        for (format, bits) in [(AudioFormat::W4v, 16), (AudioFormat::Mp3, 0)] {
            let report = report(
                &File {
                    format,
                    bits,
                    ..WAV_384
                },
                &samples,
            );
            assert!(report.bit_charts.is_none() && !odd(&report));
            let sign = &group(&report, GroupKey::SampleValues).rows[0];
            assert_eq!(
                sign.data,
                "The decoded samples. A lossy file does not store sample values."
            );
            assert!(sign.value.ends_with(" exactly zero"));
            assert!(!to_text(&report).contains("Unused top bits"));
            for row in &group(&report, GroupKey::RecorderTests).rows {
                assert_eq!(row.value, "Not applicable");
                assert!(row.reason.contains("is a lossy format"), "{}", row.reason);
            }
        }
    }

    #[test]
    fn levels_of_a_shifted_square_wave() {
        let samples: Vec<f32> = (0..20_000)
            .map(|i| if i % 2 == 0 { 0.5 } else { -0.25 })
            .collect();
        let lv = LevelStats::measure(&samples).unwrap();
        assert!((lv.peak - 0.375).abs() < 1e-6);
        assert!((lv.dc - 0.125).abs() < 1e-6);
        assert!(lv.dc_notable());
        assert_eq!(dbfs_text(db(0.5)), "\u{2212}6.0 dBFS");
        assert_eq!(dbfs_text(db(10f64.powf(0.5))), "+10.0 dBFS");
        assert_eq!(dbfs_text(db(1.0)), "0.0 dBFS");
        assert!(lv.floor_rms.is_some_and(|f| (f - 0.375).abs() < 1e-6));
    }
}
