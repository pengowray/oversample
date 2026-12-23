//! The pitch strip: a short strip between the spectrogram and its time axis
//! with the Voice tab's pitch line, on the spectrogram's time scale.
//!
//! Shown while "Show on spectrogram" is on and the current file has a Voice
//! result with at least one voiced frame; otherwise it takes no space. The
//! spectrogram gives up the strip's height, so nothing below it moves.
//!
//! Its frequency scale is logarithmic and set from the result: the measured
//! pitch with some room either side, at least one octave, inside the pitch
//! range searched. It changes only when a measurement finishes.
//!
//! Along the bottom edge, below the lowest pitch, are the syllables and
//! pauses that the Voice tab counts: a tick at each syllable's loudest moment
//! and a bar as long as each pause. The tab's table has the same two marks
//! beside "Syllables" and "Pauses".
//!
//! The canvas Effect does not read the playhead; the playhead is the shared
//! DOM overlay (`Playhead`), mounted in the strip as in the spectrogram.

use crate::canvas::voice_marks::{PAUSE_COLOR, PITCH_COLOR, SYLLABLE_COLOR};
use crate::components::playhead::Playhead;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::VoiceResult;
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Room above the highest and below the lowest measured pitch, as a factor.
const HEADROOM: f64 = 1.15;
/// Room above the highest value, so the line and the top label are not cut by
/// the strip's edge.
const PAD_TOP: f64 = 7.0;
/// Room below the lowest value, for the syllables and pauses.
const PAD_BOTTOM: f64 = 11.0;
/// Height of a syllable's tick and of a pause's bar, and the room under both.
const TICK_H: f64 = 6.0;
const TICK_W: f64 = 2.0;
const PAUSE_H: f64 = 3.0;
const MARKS_BOTTOM: f64 = 1.0;
/// Syllables closer than this on average (CSS px) are not drawn: the ticks
/// would touch and could not be counted.
const MIN_SYLLABLE_GAP: f64 = 5.0;
/// The pointer is on a syllable's tick up to this far from it, in CSS px, and
/// a finger up to this far.
const TICK_REACH: f64 = 4.0;
const TICK_REACH_TOUCH: f64 = 12.0;
/// Room the readout needs beside the pointer; with less it goes on the left.
const READOUT_W: f64 = 200.0;
/// Round values the scale labels are chosen from, in Hz.
const NICE: [f64; 33] = [
    20.0, 25.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 100.0, 120.0, 150.0, 200.0, 250.0, 300.0,
    400.0, 500.0, 600.0, 800.0, 1000.0, 1200.0, 1500.0, 2000.0, 2500.0, 3000.0, 4000.0, 5000.0,
    6000.0, 8000.0, 10_000.0, 12_000.0, 15_000.0, 20_000.0, 25_000.0,
];
/// Most labels on the scale.
const MAX_TICKS: usize = 4;
/// Labels closer than this (CSS px, centre to centre) would touch: 10 px
/// text plus room.
const MIN_TICK_GAP: f64 = 14.0;

const GRID_COLOR: &str = "rgba(143, 216, 255, 0.16)";
const SELECTION_EDGE: &str = "rgba(255, 255, 255, 0.55)";
const OUTSIDE_FILL: &str = "#050505";
const INSIDE_FILL: &str = "#101418";

/// The strip's frequency scale: lowest and highest Hz shown, and the
/// labelled values.
#[derive(Clone, Debug, PartialEq)]
struct Scale {
    lo: f64,
    hi: f64,
    ticks: Vec<f64>,
}

