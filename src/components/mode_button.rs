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

use crate::components::layer_panel::toggle_panel;
use crate::components::fine_output::FineOutputSection;
use crate::components::popup::{Align, PopupPanel, Side};
use crate::dsp::heterodyne::SsbBands;
use crate::dsp::pitch_shift::PitchFactor;
use crate::state::store_fields::*;
use crate::state::{
    AppState, BandpassMode, BandpassRange, FilterQuality, LayerPanel, PlaybackMode,
    SpectrogramHandle,
};
use leptos::prelude::*;

/// The largest factor Auto gives PS, and the end of its slider.
pub(crate) const PS_AUTO_MAX: f64 = 32.0;

/// A setting with an "Auto" button: its value follows the HFR band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AutoSetting {
    HetCutoff,
    HetCarrier,
    TeFactor,
    PsFactor,
}

/// The HFR band, when one is set.
fn hfr_band(state: AppState) -> Option<(f64, f64)> {
    let lo = state.filter.band_ff_freq_lo().get_untracked();
    let hi = state.filter.band_ff_freq_hi().get_untracked();
    (hi > lo).then_some((lo, hi))
}

/// The highest LP cutoff Auto sets. One carrier then hears a band twice as
/// wide, 30 kHz, and Auto uses the comb for anything wider.
const AUTO_CUTOFF_MAX_HZ: f64 = 15_000.0;

/// The bands of the HET comb for the HFR band and the open recording. None
/// when HET uses carriers picked by hand, or the comb can't play the HFR band
/// and one carrier is used (see `HetTuning::new`). Tracks the settings and the
/// open recording.
pub(crate) fn ssb_bands(state: AppState) -> Option<SsbBands> {
    let (lo, hi) = crate::audio::streaming_playback::ssb_comb_band(
        state.transform.het_ssb_comb().get(),
        state.filter.band_ff_freq_lo().get(),
        state.filter.band_ff_freq_hi().get(),
    )?;
    state.library.current_index().track();
    state.mic.sample_rate().track();
    let nyquist = crate::components::hfr_switch::nyquist_for_current(state);
    SsbBands::covering(lo, hi, (nyquist * 2.0).round() as u32)
}

