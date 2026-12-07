use crate::dsp::band_shift::{BandMove, BandMoves};
use crate::dsp::filters::Butterworth;
use std::f64::consts::PI;

/// Simulate a heterodyne bat detector by mixing (multiplying) the input signal
/// with a local oscillator, then low-pass filtering to extract the difference
/// frequency. This shifts ultrasonic frequencies down into the audible range.
///
/// The heterodyne principle: if the input signal has frequency f_in and the
/// local oscillator has frequency f_lo, multiplication produces two components:
///   - f_in + f_lo  (sum, removed by low-pass filter)
///   - |f_in - f_lo| (difference, the audible output)
pub fn heterodyne_mix(samples: &[f32], sample_rate: u32, lo_freq: f64, cutoff_hz: f64) -> Vec<f32> {
    heterodyne_mix_at(samples, sample_rate, lo_freq, cutoff_hz, 0)
}

/// [`heterodyne_mix`] for a piece of a longer signal: `start_sample` is the
/// position of `samples[0]` in it. The oscillator's phase is taken from that
/// position, so pieces processed separately join without a jump.
fn heterodyne_mix_at(
    samples: &[f32],
    sample_rate: u32,
    lo_freq: f64,
    cutoff_hz: f64,
    start_sample: u64,
) -> Vec<f32> {
    let sr = sample_rate as f64;
    let angular_freq = 2.0 * PI * lo_freq;

    // Step 1: Generate local oscillator and multiply with input (ring modulation)
    let mixed: Vec<f32> = samples
        .iter()
        .enumerate()
        .map(|(i, &sample)| {
            let t = (start_sample + i as u64) as f64 / sr;
            let lo_sample = (angular_freq * t).cos() as f32;
            sample * lo_sample
        })
        .collect();

    // Step 2: low-pass to remove the sum frequency, keeping the difference
    // tone flat up to near `cutoff_hz` (-3 dB there, 48 dB per octave above).
    let mut filtered = mixed;
    Butterworth::lowpass(
        HET_LP_ORDER,
        sample_rate as f32,
        safe_lp_cutoff(cutoff_hz, sample_rate),
    )
    .process_in_place(&mut filtered);
    filtered
}

/// The low-pass cutoff clamped to what the biquads can use at `sample_rate`:
/// 1 Hz to 98% of Nyquist, and 1 Hz for NaN. With a cutoff above Nyquist the
/// biquad is unstable and its output grows to infinity. That cutoff is
/// possible: the user can drag the cutoff to 30 kHz on a 192 kHz file, and
/// it is kept when they open a 44.1 kHz file.
fn safe_lp_cutoff(cutoff_hz: f64, sample_rate: u32) -> f32 {
    let nyquist = sample_rate as f64 / 2.0;
    cutoff_hz.max(1.0).min(nyquist * 0.98) as f32
}

/// Order of the Butterworth low-pass after the mixer. 8th order, so with a
/// comb of carriers spaced 2 × cutoff a call close to one carrier leaks
/// through its neighbour at about -16 dB (4th order: -9 dB), while a call
/// midway between two still comes through both at -3 dB.
const HET_LP_ORDER: usize = 8;

/// Stateful real-time heterodyne processor for live mic monitoring.
/// Maintains oscillator phase and cascaded LP filter states between
/// consecutive audio buffers to avoid clicks and transients.
pub struct RealtimeHet {
    phase: f64,
    /// The low-pass and the (sample rate, cutoff) it is tuned for. Kept
    /// across buffers; a new cutoff retunes it without clearing its memory.
    lp: Option<(Butterworth, u32, f32)>,
}

impl Default for RealtimeHet {
    fn default() -> Self {
        Self::new()
    }
}

impl RealtimeHet {
    pub fn new() -> Self {
        Self {
            phase: 0.0,
            lp: None,
        }
    }

    /// Process `input` through heterodyne (ring modulation + Butterworth
    /// low-pass) and write the result into `output`. Both slices must have the
    /// same length.
    pub fn process(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        sample_rate: u32,
        lo_freq: f64,
        cutoff_hz: f64,
    ) {
        let sr = sample_rate as f64;
        let phase_inc = 2.0 * PI * lo_freq / sr;
        let cutoff_hz = safe_lp_cutoff(cutoff_hz, sample_rate);
        let lp = match &mut self.lp {
            Some((lp, rate, cutoff)) if *rate == sample_rate => {
                if *cutoff != cutoff_hz {
                    lp.retune_lowpass(HET_LP_ORDER, sample_rate as f32, cutoff_hz);
                    *cutoff = cutoff_hz;
                }
                lp
            }
            _ => {
                let lp = Butterworth::lowpass(HET_LP_ORDER, sample_rate as f32, cutoff_hz);
                &mut self.lp.insert((lp, sample_rate, cutoff_hz)).0
            }
        };

        for (i, &sample) in input.iter().enumerate() {
            // Ring modulation with continuous phase
            let lo = (self.phase + phase_inc * i as f64).cos() as f32;
            output[i] = lp.process(sample * lo);
        }

        // Advance phase, keep in [0, 2π) to avoid precision loss
        self.phase = (self.phase + phase_inc * input.len() as f64) % (2.0 * PI);
    }

    /// Reset state (call when HET params change significantly or mic restarts)
    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.lp = None;
    }
}

