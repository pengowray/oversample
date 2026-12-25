//! A quick look at a recording for the Chromagram view: how sharp or flat its
//! notes are, and which octaves have notes.

use crate::dsp::notes::{
    half_band_filter, halve_rate, hann, note_hz, note_of_hz, NotePlan, MAX_OCTAVES, MAX_STRIDE,
    MUSIC_OCTAVES, NOTES, ROWS_PER_OCTAVE, SILENT_DB,
};
use realfft::{num_complex::Complex, RealFftPlanner, RealToComplex};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// Samples in each column of the levels that [`Survey::add_levels`] takes.
pub const HOP: usize = 8192;
/// At most this many columns are looked at: 65 s at 48 kHz, 8 s at 384 kHz.
const MOST_COLUMNS: usize = 384;
/// A longer recording is looked at in this many places.
const PLACES: usize = 12;

/// The tuning is measured from C3 to B6. The peaks of lower notes that sound
/// together are not separate, and higher ones are mostly overtones, which are
/// a little sharp on a piano.
const TUNING_FROM: f64 = 36.0;
const TUNING_TO: f64 = 84.0;
const TUNING_WINDOW_SECS: f64 = 0.36;
/// A peak counts when it is at most this far below the highest one at that
/// time, and that one is over [`TUNING_FLOOR_DB`].
const PEAK_RANGE_DB: f32 = 20.0;
const TUNING_FLOOR_DB: f32 = -75.0;
/// And when half a window earlier there was a peak this near (semitones): a
/// held note, not a glide or noise.
const HELD: f64 = 0.1;
/// Peaks this near the most common place between two notes belong to it.
const NEAR_CENTS: i32 = 15;
/// The least part of the peaks that must be near it. In noise and speech it is
/// 0.31 to 0.36, in the music tried 0.43 to 0.98.
const LEAST_NEAR: f32 = 0.42;
/// And the least number of note names among them: one bird call or hum is not a
/// scale.
const LEAST_NAMES: usize = 4;
/// A smaller difference from A4 = 440 Hz is left out (cents).
const IN_TUNE_CENTS: f32 = 6.0;

/// A note counts when it is at most this far below the loudest at that time,
/// and when that one is at most [`QUIET_DB`] below the loudest of all.
const NOTE_RANGE_DB: f32 = 15.0;
const QUIET_DB: f32 = 25.0;
/// Peaks at up to this many times the frequency of a louder note are its
/// overtones.
const OVERTONES: usize = 24;
/// An octave is shown when it has notes in this part of the time, or once the
/// loudest note, so that a short note on its own is not left out.
const LEAST_PART: f32 = 0.03;
/// In shorter columns than [`HOP`], a note must be the loudest for this many
/// samples: 43 ms at 48 kHz, 5 ms at 384 kHz. A click is shorter.
const LEAST_SAMPLES: usize = 2048;
/// The loudest note must be at most this far below the loudest within [`HOP`]
/// samples (dB). Where a note begins and ends, its peak is lower and can be in
/// the next row, which can belong to the octave below.
const EDGE_DB: f32 = 6.0;
/// With fewer octaves than this, the rows are higher than they need to be.
const FEWEST_OCTAVES: usize = 2;

/// In live sound, the octaves are chosen when this many columns are not quiet:
/// 2.7 s at 48 kHz, 0.3 s at 384 kHz.
const LIVE_COLUMNS: usize = 16;
/// The columns of live sound that are kept: 12 minutes at 48 kHz, 87 s at
/// 384 kHz.
const LIVE_COLUMNS_KEPT: usize = 4096;
/// Live sound under this level has no notes (dB).
const LIVE_FLOOR_DB: f32 = -75.0;
/// When live sound gets this much louder (dB), the octaves are chosen again:
/// those before can be of the noise before the music.
const LOUDER_DB: f32 = 10.0;
/// A tuning this near the one in use is the same one (cents). A row of the
/// Chromagram is 33 cents.
const SAME_TUNING_CENTS: f32 = 8.0;
/// Another tuning of live sound is used when it was found this many times in a
/// row, about once a second.
const TUNING_TIMES: usize = 3;
/// What was heard this long ago counts half for the tuning of live sound.
const TUNING_HALF_LIFE_SECS: f64 = 45.0;

