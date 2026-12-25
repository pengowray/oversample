//! The results of scans, also those that are not complete yet.

use super::{AnyShelf, Store, EACH, STORE};
use crate::pip::focus::SoundId;
use leptos::prelude::*;
use oversample_core::measure::Scan;
use std::any::Any;
use std::rc::Rc;

/// Readers are told of progress in this many steps.
const STEPS: f64 = 20.0;

/// How far a scan is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Going {
    /// It ended, or nobody asked for it.
    No,
    /// It waits for another scan, or has read nothing yet.
    Waiting,
    /// The share of its work that is done, 0 to 1, in steps of 5%.
    Reading(f64),
}

/// What there is now of a scan's result.
pub struct Looked<S: Scan> {
    pub out: Option<Rc<S::Out>>,
    /// `out` is of all the sound that the scan reads.
    pub finished: bool,
}

impl<S: Scan> Looked<S> {
    pub fn finished(self) -> Option<Rc<S::Out>> {
        self.out.filter(|_| self.finished)
    }
}

/// Called with the share of the work that is done, 0 to 1.
pub(in crate::measure) type Progress = Rc<dyn Fn(f64)>;

/// One scan of one sound.
struct Kept<S: Scan> {
    sound: SoundId,
    settings: S::Settings,
    out: Option<Rc<S::Out>>,
    finished: bool,
    going: Going,
    /// The tasks that wait for the result, by what they do with the share
    /// that is done.
    asked: Vec<Progress>,
    bytes: usize,
    used: u64,
}

struct ScanShelf<S: Scan> {
    kept: Vec<Kept<S>>,
    /// Notified when a result comes, grows or goes, and when a scan starts or
    /// stops.
    changed: ArcRwSignal<u32>,
    /// Notified for each step of progress.
    progress: ArcRwSignal<u32>,
}

impl<S: Scan> AnyShelf for ScanShelf<S> {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }

    fn oldest(&self) -> Option<u64> {
        self.kept
            .iter()
            .filter(|k| !S::STAYS && k.finished && k.asked.is_empty())
            .map(|k| k.used)
            .min()
    }

    fn drop_oldest(&mut self) -> usize {
        let oldest = self.oldest();
        self.drop_where(|k| Some(k.used) == oldest)
    }

    fn forget_file(&mut self, file: u64) -> usize {
        self.drop_where(|k| k.sound.file() == Some(file))
    }

    fn stays(&self) -> bool {
        S::STAYS
    }

    fn changed(&self) -> Option<ArcRwSignal<u32>> {
        Some(self.changed.clone())
    }
}

impl<S: Scan> ScanShelf<S> {
    fn new() -> Self {
        Self {
            kept: Vec::new(),
            changed: ArcRwSignal::new(0),
            progress: ArcRwSignal::new(0),
        }
    }

    fn drop_where(&mut self, which: impl Fn(&Kept<S>) -> bool) -> usize {
        let mut freed = 0;
        self.kept.retain(|k| {
            let gone = which(k);
            freed += if gone { k.bytes } else { 0 };
            !gone
        });
        freed
    }

    fn find(&mut self, sound: &SoundId, settings: &S::Settings) -> Option<&mut Kept<S>> {
        self.kept
            .iter_mut()
            .find(|k| k.sound == *sound && k.settings == *settings)
    }

    /// The place for a result, made when there is none.
    fn place(&mut self, sound: &SoundId, settings: &S::Settings) -> &mut Kept<S> {
        let at = self
            .kept
            .iter()
            .position(|k| k.sound == *sound && k.settings == *settings)
            .unwrap_or_else(|| {
                self.kept.push(Kept {
                    sound: sound.clone(),
                    settings: settings.clone(),
                    out: None,
                    finished: false,
                    going: Going::No,
                    asked: Vec::new(),
                    bytes: 0,
                    used: 0,
                });
                self.kept.len() - 1
            });
        &mut self.kept[at]
    }
}

fn notify(signal: ArcRwSignal<u32>) {
    signal.update(|n| *n = n.wrapping_add(1));
}

/// `f` of the shelf of `S`, then the signal that `f` gives is notified.
fn change<S: Scan, T>(
    f: impl FnOnce(&mut Store, fn(&mut Store) -> &mut ScanShelf<S>) -> (T, Option<ArcRwSignal<u32>>),
) -> T {
    let (out, signal) =
        STORE.with(|store| f(&mut store.borrow_mut(), |s| s.any_shelf(ScanShelf::new)));
    if let Some(signal) = signal {
        notify(signal);
    }
    out
}

/// What there is now. Tracked.
pub fn look<S: Scan>(sound: &SoundId, settings: &S::Settings) -> Looked<S> {
    let (looked, changed) = look_untracked(sound, settings);
    changed.track();
    looked
}

