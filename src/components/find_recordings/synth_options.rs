//! A synthesizer's Options: its own page, with every setting, in a large dialog over the
//! library. The page is `synths/batsune/index.html` or `synths/dream/index.html` in an
//! `<iframe>`, opened with `embed=1` and the species in its address.
//!
//! The page tells the app what happened with `postMessage`; the app sends it nothing.
//! Each message is `{app: "oversample-synth", type}`:
//! - `loading`: the page is there and downloads its data (BirdNET dream). It shows how
//!   much has arrived, or an error with Retry, so the app takes its own message off;
//! - `ready`: the page can be used;
//! - `load`, with `name` and `wav` (an ArrayBuffer): Load was pressed. The sound opens as
//!   a file, and this dialog and the library close;
//! - `close`: Escape was pressed and nothing in the page used it. Keys pressed in the
//!   page do not reach the app's own Escape listener.

use js_sys::{Reflect, Uint8Array};
use leptos::html;
use leptos::portal::Portal;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::{JsCast, JsValue};

use crate::components::modal::Modal;
use crate::web_util::sleep_ms;

use super::model::Find;
use super::preview::encode_component;
use super::synth::{open_sound, DefaultSound, SynthLine};
use super::text::*;

/// How long the page may take to send its first message, `loading` or `ready`.
const ANSWER_WITHIN_MS: i32 = 20_000;

#[derive(Clone, Debug, PartialEq)]
enum Page {
    /// Covered by "Loading options".
    Loading,
    /// It has sent `loading` or `ready`, and is seen.
    Shown,
    /// It sent nothing in time.
    Failed,
}

/// The page's address, relative to the app's own, so that it works at a site's root, in a
/// folder and in the desktop and Android apps.
fn page_url(line: &SynthLine) -> String {
    let (folder, species) = match line.sound {
        DefaultSound::Batsune(s) => ("batsune", encode_component(&s.id)),
        DefaultSound::Dream(row) => (
            "dream",
            // The page names the unchanged sound after `name`, so its file has the name
            // that the line's own Load gives it, and the sound opens once.
            format!(
                "{}&row={row}&name={}",
                encode_component(&line.item.scientific()),
                encode_component(&super::synth::species_name(&line.item)),
            ),
        ),
    };
    format!(
        "synths/{folder}/index.html?embed=1&species={species}&v={}",
        crate::version::APP_VERSION
    )
}

/// A file name from the page: without a folder, and ending in ".wav".
fn wav_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if name.to_ascii_lowercase().ends_with(".wav") {
        name.to_string()
    } else {
        format!("{}.wav", if name.is_empty() { "synth" } else { name })
    }
}

