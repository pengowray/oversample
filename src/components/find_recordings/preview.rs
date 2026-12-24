//! Preview: plays a result row's recording in the player bar at the bottom of the
//! dialog (`player.rs`). One preview at a time: starting a row's preview stops the
//! one before.
//!
//! Two ways to play ([`Engine`]):
//! - Recordings below [`ULTRASONIC_SMP`] stream through one `<audio>` element and start
//!   at once, at their own speed (1:1).
//! - Ultrasonic recordings are downloaded whole, decoded with the app's decoder and
//!   played through the main player's Web Audio engine in a [`PreviewMode`]: 1:1,
//!   pitch shift or time expansion ×8 (`preview_download.rs`).

use std::cell::RefCell;
use std::rc::Rc;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::icons::Icon;
use crate::search_client::RecordingItem;
use crate::state::store_fields::*;

use super::load::Failure;
use super::model::Find;
use super::preview_download;
use super::text::*;

/// Files at this sample rate or more are taken as ultrasonic recordings (bats, mostly).
/// The `<audio>` element plays a file at its own speed, where bat calls are out of
/// hearing, and browsers differ on which high-rate WAVs they decode, so these are
/// downloaded and played in a [`PreviewMode`] instead.
pub(super) const ULTRASONIC_SMP: u32 = 96_000;

/// How a preview is played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Engine {
    /// Streamed through the `<audio>` element at its own speed.
    Stream,
    /// Downloaded whole and played through Web Audio in a [`PreviewMode`].
    Download,
}

impl Engine {
    /// The `data-engine` of the player bar, for the e2e tests.
    pub fn key(self) -> &'static str {
        match self {
            Engine::Stream => "stream",
            Engine::Download => "download",
        }
    }
}

/// How a row's preview is played. Below [`ULTRASONIC_SMP`] the whole file is in the
/// audible range, including bats recorded through a heterodyne detector and
/// time-expanded files: it streams. At [`ULTRASONIC_SMP`] or more it is downloaded.
/// With no rate, bats are downloaded unless the file is time expanded, and other
/// groups stream; `grp` is the group of the listed species, or of the Group filter.
/// A synthesizer's sound has no address to stream from: it is made whole and then
/// played as a downloaded file is.
pub(super) fn preview_engine(item: &RecordingItem, grp: Option<&str>) -> Engine {
    if item.is_synth() {
        return Engine::Download;
    }
    let ultrasonic = match item.preview_smp() {
        Some(r) => r >= ULTRASONIC_SMP,
        None => grp == Some("bats") && !item.time_expansion.is_some_and(|te| te > 1.0),
    };
    if ultrasonic {
        Engine::Download
    } else {
        Engine::Stream
    }
}

/// Rows whose group is not known count as bats at this sample rate or more.
const BAT_SMP: u32 = 192_000;

/// Whether a row's downloaded preview starts in the mode kept for bats. `grp` is the
/// group of the listed species, or of the Group filter. With no group, a file at
/// [`BAT_SMP`] or more counts as bats.
pub(super) fn is_bat_row(item: &RecordingItem, grp: Option<&str>) -> bool {
    match grp.filter(|g| !g.is_empty()) {
        Some(g) => g == "bats",
        None => item.real_smp().is_some_and(|r| r >= BAT_SMP),
    }
}

/// How a downloaded preview plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PreviewMode {
    /// At the recording's own speed and pitch.
    Normal,
    /// Every frequency divided by the automatic factor, the length kept.
    PitchShift,
    /// [`TE_FACTOR`] times slower.
    TimeExpansion,
}

/// The time expansion factor of a preview.
pub(super) const TE_FACTOR: f64 = 8.0;

impl PreviewMode {
    pub const ALL: [PreviewMode; 3] = [
        PreviewMode::Normal,
        PreviewMode::PitchShift,
        PreviewMode::TimeExpansion,
    ];

