//! Birds heard: the species that the live mic has heard, each with when, how
//! often, how sure, and the sound of its best reading to play again. A bird that
//! calls once is on screen for about 3 s in the live results; here it stays
//! until "Clear".
//!
//! Each track that the mic's sound went to has a list of its own: the live
//! entry's, and a recording's after it was stopped. The tab and the box show
//! that of the open track. While the mic is on and another file is open, the
//! live entry's list goes on.
//!
//! `crate::live_embedding` gives every reading of the live mic to [`note`]. The
//! lists and their sounds are in memory only. They are shown in the Call
//! detection tab and in a picture-in-picture box (`components::birds_heard`).
//! The readings of a recording also go into its results
//! (`crate::classifier::mic_readings`), from which its birds can be kept.
//! "Save" makes a recording of a row's sound ([`save`]), also when nothing is
//! recorded.

use crate::audio::live_recording::{self, ClipFacts};
use crate::classifier::{Method, MethodFacts, SpeciesLabel};
use crate::file_status::FileStatus;
use crate::record_to::{self, RecordTo};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::dsp::filters::{decimate, decimated_rate};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Species kept whose every match is low. The one heard longest ago goes first.
const LOW_MAX: usize = 40;
/// Sounds kept, of all lists: 60 of 3 s are about 17 MB.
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
    /// Different for each row of a list.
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

/// The track that a list is of: its file id (`LoadedFile::id`). `None` for sound
/// without one, of a recording whose entry was closed.
pub type Track = Option<u64>;

/// A row of a list, and its sound: the list's track and [`Bird::key`].
pub type RowKey = (Track, String);

/// The sound of a reading.
struct Clip {
    samples: Vec<i16>,
    rate: u32,
    /// When it ended (ms since 1970).
    end: f64,
}

impl Clip {
    fn ms(&self) -> f64 {
        self.samples.len() as f64 / f64::from(self.rate) * 1000.0
    }
}

/// Whether a sound (its end and length, ms) has all of `old` and more. The first
/// readings after the mic opens have less than 3 s of sound, and the next ones have
/// the same sound with more after it. `end` is when the reading was done, which can
/// be late by [`LATE_MS`].
fn has_more_than(new: (f64, f64), old: (f64, f64)) -> bool {
    let start = |(end, ms): (f64, f64)| end - ms;
    new.1 > old.1 && start(new) <= start(old) + LATE_MS
}

const LATE_MS: f64 = 500.0;

/// Whether a row's sound has been made a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    No,
    Saving,
    /// It is this file.
    As(u64),
}

/// The sound of a row that was made a recording.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SavedSound {
    /// When it ended (ms since 1970).
    end: f64,
    /// `None` while it is being made.
    file: Option<u64>,
}

impl SavedSound {
    /// For a row whose sound ended at `end` and is `ms` long. While a bird calls,
    /// its sound is replaced by a surer one of the same call: that counts as saved.
    fn of(self, end: f64, ms: f64) -> Saved {
        match self.file {
            _ if (end - self.end).abs() >= ms => Saved::No,
            None => Saved::Saving,
            Some(file) => Saved::As(file),
        }
    }
}

/// The sound sent for a reading.
struct Sent {
    req: u32,
    track: Track,
    samples: Vec<f32>,
    rate: u32,
}

thread_local! {
    static LISTS: ArcRwSignal<HashMap<Track, Heard>> = ArcRwSignal::new(HashMap::new());
    static CLIPS: RefCell<HashMap<RowKey, Rc<Clip>>> = RefCell::new(HashMap::new());
    /// Of the request that is out.
    static SENT: RefCell<Option<Sent>> = const { RefCell::new(None) };
    static SAVED: ArcRwSignal<HashMap<RowKey, SavedSound>> = ArcRwSignal::new(HashMap::new());
    /// The row whose sound plays now.
    static PLAYING: ArcRwSignal<Option<RowKey>> = ArcRwSignal::new(None);
    static CONTEXT: RefCell<Option<web_sys::AudioContext>> = const { RefCell::new(None) };
    /// Goes up with each sound played.
    static PLAYED: Cell<u32> = const { Cell::new(0) };
    /// Readings are left out until then: the mic hears the sound played.
    static QUIET_UNTIL: Cell<f64> = const { Cell::new(0.0) };
}

