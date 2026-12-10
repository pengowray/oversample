//! A row with a slider and a typed field for a time expansion or pitch shift
//! factor, or the division of ZC (see `crate::factor` for how factors are stored and shown).

use crate::components::typed_number::TypedNumber;
use crate::factor;
use leptos::prelude::*;

/// Where the slider of a time expansion factor stops, from fastest to
/// slowest. The typed field takes every factor up to
/// `streaming_playback::TE_MAX_FACTOR` either way.
const TE_STOPS: &[f64] = &[
    -16.0, -10.0, -8.0, -5.0, -4.0, -3.0, -2.0, -1.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 7.0,
    8.0, 9.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 40.0,
];

/// Where the slider of a pitch shift factor stops, from highest to lowest
/// pitch.
pub(crate) const PITCH_STOPS: &[f64] = &[
    -16.0, -10.0, -8.0, -5.0, -4.0, -3.0, -2.0, -1.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 7.0,
    8.0, 9.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0,
];

/// Where the slider of the division of ZC stops: all that ZC can use.
const DIVISION_STOPS: &[f64] = &[
    2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0,
    19.0, 20.0, 21.0, 22.0, 23.0, 24.0, 25.0, 26.0, 27.0, 28.0, 29.0, 30.0, 31.0, 32.0,
];

/// What a factor changes. Everywhere in the app a time expansion factor is
/// written "×10", and a pitch shift factor and a division "÷10".
#[derive(Clone, Copy, PartialEq)]
pub enum FactorKind {
    Time,
    Pitch,
    /// The division of ZC.
    Division,
}

impl FactorKind {
    fn sign(self) -> &'static str {
        match self {
            Self::Time => "\u{00D7}",
            Self::Pitch | Self::Division => "\u{00F7}",
        }
    }

    /// A stored factor: "×10", "÷0.5".
    pub(crate) fn text(self, stored: f64) -> String {
        format!("{}{}", self.sign(), factor::text(stored))
    }

    fn stops(self) -> &'static [f64] {
        match self {
            Self::Time => TE_STOPS,
            Self::Pitch => PITCH_STOPS,
            Self::Division => DIVISION_STOPS,
        }
    }

    /// The nearest factor that can be used, for a stored factor that was typed.
    fn in_range(self, stored: f64) -> f64 {
        match self {
            Self::Time | Self::Pitch => {
                crate::audio::streaming_playback::te_factor_in_range(stored)
            }
            Self::Division => factor::zc_division(factor::shown(stored)),
        }
    }
}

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

/// The typed field of a factor: "× 10" or "÷ 0.25". It reads what is typed
/// with `factor::parse` ("0.125", "1/8" or "÷8") and keeps it in the range
/// `kind` can use. `FactorRow` and an annotation's Play with row use it.
#[component]
pub(crate) fn FactorField<F>(
    id: &'static str,
    #[prop(into)] title: Signal<&'static str>,
    /// The field's name for screen readers, where no `<label>` has `id`.
    #[prop(optional)]
    label: &'static str,
    kind: FactorKind,
    /// The stored factor.
    #[prop(into)]
    value: Signal<f64>,
    /// Called with the stored factor the user typed.
    set: F,
) -> impl IntoView
where
    F: Fn(f64) + Copy + 'static,
{
    let on_type = move |text: &str| {
        if let Some(stored) = factor::parse(text) {
            set(kind.in_range(stored));
        }
    };
    view! {
        <TypedNumber id=id title=title label=label sign=kind.sign()
            text=Signal::derive(move || factor::text(value.get()))
            set=on_type
        />
    }
}

#[component]
pub(crate) fn FactorRow<F>(
    /// Id of the typed field, which the label belongs to.
    id: &'static str,
    label: &'static str,
    /// What the factor does, in the label's and the fields' tooltips.
    title: &'static str,
    kind: FactorKind,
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
    let stops = kind.stops();
    let on_slide = move |ev: web_sys::Event| {
        let stop = event_target_value(&ev)
            .parse::<usize>()
            .ok()
            .and_then(|i| stops.get(i));
        if let Some(stop) = stop {
            set(*stop);
        }
    };
    view! {
        <div class="layer-panel-slider-row">
            <label for=id title=title>{label}</label>
            <input type="range" min="0" max=stops.len() - 1 step="1"
                title=title
                aria-label=label
                aria-valuetext=move || kind.text(value.get())
                prop:value=move || nearest_stop(stops, value.get()).to_string()
                on:input=on_slide
            />
            <FactorField id=id title=title kind=kind value=value set=set />
            {children.map(|c| c())}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_factor_has_the_sign_of_what_it_changes() {
        assert_eq!(FactorKind::Time.text(10.0), "\u{00D7}10");
        assert_eq!(FactorKind::Pitch.text(16.0), "\u{00F7}16");
        assert_eq!(FactorKind::Pitch.text(-2.0), "\u{00F7}0.5");
    }

    #[test]
    fn slider_stops_rise_and_include_1() {
        for stops in [TE_STOPS, PITCH_STOPS, DIVISION_STOPS] {
            assert!(stops
                .windows(2)
                .all(|w| factor::shown(w[0]) < factor::shown(w[1])));
            assert!(stops.contains(&1.0) || stops == DIVISION_STOPS);
            for (i, stop) in stops.iter().enumerate() {
                assert_eq!(nearest_stop(stops, *stop), i);
            }
        }
        assert_eq!(TE_STOPS[nearest_stop(TE_STOPS, 256.0)], 40.0);
        assert_eq!(TE_STOPS[nearest_stop(TE_STOPS, -256.0)], -16.0);
        assert_eq!(TE_STOPS[nearest_stop(TE_STOPS, 7.6)], 8.0);
    }

    #[test]
    fn a_typed_division_is_a_whole_number_that_the_slider_has() {
        let typed = |text| FactorKind::Division.in_range(factor::parse(text).unwrap());
        assert_eq!(typed("20"), 20.0);
        assert_eq!(typed("7.4"), 7.0);
        assert_eq!(typed("100"), 32.0);
        assert_eq!(typed("1"), 2.0);
        assert_eq!(typed("0.5"), 2.0);
        assert!(DIVISION_STOPS.iter().all(|s| FactorKind::Division.in_range(*s) == *s));
    }
}
