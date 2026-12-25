//! A synthesizer's Options: its own page, with every setting, in a large dialog. The page
//! is `synths/batsune/index.html` or `synths/dream/index.html` in an `<iframe>`, opened
//! with `embed=1` in its address. It is opened from two places:
//! - a species' line in the Recordings library ([`SynthPage::of_species`]), with the
//!   species in the address;
//! - "Open in Batsune" in the Info panel of a synthesizer's file ([`SynthPage::of_file`]),
//!   with `from=file` in the address and the settings from the file's metadata
//!   (`crate::synth_file`) in a message.
//!
//! The page tells the app what happened with `postMessage`. Each message is
//! `{app: "oversample-synth", type}`:
//! - `loading`: the page is there and downloads its data (BirdNET dream). It shows how
//!   much has arrived, or an error with Retry, so the app takes its own message off;
//! - `ready`: the page can be used. With a file, the app answers with
//!   `{app, type: "open", settings}`, the JSON text from the file;
//! - `opened`: the file's settings are on the page. `changed`: another version of the
//!   synthesizer made the file;
//! - `refused`, with `reason`: the page can't use the file's settings;
//! - `load`, with `name` and `wav` (an ArrayBuffer): Load was pressed. The sound opens as
//!   a file, and the dialog closes, with the library if it is open;
//! - `close`: Escape was pressed and nothing in the page used it. Keys pressed in the
//!   page do not reach the app's own Escape listener.

use js_sys::{Object, Reflect, Uint8Array};
use leptos::html;
use leptos::portal::Portal;
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::audio::guano::GuanoMetadata;
use wasm_bindgen::{JsCast, JsValue};

use crate::components::file_sidebar::load_named_bytes_id;
use crate::components::modal::Modal;
use crate::source_site::SourceSite;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::synth_file;
use crate::web_util::{encode_component, sleep_ms};

/// How long the page may take to send its first message, and to put a file's settings on
/// the page.
const ANSWER_WITHIN_MS: i32 = 20_000;

const APP: &str = "oversample-synth";

const LOADING: &str = "Loading options\u{2026}";
const FAILED: &str = "Could not load the options.";
const TRY_AGAIN: &str = "Try again";

/// The title of the dialog, and the library's Options button for screen readers. It names
/// no species: the user can choose another one in the page.
pub fn options_label(synth: &str) -> String {
    format!("{synth} options")
}

/// A sound that was made, but does not open as a file.
pub fn open_failed(name: &str, reason: &str) -> String {
    format!("Could not open {name} ({reason})")
}

/// A synthesizer's page, and what it shows first.
#[derive(Clone, Debug, PartialEq)]
pub struct SynthPage {
    pub site: SourceSite,
    /// The rest of the page's address, after `embed=1`.
    query: String,
    /// The settings of a file, as JSON.
    settings: Option<String>,
}

/// The names of a BirdNET dream's species for the page's address. The page writes them in
/// the unchanged sound's file, so that it is the file that the library's Load makes, and
/// the sound opens once.
fn dream_query(row: u16, scientific: &str, english: &str) -> String {
    format!(
        "&species={}&row={row}&name={}",
        encode_component(scientific),
        encode_component(english)
    )
}

impl SynthPage {
    /// Batsune with the default sounds of the species `id`.
    pub fn batsune(id: &str) -> Self {
        SynthPage {
            site: SourceSite::Batsune,
            query: format!("&species={}", encode_component(id)),
            settings: None,
        }
    }

    /// BirdNET dream with the song in `row`.
    pub fn dream(row: u16, scientific: &str, english: &str) -> Self {
        SynthPage {
            site: SourceSite::BirdnetDream,
            query: dream_query(row, scientific, english),
            settings: None,
        }
    }

    /// The synthesizer that made a file, with the settings in the file's metadata. None
    /// for a file without them.
    pub fn of_file(guano: Option<&GuanoMetadata>) -> Option<Self> {
        let meta = synth_file::site_metadata(guano)?;
        let settings = synth_file::settings(guano?)?;
        let json: serde_json::Value = serde_json::from_str(settings).ok()?;
        // An unchanged song keeps its species. Batsune's species is in the settings.
        let row = json.get("song").and_then(|row| row.as_u64());
        let query = match (&meta.site, row.and_then(|row| u16::try_from(row).ok())) {
            (SourceSite::BirdnetDream, Some(row)) => {
                let (english, scientific) = synth_file::imitated_names(&meta)?;
                dream_query(row, scientific, english)
            }
            _ => String::new(),
        };
        Some(SynthPage {
            query: format!("&from=file{query}"),
            settings: Some(settings.to_string()),
            site: meta.site,
        })
    }

