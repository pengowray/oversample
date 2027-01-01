//! The figures of one call, read off its path.

use super::shape::{self, Shape};
use super::trace::{level_at, trace, Point, Search, Stretch};
use crate::dsp::call_detect::{CallKind, DetectedCall};
use crate::dsp::fft::{plan_fft_forward, plan_fft_inverse};
use realfft::num_complex::Complex;
use serde::{Deserialize, Serialize};

/// A call starts and ends where its level is this far under its loudest
/// moment, in dB, or where it goes under the noise.
pub const RANGE_DB: f32 = 25.0;
/// The least a call's ends have to be over the noise beside it, dB.
const OVER_NOISE_DB: f32 = 6.0;
/// Echoes make short holes in a call. One this long doesn't end it.
const HOLE_S: f64 = 0.000_25;
/// After a sweep down, an echo of its start is higher than its end. A path
/// that goes up again by this many Hz, this far under the loudest moment, dB,
/// has gone over to the echo.
const ECHO_UP_HZ: f64 = 2_000.0;
const ECHO_UNDER_DB: f32 = 8.0;
/// Where the echoes of a call overlap, the strongest frequency jumps about.
/// The call ends where the path does that for [`WOBBLE_S`]: where it is this
/// far from a smooth line over [`SMOOTH_S`], Hz or as a share of the
/// frequency, whichever is more.
const WOBBLE_HZ: f64 = 250.0;
const WOBBLE_SHARE: f64 = 0.01;
const WOBBLE_S: f64 = 0.000_6;
const SMOOTH_S: f64 = 0.001;
/// Before that, the call was at least this long, and came within this many
/// dB of its loudest moment.
const BEFORE_WOBBLE_S: f64 = 0.002;
const BEFORE_WOBBLE_DB: f32 = 8.0;
/// The ends of a call quieter than this don't count for its name, dB.
const CLEAR_DB: f32 = 15.0;
/// Points kept for the drawing of a path.
const KEPT_POINTS: usize = 96;
/// A harmonic counts when it is this far over the sound beside it, dB...
const HARMONIC_OVER_DB: f32 = 8.0;
/// How far beside it, Hz.
const BESIDE_HZ: f64 = 4_500.0;
/// ...and at most this far under the traced one.
const HARMONIC_UNDER_DB: f32 = 40.0;
/// Width of the smoothing of the spectrum that gives the peak frequency, Hz.
const PEAK_WIDTH_HZ: f64 = 500.0;

/// A point of the path, for drawing it and comparing its shape.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathPoint {
    /// Seconds after the call's start.
    pub at_s: f32,
    pub hz: f32,
    /// dB under the call's loudest moment: 0 or less.
    pub db: f32,
}

/// A place on the path: a time after the call's start, and a frequency.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub at_s: f32,
    pub hz: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Harmonic {
    /// 1 is the fundamental.
    pub number: u8,
    /// Level against the harmonic that was measured, dB.
    pub db: f32,
}

/// What a sweep or tone has and a click doesn't.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sweep {
    pub start_hz: f32,
    pub end_hz: f32,
    /// The flattest part of the call's second half: the characteristic
    /// frequency, at that part's middle.
    pub flattest: Place,
    /// How fast the frequency changes there, kHz per ms, negative when it
    /// falls.
    pub flattest_rate: f32,
    /// Where a steep part turns into a flat one.
    pub knee: Option<Place>,
    /// From start to end, kHz per ms, negative when it falls.
    pub rate: f32,
    /// The harmonic that the figures are of, when others show which it is.
    pub harmonic: Option<u8>,
    /// The others.
    pub harmonics: Vec<Harmonic>,
    pub path: Vec<PathPoint>,
}

