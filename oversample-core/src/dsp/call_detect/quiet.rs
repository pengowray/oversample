//! Quiet calls of a bat that holds one frequency.
//!
//! [`CallDetector`](super::CallDetector) looks at one column (1 ms) at a time, so it
//! misses a call that is only a few dB over the noise, although a call at one frequency
//! that lasts 40 ms is plain to see in a spectrogram. [`QuietSearch`] reads the
//! recording a second time and averages each frequency over [`AVERAGED`] columns. Noise
//! then varies much less, and a steady call stays as it is.
//!
//! It looks only near a frequency at which the detector has already found
//! [`LEAST_LOUD`] louder constant-frequency calls. Without that, half of the recordings
//! without bats had such lines (from insects, motors and electronics). In 29 recordings
//! of horseshoe, leaf-nosed and mustached bats, the same search beside the bats'
//! frequencies found about a twentieth of what it found at them.

use super::classify::{CallKind, CF_MIN_HZ, DEFAULT_TRAIN_WINDOW_S};
use super::detector::{CallEvent, DEFAULT_THRESHOLD_DB};
use super::scan::{parabola_peak, CallScanParams, ContourPoint, DetectedCall};
use super::spectrum::{Column, SpectrumAnalyzer};
use super::FrameConfig;

/// Columns that are averaged, about 1 ms each.
const AVERAGED: usize = 9;
/// Louder calls at its frequency that a quiet one needs.
const LEAST_LOUD: usize = 2;
/// How far a quiet call's frequency can be from theirs, as a share of it.
const SAME_SHARE: f32 = 0.015;
/// A quiet call's averaged level over the noise, dB, at the usual threshold of the
/// detector. A higher threshold raises it.
const LEAST_DB: f32 = 5.0;
/// Its usual level over the frequencies [`BESIDE`] bins away on both sides, dB, and the
/// least in each column.
const OVER_BESIDE_DB: f32 = 5.0;
const EACH_OVER_BESIDE_DB: f32 = 3.0;
const BESIDE: usize = 5;
/// The fewest columns of a quiet call, and the most that are missing inside it.
const LEAST_COLUMNS: usize = 15;
const MOST_MISSING: usize = 2;
/// How much its frequency varies, as a share of it.
const MOST_SPREAD: f32 = 0.012;
/// The noise is the median of each bin in blocks of this many columns. The median power
/// of noise is this share of its mean.
const BLOCK: usize = 1_000;
const MEDIAN_SHARE: f32 = std::f32::consts::LN_2;
/// A block with less sound than this, the rest being digital silence, isn't searched.
const LEAST_IN_BLOCK: usize = 100;
/// A line that starts this soon after a louder call at its frequency is an echo of it.
const ECHO_MS: f32 = 40.0;
const ECHO_UNDER_DB: f32 = 10.0;

/// Searches a recording for the quiet calls. Give it the samples that the
/// [`CallScanner`](super::CallScanner) had.
pub struct QuietSearch {
    analyzer: SpectrumAnalyzer,
    bin_hz: f32,
    sample_rate: f64,
    /// Frequencies of the louder calls, Hz, low to high.
    loud: Vec<f32>,
    bands: Vec<Band>,
    /// Centre of each column, in samples.
    centres: Vec<u64>,
    silent: Vec<bool>,
    least: f32,
    most_columns: usize,
}

/// Neighbouring bins, and their power in each column.
struct Band {
    from: usize,
    to: usize,
    power: Vec<f32>,
}

/// A steady frequency: column, bin, level over the noise and over the frequencies
/// beside it (both as power ratios).
type Hit = (usize, usize, f32, f32);

fn to_db(ratio: f32) -> f32 {
    10.0 * ratio.max(1e-12).log10()
}

fn median(mut all: Vec<f32>) -> f32 {
    if all.is_empty() {
        return 0.0;
    }
    let mid = all.len() / 2;
    *all.select_nth_unstable_by(mid, f32::total_cmp).1
}

