//! Listening to one peak of the power spectrum: sets the HFR band around it,
//! marks the peak in the band, and puts back what was there before.

use crate::dsp::psd::{self, PsdPeak};
use crate::dsp::ultrasonic::HEARING_LIMIT_HZ;
use crate::focus_stack::{AppMode, BeforePeak, FocusLayer, FocusRange};
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState, BandpassMode, PlaybackMode};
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

/// Called when the HFR band has changed, and when a drag of it ends. A mode
/// and a PASS that the app chose because of a peak are chosen again for the
/// band now in force, so that 1:1, chosen for a low peak, is not left on for
/// the calls of the next file. What the user has chosen since stays. They do
/// not change while the band is dragged and the peak is still marked.
pub fn sync_with_band(state: AppState) {
    let Some((lo, hi)) = state.band_ff_range_untracked() else {
        return;
    };
    let band = FocusRange::new(lo, hi).with_mark(state.filter.band_ff_mark().get_untracked());
    if band.mark.is_some() && untrack(|| state.band_ff_in_drag()) {
        return;
    }
    sync_pass(state, band);
    sync_mode(state, band);
}

fn sync_pass(state: AppState, band: FocusRange) {
    let stack = state.viewmode.focus_stack();
    let Some(chosen) = stack.with_untracked(|s| s.choices().app_pass) else {
        return;
    };
    let now = state.filter.bandpass_mode().get_untracked();
    if now != chosen {
        stack.update(|s| s.set_app_pass(None));
        return;
    }
    let pass = match band.mark {
        Some(_) => BandpassMode::Auto,
        None => BandpassMode::Off,
    };
    if pass != now {
        stack.update(|s| s.set_app_pass(Some(pass)));
        state.filter.bandpass_mode().set(pass);
    }
}

fn sync_mode(state: AppState, band: FocusRange) {
    let stack = state.viewmode.focus_stack();
    let now = state.playback.mode().get_untracked();
    let (choices, on, by_app) =
        stack.with_untracked(|s| (s.choices(), s.hfr_enabled(), s.app_mode(now)));
    if !on || choices.app_mode.is_none() {
        return;
    }
    let Some(by_app) = by_app else {
        stack.update(|s| s.set_app_mode(None));
        return;
    };
    if matches!(by_app, AppMode::Start(_)) && band.mark.is_none() {
        return;
    }
    let usual = state.hfr_start_mode(choices.own_mode, PlaybackMode::Normal);
    let mode = mode_after(band, now, usual);
    if by_app != AppMode::ForBand(mode) {
        stack.update(|s| s.set_app_mode(Some(AppMode::ForBand(mode))));
    }
    if mode != now {
        state.playback.mode().set(mode);
    }
}

