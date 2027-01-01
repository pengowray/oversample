//! What the Garden (`js/garden/`, a picture of a sound as plants in water) needs to
//! know about a sound: its levels 100 times a second, the level of each semitone, and
//! when things start in it, to a few milliseconds.
//!
//! Developed in Python, in `research/salience/maps.py` (`spectrum`), `events.py` and
//! `notes.py`. What depends on more than the few seconds around a moment, such as how
//! loud the recording is as a whole, is left to `js/garden/listen.js`.
//!
//! A start is found in the levels, in each of 4 bands of frequency, and then timed in the
//! wave: a level's window is 32 ms long, which is too coarse for a picture that has to
//! move with the sound.

use crate::audio::source::ChannelView;
use crate::dsp::stereo_image::sides;
use crate::measure::worker::Wire;
use crate::measure::{Cut, Edges, Measure, Pace, PieceSound, Pieces, Span};
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

mod live;
pub use live::{Fresh, LiveBeds};

/// The sound is brought to this rate first.
pub const RATE: usize = 32_000;
/// Columns a second.
pub const PER_SECOND: usize = 100;
const HOP: usize = RATE / PER_SECOND;
/// Rows of the levels, by octaves from [`LOW_HZ`] to [`HIGH_HZ`].
pub const ROWS: usize = 96;
const LOW_HZ: f64 = 100.0;
const HIGH_HZ: f64 = 15_000.0;
const FFT: usize = 1024;
/// Semitones, and the MIDI number of the lowest one (33 Hz). The highest is under 15 kHz.
pub const KEYS: usize = 107;
pub const LOW_KEY: usize = 24;
/// The bands that starts are looked for in, Hz.
const BANDS: [(f64, f64); 4] = [
    (100.0, 500.0),
    (500.0, 2000.0),
    (2000.0, 6000.0),
    (6000.0, 15_000.0),
];
/// Seconds in a piece, and read before and after it.
pub const PIECE_S: usize = 2;
const LEAD_S: usize = 2;
const TRAIL_S: usize = 1;
/// Two starts in one band are at least this far apart, seconds.
const GAP_S: f64 = 0.05;

/// The levels of a piece are kept as bytes, in steps of half a dB.
const LEVEL_FROM_DB: f32 = -100.0;
const KEY_FROM_DB: f32 = -120.0;

/// [`Bed::side`] of sound in the middle, and how many steps it is from there to either side.
const MIDDLE: f32 = 128.0;
const SIDE_STEPS: f32 = 127.0;

fn byte(db: f32, from: f32) -> u8 {
    ((db - from) * 2.0).round().clamp(0.0, 255.0) as u8
}

/// The middle of row `r`, Hz.
fn row_hz(r: usize) -> f64 {
    LOW_HZ * (HIGH_HZ / LOW_HZ).powf((r as f64 + 0.5) / ROWS as f64)
}

/// Something starts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    /// Seconds from the sound's first sample.
    pub at_s: f64,
    /// How far and how widely the level goes up. 1 is a clear start, and it has no
    /// upper limit.
    pub strength: f32,
    /// Its middle frequency, as a place on the axis of the levels, 0 to 1.
    pub place: f32,
    /// 0 for noise, 1 for a tone.
    pub tonal: f32,
    /// Which of the 4 bands, low first.
    pub band: u8,
}

/// The sound of a piece, measured.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bed {
    /// Its columns, 100 a second.
    pub cols: usize,
    /// `[ROWS][cols]`, low row first, in half dB over -100 dB.
    pub level: Vec<u8>,
    /// `[KEYS][cols]`, in half dB over -120 dB.
    pub keys: Vec<u8>,
    /// `[ROWS][cols]`, where between left and right each level is heard: 1 is only in the
    /// left channel, 128 as loud in both, 255 only in the right. Empty for a mono sound.
    pub side: Vec<u8>,
    pub starts: Vec<Start>,
    /// The samples at [`RATE`].
    pub wave: Vec<i16>,
}

/// The measure. Its pieces are of [`PIECE_S`] seconds.
pub struct Beds;

impl Measure for Beds {
    const NAME: &'static str = "garden";
    const WIRE: Option<Wire<Self>> = Some(Wire::long());
    type Settings = ();
    type Join = ();
    type Piece = Bed;
    type Out = Vec<(Span, Arc<Bed>)>;

