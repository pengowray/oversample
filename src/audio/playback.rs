use crate::after_mode::AfterMode;
use crate::annotations::{AnnotationId, AnnotationKind, AnnotationSet, PlaySetting};
use crate::audio::source::{AudioSource, TimelineAudioSource, TimelineClip};
use crate::audio::streaming_playback::{self, PlaybackParams};
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState, GainMode, PlaybackMode, PlayingItem, Selection};
use crate::viewport;
use leptos::prelude::*;
use std::cell::RefCell;
use std::sync::Arc;

thread_local! {
    static PLAYHEAD_HANDLE: RefCell<Option<i32>> = const { RefCell::new(None) };
    static REPLAY_TIMER: RefCell<Option<i32>> = const { RefCell::new(None) };
    /// `LoadedFile.id` of the file the newest audio stream reads from.
    /// `None` for a timeline, or before anything has played.
    static STREAM_FILE_ID: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// `LoadedFile.id` of each file the newest timeline stream reads from, in
    /// timeline order. Empty when the newest stream is not a timeline.
    static STREAM_TIMELINE_FILE_IDS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// What the newest audio stream plays, for the e2e hook.
    static STREAM_INFO: RefCell<Option<StreamInfo>> = const { RefCell::new(None) };
}

/// What the newest audio stream was started with (it may have finished
/// since): its time range and the mode and main setting it plays with. For
/// the e2e hook, which checks that a play button plays its own range and
/// setting.
#[derive(Clone, Debug)]
pub struct StreamInfo {
    pub start_secs: f64,
    pub end_secs: f64,
    pub mode: PlaybackMode,
    pub het_freq: f64,
    pub te_factor: f64,
    /// The time expansion applied: TE's own, or the one added to the mode.
    pub time_factor: f64,
    pub ps_factor: f64,
    /// The pitch shift applied: PS's own, or the one added to the mode.
    pub pitch: f64,
    pub ps_offset_hz: f64,
    pub zc_factor: f64,
    /// The band a selection's frequency range limits playback to, when it does.
    pub band: Option<(f64, f64)>,
}

pub fn stream_info() -> Option<StreamInfo> {
    STREAM_INFO.with(|c| c.borrow().clone())
}

fn note_stream_info(params: &PlaybackParams, sample_rate: u32, start: usize, end: usize) {
    let sr = sample_rate.max(1) as f64;
    let band = streaming_playback::selection_freq_band(
        params.sel_freq_low,
        params.sel_freq_high,
        params.has_selection,
        sr / 2.0,
    );
    STREAM_INFO.with(|c| {
        *c.borrow_mut() = Some(StreamInfo {
            start_secs: start as f64 / sr,
            end_secs: end as f64 / sr,
            mode: params.mode,
            het_freq: params.het_freq,
            te_factor: params.te_factor,
            time_factor: params.time_factor(),
            ps_factor: params.ps_factor.signed(),
            pitch: params.pitch().signed(),
            ps_offset_hz: params.ps_offset_hz,
            zc_factor: params.zc_factor,
            band,
        })
    });
}

/// `LoadedFile.id` of the file the newest audio stream was started on (it may
/// have finished since). For the e2e hook: after a switch between a recording
/// and its denoised copy during playback, this shows which of the two is heard.
pub fn stream_file_id() -> Option<u64> {
    STREAM_FILE_ID.with(|c| c.get())
}

/// `LoadedFile.id` of each file the newest timeline stream was built from (it
/// may have finished since). For the e2e hook: after the timeline's channel is
/// switched during playback, this shows which channel's files are heard.
pub fn stream_timeline_file_ids() -> Vec<u64> {
    STREAM_TIMELINE_FILE_IDS.with(|c| c.borrow().clone())
}

/// Record which file or timeline files the stream about to start reads from.
fn note_stream_source(target: &PlaybackTarget) {
    STREAM_FILE_ID.with(|c| c.set(target.file_id));
    STREAM_TIMELINE_FILE_IDS.with(|c| c.borrow_mut().clone_from(&target.timeline_file_ids));
}

struct PlaybackTarget {
    source: Arc<dyn AudioSource>,
    sample_rate: u32,
    duration_secs: f64,
    /// The file the source belongs to. `None` for a timeline.
    file_id: Option<u64>,
    /// The files a timeline's source reads from, in timeline order. Empty for
    /// a single file.
    timeline_file_ids: Vec<u64>,
}

fn timeline_selection(state: &AppState) -> Option<Selection> {
    state.interaction.selection().get_untracked()
}

