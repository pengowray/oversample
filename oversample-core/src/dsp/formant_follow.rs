//! A band-pass filter whose bands move with the formants of a voice.
//!
//! [`FormantPath`] turns the formants measured in each frame
//! (`super::voice`) into the bands at any moment, and [`FormantPath::filter`]
//! applies them. Both depend only on the moment: a recording can be filtered
//! in chunks, from any start, and the chunks join exactly.
//!
//! Where a formant is missing:
//! - In a gap of up to [`GLIDE_S`] its band moves evenly from the last
//!   frequency to the next.
//! - In a longer gap the band stays at the last frequency, and moves to the
//!   next one during the last [`GLIDE_S`]. [`FormantGaps`] says what is heard
//!   there.

use super::voice::VoiceFrame;
use realfft::num_complex::Complex;
use realfft::RealFftPlanner;

/// Formants that can be followed: F1 to F4.
pub const FORMANTS: usize = 4;

/// How long a band takes from one frequency to the next, seconds. Shorter in
/// a shorter gap.
pub const GLIDE_S: f64 = 0.15;
/// A band without a formant stays open for this long, seconds. The sound is
/// then faded out, so that a recording needs only this much read before a
/// moment to know the bands there.
pub const HOLD_S: f64 = 5.0;
/// Opening or closing a band takes this long, seconds.
const FADE_S: f64 = 0.04;
/// Formants of fewer frames in a row than this are left out: they are mostly
/// not of the voice.
const MIN_RUN: usize = 3;
/// Frames on each side that a frequency is smoothed over.
const SMOOTH: usize = 2;

/// Seconds of frames needed before a moment, and after it, for its bands.
pub const FRAMES_BEFORE_S: f64 = HOLD_S + 0.2;
pub const FRAMES_AFTER_S: f64 = GLIDE_S + 0.2;

/// Limits of [`FormantPass::width_hz`].
pub const WIDTH_HZ: (f64, f64) = (100.0, 3000.0);

/// What is heard in a gap longer than [`GLIDE_S`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FormantGaps {
    /// The bands as they were at the last formants.
    #[default]
    Hold,
    /// Nothing.
    Mute,
    /// All sound, without a filter.
    All,
}

/// The user's choices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FormantPass {
    /// Which of F1 to F4 have a band.
    pub picks: [bool; FORMANTS],
    /// How wide each band is.
    pub width_hz: f64,
    pub gaps: FormantGaps,
}

impl Default for FormantPass {
    fn default() -> Self {
        Self {
            picks: [true, true, false, false],
            width_hz: 400.0,
            gaps: FormantGaps::Hold,
        }
    }
}

/// The bands at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bands {
    /// For each formant with a band: its middle in Hz, and how far it is
    /// open, 0 to 1.
    pub bands: [Option<(f64, f64)>; FORMANTS],
    /// The level of all sound outside the bands, 0 to 1.
    pub rest: f64,
}

/// The bands over time.
#[derive(Clone, Debug, PartialEq)]
pub struct FormantPath {
    pass: FormantPass,
    /// For each formant: when it was found, in seconds, and its smoothed
    /// frequency. Empty for one that is not picked.
    found: [Vec<(f64, f64)>; FORMANTS],
}

