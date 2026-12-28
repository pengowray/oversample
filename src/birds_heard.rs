//! Birds heard: the species that the live mic has heard since the list was
//! begun, each with when, how often, how sure, and the sound of its best
//! reading to play again. A bird that calls once is on screen for about 3 s in
//! the live results; here it stays until "Clear".
//!
//! `crate::live_embedding` gives every reading of the live mic to [`note`]. The
//! list and its sounds are in memory only. They are shown in the Call detection
//! tab and in a picture-in-picture box (`components::birds_heard`).

use crate::classifier::{Method, MethodFacts, SpeciesLabel};
use crate::state::AppState;
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::dsp::filters::{decimate, decimated_rate};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Species kept whose every match is low. The one heard longest ago goes first.
const LOW_MAX: usize = 40;
/// Sounds kept: 60 of 3 s are about 17 MB.
const CLIPS_MAX: usize = 60;
/// A sound is kept at about this rate: no model here hears above 16 kHz.
const CLIP_RATE: u32 = 48_000;
/// Peak level a sound is played at, and the most it is amplified: distant birds
/// are far below full scale in the mic's own level.
const PLAY_PEAK: f32 = 0.5;
const PLAY_GAIN_MAX: f32 = 100.0;
/// Two matches further apart than a reading's window and this are two times.
const APART_MS: f64 = 500.0;
/// A bird in a reading this long ago or less is heard now.
const NOW_MS: f64 = 1500.0;

/// One species of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Bird {
    pub label: SpeciesLabel,
    pub method: Method,
    /// When it was last heard (ms since 1970): in the reading that ended then.
    pub last: f64,
    /// Separate times it was heard. While every match is low, those.
    pub times: u32,
    /// Its highest confidence.
    pub best: f32,
    /// Every match was below the minimum confidence.
    pub low: bool,
    pub unlikely: bool,
}

impl Bird {
    /// Different for each row, and the key of its sound.
    pub fn key(&self) -> String {
        key(self.method, &self.label)
    }
}

fn key(method: Method, label: &SpeciesLabel) -> String {
    format!("{}/{}", method.info().name, label.scientific)
}

/// The list: a species goes at the end when it is first heard, and again when
/// its first match that is not low comes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    /// The first reading (ms since 1970).
    pub since: Option<f64>,
    /// The newest reading.
    pub at: f64,
    pub birds: Vec<Bird>,
}

/// A species in one reading.
pub struct Match {
    pub label: SpeciesLabel,
    pub score: f32,
}

impl Heard {
    /// Add a reading of the last `window_ms` that ended at `at`. `min` is the
    /// minimum confidence. Returns the species whose best match this is.
    fn add(
        &mut self,
        at: f64,
        window_ms: f64,
        method: Method,
        min: f32,
        mut found: Vec<Match>,
    ) -> Vec<String> {
        // The list is shown from its end, so the surest of a reading goes last.
        found.sort_by(|a, b| a.score.total_cmp(&b.score));
        self.since.get_or_insert(at);
        self.at = at;
        let mut best = Vec::new();
        for m in found {
            let low = m.score < min;
            let id = key(method, &m.label);
            let known = self.birds.iter().position(|b| b.key() == id);
            let Some(i) = known else {
                best.push(id);
                self.birds.push(Bird {
                    label: m.label,
                    method,
                    last: at,
                    times: 1,
                    best: m.score,
                    low,
                    unlikely: false,
                });
                continue;
            };
            let b = &mut self.birds[i];
            if m.score > b.best {
                b.best = m.score;
                best.push(id);
            }
            if low && !b.low {
                // The end of a call that was counted, or a guess.
                continue;
            }
            if b.low && !low {
                let mut b = self.birds.remove(i);
                (b.low, b.times, b.last) = (false, 1, at);
                self.birds.push(b);
                continue;
            }
            if at - b.last > window_ms + APART_MS {
                b.times += 1;
            }
            b.last = at;
        }
        while self.birds.iter().filter(|b| b.low).count() > LOW_MAX {
            let oldest = (self.birds.iter().enumerate())
                .filter(|(_, b)| b.low)
                .min_by(|a, b| a.1.last.total_cmp(&b.1.last))
                .map(|(i, _)| i);
            if let Some(i) = oldest {
                self.birds.remove(i);
            }
        }
        best
    }

    /// `b` is in one of the newest readings.
    pub fn is_now(&self, b: &Bird) -> bool {
        self.at - b.last < NOW_MS
    }
}

/// The sound of a reading.
struct Clip {
    samples: Vec<i16>,
    rate: u32,
}