fn playback_target(state: &AppState) -> Option<PlaybackTarget> {
    let files = state.library.files().get_untracked();

    if let Some(timeline) = state.timeline.active().get_untracked() {
        let mut segments = Vec::with_capacity(timeline.segments.len());
        let mut timeline_file_ids = Vec::with_capacity(timeline.segments.len());

        // One row can be chosen to play alone. The other rows stay silent,
        // and the chosen row plays at its full level.
        let only_row = state
            .timeline
            .only_row()
            .get_untracked()
            .filter(|&row| row < timeline.row_count && timeline.row_count > 1);
        for seg in &timeline.segments {
            if only_row.is_some_and(|row| row != seg.row) {
                continue;
            }
            let file = files.get(seg.file_index)?;
            timeline_file_ids.push(file.id);
            segments.push(TimelineClip {
                source: file.audio.source.clone(),
                // The rate the file is read at, which a time-expansion
                // correction changes. The source keeps the stored rate.
                sample_rate: file.audio.sample_rate,
                start_secs: seg.timeline_offset_secs,
                duration_secs: seg.duration_secs,
                row: seg.row,
            });
        }

        // Clips with a lower sample rate are resampled to the highest one,
        // and rows of clips that overlap in time are averaged.
        let source = TimelineAudioSource::at_highest_rate(segments, timeline.total_duration_secs)?;
        let sr = source.sample_rate();
        return Some(PlaybackTarget {
            source,
            sample_rate: sr,
            duration_secs: timeline.total_duration_secs,
            file_id: None,
            timeline_file_ids,
        });
    }

    let idx = state.library.current_index().get_untracked()?;
    let file = files.get(idx)?;
    Some(PlaybackTarget {
        source: file.audio.source.clone(),
        sample_rate: file.audio.sample_rate,
        duration_secs: file.audio.duration_secs,
        file_id: Some(file.id),
        timeline_file_ids: Vec::new(),
    })
}

/// Resolve the effective selection for playback, checking the focused
/// selection (transient drag or annotations) based on `active_focus`.
pub fn effective_selection(state: &AppState) -> Option<Selection> {
    let focus = state.interaction.active_focus().get_untracked();

    // 1. Transient selection — only when it has focus
    if focus == Some(ActiveFocus::TransientSelection) {
        if let Some(sel) = state.interaction.selection().get_untracked() {
            return Some(sel);
        }
    }

    if state.timeline.active().get_untracked().is_some() {
        return None;
    }

    // 2. Selected annotations — only when annotations have focus
    if focus != Some(ActiveFocus::Annotations) {
        return None;
    }
    let ids = state.annotations.selected_ids().get_untracked();
    if ids.is_empty() {
        return None;
    }
    let id = state.current_file_id()?;
    state
        .annotations
        .store()
        .with_untracked(|store| selection_of(store.get(id)?, &ids))
}

/// The selection covering the selected annotations' regions in `set`: their
/// time span, and their frequency band when every one of them has one.
fn selection_of(set: &AnnotationSet, ids: &[AnnotationId]) -> Option<Selection> {
    let mut time_start = f64::MAX;
    let mut time_end = f64::MIN;
    let mut all_have_freq = true;
    let mut freq_lo = f64::MAX;
    let mut freq_hi = f64::MIN;
    let mut count = 0usize;

    for ann in &set.annotations {
        if !ids.contains(&ann.id) {
            continue;
        }
        if let AnnotationKind::Region(ref r) = ann.kind {
            time_start = time_start.min(r.time_start);
            time_end = time_end.max(r.time_end);
            match (r.freq_low, r.freq_high) {
                (Some(lo), Some(hi)) => {
                    freq_lo = freq_lo.min(lo);
                    freq_hi = freq_hi.max(hi);
                }
                _ => {
                    all_have_freq = false;
                }
            }
            count += 1;
        }
    }

    if count == 0 || time_end <= time_start {
        return None;
    }

    Some(Selection {
        time_start,
        time_end,
        freq_low: if all_have_freq { Some(freq_lo) } else { None },
        freq_high: if all_have_freq { Some(freq_hi) } else { None },
    })
}

/// Where the Play button would start in the current file, in seconds, by the
/// same rules as the button and its start setting (Auto, All, Here, Sel):
/// see [`play_from_start_setting`] and [`play`], which plays
/// from "here" when the selection is off screen. `None` with no file, or
/// while a timeline is open. Not reactive, and reads no whole file list, so
/// it can be polled.
pub fn play_start_time(state: &AppState) -> Option<f64> {
    use crate::state::PlayStartMode;
    if state.timeline.active().get_untracked().is_some() {
        return None;
    }
    let idx = state.library.current_index().get_untracked()?;
    let (duration, time_res) = state.library.files().with_untracked(|f| {
        f.get(idx)
            .map(|f| (f.audio.duration_secs, f.spectrogram.time_resolution))
    })?;
    let scroll = state.view.scroll_offset().get_untracked();
    let visible = viewport::visible_time(
        state.viewmode.spectrogram_canvas_width().get_untracked(),
        state.view.zoom_level().get_untracked(),
        time_res,
    );
    // As `current_play_from_here_time` and `is_selection_in_viewport`.
    let here = || {
        if visible <= 0.0 {
            state.playback.from_here_time().get_untracked()
        } else {
            untrack(|| state.play_mark_time(scroll, visible))
        }
    };
    let mode = state.playback.start_mode().get_untracked();
    let selection = match mode {
        PlayStartMode::Selected | PlayStartMode::Auto => effective_selection(state).map(|s| {
            let on_screen =
                visible <= 0.0 || (s.time_start < scroll + visible && s.time_end > scroll);
            (s.time_start, on_screen)
        }),
        _ => None,
    };
    let t = resolve_play_start(mode, selection, scroll, here);
    Some(t.clamp(0.0, duration.max(0.0)))
}

