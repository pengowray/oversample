//! The Voice tab's settings: the "Voice of" menu, which sets all of them, and
//! a field for each (`crate::voice::settings`).

use super::voice_panel::hz_value;
use crate::components::popup::{Align, PopupPanel, Side};
use crate::components::typed_number::TypedNumber;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::{VoicePreset, VoiceSettings};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, KeyboardEvent};

/// The number in a typed text, without its unit and the commas between
/// thousands.
fn typed(text: &str, unit: &str) -> Option<f32> {
    let text = text.trim();
    let number = text.strip_suffix(unit).unwrap_or(text).trim_end();
    let number = number.replace(',', "");
    number.parse().ok().filter(|x: &f32| x.is_finite())
}

/// Up to `places` decimals and no trailing zeros: "5.5", "0.05", "8".
fn short(x: f32, places: usize) -> String {
    let text = format!("{x:.places$}");
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => text,
    }
}

pub(super) fn khz_text(hz: f32) -> String {
    short(hz / 1000.0, 2)
}

pub(super) fn secs_text(secs: f32) -> String {
    short(secs, 2)
}

/// "500 to 10,000 Hz"
pub(super) fn pitch_text(s: VoiceSettings) -> String {
    let (lo, hi) = s.pitch_hz;
    format!("{} to {}\u{a0}Hz", hz_value(lo), hz_value(hi))
}

/// Moves the focus to the option before or after the one that has it.
fn step_focus(menu: &Element, by: i32) {
    let Ok(options) = menu.query_selector_all("[role=option]") else {
        return;
    };
    let count = options.length() as i32;
    let focused = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.active_element());
    let at = (0..count).find(|i| {
        let option = options.get(*i as u32);
        option.as_ref() == focused.as_ref().map(|f| f.as_ref())
    });
    let to = at.map_or(0, |i| (i + by).clamp(0, count - 1));
    if let Some(option) = options.get(to as u32) {
        if let Ok(option) = option.dyn_into::<HtmlElement>() {
            let _ = option.focus();
        }
    }
}

/// "Voice of": a button with the preset's name, and the list of presets with
/// their pitch ranges. The list is wider than the sidebar, so it is a popup
/// over the page.
#[component]
fn PresetMenu() -> impl IntoView {
    let state = expect_context::<AppState>();
    let settings = move || state.voice.settings().get();
    let open = RwSignal::new(false);
    let anchor = NodeRef::<leptos::html::Div>::new();
    let focus_button = move || {
        let button = anchor
            .get_untracked()
            .and_then(|a| a.query_selector("button").ok().flatten())
            .and_then(|b| b.dyn_into::<HtmlElement>().ok());
        if let Some(button) = button {
            let _ = button.focus();
        }
    };
    let outside = window_event_listener(leptos::ev::pointerdown, move |ev| {
        if open.try_get_untracked() != Some(true) {
            return;
        }
        let inside = ev
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .and_then(|el| el.closest(".voice-of-menu, .voice-of-btn").ok().flatten())
            .is_some();
        if !inside {
            open.try_set(false);
        }
    });
    on_cleanup(move || outside.remove());
    // The keys of a native menu.
    let on_key = move |ev: KeyboardEvent| {
        let by = match ev.key().as_str() {
            "Escape" | "Tab" if open.get_untracked() => {
                open.set(false);
                focus_button();
                0
            }
            "ArrowDown" => 1,
            "ArrowUp" => -1,
            _ => return,
        };
        ev.prevent_default();
        ev.stop_propagation();
        if by == 0 {
            return;
        }
        if !open.get_untracked() {
            open.set(true);
            return;
        }
        let menu = ev
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .and_then(|el| el.closest(".voice-of-menu").ok().flatten());
        if let Some(menu) = menu {
            step_focus(&menu, by);
        }
    };
    // The list is at the end of the page, far from the button in the tab
    // order, and hidden until it has been placed, one frame after it opens.
    Effect::new(move |_| {
        if !open.get() {
            return;
        }
        wasm_bindgen_futures::spawn_local(async {
            crate::web_util::sleep_ms(50).await;
            let menu = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.query_selector(".voice-of-menu").ok().flatten());
            let Some(menu) = menu else { return };
            let option = menu
                .query_selector("[aria-selected=true]")
                .ok()
                .flatten()
                .or_else(|| menu.query_selector("[role=option]").ok().flatten())
                .and_then(|o| o.dyn_into::<HtmlElement>().ok());
            if let Some(option) = option {
                let _ = option.focus();
            }
        });
    });
    let option = move |preset: VoicePreset| {
        let sel = move || settings().preset() == Some(preset);
        let name = match preset.examples() {
            Some(examples) => format!("{} ({examples})", preset.name()),
            None => preset.name().to_string(),
        };
        view! {
            <button
                class="layer-panel-opt voice-of-opt"
                class:sel=sel
                role="option"
                aria-selected=move || sel().to_string()
                on:click=move |_| {
                    state.voice.settings().set(preset.settings());
                    open.set(false);
                    focus_button();
                }
            >
                <span>{name}</span>
                <span class="voice-of-range">{pitch_text(preset.settings())}</span>
            </button>
        }
    };
    let group = move |title: &'static str, presets: &'static [VoicePreset]| {
        view! {
            <div class="layer-panel-title">{title}</div>
            <div role="group" aria-label=title>
                {presets.iter().map(|p| option(*p)).collect_view()}
            </div>
        }
    };
    view! {
        <span id="voice-of-label" class="setting-label">"Voice of"</span>
        <div node_ref=anchor>
            <button
                id="voice-of"
                class="setting-select voice-select voice-of-btn"
                aria-haspopup="listbox"
                aria-expanded=move || open.get().to_string()
                aria-labelledby="voice-of-label voice-of"
                on:click=move |_| open.update(|o| *o = !*o)
                on:keydown=on_key
            >
                <span class="voice-of-name">{move || settings().name()}</span>
                <span class="voice-of-caret" aria-hidden="true"></span>
            </button>
        </div>
        <PopupPanel
            is_open=Signal::derive(move || open.get())
            anchor=anchor
            preferred_side=Side::Below
            preferred_align=Align::End
            class="layer-panel voice-of-menu"
        >
            <div role="listbox" aria-labelledby="voice-of-label" on:keydown=on_key>
                {group("People", &VoicePreset::PEOPLE)}
                {group("Animals", &VoicePreset::ANIMALS)}
            </div>
        </PopupPanel>
    }
}

