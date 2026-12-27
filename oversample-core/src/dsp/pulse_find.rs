//! Finds the short sounds ("pulses") in the last second or two of audio, and
//! makes an enlarged spectrogram picture of one of them: a bat's call, a
//! syllable of a bird's song, a click. For the app's pulse box, which follows
//! the play position or the microphone.
//!
//! [`call_detect`](super::call_detect) is not used for this: it searches from
//! 15 kHz up, needs about a second of lead-in before each stretch, and
//! reports a call only once it has ended. This finder works on any band and
//! rate, and measures the noise floor from the stretch it looks at. It only
//! has to choose what to show, so it does not say what made the sound.
//!
//! ## Finding
//!
//! 1. [`PulseColumns`] keeps FFT columns of the stretch, in dB. When the
//!    stretch moves on, only the new columns are computed.
//! 2. Each bin's floor is the [`FLOOR_PERCENTILE`] of its levels over the
//!    stretch plus [`FLOOR_MARGIN_DB`], so a steady tone or insect is part of
//!    the floor.
//! 3. A pulse starts when a bin's excess over its floor (its level is averaged
//!    with its two neighbours' first) passes [`START_DB`], and goes on while one is over
//!    [`KEEP_DB`]. Short gaps are joined ([`gap_s`]).
//! 4. The ends more than [`RANGE_DB`] below the pulse's loudest column are cut
//!    off, and a faint sound straight after a much louder one is dropped as
//!    its echo.
//!
//! ## A whole recording
//!
//! [`Pulses`] is the same search in pieces of a recording, for next and
//! previous pulse and for measurements of a pulse. Each piece has a noise
//! floor of its own.
//!
//! ## The picture
//!
//! [`picture`] computes one FFT per pixel column, with a window matched to
//! the pulse ([`matched_window_s`]): short for a steep sweep, long for a
//! constant-frequency call. The main spectrogram has one FFT size for every
//! sound in the recording.

use super::fft::{hann_window, plan_fft_forward};
use crate::measure::worker::Wire;
use crate::measure::{Cut, Edges, Measure, Pace, PieceSound, Pieces};
use realfft::num_complex::Complex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Column spacing and the bin width the FFT size is chosen for, as in
/// `call_detect`.
const HOP_S: f64 = 0.001;
const BIN_HZ: f64 = 375.0;
const MIN_FFT: usize = 128;

/// The part of a bin's levels, from the quietest, that is taken as noise.
/// Under a half, so pulses may fill more than half of the stretch.
const FLOOR_PERCENTILE: f64 = 0.35;
/// Noise reads this far above its 35th percentile, in dB: it puts the floor
/// 2 dB above the noise's mean power, where `call_detect` has it.
const FLOOR_MARGIN_DB: f32 = 5.5;
/// Most columns the floor is measured on.
const FLOOR_COLUMNS: usize = 128;
const START_DB: f32 = 12.0;
const KEEP_DB: f32 = 9.0;
/// A pulse's ends and frequency range are where it is within this of its
/// loudest point, in dB.
pub const RANGE_DB: f32 = 20.0;
/// Quiet bins that a pulse's frequency range may cross.
const RANGE_GAP_BINS: usize = 3;
/// A sound that starts within this long after a pulse's end...
const ECHO_S: f64 = 0.03;
/// ...and is at least this much fainter is taken as its echo.
const ECHO_DB: f32 = 12.0;
/// Levels are not taken below this (dB, full-scale sine = 0), so a column of
/// digital silence does not give an endless excess.
pub(super) const LOWEST_DB: f32 = -150.0;

/// Gaps shorter than this join the sounds on either side: 3 ms for a sound
/// loudest at 15 kHz or above, as calls in a feeding buzz are about 5 ms
/// apart, and 12 ms below, where syllables have short dips.
fn gap_s(peak_hz: f32) -> f64 {
    if peak_hz >= 15_000.0 {
        0.003
    } else {
        0.012
    }
}

/// One pulse. Times in seconds from the recording's first sample.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pulse {
    pub start_s: f64,
    pub end_s: f64,
    /// The frequencies through the peak that came within [`RANGE_DB`] of it.
    pub lo_hz: f32,
    pub hi_hz: f32,
    pub peak_hz: f32,
    /// How far the peak is over the noise floor, in dB.
    pub peak_db: f32,
    /// The sound had not ended at the stretch's end.
    pub unfinished: bool,
}

/// The pulses of a recording, in pieces. A pulse belongs to the piece it
/// starts in, and has the same start and end whichever part is asked for.
pub struct Pulses;

/// The band pulses are looked for in, Hz.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PulseBand {
    pub lo_hz: f32,
    pub hi_hz: f32,
}

