//! Power Spectral Density estimation using Welch's method.
//!
//! Computes averaged periodograms over overlapping Hann-windowed segments,
//! with peak detection and bandwidth analysis (-6 dB, -10 dB).

use crate::dsp::fft::{hann_window, plan_fft_forward};
use crate::measure::{self, Cut, Edges, Measure, NoPause, Pace, PieceSound, Pieces, Span};
use realfft::num_complex::Complex;
use std::sync::Arc;

/// Hann window power correction factor: sum of squared window values.
fn hann_power_sum(size: usize) -> f64 {
    let w = hann_window(size);
    w.iter().map(|&v| (v as f64) * (v as f64)).sum()
}

// ── Result types ────────────────────────────────────────────────────────────

/// Result of a PSD computation.
#[derive(Clone, Debug)]
pub struct PsdResult {
    /// Power spectral density in dB per bin (length = nfft/2 + 1).
    /// Bin 0 = DC, bin N = Nyquist.
    pub power_db: Vec<f64>,
    /// Frequency resolution in Hz per bin.
    pub freq_resolution: f64,
    /// Sample rate of the source audio.
    pub sample_rate: u32,
    /// NFFT size used.
    pub nfft: usize,
    /// Number of frames averaged.
    pub frame_count: usize,
    /// All detected peaks, sorted by power (strongest first).
    pub peaks: Vec<PsdPeak>,
    /// Optional frequency range used for peak detection (Hz).
    pub peak_freq_range: Option<(f64, f64)>,
}

/// Peak frequency and bandwidth analysis from a PSD.
#[derive(Clone, Debug)]
pub struct PsdPeak {
    /// Peak frequency in Hz.
    pub freq_hz: f64,
    /// Peak power in dB.
    pub power_db: f64,
    /// Bin index of the peak.
    pub bin_index: usize,
    /// -6 dB bandwidth: (low_hz, high_hz). None if the peak doesn't drop 6 dB.
    pub bw_6db: Option<(f64, f64)>,
    /// -10 dB bandwidth: (low_hz, high_hz). None if the peak doesn't drop 10 dB.
    pub bw_10db: Option<(f64, f64)>,
}

// ── Computation ─────────────────────────────────────────────────────────────

/// Frames a piece adds up between two pauses. A 16384-sample frame takes
/// about 0.3 ms in the browser.
const FRAMES_PER_REST: usize = 4;

/// Least samples in a piece. A multiple of every frame step, so frames have
/// the same places whether a sound is measured in pieces or in one.
const PIECE_LEN: u64 = 1 << 18;

/// Most pieces of a sound: 1024 of them are 8 MB at an FFT size of 4096.
const MOST_PIECES: u64 = 1024;

/// The power spectrum by Welch's method: the mean power of Hann-windowed
/// frames that overlap by half. The setting is the FFT size in samples, and
/// peaks are looked for in the range of [`Measure::Join`], in Hz.
pub struct Psd;

/// The frames of one piece, added up.
pub struct PsdSum {
    /// Power of each bin.
    power: Vec<f32>,
    /// What the sum is divided by for the power of a full frame: one for each
    /// frame, less for a frame that is only partly filled with sound.
    weight: f64,
    frames: usize,
}

impl Measure for Psd {
    const NAME: &'static str = "psd";
    type Settings = usize;
    type Join = Option<(f64, f64)>;
    type Piece = PsdSum;
    type Out = PsdResult;

    fn cut(&nfft: &usize, _rate: u32, total: u64) -> Cut {
        Cut {
            len: Cut::len_for(PIECE_LEN.max(nfft as u64), total, MOST_PIECES),
            lead: 0,
            // Up to where the last frame that starts in the piece ends.
            trail: nfft as u64,
            edges: Edges::Exact,
        }
    }

