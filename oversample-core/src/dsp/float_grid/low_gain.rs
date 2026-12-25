//! Finds where a dual-ADC recording was on its low-gain path: the stretches
//! whose samples sit on the coarse step that `detect` measured.
//!
//! While an input is on the low-gain path, its noise floor is higher, mostly
//! at high frequencies, so a stretch tells the user where the background
//! noise rose. The TASCAM Portacapture X8 switches to low gain when the level
//! reaches -3 dBFS and back only after its envelope falls below -9 dBFS, so
//! one loud sound gives a stretch of about a second.
//!
//! # The rule
//!
//! The channel is cut into 10 ms windows. A window's distinct nonzero
//! magnitudes are sorted, and the gaps between neighbours are tested against
//! each step. If every sample is a whole number of steps from zero, every gap
//! is too. The fit is the phase coherence `|mean(exp(2*pi*i * gap / step))|`,
//! 1 when every gap is a multiple of the step and near 0 when the gaps are
//! unrelated to it. A window is on the low-gain path when it fits the coarse
//! step above 0.5 and the fine step below 0.5. When the coarse step is a whole
//! number of fine steps, every coarse value is also on the fine grid, so only
//! the coarse fit is used.
//!
//! Gaps are used instead of the values themselves because a gap is small. A
//! loud sample is up to 2^21 steps from zero, so testing it needs the step to
//! about 1e-7, and the coarse step from `detect` was 2.2e-5 out on an X8
//! recording (an absolute fit split its 3 stretches into 13). The gaps in a
//! loud window are hundreds to a few thousand steps. In the tests, a coarse
//! step 1e-4 out still finds every stretch in loud 48 kHz audio, the hardest
//! case, and 3e-4 out finds none.
//!
//! Some windows can't be tested:
//! - Quiet: fewer than 64 distinct nonzero values, or values less than 4
//!   coarse steps apart on average. Gaps of one or two steps fit almost any
//!   step.
//! - Clipped: as Quiet, but the largest magnitude repeats (a flat top) at half
//!   full scale or above. Clipping repeats one value, which leaves few
//!   distinct ones.
//!
//! Windows are then joined into stretches:
//! - Clipped windows next to a low-gain window join its stretch. On a
//!   dual-ADC recorder only the low-gain word reaches its ceiling.
//! - Two stretches with at most 2 windows (20 ms) between them, none of them
//!   on the fine step, become one.
//! - A stretch takes in up to 2 windows on neither step at each end. These are
//!   the fade between the paths, when the output still holds part of the
//!   low-gain word.
//! - A stretch with fewer than 2 low-gain windows (20 ms) is dropped. Gaps
//!   unrelated to a step fit it at about 1/sqrt(N), near 0.02 for a 10 ms
//!   window at 192 kHz, so these are rare, but a real switch lasts far longer.

use super::{FloatGridResult, FloatGridVerdict};
use crate::audio::source::ChannelView;
use crate::measure::{finish, Block, Next, NoPause, Pace, Reading, Scan};
use std::ops::Range;

/// Length of a window in seconds.
const WINDOW_SECS: f64 = 0.01;
/// Shortest window in samples, for low sample rates.
const MIN_WINDOW: usize = 64;
/// A window fits a step when its fit is above this.
const FIT: f64 = 0.5;
/// Fewest nonzero samples a window needs to be tested.
const MIN_TEST_SAMPLES: usize = 64;
/// The values in a window must be this many coarse steps apart on average.
const MIN_GAP_STEPS: f64 = 4.0;
/// Samples equal to the window's largest magnitude count as a flat top when
/// there are at least this many.
const MIN_FLAT_TOP: usize = 3;
/// A flat top counts as clipping from this level up, 1.0 = full scale.
/// A dual-ADC recorder's low-gain word clips above full scale.
const CLIP_LEVEL: f32 = 0.5;
/// Longest gap, in windows, that joins two stretches.
const MAX_GAP: usize = 2;
/// Windows on neither step taken in at each end of a stretch.
const FADE_WINDOWS: usize = 2;
/// Fewest low-gain windows a stretch needs.
const MIN_LOW_WINDOWS: usize = 2;
/// A step ratio this close to a whole number counts as whole.
const WHOLE_RATIO_TOLERANCE: f64 = 0.01;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Window {
    /// On the coarse step: the low-gain path.
    Low,
    /// On the fine step: the high-gain path.
    High,
    /// On neither step, as in a fade between the paths.
    Neither,
    /// Too few samples or values to test.
    Quiet,
    /// Mostly at a flat top.
    Clipped,
}

