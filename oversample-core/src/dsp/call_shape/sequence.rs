//! Figures of several calls together: the time between them, how much each
//! figure varies, and where a bat closes in on an insect.

use super::figures::CallFigures;

/// Two calls further apart than this have no interval between them: another
/// pass, or another bat.
const MOST_INTERVAL_S: f64 = 0.6;
/// The calls of a feeding buzz come at least this quickly, and are short.
const BUZZ_INTERVAL_S: f64 = 0.015;
const BUZZ_LENGTH_S: f64 = 0.004;
const BUZZ_CALLS: usize = 6;
/// Before a buzz a bat's calls come closer together. The interval has to
/// have been this much longer: insects and machines keep one pace.
const CLOSING_IN: f64 = 2.5;
/// How long before the buzz to look for that.
const BEFORE_S: f64 = 1.5;

/// The middle of a set of values, and the range of the middle half.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    pub median: f64,
    pub from: f64,
    pub to: f64,
}

impl Spread {
    pub fn of(values: impl IntoIterator<Item = f64>) -> Option<Self> {
        let mut v: Vec<f64> = values.into_iter().filter(|v| v.is_finite()).collect();
        if v.is_empty() {
            return None;
        }
        v.sort_by(f64::total_cmp);
        let at = |share: f64| {
            let x = share * (v.len() - 1) as f64;
            let k = x.floor() as usize;
            let next = v[(k + 1).min(v.len() - 1)];
            v[k] + (next - v[k]) * (x - k as f64)
        };
        Some(Self {
            median: at(0.5),
            from: at(0.25),
            to: at(0.75),
        })
    }
}

/// What a call is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The calls just before a feeding buzz, closer and closer together.
    Approach,
    Buzz,
}

/// The time from the start of the call before to the start of this one, for
/// each call, in seconds.
pub fn intervals(calls: &[CallFigures]) -> Vec<Option<f64>> {
    (0..calls.len())
        .map(|i| {
            let before = calls.get(i.checked_sub(1)?)?;
            let gap = calls[i].start_s - before.start_s;
            (gap > 0.0 && gap <= MOST_INTERVAL_S).then_some(gap)
        })
        .collect()
}

/// The share of the time with sound, over the calls that have an interval.
pub fn duty_cycle(calls: &[CallFigures]) -> Option<f64> {
    let (mut sound, mut time) = (0.0, 0.0);
    for (i, gap) in intervals(calls).into_iter().enumerate() {
        if let Some(gap) = gap {
            let c = &calls[i - 1];
            sound += (c.end_s - c.start_s).min(gap);
            time += gap;
        }
    }
    (time > 0.0).then(|| sound / time)
}

/// Which calls belong to a feeding buzz or the approach before it. `calls`
/// are in time order.
pub fn phases(calls: &[CallFigures]) -> Vec<Option<Phase>> {
    let gaps = intervals(calls);
    let mut out = vec![None; calls.len()];
    let quick = |i: usize| {
        gaps[i].is_some_and(|g| g <= BUZZ_INTERVAL_S)
            && calls[i].end_s - calls[i].start_s <= BUZZ_LENGTH_S
            && calls[i].sweep.is_some()
    };
    let mut i = 1;
    while i < calls.len() {
        if !quick(i) {
            i += 1;
            continue;
        }
        let first = i - 1;
        while i < calls.len() && quick(i) {
            i += 1;
        }
        if i - first < BUZZ_CALLS {
            continue;
        }
        let pace = Spread::of(gaps[first + 1..i].iter().flatten().copied())
            .map_or(BUZZ_INTERVAL_S, |s| s.median);
        // Back through calls whose interval gets longer.
        let mut a = first;
        let mut longest = 0.0f64;
        while a > 0 && calls[first].start_s - calls[a].start_s < BEFORE_S {
            let Some(gap) = gaps[a] else { break };
            // A missed call doubles one interval.
            if gap < longest * 0.6 {
                break;
            }
            longest = longest.max(gap);
            a -= 1;
        }
        if longest < pace * CLOSING_IN || first - a < 3 {
            continue;
        }
        for p in &mut out[a..first] {
            *p = Some(Phase::Approach);
        }
        for p in &mut out[first..i] {
            *p = Some(Phase::Buzz);
        }
    }
    out
}
