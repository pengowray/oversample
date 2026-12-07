//! The Batchi Bat Mic over WebUSB, for the web build.
//!
//! Browsers give a page no ultrasound from a USB microphone. When MODE is held
//! while this mic is plugged in, it starts as a different USB device that a
//! page can read: 192 kHz, 16-bit, 1 or 2 channels, with sound below 10 kHz
//! removed by the mic. `js/bat-mic-usb.js` reads it (queued reads, session
//! numbers, lost frames); this module connects that to the app.
//!
//! The mic's samples go to the app at the mic's own rate. They are collected
//! into chunks of [`CHUNK_SECS`] and put in the web live buffers, which the
//! live view and recordings read, and while listening each chunk goes through
//! the live DSP as it does for the native mics (see
//! `mic_backend::process_webusb_chunk`). An `AudioContext` is used only to play
//! the result.
//!
//! WebUSB exists in Chrome, Edge and other Chromium browsers, on HTTPS and
//! localhost. [`supported`] is false elsewhere and in the Tauri apps, and the
//! app then shows nothing of this mic.
//!
//! The app shows nothing of this mic by default. Opening the app with
//! `?batmic=on` in the address shows it in that browser from then on, and
//! `?batmic=off` hides it again (see [`turned_on`]).

use crate::audio::mic_backend::{
    cleanup_webusb_state, process_webusb_chunk, setup_het_context, store_lost_web_audio,
};
use crate::audio::microphone;
use crate::state::store_fields::*;
use crate::state::{
    AppState, ChannelMode, MicAcquisitionState, MicBackend, MicDeviceInfo, MicStrategy,
    WebUsbProblem,
};
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{future_to_promise, spawn_local, JsFuture};

/// Length of the chunks given to the live DSP: the interval at which the
/// native mics are read (`AUDIO_PULL_INTERVAL_MS`), which the pitch shifter's
/// cost depends on.
const CHUNK_SECS: f64 = 0.08;
/// No data for this long means that the stream has stopped. The mic stops by
/// itself when nothing reads it for 2 s, for example while the phone has
/// frozen the page.
const SILENT_MS: f64 = 1500.0;
const WATCHDOG_MS: i32 = 500;

/// What version 1 of the mic's stream format has. Shown before the mic has
/// been opened; after that its own answer is used.
const SAMPLE_RATE: u32 = 192_000;
const BITS: u16 = 16;

const DISCONNECTED: &str = "USB mic disconnected";

#[wasm_bindgen]
extern "C" {
    // Defined in js/app-glue.js.
    fn webusb_mic_module() -> js_sys::Promise;
    fn screen_wake_lock() -> js_sys::Promise;

    /// The module `js/bat-mic-usb.js`.
    #[derive(Clone)]
    type Client;
    #[wasm_bindgen(method, getter, js_name = BatMic)]
    fn bat_mic(this: &Client) -> BatMicClass;

    type BatMicClass;
    /// Opens the browser's device list. Needs a click just before it.
    #[wasm_bindgen(method)]
    fn request(this: &BatMicClass) -> js_sys::Promise;
    /// A mic that is plugged in and that this site was allowed to use, or null.
    #[wasm_bindgen(method)]
    fn known(this: &BatMicClass) -> js_sys::Promise;

    type BatMic;
    #[wasm_bindgen(method, getter)]
    fn device(this: &BatMic) -> UsbDevice;
    #[wasm_bindgen(method, getter)]
    fn info(this: &BatMic) -> Info;
    #[wasm_bindgen(method)]
    fn open(this: &BatMic) -> js_sys::Promise;
    /// Starts the stream, or starts it again with a new session number.
    #[wasm_bindgen(method)]
    fn start(this: &BatMic, options: &JsValue) -> js_sys::Promise;
    #[wasm_bindgen(method)]
    fn close(this: &BatMic) -> js_sys::Promise;

    type Info;
    #[wasm_bindgen(method, getter, js_name = sampleRate)]
    fn sample_rate(this: &Info) -> u32;
    #[wasm_bindgen(method, getter, js_name = highpassHz)]
    fn highpass_hz(this: &Info) -> u32;
    #[wasm_bindgen(method, getter, js_name = maxChannels)]
    fn max_channels(this: &Info) -> u16;

    #[derive(Clone)]
    type UsbDevice;
    #[wasm_bindgen(method, getter, js_name = productName)]
    fn product_name(this: &UsbDevice) -> Option<String>;
    #[wasm_bindgen(method, getter, js_name = manufacturerName)]
    fn manufacturer_name(this: &UsbDevice) -> Option<String>;

    type WakeLockSentinel;
    #[wasm_bindgen(method, getter)]
    fn released(this: &WakeLockSentinel) -> bool;
    #[wasm_bindgen(method)]
    fn release(this: &WakeLockSentinel) -> js_sys::Promise;
}