/// Classifies one channel's windows as they arrive, then joins them into
/// stretches. Use [`find_low_gain`] when the whole channel is in memory.
pub struct LowGainScanner {
    fine: f64,
    coarse: f64,
    whole_ratio: bool,
    window: usize,
    buf: Vec<f32>,
    windows: Vec<Window>,
    total: u64,
}

impl LowGainScanner {
    /// `fine` and `coarse` are the steps `detect` found for this channel.
    pub fn new(sample_rate: u32, fine: f64, coarse: f64) -> Self {
        let ratio = coarse / fine;
        let window = ((sample_rate as f64 * WINDOW_SECS).round() as usize).max(MIN_WINDOW);
        LowGainScanner {
            fine,
            coarse,
            whole_ratio: ratio.round() >= 2.0
                && (ratio - ratio.round()).abs() < WHOLE_RATIO_TOLERANCE,
            window,
            buf: Vec::with_capacity(window),
            windows: Vec::new(),
            total: 0,
        }
    }

    /// The next samples of the channel.
    pub fn push(&mut self, mut samples: &[f32]) {
        self.total += samples.len() as u64;
        while !samples.is_empty() {
            let take = (self.window - self.buf.len()).min(samples.len());
            self.buf.extend_from_slice(&samples[..take]);
            samples = &samples[take..];
            if self.buf.len() == self.window {
                let w = self.classify(&self.buf);
                self.windows.push(w);
                self.buf.clear();
            }
        }
    }

    /// `n` samples that could not be read. They count as quiet.
    pub fn gap(&mut self, n: u64) {
        let mut left = n;
        while left > 0 {
            let take = ((self.window - self.buf.len()) as u64).min(left);
            self.buf.resize(self.buf.len() + take as usize, 0.0);
            left -= take;
            self.total += take;
            if self.buf.len() == self.window {
                self.windows.push(Window::Quiet);
                self.buf.clear();
            }
        }
    }

    /// The low-gain stretches as sample ranges, in order.
    pub fn finish(mut self) -> Vec<Range<u64>> {
        if !self.buf.is_empty() {
            let w = self.classify(&self.buf);
            self.windows.push(w);
        }
        let window = self.window as u64;
        let total = self.total;
        join(&self.windows)
            .into_iter()
            .map(|r| r.start as u64 * window..(r.end as u64 * window).min(total))
            .collect()
    }

    fn classify(&self, samples: &[f32]) -> Window {
        let mut values: Vec<u32> = samples
            .iter()
            .filter(|s| **s != 0.0 && s.is_finite())
            .map(|s| s.abs().to_bits())
            .collect();
        values.sort_unstable();
        let peak = values.last().map_or(0.0, |&b| f32::from_bits(b));
        let at_peak = values
            .iter()
            .rev()
            .take_while(|&&b| f32::from_bits(b) == peak)
            .count();
        values.dedup();
        let low = values.first().map_or(0.0, |&b| f32::from_bits(b)) as f64;
        let distinct = values.len();
        let mean_gap = if distinct > 1 {
            (peak as f64 - low) / (distinct - 1) as f64
        } else {
            0.0
        };
        if distinct < MIN_TEST_SAMPLES || mean_gap < MIN_GAP_STEPS * self.coarse {
            return if at_peak >= MIN_FLAT_TOP && peak >= CLIP_LEVEL {
                Window::Clipped
            } else {
                Window::Quiet
            };
        }
        let gaps = || {
            values
                .windows(2)
                .map(|w| f32::from_bits(w[1]) as f64 - f32::from_bits(w[0]) as f64)
        };
        let on_coarse = fit(gaps(), self.coarse) > FIT;
        let on_fine = fit(gaps(), self.fine) > FIT;
        match (on_coarse, on_fine) {
            (true, false) => Window::Low,
            (true, true) if self.whole_ratio => Window::Low,
            (_, true) => Window::High,
            (false, false) => Window::Neither,
        }
    }
}

/// Phase coherence of `values` with `step`. See the module comment.
fn fit(values: impl Iterator<Item = f64>, step: f64) -> f64 {
    let (mut re, mut im, mut n) = (0.0f64, 0.0f64, 0usize);
    for x in values {
        let phase = std::f64::consts::TAU * (x / step).fract();
        re += phase.cos();
        im += phase.sin();
        n += 1;
    }
    if n == 0 {
        return 0.0;
    }
    (re * re + im * im).sqrt() / n as f64
}

