//! Estimates a box round the most prominent sound in a stretch of audio: when
//! it starts and ends, and its lowest and highest frequency.
//!
//! BirdNET-style classifiers score fixed windows (3 s) and name a class, but
//! say nothing about where in the window or at what frequencies the sound is.
//! This finds the sound in the spectrum of the stretch, measured against the
//! stretch's own background, so the app can draw a box round it.
//!
//! Method:
//! 1. Short-time spectrum with bins of 30 to 47 Hz and a hop of half the
//!    window. High rates are first halved (half-band FIR) down to about 2.5
//!    times the top of `band`. Only the bins inside `band` are kept. Power is
//!    smoothed over 3 bins and 3 frames, so noise reads as a steady level.
//!    Frames of digital silence are left out.
//! 2. For each bin: a loud level (3% of frames are louder), a middle level
//!    and a quiet level (20th percentile).
//! 3. The background is the quiet levels with every peak narrower than an
//!    octave removed (a morphological opening across frequency). A sound that
//!    comes and goes stands above its own bin's quiet level; a narrow steady
//!    sound (a cricket singing the whole stretch) stands above the
//!    neighbouring bins.
//! 4. Excess = loud level minus background. Noise alone gives some excess
//!    too (its "spread", measured on the stretch itself), and a peak needs
//!    6 dB more than that to count.
//! 5. Regions grow from the highest peaks, down and up while the excess stays
//!    within 20 dB of the peak. Regions that pulse together are grouped as
//!    one sound (harmonics, broadband calls in pieces). The group with the most
//!    excess, summed over the mel scale, is the sound; its box spans its
//!    regions. When a model says at which frequencies it heard the sound, it
//!    is one there ([`estimate_heard`]).
//! 6. Time: the energy in those regions, frame by frame, against their
//!    background. The box runs from the first to the last run of frames within
//!    12 dB of the sound's loud frames.
//!
//! A sound that is steady over the whole stretch and wider than an octave
//! (constant rain, an engine at one speed) cannot be told from the
//! background this way: it gives `None`, or a box round something else.

use super::fft::{hann_window, plan_fft_forward};

/// A box round a sound: seconds from the start of the stretch, and Hz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundBox {
    pub start_s: f64,
    pub end_s: f64,
    pub lo_hz: f32,
    pub hi_hz: f32,
}

/// Widest bin to aim for; the FFT size is the power of two that gives this or
/// narrower.
const TARGET_BIN_HZ: f32 = 50.0;
/// The rate is halved while the halved rate stays at least this many times
/// the top of the band.
const DECIMATE_HEADROOM: f32 = 2.5;
/// Power below this (relative to a full-scale sine) counts as digital silence.
const SILENT_POWER: f32 = 1e-18;
/// Floor for dB values, so a near-silent bin cannot give a huge excess.
const FLOOR_DB: f32 = -160.0;
/// Percentile over time taken as a bin's quiet level.
const QUIET_PERCENTILE: f32 = 0.20;
/// Share of frames above a bin's loud level (at least `LOUD_MIN_FRAMES`, at
/// most `LOUD_MAX_FRAMES`). Small, so short calls still count.
const LOUD_SHARE: f32 = 0.03;
const LOUD_MIN_FRAMES: usize = 2;
const LOUD_MAX_FRAMES: usize = 40;
/// Width of the background's peak removal, in octaves: steady sounds
/// narrower than this stand out from it.
const BACKGROUND_OCTAVES: f32 = 1.0;
/// How far noise alone rises above a bin's quiet level is measured as this
/// percentile, over the bins, of loud minus quiet level. Most bins hold no
/// sound, and the measure follows the background's own unsteadiness.
const SPREAD_PERCENTILE: f32 = 0.25;
/// In noise, the rise from quiet to loud level is about this many times the
/// rise from quiet to middle level.
const NOISE_RISE_RATIO: f32 = 3.0;
/// Excess a peak needs to count as a sound, in dB above the noise's spread.
const DETECT_DB: f32 = 6.0;
/// Excess a bin needs to be part of the box, in dB above the noise's spread.
const KEEP_DB: f32 = 3.0;
/// A region extends while the excess is within this of its peak's.
const EXTEND_DB: f32 = 20.0;
/// Most regions looked at.
const MAX_REGIONS: usize = 12;
/// Regions whose levels over time correlate at least this well are one sound.
const SAME_SOUND_CORRELATION: f32 = 0.6;
/// A region comes and goes (rather than being steady) when its loud frames
/// are at least this far above its quiet ones, in dB.
const PULSED_DB: f32 = 6.0;
/// Bins below the extension threshold the box may cross.
const MAX_GAP_BINS: usize = 2;
/// A frame is part of the sound when its box energy is within this of the
/// sound's loud frames, and above the noise's spread.
const TIME_RANGE_DB: f32 = 12.0;
/// Fewest frames in a row above the threshold that count as sound.
const MIN_RUN_FRAMES: usize = 2;
/// Seconds added before the start and after the end.
const PAD_S: f64 = 0.02;
/// Parts of a sound with more seconds than this between them are sounds of
/// their own ([`estimate_heard`]).
const APART_S: f64 = 1.0;
/// A part of a sound at none of the known times is the same sound, such as the
/// next call, when its spectrum correlates this well with that of the parts
/// at them.
const ALIKE_CORRELATION: f32 = 0.6;
/// With fewer bins than this the spectrum says too little: a sound in so
/// narrow a band is the same one.
const ALIKE_BINS: usize = 8;
/// Seconds that a time given to [`estimate_heard`] can be off by.
const HEARD_OFF_S: f64 = 0.1;
/// The box of a sound that is loudest outside the ranges it is known to be in
/// goes up to this many times their highest frequency, and down to their
/// lowest divided by it.
const NEAR_RANGES: f32 = 2.0;

/// `samples`: mono audio of one stretch (up to about 30 s), starting at time 0.
/// `band`: the frequencies the model listens to, such as (250.0, 15_000.0) Hz.
/// Returns the box of the most prominent sound in the stretch, or `None` when
/// nothing stands out from the stretch's own background.
pub fn estimate(samples: &[f32], sample_rate: u32, band: (f32, f32)) -> Option<SoundBox> {
    measure(samples, sample_rate, band, None, &[], Look::Everywhere)?.pop()
}

/// The same for a sound that is known to be heard at `heard` (starts and ends
/// in seconds), as when a model named it there: the most prominent sound at
/// those times, whatever else is louder at other times. A box for each time it
/// comes, with more than [`APART_S`] between them, also at other times when it
/// sounds alike. Without a sound at `heard`, none.
///
/// `at_hz`: the ranges in Hz that the sound is known to be in; empty when they
/// are not known. Then the sound is the one that stands out most in them of
/// those that are loudest there, or else of those that reach into them. Two
/// sounds that touch, such as a frog's call under louder insects, are found as
/// one that is loudest outside the ranges: its box leaves out what is more
/// than an octave outside, and has the times of what is inside. Without a
/// sound in the ranges, it is looked for in those frequencies alone.
pub fn estimate_heard(
    samples: &[f32],
    sample_rate: u32,
    band: (f32, f32),
    heard: &[(f64, f64)],
    at_hz: &[(f32, f32)],
) -> Vec<SoundBox> {
    let find = |band, look| {
        measure(samples, sample_rate, band, Some(heard), at_hz, look).unwrap_or_default()
    };
    let found = find(band, Look::Everywhere);
    match outer(at_hz) {
        Some((lo, hi)) if found.is_empty() => {
            let (band_lo, band_hi) = (band.0.min(band.1), band.0.max(band.1));
            find((lo.max(band_lo), hi.min(band_hi)), Look::InRanges)
        }
        _ => found,
    }
}

/// The frequencies in which [`measure`] finds sounds.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// All of the band.
    Everywhere,
    /// Only the ranges the sound is known to be in.
    InRanges,
}

/// From the lowest to the highest frequency of `ranges`.
fn outer(ranges: &[(f32, f32)]) -> Option<(f32, f32)> {
    (ranges.iter().copied()).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// Whether `hz` is in one of `ranges`.
fn is_in(ranges: &[(f32, f32)], hz: f32) -> bool {
    ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&hz))
}

