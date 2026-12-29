//! Readings of a file for the views of the play position
//! (`crate::live_embedding`), kept so that no part of a recording is analysed
//! twice.
//!
//! What answers. For the window the play position asks for, [`stored`] gives
//! the nearest stored one, and the model runs only when there is none near
//! enough ([`find`]):
//!
//! - once Analyse has covered the whole recording, the nearest of its windows
//!   always answers, and nothing is added to its results;
//! - where Analyse stopped part way, one of its windows at most half the step
//!   between them away;
//! - elsewhere, a reading made while the file played, for the part it played
//!   through then ([`Heard`]), or at most [`LIVE_REACH_S`] away.
//!
//! Which readings are made. The current file's own samples (the mono mix, or
//! the chosen channels of a file with more than 2, at the file's sample rate,
//! as Analyse reads them), for the window that ends at the playhead, which is
//! in file seconds in every playback mode. Time expansion, pitch shift,
//! heterodyne, filters and the other playback settings change what is heard,
//! never the samples read. While a file plays, the window starts on a grid of
//! [`GRID_S`] in file time ([`snap_start`]). The audio is cut with
//! `oversample_ipc::classifier::live_cut`, which gives the window the samples
//! Analyse gives a window with the same start, and the worker works out the
//! top classes as for Analyse, so a kept reading is the one Analyse makes.
//!
//! Where they go. With the live view of the Call detection tab on, into the
//! file's results for BirdNET V2.4, BirdNET+ V3.0 or Perch 2.0 ([`keep`]), so
//! the rows above the spectrogram, the overlay, the overview marks and Sound
//! groups fill in wherever the file has been played, without Analyse. Kept
//! apart from the results ([`keep_apart`]): readings for the Latent space
//! box, the Live explorer or an MP4 export alone, and those from before a
//! whole window has played (zero-padded at the front, which Analyse never
//! does). A timeline's are not kept. The live mic's go into the results of the
//! recording made from its sound, when that ends (`super::mic_readings`).
//!
//! When. Readings wait here and go into `results` at most every
//! [`FLUSH_MS`], and at once when playback stops, the file changes or the live
//! view restarts ([`flush`]). [`stored`] looks at the waiting readings too.

use super::types::WindowScores;
use super::{catalog, ClassifierRun, Method, RunKey, Score};
use crate::channel_choice::MeasuredChannels;
use crate::state::{AppState, ClassifierStateStoreFields};
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// Grid of window starts while a file plays, in seconds: the window read is
/// the one starting at the last grid point a whole window before the
/// playhead. The live view's model reads about 4 times a second (BirdNET),
/// so this keeps about one reading per grid point at normal speed, and lands
/// on Analyse's window starts for steps of 0.5, 1, 3 and 5 s.
pub const GRID_S: f64 = 0.25;

/// How far from its start a reading made while playing answers for another
/// window, outside the parts played through ([`Heard`]).
pub const LIVE_REACH_S: f64 = GRID_S / 2.0;

/// Shortest gap between two moves of waiting readings into `results`, in ms.
/// Each move redraws the rows, the overlay and the lists.
pub const FLUSH_MS: f64 = 500.0;

/// A reading on its way into a file's results, or kept apart from them.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// The file, and the channels read of it.
    pub channels: MeasuredChannels,
    pub method: Method,
    /// The file's sample rate when its audio was read.
    pub source_rate: u32,
    /// The window in the file, in seconds. A start before 0 is a window
    /// zero-padded at the front.
    pub start_s: f64,
    pub end_s: f64,
    /// The best `TOP_K` classes, as Analyse gives them.
    pub top: Vec<Score>,
    pub embedding: Vec<f32>,
}

thread_local! {
    static WAITING: RefCell<Vec<Reading>> = const { RefCell::new(Vec::new()) };
    static LAST_FLUSH: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
    /// Readings that are not in the results ([`keep_apart`]).
    static APART: RefCell<HashMap<RunKey, Vec<Reading>>> = RefCell::new(HashMap::new());
    static HEARD: RefCell<Heard> = RefCell::new(Heard::default());
}

/// The start of the window the live view reads while a file of `total_s`
/// seconds plays with the playhead at `playhead_s`, in file seconds: the last
/// grid point ([`GRID_S`]) at least `window_s` before the playhead, moved back
/// so the window ends inside the file. Before a whole window has played, and
/// in a file shorter than a window, it is negative: the window is padded with
/// zeros at the front. `None` until [`GRID_S`] of the file has played.
pub fn snap_start(playhead_s: f64, window_s: f64, total_s: f64) -> Option<f64> {
    let grid = |s: f64| (s / GRID_S + 1e-9).floor() * GRID_S;
    if !playhead_s.is_finite() {
        return None;
    }
    let end = playhead_s.min(total_s);
    let start = grid(end - window_s);
    (start + window_s > 1e-9).then_some(start)
}

/// Every class's score, from a stored reading's best classes with 0 for the
/// rest. `None` when `top` has a class past `classes`: another model's.
pub fn fill_scores(top: &[Score], classes: usize) -> Option<Vec<f32>> {
    let mut scores = vec![0.0; classes];
    for s in top {
        *scores.get_mut(s.class as usize)? = s.confidence;
    }
    Some(scores)
}

