//! Calls in clearly different frequency bands, such as those of two bats that
//! call at the same time, near 31 and 47 kHz.
//!
//! A group is not always a bat: some species, such as mastiff bats, call in
//! turn at two frequencies. So groups are named by their frequency.

use super::figures::CallFigures;
use super::sequence::{phases_of, Phase, Spread};

/// The width of one call in the histogram of frequencies, and of its bins, in
/// octaves. In a trial with 288 recordings that have calls, these numbers made
/// groups in 23: fewer calls, a smaller dip or quieter groups split single bats.
const BLUR_OCT: f32 = 0.05;
const BIN_OCT: f32 = 0.005;
/// Between two groups, the histogram falls below this share of the smaller one.
const MOST_BETWEEN: f32 = 0.25;
const LEAST_CALLS: usize = 10;
const LEAST_SHARE: f32 = 0.1;
/// A group this much quieter than the clearest one is of sounds that the
/// detector took for calls, or of a bat too far away to measure.
const MOST_FAINTER_DB: f64 = 12.0;
/// How near to 2 or 3 times the frequency of another group its harmonics are.
const HARMONIC_WITHIN: f64 = 0.06;
/// Calls that come this quickly change their frequency, in a feeding buzz and
/// just before it, and don't say what the groups are.
const QUICK_S: f64 = 0.02;

/// The groups of a row of calls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Groups {
    /// The group of each call, from 0 for the lowest. `None`: the call is not
    /// counted.
    pub of: Vec<Option<usize>>,
    /// How many there are: 1 when all calls are alike, 0 without calls.
    pub count: usize,
}

impl Groups {
    /// `calls` are in time order, and `counted` says which of them count.
    pub fn of(calls: &[CallFigures], counted: &[bool]) -> Self {
        let (at, own): (Vec<usize>, Vec<&CallFigures>) = calls
            .iter()
            .enumerate()
            .filter(|(i, _)| counted[*i])
            .unzip();
        let edges = edges(&own);
        let group = |hz: f32| edges.iter().filter(|e| hz > **e).count();
        let mut each: Vec<usize> = own.iter().map(|c| group(steady_hz(c))).collect();
        if !edges.is_empty() {
            keep_buzzes_whole(&own, &mut each);
        }
        let mut of = vec![None; calls.len()];
        for (i, g) in at.into_iter().zip(each) {
            of[i] = Some(g);
        }
        Self {
            of,
            count: if own.is_empty() { 0 } else { edges.len() + 1 },
        }
    }
}

/// The frequency that tells calls apart best: where the call is flattest.
pub fn steady_hz(c: &CallFigures) -> f32 {
    c.sweep.as_ref().map_or(c.peak_hz, |s| s.flattest.hz)
}

/// The frequency falls during a feeding buzz, which could put its end into a
/// lower group. All of it goes to the group of the last call before it.
fn keep_buzzes_whole(own: &[&CallFigures], each: &mut [usize]) {
    let phases = phases_of(own);
    for i in 1..own.len() {
        if phases[i] == Some(Phase::Buzz) && phases[i - 1].is_some() {
            each[i] = each[i - 1];
        }
    }
}

