//! What BirdNET+ V3.0 hears in each 1/3 s of the sound shown, for the Line
//! drawing box (`components::pip::drawing`) and the Abstract view
//! (`crate::abstract_view`).
//!
//! The model runs in a worker of its own ([`Lane::Drawing`]) while one of them
//! is open. For the box it reads ahead of the play position, for the view all
//! that is in view. It is not the live view's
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
/// Sounds whose readings are kept, at most, besides those in view ([`in_view`]).
/// Sounds other than the one read last go earlier when they all have more than
/// twice [`LAYERS_MAX`] moments.
const SOUNDS: usize = 64;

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
    /// Each window's own readings, of sound that is read slower ([`Focus::slow`]). See
    /// [`details_in`].
    by_window: BTreeMap<u32, Vec<Step>>,
    /// Windows read whose layers were dropped: read again when they are wanted.
    bare: HashSet<u32>,
    /// Which classes the model hears in each window (`oversample_ipc::who`), of
    /// those that were read while the Garden was open.
    who: BTreeMap<u32, Rc<[f32]>>,
}

/// What one window has of one of its moments. No place: there is no sound for the model.
struct Step {
    place: Option<Place>,
    layers: Option<Rc<Layers>>,
}

/// The most moments whose layers are kept, and how many of them stay when there
/// are more: 80 and 60 minutes. A minute has about 0.1 MB. It must be more than
/// twice what the Abstract view shows at once, or it would never be read whole.
const LAYERS_MAX: usize = 14_400;
const LAYERS_KEPT: u32 = 10_800;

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
    fn add_layers(&mut self, window: u32, step: usize, layers: Rc<Layers>) {
        let (moment, centred) = (window + step as u32, (step.abs_diff(V3_STEPS / 2), window));
        if (self.layers.get(&moment)).is_none_or(|(old, _)| centred < *old) {
            self.layers.insert(moment, (centred, layers));
        }
    }

    /// Moment `m` is read. False when its layers were dropped since.
    fn has_moment(&self, m: u32) -> bool {
        self.layers.contains_key(&m) || matches!(self.moments.get(&m), Some(None))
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
        self.who.retain(|w, _| (from..=to).contains(w));
        self.by_window.retain(|w, _| whole(&w));
        // Those dropped earlier stay in it until they are read again.
        (self.bare).extend(self.windows.iter().filter(|w| !whole(w)));
    }

    /// The window to read next of the microphone's sound, whose newest whole one
    /// starts at moment `last`: that one, when no window near it is read, else the
    /// newest one missing in the moments `shown`. `slow` sound has 10 times as many
    /// moments a second, and the model may not keep up with every window.
    fn next_live(
        &self,
        focus: &Focus,
        last: u32,
        shown: std::ops::RangeInclusive<u32>,
    ) -> Option<u32> {
        if end_s(focus) < Method::BirdNetV3.window_secs() {
            return None;
        }
        let near = if focus.slow > 1 {
            MIDDLE.len() as u32
        } else {
            1
        };
        if !(last.saturating_sub(near - 1)..=last).any(|w| self.has(w)) {
            return Some(last);
        }
        // The live buffer drops its oldest sound. 1 s more is spare.
        let oldest = moment_at(focus.first() as f64 / f64::from(focus.key.rate) + 1.0);
        shown
            .rev()
            .map(|m| window_with(m, 0))
            .find(|w| *w >= oldest && *w <= last && !self.has(*w) && !self.is_heard(*w))
    }

    /// Every moment of window `window` has its reading from other windows, among
    /// their middle steps.
    fn is_heard(&self, window: u32) -> bool {
        MIDDLE.clone().all(|k| {
            let m = self.moments.get(&(window + k as u32));
            m.is_some_and(|m| m.is_none_or(|m| m.middle))
        })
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
    static IN_VIEW: RefCell<Vec<SoundKey>> = const { RefCell::new(Vec::new()) };
    static TABLE: RefCell<Option<Rc<Table>>> = const { RefCell::new(None) };
    static NEXT_REQ: Cell<u32> = const { Cell::new(0) };
    static USERS: Cell<u32> = const { Cell::new(0) };
    static WHO_USERS: Cell<u32> = const { Cell::new(0) };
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

/// Kept by the Garden: while there is one, each window that is read also gives the
/// classes the model hears in it ([`who`]).
pub struct WhoInUse(());

impl WhoInUse {
    pub fn new() -> Self {
        WHO_USERS.set(WHO_USERS.get() + 1);
        Self(())
    }
}

impl Drop for WhoInUse {
    fn drop(&mut self) {
        WHO_USERS.set(WHO_USERS.get() - 1);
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
            let new = end_s >= Method::BirdNetV3.window_secs() && !has_window(focus.key, last);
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

/// The last moment that has a reading, or will have one with the sound there is
/// now.
pub fn last_moment(focus: &Focus) -> u32 {
    last_start(focus) + V3_STEPS as u32 - 1
}

/// The window to read next for a picture of the moments `from..=to`: first those
/// from moment `start` on, then the ones before it. One reading of each moment
/// is enough for it.
pub fn wanted_between(focus: &Focus, start: u32, from: u32, to: u32) -> Option<u32> {
    let last = last_start(focus);
    READINGS.with(|r| {
        let r = r.borrow();
        let none = Readings::default();
        let of_sound = r.iter().find(|(k, _)| *k == focus.key);
        let readings = of_sound.map_or(&none, |(_, r)| r);
        if focus.why == Why::Live {
            return readings.next_live(focus, last, from..=to);
        }
        (start..=to)
            .chain((from..start).rev())
            .map(|m| window_with(m, 0).min(last))
            .find(|w| !readings.has(*w))
    })
}

/// The same for the Garden, which also needs the classes heard in each window.
pub fn wanted_with_who(focus: &Focus, start: u32, from: u32, to: u32) -> Option<u32> {
    let last = last_start(focus);
    READINGS.with(|r| {
        let r = r.borrow();
        let of_sound = r.iter().find(|(k, _)| *k == focus.key);
        if focus.why == Why::Live {
            // Only the newest window. In slow sound a new one begins every few hundredths
            // of a second, so there one near it is enough.
            let near = if focus.slow > 1 { focus.slow / 2 } else { 1 };
            let read = |w| of_sound.is_some_and(|(_, r)| r.who.contains_key(&w));
            let new = !(last.saturating_sub(near - 1)..=last).any(read);
            return (new && end_s(focus) >= Method::BirdNetV3.window_secs()).then_some(last);
        }
        (start..=to)
            .chain((from..start).rev())
            .map(|m| window_with(m, 0).min(last))
            .find(|w| of_sound.is_none_or(|(_, r)| !r.who.contains_key(w)))
    })
}

/// The windows that have the moments `from..=to` among their middle steps, or all there
/// is of them at the sound's ends.
pub fn windows_of(focus: &Focus, from: u32, to: u32) -> Vec<u32> {
    let last = last_start(focus);
    let mut all: Vec<u32> = (from..=to).map(|m| window_with(m, 0).min(last)).collect();
    all.dedup();
    all
}

/// The one of those windows that has moment `m`. `None` for the microphone's sound while the
/// window is not whole, or when the live buffer has dropped its start.
pub fn window_of(focus: &Focus, m: u32) -> Option<u32> {
    let (window, last) = (window_with(m, 0), last_start(focus));
    if focus.key.file.is_some() {
        return Some(window.min(last));
    }
    let whole = window <= last && end_s(focus) >= Method::BirdNetV3.window_secs();
    (whole && window >= oldest_live(focus)).then_some(window)
}

/// The first window of the microphone's sound that can be read. The live buffer drops its
/// oldest sound: 1 s more is spare.
fn oldest_live(focus: &Focus) -> u32 {
    match focus.first() {
        0 => 0,
        first => moment_at(first as f64 / f64::from(focus.key.rate) + 1.0) + 1,
    }
}

/// Which classes the model hears in the window of the sound `key` that starts at moment
/// `window`, as `oversample_ipc::who` writes it. `None` when it is not read yet.
pub fn who(key: SoundKey, window: u32) -> Option<Rc<[f32]>> {
    READINGS.with(|r| {
        let r = r.borrow();
        (r.iter().find(|(k, _)| *k == key)?.1.who.get(&window)).cloned()
    })
}

/// The newest window whose classes have been read.
pub fn newest_who(key: SoundKey) -> Option<u32> {
    READINGS.with_borrow(|r| {
        let (_, r) = r.iter().find(|(k, _)| *k == key)?;
        r.who.keys().max().copied()
    })
}

/// The start of the last window that can be read.
fn last_start(focus: &Focus) -> u32 {
    match focus.key.file {
        Some(_) => window_at_end(end_s(focus)),
        None => last_window(end_s(focus)),
    }
}

fn end_s(focus: &Focus) -> f64 {
    focus.end as f64 / f64::from(focus.key.rate)
}

/// The window that starts at moment `window` of the sound `key` is read.
pub fn has_window(key: SoundKey, window: u32) -> bool {
    READINGS.with(|r| {
        let r = r.borrow();
        let of_sound = r.iter().find(|(k, _)| *k == key);
        of_sound.is_some_and(|(_, r)| r.has(window))
    })
}

fn next_window(focus: &Focus, ahead: u32) -> Option<u32> {
    let last = last_start(focus);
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
    let asked = WHO_USERS.get() > 0;
    let waiter = worker::steps(req, rate, skip, asked, &samples)?;
    let Reply::Steps(steps, with_who) = worker::wait(waiter).await? else {
        return Ok(false);
    };
    let Some(table) = TABLE.with(|t| t.borrow().clone()) else {
        return Ok(false);
    };
    if !focus.is_open(state) {
        return Ok(false);
    }
    // The box on screen and a video may ask for the same window.
    if has_window(focus.key, window) && !(with_who && who(focus.key, window).is_none()) {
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
        let layers = if with_who {
            let (who, layers) = layers.split_at(layers.len().min(oversample_ipc::who::LEN));
            of_sound.1.who.insert(window, who.into());
            layers
        } else {
            layers
        };
        let layers = Layers::of(layers);
        let mut own = Vec::new();
        for (k, reading) in readings.chunks_exact(V3_EMBEDDING_LEN).enumerate() {
            let place = table.place(k, reading);
            // A window read again for its layers is already in the mean.
            if first {
                of_sound.1.add(window + k as u32, k, place);
            }
            let layers = layers.as_ref().filter(|_| place.is_some());
            let layers = layers.map(|l| Rc::new(l.step(k)));
            if let Some(layers) = &layers {
                of_sound.1.add_layers(window, k, layers.clone());
            }
            own.push(Step { place, layers });
        }
        if focus.slow > 1 {
            of_sound.1.by_window.insert(window, own);
        }
        of_sound.1.trim_layers(window);
        r.push(of_sound);
        IN_VIEW.with_borrow(|v| drop_oldest(&mut r, v));
    });
    Ok(true)
}

/// The sounds whose readings a view needs together: the clips of a timeline in
/// the Abstract view. They are kept however many they are, or reading one would
/// drop another, and the reading would never end.
pub fn in_view(sounds: Vec<SoundKey>) {
    IN_VIEW.set(sounds);
}

/// Drops the sounds read longest ago, apart from those `in_view` and the one read
/// last, when there are too many.
fn drop_oldest(sounds: &mut Vec<(SoundKey, Readings)>, in_view: &[SoundKey]) {
    let mut all: usize = sounds.iter().map(|(_, r)| r.layers.len()).sum();
    let mut i = 0;
    while (sounds.len() > SOUNDS || all > 2 * LAYERS_MAX) && i + 1 < sounds.len() {
        if in_view.contains(&sounds[i].0) {
            i += 1;
        } else {
            all -= sounds.remove(i).1.layers.len();
        }
    }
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

/// [`details`] of moment `m` from window `window` alone, of slower sound: the same whichever
/// other windows are read. A picture in real time reads one window for each of its moments
/// (`components::pip::drawing::bats`), and the slower picture of the same sound reads more.
pub fn details_in(key: SoundKey, window: u32, m: u32) -> Option<[f32; DETAILS]> {
    let place = in_window(key, window, m, |step| step.place)?;
    let Some(place) = place else {
        return Some([0.0; DETAILS]);
    };
    TABLE.with(|t| t.borrow().as_ref().map(|t| t.details(&place)))
}

/// [`layers`] of moment `m` from window `window` alone.
pub fn layers_in(key: SoundKey, window: u32, m: u32) -> Option<Rc<Layers>> {
    in_window(key, window, m, |step| step.layers.clone())?
}

fn in_window<T>(key: SoundKey, window: u32, m: u32, get: impl Fn(&Step) -> T) -> Option<T> {
    READINGS.with_borrow(|r| {
        let (_, r) = r.iter().find(|(k, _)| *k == key)?;
        let steps = r.by_window.get(&window)?;
        steps.get(m.checked_sub(window)? as usize).map(get)
    })
}

/// Moment `m` of the sound `key` is read.
pub fn is_read(key: SoundKey, m: u32) -> bool {
    READINGS.with(|r| {
        let r = r.borrow();
        let of_sound = r.iter().find(|(k, _)| *k == key);
        of_sound.is_some_and(|(_, r)| r.has_moment(m))
    })
}

/// A number for the readings that there are of the moments `around`, which
/// changes when one of them does. `None` while one of `shown` is not read.
pub fn readings_id(
    key: SoundKey,
    shown: std::ops::RangeInclusive<u32>,
    around: std::ops::RangeInclusive<u32>,
) -> Option<u64> {
    READINGS.with(|r| {
        let r = r.borrow();
        let of_sound = &r.iter().find(|(k, _)| *k == key)?.1;
        if !shown.clone().all(|m| of_sound.has_moment(m)) {
            return None;
        }
        Some(around.fold(1, |id: u64, m| {
            let windows = match of_sound.moments.get(&m) {
                None => 0,
                Some(None) => 1,
                Some(Some(m)) => 2 + 2 * u64::from(m.windows) + u64::from(m.middle),
            };
            let window = of_sound.layers.get(&m).map_or(0, |((_, w), _)| w + 1);
            let next = id.wrapping_mul(0x100_0000_01b3) ^ windows;
            next.wrapping_mul(0x100_0000_01b3) ^ u64::from(window)
        }))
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
        let of = |v: f32| {
            Rc::new(Layers {
                textures: vec![v],
                strokes: Vec::new(),
            })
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

    fn no_layers() -> Rc<Layers> {
        Rc::new(Layers {
            textures: Vec::new(),
            strokes: Vec::new(),
        })
    }

    #[test]
    fn the_sounds_in_view_are_kept_however_many_they_are() {
        let key = |n: u64| Focus::of_test(n, 48_000, 5.0).key;
        let keys = |all: &[(SoundKey, Readings)]| all.iter().map(|s| s.0).collect::<Vec<_>>();
        let sounds = || (0..100).map(|n| (key(n), Readings::default())).collect();
        let in_view: Vec<_> = (10..90).map(key).collect();
        let mut all: Vec<_> = sounds();
        drop_oldest(&mut all, &in_view);
        // And the one read last.
        let kept: Vec<_> = (10..90).chain([99]).map(key).collect();
        assert_eq!(keys(&all), kept);
        let mut all: Vec<_> = sounds();
        drop_oldest(&mut all, &[]);
        assert_eq!(keys(&all), (36..100).map(key).collect::<Vec<_>>());
    }

    #[test]
    fn a_moment_whose_layers_were_dropped_is_not_read() {
        let key = Focus::of_test(3, 48_000, 60.0).key;
        with_windows(key, &[0, 5]);
        assert!(is_read(key, 3) && readings_id(key, 2..=4, 1..=5).is_some());
        READINGS.with_borrow_mut(|all| {
            let of_sound = all.iter_mut().find(|(k, _)| *k == key).unwrap();
            of_sound.1.layers.remove(&3);
        });
        assert!(!is_read(key, 3));
        assert_eq!(readings_id(key, 2..=4, 1..=5), None);
    }

    /// The sound `key` with the windows `read`, in the readings.
    fn with_windows(key: SoundKey, read: &[u32]) {
        let mut r = Readings::default();
        for w in read {
            r.windows.insert(*w);
            for k in 0..9 {
                r.add(w + k as u32, k, Some([1.0; PLACE]));
                r.add_layers(*w, k, no_layers());
            }
        }
        READINGS.with(|all| {
            all.borrow_mut().retain(|(k, _)| *k != key);
            all.borrow_mut().push((key, r));
        });
    }

    #[test]
    fn the_part_in_view_is_read_once_from_the_play_position_on() {
        let focus = Focus::of_test(1, 48_000, 60.0);
        assert_eq!(last_moment(&focus), 179);
        let mut read = Vec::new();
        while let Some(w) = wanted_between(&focus, 40, 30, 60) {
            read.push(w);
            with_windows(focus.key, &read);
            assert!(read.len() < 20, "{read:?}");
        }
        // Moments 40 to 60, then those before 40.
        assert_eq!(read, [35, 40, 45, 50, 55, 30, 25]);
        assert!((30..=60).all(|m| is_read(focus.key, m)));
        // The end of a file is in its last window.
        assert_eq!(wanted_between(&focus, 179, 179, 179), Some(171));
    }

    #[test]
    fn a_picture_is_out_of_date_when_a_reading_near_it_changes() {
        let key = Focus::of_test(2, 48_000, 60.0).key;
        with_windows(key, &[0]);
        assert_eq!(readings_id(key, 7..=9, 6..=10), None);
        let first = readings_id(key, 5..=8, 4..=9);
        assert!(first.is_some());
        with_windows(key, &[0, 5]);
        let second = readings_id(key, 5..=8, 4..=9);
        assert!(second.is_some() && second != first);
        assert_eq!(readings_id(key, 5..=8, 4..=9), second);
        // Far from it.
        with_windows(key, &[0, 5, 40]);
        assert_eq!(readings_id(key, 5..=8, 4..=9), second);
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
        let mut read = |r: &mut Readings, w: u32| {
            r.windows.insert(w);
            r.bare.remove(&w);
            (0..9).for_each(|k| r.add_layers(w, k, no_layers()));
            r.by_window.insert(w, Vec::new());
            r.trim_layers(w);
        };
        let whole = |r: &Readings| {
            for w in r.windows.iter().filter(|w| r.has(**w)) {
                assert!((*w..w + 9).all(|m| r.layers.contains_key(&m)), "window {w}");
                assert!(r.by_window.contains_key(w), "window {w}");
            }
        };
        for w in (0..=20_000).step_by(5) {
            read(&mut r, w);
        }
        assert!(r.layers.len() <= LAYERS_MAX);
        assert!(!r.has(0) && !r.layers.contains_key(&4));
        // Every moment near the newest has its layers, and every window that
        // is read has all of its own.
        assert!((19_000..=20_000).all(|m| r.layers.contains_key(&m)));
        whole(&r);
        assert_eq!(r.next(10, 21_000, 2), Some(5));
        read(&mut r, 5);
        assert!(r.has(5) && r.layers.contains_key(&10));
        // From the start again, until the layers at the end are dropped: those between that
        // were dropped the first time are not taken for read.
        for w in (10..=6_000).step_by(5) {
            read(&mut r, w);
        }
        assert!(!r.has(20_000) && !r.has(8_000));
        whole(&r);
    }
}
