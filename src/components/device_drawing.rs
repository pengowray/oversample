//! The Info tab's drawing of the recorder a file names: a wireframe of the
//! device, turned by dragging it or with the left and right arrow keys, that
//! settles back to its resting view when let go.
//!
//! Each frame only rewrites the `d` of three SVG paths. No signal changes while
//! it turns, and `requestAnimationFrame` runs only while it is dragged or
//! settling back.

use leptos::prelude::*;
use oversample_core::device_wireframe::{
    svg_path, Layer, Wireframe, PITCH_LIMIT, REST_PITCH, REST_YAW,
};
use oversample_core::devices::{names_device, KnownDevice};
use std::cell::RefCell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// Radians turned per pixel dragged: dragging across a 220 px sidebar turns
/// the drawing about 150 degrees.
const TURN_PER_PX: f32 = 0.012;
/// Radians turned per arrow key press (15 degrees).
const KEY_STEP: f32 = 0.26;
/// How long the drawing takes to settle back to its resting view.
const SETTLE_MS: f64 = 400.0;

struct Spin {
    yaw: f32,
    pitch: f32,
    drag: Option<Drag>,
    settle: Option<Settle>,
    frame_pending: bool,
    /// One path per layer, taken from their node refs on first use so the
    /// frame callback never reads reactive state.
    paths: Option<[web_sys::Element; 3]>,
}

struct Drag {
    pointer: i32,
    x: f64,
    y: f64,
    yaw: f32,
    pitch: f32,
}

struct Settle {
    /// Set by the first frame, from its timestamp.
    start_ms: Option<f64>,
    yaw: f32,
    pitch: f32,
}

type Shared = Rc<RefCell<Spin>>;

/// "134.6 × 124.4 × 35.5 mm": width, height and depth.
pub(crate) fn size_text(size: [f32; 3]) -> String {
    format!("{} × {} × {}\u{a0}mm", size[0], size[1], size[2])
}

/// "Drawing of a Song Meter Mini Bat. Drag to turn."
fn aria_label(name: &str) -> String {
    let article = match name.chars().next().map(|c| c.to_ascii_uppercase()) {
        Some('A' | 'E' | 'I' | 'O' | 'U') => "an",
        _ => "a",
    };
    format!("Drawing of {article} {name}. Drag to turn.")
}

/// `yaw` moved by whole turns to within half a turn of the resting view, so
/// settling back takes the short way round.
fn near_rest(yaw: f32) -> f32 {
    REST_YAW + (yaw - REST_YAW + PI).rem_euclid(TAU) - PI
}

fn draw(spin: &Spin, wire: &Wireframe) {
    let Some(paths) = spin.paths.as_ref() else {
        return;
    };
    let lines = wire.project(spin.yaw, spin.pitch);
    for (path, layer) in paths.iter().zip(Layer::ALL) {
        let _ = path.set_attribute("d", &svg_path(&lines, layer));
    }
}

/// Draw on the next frame, and keep drawing each frame while settling back.
fn request_frame(spin: &Shared, wire: &Rc<Wireframe>, disposed: &Arc<AtomicBool>) {
    if std::mem::replace(&mut spin.borrow_mut().frame_pending, true) {
        return;
    }
    let (s, w, d) = (spin.clone(), wire.clone(), disposed.clone());
    let cb = Closure::once_into_js(move |now: f64| {
        if d.load(Ordering::Relaxed) {
            return;
        }
        let again = {
            let mut st = s.borrow_mut();
            st.frame_pending = false;
            let mut again = false;
            let mut done = false;
            if let Some(se) = st.settle.as_mut() {
                let start = *se.start_ms.get_or_insert(now);
                let t = ((now - start) / SETTLE_MS).clamp(0.0, 1.0) as f32;
                // Ease out: quick at first, slowing into the resting view.
                let e = 1.0 - (1.0 - t).powi(3);
                let (yaw, pitch) = (
                    se.yaw + (REST_YAW - se.yaw) * e,
                    se.pitch + (REST_PITCH - se.pitch) * e,
                );
                st.yaw = yaw;
                st.pitch = pitch;
                done = t >= 1.0;
                again = !done;
            }
            if done {
                st.settle = None;
            }
            draw(&st, &w);
            again
        };
        if again {
            request_frame(&s, &w, &d);
        }
    });
    if let Some(win) = web_sys::window() {
        let _ = win.request_animation_frame(cb.unchecked_ref());
    }
}

