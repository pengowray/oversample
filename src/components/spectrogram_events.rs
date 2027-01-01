use crate::annotations::AnnotationId;
use crate::canvas::coord::pointer_to_xtf;
use crate::canvas::hit_test::{
    hit_test_annotation_body, hit_test_annotation_handles, hit_test_band_ff_body,
    hit_test_spec_handles, is_in_band_ff_drag_zone,
};
use crate::canvas::spectrogram_renderer;
use crate::canvas::xform_picture::PictureXform;
use crate::components::pinch::{is_twist, two_finger_direction, Twist};
use crate::components::shift_extend::{self, SelectionExtend};
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState, CanvasTool, Selection, SpectrogramHandle, UndoEntry};
use crate::view_3d::Spin;
use crate::viewport;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{HtmlCanvasElement, MouseEvent, PointerEvent};

pub const LABEL_AREA_WIDTH: f64 = 60.0;

thread_local! {
    /// The label strip the pointer was last in: left, top, right and bottom
    /// in viewport px.
    static LABEL_AREA: std::cell::Cell<Option<[f64; 4]>> = const { std::cell::Cell::new(None) };
}

/// Notes where the label strip is: the left `LABEL_AREA_WIDTH` px of
/// `canvas`, the element the pointer is over. Call it before setting
/// `mouse_in_label_area`, which makes controls read it.
pub fn note_label_area(canvas: Option<web_sys::EventTarget>) {
    let rect = canvas
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .map(|el| {
            let r = el.get_bounding_client_rect();
            [r.left(), r.top(), r.left() + LABEL_AREA_WIDTH, r.bottom()]
        });
    LABEL_AREA.with(|a| a.set(rect));
}

/// True when `el` overlaps the label strip the pointer is in.
///
/// Controls that float over the spectrogram's left edge are made
/// click-through while the pointer is in its label strip, so a drag there
/// (which sets a frequency band) can pass under them. Only those: a control
/// elsewhere, such as in the View bar, stays clickable.
pub fn covers_label_area(el: &web_sys::Element) -> bool {
    let Some([left, top, right, bottom]) = LABEL_AREA.with(|a| a.get()) else {
        return false;
    };
    let r = el.get_bounding_client_rect();
    r.left() < right && r.right() > left && r.top() < bottom && r.bottom() > top
}

/// How long the picture takes to glide to its place after a press on it moved
/// the playhead.
const GLIDE_MS: f64 = 350.0;

thread_local! {
    /// A glide of the picture: when it began, and how far (s) the view was then
    /// from where it goes.
    static GLIDE: std::cell::Cell<Option<(f64, f64)>> = const { std::cell::Cell::new(None) };
}

/// After a press on the picture has moved the playhead: the view follows the
/// playhead at a fixed place, so it would jump by nearly a screen at once.
pub fn glide_to_playhead(state: &AppState) {
    let (time_res, _) = state.view_time_scale_untracked();
    let visible_time = viewport::visible_time(
        state.viewmode.spectrogram_canvas_width().get_untracked(),
        state.view.zoom_level().get_untracked(),
        time_res,
    );
    let scroll = state.view.scroll_offset().get_untracked();
    let playhead = state.playback.playhead_time().get_untracked();
    let fraction = state.view.playhead_position().get_untracked().fraction();
    let left = viewport::follow_scroll(fraction, playhead, scroll, visible_time)
        .map(|target| (js_sys::Date::now(), scroll - target));
    GLIDE.set(left);
}

/// How far (s) the view still is from its place in the glide.
fn glide_left() -> f64 {
    let Some((began, from)) = GLIDE.get() else {
        return 0.0;
    };
    let done = (js_sys::Date::now() - began) / GLIDE_MS;
    if !(0.0..1.0).contains(&done) {
        GLIDE.set(None);
        return 0.0;
    }
    from * (1.0 - done).powi(3)
}

/// Auto-scroll the viewport to follow the playhead during playback, with
/// manual-scroll suspension support (resume once the playhead is back on-screen
/// and the user has stopped scrolling for 200ms). Call from a single reactive
/// Effect in each canvas component — the `.get()`s here establish its deps.
///
/// Extracted from the previously copy-pasted (and drift-prone) follow Effects
/// in the four main views; a fix now lands in all of them at once.
pub fn follow_playhead(state: &AppState, canvas_ref: NodeRef<leptos::html::Canvas>) {
    let playhead = state.playback.playhead_time().get();
    let is_playing = state.playback.is_playing().get();
    let follow = state.view.follow_cursor().get();
    // get_untracked to avoid recursive Effect invocation — this already re-runs
    // via playhead_time / is_playing / follow_cursor changes.
    let suspended = state.view.follow_suspended().get_untracked();

    if !follow {
        return;
    }
    if !is_playing {
        // Reset suspension when playback stops so the next play starts fresh.
        if suspended {
            state.view.follow_suspended().set(false);
            state.view.follow_visible_since().set(None);
        }
        return;
    }

    let Some(canvas_el) = canvas_ref.get() else {
        return;
    };
    let canvas: &HtmlCanvasElement = canvas_el.as_ref();
    let display_w = canvas.width() as f64;
    if display_w == 0.0 {
        return;
    }

    let (time_res, duration) = state.view_time_scale_untracked();
    let zoom = state.view.zoom_level().get_untracked();
    let scroll = state.view.scroll_offset().get_untracked();
    let here_fraction = state.here_fraction_untracked();

    let visible_time = viewport::visible_time(display_w, zoom, time_res);
    let playhead_rel = playhead - scroll;

    if suspended {
        // Resume once the playhead is on-screen and the user stopped scrolling.
        let playhead_visible = playhead_rel >= 0.0 && playhead_rel <= visible_time;
        if playhead_visible {
            let resume = match state.view.follow_visible_since().get_untracked() {
                Some(since) => js_sys::Date::now() - since >= 200.0,
                None => true, // no recorded scroll time — safe to resume
            };
            if resume {
                state.view.follow_suspended().set(false);
                state.view.follow_visible_since().set(None);
            }
        }
        return;
    }

    let fraction = state.view.playhead_position().get_untracked().fraction();
    if let Some(target) = viewport::follow_scroll(fraction, playhead, scroll, visible_time) {
        let target = target + glide_left();
        state
            .view
            .scroll_offset()
            .set(viewport::clamp_scroll_for_mode(
                target,
                duration,
                visible_time,
                here_fraction,
            ));
    }
}

/// A press at this point of the window on a view's canvas: while playing or
/// paused, the playhead goes there (`playback::press_at`).
pub fn press_time(
    client_x: i32,
    client_y: i32,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) {
    let at = pointer_to_xtf(f64::from(client_x), f64::from(client_y), canvas_ref, &state);
    if let Some((_, _, t, _)) = at {
        crate::audio::playback::press_at(&state, t);
    }
}

/// A deferred annotation-body click (Hand tool): resolved on mouseup so a pan
/// gesture takes priority over selecting the annotation under the cursor.
#[derive(Clone)]
pub struct PendingAnnotationHit {
    pub id: AnnotationId,
    /// Whether Ctrl/Cmd was held (toggle add/remove from the selection).
    pub ctrl: bool,
}

/// What a press on the spectrogram is dragging. A drag of a band or HET
/// handle and a resize of an annotation are in `AppState`
/// (`spec_drag_handle`, `annotations.drag_handle`), because the picture and
/// other views read them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    None,
    /// Hand tool: the view scrolls. `client_x` and `scroll` are from the
    /// press, or from the end of a pinch.
    Pan {
        client_x: f64,
        scroll: f64,
    },
    /// Selection tool: a new selection from this corner.
    Select {
        t: f64,
        f: f64,
    },
    /// Shift+drag in 3D: `tilt` is the tilt at the press.
    Turn3d {
        client_x: f64,
        client_y: f64,
        tilt: f64,
        way: Turn3d,
    },
    /// Shift+press: these edges of the selection follow the pointer.
    Extend(SelectionExtend),
}

/// What a Shift+drag in 3D does. Its first 3 px say which.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn3d {
    /// Not moved yet: a click so far.
    Undecided,
    /// Up or down: the "Tilt" setting.
    Tilt,
    /// To the side: the surface spins, and swings back at the end (`SpectInteraction::spin`).
    Spin,
}

/// Two fingers that spin the 3D surface by turning around each other.
pub struct TwoFingerSpin {
    spin: Spin,
    fingers: Twist,
    /// The height of the middle between them at the start, in client px.
    mid_y: f64,
}

impl Drag {
    /// The x of the press, for telling a click from a drag of the Hand tool.
    fn press_x(self) -> Option<f64> {
        match self {
            Drag::Pan { client_x, .. } | Drag::Turn3d { client_x, .. } => Some(client_x),
            _ => None,
        }
    }

    fn pan(client_x: f64, state: AppState) -> Self {
        Drag::Pan {
            client_x,
            scroll: state.view.scroll_offset().get_untracked(),
        }
    }
}

/// Local interaction state for the spectrogram component.
/// These signals are only used by event handlers, not by rendering.
#[derive(Copy, Clone)]
pub struct SpectInteraction {
    /// What the current press is dragging
    pub drag: RwSignal<Drag>,
    /// Pinch-to-zoom state (two-finger touch)
    pub pinch_state: RwSignal<Option<crate::components::pinch::PinchState>>,
    /// Locked pinch axis (time vs frequency) — set once per gesture from the
    /// dominant spread direction so zoom snaps to one axis at a time.
    pub pinch_axis: RwSignal<Option<crate::components::pinch::PinchAxis>>,
    /// Direction from the first finger to the second at the start of a pinch, in degrees
    pub pinch_deg: StoredValue<f64>,
    /// The 3D surface while a Shift+drag spins it
    pub spin: StoredValue<Option<Spin>>,
    /// The 3D surface while two fingers spin it
    pub finger_spin: StoredValue<Option<TwoFingerSpin>>,
    /// Label hover animation target (0.0 or 1.0)
    pub label_hover_target: RwSignal<f64>,
    /// Double-tap detection: timestamp of last tap
    pub last_tap_time: RwSignal<f64>,
    /// Double-tap detection: x-position of last tap
    pub last_tap_x: RwSignal<f64>,
    /// Double-tap detection: y-position of last tap
    pub last_tap_y: RwSignal<f64>,
    /// Velocity tracker for inertia scrolling
    pub velocity_tracker: StoredValue<crate::components::inertia::VelocityTracker>,
    /// Generation counter for cancelling inertia animations
    pub inertia_generation: StoredValue<u32>,
    /// Pending annotation hit for Hand tool — deferred to mouseup so panning takes priority
    pub pending_annotation_hit: RwSignal<Option<PendingAnnotationHit>>,
    /// Pending BandFF body click — deferred to mouseup so panning takes priority
    pub pending_band_ff_hit: RwSignal<bool>,
    /// Pending transient selection body click — deferred to mouseup so panning takes priority
    pub pending_selection_hit: RwSignal<bool>,
    /// BirdNET / BattyBirdNET window under a press on the label strip,
    /// selected on mouseup if the press was a click (panning takes priority)
    pub pending_strip_window: RwSignal<Option<f64>>,
    /// Pointer is over a window's label on the strip: shows a pointer cursor
    pub strip_hover: RwSignal<bool>,
}

