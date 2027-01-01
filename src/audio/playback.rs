use crate::after_mode::AfterMode;
use crate::annotations::{AnnotationId, AnnotationKind, AnnotationSet, PlaySetting};
use crate::audio::source::{AudioSource, TimelineAudioSource, TimelineClip};
use crate::audio::streaming_playback::{self, PlaybackParams};
use crate::canvas::tile_work::now_ms;
use crate::live_state::EntryPart;
use crate::state::store_fields::*;
use crate::state::{
    ActiveFocus, AppState, GainMode, HeldPlayback, PlaybackMode, PlayingItem, Selection,
};
use crate::viewport;
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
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
    /// What [`playhead_began`] returns.
    static PLAYHEAD_BEGAN: Cell<(f64, f64)> = const { Cell::new((0.0, 1.0)) };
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

fn note_stream_info(params: &PlaybackParams, target: &PlaybackTarget, start: usize, end: usize) {
    let sr = target.sample_rate.max(1) as f64;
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
    /// Where the sound ends, in seconds.
    duration_secs: f64,
    /// The file the source belongs to. `None` for a timeline.
    file_id: Option<u64>,
    /// The files a timeline's source reads from, in timeline order. Empty for
    /// a single file.
    timeline_file_ids: Vec<u64>,
}

impl PlaybackTarget {
    /// The source's frame at `secs`: its first or last for times outside it.
    fn frame(&self, secs: f64) -> usize {
        let frame = secs * f64::from(self.sample_rate);
        (frame as usize).min(self.source.total_samples() as usize)
    }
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
    selection_with_focus(state, state.interaction.active_focus().get_untracked()?)
}

