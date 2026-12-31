//! The voice's marks over the spectrogram: each frame's formants as dots, from
//! the pieces in view that are measured (`voice::VoiceStrip`). The pitch has its own strip below
//! the spectrogram (`components::pitch_strip`).
//!
//! Formants are dots with nothing joining them, and a frame without
//! formants draws nothing: the marks show only what was measured.

use crate::canvas::spectrogram_renderer::freq_to_y;
use crate::dsp::formant_follow::FormantPath;
use crate::dsp::voice::VoicePiece;
use crate::state::store_fields::*;
use crate::state::{AppState, MainView};
use crate::view_3d::Ball;
use crate::voice::VoiceResult;
use leptos::prelude::*;
use oversample_core::measure::Span;
use std::sync::Arc;
use web_sys::CanvasRenderingContext2d;

/// The pitch line's colour, in the pitch strip: light blue, apart from the
/// formant dots and from the white line of the Reassignment view.
pub const PITCH_COLOR: &str = "#8fd8ff";
/// The pitch strip's syllable ticks and pause bars. They differ in shape too.
pub const SYLLABLE_COLOR: &str = "#ffffff";
pub const PAUSE_COLOR: &str = "#a9b0b8";
/// Dark edge round each dot, so the marks read on every colour of every
/// colour map.
const EDGE_COLOR: &str = "rgba(0, 0, 0, 0.7)";

// ── Formant colours ─────────────────────────────────────────────────────
// The F1 to F4 labels and the swatches in the Voice table name the dots, so
// colour is never the only cue.

/// F1 to F4 in a file: the annotations that Keep makes, and the dots over the
/// spectrogram's colour maps. F1 and F2 sit in the loudest parts of the
/// picture, which are yellow, orange or red in most colour maps, so they get
/// white and magenta; F3 and F4, over the quieter teal, green and purple, get
/// orange and yellow. Each formant differs from its neighbours in lightness as
/// well as hue, so they stay apart for colour-blind viewers.
pub const FORMANT_COLORS: [&str; 4] = ["#ffffff", "#ff5ce1", "#ff9640", "#ffe14d"];

/// How the formant dots look: their colours, F1 to F4, and their size.
#[derive(Clone, Copy, PartialEq)]
pub struct FormantDots {
    pub colors: [&'static str; 4],
    radius: f64,
}

impl FormantDots {
    /// On the spectrogram's colour maps. Green dots are hard to see there.
    const ON_COLOUR_MAP: Self = Self {
        colors: FORMANT_COLORS,
        radius: 1.8,
    };
    /// On a grey picture with coloured lines: the Abstract view's strokes and
    /// Echo separation's layers. White, pink, cyan, gold and violet each mean
    /// something there, so all formants are green, light and dark in turn so
    /// that neighbours differ. They are larger because they lie on wide lines.
    const ON_COLOURED_LINES: Self = Self {
        colors: ["#d9ff9e", "#35d95f", "#d9ff9e", "#35d95f"],
        radius: 2.2,
    };

    pub fn over(coloured_lines: bool) -> Self {
        if coloured_lines {
            Self::ON_COLOURED_LINES
        } else {
            Self::ON_COLOUR_MAP
        }
    }

