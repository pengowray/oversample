/// Per-bit statistics for a single bit position.
#[derive(Clone, Debug, PartialEq)]
pub struct BitStat {
    pub count: usize,
    pub first_index: Option<usize>,
    pub last_index: Option<usize>,
}

/// Caution flags for a single bit.
#[derive(Clone, Debug, PartialEq)]
pub enum BitCaution {
    /// Bit is only set during the first or last second (fade artifact)
    OnlyInFade,
    /// Bit is always 1 in every sample
    Always1,
    /// Very low usage count for a bit that should be populated
    VeryLowUsage,
    /// Sign bit usage is far from 50% among non-silent samples
    SignBitSkewed,
}

/// Value space coverage analysis for integer audio (16-bit and 24-bit).
#[derive(Clone, Debug, PartialEq)]
pub struct ValueCoverage {
    /// Number of distinct sample values observed
    pub unique_count: u32,
    /// Total possible values for this bit depth (2^bits_per_sample)
    pub value_space: u32,
    /// Percentage of value space used (0..100)
    pub coverage_pct: f64,
    /// log2(unique_count) — equivalent bit depth based on distinct values
    pub resolution_bits: f64,
}

/// Full bit-depth analysis result.
#[derive(Clone, Debug, PartialEq)]
pub struct BitAnalysis {
    pub bits_per_sample: u16,
    pub is_float: bool,
    pub total_samples: usize,
    pub duration_secs: f64,
    pub bit_stats: Vec<BitStat>,
    pub bit_cautions: Vec<Vec<BitCaution>>,
    pub effective_bits: u16,
    /// Fractional effective bit depth estimated via Shannon entropy sum
    pub effective_bits_f64: f64,
    pub summary: String,
    pub warnings: Vec<String>,
    /// Per-bit counts for samples above zero only. Samples at exactly zero
    /// are in neither count, also a float -0.0, whose sign bit is 1.
    pub positive_counts: Vec<usize>,
    /// Per-bit counts for samples below zero only.
    pub negative_counts: Vec<usize>,
    /// Per-bit counts of the same samples without their minus sign: -5 is
    /// counted as 5. The size of the lowest value a sample can have needs one
    /// more bit than the others, which is counted at the sign bit's index.
    /// Only for integer files: a float already stores its sign separately.
    pub negative_size_counts: Vec<usize>,
    pub positive_total: usize,
    pub negative_total: usize,
    /// Samples that are exactly zero. For a lossy file this and the two
    /// totals above count the decoded samples.
    pub zero_total: usize,
    /// Adjacent non-overlapping bit pair analysis: pair_counts[p] = [count_00, count_01, count_10, count_11]
    pub pair_counts: Vec<[usize; 4]>,
    /// For integer files: number of MSBs (below sign bit) that are always 0 in positive
    /// samples and always 1 in negative samples (sign-extension headroom). 0 for floats.
    pub headroom_bits: u16,
    /// Estimated noise floor in dBFS: minimum RMS of 512-sample windows above -80 dBFS.
    /// -120.0 if no active windows found.
    pub noise_floor_db: f64,
    /// Value space coverage (only for 16-bit and 24-bit integer files)
    pub value_coverage: Option<ValueCoverage>,
}

/// Bit label for display in the grid. Empty for a `bit_index` outside the
/// sample, which is any index for a lossy file (`bits_per_sample` 0).
pub fn bit_label(bit_index: usize, bits_per_sample: u16, is_float: bool) -> String {
    let Some(bit_pos) = (bits_per_sample as usize).checked_sub(bit_index + 1) else {
        return String::new();
    };
    if is_float && bits_per_sample == 32 {
        match bit_pos {
            31 => "S".into(),
            23..=30 => format!("E{}", bit_pos - 23),
            _ => format!("M{}", bit_pos),
        }
    } else if bit_pos == bits_per_sample as usize - 1 {
        "S".into()
    } else {
        format!("{}", bit_pos)
    }
}

