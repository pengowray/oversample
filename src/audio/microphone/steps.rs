//! The steps of a start, from the press until its sound is on.

use super::open::ensure_record_permission;
use super::recording::{do_stop_recording, recording_origin};
use super::service::{maybe_prompt_notifications, start_foreground_service};
use super::starts::*;
use super::{
    do_start_listening, listen_to_recording, location, resolve_active_backend, warn_if_te_for_live,
};
use crate::audio::live_recording::{
    cleanup_listen_file, convert_listen_to_armed, convert_listen_to_recording,
    is_reusable_live_doc, promote_armed_to_recording, prune_empty_live_placeholders,
    rename_listen_to_recording, revert_recording_to_armed, set_live_recording_zoom,
    spawn_live_processing_loop, spawn_smooth_scroll_animation, start_live_armed,
    start_live_recording,
};
use crate::audio::mic_backend;
use crate::record_to::AtStop;
use crate::state::store_fields::*;
use crate::state::{AppState, MicAcquisitionState, MicBackend, MicPendingAction, MicStrategy};
use leptos::prelude::*;

/// Unified mic acquisition. Called by both toggle_record and toggle_listen.
/// Returns the resolved MicBackend when the mic is ready, or None if the user
/// cancelled, permission was denied, or the mic failed to open.
pub async fn acquire_mic(state: &AppState, action: MicPendingAction) -> Option<MicBackend> {
    let stops = mic_backend::stop_count();
    // "Ask" only shows the mic chooser here, so it needs no turn. At the start of the
    // app and during a save, a turn can take seconds.
    let only_asks = state.mic.strategy().get_untracked() == MicStrategy::Ask
        && state.mic.acquisition_state().get_untracked() != MicAcquisitionState::Ready;
    // Until this returns: the mic does not close while it opens, and an earlier
    // close or save ends first.
    let _turn = if only_asks {
        None
    } else {
        mic_backend::turn_to_start(state).await
    };
    let stopped = || mic_backend::stop_count() != stops;
    if stopped() {
        return None;
    }

    // If mic is already open and streaming, return current backend immediately
    if state.mic.acquisition_state().get_untracked() == MicAcquisitionState::Ready {
        if let Some(backend) = state.mic.backend().get_untracked() {
            let still_open = backend.is_open();
            if still_open {
                // The mic stays open between listening sessions, so a changed
                // Channels setting takes effect here. It is left alone while
                // the mic is in use.
                if backend.channel_mode_changed(state)
                    && !state.hearing_live_untracked()
                    && !state.recording_now_untracked()
                {
                    // "None" or another mic chosen meanwhile stops the open
                    // (`set_strategy` looks at this state).
                    state
                        .mic
                        .acquisition_state()
                        .set(MicAcquisitionState::Acquiring);
                    backend.close(state).await;
                    let opened = !stopped() && backend.open(state).await;
                    if stopped() {
                        if opened {
                            backend.close(state).await;
                        }
                        return None;
                    }
                    if !opened {
                        state.mic.acquisition_state().set(MicAcquisitionState::Idle);
                        return None;
                    }
                    state
                        .mic
                        .acquisition_state()
                        .set(MicAcquisitionState::Ready);
                }
                return Some(backend);
            }
            // Backend closed unexpectedly — fall through to re-acquire
            state.mic.acquisition_state().set(MicAcquisitionState::Idle);
        }
    }

    let strategy = if only_asks {
        MicStrategy::Ask
    } else {
        state.mic.strategy().get_untracked()
    };

    // Android: every backend needs the Microphone permission (the raw USB one
    // for its foreground service), and so does choosing a mic to record with.
    if strategy != MicStrategy::None && !ensure_record_permission(state).await {
        state.mic.acquisition_state().set(MicAcquisitionState::Idle);
        return None;
    }
    // Another mic, or none, was chosen in the Mic menu meanwhile.
    if stopped() || state.mic.strategy().get_untracked() != strategy {
        return None;
    }
    // The backends report a specific failure (e.g. the browser's "Microphone
    // permission denied") in the status message; keep it when there is one.
    state.status.message().set(None);

    match strategy {
        MicStrategy::None => {
            state.log_debug("info", "acquire_mic: strategy=None, mic disabled");
            None
        }
        MicStrategy::Browser => {
            state
                .mic
                .acquisition_state()
                .set(MicAcquisitionState::Acquiring);
            let opened = MicBackend::Browser.open(state).await;
            if stopped() {
                return None;
            }
            if opened {
                state.mic.backend().set(Some(MicBackend::Browser));
                state
                    .mic
                    .acquisition_state()
                    .set(MicAcquisitionState::Ready);
                let st = *state;
                wasm_bindgen_futures::spawn_local(async move {
                    maybe_prompt_notifications(&st).await;
                });
                Some(MicBackend::Browser)
            } else {
                state
                    .mic
                    .acquisition_state()
                    .set(MicAcquisitionState::Failed);
                state.mic.strategy().set(MicStrategy::Ask);
                state.mic.backend().set(None);
                state.mic.device_info().set(None);
                state.mic.selected_device().set(None);
                if state.status.message().get_untracked().is_none() {
                    state.status.message().set(Some(
                        "Browser mic failed. Please choose a microphone.".into(),
                    ));
                }
                None
            }
        }
        MicStrategy::Selected => {
            if let Some(backend) = state.mic.backend().get_untracked() {
                state
                    .mic
                    .acquisition_state()
                    .set(MicAcquisitionState::Acquiring);
                let opened = backend.open(state).await;
                if stopped() {
                    // Closed here too: the stop does not wait for this turn
                    // without a limit (`queue_turn`).
                    if opened {
                        backend.close(state).await;
                    }
                    return None;
                }
                if opened {
                    state
                        .mic
                        .acquisition_state()
                        .set(MicAcquisitionState::Ready);
                    let st = *state;
                    wasm_bindgen_futures::spawn_local(async move {
                        maybe_prompt_notifications(&st).await;
                    });
                    return Some(backend);
                } else {
                    state.mic.strategy().set(MicStrategy::Ask);
                    state.mic.backend().set(None);
                    state.mic.device_info().set(None);
                    state.mic.selected_device().set(None);
                    // The WebUSB mic's problem and its fix show in the chooser,
                    // where the mic can be connected again.
                    if state.mic.webusb_problem().get_untracked().is_some() {
                        state.mic.pending_action().set(Some(action));
                        state
                            .mic
                            .acquisition_state()
                            .set(MicAcquisitionState::AwaitingChoice);
                        state.mic.show_chooser().set(true);
                        return None;
                    }
                    state.mic.acquisition_state().set(MicAcquisitionState::Idle);
                    if state.status.message().get_untracked().is_none() {
                        state
                            .status
                            .message()
                            .set(Some("Microphone failed. Please choose again.".into()));
                    }
                    return None;
                }
            }
            // No backend remembered despite Selected — fall back to Ask
            state.mic.strategy().set(MicStrategy::Ask);
            state.mic.pending_action().set(Some(action));
            state
                .mic
                .acquisition_state()
                .set(MicAcquisitionState::AwaitingChoice);
            state.mic.show_chooser().set(true);
            None
        }
        MicStrategy::Ask => {
            state.mic.pending_action().set(Some(action));
            state
                .mic
                .acquisition_state()
                .set(MicAcquisitionState::AwaitingChoice);
            state.mic.show_chooser().set(true);
            None
        }
    }
}