/// The frequencies between the groups, in Hz, from low to high.
fn edges(own: &[&CallFigures]) -> Vec<f32> {
    let is_quick = |i: usize| {
        let gap = |a: usize, b: usize| own[b].start_s - own[a].start_s < QUICK_S;
        (i > 0 && gap(i - 1, i)) || (i + 1 < own.len() && gap(i, i + 1))
    };
    let slow: Vec<&CallFigures> = (0..own.len())
        .filter(|&i| own[i].sweep.is_some() && steady_hz(own[i]) > 0.0 && !is_quick(i))
        .map(|i| own[i])
        .collect();
    if slow.len() < 2 * LEAST_CALLS {
        return Vec::new();
    }
    let octaves: Vec<f32> = slow.iter().map(|c| steady_hz(c).log2()).collect();
    let lowest = octaves.iter().copied().fold(f32::MAX, f32::min) - 4.0 * BLUR_OCT;
    let bin = |oct: f32| ((oct - lowest) / BIN_OCT) as usize;
    let density = density(&octaves, bin);

    let tops = separate_tops(&density);
    let dip = |a: usize, b: usize| {
        (a..=b)
            .min_by(|&x, &y| density[x].total_cmp(&density[y]))
            .unwrap_or(a)
    };
    let dips: Vec<usize> = tops.windows(2).map(|w| dip(w[0], w[1])).collect();
    let mut groups: Vec<(usize, Vec<&CallFigures>)> =
        tops.iter().map(|&top| (top, Vec::new())).collect();
    for (c, oct) in slow.iter().zip(&octaves) {
        groups[dips.iter().filter(|d| bin(*oct) > **d).count()]
            .1
            .push(c);
    }

    let least = LEAST_CALLS.max((LEAST_SHARE * slow.len() as f32).ceil() as usize);
    groups.retain(|(_, calls)| calls.len() >= least);
    let median = |calls: &[&CallFigures], of: fn(&CallFigures) -> f32| {
        Spread::of(calls.iter().map(|c| f64::from(of(c)))).map_or(0.0, |s| s.median)
    };
    let clear = |calls: &[&CallFigures]| median(calls, |c| c.over_noise_db);
    let clearest = groups.iter().map(|(_, c)| clear(c)).fold(0.0, f64::max);
    groups.retain(|(_, calls)| clear(calls) >= clearest - MOST_FAINTER_DB);

    // The largest first: a smaller group is the harmonics.
    groups.sort_by_key(|(_, calls)| std::cmp::Reverse(calls.len()));
    let mut kept: Vec<(usize, f64)> = Vec::new();
    for (top, calls) in &groups {
        let hz = median(calls, steady_hz);
        let is_harmonic = kept.iter().any(|(_, other)| {
            let ratio = hz.max(*other) / hz.min(*other);
            [2.0, 3.0]
                .iter()
                .any(|n| (ratio / n - 1.0).abs() < HARMONIC_WITHIN)
        });
        if !is_harmonic {
            kept.push((*top, hz));
        }
    }
    let mut tops: Vec<usize> = kept.into_iter().map(|(top, _)| top).collect();
    tops.sort_unstable();
    tops.windows(2)
        .map(|w| (lowest + (dip(w[0], w[1]) as f32 + 0.5) * BIN_OCT).exp2())
        .collect()
}

/// How many calls there are near each frequency.
fn density(octaves: &[f32], bin: impl Fn(f32) -> usize) -> Vec<f32> {
    let reach = (4.0 * BLUR_OCT / BIN_OCT) as usize;
    let most = octaves.iter().map(|o| bin(*o)).max().unwrap_or(0);
    let mut counts = vec![0.0f32; most + 1];
    for o in octaves {
        counts[bin(*o)] += 1.0;
    }
    let mut out = vec![0.0f32; most + 1 + reach];
    for (i, n) in counts.iter().enumerate().filter(|(_, n)| **n > 0.0) {
        for (k, d) in out
            .iter_mut()
            .enumerate()
            .take(i + reach + 1)
            .skip(i.saturating_sub(reach))
        {
            let away = (k as f32 - i as f32) * BIN_OCT / BLUR_OCT;
            *d += n * (-0.5 * away * away).exp();
        }
    }
    out
}

/// The tops of `density` with a deep enough dip between each two.
fn separate_tops(density: &[f32]) -> Vec<usize> {
    let mut tops: Vec<usize> = (1..density.len().saturating_sub(1))
        .filter(|&i| density[i] >= density[i - 1] && density[i] > density[i + 1])
        .collect();
    loop {
        // How high the density stays between each two.
        let between = tops.windows(2).enumerate().map(|(i, w)| {
            let low = density[w[0]..=w[1]]
                .iter()
                .copied()
                .fold(f32::MAX, f32::min);
            (i, low / density[w[0]].min(density[w[1]]))
        });
        match between.max_by(|a, b| a.1.total_cmp(&b.1)) {
            Some((i, share)) if share >= MOST_BETWEEN => {
                let lower = usize::from(density[tops[i]] >= density[tops[i + 1]]);
                tops.remove(i + lower);
            }
            _ => return tops,
        }
    }
}
