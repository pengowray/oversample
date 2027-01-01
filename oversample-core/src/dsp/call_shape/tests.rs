use super::*;
use crate::dsp::pulse_find::PulseBand;
use crate::measure::testing::{run, run_in_one};
use std::f64::consts::TAU;

const RATE: u32 = 256_000;
const BAND: PulseBand = PulseBand {
    lo_hz: 12_000.0,
    hi_hz: 125_000.0,
};

/// Noise that is the same each time.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64 - 0.5
    }
}

fn quiet(secs: f64, noise: f64) -> Vec<f32> {
    let mut n = Noise(0x9E37_79B9_7F4A_7C15);
    (0..(secs * f64::from(RATE)) as usize)
        .map(|_| (n.next() * noise) as f32)
        .collect()
}

/// Adds a call of `ms` at `at_s` whose frequency at the share `u` of its
/// length is `hz(u)`, with sine-squared ends of 0.2 ms, and `parts` as the
/// size of each harmonic.
fn add(x: &mut [f32], at_s: f64, ms: f64, size: f64, parts: &[f64], hz: impl Fn(f64) -> f64) {
    let rate = f64::from(RATE);
    let n = (ms / 1000.0 * rate) as usize;
    let ends = (0.0002 * rate).min(n as f64 / 4.0);
    let first = (at_s * rate) as usize;
    let mut phase = 0.0;
    for i in 0..n {
        phase += TAU * hz(i as f64 / n as f64) / rate;
        let edge = (i.min(n - i) as f64 / ends).min(1.0);
        let level = size * (edge * TAU / 4.0).sin().powi(2);
        for (k, part) in parts.iter().enumerate() {
            x[first + i] += (level * part * (phase * (k + 1) as f64).sin()) as f32;
        }
    }
}

fn only(x: Vec<f32>) -> CallFigures {
    let calls = calls_in(x, RATE, BAND);
    assert_eq!(calls.len(), 1, "{calls:#?}");
    calls.into_iter().next().unwrap()
}

fn near(what: &str, is: f64, should: f64, by: f64) {
    assert!((is - should).abs() <= by, "{what}: {is}, not {should}");
}

fn exp(from: f64, to: f64, bend: f64) -> impl Fn(f64) -> f64 {
    move |u| to + (from - to) * ((-bend * u).exp() - (-bend).exp()) / (1.0 - (-bend).exp())
}

#[test]
fn a_steep_sweep_is_fm_with_its_own_figures() {
    let mut x = quiet(0.5, 0.002);
    add(&mut x, 0.2, 3.0, 0.3, &[1.0], |u| 90_000.0 - 55_000.0 * u);
    let c = only(x);
    let s = c.sweep.as_ref().unwrap();
    assert_eq!(c.shape, Shape::Fm);
    near("length", c.length_ms(), 3.0, 0.25);
    near("start", s.start_hz.into(), 90_000.0, 2_500.0);
    near("end", s.end_hz.into(), 35_000.0, 2_500.0);
    near("rate", s.rate.into(), -55.0 / 3.0, 2.5);
    assert_eq!(s.knee, None);
    near("start time", c.start_s, 0.2, 0.0002);
}

#[test]
fn a_sweep_that_turns_flat_is_fm_qcf_with_a_knee() {
    let mut x = quiet(0.5, 0.002);
    add(&mut x, 0.2, 6.0, 0.3, &[1.0], exp(80_000.0, 45_000.0, 6.0));
    let c = only(x);
    let s = c.sweep.as_ref().unwrap();
    assert_eq!(c.shape, Shape::FmQcf);
    near("length", c.length_ms(), 6.0, 0.3);
    near("flattest", s.flattest.hz.into(), 45_000.0, 600.0);
    near("peak", c.peak_hz.into(), 45_000.0, 800.0);
    let knee = s.knee.unwrap();
    assert!((0.0008..0.003).contains(&knee.at_s), "{knee:?}");
}

#[test]
fn a_noctule_like_call_is_qcf() {
    let mut x = quiet(0.5, 0.002);
    add(&mut x, 0.2, 18.0, 0.3, &[1.0], |u| 21_000.0 - 2_000.0 * u);
    let c = only(x);
    assert_eq!(c.shape, Shape::Qcf);
    near("length", c.length_ms(), 18.0, 0.5);
}

