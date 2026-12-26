//! Automatic Gain Control (AGC): a smooth leveler with a limiter.
//!
//! The leveler targets a specific output level (-3 dBFS by default). Quiet
//! signals get boosted and loud signals get reduced, with smooth attack and
//! release. A noise gate prevents boosting silence. The processor keeps its
//! state between chunks, so the gain has no steps where they join.
//!
//! The limiter turns the gain down before a peak instead of cutting the peak
//! off. Cutting off makes new frequencies, some of them audible: the fifth
//! harmonic of a 50 kHz bat call is 250 kHz, which folds back to 6 kHz in a
//! 256 kHz recording, so the bat was heard at 1:1.
//!
//! For playback, [`AgcProcessor::for_listening`] also removes the sound above
//! 20 kHz first. A call that nobody can hear then doesn't change the gain of the
//! sound that is heard.

use super::filters::Butterworth;

/// Configuration for the AGC processor.
#[derive(Clone, Copy, Debug)]
pub struct AgcConfig {
    /// Target output level in dBFS. The AGC tries to keep the envelope near this level.
    pub target_db: f64,
    /// Maximum boost in dB. Prevents extreme amplification of very quiet signals.
    pub max_boost_db: f64,
    /// Maximum cut in dB. Limits gain reduction for very loud signals.
    pub max_cut_db: f64,
    /// Attack time in milliseconds — how fast gain reduces when signal gets louder.
    pub attack_ms: f64,
    /// Release time in milliseconds — how fast gain increases when signal gets quieter.
    pub release_ms: f64,
    /// Noise gate threshold in dBFS. Below this, gain ramps to 0 (avoid amplifying silence).
    pub gate_threshold_db: f64,
    /// Limiter ceiling in dBFS. No output sample is over it.
    pub limiter_ceiling_db: f64,
}

impl Default for AgcConfig {
    fn default() -> Self {
        Self {
            target_db: -3.0,
            max_boost_db: 60.0,
            max_cut_db: 20.0,
            attack_ms: 5.0,
            release_ms: 100.0,
            gate_threshold_db: -50.0,
            limiter_ceiling_db: -1.0,
        }
    }
}

/// The highest frequency [`AgcProcessor::for_listening`] keeps.
const HEARD_MAX_HZ: f32 = 20_000.0;
/// Rates up to this have next to nothing above [`HEARD_MAX_HZ`], and their
/// sound is left as it is.
const HEARD_ONLY_RATE: u32 = 48_000;
/// How long before a peak the limiter starts to turn the gain down.
const LIMITER_LOOKAHEAD_MS: f64 = 2.0;
/// How slowly the limiter's gain comes back after a peak.
const LIMITER_RELEASE_MS: f64 = 50.0;

/// Stateful AGC processor. Persists across audio chunks for smooth gain transitions.
pub struct AgcProcessor {
    config: AgcConfig,
    /// Smoothed envelope level in dB.
    envelope_db: f64,
    /// Smoothed gain in dB (separate smoothing from envelope for stability).
    smooth_gain_db: f64,
    /// Exponential smoothing coefficient for attack (envelope rises).
    attack_coeff: f64,
    /// Exponential smoothing coefficient for release (envelope falls).
    release_coeff: f64,
    /// Coefficient for gain smoothing (slower than envelope to avoid pumping).
    gain_smooth_coeff: f64,
    limiter: Limiter,
    /// The low-pass of each channel, only for listening.
    heard_only: Option<[Butterworth; 2]>,
}

impl AgcProcessor {
    /// Keeps all frequencies, as an exported file needs.
    pub fn new(config: AgcConfig, sample_rate: u32) -> Self {
        let rate = sample_rate as f64;
        let attack_coeff = smoothing(config.attack_ms, rate);
        let release_coeff = smoothing(config.release_ms, rate);
        // Gain changes are smoothed more slowly than the envelope to reduce pumping
        let gain_smooth_coeff = smoothing(config.release_ms * 2.0, rate);

        Self {
            config,
            envelope_db: -100.0,
            smooth_gain_db: 0.0,
            attack_coeff,
            release_coeff,
            gain_smooth_coeff,
            limiter: Limiter::new(config.limiter_ceiling_db, rate),
            heard_only: None,
        }
    }

