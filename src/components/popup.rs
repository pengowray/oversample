//! Viewport-aware popup positioning.
//!
//! `PopupPanel` portals its content to `<body>` (`panel_parent`) and computes placement against
//! the viewport: flip to the opposite side when the preferred side has no
//! room, shift along the cross-axis to stay on-screen, and cap `max-height`
//! to the remaining space. It places the popup again when the window or the
//! popup's own content changes size. This replaces the ad-hoc `position: absolute` +
//! fixed pixel offsets pattern that broke on narrow viewports (notably
//! Android portrait) when neither below-left nor below-right had room.
//!
//! Why portals: previously, popups lived inside the trigger's parent (e.g.
//! `.hearing-bar`), which meant any clipping ancestor or z-index neighbour
//! could cover them. Portalling to `<body>` cuts that knot — popups always
//! sit above everything else.

use leptos::portal::Portal;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Side {
    Below,
    Above,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Align {
    /// Align popup's left edge with anchor's left edge.
    Start,
    /// Align popup's right edge with anchor's right edge.
    End,
}

/// Resolved placement, in viewport coordinates (suitable for `position: fixed`).
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub left: f64,
    pub top: f64,
    pub max_width: f64,
    pub max_height: f64,
}

/// Pure positioning math. Inputs are in viewport-relative CSS pixels.
///
/// `anchor` is `(left, top, right, bottom)`. `margin` is the gap between the
/// anchor edge and the popup along the chosen side. `edge_pad` is the minimum
/// gap between the popup and any viewport edge.
pub fn compute_placement(
    anchor: (f64, f64, f64, f64),
    panel_size: (f64, f64),
    viewport: (f64, f64),
    preferred_side: Side,
    preferred_align: Align,
    margin: f64,
    edge_pad: f64,
) -> Placement {
    let (a_left, a_top, a_right, a_bottom) = anchor;
    let (p_w, p_h) = panel_size;
    let (v_w, v_h) = viewport;

    // Flip: stick with the preferred side if it fits, otherwise pick the side
    // with more room.
    let space_below = (v_h - a_bottom - edge_pad).max(0.0);
    let space_above = (a_top - edge_pad).max(0.0);
    let needed = p_h + margin;
    let resolved_side = match preferred_side {
        Side::Below if space_below >= needed => Side::Below,
        Side::Above if space_above >= needed => Side::Above,
        _ => {
            if space_below >= space_above {
                Side::Below
            } else {
                Side::Above
            }
        }
    };

    let (top, side_space) = match resolved_side {
        Side::Below => (a_bottom + margin, space_below - margin),
        Side::Above => {
            let h = p_h.min((space_above - margin).max(0.0));
            (a_top - margin - h, space_above - margin)
        }
    };
    let max_height = side_space.max(0.0);

    let raw_left = match preferred_align {
        Align::Start => a_left,
        Align::End => a_right - p_w,
    };
    let max_left = (v_w - p_w - edge_pad).max(edge_pad);
    let left = raw_left.clamp(edge_pad, max_left);
    let max_width = (v_w - 2.0 * edge_pad).max(0.0);

    // Keep the whole panel on screen. An anchor can be off screen (the phone
    // mode list while its sheet is closed), and "above" it is then still
    // below the bottom edge.
    let max_height = max_height.min((v_h - 2.0 * edge_pad).max(0.0));
    let lowest_top = (v_h - edge_pad - p_h.min(max_height)).max(edge_pad);
    let top = top.clamp(edge_pad, lowest_top);

    Placement {
        left,
        top,
        max_width,
        max_height,
    }
}

/// Placement beside a column of buttons that ends at `column_right`: to the
/// right of it, level with the anchor's top and moved up as far as the panel
/// needs. Above and below a button in the middle of a sideways phone's column
/// there is room for a few rows only.
fn placement_beside(
    column_right: f64,
    anchor_top: f64,
    panel_h: f64,
    (v_w, v_h): (f64, f64),
    margin: f64,
    edge_pad: f64,
) -> Placement {
    let max_height = (v_h - 2.0 * edge_pad).max(0.0);
    let lowest_top = (v_h - edge_pad - panel_h.min(max_height)).max(edge_pad);
    let left = column_right + margin;
    Placement {
        left,
        top: anchor_top.clamp(edge_pad, lowest_top),
        max_width: (v_w - left - edge_pad).max(0.0),
        max_height,
    }
}