    /// The dots in the main view now, for a legend of them. Tracked.
    pub fn on_screen(state: AppState) -> Self {
        let is_abstract = state.viewmode.main_view().get() == MainView::Abstract;
        Self::over(is_abstract || crate::source_layers::overlay::on(state))
    }
}

const DOT_EDGE: f64 = 0.8;
/// Dots closer than this (in CSS pixels) would merge into a bar, so only
/// every n-th frame is drawn. A dot with its edge is 5.2 or 6 px across, so at
/// 3 px apart they still touched.
const MIN_DOT_SPACING: f64 = 6.0;

/// Each column of [`dim_filtered_out`] is this wide, in CSS pixels.
const DIM_STEP: f64 = 2.0;
const DIM_COLOR: &str = "rgba(0, 0, 0, 0.55)";

const LABEL_FONT: &str = "11px \"Segoe UI\", system-ui, sans-serif";
const LABEL_HEIGHT: f64 = 14.0;
const LABEL_PAD: f64 = 3.0;
/// Room in each label for the dot it names.
const SWATCH_W: f64 = 10.0;
const LABEL_TEXT: &str = "#e6e6e6";

/// Where the spectrogram is on screen.
pub struct MarksView {
    /// Time at the canvas's left edge, in seconds.
    pub scroll_s: f64,
    /// Canvas pixels per second.
    pub px_per_sec: f64,
    /// Frequency range on screen, in Hz.
    pub min_freq: f64,
    pub max_freq: f64,
    pub width: f64,
    pub height: f64,
    /// Width of the frequency axis drawn at the left edge, 0 when none is
    /// drawn. Labels stay clear of it.
    pub axis_width: f64,
}

/// Draws the formant dots of `pieces`, whose frames are `hop_s` apart, and
/// at the end of the Voice tab's part (`counted`) their labels, where they
/// fit. In 3D it doesn't draw the dots but gives them as balls to put on the
/// surface: dots drawn on the surface are stretched by its slopes.
pub fn draw_voice_marks(
    ctx: &CanvasRenderingContext2d,
    pieces: &[(Span, Arc<VoicePiece>)],
    hop_s: f64,
    counted: Option<&VoiceResult>,
    view: &MarksView,
    dots: FormantDots,
) -> Vec<Ball> {
    let mut balls = Vec::new();
    if view.px_per_sec <= 0.0 || view.max_freq <= view.min_freq || hop_s <= 0.0 {
        return balls;
    }
    let in_3d = crate::view_3d::drawing_marks();
    let x_of = |t: f64| (t - view.scroll_s) * view.px_per_sec;
    let y_of = |f: f64| freq_to_y(f, view.min_freq, view.max_freq, view.height);
    let in_band = |f: f64| f >= view.min_freq && f <= view.max_freq;
    // Frames are in time order.
    let (left, right) = crate::view_3d::across(view.width);
    let time_at = |x: f64| view.scroll_s + x / view.px_per_sec;
    let (from, to) = (time_at(left), time_at(right));
    let frames = || {
        pieces.iter().flat_map(|(_, p)| {
            let f = p.frames();
            let first = f.partition_point(|f| f.time_s < from);
            f[first..].iter().take_while(|f| f.time_s <= to)
        })
    };

    ctx.save();
    ctx.begin_path();
    ctx.rect(left, 0.0, right - left, view.height);
    ctx.clip();

    // Formants F1 to F4, as the table lists them. Every n-th frame, counted
    // from the recording's start, so the same dots stay while scrolling.
    let step = (MIN_DOT_SPACING / (hop_s * view.px_per_sec))
        .ceil()
        .max(1.0) as u64;
    let radius = dots.radius;
    for (k, color) in dots.colors.iter().enumerate() {
        ctx.begin_path();
        for frame in frames() {
            if !((frame.time_s / hop_s).round() as u64).is_multiple_of(step) {
                continue;
            }
            let Some(formant) = frame.formants.get(k) else {
                continue;
            };
            let f = f64::from(formant.freq_hz);
            if !in_band(f) {
                continue;
            }
            let (x, y) = (x_of(frame.time_s), y_of(f));
            if in_3d {
                balls.push(Ball {
                    x,
                    y,
                    rgb: rgb(color),
                });
                continue;
            }
            ctx.move_to(x + radius, y);
            let _ = ctx.arc(x, y, radius, 0.0, std::f64::consts::TAU);
        }
        if in_3d {
            continue;
        }
        ctx.set_stroke_style_str(EDGE_COLOR);
        ctx.set_line_width(DOT_EDGE * 2.0);
        ctx.stroke();
        ctx.set_fill_style_str(color);
        ctx.fill();
    }

    // Labels only while some of the part is on screen: with all of it
    // scrolled out of view they would name marks that are not there.
    if let Some(result) = counted {
        let (start, end) = result.part.secs();
        let (x_start, x_end) = (x_of(start), x_of(end));
        if x_end > 0.0 && x_start < view.width {
            draw_labels(ctx, result, view, x_end, dots);
        }
    }
    ctx.restore();
    balls
}

/// Darkens what PASS filters out while it follows formants, so that the bands
/// that are heard keep their brightness. Draw it before the dots.
pub fn dim_filtered_out(ctx: &CanvasRenderingContext2d, path: &FormantPath, view: &MarksView) {
    if view.px_per_sec <= 0.0 || view.max_freq <= view.min_freq {
        return;
    }
    let y_of = |f: f64| {
        freq_to_y(f, view.min_freq, view.max_freq, view.height)
            .round()
            .clamp(0.0, view.height)
    };
    // One path, so that no two parts of it are drawn over each other.
    ctx.begin_path();
    let (mut x, right) = crate::view_3d::across(view.width);
    while x < right {
        let t = view.scroll_s + (x + DIM_STEP / 2.0) / view.px_per_sec;
        if let Some(bands) = path.heard(t) {
            // From the bottom of the picture up.
            let mut from = view.height;
            for (lo, hi) in bands {
                let (bottom, top) = (y_of(lo), y_of(hi));
                if bottom < from {
                    ctx.rect(x, bottom, DIM_STEP, from - bottom);
                }
                from = from.min(top);
            }
            ctx.rect(x, 0.0, DIM_STEP, from);
        }
        x += DIM_STEP;
    }
    ctx.set_fill_style_str(DIM_COLOR);
    ctx.fill();
}

/// Red, green and blue, 0 to 1, of a colour written as `#rrggbb`.
fn rgb(color: &str) -> [f32; 3] {
    let n = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0xff_ff_ff);
    [16, 8, 0].map(|shift| ((n >> shift) & 0xff) as f32 / 255.0)
}

