//! Settings that the app's controls write to localStorage, while a scene is
//! open.
//!
//! The controls write as the user moves them. While a scene is open,
//! `settings::set_raw` and `remove_raw` ask [`held`] and leave these keys
//! alone, so a reload brings back the user's own settings. After "Close scene
//! and keep these settings", [`write_changed`] stores the ones that changed.

use crate::setting_table::{entry, Kept, Snapshot};
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::Cell;

/// Each stored setting that a scene can change, and how its control stores
/// it. The keys of the table entries are found from the table.
pub(super) const WRITERS: &[(&str, fn(AppState))] = &[
    (keys::PLAYHEAD_POSITION, |s| {
        let v = s.view.playhead_position().get_untracked();
        settings::set_raw(keys::PLAYHEAD_POSITION, v.key())
    }),
    (keys::FFT_MODE, |s| {
        settings::set_raw(keys::FFT_MODE, &s.spect.fft_mode().get_untracked().key())
    }),
    (keys::SHIELD_STYLE, |s| {
        let v = s.viewmode.shield_style().get_untracked();
        settings::set_raw(keys::SHIELD_STYLE, v.key())
    }),
    (keys::SMEAR, |s| {
        settings::set_raw(keys::SMEAR, s.spect.smear().get_untracked().key())
    }),
    (keys::VOICE_SETTINGS, |s| {
        crate::voice::save_settings(s.voice.settings().get_untracked())
    }),
    (keys::VIEW_3D, |s| {
        settings::set_bool(keys::VIEW_3D, s.spect.view_3d().get_untracked())
    }),
    (keys::TILT_3D, crate::view_3d::save_tilt),
    (keys::HEIGHT_3D, |s| {
        let v = s.spect.height_3d().get_untracked();
        settings::set_raw(keys::HEIGHT_3D, &v.to_string())
    }),
    (keys::SEE_THROUGH_3D, |s| {
        let v = s.spect.see_through_3d().get_untracked();
        settings::set_raw(keys::SEE_THROUGH_3D, &v.to_string())
    }),
    (keys::FRONT_OPACITY_3D, |s| {
        let v = s.spect.front_opacity_3d().get_untracked();
        settings::set_raw(keys::FRONT_OPACITY_3D, &v.to_string())
    }),
    (keys::WAVE_MODE, |s| {
        let v = s.viewmode.waveform_view().get_untracked();
        settings::set_raw(keys::WAVE_MODE, v.key())
    }),
    (keys::WAVE_OVERLAY_LR, |s| {
        let v = s.viewmode.wave_overlay_lr().get_untracked();
        settings::set_bool(keys::WAVE_OVERLAY_LR, v)
    }),
    (keys::WAVE_LANES_SHARED, |s| {
        let v = s.viewmode.wave_lanes_shared().get_untracked();
        settings::set_bool(keys::WAVE_LANES_SHARED, v)
    }),
    (keys::WAVE_BELOW, |s| {
        settings::set_bool(keys::WAVE_BELOW, s.viewmode.wave_below().get_untracked())
    }),
    (keys::WAVE_BELOW_PCT, |s| {
        crate::components::wave_below::save_pct(s.viewmode.wave_below_pct().get_untracked())
    }),
    (keys::PIP_PULSE, |s| {
        settings::set_bool(keys::PIP_PULSE, s.viewmode.pip_pulse().get_untracked())
    }),
    (keys::PIP_SPECTRUM, |s| {
        settings::set_bool(
            keys::PIP_SPECTRUM,
            s.viewmode.pip_spectrum().get_untracked(),
        )
    }),
    (keys::PIP_MAP, |s| {
        settings::set_bool(keys::PIP_MAP, s.viewmode.pip_map().get_untracked())
    }),
    (keys::PIP_FORMANTS, |s| {
        settings::set_bool(
            keys::PIP_FORMANTS,
            s.viewmode.pip_formants().get_untracked(),
        )
    }),
    (keys::PIP_DRAWING, |s| {
        settings::set_bool(keys::PIP_DRAWING, s.viewmode.pip_drawing().get_untracked())
    }),
    (keys::PIP_GARDEN, |s| {
        settings::set_bool(keys::PIP_GARDEN, s.viewmode.pip_garden().get_untracked())
    }),
    (keys::PIP_DRAWING_STYLE, |s| {
        let v = s.viewmode.pip_drawing_style().get_untracked();
        settings::set_raw(keys::PIP_DRAWING_STYLE, v.key())
    }),
    (keys::PIP_DRAWING_OFF, |s| {
        let v = s.viewmode.pip_drawing_off().get_untracked();
        settings::set_raw(keys::PIP_DRAWING_OFF, &v.text())
    }),
    (keys::ABSTRACT_OFF, |s| {
        let v = s.viewmode.abstract_off().get_untracked();
        settings::set_raw(keys::ABSTRACT_OFF, &v.text())
    }),
    (keys::ABSTRACT_HEARS, |s| {
        let v = s.viewmode.abstract_hears().get_untracked();
        settings::set_raw(keys::ABSTRACT_HEARS, v.key())
    }),
    (keys::PIP_CALL_ON_PULSE, |s| {
        let v = s.viewmode.pip_call_on_pulse().get_untracked();
        settings::set_bool(keys::PIP_CALL_ON_PULSE, v)
    }),
    (
        keys::SCORE_STRIPS,
        crate::components::file_sidebar::call_detection_panel::save_strips,
    ),
];

thread_local! {
    static HOLDING: Cell<bool> = const { Cell::new(false) };
}

/// From now on the settings in [`WRITERS`] are not stored, or are again.
pub(super) fn hold(on: bool) {
    HOLDING.set(on);
}

/// Whether a write to the localStorage key `key` is left out now.
pub fn held(key: &str) -> bool {
    HOLDING.get() && WRITERS.iter().any(|(k, _)| *k == key)
}

/// Stores the settings whose value differs from the one in `own`, the user's
/// settings from before the scene. The others stay as stored, or not stored.
pub(super) fn write_changed(state: AppState, own: &Snapshot) {
    for (storage_key, write) in WRITERS {
        let changed = own.iter().any(|(key, v)| {
            entry(key)
                .is_some_and(|e| e.kept == Kept::LocalStorage(storage_key) && e.get(state) != *v)
        });
        if changed {
            write(state);
        }
    }
}
