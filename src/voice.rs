//! The Voice tab's measurement: pitch, formants and the other measures of
//! `dsp::voice` for the selection, or for the part of the file in view when
//! there is no selection.
//!
//! [`install`] runs the measurement from an app-level Effect, so the marks
//! over the spectrogram (`canvas::voice_marks`) stay up to date while another
//! tab is shown. It measures only while the Voice tab is shown, or after the
//! tab has been shown once this session while "Show on spectrogram" is on.
//!
//! The stretch is read once, then measured in pieces of [`PIECE_FRAMES`]
//! frames with a yield to the browser between pieces, so the page keeps
//! responding and a newer request can stop an older one between pieces.

use crate::audio::source::ChannelView;
use crate::audio::streaming_source::read_views_ready;
use crate::dsp::voice::{
    analyze_voice_range, summarize_voice, voice_frame_count, voice_reference_level_range,
    voice_rhythm, CycleMeter, SpeechMeter, SpeechModel, VoiceCycles, VoiceParams, VoiceRhythm,
    VoiceSummary, VoiceTrack, LEVEL_FLOOR_DB, VITERBI_BLOCK,
};
use crate::state::store_fields::*;
use crate::state::{AppState, RightSidebarTab};
use leptos::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen_futures::spawn_local;

/// The "Formants up to" choices. Each is the default settings for adult
/// speech ([`VoiceParams::default`], ceiling 5500 Hz) scaled by
/// [`VoiceCeiling::factor`]. A vocal tract's formants scale as 1 / its
/// length, and 5500 Hz suits a tract of about 17 cm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VoiceCeiling {
    Hz2750,
    Hz5000,
    #[default]
    Hz5500,
    Hz8000,
    Hz11000,
    Hz22000,
}

impl VoiceCeiling {
    /// Menu order.
    pub const ALL: [Self; 6] = [
        Self::Hz2750,
        Self::Hz5000,
        Self::Hz5500,
        Self::Hz8000,
        Self::Hz11000,
        Self::Hz22000,
    ];

    pub fn ceiling_hz(self) -> f32 {
        match self {
            Self::Hz2750 => 2750.0,
            Self::Hz5000 => 5000.0,
            Self::Hz5500 => 5500.0,
            Self::Hz8000 => 8000.0,
            Self::Hz11000 => 11_000.0,
            Self::Hz22000 => 22_000.0,
        }
    }

    /// The factor [`VoiceParams::scaled`] is given.
    pub fn factor(self) -> f32 {
        self.ceiling_hz() / VoiceParams::default().formant_ceiling_hz
    }

    pub fn params(self) -> VoiceParams {
        VoiceParams::default().scaled(self.factor())
    }

    /// The option's text: the ceiling and the voice or vocal tract length it
    /// suits.
    pub fn label(self) -> &'static str {
        match self {
            Self::Hz2750 => "2.75\u{a0}kHz (vocal tract about 35\u{a0}cm)",
            Self::Hz5000 => "5\u{a0}kHz (deep adult voice)",
            Self::Hz5500 => "5.5\u{a0}kHz (adult speech)",
            Self::Hz8000 => "8\u{a0}kHz (child, about 12\u{a0}cm)",
            Self::Hz11000 => "11\u{a0}kHz (about 9\u{a0}cm)",
            Self::Hz22000 => "22\u{a0}kHz (about 4\u{a0}cm)",
        }
    }

    /// The `<option>` value.
    pub fn key(self) -> &'static str {
        match self {
            Self::Hz2750 => "2750",
            Self::Hz5000 => "5000",
            Self::Hz5500 => "5500",
            Self::Hz8000 => "8000",
            Self::Hz11000 => "11000",
            Self::Hz22000 => "22000",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }
}

/// What part of the file was measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StretchKind {
    Selection,
    InView,
}

/// The stretch of the file a measurement is for. Times in seconds of the
/// file, at the rate it is read at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub kind: StretchKind,
    pub start_s: f64,
    /// Length of the selection or the part in view.
    pub wanted_s: f64,
    /// Length measured: `wanted_s`, or less when that is over the cap.
    pub measured_s: f64,
}

impl Stretch {
    /// The caption above the table: "Selection, 1.65 s", or
    /// "First 20 s of the selection" when the stretch was cut to the cap.
    pub fn caption(&self) -> String {
        if self.measured_s + 1e-6 < self.wanted_s {
            let of = match self.kind {
                StretchKind::Selection => "of the selection",
                StretchKind::InView => "of the part in view",
            };
            format!("First {} {of}", secs_text(self.measured_s))
        } else {
            let what = match self.kind {
                StretchKind::Selection => "Selection",
                StretchKind::InView => "In view",
            };
            format!("{what}, {}", secs_text(self.measured_s))
        }
    }
}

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

