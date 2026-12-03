use crate::dsp::filters::{lowpass_filter, Butterworth};
use crate::dsp::ultrasonic::bat_band_lo_hz;
use crate::dsp::zero_crossing::{crossings_to_hz, CROSSINGS_PER_CYCLE};

/// Bandpass-filter samples to the bat range (`band_lo_hz` to Nyquist, 15 kHz
/// for the default lowest bat frequency). Shared by both `zc_divide` and
/// `zc_rate_per_bin`.
///
/// 4th-order Butterworth filters: a high-pass at `band_lo_hz` and, above
/// 300 kHz sample rates, a low-pass at 150 kHz. The high-pass has to be
/// steep: insects, wind or hum at a few kHz are often louder than the calls,
/// and when they pass they make the crossings instead of the calls.
///
/// The filters first run on 10 ms of the first sample's value, as if the
/// sound had been at that level before it started. Started from rest
/// instead, a recording with a DC offset begins with a step, and the
/// filtered step can be many times louder than the calls, which then sets
/// the detector's threshold above them (see [`adaptive_threshold`]).
fn bandpass_ultrasonic(samples: &[f32], sample_rate: u32, band_lo_hz: f64) -> Vec<f32> {
    let Some(&first) = samples.first() else {
        return Vec::new();
    };
    let sr = sample_rate as f32;
    let mut highpass = Butterworth::highpass(4, sr, band_lo_hz as f32);
    let mut lowpass = (sample_rate as f64 / 2.0 > ZC_TOP_HZ)
        .then(|| Butterworth::lowpass(4, sr, ZC_TOP_HZ as f32));
    let mut step = |x: f32| {
        let y = highpass.process(x);
        lowpass.as_mut().map_or(y, |lp| lp.process(y))
    };
    for _ in 0..(sample_rate / 100).max(1) {
        step(first);
    }
    samples.iter().map(|&x| step(x)).collect()
}

/// Top of the band the detector listens to.
const ZC_TOP_HZ: f64 = 150_000.0;

/// Samples per block of the arming threshold. Playback runs `zc_divide` on
/// chunks of this many samples (plus a short warm-up), so a file's Dots are
/// worked out over blocks of the same size and show the crossings that
/// playback clicks on.
pub const THRESHOLD_BLOCK_SAMPLES: usize = 96_000;

/// The noise floor is this percentile of a block's envelope: the quietest
/// moments, which the gaps between calls give even when calls fill most of
/// the block.
const FLOOR_PERCENTILE: f64 = 0.1;
/// The detector arms only this many times above the noise floor (+8 dB).
const FLOOR_MULT: f32 = 2.5;
/// The floor is at most this fraction of the block's peak, so a steady tone,
/// whose envelope is about 0.64 of its peak all the time, still arms. Noise
/// alone peaks at four to five times its envelope and stays below it.
const FLOOR_CAP: f32 = 0.4;

/// The arming thresholds for one block of the filtered signal and its
/// envelope: `(arm, disarm)`.
///
/// The detector arms when the envelope passes the larger of 5% of the
/// block's peak, which keeps the noise between loud calls out, and 2.5 times
/// the block's noise floor, which keeps noise out of a block whose loudest
/// sound is the noise or a quiet call. A tiny minimum stops digital silence
/// arming it.
fn adaptive_threshold(filtered: &[f32], envelope: &[f32]) -> (f32, f32) {
    let peak = filtered.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    let floor = (percentile(envelope, FLOOR_PERCENTILE) * FLOOR_MULT).min(peak * FLOOR_CAP);
    let threshold_high = (peak * 0.05).max(floor).max(1e-5);
    let threshold_low = threshold_high * 0.4;
    (threshold_high, threshold_low)
}

/// The `p` percentile (0 to 1) of `values`, from every 16th value.
fn percentile(values: &[f32], p: f64) -> f32 {
    let mut picked: Vec<f32> = values.iter().step_by(16).copied().collect();
    if picked.is_empty() {
        return 0.0;
    }
    let k = ((picked.len() - 1) as f64 * p) as usize;
    *picked.select_nth_unstable_by(k, f32::total_cmp).1
}

