use leptos::prelude::*;
use wasm_bindgen::JsCast;
use crate::types::AudioData;
use crate::state::{AppState, Selection, PlaybackMode};
use crate::audio::streaming_playback::{self, PlaybackParams};
use std::cell::RefCell;

thread_local! {
    static PLAYHEAD_HANDLE: RefCell<Option<i32>> = RefCell::new(None);
    static REPLAY_TIMER: RefCell<Option<i32>> = RefCell::new(None);
    static SEQUENCE_TIMER: RefCell<Option<i32>> = RefCell::new(None);
}

fn cancel_replay_timer() {
    REPLAY_TIMER.with(|t| {
        if let Some(handle) = t.borrow_mut().take() {
            let _ = web_sys::window().unwrap().clear_timeout_with_handle(handle);
        }
    });
}

fn cancel_sequence_timer() {
    SEQUENCE_TIMER.with(|t| {
        if let Some(handle) = t.borrow_mut().take() {
            let _ = web_sys::window().unwrap().clear_timeout_with_handle(handle);
        }
    });
}

fn finish_playback(state: &AppState) {
    state.scroll_offset.set(state.pre_play_scroll.get_untracked());
    state.is_playing.set(false);
    if !state.bookmarks.get_untracked().is_empty() {
        state.show_bookmark_popup.set(true);
        let state_bm = *state;
        let cb = wasm_bindgen::closure::Closure::once(move || {
            state_bm.show_bookmark_popup.set(false);
        });
        let _ = web_sys::window()
            .unwrap()
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                cb.as_ref().unchecked_ref(),
                6000,
            );
        cb.forget();
    }
}

fn playback_speed_for_mode(state: &AppState) -> f64 {
    let te_factor = state.te_factor.get_untracked();
    match state.playback_mode.get_untracked() {
        PlaybackMode::TimeExpansion => {
            let abs_f = te_factor.abs().max(1.0);
            if te_factor > 0.0 { 1.0 / abs_f } else { abs_f }
        }
        _ => 1.0,
    }
}

fn start_file_stream_at(
    state: &AppState,
    file_index: usize,
    start_secs: f64,
) -> Option<(f64, f64)> {
    let files = state.files.get_untracked();
    let file = files.get(file_index)?;
    let sr = file.audio.sample_rate;
    let total = file.audio.source.total_samples() as usize;
    let start_secs = start_secs.max(0.0).min(file.audio.duration_secs);
    let start_sample = ((start_secs * sr as f64) as usize).min(total);
    let end_sample = total;
    if end_sample <= start_sample {
        return None;
    }

    let params = snapshot_params(state, None, sr);
    let channel_view = state.channel_view.get_untracked();
    let _ = streaming_playback::start_stream(
        file.audio.source.clone(),
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
    )?;

    let play_duration = (end_sample - start_sample) as f64 / sr as f64;
    let playback_speed = playback_speed_for_mode(state);
    Some((play_duration, playback_speed))
}

fn sequence_playback_supported(state: &AppState, sequence: &crate::sequence_timeline::SequenceContext) -> bool {
    let files = state.files.get_untracked();
    let Some(first) = files.get(sequence.members[0].file_index) else { return false; };
    let sample_rate = first.audio.sample_rate;
    sequence.members.iter().all(|member| {
        files.get(member.file_index)
            .map(|file| file.audio.sample_rate == sample_rate)
            .unwrap_or(false)
    })
}

