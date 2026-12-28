//! The marks (`crate::marks`) as numbered flags: a thin line over a view, with the
//! number at its top. A press on the number goes to the mark.

use crate::components::playhead::x_in_view;
use crate::marks;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use web_sys::{MouseEvent, PointerEvent};

/// The flags over a view with the main view's time axis. Mounted beside each `Playhead`.
/// `numbers`: with the numbers, which only the view itself has, not a strip under it.
#[component]
pub fn MarkFlags(#[prop(default = true)] numbers: bool) -> impl IntoView {
    let state = expect_context::<AppState>();
    let place = move |time: f64| {
        move || {
            let x = x_in_view(state, time, 0.0);
            let width = state.viewmode.spectrogram_canvas_width().get();
            let shown = (0.0..=width).contains(&x);
            format!(
                "transform: translateX({x:.1}px);{}",
                if shown { "" } else { " display: none;" }
            )
        }
    };
    view! { <Flags numbers=numbers place=place/> }
}

/// The flags on the overview. `share`: how far across it a time is, from 0 to 1. Tracked.
#[component]
pub fn OverviewFlags(
    share: impl Fn(f64) -> Option<f64> + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let place = move |time: f64| {
        move || match share(time).filter(|s| (0.0..=1.0).contains(s)) {
            Some(s) => format!("left: {:.3}%;", s * 100.0),
            None => "display: none;".to_string(),
        }
    };
    view! { <Flags numbers=true place=place/> }
}

#[component]
fn Flags<P, S>(numbers: bool, place: P) -> impl IntoView
where
    P: Fn(f64) -> S + Copy + Send + Sync + 'static,
    S: Fn() -> String + Send + Sync + 'static,
{
    let state = expect_context::<AppState>();
    move || {
        if state.viewmode.clean_view().get() {
            return None;
        }
        let marks = state.viewmode.bookmarks().get();
        let flags = marks.into_iter().enumerate().map(|(i, mark)| {
            let time = mark.time;
            let name = format!(
                "Go to mark {} at {}",
                i + 1,
                crate::format_time::format_time_display(time, 2)
            );
            view! {
                <div class="mark-flag" style=place(time)>
                    {numbers.then(|| view! {
                        <button
                            class="mark-flag-number"
                            title=name.clone()
                            aria-label=name
                            on:pointerdown=|ev: PointerEvent| ev.stop_propagation()
                            on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
                            on:mousedown=|ev: MouseEvent| ev.stop_propagation()
                            on:click=move |ev: MouseEvent| {
                                ev.stop_propagation();
                                marks::go_to(&state, time);
                            }
                        >
                            {i + 1}
                        </button>
                    })}
                </div>
            }
        });
        Some(flags.collect_view())
    }
}
