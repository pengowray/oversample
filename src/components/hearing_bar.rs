// Hearing Bar — the "what comes out the speakers" strip between the
// Overview and the main canvas.
//
// Layout:
//
//   ┌─── band-affected overline ─────────────────────────────────┐ │
//   │ [HFR ⬭ / band ▼]  [1:1 HET TE PS ZC]  [PASS ▼]             │ │ [Gain] [Noise] [Denoised]
//   └────────────────────────────────────────────────────────────┘ │
//
// • HFR (HfrSwitch in hfr_switch.rs): the top row turns HFR on or off, the
//   bottom row shows the band and opens the Band presets menu.
// • Mode radio group selects playback algorithm. Clicking the already-
//   selected mode opens its settings panel (corner indicator).
// • PASS (PassCombo in pass_menu.rs) is part of the band-affected group; the
//   overline above its slot turns grey while it has a fixed band.
//
// The Monitor button lives in the bottom toolbar's capture group alongside
// Record (and the Mic / New-recording bookends) — see `bottom_toolbar.rs`.

use crate::components::layer_panel::{layer_opt_class, toggle_panel};
use crate::state::store_fields::*;
use leptos::prelude::*;

use crate::components::hfr_switch::HfrSwitch;
use crate::components::mode_button::ModeRadioGroup;
use crate::components::noise_button::NoiseButton;
use crate::components::pass_menu::PassCombo;
use crate::components::switch_button::SwitchButton;
use crate::off;
use crate::pass_band::{self, PassBand};
use crate::state::{AppState, Bar, GainMode, LayerPanel, PeakSource};

// Band presets and their helpers moved into `hfr_switch.rs` — they're
// the body of HfrButton's right-half dropdown now.

/// "Peak from": where every Auto gain takes its peak (playback Peak mode,
/// Waveform Gain Auto, display Gain Auto, overview). One setting, shown in
/// each menu whose Auto uses it.
#[component]
pub fn PeakSourceRow() -> impl IntoView {
    let state = expect_context::<AppState>();
    let class = move |src: PeakSource| {
        if state.gain.peak_source().get() == src {
            "peak-src-btn sel"
        } else {
            "peak-src-btn"
        }
    };
    view! {
        <div class="peak-source-row">
            <span class="peak-source-label">"Peak from:"</span>
            <button class=move || class(PeakSource::First30s)
                on:click=move |_| state.gain.peak_source().set(PeakSource::First30s)
                title="Peak from first 30 seconds"
            >"30s"</button>
            <button class=move || class(PeakSource::FullWave)
                on:click=move |_| state.gain.peak_source().set(PeakSource::FullWave)
                title="Peak from entire file"
            >"Full"</button>
            <button class=move || {
                format!("{}{}", class(PeakSource::Selection), off::class(off::peak_selection(state)))
            }
                aria-disabled=move || off::aria(off::peak_selection(state))
                on:click=move |ev| {
                    if !off::refused(state, &ev, || off::peak_selection(state)) {
                        state.gain.peak_source().set(PeakSource::Selection);
                    }
                }
                title=move || off::title(state, "Peak from current selection", off::peak_selection(state))
            >"Sel"</button>
            <button class=move || class(PeakSource::Processed)
                on:click=move |_| state.gain.peak_source().set(PeakSource::Processed)
                title="Peak of what plays (the selection, or the first 30 seconds) after the playback filters and mode, before gain"
            >"DSP"</button>
            {move || state.processed_peak_measuring().then(|| view! {
                <span class="peak-source-status">"measuring\u{2026}"</span>
            })}
        </div>
    }
}

