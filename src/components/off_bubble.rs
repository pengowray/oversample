//! The small bubble that says why a control is off (`crate::off`), after a tap
//! or a key. Those show no tooltip. `off::explain` shows other text in it. It sits beside the control, over menus,
//! sheets and windows, and goes after a few seconds or at the next press.

use crate::components::popup::{compute_placement, Align, Side};
use crate::off::Bubble;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::sleep_ms;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

/// How long the bubble stays: long enough to read its text, at about 200 words
/// a minute, and at least 4 s.
fn shown_ms(text: &str) -> i32 {
    (text.chars().count() as i32 * 55).max(4000)
}

#[component]
pub fn OffBubble() -> impl IntoView {
    let state = expect_context::<AppState>();
    let bubble = state.status.off_bubble();
    let panel = NodeRef::<leptos::html::Div>::new();
    // Left and top, once the text's size is known.
    let place: RwSignal<Option<(f64, f64)>> = RwSignal::new(None);

    // Beside the control, placed once the new text is in the page.
    Effect::new(move |_| {
        place.set(None);
        let Some(Bubble { anchor, .. }) = bubble.get() else {
            return;
        };
        request_animation_frame(move || {
            // Gone again before this frame.
            if bubble.try_with_untracked(Option::is_some) != Some(true) {
                return;
            }
            let Some(Some(el)) = panel.try_get_untracked() else {
                return;
            };
            let Some(win) = web_sys::window() else {
                return;
            };
            let size = |v: Result<JsValue, JsValue>| v.ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
            let view = (size(win.inner_width()), size(win.inner_height()));
            let rect = el.get_bounding_client_rect();
            // Towards the middle of the window, where a finger on a top or
            // bottom bar does not cover it.
            let side = if anchor.1 + anchor.3 > view.1 {
                Side::Above
            } else {
                Side::Below
            };
            let p = compute_placement(
                anchor,
                (rect.width(), rect.height()),
                view,
                side,
                Align::Start,
                6.0,
                8.0,
            );
            place.set(Some((p.left, p.top)));
        });
    });

    // Goes after a while, unless another one is shown by then.
    let count = StoredValue::new(0u32);
    Effect::new(move |_| {
        let Some(ms) = bubble.with(|b| b.as_ref().map(|b| shown_ms(&b.text))) else {
            return;
        };
        count.update_value(|n| *n += 1);
        let mine = count.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            sleep_ms(ms).await;
            if count.try_get_value() == Some(mine) {
                bubble.set(None);
            }
        });
    });

    // Every press, before the press's own handlers (capture phase, so that a
    // handler that stops the event does not hide it): the bubble goes, an open
    // menu closes if the press is outside it, and `off` notes whether a finger
    // pressed. For the life of the app.
    let on_press = Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |ev| {
        crate::off::note_press(&ev);
        crate::components::layer_panel::press_outside_closes(&state, &ev);
        if bubble.with_untracked(Option::is_some) {
            bubble.set(None);
        }
    });
    let _ = window().add_event_listener_with_callback_and_bool(
        "pointerdown",
        on_press.as_ref().unchecked_ref(),
        true,
    );
    on_press.forget();

    view! {
        // Always in the page: a screen reader reads out text put into a
        // `status` element that is already there.
        <div
            node_ref=panel
            class="off-bubble"
            class:shown=move || place.get().is_some()
            role="status"
            style=move || {
                let (left, top) = place.get().unwrap_or((0.0, 0.0));
                format!("left: {left}px; top: {top}px;")
            }
        >
            {move || bubble.get().map(|b| b.text)}
        </div>
    }
}
