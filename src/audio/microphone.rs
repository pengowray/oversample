//! The microphone: what the buttons and keys for Monitor and Record do, and stopping.
//!
//! The starts are in `starts` (which presses are under way) and `steps` (what each does),
//! the end of a recording in `recording`. The microphone APIs (Web Audio, cpal, USB,
//! WebUSB) are behind `MicBackend` in `mic_backend`, and `live_recording` finishes a
//! recording's entry in the file list.

mod info;
mod location;
mod open;
mod plugged;
mod recording;
mod service;
mod starts;
mod steps;
mod unused;

pub use info::{check_usb_status, ensure_usb_permission, query_mic_info, usb_mic_chosen};
pub use plugged::{handle_mic_disconnected, handle_usb_hotplug, handle_usb_stream_error};
pub(crate) use service::{
    foreground_service_needed, mark_notif_asked, request_notification_permission,
    stop_foreground_service,
};
pub use starts::StartOf;
pub(crate) use starts::{
    is_starting, is_starting_untracked, shows_starting, start_under_way, start_waits_for_save,
};
pub(crate) use steps::{after_choice, stop_recording_and_listen};
pub(crate) use unused::set_keep_open_time;

use crate::audio::live_recording::{
    cleanup_listen_file, convert_listen_to_armed, is_reusable_live_doc,
    promote_armed_to_listening, prune_empty_live_placeholders, spawn_live_processing_loop,
    spawn_smooth_scroll_animation, start_live_listening,
};
use crate::audio::mic_backend;
use crate::record_to::AtStop;
use crate::state::store_fields::*;
use crate::state::{AppState, MicAcquisitionState, MicBackend, MicPendingAction, MicStrategy};
use leptos::prelude::*;
use recording::{do_stop_recording, recording_off, stop_and_save, JustStopped};
use service::start_foreground_service;
use starts::{end_starts, EndedBy, Start};
use steps::do_start_recording;

/// Toggle live HET listening on/off.
pub async fn toggle_listen(state: &AppState) {
    // If a recording is in progress, treat listen as a pure overlay: flip
    // the monitor + reset HET DSP state, but leave the recording buffer,
    // live file, and processing loop untouched. Otherwise calling
    // do_start_listening / do_stop_listening here would clear_buffer() (wiping
    // in-progress recording samples) and replace the live entry with a new
    // "Live mic" entry — corrupting the file list.
    let hearing = state.hearing_live_untracked();
    if hearing {
        end_starts(state, EndedBy::MonitorOff);
    }
    if state.recording_now_untracked() {
        listen_to_recording(state, !hearing).await;
        return;
    }

    // If already listening, stop
    if state.hearing_live_untracked() {
        state.log_debug("info", "toggle_listen: stopping");
        if let Some(backend) = resolve_active_backend(state) {
            do_stop_listening(state, backend).await;
        } else {
            // Fallback: just clear signals
            crate::live_state::set_hearing(state, false);
            crate::canvas::live_waterfall::clear();
            cleanup_listen_file(state);
        }
        return;
    }

    if let Some(start) = Start::press(state, MicPendingAction::Listen) {
        steps::run(state, start).await;
    }
}

/// Opens the mic and creates an empty live document, but does not start listening or
/// recording. The user can then choose the HFR mode, range and bandpass first, and press
/// Monitor or Record. For the Files panel's "New live recording" button.
pub async fn arm_live_doc(state: &AppState) {
    if let Some(start) = Start::press(state, MicPendingAction::Arm) {
        steps::run(state, start).await;
    }
}

/// Turns Monitor on or off during a recording. See [`toggle_listen`].
async fn listen_to_recording(state: &AppState, on: bool) {
    let Some(backend) = resolve_active_backend(state) else {
        return;
    };
    state.log_debug(
        "info",
        format!(
            "toggle_listen: recording active, {} HET overlay only",
            if on { "enabling" } else { "disabling" },
        ),
    );
    if on {
        // Reset HET state so we don't hear stale audio from a prior session
        backend.clear_dsp_state();
        listening_on(state);
    } else {
        // Stop the listen overlay's scheduled playback immediately.
        crate::audio::mic_backend::stop_het_playback();
        crate::live_state::set_hearing(state, false);
    }
    backend.set_listening(state, on).await;
}

