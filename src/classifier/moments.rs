//! What BirdNET+ V3.0 hears in each 1/3 s of the sound shown, for the Line
//! drawing box (`components::pip::drawing`).
//!
//! The model runs in a worker of its own ([`Lane::Drawing`]) while the box is
//! open, and reads ahead of the play position. It is not the live view's
//! worker (`crate::live_embedding`): that one runs the model picked in the
//! Call detection tab, reads the 3 s before the play position, and does not
//! run it where the file's results have the window already.

pub use super::worker::Stopped;
use super::worker::{self, Lane, Reply};
use super::{catalog, store, ClassifierError, Method};
use crate::pip::focus::{Focus, SoundKey, Why};
use crate::state::AppState;
use oversample_ipc::classifier::{live_cut, V3_EMBEDDING_LEN, V3_STEPS};
use oversample_ipc::layers::Layers;
use oversample_ipc::moments::{Place, Table, DETAILS, MIDDLE, PER_SECOND, PLACE};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

/// Moments read ahead of the play position: 10 s while playing, 2 s while
/// the drawing stands still.
const AHEAD_PLAYING: u32 = 30;
const AHEAD_STILL: u32 = 6;
/// Moments before it that the drawings use: 3 s, and 4 for the movement then.
pub const BEHIND: u32 = 13;
/// Sounds whose readings are kept.
const SOUNDS: usize = 6;

/// What the reader is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Loading,
    /// BirdNET+ V3.0 is not on this device yet.
    NeedsDownload,
    Ready,
    Failed(String),
}

/// The readings of one moment. Its place is the mean over the windows that
/// have it among their middle steps; a step at a window's edge is used until
/// there is one, and at a file's ends for good.
#[derive(Clone, Copy)]
struct Moment {
    sum: Place,
    windows: u32,
    middle: bool,
}

#[derive(Default)]
struct Readings {
    /// Windows read, by the moment each starts at.
    windows: HashSet<u32>,
    /// `None` where there is no sound for the model.
    moments: BTreeMap<u32, Option<Moment>>,
    /// What the model's earlier layers have of each moment, from one window:
    /// the one that has it nearest its middle, so that it does not depend on
    /// the order in which the windows are read.
    layers: BTreeMap<u32, (Centred, Rc<Layers>)>,
    /// Windows read whose layers were dropped: read again when they are wanted.
    bare: HashSet<u32>,
}

/// The most moments whose layers are kept, and how many of them stay when there
/// are more: 40 and 20 minutes. A minute has about 0.1 MB.
const LAYERS_MAX: usize = 7200;
const LAYERS_KEPT: u32 = 3600;

/// How far a step is from its window's middle one, then the window.
type Centred = (usize, u32);

impl Readings {
    fn add(&mut self, moment: u32, step: usize, place: Option<Place>) {
        let middle = MIDDLE.contains(&step);
        let Some(place) = place else {
            self.moments.entry(moment).or_insert(None);
            return;
        };
        match self.moments.get_mut(&moment) {
            Some(Some(m)) if m.middle == middle => {
                for (s, p) in m.sum.iter_mut().zip(place) {
                    *s += p;
                }
                m.windows += 1;
            }
            Some(Some(m)) if m.middle => {}
            _ => {
                self.moments.insert(
                    moment,
                    Some(Moment {
                        sum: place,
                        windows: 1,
                        middle,
                    }),
                );
            }
        }
    }

    /// `layers`: of the step alone, its times from the step's start.
    fn add_layers(&mut self, window: u32, step: usize, layers: Layers) {
        let (moment, centred) = (window + step as u32, (step.abs_diff(V3_STEPS / 2), window));
        if (self.layers.get(&moment)).is_none_or(|(old, _)| centred < *old) {
            self.layers.insert(moment, (centred, Rc::new(layers)));
        }
    }

    /// Window `window` is read, with its layers.
    fn has(&self, window: u32) -> bool {
        self.windows.contains(&window) && !self.bare.contains(&window)
    }

