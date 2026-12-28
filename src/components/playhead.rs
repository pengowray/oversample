// DOM-based playhead overlay shared by every main chart view. Sits as a
// 2px absolutely-positioned vertical line on top of the host `.*-stage`,
// driven by a `translateX` that follows `state.playback.playhead_time()`. Using a
// DOM overlay (rather than re-drawing the canvas) lets the line track
// smoothly at 60fps without invalidating the expensive underlying image.

use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// Whether the playhead is drawn: while playing and while paused. Tracked.
pub fn is_shown(state: AppState) -> bool {
    (state.playback.is_playing().get() || state.playback.held().with(Option::is_some))
        && !state.viewmode.clean_view().get()
}

/// Where `time` is across a view that is as wide as the main view's canvas, in px from
/// its left edge. `x_offset`: the part at the left that is not data. Tracked, but for the
/// files.
pub fn x_in_view(state: AppState, time: f64, x_offset: f64) -> f64 {
    let scroll = state.view.scroll_offset().get();
    let zoom = state.view.zoom_level().get();
    let cw = state.viewmode.spectrogram_canvas_width().get();
    // 1.0 while a view mounts before its data is ready, so that the line is at x = 0.
    let (time_res, _) = state.view_time_scale_untracked();
    let data_w = (cw - x_offset).max(0.0);
    let visible_time = (data_w / zoom) * time_res;
    let px_per_sec = if visible_time > 0.0 {
        data_w / visible_time
    } else {
        0.0
    };
    x_offset + (time - scroll) * px_per_sec
}

/// Shared playhead line. Mount inside a position-relative stage whose
/// width matches the main canvas. `x_offset` inserts a left-side inset
/// for views that draw their own y-axis labels inside the canvas (e.g.
/// ZcChart reserves 60px), so the line stays aligned with the data
/// region rather than the full canvas width.
#[component]
pub fn Playhead(#[prop(default = 0.0)] x_offset: f64) -> impl IntoView {
    let state = expect_context::<AppState>();
    let transform = move || {
        let x = x_in_view(state, state.playback.playhead_time().get(), x_offset);
        format!("translateX({x:.1}px)")
    };
    view! {
        <div
            class="playhead-line"
            style:transform=transform
            style:display=move || if is_shown(state) { "block" } else { "none" }
        />
    }
}
