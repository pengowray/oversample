//! Preview: plays a result row's recording in the player bar at the bottom of the
//! dialog (`player.rs`). One preview at a time: starting a row's preview stops the
//! one before.
//!
//! Recordings below [`ULTRASONIC_SMP`] stream through one `<audio>` element and start
//! at once, at their own speed (1:1).

use std::cell::RefCell;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::icons::Icon;
use crate::search_client::RecordingItem;
use crate::state::store_fields::*;

use super::model::Find;
use super::text::*;

/// Files at this sample rate or more are taken as ultrasonic recordings (bats, mostly).
/// The `<audio>` element plays a file at its own speed, where bat calls are out of
/// hearing, and browsers differ on which high-rate WAVs they decode.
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
    /// Waiting for audio: the stream is buffering.
    Loading,
    Playing,
    /// Stopped by the user or at the end; Play starts again from the playhead.
    Stopped,
    Failed,
}

impl PreviewState {
    /// The `data-state` of the player bar, for the e2e tests.
    pub fn key(self) -> &'static str {
        match self {
            PreviewState::Loading => "loading",
            PreviewState::Playing => "playing",
            PreviewState::Stopped => "stopped",
            PreviewState::Failed => "failed",
        }
    }
}

/// The recording in the player bar.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Preview {
    pub id: String,
    /// "XC928094, Daubenton's Bat".
    pub name: String,
    pub state: PreviewState,
    /// The row, for the bar's Load button.
    pub item: RecordingItem,
    pub url: String,
}

/// What the player bar's animation frames and the dialog's closing need, outside the
/// reactive graph: the signals are gone by the time the dialog's cleanup runs.
#[derive(Default)]
pub(super) struct Session {
    /// The dialog's one audio element, shared by every row.
    pub audio: Option<web_sys::HtmlAudioElement>,
    /// Where the playhead is (seconds into the recording) while the preview is not
    /// playing: where Play starts.
    pub position: f64,
    /// The recording's length in seconds, from the result row; the audio element's
    /// own duration wins once it is known.
    pub len_s: f64,
    /// While the strip is dragged: the playhead position under the pointer.
    pub drag: Option<f64>,
    pub playing: bool,
}

thread_local! {
    pub(super) static SESSION: RefCell<Session> = RefCell::new(Session::default());
}

fn audio_el() -> Option<web_sys::HtmlAudioElement> {
    SESSION.with(|s| s.borrow().audio.clone())
}

/// Stops the preview and ends its download.
pub(super) fn silence_preview() {
    if let Some(el) = audio_el() {
        let _ = el.pause();
        let _ = el.remove_attribute("src");
        el.load();
    }
    SESSION.with(|s| {
        let mut s = s.borrow_mut();
        s.playing = false;
        s.position = 0.0;
        s.drag = None;
    });
}

/// Where the playhead is, in seconds, and the recording's length (0 when unknown).
pub(super) fn position_and_length() -> (f64, f64) {
    SESSION.with(|s| {
        let s = s.borrow();
        let el = s.audio.as_ref();
        let duration = el
            .map(|e| e.duration())
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(s.len_s);
        let pos = match s.drag {
            Some(d) => d,
            None if s.playing => el.map(|e| e.current_time()).unwrap_or(s.position),
            None => s.position,
        };
        (pos, duration)
    })
}

/// A small square: the Stop button's icon, drawn like [`Icon`]'s set.
pub(super) fn stop_icon() -> impl IntoView {
    view! {
        <svg class="icon" viewBox="0 0 24 24" width="1em" height="1em" aria-hidden="true">
            <rect x="6" y="6" width="12" height="12" rx="1.5" fill="currentColor"/>
        </svg>
    }
}

impl Find {
    /// Stops the preview and takes the recording out of the player bar.
    pub fn close_preview(self) {
        silence_preview();
        self.preview.try_set(None);
    }

    /// Stops the preview and keeps it in the player bar, with the playhead where it
    /// stopped.
    pub fn stop_preview(self) {
        let had = self
            .preview
            .try_with_untracked(|p| p.as_ref().map(|p| p.state))
            .flatten();
        if let Some(el) = audio_el() {
            let at = el.current_time();
            let _ = el.pause();
            SESSION.with(|s| {
                let mut s = s.borrow_mut();
                if s.playing {
                    s.position = at;
                }
                s.playing = false;
            });
        }
        if matches!(had, Some(PreviewState::Loading | PreviewState::Playing)) {
            self.set_preview_state(PreviewState::Stopped);
        }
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
        self.set_preview_state(PreviewState::Failed);
        self.error.try_set(Some(fill(
            PREVIEW_FAILED,
            &[("name", &name), ("reason", reason)],
        )));
    }

    /// Sets the state of the preview in the bar. A failed preview stays failed until
    /// it is played again.
    pub fn set_preview_state(self, state: PreviewState) {
        self.preview.try_update(|p| {
            if let Some(p) = p.as_mut() {
                if p.state != PreviewState::Failed || state == PreviewState::Failed {
                    p.state = state;
                }
            }
        });
    }

    /// The audio element's `playing` and `waiting` events.
    pub fn on_audio_state(self, state: PreviewState) {
        let current = self
            .preview
            .try_with_untracked(|p| p.as_ref().map(|p| p.state))
            .flatten();
        // A `waiting` or `playing` event after Stop is from the stream it stopped.
        if matches!(current, Some(PreviewState::Loading | PreviewState::Playing)) {
            self.set_preview_state(state);
        }
    }