    /// Drop the layers far from moment `now` when there are too many.
    fn trim_layers(&mut self, now: u32) {
        if self.layers.len() <= LAYERS_MAX {
            return;
        }
        let (from, to) = (now.saturating_sub(LAYERS_KEPT / 2), now + LAYERS_KEPT / 2);
        self.layers.retain(|m, _| (from..=to).contains(m));
        let whole = |w: &&u32| **w >= from && **w + V3_STEPS as u32 <= to + 1;
        self.bare = self.windows.iter().filter(|w| !whole(w)).copied().collect();
    }

    /// The window to read next for a play position in moment `now` and the
    /// `ahead` moments after it, of a sound whose last whole window starts at
    /// moment `last`.
    fn next(&self, now: u32, last: u32, ahead: u32) -> Option<u32> {
        let until = now + ahead;
        let behind = now.saturating_sub(BEHIND);
        // One window every 1.67 s gives each moment one middle step. Then
        // the windows halfway between, for a second reading of each.
        [0, 2].into_iter().find_map(|phase| {
            (now..=until)
                .chain((behind..now).rev())
                .map(|m| window_with(m, phase).min(last))
                .find(|w| !self.has(*w))
        })
    }
}

/// The window that has `moment` among its middle steps, of those that start
/// every 5 moments from `phase` on; the first window for the sound's start.
fn window_with(moment: u32, phase: u32) -> u32 {
    let every = MIDDLE.len() as u32;
    moment
        .checked_sub(MIDDLE.start as u32 + phase)
        .map_or(0, |m| m / every * every + phase)
}

thread_local! {
    static READINGS: RefCell<Vec<(SoundKey, Readings)>> = const { RefCell::new(Vec::new()) };
    static TABLE: RefCell<Option<Rc<Table>>> = const { RefCell::new(None) };
    static NEXT_REQ: Cell<u32> = const { Cell::new(0) };
    static USERS: Cell<u32> = const { Cell::new(0) };
    /// Goes up with each new user, so that the wait after an earlier last user
    /// stops nothing.
    static USES: Cell<u32> = const { Cell::new(0) };
}

/// Start the worker and give it the model, for as long as there is an
/// [`InUse`].
pub async fn start(state: AppState) -> Status {
    if !store::is_downloaded(&catalog::BIRDNET_V3).await {
        // The model was deleted. The worker may still hold it from before
        // (`LOADED_FOR_MS`).
        if USERS.with(Cell::get) <= 1 {
            worker::terminate_in(Lane::Drawing);
        }
        return Status::NeedsDownload;
    }
    let loaded = async {
        if TABLE.with(|t| t.borrow().is_none()) {
            let table = crate::components::file_sidebar::fetch_bytes("v3-moments.bin")
                .await
                .ok()
                .and_then(|b| Table::parse(&b))
                .ok_or_else(|| ClassifierError::Worker {
                    message: "v3-moments.bin could not be read".into(),
                })?;
            TABLE.with(|t| *t.borrow_mut() = Some(Rc::new(table)));
        }
        // The last user may have gone meanwhile, with no worker to stop yet.
        if USERS.with(Cell::get) == 0 {
            return Err(Stopped::Superseded);
        }
        worker::ensure_started_in(Lane::Drawing, state).await?;
        worker::ensure_model_in(Lane::Drawing, &catalog::BIRDNET_V3).await
    };
    match loaded.await {
        Ok(()) => Status::Ready,
        Err(Stopped::Superseded) => Status::Loading,
        Err(Stopped::Failed(e)) => Status::Failed(e.to_string()),
    }
}

/// How long the model stays loaded after its last user has gone, ms. Opening
/// another recording closes the box and opens it again, and loading the model
/// takes seconds.
const LOADED_FOR_MS: i32 = 15_000;

/// Kept by each user of the readings: the box on screen and a video export.
/// The worker stops, and frees its memory, soon after the last one
/// ([`LOADED_FOR_MS`]). The readings are kept.
pub struct InUse(());

impl InUse {
    pub fn new() -> Self {
        USERS.with(|u| u.set(u.get() + 1));
        USES.with(|u| u.set(u.get().wrapping_add(1)));
        Self(())
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        USERS.with(|u| u.set(u.get() - 1));
        if USERS.with(Cell::get) == 0 {
            let uses = USES.with(Cell::get);
            wasm_bindgen_futures::spawn_local(async move {
                crate::web_util::sleep_ms(LOADED_FOR_MS).await;
                if USES.with(Cell::get) == uses {
                    worker::terminate_in(Lane::Drawing);
                }
            });
        }
    }
}