/// The columns to look at in a recording with `total` samples, a few at a time.
pub fn places(total: usize) -> Vec<Range<usize>> {
    let cols = total.div_ceil(HOP);
    let each = MOST_COLUMNS / PLACES;
    if cols <= MOST_COLUMNS {
        return (0..cols)
            .step_by(each)
            .map(|from| from..(from + each).min(cols))
            .collect();
    }
    (0..PLACES)
        .map(|i| i * (cols - each) / (PLACES - 1))
        .map(|from| from..from + each)
        .collect()
}

/// Collects what is in the places of a recording that are looked at.
pub struct Survey {
    tuner: Tuner,
    octaves: OctavesHeard,
}

impl Survey {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            tuner: Tuner::new(f64::from(sample_rate)),
            octaves: OctavesHeard::default(),
        }
    }

    /// The plan for the levels that [`Self::add_levels`] takes.
    pub fn plan(sample_rate: u32) -> NotePlan {
        NotePlan::new(sample_rate, HOP, 0.0)
    }

    /// Takes the pitches in a part of the recording.
    pub fn add_pitches(&mut self, samples: &[f32]) {
        self.tuner.add(samples);
    }

    /// Takes the levels of some columns, as `NoteRun::into_picture` returns
    /// them.
    pub fn add_levels(&mut self, levels: &[f32], cols: usize) {
        self.octaves.add(levels, cols);
    }

    /// How sharp (above 0) or flat the notes are (cents, −50 to 50), from
    /// those with A4 = 440 Hz. 0 when they are near it or no tuning is found.
    pub fn tuning(&self) -> f32 {
        self.tuner.cents().unwrap_or(0.0)
    }

    /// The octaves from the lowest to the highest with notes, among `within`.
    /// `None` when there is no sound.
    pub fn octaves(&self, within: Range<usize>) -> Option<Range<usize>> {
        self.octaves.range(within)
    }

    /// The level of the loudest note in these octaves (dB).
    pub fn loudest(&self, within: Range<usize>) -> f32 {
        self.octaves.loudest(&within)
    }
}

/// Follows live sound: the tuning and the octaves with notes of what was heard
/// so far.
///
/// The rows of the view move when these change, so that must be rare. Octaves
/// are only added, until the sound gets much louder. The tuning changes when
/// the same other one was found a few times in a row.
pub struct LiveSurvey {
    survey: Survey,
    plan: Rc<NotePlan>,
    sample_rate: u32,
    /// The octaves that are looked at.
    within: Range<usize>,
    has_tuning: bool,
    /// The next column to look at.
    next: usize,
    octaves: Option<Range<usize>>,
    /// How loud the sound was when the octaves were chosen (dB).
    chosen_at: f32,
    cents: f32,
    /// Another tuning, and how many times in a row it was found.
    other: (f32, usize),
}

/// A part of live sound for [`LiveSurvey`]. Samples and columns are counted
/// from the start of the sound.
#[derive(Clone, Debug, PartialEq)]
pub struct LivePart {
    /// The samples to read.
    pub read: Range<usize>,
    pub cols: Range<usize>,
    /// Where the tuning is measured. The start is in the part before.
    pitches: Range<usize>,
}

impl LivePart {
    /// The first column's place in the samples that were read.
    pub fn start(&self) -> usize {
        self.cols.start * HOP - self.read.start
    }
}

impl LiveSurvey {
    /// Looks at the octaves `within`, and at the tuning if `has_tuning`.
    pub fn new(sample_rate: u32, within: Range<usize>, has_tuning: bool) -> Self {
        Self {
            survey: Survey::new(sample_rate),
            plan: Rc::new(NotePlan::from_octave(sample_rate, HOP, 0.0, within.start)),
            sample_rate,
            within,
            has_tuning,
            next: 0,
            octaves: None,
            chosen_at: SILENT_DB,
            cents: 0.0,
            other: (0.0, 0),
        }
    }

    /// The plan for the levels that [`Self::hear`] takes.
    pub fn plan(&self) -> Rc<NotePlan> {
        self.plan.clone()
    }