/// Why Monitor starts.
enum Why {
    /// The user pressed it. The live entry becomes the open file.
    Pressed,
    /// The mic has been opened again for a changed Channels, "Max sample rate" or "Max bit
    /// depth". The open file stays open.
    NewFormat,
    /// It was on before this recording. The live entry gets the recording's sound settings,
    /// and becomes the open file only in place of the recording.
    AfterRecording(JustStopped),
}

/// Starts Monitor again when the mic's format has been changed in the Mic menu. Does nothing
/// during a recording: the change is used after it.
pub(crate) async fn restart_listening(state: &AppState) {
    if !state.hearing_live_untracked() || state.recording_now_untracked() {
        return;
    }
    toggle_listen(state).await;
    if let Some(start) = Start::press(state, MicPendingAction::Listen) {
        steps::listen(state, start, Why::NewFormat).await;
    }
}

/// Start listening with the given backend (mic already open).
async fn do_start_listening(state: &AppState, backend: MicBackend, why: Why) {
    // Clear buffer and DSP state BEFORE enabling listening to prevent stale
    // audio from a previous listen session leaking into the new one. Also stop
    // any still-scheduled playback and reset the schedule cursor so a backlog
    // from a previous (possibly backgrounded) session can't carry over.
    // A stopped recording's entry that still shows the live view keeps its
    // buffer until the new session takes the view, after the await below.
    let kept = state.live_picture_kept();
    if !kept {
        backend.clear_buffer();
    }
    backend.clear_dsp_state();
    crate::audio::mic_backend::stop_het_playback();
    // Set the frontend signal early so the chunk handler accepts data
    // as soon as the native side starts streaming.
    listening_on(state);
    backend.set_listening(state, true).await;
    if !state.hearing_live_untracked() {
        // Turned off meanwhile.
        return;
    }
    if kept {
        backend.clear_buffer();
    }
    let sr = state.mic.sample_rate().get_untracked();
    // No wait from here until the live entry is open: what is changed here for the entry
    // would be stored as a change of the file that is still open.
    let opens = match &why {
        Why::Pressed => true,
        Why::NewFormat => state.mic_shown_untracked(),
        Why::AfterRecording(recording) => recording.is_open(state),
    };
    let sound = match why {
        Why::AfterRecording(recording) => recording.sound_now(state),
        _ => None,
    };
    if opens {
        // Reset frequency display so the waterfall shows the full mic range
        // (not a zoomed range from a previously-open high-SR file).
        state.view.min_display_freq().set(None);
        state.view.max_display_freq().set(None);
        // Clear tile caches so previous file's spectrogram doesn't flash
        crate::canvas::tile_cache::clear_all_caches();
    }

    // Collapse any stale, empty live-mic placeholders so the file list never
    // accumulates more than one. Keep the current live entry (if any) as the
    // reuse candidate; a pruned live entry stops being live.
    let keep = state.live_index_untracked();
    prune_empty_live_placeholders(state, keep);
    // Reuse the existing live placeholder — an armed doc OR a stale listen
    // entry that wasn't cleanly converted — if one is present; otherwise
    // create a new transient listening file. The reuse path lets the user
    // pre-configure HFR settings before pressing Monitor, without spawning a
    // second file.
    let reuse = state
        .live_index_untracked()
        .filter(|&idx| is_reusable_live_doc(state, idx));
    let file_idx = if let Some(idx) = reuse {
        // If it's a stale listen entry, reset its accumulated display state
        // (spectrogram/overview/duration) to a clean armed shape first — a
        // no-op for an already-armed doc.
        convert_listen_to_armed(state);
        promote_armed_to_listening(state, idx, opens);
        idx
    } else {
        start_live_listening(state, sr, opens)
    };

    if let Some(sound) = sound {
        // Before the Effect that reads the settings of a file that opens.
        sound.give_to(state, file_idx);
    }

    spawn_live_processing_loop(*state, file_idx, sr);
    spawn_smooth_scroll_animation(*state);
    // Keep monitoring alive if the app is backgrounded (Android foreground service).
    start_foreground_service(state, "listening").await;
}