impl Default for SpectInteraction {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectInteraction {
    pub fn new() -> Self {
        Self {
            drag: RwSignal::new(Drag::None),
            pinch_state: RwSignal::new(None),
            pinch_axis: RwSignal::new(None),
            pinch_deg: StoredValue::new(0.0),
            spin: StoredValue::new(None),
            finger_spin: StoredValue::new(None),
            label_hover_target: RwSignal::new(0.0f64),
            last_tap_time: RwSignal::new(0.0f64),
            last_tap_x: RwSignal::new(0.0f64),
            last_tap_y: RwSignal::new(0.0f64),
            velocity_tracker: StoredValue::new(crate::components::inertia::VelocityTracker::new()),
            inertia_generation: StoredValue::new(0u32),
            pending_annotation_hit: RwSignal::new(None),
            pending_band_ff_hit: RwSignal::new(false),
            pending_selection_hit: RwSignal::new(false),
            pending_strip_window: RwSignal::new(None),
            strip_hover: RwSignal::new(false),
        }
    }
}

/// How far down from the top of the spectrogram a finger can land and still
/// pick a strip label, in CSS pixels. The strip is 16 px tall, under a
/// fingertip; 32 px is closer to a usable touch target.
const STRIP_TOUCH_REACH: f64 = 32.0;

/// How far a finger can slide during a tap on a strip label, in CSS pixels.
/// Mouse clicks allow 3 px.
const TAP_SLOP_TOUCH: f64 = 8.0;

/// The BirdNET / BattyBirdNET window whose label is under the pointer on the
/// strip along the top of the spectrogram (`px_y` in canvas pixels, `t` in
/// seconds). `reach` is how far down the hit area goes: the strip's height
/// for a mouse, more for a finger. Only windows the strip draws count: all
/// with scores, for the method picked in the Calls tab. Those below
/// the minimum confidence can cover most of the strip, so for them the hit
/// area is the strip alone and leaves what is under it to other presses.
/// A window's label covers its cell (`ClassifierRun::cells`),
/// so overlapping windows each have their own part. Returns the window's
/// start, which is how the selection names it.
fn strip_window_at(state: AppState, px_y: f64, t: f64, reach: f64) -> Option<f64> {
    use crate::classifier::summary::{low_match, window_kind, WindowKind};
    if !(0.0..reach).contains(&px_y) || !state.boxes_on_untracked() {
        return None;
    }
    let method = state.call_detection.method().get_untracked().classifier()?;
    let file = state.current_file_id()?;
    let min = crate::classifier::min_confidence_untracked(state, method);
    let key = untrack(|| crate::classifier::run_key(state, file, method));
    state.classifier.results().with_untracked(|m| {
        let run = m.get(&key)?;
        let cells = run.cells();
        let i = crate::classifier::strips::window_at(&cells, t)?;
        let on_strip = px_y < spectrogram_renderer::SPECIES_STRIP_H;
        let drawn = window_kind(run, i, min) != WindowKind::Below
            || (on_strip && low_match(run, i, min).is_some());
        drawn.then(|| run.windows[i].start_s)
    })
}

/// The bird sound box drawn at `t` seconds and `freq` Hz, while the boxes
/// are on the spectrogram.
fn bird_box_at(state: AppState, t: f64, freq: f64) -> Option<(f64, f64)> {
    if !state.boxes_on_untracked() {
        return None;
    }
    crate::classifier::boxes::box_at(t, freq)
}

/// Read the file's Nyquist / max frequency — the ceiling for the freq
/// display range.
fn file_nyquist(state: AppState) -> f64 {
    if state.live_view_shown() {
        crate::canvas::live_waterfall::max_freq()
    } else {
        let files = state.library.files().get_untracked();
        let idx = state.library.current_index().get_untracked();
        idx.and_then(|i| files.get(i))
            .map(|f| f.spectrogram.max_freq)
            .unwrap_or(96_000.0)
    }
}

/// Reset the frequency display range to "auto" (None) so the spectrogram
/// shows 0..Nyquist again. Used for tap-to-reset and double-click on the
/// left axis.
pub fn reset_freq_axis_view(state: AppState) {
    state.view.min_display_freq().set(None);
    state.view.max_display_freq().set(None);
}

/// Smallest width a drag of the band's top or bottom handle leaves the band.
const MIN_DRAGGED_BAND_HZ: f64 = 500.0;

/// The band (lo, hi) after one of its handles is dragged to `freq`, kept
/// inside 0..`file_max_freq`. `None` for a handle that is not a band handle.
///
/// This uses `max` then `min` instead of `f64::clamp`, which panics when its
/// lower bound is above its upper bound. Those bounds cross for a band that
/// is narrower than `MIN_DRAGGED_BAND_HZ` or ends near the file's top, such
/// as a 10-200 Hz whale band or 22.00-22.05 kHz in a 44.1 kHz file. The
/// file's limits win over the minimum width.
pub(crate) fn dragged_band(
    handle: SpectrogramHandle,
    lo: f64,
    hi: f64,
    freq: f64,
    file_max_freq: f64,
) -> Option<(f64, f64)> {
    match handle {
        SpectrogramHandle::BandFfUpper => {
            let new_hi = freq.max(lo + MIN_DRAGGED_BAND_HZ).min(file_max_freq);
            Some((lo, new_hi))
        }
        SpectrogramHandle::BandFfLower => {
            let new_lo = freq.min(hi - MIN_DRAGGED_BAND_HZ).max(0.0);
            Some((new_lo, hi))
        }
        SpectrogramHandle::BandFfMiddle => {
            let bw = hi - lo;
            let delta = freq - (lo + hi) / 2.0;
            let new_lo = (lo + delta).min(file_max_freq - bw).max(0.0);
            Some((new_lo, new_lo + bw))
        }
        _ => None,
    }
}

/// Apply a drag of a band (BandFF) handle. Other handles are ignored. Shared
/// by the spectrogram and the ZC chart.
pub fn apply_band_handle_drag(
    state: AppState,
    handle: SpectrogramHandle,
    freq_at_pointer: f64,
    file_max_freq: f64,
) {
    let lo = state.filter.band_ff_freq_lo().get_untracked();
    let hi = state.filter.band_ff_freq_hi().get_untracked();
    if let Some((new_lo, new_hi)) = dragged_band(handle, lo, hi, freq_at_pointer, file_max_freq) {
        state.move_band_ff_edges(new_lo, new_hi);
    }
}

/// Apply a frequency handle drag (BandFF or HET). Shared by mouse and touch handlers.
pub fn apply_handle_drag(
    state: AppState,
    handle: SpectrogramHandle,
    freq_at_pointer: f64,
    file_max_freq: f64,
) {
    match handle {
        SpectrogramHandle::BandFfUpper
        | SpectrogramHandle::BandFfLower
        | SpectrogramHandle::BandFfMiddle => {
            apply_band_handle_drag(state, handle, freq_at_pointer, file_max_freq);
        }
        SpectrogramHandle::HetCenter => {
            state.transform.het_freq_auto().set(false);
            let clamped = freq_at_pointer.max(1000.0).min(file_max_freq);
            state.transform.het_frequency().set(clamped);
        }
        SpectrogramHandle::HetBandUpper => {
            state.transform.het_cutoff_auto().set(false);
            let het_freq = state.transform.het_frequency().get_untracked();
            let new_cutoff = (freq_at_pointer - het_freq).clamp(1000.0, 30000.0);
            state.transform.het_cutoff().set(new_cutoff);
        }
        SpectrogramHandle::HetBandLower => {
            state.transform.het_cutoff_auto().set(false);
            let het_freq = state.transform.het_frequency().get_untracked();
            let new_cutoff = (het_freq - freq_at_pointer).clamp(1000.0, 30000.0);
            state.transform.het_cutoff().set(new_cutoff);
        }
        SpectrogramHandle::HetCombEdge { lowest_hz, index } => {
            let width = (freq_at_pointer - lowest_hz) / index.max(1) as f64;
            // The steps of the Band width slider.
            let width = (width / 500.0).round() * 500.0;
            state
                .transform
                .het_comb()
                .update(|tuning| *tuning = tuning.with_width(width, lowest_hz));
        }
        SpectrogramHandle::HetCombMove { above_edge_hz } => {
            let edge = ((freq_at_pointer - above_edge_hz) / 100.0).round() * 100.0;
            state
                .transform
                .het_comb()
                .update(|tuning| *tuning = tuning.with_edge(edge));
        }
    }
}

/// Resolve a pointer's pixel-Y into a frequency, given canvas and display state.
/// Shared helper for handle-drag in both mouse and touch handlers.
pub fn resolve_freq_at_pointer(
    px_y: f64,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) -> Option<(f64, f64)> {
    let canvas_el = canvas_ref.get()?;
    let canvas: &HtmlCanvasElement = canvas_el.as_ref();
    let ch = crate::canvas::coord::row_height(&state, canvas.height() as f64);
    let wf_active = state.live_view_shown();
    let file_max_freq = if wf_active {
        crate::canvas::live_waterfall::max_freq()
    } else {
        let files = state.library.files().get_untracked();
        let idx = state.library.current_index().get_untracked();
        idx.and_then(|i| files.get(i))
            .map(|f| f.spectrogram.max_freq)
            .unwrap_or(96_000.0)
    };
    let min_freq_val = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
    let max_freq_val = state
        .view
        .max_display_freq()
        .get_untracked()
        .unwrap_or(file_max_freq);
    let freq = spectrogram_renderer::y_to_freq(px_y, min_freq_val, max_freq_val, ch);
    Some((freq, file_max_freq))
}

/// Perform hand-tool panning given a delta from the drag start.
pub fn apply_hand_pan(
    state: AppState,
    client_x: f64,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    hand_drag_start: (f64, f64),
) {
    let (start_client_x, start_scroll) = hand_drag_start;
    let dx = client_x - start_client_x;
    let Some(canvas_el) = canvas_ref.get() else {
        return;
    };
    let canvas: &HtmlCanvasElement = canvas_el.as_ref();
    let cw = canvas.width() as f64;
    if cw == 0.0 {
        return;
    }
    let files = state.library.files().get_untracked();
    let idx = state.library.current_index().get_untracked();
    let file = idx.and_then(|i| files.get(i));
    let timeline = state.timeline.active().get_untracked();
    let waterfall_active = state.live_view_shown();
    let time_res = if waterfall_active {
        crate::canvas::live_waterfall::time_resolution()
    } else if let Some(ref tl) = timeline {
        tl.primary_segment()
            .and_then(|s| files.get(s.file_index))
            .map(|f| f.spectrogram.time_resolution)
            .unwrap_or(1.0)
    } else {
        file.as_ref()
            .map(|f| f.spectrogram.time_resolution)
            .unwrap_or(1.0)
    };
    let zoom = state.view.zoom_level().get_untracked();
    let visible_time = viewport::visible_time(cw, zoom, time_res);
    let dt = -(dx / cw) * visible_time;
    state.suspend_follow();

    let new_scroll = if waterfall_active {
        // Bound panning to what the circular buffer actually holds: can't go
        // earlier than the oldest retained column, can't go past the live edge.
        let total_time = crate::canvas::live_waterfall::total_time();
        let oldest = crate::canvas::live_waterfall::oldest_time();
        let max_scroll = (total_time - visible_time).max(oldest);
        let s = (start_scroll + dt).clamp(oldest, max_scroll);
        // Panning to (or near) the live edge re-engages auto-follow immediately
        // so the view keeps scrolling with incoming audio. Panning back into
        // history pushes the snap-back 2s out so a release between gestures
        // doesn't yank the view to "now".
        if s >= max_scroll - visible_time * 0.05 {
            state.resume_waterfall_follow();
        } else {
            state.suspend_waterfall_follow(2000.0);
        }
        s
    } else {
        let duration = if let Some(ref tl) = timeline {
            tl.total_duration_secs
        } else {
            file.as_ref()
                .map(|f| f.audio.duration_secs)
                .unwrap_or(f64::MAX)
        };
        let here_fraction = state.here_fraction_untracked();
        viewport::clamp_scroll_for_mode(start_scroll + dt, duration, visible_time, here_fraction)
    };
    state.view.scroll_offset().set(new_scroll);
}

/// What a pinch that zooms time starts from: seconds in a column, the duration,
/// and whether the view follows live sound.
pub fn time_pinch_start(state: AppState) -> (f64, f64, bool) {
    if state.live_view_shown() {
        use crate::canvas::live_waterfall as live;
        let tr = live::time_resolution();
        // No pan in the last seconds.
        let following = state.mic.scroll_user_pan_until().get_untracked() <= js_sys::Date::now();
        return (tr, live::total_columns() as f64 * tr, following);
    }
    let open = state.library.current_index().get_untracked();
    state.library.files().with_untracked(|files| {
        open.and_then(|i| files.get(i))
            .map_or((1.0, f64::MAX, false), |f| {
                (f.spectrogram.time_resolution, f.audio.duration_secs, false)
            })
    })
}

/// Sets the zoom and scroll that a pinch gives.
pub fn apply_time_pinch(
    state: AppState,
    ps: &crate::components::pinch::PinchState,
    new_zoom: f64,
    new_scroll: f64,
    canvas_w: f64,
) {
    if !state.live_view_shown() {
        if crate::view_zoom::zoom_at_playhead(state, new_zoom) {
            return;
        }
        state.suspend_follow();
        state.view.zoom_level().set(new_zoom);
        state.view.scroll_offset().set(new_scroll);
        return;
    }
    // Live: zoom, but never jump to the start or slip into empty space. If we
    // were following the live edge, stay butted against it and keep scrolling;
    // if we were parked in history, anchor-zoom in place. In both cases clamp
    // inside the retained buffer.
    state.view.zoom_level().set(new_zoom);
    let now = crate::canvas::live_waterfall::total_time();
    let oldest = crate::canvas::live_waterfall::oldest_time();
    let visible_time = viewport::visible_time(canvas_w, new_zoom, ps.time_res);
    let edge = (now - visible_time).max(oldest).max(0.0);
    if ps.was_following {
        state.mic.recording_target_scroll().set(edge);
        state.view.scroll_offset().set(edge);
        state.resume_waterfall_follow();
    } else {
        let lo = oldest.min(edge);
        state.view.scroll_offset().set(new_scroll.clamp(lo, edge));
        state.suspend_waterfall_follow(2000.0);
    }
}

/// Apply annotation resize based on which handle is being dragged.
pub fn apply_annotation_resize(
    state: AppState,
    ann_id: AnnotationId,
    handle: crate::state::ResizeHandlePosition,
    time: f64,
    freq: f64,
) {
    use crate::state::ResizeHandlePosition::*;

    let Some(file_id) = state.current_file_id() else {
        return;
    };
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(file_id) {
            if let Some(ann) = set.annotations.iter_mut().find(|a| a.id == ann_id) {
                if let crate::annotations::AnnotationKind::Region(ref mut r) = ann.kind {
                    match handle {
                        Left => r.time_start = time.min(r.time_end - 0.0001),
                        Right => r.time_end = time.max(r.time_start + 0.0001),
                        Top => {
                            if r.freq_high.is_some() {
                                let lo = r.freq_low.unwrap_or(0.0);
                                r.freq_high = Some(freq.max(lo + 100.0));
                            }
                        }
                        Bottom => {
                            if r.freq_low.is_some() {
                                let hi = r.freq_high.unwrap_or(f64::MAX);
                                r.freq_low = Some(freq.min(hi - 100.0));
                            }
                        }
                        TopLeft => {
                            r.time_start = time.min(r.time_end - 0.0001);
                            if r.freq_high.is_some() {
                                let lo = r.freq_low.unwrap_or(0.0);
                                r.freq_high = Some(freq.max(lo + 100.0));
                            }
                        }
                        TopRight => {
                            r.time_end = time.max(r.time_start + 0.0001);
                            if r.freq_high.is_some() {
                                let lo = r.freq_low.unwrap_or(0.0);
                                r.freq_high = Some(freq.max(lo + 100.0));
                            }
                        }
                        BottomLeft => {
                            r.time_start = time.min(r.time_end - 0.0001);
                            if r.freq_low.is_some() {
                                let hi = r.freq_high.unwrap_or(f64::MAX);
                                r.freq_low = Some(freq.min(hi - 100.0));
                            }
                        }
                        BottomRight => {
                            r.time_end = time.max(r.time_start + 0.0001);
                            if r.freq_low.is_some() {
                                let hi = r.freq_high.unwrap_or(f64::MAX);
                                r.freq_low = Some(freq.min(hi - 100.0));
                            }
                        }
                    }
                }
            }
        }
    });
}

