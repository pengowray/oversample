//! Inventory 2.4 (the HFR band, HFR, PASS and the EQ) and 2.7 (channels).

use super::{plain, Entry, Governor, Role, Stage, Typed, Unit};
use crate::audio::source::ChannelView;
use crate::dsp::filters::BandMode;
use crate::dsp::formant_follow::{FormantGaps, FormantPass};
use crate::focus_stack::FocusRange;
use crate::state::store_fields::*;
use crate::state::{AppState, BandpassMode, BandpassRange, FilterQuality, PlaybackMode};
use leptos::prelude::*;

fn hfr_on(s: AppState) -> bool {
    s.viewmode.focus_stack().with_untracked(|f| f.hfr_enabled())
}

/// Effect D in `components/mode_button.rs` rewrites the quality and the dB
/// values while PASS is Auto.
fn pass_auto(s: AppState) -> bool {
    s.filter.bandpass_mode().get_untracked() == BandpassMode::Auto
}

/// Effect D copies the HFR band into the band-pass edges while PASS is
/// Auto, and while it is On and follows the HFR band.
fn pass_edges_follow_band(s: AppState) -> bool {
    match s.filter.bandpass_mode().get_untracked() {
        BandpassMode::Auto => true,
        BandpassMode::On => s.filter.bandpass_range().get_untracked() == BandpassRange::FollowFocus,
        BandpassMode::Off => false,
    }
}

const PASS_AUTO: Governor = Governor {
    by: &["hear.band_pass"],
    active: pass_auto,
    release: |s| s.filter.bandpass_mode().set(BandpassMode::On),
};

/// One value of `filter.formants`. The width is of the formants as they are
/// measured, which a time-expansion correction doesn't convert either
/// ("Formants up to").
macro_rules! formants_part {
    ($key:literal, $label:literal, $part:ident, $sample:expr) => {
        Entry::new(
            $key,
            $label,
            Stage::PassValue,
            Typed {
                get: |s| s.filter.formants().get_untracked().$part,
                set: |s, v| s.filter.formants().update(|f| f.$part = v),
                default: || FormantPass::default().$part,
                sample: || $sample,
            },
        )
    };
}