impl FormantPath {
    /// From frames in time order, `hop_s` apart.
    pub fn new<'a>(
        pass: FormantPass,
        hop_s: f64,
        frames: impl Iterator<Item = &'a VoiceFrame> + Clone,
    ) -> Self {
        let found = std::array::from_fn(|k| {
            if !pass.picks[k] {
                return Vec::new();
            }
            let points = frames
                .clone()
                .filter_map(|f| Some((f.time_s, f64::from(f.formants.get(k)?.freq_hz))));
            smoothed(points, hop_s)
        });
        Self { pass, found }
    }

    /// No picked formant was found.
    pub fn is_empty(&self) -> bool {
        self.found.iter().all(Vec::is_empty)
    }

    /// The bands `t` seconds from the start of the recording.
    pub fn at(&self, t: f64) -> Bands {
        let bands = std::array::from_fn(|k| self.band(k, t));
        let open = bands
            .iter()
            .flatten()
            .fold(0.0, |most: f64, (_, open)| most.max(*open));
        Bands {
            bands,
            rest: match self.pass.gaps {
                FormantGaps::All => 1.0 - open,
                FormantGaps::Hold | FormantGaps::Mute => 0.0,
            },
        }
    }

    fn band(&self, k: usize, t: f64) -> Option<(f64, f64)> {
        let found = &self.found[k];
        let i = found.partition_point(|(at, _)| *at <= t);
        let last = i.checked_sub(1).map(|i| found[i]);
        let last = last.filter(|(at, _)| t - at <= HOLD_S);
        // A formant later than this changes nothing yet. It may be in frames
        // that are not there, so it must not be used.
        let next = found.get(i).copied().filter(|(at, _)| at - t <= GLIDE_S);
        let since = last.map_or(f64::INFINITY, |(at, _)| t - at);
        let until = next.map_or(f64::INFINITY, |(at, _)| at - t);
        let hz = match (last, next) {
            (Some((_, a)), Some((_, b))) => {
                let glide = (since + until).min(GLIDE_S);
                let x = 1.0 - (until / glide.max(1e-9)).min(1.0);
                a + (b - a) * x
            }
            (Some((_, hz)), None) | (None, Some((_, hz))) => hz,
            (None, None) => return None,
        };
        let open = if since + until <= GLIDE_S {
            1.0
        } else {
            let after = match self.pass.gaps {
                FormantGaps::Hold => (HOLD_S - since) / FADE_S,
                FormantGaps::Mute | FormantGaps::All => 1.0 - since / FADE_S,
            };
            after.max(1.0 - until / FADE_S).clamp(0.0, 1.0)
        };
        Some((hz, open))
    }

    /// The frequencies heard at `t`, lowest first, without overlaps: the
    /// bands that are at least half open. `None` when all sound is heard.
    pub fn heard(&self, t: f64) -> Option<Vec<(f64, f64)>> {
        let now = self.at(t);
        if now.rest > 0.5 {
            return None;
        }
        let half = self.pass.width_hz / 2.0;
        let mut bands: Vec<(f64, f64)> = now
            .bands
            .iter()
            .flatten()
            .filter(|(_, open)| *open >= 0.5)
            .map(|(hz, _)| ((hz - half).max(0.0), hz + half))
            .collect();
        bands.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut joined: Vec<(f64, f64)> = Vec::with_capacity(bands.len());
        for (lo, hi) in bands {
            match joined.last_mut() {
                Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
                _ => joined.push((lo, hi)),
            }
        }
        Some(joined)
    }

    /// The level at `hz`, 0 to 1.
    fn level(&self, bands: &Bands, hz: f64) -> f64 {
        let width = self.pass.width_hz;
        // Each edge falls over this much, with half the amplitude at the
        // band's limit.
        let slope = (0.25 * width).max(60.0);
        bands
            .bands
            .iter()
            .flatten()
            .fold(bands.rest, |level, (mid, open)| {
                let inside = (width / 2.0 - (hz - mid).abs()) / slope + 0.5;
                let x = inside.clamp(0.0, 1.0);
                level.max(open * 0.5 * (1.0 - (std::f64::consts::PI * x).cos()))
            })
    }

    /// `samples`, whose first is sample `first` of the recording, with only
    /// the bands. The first and last [`frame_len`] samples are not exact when
    /// the recording goes on there.
    pub fn filter(&self, samples: &[f32], first: u64, rate: u32) -> Vec<f32> {
        let len = frame_len(rate);
        let hop = len / 4;
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(len);
        let back = planner.plan_fft_inverse(len);
        let window: Vec<f32> = (0..len)
            .map(|i| {
                let x = std::f64::consts::TAU * i as f64 / len as f64;
                (0.5 - 0.5 * x.cos()) as f32
            })
            .collect();
        // The squares of Hann windows a quarter apart add up to 1.5, and the
        // two transforms multiply by `len`.
        let scale = 1.0 / (1.5 * len as f32);
        let bin_hz = f64::from(rate) / len as f64;
        let mut out = vec![0.0f32; samples.len()];
        let mut frame = forward.make_input_vec();
        let mut spectrum: Vec<Complex<f32>> = forward.make_output_vec();
        // Frames start at multiples of `hop` from the recording's start, so
        // they are the same ones for each chunk.
        let first = first as i64;
        let end = first + samples.len() as i64;
        let mut start = (first - len as i64 + 1).div_euclid(hop as i64) * hop as i64;
        while start < end {
            let offset = start - first;
            start += hop as i64;
            let sample = |i: usize| {
                let at = usize::try_from(offset + i as i64).ok()?;
                samples.get(at).copied()
            };
            for (i, x) in frame.iter_mut().enumerate() {
                *x = sample(i).unwrap_or(0.0) * window[i];
            }
            if forward.process(&mut frame, &mut spectrum).is_err() {
                continue;
            }
            let middle = (first + offset) as f64 + len as f64 / 2.0;
            let bands = self.at(middle / f64::from(rate));
            for (i, c) in spectrum.iter_mut().enumerate() {
                *c *= self.level(&bands, i as f64 * bin_hz) as f32;
            }
            // The inverse transform refuses these with an imaginary part.
            spectrum[0].im = 0.0;
            spectrum[len / 2].im = 0.0;
            if back.process(&mut spectrum, &mut frame).is_err() {
                continue;
            }
            for (i, x) in frame.iter().enumerate() {
                if let Some(y) = usize::try_from(offset + i as i64)
                    .ok()
                    .and_then(|at| out.get_mut(at))
                {
                    *y += x * window[i] * scale;
                }
            }
        }
        out
    }
}

