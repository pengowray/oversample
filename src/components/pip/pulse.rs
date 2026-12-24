//! The pulse box: the newest pulse of the sound, enlarged, and beside it or
//! on top of it the typical call of the species chosen in the Bat book, on
//! the same ms and kHz scale.
//!
//! `dsp::pulse_find` finds the pulses in the stretch round the moment shown
//! (`pip::focus`). The picture is computed from the samples, not taken from
//! the spectrogram's tiles, which at a zoomed-out level have too few columns
//! for the pulse's shape.
//!
//! The scales change in steps, and stay while the next pulse still fits
//! ([`Scales::fit`]). Were each pulse fitted to the box, a short and a long
//! one would look the same.

use super::{every, now_ms, Frame, PipFrame};
use crate::bat_book::call_sketch::{self, Form};
use crate::canvas::spectrogram_renderer::Colormap;
use crate::components::species_panel::{
    draw_calls, drawn_form, khz_step, lower_first, scale_bar_ms, sized_context, sketch_colormap,
};
use crate::dsp::pulse_find::{
    matched_window_s, measure, picture, start_along, Frame as PictureFrame, Measured, Pulse,
    PulseColumns,
};
use crate::format_time::format_time_display;
use crate::format_units::{khz, khz_range};
use crate::off::{self, Off};
use crate::pip::focus::{view_scales, visible_range, Bands, Focus, SoundKey, Why};
use crate::pip::Marked;
use crate::region::Part;
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

const TICK_MS: i32 = 60;
/// While sound goes on, a picture stays at least this long: calls in a
/// feeding buzz come up to 200 a second.
const SHOW_MS: f64 = 300.0;
/// While sound goes on, the stretch is searched this often.
const SEARCH_MS: f64 = 110.0;
/// How far past the play position a recording is read, so a pulse is shown
/// whole when the play position reaches it.
const AHEAD_S: f64 = 0.12;
/// A live pulse is shown this long after its end, so the picture has some of
/// what comes after it.
const LIVE_AFTER_S: f64 = 0.02;
/// Times closer than this are of the same pulse, seconds.
const SAME_S: f64 = 0.004;
/// Longest part of a sound that is drawn: its last 2 s.
const LONGEST_S: f64 = 2.0;
/// Quietest level drawn, below the pulse's loudest point, in dB.
const DEPTH_DB: f32 = 50.0;

/// The stretch searched for pulses, seconds: at high rates 0.8 s, which holds
/// several bat calls; else 2 s, for a bird's syllables.
fn stretch_s(rate: u32) -> f64 {
    if rate > 96_000 {
        0.8
    } else {
        LONGEST_S
    }
}

/// The band searched for pulses: a tenth wider at each end than `band`. The
/// Bat book can set a band of a few kHz for a horseshoe bat, and of a call
/// just outside it only the loudest part would be found and measured.
fn with_margin((lo, hi): (f32, f32), rate: u32) -> (f32, f32) {
    ((lo * 0.9).max(300.0), (hi * 1.1).min(rate as f32 / 2.0))
}

/// Seconds of sound kept each side of a pulse: enough to fill the picture at
/// any scale it can get.
fn room_s(p: &Pulse) -> f64 {
    ((p.end_s - p.start_s) * 2.0).clamp(0.06, 1.0)
}

/// The pulse shown, with the samples round it.
pub(super) struct Shot {
    key: SoundKey,
    pub(super) pulse: Pulse,
    view_offset_s: f64,
    /// Where `samples` start, seconds.
    from_s: f64,
    samples: Vec<f32>,
}

/// The box's time and frequency scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scales {
    /// Seconds across the whole picture, the typical call included.
    span_s: f64,
    lo_hz: f64,
    hi_hz: f64,
}

/// Spans a picture can have, seconds.
const SPANS_S: [f64; 9] = [0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.5];

impl Scales {
    /// Scales for `need_s` of picture and the frequencies `lo` to `hi`:
    /// `before` when they still fit and fill enough of it. `top_hz` is the
    /// highest frequency the sound can have.
    fn fit(before: Option<Self>, need_s: f64, (lo, hi): (f64, f64), top_hz: f64) -> Self {
        let span_s = before
            .map(|b| b.span_s)
            .filter(|&s| need_s <= s && need_s >= 0.3 * s)
            .unwrap_or_else(|| {
                SPANS_S
                    .into_iter()
                    .find(|&s| need_s <= s)
                    .unwrap_or(SPANS_S[SPANS_S.len() - 1])
            });
        let kept = before
            .filter(|b| lo >= b.lo_hz && hi <= b.hi_hz && hi - lo >= 0.4 * (b.hi_hz - b.lo_hz));
        let (lo_hz, hi_hz) = kept.map_or_else(
            || {
                // A steady tone still gets some room round it.
                let least = if hi > 15_000.0 { 20_000.0 } else { 3_000.0 };
                let grow = (least - (hi - lo)).max(0.0) / 2.0;
                // The quieter ends of a call go beyond its range.
                let pad = (hi - lo) * 0.25 + grow;
                let step = if hi - lo + 2.0 * pad >= 20_000.0 {
                    5_000.0
                } else {
                    1_000.0
                };
                (
                    (((lo - pad) / step).floor() * step).max(0.0),
                    (((hi + pad) / step).ceil() * step).min(top_hz.max(hi)),
                )
            },
            |b| (b.lo_hz, b.hi_hz),
        );
        Self {
            span_s,
            lo_hz,
            hi_hz,
        }
    }
}