pub(super) fn entries() -> Vec<Entry> {
    vec![
        Entry::new(
            "hear.hfr_band_hz",
            "HFR band",
            Stage::HfrBand,
            // The user's own band, the focus stack's base layer (inventory
            // 4.3). Written straight into that layer, keeping any Bat book or
            // annotation band above it, then the HFR band outputs are worked
            // out again. `set_band_ff_range`, which the band handles use,
            // would instead move the top layer and mark it adopted, so taking
            // that layer off later would no longer bring the user's band
            // back.
            Typed {
                get: |s| s.viewmode.focus_stack().with_untracked(|f| f.user_range()),
                set: |s, range: FocusRange| {
                    s.viewmode.focus_stack().update(|f| {
                        let (_, overrides) = f.focus_selections();
                        f.set_focus_selections(range, overrides);
                    });
                    s.sync_focus_outputs();
                },
                default: FocusRange::inactive,
                sample: || FocusRange::new(4_000.0, 8_000.0).with_mark(Some(6_000.0)),
            },
        )
        .per_file()
        .unit(Unit::RecordingHz),
        Entry::new(
            "hear.hfr",
            "HFR",
            Stage::Hfr,
            // Through `toggle_hfr`, and only when HFR changes (inventory 4.1).
            // `toggle_hfr` also stores the mode and PASS in the focus stack,
            // sets the mode and PASS, and swaps the two gains: the gains stay
            // with their HFR state, and the entries applied after this one
            // write the mode, PASS and the focus stack's saved values. A raw
            // write of the focus stack's switch would leave the two gains on
            // the wrong HFR state.
            Typed {
                get: hfr_on,
                set: |s, on: bool| {
                    if hfr_on(s) != on {
                        s.toggle_hfr()
                    }
                },
                default: || false,
                sample: || true,
            },
        ),
        Entry::new(
            "hear.mode_saved",
            "Mode that HFR returns to (kept in the focus stack)",
            Stage::HfrSaved,
            Typed {
                get: |s| {
                    s.viewmode
                        .focus_stack()
                        .with_untracked(|f| f.saved_playback_mode())
                },
                set: |s, mode: Option<PlaybackMode>| {
                    s.viewmode
                        .focus_stack()
                        .update(|f| f.set_saved_playback_mode(mode))
                },
                default: || None,
                sample: || Some(PlaybackMode::Heterodyne),
            },
        )
        .role(Role::Companion),
        Entry::new(
            "hear.band_pass_saved",
            "PASS that HFR returns to (kept in the focus stack)",
            Stage::HfrSaved,
            // While HFR is on, `FileSettings` takes the file's own PASS from
            // here (inventory 2.4, PASS row).
            Typed {
                get: |s| {
                    s.viewmode
                        .focus_stack()
                        .with_untracked(|f| f.saved_bandpass_mode())
                },
                set: |s, mode: Option<BandpassMode>| {
                    s.viewmode
                        .focus_stack()
                        .update(|f| f.set_saved_bandpass_mode(mode))
                },
                default: || None,
                sample: || Some(BandpassMode::On),
            },
        )
        .role(Role::Companion),
        Entry::new(
            "hear.band_pass",
            "PASS: Off, and the other choices (Auto or On)",
            Stage::PassMode,
            // A raw write. The PASS menu's "HFR band" with HFR off also turns HFR
            // on; HFR is its own entry, applied before this one.
            // `AppState::new` starts PASS at Auto; a file's own settings
            // (`FileSettings::default`) start it at Off, and the file-switch
            // Effect writes those when a file opens.
            plain!(filter.bandpass_mode, BandpassMode::Auto, BandpassMode::On),
        )
        .per_file(),
        Entry::new(
            "hear.band_pass_follows",
            "PASS: HFR band, Fixed band, Formants",
            Stage::PassMode,
            plain!(
                filter.bandpass_range,
                BandpassRange::FollowFocus,
                BandpassRange::Locked
            ),
        )
        .per_file(),
        formants_part!(
            "hear.formants.picks",
            "PASS, Formants: F1 to F4",
            picks,
            [false, true, true, false]
        ),
        formants_part!(
            "hear.formants.width_hz",
            "PASS, Formants: Width",
            width_hz,
            800.0
        ),
        formants_part!(
            "hear.formants.gaps",
            "PASS, Formants: Gaps",
            gaps,
            FormantGaps::Mute
        ),
        Entry::new(
            "hear.band_hz",
            "PASS, Fixed band: the edges in kHz",
            Stage::PassValue,
            Typed {
                get: |s| {
                    (
                        s.filter.freq_low().get_untracked(),
                        s.filter.freq_high().get_untracked(),
                    )
                },
                set: |s, (lo, hi): (f64, f64)| {
                    s.filter.freq_low().set(lo);
                    s.filter.freq_high().set(hi);
                },
                default: || (20_000.0, 60_000.0),
                sample: || (5_000.0, 9_000.0),
            },
        )
        .per_file()
        .unit(Unit::RecordingHz)
        .governed(Governor {
            by: &["hear.band_pass", "hear.band_pass_follows"],
            active: pass_edges_follow_band,
            release: |s| {
                s.filter.bandpass_mode().set(BandpassMode::On);
                s.filter.bandpass_range().set(BandpassRange::Locked);
            },
        }),
        Entry::new(
            "hear.band_pass_quality",
            "PASS: Fast, HQ",
            Stage::PassValue,
            plain!(filter.quality, FilterQuality::Spectral, FilterQuality::Fast),
        )
        .per_file()
        .governed(PASS_AUTO),
        Entry::new(
            "hear.eq.bands",
            "EQ bands: 3, 4",
            Stage::PassValue,
            plain!(filter.band_mode, BandMode::ThreeBand, BandMode::FourBand),
        )
        .per_file(),
        Entry::new(
            "hear.eq.above_db",
            "EQ: Above",
            Stage::PassValue,
            plain!(filter.db_above, -60.0, -30.0),
        )
        .per_file()
        .unit(Unit::Db)
        .governed(PASS_AUTO),
        Entry::new(
            "hear.eq.harmonics_db",
            "EQ: Harm",
            Stage::PassValue,
            plain!(filter.db_harmonics, -30.0, -20.0),
        )
        .per_file()
        .unit(Unit::Db),
        Entry::new(
            "hear.eq.band_db",
            "EQ: Band",
            Stage::PassValue,
            plain!(filter.db_selected, 0.0, -6.0),
        )
        .per_file()
        .unit(Unit::Db)
        .governed(PASS_AUTO),
        Entry::new(
            "hear.eq.below_db",
            "EQ: Below",
            Stage::PassValue,
            plain!(filter.db_below, -60.0, -30.0),
        )
        .per_file()
        .unit(Unit::Db)
        .governed(PASS_AUTO),
    ]
}

pub(super) fn channel_entries() -> Vec<Entry> {
    vec![Entry::new(
        "hear.channels",
        "Ch",
        Stage::Channels,
        // Through `channel_choice::set` (inventory 4.10): it clears the tile
        // caches and the columns kept for each file, and tells the
        // classifiers, so the picture and the scans follow the new channels.
        // A raw write would leave the old channels' tiles on screen.
        Typed {
            get: |s| s.viewmode.channel_view().get_untracked(),
            set: |s, view: ChannelView| {
                if s.viewmode.channel_view().get_untracked() != view {
                    crate::channel_choice::set(s, view)
                }
            },
            default: || ChannelView::Stereo,
            sample: || ChannelView::MonoMix,
        },
    )]
}