/// What `read` gives for the list of `track`, `None` before its first reading.
/// Reactive.
pub fn with_list<T>(track: Track, read: impl FnOnce(&Heard) -> T) -> Option<T> {
    let lists = LISTS.with(|l| l.clone());
    lists.with(|l| l.get(&track).map(read))
}

/// The row whose sound plays now. Reactive.
pub fn playing() -> ArcRwSignal<Option<RowKey>> {
    PLAYING.with(|p| p.clone())
}

/// A sound of the list plays now, and the live sound is silent.
pub fn is_playing() -> bool {
    PLAYING.with(|p| p.with_untracked(Option::is_some))
}

/// `samples` of the live mic, whose sound goes to `track`, went out for a
/// reading, as request `req`.
pub fn sent(req: u32, track: Track, samples: Vec<f32>, rate: u32) {
    let sent = Sent {
        req,
        track,
        samples,
        rate,
    };
    SENT.with(|s| *s.borrow_mut() = Some(sent));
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
    let sound = SENT.with(|s| s.borrow_mut().take_if(|s| s.req == req));
    let Some(Sent {
        track,
        samples,
        rate,
        ..
    }) = sound
    else {
        return;
    };
    if now < QUIET_UNTIL.get() {
        return;
    }
    LISTS.with(|l| {
        l.update(|lists| {
            let list = lists.entry(track).or_default();
            let best = list.add(now, window_ms, method, min, found);
            for b in &mut list.birds {
                b.unlikely = unlikely(&b.label);
            }
            let last = (window_s * rate as f64) as usize;
            let tail = &samples[samples.len().saturating_sub(last)..];
            let sound = (now, tail.len() as f64 / rate as f64 * 1000.0);
            // The rows whose sound this one has all of, and more.
            let longer: Vec<RowKey> = CLIPS.with_borrow(|clips| {
                (clips.iter())
                    .filter(|((of, _), c)| {
                        *of == track
                            && c.ms() < 0.95 * sound.1
                            && has_more_than(sound, (c.end, c.ms()))
                    })
                    .map(|(key, _)| key.clone())
                    .collect()
            });
            if best.is_empty() && longer.is_empty() {
                return;
            }
            let clip = Rc::new(Clip {
                samples: decimate(tail, rate, CLIP_RATE)
                    .into_iter()
                    .map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16)
                    .collect(),
                rate: decimated_rate(rate, CLIP_RATE),
                end: now,
            });
            CLIPS.with_borrow_mut(|clips| {
                for key in best.into_iter().map(|b| (track, b)).chain(longer) {
                    clips.insert(key, clip.clone());
                }
                limit(clips, lists, CLIPS_MAX);
            });
        })
    });
}

/// Takes sounds out of `clips`: those without a row in `lists`, then until there
/// are `most`, those of low matches and of the birds heard longest ago.
fn limit<C>(clips: &mut HashMap<RowKey, C>, lists: &HashMap<Track, Heard>, most: usize) {
    let bird = |(track, key): &RowKey| {
        let list = lists.get(track)?;
        list.birds.iter().find(|b| b.key() == *key)
    };
    clips.retain(|k, _| bird(k).is_some());
    if clips.len() <= most {
        return;
    }
    let mut rows: Vec<(bool, f64, RowKey)> = (clips.keys())
        .filter_map(|k| bird(k).map(|b| (!b.low, b.last, k.clone())))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    for (.., k) in &rows[..rows.len() - most] {
        clips.remove(k);
    }
}

/// The sound of the row `key` is still kept.
pub fn has_sound(key: &RowKey) -> bool {
    CLIPS.with_borrow(|c| c.contains_key(key))
}

