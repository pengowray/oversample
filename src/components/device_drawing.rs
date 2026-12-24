//! Pictures of the recorders and microphones that a file's metadata names: a
//! small one beside each row in the Info tab, and a dialog with all of them,
//! larger. A microphone that is part of the recorder has no picture in the tab:
//! its name opens the dialog, which shows where it is. `js/device-view.js` draws them and handles turning them; which
//! drawing goes with which text is in `oversample_core::device_drawings`.

use crate::components::modal::Modal;
use crate::state::MetadataView;
use crate::web_util::call_js;
use leptos::prelude::*;
use oversample_core::device_drawings::{drawing_for, own_mic, Drawing};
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

/// The devices one file names, in the order of their rows.
#[derive(Clone, Debug, Default)]
struct Devices {
    list: Vec<Device>,
    /// The drawing whose microphone the file's is.
    marked: Option<&'static str>,
}

/// The devices in the open dialog, and the `data-device` of the one that was
/// clicked.
#[derive(Clone, Debug)]
pub struct OpenDevices {
    devices: Devices,
    clicked: &'static str,
}

/// The `data-device` of a microphone's name that opens the dialog.
const OWN_MIC: &str = "own-mic";

/// The pictures of one file's Info tab. Each device has one, beside the first
/// row that names it. A click on any of them opens a dialog with them all.
pub struct DevicePictures {
    /// The Original view has only what is in the file.
    off: bool,
    shown: Arc<Mutex<Devices>>,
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
        let open = self.opens(clicked);
        let (host, drawn) = mounted::<leptos::html::Button>(clicked, false);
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

    /// The name of a microphone that is part of the recorder ("built-in", "MEMS"),
    /// as a button that opens the dialog. For a row after the recorder's. `None`
    /// when the dialog would show nothing about it.
    pub fn own_mic(&mut self, text: &str) -> Option<AnyView> {
        self.add_own_mic(text, |id| {
            call_js("oversampleDevices", "hasMic", &[&id.into()]).is_some_and(|v| v.is_truthy())
        })?;
        Some(
            view! {
                <button
                    type="button"
                    class="device-mic-name"
                    title="Show the microphone"
                    aria-label=format!("{}. Show the microphone", text.trim())
                    data-testid="device-mic-name"
                    data-device=OWN_MIC
                    on:click=self.opens(OWN_MIC)
                >{text.to_string()}</button>
            }
            .into_any(),
        )
    }