/// Opens the mic and starts listening, for the press `start`.
pub(super) async fn listen(state: &AppState, start: StartUnderWay) {
    let turned_off = MONITOR_TURNED_OFF.get();
    let mut tries = 0;
    let (backend, _turn) = loop {
        let Some(backend) = acquire_mic(state, MicPendingAction::Listen).await else {
            state.log_debug(
                "info",
                "toggle_listen: acquire_mic returned None (chooser shown or failed)",
            );
            return;
        };
        // Until this returns: a recording started at the same time waits until the
        // listening has its entry in the file list, which then becomes the recording's.
        let stops = mic_backend::stop_count();
        let turn = mic_backend::turn_to_start(state).await;
        if mic_backend::stop_count() != stops || MONITOR_TURNED_OFF.get() != turned_off {
            return;
        }
        tries += 1;
        if backend.is_open() || tries == 2 {
            break (backend, turn);
        }
        // A recording that ended meanwhile has closed the mic.
    };
    if state.recording_now_untracked() {
        // Record was pressed too, and was first.
        start.began();
        if !state.hearing_live_untracked() {
            listen_to_recording(state, true).await;
        }
        return;
    }
    // A second press while the mic opened has started it.
    if state.sound_in_untracked() {
        return;
    }

    state.log_debug(
        "info",
        format!("toggle_listen: backend={:?}, starting listen", backend),
    );
    // Listening is on at the call.
    start.began();
    do_start_listening(state, backend).await;
}

