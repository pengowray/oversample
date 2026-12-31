//! What the Abstract view has besides its picture (`crate::abstract_view`): the
//! model and the making of the pictures while the view is open, what it says
//! over the picture, and its settings in the View menu.

use super::pip::drawing_parts::part_row;
use crate::abstract_view::{self, Hears, Made, Maker, Note, PARTS};
use crate::classifier::moments::Status;
use crate::pip::focus::{view_scales, Bands};
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::next_frame;
use leptos::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// The most time in each frame for making pictures, ms.
const MAKING_MS: f64 = 8.0;

/// How long the reading goes on before the view says so, ms: scrolling a little
/// is read sooner.
const QUIET_MS: f64 = 600.0;

/// In the page while the Abstract view is open, over its picture.
#[component]
pub fn AbstractStage() -> impl IntoView {
    let state = expect_context::<AppState>();
    let note = RwSignal::new(Note::Nothing);
    let reading_since = Cell::new(None);
    let status = crate::components::line_model::run(state, move || {
        let (next, new) = abstract_view::wanted(state);
        let now = crate::canvas::tile_work::now_ms();
        let since = matches!(new, Note::Read(_)).then(|| reading_since.get().unwrap_or(now));
        reading_since.set(since);
        let new = if since.is_some_and(|s| now - s < QUIET_MS) {
            Note::Nothing
        } else {
            new
        };
        if note.try_get_untracked().is_some_and(|old| old != new) {
            note.set(new);
        }
        next
    });
    let gone = Rc::new(Cell::new(false));
    let flag = StoredValue::new_local(gone.clone());
    on_cleanup(move || {
        flag.try_with_value(|f| f.set(true));
    });
    leptos::task::spawn_local(async move {
        let now_ms = crate::canvas::tile_work::now_ms;
        let mut maker = Maker::new();
        while !gone.get() {
            next_frame().await;
            let start = now_ms();
            let mut made = false;
            while now_ms() - start < MAKING_MS && !gone.get() {
                match maker.make(state).await {
                    Made::Nothing => break,
                    Made::Slice => {}
                    Made::Picture => made = true,
                }
            }
            if made && !gone.get() {
                let redraw = state.viewmode.tile_ready_signal();
                redraw.update(|n| *n = n.wrapping_add(1));
            }
        }
    });
    let card = move || {
        let why = "The Abstract view needs an AI model";
        crate::components::line_model::missing(state, status, why)
            .map(|v| view! { <div class="abstract-card">{v}</div> })
    };
    let text = move || match (status.get(), note.get()) {
        (Status::NeedsDownload | Status::Failed(_), _) => None,
        (_, Note::ZoomIn) => Some("Zoom in to see the Abstract view".to_string()),
        (Status::Loading, _) => Some("Loading BirdNET+ V3.0\u{2026}".to_string()),
        (Status::Ready, Note::Read(percent)) => {
            Some(format!("Analysing the sound\u{2026} {percent}%"))
        }
        (Status::Ready, Note::Nothing) => None,
    };
    view! {
        {card}
        {move || text().map(|t| view! { <div class="abstract-note" role="status">{t}</div> })}
    }
}

/// The view's settings in the View menu.
#[component]
pub fn AbstractSettings() -> impl IntoView {
    let state = expect_context::<AppState>();
    let off = state.viewmode.abstract_off();
    let hears = state.viewmode.abstract_hears();
    let in_view = move || {
        state.library.current_index().track();
        state.timeline.active().track();
        let (lo, hi) = Bands::tracked(state).axis;
        let top = if state.live_view_shown() {
            Some(crate::canvas::live_waterfall::max_freq())
        } else {
            view_scales(state).map(|(_, top)| top)
        };
        Some((lo.unwrap_or(0.0), hi.or(top)?))
    };
    let label = move |h: Hears| match (h, in_view()) {
        (Hears::Auto, Some((lo, hi))) => format!("Auto ({})", h.limit(lo, hi)),
        (Hears::Auto, None) => "Auto".to_string(),
        (h, _) => h.limit(0.0, 0.0).to_string(),
    };
    view! {
        <hr />
        <div class="layer-panel-title">"Show"</div>
        {PARTS.map(|part| part_row(part, "switch", false, false.into(), off.into(), move |new| {
            off.set(new);
            settings::set_raw(keys::ABSTRACT_OFF, &new.text());
        })).collect_view()}
        <hr />
        <div class="layer-panel-title">"BirdNET+ hears up to"</div>
        <div class="psd-btn-group abstract-hears" role="group" aria-label="BirdNET+ hears up to">
            {Hears::ALL.map(|h| view! {
                <button
                    class=move || if hears.get() == h { "psd-btn psd-btn-active" } else { "psd-btn" }
                    aria-pressed=move || (hears.get() == h).to_string()
                    title=match h {
                        Hears::Auto => "150 kHz when more than half of the frequencies in view are above 15 kHz",
                        Hears::Low => "For birds, insects, frogs and voices",
                        Hears::High => "For bats. BirdNET+ V3.0 gets the sound 10 times slower.",
                    }
                    on:click=move |_| {
                        hears.set(h);
                        settings::set_raw(keys::ABSTRACT_HEARS, h.key());
                    }
                >{move || label(h)}</button>
            }).collect_view()}
        </div>
    }
}