/// One call, click or other short sound.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallFigures {
    /// What the call detector takes it for. `None` for a sound under its band,
    /// and one that the user marked.
    pub kind: Option<CallKind>,
    /// Seconds from the recording's first sample.
    pub start_s: f64,
    pub end_s: f64,
    pub shape: Shape,
    /// The strongest frequency of its spectrum.
    pub peak_hz: f32,
    pub lo_hz: f32,
    pub hi_hz: f32,
    /// Its loudest moment, seconds after its start.
    pub loudest_at_s: f32,
    /// The level then, dB (a full-scale sine: 0). `None`: not measured.
    pub level_db: Option<f32>,
    /// How far that is over the noise beside the call, dB.
    pub over_noise_db: f32,
    /// The noise hides its ends: it is longer than `end_s - start_s`.
    pub ends_in_noise: bool,
    /// `None` for a click.
    pub sweep: Option<Sweep>,
    /// So quiet that the detector found it only by averaging
    /// ([`super::super::call_detect::quiet`]). Only its frequency is known well: it is
    /// longer than measured, and the sweeps that it may have at its ends are not seen.
    pub quiet: bool,
}

impl CallFigures {
    /// Probably a bat call, and no echo of one.
    pub fn is_bat_call(&self) -> bool {
        self.kind.is_some_and(CallKind::is_bat_call)
    }

    pub fn is_echo(&self) -> bool {
        self.kind == Some(CallKind::Echo)
    }

    /// Probably no bat call, and no echo of one.
    pub fn is_other(&self) -> bool {
        !self.is_bat_call() && !self.is_echo()
    }

    pub fn length_ms(&self) -> f64 {
        (self.end_s - self.start_s) * 1000.0
    }

    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.sweep.as_ref().map_or(0, |s| {
                s.path.capacity() * std::mem::size_of::<PathPoint>()
                    + s.harmonics.capacity() * std::mem::size_of::<Harmonic>()
            })
    }
}

/// Where a sound is, as whoever asks knows it: seconds from the first sample.
#[derive(Clone, Debug)]
pub struct Rough {
    pub start_s: f64,
    pub end_s: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
    /// The sounds before and after end and begin here: nothing beyond is
    /// looked at.
    pub free: (f64, f64),
    /// The frequencies that can be looked at.
    pub band: (f64, f64),
    /// Gaps that echoes made in the call, which don't end it.
    pub gaps: Vec<(f64, f64)>,
}

