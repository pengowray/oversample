//! The level of every musical note over time, for the Chromagram view.
//!
//! Each octave has its own FFTs, on samples whose rate is halved until the
//! octave is in the upper part of the band. An FFT of a few hundred samples
//! is then long enough to separate neighbouring semitones, in every octave
//! and at every sample rate.
//!
//! A long window separates notes but smears their start; a short one does the
//! opposite. Both are used, and the lower of the two levels is kept, as in
//! the Dual FFT spectrogram ([`crate::dsp::two_size`]). [`sharpen`] then
//! makes each peak narrower and lowers what does not stand out from the
//! pitches around it, such as drums and noise.

use realfft::{num_complex::Complex, RealFftPlanner, RealToComplex};
use std::ops::Range;
use std::sync::Arc;

pub const NOTES: usize = 12;
/// Rows of the result for each semitone. The middle row is the note in tune.
pub const ROWS_PER_NOTE: usize = 3;
pub const ROWS_PER_OCTAVE: usize = NOTES * ROWS_PER_NOTE;
/// Octaves from C0 (16.35 Hz) to above any recording's highest frequency.
pub const MAX_OCTAVES: usize = 16;

pub const NOTE_NAMES: [&str; NOTES] = [
    "C",
    "C\u{266F}",
    "D",
    "D\u{266F}",
    "E",
    "F",
    "F\u{266F}",
    "G",
    "G\u{266F}",
    "A",
    "A\u{266F}",
    "B",
];

/// The level in dB where there is no sound, and above half the sample rate.
/// 0 dB is a steady tone at full scale.
pub const SILENT_DB: f32 = -140.0;

/// Cycles of an octave's lowest note in the long window. The half-amplitude
/// width of a Hann window of `n` cycles is `2 / n` of the frequency, and a
/// semitone is 5.9 %. With 36, two notes a semitone apart were one wide line;
/// with 60, a singer's vibrato was a straight one.
const LONG_CYCLES: f64 = 48.0;
const SHORT_CYCLES: f64 = 12.0;
/// The longest time of the long window. A bass note needs more to be separated
/// from its neighbours, but its start would then be smeared too far.
const LONG_MAX_SECS: f64 = 0.36;
/// The shortest time of the short window at the pitches of music. Notes that
/// sound together beat, and with a shorter window a held melody note was cut
/// into pieces a few hundredths of a second long.
const SHORT_MIN_SECS: f64 = 0.05;
/// The octaves of music end below C8 (4186 Hz), a piano's highest note.
pub const MUSIC_OCTAVES: usize = 8;
/// A window covers at least this many columns, so that no short sound falls
/// between two columns.
const MIN_COLUMNS: f64 = 1.5;
/// Measured columns in the time of a short window. The columns between them
/// are interpolated.
const MEASURED_PER_WINDOW: f64 = 4.0;
/// At most this many columns from one measured column to the next.
pub(crate) const MAX_STRIDE: usize = 16;

/// The highest frequency used at a sample rate, as a part of that rate.
const USED_BAND: f64 = 0.4;

/// Columns and samples done in one [`NoteRun::step`], for about 1 ms of work.
const STEP_COLUMNS: usize = 32;
const STEP_SAMPLES: usize = 32_768;

/// The frequency of the note `note` semitones above C0.
pub fn note_hz(note: f64) -> f64 {
    440.0 * 2f64.powf((note - 57.0) / 12.0)
}

/// The note, in semitones above C0, of a frequency.
pub fn note_of_hz(hz: f64) -> f64 {
    57.0 + 12.0 * (hz / 440.0).log2()
}

/// The number to multiply a frequency by to make it `cents` higher.
pub fn tuned(cents: f32) -> f64 {
    2f64.powf(f64::from(cents) / 1200.0)
}

/// The frequency of the middle of row `row`. Row 1 is C0.
fn row_hz(row: f64) -> f64 {
    note_hz((row - (ROWS_PER_NOTE / 2) as f64) / ROWS_PER_NOTE as f64)
}

/// The octaves from C0 up that have at least one note below half the sample
/// rate.
pub fn octaves_below_nyquist(sample_rate: u32) -> usize {
    (0..MAX_OCTAVES)
        .take_while(|&o| row_hz((o * ROWS_PER_OCTAVE) as f64) < f64::from(sample_rate) / 2.0)
        .count()
        .max(1)
}

