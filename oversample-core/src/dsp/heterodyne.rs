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
/// cutoff, so parts of the range are hard to hear. [`SsbComb`] is the comb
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

/// Distance between the carriers of [`SsbComb`], and the width of the band
/// heard through each.
pub const SSB_SPACING_HZ: f64 = 8_000.0;

/// The frequencies [`SsbComb`] gives out: each band of the recording is heard
/// from 1.5 to 9.5 kHz.
pub const SSB_HEARD_HZ: (f64, f64) = (1_500.0, 9_500.0);

/// The lowest band starts here (its carrier is at 7 kHz). The next ones start
/// at 16.5, 24.5, ... kHz.
const SSB_LOWEST_BAND_HZ: u32 = 8_500;

/// A band is used when more than this much of the wanted range is in it. The
/// neighbouring band hears the rest, at most 13 dB quieter. Each band adds
/// noise, and 16 kHz, where HFR starts by default, is 500 Hz below a band.
const SSB_MIN_OVERLAP_HZ: f64 = 500.0;

/// The bands [`SsbComb`] hears. They are 8 kHz wide and always start at the
/// same frequencies (8.5, 16.5, 24.5, ... kHz), so a call has the same pitch
/// whichever part of the range is covered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SsbBands {
    first: u32,
    count: u32,
}

impl SsbBands {
    /// The bands that cover `lo_hz` to `hi_hz` of a recording at
    /// `sample_rate`. None when the comb can't play any of it: the range is
    /// empty, below 9 kHz or in the last 4 kHz below Nyquist, or the sample
    /// rate is too low for the output (9.5 kHz).
    pub fn covering(lo_hz: f64, hi_hz: f64, sample_rate: u32) -> Option<Self> {
        let nyquist = sample_rate as f64 / 2.0;
        if nyquist < SSB_HEARD_HZ.1 {
            return None;
        }
        let hi = hi_hz.min(nyquist);
        // False for a NaN edge too.
        if !(hi > lo_hz) {
            return None;
        }
        // Position in bands above the lowest one.
        let at = |hz: f64| (hz - SSB_LOWEST_BAND_HZ as f64) / SSB_SPACING_HZ;
        let narrow = hi - lo_hz <= 2.0 * SSB_MIN_OVERLAP_HZ;
        let trim = if narrow { 0.0 } else { SSB_MIN_OVERLAP_HZ };
        let first = at(lo_hz + trim).floor().max(0.0) as u32;
        // One past the last band: a band starting at `hi - trim` is not used.
        let end = at(hi - trim).ceil().max(0.0) as u32;
        // A band with its middle at or above Nyquist is left out. It would
        // give calls in the band below it a second note, from their mirror
        // image above Nyquist.
        let last_middle = at(nyquist - SSB_SPACING_HZ / 2.0);
        let end = end.min(last_middle.ceil().max(0.0) as u32);
        (end > first).then(|| Self {
            first,
            count: end - first,
        })
    }

    /// Low and high edge of each band in the recording, lowest first.
    pub fn edges_hz(self) -> impl Iterator<Item = (f64, f64)> {
        (self.first..self.first + self.count).map(|i| {
            let lo = SSB_LOWEST_BAND_HZ as f64 + i as f64 * SSB_SPACING_HZ;
            (lo, lo + SSB_SPACING_HZ)
        })
    }

    /// The frequency `hz` of the recording is heard at. None outside the
    /// bands.
    pub fn heard_hz(self, hz: f64) -> Option<f64> {
        self.edges_hz()
            .find(|&(lo, hi)| (lo..hi).contains(&hz))
            .map(|(lo, _)| hz - lo + SSB_HEARD_HZ.0)
    }

    /// Middle of each band, lowest first. Whole numbers of 500 Hz.
    fn centres_hz(self) -> impl Iterator<Item = u64> {
        let half = SSB_SPACING_HZ as u64 / 2;
        self.edges_hz().map(move |(lo, _)| lo as u64 + half)
    }
}

/// Middle of the frequencies heard, 5.5 kHz.
const SSB_HEARD_CENTRE_HZ: u64 = 5_500;

