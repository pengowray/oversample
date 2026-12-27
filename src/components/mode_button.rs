// Mode radio group — 5 joined buttons selecting playback algorithm.
//
//   [1:1] [HET] [TE] [PS] [ZC]
//
// • First click on a non-selected button: select that mode (and turn HFR
//   on if it was off — except for 1:1, which is the "no-op" mode).
// • Second click on the already-selected button: open that mode's
//   settings popup. The settings panel only contains controls relevant
//   to the chosen mode (no more giant mode picker inside).
// • The selected button shows a small corner indicator (◢) when it has
//   a settings popup available (HET/TE/PS/ZC). 1:1 has no settings.
// The cross-cutting Effects (focus-stack default range, smart-auto
// factor, ZC display save/restore, bandpass driving filter settings) all
// live in this component because they're playback-mode-coupled. They
// were previously inside `ModeButton`.

use crate::after_mode::AfterMode;
use crate::components::factor_row::PITCH_STOPS;
use crate::components::layer_panel::toggle_panel;
use crate::components::mode_settings::ModeSettingsBody;
use crate::components::popup::{Align, PopupPanel, Side};
use crate::dsp::heterodyne::CombBands;
use crate::dsp::pitch_shift::PitchFactor;
use crate::focus_stack::FocusRange;
use crate::off;
use crate::state::store_fields::*;
use crate::state::{
    AppState, BandpassMode, BandpassRange, FilterQuality, LayerPanel, PlaybackMode,
};
use leptos::prelude::*;

/// The largest factor Auto gives PS, and the end of its slider.
pub(crate) const PS_AUTO_MAX: f64 = 32.0;

/// The LP cutoffs that can be set by hand.
pub(crate) const LP_CUTOFF_RANGE_HZ: (f64, f64) = (1_000.0, 30_000.0);

/// A setting with an "Auto" button: its value follows the HFR band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AutoSetting {
    HetCutoff,
    HetCarrier,
    TeFactor,
    PsFactor,
}

/// The HFR band with its marked peak, when one is set.
fn hfr_band(state: AppState) -> Option<FocusRange> {
    let (lo, hi) = state.band_ff_range_untracked()?;
    Some(FocusRange::new(lo, hi).with_mark(state.filter.band_ff_mark().get_untracked()))
}

/// The highest LP cutoff Auto sets. One carrier then hears a band twice as
/// wide, 30 kHz, and Auto uses the comb for anything wider.
const AUTO_CUTOFF_MAX_HZ: f64 = 15_000.0;

/// How far below a marked peak Auto tunes HET, so that a steady tone at the
/// peak is heard at 1 kHz. A carrier on the peak would put it at 0 Hz, which
/// is silence.
const HET_PEAK_BEAT_HZ: f64 = 1_000.0;

/// The peak in `band` that HET is tuned beside. None below 2 kHz: HET lowers
/// frequencies, and there is no room for a carrier below such a peak.
fn het_peak(band: FocusRange) -> Option<f64> {
    band.mark.filter(|mark| *mark >= 2.0 * HET_PEAK_BEAT_HZ)
}

/// The LP cutoff Auto sets: half the band, or with a marked peak, enough to
/// hear the whole band from the carrier beside the peak.
fn auto_het_cutoff(band: FocusRange) -> f64 {
    let cutoff = match het_peak(band) {
        Some(mark) => {
            let carrier = mark - HET_PEAK_BEAT_HZ;
            // The low-pass is 3 dB down at the cutoff.
            (band.hi - carrier)
                .max(carrier - band.lo)
                .max(1.5 * HET_PEAK_BEAT_HZ)
        }
        None => (band.hi - band.lo) / 2.0,
    };
    cutoff.min(AUTO_CUTOFF_MAX_HZ)
}

/// The carrier Auto sets for the LP cutoff in force, which can be one set by
/// hand.
fn auto_het_carrier(band: FocusRange, cutoff: f64) -> f64 {
    match het_peak(band) {
        Some(mark) => mark - HET_PEAK_BEAT_HZ.min(cutoff / 1.5),
        // Anchor the comb at the BOTTOM of the focus band: the lowest
        // carrier's lower LP edge lands on band_lo, and any comb teeth tile
        // upward from there. For a single full-band carrier this equals the
        // band centre.
        None => band.lo + cutoff,
    }
}

