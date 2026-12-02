//! The Voice tab's marks over the spectrogram: the pitch as a line, and each
//! frame's formants as dots, inside the measured stretch only.
//!
//! The pitch line joins consecutive voiced frames and breaks at every
//! unvoiced frame. Formants are dots with nothing joining them, and a frame
//! without formants draws nothing: the marks show only what was measured.

use crate::canvas::spectrogram_renderer::freq_to_y;
use crate::voice::VoiceResult;
use web_sys::CanvasRenderingContext2d;

/// Light blue, apart from the warm formant dots and from the white line of
/// the Reassignment view.
const PITCH_COLOR: &str = "#8fd8ff";
const PITCH_WIDTH: f64 = 2.0;
/// Dark edge under the pitch line and round each dot, so the marks read on
/// every colour of every colour map.
const EDGE_COLOR: &str = "rgba(0, 0, 0, 0.7)";
const PITCH_EDGE_WIDTH: f64 = 4.0;

// ── Formant colours ─────────────────────────────────────────────────────
// F1 to F4 in order. To try another option, change the one line that sets
// `FORMANT_COLORS`. All are light, because the spectrogram's colour maps are
// mostly dark where formants are not, and the dark edge round each dot keeps
// it apart from the bright parts (yellow in viridis and inferno, orange and
// red in turbo). The F1 to F4 labels and the swatches in the Voice table
// name them, so colour is never the only cue.

/// A: four hues. F1 and F2 sit in the loudest parts of the picture, which
/// are yellow, orange or red in most colour maps, so they get white and
/// magenta; F3 and F4, over the quieter teal, green and purple, get orange
/// and yellow. Each formant differs from its neighbours in lightness as
/// well as hue, so they stay apart for colour-blind viewers (OKLab ΔE 13.8
/// or more between neighbours, simulated deutan; 10.8 or more for every
/// pair with the pitch line's light blue).
const FORMANTS_FOUR_HUES: [&str; 4] = ["#ffffff", "#ff5ce1", "#ff9640", "#ffe14d"];
/// B: one hue, orange, from light (F1) to dark (F4). The dark steps sink
/// into the dark colour maps, and neighbours are close (ΔE 10.5 unsimulated).
#[allow(dead_code)]
const FORMANTS_ONE_HUE: [&str; 4] = ["#ffe0b8", "#ffaa55", "#f57c00", "#b35500"];
/// C: two colours taking turns, so neighbouring formants always differ.
#[allow(dead_code)]
const FORMANTS_TWO_ALTERNATING: [&str; 4] = ["#ff9640", "#ffffff", "#ff9640", "#ffffff"];

/// The colours used, F1 to F4.
pub const FORMANT_COLORS: [&str; 4] = FORMANTS_FOUR_HUES;

const DOT_RADIUS: f64 = 1.8;
const DOT_EDGE: f64 = 0.8;
/// Dots closer than this (in CSS pixels) would merge into a bar, so only
/// every n-th frame is drawn. A dot with its edge is 5.2 px across, so at
/// 3 px apart they still touched.
const MIN_DOT_SPACING: f64 = 6.0;

const LABEL_FONT: &str = "11px \"Segoe UI\", system-ui, sans-serif";
const LABEL_HEIGHT: f64 = 14.0;
const LABEL_PAD: f64 = 3.0;
/// Room in each label for the mark it names (a dot, or a short line for
/// the pitch).
const SWATCH_W: f64 = 10.0;
const LABEL_TEXT: &str = "#e6e6e6";

/// The formant colours, F1 to F4.
pub fn formant_colors() -> [&'static str; 4] {
    FORMANT_COLORS
}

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