    /// The next part to look at, about 1 s, when the samples `there` can be
    /// read. `None` until there is enough new sound. Of a long sound only the
    /// end is looked at.
    pub fn next_part(&self, there: Range<usize>) -> Option<LivePart> {
        let second = (self.sample_rate as usize).div_ceil(HOP);
        let end = self.plan.settled(there.end);
        let from = self
            .next
            .max(self.plan.first_after(there.start))
            .max(end.saturating_sub(MOST_COLUMNS) / MAX_STRIDE * MAX_STRIDE);
        let end = end.min(from + second.next_multiple_of(MAX_STRIDE));
        if end < from + second {
            return None;
        }
        let cols = from..end;
        // Pitches count from the second window on.
        let window = (TUNING_WINDOW_SECS * f64::from(self.sample_rate)) as usize;
        let pitches = (from * HOP).saturating_sub(window).max(there.start)..end * HOP;
        let read = self.plan.samples_for(from, cols.len(), there.end);
        Some(LivePart {
            read: read.start.min(pitches.start) / HOP * HOP..read.end,
            cols,
            pitches,
        })
    }

    /// Takes the pitches in a part.
    pub fn hear_pitches(&mut self, part: &LivePart, samples: &[f32]) {
        if !self.has_tuning {
            return;
        }
        let secs = part.cols.len() as f64 * HOP as f64 / f64::from(self.sample_rate);
        self.survey
            .tuner
            .fade(0.5f64.powf(secs / TUNING_HALF_LIFE_SECS) as f32);
        let at = part.pitches.start - part.read.start..part.pitches.end - part.read.start;
        self.survey.add_pitches(&samples[at]);
        let Some(cents) = self.survey.tuner.cents() else {
            self.other.1 = 0;
            return;
        };
        // 50 cents up is the same as 50 cents down.
        let apart = |a: f32, b: f32| ((a - b + 50.0).rem_euclid(100.0) - 50.0).abs();
        self.other = if apart(cents, self.cents) <= SAME_TUNING_CENTS {
            (cents, 0)
        } else if apart(cents, self.other.0) <= SAME_TUNING_CENTS {
            (cents, self.other.1 + 1)
        } else {
            (cents, 1)
        };
        if self.other.1 >= TUNING_TIMES {
            self.cents = cents;
            self.other.1 = 0;
        }
    }

    /// Takes the levels of a part, as `NoteRun::into_picture` returns them.
    pub fn hear_levels(&mut self, part: &LivePart, levels: &[f32]) {
        self.next = part.cols.end;
        let heard = &mut self.survey.octaves;
        heard.add(levels, part.cols.len());
        if heard.columns.len() > LIVE_COLUMNS_KEPT {
            heard.columns.drain(..LIVE_COLUMNS_KEPT / 2);
        }
        // Not the loudest: that can be a knock on the microphone.
        let Some(loud) = heard.nth_loudest(&self.within, LIVE_COLUMNS) else {
            return;
        };
        if loud < LIVE_FLOOR_DB {
            return;
        }
        let Some(now) = heard.range_under(self.within.clone(), loud) else {
            return;
        };
        self.octaves = match self.octaves.take() {
            Some(old) if loud < self.chosen_at + LOUDER_DB => {
                self.chosen_at = self.chosen_at.min(loud);
                Some(old.start.min(now.start)..old.end.max(now.end))
            }
            _ => {
                self.chosen_at = loud;
                Some(now)
            }
        };
    }

    /// As [`Survey::tuning`].
    pub fn tuning(&self) -> f32 {
        self.cents
    }

    /// The octaves from the lowest to the highest with notes. `None` until
    /// there were notes for a while.
    pub fn octaves(&self) -> Option<Range<usize>> {
        self.octaves.clone()
    }
}

/// Finds the most common place of the pitches between two notes.
struct Tuner {
    halvings: usize,
    /// The sample rate after the halvings.
    rate: f64,
    halve: Vec<f32>,
    window: Vec<f32>,
    fft: Arc<dyn RealToComplex<f32>>,
    /// How strong the peaks were for each note name, at each number of cents
    /// above it.
    cents: Vec<[f32; 100]>,
}

impl Tuner {
    fn new(sample_rate: f64) -> Self {
        let mut halvings = 0;
        while note_hz(TUNING_TO) <= 0.4 * sample_rate / 2f64.powi(halvings + 1) {
            halvings += 1;
        }
        let rate = sample_rate / 2f64.powi(halvings);
        let window = hann(((TUNING_WINDOW_SECS * rate) as usize).max(2));
        let size = (window.len() * 4).next_power_of_two();
        Self {
            halvings: halvings as usize,
            rate,
            halve: half_band_filter(),
            window,
            fft: RealFftPlanner::<f32>::new().plan_fft_forward(size),
            cents: vec![[0.0; 100]; NOTES],
        }
    }