    /// What is measured, then its left and right side when it is heard in stereo.
    fn views(_: &(), view: ChannelView, channels: u32) -> Vec<ChannelView> {
        let in_stereo = matches!(
            view,
            ChannelView::Stereo | ChannelView::StereoMix | ChannelView::Pair(..)
        );
        let mut all = vec![view];
        if in_stereo && channels > 1 {
            all.extend(sides(view, channels));
        }
        all
    }

    fn cut(_: &(), rate: u32, _total: u64) -> Cut {
        let secs = |s: usize| s as u64 * u64::from(rate.max(1));
        Cut {
            len: secs(PIECE_S),
            lead: secs(LEAD_S),
            trail: secs(TRAIL_S),
            edges: Edges::Whole,
        }
    }

    async fn piece(_: &(), sound: &PieceSound<'_>, pace: &impl Pace) -> Option<Bed> {
        let (span, rate) = (sound.span, sound.rate as usize);
        // Whole seconds, with silence where the sound has not begun or has ended.
        let whole = |samples: &[f32]| {
            let mut all = vec![0.0; (LEAD_S + PIECE_S + TRAIL_S) * rate];
            let skip = LEAD_S * rate - (span.start - span.from) as usize;
            let n = samples.len().min(all.len() - skip);
            all[skip..skip + n].copy_from_slice(&samples[..n]);
            to_rate(all, LEAD_S + PIECE_S + TRAIL_S)
        };
        let x = whole(&sound.views[0]);
        pace.rest().await?;

        let mut ffts = Ffts::default();
        let level = levels(&x, &mut ffts, pace).await?;
        let from = LEAD_S * PER_SECOND;
        let secs = span.len() as f64 / f64::from(sound.rate);
        let cols = ((secs * PER_SECOND as f64).ceil() as usize).min(PIECE_S * PER_SECOND);
        let keys = semitones(&x, from, cols, &mut ffts, pace).await?;
        let side = match sound.views {
            // A mono sound can be stored in two channels.
            [_, left, right] if left != right => {
                let left = whole(left);
                pace.rest().await?;
                let right = whole(right);
                pace.rest().await?;
                places(&left, &right, from, cols, &mut ffts, pace).await?
            }
            _ => Vec::new(),
        };
        let mut starts = Vec::new();
        let rise = rise(&level);
        let begins = span.start as f64 / f64::from(sound.rate);
        for band in 0..BANDS.len() {
            pace.rest().await?;
            for mut s in starts_in(&x, &level, &rise, band) {
                s.at_s -= LEAD_S as f64;
                if (0.0..secs).contains(&s.at_s) {
                    s.at_s += begins;
                    starts.push(s);
                }
            }
        }
        starts.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
        let own = &x[from * HOP..(from + cols) * HOP];
        Some(Bed {
            cols,
            level: level
                .iter()
                .flat_map(|row| row[from..from + cols].iter())
                .map(|&db| byte(db, LEVEL_FROM_DB))
                .collect(),
            keys,
            side,
            starts,
            wave: own.iter().map(|v| (v * 32_767.0) as i16).collect(),
        })
    }

    fn bytes(p: &Bed) -> usize {
        p.level.len()
            + p.keys.len()
            + p.side.len()
            + 2 * p.wave.len()
            + size_of::<Start>() * p.starts.len()
    }

    fn join(_: &(), _: &(), pieces: &Pieces<'_, Bed>) -> Self::Out {
        pieces.pieces.to_vec()
    }
}

/// `x`, which is `secs` whole seconds, at [`RATE`].
fn to_rate(mut x: Vec<f32>, secs: usize) -> Vec<f32> {
    let (from, to) = (x.len(), secs * RATE);
    if from == to {
        return x;
    }
    let mut plan = RealFftPlanner::<f32>::new();
    let (forth, back) = (plan.plan_fft_forward(from), plan.plan_fft_inverse(to));
    let mut there = forth.make_output_vec();
    let mut here = back.make_input_vec();
    let mut out = back.make_output_vec();
    if forth.process(&mut x, &mut there).is_err() {
        return out;
    }
    let same = there.len().min(here.len());
    here[..same].copy_from_slice(&there[..same]);
    // These two have no imaginary part in a real sound.
    here[0].im = 0.0;
    if let Some(last) = here.last_mut() {
        last.im = 0.0;
    }
    let _ = back.process(&mut here, &mut out);
    out.iter_mut().for_each(|v| *v /= from as f32);
    out
}

