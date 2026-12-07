// "Playhead position": Left, Centre or Right. In the Play button's menu and
// in Settings > Playback.

use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::{AppState, PlayheadPosition};
use leptos::prelude::*;

#[component]
pub fn PlayheadPositionButtons() -> impl IntoView {
    let state = expect_context::<AppState>();
    view! {
        <div class="playhead-position" role="group" aria-label="Playhead position">
            {PlayheadPosition::ALL.into_iter().map(|p| view! {
                <button
                    class="peak-src-btn"
                    class:sel=move || state.view.playhead_position().get() == p
                    aria-pressed=move || (state.view.playhead_position().get() == p).to_string()
                    on:click=move |_| {
                        state.view.playhead_position().set(p);
                        settings::set_raw(keys::PLAYHEAD_POSITION, p.key());
                    }
                >{p.label()}</button>
            }).collect_view()}
        </div>
    }
}