/// The rule behind [`play_start_time`]. `selection` is the selection's start
/// and whether any of it is on screen; `here` is the "here" line's time.
pub fn resolve_play_start(
    mode: crate::state::PlayStartMode,
    selection: Option<(f64, bool)>,
    scroll: f64,
    here: impl FnOnce() -> f64,
) -> f64 {
    use crate::state::PlayStartMode;
    match (mode, selection) {
        (PlayStartMode::All, _) => 0.0,
        (PlayStartMode::FromHere, _) => here(),
        (PlayStartMode::Selected | PlayStartMode::Auto, Some((start, true))) => start,
        // `play` plays from "here" when the selection is off screen.
        (PlayStartMode::Selected, Some((_, false))) => here(),
        (PlayStartMode::Selected, None) => 0.0,
        (PlayStartMode::Auto, _) if scroll <= 0.0 => 0.0,
        (PlayStartMode::Auto, _) => here(),
    }
}

#[cfg(test)]
mod play_start_tests {
    use super::resolve_play_start;
    use crate::state::PlayStartMode::*;

    const HERE: f64 = 42.0;

    #[test]
    fn all_starts_at_zero() {
        assert_eq!(
            resolve_play_start(All, Some((5.0, true)), 30.0, || HERE),
            0.0
        );
    }

    #[test]
    fn here_ignores_the_selection() {
        assert_eq!(
            resolve_play_start(FromHere, Some((5.0, true)), 30.0, || HERE),
            HERE
        );
    }

    #[test]
    fn selected_uses_the_selection_on_screen() {
        assert_eq!(
            resolve_play_start(Selected, Some((5.0, true)), 30.0, || HERE),
            5.0
        );
        assert_eq!(
            resolve_play_start(Selected, Some((5.0, false)), 30.0, || HERE),
            HERE
        );
        assert_eq!(resolve_play_start(Selected, None, 30.0, || HERE), 0.0);
    }

    #[test]
    fn auto_prefers_selection_then_start_then_here() {
        assert_eq!(
            resolve_play_start(Auto, Some((5.0, true)), 30.0, || HERE),
            5.0
        );
        assert_eq!(
            resolve_play_start(Auto, Some((5.0, false)), 0.0, || HERE),
            0.0
        );
        assert_eq!(
            resolve_play_start(Auto, Some((5.0, false)), 30.0, || HERE),
            HERE
        );
        assert_eq!(resolve_play_start(Auto, None, 0.0, || HERE), 0.0);
        assert_eq!(resolve_play_start(Auto, None, 30.0, || HERE), HERE);
    }
}

fn cancel_replay_timer() {
    REPLAY_TIMER.with(|t| {
        if let Some(handle) = t.borrow_mut().take() {
            web_sys::window().unwrap().clear_timeout_with_handle(handle);
        }
    });
}

/// Check whether the current playhead position is within the visible viewport.
fn is_playhead_visible(state: &AppState) -> bool {
    let playhead = state.playback.playhead_time().get_untracked();
    let scroll = state.view.scroll_offset().get_untracked();
    let zoom = state.view.zoom_level().get_untracked();
    let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
    let time_res = state
        .library
        .current_index()
        .get_untracked()
        .and_then(|i| state.library.files().get_untracked().get(i).cloned())
        .map(|f| f.spectrogram.time_resolution)
        .unwrap_or(1.0);
    let visible = viewport::visible_time(canvas_w, zoom, time_res);
    let rel = playhead - scroll;
    rel >= 0.0 && rel <= visible
}

/// Check whether any part of a selection overlaps the visible viewport.
pub fn is_selection_in_viewport(state: &AppState, sel: &Selection) -> bool {
    let scroll = state.view.scroll_offset().get_untracked();
    let zoom = state.view.zoom_level().get_untracked();
    let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
    let time_res = state
        .library
        .current_index()
        .get_untracked()
        .and_then(|i| state.library.files().get_untracked().get(i).cloned())
        .map(|f| f.spectrogram.time_resolution)
        .unwrap_or(1.0);
    let visible = viewport::visible_time(canvas_w, zoom, time_res);
    if visible <= 0.0 {
        return true; // can't determine viewport, assume visible
    }
    let vp_end = scroll + visible;
    sel.time_start < vp_end && sel.time_end > scroll
}

pub fn stop(state: &AppState) {
    let was_playing = state.playback.is_playing().get_untracked();
    release_held_auto_gain(state);
    cancel_replay_timer();
    cancel_playhead();
    streaming_playback::stop_stream();
    state.playback.is_buffering().set(false);
    if was_playing {
        if state.view.user_panned_during_playback().get_untracked() && !is_playhead_visible(state) {
            // User scrolled the playhead off-screen — don't snap back.
            // The pre-play position was pushed to nav history when playback
            // started, so the back button can still return there.
        } else {
            // Playhead is still on-screen (or user didn't pan) — snap back.
            state
                .view
                .scroll_offset()
                .set(state.view.pre_play_scroll().get_untracked());
        }
    }
    state.playback.is_playing().set(false);
    state.playback.active_selection().set(None);
    state.playback.item().set(None);
}

/// Why Play can't start a recording or timeline now. A play control whose
/// sound is playing can always stop it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayOff {
    /// No recording or timeline is open.
    NoRecording,
    /// Listening live: one sound at a time.
    Listening,
}