/// Placement beside a picture-in-picture box that is from `left` to `right`, on
/// the side with more room: the panel then leaves the box's picture in view.
/// `None` when it is wider than that room.
fn placement_beside_box(
    (left, right): (f64, f64),
    anchor_top: f64,
    (p_w, p_h): (f64, f64),
    (v_w, v_h): (f64, f64),
    margin: f64,
    edge_pad: f64,
) -> Option<Placement> {
    if v_w - right >= left {
        let p = placement_beside(right, anchor_top, p_h, (v_w, v_h), margin, edge_pad);
        return (p.max_width >= p_w).then_some(p);
    }
    let room = left - margin - edge_pad;
    let p = placement_beside(0.0, anchor_top, p_h, (v_w, v_h), 0.0, edge_pad);
    (room >= p_w).then_some(Placement {
        left: left - margin - p_w,
        max_width: room,
        ..p
    })
}

/// The observer of an open panel's size, with the callback it calls, kept
/// until the panel closes.
type PanelObserver =
    std::rc::Rc<std::cell::RefCell<Option<(web_sys::ResizeObserver, Closure<dyn Fn()>)>>>;

/// Schedule `cb` to run on the next animation frame. The closure is consumed.
fn raf_once<F: FnOnce() + 'static>(cb: F) {
    let Some(win) = web_sys::window() else { return };
    let closure = Closure::once_into_js(cb);
    let _ = win.request_animation_frame(closure.unchecked_ref());
}

/// Add a window resize listener; the returned `i32` is a handle the caller can
/// use with `remove_event_listener_with_callback_and_event_listener_options`
/// (we don't bother with cleanup here because popups close on outside-click
/// and the listener leak is bounded by the number of distinct popup
/// instances — tiny in practice).
fn add_resize_listener<F: Fn() + 'static>(cb: F) -> Option<(web_sys::Window, Closure<dyn Fn()>)> {
    let win = web_sys::window()?;
    let closure = Closure::wrap(Box::new(cb) as Box<dyn Fn()>);
    win.add_event_listener_with_callback("resize", closure.as_ref().unchecked_ref())
        .ok()?;
    Some((win, closure))
}

/// Where an open panel goes in the page: the end of `<body>`, or the full-screen element when
/// its button is in that. Chrome draws a popover outside the full-screen element over it, but
/// gives every press on it to the full-screen element.
fn panel_parent(anchor: NodeRef<leptos::html::Div>) -> Option<web_sys::Element> {
    let full = document().fullscreen_element();
    let inside = |full: &web_sys::Element| {
        anchor
            .get_untracked()
            .is_some_and(|a| full.contains(Some(a.as_ref())))
    };
    full.filter(inside)
        .or_else(|| document().body().map(Into::into))
}

/// A picture-in-picture box that fills the window or the screen is over the whole page, also
/// over this panel at the end of `<body>`. The panel of a button in it becomes a popover too,
/// which is over all that was shown before it.
fn put_over_popover(anchor: NodeRef<leptos::html::Div>, panel: NodeRef<leptos::html::Div>) {
    let (Some(Some(anchor)), Some(Some(panel))) =
        (anchor.try_get_untracked(), panel.try_get_untracked())
    else {
        return;
    };
    // Browsers without popovers don't know the first of these.
    let inside = |of: &str| anchor.closest(of).ok().flatten().is_some();
    if !inside(":popover-open") && !inside(":fullscreen") {
        return;
    }
    let _ = panel.set_attribute("popover", "manual");
    let show = js_sys::Reflect::get(&panel, &"showPopover".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok());
    let shown = show.is_some_and(|show| show.call0(&panel).is_ok());
    if !shown {
        let _ = panel.remove_attribute("popover");
    }
}

