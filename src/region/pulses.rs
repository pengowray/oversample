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
use super::{
    locked_here, open_tab, play_moment, tabs, Item, Kind, Needs, NoMore, Part, Pick, PulseAt,
    PulseSearch, Sound,
};
use crate::dsp::pulse_find::{Pulse, PulseBand, Pulses};
use crate::measure;
use crate::pip::focus::Bands;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::sleep_ms;
use leptos::prelude::*;
use oversample_core::measure::Measure;

/// Searched on each side of the moment, seconds. The bar's text for
/// `Why::NoPulse` has this number.
const AROUND_S: f64 = 1.0;
/// While there is no pulse and the view scrolls, wait until it stops, ms.
const SCROLL_SETTLE_MS: i32 = 200;

/// The band searched, as the main view's bands are now. Tracked.
pub(super) fn band(state: AppState, rate: u32) -> PulseBand {
    band_of(state, Bands::tracked(state), rate)
}

/// The band searched for pulses ([`Bands::for_pulses`]): the HFR band while
/// HFR is on, else what the frequency axis shows, and a tenth more at each
/// end. The Bat book can set a band of a few kHz for a horseshoe bat, and of a
/// call just outside it only the loudest part would be found. In steps of
/// 100 Hz. Tracked.
pub fn band_of(state: AppState, bands: Bands, rate: u32) -> PulseBand {
    with_margin(bands.for_pulses(state).sought(rate), rate)
}

fn with_margin((lo, hi): (f32, f32), rate: u32) -> PulseBand {
    let round = |hz: f32| (hz / 100.0).round() * 100.0;
    PulseBand {
        lo_hz: round((lo * 0.9).max(300.0)),
        hi_hz: round((hi * 1.1).min(rate as f32 / 2.0)),
    }
}

/// Pieces of a long recording that [`sample`] looks at.
const SAMPLED: u64 = 8;

/// Pulses from the whole length of `sound`: all of them in a recording of a
/// few seconds, else those of [`SAMPLED`] pieces spread over it.
pub async fn sample(state: AppState, sound: &Sound, band: &PulseBand) -> Vec<Pulse> {
    let piece = Pulses::cut(band, sound.key.rate, sound.total).len;
    let pieces = sound.total.div_ceil(piece);
    let looked_at = pieces.min(SAMPLED);
    let mut found = Vec::new();
    for i in 0..looked_at {
        let start = (2 * i + 1) * pieces / (2 * looked_at) * piece;
        let span = (start, (start + piece).min(sound.total));
        let wanted = || sound.is_open(state);
        match measure::get::<Pulses>(state, sound, band, &(), span, &wanted).await {
            Some(more) => found.extend(more),
            None => break,
        }
    }
    found
}

fn item(p: &Pulse) -> Item {
    Item {
        start_s: p.start_s,
        end_s: p.end_s,
        band: Some((f64::from(p.lo_hz), f64::from(p.hi_hz))),
    }
}

/// The pulses of `sound` in `settings` that overlap `from..to` seconds, in
/// time order. `None`: not needed any more, or the sound could not be read.
async fn between(
    state: AppState,
    sound: &Sound,
    settings: &PulseBand,
    (from, to): (f64, f64),
    wanted: &dyn Fn() -> bool,
) -> Option<Vec<Pulse>> {
    let span = (sound.sample(from), sound.sample(to));
    measure::get::<Pulses>(state, sound, settings, &(), span, wanted).await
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

/// The pulse is what the sidebar's tab shows, also while the sidebar is
/// closed, and it is not locked. Tracked.
fn is_chosen(state: AppState) -> bool {
    state.region.pick().get() == Pick::Pulse
        && locked_here(state).is_none()
        && tab(state).is_some_and(|n| n.takes(Kind::Pulse))
}

/// The needs of the sidebar's tab, also while the sidebar is closed: on a
/// phone it covers the spectrogram, so a pulse is tapped with it closed.
/// Tracked.
fn tab(state: AppState) -> Option<&'static Needs> {
    tabs::needs(state, state.panels.right_tab().get())
}

/// The open recording, with the channels the sidebar measures. Tracked.
fn sound(state: AppState) -> Option<Sound> {
    if state.timeline.active().with(Option::is_some) || crate::off::sound_is_partial(state) {
        return None;
    }
    Sound::open(state, tab(state)?.view(state))
}

/// `of` is still the open recording. Not tracked.
fn is_open_now(state: AppState, of: &Sound) -> bool {
    untrack(|| sound(state)).is_some_and(|s| s.id().same_recording(&of.id()))
}