/// Why Play is off now, or None when it can start. Every play control and
/// Space use this. Tracks which recording and timeline are open, and
/// listening.
pub fn play_off(state: &AppState) -> Option<PlayOff> {
    if state.no_recording_open() {
        Some(PlayOff::NoRecording)
    } else if crate::heard_map::hearing_live(*state) {
        Some(PlayOff::Listening)
    } else {
        None
    }
}

/// Whether Play can start now, without tracking: `play_off` is None.
pub fn can_play_untracked(state: &AppState) -> bool {
    untrack(|| play_off(state)).is_none()
}

/// Start where the Play button's start setting says: All, Here, Sel, or Auto
/// (the selection when it is in view, else the start or "here"). Does nothing
/// while Play is off.
pub fn play_from_start_setting(state: &AppState) {
    use crate::state::PlayStartMode;
    if !can_play_untracked(state) {
        return;
    }
    match state.playback.start_mode().get_untracked() {
        PlayStartMode::All => play_from_start(state),
        PlayStartMode::FromHere => play_from_here(state),
        PlayStartMode::Selected => {
            if effective_selection(state).is_some() {
                play(state);
            } else {
                play_from_start(state);
            }
        }
        PlayStartMode::Auto => {
            if let Some(sel) = effective_selection(state) {
                if is_selection_in_viewport(state, &sel) {
                    play(state);
                } else if state.view.scroll_offset().get_untracked() <= 0.0 {
                    play_from_start(state);
                } else {
                    play_from_here(state);
                }
            } else if state.view.scroll_offset().get_untracked() <= 0.0 {
                play_from_start(state);
            } else {
                play_from_here(state);
            }
        }
    }
}

/// Play / Stop, as the Play button and Space do: stop what is playing, else
/// start by the start setting when Play is not off.
pub fn toggle_play(state: &AppState) {
    if state.playback.is_playing().get_untracked() {
        stop(state);
    } else {
        play_from_start_setting(state);
    }
}

/// Continue playback from the current playhead position with fresh parameters.
/// Used for live parameter switching — mode, gain, filter, etc.
pub fn replay_live(state: &AppState) {
    if !state.playback.is_playing().get_untracked() {
        return;
    }

    let current_time = state.playback.playhead_time().get_untracked();
    cancel_playhead();
    streaming_playback::stop_stream();

    let Some(target) = playback_target(state) else {
        return;
    };

    let selection = state.playback.active_selection().get_untracked();
    let sr = target.sample_rate;
    let total = target.source.total_samples() as usize;
    let sel_end = selection
        .map(|s| s.time_end)
        .unwrap_or(target.duration_secs);
    let start_sample = ((current_time * sr as f64) as usize).min(total);
    let end_sample = ((sel_end * sr as f64) as usize).min(total);

    if end_sample <= start_sample {
        release_held_auto_gain(state);
        state.playback.is_playing().set(false);
        return;
    }

    // A play button's own setting stays in use when the app's settings change.
    let setting = state
        .playback
        .item()
        .get_untracked()
        .and_then(|item| item.setting);
    let params = snapshot_params_with(state, selection, sr, setting);
    let remaining_duration = (end_sample - start_sample) as f64 / sr as f64;
    let playback_speed = playback_speed(&params, sr);
    let channel_view = state.viewmode.channel_view().get_untracked();

    // Play to real EOF when there's no bounded selection and the length is still
    // an estimate (streaming MP3/OGG mid-decode) — see lows #8/#12.
    let play_to_eof = selection.is_none() && target.source.length_is_estimated();
    note_stream_source(&target);
    note_stream_info(&params, sr, start_sample, end_sample);
    let Some(_) = streaming_playback::start_stream(
        target.source,
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
        play_to_eof,
    ) else {
        release_held_auto_gain(state);
        state.playback.is_playing().set(false);
        return;
    };

    start_playhead(
        *state,
        current_time,
        remaining_duration,
        playback_speed,
        play_to_eof,
    );
}

/// For a whole-file peak of file `file` that arrives while it plays with
/// Auto (Peak) gain. Gain only comes down during playback: a lower gain is
/// applied to the playing stream smoothly, without restarting it. A higher
/// gain is held back (`gain.held_auto_db`) so the stream keeps the gain it
/// has, and the gain shown stays the gain heard; the next play uses the
/// higher gain.
pub fn whole_file_peak_changed(state: &AppState, file: u64) {
    if !state.playback.is_playing().get_untracked()
        || state.gain.mode().get_untracked() != GainMode::AutoPeak
    {
        return;
    }
    // What the stream applies now: its chunks' gain and the change since.
    let Some((base_db, trim_db, _)) = streaming_playback::stream_auto_gain() else {
        return;
    };
    let playing_db = base_db + trim_db;
    // The gain the new peak gives, without an earlier hold.
    if state
        .gain
        .held_auto_db()
        .get_untracked()
        .is_some_and(|(id, _)| id == file)
    {
        state.gain.held_auto_db().set(None);
    }
    let auto_db = state.compute_auto_gain_untracked();
    if auto_db > playing_db + 0.01 {
        state.gain.held_auto_db().set(Some((file, playing_db)));
        log::info!(
            "Auto gain kept at {playing_db:+.1} dB while playing; {auto_db:+.1} dB from the next play"
        );
    } else if streaming_playback::retarget_auto_gain(auto_db) {
        log::info!("Auto gain lowered while playing: now {auto_db:+.1} dB");
    }
}

