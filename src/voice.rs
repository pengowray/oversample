//! The Voice tab's measurement: pitch, formants and the other measures of
//! `dsp::voice` for the part of the recording chosen in the bar at the top of
//! the sidebar (`crate::region`), and the pitch line and formant dots of what
//! is in view.
//!
//! Both come from the same pieces of [`VoiceOfPart`] (`crate::measure`), and
//! a moment has the same pitch in every part it is in, so the line and the
//! table always agree. The pieces in view, and those after them, are measured
//! while "Pitch and formants" is on, also while another tab is shown and
//! while the recording plays: see [`VoiceStrip`].

use crate::audio::source::ChannelView;
use crate::canvas::xform_picture::PictureXform;
use crate::dsp::formant_follow::{FormantPath, FRAMES_BEFORE_S};
use crate::dsp::speech_sounds::Timed;
use crate::dsp::voice::{
    summarize_voice, voice_rhythm, Speech, SpeechModel, SpeechNet, SpeechOfPart, VoiceCycles,
    VoiceOfPart, VoicePiece, VoiceRhythm, VoiceSummary, VoiceTrack,
};
use crate::live_sounds::{self, Heard};
use crate::measure::{ahead, Shown, StripWanted};
use crate::region::{tabs, Part, Sound};
use crate::settings::{get_raw, keys, set_raw};
use crate::sound_models::{speech_strip, while_live};
use crate::state::store_fields::*;
use crate::state::{AppState, RightSidebarTab};
use leptos::prelude::*;
use oversample_core::measure::Span;
use std::cell::RefCell;
use std::sync::Arc;
use wasm_bindgen_futures::spawn_local;

pub mod fit;
mod keep;
mod settings;
pub mod text;
pub use settings::{VoiceGroup, VoicePreset, VoiceSettings, FORMANTS_HZ, PAUSE_S};

/// Seconds with enough decimals for the length, as the Stereo image tab
/// writes them.
pub fn secs_text(secs: f64) -> String {
    if secs < 0.1 {
        format!("{:.0}\u{a0}ms", secs * 1000.0)
    } else if secs < 10.0 {
        format!("{secs:.2}\u{a0}s")
    } else {
        format!("{secs:.1}\u{a0}s")
    }
}

/// The measurement the Voice tab shows.
#[derive(Clone, Debug)]
pub struct VoiceResult {
    pub part: Part,
    pub settings: VoiceSettings,
    /// Frame times are seconds from the part's start.
    pub track: VoiceTrack,
    pub summary: VoiceSummary,
    /// When each syllable and pause is, from the part's start.
    pub rhythm: VoiceRhythm,
    /// Jitter and shimmer.
    pub cycles: VoiceCycles,
    /// The speech network's file couldn't be loaded, so the pauses in
    /// `rhythm` are from the loudness also when the sound is speech.
    pub no_speech_model: bool,
}

impl VoiceResult {
    /// The result for as much of the part as both measures have. `None`
    /// before there is any. `speech` is `None` without the network.
    pub fn of(
        voice: &Shown<VoiceOfPart>,
        settings: VoiceSettings,
        speech: Option<&Shown<SpeechOfPart>>,
    ) -> Option<Self> {
        let mut track = voice.out.track.clone();
        let heard: Option<&Speech> = match speech {
            Some(s) if s.part != voice.part => return None,
            Some(s) => {
                if !s.complete {
                    let end = s.out.measured_s();
                    let n = track.frames.partition_point(|f| f.time_s < end);
                    if n == 0 {
                        return None;
                    }
                    track.frames.truncate(n);
                }
                Some(&s.out)
            }
            None => None,
        };
        let rhythm = voice_rhythm(&track, heard);
        Some(Self {
            part: voice.part.clone(),
            settings,
            summary: summarize_voice(&track, &rhythm),
            track,
            rhythm,
            cycles: voice.out.cycles,
            no_speech_model: speech.is_none(),
        })
    }
}