/// [`look`], and the signal that it tracks.
pub(in crate::measure) fn look_untracked<S: Scan>(
    sound: &SoundId,
    settings: &S::Settings,
) -> (Looked<S>, ArcRwSignal<u32>) {
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.clock += 1;
        let now = store.clock;
        let shelf = store.any_shelf(ScanShelf::<S>::new);
        let looked = match shelf.find(sound, settings) {
            Some(kept) => {
                kept.used = now;
                Looked {
                    out: kept.out.clone(),
                    finished: kept.finished,
                }
            }
            None => Looked {
                out: None,
                finished: false,
            },
        };
        (looked, shelf.changed.clone())
    })
}

/// Every finished result of `sound`, with its settings. Tracked.
pub fn finished<S: Scan>(sound: &SoundId) -> Vec<(S::Settings, Rc<S::Out>)> {
    let (all, changed) = STORE.with(|store| {
        let mut store = store.borrow_mut();
        let shelf = store.any_shelf(ScanShelf::<S>::new);
        let of_sound = shelf
            .kept
            .iter()
            .filter(|k| k.sound == *sound && k.finished);
        let all = of_sound.filter_map(|k| Some((k.settings.clone(), k.out.clone()?)));
        (all.collect(), shelf.changed.clone())
    });
    changed.track();
    all
}

/// A result has changed without a scan: readers look again.
pub fn result_changed<S: Scan>() {
    change::<S, _>(|store, shelf| ((), Some(shelf(store).changed.clone())));
}

/// How far the scan is. Tracked.
pub fn going<S: Scan>(sound: &SoundId, settings: &S::Settings) -> Going {
    let (going, changed, progress) = STORE.with(|store| {
        let mut store = store.borrow_mut();
        let shelf = store.any_shelf(ScanShelf::<S>::new);
        let going = shelf.find(sound, settings).map_or(Going::No, |k| k.going);
        (going, shelf.changed.clone(), shelf.progress.clone())
    });
    changed.track();
    progress.track();
    going
}

/// One task's wish for a result. The last one to go takes a result that is
/// not finished with it.
pub struct Asked<S: Scan> {
    sound: SoundId,
    settings: S::Settings,
    progress: Progress,
}

impl<S: Scan> Asked<S> {
    pub fn new(sound: SoundId, settings: S::Settings, progress: Progress) -> Self {
        change::<S, _>(|store, shelf| {
            let shelf = shelf(store);
            let kept = shelf.place(&sound, &settings);
            kept.asked.push(progress.clone());
            let first = kept.asked.len() == 1 && !kept.finished;
            if first {
                kept.going = Going::Waiting;
            }
            ((), first.then(|| shelf.changed.clone()))
        });
        Self {
            sound,
            settings,
            progress,
        }
    }

    /// `share` of the work is done. Tells every task that waits.
    pub fn progress(&self, share: f64) {
        let tasks = change::<S, _>(|store, shelf| {
            let shelf = shelf(store);
            let kept = shelf.place(&self.sound, &self.settings);
            let going = Going::Reading((share * STEPS).floor() / STEPS);
            let new = std::mem::replace(&mut kept.going, going) != going;
            let tasks = kept.asked.clone();
            (tasks, new.then(|| shelf.progress.clone()))
        });
        for progress in tasks {
            progress(share);
        }
    }

    /// The result so far, or the whole one.
    pub fn put(&self, out: Rc<S::Out>, finished: bool) {
        let bytes = S::bytes(&out) + EACH;
        change::<S, _>(|store, shelf| {
            store.clock += 1;
            let now = store.clock;
            let kept = shelf(store).place(&self.sound, &self.settings);
            let before = std::mem::replace(&mut kept.bytes, bytes);
            kept.out = Some(out);
            kept.finished = finished;
            kept.used = now;
            if finished {
                kept.going = Going::No;
            }
            let of = match S::STAYS {
                true => &mut store.staying,
                false => &mut store.bytes,
            };
            *of = (*of + bytes).saturating_sub(before);
            store.make_room();
            ((), Some(shelf(store).changed.clone()))
        });
    }
}

impl<S: Scan> Drop for Asked<S> {
    fn drop(&mut self) {
        change::<S, _>(|store, shelf| {
            let on = shelf(store);
            let Some(kept) = on.find(&self.sound, &self.settings) else {
                return ((), None);
            };
            kept.asked.retain(|p| !Rc::ptr_eq(p, &self.progress));
            if kept.finished || !kept.asked.is_empty() {
                return ((), None);
            }
            let freed = on.drop_where(|k| k.sound == self.sound && k.settings == self.settings);
            let changed = on.changed.clone();
            let of = match S::STAYS {
                true => &mut store.staying,
                false => &mut store.bytes,
            };
            *of = of.saturating_sub(freed);
            ((), Some(changed))
        });
    }
}