thread_local! {
    static HEARD: ArcRwSignal<Heard> = ArcRwSignal::new(Heard::default());
    static CLIPS: RefCell<HashMap<String, Rc<Clip>>> = RefCell::new(HashMap::new());
    /// The sound of the request that is out: its number, samples and rate.
    static SENT: RefCell<Option<(u32, Vec<f32>, u32)>> = const { RefCell::new(None) };
    /// The row whose sound plays now.
    static PLAYING: ArcRwSignal<Option<String>> = ArcRwSignal::new(None);
    static CONTEXT: RefCell<Option<web_sys::AudioContext>> = const { RefCell::new(None) };
    /// Goes up with each sound played.
    static PLAYED: Cell<u32> = const { Cell::new(0) };
    /// Readings are left out until then: the mic hears the sound played.
    static QUIET_UNTIL: Cell<f64> = const { Cell::new(0.0) };
}

/// The list. Reactive.
pub fn heard() -> ArcRwSignal<Heard> {
    HEARD.with(|h| h.clone())
}

/// The key of the row whose sound plays now. Reactive.
pub fn playing() -> ArcRwSignal<Option<String>> {
    PLAYING.with(|p| p.clone())
}

/// A sound of the list plays now, and the live sound is silent.
pub fn is_playing() -> bool {
    PLAYING.with(|p| p.with_untracked(Option::is_some))
}

/// `samples` of the live mic went out for a reading, as request `req`.
pub fn sent(req: u32, samples: Vec<f32>, rate: u32) {
    SENT.with(|s| *s.borrow_mut() = Some((req, samples, rate)));
}

/// The answer to request `req`: the species `found`, of a window of `window_s`.
/// `unlikely` says which species are unlikely at the place now, for the whole
/// list.
pub fn note(
    req: u32,
    (method, window_s): (Method, f64),
    min: f32,
    found: Vec<Match>,
    unlikely: impl Fn(&SpeciesLabel) -> bool,
) {
    let now = js_sys::Date::now();
    let window_ms = window_s * 1000.0;
    let sound = SENT.with(|s| s.borrow_mut().take_if(|(r, ..)| *r == req));
    let Some((_, samples, rate)) = sound else {
        return;
    };
    if now < QUIET_UNTIL.get() {
        return;
    }
    HEARD.with(|h| {
        h.update(|h| {
            let best = h.add(now, window_ms, method, min, found);
            for b in &mut h.birds {
                b.unlikely = unlikely(&b.label);
            }
            if best.is_empty() {
                return;
            }
            let last = (window_s * rate as f64) as usize;
            let tail = &samples[samples.len().saturating_sub(last)..];
            let clip = Rc::new(Clip {
                samples: decimate(tail, rate, CLIP_RATE)
                    .into_iter()
                    .map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16)
                    .collect(),
                rate: decimated_rate(rate, CLIP_RATE),
            });
            CLIPS.with(|c| {
                let mut c = c.borrow_mut();
                for key in best {
                    c.insert(key, clip.clone());
                }
                c.retain(|k, _| h.birds.iter().any(|b| b.key() == *k));
                while c.len() > CLIPS_MAX {
                    let first = (h.birds.iter())
                        .filter(|b| c.contains_key(&b.key()))
                        .min_by(|a, b| b.low.cmp(&a.low).then(a.last.total_cmp(&b.last)))
                        .map(Bird::key);
                    let Some(first) = first else { break };
                    c.remove(&first);
                }
            });
        })
    });
}

/// The sound of row `key` is still kept.
pub fn has_sound(key: &str) -> bool {
    CLIPS.with(|c| c.borrow().contains_key(key))
}

/// Begin the list again.
pub fn clear() {
    stop();
    CLIPS.with(|c| c.borrow_mut().clear());
    HEARD.with(|h| h.set(Heard::default()));
}

/// Stop the sound that plays.
pub fn stop() {
    PLAYED.set(PLAYED.get().wrapping_add(1));
    if let Some(ctx) = CONTEXT.with(|c| c.borrow_mut().take()) {
        let _ = ctx.close();
    }
    PLAYING.with(|p| {
        if p.with_untracked(Option::is_some) {
            p.set(None);
        }
    });
}

