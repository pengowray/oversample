//! Pictures of the recorders and microphones that a file's metadata names: a
//! small one beside each row in the Info tab, the recorder's also in the Data
//! analysis tab, and a dialog with all of them, larger. A microphone that is part of
//! the recorder has no picture in the tab.
//! The dialog shows where it is on the recorder and what it looks like.
//! `js/device-view.js` draws them and handles turning them; which drawing goes with
//! which text is in `oversample_core::device_drawings`.

use crate::components::modal::Modal;
use crate::state::{LoadedFile, MetadataView};
use crate::web_util::call_js;
use leptos::prelude::*;
use oversample_core::device_drawings::{drawing_for, own_mic, unnamed_mic, Capsule, Drawing};
use send_wrapper::SendWrapper;
use std::sync::{Arc, Mutex};
use wasm_bindgen::prelude::*;

/// A drawing, and the metadata text it stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    drawing: Drawing,
    text: String,
    /// As in [`Capsule::version`].
    version: Option<&'static str>,
}

impl Device {
    /// The microphone inside a recorder. `text` is what the file calls it, or empty.
    fn capsule(capsule: Capsule, text: &str) -> Self {
        let named = !text.trim().is_empty();
        Self {
            drawing: capsule.drawing,
            text: if named { text } else { "Built-in microphone" }.to_string(),
            version: capsule.version,
        }
    }

    /// The model's name. For a microphone inside a recorder or a drawing of a kind
    /// of device, the name in the file.
    fn name(&self) -> String {
        if self.drawing.typical || self.drawing.capsule {
            self.text.trim().to_string()
        } else {
            self.drawing.name.to_string()
        }
    }

    /// "Typical smartphone", when the drawing shows a kind of device. For a
    /// microphone inside a recorder, the part's name.
    fn detail(&self) -> Option<String> {
        let Drawing { name, typical, .. } = self.drawing;
        if typical {
            return Some(format!("Typical {name}"));
        }
        self.drawing.capsule.then(|| name.to_string())
    }

    /// "Used in AudioMoth 1.2.0".
    fn used_in(&self) -> Option<String> {
        self.version.map(|v| format!("Used in {v}"))
    }

    /// "Song Meter Mini Bat", or "typical smartphone".
    fn pictured(&self) -> String {
        let typical = if self.drawing.typical { "typical " } else { "" };
        format!("{typical}{}", self.drawing.name)
    }

    /// "135 × 124 × 36 mm (W × H × D)". It starts with "Case" when the drawing has
    /// more than the case. A microphone's own size has tenths of a millimetre.
    fn size(&self) -> Option<String> {
        let steps = if self.drawing.capsule { 10.0 } else { 1.0 };
        let [w, h, d] = self.drawing.size_mm?.map(|v| (v * steps).round() / steps);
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
    /// The file's Microphone row, when it has one.
    mic: Option<String>,
}

impl Devices {
    /// Adds the microphone inside the recorder, and returns the drawing to mark it
    /// on. `has_mic` is whether a drawing says where its microphone is.
    fn add_own_mic(&mut self, has_mic: impl Fn(&str) -> bool) -> Option<&'static str> {
        let text = self.mic.as_deref().unwrap_or_default().trim();
        let in_row = own_mic(text, self.list.first().map(|d| d.text.as_str()));
        let (device, mic) = match in_row {
            Some(mic) => (self.list.first(), mic),
            // The row names a microphone that is not in the recorder. When it is a
            // device itself, such as a USB microphone, there is one inside that.
            None => {
                let named = drawing_for(text).map(|(d, _)| d.id);
                let device = self
                    .list
                    .last()
                    .filter(|d| text.is_empty() || named == Some(d.drawing.id))?;
                (Some(device), unnamed_mic(&device.text)?)
            }
        };
        let marked = device
            .filter(|_| mic.in_recorder)
            .map(|d| d.drawing.id)
            .filter(|id| has_mic(id));
        if let Some(capsule) = mic.capsule {
            // "Pettersson u384" is the name of the device, not of what is in it.
            let names_device = drawing_for(text).is_some();
            let text = if names_device { "" } else { text };
            self.list.push(Device::capsule(capsule, text));
        }
        marked
    }
}