/// FFTs with a Hann window, by length and by how many samples after its middle the
/// window has.
#[derive(Default)]
struct Ffts(BTreeMap<(usize, usize), OneFft>);

struct OneFft {
    plan: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    out: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl Ffts {
    /// The spectrum of the `n` samples around sample `middle`.
    fn run(&mut self, x: &[f32], middle: usize, n: usize) -> &[Complex<f32>] {
        self.run_to(x, middle, n, n / 2)
    }

    /// The same with only `after` samples after the middle. The window is as high at the
    /// middle, and comes down faster there. A steady tone has the same level with any
    /// `after`.
    fn run_to(&mut self, x: &[f32], middle: usize, n: usize, after: usize) -> &[Complex<f32>] {
        let f = self.0.entry((n, after)).or_insert_with(|| {
            let plan = RealFftPlanner::<f32>::new().plan_fft_forward(n);
            OneFft {
                window: window(n, after),
                input: plan.make_input_vec(),
                out: plan.make_output_vec(),
                scratch: plan.make_scratch_vec(),
                plan,
            }
        });
        for (i, (v, w)) in f.input.iter_mut().zip(&f.window).enumerate() {
            let at = (middle + i).checked_sub(n / 2);
            *v = at.and_then(|at| x.get(at)).map_or(0.0, |s| s * w);
        }
        let _ = f
            .plan
            .process_with_scratch(&mut f.input, &mut f.out, &mut f.scratch);
        &f.out
    }
}

/// See [`Ffts::run_to`].
fn window(n: usize, after: usize) -> Vec<f32> {
    let hann = |i: f64, n: f64| 0.5 - 0.5 * (std::f64::consts::TAU * i / n).cos();
    if after >= n / 2 {
        return (0..n)
            .map(|i| hann(i as f64, (n - 1) as f64) as f32)
            .collect();
    }
    let half = n / 2;
    let all: Vec<f64> = (0..n)
        .map(|i| match i.checked_sub(half) {
            None => hann(i as f64, n as f64),
            Some(i) if i < after => hann((after + i) as f64, 2.0 * after as f64),
            Some(_) => 0.0,
        })
        .collect();
    let sum: f64 = all.iter().sum();
    all.iter().map(|w| (w * half as f64 / sum) as f32).collect()
}

/// The rows of the levels: which bins of the FFT each has, and how much of them.
struct Rows {
    of: Vec<(usize, Vec<f32>)>,
    /// The sum of the window's squares.
    window: f32,
}

impl Rows {
    fn new() -> Self {
        let bin = RATE as f64 / FFT as f64;
        // Each row is a triangle at least as wide as two bins.
        let step = (HIGH_HZ / LOW_HZ).powf(1.0 / ROWS as f64) - 1.0;
        let of = (0..ROWS)
            .map(|r| {
                let (hz, half) = (row_hz(r), (row_hz(r) * step).max(bin));
                let first = ((hz - half) / bin).ceil().max(0.0) as usize;
                let mut w: Vec<f32> = (first..=FFT / 2)
                    .map(|b| 1.0 - (b as f64 * bin - hz).abs() / half)
                    .take_while(|&w| w > -1e-9)
                    .map(|w| w as f32)
                    .collect();
                let sum: f32 = w.iter().sum();
                w.iter_mut().for_each(|w| *w /= sum);
                (first, w)
            })
            .collect();
        Self {
            of,
            window: window(FFT, FFT / 2).iter().map(|w| w * w).sum(),
        }
    }

