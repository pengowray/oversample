//! Moves bands of a recording to other frequencies, with no second sideband
//! and no mirror images: 45 to 53 kHz heard at 1.5 to 9.5 kHz, or everything
//! raised by 2 kHz.
//!
//! The samples are transformed, the bins of each band are copied to where the
//! band is wanted, and the result is transformed back. The number of bands
//! costs almost nothing, each can have its own place in stereo, and what
//! would land below 0 Hz or above Nyquist is left out.
//!
//! Shifts are whole steps of `sample_rate / step_len` (32 to 63 Hz), so a
//! band can be up to 31 Hz from where it was asked for.

use crate::dsp::fft::{plan_fft_forward, plan_fft_inverse};
use realfft::num_complex::Complex;
use std::f64::consts::{PI, TAU};

/// One band and where it goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandMove {
    /// The band in the recording. At each edge it is 6 dB down.
    pub lo_hz: f64,
    pub hi_hz: f64,
    /// Added to every frequency of the band.
    pub shift_hz: f64,
    /// What the band is multiplied by on the left and on the right. One
    /// output uses the left one.
    pub gain: [f32; 2],
}

/// The bands moved at once.
#[derive(Clone, Debug, PartialEq)]
pub struct BandMoves {
    pub moves: Vec<BandMove>,
    /// Width of the fade at each band edge. A fade of 800 Hz spreads a click
    /// over about 2 ms.
    pub fade_hz: f64,
}

/// Samples in which a shift of one step turns through one cycle: a power of
/// two that makes a step 32 to 63 Hz, and the length of one block of live
/// audio (16 to 32 ms).
fn step_len(sample_rate: u32) -> usize {
    (sample_rate as usize / 32).max(64).next_power_of_two() / 2
}

impl BandMoves {
    /// Everything moved by `shift_hz`, up or down.
    pub fn whole(shift_hz: f64, sample_rate: u32) -> Self {
        let nyquist = sample_rate as f64 / 2.0;
        let fade_hz = 100.0;
        Self {
            moves: vec![BandMove {
                // Nothing is wanted below 0 Hz, and a fade just above it
                // keeps the cut from ringing.
                lo_hz: if shift_hz < 0.0 {
                    fade_hz / 2.0 - shift_hz
                } else {
                    -fade_hz
                },
                hi_hz: nyquist + fade_hz,
                shift_hz,
                gain: [1.0; 2],
            }],
            fade_hz,
        }
    }

    /// The bins of `spectrum` (of `fft_len` samples that start at position
    /// `start` of the recording) moved into `out`, for output `side` (0 left,
    /// 1 right).
    fn apply(
        &self,
        spectrum: &[Complex<f32>],
        out: &mut [Complex<f32>],
        (sample_rate, fft_len, start): (u32, usize, u64),
        side: usize,
    ) {
        out.fill(Complex::default());
        let bin_hz = sample_rate as f64 / fft_len as f64;
        let step = step_len(sample_rate);
        let bins_per_step = (fft_len / step) as i64;
        let last = spectrum.len() as i64 - 1;
        let count = self.moves.len() as f64;
        let fade_bins = (self.fade_hz / bin_hz).max(1.0);
        for (k, m) in self.moves.iter().enumerate() {
            let gain = m.gain[side];
            if gain == 0.0 {
                continue;
            }
            let steps = (m.shift_hz * step as f64 / sample_rate as f64).round() as i64;
            let shift = steps * bins_per_step;
            // The shift is a multiplication by a turning vector. Its angle at
            // the first sample comes from the position in the recording, so
            // pieces processed on their own join.
            let turns = (steps.rem_euclid(step as i64) as u64 * (start % step as u64))
                % step as u64;
            // With the same angle in every band, a click would come out of
            // all of them at once, as loud as all together. These angles keep
            // the sum near the square root of the number of bands.
            let angle = TAU * turns as f64 / step as f64 + PI * (k * k) as f64 / count;
            let turn = Complex::new(angle.cos() as f32, angle.sin() as f32) * gain;
            // Half a raised cosine, 0 to 1 over the fade, 0.5 at the edge.
            let fade = |bins_inside: f64| -> f32 {
                let x = (bins_inside / fade_bins + 0.5).clamp(0.0, 1.0);
                (0.5 - 0.5 * (PI * x).cos()) as f32
            };
            let (lo, hi) = (m.lo_hz / bin_hz, m.hi_hz / bin_hz);
            let from = ((lo - fade_bins / 2.0).ceil().max(0.0) as i64).max(1 - shift);
            let to = ((hi + fade_bins / 2.0).floor().min(last as f64) as i64).min(last - 1 - shift);
            for b in from.max(0)..=to {
                let at = b as f64;
                let level = fade(at - lo) * fade(hi - at);
                out[(b + shift) as usize] += spectrum[b as usize] * turn * level;
            }
        }
    }