/// A crossing must pass this fraction of the envelope either side of zero.
/// Low enough that a sine sampled at 192 kHz passes it every half-cycle up to
/// about 87 kHz.
/// Click height as a fraction of the input envelope at the crossing.
///
/// The output follows the input level, as it does in the other hearing
/// modes, so the same playback gain suits all of them. Clicks used to be
/// about -40 dBFS whatever the input level. Auto gain is worked out from the
/// input peak, so a quiet recording (+42 dB of gain) played its clicks above
/// full scale, and the noise between calls clicked as loudly as the calls.
///
/// At 1.0 a steady tone comes out no higher than it went in, so ZC cannot
/// clip at a gain that does not clip 1:1 playback.
const CLICK_GAIN: f32 = 1.0;

const CROSSING_FRACTION: f32 = 0.15;

/// What [`CrossingDetector::step`] found at one sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crossing {
    None,
    /// The first crossing since arming, or since a gap of more than one
    /// 15 kHz cycle. Counting starts again from here.
    Start,
    /// A crossing within one 15 kHz cycle of the one before.
    Next,
}

/// Finds the zero crossings of a call, as the comparator of an FD detector
/// does. Shared by `zc_divide` and `zc_rate_per_bin` so that the chart shows
/// the crossings that make the clicks.
///
/// - Crossings count only while armed: the envelope arms the detector when it
///   rises above `threshold_high` and disarms it when it falls below
///   `threshold_low`.
/// - A crossing counts only once the signal passes a threshold either side of
///   zero: 15% of the envelope, and at least the disarm level. This stops
///   noise riding on a call from adding crossings.
/// - A gap of more than one 15 kHz cycle between crossings restarts the
///   count. With the threshold, this stops noise in the few milliseconds
///   after a call, while the envelope decays, from making clicks.
struct CrossingDetector {
    /// `(arm, disarm)` thresholds for each block of
    /// [`THRESHOLD_BLOCK_SAMPLES`]. A last block shorter than half a block
    /// is joined to the one before it.
    thresholds: Vec<(f32, f32)>,
    /// Longest gap between crossings, in samples, that still continues a count.
    max_gap: usize,
    armed: bool,
    /// True after the signal last went above the upper threshold.
    high: bool,
    /// Sample index of the last crossing while armed. Cleared on disarm.
    last_crossing: Option<usize>,
}

impl CrossingDetector {
    /// Crossings further apart than one cycle at `band_lo_hz` (the
    /// high-pass cutoff) belong to different signals.
    fn new(filtered: &[f32], envelope: &[f32], sample_rate: u32, band_lo_hz: f64) -> Self {
        let block = THRESHOLD_BLOCK_SAMPLES;
        let mut count = filtered.len() / block;
        if count == 0 || filtered.len() % block >= block / 2 {
            count += 1;
        }
        let thresholds = (0..count)
            .map(|k| {
                let start = k * block;
                let end = if k + 1 == count {
                    filtered.len()
                } else {
                    start + block
                };
                adaptive_threshold(&filtered[start..end], &envelope[start..end])
            })
            .collect();
        Self {
            thresholds,
            max_gap: (sample_rate as f64 / band_lo_hz.max(1.0)).ceil() as usize,
            armed: false,
            high: false,
            last_crossing: None,
        }
    }

    /// Process sample `i`, with value `x` and envelope `env`.
    fn step(&mut self, i: usize, x: f32, env: f32) -> Crossing {
        let block = (i / THRESHOLD_BLOCK_SAMPLES).min(self.thresholds.len() - 1);
        let (threshold_high, threshold_low) = self.thresholds[block];
        if env > threshold_high {
            self.armed = true;
        } else if env < threshold_low {
            self.armed = false;
            self.last_crossing = None;
        }

        let threshold = (env * CROSSING_FRACTION).max(threshold_low);
        let crossed = if self.high {
            x < -threshold
        } else {
            x > threshold
        };
        if !crossed {
            return Crossing::None;
        }
        self.high = !self.high;
        if !self.armed {
            return Crossing::None;
        }

        let continues = self
            .last_crossing
            .is_some_and(|last| i - last <= self.max_gap);
        self.last_crossing = Some(i);
        if continues {
            Crossing::Next
        } else {
            Crossing::Start
        }
    }
}