fn measure(
    samples: &[f32],
    sample_rate: u32,
    band: (f32, f32),
    heard: Option<&[(f64, f64)]>,
    at_hz: &[(f32, f32)],
    look: Look,
) -> Option<Vec<SoundBox>> {
    let spec = Spectrum::new(samples, sample_rate, band)?;
    let heard = heard.map(|h| spec.frames_at(h));
    let levels = spec.levels(heard.as_deref())?;
    let background = opening(&levels.quiet, &spec.background_windows());
    let mut excess: Vec<f32> = levels
        .loud
        .iter()
        .zip(&background)
        .map(|(l, b)| l - b)
        .collect();
    if look == Look::InRanges {
        // `band` also has what is between ranges that are apart.
        for (k, e) in excess.iter_mut().enumerate() {
            if !is_in(at_hz, spec.hz(k)) {
                *e = f32::NEG_INFINITY;
            }
        }
    }
    let spread = levels.noise_spread();

    let sounds = find_sounds(&spec, &excess, &background, spread);
    let Picked {
        regions: parts,
        times_of,
    } = pick_sound(&spec, &excess, spread, sounds, at_hz)?;
    let k_lo = parts.iter().map(|r| r.0).min()?;
    let k_hi = parts.iter().map(|r| r.1).max()?;
    let times = spec.times(&times_of, &background, spread, heard.as_deref());

    let bin_hz = spec.bin_hz;
    let hop_s = spec.hop as f64 / spec.rate as f64;
    let half_fft_s = spec.fft_size as f64 / 2.0 / spec.rate as f64;
    let duration = samples.len() as f64 / sample_rate as f64;
    let band_lo = band.0.min(band.1);
    let band_hi = band.0.max(band.1).min(sample_rate as f32 / 2.0);
    let boxes = times.into_iter().map(|(t_first, t_last)| {
        // Frame t's window covers [t*hop, t*hop + fft); the 3-frame smoothing
        // adds one hop each side.
        let mut start_s = t_first as f64 * hop_s + half_fft_s - hop_s - PAD_S;
        let mut end_s = t_last as f64 * hop_s + half_fft_s + hop_s + PAD_S;
        // A sound that reaches the first or last frame runs to the stretch's
        // edge.
        if t_first == 0 {
            start_s = 0.0;
        }
        if t_last + 1 == spec.n_frames {
            end_s = duration;
        }
        SoundBox {
            start_s: start_s.clamp(0.0, duration),
            end_s: end_s.clamp(0.0, duration),
            lo_hz: (((spec.k0 + k_lo) as f32 - 0.5) * bin_hz).max(band_lo),
            hi_hz: (((spec.k0 + k_hi) as f32 + 0.5) * bin_hz).min(band_hi),
        }
    });
    Some(boxes.collect())
}

/// Each bin's levels over time, in dB.
struct Levels {
    /// `QUIET_PERCENTILE`.
    quiet: Vec<f32>,
    /// The median.
    middle: Vec<f32>,
    /// See `LOUD_SHARE`.
    loud: Vec<f32>,
}

impl Levels {
    /// How far noise alone rises from a bin's quiet level to its loud level,
    /// in dB. Measured on the bins and frames that are mostly noise: the
    /// smaller of `SPREAD_PERCENTILE` of the bins' rises, and the median
    /// rise from quiet to middle level scaled to what noise shows.
    fn noise_spread(&self) -> f32 {
        let mut rise: Vec<f32> = self
            .loud
            .iter()
            .zip(&self.quiet)
            .map(|(l, q)| l - q)
            .collect();
        let rank = (rise.len() as f32 * SPREAD_PERCENTILE) as usize;
        let by_bins = *rise.select_nth_unstable_by(rank, f32::total_cmp).1;
        let mut lower: Vec<f32> = self
            .middle
            .iter()
            .zip(&self.quiet)
            .map(|(m, q)| m - q)
            .collect();
        let half = lower.len() / 2;
        let by_frames = *lower.select_nth_unstable_by(half, f32::total_cmp).1 * NOISE_RISE_RATIO;
        by_bins.min(by_frames).max(0.0)
    }
}

/// Smoothed power of the in-band bins, frame by frame.
struct Spectrum {
    /// Rate after halving (see [`halve`]).
    rate: u32,
    fft_size: usize,
    hop: usize,
    bin_hz: f32,
    /// FFT bin of the first kept bin.
    k0: usize,
    n_bins: usize,
    n_frames: usize,
    /// `n_frames * n_bins`, frame-major, power (a full-scale sine is 1).
    power: Vec<f32>,
    /// Frames that are not digital silence.
    live: Vec<bool>,
}

impl Spectrum {
    fn new(samples: &[f32], sample_rate: u32, band: (f32, f32)) -> Option<Self> {
        if sample_rate == 0 {
            return None;
        }
        let lo = band.0.min(band.1).max(0.0);
        let hi = band.0.max(band.1).min(sample_rate as f32 / 2.0);
        // Halve the rate while the band still fits with room to spare: only
        // the band matters, and a smaller FFT is cheaper.
        let mut rate = sample_rate;
        let mut halved: Option<Vec<f32>> = None;
        while rate as f32 / 2.0 >= DECIMATE_HEADROOM * hi && rate.is_multiple_of(2) {
            let src = halved.as_deref().unwrap_or(samples);
            halved = Some(halve(src, rate as f32, hi));
            rate /= 2;
        }
        let samples = halved.as_deref().unwrap_or(samples);

        let sr = rate as f32;
        let fft_size = ((sr / TARGET_BIN_HZ).ceil() as usize)
            .next_power_of_two()
            .max(256);
        let hop = fft_size / 2;
        let bin_hz = sr / fft_size as f32;
        let k0 = ((lo / bin_hz).ceil() as usize).max(1);
        let k1 = ((hi / bin_hz).floor() as usize).min(fft_size / 2 - 1);
        if k1 < k0 + 4 || samples.len() < fft_size {
            return None;
        }
        let n_bins = k1 - k0 + 1;
        let n_frames = (samples.len() - fft_size) / hop + 1;
        if n_frames < 4 {
            return None;
        }

        let window = hann_window(fft_size);
        let wsum: f32 = window.iter().sum();
        // A full-scale sine reads 1 (0 dB).
        let norm = 4.0 / (wsum * wsum);
        let fft = plan_fft_forward(fft_size);
        let mut input = fft.make_input_vec();
        let mut output = fft.make_output_vec();
        let mut scratch = fft.make_scratch_vec();

        // Power, smoothed over 3 bins.
        let mut fsmooth = vec![0f32; n_frames * n_bins];
        let mut live = vec![true; n_frames];
        let mut row = vec![0f32; n_bins];
        for t in 0..n_frames {
            let frame = &samples[t * hop..t * hop + fft_size];
            for ((x, s), w) in input.iter_mut().zip(frame).zip(&window) {
                *x = s * w;
            }
            fft.process_with_scratch(&mut input, &mut output, &mut scratch)
                .ok()?;
            let mut peak = 0f32;
            for (p, c) in row.iter_mut().zip(&output[k0..=k1]) {
                *p = c.norm_sqr() * norm;
                peak = peak.max(*p);
            }
            live[t] = peak > SILENT_POWER;
            let out = &mut fsmooth[t * n_bins..(t + 1) * n_bins];
            out[0] = (row[0] + row[1]) / 2.0;
            out[n_bins - 1] = (row[n_bins - 2] + row[n_bins - 1]) / 2.0;
            for k in 1..n_bins - 1 {
                out[k] = (row[k - 1] + row[k] + row[k + 1]) / 3.0;
            }
        }
        if live.iter().filter(|&&l| l).count() < 4 {
            return None;
        }

        // Then over 3 frames, live frames only.
        let mut power = vec![0f32; fsmooth.len()];
        for t in 0..n_frames {
            if !live[t] {
                continue;
            }
            let prev = (t > 0 && live[t - 1]).then(|| t - 1);
            let next = (t + 1 < n_frames && live[t + 1]).then_some(t + 1);
            let count = 1.0 + prev.is_some() as u8 as f32 + next.is_some() as u8 as f32;
            let out = &mut power[t * n_bins..(t + 1) * n_bins];
            out.copy_from_slice(&fsmooth[t * n_bins..(t + 1) * n_bins]);
            for u in [prev, next].into_iter().flatten() {
                for (o, p) in out.iter_mut().zip(&fsmooth[u * n_bins..(u + 1) * n_bins]) {
                    *o += p;
                }
            }
            out.iter_mut().for_each(|o| *o /= count);
        }

        Some(Spectrum {
            rate,
            fft_size,
            hop,
            bin_hz,
            k0,
            n_bins,
            n_frames,
            power,
            live,
        })
    }