#[test]
fn a_horseshoe_call_is_cf_fm_and_its_second_harmonic() {
    let mut x = quiet(0.6, 0.002);
    let hz = |u: f64| {
        if u < 0.95 {
            41_000.0
        } else {
            41_000.0 - 8_000.0 * (u - 0.95) / 0.05
        }
    };
    add(&mut x, 0.2, 45.0, 0.3, &[0.1, 1.0], hz);
    let c = only(x);
    let s = c.sweep.as_ref().unwrap();
    assert_eq!(c.shape, Shape::CfFm);
    near("length", c.length_ms(), 45.0, 1.0);
    near("peak", c.peak_hz.into(), 82_000.0, 300.0);
    assert_eq!(s.harmonic, Some(2));
    near("the first", s.harmonics[0].db.into(), -20.0, 1.5);
}

#[test]
fn a_leaf_nosed_call_is_cf_fm() {
    let mut x = quiet(0.5, 0.002);
    let hz = |u: f64| {
        if u < 0.6 {
            60_000.0
        } else {
            60_000.0 - 15_000.0 * (u - 0.6) / 0.4
        }
    };
    add(&mut x, 0.2, 7.0, 0.3, &[0.1, 1.0], hz);
    let c = only(x);
    assert_eq!(c.shape, Shape::CfFm);
    near("peak", c.peak_hz.into(), 120_000.0, 600.0);
}

#[test]
fn a_call_that_ends_under_the_band_is_followed() {
    let mut x = quiet(0.5, 0.002);
    add(&mut x, 0.2, 20.0, 0.3, &[1.0, 0.5, 0.5], |u| {
        16_000.0 - 5_500.0 * u
    });
    let c = only(x);
    near("end", c.sweep.unwrap().end_hz.into(), 10_500.0, 400.0);
}

#[test]
fn a_harmonic_that_is_louder_for_a_while_is_not_followed() {
    let mut x = quiet(0.6, 0.001);
    let hz = |u: f64| 55_000.0 - 15_000.0 * u;
    add(&mut x, 0.2, 5.0, 0.3, &[1.0], hz);
    // The second one alone, for a ms in the middle, twice as strong.
    add(&mut x, 0.202, 1.0, 0.6, &[1.0], |u| 2.0 * hz(0.4 + 0.2 * u));
    let c = only(x);
    assert!(c.hi_hz < 60_000.0, "{c:#?}");
    near("length", c.length_ms(), 5.0, 0.4);
}

#[test]
fn a_click_has_no_sweep() {
    let mut x = quiet(0.5, 0.002);
    let at = (0.2 * f64::from(RATE)) as usize;
    for i in 0..40 {
        let t = i as f64 / f64::from(RATE);
        x[at + i] += (0.5 * (-t / 0.000_03).exp() * (TAU * 35_000.0 * t).sin()) as f32;
    }
    let c = only(x);
    assert_eq!(c.shape, Shape::Click);
    assert!(c.sweep.is_none());
    assert!(c.length_ms() < 0.3, "{c:?}");
    near("peak", c.peak_hz.into(), 35_000.0, 4_000.0);
}

#[test]
fn a_short_sweep_is_no_click() {
    let mut x = quiet(0.5, 0.002);
    add(&mut x, 0.2, 1.0, 0.3, &[1.0], |u| 80_000.0 - 40_000.0 * u);
    assert_eq!(only(x).shape, Shape::Fm);
}

#[test]
fn an_upsweep_and_a_turning_call_have_their_names() {
    let mut x = quiet(0.8, 0.002);
    add(&mut x, 0.2, 10.0, 0.3, &[1.0], |u| 20_000.0 + 15_000.0 * u);
    add(&mut x, 0.5, 10.0, 0.3, &[1.0], |u| {
        20_000.0 + 15_000.0 * (u * TAU / 2.0).sin()
    });
    let shapes: Vec<Shape> = calls_in(x, RATE, BAND).iter().map(|c| c.shape).collect();
    assert_eq!(shapes, [Shape::Upsweep, Shape::Turns]);
}

#[test]
fn a_faint_call_says_that_noise_hides_its_ends() {
    let mut loud = quiet(0.5, 0.02);
    let mut faint = loud.clone();
    let hz = |u: f64| 60_000.0 - 20_000.0 * u;
    add(&mut loud, 0.2, 5.0, 0.5, &[1.0], hz);
    add(&mut faint, 0.2, 5.0, 0.012, &[1.0], hz);
    assert!(!only(loud).ends_in_noise);
    assert!(only(faint).ends_in_noise);
}

