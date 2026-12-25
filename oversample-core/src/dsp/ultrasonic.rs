//! Where bat calls start, where human hearing stops, and which recordings
//! can hold ultrasound. One place for the splits between audible and
//! ultrasonic sound that call detection, the loudest-frequency line,
//! zero-crossing division, the HFR band and the playback warnings share. The lowest bat frequency itself is a user setting
//! (`AppState::lowest_bat_hz`); this module has its default.
//!
//! A high sample rate does not mean that a recording has ultrasound: a phone
//! can record its 48 kHz microphone at 192 kHz. [`UltrasoundCheck`] looks at
//! the samples.

use super::call_detect::spectrum::{Column, SpectrumAnalyzer};
use super::call_detect::FrameConfig;
use super::effective_nyquist::precision_bits;

/// Default for the user's "Lowest bat frequency" setting. Free-tailed bats
/// call as low as about 11 kHz; most other bats stay above 16 kHz.
pub const DEFAULT_LOWEST_BAT_HZ: f32 = 16_000.0;

/// Gap between the lowest bat frequency and the bottom of the band that is
/// searched or filtered for calls, so a call at the lowest frequency is not
/// cut by the band's own edge.
pub const BAND_BELOW_LOWEST_BAT_HZ: f32 = 1_000.0;

/// Top of human hearing, for the "Audible" presets, the dimmed H of HFR and
/// the warnings that a band is inaudible at 1:1. A fixed figure, not a
/// setting: it describes people, not bats.
pub const HEARING_LIMIT_HZ: f64 = 20_000.0;

/// Recordings sampled faster than this count as ultrasonic: their Nyquist
/// frequency is above 24 kHz, beyond what CD and DAT-rate recorders capture.
pub const ULTRASONIC_ABOVE_SAMPLE_RATE: u32 = 48_000;

/// Lowest frequency at which [`UltrasoundCheck`] looks for sound. A signal
/// upsampled from 48 kHz ends at 24 kHz, but the upsampler's filter lets some
/// through above that: up to about 27 kHz in a Pixel 6a's recordings and in
/// two recordings from xeno-canto.
pub const CHECK_FROM_HZ: f32 = 28_000.0;

/// How far the ultrasonic part of a moment must be below the loudest sound
/// between 1 and 24 kHz to be the upsampler's leftovers, in dB. In recordings
/// upsampled from 48 kHz it is 76 dB or more where the leftovers are above
/// rounding noise. In each of the 270 bat recordings of bat-demo-sounds some
/// moments have 15 dB or less, because the microphone's own noise reaches the
/// highest frequencies.
const BELOW_AUDIBLE_DB: f32 = 70.0;
/// The same against the loudest sound at any frequency below 24 kHz. Larger,
/// because wind, handling noise and a DC offset are loud below 1 kHz in real
/// ultrasonic recordings too.
const BELOW_ANY_DB: f32 = 100.0;
/// How far above the mean level of the samples' rounding noise a bin must be
/// to be sound, in dB. The loudest bins of an hour of rounding noise are 13 dB
/// above the mean, and dither adds 5 dB.
const ABOVE_ROUNDING_DB: f64 = 20.0;
/// Samples analysed before checking whether ultrasound has been found.
const STRETCH: usize = 1 << 14;

/// Whether a recording has any sound above hearing range, from its samples.
///
/// Takes the samples in order, a piece at a time, and stops working at the
/// first moment with ultrasound. In a recording made with an ultrasonic
/// microphone that is nearly always the first one, as the noise of the
/// microphone and its preamplifier is ultrasound too. So a recording with
/// ultrasound can still have no bat calls.
///
/// A recording has no ultrasound when, in every moment, all bins from
/// [`CHECK_FROM_HZ`] up are rounding noise, or so far below the audible sound
/// that they are an upsampler's leftovers.
#[derive(Clone, Debug)]
pub struct UltrasoundCheck {
    analyzer: SpectrumAnalyzer,
    /// Level of a bin of rounding noise, with a margin.
    rounding_db: f32,
    /// The same for 16-bit samples.
    rounding_16_db: f32,
    /// Every sample so far is a 16-bit one, or the mean of two. The samples of
    /// a 24-bit or float file, and of a mic, can have fewer bits than their
    /// format.
    only_16_bits: bool,
    found: bool,
}