    /// For each frame, whether its middle is in one of `times` (seconds).
    fn frames_at(&self, times: &[(f64, f64)]) -> Vec<bool> {
        let middle = |t: usize| (t * self.hop + self.fft_size / 2) as f64 / f64::from(self.rate);
        (0..self.n_frames)
            .map(|t| {
                let m = middle(t);
                (times.iter()).any(|&(a, b)| a - HEARD_OFF_S <= m && m <= b + HEARD_OFF_S)
            })
            .collect()
    }

    /// Each bin's quiet, middle and loud level over the live frames, in dB.
    /// With `heard` the loud one is of those frames only: `None` for fewer
    /// than 4.
    fn levels(&self, heard: Option<&[bool]>) -> Option<Levels> {
        let live: Vec<usize> = (0..self.n_frames).filter(|&t| self.live[t]).collect();
        let n = live.len();
        let quiet_rank = ((n as f32 * QUIET_PERCENTILE) as usize).min(n - 1);
        let all_loud_rank = loud_rank(n);
        let middle_rank = n / 2;
        let heard: Option<Vec<usize>> =
            heard.map(|h| live.iter().copied().filter(|&t| h[t]).collect());
        if heard.as_ref().is_some_and(|h| h.len() < 4) {
            return None;
        }
        let mut heard_col = vec![0f32; heard.as_ref().map_or(0, Vec::len)];
        let mut col = vec![0f32; n];
        let mut quiet = vec![0f32; self.n_bins];
        let mut middle = vec![0f32; self.n_bins];
        let mut loud = vec![0f32; self.n_bins];
        for k in 0..self.n_bins {
            for (c, &t) in col.iter_mut().zip(&live) {
                *c = self.power[t * self.n_bins + k];
            }
            let [q, m, mut l] = select_ranks(&mut col, [quiet_rank, middle_rank, all_loud_rank]);
            if let Some(heard) = &heard {
                for (c, &t) in heard_col.iter_mut().zip(heard) {
                    *c = self.power[t * self.n_bins + k];
                }
                let rank = loud_rank(heard.len());
                [l] = select_ranks(&mut heard_col, [rank]);
            }
            quiet[k] = db(q);
            middle[k] = db(m);
            loud[k] = db(l);
        }
        Some(Levels {
            quiet,
            middle,
            loud,
        })
    }

    /// For each bin `j`, the windows of the background's peak removal that
    /// end and start at it: `BACKGROUND_OCTAVES` wide, at least 4 bins.
    fn background_windows(&self) -> Vec<(usize, usize)> {
        let r = 2f32.powf(BACKGROUND_OCTAVES);
        (0..self.n_bins)
            .map(|j| {
                let f = (self.k0 + j) as f32;
                let below = ((f - f / r).round() as usize).max(4);
                let above = ((f * r - f).round() as usize).max(4);
                (below, above)
            })
            .collect()
    }

    /// For each bin, its width on the mel scale, which spaces frequencies
    /// roughly as hearing (and BirdNET's input) does.
    fn mel_widths(&self) -> Vec<f32> {
        (0..self.n_bins)
            .map(|k| {
                let f = (self.k0 + k) as f32 * self.bin_hz;
                2595.0 / std::f32::consts::LN_10 / (700.0 + f) * self.bin_hz
            })
            .collect()
    }

    /// The frequency of bin `k` of the band.
    fn hz(&self, k: usize) -> f32 {
        (self.k0 + k) as f32 * self.bin_hz
    }

    /// Frame by frame, the power in the bins of `parts` against the
    /// background's, in dB. Silent frames are minus infinity.
    fn envelope(&self, parts: &[(usize, usize)], background: &[f32]) -> Vec<f32> {
        let base: f32 = parts
            .iter()
            .flat_map(|&(lo, hi)| &background[lo..=hi])
            .map(|b| 10f32.powf(b / 10.0))
            .sum();
        (0..self.n_frames)
            .map(|t| {
                if !self.live[t] {
                    return f32::NEG_INFINITY;
                }
                let row = &self.power[t * self.n_bins..(t + 1) * self.n_bins];
                let p: f32 = parts
                    .iter()
                    .map(|&(lo, hi)| row[lo..=hi].iter().sum::<f32>())
                    .sum();
                db(p / base)
            })
            .collect()
    }

    /// The mean level of each bin of `parts` over the background, in dB, in
    /// the frames `of`.
    fn mean_excess(
        &self,
        parts: &[(usize, usize)],
        background: &[f32],
        of: impl Iterator<Item = usize>,
    ) -> Vec<f32> {
        let bins = || parts.iter().flat_map(|&(lo, hi)| lo..=hi);
        let mut sum = vec![0f32; bins().count()];
        let mut n = 0;
        for t in of {
            let row = &self.power[t * self.n_bins..(t + 1) * self.n_bins];
            for (s, k) in sum.iter_mut().zip(bins()) {
                *s += row[k];
            }
            n += 1;
        }
        (sum.iter().zip(bins()))
            .map(|(s, k)| db(s / n.max(1) as f32) - background[k])
            .collect()
    }

    /// First and last frame of the sound in the bins of `parts`. With `heard`,
    /// the frames it is known to be in, first and last of each of its parts,
    /// [`APART_S`] between them: those that have some of the frames, and those
    /// that sound alike.
    fn times(
        &self,
        parts: &[(usize, usize)],
        background: &[f32],
        spread: f32,
        heard: Option<&[bool]>,
    ) -> Vec<(usize, usize)> {
        let x = self.envelope(parts, background);
        let is_heard = |t: usize| heard.is_none_or(|h| h[t]);
        let mut sorted: Vec<f32> = (x.iter().enumerate())
            .filter(|&(t, v)| v.is_finite() && is_heard(t))
            .map(|(_, &v)| v)
            .collect();
        if sorted.is_empty() {
            return Vec::new();
        }
        let rank = loud_rank(sorted.len());
        let (_, x_loud, _) = sorted.select_nth_unstable_by(rank, f32::total_cmp);
        let threshold = (*x_loud - TIME_RANGE_DB).max(spread);

        // Without `heard`, all of it is one part.
        let apart = heard.map_or(usize::MAX, |_| {
            (APART_S * f64::from(self.rate) / self.hop as f64) as usize
        });
        let mut found: Vec<(usize, usize)> = Vec::new();
        let mut run = 0usize;
        for (t, &v) in x.iter().enumerate() {
            if v < threshold {
                run = 0;
                continue;
            }
            run += 1;
            if run < MIN_RUN_FRAMES {
                continue;
            }
            let start = t + 1 - run;
            match found.last_mut() {
                Some(part) if start - part.1.min(start) <= apart => part.1 = t,
                _ => found.push((start, t)),
            }
        }
        let has_heard = |&(first, last): &(usize, usize)| (first..=last).any(is_heard);
        let own: Vec<(usize, usize)> = found.iter().copied().filter(has_heard).collect();
        if own.is_empty() || own.len() == found.len() {
            return own;
        }
        let loud = |(first, last): (usize, usize)| (first..=last).filter(|&t| x[t] >= threshold);
        let of_own = self.mean_excess(parts, background, own.iter().copied().flat_map(loud));
        found.retain(|part| {
            has_heard(part)
                || of_own.len() < ALIKE_BINS
                || correlation(&self.mean_excess(parts, background, loud(*part)), &of_own)
                    >= ALIKE_CORRELATION
        });
        found
    }
}

/// Power to dB, floored at `FLOOR_DB`.
fn db(p: f32) -> f32 {
    (10.0 * p.max(1e-30).log10()).max(FLOOR_DB)
}