/// "F1" to "F4" at the right end of the Voice tab's part, at the median
/// values. A label that would overlap another or the edge of the view
/// is left out; all are left out when they would cover the frequency axis.
fn draw_labels(
    ctx: &CanvasRenderingContext2d,
    result: &VoiceResult,
    view: &MarksView,
    x_end: f64,
    dots: FormantDots,
) {
    let s = &result.summary;
    // (text, frequency, colour of its dot)
    let mut wanted: Vec<(&str, f32, &str)> = Vec::new();
    for (i, f) in s.formant_medians.iter().enumerate() {
        if let Some(f) = f {
            wanted.push((["F1", "F2", "F3", "F4"][i], f.freq_hz, dots.colors[i]));
        }
    }
    // The labels go just after the part when the view has room there
    // (a selection), otherwise just inside its end (the part in view).
    ctx.set_font(LABEL_FONT);
    ctx.set_text_align("left");
    ctx.set_text_baseline("middle");
    let widest = wanted
        .iter()
        .map(|(text, _, _)| ctx.measure_text(text).map_or(30.0, |m| m.width()))
        .fold(0.0, f64::max)
        + 2.0 * LABEL_PAD
        + SWATCH_W;
    let left = if x_end + 4.0 + widest <= view.width {
        x_end + 4.0
    } else {
        x_end.min(view.width) - 4.0 - widest
    };
    if left < view.axis_width {
        return;
    }
    let mut placed: Vec<f64> = Vec::new();
    for (text, freq, color) in wanted {
        let freq = f64::from(freq);
        if freq < view.min_freq || freq > view.max_freq {
            continue;
        }
        let y = freq_to_y(freq, view.min_freq, view.max_freq, view.height);
        let width = ctx.measure_text(text).map_or(30.0, |m| m.width()) + 2.0 * LABEL_PAD + SWATCH_W;
        let (top, bottom) = (y - LABEL_HEIGHT / 2.0, y + LABEL_HEIGHT / 2.0);
        let fits = top >= 0.0
            && bottom <= view.height
            && placed
                .iter()
                .all(|&py| (py - y).abs() >= LABEL_HEIGHT + 1.0);
        if !fits {
            continue;
        }
        placed.push(y);
        if crate::view_3d::drawing_marks() {
            // The box and the dot would be bent by the surface, so the name
            // has the dot's colour.
            ctx.set_fill_style_str(color);
            crate::view_3d::fill_text(ctx, text, left + LABEL_PAD, y);
            continue;
        }
        ctx.set_fill_style_str("rgba(0, 0, 0, 0.72)");
        ctx.fill_rect(left, top, width, LABEL_HEIGHT);
        // The dot it names, then the name in the label colour.
        let mark_x = left + LABEL_PAD + SWATCH_W / 2.0 - 1.0;
        ctx.begin_path();
        let _ = ctx.arc(mark_x, y, dots.radius + 0.7, 0.0, std::f64::consts::TAU);
        ctx.set_fill_style_str(color);
        ctx.fill();
        ctx.set_fill_style_str(LABEL_TEXT);
        crate::view_3d::fill_text(ctx, text, left + LABEL_PAD + SWATCH_W, y);
    }
}