/// The parts of the recordings that the live view has read while they played.
/// A model takes longer for a reading than the time between two grid points,
/// so the readings of a part have gaps between them that depend on how fast
/// the device was and where Play started. A part played through once is done:
/// the nearest of its readings answers for every window in it.
///
/// In fast playback, two readings can start more than a window apart, with
/// sound between them that the model did not get. That part is done for
/// playback that is as fast or faster, and slower playback reads it.
#[derive(Debug, Default)]
pub struct Heard {
    /// Per run, in the order of their starts. Parts with the same
    /// `speed` are apart from each other.
    parts: HashMap<RunKey, Vec<Part>>,
    /// The present play, and the one before it, whose last reading may
    /// still be on its way.
    plays: Vec<Play>,
}

/// A part that was played through, as the window starts in it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    from: f64,
    to: f64,
    /// It is done for playback at this speed or faster, as a multiple of
    /// normal speed. 0: at every speed.
    speed: f64,
}

/// One go of playing, without a jump.
#[derive(Clone, Debug)]
struct Play {
    key: RunKey,
    /// The window starts it asked for, from the place where Play started, to
    /// the last.
    from: f64,
    to: f64,
    /// When it asked for `to` first (ms).
    at: f64,
    /// Its speed, as a multiple of normal speed.
    speed: f64,
    /// The start of the last window it showed a reading of.
    read: Option<f64>,
    ended: bool,
}

const SAME_S: f64 = 1e-6;

/// How long after Play its first reading is asked for, at most, in seconds: it
/// stands for what was played before it too. Later than that, the model was
/// loading and the start has no reading.
const FIRST_S: f64 = 2.0;

/// True when playing at `speed` times normal speed takes the window's start
/// from `from` to `to` (seconds) in `ms`. A grid step and some time are to
/// spare, because the playhead moves once a frame. More than that, or back, is
/// a jump: a click elsewhere in the recording.
fn plays_on(from: f64, to: f64, ms: f64, speed: f64) -> bool {
    let step = to - from;
    let most = GRID_S + 0.05 + speed * (ms.max(0.0) * 1.5 + 100.0) / 1000.0;
    step > -SAME_S && step <= most
}

/// True when playing at `speed` times normal speed goes from `from` to `to`
/// (seconds) in [`FIRST_S`] or less.
fn soon(from: f64, to: f64, speed: f64) -> bool {
    from <= to && to - from <= GRID_S + speed * FIRST_S
}

impl Heard {
    /// The file of `key` plays at `speed` times normal speed and asks for the
    /// window starting at `start_s`; `now` in ms. The window at the place where
    /// Play started has its start at `began_s`.
    pub fn playing(&mut self, key: RunKey, start_s: f64, began_s: f64, speed: f64, now: f64) {
        if let Some(p) = self.plays.last_mut().filter(|p| !p.ended && p.key == key) {
            if plays_on(p.to, start_s, now - p.at, speed.max(p.speed)) {
                if start_s > p.to + SAME_S {
                    p.to = start_s;
                    p.at = now;
                }
                p.speed = speed;
                return;
            }
        }
        self.stopped();
        self.plays.push(Play {
            key,
            from: if soon(began_s, start_s, speed) {
                began_s
            } else {
                start_s
            },
            to: start_s,
            at: now,
            speed,
            read: None,
            ended: false,
        });
        if self.plays.len() > 2 {
            self.plays.remove(0);
        }
    }

    /// Playback stopped: the last reading stands for the rest it played.
    pub fn stopped(&mut self) {
        let Some(p) = self.plays.last_mut().filter(|p| !p.ended) else {
            return;
        };
        p.ended = true;
        if let Some(read) = p.read {
            let (key, to, speed) = (p.key, p.to, p.speed);
            self.add(key, read, to, speed);
        }
    }

    /// The window starting at `start_s`, which playing the file of `key` asked
    /// for, has a reading: that of the window starting at `of_s`.
    pub fn read(&mut self, key: RunKey, start_s: f64, of_s: f64) {
        let Some(p) = self
            .plays
            .iter_mut()
            .rev()
            .find(|p| p.key == key && start_s >= p.from - SAME_S && start_s <= p.to + SAME_S)
        else {
            return;
        };
        let since = match p.read {
            Some(read) => read,
            None if soon(p.from, start_s, p.speed) => p.from,
            None => of_s,
        };
        let read = p.read.map_or(of_s, |read| read.max(of_s));
        p.read = Some(read);
        let (speed, rest) = (p.speed, p.ended.then_some(p.to));
        self.add(key, since, of_s, speed);
        if let Some(to) = rest {
            self.add(key, read, to, speed);
        }
    }

    /// A window of Analyse's answered what the present play asked for, so the
    /// readings before and after it do not stand for the part between them.
    pub fn analysed(&mut self) {
        if let Some(p) = self.plays.last_mut() {
            p.read = None;
        }
    }

    /// The windows starting between `from` and `to`, played at `speed` with a
    /// reading at one of the two or both, need no more readings.
    pub fn add(&mut self, key: RunKey, from: f64, to: f64, speed: f64) {
        let (mut from, mut to) = (from.min(to), from.max(to));
        // Up to a window apart, the two readings have all the sound between
        // them.
        let speed = if to - from <= key.1.window_secs() + SAME_S {
            0.0
        } else {
            speed
        };
        let parts = self.parts.entry(key).or_default();
        parts.retain(|p| {
            let apart = p.speed != speed || p.to < from - SAME_S || p.from > to + SAME_S;
            if !apart {
                from = from.min(p.from);
                to = to.max(p.to);
            }
            apart
        });
        let at = parts.partition_point(|p| p.from < from);
        parts.insert(at, Part { from, to, speed });
    }

