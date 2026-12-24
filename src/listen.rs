//! Listening to one peak of the power spectrum: sets the HFR band around it,
//! marks the peak in the band, and puts back what was there before.

use crate::dsp::psd::{self, PsdPeak};
use crate::dsp::ultrasonic::HEARING_LIMIT_HZ;
use crate::focus_stack::{BeforePeak, FocusRange};
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState, BandpassMode, PlaybackMode};
use leptos::prelude::*;

/// Narrowest band set around a peak, twice what the band's handles allow. The
/// -10 dB range of a steady tone is a few hundred hertz, which is mostly the
/// width of the FFT's bins, and leaves no room for the call to move or for
/// HET, whose low-pass is half the band. A peak below this frequency gets a
/// band as wide as the frequency itself.
const MIN_BAND_HZ: f64 = 1_000.0;

/// The band to hear `peak` in, with the peak marked. `power_db` is the
/// spectrum the peak is in and `nyquist` the highest frequency of the file.
pub fn band_around(
    power_db: &[f64],
    peak: &PsdPeak,
    freq_resolution: f64,
    nyquist: f64,
) -> FocusRange {
    let (lo, hi) = psd::range_around(power_db, peak, freq_resolution);
    let width = (hi - lo).max(MIN_BAND_HZ.min(peak.freq_hz)).min(nyquist);
    // Wider by the same amount on both sides, then moved inside the file.
    let lo = ((lo + hi - width) / 2.0).min(nyquist - width).max(0.0);
    FocusRange::new(lo, lo + width).with_mark(Some(peak.freq_hz))
}

/// The mode to hear a band in when choosing it turned HFR on. `usual` is the
/// one the HFR switch would start in.
fn mode_for(band: FocusRange, usual: PlaybackMode) -> PlaybackMode {
    if band.hi <= HEARING_LIMIT_HZ {
        PlaybackMode::Normal
    } else if band.lo >= HEARING_LIMIT_HZ && usual == PlaybackMode::Normal {
        // Nothing of it could be heard at 1:1.
        PlaybackMode::PitchShift
    } else {
        usual
    }
}

/// Sets the HFR band to `band`, which is around a peak, and turns HFR on. The
/// playback mode is chosen only when HFR was off, or is on because of an
/// earlier peak and still in the mode chosen for that one.
pub fn around_peak(state: AppState, band: FocusRange) {
    if !band.is_active() {
        return;
    }
    let stack = state.viewmode.focus_stack().get_untracked();
    let hfr_on = stack.hfr_enabled();
    let mode = state.playback.mode().get_untracked();
    // From one peak to the next, "before" stays what it was before the first.
    let earlier = stack
        .before_peak()
        .filter(|_| stack.effective_range_ignoring_hfr().mark.is_some())
        .cloned();
    let mut before = match earlier {
        Some(b) if hfr_on => b,
        // HFR has been turned off since, which kept the mode of the peak.
        Some(b) => BeforePeak {
            hfr_on: false,
            saved_playback_mode: if stack.saved_playback_mode() == b.chosen_mode {
                b.saved_playback_mode
            } else {
                stack.saved_playback_mode()
            },
            ..b
        },
        None => {
            let (user_range, overrides) = stack.focus_selections();
            BeforePeak {
                user_range,
                overrides,
                hfr_on,
                saved_playback_mode: stack.saved_playback_mode(),
                saved_bandpass_mode: stack.saved_bandpass_mode(),
                active_focus: state.interaction.active_focus().get_untracked(),
                chosen_mode: None,
            }
        }
    };
    let choose_mode = !hfr_on || before.chosen_mode == Some(mode);
    let now = if hfr_on { PlaybackMode::Normal } else { mode };
    let new_mode = mode_for(band, state.hfr_start_mode(before.saved_playback_mode, now));
    if choose_mode {
        before.chosen_mode = Some(new_mode);
    }

    state
        .viewmode
        .focus_stack()
        .update(|s| s.set_peak_range(band, before));
    if hfr_on {
        state.sync_focus_outputs();
    } else {
        state.toggle_hfr();
        // At 1:1 the band is heard only through PASS.
        if state.filter.bandpass_mode().get_untracked() == BandpassMode::Off {
            state.filter.bandpass_mode().set(BandpassMode::Auto);
        }
    }
    if choose_mode && state.playback.mode().get_untracked() != new_mode {
        state.playback.mode().set(new_mode);
    }
    state
        .interaction
        .active_focus()
        .set(Some(ActiveFocus::FrequencyFocus));
}

