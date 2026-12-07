//! A row with a slider and a typed field for a frequency setting, in kHz.

use crate::components::fine_output::freeze_spectrogram;
use crate::components::typed_number::TypedNumber;
use crate::state::AppState;
use leptos::prelude::*;

/// kHz with up to two decimals and no trailing zeros: "8", "16.5", "-1.25".
fn khz_text(hz: f64) -> String {
    let text = format!("{:.2}", hz / 1000.0);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    // A value that rounds to 0 from below.
    if text == "-0" { "0" } else { text }.to_string()
}

/// Typed kHz as Hz. Takes the minus sign the app shows (U+2212) as well as
/// the one on the keyboard.
fn parse_khz(text: &str) -> Option<f64> {
    let text = text.trim().replace('\u{2212}', "-");
    let number = text
        .strip_suffix("kHz")
        .map_or(text.as_str(), |t| t.trim_end());
    number
        .parse::<f64>()
        .ok()
        .filter(|khz| khz.is_finite())
        .map(|khz| khz * 1000.0)
}

#[component]
pub(crate) fn KhzRow<F>(
    /// Id of the typed field, which the label belongs to.
    id: &'static str,
    #[prop(into)] label: Signal<&'static str>,
    /// Shown before the typed field: "±" for a distance either way.
    #[prop(optional)]
    sign: &'static str,
    /// What the setting does, in the tooltips.
    #[prop(into)]
    title: Signal<&'static str>,
    /// The slider's ends, in Hz. The typed field takes the same range.
    #[prop(into)]
    range: Signal<(f64, f64)>,
    /// The slider's step, in Hz.
    step: f64,
    /// The setting, in Hz.
    #[prop(into)]
    value: Signal<f64>,
    /// Called with the Hz the user picked.
    set: F,
    /// Called when the slider is double-clicked.
    #[prop(optional)]
    reset: Option<Callback<()>>,
    /// Buttons after the typed field.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView
where
    F: Fn(f64) + Copy + 'static,
{
    let state = expect_context::<AppState>();
    let put = move |hz: f64| {
        let (lo, hi) = range.get_untracked();
        let hz = hz.max(lo).min(hi.max(lo));
        if hz != value.get_untracked() {
            freeze_spectrogram(&state);
            set(hz);
        }
    };
    // The slider counts whole steps, so that 0 can be reached whatever its
    // ends are.
    let on_slide = move |ev: web_sys::Event| {
        if let Ok(steps) = event_target_value(&ev).parse::<f64>() {
            put(steps * step);
        }
    };
    let on_type = move |text: &str| {
        if let Some(hz) = parse_khz(text) {
            put(hz);
        }
    };
    view! {
        <div class="layer-panel-slider-row">
            <label for=id title=title>{label}</label>
            <input type="range" step="1"
                min=move || (range.get().0 / step).floor().to_string()
                max=move || (range.get().1 / step).ceil().to_string()
                title=title
                aria-label=label
                aria-valuetext=move || format!("{sign}{} kHz", khz_text(value.get()))
                // The range is read too: the browser limits the slider to its
                // old ends until the value is set again.
                prop:value=move || {
                    range.track();
                    (value.get() / step).round().to_string()
                }
                on:input=on_slide
                on:dblclick=move |_| if let Some(reset) = reset { reset.run(()) }
            />
            {(!sign.is_empty()).then(|| view! {
                <span class="typed-sign" aria-hidden="true">{sign}</span>
            })}
            <TypedNumber id=id title=title text=Signal::derive(move || khz_text(value.get())) set=on_type />
            <span class="khz-row-unit">"kHz"</span>
            {children.map(|c| c())}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn khz_is_shown_without_trailing_zeros() {
        assert_eq!(khz_text(8_000.0), "8");
        assert_eq!(khz_text(16_500.0), "16.5");
        assert_eq!(khz_text(-1_250.0), "-1.25");
        assert_eq!(khz_text(0.0), "0");
        assert_eq!(khz_text(-0.4), "0");
    }

    #[test]
    fn typed_khz() {
        assert_eq!(parse_khz(" 16.5 "), Some(16_500.0));
        assert_eq!(parse_khz("8 kHz"), Some(8_000.0));
        assert_eq!(parse_khz("\u{2212}2"), Some(-2_000.0));
        assert_eq!(parse_khz("+2"), Some(2_000.0));
        for bad in ["", "abc", "nan", "inf"] {
            assert_eq!(parse_khz(bad), None, "{bad:?}");
        }
    }
}
