//! Inventory 2.3: the playback mode and the values of each mode.

use super::{plain, Entry, Governor, Role, Stage, Typed, Unit};
use crate::after_mode::AfterMode;
use crate::components::mode_button::{turn_auto_on, AutoSetting};
use crate::dsp::heterodyne::CombTuning;
use crate::dsp::pitch_shift::PitchFactor;
use crate::state::store_fields::*;
use crate::state::{AppState, OutputSnap, PlaybackMode};
use leptos::prelude::*;

/// An Auto switch of HET, TE or PS that `turn_auto_on` handles.
///
/// Effect B sets these values only when the HFR band moves, so a raw write
/// that turns Auto back on would leave the old value until then. Turning
/// Auto on goes through `turn_auto_on`, as the "A" button does: it works the
/// value out from the HFR band at once. With no HFR band it works out a TE
/// or PS factor for 0 Hz to Nyquist and leaves the HET values as they are.
/// Turning Auto off is a raw write, as the button's is; the value stays as
/// it was.
///
/// So applying a snapshot with Auto on does not always give back the value
/// the snapshot read: the check `round_trip` notes which values differ
/// (`setting_table::checks`).
macro_rules! auto_switch {
    ($key:literal, $label:literal, $field:ident, $which:expr) => {
        Entry::new(
            $key,
            $label,
            Stage::ModeAuto,
            Typed {
                get: |s: AppState| s.transform.$field().get_untracked(),
                set: |s: AppState, on: bool| {
                    if on {
                        turn_auto_on(s, $which)
                    } else {
                        s.transform.$field().set(false)
                    }
                },
                default: || true,
                sample: || false,
            },
        )
    };
}

/// A value that the Auto switch `$auto_key` (store field `$auto`) governs.
macro_rules! governed_by {
    ($auto_key:literal, $auto:ident) => {
        Governor {
            by: &[$auto_key],
            active: |s: AppState| s.transform.$auto().get_untracked(),
            release: |s: AppState| s.transform.$auto().set(false),
        }
    };
}

/// One part of the comb's tuning (`transform.het_comb`).
macro_rules! comb_part {
    ($key:literal, $label:literal, $part:ident, $sample:expr) => {
        Entry::new(
            $key,
            $label,
            Stage::ModeValue,
            Typed {
                get: |s: AppState| s.transform.het_comb().get_untracked().$part,
                set: |s: AppState, v| s.transform.het_comb().update(|c| c.$part = v),
                default: || CombTuning::default().$part,
                sample: || $sample,
            },
        )
    };
}

/// The pitch shift (`pitch`) or time expansion (`te`) added to `$mode`
/// (`transform.after`, inventory 2.3 "Pitch shift" and "Time expansion"
/// rows). `AfterModes` keeps both for each mode but only the ones that
/// `after_mode::takes_pitch` and `takes_te` allow.
macro_rules! after_part {
    ($key:literal, $label:literal, $mode:expr, $part:ident, $default:expr, $sample:expr) => {
        Entry::new(
            $key,
            $label,
            Stage::AfterMode,
            Typed {
                get: |s: AppState| s.transform.after().get_untracked().of($mode).$part,
                set: |s: AppState, v| {
                    s.transform.after().update(|a| {
                        let now = a.of($mode);
                        a.set($mode, AfterMode { $part: v, ..now })
                    })
                },
                default: || $default,
                sample: || $sample,
            },
        )
    };
}

