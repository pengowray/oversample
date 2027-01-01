//! The line under a list of species that the app or a model named from the sound.

use leptos::prelude::*;

pub const MAY_BE_INACCURATE: &str = "Species identification may be inaccurate";

pub fn accuracy_note() -> impl IntoView {
    view! { <div class="accuracy-note">{MAY_BE_INACCURATE}</div> }
}