struct Window {
    shape: Vec<f32>,
    fft: Arc<dyn RealToComplex<f32>>,
    /// For each row, the FFT bins (with a fraction) at the ends of its band.
    bands: Vec<(f32, f32)>,
}

struct Octave {
    halvings: usize,
    /// Columns from one measured column to the next.
    stride: usize,
    /// How many times as steep [`sharpen`] makes a peak.
    narrow: f32,
    windows: Vec<Window>,
}

/// How to measure the notes for one sample rate and column length.
pub struct NotePlan {
    hop: usize,
    octaves: Vec<Octave>,
    /// The octaves below this one are not measured.
    first: usize,
    halve: Vec<f32>,
    pad: usize,
    /// See [`Self::reach`].
    reach: usize,
}

impl NotePlan {
    /// `cents` is how far the notes are above those with A4 = 440 Hz.
    pub fn new(sample_rate: u32, hop: usize, cents: f32) -> Self {
        Self::from_octave(sample_rate, hop, cents, 0)
    }

    /// Leaves out the octaves below `first`: their levels are [`SILENT_DB`].
    /// The lowest octaves take most of the time at a high sample rate, and
    /// need the most sound before and after a column.
    pub fn from_octave(sample_rate: u32, hop: usize, cents: f32, first: usize) -> Self {
        let first = first.min(octaves_below_nyquist(sample_rate) - 1);
        let rate = f64::from(sample_rate);
        let row_hz = |row: f64| row_hz(row) * tuned(cents);
        let mut planner = RealFftPlanner::<f32>::new();
        let least = MIN_COLUMNS * hop as f64 / rate;
        let (mut pad, mut reach) = (0, 0);
        let octaves = (0..octaves_below_nyquist(sample_rate))
            .map(|index| {
                let first_row = index * ROWS_PER_OCTAVE;
                let low = row_hz(first_row as f64);
                let mut halvings = 0;
                while low * 2.1 <= USED_BAND * rate / 2f64.powi(halvings + 1) {
                    halvings += 1;
                }
                let own_rate = rate / 2f64.powi(halvings);
                let least_short = if index < MUSIC_OCTAVES {
                    least.max(SHORT_MIN_SECS)
                } else {
                    least
                };
                let long = (LONG_CYCLES / low).min(LONG_MAX_SECS).max(least);
                let short = (SHORT_CYCLES / low).min(LONG_MAX_SECS).max(least_short);
                let columns = short * rate / hop as f64 / MEASURED_PER_WINDOW;
                let mut stride = 1;
                while stride < MAX_STRIDE && (stride * 2) as f64 <= columns {
                    stride *= 2;
                }
                let mut lengths = vec![long];
                if short < long * 0.75 {
                    lengths.push(short);
                }
                let windows = lengths
                    .iter()
                    .map(|secs| {
                        let len = ((secs * own_rate).round() as usize).max(8);
                        if index >= first {
                            let next = stride * hop;
                            pad = pad.max(((len / 2 + 2 * HALVE_REACH) << halvings) + next);
                            // The ends of the window and of the filters count
                            // for almost nothing.
                            let filters = HALVE_REACH / 2 * ((1 << halvings) - 1);
                            reach = reach.max((len * 3 / 8 << halvings) + filters + next + hop / 2);
                        }
                        let size = (len + len / 4).next_power_of_two().max(256);
                        let bin = own_rate / size as f64;
                        Window {
                            shape: hann(len),
                            fft: planner.plan_fft_forward(size),
                            bands: (first_row..first_row + ROWS_PER_OCTAVE)
                                .map(|row| {
                                    let edge = |r: f64| (row_hz(r) / bin) as f32;
                                    (edge(row as f64 - 0.5), edge(row as f64 + 0.5))
                                })
                                .collect(),
                        }
                    })
                    .collect();
                let cycles = (long * low).min(LONG_CYCLES);
                let wider = (LONG_CYCLES / cycles).powi(2);
                Octave {
                    halvings: halvings as usize,
                    stride,
                    narrow: (NARROW * wider).min(NARROW_MOST) as f32,
                    windows,
                }
            })
            .collect();
        Self {
            hop,
            octaves,
            first,
            halve: half_band_filter(),
            pad,
            reach,
        }
    }

