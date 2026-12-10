//! Where a frequency of the recording is heard in TE, PS and ZC, which move
//! every frequency by the same rule. HET's bands each have a rule of their
//! own (`dsp::heterodyne`).

use crate::after_mode::AfterMode;
use crate::audio::streaming_playback::{effective_ps_offset, te_applied_factor, te_speed_ratio};
use crate::factor;
use crate::state::store_fields::*;
use crate::state::{AppState, PlaybackMode};
use leptos::prelude::*;

/// heard = recording × `scale` + `offset_hz`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeardMap {
    pub scale: f64,
    pub offset_hz: f64,
}

impl HeardMap {
    pub(crate) fn heard(self, hz: f64) -> f64 {
        (hz * self.scale + self.offset_hz).max(0.0)
    }

    /// True when every frequency is heard where it is in the recording.
    pub(crate) fn is_none(self) -> bool {
        self.scale == 1.0 && self.offset_hz == 0.0
    }

    /// The same with every heard frequency multiplied by `scale` at the end.
    pub(crate) fn then(self, scale: f64) -> Self {
        Self {
            scale: self.scale * scale,
            offset_hz: self.offset_hz * scale,
        }
    }
}

/// Heard frequency / recording frequency of a time expansion by `te`, for a
/// file at `sample_rate` when one is open.
fn te_scale(te: f64, sample_rate: Option<u32>) -> f64 {
    te_speed_ratio(sample_rate.map_or(te, |rate| te_applied_factor(rate, te)))
}

/// What the pitch shift and time expansion added to a mode multiply every
/// frequency by.
fn after_scale(after: AfterMode, sample_rate: Option<u32>) -> f64 {
    after.pitch.scale() * te_scale(after.te, sample_rate)
}

/// The open file's sample rate. Tracks the files.
fn sample_rate(state: AppState) -> Option<u32> {
    let idx = state.library.current_index().get()?;
    state
        .library
        .files()
        .with(|files| files.get(idx).map(|f| f.audio.sample_rate))
}

/// What every frequency `mode` plays is multiplied by at the end: the pitch
/// shift and time expansion added to it. Tracks the settings.
pub(crate) fn scale_after(state: AppState, mode: PlaybackMode) -> f64 {
    after_scale(state.transform.after().get().of(mode), sample_rate(state))
}

/// The rule of `mode` by itself, from its own settings. Tracks them.
pub(crate) fn mode_map(state: AppState, mode: PlaybackMode) -> HeardMap {
    let plain = |scale| HeardMap {
        scale,
        offset_hz: 0.0,
    };
    match mode {
        PlaybackMode::TimeExpansion => {
            plain(te_scale(state.transform.te_factor().get(), sample_rate(state)))
        }
        PlaybackMode::ZeroCrossing => plain(1.0 / state.transform.zc_factor().get().max(1.0)),
        PlaybackMode::PitchShift => {
            let factor = state.transform.ps_factor().get();
            HeardMap {
                scale: factor.scale(),
                offset_hz: effective_ps_offset(
                    state.transform.ps_offset_hz().get(),
                    state.filter.band_ff_freq_lo().get(),
                    factor,
                ),
            }
        }
        PlaybackMode::Normal | PlaybackMode::Heterodyne => plain(1.0),
    }
}

/// How fast `mode` plays: 0.1 is ten times slower than the recording. Tracks
/// the settings.
pub(crate) fn speed(state: AppState, mode: PlaybackMode) -> f64 {
    let rate = sample_rate(state);
    let added = te_scale(state.transform.after().get().of(mode).te, rate);
    match mode {
        PlaybackMode::TimeExpansion => added * te_scale(state.transform.te_factor().get(), rate),
        _ => added,
    }
}

/// "10× slower", "2× faster", or None at the recording's own speed.
pub(crate) fn speed_text(speed: f64) -> Option<String> {
    times_text(speed, "slower", "faster")
}

