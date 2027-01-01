//! A recording that begins or stops: where its sound begins, what is shown, and its save.

use super::service::stop_foreground_service;
use super::starts::{end_starts, EndedBy, Start};
use super::{do_start_listening, is_starting_untracked, open, steps, Why};
use crate::audio::live_recording::{
    cleanup_failed_recording, finalize_long_recording, finalize_received_sound, finalize_recording,
    remove_recording_without_sound, say_recording_failed, FinalizeParams, NativeSound,
    StoppedRecording,
};
use crate::audio::mic_backend::{self, StopResult};
use crate::focus_stack::FocusSource;
use crate::live_state::Origin;
use crate::record_to::AtStop;
use crate::state::store_fields::*;
use crate::state::{AppState, FileSettings, FocusSnapshot, MicBackend, MicPendingAction};
use leptos::prelude::*;

/// Where the recording that has just started has its first sample in the live
/// view's time. `first_frame`: the native mic's place of that sample among the
/// frames the page reads from it.
pub(super) fn recording_origin(
    state: &AppState,
    backend: MicBackend,
    from_listening: bool,
    first_frame: Option<u64>,
) -> Origin {
    let rate = state.mic.sample_rate().get_untracked();
    let secs = |frames: f64| {
        if rate > 0 {
            frames / f64::from(rate)
        } else {
            0.0
        }
    };
    match backend {
        // The file starts with what the browser's buffer has now: the live loop
        // removes sound from it during a recording only once that sound is in a
        // piece of the recording (`long_recording`). A fresh recording starts a
        // new live view on an empty buffer.
        MicBackend::Browser | MicBackend::WebUsb if from_listening => {
            Origin::Secs(secs(mic_backend::live_ring_base() as f64))
        }
        MicBackend::Browser | MicBackend::WebUsb => Origin::Secs(0.0),
        MicBackend::Cpal | MicBackend::RawUsb => {
            let preroll = state.mic.preroll_samples().get_untracked() as u64;
            // Without the native side's count: the recording starts about where
            // the page's buffer ends, less the pre-roll.
            let estimate = if from_listening {
                let end = mic_backend::live_ring_base()
                    + mic_backend::with_live_samples(true, |s| s.len()) as u64;
                secs(end as f64 - preroll as f64)
            } else {
                0.0
            };
            match first_frame {
                Some(first) => Origin::NativeFrame {
                    first,
                    rate,
                    preroll,
                    estimate,
                },
                None => Origin::Secs(estimate),
            }
        }
    }
}

/// Convert a Tauri recording result into FinalizeParams. Pre-roll is now seeded
/// into the on-disk recording on the native side (from the listening ring), so
/// every Tauri recording — pre-roll or not — comes back as either a saved path
/// (streaming-to-disk / shared storage) or to-memory samples, and finalizes
/// through the same path. The pre-roll cue marker is placed in
/// `finalize_streamed_recording` from `mic_preroll_samples`.
fn tauri_result_to_params(rec: crate::audio::mic_backend::TauriRecordingResult) -> FinalizeParams {
    FinalizeParams {
        samples: rec.samples,
        interleaved: rec.interleaved,
        sample_rate: rec.sample_rate,
        bits_per_sample: rec.bits_per_sample,
        is_float: rec.is_float,
        saved_path: rec.saved_path,
        file_size: rec.file_size_bytes,
        to_be_recovered: rec.to_be_recovered,
        native: rec
            .mic
            .map(|mic| crate::audio::live_recording::NativeRecordingMeta {
                mic,
                preroll_frames: rec.preroll_frames,
                lost: rec.lost,
            }),
        web: None,
        copy: None,
    }
}

/// Counts a recording in [`AppState::saves_running`] until it is dropped.
pub(super) struct Stopping {
    _stop: crate::live_state::StopMark,
    /// What the save needs of the app's state. Monitor can start in a new entry before
    /// the save has its turn.
    stopped: StoppedRecording,
    /// The sound of a browser or WebUSB recording.
    web: Option<mic_backend::StoppedWebSound>,
    /// From the start to the stop, in seconds.
    length: Option<f64>,
}

/// A mic gives its first sound at most this long after the start of a recording, in
/// seconds: up to 43 ms for the block lengths that the app uses.
const FIRST_SOUND_S: f64 = 0.5;