    pub fn rows(&self) -> usize {
        self.octaves.len() * ROWS_PER_OCTAVE
    }

    /// The samples to read for `cols` columns from column `first` of a
    /// recording with `total` samples. Those before and after the recording
    /// count as silence.
    pub fn samples_for(&self, first: usize, cols: usize, total: usize) -> Range<usize> {
        // Every tile halves the rate from the same samples of the recording.
        let halvings = self.measured().map(|o| o.halvings).max().unwrap_or(0);
        let from = (first * self.hop).saturating_sub(self.pad) >> halvings << halvings;
        from..((first + cols) * self.hop + self.pad).min(total).max(from)
    }

    fn measured(&self) -> impl Iterator<Item = &Octave> {
        self.octaves[self.first..].iter()
    }

    /// Samples after the start of a column, or before it, that its levels
    /// depend on.
    pub fn reach(&self) -> usize {
        self.reach
    }

    /// Of a sound with `total` samples so far, how many columns from the first
    /// stay as they are when more sound comes. A later run can start at the
    /// column after them.
    pub fn settled(&self, total: usize) -> usize {
        self.whole_strides(total.saturating_sub(self.reach) / self.hop)
    }

    /// The first column that can be measured of a sound without the samples
    /// before `from`.
    pub fn first_after(&self, from: usize) -> usize {
        if from == 0 {
            return 0;
        }
        let stride = self.stride();
        (from + self.reach).div_ceil(self.hop * stride) * stride
    }

    fn whole_strides(&self, cols: usize) -> usize {
        cols / self.stride() * self.stride()
    }

    /// Columns from one that is measured in all octaves to the next.
    fn stride(&self) -> usize {
        self.measured().map(|o| o.stride).max().unwrap_or(1)
    }

    /// The levels of `cols` columns, the first of which starts at
    /// `samples[start]`. In tiles of a recording, `samples` are those of
    /// [`Self::samples_for`], and the first column is a multiple of
    /// [`MAX_STRIDE`]: then neighbouring tiles join up.
    pub fn run(&self, samples: Vec<f32>, start: usize, cols: usize) -> NoteRun<'_> {
        NoteRun {
            plan: self,
            samples,
            half: Vec::new(),
            halvings: 0,
            start,
            cols,
            left: self.octaves.len(),
            window: 0,
            measured: 0,
            sharpened: 0,
            levels: vec![SILENT_DB; self.rows() * cols],
            octave: Vec::new(),
        }
    }
}

/// Work on some columns, in short steps.
pub struct NoteRun<'a> {
    plan: &'a NotePlan,
    /// The sound at the rate of the octave in work.
    samples: Vec<f32>,
    /// The part of `samples` at half its rate that is done.
    half: Vec<f32>,
    halvings: usize,
    start: usize,
    cols: usize,
    /// Octaves still to do. The highest goes first.
    left: usize,
    window: usize,
    /// Measured columns done with this window.
    measured: usize,
    sharpened: usize,
    /// One column after another, the lowest row first.
    levels: Vec<f32>,
    /// The measured columns of the octave in work, laid out like `levels`.
    octave: Vec<f32>,
}