pub(super) fn entries() -> Vec<Entry> {
    vec![
        Entry::new(
            "hear.mode",
            "Mode buttons 1:1, HET, TE, PS, ZC",
            Stage::Mode,
            // A raw write, and only when the mode changes (inventory 4.7):
            // the mode popup rebuilds its rows whenever the mode is written,
            // which ends a slider drag in it. The mode buttons' handler
            // (`select_bucket`) also turns HFR on and writes the focus
            // stack's saved mode; those are the entries `hear.hfr` and
            // `hear.mode_saved`, applied before this one.
            Typed {
                get: |s| s.playback.mode().get_untracked(),
                set: |s, mode: PlaybackMode| {
                    if s.playback.mode().get_untracked() != mode {
                        s.playback.mode().set(mode)
                    }
                },
                default: || PlaybackMode::Normal,
                sample: || PlaybackMode::TimeExpansion,
            },
        ),
        Entry::new(
            "hear.modes_extra",
            "Ctrl-click on a mode button",
            Stage::Mode,
            plain!(
                playback.modes_extra,
                Vec::new(),
                vec![PlaybackMode::PitchShift]
            ),
        )
        .role(Role::OutsideScenes),
        // HET.
        Entry::new(
            "hear.het.carriers_auto",
            "HET Carriers: Auto",
            Stage::ModeAuto,
            // A raw write: Effect B2 reads this switch and, when the HFR band
            // is set, works the carriers out again as soon as it turns on.
            // With no HFR band the carriers stay as they are.
            plain!(transform.het_comb_auto, true, false),
        ),
        Entry::new(
            "hear.het.carrier_count",
            "HET Carriers: 1 to 5",
            Stage::ModeValue,
            plain!(transform.het_comb_count, 1_u32, 3),
        )
        .governed(governed_by!("hear.het.carriers_auto", het_comb_auto)),
        Entry::new(
            "hear.het.comb",
            "HET Carriers: Comb",
            Stage::ModeValue,
            plain!(transform.het_ssb_comb, false, true),
        )
        .governed(governed_by!("hear.het.carriers_auto", het_comb_auto)),
        auto_switch!(
            "hear.het.carrier_auto",
            "HET Carrier: Auto",
            het_freq_auto,
            AutoSetting::HetCarrier
        ),
        Entry::new(
            "hear.het.carrier_hz",
            "Carrier or Lowest carrier",
            Stage::ModeValue,
            plain!(transform.het_frequency, 45_000.0, 6_000.0),
        )
        .unit(Unit::RecordingHz)
        .governed(governed_by!("hear.het.carrier_auto", het_freq_auto)),
        auto_switch!(
            "hear.het.range_auto",
            "HET Range: Auto",
            het_cutoff_auto,
            AutoSetting::HetCutoff
        ),
        Entry::new(
            "hear.het.range_hz",
            "HET Range",
            Stage::ModeValue,
            plain!(transform.het_cutoff, 15_000.0, 5_000.0),
        )
        .unit(Unit::HeardHz)
        .governed(governed_by!("hear.het.range_auto", het_cutoff_auto)),
        Entry::new(
            "hear.het.spacing_hz",
            "HET Spacing",
            Stage::ModeValue,
            plain!(transform.het_comb_spacing, 30_000.0, 20_000.0),
        )
        .unit(Unit::RecordingHz)
        .governed(governed_by!("hear.het.carriers_auto", het_comb_auto)),
        comb_part!(
            "hear.het.comb.band_width_hz",
            "HET Band width",
            width_hz,
            6_000.0
        )
        .unit(Unit::RecordingHz),
        comb_part!(
            "hear.het.comb.edge_hz",
            "HET comb: band edge (drag in Fine output adjustment)",
            edge_hz,
            1_000.0
        )
        .unit(Unit::RecordingHz),
        comb_part!(
            "hear.het.comb.heard_low_hz",
            "HET comb: heard low edge (drag in Fine output adjustment)",
            heard_lo_hz,
            2_000.0
        )
        .unit(Unit::HeardHz),
        comb_part!(
            "hear.het.comb.step_hz",
            "HET comb: By pitch, Step per band",
            step_hz,
            2_000.0
        )
        .unit(Unit::HeardHz),
        comb_part!(
            "hear.het.comb.left_to_right",
            "HET comb: Low left, high right",
            left_to_right,
            true
        ),
        // TE, PS, ZC.
        auto_switch!(
            "hear.te.factor_auto",
            "TE Factor: Auto",
            te_factor_auto,
            AutoSetting::TeFactor
        ),
        Entry::new(
            "hear.te.factor",
            "TE Factor",
            Stage::ModeValue,
            plain!(transform.te_factor, 10.0, 4.0),
        )
        .governed(governed_by!("hear.te.factor_auto", te_factor_auto)),
        auto_switch!(
            "hear.ps.factor_auto",
            "PS Division: Auto",
            ps_factor_auto,
            AutoSetting::PsFactor
        ),
        Entry::new(
            "hear.ps.factor",
            "PS Division",
            Stage::ModeValue,
            plain!(
                transform.ps_factor,
                PitchFactor::down(10.0),
                PitchFactor::down(4.0)
            ),
        )
        .governed(governed_by!("hear.ps.factor_auto", ps_factor_auto)),
        Entry::new(
            "hear.ps.offset_hz",
            "PS Offset",
            Stage::ModeValue,
            plain!(transform.ps_offset_hz, 0.0, 500.0),
        )
        .unit(Unit::HeardHz),
        Entry::new(
            "hear.zc.division",
            "ZC Division",
            Stage::ModeValue,
            plain!(transform.zc_factor, 8.0, 16.0),
        ),
        // The pitch shift and time expansion added to each mode.
        Entry::new(
            "hear.het.then_pitch_auto",
            "Pitch shift after HET: Auto",
            Stage::ModeAuto,
            // A raw write: Effect B3 reads this switch and works the pitch
            // shift out again from the comb's bands as soon as it turns on.
            plain!(transform.het_pitch_auto, true, false),
        ),
        after_part!(
            "hear.het.then_pitch",
            "Pitch shift after HET",
            PlaybackMode::Heterodyne,
            pitch,
            PitchFactor::NONE,
            PitchFactor::down(2.0)
        )
        .governed(governed_by!("hear.het.then_pitch_auto", het_pitch_auto)),
        after_part!(
            "hear.het.then_te",
            "Time expansion after HET",
            PlaybackMode::Heterodyne,
            te,
            1.0,
            4.0
        ),
        after_part!(
            "hear.te.then_pitch",
            "Pitch shift after TE",
            PlaybackMode::TimeExpansion,
            pitch,
            PitchFactor::NONE,
            PitchFactor::down(2.0)
        ),
        after_part!(
            "hear.ps.then_te",
            "Time expansion after PS",
            PlaybackMode::PitchShift,
            te,
            1.0,
            4.0
        ),
        after_part!(
            "hear.zc.then_pitch",
            "Pitch shift after ZC",
            PlaybackMode::ZeroCrossing,
            pitch,
            PitchFactor::NONE,
            PitchFactor::down(2.0)
        ),
        after_part!(
            "hear.zc.then_te",
            "Time expansion after ZC",
            PlaybackMode::ZeroCrossing,
            te,
            1.0,
            4.0
        ),
        Entry::new(
            "hear.output_snap",
            "Fine output adjustment: Snap",
            Stage::ModeValue,
            plain!(viewmode.output_snap, OutputSnap::Free, OutputSnap::Standard),
        )
        .role(Role::OutsideScenes),
    ]
}
