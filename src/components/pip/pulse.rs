//! The pulse box: the newest pulse of the sound, enlarged, and beside it or
//! on top of it the typical call of the species chosen in the Bat book, on
//! the same ms and kHz scale.
//!
//! `dsp::pulse_find` finds the pulses in the stretch round the moment shown
//! (`pip::focus`). The picture is computed from the samples, not taken from
//! the spectrogram's tiles, which at a zoomed-out level have too few columns
//! for the pulse's shape.
//!
//! The picture changes only when another pulse comes. All pulses of a
//! recording have one scale (`pip::scale`) and start at the same place. The
//! mouse wheel sets its ms for as long as the recording is open. No
//! text about the pulse is under the picture: when there was, a second line of
//! it made the picture lower. The outline on the spectrogram is round what the
//! picture shows.

use super::{now_ms, Frame, PipFrame};
use crate::bat_book::call_sketch::{self, Form};
use crate::canvas::spectrogram_renderer::Colormap;
use crate::components::species_panel::{
    draw_calls, drawn_form, khz_step, lower_first, scale_bar_ms, sized_context, sketch_colormap,
};
use crate::dsp::pulse_find::{
    measure, picture, start_along, Frame as PictureFrame, Pulse, PulseBand, PulseColumns,
};
use crate::format_time::format_time_display;
use crate::off::{self, Off};
use crate::pip::focus::{view_scales, visible_range, Bands, Focus, Opened, SoundId, Why};
use crate::pip::scale::{Scale, Steady};
use crate::pip::Marked;
use crate::region::pulses::{band_of, sample};
use crate::region::{Part, Sound};
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::every;
use leptos::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

const TICK_MS: i32 = 60;
/// How far the wheel turns for one step of the time scale, px. A notch of a
/// mouse wheel is 50 to 120.
const WHEEL_STEP_PX: f64 = 50.0;
/// While sound goes on, a picture stays at least this long: calls in a
/// feeding buzz come up to 200 a second.
const SHOW_MS: f64 = 300.0;
/// While sound goes on, the stretch is searched this often.
const SEARCH_MS: f64 = 110.0;
/// How far past the play position a recording is read, so a pulse is shown
/// whole when the play position reaches it.
const AHEAD_S: f64 = 0.12;
/// A live pulse is shown once there is sound for the rest of the picture, but
/// at least and at most this long after its end.
const LIVE_AFTER_S: f64 = 0.02;
const LIVE_AFTER_MOST_S: f64 = 0.12;
/// Times closer than this are of the same pulse, seconds.
const SAME_S: f64 = 0.004;
/// Longest part of a sound that is drawn: its last 2 s.
const LONGEST_S: f64 = 2.0;
/// With fewer pulses than this in a look through the recording, the scale is
/// chosen from those near the moment shown too.
const FEW: usize = 4;
/// The scale is chosen again when the band searched has been another one for
/// this long.
const BAND_SETTLE_MS: f64 = 400.0;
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

/// Seconds of sound kept each side of a pulse: enough to fill the picture,
/// also when a long typical call on the pulse makes it wider.
fn room_s(scale: Scale) -> f64 {
    scale.span_s.max(0.06)
}

/// The pulse shown, with the samples round it.
pub(super) struct Shot {
    sound: SoundId,
    pub(super) pulse: Pulse,
    view_offset_s: f64,
    /// Where `samples` start, seconds.
    from_s: f64,
    samples: Arc<Vec<f32>>,
    scale: Scale,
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
    let pic = picture(&s.samples, s.sound.rate(), frame, (96, 72), window_s);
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

/// Shown while sound goes on and no pulse has come.
pub(super) const NONE_YET: &str = "No pulse found yet";

impl Shot {
    /// A pulse of the sound that `focus` is in.
    async fn read(state: AppState, focus: &Focus, pulse: Pulse, scale: Scale) -> Option<Self> {
        let sound = match focus.recording() {
            Some(sound) => sound,
            None => Sound::live(state).filter(|s| s.id() == focus.sound())?,
        };
        let shot = Self::of(state, &sound, pulse, scale).await?;
        Some(Self {
            view_offset_s: focus.view_offset_s,
            ..shot
        })
    }

