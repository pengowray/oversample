//! The pulse box's picture: where everything goes in it ([`Layout`]), the
//! spectrogram, and what is drawn over it.
//!
//! The spectrogram is that of the main view's Dual FFT (`PulsePictures`), kept
//! with the results of all measures. It takes some time to make, so until it
//! is ready the box shows [`Layout::quick`], with one FFT window.

use super::search::{top_hz, Shot};
use crate::bat_book::call_sketch::{self, Form};
use crate::canvas::spectrogram_renderer::Colormap;
use crate::components::species_panel::{
    draw_calls, drawn_form, khz_step, lower_first, scale_bar_ms, sketch_colormap,
};
use crate::dsp::pulse_find::{measure, picture, start_along, Frame as PictureFrame, Picture};
use crate::dsp::pulse_picture::{PulsePicture, PulsePictures};
use crate::live_sounds::Turns;
use crate::measure::{worker, Priority};
use crate::pip::scale::Scale;
use crate::pip::Marked;
use crate::source_layers::inset::Inset;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::measure::{Measure, PieceSound, Span};
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Quietest level drawn, below the pulse's loudest point, in dB.
const DEPTH_DB: f32 = 50.0;

/// The typical call drawn with the pulse.
#[derive(Clone, PartialEq)]
pub(in crate::components::pip) struct Typical {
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
pub(in crate::components::pip) struct Drawn {
    /// The picture's place on the canvas, CSS px.
    pub(super) plot: (f64, f64, f64, f64),
    pub(super) px_per_s: f64,
    /// Time at the left edge, from the pulse's start.
    pub(super) left_s: f64,
    pub(super) lo_hz: f64,
    pub(super) hi_hz: f64,
    /// Where the typical call's part begins, CSS px from the plot's left.
    pub(super) typical_x: Option<f64>,
}

const AXIS_W: f64 = 28.0;
const FOOT_H: f64 = 16.0;
/// A picture area lower than this has no room for the ms bar under it.
pub(super) const LOW_H: f64 = 90.0;

/// From this height on, CSS px, in a box that fills the window or the screen, the text is
/// larger and the kHz scale has more lines.
const HIGH_H: f64 = 480.0;

fn font(h: f64) -> &'static str {
    if h < HIGH_H {
        "10px sans-serif"
    } else {
        "13px sans-serif"
    }
}

/// How the pulse is drawn, and what is drawn with it.
#[derive(Clone, PartialEq)]
pub(in crate::components::pip) struct Look {
    colormap: Colormap,
    line_colours: Colormap,
    /// The typical call is drawn on the pulse, not beside it.
    on_top: bool,
    typical: Option<Typical>,
}