fn is_near(hz: f32, other: f32, share: f32) -> bool {
    (hz - other).abs() <= share * other
}

fn is_bat(kind: CallKind) -> bool {
    matches!(kind, CallKind::Bat | CallKind::Single)
}

impl QuietSearch {
    /// `calls`: what the scanner found. `None` when they have no frequency to search at.
    /// `first`: the first sample that [`push`](Self::push) gets, in the samples of the
    /// calls' events.
    pub fn new(
        sample_rate: u32,
        params: &CallScanParams,
        calls: &[DetectedCall],
        first: u64,
    ) -> Option<Self> {
        let (_, top) = params.band_hz(sample_rate as f32)?;
        let is_loud = |c: &&DetectedCall| is_bat(c.kind) && c.is_constant_frequency();
        let all: Vec<f32> = calls
            .iter()
            .filter(is_loud)
            .map(|c| c.event.peak_freq_hz)
            .collect();
        // Two louder calls with a quiet one between them are up to twice as far apart.
        let has_others = |hz: &f32| {
            all.iter()
                .filter(|o| is_near(**o, *hz, 2.0 * SAME_SHARE))
                .count()
                >= LEAST_LOUD
        };
        let mut loud: Vec<f32> = all.iter().copied().filter(has_others).collect();
        loud.sort_by(f32::total_cmp);
        if loud.is_empty() {
            return None;
        }
        let frame = FrameConfig::for_rate(sample_rate);
        let mut analyzer = SpectrumAnalyzer::new(sample_rate as f32, frame.fft_size);
        analyzer.set_hop(frame.hop);
        if first > 0 {
            analyzer.skip(first);
        }
        let bin_hz = analyzer.bin_hz();
        let last = ((top / bin_hz) as usize).min(frame.fft_size / 2);
        let mut bands: Vec<Band> = Vec::new();
        for hz in &loud {
            let lo = (hz * (1.0 - SAME_SHARE)).max(CF_MIN_HZ) / bin_hz;
            let hi = hz * (1.0 + SAME_SHARE) / bin_hz;
            let from = (lo as usize).saturating_sub(BESIDE + 1);
            let to = (hi.ceil() as usize + BESIDE + 1).min(last);
            match bands.last_mut() {
                Some(b) if from <= b.to => b.to = b.to.max(to),
                _ => bands.push(Band {
                    from,
                    to,
                    power: Vec::new(),
                }),
            }
        }
        bands.retain(|b| b.to > b.from + 2 * BESIDE);
        let more_db = (params.threshold_db - DEFAULT_THRESHOLD_DB).max(0.0);
        let hop_ms = frame.hop as f32 * 1e3 / sample_rate as f32;
        Some(Self {
            analyzer,
            bin_hz,
            sample_rate: f64::from(sample_rate),
            loud,
            bands,
            centres: Vec::new(),
            silent: Vec::new(),
            least: 10f32.powf((LEAST_DB + more_db) / 10.0),
            most_columns: (params.max_call_ms / hop_ms) as usize,
        })
    }