/// The moment `s` seconds from a sound's start is in.
pub fn moment_at(s: f64) -> u32 {
    (s.max(0.0) * f64::from(PER_SECOND)) as u32
}

/// The start of the last whole window of a sound of `end_s` seconds.
fn last_window(end_s: f64) -> u32 {
    moment_at(end_s - Method::BirdNetV3.window_secs())
}

/// The start of the window that has the end of a file of `end_s` seconds: up to
/// 1/3 s after the last whole one. A part under 10 ms is left out.
fn window_at_end(end_s: f64) -> u32 {
    let last = (end_s - Method::BirdNetV3.window_secs()) * f64::from(PER_SECOND);
    (last - 0.03).ceil().max(0.0) as u32
}

/// The window [`read`] would read next for `focus`, if any is missing.
pub fn wanted(focus: &Focus) -> Option<u32> {
    match focus.why {
        // The microphone's newest window, once there is a whole one.
        Why::Live => {
            let end_s = end_s(focus);
            let last = last_window(end_s);
            let new = end_s >= Method::BirdNetV3.window_secs() && !is_read(focus, last);
            new.then_some(last)
        }
        Why::Playing => next_window(focus, AHEAD_PLAYING),
        _ => next_window(focus, AHEAD_STILL),
    }
}

/// The same for a video's picture: only what that picture uses, so that the
/// drawing does not depend on how far the model has got.
pub fn wanted_for_picture(focus: &Focus) -> Option<u32> {
    let shown = around(moment_at(focus.at_s));
    next_window(focus, shown.end() - moment_at(focus.at_s))
}

fn end_s(focus: &Focus) -> f64 {
    focus.end as f64 / f64::from(focus.key.rate)
}

fn is_read(focus: &Focus, window: u32) -> bool {
    READINGS.with(|r| {
        let r = r.borrow();
        let of_sound = r.iter().find(|(k, _)| *k == focus.key);
        of_sound.is_some_and(|(_, r)| r.has(window))
    })
}

fn next_window(focus: &Focus, ahead: u32) -> Option<u32> {
    let end_s = end_s(focus);
    let last = match focus.key.file {
        Some(_) => window_at_end(end_s),
        None => last_window(end_s),
    };
    let now = moment_at(focus.at_s);
    READINGS.with(|r| match r.borrow().iter().find(|(k, _)| *k == focus.key) {
        Some((_, r)) => r.next(now, last, ahead),
        None => Readings::default().next(now, last, ahead),
    })
}