/// The open mic.
struct OpenMic {
    mic: BatMic,
    /// The options for `BatMic.start`: channels and the two callbacks.
    start_options: JsValue,
    _on_audio: Closure<dyn FnMut(js_sys::Int16Array, u16, f64)>,
    _on_end: Closure<dyn FnMut(JsValue)>,
    channels: u16,
    sample_rate: u32,
    highpass_hz: u32,
    /// Samples not yet given to the app: less than one chunk, interleaved.
    pending: Vec<f32>,
    last_audio_ms: f64,
    /// The last watchdog check found no new data for [`SILENT_MS`].
    silent: bool,
    /// The user was told that sound is being lost.
    told_lost: bool,
    /// The connection ended and is being cleaned up.
    ended: bool,
}

thread_local! {
    static CLIENT: RefCell<Option<Client>> = const { RefCell::new(None) };
    /// The mic the user chose, or the one selected when it was plugged in.
    static CHOSEN: RefCell<Option<UsbDevice>> = const { RefCell::new(None) };
    static OPEN: RefCell<Option<OpenMic>> = const { RefCell::new(None) };
    /// True while [`open`] runs.
    static OPENING: Cell<bool> = const { Cell::new(false) };
    /// The last close, which has to finish before the device opens again.
    static CLOSING: RefCell<Option<js_sys::Promise>> = const { RefCell::new(None) };
    /// Counts opened mics, so that an earlier mic's watchdog ends.
    static OPEN_COUNT: Cell<u32> = const { Cell::new(0) };
    static WAKE_LOCK: RefCell<Option<WakeLockSentinel>> = const { RefCell::new(None) };
}

// ── Choosing the mic ────────────────────────────────────────────────────

fn navigator_usb() -> Option<web_sys::EventTarget> {
    let navigator = web_sys::window()?.navigator();
    let usb = js_sys::Reflect::get(&navigator, &"usb".into()).ok()?;
    usb.is_object().then(|| usb.unchecked_into())
}

/// Whether the app offers the mic: it is turned on in this browser, and the
/// browser can read it. False in the Tauri apps, which read USB mics
/// themselves (Windows's WebView2 has WebUSB too).
pub fn supported(state: &AppState) -> bool {
    !state.is_tauri && navigator_usb().is_some() && turned_on()
}

/// Whether `?batmic=on` was used in this browser. The choice is stored, so
/// later visits do not need it in the address.
fn turned_on() -> bool {
    use crate::settings;
    let address = web_sys::window().and_then(|w| w.location().search().ok());
    if let Some(on) = address.as_deref().and_then(address_choice) {
        settings::set_bool(settings::keys::BAT_MIC_SHOWN, on);
        return on;
    }
    settings::get_bool(settings::keys::BAT_MIC_SHOWN, false)
}

/// The `batmic` value in an address's query string: "on" or "off".
fn address_choice(search: &str) -> Option<bool> {
    let query = search.strip_prefix('?').unwrap_or(search);
    query.split('&').find_map(|part| match part {
        "batmic=on" => Some(true),
        "batmic=off" => Some(false),
        _ => None,
    })
}

async fn client() -> Result<Client, JsValue> {
    if let Some(c) = CLIENT.with(|c| c.borrow().clone()) {
        return Ok(c);
    }
    let c: Client = JsFuture::from(webusb_mic_module()).await?.unchecked_into();
    CLIENT.with(|slot| *slot.borrow_mut() = Some(c.clone()));
    Ok(c)
}

