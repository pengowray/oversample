//! Preview: plays a result row's recording in the dialog, through one audio element
//! shared by every row. Starting a row's preview stops the one before.

use std::cell::RefCell;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::icons::Icon;
use crate::search_client::RecordingItem;

use super::model::Find;
use super::text::*;

/// Files at this sample rate or more are taken as ultrasonic recordings (bats, mostly).
/// The preview plays a file at its own speed, where bat calls are out of hearing, so
/// those rows get no preview button; Load opens them with heterodyne or time expansion.
/// A slowed preview (`playbackRate` 0.1 with `preservesPitch` off) is not reliable:
/// Firefox mutes audio below 0.25x, and browsers differ on which high-rate WAVs they
/// decode.
const ULTRASONIC_SMP: u32 = 96_000;

/// Whether a result row gets a preview button. Below [`ULTRASONIC_SMP`] the whole file
/// is in the audible range, including bats recorded through a heterodyne detector and
/// time-expanded files. With no rate, bats are left out unless the file is time
/// expanded; `grp` is the group of the listed species, or of the Group filter.
pub(super) fn has_preview(item: &RecordingItem, grp: Option<&str>) -> bool {
    match item.smp {
        Some(r) => r < ULTRASONIC_SMP,
        None => grp != Some("bats") || item.time_expansion.is_some_and(|te| te > 1.0),
    }
}

/// `encodeURIComponent`, so the URL can be built and tested outside a browser.
fn encode_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The server's copy of a recording whose host does not let the browser fetch it.
pub(super) fn relay_url(proxy_base: &str, id: &str) -> String {
    format!("{proxy_base}/search/audio/{}", encode_component(id))
}

/// Where the preview streams a recording from: the same places Load fetches it from.
/// Xeno-canto recordings come through the server's `/xc/audio`, which needs no key and
/// leaves the file in the server's cache for a Load that follows.
pub(super) fn preview_url(item: &RecordingItem, proxy_base: &str) -> Option<String> {
    match item.audio_via.as_str() {
        "xc" => item
            .xc_number()
            .map(|n| format!("{proxy_base}/xc/audio/{n}")),
        "proxy" => Some(relay_url(proxy_base, &item.id)),
        _ => Some(item.audio_url.clone()).filter(|u| !u.is_empty()),
    }
}