    /// The part played through that a window starting at `start_s` is in, when
    /// it is done for playback at `speed` (0 for a paused reading).
    pub fn span(&self, key: RunKey, start_s: f64, speed: f64) -> Option<(f64, f64)> {
        self.parts
            .get(&key)?
            .iter()
            .filter(|p| start_s >= p.from - SAME_S && start_s <= p.to + SAME_S)
            // The same setting gives the same speed, a video's to a rounding.
            .filter(|p| p.speed <= speed * 1.01)
            .min_by(|a, b| a.speed.total_cmp(&b.speed))
            .map(|p| (p.from, p.to))
    }

    fn forget_file(&mut self, file: u64) {
        self.parts.retain(|key, _| key.0.file != file);
        self.plays.retain(|p| p.key.0.file != file);
    }
}

/// [`Heard::playing`] for this session's parts.
pub fn playing(key: RunKey, start_s: f64, began_s: f64, speed: f64, now: f64) {
    HEARD.with(|h| h.borrow_mut().playing(key, start_s, began_s, speed, now));
}

/// [`Heard::stopped`] for this session's parts.
pub fn stopped() {
    HEARD.with(|h| h.borrow_mut().stopped());
}

/// [`Heard::read`] for this session's parts.
pub fn read(key: RunKey, start_s: f64, of_s: f64) {
    HEARD.with(|h| h.borrow_mut().read(key, start_s, of_s));
}

/// [`Heard::analysed`] for this session's parts.
pub fn analysed() {
    HEARD.with(|h| h.borrow_mut().analysed());
}

/// [`Heard::add`] for this session's parts.
pub fn read_through(key: RunKey, from: f64, to: f64, speed: f64) {
    HEARD.with(|h| h.borrow_mut().add(key, from, to, speed));
}

/// A stored reading that answers for a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found<'a> {
    /// A window of the file's results.
    Window(&'a WindowScores),
    /// A reading on its way into the results.
    Waiting(&'a Reading),
    /// One kept apart from them.
    Apart(&'a Reading),
}

impl Found<'_> {
    /// Its window in the file, in seconds.
    pub fn times(&self) -> (f64, f64) {
        match self {
            Found::Window(w) => (w.start_s, w.end_s),
            Found::Waiting(r) | Found::Apart(r) => (r.start_s, r.end_s),
        }
    }
}

/// The stored reading that answers for the window `(key, source_rate,
/// start_s)`: the nearest in `waiting` (readings not in the results yet),
/// `apart` (this key's) and the file's `run`, of those near enough (see the
/// top of this file). `heard` is the part played through that the window is
/// in, if any.
pub fn find<'a>(
    waiting: &'a [Reading],
    apart: &'a [Reading],
    run: Option<&'a ClassifierRun>,
    heard: Option<(f64, f64)>,
    (key, source_rate, start_s): (RunKey, u32, f64),
) -> Option<Found<'a>> {
    let near = |s: f64| {
        (s - start_s).abs() <= LIVE_REACH_S + SAME_S
            || heard.is_some_and(|(a, b)| s >= a - SAME_S && s <= b + SAME_S)
    };
    let run = run.filter(|r| r.source_rate == source_rate);
    let window = run.and_then(|r| r.window_for(start_s, near));
    if run.is_some_and(|r| r.whole_file) {
        return window.map(Found::Window);
    }
    let of_key = |r: &&Reading| {
        (r.channels, r.method) == key && r.source_rate == source_rate && near(r.start_s)
    };
    window
        .map(Found::Window)
        .into_iter()
        .chain(waiting.iter().filter(of_key).map(Found::Waiting))
        .chain(apart.iter().filter(of_key).map(Found::Apart))
        .min_by(|a, b| {
            let away = |f: &Found| (f.times().0 - start_s).abs();
            away(a).total_cmp(&away(b))
        })
}

/// Give `use_it` the stored reading that answers for the window starting at
/// `start_s` of the file, channels and method in `key`, at `source_rate`
/// ([`find`]), and the embeddings of the run it may be in. `speed` is that of
/// playback ([`Heard::span`]). `None` when none answers: the model has to run.
fn with_found<R>(
    state: AppState,
    key: RunKey,
    source_rate: u32,
    start_s: f64,
    speed: f64,
    use_it: impl FnOnce(Found, &[f32]) -> Option<R>,
) -> Option<R> {
    let heard = HEARD.with(|h| h.borrow().span(key, start_s, speed));
    WAITING.with(|w| {
        APART.with(|a| {
            state.classifier.results().with_untracked(|results| {
                state.classifier.embeddings().with_untracked(|embeddings| {
                    let (w, a) = (w.borrow(), a.borrow());
                    let found = find(
                        &w,
                        a.get(&key).map_or(&[], Vec::as_slice),
                        results.get(&key),
                        heard,
                        (key, source_rate, start_s),
                    )?;
                    use_it(found, embeddings.get(&key).map_or(&[], Vec::as_slice))
                })
            })
        })
    })
}

/// The window (start and end in seconds) of the stored reading that answers
/// for the one starting at `start_s`, at the playback speed `speed`
/// ([`Heard::span`]); `None` when the model has to run.
pub fn stored_times(
    state: AppState,
    key: RunKey,
    source_rate: u32,
    start_s: f64,
    speed: f64,
) -> Option<(f64, f64)> {
    with_found(state, key, source_rate, start_s, speed, |f, _| {
        Some(f.times())
    })
}

