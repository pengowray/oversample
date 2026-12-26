//! Which part of a recording a box has measured ahead, in the queue and the
//! store that all measures share (`crate::measure`).

use crate::measure::StripWanted;
use crate::pip::focus::{visible_range, Focus, Why};
use crate::region::Sound;
use crate::state::AppState;
use leptos::prelude::untrack;
use oversample_core::measure::Measure;

/// How much more than it needs a box has measured while a recording plays,
/// seconds. With 10 s, a slow device drew fewer frames for as long as that took.
const PLAYED_NEXT_S: f64 = 2.0;

/// How far from the moment a box has measured what is in view while nothing
/// plays, seconds.
pub(super) const IN_VIEW_S: f64 = 10.0;

/// The part near the moment shown. It changes seldom, so it can be set many
/// times a second.
#[derive(Clone, PartialEq)]
pub(super) struct Near {
    sound: Sound,
    /// What the box needs now, samples.
    now: (u64, u64),
    /// Samples before and after it.
    around: (u64, u64),
}

/// The recording that `focus` is in, when its sound is complete.
pub(super) fn recording(state: AppState, focus: &Focus) -> Option<Sound> {
    let sound = focus.recording()?;
    (!untrack(|| crate::off::sound_is_partial(state))).then_some(sound)
}

impl Near {
    /// The box needs the sound from `back_s` before the moment to `on_s` after
    /// it. While nothing plays, what is in view is measured too. `None` for
    /// live sound.
    pub(super) fn of(state: AppState, focus: &Focus, (back_s, on_s): (f64, f64)) -> Option<Self> {
        let sound = recording(state, focus)?;
        let from = ((focus.at_s - back_s) * 2.0).floor() / 2.0;
        let to = ((focus.at_s + on_s) * 2.0).ceil() / 2.0;
        let (first, last) = match visible_range(state) {
            _ if focus.why == Why::Playing => (from, to + PLAYED_NEXT_S),
            Some((a, b)) => (
                (a - focus.view_offset_s).floor().max(from - IN_VIEW_S),
                (b - focus.view_offset_s).ceil().min(to + IN_VIEW_S),
            ),
            None => (from, to),
        };
        let now = (focus.sample(from), focus.sample(to));
        Some(Self {
            sound,
            now,
            around: (
                now.0.saturating_sub(focus.sample(first)),
                focus.sample(last).saturating_sub(now.1),
            ),
        })
    }

    pub(super) fn wanted<M: Measure>(self, settings: M::Settings) -> StripWanted<M> {
        StripWanted {
            sound: self.sound,
            settings,
            view: self.now,
            before: self.around.0,
            ahead: self.around.1,
        }
    }
}