/// What a measurement was asked for. A request equal to the last result's
/// is not measured again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    pub file_id: u64,
    /// The rate the file is read at (changed by a time-expansion correction).
    pub rate: u32,
    pub view: ChannelView,
    pub ceiling: VoiceCeiling,
    pub kind: StretchKind,
    pub start_s: f64,
    pub end_s: f64,
}

/// A finished measurement.
#[derive(Clone, Debug)]
pub struct VoiceResult {
    pub request: Request,
    pub stretch: Stretch,
    /// Frame times are seconds from `stretch.start_s`.
    pub track: VoiceTrack,
    pub summary: VoiceSummary,
    /// When each syllable and pause is, from `stretch.start_s`.
    pub rhythm: VoiceRhythm,
    /// Jitter and shimmer.
    pub cycles: VoiceCycles,
    /// The speech network's file couldn't be loaded, so the pauses in
    /// `rhythm` are from the loudness also when the sound is speech.
    pub no_speech_model: bool,
}

/// Why a stretch has no result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotMeasuredReason {
    /// Shorter than the analysis window, so there is not one frame.
    TooShort,
    /// Some of the audio could not be loaded.
    ReadFailed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotMeasured {
    pub request: Request,
    pub stretch: Stretch,
    pub reason: NotMeasuredReason,
}

/// Frames measured between yields to the browser: a whole number of the
/// pitch path's blocks, so no piece repeats another's work.
const PIECE_FRAMES: usize = VITERBI_BLOCK * 4;

/// Jitter and shimmer are measured, and the speech network is run, for this
/// long between yields to the browser, in ms.
const SLICE_MS: f64 = 12.0;

/// The longest stretch measured, in seconds. Longer ones are measured from
/// their start to this length, and the caption says so. See [`cap_secs`].
const MAX_SECS: f64 = 60.0;

/// The most samples read for one measurement (4 bytes each: 32 MB).
/// 384 kHz audio reaches it at about 21 s, 500 kHz at 16 s.
const MAX_SAMPLES: f64 = 8_000_000.0;

/// The most frames measured: 10 s at the default 6.25 ms between frames,
/// 2.5 s at the 22 kHz choice (1.56 ms) and 20 s at 2.75 kHz (12.5 ms).
/// Voiced frames cost the most (formants are measured only on them). In
/// Chrome (release WASM, 2026-12), 24 s of the 256 kHz horseshoe bat demo
/// (3,832 frames) took 4.8 s, about 1.26 ms a frame, and 24 s of a 48 kHz
/// vowel about 0.5 ms a frame; 1,600 frames keep the slowest near 2 s.
const MAX_FRAMES: f64 = 1600.0;

/// Wait this long after the selection or view last changed before measuring,
/// so a drag or scroll does not measure at every step.
const DEBOUNCE_MS: i32 = 150;

/// Share of the progress bar for the first pass, which finds the loudest
/// frame. It decimates the audio as the main pass does but measures only
/// levels.
const REFERENCE_SHARE: f32 = 0.25;

/// The longest stretch measured at `rate` with `params`, in seconds: the
/// shortest of [`MAX_SECS`], [`MAX_SAMPLES`] and [`MAX_FRAMES`].
pub fn cap_secs(rate: u32, params: &VoiceParams) -> f64 {
    let by_samples = MAX_SAMPLES / f64::from(rate.max(1));
    let by_frames = MAX_FRAMES * f64::from(params.hop_s);
    MAX_SECS.min(by_samples).min(by_frames)
}

/// The current file when Voice can measure it: not in a timeline and not a
/// file being recorded or listened to. (id, rate, the view it is displayed
/// in, which is the one measured).
fn current_file(state: AppState) -> Option<(u64, u32, ChannelView)> {
    if state.timeline.active().get().is_some() {
        return None;
    }
    let index = state.library.current_index().get()?;
    let view = state.viewmode.channel_view().get();
    state.library.files().with(|files| {
        let f = files.get(index)?;
        (!f.is_recording && !f.is_live_listen)
            .then(|| (f.id, f.audio.sample_rate, f.audio.source.shown_view(view)))
    })
}