/// Stop listening. Leaves the live file in place as an empty "armed" doc, so the user can
/// adjust HFR / band and press Monitor or Record again without creating a new entry. The
/// mic stays open for a few seconds ([`unused`]), so that this next start is quick.
async fn do_stop_listening(state: &AppState, backend: MicBackend) {
    crate::live_state::set_hearing(state, false);
    unused::close_soon(state);
    // Stop scheduled playback immediately so Stop is instant (no backlog tail).
    crate::audio::mic_backend::stop_het_playback();
    // A stopped recording's entry can still show the picture.
    let kept = state.live_picture_kept();
    if !kept {
        crate::canvas::live_waterfall::clear();
    }
    convert_listen_to_armed(state);
    if !kept {
        backend.clear_buffer();
    }
    backend.set_listening(state, false).await;
    stop_foreground_service(state).await;
}

/// Turn live listening on in the app's state: the one place that turns live
/// sound heard on (`live_state::set_hearing`). One sound at a time: a recording or timeline that
/// is playing stops first, and Play is off while listening
/// (`off::start_playback`). The backend's own switch
/// (`MicBackend::set_listening`) stays with the caller.
pub(crate) fn listening_on(state: &AppState) {
    crate::audio::playback::stop_any(state);
    crate::live_state::set_hearing(state, true);
}

/// Toggle recording on/off. When stopping, finalizes the recording.
pub async fn toggle_record(state: &AppState) {
    // If already recording, stop
    if state.recording_now_untracked() {
        state.log_debug("info", "toggle_record: stopping");
        if let Some(backend) = resolve_active_backend(state) {
            do_stop_recording(state, backend, AtStop::now(*state)).await;
        }
        return;
    }

    // Debounce: ignore the second tap of a rapid double-press. Without this
    // guard, a user impatient with the "invisible" acquire_mic / IPC phase
    // could fire two parallel start flows — each calling
    // `mic_start_recording` and `try_create_shared_fd`, leaving Android with
    // two MediaStore entries (one stuck IS_PENDING=1 → `.pending`, the other
    // saved as "…(1).wav").
    let Some(start) = Start::press(state, MicPendingAction::Record) else {
        state.log_debug("info", "toggle_record: ignored — start already in flight");
        state.show_info_toast("Recording is starting\u{2026}");
        return;
    };
    steps::run(state, start).await;
}

/// Toggle recording via long-press while listening. (In "Monitor only" the
/// Record button is off, `off::record`, so it takes no long press.)
/// Captures the current listen buffer as pre-roll and records the buffer length
/// so a WAV cue marker can be written at finalization time.
pub async fn toggle_record_with_preroll(state: &AppState) {
    // Must be listening to have a pre-roll buffer
    if state.recording_now_untracked() || !state.hearing_live_untracked() {
        toggle_record(state).await;
        return;
    }

    // Debounce against rapid double-press (see `toggle_record` for why).
    let Some(start) = Start::press(state, MicPendingAction::Record) else {
        state.log_debug(
            "info",
            "toggle_record_with_preroll: ignored — start already in flight",
        );
        return;
    };

    // Capture the current listen buffer length as pre-roll.
    // Compensate for audio accumulated during the hold gesture: the user's intent
    // is to capture the buffer state from when they *started* pressing, not when
    // the 400ms timeout fired.
    let raw_preroll = crate::audio::mic_backend::with_live_samples(state.is_tauri, |s| s.len());
    let gesture_start = state.mic.gesture_start_ms().get_untracked();
    state.mic.gesture_start_ms().set(None); // consume
    let sample_rate = state.mic.sample_rate().get_untracked();
    let preroll = if let Some(start_ms) = gesture_start {
        let gesture_ms = (js_sys::Date::now() - start_ms).max(0.0);
        let gesture_samples = ((gesture_ms / 1000.0) * sample_rate as f64).round() as usize;
        raw_preroll.saturating_sub(gesture_samples)
    } else {
        raw_preroll
    };
    // The listen buffer keeps ~2 s of headroom beyond the user-requested
    // duration (see trim logic in live_recording) specifically so that
    // gesture-time compensation above doesn't eat into what the user asked
    // for. Clamp back down to the requested duration here so long presses
    // don't produce *more* pre-roll than the setting promises.
    let requested_secs = state.mic.preroll_buffer_secs().get_untracked().max(2) as usize;
    let requested_samples = requested_secs.saturating_mul(sample_rate as usize);
    let preroll = preroll.min(requested_samples);
    state.mic.preroll_samples().set(preroll);

    if let Some(backend) = resolve_active_backend(state) {
        log::info!(
            "Long-press record: capturing {} pre-roll samples (raw={}, gesture compensated)",
            preroll,
            raw_preroll
        );
        do_start_recording(state, backend, start).await;
    }
}