    /// The `data-mode` of the player bar and the stored setting.
    pub fn key(self) -> &'static str {
        match self {
            PreviewMode::Normal => "normal",
            PreviewMode::PitchShift => "ps",
            PreviewMode::TimeExpansion => "te",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == key)
    }

    pub fn playback_mode(self) -> crate::state::PlaybackMode {
        match self {
            PreviewMode::Normal => crate::state::PlaybackMode::Normal,
            PreviewMode::PitchShift => crate::state::PlaybackMode::PitchShift,
            PreviewMode::TimeExpansion => crate::state::PlaybackMode::TimeExpansion,
        }
    }

    /// The mode a downloaded preview starts in. Bats start in `remembered`, the mode
    /// last chosen for a bat preview, else pitch shift. Other recordings start 1:1: a
    /// bird recorded at 96 kHz has little in the bat band, so pitch shift leaves it
    /// nearly silent.
    pub fn starting(bats: bool, remembered: Option<Self>) -> Self {
        if bats {
            remembered.unwrap_or(PreviewMode::PitchShift)
        } else {
            PreviewMode::Normal
        }
    }

    /// The mode last chosen for a bat preview.
    pub fn remembered() -> Option<Self> {
        crate::settings::get_raw(crate::settings::keys::FIND_PREVIEW_MODE)
            .and_then(|k| Self::from_key(&k))
    }

    /// Keeps `self` for the next bat preview.
    pub fn remember(self) {
        crate::settings::set_raw(crate::settings::keys::FIND_PREVIEW_MODE, self.key());
    }
}