/// Starts the Effect that measures the current stretch. Call once at startup.
pub fn install(state: AppState) {
    let file = Memo::new(move |_| current_file(state));

    // A different file clears the result, so the marks of one file are never
    // drawn over another.
    let file_id = Memo::new(move |_| file.get().map(|(id, ..)| id));
    Effect::new(move |prev: Option<Option<u64>>| {
        let id = file_id.get();
        if prev.is_some_and(|p| p != id) {
            state.voice.result().set(None);
            state.voice.not_measured().set(None);
            state.voice.progress().set(None);
        }
        id
    });

    let selection = Memo::new(move |_| {
        state
            .interaction
            .selection()
            .get()
            .map(|s| (s.time_start.min(s.time_end), s.time_start.max(s.time_end)))
    });

    let generation = StoredValue::new(0u32);
    // The request being measured now, so a re-run of the Effect for the same
    // request (another tab shown, say) leaves it running.
    let running: StoredValue<Option<Request>> = StoredValue::new(None);

    Effect::new(move || {
        let tab_open = state.panels.right_tab().get() == RightSidebarTab::Voice
            && !state.panels.right_collapsed().get();
        let marks_on = state.voice.show_on_spectrogram().get() && state.voice.used().get();
        let stop = |progress: bool| {
            generation.update_value(|g| *g = g.wrapping_add(1));
            running.set_value(None);
            if progress {
                state.voice.progress().set(None);
            }
        };
        if !(tab_open || marks_on) {
            stop(state.voice.progress().get_untracked().is_some());
            return;
        }
        let Some((file_id, rate, view)) = file.get() else {
            stop(state.voice.progress().get_untracked().is_some());
            return;
        };
        let ceiling = state.voice.ceiling().get();
        let (kind, start_s, end_s) = match selection.get() {
            Some((a, b)) => (StretchKind::Selection, a, b),
            None => {
                // The view moves every frame while playing with the view
                // following the playhead; measure once playback stops.
                if state.playback.is_playing().get() {
                    stop(state.voice.progress().get_untracked().is_some());
                    return;
                }
                let scroll = state.view.scroll_offset().get();
                let zoom = state.view.zoom_level().get();
                let width = state.viewmode.spectrogram_canvas_width().get();
                let index = state.library.current_index().get_untracked();
                let time_res = state.library.files().with_untracked(|files| {
                    index
                        .and_then(|i| files.get(i))
                        .map(|f| f.spectrogram.time_resolution)
                        .unwrap_or(1.0)
                });
                let visible = if zoom > 0.0 {
                    width / zoom * time_res
                } else {
                    0.0
                };
                (
                    StretchKind::InView,
                    scroll.max(0.0),
                    scroll.max(0.0) + visible,
                )
            }
        };
        let request = Request {
            file_id,
            rate,
            view,
            ceiling,
            kind,
            start_s,
            end_s,
        };
        // Tracked: a result made without the speech network is measured again
        // when its weights arrive, or when they can be asked for again.
        let speech_ready = state.voice.speech_ready().get();
        let done = state.voice.result().with_untracked(|r| {
            r.as_ref().is_some_and(|r| {
                r.request == request
                    && !(r.no_speech_model && (speech_ready || speech_model_wanted()))
            })
        }) || state
            .voice
            .not_measured()
            .with_untracked(|n| n.is_some_and(|n| n.request == request));
        if done {
            stop(state.voice.progress().get_untracked().is_some());
            return;
        }
        if running.get_value() == Some(request) {
            return;
        }
        generation.update_value(|g| *g = g.wrapping_add(1));
        let this_run = generation.get_value();
        running.set_value(Some(request));
        spawn_local(measure(state, request, this_run, generation, running));
    });
}

/// The speech network's weights, a file of the app (0.5 MB, see
/// `research/silero-vad/export.py`), fetched at the first measurement.
const SPEECH_MODEL_ASSET: &str = "silero-vad-6.3-16k.bin";
/// A measurement waits for the weights until this long after the fetch began,
/// in ms. After that it takes the pauses from the loudness, and the stretch is
/// measured again when the weights arrive.
const SPEECH_MODEL_WAIT_MS: f64 = 10_000.0;
/// After a failed fetch, in ms, no other one is started for this long.
const SPEECH_MODEL_RETRY_MS: f64 = 30_000.0;
/// A fetch that has not ended after this long, in ms, is taken for lost, and
/// the next measurement starts another one.
const SPEECH_MODEL_LOST_MS: f64 = 60_000.0;

#[derive(Clone)]
enum SpeechModelState {
    NotLoaded,
    /// Since this time (`Date.now()`).
    Loading(f64),
    Loaded(Rc<SpeechModel>),
    /// At this time (`Date.now()`).
    Failed(f64),
}

