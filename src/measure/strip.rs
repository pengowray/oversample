//! The pieces that a strip under the spectrogram draws, measured before they
//! come into view.

use super::queue::{Priority, Slices, Urgency};
use super::{piece, plan, store, Ended};
use crate::region::Sound;
use crate::state::AppState;
use crate::web_util::sleep_ms;
use leptos::prelude::*;
use oversample_core::measure::{Measure, Span};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Wait this long after the view changed, ms. Pieces that are there already
/// are shown at once.
const SETTLE_MS: i32 = 60;

/// What a strip shows.
pub struct StripWanted<M: Measure> {
    pub sound: Sound,
    pub settings: M::Settings,
    /// The samples in view.
    pub view: (u64, u64),
    /// Samples before the view to have too: they are among the strip's pieces,
    /// and are measured after those in view.
    pub before: u64,
    /// Samples after the view to measure too.
    pub ahead: u64,
}

impl<M: Measure> Clone for StripWanted<M> {
    fn clone(&self) -> Self {
        Self {
            sound: self.sound.clone(),
            settings: self.settings.clone(),
            view: self.view,
            before: self.before,
            ahead: self.ahead,
        }
    }
}

impl<M: Measure> StripWanted<M> {
    fn same_pieces(&self, other: &Self) -> bool {
        self.sound == other.sound && self.settings == other.settings
    }
}

/// What [`ahead`] gives.
pub struct Strip<M: Measure> {
    /// The pieces in view, and those `before` it, that are measured, in time
    /// order. The others are on their way while `measuring`.
    pub pieces: RwSignal<Vec<(Span, Arc<M::Piece>)>, LocalStorage>,
    /// Pieces in view are still missing.
    pub measuring: RwSignal<bool>,
}

impl<M: Measure> Clone for Strip<M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: Measure> Copy for Strip<M> {}

struct Runner<M: Measure> {
    state: AppState,
    strip: Strip<M>,
    newest: RefCell<Option<StripWanted<M>>>,
    version: Cell<u32>,
    running: Cell<bool>,
    gone: Cell<bool>,
    urgency: Urgency,
}

/// Measures the pieces in view and the ones after it, for as long as the
/// component that called this is there. `wanted` is reactive, and can change
/// with each frame: pieces that are still needed are finished, and those
/// that are there are not measured again.
pub fn ahead<M: Measure>(
    state: AppState,
    wanted: impl Fn() -> Option<StripWanted<M>> + 'static,
) -> Strip<M> {
    let strip = Strip {
        pieces: RwSignal::new_local(Vec::new()),
        measuring: RwSignal::new(false),
    };
    let runner = Rc::new(Runner::<M> {
        state,
        strip,
        newest: RefCell::new(None),
        version: Cell::new(0),
        running: Cell::new(false),
        gone: Cell::new(false),
        urgency: Urgency::new(Priority::Ahead),
    });
    let for_cleanup = StoredValue::new_local(runner.clone());
    on_cleanup(move || {
        for_cleanup.try_with_value(|r| {
            r.gone.set(true);
            r.urgency.look_again();
        });
    });
    Effect::new(move |_| {
        let want = wanted();
        // At once, not when the piece being measured is done: while audio
        // plays that can take seconds, and the view moves on.
        let missing = match &want {
            Some(w) => runner.show(w),
            None => {
                runner.show_nothing();
                None
            }
        };
        *runner.newest.borrow_mut() = want;
        runner.version.set(runner.version.get().wrapping_add(1));
        // One piece is measured after the other, so while one in view is
        // missing, the piece in work is as urgent.
        if let Some((_, true)) = missing {
            runner.urgency.raise(Priority::InView);
        }
        runner.urgency.look_again();
        if !runner.running.replace(true) {
            leptos::task::spawn_local(run(runner.clone()));
        }
    });
    strip
}

impl<M: Measure> Runner<M> {
    fn plan(&self, w: &StripWanted<M>) -> Vec<(Span, bool)> {
        let from = w.view.0.saturating_sub(w.before);
        plan::<M>(&w.sound, &w.settings, (from, w.view.1 + w.ahead))
    }

    fn show_nothing(&self) {
        let shown = |p: &Vec<_>| !p.is_empty();
        if self.strip.pieces.try_with_untracked(shown) == Some(true) {
            self.strip.pieces.set(Vec::new());
        }
        if self.strip.measuring.try_get_untracked() == Some(true) {
            self.strip.measuring.set(false);
        }
    }

    /// Show the pieces in view and before it that there are. Returns the first
    /// one that is missing: in view, then before it, then after it.
    fn show(&self, w: &StripWanted<M>) -> Option<((Span, bool), bool)> {
        let id = w.sound.id();
        let mut there = Vec::new();
        let [mut in_view, mut outside] = [None, None];
        for (span, alone) in self.plan(w) {
            let after = span.start >= w.view.1;
            match store::get::<M>(&id, &w.settings, span, alone) {
                Some(p) if !after => there.push((span, p)),
                Some(_) => {}
                None if !after && span.end > w.view.0 => {
                    in_view = in_view.or(Some((span, alone)));
                }
                None => outside = outside.or(Some((span, alone))),
            }
        }
        let missing = (in_view.map(|s| (s, true))).or(outside.map(|s| (s, false)));
        let same = self.strip.pieces.try_with_untracked(|now| {
            now.len() == there.len()
                && now
                    .iter()
                    .zip(&there)
                    .all(|(a, b)| a.0 == b.0 && Arc::ptr_eq(&a.1, &b.1))
        });
        if same == Some(false) {
            self.strip.pieces.set(there);
        }
        let measuring = missing.is_some_and(|(_, in_view)| in_view);
        if self
            .strip
            .measuring
            .try_get_untracked()
            .is_some_and(|m| m != measuring)
        {
            self.strip.measuring.set(measuring);
        }
        missing
    }

    /// `span` is among the pieces wanted now.
    fn wants(&self, before: &StripWanted<M>, span: (Span, bool)) -> bool {
        !self.gone.get()
            && self
                .newest
                .borrow()
                .as_ref()
                .is_some_and(|w| w.same_pieces(before) && self.plan(w).contains(&span))
    }
}

async fn run<M: Measure>(r: Rc<Runner<M>>) {
    crate::web_util::yield_now().await;
    let mut settled = false;
    loop {
        if r.gone.get() {
            return;
        }
        let version = r.version.get();
        let Some(want) = r.newest.borrow().clone() else {
            r.show_nothing();
            if r.version.get() == version {
                break;
            }
            continue;
        };
        let Some((span, in_view)) = r.show(&want) else {
            if r.version.get() == version {
                break;
            }
            continue;
        };
        if !settled {
            // The view may go on changing, as in a zoom.
            sleep_ms(SETTLE_MS).await;
            settled = true;
            continue;
        }
        let wanted = || r.wants(&want, span);
        r.urgency.set(if in_view {
            Priority::InView
        } else {
            Priority::Ahead
        });
        let slices = Slices::new(r.urgency.clone(), &wanted);
        let made = piece::<M>(r.state, &want.sound, &want.settings, span, &slices).await;
        match made {
            Ok(_) => {}
            Err(Ended::NotWanted) => settled = false,
            Err(Ended::Unreadable) => {
                // Not again before the view changes.
                let _ = r.strip.measuring.try_set(false);
                if r.version.get() == version {
                    break;
                }
            }
        }
    }
    r.running.set(false);
}
