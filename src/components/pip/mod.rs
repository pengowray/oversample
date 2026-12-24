//! The picture-in-picture boxes over the main view (`crate::pip`): the area
//! they move in, the frame each has (title bar, close button, corners to
//! resize by), and their rows in the Overlays menu.

mod drawing;
mod formants;
mod map;
mod pulse;
mod spectrum;
pub mod video;

pub use pulse::PulseMark;

use crate::file_status::FileStatus;
use crate::pip::place::{Corner, Rect};
use crate::pip::PipBox;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// The name in the menu and in the box's title bar.
pub(crate) fn name(b: PipBox) -> &'static str {
    match b {
        PipBox::Pulse => "Pulse close-up",
        PipBox::Spectrum => "Power spectrum",
        PipBox::Map => "Latent space",
        PipBox::Formants => "Formants",
        PipBox::Drawing => "Line drawing",
    }
}

/// The muted line under the name in the menu.
fn note(b: PipBox) -> &'static str {
    match b {
        PipBox::Pulse => "One bat pulse or bird syllable, enlarged",
        PipBox::Spectrum => "Level at each frequency, for 50\u{a0}ms of sound",
        PipBox::Map => "Birds that sound like the last 3\u{a0}s of audio",
        PipBox::Formants => "Resonances of a voice: F1 against F2",
        PipBox::Drawing => "Shape and colour show the kind of sound",
    }
}

/// A box less than this high, CSS px, has the compact look (`.pip-box.compact`
/// in style.css). At 130 px the usual text would leave 40 px for the picture.
const COMPACT_UNDER: f64 = 150.0;

/// What a box is given: the area's size, which box was pressed last, whether
/// the boxes are in the phone's strip, and itself.
#[derive(Clone, Copy)]
struct Frame {
    kind: PipBox,
    area: RwSignal<(f64, f64)>,
    front: RwSignal<Option<PipBox>>,
    strip: Memo<bool>,
    /// The box is low, in the strip or not: a smaller title bar, less text,
    /// and the text's buttons in the title bar.
    compact: Memo<bool>,
}

/// The area the boxes move in, mounted over the main view. It leaves out the
/// frequency scale on the left and the time scale at the bottom. On phones it
/// is a strip under the time scale, with the boxes side by side
/// (`place::strip_fits`), and takes its height from the main view.
#[component]
pub fn PipLayer() -> impl IntoView {
    let state = expect_context::<AppState>();
    let area_ref = NodeRef::<leptos::html::Div>::new();
    let area = RwSignal::new((0.0, 0.0));
    let front = RwSignal::new(None::<PipBox>);
    track_size(move || area_ref.get().map(Into::into), area);
    let view = RwSignal::new((0.0, 0.0));
    let main_view = move || area_ref.get()?.parent_element()?.dyn_into().ok();
    track_size(main_view, view);
    let strip = Memo::new(move |_| {
        // On a phone held sideways the view is wide and low, so the boxes lie
        // over the spectrogram.
        let upright = state.status.is_mobile().get() && !state.status.sideways().get();
        crate::pip::place::strip_fits(upright, view.get().1)
    });
    let frame = move |kind| Frame {
        kind,
        area,
        front,
        strip,
        compact: Memo::new(move |_| {
            let area = area.get();
            strip.get()
                || state
                    .viewmode
                    .pip_places()
                    .with(|p| p.get_in(kind, area).rect(area).h < COMPACT_UNDER)
        }),
    };
    // With nothing open the boxes would be empty, and lie over the start
    // screen.
    let open = Memo::new(move |_| {
        state.library.current_index().get().is_some()
            || state.timeline.active().with(Option::is_some)
            || state.sound_in()
    });
    let on = move |b: PipBox| open.get() && b.shown(state);
    let any = Memo::new(move |_| PipBox::ALL.into_iter().any(on));
    // The browser's "Unsaved recording" banner is at the top of the view.
    let banner = Memo::new(move |_| {
        !state.is_tauri
            && state.library.files().with(|files| {
                state
                    .library
                    .current_index()
                    .get()
                    .and_then(|i| files.get(i))
                    .is_some_and(|f| f.status == FileStatus::Unsaved)
            })
    });
    view! {
        <div
            class="pip-layer"
            class:strip=move || strip.get() && any.get()
            class:under-banner=move || banner.get() && !strip.get()
            node_ref=area_ref
            style:display=move || if state.viewmode.clean_view().get() { "none" } else { "" }
        >
            <Show when=move || on(PipBox::Pulse)>
                <pulse::PulseBox frame=frame(PipBox::Pulse)/>
            </Show>
            <Show when=move || on(PipBox::Spectrum)>
                <spectrum::SpectrumBox frame=frame(PipBox::Spectrum)/>
            </Show>
            <Show when=move || on(PipBox::Formants)>
                <formants::FormantsBox frame=frame(PipBox::Formants)/>
            </Show>
            <Show when=move || on(PipBox::Map)>
                <map::MapBox frame=frame(PipBox::Map)/>
            </Show>
            <Show when=move || on(PipBox::Drawing)>
                <drawing::DrawingBox frame=frame(PipBox::Drawing)/>
            </Show>
        </div>
    }
}