/// Comb heterodyne — mix the input against N evenly-spaced carriers and sum
/// the (lowpass-filtered) difference tones. Lets the user cover a wide
/// ultrasonic range without retuning, at the cost of overlapping difference
/// images when the carrier spacing is tighter than 2× cutoff. Spacing equal
/// to roughly 2× cutoff gives near-seamless coverage with minimal overlap.
///
/// The bands are summed without scaling: a call heard through one carrier
/// plays as loud as with a single carrier. (Dividing by N made it N times
/// quieter, -14 dB with 5 carriers.) Noise rises with the bandwidth covered,
/// as it would on a detector tuned to more of the spectrum.
///
/// A call at a carrier comes out at 0 Hz and a call midway between two at the
/// cutoff, so parts of the range are hard to hear. [`CombBands`] is the comb
/// without that problem.
///
/// `start_sample` is the position of `samples[0]` in the recording: the
/// carriers' phases come from it, so chunks join without a jump.
pub fn heterodyne_comb_mix(
    samples: &[f32],
    sample_rate: u32,
    carrier_freqs: &[f64],
    cutoff_hz: f64,
    start_sample: u64,
) -> Vec<f32> {
    if carrier_freqs.is_empty() || samples.is_empty() {
        return samples.to_vec();
    }
    let mut acc = vec![0.0f32; samples.len()];
    for &lo in carrier_freqs {
        let band = heterodyne_mix_at(samples, sample_rate, lo, cutoff_hz, start_sample);
        for (a, b) in acc.iter_mut().zip(band.iter()) {
            *a += *b;
        }
    }
    acc
}

/// Stateful real-time comb heterodyne processor. Tracks a phase and low-pass
/// state per carrier and sums the resulting difference tones, unscaled like
/// [`heterodyne_comb_mix`].
pub struct RealtimeCombHet {
    /// Per-carrier oscillator phase and cascaded LP state.
    voices: Vec<RealtimeHet>,
}

impl Default for RealtimeCombHet {
    fn default() -> Self {
        Self::new()
    }
}

impl RealtimeCombHet {
    pub fn new() -> Self {
        Self { voices: Vec::new() }
    }

    /// Resize the voice bank to match the requested carrier count. New voices
    /// start with zero phase; existing voices keep their state to avoid
    /// clicks when the count changes during monitoring.
    fn ensure_n(&mut self, n: usize) {
        if self.voices.len() < n {
            self.voices.resize_with(n, RealtimeHet::new);
        } else if self.voices.len() > n {
            self.voices.truncate(n);
        }
    }

    pub fn process(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        sample_rate: u32,
        carrier_freqs: &[f64],
        cutoff_hz: f64,
    ) {
        let n = carrier_freqs.len();
        if n == 0 || input.is_empty() {
            for o in output.iter_mut() {
                *o = 0.0;
            }
            return;
        }
        self.ensure_n(n);

        // Process the first carrier into the output buffer, then accumulate
        // the rest. Avoids a separate zero-fill pass.
        let mut scratch = vec![0.0f32; input.len()];
        self.voices[0].process(input, output, sample_rate, carrier_freqs[0], cutoff_hz);
        for (i, &lo) in carrier_freqs.iter().enumerate().skip(1) {
            self.voices[i].process(input, &mut scratch, sample_rate, lo, cutoff_hz);
            for (o, s) in output.iter_mut().zip(scratch.iter()) {
                *o += *s;
            }
        }
    }

    pub fn reset(&mut self) {
        for v in &mut self.voices {
            v.reset();
        }
    }
}

// ── Single-sideband comb ─────────────────────────────────────────────────────

/// A band is used when more than this much of the wanted range is in it. The
/// neighbouring band hears part of the rest. Each band adds noise, and 16 kHz,
/// where HFR starts by default, is 500 Hz below a band.
const COMB_MIN_OVERLAP_HZ: f64 = 500.0;

/// Width of the fade where two bands meet. A call in it is heard as two notes.
const COMB_FADE_HZ: f64 = 800.0;

/// What the comb does with each band of the recording.
///
/// The comb cuts the recording into bands of the same width and moves each
/// down to where it can be heard. A heterodyne with one carrier per band, each
/// hearing only what is above its carrier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombTuning {
    /// Width of a band, and the distance between carriers.
    pub width_hz: f64,
    /// Where bands begin: at this frequency and every whole width above it.
    pub edge_hz: f64,
    /// The frequency a band's low edge is heard at.
    pub heard_lo_hz: f64,
    /// How much higher each band is heard than the one below it. At 0 all are
    /// heard at the same frequencies, at `width_hz` they are side by side.
    pub step_hz: f64,
    /// The lowest band is heard on the left, the highest on the right, and
    /// the others between them.
    pub left_to_right: bool,
}

impl Default for CombTuning {
    /// Bands of 8 kHz from 8.5, 16.5, 24.5, ... kHz, all heard from 1.5 to
    /// 9.5 kHz.
    fn default() -> Self {
        Self {
            width_hz: 8_000.0,
            edge_hz: 500.0,
            heard_lo_hz: 1_500.0,
            step_hz: 0.0,
            left_to_right: false,
        }
    }
}

impl CombTuning {
    pub const WIDTH_RANGE_HZ: (f64, f64) = (2_000.0, 20_000.0);
    pub const HEARD_LO_RANGE_HZ: (f64, f64) = (100.0, 10_000.0);