/// Measure the sound at `rough`. `first_s`: time of the first sample.
pub fn measure(samples: &[f32], rate: u32, first_s: f64, rough: &Rough) -> Option<CallFigures> {
    let sound = Stretch {
        samples,
        rate: f64::from(rate),
    };
    let length = (rough.end_s - rough.start_s).max(0.000_5);
    // Room to see where it starts and ends, and the noise beside it.
    let room = (length * 0.4).clamp(0.002, 0.01);
    let from = (rough.start_s - room).max(rough.free.0).max(0.0);
    let to = (rough.end_s + room)
        .min(rough.free.1)
        .min(samples.len() as f64 / sound.rate);
    if to - from < 0.000_5 {
        return None;
    }
    if let Some(click) = shape::click(samples, rate, (from, to), rough) {
        return Some(CallFigures {
            kind: None,
            start_s: first_s + click.start_s,
            end_s: first_s + click.end_s,
            shape: Shape::Click,
            peak_hz: click.peak_hz,
            lo_hz: click.lo_hz,
            hi_hz: click.hi_hz,
            loudest_at_s: (click.loudest_s - click.start_s) as f32,
            level_db: Some(click.level_db),
            over_noise_db: click.over_noise_db,
            ends_in_noise: false,
            sweep: None,
            quiet: false,
        });
    }
    // At all frequencies, not only the ones the finder gave: where another
    // harmonic was louder for a moment, those are of that one.
    let search = Search {
        from_s: from,
        to_s: to,
        // A call can go on under the band. Without this its path would change
        // to a harmonic there.
        lo_hz: rough.band.0 * 0.75,
        hi_hz: rough.band.1.min(sound.rate / 2.0),
        start_s: rough.start_s,
        end_s: rough.start_s + length,
        width_hz: rough.hi_hz - rough.lo_hz,
    };
    let mut all = trace(&sound, &search)?;
    for &gap in &rough.gaps {
        cross(&mut all, gap);
    }
    let cut = Ends::of(&all, (rough.start_s, rough.end_s), &rough.gaps)?;
    let path = &all[cut.first..=cut.last];
    if path.len() < 6 {
        return None;
    }
    let (start, end) = (path[0].time_s, path[path.len() - 1].time_s);
    let ranges = |f: fn(f64, f64) -> f64| path.iter().map(|p| p.hz).reduce(f).unwrap_or(0.0);
    let (lo, hi) = (ranges(f64::min), ranges(f64::max));
    let (harmonic, harmonics) = harmonics(&sound, path);
    let line = shape::Line::new(path);
    let clear = clear_part(path, all[cut.loudest].db);
    let flattest = line.flattest();
    let knee = line.knee(&flattest);
    let place = |i: usize| Place {
        at_s: (path[i].time_s - start) as f32,
        hz: path[i].hz as f32,
    };
    Some(CallFigures {
        kind: None,
        start_s: first_s + start,
        end_s: first_s + end,
        shape: shape::name(clear, &line, &flattest, knee),
        peak_hz: peak(&sound, (start, end), (lo, hi)) as f32,
        lo_hz: lo as f32,
        hi_hz: hi as f32,
        loudest_at_s: (all[cut.loudest].time_s - start) as f32,
        level_db: Some(all[cut.loudest].db),
        over_noise_db: all[cut.loudest].db - cut.noise_db,
        ends_in_noise: cut.in_noise,
        sweep: Some(Sweep {
            start_hz: path[0].hz as f32,
            end_hz: path[path.len() - 1].hz as f32,
            flattest: Place {
                hz: flattest.hz as f32,
                ..place(flattest.middle)
            },
            flattest_rate: flattest.rate as f32,
            knee: knee.map(place),
            rate: ((path[path.len() - 1].hz - path[0].hz) / (end - start).max(1e-5) / 1e6) as f32,
            harmonic,
            harmonics,
            path: kept(path, all[cut.loudest].db),
        }),
        quiet: false,
    })
}

/// The figures of a quiet call, from the detector's own path: a path that is followed
/// anew, without averaging, is mostly noise.
pub fn of_quiet(c: &DetectedCall) -> Option<CallFigures> {
    let points: Vec<Point> = c
        .contour
        .iter()
        .map(|p| Point {
            time_s: p.time_s,
            hz: f64::from(p.freq_hz),
            db: p.db,
        })
        .collect();
    let (first, last) = (points.first()?, points.last()?);
    let loudest = points.iter().max_by(|a, b| a.db.total_cmp(&b.db))?;
    let mut hz: Vec<f64> = points.iter().map(|p| p.hz).collect();
    hz.sort_by(f64::total_cmp);
    let usual = hz[hz.len() / 2] as f32;
    let middle = (last.time_s - first.time_s) / 2.0;
    Some(CallFigures {
        kind: Some(c.kind),
        start_s: c.start_s,
        end_s: c.end_s,
        shape: Shape::Cf,
        peak_hz: c.event.peak_freq_hz,
        lo_hz: hz[0] as f32,
        hi_hz: hz[hz.len() - 1] as f32,
        loudest_at_s: (loudest.time_s - c.start_s) as f32,
        level_db: None,
        over_noise_db: c.event.peak_db_above_floor,
        ends_in_noise: true,
        sweep: Some(Sweep {
            start_hz: first.hz as f32,
            end_hz: last.hz as f32,
            flattest: Place {
                at_s: middle as f32,
                hz: usual,
            },
            flattest_rate: 0.0,
            knee: None,
            rate: 0.0,
            harmonic: None,
            harmonics: Vec::new(),
            path: kept(&points, loudest.db),
        }),
        quiet: true,
    })
}

