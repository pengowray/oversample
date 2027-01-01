//! A picture-in-picture box that fills the window or the screen.

use crate::audio::{microphone, playback};
use crate::components::icons::Icon;
use crate::format_time::format_duration;
use crate::off;
use crate::pip::focus::length_s;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::at_reading_pace;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// How large a box is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Size {
    #[default]
    Box,
    Window,
    Screen,
}

#[wasm_bindgen]
extern "C" {
    /// A popover is over the whole page, also over what is beside the main view.
    #[wasm_bindgen(extends = web_sys::HtmlElement)]
    type Popover;
    #[wasm_bindgen(method, catch, js_name = showPopover)]
    fn show_popover(this: &Popover) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = hidePopover)]
    fn hide_popover(this: &Popover) -> Result<(), JsValue>;
    /// Not there in the web view of Android and on iPhones.
    #[wasm_bindgen(method, catch, js_name = requestFullscreen)]
    fn fill_screen(this: &Popover) -> Result<js_sys::Promise, JsValue>;
}

/// With the pointer still for this long while a large box plays or shows live sound, its
/// bars are hidden.
const BARS_MS: u64 = 2500;

/// The play bar shows hundredths of a second for sound shorter than this, seconds.
const SHORT_S: f64 = 10.0;

/// Whether a menu of a large box is open.
fn menu_is_open() -> bool {
    let open = document().query_selector(".pip-box.large [data-menu-open]");
    open.ok().flatten().is_some()
}

/// Whether the bars over a large box are hidden: the sound plays or is live, and nobody has moved the
/// pointer or pressed a key for [`BARS_MS`].
pub(super) fn bars_hidden(state: AppState, size: RwSignal<Size>) -> Memo<bool> {
    let still = RwSignal::new(false);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let moved = move || {
        if size.try_get_untracked().unwrap_or_default() == Size::Box {
            return;
        }
        if still.get_untracked() {
            still.set(false);
        }
        if let Some(t) = timer.get_value() {
            t.clear();
        }
        // A press or a key closes the menu, and this begins again.
        let hide = move || {
            if !menu_is_open() {
                let _ = still.try_set(true);
            }
        };
        let wait = std::time::Duration::from_millis(BARS_MS);
        timer.set_value(set_timeout_with_handle(hide, wait).ok());
    };
    Effect::new(move |_| {
        size.track();
        moved();
    });
    let listeners = [
        window_event_listener(leptos::ev::pointermove, move |_| moved()),
        window_event_listener(leptos::ev::pointerdown, move |_| moved()),
        window_event_listener(leptos::ev::keyup, move |_| moved()),
    ];
    on_cleanup(move || listeners.into_iter().for_each(|l| l.remove()));
    Memo::new(move |_| {
        size.get() != Size::Box
            && still.get()
            && (state.playback.is_playing().get() || state.sound_in())
    })
}

/// Makes the box `el` as large as `size` says. `size` goes back to `Box` when the user
/// leaves the full screen with Escape or in another way of the browser's.
pub(super) fn follow(state: AppState, size: RwSignal<Size>, el: NodeRef<leptos::html::Section>) {
    on_cleanup(move || {
        if size.try_get_untracked().unwrap_or_default() != Size::Box {
            state.viewmode.pip_covers().set(None);
        }
    });
    Effect::new(move |before: Option<Size>| {
        let size_now = size.get();
        let (large, was) = (
            size_now != Size::Box,
            before.unwrap_or_default() != Size::Box,
        );
        if large != was {
            let at = state.playback.playhead_time().get_untracked();
            state.viewmode.pip_covers().set(large.then_some(at));
        }
        if before.is_some_and(|b| b != size_now) {
            // An open menu would stay where its button was. It closes at a press outside it.
            if let Ok(press) = web_sys::PointerEvent::new("pointerdown") {
                let _ = window().dispatch_event(&press);
            }
        }
        let Some(el) = el.get() else { return size_now };
        let el: Popover = web_sys::HtmlElement::from(el).unchecked_into();
        if before.unwrap_or_default() == Size::Window {
            let _ = el.hide_popover();
            let _ = el.remove_attribute("popover");
        }
        match size_now {
            Size::Box => {
                if before == Some(Size::Screen) && document().fullscreen_element().is_some() {
                    document().exit_fullscreen();
                }
            }
            Size::Window => {
                // An element with this attribute is hidden until it is shown. Without
                // popovers (older browsers) the box lies over the main view only.
                let _ = el.set_attribute("popover", "manual");
                if el.show_popover().is_err() {
                    let _ = el.remove_attribute("popover");
                }
            }
            Size::Screen => {
                let asked = el.fill_screen();
                leptos::task::spawn_local(async move {
                    let done = match asked {
                        Ok(promise) => JsFuture::from(promise).await.is_ok(),
                        Err(_) => false,
                    };
                    if !done {
                        let _ = size.try_set(Size::Window);
                    }
                });
            }
        }
        size_now
    });
    let changed = window_event_listener(leptos::ev::fullscreenchange, move |_| {
        let left = document().fullscreen_element().is_none();
        if left && size.try_get_untracked() == Some(Size::Screen) {
            size.set(Size::Box);
        }
    });
    on_cleanup(move || changed.remove());
}