    /// The pulse `pulse` of `sound`. `None` when the sound cannot be read.
    async fn of(state: AppState, sound: &Sound, pulse: Pulse, scale: Scale) -> Option<Self> {
        let room = room_s(scale);
        // The live buffer drops its oldest sound.
        let first = match sound.source {
            Some(_) => 0,
            None => crate::audio::mic_backend::live_ring_base(),
        };
        let from = sound.sample(pulse.start_s - room).max(first);
        let to = sound.sample(pulse.end_s + room);
        let read = sound.read(state, &[sound.key.view], from, to).await?;
        Some(Self {
            sound: sound.id(),
            pulse,
            view_offset_s: 0.0,
            from_s: from as f64 / sound.rate(),
            samples: Arc::new(read.into_iter().next()?),
            scale,
        })
    }

    /// The same pulse with another scale. When its start is no longer in the
    /// live buffer, the picture has only the samples read before.
    async fn at_scale(&self, state: AppState, scale: Scale) -> Self {
        let sound = match self.sound.file() {
            Some(file) => Sound::of_file(state, file, |_| Some(self.sound.view())),
            None => Sound::live(state),
        };
        let again = match sound.filter(|s| s.id() == self.sound) {
            Some(sound) => Self::of(state, &sound, self.pulse, scale).await,
            None => None,
        };
        let (from_s, samples) = again
            .filter(|a| a.from_s <= self.pulse.start_s)
            .map_or_else(
                || (self.from_s, self.samples.clone()),
                |a| (a.from_s, a.samples),
            );
        Self {
            sound: self.sound.clone(),
            pulse: self.pulse,
            view_offset_s: self.view_offset_s,
            from_s,
            samples,
            scale,
        }
    }

    fn shows(&self, part: &Part) -> bool {
        let (start, end) = part.secs();
        self.sound == part.sound.id()
            && (self.pulse.start_s - start).abs() < SAME_S
            && (self.pulse.end_s - end).abs() < SAME_S
    }

    /// `new` goes on after the end this picture was made with.
    fn grew(&self, new: &Pulse) -> bool {
        self.pulse.unfinished && new.end_s > self.pulse.end_s + SAME_S
    }

    /// `new` is the pulse shown, found again. Its ends are then a little
    /// different: the noise floor is that of the stretch searched.
    fn is_again(&self, new: &Pulse) -> bool {
        let old = &self.pulse;
        let both = old.end_s.min(new.end_s) - old.start_s.max(new.start_s);
        let either = old.end_s.max(new.end_s) - old.start_s.min(new.start_s);
        both >= 0.6 * either || either - both < SAME_S
    }

    /// `new` is whole in the picture.
    fn has(&self, new: &Pulse) -> bool {
        let left = self.scale.left_s(self.pulse.start_s, self.pulse.end_s);
        let read_to = self.from_s + self.samples.len() as f64 / f64::from(self.sound.rate());
        new.start_s >= left && new.end_s <= (left + self.scale.span_s).min(read_to)
    }