#[test]
fn pieces_give_what_the_whole_gives() {
    let mut x = quiet(3.0, 0.002);
    for i in 0..25 {
        add(
            &mut x,
            0.05 + 0.115 * i as f64,
            4.0,
            0.3,
            &[1.0],
            exp(70_000.0, 40_000.0, 4.0),
        );
    }
    let (whole, views) = ((0, x.len() as u64), [x]);
    let a = run::<CallsOfPart>(&BAND, &Which::default(), &views, RATE, whole).calls;
    let b = run_in_one::<CallsOfPart>(&BAND, &Which::default(), &views, RATE, whole).calls;
    assert_eq!((a.len(), b.len()), (25, 25));
    for (a, b) in a.iter().zip(&b) {
        near("start", a.start_s, b.start_s, 0.000_1);
        near("peak", a.peak_hz.into(), b.peak_hz.into(), 300.0);
        assert_eq!(a.shape, b.shape);
    }
    // Only those in the part, and in the frequencies asked for.
    let part = (RATE as u64, 2 * RATE as u64);
    let some = run::<CallsOfPart>(&BAND, &Which::default(), &views, RATE, part).calls;
    assert!((8..=10).contains(&some.len()), "{}", some.len());
    let none = run::<CallsOfPart>(
        &BAND,
        &Which {
            within: Some((90e3, 99e3)),
            faint: true,
        },
        &views,
        RATE,
        part,
    );
    assert!(none.calls.is_empty());
}

#[test]
fn a_marked_sound_is_measured_though_it_is_alone() {
    let mut x = quiet(0.02, 0.002);
    add(&mut x, 0.005, 6.0, 0.3, &[1.0], |u| 60_000.0 - 20_000.0 * u);
    let whole = (0, x.len() as u64);
    let c = run::<MarkedSound>(&BAND, &(), &[x], RATE, whole).unwrap();
    near("length", c.length_ms(), 6.0, 0.4);
    assert_eq!(c.shape, Shape::Fm);
}

#[test]
fn silence_has_no_calls() {
    let x = vec![0.0f32; RATE as usize / 2];
    let whole = (0, x.len() as u64);
    assert!(calls_in(x.clone(), RATE, BAND).is_empty());
    assert_eq!(run::<MarkedSound>(&BAND, &(), &[x], RATE, whole), None);
}

mod in_sequence {
    use super::super::sequence::{duty_cycle, intervals, phases, Phase, Spread};
    use super::*;

    fn at(times: &[f64], ms: f64) -> Vec<CallFigures> {
        let mut x = quiet(0.5, 0.002);
        add(&mut x, 0.2, ms, 0.3, &[1.0], |u| 70_000.0 - 30_000.0 * u);
        let one = only(x);
        times
            .iter()
            .map(|&t| CallFigures {
                start_s: t,
                end_s: t + ms / 1000.0,
                ..one.clone()
            })
            .collect()
    }

    #[test]
    fn a_buzz_needs_calls_that_close_in() {
        let mut t = 0.0;
        let mut times = vec![0.0];
        let gaps = [0.1, 0.1, 0.09, 0.07, 0.05, 0.035, 0.025, 0.018];
        for g in gaps.into_iter().chain([0.007; 12]) {
            t += g;
            times.push(t);
        }
        let found = phases(&at(&times, 2.0));
        assert_eq!(found[found.len() - 1], Some(Phase::Buzz));
        assert_eq!(found[7], Some(Phase::Approach));
        assert_eq!(
            found.iter().filter(|p| **p == Some(Phase::Buzz)).count(),
            13
        );
        // An insect keeps its pace.
        let steady: Vec<f64> = (0..40).map(|i| i as f64 * 0.01).collect();
        assert!(phases(&at(&steady, 2.0)).iter().all(Option::is_none));
    }

    #[test]
    fn intervals_leave_out_the_gap_between_two_passes() {
        let calls = at(&[0.0, 0.1, 0.2, 5.0, 5.1], 5.0);
        let gaps: Vec<f64> = intervals(&calls).into_iter().flatten().collect();
        assert_eq!(gaps.len(), 3);
        near("interval", Spread::of(gaps).unwrap().median, 0.1, 1e-9);
        near("duty", duty_cycle(&calls).unwrap(), 0.05, 1e-6);
    }
}

