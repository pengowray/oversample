//! The first row of a mode's settings popup: the mode's name and "Reset",
//! which puts all its settings back to how they are at the start.

use crate::after_mode::AfterMode;
use crate::components::fine_output::freeze_spectrogram;
use crate::components::mode_button::{turn_auto_on, AutoSetting};
use crate::components::off_button::OffButton;
use crate::dsp::heterodyne::CombTuning;
use crate::off::Off;
use crate::state::store_fields::*;
use crate::state::{AppState, PlaybackMode};
use leptos::prelude::*;

/// The division ZC starts with (`zc_factor` in state.rs).
const ZC_DEFAULT_FACTOR: f64 = 8.0;

/// Whether every setting of `mode` is as it is at the start. Tracks them.
fn is_default(state: AppState, mode: PlaybackMode) -> bool {
    let t = state.transform;
    let after = t.after().get().of(mode);
    match mode {
        PlaybackMode::Normal => true,
        // Auto sets the pitch shift.
        PlaybackMode::Heterodyne => {
            t.het_comb_auto().get()
                && t.het_freq_auto().get()
                && t.het_cutoff_auto().get()
                && t.het_pitch_auto().get()
                && t.het_comb().get() == CombTuning::default()
                && after.te == 1.0
        }
        PlaybackMode::TimeExpansion => t.te_factor_auto().get() && after.is_none(),
        PlaybackMode::PitchShift => {
            t.ps_factor_auto().get() && t.ps_offset_hz().get() == 0.0 && after.is_none()
        }
        PlaybackMode::ZeroCrossing => {
            (t.zc_factor().get() - ZC_DEFAULT_FACTOR).abs() < 0.01 && after.is_none()
        }
    }
}

/// Snap in "Fine output adjustment" is a preference and stays.
fn reset(state: AppState, mode: PlaybackMode) {
    let t = state.transform;
    freeze_spectrogram(&state);
    t.after().update(|after| after.set(mode, AfterMode::NONE));
    match mode {
        PlaybackMode::Normal => {}
        PlaybackMode::Heterodyne => {
            t.het_comb().set(CombTuning::default());
            t.het_pitch_auto().set(true);
            t.het_comb_auto().set(true);
            turn_auto_on(state, AutoSetting::HetCutoff);
            turn_auto_on(state, AutoSetting::HetCarrier);
        }
        PlaybackMode::TimeExpansion => turn_auto_on(state, AutoSetting::TeFactor),
        PlaybackMode::PitchShift => {
            t.ps_offset_hz().set(0.0);
            turn_auto_on(state, AutoSetting::PsFactor);
        }
        PlaybackMode::ZeroCrossing => t.zc_factor().set(ZC_DEFAULT_FACTOR),
    }
}

#[component]
pub(crate) fn ModeTitle(mode: PlaybackMode) -> impl IntoView {
    let state = expect_context::<AppState>();
    let name = match mode {
        PlaybackMode::Normal => "1:1",
        PlaybackMode::Heterodyne => "Heterodyne",
        PlaybackMode::TimeExpansion => "Time Expansion",
        PlaybackMode::PitchShift => "Pitch Shift",
        PlaybackMode::ZeroCrossing => "Zero Crossing",
    };
    let unchanged = Memo::new(move |_| is_default(state, mode));
    view! {
        <div class="mode-title-row">
            <div class="layer-panel-title">{name}</div>
            <OffButton class="fine-out-btn"
                off=Signal::derive(move || unchanged.get().then_some(Off::AtDefaults))
                title=format!("Sets all {name} settings to their defaults")
                on_press=Callback::new(move |_| reset(state, mode))
            >"Reset"</OffButton>
        </div>
    }
}
