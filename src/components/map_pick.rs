//! A dialog with a world map for choosing a location, for the "Near" filter
//! of Find recordings. A click or tap puts a marker there; with a distance
//! given, a circle of that radius is drawn round it.
//!
//! The map is drawn by Leaflet (`js/map-pick.js`, which loads
//! `js/leaflet-1.9.4.js` the first time the dialog opens). Its only layer is
//! the app's own country outlines (`recording_place::countries`): there is no
//! tile server, because a tile server would see every map view, and the
//! search rounds positions to 0.1 degree for privacy.
//!
//! The dialog is portalled to `<body>`, so clicks on it never reach the
//! dialog it opens from, and its z-index (`.map-pick-overlay` in style.css)
//! puts it above `.modal-overlay`. Escape and Back close only this dialog.
//!
//! The chosen point is rounded with `search_client::round_point` before it
//! is shown, drawn or returned, so all of them agree.

use js_sys::{Array, Float32Array, Function, Object, Reflect};
use leptos::portal::Portal;
use leptos::prelude::*;
use std::cell::OnceCell;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

use crate::recording_place::{countries, country_code};
use crate::search_client::round_point;

const TITLE: &str = "Choose a location";
const PROMPT: &str = "Click or tap the map to choose a location";
pub const AT_SEA: &str = "At sea";
const USE: &str = "Use this location";
const CANCEL: &str = "Cancel";
const LOADING: &str = "Loading map\u{2026}";
const LOAD_FAILED: &str = "Couldn't load the map";
const MAP_LABEL: &str = "World map for choosing a location";
const ROUNDED: &str = "Rounded to the nearest 0.1\u{b0} (about 11 km)";

/// "51.5° N" / "0.1° W": one decimal, the hemisphere letter after a no-break
/// space, and 0.0 counted as north or east so "-0.0" never shows.
fn format_coord(v: f64, pos: char, neg: char) -> String {
    let r = (v * 10.0).round() / 10.0;
    let (abs, h) = if r < 0.0 { (-r, neg) } else { (r.abs(), pos) };
    format!("{abs:.1}\u{b0}\u{a0}{h}")
}

/// "51.5° N, 0.1° W".
pub fn format_lat_lon(lat: f64, lon: f64) -> String {
    format!(
        "{}, {}",
        format_coord(lat, 'N', 'S'),
        format_coord(lon, 'E', 'W')
    )
}

/// The line under the map for a chosen point:
/// "France · 48.9° N, 2.4° E · within 50 km".
fn point_line(country: Option<&str>, lat: f64, lon: f64, km: Option<u32>) -> String {
    let mut s = format!(
        "{} \u{b7} {}",
        country.unwrap_or(AT_SEA),
        format_lat_lon(lat, lon)
    );
    if let Some(km) = km {
        s.push_str(&format!(" \u{b7} within {km}\u{a0}km"));
    }
    s
}

thread_local! {
    /// `[[name, [Float32Array ring, ...]], ...]`, built once: map-pick.js
    /// caches its Leaflet copy of the outlines against this object.
    static OUTLINES: OnceCell<JsValue> = const { OnceCell::new() };
}

fn outlines_js() -> JsValue {
    OUTLINES.with(|c| {
        c.get_or_init(|| {
            let all = Array::new();
            for (names, rings) in countries::outlines() {
                let js_rings = Array::new();
                for ring in rings {
                    js_rings.push(&Float32Array::from(ring.as_slice()));
                }
                let name = JsValue::from_str(country_code::outline_name(names));
                all.push(&Array::of2(&name, &js_rings));
            }
            all.into()
        })
        .clone()
    })
}

fn glue() -> Result<JsValue, String> {
    Reflect::get(&js_sys::global(), &JsValue::from_str("oversampleMapPick"))
        .ok()
        .filter(|v| v.is_object())
        .ok_or_else(|| "map-pick.js is missing".to_string())
}

fn glue_fn(api: &JsValue, name: &str) -> Option<Function> {
    Reflect::get(api, &JsValue::from_str(name))
        .ok()
        .and_then(|f| f.dyn_into::<Function>().ok())
}

fn opt_num(v: Option<f64>) -> JsValue {
    v.map(JsValue::from_f64).unwrap_or(JsValue::NULL)
}

fn set_point_js(el: &web_sys::HtmlElement, p: Option<(f64, f64)>, km: Option<u32>) {
    let Ok(api) = glue() else { return };
    if let Some(f) = glue_fn(&api, "setPoint") {
        let args = Array::of4(
            el,
            &opt_num(p.map(|p| p.0)),
            &opt_num(p.map(|p| p.1)),
            &opt_num(km.map(f64::from)),
        );
        let _ = f.apply(&api, &args);
    }
}

fn destroy_js(el: &web_sys::HtmlElement) {
    let Ok(api) = glue() else { return };
    if let Some(f) = glue_fn(&api, "destroy") {
        let _ = f.call1(&api, el);
    }
}