/// The user's choice from an earlier visit, or Adult speech.
pub fn saved_settings() -> VoiceSettings {
    get_raw(keys::VOICE_SETTINGS)
        .and_then(|text| VoiceSettings::from_stored(&text))
        .unwrap_or_default()
}

pub(crate) fn save_settings(settings: VoiceSettings) {
    set_raw(keys::VOICE_SETTINGS, &settings.to_stored());
}

/// Uses and stores the user's choice. The same settings again start no new
/// measurement.
pub fn choose_settings(state: AppState, settings: VoiceSettings) {
    if settings != state.voice.settings().get_untracked() {
        state.voice.settings().set(settings);
        save_settings(settings);
    }
}

/// [`open_recording`] with the channels the Voice tab measures.
pub fn open_sound(state: AppState) -> Option<Sound> {
    open_recording(state, tabs::needs(state, RightSidebarTab::Voice)?.view(state))
}

/// There is sound to measure: a recording, or what the microphone gives. Tracked.
pub fn has_sound(state: AppState) -> bool {
    state.live_view_shown_tracked() || open_sound(state).is_some()
}

/// The open recording with the channels `view`. Tracked. `None` for a
/// timeline, live input, and a recording that is still being made or saved.
pub fn open_recording(state: AppState, view: ChannelView) -> Option<Sound> {
    if state.timeline.active().get().is_some() || crate::off::sound_is_partial(state) {
        return None;
    }
    let live = state.library.current_index().get().is_none_or(|i| {
        state
            .library
            .files()
            .with(|files| files.get(i).is_none_or(|f| f.status.is_mic_only()))
    });
    (!live).then(|| Sound::open(state, view))?
}

/// The longest view whose pitch is measured. A minute of a 256 kHz recording
/// of a bat takes 12 s.
pub const LONGEST_VIEW_S: f64 = 300.0;
/// Sound after the view that is measured too: as long as the view, and at
/// least this. It is measured last, and on a slow device it lasts for some
/// time of playback.
pub const AHEAD_S: f64 = 30.0;

pub type VoicePieces = Vec<(Span, Arc<VoicePiece>)>;