    /// Add the next samples, in a piece of any size.
    pub fn push(&mut self, samples: &[f32]) {
        let Self {
            analyzer,
            bands,
            centres,
            silent,
            ..
        } = self;
        analyzer.push(samples, |column: &Column<'_>| {
            centres.push(column.centre_sample);
            silent.push(column.is_silent());
            for b in bands.iter_mut() {
                let power = column.db[b.from..=b.to].iter();
                b.power.extend(power.map(|db| 10f32.powf(db / 10.0)));
            }
        });
    }

    /// Add the quiet calls to `calls`, and keep them in time order.
    pub fn finish(self, calls: &mut Vec<DetectedCall>) {
        let mut quiet: Vec<DetectedCall> = Vec::new();
        for band in &self.bands {
            let level = self.over_noise(band);
            for line in self.lines(band, &level) {
                quiet.extend(self.call(band, &level, &line));
            }
        }
        quiet.retain(|q| !is_found(q, calls) && !self.is_echo(q, calls));
        let all = quiet.clone();
        quiet.retain(|q| !calls.iter().chain(&all).any(|c| is_harmonic(q, c)));
        // Parts of a quiet call that were loud enough to be found.
        calls.retain(|c| !quiet.iter().any(|q| is_part(c, q)));
        calls.append(&mut quiet);
        calls.sort_by_key(|c| (c.event.start_sample, c.event.end_sample));
        mark_trains(calls);
    }

    /// Each column's averaged level over the noise in each bin of the band, as a ratio.
    fn over_noise(&self, band: &Band) -> Vec<f32> {
        let (width, columns) = (band.to - band.from + 1, self.centres.len());
        let mut noise = vec![f32::INFINITY; columns.div_ceil(BLOCK).max(1) * width];
        // A short last block has the noise of the one before it.
        let blocks = (columns / BLOCK + usize::from(columns % BLOCK >= BLOCK / 2)).max(1);
        for (at, noise) in noise.chunks_mut(width).enumerate() {
            let at = at.min(blocks - 1);
            let end = if at + 1 == blocks {
                columns
            } else {
                (at + 1) * BLOCK
            };
            let own = (at * BLOCK..end).filter(|&c| !self.silent[c]);
            let own: Vec<usize> = own.collect();
            if own.len() < LEAST_IN_BLOCK {
                continue;
            }
            for (k, noise) in noise.iter_mut().enumerate() {
                let all = own.iter().map(|&c| band.power[c * width + k]).collect();
                *noise = (median(all) / MEDIAN_SHARE).max(f32::MIN_POSITIVE);
            }
        }
        let mut out = vec![0.0; columns * width];
        let half = AVERAGED / 2;
        for k in 0..width {
            let mut sum = 0.0f64;
            for c in 0..columns + half {
                if c < columns {
                    sum += f64::from(band.power[c * width + k]);
                }
                if c >= AVERAGED {
                    sum -= f64::from(band.power[(c - AVERAGED) * width + k]);
                }
                if c >= half {
                    let at = c - half;
                    let mean = sum.max(0.0) as f32 / AVERAGED as f32;
                    out[at * width + k] = mean / noise[at / BLOCK * width + k];
                }
            }
        }
        out
    }

    /// Steady frequencies that are louder than the noise and than those beside them.
    fn lines(&self, band: &Band, level: &[f32]) -> Vec<Vec<Hit>> {
        let width = band.to - band.from + 1;
        let each = 10f32.powf(EACH_OVER_BESIDE_DB / 10.0);
        let (mut open, mut done): (Vec<Vec<Hit>>, Vec<Vec<Hit>>) = (Vec::new(), Vec::new());
        for (column, level) in level.chunks(width).enumerate() {
            for k in BESIDE..width - BESIDE {
                let own = level[k];
                let beside = level[k - BESIDE].max(level[k + BESIDE]);
                let is_top = own >= level[k - 1] && own > level[k + 1];
                if own < self.least || !is_top || own < each * beside {
                    continue;
                }
                let hit = (column, k, own, own / beside.max(1e-12));
                let near = |l: &&mut Vec<Hit>| l.last().is_some_and(|h| h.1.abs_diff(k) <= 2);
                match open.iter_mut().find(near) {
                    Some(line) => match line.last_mut() {
                        Some(last) if last.0 == column => {
                            if own > last.2 {
                                *last = hit;
                            }
                        }
                        _ => line.push(hit),
                    },
                    None => open.push(vec![hit]),
                }
            }
            let goes_on = |l: &Vec<Hit>| l.last().is_some_and(|h| column - h.0 <= MOST_MISSING);
            let (on, ended) = open.into_iter().partition(goes_on);
            open = on;
            done.extend(ended);
        }
        done.append(&mut open);
        done
    }

    /// The line as a call, or `None` when it isn't steady, long or clear enough.
    fn call(&self, band: &Band, level: &[f32], line: &[Hit]) -> Option<DetectedCall> {
        let width = band.to - band.from + 1;
        let (first, last) = (line.first()?.0, line.last()?.0);
        if line.len() < LEAST_COLUMNS || last - first > self.most_columns {
            return None;
        }
        let of = |f: fn(&Hit) -> f32| median(line.iter().map(f).collect());
        let usual = of(|h| h.2);
        if to_db(of(|h| h.3)) < OVER_BESIDE_DB {
            return None;
        }
        let bin = of(|h| h.1 as f32) as usize;
        let hz = (band.from + bin) as f32 * self.bin_hz;
        let bins = line.iter().map(|h| h.1);
        let spread = bins.clone().max()? - bins.min()?;
        let near = self.loud.iter().filter(|l| is_near(hz, **l, SAME_SHARE));
        if spread as f32 * self.bin_hz > MOST_SPREAD * hz || near.count() < LEAST_LOUD {
            return None;
        }
        // Where the call starts, half of the averaged columns have it.
        let at = |c: usize| {
            let level = &level[c * width..(c + 1) * width];
            (bin.saturating_sub(1)..=(bin + 1).min(width - 1))
                .map(|k| level[k])
                .fold(0.0, f32::max)
        };
        let half = 1.0 + 0.5 * (usual - 1.0);
        let (mut start, mut end) = (first, last);
        let (least, most) = (
            first.saturating_sub(AVERAGED),
            (last + AVERAGED).min(self.centres.len() - 1),
        );
        while start > least && at(start - 1) >= half {
            start -= 1;
        }
        while start < end && at(start) < half {
            start += 1;
        }
        while end < most && at(end + 1) >= half {
            end += 1;
        }
        while end > start && at(end) < half {
            end -= 1;
        }
        let contour: Vec<ContourPoint> = (start..=end)
            .map(|c| {
                let level = &level[c * width..(c + 1) * width];
                let k = (bin.saturating_sub(2).max(1)..=(bin + 2).min(width - 2))
                    .max_by(|&a, &b| level[a].total_cmp(&level[b]))
                    .unwrap_or(bin);
                let (offset, db) =
                    parabola_peak(to_db(level[k - 1]), to_db(level[k]), to_db(level[k + 1]));
                ContourPoint {
                    time_s: self.centres[c] as f64 / self.sample_rate,
                    freq_hz: ((band.from + k) as f32 + offset) * self.bin_hz,
                    db,
                }
            })
            .collect();
        let loudest = contour.iter().max_by(|a, b| a.db.total_cmp(&b.db))?;
        let hz = contour.iter().map(|p| p.freq_hz);
        let event = CallEvent {
            start_sample: self.centres[start],
            end_sample: self.centres[end],
            peak_freq_hz: loudest.freq_hz,
            peak_db_above_floor: loudest.db,
            audible_db_above_floor: 0.0,
            min_freq_hz: hz.clone().fold(f32::MAX, f32::min) - self.bin_hz,
            max_freq_hz: hz.fold(f32::MIN, f32::max) + self.bin_hz,
        };
        let secs = |sample: u64| sample as f64 / self.sample_rate;
        Some(DetectedCall {
            start_s: secs(event.start_sample),
            end_s: secs(event.end_sample),
            steady_s: secs(event.end_sample - event.start_sample),
            event,
            kind: CallKind::Single,
            contour,
            gaps: Vec::new(),
            quiet: true,
        })
    }

    fn is_echo(&self, q: &DetectedCall, calls: &[DetectedCall]) -> bool {
        calls.iter().any(|c| {
            let after_s = q.start_s - c.end_s;
            is_bat(c.kind)
                && (-0.005..f64::from(ECHO_MS) / 1e3).contains(&after_s)
                && is_near(q.event.peak_freq_hz, c.event.peak_freq_hz, 2.0 * SAME_SHARE)
                && c.event.peak_db_above_floor >= q.event.peak_db_above_floor + ECHO_UNDER_DB
        })
    }
}

