//! Bats and other sound over 15 kHz in the Line drawing box. BirdNET hears up to 15 kHz, so
//! it gets such sound 10 times slower ([`Focus::slowed`]), as for the Garden and the Abstract
//! view.
//!
//! The picture is slowed too while the recording is played slowly. At normal speed it is in
//! real time, with an axis from 1 to 150 kHz: one of its moments, 1/3 s, is 10 moments of the
//! slower sound. A window of those takes about 0.4 s to read, and there would be 6 for each
//! second, so only the one with the loudest sound is read for each 1/3 s, and none where it
//! is quiet ([`Bats::window`]).

use crate::components::pip::garden::slow;
use crate::classifier::moments;
use crate::heard_map;
use crate::pip::focus::{Focus, SoundId, Why};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::dsp::filters::Butterworth;
use oversample_ipc::layers::{Layers, IN_STEP, STROKE};
use oversample_ipc::moments::{CALLS, DETAILS, FIRST_MARK, PER_SECOND, QUIET, REGIONS};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::rc::Rc;

/// How many times slower BirdNET gets the sound, and how many of its moments are in one of
/// the picture's.
const SLOWER: u32 = 10;
const EACH: usize = SLOWER as usize;
/// The picture is slowed when the recording is played this many times slower or more: from
/// there on, 10 times slower is nearer to what is heard than real time is.
const SLOWED_FROM: f64 = 3.16;

/// How the box gets the sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::components::pip) enum Hears {
    /// As it is, up to 15 kHz.
    #[default]
    Low,
    /// In real time, 1 to 150 kHz.
    High,
    /// 10 times slower and lower.
    Slowed,
}

impl Hears {
    pub fn now(state: AppState, focus: &Focus) -> Self {
        let speed = match focus.why {
            // Live sound is never slower.
            Why::Live => 1.0,
            _ => untrack(|| heard_map::speed(state, state.playback.mode().get())),
        };
        Self::at_speed(state, focus.key.rate, speed)
    }

    /// While a recording of `rate` Hz is played at `speed` times normal speed. High sound is
    /// what the Garden takes for it: HFR is on, on a band above 15 kHz. On a timeline a clip
    /// can have a rate too low for such sound.
    pub fn at_speed(state: AppState, rate: u32, speed: f64) -> Self {
        match slow(state, rate) {
            _ if rate < LEAST_RATE => Self::Low,
            1 => Self::Low,
            _ if speed * SLOWED_FROM <= 1.0 => Self::Slowed,
            _ => Self::High,
        }
    }

    /// The moment as the picture has it.
    pub fn drawn(self, focus: Focus) -> Focus {
        match self {
            Self::Slowed => focus.slowed(SLOWER),
            Self::Low | Self::High => focus,
        }
    }

    /// `drawn` as BirdNET gets it.
    pub fn read(self, drawn: &Focus) -> Focus {
        match self {
            Self::High => drawn.clone().slowed(SLOWER),
            Self::Low | Self::Slowed => drawn.clone(),
        }
    }
}

/// The levels are of the sound over this: below it are wind, steps and hands on the recorder.
const FROM_HZ: f32 = 12_000.0;
const LEAST_RATE: u32 = 32_000;
/// Under this is digital silence. Before the first sound it is not the background: a recording
/// can start with some. Between sounds it is, as in a synth's file.
const SILENT_DB: f32 = -115.0;
/// The background is that of the 4 s before a moment, in 1/3 s.
const BEFORE: u32 = 12;
/// A sound is loud from this many dB over the background, and fully so this many dB later.
const LOUD_FROM: f32 = 7.0;
const LOUD_OVER: f32 = 25.0;
/// How loud the loudest sound of 1/3 s must be, 0 to 1, for BirdNET to be asked about it.
const LEAST: f32 = 0.04;
/// A kind of sound goes on for this many moments in which BirdNET has heard nothing.
const HELD: u32 = 6;
/// How loud a stroke's moment and how sure the stroke must be. There are two at most in each
/// 1/3 s, the surest: with more there are only short dashes.
const STROKE_LOUD: f32 = 0.3;
const STROKE_SURE: f32 = 0.55;
const STROKES: usize = 2;
/// The most of these measured in one go: 2 s of sound.
const AT_ONCE: usize = 6;
/// How far ahead BirdNET reads, in 1/3 s: 10 s while the recording plays, 5 s while it stands
/// still, because the first windows after Play come late otherwise.
const AHEAD_PLAYING: u32 = 30;
const AHEAD_STILL: u32 = 15;

