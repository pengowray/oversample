//! Compose a tiered "effective bit depth" verdict from the lower-level
//! analyses, leading with the strongest claim we can make and falling
//! back through weaker evidence.
//!
//! The user's primary question is "what's the *true* bit depth of this
//! recording?" The container bit depth (e.g. 16-bit WAV) is often
//! misleading — many recorders zero-pad or DSP-shape a lower-bit-depth
//! ADC stream into a higher-bit-depth container. This module merges:
//!
//! - **Value coverage** (counting distinct sample values) — gives a
//!   mathematically certain upper bound: a 16-bit file using only 4083
//!   distinct values is *provably* ≤ 12-bit effective.
//! - **LSB stride GCD** — if every sample is a multiple of 2^N, the low
//!   N bits are literally zero, also mathematically certain.
//! - **LSB autocorrelation chi² / autocorrelation** — statistical
//!   evidence that the low bits carry deterministic DSP residue rather
//!   than analog noise.
//! - **Firmware-family detectors** (`pipistrelle`, `audiomoth`) — soft
//!   hints that the file's structure matches a known 12-bit + DSP firmware.
//!
//! The output is a `BitDepthCertainty` with:
//! - A single **headline** statement (the strongest single claim).
//! - A `certainty` band (Certain / HighConfidence / Suggestive).
//! - The strongest **upper bound** (and best estimate) we can prove.
//! - A list of supporting `Fact`s, certainty-strongest-first.

use crate::dsp::audiomoth::{AudioMothResult, AudioMothVerdict};
use crate::dsp::bit_analysis::BitAnalysis;
use crate::dsp::float_grid::{FloatGridResult, FloatGridVerdict};
use crate::dsp::lsb_autocorr::{LsbAutocorrResult, LsbVerdict};
use crate::dsp::pipistrelle::{PipistrelleResult, PipistrelleVerdict};
use crate::types::AudioFormat;

/// Returns `true` for lossy-compressed files whose decoded samples
/// don't carry meaningful bit-depth information about the original
/// recording: a file with no PCM depth (`container_bits` is
/// `FileMetadata::LOSSY_BITS`: MP3, Vorbis, AAC), or W4V, whose block
/// codec is lossy but decodes onto a 16-bit grid. The LSB stride /
/// autocorrelation / inverse-filter tests are all destroyed by the codec.
///
/// FLAC, WAV and ALAC (in M4A) are lossless; all bit-depth tests are
/// meaningful.
pub fn is_lossy_compressed(format: AudioFormat, container_bits: u16) -> bool {
    container_bits == crate::types::FileMetadata::LOSSY_BITS || format == AudioFormat::W4v
}

/// The bit-depth verdict for a lossy file: the analysis doesn't apply.
/// `container_bits` is 0 for a file with no PCM depth.
pub fn lossy_verdict(format: AudioFormat, container_bits: u16) -> BitDepthCertainty {
    BitDepthCertainty {
        container_bits,
        upper_bound: container_bits,
        best_estimate: container_bits,
        sample_bits: container_bits,
        kind: BitDepthKind::Lossy,
        certainty: CertaintyLevel::Suggestive,
        headline: format!("Lossy {format}: no bit depth to measure"),
        facts: vec![Fact {
            kind: FactKind::Lossy,
            certainty: CertaintyLevel::Certain,
            statement: format!(
                "{format} is a lossy format. Its decoder rebuilds the sound, so the \
                 decoded samples say nothing about the recorder's bit depth."
            ),
            how: "Bit-depth tests look at exact sample values. A lossy file does not store \
                  sample values, so the tests are skipped."
                .into(),
            data: String::new(),
            numbers: Vec::new(),
        }],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertaintyLevel {
    /// Follows from counting or arithmetic on the samples analysed.
    /// E.g. every sample divides by 16.
    Certain,
    /// Strong statistical evidence with explicit thresholds (chi²
    /// p < 0.001, autocorrelation well above noise floor, etc.).
    HighConfidence,
    /// Soft hint — firmware-family signature matches, value coverage
    /// suggestive but not definitive.
    Suggestive,
}

impl CertaintyLevel {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Certain => "certain",
            Self::HighConfidence => "likely",
            Self::Suggestive => "a hint",
        }
    }

    /// Order strongest first.
    fn rank(&self) -> u8 {
        match self {
            Self::Certain => 0,
            Self::HighConfidence => 1,
            Self::Suggestive => 2,
        }
    }
}

/// Which test a [`Fact`] is the result of. The verdict is chosen from these,
/// never from a fact's wording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactKind {
    /// Every sample is a multiple of 2^N.
    ZeroPadded,
    /// Fewer different sample values than the file's depth allows.
    FewValues,
    /// Every possible value appears.
    AllValuesUsed,
    /// More than half of the possible values appear.
    MostValuesUsed,
    /// The low bits are zero in the quietest stretch only.
    QuietZeroPadded,
    /// The low bits of the quietest stretch show a pattern.
    LowBitPattern,
    /// The low bits of the quietest stretch look like noise.
    LowBitNoise,
    /// The quietest stretch is too loud for the low-bit test.
    LowBitUntestable,
    /// Pipistrelle firmware filter fits.
    PipistrelleFit,
    /// AudioMoth firmware filter fits.
    AudioMothFit,
    /// A result of the 32-bit float step test.
    Float,
    /// Lossy file: nothing to test.
    Lossy,
}