/// ("10×", `less`) for a ratio of 0.1, ("2×", `more`) for 2, or None for 1.
pub(crate) fn times(ratio: f64, less: &'static str, more: &'static str) -> Option<(String, &'static str)> {
    if (ratio - 1.0).abs() < 0.005 || ratio <= 0.0 {
        None
    } else if ratio < 1.0 {
        Some((format!("{}\u{00D7}", factor::number(1.0 / ratio)), less))
    } else {
        Some((format!("{}\u{00D7}", factor::number(ratio)), more))
    }
}

/// "10× lower", "2× higher" and so on, or None for a ratio of 1.
pub(crate) fn times_text(ratio: f64, less: &'static str, more: &'static str) -> Option<String> {
    times(ratio, less, more).map(|(n, word)| format!("{n} {word}"))
}

/// Whether what is heard is live audio: true while listening live. A
/// recording cannot play then (Play is off and Space stops listening), so
/// otherwise what is heard is a recording, playing now or the next time Play
/// is pressed. Every display of heard frequencies, HET's carriers and the
/// mode settings asks this. Tracks the listening state only.
pub(crate) fn hearing_live(state: AppState) -> bool {
    state.mic.listening().get()
}

/// `hearing_live` without tracking.
pub(crate) fn hearing_live_untracked(state: AppState) -> bool {
    state.mic.listening().get_untracked()
}

/// The selection's frequency band, which HET retunes to when a recording
/// plays (`HetTuning::new`). None while hearing live audio, which HET mixes
/// at its own carriers whatever is selected. Tracks the selection.
pub(crate) fn played_het_band(state: AppState, nyquist: f64) -> Option<(f64, f64)> {
    // What `effective_selection` reads, so the band follows an annotation
    // that is undone, deleted or resized while it is selected.
    state.interaction.selection().track();
    state.timeline.active().track();
    if state.interaction.active_focus().get() == Some(crate::state::ActiveFocus::Annotations) {
        state.annotations.selected_ids().track();
        state.annotations.store().track();
        state.library.current_index().track();
    }
    if hearing_live(state) {
        return None;
    }
    crate::audio::playback::effective_selection(&state).and_then(|sel| {
        crate::audio::streaming_playback::selection_freq_band(
            sel.freq_low.unwrap_or(0.0),
            sel.freq_high.unwrap_or(nyquist),
            true,
            nyquist,
        )
    })
}

/// What is heard: a mode, and where it puts each frequency of the recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Heard {
    pub mode: PlaybackMode,
    /// heard = recording × scale + offset. For HET: what is done to the
    /// difference from the carrier (the added pitch shift and time expansion).
    pub map: HeardMap,
    /// HET's one carrier while a play button's own setting plays (no comb, no
    /// retune to the selection's band). None: the app's carriers or comb. The
    /// low-pass is the app's either way.
    pub het_carrier_hz: Option<f64>,
}

/// How a play button's own `setting` plays a file at `sample_rate`, by the
/// same code as playback (`playback::apply_play_setting`). None for
/// `Unknown`, which plays with the app's settings.
pub(crate) fn setting_heard(
    setting: crate::annotations::PlaySetting,
    sample_rate: Option<u32>,
) -> Option<Heard> {
    use crate::audio::streaming_playback::PlaybackParams;
    use crate::dsp::pitch_shift::PitchFactor;
    let mode = setting.mode()?;
    // Neutral values, which the setting replaces for its mode.
    let mut params =
        PlaybackParams::preview(PlaybackMode::Normal, 1.0, PitchFactor::NONE, None, 0.0);
    crate::audio::playback::apply_play_setting(&mut params, setting, sample_rate.unwrap_or(0));
    Some(Heard {
        mode,
        map: params.heard_map(sample_rate),
        het_carrier_hz: (mode == PlaybackMode::Heterodyne).then_some(params.het_freq),
    })
}