/// The levels in 1/3 s of sound, dB, for each 1/30 s.
struct Levels {
    /// Its loudest 1 ms.
    loud: [f32; EACH],
    /// A quarter of its ms are quieter. `NAN` after the end of the sound.
    low: [f32; EACH],
    /// All of its sound was there. False for the newest of the microphone's.
    whole: bool,
}

impl Levels {
    /// `samples` begin `lead` samples before the 1/3 s.
    fn of(mut samples: Vec<f32>, lead: usize, rate: f64, whole: bool) -> Self {
        Butterworth::highpass(4, rate as f32, FROM_HZ).process_in_place(&mut samples);
        let sound = samples.get(lead..).unwrap_or_default();
        let (part, ms) = (rate / 30.0, (rate / 1000.0) as usize);
        let mut levels = Self {
            loud: [-120.0; EACH],
            low: [f32::NAN; EACH],
            whole,
        };
        for k in 0..EACH {
            let at = |k: usize| ((k as f64 * part) as usize).min(sound.len());
            let mut db: Vec<f32> = (sound[at(k)..at(k + 1)].chunks_exact(ms.max(1)))
                .map(|ms| ms.iter().map(|x| x * x).sum::<f32>() / ms.len() as f32)
                .map(|power| 10.0 * (power + 1e-12).log10())
                .collect();
            db.sort_by(f32::total_cmp);
            if let Some(loudest) = db.last() {
                levels.loud[k] = *loudest;
                levels.low[k] = db[db.len() / 4];
            }
        }
        levels
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// How loud high sound is, and what BirdNET hears where it is loud. Every `slowed` here is the
/// moment as BirdNET gets it, and every `m` one of the picture's in real time.
#[derive(Default)]
pub(super) struct Bats {
    sound: Option<SoundId>,
    levels: HashMap<u32, Levels>,
}

impl Bats {
    /// The moments whose levels the picture uses, or BirdNET needs to go ahead.
    fn around(slowed: &Focus) -> RangeInclusive<u32> {
        let now = now(slowed);
        let ahead = match slowed.why {
            Why::Live => 0,
            Why::Playing => AHEAD_PLAYING,
            _ => AHEAD_STILL,
        };
        now.saturating_sub(moments::BEHIND + HELD + BEFORE)..=now + ahead
    }

    /// Which of those to measure next, [`AT_ONCE`] at most. A new sound has none yet.
    fn missing(&mut self, slowed: &Focus) -> Vec<u32> {
        let sound = slowed.sound();
        if self.sound.as_ref() != Some(&sound) {
            *self = Self {
                sound: Some(sound),
                ..Self::default()
            };
        }
        (Self::around(slowed))
            .filter(|&m| start(slowed, m) >= slowed.first() && start(slowed, m) < slowed.end)
            .filter(|m| self.levels.get(m).is_none_or(|l| !l.whole))
            .take(AT_ONCE)
            .collect()
    }

    /// How loud each 1/30 s of moment `m` is, 0 to 1. `None` until it is measured, with the
    /// background before it.
    fn loud(&self, slowed: &Focus, m: u32) -> Option<[f32; EACH]> {
        // Those of the sound before, until this one's are measured.
        if self.sound.as_ref() != Some(&slowed.sound()) {
            return None;
        }
        let mut low = Vec::with_capacity(EACH * (BEFORE as usize + 1));
        for i in m.saturating_sub(BEFORE)..=m {
            match self.levels.get(&i) {
                Some(levels) => low.extend(levels.low.iter().filter(|x| x.is_finite())),
                // The live buffer has dropped it.
                None if start(slowed, i) < slowed.first() => {}
                None => return None,
            }
        }
        let first = low.iter().position(|x| *x > SILENT_DB);
        let mut low = low.split_off(first.unwrap_or(low.len()));
        low.sort_by(f32::total_cmp);
        let loud = &self.levels.get(&m)?.loud;
        let background = (low.get(low.len() * 3 / 10)).map_or(SILENT_DB, |x| x.max(SILENT_DB));
        Some(loud.map(|db| {
            ((db - background - LOUD_FROM) / LOUD_OVER)
                .clamp(0.0, 1.0)
                .powf(1.5)
        }))
    }

    /// The window BirdNET reads for moment `m`: the one with the most loud sound of it in its
    /// middle, the first of equal ones. `None` where it is quiet.
    fn window(&self, slowed: &Focus, m: u32) -> Option<Chosen> {
        let loud = self.loud(slowed, m)?;
        let mut best = None::<Chosen>;
        for (k, step) in (m * SLOWER..).zip(0..EACH) {
            let Some(window) = moments::window_of(slowed, k) else {
                continue;
            };
            let same = best.as_ref().is_some_and(|b| b.window == window);
            if same {
                continue;
            }
            let steps: Vec<(usize, f32)> = (step..EACH)
                .filter(|&s| moments::window_of(slowed, m * SLOWER + s as u32) == Some(window))
                .map(|s| (s, loud[s]))
                .collect();
            let sum: f32 = steps.iter().map(|s| s.1).sum();
            if sum > best.as_ref().map_or(0.0, |b| b.sum) {
                best = Some(Chosen { window, steps, sum });
            }
        }
        best.filter(|_| loud.iter().any(|x| *x > LEAST))
    }

    /// The next window to read: for the moment on show, then for those after it, then for
    /// those before it. Of live sound the newest first.
    pub fn wanted(&self, slowed: &Focus) -> Option<u32> {
        let (now, around) = (now(slowed), Self::around(slowed));
        let before = (now.saturating_sub(moments::BEHIND + HELD)..now).rev();
        // Of live sound only moments whose windows are all whole: until then another window
        // can turn out to have the loudest sound.
        let whole = |m: &u32| {
            let last = m * SLOWER + SLOWER - 1;
            slowed.why != Why::Live || moments::window_of(slowed, last).is_some()
        };
        let all = (now..=*around.end()).chain(before).filter(whole);
        self.first_missing(slowed, all)
    }

    /// The same for a video's picture: only what that picture uses.
    pub fn wanted_for_picture(&self, slowed: &Focus) -> Option<u32> {
        let shown = moments::around(now(slowed));
        self.first_missing(slowed, shown.start().saturating_sub(HELD)..=*shown.end())
    }

    fn first_missing(&self, slowed: &Focus, all: impl Iterator<Item = u32>) -> Option<u32> {
        (all.filter_map(|m| self.window(slowed, m)))
            .map(|c| c.window)
            .find(|w| !moments::has_window(slowed.key, *w))
    }

    /// What BirdNET hears in the loud sound of moment `m`. `None` where it is quiet or not
    /// read yet.
    fn heard(&self, slowed: &Focus, m: u32) -> Option<[f32; DETAILS]> {
        let chosen = self.window(slowed, m)?;
        if !moments::has_window(slowed.key, chosen.window) {
            return None;
        }
        let read = |s| moments::details_in(slowed.key, chosen.window, m * SLOWER + s as u32);
        mean((chosen.steps.iter()).filter_map(|&(s, loud)| Some((loud, read(s)?))))
    }

    /// The readings for a picture of the moment `slowed`, of those moments whose levels are
    /// measured. The quieter one is, the more it has of the quiet region. Loud sound that
    /// BirdNET has not read, or can't, is of the kind that it was before, or an animal's
    /// calls.
    pub fn details(&self, slowed: &Focus) -> HashMap<u32, [f32; DETAILS]> {
        let shown = moments::around(now(slowed));
        let mut kind = None::<(u32, [f32; DETAILS])>;
        let mut all = HashMap::new();
        for m in shown.start().saturating_sub(HELD)..=*shown.end() {
            if let Some(heard) = self.heard(slowed, m) {
                kind = Some((m, heard));
            }
            let Some(loud) = self.loud(slowed, m).filter(|_| shown.contains(&m)) else {
                continue;
            };
            let kind = kind.filter(|(from, _)| m - from <= HELD).map(|k| k.1);
            let loudest = loud.into_iter().fold(0.0, f32::max);
            all.insert(m, quieter(kind.unwrap_or_else(calls), loudest));
        }
        all
    }

    /// The same without BirdNET for moment `k` of the slower sound.
    pub fn details_slowed(&self, slowed: &Focus, k: u32) -> Option<[f32; DETAILS]> {
        let loud = self.loud(slowed, k / SLOWER)?;
        Some(quieter(calls(), loud[k as usize % EACH]))
    }

    /// What the text names at `at_s` seconds of the picture: the mean of what BirdNET hears in
    /// the loud sound of that whole second, or no sound when all of it is quiet. `None` when
    /// it has loud sound that is not read. For the microphone it is the last second that is
    /// all measured, and no sound only when nothing after it is loud.
    pub fn named(&self, slowed: &Focus, at_s: f64) -> Option<[f32; DETAILS]> {
        // The end of a recording of whole seconds is in its last second, not in the next one.
        let last = (slowed.end.saturating_sub(1) as f64 / real_rate(slowed)) as u32;
        let (second, live) = ((at_s.max(0.0) as u32).min(last), slowed.why == Why::Live);
        let back = if live {
            moments::BEHIND / PER_SECOND
        } else {
            0
        };
        let mut loud_after = false;
        for second in (second.saturating_sub(back)..=second).rev() {
            let all = second * PER_SECOND..(second + 1) * PER_SECOND;
            let measured: Vec<_> = all
                .filter_map(|m| Some((m, self.loud(slowed, m)?)))
                .collect();
            let is_loud = |l: &[f32; EACH]| l.iter().any(|x| *x > LEAST);
            let has_loud = measured.iter().any(|(_, l)| is_loud(l));
            if live && measured.len() < PER_SECOND as usize {
                loud_after |= has_loud;
                continue;
            }
            if !has_loud {
                let quiet = !measured.is_empty() && !loud_after;
                return quiet.then_some([0.0; DETAILS]);
            }
            let heard = measured.iter().filter_map(|(m, _)| self.heard(slowed, *m));
            if let Some(heard) = mean(heard.map(|r| (1.0, r))) {
                return Some(heard);
            }
            if !live {
                return None;
            }
            loud_after = true;
        }
        None
    }

    /// The strokes and textures of moment `m`, from its window, and that window's number.
    /// `None` where it is quiet or not read, and when the script has them: `sent`.
    pub fn layers(&self, slowed: &Focus, m: u32, sent: Option<u32>) -> Option<(u32, Rc<Layers>)> {
        if !self.levels.get(&m)?.whole {
            return None;
        }
        let chosen = self.window(slowed, m)?;
        if sent == Some(chosen.window) || !moments::has_window(slowed.key, chosen.window) {
            return None;
        }
        let read = |s| moments::layers_in(slowed.key, chosen.window, m * SLOWER + s as u32);
        let steps: Vec<_> = (chosen.steps.iter())
            .filter_map(|&(s, loud)| Some((s, loud, read(s)?)))
            .collect();
        (!steps.is_empty()).then(|| (chosen.window, Rc::new(joined(&steps))))
    }
}

/// A window, and the moments of the slower sound that are in its middle: which one of the
/// [`EACH`], and how loud.
struct Chosen {
    window: u32,
    steps: Vec<(usize, f32)>,
    sum: f32,
}

/// The picture's moment that `slowed` is in.
fn now(slowed: &Focus) -> u32 {
    moments::moment_at(slowed.at_s) / SLOWER
}

/// The first sample of moment `m`.
fn start(slowed: &Focus, m: u32) -> u64 {
    (f64::from(m) * real_rate(slowed) / f64::from(PER_SECOND)) as u64
}

fn real_rate(slowed: &Focus) -> f64 {
    f64::from(slowed.key.rate) * f64::from(slowed.slow)
}

/// An animal's calls and nothing else.
fn calls() -> [f32; DETAILS] {
    std::array::from_fn(|i| if i == CALLS { 1.0 } else { 0.0 })
}

/// `kind` with the quiet region in place of what is missing to a loud sound. The two traits
/// and the movement stay, so that nothing moves only because it is quiet.
fn quieter(mut kind: [f32; DETAILS], loud: f32) -> [f32; DETAILS] {
    let much = smooth(3.0 * loud);
    let all = kind[..REGIONS].iter().sum::<f32>().max(1e-6);
    for x in &mut kind[..REGIONS] {
        *x *= much / all;
    }
    kind[QUIET] += 1.0 - much;
    for x in &mut kind[FIRST_MARK..] {
        *x *= much;
    }
    kind
}

/// The mean of the readings, each as often as its sound is loud. Those of no sound are left
/// out.
fn mean(readings: impl Iterator<Item = (f32, [f32; DETAILS])>) -> Option<[f32; DETAILS]> {
    let (mut sum, mut all) = ([0.0; DETAILS], 0.0);
    for (loud, r) in readings.filter(|(_, r)| r[..REGIONS].iter().any(|x| *x > 0.0)) {
        all += loud;
        for (s, x) in sum.iter_mut().zip(r) {
            *s += loud * x;
        }
    }
    (all > 0.0).then(|| sum.map(|s| s / all))
}

/// One moment's layers from those of its steps: which of the [`EACH`] a step is, how loud, and
/// its layers. Strokes are where they were on the axis, at a tenth of their times.
fn joined(steps: &[(usize, f32, Rc<Layers>)]) -> Layers {
    let mut strokes: Vec<[f32; STROKE]> = Vec::new();
    for (step, loud, layers) in steps {
        if *loud < STROKE_LOUD {
            continue;
        }
        let real = |s: f32| (*step as f32 / PER_SECOND as f32 + s) / SLOWER as f32;
        for s in layers.strokes.chunks_exact(STROKE) {
            if s[4] >= STROKE_SURE {
                strokes.push([real(s[0]), s[1], real(s[2]), s[3], s[4]]);
            }
        }
    }
    strokes.sort_by(|a, b| b[4].total_cmp(&a[4]));
    strokes.truncate(STROKES);
    // Each half of the moment has the mean over its steps, and one with none the other's.
    let half = |n: usize| -> Option<Vec<f32>> {
        let all: Vec<&[f32]> = (steps.iter().filter(|s| s.0 * IN_STEP / EACH == n))
            .flat_map(|s| {
                s.2.textures
                    .chunks_exact((s.2.textures.len() / IN_STEP).max(1))
            })
            .collect();
        let first = all.first()?;
        let mean = |i: usize| all.iter().map(|t| t[i]).sum::<f32>() / all.len() as f32;
        Some((0..first.len()).map(mean).collect())
    };
    let (first, second) = (half(0), half(1));
    let textures = [first.clone().or(second.clone()), second.or(first)];
    Layers {
        textures: textures.into_iter().flatten().flatten().collect(),
        strokes: strokes.concat(),
    }
}

/// Measures some of the levels that are missing around `slowed`. False when none is, or when
/// the sound can't be read now.
pub(super) async fn measure(bats: &RefCell<Bats>, state: AppState, slowed: &Focus) -> bool {
    let missing = bats.borrow_mut().missing(slowed);
    let (Some(&first), Some(&last)) = (missing.first(), missing.last()) else {
        return false;
    };
    let rate = real_rate(slowed);
    // The filter needs 2 ms.
    let lead_of = |from: u64| from.min((rate / 500.0) as u64);
    let from = start(slowed, first);
    let from = from - lead_of(from - slowed.first());
    let end = start(slowed, last + 1).min(slowed.end);
    let Some(samples) = slowed.read(state, from, (end - from) as usize).await else {
        return false;
    };
    let mut new = Vec::new();
    for m in missing {
        let (a, z) = (start(slowed, m), start(slowed, m + 1));
        let lead = lead_of(a - from);
        let part = (a - lead - from) as usize..(z.min(end) - from) as usize;
        let whole = z <= slowed.end || slowed.why != Why::Live;
        let part = samples.get(part).unwrap_or_default().to_vec();
        new.push((m, Levels::of(part, lead as usize, rate, whole)));
    }
    let mut bats = bats.borrow_mut();
    if bats.sound.as_ref() != Some(&slowed.sound()) {
        return false;
    }
    let all_whole = new.iter().all(|(_, l)| l.whole);
    bats.levels.extend(new);
    all_whole
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 256_000;

    /// 5 s with a noise of about −60 dB, and calls of 5 ms at 45 kHz at the times `calls`.
    fn sound(calls: &[f64]) -> Vec<f32> {
        let mut noise = 1u32;
        (0..5 * RATE)
            .map(|i| {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let t = f64::from(i) / f64::from(RATE);
                let call = calls.iter().any(|c| (*c..c + 0.005).contains(&t));
                let tone = (std::f64::consts::TAU * 45_000.0 * t).sin() as f32;
                let hiss = noise as f32 / u32::MAX as f32 - 0.5;
                0.003 * hiss + if call { 0.2 * tone } else { 0.0 }
            })
            .collect()
    }

    /// The levels of all of `samples`, and a moment `at_s` seconds into it, 10 times slower.
    fn measured(samples: &[f32], at_s: f64) -> (Bats, Focus) {
        let secs = samples.len() as f64 / f64::from(RATE);
        let mut slowed = Focus::of_test(1, RATE, secs).slowed(SLOWER);
        slowed.at_s = at_s * f64::from(SLOWER);
        let mut bats = Bats {
            sound: Some(slowed.sound()),
            ..Bats::default()
        };
        for m in 0..(secs * 3.0).ceil() as u32 {
            let (a, z) = (start(&slowed, m) as usize, start(&slowed, m + 1) as usize);
            let lead = a.min(512);
            let part = samples[a - lead..z.min(samples.len())].to_vec();
            let levels = Levels::of(part, lead, f64::from(RATE), true);
            bats.levels.insert(m, levels);
        }
        (bats, slowed)
    }

    #[test]
    fn birdnet_reads_the_window_with_the_loudest_sound_and_none_where_it_is_quiet() {
        // In moment 6 (2 to 2.33 s) near its start, and in moment 9 (3 to 3.33 s) near its end.
        let (bats, slowed) = measured(&sound(&[2.05, 3.3]), 3.0);
        let loud = bats.loud(&slowed, 6).unwrap();
        assert!(loud[1] > 0.9 && loud[5] == 0.0, "{loud:?}");
        // Moment 61 of the slower sound is in the middle of the window from 55 on, and 99 in
        // that of the one from 95 on.
        let window = |m| bats.window(&slowed, m).map(|c| c.window);
        assert_eq!(
            [5, 6, 7, 8, 9].map(window),
            [None, Some(55), None, None, Some(95)]
        );
        // First at the moment on show and after it, then before.
        assert_eq!(bats.wanted(&slowed), Some(95));
        assert_eq!(bats.wanted_for_picture(&slowed), Some(55));
    }

    #[test]
    fn loud_sound_is_an_animal_s_calls_until_birdnet_has_heard_it() {
        let (bats, slowed) = measured(&sound(&[2.05]), 2.5);
        let all = bats.details(&slowed);
        assert!(all[&6][CALLS] > 0.95 && all[&6][QUIET] < 0.05);
        assert_eq!((all[&5][CALLS], all[&5][QUIET]), (0.0, 1.0));
        // The third second has the call and two quiet moments: it is not quiet.
        assert_eq!(bats.named(&slowed, 2.5), None);
        assert_eq!(bats.named(&slowed, 1.9), Some([0.0; DETAILS]));
        // The levels of the 4 s before a moment are needed too.
        let mut part = bats;
        part.levels.remove(&2);
        assert!(!part.details(&slowed).contains_key(&6));
        // Those of another sound are not used.
        let other = Focus::of_test(2, RATE, 5.0).slowed(SLOWER);
        assert_eq!(part.loud(&other, 1), None);
    }

    #[test]
    fn digital_silence_is_no_background() {
        let mut samples = sound(&[]);
        samples[..RATE as usize * 3 / 10].fill(0.0);
        let (bats, slowed) = measured(&samples, 0.5);
        for m in 0..3 {
            assert!(
                bats.loud(&slowed, m).unwrap().iter().all(|x| *x < LEAST),
                "moment {m}"
            );
        }
        // A recording of nothing else is quiet too.
        let (bats, slowed) = measured(&vec![0.0; 2 * RATE as usize], 1.0);
        assert_eq!(bats.named(&slowed, 1.0), Some([0.0; DETAILS]));
    }

    #[test]
    fn calls_between_digital_silence_are_loud() {
        for (secs, name) in [(0.005, "short"), (0.05, "long")] {
            let samples: Vec<f32> = (0..2 * RATE)
                .map(|i| {
                    let t = f64::from(i) / f64::from(RATE);
                    let tone = (std::f64::consts::TAU * 45_000.0 * t).sin() as f32;
                    let call = [0.4, 0.75, 1.1, 1.45]
                        .iter()
                        .any(|c| (*c..c + secs).contains(&t));
                    if call {
                        0.03 * tone
                    } else {
                        0.0
                    }
                })
                .collect();
            let (bats, slowed) = measured(&samples, 1.0);
            // The calls are in moments 1 to 4.
            let is_loud = |m| bats.loud(&slowed, m).unwrap().iter().any(|x| *x > 0.9);
            assert_eq!(
                [0, 2, 3, 4, 5].map(is_loud),
                [false, true, true, true, false],
                "{name}"
            );
            assert_eq!(bats.named(&slowed, 1.0), None, "{name}");
        }
    }

    #[test]
    fn the_end_of_a_recording_is_in_its_last_second() {
        let (bats, slowed) = measured(&sound(&[]), 5.0);
        assert_eq!(bats.named(&slowed, 5.0), Some([0.0; DETAILS]));
        let (bats, slowed) = measured(&sound(&[4.5]), 5.0);
        assert_eq!(bats.named(&slowed, 5.0), None);
    }

    #[test]
    fn a_live_moment_is_read_when_all_of_it_is_there() {
        let (bats, mut slowed) = measured(&sound(&[2.05, 3.1, 3.3]), 3.4);
        slowed.why = Why::Live;
        slowed.key.file = None;
        let mut bats = bats;
        bats.sound = Some(slowed.sound());
        // Moment 9 is 3 to 3.33 s, and its last window goes on to 3.47 s.
        slowed.end = (3.45 * f64::from(RATE)) as u64;
        assert_eq!(bats.wanted(&slowed), Some(55));
        slowed.end = (3.5 * f64::from(RATE)) as u64;
        assert_eq!(bats.wanted(&slowed), Some(90));
    }

    #[test]
    fn a_moment_has_its_two_surest_strokes_at_a_tenth_of_their_times() {
        let stroke = |sure: f32| [0.1, 0.5, 0.2, 0.4, sure];
        let layers = |sure: &[f32], texture: f32| {
            Rc::new(Layers {
                strokes: sure.iter().flat_map(|s| stroke(*s)).collect(),
                textures: vec![texture; 96],
            })
        };
        let steps = [
            (2, 1.0, layers(&[0.9, 0.5], 0.2)),
            (3, 0.1, layers(&[1.0], 0.4)),
            (4, 1.0, layers(&[0.7, 0.8], 0.6)),
        ];
        let out = joined(&steps);
        assert_eq!(out.strokes.len(), 2 * STROKE);
        let near = |a: f32, b: f64| (f64::from(a) - b).abs() < 1e-5;
        assert!(near(out.strokes[0], (2.0 / 3.0 + 0.1) / 10.0) && out.strokes[4] == 0.9);
        assert!(near(out.strokes[7], (4.0 / 3.0 + 0.2) / 10.0) && out.strokes[9] == 0.8);
        // All of these steps are in the first half, and the second has the same.
        assert_eq!(out.textures.len(), 96);
        assert!(out.textures.iter().all(|t| near(*t, 0.4)));
    }

    #[test]
    fn quiet_sound_keeps_its_traits() {
        let kind: [f32; DETAILS] = std::array::from_fn(|i| match i {
            0 => 1.0,
            FIRST_MARK => 0.8,
            REGIONS => 0.7,
            _ => 0.0,
        });
        let quiet = quieter(kind, 0.0);
        assert_eq!(
            (quiet[0], quiet[QUIET], quiet[FIRST_MARK], quiet[REGIONS]),
            (0.0, 1.0, 0.0, 0.7)
        );
        assert_eq!(quieter(kind, 0.5), kind);
    }
}