/// The typical call drawn with the pulse.
#[derive(Clone, PartialEq)]
pub(super) struct Typical {
    species: String,
    form: Form<'static>,
}

impl Typical {
    /// The Bat book's call that is shown. Tracked.
    fn chosen(state: AppState) -> Option<Self> {
        drawn_form(state).map(|(species, form)| Self { species, form })
    }

    /// Length of the part drawn, seconds: one call, or a sequence's first.
    fn length_s(&self) -> f64 {
        let one = call_sketch::layout_one(self.form, 1000.0, 0.0);
        let end = one.calls.last().map_or(0.0, |c| c.x + c.width);
        (end - call_sketch::STRIP_PAD).max(0.0) / 1000.0
    }

    /// The first call's line: seconds from its start, and Hz.
    fn line(&self) -> Vec<(f64, f64)> {
        const POINTS: usize = 48;
        let one = call_sketch::layout_one(self.form, 1000.0, 0.0);
        let Some(call) = one.calls.first() else {
            return Vec::new();
        };
        (0..=POINTS)
            .map(|i| i as f64 / POINTS as f64)
            .map(|t| (t * call.width / 1000.0, call.khz_at(t) * 1000.0))
            .collect()
    }
}

/// Where the typical call goes when it is drawn on top of the pulse `s`: its
/// line, with times from the first of the shot's samples.
fn line_on_pulse(s: &Shot, typical: &Typical, window_s: f64) -> Vec<(f64, f64)> {
    let p = s.pulse;
    let line = typical.line();
    let (from, to) = (p.start_s - s.from_s, p.end_s - s.from_s);
    let pad = (to - from) * 0.15;
    // Small: it only says which way to move the line.
    let frame = PictureFrame {
        start_s: from - pad,
        span_s: to - from + 2.0 * pad,
        lo_hz: (f64::from(p.lo_hz) - 3000.0).max(0.0),
        hi_hz: f64::from(p.hi_hz) + 3000.0,
    };
    let pic = picture(&s.samples, s.key.rate, frame, (96, 72), window_s);
    let m = measure(
        &pic,
        frame,
        (from - 0.001, to + 0.001),
        (frame.lo_hz, frame.hi_hz),
    );
    let start = start_along(&pic, frame, &m, &line);
    line.into_iter().map(|(t, hz)| (t + start, hz)).collect()
}

/// A finished picture, for the pointer's readout.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Drawn {
    /// The picture's place on the canvas, CSS px.
    plot: (f64, f64, f64, f64),
    px_per_s: f64,
    /// Time at the left edge, from the pulse's start.
    left_s: f64,
    lo_hz: f64,
    hi_hz: f64,
    /// Where the typical call's part begins, CSS px from the plot's left.
    typical_x: Option<f64>,
}

const AXIS_W: f64 = 28.0;
const FOOT_H: f64 = 16.0;
/// A picture area lower than this has no room for the ms bar under it.
const LOW_H: f64 = 90.0;

/// How the pulse is drawn, and what is drawn with it.
#[derive(Clone, PartialEq)]
pub(super) struct Look {
    colormap: Colormap,
    line_colours: Colormap,
    /// The typical call is drawn on the pulse, not beside it.
    on_top: bool,
    typical: Option<Typical>,
}

impl Look {
    /// As the app's settings are now. Tracked.
    pub(super) fn now(state: AppState) -> Self {
        Self {
            colormap: if state.viewmode.hfr_enabled().get() {
                state.spect.hfr_colormap_preference().get()
            } else {
                state.spect.colormap_preference().get()
            },
            line_colours: sketch_colormap(state),
            on_top: state.viewmode.pip_call_on_pulse().get(),
            typical: Typical::chosen(state),
        }
    }

    /// The line under the facts: the typical call's species, and its kind.
    pub(super) fn typical_text(&self) -> Option<(String, String)> {
        let t = self.typical.as_ref()?;
        let place = if self.on_top { "Line" } else { "Right" };
        // On top there is room for one call of a sequence.
        let first = if self.on_top && t.form.is_sequence() {
            ", first call"
        } else {
            ""
        };
        Some((
            format!("{place}: {}", t.species),
            format!(", typical {}{first}", lower_first(t.form.name())),
        ))
    }
}

/// The pulse's length and frequencies.
pub(super) fn facts_text(m: &Measured) -> String {
    format!(
        "{} long \u{b7} {} \u{b7} loudest at {}",
        ms_text(m.end_s - m.start_s),
        khz_range(
            m.lo_hz as i64,
            m.hi_hz as i64,
            u32::from(m.hi_hz < 15_000.0)
        ),
        khz(m.peak_hz as i64, 1),
    )
}

/// Shown while sound goes on and no pulse has come.
pub(super) const NONE_YET: &str = "No pulse found yet";

impl Shot {
    /// The pulse that is `part`.
    async fn of(state: AppState, part: &Part) -> Option<Self> {
        let (start_s, end_s) = part.secs();
        let top = part.sound.rate() / 2.0;
        let (lo, hi) = part.band.unwrap_or((0.0, top));
        let pulse = Pulse {
            start_s,
            end_s,
            lo_hz: lo as f32,
            hi_hz: hi as f32,
            // The picture is measured again: these are not used.
            peak_hz: 0.0,
            peak_db: 0.0,
            unfinished: false,
        };
        let room = room_s(&pulse);
        let from = part.sound.sample(start_s - room);
        let to = part.sound.sample(end_s + room);
        let views = [part.sound.key.view];
        let read = part.sound.read(state, &views, from, to).await?;
        Some(Self {
            key: part.sound.key,
            pulse,
            view_offset_s: 0.0,
            from_s: from as f64 / part.sound.rate(),
            samples: read.into_iter().next()?,
        })
    }