/// Playback has ended: Auto gain held back while playing applies from now.
fn release_held_auto_gain(state: &AppState) {
    if state.gain.held_auto_db().get_untracked().is_some() {
        state.gain.held_auto_db().set(None);
    }
}

/// Debounced version of `replay_live()`. Coalesces rapid signal changes
/// (e.g., HFR toggle setting multiple signals, or slider dragging) into
/// a single restart ~80ms after the last change.
pub fn schedule_replay_live(state: &AppState) {
    use wasm_bindgen::prelude::*;
    let state = *state;
    cancel_replay_timer();
    let cb = wasm_bindgen::closure::Closure::once(move || {
        replay_live(&state);
    });
    let handle = web_sys::window()
        .unwrap()
        .set_timeout_with_callback_and_timeout_and_arguments_0(cb.as_ref().unchecked_ref(), 80)
        .unwrap_or(0);
    cb.forget();
    REPLAY_TIMER.with(|t| {
        *t.borrow_mut() = Some(handle);
    });
}

/// Play from the very start of the current file (ignores selection).
pub fn play_from_start(state: &AppState) {
    let pre = state.view.scroll_offset().get_untracked();
    stop(state);
    state.view.pre_play_scroll().set(pre);
    // Use play_from_time_inner directly to avoid double-stop (play() calls stop() again,
    // which would restore scroll_offset to pre_play_scroll, undoing our scroll_offset=0).
    play_from_time_inner(state, 0.0, None);
}

/// Play from the current "here" time (play_from_here_time signal).
pub fn play_from_here(state: &AppState) {
    let pre = state.view.scroll_offset().get_untracked();
    let start_secs = current_play_from_here_time(state);
    stop(state);
    state.view.pre_play_scroll().set(pre);
    // Ignore selection for end time — "play from here" should always play to end of file.
    // If the user has a selection and the "here" marker is past the selection end,
    // this previously caused silent failure.
    play_from_time_inner(state, start_secs, None);
}

fn current_play_from_here_time(state: &AppState) -> f64 {
    let Some(target) = playback_target(state) else {
        return state.playback.from_here_time().get_untracked();
    };

    let canvas_width = state.viewmode.spectrogram_canvas_width().get_untracked();
    let zoom = state.view.zoom_level().get_untracked();
    let scroll = state.view.scroll_offset().get_untracked();
    let time_res = if let Some(ref tl) = state.timeline.active().get_untracked() {
        let files = state.library.files().get_untracked();
        tl.primary_segment()
            .and_then(|s| files.get(s.file_index))
            .map(|f| f.spectrogram.time_resolution)
            .unwrap_or(1.0)
    } else {
        let files = state.library.files().get_untracked();
        let idx = state.library.current_index().get_untracked();
        idx.and_then(|i| files.get(i))
            .map(|f| f.spectrogram.time_resolution)
            .unwrap_or(1.0)
    };
    let visible_time = viewport::visible_time(canvas_width, zoom, time_res);

    if visible_time <= 0.0 {
        state.playback.from_here_time().get_untracked()
    } else {
        untrack(|| state.play_mark_time(scroll, visible_time)).clamp(0.0, target.duration_secs)
    }
}

/// Play from a specific time offset in the current file.
/// Uses the current selection (if any) for end time.
pub fn play_from_time(state: &AppState, start_secs: f64) {
    let selection = state.interaction.selection().get_untracked();
    play_from_time_inner(state, start_secs, selection);
}

/// Inner implementation: play from `start_secs` to `sel_end` (or end of file).
fn play_from_time_inner(state: &AppState, start_secs: f64, selection: Option<Selection>) {
    if !can_play_untracked(state) {
        return;
    }
    state.playback.item().set(None);
    let Some(target) = playback_target(state) else {
        return;
    };

    let sr = target.sample_rate;
    let total = target.source.total_samples() as usize;
    let end_secs = selection
        .map(|s| s.time_end)
        .unwrap_or(target.duration_secs);
    let start_secs = start_secs.max(0.0).min(end_secs);
    let start_sample = (start_secs * sr as f64) as usize;
    let end_sample = ((end_secs * sr as f64) as usize).min(total);
    if end_sample <= start_sample {
        web_sys::console::warn_1(
            &format!(
            "Playback: nothing to play (start={start_secs:.3}s, end={end_secs:.3}s, total={total})"
        )
            .into(),
        );
        return;
    }

    let params = snapshot_params(state, selection, sr);
    let playback_speed = playback_speed(&params, sr);
    let channel_view = state.viewmode.channel_view().get_untracked();

    // Play to real EOF when there's no bounded selection and the length is still
    // an estimate (streaming MP3/OGG mid-decode) — see lows #8/#12.
    let play_to_eof = selection.is_none() && target.source.length_is_estimated();
    note_stream_source(&target);
    note_stream_info(&params, sr, start_sample, end_sample);
    let Some(_) = streaming_playback::start_stream(
        target.source,
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
        play_to_eof,
    ) else {
        web_sys::console::warn_1(&"Playback failed: could not start audio stream".into());
        return;
    };

    let play_duration = (end_sample - start_sample) as f64 / sr as f64;

    state.playback.active_selection().set(selection);
    state.playback.is_playing().set(true);
    state.playback.playhead_time().set(start_secs);
    start_playhead(
        *state,
        start_secs,
        play_duration,
        playback_speed,
        play_to_eof,
    );
}