/// The values that would be at `ranks` if `v` were sorted. Reorders `v`.
fn select_ranks<const N: usize>(v: &mut [f32], ranks: [usize; N]) -> [f32; N] {
    let mut order: [usize; N] = std::array::from_fn(|i| i);
    order.sort_by_key(|&i| ranks[i]);
    let mut out = [0f32; N];
    // `rest` holds the values of rank `base` and up.
    let mut rest = v;
    let mut base = 0;
    let mut last: Option<(usize, f32)> = None;
    for i in order {
        let r = ranks[i];
        if let Some((_, value)) = last.filter(|&(lr, _)| lr == r) {
            out[i] = value;
            continue;
        }
        let (_, x, after) = rest.select_nth_unstable_by(r - base, f32::total_cmp);
        out[i] = *x;
        last = Some((r, *x));
        rest = after;
        base = r + 1;
    }
    out
}

/// Rank of the loud level among `n` sorted values.
fn loud_rank(n: usize) -> usize {
    let top = ((n as f32 * LOUD_SHARE).round() as usize).clamp(LOUD_MIN_FRAMES, LOUD_MAX_FRAMES);
    n.saturating_sub(1 + top)
}

/// Halve the sample rate, keeping 0 to `hi` Hz. A half-band FIR (Blackman
/// window, about 74 dB down) only has to stop what would fold back below
/// `hi`, which starts at `rate / 2 - hi`, so it needs few taps. Centred, so
/// no delay.
fn halve(x: &[f32], rate: f32, hi: f32) -> Vec<f32> {
    // Blackman: transition width about 5.5 / taps of the rate.
    let transition = (rate / 2.0 - 2.0 * hi).max(rate / 64.0);
    let mut half_len = (2.75 * rate / transition).ceil() as usize;
    if half_len.is_multiple_of(2) {
        half_len += 1;
    }
    // Taps at odd offsets 1, 3, .. half_len (the even ones are zero).
    let span = (half_len + 1) as f32;
    let mut taps: Vec<(usize, f32)> = (1..=half_len)
        .step_by(2)
        .map(|j| {
            let sinc = (std::f32::consts::FRAC_PI_2 * j as f32).sin()
                / (std::f32::consts::FRAC_PI_2 * j as f32);
            let w = 0.42
                + 0.5 * (std::f32::consts::PI * j as f32 / span).cos()
                + 0.08 * (std::f32::consts::TAU * j as f32 / span).cos();
            (j, 0.5 * sinc * w)
        })
        .collect();
    let gain = 0.5 + 2.0 * taps.iter().map(|t| t.1).sum::<f32>();
    taps.iter_mut().for_each(|t| t.1 /= gain);
    let centre = 0.5 / gain;

    // Polyphase: y[m] = centre * x[2m] + sum over taps of
    // h * (x[2m - j] + x[2m + j]), and the odd samples x[2m -/+ j] are
    // odd[m - (j + 1) / 2] and odd[m + (j - 1) / 2]. A block of outputs at a
    // time, the odd samples it needs are copied to a buffer padded with zeros,
    // so every tap is one pass over contiguous memory that stays in cache.
    const BLOCK: usize = 4096;
    let pad = half_len.div_ceil(2) + 1;
    let n_odd = x.len() / 2;
    let n_out = x.len().div_ceil(2);
    let mut y = Vec::with_capacity(n_out);
    let mut odd = vec![0f32; BLOCK + 2 * pad];
    for m0 in (0..n_out).step_by(BLOCK) {
        let m1 = (m0 + BLOCK).min(n_out);
        // odd[i] holds odd sample m0 - pad + i.
        for (i, o) in odd[..m1 - m0 + 2 * pad].iter_mut().enumerate() {
            let k = (m0 + i).wrapping_sub(pad);
            *o = if k < n_odd { x[2 * k + 1] } else { 0.0 };
        }
        let start = y.len();
        y.extend(
            x[2 * m0..]
                .iter()
                .step_by(2)
                .take(m1 - m0)
                .map(|v| centre * v),
        );
        let block = &mut y[start..];
        for &(j, h) in &taps {
            let before = &odd[pad - j.div_ceil(2)..];
            let after = &odd[pad + (j - 1) / 2..];
            for ((y, a), b) in block.iter_mut().zip(before).zip(after) {
                *y += h * (a + b);
            }
        }
    }
    y
}

/// Grey-scale opening across frequency: each bin takes the highest of the
/// minimums of all windows that contain it. Bin `j` has two windows,
/// `win[j].0` bins ending at `j` and `win[j].1` bins starting at it, so every
/// bin is the edge of some window. Removes peaks narrower than the windows and
/// keeps wider plateaus whole, sloping edges included.
fn opening(v: &[f32], win: &[(usize, usize)]) -> Vec<f32> {
    let n = v.len();
    let mut out = vec![f32::NEG_INFINITY; n];
    let mut apply = |a: usize, b: usize| {
        let m = v[a..=b].iter().copied().fold(f32::INFINITY, f32::min);
        for o in &mut out[a..=b] {
            *o = o.max(m);
        }
    };
    for (j, &(below, above)) in win.iter().enumerate() {
        apply(j.saturating_sub(below), j);
        apply(j, (j + above).min(n - 1));
    }
    out
}

/// A sound that stands out.
struct Sound {
    /// Its frequency regions (bin ranges), without the hidden ones.
    regions: Vec<(usize, usize)>,
    /// Its loudest frequency, in Hz.
    peak_hz: f32,
    /// It is loudest where it touches a louder sound, so it is only the edge of
    /// that one.
    is_edge: bool,
    /// How prominent it is: excess above the noise, summed over the mel scale.
    score: f32,
}

/// The sound that [`pick_sound`] chose, as bin ranges.
struct Picked {
    /// What the box is round.
    regions: Vec<(usize, usize)>,
    /// What its times are measured on.
    times_of: Vec<(usize, usize)>,
}

/// The most prominent of `sounds`, or the one in the ranges `at_hz` (see
/// [`estimate_heard`]).
fn pick_sound(
    spec: &Spectrum,
    excess: &[f32],
    spread: f32,
    sounds: Vec<Sound>,
    at_hz: &[(f32, f32)],
) -> Option<Picked> {
    let whole = |s: Sound| Picked {
        times_of: s.regions.clone(),
        regions: s.regions,
    };
    let Some((lowest, highest)) = outer(at_hz) else {
        let most = (sounds.into_iter()).max_by(|a, b| a.score.total_cmp(&b.score))?;
        return Some(whole(most));
    };
    let weights = spec.mel_widths();
    // As `Sound::score`, of the bins inside the ranges.
    let score_inside = |s: &Sound| -> f32 {
        let bins = (s.regions.iter()).flat_map(|&(lo, hi)| lo..=hi);
        bins.filter(|&k| is_in(at_hz, spec.hz(k)))
            .map(|k| (excess[k] - spread).max(0.0) * weights[k])
            .sum()
    };
    let is_loudest_inside = |s: &Sound| is_in(at_hz, s.peak_hz) && !s.is_edge;
    let sound = (sounds.into_iter())
        .map(|s| (is_loudest_inside(&s), score_inside(&s), s))
        .filter(|(_, score, _)| *score > 0.0)
        .max_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))?
        .2;
    if is_loudest_inside(&sound) {
        return Some(whole(sound));
    }
    let cut = |keep: &dyn Fn(f32) -> bool| -> Vec<(usize, usize)> {
        (sound.regions.iter())
            .filter_map(|&(lo, hi)| {
                let mut kept = (lo..=hi).filter(|&k| keep(spec.hz(k)));
                let first = kept.next()?;
                Some((first, kept.next_back().unwrap_or(first)))
            })
            .collect()
    };
    let near = lowest / NEAR_RANGES..=highest * NEAR_RANGES;
    Some(Picked {
        regions: cut(&|hz| near.contains(&hz)),
        times_of: cut(&|hz| is_in(at_hz, hz)),
    })
}