/// Puts back the band from before the peak was chosen, and turns HFR off again
/// if it was off. With nothing known from before, only turns HFR off.
pub fn leave_peak(state: AppState) {
    let stack = state.viewmode.focus_stack().get_untracked();
    let hfr_on = stack.hfr_enabled();
    let Some(before) = stack.before_peak().cloned() else {
        if hfr_on {
            state.toggle_hfr();
        }
        return;
    };
    let mode = state.playback.mode().get_untracked();
    let pass = state.filter.bandpass_mode().get_untracked();
    if hfr_on && !before.hfr_on {
        state.toggle_hfr();
    }
    state.viewmode.focus_stack().update(|s| {
        // An annotation's or species' band that is still on top gets back the
        // range it had.
        let (_, layers) = s.focus_selections();
        let layers = layers
            .into_iter()
            .map(|now| {
                let old = before.overrides.iter().find(|l| l.source == now.source);
                old.cloned().unwrap_or(now)
            })
            .collect();
        s.set_focus_selections(before.user_range, layers);
        // `toggle_hfr` kept the mode and PASS for next time. Those chosen for
        // the peak are not the user's own.
        if hfr_on && !before.hfr_on {
            if before.chosen_mode == Some(mode) {
                s.set_saved_playback_mode(before.saved_playback_mode);
            }
            if pass == BandpassMode::Auto {
                s.set_saved_bandpass_mode(before.saved_bandpass_mode);
            }
        }
    });
    state.sync_focus_outputs();
    let focus = state.interaction.active_focus();
    if focus.get_untracked() == Some(ActiveFocus::FrequencyFocus) {
        focus.set(before.active_focus);
    }
}

/// The band HFR had before a peak was chosen, or None when it was off or
/// nothing is known. Tracked.
pub fn band_before(state: AppState) -> Option<FocusRange> {
    state
        .viewmode
        .focus_stack()
        .with(|s| s.before_peak().and_then(BeforePeak::band))
}

/// The kind of selection that has the focus. Setting the HFR band around a
/// peak gives the focus to that band, but the power spectrum still is of the
/// selection, and Play still plays it: then it is the kind that had the focus
/// before. Tracked.
pub fn selection_focus(state: AppState) -> Option<ActiveFocus> {
    let focus = state.interaction.active_focus().get();
    if focus != Some(ActiveFocus::FrequencyFocus) || state.filter.band_ff_mark().get().is_none() {
        return focus;
    }
    state
        .viewmode
        .focus_stack()
        .with(|s| s.before_peak().and_then(|b| b.active_focus))
}

/// Which of `peaks` the band in force is around: the one nearest its mark, if
/// it is within a bin and a half or half a percent, so the same peak is found
/// again after the spectrum is worked out with another FFT size. Tracked.
pub fn chosen_peak(state: AppState, peaks: &[PsdPeak], freq_resolution: f64) -> Option<usize> {
    nearest_peak(peaks, state.filter.band_ff_mark().get()?, freq_resolution)
}