// ── Pointer capture helper ────────────────────────────────────────────────

/// Call setPointerCapture on the event target so that pointermove/pointerup
/// continue to fire even when the cursor leaves the canvas (e.g. into the
/// toolbar, sidebar, or off-window).
fn capture_pointer(ev: &PointerEvent) {
    if let Some(target) = ev.target() {
        if let Ok(el) = target.dyn_into::<web_sys::Element>() {
            let _ = el.set_pointer_capture(ev.pointer_id());
        }
    }
}

// ── Pointer event handlers ───────────────────────────────────────────────────

pub fn on_pointerdown(
    ev: PointerEvent,
    ix: SpectInteraction,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) {
    if ev.button() != 0 {
        return;
    }
    // When viewport is pinch-zoomed, let the browser handle all gestures so
    // the user can zoom back out via native pinch.
    if state.status.viewport_zoomed().get_untracked() {
        return;
    }

    state.interaction.pointer_is_down().set(true);
    ix.drag.set(Drag::None);

    // Shift+press moves the nearest edge of the selection, or of the band
    // when the band has the focus, with either tool. In 3D a Shift+drag
    // turns the picture, so there the edge moves at the end of a click.
    if !untrack(|| crate::view_3d::shown(state)) && shift_press(&ev, ix, canvas_ref, state) {
        state.interaction.is_dragging().set(true);
        capture_pointer(&ev);
        ev.prevent_default();
        return;
    }

    // Check for annotation resize handle drag first (selected annotations take
    // priority over BandFF/HET handles when they overlap). Skipped when annotations are hidden.
    if state.annotations.visible().get_untracked() {
        if let Some((ref ann_id, handle_pos)) = state.annotations.hover_handle().get_untracked() {
            // Check if the annotation is locked
            let Some(file_id) = state.current_file_id() else {
                return;
            };
            let store = state.annotations.store().get_untracked();
            let locked = store
                .get(file_id)
                .and_then(|set| set.annotations.iter().find(|a| a.id == *ann_id))
                .and_then(|a| match &a.kind {
                    crate::annotations::AnnotationKind::Region(r) => Some(r.is_locked()),
                    _ => None,
                })
                .unwrap_or(false);

            if !locked {
                // Snapshot for undo
                let snapshot = store.get(file_id).cloned();
                state.annotations.undo_stack().update(|stack| {
                    stack.push_undo(UndoEntry { file_id, snapshot });
                });
                // Store original bounds
                if let Some(set) = store.get(file_id) {
                    if let Some(a) = set.annotations.iter().find(|a| a.id == *ann_id) {
                        if let crate::annotations::AnnotationKind::Region(ref r) = a.kind {
                            state.annotations.drag_original().set(Some((
                                r.time_start,
                                r.time_end,
                                r.freq_low,
                                r.freq_high,
                            )));
                        }
                    }
                }
                state
                    .annotations
                    .drag_handle()
                    .set(Some((ann_id.clone(), handle_pos)));
                state.interaction.is_dragging().set(true);
                capture_pointer(&ev);
                ev.prevent_default();
                return;
            }
        }
    }

    // Check for spec handle drag (BandFF or HET — takes priority over axis/tool drags)
    // BandFF handles only start drag when clicking within the center handle zone.
    if let Some(handle) = state.interaction.spec_hover_handle().get_untracked() {
        let allow_drag = if handle.is_band_ff() {
            if let Some((px_x, _, _, _)) = pointer_to_xtf(
                ev.client_x() as f64,
                ev.client_y() as f64,
                canvas_ref,
                &state,
            ) {
                if let Some(canvas_el) = canvas_ref.get() {
                    let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                    is_in_band_ff_drag_zone(px_x, canvas.width() as f64)
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            true // HET handles are only hit where they can be dragged
        };
        if allow_drag {
            state.interaction.spec_drag_handle().set(Some(handle));
            state.interaction.is_dragging().set(true);
            capture_pointer(&ev);
            ev.prevent_default();
            return;
        }
    }

    // The left edge used to be a freq-axis viewport-pan zone, cued by the now-
    // removed hover markers. That zone is retired with them: the left edge falls
    // through to the normal pan/drag below like the rest of the spectrogram.
    // Frequency navigation now lives on the sibling BandGutter.

    // Time-axis selection moved out to the <TimeGutter/> strip; the
    // bottom pixels of the spectrogram canvas no longer have special
    // gesture meaning.

    // Check for annotation body, transient selection body, and BandFF body clicks.
    // Priority: annotation > selection > BandFF. All deferred to pointer-up so panning takes priority.
    ix.pending_band_ff_hit.set(false);
    ix.pending_selection_hit.set(false);
    ix.pending_strip_window.set(None);
    if state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand {
        if let Some((_, px_y, t, _)) = pointer_to_xtf(
            ev.client_x() as f64,
            ev.client_y() as f64,
            canvas_ref,
            &state,
        ) {
            let reach = if ev.pointer_type() == "touch" {
                STRIP_TOUCH_REACH
            } else {
                spectrogram_renderer::SPECIES_STRIP_H
            };
            ix.pending_strip_window
                .set(strip_window_at(state, px_y, t, reach));
        }
        if let Some((px_x, px_y, t, freq)) = pointer_to_xtf(
            ev.client_x() as f64,
            ev.client_y() as f64,
            canvas_ref,
            &state,
        ) {
            let file_idx = state.library.current_index().get_untracked().unwrap_or(0);
            let files = state.library.files().get_untracked();
            let file = files.get(file_idx);
            let file_max_freq = file.map(|f| f.spectrogram.max_freq).unwrap_or(96_000.0);
            let min_freq = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
            let max_freq = state
                .view
                .max_display_freq()
                .get_untracked()
                .unwrap_or(file_max_freq);

            // Check annotation body first (highest priority; skipped when annotations are hidden)
            let mut hit_annotation = false;
            if state.annotations.visible().get_untracked() {
                let store = state.annotations.store().get_untracked();
                if let Some(set) = state.file_id_at(file_idx).and_then(|id| store.get(id)) {
                    if let Some(canvas_el) = canvas_ref.get() {
                        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                        let cw = canvas.width() as f64;
                        let ch = crate::canvas::coord::row_height(&state, canvas.height() as f64);
                        let scroll = state.view.scroll_offset().get_untracked();
                        let time_res = file.map(|f| f.spectrogram.time_resolution).unwrap_or(1.0);
                        let zoom = state.view.zoom_level().get_untracked();

                        if let Some(hit_id) = hit_test_annotation_body(
                            set,
                            px_x,
                            px_y,
                            min_freq,
                            max_freq,
                            scroll,
                            time_res,
                            zoom,
                            cw,
                            ch,
                            untrack(|| crate::view_3d::floor(state, cw, ch)).as_ref(),
                        ) {
                            let ctrl = ev.ctrl_key() || ev.meta_key();
                            ix.pending_annotation_hit
                                .set(Some(PendingAnnotationHit { id: hit_id, ctrl }));
                            hit_annotation = true;
                        }
                    }
                }
            }

            if !hit_annotation {
                // Check transient selection body (priority over BandFF)
                if let Some(sel) = state.interaction.selection().get_untracked() {
                    if point_in_selection(&sel, t, freq) {
                        ix.pending_selection_hit.set(true);
                    } else {
                        // Check BandFF body click
                        if let Some(canvas_el) = canvas_ref.get() {
                            let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                            let ch =
                                crate::canvas::coord::row_height(&state, canvas.height() as f64);
                            let band_ff_lo = state.filter.band_ff_freq_lo().get_untracked();
                            let band_ff_hi = state.filter.band_ff_freq_hi().get_untracked();
                            if hit_test_band_ff_body(
                                px_y, band_ff_lo, band_ff_hi, min_freq, max_freq, ch,
                            ) {
                                ix.pending_band_ff_hit.set(true);
                            }
                        }
                    }
                } else {
                    // No selection — check BandFF body click
                    if let Some(canvas_el) = canvas_ref.get() {
                        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                        let ch = crate::canvas::coord::row_height(&state, canvas.height() as f64);
                        let band_ff_lo = state.filter.band_ff_freq_lo().get_untracked();
                        let band_ff_hi = state.filter.band_ff_freq_hi().get_untracked();
                        if hit_test_band_ff_body(
                            px_y, band_ff_lo, band_ff_hi, min_freq, max_freq, ch,
                        ) {
                            ix.pending_band_ff_hit.set(true);
                        }
                    }
                }
            }
        }
    }

    // Click on empty area deselects annotations and clears focus (unless modifier held)
    // For Hand tool: defer to mouseup so panning isn't blocked
    if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand
        && !ev.ctrl_key()
        && !ev.meta_key()
        && !ev.shift_key()
    {
        let ids = state.annotations.selected_ids().get_untracked();
        if !ids.is_empty() {
            state.annotations.selected_ids().set(Vec::new());
        }
        state.interaction.active_focus().set(None);
    }

    // Shift+drag tilts or spins the 3D picture, with either tool.
    if ev.shift_key() && untrack(|| crate::view_3d::shown(state)) {
        ix.drag.set(Drag::Turn3d {
            client_x: ev.client_x() as f64,
            client_y: ev.client_y() as f64,
            tilt: state.spect.tilt_3d().get_untracked(),
            way: Turn3d::Undecided,
        });
        state.interaction.is_dragging().set(true);
        capture_pointer(&ev);
        return;
    }

    match state.interaction.canvas_tool().get_untracked() {
        CanvasTool::Hand => {
            state.interaction.is_dragging().set(true);
            ix.drag.set(Drag::pan(ev.client_x() as f64, state));
        }
        CanvasTool::Selection => {
            if let Some((_, _, t, f)) = pointer_to_xtf(
                ev.client_x() as f64,
                ev.client_y() as f64,
                canvas_ref,
                &state,
            ) {
                state.interaction.is_dragging().set(true);
                ix.drag.set(Drag::Select { t, f });
                state.interaction.selection().set(None);
            }
        }
    }

    // Capture pointer so drag continues even when cursor leaves the canvas
    if state.interaction.is_dragging().get_untracked() {
        capture_pointer(&ev);
    }
}

pub fn on_pointermove(
    ev: PointerEvent,
    ix: SpectInteraction,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) {
    let drag = ix.drag.get_untracked();
    if let Drag::Turn3d {
        client_x,
        client_y,
        tilt,
        way,
    } = drag
    {
        let (dx, dy) = (
            ev.client_x() as f64 - client_x,
            ev.client_y() as f64 - client_y,
        );
        let now = match way {
            Turn3d::Undecided if dx.abs().max(dy.abs()) < 3.0 => return,
            Turn3d::Undecided if dx.abs() > dy.abs() => Turn3d::Spin,
            Turn3d::Undecided => Turn3d::Tilt,
            way => way,
        };
        if now != way {
            ix.drag.set(Drag::Turn3d {
                client_x,
                client_y,
                tilt,
                way: now,
            });
            if now == Turn3d::Spin {
                let at = on_picture(canvas_ref, client_x, client_y);
                ix.spin.set_value(Some(Spin::start(at)));
            }
        }
        if now == Turn3d::Spin {
            ix.spin.with_value(|spin| {
                if let Some(spin) = spin {
                    spin.drag(dx, dy);
                }
            });
        } else {
            crate::view_3d::drag_tilt(state, tilt, dy);
        }
        return;
    }
    if let Some((px_x, px_y, t, f)) = pointer_to_xtf(
        ev.client_x() as f64,
        ev.client_y() as f64,
        canvas_ref,
        &state,
    ) {
        // Always track hover position
        state.interaction.mouse_freq().set(Some(f));
        state.interaction.mouse_canvas_x().set(px_x);
        state.interaction.cursor_time().set(Some(t));
        let on_strip =
            strip_window_at(state, px_y, t, spectrogram_renderer::SPECIES_STRIP_H).is_some();
        if ix.strip_hover.get_untracked() != on_strip {
            ix.strip_hover.set(on_strip);
        }
        // The bird sound box under a mouse shows its card. A finger has no
        // hover; a tap picks the box instead (on_pointerup).
        let hover = (ev.pointer_type() == "mouse" && !on_strip)
            .then(|| bird_box_at(state, t, f))
            .flatten();
        if state.call_detection.hover_box().get_untracked() != hover {
            state.call_detection.hover_box().set(hover);
        }

        // Update label hover target + in-label-area state. (Time-axis
        // interactions live on the sibling <TimeGutter/> now.)
        let in_label_area = px_x < LABEL_AREA_WIDTH;
        if in_label_area && !state.interaction.mouse_in_label_area().get_untracked() {
            note_label_area(ev.current_target());
        }
        state.interaction.mouse_in_label_area().set(in_label_area);
        let current_target = ix.label_hover_target.get_untracked();
        let new_target = if in_label_area { 1.0 } else { 0.0 };
        if current_target != new_target {
            ix.label_hover_target.set(new_target);
        }

        if state.interaction.is_dragging().get_untracked() {
            if let Drag::Extend(extend) = drag {
                shift_extend::show(state, extend.to(t, f));
                return;
            }

            // Spec handle drag takes priority
            if let Some(handle) = state.interaction.spec_drag_handle().get_untracked() {
                if let Some((freq_at_mouse, file_max_freq)) =
                    resolve_freq_at_pointer(px_y, canvas_ref, state)
                {
                    apply_handle_drag(state, handle, freq_at_mouse, file_max_freq);
                }
                return;
            }

            // Annotation resize handle drag takes second priority
            if let Some((ref ann_id, handle_pos)) = state.annotations.drag_handle().get_untracked()
            {
                apply_annotation_resize(state, ann_id.clone(), handle_pos, t, f);
                return;
            }

            match (state.interaction.canvas_tool().get_untracked(), drag) {
                (CanvasTool::Hand, Drag::Pan { client_x, scroll }) => {
                    apply_hand_pan(state, ev.client_x() as f64, canvas_ref, (client_x, scroll));
                }
                (CanvasTool::Selection, Drag::Select { t: t0, f: f0 }) => {
                    state.interaction.selection().set(Some(Selection {
                        time_start: t0.min(t),
                        time_end: t0.max(t),
                        freq_low: Some(f0.min(f)),
                        freq_high: Some(f0.max(f)),
                    }));
                }
                _ => {}
            }
        } else {
            // Not dragging — do spec handle hover detection (BandFF + HET)
            // Skip handle hover when in label area (to allow axis drag)
            if !in_label_area {
                if let Some((_, file_max_freq)) = resolve_freq_at_pointer(px_y, canvas_ref, state) {
                    let min_freq_val = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
                    let max_freq_val = state
                        .view
                        .max_display_freq()
                        .get_untracked()
                        .unwrap_or(file_max_freq);
                    let canvas_el = canvas_ref.get();
                    if let Some(canvas_el) = canvas_el {
                        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                        let cw = canvas.width() as f64;
                        let ch = crate::canvas::coord::row_height(&state, canvas.height() as f64);
                        let band_ff_focused = state.interaction.active_focus().get_untracked()
                            == Some(ActiveFocus::FrequencyFocus);
                        let handle = hit_test_spec_handles(
                            &state,
                            (px_x, px_y),
                            cw,
                            min_freq_val,
                            max_freq_val,
                            ch,
                            8.0,
                            band_ff_focused,
                            false,
                        );
                        state.interaction.spec_hover_handle().set(handle);

                        // Annotation resize handle hover detection (only when annotations have focus and are visible)
                        let annotations_focused = state.interaction.active_focus().get_untracked()
                            == Some(ActiveFocus::Annotations)
                            && state.annotations.visible().get_untracked();
                        let selected_ids = state.annotations.selected_ids().get_untracked();
                        if annotations_focused && !selected_ids.is_empty() {
                            let file_idx =
                                state.library.current_index().get_untracked().unwrap_or(0);
                            let store = state.annotations.store().get_untracked();
                            if let Some(set) =
                                state.file_id_at(file_idx).and_then(|id| store.get(id))
                            {
                                let scroll = state.view.scroll_offset().get_untracked();
                                let files = state.library.files().get_untracked();
                                let time_res = files
                                    .get(file_idx)
                                    .map(|f| f.spectrogram.time_resolution)
                                    .unwrap_or(1.0);
                                let zoom = state.view.zoom_level().get_untracked();
                                let ann_handle = hit_test_annotation_handles(
                                    set,
                                    &selected_ids,
                                    px_x,
                                    px_y,
                                    min_freq_val,
                                    max_freq_val,
                                    scroll,
                                    time_res,
                                    zoom,
                                    cw,
                                    ch,
                                    crate::canvas::hit_test::ANNOTATION_HANDLE_HIT_RADIUS,
                                );
                                state.annotations.hover_handle().set(ann_handle);
                            } else {
                                state.annotations.hover_handle().set(None);
                            }
                        } else {
                            state.annotations.hover_handle().set(None);
                        }
                    }
                }
            } else {
                state.interaction.spec_hover_handle().set(None);
                state.annotations.hover_handle().set(None);
            }
        }
    }
}

pub fn on_pointerleave(_ev: PointerEvent, ix: SpectInteraction, state: AppState) {
    ix.strip_hover.set(false);
    if state.call_detection.hover_box().get_untracked().is_some() {
        state.call_detection.hover_box().set(None);
    }
    // When pointer is captured (during a drag), pointerleave won't normally fire.
    // But if it does somehow, preserve drag state so the gesture isn't interrupted.
    if state.interaction.is_dragging().get_untracked() {
        return;
    }

    state.interaction.pointer_is_down().set(false);
    state.interaction.mouse_freq().set(None);
    state.interaction.mouse_in_label_area().set(false);
    state.interaction.cursor_time().set(None);
    ix.label_hover_target.set(0.0);
    state.interaction.spec_hover_handle().set(None);
    state.annotations.hover_handle().set(None);
    ix.pending_annotation_hit.set(None);
}

/// A point of the window in px from the top left corner of the canvas.
fn on_picture(
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    client_x: f64,
    client_y: f64,
) -> Option<(f64, f64)> {
    let canvas = canvas_ref.get_untracked()?;
    let rect = canvas.get_bounding_client_rect();
    Some((client_x - rect.left(), client_y - rect.top()))
}

/// Ends a Shift+drag in 3D. A surface that was spun swings back.
fn end_turn_3d(ix: SpectInteraction, state: AppState, way: Turn3d) {
    ix.drag.set(Drag::None);
    ix.spin.set_value(None);
    if way == Turn3d::Tilt {
        crate::view_3d::save_tilt(state);
    }
}

/// The browser ended a drag, for example because the window lost the focus. There is no
/// `pointerup` then. (After a usual `pointerup` this comes too, and finds nothing to do.)
pub fn on_lostpointercapture(ix: SpectInteraction, state: AppState) {
    if let Drag::Turn3d { way, .. } = ix.drag.get_untracked() {
        end_turn_3d(ix, state, way);
        state.interaction.is_dragging().set(false);
        state.interaction.pointer_is_down().set(false);
    }
}

pub fn on_pointerup(
    ev: PointerEvent,
    ix: SpectInteraction,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) {
    state.interaction.pointer_is_down().set(false);
    if !state.interaction.is_dragging().get_untracked() {
        return;
    }

    let drag = ix.drag.get_untracked();
    if let Drag::Turn3d { way, .. } = drag {
        end_turn_3d(ix, state, way);
        let moved = way != Turn3d::Undecided;
        // Shift+click without moving moves an edge, as in the flat view. With
        // nothing to extend it is a click of the Hand tool, below.
        let extended = !moved && shift_press(&ev, ix, canvas_ref, state);
        if extended {
            if matches!(ix.drag.get_untracked(), Drag::Extend(_)) {
                ix.drag.set(Drag::None);
                follow_selection_with_band(state);
            }
            state.interaction.spec_drag_handle().set(None);
        }
        if moved || extended || state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand
        {
            state.interaction.is_dragging().set(false);
            ix.pending_annotation_hit.set(None);
            ix.pending_band_ff_hit.set(false);
            ix.pending_selection_hit.set(false);
            ix.pending_strip_window.set(None);
            return;
        }
    }

    if matches!(drag, Drag::Extend(_)) {
        ix.drag.set(Drag::None);
        state.interaction.is_dragging().set(false);
        follow_selection_with_band(state);
        return;
    }

    // End HET/BandFF handle drag
    if state
        .interaction
        .spec_drag_handle()
        .get_untracked()
        .is_some()
    {
        state.interaction.spec_drag_handle().set(None);
        state.interaction.is_dragging().set(false);
        return;
    }

    // End annotation resize handle drag
    if let Some((ref ann_id, _)) = state.annotations.drag_handle().get_untracked() {
        if let Some(file_id) = state.current_file_id() {
            let now = js_sys::Date::new_0()
                .to_iso_string()
                .as_string()
                .unwrap_or_default();
            state.annotations.store().update(|store| {
                if let Some(set) = store.get_mut(file_id) {
                    if let Some(a) = set.annotations.iter_mut().find(|a| a.id == *ann_id) {
                        a.modified_at = now;
                    }
                }
            });
        }
        state.annotations.dirty().set(true);
        state.annotations.drag_handle().set(None);
        state.annotations.drag_original().set(None);
        state.interaction.is_dragging().set(false);
        return;
    }

    state.interaction.is_dragging().set(false);

    if state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand {
        // A press that started no pan is not a click.
        let dx = drag
            .press_x()
            .map_or(f64::INFINITY, |x| (ev.client_x() as f64 - x).abs());
        let was_click = dx < 3.0;
        let strip_tap = ix
            .pending_strip_window
            .get_untracked()
            .filter(|_| was_click || (ev.pointer_type() == "touch" && dx < TAP_SLOP_TOUCH));

        // A click or tap on a bird sound box picks it (its card stays up); one
        // elsewhere puts the card away.
        if was_click || (ev.pointer_type() == "touch" && dx < TAP_SLOP_TOUCH) {
            let picked = strip_tap
                .is_none()
                .then(|| {
                    pointer_to_xtf(
                        ev.client_x() as f64,
                        ev.client_y() as f64,
                        canvas_ref,
                        &state,
                    )
                    .and_then(|(_, _, t, f)| bird_box_at(state, t, f))
                })
                .flatten();
            if state.call_detection.picked_box().get_untracked() != picked {
                state.call_detection.picked_box().set(picked);
            }
            // The sidebar shows the pulse that is clicked.
            let at = pointer_to_xtf(
                ev.client_x() as f64,
                ev.client_y() as f64,
                canvas_ref,
                &state,
            );
            if let Some((_, _, t, _)) = at {
                crate::region::pulses::clicked(state, t);
                crate::call_figures::clicked(state, t);
            }
        }
        if let Some(i) = strip_tap {
            // A label on the strip is drawn over everything else, so it wins.
            state.call_detection.selected_window().set(Some(i));
        } else if was_click {
            if let Some(PendingAnnotationHit { id: hit_id, ctrl }) =
                ix.pending_annotation_hit.get_untracked()
            {
                if ctrl {
                    state.annotations.selected_ids().update(|ids| {
                        if let Some(pos) = ids.iter().position(|id| *id == hit_id) {
                            ids.remove(pos);
                        } else {
                            ids.push(hit_id.clone());
                        }
                    });
                } else {
                    state.annotations.selected_ids().set(vec![hit_id.clone()]);
                }
                state.annotations.last_clicked_id().set(Some(hit_id));
                state
                    .interaction
                    .active_focus()
                    .set(Some(ActiveFocus::Annotations));
            } else if ix.pending_selection_hit.get_untracked() {
                // Deferred transient selection body click-to-refocus
                state
                    .interaction
                    .active_focus()
                    .set(Some(ActiveFocus::TransientSelection));
            } else if ix.pending_band_ff_hit.get_untracked() {
                // Deferred BandFF body click-to-select
                state
                    .interaction
                    .active_focus()
                    .set(Some(ActiveFocus::FrequencyFocus));
            } else {
                // Click on empty area deselects annotations and clears focus
                if !ev.ctrl_key() && !ev.meta_key() && !ev.shift_key() {
                    let ids = state.annotations.selected_ids().get_untracked();
                    if !ids.is_empty() {
                        state.annotations.selected_ids().set(Vec::new());
                    }
                    state.interaction.active_focus().set(None);
                }
            }
            // While playing or paused, the playhead goes to the press.
            if !ev.ctrl_key() && !ev.meta_key() && !ev.shift_key() {
                press_time(ev.client_x(), ev.client_y(), canvas_ref, state);
            }
        }

        ix.pending_annotation_hit.set(None);
        ix.pending_band_ff_hit.set(false);
        ix.pending_selection_hit.set(false);
        ix.pending_strip_window.set(None);
        return;
    }
    if state.interaction.canvas_tool().get_untracked() != CanvasTool::Selection {
        return;
    }
    if let Some((_, _, t, f)) = pointer_to_xtf(
        ev.client_x() as f64,
        ev.client_y() as f64,
        canvas_ref,
        &state,
    ) {
        let Drag::Select { t: t0, f: f0 } = drag else {
            return;
        };
        let sel = Selection {
            time_start: t0.min(t),
            time_end: t0.max(t),
            freq_low: Some(f0.min(f)),
            freq_high: Some(f0.max(f)),
        };
        if sel.time_end - sel.time_start > 0.0001 {
            state.interaction.selection().set(Some(sel));
            state
                .interaction
                .active_focus()
                .set(Some(ActiveFocus::TransientSelection));
            follow_selection_with_band(state);
        } else {
            state.interaction.selection().set(None);
            // A press without a drag. The sidebar shows the pulse there.
            crate::region::pulses::clicked(state, t);
            crate::call_figures::clicked(state, t);
        }
    }
}

/// Sets the HFR band to the selection's frequencies, when the setting for it
/// is on.
fn follow_selection_with_band(state: AppState) {
    if !state.annotations.selection_auto_focus().get_untracked() {
        return;
    }
    let sel = state.interaction.selection().get_untracked();
    if let Some((lo, hi)) = sel.and_then(|s| s.freq_low.zip(s.freq_high)) {
        if hi - lo > 100.0 {
            state.set_band_ff_range(lo, hi);
        }
    }
}

/// Starts a Shift+press and moves the edge nearest the pointer: of the
/// selection (the drag goes on as `Drag::Extend`), or with nothing
/// selected, of the band that has the focus (through its drag handle).
/// `false` when there is neither, or for a finger.
fn shift_press(
    ev: &PointerEvent,
    ix: SpectInteraction,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) -> bool {
    if !ev.shift_key() || ev.pointer_type() == "touch" {
        return false;
    }
    let Some((_, px_y, t, f)) = pointer_to_xtf(
        ev.client_x() as f64,
        ev.client_y() as f64,
        canvas_ref,
        &state,
    ) else {
        return false;
    };
    if let Some(sel) = shift_extend::selection_for_press(state, ev) {
        let Some((per_sec, per_hz)) = crate::canvas::coord::px_per_sec_and_hz(canvas_ref, &state)
        else {
            return false;
        };
        let extend = SelectionExtend::at_point(sel, t, f, per_sec, per_hz);
        shift_extend::show(state, extend.to(t, f));
        ix.drag.set(Drag::Extend(extend));
        return true;
    }
    if state.interaction.active_focus().get_untracked() != Some(ActiveFocus::FrequencyFocus) {
        return false;
    }
    let (Some((lo, hi)), Some((freq, file_max_freq))) = (
        state.band_ff_range_untracked(),
        resolve_freq_at_pointer(px_y, canvas_ref, state),
    ) else {
        return false;
    };
    let handle = if shift_extend::far_edge(lo, hi, freq) == lo {
        SpectrogramHandle::BandFfUpper
    } else {
        SpectrogramHandle::BandFfLower
    };
    state.interaction.spec_drag_handle().set(Some(handle));
    apply_handle_drag(state, handle, freq, file_max_freq);
    true
}

pub fn on_dblclick(ev: MouseEvent, canvas_ref: &NodeRef<leptos::html::Canvas>, state: AppState) {
    // Two quick Shift+clicks are two moves of an edge.
    if ev.shift_key() {
        return;
    }
    // Double-click on y-axis: reset the frequency display range to
    // 0..Nyquist (same as a tap). The band gutter owns "select all
    // frequencies" (HFR) now; this axis is a viewport control.
    if let Some((px_x, px_y, _, _)) = pointer_to_xtf(
        ev.client_x() as f64,
        ev.client_y() as f64,
        canvas_ref,
        &state,
    ) {
        if px_x < LABEL_AREA_WIDTH && !PictureXform::of_view_now(state).mode {
            reset_freq_axis_view(state);
            ev.prevent_default();
            return;
        }
        // Double-click time-axis-select-all now lives on the TimeGutter.
        let _ = px_y;
    }

    // Double-click inside a transient selection: promote it to an annotation and open label edit.
    if let Some(sel) = state.interaction.selection().get_untracked() {
        if let Some((_, _, t, freq)) = pointer_to_xtf(
            ev.client_x() as f64,
            ev.client_y() as f64,
            canvas_ref,
            &state,
        ) {
            if point_in_selection(&sel, t, freq) {
                crate::components::overflow_menu::annotate_selection(&state);
                ev.prevent_default();
                return;
            }
            // Outside selection: clear it (existing behavior)
            state.interaction.last_selection().set(Some(sel));
            state.interaction.selection().set(None);
            if state.interaction.active_focus().get_untracked()
                == Some(ActiveFocus::TransientSelection)
            {
                state.interaction.active_focus().set(None);
            }
            ev.prevent_default();
            return;
        }
    }

    // Double-click inside an annotation body: enter label edit for that annotation.
    if state.annotations.visible().get_untracked() {
        if let Some((px_x, px_y, _, _)) = pointer_to_xtf(
            ev.client_x() as f64,
            ev.client_y() as f64,
            canvas_ref,
            &state,
        ) {
            if let Some(canvas_el) = canvas_ref.get() {
                let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                let cw = canvas.width() as f64;
                let ch = crate::canvas::coord::row_height(&state, canvas.height() as f64);
                let file_idx = state.library.current_index().get_untracked().unwrap_or(0);
                let files = state.library.files().get_untracked();
                let file = files.get(file_idx);
                let file_max_freq = file.map(|f| f.spectrogram.max_freq).unwrap_or(96_000.0);
                let min_freq = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
                let max_freq = state
                    .view
                    .max_display_freq()
                    .get_untracked()
                    .unwrap_or(file_max_freq);
                let scroll = state.view.scroll_offset().get_untracked();
                let time_res = file.map(|f| f.spectrogram.time_resolution).unwrap_or(1.0);
                let zoom = state.view.zoom_level().get_untracked();
                let store = state.annotations.store().get_untracked();
                if let Some(set) = state.file_id_at(file_idx).and_then(|id| store.get(id)) {
                    if let Some(hit_id) = hit_test_annotation_body(
                        set,
                        px_x,
                        px_y,
                        min_freq,
                        max_freq,
                        scroll,
                        time_res,
                        zoom,
                        cw,
                        ch,
                        untrack(|| crate::view_3d::floor(state, cw, ch)).as_ref(),
                    ) {
                        let is_locked = set
                            .annotations
                            .iter()
                            .find(|a| a.id == hit_id)
                            .and_then(|a| match &a.kind {
                                crate::annotations::AnnotationKind::Region(r) => {
                                    Some(r.is_locked())
                                }
                                _ => None,
                            })
                            .unwrap_or(false);
                        state.annotations.selected_ids().set(vec![hit_id]);
                        state
                            .interaction
                            .active_focus()
                            .set(Some(ActiveFocus::Annotations));
                        if is_locked {
                            state.show_info_toast("Annotation is locked \u{2014} unlock to edit label by double-click");
                        } else {
                            state.annotations.is_new_edit().set(false);
                            state.annotations.editing().set(true);
                        }
                        ev.prevent_default();
                        return;
                    }
                }
            }
        }
    }

    // Double-click on BandFF handle toggles HFR (label area tap handled by finalize_axis_drag)
    if state.band_ff_range_untracked().is_none() {
        return;
    }

    let on_handle = matches!(
        state.interaction.spec_hover_handle().get_untracked(),
        Some(
            SpectrogramHandle::BandFfUpper
                | SpectrogramHandle::BandFfLower
                | SpectrogramHandle::BandFfMiddle
        )
    );
    if on_handle {
        state.toggle_hfr();
        ev.prevent_default();
    }
}

/// Check whether a point (time, freq) falls inside a selection.
fn point_in_selection(sel: &Selection, t: f64, freq: f64) -> bool {
    if t < sel.time_start || t > sel.time_end {
        return false;
    }
    match (sel.freq_low, sel.freq_high) {
        (Some(lo), Some(hi)) => freq >= lo && freq <= hi,
        _ => true, // time-only segment: any freq is inside
    }
}

// ── Touch event handlers ───────────────────────────────────────────────────

pub fn on_touchstart(
    ev: web_sys::TouchEvent,
    ix: SpectInteraction,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) {
    // When viewport is pinch-zoomed, let the browser handle all touch gestures
    // so the user can zoom back out via native pinch.
    if state.status.viewport_zoomed().get_untracked() {
        return;
    }

    // Cancel any ongoing inertia animation immediately
    crate::components::inertia::cancel_inertia(ix.inertia_generation);
    ix.velocity_tracker.update_value(|t| t.reset());

    let touches = ev.touches();
    let n = touches.length();

    // Two-finger: initialize pinch-to-zoom
    if n == 2 {
        ev.prevent_default();
        use crate::components::pinch::{two_finger_axes, PinchState};
        if let Some((mid_x, mid_y, dist_x, dist_y)) = two_finger_axes(&touches) {
            let (time_res, duration, was_following) = time_pinch_start(state);
            let nyquist = file_nyquist(state);
            let initial_min_freq = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
            let initial_max_freq = state
                .view
                .max_display_freq()
                .get_untracked()
                .unwrap_or(nyquist);
            ix.pinch_state.set(Some(PinchState {
                initial_dist_x: dist_x.max(1.0),
                initial_dist_y: dist_y.max(1.0),
                initial_zoom: state.view.zoom_level().get_untracked(),
                initial_scroll: state.view.scroll_offset().get_untracked(),
                initial_mid_client_x: mid_x,
                initial_mid_client_y: mid_y,
                initial_min_freq,
                initial_max_freq,
                nyquist,
                time_res,
                duration,
                here_fraction: state.here_fraction_untracked(),
                was_following,
            }));
            // New gesture — axis is decided on first significant move.
            ix.pinch_axis.set(None);
            ix.finger_spin.set_value(None);
            ix.pinch_deg
                .set_value(two_finger_direction(&touches).unwrap_or(0.0));
        }
        // End any in-progress single-touch gesture
        state.interaction.is_dragging().set(false);
        state.interaction.spec_drag_handle().set(None);
        state.interaction.axis_drag_start_freq().set(None);
        state.interaction.axis_drag_current_freq().set(None);
        return;
    }

    if n != 1 {
        return;
    }
    // Transitioning from 2 to 1 finger — re-anchor pan position
    if ix.pinch_state.get_untracked().is_some() {
        ix.pinch_state.set(None);
        ix.pinch_axis.set(None);
        if let Some(touch) = touches.get(0) {
            if state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand {
                ix.drag.set(Drag::pan(touch.client_x() as f64, state));
                state.interaction.is_dragging().set(true);
            }
        }
        return;
    }

    let touch = touches.get(0).unwrap();

    // Check for annotation resize handle drag first (touch) — selected annotations
    // take priority over BandFF/HET handles when they overlap
    if let Some((px_x, px_y, _, _)) = pointer_to_xtf(
        touch.client_x() as f64,
        touch.client_y() as f64,
        canvas_ref,
        &state,
    ) {
        if let Some(canvas_el) = canvas_ref.get() {
            let canvas: &HtmlCanvasElement = canvas_el.as_ref();
            let cw = canvas.width() as f64;
            let ch = crate::canvas::coord::row_height(&state, canvas.height() as f64);
            let selected_ids = state.annotations.selected_ids().get_untracked();
            if !selected_ids.is_empty() {
                let file_idx = state.library.current_index().get_untracked().unwrap_or(0);
                let store = state.annotations.store().get_untracked();
                let files = state.library.files().get_untracked();
                let file_max_freq = files
                    .get(file_idx)
                    .map(|f| f.spectrogram.max_freq)
                    .unwrap_or(96_000.0);
                let min_freq_val = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
                let max_freq_val = state
                    .view
                    .max_display_freq()
                    .get_untracked()
                    .unwrap_or(file_max_freq);
                let scroll = state.view.scroll_offset().get_untracked();
                let time_res = files
                    .get(file_idx)
                    .map(|f| f.spectrogram.time_resolution)
                    .unwrap_or(1.0);
                let zoom = state.view.zoom_level().get_untracked();
                let file_id = state.file_id_at(file_idx);
                if let Some(set) = file_id.and_then(|id| store.get(id)) {
                    let ann_handle = hit_test_annotation_handles(
                        set,
                        &selected_ids,
                        px_x,
                        px_y,
                        min_freq_val,
                        max_freq_val,
                        scroll,
                        time_res,
                        zoom,
                        cw,
                        ch,
                        crate::canvas::hit_test::ANNOTATION_HANDLE_HIT_RADIUS_TOUCH,
                    );
                    if let Some((ref ann_id, handle_pos)) = ann_handle {
                        // Check if locked
                        let locked = set
                            .annotations
                            .iter()
                            .find(|a| a.id == *ann_id)
                            .and_then(|a| match &a.kind {
                                crate::annotations::AnnotationKind::Region(r) => {
                                    Some(r.is_locked())
                                }
                                _ => None,
                            })
                            .unwrap_or(false);
                        if !locked {
                            // Snapshot for undo. file_id is Some here (the set was
                            // found via it above), so unwrap_or(0) never triggers.
                            let file_id = file_id.unwrap_or(0);
                            let snapshot = store.get(file_id).cloned();
                            state.annotations.undo_stack().update(|stack| {
                                stack.push_undo(UndoEntry { file_id, snapshot });
                            });
                            // Store original bounds
                            if let Some(a) = set.annotations.iter().find(|a| a.id == *ann_id) {
                                if let crate::annotations::AnnotationKind::Region(ref r) = a.kind {
                                    state.annotations.drag_original().set(Some((
                                        r.time_start,
                                        r.time_end,
                                        r.freq_low,
                                        r.freq_high,
                                    )));
                                }
                            }
                            state
                                .annotations
                                .drag_handle()
                                .set(Some((ann_id.clone(), handle_pos)));
                            state.interaction.is_dragging().set(true);
                            ev.prevent_default();
                            return;
                        }
                    }
                }
            }
        }
    }

    // Check for spec handle drag — hit-test at touch position
    if let Some((px_x, px_y, _, _)) = pointer_to_xtf(
        touch.client_x() as f64,
        touch.client_y() as f64,
        canvas_ref,
        &state,
    ) {
        if let Some(canvas_el) = canvas_ref.get() {
            let canvas: &HtmlCanvasElement = canvas_el.as_ref();
            let cw = canvas.width() as f64;
            let ch = crate::canvas::coord::row_height(&state, canvas.height() as f64);
            let files = state.library.files().get_untracked();
            let idx = state.library.current_index().get_untracked();
            let file = idx.and_then(|i| files.get(i));
            let file_max_freq = file.map(|f| f.spectrogram.max_freq).unwrap_or(96_000.0);
            let min_freq_val = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
            let max_freq_val = state
                .view
                .max_display_freq()
                .get_untracked()
                .unwrap_or(file_max_freq);
            let band_ff_focused = state.interaction.active_focus().get_untracked()
                == Some(ActiveFocus::FrequencyFocus);
            let handle = hit_test_spec_handles(
                &state,
                (px_x, px_y),
                cw,
                min_freq_val,
                max_freq_val,
                ch,
                16.0, // wider touch target
                band_ff_focused,
                true,
            );
            if let Some(handle) = handle {
                if !handle.is_band_ff() || is_in_band_ff_drag_zone(px_x, cw) {
                    state.interaction.spec_drag_handle().set(Some(handle));
                    state.interaction.is_dragging().set(true);
                    ev.prevent_default();
                    return;
                }
            }
        }
    }

    // Corner drag gone — see pointer variant above.

    // Left-axis freq-pan zone retired (see on_pointerdown) — touch on the left
    // edge falls through to the normal pan/drag below.

    // Time-axis touch interactions (drag-to-select, double-tap) moved to
    // the <TimeGutter/> strip.

    match state.interaction.canvas_tool().get_untracked() {
        CanvasTool::Hand => {
            ev.prevent_default();
            state.interaction.is_dragging().set(true);
            ix.drag.set(Drag::pan(touch.client_x() as f64, state));
        }
        CanvasTool::Selection => {
            ev.prevent_default();
            // Begin a marquee selection with a single finger (mirrors the
            // pointer path so touch devices can select regions too).
            if let Some((_, _, t, f)) = pointer_to_xtf(
                touch.client_x() as f64,
                touch.client_y() as f64,
                canvas_ref,
                &state,
            ) {
                state.interaction.is_dragging().set(true);
                ix.drag.set(Drag::Select { t, f });
                state.interaction.selection().set(None);
            }
        }
    }
}

pub fn on_touchmove(
    ev: web_sys::TouchEvent,
    ix: SpectInteraction,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) {
    // When viewport is pinch-zoomed, let the browser handle all touch gestures.
    if state.status.viewport_zoomed().get_untracked() {
        return;
    }

    let touches = ev.touches();
    let n = touches.length();

    // Two-finger pinch — zoom time OR frequency, snapped to the dominant axis.
    if n == 2 {
        if let Some(ps) = ix.pinch_state.get_untracked() {
            ev.prevent_default();
            use crate::components::pinch::{
                apply_freq_pinch, apply_pinch, two_finger_axes, FreqPinchState, PinchAxis,
            };
            if let Some((mid_x, mid_y, dist_x, dist_y)) = two_finger_axes(&touches) {
                if ix.pinch_axis.get_untracked().is_none()
                    && spin_3d(&touches, &ps, ix, canvas_ref, state)
                {
                    return;
                }
                let Some(canvas_el) = canvas_ref.get() else {
                    return;
                };
                let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                let rect = canvas.get_bounding_client_rect();
                let cw = canvas.width() as f64;
                let ch = crate::canvas::coord::row_height(&state, canvas.height() as f64);

                // Decide & lock the zoom axis on the first significant spread —
                // whichever direction the fingers moved apart more wins, then
                // stays locked for the rest of the gesture.
                let axis = match ix.pinch_axis.get_untracked() {
                    Some(a) => Some(a),
                    None => {
                        const LOCK_PX: f64 = 10.0;
                        let decided = crate::components::pinch::decide_pinch_axis(
                            ps.initial_dist_x,
                            ps.initial_dist_y,
                            dist_x,
                            dist_y,
                            LOCK_PX,
                        );
                        if let Some(a) = decided {
                            ix.pinch_axis.set(Some(a));
                        }
                        decided
                    }
                };

                let waterfall_active = state.live_view_shown();

                match axis {
                    Some(PinchAxis::Horizontal) => {
                        let (new_zoom, new_scroll) =
                            apply_pinch(&ps, dist_x, mid_x, rect.left(), cw);
                        apply_time_pinch(state, &ps, new_zoom, new_scroll, cw);
                    }
                    Some(PinchAxis::Vertical) => {
                        // Vertical pinch → frequency zoom (same anchor-zoom +
                        // two-finger pan as the band gutter). Doesn't touch
                        // scroll, so live follow just needs to be kept in the
                        // state it was already in (don't yank a parked view back
                        // to the edge).
                        let fps = FreqPinchState {
                            initial_dist_y: ps.initial_dist_y,
                            initial_min_freq: ps.initial_min_freq,
                            initial_max_freq: ps.initial_max_freq,
                            initial_mid_canvas_y: ps.initial_mid_client_y - rect.top(),
                            nyquist: ps.nyquist,
                        };
                        let current_mid_canvas_y = mid_y - rect.top();
                        let (new_min, new_max) =
                            apply_freq_pinch(&fps, dist_y, current_mid_canvas_y, ch);
                        state.view.min_display_freq().set(Some(new_min));
                        state.view.max_display_freq().set(Some(new_max));
                        if waterfall_active && !ps.was_following {
                            state.suspend_waterfall_follow(2000.0);
                        }
                    }
                    None => {}
                }
            }
        }
        return;
    }

    if n != 1 {
        return;
    }
    let touch = touches.get(0).unwrap();

    if !state.interaction.is_dragging().get_untracked() {
        return;
    }
    ev.prevent_default();

    // Spec handle drag takes priority
    if let Some(handle) = state.interaction.spec_drag_handle().get_untracked() {
        if let Some((_, px_y, _, _)) = pointer_to_xtf(
            touch.client_x() as f64,
            touch.client_y() as f64,
            canvas_ref,
            &state,
        ) {
            if let Some((freq_at_touch, file_max_freq)) =
                resolve_freq_at_pointer(px_y, canvas_ref, state)
            {
                apply_handle_drag(state, handle, freq_at_touch, file_max_freq);
            }
        }
        return;
    }

    // Annotation resize handle drag
    if let Some((ref ann_id, handle_pos)) = state.annotations.drag_handle().get_untracked() {
        if let Some((_, _, t, f)) = pointer_to_xtf(
            touch.client_x() as f64,
            touch.client_y() as f64,
            canvas_ref,
            &state,
        ) {
            apply_annotation_resize(state, ann_id.clone(), handle_pos, t, f);
        }
        return;
    }

    match state.interaction.canvas_tool().get_untracked() {
        CanvasTool::Hand => {
            let Drag::Pan { client_x, scroll } = ix.drag.get_untracked() else {
                return;
            };
            apply_hand_pan(
                state,
                touch.client_x() as f64,
                canvas_ref,
                (client_x, scroll),
            );
            // Record velocity sample for inertia
            let now = web_sys::window().unwrap().performance().unwrap().now();
            ix.velocity_tracker
                .update_value(|t| t.push(now, touch.client_x() as f64));
        }
        CanvasTool::Selection => {
            // Grow the marquee from the touch-start anchor (mirrors pointer).
            if let Some((_, _, t, f)) = pointer_to_xtf(
                touch.client_x() as f64,
                touch.client_y() as f64,
                canvas_ref,
                &state,
            ) {
                let Drag::Select { t: t0, f: f0 } = ix.drag.get_untracked() else {
                    return;
                };
                state.interaction.selection().set(Some(Selection {
                    time_start: t0.min(t),
                    time_end: t0.max(t),
                    freq_low: Some(f0.min(f)),
                    freq_high: Some(f0.max(f)),
                }));
            }
        }
    }
}

/// Two fingers that turn around each other spin the 3D surface. `false` when they do
/// something else, or nothing yet.
fn spin_3d(
    touches: &web_sys::TouchList,
    start: &crate::components::pinch::PinchState,
    ix: SpectInteraction,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) -> bool {
    let (Some((_, mid_y, dist_x, dist_y)), Some(deg)) = (
        crate::components::pinch::two_finger_axes(touches),
        two_finger_direction(touches),
    ) else {
        return false;
    };
    if ix.finger_spin.with_value(Option::is_none) {
        let twisted = is_twist(
            ix.pinch_deg.get_value(),
            deg,
            start.initial_dist_x.hypot(start.initial_dist_y),
            dist_x.hypot(dist_y),
        );
        if !twisted || !untrack(|| crate::view_3d::shown(state)) {
            return false;
        }
        // Around the middle between the fingers.
        let at = on_picture(
            canvas_ref,
            start.initial_mid_client_x,
            start.initial_mid_client_y,
        );
        ix.finger_spin.set_value(Some(TwoFingerSpin {
            spin: Spin::start(at),
            fingers: Twist::new(deg),
            mid_y,
        }));
    }
    ix.finger_spin.update_value(|f| {
        if let Some(f) = f {
            f.spin.twist(f.fingers.follow(deg), mid_y - f.mid_y);
        }
    });
    true
}

/// The system took the fingers away, for example for a gesture of its own.
pub fn on_touchcancel(ix: SpectInteraction) {
    ix.finger_spin.set_value(None);
    ix.pinch_state.set(None);
    ix.pinch_axis.set(None);
}

pub fn on_touchend(
    ev: web_sys::TouchEvent,
    ix: SpectInteraction,
    canvas_ref: &NodeRef<leptos::html::Canvas>,
    state: AppState,
) {
    let remaining = ev.touches().length();

    if remaining < 2 {
        ix.pinch_state.set(None);
        ix.pinch_axis.set(None);
        ix.finger_spin.set_value(None);
    }

    // One finger remains after pinch — re-anchor pan to avoid jump
    if remaining == 1 {
        if let Some(touch) = ev.touches().get(0) {
            if state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand {
                ix.drag.set(Drag::pan(touch.client_x() as f64, state));
                state.interaction.is_dragging().set(true);
            }
        }
        return;
    }

    if remaining == 0 {
        if state
            .interaction
            .spec_drag_handle()
            .get_untracked()
            .is_some()
        {
            state.interaction.spec_drag_handle().set(None);
            state.interaction.is_dragging().set(false);
            return;
        }
        // End annotation resize handle drag
        if let Some((ref ann_id, _)) = state.annotations.drag_handle().get_untracked() {
            if let Some(file_id) = state.current_file_id() {
                let now = js_sys::Date::new_0()
                    .to_iso_string()
                    .as_string()
                    .unwrap_or_default();
                state.annotations.store().update(|store| {
                    if let Some(set) = store.get_mut(file_id) {
                        if let Some(a) = set.annotations.iter_mut().find(|a| a.id == *ann_id) {
                            a.modified_at = now;
                        }
                    }
                });
            }
            state.annotations.dirty().set(true);
            state.annotations.drag_handle().set(None);
            state.annotations.drag_original().set(None);
            state.interaction.is_dragging().set(false);
            return;
        }
        state.interaction.is_dragging().set(false);

        // Hand tool: a tap (no significant drag) moves the playhead while playing or
        // paused, a flick launches inertia
        if state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand {
            let press_x = ix.drag.get_untracked().press_x();
            if let Some((touch, start_x)) = ev.changed_touches().get(0).zip(press_x) {
                let dx = (touch.client_x() as f64 - start_x).abs();
                if dx < 5.0 {
                    press_time(touch.client_x(), touch.client_y(), canvas_ref, state);
                } else {
                    // Flick → launch inertia
                    let velocity = ix.velocity_tracker.with_value(|t| t.velocity_px_per_sec());
                    if let Some(canvas_el) = canvas_ref.get() {
                        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                        let cw = canvas.width() as f64;
                        let files = state.library.files().get_untracked();
                        let idx = state.library.current_index().get_untracked();
                        let file = idx.and_then(|i| files.get(i));
                        let timeline = state.timeline.active().get_untracked();
                        let time_res = if let Some(ref tl) = timeline {
                            tl.primary_segment()
                                .and_then(|s| files.get(s.file_index))
                                .map(|f| f.spectrogram.time_resolution)
                                .unwrap_or(1.0)
                        } else {
                            file.as_ref()
                                .map(|f| f.spectrogram.time_resolution)
                                .unwrap_or(1.0)
                        };
                        let duration = if let Some(ref tl) = timeline {
                            tl.total_duration_secs
                        } else {
                            file.as_ref()
                                .map(|f| f.audio.duration_secs)
                                .unwrap_or(f64::MAX)
                        };
                        let here_fraction = state.here_fraction_untracked();
                        crate::components::inertia::start_inertia(
                            state,
                            velocity,
                            cw,
                            time_res,
                            duration,
                            here_fraction,
                            ix.inertia_generation,
                        );
                    }
                }
            }
        }

        // Finalize a marquee selection: keep it only if it has real width,
        // focus it (so the "..." menu appears), and optionally drive the
        // BandFF range from it. Mirrors on_pointerup.
        if state.interaction.canvas_tool().get_untracked() == CanvasTool::Selection {
            if let Some(sel) = state.interaction.selection().get_untracked() {
                if sel.time_end - sel.time_start > 0.0001 {
                    state
                        .interaction
                        .active_focus()
                        .set(Some(ActiveFocus::TransientSelection));
                    if state.annotations.selection_auto_focus().get_untracked() {
                        if let (Some(lo), Some(hi)) = (sel.freq_low, sel.freq_high) {
                            if hi - lo > 100.0 {
                                state.set_band_ff_range(lo, hi);
                            }
                        }
                    }
                } else {
                    state.interaction.selection().set(None);
                }
            }
        }

        // Track last tap time/position (used for double-tap detection on axes)
        if let Some(touch) = ev.changed_touches().get(0) {
            if let Some((px_x, px_y, _, _)) = pointer_to_xtf(
                touch.client_x() as f64,
                touch.client_y() as f64,
                canvas_ref,
                &state,
            ) {
                ix.last_tap_time.set(js_sys::Date::now());
                ix.last_tap_x.set(px_x);
                ix.last_tap_y.set(px_y);
            }
        }
    }
}

pub fn on_wheel(ev: web_sys::WheelEvent, state: AppState) {
    ev.prevent_default();

    // Resolve file_max_freq / time_res: prefer waterfall params when active,
    // so scroll/zoom work during listening/recording without a file.
    let wf_active = state.live_view_shown();

    if ev.shift_key() {
        // Shift+scroll: vertical freq zoom around mouse position
        let file_max_freq = if wf_active {
            crate::canvas::live_waterfall::max_freq()
        } else {
            let files = state.library.files().get_untracked();
            let idx = state.library.current_index().get_untracked();
            idx.and_then(|i| files.get(i))
                .map(|f| f.spectrogram.max_freq)
                .unwrap_or(96_000.0)
        };
        let cur_max = state
            .view
            .max_display_freq()
            .get_untracked()
            .unwrap_or(file_max_freq);
        let cur_min = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
        let range = cur_max - cur_min;
        if range < 1.0 {
            return;
        }

        let anchor_frac = if let Some(mf) = state.interaction.mouse_freq().get_untracked() {
            ((mf - cur_min) / range).clamp(0.0, 1.0)
        } else {
            0.5
        };

        let step = crate::view_zoom::FREQ_WHEEL_STEP;
        let factor = if ev.delta_y() > 0.0 { step } else { 1.0 / step };
        let (new_min, new_max) = crate::view_zoom::zoomed_freq_range(
            cur_min,
            cur_max,
            anchor_frac,
            range * factor,
            file_max_freq,
        );

        state.view.min_display_freq().set(Some(new_min));
        state.view.max_display_freq().set(Some(new_max));
    } else {
        on_time_wheel(&ev, state);
    }
}

/// The mouse wheel scrolls through time, and with Ctrl it zooms time.
pub fn on_time_wheel(ev: &web_sys::WheelEvent, state: AppState) {
    ev.prevent_default();
    if ev.ctrl_key() {
        // Around the pointer. In the live view, a view that follows the newest
        // sound keeps following it.
        crate::view_zoom::wheel_zoom_time(state, ev);
    } else {
        let wf_active = state.live_view_shown();
        let raw_delta = ev.delta_y() + ev.delta_x();
        let files = state.library.files().get_untracked();
        let timeline = state.timeline.active().get_untracked();
        let (time_res, duration) = if wf_active {
            let tr = crate::canvas::live_waterfall::time_resolution();
            let dur = crate::canvas::live_waterfall::total_columns() as f64 * tr;
            (tr, dur)
        } else if let Some(ref tl) = timeline {
            let tr = tl
                .primary_segment()
                .and_then(|s| files.get(s.file_index))
                .map(|f| f.spectrogram.time_resolution)
                .unwrap_or(1.0);
            (tr, tl.total_duration_secs)
        } else {
            let idx = state.library.current_index().get_untracked().unwrap_or(0);
            match files.get(idx) {
                Some(file) => (file.spectrogram.time_resolution, file.audio.duration_secs),
                None => return,
            }
        };
        {
            let zoom = state.view.zoom_level().get_untracked();
            let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
            let visible_time = viewport::visible_time(canvas_w, zoom, time_res);
            let here_fraction = state.here_fraction_untracked();
            // Scroll proportional to visible time (like arrow keys),
            // normalized so a typical wheel tick (~100px) scrolls ~10% of the view
            let delta =
                raw_delta.signum() * visible_time * 0.1 * (raw_delta.abs() / 100.0).min(3.0);
            state.suspend_follow();
            state.view.scroll_offset().update(|s| {
                *s = viewport::clamp_scroll_for_mode(
                    *s + delta,
                    duration,
                    visible_time,
                    here_fraction,
                );
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::dragged_band;
    use crate::state::SpectrogramHandle::{self, *};

    fn drag(h: SpectrogramHandle, lo: f64, hi: f64, freq: f64, max: f64) -> (f64, f64) {
        dragged_band(h, lo, hi, freq, max).expect("a band handle")
    }

    #[test]
    fn band_handles_move_inside_the_file() {
        // An ordinary band in a 384 kHz file.
        assert_eq!(
            drag(BandFfUpper, 35_000.0, 80_000.0, 90_000.0, 192_000.0),
            (35_000.0, 90_000.0)
        );
        assert_eq!(
            drag(BandFfUpper, 35_000.0, 80_000.0, 300_000.0, 192_000.0),
            (35_000.0, 192_000.0)
        );
        assert_eq!(
            drag(BandFfUpper, 35_000.0, 80_000.0, 10_000.0, 192_000.0),
            (35_000.0, 35_500.0)
        );
        assert_eq!(
            drag(BandFfLower, 35_000.0, 80_000.0, 20_000.0, 192_000.0),
            (20_000.0, 80_000.0)
        );
        assert_eq!(
            drag(BandFfLower, 35_000.0, 80_000.0, -5.0, 192_000.0),
            (0.0, 80_000.0)
        );
        assert_eq!(
            drag(BandFfLower, 35_000.0, 80_000.0, 99_000.0, 192_000.0),
            (79_500.0, 80_000.0)
        );
        assert_eq!(
            drag(BandFfMiddle, 35_000.0, 80_000.0, 67_500.0, 192_000.0),
            (45_000.0, 90_000.0)
        );
        assert_eq!(
            drag(BandFfMiddle, 35_000.0, 80_000.0, 0.0, 192_000.0),
            (0.0, 45_000.0)
        );
        assert_eq!(
            drag(BandFfMiddle, 35_000.0, 80_000.0, 999_000.0, 192_000.0),
            (147_000.0, 192_000.0)
        );
    }

    /// These inputs panicked in `f64::clamp` (lower bound above upper bound).
    #[test]
    fn band_handles_on_a_thin_band_stay_inside_the_file() {
        // 22.00-22.05 kHz in a 44.1 kHz file: the top handle cannot go 500 Hz
        // above the bottom one.
        let (lo, hi) = drag(BandFfUpper, 22_000.0, 22_050.0, 22_040.0, 22_050.0);
        assert_eq!((lo, hi), (22_000.0, 22_050.0));
        // A 10-200 Hz whale band: the bottom handle cannot go 500 Hz below the
        // top one.
        assert_eq!(
            drag(BandFfLower, 10.0, 200.0, 100.0, 22_050.0),
            (0.0, 200.0)
        );
        assert_eq!(
            drag(BandFfUpper, 10.0, 200.0, 100.0, 22_050.0),
            (10.0, 510.0)
        );
        // A band wider than the file's range.
        let (lo, hi) = drag(BandFfMiddle, 0.0, 48_000.0, 30_000.0, 22_050.0);
        assert_eq!((lo, hi), (0.0, 48_000.0));
    }

    #[test]
    fn only_band_handles_give_a_band() {
        for h in [HetCenter, HetBandUpper, HetBandLower] {
            assert_eq!(dragged_band(h, 1.0, 2.0, 1.5, 10.0), None);
        }
    }
}
