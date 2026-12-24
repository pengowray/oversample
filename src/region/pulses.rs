//! The pulse that the sidebar's tabs are about.
//!
//! While the recording plays it is the newest pulse that has begun. While it
//! is paused it stays, until one is clicked in the spectrogram or stepped to.
//! Moving the pointer changes nothing here.
//!
//! Pulses are found a piece of the recording at a time (`Pulses` in
//! `oversample_core::dsp::pulse_find`), around the moment that is asked for.
//! A long recording is never searched as a whole.

use super::step::{at_moment, stepped_to, Dir};
use super::{open_tab, play_moment, Item, Kind, Part, Pick, PulseAt, PulseSearch, Sound};
use crate::dsp::pulse_find::{Pulse, PulseBand, Pulses};
use crate::measure;
use crate::pip::focus::Bands;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// Searched on each side of the moment, seconds.
const AROUND_S: f64 = 1.0;
/// The next or previous pulse is looked for this far, seconds.
const STEP_FAR_S: f64 = 120.0;

/// The band searched: the HFR band while HFR is on, else what the frequency
/// axis shows, and a tenth more at each end, so that a call just past the end
/// is found whole. In steps of 100 Hz.
fn band(state: AppState, rate: u32) -> PulseBand {
    let (lo, hi) = Bands::now(state).sought(rate);
    let round = |hz: f32| (hz / 100.0).round() * 100.0;
    PulseBand {
        lo_hz: round((lo * 0.9).max(300.0)),
        hi_hz: round((hi * 1.1).min(rate as f32 / 2.0)),
    }
}

fn item(p: &Pulse) -> Item {
    Item {
        start_s: p.start_s,
        end_s: p.end_s,
        band: Some((f64::from(p.lo_hz), f64::from(p.hi_hz))),
    }
}

/// The pulses of `sound` that overlap `from..to` seconds, in time order.
/// `None`: not needed any more, or the sound could not be read.
async fn between(
    state: AppState,
    sound: &Sound,
    (from, to): (f64, f64),
    wanted: &dyn Fn() -> bool,
) -> Option<Vec<Pulse>> {
    let settings = band(state, sound.key.rate);
    let span = (sound.sample(from), sound.sample(to));
    measure::get::<Pulses>(state, sound, &settings, &(), span, wanted).await
}

fn set(state: AppState, sound: &Sound, pulse: &Pulse) {
    let new = PulseAt {
        sound: sound.id(),
        item: item(pulse),
    };
    if state
        .region
        .pulse()
        .with_untracked(|p| p.as_ref() != Some(&new))
    {
        state.region.pulse().set(Some(new));
    }
    set_search(state, PulseSearch::Idle);
}

fn set_search(state: AppState, to: PulseSearch) {
    if state.region.pulse_search().get_untracked() != to {
        state.region.pulse_search().set(to);
    }
}

/// The pulse is what the open tab shows, and it is not locked. Tracked.
fn is_shown(state: AppState) -> bool {
    state.region.pick().get() == Pick::Pulse
        && state.region.locked().with(Option::is_none)
        && open_tab(state).is_some_and(|n| n.takes(Kind::Pulse))
}

/// The open recording, with the channels the sidebar measures. Not tracked.
fn sound(state: AppState) -> Option<Sound> {
    untrack(|| Sound::open(state, open_tab(state)?.view(state)))
}

pub(super) fn install(state: AppState) {
    let run = StoredValue::new(0u32);
    Effect::new(move |_| {
        let this = run.with_value(|r| r.wrapping_add(1));
        run.set_value(this);
        if !is_shown(state) || state.timeline.active().with(Option::is_some) {
            return;
        }
        state.library.current_index().track();
        state.region.channels().track();
        state.viewmode.channel_view().track();
        // Tracked: about ten times a second while playing.
        let playing = state.region.moment_s().get().is_some();
        let Some(sound) = sound(state) else { return };
        let have = state.region.pulse().with_untracked(|p| {
            p.as_ref()
                .is_some_and(|p| p.sound.same_recording(&sound.id()))
        });
        if have && !playing {
            return;
        }
        let t = untrack(|| play_moment(state));
        // A new moment does not end the search for the one before: at the
        // start of playback each search would else be stopped by the next.
        let wanted = move || {
            state
                .region
                .pick()
                .try_get_untracked()
                .is_some_and(|p| p == Pick::Pulse)
        };
        leptos::task::spawn_local(async move {
            look(state, sound, t, playing, &wanted).await;
        });
    });
}