    /// The power of each row around sample `middle`.
    fn power(&self, x: &[f32], middle: usize, ffts: &mut Ffts) -> [f32; ROWS] {
        let bins = ffts.run(x, middle, FFT);
        let mut out = [0.0; ROWS];
        for (v, (first, w)) in out.iter_mut().zip(&self.of) {
            let sum: f32 = w
                .iter()
                .zip(&bins[*first..])
                .map(|(w, b)| w * b.norm_sqr())
                .sum();
            *v = sum / self.window;
        }
        out
    }
}

/// The levels of a column in dB, from the powers of the column before it, its own and the
/// next one's. Noise has less speckle when the power is averaged over 30 ms and 3 rows.
fn smooth(near: [&[f32; ROWS]; 3]) -> [f32; ROWS] {
    around(near).map(|power| 10.0 * (power + 1e-9).log10())
}

/// The mean power over 3 columns and 3 rows.
fn around(near: [&[f32; ROWS]; 3]) -> [f32; ROWS] {
    std::array::from_fn(|r| {
        let rows = [r.saturating_sub(1), r, (r + 1).min(ROWS - 1)];
        near.iter().flat_map(|c| rows.map(|r| c[r])).sum::<f32>() / 9.0
    })
}

/// Where each row is heard ([`Bed::side`]), from the powers of the left and the right channel
/// in the column before, its own and the next one. For one sound that was mixed to a place,
/// this is the difference of its two amplitudes over their sum.
fn place(left: [&[f32; ROWS]; 3], right: [&[f32; ROWS]; 3]) -> [u8; ROWS] {
    let (left, right) = (around(left), around(right));
    std::array::from_fn(|r| {
        let (l, r) = (left[r].sqrt(), right[r].sqrt());
        // Silence is in the middle.
        let side = (r - l) / (r + l + 1e-7);
        (MIDDLE + SIDE_STEPS * side).round() as u8
    })
}

/// Where each row is heard in columns `from..from + cols`, `[ROWS][cols]`.
async fn places(
    left: &[f32],
    right: &[f32],
    from: usize,
    cols: usize,
    ffts: &mut Ffts,
    pace: &impl Pace,
) -> Option<Vec<u8>> {
    let rows = Rows::new();
    let mut powers = Vec::with_capacity(cols + 2);
    for c in 0..cols + 2 {
        if c % 8 == 0 {
            pace.rest().await?;
        }
        let middle = (from + c - 1) * HOP;
        powers.push([left, right].map(|x| rows.power(x, middle, ffts)));
    }
    let mut out = vec![0; ROWS * cols];
    for c in 0..cols {
        let near = |side: usize| [0, 1, 2].map(|i| &powers[c + i][side]);
        for (r, v) in place(near(0), near(1)).into_iter().enumerate() {
            out[r * cols + c] = v;
        }
    }
    Some(out)
}

/// The level of each row in dB, `[ROWS][columns]`.
async fn levels(x: &[f32], ffts: &mut Ffts, pace: &impl Pace) -> Option<Vec<Vec<f32>>> {
    let cols = x.len() / HOP;
    let rows = Rows::new();
    let mut raw = Vec::with_capacity(cols);
    for c in 0..cols {
        if c % 16 == 0 {
            pace.rest().await?;
        }
        raw.push(rows.power(x, c * HOP, ffts));
    }
    let mut out = vec![Vec::with_capacity(cols); ROWS];
    for c in 0..cols {
        let near = [c.saturating_sub(1), c, (c + 1).min(cols - 1)];
        for (row, db) in out.iter_mut().zip(smooth(near.map(|c| &raw[c]))) {
            row.push(db);
        }
    }
    Some(out)
}

/// The semitones, by the lengths of window that are used for them.
///
/// Two windows are used for each octave, a long one that tells semitones apart and a short
/// one that has the right time, and the lower of the two levels is kept.
struct Keys(BTreeMap<usize, Vec<(usize, std::ops::Range<usize>)>>);

impl Keys {
    fn new() -> Self {
        let hz: Vec<f64> = (0..KEYS)
            .map(|k| 440.0 * 2f64.powf(((LOW_KEY + k) as f64 - 69.0) / 12.0))
            .collect();
        // The keys that use each length, and their bins: the loudest one counts.
        let mut uses: BTreeMap<usize, Vec<(usize, std::ops::Range<usize>)>> = BTreeMap::new();
        for (k, &f) in hz.iter().enumerate() {
            let lowest = hz[k / 12 * 12];
            let long = ((34.0 * RATE as f64 / lowest).log2().ceil().exp2() as usize).min(8192);
            for n in [long.max(1024), (long / 4).clamp(512, 2048)] {
                let bin = RATE as f64 / n as f64;
                let half = 2f64.powf(1.0 / 24.0);
                let (a, b) = (
                    (f / half / bin).ceil() as usize,
                    (f * half / bin).ceil() as usize,
                );
                let near = (f / bin).round() as usize;
                let bins = if b > a { a..b } else { near..near + 1 };
                uses.entry(n).or_default().push((k, bins));
            }
        }
        Self(uses)
    }