/// The bands of the HET comb for the HFR band and the open recording. None
/// when HET uses carriers picked by hand, or the comb can't play the HFR band
/// and one carrier is used (see `HetTuning::new`). Tracks the settings and the
/// open recording.
pub(crate) fn ssb_bands(state: AppState) -> Option<CombBands> {
    let (lo, hi) = crate::audio::streaming_playback::ssb_comb_band(
        state.transform.het_ssb_comb().get(),
        state.filter.band_ff_freq_lo().get(),
        state.filter.band_ff_freq_hi().get(),
    )?;
    state.library.current_index().track();
    state.mic.sample_rate().track();
    let nyquist = crate::components::hfr_switch::nyquist_for_current(state);
    CombBands::covering(
        lo,
        hi,
        (nyquist * 2.0).round() as u32,
        state.transform.het_comb().get(),
    )
}

/// The highest frequency the comb is heard at when Auto sets its pitch shift.
const COMB_PITCH_TOP_HZ: f64 = 10_000.0;

/// The pitch shift Auto adds to HET. 1, or for a comb whose bands are heard
/// at different pitches ("By pitch"), the smallest of the slider's factors
/// that puts all of them below [`COMB_PITCH_TOP_HZ`].
fn auto_het_pitch(bands: Option<CombBands>) -> PitchFactor {
    let Some(bands) = bands.filter(|b| b.tuning().step_hz > 0.0) else {
        return PitchFactor::NONE;
    };
    let needed = bands.heard_range_hz().1 / COMB_PITCH_TOP_HZ;
    let stop = PITCH_STOPS.iter().copied().find(|f| *f >= needed.max(1.0));
    PitchFactor::from_signed(stop.unwrap_or(PITCH_STOPS[PITCH_STOPS.len() - 1]))
}

/// Set every setting whose Auto is on from the HFR band `band`, or only the
/// setting `only`. A setting is written only when its value
/// changes, because each write restarts playback and redraws the XForm
/// tiles; the spectrogram's picture is kept on screen until they are redrawn.
fn apply_auto_values(state: AppState, band: FocusRange, only: Option<AutoSetting>) {
    if !band.is_active() {
        return;
    }
    let (lo, hi) = (band.lo, band.hi);
    let t = state.transform;
    let wanted = |which: AutoSetting| only.is_none_or(|o| o == which);
    let freeze = || crate::components::fine_output::freeze_spectrogram(&state);
    // The LP cutoff first: the carrier depends on it.
    let auto_cutoff = auto_het_cutoff(band);
    if wanted(AutoSetting::HetCutoff)
        && t.het_cutoff_auto().get_untracked()
        && t.het_cutoff().get_untracked() != auto_cutoff
    {
        freeze();
        t.het_cutoff().set(auto_cutoff);
    }
    if wanted(AutoSetting::HetCarrier) && t.het_freq_auto().get_untracked() {
        let carrier = auto_het_carrier(band, t.het_cutoff().get_untracked());
        if t.het_frequency().get_untracked() != carrier {
            freeze();
            t.het_frequency().set(carrier);
        }
    }
    if wanted(AutoSetting::TeFactor) && t.te_factor_auto().get_untracked() {
        let te = smart_auto_factor(lo, hi, 40.0);
        if t.te_factor().get_untracked() != te {
            freeze();
            t.te_factor().set(te);
        }
    }
    if wanted(AutoSetting::PsFactor) && t.ps_factor_auto().get_untracked() {
        let ps = PitchFactor::from_signed(smart_auto_factor(lo, hi, PS_AUTO_MAX));
        if t.ps_factor().get_untracked() != ps {
            freeze();
            t.ps_factor().set(ps);
        }
    }
}

/// Turn a setting's Auto on and set its value now. Effect B only runs when
/// the band changes, so without this the "A" button changed nothing until
/// the band was next moved.
pub(crate) fn turn_auto_on(state: AppState, which: AutoSetting) {
    let t = state.transform;
    match which {
        AutoSetting::HetCutoff => t.het_cutoff_auto().set(true),
        AutoSetting::HetCarrier => t.het_freq_auto().set(true),
        AutoSetting::TeFactor => t.te_factor_auto().set(true),
        AutoSetting::PsFactor => t.ps_factor_auto().set(true),
    }
    if let Some(band) = hfr_band(state) {
        apply_auto_values(state, band, Some(which));
        return;
    }
    // No HFR band. A TE or PS factor is worked out for the whole recording,
    // 0 to Nyquist. The HET carrier and cutoff stay as they are until a band
    // is set: a carrier worked out from the whole recording would be a guess.
    let nyquist = crate::components::hfr_switch::nyquist_for_current(state);
    if nyquist > 0.0 && matches!(which, AutoSetting::TeFactor | AutoSetting::PsFactor) {
        apply_auto_values(state, FocusRange::new(0.0, nyquist), Some(which));
    }
}