    async fn piece(&nfft: &usize, sound: &PieceSound<'_>, pace: &impl Pace) -> Option<PsdSum> {
        let samples = &sound.views[0];
        let window = hann_window(nfft);
        let full = hann_power_sum(nfft);
        let fft = plan_fft_forward(nfft);
        let mut input = fft.make_input_vec();
        let mut spectrum = fft.make_output_vec();
        let mut accum = vec![0.0f64; nfft / 2 + 1];
        let mut weight = 0.0;
        let mut frames = 0;
        let own = sound.span.len() as usize;
        let mut pos = 0;
        while pos < own && pos + nfft <= samples.len() {
            for (inp, (&s, &w)) in input.iter_mut().zip(samples[pos..].iter().zip(&window)) {
                *inp = s * w;
            }
            fft.process(&mut input, &mut spectrum).ok()?;
            add_power(&mut accum, &spectrum);
            weight += 1.0;
            frames += 1;
            pos += nfft / 2;
            if frames % FRAMES_PER_REST == 0 {
                pace.rest().await?;
            }
        }
        // A part shorter than a frame, such as a pulse: one window as long as
        // the part, with zeros after it.
        if frames == 0 && sound.alone && samples.len() >= 2 {
            let short = hann_window(samples.len());
            input.fill(0.0);
            for (inp, (&s, &w)) in input.iter_mut().zip(samples.iter().zip(&short)) {
                *inp = s * w;
            }
            fft.process(&mut input, &mut spectrum).ok()?;
            add_power(&mut accum, &spectrum);
            weight = hann_power_sum(samples.len()) / full;
            frames = 1;
        }
        Some(PsdSum {
            power: accum.iter().map(|&v| v as f32).collect(),
            weight,
            frames,
        })
    }

    fn bytes(piece: &PsdSum) -> usize {
        piece.power.len() * std::mem::size_of::<f32>()
    }

    fn join(
        &nfft: &usize,
        &peak_freq_range: &Option<(f64, f64)>,
        pieces: &Pieces<'_, PsdSum>,
    ) -> PsdResult {
        let sums = pieces.pieces.iter().map(|(_, p)| &**p);
        Psd::join_sums(nfft, peak_freq_range, pieces.rate, sums)
    }
}

impl Psd {
    /// The spectrum of the parts of a sound that `sums` are for.
    pub fn join_sums<'a>(
        nfft: usize,
        peak_freq_range: Option<(f64, f64)>,
        rate: u32,
        sums: impl Iterator<Item = &'a PsdSum>,
    ) -> PsdResult {
        let n_bins = nfft / 2 + 1;
        let mut accum = vec![0.0f64; n_bins];
        let mut weight = 0.0;
        let mut frame_count = 0;
        for p in sums {
            for (a, &v) in accum.iter_mut().zip(&p.power) {
                *a += f64::from(v);
            }
            weight += p.weight;
            frame_count += p.frames;
        }
        let norm = weight * hann_power_sum(nfft) * f64::from(rate);
        let power_db: Vec<f64> = accum
            .iter()
            .enumerate()
            .map(|(i, &sum)| {
                // One-sided: the bins between 0 and Nyquist count twice.
                let sides = if i > 0 && i < n_bins - 1 { 2.0 } else { 1.0 };
                let psd = sum * sides / norm;
                if psd > 0.0 {
                    10.0 * psd.log10()
                } else {
                    -200.0
                }
            })
            .collect();
        let freq_resolution = f64::from(rate) / nfft as f64;
        let peaks = find_peaks(&power_db, freq_resolution, peak_freq_range);
        PsdResult {
            power_db,
            freq_resolution,
            sample_rate: rate,
            nfft,
            frame_count,
            peaks,
            peak_freq_range,
        }
    }
}

fn add_power(accum: &mut [f64], spectrum: &[Complex<f32>]) {
    for (acc, c) in accum.iter_mut().zip(spectrum) {
        *acc += f64::from(c.re) * f64::from(c.re) + f64::from(c.im) * f64::from(c.im);
    }
}

/// The power spectrum of `samples` in one go. Peaks are looked for in
/// `peak_freq_range` (Hz).
pub fn compute_psd(
    samples: &[f32],
    sample_rate: u32,
    nfft: usize,
    peak_freq_range: Option<(f64, f64)>,
) -> PsdResult {
    let total = samples.len() as u64;
    let span = Span {
        start: 0,
        end: total,
        from: 0,
        to: total,
    };
    let views = [samples.to_vec()];
    let sound = PieceSound {
        rate: sample_rate,
        total,
        span,
        alone: true,
        views: &views,
    };
    let sum = measure::testing::finish(Psd::piece(&nfft, &sound, &NoPause));
    let pieces: Vec<_> = sum.into_iter().map(|p| (span, Arc::new(p))).collect();
    let pieces = Pieces {
        rate: sample_rate,
        total,
        start: 0,
        end: total,
        pieces: &pieces,
    };
    Psd::join(&nfft, &peak_freq_range, &pieces)
}

