//! The bit charts of the Data analysis tab: how often each bit of a sample is
//! 1. Three views show the samples below zero in different ways. The panel
//! and "Copy report" both render [`BitCharts`], so its wording lives here.

use crate::data_report::count;
use crate::dsp::bit_analysis::{bit_label, BitAnalysis, BitCaution};

/// How the charts show the samples below zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BitView {
    /// One chart for samples above zero and one for samples below zero.
    #[default]
    Separate,
    /// All samples in one chart.
    Merged,
    /// All samples in one chart, with samples below zero flipped to above
    /// zero: -5 is counted as 5, so an unused top bit is 0 in every sample.
    /// Swapping 0 and 1 in the stored bits instead would also swap the empty
    /// low bits, which would then show as in use.
    Flipped,
}

impl BitView {
    pub const ALL: [BitView; 3] = [BitView::Separate, BitView::Merged, BitView::Flipped];

    pub fn label(self) -> &'static str {
        match self {
            BitView::Separate => "Separate",
            BitView::Merged => "Merged",
            BitView::Flipped => "Flipped",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            BitView::Separate => "Samples above zero and samples below zero in two charts",
            BitView::Merged => "All samples in one chart",
            BitView::Flipped => {
                "All samples in one chart, with samples below zero flipped to above zero \
                 (\u{2212}5 is counted as 5)"
            }
        }
    }

    /// The name a stored choice is kept under.
    pub fn key(self) -> &'static str {
        match self {
            BitView::Separate => "separate",
            BitView::Merged => "merged",
            BitView::Flipped => "flipped",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.key() == key)
    }

    /// The view a file gets. A 32-bit float below zero differs from the same
    /// size above zero only in the sign bit, so there is nothing to flip.
    pub fn for_file(self, is_float: bool) -> Self {
        match self {
            BitView::Flipped if is_float => BitView::Merged,
            view => view,
        }
    }
}

/// The samples one chart counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Samples {
    Above,
    Below,
    All,
    /// All, with samples below zero counted without their minus sign.
    AllFlipped,
}

/// In how many of a chart's samples each bit is 1.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Ones {
    total: usize,
    ones: Vec<usize>,
    /// Bits under the sign bit that no sample is loud enough to need. Always
    /// 0 for float.
    unused_top: usize,
}

/// The samples whose size does not fit in the bits in use, and that size:
/// 16 bits can store -32,768 but not 32,768. The flipped chart counts these
/// samples as 0 in every bit but the sign.
fn lowest_value(a: &BitAnalysis) -> (usize, u64) {
    let bit = a.headroom_bits as usize;
    let n = a.negative_size_counts.get(bit).copied().unwrap_or(0);
    (n, 1 << (a.bits_per_sample as usize - 1 - bit))
}

fn ones(a: &BitAnalysis, samples: Samples) -> Ones {
    let bits = a.bits_per_sample as usize;
    // Bits after the sign bit for which `unused` holds, without a break.
    let top = |unused: &dyn Fn(usize) -> bool| match a.is_float {
        true => 0,
        false => (1..bits).take_while(|&b| unused(b)).count(),
    };
    match samples {
        Samples::Above => Ones {
            total: a.positive_total,
            ones: a.positive_counts.clone(),
            unused_top: top(&|b| a.positive_total > 0 && a.positive_counts[b] == 0),
        },
        Samples::Below => Ones {
            total: a.negative_total,
            ones: a.negative_counts.clone(),
            unused_top: top(&|b| a.negative_total > 0 && a.negative_counts[b] == a.negative_total),
        },
        Samples::All | Samples::AllFlipped => Ones {
            total: a.total_samples,
            ones: (0..bits)
                .map(|b| match (samples, b) {
                    // Not its count, which includes a float's -0.0.
                    (_, 0) => a.negative_total,
                    // Only a sample of `lowest_value` has a 1 here.
                    (Samples::AllFlipped, b) if b <= a.headroom_bits as usize => 0,
                    (Samples::AllFlipped, b) => a.positive_counts[b] + a.negative_size_counts[b],
                    _ => a.bit_stats[b].count,
                })
                .collect(),
            unused_top: a.headroom_bits as usize,
        },
    }
}