/// Whether the Stop button stops live sound or cancels a start ([`stop_live`]). While a
/// recording plays or is paused, it stops that first.
pub(crate) fn stop_is_for_mic(state: &AppState) -> bool {
    let held = state.playback.held();
    let plays = state.playback.is_playing().get()
        || held.with(|held| held.as_ref().is_some_and(|held| held.paused));
    state.sound_in() || (start_under_way(state) && !plays)
}

/// Whether Space does what the Stop button does ([`stop_live`]). During a start, Space
/// plays or pauses the open recording, unless the recording is the one that the mic is for.
pub(crate) fn space_is_for_mic(state: &AppState) -> bool {
    let live = state.live_entry();
    let mic_is_open = (live.is_some() && live == state.current_file_id_tracked())
        || state.live_view_shown_tracked();
    state.sound_in()
        || (stop_is_for_mic(state) && (mic_is_open || crate::off::start_playback(*state).is_some()))
}

/// Stops the recording, or else the listening. A recording or listening that has not
/// started yet is cancelled. Never starts anything.
pub async fn stop_live(state: &AppState) {
    if state.recording_now_untracked() {
        toggle_record(state).await;
    } else if is_starting_untracked(state, MicPendingAction::Record) {
        cancel_record_start(state);
    } else if state.hearing_live_untracked() {
        toggle_listen(state).await;
    } else if untrack(|| start_under_way(state)) {
        cancel_starts_and_stop(state);
    }
}

/// Whether [`cancel_starts_and_stop`] has anything to do.
pub(crate) fn mic_in_use_or_starting(state: &AppState) -> bool {
    untrack(|| state.sound_in() || start_under_way(state))
}

/// The user plays a recording while the one before is saved: Monitor, which waits for the
/// save and would stop the playback, does not start again.
pub(crate) fn play_pressed(state: &AppState) {
    end_starts(state, EndedBy::PlayPressed);
}

/// Escape: [`stop_all`], and what waits to start doesn't.
pub fn cancel_starts_and_stop(state: &AppState) {
    end_starts(state, EndedBy::AllCancelled);
    stop_all(state);
}

/// The recording that Record was pressed for does not start. Monitor stays on, or goes on
/// opening the mic. When the mic has been told to record already, [`do_start_recording`]
/// ends the recording as soon as it has begun.
pub(crate) fn cancel_record_start(state: &AppState) {
    if !is_starting_untracked(state, MicPendingAction::Record) {
        return;
    }
    if state.hearing_live_untracked() || is_starting_untracked(state, MicPendingAction::Listen) {
        end_starts(state, EndedBy::RecordCancelled);
    } else {
        cancel_starts_and_stop(state);
    }
}

/// Stop both listening and recording, close mic.
pub fn stop_all(state: &AppState) {
    wasm_bindgen_futures::spawn_local(stopped(state));
}