/// Start settling back to the resting view, unless already there.
fn settle_back(spin: &Shared, wire: &Rc<Wireframe>, disposed: &Arc<AtomicBool>) {
    {
        let mut st = spin.borrow_mut();
        if st.drag.is_some() {
            return;
        }
        let yaw = near_rest(st.yaw);
        if (yaw - REST_YAW).abs() < 1e-4 && (st.pitch - REST_PITCH).abs() < 1e-4 {
            return;
        }
        st.yaw = yaw;
        st.settle = Some(Settle {
            start_ms: None,
            yaw,
            pitch: st.pitch,
        });
    }
    request_frame(spin, wire, disposed);
}

/// The drawing, its name and its size. Nothing when the device has no shape.
/// `above` is the text of the row the drawing sits under; the caption leaves
/// out the name when that row already gives it.
#[component]
pub fn DeviceDrawing(device: &'static KnownDevice, above: Option<String>) -> impl IntoView {
    let Some(wire) = Wireframe::new(device.shape) else {
        return ().into_any();
    };
    let wire = Rc::new(wire);
    let half = wire.half_extent();
    let view_box = format!(
        "{:.1} {:.1} {:.1} {:.1}",
        -half,
        -half,
        2.0 * half,
        2.0 * half
    );
    let rest = wire.project(REST_YAW, REST_PITCH);
    let back_ref = NodeRef::<leptos::svg::Path>::new();
    let front_ref = NodeRef::<leptos::svg::Path>::new();
    let detail_ref = NodeRef::<leptos::svg::Path>::new();
    let show_name = above.is_none_or(|t| !names_device(&t, device));

    let spin: Shared = Rc::new(RefCell::new(Spin {
        yaw: REST_YAW,
        pitch: REST_PITCH,
        drag: None,
        settle: None,
        frame_pending: false,
        paths: None,
    }));
    // Stops a pending frame from drawing after the panel is rebuilt.
    let disposed = Arc::new(AtomicBool::new(false));
    {
        let d = disposed.clone();
        on_cleanup(move || d.store(true, Ordering::Relaxed));
    }
    // Called from event handlers, while the component is alive.
    let take_paths = move |spin: &Shared| {
        if spin.borrow().paths.is_some() {
            return;
        }
        if let (Some(b), Some(f), Some(d)) = (
            back_ref.get_untracked(),
            front_ref.get_untracked(),
            detail_ref.get_untracked(),
        ) {
            spin.borrow_mut().paths = Some([b.into(), f.into(), d.into()]);
        }
    };

    let on_down = {
        let spin = spin.clone();
        move |ev: web_sys::PointerEvent| {
            if ev.pointer_type() == "mouse" && ev.button() != 0 {
                return;
            }
            // Stops a mouse drag from selecting the caption's text.
            ev.prevent_default();
            take_paths(&spin);
            if let Some(el) = ev
                .current_target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            {
                let _ = el.set_pointer_capture(ev.pointer_id());
            }
            let mut st = spin.borrow_mut();
            st.settle = None;
            st.drag = Some(Drag {
                pointer: ev.pointer_id(),
                x: ev.client_x() as f64,
                y: ev.client_y() as f64,
                yaw: st.yaw,
                pitch: st.pitch,
            });
        }
    };
    let on_move = {
        let (spin, wire, disposed) = (spin.clone(), wire.clone(), disposed.clone());
        move |ev: web_sys::PointerEvent| {
            {
                let mut st = spin.borrow_mut();
                let Some(drag) = st.drag.as_ref().filter(|d| d.pointer == ev.pointer_id()) else {
                    return;
                };
                let dx = (ev.client_x() as f64 - drag.x) as f32;
                let dy = (ev.client_y() as f64 - drag.y) as f32;
                // Dragging down shows more of the top, as if pulling the
                // front of the device down.
                let (yaw, pitch) = (
                    drag.yaw + dx * TURN_PER_PX,
                    (drag.pitch + dy * TURN_PER_PX).clamp(-PITCH_LIMIT, PITCH_LIMIT),
                );
                st.yaw = yaw;
                st.pitch = pitch;
            }
            request_frame(&spin, &wire, &disposed);
        }
    };
    // Release, cancel (a touch that turned into a page scroll) and a lost
    // capture all end the drag the same way.
    let end_drag = {
        let (spin, wire, disposed) = (spin.clone(), wire.clone(), disposed.clone());
        move |ev: web_sys::PointerEvent| {
            {
                let mut st = spin.borrow_mut();
                if st
                    .drag
                    .as_ref()
                    .is_none_or(|d| d.pointer != ev.pointer_id())
                {
                    return;
                }
                st.drag = None;
            }
            settle_back(&spin, &wire, &disposed);
        }
    };
    let on_up = end_drag.clone();
    let on_cancel = end_drag.clone();
    let on_lost = end_drag;
    let on_key = {
        let (spin, wire, disposed) = (spin.clone(), wire.clone(), disposed.clone());
        move |ev: web_sys::KeyboardEvent| {
            // Arrow keys hold the turned view; it settles back when focus
            // leaves the drawing.
            let step = match ev.key().as_str() {
                "ArrowLeft" => -KEY_STEP,
                "ArrowRight" => KEY_STEP,
                _ => return,
            };
            ev.prevent_default();
            // The app's window keydown listener also pans the spectrogram on
            // these keys, and it only skips text boxes.
            ev.stop_propagation();
            take_paths(&spin);
            {
                let mut st = spin.borrow_mut();
                if st.drag.is_some() {
                    return;
                }
                st.settle = None;
                st.yaw += step;
            }
            request_frame(&spin, &wire, &disposed);
        }
    };
    let on_blur = {
        let (spin, wire, disposed) = (spin.clone(), wire.clone(), disposed.clone());
        move |_: web_sys::FocusEvent| settle_back(&spin, &wire, &disposed)
    };

    view! {
        <figure class="device-drawing">
            <svg
                class="device-drawing-svg"
                viewBox=view_box
                role="img"
                tabindex="0"
                aria-label=aria_label(device.name)
                on:pointerdown=on_down
                on:pointermove=on_move
                on:pointerup=on_up
                on:pointercancel=on_cancel
                on:lostpointercapture=on_lost
                on:keydown=on_key
                on:blur=on_blur
            >
                <path class="device-drawing-back" d=svg_path(&rest, Layer::Back) node_ref=back_ref />
                <path class="device-drawing-front" d=svg_path(&rest, Layer::Front) node_ref=front_ref />
                <path class="device-drawing-detail" d=svg_path(&rest, Layer::Detail) node_ref=detail_ref />
            </svg>
            <figcaption>
                {show_name.then(|| view! { <span class="device-drawing-name">{device.name}</span> })}
                {device.size_mm.map(|s| view! {
                    <span class="device-drawing-size" title="Width × height × depth">
                        {size_text(s)}
                    </span>
                })}
            </figcaption>
        </figure>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_and_label_read_naturally() {
        assert_eq!(
            size_text([134.6, 124.4, 35.5]),
            "134.6 × 124.4 × 35.5\u{a0}mm"
        );
        assert_eq!(size_text([142.0, 120.0, 40.0]), "142 × 120 × 40\u{a0}mm");
        assert_eq!(
            aria_label("Song Meter Mini Bat"),
            "Drawing of a Song Meter Mini Bat. Drag to turn."
        );
        assert_eq!(
            aria_label("Olympus LS-5"),
            "Drawing of an Olympus LS-5. Drag to turn."
        );
    }

    #[test]
    fn settling_back_takes_the_short_way_round() {
        assert!((near_rest(REST_YAW + 3.0 * TAU + 0.5) - (REST_YAW + 0.5)).abs() < 1e-4);
        assert!((near_rest(REST_YAW - TAU - 0.5) - (REST_YAW - 0.5)).abs() < 1e-4);
    }
}
