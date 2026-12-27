//! "Follow formants" in the PASS menu: which of F1 to F4 the filter follows,
//! and how (`crate::formant_pass`).

use crate::canvas::voice_marks::formant_colors;
use crate::components::layer_panel::layer_opt_class;
use crate::components::off_button::OffButton;
use crate::dsp::formant_follow::{FormantGaps, WIDTH_HZ};
use crate::dsp::voice::VoiceOfPart;
use crate::formant_pass::{self, NAMES};
use crate::measure::{ahead, StripWanted};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::{open_sound, view_secs, LONGEST_VIEW_S};
use leptos::prelude::*;

const GAPS: [(FormantGaps, &str, &str); 3] = [
    (
        FormantGaps::Hold,
        "Last band",
        "Keep the filter at the last formants for up to 5 seconds, then silence",
    ),
    (FormantGaps::Mute, "Silence", "Play nothing in gaps"),
    (
        FormantGaps::All,
        "All sound",
        "Play gaps without the filter",
    ),
];

#[component]
pub fn FormantRows() -> impl IntoView {
    let state = expect_context::<AppState>();
    let following = Memo::new(move |_| formant_pass::following(state));
    let off = Signal::derive(move || crate::off::follow_formants(state));
    let pass = state.filter.formants();
    let buttons = (0..NAMES.len())
        .map(|k| {
            view! {
                <OffButton
                    class=Signal::derive(move || {
                        let on = following.get() && pass.get().picks[k];
                        format!("{} formant-pick", layer_opt_class(on))
                    })
                    title=format!("Play only {} and the other formants chosen here", NAMES[k])
                    off=off
                    on_press=Callback::new(move |_| formant_pass::toggle(state, k))
                >
                    <span class="formant-swatch" style=format!("background: {}", formant_colors()[k])></span>
                    {NAMES[k]}
                </OffButton>
            }
        })
        .collect_view();
    view! {
        <div class="layer-panel-title">"Follow formants"</div>
        <div class="formant-picks" role="group" aria-label="Follow formants">{buttons}</div>
        <Show when=move || following.get() && off.get().is_none()>
            <NoneInView/>
        </Show>
        <Show when=move || following.get()>
            <div class="layer-panel-slider-row">
                <label for="formant-width">"Width"</label>
                <input
                    id="formant-width"
                    type="range"
                    min=WIDTH_HZ.0
                    max=WIDTH_HZ.1
                    step="50"
                    title="Width of the band around each formant"
                    prop:value=move || pass.get().width_hz.to_string()
                    on:input=move |ev| {
                        if let Ok(hz) = event_target_value(&ev).parse::<f64>() {
                            pass.update(|p| p.width_hz = hz.clamp(WIDTH_HZ.0, WIDTH_HZ.1));
                        }
                    }
                />
                <span>{move || format!("{:.0}\u{a0}Hz", pass.get().width_hz)}</span>
            </div>
            <div class="formant-gaps" role="group" aria-label="Gaps">
                <span class="formant-gaps-label" title="Longer than 0.15 seconds. In shorter gaps the filter moves evenly to the next formants.">
                    "Gaps"
                </span>
                {GAPS
                    .into_iter()
                    .map(|(gaps, name, title)| {
                        view! {
                            <button
                                class=move || layer_opt_class(pass.get().gaps == gaps)
                                aria-pressed=move || (pass.get().gaps == gaps).to_string()
                                title=title
                                on:click=move |_| pass.update(|p| p.gaps = gaps)
                            >
                                {name}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
        </Show>
    }
}

/// Says so when the part in view has none of the chosen formants, because the
/// filter then plays little or nothing there.
#[component]
fn NoneInView() -> impl IntoView {
    let state = expect_context::<AppState>();
    let sound = Memo::new(move |_| open_sound(state));
    let measured = ahead::<VoiceOfPart>(state, move || {
        let sound = sound.get()?;
        let (from, to) = view_secs(state).filter(|(from, to)| to - from <= LONGEST_VIEW_S)?;
        Some(StripWanted {
            view: (sound.sample(from), sound.sample(to)),
            sound,
            settings: state.voice.settings().get().of_pieces(),
            before: 0,
            ahead: 0,
        })
    });
    let none = Memo::new(move |_| {
        let Some((from, to)) = view_secs(state) else {
            return false;
        };
        let picks = state.filter.formants().get().picks;
        !measured.measuring.get()
            && measured.pieces.with(|pieces| {
                !pieces.is_empty()
                    && !pieces
                        .iter()
                        .flat_map(|(_, p)| p.frames())
                        .filter(|f| (from..to).contains(&f.time_s))
                        .any(|f| (0..f.formants.len()).any(|k| picks.get(k) == Some(&true)))
            })
    });
    view! {
        <Show when=move || none.get()>
            <div class="formant-none">
                {move || {
                    let picks = state.filter.formants().get().picks;
                    format!("No {} found in view.", formant_pass::picks_text(picks))
                }}
            </div>
        </Show>
    }
}