/// `encodeURIComponent`, so the URL can be built and tested outside a browser.
pub(super) fn encode_component(s: &str) -> String {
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

/// Where the preview gets a recording from: the same places Load fetches it from.
/// Xeno-canto recordings come through the server's `/xc/audio`, which needs no key and
/// leaves the file in the server's cache for a Load that follows. (A downloaded
/// Xeno-canto preview goes through Load's own path instead: `preview_download.rs`.)
pub(super) fn preview_url(item: &RecordingItem, proxy_base: &str) -> Option<String> {
    match item.audio_via.as_str() {
        "xc" => item
            .xc_number()
            .map(|n| format!("{proxy_base}/xc/audio/{n}")),
        "proxy" => Some(relay_url(proxy_base, &item.id)),
        _ => Some(item.audio_url.clone()).filter(|u| !u.is_empty()),
    }
}

/// Whether a preview has somewhere to get the audio from.
fn has_source(item: &RecordingItem) -> bool {
    item.audio_via == "xc" && item.xc_number().is_some()
        || item.is_synth()
        || preview_url(item, "").is_some()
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
    /// Waiting for audio: the stream is buffering, or the file is downloading or
    /// being decoded.
    Loading,
    Playing,
    /// Stopped by the user or at the end; Play starts again from the playhead.
    Stopped,
    Failed,
    /// Too large to download for a preview; Load still opens it.
    TooLong,
}

impl PreviewState {
    /// The `data-state` of the player bar, for the e2e tests.
    pub fn key(self) -> &'static str {
        match self {
            PreviewState::Loading => "loading",
            PreviewState::Playing => "playing",
            PreviewState::Stopped => "stopped",
            PreviewState::Failed => "failed",
            PreviewState::TooLong => "too-long",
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
    /// Where a streamed preview comes from.
    pub url: String,
    pub engine: Engine,
    /// How a downloaded preview plays; [`PreviewMode::Normal`] for a stream.
    pub mode: PreviewMode,
    /// The pitch shift factor ("÷16"): from the sample rate, as the main player's
    /// automatic factor.
    pub ps_factor: f64,
    /// Whether the bar offers the modes: a downloaded preview of an ultrasonic file.
    /// A bat recording of unknown rate that turns out to be below
    /// [`ULTRASONIC_SMP`] plays 1:1 with no choice, as a streamed one does.
    pub modes: bool,
    /// Whether the row counts as bats ([`is_bat_row`]): only a bat preview's mode
    /// choice is kept.
    pub bats: bool,
}

/// A downloaded preview's Web Audio stream: where in the recording it started.
#[derive(Clone, Copy, Debug)]
pub(super) struct WebStream {
    /// The stream's generation (`streaming_playback::stream_generation`). A main
    /// player stream, or a stop, changes it.
    pub generation: u32,
    /// Seconds into the recording where the stream starts.
    pub offset: f64,
    /// Recording seconds per second of playback: 1, or 1/8 in time expansion.
    pub speed: f64,
}

/// What the player bar's animation frames and the dialog's closing need, outside the
/// reactive graph: the signals are gone by the time the dialog's cleanup runs.
#[derive(Default)]
pub(super) struct Session {
    /// The dialog's one audio element, shared by every streamed preview.
    pub audio: Option<web_sys::HtmlAudioElement>,
    pub engine: Option<Engine>,
    /// Where the playhead is (seconds into the recording) while the preview is not
    /// playing: where Play starts.
    pub position: f64,
    /// The recording's length in seconds: from the result row until the file's own
    /// length is known.
    pub len_s: f64,
    /// While the strip is dragged: the playhead position under the pointer.
    pub drag: Option<f64>,
    pub playing: bool,
    pub web: Option<WebStream>,
    /// Bumped by every new preview and by closing: a download or decode for an older
    /// one stops.
    pub gen: u64,
    /// Told when a downloaded preview stops by itself: at its end (true), or because
    /// the main player took the audio (false).
    pub on_stopped: Option<Rc<dyn Fn(bool)>>,
}

thread_local! {
    pub(super) static SESSION: RefCell<Session> = RefCell::new(Session::default());
}

fn audio_el() -> Option<web_sys::HtmlAudioElement> {
    SESSION.with(|s| s.borrow().audio.clone())
}

/// The preview's Web Audio stream, if it is still the one playing.
fn own_stream() -> Option<WebStream> {
    SESSION
        .with(|s| s.borrow().web)
        .filter(|w| w.generation == crate::audio::streaming_playback::stream_generation())
}

/// Stops the preview, ends its download or its synthesizer, and forgets the downloaded
/// file.
pub(super) fn silence_preview() {
    super::synth::stop_preview_render();
    if let Some(el) = audio_el() {
        let _ = el.pause();
        if el.has_attribute("src") {
            let _ = el.remove_attribute("src");
            el.load();
        }
    }
    if own_stream().is_some() {
        crate::audio::streaming_playback::stop_stream();
    }
    preview_download::forget();
    SESSION.with(|s| {
        let mut s = s.borrow_mut();
        s.gen += 1;
        s.playing = false;
        s.position = 0.0;
        s.drag = None;
        s.web = None;
        s.engine = None;
    });
}

/// Seconds into the recording the preview is playing now.
fn playing_position(s: &Session) -> f64 {
    match s.engine {
        Some(Engine::Stream) => s
            .audio
            .as_ref()
            .map(|e| e.current_time())
            .unwrap_or(s.position),
        Some(Engine::Download) => match (s.web, crate::audio::streaming_playback::stream_clock()) {
            (Some(w), Some(c)) if c.generation == w.generation => {
                w.offset + c.played_secs * w.speed
            }
            _ => s.position,
        },
        None => s.position,
    }
}

/// Where the playhead is, in seconds, and the recording's length (0 when unknown).
pub(super) fn position_and_length() -> (f64, f64) {
    SESSION.with(|s| {
        let s = s.borrow();
        let duration = match (s.engine, s.audio.as_ref()) {
            (Some(Engine::Stream), Some(e)) if e.duration().is_finite() && e.duration() > 0.0 => {
                e.duration()
            }
            _ => s.len_s,
        };
        let pos = match s.drag {
            Some(d) => d,
            None if s.playing => playing_position(&s),
            None => s.position,
        };
        (
            pos.min(if duration > 0.0 { duration } else { f64::MAX }),
            duration,
        )
    })
}

/// Called every animation frame: notices a downloaded preview that has played to its
/// end, or whose audio the main player took.
pub(super) fn tick() {
    let ended = SESSION.with(|s| {
        let mut s = s.borrow_mut();
        if !s.playing || s.engine != Some(Engine::Download) {
            return None;
        }
        let w = s.web?;
        let clock = crate::audio::streaming_playback::stream_clock();
        match clock {
            Some(c) if c.generation == w.generation && !c.drained => None,
            Some(c) if c.generation == w.generation => {
                s.playing = false;
                s.position = 0.0;
                Some(true)
            }
            _ => {
                s.playing = false;
                Some(false)
            }
        }
    });
    if let Some(at_end) = ended {
        if let Some(cb) = SESSION.with(|s| s.borrow().on_stopped.clone()) {
            cb(at_end);
        }
    }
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
    /// Stops the main player: a preview and a synthesizer's page share its speakers.
    pub fn stop_main_player(self) {
        if self.state.playback.is_playing().get_untracked() {
            crate::audio::playback::stop(&self.state);
        }
    }

    /// Stops the preview and takes the recording out of the player bar.
    pub fn close_preview(self) {
        silence_preview();
        self.preview.try_set(None);
        self.preview_stage.try_set(None);
        self.preview_image.try_set(None);
    }

    /// Stops the preview and keeps it in the player bar, with the playhead where it
    /// stopped. A download in progress is ended and the recording leaves the bar.
    pub fn stop_preview(self) {
        let Some((state, engine)) = self
            .preview
            .try_with_untracked(|p| p.as_ref().map(|p| (p.state, p.engine)))
            .flatten()
        else {
            return;
        };
        if engine == Engine::Download && state == PreviewState::Loading {
            self.close_preview();
            return;
        }
        let at = position_and_length().0;
        match engine {
            Engine::Stream => {
                if let Some(el) = audio_el() {
                    let _ = el.pause();
                }
            }
            Engine::Download => {
                if own_stream().is_some() {
                    crate::audio::streaming_playback::stop_stream();
                }
            }
        }
        SESSION.with(|s| {
            let mut s = s.borrow_mut();
            if s.playing {
                s.position = at;
            }
            s.playing = false;
        });
        if matches!(state, PreviewState::Loading | PreviewState::Playing) {
            self.set_preview_state(PreviewState::Stopped);
        }
    }

    /// Marks the current row as failed and says why in the error bar.
    pub(super) fn fail_preview(self, reason: &str) {
        self.fail_preview_with(Failure::Other(reason.to_string()));
    }

    /// [`Find::fail_preview`], with a refusal for now (HTTP 429) worded as Load words it.
    pub(super) fn fail_preview_with(self, failure: Failure) {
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
        self.preview_stage.try_set(None);
        self.set_preview_state(PreviewState::Failed);
        self.error.try_set(Some(match failure {
            Failure::TooMany(secs) => fill(PREVIEW_TOO_MANY, &[("retry", &retry_text(secs))]),
            Failure::DownloadLimit {
                source,
                retry_after,
            } => fill(
                PREVIEW_DOWNLOAD_LIMIT,
                &[("source", &source), ("retry", &retry_text(retry_after))],
            ),
            Failure::Synth(reason) => fill(SYNTH_FAILED, &[("name", &name), ("reason", &reason)]),
            Failure::SynthOpen(reason) => {
                fill(SYNTH_OPEN_FAILED, &[("name", &name), ("reason", &reason)])
            }
            Failure::Other(reason) => fill(PREVIEW_FAILED, &[("name", &name), ("reason", &reason)]),
        }));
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
            .try_with_untracked(|p| {
                p.as_ref()
                    .filter(|p| p.engine == Engine::Stream)
                    .map(|p| p.state)
            })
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
        let Some(reason) = media_error_reason(code as u16) else {
            return;
        };
        // The element does not say why. A file from the search server may have been
        // refused for now (HTTP 429): ask the server once for its first byte.
        let from_server = self
            .preview
            .try_with_untracked(|p| {
                p.as_ref()
                    .filter(|p| p.engine == Engine::Stream && p.state != PreviewState::Failed)
                    .filter(|p| p.url.starts_with(&crate::xc_client::proxy_base()))
                    .map(|p| (p.id.clone(), p.url.clone(), p.item.source.clone()))
            })
            .flatten();
        let Some((id, url, source)) = from_server else {
            self.fail_preview(reason);
            return;
        };
        spawn_local(async move {
            let refused = crate::fetch_progress::refused_for_now(&url).await;
            let same = self
                .preview
                .try_with_untracked(|p| p.as_ref().is_some_and(|p| p.id == id))
                .unwrap_or(false);
            if !same {
                return;
            }
            match refused {
                Some(r) => self.fail_preview_with(Failure::refused(
                    r,
                    crate::search_client::source_label(&source),
                )),
                None => self.fail_preview(reason),
            }
        });
    }

    /// Plays the preview in the bar from the playhead, or stops it while it loads or
    /// plays. The bar's Play button and Space.
    pub fn toggle_current(self) {
        let Some(p) = self.preview.get_untracked() else {
            return;
        };
        match p.state {
            PreviewState::Loading | PreviewState::Playing => self.stop_preview(),
            PreviewState::Stopped => self.resume_preview(p.engine),
            PreviewState::Failed => self.start_preview(&p.item, p.url.clone(), p.engine, p.bats),
            PreviewState::TooLong => {}
        }
    }

    /// Plays the stopped preview from the playhead.
    fn resume_preview(self, engine: Engine) {
        let from = SESSION.with(|s| s.borrow().position);
        match engine {
            Engine::Stream => {
                let Some(el) = audio_el() else {
                    return;
                };
                if (el.current_time() - from).abs() > 0.01 {
                    el.set_current_time(from);
                }
                self.set_preview_state(PreviewState::Loading);
                self.play_element(el);
            }
            Engine::Download => self.play_downloaded(from),
        }
    }

    /// Moves the playhead to `secs`. A playing preview goes on playing from there.
    pub fn seek_preview(self, secs: f64) {
        let secs = secs.max(0.0);
        let (engine, playing) = SESSION.with(|s| {
            let mut s = s.borrow_mut();
            s.position = secs;
            (s.engine, s.playing)
        });
        match engine {
            Some(Engine::Stream) => {
                if let Some(el) = audio_el() {
                    el.set_current_time(secs);
                }
            }
            Some(Engine::Download) if playing => self.play_downloaded(secs),
            _ => {}
        }
    }

    /// A mode button of a downloaded preview: a playing preview goes on in `mode` from
    /// the playhead. On a bat preview the choice is kept for the next bat preview.
    pub fn set_preview_mode(self, mode: PreviewMode) {
        let Some((old, state, smp, bats)) = self.preview.with_untracked(|p| {
            p.as_ref()
                .map(|p| (p.mode, p.state, p.item.preview_smp(), p.bats))
        }) else {
            return;
        };
        if old == mode {
            return;
        }
        if bats {
            mode.remember();
        }
        self.preview.update(|p| {
            if let Some(p) = p {
                p.mode = mode;
            }
        });
        match state {
            PreviewState::Playing => self.play_downloaded(position_and_length().0),
            // In the click, so the browser lets the audio start after the download.
            PreviewState::Loading => preview_download::prepare_audio(mode, smp),
            _ => {}
        }
    }

    /// Plays a downloaded preview from `secs` in its mode.
    pub(super) fn play_downloaded(self, secs: f64) {
        let Some(mode) = self.preview.with_untracked(|p| p.as_ref().map(|p| p.mode)) else {
            return;
        };
        // From a click or a key, so the browser lets the audio start.
        self.stop_main_player();
        match preview_download::play(mode, secs) {
            Ok(()) => self.set_preview_state(PreviewState::Playing),
            Err(reason) => self.fail_preview(&reason),
        }
    }

    /// A row's button: plays its preview, or stops it while it loads or plays.
    fn toggle_row(self, item: &RecordingItem, url: String, engine: Engine, bats: bool) {
        let current = self
            .preview
            .with_untracked(|p| p.as_ref().filter(|p| p.id == item.id).map(|p| p.state));
        match current {
            Some(
                PreviewState::Loading
                | PreviewState::Playing
                | PreviewState::Stopped
                | PreviewState::TooLong,
            ) => self.toggle_current(),
            _ => self.start_preview(item, url, engine, bats),
        }
    }

    /// Starts `item` in the player bar, from the beginning.
    fn start_preview(self, item: &RecordingItem, url: String, engine: Engine, bats: bool) {
        if self
            .preview
            .with_untracked(|p| p.as_ref().is_some_and(|p| p.state == PreviewState::Failed))
        {
            self.error.set(None);
        }
        self.stop_main_player();
        silence_preview();
        self.preview_stage.set(None);
        self.preview_image.set(None);
        let mode = match engine {
            Engine::Stream => PreviewMode::Normal,
            Engine::Download => PreviewMode::starting(bats, PreviewMode::remembered()),
        };
        let gen = SESSION.with(|s| {
            let mut s = s.borrow_mut();
            s.len_s = item.len_s.unwrap_or(0.0);
            s.engine = Some(engine);
            s.gen
        });
        self.preview.set(Some(Preview {
            id: item.id.clone(),
            name: row_name(item),
            state: PreviewState::Loading,
            item: item.clone(),
            url: url.clone(),
            engine,
            mode,
            ps_factor: preview_download::ps_factor_for(
                item.preview_smp()
                    .unwrap_or(preview_download::ASSUMED_BAT_SMP),
            ),
            // A synthesizer's sound can be below the ultrasonic rates.
            modes: engine == Engine::Download
                && item.preview_smp().is_none_or(|r| r >= ULTRASONIC_SMP),
            bats,
        }));
        match engine {
            Engine::Stream => {
                if let Some(el) = audio_el() {
                    el.set_src(&url);
                    self.play_element(el);
                }
            }
            Engine::Download => self.download_preview(item.clone(), mode, gen),
        }
    }

    /// For a press that starts a preview once the server has said of which recording
    /// (Random recording): stops the present one and the main player, and readies both ways of playing in the
    /// press, so that the browser lets the audio start later. Returns what
    /// [`Self::start_prepared`] takes.
    pub fn prepare_preview(self, grp: Option<&str>) -> u64 {
        // Before `prepare_audio`, which can close the audio context that it plays through.
        self.stop_main_player();
        // Stopped, it stays in the player bar until the new one takes its place.
        self.stop_preview();
        // Safari lets an element play later when it was loaded in a press.
        if let Some(el) = audio_el().filter(|el| !el.has_attribute("src")) {
            el.load();
        }
        let mode = PreviewMode::starting(grp == Some("bats"), PreviewMode::remembered());
        preview_download::prepare_audio(mode, None);
        SESSION.with(|s| s.borrow().gen)
    }

    /// Starts the preview of `item`, unless another one was started or stopped since
    /// [`Self::prepare_preview`], or a synthesizer's Options are open: they cover the
    /// player bar, so the preview could not be stopped.
    pub fn start_prepared(self, prepared: u64, item: &RecordingItem, grp: Option<&str>) {
        if SESSION.with(|s| s.borrow().gen) != prepared
            || !has_source(item)
            || self.synth_options.with_untracked(Option::is_some)
        {
            return;
        }
        let url = preview_url(item, &crate::xc_client::proxy_base()).unwrap_or_default();
        self.start_preview(item, url, preview_engine(item, grp), is_bat_row(item, grp));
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

    /// A result row's preview button, or None for a row with nowhere to get the audio
    /// from. It shows whether the row is the one in the player bar, and its state
    /// there. A synthesizer's row has the words "Play synth" in place of the Play sign,
    /// so that nobody takes its sound for a recording.
    pub fn preview_button(self, item: &RecordingItem, grp: Option<&str>) -> Option<impl IntoView> {
        let preview = self.preview;
        let engine = preview_engine(item, grp);
        let bats = is_bat_row(item, grp);
        let synth = item.is_synth();
        has_source(item).then(|| {
            let url = preview_url(item, &crate::xc_client::proxy_base()).unwrap_or_default();
            let row_id = item.id.clone();
            let state = Memo::new(move |_| {
                preview.with(|p| p.as_ref().filter(|p| p.id == row_id).map(|p| p.state))
            });
            let label = move || match state.get() {
                Some(PreviewState::Loading | PreviewState::Playing) => PREVIEW_STOP,
                Some(PreviewState::Failed) => PREVIEW_RETRY,
                _ if synth => SYNTH_PLAY,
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
                    class:synth=synth
                    class:loading=move || state.get() == Some(PreviewState::Loading)
                    class:playing=move || state.get() == Some(PreviewState::Playing)
                    class:failed=move || state.get() == Some(PreviewState::Failed)
                    aria-label=label
                    title=tip
                    aria-busy=move || (state.get() == Some(PreviewState::Loading)).then_some("true")
                    on:click=move |_| self.toggle_row(&item, url.clone(), engine, bats)
                >
                    // Loading: a turning ring round a small Stop square (style.css).
                    {move || match state.get() {
                        Some(PreviewState::Loading | PreviewState::Playing) if synth => {
                            SYNTH_STOP.into_any()
                        }
                        Some(PreviewState::Failed) if synth => SYNTH_RETRY.into_any(),
                        _ if synth => SYNTH_PLAY.into_any(),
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
    fn ultrasonic_recordings_are_downloaded() {
        let at = |smp: u32| rec(serde_json::json!({ "smp": smp }));
        // Known rate: below 96 kHz streams, whatever the group.
        assert_eq!(preview_engine(&at(44_100), Some("bats")), Engine::Stream);
        assert_eq!(preview_engine(&at(48_000), None), Engine::Stream);
        assert_eq!(preview_engine(&at(96_000), Some("birds")), Engine::Download);
        assert_eq!(preview_engine(&at(384_000), None), Engine::Download);
        // Unknown rate: bats are downloaded unless time expanded; others stream.
        let unknown = rec(serde_json::json!({}));
        assert_eq!(preview_engine(&unknown, None), Engine::Stream);
        assert_eq!(preview_engine(&unknown, Some("birds")), Engine::Stream);
        assert_eq!(preview_engine(&unknown, Some("bats")), Engine::Download);
        let te = rec(serde_json::json!({ "time_expansion": 10.0 }));
        assert_eq!(preview_engine(&te, Some("bats")), Engine::Stream);
        // A synthesizer's sound has nothing to stream, at any rate.
        let synth = rec(serde_json::json!({ "smp": 32_000, "audio_via": "synth" }));
        assert_eq!(preview_engine(&synth, None), Engine::Download);
        assert!(!is_bat_row(&synth, None));
    }

    #[test]
    fn bat_rows_by_group_then_rate() {
        let at = |smp: Option<u32>| rec(serde_json::json!({ "smp": smp }));
        // A known group decides, whatever the rate.
        assert!(is_bat_row(&at(Some(96_000)), Some("bats")));
        assert!(is_bat_row(&at(None), Some("bats")));
        assert!(!is_bat_row(&at(Some(96_000)), Some("birds")));
        assert!(!is_bat_row(&at(Some(384_000)), Some("birds")));
        // No group, or an empty one: bats at 192 kHz or more.
        assert!(!is_bat_row(&at(Some(96_000)), None));
        assert!(!is_bat_row(&at(Some(191_999)), None));
        assert!(is_bat_row(&at(Some(192_000)), None));
        assert!(is_bat_row(&at(Some(384_000)), Some("")));
        assert!(!is_bat_row(&at(Some(96_000)), Some("")));
        assert!(!is_bat_row(&at(None), None));
    }

    #[test]
    fn only_bats_start_in_the_kept_mode() {
        use PreviewMode::*;
        assert_eq!(PreviewMode::starting(true, None), PitchShift);
        assert_eq!(
            PreviewMode::starting(true, Some(TimeExpansion)),
            TimeExpansion
        );
        assert_eq!(PreviewMode::starting(true, Some(Normal)), Normal);
        assert_eq!(PreviewMode::starting(false, None), Normal);
        assert_eq!(PreviewMode::starting(false, Some(PitchShift)), Normal);
        assert_eq!(PreviewMode::starting(false, Some(TimeExpansion)), Normal);
    }

    #[test]
    fn preview_modes_are_stored_by_key() {
        for m in PreviewMode::ALL {
            assert_eq!(PreviewMode::from_key(m.key()), Some(m));
        }
        assert_eq!(PreviewMode::from_key("het"), None);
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
