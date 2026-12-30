//! Inventory 2.5: playback gain.

use super::{plain, Entry, Role, Stage, Typed, Unit};
use crate::settings::keys;
use crate::state::store_fields::*;
use crate::state::{AppState, GainMode, PeakSource};
use leptos::prelude::*;

fn hfr_on(s: AppState) -> bool {
    s.viewmode.focus_stack().with_untracked(|f| f.hfr_enabled())
}

pub(super) fn entries() -> Vec<Entry> {
    vec![
        Entry::new(
            "hear.gain.mode",
            "Gain: Manual, Peak, AGC",
            Stage::GainMode,
            // Writes the mode and `gain.auto` (whether the mode is Peak or
            // AGC). `FileSettings::apply_to_state` writes the gain mode
            // through this entry. `set_gain_mode`
            // would also change the mode the Gain switch turns back on,
            // which is its own entry (`hear.gain.last_auto_mode`).
            Typed {
                get: |s| s.gain.mode().get_untracked(),
                set: |s, mode: GainMode| {
                    s.gain.mode().set(mode);
                    s.gain.auto().set(mode.is_auto());
                },
                default: || GainMode::Off,
                sample: || GainMode::Manual,
            },
        )
        .per_file(),
        Entry::new(
            "hear.gain.last_auto_mode",
            "Gain switch: the mode it turns back on",
            Stage::GainMode,
            plain!(gain.mode_last_auto, GainMode::AutoPeak, GainMode::Adaptive),
        )
        .role(Role::Companion),
        // The gain is held as the gain for the HFR state in force
        // (`gain.db`) and the gain for the other one (`gain.db_stash`);
        // `toggle_hfr` swaps them (inventory 4.5). These two entries name
        // the gains by HFR state, as `FileSettings` stores them, and write
        // whichever field holds that state's gain now. HFR is applied
        // before them.
        Entry::new(
            "hear.gain.db_hfr_off",
            "Boost (with HFR off)",
            Stage::GainValue,
            Typed {
                get: |s| {
                    if hfr_on(s) {
                        s.gain.db_stash().get_untracked()
                    } else {
                        s.gain.db().get_untracked()
                    }
                },
                set: |s, db: f64| {
                    if hfr_on(s) {
                        s.gain.db_stash().set(db)
                    } else {
                        s.gain.db().set(db)
                    }
                },
                default: || 0.0,
                sample: || 6.0,
            },
        )
        .per_file()
        .unit(Unit::Db),
        Entry::new(
            "hear.gain.db_hfr_on",
            "Boost (with HFR on)",
            Stage::GainValue,
            Typed {
                get: |s| {
                    if hfr_on(s) {
                        s.gain.db().get_untracked()
                    } else {
                        s.gain.db_stash().get_untracked()
                    }
                },
                set: |s, db: f64| {
                    if hfr_on(s) {
                        s.gain.db().set(db)
                    } else {
                        s.gain.db_stash().set(db)
                    }
                },
                default: || 0.0,
                sample: || 12.0,
            },
        )
        .per_file()
        .unit(Unit::Db),
        Entry::new(
            "hear.gain.peak_from",
            "Peak from: 30s, Full, Sel, DSP",
            Stage::GainValue,
            plain!(gain.peak_source, PeakSource::First30s, PeakSource::FullWave),
        ),
        Entry::new(
            "hear.gain.live",
            "Gain switch while monitoring",
            Stage::GainValue,
            plain!(gain.live_on, false, true),
        )
        .role(Role::OutsideScenes),
        Entry::new(
            "hear.gain.live_db",
            "Live gain (the Boost slider while monitoring)",
            Stage::GainValue,
            plain!(gain.live_db, crate::state::LIVE_GAIN_DB, 6.0),
        )
        .unit(Unit::Db)
        .role(Role::OutsideScenes),
        Entry::new(
            "hear.gain.nudge",
            "Suggest Gain when playback is very quiet",
            Stage::Other,
            plain!(dialogs.gain_nudge_enabled, true, false),
        )
        .stored(keys::GAIN_NUDGE_ENABLED)
        .role(Role::OutsideScenes),
    ]
}