/// Why a preview failed, from the audio element's `MediaError` code. `None` for an
/// aborted load (a new preview or Stop).
fn media_error_reason(code: u16) -> Option<&'static str> {
    match code {
        1 => None,
        2 => Some("network error"),
        3 => Some("the browser could not decode the file"),
        4 => Some("file not found, or in a format this browser can't play"),
        _ => Some("unknown error"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PreviewState {
    Loading,
    Playing,
    Failed,
}

/// The row whose preview is loading, playing or last failed.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Preview {
    id: String,
    name: String,
    state: PreviewState,
}

thread_local! {
    /// The dialog's one audio element, shared by every row. Kept here as well as in the
    /// view, so closing the dialog can stop it after its reactive nodes are gone.
    pub(super) static PREVIEW_AUDIO: RefCell<Option<web_sys::HtmlAudioElement>> = const { RefCell::new(None) };
}

/// Stops the preview and ends its download.
pub(super) fn silence_preview() {
    PREVIEW_AUDIO.with(|a| {
        if let Some(el) = a.borrow().as_ref() {
            let _ = el.pause();
            let _ = el.remove_attribute("src");
            el.load();
        }
    });
}

/// A small square: the Stop button's icon, drawn like [`Icon`]'s set.
fn stop_icon() -> impl IntoView {
    view! {
        <svg class="icon" viewBox="0 0 24 24" width="1em" height="1em" aria-hidden="true">
            <rect x="6" y="6" width="12" height="12" rx="1.5" fill="currentColor"/>
        </svg>
    }
}

impl Find {
    pub fn stop_preview(self) {
        silence_preview();
        self.preview.try_set(None);
    }

    /// Marks the current row as failed and says why in the error bar.
    fn fail_preview(self, reason: &str) {
        let Some(name) = self
            .preview
            .try_with_untracked(|p| {
                p.as_ref()
                    .filter(|p| p.state != PreviewState::Failed)
                    .map(|p| p.name.clone())
            })
            .flatten()
        else {
            return;
        };
        silence_preview();
        self.preview.try_update(|p| {
            if let Some(p) = p {
                p.state = PreviewState::Failed;
            }
        });
        self.error.try_set(Some(fill(
            PREVIEW_FAILED,
            &[("name", &name), ("reason", reason)],
        )));
    }

    pub fn set_preview_state(self, state: PreviewState) {
        self.preview.update(|p| {
            if let Some(p) = p.as_mut().filter(|p| p.state != PreviewState::Failed) {
                p.state = state;
            }
        });
    }

    pub fn on_preview_error(self) {
        let code = PREVIEW_AUDIO.with(|a| {
            a.borrow().as_ref().and_then(|el| {
                let err = js_sys::Reflect::get(el, &"error".into()).ok()?;
                js_sys::Reflect::get(&err, &"code".into()).ok()?.as_f64()
            })
        });
        let Some(code) = code else {
            return;
        };
        if let Some(reason) = media_error_reason(code as u16) {
            self.fail_preview(reason);
        }
    }

    /// The row's button: plays its preview, or stops it while it loads or plays.
    fn toggle_preview(self, id: String, name: String, url: String) {
        let preview = self.preview;
        let current = preview.with_untracked(|p| {
            p.as_ref()
                .filter(|p| p.id == id && p.state != PreviewState::Failed)
                .is_some()
        });
        if current {
            self.stop_preview();
            return;
        }
        let Some(el) = PREVIEW_AUDIO.with(|a| a.borrow().clone()) else {
            return;
        };
        if preview.with_untracked(|p| p.as_ref().is_some_and(|p| p.state == PreviewState::Failed)) {
            self.error.set(None);
        }
        preview.set(Some(Preview {
            id: id.clone(),
            name,
            state: PreviewState::Loading,
        }));
        el.set_src(&url);
        let played = match el.play() {
            Ok(promise) => promise,
            Err(_) => {
                self.fail_preview("the browser blocked playback");
                return;
            }
        };
        spawn_local(async move {
            let Err(e) = wasm_bindgen_futures::JsFuture::from(played).await else {
                return;
            };
            // AbortError: a newer preview or Stop. NotSupportedError: the element's
            // error event gives the reason.
            let kind = js_sys::Reflect::get(&e, &"name".into())
                .ok()
                .and_then(|n| n.as_string())
                .unwrap_or_default();
            if matches!(kind.as_str(), "AbortError" | "NotSupportedError") {
                return;
            }
            if preview.try_with_untracked(|p| p.as_ref().is_some_and(|p| p.id == id)) == Some(true)
            {
                let reason = if kind == "NotAllowedError" {
                    "the browser blocked playback".to_string()
                } else {
                    js_sys::Reflect::get(&e, &"message".into())
                        .ok()
                        .and_then(|m| m.as_string())
                        .filter(|m| !m.is_empty())
                        .unwrap_or(kind)
                };
                self.fail_preview(&reason);
            }
        });
    }

    /// A result row's preview button, or None for a row with no preview.
    pub fn preview_button(self, item: &RecordingItem, grp: Option<&str>) -> Option<impl IntoView> {
        let preview = self.preview;
        has_preview(item, grp)
            .then(|| preview_url(item, &crate::xc_client::proxy_base()))
            .flatten()
            .map(|url| {
                let row_id = item.id.clone();
                let name = row_name(item);
                let state = Memo::new(move |_| {
                    preview.with(|p| p.as_ref().filter(|p| p.id == row_id).map(|p| p.state))
                });
                let label = move || match state.get() {
                    Some(PreviewState::Loading | PreviewState::Playing) => PREVIEW_STOP,
                    Some(PreviewState::Failed) => PREVIEW_RETRY,
                    None => PREVIEW_PLAY,
                };
                let tip = move || match state.get() {
                    Some(PreviewState::Loading) => PREVIEW_LOADING,
                    _ => label(),
                };
                let id = item.id.clone();
                view! {
                    <button
                        class="xc-btn xc-btn-small find-rec-preview"
                        class:loading=move || state.get() == Some(PreviewState::Loading)
                        class:playing=move || state.get() == Some(PreviewState::Playing)
                        class:failed=move || state.get() == Some(PreviewState::Failed)
                        aria-label=label
                        title=tip
                        aria-busy=move || (state.get() == Some(PreviewState::Loading)).then_some("true")
                        on:click=move |_| self.toggle_preview(id.clone(), name.clone(), url.clone())
                    >
                        // Loading: a spinning ring, which becomes the Stop square under
                        // the pointer (style.css).
                        {move || match state.get() {
                            Some(PreviewState::Loading) => view! {
                                <span class="find-spinner" aria-hidden="true"></span>
                                {stop_icon()}
                            }
                            .into_any(),
                            Some(PreviewState::Playing) => stop_icon().into_any(),
                            _ => view! { <Icon kind=Icon::Play /> }.into_any(),
                        }}
                    </button>
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_items::rec;
    use super::*;

    #[test]
    fn preview_only_for_audible_rates() {
        let at = |smp: u32| rec(serde_json::json!({ "smp": smp }));
        // Known rate: below 96 kHz plays, whatever the group.
        assert!(has_preview(&at(44_100), Some("bats")));
        assert!(has_preview(&at(48_000), None));
        assert!(!has_preview(&at(96_000), Some("birds")));
        assert!(!has_preview(&at(384_000), None));
        // Unknown rate: bats only when time expanded.
        let unknown = rec(serde_json::json!({}));
        assert!(has_preview(&unknown, None));
        assert!(has_preview(&unknown, Some("birds")));
        assert!(!has_preview(&unknown, Some("bats")));
        let te = rec(serde_json::json!({ "time_expansion": 10.0 }));
        assert!(has_preview(&te, Some("bats")));
    }

    #[test]
    fn preview_streams_from_where_load_fetches() {
        let base = "https://api.example";
        assert_eq!(
            preview_url(&rec(serde_json::json!({})), base).as_deref(),
            Some("https://api.example/xc/audio/928094")
        );
        let relayed = rec(serde_json::json!({
            "id": "inat:123/0", "source": "inat", "audio_via": "proxy",
            "audio_url": "https://static.inaturalist.org/sounds/1.m4a",
        }));
        assert_eq!(
            preview_url(&relayed, base).as_deref(),
            Some("https://api.example/search/audio/inat%3A123%2F0")
        );
        let direct = rec(serde_json::json!({
            "id": "gbif:9", "source": "gbif", "audio_via": "direct",
            "audio_url": "https://archive.org/download/a/b.wav",
        }));
        assert_eq!(
            preview_url(&direct, base).as_deref(),
            Some("https://archive.org/download/a/b.wav")
        );
        let none =
            rec(serde_json::json!({ "id": "gbif:9", "audio_via": "direct", "audio_url": "" }));
        assert_eq!(preview_url(&none, base), None);
    }

    #[test]
    fn component_encoding_matches_the_browser() {
        assert_eq!(encode_component("inat:1/0 a"), "inat%3A1%2F0%20a");
        assert_eq!(encode_component("A-z_0.!~*'()"), "A-z_0.!~*'()");
        assert_eq!(encode_component("é"), "%C3%A9");
    }
}