    /// For sound that is only listened to: what is above 20 kHz is removed
    /// before its level is measured.
    pub fn for_listening(config: AgcConfig, sample_rate: u32) -> Self {
        let mut agc = Self::new(config, sample_rate);
        if sample_rate > HEARD_ONLY_RATE {
            let low_pass = Butterworth::lowpass(8, sample_rate as f32, HEARD_MAX_HZ);
            agc.heard_only = Some([low_pass.clone(), low_pass]);
        }
        agc
    }

    /// Process samples in-place with AGC (leveler + limiter).
    pub fn process(&mut self, samples: &mut [f32]) {
        self.process_channels([samples]);
    }

    /// Process stereo channels with linked envelope detection.
    /// Uses the louder of the two channels for envelope/gain computation,
    /// then applies the same gain to both, preserving the stereo image
    /// and avoiding cross-channel pumping.
    pub fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let len = left.len().min(right.len());
        self.process_channels([&mut left[..len], &mut right[..len]]);
    }

    /// `channels` have the same length, and there are at most two.
    fn process_channels<const N: usize>(&mut self, mut channels: [&mut [f32]; N]) {
        if let Some(low_pass) = &mut self.heard_only {
            for (ch, low_pass) in channels.iter_mut().zip(low_pass) {
                // A NaN would stay in the filter's memory.
                for s in ch.iter_mut() {
                    *s = low_pass.process(if s.is_finite() { *s } else { 0.0 });
                }
            }
        }

        let len = channels.first().map_or(0, |ch| ch.len());
        let mut peaks = Vec::with_capacity(len);
        for i in 0..len {
            // Detect level from the louder channel
            let level = channels.iter().fold(0.0f32, |p, ch| p.max(ch[i].abs()));
            let gain = self.next_gain(level);
            let mut peak = 0.0f32;
            for ch in channels.iter_mut() {
                ch[i] = (ch[i] as f64 * gain) as f32;
                peak = peak.max(ch[i].abs());
            }
            peaks.push(peak);
        }
        self.limiter.process(&peaks, &mut channels);
    }

    /// The leveler's gain (linear) for a sample whose level is `level`.
    fn next_gain(&mut self, level: f32) -> f64 {
        let instant_db = if level > 1e-10 {
            20.0 * (level as f64).log10()
        } else {
            -100.0
        };

        // Smooth envelope (peak follower with attack/release)
        let coeff = if instant_db > self.envelope_db {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.envelope_db = coeff * self.envelope_db + (1.0 - coeff) * instant_db;

        // Compute desired gain to bring envelope to target
        let desired_gain_db = if self.envelope_db < self.config.gate_threshold_db {
            // Below noise gate: ramp gain to 0 (don't amplify silence/noise)
            0.0
        } else {
            (self.config.target_db - self.envelope_db)
                .clamp(-self.config.max_cut_db, self.config.max_boost_db)
        };

        // Smooth the gain changes to reduce pumping
        self.smooth_gain_db = self.gain_smooth_coeff * self.smooth_gain_db
            + (1.0 - self.gain_smooth_coeff) * desired_gain_db;
        10.0_f64.powf(self.smooth_gain_db / 20.0)
    }
}

/// The factor of an exponential smoother with this time constant.
fn smoothing(time_ms: f64, rate: f64) -> f64 {
    (-1.0 / (time_ms * 0.001 * rate)).exp()
}

