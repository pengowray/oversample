//! Inventory 2.8: what plays, and the transport.

use super::{plain, Entry, Role, Stage, Unit};
use crate::settings::keys;
use crate::state::store_fields::*;
use crate::state::{PlayStartMode, Selection};
use leptos::prelude::*;

pub(super) fn entries() -> Vec<Entry> {
    vec![
        Entry::new(
            "play.start_mode",
            "Play: Auto, All, From here, Selected",
            Stage::Other,
            plain!(playback.start_mode, PlayStartMode::Auto, PlayStartMode::All),
        )
        .role(Role::OutsideScenes),
        Entry::new(
            "play.selection",
            "The selection",
            // Inventory 5.1 step 4: the selection's band tunes HET when it
            // plays.
            Stage::Selections,
            plain!(
                interaction.selection,
                None,
                Some(Selection {
                    time_start: 0.5,
                    time_end: 1.0,
                    freq_low: Some(5_000.0),
                    freq_high: Some(9_000.0),
                })
            ),
        )
        .per_file()
        .unit(Unit::RecordingTimeAndHz),
        Entry::new(
            "play.hfr_nudge",
            "Suggest HFR when playing or monitoring 1:1",
            Stage::Other,
            plain!(dialogs.hfr_nudge_enabled, true, false),
        )
        .stored(keys::HFR_NUDGE_ENABLED)
        .role(Role::OutsideScenes),
        Entry::new(
            "play.timeline_solo_row",
            "Timeline row that plays (Solo)",
            Stage::Other,
            plain!(timeline.only_row, None, Some(0_usize)),
        )
        .role(Role::OutsideScenes),
    ]
}