/// Every oscillator frequency is a multiple of this, so together they repeat
/// every `sample_rate / gcd(sample_rate, 500)` samples.
const SSB_GRID_HZ: u64 = 500;

/// Longest oscillator table. All usual sample rates repeat sooner (768 samples
/// at 384 kHz). At other rates the table is computed again as it is used up.
const SSB_TABLE_LEN: usize = 4_096;

/// What one sample is multiplied by.
#[derive(Clone, Copy, Debug, Default)]
struct SsbOsc {
    /// Sum of the carriers: cosine and minus sine.
    down: [f32; 2],
    /// Cosine and sine of the 5.5 kHz shift after the low-pass.
    up: [f32; 2],
}

/// Heterodyne comb without dead spots: carriers 8 kHz apart (15, 23, 31, ...
/// kHz), each with only the calls 1.5 to 9.5 kHz above it. Every call comes
/// out between 1.5 and 9.5 kHz. Where two bands meet, each is 6 dB down and a
/// call is heard as two notes 8 kHz apart.
///
/// Computed with Weaver's method: mix with oscillators at the middles of the
/// bands, low-pass the real and imaginary parts at half the band's width, and
/// shift the result up by 5.5 kHz. The low-pass is the same for all bands, so
/// the number of bands costs almost nothing.
///
/// A steady tone in the middle of a band is as loud as through
/// [`heterodyne_mix`] (half its input amplitude).
///
/// The highest band can reach past Nyquist by up to 4 kHz. Calls less than
/// that far below Nyquist are heard as two notes: at 250 kHz the highest band
/// is 120.5 to 128.5 kHz, so this happens from 121.5 to 125 kHz.
///
/// Keeps its state between calls, for live audio. For a recording read in
/// pieces, [`SsbComb::new`] takes the position of the first sample.
#[derive(Clone, Debug)]
pub struct SsbComb {
    sample_rate: u32,
    bands: SsbBands,
    /// Position in the recording of the next sample.
    pos: u64,
    table: Vec<SsbOsc>,
    /// Position in the recording (or in the period) of `table[0]`.
    table_start: u64,
    /// The table is one whole period.
    periodic: bool,
    /// Low-pass of the real and of the imaginary part.
    lp: [Butterworth; 2],
}

impl SsbComb {
    pub fn new(sample_rate: u32, bands: SsbBands, start_sample: u64) -> Self {
        let rate = u64::from(sample_rate.max(1));
        let period = rate / gcd(rate, SSB_GRID_HZ);
        let periodic = period <= SSB_TABLE_LEN as u64;
        let len = if periodic {
            period as usize
        } else {
            SSB_TABLE_LEN
        };
        // 6 dB down at the band's edge, where the next band takes over.
        let half_width = SSB_SPACING_HZ / 2.0;
        let cutoff = half_width / 3f64.powf(1.0 / (2 * HET_LP_ORDER) as f64);
        let lp = Butterworth::lowpass(
            HET_LP_ORDER,
            sample_rate as f32,
            safe_lp_cutoff(cutoff, sample_rate),
        );
        let mut comb = Self {
            sample_rate,
            bands,
            pos: start_sample,
            table: vec![SsbOsc::default(); len],
            table_start: 0,
            periodic,
            lp: [lp.clone(), lp],
        };
        comb.fill_table(if periodic { 0 } else { start_sample });
        comb
    }

    /// Change the bands or the sample rate between two pieces of live audio.
    /// Does nothing when they are the same. New bands keep the filter's
    /// memory, so the output has no step. The carriers' phases do change, so a
    /// steady note can be up to 4 dB louder for a moment.
    pub fn retune(&mut self, sample_rate: u32, bands: SsbBands) {
        if self.sample_rate != sample_rate {
            *self = Self::new(sample_rate, bands, 0);
        } else if self.bands != bands {
            self.bands = bands;
            self.fill_table(if self.periodic { 0 } else { self.pos });
        }
    }