/// What a bit's cell shows, for its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitUse {
    /// The chart has no samples, or every sample is exactly zero.
    NoSound,
    Sign,
    /// A top bit that no sample needs: 0 above zero and 1 below zero.
    UnusedTop,
    /// A float's exponent bit that is the same in every sample.
    Exponent,
    InUse,
    /// In use, but in few samples or only at the ends of the recording.
    Odd,
    AlwaysZero,
    AlwaysOne,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BitCell {
    pub label: String,
    /// The share of samples in which the bit is 1.
    pub percent: String,
    pub bit_use: BitUse,
    /// The cell's figures in words, for its tooltip and for a tap.
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BitChart {
    /// Which samples it counts, and how many.
    pub title: String,
    pub cells: Vec<BitCell>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BitCharts {
    /// The view shown, which is not always the one chosen
    /// ([`BitView::for_file`]).
    pub view: BitView,
    pub is_float: bool,
    /// How to read the charts.
    pub help: String,
    pub charts: Vec<BitChart>,
    /// How many samples are exactly zero, and whether the charts count them.
    pub zero: String,
}

/// The charts of `a` in `view`. `None` when its samples have no bits to count
/// ([`FileMetadata::LOSSY_BITS`](crate::types::FileMetadata::LOSSY_BITS)) or
/// there are no samples.
pub fn bit_charts(a: &BitAnalysis, view: BitView) -> Option<BitCharts> {
    if a.bit_stats.is_empty() {
        return None;
    }
    let view = view.for_file(a.is_float);
    let charts: &[Samples] = match view {
        BitView::Separate => &[Samples::Above, Samples::Below],
        BitView::Merged => &[Samples::All],
        BitView::Flipped => &[Samples::AllFlipped],
    };
    Some(BitCharts {
        view,
        is_float: a.is_float,
        help: help(a, view),
        charts: charts.iter().map(|s| chart(a, *s)).collect(),
        zero: match (a.zero_total, view) {
            (0, _) => "Exactly zero: 0 samples".to_string(),
            (n, BitView::Separate) => {
                format!("Exactly zero: {}, in neither chart", samples_text(n))
            }
            (n, _) => format!("Exactly zero: {}, counted in the chart", samples_text(n)),
        },
    })
}

fn chart(a: &BitAnalysis, samples: Samples) -> BitChart {
    let counted = ones(a, samples);
    let n = samples_text(counted.total);
    BitChart {
        title: match samples {
            Samples::Above => format!("Above zero: {n}"),
            Samples::Below => format!("Below zero: {n}"),
            Samples::All => format!("All {n}"),
            Samples::AllFlipped => format!("All {n}, below zero flipped"),
        },
        cells: (0..counted.ones.len())
            .map(|b| cell(a, samples, &counted, b))
            .collect(),
    }
}

fn cell(a: &BitAnalysis, samples: Samples, counted: &Ones, b: usize) -> BitCell {
    let (n, total) = (counted.ones[b], counted.total);
    let odd = a.bit_cautions[b]
        .iter()
        .find_map(|c| match c {
            BitCaution::OnlyInFade => Some("It is 1 only in the first or last second."),
            BitCaution::VeryLowUsage => Some("It is rarely 1."),
            _ => None,
        })
        .filter(|_| b > 0 && n > 0);
    let bit_use = match b {
        _ if total == 0 || a.positive_total + a.negative_total == 0 => BitUse::NoSound,
        0 => BitUse::Sign,
        b if b <= counted.unused_top => BitUse::UnusedTop,
        1..=8 if a.is_float && (n == 0 || n == total) => BitUse::Exponent,
        _ if odd.is_some() => BitUse::Odd,
        _ if n == 0 => BitUse::AlwaysZero,
        _ if n == total => BitUse::AlwaysOne,
        _ => BitUse::InUse,
    };
    let label = bit_label(b, a.bits_per_sample, a.is_float);
    let of = match samples {
        Samples::Above => "samples above zero",
        Samples::Below => "samples below zero",
        Samples::All | Samples::AllFlipped => "samples",
    };
    let one = match samples {
        Samples::Above => "sample above zero",
        Samples::Below => "sample below zero",
        Samples::All | Samples::AllFlipped => "sample",
    };
    let flipped = samples == Samples::AllFlipped;
    let detail = match bit_use {
        BitUse::NoSound if total == 0 => format!("There are no {of}."),
        BitUse::NoSound => "Every sample is exactly zero.".to_string(),
        BitUse::Sign => match samples {
            Samples::Above => "Sign bit: 0 in every sample above zero, by definition.".to_string(),
            Samples::Below => "Sign bit: 1 in every sample below zero, by definition.".to_string(),
            Samples::All | Samples::AllFlipped => format!(
                "Sign bit: 1 in samples below zero, which are {} of {} ({}).{}",
                count(n as u64),
                count(total as u64),
                share_text(n, total),
                if flipped { " It is not flipped." } else { "" },
            ),
        },
        BitUse::UnusedTop => {
            let value = match samples {
                // 0%, as expected of an unused bit.
                Samples::Above | Samples::AllFlipped => "",
                Samples::Below => " Unused top bits are 1 in samples below zero.",
                Samples::All => {
                    " Unused top bits are 0 in samples above zero and 1 in samples below zero."
                }
            };
            format!("Bit {label} is unused: no {one} is loud enough to need it.{value}")
        }
        _ => {
            let (start, bit) = if flipped {
                ("With samples below zero flipped, ", "bit")
            } else {
                ("", "Bit")
            };
            let part = match b {
                _ if !a.is_float => "",
                1..=8 => " (exponent)",
                _ => " (fraction)",
            };
            let mut text = match n {
                0 => format!("0 in all {} {of}", count(total as u64)),
                n if n == total => format!("1 in all {} {of}", count(total as u64)),
                n => format!(
                    "1 in {} of {} {of} ({})",
                    count(n as u64),
                    count(total as u64),
                    share_text(n, total)
                ),
            };
            text = format!("{start}{bit} {label}{part} is {text}.");
            if let Some(odd) = odd {
                text.push(' ');
                text.push_str(odd);
            }
            text
        }
    };
    BitCell {
        label,
        percent: percent_text(n, total),
        bit_use,
        detail,
    }
}

fn help(a: &BitAnalysis, view: BitView) -> String {
    if a.is_float {
        return "Each box is one bit of a 32-bit float sample: the sign (S), the 8 exponent bits \
                (E7 to E0), then the 23 fraction bits (M22 to M0). The figure is the share of \
                samples in which that bit is 1. The exponent holds how large a sample is, so \
                some of its bits are the same in every sample. A fraction bit that is in use is \
                1 in about half of the samples, and one at 0% is empty."
            .to_string();
    }
    let top = match (view, lowest_value(a)) {
        (BitView::Separate | BitView::Merged, _) => {
            "Unused top bits are 0 in samples above zero and 1 in samples below zero (two's \
             complement)."
                .to_string()
        }
        (BitView::Flipped, (n, size)) => {
            let mut text = "Samples below zero are flipped to above zero: \u{2212}5 is counted \
                            as 5. An unused top bit is then at 0%. The sign bit is not flipped."
                .to_string();
            if n > 0 {
                let size = count(size);
                let are = if n == 1 { "is" } else { "are" };
                text.push_str(&format!(
                    " The {} at \u{2212}{size} {are} counted as 0 in every bit but the sign, \
                     because {size} needs one more bit than \u{2212}{size}.",
                    samples_text(n)
                ));
            }
            text
        }
    };
    format!(
        "Each box is one bit of a sample: the sign (S), then the highest bit down to bit 0, the \
         lowest. The figure is the share of samples in which that bit is 1. A low bit that is \
         in use is 1 in about half of the samples, and one at 0% is empty. {top}"
    )
}

/// The charts as lines of plain text, for "Copy report".
pub fn to_lines(c: &BitCharts) -> Vec<String> {
    let mut lines = Vec::new();
    for chart in &c.charts {
        lines.push(chart.title.clone());
        let cells: Vec<String> = chart
            .cells
            .iter()
            .map(|cell| format!("{} {}", cell.label, cell.percent))
            .collect();
        lines.push(format!("    {}", cells.join(", ")));
    }
    lines.push(c.zero.clone());
    lines
}

/// "1 sample", "1,234 samples".
pub(crate) fn samples_text(n: usize) -> String {
    let unit = if n == 1 { "sample" } else { "samples" };
    format!("{} {unit}", count(n as u64))
}

/// A share with one decimal, and "under 0.1%" or "over 99.9%" for one that
/// would round to none or all.
pub(crate) fn share_text(n: usize, total: usize) -> String {
    match n as f64 / total.max(1) as f64 * 100.0 {
        p if n == 0 || n == total => format!("{p:.0}%"),
        p if p < 0.1 => "under 0.1%".to_string(),
        p if p > 99.9 => "over 99.9%".to_string(),
        p => format!("{p:.1}%"),
    }
}

/// A share in whole percent for a cell. "0%" and "100%" mean none and all.
fn percent_text(n: usize, total: usize) -> String {
    if total == 0 {
        return "\u{2013}".to_string();
    }
    match n as f64 / total as f64 * 100.0 {
        p if n == 0 || n == total => format!("{p:.0}%"),
        p if p < 1.0 => "<1%".to_string(),
        p if p > 99.0 => ">99%".to_string(),
        p => format!("{p:.0}%"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::bit_analysis::analyze_bits;

    fn int16(values: &[i32]) -> BitAnalysis {
        let samples: Vec<f32> = values.iter().map(|&v| v as f32 / 32768.0).collect();
        analyze_bits(&samples, 16, false, 1.0)
    }

    /// Whole numbers from -`size` to `size`, spread out.
    fn spread(n: usize, size: i32) -> Vec<i32> {
        let mut x = 1u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x % (2 * size as u32 + 1)) as i32 - size
            })
            .collect()
    }

    fn cell_at<'a>(chart: &'a BitChart, label: &str) -> &'a BitCell {
        chart.cells.iter().find(|c| c.label == label).unwrap()
    }

    #[test]
    fn counts_match_the_bits_of_each_sample() {
        let values = spread(5_000, 900);
        let a = int16(&values);
        let brute = |keep: &dyn Fn(i32) -> bool, flip: bool| -> Vec<usize> {
            (0..16)
                .map(|b| {
                    values
                        .iter()
                        .filter(|v| keep(**v))
                        .map(|v| if flip && b > 0 { v.abs() } else { *v })
                        .filter(|v| (v >> (15 - b)) & 1 == 1)
                        .count()
                })
                .collect()
        };
        let above = ones(&a, Samples::Above);
        assert_eq!(above.ones, brute(&|v| v > 0, false));
        let below = ones(&a, Samples::Below);
        assert_eq!(below.ones, brute(&|v| v < 0, false));
        let all = ones(&a, Samples::All);
        assert_eq!(all.ones, brute(&|_| true, false));
        let flipped = ones(&a, Samples::AllFlipped);
        assert_eq!(flipped.ones, brute(&|_| true, true));
        assert_eq!(above.total + below.total + a.zero_total, all.total);
        assert!(a.zero_total > 0);
        // 900 needs bits 9 to 0, so bits 14 to 10 are unused.
        for c in [&above, &below, &all, &flipped] {
            assert_eq!(c.unused_top, 5);
        }
    }

    #[test]
    fn unused_top_bits_are_neutral_in_every_view() {
        let a = int16(&spread(5_000, 900));
        for view in BitView::ALL {
            let c = bit_charts(&a, view).unwrap();
            assert!(!c.help.contains("definition"), "{}", c.help);
            for chart in &c.charts {
                assert_eq!(chart.cells[0].bit_use, BitUse::Sign);
                for label in ["14", "13", "12", "11", "10"] {
                    let cell = cell_at(chart, label);
                    assert_eq!(cell.bit_use, BitUse::UnusedTop, "{view:?} {label}");
                    assert!(cell.detail.contains(" is unused: "), "{}", cell.detail);
                }
                // Only the sign bit has its value by definition.
                for cell in &chart.cells[1..] {
                    assert!(!cell.detail.contains("definition"), "{}", cell.detail);
                }
                assert_eq!(cell_at(chart, "9").bit_use, BitUse::InUse);
                assert_eq!(cell_at(chart, "0").bit_use, BitUse::InUse);
            }
        }
        let at = |view, chart: usize, label| {
            cell_at(&bit_charts(&a, view).unwrap().charts[chart], label)
                .percent
                .clone()
        };
        assert_eq!(at(BitView::Separate, 0, "14"), "0%");
        assert_eq!(at(BitView::Separate, 1, "14"), "100%");
        // In one chart an unused top bit is 1 as often as the sign bit.
        assert_eq!(at(BitView::Merged, 0, "14"), at(BitView::Merged, 0, "S"));
        assert_eq!(at(BitView::Flipped, 0, "14"), "0%");
        assert_ne!(at(BitView::Flipped, 0, "S"), "0%");
    }

    #[test]
    fn a_side_quieter_than_the_other_has_its_own_unused_bits() {
        // Up to 20,000 above zero, down to -100 below it.
        let values: Vec<i32> = spread(4_000, 20_000)
            .into_iter()
            .map(|v| if v < 0 { v / 200 } else { v })
            .collect();
        let c = bit_charts(&int16(&values), BitView::Separate).unwrap();
        assert_eq!(cell_at(&c.charts[0], "14").bit_use, BitUse::InUse);
        let below = cell_at(&c.charts[1], "14");
        assert_eq!(
            (below.bit_use, below.percent.as_str()),
            (BitUse::UnusedTop, "100%")
        );
    }

    #[test]
    fn empty_low_bits_stay_empty_when_flipped() {
        // 12-bit samples in a 16-bit file: the lowest 4 bits are always 0.
        let values: Vec<i32> = spread(5_000, 1_500).into_iter().map(|v| v * 16).collect();
        let c = bit_charts(&int16(&values), BitView::Flipped).unwrap();
        for label in ["3", "2", "1", "0"] {
            let cell = cell_at(&c.charts[0], label);
            assert_eq!(cell.percent, "0%");
            assert_eq!(cell.bit_use, BitUse::AlwaysZero);
        }
        assert_eq!(cell_at(&c.charts[0], "4").bit_use, BitUse::InUse);
    }

    #[test]
    fn nearly_empty_low_bits_keep_their_share_when_flipped() {
        // As in XC805944, from an AudioMoth: the lowest 3 bits are 1 in very
        // few samples.
        let values: Vec<i32> = spread(20_000, 2_000)
            .into_iter()
            .enumerate()
            .map(|(i, v)| if i % 250 == 0 { v * 8 + 5 } else { v * 8 })
            .collect();
        let a = int16(&values);
        for view in [BitView::Merged, BitView::Flipped] {
            let c = bit_charts(&a, view).unwrap();
            for label in ["2", "1", "0"] {
                assert!(
                    matches!(cell_at(&c.charts[0], label).percent.as_str(), "0%" | "<1%"),
                    "{view:?} {label}"
                );
            }
        }
        // The lowest bit is the same in a number and its negative.
        assert_eq!(ones(&a, Samples::AllFlipped).ones[15], 80);
        assert_eq!(ones(&a, Samples::All).ones[15], 80);
    }

    #[test]
    fn the_lowest_value_is_zeros_when_flipped() {
        // 16 bits can store -32,768 but not 32,768.
        let a = int16(&[-32_768, -32_768, 32_767, 3]);
        let flipped = ones(&a, Samples::AllFlipped);
        assert_eq!(flipped.ones[0], 2);
        assert_eq!(flipped.ones[1..14], [1; 13]);
        assert_eq!(flipped.ones[14..], [2, 2]);
        let help = |a: &BitAnalysis, view| bit_charts(a, view).unwrap().help;
        assert!(help(&a, BitView::Flipped).ends_with(
            " The 2 samples at \u{2212}32,768 are counted as 0 in every bit but the sign, \
             because 32,768 needs one more bit than \u{2212}32,768."
        ));
        assert!(!help(&a, BitView::Merged).contains("32,768"));

        // The same for the lowest value of the bits in use: 9 bits and the
        // sign store -512 but not 512. The other views call bit 9 unused too.
        let a = int16(&[-512, 511, -511, 1, -1, 0]);
        for view in BitView::ALL {
            for chart in bit_charts(&a, view).unwrap().charts {
                assert_eq!(cell_at(&chart, "9").bit_use, BitUse::UnusedTop);
                assert_eq!(cell_at(&chart, "8").bit_use, BitUse::InUse);
            }
        }
        assert_eq!(ones(&a, Samples::AllFlipped).ones[6], 0);
        assert!(help(&a, BitView::Flipped).contains(" The 1 sample at \u{2212}512 is counted "));
        assert!(!help(&int16(&[-511, 511]), BitView::Flipped).contains(" is counted as 0"));
    }

    #[test]
    fn exact_zeros_are_always_reported() {
        let zero = |values: &[i32], view| bit_charts(&int16(values), view).unwrap().zero;
        assert_eq!(
            zero(&[0, 0, 5, -5], BitView::Separate),
            "Exactly zero: 2 samples, in neither chart"
        );
        assert_eq!(
            zero(&[0, 5, -5], BitView::Merged),
            "Exactly zero: 1 sample, counted in the chart"
        );
        for view in BitView::ALL {
            assert_eq!(zero(&[5, -5], view), "Exactly zero: 0 samples");
        }
    }

    #[test]
    fn float_has_no_flipped_view_and_no_red_exponent() {
        let mut samples: Vec<f32> = spread(5_000, 900)
            .iter()
            .map(|&v| v as f32 * 1e-5 / 3.0)
            .collect();
        // -0.0 is exactly zero, also for the sign bit's figure.
        samples.extend([-0.0f32; 50]);
        let a = analyze_bits(&samples, 32, true, 1.0);
        let flipped = bit_charts(&a, BitView::Flipped).unwrap();
        assert_eq!(flipped, bit_charts(&a, BitView::Merged).unwrap());
        assert_eq!(flipped.view, BitView::Merged);
        assert_eq!(ones(&a, Samples::All).ones[0], a.negative_total);
        let separate = bit_charts(&a, BitView::Separate).unwrap();
        for chart in &separate.charts {
            for cell in &chart.cells[1..=8] {
                assert!(
                    matches!(cell.bit_use, BitUse::Exponent | BitUse::InUse),
                    "{cell:?}"
                );
                assert!(!cell.detail.contains("two's complement"));
            }
            // E7 is 1 only from 2.0 up; E6 is 1 in every sample here.
            assert_eq!(chart.cells[1].percent, "0%");
        }
        assert!(!separate.help.contains("two's complement"));
        assert!(a.bit_cautions[1..=8].iter().all(Vec::is_empty));
    }

    #[test]
    fn silence_and_one_sided_files_have_no_problem_cells() {
        for view in BitView::ALL {
            let c = bit_charts(&int16(&[0; 2_000]), view).unwrap();
            for cell in c.charts.iter().flat_map(|c| &c.cells) {
                assert_eq!(cell.bit_use, BitUse::NoSound);
            }
        }
        let c = bit_charts(&int16(&[1, 2, 3]), BitView::Separate).unwrap();
        assert_eq!(c.charts[1].title, "Below zero: 0 samples");
        assert_eq!(c.charts[1].cells[3].percent, "\u{2013}");
        assert_eq!(
            c.charts[1].cells[3].detail,
            "There are no samples below zero."
        );
    }

    #[test]
    fn shares_never_round_to_none_or_all() {
        assert_eq!(percent_text(0, 1_000), "0%");
        assert_eq!(percent_text(1, 1_000), "<1%");
        assert_eq!(percent_text(996, 1_000), ">99%");
        assert_eq!(percent_text(1_000, 1_000), "100%");
        assert_eq!(share_text(0, 1_000), "0%");
        assert_eq!(share_text(1, 10_000), "under 0.1%");
        assert_eq!(share_text(9_999, 10_000), "over 99.9%");
        assert_eq!(share_text(5, 10), "50.0%");
    }

    #[test]
    fn cell_details_and_text_lines() {
        let a = int16(&[0, 3, 1, -2]);
        let c = bit_charts(&a, BitView::Separate).unwrap();
        assert_eq!(
            cell_at(&c.charts[0], "1").detail,
            "Bit 1 is 1 in 1 of 2 samples above zero (50.0%)."
        );
        assert_eq!(
            cell_at(&c.charts[0], "0").detail,
            "Bit 0 is 1 in all 2 samples above zero."
        );
        assert_eq!(
            to_lines(&c)[0..2],
            [
                "Above zero: 2 samples".to_string(),
                "    S 0%, 14 0%, 13 0%, 12 0%, 11 0%, 10 0%, 9 0%, 8 0%, 7 0%, 6 0%, 5 0%, \
                 4 0%, 3 0%, 2 0%, 1 50%, 0 100%"
                    .to_string()
            ]
        );
        let c = bit_charts(&a, BitView::Flipped).unwrap();
        assert_eq!(c.charts[0].title, "All 4 samples, below zero flipped");
        // 3 and 1 have a 1 in bit 0, and 3 and 2 in bit 1.
        assert_eq!(
            cell_at(&c.charts[0], "0").detail,
            "With samples below zero flipped, bit 0 is 1 in 2 of 4 samples (50.0%)."
        );
        assert_eq!(
            cell_at(&c.charts[0], "1").detail,
            "With samples below zero flipped, bit 1 is 1 in 2 of 4 samples (50.0%)."
        );
        assert_eq!(
            cell_at(&c.charts[0], "S").detail,
            "Sign bit: 1 in samples below zero, which are 1 of 4 (25.0%). It is not flipped."
        );
    }

    #[test]
    fn stored_names_come_back() {
        for v in BitView::ALL {
            assert_eq!(BitView::from_key(v.key()), Some(v));
        }
        assert_eq!(BitView::from_key("both"), None);
    }
}