/// Opens the mic, unless it is open, and starts a recording.
pub(super) async fn record(state: &AppState, press: StartGate) {
    if state.recording_now_untracked() {
        return;
    }
    // If already listening, the mic is ready.
    if state.hearing_live_untracked() {
        if let Some(backend) = resolve_active_backend(state) {
            state.log_debug(
                "info",
                format!(
                    "toggle_record: already listening, starting immediate with {:?}",
                    backend
                ),
            );
            // A long press that was stopped before it began can leave its length.
            state.mic.preroll_samples().set(0);
            do_start_recording(state, backend, press).await;
            return;
        }
    }

    // Acquire mic (unified flow)
    let Some(backend) = acquire_mic(state, MicPendingAction::Record).await else {
        state.log_debug(
            "info",
            "toggle_record: acquire_mic returned None (chooser shown or failed)",
        );
        return;
    };
    state.log_debug("info", format!("toggle_record: starting with {backend:?}"));
    // As above. After the wait for the mic, because an earlier recording's save reads it.
    state.mic.preroll_samples().set(0);
    do_start_recording(state, backend, press).await;
}

/// Start recording with the given backend (mic already open).
///
/// `press` ends with this, whether or not the recording has started: the next press of
/// Record then stops the recording, or starts one.
pub(super) async fn do_start_recording(state: &AppState, backend: MicBackend, press: StartGate) {
    warn_if_te_for_live(state);
    let at_press = AtStop::now(*state);
    let stops = mic_backend::stop_count();

    let location = location::device_and_place(state).await;

    // Until this returns: a recording that is still being saved gets its file
    // in the list first, and a stop pressed meanwhile stops this recording.
    let turn = mic_backend::turn_to_start(state).await;
    if mic_backend::stop_count() != stops || press.is_over() {
        // Stopped or cancelled before it began.
        return;
    }
    if state.recording_now_untracked() {
        return;
    }
    if !backend.is_open() {
        // The browser's mics would record nothing, with no error.
        state.status.message().set(Some(
            "Recording didn't start: the microphone was closed. Press Record again.".into(),
        ));
        return;
    }
    // Set now, because the recording saved before this one has its own location.
    state.recording_meta.location().set(location);
    let has_listen_file = state.hearing_live_untracked() && state.live_entry_untracked().is_some();

    // Detect armed-doc reuse before any backend I/O so we can rename it to the
    // proper batcap_*.wav name BEFORE start_recording runs. The recovery
    // sidecar/.wav.part filename is built from the live entry
    // inside build_start_recording_args, so promoting after start_recording
    // would leave the recovery file with the armed "Live mic (HH:MM:SS)" name.
    let armed_idx = if !has_listen_file {
        // Fresh record (not converting an active listen): collapse stale empty
        // live placeholders and reuse the surviving one (armed doc or a stale
        // listen entry) instead of spawning a second recording file.
        let keep = state.live_index_untracked();
        prune_empty_live_placeholders(state, keep);
        state
            .live_index_untracked()
            .filter(|&idx| is_reusable_live_doc(state, idx))
    } else {
        None
    };
    // By its id: the entry moves in the list, or is closed, during the awaits
    // below.
    let armed_id = armed_idx.and_then(|idx| state.file_id_at(idx));
    if let Some(idx) = armed_idx {
        // Reset a stale listen entry's accumulated display state before turning
        // it into a recording (no-op for an already-armed doc).
        convert_listen_to_armed(state);
        promote_armed_to_recording(state, idx);
    }

    // A stopped recording's entry that still shows the live view keeps the
    // buffer until the recording has started. Nothing is added to the buffer
    // before `recording_on`, because no sound comes in until then.
    let clear_at_start = !has_listen_file && state.live_picture_kept();
    if !has_listen_file {
        // Fresh recording — clear buffer, tiles, and any stale pre-roll count
        if !clear_at_start {
            backend.clear_buffer();
        }
        crate::canvas::tile_cache::clear_all_caches();
        state.mic.preroll_samples().set(0);
        crate::live_state::set_hearing(state, false);
    } else {
        // Monitor→record: listening stays on during the await so the
        // processing loop doesn't exit (it stops when no sound comes in).
        // `live_state::recording_on` turns it off as the recording starts.
        crate::canvas::tile_cache::clear_all_caches();
        // Rename the listening file from its placeholder ("Live mic") to the
        // proper batcap_*.wav name BEFORE start_recording — the recovery
        // sidecar/.wav.part and the Android MediaStore entry are both built
        // from the live entry's current name. With the placeholder, the
        // MediaStore entry ends up `DISPLAY_NAME="Live mic"` against MIME
        // `audio/wav`, which Android either rejects or saves invisibly.
        let sr = state.mic.sample_rate().get_untracked();
        rename_listen_to_recording(state, sr);
    }

    match backend.start_recording(state).await {
        Ok(first_frame) => {
            if clear_at_start {
                backend.clear_buffer();
            }
            // Reset frequency display so the waterfall shows the full mic range.
            state.view.min_display_freq().set(None);
            state.view.max_display_freq().set(None);
            state.mic.samples_recorded().set(0);
            let origin = recording_origin(state, backend, has_listen_file, first_frame);
            // Recording on and listening off in one write: the loop goes on.
            // Play is off while recording (`off::start_playback`).
            crate::audio::playback::stop_any(state);
            // Unless Record was pressed again.
            let cancelled = !state.mic.starting_recording().get_untracked();
            let monitors = state.hearing_live_untracked() || monitor_starts(state);
            crate::live_state::recording_on(state, js_sys::Date::now(), origin);
            if cancelled && monitors {
                // Monitor then goes on, or starts, when the recording is saved.
                crate::live_state::set_hearing(state, true);
            }
            press.start.began();
            // Its entry changes with it, before any await: Stop can come during one.
            let sr = state.mic.sample_rate().get_untracked();

            let armed_now = armed_id.and_then(|id| state.file_idx_for_id(id));
            let file_idx = if has_listen_file {
                // Convert the existing listening file into a recording file.
                // Don't respawn the processing loop or recreate the waterfall —
                // the listen loop is already running on the same buffer and its
                // exit condition (`!recording && !listening`) is no longer true
                // because the recording is on.  Recreating the
                // waterfall would discard all accumulated columns and cause a
                // visible flash/glitch.
                convert_listen_to_recording(state, sr)
            } else if let Some(idx) = armed_now {
                // Armed doc was renamed before start_recording above; just
                // start the live processing loop on it.
                set_live_recording_zoom(state, sr);
                spawn_live_processing_loop(*state, idx, sr);
                spawn_smooth_scroll_animation(*state);
                Some(idx)
            } else {
                let idx = start_live_recording(state, sr);
                spawn_live_processing_loop(*state, idx, sr);
                spawn_smooth_scroll_animation(*state);
                Some(idx)
            };
            // Keep capturing if the app is backgrounded (Android foreground service).
            start_foreground_service(state, "recording").await;
            log::info!(
                "Recording started ({:?}, pre-roll={}, file_idx={:?})",
                backend,
                has_listen_file,
                file_idx
            );
            if cancelled {
                drop(turn);
                if mic_backend::stop_count() == stops && state.recording_now_untracked() {
                    do_stop_recording(state, backend, at_press).await;
                }
            }
        }
        Err(e) => {
            log::error!("start_recording failed: {}", e);
            state.status.message().set(Some(format!(
                "Failed to start recording: {}",
                crate::tauri_bridge::command_error_message(&e)
            )));
            // A shared-storage (Android MediaStore) entry + fd may have been
            // reserved before start failed; delete the orphaned pending row so
            // it doesn't linger as a 0-byte file. (The detached fd itself can
            // only be reclaimed by the OS — see SharedFdGuard for the native
            // stop-path leak fix.)
            if state.is_tauri {
                mic_backend::cancel_shared_entry(mic_backend::take_shared_uri(state)).await;
            }
            // If we were listening, clean up the orphaned listen file
            if has_listen_file {
                crate::live_state::set_hearing(state, false);
                cleanup_listen_file(state);
            }
            // If we promoted an armed doc to recording above, roll it back so
            // is_reusable_live_doc() recognizes it again on the next attempt.
            if let Some(idx) = armed_id.and_then(|id| state.file_idx_for_id(id)) {
                revert_recording_to_armed(state, idx);
            }
        }
    }
}