/// Turns the gain down smoothly, starting a little before each peak that is
/// over the ceiling.
///
/// It looks ahead inside the block it is given, so it adds no delay. A peak in
/// the first 2 ms of a block was not known in the block before, and only there
/// the gain can fall at once.
struct Limiter {
    ceiling: f32,
    release: f32,
    /// The gain needed so far, after the release.
    held: f32,
    /// `held` at the last samples, as many as the lookahead has.
    recent: Vec<f32>,
    /// The oldest value in `recent`.
    oldest: usize,
}

impl Limiter {
    fn new(ceiling_db: f64, rate: f64) -> Self {
        let lookahead = ((LIMITER_LOOKAHEAD_MS * 0.001 * rate) as usize).max(1);
        Self {
            ceiling: 10.0_f64.powf(ceiling_db / 20.0) as f32,
            release: smoothing(LIMITER_RELEASE_MS, rate) as f32,
            held: 1.0,
            recent: vec![1.0; lookahead],
            oldest: 0,
        }
    }

    /// `peaks` has the highest level of all channels at each sample.
    fn process(&mut self, peaks: &[f32], channels: &mut [&mut [f32]]) {
        let lookahead = self.recent.len();
        let ceiling = self.ceiling;
        let needed: Vec<f32> = peaks
            .iter()
            .map(|p| if *p > ceiling { ceiling / p } else { 1.0 })
            .collect();
        // The lowest gain needed from each sample to the lookahead's end.
        let mut ahead = needed.clone();
        let mut lowest = std::collections::VecDeque::new();
        for i in (0..needed.len()).rev() {
            while lowest
                .back()
                .is_some_and(|&j: &usize| needed[j] >= needed[i])
            {
                lowest.pop_back();
            }
            lowest.push_back(i);
            while lowest.front().is_some_and(|&j| j >= i + lookahead) {
                lowest.pop_front();
            }
            ahead[i] = needed[lowest[0]];
        }
        // The mean over the lookahead turns each step down into a slope that
        // ends at the peak.
        let mut sum: f64 = self.recent.iter().map(|g| *g as f64).sum();
        for i in 0..needed.len() {
            self.held = (self.release * self.held + (1.0 - self.release)).min(ahead[i]);
            sum += self.held as f64 - self.recent[self.oldest] as f64;
            self.recent[self.oldest] = self.held;
            self.oldest = (self.oldest + 1) % lookahead;
            let gain = ((sum / lookahead as f64) as f32).min(needed[i]);
            for ch in channels.iter_mut() {
                ch[i] = (ch[i] * gain).clamp(-ceiling, ceiling);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak_abs(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0_f32, |a, &b| a.max(b.abs()))
    }

    #[test]
    fn limiter_clamps_to_ceiling() {
        // Default ceiling is -1 dBFS ≈ 0.891. Feed a clipping input; output must be bounded.
        let mut samples = vec![5.0f32; 1024];
        let mut agc = AgcProcessor::new(AgcConfig::default(), 44_100);
        agc.process(&mut samples);
        let ceiling = 10.0_f32.powf(AgcConfig::default().limiter_ceiling_db as f32 / 20.0);
        assert!(
            peak_abs(&samples) <= ceiling + 1e-6,
            "AGC output peak {} exceeded ceiling {}",
            peak_abs(&samples),
            ceiling,
        );
    }

    #[test]
    fn boosts_quiet_signal_under_max_boost() {
        // Quiet sine far above the gate (≈ -40 dBFS at 0.01 amplitude) — should be louder afterwards.
        let sr = 44_100u32;
        let amp = 0.01f32;
        let mut samples: Vec<f32> = (0..sr as usize) // 1 s of audio
            .map(|i| amp * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / sr as f32).sin())
            .collect();
        let before = peak_abs(&samples);
        let mut agc = AgcProcessor::new(AgcConfig::default(), sr);
        agc.process(&mut samples);
        // Look at the back half after the envelope has converged.
        let after = peak_abs(&samples[sr as usize / 2..]);
        assert!(
            after > before * 2.0,
            "AGC should have boosted quiet signal: before={}, after={}",
            before,
            after,
        );
    }

    #[test]
    fn gate_does_not_boost_silence() {
        // Pure silence — AGC should not amplify noise, output stays at zero.
        let mut samples = vec![0.0f32; 4096];
        let mut agc = AgcProcessor::new(AgcConfig::default(), 44_100);
        agc.process(&mut samples);
        assert_eq!(peak_abs(&samples), 0.0);
    }

    const RATE: u32 = 256_000;

    /// Calls from 80 down to 47 kHz, 4 ms long, every 85 ms, over a little
    /// noise: a Little forest bat.
    fn bat_calls(secs: f64) -> Vec<f32> {
        let mut seed = 1u32;
        let mut x: Vec<f32> = (0..(RATE as f64 * secs) as usize)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed as f64 / u32::MAX as f64 - 0.5) as f32 * 0.002
            })
            .collect();
        let call = (RATE as f64 * 0.004) as usize;
        for start in (0..x.len() - call).step_by((RATE as f64 * 0.085) as usize) {
            let mut phase = 0.0f64;
            for i in 0..call {
                let t = i as f64 / call as f64;
                let hz = 47_000.0 + 33_000.0 * (1.0 - t).powi(3);
                phase += std::f64::consts::TAU * hz / RATE as f64;
                x[start + i] += (0.2 * (std::f64::consts::PI * t).sin() * phase.sin()) as f32;
            }
        }
        x
    }

    /// How much louder (dB) the loudest 5 ms below 16 kHz are than the median.
    fn heard_peaks_db(x: &[f32]) -> f64 {
        let mut heard = x.to_vec();
        Butterworth::lowpass(8, RATE as f32, 16_000.0).process_in_place(&mut heard);
        let mut power: Vec<f64> = heard[RATE as usize..]
            .chunks_exact(RATE as usize / 200)
            .map(|c| c.iter().map(|s| (*s as f64).powi(2)).sum())
            .collect();
        power.sort_by(f64::total_cmp);
        10.0 * (power[power.len() * 99 / 100] / power[power.len() / 2]).log10()
    }

    #[test]
    fn ultrasound_stays_inaudible() {
        let calls = bat_calls(4.0);
        assert!(heard_peaks_db(&calls) < 2.0);

        let mut played = calls.clone();
        let mut agc = AgcProcessor::for_listening(AgcConfig::default(), RATE);
        for chunk in played.chunks_mut(96_000) {
            agc.process(chunk);
        }
        let db = heard_peaks_db(&played);
        assert!(db < 2.0, "calls are heard {db:.1} dB over the noise");

        // An exported file keeps the calls, and makes no loud sound of them.
        let mut exported = calls;
        let mut agc = AgcProcessor::new(AgcConfig::default(), RATE);
        for chunk in exported.chunks_mut(96_000) {
            agc.process(chunk);
        }
        assert!(peak_abs(&exported) > 0.5);
        let db = heard_peaks_db(&exported);
        assert!(db < 4.0, "calls are heard {db:.1} dB over the noise");
    }

    #[test]
    fn stereo_gets_one_gain() {
        let left = bat_calls(1.0);
        let right: Vec<f32> = left.iter().map(|s| s * 0.5).collect();
        let (mut l, mut r) = (left, right);
        AgcProcessor::new(AgcConfig::default(), RATE).process_stereo(&mut l, &mut r);
        assert!(l.iter().zip(&r).all(|(l, r)| (l * 0.5 - r).abs() < 1e-6));
    }

    #[test]
    fn a_nan_does_not_stay() {
        let mut x = bat_calls(1.0);
        x[100] = f32::NAN;
        AgcProcessor::for_listening(AgcConfig::default(), RATE).process(&mut x);
        assert!(x.iter().all(|s| s.is_finite()));
    }
}
