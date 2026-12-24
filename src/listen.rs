//! Listening to one peak of the power spectrum: sets the HFR band around it,
//! marks the peak in the band, and puts back what was there before.

use crate::dsp::psd::{self, PsdPeak};
use crate::dsp::ultrasonic::HEARING_LIMIT_HZ;
use crate::focus_stack::{BeforePeak, FocusRange};
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState, PlaybackMode};
use leptos::prelude::*;

/// Narrowest band set around a peak, twice what the band's handles allow. The
/// -10 dB range of a steady tone is a few hundred hertz, which is mostly the
/// width of the FFT's bins, and leaves no room for the call to move or for
/// HET, whose low-pass is half the band. A peak below this frequency gets a
/// band as wide as the frequency itself.
const MIN_BAND_HZ: f64 = 1_000.0;

/// The band's edges are at most an octave from the peak: not below half its
/// frequency or above twice. The -10 dB range of a broadband sound can be over
/// 100 kHz wide, and the -6 dB range of a weak peak can hold all the noise
/// around it.
const MAX_REACH: f64 = 2.0;

/// The band to hear `peak` in, with the peak marked. `power_db` is the
/// spectrum the peak is in and `nyquist` the highest frequency of the file.
pub fn band_around(
    power_db: &[f64],
    peak: &PsdPeak,
    freq_resolution: f64,
    nyquist: f64,
) -> FocusRange {
    let (lo, hi) = psd::range_around(power_db, peak, freq_resolution);
    let lo = lo.max(peak.freq_hz / MAX_REACH);
    let hi = hi.min(peak.freq_hz * MAX_REACH);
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

/// The mode for `band` when the app chose the mode in force, `now`, because of
/// a peak. A band that has no marked peak was chosen in another way, or is
/// another file's: it stays at 1:1 only if it can be heard.
fn mode_after(band: FocusRange, now: PlaybackMode, usual: PlaybackMode) -> PlaybackMode {
    if band.mark.is_some() {
        mode_for(band, usual)
    } else if band.hi <= HEARING_LIMIT_HZ {
        now
    } else {
        usual
    }
}

/// Called when the HFR band has changed. A mode that the app chose because of
/// a peak is chosen again for the band now in force, so that 1:1, chosen for a
/// low peak, is not left on for the calls of the next file. When the user has
/// chosen a mode since, that one stays.
pub fn sync_peak_mode(state: AppState) {
    let stack = state.viewmode.focus_stack();
    let Some((lo, hi)) = state.band_ff_range_untracked() else {
        return;
    };
    let (chosen, saved) = stack.with_untracked(|s| {
        (
            s.hfr_enabled() && s.peak_mode().is_some(),
            s.saved_playback_mode(),
        )
    });
    if !chosen {
        return;
    }
    if !state.in_peak_mode() {
        stack.update(|s| s.set_peak_mode(None));
        return;
    }
    let band = FocusRange::new(lo, hi).with_mark(state.filter.band_ff_mark().get_untracked());
    let now = state.playback.mode().get_untracked();
    let mode = mode_after(band, now, state.hfr_start_mode(saved, PlaybackMode::Normal));
    if mode != now {
        stack.update(|s| s.set_peak_mode(Some(mode)));
        state.playback.mode().set(mode);
    }
}

/// Sets the HFR band to `band`, which is around a peak, and turns HFR on. The
/// playback mode is chosen only when HFR was off, or is on because of an
/// earlier peak and still in the mode chosen for that one
/// ([`sync_peak_mode`]).
pub fn around_peak(state: AppState, band: FocusRange) {
    if !band.is_active() {
        return;
    }
    let stack = state.viewmode.focus_stack().get_untracked();
    let hfr_on = stack.hfr_enabled();
    // From one peak to the next, "before" stays what it was before the first.
    let earlier = stack
        .before_peak()
        .filter(|_| stack.effective_range_ignoring_hfr().mark.is_some())
        .cloned();
    let before = match earlier {
        Some(b) => BeforePeak {
            // False when HFR has been turned off since.
            hfr_on: b.hfr_on && hfr_on,
            ..b
        },
        None => {
            let (user_range, overrides) = stack.focus_selections();
            BeforePeak {
                user_range,
                overrides,
                hfr_on,
                active_focus: state.interaction.active_focus().get_untracked(),
            }
        }
    };
    state.viewmode.focus_stack().update(|s| {
        s.set_peak_range(band, before);
        if !hfr_on {
            s.set_peak_mode(Some(PlaybackMode::Normal));
        }
    });
    if hfr_on {
        state.sync_focus_outputs();
    } else {
        state.toggle_hfr();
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
    let before = stack.before_peak().cloned();
    if stack.hfr_enabled() && !before.as_ref().is_some_and(|b| b.hfr_on) {
        state.toggle_hfr();
    }
    let Some(before) = before else { return };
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
    fn the_band_reaches_an_octave_from_the_peak_at_most() {
        // 10 dB down 9 kHz below the peak and 60 kHz above it.
        let p: Vec<f64> = (0..=512)
            .map(|bin| {
                let away = bin as f64 * RES - 23_625.0;
                let half = if away < 0.0 { 9_000.0 } else { 60_000.0 };
                -20.0 - 10.0 * away.abs() / half
            })
            .collect();
        let peak = psd::peak_at(&p, 126, RES).unwrap();
        assert!(
            peak.bw_10db.is_some_and(|(_, hi)| hi > 80_000.0),
            "{peak:?}"
        );
        let r = band_around(&p, &peak, RES, NYQUIST);
        assert!((r.lo - 14_625.0).abs() < 1.0, "{r:?}");
        assert_eq!((r.hi, r.mark), (47_250.0, Some(23_625.0)));
        // 5 dB over the noise around it, which has no 10 dB step.
        let p: Vec<f64> = (0..=512)
            .map(|bin| match bin {
                120 => -70.0,
                0..=40 | 480.. => -77.0,
                _ => -75.0,
            })
            .collect();
        let peak = psd::peak_at(&p, 120, RES).unwrap();
        assert!(peak.bw_10db.is_none(), "{peak:?}");
        assert!(
            peak.bw_6db
                .is_some_and(|(lo, hi)| lo < 8_000.0 && hi > 80_000.0),
            "{peak:?}"
        );
        let r = band_around(&p, &peak, RES, NYQUIST);
        assert_eq!((r.lo, r.hi), (11_250.0, 45_000.0));
    }

    #[test]
    fn the_mode_of_a_peak_follows_the_band() {
        use PlaybackMode::*;
        let low = FocusRange::new(7_000.0, 8_000.0);
        let low_peak = low.with_mark(Some(7_500.0));
        let high_peak = FocusRange::new(44_500.0, 45_500.0).with_mark(Some(45_000.0));
        let next_file = FocusRange::new(16_000.0, 156_250.0);
        assert_eq!(mode_after(next_file, Normal, PitchShift), PitchShift);
        assert_eq!(mode_after(next_file, Normal, Heterodyne), Heterodyne);
        // Back to the file with the low peak.
        assert_eq!(mode_after(low_peak, PitchShift, PitchShift), Normal);
        assert_eq!(mode_after(high_peak, Normal, PitchShift), PitchShift);
        // An edge was dragged past the peak, or another low band was chosen.
        assert_eq!(mode_after(low, Normal, PitchShift), Normal);
        assert_eq!(mode_after(low, PitchShift, PitchShift), PitchShift);
        // 1:1 is the user's own.
        assert_eq!(mode_after(next_file, Normal, Normal), Normal);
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