/// Seconds that both last, when their frequencies meet too.
fn shared_s(c: &DetectedCall, q: &DetectedCall) -> f64 {
    let hz = q.event.peak_freq_hz;
    let has_hz = c.event.min_freq_hz * 0.97 <= hz && hz <= c.event.max_freq_hz * 1.03;
    if !has_hz {
        return 0.0;
    }
    (c.end_s.min(q.end_s) - c.start_s.max(q.start_s)).max(0.0)
}

/// Whether the detector found this call already: at least half of it, or a loud call at
/// its frequency, whose reverberation the rest then is.
fn is_found(q: &DetectedCall, calls: &[DetectedCall]) -> bool {
    let meet = calls.iter().map(|c| (c, shared_s(c, q)));
    let meet: Vec<_> = meet.filter(|m| m.1 > 0.0).collect();
    let is_loud = |c: &DetectedCall| is_bat(c.kind) && c.event.peak_db_above_floor >= 20.0;
    meet.iter().map(|m| m.1).sum::<f64>() >= 0.5 * (q.end_s - q.start_s)
        || meet.iter().any(|m| is_loud(m.0))
}

/// Whether the quiet call is a harmonic of `c`, a louder call at the same time. The
/// detector can have either of them as the call's frequency.
fn is_harmonic(q: &DetectedCall, c: &DetectedCall) -> bool {
    let both_s = c.end_s.min(q.end_s) - c.start_s.max(q.start_s);
    let is_louder = c.event.peak_db_above_floor > q.event.peak_db_above_floor;
    if both_s < 0.5 * (q.end_s - q.start_s) || !is_louder || !is_bat(c.kind) {
        return false;
    }
    let times = q.event.peak_freq_hz / c.event.peak_freq_hz;
    let ratios = [2.0, 3.0, 4.0, 1.5, 4.0 / 3.0];
    ratios
        .iter()
        .any(|r| is_near(times, *r, SAME_SHARE) || is_near(times, 1.0 / r, SAME_SHARE))
}