fn play_sequence_member(
    state: AppState,
    sequence: crate::sequence_timeline::SequenceContext,
    member_pos: usize,
    start_secs: f64,
) {
    cancel_sequence_timer();
    cancel_playhead();

    let Some(member) = sequence.members.get(member_pos).cloned() else {
        finish_playback(&state);
        return;
    };

    let member_offset_secs = sequence.member_offset_secs(member_pos);
    let global_start_secs = member_offset_secs + start_secs.max(0.0);

    state.current_file_index.set(Some(member.file_index));
    state.playhead_time.set(global_start_secs);

    let Some((play_duration, playback_speed)) = start_file_stream_at(&state, member.file_index, start_secs) else {
        finish_playback(&state);
        return;
    };

    let gap_after_secs = sequence.members.get(member_pos + 1)
        .and_then(|next| next.gap_from_previous_secs)
        .unwrap_or(0.0);
    let has_next = member_pos + 1 < sequence.members.len();
    if has_next {
        let next_start_secs = if gap_after_secs < 0.0 {
            (-gap_after_secs).min(sequence.members[member_pos + 1].duration_secs)
        } else {
            0.0
        };
        if gap_after_secs < 0.0 {
            if let Some(next_member) = sequence.members.get(member_pos + 1) {
                let files = state.files.get_untracked();
                if let Some(next_file) = files.get(next_member.file_index) {
                    let overlap_secs = next_start_secs.min(play_duration).max(0.0);
                    let when = streaming_playback::current_stream_time()
                        .map(|now| now + ((play_duration + gap_after_secs) / playback_speed).max(0.0));
                    if let Some(when) = when {
                        let overlap_samples = ((overlap_secs * next_file.audio.sample_rate as f64) as usize)
                            .min(next_file.audio.source.total_samples() as usize);
                        if overlap_samples > 0 {
                            let params = snapshot_params(&state, None, next_file.audio.sample_rate);
                            let _ = streaming_playback::schedule_overlay_segment(
                                next_file.audio.source.clone(),
                                state.channel_view.get_untracked(),
                                next_file.audio.sample_rate,
                                0,
                                overlap_samples,
                                &params,
                                when,
                            );
                        }
                    }
                }
            }
        }
        let transition_delay_secs = if gap_after_secs < 0.0 {
            play_duration
        } else {
            play_duration + gap_after_secs
        };
        let transition_ms = (transition_delay_secs / playback_speed * 1000.0)
            .max(0.0)
            .round() as i32;
        let state_for_timer = state;
        let sequence_for_timer = sequence.clone();
        let cb = wasm_bindgen::closure::Closure::once(move || {
            play_sequence_member(state_for_timer, sequence_for_timer, member_pos + 1, next_start_secs);
        });
        let handle = web_sys::window()
            .unwrap()
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                cb.as_ref().unchecked_ref(),
                transition_ms,
            )
            .unwrap_or(0);
        cb.forget();
        SEQUENCE_TIMER.with(|t| {
            *t.borrow_mut() = Some(handle);
        });
    }

    let state_for_complete = state;
    start_playhead(
        state,
        global_start_secs,
        play_duration,
        playback_speed,
        Some(Box::new(move || {
            if !has_next {
                finish_playback(&state_for_complete);
            }
        })),
    );
}

fn try_play_sequence_from_current(state: &AppState, start_secs: f64, from_sequence_start: bool) -> bool {
    if !state.sequence_mode_enabled.get_untracked() {
        return false;
    }
    if state.selection.get_untracked().is_some() {
        return false;
    }
    let Some(sequence) = crate::sequence_timeline::sequence_for_current_file(*state) else {
        return false;
    };
    if !sequence.has_multiple_members() || !sequence_playback_supported(state, &sequence) {
        return false;
    }
    let member_pos = if from_sequence_start { 0 } else { sequence.current_member_pos };
    let start_secs = if from_sequence_start {
        0.0
    } else {
        let member = sequence.current_member();
        let local = start_secs - sequence.current_offset_secs();
        local.clamp(0.0, member.duration_secs)
    };
    stop(state);
    state.pre_play_scroll.set(state.scroll_offset.get_untracked());
    state.is_playing.set(true);
    play_sequence_member(*state, sequence, member_pos, start_secs);
    true
}

pub fn stop(state: &AppState) {
    cancel_replay_timer();
    cancel_sequence_timer();
    cancel_playhead();
    streaming_playback::stop_stream();
    // Restore scroll to pre-play position when stopping
    state.scroll_offset.set(state.pre_play_scroll.get_untracked());
    state.is_playing.set(false);
}

/// Continue playback from the current playhead position with fresh parameters.
/// Used for live parameter switching — mode, gain, filter, etc.
pub fn replay_live(state: &AppState) {
    if !state.is_playing.get_untracked() { return; }

    if try_play_sequence_from_current(state, state.playhead_time.get_untracked(), false) {
        return;
    }

    let current_time = state.playhead_time.get_untracked();
    cancel_playhead();
    streaming_playback::stop_stream();

    let files = state.files.get_untracked();
    let idx = state.current_file_index.get_untracked();
    let Some(file) = idx.and_then(|i| files.get(i)) else { return };

    let selection = state.selection.get_untracked();
    let sr = file.audio.sample_rate;
    let total = file.audio.source.total_samples() as usize;
    let sel_end = selection.map(|s| s.time_end).unwrap_or(file.audio.duration_secs);
    let start_sample = ((current_time * sr as f64) as usize).min(total);
    let end_sample = ((sel_end * sr as f64) as usize).min(total);

    if end_sample <= start_sample {
        state.is_playing.set(false);
        return;
    }

    let params = snapshot_params(state, selection, sr);
    let remaining_duration = (end_sample - start_sample) as f64 / sr as f64;
    let channel_view = state.channel_view.get_untracked();

    let Some(_) = streaming_playback::start_stream(
        file.audio.source.clone(),
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
    ) else {
        state.is_playing.set(false);
        return;
    };

    // Compute correct playback speed for the current mode
    start_playhead(state.clone(), current_time, remaining_duration, playback_speed_for_mode(state), None);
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
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            cb.as_ref().unchecked_ref(),
            80,
        )
        .unwrap_or(0);
    cb.forget();
    REPLAY_TIMER.with(|t| {
        *t.borrow_mut() = Some(handle);
    });
}