/// One test result behind the bit-depth verdict.
#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub kind: FactKind,
    pub certainty: CertaintyLevel,
    /// The result in one sentence, with its numbers.
    pub statement: String,
    /// How the test works, for a reader who has not met it.
    pub how: String,
    /// Which samples the test used. Empty when it used all analysed samples.
    pub data: String,
    /// The test's raw numbers: label and value.
    pub numbers: Vec<(String, String)>,
}

impl Fact {
    fn float(certainty: CertaintyLevel, statement: String) -> Self {
        Fact {
            kind: FactKind::Float,
            certainty,
            statement,
            how: FLOAT_HOW.into(),
            data: String::new(),
            numbers: Vec::new(),
        }
    }
}

const FLOAT_HOW: &str = "A recorder that turns whole-number readings into 32-bit float \
    multiplies each reading by a fixed gain, so every sample is a whole multiple of one \
    step. The app searches for a step that most samples are multiples of. Each channel is \
    tested on its own.";

const LOW_BIT_HOW: &str = "The app finds the quietest 4,096 samples in a row and looks at \
    the lowest 4 bits of each. When those bits come from the recorder's converter, they are \
    random: \
    each of the 16 possible patterns turns up about equally often, and one sample's bits \
    say nothing about the next sample's. Bits that were filled in by processing show a \
    pattern instead. The test needs a quiet stretch, because loud sound makes any low bits \
    look random.";

/// What the tests found, as a category the UI can compare with what a
/// recorder is known to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitDepthKind {
    /// Every sample is a multiple of 2^padding: `bits`-bit samples.
    ZeroPadded {
        bits: u16,
    },
    /// Full depth in loud parts, `bits` in the quietest stretch.
    QuietZeroPadded {
        bits: u16,
    },
    /// Low bits or a firmware filter point to a converter of about `bits`.
    /// Only for 16-bit files: the tests look at the lowest 4 bits, so they
    /// say nothing about converter size in a deeper file.
    Processed {
        bits: u16,
    },
    /// The lowest bits of a file deeper than 16 bits follow a pattern.
    LowBitPattern,
    /// The tests found the file's own depth in use.
    FullDepth,
    /// The tests could not tell.
    Unresolved,
    /// A 32-bit float file (see the float facts).
    Float,
    /// A float file holding exact `bits`-bit integers.
    FloatOfIntegers {
        bits: u16,
    },
    Lossy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BitDepthCertainty {
    /// Container bit depth (e.g. 16 for a 16-bit WAV).
    pub container_bits: u16,
    /// Tightest certain upper bound on the information in the analysed
    /// samples. A quiet recording lowers this on any recorder.
    pub upper_bound: u16,
    /// Best single estimate of the recorder's bit depth.
    pub best_estimate: u16,
    /// Resolution of the sample values: the container depth less the low
    /// bits that are always zero.
    pub sample_bits: u16,
    pub kind: BitDepthKind,
    /// Certainty about `best_estimate`.
    pub certainty: CertaintyLevel,
    /// Single user-facing headline line, e.g. "12-bit samples in a 16-bit file".
    pub headline: String,
    /// Detail facts, certainty-strongest-first.
    pub facts: Vec<Fact>,
}