    /// The level of each around sample `middle`, as bytes, from at most `after` samples
    /// after it.
    fn levels(&self, x: &[f32], middle: usize, after: usize, ffts: &mut Ffts) -> [u8; KEYS] {
        let mut db = [f32::MAX; KEYS];
        for (&n, keys) in &self.0 {
            let spectrum = ffts.run_to(x, middle, n, after.min(n / 2));
            for (k, bins) in keys {
                let top = spectrum[bins.start..bins.end.min(spectrum.len())]
                    .iter()
                    .map(|b| b.norm_sqr())
                    .fold(0.0, f32::max);
                let level = 20.0 * (top.sqrt() / n as f32 * 4.0 + 1e-7).log10();
                db[*k] = db[*k].min(level);
            }
        }
        db.map(|v| byte(v, KEY_FROM_DB))
    }
}

/// The level of each semitone in columns `from..from + cols`, as bytes, `[KEYS][cols]`.
async fn semitones(
    x: &[f32],
    from: usize,
    cols: usize,
    ffts: &mut Ffts,
    pace: &impl Pace,
) -> Option<Vec<u8>> {
    let keys = Keys::new();
    let mut out = vec![0u8; KEYS * cols];
    for c in 0..cols {
        if c % 4 == 0 {
            pace.rest().await?;
        }
        let all = keys.levels(x, (from + c) * HOP, usize::MAX, ffts);
        for (k, v) in all.into_iter().enumerate() {
            out[k * cols + c] = v;
        }
    }
    Some(out)
}

/// The value that a share `q` of `values` is under. Sorts them.
fn quantile(values: &mut [f32], q: f64) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_unstable_by(f32::total_cmp);
    let at = q * (values.len() - 1) as f64;
    let (i, f) = (at as usize, at.fract() as f32);
    let next = values[(i + 1).min(values.len() - 1)];
    values[i] + (next - values[i]) * f
}

/// [`rise`] of row `r` in column `c`, 5 or later. `(low, mid)`: its background, which it is
/// under for a tenth and a third of the time.
fn rise_at(level: &[Vec<f32>], r: usize, c: usize, (low, mid): (f32, f32)) -> f32 {
    let over = level[r][c] - mid - (2.2 * (mid - low)).clamp(3.0, 9.0);
    if over <= 0.0 {
        return 0.0;
    }
    let before = (r.saturating_sub(1)..=(r + 1).min(ROWS - 1))
        .flat_map(|r| level[r][c - 4..=c - 2].iter())
        .fold(f32::MIN, |a, &b| a.max(b));
    (level[r][c] - before).clamp(0.0, 20.0) * (over / 6.0).min(1.0)
}

/// How much each cell is over its highest level 20 to 40 ms before, in dB, where it is
/// also clearly over its background. The rows around it count too, so that a glide is not
/// a start.
fn rise(level: &[Vec<f32>]) -> Vec<Vec<f32>> {
    const STEP: usize = 25;
    const AROUND: usize = 150;
    let cols = level[0].len();
    (0..ROWS)
        .map(|r| {
            // The background is what the row is under for a third of the 3 s around, and
            // how far noise goes over it is measured in the same place.
            let marks: Vec<(f32, f32)> = (0..cols)
                .step_by(STEP)
                .map(|at| {
                    let near = at.saturating_sub(AROUND)..(at + AROUND).min(cols);
                    let mut near = level[r][near].to_vec();
                    (quantile(&mut near, 0.1), quantile(&mut near, 0.35))
                })
                .collect();
            (0..cols)
                .map(|c| {
                    if c < 5 {
                        return 0.0;
                    }
                    let (i, f) = (c / STEP, (c % STEP) as f32 / STEP as f32);
                    let (a, b) = (marks[i], marks[(i + 1).min(marks.len() - 1)]);
                    rise_at(level, r, c, (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f))
                })
                .collect()
        })
        .collect()
}

/// One of the [`BANDS`].
struct Band {
    number: usize,
    rows: Vec<usize>,
    /// How much each row counts. A low row is narrower than a bin of the FFT, so several
    /// rows say the same thing.
    wide: Vec<f32>,
}

impl Band {
    fn new(number: usize) -> Self {
        let (lo, hi) = BANDS[number];
        let rows: Vec<usize> = (0..ROWS)
            .filter(|&r| (lo..hi).contains(&row_hz(r)))
            .collect();
        let wide = |&r: &usize| {
            let step =
                (row_hz(r + 1) - row_hz(r.saturating_sub(1))) / if r > 0 { 2.0 } else { 1.0 };
            (step / (RATE as f64 / FFT as f64)).clamp(0.12, 1.0) as f32
        };
        Self {
            number,
            wide: rows.iter().map(wide).collect(),
            rows,
        }
    }