/// A mic that is plugged in and that this site may already use.
async fn known_device() -> Option<UsbDevice> {
    let found = JsFuture::from(client().await.ok()?.bat_mic().known())
        .await
        .ok()?;
    (!found.is_null()).then(|| found.unchecked_into::<BatMic>().device())
}

fn device_name(device: &UsbDevice) -> String {
    device
        .product_name()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Batchi Bat Mic".to_string())
}

/// The name of the mic that can be used without the browser's device list.
pub async fn known_name() -> Option<String> {
    known_device().await.map(|d| device_name(&d))
}

fn error_text(e: &JsValue, key: &str) -> String {
    js_sys::Reflect::get(e, &key.into())
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

/// An error from the USB connection itself, not from `bat-mic-usb.js`.
fn is_usb_error(e: &JsValue) -> bool {
    e.is_instance_of::<web_sys::DomException>()
}

fn problem_from(e: &JsValue) -> WebUsbProblem {
    let message = error_text(e, "message");
    if !is_usb_error(e) {
        return WebUsbProblem::UnknownFormat(message);
    }
    match error_text(e, "name").as_str() {
        "SecurityError" => WebUsbProblem::Denied,
        "NotFoundError" => WebUsbProblem::NotPluggedIn,
        _ => WebUsbProblem::OpenFailed(message),
    }
}

/// Opens the device and reads what it is. It stays open.
async fn open_device(device: &UsbDevice) -> Result<BatMic, WebUsbProblem> {
    let closing = CLOSING.with(|c| c.borrow_mut().take());
    if let Some(closing) = closing {
        let _ = JsFuture::from(closing).await;
    }
    let class = client().await.map_err(|e| problem_from(&e))?.bat_mic();
    // A new BatMic each time: its read loop ends when the device is closed, and
    // may still be ending.
    let class: &js_sys::Function = class.unchecked_ref();
    let mic: BatMic = js_sys::Reflect::construct(class, &js_sys::Array::of1(device))
        .map_err(|e| problem_from(&e))?
        .unchecked_into();
    if let Err(e) = JsFuture::from(mic.open()).await {
        log::warn!("The WebUSB mic did not open: {e:?}");
        close_device(&mic);
        return Err(problem_from(&e));
    }
    Ok(mic)
}

fn close_device(mic: &BatMic) {
    let closed = mic.close();
    let settled = future_to_promise(async move {
        let _ = JsFuture::from(closed).await;
        Ok(JsValue::UNDEFINED)
    });
    CLOSING.with(|c| *c.borrow_mut() = Some(settled));
}

/// Connect the mic and make it the app's microphone, for Choose Microphone.
/// With `known`, uses the mic this site may already use; otherwise opens the
/// browser's device list, so call it from a click. Opens the mic once, so that
/// a system's permission question and any problem come now. False when it did
/// not work; `webusb_problem` then says why.
pub async fn choose(state: &AppState, known: bool) -> bool {
    state.mic.webusb_problem().set(None);
    let device = if known {
        known_device().await.ok_or(WebUsbProblem::NotPluggedIn)
    } else {
        request_device().await
    };
    let result = match device {
        // It is the open mic already.
        Ok(device) if is_open() => Ok(device),
        Ok(device) => open_device(&device).await.map(|mic| {
            close_device(&mic);
            device
        }),
        Err(problem) => Err(problem),
    };
    match result {
        Ok(device) => {
            if state.mic.recording().get_untracked() {
                // End a recording from another mic first: its metadata takes
                // the mic's name from the state, in a task of its own.
                microphone::toggle_record(state).await;
                crate::web_util::sleep_ms(0).await;
            }
            select(state, device);
            true
        }
        Err(problem) => {
            state.log_debug("warn", format!("WebUSB mic: {problem:?}"));
            state.mic.webusb_problem().set(Some(problem));
            false
        }
    }
}

async fn request_device() -> Result<UsbDevice, WebUsbProblem> {
    let class = client().await.map_err(|e| problem_from(&e))?.bat_mic();
    match JsFuture::from(class.request()).await {
        Ok(mic) => Ok(mic.unchecked_into::<BatMic>().device()),
        Err(e) => Err(match problem_from(&e) {
            // From the device list this means that it was closed.
            WebUsbProblem::NotPluggedIn => WebUsbProblem::NotChosen,
            other => other,
        }),
    }
}

/// Make `device` the app's microphone, without opening it.
fn select(state: &AppState, device: UsbDevice) {
    if MicBackend::Browser.is_open() || is_open() {
        // Before the backend changes: this closes the current one.
        microphone::stop_all(state);
    }
    let name = device_name(&device);
    CHOSEN.with(|c| *c.borrow_mut() = Some(device));
    state.mic.webusb_problem().set(None);
    state.mic.device_name().set(Some(name.clone()));
    state.mic.backend().set(Some(MicBackend::WebUsb));
    state.mic.strategy().set(MicStrategy::Selected);
    state.mic.selected_device().set(Some(name.clone()));
    state.mic.device_info().set(Some(MicDeviceInfo {
        name,
        connection_type: "USB".to_string(),
        supported_rates: vec![SAMPLE_RATE],
        supported_bit_depths: vec![BITS],
        max_channels: 2,
    }));
    state.mic.hardware_rates().set(vec![SAMPLE_RATE]);
    state.mic.acquisition_state().set(MicAcquisitionState::Idle);
    state.mic.usb_connected().set(true);
}

/// The user chose another microphone setting: stop using this mic, if the app
/// uses it.
pub fn deselect(state: &AppState) {
    if state.mic.backend().get_untracked() != Some(MicBackend::WebUsb) {
        return;
    }
    if is_open() {
        microphone::stop_all(state);
    }
    state.mic.backend().set(None);
    state.mic.selected_device().set(None);
    state.mic.device_info().set(None);
    state.mic.hardware_rates().set(Vec::new());
}

// ── At start-up ─────────────────────────────────────────────────────────

/// Select the mic when it is plugged in and this site may already use it, and
/// keep the screen on while it records. Does nothing unless [`supported`].
pub fn install(state: AppState) {
    if !supported(&state) {
        return;
    }
    let Some(usb) = navigator_usb() else {
        return;
    };
    let on_connect = Closure::<dyn Fn()>::new(move || {
        // An open Choose Microphone lists the mic.
        state.mic.hotplug_seq().update(|n| *n = n.wrapping_add(1));
        spawn_local(select_if_known(state));
    });
    let on_disconnect = Closure::<dyn Fn(JsValue)>::new(move |event: JsValue| {
        state.mic.hotplug_seq().update(|n| *n = n.wrapping_add(1));
        let device = js_sys::Reflect::get(&event, &"device".into()).unwrap_or_default();
        let chosen = CHOSEN.with(|c| c.borrow().as_ref().is_some_and(|d| **d == device));
        if !chosen {
            return;
        }
        if is_open() {
            connection_ended(&state, None);
        } else {
            unplugged(&state);
            state.show_info_toast(DISCONNECTED);
        }
    });
    let _ = usb.add_event_listener_with_callback("connect", on_connect.as_ref().unchecked_ref());
    let _ =
        usb.add_event_listener_with_callback("disconnect", on_disconnect.as_ref().unchecked_ref());
    on_connect.forget();
    on_disconnect.forget();
    spawn_local(select_if_known(state));

    Effect::new(move |_| {
        // Read both, so that a change of either runs this again.
        let _ = (state.mic.recording().get(), state.mic.backend().get());
        spawn_local(update_wake_lock(state));
    });
    // The browser releases the wake lock when the page is hidden.
    let on_visible = Closure::<dyn Fn()>::new(move || spawn_local(update_wake_lock(state)));
    if let Some(document) = web_sys::window().and_then(|w| w.document()) {
        let _ = document.add_event_listener_with_callback(
            "visibilitychange",
            on_visible.as_ref().unchecked_ref(),
        );
    }
    on_visible.forget();
}

/// Select a mic this site may already use, unless the user is using or has
/// chosen another one.
async fn select_if_known(state: AppState) {
    let Some(device) = known_device().await else {
        return;
    };
    let free_to_change = match state.mic.strategy().get_untracked() {
        MicStrategy::Ask => true,
        // "Browser default", which is also the setting the web app starts with.
        MicStrategy::Browser => state.mic.selected_device().get_untracked().is_none(),
        MicStrategy::Selected | MicStrategy::None => false,
    };
    if free_to_change
        && !state.mic.listening().get_untracked()
        && !state.mic.recording().get_untracked()
        && !state.mic.starting_recording().get_untracked()
        && !state.mic.show_chooser().get_untracked()
    {
        select(&state, device);
    }
}

fn wants_wake_lock(state: &AppState) -> bool {
    let visible = web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| !d.hidden());
    visible
        && state.mic.recording().get_untracked()
        && state.mic.backend().get_untracked() == Some(MicBackend::WebUsb)
}

