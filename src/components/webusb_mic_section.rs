//! The Batchi Bat Mic's part of Choose Microphone, in browsers with WebUSB
//! (`audio::webusb_mic`): one row that connects the mic, and under it what to
//! do when that did not work.

use crate::audio::webusb_mic;
use crate::state::store_fields::*;
use crate::state::{AppState, MicBackend, WebUsbProblem};
use leptos::prelude::*;
use leptos::task::spawn_local;

/// Gives the user's account access to the mic on Linux. The IDs are those in
/// `js/bat-mic-usb.js` (`USB_IDS`).
const UDEV_RULE: &str =
    r#"SUBSYSTEM=="usb", ATTR{idVendor}=="cafe", ATTR{idProduct}=="4b42", TAG+="uaccess""#;
const UDEV_FILE: &str = "/etc/udev/rules.d/70-bat-mic.rules";

/// Calls `on_chosen` once the mic is connected and is the app's microphone.
#[component]
pub fn WebUsbMicSection(on_chosen: Callback<()>) -> impl IntoView {
    let state = expect_context::<AppState>();
    // The mic that connects without the browser's device list.
    let known: RwSignal<Option<String>> = RwSignal::new(None);
    let connecting = RwSignal::new(false);

    // Look again when a mic is plugged in or unplugged.
    Effect::new(move |_| {
        let _ = state.mic.hotplug_seq().get();
        spawn_local(async move {
            let name = webusb_mic::known_name().await;
            let _ = known.try_set(name);
        });
    });

    let connect = move |_| {
        if connecting.get_untracked() {
            return;
        }
        connecting.set(true);
        let is_known = known.with_untracked(Option::is_some);
        spawn_local(async move {
            let connected = webusb_mic::choose(&state, is_known).await;
            let name = webusb_mic::known_name().await;
            let _ = known.try_set(name);
            if connecting.try_set(false).is_some() {
                // The chooser was closed in the meantime.
                state.mic.webusb_problem().set(None);
            } else if connected {
                on_chosen.run(());
            }
        });
    };
    let selected = move || state.mic.backend().get() == Some(MicBackend::WebUsb);

    view! {
        <div class="mic-chooser-group-title">"Batchi Bat Mic"</div>
        <button
            class="mic-chooser-device webusb-mic-row"
            class:selected=selected
            class:needs-mode=move || known.with(Option::is_none)
            on:click=connect
        >
            <div class="mic-chooser-device-name">
                {move || known.get().unwrap_or_else(|| "Connect Batchi Bat Mic".to_string())}
                {move || selected().then(|| view! {
                    <span class="mic-chooser-device-badge sel">"selected"</span>
                })}
            </div>
            <div class="mic-chooser-device-caps">
                {move || if connecting.get() {
                    "Connecting\u{2026}"
                } else if known.with(Option::is_some) {
                    "192\u{a0}kHz, 16-bit. The mic removes sound below 10\u{a0}kHz."
                } else {
                    "Hold down MODE on the mic while you plug it in. If it is already plugged in, unplug it first. A green light on the mic then flashes once a second."
                }}
            </div>
        </button>
        {move || state.mic.webusb_problem().get().map(problem_view)}
    }
}

fn user_agent_has(word: &str) -> bool {
    web_sys::window()
        .and_then(|w| w.navigator().user_agent().ok())
        .is_some_and(|ua| ua.contains(word))
}

fn problem_view(problem: WebUsbProblem) -> impl IntoView {
    // Android's user agent has "Linux" in it too.
    let android = user_agent_has("Android");
    let linux = !android && user_agent_has("Linux");
    let replug =
        "Then unplug the mic, hold down MODE while you plug it in again, and choose the mic again.";
    let (title, text, detail) = match problem {
        WebUsbProblem::NotChosen => (
            "No mic chosen",
            "Press Connect Batchi Bat Mic again and choose Batchi Bat Mic (Chrome USB). If that name is not in the list, unplug the mic, then hold down MODE while you plug it in again.".to_string(),
            None,
        ),
        WebUsbProblem::Denied if android => (
            "USB access refused",
            "Choose the mic again. When Android asks whether to allow access to the USB device, allow it.".to_string(),
            None,
        ),
        WebUsbProblem::Denied if linux => (
            "USB access refused by Linux",
            format!("Linux needs a udev rule that lets your account use this mic. As administrator, save this line as {UDEV_FILE}:"),
            None,
        ),
        WebUsbProblem::Denied => (
            "USB access refused",
            "The browser was not allowed to use the mic. Unplug the mic, hold down MODE while you plug it in again, then choose the mic again.".to_string(),
            None,
        ),
        WebUsbProblem::NotPluggedIn => (
            "Batchi Bat Mic not found",
            "Hold down MODE on the mic while you plug it in, then choose the mic again. If the mic is already plugged in, unplug it first.".to_string(),
            None,
        ),
        WebUsbProblem::OpenFailed(e) => (
            "Could not open the mic",
            "Another browser tab or program is probably using the mic. Close that tab or program, then choose the mic again.".to_string(),
            Some(e),
        ),
        WebUsbProblem::UnknownFormat(e) => (
            "Could not read the mic",
            "Reload this page to get the newest version of Oversample, then choose the mic again.".to_string(),
            Some(e),
        ),
    };
    let rule = title.ends_with("Linux");
    view! {
        <div class="webusb-mic-problem" role="alert">
            <div class="webusb-mic-problem-title">{title}</div>
            <div>{text}</div>
            {rule.then(|| view! {
                <code>{UDEV_RULE}</code>
                <div>{replug}</div>
            })}
            {detail.filter(|d| !d.is_empty()).map(|d| view! {
                <div class="mic-chooser-device-caps">{format!("Error: {d}")}</div>
            })}
        </div>
    }
}
