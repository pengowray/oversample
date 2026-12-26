//! The time and frequency scale of the pulse box. It is the same for all
//! pulses of a recording, so a pulse that looks longer or higher than the one
//! before is longer or higher, and nobody has to read the axis for each one.
//!
//! The user on 2026-12-24, when each pulse had a scale that fitted it: "a
//! constantly changing scale kinda is shit. no one's processing that while
//! watching it".

use crate::dsp::pulse_find::{matched_window_s, Pulse};
use std::collections::VecDeque;

/// What the picture of a pulse covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    /// Seconds from left to right.
    pub span_s: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
    /// Length of the FFT's window, seconds: the same for all pulses, or a
    /// short pulse would be drawn with other lines than a long one.
    pub window_s: f64,
    /// The user has chosen the span.
    pub by_user: bool,
}

/// Spans a picture can have, ms.
const SPANS_MS: [f64; 19] = [
    2.0, 3.0, 5.0, 7.5, 10.0, 15.0, 20.0, 30.0, 50.0, 75.0, 100.0, 150.0, 200.0, 300.0, 500.0,
    750.0, 1000.0, 1500.0, 2500.0,
];
/// The shortest span that is chosen without the user.
const LEAST_MS: f64 = 10.0;
/// Each pulse starts this share of the picture from its left edge...
const BEFORE: f64 = 0.2;
/// ...or further left, so that this share is free after its end.
const AFTER: f64 = 0.05;

/// The value that `share` of `values` are under.
fn quantile(mut values: Vec<f64>, share: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    values[((values.len() - 1) as f64 * share).round() as usize]
}

impl Scale {
    /// The scale that suits most of `pulses`. `top_hz` is the highest
    /// frequency the sound can have. `None` without pulses.
    pub fn of(pulses: &[Pulse], top_hz: f64) -> Option<Self> {
        if pulses.is_empty() {
            return None;
        }
        // Faint pulses are often bits of noise.
        let level = |p: &Pulse| f64::from(p.peak_db);
        let least = quantile(pulses.iter().map(level).collect(), 0.9) - 15.0;
        let clear: Vec<&Pulse> = pulses.iter().filter(|p| level(p) >= least).collect();
        let of =
            |f: fn(&Pulse) -> f64, share| quantile(clear.iter().map(|p| f(p)).collect(), share);
        let length_s = of(|p| p.end_s - p.start_s, 0.8);
        let need_ms = length_s * 1000.0 / (1.0 - BEFORE - AFTER);
        let span_s = SPANS_MS
            .into_iter()
            .find(|&s| s >= LEAST_MS && need_ms <= s)
            .unwrap_or(SPANS_MS[SPANS_MS.len() - 1])
            / 1000.0;
        let width_hz = of(|p| f64::from(p.hi_hz - p.lo_hz), 0.5);
        let (lo, hi) = (
            of(|p| f64::from(p.lo_hz), 0.15),
            of(|p| f64::from(p.hi_hz), 0.85),
        );
        Some(
            Self {
                span_s,
                lo_hz: lo,
                hi_hz: hi.max(lo),
                // Shorter than 2 px of a picture 300 px wide has no use.
                window_s: matched_window_s(length_s, width_hz).clamp(span_s / 150.0, span_s / 12.0),
                by_user: false,
            }
            .with_room(top_hz),
        )
    }

    /// The frequencies with room round them, on round numbers. From 0 for
    /// sounds that people hear: a low call can have most of its strength far
    /// under the part that stands out from the noise.
    fn with_room(self, top_hz: f64) -> Self {
        let (lo, hi) = (self.lo_hz, self.hi_hz);
        let audible = lo < 15_000.0;
        // A steady tone gets some room round it too.
        let least = if hi > 15_000.0 { 20_000.0 } else { 3_000.0 };
        let grow = (least - (hi - lo)).max(0.0) / 2.0;
        // The quieter ends of a call go beyond its range.
        let pad = (hi - lo) * 0.2 + grow;
        let step = if hi - lo + 2.0 * pad >= 20_000.0 {
            5_000.0
        } else {
            1_000.0
        };
        Self {
            lo_hz: if audible {
                0.0
            } else {
                (((lo - pad) / step).floor() * step).max(0.0)
            },
            hi_hz: (((hi + pad) / step).ceil() * step).min(top_hz.max(hi)),
            ..self
        }
    }