/// Hold a screen wake lock while this mic records: a phone with its screen off
/// stops the page, and with it the recording.
async fn update_wake_lock(state: AppState) {
    let held = WAKE_LOCK.with(|w| w.borrow().as_ref().is_some_and(|l| !l.released()));
    if !wants_wake_lock(&state) {
        if let Some(lock) = WAKE_LOCK.with(|w| w.borrow_mut().take()) {
            let _ = JsFuture::from(lock.release()).await;
        }
    } else if !held {
        let Ok(lock) = JsFuture::from(screen_wake_lock()).await else {
            return;
        };
        if lock.is_null() {
            return;
        }
        let lock: WakeLockSentinel = lock.unchecked_into();
        let earlier = if wants_wake_lock(&state) {
            WAKE_LOCK.with(|w| w.borrow_mut().replace(lock))
        } else {
            // The recording stopped in the meantime.
            Some(lock)
        };
        if let Some(lock) = earlier {
            let _ = JsFuture::from(lock.release()).await;
        }
    }
}

// ── The open mic ────────────────────────────────────────────────────────

pub(super) fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

/// The frequency below which the open mic removes sound.
pub(super) fn highpass_hz() -> Option<u32> {
    OPEN.with(|o| o.borrow().as_ref().map(|m| m.highpass_hz))
}