/// Play from the very start of the current file (ignores selection).
pub fn play_from_start(state: &AppState) {
    let pre = state.scroll_offset.get_untracked();
    if try_play_sequence_from_current(state, 0.0, true) {
        state.pre_play_scroll.set(pre);
        return;
    }
    stop(state);
    state.pre_play_scroll.set(pre);
    state.selection.set(None);
    state.scroll_offset.set(0.0);
    play(state);
    state.pre_play_scroll.set(pre);
}

/// Play from the current "here" time (play_from_here_time signal).
pub fn play_from_here(state: &AppState) {
    let pre = state.scroll_offset.get_untracked();
    let start_secs = state.play_from_here_time.get_untracked();
    if try_play_sequence_from_current(state, start_secs, false) {
        state.pre_play_scroll.set(pre);
        return;
    }
    stop(state);
    state.pre_play_scroll.set(pre);
    play_from_time(state, start_secs);
    state.pre_play_scroll.set(pre);
}

/// Play from a specific time offset in the current file.
pub fn play_from_time(state: &AppState, start_secs: f64) {
    if try_play_sequence_from_current(state, start_secs, false) {
        return;
    }
    let files = state.files.get_untracked();
    let idx = state.current_file_index.get_untracked();
    let Some(file) = idx.and_then(|i| files.get(i)) else { return };

    let sr = file.audio.sample_rate;
    let total = file.audio.source.total_samples() as usize;
    let selection = state.selection.get_untracked();
    let end_secs = selection.map(|s| s.time_end).unwrap_or(file.audio.duration_secs);
    let start_secs = start_secs.max(0.0).min(end_secs);
    let start_sample = (start_secs * sr as f64) as usize;
    let end_sample = ((end_secs * sr as f64) as usize).min(total);
    if end_sample <= start_sample { return; }

    let params = snapshot_params(state, selection, sr);
    let channel_view = state.channel_view.get_untracked();

    let Some(_) = streaming_playback::start_stream(
        file.audio.source.clone(),
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
    ) else { return };

    let play_duration = (end_sample - start_sample) as f64 / sr as f64;
    state.is_playing.set(true);
    state.playhead_time.set(start_secs);
    start_playhead(state.clone(), start_secs, play_duration, playback_speed_for_mode(state), None);
}

pub fn play(state: &AppState) {
    if try_play_sequence_from_current(state, 0.0, false) {
        return;
    }
    stop(state);

    let files = state.files.get_untracked();
    let idx = state.current_file_index.get_untracked();
    let Some(file) = idx.and_then(|i| files.get(i)) else { return };

    let selection = state.selection.get_untracked();
    let sr = file.audio.sample_rate;

    let (start_sample, end_sample) = extract_selection_range(&file.audio, selection);
    if end_sample <= start_sample { return; }

    let params = snapshot_params(state, selection, sr);
    let play_start_time = selection.map(|s| s.time_start).unwrap_or(0.0);
    let play_duration = (end_sample - start_sample) as f64 / sr as f64;
    let channel_view = state.channel_view.get_untracked();

    let Some(_) = streaming_playback::start_stream(
        file.audio.source.clone(),
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
    ) else { return };

    state.pre_play_scroll.set(state.scroll_offset.get_untracked());
    state.is_playing.set(true);
    state.playhead_time.set(play_start_time);
    start_playhead(state.clone(), play_start_time, play_duration, playback_speed_for_mode(state), None);
}