impl NoteRun<'_> {
    /// Does the next part of the work. False when there is none left.
    pub fn step(&mut self) -> bool {
        if self.left == self.plan.first {
            let to = (self.sharpened + STEP_COLUMNS).min(self.cols);
            let rows = self.plan.rows();
            let octaves = &self.plan.octaves[self.plan.first..];
            for column in self.levels[self.sharpened * rows..to * rows].chunks_exact_mut(rows) {
                let measured = &mut column[self.plan.first * ROWS_PER_OCTAVE..];
                sharpen(measured, |row| octaves[row / ROWS_PER_OCTAVE].narrow);
            }
            self.sharpened = to;
            return to < self.cols;
        }
        let octave = &self.plan.octaves[self.left - 1];
        if self.halvings < octave.halvings {
            let whole = self.samples.len().div_ceil(2);
            let to = (self.half.len() + STEP_SAMPLES).min(whole);
            halve_rate(&self.samples, &self.plan.halve, to, &mut self.half);
            if to == whole {
                self.samples = std::mem::take(&mut self.half);
                self.halvings += 1;
            }
            return true;
        }
        // One more than fits, to interpolate the last columns.
        let count = self.cols.div_ceil(octave.stride) + 1;
        if self.window == 0 && self.measured == 0 {
            self.octave.clear();
            self.octave.resize(count * ROWS_PER_OCTAVE, SILENT_DB);
        }
        let to = (self.measured + STEP_COLUMNS).min(count);
        self.measure(octave, self.measured..to);
        self.measured = to;
        if to == count {
            self.measured = 0;
            self.window += 1;
            if self.window == octave.windows.len() {
                self.fill_columns(octave.stride);
                self.window = 0;
                self.left -= 1;
            }
        }
        true
    }

    /// The levels in dB, one row of all columns after another, the highest
    /// note first, like a picture.
    pub fn into_picture(mut self) -> Vec<f32> {
        while self.step() {}
        let rows = self.plan.rows();
        let mut out = Vec::with_capacity(self.levels.len());
        for row in (0..rows).rev() {
            out.extend(self.levels.iter().skip(row).step_by(rows));
        }
        out
    }

    fn measure(&mut self, octave: &Octave, which: Range<usize>) {
        let window = &octave.windows[self.window];
        let mut input = window.fft.make_input_vec();
        let mut bins = window.fft.make_output_vec();
        let mut scratch = window.fft.make_scratch_vec();
        let mut power = vec![0f32; bins.len()];
        for nth in which {
            let col = nth * octave.stride;
            let middle = (self.start + col * self.plan.hop + self.plan.hop / 2) >> octave.halvings;
            input.fill(0.0);
            // The part of the window that is inside the samples.
            let half = window.shape.len() / 2;
            let skip = half.saturating_sub(middle).min(window.shape.len());
            let from = (middle + skip - half.min(middle + skip)).min(self.samples.len());
            for ((x, w), s) in input
                .iter_mut()
                .zip(&window.shape)
                .skip(skip)
                .zip(&self.samples[from..])
            {
                *x = s * w;
            }
            if window
                .fft
                .process_with_scratch(&mut input, &mut bins, &mut scratch)
                .is_err()
            {
                continue;
            }
            for (p, b) in power.iter_mut().zip(&bins) {
                *p = Complex::norm_sqr(b);
            }
            let column = &mut self.octave[nth * ROWS_PER_OCTAVE..][..ROWS_PER_OCTAVE];
            for (cell, &(low, high)) in column.iter_mut().zip(&window.bands) {
                let level = band_level(&power, low, high);
                *cell = if self.window == 0 {
                    level
                } else {
                    cell.min(level)
                };
            }
        }
    }

    /// Writes the octave in work to all columns.
    fn fill_columns(&mut self, stride: usize) {
        let rows = self.plan.rows();
        let base = (self.left - 1) * ROWS_PER_OCTAVE;
        for col in 0..self.cols {
            let at = col / stride * ROWS_PER_OCTAVE;
            let part = (col % stride) as f32 / stride as f32;
            let out = &mut self.levels[col * rows + base..][..ROWS_PER_OCTAVE];
            let (here, next) = (
                &self.octave[at..][..ROWS_PER_OCTAVE],
                &self.octave[at + ROWS_PER_OCTAVE..][..ROWS_PER_OCTAVE],
            );
            for ((o, a), b) in out.iter_mut().zip(here).zip(next) {
                *o = a + (b - a) * part;
            }
        }
    }
}

/// How many times as far below its neighbour a row is after [`sharpen`], where
/// the long window has [`LONG_CYCLES`]. More where it has fewer: a peak is
/// wider there, by the square of that in dB.
const NARROW: f64 = 3.0;
const NARROW_MOST: f64 = 12.0;
/// A level this far over the background (dB) is lowered by [`LOWER_DB`], and
/// one [`STANDS_OUT_DB`] or more over it stays as it is.
const BACKGROUND_DB: f32 = 4.0;
const STANDS_OUT_DB: f32 = 16.0;
const LOWER_DB: f32 = 25.0;