/// Gain combo (migrated from the bottom toolbar). Controls the playback
/// gain mode (Off / Manual / AutoPeak / Adaptive) plus a manual-boost dB
/// slider that doubles as a quick override when in Auto modes.
#[component]
pub(crate) fn GainCombo() -> impl IntoView {
    let state = expect_context::<AppState>();

    let is_open =
        Signal::derive(move || state.panels.layer_panel_open().get() == Some(LayerPanel::Gain));
    // Live monitoring uses `live_gain_db` (separate from file-playback gain).
    // When live is active, the slider rebinds and the AGC/AutoPeak modes are
    // ignored — the user wanted a simple slider for monitoring.
    let is_live = move || state.sound_in();

    let on = Signal::derive(move || {
        if is_live() {
            state.gain.live_on().get()
        } else {
            state.gain.mode().get() != GainMode::Off
        }
    });

    fn db_text(db: f64) -> String {
        format!("{:+.0} dB", db)
    }
    // The bottom row: the gain mode and the gain it gives. While gain is off
    // it names the mode the switch turns on, so the text does not jump.
    let value = Signal::derive(move || {
        if is_live() {
            return format!("Live {}", db_text(state.gain.live_db().get()));
        }
        let mode = state.gain.mode().get();
        let manual_db = state.gain.db().get();
        match mode {
            GainMode::Off => state.gain.mode_last_auto().get().label().to_string(),
            GainMode::Manual => db_text(manual_db),
            GainMode::AutoPeak => {
                let total = state.compute_auto_gain() + manual_db;
                // "…" while the DSP peak is measured (the raw peak is used
                // meanwhile); the Peak from row says "measuring…".
                let pending = if state.processed_peak_measuring() {
                    "\u{2026}"
                } else {
                    ""
                };
                format!("Peak {}{pending}", db_text(total))
            }
            GainMode::Adaptive => {
                if manual_db > 0.0 {
                    format!("AGC {}", db_text(manual_db))
                } else {
                    "AGC".to_string()
                }
            }
        }
    });

    let toggle = Callback::new(move |()| state.toggle_gain());
    let toggle_menu = Callback::new(move |()| {
        toggle_panel(&state, LayerPanel::Gain);
    });

    view! {
        <SwitchButton
            name="Gain"
            class="gain-switch"
            on=on
            toggle=toggle
            value=value
            is_open=is_open
            toggle_menu=toggle_menu
            off=Signal::derive(move || if is_live() { None } else { off::no_recording(state) })
            width="96px"
            switch_title=Signal::derive(move || {
                if is_live() { "Turn gain for the live mic on or off" } else { "Turn playback gain on or off" }
            })
            menu_title="Gain settings"
            panel_style="min-width: 210px;"
        >
            // The live mic has only a gain in dB.
            <Show when=move || !is_live()>
                <button class=move || layer_opt_class(state.gain.mode().get() == GainMode::Manual)
                    on:click=move |_| {
                        state.set_gain_mode(GainMode::Manual);
                        state.panels.layer_panel_open().set(None);
                    }
                >"Manual \u{2014} Slider boost only"</button>
                <button class=move || layer_opt_class(state.gain.mode().get() == GainMode::AutoPeak)
                    on:click=move |_| {
                        state.set_gain_mode(GainMode::AutoPeak);
                        state.panels.layer_panel_open().set(None);
                    }
                >"Peak \u{2014} Normalize to peak"</button>
                <button class=move || layer_opt_class(state.gain.mode().get() == GainMode::Adaptive)
                    on:click=move |_| {
                        state.set_gain_mode(GainMode::Adaptive);
                        state.panels.layer_panel_open().set(None);
                    }
                >"AGC \u{2014} Evens out loud and quiet parts"</button>
            </Show>
            <Show when=move || !is_live() && state.gain.mode().get() == GainMode::AutoPeak>
                <PeakSourceRow />
            </Show>
            <div class="layer-panel-slider-row" style="margin-top: 6px;">
                <span class="slider-label">{move || if is_live() { "Live" } else { "Boost" }}</span>
                <label>{move || db_text(if is_live() {
                    state.gain.live_db().get()
                } else {
                    state.gain.db().get()
                })}</label>
                <input type="range" min="-12" max="60" step="1"
                    prop:value=move || if is_live() {
                        state.gain.live_db().get().to_string()
                    } else {
                        state.gain.db().get().to_string()
                    }
                    on:input=move |ev| {
                        let val: f64 = leptos::prelude::event_target_value(&ev).parse().unwrap_or(0.0);
                        if is_live() {
                            state.gain.live_db().set(val);
                            state.gain.live_on().set(true);
                        } else {
                            state.gain.db().set(val);
                            if state.gain.mode().get_untracked() == GainMode::Off && val > 0.0 {
                                state.gain.mode().set(GainMode::Manual);
                            }
                        }
                    }
                    on:dblclick=move |_| {
                        if is_live() {
                            state.gain.live_on().set(false);
                            state.gain.live_db().set(crate::state::LIVE_GAIN_DB);
                        } else {
                            state.gain.db().set(0.0);
                        }
                    }
                />
            </div>
        </SwitchButton>
    }
}