/// The "A" button: Auto on (and the value set from the band), or off (the
/// value stays as it is).
pub(crate) fn toggle_auto(state: AppState, which: AutoSetting) {
    let t = state.transform;
    let on = match which {
        AutoSetting::HetCutoff => t.het_cutoff_auto().get_untracked(),
        AutoSetting::HetCarrier => t.het_freq_auto().get_untracked(),
        AutoSetting::TeFactor => t.te_factor_auto().get_untracked(),
        AutoSetting::PsFactor => t.ps_factor_auto().get_untracked(),
    };
    if !on {
        turn_auto_on(state, which);
        return;
    }
    match which {
        AutoSetting::HetCutoff => t.het_cutoff_auto().set(false),
        AutoSetting::HetCarrier => t.het_freq_auto().set(false),
        AutoSetting::TeFactor => t.te_factor_auto().set(false),
        AutoSetting::PsFactor => t.ps_factor_auto().set(false),
    }
}

/// Compute the best auto factor for shifting BandFF center into audible range.
/// Prefers 8x, then other 2^n, then 10, then best integer, then exact ratio.
/// Positive factors divide (shift down), negative factors multiply (shift
/// up), and 1 leaves a band centred at 1-3 kHz where it is.
pub(crate) fn smart_auto_factor(band_ff_lo: f64, band_ff_hi: f64, max_factor: f64) -> f64 {
    let band_ff_center = (band_ff_lo + band_ff_hi) / 2.0;
    if band_ff_center <= 0.0 {
        return 10.0;
    }

    let target = 3000.0;
    let shifting_down = band_ff_center > target;

    if shifting_down {
        let ideal = band_ff_center / target;

        let preferred: &[f64] = &[8.0, 4.0, 16.0, 2.0, 32.0, 10.0];
        let comfortable = |f: f64| {
            let out = band_ff_center / f;
            (1000.0..=6000.0).contains(&out)
        };

        for &f in preferred {
            if f <= max_factor && comfortable(f) {
                return f;
            }
        }

        let best_int = ideal.round().clamp(2.0, max_factor);
        if comfortable(best_int) {
            return best_int;
        }
        ideal.clamp(2.0, max_factor)
    } else {
        // Raise only a band that is below hearing range, such as a whale's
        // 10-200 Hz calls. A band centred at 1 kHz or more is already audible:
        // raising it made TE speed playback up and PS raise the pitch. HFR
        // gives an 8 kHz file the band 0-4 kHz, centred at 2 kHz.
        if band_ff_center >= 1000.0 {
            return 1.0;
        }
        let ideal = target / band_ff_center;
        let preferred: &[f64] = &[8.0, 4.0, 16.0, 2.0, 32.0, 10.0];
        let comfortable = |f: f64| {
            let out = band_ff_center * f;
            (1000.0..=6000.0).contains(&out)
        };

        for &f in preferred {
            if f <= max_factor && comfortable(f) {
                return -f;
            }
        }

        let best_int = ideal.round().clamp(2.0, max_factor);
        if comfortable(best_int) {
            return -best_int;
        }

        -(ideal.clamp(2.0, max_factor))
    }
}

/// One button of the mode radio group. Each stands for one playback mode.
// Ord follows declaration order (Normal < Het < Te < Ps < Zc) — the canonical
// display order used to keep the extra play buttons in a stable position.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModeBucket {
    Normal,
    Het,
    Te,
    Ps,
    Zc,
}

impl ModeBucket {
    pub fn from_mode(m: PlaybackMode) -> Self {
        match m {
            PlaybackMode::Normal => ModeBucket::Normal,
            PlaybackMode::Heterodyne => ModeBucket::Het,
            PlaybackMode::TimeExpansion => ModeBucket::Te,
            PlaybackMode::PitchShift => ModeBucket::Ps,
            PlaybackMode::ZeroCrossing => ModeBucket::Zc,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ModeBucket::Normal => "1:1",
            ModeBucket::Het => "HET",
            ModeBucket::Te => "TE",
            ModeBucket::Ps => "PS",
            ModeBucket::Zc => "ZC",
        }
    }
    /// Full mode name, for surfaces with room for words (the phone sheet).
    pub fn name(self) -> &'static str {
        match self {
            ModeBucket::Normal => "Direct",
            ModeBucket::Het => "Heterodyne",
            ModeBucket::Te => "Time expansion",
            ModeBucket::Ps => "Pitch shift",
            ModeBucket::Zc => "Zero crossing",
        }
    }
    /// One-line consequence of picking this mode.
    pub fn description(self) -> &'static str {
        match self {
            ModeBucket::Normal => "Unchanged. Calls above 20 kHz are inaudible",
            ModeBucket::Het => "Mixes the band down to audible, like a handheld bat detector",
            ModeBucket::Te => {
                "Slows playback so calls drop into hearing range. Keeps call shape, takes longer"
            }
            ModeBucket::Ps => "Lowers pitch, keeps duration",
            ModeBucket::Zc => "Synthesised tone at the strongest frequency",
        }
    }
    fn title(self) -> &'static str {
        match self {
            ModeBucket::Normal => "1:1 — Normal playback",
            ModeBucket::Het => "HET — Heterodyne",
            ModeBucket::Te => "TE — Time Expansion",
            ModeBucket::Ps => "PS — Pitch Shift",
            ModeBucket::Zc => "ZC — Zero Crossing",
        }
    }
    /// Whether this mode has a settings popup. 1:1 has nothing useful to show.
    fn has_settings(self) -> bool {
        !matches!(self, ModeBucket::Normal)
    }
    /// Default playback mode when this bucket is freshly selected.
    pub fn default_mode(self) -> PlaybackMode {
        match self {
            ModeBucket::Normal => PlaybackMode::Normal,
            ModeBucket::Het => PlaybackMode::Heterodyne,
            ModeBucket::Te => PlaybackMode::TimeExpansion,
            ModeBucket::Ps => PlaybackMode::PitchShift,
            ModeBucket::Zc => PlaybackMode::ZeroCrossing,
        }
    }
    /// Whether this bucket requires HFR to be on for playback (i.e.
    /// any mode other than Normal/1:1).
    pub fn needs_hfr(self) -> bool {
        !matches!(self, ModeBucket::Normal)
    }
}