impl UltrasoundCheck {
    /// For a recording at `sample_rate` whose samples have `bits_per_sample`
    /// bits (0 for a lossy file) or are floats.
    pub fn new(sample_rate: u32, bits_per_sample: u16, is_float: bool) -> Self {
        let n = FrameConfig::for_rate(sample_rate).fft_size;
        let mut analyzer = SpectrumAnalyzer::new(sample_rate as f32, n);
        analyzer.set_hop(n / 2);
        let limit = |bits| (rounding_noise_bin_db(bits, n) + ABOVE_ROUNDING_DB) as f32;
        Self {
            analyzer,
            rounding_db: limit(precision_bits(bits_per_sample, is_float)),
            rounding_16_db: limit(16),
            only_16_bits: true,
            found: false,
        }
    }

    /// The next samples.
    pub fn push(&mut self, samples: &[f32]) {
        for stretch in samples.chunks(STRETCH) {
            if self.found {
                return;
            }
            // A mean of two 16-bit samples, as in a mono mix, has 17 bits.
            self.only_16_bits &= stretch.iter().all(|s| (s * 65_536.0).fract() == 0.0);
            let rounding_db = if self.only_16_bits {
                self.rounding_db.max(self.rounding_16_db)
            } else {
                self.rounding_db
            };
            let found = &mut self.found;
            self.analyzer.push(stretch, |column| {
                *found = *found || has_ultrasound(column, rounding_db);
            });
        }
    }

    /// Samples are missing here: the next ones don't follow on from the last.
    pub fn gap(&mut self) {
        self.analyzer.reset();
    }

    /// The samples so far have sound above hearing range.
    pub fn found(&self) -> bool {
        self.found
    }
}

/// Mean level of a bin of a [`SpectrumAnalyzer`] column of `n` samples that
/// have only the rounding noise of `bits`-bit samples.
fn rounding_noise_bin_db(bits: u16, n: usize) -> f64 {
    let step = 2f64.powi(1 - i32::from(bits));
    // White noise of power step²/12 over n/2 bins, seen through a Hann window
    // (1.5 bins wide), where 0 dB is a sine of amplitude 1 (power 1/2).
    10.0 * (2.0 * step * step / 12.0 * 1.5 / (n as f64 / 2.0)).log10()
}

fn has_ultrasound(column: &Column<'_>, rounding_db: f32) -> bool {
    let from = CHECK_FROM_HZ / column.bin_hz;
    // A Nyquist frequency below the lowest frequency looked at.
    if from > (column.db.len() - 1) as f32 {
        return false;
    }
    let loudest = |bins: &[f32]| bins.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let hearing_end = column.freq_bin(ULTRASONIC_ABOVE_SAMPLE_RATE as f32 / 2.0);
    let audible = loudest(&column.db[column.freq_bin(1_000.0)..=hearing_end]);
    let any = loudest(&column.db[..=hearing_end]);
    let leftovers = (audible - BELOW_AUDIBLE_DB).max(any - BELOW_ANY_DB);
    loudest(&column.db[from.ceil() as usize..]) > leftovers.max(rounding_db)
}

/// True when a recording at `sample_rate` can hold ultrasonic sound.
/// [`UltrasoundCheck`] tells whether it does.
pub fn is_ultrasonic_rate(sample_rate: u32) -> bool {
    sample_rate > ULTRASONIC_ABOVE_SAMPLE_RATE
}