    fn shows(&self, part: &Part) -> bool {
        let (start, end) = part.secs();
        self.key == part.sound.key
            && (self.pulse.start_s - start).abs() < SAME_S
            && (self.pulse.end_s - end).abs() < SAME_S
    }

    /// When the pulse starts, in the main view's time.
    pub(super) fn when(&self) -> String {
        format_time_display(self.pulse.start_s + self.view_offset_s, 2)
    }

    /// The pulse's place in the main view.
    pub(super) fn marked(&self, m: &Measured) -> Marked {
        let from = self.from_s + self.view_offset_s;
        Marked {
            from_s: from + m.start_s,
            to_s: from + m.end_s,
            lo_hz: m.lo_hz,
            hi_hz: m.hi_hz,
        }
    }
}

/// Draws the pulse `s` on `w` by `h` CSS px, with `density` pixels for each,
/// and gives its measurements. `scales` are those of the last picture. `None`
/// when there is no room.
pub(super) fn draw_shot(
    ctx: &CanvasRenderingContext2d,
    (w, h): (f64, f64),
    density: f64,
    s: &Shot,
    look: &Look,
    scales: &mut Option<Scales>,
) -> Option<(Measured, Drawn)> {
    let plot_w = w - AXIS_W;
    // A low picture has the ms bar inside it.
    let bar_inside = h < LOW_H;
    let plot_h = if bar_inside { h } else { h - FOOT_H };
    if plot_w <= 40.0 || plot_h <= 30.0 {
        return None;
    }
    let p = s.pulse;
    let pulse_s = (p.end_s - p.start_s).max(0.001);
    let window_s = matched_window_s(pulse_s, f64::from(p.hi_hz - p.lo_hz));
    let beside = look.typical.as_ref().filter(|_| !look.on_top);
    let line = look
        .typical
        .as_ref()
        .filter(|_| look.on_top)
        .map(|t| line_on_pulse(s, t, window_s));
    let typical_s = beside.map_or(0.0, Typical::length_s);
    let pads = if beside.is_some() {
        2.0 * call_sketch::STRIP_PAD
    } else {
        0.0
    };
    // What the pulse's part has to show: the pulse, and a line on it.
    let (first_s, last_s) = line
        .as_ref()
        .and_then(|l| Some((l.first()?.0 + s.from_s, l.last()?.0 + s.from_s)))
        .map_or((p.start_s, p.end_s), |(a, b)| {
            (a.min(p.start_s), b.max(p.end_s))
        });
    let shown_s = (last_s - first_s).max(pulse_s);
    let need_s = ((pulse_s * 1.3).max(shown_s * 1.1) + typical_s) * plot_w / (plot_w - pads);
    let (mut lo, mut hi) = (f64::from(p.lo_hz), f64::from(p.hi_hz));
    if let Some((a, b)) = look.typical.as_ref().and_then(|t| t.form.khz_extent()) {
        lo = lo.min(a * 1000.0);
        hi = hi.max(b * 1000.0);
    }
    let top_hz = f64::from(s.key.rate) / 2.0;
    let sc = Scales::fit(
        scales.filter(|b| b.hi_hz <= top_hz.max(hi)),
        need_s,
        (lo, hi),
        top_hz,
    );
    *scales = Some(sc);

    let px_per_s = plot_w / sc.span_s;
    let typical_w = if beside.is_some() {
        typical_s * px_per_s + pads
    } else {
        0.0
    };
    let pulse_w = plot_w - typical_w;
    let part_s = pulse_w / px_per_s;
    // The pulse in the middle; of one longer than the picture, its end.
    let left_s = if shown_s <= part_s {
        (first_s + last_s - part_s) / 2.0
    } else {
        p.end_s - part_s
    };
    let picture_frame = PictureFrame {
        start_s: left_s - s.from_s,
        span_s: part_s,
        lo_hz: sc.lo_hz,
        hi_hz: sc.hi_hz,
    };
    // Columns closer than an eighth of the window are all but equal: the
    // canvas fills in between, and playback keeps its frame rate.
    let apart = (part_s / (window_s / 8.0)).ceil();
    let dims = (
        (pulse_w * density).min(apart).round() as usize,
        (plot_h * density).round() as usize,
    );
    let pic = picture(&s.samples, s.key.rate, picture_frame, dims, window_s);
    let m = measure(
        &pic,
        picture_frame,
        (p.start_s - s.from_s - 0.001, p.end_s - s.from_s + 0.001),
        (f64::from(p.lo_hz) - 1500.0, f64::from(p.hi_hz) + 1500.0),
    );
    let floor = (m.quiet_db + 3.0).clamp(m.peak_db - DEPTH_DB, m.peak_db - 15.0);
    let pixels: Vec<u8> = pic
        .db
        .iter()
        .flat_map(|db| {
            let g = ((db - floor) / (m.peak_db - floor)).clamp(0.0, 1.0) * 255.0;
            let [r, g, b] = look.colormap.apply(g as u8);
            [r, g, b, 255]
        })
        .collect();
    draw_pixels(ctx, &pixels, dims, (AXIS_W, 0.0, pulse_w, plot_h));

    let y_of = move |khz: f64| (sc.hi_hz - khz * 1000.0) / (sc.hi_hz - sc.lo_hz) * plot_h;
    let typical_x = beside.map(|t| {
        let x = AXIS_W + pulse_w;
        let [r, g, b] = look.line_colours.apply(16);
        ctx.save();
        ctx.begin_path();
        ctx.rect(x, 0.0, typical_w, plot_h);
        ctx.clip();
        ctx.set_fill_style_str(&format!("rgb({r},{g},{b})"));
        ctx.fill_rect(x, 0.0, typical_w, plot_h);
        let _ = ctx.translate(x, 0.0);
        let lay = call_sketch::layout_one(t.form, px_per_s, typical_w);
        draw_calls(ctx, &lay, y_of, look.line_colours.apply(240));
        ctx.restore();
        ctx.set_fill_style_str("#000");
        ctx.fill_rect(x - 0.5, 0.0, 1.0, plot_h);
        pulse_w
    });
    // Over both parts, so the calls can be compared.
    draw_khz_axis(ctx, sc, (plot_w, plot_h), y_of);
    if let Some(line) = &line {
        let points: Vec<_> = line
            .iter()
            .map(|&(t, hz)| {
                let x = AXIS_W + (t + s.from_s - left_s) * px_per_s;
                (x, y_of(hz / 1000.0))
            })
            .collect();
        draw_line_on_pulse(
            ctx,
            &points,
            (AXIS_W, 0.0, plot_w, plot_h),
            look.line_colours.apply(240),
        );
    }
    draw_time_scale(ctx, sc.span_s, px_per_s, (w, h), bar_inside);
    Some((
        m,
        Drawn {
            plot: (AXIS_W, 0.0, plot_w, plot_h),
            px_per_s,
            left_s: left_s - s.from_s - m.start_s,
            lo_hz: sc.lo_hz,
            hi_hz: sc.hi_hz,
            typical_x,
        },
    ))
}