/// Sets the HFR band to `band`, which is around a peak, and turns HFR on. The
/// playback mode is chosen for the band ([`sync_with_band`]), except when HFR
/// is on in a mode that the user has chosen.
pub fn around_peak(state: AppState, band: FocusRange) {
    if !band.is_active() {
        return;
    }
    let stack = state.viewmode.focus_stack().get_untracked();
    let hfr_on = stack.hfr_enabled();
    let mode = state.playback.mode().get_untracked();
    let pass = state.filter.bandpass_mode().get_untracked();
    let (user_range, overrides) = stack.focus_selections();
    let now = BeforePeak {
        user_range,
        overrides,
        hfr_on,
        mode,
        choices: stack.choices(),
        active_focus: state.interaction.active_focus().get_untracked(),
    };
    let at_peak = stack.effective_range_ignoring_hfr().mark.is_some();
    let before = before_next_peak(stack.before_peak(), now, at_peak);
    state.viewmode.focus_stack().update(|s| {
        s.set_peak_range(band, before);
        s.choose_for_band(mode, pass);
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

/// What to put back after the next peak. `now` is what is in force and
/// `earlier` the same from before the peak chosen last, whose band is the
/// user's band still. `at_peak`: that band is the one in force.
fn before_next_peak(earlier: Option<&BeforePeak>, now: BeforePeak, at_peak: bool) -> BeforePeak {
    let Some(earlier) = earlier else {
        return now;
    };
    let active_focus = match now.active_focus {
        // Choosing the peak gave the focus to its band.
        Some(ActiveFocus::FrequencyFocus) => earlier.active_focus,
        chosen_since => chosen_since,
    };
    if at_peak {
        // From one peak to the next, "before" stays what it was before the
        // first.
        BeforePeak {
            // False when HFR has been turned off since.
            hfr_on: earlier.hfr_on && now.hfr_on,
            active_focus,
            ..earlier.clone()
        }
    } else {
        // A species or an annotation chosen since has its own band over the
        // peak's. One chosen before the peak has the peak's band, which is
        // marked, and gets back its own.
        let own_band = |layer: FocusLayer| {
            let old = earlier.overrides.iter().find(|l| l.source == layer.source);
            match (layer.range.mark, old) {
                (Some(_), Some(old)) => old.clone(),
                _ => layer,
            }
        };
        BeforePeak {
            user_range: earlier.user_range,
            overrides: now.overrides.into_iter().map(own_band).collect(),
            active_focus,
            ..now
        }
    }
}

/// Puts back the band and the mode from before the peak was chosen, and turns
/// HFR off again if it was off. With nothing known from before, only turns HFR
/// off.
pub fn leave_peak(state: AppState) {
    let stack = state.viewmode.focus_stack().get_untracked();
    let mode = state.playback.mode().get_untracked();
    let stays_on = stack.band_without_peak().is_some();
    if stack.hfr_enabled() && !stays_on {
        state.toggle_hfr();
    }
    let (Some(before), Some((user_range, layers))) =
        (stack.before_peak(), stack.selections_without_peak())
    else {
        return;
    };
    // A mode that the user has chosen since stays.
    let back = (stays_on && stack.app_mode(mode).is_some()).then(|| {
        stack.mode_without_peak().unwrap_or_else(|| {
            let own = stack.saved_playback_mode();
            let mode = state.hfr_start_mode(own, PlaybackMode::Normal);
            (mode, own.is_none().then_some(AppMode::Start(mode)))
        })
    });
    state.viewmode.focus_stack().update(|s| {
        s.set_focus_selections(user_range, layers);
        s.set_app_mode(back.and_then(|(_, by_app)| by_app));
    });
    if let Some((back, _)) = back.filter(|(back, _)| *back != mode) {
        state.playback.mode().set(back);
    }
    state.sync_focus_outputs();
    let focus = state.interaction.active_focus();
    if focus.get_untracked() == Some(ActiveFocus::FrequencyFocus) {
        focus.set(before.active_focus);
    }
}

/// The band HFR has again once the peak is left, or None when HFR goes off or
/// nothing is known from before the peak. Tracked.
pub fn band_before(state: AppState) -> Option<FocusRange> {
    state.viewmode.focus_stack().with(|s| s.band_without_peak())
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

/// Which of `peaks` a band with this `mark` is around: the nearest one, if it
/// is within a bin and a half or half a percent, so the same peak is found
/// again after the spectrum is worked out with another FFT size.
pub fn nearest_peak(peaks: &[PsdPeak], mark: f64, freq_resolution: f64) -> Option<usize> {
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
    use crate::focus_stack::{FocusSource, HfrChoices};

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

    /// HFR on in `mode`, with this band.
    fn in_force(user_range: FocusRange, mode: PlaybackMode, focus: ActiveFocus) -> BeforePeak {
        BeforePeak {
            user_range,
            overrides: Vec::new(),
            hfr_on: true,
            mode,
            choices: HfrChoices::default(),
            active_focus: Some(focus),
        }
    }

    #[test]
    fn from_peak_to_peak_the_first_ones_before_is_kept() {
        use crate::state::ActiveFocus::*;
        let own = FocusRange::new(20_000.0, 80_000.0);
        let peak = FocusRange::new(5_500.0, 6_500.0).with_mark(Some(6_000.0));
        let first = before_next_peak(
            None,
            in_force(own, PlaybackMode::PitchShift, Annotations),
            false,
        );
        assert_eq!(first.user_range, own);

        let now = in_force(peak, PlaybackMode::Normal, FrequencyFocus);
        let second = before_next_peak(Some(&first), now.clone(), true);
        assert_eq!((second.user_range, second.hfr_on), (own, true));
        assert_eq!(second.mode, PlaybackMode::PitchShift);
        assert_eq!(second.active_focus, Some(Annotations));

        // A selection made since is the one that Play plays.
        let selected = in_force(peak, PlaybackMode::Normal, TransientSelection);
        let third = before_next_peak(Some(&first), selected, true);
        assert_eq!(third.user_range, own);
        assert_eq!(third.active_focus, Some(TransientSelection));

        let off = BeforePeak {
            hfr_on: false,
            ..now
        };
        assert!(!before_next_peak(Some(&first), off, true).hfr_on);
    }

    #[test]
    fn a_species_chosen_after_a_peak_is_put_back_over_the_users_own_band() {
        let own = FocusRange::new(20_000.0, 80_000.0);
        let peak = FocusRange::new(5_500.0, 6_500.0).with_mark(Some(6_000.0));
        let species = FocusRange::new(40_000.0, 60_000.0);
        let first = BeforePeak {
            hfr_on: false,
            ..in_force(own, PlaybackMode::Normal, ActiveFocus::FrequencyFocus)
        };
        let now = BeforePeak {
            overrides: vec![FocusLayer {
                source: FocusSource::BatBook,
                range: species,
                adopted: false,
            }],
            ..in_force(peak, PlaybackMode::PitchShift, ActiveFocus::FrequencyFocus)
        };
        let before = before_next_peak(Some(&first), now, false);
        assert_eq!(before.user_range, own);
        assert_eq!(before.overrides[0].range, species);
        // The species turned HFR on.
        assert!(before.hfr_on);
        assert_eq!(before.mode, PlaybackMode::PitchShift);
    }

    #[test]
    fn under_a_new_annotation_a_species_gets_its_own_band_back() {
        let layer = |source, range: FocusRange| FocusLayer {
            source,
            range,
            adopted: range.mark.is_some(),
        };
        let species = layer(FocusSource::BatBook, FocusRange::new(40_000.0, 60_000.0));
        let annotation = layer(FocusSource::Annotation, FocusRange::new(30_000.0, 50_000.0));
        let peak = FocusRange::new(5_500.0, 6_500.0).with_mark(Some(6_000.0));
        let focus = ActiveFocus::FrequencyFocus;
        // The peak chosen over the species has overwritten its band.
        let first = BeforePeak {
            overrides: vec![species.clone()],
            ..in_force(FocusRange::inactive(), PlaybackMode::PitchShift, focus)
        };
        let now = |bat_book: &FocusLayer| BeforePeak {
            overrides: vec![bat_book.clone(), annotation.clone()],
            ..in_force(peak, PlaybackMode::PitchShift, focus)
        };
        let bands = |b: BeforePeak| b.overrides.iter().map(|l| l.range).collect::<Vec<_>>();

        let overwritten = layer(FocusSource::BatBook, peak);
        let before = before_next_peak(Some(&first), now(&overwritten), false);
        assert!(!before.overrides[0].adopted);
        assert_eq!(bands(before), [species.range, annotation.range]);

        // Another species, chosen since.
        let other = layer(FocusSource::BatBook, FocusRange::new(20_000.0, 25_000.0));
        let before = before_next_peak(Some(&first), now(&other), false);
        assert_eq!(bands(before), [other.range, annotation.range]);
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