pub(super) fn install(state: AppState) {
    // Another one when a recording's saved sound takes the place of the live
    // one, and when the file's rate is corrected.
    let open = Memo::new(move |_| sound(state));
    Effect::new(move |_| {
        open.track();
        set_search(state, PulseSearch::Idle);
    });
    let searched = Memo::new(move |_| open.get().map(|s| band(state, s.key.rate)));
    let run = StoredValue::new(0u32);
    Effect::new(move |_| {
        run.update_value(|r| *r = r.wrapping_add(1));
        let this = run.get_value();
        if !is_chosen(state) || open_tab(state).is_none() {
            return;
        }
        // Tracked: about ten times a second while playing.
        let playing = state.region.moment_s().get().is_some();
        let Some(sound) = open.get() else { return };
        let have = state.region.pulse().with_untracked(|p| {
            p.as_ref()
                .is_some_and(|p| p.sound.same_recording(&sound.id()))
        });
        if have && !playing {
            return;
        }
        // Without a pulse, look again where the view scrolls to, and when the
        // band searched changes.
        if !have {
            searched.track();
        }
        let t = match playing {
            true => untrack(|| play_moment(state)),
            false => play_moment(state),
        };
        let none_here = state.region.pulse_search().get_untracked() == PulseSearch::NoneFound;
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
            if none_here && !playing {
                sleep_ms(SCROLL_SETTLE_MS).await;
                if run.try_get_value() != Some(this) {
                    return;
                }
            }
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
    // The text that there is none stays until there is one.
    if !have && state.region.pulse_search().get_untracked() != PulseSearch::NoneFound {
        set_search(state, PulseSearch::Looking);
    }
    let range = if playing {
        (t - AROUND_S, t)
    } else {
        (t - AROUND_S, t + AROUND_S)
    };
    let band = untrack(|| band(state, sound.key.rate));
    let found = between(state, &sound, &band, range, wanted).await;
    // The search for another recording has its own end.
    if !is_open_now(state, &sound) || untrack(|| locked_here(state)).is_some() {
        return;
    }
    let Some(found) = found else {
        if !have {
            set_search(state, PulseSearch::NoneFound);
        }
        return;
    };
    let index = at_moment(found.iter().map(|p| (p.start_s, p.end_s)), t, playing);
    match index {
        Some(i) => set(state, &sound, &found[i]),
        None if !have => set_search(state, PulseSearch::NoneFound),
        None => {}
    }
    if playing {
        // The next piece, so the pulse is there when the play position is.
        let _ = between(state, &sound, &band, (t + 0.5, t + 1.5), wanted).await;
    }
}

/// The spectrogram was clicked at `t` seconds. Shows the pulse there when the
/// tab is about a pulse.
pub fn clicked(state: AppState, t: f64) {
    if !untrack(|| is_chosen(state)) || state.playback.is_playing().get_untracked() {
        return;
    }
    let Some(sound) = untrack(|| sound(state)) else {
        return;
    };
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

/// Show the pulse `dir` of `part`, up to the end of the recording. A press
/// while one is looked for ends the search.
pub(super) fn step(state: AppState, part: Part, dir: Dir) {
    if state.region.stepping().get_untracked().is_some() {
        state.region.stepping().set(None);
        return;
    }
    state.region.stepping().set(Some(dir));
    leptos::task::spawn_local(async move {
        let sound = part.sound.clone();
        let still = || {
            state.region.stepping().try_get_untracked().flatten() == Some(dir)
                && is_open_now(state, &sound)
                && untrack(|| open_tab(state)).is_some()
        };
        let band = untrack(|| band(state, sound.key.rate));
        let found = find_beside(state, &part, &band, dir, &still).await;
        let is_open = still();
        if state.region.stepping().try_get_untracked().flatten() == Some(dir) {
            state.region.stepping().set(None);
        }
        if !is_open {
            return;
        }
        match found {
            Some(Some(p)) => {
                set(state, &sound, &p);
                stepped_to(state, &part, item(&p));
            }
            Some(None) => state.region.no_more().set(Some(NoMore {
                sound: sound.id(),
                start: part.start,
                dir,
                band,
            })),
            None => {}
        }
    });
}

/// `Some(None)`: there is none on that side. `None`: the search ended early.
async fn find_beside(
    state: AppState,
    part: &Part,
    band: &PulseBand,
    dir: Dir,
    wanted: &dyn Fn() -> bool,
) -> Option<Option<Pulse>> {
    let sound = &part.sound;
    let (start, end) = part.secs();
    // Past the pulse shown, so it is not found again.
    const GAP_S: f64 = 5e-4;
    let limit = sound.total as f64 / sound.rate();
    let mut near = match dir {
        Dir::Next => end.max(start + GAP_S),
        Dir::Previous => start,
    };
    while near > 0.0 && near < limit {
        let range = match dir {
            Dir::Next => (near, near + AROUND_S),
            Dir::Previous => (near - AROUND_S, near),
        };
        let found = between(state, sound, band, range, wanted).await?;
        let next = match dir {
            Dir::Next => found.iter().find(|p| p.start_s > start + GAP_S),
            Dir::Previous => found.iter().rev().find(|p| p.start_s < start - GAP_S),
        };
        if let Some(p) = next {
            return Some(Some(p.clone()));
        }
        near = match dir {
            Dir::Next => near + AROUND_S,
            Dir::Previous => near - AROUND_S,
        };
    }
    Some(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_goes_a_tenth_past_the_band() {
        let band = with_margin((78_000.0, 84_000.0), 384_000);
        assert_eq!((band.lo_hz, band.hi_hz), (70_200.0, 92_400.0));
        let band = with_margin((300.0, 96_000.0), 192_000);
        assert_eq!((band.lo_hz, band.hi_hz), (300.0, 96_000.0));
    }
}