#[component]
pub(super) fn PulseBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let body_ref = NodeRef::<leptos::html::Div>::new();
    let size = RwSignal::new((0.0, 0.0));
    crate::components::track_size::track_size(move || body_ref.get().map(Into::into), size);
    let compact = frame.compact;
    let shot = RwSignal::new_local(None::<Arc<Shot>>);
    // Kept with Lock: a pulse of a recording is locked for the sidebar's tabs
    // too. One of live sound or of a timeline is kept in this box only.
    let locked = Memo::new(move |_| crate::region::locked_pulse(state));
    let kept_here = RwSignal::new(false);
    let is_locked = Memo::new(move |_| kept_here.get() || locked.with(Option::is_some));
    let for_all_tabs = move || !state.sound_in() && state.timeline.active().with(Option::is_none);
    // Whether the search has looked at the present sound at least once.
    let searched = RwSignal::new(false);
    let on_top = state.viewmode.pip_call_on_pulse();
    let sound_on = Memo::new(move |_| state.playback.is_playing().get() || state.sound_in());

    let look = Memo::new(move |_| Look::now(state));

    // ── Finding the pulse ────────────────────────────────────────────────
    let search = Rc::new(RefCell::new(Search::default()));
    every(TICK_MS, move || {
        let search = search.clone();
        async move {
            if kept_here.try_get_untracked() != Some(false) {
                return;
            }
            if let Some(part) = locked.try_get_untracked().flatten() {
                let there = shot.with_untracked(|s| s.as_ref().is_some_and(|s| s.shows(&part)));
                if !there {
                    if let Some(new) = Shot::of(state, &part).await {
                        let _ = shot.try_set(Some(Arc::new(new)));
                        let _ = searched.try_set(true);
                    }
                }
                return;
            }
            let Some(focus) = Focus::now(state) else {
                // Between two clips of a timeline.
                if searched.try_get_untracked() == Some(false) {
                    searched.set(true);
                }
                return;
            };
            let old = shot.try_get_untracked().flatten();
            if old.as_ref().is_some_and(|o| o.key != focus.key) {
                shot.set(None);
                searched.set(false);
            }
            // Out of the cell while awaiting: a step never runs beside
            // another, so nothing else looks for it.
            let mut s = search.take();
            let found = s
                .step(
                    state,
                    &focus,
                    Bands::now(state),
                    now_ms(),
                    old.filter(|o| o.key == focus.key),
                )
                .await;
            search.replace(s);
            match found {
                Found::Pulse(new) => {
                    let _ = shot.try_set(Some(Arc::new(new)));
                    let _ = searched.try_set(true);
                }
                Found::Nothing => {
                    if searched.try_get_untracked() == Some(false) {
                        searched.set(true);
                    }
                }
                Found::NotYet => {}
            }
        }
    });

    // ── Drawing it ───────────────────────────────────────────────────────
    let measured = RwSignal::new(None::<Measured>);
    let drawn = RwSignal::new(None::<Drawn>);
    let scales = StoredValue::new(None::<Scales>);
    Effect::new(move |_| {
        let (w, h) = size.get();
        let current = shot.get();
        let look = look.get();
        let Some(canvas) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas.as_ref();
        let Some(ctx) = sized_context(canvas, w, h) else {
            return;
        };
        ctx.clear_rect(0.0, 0.0, w, h);
        let mut kept = scales.get_value();
        let made = current.and_then(|s| draw_shot(&ctx, (w, h), 1.0, &s, &look, &mut kept));
        scales.set_value(kept);
        measured.set(made.as_ref().map(|m| m.0));
        drawn.set(made.map(|m| m.1));
    });

    // ── The pulse's place on the spectrogram ─────────────────────────────
    let mark = Memo::new(move |_| {
        let m = measured.get()?;
        shot.with(|s| Some(s.as_ref()?.marked(&m)))
    });
    Effect::new(move |_| state.viewmode.pip_pulse_mark().set(mark.get()));
    on_cleanup(move || state.viewmode.pip_pulse_mark().set(None));

    // ── Text ─────────────────────────────────────────────────────────────
    let pointer = RwSignal::new(None::<(f64, f64)>);
    let on_move = move |ev: web_sys::PointerEvent| {
        if let Some(c) = canvas_ref.get_untracked() {
            let r = c.get_bounding_client_rect();
            pointer.set(Some((
                f64::from(ev.client_x()) - r.left(),
                f64::from(ev.client_y()) - r.top(),
            )));
        }
    };
    let readout = move || {
        let (x, y) = pointer.get()?;
        let d = drawn.get()?;
        let (px, py) = (x - d.plot.0, y - d.plot.1);
        if px < 0.0 || px > d.plot.2 || py < 0.0 || py > d.plot.3 {
            return None;
        }
        let khz = (d.hi_hz - py / d.plot.3 * (d.hi_hz - d.lo_hz)) / 1000.0;
        Some(match d.typical_x {
            Some(at) if px >= at => format!("Pointer: {khz:.1}\u{a0}kHz"),
            _ => format!(
                "Pointer: {}, {khz:.1}\u{a0}kHz",
                ms_text(d.left_s + px / d.px_per_s)
            ),
        })
    };
    let facts = move || measured.get().map(|m| facts_text(&m));
    let typical_line = move || {
        measured.get()?;
        look.with(Look::typical_text)
    };
    let when =
        Signal::derive(move || shot.with(|s| s.as_ref().map_or(String::new(), |s| s.when())));
    let empty = move || {
        (searched.get() && shot.with(Option::is_none)).then(|| {
            if sound_on.get() {
                NONE_YET
            } else if state.status.is_mobile().get() {
                "No pulse found. Scroll the spectrogram to a pulse."
            } else {
                "No pulse found. Point at a pulse in the spectrogram."
            }
        })
    };

    let overlay_button = move || {
        view! {
            <button
                class="pip-toggle"
                class:on=move || on_top.get()
                aria-pressed=move || on_top.get().to_string()
                title=move || {
                    if on_top.get() {
                        "Draw the typical call beside the pulse"
                    } else {
                        "Draw the typical call on top of the pulse"
                    }
                }
                on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
                on:click=move |_| {
                    let on = !on_top.get_untracked();
                    on_top.set(on);
                    settings::set_bool(keys::PIP_CALL_ON_PULSE, on);
                }
            >"Overlay"</button>
        }
    };
    let lock_off = Memo::new(move |_| {
        (shot.with(Option::is_none) && !is_locked.get()).then_some(Off::NoPulseShown)
    });
    // In a low box Overlay is here too: there is no line for it below.
    let head_buttons = view! {
        {move || (compact.get() && typical_line().is_some()).then(overlay_button)}
        <button
            class=move || format!("pip-toggle{}", off::class(lock_off.get()))
            class:on=move || is_locked.get()
            aria-pressed=move || is_locked.get().to_string()
            aria-disabled=move || off::aria(lock_off.get())
            title=move || {
                let title = if is_locked.get() {
                    "Show new pulses again"
                } else if for_all_tabs() {
                    "Keep this pulse here and in the sidebar"
                } else {
                    "Keep this pulse here"
                };
                off::title(state, title, lock_off.get())
            }
            on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
            on:click=move |ev| {
                if off::refused(state, &ev, || lock_off.get()) {
                    return;
                }
                if is_locked.get_untracked() {
                    kept_here.set(false);
                    if locked.with_untracked(Option::is_some) {
                        crate::region::unlock(state);
                    }
                } else if let Some(s) = shot.get_untracked() {
                    if untrack(for_all_tabs) {
                        crate::region::pulses::lock(state, &s.pulse);
                    } else {
                        kept_here.set(true);
                    }
                }
            }
        >"Lock"</button>
    }
    .into_any();

    view! {
        <PipFrame frame=frame detail=when tools=head_buttons>
            <div class="pip-picture" node_ref=body_ref>
                <canvas
                    node_ref=canvas_ref
                    on:pointermove=on_move
                    on:pointerleave=move |_| pointer.set(None)
                />
                {move || empty().map(|t| view! { <div class="pip-empty">{t}</div> })}
            </div>
            <div class="pip-text">
                <div class="pip-facts">{move || readout().or_else(facts)}</div>
                <Show when=move || typical_line().is_some()>
                    <div class="pip-typical">
                        <span class="pip-typical-name">
                            {move || typical_line().map(|t| t.0)}
                            <span class="pip-typical-kind">{move || typical_line().map(|t| t.1)}</span>
                        </span>
                        {move || (!compact.get()).then(overlay_button)}
                    </div>
                </Show>
            </div>
        </PipFrame>
    }
}

