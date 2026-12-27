//! The PASS control of the Hearing bar and its menu: one list of what the
//! sound is filtered to (`crate::pass_band`), and under it the settings of
//! the one chosen.

use crate::components::formant_rows::FormantRows;
use crate::components::hfr_switch::nyquist_for_current;
use crate::components::khz_row::{khz_text, parse_khz};
use crate::components::layer_panel::{layer_opt_class, toggle_panel};
use crate::components::off_button::OffButton;
use crate::components::switch_button::SwitchButton;
use crate::components::typed_number::TypedNumber;
use crate::dsp::filters::BandMode;
use crate::formant_pass;
use crate::off;
use crate::pass_band::{self, PassBand};
use crate::state::store_fields::*;
use crate::state::{AppState, FilterQuality, LayerPanel};
use leptos::prelude::*;

#[component]
pub(crate) fn PassCombo() -> impl IntoView {
    let state = expect_context::<AppState>();
    let now = Memo::new(move |_| pass_band::now(state));
    // While PASS is off, the bottom row names what the switch turns on.
    let value = Signal::derive(move || {
        let band = match now.get() {
            PassBand::Off => pass_band::when_turned_on(state),
            band => band,
        };
        let detail = match band {
            PassBand::Hfr => String::new(),
            _ => pass_band::detail(state, band),
        };
        match detail.is_empty() {
            true => name(band).to_string(),
            false => detail,
        }
    });
    let toggle = Callback::new(move |()| {
        let next = untrack(|| match now.get() {
            PassBand::Off => pass_band::when_turned_on(state),
            _ => PassBand::Off,
        });
        pass_band::choose(state, next);
    });
    // Why the formants are not followed now, for example on a timeline.
    let not_following = Signal::derive(move || {
        let off = (now.get() == PassBand::Formants)
            .then(|| off::follow_formants(state))
            .flatten()?;
        Some(off::title(state, "The sound is not filtered.", Some(off)))
    });
    view! {
        <SwitchButton
            name="PASS"
            class="pass-switch"
            on=Signal::derive(move || now.get() != PassBand::Off)
            toggle=toggle
            value=value
            is_open=Signal::derive(move || {
                state.panels.layer_panel_open().get() == Some(LayerPanel::Bandpass)
            })
            toggle_menu=Callback::new(move |()| toggle_panel(&state, LayerPanel::Bandpass))
            off=Signal::derive(move || off::no_recording(state))
            width="96px"
            switch_title="Turn the bandpass filter and EQ on or off"
            menu_title="Bandpass settings"
            alert=not_following
            panel_style="min-width: 285px;"
        >
            <div class="layer-panel-title">"Bandpass"</div>
            <div class="pass-list" role="radiogroup" aria-label="Bandpass">
                <PassRow band=PassBand::Off now=now title="Play all frequencies"/>
                <PassRow band=PassBand::Hfr now=now
                    title="Play only the HFR band, and move with it. Turns HFR on"/>
                <PassRow band=PassBand::Fixed now=now
                    title="Play only this band, wherever the HFR band is"/>
                <Show when=move || formant_pass::offered(state)>
                    <PassRow band=PassBand::Formants now=now
                        title="Play only a band around each chosen formant, and move with it"/>
                </Show>
            </div>
            <Show when=move || now.get() == PassBand::Fixed>
                <FixedEdges/>
            </Show>
            <Show when=move || matches!(now.get(), PassBand::Hfr | PassBand::Fixed)>
                <Levels/>
            </Show>
            <Show when=move || now.get() == PassBand::Formants>
                <FormantRows/>
            </Show>
        </SwitchButton>
    }
}

fn name(band: PassBand) -> &'static str {
    match band {
        PassBand::Off => "Off",
        PassBand::Hfr => "HFR band",
        PassBand::Fixed => "Fixed band",
        PassBand::Formants => "Formants",
    }
}

#[component]
fn PassRow(band: PassBand, now: Memo<PassBand>, title: &'static str) -> impl IntoView {
    let state = expect_context::<AppState>();
    let chosen = move || now.get() == band;
    let off = Signal::derive(move || match band {
        PassBand::Formants => off::follow_formants(state),
        _ => None,
    });
    let detail = move || match band {
        PassBand::Hfr if pass_band::unused_in_het(state) => "not used in HET".to_string(),
        _ => pass_band::detail(state, band),
    };
    view! {
        <OffButton
            class=Signal::derive(move || format!("{} pass-opt", layer_opt_class(chosen())))
            title=title
            off=off
            role="radio"
            checked=Signal::derive(move || Some(chosen()))
            on_press=Callback::new(move |_| pass_band::choose(state, band))
        >
            <span>{name(band)}</span>
            <span class="pass-opt-detail">{detail}</span>
        </OffButton>
    }
}