/// Read the window that starts at moment `window`. False when its sound is
/// not there yet or is no longer the one open.
pub async fn read(state: AppState, focus: &Focus, window: u32) -> Result<bool, Stopped> {
    let method = Method::BirdNetV3;
    let rate = focus.key.rate;
    let start_s = f64::from(window) / f64::from(PER_SECOND);
    // The last window can end a part of a sample after the sound, because
    // its start is rounded to a sample.
    let cut = live_cut(method, rate, start_s, focus.end)
        .or_else(|| live_cut(method, rate, start_s - 1e-4, focus.end));
    // With silence after it: the window at a file's end, and a sound shorter
    // than a window.
    let cut = cut.or_else(|| {
        let longer = focus.end + u64::from(rate);
        (window > 0 && focus.key.file.is_some())
            .then(|| live_cut(method, rate, start_s, longer))
            .flatten()
    });
    let whole = (method.window_secs() * 1.1 * f64::from(rate)) as u64;
    let (from, len, skip) = cut.map_or((0, whole, 0), |c| (c.from, c.len, c.skip));
    let there = len.min(focus.end.saturating_sub(from));
    let Some(mut samples) = focus.read(state, from, there as usize).await else {
        return Ok(false);
    };
    samples.resize(len as usize, 0.0);
    let req = NEXT_REQ.with(|n| {
        n.set(n.get().wrapping_add(1));
        n.get()
    });
    let Reply::Steps(steps) = worker::wait(worker::steps(req, rate, skip, &samples)?).await? else {
        return Ok(false);
    };
    let Some(table) = TABLE.with(|t| t.borrow().clone()) else {
        return Ok(false);
    };
    if !focus.is_open(state) {
        return Ok(false);
    }
    // The box on screen and a video may ask for the same window.
    if is_read(focus, window) {
        return Ok(true);
    }
    READINGS.with(|r| {
        let mut r = r.borrow_mut();
        let at = r.iter().position(|(k, _)| *k == focus.key);
        // The sound read last is at the end; the oldest one goes.
        let mut of_sound = at.map_or_else(|| (focus.key, Readings::default()), |i| r.remove(i));
        let first = of_sound.1.windows.insert(window);
        of_sound.1.bare.remove(&window);
        let (readings, layers) = steps.split_at(steps.len().min(V3_STEPS * V3_EMBEDDING_LEN));
        let layers = Layers::of(layers);
        for (k, reading) in readings.chunks_exact(V3_EMBEDDING_LEN).enumerate() {
            let place = table.place(k, reading);
            // A window read again for its layers is already in the mean.
            if first {
                of_sound.1.add(window + k as u32, k, place);
            }
            if let Some(layers) = layers.as_ref().filter(|_| place.is_some()) {
                of_sound.1.add_layers(window, k, layers.step(k));
            }
        }
        of_sound.1.trim_layers(window);
        r.push(of_sound);
        if r.len() > SOUNDS {
            r.remove(0);
        }
    });
    Ok(true)
}

/// [`Table::details`] of moment `m` of the sound `key`: all 0 where there
/// is no sound for the model, `None` when it is not read yet.
pub fn details(key: SoundKey, m: u32) -> Option<[f32; DETAILS]> {
    READINGS.with(|r| {
        let r = r.borrow();
        let moment = r.iter().find(|(k, _)| *k == key)?.1.moments.get(&m)?;
        let Some(moment) = moment else {
            return Some([0.0; DETAILS]);
        };
        let mut place: Place = [0.0; PLACE];
        for (p, s) in place.iter_mut().zip(moment.sum) {
            *p = s / moment.windows as f32;
        }
        TABLE.with(|t| t.borrow().as_ref().map(|t| t.details(&place)))
    })
}

/// What the model's earlier layers have of moment `m`, and the window it is
/// from. `None` when it is not read yet, where there is no sound, or when it is
/// still from the window `sent`.
pub fn layers(key: SoundKey, m: u32, sent: Option<u32>) -> Option<(u32, Rc<Layers>)> {
    READINGS.with(|r| {
        let r = r.borrow();
        let of_sound = r.iter().find(|(k, _)| *k == key)?;
        let ((_, window), layers) = of_sound.1.layers.get(&m)?;
        (sent != Some(*window)).then(|| (*window, layers.clone()))
    })
}

/// The moments the drawings use around `now`.
pub fn around(now: u32) -> std::ops::RangeInclusive<u32> {
    now.saturating_sub(BEHIND)..=now + 2
}