    fn add(&mut self, samples: &[f32]) {
        let mut samples = std::borrow::Cow::Borrowed(samples);
        for _ in 0..self.halvings {
            let mut half = Vec::new();
            halve_rate(&samples, &self.halve, samples.len().div_ceil(2), &mut half);
            samples = half.into();
        }
        let bin = self.rate / self.fft.len() as f64;
        let mut input = self.fft.make_input_vec();
        let mut bins = self.fft.make_output_vec();
        let mut scratch = self.fft.make_scratch_vec();
        let first = ((note_hz(TUNING_FROM) / bin).ceil() as usize).max(1);
        let last = ((note_hz(TUNING_TO) / bin) as usize).min(bins.len() - 2);
        if last <= first {
            // The sample rate is too low for these notes.
            return;
        }
        let mut earlier: Vec<f64> = Vec::new();
        for part in samples
            .windows(self.window.len())
            .step_by(self.window.len() / 2)
        {
            input.fill(0.0);
            for ((x, s), w) in input.iter_mut().zip(part).zip(&self.window) {
                *x = s * w;
            }
            if self
                .fft
                .process_with_scratch(&mut input, &mut bins, &mut scratch)
                .is_err()
            {
                return;
            }
            let db: Vec<f32> = bins[first - 1..=last + 1]
                .iter()
                .map(|b| 10.0 * Complex::norm_sqr(b).max(1e-14).log10())
                .collect();
            let most = db.iter().copied().fold(SILENT_DB, f32::max);
            let mut now = Vec::new();
            for (i, near) in db.windows(3).enumerate() {
                let &[a, b, c] = near else { continue };
                if most < TUNING_FLOOR_DB || b < most - PEAK_RANGE_DB || b <= a || b < c {
                    continue;
                }
                // The top of the parabola through the three levels.
                let off = 0.5 * (a - c) / (a - 2.0 * b + c);
                let note = note_of_hz(((first + i) as f64 + f64::from(off)) * bin);
                now.push(note);
                if earlier.iter().any(|e| (e - note).abs() < HELD) {
                    let cents = (note.fract() * 100.0) as usize;
                    self.cents[note as usize % NOTES][cents.min(99)] +=
                        10f32.powf((b - most) / 20.0);
                }
            }
            earlier = now;
        }
    }

    /// Makes what was heard so far count less.
    fn fade(&mut self, by: f32) {
        for peaks in self.cents.iter_mut().flatten() {
            *peaks *= by;
        }
    }

    /// As [`Survey::tuning`], `None` when no tuning is found.
    fn cents(&self) -> Option<f32> {
        let all: f32 = self.cents.iter().flatten().sum();
        if all <= 0.0 {
            return None;
        }
        let at = |c: i32| -> f32 {
            let c = c.rem_euclid(100) as usize;
            self.cents.iter().map(|name| name[c]).sum()
        };
        let near = || -NEAR_CENTS..=NEAR_CENTS;
        // More weight in the middle, so that the middle of a group wins.
        let group = |c: i32| -> f32 {
            near()
                .map(|d| at(c + d) * (NEAR_CENTS + 1 - d.abs()) as f32)
                .sum()
        };
        let most = (0..100)
            .max_by(|a, b| group(*a).total_cmp(&group(*b)))
            .unwrap_or(0);
        let weight: f32 = near().map(|d| at(most + d)).sum();
        if weight < LEAST_NEAR * all || self.names_near(most) < LEAST_NAMES {
            return None;
        }
        let mean = near().map(|d| at(most + d) * d as f32).sum::<f32>() / weight;
        let cents = most as f32 + 0.5 + mean;
        let cents = if cents > 50.0 { cents - 100.0 } else { cents };
        Some(if cents.abs() < IN_TUNE_CENTS {
            0.0
        } else {
            cents.round()
        })
    }

    /// How many note names have a good part of the peaks near `cents`.
    fn names_near(&self, cents: i32) -> usize {
        let mut of = [0f32; NOTES];
        for (name, peaks) in self.cents.iter().enumerate() {
            for d in -NEAR_CENTS..=NEAR_CENTS {
                // Near 0, the peaks of one note are under two names.
                let own = (name as i32 - (cents + d).div_euclid(100)).rem_euclid(NOTES as i32);
                of[own as usize] += peaks[(cents + d).rem_euclid(100) as usize];
            }
        }
        let all: f32 = of.iter().sum();
        of.iter().filter(|w| **w > 0.05 * all).count()
    }
}