/// The own setting of the play button whose sound is playing, if it has one
/// with a mode. Tracks listening, whether something plays, and the item.
/// `item` stays set after playback ends by itself, so playing is checked
/// first.
pub(crate) fn playing_setting(state: AppState) -> Option<crate::annotations::PlaySetting> {
    if hearing_live(state) || !state.playback.is_playing().get() {
        return None;
    }
    state
        .playback
        .item()
        .with(|item| item.as_ref().and_then(|item| item.setting))
        .filter(|setting| setting.mode().is_some())
}

/// The open file's rate. Tracks which file is open, not the list of files: a
/// rate changes only by a time expansion correction, which stops that file's
/// playback.
fn open_file_rate(state: AppState) -> Option<u32> {
    let idx = state.library.current_index().get()?;
    state
        .library
        .files()
        .with_untracked(|files| files.get(idx).map(|f| f.audio.sample_rate))
}

fn playing_heard(state: AppState) -> Option<Heard> {
    setting_heard(playing_setting(state)?, open_file_rate(state))
}

/// What is heard now, or when Play is pressed: live audio while listening, a
/// play button's own setting while its sound plays, else the app's mode. For
/// the readouts; the editors of the app's settings (the mode settings popup
/// and its diagrams) keep `played_*`, which leave the play button out.
pub(crate) fn heard_now(state: AppState) -> Heard {
    playing_heard(state).unwrap_or_else(|| {
        let mode = state.playback.mode().get();
        Heard {
            mode,
            map: played_map(state, mode),
            het_carrier_hz: None,
        }
    })
}

/// How `mode` is heard now: the playing play button's setting when it is in
/// `mode`, else the app's settings for `mode`. The Dots view's ZC readout.
pub(crate) fn heard_of(state: AppState, mode: PlaybackMode) -> HeardMap {
    match playing_heard(state) {
        Some(heard) if heard.mode == mode => heard.map,
        _ => played_map(state, mode),
    }
}

/// `mode_map` for what is playing now: live audio is played without TE's
/// time expansion (`warn_if_te_for_live`). Tracks the settings.
pub(crate) fn played_mode_map(state: AppState, mode: PlaybackMode) -> HeardMap {
    if mode == PlaybackMode::TimeExpansion && hearing_live(state) {
        HeardMap {
            scale: 1.0,
            offset_hz: 0.0,
        }
    } else {
        mode_map(state, mode)
    }
}

/// `scale_after` for what is playing now: live audio gets the added pitch
/// shift but not the added time expansion (`process_live_mode`,
/// `finish_live_output`). Tracks the settings.
pub(crate) fn played_scale_after(state: AppState, mode: PlaybackMode) -> f64 {
    if hearing_live(state) {
        state.transform.after().get().of(mode).pitch.scale()
    } else {
        scale_after(state, mode)
    }
}