/// Joins classified windows into stretches of window indices.
fn join(windows: &[Window]) -> Vec<Range<usize>> {
    // Runs of low-gain windows, with clipped windows next to them.
    let mut runs: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < windows.len() {
        if windows[i] != Window::Low {
            i += 1;
            continue;
        }
        let mut start = i;
        while start > 0 && windows[start - 1] == Window::Clipped {
            start -= 1;
        }
        let mut end = i + 1;
        while end < windows.len() && matches!(windows[end], Window::Low | Window::Clipped) {
            end += 1;
        }
        runs.push(start..end);
        i = end;
    }

    // Join runs across short gaps with no window on the fine step.
    let mut joined: Vec<Range<usize>> = Vec::new();
    for run in runs {
        if let Some(last) = joined.last_mut() {
            let gap = &windows[last.end..run.start];
            if gap.len() <= MAX_GAP && !gap.contains(&Window::High) {
                last.end = run.end;
                continue;
            }
        }
        joined.push(run);
    }

    joined
        .into_iter()
        .filter(|r| {
            windows[r.clone()]
                .iter()
                .filter(|w| **w == Window::Low)
                .count()
                >= MIN_LOW_WINDOWS
        })
        .map(|r| {
            let mut start = r.start;
            let floor = r.start.saturating_sub(FADE_WINDOWS);
            while start > floor && windows[start - 1] == Window::Neither {
                start -= 1;
            }
            let mut end = r.end;
            let ceiling = (r.end + FADE_WINDOWS).min(windows.len());
            while end < ceiling && windows[end] == Window::Neither {
                end += 1;
            }
            start..end
        })
        .collect()
}

/// One channel's result over the whole file: its steps, and for a channel
/// with two steps, where it was on the low-gain ADC.
#[derive(Clone, Debug, PartialEq)]
pub struct LowGainChannel {
    /// From [`StepSampler::detect`].
    pub grid: super::FloatGridResult,
    /// Start and end in seconds. `None` unless the channel has two steps.
    pub stretches: Option<Vec<(f64, f64)>>,
}

/// Samples per block that [`StepSampler`] keeps.
const SAMPLER_BLOCK: usize = 1 << 14;
/// Most samples [`StepSampler`] keeps from blocks spread evenly over the
/// channel.
const SAMPLER_SPREAD: usize = 2_000_000;
/// Loudest blocks [`StepSampler`] keeps as well: the low-gain ADC is only
/// used when the sound is loud, and a short loud passage in a long file can
/// fall between the spread blocks.
const SAMPLER_LOUD_BLOCKS: usize = 128;

/// Collects samples from one channel read in pieces, for `detect` to measure
/// its steps on: blocks spread evenly over the channel, and the loudest
/// blocks. At most about 4 million samples are kept, whatever the length.
/// The flat ceiling (clipped samples) and the count of -0.0 samples are
/// measured on every sample pushed, not only the kept ones.
pub struct StepSampler {
    keep_every: u64,
    block: Vec<f32>,
    block_index: u64,
    spread: Vec<f32>,
    /// Peak magnitude and samples of the loudest blocks so far.
    loud: Vec<(f32, Vec<f32>)>,
    /// Largest magnitude so far.
    peak: f32,
    /// Magnitudes within `CEILING_TOLERANCE` of `peak`, as f32 bits, and how
    /// many samples had each. When the peak rises, values below the new
    /// floor are dropped; every value at or above it is still here, since it
    /// was above the old floor too.
    near_peak: std::collections::BTreeMap<u32, usize>,
    negative_zeros: usize,
}

impl StepSampler {
    /// `total` is the channel's length in samples.
    pub fn new(total: u64) -> Self {
        let blocks = total.div_ceil(SAMPLER_BLOCK as u64);
        let can_keep = (SAMPLER_SPREAD / SAMPLER_BLOCK) as u64;
        StepSampler {
            keep_every: blocks.div_ceil(can_keep).max(1),
            block: Vec::with_capacity(SAMPLER_BLOCK),
            block_index: 0,
            spread: Vec::new(),
            loud: Vec::new(),
            peak: 0.0,
            near_peak: std::collections::BTreeMap::new(),
            negative_zeros: 0,
        }
    }