/// The devices in the open dialog, and the `data-device` of the one that was
/// clicked.
#[derive(Clone, Debug)]
pub struct OpenDevices {
    list: Vec<Device>,
    /// The drawing that has the file's microphone.
    marked: Option<&'static str>,
    clicked: &'static str,
}

/// The `data-device` of a microphone's name that opens the dialog.
const OWN_MIC: &str = "own-mic";

/// The recorder and microphones that a file's metadata names.
#[derive(Clone, Debug, PartialEq)]
pub struct NamedRecorder {
    text: String,
    /// The Microphone row of the site that the file came from.
    site_mic: Option<String>,
    guano_mics: Vec<String>,
}

/// The GUANO fields with the name of a microphone.
pub const GUANO_MICS: [&str; 2] = ["Oversample|Mic|Name", "Oversample|Mic|Audio Device"];
/// The fields of a site with the name of a microphone: the app's, and Xeno-canto's own.
pub const SITE_MICS: [&str; 2] = ["Microphone", "mic"];

impl NamedRecorder {
    /// `text` is the recorder's name in the metadata of `file`.
    pub fn new(text: String, file: &LoadedFile) -> Self {
        let named = |fields: &[(String, String)], keys: [&str; 2]| -> Vec<String> {
            let has = fields.iter().filter(|(k, _)| keys.contains(&k.as_str()));
            has.map(|(_, v)| v.clone()).collect()
        };
        let site = file.site_metadata.as_ref().map(|m| m.fields.as_slice());
        let guano = file
            .audio
            .metadata
            .guano
            .as_ref()
            .map(|g| g.fields.as_slice());
        Self {
            text,
            site_mic: named(site.unwrap_or_default(), SITE_MICS).pop(),
            guano_mics: named(guano.unwrap_or_default(), GUANO_MICS),
        }
    }
}

/// The pictures of one file in a tab. Each device has one, beside the first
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

    /// The text of the file's Microphone row. When that microphone is part of the
    /// recorder ("built-in", "MEMS"), this returns its name as a button that opens
    /// the dialog. For a row after the recorder's. `None` when the dialog would
    /// show nothing about it.
    pub fn own_mic(&mut self, text: &str) -> Option<AnyView> {
        self.add_mic_row(text, drawing_has_mic)?;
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

    /// The recorder's picture, for a tab that shows no other. The dialog also has the
    /// microphones that the file names, as from the Info tab.
    pub fn of_recorder(
        recorder: &NamedRecorder,
        dialog: RwSignal<Option<OpenDevices>>,
    ) -> Option<AnyView> {
        let mut pictures = Self::new(MetadataView::Formatted, dialog);
        let picture = pictures.picture(&recorder.text)?;
        if let Some(mic) = &recorder.site_mic {
            pictures.add_mic_row(mic, drawing_has_mic);
            pictures.next(mic);
        }
        for mic in &recorder.guano_mics {
            pictures.next(mic);
        }
        Some(picture)
    }

    /// Opens the dialog, from the element with this `data-device`.
    fn opens(&self, clicked: &'static str) -> impl Fn(web_sys::MouseEvent) + 'static {
        let (shown, dialog) = (self.shown.clone(), self.dialog);
        move |_| {
            let mut devices = shown.lock().map(|d| d.clone()).unwrap_or_default();
            let marked = devices.add_own_mic(drawing_has_mic);
            let list = devices.list;
            dialog.set(Some(OpenDevices {
                list,
                marked,
                clicked,
            }));
        }
    }

    /// Keeps the row's text for the dialog. `None` when the microphone is not part
    /// of the recorder, or there is nothing to show about it.
    fn add_mic_row(&mut self, text: &str, has_mic: impl Fn(&str) -> bool) -> Option<()> {
        if self.off {
            return None;
        }
        let mut shown = self.shown.lock().ok()?;
        shown.mic = Some(text.to_string());
        let recorder = shown.list.first();
        let mic = own_mic(text, recorder.map(|d| d.text.as_str()))?;
        let marked = mic.in_recorder && recorder.is_some_and(|r| has_mic(r.drawing.id));
        (marked || mic.capsule.is_some()).then_some(())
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
            version: None,
        };
        shown.list.push(device.clone());
        Some(device)
    }
}