/// Take the samples not yet given to the app, and their channel count.
pub(super) fn take_pending() -> (Vec<f32>, u16) {
    OPEN.with(|o| match o.borrow_mut().as_mut() {
        Some(m) => (std::mem::take(&mut m.pending), m.channels),
        None => (Vec::new(), 1),
    })
}

/// Open the chosen mic and start its stream. On failure, `webusb_problem` says
/// why, and Choose Microphone shows it.
pub(super) async fn open(state: &AppState) -> bool {
    while OPENING.with(Cell::get) {
        crate::web_util::sleep_ms(20).await;
    }
    if is_open() {
        return true;
    }
    OPENING.with(|o| o.set(true));
    let result = open_and_start(state).await;
    OPENING.with(|o| o.set(false));
    match result {
        Ok(()) => true,
        Err(problem) => {
            state.log_debug("error", format!("WebUSB mic: {problem:?}"));
            close(state);
            state.mic.webusb_problem().set(Some(problem));
            false
        }
    }
}

async fn open_and_start(state: &AppState) -> Result<(), WebUsbProblem> {
    let device = match CHOSEN.with(|c| c.borrow().clone()) {
        Some(device) => device,
        None => known_device().await.ok_or(WebUsbProblem::NotPluggedIn)?,
    };
    let mic = open_device(&device).await?;
    let info = mic.info();
    let sample_rate = info.sample_rate();
    let channels = match state.mic.channel_mode().get_untracked() {
        ChannelMode::Stereo => info.max_channels().min(2),
        // The mic sends its left microphone only.
        ChannelMode::Mono => 1,
    };
    state.mic.sample_rate().set(sample_rate);
    state.mic.bits_per_sample().set(BITS);
    state.mic.is_float().set(false);
    // "USB" in the connection type makes the recording's metadata name the mic.
    state.mic.device_name().set(Some(device_name(&device)));
    state.mic.manufacturer().set(device.manufacturer_name());
    state
        .mic
        .connection_type()
        .set(Some("USB (WebUSB)".to_string()));
    if !setup_het_context(state).await {
        close_device(&mic);
        return Err(WebUsbProblem::OpenFailed(
            "The browser did not start its audio output.".to_string(),
        ));
    }

    let st = *state;
    let on_audio = Closure::<dyn FnMut(js_sys::Int16Array, u16, f64)>::new(
        move |samples: js_sys::Int16Array, channels: u16, lost_before: f64| {
            receive(&st, &samples, channels, lost_before as usize);
        },
    );
    let on_end = Closure::<dyn FnMut(JsValue)>::new(move |error: JsValue| {
        connection_ended(&st, Some(error))
    });
    let options = js_sys::Object::new();
    for (key, value) in [
        ("channels", &JsValue::from(channels)),
        ("onAudio", on_audio.as_ref()),
        ("onEnd", on_end.as_ref()),
    ] {
        let _ = js_sys::Reflect::set(&options, &key.into(), value);
    }
    let count = OPEN_COUNT.with(|c| {
        c.set(c.get().wrapping_add(1));
        c.get()
    });
    OPEN.with(|o| {
        *o.borrow_mut() = Some(OpenMic {
            mic,
            start_options: options.into(),
            _on_audio: on_audio,
            _on_end: on_end,
            channels,
            sample_rate,
            highpass_hz: info.highpass_hz(),
            pending: Vec::new(),
            last_audio_ms: 0.0,
            silent: false,
            told_lost: false,
            ended: false,
        })
    });
    start_stream().await.map_err(|e| problem_from(&e))?;
    spawn_local(watch_stream(*state, count));
    log::info!("WebUSB mic opened at {sample_rate} Hz, {channels} channel(s)");
    Ok(())
}