/// Async version that yields periodically via a caller-supplied future.
///
/// `yield_now` is called every 64 frames to let the caller yield to the browser
/// (or do nothing in non-wasm contexts). `is_cancelled` is checked after each
/// yield; return `true` to abort early.
pub async fn compute_psd_async<F, Fut>(
    samples: &[f32],
    sample_rate: u32,
    nfft: usize,
    peak_freq_range: Option<(f64, f64)>,
    yield_now: F,
    is_cancelled: &dyn Fn() -> bool,
) -> Option<PsdResult>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let n_bins = nfft / 2 + 1;
    let hop = nfft / 2;
    let window = hann_window(nfft);
    let power_norm = hann_power_sum(nfft) * sample_rate as f64;

    let fft = plan_fft_forward(nfft);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();

    let mut accum = vec![0.0f64; n_bins];
    let mut frame_count = 0usize;

    let yield_interval = 64;
    let mut pos = 0usize;
    while pos + nfft <= samples.len() {
        let frame = &samples[pos..pos + nfft];

        for (inp, (&s, &w)) in input.iter_mut().zip(frame.iter().zip(window.iter())) {
            *inp = s * w;
        }
        fft.process(&mut input, &mut spectrum).expect("FFT failed");

        for (acc, c) in accum.iter_mut().zip(spectrum.iter()) {
            *acc += (c.re as f64) * (c.re as f64) + (c.im as f64) * (c.im as f64);
        }

        frame_count += 1;
        pos += hop;

        if frame_count.is_multiple_of(yield_interval) {
            yield_now().await;

            if is_cancelled() {
                return None;
            }
        }
    }

    let power_db: Vec<f64> = if frame_count > 0 {
        accum
            .iter()
            .enumerate()
            .map(|(i, &sum)| {
                let mut psd = sum / (frame_count as f64 * power_norm);
                if i > 0 && i < n_bins - 1 {
                    psd *= 2.0;
                }
                if psd > 0.0 {
                    10.0 * psd.log10()
                } else {
                    -200.0
                }
            })
            .collect()
    } else {
        vec![-200.0; n_bins]
    };

    let freq_resolution = sample_rate as f64 / nfft as f64;
    let peaks = find_peaks(&power_db, freq_resolution, peak_freq_range);

    Some(PsdResult {
        power_db,
        freq_resolution,
        sample_rate,
        nfft,
        frame_count,
        peaks,
        peak_freq_range,
    })
}

// ── Peak detection ──────────────────────────────────────────────────────────

/// Maximum number of peaks to return.
const MAX_PEAKS: usize = 8;

/// Minimum prominence (dB) a local maximum must have relative to the valleys
/// on either side to be counted as a peak.
const MIN_PROMINENCE_DB: f64 = 3.0;