/// Keep `size` at the element's size in CSS px. `el` is reactive.
fn track_size(el: impl Fn() -> Option<web_sys::HtmlElement> + 'static, size: RwSignal<(f64, f64)>) {
    let observer = StoredValue::new_local(None::<(web_sys::ResizeObserver, Closure<dyn FnMut()>)>);
    Effect::new(move |_| {
        let Some(el) = el() else { return };
        let read = {
            let el = el.clone();
            move || {
                let now = (f64::from(el.client_width()), f64::from(el.client_height()));
                if size.try_get_untracked().is_some_and(|s| s != now) {
                    size.set(now);
                }
            }
        };
        read();
        let cb = Closure::wrap(Box::new(read) as Box<dyn FnMut()>);
        if let Ok(ro) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
            ro.observe(&el);
            observer.set_value(Some((ro, cb)));
        }
    });
    on_cleanup(move || {
        observer.try_update_value(|o| {
            if let Some((ro, _)) = o.take() {
                ro.disconnect();
            }
        });
    });
}

/// A drag in progress: the pointer and the box at its start, and the corner
/// held (`None`: the title bar, which moves the box).
#[derive(Clone, Copy)]
struct Drag {
    x: f64,
    y: f64,
    from: Rect,
    corner: Option<Corner>,
}

