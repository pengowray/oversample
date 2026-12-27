//! PASS as the user chooses it: one of [`PassBand`]. The stores and the scene
//! files have it as two settings, `filter.bandpass_mode` and
//! `filter.bandpass_range`. Read the choice with [`now`] and change it with
//! [`choose`].

use crate::components::hfr_switch::{hfr_band, nyquist_for_current};
use crate::dsp::filters::BandMode;
use crate::formant_pass;
use crate::state::store_fields::*;
use crate::state::{AppState, BandpassMode, BandpassRange, FilterQuality, PlaybackMode};
use leptos::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassBand {
    Off,
    /// The HFR band. With the levels at their start values it is stored as
    /// Auto, which does not filter in HET, because HET has a band of its own.
    /// With other levels it is stored as On.
    Hfr,
    /// A band that stays where it is.
    Fixed,
    /// A band around each chosen formant (`crate::formant_pass`).
    Formants,
}

/// The narrowest band that can be typed, in Hz.
const MIN_WIDTH_HZ: f64 = 50.0;

fn choice(mode: BandpassMode, range: BandpassRange) -> PassBand {
    match (mode, range) {
        (BandpassMode::Off, _) => PassBand::Off,
        (BandpassMode::Auto, _) | (BandpassMode::On, BandpassRange::FollowFocus) => PassBand::Hfr,
        (BandpassMode::On, BandpassRange::Locked) => PassBand::Fixed,
        (BandpassMode::On, BandpassRange::Formants) => PassBand::Formants,
    }
}

/// The choice in use. Tracked.
pub fn now(state: AppState) -> PassBand {
    choice(
        state.filter.bandpass_mode().get(),
        state.filter.bandpass_range().get(),
    )
}

/// What the PASS switch turns on: the last choice. For the HFR band while HFR
/// is off it is the fixed band, because the switch must not turn on HFR too.
/// Tracked.
pub fn when_turned_on(state: AppState) -> PassBand {
    match state.filter.bandpass_range().get() {
        BandpassRange::Formants => PassBand::Formants,
        BandpassRange::Locked => PassBand::Fixed,
        BandpassRange::FollowFocus => {
            match state.viewmode.focus_stack().with(|s| s.hfr_enabled()) {
                true => PassBand::Hfr,
                false => PassBand::Fixed,
            }
        }
    }
}

pub fn choose(state: AppState, band: PassBand) {
    let filter = state.filter;
    match band {
        PassBand::Off => {
            // Auto ignores the range, so the range can be from an earlier
            // choice. The switch must turn on the HFR band again.
            if filter.bandpass_mode().get_untracked() == BandpassMode::Auto {
                filter.bandpass_range().set(BandpassRange::FollowFocus);
            }
            filter.bandpass_mode().set(BandpassMode::Off);
        }
        PassBand::Hfr => {
            let stack = state.viewmode.focus_stack();
            if !stack.with_untracked(|s| s.hfr_enabled()) {
                stack.update(|s| s.set_saved_playback_mode(Some(PlaybackMode::Normal)));
                state.toggle_hfr();
            }
            filter.bandpass_range().set(BandpassRange::FollowFocus);
            filter
                .bandpass_mode()
                .set(match untrack(|| levels_changed(state)) {
                    true => BandpassMode::On,
                    false => BandpassMode::Auto,
                });
        }
        PassBand::Fixed => {
            if let Some(edges) = untrack(|| fixed_band(state)) {
                set_fixed_band(state, edges);
            }
            filter.bandpass_range().set(BandpassRange::Locked);
            filter.bandpass_mode().set(BandpassMode::On);
        }
        PassBand::Formants => {
            filter.bandpass_range().set(BandpassRange::Formants);
            filter.bandpass_mode().set(BandpassMode::On);
        }
    }
}

/// The fixed band, in Hz: the one in use, or else the last one that was. The
/// HFR band when there was none, or when none of it is in the recording.
/// Tracked.
pub fn fixed_band(state: AppState) -> Option<(f64, f64)> {
    if now(state) == PassBand::Fixed {
        return Some((
            state.filter.freq_low().get(),
            state.filter.freq_high().get(),
        ));
    }
    let top = nyquist_for_current(state);
    let last = state.filter.fixed_band().get();
    last.map(|(lo, hi)| (lo, hi.min(top)))
        .filter(|(lo, hi)| hi - lo >= MIN_WIDTH_HZ)
        .or_else(|| hfr_band(state).map(|r| (r.lo, r.hi)))
}