/// The level of the loudest note in each octave of each column. Overtones of
/// a louder note are left out.
#[derive(Default)]
pub struct OctavesHeard {
    columns: Vec<[f32; MAX_OCTAVES]>,
}

impl OctavesHeard {
    /// Takes the levels of some columns, as `NoteRun::into_picture` returns
    /// them.
    pub fn add(&mut self, levels: &[f32], cols: usize) {
        if cols == 0 {
            return;
        }
        let rows = levels.len() / cols;
        // Row 0 is the highest.
        let at = |row: usize| &levels[row * cols..][..cols];
        let up: Vec<usize> = (2..=OVERTONES)
            .map(|n| ((n as f32).log2() * ROWS_PER_OCTAVE as f32).round() as usize)
            .collect();
        // Only notes of music have their overtones left out: the harmonics of
        // a bat's call are part of it.
        let first_low = rows.saturating_sub(MUSIC_OCTAVES * ROWS_PER_OCTAVE);
        let from = self.columns.len();
        self.columns.resize(from + cols, [SILENT_DB; MAX_OCTAVES]);
        let mut lower = vec![SILENT_DB; cols];
        for row in 1..rows.saturating_sub(1) {
            lower.fill(SILENT_DB);
            for low in up
                .iter()
                .flat_map(|up| [row + up - 1, row + up, row + up + 1])
                .filter(|low| (first_low..rows).contains(low))
            {
                for (l, level) in lower.iter_mut().zip(at(low)) {
                    *l = l.max(*level);
                }
            }
            let octave = (rows - 1 - row) / ROWS_PER_OCTAVE;
            let beside = at(row - 1).iter().zip(at(row + 1));
            for (((column, level), (a, b)), lower) in self.columns[from..]
                .iter_mut()
                .zip(at(row))
                .zip(beside)
                .zip(&lower)
            {
                if level >= a && level >= b && level >= lower {
                    column[octave] = column[octave].max(*level);
                }
            }
        }
    }

    fn loudest(&self, within: &Range<usize>) -> f32 {
        self.columns
            .iter()
            .map(|c| top(c, within))
            .fold(SILENT_DB, f32::max)
    }

    /// The level of the loudest note in the `n`th loudest column.
    fn nth_loudest(&self, within: &Range<usize>, n: usize) -> Option<f32> {
        let mut tops: Vec<f32> = self.columns.iter().map(|c| top(c, within)).collect();
        if tops.len() < n {
            return None;
        }
        let (_, nth, _) = tops.select_nth_unstable_by(n - 1, |a, b| b.total_cmp(a));
        Some(*nth)
    }

    /// The octaves from the lowest to the highest that have the loudest note
    /// for [`LEAST_SAMPLES`]. A column has `hop` samples, and `loudest` is the
    /// level of the recording's loudest note.
    pub fn loud_octaves(
        &self,
        within: Range<usize>,
        loudest: f32,
        hop: usize,
    ) -> Option<Range<usize>> {
        let within = within.start..within.end.min(MAX_OCTAVES);
        let counts = self.with_loudest(&within, loudest, HOP.div_ceil(hop));
        let loud = |o: &usize| counts[*o] * hop >= LEAST_SAMPLES;
        Some(within.clone().find(loud)?..within.clone().rev().find(loud)? + 1)
    }

    /// How many columns have their loudest note in each octave. Quiet columns
    /// and the edges of louder notes, up to `reach` columns away, are left out.
    fn with_loudest(
        &self,
        within: &Range<usize>,
        loudest: f32,
        reach: usize,
    ) -> [usize; MAX_OCTAVES] {
        let tops: Vec<f32> = self.columns.iter().map(|c| top(c, within)).collect();
        let mut counts = [0; MAX_OCTAVES];
        for (i, (column, &most)) in self.columns.iter().zip(&tops).enumerate() {
            let near = &tops[i.saturating_sub(reach)..(i + reach + 1).min(tops.len())];
            let near = near.iter().copied().fold(SILENT_DB, f32::max);
            if most < loudest - QUIET_DB || most < near - EDGE_DB {
                continue;
            }
            for octave in within.clone() {
                counts[octave] += usize::from(column[octave] >= most);
            }
        }
        counts
    }