/// Simulate a zero-crossing frequency division bat detector.
///
/// Real FD detectors work by:
/// 1. Bandpass filtering the input to the bat range (from 1 kHz below
///    `lowest_bat_hz`, 15 kHz by default, up to 150 kHz)
/// 2. Using a Schmitt trigger (hysteresis comparator) to reject noise crossings
///    (see [`CrossingDetector`])
/// 3. Counting whole cycles of the signal (two zero crossings each)
/// 4. Outputting a short pulse every `division_factor` cycles
///
/// So a call at `f` is heard at `f / division_factor`: a 40 kHz call with a
/// division factor of 10 makes clicks at 4 kHz.
///
/// Each click is as high as the input envelope at its crossing (see
/// [`CLICK_GAIN`]), so louder calls make louder clicks and gain applied
/// before or after this function has the same effect.
pub fn zc_divide(
    samples: &[f32],
    sample_rate: u32,
    division_factor: u32,
    skip_bandpass: bool,
    lowest_bat_hz: f32,
) -> Vec<f32> {
    zc_divide_with_level(
        samples,
        sample_rate,
        division_factor,
        skip_bandpass,
        lowest_bat_hz,
        ClickLevel::LINEAR,
    )
}

/// How click height follows the input envelope.
///
/// Below `reference`, a click is `reference × (envelope / reference)^exponent`
/// high. Exponent 1 is linear: clicks are as high as the envelope. Exponent
/// 0.5 halves the level differences in dB, so a call 30 dB under the
/// reference makes clicks 15 dB under it. At or above `reference`, clicks are
/// as high as the envelope.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClickLevel {
    pub reference: f32,
    pub exponent: f32,
}

impl ClickLevel {
    pub const LINEAR: Self = Self {
        reference: 1.0,
        exponent: 1.0,
    };

    /// Exponent for playback. Recordings often have calls 25 to 30 dB louder
    /// than the rest (a bat passing close), and with linear clicks those
    /// calls were uncomfortably loud next to the quiet ones. The owner chose
    /// 0.4 from listening files (batchi-extras/zc-loudness-listen) over 0.6
    /// and linear. Hiss clicks rise with the quiet calls.
    pub const PLAYBACK_EXPONENT: f32 = 0.4;

    /// Playback's level: compressed below `reference`, the input's peak
    /// (the file's peak, which Auto gain also reads, or for live input the
    /// highest level so far). Clicks stay at or below `reference`, so ZC
    /// cannot clip at a gain where the input does not. A `reference` of 0
    /// (unknown) gives linear clicks.
    pub fn playback(reference: f32) -> Self {
        Self {
            reference,
            exponent: Self::PLAYBACK_EXPONENT,
        }
    }

    fn height(self, env: f32) -> f32 {
        if self.exponent == 1.0 || env >= self.reference || self.reference <= 0.0 {
            env
        } else {
            self.reference * (env / self.reference).powf(self.exponent)
        }
    }
}