    /// How much starts in column `c`. 1 is as much as 3 rows that rise by 10 dB, for a full
    /// one 20 dB.
    fn much(&self, rise: &[Vec<f32>], c: usize) -> f32 {
        let mut v: Vec<f32> = (self.rows.iter().zip(&self.wide))
            .map(|(&r, w)| (rise[r][c] - 3.0).clamp(0.0, 20.0) * w)
            .collect();
        v.sort_unstable_by(|a, b| b.total_cmp(a));
        v.iter().take(12).sum::<f32>() / 30.0
    }

    /// Something starts in column `c`, 4 or later with 3 or more after it: `much` has a
    /// peak there, which is also one next to the columns `near`.
    fn has_start(much: &[f32], c: usize, near: std::ops::Range<usize>) -> bool {
        let here = much[c];
        if here < 0.3 || much[c - 3..c + 4].iter().any(|&v| v > here) {
            return false;
        }
        let mut near: Vec<f32> = near.step_by(2).map(|c| much[c]).collect();
        here >= 0.3 * quantile(&mut near, 0.9)
    }

    /// What starts in column `c`, its time from the start of `x`.
    fn start(
        &self,
        x: &[f32],
        level: &[Vec<f32>],
        rise: &[Vec<f32>],
        c: usize,
        strength: f32,
    ) -> Option<Start> {
        let top = (self.rows.iter()).max_by(|&&a, &&b| rise[a][c].total_cmp(&rise[b][c]))?;
        let at_s = when(x, (c + 2) as f64 / PER_SECOND as f64, row_hz(*top));
        let after = (c + 3).min(level[0].len() - 1);
        let mut power: Vec<f32> = vec![0.0; ROWS];
        for &r in &self.rows {
            power[r] = 10f32.powf(level[r][after] / 10.0);
        }
        power.sort_unstable_by(|a, b| b.total_cmp(a));
        let mean = power[..24].iter().sum::<f32>() / 24.0;
        let (mut sum, mut all) = (0.0, 0.0);
        for &r in &self.rows {
            let w = rise[r][c].powi(2);
            sum += w * r as f32;
            all += w;
        }
        Some(Start {
            at_s,
            strength,
            place: sum / all.max(1e-9) / (ROWS - 1) as f32,
            tonal: ((power[0] / (mean + 1e-12) - 3.0) / 9.0).clamp(0.0, 1.0),
            band: self.number as u8,
        })
    }
}

/// The starts in one band, their times from the start of `x`.
fn starts_in(x: &[f32], level: &[Vec<f32>], rise: &[Vec<f32>], band: usize) -> Vec<Start> {
    let band = Band::new(band);
    let cols = level[0].len();
    let much: Vec<f32> = (0..cols).map(|c| band.much(rise, c)).collect();
    let mut out: Vec<Start> = Vec::new();
    for c in 4..cols.saturating_sub(4) {
        if !Band::has_start(&much, c, c.saturating_sub(25)..(c + 26).min(cols)) {
            continue;
        }
        let Some(start) = band.start(x, level, rise, c, much[c]) else {
            continue;
        };
        match out.last_mut().filter(|l| start.at_s - l.at_s < GAP_S) {
            Some(last) => last.strength = last.strength.max(start.strength),
            None => out.push(start),
        }
    }
    out
}