/// Columns computed between two pauses.
const COLUMNS_PER_REST: usize = 32;

impl Measure for Pulses {
    const NAME: &'static str = "pulses";
    const WIRE: Option<Wire<Self>> = Some(Wire::short());
    type Settings = PulseBand;
    type Join = ();
    type Piece = Vec<Pulse>;
    type Out = Vec<Pulse>;

    fn cut(_: &PulseBand, rate: u32, _total: u64) -> Cut {
        let secs = |s: f64| (s * f64::from(rate)).round() as u64;
        // Bat calls are short and many. Syllables of birds and people are
        // longer, and the floor needs quiet between them.
        let (len, around) = if rate > 96_000 {
            (0.8, 0.4)
        } else {
            (2.0, 1.0)
        };
        Cut {
            len: secs(len).max(1),
            lead: secs(around / 2.0),
            trail: secs(around),
            edges: Edges::Whole,
        }
    }

    async fn piece(
        band: &PulseBand,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<Vec<Pulse>> {
        let span = sound.span;
        let samples = &sound.views[0];
        let mut columns = PulseColumns::new(sound.rate);
        let hop = columns.hop * COLUMNS_PER_REST;
        let mut to = span.from;
        while to < span.to {
            to = (to + hop as u64).min(span.to);
            if let Some((start, len)) = columns.move_to(span.from, to) {
                let at = (start - span.from) as usize;
                columns.add(start, samples.get(at..at + len).unwrap_or(&[]));
            }
            pace.rest().await?;
        }
        let rate = f64::from(sound.rate);
        let (from, to) = (span.start as f64 / rate, span.end as f64 / rate);
        let mut found = columns.find((band.lo_hz, band.hi_hz));
        // One that began before the piece is in the piece before.
        found.retain(|p| (p.start_s >= from || span.start == 0) && p.start_s < to);
        Some(found)
    }

    fn bytes(piece: &Vec<Pulse>) -> usize {
        piece.capacity() * std::mem::size_of::<Pulse>()
    }

    fn join(_: &PulseBand, _: &(), pieces: &Pieces<'_, Vec<Pulse>>) -> Vec<Pulse> {
        let (from, to) = pieces.secs();
        pieces
            .pieces
            .iter()
            .flat_map(|(_, p)| p.iter().copied())
            .filter(|p| p.end_s > from && p.start_s < to)
            .collect()
    }
}

/// FFT columns of a stretch of a recording.
pub struct PulseColumns {
    rate: u32,
    fft: usize,
    hop: usize,
    /// Number of the first column kept: column `k` is of samples
    /// `k * hop .. k * hop + fft`.
    first: u64,
    /// Levels in dB, each bin averaged with its two neighbours.
    columns: VecDeque<Vec<f32>>,
}

impl PulseColumns {
    pub fn new(rate: u32) -> Self {
        let rate_f = f64::from(rate);
        // A length with a large prime factor takes several times as long.
        let quick = |n: &usize| {
            let mut n = *n;
            for f in [2, 3, 5] {
                while n.is_multiple_of(f) {
                    n /= f;
                }
            }
            n == 1
        };
        let least = (rate_f / BIN_HZ / 2.0).round().max(1.0) as usize;
        let half = (least..).find(quick).unwrap_or(least);
        Self {
            rate,
            fft: (half * 2).max(MIN_FFT),
            hop: ((rate_f * HOP_S).round() as usize).max(1),
            first: 0,
            columns: VecDeque::new(),
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Move the stretch to samples `from..to`. Columns outside it are
    /// dropped. Returns the samples to pass to [`add`](Self::add), as the
    /// first one and how many, or `None` when every column is there.
    pub fn move_to(&mut self, from: u64, to: u64) -> Option<(u64, usize)> {
        let (hop, fft) = (self.hop as u64, self.fft as u64);
        let k0 = from.div_ceil(hop);
        // One past the last whole column.
        let k1 = to.checked_sub(fft).map_or(k0, |t| (t / hop + 1).max(k0));
        let have_end = self.first + self.columns.len() as u64;
        if k0 < self.first || k0 > have_end {
            self.columns.clear();
            self.first = k0;
        }
        while self.first < k0 {
            self.columns.pop_front();
            self.first += 1;
        }
        self.columns.truncate((k1 - k0) as usize);
        let next = self.first + self.columns.len() as u64;
        (next < k1).then(|| (next * hop, ((k1 - next - 1) * hop + fft) as usize))
    }

    /// Add the samples [`move_to`](Self::move_to) asked for. Fewer samples
    /// (at a recording's end) give fewer columns.
    pub fn add(&mut self, start: u64, samples: &[f32]) {
        let next = self.first + self.columns.len() as u64;
        if start != next * self.hop as u64 {
            return;
        }
        let window = hann_window(self.fft);
        let plan = plan_fft_forward(self.fft);
        let mut buf = plan.make_input_vec();
        let mut out = plan.make_output_vec();
        let mut scratch = plan.make_scratch_vec();
        let scale = full_scale(&window);
        let mut db = vec![0.0f32; out.len()];
        let mut at = 0;
        while at + self.fft <= samples.len() {
            for ((b, s), w) in buf.iter_mut().zip(&samples[at..]).zip(&window) {
                *b = s * w;
            }
            if plan
                .process_with_scratch(&mut buf, &mut out, &mut scratch)
                .is_err()
            {
                return;
            }
            for (d, c) in db.iter_mut().zip(&out) {
                *d = level_db(c, scale);
            }
            // The end bins stay as they are: `find` does not read them.
            let mut smooth = db.clone();
            for (m, w) in smooth[1..].iter_mut().zip(db.windows(3)) {
                *m = (w[0] + w[1] + w[2]) * (1.0 / 3.0);
            }
            self.columns.push_back(smooth);
            at += self.hop;
        }
    }

    /// A column's middle, in seconds.
    fn time(&self, i: usize) -> f64 {
        ((self.first + i as u64) * self.hop as u64) as f64 / f64::from(self.rate)
            + self.fft as f64 / 2.0 / f64::from(self.rate)
    }

    /// The pulses in the stretch with their peak in `band` (Hz), in time
    /// order.
    pub fn find(&self, band: (f32, f32)) -> Vec<Pulse> {
        let bin_hz = self.rate as f32 / self.fft as f32;
        let last = self.fft / 2;
        // The lowest bins hold any DC offset.
        let lo = ((band.0 / bin_hz).ceil() as usize).max(2);
        let hi = ((band.1 / bin_hz).floor() as usize).min(last.saturating_sub(1));
        if lo > hi || self.columns.len() < 8 {
            return Vec::new();
        }
        let floor = self.floor(lo, hi);
        // Each column's highest excess in the band, and its bin (only
        // looked up where the excess could be part of a pulse).
        let tops: Vec<(f32, usize)> = self
            .columns
            .iter()
            .map(|col| {
                let col = &col[lo..=hi];
                let top = col
                    .iter()
                    .zip(&floor)
                    .fold(f32::MIN, |m, (v, f)| if v - f > m { v - f } else { m });
                let bin = if top < KEEP_DB {
                    0
                } else {
                    col.iter()
                        .zip(&floor)
                        .position(|(v, f)| v - f == top)
                        .unwrap_or(0)
                };
                (top, lo + bin)
            })
            .collect();

        let runs = self.runs(&tops, bin_hz);
        let mut pulses: Vec<Pulse> = Vec::new();
        for (a, b) in runs {
            let peak_at = (a..=b)
                .max_by(|&i, &j| tops[i].0.total_cmp(&tops[j].0))
                .unwrap_or(a);
            let (peak_db, peak_bin) = tops[peak_at];
            let keep = (peak_db - RANGE_DB).max(KEEP_DB);
            let start = (a..=peak_at).find(|&i| tops[i].0 >= keep).unwrap_or(a);
            let end = (peak_at..=b)
                .rev()
                .find(|&i| tops[i].0 >= keep)
                .unwrap_or(b);
            // The highest excess of each bin over the pulse.
            let mut most = vec![f32::MIN; hi - lo + 1];
            for col in self.columns.range(start..=end) {
                for ((m, v), f) in most.iter_mut().zip(&col[lo..=hi]).zip(&floor) {
                    *m = m.max(v - f);
                }
            }
            let reach = |bins: &mut dyn Iterator<Item = usize>| {
                let mut edge = peak_bin;
                let mut quiet = 0;
                for k in bins {
                    if most[k - lo] >= keep {
                        edge = k;
                        quiet = 0;
                    } else {
                        quiet += 1;
                        if quiet > RANGE_GAP_BINS {
                            break;
                        }
                    }
                }
                edge
            };
            let lo_bin = reach(&mut (lo..peak_bin).rev());
            let hi_bin = reach(&mut (peak_bin + 1..=hi));
            let pulse = Pulse {
                start_s: self.time(start),
                end_s: self.time(end),
                lo_hz: lo_bin as f32 * bin_hz,
                hi_hz: hi_bin as f32 * bin_hz,
                peak_hz: peak_bin as f32 * bin_hz,
                peak_db,
                unfinished: b + 1 == self.columns.len(),
            };
            let echo = pulses.last().is_some_and(|p| {
                pulse.start_s - p.end_s < ECHO_S && pulse.peak_db < p.peak_db - ECHO_DB
            });
            if !echo {
                pulses.push(pulse);
            }
        }
        pulses
    }

    /// The noise floor of bins `lo..=hi`.
    fn floor(&self, lo: usize, hi: usize) -> Vec<f32> {
        // Columns of digital silence say nothing about the noise.
        let sounding: Vec<&Vec<f32>> = self
            .columns
            .iter()
            .filter(|c| c[lo..=hi].iter().any(|&v| v > LOWEST_DB))
            .collect();
        let step = sounding.len().div_ceil(FLOOR_COLUMNS).max(1);
        let mut levels: Vec<f32> = Vec::with_capacity(FLOOR_COLUMNS);
        (lo..=hi)
            .map(|k| {
                levels.clear();
                levels.extend(sounding.iter().step_by(step).map(|c| c[k]));
                if levels.is_empty() {
                    return LOWEST_DB;
                }
                let at = (levels.len() as f64 * FLOOR_PERCENTILE) as usize;
                let (_, v, _) = levels.select_nth_unstable_by(at, f32::total_cmp);
                *v + FLOOR_MARGIN_DB
            })
            .collect()
    }

    /// Runs of loud columns, first and last, with short gaps joined.
    fn runs(&self, tops: &[(f32, usize)], bin_hz: f32) -> Vec<(usize, usize)> {
        // (first, last, whether a column passed START_DB, loudest, its Hz)
        let mut found: Vec<(usize, usize, f32, f32)> = Vec::new();
        let mut open: Option<(usize, usize, f32, f32)> = None;
        for (i, &(e, k)) in tops.iter().enumerate() {
            if e < KEEP_DB {
                found.extend(open.take());
                continue;
            }
            let hz = k as f32 * bin_hz;
            open = Some(match open {
                Some((a, _, m, h)) if m >= e => (a, i, m, h),
                Some((a, ..)) => (a, i, e, hz),
                None => (i, i, e, hz),
            });
        }
        found.extend(open);
        let hop_s = self.hop as f64 / f64::from(self.rate);
        let mut joined: Vec<(usize, usize, f32, f32)> = Vec::new();
        for r in found.into_iter().filter(|r| r.2 >= START_DB) {
            match joined.last_mut() {
                Some(p) if (r.0 - p.1 - 1) as f64 * hop_s < gap_s(p.3.max(r.3)) => {
                    p.1 = r.1;
                    if r.2 > p.2 {
                        (p.2, p.3) = (r.2, r.3);
                    }
                }
                _ => joined.push(r),
            }
        }
        // One loud column alone is a noise peak: a click fills every column
        // whose window it is in.
        joined
            .into_iter()
            .filter(|r| r.1 > r.0)
            .map(|r| (r.0, r.1))
            .collect()
    }
}

/// Power of a full-scale sine under `window`.
fn full_scale(window: &[f32]) -> f32 {
    let sum: f32 = window.iter().sum();
    (sum / 2.0).powi(2).max(f32::MIN_POSITIVE)
}

fn level_db(c: &Complex<f32>, scale: f32) -> f32 {
    (10.0 * (c.norm_sqr() / scale).max(1e-20).log10()).max(LOWEST_DB)
}

/// The FFT window that shows a pulse of this length and bandwidth sharpest,
/// in seconds. A sweep of `r` Hz per second is narrowest under a window about
/// `1 / sqrt(r)` long; a Hann window that wide at half height is about
/// twice as long. At most an eighth of the pulse, so a constant-frequency
/// call keeps its start and end.
pub fn matched_window_s(length_s: f64, bandwidth_hz: f64) -> f64 {
    let length = length_s.max(0.001);
    let slope = bandwidth_hz.max(500.0) / length;
    (2.2 / slope.sqrt()).clamp(0.000_4, (length / 8.0).clamp(0.000_5, 0.02))
}

/// A spectrogram picture of a short stretch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    pub cols: usize,
    pub rows: usize,
    /// dB (full-scale sine = 0), a row at a time from the highest frequency.
    pub db: Vec<f32>,
}

/// What a picture covers: `start_s` from the first of the samples given, and
/// the frequencies at its bottom and top edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub start_s: f64,
    pub span_s: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
}

/// Draw `frame` in `cols` by `rows` pixels, with a Hann window `window_s`
/// long. Samples before the first and after the last are read as zeros.
pub fn picture(
    samples: &[f32],
    rate: u32,
    frame: Frame,
    (cols, rows): (usize, usize),
    window_s: f64,
) -> Picture {
    let rate_f = f64::from(rate);
    let win = ((window_s * rate_f).round() as usize).max(16);
    let range_hz = (frame.hi_hz - frame.lo_hz).max(1.0);
    // Zero-padded to twice the window, and more when that leaves few bins to
    // the rows. Rows between two bins are interpolated.
    let per_row = (rate_f * rows as f64 / range_hz).ceil() as usize;
    let fft = (2 * win).max((per_row / 2).min(4096)).next_power_of_two();
    let window = hann_window(win);
    let scale = full_scale(&window);
    let plan = plan_fft_forward(fft);
    let mut buf = plan.make_input_vec();
    let mut out = plan.make_output_vec();
    let mut scratch = plan.make_scratch_vec();
    let mut db = vec![LOWEST_DB; cols * rows];
    let bins_per_hz = fft as f64 / rate_f;
    let last = fft / 2;
    for x in 0..cols {
        let t = frame.start_s + (x as f64 + 0.5) / cols as f64 * frame.span_s;
        let from = (t * rate_f).round() as i64 - win as i64 / 2;
        buf.fill(0.0);
        for (i, (b, w)) in buf.iter_mut().zip(&window).enumerate() {
            let at = from + i as i64;
            if at >= 0 {
                *b = samples.get(at as usize).copied().unwrap_or(0.0) * w;
            }
        }
        if plan
            .process_with_scratch(&mut buf, &mut out, &mut scratch)
            .is_err()
        {
            break;
        }
        for y in 0..rows {
            // The row's frequencies, in bins.
            let edge = |y: usize| (frame.hi_hz - y as f64 / rows as f64 * range_hz) * bins_per_hz;
            let (top, bottom) = (edge(y), edge(y + 1));
            if bottom > last as f64 {
                continue;
            }
            let (a, b) = (bottom.ceil().max(0.0) as usize, top.floor() as usize);
            let power = if a <= b {
                (a..=b.min(last))
                    .map(|k| out[k].norm_sqr())
                    .fold(0.0, f32::max)
            } else {
                // Between two bins.
                let mid = ((top + bottom) / 2.0).max(0.0);
                let k = (mid.floor() as usize).min(last);
                let f = (mid - k as f64) as f32;
                out[k].norm_sqr() * (1.0 - f) + out[(k + 1).min(last)].norm_sqr() * f
            };
            db[y * cols + x] = (10.0 * (power / scale).max(1e-20).log10()).max(LOWEST_DB);
        }
    }
    Picture { cols, rows, db }
}

/// What can be read off a picture of a pulse: where it is within
/// [`RANGE_DB`] of its loudest point. Times from the same start as
/// [`Frame::start_s`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub start_s: f64,
    pub end_s: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
    pub peak_hz: f64,
    pub peak_db: f32,
    /// The picture's 20th percentile: its background, when the pulse fills
    /// less than most of it.
    pub quiet_db: f32,
}