/// The menu and the fields under it.
#[component]
pub(super) fn VoiceSettingRows() -> impl IntoView {
    let state = expect_context::<AppState>();
    let settings = move || state.voice.settings().get();
    let change = move |new: Option<VoiceSettings>| {
        // A press on a field that ends without a change measures nothing again.
        if let Some(new) = new.filter(|n| *n != state.voice.settings().get_untracked()) {
            state.voice.settings().set(new);
        }
    };
    let now = move || state.voice.settings().get_untracked();
    let formants_on = Memo::new(move |_| settings().formants_up_to_hz.is_some());
    view! {
        <PresetMenu />
        <div class="voice-setting-row">
            <span>"Pitch"</span>
            <TypedNumber
                id="voice-pitch-min"
                title="Lowest pitch to look for"
                label="Lowest pitch in Hz"
                text=Signal::derive(move || hz_value(settings().pitch_hz.0))
                set=move |t: &str| change(typed(t, "Hz").map(|x| now().with_pitch_min(x.round())))
            />
            <span class="voice-setting-to">"to"</span>
            <TypedNumber
                id="voice-pitch-max"
                title=Signal::derive(move || if formants_on.get() {
                    "Highest pitch to look for. It can't be above \"Formants up to\"."
                } else {
                    "Highest pitch to look for"
                })
                label="Highest pitch in Hz"
                text=Signal::derive(move || hz_value(settings().pitch_hz.1))
                set=move |t: &str| change(typed(t, "Hz").map(|x| now().with_pitch_max(x.round())))
            />
            <span class="voice-setting-unit">"Hz"</span>
        </div>
        <Show when=move || formants_on.get()>
            <div class="voice-setting-row">
                <label for="voice-formants">"Formants up to"</label>
                <TypedNumber
                    id="voice-formants"
                    title="Highest frequency to look for formants. It can't be below the highest pitch."
                    text=Signal::derive(move || {
                        settings().formants_up_to_hz.map_or(String::new(), khz_text)
                    })
                    set=move |t: &str| change(
                        typed(t, "kHz").map(|x| now().with_formants_up_to((x * 1000.0).round())),
                    )
                />
                <span class="voice-setting-unit">"kHz"</span>
            </div>
        </Show>
        <div class="voice-setting-row">
            <label for="voice-pause">"Shortest pause"</label>
            <TypedNumber
                id="voice-pause"
                title="Shorter gaps are not counted as pauses"
                text=Signal::derive(move || secs_text(settings().min_pause_s))
                set=move |t: &str| change(
                    typed(t, "s").map(|x| now().with_min_pause((x * 100.0).round() / 100.0)),
                )
            />
            <span class="voice-setting-unit">"s"</span>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_numbers_and_their_text() {
        assert_eq!(typed("10,000", "Hz"), Some(10_000.0));
        assert_eq!(typed(" 5.5 kHz ", "kHz"), Some(5.5));
        assert_eq!(typed("nan", "Hz"), None);
        assert_eq!(typed("high", "Hz"), None);
        assert_eq!(khz_text(5500.0), "5.5");
        assert_eq!(khz_text(22_000.0), "22");
        assert_eq!(khz_text(2750.0), "2.75");
        assert_eq!(secs_text(0.05), "0.05");
        assert_eq!(secs_text(0.3), "0.3");
        // The fields give back the preset they show.
        for p in VoicePreset::PEOPLE.into_iter().chain(VoicePreset::ANIMALS) {
            let s = p.settings();
            let up_to = s
                .formants_up_to_hz
                .map(|f| (typed(&khz_text(f), "kHz").unwrap() * 1000.0).round());
            assert_eq!(up_to, s.formants_up_to_hz, "{p:?}");
            let pause = typed(&secs_text(s.min_pause_s), "s").unwrap();
            assert_eq!(
                s.with_min_pause((pause * 100.0).round() / 100.0),
                s,
                "{p:?}"
            );
        }
    }
}