/// A copy of a stored reading.
#[derive(Clone, Debug, PartialEq)]
pub struct Stored {
    pub top: Vec<Score>,
    pub embedding: Vec<f32>,
    pub start_s: f64,
    pub end_s: f64,
    /// A window of Analyse's, not a reading of the live view.
    pub analysed: bool,
    /// It is not in the file's results nor on its way there.
    pub apart: bool,
}

/// The stored reading that answers for the window starting at `start_s`; see
/// [`stored_times`].
pub fn stored(
    state: AppState,
    key: RunKey,
    source_rate: u32,
    start_s: f64,
    speed: f64,
) -> Option<Stored> {
    with_found(state, key, source_rate, start_s, speed, |f, embeddings| {
        let (start_s, end_s) = f.times();
        let (top, embedding) = match f {
            Found::Window(w) => {
                let e = super::types::embedding(embeddings, key.1, w.slot as usize)?;
                (&w.top, e)
            }
            Found::Waiting(r) | Found::Apart(r) => (&r.top, r.embedding.as_slice()),
        };
        Some(Stored {
            top: top.clone(),
            embedding: embedding.to_vec(),
            start_s,
            end_s,
            analysed: matches!(f, Found::Window(w) if !w.live),
            apart: matches!(f, Found::Apart(_)),
        })
    })
}

/// Keep `reading`. It goes into the results with the next move, at most
/// [`FLUSH_MS`] after the last one; `now` is `performance.now()`.
pub fn keep(state: AppState, reading: Reading, now: f64) {
    WAITING.with(|w| w.borrow_mut().push(reading));
    if flush_due(now, LAST_FLUSH.with(Cell::get)) {
        flush(state, now);
    }
}

/// Put `readings` into the results now.
pub fn keep_all(state: AppState, readings: Vec<Reading>) {
    WAITING.with(|w| w.borrow_mut().extend(readings));
    flush(state, LAST_FLUSH.with(Cell::get));
}

/// Keep `reading` apart from the file's results, in time order.
pub fn keep_apart(reading: Reading) {
    APART.with(|a| {
        let mut a = a.borrow_mut();
        let list = a.entry((reading.channels, reading.method)).or_default();
        let at = list.partition_point(|r| r.start_s < reading.start_s - SAME_S);
        if list
            .get(at)
            .is_none_or(|r| r.start_s > reading.start_s + SAME_S)
        {
            list.insert(at, reading);
        }
    });
}

/// Take the reading of the window starting at `start_s` out of those kept
/// apart, to go into the results ([`keep`]).
pub fn take_apart(key: RunKey, start_s: f64) -> Option<Reading> {
    APART.with(|a| {
        let mut a = a.borrow_mut();
        let list = a.get_mut(&key)?;
        let at = list
            .iter()
            .position(|r| (r.start_s - start_s).abs() < SAME_S)?;
        Some(list.remove(at))
    })
}

/// True when a reading kept at `now` moves the waiting ones into the
/// results: [`FLUSH_MS`] or more after the last move at `last` (ms).
pub fn flush_due(now: f64, last: f64) -> bool {
    now - last >= FLUSH_MS
}

/// True while readings wait to go into the results.
pub fn waiting() -> bool {
    WAITING.with(|w| !w.borrow().is_empty())
}

/// Move the waiting readings into the results now.
pub fn flush(state: AppState, now: f64) {
    LAST_FLUSH.with(|l| l.set(now));
    let readings = WAITING.with(|w| std::mem::take(&mut *w.borrow_mut()));
    if readings.is_empty() {
        return;
    }
    let mut embeddings = state
        .classifier
        .embeddings()
        .try_update_untracked(std::mem::take)
        .unwrap_or_default();
    let mut changed = false;
    state.classifier.results().maybe_update(|results| {
        changed = merge(results, &mut embeddings, readings, new_run);
        changed
    });
    state.classifier.embeddings().maybe_update(|m| {
        *m = embeddings;
        changed
    });
}

/// Drop the readings of file `file` that are not in the results, and what is
/// known of the parts played.
pub fn forget_file(file: u64) {
    WAITING.with(|w| w.borrow_mut().retain(|r| r.channels.file != file));
    APART.with(|a| a.borrow_mut().retain(|key, _| key.0.file != file));
    HEARD.with(|h| h.borrow_mut().forget_file(file));
}

/// The run a file's first kept reading starts for `method`: the same as
/// Analyse starts with for windows end to end, with no windows. `None` for a
/// method the live view does not run, or before its labels are read.
fn new_run(r: &Reading) -> Option<ClassifierRun> {
    let choice = match r.method {
        Method::BirdNet => catalog::ModelChoice::BirdNet,
        Method::Perch => catalog::ModelChoice::Perch,
        Method::BirdNetV3 => catalog::ModelChoice::BirdNetV3,
        Method::Bats => return None,
    };
    let labels = super::cached_method_labels(r.method)?;
    let (backbone, head) = super::model_files(choice);
    Some(ClassifierRun::empty(
        r.method,
        None,
        backbone,
        head,
        r.source_rate,
        labels,
        r.method.window_secs(),
    ))
}