fn count(n: u64) -> String {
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

pub fn compose(
    container_bits: u16,
    is_float: bool,
    format: AudioFormat,
    bit: &BitAnalysis,
    lsb: &LsbAutocorrResult,
    pip: Option<&PipistrelleResult>,
    am: Option<&AudioMothResult>,
    float_grid: &[FloatGridResult],
) -> BitDepthCertainty {
    // Lossy-compressed audio: all bit-depth signatures are destroyed by
    // the codec, so the analysis isn't measuring the original ADC.
    if is_lossy_compressed(format, container_bits) {
        return lossy_verdict(format, container_bits);
    }

    // Float files are a different beast — we don't reduce their depth via these tests.
    if is_float {
        if let Some(verdict) = compose_float_grid(container_bits, float_grid) {
            return verdict;
        }
        return BitDepthCertainty {
            container_bits,
            upper_bound: container_bits,
            best_estimate: container_bits,
            sample_bits: container_bits,
            kind: BitDepthKind::Float,
            certainty: CertaintyLevel::Certain,
            headline: format!("{container_bits}-bit float"),
            facts: Vec::new(),
        };
    }

    let mut facts: Vec<Fact> = Vec::new();
    let mut upper_bound = container_bits;
    let mut best_estimate = container_bits;
    let mut sample_bits = container_bits;
    let low_bit_data = format!(
        "{} samples starting at sample {}, the quietest stretch of the analysed audio. \
         No other samples are used.",
        count(lsb.window_size as u64),
        count(lsb.quietest_window_idx as u64),
    );
    let low_bit_numbers = || {
        let mut numbers = low_bit_base_numbers(lsb);
        // A repeat of 1 sample is "always the same", which the result already says.
        if let Some(period) = lsb.low_bit_period.filter(|&p| p > 1) {
            numbers.push((
                "Low bits repeat".to_string(),
                format!(
                    "every {period} samples ({:.0}% of the stretch matches)",
                    lsb.low_bit_period_match * 100.0
                ),
            ));
        }
        numbers
    };

    // ── 1. Counting: every sample is a multiple of 2^N ─────────────────
    if let LsbVerdict::ZeroPaddedNBit {
        padding_bits,
        effective_bits,
    } = lsb.verdict
    {
        upper_bound = upper_bound.min(effective_bits);
        best_estimate = effective_bits;
        sample_bits = effective_bits;
        let multiple = 1u64 << padding_bits;
        facts.push(Fact {
            kind: FactKind::ZeroPadded,
            certainty: CertaintyLevel::Certain,
            statement: format!(
                "Every analysed sample is a multiple of {multiple}, so the lowest {} of the \
                 {container_bits} {} always 0.",
                if padding_bits == 1 {
                    "bit".to_string()
                } else {
                    format!("{padding_bits} bits")
                },
                if padding_bits == 1 { "is" } else { "are" },
            ),
            how: format!(
                "The app reads every sample as a whole number and finds the largest number \
                 that divides all of them. A recorder that stores {effective_bits}-bit \
                 readings in a {container_bits}-bit file multiplies each reading by \
                 {multiple}, which leaves the lowest {padding_bits} bit{} empty.",
                if padding_bits == 1 { "" } else { "s" },
            ),
            data: String::new(),
            numbers: vec![(
                "Largest number that divides every sample".into(),
                count(lsb.gcd_nonzero as u64),
            )],
        });
    }

    // ── 2. How many different values appear ───────────────────────────
    // A count of values bounds the information in these samples. It does
    // not bound the recorder: a quiet recording uses few values on any
    // recorder. So it never sets `sample_bits` or the verdict.
    if let Some(ref vc) = bit.value_coverage {
        let ceil_bits = vc.resolution_bits.ceil() as u16;
        let values_how = format!(
            "The app counts how many different sample values appear. A {container_bits}-bit \
             file has {} possible values. A quiet recording uses few of them on any \
             recorder, so a low count does not show a recorder with fewer bits.",
            count(vc.value_space as u64),
        );
        let numbers = vec![
            (
                "Different values".to_string(),
                format!(
                    "{} of {} ({:.1}%)",
                    count(vc.unique_count as u64),
                    count(vc.value_space as u64),
                    vc.coverage_pct
                ),
            ),
            (
                "Bits needed to number them".to_string(),
                format!("{:.2} (log\u{2082} of the count)", vc.resolution_bits),
            ),
        ];
        let (kind, certainty, statement) = if vc.unique_count as u64 == vc.value_space as u64 {
            (
                FactKind::AllValuesUsed,
                CertaintyLevel::Certain,
                format!(
                    "All {} possible sample values are used.",
                    count(vc.value_space as u64)
                ),
            )
        } else if ceil_bits < upper_bound || vc.coverage_pct <= 50.0 {
            upper_bound = upper_bound.min(ceil_bits);
            (
                FactKind::FewValues,
                CertaintyLevel::Certain,
                format!(
                    "{} different sample values are used, out of {} that {} samples can have.",
                    count(vc.unique_count as u64),
                    count(1u64 << sample_bits),
                    format_args!("{sample_bits}-bit"),
                ),
            )
        } else {
            (
                FactKind::MostValuesUsed,
                CertaintyLevel::HighConfidence,
                format!(
                    "{} of {} possible sample values are used ({:.0}%).",
                    count(vc.unique_count as u64),
                    count(vc.value_space as u64),
                    vc.coverage_pct,
                ),
            )
        };
        facts.push(Fact {
            kind,
            certainty,
            statement,
            how: values_how,
            data: String::new(),
            numbers,
        });
    }

    // ── 3. The low bits of the quietest stretch ───────────────────────
    match lsb.verdict {
        LsbVerdict::QuietSectionZeroPadded {
            effective_bits_in_quiet,
            padding_bits,
        } => {
            facts.push(Fact {
                kind: FactKind::QuietZeroPadded,
                certainty: CertaintyLevel::HighConfidence,
                statement: format!(
                    "In the quietest stretch the lowest {padding_bits} bits of every sample \
                     are 0, so quiet parts are stored at {effective_bits_in_quiet}-bit. \
                     Louder parts use all {container_bits} bits.",
                ),
                how: format!(
                    "{LOW_BIT_HOW} Here the low bits are all 0 in that stretch but not in \
                     the whole file. Some recorders stop writing the low bits when the \
                     sound drops below a set level."
                ),
                data: low_bit_data.clone(),
                numbers: low_bit_numbers(),
            });
        }
        LsbVerdict::DspPaddedLowBitDepth {
            effective_bits_guess,
        } => {
            facts.push(Fact {
                kind: FactKind::LowBitPattern,
                certainty: CertaintyLevel::HighConfidence,
                statement: if container_bits == 16 {
                    format!(
                        "The lowest {} bits follow a pattern in the quietest stretch. \
                         Readings from a converter of about {effective_bits_guess} bits, \
                         filtered by the recorder, leave such a pattern.",
                        lsb.n_low,
                    )
                } else {
                    format!(
                        "The lowest {} bits follow a pattern in the quietest stretch, so \
                         they were filled in by processing.",
                        lsb.n_low,
                    )
                },
                how: LOW_BIT_HOW.into(),
                data: low_bit_data.clone(),
                numbers: low_bit_numbers(),
            });
            best_estimate = best_estimate.min(effective_bits_guess);
        }
        LsbVerdict::ConsistentWithClaimedBitDepth => {
            facts.push(Fact {
                kind: FactKind::LowBitNoise,
                certainty: CertaintyLevel::HighConfidence,
                statement: format!(
                    "The lowest {} bits are random in the quietest stretch, as they are \
                     when they come from the recorder's converter.",
                    lsb.n_low,
                ),
                how: LOW_BIT_HOW.into(),
                data: low_bit_data.clone(),
                numbers: low_bit_numbers(),
            });
        }
        LsbVerdict::Inconclusive => {
            facts.push(Fact {
                kind: FactKind::LowBitUntestable,
                certainty: CertaintyLevel::Suggestive,
                statement: format!(
                    "The low-bit test gave no result: the quietest stretch is too loud \
                     (its samples spread over {:.0} steps; the test needs 16 or fewer).",
                    lsb.quietest_window_stdev,
                ),
                how: LOW_BIT_HOW.into(),
                data: low_bit_data.clone(),
                numbers: low_bit_numbers(),
            });
        }
        _ => {}
    }

    // ── 4. Hints: known firmware filters ──────────────────────────────
    if let Some(p) = pip {
        if matches!(p.verdict, PipistrelleVerdict::Match) {
            facts.push(Fact {
                kind: FactKind::PipistrelleFit,
                certainty: CertaintyLevel::Suggestive,
                statement: format!(
                    "The Pipistrelle firmware's filter fits: undoing it gives whole \
                     numbers from 0 to 4095, the range of a 12-bit converter (error {:.2}%).",
                    p.best_normalized_residual * 100.0,
                ),
                how: PIPISTRELLE_HOW.into(),
                data: format!(
                    "{} stretches of the analysed audio; {} skipped as too quiet.",
                    p.windows_used, p.windows_skipped_silent
                ),
                numbers: Vec::new(),
            });
            best_estimate = best_estimate.min(12);
        }
    }
    if let Some(a) = am {
        if matches!(a.verdict, AudioMothVerdict::Match) {
            if let Some(s) = a.best.as_ref() {
                facts.push(Fact {
                    kind: FactKind::AudioMothFit,
                    certainty: CertaintyLevel::Suggestive,
                    statement: format!(
                        "The AudioMoth firmware's filter fits (cut-off {} Hz, gain {:.1}): \
                         undoing it gives whole numbers, as a 12-bit converter would.",
                        s.cutoff_hz, s.gain_total,
                    ),
                    how: AUDIOMOTH_HOW.into(),
                    data: format!(
                        "{} stretches of the analysed audio; {} skipped as too quiet.",
                        a.windows_used, a.windows_skipped_silent
                    ),
                    numbers: vec![(
                        "Average distance from a whole number".into(),
                        format!("{:.3} (unrelated audio gives 0.25)", s.mean_abs_frac),
                    )],
                });
                best_estimate = best_estimate.min(12);
            }
        }
    }

    // ── Verdict, chosen from the kinds of fact found ───────────────────
    let has = |k: FactKind| facts.iter().any(|f| f.kind == k);
    let c = container_bits;
    let (kind, certainty, headline) = if has(FactKind::ZeroPadded) {
        (
            BitDepthKind::ZeroPadded { bits: sample_bits },
            CertaintyLevel::Certain,
            format!("{sample_bits}-bit samples in a {c}-bit file"),
        )
    } else if let LsbVerdict::QuietSectionZeroPadded {
        effective_bits_in_quiet,
        ..
    } = lsb.verdict
    {
        (
            BitDepthKind::QuietZeroPadded {
                bits: effective_bits_in_quiet,
            },
            CertaintyLevel::HighConfidence,
            format!("{c}-bit, with quiet parts stored at {effective_bits_in_quiet}-bit"),
        )
    } else if has(FactKind::LowBitPattern) && c != 16 {
        (
            BitDepthKind::LowBitPattern,
            CertaintyLevel::HighConfidence,
            format!(
                "{c}-bit file whose lowest {} bits were filled in by processing",
                lsb.n_low
            ),
        )
    } else if has(FactKind::LowBitPattern) {
        (
            BitDepthKind::Processed {
                bits: best_estimate,
            },
            CertaintyLevel::HighConfidence,
            format!("{c}-bit file, probably from a converter of about {best_estimate} bits"),
        )
    } else if c == 16 && (has(FactKind::PipistrelleFit) || has(FactKind::AudioMothFit)) {
        (
            BitDepthKind::Processed {
                bits: best_estimate,
            },
            CertaintyLevel::Suggestive,
            format!("{c}-bit file, possibly from a {best_estimate}-bit converter"),
        )
    } else if has(FactKind::LowBitNoise)
        || has(FactKind::AllValuesUsed)
        || has(FactKind::MostValuesUsed)
    {
        (
            BitDepthKind::FullDepth,
            CertaintyLevel::HighConfidence,
            format!("{c}-bit, with all {c} bits in use"),
        )
    } else {
        (
            BitDepthKind::Unresolved,
            CertaintyLevel::Suggestive,
            format!("{c}-bit file. The tests could not show whether all {c} bits are in use"),
        )
    };

    // Sort facts certainty-strongest-first (stable sort preserves insertion order within tier).
    facts.sort_by_key(|f| f.certainty.rank());

    BitDepthCertainty {
        container_bits,
        upper_bound,
        best_estimate,
        sample_bits,
        kind,
        certainty,
        headline,
        facts,
    }
}

/// The low-bit test's raw numbers, with what each would be for random bits.
fn low_bit_base_numbers(lsb: &LsbAutocorrResult) -> Vec<(String, String)> {
    vec![

            (
                "Spread of the quietest stretch".to_string(),
                format!(
                    "{:.1} steps (standard deviation; 1 step is the smallest change the file can store; the test needs 16 or fewer)",
                    lsb.quietest_window_stdev
                ),
            ),
            (
                "Evenness of the 16 patterns".to_string(),
                format!(
                    "chi-squared {:.0} (random bits give about 15; above 200 counts as a pattern)",
                    lsb.quiet_lsb_chi2
                ),
            ),
            (
                "Link to the next sample".to_string(),
                format!(
                    "{:+.3} (autocorrelation at lag 1; random bits give about 0, beyond \u{00B1}0.05 counts as a pattern)",
                    lsb.quiet_lsb_lag1_acf
                ),
            ),
            (
                "Link to the sample 256 later".to_string(),
                format!("{:+.3} (autocorrelation at lag 256)", lsb.quiet_lsb_lag256_acf),
            ),
            (
                "Samples with any low bit set".to_string(),
                format!(
                    "{:.1}% (random bits give about 94%)",
                    lsb.quiet_lsb_nonzero_frac * 100.0
                ),
            ),
    ]
}

pub const PIPISTRELLE_HOW: &str = "The firmware of the Pipistrelle family of bat detectors \
    is published. It takes 12-bit readings (whole numbers from 0 to 4095) and filters them in \
    a known way before writing the file. The app undoes that filter on the loudest stretches \
    of the file. If the file came from this firmware, undoing the filter gives nearly whole \
    numbers from 0 to 4095, and applying the filter to them again gives back the file. The \
    test needs a 16-bit file at about 384 kHz.";

pub const AUDIOMOTH_HOW: &str = "AudioMoth firmware is published. It takes 12-bit readings, \
    removes very low frequencies with a simple filter (cut-off 8 or 48 Hz) and multiplies by \
    a fixed gain. The app undoes the filter and the gain for each setting the firmware \
    allows (two cut-offs, four gains). If the file came from this firmware, the results are \
    whole numbers. Files from a Song Meter Mini Bat with its firmware version 2 or later \
    also match.";

/// Verdict for a float file from the per-channel grid results, or `None` when
/// no channel could be tested yet. Reports the channel with the most structure,
/// because a nearly silent channel says little about the recorder.
fn compose_float_grid(
    container_bits: u16,
    channels: &[FloatGridResult],
) -> Option<BitDepthCertainty> {
    fn rank(r: &FloatGridResult) -> Option<u8> {
        match r.verdict {
            FloatGridVerdict::TwoSteps => Some(0),
            FloatGridVerdict::OneStep => Some(1),
            FloatGridVerdict::IntegerSource { .. } => Some(2),
            FloatGridVerdict::NoFixedStep => Some(3),
            FloatGridVerdict::TooFewSamples | FloatGridVerdict::NotApplicable => None,
        }
    }
    let (index, chosen) = channels
        .iter()
        .enumerate()
        .filter(|(_, r)| rank(r).is_some())
        .min_by_key(|(_, r)| rank(r))?;

    let mut facts = Vec::new();
    let fact = Fact::float;

    let channels_differ = channels
        .iter()
        .filter(|r| rank(r).is_some())
        .any(|r| !same_grid(r, chosen));
    if channels_differ {
        facts.push(fact(
            CertaintyLevel::Certain,
            format!(
                "Showing channel {} only. The channels gave different results.",
                index + 1
            ),
        ));
    }

    let (certainty, headline, upper_bound, best_estimate) = match chosen.verdict {
        FloatGridVerdict::IntegerSource { bits } => (
            CertaintyLevel::Certain,
            format!(
                "32-bit float file, but exactly {bits}-bit integers. \
                 Converting to {bits}-bit integer is lossless."
            ),
            bits,
            bits,
        ),
        FloatGridVerdict::NoFixedStep => (
            CertaintyLevel::Suggestive,
            "32-bit float file with no fixed step found. Mixing or filtering can hide one."
                .to_string(),
            container_bits,
            container_bits,
        ),
        _ => {
            let fine = chosen.fine?;
            let resolution = whole_bits_at_full_scale(fine.step);
            let best = chosen.path_bits.or(resolution).unwrap_or(container_bits);
            let headline = if let Some(coarse) = chosen.coarse {
                facts.push(fact(
                    CertaintyLevel::HighConfidence,
                    "Samples came from integers, not a continuous float signal.".to_string(),
                ));
                facts.push(fact(
                    CertaintyLevel::HighConfidence,
                    format!(
                        "Fine step {}, coarse step {}; coarse step is {:.1} dB larger.",
                        step_text(fine.step),
                        step_text(coarse.step),
                        chosen.step_ratio_db().unwrap_or(0.0),
                    ),
                ));
                facts.push(fact(
                    CertaintyLevel::Suggestive,
                    "Consistent with recorders that use one ADC path for quiet sound \
                     and another for loud sound."
                        .to_string(),
                ));
                "32-bit float file, but most samples are multiples of two fixed steps".to_string()
            } else {
                format!(
                    "32-bit float file with one fixed step, {}: integers multiplied by a gain",
                    step_text(fine.step),
                )
            };
            if let Some(bits) = resolution {
                let name = if chosen.coarse.is_some() {
                    "Fine step"
                } else {
                    "This step"
                };
                facts.push(fact(
                    CertaintyLevel::HighConfidence,
                    format!(
                        "{name} equals {bits}-bit integer resolution across full scale, \
                         sign included."
                    ),
                ));
            }
            (
                CertaintyLevel::HighConfidence,
                headline,
                container_bits,
                best,
            )
        }
    };

    if let Some(ceiling) = chosen.flat_ceiling {
        let mut statement = format!(
            "Clipped: {} samples at the peak of {:+.1} dBFS.",
            ceiling.samples,
            20.0 * ceiling.value.log10(),
        );
        if let Some(bits) = chosen.path_bits {
            let name = if chosen.coarse.is_some() {
                "coarse "
            } else {
                ""
            };
            statement.push_str(&format!(
                " The peak is exactly 2^{} {name}steps from zero, which is the range of a \
                 {bits}-bit integer.",
                bits - 1,
            ));
        }
        facts.push(fact(CertaintyLevel::HighConfidence, statement));
    }

    if chosen.fine.is_some() {
        facts.push(fact(
            CertaintyLevel::Suggestive,
            "A gain change rescales the step, so step size alone can't show the \
             recorder's original step."
                .to_string(),
        ));
    }

    facts.sort_by_key(|f| f.certainty.rank());
    let kind = match chosen.verdict {
        FloatGridVerdict::IntegerSource { bits } => BitDepthKind::FloatOfIntegers { bits },
        _ => BitDepthKind::Float,
    };
    Some(BitDepthCertainty {
        container_bits,
        upper_bound,
        best_estimate,
        sample_bits: best_estimate,
        kind,
        certainty,
        headline,
        facts,
    })
}

/// Bit width whose full-scale step this is, when it is within 0.1% of a power of 2.
fn whole_bits_at_full_scale(step: f64) -> Option<u16> {
    let exponent = (1.0 / step).log2();
    let near_whole = (2f64.powf(exponent.round()) * step - 1.0).abs() < 1e-3;
    (near_whole && (7.0..=31.0).contains(&exponent.round())).then_some(exponent.round() as u16 + 1)
}

fn step_text(step: f64) -> String {
    format!("2^{:.2}", step.log2())
}

fn same_grid(a: &FloatGridResult, b: &FloatGridResult) -> bool {
    fn same_step(
        a: Option<crate::dsp::float_grid::GridStep>,
        b: Option<crate::dsp::float_grid::GridStep>,
    ) -> bool {
        match (a, b) {
            (Some(x), Some(y)) => (x.step / y.step - 1.0).abs() < 1e-3,
            (None, None) => true,
            _ => false,
        }
    }
    a.verdict == b.verdict && same_step(a.fine, b.fine) && same_step(a.coarse, b.coarse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::bit_analysis::{BitAnalysis, ValueCoverage};
    use crate::dsp::float_grid::{FlatCeiling, GridStep};
    use crate::dsp::lsb_autocorr::{LsbAutocorrResult, LsbVerdict};

    fn default_bit_analysis(bits: u16, vc: Option<ValueCoverage>) -> BitAnalysis {
        BitAnalysis {
            bits_per_sample: bits,
            is_float: false,
            total_samples: 16384,
            duration_secs: 1.0,
            bit_stats: vec![],
            bit_cautions: vec![],
            effective_bits: bits,
            effective_bits_f64: bits as f64,
            summary: String::new(),
            warnings: vec![],
            positive_counts: vec![],
            negative_counts: vec![],
            positive_total: 0,
            negative_total: 0,
            zero_total: 0,
            pair_counts: vec![],
            headroom_bits: 0,
            noise_floor_db: -80.0,
            value_coverage: vc,
        }
    }

    fn default_lsb(verdict: LsbVerdict) -> LsbAutocorrResult {
        LsbAutocorrResult {
            verdict,
            explanation: String::new(),
            n_low: 4,
            window_size: 4096,
            gcd_nonzero: 1,
            quietest_window_idx: 0,
            quietest_window_stdev: 5.0,
            quiet_lsb_nonzero_frac: 0.5,
            quiet_lsb_chi2: 10.0,
            quiet_lsb_lag1_acf: 0.0,
            quiet_lsb_lag256_acf: 0.0,
            low_bit_period: None,
            low_bit_period_match: 0.0,
        }
    }

    #[test]
    fn zero_padded_gives_certain_upper_bound() {
        let bit = default_bit_analysis(16, None);
        let lsb = default_lsb(LsbVerdict::ZeroPaddedNBit {
            effective_bits: 12,
            padding_bits: 4,
        });
        let r = compose(16, false, AudioFormat::Wav, &bit, &lsb, None, None, &[]);
        assert_eq!(r.upper_bound, 12);
        assert_eq!(r.best_estimate, 12);
        assert_eq!(r.certainty, CertaintyLevel::Certain);
        assert_eq!(r.kind, BitDepthKind::ZeroPadded { bits: 12 });
        assert_eq!(r.sample_bits, 12);
        assert_eq!(r.headline, "12-bit samples in a 16-bit file");
        assert!(r.facts.iter().any(|f| f.kind == FactKind::ZeroPadded));
    }

    #[test]
    fn quiet_zero_padded_file_is_still_12_bit() {
        // A quiet Song Meter Mini Bat file: 203 values, every one a multiple of 16.
        let bit = default_bit_analysis(
            16,
            Some(ValueCoverage {
                unique_count: 203,
                value_space: 65536,
                coverage_pct: 0.3,
                resolution_bits: 7.67,
            }),
        );
        let lsb = default_lsb(LsbVerdict::ZeroPaddedNBit {
            effective_bits: 12,
            padding_bits: 4,
        });
        let r = compose(16, false, AudioFormat::Wav, &bit, &lsb, None, None, &[]);
        assert_eq!(r.kind, BitDepthKind::ZeroPadded { bits: 12 });
        assert_eq!(r.best_estimate, 12);
        assert_eq!(r.upper_bound, 8);
        assert_eq!(r.headline, "12-bit samples in a 16-bit file");
    }

    #[test]
    fn value_coverage_caps_upper_bound() {
        let bit = default_bit_analysis(
            16,
            Some(ValueCoverage {
                unique_count: 4096,
                value_space: 65536,
                coverage_pct: 6.25,
                resolution_bits: 12.0,
            }),
        );
        let lsb = default_lsb(LsbVerdict::Inconclusive);
        let r = compose(16, false, AudioFormat::Wav, &bit, &lsb, None, None, &[]);
        // Few values bound the information in the samples, not the recorder.
        assert_eq!(r.upper_bound, 12);
        assert_eq!(r.sample_bits, 16);
        assert_eq!(r.kind, BitDepthKind::Unresolved);
        assert!(r.facts.iter().any(|f| f.kind == FactKind::FewValues));
    }

    #[test]
    fn genuine_16bit_when_full_coverage() {
        let bit = default_bit_analysis(
            16,
            Some(ValueCoverage {
                unique_count: 60000,
                value_space: 65536,
                coverage_pct: 91.5,
                resolution_bits: 15.87,
            }),
        );
        let lsb = default_lsb(LsbVerdict::ConsistentWithClaimedBitDepth);
        let r = compose(16, false, AudioFormat::Wav, &bit, &lsb, None, None, &[]);
        assert_eq!(r.upper_bound, 16);
        assert_eq!(r.certainty, CertaintyLevel::HighConfidence);
        assert_eq!(r.kind, BitDepthKind::FullDepth);
    }

    #[test]
    fn quiet_section_zero_pad_high_confidence_only() {
        let bit = default_bit_analysis(16, None);
        let lsb = default_lsb(LsbVerdict::QuietSectionZeroPadded {
            effective_bits_in_quiet: 12,
            padding_bits: 4,
        });
        let r = compose(16, false, AudioFormat::Wav, &bit, &lsb, None, None, &[]);
        // Don't downgrade upper bound (loud sections may use full bits)
        assert_eq!(r.upper_bound, 16);
        assert_eq!(r.kind, BitDepthKind::QuietZeroPadded { bits: 12 });
    }

    #[test]
    fn lossy_formats_short_circuit_with_caveat() {
        let bit = default_bit_analysis(
            16,
            Some(ValueCoverage {
                unique_count: 4096,
                value_space: 65536,
                coverage_pct: 6.25,
                resolution_bits: 12.0,
            }),
        );
        let lsb = default_lsb(LsbVerdict::ZeroPaddedNBit {
            effective_bits: 12,
            padding_bits: 4,
        });
        // MP3, OGG and M4A files have no PCM depth (0); W4V decodes to 16-bit.
        for (fmt, name, bits) in [
            (AudioFormat::Mp3, "MP3", 0),
            (AudioFormat::Ogg, "OGG", 0),
            (AudioFormat::M4a, "M4A", 0),
            (AudioFormat::W4v, "W4V", 16),
        ] {
            let r = compose(bits, false, fmt, &bit, &lsb, None, None, &[]);
            assert_eq!(r.headline, format!("Lossy {name}: no bit depth to measure"),);
            assert_eq!(r.upper_bound, bits, "lossy must NOT claim reduction");
            assert!(
                r.facts.iter().any(|f| f.kind == FactKind::Lossy),
                "lossy explanation missing for {}",
                fmt
            );
        }
    }

    /// Every analysis the Analysis panel runs, given a lossy file's depth of
    /// 0 and real audio: none panics (debug builds check u16 overflow), and
    /// the verdict is the lossy one.
    #[test]
    fn analyses_accept_a_lossy_file() {
        use crate::dsp::{audiomoth, effective_nyquist, float_grid, lsb_autocorr, pipistrelle};
        let rate = 48_000;
        let samples: Vec<f32> = (0..rate)
            .map(|i| (i as f32 * 0.05).sin() * 0.3 + ((i * 7919) % 101) as f32 * 1e-4)
            .collect();
        let bits = crate::types::FileMetadata::LOSSY_BITS;
        let bit = crate::dsp::bit_analysis::analyze_bits(&samples, bits, false, 1.0);
        let lsb = lsb_autocorr::analyze_lsb_autocorr(&samples, bits, false);
        assert_eq!(lsb.verdict, LsbVerdict::NotApplicable);
        let pip = pipistrelle::detect(&samples, rate, bits, false);
        let am = audiomoth::detect(&samples, rate, bits, false, false);
        let grid = float_grid::detect(&samples, bits, false);
        let _ = effective_nyquist::detect(&samples, rate, bits, false);
        let r = compose(
            bits,
            false,
            AudioFormat::Mp3,
            &bit,
            &lsb,
            Some(&pip),
            Some(&am),
            &[grid],
        );
        assert_eq!(r.headline, "Lossy MP3: no bit depth to measure");
    }

    #[test]
    fn lossless_formats_run_full_analysis() {
        let bit = default_bit_analysis(
            16,
            Some(ValueCoverage {
                unique_count: 4096,
                value_space: 65536,
                coverage_pct: 6.25,
                resolution_bits: 12.0,
            }),
        );
        let lsb = default_lsb(LsbVerdict::ZeroPaddedNBit {
            effective_bits: 12,
            padding_bits: 4,
        });
        // M4A with a depth is ALAC.
        for fmt in [AudioFormat::Wav, AudioFormat::Flac, AudioFormat::M4a] {
            let r = compose(16, false, fmt, &bit, &lsb, None, None, &[]);
            assert_eq!(r.upper_bound, 12, "format={} should claim reduction", fmt);
        }
    }

    #[test]
    fn float_is_passthrough() {
        let bit = default_bit_analysis(32, None);
        let lsb = default_lsb(LsbVerdict::NotApplicable);
        let r = compose(32, true, AudioFormat::Wav, &bit, &lsb, None, None, &[]);
        assert_eq!(r.upper_bound, 32);
        assert!(r.headline.contains("float"));
        assert!(r.facts.is_empty());
    }

    fn grid(verdict: FloatGridVerdict, fine: Option<f64>, coarse: Option<f64>) -> FloatGridResult {
        let step = |s: f64| GridStep { step: s, fit: 1.0 };
        FloatGridResult {
            verdict,
            fine: fine.map(step),
            coarse: coarse.map(step),
            flat_ceiling: None,
            path_bits: None,
            negative_zeros: 0,
            samples_checked: 100_000,
        }
    }

    fn compose_float(channels: &[FloatGridResult]) -> BitDepthCertainty {
        let bit = default_bit_analysis(32, None);
        let lsb = default_lsb(LsbVerdict::NotApplicable);
        compose(32, true, AudioFormat::Wav, &bit, &lsb, None, None, channels)
    }

    #[test]
    fn float_with_two_steps_reports_both_and_the_path_width() {
        let fine = 0.99997 * 2f64.powi(-21);
        let coarse = fine * 10.0;
        let mut channel = grid(FloatGridVerdict::TwoSteps, Some(fine), Some(coarse));
        channel.flat_ceiling = Some(FlatCeiling {
            value: 10.0,
            samples: 1500,
        });
        channel.path_bits = Some(22);
        let r = compose_float(&[channel]);
        assert!(r.headline.contains("two fixed steps"), "{}", r.headline);
        assert_eq!(r.certainty, CertaintyLevel::HighConfidence);
        assert_eq!(r.upper_bound, 32);
        assert_eq!(r.best_estimate, 22);
        let all: Vec<&str> = r.facts.iter().map(|f| f.statement.as_str()).collect();
        assert!(all.iter().any(|s| s.contains("20.0 dB larger")), "{all:?}");
        assert!(
            all.iter().any(|s| s.contains("exactly 2^21 coarse steps")),
            "{all:?}"
        );
        assert!(all.iter().any(|s| s.contains("+20.0 dBFS")), "{all:?}");
    }

    #[test]
    fn float_of_exact_integers_is_certain_and_lowers_the_bound() {
        let r = compose_float(&[grid(
            FloatGridVerdict::IntegerSource { bits: 16 },
            None,
            None,
        )]);
        assert_eq!(r.certainty, CertaintyLevel::Certain);
        assert_eq!(r.upper_bound, 16);
        assert!(r.headline.contains("16-bit"));
    }

    #[test]
    fn float_with_no_step_keeps_the_container_depth_and_a_soft_claim() {
        let r = compose_float(&[grid(FloatGridVerdict::NoFixedStep, None, None)]);
        assert_eq!(r.certainty, CertaintyLevel::Suggestive);
        assert_eq!(r.upper_bound, 32);
        assert!(r.headline.contains("no fixed step"));
    }

    #[test]
    fn one_step_gain_shows_the_step_without_a_bit_width() {
        let r = compose_float(&[grid(FloatGridVerdict::OneStep, Some(1.343_871e-7), None)]);
        assert!(r.headline.contains("one fixed step"));
        assert!(r.headline.contains("2^-22.83"), "{}", r.headline);
        assert_eq!(r.best_estimate, 32);
    }

    #[test]
    fn silent_channel_does_not_count_as_a_difference() {
        let silent = grid(FloatGridVerdict::TooFewSamples, None, None);
        let active = grid(FloatGridVerdict::OneStep, Some(2f64.powi(-21)), None);
        let r = compose_float(&[silent, active]);
        assert!(r
            .facts
            .iter()
            .all(|f| !f.statement.contains("Showing channel")));
    }

    #[test]
    fn differing_channels_name_the_channel_shown() {
        let one = grid(FloatGridVerdict::OneStep, Some(2f64.powi(-21)), None);
        let none = grid(FloatGridVerdict::NoFixedStep, None, None);
        let r = compose_float(&[none, one]);
        assert!(r
            .facts
            .iter()
            .any(|f| f.statement.contains("Showing channel 2 only")));
    }

    #[test]
    fn facts_sorted_strongest_first() {
        let bit = default_bit_analysis(
            16,
            Some(ValueCoverage {
                unique_count: 4083,
                value_space: 65536,
                coverage_pct: 6.23,
                resolution_bits: 11.99,
            }),
        );
        let mut lsb = default_lsb(LsbVerdict::ZeroPaddedNBit {
            effective_bits: 12,
            padding_bits: 4,
        });
        lsb.quiet_lsb_chi2 = 61440.0;
        let r = compose(16, false, AudioFormat::Wav, &bit, &lsb, None, None, &[]);
        // Both ZeroPad and ValueCoverage should be Certain; order preserved.
        let cert_ranks: Vec<u8> = r.facts.iter().map(|f| f.certainty.rank()).collect();
        let sorted: Vec<u8> = {
            let mut s = cert_ranks.clone();
            s.sort();
            s
        };
        assert_eq!(cert_ranks, sorted, "facts not sorted strongest-first");
    }
}