/// The edges of the fixed band, typed in kHz.
#[component]
fn FixedEdges() -> impl IntoView {
    let state = expect_context::<AppState>();
    let edges = Memo::new(move |_| pass_band::fixed_band(state).unwrap_or_default());
    let set = move |text: &str, with: fn((f64, f64), f64, f64) -> (f64, f64)| {
        if let Some(hz) = parse_khz(text) {
            let top = untrack(|| nyquist_for_current(state));
            pass_band::set_fixed_band(state, with(edges.get_untracked(), hz, top));
        }
    };
    view! {
        <div class="pass-edges">
            <TypedNumber
                id="pass-low"
                title="Lowest frequency of the band"
                label="Lowest frequency in kHz"
                text=Signal::derive(move || khz_text(edges.get().0))
                set=move |t: &str| set(t, |band, hz, _| pass_band::with_low(band, hz))
            />
            <span>"to"</span>
            <TypedNumber
                id="pass-high"
                title="Highest frequency of the band"
                label="Highest frequency in kHz"
                text=Signal::derive(move || khz_text(edges.get().1))
                set=move |t: &str| set(t, pass_band::with_high)
            />
            <span>"kHz"</span>
        </div>
    }
}

/// The filter's quality, and how loud each part of the spectrum is.
#[component]
fn Levels() -> impl IntoView {
    let state = expect_context::<AppState>();
    let filter = state.filter;
    let quality = move |q: FilterQuality| {
        pass_band::levels_by_hand(state);
        filter.quality().set(q);
    };
    let parts = move |b: BandMode| {
        pass_band::levels_by_hand(state);
        filter.band_mode().set(b);
    };
    view! {
        <div class="pass-levels-head">
            <div class="layer-panel-title">"Levels"</div>
            <Show when=move || pass_band::levels_changed(state)>
                <button class="pass-reset" title="Put the levels and the quality back to the start values"
                    on:click=move |_| pass_band::reset_levels(state)
                >"Reset"</button>
            </Show>
        </div>
        <div style="display: flex; gap: 2px; padding: 0 6px 2px;">
            <button class=move || layer_opt_class(filter.quality().get() == FilterQuality::Fast)
                on:click=move |_| quality(FilterQuality::Fast)
                title="IIR band-split \u{2014} low latency, softer edges"
            >"Fast"</button>
            <button class=move || layer_opt_class(filter.quality().get() == FilterQuality::Spectral)
                on:click=move |_| quality(FilterQuality::Spectral)
                title="FFT spectral EQ \u{2014} sharp edges, higher latency"
            >"HQ"</button>
            <span style="width: 8px;"></span>
            <button class=move || layer_opt_class(filter.band_mode().get() == BandMode::ThreeBand)
                on:click=move |_| parts(BandMode::ThreeBand)
                title="3 levels: above the band, the band, below the band"
            >"3"</button>
            <button class=move || layer_opt_class(filter.band_mode().get() == BandMode::FourBand)
                on:click=move |_| parts(BandMode::FourBand)
                title="4 levels: also one for the band's harmonics"
            >"4"</button>
        </div>
        <LevelRow label="Above" part=3 value=Signal::derive(move || filter.db_above().get())
            set=Callback::new(move |db| filter.db_above().set(db))/>
        <Show when=move || filter.band_mode().get().has_harmonics()>
            <LevelRow label="Harm" part=2 value=Signal::derive(move || filter.db_harmonics().get())
                set=Callback::new(move |db| filter.db_harmonics().set(db))/>
        </Show>
        <LevelRow label="Band" part=1 value=Signal::derive(move || filter.db_selected().get())
            set=Callback::new(move |db| filter.db_selected().set(db))/>
        <LevelRow label="Below" part=0 value=Signal::derive(move || filter.db_below().get())
            set=Callback::new(move |db| filter.db_below().set(db))/>
    }
}

/// `part`: the part of the spectrum that the spectrogram tints while the
/// pointer is on the row (`FilterState::hovering_band`).
#[component]
fn LevelRow(
    label: &'static str,
    part: u8,
    value: Signal<f64>,
    set: Callback<f64>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let hovering = state.filter.hovering_band();
    view! {
        <div class="layer-panel-slider-row"
            on:mouseenter=move |_| hovering.set(Some(part))
            on:mouseleave=move |_| hovering.set(None)
        >
            <label>{label}</label>
            <input type="range" min="-60" max="6" step="1"
                aria-label=format!("{label}, level in dB")
                prop:value=move || value.get().to_string()
                on:input=move |ev| {
                    if let Ok(db) = event_target_value(&ev).parse::<f64>() {
                        pass_band::levels_by_hand(state);
                        set.run(db);
                    }
                }
            />
            <span>{move || format!("{:.0}", value.get())}</span>
        </div>
    }
}