/// The buttons in the title bar that change how large the box is.
#[component]
pub(super) fn SizeButtons(size: RwSignal<Size>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let quiet = |ev: web_sys::PointerEvent| ev.stop_propagation();
    let window = move || size.get() == Size::Window;
    let screen = move || size.get() == Size::Screen;
    let toggle =
        move |to: Size| move |_| size.update(|s| *s = if *s == to { Size::Box } else { to });
    let window_name = move || {
        if window() {
            "Back to a small box (Esc)"
        } else {
            "Fill the window"
        }
    };
    let screen_name = move || {
        if screen() {
            "Exit full screen (Esc)"
        } else {
            "Full screen"
        }
    };
    // A phone has room for one button. Where the box can't get the full screen it fills the
    // window (`follow`), and the other button makes it small again.
    let phone = move || state.status.is_mobile().get();
    let no_window = move || screen() || phone() && size.get() == Size::Box;
    let no_screen = move || phone() && window();
    view! {
        <button
            class="pip-size"
            title=window_name
            aria-label=window_name
            style:display=move || if no_window() { "none" } else { "" }
            on:pointerdown=quiet
            on:click=toggle(Size::Window)
        >
            {move || view! { <Icon kind=if window() { Icon::Shrink } else { Icon::Expand }/> }}
        </button>
        <button
            class="pip-size"
            title=screen_name
            aria-label=screen_name
            style:display=move || if no_screen() { "none" } else { "" }
            on:pointerdown=quiet
            on:click=toggle(Size::Screen)
        >
            {move || {
                view! { <Icon kind=if screen() { Icon::Shrink } else { Icon::Fullscreen }/> }
            }}
        </button>
    }
}

/// Play or pause at the play position, which stays where it is. While the microphone is on,
/// stop the recording or the listening, as Space does everywhere in the app.
fn play_or_pause(state: AppState) {
    if state.sound_in_untracked() {
        leptos::task::spawn_local(async move {
            microphone::stop_live(&state).await;
        });
        return;
    }
    if state.playback.is_playing().get_untracked() {
        playback::pause(&state);
        return;
    }
    if untrack(|| off::play(state, false)).is_some() || playback::go_on(&state) {
        return;
    }
    let (at, end) = (
        state.playback.playhead_time().get_untracked(),
        length_s(state).unwrap_or(0.0),
    );
    playback::play_on_from(&state, if at >= end - 0.05 { 0.0 } else { at });
}