pub fn set_fixed_band(state: AppState, (lo, hi): (f64, f64)) {
    state.filter.freq_low().set(lo);
    state.filter.freq_high().set(hi);
}

/// `band` with another low edge, which stays below the high one.
pub fn with_low((_, hi): (f64, f64), hz: f64) -> (f64, f64) {
    (hz.min(hi - MIN_WIDTH_HZ).max(0.0), hi)
}

/// `band` with another high edge, between the low one and `top`.
pub fn with_high((lo, _): (f64, f64), hz: f64, top: f64) -> (f64, f64) {
    (lo, hz.min(top).max(lo + MIN_WIDTH_HZ))
}

/// Keeps the edges of the fixed band for when it is chosen again. Another
/// choice writes its own edges in the same two signals.
pub fn install(state: AppState) {
    Effect::new(move || {
        if now(state) != PassBand::Fixed {
            return;
        }
        let edges = fixed_band(state);
        if state.filter.fixed_band().get_untracked() != edges {
            state.filter.fixed_band().set(edges);
        }
    });
}

/// The filter's levels or quality are not the start values. Tracked.
pub fn levels_changed(state: AppState) -> bool {
    let f = state.filter;
    let four = f.band_mode().get() == BandMode::FourBand;
    f.quality().get() != FilterQuality::Spectral
        || f.db_below().get() != -60.0
        || f.db_selected().get() != 0.0
        || f.db_above().get() != -60.0
        || four
}

/// Call before the user changes a level or the quality: in Auto the app sets
/// them itself.
pub fn levels_by_hand(state: AppState) {
    if state.filter.bandpass_mode().get_untracked() == BandpassMode::Auto {
        state
            .filter
            .bandpass_range()
            .set(BandpassRange::FollowFocus);
        state.filter.bandpass_mode().set(BandpassMode::On);
    }
}

/// Puts the levels and the quality back to the start values.
pub fn reset_levels(state: AppState) {
    let f = state.filter;
    f.quality().set(FilterQuality::Spectral);
    f.band_mode().set(BandMode::ThreeBand);
    f.db_below().set(-60.0);
    f.db_selected().set(0.0);
    f.db_harmonics().set(-30.0);
    f.db_above().set(-60.0);
    if untrack(|| now(state)) == PassBand::Hfr {
        choose(state, PassBand::Hfr);
    }
}

/// `band` in the menu's list and on the PASS control: its frequencies, or its
/// formants. Tracked.
pub fn detail(state: AppState, band: PassBand) -> String {
    let khz =
        |(lo, hi): (f64, f64)| crate::format_units::khz_band(lo, hi, nyquist_for_current(state));
    match band {
        PassBand::Off => String::new(),
        PassBand::Formants => formant_pass::picks_text(state.filter.formants().get().picks),
        _ if state.no_recording_open() => String::new(),
        PassBand::Hfr => state
            .band_ff_range()
            .or_else(|| hfr_band(state).map(|r| (r.lo, r.hi)))
            .map(khz)
            .unwrap_or_default(),
        PassBand::Fixed => fixed_band(state).map(khz).unwrap_or_default(),
    }
}

/// The HFR band is chosen, but HET does not use it. Tracked.
pub fn unused_in_het(state: AppState) -> bool {
    state.filter.bandpass_mode().get() == BandpassMode::Auto
        && state.playback.mode().get() == PlaybackMode::Heterodyne
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_is_the_hfr_band_whatever_the_range() {
        use BandpassMode::*;
        use BandpassRange::*;
        for range in [FollowFocus, Locked, Formants] {
            assert_eq!(choice(Off, range), PassBand::Off);
            assert_eq!(choice(Auto, range), PassBand::Hfr);
        }
        assert_eq!(choice(On, FollowFocus), PassBand::Hfr);
        assert_eq!(choice(On, Locked), PassBand::Fixed);
        assert_eq!(choice(On, Formants), PassBand::Formants);
    }

    #[test]
    fn a_typed_edge_stays_on_its_side() {
        let band = (20_000.0, 60_000.0);
        assert_eq!(with_low(band, 30_000.0), (30_000.0, 60_000.0));
        assert_eq!(with_low(band, 90_000.0), (59_950.0, 60_000.0));
        assert_eq!(with_low(band, -5.0), (0.0, 60_000.0));
        assert_eq!(with_high(band, 80_000.0, 96_000.0), (20_000.0, 80_000.0));
        assert_eq!(with_high(band, 120_000.0, 96_000.0), (20_000.0, 96_000.0));
        assert_eq!(with_high(band, 5_000.0, 96_000.0), (20_000.0, 20_050.0));
    }
}