/// Analyze bit usage across all samples.
pub fn analyze_bits(
    samples: &[f32],
    bits_per_sample: u16,
    is_float: bool,
    duration_secs: f64,
) -> BitAnalysis {
    let mut tally = BitTally::new(bits_per_sample, is_float, true);
    tally.push(samples);
    tally.analysis(duration_secs)
}

/// Which sample values occur: one bit for each, in pages that are made when a
/// value in them occurs. A quiet 24-bit recording needs few of its 512 pages.
#[derive(Clone, Debug, Default)]
struct ValuesSeen {
    pages: Vec<Option<Box<[u8; Self::PAGE]>>>,
}

impl ValuesSeen {
    /// Bytes in a page.
    const PAGE: usize = 4096;

    fn new(bits_per_sample: u16) -> Self {
        let bytes = 1usize << (bits_per_sample - 3);
        Self {
            pages: vec![None; bytes.div_ceil(Self::PAGE)],
        }
    }

    fn mark(&mut self, value: usize) {
        let byte = value >> 3;
        let page = self.pages[byte / Self::PAGE].get_or_insert_with(|| Box::new([0u8; Self::PAGE]));
        page[byte % Self::PAGE] |= 1 << (value & 7);
    }

    fn add(&mut self, other: &Self) {
        for (mine, theirs) in self.pages.iter_mut().zip(&other.pages) {
            match (mine, theirs) {
                (Some(a), Some(b)) => a.iter_mut().zip(b.iter()).for_each(|(a, b)| *a |= b),
                (none, Some(b)) => *none = Some(b.clone()),
                (_, None) => {}
            }
        }
    }

    fn count(&self) -> u32 {
        (self.pages.iter().flatten())
            .flat_map(|p| p.iter())
            .map(|b| b.count_ones())
            .sum()
    }

    fn bytes(&self) -> usize {
        self.pages.iter().flatten().count() * Self::PAGE + self.pages.len() * 8
    }
}

/// The counts behind a [`BitAnalysis`]. Samples can be given a run at a time,
/// and the counts of parts of a sound that follow each other can be added up.
#[derive(Clone, Debug)]
pub struct BitTally {
    bits_per_sample: u16,
    is_float: bool,
    total: usize,
    counts: Vec<usize>,
    first: Vec<Option<usize>>,
    last: Vec<Option<usize>>,
    pos_counts: Vec<usize>,
    neg_counts: Vec<usize>,
    /// See [`BitAnalysis::negative_size_counts`].
    neg_size_counts: Vec<usize>,
    pos_total: usize,
    neg_total: usize,
    zero_total: usize,
    pair_counts: Vec<[usize; 4]>,
    /// For 16-bit and 24-bit integer files.
    seen: Option<ValuesSeen>,
    /// Lowest RMS of a 512-sample window over -80 dBFS.
    min_rms: Option<f64>,
}

impl BitTally {
    /// `with_coverage`: also find which sample values occur. For a loud
    /// 24-bit recording that takes 2 MB.
    pub fn new(bits_per_sample: u16, is_float: bool, with_coverage: bool) -> Self {
        let n_bits = bits_per_sample as usize;
        let covered = with_coverage && !is_float && matches!(bits_per_sample, 16 | 24);
        Self {
            bits_per_sample,
            is_float,
            total: 0,
            counts: vec![0; n_bits],
            first: vec![None; n_bits],
            last: vec![None; n_bits],
            pos_counts: vec![0; n_bits],
            neg_counts: vec![0; n_bits],
            neg_size_counts: vec![0; if is_float { 0 } else { n_bits }],
            pos_total: 0,
            neg_total: 0,
            zero_total: 0,
            pair_counts: vec![[0; 4]; n_bits / 2],
            seen: covered.then(|| ValuesSeen::new(bits_per_sample)),
            min_rms: None,
        }
    }