/// The sound of file `file` has changed, or the file is closed.
pub fn forget_file(file: u64) {
    READINGS.with(|r| r.borrow_mut().retain(|(k, _)| k.file != Some(file)));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads windows as the box does until none is missing.
    fn read_all(r: &mut Readings, now: u32, last: u32) -> Vec<u32> {
        let mut order = Vec::new();
        while let Some(w) = r.next(now, last, AHEAD_PLAYING) {
            order.push(w);
            r.windows.insert(w);
            for k in 0..9 {
                r.add(w + k as u32, k, Some([w as f32; PLACE]));
            }
            assert!(order.len() < 100, "{order:?}");
        }
        order
    }

    #[test]
    fn the_play_position_is_read_first_and_each_moment_from_middle_steps() {
        let mut r = Readings::default();
        let order = read_all(&mut r, 20, 300);
        assert_eq!(&order[..2], &[15, 20]);
        for m in 10..=50 {
            assert!(r.moments[&m].unwrap().middle, "moment {m}");
            assert!(r.moments[&m].unwrap().windows >= 2 || m == 10, "moment {m}");
        }
    }

    #[test]
    fn a_file_s_ends_use_the_edge_steps() {
        let mut r = Readings::default();
        // 5 s: the last window starts at moment 6 and ends with moment 14.
        read_all(&mut r, 0, 6);
        read_all(&mut r, 14, 6);
        for m in [0, 1, 13, 14] {
            assert!(!r.moments[&m].unwrap().middle, "moment {m}");
        }
        assert!((2..=12).all(|m| r.moments[&m].unwrap().middle));
        // One window only.
        let mut r = Readings::default();
        assert_eq!(read_all(&mut r, 3, 0), [0]);
    }

    #[test]
    fn a_middle_step_replaces_an_edge_step_and_silence() {
        let mut r = Readings::default();
        r.add(4, 8, Some([9.0; PLACE]));
        r.add(4, 4, Some([1.0; PLACE]));
        r.add(4, 8, Some([9.0; PLACE]));
        r.add(4, 3, Some([3.0; PLACE]));
        let m = r.moments[&4].unwrap();
        assert_eq!((m.windows, m.sum[0]), (2, 4.0));
        r.add(5, 4, None);
        assert!(r.moments[&5].is_none());
        r.add(5, 4, Some([1.0; PLACE]));
        assert!(r.moments[&5].is_some());
    }

    #[test]
    fn a_moment_s_layers_are_of_the_window_that_has_it_nearest_the_middle() {
        let of = |v: f32| Layers {
            textures: vec![v],
            strokes: Vec::new(),
        };
        let windows = [(5, 5), (8, 2), (10, 0), (6, 4)];
        for order in [[0, 1, 2, 3], [3, 2, 1, 0], [2, 3, 0, 1]] {
            let mut r = Readings::default();
            for (window, step) in order.map(|i: usize| windows[i]) {
                r.add_layers(window, step, of(window as f32));
            }
            assert_eq!(r.layers[&10].1.textures, [6.0]);
        }
    }

    #[test]
    fn a_video_s_picture_waits_for_both_readings_of_its_moments() {
        let mut r = Readings::default();
        let mut order = Vec::new();
        while let Some(w) = r.next(20, 300, 2) {
            order.push(w);
            r.windows.insert(w);
        }
        order.sort_unstable();
        // Every 5 moments, and the same 2 later, over moments 7 to 22.
        assert_eq!(order, [2, 5, 7, 10, 12, 15, 17, 20]);
    }

    #[test]
    fn a_file_s_last_window_has_its_end() {
        // Whole windows start at moment 21 at most in 10 s.
        assert_eq!(window_at_end(10.0), 21);
        assert_eq!(window_at_end(10.005), 21);
        assert_eq!(window_at_end(10.3), 22);
        assert_eq!(window_at_end(3.32), 1);
        assert_eq!((window_at_end(3.0), window_at_end(2.0)), (0, 0));
    }

    #[test]
    fn layers_far_away_are_dropped_and_read_again() {
        let mut r = Readings::default();
        let layers = || Layers {
            textures: Vec::new(),
            strokes: Vec::new(),
        };
        let mut read = |r: &mut Readings, w: u32| {
            r.windows.insert(w);
            r.bare.remove(&w);
            (0..9).for_each(|k| r.add_layers(w, k, layers()));
            r.trim_layers(w);
        };
        for w in (0..=8000).step_by(5) {
            read(&mut r, w);
        }
        assert!(r.layers.len() <= LAYERS_MAX);
        assert!(!r.has(0) && !r.layers.contains_key(&4));
        // Every moment near the newest has its layers, and every window that
        // is read has all of its own.
        assert!((7000..=8000).all(|m| r.layers.contains_key(&m)));
        for w in r.windows.iter().filter(|w| r.has(**w)) {
            assert!((*w..w + 9).all(|m| r.layers.contains_key(&m)), "window {w}");
        }
        assert_eq!(r.next(10, 9000, 2), Some(5));
        read(&mut r, 5);
        assert!(r.has(5) && r.layers.contains_key(&10));
    }
}