/// The play bar of a box that hides the app's own, and its keys: Space plays, pauses and stops,
/// Escape and Back make the box small again.
#[component]
pub(super) fn Bars(size: RwSignal<Size>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let large = Memo::new(move |_| size.get() != Size::Box);
    // Before the app's own key handler, which is on the window too.
    let keys = Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
        let quiet = !large.try_get_untracked().unwrap_or(false);
        // The keys are the menu's then.
        if quiet || ev.default_prevented() || menu_is_open() {
            return;
        }
        match ev.key().as_str() {
            " " => play_or_pause(state),
            // The browser leaves the full screen itself.
            "Escape" => size.set(Size::Box),
            _ => return,
        }
        ev.prevent_default();
        ev.stop_immediate_propagation();
    });
    let key = keys.as_ref().unchecked_ref::<js_sys::Function>().clone();
    let _ = window().add_event_listener_with_callback_and_bool("keydown", &key, true);
    let kept = StoredValue::new_local(Some((keys, key)));
    // A clicked slider or button would keep the focus, and the next key would then show a
    // focus ring and keep the bars on the screen. The Tab key still moves the focus there.
    let clicked = window_event_listener(leptos::ev::click, move |ev| {
        if !large.try_get_untracked().unwrap_or(false) || ev.detail() == 0 {
            return;
        }
        let at = document().active_element();
        // A menu of a box that fills the screen is in the box: it keeps the focus for its keys.
        let in_box = |el: &web_sys::Element| {
            let inside = |of: &str| el.closest(of).ok().flatten().is_some();
            inside(".pip-box.large") && !inside(".layer-panel")
        };
        if let Some(el) = at.filter(in_box) {
            let _ = el.unchecked_into::<web_sys::HtmlElement>().blur();
        }
    });
    on_cleanup(move || {
        clicked.remove();
        if let Some((_keys, key)) = kept.try_update_value(Option::take).flatten() {
            let _ = window().remove_event_listener_with_callback_and_bool("keydown", &key, true);
        }
    });
    view! {
        <Show when=move || large.get()>
            <SmallOnBack size=size/>
            <Show when=move || state.sound_in() fallback=|| view! { <PlayBar/> }>
                <LiveBar/>
            </Show>
        </Show>
    }
}

/// While it is mounted, a phone's Back makes the box small again.
#[component]
fn SmallOnBack(size: RwSignal<Size>) -> impl IntoView {
    crate::components::modal::close_on_back(Callback::new(move |()| size.set(Size::Box)));
}

/// In place of the play bar while the microphone is on.
#[component]
fn LiveBar() -> impl IntoView {
    let state = expect_context::<AppState>();
    let name = move || {
        if state.recording_now() {
            "Stop recording (Space)"
        } else {
            "Stop monitoring (Space)"
        }
    };
    view! {
        <div class="pip-play-bar live">
            <button class="pip-play" title=name aria-label=name on:click=move |_| play_or_pause(state)>
                <Icon kind=Icon::Stop/>
            </button>
            <span>{move || if state.recording_now() { "Recording" } else { "Monitoring live mic" }}</span>
        </div>
    }
}

#[component]
fn PlayBar() -> impl IntoView {
    let state = expect_context::<AppState>();
    let playing = move || state.playback.is_playing().get();
    // Where the slider is held.
    let held = RwSignal::new(None::<f64>);
    let end = Memo::new(move |_| {
        state.library.files().track();
        state.library.current_index().track();
        state.timeline.active().track();
        untrack(|| length_s(state)).unwrap_or(0.0)
    });
    let position = at_reading_pace(
        move || state.playback.playhead_time().get(),
        move |_, _| state.playback.is_playing().get_untracked(),
    );
    let at = move || held.get().unwrap_or_else(|| position.get());
    let text = move |s: f64| format_duration(s, if end.get() < SHORT_S { 2 } else { 0 });
    let name = move || {
        if playing() {
            "Pause (Space)"
        } else {
            "Play (Space)"
        }
    };
    let value = |ev: &web_sys::Event| event_target_value(ev).parse::<f64>().ok();
    view! {
        <div class="pip-play-bar">
            <button class="pip-play" title=name aria-label=name on:click=move |_| play_or_pause(state)>
                {move || view! { <Icon kind=if playing() { Icon::Pause } else { Icon::Play }/> }}
            </button>
            <span class="pip-play-time">{move || text(at())}</span>
            <input
                type="range"
                class="pip-play-slider"
                aria-label="Play position"
                aria-valuetext=move || text(at())
                min="0"
                max=move || format!("{:.3}", end.get())
                step="0.01"
                prop:value=move || format!("{:.2}", at())
                on:input=move |ev| {
                    let Some(to) = value(&ev) else { return };
                    held.set(Some(to));
                    if !state.playback.is_playing().get_untracked() {
                        playback::drag_to(&state, to);
                    }
                }
                on:change=move |ev| {
                    if let Some(to) = value(&ev) {
                        if state.playback.is_playing().get_untracked() {
                            playback::play_at(&state, to);
                        } else {
                            playback::go_to(&state, to);
                        }
                    }
                    held.set(None);
                }
            />
            <span class="pip-play-time">{move || text(end.get())}</span>
        </div>
    }
}