/// What a search gave.
pub(super) enum Found {
    Pulse(Shot),
    /// No pulse, or the one already shown.
    Nothing,
    /// Not searched now.
    NotYet,
}

/// The search's memory between steps.
pub(super) struct Search {
    columns: Option<(SoundKey, PulseColumns)>,
    /// The last search's moment and band, to skip searching again while
    /// paused.
    last: Option<(SoundKey, f64, (f32, f32))>,
    searched_ms: f64,
    shown_ms: f64,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            columns: None,
            last: None,
            searched_ms: f64::NEG_INFINITY,
            shown_ms: f64::NEG_INFINITY,
        }
    }
}

impl Search {
    /// Looks for the pulse at `focus`. `now` is the time in ms since any
    /// fixed moment: a video export counts from the video's first frame.
    pub(super) async fn step(
        &mut self,
        state: AppState,
        focus: &Focus,
        bands: Bands,
        now: f64,
        old: Option<Arc<Shot>>,
    ) -> Found {
        let going = matches!(focus.why, Why::Playing | Why::Live);
        let wait = if going { SEARCH_MS } else { 0.0 };
        if now - self.searched_ms < wait || (going && now - self.shown_ms < SHOW_MS) {
            return Found::NotYet;
        }
        if focus.why == Why::Rest {
            // The pulse shown stays while it is in view.
            let seen = visible_range(state)
                .zip(old.as_ref())
                .is_some_and(|((a, b), o)| {
                    let at = o.pulse.start_s + o.view_offset_s;
                    (a..=b).contains(&at)
                });
            if seen {
                return Found::NotYet;
            }
        }
        let rate = focus.key.rate;
        let band = with_margin(untrack(|| bands.for_pulses(state)).sought(rate), rate);
        if !going && self.last == Some((focus.key, focus.at_s, band)) {
            return Found::NotYet;
        }
        self.searched_ms = now;

        let stretch = stretch_s(rate);
        let (from, to) = match focus.why {
            Why::Live => (focus.at_s - stretch, focus.at_s),
            Why::Playing => (focus.at_s - stretch, focus.at_s + AHEAD_S),
            // In steps of an eighth, so a pointer that moves a little has
            // the same stretch.
            Why::Pointer | Why::Rest => {
                let step = stretch / 8.0;
                let mid = (focus.at_s / step).round() * step;
                (mid - stretch / 2.0, mid + stretch / 2.0)
            }
        };
        let (from, to) = (focus.sample(from), focus.sample(to));
        if self.columns.as_ref().is_none_or(|(k, _)| *k != focus.key) {
            self.columns = Some((focus.key, PulseColumns::new(rate)));
        }
        let Some((_, columns)) = self.columns.as_mut() else {
            return Found::NotYet;
        };
        if let Some((start, len)) = columns.move_to(from, to) {
            let Some(samples) = focus.read(state, start, len).await else {
                self.columns = None;
                // The samples may be on their way: not again at once.
                self.searched_ms = now + 400.0;
                return Found::NotYet;
            };
            columns.add(start, &samples);
        }
        self.last = Some((focus.key, focus.at_s, band));
        let pulses = columns.find(band);
        let Some(mut pulse) = choose(&pulses, focus) else {
            return Found::Nothing;
        };
        pulse.start_s = pulse.start_s.max(pulse.end_s - LONGEST_S);
        let same = old.is_some_and(|o| {
            (o.pulse.start_s - pulse.start_s).abs() < SAME_S
                && (o.pulse.end_s - pulse.end_s).abs() < SAME_S
        });
        if same {
            return Found::Nothing;
        }
        let room = room_s(&pulse);
        let start = focus.sample(pulse.start_s - room);
        let end = focus.sample(pulse.end_s + room);
        let start = match focus.why {
            Why::Live => start.max(crate::audio::mic_backend::live_ring_base()),
            _ => start,
        };
        let Some(samples) = focus
            .read(state, start, end.saturating_sub(start) as usize)
            .await
        else {
            return Found::NotYet;
        };
        self.shown_ms = now;
        Found::Pulse(Shot {
            key: focus.key,
            pulse,
            view_offset_s: focus.view_offset_s,
            from_s: start as f64 / f64::from(rate),
            samples,
        })
    }
}