    /// The scale with the span `span_s`, which the user chose.
    pub fn at_span(self, span_s: f64) -> Self {
        Self {
            span_s,
            window_s: self.window_s.clamp(span_s / 150.0, span_s / 8.0),
            by_user: true,
            ..self
        }
    }

    /// The span one step closer in, or one step further out. The same span at
    /// the end of the steps.
    pub fn next_span_s(&self, closer: bool) -> f64 {
        let ms = self.span_s * 1000.0;
        let next = if closer {
            SPANS_MS.into_iter().rev().find(|&s| s < ms - 1e-6)
        } else {
            SPANS_MS.into_iter().find(|&s| s > ms + 1e-6)
        };
        next.unwrap_or(ms) / 1000.0
    }

    /// The scale with room also for the frequencies `lo` to `hi`, those of a
    /// drawn call.
    pub fn and_hz(self, (lo, hi): (f64, f64), top_hz: f64) -> Self {
        if lo >= self.lo_hz && hi <= self.hi_hz {
            return self;
        }
        let drawn = Self {
            lo_hz: lo,
            hi_hz: hi,
            ..self
        }
        .with_room(top_hz);
        Self {
            lo_hz: self.lo_hz.min(drawn.lo_hz),
            hi_hz: self.hi_hz.max(drawn.hi_hz),
            ..self
        }
    }

    /// The time at the picture's left edge. All pulses start at the same place
    /// in it. One that is too long for that starts further left, and of one
    /// longer than the picture only the end is in it. When the user has chosen
    /// the span, the start stays where it is.
    pub fn left_s(&self, start_s: f64, end_s: f64) -> f64 {
        let left = start_s - BEFORE * self.span_s;
        if self.by_user {
            return left;
        }
        left.max(end_s - (1.0 - AFTER) * self.span_s)
    }

    /// The pulse is whole in the picture, and not a speck in it.
    fn suits(&self, p: &Pulse) -> bool {
        let share = (p.end_s - p.start_s) / self.span_s;
        let range = self.hi_hz - self.lo_hz;
        let (lo, hi) = (f64::from(p.lo_hz), f64::from(p.hi_hz));
        // The least range of a scale, as in `with_room`.
        let least = if hi > 15_000.0 { 20_000.0 } else { 3_000.0 };
        (0.06..=1.0).contains(&share)
            && lo >= self.lo_hz - 0.05 * range
            && hi <= self.hi_hz + 0.05 * range
            && (self.lo_hz == 0.0 || (hi - lo).max(least) >= 0.2 * range)
    }
}

/// The scale is judged by this many pulses, those shown last...
const LATELY: usize = 12;
/// ...and changes when this many of them do not suit it. At half of them, a
/// recording with two kinds of sound would go back and forth between two
/// scales.
const TOO_MANY: usize = 10;
/// A scale chosen from fewer pulses than this can be that of a noise before the
/// first call. Until so many are known, it is chosen again at each pulse that
/// does not suit it.
pub const FEW: usize = 4;

/// The scale in use, and the pulses shown last. The scale changes only when
/// nearly all of these do not suit it: another kind of sound has come.
#[derive(Clone, Debug)]
pub struct Steady {
    scale: Scale,
    top_hz: f64,
    lately: VecDeque<Pulse>,
    /// The pulses so far, while there are fewer than [`FEW`]. Then empty.
    first: Vec<Pulse>,
}

impl Steady {
    /// Starts with the scale of `pulses`. `None` without pulses.
    pub fn new(pulses: &[Pulse], top_hz: f64) -> Option<Self> {
        Some(Self {
            scale: Scale::of(pulses, top_hz)?,
            top_hz,
            lately: VecDeque::new(),
            first: if pulses.len() < FEW {
                pulses.to_vec()
            } else {
                Vec::new()
            },
        })
    }