/// A box: title bar, `children`, and four corners to resize by.
#[component]
fn PipFrame(
    frame: Frame,
    /// Muted text after the name in the title bar.
    #[prop(optional, into)]
    detail: Option<Signal<String>>,
    /// Buttons in the title bar, before the close button.
    #[prop(optional)]
    tools: Option<AnyView>,
    children: Children,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let Frame {
        kind,
        area,
        front,
        strip,
        compact,
    } = frame;
    let place = Memo::new(move |_| {
        let area = area.get();
        state.viewmode.pip_places().with(|p| p.get_in(kind, area))
    });
    let rect = Memo::new(move |_| place.get().rect(area.get()));
    let drag = StoredValue::new(None::<Drag>);

    let start = move |ev: web_sys::PointerEvent, corner: Option<Corner>| {
        // In the strip a drag scrolls to the other boxes.
        if ev.button() != 0 || strip.get_untracked() {
            return;
        }
        // The press must not start a selection of the page's text.
        ev.prevent_default();
        ev.stop_propagation();
        drag.set_value(Some(Drag {
            x: f64::from(ev.client_x()),
            y: f64::from(ev.client_y()),
            from: rect.get_untracked(),
            corner,
        }));
        if let Some(el) = ev
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        {
            let _ = el.set_pointer_capture(ev.pointer_id());
        }
    };
    let on_move = move |ev: web_sys::PointerEvent| {
        let Some(d) = drag.get_value() else { return };
        let (dx, dy) = (
            f64::from(ev.client_x()) - d.x,
            f64::from(ev.client_y()) - d.y,
        );
        let area = area.get_untracked();
        let to = match d.corner {
            None => place
                .get_untracked()
                .moved(area, d.from.left + dx, d.from.top + dy),
            Some(c) => crate::pip::place::Place::resized(area, d.from, c, dx, dy),
        };
        state.viewmode.pip_places().update(|p| p.set(kind, to));
    };
    let on_end = move |_: web_sys::PointerEvent| {
        if drag.get_value().is_some() {
            drag.set_value(None);
            state.viewmode.pip_places().with_untracked(|p| p.save());
        }
    };

    // The visible grip is on the corner that faces the middle of the view, as
    // a box against an edge can only grow away from it.
    let grip_left = Memo::new(move |_| place.get().x > 0.5 && !strip.get());
    let grip_top = Memo::new(move |_| place.get().y > 0.5 && !strip.get());
    // The strip sets the boxes' place and size (style.css).
    let px = move |of: fn(Rect) -> f64| {
        move || (!strip.get()).then(|| format!("{:.1}px", of(rect.get())))
    };
    let corners =
        [(true, true), (false, true), (true, false), (false, false)].map(|(left, top)| {
            let grip = move || left == grip_left.get() && top == grip_top.get();
            view! {
                <div
                    class="pip-corner"
                    class:left=left
                    class:top=top
                    class:grip=grip
                    title="Drag to resize"
                    on:pointerdown=move |ev| start(ev, Some(Corner { left, top }))
                    on:pointermove=on_move
                    on:pointerup=on_end
                    on:pointercancel=on_end
                ></div>
            }
        });

    view! {
        <section
            class="pip-box"
            class:compact=move || compact.get()
            class:grip-left=move || grip_left.get()
            class:grip-top=move || grip_top.get()
            data-pip=kind.key()
            aria-label=name(kind)
            style:left=px(|r| r.left)
            style:top=px(|r| r.top)
            style:width=px(|r| r.w)
            style:height=px(|r| r.h)
            style:z-index=move || if front.get() == Some(kind) { "2" } else { "1" }
            on:pointerdown=move |_| front.set(Some(kind))
        >
            <header
                class="pip-head"
                on:pointerdown=move |ev| start(ev, None)
                on:pointermove=on_move
                on:pointerup=on_end
                on:pointercancel=on_end
            >
                <span class="pip-name">
                    {match name(kind).split_once(' ') {
                        // A narrow pulse box says "Pulse", so its time fits.
                        Some((first, more)) if kind == PipBox::Pulse => {
                            view! { {first}<span class="pip-name-more">" "{more}</span> }.into_any()
                        }
                        // And a narrow drawing box "Drawing".
                        Some(_) if kind == PipBox::Drawing => {
                            view! {
                                <span class="pip-name-more">{name(kind)}</span>
                                <span class="pip-name-short">"Drawing"</span>
                            }
                            .into_any()
                        }
                        _ => name(kind).into_any(),
                    }}
                </span>
                <span class="pip-detail">{move || detail.map(|d| d.get())}</span>
                {tools}
                <button
                    class="pip-close"
                    title="Close (reopen from the Overlays menu)"
                    aria-label=format!("Close {}", name(kind))
                    on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
                    on:click=move |_| kind.set_shown(state, false)
                >"\u{00d7}"</button>
            </header>
            <div class="pip-body">{children()}</div>
            {corners.collect_view()}
        </section>
    }
}

/// The boxes' rows in the Overlays menu.
#[component]
pub fn PipMenu() -> impl IntoView {
    let state = expect_context::<AppState>();
    let rows = PipBox::ALL.map(|b| {
        let on = move || b.shown(state);
        view! {
            <div class="overlay-row" class:on=on data-pip-row=b.key()>
                <button
                    class="overlay-row-switch"
                    role="switch"
                    aria-checked=move || on().to_string()
                    on:click=move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        b.set_shown(state, !untrack(on));
                    }
                >
                    <span class="overlay-row-text">
                        <span class="overlay-row-name">{name(b)}</span>
                        <span class="overlay-row-note">{note(b)}</span>
                    </span>
                    <span class="switch-mark"></span>
                </button>
                // The gear's space on the rows above, so the switches line up.
                <span class="overlay-row-settings-gap"></span>
            </div>
        }
    });
    view! {
        <div class="layer-panel-title pip-menu-title">"Picture in picture"</div>
        <div class="overlay-list">{rows.collect_view()}</div>
    }
}

/// Runs `step` every `tick_ms` until the component that called this is gone.
/// `step` is not started again before it has finished.
fn every<F, Fut>(tick_ms: i32, mut step: F)
where
    F: FnMut() -> Fut + 'static,
    Fut: std::future::Future<Output = ()> + 'static,
{
    let gone = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = StoredValue::new_local(gone.clone());
    on_cleanup(move || {
        flag.try_with_value(|f| f.set(true));
    });
    leptos::task::spawn_local(async move {
        while !gone.get() {
            step().await;
            crate::web_util::sleep_ms(tick_ms).await;
        }
    });
}

fn now_ms() -> f64 {
    js_sys::Date::now()
}