    /// When the pulse starts, in the main view's time.
    pub(super) fn when(&self) -> String {
        format_time_display(self.pulse.start_s + self.view_offset_s, 2)
    }
}

/// The level that `share` of a picture is under, dB.
fn level_under(db: &[f32], share: f64) -> f32 {
    let mut db = db.to_vec();
    if db.is_empty() {
        return f32::MIN;
    }
    let at = ((db.len() - 1) as f64 * share) as usize;
    *db.select_nth_unstable_by(at, f32::total_cmp).1
}

/// Draws the pulse `s` on `w` by `h` CSS px, with `density` pixels for each,
/// and gives what the picture shows of the main view. `None` when there is no
/// room.
pub(super) fn draw_shot(
    ctx: &CanvasRenderingContext2d,
    (w, h): (f64, f64),
    density: f64,
    s: &Shot,
    look: &Look,
) -> Option<(Marked, Drawn)> {
    let plot_w = w - AXIS_W;
    // A low picture has the ms bar inside it.
    let bar_inside = h < LOW_H;
    let plot_h = if bar_inside { h } else { h - FOOT_H };
    if plot_w <= 40.0 || plot_h <= 30.0 {
        return None;
    }
    let p = s.pulse;
    let window_s = s.scale.window_s;
    let beside = look.typical.as_ref().filter(|_| !look.on_top);
    let line = look
        .typical
        .as_ref()
        .filter(|_| look.on_top)
        .map(|t| line_on_pulse(s, t, window_s));
    // Zoomed in, the pulse keeps half of the picture.
    let most_s = if s.scale.by_user {
        s.scale.span_s
    } else {
        f64::INFINITY
    };
    let typical_s = beside.map_or(0.0, |t| t.length_s().min(most_s));
    let pads = if beside.is_some() {
        2.0 * call_sketch::STRIP_PAD
    } else {
        0.0
    };
    let top_hz = top_hz(s.sound.rate());
    let mut sc = s.scale;
    if let Some((a, b)) = look.typical.as_ref().and_then(|t| t.form.khz_extent()) {
        sc = sc.and_hz((a * 1000.0, b * 1000.0), top_hz);
    }
    // The line on the pulse is whole in the picture too, unless the user has
    // zoomed in.
    let ends = line
        .as_ref()
        .and_then(|l| Some((l.first()?.0 + s.from_s, l.last()?.0 + s.from_s)));
    let ends = ends.filter(|_| !sc.by_user);
    if let Some((a, b)) = ends {
        sc.span_s = sc.span_s.max((b - a) / 0.9);
    }
    let mut left_s = sc.left_s(p.start_s, p.end_s);
    if let Some((a, b)) = ends {
        let pad = 0.04 * sc.span_s;
        left_s = left_s.min(a - pad).max(b + pad - sc.span_s);
    }

    let part_s = sc.span_s;
    let px_per_s = (plot_w - pads) / (part_s + typical_s);
    let pulse_w = if beside.is_some() {
        part_s * px_per_s
    } else {
        plot_w
    };
    let typical_w = plot_w - pulse_w;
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
    let pic = picture(&s.samples, s.sound.rate(), picture_frame, dims, window_s);
    let m = measure(
        &pic,
        picture_frame,
        (p.start_s - s.from_s - 0.001, p.end_s - s.from_s + 0.001),
        // Not the rumble under it, which can be the loudest.
        (
            (f64::from(p.lo_hz) - 1500.0).max(300.0),
            f64::from(p.hi_hz) + 1500.0,
        ),
    );
    // Louder sound beside the pulse is not all in the brightest colour.
    let top_db = m.peak_db.max(level_under(&pic.db, 0.95));
    let floor = (m.quiet_db + 3.0).clamp(top_db - DEPTH_DB, top_db - 15.0);
    let pixels: Vec<u8> = pic
        .db
        .iter()
        .flat_map(|db| {
            let g = ((db - floor) / (top_db - floor)).clamp(0.0, 1.0) * 255.0;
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
    draw_time_scale(ctx, part_s + typical_s, px_per_s, (w, h), bar_inside);
    let from_s = left_s + s.view_offset_s;
    Some((
        Marked {
            from_s,
            to_s: from_s + part_s,
            lo_hz: sc.lo_hz,
            hi_hz: sc.hi_hz,
        },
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
    let zoom = Memo::new(move |_| zoom_now(state));

    // ── Finding the pulse ────────────────────────────────────────────────
    let search = Rc::new(RefCell::new(Search::default()));
    every(TICK_MS, move || {
        let search = search.clone();
        async move {
            let shown = shot.try_get_untracked().flatten();
            if let Some(shown) = shown {
                let mut s = search.take();
                s.zoom = zoom.try_get_untracked().flatten();
                let new = s.with_zoom(state, &shown).await;
                search.replace(s);
                if let Some(new) = new {
                    let _ = shot.try_set(Some(Arc::new(new)));
                }
            }
            if kept_here.try_get_untracked() != Some(false) {
                return;
            }
            if let Some(part) = locked.try_get_untracked().flatten() {
                let there = shot.with_untracked(|s| s.as_ref().is_some_and(|s| s.shows(&part)));
                if !there {
                    let mut s = search.take();
                    let new = s.locked(state, &part).await;
                    search.replace(s);
                    if let Some(new) = new {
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
            let sound = focus.sound();
            if old.as_ref().is_some_and(|o| o.sound != sound) {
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
                    old.filter(|o| o.sound == sound),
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
    let mark = RwSignal::new(None::<Marked>);
    let drawn = RwSignal::new(None::<Drawn>);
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
        let made = current.and_then(|s| draw_shot(&ctx, (w, h), 1.0, &s, &look));
        mark.set(made.as_ref().map(|m| m.0));
        drawn.set(made.map(|m| m.1));
    });

    // ── The picture's place on the spectrogram ───────────────────────────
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
        let from_start = d.left_s + px / d.px_per_s;
        let on_pulse = from_start >= 0.0 && d.typical_x.is_none_or(|at| px < at);
        let khz = format!("{khz:.1}\u{a0}kHz");
        Some(if on_pulse {
            format!("{khz}, {} from start", ms_text(from_start))
        } else {
            khz
        })
    };
    // Turned down, the picture has more time in it, as in the main view.
    let turned = StoredValue::new(0.0);
    let on_wheel = move |ev: web_sys::WheelEvent| {
        // Sideways, the phone's strip scrolls to the other boxes.
        if ev.delta_y().abs() <= ev.delta_x().abs() {
            return;
        }
        ev.prevent_default();
        let Some(scale) = shot.with_untracked(|s| s.as_ref().map(|s| s.scale)) else {
            return;
        };
        let px = match ev.delta_mode() {
            web_sys::WheelEvent::DOM_DELTA_PIXEL => 1.0,
            _ => 33.0,
        };
        // A pinch on a touchpad comes as Ctrl with small steps.
        let pinch = if ev.ctrl_key() { 8.0 } else { 1.0 };
        let mut sum = turned.get_value();
        if sum * ev.delta_y() < 0.0 {
            sum = 0.0;
        }
        sum += ev.delta_y() * px * pinch;
        if sum.abs() >= WHEEL_STEP_PX {
            // The picture can be a step behind the wheel.
            let at = Scale {
                span_s: zoom.get_untracked().unwrap_or(scale.span_s),
                ..scale
            };
            let open = untrack(|| Opened::now(state));
            let span_s = at.next_span_s(sum < 0.0);
            state.viewmode.pip_pulse_zoom().set(Some((open, span_s)));
            sum = 0.0;
        }
        turned.set_value(sum);
    };
    let typical_line = move || look.with(Look::typical_text);
    // In the title bar, where no text changes the picture's size.
    let detail = Signal::derive(move || {
        readout().unwrap_or_else(|| shot.with(|s| s.as_ref().map_or(String::new(), |s| s.when())))
    });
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
        <PipFrame frame=frame detail=detail tools=head_buttons>
            <div class="pip-picture" node_ref=body_ref on:wheel=on_wheel>
                <canvas
                    node_ref=canvas_ref
                    on:pointermove=on_move
                    on:pointerleave=move |_| pointer.set(None)
                />
                {move || empty().map(|t| view! { <div class="pip-empty">{t}</div> })}
                // On the line of the ms bar, at the other end of it.
                <Show when=move || zoom.get().is_some()>
                    <button
                        class="pip-toggle pip-auto-scale"
                        class:right=move || size.get().1 < LOW_H
                        title="Back to the automatic time scale"
                        on:click=move |_| state.viewmode.pip_pulse_zoom().set(None)
                    >"Auto"</button>
                </Show>
            </div>
            <Show when=move || typical_line().is_some()>
                <div class="pip-text">
                    <div class="pip-typical">
                        <span class="pip-typical-name">
                            {move || typical_line().map(|t| t.0)}
                            <span class="pip-typical-kind">{move || typical_line().map(|t| t.1)}</span>
                        </span>
                        {move || (!compact.get()).then(overlay_button)}
                    </div>
                </div>
            </Show>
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
    columns: Option<(SoundId, PulseColumns)>,
    /// The last search's moment and band, to skip searching again while
    /// paused.
    last: Option<(SoundId, f64, PulseBand)>,
    searched_ms: f64,
    shown_ms: f64,
    scale: Option<Chosen>,
    /// The band now, and since when.
    band: Option<(PulseBand, f64)>,
    /// The seconds across the picture that the user has chosen.
    zoom: Option<f64>,
}

/// The seconds across the picture that the user has chosen for what is open.
/// Tracked.
fn zoom_now(state: AppState) -> Option<f64> {
    let open = Opened::now(state);
    state
        .viewmode
        .pip_pulse_zoom()
        .with(|z| z.as_ref().filter(|(at, _)| *at == open).map(|z| z.1))
}

/// The scale of a recording or a live session, chosen from its pulses in
/// `band`.
struct Chosen {
    sound: SoundId,
    band: PulseBand,
    steady: Steady,
}

/// The highest frequency there can be, Hz.
fn top_hz(rate: u32) -> f64 {
    f64::from(rate) / 2.0
}

impl Default for Search {
    fn default() -> Self {
        Self {
            columns: None,
            last: None,
            searched_ms: f64::NEG_INFINITY,
            shown_ms: f64::NEG_INFINITY,
            scale: None,
            band: None,
            zoom: None,
        }
    }
}

impl Search {
    /// With the user's zoom. Not tracked.
    pub(super) fn on(state: AppState) -> Self {
        Self {
            zoom: untrack(|| zoom_now(state)),
            ..Self::default()
        }
    }

    /// `auto` with the user's zoom.
    fn zoomed(&self, auto: Scale) -> Scale {
        self.zoom.map_or(auto, |span_s| auto.at_span(span_s))
    }

    /// `shot` with the zoom now. `None` when it has that already.
    async fn with_zoom(&self, state: AppState, shot: &Shot) -> Option<Shot> {
        let now = shot.scale.by_user.then_some(shot.scale.span_s);
        if now == self.zoom {
            return None;
        }
        let chosen = self.scale.as_ref().filter(|c| c.sound == shot.sound)?;
        let scale = self.zoomed(chosen.steady.scale());
        Some(shot.at_scale(state, scale).await)
    }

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
        let (sound, rate) = (focus.sound(), focus.key.rate);
        let band = untrack(|| band_of(state, bands, rate));
        if let Some((old, scale)) = old
            .as_ref()
            .zip(self.rescaled(state, focus, band, now).await)
        {
            let again = Shot::read(state, focus, old.pulse, scale).await;
            return again.map_or(Found::NotYet, Found::Pulse);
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
        let now_at = Some((sound.clone(), focus.at_s, band));
        if !going && self.last == now_at {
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
        if self.columns.as_ref().is_none_or(|(s, _)| *s != sound) {
            self.columns = Some((sound.clone(), PulseColumns::new(rate)));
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
        self.last = now_at;
        let pulses = columns.find((band.lo_hz, band.hi_hz));
        let scale = self.scale.as_ref().filter(|c| c.sound == sound);
        // Live, the sound after the pulse has to come first.
        let after = |p: &Pulse| {
            let right = scale
                .map(|c| self.zoomed(c.steady.scale()))
                .map_or(0.0, |s| s.left_s(p.start_s, p.end_s) + s.span_s - p.end_s);
            right.clamp(LIVE_AFTER_S, LIVE_AFTER_MOST_S)
        };
        let Some(mut pulse) = choose(&pulses, focus, after) else {
            return Found::Nothing;
        };
        if let Some(old) = &old {
            if old.grew(&pulse) && old.pulse.end_s > pulse.start_s {
                pulse.start_s = old.pulse.start_s;
            } else if old.is_again(&pulse) || (going && old.has(&pulse)) {
                return Found::Nothing;
            } else if going && pulse.start_s < old.pulse.start_s && old.pulse.start_s <= focus.at_s
            {
                // The newest pulse was not found this time.
                return Found::Nothing;
            }
        }
        pulse.start_s = pulse.start_s.max(pulse.end_s - LONGEST_S);
        let recording = focus.recording();
        let Some(scale) = self
            .scale_for(state, sound, recording.as_ref(), band, &pulse, &pulses)
            .await
        else {
            return Found::NotYet;
        };
        let Some(shot) = Shot::read(state, focus, pulse, scale).await else {
            return Found::NotYet;
        };
        self.shown_ms = now;
        Found::Pulse(shot)
    }

    /// The locked pulse `part`.
    async fn locked(&mut self, state: AppState, part: &Part) -> Option<Shot> {
        let (start_s, end_s) = part.secs();
        let (sound, rate) = (part.sound.id(), part.sound.key.rate);
        let (lo, hi) = part.band.unwrap_or((0.0, top_hz(rate)));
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
        let band = untrack(|| band_of(state, Bands::now(state), rate));
        let scale = self
            .scale_for(state, sound, Some(&part.sound), band, &pulse, &[pulse])
            .await?;
        Shot::of(state, &part.sound, pulse, scale).await
    }

    /// The scale for `pulse`: that of the recording it is in, or else the one
    /// that suits the pulses found with it, `near`.
    async fn scale_for(
        &mut self,
        state: AppState,
        sound: SoundId,
        recording: Option<&Sound>,
        band: PulseBand,
        pulse: &Pulse,
        near: &[Pulse],
    ) -> Option<Scale> {
        if self.scale.as_ref().is_none_or(|c| c.sound != sound) {
            let mut seen = match recording {
                Some(sound) => sample(state, sound, &band).await,
                None => Vec::new(),
            };
            if seen.len() < FEW {
                seen.extend_from_slice(near);
            }
            let steady = Steady::new(&seen, top_hz(sound.rate()))?;
            self.scale = Some(Chosen {
                sound,
                band,
                steady,
            });
        }
        let auto = self.scale.as_mut()?.steady.next(pulse);
        Some(self.zoomed(auto))
    }

    /// The recording's new scale after the band searched has changed: other
    /// sounds are shown now. `None` when it is the same.
    async fn rescaled(
        &mut self,
        state: AppState,
        focus: &Focus,
        band: PulseBand,
        now: f64,
    ) -> Option<Scale> {
        if self.band.is_none_or(|(b, _)| b != band) {
            self.band = Some((band, now));
        }
        let (_, since) = self.band?;
        let sound = focus.sound();
        let chosen = self.scale.as_mut().filter(|c| c.sound == sound)?;
        // Not at each step of a drag that moves the band.
        if chosen.band == band || now - since < BAND_SETTLE_MS {
            return None;
        }
        chosen.band = band;
        let seen = sample(state, &focus.recording()?, &band).await;
        let steady = Steady::new(&seen, top_hz(sound.rate()))?;
        let new = steady.scale();
        let changed = new != chosen.steady.scale();
        chosen.steady = steady;
        changed.then(|| self.zoomed(new))
    }
}

/// The pulse to show: the newest one the play position has reached, the
/// newest one heard with `after` seconds of sound after it, or the one nearest
/// to the pointer.
fn choose(pulses: &[Pulse], focus: &Focus, after: impl Fn(&Pulse) -> f64) -> Option<Pulse> {
    let t = focus.at_s;
    match focus.why {
        Why::Playing => pulses.iter().rev().find(|p| p.start_s <= t),
        Why::Live => pulses.iter().rev().find(|p| {
            if p.unfinished {
                t - p.start_s > 0.15
            } else {
                t - p.end_s >= after(p)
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
    sc: Scale,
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

/// Room between the outline and what it is round, px.
pub(super) const MARK_PAD: f64 = 3.0;

/// Where the outline of the box's picture goes in a flat spectrogram `w` px wide that
/// shows the times `from` to `to` and the frequencies `lo` to `hi`: its left
/// edge and width in px, and the picture's top and bottom in percent of the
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
    // At least 8 px wide: zoomed out, the picture is under a pixel.
    let pad = MARK_PAD * scale;
    let (x0, x1) = (x(m.from_s) - pad, x(m.to_s) + pad);
    let grow = (8.0 * scale - (x1 - x0)).max(0.0) / 2.0;
    let (x0, x1) = (x0 - grow, x1 + grow);
    let y = |hz: f64| ((hi - hz) / (hi - lo)).clamp(0.0, 1.0) * 100.0;
    (x1 > 0.0 && x0 < w).then(|| (x0, x1 - x0, y(m.hi_hz), y(m.lo_hz)))
}

/// An outline on the spectrogram round what the box shows enlarged. DOM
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
    fn lengths_have_units() {
        assert_eq!(ms_text(0.0052), "5.2\u{a0}ms");
        assert_eq!(ms_text(0.005), "5\u{a0}ms");
        assert_eq!(ms_text(0.048), "48\u{a0}ms");
        assert_eq!(ms_text(1.25), "1.25\u{a0}s");
    }
}
