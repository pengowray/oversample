//! The place that the list of unlikely birds is worked out for
//! (`super::location`), when the sound has none of its own: the live mic, and
//! recordings without a GPS position. The user chooses it in the Location menu
//! of the Call detection tab's settings: this device's position, or a point on
//! the map. A recording's own position is always used for that recording, unless
//! Location is Off there.
//!
//! The choice is stored. For "My location" only that is stored, not the
//! position, which is asked for again the first time it is needed.

use crate::device_location::{ask, LocationError};
use crate::recording_place::{file_place, file_week, Place};
use crate::settings::{get_raw, keys, set_raw};
use crate::state::store_fields::*;
use crate::state::{AppState, ClassifierStateStoreFields, LoadedFile};
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::cell::Cell;

/// The place for sound that has none of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PlaceChoice {
    #[default]
    Off,
    /// This device's position (`ClassifierState::device_position`).
    Me,
    /// A point on the map: latitude and longitude.
    Point(f32, f32),
}

impl PlaceChoice {
    fn to_stored(self) -> String {
        match self {
            PlaceChoice::Off => "off".into(),
            PlaceChoice::Me => "me".into(),
            PlaceChoice::Point(lat, lon) => format!("{lat},{lon}"),
        }
    }

    fn from_stored(s: &str) -> Self {
        match s {
            "me" => PlaceChoice::Me,
            _ => parse_point(s).map_or(PlaceChoice::Off, |(lat, lon)| PlaceChoice::Point(lat, lon)),
        }
    }

    pub fn stored() -> Self {
        get_raw(keys::CLASSIFIER_PLACE).map_or(PlaceChoice::Off, |s| Self::from_stored(&s))
    }
}

fn parse_point(s: &str) -> Option<(f32, f32)> {
    let (lat, lon) = s.split_once(',')?;
    Some((lat.parse().ok()?, lon.parse().ok()?))
        .filter(|(lat, lon): &(f32, f32)| lat.abs() <= 90.0 && lon.abs() <= 180.0)
}

/// The point last chosen on a map.
pub fn stored_point() -> Option<(f32, f32)> {
    parse_point(&get_raw(keys::MAP_POINT)?)
}

/// Offer `point`, chosen on a map, here and in the Recordings library.
pub fn note_point(state: AppState, (lat, lon): (f32, f32)) {
    set_raw(keys::MAP_POINT, &format!("{lat},{lon}"));
    state.classifier.map_point().set(Some((lat, lon)));
}

/// Finding this device's position.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Locating {
    #[default]
    Idle,
    Waiting,
    /// What the system says.
    Failed(String),
}

thread_local! {
    /// This device's position was asked for since the page loaded.
    static ASKED: Cell<bool> = const { Cell::new(false) };
}

pub fn choose(state: AppState, choice: PlaceChoice) {
    if let PlaceChoice::Point(lat, lon) = choice {
        note_point(state, (lat, lon));
    }
    set_raw(keys::CLASSIFIER_PLACE, &choice.to_stored());
    state.classifier.locating().set(Locating::Idle);
    state.classifier.place_choice().set(choice);
    forget_lists(state);
    if choice == PlaceChoice::Me {
        locate(state);
    }
}

/// Location for recordings with a GPS position: their own, or Off.
pub fn use_own(state: AppState, on: bool) {
    state.call_detection.use_own_place().set(on);
    forget_lists(state);
}

/// The lists of all files are worked out again where they are shown: those of
/// the place before must not mark anything.
fn forget_lists(state: AppState) {
    state.classifier.occurrence().update(|m| m.clear());
}

/// Ask for this device's position. When there is none, the reason is in
/// `ClassifierState::locating`.
pub fn locate(state: AppState) {
    let locating = state.classifier.locating();
    if locating.get_untracked() == Locating::Waiting {
        return;
    }
    ASKED.set(true);
    locating.set(Locating::Waiting);
    spawn_local(async move {
        locating.set(match ask(state).await {
            Ok(_) => Locating::Idle,
            Err(LocationError::Denied) => Locating::Failed("Location permission denied".into()),
            Err(LocationError::Unavailable(m)) => {
                Locating::Failed(format!("Location unavailable: {m}"))
            }
        });
    });
}

/// The chosen place's latitude and longitude. For "My location" chosen in an
/// earlier session, the first call asks for the position. Reactive.
pub fn position(state: AppState) -> Option<(f32, f32)> {
    match state.classifier.place_choice().get() {
        PlaceChoice::Off => None,
        PlaceChoice::Point(lat, lon) => Some((lat, lon)),
        PlaceChoice::Me => {
            let known = state.classifier.device_position().get();
            if known.is_none() && !ASKED.get() {
                // Not now: this can be inside an Effect or a memo.
                ASKED.set(true);
                spawn_local(async move { locate(state) });
            }
            known
        }
    }
}

/// The place and week for `file`: its own, else the chosen place in the week
/// it was made. `None` where Location is Off. Reactive.
pub fn of_file(state: AppState, file: &LoadedFile) -> Option<Place> {
    match file_place(file) {
        Some(own) => state.call_detection.use_own_place().get().then_some(own),
        None => position(state).map(|(lat, lon)| Place {
            lat,
            lon,
            week: file_week(file),
        }),
    }
}

/// The place and week for the live mic. Reactive.
pub fn of_live_sound(state: AppState) -> Option<Place> {
    let (lat, lon) = position(state)?;
    let today = js_sys::Date::new_0();
    let week = oversample_ipc::classifier::week_of(today.get_month() + 1, today.get_date());
    Some(Place { lat, lon, week })
}

/// "Hide birds unlikely here", stored.
pub fn set_hide(state: AppState, on: bool) {
    crate::settings::set_bool(keys::HIDE_UNLIKELY, on);
    state.call_detection.hide_unlikely().set(on);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_read_back_as_it_was_stored() {
        for c in [
            PlaceChoice::Off,
            PlaceChoice::Me,
            PlaceChoice::Point(-33.9, 151.2),
        ] {
            assert_eq!(PlaceChoice::from_stored(&c.to_stored()), c);
        }
        for bad in ["", "x,y", "100,0", "NaN,0"] {
            assert_eq!(PlaceChoice::from_stored(bad), PlaceChoice::Off, "{bad}");
        }
    }
}