/// Returns (start_sample, end_sample) for the current selection or full file.
fn extract_selection_range(audio: &AudioData, selection: Option<Selection>) -> (usize, usize) {
    let sr = audio.sample_rate;
    let total = audio.source.total_samples() as usize;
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
pub(crate) fn snapshot_params(state: &AppState, selection: Option<Selection>, sample_rate: u32) -> PlaybackParams {
    PlaybackParams {
        mode: state.playback_mode.get_untracked(),
        het_freq: state.het_frequency.get_untracked(),
        het_cutoff: state.het_cutoff.get_untracked(),
        te_factor: state.te_factor.get_untracked(),
        ps_factor: state.ps_factor.get_untracked(),
        pv_factor: state.pv_factor.get_untracked(),
        pv_hq: state.pv_hq.get_untracked(),
        zc_factor: state.zc_factor.get_untracked(),
        gain_db: state.gain_db.get_untracked(),
        gain_mode: state.gain_mode.get_untracked(),
        filter_enabled: state.filter_enabled.get_untracked(),
        filter_freq_low: state.filter_freq_low.get_untracked(),
        filter_freq_high: state.filter_freq_high.get_untracked(),
        filter_db_below: state.filter_db_below.get_untracked(),
        filter_db_selected: state.filter_db_selected.get_untracked(),
        filter_db_harmonics: state.filter_db_harmonics.get_untracked(),
        filter_db_above: state.filter_db_above.get_untracked(),
        filter_band_mode: state.filter_band_mode.get_untracked(),
        filter_quality: state.filter_quality.get_untracked(),
        sel_freq_low: selection.and_then(|s| s.freq_low).unwrap_or(0.0),
        sel_freq_high: selection
            .and_then(|s| s.freq_high)
            .unwrap_or(sample_rate as f64 / 2.0),
        has_selection: selection.is_some(),
        notch_enabled: state.notch_enabled.get_untracked(),
        notch_bands: state.notch_bands.get_untracked(),
        notch_harmonic_suppression: state.notch_harmonic_suppression.get_untracked(),
        noise_reduce_enabled: state.noise_reduce_enabled.get_untracked(),
        noise_reduce_strength: state.noise_reduce_strength.get_untracked(),
        noise_reduce_floor: state.noise_reduce_floor.get_untracked(),
    }
}

pub(crate) fn apply_bandpass(samples: &[f32], sample_rate: u32, freq_low: f64, freq_high: f64) -> Vec<f32> {
    let mut result = samples.to_vec();
    if freq_low > 0.0 {
        let lp = cascaded_lowpass(&result, freq_low, sample_rate, 4);
        for (r, l) in result.iter_mut().zip(lp.iter()) {
            *r -= l;
        }
    }
    if freq_high < (sample_rate as f64 / 2.0) {
        result = cascaded_lowpass(&result, freq_high, sample_rate, 4);
    }
    result
}

fn lowpass_filter_inplace(buf: &mut [f32], cutoff_hz: f64, sample_rate: u32) {
    if buf.is_empty() {
        return;
    }
    let dt = 1.0 / sample_rate as f64;
    let rc = 1.0 / (2.0 * std::f64::consts::PI * cutoff_hz);
    let alpha = (dt / (rc + dt)) as f32;
    let mut prev = buf[0];
    for s in buf[1..].iter_mut() {
        let y = alpha * *s + (1.0 - alpha) * prev;
        *s = y;
        prev = y;
    }
}

fn cascaded_lowpass(samples: &[f32], cutoff: f64, sample_rate: u32, passes: usize) -> Vec<f32> {
    let mut result = samples.to_vec();
    for _ in 0..passes {
        lowpass_filter_inplace(&mut result, cutoff, sample_rate);
    }
    result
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
fn start_playhead(
    state: AppState,
    start_time: f64,
    duration: f64,
    speed: f64,
    on_complete: Option<Box<dyn FnOnce()>>,
) {
    let window = web_sys::window().unwrap();
    let perf = window.performance().unwrap();
    let anim_start = perf.now();
    let end_time = start_time + duration;

    use std::rc::Rc;
    use wasm_bindgen::prelude::*;

    let cb: Rc<RefCell<Option<wasm_bindgen::closure::Closure<dyn FnMut()>>>> =
        Rc::new(RefCell::new(None));
    let cb_clone = cb.clone();
    let on_complete = Rc::new(RefCell::new(on_complete));
    let on_complete_cb = on_complete.clone();

    *cb.borrow_mut() = Some(wasm_bindgen::closure::Closure::new(move || {
        if !state.is_playing.get_untracked() {
            return;
        }
        let window = web_sys::window().unwrap();
        let perf = window.performance().unwrap();
        let elapsed_ms = perf.now() - anim_start;
        let elapsed_real = elapsed_ms / 1000.0;
        let current = start_time + elapsed_real * speed;

        if current >= end_time {
            state.playhead_time.set(end_time);
            if let Some(callback) = on_complete_cb.borrow_mut().take() {
                callback();
            } else {
                finish_playback(&state);
            }
            return;
        }

        state.playhead_time.set(current);

        let handle = window
            .request_animation_frame(
                cb_clone.borrow().as_ref().unwrap().as_ref().unchecked_ref(),
            )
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