/// What the pitch strip and the formant dots show. In the context of the
/// main view.
#[derive(Clone, Copy)]
pub struct VoiceStrip {
    /// The pieces in view that there are, in time order. Of live sound, up to about
    /// a third of a second behind the newest.
    pub pieces: Signal<VoicePieces, LocalStorage>,
    /// Pieces in view are still missing.
    pub measuring: Signal<bool>,
    /// The kinds of speech sound, where there is speech.
    pub sounds: Memo<Vec<Timed>>,
    pub shows: Memo<StripShows>,
    /// The bands of PASS, while it follows formants and the dots are shown.
    pub followed: Memo<Option<Arc<FormantPath>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripShows {
    /// The strip takes no space.
    Nothing,
    /// The view is longer than [`LONGEST_VIEW_S`].
    TooLong,
    /// XForm is on, so the picture is of changed sound, and pitch is measured
    /// on the recording.
    OtherSound,
    Pitch,
}

/// The times in view, in seconds. Tracked.
pub fn view_secs(state: AppState) -> Option<(f64, f64)> {
    state.view.scroll_offset().track();
    state.view.zoom_level().track();
    state.viewmode.spectrogram_canvas_width().track();
    crate::pip::focus::visible_range(state)
}

/// Starts measuring what is in view. Call once, in the component that has the
/// main view.
pub fn install(state: AppState) {
    let sound = Memo::new(move |_| open_sound(state));

    // Another sound has no result yet, and the marks of one are never drawn
    // over another.
    Effect::new(move |before: Option<Option<Sound>>| {
        let now = sound.get();
        if before.is_some_and(|b| b != now) {
            state.voice.result().set(None);
        }
        now
    });

    let live = Memo::new(move |_| state.live_view_shown_tracked());
    let shows = Memo::new(move |_| {
        let any = live.get() || sound.with(Option::is_some);
        if !state.voice.show_on_spectrogram().get() || !any {
            return StripShows::Nothing;
        }
        if PictureXform::of_tiles(state).on {
            return StripShows::OtherSound;
        }
        match view_secs(state) {
            Some((from, to)) if to - from <= LONGEST_VIEW_S => StripShows::Pitch,
            _ => StripShows::TooLong,
        }
    });
    let measured = ahead::<VoiceOfPart>(state, move || {
        if shows.get() != StripShows::Pitch {
            return None;
        }
        let sound = sound.get()?;
        let settings = state.voice.settings().get().of_pieces();
        let (from, to) = view_secs(state)?;
        let view = (sound.sample(from), sound.sample(to));
        let ahead = sound.sample((to - from).max(AHEAD_S));
        // A band can come from a formant before the view.
        let before = match crate::formant_pass::following(state) {
            true => sound.sample(FRAMES_BEFORE_S),
            false => 0,
        };
        Some(StripWanted {
            sound,
            settings,
            view,
            before,
            ahead,
        })
    });
    let pitch_shown = move || shows.get() == StripShows::Pitch;
    let sounds = speech_strip(
        state,
        move || pitch_shown().then(|| sound.get())?,
        pitch_shown,
    );
    let live = while_live(state, Heard::Pitch, pitch_shown);
    let pieces = Signal::derive_local(move || {
        if live.get() {
            state.sound_models.heard_live().track();
            return live_sounds::voice(state);
        }
        let mut pieces = measured.pieces.get();
        if let Some(key) = sound
            .with(|s| s.as_ref().map(|s| s.key))
            .filter(|_| pitch_shown())
        {
            let spans: Vec<Span> = pieces.iter().map(|(span, _)| *span).collect();
            live_sounds::fill_voice(key, spans.into_iter(), &mut pieces);
        }
        pieces
    });
    let followed = Memo::new(move |_| {
        if !pitch_shown() || live.get() || !crate::formant_pass::following(state) {
            return None;
        }
        let settings = state.voice.settings().get().of_pieces();
        let pass = state.filter.formants().get();
        let path = pieces.with(|p| crate::formant_pass::path_of(pass, &settings, p));
        Some(Arc::new(path))
    });
    provide_context(VoiceStrip {
        pieces,
        measuring: measured.measuring.into(),
        sounds,
        shows,
        followed,
    });
}

/// The Voice tab was opened. The first time in a session, this turns on
/// "Pitch and formants". Not while a scene is open: the switch is one of the
/// scene's settings.
pub fn tab_opened(state: AppState) {
    let in_scene = state.scenes.open().with_untracked(Option::is_some);
    if !in_scene && !state.voice.used().get_untracked() {
        state.voice.used().set(true);
        state.voice.show_on_spectrogram().set(true);
    }
}

/// The speech network's weights, a file of the app (0.5 MB, see
/// `research/silero-vad/export.py`), fetched at the first measurement.
const SPEECH_MODEL_ASSET: &str = "silero-vad-6.3-16k.bin";
/// The first result waits for the weights until this long after the fetch
/// began, in ms. After that the pauses are taken from the loudness, until the
/// weights arrive.
const SPEECH_MODEL_WAIT_MS: i32 = 10_000;
/// After a failed fetch, in ms, no other one is started for this long.
const SPEECH_MODEL_RETRY_MS: f64 = 30_000.0;
/// A fetch that has not ended after this long, in ms, is taken for lost, and
/// the next measurement starts another one.
const SPEECH_MODEL_LOST_MS: f64 = 60_000.0;

/// Whether the speech network can be used.
#[derive(Clone, Debug, Default)]
pub enum SpeechFile {
    #[default]
    NotLoaded,
    /// It may still come in time for the first result.
    Expected,
    /// It takes long, or could not be loaded.
    Missing,
    Loaded(SpeechNet),
}

thread_local! {
    /// When the last fetch began and, once it failed, when it did
    /// (`Date.now()`).
    static FETCH: RefCell<Option<(f64, Option<f64>)>> = const { RefCell::new(None) };
}

/// The speech network once its weights are there. `None` when they can't be
/// loaded, or take too long.
pub async fn speech_net(state: AppState) -> Option<SpeechNet> {
    load_speech_file(state);
    loop {
        match state.voice.speech_file().try_get_untracked()? {
            SpeechFile::Loaded(net) => return Some(net),
            SpeechFile::Expected => crate::web_util::sleep_ms(50).await,
            SpeechFile::NotLoaded | SpeechFile::Missing => return None,
        }
    }
}

/// The same for something that the user asked for while `alive`: fetches the
/// weights again also right after a failure, and waits for a fetch that takes
/// long.
pub async fn speech_net_asked(state: AppState, alive: &dyn Fn() -> bool) -> Option<SpeechNet> {
    FETCH.with_borrow_mut(|f| {
        f.take_if(|(_, failed)| failed.is_some());
    });
    load_speech_file(state);
    let began = js_sys::Date::now();
    loop {
        if let SpeechFile::Loaded(net) = state.voice.speech_file().try_get_untracked()? {
            return Some(net);
        }
        let on_its_way = FETCH.with_borrow(|f| matches!(f, Some((_, None))));
        if !on_its_way || !alive() || js_sys::Date::now() - began > SPEECH_MODEL_LOST_MS {
            return None;
        }
        crate::web_util::sleep_ms(50).await;
    }
}

/// Fetch the network's weights, unless they are there or on their way, or
/// the last fetch failed a short time ago. Not tracked.
pub fn load_speech_file(state: AppState) {
    if matches!(
        state.voice.speech_file().get_untracked(),
        SpeechFile::Loaded(_)
    ) {
        return;
    }
    let now = js_sys::Date::now();
    let wait = FETCH.with_borrow(|f| match f {
        Some((_, Some(failed))) => now - failed < SPEECH_MODEL_RETRY_MS,
        Some((began, None)) => now - began < SPEECH_MODEL_LOST_MS,
        None => false,
    });
    if wait {
        return;
    }
    FETCH.set(Some((now, None)));
    if matches!(
        state.voice.speech_file().get_untracked(),
        SpeechFile::NotLoaded
    ) {
        state.voice.speech_file().set(SpeechFile::Expected);
    }
    let still_waiting = move || {
        state
            .voice
            .speech_file()
            .try_with_untracked(|f| matches!(f, SpeechFile::Expected))
            == Some(true)
    };
    spawn_local(async move {
        crate::web_util::sleep_ms(SPEECH_MODEL_WAIT_MS).await;
        if still_waiting() {
            state.voice.speech_file().set(SpeechFile::Missing);
        }
    });
    spawn_local(async move {
        let bytes = crate::components::file_sidebar::fetch_bytes(SPEECH_MODEL_ASSET).await;
        let model = bytes.and_then(|b| {
            SpeechModel::from_bytes(&b).ok_or_else(|| format!("{} bytes, not the model", b.len()))
        });
        match model {
            Ok(model) => {
                let net = SpeechNet(Arc::new(model));
                let _ = state.voice.speech_file().try_set(SpeechFile::Loaded(net));
            }
            Err(e) => {
                state.log_debug("warn", format!("Voice: {SPEECH_MODEL_ASSET}: {e}"));
                // A later fetch may have taken over from this one.
                FETCH.with_borrow_mut(|f| {
                    if let Some((began, failed)) = f {
                        if *began == now {
                            *failed = Some(js_sys::Date::now());
                        }
                    }
                });
                if still_waiting() {
                    state.voice.speech_file().set(SpeechFile::Missing);
                }
            }
        }
    });
}
