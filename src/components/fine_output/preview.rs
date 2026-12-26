//! The spectrogram while a setting of the playback mode is changed: XForm on
//! during a drag in a diagram, and the last picture kept on screen until the
//! new one is drawn.

use crate::canvas::tile_cache;
use crate::state::store_fields::*;
use crate::state::{AppState, MainView};
use leptos::prelude::*;
use std::cell::Cell;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

/// How long XForm stays on after a drag that turned it on.
const PREVIEW_HOLD_MS: i32 = 1500;

thread_local! {
    /// (this section turned XForm on, number of the latest drag).
    static PREVIEW: Cell<(bool, u32)> = const { Cell::new((false, 0)) };
    /// Number of the latest freeze. An older freeze's watcher stops.
    static FREEZE: Cell<u32> = const { Cell::new(0) };
    /// `tile_cache::times_cleared` when the copy that is up was laid.
    static CLEARS_BEFORE: Cell<u64> = const { Cell::new(0) };
}

/// A drag began: show the XForm view, where the spectrogram is of the audio
/// heard, if it is not on already.
pub(super) fn begin_preview(state: &AppState) {
    let (mut ours, n) = PREVIEW.get();
    if !state.display.xform_enabled().get_untracked()
        && state.viewmode.main_view().get_untracked().has_xform()
    {
        crate::components::app::enable_xform(state);
        ours = true;
    }
    PREVIEW.set((ours, n.wrapping_add(1)));
}

/// A drag ended: turn XForm off again after `PREVIEW_HOLD_MS`, if this
/// section turned it on and no other drag has begun since.
pub(super) fn end_preview(state: &AppState) {
    let state = *state;
    let (_, n) = PREVIEW.get();
    spawn_local(async move {
        crate::web_util::sleep_ms(PREVIEW_HOLD_MS).await;
        let (ours, now) = PREVIEW.get();
        if ours && now == n {
            PREVIEW.set((false, now));
            crate::components::app::disable_xform(&state);
        }
    });
}

/// Keep the spectrogram's current picture on screen while its tiles are
/// redrawn for a new setting: a copy of the canvas is laid over it and
/// removed once the new tiles have stopped arriving. Without it the view goes
/// blank between a change and its redraw. Does nothing unless XForm shows the
/// playback mode, or in a view whose picture XForm doesn't change. Call it before
/// the setting is changed.
///
/// The copy is a DOM overlay (see "DOM overlay pattern" in CLAUDE.md): no
/// canvas Effect subscribes to anything for it.
pub(crate) fn freeze_spectrogram(state: &AppState) {
    const CLASS: &str = "fine-out-freeze";
    let main_view = state.viewmode.main_view().get_untracked();
    if !state.display.transform().get_untracked() || main_view != MainView::Spectrogram {
        return;
    }
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let n = FREEZE.get().wrapping_add(1);
    FREEZE.set(n);
    // A copy from an earlier change that is still up is the last complete
    // picture, so it stays.
    if doc
        .query_selector(&format!(".{CLASS}"))
        .ok()
        .flatten()
        .is_none()
    {
        let Some(src) = doc
            .query_selector(".spectrogram-container .chart-stage > canvas")
            .ok()
            .flatten()
            .and_then(|el| el.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        else {
            return;
        };
        let Ok(copy) = doc
            .create_element("canvas")
            .map(|el| el.unchecked_into::<web_sys::HtmlCanvasElement>())
        else {
            return;
        };
        copy.set_width(src.width());
        copy.set_height(src.height());
        copy.set_class_name(CLASS);
        let _ = copy.set_attribute(
            "style",
            &format!(
                "position:absolute;left:{}px;top:{}px;width:{}px;height:{}px;pointer-events:none;",
                src.offset_left(),
                src.offset_top(),
                src.client_width(),
                src.client_height()
            ),
        );
        if let Some(ctx) = copy
            .get_context("2d")
            .ok()
            .flatten()
            .and_then(|c| c.dyn_into::<web_sys::CanvasRenderingContext2d>().ok())
        {
            let _ = ctx.draw_image_with_html_canvas_element(&src, 0.0, 0.0);
        }
        let _ = src.insert_adjacent_element("afterend", &copy);
        CLEARS_BEFORE.set(tile_cache::times_cleared());
    }
    let state = *state;
    spawn_local(async move {
        // Removed when there are new tiles and no more have come for 250 ms, or
        // after 3 s. At once when no tiles were cleared: a setting that the present
        // mode's picture doesn't show, such as the time expansion factor, redraws
        // nothing.
        let clears = CLEARS_BEFORE.get();
        let mut last = state.viewmode.tile_ready_signal().get_untracked();
        let (mut quiet_ms, mut total_ms) = (0, 0);
        loop {
            crate::web_util::sleep_ms(50).await;
            if FREEZE.get() != n {
                return;
            }
            total_ms += 50;
            let now = state.viewmode.tile_ready_signal().get_untracked();
            if now != last {
                last = now;
                quiet_ms = 0;
            } else {
                quiet_ms += 50;
            }
            let unchanged = tile_cache::times_cleared() == clears;
            // A clear leaves no tiles, so any there are new.
            let redrawn = tile_cache::cache_usage().0 > 0 && quiet_ms >= 250;
            if (unchanged && total_ms >= 100) || redrawn || total_ms >= 3000 {
                break;
            }
        }
        if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
            if let Ok(Some(el)) = doc.query_selector(&format!(".{CLASS}")) {
                el.remove();
            }
        }
    });
}
