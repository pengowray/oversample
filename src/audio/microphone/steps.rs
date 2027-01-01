//! The steps of a start, from the press until its sound is on. Each wait here goes through
//! the start: `start.wait`, `start.turn`, or a function that gets the start. Any other wait
//! has a comment that begins with "No check" and gives the reason. A test in `starts.rs`
//! checks this.

use super::open::{self, NotOpen};
use super::recording::{do_stop_recording, recording_origin};
use super::service::start_foreground_service;
use super::starts::{is_starting_untracked, EndedBy, Start};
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
use std::future::Future;

/// Does what `start` was pressed for.
pub(super) async fn run(state: &AppState, start: Start) {
    match start.action() {
        MicPendingAction::Listen => listen(state, start).await,
        MicPendingAction::Record => record(state, start).await,
        MicPendingAction::Arm => arm(state, start).await,
    }
}

/// The mic for `start`, open. `None`: the start has ended, the user has to choose a mic
/// first, permission was denied, or the mic failed to open.
async fn acquire_mic(state: &AppState, start: &Start) -> Option<MicBackend> {
    // "Ask" only shows the mic chooser here, so it needs no turn. At the start of the
    // app and during a save, a turn can take seconds.
    let only_asks = state.mic.strategy().get_untracked() == MicStrategy::Ask
        && state.mic.acquisition_state().get_untracked() != MicAcquisitionState::Ready;
    // Until this returns: the mic does not close while it opens, and an earlier
    // close or save ends first.
    let _turn = if only_asks { None } else { Some(start.turn().await?) };
    if let Some(backend) = open::ready_mic(state) {
        let ready = !open::channels_changed(state, backend)
            || start.wait(open::reopen_for_channels(state, backend)).await?;
        return ready.then_some(backend);
    }
    let strategy = if only_asks {
        MicStrategy::Ask
    } else {
        state.mic.strategy().get_untracked()
    };
    if !start.wait(open::is_allowed(state, strategy)).await? {
        return None;
    }
    // Another mic, or none, was chosen in the Mic menu meanwhile.
    if state.mic.strategy().get_untracked() != strategy {
        return None;
    }
    match start.wait(open::open_chosen(state, strategy)).await? {
        Ok(backend) => Some(backend),
        Err(NotOpen::AskFirst) => {
            open::ask_which_mic(state, start.action());
            None
        }
        Err(NotOpen::No) => None,
    }
}

/// Opens the mic and starts listening.
async fn listen(state: &AppState, start: Start) {
    let mut tries = 0;
    let (backend, _turn) = loop {
        let Some(backend) = acquire_mic(state, &start).await else {
            state.log_debug(
                "info",
                "listen: acquire_mic returned None (cancelled, chooser shown or failed)",
            );
            return;
        };
        // Until this returns: a recording started at the same time waits until the
        // listening has its entry in the file list, which then becomes the recording's.
        let Some(turn) = start.turn().await else {
            return;
        };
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
            // No check: it is the last step.
            listen_to_recording(state, true).await;
        }
        return;
    }
    // A second press while the mic opened has started it.
    if state.sound_in_untracked() {
        return;
    }

    state.log_debug("info", format!("listen: starting with {backend:?}"));
    // Listening is on at the call.
    start.began();
    // No check: it is the last step.
    do_start_listening(state, backend).await;
}

/// Opens the mic, unless it is open, and starts a recording.
async fn record(state: &AppState, start: Start) {
    if state.recording_now_untracked() {
        return;
    }
    // If already listening, the mic is ready.
    let listening = resolve_active_backend(state).filter(|_| state.hearing_live_untracked());
    let backend = match listening {
        Some(backend) => backend,
        None => {
            let Some(backend) = acquire_mic(state, &start).await else {
                state.log_debug(
                    "info",
                    "record: acquire_mic returned None (cancelled, chooser shown or failed)",
                );
                return;
            };
            backend
        }
    };
    state.log_debug("info", format!("record: starting with {backend:?}"));
    // A long press that was stopped before it began can leave its length. After the wait
    // for the mic, because an earlier recording's save reads it.
    state.mic.preroll_samples().set(0);
    do_start_recording(state, backend, start).await;
}