pub fn play(state: &AppState) {
    stop(state);

    let Some(target) = playback_target(state) else {
        return;
    };

    let selection = if state.timeline.active().get_untracked().is_some() {
        timeline_selection(state)
    } else {
        let sel = effective_selection(state);
        // If the selection is entirely off-screen, ignore it and play from "here"
        if let Some(ref s) = sel {
            if !is_selection_in_viewport(state, s) {
                play_from_here(state);
                return;
            }
        }
        sel
    };
    start_range(state, target, selection, None);
}

/// Play just `selection` (its time range, and its frequency range where the
/// mode can use one), then stop: the play button beside a selection's or
/// annotation's "..." button. `item.setting`, when set, is used instead of the
/// app's playback mode and its main setting.
pub fn play_item(state: &AppState, selection: Selection, item: PlayingItem) {
    stop(state);
    let Some(target) = playback_target(state) else {
        return;
    };
    let setting = item.setting;
    if start_range(state, target, Some(selection), setting) {
        state.playback.item().set(Some(item));
    }
}

/// Start playing `selection`, or the whole of `target` without one. False
/// when nothing started.
fn start_range(
    state: &AppState,
    target: PlaybackTarget,
    selection: Option<Selection>,
    setting: Option<PlaySetting>,
) -> bool {
    if !can_play_untracked(state) {
        return false;
    }
    let sr = target.sample_rate;

    let (start_sample, end_sample) =
        extract_selection_range(sr, target.source.total_samples() as usize, selection);
    if end_sample <= start_sample {
        return false;
    }

    let params = snapshot_params_with(state, selection, sr, setting);
    let playback_speed = playback_speed(&params, sr);
    let play_start_time = selection.map(|s| s.time_start).unwrap_or(0.0);
    let play_duration = (end_sample - start_sample) as f64 / sr as f64;
    let channel_view = state.viewmode.channel_view().get_untracked();

    // Play to real EOF when there's no bounded selection and the length is still
    // an estimate (streaming MP3/OGG mid-decode) — see lows #8/#12.
    let play_to_eof = selection.is_none() && target.source.length_is_estimated();
    note_stream_source(&target);
    note_stream_info(&params, sr, start_sample, end_sample);
    let Some(_) = streaming_playback::start_stream(
        target.source,
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
        play_to_eof,
    ) else {
        return false;
    };

    state.push_nav(); // save pre-play position so the back button can return here
    state
        .view
        .pre_play_scroll()
        .set(state.view.scroll_offset().get_untracked());
    state.view.user_panned_during_playback().set(false);
    state.playback.active_selection().set(selection);
    state.playback.is_playing().set(true);
    state.playback.playhead_time().set(play_start_time);
    start_playhead(
        *state,
        play_start_time,
        play_duration,
        playback_speed,
        play_to_eof,
    );
    true
}

/// How fast the playhead moves: slower with time expansion, at the speed
/// playback really runs at, which the output rate limits.
fn playback_speed(params: &PlaybackParams, sample_rate: u32) -> f64 {
    streaming_playback::te_playback_speed(sample_rate, params.time_factor())
}

/// Returns (start_sample, end_sample) for the current selection or full file.
fn extract_selection_range(
    sample_rate: u32,
    total: usize,
    selection: Option<Selection>,
) -> (usize, usize) {
    let sr = sample_rate;
    if let Some(sel) = selection {
        let start = ((sel.time_start * sr as f64) as usize).min(total);
        let end = ((sel.time_end * sr as f64) as usize).min(total);
        if end > start {
            return (start, end);
        }
    }
    (0, total)
}

/// Build a PlaybackParams snapshot from current AppState.
pub(crate) fn snapshot_params(
    state: &AppState,
    selection: Option<Selection>,
    sample_rate: u32,
) -> PlaybackParams {
    snapshot_params_with(state, selection, sample_rate, None)
}

/// [`snapshot_params`] with an annotation's own play setting in place of the
/// app's mode and its main setting. Gain is the app's: Auto gain's peak is
/// measured with the app's mode.
fn snapshot_params_with(
    state: &AppState,
    selection: Option<Selection>,
    sample_rate: u32,
    setting: Option<PlaySetting>,
) -> PlaybackParams {
    let mut params = snapshot_dsp_params_with(state, selection, sample_rate, setting);
    params.gain_db = state.gain.db().get_untracked();
    params.gain_mode = state.gain.mode().get_untracked();
    params.auto_peak_gain_db = if params.gain_mode == GainMode::AutoPeak {
        state.compute_auto_gain()
    } else {
        0.0
    };
    params.live_gain_db = state.gain.live_db().get_untracked();
    params
}

/// The playback parameters with every gain stage off: what the filters and
/// playback mode do to the audio. The processed peak is measured with these
/// (computing the gain here would ask for that peak again).
pub(crate) fn snapshot_dsp_params(
    state: &AppState,
    selection: Option<Selection>,
    sample_rate: u32,
) -> PlaybackParams {
    snapshot_dsp_params_with(state, selection, sample_rate, None)
}