    /// The same tuning with every value inside its range and `edge_hz` below
    /// one width. A value that is not a number becomes the default.
    pub fn in_range(self) -> Self {
        let default = Self::default();
        let keep = |v: f64, range: (f64, f64), other: f64| {
            if v.is_finite() {
                v.clamp(range.0, range.1)
            } else {
                other
            }
        };
        let width_hz = keep(self.width_hz, Self::WIDTH_RANGE_HZ, default.width_hz);
        Self {
            width_hz,
            edge_hz: if self.edge_hz.is_finite() {
                self.edge_hz.rem_euclid(width_hz)
            } else {
                default.edge_hz
            },
            heard_lo_hz: keep(
                self.heard_lo_hz,
                Self::HEARD_LO_RANGE_HZ,
                default.heard_lo_hz,
            ),
            step_hz: keep(self.step_hz, (0.0, width_hz), 0.0),
            left_to_right: self.left_to_right,
        }
    }

    /// The same tuning with a band that begins at `hz`.
    pub fn with_edge(self, hz: f64) -> Self {
        Self {
            edge_hz: hz,
            ..self
        }
        .in_range()
    }

    /// The same tuning with bands `width_hz` wide, one of which begins at
    /// `anchor_hz`. The step between the bands keeps its share of the width.
    pub fn with_width(self, width_hz: f64, anchor_hz: f64) -> Self {
        let old = self.in_range();
        let width_hz = width_hz.clamp(Self::WIDTH_RANGE_HZ.0, Self::WIDTH_RANGE_HZ.1);
        Self {
            width_hz,
            step_hz: old.step_hz / old.width_hz * width_hz,
            ..old
        }
        .with_edge(anchor_hz)
    }
}

/// The bands the comb hears. They start at the same frequencies whichever part
/// of the recording is covered, so a call keeps its pitch when the range
/// changes (unless the bands are heard at different frequencies).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombBands {
    tuning: CombTuning,
    /// Number of widths from `tuning.edge_hz` to the lowest band.
    first: u32,
    count: u32,
}

impl CombBands {
    /// The bands that cover `lo_hz` to `hi_hz` of a recording at
    /// `sample_rate`. None when the comb can't play any of it: the range is
    /// empty, or so low that it would have to be raised (the comb only moves
    /// bands down), or the sample rate is too low for the output.
    pub fn covering(lo_hz: f64, hi_hz: f64, sample_rate: u32, tuning: CombTuning) -> Option<Self> {
        let tuning = tuning.in_range();
        let width = tuning.width_hz;
        let nyquist = sample_rate as f64 / 2.0;
        if nyquist < tuning.heard_lo_hz + width {
            return None;
        }
        let hi = hi_hz.min(nyquist);
        // False for a NaN edge too.
        if !(hi > lo_hz) {
            return None;
        }
        // Position in bands above the first edge.
        let at = |hz: f64| (hz - tuning.edge_hz) / width;
        let overlap = COMB_MIN_OVERLAP_HZ.min(width / 8.0);
        let trim = if hi - lo_hz <= 2.0 * overlap {
            0.0
        } else {
            overlap
        };
        let lowest = at(tuning.heard_lo_hz).ceil().max(0.0);
        let first = at(lo_hz + trim).floor().max(lowest) as u32;
        // One past the last band: a band starting at `hi - trim` is not used.
        let end = at(hi - trim).ceil().max(0.0) as u32;
        (end > first).then(|| Self {
            tuning,
            first,
            count: end - first,
        })
    }

    pub fn tuning(self) -> CombTuning {
        self.tuning
    }

    pub fn count(self) -> u32 {
        self.count
    }

    /// Low and high edge of each band in the recording, lowest first.
    pub fn edges_hz(self) -> impl Iterator<Item = (f64, f64)> {
        (self.first..self.first + self.count).map(move |i| {
            let lo = self.tuning.edge_hz + i as f64 * self.tuning.width_hz;
            (lo, lo + self.tuning.width_hz)
        })
    }

    /// The frequency the low edge of band `index` (0 the lowest) is heard at.
    fn heard_lo_hz(self, index: usize) -> f64 {
        self.tuning.heard_lo_hz + index as f64 * self.tuning.step_hz
    }

    /// The lowest and highest frequency heard.
    pub fn heard_range_hz(self) -> (f64, f64) {
        (
            self.tuning.heard_lo_hz,
            self.heard_lo_hz(self.count as usize - 1) + self.tuning.width_hz,
        )
    }

    /// The frequency `hz` of the recording is heard at. None outside the
    /// bands.
    pub fn heard_hz(self, hz: f64) -> Option<f64> {
        self.edges_hz()
            .enumerate()
            .find(|(_, (lo, hi))| (*lo..*hi).contains(&hz))
            .map(|(i, (lo, _))| hz - lo + self.heard_lo_hz(i))
    }

