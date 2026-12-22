//! The spectrum of a short stretch of sound: its mean level at each
//! frequency, and the highest level any one frame has there. For a graph of
//! the sound at one moment.

use crate::dsp::fft::{hann_window, plan_fft_forward};

/// The level given for a frequency with no sound at all, dB.
pub const SILENT_DB: f32 = -160.0;

/// Levels at each frequency, in dB: 0 dB is a sine at full scale.
#[derive(Clone, Debug, PartialEq)]
pub struct MomentSpectrum {
    /// Hz between values. The first is at 0 Hz.
    pub step_hz: f64,
    /// Mean power of the frames in the stretch's last part (see [`of`]).
    pub mean_db: Vec<f32>,
    /// The highest level of all frames.
    pub max_db: Vec<f32>,
}

/// Frame length for `rate`. At high rates about 5 ms, as long as a bat call,
/// which gives values 130 to 270 Hz apart; else about 10 ms, for values 70 to
/// 140 Hz apart.
pub fn frame_len(rate: u32) -> usize {
    let step_hz = if rate > 96_000 { 190.0 } else { 100.0 };
    ((f64::from(rate) / step_hz).log2().round().exp2() as usize).max(64)
}

/// The spectrum of `samples`: the mean of the last `mean_len` samples, and
/// the maximum of all of them. `None` with less than one frame.
pub fn of(samples: &[f32], rate: u32, mean_len: usize) -> Option<MomentSpectrum> {
    let n = frame_len(rate);
    if samples.len() < n {
        return None;
    }
    let window = hann_window(n);
    // A sine of amplitude 1 gives a bin of half the window's sum.
    let scale = 2.0 / window.iter().sum::<f32>();
    let fft = plan_fft_forward(n);
    let (mut input, mut out) = (fft.make_input_vec(), fft.make_output_vec());
    let mut scratch = fft.make_scratch_vec();
    let mut mean = vec![0.0f32; out.len()];
    let mut max = vec![0.0f32; out.len()];
    let mut in_mean = 0;
    // Frames end at the last sample and go back by half a frame.
    let mut end = samples.len();
    while end >= n {
        for ((i, s), w) in input.iter_mut().zip(&samples[end - n..end]).zip(&window) {
            *i = s * w * scale;
        }
        if fft
            .process_with_scratch(&mut input, &mut out, &mut scratch)
            .is_err()
        {
            return None;
        }
        let counts = in_mean == 0 || samples.len() - (end - n) <= mean_len;
        in_mean += usize::from(counts);
        for ((c, mean), max) in out.iter().zip(&mut mean).zip(&mut max) {
            let p = c.norm_sqr();
            if counts {
                *mean += p;
            }
            *max = max.max(p);
        }
        end -= n / 2;
    }
    let db = |p: f32| (10.0 * p.log10()).max(SILENT_DB);
    Some(MomentSpectrum {
        step_hz: f64::from(rate) / n as f64,
        mean_db: mean.iter().map(|&p| db(p / in_mean as f32)).collect(),
        max_db: max.into_iter().map(db).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: u32, secs: f64, amp: f64) -> Vec<f32> {
        (0..(f64::from(rate) * secs) as usize)
            .map(|i| (amp * (std::f64::consts::TAU * hz * i as f64 / f64::from(rate)).sin()) as f32)
            .collect()
    }

    fn peak(db: &[f32], step: f64) -> (f64, f32) {
        let (i, v) = db
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        (i as f64 * step, *v)
    }

    #[test]
    fn a_tone_has_its_frequency_and_level() {
        for rate in [22_050, 48_000, 384_000, 500_000] {
            let hz = f64::from(rate) * 0.2;
            let s = of(&tone(hz, rate, 0.05, 0.1), rate, usize::MAX).unwrap();
            assert!((70.0..=270.0).contains(&s.step_hz), "{} Hz", s.step_hz);
            let (at, db) = peak(&s.mean_db, s.step_hz);
            assert!((at - hz).abs() <= s.step_hz, "{at} for {hz}");
            // A tone between two values reads up to 1.4 dB low.
            assert!((-21.5..=-19.9).contains(&db), "{db} dB at {rate}");
        }
    }

    #[test]
    fn a_call_before_the_mean_part_is_only_in_the_maximum() {
        let rate = 384_000;
        let mut s = vec![0.0; rate as usize / 20];
        s.extend(tone(45_000.0, rate, 0.005, 0.5));
        s.extend(vec![0.0; rate as usize / 10]);
        let got = of(&s, rate, rate as usize / 20).unwrap();
        assert!(peak(&got.max_db, got.step_hz).1 > -15.0);
        assert!(peak(&got.mean_db, got.step_hz).1 < -100.0);
    }

    #[test]
    fn too_short_gives_nothing() {
        assert!(of(&[0.0; 10], 48_000, 10).is_none());
    }
}