/// In a gap the path follows noise. This makes it a straight line there.
fn cross(all: &mut [Point], (from, to): (f64, f64)) {
    let a = all.iter().rposition(|p| p.time_s < from);
    let b = all.iter().position(|p| p.time_s > to);
    let Some((a, b)) = a.zip(b) else { return };
    let (start, end) = (all[a].hz, all[b].hz);
    for i in a + 1..b {
        all[i].hz = start + (end - start) * (i - a) as f64 / (b - a) as f64;
    }
}

/// Where a path stops being the call.
struct Ends {
    first: usize,
    last: usize,
    loudest: usize,
    noise_db: f32,
    in_noise: bool,
}

impl Ends {
    /// `near`: the times in which the loudest moment has to be.
    fn of(all: &[Point], near: (f64, f64), gaps: &[(f64, f64)]) -> Option<Self> {
        let step = all.get(1)?.time_s - all[0].time_s;
        let inside = |p: &Point| p.time_s >= near.0 - step && p.time_s <= near.1 + step;
        let loudest = (0..all.len())
            .filter(|&i| inside(&all[i]))
            .max_by(|&a, &b| all[a].db.total_cmp(&all[b].db))?;
        let noise_db = [
            median(all.iter().filter(|p| p.time_s < near.0 - 0.001)),
            median(all.iter().filter(|p| p.time_s > near.1 + 0.001)),
        ]
        .into_iter()
        .flatten()
        .reduce(f32::min)
        .unwrap_or(-160.0);
        let top = all[loudest].db;
        let by_noise = noise_db + OVER_NOISE_DB;
        let least = (top - RANGE_DB).max(by_noise.min(top - 3.0));
        let hole = (HOLE_S / step).ceil() as usize;
        let in_gap = |p: &Point| gaps.iter().any(|g| (g.0..=g.1).contains(&p.time_s));
        let reach = |range: &mut dyn Iterator<Item = usize>| {
            let (mut edge, mut quiet) = (loudest, 0);
            for i in range {
                if all[i].db >= least {
                    edge = i;
                    quiet = 0;
                } else if !in_gap(&all[i]) {
                    quiet += 1;
                    if quiet > hole {
                        break;
                    }
                }
            }
            edge
        };
        let first = reach(&mut (0..loudest).rev());
        let last = reach(&mut (loudest + 1..all.len()));
        let last = before_echo(all, first, loudest, last);
        let last = before_wobble(&all[first..=last], step).map_or(last, |i| first + i);
        // Echoes can be louder than the call itself.
        let loudest = if loudest <= last {
            loudest
        } else {
            (first..=last).max_by(|&a, &b| all[a].db.total_cmp(&all[b].db))?
        };
        Some(Self {
            first,
            last,
            loudest,
            noise_db,
            in_noise: by_noise > top - RANGE_DB,
        })
    }
}

/// The last point of the call itself, when an echo of it follows.
fn before_echo(all: &[Point], first: usize, loudest: usize, last: usize) -> usize {
    let lowest = (loudest..=last)
        .min_by(|&a, &b| all[a].hz.total_cmp(&all[b].hz))
        .unwrap_or(last);
    let sweeps_down = all[first].hz - all[lowest].hz > ECHO_UP_HZ;
    let goes_up = all[last].hz - all[lowest].hz > ECHO_UP_HZ;
    let is_quiet = all[lowest..=last]
        .iter()
        .all(|p| p.db < all[loudest].db - ECHO_UNDER_DB);
    if sweeps_down && goes_up && is_quiet {
        lowest
    } else {
        last
    }
}

