//! Pictures of the recorders and microphones that a file's metadata names: a
//! small one beside each row in the Info tab, and a dialog with all of them,
//! larger. `js/device-view.js` draws them and handles turning them; which
//! drawing goes with which text is in `oversample_core::device_drawings`.

use crate::components::modal::Modal;
use crate::state::MetadataView;
use crate::web_util::call_js;
use leptos::prelude::*;
use oversample_core::device_drawings::{drawing_for, Drawing};
use send_wrapper::SendWrapper;
use std::sync::{Arc, Mutex};
use wasm_bindgen::prelude::*;

/// A drawing, and the metadata text it stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    drawing: Drawing,
    text: String,
}

impl Device {
    /// The model's name. For a drawing of a kind of device, the name in the file.
    fn name(&self) -> String {
        if self.drawing.typical {
            self.text.trim().to_string()
        } else {
            self.drawing.name.to_string()
        }
    }

    /// "Typical smartphone", when the drawing shows a kind of device.
    fn typical(&self) -> Option<String> {
        self.drawing
            .typical
            .then(|| format!("Typical {}", self.drawing.name))
    }

    /// "Song Meter Mini Bat", or "typical smartphone".
    fn pictured(&self) -> String {
        let typical = if self.drawing.typical { "typical " } else { "" };
        format!("{typical}{}", self.drawing.name)
    }

    /// "135 × 124 × 36 mm (W × H × D)". It starts with "Case" when the drawing has
    /// more than the case.
    fn size(&self) -> Option<String> {
        let [w, h, d] = self.drawing.size_mm?.map(|v| v.round());
        let case = if self.drawing.size_is_case {
            "Case "
        } else {
            ""
        };
        Some(format!("{case}{w} × {h} × {d}\u{a0}mm (W × H × D)"))
    }
}

/// The devices in the open dialog, and the one that was clicked.
#[derive(Clone, Debug)]
pub struct OpenDevices {
    devices: Vec<Device>,
    clicked: &'static str,
}

/// The pictures of one file's Info tab. Each device has one, beside the first
/// row that names it. A click on any of them opens a dialog with them all.
pub struct DevicePictures {
    /// The Original view has only what is in the file.
    off: bool,
    shown: Arc<Mutex<Vec<Device>>>,
    dialog: RwSignal<Option<OpenDevices>>,
}

impl DevicePictures {
    pub fn new(view_mode: MetadataView, dialog: RwSignal<Option<OpenDevices>>) -> Self {
        Self {
            off: view_mode == MetadataView::Original,
            shown: Default::default(),
            dialog,
        }
    }

    /// `row`, with a picture at its right when `text` names a device that has one.
    pub fn beside(&mut self, text: Option<&str>, row: impl IntoView + 'static) -> AnyView {
        match text.and_then(|t| self.picture(t)) {
            Some(picture) => view! { <div class="device-row">{picture}{row}</div> }.into_any(),
            None => row.into_any(),
        }
    }

    /// The picture alone, to go before the rows about the device. They wrap
    /// around it.
    pub fn picture(&mut self, text: &str) -> Option<AnyView> {
        let device = self.next(text)?;
        let clicked = device.drawing.id;
        let (shown, dialog) = (self.shown.clone(), self.dialog);
        let open = move |_| {
            let devices = shown.lock().map(|d| d.clone()).unwrap_or_default();
            dialog.set(Some(OpenDevices { devices, clicked }));
        };
        let (host, drawn) = mounted::<leptos::html::Button>(clicked);
        Some(
            view! {
                <button
                    node_ref=host
                    type="button"
                    class="device-picture"
                    hidden=move || !drawn.get()
                    title="Enlarge"
                    aria-label=format!("Enlarge picture: {}", device.pictured())
                    data-testid="device-picture"
                    data-device=clicked
                    on:click=open
                ><canvas></canvas></button>
            }
            .into_any(),
        )
    }

    fn next(&mut self, text: &str) -> Option<Device> {
        if self.off {
            return None;
        }
        let (drawing, _) = drawing_for(text)?;
        let mut shown = self.shown.lock().ok()?;
        if shown.iter().any(|d| d.drawing.id == drawing.id) {
            return None;
        }
        let device = Device {
            drawing,
            text: text.to_string(),
        };
        shown.push(device.clone());
        Some(device)
    }
}