/// The pulse to show: the newest one the play position has reached, the
/// newest one heard, or the one nearest to the pointer.
fn choose(pulses: &[Pulse], focus: &Focus) -> Option<Pulse> {
    let t = focus.at_s;
    match focus.why {
        Why::Playing => pulses.iter().rev().find(|p| p.start_s <= t),
        Why::Live => pulses.iter().rev().find(|p| {
            if p.unfinished {
                t - p.start_s > 0.15
            } else {
                t - p.end_s >= LIVE_AFTER_S
            }
        }),
        Why::Pointer | Why::Rest => {
            let away = |p: &Pulse| (p.start_s - t).max(t - p.end_s).max(0.0);
            pulses.iter().min_by(|a, b| away(a).total_cmp(&away(b)))
        }
    }
    .copied()
}

fn draw_pixels(
    ctx: &CanvasRenderingContext2d,
    pixels: &[u8],
    (cols, rows): (usize, usize),
    (x, y, w, h): (f64, f64, f64, f64),
) {
    let made = (|| {
        let image = web_sys::ImageData::new_with_u8_clamped_array_and_sh(
            wasm_bindgen::Clamped(pixels),
            cols as u32,
            rows as u32,
        )
        .ok()?;
        let el = web_sys::window()?
            .document()?
            .create_element("canvas")
            .ok()?;
        let el: HtmlCanvasElement = el.dyn_into().ok()?;
        el.set_width(cols as u32);
        el.set_height(rows as u32);
        let to: CanvasRenderingContext2d = el.get_context("2d").ok()??.dyn_into().ok()?;
        to.put_image_data(&image, 0.0, 0.0).ok()?;
        Some(el)
    })();
    if let Some(el) = made {
        let _ = ctx.draw_image_with_html_canvas_element_and_dw_and_dh(&el, x, y, w, h);
    }
}