impl Scale {
    fn of(result: &VoiceResult) -> Option<Self> {
        let pitches = result.track.frames.iter().filter_map(|f| f.f0_hz);
        let (min, max) = pitches.fold((f64::MAX, 0.0f64), |(lo, hi), f| {
            (lo.min(f64::from(f)), hi.max(f64::from(f)))
        });
        if max <= 0.0 {
            return None;
        }
        let params = &result.track.params;
        let (floor, ceil) = (f64::from(params.f0_min_hz), f64::from(params.f0_max_hz));
        let (mut lo, mut hi) = (min / HEADROOM, max * HEADROOM);
        // At least one octave, widened evenly round the middle.
        if hi / lo < 2.0 {
            let mid = (lo * hi).sqrt();
            lo = mid / 2f64.sqrt();
            hi = mid * 2f64.sqrt();
        }
        // Inside the range searched; slide rather than shrink where it can.
        if lo < floor {
            hi = (hi * floor / lo).min(ceil);
            lo = floor;
        }
        if hi > ceil {
            lo = (lo * ceil / hi).max(floor);
            hi = ceil;
        }
        Some(Self {
            lo,
            hi,
            ticks: ticks(lo, hi),
        })
    }

    /// The labelled values that fit a strip `height` px high: at least
    /// [`MIN_TICK_GAP`] px apart.
    fn ticks_for(&self, height: f64) -> Vec<f64> {
        let mut out: Vec<f64> = Vec::new();
        for &v in &self.ticks {
            let y = self.y(v, height);
            if out
                .last()
                .is_none_or(|&last| (self.y(last, height) - y).abs() >= MIN_TICK_GAP)
            {
                out.push(v);
            }
        }
        out
    }

    /// Height in the strip (0 at the top) of `hz`.
    fn y(&self, hz: f64, height: f64) -> f64 {
        let t = (hz / self.lo).ln() / (self.hi / self.lo).ln();
        PAD_TOP + (1.0 - t) * (height - PAD_TOP - PAD_BOTTOM)
    }
}

/// Up to [`MAX_TICKS`] round values between `lo` and `hi`, spread evenly on
/// the log scale.
fn ticks(lo: f64, hi: f64) -> Vec<f64> {
    let inside: Vec<f64> = NICE
        .iter()
        .copied()
        .filter(|&v| v >= lo && v <= hi)
        .collect();
    if inside.len() <= MAX_TICKS {
        return inside;
    }
    let min_gap = (hi / lo).ln() / (MAX_TICKS as f64 + 0.5);
    let mut out: Vec<f64> = Vec::new();
    for v in inside {
        if out.last().is_none_or(|&last| (v / last).ln() >= min_gap) {
            out.push(v);
        }
    }
    out.truncate(MAX_TICKS);
    out
}

/// "118 Hz at 1.42 s".
fn readout(f0: Option<f32>, t: f64) -> String {
    let at = if t < 60.0 {
        format!("{t:.2}\u{a0}s")
    } else {
        crate::format_time::format_time_display(t, 2)
    };
    match f0 {
        Some(f) => format!("{:.0}\u{a0}Hz at {at}", f),
        None => format!("Unvoiced at {at}"),
    }
}

/// Whether there is room for the syllables' ticks at this zoom.
fn syllables_fit(result: &VoiceResult, sec_per_px: f64) -> bool {
    let at = &result.rhythm.syllables_s;
    match (at.first(), at.last()) {
        (Some(a), Some(b)) if at.len() > 1 => {
            (b - a) / (at.len() - 1) as f64 / sec_per_px >= MIN_SYLLABLE_GAP
        }
        _ => true,
    }
}

/// The readout at `rel` seconds into the measured stretch: the pause or the
/// syllable there (up to `reach` CSS px away), or the pitch. `None` where
/// nothing was measured.
fn readout_at(r: &VoiceResult, rel: f64, sec_per_px: f64, reach: f64) -> Option<String> {
    if rel < 0.0 || rel > r.track.duration_s {
        return None;
    }
    if let Some((a, b)) = r
        .rhythm
        .pauses_s
        .iter()
        .find(|(a, b)| (*a..=*b).contains(&rel))
    {
        return Some(format!("Pause, {} long", crate::voice::secs_text(b - a)));
    }
    let syllable = syllables_fit(r, sec_per_px)
        .then(|| {
            r.rhythm
                .syllables_s
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (*a - rel).abs().total_cmp(&(*b - rel).abs()))
        })
        .flatten()
        .filter(|(_, at)| (*at - rel).abs() <= reach * sec_per_px);
    let rel = syllable.map_or(rel, |(_, at)| *at);
    let frames = &r.track.frames;
    let i = frames.partition_point(|f| f.time_s < rel);
    let near = [i.checked_sub(1), Some(i)]
        .into_iter()
        .flatten()
        .filter_map(|i| frames.get(i))
        .min_by(|a, b| (a.time_s - rel).abs().total_cmp(&(b.time_s - rel).abs()))?;
    // Past the first or last frame (half a window at each end) there is no
    // measurement.
    if (near.time_s - rel).abs() > f64::from(r.track.hop_s) {
        return None;
    }
    let pitch = readout(near.f0_hz, r.stretch.start_s + rel);
    Some(match syllable {
        Some((i, _)) => format!("Syllable {}: {pitch}", i + 1),
        None => pitch,
    })
}