/// Where `mode` is heard now, with the pitch shift and time expansion added
/// to it: live audio while listening, else a recording. Tracks the settings.
pub(crate) fn played_map(state: AppState, mode: PlaybackMode) -> HeardMap {
    played_mode_map(state, mode).then(played_scale_after(state, mode))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::PlaySetting;
    use crate::dsp::pitch_shift::PitchFactor;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn a_play_setting_is_heard_by_its_mode_and_value_alone() {
        let rate = Some(384_000);
        let het = setting_heard(PlaySetting::Heterodyne { freq_hz: 45_000.0 }, rate).unwrap();
        assert_eq!(het.mode, PlaybackMode::Heterodyne);
        assert_eq!(het.het_carrier_hz, Some(45_000.0));
        assert!(het.map.is_none());

        let te = setting_heard(PlaySetting::TimeExpansion { factor: 10.0 }, rate).unwrap();
        assert!(close(te.map.heard(50_000.0), 5_000.0));
        let te_fast = setting_heard(PlaySetting::TimeExpansion { factor: -2.0 }, rate).unwrap();
        assert!(close(te_fast.map.scale, 2.0));

        let ps = setting_heard(PlaySetting::PitchShift { factor: 10.0 }, rate).unwrap();
        assert!(close(ps.map.scale, 0.1) && ps.map.offset_hz == 0.0);
        let ps_up = setting_heard(PlaySetting::PitchShift { factor: -4.0 }, rate).unwrap();
        assert!(close(ps_up.map.scale, 4.0));

        // ZC divides by a whole number, as playback does.
        let zc = setting_heard(PlaySetting::ZeroCrossing { factor: 8.0 }, rate).unwrap();
        assert!(close(zc.map.scale, 0.125));
        let zc_odd = setting_heard(PlaySetting::ZeroCrossing { factor: 2.5 }, rate).unwrap();
        assert!(close(zc_odd.map.scale, 0.5));

        let direct = setting_heard(PlaySetting::Direct, rate).unwrap();
        assert_eq!(direct.mode, PlaybackMode::Normal);
        assert!(direct.map.is_none());
        assert_eq!(setting_heard(PlaySetting::Unknown, rate), None);
    }

    #[test]
    fn a_play_setting_replaces_what_the_app_adds() {
        use crate::audio::streaming_playback::PlaybackParams;
        let rate = 384_000;
        // The app's settings with a pitch shift, a time expansion and an
        // offset added, and a 3-carrier comb.
        let app = || {
            let mut p = PlaybackParams::preview(
                PlaybackMode::PitchShift,
                1.0,
                PitchFactor::down(3.0),
                None,
                0.0,
            );
            p.after = AfterMode {
                pitch: PitchFactor::down(2.0),
                te: 4.0,
            };
            p.ps_offset_hz = 1_000.0;
            p.het_comb_count = 3;
            p
        };
        for setting in [
            PlaySetting::Heterodyne { freq_hz: 45_000.0 },
            PlaySetting::TimeExpansion { factor: 10.0 },
            PlaySetting::PitchShift { factor: -4.0 },
            PlaySetting::ZeroCrossing { factor: 8.0 },
            PlaySetting::Direct,
        ] {
            let mut p = app();
            crate::audio::playback::apply_play_setting(&mut p, setting, rate);
            let heard = setting_heard(setting, Some(rate)).unwrap();
            assert_eq!(p.mode, heard.mode, "{setting:?}");
            assert_eq!(p.heard_map(Some(rate)), heard.map, "{setting:?}");
            if let PlaySetting::Heterodyne { .. } = setting {
                assert_eq!(p.het_comb_count, 1);
                assert_eq!((p.sel_freq_low, p.sel_freq_high), (0.0, rate as f64 / 2.0));
            }
        }
        // Unknown leaves the app's settings, added parts included.
        let mut p = app();
        crate::audio::playback::apply_play_setting(&mut p, PlaySetting::Unknown, rate);
        assert_eq!(p.mode, PlaybackMode::PitchShift);
        assert_eq!(p.ps_offset_hz, 1_000.0);
    }

    #[test]
    fn speeds_are_slower_or_faster_than_the_recording() {
        assert_eq!(speed_text(0.1).unwrap(), "10\u{00D7} slower");
        assert_eq!(speed_text(0.4).unwrap(), "2.5\u{00D7} slower");
        assert_eq!(speed_text(2.0).unwrap(), "2\u{00D7} faster");
        assert_eq!(speed_text(1.0), None);
        assert_eq!(times_text(1.0 / 16.0, "lower", "higher").unwrap(), "16\u{00D7} lower");
        assert_eq!(times(2.0, "lower", "higher").unwrap(), ("2\u{00D7}".to_string(), "higher"));
    }

    #[test]
    fn what_is_added_to_a_mode_scales_its_offset_too() {
        // PS divides by 10 and adds 1 kHz, then everything is halved.
        let ps = HeardMap {
            scale: 0.1,
            offset_hz: 1_000.0,
        };
        assert_eq!(ps.heard(50_000.0), 6_000.0);
        assert_eq!(ps.then(0.5).heard(50_000.0), 3_000.0);
        let after = AfterMode {
            pitch: PitchFactor::down(2.0),
            te: 4.0,
        };
        assert!((after_scale(after, Some(384_000)) - 0.125).abs() < 1e-9);
        assert_eq!(after_scale(AfterMode::NONE, Some(384_000)), 1.0);
    }
}