/// The typical call as a thin line with a dark edge, so it shows on the
/// bright pulse and on the dark background. Thinner than the pulse, whose
/// shape stays visible round it.
fn draw_line_on_pulse(
    ctx: &CanvasRenderingContext2d,
    points: &[(f64, f64)],
    (x, y, w, h): (f64, f64, f64, f64),
    [r, g, b]: [u8; 3],
) {
    ctx.save();
    ctx.begin_path();
    ctx.rect(x, y, w, h);
    ctx.clip();
    ctx.set_line_cap("round");
    ctx.set_line_join("round");
    ctx.begin_path();
    for &(x, y) in points {
        ctx.line_to(x, y);
    }
    for (width, colour) in [
        (4.0, "rgba(0,0,0,0.75)".to_string()),
        (1.75, format!("rgb({r},{g},{b})")),
    ] {
        ctx.set_line_width(width);
        ctx.set_stroke_style_str(&colour);
        ctx.stroke();
    }
    ctx.restore();
}

fn draw_khz_axis(
    ctx: &CanvasRenderingContext2d,
    sc: Scales,
    (plot_w, plot_h): (f64, f64),
    y_of: impl Fn(f64) -> f64,
) {
    ctx.set_font("10px sans-serif");
    ctx.set_text_align("right");
    ctx.set_text_baseline("middle");
    ctx.set_fill_style_str("#aaa");
    let _ = ctx.fill_text("kHz", AXIS_W - 4.0, 7.0);
    let step = khz_step(
        (sc.hi_hz - sc.lo_hz) / 1000.0,
        (plot_h / 24.0).clamp(2.0, 6.0),
    );
    let mut khz = (sc.lo_hz / 1000.0 / step).ceil() * step;
    while khz <= sc.hi_hz / 1000.0 {
        let y = y_of(khz);
        // Clear of "kHz" at the top, and whole at the bottom.
        if y > 18.0 && y < plot_h - 4.0 {
            ctx.set_fill_style_str("rgba(255,255,255,0.13)");
            ctx.fill_rect(AXIS_W, y.round(), plot_w, 1.0);
            ctx.set_fill_style_str("#aaa");
            let _ = ctx.fill_text(&format!("{khz:.0}"), AXIS_W - 4.0, y);
        }
        khz += step;
    }
}

/// A bar with its length, under the picture's right end, or `inside` it on a
/// dark patch: at the lower left, as most bat calls end at the lower right.
fn draw_time_scale(
    ctx: &CanvasRenderingContext2d,
    span_s: f64,
    px_per_s: f64,
    (w, h): (f64, f64),
    inside: bool,
) {
    let ms = scale_bar_ms(span_s * 1000.0);
    let bar = ms / 1000.0 * px_per_s;
    let (mut x1, y) = (w - 6.0, h - FOOT_H / 2.0);
    ctx.set_font("10px sans-serif");
    if inside {
        let text = ctx
            .measure_text(&ms_text(ms / 1000.0))
            .map_or(30.0, |m| m.width());
        x1 = AXIS_W + 2.0 + text + 9.0 + bar;
        ctx.set_fill_style_str("rgba(0,0,0,0.65)");
        ctx.fill_rect(x1 - bar - text - 9.0, y - 7.0, bar + text + 13.0, 14.0);
    }
    ctx.set_fill_style_str(if inside { "#ddd" } else { "#bbb" });
    ctx.fill_rect(x1 - bar, y - 1.0, bar, 2.0);
    ctx.set_text_align("right");
    ctx.set_text_baseline("middle");
    let _ = ctx.fill_text(&ms_text(ms / 1000.0), x1 - bar - 5.0, y + 0.5);
}

/// "5.2 ms", "48 ms", "1.25 s".
fn ms_text(s: f64) -> String {
    let ms = s * 1000.0;
    if ms.abs() >= 1000.0 {
        format!("{s:.2}\u{a0}s")
    } else if ms.abs() >= 20.0 || ms.fract().abs() < 1e-6 {
        format!("{ms:.0}\u{a0}ms")
    } else {
        format!("{ms:.1}\u{a0}ms")
    }
}

/// Room between a pulse and its outline, px.
pub(super) const MARK_PAD: f64 = 3.0;

/// Where the outline of a pulse goes in a flat spectrogram `w` px wide that
/// shows the times `from` to `to` and the frequencies `lo` to `hi`: its left
/// edge and width in px, and the pulse's top and bottom in percent of the
/// height. `scale`: px of the picture for one px on screen. `None` when it is
/// outside the picture.
pub(super) fn mark_place(
    m: &Marked,
    (from, to): (f64, f64),
    (lo, hi): (f64, f64),
    w: f64,
    scale: f64,
) -> Option<(f64, f64, f64, f64)> {
    let x = |t: f64| (t - from) / (to - from) * w;
    // At least 8 px wide: zoomed out, a pulse is under a pixel.
    let pad = MARK_PAD * scale;
    let (x0, x1) = (x(m.from_s) - pad, x(m.to_s) + pad);
    let grow = (8.0 * scale - (x1 - x0)).max(0.0) / 2.0;
    let (x0, x1) = (x0 - grow, x1 + grow);
    let y = |hz: f64| ((hi - hz) / (hi - lo)).clamp(0.0, 1.0) * 100.0;
    (x1 > 0.0 && x0 < w).then(|| (x0, x1 - x0, y(m.hi_hz), y(m.lo_hz)))
}