    /// The bands as [`BandMoves`], which makes the sound.
    ///
    /// A steady tone in a band is as loud as through [`heterodyne_mix`] (half
    /// its input amplitude). Where two bands meet, each is 6 dB down and the
    /// tone is heard as two notes.
    pub fn moves(self) -> BandMoves {
        let last = (self.count - 1).max(1) as f64;
        let moves = self
            .edges_hz()
            .enumerate()
            .map(|(i, (lo_hz, hi_hz))| {
                let gain = if self.tuning.left_to_right {
                    // The same power at every place. One band alone is heard
                    // in the middle.
                    let place = if self.count == 1 { 0.5 } else { i as f64 / last };
                    let (right, left) = (place * PI / 2.0).sin_cos();
                    let level = 0.5 * std::f64::consts::SQRT_2;
                    [(level * left) as f32, (level * right) as f32]
                } else {
                    [0.5; 2]
                };
                BandMove {
                    lo_hz,
                    hi_hz,
                    shift_hz: self.heard_lo_hz(i) - lo_hz,
                    gain,
                }
            })
            .collect();
        BandMoves {
            moves,
            fade_hz: COMB_FADE_HZ.min(self.tuning.width_hz / 4.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wider_comb_keeps_a_band_at_the_anchor_and_the_share_of_its_step() {
        let tuning = CombTuning {
            step_hz: 2_000.0,
            ..CombTuning::default()
        };
        let wide = tuning.with_width(10_000.0, 16_500.0);
        assert_eq!(wide.width_hz, 10_000.0);
        assert_eq!(wide.step_hz, 2_500.0);
        let bands = CombBands::covering(16_000.0, 96_000.0, 384_000, wide).unwrap();
        assert_eq!(bands.edges_hz().next(), Some((16_500.0, 26_500.0)));
        // A band can begin at any frequency asked for.
        let moved = tuning.with_edge(20_000.0);
        let bands = CombBands::covering(20_000.0, 96_000.0, 384_000, moved).unwrap();
        assert_eq!(bands.edges_hz().next(), Some((20_000.0, 28_000.0)));
        assert_eq!(moved.width_hz, tuning.width_hz);
    }

    #[test]
    fn test_heterodyne_shifts_frequency_down() {
        let sample_rate = 192_000u32;
        let input_freq = 45_000.0; // 45 kHz bat call
        let lo_freq = 44_000.0; // Tuned to 44 kHz
                                // Expected difference: 1 kHz (audible)

        let duration = 0.05; // 50ms
        let num_samples = (sample_rate as f64 * duration) as usize;

        let input: Vec<f32> = (0..num_samples)
            .map(|i| {
                let t = i as f64 / sample_rate as f64;
                (2.0 * std::f64::consts::PI * input_freq * t).sin() as f32
            })
            .collect();

        let output = heterodyne_mix(&input, sample_rate, lo_freq, 15_000.0);
        assert_eq!(output.len(), input.len());

        // Verify the output has energy (is not all zeros)
        let rms: f64 =
            (output.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / output.len() as f64).sqrt();
        assert!(
            rms > 0.01,
            "Output should have significant energy, got RMS={rms}"
        );

        // Use zero-crossing on the output to verify it's near 1 kHz
        let zc = crate::dsp::zero_crossing::zero_crossing_frequency(&output, sample_rate);
        let error = (zc.estimated_frequency_hz - 1000.0).abs();
        assert!(
            error < 200.0,
            "Expected ~1000 Hz difference tone, got {} Hz",
            zc.estimated_frequency_hz
        );
    }

    fn tone(freq: f64, sr: u32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (std::f64::consts::TAU * freq * i as f64 / sr as f64).sin() as f32)
            .collect()
    }

    fn peak_db(y: &[f32]) -> f64 {
        20.0 * (y.iter().fold(0.0f32, |p, s| p.max(s.abs())) as f64).log10()
    }

    #[test]
    fn het_passband_is_flat_up_to_near_the_cutoff() {
        // The mixer halves the amplitude (-6 dB); the low-pass adds almost
        // nothing up to 2/3 of the cutoff, and -3 dB at it.
        let sr = 384_000;
        let n = sr as usize / 4;
        for (beat, lo_db, hi_db) in [
            (2_000.0, -6.3, -5.8),
            (10_000.0, -6.5, -5.8),
            (15_000.0, -9.5, -8.5),
        ] {
            let y = heterodyne_mix(&tone(45_000.0 + beat, sr, n), sr, 45_000.0, 15_000.0);
            let db = peak_db(&y[n / 4..]);
            assert!((lo_db..hi_db).contains(&db), "{beat} Hz beat: {db:.2} dB");
        }
    }

    #[test]
    fn realtime_het_matches_one_shot_across_buffers() {
        let sr = 384_000;
        let x = tone(47_000.0, sr, 8_192);
        let one_shot = heterodyne_mix(&x, sr, 45_000.0, 15_000.0);
        let mut rt = RealtimeHet::new();
        let mut out = vec![0.0; x.len()];
        for (input, output) in x.chunks(1_000).zip(out.chunks_mut(1_000)) {
            rt.process(input, output, sr, 45_000.0, 15_000.0);
        }
        let worst = one_shot
            .iter()
            .zip(&out)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-4, "largest difference {worst}");
    }

    #[test]
    fn low_pass_cutoff_above_nyquist_stays_finite() {
        // A cutoff set by hand (the drag handle allows up to 30 kHz) is
        // kept when a 44.1 kHz file is opened, so it can be above that
        // file's 22.05 kHz Nyquist frequency.
        let sr = 44_100;
        let x = tone(4_000.0, sr, sr as usize);
        for cutoff in [22_050.0, 30_000.0, 100_000.0, 0.0, -5_000.0, f64::NAN] {
            let y = heterodyne_mix(&x, sr, 19_000.0, cutoff);
            assert!(y.iter().all(|s| s.is_finite()), "cutoff {cutoff} Hz");
            let mut rt = RealtimeHet::new();
            let mut out = vec![0.0; x.len()];
            for (input, output) in x.chunks(4_096).zip(out.chunks_mut(4_096)) {
                rt.process(input, output, sr, 19_000.0, cutoff);
            }
            assert!(
                out.iter().all(|s| s.is_finite()),
                "live, cutoff {cutoff} Hz"
            );
        }
    }

    #[test]
    fn test_heterodyne_empty_input() {
        let output = heterodyne_mix(&[], 192_000, 45_000.0, 15_000.0);
        assert!(output.is_empty());
    }

    #[test]
    fn test_comb_heterodyne_picks_up_tone_near_any_carrier() {
        // 3 carriers spread across 30/50/70 kHz with a 6 kHz lowpass cutoff.
        // A 53 kHz tone is 3 kHz from the 50 kHz carrier (inside the band)
        // and 17/23 kHz from the others (well outside).
        let sample_rate = 192_000u32;
        let input_freq = 53_000.0;
        let carriers = [30_000.0, 50_000.0, 70_000.0];
        let cutoff = 6_000.0;

        let duration = 0.05;
        let num_samples = (sample_rate as f64 * duration) as usize;
        let input: Vec<f32> = (0..num_samples)
            .map(|i| {
                let t = i as f64 / sample_rate as f64;
                (2.0 * std::f64::consts::PI * input_freq * t).sin() as f32
            })
            .collect();

        let output = heterodyne_comb_mix(&input, sample_rate, &carriers, cutoff, 0);
        assert_eq!(output.len(), input.len());

        // Skip the LP startup transient before measuring RMS / ZC.
        let warmup = (sample_rate as f64 * 0.005) as usize;
        let tail = &output[warmup..];

        let rms: f64 =
            (tail.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / tail.len() as f64).sqrt();
        assert!(
            rms > 0.005,
            "Comb output should pick up the tone, got RMS={rms}"
        );

        let zc = crate::dsp::zero_crossing::zero_crossing_frequency(tail, sample_rate);
        let error = (zc.estimated_frequency_hz - 3000.0).abs();
        assert!(
            error < 400.0,
            "Expected ~3000 Hz difference tone from the 50 kHz carrier, got {} Hz",
            zc.estimated_frequency_hz
        );
    }

    #[test]
    fn comb_keeps_a_tone_at_its_single_carrier_level() {
        // A 53 kHz tone with carriers at 30/50/70 kHz: only the 50 kHz band
        // hears it, and it plays as loud as with that carrier alone.
        let sr = 192_000;
        let n = sr as usize / 4;
        let x = tone(53_000.0, sr, n);
        let single = peak_db(&heterodyne_mix(&x, sr, 50_000.0, 6_000.0)[n / 4..]);
        let comb_out = heterodyne_comb_mix(&x, sr, &[30_000.0, 50_000.0, 70_000.0], 6_000.0, 0);
        let comb = peak_db(&comb_out[n / 4..]);
        assert!(
            (comb - single).abs() < 0.5,
            "comb {comb:.2} dB vs single {single:.2} dB"
        );
    }

    #[test]
    fn neighbouring_carrier_leaks_little() {
        // Carriers 30 kHz apart with a 15 kHz cutoff (Auto's spacing). A
        // 50 kHz call is 11 kHz from the 61 kHz carrier and 19 kHz from the
        // 31 kHz one; the copy through the farther carrier is >= 15 dB down.
        let sr = 384_000;
        let n = sr as usize / 4;
        let x = tone(50_000.0, sr, n);
        let near = peak_db(&heterodyne_mix(&x, sr, 61_000.0, 15_000.0)[n / 4..]);
        let far = peak_db(&heterodyne_mix(&x, sr, 31_000.0, 15_000.0)[n / 4..]);
        assert!(near - far >= 15.0, "near {near:.1} dB, far {far:.1} dB");
    }

    #[test]
    fn test_comb_heterodyne_empty_carriers_is_passthrough() {
        let input = vec![0.5f32, -0.5, 0.25, -0.25];
        let output = heterodyne_comb_mix(&input, 48_000, &[], 5_000.0, 0);
        assert_eq!(output, input);
    }

    /// Power of the steady part of `y` by frequency: bins of `sr / len` Hz,
    /// 1.0 for a sine of amplitude 1.
    struct Spectrum {
        power: Vec<f64>,
        bin_hz: f64,
    }

    impl Spectrum {
        /// Of the last 40 ms.
        fn of(y: &[f32], sr: u32) -> Self {
            let n = sr as usize / 25;
            let mut x: Vec<f64> = y[y.len() - n..]
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let hann = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos();
                    v as f64 * hann
                })
                .collect();
            let fft = realfft::RealFftPlanner::<f64>::new().plan_fft_forward(n);
            let mut spec = fft.make_output_vec();
            fft.process(&mut x, &mut spec).unwrap();
            // A sine of amplitude 1 has this much power under a Hann window.
            let full = (n * n) as f64 * 3.0 / 32.0;
            Self {
                power: spec.iter().map(|c| c.norm_sqr() / full).collect(),
                bin_hz: sr as f64 / n as f64,
            }
        }