/// The moment near `t` seconds at which the sound around `hz` starts.
fn when(x: &[f32], t: f64, hz: f64) -> f64 {
    let rate = RATE as f64;
    let sample = |s: f64| ((s * rate).max(0.0) as usize).min(x.len());
    let (a, b) = (sample(t - 0.12), sample(t + 0.1));
    let skip = (0.06 * rate) as usize;
    if b < a + 2 * skip {
        return t;
    }
    let mut e: Vec<f64> = x[a..b].iter().map(|&v| f64::from(v)).collect();
    // Both ways, so that the filters don't move the start.
    for f in [
        high_pass((hz / 1.5).max(60.0)),
        low_pass((hz * 1.5).min(15_500.0)),
    ] {
        for _ in 0..2 {
            f.run(&mut e);
            e.reverse();
        }
    }
    // The level of about a cycle of it.
    let n = ((0.003 * rate) as usize).max((1.2 * rate / hz) as usize);
    let mut sums = vec![0.0; e.len() + 1];
    for (i, v) in e.iter().enumerate() {
        sums[i + 1] = sums[i] + v * v;
    }
    let level = |i: usize| {
        let (from, to) = (i.saturating_sub(n / 2), (i + n - n / 2).min(e.len()));
        ((sums[to] - sums[from]) / n as f64).sqrt()
    };
    let levels: Vec<f64> = (0..e.len()).map(level).collect();
    let by = |a: &usize, b: &usize| levels[*a].total_cmp(&levels[*b]);
    let top = (skip..levels.len()).max_by(by).unwrap_or(skip);
    let low = (top.saturating_sub((0.07 * rate) as usize)..=top)
        .map(|i| levels[i])
        .fold(f64::MAX, f64::min);
    let line = low + 0.3 * (levels[top] - low);
    let begins = (0..=top).rev().find(|&i| levels[i] < line).unwrap_or(top);
    (a + begins) as f64 / rate
}

/// A filter of the second order.
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

impl Biquad {
    fn run(&self, x: &mut [f64]) {
        let (mut s1, mut s2) = (0.0, 0.0);
        for v in x {
            let y = self.b[0] * *v + s1;
            s1 = self.b[1] * *v - self.a[0] * y + s2;
            s2 = self.b[2] * *v - self.a[1] * y;
            *v = y;
        }
    }
}

/// Butterworth, by the bilinear transform. `k`: tan(pi * hz / rate).
fn low_pass(hz: f64) -> Biquad {
    let k = (std::f64::consts::PI * hz / RATE as f64).tan();
    let n = 1.0 / (1.0 + std::f64::consts::SQRT_2 * k + k * k);
    Biquad {
        b: [k * k * n, 2.0 * k * k * n, k * k * n],
        a: tails(k, n),
    }
}

fn high_pass(hz: f64) -> Biquad {
    let k = (std::f64::consts::PI * hz / RATE as f64).tan();
    let n = 1.0 / (1.0 + std::f64::consts::SQRT_2 * k + k * k);
    Biquad {
        b: [n, -2.0 * n, n],
        a: tails(k, n),
    }
}

