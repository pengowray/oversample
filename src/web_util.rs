//! Small browser helpers used from many places in the frontend.
//!
//! Both helpers wrap the same `setTimeout`-via-`Promise::new` dance that
//! pre-existed in dozens of inline copies across the crate. Centralising
//! them removes the boilerplate, keeps the `web_sys::window().unwrap()` /
//! `set_timeout(...).unwrap()` panic surface in one place, and gives a
//! single seam if we ever want to switch to e.g. `requestAnimationFrame`
//! or `queueMicrotask`.

use crate::canvas::tile_work::now_ms;
use leptos::prelude::*;
use std::cell::Cell;
use std::future::{poll_fn, Future};
use std::pin::pin;
use std::rc::Rc;
use std::task::Poll;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// Sleep for approximately `ms` milliseconds, yielding to the browser event
/// loop. Resolves on the next tick the JS host picks up the timer; like
/// `setTimeout` it is best-effort, not precise.
///
/// Panics only if `web_sys::window()` is unavailable (e.g. running off the
/// main thread), which never happens in our app.
pub async fn sleep_ms(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let window = web_sys::window().expect("no window in current context");
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
    });
    let _ = JsFuture::from(promise).await;
}

/// For `on:keydown` of a button: Enter held down presses it once. For a button whose next
/// press stops what the first one started.
pub fn no_key_repeat(ev: web_sys::KeyboardEvent) {
    if ev.repeat() && ev.key() == "Enter" {
        ev.prevent_default();
    }
}

/// Runs `step` every `tick_ms` until the component that called this is gone.
/// `step` is not started again before it has finished.
pub fn every<F, Fut>(tick_ms: i32, mut step: F)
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
            sleep_ms(tick_ms).await;
        }
    });
}

/// What `work` gives, or `None` when it takes longer than `ms` milliseconds.
/// `work` is dropped then.
pub async fn within<T>(ms: i32, work: impl Future<Output = T>) -> Option<T> {
    let mut work = pin!(work);
    let mut limit = pin!(sleep_ms(ms));
    poll_fn(|cx| match work.as_mut().poll(cx) {
        Poll::Ready(result) => Poll::Ready(Some(result)),
        Poll::Pending => limit.as_mut().poll(cx).map(|()| None),
    })
    .await
}

/// Yield to the browser so it can paint / run other tasks. Same as
/// `sleep_ms(0)` but reads more clearly at call sites that just want a
/// cooperative break.
pub async fn yield_now() {
    sleep_ms(0).await;
}

/// Milliseconds since the page started loading.
pub fn page_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now())
}

/// Waits for the browser's next frame, to draw in it. In a hidden page there
/// is none until it is shown again.
pub async fn next_frame() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let window = web_sys::window().expect("no window in current context");
        let _ = window.request_animation_frame(&resolve);
    });
    let _ = JsFuture::from(promise).await;
}

/// Waits until the browser has drawn a frame. Start-up work that the first
/// screen does not need goes after this, so the screen shows sooner.
pub async fn after_next_paint() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let window = web_sys::window().expect("no window in current context");
        let _ = window.request_animation_frame(&resolve);
    });
    let _ = JsFuture::from(promise).await;
    // The frame callback runs before the browser draws; the timer runs after.
    sleep_ms(0).await;
}

/// Call `window.<object>.<name>(args...)`, one of the page's own scripts.
/// `None` when it is not there or it throws.
pub fn call_js(object: &str, name: &str, args: &[&JsValue]) -> Option<JsValue> {
    let api = js_sys::Reflect::get(&js_sys::global(), &object.into()).ok()?;
    let f: js_sys::Function = js_sys::Reflect::get(&api, &name.into())
        .ok()?
        .dyn_into()
        .ok()?;
    f.apply(&api, &args.iter().copied().collect::<js_sys::Array>())
        .ok()
}

/// While audio plays, numbers that follow it change this often. With each frame
/// nobody could read them, and the browser would lay out the page again for each.
pub const NUMBERS_MS: f64 = 300.0;