        /// Level in dB of everything from `lo` to `hi` Hz.
        fn db(&self, lo: f64, hi: f64) -> f64 {
            let bins = (lo / self.bin_hz).round() as usize..=(hi / self.bin_hz).round() as usize;
            let sum: f64 = self.power[bins].iter().sum();
            10.0 * (sum + 1e-30).log10()
        }
    }

    /// Sample rates of recordings and live input.
    const COMB_RATES: [u32; 7] = [96_000, 192_000, 250_000, 312_500, 383_987, 384_000, 500_000];

    /// The comb with the usual bands.
    fn comb(lo: f64, hi: f64, sr: u32) -> CombBands {
        CombBands::covering(lo, hi, sr, CombTuning::default()).unwrap()
    }

    /// A tone through the comb, without the start and end of the piece, where
    /// what comes before and after is missing.
    fn comb_tone(hz: f64, sr: u32, bands: CombBands, n: usize) -> Vec<f32> {
        let margin = sr as usize / 50;
        let y = bands
            .moves()
            .process(&tone(hz, sr, n + 2 * margin), sr, 0, 0);
        y[margin..margin + n].to_vec()
    }

    fn comb_tone_spectrum(hz: f64, sr: u32, bands: CombBands) -> Spectrum {
        Spectrum::of(&comb_tone(hz, sr, bands, sr as usize / 25), sr)
    }

    #[test]
    fn comb_has_no_dead_spots() {
        // Every 0.25 kHz from 17 kHz to 1 kHz below Nyquist: the note between
        // 1 and 12 kHz is within 6 dB of the mid-band level, which is that of
        // the single-carrier heterodyne (-6 dB), it is at the expected
        // frequency, and little comes out below 1 kHz.
        for sr in COMB_RATES {
            let nyquist = sr as f64 / 2.0;
            let bands = comb(16_000.0, nyquist, sr);
            let (mut quietest, mut loudest, mut low) = (0.0f64, -99.0f64, -99.0f64);
            let mut hz = 17_000.0;
            while hz <= nyquist - 1_000.0 {
                let s = comb_tone_spectrum(hz, sr, bands);
                let level = s.db(1_000.0, 12_000.0);
                quietest = quietest.min(level);
                loudest = loudest.max(level);
                low = low.max(s.db(0.0, 900.0));
                let note = bands.heard_hz(hz).unwrap();
                let at_note = s.db(note - 100.0, note + 100.0);
                assert!(
                    at_note > -12.5,
                    "{sr} Hz, {hz} Hz at {note} Hz: {at_note:.1} dB"
                );
                // Above the range bats mostly use, fewer tones keep the test
                // quick. 1.75 kHz steps still fall on every part of a band.
                hz += if hz < 80_000.0 { 250.0 } else { 1_750.0 };
            }
            println!("{sr} Hz: {quietest:.1} to {loudest:.1} dB, below 0.9 kHz {low:.1} dB");
            assert!(quietest > -12.5 && loudest < -5.5);
            assert!(low < -50.0, "{sr} Hz: {low:.1} dB below 0.9 kHz");
        }
    }

    #[test]
    fn carriers_have_the_dead_spots_the_comb_avoids() {
        // A call at a carrier is not heard above 900 Hz in the old comb.
        let sr = 192_000;
        let x = tone(61_000.0, sr, sr as usize / 100 * 12);
        let y = heterodyne_comb_mix(&x, sr, &[31_000.0, 61_000.0, 91_000.0], 15_000.0, 0);
        assert!(Spectrum::of(&y, sr).db(900.0, 12_000.0) < -40.0);
    }

    #[test]
    fn comb_is_as_loud_as_one_carrier() {
        let sr = 384_000;
        let n = sr as usize / 8;
        let bands = comb(16_000.0, 192_000.0, sr);
        for centre in [20_500.0, 60_500.0, 180_500.0] {
            let y = peak_db(&comb_tone(centre, sr, bands, n));
            let x = tone(centre, sr, n);
            let single = peak_db(&heterodyne_mix(&x, sr, centre - 5_500.0, 15_000.0)[n / 2..]);
            assert!(
                (y - single).abs() < 0.2,
                "{centre} Hz: {y:.2}, {single:.2} dB"
            );
        }
    }

    #[test]
    fn the_second_note_is_only_near_the_band_edge() {
        let sr = 384_000;
        let bands = comb(16_000.0, 192_000.0, sr);
        // The bands meet at 56.5 kHz. (Hz above that, second note is weaker by)
        for (above, lo_db, hi_db) in [
            (0.0, -0.5, 0.5),
            (200.0, 10.0, 20.0),
            (450.0, 45.0, 200.0),
            (2_000.0, 45.0, 200.0),
        ] {
            let s = comb_tone_spectrum(56_500.0 + above, sr, bands);
            let first = 1_500.0 + above;
            let second = first + 8_000.0;
            let weaker = s.db(first - 100.0, first + 100.0) - s.db(second - 100.0, second + 100.0);
            println!("{above} Hz above the edge: second note {weaker:.1} dB weaker");
            assert!(
                (lo_db..hi_db).contains(&weaker),
                "{above} Hz: {weaker:.1} dB"
            );
        }
    }

    /// White noise, the same on every run.
    fn noise(n: usize) -> Vec<f32> {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 40) as f32 / (1u64 << 23) as f32 - 1.0
            })
            .collect()
    }

    fn rms_db(y: &[f32]) -> f64 {
        10.0 * (y.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / y.len() as f64).log10()
    }

    #[test]
    fn comb_noise_grows_with_the_range_covered() {
        // One band hears 8 kHz of noise. A single carrier with a 5 kHz cutoff
        // hears 10 kHz, so it is 1 dB noisier, and K bands add 10 log K.
        let sr = 192_000;
        let x = noise(sr as usize * 2);
        let tuned = rms_db(&heterodyne_mix(&x, sr, 50_000.0, 5_000.0)[10_000..]);
        for (lo, hi, count) in [
            (48_500.0, 56_500.0, 1),
            (16_500.0, 80_500.0, 8),
            (16_500.0, 96_000.0, 10),
        ] {
            let bands = comb(lo, hi, sr);
            assert_eq!(bands.count, count);
            let more = rms_db(&bands.moves().process(&x, sr, 0, 0)[10_000..]) - tuned;
            println!("{count} bands: noise {more:+.1} dB against one carrier with a 5 kHz cutoff");
            let expected = 10.0 * (count as f64 * 0.8).log10();
            assert!((more - expected).abs() < 1.0, "{count} bands: {more:.1} dB");
        }
    }

    #[test]
    fn a_click_is_not_as_loud_as_all_bands_together() {
        let sr = 384_000;
        let mut x = vec![0.0f32; 40_000];
        x[20_000] = 1.0;
        let loudest = |bands: CombBands| {
            let y = bands.moves().process(&x, sr, 0, 0);
            y.iter().fold(0.0f32, |p, v| p.max(v.abs()))
        };
        let one = loudest(comb(48_500.0, 56_500.0, sr));
        let all = loudest(comb(16_500.0, 192_000.0, sr));
        assert!(all < 8.0 * one, "22 bands: {:.1} times one", all / one);
    }

    #[test]
    fn left_to_right_puts_low_calls_left_and_high_calls_right() {
        let sr = 192_000;
        let tuning = CombTuning {
            left_to_right: true,
            ..Default::default()
        };
        let bands = CombBands::covering(16_500.0, 80_500.0, sr, tuning).unwrap();
        let sides = |hz: f64| {
            let x = tone(hz, sr, 40_000);
            [0, 1].map(|side| {
                let y = bands.moves().process(&x, sr, 0, side);
                rms_db(&y[10_000..30_000])
            })
        };
        let [left, right] = sides(20_500.0);
        assert!(left > right + 40.0, "20.5 kHz: {left:.1}, {right:.1} dB");
        let [left, right] = sides(76_500.0);
        assert!(right > left + 40.0, "76.5 kHz: {left:.1}, {right:.1} dB");
        // In between, and as much power as with one output.
        let [left, right] = sides(44_500.0);
        assert!((left - right).abs() < 3.0 && left > right);
        let both = 10.0 * (10f64.powf(left / 10.0) + 10f64.powf(right / 10.0)).log10();
        let mono = rms_db(&tone(44_500.0, sr, 40_000)) - 6.0 + 3.0;
        assert!((both - mono).abs() < 0.3, "{both:.1} against {mono:.1} dB");
        // One band alone is in the middle.
        let one = CombBands::covering(48_500.0, 56_500.0, sr, tuning).unwrap();
        let gain = one.moves().moves[0].gain;
        assert!((gain[0] - 0.5).abs() < 1e-6 && (gain[1] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn stacked_bands_are_heard_one_above_the_other() {
        let sr = 384_000;
        let tuning = CombTuning {
            step_hz: 2_000.0,
            ..Default::default()
        };
        let bands = CombBands::covering(16_500.0, 40_500.0, sr, tuning).unwrap();
        assert_eq!(bands.heard_range_hz(), (1_500.0, 13_500.0));
        assert_eq!(bands.heard_hz(18_500.0), Some(3_500.0));
        assert_eq!(bands.heard_hz(26_500.0), Some(5_500.0));
        assert_eq!(bands.heard_hz(34_500.0), Some(7_500.0));
        for hz in [18_500.0, 26_500.0, 34_500.0] {
            let note = bands.heard_hz(hz).unwrap();
            let at = comb_tone_spectrum(hz, sr, bands).db(note - 100.0, note + 100.0);
            assert!((at + 6.0).abs() < 0.3, "{hz} Hz at {note} Hz: {at:.1} dB");
        }
        // A whole width apart, the bands are side by side: everything is
        // moved down by the same amount.
        let side_by_side = CombTuning {
            step_hz: 8_000.0,
            ..Default::default()
        };
        let bands = CombBands::covering(16_500.0, 40_500.0, sr, side_by_side).unwrap();
        for hz in [17_000.0, 26_000.0, 40_000.0] {
            assert_eq!(bands.heard_hz(hz), Some(hz - 15_000.0));
        }
    }

    #[test]
    fn classic_comb_pieces_join_without_a_jump() {
        // 44 321 Hz does not complete whole cycles in a chunk.
        let sr = 192_000;
        let x = tone(47_000.0, sr, 110_000);
        let carriers = [44_321.0, 74_321.0];
        let whole = heterodyne_comb_mix(&x, sr, &carriers, 15_000.0, 0);
        let start = 96_000 - 4_096;
        let chunk = heterodyne_comb_mix(&x[start..], sr, &carriers, 15_000.0, start as u64);
        let worst = whole[96_000..]
            .iter()
            .zip(&chunk[4_096..])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1e-4, "largest difference {worst}");
    }

    #[test]
    fn comb_bands_cover_the_range_asked_for() {
        let edges = |lo: f64, hi: f64, sr: u32| {
            CombBands::covering(lo, hi, sr, CombTuning::default())
                .map(|b| b.edges_hz().collect::<Vec<_>>())
                .unwrap_or_default()
        };
        // The design's range: 8 carriers from 15 to 71 kHz.
        let e = edges(16_000.0, 80_000.0, 192_000);
        assert_eq!((e[0].0, e[e.len() - 1].1, e.len()), (16_500.0, 80_500.0, 8));
        // Only as far as the recording goes.
        let e = edges(16_000.0, 192_000.0, 96_000);
        assert_eq!((e[0].0, e[e.len() - 1].1), (16_500.0, 48_500.0));
        // 500 kHz: the last band has 1.5 kHz below Nyquist.
        let e = edges(16_000.0, 250_000.0, 500_000);
        assert_eq!(e[e.len() - 1].0, 248_500.0);
        // A range inside two bands, and one under 1 kHz wide on an edge.
        assert_eq!(
            edges(45_000.0, 55_000.0, 384_000),
            [(40_500.0, 48_500.0), (48_500.0, 56_500.0)]
        );
        assert_eq!(
            edges(48_400.0, 48_700.0, 384_000),
            [(40_500.0, 48_500.0), (48_500.0, 56_500.0)]
        );
        // A range from below 15.5 kHz gets the band below the usual lowest.
        assert_eq!(
            edges(10_000.0, 20_000.0, 48_000),
            [(8_500.0, 16_500.0), (16_500.0, 24_500.0)]
        );
        // Nothing to play: too low, above the recording, empty, or the
        // output would not fit the sample rate.
        assert!(edges(0.0, 8_000.0, 384_000).is_empty());
        assert!(edges(50_000.0, 60_000.0, 96_000).is_empty());
        assert!(edges(40_000.0, 40_000.0, 384_000).is_empty());
        assert!(edges(f64::NAN, 40_000.0, 384_000).is_empty());
        assert!(edges(0.0, 8_000.0, 16_000).is_empty());
        assert!(edges(0.0, 100.0, 0).is_empty());
    }

    #[test]
    fn comb_tuning_moves_the_bands() {
        let tuning = CombTuning {
            width_hz: 5_000.0,
            edge_hz: 22_000.0,
            heard_lo_hz: 1_000.0,
            ..Default::default()
        };
        // Bands begin at 22 kHz and every 5 kHz from it.
        let bands = CombBands::covering(20_000.0, 40_000.0, 384_000, tuning).unwrap();
        let edges: Vec<_> = bands.edges_hz().map(|e| e.0).collect();
        assert_eq!(edges, [17_000.0, 22_000.0, 27_000.0, 32_000.0, 37_000.0]);
        assert_eq!(bands.heard_hz(23_000.0), Some(2_000.0));
        assert_eq!(bands.heard_range_hz(), (1_000.0, 6_000.0));
        // Values outside their ranges.
        let odd = CombTuning {
            width_hz: 1e9,
            edge_hz: -500.0,
            heard_lo_hz: f64::NAN,
            step_hz: -3.0,
            left_to_right: true,
        }
        .in_range();
        assert_eq!(odd.width_hz, 20_000.0);
        assert_eq!(odd.edge_hz, 19_500.0);
        assert_eq!((odd.heard_lo_hz, odd.step_hz), (1_500.0, 0.0));
    }

    #[test]
    fn comb_heard_frequency() {
        let bands = comb(16_000.0, 80_000.0, 192_000);
        assert_eq!(bands.heard_hz(45_000.0), Some(6_000.0));
        assert_eq!(bands.heard_hz(24_500.0), Some(1_500.0));
        assert_eq!(bands.heard_hz(10_000.0), None);
        assert_eq!(bands.heard_hz(90_000.0), None);
    }

    /// Time per second of audio at 384 kHz, the comb against 1 to 5 carriers.
    /// `cargo test -p oversample-core --release comb_speed -- --ignored --nocapture`
    #[test]
    #[ignore = "prints timings"]
    fn comb_speed() {
        let sr = 384_000;
        let x = noise(96_000 + 4_096);
        let ms_per_second = |f: &dyn Fn() -> Vec<f32>| {
            let mut best = f64::MAX;
            for _ in 0..20 {
                let t = std::time::Instant::now();
                std::hint::black_box(f());
                best = best.min(t.elapsed().as_secs_f64());
            }
            best * 1e3 * sr as f64 / x.len() as f64
        };
        for count in [1, 3, 5] {
            let carriers: Vec<f64> = (0..count).map(|i| 31_000.0 + i as f64 * 30_000.0).collect();
            let ms = ms_per_second(&|| heterodyne_comb_mix(&x, sr, &carriers, 15_000.0, 0));
            println!("{count} carriers: {ms:.1} ms per second of audio");
        }
        for hi in [80_000.0, 192_000.0] {
            let moves = comb(16_000.0, hi, sr).moves();
            let ms = ms_per_second(&|| moves.process(&x, sr, 91_904, 0));
            println!(
                "Comb, {} bands: {ms:.1} ms per second of audio",
                moves.moves.len()
            );
        }
    }
}