#[test]
fn a_faint_sound_is_counted_and_only_listed_when_wanted() {
    let mut x = quiet(0.5, 0.002);
    add(&mut x, 0.2, 5.0, 0.3, &[1.0], |u| 60_000.0 - 20_000.0 * u);
    let total = x.len() as u64;
    let clear = calls_in(x, RATE, BAND).remove(0);
    let faint = CallFigures {
        over_noise_db: FAINT_DB - 1.0,
        ..clear.clone()
    };
    let span = CallsOfPart::cut(&BAND, RATE, total).plan(0, total, total)[0];
    let pieces = [(span, std::sync::Arc::new(vec![clear, faint]))];
    let get = |faint| {
        let which = Which {
            within: None,
            faint,
        };
        let pieces = Pieces {
            rate: RATE,
            total,
            start: 0,
            end: total,
            pieces: &pieces,
        };
        let found = CallsOfPart::join(&BAND, &which, &pieces);
        (found.calls.len(), found.faint)
    };
    assert_eq!((get(false), get(true)), ((1, 1), (2, 1)));
}

#[test]
fn a_call_ends_where_its_echoes_overlap() {
    let mut x = quiet(0.4, 0.001);
    // Down to a flat part, 8 ms.
    let call = || |u: f64| 26_000.0 + 24_000.0 * (-8.0 * u).exp();
    add(&mut x, 0.2, 8.0, 0.3, &[1.0], call());
    let alone = calls_in(x.clone(), RATE, BAND);
    // Many echoes, from 5 ms after the call's start.
    for i in 0..9 {
        let after = 0.005 + 0.0023 * f64::from(i);
        let level = 0.1 * 0.8f64.powi(i);
        add(&mut x, 0.2 + after, 8.0, level, &[1.0], call());
    }
    let found = calls_in(x, RATE, BAND);
    let first = &found[0];
    assert!(alone.len() == 1 && (first.start_s - 0.2).abs() < 0.001);
    let (own, with) = (alone[0].length_ms(), first.length_ms());
    assert!(with < own * 1.35, "{with} ms with echoes, {own} ms without");
}

#[test]
fn a_call_goes_on_after_a_gap_that_an_echo_made() {
    let mut x = quiet(0.5, 0.000_2);
    add(&mut x, 0.2, 20.0, 0.2, &[1.0], |_| 57_000.0);
    // Nearly silent for a moment, as where a call and its echo cancel.
    let at = |s: f64| (s * f64::from(RATE)) as usize;
    for v in &mut x[at(0.2120)..at(0.2154)] {
        *v *= 0.002;
    }
    let length = |gaps: Vec<(f64, f64)>| {
        let rough = Rough {
            start_s: 0.2,
            end_s: 0.22,
            lo_hz: 55_000.0,
            hi_hz: 59_000.0,
            free: (0.0, 0.5),
            band: (12_000.0, 125_000.0),
            gaps,
        };
        measure(&x, RATE, 0.0, &rough).unwrap().length_ms()
    };
    near("to the gap", length(Vec::new()), 12.0, 0.5);
    near("over the gap", length(vec![(0.2117, 0.2157)]), 20.0, 0.5);
}

#[test]
fn the_rest_of_a_call_has_its_frequency_and_comes_at_once() {
    let mut x = quiet(0.5, 0.002);
    add(&mut x, 0.2, 10.0, 0.2, &[1.0], |_| 57_000.0);
    let a = only(x);
    let after = |gap_s: f64, times: f32, harmonic: Option<Harmonic>| {
        let mut b = a.clone();
        let length = b.end_s - b.start_s;
        b.start_s = a.end_s + gap_s;
        b.end_s = b.start_s + length;
        let s = b.sweep.as_mut().unwrap();
        s.start_hz *= times;
        s.harmonic = harmonic.map(|_| 1);
        s.harmonics.extend(harmonic);
        goes_on(&a, &b)
    };
    let second = |db: f32| Some(Harmonic { number: 2, db });
    assert!(after(0.002, 1.0, None));
    assert!(!after(0.005, 1.0, None));
    assert!(!after(0.002, 1.3, None));
    // Measured at the quieter first harmonic of the call.
    assert!(after(0.002, 0.5, second(11.0)));
    assert!(!after(0.002, 0.5, second(-11.0)));
}

#[test]
fn calls_of_a_buzz_stay_apart() {
    let mut x = quiet(0.5, 0.002);
    for i in 0..5 {
        let at = 0.2 + 0.007 * f64::from(i);
        add(&mut x, at, 1.5, 0.3, &[1.0], |u| 60_000.0 - 30_000.0 * u);
    }
    assert_eq!(calls_in(x, RATE, BAND).len(), 5);
}