/// `newest`, but a change for which `slowly` (what is shown, the newest) is true
/// comes [`NUMBERS_MS`] after the last one or later.
pub fn at_reading_pace<T: 'static>(
    newest: impl Fn() -> T + 'static,
    slowly: impl Fn(&T, &T) -> bool + 'static,
) -> ReadSignal<T, LocalStorage> {
    at_pace(NUMBERS_MS, newest, slowly)
}

/// [`at_reading_pace`] with changes `pace_ms` apart.
pub fn at_pace<T: 'static>(
    pace_ms: f64,
    newest: impl Fn() -> T + 'static,
    slowly: impl Fn(&T, &T) -> bool + 'static,
) -> ReadSignal<T, LocalStorage> {
    let (shown, set_shown) = signal_local(untrack(&newest));
    let look_again = RwSignal::new(0u32);
    let shown_ms = Cell::new(f64::NEG_INFINITY);
    let waits = Rc::new(Cell::new(false));
    Effect::new(move |_| {
        look_again.track();
        let newest = newest();
        let now = now_ms();
        let left = shown_ms.get() + pace_ms - now;
        if left <= 0.0 || !shown.with_untracked(|shown| slowly(shown, &newest)) {
            shown_ms.set(now);
            set_shown.set(newest);
        } else if !waits.replace(true) {
            let waits = waits.clone();
            leptos::task::spawn_local(async move {
                sleep_ms(left.ceil() as i32).await;
                waits.set(false);
                look_again.try_update(|n| *n = n.wrapping_add(1));
            });
        }
    });
    shown
}

/// Percent-encode for use as a query-string value. Everything outside the
/// unreserved set is escaped, which is stricter than `encodeURIComponent` but
/// always valid.
pub fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// True on a phone or tablet: a narrow window or a phone's browser
/// (`status.is_mobile`), or a touch screen as the main pointer. Such a
/// device has an on-screen keyboard, so keyboard shortcuts are not shown and
/// focusing a text box brings up the keyboard.
pub fn touch_device(state: crate::state::AppState) -> bool {
    use crate::state::store_fields::*;
    use leptos::prelude::GetUntracked;
    state.status.is_mobile().get_untracked() || media_matches("(pointer: coarse)")
}

/// `window.matchMedia(query).matches`, through Reflect: web-sys's
/// MediaQueryList feature is not turned on.
pub fn media_matches(query: &str) -> bool {
    use wasm_bindgen::JsCast;
    let matches = || -> Option<bool> {
        let win = web_sys::window()?;
        let f = js_sys::Reflect::get(&win, &"matchMedia".into())
            .ok()?
            .dyn_into::<js_sys::Function>()
            .ok()?;
        let list = f.call1(&win, &query.into()).ok()?;
        js_sys::Reflect::get(&list, &"matches".into())
            .ok()?
            .as_bool()
    };
    matches().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::encode_component;

    #[test]
    fn encodes_utf8_as_bytes() {
        assert_eq!(encode_component("Côte"), "C%C3%B4te");
    }

    #[test]
    fn encodes_quotes_and_apostrophe() {
        assert_eq!(
            encode_component("cnt:\"Côte d'Ivoire\""),
            "cnt%3A%22C%C3%B4te%20d%27Ivoire%22"
        );
    }

    #[test]
    fn encodes_query_delimiters() {
        assert_eq!(encode_component("a&b=c+d"), "a%26b%3Dc%2Bd");
    }

    #[test]
    fn leaves_unreserved_alone() {
        assert_eq!(encode_component("-_.~AZaz09"), "-_.~AZaz09");
    }
}

/// True when the page is served from this computer over http, the only
/// place the development model file can be (`trunk serve`).
pub fn is_local_dev() -> bool {
    let Some(loc) = web_sys::window().map(|w| w.location()) else {
        return false;
    };
    let host = loc.hostname().unwrap_or_default();
    loc.protocol().ok().as_deref() == Some("http:")
        && matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
}