fn nearest_peak(peaks: &[PsdPeak], mark: f64, freq_resolution: f64) -> Option<usize> {
    let away = |p: &PsdPeak| (p.freq_hz - mark).abs();
    let (i, peak) = peaks
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)))?;
    (away(peak) <= (1.5 * freq_resolution).max(0.005 * mark)).then_some(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RES: f64 = 187.5;
    const NYQUIST: f64 = 96_000.0;

    /// A spectrum at -90 dB with triangles on it: (Hz of the top, level, Hz to
    /// 10 dB down on either side).
    fn spectrum(tops: &[(f64, f64, f64)]) -> Vec<f64> {
        (0..=512)
            .map(|bin| {
                let hz = bin as f64 * RES;
                tops.iter()
                    .map(|&(top, level, half)| level - (hz - top).abs() / half * 10.0)
                    .fold(-90.0, f64::max)
            })
            .collect()
    }

    fn around(tops: &[(f64, f64, f64)], hz: f64) -> FocusRange {
        let p = spectrum(tops);
        let peak = psd::peak_at(&p, (hz / RES).round() as usize, RES).unwrap();
        band_around(&p, &peak, RES, NYQUIST)
    }

    #[test]
    fn the_band_is_the_peaks_10_db_range_with_the_peak_marked() {
        let r = around(&[(45_000.0, -20.0, 1_500.0)], 45_000.0);
        assert!(
            (r.lo - 43_500.0).abs() < 1.0 && (r.hi - 46_500.0).abs() < 1.0,
            "{r:?}"
        );
        assert_eq!(r.mark, Some(45_000.0));
    }

    #[test]
    fn a_narrow_peak_gets_1_khz() {
        let r = around(&[(45_000.0, -20.0, 200.0)], 45_000.0);
        assert!(
            (r.lo - 44_500.0).abs() < 1.0 && (r.hi - 45_500.0).abs() < 1.0,
            "{r:?}"
        );
        // Low voices: 1 kHz around 375 Hz would be mostly other sounds.
        let r = around(&[(375.0, -20.0, 100.0)], 375.0);
        assert!((r.hi - r.lo - 375.0).abs() < 1.0, "{r:?}");
        assert!(r.lo > 0.0);
    }

    #[test]
    fn the_band_stays_inside_the_file_and_keeps_its_width() {
        let r = around(&[(95_812.5, -20.0, 200.0)], 95_812.5);
        assert_eq!((r.lo, r.hi), (95_000.0, 96_000.0));
        assert_eq!(r.mark, Some(95_812.5));
        for hz in [RES, 2.0 * RES, 1_125.0, 95_812.5, 96_000.0] {
            let r = around(&[(hz, -20.0, 30_000.0)], hz);
            assert!(
                r.is_active() && r.lo >= 0.0 && r.hi <= NYQUIST,
                "{hz}: {r:?}"
            );
            assert_eq!(r.mark, Some(hz));
        }
    }

    #[test]
    fn the_mode_depends_on_what_can_be_heard() {
        use PlaybackMode::*;
        let audible = FocusRange::new(4_500.0, 5_500.0);
        let ultrasonic = FocusRange::new(44_500.0, 45_500.0);
        let both = FocusRange::new(18_000.0, 22_000.0);
        assert_eq!(mode_for(audible, PitchShift), Normal);
        assert_eq!(mode_for(ultrasonic, Heterodyne), Heterodyne);
        assert_eq!(mode_for(ultrasonic, Normal), PitchShift);
        assert_eq!(mode_for(both, PitchShift), PitchShift);
        assert_eq!(mode_for(both, Normal), Normal);
    }

    #[test]
    fn the_chosen_peak_is_the_one_at_the_mark() {
        let p = spectrum(&[(5_062.5, -20.0, 300.0), (45_000.0, -25.0, 300.0)]);
        let peaks: Vec<PsdPeak> = [27, 240]
            .iter()
            .filter_map(|&bin| psd::peak_at(&p, bin, RES))
            .collect();
        assert_eq!(nearest_peak(&peaks, 45_000.0, RES), Some(1));
        assert_eq!(nearest_peak(&peaks, 45_200.0, RES), Some(1));
        assert_eq!(nearest_peak(&peaks, 47_000.0, RES), None);
        assert_eq!(nearest_peak(&[], 45_000.0, RES), None);
    }
}