    /// The audio element's `ended` event: the playhead goes back to the start.
    pub fn on_audio_ended(self) {
        SESSION.with(|s| {
            let mut s = s.borrow_mut();
            s.playing = false;
            s.position = 0.0;
        });
        if let Some(el) = audio_el() {
            el.set_current_time(0.0);
        }
        self.set_preview_state(PreviewState::Stopped);
    }

    pub fn on_preview_error(self) {
        let code = audio_el().and_then(|el| {
            let err = js_sys::Reflect::get(&el, &"error".into()).ok()?;
            js_sys::Reflect::get(&err, &"code".into()).ok()?.as_f64()
        });
        let Some(code) = code else {
            return;
        };
        if let Some(reason) = media_error_reason(code as u16) {
            self.fail_preview(reason);
        }
    }

    /// Plays the preview in the bar from the playhead, or stops it while it loads or
    /// plays. The bar's Play button and Space.
    pub fn toggle_current(self) {
        let Some(p) = self.preview.get_untracked() else {
            return;
        };
        match p.state {
            PreviewState::Loading | PreviewState::Playing => self.stop_preview(),
            PreviewState::Stopped => self.resume_preview(),
            PreviewState::Failed => self.start_preview(&p.item, p.url.clone()),
        }
    }

    /// Plays the stopped preview from the playhead.
    fn resume_preview(self) {
        let Some(el) = audio_el() else {
            return;
        };
        let from = SESSION.with(|s| s.borrow().position);
        if (el.current_time() - from).abs() > 0.01 {
            el.set_current_time(from);
        }
        self.set_preview_state(PreviewState::Loading);
        self.play_element(el);
    }

    /// Moves the playhead to `secs`. A playing preview goes on playing from there.
    pub fn seek_preview(self, secs: f64) {
        SESSION.with(|s| s.borrow_mut().position = secs.max(0.0));
        if let Some(el) = audio_el() {
            el.set_current_time(secs.max(0.0));
        }
    }

    /// A row's button: plays its preview, or stops it while it loads or plays.
    fn toggle_row(self, item: &RecordingItem, url: String) {
        let current = self
            .preview
            .with_untracked(|p| p.as_ref().filter(|p| p.id == item.id).map(|p| p.state));
        match current {
            Some(PreviewState::Loading | PreviewState::Playing | PreviewState::Stopped) => {
                self.toggle_current()
            }
            _ => self.start_preview(item, url),
        }
    }

    /// Starts `item` in the player bar, from the beginning.
    fn start_preview(self, item: &RecordingItem, url: String) {
        let Some(el) = audio_el() else {
            return;
        };
        if self
            .preview
            .with_untracked(|p| p.as_ref().is_some_and(|p| p.state == PreviewState::Failed))
        {
            self.error.set(None);
        }
        // The main player and the preview share the speakers.
        if self.state.playback.is_playing().get_untracked() {
            crate::audio::playback::stop(&self.state);
        }
        silence_preview();
        SESSION.with(|s| s.borrow_mut().len_s = item.len_s.unwrap_or(0.0));
        self.preview.set(Some(Preview {
            id: item.id.clone(),
            name: row_name(item),
            state: PreviewState::Loading,
            item: item.clone(),
            url: url.clone(),
        }));
        el.set_src(&url);
        self.play_element(el);
    }

    fn play_element(self, el: web_sys::HtmlAudioElement) {
        let preview = self.preview;
        let id = preview
            .with_untracked(|p| p.as_ref().map(|p| p.id.clone()))
            .unwrap_or_default();
        SESSION.with(|s| s.borrow_mut().playing = true);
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

    /// A result row's preview button, or None for a row with no preview. It shows
    /// whether the row is the one in the player bar, and its state there.
    pub fn preview_button(self, item: &RecordingItem, grp: Option<&str>) -> Option<impl IntoView> {
        let preview = self.preview;
        has_preview(item, grp)
            .then(|| preview_url(item, &crate::xc_client::proxy_base()))
            .flatten()
            .map(|url| {
                let row_id = item.id.clone();
                let state = Memo::new(move |_| {
                    preview.with(|p| p.as_ref().filter(|p| p.id == row_id).map(|p| p.state))
                });
                let label = move || match state.get() {
                    Some(PreviewState::Loading | PreviewState::Playing) => PREVIEW_STOP,
                    Some(PreviewState::Failed) => PREVIEW_RETRY,
                    _ => PREVIEW_PLAY,
                };
                let tip = move || match state.get() {
                    Some(PreviewState::Loading) => PREVIEW_LOADING,
                    _ => label(),
                };
                let item = item.clone();
                view! {
                    <button
                        class="xc-btn xc-btn-small find-rec-preview"
                        class:loading=move || state.get() == Some(PreviewState::Loading)
                        class:playing=move || state.get() == Some(PreviewState::Playing)
                        class:failed=move || state.get() == Some(PreviewState::Failed)
                        aria-label=label
                        title=tip
                        aria-busy=move || (state.get() == Some(PreviewState::Loading)).then_some("true")
                        on:click=move |_| self.toggle_row(&item, url.clone())
                    >
                        // Loading: a turning ring round a small Stop square (style.css).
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