/// Samples in one transform: about 40 ms, and at most 4096, which is what
/// playback reads around each chunk.
pub fn frame_len(rate: u32) -> usize {
    let about = (f64::from(rate) * 0.03) as usize;
    about.next_power_of_two().clamp(256, 4096)
}

/// Each frequency as the median of the ones around it, then their mean, within
/// a run of frames without a gap. Short runs are left out.
fn smoothed(points: impl Iterator<Item = (f64, f64)>, hop_s: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut run: Vec<(f64, f64)> = Vec::new();
    let mut end_run = |run: &mut Vec<(f64, f64)>| {
        if run.len() >= MIN_RUN {
            let around = |i: usize| i.saturating_sub(SMOOTH)..(i + SMOOTH + 1).min(run.len());
            let medians: Vec<f64> = (0..run.len())
                .map(|i| {
                    let mut near: Vec<f64> = run[around(i)].iter().map(|p| p.1).collect();
                    near.sort_by(f64::total_cmp);
                    near[near.len() / 2]
                })
                .collect();
            out.extend((0..run.len()).map(|i| {
                let near = &medians[around(i)];
                (run[i].0, near.iter().sum::<f64>() / near.len() as f64)
            }));
        }
        run.clear();
    };
    for p in points {
        if run.last().is_some_and(|last| p.0 - last.0 > 1.5 * hop_s) {
            end_run(&mut run);
        }
        run.push(p);
    }
    end_run(&mut run);
    out
}

#[cfg(test)]
mod tests {
    use super::super::voice::Formant;
    use super::*;

    const HOP: f64 = 0.01;
    const RATE: u32 = 44_100;

    /// Frames from 0 to `secs`, with the formants that `at` gives.
    fn frames(secs: f64, at: impl Fn(f64) -> Vec<f64>) -> Vec<VoiceFrame> {
        (0..(secs / HOP) as usize)
            .map(|i| {
                let time_s = i as f64 * HOP;
                VoiceFrame {
                    time_s,
                    formants: at(time_s)
                        .into_iter()
                        .map(|hz| Formant {
                            freq_hz: hz as f32,
                            bandwidth_hz: 80.0,
                        })
                        .collect(),
                    ..Default::default()
                }
            })
            .collect()
    }