/// Play the sound of row `key`, or stop it when it plays. A recording that
/// plays is paused, and live sound is silent meanwhile.
pub fn play_or_stop(state: AppState, key: &str) {
    let now = js_sys::Date::now();
    let was = PLAYING.with(|p| p.get_untracked());
    stop();
    // The mic heard the sound up to here.
    let window_ms = 5000.0;
    if was.is_some() {
        QUIET_UNTIL.set(now + window_ms);
    }
    if was.as_deref() == Some(key) {
        return;
    }
    let Some(clip) = CLIPS.with(|c| c.borrow().get(key).cloned()) else {
        return;
    };
    crate::audio::playback::pause(&state);
    let peak = clip.samples.iter().map(|s| s.unsigned_abs()).max();
    let peak = f32::from(peak.unwrap_or(0).max(1)) / 32768.0;
    let gain = (PLAY_PEAK / peak).min(PLAY_GAIN_MAX) / 32768.0;
    let samples: Vec<f32> = clip.samples.iter().map(|&s| f32::from(s) * gain).collect();
    let Ok(ctx) = crate::audio::context::new_context(48_000) else {
        return;
    };
    let started = (|| {
        let buffer = ctx.create_buffer(1, samples.len() as u32, clip.rate as f32)?;
        buffer.copy_to_channel(&samples, 0)?;
        let source = ctx.create_buffer_source()?;
        source.set_buffer(Some(&buffer));
        source.connect_with_audio_node(&ctx.destination())?;
        source.start()
    })();
    if started.is_err() {
        let _ = ctx.close();
        return;
    }
    let _ = ctx.resume();
    CONTEXT.with(|c| *c.borrow_mut() = Some(ctx));
    PLAYING.with(|p| p.set(Some(key.to_string())));
    let ms = samples.len() as f64 / f64::from(clip.rate) * 1000.0 + 200.0;
    QUIET_UNTIL.set(now + ms + window_ms);
    let n = PLAYED.get();
    spawn_local(async move {
        crate::web_util::sleep_ms(ms as i32).await;
        if PLAYED.get() == n {
            stop();
        }
    });
}

/// "14:31:52", in local time.
pub fn clock(ms: f64) -> String {
    let d = js_sys::Date::new(&ms.into());
    format!(
        "{:02}:{:02}:{:02}",
        d.get_hours(),
        d.get_minutes(),
        d.get_seconds()
    )
}

/// "14:31", in local time.
pub fn clock_minutes(ms: f64) -> String {
    let mut text = clock(ms);
    text.truncate(5);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, score: f32) -> Vec<Match> {
        vec![Match {
            label: SpeciesLabel {
                scientific: name.into(),
                common: name.into(),
                is_species: true,
                is_sound: false,
            },
            score,
        }]
    }

    fn list(readings: &[(f64, &str, f32)]) -> Heard {
        let mut h = Heard::default();
        for &(s, name, score) in readings {
            h.add(s * 1000.0, 3000.0, Method::BirdNet, 0.5, found(name, score));
        }
        h
    }

    #[test]
    fn a_call_in_many_readings_is_one_time() {
        let mut readings: Vec<_> = (0..12).map(|i| (i as f64 * 0.25, "a", 0.8)).collect();
        assert_eq!(list(&readings).birds[0].times, 1);
        readings.push((10.0, "a", 0.6));
        let b = &list(&readings).birds[0];
        assert_eq!((b.times, b.last, b.best), (2, 10_000.0, 0.8));
    }

    #[test]
    fn a_low_match_does_not_count_for_a_bird_that_was_sure() {
        let b = &list(&[(0.0, "a", 0.8), (10.0, "a", 0.2)]).birds[0];
        assert_eq!((b.times, b.last, b.low), (1, 0.0, false));
    }

    #[test]
    fn a_bird_goes_to_the_end_with_its_first_sure_match() {
        let h = list(&[(0.0, "a", 0.2), (1.0, "b", 0.9), (9.0, "a", 0.7)]);
        let names: Vec<_> = h.birds.iter().map(|b| b.label.common.as_str()).collect();
        assert_eq!(names, ["b", "a"]);
        assert_eq!((h.birds[1].times, h.birds[1].low), (1, false));
        // Then it keeps its place.
        let h = list(&[(0.0, "a", 0.9), (1.0, "b", 0.9), (9.0, "a", 0.95)]);
        assert_eq!(h.birds[0].label.common, "a");
    }

    #[test]
    fn low_birds_are_limited_and_sure_ones_are_not() {
        let mut h = Heard::default();
        for i in 0..100 {
            let score = if i < 50 { 0.9 } else { 0.2 };
            h.add(f64::from(i), 3000.0, Method::BirdNet, 0.5, found(&i.to_string(), score));
        }
        assert_eq!(h.birds.iter().filter(|b| b.low).count(), LOW_MAX);
        assert_eq!(h.birds.iter().filter(|b| !b.low).count(), 50);
    }
}