impl Look {
    /// As the app's settings are now. Tracked.
    pub(in crate::components::pip) fn now(state: AppState) -> Self {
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
    pub(in crate::components::pip) fn typical_text(&self) -> Option<(String, String)> {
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

/// The level that `share` of a picture is under, dB.
fn level_under(db: &[f32], share: f64) -> f32 {
    let mut db = db.to_vec();
    if db.is_empty() {
        return f32::MIN;
    }
    let at = ((db.len() - 1) as f64 * share) as usize;
    *db.select_nth_unstable_by(at, f32::total_cmp).1
}

/// The spectrogram of a pulse.
pub(in crate::components::pip) struct Made {
    pub(super) picture: Arc<Picture>,
    /// What it covers, with times from the start of the sound.
    pub(super) frame: PictureFrame,
}

/// Where the parts of the picture of one pulse go. CSS px and seconds.
pub(in crate::components::pip) struct Layout {
    size: (f64, f64),
    /// The area right of the kHz axis.
    plot: (f64, f64),
    /// The ms bar is inside the picture.
    bar_inside: bool,
    /// Width of the pulse's own part. The typical call beside it has the rest.
    pulse_w: f64,
    /// Seconds in that rest.
    typical_s: f64,
    px_per_s: f64,
    scale: Scale,
    /// Time at the left edge, from the start of the sound.
    left_s: f64,
    /// The typical call's line on the pulse: seconds from the first of the
    /// shot's samples, and Hz.
    line: Option<Vec<(f64, f64)>>,
    /// The spectrogram to make.
    pub(super) asked: PulsePicture,
    /// Columns and rows for [`Layout::quick`].
    quick: (usize, usize),
}

impl Layout {
    /// For the pulse `s` on `w` by `h` CSS px, with `density` pixels for each.
    /// `None` when there is no room.
    pub(in crate::components::pip) fn new(
        (w, h): (f64, f64),
        density: f64,
        s: &Shot,
        look: &Look,
    ) -> Option<Self> {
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
        let rate = s.sound.rate();
        let mut sc = s.scale;
        if let Some((a, b)) = look.typical.as_ref().and_then(|t| t.form.khz_extent()) {
            sc = sc.and_hz((a * 1000.0, b * 1000.0), top_hz(rate));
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
        let px_per_s = (plot_w - pads) / (sc.span_s + typical_s);
        let pulse_w = if beside.is_some() {
            sc.span_s * px_per_s
        } else {
            plot_w
        };
        let cols = pulse_w * density;
        let rows = (plot_h * density).round() as usize;
        let frame = PictureFrame {
            start_s: left_s,
            span_s: sc.span_s,
            lo_hz: sc.lo_hz,
            hi_hz: sc.hi_hz,
        };
        // Columns closer than an eighth of the window are all but equal: the
        // canvas fills in between, and playback keeps its frame rate.
        let apart = (sc.span_s / (window_s / 8.0)).ceil();
        Some(Self {
            size: (w, h),
            plot: (plot_w, plot_h),
            bar_inside,
            pulse_w,
            typical_s,
            px_per_s,
            scale: sc,
            left_s,
            line,
            asked: PulsePicture::new(frame, rate, (cols.round() as usize, rows)),
            quick: (cols.min(apart).round() as usize, rows),
        })
    }

    /// The spectrogram with one FFT window, in about a millisecond.
    pub(super) fn quick(&self, s: &Shot) -> Made {
        let frame = PictureFrame {
            start_s: self.left_s,
            span_s: self.scale.span_s,
            lo_hz: self.scale.lo_hz,
            hi_hz: self.scale.hi_hz,
        };
        let in_samples = PictureFrame {
            start_s: self.left_s - s.from_s,
            ..frame
        };
        let window_s = s.scale.window_s;
        let made = picture(&s.samples, s.sound.rate(), in_samples, self.quick, window_s);
        Made {
            picture: Arc::new(made),
            frame,
        }
    }

    /// The finished spectrogram, from the store. `None` when it has to be made
    /// first, and for live sound.
    pub(super) fn kept(&self, state: AppState, s: &Shot) -> Option<Made> {
        let sound = s.recording(state)?;
        let span = self.asked.span(sound.total);
        let pieces = crate::measure::stored::<PulsePictures>(&sound, &self.asked, span)?;
        Some(self.made(s, pieces.first()?.1.clone()))
    }

    /// The finished spectrogram of a recording's pulse, made now if need be.
    pub(in crate::components::pip) async fn wait(
        &self,
        state: AppState,
        s: &Shot,
        wanted: &dyn Fn() -> bool,
    ) -> Option<Made> {
        let sound = s.recording(state)?;
        let span = self.asked.span(sound.total);
        let pieces = crate::measure::pieces::<PulsePictures>(
            state,
            &sound,
            &self.asked,
            span,
            wanted,
            &|_| (),
        )
        .await?;
        Some(self.made(s, pieces.first()?.1.clone()))
    }

    pub(super) fn made(&self, s: &Shot, picture: Arc<Picture>) -> Made {
        Made {
            picture,
            frame: self.asked.frame(s.sound.rate()),
        }
    }

    /// Draws the pulse `s` with its spectrogram, and gives what the picture
    /// shows of the main view. `layers`: the source layers, when the main view
    /// has them.
    pub(in crate::components::pip) fn draw(
        &self,
        ctx: &CanvasRenderingContext2d,
        s: &Shot,
        look: &Look,
        spectrogram: &Made,
        layers: Option<&Inset>,
    ) -> (Marked, Drawn) {
        let (plot_w, plot_h) = self.plot;
        let (sc, left_s, px_per_s) = (self.scale, self.left_s, self.px_per_s);
        let p = s.pulse;
        let Made {
            picture: pic,
            frame,
        } = spectrogram;
        let m = measure(
            pic,
            *frame,
            (p.start_s - 0.001, p.end_s + 0.001),
            // Not the rumble under it, which can be the loudest.
            (
                (f64::from(p.lo_hz) - 1500.0).max(300.0),
                f64::from(p.hi_hz) + 1500.0,
            ),
        );
        // Louder sound beside the pulse is not all in the brightest colour.
        let top_db = m.peak_db.max(level_under(&pic.db, 0.95));
        let floor = (m.quiet_db + 3.0).clamp(top_db - DEPTH_DB, top_db - 15.0);
        let over = layers.map(|l| l.picture(s.sound.rate(), pic, frame));
        let pixels: Vec<u8> = pic
            .db
            .iter()
            .flat_map(|db| {
                let g = ((db - floor) / (top_db - floor)).clamp(0.0, 1.0) * 255.0;
                let rgb = look.colormap.apply(g as u8);
                let [r, g, b] = match &over {
                    Some(over) => {
                        let dim = layers
                            .filter(|_| over.is_some())
                            .map_or(1.0, |l| l.background);
                        crate::source_layers::overlay::under_layers(rgb, dim)
                    }
                    None => rgb,
                };
                [r, g, b, 255]
            })
            .collect();
        // The spectrogram can go on a little further than the picture.
        let shown = (sc.span_s / frame.span_s).min(1.0);
        let dims = (pic.cols, pic.rows);
        let place = (AXIS_W, 0.0, self.pulse_w, plot_h);
        draw_pixels(ctx, &pixels, dims, shown, place);
        if let Some(over) = over.flatten() {
            draw_pixels(ctx, &over, dims, shown, place);
        }

        let y_of = move |khz: f64| (sc.hi_hz - khz * 1000.0) / (sc.hi_hz - sc.lo_hz) * plot_h;
        let beside = look.typical.as_ref().filter(|_| !look.on_top);
        let typical_x = beside.map(|t| {
            let (x, typical_w) = (AXIS_W + self.pulse_w, plot_w - self.pulse_w);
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
            self.pulse_w
        });
        // Over both parts, so the calls can be compared.
        draw_khz_axis(ctx, sc, (plot_w, plot_h), y_of);
        if let Some(line) = &self.line {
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
        let across_s = sc.span_s + self.typical_s;
        draw_time_scale(ctx, across_s, px_per_s, self.size, self.bar_inside);
        let from_s = left_s + s.view_offset_s;
        (
            Marked {
                from_s,
                to_s: from_s + sc.span_s,
                lo_hz: sc.lo_hz,
                hi_hz: sc.hi_hz,
            },
            Drawn {
                plot: (AXIS_W, 0.0, plot_w, plot_h),
                px_per_s,
                left_s: left_s - m.start_s,
                lo_hz: sc.lo_hz,
                hi_hz: sc.hi_hz,
                typical_x,
            },
        )
    }
}

/// The finished spectrogram `asked` of a pulse of live sound, from the samples
/// that the shot has: the live buffer drops its oldest.
pub(super) async fn of_live(s: &Shot, asked: &PulsePicture) -> Option<Picture> {
    let rate = s.sound.rate();
    let first = (s.from_s * f64::from(rate)).round() as i64;
    let asked = asked.from_sample(first);
    let total = s.samples.len() as u64;
    let (start, end) = asked.span(total);
    let own = s.samples.get(start as usize..end as usize)?.to_vec();
    let sound = PieceSound {
        rate,
        total,
        span: Span {
            start,
            end,
            from: start,
            to: end,
        },
        alone: true,
        views: &[own],
    };
    if worker::takes::<PulsePictures>() {
        let needed = || Some(Priority::InView);
        if let Ok(sent) = worker::ask::<PulsePictures>(&asked, &sound, &needed).await {
            if let Ok(made) = worker::answer(sent, &needed).await {
                return Some(made.piece);
            }
        }
    }
    PulsePictures::piece(&asked, &sound, &Turns::default()).await
}

/// Draws RGBA `pixels`, of which the left `shown` part (0 to 1) fills the place.
fn draw_pixels(
    ctx: &CanvasRenderingContext2d,
    pixels: &[u8],
    (cols, rows): (usize, usize),
    shown: f64,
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
        let (cols, rows) = (cols as f64 * shown, rows as f64);
        let _ = ctx.draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
            &el, 0.0, 0.0, cols, rows, x, y, w, h,
        );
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
    ctx.set_font(font(plot_h));
    ctx.set_text_align("right");
    ctx.set_text_baseline("middle");
    ctx.set_fill_style_str("#aaa");
    let _ = ctx.fill_text("kHz", AXIS_W - 4.0, 7.0);
    let step = khz_step(
        (sc.hi_hz - sc.lo_hz) / 1000.0,
        if plot_h < HIGH_H {
            (plot_h / 24.0).clamp(2.0, 6.0)
        } else {
            (plot_h / 60.0).clamp(6.0, 14.0)
        },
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
    ctx.set_font(font(h));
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
pub(super) fn ms_text(s: f64) -> String {
    let ms = s * 1000.0;
    if ms.abs() >= 1000.0 {
        format!("{s:.2}\u{a0}s")
    } else if ms.abs() >= 20.0 || ms.fract().abs() < 1e-6 {
        format!("{ms:.0}\u{a0}ms")
    } else {
        format!("{ms:.1}\u{a0}ms")
    }
}