    fn count_ceiling(&mut self, samples: &[f32]) {
        for &s in samples {
            if s == 0.0 {
                if s.is_sign_negative() {
                    self.negative_zeros += 1;
                }
                continue;
            }
            if !s.is_finite() {
                continue;
            }
            let m = s.abs();
            if m > self.peak {
                self.peak = m;
                // Twice the tolerance, so rounding to f32 drops nothing that
                // `detect` below counts.
                let floor = (m as f64 * (1.0 - 2.0 * super::CEILING_TOLERANCE)) as f32;
                self.near_peak = self.near_peak.split_off(&floor.to_bits());
            }
            if m as f64 >= self.peak as f64 * (1.0 - 2.0 * super::CEILING_TOLERANCE) {
                *self.near_peak.entry(m.to_bits()).or_insert(0) += 1;
            }
        }
    }

    /// The next samples of the channel.
    pub fn push(&mut self, mut samples: &[f32]) {
        self.count_ceiling(samples);
        while !samples.is_empty() {
            let take = (SAMPLER_BLOCK - self.block.len()).min(samples.len());
            self.block.extend_from_slice(&samples[..take]);
            samples = &samples[take..];
            if self.block.len() == SAMPLER_BLOCK {
                self.end_block();
            }
        }
    }

    /// `n` samples that could not be read.
    pub fn gap(&mut self, n: u64) {
        let mut left = n;
        while left > 0 {
            let take = ((SAMPLER_BLOCK - self.block.len()) as u64).min(left);
            self.block.resize(self.block.len() + take as usize, 0.0);
            left -= take;
            if self.block.len() == SAMPLER_BLOCK {
                self.end_block();
            }
        }
    }

    fn end_block(&mut self) {
        let block = std::mem::replace(&mut self.block, Vec::with_capacity(SAMPLER_BLOCK));
        let index = self.block_index;
        self.block_index += 1;
        if index % self.keep_every == 0 {
            self.spread.extend_from_slice(&block);
            return;
        }
        let peak = block
            .iter()
            .filter(|s| s.is_finite())
            .fold(0f32, |m, s| m.max(s.abs()));
        if self.loud.len() < SAMPLER_LOUD_BLOCKS {
            self.loud.push((peak, block));
        } else if let Some(quietest) = self
            .loud
            .iter_mut()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|q| q.0 < peak)
        {
            *quietest = (peak, block);
        }
    }

    /// `detect` on the kept samples, as 32-bit float.
    pub fn detect(self) -> FloatGridResult {
        finish(self.detect_with(&NoPause)).expect("NoPause never stops")
    }

    /// [`StepSampler::detect`] with pauses. `None` when `pace` ends it.
    pub async fn detect_with(mut self, pace: &impl Pace) -> Option<FloatGridResult> {
        if !self.block.is_empty() {
            let block = std::mem::take(&mut self.block);
            self.spread.extend_from_slice(&block);
        }
        for (_, block) in std::mem::take(&mut self.loud) {
            self.spread.extend_from_slice(&block);
        }
        let mut grid = super::detect_with(&self.spread, 32, true, pace).await?;
        if matches!(
            grid.verdict,
            FloatGridVerdict::TooFewSamples | FloatGridVerdict::NotApplicable
        ) {
            return Some(grid);
        }
        // From every sample, in place of the kept samples' figures.
        let floor = self.peak as f64 * (1.0 - super::CEILING_TOLERANCE);
        let count: usize = self
            .near_peak
            .iter()
            .filter(|&(&bits, _)| f32::from_bits(bits) as f64 >= floor)
            .map(|(_, n)| n)
            .sum();
        grid.flat_ceiling = (count >= super::MIN_CEILING_SAMPLES).then_some(super::FlatCeiling {
            value: self.peak as f64,
            samples: count,
        });
        grid.path_bits = grid
            .flat_ceiling
            .and_then(|c| super::path_bits_from_ceiling(c.value, grid.coarse.or(grid.fine)?.step));
        grid.negative_zeros = self.negative_zeros;
        Some(grid)
    }
}

/// Every channel's steps and low-gain stretches, over a whole file. The first
/// reading measures the steps, and the second finds the stretches in the
/// channels that can have them. There is no second one in most files.
pub struct LowGainScan {
    rate: u32,
    channels: u32,
    total: u64,
    /// The first reading, a sampler for each channel.
    samplers: Vec<StepSampler>,
    grids: Vec<FloatGridResult>,
    /// The second reading, with the number of the channel.
    scanners: Vec<(usize, LowGainScanner)>,
    began: bool,
}