/// [`stop_all`] as a future, which ends when the recording has stopped and the
/// mic is closed; a task of its own then finishes the recording's file. The live
/// sound stops at the call. Whichever mic is open is closed, also when another
/// one has been chosen since.
pub fn stopped(state: &AppState) -> impl std::future::Future<Output = ()> + 'static {
    // With `note_stop` below, before anything waits: a start and the mic it opens end
    // together.
    end_starts(state, EndedBy::MicStopped);

    // Silence any scheduled live playback synchronously so Stop is instant,
    // independent of the async close that follows.
    mic_backend::stop_het_playback();

    // Off at the call: Monitor or Record pressed while a recording is saved opens
    // the mic again, and does not use the one that is about to close.
    let was_listening = state.hearing_live_untracked();
    crate::live_state::set_hearing(state, false);

    mic_backend::note_stop();
    let turn = mic_backend::queue_turn(state);
    let state = *state;
    async move {
        let _turn = turn.await;
        let open = MicBackend::open_now();
        let was_recording = state.recording_now_untracked();
        if was_recording {
            let at_stop = AtStop::now(state);
            let stopping = recording_off(&state, at_stop);
            stop_and_save(&state, open, stopping).await;
        }
        if was_listening || state.hearing_live_untracked() {
            crate::live_state::set_hearing(&state, false);
            cleanup_listen_file(&state);
        }
        // A stopped recording's entry can still show the picture.
        if !state.live_picture_kept() {
            crate::canvas::live_waterfall::clear();
        }
        if let Some(b) = open {
            b.close(&state).await;
        }
        stop_foreground_service(&state).await;
        state.mic.acquisition_state().set(MicAcquisitionState::Idle);
    }
}

/// A mic is open, or waits for a permission or for its device to open.
pub(crate) fn open_or_opening(state: &AppState) -> bool {
    MicBackend::open_now().is_some()
        || state.mic.acquisition_state().get_untracked() == MicAcquisitionState::Acquiring
}

/// Mic menu: "Ask" (choose the mic at the next Monitor or Record), "Browser" or
/// "None". As choosing another mic does, it stops a live mic, and a recording is
/// kept. The mic chosen before is forgotten.
pub async fn set_strategy(state: &AppState, strategy: MicStrategy) {
    if state.mic.strategy().get_untracked() == strategy {
        return;
    }
    let closing = open_or_opening(state).then(|| stopped(state));
    // Cleared before the wait: Monitor or Record pressed meanwhile follows the
    // new choice.
    state.mic.strategy().set(strategy);
    state.mic.backend().set(None);
    state.mic.device_info().set(None);
    state.mic.selected_device().set(None);
    // The default device's rates replace the chosen one's.
    state.mic.hardware_rates().set(Vec::new());
    if let Some(closing) = closing {
        closing.await;
    }
    if strategy != MicStrategy::None && state.mic.backend().get_untracked().is_none() {
        query_mic_info(state).await;
    }
}

/// The currently selected mic backend, if any.
fn resolve_active_backend(state: &AppState) -> Option<MicBackend> {
    state.mic.backend().get_untracked()
}

/// Reset the DSP state on whichever mic backend is currently active. Use this
/// when a live-audio parameter change (mode switch, filter knob) would
/// otherwise leak stale buffer contents into the new mode (PS overlap
/// buffers, HET filter delay lines, IIR warmup tail).
pub fn clear_live_dsp_state(state: &AppState) {
    if let Some(backend) = resolve_active_backend(state) {
        backend.clear_dsp_state();
    }
}

/// Show a one-shot toast if the user starts live audio while PlaybackMode is
/// TimeExpansion. TE relies on AudioContext sample-rate tricks that can't work
/// for an unbounded live stream — `process_live_audio` falls through to
/// passthrough, but the user should know it's doing nothing.
fn warn_if_te_for_live(state: &AppState) {
    if state.playback.mode().get_untracked() == crate::state::PlaybackMode::TimeExpansion {
        state.show_info_toast(
            "Time expansion applies to recordings only. Live audio plays at its own speed.",
        );
    }
}