/// The sounds that stand out.
///
/// Regions that rise and fall together are one sound: harmonics, or a
/// broadband sound in pieces. Only regions that come and go are grouped this
/// way, as steady ones rise and fall together whenever the whole recording's
/// level does. A region next to a louder one that belongs with it is that
/// sound's flank. Members whose peak is more than `EXTEND_DB` below the
/// group's first (loudest) peak, and flanks, belong to the sound but are left
/// out of its box, as for the bins of one region.
fn find_sounds(spec: &Spectrum, excess: &[f32], background: &[f32], spread: f32) -> Vec<Sound> {
    let regions = find_regions(excess, spread);
    let n = regions.len();
    let weights = spec.mel_widths();
    let score = |i: usize| -> f32 {
        let (lo, hi) = regions[i];
        (lo..=hi)
            .map(|k| (excess[k] - spread).max(0.0) * weights[k])
            .sum()
    };
    let peak = |i: usize| {
        let (lo, hi) = regions[i];
        excess[lo..=hi].iter().copied().fold(f32::MIN, f32::max)
    };
    let envelopes: Vec<Vec<f32>> = regions
        .iter()
        .map(|r| spec.envelope(&[*r], background))
        .collect();
    let pulsed: Vec<bool> = envelopes.iter().map(|e| swing(e) >= PULSED_DB).collect();
    let together = |a: usize, b: usize| {
        if pulsed[a] && pulsed[b] {
            correlation(&envelopes[a], &envelopes[b]) >= SAME_SOUND_CORRELATION
        } else {
            !pulsed[a] && !pulsed[b]
        }
    };
    let touching = |a: usize, b: usize| {
        let ((a_lo, a_hi), (b_lo, b_hi)) = (regions[a], regions[b]);
        a_hi + 1 + MAX_GAP_BINS >= b_lo && b_hi + 1 + MAX_GAP_BINS >= a_lo
    };

    // Regions come loudest peak first.
    let mut group: Vec<Option<usize>> = vec![None; n];
    let mut hidden = vec![false; n];
    for seed in 0..n {
        if group[seed].is_some() {
            continue;
        }
        if let Some(j) = (0..seed).find(|&j| touching(j, seed) && together(j, seed)) {
            group[seed] = group[j];
            hidden[seed] = true;
            continue;
        }
        group[seed] = Some(seed);
        if !pulsed[seed] {
            continue;
        }
        for other in seed + 1..n {
            if group[other].is_none() && pulsed[other] && together(seed, other) {
                group[other] = Some(seed);
                hidden[other] = peak(other) < peak(seed) - EXTEND_DB;
            }
        }
    }
    let members = |g: usize| -> Vec<usize> {
        (0..n)
            .filter(|&i| group[i] == Some(g) && !hidden[i])
            .collect()
    };
    // Hidden regions are left out of the box but count towards the score.
    let group_score = |g: usize| {
        (0..n)
            .filter(|&i| group[i] == Some(g))
            .map(score)
            .sum::<f32>()
    };
    let loudest = |i: usize| {
        let (lo, hi) = regions[i];
        (lo..=hi).max_by(|&a, &b| excess[a].total_cmp(&excess[b]))
    };
    let is_edge = |g: usize| {
        let top = loudest(g).unwrap_or(regions[g].0);
        (0..g).any(|j| {
            let (lo, hi) = regions[j];
            let near = lo <= top + 1 + MAX_GAP_BINS && top <= hi + 1 + MAX_GAP_BINS;
            near && group[j] != Some(g)
        })
    };
    (0..n)
        .filter(|&i| group[i] == Some(i))
        .map(|g| Sound {
            regions: members(g).into_iter().map(|i| regions[i]).collect(),
            peak_hz: spec.hz(loudest(g).unwrap_or(regions[g].0)),
            is_edge: is_edge(g),
            score: group_score(g),
        })
        .collect()
}

/// How far an envelope's loud frames are above its quiet ones, in dB.
fn swing(env: &[f32]) -> f32 {
    let mut v: Vec<f32> = env.iter().copied().filter(|x| x.is_finite()).collect();
    if v.len() < 4 {
        return 0.0;
    }
    let quiet_rank = (v.len() as f32 * QUIET_PERCENTILE) as usize;
    let rank = loud_rank(v.len());
    let loud = *v.select_nth_unstable_by(rank, f32::total_cmp).1;
    let quiet = *v.select_nth_unstable_by(quiet_rank, f32::total_cmp).1;
    loud - quiet
}

/// Pearson correlation of two envelopes over the frames where both are
/// finite.
fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let pairs: Vec<(f32, f32)> = a
        .iter()
        .zip(b)
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .map(|(x, y)| (*x, *y))
        .collect();
    let n = pairs.len() as f32;
    if n < 3.0 {
        return 0.0;
    }
    let (ma, mb) = pairs
        .iter()
        .fold((0.0, 0.0), |(sa, sb), (x, y)| (sa + x / n, sb + y / n));
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in &pairs {
        sab += (x - ma) * (y - mb);
        saa += (x - ma) * (x - ma);
        sbb += (y - mb) * (y - mb);
    }
    if saa <= 0.0 || sbb <= 0.0 {
        return 0.0;
    }
    sab / (saa * sbb).sqrt()
}