/// Opens the live file that has no sound yet, if there is one, ready for Monitor or
/// Record. False when there is none.
fn open_empty_live_doc(state: &AppState) -> bool {
    let Some(idx) = state
        .live_index_untracked()
        .filter(|&idx| is_reusable_live_doc(state, idx))
    else {
        return false;
    };
    convert_listen_to_armed(state); // no-op unless it's a stale listen entry
    crate::audio::live_recording::open_entry(state, idx);
    true
}

/// Open the mic and create an empty live document — but don't start listening
/// or recording. Lets the user adjust HFR mode/range/bandpass first, then
/// press Monitor or Record on the armed doc. If a non-empty live doc already
/// exists, this is a no-op (we don't want to discard in-progress audio).
///
/// Triggered from the file panel's "New live recording" button, with its `press`.
pub async fn arm_live_doc(state: &AppState, _press: NewLive) {
    // If we already have a live doc that's currently streaming, refuse — don't
    // step on an in-progress listen or recording session.
    if state.sound_in_untracked() {
        state.show_error_toast("Already listening or recording.");
        return;
    }

    // Collapse stale empty live placeholders; keep the current one (if any)
    // as the reuse candidate.
    let keep = state.live_index_untracked();
    prune_empty_live_placeholders(state, keep);
    // If a reusable live placeholder already exists, reset it to the idle
    // "armed" shape (a stale listen entry gets cleared) and navigate to it
    // instead of making a second one — pressing +New repeatedly is idempotent.
    if open_empty_live_doc(state) {
        return;
    }

    let mic_backend = match acquire_mic(state, MicPendingAction::Arm).await {
        Some(b) => b,
        None => {
            state.log_debug("info", "arm_live_doc: acquire_mic returned None");
            return;
        }
    };
    // Monitor or Record, pressed while the mic opened, has a live file of its own.
    if state.sound_in_untracked() || state.mic.starting_recording().get_untracked() {
        return;
    }
    // An earlier press that took longer than `NEW_LIVE_LIMIT_MS` has made the file.
    if open_empty_live_doc(state) {
        return;
    }
    let backend = mic_backend;
    state.log_debug(
        "info",
        format!("arm_live_doc: mic acquired ({:?})", backend),
    );

    // Reset DSP state and tile caches so the empty doc starts clean. A stopped
    // recording's entry that still shows the live view keeps the buffer: the
    // next Monitor or Record clears it.
    if !state.live_picture_kept() {
        backend.clear_buffer();
    }
    backend.clear_dsp_state();
    crate::canvas::tile_cache::clear_all_caches();

    // The mic's own rate, so the file shows the rate a recording will have
    // (a 44.1 kHz mic used to show 48 kHz here). 48 kHz only while the rate
    // is not known yet.
    let sr = match state.mic.sample_rate().get_untracked() {
        0 => 48_000,
        rate => rate,
    };
    let _ = start_live_armed(state, sr);
}