pub(super) fn synth_options(f: Find, line: SynthLine) -> impl IntoView {
    let page = RwSignal::new(Page::Loading);
    // Goes up with each Try again, which loads the page anew.
    let attempt = RwSignal::new(0u32);
    // The file being opened, and why the last one did not open.
    let opening = RwSignal::new(None::<String>);
    let error = RwSignal::new(None::<String>);
    let frame = NodeRef::<html::Iframe>::new();
    let close = move || f.synth_options.set(None);

    Effect::new(move |_| {
        let this = attempt.get();
        page.set(Page::Loading);
        spawn_local(async move {
            sleep_ms(ANSWER_WITHIN_MS).await;
            if attempt.try_get_untracked() == Some(this)
                && page.try_get_untracked() == Some(Page::Loading)
            {
                page.try_set(Page::Failed);
            }
        });
    });

    let load = {
        let line = line.clone();
        move |name: String, wav: Vec<u8>| {
            if opening.with_untracked(Option::is_some) {
                return;
            }
            error.set(None);
            opening.set(Some(name.clone()));
            let line = line.clone();
            spawn_local(async move {
                // Long enough for the browser to draw the message before the file is
                // decoded, which holds the page.
                sleep_ms(50).await;
                let species = line.species_of(&name, &wav);
                let species = species.as_ref().map(|(en, sci)| (*en, sci.as_str()));
                let result =
                    open_sound(f.state, line.sound.site(), name.clone(), &wav, species).await;
                match result {
                    Ok(()) => f.close(),
                    Err(reason) => {
                        log::error!("Synth options: {name}: {reason}");
                        error.try_set(Some(fill(
                            SYNTH_OPEN_FAILED,
                            &[("name", &name), ("reason", &reason)],
                        )));
                        opening.try_set(None);
                    }
                }
            });
        }
    };

    let messages = window_event_listener_untyped("message", move |ev: web_sys::Event| {
        let Some(ev) = ev.dyn_ref::<web_sys::MessageEvent>() else {
            return;
        };
        let Some(el) = frame.try_get_untracked().flatten() else {
            return;
        };
        // Only the page in this dialog.
        let from_page = match (ev.source(), el.content_window()) {
            (Some(source), Some(window)) => {
                let (source, window): (&JsValue, &JsValue) = (source.as_ref(), window.as_ref());
                source == window
            }
            _ => false,
        };
        let data = ev.data();
        let get = |name: &str| Reflect::get(&data, &name.into()).unwrap_or(JsValue::UNDEFINED);
        if !from_page || !data.is_object() || get("app") != "oversample-synth" {
            return;
        }
        match get("type").as_string().as_deref() {
            Some("loading") => page.set(Page::Shown),
            Some("ready") => {
                page.set(Page::Shown);
                // Keys go to the page from the start.
                let _ = el.focus();
            }
            Some("load") => {
                let wav = Uint8Array::new(&get("wav")).to_vec();
                load(wav_name(&get("name").as_string().unwrap_or_default()), wav);
            }
            Some("close") => close(),
            _ => {}
        }
    });
    on_cleanup(move || messages.remove());

    let title = StoredValue::new(fill(OPTIONS_LABEL, &[("synth", line.synth())]));
    let url = StoredValue::new(page_url(&line));
    view! {
        <Portal>
            <Modal
                title=title.get_value()
                on_close=move |_| close()
                class="synth-options"
                overlay_class="synth-options-overlay"
            >
                {move || error.get().map(|msg| view! {
                    <div class="xc-error" role="alert">
                        <span>{msg}</span>
                        <button
                            class="xc-error-dismiss"
                            title="Dismiss"
                            on:click=move |_| error.set(None)
                        >{"\u{00D7}"}</button>
                    </div>
                })}
                <div class="synth-options-body">
                    {move || {
                        attempt.track();
                        view! {
                            <iframe
                                node_ref=frame
                                class="synth-options-page"
                                src=url.get_value()
                                title=title.get_value()
                            ></iframe>
                        }
                    }}
                    {move || match (page.get(), opening.get()) {
                        (Page::Loading, _) => Some(view! {
                            <div class="synth-options-note" role="status">
                                <span class="find-spinner" aria-hidden="true"></span>
                                {OPTIONS_LOADING}
                            </div>
                        }.into_any()),
                        (Page::Failed, _) => Some(view! {
                            <div class="synth-options-note" role="alert">
                                {OPTIONS_FAILED}
                                <button
                                    class="xc-btn"
                                    on:click=move |_| attempt.update(|a| *a += 1)
                                >{TRY_AGAIN}</button>
                            </div>
                        }.into_any()),
                        (Page::Shown, Some(name)) => Some(view! {
                            <div class="synth-options-note" role="status">
                                <span class="find-spinner" aria-hidden="true"></span>
                                {fill(OPTIONS_OPENING, &[("name", &name)])}
                            </div>
                        }.into_any()),
                        (Page::Shown, None) => None,
                    }}
                </div>
            </Modal>
        </Portal>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_have_no_folder_and_end_in_wav() {
        assert_eq!(wav_name("a_synthetic.wav"), "a_synthetic.wav");
        assert_eq!(wav_name("a.WAV"), "a.WAV");
        assert_eq!(wav_name("../x/a"), "a.wav");
        assert_eq!(wav_name("c:\\x\\"), "synth.wav");
        assert_eq!(wav_name(""), "synth.wav");
    }
}