#[derive(Clone, PartialEq)]
enum Status {
    Loading,
    Ready,
    Failed(String),
}

/// Closures handed to JavaScript, kept alive while the dialog is open.
struct Handlers {
    _click: Closure<dyn FnMut(f64, f64)>,
    _hover: Closure<dyn FnMut(f64, f64) -> JsValue>,
}

/// A modal world map for choosing a location.
///
/// - `initial`: the point to show and centre on, or None for the whole world.
/// - `km`: the radius of the circle drawn round the point, or None for no circle.
/// - `on_pick`: runs with the chosen point, already rounded to 0.1 degree,
///   when "Use this location" is pressed.
/// - `on_cancel`: runs on Cancel, the close button, Escape or a click outside.
///
/// The caller unmounts the component in both cases.
#[component]
pub fn MapPick(
    initial: Option<(f64, f64)>,
    km: Option<u32>,
    #[prop(into)] on_pick: Callback<(f64, f64)>,
    #[prop(into)] on_cancel: Callback<()>,
) -> impl IntoView {
    let point = RwSignal::new(initial.map(|(lat, lon)| round_point(lat, lon)));
    let status = RwSignal::new(Status::Loading);
    let map_ref = NodeRef::<leptos::html::Div>::new();
    let root_ref = NodeRef::<leptos::html::Div>::new();
    let map_el: StoredValue<Option<web_sys::HtmlElement>, LocalStorage> =
        StoredValue::new_local(None);
    let handlers: StoredValue<Option<Handlers>, LocalStorage> = StoredValue::new_local(None);
    let pressed_on_backdrop = StoredValue::new(false);

    let cancel = move || on_cancel.run(());
    crate::components::modal::close_on_back(on_cancel);
    let pick = move || {
        if let Some(p) = point.get_untracked() {
            on_pick.run(p);
        }
    };

    // Start the map once the element is in the page.
    Effect::new(move || {
        let Some(div) = map_ref.get() else { return };
        let el: web_sys::HtmlElement = div.into();
        if map_el.try_with_value(|v| v.is_some()).unwrap_or(true) {
            return;
        }
        map_el.set_value(Some(el.clone()));

        let click = Closure::<dyn FnMut(f64, f64)>::new(move |lat: f64, lon: f64| {
            let p = round_point(lat, lon);
            if point.try_set(Some(p)).is_none() {
                if let Some(Some(el)) = map_el.try_get_value() {
                    set_point_js(&el, Some(p), km);
                }
            }
        });
        let hover = Closure::<dyn FnMut(f64, f64) -> JsValue>::new(|lat: f64, lon: f64| {
            let name = country_code::country_at(lat, lon)
                .map(|c| c.name)
                .unwrap_or("");
            JsValue::from_str(name)
        });

        let opts = Object::new();
        let start = point.get_untracked();
        let _ = Reflect::set(&opts, &"lat".into(), &opt_num(start.map(|p| p.0)));
        let _ = Reflect::set(&opts, &"lon".into(), &opt_num(start.map(|p| p.1)));
        let _ = Reflect::set(&opts, &"km".into(), &opt_num(km.map(f64::from)));
        let args = Array::new();
        args.push(&el);
        args.push(&outlines_js());
        args.push(&opts);
        args.push(click.as_ref());
        args.push(hover.as_ref());
        handlers.set_value(Some(Handlers {
            _click: click,
            _hover: hover,
        }));

        leptos::task::spawn_local(async move {
            let shown = async {
                let api = glue()?;
                let show = glue_fn(&api, "show").ok_or("map-pick.js has no show()")?;
                let promise: js_sys::Promise = show
                    .apply(&api, &args)
                    .map_err(|e| format!("{e:?}"))?
                    .unchecked_into();
                JsFuture::from(promise).await.map(|_| ()).map_err(|e| {
                    e.dyn_ref::<js_sys::Error>()
                        .map(|err| String::from(err.message()))
                        .or_else(|| e.as_string())
                        .unwrap_or_else(|| "unknown error".into())
                })
            };
            let result: Result<(), String> = shown.await;
            status.try_set(match result {
                Ok(()) => Status::Ready,
                Err(e) => Status::Failed(e),
            });
        });
    });

    // Keys pressed inside the dialog stop here, so the app's own shortcuts
    // (Space plays, arrows scroll the spectrogram) do not run underneath.
    // Leaflet's keyboard handler is on the map element, so it sees them first.
    let stop_keys = Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(|ev: web_sys::KeyboardEvent| {
        // Ctrl or Cmd with = - 0 still reaches the desktop app's page zoom.
        if !(ev.ctrl_key() || ev.meta_key()) {
            ev.stop_propagation();
        }
    });
    let stop_keys_fn: Function = stop_keys.as_ref().clone().unchecked_into();
    let stop_keys = StoredValue::new_local(Some(stop_keys));
    Effect::new({
        let f = stop_keys_fn.clone();
        move || {
            if let Some(root) = root_ref.get() {
                let _ = root.add_event_listener_with_callback("keydown", &f);
                // Focus inside the dialog, so these keys reach this listener.
                // Tab then reaches the map (arrow keys pan, + and - zoom) and
                // the buttons.
                let _ = root.focus();
            }
        }
    });

    // Escape, caught before the app's window listener (which would close the
    // dialog underneath) wherever the focus is.
    let escape =
        Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
            if ev.key() == "Escape" {
                ev.stop_propagation();
                ev.prevent_default();
                cancel();
            }
        });
    let escape_fn: Function = escape.as_ref().clone().unchecked_into();
    let _ = window().add_event_listener_with_callback_and_bool("keydown", &escape_fn, true);
    let escape = StoredValue::new_local(Some(escape));

    on_cleanup(move || {
        let _ = window().remove_event_listener_with_callback_and_bool("keydown", &escape_fn, true);
        if let Some(Some(el)) = map_el.try_get_value() {
            destroy_js(&el);
        }
        if let Some(Some(root)) = root_ref.try_get_untracked() {
            let _ = root.remove_event_listener_with_callback("keydown", &stop_keys_fn);
        }
        handlers.try_update_value(|h| h.take());
        escape.try_update_value(|e| e.take());
        stop_keys.try_update_value(|s| s.take());
    });

    let line = move || match point.get() {
        Some((lat, lon)) => {
            let country = country_code::country_at(lat, lon).map(|c| c.name);
            point_line(country, lat, lon, km)
        }
        None => PROMPT.to_string(),
    };

    view! {
        <Portal>
            <div
                class="map-pick-overlay"
                on:mousedown=move |ev: web_sys::MouseEvent| {
                    pressed_on_backdrop.set_value(ev.target() == ev.current_target());
                }
                on:click=move |ev: web_sys::MouseEvent| {
                    if ev.target() == ev.current_target() && pressed_on_backdrop.get_value() {
                        cancel();
                    }
                }
            >
                <div
                    class="map-pick-dialog"
                    role="dialog"
                    aria-modal="true"
                    aria-labelledby="map-pick-title"
                    tabindex="-1"
                    node_ref=root_ref
                >
                    <div class="map-pick-header">
                        <span class="map-pick-title" id="map-pick-title">{TITLE}</span>
                        <button class="map-pick-close" title="Close" on:click=move |_| cancel()>
                            {"\u{00D7}"}
                        </button>
                    </div>
                    <div class="map-pick-map-wrap">
                        <div class="map-pick-map" node_ref=map_ref aria-label=MAP_LABEL></div>
                        {move || match status.get() {
                            Status::Loading => Some(view! {
                                <div class="map-pick-status">{LOADING}</div>
                            }.into_any()),
                            Status::Failed(e) => Some(view! {
                                <div class="map-pick-status error">{format!("{LOAD_FAILED}: {e}")}</div>
                            }.into_any()),
                            Status::Ready => None,
                        }}
                    </div>
                    <div class="map-pick-footer">
                        <span
                            class="map-pick-point"
                            class:chosen=move || point.with(|p| p.is_some())
                            title=move || point.with(|p| p.is_some().then_some(ROUNDED))
                        >
                            {line}
                        </span>
                        <span class="map-pick-buttons">
                            <button class="xc-btn" on:click=move |_| cancel()>{CANCEL}</button>
                            <button
                                class="xc-btn map-pick-use"
                                disabled=move || point.with(|p| p.is_none())
                                on:click=move |_| pick()
                            >
                                {USE}
                            </button>
                        </span>
                    </div>
                </div>
            </div>
        </Portal>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates() {
        assert_eq!(
            format_lat_lon(51.5, -0.1),
            "51.5\u{b0}\u{a0}N, 0.1\u{b0}\u{a0}W"
        );
        assert_eq!(
            format_lat_lon(-33.9, 151.2),
            "33.9\u{b0}\u{a0}S, 151.2\u{b0}\u{a0}E"
        );
        assert_eq!(
            format_lat_lon(-0.04, -0.04),
            "0.0\u{b0}\u{a0}N, 0.0\u{b0}\u{a0}E"
        );
        assert_eq!(
            format_lat_lon(51.0, 180.0),
            "51.0\u{b0}\u{a0}N, 180.0\u{b0}\u{a0}E"
        );
    }

    #[test]
    fn line_under_the_map() {
        assert_eq!(
            point_line(Some("France"), 48.9, 2.4, Some(50)),
            "France \u{b7} 48.9\u{b0}\u{a0}N, 2.4\u{b0}\u{a0}E \u{b7} within 50\u{a0}km"
        );
        assert_eq!(
            point_line(None, 40.0, -30.0, None),
            "At sea \u{b7} 40.0\u{b0}\u{a0}N, 30.0\u{b0}\u{a0}W"
        );
    }
}