/// Runs the action that waited for the choice of a mic, after `first`. Its button shows
/// that it starts from now on, also during `first`.
pub(crate) async fn after_choice(
    state: &AppState,
    action: MicPendingAction,
    first: impl std::future::Future<Output = ()>,
) {
    let times = times_cancelled(action);
    let is_cancelled = move || times_cancelled(action) != times;
    match action {
        MicPendingAction::Listen => {
            let waits = StartUnderWay::new(state, action);
            first.await;
            if is_cancelled() {
                return;
            }
            // A new one, because a stop has hidden `waits`: the choice of another mic
            // during `first`, which is then the one that is opened.
            let start = StartUnderWay::new(state, action);
            drop(waits);
            listen(state, start).await;
        }
        MicPendingAction::Record => {
            let Some(mut press) = StartGate::engage(state) else {
                return first.await;
            };
            first.await;
            if is_cancelled() {
                return;
            }
            if press.is_over() {
                let Some(again) = StartGate::engage(state) else {
                    return;
                };
                press = again;
            }
            record(state, press).await;
        }
        MicPendingAction::Arm => {
            let press = NewLive::begin(state);
            first.await;
            if let Some(press) = press.filter(|_| !is_cancelled()) {
                arm_live_doc(state, press).await;
            }
        }
    }
}

/// Record menu, "Monitor only" during a recording: ends the recording and goes on
/// listening. `at_stop`: the menu's choice before "Monitor only".
pub(crate) async fn stop_recording_and_listen(state: &AppState, at_stop: AtStop) {
    // Listening goes on by itself then, unless the user turns it off during the save.
    if state.hearing_live_untracked() {
        if let Some(backend) = resolve_active_backend(state) {
            do_stop_recording(state, backend, at_stop).await;
        }
        return;
    }
    let start = StartUnderWay::new(state, MicPendingAction::Listen);
    let stops = mic_backend::stop_count();
    if state.recording_now_untracked() {
        if let Some(backend) = resolve_active_backend(state) {
            do_stop_recording(state, backend, at_stop).await;
        }
    }
    // The mic can have been stopped while the recording was saved.
    if !state.hearing_live_untracked() && mic_backend::stop_count() == stops {
        listen(state, start).await;
    }
}
