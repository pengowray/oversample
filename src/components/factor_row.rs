//! A row with a slider and a typed field for a time expansion or pitch shift
//! factor (see `crate::factor` for how factors are stored and shown).

use crate::factor;
use leptos::prelude::*;

/// Where the slider of a time expansion factor stops, from fastest to
/// slowest. The typed field takes every factor up to
/// `streaming_playback::TE_MAX_FACTOR` either way.
pub(crate) const TE_STOPS: &[f64] = &[
    -16.0, -10.0, -8.0, -5.0, -4.0, -3.0, -2.0, -1.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 7.0,
    8.0, 9.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 40.0,
];

/// Where the slider of a pitch shift factor stops, from highest to lowest
/// pitch.
pub(crate) const PITCH_STOPS: &[f64] = &[
    -16.0, -10.0, -8.0, -5.0, -4.0, -3.0, -2.0, -1.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 7.0,
    8.0, 9.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0,
];

/// The stop nearest to `stored`, by ratio.
fn nearest_stop(stops: &[f64], stored: f64) -> usize {
    let target = factor::shown(stored).ln();
    let distance = |stop: &f64| (factor::shown(*stop).ln() - target).abs();
    stops
        .iter()
        .enumerate()
        .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))
        .map_or(0, |(i, _)| i)
}

#[component]
pub(crate) fn FactorRow<F>(
    /// Id of the typed field, which the label belongs to.
    id: &'static str,
    label: &'static str,
    /// What the factor does, in the label's and the fields' tooltips.
    title: &'static str,
    /// Stored factors, in the slider's order.
    stops: &'static [f64],
    /// The stored factor.
    #[prop(into)]
    value: Signal<f64>,
    /// Called with the stored factor the user picked.
    set: F,
    /// Buttons after the typed field.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView
where
    F: Fn(f64) + Copy + 'static,
{
    use crate::audio::streaming_playback::te_factor_in_range;
    let on_slide = move |ev: web_sys::Event| {
        let stop = event_target_value(&ev)
            .parse::<usize>()
            .ok()
            .and_then(|i| stops.get(i));
        if let Some(stop) = stop {
            set(*stop);
        }
    };
    let on_type = move |ev: web_sys::Event| {
        if let Some(stored) = factor::parse(&event_target_value(&ev)) {
            set(te_factor_in_range(stored));
        }
        // `prop:value` does not update when the factor stays the same, so
        // text that was limited or not understood would stay on screen.
        event_target::<web_sys::HtmlInputElement>(&ev)
            .set_value(&factor::text(value.get_untracked()));
    };
    view! {
        <div class="layer-panel-slider-row">
            <label for=id title=title>{label}</label>
            <input type="range" min="0" max=stops.len() - 1 step="1"
                title=title
                aria-label=label
                aria-valuetext=move || factor::text(value.get())
                prop:value=move || nearest_stop(stops, value.get()).to_string()
                on:input=on_slide
            />
            <input type="text" id=id class="factor-input"
                title=title
                inputmode="decimal"
                prop:value=move || factor::text(value.get())
                on:change=on_type
                on:focus=move |ev: web_sys::FocusEvent| {
                    event_target::<web_sys::HtmlInputElement>(&ev).select();
                }
            />
            {children.map(|c| c())}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_stops_rise_and_include_1() {
        for stops in [TE_STOPS, PITCH_STOPS] {
            assert!(stops
                .windows(2)
                .all(|w| factor::shown(w[0]) < factor::shown(w[1])));
            assert!(stops.contains(&1.0));
            for (i, stop) in stops.iter().enumerate() {
                assert_eq!(nearest_stop(stops, *stop), i);
            }
        }
        assert_eq!(TE_STOPS[nearest_stop(TE_STOPS, 256.0)], 40.0);
        assert_eq!(TE_STOPS[nearest_stop(TE_STOPS, -256.0)], -16.0);
        assert_eq!(TE_STOPS[nearest_stop(TE_STOPS, 7.6)], 8.0);
    }
}