/// Start the open mic's stream, or start it again.
async fn start_stream() -> Result<(), JsValue> {
    let started = OPEN.with(|o| {
        o.borrow_mut().as_mut().map(|m| {
            m.pending.clear();
            m.last_audio_ms = js_sys::Date::now();
            m.silent = false;
            m.mic.start(&m.start_options)
        })
    });
    match started {
        Some(promise) => JsFuture::from(promise).await.map(|_| ()),
        None => Ok(()),
    }
}

/// Close the mic and clean up its audio. The device itself closes a little
/// later; [`open_device`] waits for that.
pub(super) fn close(state: &AppState) {
    if let Some(open) = OPEN.with(|o| o.borrow_mut().take()) {
        close_device(&open.mic);
        log::info!("WebUSB mic closed");
    }
    cleanup_webusb_state();
    state.mic.samples_recorded().set(0);
}

/// One block from the mic. `lost_before` frames are missing just before it.
fn receive(state: &AppState, samples: &js_sys::Int16Array, channels: u16, lost_before: usize) {
    let live = state.mic.listening().get_untracked() || state.mic.recording().get_untracked();
    let expected = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let Some(m) = o.as_mut() else { return false };
        m.last_audio_ms = js_sys::Date::now();
        m.silent = false;
        if !live {
            m.pending.clear();
        }
        m.channels == channels
    });
    if !live || !expected {
        return;
    }
    if lost_before > 0 {
        let (before_gap, _) = take_pending();
        process_webusb_chunk(state, &before_gap, channels);
        store_lost_web_audio(lost_before, channels);
        tell_lost(state, channels);
    }
    let chunk = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let m = o.as_mut()?;
        // 1/32768, so that a 16-bit recording has exactly the mic's samples.
        m.pending
            .extend(samples.to_vec().iter().map(|&s| f32::from(s) / 32_768.0));
        let frames = m.pending.len() / channels as usize;
        (frames as f64 >= f64::from(m.sample_rate) * CHUNK_SECS)
            .then(|| std::mem::take(&mut m.pending))
    });
    if let Some(chunk) = chunk {
        process_webusb_chunk(state, &chunk, channels);
    }
}