/// Whether the sound of the row `key` has been made a recording. Reactive.
pub fn saved(key: &RowKey) -> Saved {
    let sound = SAVED.with(|s| s.clone()).with(|s| s.get(key).copied());
    // A reading can replace the row's sound.
    with_list(key.0, |_| ());
    let clip = CLIPS.with_borrow(|c| c.get(key).cloned());
    match (sound, clip) {
        (Some(sound), Some(clip)) => sound.of(clip.end, clip.ms()),
        // Its sound is no longer kept, but the recording is.
        (Some(SavedSound { file: Some(f), .. }), None) => Saved::As(f),
        _ => Saved::No,
    }
}

/// Make a recording of the sound of the row `key`, in the file list and where the
/// Record menu says. The open track stays open.
pub fn save(state: AppState, key: &RowKey) {
    let Some(clip) = CLIPS.with_borrow(|c| c.get(key).cloned()) else {
        return;
    };
    let bird = untrack(|| {
        with_list(key.0, |h| {
            h.birds.iter().find(|b| b.key() == key.1).cloned()
        })
    });
    let Some(bird) = bird.flatten() else {
        return;
    };
    let saved = SAVED.with(|s| s.clone());
    let end = clip.end;
    let sound = move |file| SavedSound { end, file };
    saved.update(|s| _ = s.insert(key.clone(), sound(None)));
    let recording = live_recording::Clip {
        samples: clip
            .samples
            .iter()
            .map(|&s| f32::from(s) / 32768.0)
            .collect(),
        sample_rate: clip.rate,
        facts: ClipFacts {
            started_ms: clip.end - clip.ms(),
            name_start: in_file_name(&bird.label.common),
            guano: vec![
                ("Species Auto ID", bird.label.scientific.clone()),
                ("Note", note_of(&bird)),
            ],
        },
    };
    let key = key.clone();
    spawn_local(async move {
        let file = live_recording::save_clip(state, recording).await;
        saved.update(|s| match file {
            // "Clear" was pressed meanwhile.
            Some(_) if !s.contains_key(&key) => {}
            Some(_) => _ = s.insert(key, sound(file)),
            None => _ = s.remove(&key),
        });
        if let Some(file) = file {
            say_saved(state, file);
        }
    });
}

/// Says where the recording `file` is. In a browser, and with "To memory", it is
/// only in the file list. When an app could not write the file, the page says so
/// already.
fn say_saved(state: AppState, file: u64) {
    let in_a_file = state.library.files().with_untracked(|files| {
        let file = files.iter().find(|f| f.id == file);
        file.is_some_and(|f| f.status == FileStatus::Saved)
    });
    let text = match untrack(|| record_to::chosen(state)) {
        _ if in_a_file => "Recording saved",
        RecordTo::Memory if state.is_tauri => "Added to Files, not saved yet",
        _ if state.is_tauri => return,
        RecordTo::Drive => "Added to Files",
        _ => "Added to Files, not downloaded yet",
    };
    state.show_info_toast(text);
}

/// "Rufous-faced Warbler, confidence 0.90, BirdNET+ V3.0".
fn note_of(b: &Bird) -> String {
    let (name, model) = (&b.label.common, b.method.info().name);
    format!("{name}, confidence {:.2}, {model}", b.best)
}

/// A species' name as a part of a file name: "Blyths_Reed_Warbler".
fn in_file_name(common: &str) -> String {
    let kept: String = (common.chars())
        .filter(|c| !matches!(c, '\'' | '\u{2019}'))
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join("_")
}

/// Begin the list of `track` again.
pub fn clear(track: Track) {
    if PLAYING.with(|p| p.with_untracked(|p| p.as_ref().is_some_and(|(of, _)| *of == track))) {
        stop();
    }
    CLIPS.with_borrow_mut(|c| c.retain(|(of, _), _| *of != track));
    forget_saved(|(of, _), _| *of == track);
    LISTS.with(|l| l.maybe_update(|l| l.remove(&track).is_some()));
}

/// The file `file` was closed.
pub fn file_closed(file: u64) {
    SENT.with(|s| s.borrow_mut().take_if(|s| s.track == Some(file)));
    clear(Some(file));
    // A row's recording: the row can be saved again.
    forget_saved(|_, sound| sound.file == Some(file));
}