/// Measure the pulse in `pic`, looking only at `pulse` (times from the same
/// start as [`Frame::start_s`]) and a little round it, so a neighbour in the
/// picture is not measured with it.
pub fn measure(pic: &Picture, frame: Frame, pulse: (f64, f64), hz: (f64, f64)) -> Measured {
    let (cols, rows) = (pic.cols, pic.rows);
    let range_hz = frame.hi_hz - frame.lo_hz;
    let col = |t: f64| ((t - frame.start_s) / frame.span_s * cols as f64).clamp(0.0, cols as f64);
    let row = |f: f64| ((frame.hi_hz - f) / range_hz * rows as f64).clamp(0.0, rows as f64);
    let (x0, x1) = (col(pulse.0) as usize, col(pulse.1).ceil() as usize);
    let (y0, y1) = (row(hz.1) as usize, row(hz.0).ceil() as usize);
    let mut peak = (f32::MIN, 0);
    for y in y0..y1 {
        for x in x0..x1 {
            if pic.db[y * cols + x] > peak.0 {
                peak = (pic.db[y * cols + x], y);
            }
        }
    }
    let keep = peak.0 - RANGE_DB;
    let (mut left, mut right, mut top, mut bottom) = (x1, x0, y1, y0);
    for y in y0..y1 {
        for x in x0..x1 {
            if pic.db[y * cols + x] >= keep {
                left = left.min(x);
                right = right.max(x + 1);
                top = top.min(y);
                bottom = bottom.max(y + 1);
            }
        }
    }
    let mut all = pic.db.clone();
    let at = all.len() / 5;
    let quiet_db = if all.is_empty() {
        LOWEST_DB
    } else {
        *all.select_nth_unstable_by(at, f32::total_cmp).1
    };
    let time = |x: usize| frame.start_s + x as f64 / cols as f64 * frame.span_s;
    let freq = |y: f64| frame.hi_hz - y / rows as f64 * range_hz;
    Measured {
        start_s: time(left.min(right)),
        end_s: time(right),
        lo_hz: freq(bottom as f64),
        hi_hz: freq(top.min(bottom) as f64),
        peak_hz: freq(peak.1 as f64 + 0.5),
        peak_db: peak.0,
        quiet_db,
    }
}