fn snapshot_dsp_params_with(
    state: &AppState,
    selection: Option<Selection>,
    sample_rate: u32,
    setting: Option<PlaySetting>,
) -> PlaybackParams {
    let t = state.transform;
    let mode = state.playback.mode().get_untracked();
    let ps_factor = t.ps_factor().get_untracked();
    // The selection's band, which tunes HET to its centre.
    let band = (
        selection.and_then(|s| s.freq_low).unwrap_or(0.0),
        selection
            .and_then(|s| s.freq_high)
            .unwrap_or(sample_rate as f64 / 2.0),
    );
    let mut params = PlaybackParams {
        mode,
        het_freq: t.het_frequency().get_untracked(),
        het_cutoff: t.het_cutoff().get_untracked(),
        het_comb_count: t.het_comb_count().get_untracked().max(1),
        het_comb_spacing: t.het_comb_spacing().get_untracked(),
        ssb_comb_band: crate::audio::streaming_playback::ssb_comb_band(
            t.het_ssb_comb().get_untracked(),
            state.filter.band_ff_freq_lo().get_untracked(),
            state.filter.band_ff_freq_hi().get_untracked(),
        ),
        het_comb: t.het_comb().get_untracked(),
        te_factor: t.te_factor().get_untracked(),
        ps_factor,
        ps_offset_hz: streaming_playback::effective_ps_offset(
            t.ps_offset_hz().get_untracked(),
            state.filter.band_ff_freq_lo().get_untracked(),
            ps_factor,
        ),
        zc_factor: t.zc_factor().get_untracked(),
        after: t.after().get_untracked().of(mode),
        zc_lowest_bat_hz: state.lowest_bat_hz_untracked(),
        zc_reference: state.zc_reference_untracked(),
        gain_db: 0.0,
        gain_mode: GainMode::Off,
        auto_peak_gain_db: 0.0,
        live_gain_db: 0.0,
        filter_enabled: state.filter.enabled().get_untracked(),
        filter_freq_low: state.filter.freq_low().get_untracked(),
        filter_freq_high: state.filter.freq_high().get_untracked(),
        filter_db_below: state.filter.db_below().get_untracked(),
        filter_db_selected: state.filter.db_selected().get_untracked(),
        filter_db_harmonics: state.filter.db_harmonics().get_untracked(),
        filter_db_above: state.filter.db_above().get_untracked(),
        filter_band_mode: state.filter.band_mode().get_untracked(),
        filter_quality: state.filter.quality().get_untracked(),
        sel_freq_low: band.0,
        sel_freq_high: band.1,
        has_selection: selection.is_some(),
        notch_enabled: state.notch.enabled().get_untracked(),
        notch_bands: state.notch.bands().get_untracked(),
        noise_reduce_enabled: state.noise_reduce.enabled().get_untracked(),
        noise_reduce_strength: state.noise_reduce.strength().get_untracked(),
        noise_reduce_floor: state.noise_reduce.floor().get_untracked(),
    };
    if let Some(setting) = setting {
        apply_play_setting(&mut params, setting, sample_rate);
    }
    params
}

/// What a play button's own `setting` changes in `params`, which hold the
/// app's settings: the mode and its value. Nothing is added to the mode (no
/// pitch shift, time expansion or PS offset), and HET plays one carrier at the
/// setting's frequency, which the selection's band does not retune. The other
/// settings (HET's low-pass, the filters, gain) stay the app's. `Unknown`, a
/// mode saved by a later version, changes nothing. The heard-frequency
/// readouts use this too (`heard_map::setting_heard`).
pub(crate) fn apply_play_setting(
    params: &mut PlaybackParams,
    setting: PlaySetting,
    sample_rate: u32,
) {
    let Some(mode) = setting.mode() else {
        return;
    };
    params.mode = mode;
    params.after = AfterMode::NONE;
    params.ps_offset_hz = 0.0;
    match setting {
        PlaySetting::Heterodyne { freq_hz } => {
            params.het_freq = freq_hz;
            params.het_comb_count = 1;
            params.ssb_comb_band = None;
            params.sel_freq_low = 0.0;
            params.sel_freq_high = sample_rate as f64 / 2.0;
        }
        PlaySetting::TimeExpansion { factor } => params.te_factor = factor,
        PlaySetting::PitchShift { factor } => {
            params.ps_factor = crate::dsp::pitch_shift::PitchFactor::from_signed(factor)
        }
        PlaySetting::ZeroCrossing { factor } => params.zc_factor = factor,
        PlaySetting::Direct | PlaySetting::Unknown => {}
    }
}

/// The selection's frequency band, as playback plays it: a 4th-order
/// Butterworth band-pass (flat inside the band, 24 dB per octave outside).
pub(crate) fn apply_bandpass(
    samples: &[f32],
    sample_rate: u32,
    freq_low: f64,
    freq_high: f64,
) -> Vec<f32> {
    crate::dsp::filters::butterworth_bandpass(samples, sample_rate, freq_low, freq_high)
}

pub(crate) fn apply_gain(samples: &mut [f32], gain_db: f64) {
    if gain_db.abs() < 0.001 {
        return;
    }
    let gain_linear = 10.0_f64.powf(gain_db / 20.0) as f32;
    for s in samples.iter_mut() {
        *s *= gain_linear;
    }
}

