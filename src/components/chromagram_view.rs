use crate::canvas::note_fit;
use crate::canvas::note_keys;
use crate::canvas::note_marks;
use crate::canvas::note_tiles::{self, Look};
use crate::components::gutter::TimeGutter;
use crate::components::playhead::Playhead;
use crate::components::spectrogram_events;
use crate::components::track_size::track_size;
use crate::state::store_fields::*;
use crate::state::{AppState, CanvasTool, ChromaTuning};
use crate::viewport;
use leptos::ev::MouseEvent;
use leptos::prelude::*;
use oversample_core::canvas::note_picture::NoteLook;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Room for the name of the note beside the pointer (px).
const NOTE_NAME_PX: f64 = 120.0;

#[component]
pub fn ChromagramView() -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let hand_drag_start = RwSignal::new((0.0f64, 0.0f64));
    let pinch_state: RwSignal<Option<crate::components::pinch::PinchState>> = RwSignal::new(None);

    let size = RwSignal::new((0.0f64, 0.0f64));
    track_size(move || canvas_ref.get().map(|c| (*c).clone().into()), size);
    // Where the pointer is in the view (px from its top left corner).
    let pointer = RwSignal::new(None::<(f64, f64)>);
    let sample_rate = Memo::new(move |_| {
        let idx = state.library.current_index().get();
        state
            .library
            .files()
            .with(|files| Some(files.get(idx?)?.audio.sample_rate))
    });
    Effect::new(move || note_fit::look_at_current(state));
    let fit = Memo::new(move |_| note_fit::current(state));
    // `None` until the file has been looked at: its rows are not known before.
    let notes = Memo::new(move |_| {
        let fit = fit.get()?;
        let range = state.chroma.range().get();
        let (first_octave, octaves) = range.octaves(sample_rate.get()?, fit.octaves);
        Some(NoteLook {
            layout: state.chroma.layout().get(),
            colours: state.chroma.colormap().get(),
            first_octave,
            octaves,
            cents: match state.chroma.tuning().get() {
                ChromaTuning::Recording => fit.cents,
                ChromaTuning::A440 => 0.0,
            },
            floor_db: state.chroma.floor_db().get().min(-1.0),
            gamma: state.chroma.gamma().get(),
            overtones_db: state.chroma.overtones_db().get().min(0.0),
        })
    });

    let detected = crate::sound_models::notes_strip(state);

    // Main render effect
    Effect::new(move || {
        let _tile_ready = state.viewmode.tile_ready_signal().get();
        let _ = state.live_view_shown_tracked();
        let scroll = state.view.scroll_offset().get();
        let zoom = state.view.zoom_level().get();
        let gain_db = state.chroma.gain().get();
        let adapt = state.chroma.adapt().get();
        let idx = state.library.current_index().get();
        let is_playing = state.playback.is_playing().get();
        // The playhead line shows where Play goes on: no "here" line then.
        let held = state.playback.held().with(Option::is_some);
        let canvas_tool = state.interaction.canvas_tool().get();
        let (display_w, display_h) = size.get();
        let notes = notes.get();

        let Some(canvas_el) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
        if display_w < 1.0 || display_h < 1.0 {
            return;
        }
        if f64::from(canvas.width()) != display_w || f64::from(canvas.height()) != display_h {
            canvas.set_width(display_w as u32);
            canvas.set_height(display_h as u32);
        }
        state.viewmode.spectrogram_canvas_width().set(display_w);

        let ctx = canvas
            .get_context("2d")
            .unwrap()
            .unwrap()
            .dyn_into::<CanvasRenderingContext2d>()
            .unwrap();

        let drawn = state.library.files().with(|files| {
            let file = files.get(idx?)?;
            let time_res = file.spectrogram.time_resolution;
            let scroll = viewport::whole_px_scroll(scroll, zoom / time_res);
            let look = Look {
                notes: notes?,
                gain_db,
                adapt,
            };
            // A recording that is being made has shorter columns than the tiles.
            let tile_col = note_tiles::BASELINE_HOP as f64 / f64::from(file.audio.sample_rate);
            let ready = note_tiles::draw(
                state,
                &ctx,
                canvas,
                file,
                scroll / tile_col,
                zoom * (tile_col / time_res),
                &look,
            );
            // For the browser tests.
            let _ = canvas.set_attribute("data-ready", if ready { "true" } else { "false" });
            let axis = note_marks::TimeAxis {
                from_s: scroll,
                px_per_s: zoom / time_res,
            };
            Some((time_res, axis))
        });
        let (Some((time_res, axis)), Some(notes)) = (drawn, notes) else {
            let _ = canvas.set_attribute("data-ready", "false");
            ctx.set_fill_style_str("#000");
            ctx.fill_rect(0.0, 0.0, display_w, display_h);
            return;
        };
        detected.with(|d| note_marks::draw(&ctx, (display_w, display_h), &notes, axis, d));
        note_keys::draw(&ctx, display_w, display_h, &notes);

        // Draw "play here" marker when not playing
        if !is_playing && !held && canvas_tool == CanvasTool::Hand {
            crate::canvas::overlays::draw_play_mark(
                &ctx,
                &state,
                display_w,
                display_h,
                scroll,
                viewport::visible_time(display_w, zoom, time_res),
            );
        }
    });

    // The note at the pointer, marked over the picture.
    let note_at_pointer =
        Memo::new(move |_| note_keys::note_at(pointer.get()?.1, size.get().1, &notes.get()?));

    // Auto-scroll to follow playhead (with suspension support)
    Effect::new(move || {
        spectrogram_events::follow_playhead(&state, canvas_ref);
    });

    let on_wheel = move |ev: web_sys::WheelEvent| spectrogram_events::on_time_wheel(&ev, state);

    let on_mousedown = move |ev: MouseEvent| {
        if ev.button() != 0 {
            return;
        }
        if state.status.viewport_zoomed().get_untracked() {
            return;
        }
        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        state.interaction.is_dragging().set(true);
        hand_drag_start.set((
            ev.client_x() as f64,
            state.view.scroll_offset().get_untracked(),
        ));
    };

    let on_mousemove = move |ev: MouseEvent| {
        pointer.set(Some((f64::from(ev.offset_x()), f64::from(ev.offset_y()))));
        if !state.interaction.is_dragging().get_untracked() {
            return;
        }
        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        let start = hand_drag_start.get_untracked();
        spectrogram_events::apply_hand_pan(state, f64::from(ev.client_x()), &canvas_ref, start);
    };

    let on_mouseup = move |ev: MouseEvent| {
        if state.interaction.is_dragging().get_untracked()
            && state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand
        {
            let (start_x, _) = hand_drag_start.get_untracked();
            let dx = (ev.client_x() as f64 - start_x).abs();
            if dx < 3.0 && !(ev.ctrl_key() || ev.meta_key() || ev.shift_key()) {
                spectrogram_events::press_time(ev.client_x(), ev.client_y(), &canvas_ref, state);
            }
        }
        state.interaction.is_dragging().set(false);
    };

    let on_mouseleave = move |_ev: MouseEvent| {
        pointer.set(None);
        state.interaction.is_dragging().set(false);
    };

    let on_touchstart = move |ev: web_sys::TouchEvent| {
        // A tap names the note under it until the next touch.
        pointer.set(None);
        if state.status.viewport_zoomed().get_untracked() {
            return;
        }
        let touches = ev.touches();
        let n = touches.length();

        if n == 2 {
            ev.prevent_default();
            use crate::components::pinch::{two_finger_geometry, PinchState};
            if let Some((mid_x, dist)) = two_finger_geometry(&touches) {
                let (time_res, duration, was_following) =
                    spectrogram_events::time_pinch_start(state);
                pinch_state.set(Some(PinchState {
                    was_following,
                    ..PinchState::horizontal(
                        dist,
                        state.view.zoom_level().get_untracked(),
                        state.view.scroll_offset().get_untracked(),
                        mid_x,
                        time_res,
                        duration,
                        state.here_fraction_untracked(),
                    )
                }));
            }
            state.interaction.is_dragging().set(false);
            return;
        }

        if n != 1 {
            return;
        }
        pinch_state.set(None);

        let touch = touches.get(0).unwrap();
        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        ev.prevent_default();
        state.interaction.is_dragging().set(true);
        hand_drag_start.set((
            touch.client_x() as f64,
            state.view.scroll_offset().get_untracked(),
        ));
    };

    let on_touchmove = move |ev: web_sys::TouchEvent| {
        if state.status.viewport_zoomed().get_untracked() {
            return;
        }
        let touches = ev.touches();
        let n = touches.length();

        if n == 2 {
            if let Some(ps) = pinch_state.get_untracked() {
                ev.prevent_default();
                use crate::components::pinch::{apply_pinch, two_finger_geometry};
                if let Some((mid_x, dist)) = two_finger_geometry(&touches) {
                    let Some(canvas_el) = canvas_ref.get() else {
                        return;
                    };
                    let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                    let rect = canvas.get_bounding_client_rect();
                    let cw = canvas.width() as f64;
                    let (new_zoom, new_scroll) = apply_pinch(&ps, dist, mid_x, rect.left(), cw);
                    spectrogram_events::apply_time_pinch(state, &ps, new_zoom, new_scroll, cw);
                }
            }
            return;
        }

        if n != 1 {
            return;
        }
        let touch = touches.get(0).unwrap();
        if !state.interaction.is_dragging().get_untracked() {
            return;
        }
        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        ev.prevent_default();
        let start = hand_drag_start.get_untracked();
        spectrogram_events::apply_hand_pan(state, f64::from(touch.client_x()), &canvas_ref, start);
    };

    let on_touchend = move |_ev: web_sys::TouchEvent| {
        let remaining = _ev.touches().length();
        if remaining < 2 {
            pinch_state.set(None);
        }
        if remaining == 1 {
            if let Some(touch) = _ev.touches().get(0) {
                hand_drag_start.set((
                    touch.client_x() as f64,
                    state.view.scroll_offset().get_untracked(),
                ));
                if state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand {
                    state.interaction.is_dragging().set(true);
                }
            }
            return;
        }
        if remaining == 0 {
            if state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand {
                if let Some(touch) = _ev.changed_touches().get(0) {
                    let (start_x, _) = hand_drag_start.get_untracked();
                    let dx = (touch.client_x() as f64 - start_x).abs();
                    if dx < 5.0 {
                        spectrogram_events::press_time(
                            touch.client_x(),
                            touch.client_y(),
                            &canvas_ref,
                            state,
                        );
                    }
                }
            }
            state.interaction.is_dragging().set(false);
        }
    };

    view! {
        <div class="spectrogram-container"
            style=move || {
                let ta = if state.status.viewport_zoomed().get() { "pinch-zoom" } else { "none" };
                match state.interaction.canvas_tool().get() {
                    CanvasTool::Hand => if state.interaction.is_dragging().get() {
                        format!("cursor: grabbing; touch-action: {ta};")
                    } else {
                        format!("cursor: grab; touch-action: {ta};")
                    },
                    CanvasTool::Selection => format!("cursor: crosshair; touch-action: {ta};"),
                }
            }
        >
            <div class="chart-row">
            <div class="chart-stage">
            <canvas
                node_ref=canvas_ref
                style:pointer-events=move || if state.status.viewport_zoomed().get() { "none" } else { "auto" }
                on:wheel=on_wheel
                on:mousedown=on_mousedown
                on:mousemove=on_mousemove
                on:mouseup=on_mouseup
                on:mouseleave=on_mouseleave
                on:touchstart=on_touchstart
                on:touchmove=on_touchmove
                on:touchend=on_touchend
            />
            <Playhead/>
            <crate::components::playhead::PlayheadAway/>
            <crate::components::mark_flags::MarkFlags/>
            {move || note_at_pointer.get().map(|note| view! {
                <div
                    class="chroma-note"
                    style:top=format!("{:.1}px", note.top)
                    style:height=format!("{:.1}px", note.height)
                >
                    {note.text.map(|text| view! {
                        <span
                            class:left-of-pointer=move || {
                                pointer.get().is_some_and(|p| p.0 > size.get().0 - NOTE_NAME_PX)
                            }
                            style:left=move || {
                                format!("{}px", pointer.get().map_or(0.0, |p| p.0))
                            }
                        >
                            {text}
                        </span>
                    })}
                </div>
            })}
            </div>
            </div>
            <div class="view-bottom-row">
                <TimeGutter/>
                // The range of notes is chosen in the View menu: time zoom only.
                <crate::components::zoom_corner::ZoomCorner khz=false/>
            </div>
        </div>
    }
}