/// The last point before the path starts to jump about, or `None`: it never
/// does, or there is no clear call before it.
fn before_wobble(path: &[Point], step: f64) -> Option<usize> {
    let half = ((SMOOTH_S / step / 2.0).round() as usize).max(3);
    let long = ((WOBBLE_S / step).round() as usize).max(3);
    let top = path.iter().map(|p| p.db).reduce(f32::max)?;
    if path.len() < 2 * half + long + 1 {
        return None;
    }
    let wobbles = |i: usize| {
        let near = &path[i - half..=i + half];
        from_smooth(near) > WOBBLE_HZ.max(WOBBLE_SHARE * path[i].hz)
    };
    let mut row = 0;
    for i in half..path.len() - half {
        row = if wobbles(i) { row + 1 } else { 0 };
        if row >= long {
            let at = i + 1 - row;
            let before = &path[..at];
            let is_long = at as f64 * step >= BEFORE_WOBBLE_S;
            let is_loud = before.iter().any(|p| p.db >= top - BEFORE_WOBBLE_DB);
            if is_long && is_loud {
                return Some(at);
            }
        }
    }
    None
}

/// How far a short part of a path is from the parabola through it, root mean
/// square, Hz.
fn from_smooth(path: &[Point]) -> f64 {
    let n = path.len() as f64;
    let middle = (n - 1.0) / 2.0;
    // Of i - middle: odd powers have a sum of 0.
    let (mut s2, mut s4) = (0.0, 0.0);
    let (mut y0, mut y1, mut y2) = (0.0, 0.0, 0.0);
    for (i, p) in path.iter().enumerate() {
        let x = i as f64 - middle;
        s2 += x * x;
        s4 += x.powi(4);
        y0 += p.hz;
        y1 += p.hz * x;
        y2 += p.hz * x * x;
    }
    let bend = (n * y2 - s2 * y0) / (n * s4 - s2 * s2);
    let base = (y0 - bend * s2) / n;
    let slope = y1 / s2;
    let sum: f64 = path
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let x = i as f64 - middle;
            (p.hz - base - slope * x - bend * x * x).powi(2)
        })
        .sum();
    (sum / n).sqrt()
}

fn median<'a>(points: impl Iterator<Item = &'a Point>) -> Option<f32> {
    let mut db: Vec<f32> = points.map(|p| p.db).collect();
    if db.len() < 6 {
        return None;
    }
    let at = db.len() / 2;
    Some(*db.select_nth_unstable_by(at, f32::total_cmp).1)
}

/// The part of a path to name it by: without quiet ends, where noise and
/// echoes bend it.
fn clear_part(path: &[Point], top: f32) -> &[Point] {
    let clear = |p: &Point| p.db > top - CLEAR_DB;
    let a = path.iter().position(clear).unwrap_or(0);
    let b = path.iter().rposition(clear).unwrap_or(path.len() - 1);
    if b - a < 6 {
        path
    } else {
        &path[a..=b]
    }
}

/// The strongest frequency from `start` to `end`, in the call's own range.
fn peak(sound: &Stretch<'_>, (start, end): (f64, f64), (lo, hi): (f64, f64)) -> f64 {
    let a = (start * sound.rate) as usize;
    let b = ((end * sound.rate).ceil() as usize).min(sound.samples.len());
    let own = &sound.samples[a.min(b)..b];
    let fft = (own.len().max((sound.rate / 100.0) as usize)).next_power_of_two();
    let plan = plan_fft_forward(fft);
    let mut buf = plan.make_input_vec();
    let mut out = plan.make_output_vec();
    buf[..own.len()].copy_from_slice(own);
    if plan.process(&mut buf, &mut out).is_err() {
        return (lo + hi) / 2.0;
    }
    let bin = sound.rate / fft as f64;
    let reach = (PEAK_WIDTH_HZ / bin / 2.0).round() as usize;
    let mut sums = vec![0.0f64; out.len() + 1];
    for (i, v) in out.iter().enumerate() {
        sums[i + 1] = sums[i] + f64::from(v.norm_sqr());
    }
    let near = |k: usize| {
        let (a, b) = (k.saturating_sub(reach), (k + reach + 1).min(out.len()));
        (sums[b] - sums[a]) / (b - a) as f64
    };
    let (a, b) = (
        (lo / bin) as usize,
        ((hi / bin).ceil() as usize).min(out.len() - 1),
    );
    (a..=b)
        .max_by(|&i, &j| near(i).total_cmp(&near(j)))
        .map_or(lo, |k| k as f64 * bin)
}