    /// Compute the oscillators from position `start`.
    fn fill_table(&mut self, start: u64) {
        let rate = u64::from(self.sample_rate.max(1));
        // Oscillator at `hz`, as (cosine, sine), from position `start` with
        // `phase` added. The start is exact at any position, and the table is
        // short enough for the rotation to stay exact too.
        let osc = |hz: u64, phase: f64| {
            let tau = std::f64::consts::TAU;
            let at_start = (hz * (start % rate)) % rate;
            let (mut s, mut c) = (tau * at_start as f64 / rate as f64 + phase).sin_cos();
            let (ds, dc) = (tau * hz as f64 / rate as f64).sin_cos();
            move || {
                let now = (c, s);
                (c, s) = (c * dc - s * ds, s * dc + c * ds);
                now
            }
        };
        self.table_start = start;
        let mut up = osc(SSB_HEARD_CENTRE_HZ, 0.0);
        for t in &mut self.table {
            let (c, s) = up();
            *t = SsbOsc {
                down: [0.0; 2],
                up: [c as f32, s as f32],
            };
        }
        // With equal start phases the carriers would all peak together, many
        // times a second, and a click there would be louder. These phases
        // keep the sum near the square root of the number of carriers.
        let count = self.bands.count as f64;
        for (k, hz) in self.bands.centres_hz().enumerate() {
            let mut carrier = osc(hz, PI * (k * k) as f64 / count);
            for t in &mut self.table {
                let (c, s) = carrier();
                t.down[0] += c as f32;
                t.down[1] -= s as f32;
            }
        }
    }

    /// Process the next `input` samples into `output` (same length).
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        debug_assert_eq!(input.len(), output.len());
        let len = self.table.len() as u64;
        let mut done = 0;
        while done < input.len() {
            let offset = if self.periodic {
                self.pos % len
            } else {
                if self.pos >= self.table_start + len {
                    self.fill_table(self.pos);
                }
                self.pos - self.table_start
            } as usize;
            let n = (input.len() - done).min(self.table.len() - offset);
            let [lp_re, lp_im] = &mut self.lp;
            for ((&x, y), osc) in input[done..done + n]
                .iter()
                .zip(&mut output[done..done + n])
                .zip(&self.table[offset..offset + n])
            {
                let re = lp_re.process(x * osc.down[0]);
                let im = lp_im.process(x * osc.down[1]);
                *y = re * osc.up[0] - im * osc.up[1];
            }
            self.pos += n as u64;
            done += n;
        }
    }
}