fn tails(k: f64, n: f64) -> [f64; 2] {
    [
        2.0 * (k * k - 1.0) * n,
        (1.0 - std::f64::consts::SQRT_2 * k + k * k) * n,
    ]
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::measure::testing;

    fn noise(n: usize, level: f32) -> Vec<f32> {
        let mut seed = 6u32;
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 8) as f32 / 8_388_608.0 - 1.0) * level
            })
            .collect()
    }

    /// Tones over noise, one every 0.4 s, and when they start.
    pub(super) fn tones(rate: u32, secs: usize) -> (Vec<f32>, Vec<f64>) {
        let mut x = noise(secs * rate as usize, 0.003);
        let mut at = Vec::new();
        for (i, k) in (2..secs * 5 - 2).step_by(2).enumerate() {
            let t = k as f64 / 5.0 + 0.013;
            let hz = 400.0 * 2f64.powf((i * 7 % 23) as f64 / 5.0);
            let first = (t * f64::from(rate)) as usize;
            for j in 0..(0.15 * f64::from(rate)) as usize {
                let s = j as f64 / f64::from(rate);
                let w = (s / 0.003).min(1.0) * (-s * 12.0).exp() * (1.0 - s / 0.15);
                x[first + j] += (0.2 * w * (std::f64::consts::TAU * hz * s).sin()) as f32;
            }
            at.push(t);
        }
        (x, at)
    }

    pub(super) fn pieces_of(rate: u32, x: &[f32]) -> Vec<(Span, Arc<Bed>)> {
        testing::run::<Beds>(&(), &(), &[x.to_vec()], rate, (0, x.len() as u64))
    }

    fn starts(rate: u32, x: &[f32]) -> Vec<Start> {
        let pieces = pieces_of(rate, x);
        pieces.iter().flat_map(|(_, p)| p.starts.clone()).collect()
    }

    #[test]
    fn a_tone_starts_within_4_ms_at_any_rate() {
        for rate in [22_050, 44_100, 96_000] {
            let (x, at) = tones(rate, 9);
            let found = starts(rate, &x);
            for t in &at {
                let near = found
                    .iter()
                    .map(|s| (s.at_s - t).abs())
                    .fold(f64::MAX, f64::min);
                assert!(
                    near < 0.004,
                    "{rate} Hz: the start at {t} s is {near} s off"
                );
            }
            // The noise itself starts at 0 s.
            let wrong = |s: &&Start| s.at_s > 0.3 && at.iter().all(|t| (s.at_s - t).abs() > 0.05);
            assert!(found.iter().filter(wrong).count() <= 1, "{found:?}");
        }
    }

    #[test]
    fn nothing_starts_in_steady_noise() {
        assert!(starts(48_000, &noise(48_000 * 12, 0.05)).len() <= 2);
    }

    #[test]
    fn a_note_is_in_its_own_semitone() {
        // A of 440 Hz is MIDI note 69.
        let rate = 44_100;
        let x: Vec<f32> = (0..3 * rate)
            .map(|i| 0.3 * (std::f64::consts::TAU * 440.0 * i as f64 / rate as f64).sin() as f32)
            .collect();
        let pieces = pieces_of(rate as u32, &x);
        let bed = &pieces[0].1;
        let at = |k: usize| bed.keys[k * bed.cols + 100];
        let top = (0..KEYS).max_by_key(|&k| at(k)).unwrap();
        assert_eq!(top + LOW_KEY, 69);
        // 0.3 is -10.5 dB.
        assert!((f32::from(at(top)) / 2.0 + KEY_FROM_DB + 10.5).abs() < 1.0);
        assert!(at(top) - at(top + 1) > 20);
    }

    /// Two tones at once, the lower one at `low` between -1 (left) and 1, the other at
    /// `high`.
    pub(in crate::dsp::garden) fn two_tones(
        rate: u32,
        secs: usize,
        low: f32,
        high: f32,
    ) -> [Vec<f32>; 2] {
        let tone = |hz: f64, i: usize| {
            0.2 * (std::f64::consts::TAU * hz * i as f64 / f64::from(rate)).sin() as f32
        };
        [-1.0, 1.0].map(|ear| {
            (0..secs * rate as usize)
                .map(|i| tone(500.0, i) * (1.0 + ear * low) + tone(4000.0, i) * (1.0 + ear * high))
                .collect()
        })
    }

    /// The place of the row at `hz` in column `c`, -1 to 1.
    pub(in crate::dsp::garden) fn side_at(bed: &Bed, hz: f64, c: usize) -> f32 {
        let r = (0..ROWS)
            .min_by(|&a, &b| (row_hz(a) - hz).abs().total_cmp(&(row_hz(b) - hz).abs()))
            .unwrap();
        (f32::from(bed.side[r * bed.cols + c]) - MIDDLE) / SIDE_STEPS
    }

    #[test]
    fn each_row_is_where_it_is_heard() {
        for rate in [32_000, 44_100] {
            let [left, right] = two_tones(rate, 3, -0.6, 0.3);
            let mono: Vec<f32> = left
                .iter()
                .zip(&right)
                .map(|(l, r)| (l + r) / 2.0)
                .collect();
            let end = mono.len() as u64;
            let of = |views: &[Vec<f32>]| testing::run::<Beds>(&(), &(), views, rate, (0, end));
            let pieces = of(&[mono.clone(), left, right]);
            for (_, bed) in &pieces {
                for c in [20, bed.cols - 20] {
                    assert!((side_at(bed, 500.0, c) + 0.6).abs() < 0.02);
                    assert!((side_at(bed, 4000.0, c) - 0.3).abs() < 0.02);
                }
            }
            // The rest is as in a mono sound, which has no sides, also in two channels.
            let same = of(&[mono.clone(), mono.clone(), mono.clone()]);
            for ((_, a), (_, b)) in pieces.iter().zip(&same) {
                assert!(b.side.is_empty());
                assert_eq!((&a.level, &a.keys), (&b.level, &b.keys));
            }
        }
    }

    #[test]
    fn a_short_sound_has_a_piece_as_long_as_itself() {
        let pieces = pieces_of(48_000, &noise(48_000 * 5 / 2, 0.1));
        let cols: Vec<usize> = pieces.iter().map(|(_, p)| p.cols).collect();
        assert_eq!(cols, [200, 50]);
        assert_eq!(pieces[1].1.wave.len(), 50 * HOP);
    }
}