/// Switches between a recording and its denoised copy. Shown only while the
/// open file has the other file of the pair loaded (and no timeline is open).
/// The pair shares the view, gain, focus selections and playhead
/// (`scope.rs`), so pressing it changes only the audio, also during playback.
#[component]
pub(crate) fn DenoisedSwitch() -> impl IntoView {
    let state = expect_context::<AppState>();
    // (index of the partner, whether the open file is the copy)
    let pair = Memo::new(move |_| {
        if state.timeline.active().with(|t| t.is_some()) {
            return None;
        }
        let partner = state.denoise_partner()?;
        let idx = state.library.current_index().get()?;
        let on_copy = state.library.files().with(|files| {
            files.get(idx).is_some_and(|f| {
                crate::components::file_sidebar::file_groups::denoised_original_stem(&f.name)
                    .is_some()
            })
        });
        Some((partner, on_copy))
    });
    let on = Signal::derive(move || pair.get().is_some_and(|(_, on_copy)| on_copy));
    let value = Signal::derive(move || {
        if on.get() {
            "Denoised copy".to_string()
        } else {
            "Original".to_string()
        }
    });
    view! {
        <Show when=move || pair.get().is_some()>
            <SwitchButton
                name="Denoised"
                on=on
                toggle=Callback::new(move |()| state.flip_denoise_pair())
                value=value
                width="96px"
                switch_title="Toggle between the original and the denoised copy (D)"
            />
        </Show>
    }
}

// NoiseButton lives in `noise_button.rs`: one switch button for noise
// reduction and the notch filter, with the Detect / Sensitivity / Bands /
// Learn / Strength controls in its menu.

/// Hearing Bar. Mounted between the OverviewPanel and the main view.
#[component]
pub fn HearingBar() -> impl IntoView {
    let state = expect_context::<AppState>();
    let overline_class = Signal::derive(move || {
        let on = state.viewmode.hfr_enabled().get();
        let mut s = String::from("band-affected-row");
        if on {
            s.push_str(" band-on");
        } else {
            s.push_str(" band-off");
        }
        if pass_band::now(state) == PassBand::Fixed {
            s.push_str(" pass-locked");
        }
        s
    });
    // Phones: the same bar, scrolled sideways, with the mode radio group
    // replaced by the "Hear" chip. The chip opens a bottom sheet that lists
    // the playback modes by full name (see hear_sheet.rs). The sheet is
    // always mounted so its ModeRadioGroup effects keep running.
    let mobile = move || {
        let bar_ref = NodeRef::<leptos::html::Div>::new();
        let pan = crate::components::bar_pan::BarPan::new(bar_ref);
        view! {
            <div class="hearing-bar hearing-bar-mobile"
                node_ref=bar_ref
                class:panel-open=move || matches!(state.panels.layer_panel_open().get().map(LayerPanel::bar), Some(Bar::Hearing))
                on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
                on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
                on:pointerdown=move |ev| pan.on_pointerdown(ev)
                on:pointermove=move |ev| pan.on_pointermove(ev)
                on:pointerup=move |ev| pan.on_pointerup(ev)
                on:pointercancel=move |ev| pan.on_pointerup(ev)
                on:wheel=move |ev| pan.on_wheel(ev)
            >
                <div class=move || overline_class.get()>
                    <div class="bar-controls band-affected-controls">
                        <HfrSwitch/>
                        <crate::components::hear_sheet::HearChip/>
                        <PassCombo/>
                    </div>
                </div>
                <div class="bar-sep"></div>
                <div class="bar-controls">
                    <GainCombo/>
                    <NoiseButton/>
                    <DenoisedSwitch/>
                </div>
                <crate::components::hear_sheet::HearSheet/>
            </div>
        }
        .into_any()
    };
    let desktop = move || {
        let bar_ref = NodeRef::<leptos::html::Div>::new();
        let pan = crate::components::bar_pan::BarPan::new(bar_ref);
        view! {
        // stop_propagation guards against future plain <button> children
        // having their panel-open clicks eaten by .main's catch-all.
        <div class="hearing-bar"
            node_ref=bar_ref
            class:panel-open=move || matches!(state.panels.layer_panel_open().get().map(LayerPanel::bar), Some(Bar::Hearing))
            on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
            on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
            on:pointerdown=move |ev| pan.on_pointerdown(ev)
            on:pointermove=move |ev| pan.on_pointermove(ev)
            on:pointerup=move |ev| pan.on_pointerup(ev)
            on:pointercancel=move |ev| pan.on_pointerup(ev)
            on:wheel=move |ev| pan.on_wheel(ev)
        >
            <span class="bar-label">"HEAR"</span>
            // Band-affected group — overline border-top spans these four.
            <div class=move || overline_class.get()>
                <div class="bar-controls band-affected-controls">
                    <HfrSwitch/>
                    <ModeRadioGroup/>
                    <PassCombo/>
                </div>
            </div>
            <div class="bar-sep"></div>
            <div class="bar-controls">
                <GainCombo/>
                <NoiseButton/>
                    <DenoisedSwitch/>
            </div>
        </div>
        }
        .into_any()
    };
    view! {
        {move || if state.status.is_mobile().get() { mobile() } else { desktop() }}
    }
}