/// Makes the peaks of one column narrower, and lowers the levels that are near
/// the background: the median of the notes up to 6 semitones away.
fn sharpen(column: &mut [f32], narrow: impl Fn(usize) -> f32) {
    let rows = column.len();
    // The background needs only one value for each semitone.
    let notes = rows / ROWS_PER_NOTE;
    let middle = |note: usize| column[note * ROWS_PER_NOTE + ROWS_PER_NOTE / 2];
    let background: Vec<f32> = (0..notes)
        .map(|note| {
            let mut near = [0f32; 13];
            for (i, level) in near.iter_mut().enumerate() {
                *level = middle((note + i).saturating_sub(6).min(notes - 1));
            }
            near.sort_unstable_by(f32::total_cmp);
            near[6]
        })
        .collect();
    let before = column.to_vec();
    for (row, level) in column.iter_mut().enumerate() {
        let own = before[row];
        let near = &before[row.saturating_sub(ROWS_PER_NOTE)..(row + ROWS_PER_NOTE + 1).min(rows)];
        let peak = near.iter().copied().fold(own, f32::max);
        let over = own - background[row / ROWS_PER_NOTE];
        let hidden = ((STANDS_OUT_DB - over) / (STANDS_OUT_DB - BACKGROUND_DB)).clamp(0.0, 1.0);
        *level = (peak - narrow(row) * (peak - own) - LOWER_DB * hidden).max(SILENT_DB);
    }
}

/// A Hann window that gives a steady tone of amplitude 1 a level of 0 dB.
pub(crate) fn hann(len: usize) -> Vec<f32> {
    let mut shape: Vec<f32> = (0..len)
        .map(|i| {
            let x = (i as f64 + 0.5) / len as f64;
            (0.5 - 0.5 * (std::f64::consts::TAU * x).cos()) as f32
        })
        .collect();
    let sum: f32 = shape.iter().sum();
    shape.iter_mut().for_each(|w| *w *= 2.0 / sum);
    shape
}

/// The highest level between two places in a spectrum, in dB.
fn band_level(power: &[f32], low: f32, high: f32) -> f32 {
    let last = power.len() - 1;
    if low >= last as f32 {
        return SILENT_DB;
    }
    let between = |x: f32| {
        let i = (x as usize).min(last - 1);
        let t = (x - i as f32).min(1.0);
        power[i] + (power[i + 1] - power[i]) * t
    };
    let inside = (low.ceil() as usize).min(last)..=(high as usize).min(last);
    let most = power[inside]
        .iter()
        .copied()
        .fold(between(low).max(between(high)), f32::max);
    10.0 * most.max(1e-14).log10()
}

/// Samples on each side that [`halve_rate`]'s filter uses.
const HALVE_REACH: usize = 23;

/// The odd taps of a half-band low-pass filter (the even ones are 0): flat up
/// to 0.2 of the sample rate, and 70 dB down from 0.3 of it.
pub(crate) fn half_band_filter() -> Vec<f32> {
    use std::f64::consts::{FRAC_PI_2, PI};
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..30 {
            term *= (x / 2.0 / f64::from(k)).powi(2);
            sum += term;
        }
        sum
    };
    const BETA: f64 = 6.8;
    (1..=HALVE_REACH)
        .step_by(2)
        .map(|n| {
            let n = n as f64;
            let x = n / (HALVE_REACH + 1) as f64;
            let sinc = (FRAC_PI_2 * n).sin() / (PI * n);
            (sinc * bessel(BETA * (1.0 - x * x).sqrt()) / bessel(BETA)) as f32
        })
        .collect()
}

