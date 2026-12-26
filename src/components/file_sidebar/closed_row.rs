//! The row of a closed file that Undo can still bring back (`crate::closing`).

use crate::closing::{pointed_at, press_undo};
use crate::state::AppState;
use leptos::prelude::*;
use web_sys::{MouseEvent, PointerEvent};

/// `height`: the height in px of the row that the file had, so that the rows under it
/// don't move.
pub(super) fn closed_row(state: AppState, file_id: u64, name: &str, height: f64) -> impl IntoView {
    let text = format!("Closed {name}");
    view! {
        <div
            class="file-closed"
            data-closing=file_id.to_string()
            style=format!("min-height: {height}px")
            on:pointermove=move |ev: PointerEvent| {
                if ev.pointer_type() == "mouse" {
                    pointed_at(file_id);
                }
            }
        >
            <span class="file-closed-name" title=text.clone()>{text.clone()}</span>
            <button
                class="setting-btn"
                aria-label=format!("Undo closing {name}")
                on:click=move |ev: MouseEvent| {
                    ev.stop_propagation();
                    press_undo(state, file_id, &ev);
                }
            >
                "Undo"
            </button>
        </div>
    }
}