/// Set every setting whose Auto is on from the band `lo` to `hi` (Hz), or
/// only the setting `only`. A setting is written only when its value
/// changes, because each write restarts playback and redraws the XForm
/// tiles; the spectrogram's picture is kept on screen until they are redrawn.
fn apply_auto_values(state: AppState, lo: f64, hi: f64, only: Option<AutoSetting>) {
    if hi <= lo {
        return;
    }
    let t = state.transform;
    let wanted = |which: AutoSetting| only.is_none_or(|o| o == which);
    let freeze = || crate::components::fine_output::freeze_spectrogram(&state);
    // Auto LP cutoff: half the focus band, capped. Computed first so the
    // carrier anchor below can sit one cutoff above the band's low edge.
    let auto_cutoff = ((hi - lo) / 2.0).min(AUTO_CUTOFF_MAX_HZ);
    if wanted(AutoSetting::HetCutoff)
        && t.het_cutoff_auto().get_untracked()
        && t.het_cutoff().get_untracked() != auto_cutoff
    {
        freeze();
        t.het_cutoff().set(auto_cutoff);
    }
    if wanted(AutoSetting::HetCarrier) && t.het_freq_auto().get_untracked() {
        // Anchor the comb at the BOTTOM of the focus band: the lowest
        // carrier's lower LP edge lands on band_lo, and any comb teeth tile
        // upward from there. For a single full-band carrier this equals the
        // band centre, so single-carrier auto behaviour is unchanged.
        let carrier = lo + t.het_cutoff().get_untracked();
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
    if let Some((lo, hi)) = hfr_band(state) {
        apply_auto_values(state, lo, hi, Some(which));
        return;
    }
    // No HFR band. A TE or PS factor is worked out for the whole recording,
    // 0 to Nyquist. The HET carrier and cutoff stay as they are until a band
    // is set: a carrier worked out from the whole recording would be a guess.
    let nyquist = crate::components::hfr_switch::nyquist_for_current(state);
    if nyquist > 0.0 && matches!(which, AutoSetting::TeFactor | AutoSetting::PsFactor) {
        apply_auto_values(state, 0.0, nyquist, Some(which));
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

pub(crate) fn output_freq(input: f64, factor: f64) -> f64 {
    if factor > 0.0 {
        input / factor
    } else if factor < 0.0 {
        input * factor.abs()
    } else {
        input
    }
}

pub(crate) fn format_freq_khz(f: f64) -> String {
    if f >= 1000.0 {
        let khz = f / 1000.0;
        if (khz - khz.round()).abs() < 0.05 {
            format!("{}k", khz.round() as i32)
        } else {
            format!("{:.1}k", khz)
        }
    } else {
        format!("{:.0}", f)
    }
}

pub(crate) fn format_factor_value(f: f64) -> String {
    let abs = f.abs();
    let num = if (abs - abs.round()).abs() < 0.001 {
        format!("{}", abs.round() as i32)
    } else {
        format!("{:.1}", abs)
    };
    if f < -1.0 {
        format!("\u{00f7}{}", num)
    } else {
        num
    }
}

fn parse_factor_input(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('\u{00f7}') {
        rest.trim().parse::<f64>().ok().map(|v| -v.abs())
    } else {
        s.parse::<f64>().ok()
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
        let band_ff_lo = state.filter.band_ff_freq_lo().get();
        let band_ff_hi = state.filter.band_ff_freq_hi().get();

        if band_ff_hi <= band_ff_lo {
            return;
        }

        apply_auto_values(state, band_ff_lo, band_ff_hi, None);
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
                state.filter.enabled().set(true);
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
    let no_file = move || state.no_recording_open();
    let muting =
        Signal::derive(move || state.mic.listening().get() && state.mic.mute_output().get());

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
        if no_file() {
            return;
        }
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
            if no_file() {
                s.push_str(" disabled");
            }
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
                title=move || dyn_title.get()
                on:click=move |ev: web_sys::MouseEvent| {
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
            if no_file() {
                s.push_str(" disabled");
            }
            s
        });
        view! {
            <button class=move || class_sig.get()
                title=bucket.title()
                on:click=move |ev: web_sys::MouseEvent| {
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
                    extra_style="min-width: 220px;"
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
                extra_style="min-width: 220px;"
            >
                <ModeSettingsBody/>
            </PopupPanel>
        </div>
    }
    .into_any()
}

/// The body of the mode settings popup — switches content by current playback mode.
#[component]
fn ModeSettingsBody() -> impl IntoView {
    let state = expect_context::<AppState>();

    let on_te_change = move |ev: web_sys::Event| {
        use wasm_bindgen::JsCast;
        let input: web_sys::HtmlInputElement = ev.target().unwrap().unchecked_into();
        if let Ok(val) = input.value().parse::<f64>() {
            state.transform.te_factor_auto().set(false);
            state.playback.mode().set(PlaybackMode::TimeExpansion);
            state.transform.te_factor().set(val);
        }
    };

    let on_ps_change = move |ev: web_sys::Event| {
        use wasm_bindgen::JsCast;
        let input: web_sys::HtmlInputElement = ev.target().unwrap().unchecked_into();
        if let Ok(val) = input.value().parse::<f64>() {
            state.transform.ps_factor_auto().set(false);
            state.playback.mode().set(PlaybackMode::PitchShift);
            state
                .transform
                .ps_factor()
                .set(PitchFactor::from_signed(val));
        }
    };

    let on_zc_change = move |ev: web_sys::Event| {
        use wasm_bindgen::JsCast;
        let input: web_sys::HtmlInputElement = ev.target().unwrap().unchecked_into();
        if let Ok(val) = input.value().parse::<f64>() {
            state.playback.mode().set(PlaybackMode::ZeroCrossing);
            state.transform.zc_factor().set(val);
        }
    };

    let on_te_text = move |ev: web_sys::Event| {
        use wasm_bindgen::JsCast;
        let input: web_sys::HtmlInputElement = ev.target().unwrap().unchecked_into();
        if let Some(val) = parse_factor_input(&input.value()) {
            // The typed field takes up to x256; the slider stops at 40.
            let val = crate::audio::streaming_playback::te_factor_in_range(val);
            state.transform.te_factor_auto().set(false);
            state.transform.te_factor().set(val);
        }
        // `prop:value` does not update when the limited factor equals the
        // previous one, so a typed 999 would otherwise stay on screen.
        input.set_value(&format_factor_value(state.transform.te_factor().get_untracked()));
    };

    let on_ps_text = move |ev: web_sys::Event| {
        use wasm_bindgen::JsCast;
        let input: web_sys::HtmlInputElement = ev.target().unwrap().unchecked_into();
        if let Some(val) = parse_factor_input(&input.value()) {
            state.transform.ps_factor_auto().set(false);
            state
                .transform
                .ps_factor()
                .set(PitchFactor::from_signed(val));
        }
    };

    // Generic over the signal handle so it accepts both `RwSignal` and store
    // subfields (`state.transform.te_factor()` etc.), which are distinct types.
    fn make_preset_click<F, A, V>(
        state: AppState,
        factor_signal: F,
        auto_signal: A,
        mode: PlaybackMode,
        value: V,
    ) -> impl Fn(web_sys::MouseEvent) + Copy + 'static
    where
        F: leptos::prelude::Set<Value = V> + Copy + 'static,
        A: leptos::prelude::Set<Value = bool> + Copy + 'static,
        V: Copy + 'static,
    {
        move |_: web_sys::MouseEvent| {
            auto_signal.set(false);
            factor_signal.set(value);
            state.playback.mode().set(mode);
        }
    }

    // Five presets for TE and PS. The owner cut six to three on 2026-11-20
    // (the rows of factor buttons were too much), then asked for 8x and 32x
    // back on 2026-11-22. Other factors come from the slider (to 40 for TE,
    // 32 for PS), the typed field (TE to 256) and "Fine output adjustment".
    let presets: [(f64, &str); 5] =
        [(4.0, "4x"), (8.0, "8x"), (10.0, "10x"), (16.0, "16x"), (32.0, "32x")];
    // A preset is "sel" when the user chose its factor, and "auto-derived"
    // when Auto chose it (as on the HET Carriers row).
    fn preset_class(matches: bool, auto: bool) -> &'static str {
        match (matches, auto) {
            (true, false) => "factor-preset sel",
            (true, true) => "factor-preset auto-derived",
            _ => "factor-preset",
        }
    }

    fn set_output_highlight<F, V>(
        state: AppState,
        factor_signal: F,
    ) -> impl Fn(web_sys::MouseEvent) + Copy + 'static
    where
        F: leptos::prelude::GetUntracked<Value = V> + Copy + 'static,
        V: Into<f64>,
    {
        move |_: web_sys::MouseEvent| {
            let f: f64 = factor_signal.get_untracked().into();
            let band_ff_lo = state.filter.band_ff_freq_lo().get_untracked();
            let band_ff_hi = state.filter.band_ff_freq_hi().get_untracked();
            if band_ff_hi > band_ff_lo {
                let out_lo = output_freq(band_ff_lo, f);
                let out_hi = output_freq(band_ff_hi, f);
                let (lo, hi) = if out_lo < out_hi {
                    (out_lo, out_hi)
                } else {
                    (out_hi, out_lo)
                };
                state.viewmode.output_freq_highlight().set(Some((lo, hi)));
            }
        }
    }
    let comb_in_use = Memo::new(move |_| ssb_bands(state).is_some());
    let clear_output_highlight = move |_: web_sys::MouseEvent| {
        state.viewmode.output_freq_highlight().set(None);
    };

    view! {
        <>
            // ── Listening-muted notice (unchanged from old ModeButton) ──
            <Show when=move || state.mic.listening().get() && state.mic.mute_output().get()>
                <div style="padding: 6px 8px; background: rgba(255, 200, 0, 0.12); border: 1px solid rgba(255, 200, 0, 0.5); border-radius: 4px; margin: 0 4px 6px;">
                    <div style="font-size: 11px; color: #ffcc00; line-height: 1.3; margin-bottom: 4px;">
                        "Listening output is muted (warm-up). Spectrogram still updates."
                    </div>
                    <button class="layer-panel-opt"
                        style="width: 100%;"
                        on:click=move |_| state.mic.mute_output().set(false)
                        title="Unmute speaker output"
                    >"Unmute"</button>
                </div>
            </Show>

            // ── Body: per-mode controls ──
            {move || {
                let mode = state.playback.mode().get();
                match mode {
                    PlaybackMode::Heterodyne => view! {
                        <div class="layer-panel-title">"Heterodyne"</div>
                        // First, so that the buttons stay in place when the
                        // rows below come and go.
                        <div class="layer-panel-slider-row het-carriers-row">
                            <label title="Carriers: the frequencies the heterodyne is tuned to. More carriers cover more of the HFR band.">"Carriers"</label>
                            <div class="het-carriers">
                                {(1u32..=5).map(|n| {
                                    let picked = move || {
                                        !state.transform.het_ssb_comb().get()
                                            && state.transform.het_comb_count().get() == n
                                    };
                                    view! {
                                        <button
                                            class=move || preset_class(picked(), state.transform.het_comb_auto().get())
                                            on:click=move |_| {
                                                state.transform.het_comb_auto().set(false);
                                                state.transform.het_ssb_comb().set(false);
                                                state.transform.het_comb_count().set(n);
                                            }
                                            title=if n == 1 {
                                                "1 carrier, like a heterodyne bat detector. Calls further from the carrier than the LP cutoff are not heard.".to_string()
                                            } else {
                                                format!("{n} carriers, evenly spaced. Calls at a carrier's frequency or midway between two carriers can be hard to hear.")
                                            }
                                        >{n.to_string()}</button>
                                    }
                                }).collect::<Vec<_>>()}
                                <button
                                    class=move || preset_class(
                                        state.transform.het_ssb_comb().get(),
                                        state.transform.het_comb_auto().get(),
                                    )
                                    on:click=move |_| {
                                        state.transform.het_comb_auto().set(false);
                                        state.transform.het_ssb_comb().set(true);
                                    }
                                    title="Calls anywhere in the HFR band are heard at 1.5 to 9.5 kHz, without tuning. A sweeping call jumps in pitch every 8 kHz."
                                >"Comb"</button>
                            </div>
                            <button class=move || if state.transform.het_comb_auto().get() { "auto-toggle on" } else { "auto-toggle" }
                                on:click=move |_| state.transform.het_comb_auto().update(|v| *v = !*v)
                                title="Auto: set Carriers from the HFR band. Uses Comb if the HFR band is more than 30 kHz wide, otherwise usually 1 carrier."
                            >"Auto"</button>
                        </div>
                        // The comb has a fixed cutoff and spacing.
                        <Show when=move || !comb_in_use.get()>
                            <div class="layer-panel-slider-row het-text-row"
                                on:mouseenter=move |_| {
                                    state.transform.het_interacting().set(true);
                                    state.interaction.spec_hover_handle().set(Some(SpectrogramHandle::HetBandUpper));
                                }
                                on:mouseleave=move |_| {
                                    state.transform.het_interacting().set(false);
                                    state.interaction.spec_hover_handle().set(None);
                                }
                            >
                                <label title="Low-pass cutoff (kHz) applied to each carrier — controls how wide a band around the carrier you hear. Drag the cyan band edges on the spectrogram to adjust.">"LP cutoff"</label>
                                <span class="het-value">{move || format!("{:.1} kHz", state.transform.het_cutoff().get() / 1000.0)}</span>
                                <button class=move || if state.transform.het_cutoff_auto().get() { "auto-toggle on" } else { "auto-toggle" }
                                    on:click=move |_| toggle_auto(state, AutoSetting::HetCutoff)
                                    title="Auto: set the LP cutoff from the HFR band"
                                >"Auto"</button>
                            </div>
                        </Show>
                        <Show when=move || { !state.transform.het_ssb_comb().get() && state.transform.het_comb_count().get() > 1 }>
                            <div class="layer-panel-slider-row het-text-row">
                                <label title="Spacing between adjacent carriers (Hz).">"Spacing"</label>
                                <span class="het-value">{move || format!("{:.0} kHz", state.transform.het_comb_spacing().get() / 1000.0)}</span>
                                <input type="range" min="5" max="100" step="1"
                                    prop:value=move || (state.transform.het_comb_spacing().get() / 1000.0).round().to_string()
                                    on:input=move |ev| {
                                        let v: f64 = leptos::prelude::event_target_value(&ev).parse().unwrap_or(30.0);
                                        state.transform.het_comb_auto().set(false);
                                        state.transform.het_comb_spacing().set(v * 1000.0);
                                    }
                                    on:dblclick=move |_| {
                                        let two_cutoff = (state.transform.het_cutoff().get_untracked() * 2.0).clamp(5_000.0, 100_000.0);
                                        state.transform.het_comb_spacing().set(two_cutoff);
                                    }
                                />
                            </div>
                        </Show>
                        <FineOutputSection mode=PlaybackMode::Heterodyne/>
                    }.into_any(),

                    PlaybackMode::TimeExpansion => view! {
                        <div class="layer-panel-title">"Time Expansion"</div>
                        <div class="layer-panel-slider-row">
                            <label>"Factor"</label>
                            <input type="range" min="-40" max="40" step="1"
                                prop:value=move || (state.transform.te_factor().get() as i32).to_string()
                                on:input=on_te_change
                            />
                            <input type="text" class="factor-input"
                                prop:value=move || format_factor_value(state.transform.te_factor().get())
                                on:change=on_te_text
                                on:focus=move |ev: web_sys::FocusEvent| {
                                    use wasm_bindgen::JsCast;
                                    if let Some(input) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                        input.select();
                                    }
                                }
                                title="Type a factor, up to 256 (e.g. 10, 7.5, \u{00f7}2)"
                            />
                            <button class=move || if state.transform.te_factor_auto().get() { "auto-toggle on" } else { "auto-toggle" }
                                on:click=move |_| toggle_auto(state, AutoSetting::TeFactor)
                                title="Auto: set the factor from the HFR band"
                            >"Auto"</button>
                        </div>
                        <div class="factor-presets">
                            {presets.iter().map(|&(val, label)| {
                                let on_click = make_preset_click(state, state.transform.te_factor(), state.transform.te_factor_auto(), PlaybackMode::TimeExpansion, val);
                                let matches = move || (state.transform.te_factor().get() - val).abs() < 0.01;
                                view! {
                                    <button class=move || preset_class(matches(), state.transform.te_factor_auto().get())
                                        on:click=on_click
                                    >{label}</button>
                                }
                            }).collect::<Vec<_>>()}
                        </div>
                        <Show when=move || state.band_ff_range().is_some() && !state.viewmode.fine_output_open().get()>
                            <div class="freq-summary">
                                <div>"Input: "{move || format!("{}\u{2013}{}", format_freq_khz(state.filter.band_ff_freq_lo().get()), format_freq_khz(state.filter.band_ff_freq_hi().get()))}</div>
                                <div class="freq-summary-output"
                                    on:mouseenter=set_output_highlight(state, state.transform.te_factor())
                                    on:mouseleave=clear_output_highlight
                                >"Output: "{move || {
                                    let f = state.transform.te_factor().get();
                                    let lo = output_freq(state.filter.band_ff_freq_lo().get(), f);
                                    let hi = output_freq(state.filter.band_ff_freq_hi().get(), f);
                                    let (lo, hi) = if lo < hi { (lo, hi) } else { (hi, lo) };
                                    format!("{}\u{2013}{}", format_freq_khz(lo), format_freq_khz(hi))
                                }}</div>
                            </div>
                        </Show>
                        <FineOutputSection mode=PlaybackMode::TimeExpansion/>
                    }.into_any(),

                    PlaybackMode::PitchShift => {
                        view! {
                            <div class="layer-panel-title">"Pitch Shift"</div>
                            <div class="layer-panel-slider-row">
                                <label>"Factor"</label>
                                <input type="range" min="-32" max="32" step="1"
                                    prop:value=move || (state.transform.ps_factor().get().signed() as i32).to_string()
                                    on:input=on_ps_change
                                />
                                <input type="text" class="factor-input"
                                    prop:value=move || format_factor_value(state.transform.ps_factor().get().signed())
                                    on:change=on_ps_text
                                    on:focus=move |ev: web_sys::FocusEvent| {
                                        use wasm_bindgen::JsCast;
                                        if let Some(input) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                            input.select();
                                        }
                                    }
                                    title="Enter a custom factor (e.g. 10, 7.5, \u{00f7}2)"
                                />
                                <button class=move || if state.transform.ps_factor_auto().get() { "auto-toggle on" } else { "auto-toggle" }
                                    on:click=move |_| toggle_auto(state, AutoSetting::PsFactor)
                                    title="Auto: set the factor from the HFR band"
                                >"Auto"</button>
                            </div>
                            <div class="factor-presets">
                                {presets.iter().map(|&(val, label)| {
                                    let on_click = make_preset_click(state, state.transform.ps_factor(), state.transform.ps_factor_auto(), PlaybackMode::PitchShift, PitchFactor::from_signed(val));
                                    let matches = move || (state.transform.ps_factor().get().signed() - val).abs() < 0.01;
                                    view! {
                                        <button class=move || preset_class(matches(), state.transform.ps_factor_auto().get())
                                            on:click=on_click
                                        >{label}</button>
                                    }
                                }).collect::<Vec<_>>()}
                            </div>
                            <Show when=move || state.band_ff_range().is_some() && !state.viewmode.fine_output_open().get()>
                                <div class="freq-summary">
                                    <div>"Input: "{move || format!("{}\u{2013}{}", format_freq_khz(state.filter.band_ff_freq_lo().get()), format_freq_khz(state.filter.band_ff_freq_hi().get()))}</div>
                                    <div class="freq-summary-output"
                                        on:mouseenter=set_output_highlight(state, state.transform.ps_factor())
                                        on:mouseleave=clear_output_highlight
                                    >"Output: "{move || {
                                        let f = state.transform.ps_factor().get().signed();
                                        let band_lo = state.filter.band_ff_freq_lo().get();
                                        // The output shift set under "Fine output adjustment".
                                        let shift = crate::components::fine_output::effective_ps_shift(
                                            state.transform.ps_shift_hz().get(), band_lo, f);
                                        let lo = (output_freq(band_lo, f) - shift).max(0.0);
                                        let hi = (output_freq(state.filter.band_ff_freq_hi().get(), f) - shift).max(0.0);
                                        let (lo, hi) = if lo < hi { (lo, hi) } else { (hi, lo) };
                                        format!("{}\u{2013}{}", format_freq_khz(lo), format_freq_khz(hi))
                                    }}</div>
                                </div>
                            </Show>
                            <FineOutputSection mode=PlaybackMode::PitchShift/>
                        }.into_any()
                    },

                    PlaybackMode::ZeroCrossing => view! {
                        <div class="layer-panel-title">"Zero Crossing"</div>
                        <div class="layer-panel-slider-row">
                            <label>"Division"</label>
                            <input type="range" min="2" max="32" step="1"
                                prop:value=move || (state.transform.zc_factor().get() as u32).to_string()
                                on:input=on_zc_change
                            />
                            <span>{move || format!("\u{00f7}{}", state.transform.zc_factor().get() as u32)}</span>
                        </div>
                        <FineOutputSection mode=PlaybackMode::ZeroCrossing/>
                    }.into_any(),

                    PlaybackMode::Normal => view! {
                        // 1:1 has no settings. The inaudible-band warning,
                        // when applicable, is the only thing worth showing.
                        {move || (state.filter.band_ff_freq_lo().get() >= crate::dsp::ultrasonic::HEARING_LIMIT_HZ).then(|| {
                            view! {
                                <div style="padding: 8px 10px; font-size: 11px; color: #e0a030; line-height: 1.35;">
                                    "Band is above human hearing. 1:1 mode won\u{2019}t make it audible — try HET, TE, or PS."
                                </div>
                            }
                        })}
                    }.into_any(),
                }
            }}
        </>
    }
}

#[cfg(test)]
mod tests {
    use super::smart_auto_factor;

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