/// Find all significant local maxima in the PSD, sorted by power (strongest first).
/// If `freq_range` is Some, only bins within that Hz range are considered for peaks.
fn find_peaks(
    power_db: &[f64],
    freq_resolution: f64,
    freq_range: Option<(f64, f64)>,
) -> Vec<PsdPeak> {
    if power_db.len() < 3 {
        return Vec::new();
    }

    let n = power_db.len();

    // Compute bin range from frequency range
    let (min_bin, max_bin) = if let Some((lo, hi)) = freq_range {
        let lo_bin = ((lo / freq_resolution).floor() as usize).max(2);
        let hi_bin = ((hi / freq_resolution).ceil() as usize).min(n - 2);
        (lo_bin, hi_bin)
    } else {
        (2, n - 2)
    };

    // Find local maxima (bins where power[i] > both neighbours)
    let mut candidates: Vec<(usize, f64)> = Vec::new();
    for i in min_bin..=max_bin {
        if power_db[i] > power_db[i - 1] && power_db[i] >= power_db[i + 1] {
            candidates.push((i, power_db[i]));
        }
    }

    if candidates.is_empty() {
        // Fallback: global max within range
        let (peak_bin, &peak_power) = power_db[min_bin..=max_bin]
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, v)| (i + min_bin, v))
            .unwrap_or((0, &-200.0));
        if peak_bin > 0 {
            candidates.push((peak_bin, peak_power));
        }
    }

    // Filter by prominence: for each candidate, walk left and right to find
    // the lowest valley before reaching a higher peak.
    let mut peaks: Vec<(usize, f64, f64)> = Vec::new(); // (bin, power, prominence)
    for &(bin, power) in &candidates {
        // Walk left to find minimum before a higher peak
        let mut left_min = power;
        for j in (1..bin).rev() {
            left_min = left_min.min(power_db[j]);
            if power_db[j] > power {
                break;
            }
        }
        // Walk right
        let mut right_min = power;
        for &val in &power_db[(bin + 1)..n] {
            right_min = right_min.min(val);
            if val > power {
                break;
            }
        }
        let prominence = power - left_min.max(right_min);
        if prominence >= MIN_PROMINENCE_DB {
            peaks.push((bin, power, prominence));
        }
    }

    // If no peaks passed prominence filter, use the single strongest candidate
    if peaks.is_empty() {
        if let Some(&(bin, power)) = candidates
            .iter()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
        {
            peaks.push((bin, power, 0.0));
        }
    }

    // Sort by power descending, take top MAX_PEAKS
    peaks.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    peaks.truncate(MAX_PEAKS);

    peaks
        .iter()
        .filter_map(|&(bin, ..)| peak_at(power_db, bin, freq_resolution))
        .collect()
}

/// The peak at `bin` of a spectrum, with its bandwidths: also for a point that
/// [`compute_psd`] does not list as a peak. None when `bin` is outside the
/// spectrum.
pub fn peak_at(power_db: &[f64], bin: usize, freq_resolution: f64) -> Option<PsdPeak> {
    let power = *power_db.get(bin)?;
    Some(PsdPeak {
        freq_hz: bin as f64 * freq_resolution,
        power_db: power,
        bin_index: bin,
        bw_6db: find_bandwidth(power_db, bin, power, 6.0, freq_resolution),
        bw_10db: find_bandwidth(power_db, bin, power, 10.0, freq_resolution),
    })
}

/// The frequencies around `peak` that belong to it rather than to its
/// neighbours, in Hz: its -10 dB range, or its -6 dB range where the level
/// does not drop by 10 dB, or a third of an octave. A side that has a louder
/// point in it ends at the lowest level before that point: the -10 dB range
/// of a small peak beside a large one covers both.
pub fn range_around(power_db: &[f64], peak: &PsdPeak, freq_resolution: f64) -> (f64, f64) {
    let sixth = 2f64.powf(1.0 / 6.0);
    let (lo, hi) = peak
        .bw_10db
        .or(peak.bw_6db)
        .unwrap_or((peak.freq_hz / sixth, peak.freq_hz * sixth));
    // The lowest level between the peak and the first louder point, if there
    // is a louder point `inside` the range.
    let valley = |bins: &mut dyn Iterator<Item = usize>, inside: &dyn Fn(f64) -> bool| {
        let mut lowest = (peak.bin_index, peak.power_db);
        for bin in bins {
            let level = power_db[bin];
            if !inside(bin as f64 * freq_resolution) {
                return None;
            }
            if level > peak.power_db {
                return Some(lowest.0 as f64 * freq_resolution);
            }
            if level < lowest.1 {
                lowest = (bin, level);
            }
        }
        None
    };
    let below = valley(&mut (1..peak.bin_index).rev(), &|hz| hz >= lo);
    let above = valley(&mut (peak.bin_index + 1..power_db.len()), &|hz| hz <= hi);
    (below.unwrap_or(lo), above.unwrap_or(hi))
}