    /// `samples`, a piece of a recording that starts at `start_sample`, with
    /// the bands moved, for output `side` (0 left, 1 right).
    ///
    /// The first and last few milliseconds are not right, because what is
    /// before and after the piece is not known. Read a piece longer than
    /// wanted and cut it.
    pub fn process(
        &self,
        samples: &[f32],
        sample_rate: u32,
        start_sample: u64,
        side: usize,
    ) -> Vec<f32> {
        if samples.is_empty() {
            return Vec::new();
        }
        let fft_len = samples
            .len()
            .max(step_len(sample_rate))
            .next_power_of_two();
        let (forward, inverse) = (plan_fft_forward(fft_len), plan_fft_inverse(fft_len));
        let mut buf = vec![0.0f32; fft_len];
        buf[..samples.len()].copy_from_slice(samples);
        let mut spectrum = forward.make_output_vec();
        let mut moved = inverse.make_input_vec();
        let _ = forward.process(&mut buf, &mut spectrum);
        self.apply(
            &spectrum,
            &mut moved,
            (sample_rate, fft_len, start_sample),
            side,
        );
        let _ = inverse.process(&mut moved, &mut buf);
        buf.truncate(samples.len());
        let scale = 1.0 / fft_len as f32;
        for v in &mut buf {
            *v *= scale;
        }
        buf
    }
}

/// [`BandMoves`] for live audio. Gives out as many samples as it takes in,
/// [`Self::delay`] samples later (at most 24 ms).
pub struct LiveBandMover {
    sample_rate: u32,
    /// Samples in a block. A block's middle half is used, and blocks overlap
    /// by half.
    len: usize,
    /// The last `len` samples or fewer that are not used up.
    input: Vec<f32>,
    /// Position in the stream of `input[0]`.
    pos: u64,
    /// Output made but not given out yet, for left and right.
    ready: [std::collections::VecDeque<f32>; 2],
    sides: usize,
}

impl LiveBandMover {
    /// `sides` is 1 for one output, 2 for left and right.
    pub fn new(sample_rate: u32, sides: usize) -> Self {
        let len = step_len(sample_rate);
        // A block gives out its middle half when its last quarter is in.
        // With this much silence first, the output never runs dry while the
        // next block fills.
        let silence = || std::iter::repeat_n(0.0, len / 4 * 3).collect();
        Self {
            sample_rate,
            len,
            input: vec![0.0; len / 4],
            pos: 0,
            ready: [silence(), silence()],
            sides: sides.clamp(1, 2),
        }
    }

    /// Whether this mover is for audio at `sample_rate` with `sides` outputs.
    pub fn fits(&self, sample_rate: u32, sides: usize) -> bool {
        self.sample_rate == sample_rate && self.sides == sides.clamp(1, 2)
    }

    /// Samples from a sound in the input to the same sound in the output.
    pub fn delay(&self) -> usize {
        // The silence at the start. After it comes the first sample taken in.
        self.len / 4 * 3
    }

    /// The next `input.len()` samples of each output.
    pub fn process(&mut self, input: &[f32], moves: &BandMoves) -> Vec<Vec<f32>> {
        let (len, hop) = (self.len, self.len / 2);
        self.input.extend_from_slice(input);
        let (forward, inverse) = (plan_fft_forward(len), plan_fft_inverse(len));
        let mut spectrum = forward.make_output_vec();
        let mut moved = inverse.make_input_vec();
        let mut buf = vec![0.0f32; len];
        let mut used = 0;
        while self.input.len() - used >= len {
            buf.copy_from_slice(&self.input[used..used + len]);
            let _ = forward.process(&mut buf, &mut spectrum);
            for side in 0..self.sides {
                let at = (self.sample_rate, len, self.pos);
                moves.apply(&spectrum, &mut moved, at, side);
                let _ = inverse.process(&mut moved, &mut buf);
                let scale = 1.0 / len as f32;
                self.ready[side].extend(buf[len / 4..len / 4 + hop].iter().map(|v| v * scale));
            }
            self.pos += hop as u64;
            used += hop;
        }
        self.input.drain(..used);
        (0..self.sides)
            .map(|side| {
                let ready = &mut self.ready[side];
                let n = input.len().min(ready.len());
                let mut out: Vec<f32> = ready.drain(..n).collect();
                out.resize(input.len(), 0.0);
                out
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: u32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (TAU * hz * i as f64 / rate as f64).sin() as f32)
            .collect()
    }

    /// Amplitude of `y` at `hz`, from a Hann-windowed sum over its middle.
    fn level(y: &[f32], rate: u32, hz: f64) -> f64 {
        let y = &y[y.len() / 4..y.len() * 3 / 4];
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &v) in y.iter().enumerate() {
            let w = 0.5 - 0.5 * (TAU * i as f64 / y.len() as f64).cos();
            let a = TAU * hz * i as f64 / rate as f64;
            re += v as f64 * w * a.cos();
            im += v as f64 * w * a.sin();
        }
        (re * re + im * im).sqrt() * 4.0 / y.len() as f64
    }