/// Adds samples at half the rate to `out` until it has `to`. Sample `i` is at
/// the time of sample `2 i`.
pub(crate) fn halve_rate(samples: &[f32], taps: &[f32], to: usize, out: &mut Vec<f32>) {
    let at = |i: isize| {
        usize::try_from(i)
            .ok()
            .and_then(|i| samples.get(i))
            .copied()
            .unwrap_or(0.0)
    };
    for i in out.len()..to {
        let c = 2 * i;
        let mut sum = 0.5 * samples[c];
        if c >= HALVE_REACH && c + HALVE_REACH < samples.len() {
            for (k, t) in taps.iter().enumerate() {
                sum += t * (samples[c - 2 * k - 1] + samples[c + 2 * k + 1]);
            }
        } else {
            for (k, t) in taps.iter().enumerate() {
                let n = 2 * k as isize + 1;
                sum += t * (at(c as isize - n) + at(c as isize + n));
            }
        }
        out.push(sum);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const HOP: usize = 512;

    /// Notes in semitones above C0, each for `secs`, one after another.
    fn tones(rate: u32, secs: f64, chords: &[&[f64]]) -> Vec<f32> {
        let n = (secs * f64::from(rate)) as usize;
        chords
            .iter()
            .flat_map(|chord| {
                (0..n).map(move |i| {
                    let t = i as f64 / f64::from(rate);
                    let sum: f64 = chord
                        .iter()
                        .map(|&note| (std::f64::consts::TAU * note_hz(note) * t).sin())
                        .sum();
                    (0.2 * sum) as f32
                })
            })
            .collect()
    }

    /// The levels of a whole recording: rows from the lowest, by column.
    fn levels(samples: &[f32], rate: u32, hop: usize) -> Vec<Vec<f32>> {
        let plan = NotePlan::new(rate, hop, 0.0);
        let cols = samples.len() / hop;
        let picture = plan.run(samples.to_vec(), 0, cols).into_picture();
        let rows = picture.chunks(cols).rev().collect::<Vec<_>>();
        (0..cols)
            .map(|c| rows.iter().map(|r| r[c]).collect())
            .collect()
    }

    /// The notes of a column within `range` dB of its loudest, in semitones.
    fn notes_within(column: &[f32], range: f32) -> Vec<usize> {
        let most = column.iter().copied().fold(SILENT_DB, f32::max);
        let mut out: Vec<usize> = column
            .iter()
            .enumerate()
            .filter(|(_, l)| **l > most - range)
            .map(|(row, _)| row / ROWS_PER_NOTE)
            .collect();
        out.dedup();
        out
    }

    #[test]
    fn each_note_lights_its_own_row_and_no_other() {
        for (rate, hop, notes, range) in [
            (RATE, HOP, [40, 45, 57, 60, 69, 93], 30.0),
            // The long window has fewer cycles of the lowest notes.
            (RATE, HOP, [16, 19, 21, 24, 28, 31], 10.0),
            // Bats: 5 to 67 kHz.
            (384_000, HOP, [100, 110, 119, 127, 135, 144], 25.0),
        ] {
            for note in notes {
                let sound = tones(rate, 1.0, &[&[f64::from(note)]]);
                let got = levels(&sound, rate, hop);
                let middle = &got[got.len() / 2];
                assert_eq!(notes_within(middle, range), [note as usize], "{rate} Hz");
                let row = note as usize * ROWS_PER_NOTE + 1;
                assert!((middle[row] - 20.0 * 0.2f32.log10()).abs() < 1.0);
            }
        }
    }

    #[test]
    fn the_rows_follow_the_tuning() {
        let sound = tones(RATE, 1.0, &[&[57.4]]);
        let plan = NotePlan::new(RATE, HOP, 40.0);
        let picture = plan.run(sound, 0, 90).into_picture();
        let level = |row: usize| picture[(plan.rows() - 1 - row) * 90 + 45];
        let a4 = 57 * ROWS_PER_NOTE + 1;
        assert!((level(a4) - 20.0 * 0.2f32.log10()).abs() < 1.0);
        assert!(level(a4 - 1).max(level(a4 + 1)) < level(a4) - 6.0);
    }

    #[test]
    fn two_notes_a_semitone_apart_are_two_lines() {
        for note in [48.0, 57.0, 69.0, 81.0] {
            let sound = tones(RATE, 1.0, &[&[note, note + 1.0]]);
            let got = levels(&sound, RATE, HOP);
            // They beat, so look at the mean of a while.
            let mean = |row: usize| got[30..60].iter().map(|c| c[row]).sum::<f32>() / 30.0;
            let row = note as usize * ROWS_PER_NOTE + 1;
            let between = mean(row + 1).max(mean(row + 2));
            let (a, b) = (mean(row), mean(row + 3));
            assert!(
                a.min(b) > between + 3.0,
                "{note}: {a} {b}, {between} between"
            );
        }
    }

    #[test]
    fn a_change_of_note_is_seen_within_two_columns() {
        let sound = tones(RATE, 0.5, &[&[60.0], &[64.0]]);
        let got = levels(&sound, RATE, HOP);
        let change = (0.5 * f64::from(RATE) / HOP as f64) as usize;
        let louder = |c: usize| {
            let row = |n: usize| got[c][n * ROWS_PER_NOTE + 1];
            row(64) > row(60)
        };
        assert!(!louder(change - 3) && louder(change + 3));
    }

    #[test]
    fn a_click_is_not_a_note() {
        let mut sound = tones(RATE, 1.0, &[&[57.0]]);
        sound[24_000] += 0.9;
        let got = levels(&sound, RATE, HOP);
        assert_eq!(notes_within(&got[24_000 / HOP], 20.0), [57]);
    }

    #[test]
    fn a_short_sound_is_seen_in_long_columns() {
        // 8192 samples per column, and a sound of 20 ms.
        let sound = vec![0f32; 48_000 * 4];
        let tone = tones(RATE, 0.02, &[&[84.0]]);
        for start in (10_000..11 * 8192).step_by(8192 + 1111) {
            let mut one = sound.clone();
            one[start..start + tone.len()].copy_from_slice(&tone);
            let got = levels(&one, RATE, 8192);
            let most = got
                .iter()
                .map(|c| c[84 * ROWS_PER_NOTE + 1])
                .fold(SILENT_DB, f32::max);
            assert!(most > -50.0, "at {start}: {most} dB");
        }
    }

    #[test]
    fn live_columns_are_those_of_the_whole_sound() {
        let sound = tones(RATE, 0.8, &[&[40.0, 57.0], &[45.0, 61.0], &[33.0, 72.0]]);
        for hop in [2048, HOP, 128] {
            let plan = NotePlan::from_octave(RATE, hop, 0.0, 1);
            let rows = plan.rows();
            let run = |sound: &[f32], from: usize, to: usize| {
                let read = plan.samples_for(from, to - from, sound.len());
                let start = from * hop - read.start;
                plan.run(sound[read].to_vec(), start, to - from)
                    .into_picture()
            };
            let end = plan.settled(sound.len());
            let whole = run(&sound, 0, end);
            // The sound comes 0.07 s at a time.
            let mut done = 0;
            for heard in (0..=sound.len()).step_by(3360) {
                let to = plan.settled(heard);
                if to == done {
                    continue;
                }
                let part = run(&sound[..heard], done, to);
                for row in 0..rows {
                    for col in done..to {
                        let a = part[row * (to - done) + col - done];
                        let b = whole[row * end + col];
                        // Only the levels that can be seen.
                        if a.max(b) > -45.0 {
                            assert!((a - b).abs() < 1.0, "hop {hop} {row} {col}: {a} {b}");
                        }
                    }
                }
                done = to;
            }
            assert!(done > 0 && end * hop > sound.len() - 24_000);
        }
    }

    #[test]
    fn octaves_left_out_are_silent_and_the_others_nearly_the_same() {
        let sound = tones(RATE, 1.0, &[&[40.0, 57.0]]);
        let cols = sound.len() / HOP;
        let run = |first| {
            NotePlan::from_octave(RATE, HOP, 0.0, first)
                .run(sound.clone(), 0, cols)
                .into_picture()
        };
        let (all, some) = (run(0), run(4));
        let rows = all.len() / cols;
        let at = |of: &[f32], note: usize| of[(rows - 2 - note * ROWS_PER_NOTE) * cols + cols / 2];
        assert!((at(&all, 57) - at(&some, 57)).abs() < 0.5);
        assert!(at(&all, 40) > -20.0);
        assert_eq!(at(&some, 40), SILENT_DB);
    }

    #[test]
    fn tiles_join_up() {
        let sound = tones(RATE, 1.0, &[&[40.0, 57.0], &[45.0, 61.0], &[33.0, 72.0]]);
        let plan = NotePlan::new(RATE, HOP, 0.0);
        let cols = 256;
        let whole = plan.run(sound.clone(), 0, cols).into_picture();
        let first = 128;
        let read = plan.samples_for(first, cols - first, sound.len());
        let part = plan
            .run(
                sound[read.clone()].to_vec(),
                first * HOP - read.start,
                cols - first,
            )
            .into_picture();
        for (a, b) in whole.chunks(cols).zip(part.chunks(cols - first)) {
            for (a, b) in a[first..].iter().zip(b) {
                assert!((a - b).abs() < 0.5 || a.max(*b) < -90.0, "{a} {b}");
            }
        }
    }
}