/// Part of a curve's points that have to be on the pulse to make up for moving
/// the curve as far from the middle as it can go.
const OFF_CENTRE_COST: f64 = 0.2;

/// When a curve starts that lies along the pulse as well as it can: the start
/// at which the picture is brightest under the curve, within the pulse `m`.
/// `curve` is a drawn call as seconds from its start and Hz. A start that
/// moves the curve's middle away from the pulse's must gain by it
/// ([`OFF_CENTRE_COST`]), so a call at other frequencies, or one that only
/// crosses the pulse with its short tail, stays in the middle.
/// Times from the same start as [`Frame::start_s`].
pub fn start_along(pic: &Picture, frame: Frame, m: &Measured, curve: &[(f64, f64)]) -> f64 {
    let length = curve.last().map_or(0.0, |c| c.0);
    let centred = (m.start_s + m.end_s - length) / 2.0;
    if pic.cols == 0 || pic.rows == 0 || curve.is_empty() {
        return centred;
    }
    let col_s = frame.span_s / pic.cols as f64;
    let row_hz = (frame.hi_hz - frame.lo_hz) / pic.rows as f64;
    let floor = m.quiet_db.max(m.peak_db - RANGE_DB * 2.0);
    let depth = (m.peak_db - floor).max(1.0);
    let light = |t: f64, hz: f64| {
        if t < m.start_s || t > m.end_s {
            return 0.0;
        }
        let (x, y) = ((t - frame.start_s) / col_s, (frame.hi_hz - hz) / row_hz);
        if x < 0.0 || y < 0.0 || x >= pic.cols as f64 || y >= pic.rows as f64 {
            return 0.0;
        }
        let db = pic.db[y as usize * pic.cols + x as usize];
        f64::from(((db - floor) / depth).clamp(0.0, 1.0))
    };
    let reach = (m.end_s - m.start_s + length) / 2.0;
    let steps = (reach / col_s).ceil() as i64;
    let mut best = (f64::MIN, centred);
    for k in -steps..=steps {
        let start = centred + k as f64 * col_s;
        let sum: f64 = curve.iter().map(|&(t, hz)| light(start + t, hz)).sum();
        let away = k.unsigned_abs() as f64 / steps.max(1) as f64;
        let off = OFF_CENTRE_COST * curve.len() as f64 * away;
        if sum - off > best.0 {
            best = (sum - off, start);
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::test_util::{add, faded_chirp, noise, sine};

    fn find(x: &[f32], rate: u32, band: (f32, f32)) -> Vec<Pulse> {
        let mut c = PulseColumns::new(rate);
        let (at, n) = c.move_to(0, x.len() as u64).expect("columns to add");
        c.add(at, &x[at as usize..at as usize + n]);
        c.find(band)
    }

    fn at(rate: u32, s: f64) -> usize {
        (s * f64::from(rate)) as usize
    }

    #[test]
    fn finds_each_sweep_with_its_times_and_range() {
        let rate = 384_000;
        let fs = rate as f32;
        let mut x = noise(0.002, at(rate, 0.6), 7);
        let call = faded_chirp(fs, 80_000.0, 40_000.0, 0.3, at(rate, 0.005));
        for s in [0.1, 0.2, 0.35] {
            add(&mut x, at(rate, s), &call);
        }
        let p = find(&x, rate, (1_000.0, 190_000.0));
        assert_eq!(p.len(), 3, "{p:?}");
        for (p, s) in p.iter().zip([0.1, 0.2, 0.35]) {
            assert!((p.start_s - s).abs() < 0.002, "{p:?}");
            assert!((p.end_s - s - 0.005).abs() < 0.002, "{p:?}");
            assert!(p.lo_hz > 35_000.0 && p.lo_hz < 50_000.0, "{p:?}");
            assert!(p.hi_hz > 70_000.0 && p.hi_hz < 85_000.0, "{p:?}");
            assert!(!p.unfinished);
        }
    }

    #[test]
    fn a_steady_tone_is_part_of_the_floor_and_the_band_is_kept_to() {
        let rate = 192_000;
        let fs = rate as f32;
        let mut x = noise(0.002, at(rate, 0.6), 3);
        let n = x.len();
        add(&mut x, 0, &sine(fs, 20_000.0, 0.1, n));
        add(
            &mut x,
            at(rate, 0.3),
            &faded_chirp(fs, 8_000.0, 5_000.0, 0.3, at(rate, 0.02)),
        );
        assert_eq!(find(&x, rate, (15_000.0, 90_000.0)), vec![]);
        assert_eq!(find(&x, rate, (500.0, 90_000.0)).len(), 1);
    }

    #[test]
    fn noise_and_silence_have_no_pulses() {
        for rate in [44_100, 384_000] {
            let band = (500.0, rate as f32 / 2.0);
            assert_eq!(find(&noise(0.1, at(rate, 1.2), 11), rate, band), vec![]);
            assert_eq!(find(&vec![0.0; at(rate, 1.2)], rate, band), vec![]);
        }
    }

    #[test]
    fn an_echo_is_dropped_and_a_buzz_is_not_joined() {
        let rate = 384_000;
        let fs = rate as f32;
        let mut x = noise(0.0005, at(rate, 0.6), 5);
        let call = |amp| faded_chirp(fs, 60_000.0, 30_000.0, amp, at(rate, 0.003));
        add(&mut x, at(rate, 0.1), &call(0.4));
        add(&mut x, at(rate, 0.115), &call(0.04));
        for i in 0..5 {
            add(&mut x, at(rate, 0.3 + 0.01 * i as f64), &call(0.3));
        }
        assert_eq!(find(&x, rate, (10_000.0, 190_000.0)).len(), 6);
    }

    #[test]
    fn moving_on_gives_the_same_columns_as_starting_there() {
        let rate = 96_000;
        let x = noise(0.1, at(rate, 1.0), 9);
        let mut a = PulseColumns::new(rate);
        for end in [0.4, 0.5, 0.55, 0.9] {
            let to = at(rate, end) as u64;
            if let Some((s, n)) = a.move_to(to - 30_000, to) {
                a.add(s, &x[s as usize..s as usize + n]);
            }
        }
        let mut b = PulseColumns::new(rate);
        let to = at(rate, 0.9) as u64;
        let (s, n) = b.move_to(to - 30_000, to).expect("columns to add");
        b.add(s, &x[s as usize..s as usize + n]);
        assert_eq!((a.first, &a.columns), (b.first, &b.columns));
        assert_eq!(a.move_to(to - 30_000, to), None);
    }

    #[test]
    fn a_sound_at_the_end_is_unfinished() {
        let rate = 384_000;
        let mut x = noise(0.002, at(rate, 0.4), 2);
        let call = faded_chirp(rate as f32, 50_000.0, 48_000.0, 0.3, at(rate, 0.04));
        let n = at(rate, 0.02);
        add(&mut x, at(rate, 0.38), &call[..n]);
        let p = find(&x, rate, (10_000.0, 190_000.0));
        assert!(p.last().expect("a pulse").unfinished, "{p:?}");
    }

    #[test]
    fn the_picture_is_measured_where_the_sweep_is() {
        let rate = 384_000;
        let mut x = noise(0.001, at(rate, 0.03), 4);
        let call = faded_chirp(rate as f32, 80_000.0, 40_000.0, 0.3, at(rate, 0.004));
        add(&mut x, at(rate, 0.01), &call);
        let frame = Frame {
            start_s: 0.005,
            span_s: 0.015,
            lo_hz: 20_000.0,
            hi_hz: 100_000.0,
        };
        let pic = picture(
            &x,
            rate,
            frame,
            (300, 160),
            matched_window_s(0.004, 40_000.0),
        );
        let m = measure(&pic, frame, (0.008, 0.016), (30_000.0, 90_000.0));
        assert!((m.start_s - 0.0107).abs() < 0.0007, "{m:?}");
        assert!((m.end_s - 0.0133).abs() < 0.0007, "{m:?}");
        assert!((m.peak_hz - 60_000.0).abs() < 4_000.0, "{m:?}");
        assert!(m.quiet_db < m.peak_db - 30.0, "{m:?}");
    }

    /// A sweep from 80 to 40 kHz in 4 ms that starts at 10 ms, its picture
    /// and what is measured in it.
    fn sweep_picture() -> (Picture, Frame, Measured) {
        let rate = 384_000;
        let mut x = noise(0.001, at(rate, 0.03), 4);
        let call = faded_chirp(rate as f32, 80_000.0, 40_000.0, 0.3, at(rate, 0.004));
        add(&mut x, at(rate, 0.01), &call);
        let frame = Frame {
            start_s: 0.005,
            span_s: 0.015,
            lo_hz: 20_000.0,
            hi_hz: 100_000.0,
        };
        let window_s = matched_window_s(0.004, 40_000.0);
        let pic = picture(&x, rate, frame, (300, 160), window_s);
        let m = measure(&pic, frame, (0.008, 0.016), (30_000.0, 90_000.0));
        (pic, frame, m)
    }

    fn line(from_hz: f64, to_hz: f64, length_s: f64) -> Vec<(f64, f64)> {
        (0..=32)
            .map(|i| f64::from(i) / 32.0)
            .map(|t| (t * length_s, from_hz + (to_hz - from_hz) * t))
            .collect()
    }

    #[test]
    fn a_curve_is_laid_along_the_pulse() {
        let (pic, frame, m) = sweep_picture();
        // The same sweep, then only its lower half, which starts 2 ms later.
        let same = start_along(&pic, frame, &m, &line(80_000.0, 40_000.0, 0.004));
        assert!((same - 0.010).abs() < 0.0003, "{same}");
        let half = start_along(&pic, frame, &m, &line(60_000.0, 40_000.0, 0.002));
        assert!((half - 0.012).abs() < 0.0003, "{half}");
        // A slower sweep crosses it where both have the same frequency.
        let slow = start_along(&pic, frame, &m, &line(65_000.0, 55_000.0, 0.008));
        assert!((slow + 0.004 - 0.012).abs() < 0.0007, "{slow}");
    }

    #[test]
    fn a_tail_that_crosses_the_pulse_does_not_move_the_curve() {
        // A horseshoe bat's flat call at 60 kHz, and a drawn one at 64 kHz
        // that ends with a drop to 54 kHz.
        let rate = 384_000;
        let mut x = noise(0.001, at(rate, 0.06), 4);
        let call = faded_chirp(rate as f32, 60_000.0, 60_000.0, 0.3, at(rate, 0.03));
        add(&mut x, at(rate, 0.015), &call);
        let frame = Frame {
            start_s: 0.0,
            span_s: 0.06,
            lo_hz: 45_000.0,
            hi_hz: 75_000.0,
        };
        let pic = picture(&x, rate, frame, (300, 120), 0.003);
        let m = measure(&pic, frame, (0.013, 0.047), (55_000.0, 65_000.0));
        let mut drawn = line(64_000.0, 64_000.0, 0.027);
        drawn.extend(
            line(64_000.0, 54_000.0, 0.003)
                .iter()
                .step_by(8)
                .map(|&(t, hz)| (0.027 + t, hz)),
        );
        let start = start_along(&pic, frame, &m, &drawn);
        assert!((start - 0.015).abs() < 0.002, "{start}");
    }

    #[test]
    fn a_curve_at_other_frequencies_is_centred() {
        let (pic, frame, m) = sweep_picture();
        let mid = (m.start_s + m.end_s) / 2.0;
        for hz in [25_000.0, 150_000.0] {
            let start = start_along(&pic, frame, &m, &line(hz, hz, 0.006));
            assert!((start + 0.003 - mid).abs() < 0.0002, "{hz}: {start}");
        }
        assert!((start_along(&pic, frame, &m, &[]) - mid).abs() < 1e-9);
    }

    #[test]
    fn each_pulse_of_a_recording_is_found_once() {
        use crate::measure::testing::run;
        let rate = 256_000u32;
        let len = rate as usize * 4;
        // Quiet noise with a sweep every 100 ms, some across the ends of
        // pieces (0.8, 1.6, 2.4 s).
        let mut x: Vec<f32> = (0..len as u32)
            .map(|i| ((i.wrapping_mul(2_654_435_761) >> 16) as f32 / 65_536.0 - 0.5) * 0.002)
            .collect();
        let starts: Vec<f64> = (0..39).map(|i| 0.047 + f64::from(i) * 0.1003).collect();
        for &s in &starts {
            let at = (s * f64::from(rate)) as usize;
            let n = rate as usize / 200;
            let mut phase = 0.0f64;
            for i in 0..n {
                let t = i as f64 / n as f64;
                phase += std::f64::consts::TAU * (80_000.0 - 40_000.0 * t) / f64::from(rate);
                x[at + i] += (phase.sin() * (std::f64::consts::PI * t).sin() * 0.3) as f32;
            }
        }
        let views = [x];
        let band = PulseBand {
            lo_hz: 15_000.0,
            hi_hz: 120_000.0,
        };
        let all = run::<Pulses>(&band, &(), &views, rate, (0, len as u64));
        assert_eq!(all.len(), starts.len(), "{all:?}");
        for (p, s) in all.iter().zip(&starts) {
            assert!((p.start_s - s).abs() < 0.003, "{p:?} at {s}");
        }
        // Asked for in a part, they are the same pulses.
        let part = run::<Pulses>(&band, &(), &views, rate, (400_000, 700_000));
        let expected: Vec<Pulse> = all
            .iter()
            .filter(|p| p.end_s > 400_000.0 / 256_000.0 && p.start_s < 700_000.0 / 256_000.0)
            .copied()
            .collect();
        assert_eq!(part, expected);
    }
}