/// Draws the pitch line, the formant dots and, where they fit, the labels.
pub fn draw_voice_marks(ctx: &CanvasRenderingContext2d, result: &VoiceResult, view: &MarksView) {
    let track = &result.track;
    let frames = &track.frames;
    if frames.is_empty() || view.px_per_sec <= 0.0 || view.max_freq <= view.min_freq {
        return;
    }
    let start = result.stretch.start_s;
    let x_of = |t: f64| (start + t - view.scroll_s) * view.px_per_sec;
    let y_of = |f: f64| freq_to_y(f, view.min_freq, view.max_freq, view.height);
    let in_band = |f: f64| f >= view.min_freq && f <= view.max_freq;

    // Only the frames on screen, plus one either side so a line runs to the
    // edge. Frames are in time order.
    let t_left = view.scroll_s - start;
    let t_right = t_left + view.width / view.px_per_sec;
    let first = frames
        .partition_point(|f| f.time_s < t_left)
        .saturating_sub(1);
    let last = frames
        .partition_point(|f| f.time_s <= t_right)
        .min(frames.len() - 1)
        .max(first);
    let shown = &frames[first..=last];

    ctx.save();
    ctx.begin_path();
    ctx.rect(0.0, 0.0, view.width, view.height);
    ctx.clip();

    // Pitch: one path, broken at unvoiced frames and where the pitch is off
    // the visible frequency range.
    ctx.begin_path();
    let mut pen_down = false;
    for frame in shown {
        match frame.f0_hz.map(f64::from).filter(|f| in_band(*f)) {
            Some(f0) => {
                let (x, y) = (x_of(frame.time_s), y_of(f0));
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
    ctx.set_stroke_style_str(EDGE_COLOR);
    ctx.set_line_width(PITCH_EDGE_WIDTH);
    ctx.stroke();
    ctx.set_stroke_style_str(PITCH_COLOR);
    ctx.set_line_width(PITCH_WIDTH);
    ctx.stroke();

    // Formants F1 to F4, as the table lists them. Every n-th frame, counted
    // from the start of the stretch, so the same dots stay while scrolling.
    let hop_px = f64::from(track.hop_s) * view.px_per_sec;
    let step = if hop_px > 0.0 {
        (MIN_DOT_SPACING / hop_px).ceil().max(1.0) as usize
    } else {
        1
    };
    let colors = formant_colors();
    for (k, color) in colors.iter().enumerate() {
        ctx.begin_path();
        for (i, frame) in shown.iter().enumerate() {
            if (first + i) % step != 0 {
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
            ctx.move_to(x + DOT_RADIUS, y);
            let _ = ctx.arc(x, y, DOT_RADIUS, 0.0, std::f64::consts::TAU);
        }
        ctx.set_stroke_style_str(EDGE_COLOR);
        ctx.set_line_width(DOT_EDGE * 2.0);
        ctx.stroke();
        ctx.set_fill_style_str(color);
        ctx.fill();
    }

    // Labels only while some of the stretch is on screen: with the whole
    // stretch scrolled out of view they would name marks that are not there.
    let (x_start, x_end) = (x_of(0.0), x_of(track.duration_s));
    if x_end > 0.0 && x_start < view.width {
        draw_labels(ctx, result, view, x_end);
    }
    ctx.restore();
}

/// "Pitch" and "F1" to "F4" at the right end of the measured stretch, at the
/// median values. A label that would overlap another or the edge of the view
/// is left out; all are left out when they would cover the frequency axis.
fn draw_labels(ctx: &CanvasRenderingContext2d, result: &VoiceResult, view: &MarksView, x_end: f64) {
    let s = &result.summary;
    // (text, frequency, colour of its mark, formant index or None for pitch)
    let colors = formant_colors();
    let mut wanted: Vec<(&str, f32, &str, Option<usize>)> = Vec::new();
    if let Some(f0) = s.f0_median_hz {
        wanted.push(("Pitch", f0, PITCH_COLOR, None));
    }
    for (i, f) in s.formant_medians.iter().enumerate() {
        if let Some(f) = f {
            wanted.push((["F1", "F2", "F3", "F4"][i], f.freq_hz, colors[i], Some(i)));
        }
    }
    // The labels go just after the stretch when the view has room there
    // (a selection), otherwise just inside its end (the part in view).
    ctx.set_font(LABEL_FONT);
    ctx.set_text_align("left");
    ctx.set_text_baseline("middle");
    let widest = wanted
        .iter()
        .map(|(text, _, _, _)| ctx.measure_text(text).map_or(30.0, |m| m.width()))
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
    for (text, freq, color, formant) in wanted {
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
        ctx.set_fill_style_str("rgba(0, 0, 0, 0.72)");
        ctx.fill_rect(left, top, width, LABEL_HEIGHT);
        // The mark it names, then the name in the label colour.
        let mark_x = left + LABEL_PAD + SWATCH_W / 2.0 - 1.0;
        if formant.is_some() {
            ctx.begin_path();
            let _ = ctx.arc(mark_x, y, DOT_RADIUS + 0.7, 0.0, std::f64::consts::TAU);
            ctx.set_fill_style_str(color);
            ctx.fill();
        } else {
            ctx.set_fill_style_str(color);
            ctx.fill_rect(mark_x - 3.5, y - PITCH_WIDTH / 2.0, 7.0, PITCH_WIDTH);
        }
        ctx.set_fill_style_str(LABEL_TEXT);
        let _ = ctx.fill_text(text, left + LABEL_PAD + SWATCH_W, y);
    }
}