/// Mode radio-button group on the Hearing Bar. Replaces the old `ModeButton`
/// combo (a single button that hosted both the mode toggle and its settings).
#[component]
pub fn ModeRadioGroup(#[prop(default = false)] list_layout: bool) -> impl IntoView {
    let state = expect_context::<AppState>();

    // ── Effect A: Ensure a default user range when HFR is first enabled ──
    Effect::new(move || {
        let stack = state.viewmode.focus_stack().get();
        if stack.hfr_enabled() {
            let eff = stack.effective_range();
            if !eff.is_active() {
                // Writing the focus stack runs this effect again. An empty band
                // would leave the effective range inactive, so the effect would
                // write it again forever and the page would stop responding.
                // The old default was empty whenever its low edge was at or
                // above the file's Nyquist frequency: a 44.1 kHz file of a
                // species that calls at 35-80 kHz, or a 192 kHz file of one
                // that calls at 105-115 kHz. `hfr_default` gives a band that
                // fits the file, or none.
                if let Some(range) = crate::components::hfr_switch::hfr_default_band(state) {
                    state.set_band_ff_range(range.lo, range.hi);
                }
            }
        }
    });

    // ── Effect B: BandFF range → auto parameter values (smart auto) ──
    Effect::new(move || {
        state.filter.band_ff_freq_lo().track();
        state.filter.band_ff_freq_hi().track();
        state.filter.band_ff_mark().track();
        if let Some(band) = hfr_band(state) {
            apply_auto_values(state, band, None);
        }
    });

    // ── Effect B2: Comb-auto recompute ──
    Effect::new(move || {
        if !state.transform.het_comb_auto().get() {
            return;
        }
        let band_ff_lo = state.filter.band_ff_freq_lo().get();
        let band_ff_hi = state.filter.band_ff_freq_hi().get();
        let cutoff = state.transform.het_cutoff().get();

        if band_ff_hi <= band_ff_lo {
            return;
        }
        let band_ff_bandwidth = band_ff_hi - band_ff_lo;
        let cutoff = cutoff.max(1_000.0);
        let spacing = (cutoff * 2.0).max(5_000.0);
        let count = ((band_ff_bandwidth / spacing).ceil() as u32).clamp(1, 5);
        // By the band alone, not the LP cutoff: dragging the cutoff would
        // otherwise switch to the comb, which has no cutoff to drag.
        let comb = band_ff_bandwidth > 2.0 * AUTO_CUTOFF_MAX_HZ;
        if state.transform.het_ssb_comb().get_untracked() != comb {
            state.transform.het_ssb_comb().set(comb);
        }
        if (state.transform.het_comb_spacing().get_untracked() - spacing).abs() > 0.5 {
            state.transform.het_comb_spacing().set(spacing);
        }
        if state.transform.het_comb_count().get_untracked() != count {
            state.transform.het_comb_count().set(count);
        }
    });

    // ── Effect B3: the comb's bands → HET's pitch shift ──
    Effect::new(move || {
        let bands = ssb_bands(state);
        if !state.transform.het_pitch_auto().get() {
            return;
        }
        let pitch = auto_het_pitch(bands);
        let mut after = state.transform.after().get_untracked();
        let het = after.of(PlaybackMode::Heterodyne);
        if het.pitch != pitch {
            crate::components::fine_output::freeze_spectrogram(&state);
            after.set(PlaybackMode::Heterodyne, AfterMode { pitch, ..het });
            state.transform.after().set(after);
        }
    });

    // ── Effect C: ZC mode display settings save/restore ──
    {
        let prev_mode = RwSignal::new(state.playback.mode().get_untracked());
        Effect::new(move || {
            let mode = state.playback.mode().get();
            let old = prev_mode.get_untracked();
            if mode == old {
                return;
            }
            prev_mode.set(mode);

            let was_zc = old == PlaybackMode::ZeroCrossing;
            let is_zc = mode == PlaybackMode::ZeroCrossing;

            if was_zc && !is_zc {
                state
                    .display
                    .zc_saved_auto_gain()
                    .set(state.display.auto_gain().get_untracked());
                state
                    .display
                    .zc_saved_eq()
                    .set(state.display.eq().get_untracked());
                state
                    .display
                    .zc_saved_noise_filter()
                    .set(state.display.noise_filter().get_untracked());

                state
                    .display
                    .auto_gain()
                    .set(state.display.normal_saved_auto_gain().get_untracked());
                state
                    .display
                    .eq()
                    .set(state.display.normal_saved_eq().get_untracked());
                state
                    .display
                    .noise_filter()
                    .set(state.display.normal_saved_noise_filter().get_untracked());
            } else if !was_zc && is_zc {
                state
                    .display
                    .normal_saved_auto_gain()
                    .set(state.display.auto_gain().get_untracked());
                state
                    .display
                    .normal_saved_eq()
                    .set(state.display.eq().get_untracked());
                state
                    .display
                    .normal_saved_noise_filter()
                    .set(state.display.noise_filter().get_untracked());

                state
                    .display
                    .auto_gain()
                    .set(state.display.zc_saved_auto_gain().get_untracked());
                state
                    .display
                    .eq()
                    .set(state.display.zc_saved_eq().get_untracked());
                state
                    .display
                    .noise_filter()
                    .set(state.display.zc_saved_noise_filter().get_untracked());
            }
        });
    }

    // ── Effect D: bandpass_mode + bandpass_range + playback_mode → filter settings ──
    Effect::new(move || {
        let bp_mode = state.filter.bandpass_mode().get();
        let bp_range = state.filter.bandpass_range().get();
        let band_ff_lo = state.filter.band_ff_freq_lo().get();
        let band_ff_hi = state.filter.band_ff_freq_hi().get();
        let playback_mode = state.playback.mode().get();

        match bp_mode {
            BandpassMode::Off => {
                state.filter.enabled().set(false);
            }
            BandpassMode::Auto => {
                let has_ff = band_ff_hi > band_ff_lo;
                match playback_mode {
                    PlaybackMode::Heterodyne => {
                        state.filter.enabled().set(false);
                    }
                    PlaybackMode::ZeroCrossing => {
                        state.filter.enabled().set(has_ff);
                        if has_ff {
                            state.filter.freq_low().set(band_ff_lo);
                            state.filter.freq_high().set(band_ff_hi);
                            state.filter.quality().set(FilterQuality::Spectral);
                            state.filter.db_below().set(-60.0);
                            state.filter.db_selected().set(0.0);
                            state.filter.db_above().set(-60.0);
                        }
                    }
                    _ => {
                        state.filter.enabled().set(has_ff);
                        if has_ff {
                            state.filter.freq_low().set(band_ff_lo);
                            state.filter.freq_high().set(band_ff_hi);
                            state.filter.quality().set(FilterQuality::Spectral);
                            state.filter.db_below().set(-60.0);
                            state.filter.db_selected().set(0.0);
                            state.filter.db_above().set(-60.0);
                        }
                    }
                }
            }
            BandpassMode::On => {
                // The bands that follow formants are not of this filter
                // (`crate::formant_pass`).
                state
                    .filter
                    .enabled()
                    .set(bp_range != BandpassRange::Formants);
                if bp_range == BandpassRange::FollowFocus && band_ff_hi > band_ff_lo {
                    state.filter.freq_low().set(band_ff_lo);
                    state.filter.freq_high().set(band_ff_hi);
                }
            }
        }
    });

    // ── Settings popup state ──
    let settings_open =
        Signal::derive(move || state.panels.layer_panel_open().get() == Some(LayerPanel::HfrMode));
    let off = move || off::no_recording(state);
    let muting = Signal::derive(move || state.hearing_live() && state.mic.mute_output().get());

    let row_ref = NodeRef::<leptos::html::Div>::new();

    // Whether a bucket is part of the user's current selection (the
    // active playback mode, plus any extras added via ctrl+click).
    let bucket_is_selected = move |bucket: ModeBucket| -> bool {
        let active = ModeBucket::from_mode(state.playback.mode().get());
        if active == bucket {
            return true;
        }
        let extras = state.playback.modes_extra().get();
        extras.iter().any(|m| ModeBucket::from_mode(*m) == bucket)
    };

    let select_bucket = move |bucket: ModeBucket, multi: bool| {
        let active = ModeBucket::from_mode(state.playback.mode().get_untracked());

        if multi {
            // Ctrl+click: toggle this bucket in/out of the multi-selection.
            // The active playback_mode bucket can't be removed by
            // ctrl-clicking it (we'd be left with nothing to play) —
            // ctrl-click on the active bucket is a no-op in that case.
            let bucket_mode = bucket.default_mode();
            let mut extras = state.playback.modes_extra().get_untracked();
            let extras_has = extras.iter().any(|m| ModeBucket::from_mode(*m) == bucket);
            if bucket == active {
                if extras_has {
                    // Already deduped — clean up just in case.
                    extras.retain(|m| ModeBucket::from_mode(*m) != bucket);
                    state.playback.modes_extra().set(extras);
                }
                return;
            }
            if extras_has {
                extras.retain(|m| ModeBucket::from_mode(*m) != bucket);
            } else {
                extras.push(bucket_mode);
                // Selecting an HFR-requiring bucket turns HFR on so the
                // mode is actually playable.
                if bucket.needs_hfr() && !state.viewmode.focus_stack().get_untracked().hfr_enabled()
                {
                    state
                        .viewmode
                        .focus_stack()
                        .update(|s| s.set_saved_playback_mode(Some(bucket_mode)));
                    state.toggle_hfr();
                }
            }
            state.playback.modes_extra().set(extras);
            return;
        }

        // Plain click on the already-active bucket → open settings popup.
        if active == bucket {
            if bucket.has_settings() {
                toggle_panel(&state, LayerPanel::HfrMode);
            } else {
                state.panels.layer_panel_open().set(None);
            }
            return;
        }
        // Plain click on a different bucket: replace the entire selection.
        let mode = bucket.default_mode();
        if bucket.needs_hfr() && !state.viewmode.focus_stack().get_untracked().hfr_enabled() {
            state
                .viewmode
                .focus_stack()
                .update(|s| s.set_saved_playback_mode(Some(mode)));
            state.toggle_hfr();
        } else {
            state
                .viewmode
                .focus_stack()
                .update(|s| s.set_saved_playback_mode(Some(mode)));
        }
        state.playback.mode().set(mode);
        // A plain click clears any extras the user had added; if they
        // want multi-select they need to ctrl-click.
        state.playback.modes_extra().set(Vec::new());
        state.panels.layer_panel_open().set(None);
    };

    // True when the active band is entirely above human hearing — picking
    // 1:1 in that case would leave nothing audible. Drives the warning
    // badge on the 1:1 button (and an underline on the Play button via
    // bottom_toolbar.rs).
    let band_inaudible = Signal::derive(move || {
        let lo = state.filter.band_ff_freq_lo().get();
        let hi = state.filter.band_ff_freq_hi().get();
        hi > lo && lo >= crate::dsp::ultrasonic::HEARING_LIMIT_HZ
    });

    let mode_button = move |bucket: ModeBucket| {
        let label = bucket.label();
        let title = bucket.title();
        let class_sig = Signal::derive(move || {
            let active = ModeBucket::from_mode(state.playback.mode().get());
            let on = state.viewmode.hfr_enabled().get();
            let mut s = String::from("layer-btn mode-radio-btn");
            // Active bucket: same logic as before — Normal is "active"
            // when HFR is off or mode is Normal; others when HFR is on
            // and matches.
            let is_active = if bucket == ModeBucket::Normal {
                !on || active == ModeBucket::Normal
            } else {
                on && active == bucket
            };
            // Selected = active OR present in the multi-selection extras.
            let is_selected = is_active || bucket_is_selected(bucket);
            if is_selected {
                s.push_str(" selected");
                if is_active {
                    // Only the active mode gets the corner-arrow indicator
                    // (clicking it again opens its settings popup).
                    s.push_str(" active-mode");
                    if bucket.has_settings() {
                        s.push_str(" has-settings");
                    }
                    if settings_open.get() && bucket.has_settings() {
                        s.push_str(" open");
                    }
                } else {
                    // Multi-selected but not the live mode — paint it
                    // dimmer to make the "playing right now" mode obvious.
                    s.push_str(" multi-selected");
                }
            }
            if muting.get() && is_active && bucket != ModeBucket::Normal {
                s.push_str(" mute-blink");
            }
            // Warning badge on 1:1 when the band is ultrasound-only.
            if bucket == ModeBucket::Normal && band_inaudible.get() {
                s.push_str(" inaudible-warning");
            }
            s.push_str(off::class(off()));
            s
        });
        let dyn_title = Signal::derive(move || {
            let base = if bucket == ModeBucket::Normal && band_inaudible.get() {
                "1:1 — Normal playback. Warning: band is above human hearing; this mode won\u{2019}t make it audible.".to_string()
            } else {
                title.to_string()
            };
            format!(
                "{}\n(Ctrl-click to add/remove from multi-play selection)",
                base
            )
        });
        view! {
            <button class=move || class_sig.get()
                title=move || off::title(state, dyn_title.get(), off())
                aria-disabled=move || off::aria(off())
                on:click=move |ev: web_sys::MouseEvent| {
                    if off::refused(state, &ev, off) {
                        return;
                    }
                    let multi = ev.ctrl_key() || ev.meta_key();
                    select_bucket(bucket, multi);
                }
            >
                <span class="mode-radio-label">{label}</span>
                <span class="mode-radio-corner">{"\u{25E2}"}</span>
            </button>
        }
    };

    // Phone "Hear" sheet: one row per mode with the full name and a
    // one-line consequence; the abbreviation chip ties it to the desktop
    // radio group. Same select_bucket path, so HFR/ZC side effects hold.
    let mode_row = move |bucket: ModeBucket| {
        let class_sig = Signal::derive(move || {
            let active = ModeBucket::from_mode(state.playback.mode().get());
            let on = state.viewmode.hfr_enabled().get();
            let is_active = if bucket == ModeBucket::Normal {
                !on || active == ModeBucket::Normal
            } else {
                on && active == bucket
            };
            let mut s = String::from("hear-mode-row");
            if is_active {
                s.push_str(" sel");
            } else if bucket_is_selected(bucket) {
                s.push_str(" multi-selected");
            }
            s.push_str(off::class(off()));
            s
        });
        view! {
            <button class=move || class_sig.get()
                title=move || off::title(state, bucket.title(), off())
                aria-disabled=move || off::aria(off())
                on:click=move |ev: web_sys::MouseEvent| {
                    if off::refused(state, &ev, off) {
                        return;
                    }
                    let multi = ev.ctrl_key() || ev.meta_key();
                    select_bucket(bucket, multi);
                }
            >
                <span class="hear-mode-text">
                    <span class="hear-mode-name">{bucket.name()}</span>
                    <span class="hear-mode-desc">{bucket.description()}</span>
                </span>
                <span class="hear-mode-abbr">{bucket.label()}</span>
            </button>
        }
    };

    if list_layout {
        return view! {
            <div node_ref=row_ref class="hear-mode-list"
                on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
                on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
            >
                {mode_row(ModeBucket::Normal)}
                {mode_row(ModeBucket::Het)}
                {mode_row(ModeBucket::Te)}
                {mode_row(ModeBucket::Ps)}
                {mode_row(ModeBucket::Zc)}

                <PopupPanel
                    is_open=settings_open
                    anchor=row_ref
                    preferred_side=Side::Above
                    preferred_align=Align::Start
                    extra_style=""
                >
                    <ModeSettingsBody/>
                </PopupPanel>
            </div>
        }
        .into_any();
    }

    // Settings popup content is keyed off the current playback mode.
    view! {
        <div node_ref=row_ref class="mode-radio-group"
            on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
            on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
        >
            {mode_button(ModeBucket::Normal)}
            {mode_button(ModeBucket::Het)}
            {mode_button(ModeBucket::Te)}
            {mode_button(ModeBucket::Ps)}
            {mode_button(ModeBucket::Zc)}

            <PopupPanel
                is_open=settings_open
                anchor=row_ref
                preferred_side=Side::Below
                preferred_align=Align::Start
                extra_style=""
            >
                <ModeSettingsBody/>
            </PopupPanel>
        </div>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::{auto_het_carrier, auto_het_cutoff, auto_het_pitch, smart_auto_factor};
    use crate::dsp::heterodyne::{heterodyne_mix, CombBands, CombTuning};
    use crate::dsp::pitch_shift::PitchFactor;
    use crate::focus_stack::FocusRange;

    /// (carrier, LP cutoff) that Auto sets for a band and its marked peak.
    fn auto_het(lo: f64, hi: f64, mark: Option<f64>) -> (f64, f64) {
        let band = FocusRange::new(lo, hi).with_mark(mark);
        let cutoff = auto_het_cutoff(band);
        (auto_het_carrier(band, cutoff), cutoff)
    }

    #[test]
    fn auto_tunes_het_to_the_middle_of_a_band_without_a_peak() {
        assert_eq!(auto_het(30_000.0, 50_000.0, None), (40_000.0, 10_000.0));
        // One carrier's widest band starts at the bottom of a wider one.
        assert_eq!(auto_het(16_000.0, 96_000.0, None), (31_000.0, 15_000.0));
    }

    #[test]
    fn auto_tunes_het_beside_a_marked_peak() {
        assert_eq!(
            auto_het(44_500.0, 45_500.0, Some(45_000.0)),
            (44_000.0, 1_500.0)
        );
        for (lo, hi, mark) in [
            (44_500.0, 45_500.0, 45_500.0),
            (44_500.0, 45_500.0, 44_500.0),
            (30_600.0, 41_200.0, 34_900.0),
            (12_000.0, 40_000.0, 24_000.0),
            (2_000.0, 3_000.0, 2_500.0),
        ] {
            let (carrier, cutoff) = auto_het(lo, hi, Some(mark));
            assert_eq!(mark - carrier, 1_000.0);
            assert!(cutoff >= 1_500.0);
            assert!(carrier - cutoff <= lo, "{lo} is heard");
            assert!(
                carrier + cutoff >= hi || cutoff == 15_000.0,
                "{hi} is heard"
            );
        }
        // A range set by hand still lets the peak through.
        let band = FocusRange::new(44_500.0, 45_500.0).with_mark(Some(45_000.0));
        assert_eq!(auto_het_carrier(band, 1_200.0), 44_200.0);
        // Too low for a carrier below the peak.
        assert_eq!(auto_het(250.0, 750.0, Some(500.0)), (500.0, 250.0));
    }

    /// The carrier on the peak played a steady tone at 0 Hz.
    #[test]
    fn a_steady_tone_at_a_marked_peak_is_heard_in_het() {
        const RATE: u32 = 192_000;
        let tone: Vec<f32> = (0..RATE as usize / 4)
            .map(|i| {
                let turns = 45_000.0 * i as f64 / f64::from(RATE);
                (std::f64::consts::TAU * turns.fract()).sin() as f32
            })
            .collect();
        let (carrier, cutoff) = auto_het(44_500.0, 45_500.0, Some(45_000.0));
        let heard = heterodyne_mix(&tone, RATE, carrier, cutoff);
        let settled = &heard[heard.len() / 2..];
        let peak = settled.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((0.45..0.55).contains(&peak), "{peak}");
        let rises = settled
            .windows(2)
            .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
            .count();
        let hz = rises as f64 / (settled.len() as f64 / f64::from(RATE));
        assert!((hz - 1_000.0).abs() < 20.0, "{hz} Hz");
    }

    #[test]
    fn auto_lowers_only_a_comb_heard_by_pitch() {
        let bands = |step_hz| {
            let tuning = CombTuning {
                step_hz,
                ..CombTuning::default()
            };
            CombBands::covering(16_000.0, 96_000.0, 384_000, tuning)
        };
        assert_eq!(auto_het_pitch(None), PitchFactor::NONE);
        assert_eq!(auto_het_pitch(bands(0.0)), PitchFactor::NONE);
        // 10 bands, heard up to 1.5 + 9 x 2 + 8 = 27.5 kHz.
        assert_eq!(auto_het_pitch(bands(2_000.0)), PitchFactor::down(3.0));
        // And to 81.5 kHz with the bands side by side.
        assert_eq!(auto_het_pitch(bands(8_000.0)), PitchFactor::down(9.0));
    }

    #[test]
    fn auto_factor_lowers_a_bat_band() {
        // Myotis fimbriatus, 35-80 kHz: centre 57.5 kHz / 16 = 3.6 kHz.
        assert_eq!(smart_auto_factor(35_000.0, 80_000.0, 40.0), 16.0);
        // The whole of a 16 kHz file, 0-8 kHz: centre 4 kHz / 4 = 1 kHz.
        assert_eq!(smart_auto_factor(0.0, 8_000.0, 40.0), 4.0);
    }

    #[test]
    fn auto_factor_leaves_an_audible_band_where_it_is() {
        // The whole of an 8 kHz file, 0-4 kHz. This gave -2, so TE played
        // twice as fast and PS an octave higher.
        assert_eq!(smart_auto_factor(0.0, 4_000.0, 40.0), 1.0);
        assert_eq!(smart_auto_factor(0.0, 4_000.0, 20.0), 1.0);
        assert_eq!(smart_auto_factor(1_000.0, 1_000.5, 40.0), 1.0);
    }

    #[test]
    fn auto_factor_raises_a_band_below_hearing_range() {
        // Blue whale, 10-200 Hz: centre 105 Hz x 16 = 1.7 kHz.
        assert_eq!(smart_auto_factor(10.0, 200.0, 40.0), -16.0);
        assert!(smart_auto_factor(500.0, 1_400.0, 20.0) < -1.0);
    }
}