/// Start recording with the given backend (mic already open).
///
/// `start` ends with this, whether or not the recording has started: the next press of
/// Record then stops the recording, or starts one.
pub(super) async fn do_start_recording(state: &AppState, backend: MicBackend, start: Start) {
    warn_if_te_for_live(state);
    let at_press = AtStop::now(*state);
    let Some(location) = start.wait(location::device_and_place(state)).await else {
        return;
    };

    // Until this returns: a recording that is still being saved gets its file
    // in the list first, and a stop pressed meanwhile stops this recording.
    let Some(turn) = start.turn().await else {
        return;
    };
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

    // No check: the native side records from now on, so its answer is used in any case.
    match backend.start_recording(state).await {
        Ok(first_frame) => {
            if clear_at_start {
                backend.clear_buffer();
            }
            // Reset frequency display so the waterfall shows the full mic range.
            state.view.min_display_freq().set(None);
            state.view.max_display_freq().set(None);
            state.mic.samples_recorded().set(0);
            // Monitor was turned off meanwhile: its entry is empty again, and its
            // processing loop has ended.
            let emptied = (has_listen_file && !state.hearing_live_untracked())
                .then(|| state.live_index_untracked())
                .flatten()
                .filter(|&idx| is_reusable_live_doc(state, idx));
            let has_listen_file = has_listen_file && emptied.is_none();
            let origin = recording_origin(state, backend, has_listen_file, first_frame);
            // Recording on and listening off in one write: the loop goes on.
            // Play is off while recording (`off::start_playback`).
            crate::audio::playback::stop_any(state);
            let ended_by = start.ended_by();
            // The user cancelled this recording alone, and did not press Record again.
            let cancelled = ended_by == Some(EndedBy::RecordCancelled)
                && !is_starting_untracked(state, MicPendingAction::Record);
            // `stopped` waits for its turn, and then saves this recording.
            let mic_stopped = matches!(
                ended_by,
                Some(EndedBy::MicStopped | EndedBy::AllCancelled)
            );
            let monitors = state.hearing_live_untracked()
                || is_starting_untracked(state, MicPendingAction::Listen);
            crate::live_state::recording_on(state, js_sys::Date::now(), origin);
            if cancelled && monitors {
                // Monitor then goes on, or starts, when the recording is saved.
                crate::live_state::set_hearing(state, true);
            }
            start.began();
            // Its entry changes with it, before any await: Stop can come during one.
            let sr = state.mic.sample_rate().get_untracked();

            if let Some(idx) = emptied {
                promote_armed_to_recording(state, idx);
            }
            let armed_now = emptied.or_else(|| armed_id.and_then(|id| state.file_idx_for_id(id)));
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
            log::info!(
                "Recording started ({:?}, pre-roll={}, file_idx={:?})",
                backend,
                has_listen_file,
                file_idx
            );
            // A stop needs the turn, and what follows can take long.
            drop(turn);
            if mic_stopped {
                return;
            }
            if cancelled {
                // No check: it is the last step. Before the wait below, so that the user
                // never sees this recording: a second press of Stop is for Monitor.
                do_stop_recording(state, backend, at_press).await;
                return;
            }
            // Keep capturing if the app is backgrounded (Android foreground service).
            // No check: the recording is on.
            start_foreground_service(state, "recording").await;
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
                // No check: what failed is cleared up in any case.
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

/// Opens the mic and makes an empty live file, ready for Monitor or Record. A live file
/// without sound that is there already is opened instead.
async fn arm(state: &AppState, start: Start) {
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

    let Some(backend) = acquire_mic(state, &start).await else {
        state.log_debug("info", "arm_live_doc: acquire_mic returned None");
        return;
    };
    // Monitor or Record, pressed while the mic opened, has a live file of its own.
    if state.sound_in_untracked() || is_starting_untracked(state, MicPendingAction::Record) {
        return;
    }
    // An earlier press that took longer than `NEW_LIVE_LIMIT_MS` has made the file.
    if open_empty_live_doc(state) {
        return;
    }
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
    first: impl Future<Output = ()>,
) {
    let Some(start) = Start::after_choice(state, action) else {
        // No check: there is no start. An earlier press is starting.
        return first.await;
    };
    if start.wait(first).await.is_none() {
        return;
    }
    start.choice_is_over();
    run(state, start).await;
}

/// Record menu, "Monitor only" during a recording: ends the recording and goes on
/// listening. `at_stop`: the menu's choice before "Monitor only".
pub(crate) async fn stop_recording_and_listen(state: &AppState, at_stop: AtStop) {
    // Listening goes on by itself then, unless the user turns it off during the save.
    if state.hearing_live_untracked() {
        if let Some(backend) = resolve_active_backend(state) {
            // No check: there is no start.
            do_stop_recording(state, backend, at_stop).await;
        }
        return;
    }
    let Some(start) = Start::press(state, MicPendingAction::Listen) else {
        return;
    };
    if state.recording_now_untracked() {
        if let Some(backend) = resolve_active_backend(state) {
            // The mic can be stopped while the recording is saved.
            if start.wait(do_stop_recording(state, backend, at_stop)).await.is_none() {
                return;
            }
        }
    }
    if !state.hearing_live_untracked() {
        listen(state, start).await;
    }
}