/// An outline round the pulse the box shows, on the spectrogram. DOM
/// elements, so a new pulse does not redraw the spectrogram.
#[component]
pub fn PulseMark() -> impl IntoView {
    let state = expect_context::<AppState>();
    // In the flat picture: left and width in px, top and bottom in percent.
    let flat = Memo::new(move |_| {
        let m = state.viewmode.pip_pulse_mark().get()?;
        // On a scale of heard values the place is another one.
        if crate::heard_axis::heard_axis(&state).is_some() || state.viewmode.clean_view().get() {
            return None;
        }
        let w = state.viewmode.spectrogram_canvas_width().get();
        state.view.scroll_offset().track();
        state.view.zoom_level().track();
        let (_, top_hz) = view_scales(state)?;
        let lo = state.view.min_display_freq().get().unwrap_or(0.0);
        let hi = state.view.max_display_freq().get().unwrap_or(top_hz);
        mark_place(&m, visible_range(state)?, (lo, hi), w, 1.0)
    });
    let place = Memo::new(move |_| flat.get().filter(|_| !crate::view_3d::shown(state)));
    // In 3D: the four corners on the surface.
    let corners = Memo::new(move |_| {
        let (x, w, top, bottom) = flat.get()?;
        let height = crate::components::overflow_menu::chart_canvas_box().height;
        let floor = crate::view_3d::floor(
            state,
            state.viewmode.spectrogram_canvas_width().get(),
            height,
        )?;
        let (y0, y1) = (
            top / 100.0 * height - MARK_PAD,
            bottom / 100.0 * height + MARK_PAD,
        );
        Some(
            [(x, y0), (x + w, y0), (x + w, y1), (x, y1)]
                .map(|(x, y)| floor.project(x, y))
                .map(|(x, y)| format!("{x:.1},{y:.1}"))
                .join(" "),
        )
    });
    view! {
        <Show when=move || corners.get().is_some()>
            <svg class="pip-pulse-mark-3d">
                <polygon points=move || corners.get()/>
            </svg>
        </Show>
        <Show when=move || place.get().is_some()>
            <div
                class="pip-pulse-mark"
                style:left=move || format!("{:.1}px", place.get().map_or(0.0, |p| p.0))
                style:width=move || format!("{:.1}px", place.get().map_or(0.0, |p| p.1))
                style:top=move || format!("calc({:.2}% - 3px)", place.get().map_or(0.0, |p| p.2))
                style:bottom=move || {
                    format!("calc({:.2}% - 3px)", 100.0 - place.get().map_or(0.0, |p| p.3))
                }
            ></div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_stay_while_pulses_of_like_length_and_range_come() {
        let a = Scales::fit(None, 0.012, (40_000.0, 80_000.0), 192_000.0);
        assert_eq!(a.span_s, 0.02);
        assert_eq!((a.lo_hz, a.hi_hz), (30_000.0, 90_000.0));
        assert_eq!(
            Scales::fit(Some(a), 0.008, (42_000.0, 70_000.0), 192_000.0),
            a
        );
        // Too long, then too short, for the scale.
        assert_eq!(
            Scales::fit(Some(a), 0.03, (40_000.0, 80_000.0), 192_000.0).span_s,
            0.05
        );
        assert_eq!(
            Scales::fit(Some(a), 0.004, (40_000.0, 80_000.0), 192_000.0).span_s,
            0.005
        );
        // Nothing above what the recording can have.
        let c = Scales::fit(None, 0.012, (2_000.0, 20_000.0), 22_050.0);
        assert_eq!(c.hi_hz, 22_050.0);
        // Outside the frequencies shown.
        assert!(Scales::fit(Some(a), 0.012, (20_000.0, 60_000.0), 192_000.0).lo_hz <= 20_000.0);
    }

    #[test]
    fn a_steady_tone_gets_room_round_it() {
        let s = Scales::fit(None, 0.05, (109_000.0, 110_000.0), 192_000.0);
        assert!(s.hi_hz - s.lo_hz >= 20_000.0, "{s:?}");
        let s = Scales::fit(None, 0.05, (500.0, 600.0), 192_000.0);
        assert!(s.lo_hz >= 0.0 && s.hi_hz - s.lo_hz >= 2_000.0, "{s:?}");
    }

    #[test]
    fn the_search_goes_a_tenth_past_the_band() {
        let (lo, hi) = with_margin((78_000.0, 84_000.0), 384_000);
        assert!((lo - 70_200.0).abs() < 1.0 && (hi - 92_400.0).abs() < 1.0);
        assert_eq!(with_margin((300.0, 96_000.0), 192_000), (300.0, 96_000.0));
    }

    #[test]
    fn lengths_have_units() {
        assert_eq!(ms_text(0.0052), "5.2\u{a0}ms");
        assert_eq!(ms_text(0.005), "5\u{a0}ms");
        assert_eq!(ms_text(0.048), "48\u{a0}ms");
        assert_eq!(ms_text(1.25), "1.25\u{a0}s");
    }
}