    /// The octaves from the lowest to the highest with notes, among `within`.
    pub fn range(&self, within: Range<usize>) -> Option<Range<usize>> {
        let loudest = self.loudest(&within);
        self.range_under(within, loudest)
    }

    /// As [`Self::range`], when `loudest` is the level of the loudest note.
    fn range_under(&self, within: Range<usize>, loudest: f32) -> Option<Range<usize>> {
        let within = within.start..within.end.min(MAX_OCTAVES);
        if within.is_empty() || loudest <= SILENT_DB {
            return None;
        }
        let mut heard = 0;
        let mut with_notes = [0usize; MAX_OCTAVES];
        let with_loudest = self.with_loudest(&within, loudest, 1);
        for column in &self.columns {
            let most = top(column, &within);
            if most < loudest - QUIET_DB {
                continue;
            }
            heard += 1;
            for octave in within.clone() {
                with_notes[octave] += usize::from(column[octave] > most - NOTE_RANGE_DB);
            }
        }
        let shown =
            |o: &usize| with_notes[*o] as f32 >= LEAST_PART * heard as f32 || with_loudest[*o] > 0;
        let first = within.clone().find(shown)?;
        let last = within.clone().rev().find(shown)?;
        let mut range = first..last + 1;
        while range.len() < FEWEST_OCTAVES.min(within.len()) {
            if range.end < within.end {
                range.end += 1;
            } else {
                range.start -= 1;
            }
        }
        Some(range)
    }
}

