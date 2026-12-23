//! The Info tab's drawing of a recorder or microphone that the metadata
//! names. `js/device-view.js` draws it and handles turning it; which drawing
//! goes with which text is in `oversample_core::device_drawings`.

use crate::web_util::call_js;
use leptos::prelude::*;
use oversample_core::device_drawings::{drawing_for, Drawing};
use send_wrapper::SendWrapper;
use wasm_bindgen::prelude::*;

/// "135 × 124 × 36 mm": width, height and depth. "Case 80 × 170 × 35 mm" when
/// the drawing has more than the case.
fn size_text(size: [f32; 3], is_case: bool) -> String {
    let [w, h, d] = size.map(|v| v.round());
    let case = if is_case { "Case " } else { "" };
    format!("{case}{w} × {h} × {d}\u{a0}mm")
}

/// "Typical shotgun microphone", or the model's name when the row above gives
/// only part of it.
fn caption(drawing: &Drawing, row_gives_name: bool) -> Option<String> {
    if drawing.typical {
        Some(format!("Typical {}", drawing.name))
    } else {
        (!row_gives_name).then(|| drawing.name.to_string())
    }
}

/// "Drawing of a Song Meter Mini Bat. Left and right arrow keys turn it."
fn aria_label(drawing: &Drawing) -> String {
    let typical = if drawing.typical { "typical " } else { "" };
    let article = match drawing.name.chars().next() {
        Some(c) if !drawing.typical && "AEIOU".contains(c.to_ascii_uppercase()) => "an",
        _ => "a",
    };
    format!(
        "Drawing of {article} {typical}{}. Left and right arrow keys turn it.",
        drawing.name
    )
}

/// The drawings of one file's Info tab. Each device is drawn once, under the
/// first row that names it.
#[derive(Default)]
pub struct DeviceDrawings {
    shown: Vec<&'static str>,
}

impl DeviceDrawings {
    /// The drawing to put under a row whose text is `text`, or under a group of
    /// rows whose texts together are `text`.
    pub fn under(&mut self, text: &str) -> Option<AnyView> {
        let (drawing, row_gives_name) = self.next(text)?;
        Some(view! { <DeviceDrawing drawing=drawing row_gives_name=row_gives_name /> }.into_any())
    }

    fn next(&mut self, text: &str) -> Option<(Drawing, bool)> {
        let found = drawing_for(text)?;
        if self.shown.contains(&found.0.id) {
            return None;
        }
        self.shown.push(found.0.id);
        Some(found)
    }
}

#[component]
fn DeviceDrawing(drawing: Drawing, row_gives_name: bool) -> impl IntoView {
    let canvas = NodeRef::<leptos::html::Canvas>::new();
    // False when the browser has no WebGL 2: then there is no caption either.
    let drawn = RwSignal::new(true);
    let mounted: StoredValue<Option<SendWrapper<JsValue>>> = StoredValue::new(None);
    Effect::new(move |_| {
        let Some(el) = canvas.get() else { return };
        let el: JsValue = el.into();
        let ok = call_js("oversampleDevices", "mount", &[&el, &drawing.id.into()]);
        drawn.set(ok.is_some_and(|v| v.is_truthy()));
        mounted.set_value(Some(SendWrapper::new(el)));
    });
    on_cleanup(move || {
        if let Some(el) = mounted.try_update_value(Option::take).flatten() {
            call_js("oversampleDevices", "unmount", &[&el]);
        }
    });
    let name = caption(&drawing, row_gives_name)
        .map(|n| view! { <span class="device-drawing-name">{n}</span> });
    let size = drawing.size_mm.map(|s| {
        view! {
            <span class="device-drawing-size" title="Width × height × depth">{size_text(s, drawing.size_is_case)}</span>
        }
    });
    view! {
        <figure class="device-drawing" hidden=move || !drawn.get() data-testid="device-drawing" data-device=drawing.id>
            <canvas
                node_ref=canvas
                tabindex="0"
                role="img"
                aria-label=aria_label(&drawing)
                title="Drag to turn"
            ></canvas>
            <figcaption>{name}{size}</figcaption>
        </figure>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> (Drawing, bool) {
        drawing_for(text).unwrap()
    }

    #[test]
    fn captions_read_naturally() {
        assert_eq!(
            size_text([134.6, 124.4, 35.5], false),
            "135 × 124 × 36\u{a0}mm"
        );
        assert_eq!(
            size_text([80.0, 170.0, 35.0], true),
            "Case 80 × 170 × 35\u{a0}mm"
        );
        let cap = |t: &str| {
            let (d, full) = of(t);
            caption(&d, full)
        };
        assert_eq!(cap("Song Meter Mini Bat"), None);
        assert_eq!(cap("Petterson D1000").as_deref(), Some("Pettersson D1000X"));
        assert_eq!(cap("iPhone 13").as_deref(), Some("Typical smartphone"));
    }

    #[test]
    fn labels_read_naturally() {
        let label = |t: &str| aria_label(&of(t).0);
        assert_eq!(
            label("Song Meter Mini Bat"),
            "Drawing of a Song Meter Mini Bat. Left and right arrow keys turn it."
        );
        assert_eq!(
            label("Olympus LS-5"),
            "Drawing of an Olympus LS-5. Left and right arrow keys turn it."
        );
        assert_eq!(
            label("Sennheiser MKH416"),
            "Drawing of a typical shotgun microphone. Left and right arrow keys turn it."
        );
    }

    #[test]
    fn each_device_is_drawn_once() {
        let mut d = DeviceDrawings::default();
        assert!(d.next("Echo Meter Touch 2").is_some());
        assert!(d.next("built-in").is_none());
        assert!(d.next("Wildlife Acoustics Echo Meter Touch 2").is_none());
        assert!(d.next("Samsung J4+").is_some());
    }
}