    /// Counts the next samples. For the noise floor, all runs but the last
    /// must have a multiple of 512 samples.
    pub fn push(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        if self.bits_per_sample == 0 {
            // A lossy file (FileMetadata::LOSSY_BITS) has no stored bits to
            // count.
            self.pos_total += samples.iter().filter(|s| **s > 0.0).count();
            self.neg_total += samples.iter().filter(|s| **s < 0.0).count();
            self.zero_total += samples.iter().filter(|s| **s == 0.0).count();
        } else {
            self.add_noise_floor(samples);
            if self.is_float && self.bits_per_sample == 32 {
                self.count_float_bits(samples);
            } else {
                self.count_int_bits(samples);
            }
        }
        self.total += samples.len();
    }

    /// Adds the counts of `next`, whose samples come after these.
    pub fn add(&mut self, next: &Self) {
        let sum = |a: &mut [usize], b: &[usize]| a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
        sum(&mut self.counts, &next.counts);
        sum(&mut self.pos_counts, &next.pos_counts);
        sum(&mut self.neg_counts, &next.neg_counts);
        sum(&mut self.neg_size_counts, &next.neg_size_counts);
        for (a, b) in self.pair_counts.iter_mut().zip(&next.pair_counts) {
            sum(a, b);
        }
        for (a, b) in self.first.iter_mut().zip(&next.first) {
            *a = a.or(b.map(|i| i + self.total));
        }
        for (a, b) in self.last.iter_mut().zip(&next.last) {
            *a = b.map(|i| i + self.total).or(*a);
        }
        self.pos_total += next.pos_total;
        self.neg_total += next.neg_total;
        self.zero_total += next.zero_total;
        self.seen = match (self.seen.take(), &next.seen) {
            (Some(mut a), Some(b)) => {
                a.add(b);
                Some(a)
            }
            _ => None,
        };
        self.min_rms = match (self.min_rms, next.min_rms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.total += next.total;
    }

    /// Memory it takes, in bytes.
    pub fn bytes(&self) -> usize {
        let lists = self.counts.len() * 96 + 256;
        lists + self.seen.as_ref().map_or(0, ValuesSeen::bytes)
    }

    /// Lowest RMS of 512-sample non-overlapping windows above -80 dBFS.
    fn add_noise_floor(&mut self, samples: &[f32]) {
        const WINDOW: usize = 512;
        const GAP_THRESHOLD: f64 = 1e-4; // -80 dBFS
                                         // Fewer samples than a window only when there are no others.
        let len = if self.total == 0 {
            WINDOW.min(samples.len())
        } else {
            WINDOW
        };
        for window in samples.chunks_exact(len) {
            let sum_sq: f64 = window.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
            let rms = (sum_sq / window.len() as f64).sqrt();
            if rms > GAP_THRESHOLD {
                self.min_rms = Some(self.min_rms.map_or(rms, |m| m.min(rms)));
            }
        }
    }

    /// What the counts say. `duration_secs` is the length of the samples.
    pub fn analysis(&self, duration_secs: f64) -> BitAnalysis {
        let Self {
            bits_per_sample,
            is_float,
            total,
            pos_total,
            neg_total,
            zero_total,
            ..
        } = *self;
        let n_bits = bits_per_sample as usize;
        let empty = |summary: &str, warnings: Vec<String>| BitAnalysis {
            bits_per_sample,
            is_float,
            total_samples: total,
            duration_secs,
            bit_stats: Vec::new(),
            bit_cautions: Vec::new(),
            effective_bits: 0,
            effective_bits_f64: 0.0,
            summary: summary.into(),
            warnings,
            positive_counts: Vec::new(),
            negative_counts: Vec::new(),
            negative_size_counts: Vec::new(),
            positive_total: pos_total,
            negative_total: neg_total,
            zero_total,
            pair_counts: Vec::new(),
            headroom_bits: 0,
            noise_floor_db: -120.0,
            value_coverage: None,
        };
        if total == 0 {
            return empty("No samples", vec!["File contains no audio samples".into()]);
        }
        if bits_per_sample == 0 {
            return empty("No PCM bit depth (lossy codec)", Vec::new());
        }

        let bit_stats: Vec<BitStat> = (0..n_bits)
            .map(|i| BitStat {
                count: self.counts[i],
                first_index: self.first[i],
                last_index: self.last[i],
            })
            .collect();

        let effective_bits = detect_effective_bits(&bit_stats, bits_per_sample, is_float);
        let effective_bits_f64 =
            estimate_fractional_bits(&bit_stats, bits_per_sample, is_float, total);
        let headroom_bits = detect_headroom(
            &self.pos_counts,
            &self.neg_counts,
            pos_total,
            neg_total,
            bits_per_sample,
            is_float,
        );

        let bit_cautions = compute_cautions(
            &bit_stats,
            bits_per_sample,
            is_float,
            total,
            duration_secs,
            pos_total,
            neg_total,
            headroom_bits,
        );

        let mut warnings = Vec::new();
        if total < 1000 {
            warnings.push("Fewer than 1,000 samples, so these results may be unreliable.".into());
        }

        let value_coverage = self.seen.as_ref().map(|seen| {
            let unique_count = seen.count();
            let value_space = 1u32 << bits_per_sample;
            ValueCoverage {
                unique_count,
                value_space,
                coverage_pct: unique_count as f64 / value_space as f64 * 100.0,
                resolution_bits: if unique_count > 1 {
                    (unique_count as f64).log2()
                } else {
                    0.0
                },
            }
        });

        BitAnalysis {
            bits_per_sample,
            is_float,
            total_samples: total,
            duration_secs,
            bit_stats,
            bit_cautions,
            effective_bits,
            effective_bits_f64,
            summary: make_summary(bits_per_sample, is_float, effective_bits, total),
            warnings,
            positive_counts: self.pos_counts.clone(),
            negative_counts: self.neg_counts.clone(),
            negative_size_counts: self.neg_size_counts.clone(),
            positive_total: pos_total,
            negative_total: neg_total,
            zero_total,
            pair_counts: self.pair_counts.clone(),
            headroom_bits,
            noise_floor_db: self.min_rms.map_or(-120.0, |rms| 20.0 * rms.log10()),
            value_coverage,
        }
    }

    fn count_int_bits(&mut self, samples: &[f32]) {
        let n_bits = self.bits_per_sample as usize;
        let max_val = (1u32 << (n_bits - 1)) as f64;
        for (idx, &s) in (self.total..).zip(samples) {
            // +1.0 has no value in an integer file. A mix of channels can
            // reach it.
            let int_val = (s as f64 * max_val).round().clamp(-max_val, max_val - 1.0) as i32;
            let bits = int_val as u32;
            if let Some(seen) = &mut self.seen {
                seen.mark((int_val + max_val as i32) as usize);
            }
            let is_negative = bits & (1 << (n_bits - 1)) != 0;
            if int_val == 0 {
                self.zero_total += 1;
            } else if is_negative {
                self.neg_total += 1;
            } else {
                self.pos_total += 1;
            }
            if is_negative {
                let size = int_val.unsigned_abs();
                for (b, count) in self.neg_size_counts.iter_mut().enumerate() {
                    *count += (size >> (n_bits - 1 - b)) as usize & 1;
                }
            }
            self.count_bits(idx, bits, n_bits, (!is_negative, is_negative));
        }
    }

    fn count_float_bits(&mut self, samples: &[f32]) {
        for (idx, &s) in (self.total..).zip(samples) {
            let bits = s.to_bits();
            let is_negative = bits & (1 << 31) != 0;
            // Both +0.0 and -0.0. Of -0.0 only the sign bit is 1.
            let is_zero = s == 0.0;
            if is_zero {
                self.zero_total += 1;
            } else if is_negative {
                self.neg_total += 1;
            } else {
                self.pos_total += 1;
            }
            let sides = (!is_zero && !is_negative, !is_zero && is_negative);
            self.count_bits(idx, bits, 32, sides);
        }
    }

    /// Counts the bits of one sample. `sides`: it counts as above zero, as
    /// below zero.
    fn count_bits(&mut self, idx: usize, bits: u32, n_bits: usize, sides: (bool, bool)) {
        for b in 0..n_bits {
            if bits & (1 << (n_bits - 1 - b)) == 0 {
                continue;
            }
            self.counts[b] += 1;
            self.pos_counts[b] += sides.0 as usize;
            self.neg_counts[b] += sides.1 as usize;
            if self.first[b].is_none() {
                self.first[b] = Some(idx);
            }
            self.last[b] = Some(idx);
        }
        for (p, pair) in self.pair_counts.iter_mut().enumerate() {
            // 00, 01, 10, 11
            pair[(bits >> (n_bits - 2 - 2 * p) & 3) as usize] += 1;
        }
    }
}

fn entropy_bit(p: f64) -> f64 {
    if p <= 0.0 || p >= 1.0 {
        0.0
    } else {
        -(p * p.log2() + (1.0 - p) * (1.0 - p).log2())
    }
}

/// Estimate effective bit depth as a fractional value using Shannon entropy.
/// Each bit's contribution = entropy of its usage probability.
/// For float: uses sign bit + mantissa bits (skipping exponent bits).
/// For integer: sums entropy across all N bits.
fn estimate_fractional_bits(
    stats: &[BitStat],
    bits_per_sample: u16,
    is_float: bool,
    total: usize,
) -> f64 {
    if total == 0 {
        return 0.0;
    }
    let total_f = total as f64;
    let result = if is_float && bits_per_sample == 32 {
        // Sign bit (index 0) + mantissa bits (indices 9..32)
        // Exponent bits (1..9) skipped — their usage patterns reflect value range, not precision
        let sign_h = entropy_bit(stats[0].count as f64 / total_f);
        let mantissa_h: f64 = (9..32)
            .map(|i| entropy_bit(stats[i].count as f64 / total_f))
            .sum();
        sign_h + mantissa_h
    } else {
        stats[..bits_per_sample as usize]
            .iter()
            .map(|s| entropy_bit(s.count as f64 / total_f))
            .sum()
    };
    result.min(bits_per_sample as f64)
}

fn detect_effective_bits(stats: &[BitStat], bits_per_sample: u16, is_float: bool) -> u16 {
    if is_float {
        // For float, count how many trailing mantissa bits are unused
        // Mantissa bits are at indices 9..32 (bit_index 9 = M22, bit_index 31 = M0)
        let mantissa_start = 9; // first mantissa bit index
        let mut unused_trailing = 0u16;
        for b in (mantissa_start..32).rev() {
            if stats[b].count == 0 {
                unused_trailing += 1;
            } else {
                break;
            }
        }
        let mantissa_bits_used = 23 - unused_trailing;
        // Approximate equivalent integer bits: 1 (sign) + mantissa_bits_used
        // This is a rough heuristic
        (1 + mantissa_bits_used).min(bits_per_sample)
    } else {
        // For integer, count unused LSBs
        let n = bits_per_sample as usize;
        let mut unused_lsb = 0u16;
        for b in (0..n).rev() {
            // b goes from 0 (MSB) to n-1 (LSB); we scan from LSB upward
            if stats[b].count == 0 {
                unused_lsb += 1;
            } else {
                break;
            }
        }
        bits_per_sample - unused_lsb
    }
}

fn detect_headroom(
    pos_counts: &[usize],
    neg_counts: &[usize],
    pos_total: usize,
    neg_total: usize,
    bits_per_sample: u16,
    is_float: bool,
) -> u16 {
    if is_float || (pos_total == 0 && neg_total == 0) {
        return 0;
    }
    let n = bits_per_sample as usize;
    let mut headroom = 0u16;
    for idx in 1..n {
        // bit is headroom if always 0 in positive and always 1 in negative
        let pos_ok = pos_total == 0 || pos_counts[idx] == 0;
        let neg_ok = neg_total == 0 || neg_counts[idx] == neg_total;
        if pos_ok && neg_ok {
            headroom += 1;
        } else {
            break;
        }
    }
    headroom
}

fn compute_cautions(
    stats: &[BitStat],
    bits_per_sample: u16,
    is_float: bool,
    total: usize,
    duration_secs: f64,
    pos_total: usize,
    neg_total: usize,
    headroom_bits: u16,
) -> Vec<Vec<BitCaution>> {
    let n = bits_per_sample as usize;
    let sample_rate_approx = if duration_secs > 0.0 {
        total as f64 / duration_secs
    } else {
        0.0
    };
    let one_sec_samples = sample_rate_approx as usize;
    let track_fades = duration_secs >= 3.0 && one_sec_samples > 0;

    // Sign bit skew: among non-silent samples, is the negative fraction far from 50%?
    let non_silent = pos_total + neg_total;
    let sign_bit_skewed = non_silent >= 5_000 && {
        let neg_frac = neg_total as f64 / non_silent as f64;
        (neg_frac - 0.5).abs() > 0.15
    };

    (0..n)
        .map(|b| {
            let stat = &stats[b];
            let mut cautions = Vec::new();

            if stat.count == 0 {
                return cautions;
            }
            // Some of a float's exponent bits are the same in every sample of
            // an ordinary recording, and unused top bits only repeat the sign.
            let follows_level = is_float && (1..=8).contains(&b);
            if follows_level || (1..=headroom_bits as usize).contains(&b) {
                return cautions;
            }

            // Sign bit skew (only applies to bit index 0)
            if b == 0 && sign_bit_skewed {
                cautions.push(BitCaution::SignBitSkewed);
            }

            // Always 1
            if stat.count == total {
                cautions.push(BitCaution::Always1);
            }

            // Only used in fade (first/last second)
            if track_fades {
                if let (Some(fi), Some(li)) = (stat.first_index, stat.last_index) {
                    let in_first_sec = fi < one_sec_samples;
                    let in_last_sec = li >= total.saturating_sub(one_sec_samples);
                    let only_edges = in_first_sec
                        && in_last_sec
                        && li.saturating_sub(fi) < 2 * one_sec_samples
                        && stat.count < one_sec_samples * 2;
                    if only_edges && stat.count < total / 2 {
                        cautions.push(BitCaution::OnlyInFade);
                    }
                }
            }

            // Very low usage for bits that should be populated
            if !is_float {
                let is_sign = b == 0;
                let threshold = if is_sign { total / 1000 } else { total / 10000 };
                if stat.count > 0 && stat.count <= threshold.max(1) && total > 1000 {
                    cautions.push(BitCaution::VeryLowUsage);
                }
            }

            cautions
        })
        .collect()
}

fn make_summary(
    bits_per_sample: u16,
    is_float: bool,
    effective_bits: u16,
    total_samples: usize,
) -> String {
    if total_samples == 0 {
        return "No samples".into();
    }

    if is_float {
        if effective_bits < 24 {
            format!("~{}-bit precision in 32-bit float", effective_bits)
        } else {
            "32-bit float".into()
        }
    } else if effective_bits < bits_per_sample {
        format!(
            "{}-bit recording stored as {}-bit",
            effective_bits, bits_per_sample
        )
    } else {
        format!("{}-bit", bits_per_sample)
    }
}

/// Determine if a bit at the given index is "expected to be used" (shown red if unused).
pub fn is_expected_used(
    bit_index: usize,
    bits_per_sample: u16,
    is_float: bool,
    effective_bits: u16,
) -> bool {
    if is_float && bits_per_sample == 32 {
        match bit_index {
            0 => true,     // sign bit should be used (unless all positive)
            1..=8 => true, // exponent bits should generally be used
            _ => {
                // Mantissa: only upper bits expected
                let mantissa_idx = bit_index - 9; // 0 = M22, 22 = M0
                let expected_mantissa = if effective_bits > 1 {
                    (effective_bits - 1) as usize
                } else {
                    0
                };
                mantissa_idx < expected_mantissa
            }
        }
    } else {
        // Integer: bits from sign down to effective_bits boundary are expected
        // bit_index 0 = MSB (sign), bit_index n-1 = LSB
        let Some(bit_pos) = (bits_per_sample as usize).checked_sub(bit_index + 1) else {
            return false;
        };
        bit_pos >= bits_per_sample.saturating_sub(effective_bits) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lossy_file_has_no_bits_to_analyse() {
        let samples: Vec<f32> = (0..4096).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
        let a = analyze_bits(&samples, 0, false, 0.1);
        assert_eq!(a.bits_per_sample, 0);
        assert_eq!(a.total_samples, 4096);
        assert!(a.bit_stats.is_empty() && a.positive_counts.is_empty());
        assert!(a.warnings.is_empty());
        assert_eq!(bit_label(0, 0, false), "");
        assert!(!is_expected_used(0, 0, false, 0));
    }

    #[test]
    fn float32_labels() {
        // bit_index 0 maps to the MSB. For float32: 1 sign + 8 exponent + 23 mantissa.
        assert_eq!(bit_label(0, 32, true), "S");
        assert_eq!(bit_label(1, 32, true), "E7");
        assert_eq!(bit_label(8, 32, true), "E0");
        assert_eq!(bit_label(9, 32, true), "M22");
        assert_eq!(bit_label(31, 32, true), "M0");
    }

    #[test]
    fn int16_labels() {
        // 16-bit signed: MSB is sign, the rest are the bit position number.
        assert_eq!(bit_label(0, 16, false), "S");
        assert_eq!(bit_label(1, 16, false), "14");
        assert_eq!(bit_label(15, 16, false), "0");
    }

    #[test]
    fn int24_labels() {
        assert_eq!(bit_label(0, 24, false), "S");
        assert_eq!(bit_label(23, 24, false), "0");
    }

    #[test]
    fn analyze_bits_empty_input() {
        let result = analyze_bits(&[], 16, false, 0.0);
        assert_eq!(result.total_samples, 0);
        assert_eq!(result.effective_bits, 0);
        assert_eq!(result.noise_floor_db, -120.0);
        assert!(result.warnings.iter().any(|w| w.contains("no audio")));
    }

    /// Everything in the analysis, for comparing two of them.
    fn all_of(a: &BitAnalysis) -> String {
        format!("{a:?}")
    }

    #[test]
    fn counts_of_two_runs_add_up_to_those_of_both() {
        let mut seed = 5u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as i32 - 32_768
        };
        for (bits, is_float) in [(16, false), (24, false), (32, true), (0, false)] {
            let samples: Vec<f32> = (0..20_000)
                .map(|i| match i {
                    // Bits that only occur in one of the runs.
                    0..100 => 0.0,
                    100 => 0.75,
                    _ => (noise() / 16) as f32 / 32_768.0,
                })
                .collect();
            let whole = analyze_bits(&samples, bits, is_float, 4.0);
            let (a, b) = samples.split_at(9_728);
            let run = |s: &[f32]| {
                let mut t = BitTally::new(bits, is_float, true);
                // In runs of its own, as a paused calculation gives them.
                s.chunks(1_024).for_each(|c| t.push(c));
                t
            };
            let mut sum = run(a);
            sum.add(&run(b));
            assert_eq!(all_of(&sum.analysis(4.0)), all_of(&whole), "{bits} bits");
            assert_eq!(whole.value_coverage.is_some(), matches!(bits, 16 | 24));
        }
    }

    #[test]
    fn full_scale_is_the_highest_value_of_an_integer_file() {
        for bits in [16, 24] {
            let a = analyze_bits(&[1.0, 0.5, -1.0], bits, false, 1.0);
            assert_eq!((a.positive_total, a.negative_total), (2, 1), "{bits} bits");
        }
    }

    #[test]
    fn analyze_bits_silent_input_has_low_noise_floor() {
        // 1000 samples of perfect silence — noise floor should hit the floor sentinel.
        let samples = vec![0.0f32; 1000];
        let result = analyze_bits(&samples, 16, false, 0.0);
        assert_eq!(result.total_samples, 1000);
        // Pure silence: all RMS windows below -80 dBFS gap, no valid floor measured.
        assert_eq!(result.noise_floor_db, -120.0);
    }
}
