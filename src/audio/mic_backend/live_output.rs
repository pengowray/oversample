//! Plays live sound: the audio context it is played in, and when each chunk starts.

use super::listen_dsp::{new_live_dsp, process_live_channels, LiveChannelDsp, LiveDsp};
use crate::audio::playback::snapshot_params;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::audio::live_schedule::{plan_live_schedule, DEFAULT_MAX_LOOKAHEAD_SECS};
use std::cell::RefCell;
use wasm_bindgen_futures::JsFuture;
use web_sys::AudioContext;

thread_local! {
    /// AudioContext for HET playback (output only, no mic input).
    pub(super) static HET_CTX: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
    /// Whether a refused live-playback buffer has been logged, so the log
    /// gets one line and not one per chunk.
    static BUFFER_REFUSED_LOGGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Next scheduled playback time for HET audio buffers (the schedule cursor).
    static HET_NEXT_TIME: RefCell<f64> = const { RefCell::new(0.0) };
    /// Scheduled live-playback sources paired with their scheduled end time, so
    /// `stop_het_playback` can stop them instantly on Stop / skip-ahead and we
    /// can prune ended ones. Without this, already-scheduled buffers keep
    /// sounding for seconds after the user presses Stop.
    static HET_SOURCES: RefCell<Vec<(web_sys::AudioBufferSourceNode, f64)>> = const { RefCell::new(Vec::new()) };
    /// Count of skip-ahead (dropped-backlog) events since last read — a coarse
    /// signal that live playback is being throttled (e.g. app backgrounded).
    static HET_SKIP_COUNT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Live DSP state for each channel, for every mic.
    static LIVE_DSP: RefCell<LiveDsp> = RefCell::new(new_live_dsp());
}

pub(super) fn reset_live_dsp() {
    LIVE_DSP.with(|d| d.borrow_mut().iter_mut().for_each(LiveChannelDsp::reset));
}

/// Create and resume the HET playback AudioContext, resetting the scheduling state.
pub(crate) async fn setup_het_context(state: &AppState) -> bool {
    let het_ctx = match AudioContext::new() {
        Ok(c) => c,
        Err(e) => {
            log::error!("Failed to create HET AudioContext: {:?}", e);
            state
                .status
                .message()
                .set(Some("Failed to initialize audio output".into()));
            return false;
        }
    };
    if let Ok(promise) = het_ctx.resume() {
        let _ = JsFuture::from(promise).await;
    }
    use_het_context(het_ctx);
    true
}

/// Live sound is played in `ctx` from now on.
pub(super) fn use_het_context(ctx: AudioContext) {
    HET_CTX.with(|c| *c.borrow_mut() = Some(ctx));
    HET_NEXT_TIME.with(|t| *t.borrow_mut() = 0.0);
    HET_SOURCES.with(|s| s.borrow_mut().clear());
    reset_live_dsp();
}

/// Stop and drop all tracked live-playback sources. Does not touch the schedule
/// cursor — used internally by the skip-ahead path (which resets the cursor via
/// the normal scheduling math) and by `stop_het_playback`.
// `AudioBufferSourceNode::stop_with_when` is marked deprecated in web-sys (the
// canonical method lives on the AudioScheduledSourceNode parent), but it's the
// available binding and works; the parallel `start_with_when` we already use is
// not flagged. Allow it rather than pulling in another web-sys feature.
#[allow(deprecated)]
fn stop_het_sources() {
    HET_SOURCES.with(|sources| {
        for (source, _end) in sources.borrow_mut().drain(..) {
            // `when = 0` is in the past, so playback stops immediately.
            let _ = source.stop_with_when(0.0);
            let _ = source.disconnect();
        }
    });
}

/// Stop all scheduled live playback immediately and reset the schedule cursor.
/// Call on every stop/disable path and at each listen start so a previous
/// session's backlog can neither keep sounding nor carry over into a new one.
pub fn stop_het_playback() {
    stop_het_sources();
    HET_NEXT_TIME.with(|t| *t.borrow_mut() = 0.0);
}