/// Whether `c` is a part of the quiet call.
fn is_part(c: &DetectedCall, q: &DetectedCall) -> bool {
    (is_bat(c.kind) || c.kind == CallKind::Echo)
        && shared_s(c, q) > 0.0
        && is_near(c.event.peak_freq_hz, q.event.peak_freq_hz, 2.0 * SAME_SHARE)
}

/// Constant-frequency calls with another one at their frequency soon before or after
/// them are a train.
fn mark_trains(calls: &mut [DetectedCall]) {
    let steady: Vec<(usize, f64, f32)> = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| is_bat(c.kind) && c.is_constant_frequency())
        .map(|(i, c)| (i, c.start_s, c.event.peak_freq_hz))
        .collect();
    for (i, pair) in steady.iter().enumerate() {
        let later = steady[i + 1..].iter();
        let soon = later.take_while(|o| o.1 - pair.1 <= f64::from(DEFAULT_TRAIN_WINDOW_S));
        for other in soon.filter(|o| is_near(pair.2, o.2, 2.0 * SAME_SHARE)) {
            calls[pair.0].kind = CallKind::Bat;
            calls[other.0].kind = CallKind::Bat;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::dsp::call_detect::test_util::{add, faded_chirp, noise};
    use crate::dsp::call_detect::{
        detected_in, scan_calls, CallKind, CallScanParams, DetectedCall,
    };

    const RATE: u32 = 384_000;
    /// The level of a call that the detector misses without averaging.
    const QUIET: f32 = 0.000_45;

    fn at(s: f64) -> usize {
        (s * f64::from(RATE)) as usize
    }

    /// 40 ms calls at 93 kHz every 0.12 s or so, each with its level.
    fn recording(levels: &[f32]) -> (Vec<f32>, Vec<f64>) {
        let mut x = noise(0.003, at(0.6 + 0.12 * levels.len() as f64), 9);
        let mut starts = Vec::new();
        for (i, &level) in levels.iter().enumerate() {
            let t = 0.3 + 0.12 * i as f64 + 0.004 * (i % 3) as f64;
            let call = faded_chirp(RATE as f32, 93_000.0, 93_000.0, level, at(0.04));
            add(&mut x, at(t), &call);
            starts.push(t);
        }
        (x, starts)
    }

    fn found(x: &[f32]) -> Vec<DetectedCall> {
        scan_calls(x, RATE, &CallScanParams::default()).calls
    }

    #[test]
    fn quiet_calls_beside_louder_ones_are_found() {
        let (x, starts) = recording(&[QUIET, QUIET, 0.05, 0.05, QUIET, 0.05, QUIET]);
        let calls = found(&x);
        assert_eq!(calls.len(), starts.len(), "{calls:#?}");
        for (i, (c, t)) in calls.iter().zip(&starts).enumerate() {
            assert_eq!(c.quiet, ![2, 3, 5].contains(&i), "{c:?}");
            assert_eq!(c.kind, CallKind::Bat);
            assert!((c.event.peak_freq_hz - 93_000.0).abs() < 400.0, "{c:?}");
            // These calls fade in and out: 15 of the 40 ms are at half power or more.
            assert!(
                (c.start_s - t).abs() < 0.015 && c.end_s - c.start_s > 0.012,
                "{c:?}"
            );
        }
    }

    #[test]
    fn quiet_calls_alone_are_not_found() {
        let (x, _) = recording(&[QUIET; 7]);
        assert!(!found(&x).iter().any(|c| c.quiet));
        // One louder call is not enough either: it can be another sound.
        let (x, _) = recording(&[QUIET, QUIET, 0.05, QUIET, QUIET]);
        assert!(!found(&x).iter().any(|c| c.quiet));
    }

    #[test]
    fn a_higher_threshold_leaves_them_out() {
        let (x, _) = recording(&[QUIET, 0.05, 0.05, QUIET, 0.05]);
        let params = CallScanParams {
            threshold_db: 20.0,
            ..Default::default()
        };
        let calls = scan_calls(&x, RATE, &params).calls;
        assert_eq!(calls.len(), 3, "{calls:#?}");
    }

    #[test]
    fn a_harmonic_is_no_call_of_its_own() {
        let (mut x, starts) = recording(&[0.05; 6]);
        // Louder calls at the harmonic's frequency, at other times.
        for t in &starts[..3] {
            let call = faded_chirp(RATE as f32, 46_500.0, 46_500.0, 0.05, at(0.03));
            add(&mut x, at(t + 0.06), &call);
        }
        let harmonic = faded_chirp(RATE as f32, 46_500.0, 46_500.0, QUIET, at(0.04));
        add(&mut x, at(starts[5]), &harmonic);
        assert!(!found(&x).iter().any(|c| c.quiet));
    }

    #[test]
    fn a_long_recording_has_them_in_every_piece() {
        let levels: Vec<f32> = (0..160)
            .map(|i| if i % 4 == 0 { 0.05 } else { QUIET })
            .collect();
        let (x, starts) = recording(&levels);
        let calls = detected_in(&x, RATE, &CallScanParams::default());
        let missed = starts.iter().filter(|t| {
            !calls
                .iter()
                .any(|c| c.start_s < **t + 0.02 && c.end_s > **t + 0.02)
        });
        assert!(missed.count() <= 2);
        assert!(calls.len() <= starts.len() + 2, "{}", calls.len());
    }
}