thread_local! {
    static SPEECH_MODEL: RefCell<SpeechModelState> =
        const { RefCell::new(SpeechModelState::NotLoaded) };
}

/// Whether the next measurement should ask for the weights.
fn speech_model_wanted() -> bool {
    let past = |at: f64, ms: f64| js_sys::Date::now() - at > ms;
    SPEECH_MODEL.with_borrow(|s| match s {
        SpeechModelState::NotLoaded => true,
        SpeechModelState::Failed(at) => past(*at, SPEECH_MODEL_RETRY_MS),
        SpeechModelState::Loading(since) => past(*since, SPEECH_MODEL_LOST_MS),
        SpeechModelState::Loaded(_) => false,
    })
}

fn start_loading_speech_model(state: AppState) {
    if !speech_model_wanted() {
        return;
    }
    let since = js_sys::Date::now();
    SPEECH_MODEL.set(SpeechModelState::Loading(since));
    spawn_local(async move {
        let bytes = crate::components::file_sidebar::fetch_bytes(SPEECH_MODEL_ASSET).await;
        let model = bytes.and_then(|b| {
            SpeechModel::from_bytes(&b).ok_or_else(|| format!("{} bytes, not the model", b.len()))
        });
        match model {
            Ok(model) => {
                SPEECH_MODEL.set(SpeechModelState::Loaded(Rc::new(model)));
                let _ = state.voice.speech_ready().try_set(true);
            }
            Err(e) => {
                state.log_debug("warn", format!("Voice: {SPEECH_MODEL_ASSET}: {e}"));
                // A later fetch may have taken over from this one.
                SPEECH_MODEL.with_borrow_mut(|s| {
                    if matches!(s, SpeechModelState::Loading(at) if *at == since) {
                        *s = SpeechModelState::Failed(js_sys::Date::now());
                    }
                });
            }
        }
    });
}

/// The speech network. `None` when its weights can't be loaded.
async fn speech_model(state: AppState) -> Option<Rc<SpeechModel>> {
    start_loading_speech_model(state);
    loop {
        match SPEECH_MODEL.with_borrow(Clone::clone) {
            SpeechModelState::Loaded(model) => return Some(model),
            SpeechModelState::Loading(since)
                if js_sys::Date::now() - since < SPEECH_MODEL_WAIT_MS =>
            {
                crate::web_util::sleep_ms(50).await;
            }
            _ => return None,
        }
    }
}

