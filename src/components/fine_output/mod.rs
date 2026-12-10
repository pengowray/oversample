//! "Fine output adjustment": a section of the HET, TE, PS and ZC settings
//! panels (mode_button.rs). It draws the recording's band on the left, the
//! range heard on the right, and a ribbon joining them, and lets the heard
//! range be dragged by its handles.
//!
//! It replaced the Hear bar's OUT button and its "Output range" popup
//! (2026-11-20, the owner's request: no divide-factor buttons, labels on the
//! handles, Snap "Free" by default).
//!
//! How each mode moves a frequency:
//!   TE, ZC   heard = recording ÷ factor
//!   PS       heard = recording ÷ factor + offset   (`ps_offset_hz`)
//!   HET      heard = |recording − carrier|, low-passed at the LP cutoff. With
//!            several carriers every carrier's band lands on 0 to the cutoff.
//!   Comb     each band of the recording is moved down by a different amount
//!            (`CombBands`).
//! The pitch shift and time expansion added to a mode (`crate::after_mode`)
//! then multiply every heard frequency. The diagrams' handles are drawn where
//! the sound is heard, and a drag is divided by that before it is turned into
//! the mode's own settings.

mod comb;
mod diagram;
mod divide;
pub(crate) use divide::offset_text;
mod het;
mod preview;
mod test_sounds;

use crate::components::icons::Icon;
use crate::components::mode_button::ssb_bands;
use crate::state::store_fields::*;
use crate::state::{AppState, PlaybackMode};
use leptos::prelude::*;

pub(crate) use preview::freeze_spectrogram;

/// The smallest step between bands of the comb that are heard at different
/// pitches.
pub(crate) const COMB_MIN_STEP_HZ: f64 = 500.0;

/// The section: a heading that opens and closes it, and the diagram of the
/// mode that is playing.
#[component]
pub fn FineOutputSection(mode: PlaybackMode) -> impl IntoView {
    let state = expect_context::<AppState>();
    let open = move || state.viewmode.fine_output_open().get();
    // Whether the comb is in use, and not its bands: dragging the HFR band
    // must not rebuild the section.
    let comb = Memo::new(move |_| mode == PlaybackMode::Heterodyne && ssb_bands(state).is_some());
    let section = NodeRef::<leptos::html::Div>::new();
    let toggle = move |_| {
        state.viewmode.fine_output_open().update(|v| *v = !*v);
        // Read now: the popup, and `section` with it, can be gone by the next
        // frame.
        let opened = state.viewmode.fine_output_open().get_untracked();
        let Some(el) = section.get_untracked().filter(|_| opened) else {
            return;
        };
        // On a phone the popup is often too low for the diagram, which would
        // be out of sight until the popup is scrolled.
        request_animation_frame(move || {
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Nearest);
            el.scroll_into_view_with_scroll_into_view_options(&options);
        });
    };
    view! {
        <div class="fine-out" node_ref=section>
            <button class="fine-out-head"
                class:open=open
                aria-expanded=move || open().to_string()
                on:click=toggle
            >
                <Icon kind=Icon::ChevronRight />
                "Fine output adjustment"
            </button>
            <Show when=open>
                {move || if comb.get() {
                    view! { <comb::CombDiagram/> }.into_any()
                } else if mode == PlaybackMode::Heterodyne {
                    view! { <het::HetDiagram/> }.into_any()
                } else {
                    view! { <divide::DivideDiagram mode/> }.into_any()
                }}
            </Show>
        </div>
    }
}