/// Animate the playhead using requestAnimationFrame
fn start_playhead(state: AppState, start_time: f64, duration: f64, speed: f64, play_to_eof: bool) {
    let window = web_sys::window().unwrap();
    let perf = window.performance().unwrap();
    let anim_start = perf.now();
    let end_time = start_time + duration;

    use crate::audio::streaming_playback::audio_buffer_ahead_secs;
    use std::rc::Rc;
    use wasm_bindgen::prelude::*;

    let cb: Rc<RefCell<Option<wasm_bindgen::closure::Closure<dyn FnMut()>>>> =
        Rc::new(RefCell::new(None));
    let cb_clone = cb.clone();

    // Mutable across animation ticks: total wall-clock time spent frozen
    // while the audio scheduler was draining. Subtracted from elapsed so the
    // playhead tracks actual audio position, not wall-clock time.
    let buffering_total = Rc::new(RefCell::new(0.0_f64));
    let buffering_started_at: Rc<RefCell<Option<f64>>> = Rc::new(RefCell::new(None));

    // Underrun hysteresis: enter buffering when the scheduled-ahead budget
    // drops near empty, exit once it's comfortably refilled. Tuned against
    // LOOKAHEAD_SECS (1.5s) in streaming_playback.
    const BUFFER_UNDERRUN_THRESHOLD: f64 = 0.05; // seconds of audio remaining
    const BUFFER_RECOVER_THRESHOLD: f64 = 0.35; // need this much ahead to resume

    *cb.borrow_mut() = Some(wasm_bindgen::closure::Closure::new(move || {
        if !state.playback.is_playing().get_untracked() {
            state.playback.is_buffering().set(false);
            return;
        }
        let window = web_sys::window().unwrap();
        let perf = window.performance().unwrap();
        let now_ms = perf.now();

        // Check streaming buffer health (None for non-streaming sources →
        // treat as always healthy).
        let ahead = audio_buffer_ahead_secs();
        let is_buffering = match ahead {
            Some(a) => {
                let currently = state.playback.is_buffering().get_untracked();
                if currently {
                    a < BUFFER_RECOVER_THRESHOLD
                } else {
                    a < BUFFER_UNDERRUN_THRESHOLD
                }
            }
            None => false,
        };

        // Manage the buffering signal + accumulated-freeze timer.
        let was_buffering = state.playback.is_buffering().get_untracked();
        if is_buffering && !was_buffering {
            *buffering_started_at.borrow_mut() = Some(now_ms);
            state.playback.is_buffering().set(true);
        } else if !is_buffering && was_buffering {
            if let Some(started) = buffering_started_at.borrow_mut().take() {
                *buffering_total.borrow_mut() += now_ms - started;
            }
            state.playback.is_buffering().set(false);
        }

        // Effective elapsed time excludes any wall-clock spent frozen.
        let freeze_so_far = *buffering_total.borrow()
            + buffering_started_at
                .borrow()
                .map(|s| now_ms - s)
                .unwrap_or(0.0);
        let elapsed_ms = now_ms - anim_start - freeze_so_far;
        let elapsed_real = elapsed_ms.max(0.0) / 1000.0;
        let current = start_time + elapsed_real * speed;

        let reached_end = if play_to_eof {
            // Estimated-length stream: the true duration isn't known up front, so
            // stop when the scheduler has reached EOF and the audio has drained
            // (lows #8/#12), not at the estimate-based end_time.
            crate::audio::streaming_playback::playback_drained()
        } else {
            current >= end_time
        };
        if reached_end {
            state
                .playback
                .playhead_time()
                .set(if play_to_eof { current } else { end_time });
            state.playback.is_buffering().set(false);
            if !(state.view.user_panned_during_playback().get_untracked()
                && !is_playhead_visible(&state))
            {
                state
                    .view
                    .scroll_offset()
                    .set(state.view.pre_play_scroll().get_untracked());
            }
            release_held_auto_gain(&state);
            state.playback.is_playing().set(false);
            // Show bookmark popup briefly if any bookmarks were made during playback
            if !state.viewmode.bookmarks().get_untracked().is_empty() {
                state.dialogs.bookmark_popup().set(true);
                let state_bm = state;
                let cb = wasm_bindgen::closure::Closure::once(move || {
                    state_bm.dialogs.bookmark_popup().set(false);
                });
                let _ = web_sys::window()
                    .unwrap()
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        cb.as_ref().unchecked_ref(),
                        6000,
                    );
                cb.forget();
            }
            return;
        }

        state.playback.playhead_time().set(current);

        let handle = window
            .request_animation_frame(cb_clone.borrow().as_ref().unwrap().as_ref().unchecked_ref())
            .unwrap();
        PLAYHEAD_HANDLE.with(|h| {
            *h.borrow_mut() = Some(handle);
        });
    }));

    let handle = window
        .request_animation_frame(cb.borrow().as_ref().unwrap().as_ref().unchecked_ref())
        .unwrap();
    PLAYHEAD_HANDLE.with(|h| {
        *h.borrow_mut() = Some(handle);
    });
}

fn cancel_playhead() {
    PLAYHEAD_HANDLE.with(|h| {
        if let Some(handle) = h.borrow_mut().take() {
            let _ = web_sys::window().unwrap().cancel_animation_frame(handle);
        }
    });
}