    fn step_hz(rate: u32) -> f64 {
        rate as f64 / step_len(rate) as f64
    }

    const RATES: [u32; 6] = [44_100, 96_000, 250_000, 383_987, 384_000, 500_000];

    #[test]
    fn steps_are_small_and_blocks_short() {
        for rate in RATES.into_iter().chain([8_000, 192_000]) {
            let step = step_hz(rate);
            assert!((32.0..=64.0).contains(&step), "{rate} Hz: {step}");
            let delay = LiveBandMover::new(rate, 1).delay() as f64 / rate as f64;
            assert!(delay <= 0.024, "{rate} Hz: {delay} s");
        }
    }

    #[test]
    fn everything_moves_up_or_down_with_no_second_tone() {
        for rate in RATES {
            let x = tone(5_000.0, rate, rate as usize / 4);
            for shift in [-3_000.0, 2_000.0, 9_000.0] {
                // A whole number of steps, so the tone is where it is looked for.
                let shift = (shift / step_hz(rate) as f64).round() * step_hz(rate);
                let y = BandMoves::whole(shift, rate).process(&x, rate, 0, 0);
                let here = level(&y, rate, 5_000.0 + shift);
                assert!((here - 1.0).abs() < 0.01, "{rate} Hz, {shift:+}: {here}");
                for other in [5_000.0, 5_000.0 - shift, (shift - 5_000.0).abs()] {
                    if (other - 5_000.0 - shift).abs() > 500.0 {
                        let there = level(&y, rate, other);
                        assert!(there < 1e-3, "{rate} Hz, {shift:+}: {there} at {other} Hz");
                    }
                }
            }
        }
    }

    #[test]
    fn what_would_fold_is_left_out() {
        let rate = 96_000;
        // Below 0 Hz, and above Nyquist.
        for (hz, shift) in [(2_000.0, -3_000.0), (40_000.0, 10_000.0)] {
            let x = tone(hz, rate, 24_000);
            let y = BandMoves::whole(shift, rate).process(&x, rate, 0, 0);
            let loudest = y[6_000..18_000].iter().fold(0.0f32, |p, v| p.max(v.abs()));
            assert!(loudest < 1e-3, "{hz} Hz {shift:+}: {loudest}");
        }
    }

    /// Two bands heard at the same frequencies, the upper one only on the right.
    fn two_bands() -> BandMoves {
        let band = |lo: f64, gain| BandMove {
            lo_hz: lo,
            hi_hz: lo + 8_000.0,
            shift_hz: 1_500.0 - lo,
            gain,
        };
        BandMoves {
            moves: vec![band(40_500.0, [0.5, 0.0]), band(48_500.0, [0.0, 0.5])],
            fade_hz: 800.0,
        }
    }