/// Find bandwidth at `drop_db` below peak using linear interpolation.
fn find_bandwidth(
    power_db: &[f64],
    peak_bin: usize,
    peak_power: f64,
    drop_db: f64,
    freq_resolution: f64,
) -> Option<(f64, f64)> {
    let threshold = peak_power - drop_db;

    // Walk left from peak
    let low_freq = {
        let mut low_bin = None;
        for i in (1..peak_bin).rev() {
            if power_db[i] < threshold {
                // Interpolate between bin i and i+1
                let frac = if (power_db[i + 1] - power_db[i]).abs() > 1e-12 {
                    (threshold - power_db[i]) / (power_db[i + 1] - power_db[i])
                } else {
                    0.5
                };
                low_bin = Some((i as f64 + frac) * freq_resolution);
                break;
            }
        }
        low_bin
    };

    // Walk right from peak
    let high_freq = {
        let mut high_bin = None;
        for i in (peak_bin + 1)..power_db.len() {
            if power_db[i] < threshold {
                // Interpolate between bin i-1 and i
                let frac = if (power_db[i - 1] - power_db[i]).abs() > 1e-12 {
                    (threshold - power_db[i - 1]) / (power_db[i] - power_db[i - 1])
                } else {
                    0.5
                };
                high_bin = Some(((i - 1) as f64 + frac) * freq_resolution);
                break;
            }
        }
        high_bin
    };

    match (low_freq, high_freq) {
        (Some(lo), Some(hi)) => Some((lo, hi)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wave(freq_hz: f64, sample_rate: u32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                (2.0 * std::f64::consts::PI * freq_hz * (i as f64) / sample_rate as f64).sin()
                    as f32
            })
            .collect()
    }

    #[test]
    fn peak_landed_on_pure_tone() {
        let sr = 48_000u32;
        let nfft = 4096;
        let tone_hz = 4_000.0;
        let samples = sine_wave(tone_hz, sr, sr as usize); // 1 second
        let result = compute_psd(&samples, sr, nfft, None);

        assert_eq!(result.power_db.len(), nfft / 2 + 1);
        assert_eq!(result.sample_rate, sr);
        assert_eq!(result.nfft, nfft);
        assert!(result.frame_count > 0);
        assert!(
            !result.peaks.is_empty(),
            "expected at least one detected peak"
        );

        // The strongest peak should be within one bin of the true tone frequency.
        let top = &result.peaks[0];
        let bin_hz = sr as f64 / nfft as f64;
        assert!(
            (top.freq_hz - tone_hz).abs() < bin_hz,
            "expected peak near {tone_hz} Hz, got {} Hz (bin width {})",
            top.freq_hz,
            bin_hz,
        );
    }

    /// A spectrum of 100 Hz bins at -80 dB with triangles on it: (bin of the
    /// top, its level, dB lost per bin).
    fn spectrum(tops: &[(usize, f64, f64)]) -> Vec<f64> {
        (0..200)
            .map(|bin| {
                tops.iter()
                    .map(|&(top, level, slope)| level - usize::abs_diff(bin, top) as f64 * slope)
                    .fold(-80.0f64, f64::max)
            })
            .collect()
    }

    #[test]
    fn the_range_around_a_peak_is_its_10_db_range() {
        let p = spectrum(&[(50, -20.0, 2.0)]);
        let peak = peak_at(&p, 50, 100.0).unwrap();
        assert_eq!(range_around(&p, &peak, 100.0), peak.bw_10db.unwrap());
        assert_eq!(peak.bw_10db, Some((4_500.0, 5_500.0)));
        // A point that is not in the spectrum.
        assert!(peak_at(&p, 200, 100.0).is_none());
    }

    #[test]
    fn the_range_around_a_small_peak_ends_before_a_louder_one() {
        // The small peak at 5 kHz is 4 dB over the valley at 5.8 kHz, so its
        // -10 dB range runs over the large one at 8 kHz.
        let p = spectrum(&[(50, -30.0, 0.5), (80, -20.0, 0.636)]);
        let peak = peak_at(&p, 50, 100.0).unwrap();
        assert!(peak.bw_10db.unwrap().1 > 8_000.0);
        let (lo, hi) = range_around(&p, &peak, 100.0);
        assert_eq!(lo, peak.bw_10db.unwrap().0);
        assert!((5_500.0..6_500.0).contains(&hi), "{hi}");
    }

    #[test]
    fn a_peak_that_never_drops_gets_the_6_db_range_or_a_third_of_an_octave() {
        // 8 dB down on the left, to the end of the spectrum.
        let p: Vec<f64> = (0..200)
            .map(|bin: usize| match bin {
                0..50 => -38.0,
                50 => -30.0,
                _ => -80.0,
            })
            .collect();
        let peak = peak_at(&p, 50, 100.0).unwrap();
        assert_eq!(peak.bw_10db, None);
        assert_eq!(range_around(&p, &peak, 100.0), peak.bw_6db.unwrap());
        // 3 dB down: no bandwidth at all.
        let p: Vec<f64> = (0..200)
            .map(|bin| if bin == 50 { -30.0 } else { -33.0 })
            .collect();
        let peak = peak_at(&p, 50, 100.0).unwrap();
        let (lo, hi) = range_around(&p, &peak, 100.0);
        assert!((hi / lo - 2f64.powf(1.0 / 3.0)).abs() < 1e-9);
        assert!(lo < 5_000.0 && hi > 5_000.0);
    }

    #[test]
    fn a_part_shorter_than_a_frame_has_the_level_of_its_sound() {
        let sr = 384_000;
        // In the middle of a bin.
        let samples = sine_wave(427.0 * 93.75, sr, sr as usize);
        let long = compute_psd(&samples, sr, 4096, None);
        // A pulse of 5 ms.
        let short = compute_psd(&samples[..1920], sr, 4096, None);
        assert_eq!(short.frame_count, 1);
        let (l, s) = (&long.peaks[0], &short.peaks[0]);
        assert!((s.freq_hz - l.freq_hz).abs() < 100.0);
        // Its line is wider, by the ratio of the window lengths.
        let wider = 10.0 * (4096.0f64 / 1920.0).log10();
        assert!((s.power_db + wider - l.power_db).abs() < 0.2, "{s:?} {l:?}");
        assert_eq!(compute_psd(&[], sr, 1024, None).frame_count, 0);
    }

    #[test]
    fn pieces_give_the_same_as_the_whole() {
        use crate::measure::testing::{run, run_in_one};
        let sr = 48_000;
        // Longer than two pieces, and not steady.
        let samples: Vec<f32> = (0..700_001u32)
            .map(|i| {
                let t = f64::from(i) / 48_000.0;
                ((t * t * 9_000.0).sin() * 0.3) as f32
                    + (i.wrapping_mul(2_654_435_761) >> 20) as f32 / 40_960.0
            })
            .collect();
        let views = [samples];
        for nfft in [256, 4096] {
            for part in [(0, 700_001), (262_144, 600_000), (300_000, 310_000)] {
                let a = run::<Psd>(&nfft, &None, &views, sr, part);
                let b = run_in_one::<Psd>(&nfft, &None, &views, sr, part);
                assert_eq!(a.frame_count, b.frame_count, "{nfft} {part:?}");
                for (x, y) in a.power_db.iter().zip(&b.power_db) {
                    assert!((x - y).abs() < 1e-4, "{nfft} {part:?}: {x} {y}");
                }
            }
        }
    }

    #[test]
    fn peak_search_respects_freq_range() {
        let sr = 48_000u32;
        let nfft = 4096;
        // Mix of 4 kHz and 12 kHz tones at equal amplitude.
        let s4: Vec<f32> = sine_wave(4_000.0, sr, sr as usize);
        let s12: Vec<f32> = sine_wave(12_000.0, sr, sr as usize);
        let samples: Vec<f32> = s4
            .iter()
            .zip(s12.iter())
            .map(|(a, b)| (a + b) * 0.5)
            .collect();

        // Restrict to 10-14 kHz — the 12 kHz tone should dominate the peak list.
        let result = compute_psd(&samples, sr, nfft, Some((10_000.0, 14_000.0)));
        let top = result.peaks.first().expect("peak in 10-14 kHz band");
        assert!(top.freq_hz > 10_000.0 && top.freq_hz < 14_000.0);
    }
}