    pub fn scale(&self) -> Scale {
        self.scale
    }

    /// The scale to show `p` with. A sound that goes on is given again as it
    /// grows, with the same start, and counts once.
    pub fn next(&mut self, p: &Pulse) -> Scale {
        if self.lately.back().is_some_and(|l| l.start_s == p.start_s) {
            self.lately.pop_back();
        } else if self.lately.len() == LATELY {
            self.lately.pop_front();
        }
        self.lately.push_back(*p);
        self.learn(p);
        let scale = self.scale;
        let others: Vec<Pulse> = self
            .lately
            .iter()
            .filter(|p| !scale.suits(p))
            .copied()
            .collect();
        if others.len() >= TOO_MANY {
            self.scale = Scale::of(&others, self.top_hz).unwrap_or(scale);
        }
        self.scale
    }

    /// Chooses the scale again with `p`, while few pulses are known. Not while
    /// `p` goes on, or the scale would change at each step.
    fn learn(&mut self, p: &Pulse) {
        // Found again, a pulse can start a little earlier or later.
        const SAME_S: f64 = 0.004;
        if self.first.is_empty() || p.unfinished {
            return;
        }
        let same = |f: &&mut Pulse| (f.start_s - p.start_s).abs() < SAME_S;
        match self.first.iter_mut().find(same) {
            Some(same) => *same = *p,
            None => self.first.push(*p),
        }
        if !self.scale.suits(p) {
            self.scale = Scale::of(&self.first, self.top_hz).unwrap_or(self.scale);
        }
        if self.first.len() >= FEW {
            self.first.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOP: f64 = 192_000.0;

    fn pulse(length_ms: f64, lo_khz: f32, hi_khz: f32) -> Pulse {
        Pulse {
            start_s: 1.0,
            end_s: 1.0 + length_ms / 1000.0,
            lo_hz: lo_khz * 1000.0,
            hi_hz: hi_khz * 1000.0,
            peak_hz: (lo_khz + hi_khz) * 500.0,
            peak_db: 40.0,
            unfinished: false,
        }
    }

    #[test]
    fn one_scale_suits_most_pulses() {
        let calls = [
            pulse(4.0, 45.0, 70.0),
            pulse(5.0, 42.0, 80.0),
            pulse(6.0, 40.0, 75.0),
            pulse(5.5, 41.0, 78.0),
            // Noise of 200 ms among them.
            pulse(200.0, 1.0, 9.0),
        ];
        let s = Scale::of(&calls, TOP).expect("a scale");
        assert_eq!(s.span_s, 0.01);
        assert!(s.hi_hz >= 85_000.0 && s.hi_hz <= 100_000.0, "{s:?}");
        assert_eq!(Scale::of(&[], TOP), None);
    }

    #[test]
    fn faint_noise_does_not_choose_the_scale() {
        let noise = Pulse {
            peak_db: 13.0,
            ..pulse(90.0, 0.5, 6.0)
        };
        let mut found = vec![pulse(5.0, 40.0, 80.0); 4];
        found.extend([noise; 12]);
        assert_eq!(Scale::of(&found, TOP).expect("a scale").span_s, 0.01);
    }

    #[test]
    fn a_steady_tone_gets_room_round_it() {
        let s = Scale::of(&[pulse(50.0, 109.0, 110.0)], TOP).expect("a scale");
        assert!(s.hi_hz - s.lo_hz >= 20_000.0, "{s:?}");
        assert!(s.suits(&pulse(50.0, 109.0, 110.0)));
        let s = Scale::of(&[pulse(50.0, 0.5, 0.6)], TOP).expect("a scale");
        assert!(s.hi_hz >= 2_000.0, "{s:?}");
        assert_eq!(s.lo_hz, 0.0);
        // Nothing above what the recording can have.
        let s = Scale::of(&[pulse(50.0, 2.0, 20.0)], 22_050.0).expect("a scale");
        assert_eq!(s.hi_hz, 22_050.0);
    }

    #[test]
    fn the_scale_stays_until_nearly_all_pulses_are_of_another_kind() {
        let short = pulse(5.0, 40.0, 80.0);
        let long = pulse(120.0, 2.0, 8.0);
        let mut steady = Steady::new(&[short; 6], TOP).expect("a scale");
        let first = steady.scale();
        let at = |p: Pulse, i: i32| Pulse {
            start_s: f64::from(i),
            end_s: f64::from(i) + p.end_s - p.start_s,
            ..p
        };
        for i in 0..40 {
            let p = if i % 2 == 0 { long } else { short };
            assert_eq!(steady.next(&at(p, i)), first, "pulse {i}");
        }
        // One long sound, given again as it goes on.
        for _ in 0..20 {
            assert_eq!(steady.next(&at(long, 40)), first);
        }
        let after: Vec<Scale> = (41..53).map(|i| steady.next(&at(long, i))).collect();
        let last = after[11];
        assert!(last.suits(&long) && last != first, "{last:?}");
        // It went there in one step.
        let steps = after.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(steps, 1, "{after:?}");
    }

    #[test]
    fn noise_before_the_first_call_does_not_choose_the_scale_for_long() {
        let at = |p: Pulse, i: i32| Pulse {
            start_s: f64::from(i),
            end_s: f64::from(i) + p.end_s - p.start_s,
            ..p
        };
        let noise = Pulse {
            peak_db: 13.0,
            ..pulse(12.0, 1.0, 4.0)
        };
        let call = pulse(5.0, 40.0, 80.0);
        let mut steady = Steady::new(&[noise], TOP).expect("a scale");
        assert!(!steady.next(&at(noise, 1)).suits(&call));
        let first = steady.next(&at(call, 2));
        assert!(first.suits(&call), "{first:?}");
        for i in 3..12 {
            let p = if i % 3 == 0 { noise } else { call };
            assert_eq!(steady.next(&at(p, i)), first, "pulse {i}");
        }

        // A first sound that goes on: one change, when it has ended.
        let mut steady = Steady::new(&[noise], TOP).expect("a scale");
        let before = steady.scale();
        for ms in 1..10 {
            let going = Pulse {
                unfinished: true,
                ..pulse(f64::from(ms) * 100.0, 2.0, 7.0)
            };
            assert_eq!(steady.next(&at(going, 2)), before);
        }
        let long = pulse(1000.0, 2.0, 7.0);
        assert!(steady.next(&at(long, 2)).suits(&long));
    }

    #[test]
    fn every_pulse_starts_at_the_same_place() {
        let s = Scale::of(&[pulse(5.0, 40.0, 80.0)], TOP).expect("a scale");
        assert_eq!(s.span_s, 0.01);
        for length in [0.001, 0.004, 0.0075] {
            assert!((s.left_s(2.0, 2.0 + length) - 1.998).abs() < 1e-9);
        }
        // Longer than the picture: its end, with a little after it.
        assert!((s.left_s(2.0, 2.05) - 2.0405).abs() < 1e-9);
    }

    #[test]
    fn the_wheel_goes_through_the_spans_and_stops_at_the_ends() {
        let s = Scale::of(&[pulse(5.0, 40.0, 80.0)], TOP).expect("a scale");
        assert_eq!((s.next_span_s(true), s.next_span_s(false)), (0.0075, 0.015));
        for (closer, end) in [(true, 0.002), (false, 2.5)] {
            let mut at = s;
            for _ in 0..30 {
                at = s.at_span(at.next_span_s(closer));
                assert!(at.window_s <= at.span_s / 8.0 && at.by_user);
            }
            assert_eq!(at.span_s, end);
            assert_eq!((at.lo_hz, at.hi_hz), (s.lo_hz, s.hi_hz));
        }
    }

    #[test]
    fn a_drawn_call_outside_the_scale_makes_room_for_itself_only() {
        let s = Scale::of(&[pulse(5.0, 40.0, 80.0)], TOP).expect("a scale");
        assert_eq!(s.and_hz((45_000.0, 70_000.0), TOP), s);
        let wide = s.and_hz((20_000.0, 60_000.0), TOP);
        assert!(wide.lo_hz < 20_000.0 && wide.hi_hz == s.hi_hz, "{wide:?}");
    }
}