/// Run [`SsbComb`] over a piece of a recording that starts at `start_sample`.
pub fn ssb_comb_mix(
    samples: &[f32],
    sample_rate: u32,
    bands: SsbBands,
    start_sample: u64,
) -> Vec<f32> {
    let mut out = vec![0.0; samples.len()];
    SsbComb::new(sample_rate, bands, start_sample).process(samples, &mut out);
    out
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Sample rates of recordings and live input, one of them odd enough
    /// that the oscillator table is not one period.
    const SSB_RATES: [u32; 7] = [96_000, 192_000, 250_000, 312_500, 383_987, 384_000, 500_000];

    fn ssb_tone_spectrum(hz: f64, sr: u32, bands: SsbBands) -> Spectrum {
        let x = tone(hz, sr, sr as usize / 100 * 5);
        Spectrum::of(&ssb_comb_mix(&x, sr, bands, 0), sr)
    }

    #[test]
    fn ssb_comb_has_no_dead_spots() {
        // Every 0.25 kHz from 17 kHz to 4.5 kHz below Nyquist: the note
        // between 1 and 12 kHz is within 6 dB of the mid-band level, which is
        // that of the single-carrier heterodyne (-6 dB), it is at the
        // expected frequency, and little comes out below 1 kHz.
        for sr in SSB_RATES {
            let nyquist = sr as f64 / 2.0;
            let bands = SsbBands::covering(16_000.0, nyquist, sr).unwrap();
            let (mut quietest, mut loudest, mut low) = (0.0f64, -99.0f64, -99.0f64);
            let mut hz = 17_000.0;
            while hz <= nyquist - 4_500.0 {
                let s = ssb_tone_spectrum(hz, sr, bands);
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
            assert!(quietest > -12.0 && loudest < -5.5);
            assert!(low < -18.0, "{sr} Hz: {low:.1} dB below 0.9 kHz");
        }
    }

    #[test]
    fn classic_comb_has_the_dead_spots_the_ssb_comb_avoids() {
        // A call at a carrier is not heard above 900 Hz in the old comb.
        let sr = 192_000;
        let x = tone(61_000.0, sr, sr as usize / 100 * 12);
        let y = heterodyne_comb_mix(&x, sr, &[31_000.0, 61_000.0, 91_000.0], 15_000.0, 0);
        assert!(Spectrum::of(&y, sr).db(900.0, 12_000.0) < -40.0);
    }

    #[test]
    fn ssb_comb_mid_band_is_as_loud_as_one_carrier() {
        let sr = 384_000;
        let n = sr as usize / 8;
        let bands = SsbBands::covering(16_000.0, 192_000.0, sr).unwrap();
        for centre in [20_500.0, 60_500.0, 180_500.0] {
            let x = tone(centre, sr, n);
            let comb = peak_db(&ssb_comb_mix(&x, sr, bands, 0)[n / 2..]);
            let single = peak_db(&heterodyne_mix(&x, sr, centre - 5_500.0, 15_000.0)[n / 2..]);
            assert!(
                (comb - single).abs() < 0.2,
                "{centre} Hz: {comb:.2}, {single:.2} dB"
            );
        }
    }

    #[test]
    fn ssb_comb_second_note_falls_away_from_the_band_edge() {
        let sr = 384_000;
        let bands = SsbBands::covering(16_000.0, 192_000.0, sr).unwrap();
        // The bands meet at 56.5 kHz. (Hz above that, second note is weaker by)
        for (above, lo_db, hi_db) in [
            (0.0, -0.5, 0.5),
            (500.0, 10.0, 13.5),
            (1_000.0, 18.0, 22.0),
            (2_000.0, 31.0, 36.0),
        ] {
            let s = ssb_tone_spectrum(56_500.0 + above, sr, bands);
            let first = 1_500.0 + above;
            let second = first + SSB_SPACING_HZ;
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
    fn ssb_comb_noise_grows_with_the_range_covered() {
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
            let bands = SsbBands::covering(lo, hi, sr).unwrap();
            assert_eq!(bands.count, count);
            let more = rms_db(&ssb_comb_mix(&x, sr, bands, 0)[10_000..]) - tuned;
            println!("{count} bands: noise {more:+.1} dB against one carrier with a 5 kHz cutoff");
            let expected = 10.0 * (count as f64 * 0.8).log10();
            assert!((more - expected).abs() < 1.0, "{count} bands: {more:.1} dB");
        }
    }

    #[test]
    fn ssb_comb_pieces_join_without_a_jump() {
        for sr in SSB_RATES {
            let bands = SsbBands::covering(16_000.0, sr as f64 / 2.0, sr).unwrap();
            let x = tone(35_300.0, sr, 110_000);
            let whole = ssb_comb_mix(&x, sr, bands, 0);
            // Live audio: buffers of uneven length through one processor.
            let mut live = vec![0.0; x.len()];
            let mut comb = SsbComb::new(sr, bands, 0);
            let mut at = 0;
            for len in [1, 127, 4_096, 4_097, 333].into_iter().cycle() {
                let end = (at + len).min(x.len());
                comb.process(&x[at..end], &mut live[at..end]);
                at = end;
                if at == x.len() {
                    break;
                }
            }
            assert_eq!(whole, live, "{sr} Hz");
            // Playback: a new processor for each chunk, with 4096 samples
            // before the part that is kept.
            let start = 96_000 - 4_096;
            let chunk = ssb_comb_mix(&x[start..], sr, bands, start as u64);
            let worst = whole[96_000..]
                .iter()
                .zip(&chunk[4_096..])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "{sr} Hz: largest difference {worst}");
        }
    }

    #[test]
    fn ssb_comb_retunes_between_live_buffers() {
        let sr = 384_000;
        let wide = SsbBands::covering(16_000.0, 100_000.0, sr).unwrap();
        let narrow = SsbBands::covering(40_000.0, 60_000.0, sr).unwrap();
        let x = tone(52_500.0, sr, sr as usize / 10);
        let mut comb = SsbComb::new(sr, wide, 0);
        let mut y = vec![0.0; x.len()];
        let half = x.len() / 2;
        comb.process(&x[..half], &mut y[..half]);
        comb.retune(sr, narrow);
        comb.process(&x[half..], &mut y[half..]);
        // At the change the 5.5 kHz note is at most 4 dB louder, and has no
        // step: it never changes twice as fast as a steady note does.
        assert!(peak_db(&y[half..]) < -2.0);
        let steepest = y[half - 200..half + 2_000]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs() as f64)
            .fold(0.0, f64::max);
        let steady = 0.5 * std::f64::consts::TAU * 5_500.0 / sr as f64;
        assert!(steepest < 2.0 * steady, "{steepest} against {steady}");
        assert!((peak_db(&y[x.len() - 5_000..]) + 6.0).abs() < 0.2);
        // Another sample rate starts again.
        let low = SsbBands::covering(40_000.0, 48_000.0, 96_000).unwrap();
        comb.retune(96_000, low);
        let x = tone(44_500.0, 96_000, 9_600);
        let mut y = vec![0.0; x.len()];
        comb.process(&x, &mut y);
        assert!((peak_db(&y[4_800..]) + 6.0).abs() < 0.2);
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
    fn ssb_comb_stays_exact_far_into_a_recording() {
        // 24 hours into a 384 kHz recording, and at an odd sample rate.
        for sr in [384_000, 383_987] {
            let bands = SsbBands::covering(16_000.0, 100_000.0, sr).unwrap();
            let x = tone(60_500.0, sr, sr as usize / 8);
            let start = 86_400 * sr as u64 + 12_345;
            let y = ssb_comb_mix(&x, sr, bands, start);
            let db = peak_db(&y[y.len() / 2..]);
            assert!((db + 6.0).abs() < 0.2, "{sr} Hz: {db:.2} dB");
        }
    }

    #[test]
    fn ssb_bands_cover_the_range_asked_for() {
        let edges = |lo: f64, hi: f64, sr: u32| {
            SsbBands::covering(lo, hi, sr)
                .map(|b| b.edges_hz().collect::<Vec<_>>())
                .unwrap_or_default()
        };
        // The design's range: 8 carriers from 15 to 71 kHz.
        let e = edges(16_000.0, 80_000.0, 192_000);
        assert_eq!((e[0].0, e[e.len() - 1].1, e.len()), (16_500.0, 80_500.0, 8));
        // Only as far as the recording goes.
        let e = edges(16_000.0, 192_000.0, 96_000);
        assert_eq!((e[0].0, e[e.len() - 1].1), (16_500.0, 48_500.0));
        // 500 kHz: the band from 248.5 kHz is mostly above Nyquist.
        let e = edges(16_000.0, 250_000.0, 500_000);
        assert_eq!(e[e.len() - 1].1, 248_500.0);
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
    fn ssb_heard_frequency() {
        let bands = SsbBands::covering(16_000.0, 80_000.0, 192_000).unwrap();
        assert_eq!(bands.heard_hz(45_000.0), Some(6_000.0));
        assert_eq!(bands.heard_hz(24_500.0), Some(1_500.0));
        assert_eq!(bands.heard_hz(10_000.0), None);
        assert_eq!(bands.heard_hz(90_000.0), None);
    }

    /// Time per second of audio at 384 kHz, the new comb against the old.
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
            println!("{count} carriers (old comb): {ms:.1} ms per second of audio");
        }
        for hi in [80_000.0, 192_000.0] {
            let bands = SsbBands::covering(16_000.0, hi, sr).unwrap();
            let ms = ms_per_second(&|| ssb_comb_mix(&x, sr, bands, 91_904));
            println!(
                "SsbComb, {} carriers: {ms:.1} ms per second of audio",
                bands.count
            );
        }
    }
}
