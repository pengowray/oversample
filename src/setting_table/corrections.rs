//! Inventory 2.10: corrections of the recording that are settings of the
//! app. The others (the time-expansion correction, a file's own lowest bat
//! frequency, the noise profile, a project's clock and timeline) are kept in
//! the `.batm` or `.batproj` and are written by functions that also save the
//! file; `listing.rs` gives the reasons.

use super::{Entry, Role, Stage, Typed, Unit};
use crate::settings::keys;
use crate::state::store_fields::*;
use leptos::prelude::*;

pub(super) fn entries() -> Vec<Entry> {
    vec![Entry::new(
        "corrections.lowest_bat_hz",
        "Lowest bat frequency",
        Stage::Other,
        // Writes the value in memory only. `AppState::set_lowest_bat_hz`,
        // which the Settings window uses, also saves it in localStorage.
        Typed {
            get: |s| s.call_detection.params().with_untracked(|p| p.min_bat_hz),
            set: |s, hz: f32| s.call_detection.params().update(|p| p.min_bat_hz = hz),
            default: || crate::dsp::ultrasonic::DEFAULT_LOWEST_BAT_HZ,
            sample: || 20_000.0,
        },
    )
    .stored(keys::LOWEST_BAT_HZ)
    .unit(Unit::RecordingHz)
    .role(Role::OutsideScenes)]
}