/// [`zc_divide`] with the click height set by `level`.
pub fn zc_divide_with_level(
    samples: &[f32],
    sample_rate: u32,
    division_factor: u32,
    skip_bandpass: bool,
    lowest_bat_hz: f32,
    level: ClickLevel,
) -> Vec<f32> {
    let band_lo_hz = bat_band_lo_hz(lowest_bat_hz) as f64;
    if samples.len() < 2 || division_factor == 0 {
        return vec![0.0; samples.len()];
    }

    let filtered = if skip_bandpass {
        samples.to_vec()
    } else {
        bandpass_ultrasonic(samples, sample_rate, band_lo_hz)
    };

    // Envelope follower (~1ms window)
    let env_samples = ((sample_rate as f64 * 0.001) as usize).max(1);
    let envelope = smooth_envelope(&filtered, env_samples);

    let mut detector = CrossingDetector::new(&filtered, &envelope, sample_rate, band_lo_hz);

    // Each cycle has two zero crossings, so a click needs twice
    // `division_factor` of them.
    let crossings_per_click = division_factor.saturating_mul(CROSSINGS_PER_CYCLE);
    let mut output = vec![0.0f32; samples.len()];
    let mut crossing_count: u32 = 0;

    // Click duration: ~0.15ms
    let click_len = ((sample_rate as f64 * 0.00015) as usize).max(2);

    for (i, (&x, &env)) in filtered.iter().zip(&envelope).enumerate() {
        match detector.step(i, x, env) {
            Crossing::None => {}
            Crossing::Start => crossing_count = 0,
            Crossing::Next => {
                crossing_count += 1;
                if crossing_count >= crossings_per_click {
                    crossing_count = 0;
                    let amp = level.height(env) * CLICK_GAIN;
                    let end = (i + click_len).min(samples.len());
                    for (k, out_sample) in output[i..end].iter_mut().enumerate() {
                        let phase = k as f64 / click_len as f64 * std::f64::consts::PI;
                        *out_sample = phase.sin() as f32 * amp;
                    }
                }
            }
        }
    }

    cascaded_lp(&output, 12_000.0, sample_rate, 2)
}

/// Fewest counted crossings (two cycles) for a bin of [`zc_rate_per_bin`]
/// to read a frequency.
const MIN_BIN_CROSSINGS: usize = 4;

/// Compute the zero-crossing frequency per time bin for visualization.
///
/// Returns a Vec of (frequency_hz, is_armed) per bin. The frequency comes
/// from the time between the counted crossings in the bin, as an FD
/// detector's period meter reads it: half a cycle per crossing, so a 40 kHz
/// tone reads 40 kHz even when it fills only part of the bin. A bin with
/// fewer than 4 counted crossings (two cycles) reads 0.
/// `bin_duration` is in seconds (e.g. 0.001 for 1ms bins).
/// Counts the same crossings as `zc_divide`: only while armed (signal
/// present), and only those that continue a count (see [`CrossingDetector`]).
pub fn zc_rate_per_bin(
    samples: &[f32],
    sample_rate: u32,
    bin_duration: f64,
    skip_bandpass: bool,
    lowest_bat_hz: f32,
) -> Vec<(f64, bool)> {
    let band_lo_hz = bat_band_lo_hz(lowest_bat_hz) as f64;
    if samples.len() < 2 {
        return Vec::new();
    }

    let filtered = if skip_bandpass {
        samples.to_vec()
    } else {
        bandpass_ultrasonic(samples, sample_rate, band_lo_hz)
    };
    let env_samples = ((sample_rate as f64 * 0.001) as usize).max(1);
    let envelope = smooth_envelope(&filtered, env_samples);
    let mut detector = CrossingDetector::new(&filtered, &envelope, sample_rate, band_lo_hz);

    let bin_samples = ((sample_rate as f64 * bin_duration) as usize).max(1);
    let num_bins = filtered.len().div_ceil(bin_samples);
    let mut bins = Vec::with_capacity(num_bins);

    let mut bin_crossings: usize = 0;
    // Samples between each counted crossing and the crossing before it.
    let mut bin_span: usize = 0;
    let mut bin_armed = false;
    let mut last_crossing = 0;

    for i in 1..filtered.len() {
        match detector.step(i, filtered[i], envelope[i]) {
            Crossing::None => {}
            Crossing::Start => {
                bin_armed = true;
                last_crossing = i;
            }
            Crossing::Next => {
                bin_crossings += 1;
                bin_span += i - last_crossing;
                bin_armed = true;
                last_crossing = i;
            }
        }

        // End of bin?
        if (i % bin_samples) == 0 || i == filtered.len() - 1 {
            let hz = if bin_crossings >= MIN_BIN_CROSSINGS {
                crossings_to_hz(bin_crossings, bin_span as f64 / sample_rate as f64)
            } else {
                0.0
            };
            bins.push((hz, bin_armed));
            bin_crossings = 0;
            bin_span = 0;
            bin_armed = false;
        }
    }

    bins
}