/// Put `readings` into `results` and `embeddings`, each marked as the live
/// view's, starting a run with `new_run` for a key with none.
/// A reading is left out when its run is of the file at another sample rate,
/// already covers the whole recording, or has a window with its start. Returns
/// true when any went in.
pub fn merge(
    results: &mut HashMap<RunKey, ClassifierRun>,
    embeddings: &mut HashMap<RunKey, Vec<f32>>,
    readings: Vec<Reading>,
    mut new_run: impl FnMut(&Reading) -> Option<ClassifierRun>,
) -> bool {
    let mut changed = false;
    for r in readings {
        let key = (r.channels, r.method);
        if !results.contains_key(&key) {
            let Some(run) = new_run(&r) else { continue };
            results.insert(key, run);
            embeddings.insert(key, Vec::new());
            changed = true;
        }
        let Some(run) = results.get_mut(&key) else {
            continue;
        };
        if run.source_rate != r.source_rate || run.whole_file {
            continue;
        }
        let emb = embeddings.entry(key).or_default();
        if let Some(i) = run.insert_reading(emb, r.start_s, r.end_s, r.top, &r.embedding) {
            run.windows[i].live = true;
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classifier::types::cells_secs;
    use std::sync::Arc;

    #[test]
    fn a_reading_starts_on_the_grid_a_window_before_the_playhead() {
        let of = |playhead: f64, window: f64| snap_start(playhead, window, 60.0);
        assert_eq!(of(f64::NAN, 3.0), None);
        assert_eq!(of(3.0, 3.0), Some(0.0));
        assert_eq!(of(3.24, 3.0), Some(0.0));
        assert_eq!(of(3.25, 3.0), Some(0.25));
        assert_eq!(of(10.6, 3.0), Some(7.5));
        assert_eq!(of(10.6, 5.0), Some(5.5));
        // Before a whole window has played, it starts before the file.
        assert_eq!(of(0.2, 3.0), None);
        assert_eq!(of(0.25, 3.0), Some(-2.75));
        assert_eq!(of(2.9, 3.0), Some(-0.25));
        // The window ends inside the file, whatever the playhead says.
        assert_eq!(snap_start(61.0, 3.0, 60.1), Some(57.0));
        assert_eq!(snap_start(2.0, 3.0, 1.3), Some(-1.75));
        // The playhead runs at a quarter speed (time expansion): the same
        // window for a second of playback, then the next.
        let starts: Vec<f64> = (0..8)
            .filter_map(|k| of(12.0 + k as f64 * 0.0625, 3.0))
            .collect();
        assert_eq!(starts, vec![9.0, 9.0, 9.0, 9.0, 9.25, 9.25, 9.25, 9.25]);
    }

    /// A playhead that moves on by the time between readings (a little over
    /// the model's 250 ms) gives a reading for most grid points, never two at
    /// one, and every start is a whole window behind the playhead, at most
    /// one grid step more.
    #[test]
    fn readings_while_playing_follow_the_playhead() {
        let mut last = None;
        let mut t = 3.0;
        while t < 30.0 {
            let s = snap_start(t, 3.0, 60.0).unwrap();
            let behind = t - 3.0 - s;
            assert!(behind > -1e-6 && behind < GRID_S + 1e-6, "{t} {s}");
            assert_ne!(Some(s), last);
            last = Some(s);
            t += 0.27;
        }
    }

    /// Readings about 4 times a second move into the results about twice a
    /// second, 2 at a time; the first goes in at once.
    #[test]
    fn readings_move_into_the_results_at_most_twice_a_second() {
        let mut last = f64::NEG_INFINITY;
        let mut moves = Vec::new();
        let mut waiting = 0;
        for k in 0..40 {
            let now = 1000.0 + k as f64 * 260.0;
            waiting += 1;
            if flush_due(now, last) {
                moves.push(waiting);
                waiting = 0;
                last = now;
            }
        }
        assert_eq!(moves[0], 1);
        assert!(moves[1..].iter().all(|&n| n == 2), "{moves:?}");
        // 40 readings over 10.4 s: 20 moves (the last reading waits).
        assert_eq!(moves.len(), 20);
        assert!(!flush_due(1000.0 + FLUSH_MS - 1.0, 1000.0));
        assert!(flush_due(1000.0 + FLUSH_MS, 1000.0));
    }

    fn score(class: u16, confidence: f32) -> Score {
        Score::new(class, confidence)
    }

    #[test]
    fn stored_scores_fill_in_with_zeros() {
        let mut top: Vec<Score> = (0..10).map(|k| score(k, 0.5 - k as f32 * 0.02)).collect();
        // However high the 10th best is.
        let full = fill_scores(&top, 6522).unwrap();
        assert_eq!(full.len(), 6522);
        assert_eq!((full[0], full[100]), (0.5, 0.0));
        assert!((full[9] - 0.32).abs() < 1e-6);
        // Digital silence: scored, and nothing in it.
        assert_eq!(fill_scores(&[], 3), Some(vec![0.0; 3]));
        // A class number past the model's classes: not this model's reading.
        top[0].class = 7000;
        assert_eq!(fill_scores(&top, 6522), None);
    }

    fn labels() -> Arc<Vec<crate::classifier::SpeciesLabel>> {
        Arc::new(crate::classifier::types::parse_labels("A a_A\nB b_B\n"))
    }

    fn run_for(r: &Reading) -> Option<ClassifierRun> {
        Some(ClassifierRun::empty(
            r.method,
            None,
            &catalog::BACKBONE,
            None,
            r.source_rate,
            labels(),
            r.method.window_secs(),
        ))
    }

    fn reading(file_id: u64, start_s: f64, class: u16) -> Reading {
        Reading {
            channels: MeasuredChannels::mono(file_id),
            method: Method::BirdNet,
            source_rate: 44_100,
            start_s,
            end_s: start_s + 3.0,
            top: vec![score(class, 0.8)],
            embedding: vec![class as f32; Method::BirdNet.embedding_len()],
        }
    }

    /// The first readings of a file start a run that is the same shape as
    /// Analyse's, says no more than it knows (not the whole file, not
    /// complete, no step asked for), and counts time only where it has
    /// readings.
    #[test]
    fn readings_start_a_run_that_claims_only_what_was_played() {
        let mut results = HashMap::new();
        let mut embeddings = HashMap::new();
        let readings: Vec<Reading> = (0..8)
            .map(|k| reading(7, 20.0 + k as f64 * 0.25, 1))
            .collect();
        assert!(merge(&mut results, &mut embeddings, readings, run_for));
        let key = (MeasuredChannels::mono(7), Method::BirdNet);
        let run = &results[&key];
        assert!(!run.whole_file && !run.complete);
        assert_eq!(run.step_secs, run.window_secs);
        assert_eq!(run.spacing_secs, run.window_secs);
        assert_eq!(run.windows.len(), 8);
        assert!(run.windows.iter().all(|w| w.live));
        assert_eq!(run.analysed_windows(), 0);
        // 20 s to 24.75 s were heard: that much time, no more.
        let c = run.cells();
        assert_eq!(c.first().unwrap().0, 20.0);
        assert_eq!(c.last().unwrap().1, 24.75);
        assert!((cells_secs(c.iter()) - 4.75).abs() < 1e-9);
        assert!(run.overlapping());
        assert_eq!(
            embeddings[&key].len(),
            8 * Method::BirdNet.embedding_len()
        );
    }

    #[test]
    fn readings_go_in_once_and_only_into_a_run_of_the_same_audio() {
        let mut results = HashMap::new();
        let mut embeddings = HashMap::new();
        assert!(merge(
            &mut results,
            &mut embeddings,
            vec![reading(1, 3.0, 0)],
            run_for
        ));
        // The same start again (a part played twice): nothing new.
        assert!(!merge(
            &mut results,
            &mut embeddings,
            vec![reading(1, 3.01, 1)],
            run_for
        ));
        // The file's rate changed since (a rate correction): left out.
        let mut other = reading(1, 9.0, 1);
        other.source_rate = 441_000;
        assert!(!merge(&mut results, &mut embeddings, vec![other], run_for));
        // A method the live view does not keep: no run is started.
        let mut bats = reading(2, 0.0, 0);
        bats.method = Method::Bats;
        assert!(!merge(&mut results, &mut embeddings, vec![bats], |_| None));
        assert_eq!(results.len(), 1);
        let run = &results[&(MeasuredChannels::mono(1), Method::BirdNet)];
        assert_eq!(run.windows.len(), 1);
        assert_eq!(run.windows[0].top[0].class, 0);
    }

    const KEY: RunKey = (MeasuredChannels::mono(1), Method::BirdNet);

    /// The class of the reading that answers and its start.
    fn answer(f: Option<Found>) -> Option<(u16, f64)> {
        f.map(|f| {
            let top = match f {
                Found::Window(w) => &w.top,
                Found::Waiting(r) | Found::Apart(r) => &r.top,
            };
            (top[0].class, f.times().0)
        })
    }

    /// Which stored reading is shown instead of running the model.
    #[test]
    fn stored_readings_are_found_wherever_they_are() {
        let mut results = HashMap::new();
        let mut embeddings = HashMap::new();
        merge(
            &mut results,
            &mut embeddings,
            vec![reading(1, 6.0, 4)],
            run_for,
        );
        let waiting = vec![reading(1, 2.5, 7)];
        let apart = vec![reading(1, -1.75, 8)];
        let look = |start: f64, rate: u32| {
            answer(find(
                &waiting,
                &apart,
                results.get(&KEY),
                None,
                (KEY, rate, start),
            ))
        };
        // Waiting to go into the results, in them, and kept apart from them.
        assert_eq!(look(2.5, 44_100), Some((7, 2.5)));
        assert_eq!(look(6.0, 44_100), Some((4, 6.0)));
        assert_eq!(look(-1.75, 44_100), Some((8, -1.75)));
        // Half a grid step from its start, and more.
        assert_eq!(look(6.12, 44_100), Some((4, 6.0)));
        assert_eq!(look(6.25, 44_100), None);
        // The file at another sample rate (a rate correction since).
        assert_eq!(look(6.0, 441_000), None);
        assert_eq!(look(2.5, 441_000), None);
        assert_eq!(look(-1.75, 441_000), None);
        // Another file.
        let other = (MeasuredChannels::mono(2), Method::BirdNet);
        assert_eq!(find(&waiting, &[], None, None, (other, 44_100, 2.5)), None);
    }

    /// Once Analyse has covered the recording its nearest window answers for
    /// every moment, and nothing is added to it.
    #[test]
    fn a_whole_run_answers_everywhere_and_does_not_change() {
        let mut results = HashMap::new();
        let mut embeddings = HashMap::new();
        merge(
            &mut results,
            &mut embeddings,
            vec![reading(1, 4.25, 4)],
            run_for,
        );
        {
            let run = results.get_mut(&KEY).unwrap();
            let e = embeddings.get_mut(&KEY).unwrap();
            // Digital silence at 3 s: no classes.
            for (s, end, top) in [
                (0.0, 3.0, vec![score(1, 0.9)]),
                (3.0, 6.0, Vec::new()),
                (6.0, 9.0, vec![score(1, 0.7)]),
                (9.0, 10.5, vec![score(2, 0.7)]),
            ] {
                run.insert_reading(e, s, end, top, &[1.0; 1024]);
            }
            run.whole_file = true;
        }
        // Kept from an MP4 export before the Analyse.
        let apart = vec![reading(1, 7.25, 6)];
        let look = |start: f64| {
            find(&[], &apart, results.get(&KEY), None, (KEY, 44_100, start)).map(|f| f.times().0)
        };
        let mut t = -3.0;
        while t <= 10.5 {
            let got = look(t).expect("always a window");
            assert!(t < 0.0 || (got - t).abs() <= 1.5 + 1e-9, "{t}: {got}");
            t += 0.125;
        }
        assert_eq!(look(-2.0), Some(0.0));
        assert_eq!(look(2.5), Some(3.0));
        assert_eq!(look(7.25), Some(6.0));
        assert_eq!(look(10.0), Some(9.0));
        // A reading that was under way when the Analyse finished.
        let before = results.clone();
        let late = vec![reading(1, 1.5, 3)];
        assert!(!merge(&mut results, &mut embeddings, late, run_for));
        assert_eq!(results, before);
    }

    /// A recording of 200 s that plays, and the model reading it.
    #[derive(Default)]
    struct Listener {
        heard: Heard,
        stored: Vec<Reading>,
        /// Milliseconds since the first play began.
        now: f64,
    }

    impl Listener {
        /// Plays from `from` to `to` seconds at `speed`, with the model taking
        /// `model_s` for a reading. Gives how many readings it made and how
        /// far a window shown was from the one asked for, at most.
        fn play(&mut self, (from, to): (f64, f64), speed: f64, model_s: f64) -> (usize, f64) {
            let (mut runs, mut furthest) = (0, 0.0f64);
            let mut under_way: Option<(f64, f64)> = None;
            let mut shown_at = f64::NEG_INFINITY;
            let start = self.now;
            let began = snap_start(from, 3.0, 200.0).unwrap_or(-3.0);
            // The first look at the playhead comes at any moment of a tick.
            self.now += 20.0 + (start * 7.0) % 30.0;
            loop {
                let t = (from + (self.now - start) / 1000.0 * speed).min(to);
                if let Some((s, _)) = under_way.take_if(|(_, at)| self.now >= *at) {
                    self.stored.push(reading(1, s, 0));
                    self.heard.read(KEY, s, s);
                }
                let Some(s) = snap_start(t, 3.0, 200.0) else {
                    self.now += 50.0;
                    continue;
                };
                self.heard.playing(KEY, s, began, speed, self.now);
                // Playback has stopped: nothing more is asked for.
                if t >= to {
                    break;
                }
                // At most two readings a second, stored ones too.
                if under_way.is_none() && self.now - shown_at >= 500.0 {
                    shown_at = self.now;
                    let part = self.heard.span(KEY, s, speed);
                    if let Some(f) = find(&self.stored, &[], None, part, (KEY, 44_100, s)) {
                        let of = f.times().0;
                        furthest = furthest.max((of - s).abs());
                        self.heard.read(KEY, s, of);
                    } else {
                        under_way = Some((s, self.now + model_s * 1000.0));
                        runs += 1;
                    }
                }
                self.now += 50.0;
            }
            self.heard.stopped();
            // The answer to the last request comes after the stop.
            if let Some((s, _)) = under_way {
                self.stored.push(reading(1, s, 0));
                self.heard.read(KEY, s, s);
            }
            self.now += 3000.0;
            (runs, furthest)
        }
    }

    /// Playing a part twice: the readings of the first time answer for the
    /// whole part, at whatever times the second asks for them.
    #[test]
    fn a_part_played_through_is_read_once() {
        let mut l = Listener::default();
        // A slow device: a reading every 0.8 s.
        let (first, _) = l.play((0.0, 20.0), 1.0, 0.8);
        assert!((20..=28).contains(&first), "{first}");
        assert_eq!(l.play((0.1, 20.0), 1.0, 0.8).0, 0);
        let (again, furthest) = l.play((7.33, 19.0), 1.0, 0.8);
        assert_eq!(again, 0);
        assert!(furthest <= 0.8 + GRID_S, "{furthest}");
        // On past the end of the part: only the new seconds.
        let (more, _) = l.play((15.0, 25.0), 1.0, 0.8);
        assert!((5..=8).contains(&more), "{more}");
        assert_eq!(l.play((0.0, 25.0), 1.0, 0.8).0, 0);
        // A part never played.
        assert!(l.play((40.0, 42.0), 1.0, 0.8).0 >= 2);
        assert_eq!(l.play((40.0, 42.0), 1.0, 0.8).0, 0);
    }

    /// Time expansion the other way round: up to 256 times faster than the
    /// recording, and the model gets only a part of the sound.
    #[test]
    fn a_part_played_fast_is_read_once_at_that_speed() {
        for speed in [2.0, 4.0, 5.0, 10.0, 16.0, 64.0, 256.0] {
            for model_s in [0.1, 0.4, 0.9, 2.5] {
                let mut l = Listener::default();
                let (first, _) = l.play((0.0, 200.0), speed, model_s);
                assert!(first >= 1, "{speed} {model_s}");
                for _ in 0..3 {
                    let again = l.play((0.0, 200.0), speed, model_s).0;
                    assert_eq!(again, 0, "{speed} {model_s} {first}");
                }
                // Faster playback skips more: nothing new to read.
                assert_eq!(l.play((0.0, 200.0), speed * 1.5, model_s).0, 0);
                // At normal speed a window shown has sound of the 3 s asked
                // for: the model reads what was skipped, once.
                let (_, furthest) = l.play((0.0, 200.0), 1.0, model_s);
                assert!(furthest <= 3.0, "{speed} {model_s} {furthest}");
                assert_eq!(l.play((0.0, 200.0), 1.0, model_s).0, 0);
                assert_eq!(l.play((0.0, 200.0), speed, model_s).0, 0);
            }
        }
    }

    /// The model still loads when Play is pressed: the seconds before its first
    /// reading are read the next time.
    #[test]
    fn a_start_without_a_reading_is_not_done() {
        let mut h = Heard::default();
        for k in 0..60 {
            h.playing(KEY, 10.0 + k as f64 * 0.25, 10.0, 1.0, k as f64 * 250.0);
        }
        h.read(KEY, 24.0, 24.0);
        assert_eq!(h.span(KEY, 23.5, 1.0), None);
        assert_eq!(h.span(KEY, 24.0, 1.0), Some((24.0, 24.0)));
        h.stopped();
        assert_eq!(h.span(KEY, 24.7, 1.0), Some((24.0, 24.75)));
        // Loaded in time: the first reading stands for the start.
        h.playing(KEY, 40.25, 40.0, 1.0, 20_000.0);
        h.playing(KEY, 40.5, 40.0, 1.0, 20_250.0);
        h.read(KEY, 40.5, 40.5);
        assert_eq!(h.span(KEY, 40.0, 1.0), Some((40.0, 40.5)));
    }

    #[test]
    fn a_jump_leaves_what_it_passed_over_unread() {
        let play = |h: &mut Heard, start: f64, now: f64| h.playing(KEY, start, 1.0, 1.0, now);
        let mut h = Heard::default();
        play(&mut h, 1.0, 0.0);
        h.read(KEY, 1.0, 1.0);
        play(&mut h, 1.5, 500.0);
        h.read(KEY, 1.5, 1.5);
        assert_eq!(h.span(KEY, 1.25, 1.0), Some((1.0, 1.5)));
        // A click further on in the recording while it plays.
        play(&mut h, 30.0, 550.0);
        h.read(KEY, 30.0, 30.0);
        assert_eq!(h.span(KEY, 20.0, 1.0), None);
        // And back.
        play(&mut h, 10.0, 600.0);
        h.read(KEY, 10.0, 10.0);
        play(&mut h, 10.5, 1100.0);
        // Its reading was lost: 10.5 has none until the next one in.
        assert_eq!(h.span(KEY, 10.5, 1.0), None);
        play(&mut h, 11.0, 1600.0);
        h.read(KEY, 11.0, 11.0);
        assert_eq!(h.span(KEY, 10.5, 1.0), Some((10.0, 11.0)));
        // The end of a play belongs to its last reading.
        play(&mut h, 11.5, 2100.0);
        h.stopped();
        assert_eq!(h.span(KEY, 11.5, 1.0), Some((10.0, 11.5)));
        assert_eq!(h.span(KEY, 11.75, 1.0), None);
        // Another file and other channels have their own.
        let other = (MeasuredChannels::mono(2), Method::BirdNet);
        assert_eq!(h.span(other, 10.5, 1.0), None);
        h.forget_file(1);
        assert_eq!(h.span(KEY, 10.5, 1.0), None);
    }

    /// Readings of two channels of a file go into two runs, and a window read
    /// from one channel is not given for the other.
    #[test]
    fn readings_of_other_channels_are_kept_apart() {
        use oversample_core::audio::source::ChannelView;
        let of = |c: u32, start_s: f64, class: u16| Reading {
            channels: MeasuredChannels {
                file: 1,
                view: ChannelView::Channel(c),
            },
            ..reading(1, start_s, class)
        };
        let key = |c: u32| (of(c, 0.0, 0).channels, Method::BirdNet);
        let mut results = HashMap::new();
        let mut embeddings = HashMap::new();
        let readings = vec![of(4, 3.0, 7), of(5, 3.0, 8), of(5, 6.0, 9)];
        assert!(merge(&mut results, &mut embeddings, readings, run_for));
        assert_eq!(results.len(), 2);
        assert_eq!(results[&key(4)].windows.len(), 1);
        assert_eq!(results[&key(5)].windows.len(), 2);
        let waiting = vec![of(4, 9.0, 3)];
        let look = |c: u32, start: f64| {
            answer(find(
                &waiting,
                &[],
                results.get(&key(c)),
                None,
                (key(c), 44_100, start),
            ))
        };
        assert_eq!(look(4, 3.0), Some((7, 3.0)));
        assert_eq!(look(5, 3.0), Some((8, 3.0)));
        assert_eq!(look(4, 6.0), None);
        // Waiting to go into the results.
        assert_eq!(look(4, 9.0), Some((3, 9.0)));
        assert_eq!(look(5, 9.0), None);
    }
}