/// Find the pulse at `t` seconds and show it.
async fn look(state: AppState, sound: Sound, t: f64, playing: bool, wanted: &dyn Fn() -> bool) {
    let have = state.region.pulse().with_untracked(|p| {
        p.as_ref()
            .is_some_and(|p| p.sound.same_recording(&sound.id()))
    });
    if !have {
        set_search(state, PulseSearch::Looking);
    }
    let range = if playing {
        (t - AROUND_S, t)
    } else {
        (t - AROUND_S, t + AROUND_S)
    };
    let Some(found) = between(state, &sound, range, wanted).await else {
        return;
    };
    if !sound.is_open(state) || state.region.locked().with_untracked(Option::is_some) {
        return;
    }
    let index = at_moment(found.iter().map(|p| (p.start_s, p.end_s)), t, playing);
    match index {
        Some(i) => set(state, &sound, &found[i]),
        None if !have => set_search(state, PulseSearch::NoneFound),
        None => {}
    }
    if playing {
        // The next piece, so the pulse is there when the play position is.
        let _ = between(state, &sound, (t + 0.5, t + 1.5), wanted).await;
    }
}

/// The spectrogram was clicked at `t` seconds. Shows the pulse there when the
/// tab is about a pulse.
pub fn clicked(state: AppState, t: f64) {
    if !untrack(|| is_shown(state)) || state.playback.is_playing().get_untracked() {
        return;
    }
    let Some(sound) = sound(state) else { return };
    leptos::task::spawn_local(async move {
        look(state, sound, t, false, &|| true).await;
    });
}

/// Keep `pulse` of the open recording as the part of all tabs, as the bar's
/// Lock does. For the Pulse close-up box.
pub fn lock(state: AppState, pulse: &Pulse) {
    if let Some(sound) = untrack(|| Sound::open(state, state.viewmode.channel_view().get())) {
        set(state, &sound, pulse);
        super::lock(state, &Part::of_item(Kind::Pulse, sound, &item(pulse)));
    }
}

/// Show the pulse `dir` of `part`.
pub(super) fn step(state: AppState, part: Part, dir: Dir) {
    leptos::task::spawn_local(async move {
        let sound = part.sound.clone();
        let (start, end) = part.secs();
        // Past the pulse shown, so it is not found again.
        const GAP_S: f64 = 5e-4;
        let mut near = match dir {
            Dir::Next => end.max(start + GAP_S),
            Dir::Previous => start,
        };
        let limit = sound.total as f64 / sound.rate();
        let mut gone = 0.0;
        while gone < STEP_FAR_S && (0.0..=limit).contains(&near) {
            let range = match dir {
                Dir::Next => (near, near + AROUND_S),
                Dir::Previous => (near - AROUND_S, near),
            };
            let still = || sound.is_open(state);
            let Some(found) = between(state, &sound, range, &still).await else {
                return;
            };
            let next = match dir {
                Dir::Next => found.iter().find(|p| p.start_s > start + GAP_S),
                Dir::Previous => found.iter().rev().find(|p| p.start_s < start - GAP_S),
            };
            if let Some(p) = next {
                set(state, &sound, p);
                stepped_to(state, &part, item(p));
                return;
            }
            gone += AROUND_S;
            near = match dir {
                Dir::Next => near + AROUND_S,
                Dir::Previous => near - AROUND_S,
            };
            if dir == Dir::Previous && near <= 0.0 {
                return;
            }
        }
    });
}