/// Bottom of the band searched or filtered for bat calls.
pub fn bat_band_lo_hz(lowest_bat_hz: f32) -> f32 {
    (lowest_bat_hz - BAND_BELOW_LOWEST_BAT_HZ).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::test_util::{add, noise};
    use realfft::RealFftPlanner;
    use std::f64::consts::TAU;

    const RATE: u32 = 192_000;

    /// `secs` of noise of amplitude `amp` below 24 kHz only, as a recording
    /// of a 48 kHz microphone upsampled to `RATE` has.
    fn upsampled(amp: f32, secs: usize) -> Vec<f32> {
        let n = RATE as usize * secs;
        let mut x = noise(amp, n, 7);
        let mut planner = RealFftPlanner::<f32>::new();
        let (forward, inverse) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
        let mut spectrum = forward.make_output_vec();
        forward.process(&mut x, &mut spectrum).unwrap();
        for bin in &mut spectrum[24_000 * secs..] {
            *bin = Default::default();
        }
        inverse.process(&mut spectrum, &mut x).unwrap();
        x.iter().map(|v| v / n as f32).collect()
    }

    /// A call of 3 ms sweeping from 60 to 40 kHz.
    fn call(amp: f64) -> Vec<f32> {
        let n = RATE as usize * 3 / 1_000;
        (0..n)
            .map(|i| {
                let (t, part) = (i as f64 / f64::from(RATE), i as f64 / n as f64);
                let hz = 60_000.0 - 10_000.0 * part;
                (amp * (TAU * hz * t).sin() * (TAU * part / 2.0).sin()) as f32
            })
            .collect()
    }

    fn rounded(x: &[f32], bits: i32) -> Vec<f32> {
        let steps = 2f32.powi(bits - 1);
        x.iter().map(|v| (v * steps).round() / steps).collect()
    }

    fn found(x: &[f32], bits: u16, is_float: bool) -> bool {
        let mut check = UltrasoundCheck::new(RATE, bits, is_float);
        // Pieces of an odd length, as from a microphone.
        x.chunks(5_001).for_each(|piece| check.push(piece));
        check.found()
    }

    #[test]
    fn a_recording_upsampled_from_48_khz_has_no_ultrasound() {
        for amp in [0.9, 0.05, 0.001] {
            let x = upsampled(amp, 2);
            assert!(!found(&x, 32, true), "float, amplitude {amp}");
            assert!(!found(&rounded(&x, 24), 24, false), "24-bit, {amp}");
            let x = rounded(&x, 16);
            assert!(!found(&x, 16, false), "16-bit, {amp}");
            assert!(!found(&x, 24, false), "16-bit in a 24-bit file, {amp}");
            assert!(!found(&x, 32, true), "16-bit in a float file, {amp}");
            let mix: Vec<f32> = x.iter().zip(&x[1..]).map(|(a, b)| (a + b) / 2.0).collect();
            assert!(!found(&mix, 32, true), "mean of two 16-bit samples, {amp}");
        }
    }

    #[test]
    fn the_noise_of_an_ultrasonic_microphone_is_ultrasound() {
        // -80 dBFS over the whole band, in a loud audible sound.
        let mut x = upsampled(0.5, 1);
        add(&mut x, 0, &noise(1.7e-4, RATE as usize, 11));
        assert!(found(&x, 24, false));
        assert!(found(&x, 32, true));
    }

    #[test]
    fn low_rumble_and_a_dc_offset_do_not_hide_a_microphones_noise() {
        let x: Vec<f32> = noise(1e-4, RATE as usize, 3)
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let t = i as f64 / f64::from(RATE);
                v + 0.1 + (0.3 * (TAU * 60.0 * t).sin()) as f32
            })
            .collect();
        assert!(found(&x, 24, false));
    }

    #[test]
    fn one_faint_call_is_found_where_the_rest_is_silent() {
        // 16-bit: the microphone's noise is less than a step. The call has an
        // amplitude of 10 steps, in the last 0.1 s.
        let mut x = vec![0.0; RATE as usize * 3];
        let at = x.len() - RATE as usize / 10;
        assert!(!found(&x, 16, false));
        add(&mut x, at, &call(3e-4));
        assert!(found(&rounded(&x, 16), 16, false));
    }

    #[test]
    fn a_gap_between_pieces_is_not_a_click() {
        let x = upsampled(0.5, 1);
        let mut check = UltrasoundCheck::new(RATE, 32, true);
        check.push(&x[..50_000]);
        check.gap();
        check.push(&x[90_000..]);
        assert!(!check.found());
    }

    #[test]
    fn a_file_that_ends_below_28_khz_has_no_ultrasound() {
        let mut check = UltrasoundCheck::new(50_000, 16, false);
        check.push(&noise(0.5, 50_000, 5));
        assert!(!check.found());
    }

    #[test]
    fn rounding_noise_level_matches_the_measured_columns() {
        let step = 2f32.powi(-15);
        let mut analyzer = SpectrumAnalyzer::new(RATE as f32, 512);
        let (mut sum, mut bins) = (0.0f64, 0usize);
        analyzer.push(&noise(step / 2.0, RATE as usize, 9), |column| {
            for db in &column.db[1..256] {
                sum += 10f64.powf(f64::from(*db) / 10.0);
                bins += 1;
            }
        });
        let measured = 10.0 * (sum / bins as f64).log10();
        let expected = rounding_noise_bin_db(16, 512);
        assert!((measured - expected).abs() < 0.3, "{measured} {expected}");
    }

    #[test]
    fn rates_above_48_khz_are_ultrasonic() {
        assert!(!is_ultrasonic_rate(44_100));
        assert!(!is_ultrasonic_rate(48_000));
        assert!(is_ultrasonic_rate(96_000));
        assert!(is_ultrasonic_rate(384_000));
    }

    #[test]
    fn default_band_starts_at_15_khz() {
        assert_eq!(bat_band_lo_hz(DEFAULT_LOWEST_BAT_HZ), 15_000.0);
    }
}