/// Tell the user, once for each time the mic is opened, that sound is lost.
fn tell_lost(state: &AppState, channels: u16) {
    let told = OPEN.with(|o| {
        o.borrow_mut()
            .as_mut()
            .is_none_or(|m| std::mem::replace(&mut m.told_lost, true))
    });
    if !told {
        state.show_error_toast(if channels == 2 {
            "Some sound was lost: USB data was read too slowly. To halve the data, set Channels to Mono in the microphone options."
        } else {
            "Some sound was lost: USB data was read too slowly. The lost parts are silent."
        });
    }
}

/// Start the stream again when no data arrives, until the mic is closed. A
/// recording ends there: the new stream counts frames from 0, so the length of
/// the gap is not known.
async fn watch_stream(state: AppState, count: u32) {
    loop {
        crate::web_util::sleep_ms(WATCHDOG_MS).await;
        let still_open = || is_open() && OPEN_COUNT.with(Cell::get) == count;
        if !still_open() {
            return;
        }
        // Two checks in a row: after the phone froze the page, the first one
        // can run before data that has already arrived is read.
        let stopped = OPEN.with(|o| {
            o.borrow_mut().as_mut().is_some_and(|m| {
                let silent = js_sys::Date::now() - m.last_audio_ms >= SILENT_MS;
                std::mem::replace(&mut m.silent, silent) && silent && !m.ended
            })
        });
        if !stopped {
            continue;
        }
        state.log_debug("warn", "WebUSB mic: no data, starting the stream again");
        if state.mic.recording().get_untracked() {
            microphone::toggle_record(&state).await;
            state.show_error_toast(
                "Recording stopped: no data from the USB mic. The unsaved recording is in the file list.",
            );
        }
        if !still_open() {
            return;
        }
        if let Err(e) = start_stream().await {
            connection_ended(&state, Some(e));
        }
    }
}

/// The stream ended without being stopped. `error` is a `DOMException` when the
/// connection failed, usually because the mic was unplugged; `None` when the
/// browser said that it was unplugged; and another error when the data was
/// impossible.
fn connection_ended(state: &AppState, error: Option<JsValue>) {
    let handled = OPEN.with(|o| {
        o.borrow_mut()
            .as_mut()
            .is_none_or(|m| std::mem::replace(&mut m.ended, true))
    });
    if handled {
        return;
    }
    let recording = state.mic.recording().get_untracked();
    let listening = state.mic.listening().get_untracked();
    if let Some(e) = &error {
        state.log_debug("error", format!("WebUSB mic: {}", error_text(e, "message")));
    }
    // Finishes a recording with the sound that arrived.
    microphone::stop_all(state);
    if error.as_ref().is_none_or(is_usb_error) {
        unplugged(state);
        if recording {
            state.show_error_toast(
                "Recording stopped: USB mic disconnected. The unsaved recording is in the file list.",
            );
        } else {
            state.show_info_toast(DISCONNECTED);
        }
    } else if recording {
        state.show_error_toast(
            "Recording stopped: invalid data from the USB mic. The unsaved recording is in the file list.",
        );
    } else if listening {
        state.show_error_toast(
            "Listening stopped: invalid data from the USB mic. Press Listen to start again.",
        );
    }
}

/// Forget the unplugged mic. The next Listen or Record asks for a microphone,
/// so that it does not record with the phone's own one without the user
/// noticing.
fn unplugged(state: &AppState) {
    CHOSEN.with(|c| *c.borrow_mut() = None);
    state.mic.usb_connected().set(false);
    if state.mic.backend().get_untracked() == Some(MicBackend::WebUsb) {
        state.mic.strategy().set(MicStrategy::Ask);
        state.mic.backend().set(None);
        state.mic.selected_device().set(None);
        state.mic.device_info().set(None);
        state.mic.hardware_rates().set(Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::address_choice;

    #[test]
    fn the_address_turns_the_mic_on_or_off() {
        assert_eq!(address_choice("?batmic=on"), Some(true));
        assert_eq!(address_choice("?pc=rec&batmic=off"), Some(false));
        assert_eq!(address_choice(""), None);
        assert_eq!(address_choice("?batmic=onward"), None);
        assert_eq!(address_choice("?notbatmic=on"), None);
    }
}