fn forget_saved(which: impl Fn(&RowKey, &SavedSound) -> bool) {
    SAVED.with(|s| s.clone()).maybe_update(|s| {
        let before = s.len();
        s.retain(|k, sound| !which(k, sound));
        s.len() != before
    });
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
pub fn play_or_stop(state: AppState, key: &RowKey) {
    let now = js_sys::Date::now();
    let was = PLAYING.with(|p| p.get_untracked());
    stop();
    // The mic heard the sound up to here.
    let window_ms = 5000.0;
    if was.is_some() {
        QUIET_UNTIL.set(now + window_ms);
    }
    if was.as_ref() == Some(key) {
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
    PLAYING.with(|p| p.set(Some(key.clone())));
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
    fn a_surer_sound_of_the_saved_call_counts_as_saved() {
        let sound = |file| SavedSound {
            end: 10_000.0,
            file,
        };
        assert_eq!(sound(None).of(10_000.0, 3000.0), Saved::Saving);
        assert_eq!(sound(Some(4)).of(10_000.0, 3000.0), Saved::As(4));
        assert_eq!(sound(Some(4)).of(12_900.0, 3000.0), Saved::As(4));
        // The bird called again.
        assert_eq!(sound(Some(4)).of(13_000.0, 3000.0), Saved::No);
    }

    #[test]
    fn a_short_sound_is_replaced_by_one_that_has_all_of_it() {
        // The mic opened at 0 ms, and the reading of the first 500 ms came first.
        let first = (500.0, 500.0);
        assert!(has_more_than((1500.0, 1500.0), first));
        assert!(has_more_than((3100.0, 3000.0), first));
        // It began after the first call.
        assert!(!has_more_than((9000.0, 3000.0), first));
        assert!(!has_more_than((600.0, 500.0), first));
    }

    #[test]
    fn a_name_is_part_of_a_file_name() {
        assert_eq!(in_file_name("Rufous-faced Warbler"), "Rufous-faced_Warbler");
        assert_eq!(in_file_name("Blyth's Reed Warbler"), "Blyths_Reed_Warbler");
        assert_eq!(
            in_file_name("Owl/Nightjar: sp. (east)"),
            "Owl_Nightjar_sp_east"
        );
        assert_eq!(
            in_file_name("M\u{f6}nchsgrasm\u{fc}cke"),
            "M\u{f6}nchsgrasm\u{fc}cke"
        );
    }

    #[test]
    fn sounds_are_limited_over_all_lists() {
        // The first list has a sure bird and a low one, the second is newer.
        let old = list(&[(0.0, "sure", 0.9), (5.0, "low", 0.2)]);
        let new = list(&[(20.0, "a", 0.9), (30.0, "b", 0.9)]);
        let lists = HashMap::from([(Some(1), old), (Some(2), new)]);
        let all = || -> HashMap<RowKey, ()> {
            let rows = |(track, h): (&Track, &Heard)| {
                let track = *track;
                (h.birds.iter())
                    .map(move |b| ((track, b.key()), ()))
                    .collect::<Vec<_>>()
            };
            lists.iter().flat_map(rows).collect()
        };
        let left = |most: usize| {
            let mut clips = all();
            // Its list was cleared.
            clips.insert((Some(3), "gone".into()), ());
            limit(&mut clips, &lists, most);
            let mut names: Vec<_> = (clips.into_keys())
                .map(|(_, k)| k.rsplit('/').next().unwrap_or_default().to_string())
                .collect();
            names.sort();
            names
        };
        assert_eq!(left(4), ["a", "b", "low", "sure"]);
        assert_eq!(left(3), ["a", "b", "sure"]);
        assert_eq!(left(1), ["b"]);
    }

    #[test]
    fn low_birds_are_limited_and_sure_ones_are_not() {
        let mut h = Heard::default();
        for i in 0..100 {
            let score = if i < 50 { 0.9 } else { 0.2 };
            h.add(
                f64::from(i),
                3000.0,
                Method::BirdNet,
                0.5,
                found(&i.to_string(), score),
            );
        }
        assert_eq!(h.birds.iter().filter(|b| b.low).count(), LOW_MAX);
        assert_eq!(h.birds.iter().filter(|b| !b.low).count(), 50);
    }
}
