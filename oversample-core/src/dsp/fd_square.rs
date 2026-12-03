//! Frequency division as a square wave, as a frequency-division (FD) bat
//! detector outputs it.
//!
//! [`zc_divide`](crate::dsp::zc_divide::zc_divide) makes one short click
//! every N cycles. An FD detector instead turns the call into a square wave
//! and divides its frequency by N with a counter, so its output is a square
//! wave at the call's frequency divided by N: a 40 kHz call divided by 10
//! comes out as a 4 kHz square wave.
//!
//! # What this module does
//!
//! 1. Band-pass the input: a 4th-order Butterworth high-pass at
//!    [`FdSquareParams::band_lo_hz`] (15 kHz by default) and a 4th-order
//!    low-pass at [`FdSquareParams::band_hi_hz`] (120 kHz by default, left
//!    out when it is above 90% of the Nyquist frequency).
//! 2. Measure the envelope of the band-passed signal: a one-pole low-pass on
//!    its absolute value, with the time constant
//!    [`FdSquareParams::envelope_ms`] (0.3 ms by default), scaled by π/2 so
//!    a sine of peak A reads A.
//! 3. Open the output when the envelope rises above
//!    [`FdSquareParams::threshold`] and close it when the envelope falls
//!    below half the threshold. While the output is closed, the output is 0
//!    and the counter does not count, so noise below the threshold does not
//!    change the divider.
//! 4. A comparator with hysteresis (a Schmitt trigger) changes state when the
//!    band-passed signal rises above +h or falls below -h. h is the larger of
//!    half the threshold and 15% of the envelope, so noise riding on a call
//!    does not add transitions.
//! 5. The output square wave changes sign every N comparator transitions.
//!    Two transitions make one input cycle, so the output period is N input
//!    cycles and the duty cycle is 50% for every N. The count carries on
//!    from one call to the next, as a hardware counter's does.
//! 6. The square wave's peak is the envelope ([`FdLevel::FollowInput`]) or a
//!    fixed level ([`FdLevel::Constant`]). When the output opens or closes,
//!    its level ramps over 0.1 ms.
//! 7. Each edge of the square wave is placed between samples where the
//!    comparator's threshold was crossed, with a two-sample polyBLEP
//!    correction, so the edges alias less into the audio band when the
//!    caller resamples. How much less is not measured.
//!
//! The output is at the input's sample rate. The caller resamples it to an
//! audio rate (a real detector's output socket is recorded at 44.1 or
//! 48 kHz, for example).
//!
//! # What device documentation says, and what it does not
//!
//! Checked on 2026-12-03:
//!
//! - FD detectors convert the call to a square wave and divide it by 10 with
//!   a counter. Some fully digital detectors synthesise a sine wave instead.
//!   Source: Wikipedia, "Bat detector", which is marked as needing more
//!   citations. A figure there shows division by 16.
//! - The Batbox Duet divides by 10, measures the call's amplitude before the
//!   division and restores it at the output, and listens from 17 to 120 kHz
//!   (Duet manual, pages 2 and 3). [`FdLevel::FollowInput`] imitates this.
//!   Wikipedia says some other FD detectors output a constant level, so
//!   noise and calls come out equally loud: [`FdLevel::Constant`].
//! - Anabat's zero-crossing analysis follows only the loudest component of
//!   the sound, so it shows one harmonic at a time (Chris Corben's
//!   harmonics page). The comparator here does the same, because the
//!   loudest component sets the zero crossings.
//! - Wikipedia says the square wave's harmonics are filtered out "where
//!   possible". No filter is applied here, because no source gives a cutoff.
//!   The caller can low-pass the output.
//! - The research report in batchi-extras/recording-method cites the
//!   Pettersson D230 (divides by 10) and the Batbox Baton (divides by 10 and
//!   keeps the loudness). Those pages could not be fetched again to check.
//!
//! Not found in any documentation, so these parts are my own choices:
//!
//! - the envelope time constant (0.3 ms) and how the level is measured;
//! - whether real detectors have a threshold with hysteresis, and at what
//!   level; whether noise between calls changes the divider at high
//!   sensitivity (lower [`FdSquareParams::threshold`] to get that);
//! - what the output does between calls. Here it is 0. A hardware counter
//!   holds its last state, and a coupling capacitor would turn that held
//!   level into a step that decays, which is not modelled;
//! - the 0.1 ms ramp when the output opens and closes;
//! - whether the counter counts both comparator transitions or only rising
//!   ones (the same for even N; for odd N, counting only rising transitions
//!   gives a duty cycle other than 50%);
//! - the default band's top (120 kHz, from the Duet) and bottom (15 kHz,
//!   the app's default bat band, near the Duet's 17 kHz).