    /// Opens the dialog, from the element with this `data-device`.
    fn opens(&self, clicked: &'static str) -> impl Fn(web_sys::MouseEvent) + 'static {
        let (shown, dialog) = (self.shown.clone(), self.dialog);
        move |_| {
            let devices = shown.lock().map(|d| d.clone()).unwrap_or_default();
            dialog.set(Some(OpenDevices { devices, clicked }));
        }
    }

    /// `has_mic`: whether a drawing says where its microphone is.
    fn add_own_mic(&mut self, text: &str, has_mic: impl Fn(&str) -> bool) -> Option<()> {
        if self.off {
            return None;
        }
        let mut shown = self.shown.lock().ok()?;
        let recorder = shown.list.first().map(|d| d.drawing);
        let mic = own_mic(text, recorder.as_ref())?;
        let marked = recorder
            .filter(|r| mic.in_recorder && has_mic(r.id))
            .map(|r| r.id);
        if marked.is_none() && mic.capsule.is_none() {
            return None;
        }
        shown.marked = marked;
        if let Some(drawing) = mic.capsule {
            shown.list.push(Device {
                drawing,
                text: text.to_string(),
            });
        }
        Some(())
    }

    fn next(&mut self, text: &str) -> Option<Device> {
        if self.off {
            return None;
        }
        let (drawing, _) = drawing_for(text)?;
        let mut shown = self.shown.lock().ok()?;
        if shown.list.iter().any(|d| d.drawing.id == drawing.id) {
            return None;
        }
        let device = Device {
            drawing,
            text: text.to_string(),
        };
        shown.list.push(device.clone());
        Some(device)
    }
}

/// Draws `id` in the element with this node ref, for as long as the calling
/// component is mounted, with a ring around its microphone when `mark_mic`. The
/// signal is false when the browser has no WebGL 2.
fn mounted<E>(id: &'static str, mark_mic: bool) -> (NodeRef<E>, RwSignal<bool>)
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
        let ok = call_js(
            "oversampleDevices",
            "mount",
            &[&el, &id.into(), &mark_mic.into()],
        );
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
    // The keyboard focus goes back to what was clicked. The panel may have made it
    // again in the meantime.
    let close = move |clicked: &str| {
        open.set(None);
        let picture = document()
            .query_selector(&format!(".right-sidebar button[data-device=\"{clicked}\"]"))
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
            let Devices { list, marked } = devices;
            let count = list.len();
            let list = StoredValue::new(list);
            view! {
                <leptos::portal::Portal>
                    <Modal
                        title="Recording equipment"
                        on_close=move |_| close(clicked)
                        class="device-dialog"
                    >
                        <div class="modal-body" class:marks-mic=marked.is_some() style=format!("--devices: {count}")>
                            {list.get_value().into_iter().map(|d| {
                                let mark_mic = marked == Some(d.drawing.id);
                                view! { <DeviceFigure device=d mark_mic=mark_mic /> }
                            }).collect_view()}
                        </div>
                    </Modal>
                </leptos::portal::Portal>
            }
        })
    }
}

#[component]
fn DeviceFigure(
    device: Device,
    /// The file's microphone is the one on this device.
    mark_mic: bool,
) -> impl IntoView {
    let (host, _) = mounted::<leptos::html::Div>(device.drawing.id, mark_mic);
    let mic = if mark_mic {
        ", with its microphone marked"
    } else {
        ""
    };
    view! {
        <figure class:device-capsule=device.drawing.capsule data-testid="device-figure" data-device=device.drawing.id>
            <div class="device-view-area">
                <div
                    node_ref=host
                    class="device-view"
                    tabindex="0"
                    role="img"
                    aria-label=format!("Drawing: {}{mic}. Left and right arrow keys turn it.", device.pictured())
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
        assert_eq!(d.shown.lock().unwrap().list.len(), 2);
        assert!(pictures(MetadataView::Original).next("Zoom H5").is_none());
    }

    #[test]
    fn a_recorders_own_microphone_is_in_the_dialog() {
        let read = |view, device: &str, mic: &str| {
            let mut p = DevicePictures {
                off: view == MetadataView::Original,
                shown: Default::default(),
                dialog: RwSignal::new(None),
            };
            p.next(device);
            p.add_own_mic(mic, |id| id != "anabat-walkabout")?;
            let shown = p.shown.lock().unwrap();
            let ids: Vec<_> = shown.list.iter().map(|d| d.drawing.id).collect();
            Some((shown.marked, ids.join(" ")))
        };
        let formatted = |device, mic| read(MetadataView::Formatted, device, mic);
        assert_eq!(
            formatted("AudioMoth 1.2.0", "MEMS"),
            Some((Some("audiomoth"), "audiomoth mems-chip".into()))
        );
        assert_eq!(
            formatted("Song Meter Mini Bat 2", "built-in"),
            Some((Some("sm-mini-bat-2"), "sm-mini-bat-2".into()))
        );
        // Drawings that don't say where the microphone is.
        assert_eq!(
            formatted("Titley Walkabout", "Knowles FG"),
            Some((None, "anabat-walkabout electret-capsule".into()))
        );
        assert_eq!(formatted("Titley Walkabout", "built-in"), None);
        assert_eq!(read(MetadataView::Original, "AudioMoth", "MEMS"), None);
    }
}