/// Smart popup wrapper. The caller supplies a `NodeRef` pointing at the
/// anchor element (typically the trigger button or its row container) and a
/// signal for open/closed.
///
/// When `is_open` is true, the children are rendered into a portal
/// (`panel_parent`) at a viewport-aware position. The popup re-measures while open
/// when the window is resized or its own content changes size (a row that
/// gets longer, a list that fills in). When `is_open` is false, the portal is
/// unmounted.
///
/// `extra_style` is appended to the inline style on the popup `<div>` (useful
/// for `min-width`, etc.). `class` defaults to `"layer-panel"` so the popup
/// inherits the existing visual style.
#[component]
pub fn PopupPanel(
    is_open: Signal<bool>,
    anchor: NodeRef<leptos::html::Div>,
    #[prop(default = Side::Below)] preferred_side: Side,
    #[prop(default = Align::Start)] preferred_align: Align,
    #[prop(default = "")] extra_style: &'static str,
    #[prop(default = "layer-panel")] class: &'static str,
    children: ChildrenFn,
) -> impl IntoView {
    let placement: RwSignal<Option<Placement>> = RwSignal::new(None);
    let panel_ref = NodeRef::<leptos::html::Div>::new();

    // Measurement: runs once the panel is mounted (on rAF after is_open flips),
    // and again while open on every window resize and every change of the
    // panel's own size.
    let measure = move || {
        // `try_get_untracked`: `measure` is deferred via a leaked `raf_once` (and
        // re-run from the resize listener), so it can fire after PopupPanel is
        // disposed, which disposes these NodeRefs. The outer `Some` guards
        // disposal; the inner guards the element not being mounted yet.
        let Some(Some(anchor_el)) = anchor.try_get_untracked() else {
            return;
        };
        let Some(Some(panel_el)) = panel_ref.try_get_untracked() else {
            return;
        };
        let Some(win) = web_sys::window() else { return };

        let a = anchor_el.get_bounding_client_rect();
        let p = panel_el.get_bounding_client_rect();

        let v_w = win
            .inner_width()
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let v_h = win
            .inner_height()
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);

        // On a phone held sideways the bottom toolbar is a column at the left.
        let column = anchor_el
            .closest(".app.sideways .bottom-toolbar")
            .ok()
            .flatten();
        // A picture-in-picture box with too little room over it for the panel.
        let beside_box = anchor_el
            .closest(".pip-box")
            .ok()
            .flatten()
            .filter(|_| a.top() < p.height() + 8.0)
            .and_then(|b| {
                let b = b.get_bounding_client_rect();
                placement_beside_box(
                    (b.left(), b.right()),
                    a.top(),
                    (p.width(), p.height()),
                    (v_w, v_h),
                    4.0,
                    4.0,
                )
            });
        let resolved = match (column, beside_box) {
            (None, Some(placement)) => placement,
            (Some(column), _) => placement_beside(
                column.get_bounding_client_rect().right(),
                a.top(),
                p.height(),
                (v_w, v_h),
                4.0,
                4.0,
            ),
            (None, None) => compute_placement(
                (a.left(), a.top(), a.right(), a.bottom()),
                (p.width(), p.height()),
                (v_w, v_h),
                preferred_side,
                preferred_align,
                4.0,
                4.0,
            ),
        };
        placement.set(Some(resolved));
    };

    Effect::new(move |_| {
        if !is_open.get() {
            placement.set(None);
            return;
        }
        // A press on the anchor is not a press outside the menu (`press_outside_closes`).
        if let Some(anchor) = anchor.get_untracked() {
            let _ = anchor.set_attribute("data-menu-open", "");
            let anchor = send_wrapper::SendWrapper::new(anchor);
            Owner::on_cleanup(move || {
                let _ = anchor.remove_attribute("data-menu-open");
            });
        }
        // Defer one frame so the portal has actually mounted the children.
        // Then watch the panel's size: content that grows after the first
        // placement (a button whose label gets longer, a list that fills in)
        // would otherwise run past the edge of a narrow screen, because the
        // popup stayed where its first, smaller size put it.
        let observer: PanelObserver = Default::default();
        let observer_slot = observer.clone();
        raf_once(move || {
            put_over_popover(anchor, panel_ref);
            measure();
            let Some(Some(panel_el)) = panel_ref.try_get_untracked() else {
                return;
            };
            // Closed before this frame: the cleanup below has run and dropped
            // its copy, so nothing would disconnect an observer made now.
            if std::rc::Rc::strong_count(&observer_slot) < 2 {
                return;
            }
            let on_resize = Closure::wrap(Box::new(move || raf_once(measure)) as Box<dyn Fn()>);
            if let Ok(ro) = web_sys::ResizeObserver::new(on_resize.as_ref().unchecked_ref()) {
                ro.observe(&panel_el);
                *observer_slot.borrow_mut() = Some((ro, on_resize));
            }
        });
        let observer = send_wrapper::SendWrapper::new(observer);
        Owner::on_cleanup(move || {
            if let Some((ro, _on_resize)) = observer.take().borrow_mut().take() {
                ro.disconnect();
            }
        });
        // Attach a resize listener for the lifetime of this open state.
        // SendWrapper is needed because wasm-bindgen Closure is !Send (which
        // is irrelevant on single-threaded WASM but is enforced by Leptos's
        // cleanup API). When is_open flips back to false the effect re-runs
        // and the cleanup fires.
        if let Some((win, closure)) = add_resize_listener(move || {
            raf_once(measure);
        }) {
            let pair = send_wrapper::SendWrapper::new((win, closure));
            Owner::on_cleanup(move || {
                let (win, closure) = pair.take();
                let _ = win.remove_event_listener_with_callback(
                    "resize",
                    closure.as_ref().unchecked_ref(),
                );
            });
        }
    });

    // Stash children in a StoredValue so we can call them from inside the
    // `Show`/`Portal` reactive closures without tripping the FnOnce-vs-Fn
    // capture rules in the `view!` macro expansion.
    let children = StoredValue::new(children);

    view! {
        <Show when=move || is_open.get() fallback=|| ()>
            <Portal mount=panel_parent(anchor).expect("a page with a body")>
                <div
                    node_ref=panel_ref
                    class=class
                    style=move || match placement.get() {
                        Some(p) => format!(
                            "position: fixed; left: {}px; top: {}px; max-width: {}px; max-height: {}px; {extra_style}",
                            p.left, p.top, p.max_width, p.max_height,
                        ),
                        // Render off-screen for the first paint so we can
                        // measure intrinsic size without a visible flash at
                        // the wrong position.
                        None => format!(
                            "position: fixed; left: -9999px; top: -9999px; visibility: hidden; {extra_style}"
                        ),
                    }
                >
                    {move || children.with_value(|c| c())}
                </div>
            </Portal>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_beside_a_box_is_on_the_side_with_more_room() {
        let beside = |at, panel, view| {
            placement_beside_box(at, 30.0, panel, view, 4.0, 4.0).map(|p| (p.left, p.top))
        };
        let view = (1440.0, 900.0);
        assert_eq!(beside((300.0, 640.0), (300.0, 380.0), view), Some((644.0, 30.0)));
        assert_eq!(beside((900.0, 1240.0), (300.0, 380.0), view), Some((596.0, 30.0)));
        // On a sideways phone it has the height of the screen.
        assert_eq!(beside((600.0, 800.0), (300.0, 388.0), (812.0, 375.0)), Some((296.0, 4.0)));
        // As wide as a phone's screen: no room.
        assert_eq!(beside((4.0, 371.0), (300.0, 380.0), (375.0, 812.0)), None);
    }

    #[test]
    fn a_panel_beside_a_column_has_the_whole_height() {
        // An 800 x 336 phone, a 108 px column, the lowest button.
        let p = placement_beside(108.0, 280.0, 240.0, (800.0, 336.0), 4.0, 4.0);
        assert_eq!((p.left, p.top), (112.0, 92.0));
        assert_eq!((p.max_width, p.max_height), (684.0, 328.0));
        // A panel higher than the window starts at the top.
        assert_eq!(
            placement_beside(108.0, 100.0, 700.0, (800.0, 336.0), 4.0, 4.0).top,
            4.0
        );
    }

    #[test]
    fn a_panel_above_an_off_screen_anchor_stays_on_screen() {
        // A 375 x 812 phone, the anchor below the bottom edge at y 876.
        let p = compute_placement(
            (9.0, 876.0, 366.0, 1163.0),
            (357.0, 500.0),
            (375.0, 812.0),
            Side::Above,
            Align::Start,
            4.0,
            4.0,
        );
        assert!(p.top >= 4.0);
        assert!(p.top + 500.0 <= 812.0 - 4.0 + 1e-9, "top {}", p.top);
        assert!(p.max_height <= 804.0);
    }
}