use crate::dsp::filters::Butterworth;
use crate::dsp::ultrasonic::{bat_band_lo_hz, DEFAULT_LOWEST_BAT_HZ};
use std::f32::consts::PI;

/// Peak of the output square wave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FdLevel {
    /// The peak is the envelope of the band-passed input, so a steady sine of
    /// peak A gives a square wave of peak A. Like the Batbox Duet.
    FollowInput,
    /// The peak is this fixed value while the output is open, whatever the
    /// input level.
    Constant(f32),
}

/// Settings for [`fd_square_divide`] and [`FdSquareDivider`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FdSquareParams {
    /// Division ratio N: the output frequency is the input frequency divided
    /// by N. 10 by default. 0 gives silence.
    pub division: u32,
    /// High-pass cutoff before the comparator, in Hz. 15 kHz by default.
    pub band_lo_hz: f32,
    /// Low-pass cutoff before the comparator, in Hz. 120 kHz by default. No
    /// low-pass is applied when this is above 90% of the Nyquist frequency.
    pub band_hi_hz: f32,
    /// Envelope level (peak amplitude of the band-passed input, full scale
    /// 1.0) at which the output opens. The output closes at half this level.
    /// 0.002 (about -54 dBFS) by default. Use [`fd_threshold_above_noise`] to
    /// set it from a recording's noise floor.
    pub threshold: f32,
    /// Time constant of the envelope, in milliseconds. 0.3 ms by default.
    pub envelope_ms: f32,
    /// Peak of the output. [`FdLevel::FollowInput`] by default.
    pub level: FdLevel,
}

impl Default for FdSquareParams {
    fn default() -> Self {
        Self {
            division: 10,
            band_lo_hz: bat_band_lo_hz(DEFAULT_LOWEST_BAT_HZ),
            band_hi_hz: 120_000.0,
            threshold: 0.002,
            envelope_ms: 0.3,
            level: FdLevel::FollowInput,
        }
    }
}

/// The output closes when the envelope falls below this fraction of the
/// threshold.
const CLOSE_FRACTION: f32 = 0.5;

/// The comparator's hysteresis is at least this fraction of the envelope.
const COMPARATOR_FRACTION: f32 = 0.15;

/// Time for the output level to ramp up when the output opens, or down when
/// it closes.
const OPEN_RAMP_MS: f32 = 0.1;

/// Length of input used to settle the filters at the first sample's value.
const PREWARM_MS: u32 = 10;

/// Lowest threshold that [`fd_threshold_above_noise`] returns, about
/// -80 dBFS, so digital silence never opens the output.
const MIN_THRESHOLD: f32 = 1e-4;

/// Band-pass filters and envelope, shared by the divider and
/// [`fd_threshold_above_noise`].
struct FrontEnd {
    sample_rate: u32,
    highpass: Option<Butterworth>,
    lowpass: Option<Butterworth>,
    /// One-pole coefficient of the envelope.
    env_coeff: f32,
    /// Mean absolute value of the band-passed signal.
    mean_abs: f32,
    started: bool,
}

impl FrontEnd {
    fn new(sample_rate: u32, params: &FdSquareParams) -> Self {
        let sr = sample_rate as f32;
        let nyquist = sr / 2.0;
        let highpass =
            (params.band_lo_hz > 0.0).then(|| Butterworth::highpass(4, sr, params.band_lo_hz));
        let lowpass = (params.band_hi_hz < 0.9 * nyquist)
            .then(|| Butterworth::lowpass(4, sr, params.band_hi_hz));
        let tau_samples = (params.envelope_ms.max(0.001) / 1000.0 * sr).max(1.0);
        Self {
            sample_rate,
            highpass,
            lowpass,
            env_coeff: 1.0 - (-1.0 / tau_samples).exp(),
            mean_abs: 0.0,
            started: false,
        }
    }

    fn filter(&mut self, x: f32) -> f32 {
        let y = self.highpass.as_mut().map_or(x, |hp| hp.process(x));
        self.lowpass.as_mut().map_or(y, |lp| lp.process(y))
    }