#[component]
pub fn PitchStrip() -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let size_tick = RwSignal::new(0u32);
    // Text and position (a CSS declaration) of the readout.
    let hover: RwSignal<Option<(String, String)>> = RwSignal::new(None);

    // The result the strip shows, or None to hide it.
    let shown = Memo::new_with_compare(
        move |_| -> Option<Arc<VoiceResult>> {
            if !state.voice.show_on_spectrogram().get() || state.timeline.active().get().is_some() {
                return None;
            }
            // Pitch is measured on the original audio. Under XForm or
            // decimation the picture and its axes show transformed audio, so
            // the strip is hidden, as the formant dots are.
            if state.display.transform().get()
                || state.display.xform_enabled().get()
                || state.display.decimate_effective().get() > 0
            {
                return None;
            }
            let r = state.voice.result().get()?;
            let index = state.library.current_index().get()?;
            let current = state
                .library
                .files()
                .with(|files| files.get(index).map(|f| (f.id, f.audio.sample_rate)))?;
            let voiced = r.summary.f0_median_hz.is_some();
            (voiced && current == (r.request.file_id, r.request.rate)).then_some(r)
        },
        // A new measurement is a new Arc; compare by pointer.
        |old, new| match (old, new) {
            (Some(Some(a)), Some(Some(b))) => !Arc::ptr_eq(a, b),
            (Some(None), Some(None)) => false,
            _ => true,
        },
    );
    let scale = Memo::new(move |_| shown.with(|r| r.as_deref().and_then(Scale::of)));

    // Seconds per CSS pixel, and the time at the left edge.
    let time_axis = move || -> Option<(f64, f64)> {
        let zoom = state.view.zoom_level().get();
        let scroll = state.view.scroll_offset().get();
        let idx = state.library.current_index().get()?;
        let time_res = state
            .library
            .files()
            .with_untracked(|f| f.get(idx).map(|f| f.spectrogram.time_resolution))?;
        (zoom > 0.0).then(|| (time_res / zoom, scroll))
    };

    Effect::new(move |_| {
        let _ = size_tick.get();
        let _ = state.viewmode.spectrogram_canvas_width().get();
        let selection = state.interaction.selection().get();
        let axis = time_axis();
        let (Some(result), Some(scale), Some((sec_per_px, scroll))) =
            (shown.get(), scale.get(), axis)
        else {
            return;
        };
        let Some(canvas) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas.as_ref();
        let Some(parent) = canvas.parent_element() else {
            return;
        };
        let r = parent.get_bounding_client_rect();
        let (w, h) = (r.width().floor(), r.height().floor());
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let dpr = web_sys::window()
            .map_or(1.0, |w| w.device_pixel_ratio())
            .max(1.0);
        let (pw, ph) = ((w * dpr).round() as u32, (h * dpr).round() as u32);
        if canvas.width() != pw || canvas.height() != ph {
            canvas.set_width(pw);
            canvas.set_height(ph);
        }
        let Ok(Some(ctx)) = canvas.get_context("2d") else {
            return;
        };
        let Ok(ctx) = ctx.dyn_into::<CanvasRenderingContext2d>() else {
            return;
        };
        let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
        draw(
            &ctx,
            &result,
            &scale,
            selection.map(|s| (s.time_start, s.time_end)),
            scroll,
            sec_per_px,
            w,
            h,
        );
    });

    // Width and height changes (sidebars, window) redraw.
    Effect::new(move |_| {
        let Some(canvas) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas.as_ref();
        let Some(parent) = canvas.parent_element() else {
            return;
        };
        let cb = wasm_bindgen::closure::Closure::<dyn Fn(js_sys::Array)>::new(move |_| {
            if let Some(v) = size_tick.try_get_untracked() {
                size_tick.set(v.wrapping_add(1));
            }
        });
        if let Ok(observer) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
            observer.observe(&parent);
            let _ = js_sys::Reflect::set(
                &parent,
                &wasm_bindgen::JsValue::from_str("__pitch_strip_obs"),
                &observer,
            );
        }
        cb.forget();
    });

    // The readout stays after a tap. It is about one place in the picture, so
    // it goes when the picture moves or is measured again.
    Effect::new(move |_| {
        time_axis();
        shown.track();
        if hover.with_untracked(Option::is_some) {
            hover.set(None);
        }
    });

    let on_move = move |ev: web_sys::PointerEvent| {
        let reach = if ev.pointer_type() == "touch" {
            TICK_REACH_TOUCH
        } else {
            TICK_REACH
        };
        let found = (|| {
            let canvas = canvas_ref.get_untracked()?;
            let canvas: &HtmlCanvasElement = canvas.as_ref();
            let rect = canvas.get_bounding_client_rect();
            let x = ev.client_x() as f64 - rect.left();
            let (sec_per_px, scroll) = untrack(time_axis)?;
            let t = scroll + x * sec_per_px;
            let text = shown.with_untracked(|r| {
                let r = r.as_ref()?;
                readout_at(r, t - r.stretch.start_s, sec_per_px, reach)
            })?;
            let from_right = rect.width() - x;
            let place = if from_right < READOUT_W && x > from_right {
                format!("right: {:.0}px", from_right + 10.0)
            } else {
                format!("left: {:.0}px", x + 10.0)
            };
            Some((text, place))
        })();
        hover.set(found);
    };

    // Label positions: (value, top in CSS px). The strip's height comes
    // from CSS; read it when the scale or size changes.
    let labels = move || -> Vec<(String, f64)> {
        let _ = size_tick.get();
        let Some(scale) = scale.get() else {
            return Vec::new();
        };
        let h = canvas_ref
            .get()
            .and_then(|c| {
                let c: &HtmlCanvasElement = c.as_ref();
                c.parent_element()
            })
            .map_or(0.0, |p| p.get_bounding_client_rect().height());
        if h <= 0.0 {
            return Vec::new();
        }
        scale
            .ticks_for(h)
            .into_iter()
            .map(|v| (format!("{v:.0}"), scale.y(v, h)))
            .collect()
    };

    view! {
        <div
            class="pitch-strip-row"
            style:display=move || if shown.with(Option::is_some) { "flex" } else { "none" }
        >
            <div class="view-bottom-corner pitch-strip-scale">
                // Beside the numbers, off the pitch line.
                <span class="pitch-strip-caption">"Pitch"<br/>"Hz"</span>
                {move || {
                    labels()
                        .into_iter()
                        .map(|(text, top)| {
                            view! {
                                <span class="pitch-strip-tick" style:top=format!("{top:.1}px")>
                                    {text}
                                </span>
                            }
                        })
                        .collect_view()
                }}
            </div>
            <div class="pitch-strip-stage">
                <canvas
                    node_ref=canvas_ref
                    on:pointermove=on_move
                    on:pointerleave=move |ev: web_sys::PointerEvent| {
                        if ev.pointer_type() != "touch" {
                            hover.set(None);
                        }
                    }
                    on:pointerdown=on_move
                />
                {move || {
                    hover
                        .get()
                        .map(|(text, place)| {
                            view! {
                                <span class="score-strips-tip pitch-strip-tip" style=place>
                                    {text}
                                </span>
                            }
                        })
                }}
                <Playhead/>
            </div>
        </div>
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    ctx: &CanvasRenderingContext2d,
    result: &VoiceResult,
    scale: &Scale,
    selection: Option<(f64, f64)>,
    scroll: f64,
    sec_per_px: f64,
    w: f64,
    h: f64,
) {
    let x_of = |t: f64| (t - scroll) / sec_per_px;
    ctx.set_fill_style_str(OUTSIDE_FILL);
    ctx.fill_rect(0.0, 0.0, w, h);

    // The measured stretch is a little lighter than the rest, so the empty
    // part outside it reads as "not measured".
    let start = result.stretch.start_s;
    let (x0, x1) = (
        x_of(start).max(0.0),
        x_of(start + result.track.duration_s).min(w),
    );
    if x1 > x0 {
        ctx.set_fill_style_str(INSIDE_FILL);
        ctx.fill_rect(x0, 0.0, x1 - x0, h);
    }

    // Faint lines at the labelled values.
    ctx.set_stroke_style_str(GRID_COLOR);
    ctx.set_line_width(1.0);
    ctx.begin_path();
    for v in scale.ticks_for(h) {
        let y = scale.y(v, h).round() + 0.5;
        ctx.move_to(0.0, y);
        ctx.line_to(w, y);
    }
    ctx.stroke();

    // Selection edges cross the strip as they cross the spectrogram.
    if let Some((a, b)) = selection {
        ctx.set_stroke_style_str(SELECTION_EDGE);
        let _ = ctx.set_line_dash(&js_sys::Array::of2(&3.0.into(), &3.0.into()));
        ctx.begin_path();
        for t in [a, b] {
            let x = x_of(t).round() + 0.5;
            if (0.0..=w).contains(&x) {
                ctx.move_to(x, 0.0);
                ctx.line_to(x, h);
            }
        }
        ctx.stroke();
        let _ = ctx.set_line_dash(&js_sys::Array::new());
    }

    // The pauses and syllables, along the bottom edge.
    let bottom = h - MARKS_BOTTOM;
    ctx.set_fill_style_str(PAUSE_COLOR);
    for (a, b) in &result.rhythm.pauses_s {
        let (a, b) = (x_of(start + a).max(0.0), x_of(start + b).min(w));
        if b > a {
            ctx.fill_rect(a, bottom - PAUSE_H, (b - a).max(1.0), PAUSE_H);
        }
    }
    if syllables_fit(result, sec_per_px) {
        ctx.set_fill_style_str(SYLLABLE_COLOR);
        for at in &result.rhythm.syllables_s {
            let x = x_of(start + at);
            if (0.0..=w).contains(&x) {
                ctx.fill_rect((x - TICK_W / 2.0).round(), bottom - TICK_H, TICK_W, TICK_H);
            }
        }
    }

    // The pitch: 2 px, broken at every unvoiced frame.
    let frames = &result.track.frames;
    if frames.is_empty() {
        return;
    }
    let t_left = scroll - start;
    let t_right = t_left + w * sec_per_px;
    let first = frames
        .partition_point(|f| f.time_s < t_left)
        .saturating_sub(1);
    let last = frames
        .partition_point(|f| f.time_s <= t_right)
        .min(frames.len() - 1)
        .max(first);
    ctx.save();
    ctx.begin_path();
    ctx.rect(0.0, 0.0, w, h);
    ctx.clip();
    ctx.begin_path();
    let mut pen_down = false;
    for frame in &frames[first..=last] {
        match frame.f0_hz {
            Some(f0) => {
                let (x, y) = (
                    x_of(start + frame.time_s),
                    scale.y(f64::from(f0).clamp(scale.lo, scale.hi), h),
                );
                if pen_down {
                    ctx.line_to(x, y);
                } else {
                    ctx.move_to(x, y);
                    pen_down = true;
                }
            }
            None => pen_down = false,
        }
    }
    ctx.set_line_join("round");
    ctx.set_line_cap("round");
    ctx.set_stroke_style_str(PITCH_COLOR);
    ctx.set_line_width(2.0);
    ctx.stroke();
    ctx.restore();
}