    #[test]
    fn bands_go_where_they_are_sent() {
        let rate = 384_000;
        let m = two_bands();
        // Where a band's shift puts `hz`, in whole steps.
        let heard = |hz: f64, band: usize| {
            hz + (m.moves[band].shift_hz / step_hz(rate)).round() * step_hz(rate)
        };
        let lower = tone(43_000.0, rate, 96_000);
        let at = heard(43_000.0, 0);
        assert!((at - 4_000.0).abs() < 32.0);
        assert!((level(&m.process(&lower, rate, 0, 0), rate, at) - 0.5).abs() < 0.01);
        assert!(level(&m.process(&lower, rate, 0, 1), rate, at) < 1e-3);
        let upper = tone(51_000.0, rate, 96_000);
        let at = heard(51_000.0, 1);
        assert!((at - 4_000.0).abs() < 32.0);
        assert!(level(&m.process(&upper, rate, 0, 0), rate, at) < 1e-3);
        assert!((level(&m.process(&upper, rate, 0, 1), rate, at) - 0.5).abs() < 0.01);
        // 6 dB down in each band where they meet.
        let edge = tone(48_500.0, rate, 96_000);
        let loudest = |side| {
            let y = m.process(&edge, rate, 0, side);
            y[24_000..72_000].iter().fold(0.0f32, |p, v| p.max(v.abs()))
        };
        assert!((loudest(0) - 0.25).abs() < 0.01 && (loudest(1) - 0.25).abs() < 0.01);
        // Nothing outside the bands.
        let outside = tone(58_000.0, rate, 96_000);
        assert!(level(&m.process(&outside, rate, 0, 1), rate, 11_000.0) < 1e-4);
    }

    #[test]
    fn pieces_of_a_recording_join() {
        for rate in RATES {
            let x = tone(19_300.0, rate, 130_000);
            let band = BandMove {
                lo_hz: 15_000.0,
                hi_hz: 21_000.0,
                shift_hz: -13_200.0,
                gain: [1.0; 2],
            };
            let m = BandMoves {
                moves: vec![band],
                fade_hz: 800.0,
            };
            let whole = m.process(&x, rate, 0, 0);
            // A chunk with 4096 samples read before and after it.
            let (from, to) = (50_000, 80_000);
            let start = from - 4_096;
            let piece = m.process(&x[start..to + 4_096], rate, start as u64, 0);
            let worst = whole[from..to]
                .iter()
                .zip(&piece[4_096..])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 3e-3, "{rate} Hz: largest difference {worst}");
        }
    }

    #[test]
    fn far_into_a_recording_the_phase_is_still_exact() {
        let rate = 383_987;
        let m = two_bands();
        let day = 86_400 * rate as u64 + 12_345;
        let x = tone(43_000.0, rate, 48_000);
        let at_day = m.process(&x, rate, day, 0);
        // Whole turns of every shift later.
        let later = m.process(&x, rate, day + 1_000 * step_len(rate) as u64, 0);
        assert_eq!(at_day, later);
    }

    #[test]
    fn live_audio_is_the_same_later() {
        for rate in RATES {
            let x: Vec<f32> = tone(6_700.0, rate, 60_000);
            let m = BandMoves::whole(-2_500.0, rate);
            let mut live = LiveBandMover::new(rate, 2);
            let mut out = [Vec::new(), Vec::new()];
            let mut at = 0;
            for len in [1, 700, 4_096, 4_097, 333].into_iter().cycle() {
                let end = (at + len).min(x.len());
                let got = live.process(&x[at..end], &m);
                assert!(got.iter().all(|side| side.len() == end - at));
                for (side, got) in out.iter_mut().zip(got) {
                    side.extend(got);
                }
                at = end;
                if at == x.len() {
                    break;
                }
            }
            assert_eq!(out[0], out[1]);
            // A steady tone: no step where blocks meet.
            let steady = &out[0][live.delay() + 2 * live.len..];
            let peak = steady.iter().fold(0.0f32, |p, v| p.max(v.abs()));
            assert!((peak - 1.0).abs() < 0.02, "{rate} Hz: {peak}");
            let w = TAU * 4_250.0 / rate as f64;
            let worst = steady
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0f32, f32::max);
            assert!((worst as f64) < 1.05 * w, "{rate} Hz: {worst} against {w}");
            let _ = live.process(&[], &m);
        }
    }

    #[test]
    fn the_live_delay_is_what_it_says() {
        let rate = 384_000;
        let m = BandMoves {
            moves: vec![BandMove {
                lo_hz: -100.0,
                hi_hz: 60_000.0,
                shift_hz: 0.0,
                gain: [1.0; 2],
            }],
            fade_hz: 2_000.0,
        };
        let mut x = vec![0.0f32; 60_000];
        x[20_000] = 1.0;
        let mut live = LiveBandMover::new(rate, 1);
        let y: Vec<f32> = x
            .chunks(1_000)
            .flat_map(|c| live.process(c, &m).remove(0))
            .collect();
        let loudest = (0..y.len())
            .max_by(|&a, &b| y[a].abs().total_cmp(&y[b].abs()))
            .unwrap();
        assert_eq!(loudest, 20_000 + live.delay());
    }
}