/// Whether a drawing says where its microphone is.
fn drawing_has_mic(id: &str) -> bool {
    call_js("oversampleDevices", "hasMic", &[&id.into()]).is_some_and(|v| v.is_truthy())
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
        open.get().map(|OpenDevices { list, marked, clicked }| {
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
                {device.detail().map(|t| view! {
                    <div class="device-detail" class:device-typical=device.drawing.typical>{t}</div>
                })}
                {device.used_in().map(|t| view! { <div class="device-detail">{t}</div> })}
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
            version: None,
        }
    }

    #[test]
    fn captions_read_naturally() {
        let caption = |t: &str| {
            let d = of(t);
            (d.name(), d.detail(), d.pictured())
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
    fn captions_of_a_microphone_inside_a_recorder() {
        let caption = |recorder: &str, text: &str| {
            let d = Device::capsule(unnamed_mic(recorder).unwrap().capsule.unwrap(), text);
            (d.name(), d.detail().unwrap(), d.used_in(), d.size())
        };
        let s = String::from;
        assert_eq!(
            caption("AudioMoth", ""),
            (
                s("Built-in microphone"),
                s("Knowles SPU0410LR5H (MEMS)"),
                Some(s("Used in AudioMoth 1.2.0")),
                Some(s("3 × 3.8 × 1.1\u{a0}mm (W × H × D)"))
            )
        );
        assert_eq!(
            caption("Pettersson u384", "MEMS"),
            (s("MEMS"), s("Typical MEMS microphone"), None, None)
        );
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
            // The file's mic field, when it has one, as in the site's section.
            if !mic.is_empty() {
                p.add_mic_row(mic, |id| id != "sm4bat-fs");
                p.next(mic);
            }
            let mut shown = p.shown.lock().unwrap().clone();
            let marked = shown.add_own_mic(|id| id != "sm4bat-fs");
            for d in shown.list.iter().filter(|d| d.drawing.capsule) {
                assert!(drawing_for(&d.name()).is_none(), "{}", d.name());
            }
            let ids: Vec<_> = shown.list.iter().map(|d| d.drawing.id).collect();
            (marked, ids.join(" "))
        };
        let formatted = |device, mic| read(MetadataView::Formatted, device, mic);
        for (device, mic, marked, ids) in [
            (
                "AudioMoth 1.2.0",
                "MEMS",
                Some("audiomoth"),
                "audiomoth knowles-spu0410",
            ),
            // Files straight from a recorder say nothing about the microphone.
            (
                "AudioMoth",
                "",
                Some("audiomoth"),
                "audiomoth knowles-spu0410",
            ),
            (
                "Song Meter Mini Bat 2",
                "built-in",
                Some("sm-mini-bat-2"),
                "sm-mini-bat-2",
            ),
            (
                "Song Meter Mini Bat 2",
                "",
                Some("sm-mini-bat-2"),
                "sm-mini-bat-2",
            ),
            // Any microphone may be plugged into a field recorder.
            ("Zoom H5", "", None, "zoom-h5"),
            // Drawings that don't say where the microphone is.
            (
                "SM4BAT FS",
                "integrated electret",
                None,
                "sm4bat-fs electret-capsule",
            ),
            ("SM4BAT FS", "integrated", None, "sm4bat-fs"),
            // Another microphone was used.
            ("AudioMoth", "external electret", None, "audiomoth"),
            ("AudioMoth", "Clippy EM272", None, "audiomoth miniature-mic"),
            // One plugged into a phone.
            (
                "Samsung A52",
                "Pettersson u384",
                Some("pettersson-u384"),
                "phone pettersson-u384 mems-chip",
            ),
        ] {
            assert_eq!(
                formatted(device, mic),
                (marked, ids.to_string()),
                "{device} / {mic}"
            );
        }
        assert_eq!(read(MetadataView::Original, "AudioMoth", "MEMS").1, "");
    }
}