/// Samples of a channel taken in between two pauses.
const RUN: usize = 1 << 14;

impl LowGainScan {
    pub fn new(rate: u32, channels: u32, total: u64) -> Self {
        Self {
            rate,
            channels,
            total,
            samplers: (0..channels).map(|_| StepSampler::new(total)).collect(),
            grids: Vec::new(),
            scanners: Vec::new(),
            began: false,
        }
    }

    fn view(&self, channel: usize) -> ChannelView {
        match self.channels {
            1 => ChannelView::MonoMix,
            _ => ChannelView::Channel(channel as u32),
        }
    }

    fn reading(&self, channels: impl Iterator<Item = usize>, share: (f64, f64)) -> Next {
        let views = channels.map(|c| self.view(c)).collect();
        Next::Read(Reading {
            share,
            ..Reading::whole(views, self.total)
        })
    }

    /// The channels with two steps, and those with one step that is a
    /// two-step channel's smaller step, using that channel's steps. The first
    /// reading kept only part of each channel, so a channel whose low-gain
    /// stretches were too short to show a second step there is still checked
    /// in full.
    fn to_check(&self) -> Vec<(usize, LowGainScanner)> {
        let two_steps = self
            .grids
            .iter()
            .find_map(|g| match (g.verdict, g.fine, g.coarse) {
                (FloatGridVerdict::TwoSteps, Some(fine), Some(coarse)) => {
                    Some((fine.step, coarse.step))
                }
                _ => None,
            });
        self.grids
            .iter()
            .enumerate()
            .filter_map(|(c, g)| {
                let (fine, coarse) = match (g.verdict, g.fine, g.coarse) {
                    (FloatGridVerdict::TwoSteps, Some(fine), Some(coarse)) => {
                        (fine.step, coarse.step)
                    }
                    (FloatGridVerdict::OneStep, Some(fine), _) => {
                        let (f, coarse) = two_steps?;
                        if (fine.step / f - 1.0).abs() >= 1e-3 {
                            return None;
                        }
                        (fine.step, coarse)
                    }
                    _ => return None,
                };
                Some((c, LowGainScanner::new(self.rate, fine, coarse)))
            })
            .collect()
    }
}

impl Scan for LowGainScan {
    const NAME: &'static str = "low-gain ADC";
    const STAYS: bool = true;
    type Settings = ();
    /// For each channel.
    type Out = Vec<LowGainChannel>;

    async fn next(&mut self, pace: &impl Pace) -> Option<Next> {
        if !std::mem::replace(&mut self.began, true) {
            return Some(self.reading(0..self.samplers.len(), (0.0, 0.5)));
        }
        if self.samplers.is_empty() {
            return Some(Next::Done);
        }
        // One channel at a time, so only one copy of the kept samples is made.
        for sampler in std::mem::take(&mut self.samplers) {
            self.grids.push(sampler.detect_with(pace).await?);
        }
        self.scanners = self.to_check();
        Some(match self.scanners.is_empty() {
            true => Next::Done,
            false => self.reading(self.scanners.iter().map(|(c, _)| *c), (0.5, 1.0)),
        })
    }

    async fn block(&mut self, block: &Block<'_>, pace: &impl Pace) -> Option<()> {
        for (i, sampler) in self.samplers.iter_mut().enumerate() {
            let (samples, missing) = block.view(i);
            for run in samples.chunks(RUN) {
                sampler.push(run);
                pace.rest().await?;
            }
            sampler.gap(missing);
        }
        for (i, (_, scanner)) in self.scanners.iter_mut().enumerate() {
            let (samples, missing) = block.view(i);
            for run in samples.chunks(RUN) {
                scanner.push(run);
                pace.rest().await?;
            }
            scanner.gap(missing);
        }
        Some(())
    }

    fn finish(self) -> Vec<LowGainChannel> {
        let secs = |n: u64| n as f64 / f64::from(self.rate);
        let mut out: Vec<LowGainChannel> = (self.grids.into_iter())
            .map(|grid| LowGainChannel {
                grid,
                stretches: None,
            })
            .collect();
        for (c, scanner) in self.scanners {
            let found = scanner.finish().into_iter();
            out[c].stretches = Some(found.map(|r| (secs(r.start), secs(r.end))).collect());
        }
        out
    }

    fn bytes(out: &Vec<LowGainChannel>) -> usize {
        let stretches = out.iter().flat_map(|c| &c.stretches).map(Vec::len);
        std::mem::size_of_val(&out[..]) + stretches.sum::<usize>() * 16
    }
}