/// The highest level of a column in these octaves.
fn top(column: &[f32; MAX_OCTAVES], within: &Range<usize>) -> f32 {
    let end = within.end.min(MAX_OCTAVES);
    column[within.start.min(end)..end]
        .iter()
        .copied()
        .fold(SILENT_DB, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// Sines at these notes (semitones above C0), `secs` for each chord.
    fn chords(rate: u32, secs: f64, chords: &[&[f64]]) -> Vec<f32> {
        let n = (secs * f64::from(rate)) as usize;
        chords
            .iter()
            .flat_map(|chord| {
                (0..n).map(move |i| {
                    let t = i as f64 / f64::from(rate);
                    chord
                        .iter()
                        .map(|&note| 0.1 * (std::f64::consts::TAU * note_hz(note) * t).sin() as f32)
                        .sum()
                })
            })
            .collect()
    }

    fn survey(samples: &[f32], rate: u32) -> Survey {
        let plan = Survey::plan(rate);
        let mut survey = Survey::new(rate);
        for place in places(samples.len()) {
            let read = plan.samples_for(place.start, place.len(), samples.len());
            let part = samples[read.clone()].to_vec();
            survey.add_pitches(&part);
            let levels = plan
                .run(part, place.start * HOP - read.start, place.len())
                .into_picture();
            survey.add_levels(&levels, place.len());
        }
        survey
    }

    /// C major, then F, G and A minor, `sharp` semitones above A4 = 440 Hz.
    fn music(sharp: f64) -> Vec<f32> {
        let of = |chord: [f64; 3]| chord.map(|n| n + sharp);
        chords(
            RATE,
            1.5,
            &[
                &of([48.0, 52.0, 55.0]),
                &of([53.0, 57.0, 60.0]),
                &of([55.0, 59.0, 62.0]),
                &of([57.0, 60.0, 64.0]),
            ],
        )
    }

    #[test]
    fn the_tuning_of_music_is_found() {
        for cents in [-45.0, -30.0, -8.0, 8.0, 30.0, 45.0] {
            let got = survey(&music(cents / 100.0), RATE).tuning();
            assert!((f64::from(got) - cents).abs() <= 2.0, "{cents}: {got}");
        }
        assert_eq!(survey(&music(0.0), RATE).tuning(), 0.0);
        assert_eq!(survey(&music(0.03), RATE).tuning(), 0.0);
    }

    #[test]
    fn noise_and_a_single_tone_have_no_tuning() {
        let mut seed = 1u32;
        let noise: Vec<f32> = (0..RATE as usize * 10)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as f32 / u32::MAX as f32 - 0.5
            })
            .collect();
        assert_eq!(survey(&noise, RATE).tuning(), 0.0);
        let tone = chords(RATE, 5.0, &[&[57.3]]);
        assert_eq!(survey(&tone, RATE).tuning(), 0.0);
        assert_eq!(survey(&vec![0.0; 100_000], RATE).tuning(), 0.0);
        assert_eq!(survey(&vec![0.0; 100_000], RATE).octaves(1..9), None);
        assert_eq!(survey(&[], RATE).octaves(1..9), None);
        for rate in [1, 10, 100, 300, 1000] {
            assert_eq!(survey(&noise[..30_000], rate).tuning(), 0.0);
        }
    }

    #[test]
    fn the_octaves_with_notes_are_found() {
        assert_eq!(survey(&music(0.0), RATE).octaves(1..10), Some(4..6));
        // One octave is too few.
        let tone = chords(RATE, 3.0, &[&[57.0]]);
        assert_eq!(survey(&tone, RATE).octaves(1..10), Some(4..6));
        assert_eq!(survey(&tone, RATE).octaves(1..5), Some(3..5));
        // Calls of 5 ms at 45 kHz, 10 a second.
        let call = chords(384_000, 0.005, &[&[note_of_hz(45_000.0)]]);
        let mut bat = vec![0f32; 384_000 * 3];
        for at in (10_000..bat.len() - call.len()).step_by(38_400) {
            bat[at..at + call.len()].copy_from_slice(&call);
        }
        assert_eq!(survey(&bat, 384_000).octaves(8..14), Some(11..13));
    }

    #[test]
    fn overtones_do_not_count_but_a_short_melody_does() {
        // A2 with overtones up to 5 kHz, for a minute.
        let a2 = 33.0;
        let tone: Vec<f64> = (1..=40).map(|n| a2 + 12.0 * f64::from(n).log2()).collect();
        let mut sound = vec![0f32; RATE as usize * 60];
        for (n, note) in tone.iter().enumerate() {
            let one = chords(RATE, 60.0, &[&[*note]]);
            for (s, x) in sound.iter_mut().zip(one) {
                *s += x * 0.8f32.powi(n as i32);
            }
        }
        assert_eq!(survey(&sound, RATE).octaves(1..10), Some(2..4));
        // Then A6 alone for 1 s.
        sound.extend(chords(RATE, 1.0, &[&[81.0]]));
        assert_eq!(survey(&sound, RATE).octaves(1..10), Some(2..7));
    }

    #[test]
    fn loud_notes_of_a_part_are_found() {
        // A5, 50 ms of A6 and a click, in columns of 512 samples.
        let mut sound = chords(RATE, 0.5, &[&[69.0]]);
        sound.extend(chords(RATE, 0.05, &[&[81.0]]));
        sound.extend(vec![0.0; 10_000]);
        sound.push(0.5);
        sound.extend(vec![0.0; 10_000]);
        let cols = sound.len() / 512;
        let levels = NotePlan::new(RATE, 512, 0.0)
            .run(sound, 0, cols)
            .into_picture();
        let mut heard = OctavesHeard::default();
        heard.add(&levels, cols);
        assert_eq!(heard.loud_octaves(1..10, -20.0, 512), Some(5..7));
        assert_eq!(heard.loud_octaves(1..10, 10.0, 512), None);

        // C3 begins and ends with a little of B2.
        let mut sound = vec![0.0; 30_000];
        sound.extend(chords(RATE, 1.0, &[&[36.0]]));
        sound.extend(vec![0.0; 30_000]);
        let cols = sound.len() / 512;
        let levels = NotePlan::new(RATE, 512, 0.0)
            .run(sound, 0, cols)
            .into_picture();
        let mut heard = OctavesHeard::default();
        heard.add(&levels, cols);
        assert_eq!(heard.loud_octaves(1..10, -20.0, 512), Some(3..4));
    }

    /// What a live survey finds after each step of 0.1 s, when the last
    /// `kept` samples can be read.
    fn live(samples: &[f32], rate: u32, within: Range<usize>, kept: usize) -> LiveSurvey {
        let mut survey = LiveSurvey::new(rate, within, rate < 100_000);
        hear_live(&mut survey, samples, rate, kept, 0);
        survey
    }

    fn hear_live(survey: &mut LiveSurvey, all: &[f32], rate: u32, kept: usize, from: usize) {
        let step = rate as usize / 10;
        for end in (from + step..=all.len()).step_by(step) {
            while let Some(part) = survey.next_part(end.saturating_sub(kept)..end) {
                assert!(part.read.end <= end);
                let samples = all[part.read.clone()].to_vec();
                survey.hear_pitches(&part, &samples);
                let levels = survey
                    .plan()
                    .run(samples, part.start(), part.cols.len())
                    .into_picture();
                survey.hear_levels(&part, &levels);
            }
        }
    }

    #[test]
    fn live_music_gets_its_own_octaves_and_tuning() {
        let all = 1..11;
        let kept = 12 * RATE as usize;
        // Not at once: 3 s are too few.
        let sharp = music(0.3);
        assert_eq!(
            live(&sharp[..120_000], RATE, all.clone(), kept).octaves(),
            None
        );
        let twice = [sharp.clone(), sharp].concat();
        let survey = live(&twice, RATE, all.clone(), kept);
        assert_eq!(survey.octaves(), Some(4..6));
        assert!((survey.tuning() - 30.0).abs() <= 2.0, "{}", survey.tuning());

        // Silence changes nothing. A short high note adds its octave, and it
        // stays.
        let mut sound = [twice, vec![0.0; 480_000]].concat();
        let mut survey = live(&sound, RATE, all, kept);
        assert_eq!((survey.octaves(), survey.tuning()), (Some(4..6), 30.0));
        let from = sound.len();
        sound.extend(chords(RATE, 0.6, &[&[90.0]]));
        sound.extend(music(0.3));
        sound.extend(music(0.3));
        hear_live(&mut survey, &sound, RATE, kept, from);
        assert_eq!((survey.octaves(), survey.tuning()), (Some(4..8), 30.0));
    }

    #[test]
    fn the_octaves_of_quiet_noise_are_forgotten_when_music_begins() {
        // A hum at 40 Hz, then music 30 dB louder.
        let mut sound: Vec<f32> = chords(RATE, 6.0, &[&[note_of_hz(40.0)]])
            .iter()
            .map(|s| s * 0.03)
            .collect();
        assert_eq!(live(&sound, RATE, 1..11, 1 << 20).octaves(), Some(1..3));
        sound.extend(music(0.0));
        assert_eq!(live(&sound, RATE, 1..11, 1 << 20).octaves(), Some(4..6));
        // Sound under the floor has no octaves.
        let quiet: Vec<f32> = music(0.0).iter().map(|s| s * 1e-4).collect();
        assert_eq!(live(&quiet, RATE, 1..11, 1 << 20).octaves(), None);
    }

    #[test]
    fn live_bat_calls_get_their_octaves() {
        let rate = 384_000;
        let call = chords(rate, 0.005, &[&[note_of_hz(45_000.0)]]);
        let mut bat = vec![0f32; rate as usize * 4];
        for at in (10_000..bat.len() - call.len()).step_by(38_400) {
            bat[at..at + call.len()].copy_from_slice(&call);
        }
        let survey = live(&bat, rate, 8..14, 1 << 22);
        assert_eq!((survey.octaves(), survey.tuning()), (Some(11..13), 0.0));
    }

    #[test]
    fn of_a_long_live_sound_the_end_is_looked_at() {
        let survey = LiveSurvey::new(RATE, 1..11, true);
        let part = survey.next_part(0..RATE as usize * 3600).unwrap();
        let first = 3600 * RATE as usize / HOP - part.cols.start;
        assert!(
            (MOST_COLUMNS..MOST_COLUMNS + 2 * MAX_STRIDE).contains(&first),
            "{first}"
        );
        assert_eq!(part.cols.len(), MAX_STRIDE);
        // The oldest sound is gone.
        let there = 1_000_000..1_400_000;
        let part = survey.next_part(there.clone()).unwrap();
        assert!(part.cols.start * HOP > there.start && part.read.end <= there.end);
        assert_eq!(survey.next_part(0..40_000), None);
    }

    #[test]
    fn long_recordings_are_looked_at_from_start_to_end() {
        for total in [0, 1, HOP * 10, HOP * MOST_COLUMNS, HOP * 384 + 1, 1 << 30] {
            let places = places(total);
            let cols = total.div_ceil(HOP);
            let looked_at: usize = places.iter().map(|p| p.len()).sum();
            assert_eq!(looked_at, cols.min(MOST_COLUMNS));
            assert_eq!(places.first().map_or(0, |p| p.start), 0);
            assert_eq!(places.last().map_or(0, |p| p.end), cols);
            assert!(places.windows(2).all(|p| p[0].end <= p[1].start));
        }
    }
}