    fn pass(picks: [bool; 4], gaps: FormantGaps) -> FormantPass {
        FormantPass {
            picks,
            width_hz: 400.0,
            gaps,
        }
    }

    const F1: [bool; 4] = [true, false, false, false];
    const F2: [bool; 4] = [false, true, false, false];

    /// F1 at 500 Hz, then at 900 Hz from 2 s on, with no formants between.
    fn with_gap(from: f64, gaps: FormantGaps) -> FormantPath {
        let f = frames(4.0, |t| {
            if t < from {
                vec![500.0]
            } else if t < 2.0 {
                vec![]
            } else {
                vec![900.0]
            }
        });
        FormantPath::new(pass(F1, gaps), HOP, f.iter())
    }

    fn band(path: &FormantPath, t: f64) -> (f64, f64) {
        path.at(t).bands[0].unwrap()
    }

    fn tones(hz: &[f64], secs: f64) -> Vec<f32> {
        (0..(secs * f64::from(RATE)) as usize)
            .map(|i| {
                let t = i as f64 / f64::from(RATE);
                hz.iter()
                    .map(|f| 0.2 * (std::f64::consts::TAU * f * t).sin())
                    .sum::<f64>() as f32
            })
            .collect()
    }

    /// The amplitude of `hz` in `x`.
    fn amplitude(x: &[f32], hz: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let a = std::f64::consts::TAU * hz * i as f64 / f64::from(RATE);
            re += f64::from(*v) * a.cos();
            im += f64::from(*v) * a.sin();
        }
        2.0 * re.hypot(im) / x.len() as f64
    }

    #[test]
    fn a_band_glides_over_a_short_gap() {
        let path = with_gap(1.9, FormantGaps::Mute);
        let (hz, open) = band(&path, 1.945);
        assert!((hz - 700.0).abs() < 30.0, "{hz}");
        assert_eq!(open, 1.0);
    }

    #[test]
    fn a_band_stays_in_a_long_gap_until_the_next_formant_is_near() {
        let path = with_gap(1.0, FormantGaps::Hold);
        assert_eq!(band(&path, 1.5), (500.0, 1.0));
        assert_eq!(band(&path, 1.84), (500.0, 1.0));
        let (hz, open) = band(&path, 1.925);
        assert!((hz - 700.0).abs() < 1.0, "{hz}");
        assert_eq!(open, 1.0);
    }

    #[test]
    fn long_gaps_can_be_silent_or_unfiltered() {
        let mute = with_gap(1.0, FormantGaps::Mute);
        assert_eq!(band(&mute, 1.5).1, 0.0);
        assert_eq!(mute.at(1.5).rest, 0.0);
        assert_eq!(mute.heard(1.5), Some(vec![]));
        let all = with_gap(1.0, FormantGaps::All);
        assert_eq!(all.at(1.5).rest, 1.0);
        assert_eq!(all.heard(1.5), None);
        assert_eq!(all.at(0.5).rest, 0.0);
    }

    /// Playback reads the frames only for the chunk it makes.
    #[test]
    fn the_bands_depend_only_on_frames_near_the_moment() {
        let f = frames(20.0, |t| {
            if (t * 0.7).fract() < 0.4 && !(6.0..14.0).contains(&t) {
                vec![500.0 + 100.0 * t.sin(), 1500.0 + 200.0 * (3.0 * t).cos()]
            } else {
                vec![]
            }
        });
        for gaps in [FormantGaps::Hold, FormantGaps::Mute, FormantGaps::All] {
            let choice = pass([true, true, false, false], gaps);
            let whole = FormantPath::new(choice, HOP, f.iter());
            for i in 0..2000 {
                let t = i as f64 * 0.01 + 0.003;
                let near = f
                    .iter()
                    .filter(|f| f.time_s >= t - FRAMES_BEFORE_S && f.time_s <= t + FRAMES_AFTER_S);
                let part = FormantPath::new(choice, HOP, near);
                assert_eq!(part.at(t), whole.at(t), "{gaps:?} at {t}");
            }
        }
    }

    #[test]
    fn a_stray_frame_moves_nothing() {
        let f = frames(2.0, |t| {
            vec![if (t - 1.0).abs() < 0.004 {
                1500.0
            } else {
                500.0
            }]
        });
        let path = FormantPath::new(pass(F1, FormantGaps::Hold), HOP, f.iter());
        assert!((band(&path, 1.0).0 - 500.0).abs() < 1.0);
        let f = frames(2.0, |t| {
            if (t - 1.0).abs() < 0.012 {
                vec![1500.0; 1]
            } else {
                vec![]
            }
        });
        let two: Vec<_> = f.into_iter().filter(|f| f.time_s < 1.005).collect();
        assert!(FormantPath::new(pass(F1, FormantGaps::Hold), HOP, two.iter()).is_empty());
    }

    #[test]
    fn bands_that_meet_are_one() {
        let f = frames(1.0, |_| vec![500.0, 800.0, 2500.0]);
        let picks = [true, true, true, false];
        let path = FormantPath::new(pass(picks, FormantGaps::Hold), HOP, f.iter());
        assert_eq!(
            path.heard(0.5),
            Some(vec![(300.0, 1000.0), (2300.0, 2700.0)])
        );
    }

    #[test]
    fn only_the_picked_formant_is_heard() {
        let f = frames(2.0, |_| vec![500.0, 1500.0]);
        let x = tones(&[500.0, 1500.0, 3000.0], 2.0);
        let path = FormantPath::new(pass(F2, FormantGaps::Hold), HOP, f.iter());
        let y = &path.filter(&x, 0, RATE)[22_050..66_150];
        assert!((amplitude(y, 1500.0) - 0.2).abs() < 0.002);
        assert!(amplitude(y, 500.0) < 2e-4, "{}", amplitude(y, 500.0));
        assert!(amplitude(y, 3000.0) < 2e-4);
    }

    #[test]
    fn the_band_moves_with_the_formant() {
        let f = frames(2.0, |t| vec![if t < 1.0 { 500.0 } else { 1500.0 }]);
        let x = tones(&[500.0, 1500.0], 2.0);
        let path = FormantPath::new(pass(F1, FormantGaps::Hold), HOP, f.iter());
        let y = path.filter(&x, 0, RATE);
        let (early, late) = (&y[4410..39_690], &y[48_510..83_790]);
        assert!(amplitude(early, 500.0) > 0.195 && amplitude(early, 1500.0) < 1e-3);
        assert!(amplitude(late, 1500.0) > 0.195 && amplitude(late, 500.0) < 1e-3);
    }

    /// Without a filter nothing changes, and chunks join exactly.
    #[test]
    fn chunks_give_the_same_sound_as_the_whole() {
        let x = tones(&[440.0, 1234.0], 1.0);
        let none = FormantPath::new(pass(F1, FormantGaps::All), HOP, [].iter());
        for (a, b) in none.filter(&x, 0, RATE).iter().zip(&x) {
            assert!((a - b).abs() < 1e-5);
        }
        let f = frames(1.0, |t| vec![400.0 + 400.0 * t]);
        let path = FormantPath::new(pass(F1, FormantGaps::Hold), HOP, f.iter());
        let whole = path.filter(&x, 0, RATE);
        let n = frame_len(RATE);
        let (from, to) = (10_001, 30_007);
        let part = path.filter(&x[from - n..to + n], (from - n) as u64, RATE);
        for i in from..to {
            assert!((part[i - from + n] - whole[i]).abs() < 1e-5, "{i}");
        }
    }
}