    /// The page's address, relative to the app's own, so that it works at a site's root,
    /// in a folder and in the desktop and Android apps.
    fn url(&self) -> String {
        let folder = match self.site {
            SourceSite::Batsune => "batsune",
            _ => "dream",
        };
        format!(
            "synths/{folder}/index.html?embed=1{}&v={}",
            self.query,
            crate::version::APP_VERSION
        )
    }
}

/// Stops the player and shows `page` over the app.
pub fn open_page(state: AppState, page: SynthPage) {
    if state.playback.is_playing().get_untracked() {
        crate::audio::playback::stop(&state);
    }
    state.dialogs.synth_page().set(Some(page));
}

/// The dialog of [`open_page`]. The library has its own ([`synth_options`]), which closes
/// the library after Load.
#[component]
pub fn SynthPageDialog() -> impl IntoView {
    let state = expect_context::<AppState>();
    let close = Callback::new(move |()| state.dialogs.synth_page().set(None));
    move || {
        let page = state.dialogs.synth_page().get()?;
        Some(synth_options(state, page, close, close))
    }
}

/// Opens a WAV file of the synthesizer `site` as the current file. A synthesizer gives the
/// same name only to the same sound, so a file of that name that is open already is
/// selected. The species comes from the file's metadata (`crate::synth_file`).
pub async fn open_sound(
    state: AppState,
    site: SourceSite,
    name: String,
    wav: &[u8],
) -> Result<(), String> {
    let open = state
        .library
        .files()
        .with_untracked(|files| files.iter().position(|f| f.name == name));
    if open.is_some() {
        state.library.current_index().set(open);
        return Ok(());
    }
    let guano = oversample_core::audio::guano::parse_guano(wav);
    let site_metadata =
        synth_file::site_metadata(guano.as_ref()).unwrap_or_else(|| synth_file::rows(site, None));
    let load_id = state.loading_start(&name);
    let result = load_named_bytes_id(
        name,
        wav,
        Some(site_metadata),
        None,
        None,
        state,
        load_id,
        false,
    )
    .await;
    state.loading_done(load_id);
    let index = state.file_idx_for_id(result?);
    if index.is_some() {
        state.library.current_index().set(index);
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
enum Page {
    /// Covered by "Loading options".
    Loading,
    /// It has sent `loading` or `ready`, and is seen.
    Shown,
    /// It sent nothing in time.
    Failed,
    /// It can't use the file's settings: why.
    Refused(String),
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

fn changed_note(synth: &str) -> String {
    format!("{synth} has changed since this file was made. The sound may differ.")
}

/// Answers `ready` with the settings of the file.
fn send_settings(frame: &web_sys::HtmlIFrameElement, settings: &str) {
    let message = Object::new();
    for (key, value) in [("app", APP), ("type", "open"), ("settings", settings)] {
        let _ = Reflect::set(&message, &key.into(), &value.into());
    }
    // In the desktop and Android apps the origin can be "null", which can't be a target.
    let origin = window().location().origin().unwrap_or_default();
    let target = if origin.is_empty() || origin == "null" {
        "*"
    } else {
        &origin
    };
    if let Some(Err(e)) = frame
        .content_window()
        .map(|page| page.post_message(&message, target))
    {
        log::error!("Synth options: {e:?}");
    }
}

/// The dialog. `on_opened`: Load has opened a file.
pub fn synth_options(
    state: AppState,
    request: SynthPage,
    on_close: Callback<()>,
    on_opened: Callback<()>,
) -> impl IntoView {
    let page = RwSignal::new(Page::Loading);
    // Goes up with each Try again, which loads the page anew.
    let attempt = RwSignal::new(0u32);
    // The file being opened, and why the last one did not open.
    let opening = RwSignal::new(None::<String>);
    let error = RwSignal::new(None::<String>);
    // Another version of the synthesizer made the file, and the note about it is not closed.
    let changed = RwSignal::new(false);
    let frame = NodeRef::<html::Iframe>::new();
    let synth = StoredValue::new(request.site.name().to_string());

    Effect::new(move |_| {
        let this = attempt.get();
        page.set(Page::Loading);
        changed.set(false);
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
        let site = request.site.clone();
        move |name: String, wav: Vec<u8>| {
            if opening.with_untracked(Option::is_some) {
                return;
            }
            error.set(None);
            opening.set(Some(name.clone()));
            let site = site.clone();
            spawn_local(async move {
                // Long enough for the browser to draw the message before the file is
                // decoded, which holds the page.
                sleep_ms(50).await;
                let result = open_sound(state, site, name.clone(), &wav).await;
                match result {
                    Ok(()) => on_opened.run(()),
                    Err(reason) => {
                        log::error!("Synth options: {name}: {reason}");
                        error.try_set(Some(open_failed(&name, &reason)));
                        opening.try_set(None);
                    }
                }
            });
        }
    };

    let settings = request.settings.clone();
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
        if !from_page || !data.is_object() || get("app") != APP {
            return;
        }
        match get("type").as_string().as_deref() {
            Some("loading") => page.set(Page::Shown),
            Some("ready") => match &settings {
                None => {
                    page.set(Page::Shown);
                    // Keys go to the page from the start.
                    let _ = el.focus();
                }
                // A page that is still covered stays so until it has the settings.
                Some(settings) => send_settings(&el, settings),
            },
            Some("opened") => {
                changed.set(get("changed").is_truthy());
                page.set(Page::Shown);
                let _ = el.focus();
            }
            Some("refused") => {
                let reason = get("reason").as_string().unwrap_or_default();
                log::error!("Synth options: settings of the file: {reason}");
                page.set(Page::Refused(reason));
            }
            Some("load") => {
                let wav = Uint8Array::new(&get("wav")).to_vec();
                load(wav_name(&get("name").as_string().unwrap_or_default()), wav);
            }
            Some("close") => on_close.run(()),
            _ => {}
        }
    });
    on_cleanup(move || messages.remove());

    let title = StoredValue::new(options_label(request.site.name()));
    let url = StoredValue::new(request.url());
    view! {
        <Portal>
            <Modal
                title=title.get_value()
                on_close=on_close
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
                {move || changed.get().then(|| view! {
                    <div class="synth-options-changed" role="status">
                        <span>{changed_note(&synth.get_value())}</span>
                        <button
                            class="xc-error-dismiss"
                            title="Dismiss"
                            on:click=move |_| changed.set(false)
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
                                {LOADING}
                            </div>
                        }.into_any()),
                        (Page::Failed, _) => Some(view! {
                            <div class="synth-options-note" role="alert">
                                {FAILED}
                                <button
                                    class="xc-btn"
                                    on:click=move |_| attempt.update(|a| *a += 1)
                                >{TRY_AGAIN}</button>
                            </div>
                        }.into_any()),
                        (Page::Refused(reason), _) => Some(view! {
                            <div class="synth-options-note" role="alert">
                                {format!("Could not use the settings in this file ({reason}).")}
                            </div>
                        }.into_any()),
                        (Page::Shown, Some(name)) => Some(view! {
                            <div class="synth-options-note" role="status">
                                <span class="find-spinner" aria-hidden="true"></span>
                                {format!("Opening {name}\u{2026}")}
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

    fn file(fields: &[(&str, &str)]) -> GuanoMetadata {
        let mut guano = GuanoMetadata::new();
        for (key, value) in fields {
            guano.add(key, value);
        }
        guano
    }

    #[test]
    fn a_file_opens_with_its_settings() {
        let batsune = [
            (synth_file::NAME, "Batsune"),
            (synth_file::IMITATES, "Noctule (Nyctalus noctula)"),
            (synth_file::SETTINGS, r#"{"synth":"batsune"}"#),
        ];
        let page = SynthPage::of_file(Some(&file(&batsune))).unwrap();
        assert_eq!(page.site, SourceSite::Batsune);
        assert_eq!(page.query, "&from=file");
        assert_eq!(page.settings.as_deref(), Some(r#"{"synth":"batsune"}"#));
        assert!(page
            .url()
            .starts_with("synths/batsune/index.html?embed=1&from=file&v="));

        // An unchanged song keeps the names of its species, a changed one has none.
        let dream = |settings: &str| {
            SynthPage::of_file(Some(&file(&[
                (synth_file::NAME, "BirdNET dream"),
                (synth_file::IMITATES, "Common Blackbird (Turdus merula)"),
                (synth_file::SETTINGS, settings),
            ])))
            .map(|page| page.query)
        };
        assert_eq!(
            dream(r#"{"song":412}"#).as_deref(),
            Some("&from=file&species=Turdus%20merula&row=412&name=Common%20Blackbird")
        );
        assert_eq!(dream("{}").as_deref(), Some("&from=file"));
        assert_eq!(dream(r#"{"song":70000}"#).as_deref(), Some("&from=file"));
        assert_eq!(dream("{"), None);
    }

    #[test]
    fn a_file_without_settings_has_no_page() {
        assert_eq!(SynthPage::of_file(None), None);
        for fields in [
            &[(synth_file::NAME, "Batsune")][..],
            &[(synth_file::SETTINGS, "{}")],
        ] {
            assert_eq!(SynthPage::of_file(Some(&file(fields))), None);
        }
    }

    #[test]
    fn file_names_have_no_folder_and_end_in_wav() {
        assert_eq!(wav_name("a_synthetic.wav"), "a_synthetic.wav");
        assert_eq!(wav_name("a.WAV"), "a.WAV");
        assert_eq!(wav_name("../x/a"), "a.wav");
        assert_eq!(wav_name("c:\\x\\"), "synth.wav");
        assert_eq!(wav_name(""), "synth.wav");
    }
}