    /// Filter one sample. Returns the band-passed sample and the envelope as
    /// a peak amplitude.
    ///
    /// Before the first sample, the filters run on 10 ms of that sample's
    /// value, as if the sound had been at that level before it started, so
    /// a recording with a DC offset does not begin with a loud step.
    fn step(&mut self, x: f32) -> (f32, f32) {
        if !self.started {
            self.started = true;
            for _ in 0..(self.sample_rate * PREWARM_MS / 1000).max(1) {
                self.filter(x);
            }
        }
        let y = self.filter(x);
        self.mean_abs += self.env_coeff * (y.abs() - self.mean_abs);
        // Mean of |sin| is 2/π of its peak.
        (y, self.mean_abs * PI / 2.0)
    }
}

/// True when the settings or the sample rate leave nothing to divide.
fn makes_silence(sample_rate: u32, params: &FdSquareParams) -> bool {
    params.division == 0 || sample_rate == 0 || params.band_lo_hz >= sample_rate as f32 / 2.0
}

/// A frequency-division bat detector that turns the input into a square wave
/// at the input's frequency divided by N. See the [module docs](self) for
/// how it works and what is unverified.
///
/// Feed it chunks with [`process`](Self::process) and call
/// [`finish`](Self::finish) at the end. The output of all the chunks
/// together is the same as [`fd_square_divide`] on the whole input. The
/// divider holds back one output sample (it needs the next input sample to
/// place an edge between them), so the first `process` call returns one
/// sample fewer than it was given, later calls return as many as they were
/// given, and `finish` returns the held sample.
pub struct FdSquareDivider {
    params: FdSquareParams,
    silent: bool,
    front: FrontEnd,
    /// Envelope is above the threshold: the output is open and the counter
    /// counts.
    open: bool,
    /// The comparator's state: true after the signal last rose above +h.
    comparator_high: bool,
    /// Previous band-passed sample.
    prev_x: f32,
    /// Comparator transitions since the last output edge.
    count: u32,
    /// Sign of the output square wave, +1 or -1.
    polarity: f32,
    /// Output level ramp, 0 when closed and 1 when open.
    gain: f32,
    gain_step: f32,
    /// The last output sample, not yet returned.
    pending: Option<f32>,
}

impl FdSquareDivider {
    pub fn new(sample_rate: u32, params: FdSquareParams) -> Self {
        let ramp_samples = (OPEN_RAMP_MS / 1000.0 * sample_rate as f32).max(1.0);
        Self {
            params,
            silent: makes_silence(sample_rate, &params),
            front: FrontEnd::new(sample_rate, &params),
            open: false,
            comparator_high: false,
            prev_x: 0.0,
            count: 0,
            polarity: 1.0,
            gain: 0.0,
            gain_step: 1.0 / ramp_samples,
            pending: None,
        }
    }

    /// Divide `input` and append the output to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.silent {
            out.resize(out.len() + input.len(), 0.0);
            return;
        }
        out.reserve(input.len());
        for &sample in input {
            let y = self.step(sample);
            if let Some(previous) = self.pending.replace(y) {
                out.push(previous);
            }
        }
    }

    /// Append the last output sample to `out`.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if let Some(last) = self.pending.take() {
            out.push(last);
        }
    }

    fn step(&mut self, sample: f32) -> f32 {
        let threshold = self.params.threshold;
        let close_level = threshold * CLOSE_FRACTION;
        let (x, env) = self.front.step(sample);

        if env > threshold {
            self.open = true;
        } else if env < close_level {
            self.open = false;
        }

        // Schmitt trigger: change state on passing +h going up or -h going
        // down.
        let h = close_level.max(env * COMPARATOR_FRACTION);
        let crossing_level = if self.comparator_high { -h } else { h };
        let crossed = if self.comparator_high { x < -h } else { x > h };
        // Fraction of the way from the previous sample to this one where the
        // edge falls, and the change of sign at the edge.
        let mut edge = None;
        if crossed {
            self.comparator_high = !self.comparator_high;
            if self.open {
                self.count += 1;
                if self.count >= self.params.division {
                    self.count = 0;
                    self.polarity = -self.polarity;
                    let span = x - self.prev_x;
                    let fraction = if span != 0.0 {
                        ((crossing_level - self.prev_x) / span).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    edge = Some((fraction, 2.0 * self.polarity));
                }
            }
        }
        self.prev_x = x;

        let target = if self.open { 1.0 } else { 0.0 };
        if self.gain < target {
            self.gain = (self.gain + self.gain_step).min(target);
        } else if self.gain > target {
            self.gain = (self.gain - self.gain_step).max(target);
        }

        let peak = match self.params.level {
            FdLevel::FollowInput => env,
            FdLevel::Constant(level) => level,
        } * self.gain;
        let mut y = self.polarity * peak;

        // polyBLEP: a step of height `step` at `fraction` of the way from the
        // previous sample to this one. The previous sample gets
        // +step·(1 - fraction)²/2 and this one gets -step·fraction²/2.
        if let Some((fraction, sign_change)) = edge {
            let step = sign_change * peak;
            if let Some(previous) = self.pending.as_mut() {
                *previous += step * (1.0 - fraction).powi(2) / 2.0;
            }
            y -= step * fraction * fraction / 2.0;
        }
        y
    }
}