/// Frequency regions that stand out, as bin ranges, loudest peak first. Each
/// grows from the highest excess not yet in a region, down and up while the
/// excess stays within `EXTEND_DB` of its peak and `KEEP_DB` above the noise.
fn find_regions(excess: &[f32], spread: f32) -> Vec<(usize, usize)> {
    let n = excess.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| excess[b].total_cmp(&excess[a]));
    let mut taken = vec![false; n];
    let mut regions = Vec::new();
    for peak in order {
        if excess[peak] < spread + DETECT_DB || regions.len() == MAX_REGIONS {
            break;
        }
        if taken[peak] {
            continue;
        }
        let keep = (excess[peak] - EXTEND_DB).max(spread + KEEP_DB);
        let extend = |step: &dyn Fn(usize) -> Option<usize>| {
            let mut edge = peak;
            let mut k = peak;
            let mut gap = 0;
            while let Some(next) = step(k) {
                if taken[next] {
                    break;
                }
                k = next;
                if excess[k] >= keep {
                    edge = k;
                    gap = 0;
                } else {
                    gap += 1;
                    if gap > MAX_GAP_BINS {
                        break;
                    }
                }
            }
            edge
        };
        let lo = extend(&|k| k.checked_sub(1));
        let hi = extend(&|k| (k + 1 < n).then_some(k + 1));
        taken[lo..=hi].iter_mut().for_each(|t| *t = true);
        regions.push((lo, hi));
    }
    regions
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const BAND: (f32, f32) = (250.0, 15_000.0);

    struct Rng(u32);
    impl Rng {
        /// Roughly Gaussian, unit variance (sum of 4 uniforms).
        fn gauss(&mut self) -> f32 {
            let mut s = 0.0;
            for _ in 0..4 {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 17;
                self.0 ^= self.0 << 5;
                s += self.0 as f32 / u32::MAX as f32 - 0.5;
            }
            s * 3f32.sqrt()
        }
    }

    fn hiss(n: usize, rms: f32, seed: u32) -> Vec<f32> {
        let mut r = Rng(seed);
        (0..n).map(|_| r.gauss() * rms).collect()
    }

    fn tone(n: usize, sr: u32, hz: f32, amp: f32) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (std::f64::consts::TAU * hz as f64 * i as f64 / sr as f64).sin() as f32)
            .collect()
    }

    /// Noise band-passed to `lo..hi` Hz, with unit-ish level, by summing
    /// sines at random phases every 10 Hz.
    fn band_noise(n: usize, sr: u32, lo: f32, hi: f32, amp: f32, seed: u32) -> Vec<f32> {
        let mut r = Rng(seed);
        let mut out = vec![0f32; n];
        let mut f = lo;
        let mut count = 0;
        while f <= hi {
            let ph = r.gauss() * 3.0;
            let w = TAU * f / sr as f32;
            for (i, o) in out.iter_mut().enumerate() {
                *o += (w * i as f32 + ph).sin();
            }
            f += 10.0;
            count += 1;
        }
        let g = amp / (count as f32 / 2.0).sqrt();
        out.iter_mut().for_each(|o| *o *= g);
        out
    }

    fn add(a: &mut [f32], b: &[f32], at: usize) {
        for (x, y) in a[at..].iter_mut().zip(b) {
            *x += y;
        }
    }

    /// Raised-cosine gate: 1 inside `start..end` samples, 5 ms ramps.
    fn gate(x: &mut [f32], sr: u32, start: usize, end: usize) {
        let ramp = (sr as usize / 200).max(1);
        for (i, v) in x.iter_mut().enumerate() {
            let g = if i < start || i >= end {
                0.0
            } else {
                let d = (i - start).min(end - 1 - i);
                if d >= ramp {
                    1.0
                } else {
                    0.5 - 0.5 * (std::f32::consts::PI * d as f32 / ramp as f32).cos()
                }
            };
            *v *= g;
        }
    }

    #[test]
    fn steady_tone_gives_a_narrow_box_over_the_whole_stretch() {
        let sr = 48_000;
        let n = 3 * sr as usize;
        let mut x = hiss(n, 0.01, 1);
        add(&mut x, &tone(n, sr, 4_500.0, 0.1), 0);
        let b = estimate(&x, sr, BAND).expect("a box");
        assert!(b.lo_hz >= 4_300.0 && b.hi_hz <= 4_700.0, "{b:?}");
        assert!(b.lo_hz <= 4_500.0 && b.hi_hz >= 4_500.0, "{b:?}");
        assert!(b.start_s < 0.05 && b.end_s > 2.95, "{b:?}");
    }

    #[test]
    fn noise_burst_gives_its_band_and_times() {
        let sr = 48_000;
        let n = 3 * sr as usize;
        let mut x = hiss(n, 0.005, 2);
        let mut burst = band_noise(sr as usize, sr, 2_000.0, 3_000.0, 0.2, 3);
        gate(&mut burst, sr, 0, sr as usize);
        add(&mut x, &burst, sr as usize);
        let b = estimate(&x, sr, BAND).expect("a box");
        assert!(
            (b.start_s - 1.0).abs() < 0.1 && (b.end_s - 2.0).abs() < 0.1,
            "{b:?}"
        );
        assert!(
            (b.lo_hz - 2_000.0).abs() < 200.0 && (b.hi_hz - 3_000.0).abs() < 200.0,
            "{b:?}"
        );
    }

    #[test]
    fn pulsed_tone_box_spans_the_pulses() {
        let sr = 44_100;
        let n = 3 * sr as usize;
        let mut x = hiss(n, 0.005, 4);
        // 40 ms pulses of 3.2 kHz every 200 ms from 0.6 s to 2.2 s.
        let len = (0.04 * sr as f32) as usize;
        for p in 0..9 {
            let at = ((0.6 + 0.2 * p as f32) * sr as f32) as usize;
            let mut pulse = tone(len, sr, 3_200.0, 0.1);
            gate(&mut pulse, sr, 0, len);
            add(&mut x, &pulse, at);
        }
        let b = estimate(&x, sr, BAND).expect("a box");
        assert!(
            (b.start_s - 0.6).abs() < 0.1 && (b.end_s - 2.24).abs() < 0.1,
            "{b:?}"
        );
        assert!(b.lo_hz >= 2_900.0 && b.hi_hz <= 3_500.0, "{b:?}");
    }

    /// A quiet 4 kHz sound at 2, 6 and 9 s, and a loud 1.5 kHz one at 4 s.
    fn two_species() -> (Vec<f32>, u32) {
        let sr = 48_000;
        let mut x = hiss(12 * sr as usize, 0.002, 21);
        for (at, secs, hz, amp) in [
            (2.0, 0.5, 4_000.0, 0.03),
            (4.0, 1.0, 1_500.0, 0.3),
            (6.0, 0.5, 4_000.0, 0.03),
            (9.0, 0.5, 4_000.0, 0.03),
        ] {
            let len = (secs * sr as f32) as usize;
            let mut s = tone(len, sr, hz, amp);
            gate(&mut s, sr, 0, len);
            add(&mut x, &s, (at * sr as f32) as usize);
        }
        (x, sr)
    }

    #[test]
    fn a_sound_heard_at_known_times_has_a_box_for_each_of_them() {
        let (x, sr) = two_species();
        // As the steps of a model have them: a part of a sound, to 1/3 s. The
        // one at 6 s is at none of them, but is the same sound.
        let b = estimate_heard(&x, sr, BAND, &[(2.0, 2.333), (9.0, 9.333)], &[]);
        assert_eq!(b.len(), 3, "{b:?}");
        for (b, at) in b.iter().zip([2.0, 6.0, 9.0]) {
            assert!(
                (b.start_s - at).abs() < 0.1 && (b.end_s - at - 0.5).abs() < 0.1,
                "{b:?}"
            );
            assert!(b.lo_hz > 3_700.0 && b.hi_hz < 4_300.0, "{b:?}");
        }
        let b = estimate_heard(&x, sr, BAND, &[(4.333, 4.667)], &[]);
        assert_eq!(b.len(), 1, "{b:?}");
        assert!(b[0].lo_hz < 1_500.0 && b[0].hi_hz < 1_800.0, "{b:?}");
        assert!((b[0].start_s - 4.0).abs() < 0.1 && (b[0].end_s - 5.0).abs() < 0.1);
        // The most prominent sound of all is the loud one.
        assert!(estimate(&x, sr, BAND).expect("a box").hi_hz < 1_800.0);
    }

    #[test]
    fn another_sound_in_the_same_band_has_no_box() {
        // Stacks of harmonics of two species, in the same band.
        let sr = 48_000;
        let mut x = hiss(9 * sr as usize, 0.002, 22);
        let len = sr as usize / 2;
        for (at, base) in [(1.0, 700.0), (4.0, 1_000.0), (7.0, 700.0)] {
            let mut s = vec![0f32; len];
            for k in 1..=5 {
                add(&mut s, &tone(len, sr, base * k as f32, 0.05), 0);
            }
            gate(&mut s, sr, 0, len);
            add(&mut x, &s, (at * sr as f32) as usize);
        }
        let b = estimate_heard(&x, sr, BAND, &[(1.0, 1.333)], &[]);
        let starts: Vec<f64> = b.iter().map(|b| b.start_s.round()).collect();
        assert_eq!(starts, [1.0, 7.0], "{b:?}");
    }

    #[test]
    fn no_sound_at_the_known_times_gives_none() {
        let (x, sr) = two_species();
        assert_eq!(
            estimate_heard(&x, sr, BAND, &[(7.0, 7.667)], &[]),
            Vec::new()
        );
        assert_eq!(estimate_heard(&x, sr, BAND, &[], &[]), Vec::new());
        assert_eq!(
            estimate_heard(&[], sr, BAND, &[(0.0, 1.0)], &[]),
            Vec::new()
        );
    }

    #[test]
    fn the_sound_is_where_the_model_heard_it() {
        // A quiet low call, at the same time as a louder and wider sound high
        // up, which also sounds at other times.
        let sr = 48_000;
        let mut x = hiss(3 * sr as usize, 0.002, 23);
        for (at, secs, lo, hi, amp, seed) in [
            (1.0, 0.5, 700.0, 1_000.0, 0.02, 24),
            (0.8, 1.0, 4_000.0, 9_000.0, 0.2, 25),
            (2.2, 0.6, 4_000.0, 9_000.0, 0.2, 26),
        ] {
            let len = (secs * sr as f32) as usize;
            let mut s = band_noise(len, sr, lo, hi, amp, seed);
            gate(&mut s, sr, 0, len);
            add(&mut x, &s, (at * sr as f32) as usize);
        }
        let heard = [(1.0, 1.333)];
        let loud = estimate_heard(&x, sr, BAND, &heard, &[]);
        assert!(loud.len() == 1 && loud[0].lo_hz > 3_500.0, "{loud:?}");
        let b = estimate_heard(&x, sr, BAND, &heard, &[(0.0, 900.0), (500.0, 2_000.0)]);
        assert_eq!(b.len(), 1, "{b:?}");
        assert!(b[0].lo_hz > 550.0 && b[0].hi_hz < 1_150.0, "{b:?}");
        assert!((b[0].start_s - 1.0).abs() < 0.1 && (b[0].end_s - 1.5).abs() < 0.1);
        // Nothing stands out where it was heard.
        let none_there = estimate_heard(&x, sr, BAND, &heard, &[(1_800.0, 2_700.0)]);
        assert_eq!(none_there, Vec::new());
        // Every frequency: also as without.
        assert_eq!(
            estimate_heard(&x, sr, BAND, &heard, &[(0.0, 15_000.0)]),
            loud
        );
    }

    #[test]
    fn white_noise_gives_none() {
        for (sr, secs) in [(48_000u32, 3usize), (48_000, 30), (384_000, 3), (22_050, 3)] {
            for seed in [5, 6, 7] {
                let x = hiss(sr as usize * secs, 0.05, seed);
                assert_eq!(
                    estimate(&x, sr, BAND),
                    None,
                    "{sr} Hz, {secs} s, seed {seed}"
                );
            }
        }
    }

    #[test]
    fn sloped_noise_gives_none() {
        // Brown-ish noise: leaky integral of white noise, steep slope.
        let sr = 48_000;
        let w = hiss(3 * sr as usize, 0.05, 8);
        let mut acc = 0.0;
        let x: Vec<f32> = w
            .iter()
            .map(|v| {
                acc = 0.98 * acc + v;
                acc
            })
            .collect();
        assert_eq!(estimate(&x, sr, BAND), None);
    }

    #[test]
    fn digital_silence_gives_none() {
        assert_eq!(estimate(&vec![0.0; 3 * 48_000], 48_000, BAND), None);
        assert_eq!(estimate(&[], 48_000, BAND), None);
        assert_eq!(estimate(&[0.1; 100], 48_000, BAND), None);
    }

    #[test]
    fn noise_after_digital_silence_gives_none() {
        let sr = 48_000;
        let mut x = vec![0.0; 3 * sr as usize];
        add(&mut x, &hiss(2 * sr as usize, 0.05, 9), sr as usize);
        assert_eq!(estimate(&x, sr, BAND), None);
    }

    #[test]
    fn high_sample_rate() {
        let sr = 384_000;
        let n = 3 * sr as usize;
        let mut x = hiss(n, 0.005, 10);
        // A loud bat-like tone far above the band must not matter.
        add(&mut x, &tone(n, sr, 45_000.0, 0.5), 0);
        let mut burst = tone(sr as usize / 2, sr, 6_000.0, 0.1);
        gate(&mut burst, sr, 0, sr as usize / 2);
        add(&mut x, &burst, sr as usize);
        let b = estimate(&x, sr, BAND).expect("a box");
        assert!(
            (b.start_s - 1.0).abs() < 0.1 && (b.end_s - 1.5).abs() < 0.1,
            "{b:?}"
        );
        assert!(b.lo_hz >= 5_700.0 && b.hi_hz <= 6_300.0, "{b:?}");
    }

    #[test]
    fn broadband_burst_gives_a_wide_box() {
        let sr = 48_000;
        let n = 3 * sr as usize;
        let mut x = hiss(n, 0.002, 11);
        let mut burst = band_noise(sr as usize, sr, 1_000.0, 10_000.0, 0.2, 12);
        gate(&mut burst, sr, 0, sr as usize);
        add(&mut x, &burst, sr as usize / 2);
        let b = estimate(&x, sr, BAND).expect("a box");
        assert!(b.lo_hz < 1_500.0 && b.hi_hz > 9_000.0, "{b:?}");
        assert!(
            (b.start_s - 0.5).abs() < 0.1 && (b.end_s - 1.5).abs() < 0.1,
            "{b:?}"
        );
    }

    #[test]
    fn steady_broadband_sound_gives_none_or_the_whole_sound() {
        let sr = 48_000;
        let n = 3 * sr as usize;
        let mut x = hiss(n, 0.002, 13);
        add(&mut x, &band_noise(n, sr, 2_000.0, 8_000.0, 0.2, 14), 0);
        if let Some(b) = estimate(&x, sr, BAND) {
            assert!(b.lo_hz < 2_500.0 && b.hi_hz > 7_500.0, "a sliver: {b:?}");
        }
    }

    #[test]
    fn halving_keeps_the_band_and_stops_what_would_fold_into_it() {
        let sr = 96_000;
        let n = sr as usize;
        let rms = |v: &[f32]| {
            (v[1000..v.len() - 1000].iter().map(|s| s * s).sum::<f32>() / (v.len() - 2000) as f32)
                .sqrt()
        };
        let kept = halve(&tone(n, sr, 10_000.0, 0.5), sr as f32, 15_000.0);
        assert_eq!(kept.len(), n / 2);
        let db_kept = 20.0 * (rms(&kept) / (0.5 / 2f32.sqrt())).log10();
        assert!(db_kept.abs() < 0.1, "{db_kept} dB");
        // 40 kHz would fold to 8 kHz at 48 kHz.
        let folded = halve(&tone(n, sr, 40_000.0, 0.5), sr as f32, 15_000.0);
        let db_folded = 20.0 * (rms(&folded) / (0.5 / 2f32.sqrt())).log10();
        assert!(db_folded < -60.0, "{db_folded} dB");
    }

    #[test]
    fn band_above_nyquist_is_clamped() {
        let sr = 16_000;
        let n = 3 * sr as usize;
        let mut x = hiss(n, 0.01, 15);
        add(&mut x, &tone(n, sr, 4_500.0, 0.1), 0);
        let b = estimate(&x, sr, BAND).expect("a box");
        assert!(b.lo_hz >= 4_300.0 && b.hi_hz <= 4_700.0, "{b:?}");
        assert_eq!(estimate(&x, sr, (9_000.0, 15_000.0)), None);
    }

    #[test]
    fn harmonics_that_pulse_together_share_one_box() {
        let sr = 48_000;
        let n = 3 * sr as usize;
        let mut x = hiss(n, 0.002, 17);
        // 100 ms calls every 300 ms, fundamental 1.5 kHz and two harmonics.
        let len = sr as usize / 10;
        for p in 0..8 {
            let mut call = tone(len, sr, 1_500.0, 0.1);
            add(&mut call, &tone(len, sr, 3_000.0, 0.05), 0);
            add(&mut call, &tone(len, sr, 4_500.0, 0.03), 0);
            gate(&mut call, sr, 0, len);
            add(&mut x, &call, sr as usize * 3 / 10 * (p + 1));
        }
        let b = estimate(&x, sr, BAND).expect("a box");
        assert!(b.lo_hz > 1_300.0 && b.lo_hz < 1_500.0, "{b:?}");
        assert!(b.hi_hz > 4_500.0 && b.hi_hz < 4_700.0, "{b:?}");
        assert!(
            (b.start_s - 0.3).abs() < 0.1 && (b.end_s - 2.5).abs() < 0.1,
            "{b:?}"
        );
    }

    #[test]
    fn a_steady_tone_does_not_join_a_pulsed_sound() {
        let sr = 48_000;
        let n = 3 * sr as usize;
        let mut x = hiss(n, 0.002, 18);
        add(&mut x, &tone(n, sr, 9_000.0, 0.02), 0);
        let mut burst = band_noise(sr as usize, sr, 2_000.0, 5_000.0, 0.2, 19);
        gate(&mut burst, sr, 0, sr as usize);
        add(&mut x, &burst, sr as usize);
        let b = estimate(&x, sr, BAND).expect("a box");
        assert!(b.hi_hz < 5_500.0 && b.lo_hz > 1_500.0, "{b:?}");
    }

    #[test]
    fn a_low_call_that_touches_a_louder_sound_has_its_own_box() {
        // At the same times, so they are found as one sound, loudest at 5 kHz.
        let sr = 48_000;
        let mut x = hiss(6 * sr as usize, 0.002, 27);
        for (lo, hi, amp, seed) in [(500.0, 2_000.0, 0.04, 28), (1_900.0, 9_000.0, 0.4, 29)] {
            for at in [1.0, 4.0] {
                let len = sr as usize / 2;
                let mut s = band_noise(len, sr, lo, hi, amp, seed);
                gate(&mut s, sr, 0, len);
                add(&mut x, &s, (at * sr as f32) as usize);
            }
        }
        let heard = [(1.0, 1.333), (4.0, 4.333)];
        let all = estimate_heard(&x, sr, BAND, &heard, &[]);
        assert!(
            all.iter().all(|b| b.lo_hz < 700.0 && b.hi_hz > 8_000.0),
            "{all:?}"
        );
        let b = estimate_heard(&x, sr, BAND, &heard, &[(0.0, 900.0)]);
        assert_eq!(b.len(), 2, "{b:?}");
        assert!(
            b.iter().all(|b| b.lo_hz < 700.0 && b.hi_hz < 1_900.0),
            "{b:?}"
        );
        assert!((b[0].start_s - 1.0).abs() < 0.1 && (b[0].end_s - 1.5).abs() < 0.1);
    }

    /// 6 s with a call and a louder sound over it, for some seeds. Each is the
    /// lowest and highest frequency in Hz, and the start and end in seconds.
    fn under_a_louder_sound(call: [f32; 4], louder: [f32; 4]) -> impl Iterator<Item = Vec<f32>> {
        let sr = 48_000;
        (0..6).map(move |seed| {
            let mut x = hiss(6 * sr as usize, 0.002, 40 + seed);
            for ([lo, hi, from, to], amp, seed) in
                [(call, 0.04, 60 + seed), (louder, 0.4, 80 + seed)]
            {
                let len = ((to - from) * sr as f32) as usize;
                let mut s = band_noise(len, sr, lo, hi, amp, seed);
                gate(&mut s, sr, 0, len);
                add(&mut x, &s, (from * sr as f32) as usize);
            }
            x
        })
    }

    #[test]
    fn the_thin_edge_of_a_longer_sound_is_not_the_call() {
        // The louder sound starts before the call and ends after it.
        let scenes = under_a_louder_sound([300.0, 900.0, 1.0, 1.5], [1_000.0, 9_000.0, 0.9, 1.7]);
        for x in scenes {
            let b = estimate_heard(&x, 48_000, BAND, &[(1.0, 1.333)], &[(0.0, 900.0)]);
            assert_eq!(b.len(), 1, "{b:?}");
            assert!(b[0].lo_hz < 400.0 && b[0].hi_hz > 850.0, "{b:?}");
        }
    }

    #[test]
    fn a_call_beside_a_longer_louder_sound_has_its_own_times() {
        let scenes = under_a_louder_sound([550.0, 1_900.0, 1.0, 1.4], [2_200.0, 9_000.0, 1.0, 2.4]);
        for x in scenes {
            let b = estimate_heard(&x, 48_000, BAND, &[(1.0, 1.333)], &[(500.0, 2_000.0)]);
            assert_eq!(b.len(), 1, "{b:?}");
            assert!(b[0].lo_hz < 650.0 && b[0].hi_hz > 1_800.0, "{b:?}");
            assert!(b[0].start_s > 0.9 && b[0].end_s < 1.6, "{b:?}");
        }
    }

    #[test]
    fn a_sound_between_the_known_ranges_has_no_box() {
        let sr = 48_000;
        let mut x = hiss(6 * sr as usize, 0.002, 27);
        let mut s = band_noise(sr as usize / 2, sr, 1_500.0, 3_500.0, 0.2, 28);
        let len = s.len();
        gate(&mut s, sr, 0, len);
        add(&mut x, &s, sr as usize);
        let b = estimate_heard(
            &x,
            sr,
            BAND,
            &[(1.0, 1.333)],
            &[(5_000.0, 15_000.0), (0.0, 900.0)],
        );
        assert_eq!(b, Vec::new());
    }

    /// For `research/latent-decode/bands.py`: with `SOUND_BOX_CASES` set to a
    /// folder with 3 s windows (`windows.f32`, 32 kHz) and `cases.txt`, a line
    /// for each case with the window's number, the steps of 1/3 s it is heard
    /// in (a bit for each), the band to look in and the ranges it is heard at
    /// (all in Hz), writes `boxes.txt`: what [`estimate_heard`] gives, and each
    /// sound it chooses from.
    #[test]
    #[ignore = "measurement"]
    fn boxes_for_the_python_check() {
        let Some(dir) = std::env::var_os("SOUND_BOX_CASES").map(std::path::PathBuf::from) else {
            eprintln!("SOUND_BOX_CASES not set; skipped");
            return;
        };
        let bytes = std::fs::read(dir.join("windows.f32")).unwrap();
        let text = |b: &[SoundBox]| -> String {
            let one = |b: &SoundBox| {
                format!(
                    "{:.3},{:.3},{:.0},{:.0}",
                    b.start_s, b.end_s, b.lo_hz, b.hi_hz
                )
            };
            b.iter().map(one).collect::<Vec<_>>().join(";")
        };
        let sr = 32_000;
        let len = 4 * 3 * sr as usize;
        let mut out = String::new();
        for line in std::fs::read_to_string(dir.join("cases.txt"))
            .unwrap()
            .lines()
        {
            let f: Vec<f32> = line.split(' ').map(|v| v.parse().unwrap()).collect();
            let (at_window, band) = (f[0] as usize, (f[2], f[3]));
            let x: Vec<f32> = (bytes[at_window * len..(at_window + 1) * len].chunks_exact(4))
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            let steps = (0..9).filter(|k| f[1] as u32 >> k & 1 == 1).map(f64::from);
            let heard: Vec<(f64, f64)> = steps.map(|k| (k / 3.0, (k + 1.0) / 3.0)).collect();
            let at_hz: Vec<(f32, f32)> = f[4..].chunks_exact(2).map(|r| (r[0], r[1])).collect();
            let b = estimate_heard(&x, sr, band, &heard, &at_hz);
            out += &format!("{at_window} chosen {}\n", text(&b));
            // The same steps as `measure`, for all of the sounds.
            let Some(spec) = Spectrum::new(&x, sr, band) else {
                continue;
            };
            let is_heard = spec.frames_at(&heard);
            let Some(levels) = spec.levels(Some(&is_heard)) else {
                continue;
            };
            let background = opening(&levels.quiet, &spec.background_windows());
            let over = levels.loud.iter().zip(&background);
            let excess: Vec<f32> = over.map(|(l, b)| l - b).collect();
            for s in find_sounds(&spec, &excess, &background, levels.noise_spread()) {
                // Its mean level at the times heard, over that at the others.
                let env = spec.envelope(&s.regions, &background);
                let mean = |heard: bool| {
                    let v: Vec<f32> = (env.iter().zip(&is_heard))
                        .filter(|&(e, h)| e.is_finite() && *h == heard)
                        .map(|(e, _)| *e)
                        .collect();
                    v.iter().sum::<f32>() / v.len().max(1) as f32
                };
                let at = [(s.peak_hz - 1.0, s.peak_hz + 1.0)];
                let b = estimate_heard(&x, sr, band, &heard, &at);
                let louder = mean(true) - mean(false);
                out += &format!(
                    "{at_window} sound {:.1} {:.2} {louder:.2} {}\n",
                    s.peak_hz,
                    s.score,
                    text(&b)
                );
            }
        }
        std::fs::write(dir.join("boxes.txt"), out).unwrap();
    }

    /// Timing on a 30 s stretch at 384 kHz and at 48 kHz. Run in release:
    /// `cargo test -p oversample-core --release --lib sound_box_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn sound_box_timing() {
        for sr in [384_000u32, 48_000] {
            let n = 30 * sr as usize;
            let mut x = hiss(n, 0.01, 16);
            add(&mut x, &tone(n, sr, 4_500.0, 0.1), 0);
            // Wall time, and this thread's CPU time on Linux (busy machines).
            let cpu_ms = || {
                std::fs::read_to_string("/proc/thread-self/stat")
                    .ok()
                    .and_then(|s| {
                        let f: Vec<u64> = s
                            .rsplit(')')
                            .next()?
                            .split_whitespace()
                            .skip(11)
                            .take(2)
                            .filter_map(|v| v.parse().ok())
                            .collect();
                        Some(f.iter().sum::<u64>() * 10)
                    })
                    .unwrap_or(0)
            };
            for _ in 0..5 {
                let (t, c) = (std::time::Instant::now(), cpu_ms());
                let b = estimate(&x, sr, BAND);
                println!(
                    "{sr} Hz, 30 s: {:?}, CPU {} ms, {b:?}",
                    t.elapsed(),
                    cpu_ms() - c
                );
            }
        }
    }
}