/// Draws `id` in the element with this node ref, for as long as the calling
/// component is mounted. The signal is false when the browser has no WebGL 2.
fn mounted<E>(id: &'static str) -> (NodeRef<E>, RwSignal<bool>)
where
    E: leptos::html::ElementType + 'static,
    E::Output: JsCast + Clone + Into<JsValue> + 'static,
{
    let host = NodeRef::<E>::new();
    let drawn = RwSignal::new(true);
    let mounted: StoredValue<Option<SendWrapper<JsValue>>> = StoredValue::new(None);
    Effect::new(move |_| {
        let Some(el) = host.get() else { return };
        let el: JsValue = el.into();
        let ok = call_js("oversampleDevices", "mount", &[&el, &id.into()]);
        drawn.set(ok.is_some_and(|v| v.is_truthy()));
        mounted.set_value(Some(SendWrapper::new(el)));
    });
    on_cleanup(move || {
        if let Some(el) = mounted.try_update_value(Option::take).flatten() {
            call_js("oversampleDevices", "unmount", &[&el]);
        }
    });
    (host, drawn)
}

/// The dialog a click on a picture opens: every device that the file names, side
/// by side, or one above the other on a phone.
#[component]
pub fn DeviceDialog(open: RwSignal<Option<OpenDevices>>) -> impl IntoView {
    // The keyboard focus goes back to the picture. The panel may have made a new
    // one in the meantime.
    let close = move |clicked: &str| {
        open.set(None);
        let picture = document()
            .query_selector(&format!(".device-picture[data-device=\"{clicked}\"]"))
            .ok()
            .flatten()
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok());
        if let Some(el) = picture {
            let _ = el.focus();
        }
    };
    // In a portal on <body>: a closed sidebar is hidden on phones, and the
    // dialog must not go with it.
    move || {
        open.get().map(|OpenDevices { devices, clicked }| {
            let devices = StoredValue::new(devices);
            view! {
                <leptos::portal::Portal>
                    <Modal
                        title="Recording equipment"
                        on_close=move |_| close(clicked)
                        class="device-dialog"
                    >
                        <div class="modal-body" style=format!("--devices: {}", devices.with_value(Vec::len))>
                            {devices.get_value().into_iter().map(|d| view! { <DeviceFigure device=d /> }).collect_view()}
                        </div>
                    </Modal>
                </leptos::portal::Portal>
            }
        })
    }
}

#[component]
fn DeviceFigure(device: Device) -> impl IntoView {
    let (host, _) = mounted::<leptos::html::Div>(device.drawing.id);
    view! {
        <figure data-testid="device-figure" data-device=device.drawing.id>
            <div class="device-view-area">
                <div
                    node_ref=host
                    class="device-view"
                    tabindex="0"
                    role="img"
                    aria-label=format!("Drawing: {}. Left and right arrow keys turn it.", device.pictured())
                    title="Drag to turn"
                ><canvas></canvas></div>
            </div>
            <figcaption>
                <div class="device-name">{device.name()}</div>
                {device.typical().map(|t| view! { <div class="device-typical">{t}</div> })}
                {device.size().map(|s| view! { <div class="device-size">{s}</div> })}
            </figcaption>
        </figure>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Device {
        Device {
            drawing: drawing_for(text).unwrap().0,
            text: text.to_string(),
        }
    }

    #[test]
    fn captions_read_naturally() {
        let caption = |t: &str| {
            let d = of(t);
            (d.name(), d.typical(), d.pictured())
        };
        let s = String::from;
        assert_eq!(
            caption("Petterson D1000"),
            (s("Pettersson D1000X"), None, s("Pettersson D1000X"))
        );
        assert_eq!(
            caption("iPhone 13"),
            (
                s("iPhone 13"),
                Some(s("Typical smartphone")),
                s("typical smartphone")
            )
        );
        assert_eq!(
            caption("Clippy XLR EM272Z1").1.as_deref(),
            Some("Typical miniature microphone with XLR plug")
        );
    }

    #[test]
    fn sizes_say_when_they_are_the_case_only() {
        let size = |size_mm, size_is_case| {
            let mut d = of("Zoom H5");
            (d.drawing.size_mm, d.drawing.size_is_case) = (Some(size_mm), size_is_case);
            d.size().unwrap()
        };
        assert_eq!(
            size([134.6, 124.4, 35.5], false),
            "135 × 124 × 36\u{a0}mm (W × H × D)"
        );
        assert_eq!(
            size([80.0, 170.0, 35.0], true),
            "Case 80 × 170 × 35\u{a0}mm (W × H × D)"
        );
        assert_eq!(of("iPhone 13").size(), None);
    }

    #[test]
    fn each_device_has_one_picture() {
        let pictures = |view| DevicePictures {
            off: view == MetadataView::Original,
            shown: Default::default(),
            dialog: RwSignal::new(None),
        };
        let mut d = pictures(MetadataView::Formatted);
        assert!(d.next("Echo Meter Touch 2").is_some());
        assert!(d.next("built-in").is_none());
        assert!(d.next("Wildlife Acoustics Echo Meter Touch 2").is_none());
        assert!(d.next("Samsung J4+").is_some());
        assert_eq!(d.shown.lock().unwrap().len(), 2);
        assert!(pictures(MetadataView::Original).next("Zoom H5").is_none());
    }
}
