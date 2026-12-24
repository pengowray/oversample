//! The pieces of all measures, kept until their memory is needed, and the
//! results of scans ([`scans`]).

mod scans;

pub use scans::{finished, going, look, result_changed, Going, Looked};
pub(super) use scans::{look_untracked, Asked};

use crate::pip::focus::SoundId;
use leptos::prelude::*;
use oversample_core::measure::{Measure, Span};
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// The most memory that pieces take together, and the results that can be
/// dropped. A whole hour's power spectrum is 8 MB.
const MAX_BYTES: usize = 96 << 20;

/// Bytes counted for each piece besides what it says itself.
const EACH: usize = 96;

struct Kept<P> {
    piece: Arc<P>,
    bytes: usize,
    used: u64,
}

/// The pieces of one sound measured with the same settings.
struct Group<M: Measure> {
    sound: SoundId,
    settings: M::Settings,
    pieces: HashMap<(Span, bool), Kept<M::Piece>>,
}

/// The pieces of one measure.
struct Shelf<M: Measure>(Vec<Group<M>>);

/// The shelf of any measure or scan.
trait AnyShelf {
    fn as_any(&mut self) -> &mut dyn Any;
    /// When the piece used longest ago was used. `None`: there is nothing to
    /// drop.
    fn oldest(&self) -> Option<u64>;
    /// Drop that piece. Returns its bytes.
    fn drop_oldest(&mut self) -> usize;
    /// Drop what `file` has. Returns the bytes.
    fn forget_file(&mut self, file: u64) -> usize;
    /// What is on it stays until its file is closed.
    fn stays(&self) -> bool {
        false
    }
    /// Notified when a result comes or goes.
    fn changed(&self) -> Option<ArcRwSignal<u32>> {
        None
    }
}

impl<M: Measure> AnyShelf for Shelf<M> {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }

    fn oldest(&self) -> Option<u64> {
        self.0
            .iter()
            .flat_map(|g| g.pieces.values())
            .map(|k| k.used)
            .min()
    }

    fn drop_oldest(&mut self) -> usize {
        let Some(oldest) = self.oldest() else {
            return 0;
        };
        let mut freed = 0;
        for g in &mut self.0 {
            g.pieces.retain(|_, k| {
                let keep = k.used != oldest;
                if !keep {
                    freed += k.bytes;
                }
                keep
            });
        }
        self.0.retain(|g| !g.pieces.is_empty());
        freed
    }

    fn forget_file(&mut self, file: u64) -> usize {
        let mut freed = 0;
        self.0.retain(|g| {
            let keep = g.sound.file() != Some(file);
            if !keep {
                freed += g.pieces.values().map(|k| k.bytes).sum::<usize>();
            }
            keep
        });
        freed
    }
}

#[derive(Default)]
struct Store {
    shelves: HashMap<TypeId, Box<dyn AnyShelf>>,
    /// Of what can be dropped.
    bytes: usize,
    /// Of what stays until its file is closed.
    staying: usize,
    /// Counts uses, for finding the piece used longest ago.
    clock: u64,
}

impl Store {
    fn shelf<M: Measure>(&mut self) -> &mut Shelf<M> {
        self.any_shelf(|| Shelf(Vec::new()))
    }

    fn any_shelf<T: AnyShelf + 'static>(&mut self, new: fn() -> T) -> &mut T {
        self.shelves
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(new()))
            .as_any()
            .downcast_mut()
            .expect("a shelf is kept under its type")
    }

    fn make_room(&mut self) {
        while self.bytes > MAX_BYTES {
            let oldest = self
                .shelves
                .values_mut()
                .filter_map(|s| Some((s.oldest()?, s)))
                .min_by_key(|(used, _)| *used);
            let freed = oldest.map_or(0, |(_, shelf)| shelf.drop_oldest());
            if freed == 0 {
                return;
            }
            self.bytes = self.bytes.saturating_sub(freed);
        }
    }
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::default();
}