/// Turns the recording off in the app's state, and counts it as being saved.
pub(super) fn recording_off(state: &AppState, at_stop: AtStop) -> Stopping {
    let start = state.recording_started_ms_untracked();
    let length = start.map(|start| ((js_sys::Date::now() - start) / 1000.0).max(0.0));
    // Read before anything can clear the live buffer.
    let origin = state.recording_origin_untracked().and_then(|origin| {
        origin.secs(
            mic_backend::native_buffer_start(),
            mic_backend::live_buffer_end_secs(state),
        )
    });
    let gen = state.mic.processing_gen().get_untracked();
    let times = origin
        .zip(state.live_entry_untracked())
        .map(|(origin, entry)| crate::live_times::StoppedTimes::new(entry, gen, origin));
    state.mic.last_recording().set(state.live_entry_untracked());
    let marks = crate::live_state::start_save(state, length);
    // Before the browser's live buffer is emptied.
    crate::audio::live_recording::give_received_sound(state);
    let web = mic_backend::stopped_web_sound(state);
    crate::live_state::recording_off(state);
    state.mic.samples_recorded().set(0);
    Stopping {
        _stop: marks.stop,
        stopped: StoppedRecording::take(state, at_stop, marks.being_saved, marks.live_view, times),
        web,
        length,
    }
}

/// Stop `backend`'s recording and put it in its own entry in the file list,
/// whatever live entry there is by then. The caller holds a [`mic_backend::Turn`].
/// `backend`: `None` when its mic is no longer open. `stopping`: from
/// [`recording_off`].
pub(super) async fn stop_and_save(
    state: &AppState,
    backend: Option<MicBackend>,
    stopping: Stopping,
) {
    let _save = mic_backend::begin_save(state);
    let result = match (backend, stopping.web) {
        (Some(backend), web) => backend.stop_recording(state, web).await,
        (None, Some(web)) => web.finish(state).await,
        (None, None) => StopResult::Empty,
    };
    handle_stop_result(result, stopping.stopped, stopping.length, state);
}

/// Dispatch a StopResult into finalize_recording or cleanup.
fn handle_stop_result(
    result: StopResult,
    stopped: StoppedRecording,
    length: Option<f64>,
    state: &AppState,
) {
    let bits_per_sample = state.mic.bits_per_sample().get_untracked();
    let is_float = state.mic.is_float().get_untracked();
    match result {
        StopResult::Samples {
            samples,
            interleaved,
            copy,
            sample_rate,
            meta,
        } => {
            finalize_recording(
                FinalizeParams {
                    samples,
                    interleaved,
                    sample_rate,
                    bits_per_sample,
                    is_float,
                    saved_path: String::new(),
                    file_size: None,
                    to_be_recovered: false,
                    native: None,
                    web: Some(meta),
                    copy,
                },
                stopped,
                *state,
            );
        }
        StopResult::Long(sound, meta) => finalize_long_recording(sound, meta, stopped, *state),
        StopResult::TauriResult(mut rec) => match rec.fetch_error.take() {
            None => finalize_recording(tauri_result_to_params(rec), stopped, *state),
            Some(error) => {
                log::error!("The recording's samples could not be fetched: {error}");
                let native = NativeSound {
                    duration_secs: rec.duration_secs,
                    stereo: rec.channels == 2,
                    error,
                };
                finalize_received_sound(native, tauri_result_to_params(rec), stopped, *state);
            }
        },
        StopResult::Empty => {
            log::warn!("No samples recorded");
            cleanup_failed_recording(state, stopped);
        }
        StopResult::NoSound => {
            log::warn!("No samples recorded in {length:?} s");
            // Otherwise the recording was cancelled, or stopped at once.
            if length.is_none_or(|secs| secs > FIRST_SOUND_S) {
                say_recording_failed(state, oversample_ipc::mic::NO_SAMPLES);
            }
            remove_recording_without_sound(state, stopped);
        }
        StopResult::Error(e) => {
            log::error!("stop_recording failed: {}", e);
            say_recording_failed(state, &e);
            cleanup_failed_recording(state, stopped);
        }
    }
}

/// The settings of an entry that change how live sound is heard.
pub(super) struct SoundSettings {
    /// Gain, filters and noise.
    settings: FileSettings,
    /// The HFR band.
    focus: Option<FocusSnapshot>,
}

impl SoundSettings {
    /// Those of the open file, which are in the app's state.
    fn of_open_file(state: &AppState) -> Self {
        let focus = state.viewmode.focus_stack().with_untracked(|stack| {
            // The band of a species chosen in the Bat book is for every file. The band of a
            // selected annotation is for the file that has the annotation.
            let (user_range, mut overrides) = stack.focus_selections();
            overrides.retain(|layer| layer.source == FocusSource::BatBook);
            FocusSnapshot {
                user_range,
                overrides,
                before_peak: stack.before_peak().cloned(),
            }
        });
        Self {
            settings: FileSettings::from_state(state),
            focus: Some(focus),
        }
    }

    /// Those kept for a file that is not open. `None`: it is not in the list any more.
    fn of_other_file(state: &AppState, id: u64) -> Option<Self> {
        let idx = state.file_idx_for_id(id)?;
        let settings = state
            .library
            .files()
            .with_untracked(|files| files.get(idx).map(|file| file.settings.clone()))?;
        let focus = state
            .library
            .per_file_view()
            .with_untracked(|views| views.get(&id).and_then(|view| view.focus.clone()));
        Some(Self { settings, focus })
    }

