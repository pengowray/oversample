//! The size of an element on the page, as a signal.

use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// Keep `size` at the element's size in CSS px. `el` is reactive.
pub fn track_size(
    el: impl Fn() -> Option<web_sys::HtmlElement> + 'static,
    size: RwSignal<(f64, f64)>,
) {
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