async fn measure(
    state: AppState,
    request: Request,
    this_run: u32,
    generation: StoredValue<u32>,
    running: StoredValue<Option<Request>>,
) {
    crate::web_util::sleep_ms(DEBOUNCE_MS).await;
    let is_latest = move || generation.try_get_value() == Some(this_run);
    if !is_latest() {
        return;
    }
    let _ = state.voice.progress().try_set(Some(0.0));
    let started = js_sys::Date::now();
    // It arrives while the voice is measured.
    start_loading_speech_model(state);

    // The file must still be the one asked for, at the same rate.
    let source = state
        .library
        .current_index()
        .try_get_untracked()
        .flatten()
        .and_then(|i| {
            state.library.files().try_with_untracked(|files| {
                files.get(i).and_then(|f| {
                    (f.id == request.file_id && f.audio.sample_rate == request.rate)
                        .then(|| (f.audio.source.clone(), f.audio.duration_secs))
                })
            })
        })
        .flatten();
    let Some((source, duration)) = source else {
        return;
    };
    let rate = request.rate;
    let mut params = request.ceiling.params();
    let start_s = request.start_s.clamp(0.0, duration);
    let end_s = request.end_s.clamp(start_s, duration);
    let wanted_s = end_s - start_s;
    let measured_s = wanted_s.min(cap_secs(rate, &params));
    let start = (start_s * f64::from(rate)).round() as u64;
    let len = (measured_s * f64::from(rate)).round() as usize;
    let stretch = Stretch {
        kind: request.kind,
        start_s,
        wanted_s,
        measured_s,
    };
    let finish_without = move |reason| {
        if is_latest() {
            let _ = state.voice.result().try_set(None);
            let _ = state.voice.not_measured().try_set(Some(NotMeasured {
                request,
                stretch,
                reason,
            }));
            let _ = state.voice.progress().try_set(None);
            running.try_set_value(None);
        }
    };

    let read = read_views_ready(&*source, &[request.view], start, len).await;
    let read_done = js_sys::Date::now();
    if !is_latest() {
        return;
    }
    let Some(samples) = read.into_first() else {
        finish_without(NotMeasuredReason::ReadFailed);
        return;
    };

    let n_frames = voice_frame_count(samples.len(), rate, &params);
    if n_frames == 0 {
        finish_without(NotMeasuredReason::TooShort);
        return;
    }
    let pieces = n_frames.div_ceil(PIECE_FRAMES);
    let progress = |share: f32| {
        let _ = state.voice.progress().try_set(Some(share.clamp(0.0, 1.0)));
    };

    // First pass: the loudest frame of the whole stretch, which every frame's
    // level is compared with.
    let mut reference = LEVEL_FLOOR_DB;
    for piece in 0..pieces {
        let level = voice_reference_level_range(
            &samples,
            rate,
            &params,
            piece * PIECE_FRAMES,
            PIECE_FRAMES,
        );
        reference = reference.max(level.unwrap_or(LEVEL_FLOOR_DB));
        crate::web_util::yield_now().await;
        if !is_latest() {
            return;
        }
        progress(REFERENCE_SHARE * (piece + 1) as f32 / pieces as f32);
    }
    let reference_done = js_sys::Date::now();
    params.reference_level_db = Some(reference);

    let mut frames = Vec::with_capacity(n_frames);
    let mut analysis_rate = 0;
    let mut lpc_order = 0;
    for piece in 0..pieces {
        let track =
            analyze_voice_range(&samples, rate, &params, piece * PIECE_FRAMES, PIECE_FRAMES);
        analysis_rate = track.analysis_rate;
        lpc_order = track.lpc_order;
        frames.extend(track.frames);
        crate::web_util::yield_now().await;
        if !is_latest() {
            return;
        }
        progress(REFERENCE_SHARE + (1.0 - REFERENCE_SHARE) * (piece + 1) as f32 / pieces as f32);
    }
    let track = VoiceTrack {
        frames,
        hop_s: params.hop_s,
        analysis_rate,
        lpc_order,
        duration_s: samples.len() as f64 / f64::from(rate),
        params,
    };
    let frames_done = js_sys::Date::now();

    // Jitter and shimmer, in pieces.
    let mut cycles = VoiceCycles::default();
    if let Some(mut meter) = CycleMeter::new(&track, samples.len(), rate) {
        let mut slice_start = js_sys::Date::now();
        while meter.step(&samples, &track) {
            if js_sys::Date::now() - slice_start < SLICE_MS {
                continue;
            }
            crate::web_util::yield_now().await;
            if !is_latest() {
                return;
            }
            slice_start = js_sys::Date::now();
        }
        cycles = meter.result();
    }
    let cycles_done = js_sys::Date::now();

    // Where there is speech, for the pauses.
    let model = speech_model(state).await;
    if !is_latest() {
        return;
    }
    let mut speech = None;
    if let Some(model) = &model {
        let mut meter = SpeechMeter::new(samples.len(), rate);
        let mut slice_start = js_sys::Date::now();
        while meter.step(model, &samples) {
            if js_sys::Date::now() - slice_start < SLICE_MS {
                continue;
            }
            crate::web_util::yield_now().await;
            if !is_latest() {
                return;
            }
            slice_start = js_sys::Date::now();
        }
        speech = Some(meter.result());
    }
    let rhythm = voice_rhythm(&track, speech.as_ref());
    let summary = summarize_voice(&track, &rhythm);
    let now = js_sys::Date::now();
    state.log_debug(
        "info",
        format!(
            "Voice: {} at {} Hz, {} frames, {} kHz option: {:.0} ms \
             (reading {:.0} ms, finding the loudest frame {:.0} ms, measuring {:.0} ms, \
             jitter and shimmer {:.0} ms from {} of {} cycles, speech {:.0} ms, pauses by {:?})",
            secs_text(measured_s),
            rate,
            n_frames,
            request.ceiling.ceiling_hz() / 1000.0,
            now - started,
            read_done - started,
            reference_done - read_done,
            frames_done - reference_done,
            cycles_done - frames_done,
            cycles.measured,
            cycles.followed,
            now - cycles_done,
            rhythm.pauses_by,
        ),
    );
    let _ = state.voice.not_measured().try_set(None);
    let _ = state.voice.result().try_set(Some(Arc::new(VoiceResult {
        request,
        stretch,
        track,
        summary,
        rhythm,
        cycles,
        no_speech_model: model.is_none(),
    })));
    let _ = state.voice.progress().try_set(None);
    running.try_set_value(None);
}