pub(super) fn get<M: Measure>(
    sound: &SoundId,
    settings: &M::Settings,
    span: Span,
    alone: bool,
) -> Option<Arc<M::Piece>> {
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.clock += 1;
        let now = store.clock;
        let group = store
            .shelf::<M>()
            .0
            .iter_mut()
            .find(|g| g.sound == *sound && g.settings == *settings)?;
        let kept = group.pieces.get_mut(&(span, alone))?;
        kept.used = now;
        Some(kept.piece.clone())
    })
}

pub(super) fn put<M: Measure>(
    sound: SoundId,
    settings: &M::Settings,
    span: Span,
    alone: bool,
    piece: Arc<M::Piece>,
) {
    let bytes = M::bytes(&piece) + EACH;
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        store.clock += 1;
        let used = store.clock;
        let kept = Kept { piece, bytes, used };
        let groups = &mut store.shelf::<M>().0;
        let at = groups
            .iter()
            .position(|g| g.sound == sound && g.settings == *settings)
            .unwrap_or_else(|| {
                groups.push(Group {
                    sound,
                    settings: settings.clone(),
                    pieces: HashMap::new(),
                });
                groups.len() - 1
            });
        let before = groups[at].pieces.insert((span, alone), kept);
        store.bytes += bytes;
        store.bytes -= before.map_or(0, |k| k.bytes);
        store.make_room();
    });
}

/// Drop every piece and result of file `file`: it was closed, or it has
/// another sound.
pub fn forget_file(file: u64) {
    let changed: Vec<_> = STORE.with(|store| {
        let store = &mut *store.borrow_mut();
        let mut changed = Vec::new();
        for shelf in store.shelves.values_mut() {
            let freed = shelf.forget_file(file);
            let of = match shelf.stays() {
                true => &mut store.staying,
                false => &mut store.bytes,
            };
            *of = of.saturating_sub(freed);
            if freed > 0 {
                changed.extend(shelf.changed());
            }
        }
        changed
    });
    for signal in changed {
        signal.update(|n| *n = n.wrapping_add(1));
    }
}

/// Bytes that all pieces and results take. For the end-to-end tests.
pub fn size() -> usize {
    STORE.with(|s| s.borrow().bytes + s.borrow().staying)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::source::ChannelView;
    use crate::pip::focus::SoundKey;
    use oversample_core::measure::{Cut, Pace, PieceSound, Pieces};

    struct Big;

    impl Measure for Big {
        const NAME: &'static str = "big";
        type Settings = u32;
        type Join = ();
        type Piece = u64;
        type Out = ();
        fn cut(_: &u32, _: u32, _: u64) -> Cut {
            Cut::exact(1)
        }
        async fn piece(_: &u32, _: &PieceSound<'_>, _: &impl Pace) -> Option<u64> {
            None
        }
        fn bytes(_: &u64) -> usize {
            10 << 20
        }
        fn join(_: &u32, _: &(), _: &Pieces<'_, u64>) {}
    }

    fn sound(file: u64) -> SoundId {
        SoundId::new(
            SoundKey {
                file: Some(file),
                session: 0,
                rate: 48_000,
                view: ChannelView::MonoMix,
            },
            None,
        )
    }

    fn span(i: u64) -> Span {
        Span {
            start: i,
            end: i + 1,
            from: i,
            to: i + 1,
        }
    }

    #[test]
    fn what_was_used_longest_ago_goes_first() {
        let has = |file, settings, i| get::<Big>(&sound(file), &settings, span(i), false).is_some();
        for i in 0..9 {
            put::<Big>(sound(1), &0, span(i), false, Arc::new(i));
        }
        assert!(has(1, 0, 0));
        // The tenth takes the place of piece 1: piece 0 was used since.
        put::<Big>(sound(1), &0, span(9), false, Arc::new(9));
        assert!(has(1, 0, 0) && !has(1, 0, 1) && has(1, 0, 9));
        // Other settings and another file have their own.
        assert!(!has(1, 1, 0) && !has(2, 0, 0));
        put::<Big>(sound(2), &0, span(0), false, Arc::new(0));
        forget_file(1);
        assert!(!has(1, 0, 9) && has(2, 0, 0));
        assert_eq!(size(), (10 << 20) + EACH);
        // The same piece again takes no more room.
        put::<Big>(sound(2), &0, span(0), false, Arc::new(0));
        assert_eq!(size(), (10 << 20) + EACH);
    }
}