pub(crate) fn cascaded_lp(
    samples: &[f32],
    cutoff: f64,
    sample_rate: u32,
    passes: usize,
) -> Vec<f32> {
    let mut result = samples.to_vec();
    for _ in 0..passes {
        result = lowpass_filter(&result, cutoff, sample_rate);
    }
    result
}

pub(crate) fn smooth_envelope(samples: &[f32], window: usize) -> Vec<f32> {
    let mut env = vec![0.0f32; samples.len()];
    let attack = 1.0 / window as f32;
    let release = 1.0 / (window as f32 * 4.0);

    let mut current = 0.0f32;
    for (i, &s) in samples.iter().enumerate() {
        let abs = s.abs();
        if abs > current {
            current += attack * (abs - current);
        } else {
            current += release * (abs - current);
        }
        env[i] = current;
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::ultrasonic::DEFAULT_LOWEST_BAT_HZ;
    use std::f64::consts::PI;

    fn make_sine(freq: f64, sample_rate: u32, duration: f64) -> Vec<f32> {
        let n = (sample_rate as f64 * duration) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / sample_rate as f64;
                (2.0 * PI * freq * t).sin() as f32
            })
            .collect()
    }

    #[test]
    fn test_ultrasonic_sine_produces_clicks() {
        let sr = 192_000;
        let input: Vec<f32> = make_sine(45_000.0, sr, 0.02)
            .iter()
            .map(|s| s * 0.8)
            .collect();
        let output = zc_divide(&input, sr, 10, false, DEFAULT_LOWEST_BAT_HZ);
        assert_eq!(output.len(), input.len());

        let peak = output.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(
            peak > 0.2,
            "Clicks should be near the input level, peak={peak}"
        );
        assert!(
            peak <= 0.8,
            "Clicks should not exceed the input, peak={peak}"
        );
    }

    #[test]
    fn test_quiet_call_over_a_dc_offset_is_read() {
        // The filters start as if the offset had always been there, so the
        // first sample makes no step louder than the call.
        let sr = 384_000;
        let input: Vec<f32> = make_sine(45_000.0, sr, 0.05)
            .iter()
            .map(|s| s * 0.01 + 0.3)
            .collect();
        let bins = zc_rate_per_bin(&input, sr, 0.001, false, DEFAULT_LOWEST_BAT_HZ);
        for &(freq, _) in &bins[1..bins.len() - 1] {
            let error = (freq - 45_000.0).abs() / 45_000.0;
            assert!(
                error < 0.05,
                "the call should read 45 kHz, got {freq:.0} Hz"
            );
        }
        let output = zc_divide(&input, sr, 8, false, DEFAULT_LOWEST_BAT_HZ);
        assert!(
            output.iter().any(|s| s.abs() > 0.001),
            "the call should make clicks"
        );
    }

    #[test]
    fn test_quiet_signal_still_detected() {
        let sr = 192_000;
        // Quiet signal at 0.005 amplitude — typical of real bat recordings
        let input: Vec<f32> = make_sine(45_000.0, sr, 0.02)
            .iter()
            .map(|s| s * 0.005)
            .collect();
        let output = zc_divide(&input, sr, 8, false, DEFAULT_LOWEST_BAT_HZ);
        let peak = output.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(
            peak > 0.001,
            "Quiet bat calls should still produce clicks, peak={peak}"
        );
    }

    #[test]
    fn test_silence_produces_no_output() {
        let input = vec![0.0f32; 19200];
        let output = zc_divide(&input, 192_000, 10, false, DEFAULT_LOWEST_BAT_HZ);
        let peak = output.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(peak < 0.001, "Silence should produce no clicks");
    }

    #[test]
    fn test_empty_input() {
        let output = zc_divide(&[], 192_000, 10, false, DEFAULT_LOWEST_BAT_HZ);
        assert!(output.is_empty());
    }

    #[test]
    fn test_dc_signal_no_clicks() {
        let input = vec![1.0f32; 1000];
        let output = zc_divide(&input, 44100, 10, false, DEFAULT_LOWEST_BAT_HZ);
        assert!(output.iter().all(|&s| s.abs() < 0.001));
    }

    /// Count the clicks in `output`: upward crossings of half its peak.
    fn count_clicks(output: &[f32]) -> usize {
        let half = output.iter().fold(0.0f32, |m, &s| m.max(s)) * 0.5;
        output
            .windows(2)
            .filter(|w| w[0] < half && w[1] >= half)
            .count()
    }

    #[test]
    fn test_output_is_at_tone_frequency_over_division() {
        let sr = 192_000;
        // (tone Hz, division, expected click rate Hz)
        for (freq, division, expected) in [(40_000.0, 10, 4_000.0), (30_000.0, 6, 5_000.0)] {
            let input: Vec<f32> = make_sine(freq, sr, 0.1).iter().map(|s| s * 0.5).collect();
            let output = zc_divide(&input, sr, division, false, DEFAULT_LOWEST_BAT_HZ);
            // Skip the first 2 ms while the filters settle and the envelope rises.
            let skip = (sr as f64 * 0.002) as usize;
            let clicks = count_clicks(&output[skip..]);
            let rate = clicks as f64 / ((output.len() - skip) as f64 / sr as f64);
            let error = (rate - expected).abs() / expected;
            assert!(
                error < 0.02,
                "{freq} Hz with division {division}: expected clicks at {expected} Hz, got {rate:.0} Hz"
            );
        }
    }

    #[test]
    fn test_zc_rate_bins_read_tone_frequency() {
        let sr = 192_000;
        let input: Vec<f32> = make_sine(40_000.0, sr, 0.05)
            .iter()
            .map(|s| s * 0.5)
            .collect();
        let bins = zc_rate_per_bin(&input, sr, 0.001, false, DEFAULT_LOWEST_BAT_HZ);
        // Leave out the first and last bins, which the tone only partly fills.
        let interior = &bins[1..bins.len() - 1];
        assert!(interior.iter().all(|&(_, armed)| armed));
        for &(freq, _) in interior {
            let error = (freq - 40_000.0).abs() / 40_000.0;
            assert!(
                error < 0.03,
                "a 40 kHz tone should read 40 kHz, got {freq:.0} Hz"
            );
        }
    }

    #[test]
    fn test_zc_rate_bins_read_a_call_over_louder_low_sound() {
        // A 5 kHz sound three times as loud as a 45 kHz call, as insects or
        // wind often are. The high-pass removes it, so the call's crossings
        // are counted.
        for sr in [192_000, 384_000, 500_000] {
            let low = make_sine(5_000.0, sr, 0.05);
            let call = make_sine(45_000.0, sr, 0.05);
            let input: Vec<f32> = low
                .iter()
                .zip(&call)
                .map(|(l, c)| l * 0.3 + c * 0.1)
                .collect();
            let bins = zc_rate_per_bin(&input, sr, 0.001, false, DEFAULT_LOWEST_BAT_HZ);
            // Leave out the first bins, while the filters settle.
            for &(freq, _) in &bins[3..bins.len() - 1] {
                let error = (freq - 45_000.0).abs() / 45_000.0;
                assert!(
                    error < 0.05,
                    "at {sr} Hz, the call should read 45 kHz, got {freq:.0} Hz"
                );
            }
        }
    }

    #[test]
    fn test_zc_rate_bin_partly_filled_reads_the_tone() {
        // A 40 kHz tone that stops 0.3 ms into a 1 ms bin reads 40 kHz in
        // that bin, not 30% of it.
        let sr = 384_000;
        let mut input: Vec<f32> = make_sine(40_000.0, sr, 0.0203)
            .iter()
            .map(|s| s * 0.5)
            .collect();
        input.resize((sr as f64 * 0.03) as usize, 0.0);
        let bins = zc_rate_per_bin(&input, sr, 0.001, false, DEFAULT_LOWEST_BAT_HZ);
        let (freq, armed) = bins[20];
        assert!(armed);
        assert!(
            (freq - 40_000.0).abs() / 40_000.0 < 0.05,
            "the last, partly filled bin should read 40 kHz, got {freq:.0} Hz"
        );
    }

    #[test]
    fn test_playback_level_lifts_quiet_calls_and_keeps_loud_ones() {
        // A loud call (0.5) and one 30 dB quieter, with the loud call's
        // level as the reference. Linear clicks are 30 dB apart; playback's
        // are 12 dB apart, and the loud call's clicks are unchanged.
        let sr = 192_000;
        let click_peak = |amp: f32, level: ClickLevel| {
            let input: Vec<f32> = make_sine(40_000.0, sr, 0.02)
                .iter()
                .map(|s| s * amp)
                .collect();
            let out = zc_divide_with_level(&input, sr, 8, false, DEFAULT_LOWEST_BAT_HZ, level);
            out.iter().fold(0.0f32, |m, s| m.max(s.abs()))
        };
        let quiet = 0.5 * 10f32.powf(-30.0 / 20.0);
        let level = ClickLevel::playback(0.5);
        let db = |a: f32, b: f32| 20.0 * (a / b).log10();
        let linear_gap = db(
            click_peak(0.5, ClickLevel::LINEAR),
            click_peak(quiet, ClickLevel::LINEAR),
        );
        let playback_gap = db(click_peak(0.5, level), click_peak(quiet, level));
        assert!(
            (linear_gap - 30.0).abs() < 1.5,
            "linear gap {linear_gap:.1} dB"
        );
        assert!(
            (playback_gap - 12.0).abs() < 1.5,
            "playback gap {playback_gap:.1} dB"
        );
        let loud_change = db(click_peak(0.5, level), click_peak(0.5, ClickLevel::LINEAR));
        assert!(
            loud_change.abs() < 1.5,
            "loud clicks changed by {loud_change:.1} dB"
        );
        // An unknown reference gives linear clicks.
        assert_eq!(ClickLevel::playback(0.0).height(0.01), 0.01);
    }

    #[test]
    fn test_steady_tone_arms() {
        // A tone that fills whole threshold blocks has no quiet moments, so
        // its noise floor is its own level; the cap keeps it armed.
        for sr in [192_000, 384_000, 500_000] {
            let input: Vec<f32> = make_sine(40_000.0, sr, 0.6)
                .iter()
                .map(|s| s * 0.3)
                .collect();
            let bins = zc_rate_per_bin(&input, sr, 0.001, false, DEFAULT_LOWEST_BAT_HZ);
            for &(freq, armed) in &bins[2..bins.len() - 1] {
                assert!(armed, "a steady tone at {sr} Hz should arm");
                let error = (freq - 40_000.0).abs() / 40_000.0;
                assert!(
                    error < 0.05,
                    "at {sr} Hz the tone should read 40 kHz, got {freq:.0} Hz"
                );
            }
        }
    }

    #[test]
    fn test_quiet_call_after_a_loud_click_is_found() {
        // A click 45 times louder than a later call sets only its own
        // block's threshold.
        let sr = 384_000;
        let mut input = make_noise(0.0005, sr as usize, 3);
        for x in &mut input[19_200..19_204] {
            *x = 0.9;
        }
        let start = (sr as f64 * 0.6) as usize;
        for (x, t) in input[start..]
            .iter_mut()
            .zip(make_sine(45_000.0, sr, 0.005))
        {
            *x += t * 0.02;
        }
        let bins = zc_rate_per_bin(&input, sr, 0.001, false, DEFAULT_LOWEST_BAT_HZ);
        let read: Vec<f64> = bins[601..604].iter().map(|b| b.0).collect();
        for freq in read {
            let error = (freq - 45_000.0).abs() / 45_000.0;
            assert!(
                error < 0.05,
                "the call should read 45 kHz, got {freq:.0} Hz"
            );
        }
        let output = zc_divide(&input[start - 4096..], sr, 8, false, DEFAULT_LOWEST_BAT_HZ);
        assert!(
            output.iter().any(|s| s.abs() > 0.001),
            "the call should make clicks"
        );
    }

    #[test]
    fn test_noise_alone_draws_no_dots() {
        // Noise with nothing louder in its block arms the detector at 5% of
        // the peak; the noise floor keeps it unarmed.
        let sr = 384_000;
        let input = make_noise(0.01, sr as usize / 2, 11);
        let bins = zc_rate_per_bin(&input, sr, 0.001, false, DEFAULT_LOWEST_BAT_HZ);
        let dots = bins
            .iter()
            .filter(|&&(freq, armed)| armed && freq > 0.0)
            .count();
        assert_eq!(dots, 0, "noise alone drew {dots} dots");
        let output = zc_divide(&input, sr, 8, false, DEFAULT_LOWEST_BAT_HZ);
        assert!(
            output.iter().all(|s| s.abs() < 1e-4),
            "noise alone made clicks"
        );
    }

    /// Uniform noise in -amp..amp from a fixed seed.
    fn make_noise(amp: f32, n: usize, seed: u32) -> Vec<f32> {
        let mut state = seed;
        (0..n)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    #[test]
    fn test_noise_after_a_call_makes_no_clicks() {
        let sr = 192_000;
        let call_len = (sr as f64 * 0.02) as usize;
        let mut input = make_noise(0.002, (sr as f64 * 0.05) as usize, 7);
        let tone = make_sine(40_000.0, sr, 0.02);
        for (x, t) in input.iter_mut().zip(&tone) {
            *x += t * 0.5;
        }
        let output = zc_divide(&input, sr, 10, false, DEFAULT_LOWEST_BAT_HZ);
        let peak = output.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(peak > 0.001, "the call should make clicks, peak={peak}");
        // Allow 1 ms for the last click and the output filter to die away.
        let tail_start = call_len + (sr as f64 * 0.001) as usize;
        let tail_peak = output[tail_start..]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(
            tail_peak < peak * 0.01,
            "noise after the call made clicks: {tail_peak} against a peak of {peak}"
        );
    }

    #[test]
    fn test_crossings_more_than_a_15khz_cycle_apart_do_not_count() {
        let sr = 192_000;
        // Skip the bandpass so the 5 kHz tone reaches the detector. Its
        // half-cycles are 19.2 samples, longer than one 15 kHz cycle (12.8).
        let input = make_sine(5_000.0, sr, 0.05);
        let output = zc_divide(&input, sr, 2, true, DEFAULT_LOWEST_BAT_HZ);
        assert!(output.iter().all(|&s| s.abs() < 1e-6));
        let bins = zc_rate_per_bin(&input, sr, 0.001, true, DEFAULT_LOWEST_BAT_HZ);
        assert!(bins.iter().all(|&(freq, _)| freq == 0.0));
        // A 10 kHz tone (9.6 samples per half-cycle) still counts.
        let input = make_sine(10_000.0, sr, 0.05);
        let output = zc_divide(&input, sr, 2, true, DEFAULT_LOWEST_BAT_HZ);
        assert!(output.iter().any(|&s| s.abs() > 0.001));
    }

    #[test]
    fn test_zc_rate_bins() {
        let sr = 192_000;
        let input: Vec<f32> = make_sine(45_000.0, sr, 0.02)
            .iter()
            .map(|s| s * 0.5)
            .collect();
        let bins = zc_rate_per_bin(&input, sr, 0.001, false, DEFAULT_LOWEST_BAT_HZ);
        assert!(!bins.is_empty());
        // Most bins should show ~45 kHz and be armed
        let armed_bins: Vec<_> = bins.iter().filter(|(_, armed)| *armed).collect();
        assert!(!armed_bins.is_empty(), "Should have armed bins");
        for &(rate, _) in &armed_bins {
            let error = (rate - 45_000.0).abs() / 45_000.0;
            assert!(error < 0.15, "Rate should be ~45kHz, got {rate:.0}");
        }
    }
}