/// The effective selection while `focus` has the focus: the transient selection,
/// or the one around the selected annotations.
pub fn selection_with_focus(state: &AppState, focus: ActiveFocus) -> Option<Selection> {
    match focus {
        ActiveFocus::TransientSelection => return state.interaction.selection().get_untracked(),
        ActiveFocus::Annotations if state.timeline.active().with_untracked(Option::is_none) => {}
        _ => return None,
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

/// What `find` gives for the kind of selection that has the focus, else for the
/// transient selection, else for the selected annotations. These stay on the
/// screen after the focus has gone, for example to a click beside them. An
/// option that uses the selection is on while this gives something, and gives
/// that kind the focus when it is chosen.
pub fn focused_or_on_screen<T>(
    state: &AppState,
    find: impl Fn(ActiveFocus) -> Option<T>,
) -> Option<(ActiveFocus, T)> {
    let focus = state.interaction.active_focus().get_untracked();
    focus
        .into_iter()
        .chain([ActiveFocus::TransientSelection, ActiveFocus::Annotations])
        .find_map(|kind| Some((kind, find(kind)?)))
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

/// The part of the recording the main view shows: the open timeline, or the
/// open file.
#[derive(Clone, Copy, Debug)]
struct ViewWindow {
    /// Seconds at the left edge.
    scroll: f64,
    /// Seconds shown; 0 or less before the view has a size.
    visible: f64,
    /// Length of the file or timeline, in seconds.
    duration: f64,
}

impl ViewWindow {
    fn now(state: &AppState) -> Self {
        let (time_res, duration) = state.view_time_scale_untracked();
        Self {
            scroll: state.view.scroll_offset().get_untracked(),
            visible: viewport::visible_time(
                state.viewmode.spectrogram_canvas_width().get_untracked(),
                state.view.zoom_level().get_untracked(),
                time_res,
            ),
            duration,
        }
    }

    /// Whether any of `start..end` is shown. True before the view has a size.
    fn shows(self, start: f64, end: f64) -> bool {
        self.visible <= 0.0 || (start < self.scroll + self.visible && end > self.scroll)
    }

    /// The time of the "here" line, where "Here" starts playing.
    fn here(self, state: &AppState) -> f64 {
        if self.visible <= 0.0 {
            state.playback.from_here_time().get_untracked()
        } else {
            untrack(|| state.play_mark_time(self.scroll, self.visible))
                .clamp(0.0, self.duration.max(0.0))
        }
    }
}

/// Where Play starts by its start setting (Auto, All, Here, Sel).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlayStart {
    /// The start of the file ([`file_start`]) or timeline.
    FileStart,
    /// The "here" line.
    Here,
    /// The selection, which is in view.
    Selection,
}

/// The start rule. `selection_in_view`: whether there is a selection and,
/// if so, whether any of it is in view. A selection out of view plays from
/// "here", and Auto plays the file from its start while the view is at it.
pub fn start_rule(
    mode: crate::state::PlayStartMode,
    selection_in_view: Option<bool>,
    scroll: f64,
) -> PlayStart {
    use crate::state::PlayStartMode;
    match (mode, selection_in_view) {
        (PlayStartMode::All, _) => PlayStart::FileStart,
        (PlayStartMode::FromHere, _) => PlayStart::Here,
        (PlayStartMode::Selected | PlayStartMode::Auto, Some(true)) => PlayStart::Selection,
        (PlayStartMode::Selected, Some(false)) => PlayStart::Here,
        (PlayStartMode::Selected, None) => PlayStart::FileStart,
        (PlayStartMode::Auto, _) if scroll <= 0.0 => PlayStart::FileStart,
        (PlayStartMode::Auto, _) => PlayStart::Here,
    }
}

/// Where Play starts now, with the selection it plays when that is where.
/// The one place the start setting is read: Play, Space, the per-mode Play
/// buttons, the start caption and [`play_start_time`] use it. Untracked: a
/// reactive caller tracks [`track_play_start`] first.
pub fn play_start(state: &AppState) -> (PlayStart, Option<Selection>) {
    use crate::state::PlayStartMode;
    let mode = state.playback.start_mode().get_untracked();
    let window = ViewWindow::now(state);
    let selection = match mode {
        PlayStartMode::Selected | PlayStartMode::Auto => selection_to_play(state),
        _ => None,
    };
    let in_view = selection
        .as_ref()
        .map(|s| window.shows(s.time_start, s.time_end));
    let start = start_rule(mode, in_view, window.scroll);
    (start, selection.filter(|_| start == PlayStart::Selection))
}

/// What Play plays when a selection is played: the one in focus, or the one
/// beside a peak that was chosen in the Power spectrum tab. Untracked.
pub fn selection_to_play(state: &AppState) -> Option<Selection> {
    effective_selection(state).or_else(|| selection_beside_peak(state))
}

/// The time span of the selection that had the focus before the HFR band was
/// set around a peak of its power spectrum. It has no frequencies: what is
/// heard is the band around the peak.
fn selection_beside_peak(state: &AppState) -> Option<Selection> {
    let focus = untrack(|| crate::listen::selection_focus(*state))?;
    let selection = selection_with_focus(state, focus)?;
    Some(Selection {
        freq_low: None,
        freq_high: None,
        ..selection
    })
}

/// Tracks what [`play_start`] reads, for a caption that follows it.
pub fn track_play_start(state: &AppState) {
    state.playback.start_mode().track();
    state.interaction.selection().track();
    state.interaction.active_focus().track();
    state.filter.band_ff_mark().track();
    state.annotations.selected_ids().track();
    state.view.scroll_offset().track();
    state.view.zoom_level().track();
    state.viewmode.spectrogram_canvas_width().track();
    state.library.current_index().track();
    state.timeline.active().track();
}

/// Where the Play button would start in the current file, in seconds
/// ([`play_start`]). `None` with no file, or while a timeline is open. Not
/// reactive, and reads no whole file list, so it can be polled.
pub fn play_start_time(state: &AppState) -> Option<f64> {
    if state.timeline.active().get_untracked().is_some() {
        return None;
    }
    state.library.current_index().get_untracked()?;
    let window = ViewWindow::now(state);
    Some(start_time(state, window))
}

/// Where Play starts by its start setting, in the main view's seconds.
fn start_time(state: &AppState, window: ViewWindow) -> f64 {
    let t = match play_start(state) {
        (PlayStart::FileStart, _) => file_start(state),
        (PlayStart::Here, _) => window.here(state),
        (PlayStart::Selection, selection) => selection.map_or(0.0, |s| s.time_start),
    };
    t.clamp(0.0, window.duration.max(0.0))
}

/// The time shown beside the play controls, where the Mark button puts a mark:
/// the newest live sound, the play position while playing or paused, else where
/// Play starts. Untracked.
pub fn position(state: &AppState) -> f64 {
    if state.sound_in_untracked() && untrack(|| state.live_view_shown()) {
        crate::canvas::live_waterfall::total_time()
    } else if has_position(state) {
        state.playback.playhead_time().get_untracked()
    } else {
        start_time(state, ViewWindow::now(state))
    }
}

/// The length of the open recording or timeline (s). Untracked.
pub fn length(state: &AppState) -> f64 {
    ViewWindow::now(state).duration
}

/// Playing or paused: the playhead is somewhere. Untracked.
pub(crate) fn has_position(state: &AppState) -> bool {
    state.playback.is_playing().get_untracked()
        || state.playback.held().with_untracked(Option::is_some)
}

/// Where the open file starts, in the main view's seconds: 0, but later for a
/// recording that was started while listening and does not have its saved sound
/// yet. The live view that it still shows begins with the sound before it.
fn file_start(state: &AppState) -> f64 {
    if state.timeline.active().with_untracked(Option::is_some) {
        return 0.0;
    }
    state
        .current_file_id()
        .and_then(crate::live_times::recording_start)
        .map_or(0.0, |start| start.max(0.0))
}

/// Where a range that is played ends.
#[derive(Clone, Copy, Debug, PartialEq)]
enum RangeEnd {
    /// Before the end of the sound.
    Inside,
    /// At the end of the sound. Playback of a stopped recording waits there
    /// while [`awaits_saved_sound`].
    SoundEnd,
    /// At the end of a sound whose length is still an estimate (streaming
    /// MP3/OGG mid-decode), where the decoder says it is.
    Estimated,
}

impl RangeEnd {
    /// The end of a range up to the sample `end` of `source`.
    fn of(source: &dyn AudioSource, end: usize, has_selection: bool) -> Self {
        if !has_selection && source.length_is_estimated() {
            Self::Estimated
        } else if end as u64 >= source.total_samples() {
            Self::SoundEnd
        } else {
            Self::Inside
        }
    }
}

/// The file that plays is a stopped recording that has only the sound received
/// by the page ([`EntryPart::Received`]), and is still to get the saved sound.
fn awaits_saved_sound(state: &AppState) -> bool {
    stream_file_id().is_some_and(|id| state.saved_part_untracked(id) == Some(EntryPart::Received))
}

/// Whether the file `file_id` plays, by itself and not in a timeline.
fn plays_file(state: &AppState, file_id: u64) -> bool {
    state.playback.is_playing().get_untracked() && stream_file_id() == Some(file_id)
}

/// Stops playback when the file `file_id` plays.
pub(crate) fn stop_file(state: &AppState, file_id: u64) {
    if plays_file(state, file_id) {
        stop(state);
    }
}

/// The recording in the entry `file_id` has just got its saved sound, and the
/// play position has been moved to its place there. Playback that began in the
/// received sound goes on in the saved one.
pub(crate) fn go_on_in_saved_sound(state: &AppState, file_id: u64) {
    if plays_file(state, file_id) {
        // Before the new stream: the gain is not raised while a file plays.
        whole_file_peak_changed(state, file_id);
        replay_live(state);
    }
}

#[cfg(test)]
mod play_start_tests {
    use super::{rewind_rule, start_rule, PlayStart::*, RewindTo};
    use crate::state::PlayStartMode::*;

    #[test]
    fn rewind_goes_back_one_place_at_a_time() {
        use RewindTo::{FileStart as Start, PlayStart as Play, Selection as Sel};
        let both = [Some(Play(15.0)), Some(Sel(10.0))];
        assert_eq!(rewind_rule(19.0, both, 0.0), Play(15.0));
        assert_eq!(rewind_rule(15.0, both, 0.0), Sel(10.0));
        assert_eq!(rewind_rule(10.0, both, 0.0), Start(0.0));
        // The playhead was moved to before both.
        assert_eq!(rewind_rule(5.0, both, 0.0), Start(0.0));
        // The selection was played: one place, not two.
        let same = [Some(Play(10.0)), Some(Sel(10.0))];
        assert_eq!(rewind_rule(12.0, same, 0.0), Play(10.0));
        assert_eq!(rewind_rule(10.0, same, 0.0), Start(0.0));
        assert_eq!(rewind_rule(12.0, [None, None], 0.0), Start(0.0));
        // A recording that starts later than the live view it is in.
        assert_eq!(rewind_rule(12.0, [Some(Play(3.0)), None], 3.0), Start(3.0));
    }

    #[test]
    fn all_and_here_ignore_the_selection() {
        assert_eq!(start_rule(All, Some(true), 30.0), FileStart);
        assert_eq!(start_rule(FromHere, Some(true), 30.0), Here);
        assert_eq!(start_rule(FromHere, None, 0.0), Here);
    }

    #[test]
    fn selected_uses_the_selection_in_view() {
        assert_eq!(start_rule(Selected, Some(true), 30.0), Selection);
        assert_eq!(start_rule(Selected, Some(false), 30.0), Here);
        assert_eq!(start_rule(Selected, None, 30.0), FileStart);
    }

    #[test]
    fn auto_prefers_selection_then_start_then_here() {
        assert_eq!(start_rule(Auto, Some(true), 30.0), Selection);
        assert_eq!(start_rule(Auto, Some(false), 0.0), FileStart);
        assert_eq!(start_rule(Auto, Some(false), 30.0), Here);
        assert_eq!(start_rule(Auto, None, 0.0), FileStart);
        assert_eq!(start_rule(Auto, None, 30.0), Here);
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
    let window = ViewWindow::now(state);
    let rel = state.playback.playhead_time().get_untracked() - window.scroll;
    rel >= 0.0 && rel <= window.visible
}

/// Ends the stream and what moves the playhead. The view stays where it is.
fn silence(state: &AppState) {
    cancel_replay_timer();
    cancel_playhead();
    streaming_playback::stop_stream();
    state.playback.is_buffering().set(false);
}

/// Stops playback, or ends a pause. The view goes back to where Play was
/// pressed.
pub fn stop(state: &AppState) {
    let was_playing = state.playback.is_playing().get_untracked();
    let held = state.playback.held().get_untracked();
    let was_paused = held.as_ref().is_some_and(|h| h.paused);
    if held.is_some() {
        state.playback.held().set(None);
    }
    release_held_auto_gain(state);
    silence(state);
    if was_playing || was_paused {
        let user_panned = was_paused || state.view.user_panned_during_playback().get_untracked();
        if user_panned && !is_playhead_visible(state) {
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

/// The Stop button: stops, and puts the playhead back where playback started, or where
/// the last press on the picture moved it. The next Play starts there. When it is where
/// Play starts anyway, or the user has scrolled away, there is no playhead.
pub fn stop_and_return(state: &AppState) {
    let sounded = state.playback.is_playing().get_untracked()
        || state
            .playback
            .held()
            .with_untracked(|h| h.as_ref().is_some_and(|h| h.paused));
    let to = state.playback.stop_returns_to().get_untracked();
    stop_any(state);
    let Some(to) = to.filter(|_| sounded) else {
        return;
    };
    let window = ViewWindow::now(state);
    let in_view = to >= window.scroll && to <= window.scroll + window.visible;
    if in_view && (start_time(state, window) - to).abs() > 0.01 {
        move_playhead(state, to);
    }
}

/// Takes away a playhead that was put somewhere, and is not a pause, once the user
/// scrolls it out of view: Play then starts by its setting again. For an Effect.
pub fn forget_place_out_of_view(state: &AppState) {
    state.view.scroll_offset().track();
    state.view.zoom_level().track();
    let placed = state
        .playback
        .held()
        .with_untracked(|h| h.as_ref().is_some_and(|h| !h.paused));
    if placed && !is_playhead_visible(state) {
        state.playback.held().set(None);
    }
}

/// Ends a pause when the user has made another selection since it began and Play would
/// play that. The view stays. For an Effect: `before` is what it returned last, the
/// selection from before the pause.
pub fn end_pause_for_selection(
    state: &AppState,
    before: Option<Option<Selection>>,
) -> Option<Selection> {
    track_play_start(state);
    let now = state.interaction.selection().get();
    let Some(held) = state.playback.held().get() else {
        return now;
    };
    let before = before.unwrap_or(now);
    let plays_it = untrack(|| matches!(play_start(state).0, PlayStart::Selection));
    if now.is_some() && now != before && now != held.range && plays_it {
        state.playback.held().set(None);
        release_held_auto_gain(state);
        return now;
    }
    before
}

/// Another recording or timeline opens: stops, and forgets the places in the one before.
pub fn leave_sound(state: &AppState) {
    stop_any(state);
    state.playback.playhead_time().set(0.0);
    state.playback.last_start().set(None);
    state.playback.stop_returns_to().set(None);
}

/// [`stop`], when something plays or is paused. Nothing to another sound, such
/// as a preview in the Recordings library.
pub fn stop_any(state: &AppState) {
    if has_position(state) {
        stop(state);
    }
}

/// Whether Play can start now (`off::start_playback`), without tracking.
pub fn can_play_untracked(state: &AppState) -> bool {
    untrack(|| crate::off::start_playback(*state)).is_none()
}

/// Start where the Play button's start setting says ([`play_start`]). Does
/// nothing while Play is off.
pub fn play_from_start_setting(state: &AppState) {
    if !can_play_untracked(state) {
        return;
    }
    match play_start(state) {
        (PlayStart::FileStart, _) => play_from_start(state),
        (PlayStart::Here, _) => play_from_here(state),
        (PlayStart::Selection, selection) => play(state, selection),
    }
}

/// Play / Pause / Continue, as the Play button and Space do.
pub fn toggle_play(state: &AppState) {
    if state.playback.is_playing().get_untracked() {
        pause(state);
    } else if !go_on(state) {
        play_from_start_setting(state);
    }
}

/// Stops the sound and keeps the place. The next Play goes on from there.
pub fn pause(state: &AppState) {
    if !state.playback.is_playing().get_untracked() {
        return;
    }
    silence(state);
    // Auto gain that is held back stays so: the sound goes on as loud as before.
    state.playback.held().set(Some(HeldPlayback {
        paused: true,
        moved: false,
        range: state.playback.active_selection().get_untracked(),
        item: state.playback.item().get_untracked(),
    }));
    state.playback.is_playing().set(false);
    state.playback.active_selection().set(None);
    state.playback.item().set(None);
}

/// Plays on from where playback was paused, or from where the playhead was
/// put. False when it was neither.
pub fn go_on(state: &AppState) -> bool {
    let Some(held) = state.playback.held().get_untracked() else {
        return false;
    };
    if !can_play_untracked(state) || playback_target(state).is_none() {
        return true;
    }
    crate::audio::microphone::play_pressed(state);
    let from = state.playback.playhead_time().get_untracked();
    state.playback.held().set(None);
    // The play button of an annotation leaves no place for Stop to go back to.
    if held.moved && held.item.is_none() {
        let scroll = state.view.scroll_offset().get_untracked();
        state.view.pre_play_scroll().set(scroll);
        note_start(state, from);
    }
    follow_again(state);
    state.playback.active_selection().set(held.range);
    state.playback.item().set(held.item);
    state.playback.is_playing().set(true);
    // Paused at the very end of the range: nothing is left to play.
    replay_live(state);
    true
}

/// Keeps `at` as the last play start, and as the place Stop goes back to.
fn note_start(state: &AppState, at: f64) {
    state.playback.stop_returns_to().set(Some(at));
    let last = state.playback.last_start().get_untracked();
    if last.is_none() || at > file_start(state) + 0.01 {
        state.playback.last_start().set(Some(at));
    }
}

/// The view follows the playhead again, also after the user has scrolled away.
fn follow_again(state: &AppState) {
    state.view.user_panned_during_playback().set(false);
    state.view.follow_suspended().set(false);
    state.view.follow_visible_since().set(None);
}

/// Puts the playhead at `to`. What plays goes on from there; otherwise the next
/// Play starts there. A range that was playing keeps its end only while the
/// playhead is in it.
fn move_playhead(state: &AppState, to: f64) {
    let to = to.clamp(0.0, ViewWindow::now(state).duration.max(0.0));
    let inside = |s: &Selection| s.time_start <= to && to < s.time_end;
    state.playback.rewound().set(None);
    state.playback.playhead_time().set(to);
    if state.playback.is_playing().get_untracked() {
        let range = state.playback.active_selection().get_untracked();
        if range.is_some_and(|s| !inside(&s)) {
            state.playback.active_selection().set(None);
            state.playback.item().set(None);
        }
        follow_again(state);
        replay_live(state);
    } else {
        let before = state.playback.held().get_untracked();
        let (paused, range, item) = match before {
            Some(h) if h.range.as_ref().is_none_or(inside) => (h.paused, h.range, h.item),
            Some(h) => (h.paused, None, None),
            None => (false, None, None),
        };
        state.playback.held().set(Some(HeldPlayback {
            paused,
            moved: true,
            range,
            item,
        }));
    }
}

/// While a slider is dragged and nothing plays: [`go_to`] without scrolling the view.
pub fn drag_to(state: &AppState, to: f64) {
    if can_play_untracked(state) {
        move_playhead(state, to);
    }
}

/// Rewind and its menu: puts the playhead at `to` and shows it.
pub fn go_to(state: &AppState, to: f64) {
    if can_play_untracked(state) {
        show_time(state, to);
        move_playhead(state, to);
    }
}

/// "Start of recording" in the Rewind menu.
pub fn go_to_file_start(state: &AppState) {
    go_to(state, file_start(state));
}

/// A second press of Rewind this soon after the first goes back further, also while the
/// recording plays on from where the first one went.
const PRESS_AGAIN_MS: f64 = 1000.0;

/// Where a press of Rewind goes, in the main view's seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RewindTo {
    /// Where playback started, or was moved to by a press on the picture.
    PlayStart(f64),
    /// The start of the selection.
    Selection(f64),
    /// The start of the recording ([`file_start`]) or timeline.
    FileStart(f64),
}

impl RewindTo {
    pub fn time(self) -> f64 {
        match self {
            Self::PlayStart(t) | Self::Selection(t) | Self::FileStart(t) => t,
        }
    }
}

/// The latest of `places` before `at`, or the start of the recording.
fn rewind_rule(at: f64, places: [Option<RewindTo>; 2], file_start: f64) -> RewindTo {
    places
        .into_iter()
        .flatten()
        .filter(|p| p.time() > file_start + 0.01 && p.time() < at - 0.01)
        // Of two at one time, the first.
        .fold(None, |best: Option<RewindTo>, p| match best {
            Some(b) if b.time() >= p.time() => Some(b),
            _ => Some(p),
        })
        .unwrap_or(RewindTo::FileStart(file_start))
}

/// Where the next press of Rewind goes: the user asked for one press to go back to where
/// playback started, and a second to go to the start of the recording. A selection of
/// which any part is in view is a stop between them. Where playback started counts only
/// while it plays or is paused. Untracked: a reactive caller tracks [`track_rewind`] first.
pub fn rewind_to(state: &AppState) -> RewindTo {
    let window = ViewWindow::now(state);
    let playing = state.playback.is_playing().get_untracked();
    let paused = state
        .playback
        .held()
        .with_untracked(|h| h.as_ref().is_some_and(|h| h.paused));
    let just_now = state
        .playback
        .rewound()
        .get_untracked()
        .filter(|(_, ms)| playing && now_ms() - ms < PRESS_AGAIN_MS);
    let at = match just_now {
        Some((to, _)) => to,
        None if has_position(state) => state.playback.playhead_time().get_untracked(),
        None => start_time(state, window),
    };
    let started = state
        .playback
        .stop_returns_to()
        .get_untracked()
        .or_else(|| state.playback.last_start().get_untracked())
        .filter(|_| playing || paused);
    let selection = selection_to_play(state).filter(|s| window.shows(s.time_start, s.time_end));
    rewind_rule(
        at,
        [
            started.map(RewindTo::PlayStart),
            selection.map(|s| RewindTo::Selection(s.time_start)),
        ],
        file_start(state),
    )
}

/// Tracks what [`rewind_to`] reads.
pub fn track_rewind(state: &AppState) {
    track_play_start(state);
    state.playback.is_playing().track();
    state.playback.held().track();
    state.playback.rewound().track();
    state.playback.playhead_time().track();
    state.playback.stop_returns_to().track();
    state.playback.last_start().track();
}

/// The Rewind button: goes back to [`rewind_to`]. What plays goes on from there.
pub fn rewind(state: &AppState) {
    let to = rewind_to(state).time();
    go_to(state, to);
    if state.playback.is_playing().get_untracked() {
        let now = now_ms();
        state.playback.rewound().set(Some((to, now)));
    }
}

/// A press on the picture, the overview or a mark while playing or paused: as
/// [`go_to`], and Stop comes back to here.
pub fn play_at(state: &AppState, at: f64) {
    if !can_play_untracked(state) {
        return;
    }
    let started = state.playback.is_playing().get_untracked()
        || state
            .playback
            .held()
            .with_untracked(|h| h.as_ref().is_some_and(|h| h.paused));
    show_time(state, at);
    move_playhead(state, at);
    if started {
        note_start(state, at);
    }
    let scroll = state.view.scroll_offset().get_untracked();
    state.view.pre_play_scroll().set(scroll);
}

/// A press on the picture at `at` with the Hand tool: moves the playhead there
/// while playing or paused. False, and nothing happens, when stopped.
pub fn press_at(state: &AppState, at: f64) -> bool {
    let moves = has_position(state) && can_play_untracked(state);
    if moves {
        play_at(state, at);
        // The picture glides to where the playhead is held.
        crate::components::spectrogram_events::glide_to_playhead(state);
    }
    moves
}

/// Scrolls the view to the playhead. While playing, the view follows it again.
pub fn show_playhead(state: &AppState) {
    show_time(state, state.playback.playhead_time().get_untracked());
    follow_again(state);
}

/// Scrolls the view to `at` when it is not in view.
pub fn show_time(state: &AppState, at: f64) {
    let w = ViewWindow::now(state);
    // At the right edge there is nothing to see after it.
    if w.visible <= 0.0 || (at >= w.scroll && at < w.scroll + w.visible * 0.95) {
        return;
    }
    let fraction = state.view.playhead_position().get_untracked().fraction();
    let to = viewport::scroll_for_play_from_here(at, w.visible, fraction);
    let here = state.here_fraction_untracked();
    state.push_nav();
    // The live view goes back to the newest sound after this.
    state.suspend_waterfall_follow(2000.0);
    // A time near the start shows the recording from its start.
    let to = viewport::clamp_scroll_for_mode(to, w.duration, w.visible, here).max(0.0);
    state.view.scroll_offset().set(to);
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
    let sel_end = selection
        .map(|s| s.time_end)
        .unwrap_or(target.duration_secs);
    let start_sample = target.frame(current_time);
    let end_sample = target.frame(sel_end);

    let range_end = RangeEnd::of(target.source.as_ref(), end_sample, selection.is_some());
    if end_sample <= start_sample {
        if range_end == RangeEnd::SoundEnd && awaits_saved_sound(state) {
            // Playback goes on waiting at the end of the received sound.
            start_playhead(*state, current_time, 0.0, 1.0, range_end);
            return;
        }
        release_held_auto_gain(state);
        state.playback.is_buffering().set(false);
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

    note_stream_source(&target);
    note_stream_info(&params, &target, start_sample, end_sample);
    let Some(_) = streaming_playback::start_stream(
        target.source,
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
        range_end == RangeEnd::Estimated,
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
        range_end,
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

/// Play from the start of the current file ([`file_start`]), whatever is selected.
pub fn play_from_start(state: &AppState) {
    let pre = state.view.scroll_offset().get_untracked();
    stop(state);
    state.view.pre_play_scroll().set(pre);
    // Use play_from_time_inner directly to avoid double-stop (play() calls stop() again,
    // which would restore scroll_offset to pre_play_scroll, undoing our scroll_offset=0).
    play_from_time_inner(state, file_start(state), None);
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
    ViewWindow::now(state).here(state)
}

/// Play from a specific time offset in the current file.
/// Uses the current selection (if any) for end time.
pub fn play_from_time(state: &AppState, start_secs: f64) {
    let selection = state.interaction.selection().get_untracked();
    play_from_time_inner(state, start_secs, selection);
}

/// Play from `start_secs` to the end of the recording, whatever is selected.
pub fn play_on_from(state: &AppState, start_secs: f64) {
    play_from_time_inner(state, start_secs, None);
}

/// Inner implementation: play from `start_secs` to `sel_end` (or end of file).
fn play_from_time_inner(state: &AppState, start_secs: f64, selection: Option<Selection>) {
    if !can_play_untracked(state) {
        return;
    }
    crate::audio::microphone::play_pressed(state);
    state.playback.item().set(None);
    let Some(target) = playback_target(state) else {
        return;
    };

    let sr = target.sample_rate;
    let end_secs = selection
        .map(|s| s.time_end)
        .unwrap_or(target.duration_secs);
    let start_secs = start_secs.min(end_secs);
    let start_sample = target.frame(start_secs);
    let end_sample = target.frame(end_secs);
    if end_sample <= start_sample {
        web_sys::console::warn_1(
            &format!("Playback: nothing to play (start={start_secs:.3}s, end={end_secs:.3}s)")
                .into(),
        );
        return;
    }

    let params = snapshot_params(state, selection, sr);
    let playback_speed = playback_speed(&params, sr);
    let channel_view = state.viewmode.channel_view().get_untracked();

    let range_end = RangeEnd::of(target.source.as_ref(), end_sample, selection.is_some());
    note_stream_source(&target);
    note_stream_info(&params, &target, start_sample, end_sample);
    let Some(_) = streaming_playback::start_stream(
        target.source,
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
        range_end == RangeEnd::Estimated,
    ) else {
        web_sys::console::warn_1(&"Playback failed: could not start audio stream".into());
        return;
    };

    let play_duration = (end_sample - start_sample) as f64 / sr as f64;

    note_start(state, start_secs);
    state.playback.held().set(None);
    follow_again(state);
    state.playback.active_selection().set(selection);
    state.playback.is_playing().set(true);
    state.playback.playhead_time().set(start_secs);
    start_playhead(*state, start_secs, play_duration, playback_speed, range_end);
}

/// Play `selection` (the timeline's own selection while a timeline is open),
/// or the whole file or timeline without one.
fn play(state: &AppState, selection: Option<Selection>) {
    stop(state);
    let Some(target) = playback_target(state) else {
        return;
    };
    let selection = if state.timeline.active().get_untracked().is_some() {
        timeline_selection(state)
    } else {
        selection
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
        state.playback.stop_returns_to().set(None);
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
    crate::audio::microphone::play_pressed(state);
    let sr = target.sample_rate;

    let (start_sample, end_sample) = selected_frames(&target, selection);
    if end_sample <= start_sample {
        return false;
    }

    let params = snapshot_params_with(state, selection, sr, setting);
    let playback_speed = playback_speed(&params, sr);
    let play_start_time = selection.map_or(0.0, |s| s.time_start);
    let play_duration = (end_sample - start_sample) as f64 / sr as f64;
    let channel_view = state.viewmode.channel_view().get_untracked();

    let range_end = RangeEnd::of(target.source.as_ref(), end_sample, selection.is_some());
    note_stream_source(&target);
    note_stream_info(&params, &target, start_sample, end_sample);
    let Some(_) = streaming_playback::start_stream(
        target.source,
        channel_view,
        sr,
        start_sample,
        end_sample,
        params,
        range_end == RangeEnd::Estimated,
    ) else {
        return false;
    };

    state.push_nav(); // save pre-play position so the back button can return here
    state
        .view
        .pre_play_scroll()
        .set(state.view.scroll_offset().get_untracked());
    note_start(state, play_start_time);
    state.playback.held().set(None);
    follow_again(state);
    state.playback.active_selection().set(selection);
    state.playback.is_playing().set(true);
    state.playback.playhead_time().set(play_start_time);
    start_playhead(
        *state,
        play_start_time,
        play_duration,
        playback_speed,
        range_end,
    );
    true
}

/// How fast the playhead moves: slower with time expansion, at the speed
/// playback really runs at, which the output rate limits.
fn playback_speed(params: &PlaybackParams, sample_rate: u32) -> f64 {
    streaming_playback::te_playback_speed(sample_rate, params.time_factor())
}

/// The first frame of `selection`, or of the whole sound without one, and the frame
/// after it. They are equal for a selection outside the sound.
fn selected_frames(target: &PlaybackTarget, selection: Option<Selection>) -> (usize, usize) {
    match selection {
        Some(sel) if sel.time_end > sel.time_start => {
            (target.frame(sel.time_start), target.frame(sel.time_end))
        }
        _ => (0, target.source.total_samples() as usize),
    }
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
    params.live_gain_db = if state.gain.live_on().get_untracked() {
        state.gain.live_db().get_untracked()
    } else {
        0.0
    };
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
        formants: crate::formant_pass::Follower::now(*state, sample_rate),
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

/// Where the playhead last started or went on with other settings (s), and
/// how fast it has moved since, as a multiple of normal speed.
pub fn playhead_began() -> (f64, f64) {
    PLAYHEAD_BEGAN.with(Cell::get)
}

/// Animate the playhead using requestAnimationFrame
fn start_playhead(
    state: AppState,
    start_time: f64,
    duration: f64,
    speed: f64,
    range_end: RangeEnd,
) {
    PLAYHEAD_BEGAN.with(|b| b.set((start_time, speed)));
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
    // The playhead is at the end of the sound that a stopped recording has so far.
    let waits_at_end = Cell::new(false);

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
        let next_frame = || {
            let handle = web_sys::window()
                .unwrap()
                .request_animation_frame(
                    cb_clone.borrow().as_ref().unwrap().as_ref().unchecked_ref(),
                )
                .unwrap();
            PLAYHEAD_HANDLE.with(|h| {
                *h.borrow_mut() = Some(handle);
            });
        };
        // `go_on_in_saved_sound` starts a new playhead. When the save fails,
        // playback ends below.
        if waits_at_end.get() && awaits_saved_sound(&state) {
            next_frame();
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

        let to_estimated_end = range_end == RangeEnd::Estimated;
        let reached_end = if to_estimated_end {
            // Estimated-length stream: the true duration isn't known up front, so
            // stop when the scheduler has reached EOF and the audio has drained
            // (lows #8/#12), not at the estimate-based end_time.
            crate::audio::streaming_playback::playback_drained()
        } else {
            current >= end_time
        };
        if reached_end && range_end == RangeEnd::SoundEnd && awaits_saved_sound(&state) {
            waits_at_end.set(true);
            state.playback.playhead_time().set(end_time);
            state.playback.is_buffering().set(true);
            next_frame();
            return;
        }
        if reached_end {
            state
                .playback
                .playhead_time()
                .set(if to_estimated_end { current } else { end_time });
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
            return;
        }

        state.playback.playhead_time().set(current);
        next_frame();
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
