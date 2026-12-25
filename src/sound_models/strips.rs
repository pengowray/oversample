//! What the main view shows of the two networks' readings.

use super::{ready, trouble, NotesHeard};
use crate::dsp::detected_notes::{notes_in, Detected};
use crate::live_sounds::{self, Heard};
use crate::measure::{ahead, StripWanted};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::{open_recording, view_secs, AHEAD_S, LONGEST_VIEW_S};
use leptos::prelude::*;
use oversample_ipc::sound_models::SoundModel;

/// A note that began up to this long before the view is drawn in it. An older
/// one that is still held is missing.
const BEFORE_S: f64 = 10.0;

fn view_too_long(state: AppState) -> bool {
    view_secs(state).is_some_and(|(from, to)| to - from > LONGEST_VIEW_S)
}

/// The notes in the recording's part that is in view, for the Chromagram. Call
/// once, in its component. Empty while the overlay is off.
pub fn notes_strip(state: AppState) -> Memo<Vec<Detected>> {
    let live = while_live(state, Heard::Notes, move || state.chroma.notes().get());
    let sound = Memo::new(move |_| -> Option<Sound> {
        let on = state.chroma.notes().get();
        open_recording(state, state.viewmode.channel_view().get()).filter(|_| on)
    });
    let strip = ahead::<NotesHeard>(state, move || {
        let sound = sound.get()?;
        let (from, to) = view_secs(state).filter(|_| !view_too_long(state))?;
        ready(state, SoundModel::Notes).then(|| StripWanted {
            view: (sound.sample(from), sound.sample(to)),
            before: sound.sample(BEFORE_S),
            ahead: sound.sample((to - from).max(AHEAD_S)),
            sound,
            settings: (),
        })
    });
    let too_long = Memo::new(move |_| view_too_long(state));
    Memo::new(move |_| {
        if live.get() {
            state.sound_models.heard_live().track();
            return view_secs(state).map_or_else(Vec::new, |(from, to)| {
                live_sounds::notes(state, from - BEFORE_S, to).0
            });
        }
        let key = sound.with(|s| s.as_ref().map(|s| s.key));
        let Some(key) = key.filter(|_| !too_long.get()) else {
            return Vec::new();
        };
        strip.pieces.with(|p| {
            let mut notes = notes_in(p, key.rate, SoundModel::Notes.per_second());
            live_sounds::fill_notes(key, p.iter().map(|(span, _)| *span), &mut notes);
            notes
        })
    })
}

/// True while the views show live sound and `on`, which is tracked. `what` is
/// listened for then. Call once, in the component that shows it.
pub fn while_live(
    state: AppState,
    what: Heard,
    on: impl Fn() -> bool + Send + Sync + 'static,
) -> Memo<bool> {
    let live = Memo::new(move |_| on() && state.live_view_shown_tracked());
    crate::web_util::every(500, move || async move {
        if live.try_get_untracked() == Some(true) {
            live_sounds::want(state, what);
        }
    });
    live
}

/// What the overlay's row says under its name: why there are no notes. Tracked.
pub fn notes_note(state: AppState) -> Option<String> {
    if !state.chroma.notes().get() {
        return None;
    }
    if !state.live_view_shown_tracked() && view_too_long(state) {
        return Some("Zoom in to see the notes".into());
    }
    trouble(state, SoundModel::Notes).map(|why| format!("Couldn't load: {why}"))
}