/// Divide the frequency of `samples` by `params.division` and output a square
/// wave, as a frequency-division bat detector does. The output has the same
/// length and sample rate as the input. See the [module docs](self) for how
/// it works and what is unverified about real detectors.
pub fn fd_square_divide(samples: &[f32], sample_rate: u32, params: &FdSquareParams) -> Vec<f32> {
    let mut divider = FdSquareDivider::new(sample_rate, *params);
    let mut out = Vec::with_capacity(samples.len());
    divider.process(samples, &mut out);
    divider.finish(&mut out);
    out
}

/// A threshold `db_above` decibels above the noise floor of `samples`, for
/// [`FdSquareParams::threshold`]. Like turning a detector's sensitivity up
/// until it hisses, then back down.
///
/// The noise floor is the 20th percentile of the envelope of the band-passed
/// input (the same band and envelope time constant as `params`). This works
/// when calls fill less than 80% of the recording. The result is at least
/// 1e-4 (about -80 dBFS).
pub fn fd_threshold_above_noise(
    samples: &[f32],
    sample_rate: u32,
    params: &FdSquareParams,
    db_above: f32,
) -> f32 {
    if samples.is_empty() || makes_silence(sample_rate, params) {
        return MIN_THRESHOLD;
    }
    let mut front = FrontEnd::new(sample_rate, params);
    let mut envelope: Vec<f32> = samples.iter().map(|&x| front.step(x).1).collect();
    let k = envelope.len() / 5;
    let (_, &mut floor, _) = envelope.select_nth_unstable_by(k, f32::total_cmp);
    (floor * 10f32.powf(db_above / 20.0)).max(MIN_THRESHOLD)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI as PI64;

    const SR: u32 = 384_000;

    fn sine(freq: f64, amp: f32, seconds: f64) -> Vec<f32> {
        let n = (SR as f64 * seconds) as usize;
        (0..n)
            .map(|i| (2.0 * PI64 * freq * i as f64 / SR as f64).sin() as f32 * amp)
            .collect()
    }

    fn silence(seconds: f64) -> Vec<f32> {
        vec![0.0; (SR as f64 * seconds) as usize]
    }

    /// Uniform noise in -amp..amp from a fixed seed.
    fn noise(amp: f32, n: usize, seed: u32) -> Vec<f32> {
        let mut state = seed;
        (0..n)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    /// Amplitude of the component at `freq` (Goertzel), over a window that
    /// holds a whole number of its periods.
    fn amplitude_at(x: &[f32], freq: f64) -> f64 {
        let w = 2.0 * PI64 * freq / SR as f64;
        let (mut s1, mut s2) = (0.0f64, 0.0f64);
        for &v in x {
            let s0 = v as f64 + 2.0 * w.cos() * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        let power = s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2;
        2.0 * power.sqrt() / x.len() as f64
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0f32, |m, &s| m.max(s.abs()))
    }

    fn db(ratio: f64) -> f64 {
        20.0 * ratio.log10()
    }

    #[test]
    fn tone_at_40_khz_divided_by_10_is_a_4_khz_square_wave() {
        let input = sine(40_000.0, 0.5, 0.1);
        let output = fd_square_divide(&input, SR, &FdSquareParams::default());
        assert_eq!(output.len(), input.len());

        // 20 ms from 10 ms in: 80 periods of 4 kHz (96 samples each).
        let window = &output[3_840..3_840 + 96 * 80];
        let fundamental = amplitude_at(window, 4_000.0);
        // A square wave of peak 0.5 has a fundamental of 4/π × 0.5.
        let expected = 4.0 / PI64 * 0.5;
        assert!(
            (fundamental - expected).abs() / expected < 0.05,
            "fundamental {fundamental:.3}, expected {expected:.3}"
        );
        // Odd harmonics at 1/3, 1/5 and 1/7 of the fundamental.
        for n in [3.0, 5.0, 7.0] {
            let level = db(amplitude_at(window, 4_000.0 * n) / fundamental);
            let expected = db(1.0 / n);
            assert!(
                (level - expected).abs() < 1.0,
                "harmonic {n}: {level:.1} dB, expected {expected:.1} dB"
            );
        }
        // Even harmonics: a 50% duty cycle has none.
        for n in [2.0, 4.0] {
            let level = db(amplitude_at(window, 4_000.0 * n) / fundamental);
            assert!(level < -40.0, "harmonic {n}: {level:.1} dB");
        }
        // Nothing near the input frequency.
        let leak = db(amplitude_at(window, 40_000.0) / fundamental);
        assert!(leak < -25.0, "40 kHz in the output at {leak:.1} dB");
    }

    /// Times where `output` crosses zero, interpolated between samples, in
    /// seconds.
    fn zero_crossings(output: &[f32]) -> Vec<f64> {
        output
            .windows(2)
            .enumerate()
            .filter(|(_, w)| (w[0] > 0.0 && w[1] <= 0.0) || (w[0] < 0.0 && w[1] >= 0.0))
            .map(|(i, w)| (i as f64 + w[0] as f64 / (w[0] - w[1]) as f64) / SR as f64)
            .collect()
    }

    #[test]
    fn downward_sweep_comes_out_at_one_tenth_of_its_frequencies() {
        // 80 kHz down to 30 kHz in 20 ms, with 2 ms of silence either side.
        let (f0, f1, length) = (80_000.0, 30_000.0, 0.02);
        let n = (SR as f64 * length) as usize;
        let lead = silence(0.002);
        let mut input = lead.clone();
        input.extend((0..n).map(|i| {
            let t = i as f64 / SR as f64;
            let phase = 2.0 * PI64 * (f0 * t + (f1 - f0) / (2.0 * length) * t * t);
            phase.sin() as f32 * 0.5
        }));
        input.extend(silence(0.002));
        let output = fd_square_divide(&input, SR, &FdSquareParams::default());

        let start = lead.len() as f64 / SR as f64;
        let input_hz = |t: f64| f0 + (f1 - f0) * (t - start) / length;
        let crossings = zero_crossings(&output);
        // Leave out the first edge, which comes after however many cycles
        // the counter still needed from before.
        let end = start + length;
        let crossings: Vec<f64> = crossings[1..]
            .iter()
            .copied()
            .filter(|&t| t < end)
            .collect();
        assert!(crossings.len() > 20, "{} edges", crossings.len());
        let mut readings = Vec::new();
        // Each pair of edges two apart is one output period.
        for pair in crossings.windows(3) {
            let (t0, t2) = (pair[0], pair[2]);
            let output_hz = 1.0 / (t2 - t0);
            let expected = input_hz((t0 + t2) / 2.0) / 10.0;
            assert!(
                (output_hz - expected).abs() / expected < 0.03,
                "at {:.2} ms: {output_hz:.0} Hz, expected {expected:.0} Hz",
                (t0 + t2) / 2.0 * 1000.0
            );
            readings.push(output_hz);
        }
        assert!(readings[0] > 7_000.0, "first reading {:.0} Hz", readings[0]);
        assert!(
            *readings.last().unwrap() < 3_500.0,
            "last reading {:.0} Hz",
            readings.last().unwrap()
        );
    }

    #[test]
    fn silence_gives_silence() {
        let output = fd_square_divide(&silence(0.05), SR, &FdSquareParams::default());
        assert!(output.iter().all(|&s| s == 0.0));
        let input = vec![0.3f32; 20_000];
        let output = fd_square_divide(&input, SR, &FdSquareParams::default());
        assert!(output.iter().all(|&s| s == 0.0), "a DC offset gave output");
    }

    #[test]
    fn noise_below_the_threshold_gives_silence() {
        // About -66 dBFS, under the default threshold.
        let quiet = noise(0.0005, SR as usize / 10, 3);
        let output = fd_square_divide(&quiet, SR, &FdSquareParams::default());
        assert!(output.iter().all(|&s| s == 0.0), "peak {}", peak(&output));

        // Louder noise, with the threshold set 12 dB over its noise floor.
        let loud = noise(0.02, SR as usize / 10, 5);
        let mut params = FdSquareParams::default();
        params.threshold = fd_threshold_above_noise(&loud, SR, &params, 12.0);
        assert!(params.threshold > 0.002);
        let output = fd_square_divide(&loud, SR, &params);
        assert!(output.iter().all(|&s| s == 0.0), "peak {}", peak(&output));
    }

    #[test]
    fn call_in_noise_with_threshold_from_noise_floor() {
        // A 10 ms call at 0.1 in noise at 0.01, the rest noise only.
        let mut input = noise(0.01, SR as usize / 20, 9);
        let call = sine(45_000.0, 0.1, 0.01);
        let at = (SR as f64 * 0.02) as usize;
        for (x, c) in input[at..].iter_mut().zip(&call) {
            *x += c;
        }
        let mut params = FdSquareParams::default();
        params.threshold = fd_threshold_above_noise(&input, SR, &params, 12.0);
        let output = fd_square_divide(&input, SR, &params);
        // Output only during the call, allowing 1.5 ms for the envelope to
        // fall after it.
        let call_end = at + call.len() + SR as usize * 3 / 2000;
        assert!(output[..at].iter().all(|&s| s == 0.0));
        assert!(output[call_end..].iter().all(|&s| s == 0.0));
        let during = peak(&output[at..at + call.len()]);
        assert!(
            (during - 0.1).abs() < 0.015,
            "peak during the call {during}"
        );
    }

    #[test]
    fn output_follows_a_two_level_tone() {
        let mut input = sine(40_000.0, 0.5, 0.015);
        let quieter = sine(40_000.0, 0.1, 0.015);
        let half = input.len();
        input.extend(quieter);
        let output = fd_square_divide(&input, SR, &FdSquareParams::default());
        // Leave out 3 ms at the start of each level while the envelope
        // settles.
        let settle = (SR as f64 * 0.003) as usize;
        let loud = peak(&output[settle..half]);
        let quiet = peak(&output[half + settle..]);
        assert!((loud - 0.5).abs() < 0.05, "loud part {loud}");
        assert!((quiet - 0.1).abs() < 0.01, "quiet part {quiet}");

        // With a constant level, both parts come out the same.
        let params = FdSquareParams {
            level: FdLevel::Constant(0.3),
            ..FdSquareParams::default()
        };
        let output = fd_square_divide(&input, SR, &params);
        let loud = peak(&output[settle..half]);
        let quiet = peak(&output[half + settle..]);
        assert!((loud - 0.3).abs() < 0.01, "loud part {loud}");
        assert!((quiet - 0.3).abs() < 0.01, "quiet part {quiet}");
    }

    #[test]
    fn chunks_give_the_same_output_as_the_whole() {
        let mut input = silence(0.005);
        input.extend(sine(52_000.0, 0.2, 0.02));
        input.extend(silence(0.005));
        for (x, n) in input.iter_mut().zip(noise(0.001, 100_000, 11)) {
            *x += n;
        }
        let whole = fd_square_divide(&input, SR, &FdSquareParams::default());
        for chunk in [1, 37, 4_096] {
            let mut divider = FdSquareDivider::new(SR, FdSquareParams::default());
            let mut out = Vec::new();
            for part in input.chunks(chunk) {
                divider.process(part, &mut out);
            }
            divider.finish(&mut out);
            assert_eq!(out, whole, "chunks of {chunk}");
        }
    }

    #[test]
    fn other_ratios_divide_by_their_own_n() {
        let input = sine(48_000.0, 0.5, 0.05);
        for division in [4, 8, 16] {
            let params = FdSquareParams {
                division,
                ..FdSquareParams::default()
            };
            let output = fd_square_divide(&input, SR, &params);
            let crossings = zero_crossings(&output[SR as usize / 200..]);
            let periods = (crossings.len() - 1) as f64 / 2.0;
            let hz = periods / (crossings.last().unwrap() - crossings[0]);
            let expected = 48_000.0 / division as f64;
            assert!(
                (hz - expected).abs() / expected < 0.01,
                "division {division}: {hz:.0} Hz, expected {expected:.0} Hz"
            );
        }
    }

    #[test]
    fn edge_cases_give_silence() {
        assert!(fd_square_divide(&[], SR, &FdSquareParams::default()).is_empty());
        let input = sine(40_000.0, 0.5, 0.01);
        let zero_ratio = FdSquareParams {
            division: 0,
            ..FdSquareParams::default()
        };
        let output = fd_square_divide(&input, SR, &zero_ratio);
        assert_eq!(output.len(), input.len());
        assert!(output.iter().all(|&s| s == 0.0));
        // A band that starts above the Nyquist frequency.
        let output = fd_square_divide(&input, 24_000, &FdSquareParams::default());
        assert_eq!(output.len(), input.len());
        assert!(output.iter().all(|&s| s == 0.0));
    }
}