/// The low-gain stretches of one channel as sample ranges. `fine` and
/// `coarse` are the steps `detect` found for this channel.
pub fn find_low_gain(
    samples: &[f32],
    sample_rate: u32,
    fine: f64,
    coarse: f64,
) -> Vec<Range<usize>> {
    let mut scanner = LowGainScanner::new(sample_rate, fine, coarse);
    scanner.push(samples);
    scanner
        .finish()
        .into_iter()
        .map(|r| r.start as usize..r.end as usize)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const FINE: f64 = 0.99998 / (1u64 << 21) as f64;
    /// Largest integer word, as on the X8: 2^21 steps from zero.
    const WORD_MAX: f64 = (1u64 << 21) as f64;

    fn coarse(db: f64) -> f64 {
        FINE * 10f64.powf(db / 20.0)
    }

    /// Deterministic noise in -1 to 1 with a roughly Gaussian shape.
    fn noise(n: usize, seed: u64) -> Vec<f64> {
        let mut s = seed | 1;
        let mut uniform = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        (0..n)
            .map(|_| (uniform() + uniform() + uniform() + uniform()) * 0.87)
            .collect()
    }

    /// A dual-ADC recording of `secs` seconds: quiet noise, loud noise
    /// between the times in `loud`, and the low-gain word `w` fading in over
    /// 10 ms at the start of each loud part and out over 10 ms at its end.
    /// `loud_level` is the loud noise's RMS, 1.0 = full scale; the low-gain
    /// word clips at 2^21 coarse steps and the high-gain word at 2^21 fine.
    fn recording(secs: f64, loud: &[(f64, f64)], loud_level: f64, coarse: f64) -> Vec<f32> {
        let n = (secs * RATE as f64) as usize;
        let fade = (0.01 * RATE as f64) as usize;
        let quiet = noise(n, 7);
        let wild = noise(n, 11);
        let mut w = vec![0.0f64; n];
        let mut level = vec![0.002f64; n];
        for &(t0, t1) in loud {
            let (a, b) = (
                (t0 * RATE as f64) as usize,
                ((t1 * RATE as f64) as usize).min(n),
            );
            for i in a..b {
                level[i] = loud_level;
                let into = (i - a + 1) as f64 / fade as f64;
                let left = (b - i) as f64 / fade as f64;
                // A part that starts at 0 is on the low-gain word from the start.
                let fade_in = if a == 0 { 1.0 } else { into.min(1.0) };
                let fade_out = if b == n { 1.0 } else { left.min(1.0) };
                w[i] = fade_in.min(fade_out);
            }
        }
        (0..n)
            .map(|i| {
                let x = if level[i] > 0.01 { wild[i] } else { quiet[i] } * level[i];
                let a = (x / FINE).round().clamp(-WORD_MAX, WORD_MAX);
                let b = (x / coarse).round().clamp(-WORD_MAX, WORD_MAX);
                (a * FINE * (1.0 - w[i]) + b * coarse * w[i]) as f32
            })
            .collect()
    }

    fn secs(r: &Range<usize>) -> (f64, f64) {
        (r.start as f64 / RATE as f64, r.end as f64 / RATE as f64)
    }

    fn assert_stretches(found: &[Range<usize>], want: &[(f64, f64)]) {
        let got: Vec<_> = found.iter().map(secs).collect();
        assert_eq!(got.len(), want.len(), "got {got:?}, want {want:?}");
        for (g, w) in got.iter().zip(want) {
            assert!(
                (g.0 - w.0).abs() <= 0.02 && (g.1 - w.1).abs() <= 0.02,
                "got {got:?}, want {want:?}"
            );
        }
    }

    #[test]
    fn one_grid_has_no_stretches() {
        let samples = recording(3.0, &[(1.0, 2.0)], 0.3, FINE);
        assert!(find_low_gain(&samples, RATE, FINE, coarse(10.0)).is_empty());
    }

    #[test]
    fn a_stretch_in_the_middle_includes_its_fades() {
        let c = coarse(10.0);
        let samples = recording(4.0, &[(1.0, 2.5)], 0.3, c);
        assert_stretches(&find_low_gain(&samples, RATE, FINE, c), &[(1.0, 2.5)]);
    }

    #[test]
    fn a_file_that_starts_on_the_low_gain_path() {
        let c = coarse(10.0);
        let samples = recording(3.0, &[(0.0, 0.8)], 0.3, c);
        assert_stretches(&find_low_gain(&samples, RATE, FINE, c), &[(0.0, 0.8)]);
    }

    #[test]
    fn a_stretch_at_the_very_end() {
        let c = coarse(10.0);
        let samples = recording(3.0, &[(0.5, 1.0), (2.2, 3.0)], 0.3, c);
        let found = find_low_gain(&samples, RATE, FINE, c);
        assert_stretches(&found, &[(0.5, 1.0), (2.2, 3.0)]);
        assert_eq!(found[1].end, samples.len());
    }

    #[test]
    fn heavy_clipping_stays_in_the_stretch() {
        // Loud enough that most samples sit at the low-gain word's ceiling,
        // with whole windows of nothing else.
        let c = coarse(10.0);
        let mut samples = recording(4.0, &[(1.0, 3.0)], 20.0, c);
        let ceiling = (WORD_MAX * c) as f32;
        for s in &mut samples[(1.5 * RATE as f64) as usize..(2.0 * RATE as f64) as usize] {
            *s = ceiling;
        }
        assert_stretches(&find_low_gain(&samples, RATE, FINE, c), &[(1.0, 3.0)]);
    }

    #[test]
    fn a_quiet_flat_top_is_not_clipping() {
        // A quiet window right after the stretch whose largest value repeats
        // must not extend the stretch.
        let c = coarse(10.0);
        let mut samples = recording(3.0, &[(1.0, 2.0)], 0.3, c);
        let window = (0.01 * RATE as f64) as usize;
        let after = 2 * RATE as usize + 3 * window;
        for s in &mut samples[2 * RATE as usize..after] {
            *s = 0.0;
        }
        for i in (2 * RATE as usize..after).step_by(window) {
            samples[i] = 0.001;
            samples[i + 1] = -0.001;
            samples[i + 2] = 0.001;
        }
        assert_stretches(&find_low_gain(&samples, RATE, FINE, c), &[(1.0, 2.0)]);
    }

    #[test]
    fn a_whole_number_step_ratio_still_finds_the_stretch() {
        // 20 dB: the coarse step is exactly 10 fine steps.
        let c = FINE * 10.0;
        let samples = recording(3.0, &[(1.0, 2.0)], 0.3, c);
        assert_stretches(&find_low_gain(&samples, RATE, FINE, c), &[(1.0, 2.0)]);
    }

    #[test]
    fn steps_slightly_off_still_find_the_stretch() {
        // As far out as detect's coarse step was on an X8 recording.
        let c = coarse(10.0);
        let samples = recording(3.0, &[(1.0, 2.0)], 0.3, c);
        assert_stretches(
            &find_low_gain(&samples, RATE, FINE * (1.0 + 2e-5), c * (1.0 - 5e-5)),
            &[(1.0, 2.0)],
        );
    }

    #[test]
    fn loud_audio_tolerates_a_coarse_step_1e_4_out() {
        // Loud enough to reach the low-gain word's ceiling now and then, at
        // 48 kHz: few values per window, so the gaps between them are
        // thousands of steps, the hardest case for an inexact step. 2.2e-5
        // is how far out detect's coarse step was on an X8 recording; 3e-4
        // fails here.
        let c = coarse(10.0);
        let samples = recording(3.0, &[(1.0, 2.0)], 1.2, c);
        for err in [2.2e-5, -2.2e-5, 1e-4, -1e-4] {
            assert_stretches(
                &find_low_gain(&samples, RATE, FINE, c * (1.0 + err)),
                &[(1.0, 2.0)],
            );
        }
    }

    #[test]
    fn step_sampler_finds_both_steps_in_pieces() {
        let c = coarse(10.0);
        let samples = recording(3.0, &[(1.0, 2.0)], 0.3, c);
        let mut sampler = StepSampler::new(samples.len() as u64);
        for piece in samples.chunks(10_000) {
            sampler.push(piece);
        }
        let grid = sampler.detect();
        assert_eq!(grid.verdict, super::super::FloatGridVerdict::TwoSteps);
        assert!((grid.coarse.unwrap().step / c - 1.0).abs() < 1e-4);
    }

    #[test]
    fn step_sampler_finds_a_short_stretch_between_the_spread_blocks() {
        // 60 s keeps every second block in the spread; block 17 (5.80 to
        // 6.14 s) is not one of them, so only the loudest blocks hold the
        // stretch. 0.1 s is found; 0.07 s is not (measured: `detect` then
        // gives one step, on the loudest blocks alone too).
        let c = coarse(10.0);
        for len in [0.2, 0.1] {
            let samples = recording(60.0, &[(5.85, 5.85 + len)], 0.3, c);
            let mut sampler = StepSampler::new(samples.len() as u64);
            assert!(sampler.keep_every > 1);
            for piece in samples.chunks(1 << 19) {
                sampler.push(piece);
            }
            let grid = sampler.detect();
            assert_eq!(
                grid.verdict,
                super::super::FloatGridVerdict::TwoSteps,
                "{len} s"
            );
            assert!((grid.coarse.unwrap().step / c - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn step_sampler_counts_clipping_on_every_sample() {
        // 60 s keeps every second block. Clip 40 samples a block apart, so
        // about half fall in blocks that are not kept.
        let c = coarse(10.0);
        let mut samples = recording(60.0, &[(1.0, 2.0)], 0.3, c);
        let top = (WORD_MAX * c) as f32;
        for k in 0..40 {
            samples[(3 * RATE as usize) + k * SAMPLER_BLOCK] = top;
        }
        samples[100] = -0.0;
        let mut sampler = StepSampler::new(samples.len() as u64);
        for piece in samples.chunks(1 << 19) {
            sampler.push(piece);
        }
        let grid = sampler.detect();
        let every = super::super::detect(&samples, 32, true);
        assert_eq!(grid.flat_ceiling, every.flat_ceiling);
        assert!(grid.flat_ceiling.unwrap().samples >= 40);
        assert_eq!(grid.path_bits, every.path_bits);
        assert_eq!(grid.negative_zeros, every.negative_zeros);
    }

    #[test]
    fn short_runs_are_dropped_and_short_gaps_joined() {
        use Window::*;
        let w = [
            High, Low, High, High, Low, Low, Neither, Low, Neither, Neither, Neither, High,
        ];
        // The single Low is dropped. The next two runs join across one Neither
        // window, then take in two Neither windows of fade at the end.
        assert_eq!(join(&w), vec![4..10]);
    }

    #[test]
    fn unreadable_samples_end_a_stretch() {
        let c = coarse(10.0);
        let samples = recording(2.0, &[(0.0, 2.0)], 0.3, c);
        let half = samples.len() / 2;
        let mut scanner = LowGainScanner::new(RATE, FINE, c);
        scanner.push(&samples[..half]);
        scanner.gap(RATE as u64);
        scanner.push(&samples[half..]);
        let found = scanner.finish();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].end, half as u64);
        assert_eq!(found[1].start, half as u64 + RATE as u64);
    }

    /// Left has two steps and stretches, right the smaller step alone.
    #[test]
    fn a_scan_gives_the_same_for_blocks_of_any_size() {
        let (secs, step) = (6.0, coarse(8.0));
        let loud = recording(secs, &[(2.0, 3.0)], 0.9, step);
        let quiet = recording(secs, &[], 0.9, step);
        let total = loud.len() as u64;
        let view = |v| match v {
            ChannelView::Channel(0) => loud.clone(),
            ChannelView::Channel(1) => quiet.clone(),
            v => panic!("{v:?} is not read"),
        };
        let gap = [(total / 4, total / 4 + 1)];
        for missing in [&[][..], &gap[..]] {
            let scan = |len| {
                let scan = LowGainScan::new(RATE, 2, total);
                crate::measure::testing::scan_in_blocks(scan, view, len, missing)
            };
            let whole = scan(4096);
            assert_eq!(whole[0].grid.verdict, FloatGridVerdict::TwoSteps);
            assert_eq!(whole[0].stretches.as_ref().map(Vec::len), Some(1));
            assert_eq!(whole[1].stretches, Some(Vec::new()));
            if missing.is_empty() {
                for len in [1, 777, 1 << 19] {
                    assert_eq!(scan(len), whole, "blocks of {len}");
                }
            }
        }
    }

    #[test]
    fn a_file_with_one_channel_is_read_as_the_mono_mix() {
        let samples = recording(4.0, &[(1.0, 2.0)], 0.9, coarse(8.0));
        let total = samples.len() as u64;
        let view = |v| {
            assert_eq!(v, ChannelView::MonoMix);
            samples.clone()
        };
        let scan = LowGainScan::new(RATE, 1, total);
        let found = crate::measure::testing::scan_in_blocks(scan, view, 1 << 15, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].stretches.as_ref().map(Vec::len), Some(1));
    }
}