/// Which harmonic the path is, and the others.
fn harmonics(sound: &Stretch<'_>, path: &[Point]) -> (Option<u8>, Vec<Harmonic>) {
    let top = path.iter().map(|p| p.hz).fold(0.0, f64::max);
    let middle = path.iter().map(|p| p.hz).sum::<f64>() / path.len() as f64;
    let mean = |times: f64, more: f64| -> f64 {
        let v = level_at(sound, path, times, more);
        let sum: f64 = v.iter().map(|&d| 10f64.powf(f64::from(d) / 10.0)).sum();
        10.0 * (sum / v.len().max(1) as f64).max(1e-20).log10()
    };
    let own = mean(1.0, 0.0);
    // dB against the path, or None when there is nothing at that multiple.
    let at = |times: f64| -> Option<f32> {
        let aside = BESIDE_HZ.min(0.4 * middle * times.min(1.0));
        if top * times + aside > sound.rate / 2.0 {
            return None;
        }
        let there = mean(times, 0.0);
        let beside = mean(times, -aside).max(mean(times, aside));
        (there - beside > f64::from(HARMONIC_OVER_DB) && own - there < f64::from(HARMONIC_UNDER_DB))
            .then_some((there - own) as f32)
    };
    let number = if at(0.5).is_some() {
        2
    } else if at(1.0 / 3.0).is_some() && at(2.0 / 3.0).is_some() {
        3
    } else {
        1
    };
    let found: Vec<Harmonic> = (1..=5u8)
        .filter(|&n| n != number)
        .filter_map(|n| {
            let db = at(f64::from(n) / f64::from(number))?;
            Some(Harmonic { number: n, db })
        })
        .collect();
    ((!found.is_empty()).then_some(number), found)
}

/// At most [`KEPT_POINTS`] of the path, the ends included.
fn kept(path: &[Point], top: f32) -> Vec<PathPoint> {
    let n = path.len().min(KEPT_POINTS);
    (0..n)
        .map(|i| {
            let p = path[i * (path.len() - 1) / (n - 1).max(1)];
            PathPoint {
                at_s: (p.time_s - path[0].time_s) as f32,
                hz: p.hz as f32,
                db: (p.db - top).min(0.0),
            }
        })
        .collect()
}

/// The strength of the sound at each sample, with only the frequencies of
/// `band`: the square of its envelope.
pub(super) fn strength(samples: &[f32], rate: f64, band: (f64, f64)) -> Vec<f32> {
    let n = samples.len();
    let fft = (n + 64).next_power_of_two();
    let plan = plan_fft_forward(fft);
    let mut buf = plan.make_input_vec();
    let mut out = plan.make_output_vec();
    buf[..n].copy_from_slice(samples);
    if plan.process(&mut buf, &mut out).is_err() {
        return vec![0.0; n];
    }
    let bin = rate / fft as f64;
    for (k, v) in out.iter_mut().enumerate() {
        let hz = k as f64 * bin;
        if hz < band.0 || hz > band.1 {
            *v = Complex::default();
        }
    }
    // The sound itself and the same a quarter turn later.
    let back = plan_fft_inverse(fft);
    let mut wave = back.make_output_vec();
    let mut later = back.make_output_vec();
    let mut turned: Vec<Complex<f32>> = out.iter().map(|v| Complex::new(v.im, -v.re)).collect();
    for v in [&mut out, &mut turned] {
        v[0] = Complex::default();
        if let Some(v) = v.last_mut() {
            *v = Complex::default();
        }
    }
    let ok =
        back.process(&mut out, &mut wave).is_ok() && back.process(&mut turned, &mut later).is_ok();
    if !ok {
        return vec![0.0; n];
    }
    let scale = 1.0 / (fft as f32).powi(2);
    wave.iter()
        .zip(&later)
        .take(n)
        .map(|(a, b)| (a * a + b * b) * scale)
        .collect()
}