/// Resume the live-playback (HET) and browser-mic AudioContexts if the OS
/// suspended or interrupted them (e.g. after the app was backgrounded). Safe to
/// call when they're already running or absent.
pub fn resume_playback_context() {
    HET_CTX.with(|c| {
        if let Some(ctx) = c.borrow().as_ref() {
            if ctx.state() != web_sys::AudioContextState::Running {
                let _ = ctx.resume();
            }
        }
    });
}

/// Read and reset the live-playback skip-ahead counter. A nonzero value means
/// playback fell behind and had to drop a backlog (throttling signal).
pub fn take_het_skip_count() -> u32 {
    HET_SKIP_COUNT.with(|c| {
        let n = c.get();
        c.set(0);
        n
    })
}

/// Current time of the live-playback (HET) AudioContext, if one exists. The
/// background watchdog compares this across a hide/show interval to tell whether
/// audible output kept advancing (vs. the OS having suspended the context).
pub fn het_context_time() -> Option<f64> {
    HET_CTX.with(|c| c.borrow().as_ref().map(|ctx| ctx.current_time()))
}

/// While listening, run one chunk of mic audio (one slice for each channel)
/// through the live DSP and schedule it in the HET context.
pub(super) fn play_live_chunk(state_cb: &AppState, inputs: &[&[f32]]) {
    if state_cb.hearing_live_untracked() && !inputs[0].is_empty() {
        let sr = state_cb.mic.sample_rate().get_untracked();
        let params = snapshot_params(state_cb, None, sr);
        let mute = state_cb.mic.mute_output().get_untracked()
            || crate::birds_heard::is_playing();
        let out_channels = LIVE_DSP
            .with(|d| process_live_channels(inputs, sr, &mut d.borrow_mut(), &params, mute));

        // Schedule playback via AudioBuffer with bounded look-ahead so a
        // backgrounded-then-resumed burst of queued chunks can't build a
        // multi-second backlog (which would lag real time and keep sounding
        // after Stop). See `plan_live_schedule`.
        let out_len = out_channels[0].len();
        HET_CTX.with(|ctx_cell| {
            let ctx_ref = ctx_cell.borrow();
            let Some(ctx) = ctx_ref.as_ref() else { return };

            // If the OS suspended/interrupted the context (e.g. the app was
            // backgrounded), its clock is frozen — scheduling against it would
            // pile up and never play. Kick a resume and drop this chunk;
            // subsequent chunks schedule normally once it's running again.
            if ctx.state() != web_sys::AudioContextState::Running {
                let _ = ctx.resume();
                return;
            }

            let current_time = ctx.current_time();
            let next_time = HET_NEXT_TIME.with(|t| *t.borrow());
            let decision = plan_live_schedule(current_time, next_time, DEFAULT_MAX_LOOKAHEAD_SECS);

            if decision.dropped_backlog {
                // Fell behind (throttled): stop the stale scheduled tail so it
                // never sounds, jump to "now", and count the skip. Within a
                // synchronous burst the context clock is frozen, so sources
                // stopped before control returns never produce audio — the
                // audible result is "jump to the newest chunk ≈ now".
                stop_het_sources();
                HET_SKIP_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }

            let Ok(buffer) =
                ctx.create_buffer(out_channels.len() as u32, out_len as u32, sr as f32)
            else {
                // Without this the live sound would be missing with no sign why.
                if !BUFFER_REFUSED_LOGGED.with(|l| l.replace(true)) {
                    log::error!("Live listening: the browser refused an audio buffer at {sr} Hz");
                }
                return;
            };
            for (ch, samples) in out_channels.iter().enumerate() {
                let _ = buffer.copy_to_channel(samples, ch as i32);
            }
            let Ok(source) = ctx.create_buffer_source() else {
                return;
            };
            source.set_buffer(Some(&buffer));
            let _ = source.connect_with_audio_node(&ctx.destination());

            let start = decision.start;
            let _ = source.start_with_when(start);

            let duration = out_len as f64 / sr as f64;
            let end_time = start + duration;
            HET_NEXT_TIME.with(|t| *t.borrow_mut() = end_time);

            // Track the source so Stop can silence it instantly; drop refs to
            // ones that have already finished playing.
            HET_SOURCES.with(|sources| {
                let mut v = sources.borrow_mut();
                v.retain(|(_, end)| *end > current_time);
                v.push((source, end_time));
            });
        });
    }
}