    /// Gives them to the live entry at `idx`, so that Monitor sounds as before.
    pub(super) fn give_to(self, state: &AppState, idx: usize) {
        let Some(id) = state.file_id_at(idx) else {
            return;
        };
        state.library.files().update(|files| {
            if let Some(file) = files.get_mut(idx) {
                file.settings = self.settings;
            }
        });
        state.library.per_file_view().update(|views| {
            views.entry(id).or_default().focus = self.focus;
        });
    }
}

/// The entry of a recording that has just stopped, for Monitor, which goes on after it.
pub(super) struct JustStopped {
    entry: Option<u64>,
    /// It was the open file at the stop.
    was_open: bool,
    /// At the stop. An entry without any sound is removed.
    sound: Option<SoundSettings>,
}

impl JustStopped {
    /// Call it before the stop.
    fn now(state: &AppState) -> Self {
        let entry = state.live_entry_untracked();
        let was_open = state.mic_shown_untracked();
        let sound = if was_open {
            Some(SoundSettings::of_open_file(state))
        } else {
            entry.and_then(|id| SoundSettings::of_other_file(state, id))
        };
        Self {
            entry,
            was_open,
            sound,
        }
    }

    /// Its sound settings now. The user can have changed them while it was saved.
    pub(super) fn sound_now(self, state: &AppState) -> Option<SoundSettings> {
        let id = self.entry.filter(|&id| state.file_idx_for_id(id).is_some());
        match id {
            Some(id) if state.current_file_id() == Some(id) => {
                Some(SoundSettings::of_open_file(state))
            }
            Some(id) => SoundSettings::of_other_file(state, id),
            None => self.sound,
        }
    }

    /// Whether it is still the open file. The live entry then opens in its place. Another
    /// file that the user has opened stays open, and so does the recording while the user
    /// types an annotation's label.
    pub(super) fn is_open(&self, state: &AppState) -> bool {
        let open = state.current_file_id();
        // An entry without any sound is removed, and the one beside it opens.
        let removed = self
            .entry
            .is_none_or(|id| state.file_idx_for_id(id).is_none());
        self.was_open
            && !state.annotations.editing().get_untracked()
            && state.timeline.active().with_untracked(Option::is_none)
            && (removed || open.is_none() || open == self.entry)
    }
}

/// Stop recording and finalize. Monitor goes on after it, when it was on before.
pub(super) async fn do_stop_recording(state: &AppState, backend: MicBackend, at_stop: AtStop) {
    // Record pressed again while this recording began can still wait, for the phone's
    // location for example.
    end_starts(state, EndedBy::RecordCancelled);
    let stops = mic_backend::stop_count();
    let was_listening = state.hearing_live_untracked();
    let monitor_waits = state.monitor_waits_untracked();
    let mut recording = (was_listening || monitor_waits).then(|| JustStopped::now(state));
    let stopping = recording_off(state, at_stop);

    // Until this returns: Monitor or Record pressed while the recording is saved
    // waits, so that the recording goes to its own file in the list.
    let turn = mic_backend::queue_turn(state);
    if monitor_waits {
        // As a press of Monitor now. In the apps it waits for the save.
        if let (Some(start), Some(recording)) = (Start::monitor_again(state), recording.take()) {
            let state = *state;
            wasm_bindgen_futures::spawn_local(async move {
                steps::listen(&state, start, Why::AfterRecording(recording)).await;
            });
        }
    }
    let _turn = turn.await;
    stop_and_save(state, Some(backend), stopping).await;

    if mic_backend::stop_count() != stops {
        // `stopped` closes the mic.
        return;
    }
    if was_listening && state.hearing_live_untracked() {
        // Monitor overlay was active during the recording. finalize_recording
        // cleared the live entry, which causes the processing loop to exit
        // and leaves listening "on" but with no live file or waterfall. Kick
        // off a fresh listen session to restore the live visualization.
        // (do_start_listening re-issues the foreground service as "listening".)
        let Some(recording) = recording else { return };
        if backend.format_changed(state) && !open::reopen_for_format(state, backend).await {
            crate::live_state::set_hearing(state, false);
            stop_foreground_service(state).await;
            return;
        }
        do_start_listening(state, backend, Why::AfterRecording(recording)).await;
    } else {
        // In the browser, Monitor or Record may have started meanwhile. In the apps they
        // wait for this turn.
        let in_use = state.sound_in_untracked()
            || is_starting_untracked(state, MicPendingAction::Record)
            || is_starting_untracked(state, MicPendingAction::Listen);
        if !in_use {
            backend.close(state).await;
            stop_foreground_service(state).await;
        }
    }
}
