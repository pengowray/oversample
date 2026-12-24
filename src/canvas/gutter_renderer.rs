// Gutter renderer: draws the checkerboard ("fogged mirror") pattern and the
// active shield/solid overlay for band and time gutters. Gutters are a
// dedicated drag surface, visually distinct from axes; dragging on one
// "clears the fog" and reveals a shield (for frequency bands) or a solid
// highlight (for time ranges).

use crate::canvas::colors::{freq_resistor_bands, freq_shield_color};
use crate::canvas::overlays::{draw_bend_shield, draw_solid_shield};
use crate::state::ShieldStyle;
use crate::view_3d::Floor;
use web_sys::CanvasRenderingContext2d;

/// Size (px) of one checkerboard cell. One cell fits across the desktop
/// gutter; the wider phone gutter fits two, for finger-drag.
pub const CELL: f64 = 20.0;

/// Width (px) of the thin bar at the strip's outer left edge: the whole
/// recording's frequency range, with the part the picture shows marked when
/// the view is zoomed. The strip's numbers give the picture's own scale, so
/// this bar is what still shows where that part lies in the recording.
pub const OVERVIEW_BAR_WIDTH: f64 = 8.0;

/// Gap (px) between the overview bar and the label column.
const OVERVIEW_GAP: f64 = 2.0;

/// Left edge (px) of the label column.
pub const LABEL_COL_X: f64 = OVERVIEW_BAR_WIDTH + OVERVIEW_GAP;

/// Width (px) of the label column: frequency labels + ticks. Labels too wide
/// for it (one decimal at 100 kHz and over, "107.5") push the fog to the
/// right instead of being cut off.
pub const LABEL_COL_WIDTH: f64 = 22.0;

/// Recommended band gutter width (px): overview bar + label column + one
/// 20px fog cell. `.band-gutter` in style.css is this plus its 2px border.
pub const BAND_GUTTER_WIDTH: f64 = LABEL_COL_X + LABEL_COL_WIDTH + CELL;

/// Space (px) kept free at the top of the label column for the unit, "kHz",
/// which is written there while the view is zoomed.
const UNIT_ROW_H: f64 = 14.0;

/// The smallest gap (px) between two labels, for the finer steps a zoomed
/// strip can take: a 10px label plus a little air.
const MIN_LABEL_GAP: f64 = 14.0;

/// Finer label steps (Hz) a zoomed strip falls back to when its usual step
/// would leave fewer than three labels: a 2 kHz span gets 500 Hz steps.
/// 100 Hz is the finest, since a label has at most one decimal and the
/// frequency zoom stops at a 500 Hz span.
const FINE_STEPS: [f64; 5] = [2_000.0, 1_000.0, 500.0, 200.0, 100.0];

/// Light blue of the part of the recording's range that the picture shows.
const SHOWN_PART_COLOUR: &str = "rgba(140,190,255,0.9)";

/// Width (px) of the coloured frequency flags, at the gutter's right edge.
pub const FLAG_WIDTH: f64 = 12.0;

/// Draw the fogged-mirror checkerboard. Two colour cells alternated across
/// a rectangle. `dim` is the checker brightness multiplier (1.0 = normal,
/// < 1.0 fades the fog — used when the gutter is inactive).
pub fn draw_fog(ctx: &CanvasRenderingContext2d, x: f64, y: f64, w: f64, h: f64, dim: f64) {
    // Solid background first
    ctx.set_fill_style_str("#0d0d0d");
    ctx.fill_rect(x, y, w, h);

    let pale = (60.0 * dim) as u8;
    let dark = (38.0 * dim) as u8;
    let pale_s = format!("rgb({p},{p},{p})", p = pale);
    let dark_s = format!("rgb({d},{d},{d})", d = dark);

    let cols = (w / CELL).ceil() as i32;
    let rows = (h / CELL).ceil() as i32;
    for r in 0..rows {
        for c in 0..cols {
            let cx = x + c as f64 * CELL;
            let cy = y + r as f64 * CELL;
            let cw = (x + w - cx).min(CELL);
            let ch = (y + h - cy).min(CELL);
            let light = (r + c) & 1 == 0;
            ctx.set_fill_style_str(if light { &pale_s } else { &dark_s });
            ctx.fill_rect(cx, cy, cw, ch);
        }
    }
}

/// Draw the band gutter. Paints fog over the whole rectangle, then overlays
/// a stack of per-division shield flags covering the selected
/// [band_lo, band_hi] range. The colouring algorithm matches the
/// spectrogram's frequency markers (resistor-band bend shields per
/// 10 kHz / 5 kHz / 1 kHz division, depending on total range). When HFR
/// is off, the shields are drawn dim so the user still sees the last
/// selection.
///
/// `drag_range` is the live [start, current] range of an in-progress axis
/// drag (either from the gutter itself or from the spectrogram's y-axis).
/// When present it overrides the stored band and is always drawn at full
/// alpha — mirroring the spectrogram's `axis_drag_in_range` behaviour so
/// users see the band light up during the first drag even when HFR is off.
///
/// `band_mark` is the peak the band was set around: a line across the strip,
/// with its frequency in place of the labels it would cover. Not drawn during
/// a drag, which sets another band.
///
/// Coordinate mapping: `max_freq` is at y=0 (top), `min_freq` is at y=h
/// (bottom). The labels and the band give the picture's scale: on the
/// spectrogram that's min/max_display_freq, on views without a display
/// range it's 0..Nyquist. `whole_max_freq` is the top of the recording's
/// whole range (its bottom is 0), in the same units, for the overview bar
/// at the left edge. When `min_freq`..`max_freq` is less than the whole
/// range the view is zoomed: the bar marks the part shown and "kHz" is
/// written at the top of the labels.
pub fn draw_band_gutter(
    ctx: &CanvasRenderingContext2d,
    w: f64,
    h: f64,
    min_freq: f64,
    max_freq: f64,
    whole_max_freq: f64,
    band_lo: f64,
    band_hi: f64,
    band_mark: Option<f64>,
    hfr_on: bool,
    shield_style: ShieldStyle,
    drag_range: Option<(f64, f64)>,
    heard: bool,
    floor: Option<Floor>,
) {
    let range = (max_freq - min_freq).max(1.0);
    let zoomed = is_zoomed(min_freq, max_freq, whole_max_freq);
    // The flags keep the usual rule's divisions (they are coloured per
    // 10, 5 or 1 kHz); only the labels may take a finer step when zoomed.
    // In 3D the far frequencies are closer together, so the steps are those
    // of a shorter strip.
    let step_h = floor.map_or(h, |f| far_scale(&f, h) * h);
    let div_interval = usual_label_step(range, step_h, heard);
    let label_step = strip_label_step(min_freq, max_freq, step_h, heard, zoomed);
    // A strip in heard values (`heard`, see `crate::heard_axis`) has green
    // labels, stepped by that module's rule.
    let label_rgb = if heard {
        crate::heard_axis::HEARD_RGB
    } else {
        "230,230,230"
    };

    // Lay out the labels first: a label too wide for the column moves the
    // fog's left edge right, so nothing is cut off.
    let labels = AxisLabels::measure(ctx, h, min_freq, max_freq, label_step, zoomed, floor);
    let shield_x = (labels.right_x + LABEL_TICK_SPACE).min((w - FLAG_WIDTH).max(LABEL_COL_X));

    // Clear the bar and label column to the container background so the
    // fog/shield strip reads as a distinct interactive surface.
    ctx.set_fill_style_str("#0d0d0d");
    ctx.fill_rect(0.0, 0.0, shield_x, h);
    // The band, on the bar's whole-range scale: zoomed, it may be outside
    // the part shown, and the bar is then the only place it shows.
    let bar_band = match drag_range {
        Some((s, c)) => Some((s.min(c), s.max(c), true)),
        None => (band_hi > band_lo).then_some((band_lo, band_hi, hfr_on)),
    };
    draw_overview_bar(ctx, h, min_freq, max_freq, whole_max_freq, zoomed, bar_band);

    // Fog/shield area lives to the right of the label column.
    let shield_w = (w - shield_x).max(0.0);

    // Background fog — slightly dimmer when HFR is off and no drag is
    // active. An in-progress drag brightens the fog too, so the whole
    // strip reads as "hot" during selection.
    let fog_dim = if hfr_on || drag_range.is_some() {
        1.0
    } else {
        0.7
    };
    draw_fog(ctx, shield_x, 0.0, shield_w, h, fog_dim);

    let mark = band_mark
        .filter(|m| (min_freq..=max_freq).contains(m))
        .map(|m| {
            let y = picture_y(freq_to_y(m, min_freq, max_freq, h), floor);
            (m, y)
        });
    labels.draw(ctx, shield_x, label_rgb, mark.map(|(_, y)| y));
    // Drawn last, over the band's colours.
    let draw_mark = || {
        if let Some((hz, y)) = mark {
            draw_mark_line(ctx, w, h, hz, y);
        }
    };

    // Pick the range to paint: prefer the live drag range over the stored
    // band, so a fresh drag lights up immediately (before it's committed).
    let (draw_lo, draw_hi) = match drag_range {
        Some((s, c)) => (s.min(c), s.max(c)),
        None => (band_lo, band_hi),
    };

    if range <= 0.0 || draw_hi <= draw_lo {
        draw_mark();
        return;
    }
    // Clamp to visible range so out-of-view band shields don't leak past
    // the gutter edges when the spectrogram is zoomed in.
    let lo_clamped = draw_lo.max(min_freq).min(max_freq);
    let hi_clamped = draw_hi.max(min_freq).min(max_freq);
    if hi_clamped <= lo_clamped {
        draw_mark();
        return;
    }

    // Match the spectrogram's y-mapping: min_freq at y=h, max_freq at y=0.
    let freq_y = |f: f64| picture_y(freq_to_y(f, min_freq, max_freq, h), floor);

    // Drag always paints bright; steady state fades when HFR is off so the
    // dashed-outline hint still reads as "last selection, inactive".
    let is_drag = drag_range.is_some();
    let alpha_active = if hfr_on || is_drag { 0.85 } else { 0.40 };
    let alpha_minor = if hfr_on || is_drag { 0.55 } else { 0.28 };

    // The flags are a slim strip beside the view, the same width as the
    // spectrogram's own colour bar. Full-width flags (40 px of saturated
    // colour) drew the eye more than the recording did. The rest of the
    // selected range is cleared of fog, so the range still reads across the
    // whole drag surface.
    // With "Freq flags" Off there is no strip, and the cleared area (plus
    // the dashed outline while HFR is off) is what shows the selected band.
    let flag_x = if matches!(shield_style, ShieldStyle::Off) {
        w
    } else {
        (w - FLAG_WIDTH).max(shield_x)
    };
    ctx.set_fill_style_str(if hfr_on || is_drag {
        "#161616"
    } else {
        "#101010"
    });
    ctx.fill_rect(
        shield_x,
        freq_y(hi_clamped),
        flag_x - shield_x,
        freq_y(lo_clamped) - freq_y(hi_clamped),
    );

    // Major divisions from min_freq up to max_freq (aligned to div_interval).
    let first_div = ((min_freq / div_interval).ceil() * div_interval).max(div_interval);
    let mut freq = first_div;
    while freq < max_freq {
        let bar_top = (freq + div_interval).min(max_freq);
        if bar_top > lo_clamped && freq < hi_clamped {
            // Skip major bars below 20 kHz when minor 1 kHz bars will cover them
            let has_minor_coverage = div_interval >= 5_000.0 && freq < 20_000.0;
            if !has_minor_coverage {
                let clamped_lo = freq.max(lo_clamped);
                let clamped_hi = bar_top.min(hi_clamped);
                let y_top = freq_y(clamped_hi);
                let y_bot = freq_y(clamped_lo);
                let bar_h = y_bot - y_top;
                if bar_h >= 1.0 {
                    match shield_style {
                        ShieldStyle::Resistor => {
                            let bands = freq_resistor_bands(freq);
                            draw_bend_shield(
                                ctx,
                                flag_x,
                                y_top,
                                FLAG_WIDTH,
                                bar_h,
                                bands,
                                alpha_active,
                            );
                        }
                        ShieldStyle::Solid => {
                            let c = freq_shield_color(freq, div_interval);
                            draw_solid_shield(
                                ctx,
                                flag_x,
                                y_top,
                                FLAG_WIDTH,
                                bar_h,
                                c,
                                alpha_active,
                            );
                        }
                        ShieldStyle::Off => {}
                    }
                }
            }
        }
        freq += div_interval;
    }

    // Sub-20 kHz 1 kHz minor bars (matches spectrogram behaviour for the low range).
    if div_interval >= 5_000.0 {
        let minor_interval = 1_000.0;
        let minor_start = (min_freq / minor_interval).ceil().max(1.0) * minor_interval;
        let minor_end = max_freq.min(20_000.0);
        let mut mf = minor_start;
        while mf < minor_end {
            let bar_top = (mf + minor_interval).min(max_freq).min(20_000.0);
            if bar_top > lo_clamped && mf < hi_clamped {
                let clamped_lo = mf.max(lo_clamped);
                let clamped_hi = bar_top.min(hi_clamped);
                let y_top = freq_y(clamped_hi);
                let y_bot = freq_y(clamped_lo);
                let bar_h = y_bot - y_top;
                if bar_h >= 1.0 {
                    match shield_style {
                        ShieldStyle::Resistor => {
                            let bands = freq_resistor_bands(mf);
                            draw_bend_shield(
                                ctx,
                                flag_x,
                                y_top,
                                FLAG_WIDTH,
                                bar_h,
                                bands,
                                alpha_minor,
                            );
                        }
                        ShieldStyle::Solid => {
                            let c = freq_shield_color(mf, minor_interval);
                            draw_solid_shield(
                                ctx,
                                flag_x,
                                y_top,
                                FLAG_WIDTH,
                                bar_h,
                                c,
                                alpha_minor,
                            );
                        }
                        ShieldStyle::Off => {}
                    }
                }
            }
            mf += minor_interval;
        }
    }

    // Passive orientation ticks: short coloured stubs on the right edge at
    // every major division, always visible (regardless of selection). Helps
    // the user understand which resistor colours correspond to which
    // frequency without needing a numeric label on every flag.
    draw_right_edge_ticks(ctx, w, h, min_freq, max_freq, div_interval, floor);

    // Flags Off and HFR on: a solid outline, since the cleared area alone
    // is faint against the fog.
    if hfr_on && !is_drag && matches!(shield_style, ShieldStyle::Off) {
        let y_top = freq_y(hi_clamped);
        let y_bot = freq_y(lo_clamped);
        ctx.set_stroke_style_str("rgba(255,255,255,0.45)");
        ctx.set_line_width(1.0);
        ctx.stroke_rect(
            shield_x + 0.5,
            y_top + 0.5,
            shield_w - 1.0,
            (y_bot - y_top) - 1.0,
        );
    }

    // Dashed outline around the selected range when HFR is off (signals
    // "previously selected — tap to resume listening"). Skipped during an
    // active drag — the bright shields already convey "being selected".
    if !hfr_on && !is_drag {
        let y_top = freq_y(hi_clamped);
        let y_bot = freq_y(lo_clamped);
        ctx.save();
        ctx.set_stroke_style_str("rgba(255,255,255,0.55)");
        ctx.set_line_width(1.0);
        let _ = ctx.set_line_dash(&js_sys::Array::of2(
            &wasm_bindgen::JsValue::from_f64(3.0),
            &wasm_bindgen::JsValue::from_f64(3.0),
        ));
        ctx.stroke_rect(
            shield_x + 0.5,
            y_top + 0.5,
            shield_w - 1.0,
            (y_bot - y_top) - 1.0,
        );
        let _ = ctx.set_line_dash(&js_sys::Array::new());
        ctx.restore();
    }
    draw_mark();
}

/// The marked peak on the strip: its line, and its frequency on a dark ground
/// over the label column. The number can be wider than the column ("107.5"),
/// so it runs on over the fog rather than moving the strip's other parts.
fn draw_mark_line(ctx: &CanvasRenderingContext2d, w: f64, h: f64, hz: f64, y: f64) {
    let rgb = crate::canvas::overlays::BAND_RGB;
    let label = crate::format_units::khz_value(hz.round() as i64, 1);
    ctx.save();
    ctx.set_font("10px sans-serif");
    ctx.set_text_baseline("middle");
    ctx.set_text_align("left");
    let label_w = ctx.measure_text(&label).map_or(20.0, |m| m.width());
    let label_y = y.min(h - MARK_LABEL_H / 2.0).max(MARK_LABEL_H / 2.0);
    ctx.set_fill_style_str("#0d0d0d");
    ctx.fill_rect(
        LABEL_COL_X,
        label_y - MARK_LABEL_H / 2.0,
        label_w + 3.0,
        MARK_LABEL_H,
    );
    ctx.set_stroke_style_str(&format!("rgba({rgb}, 0.95)"));
    ctx.set_line_width(1.0);
    ctx.begin_path();
    ctx.move_to(LABEL_COL_X + label_w + 3.0, y);
    ctx.line_to(w, y);
    ctx.stroke();
    ctx.set_fill_style_str(&format!("rgb({rgb})"));
    let _ = ctx.fill_text(&label, LABEL_COL_X + 1.0, label_y);
    ctx.restore();
}

/// Height (px) of the marked peak's number on the strip.
const MARK_LABEL_H: f64 = 12.0;

/// Draw the time gutter overlay as a thin strip positioned at the bottom
/// of the waveform canvas. Fog in empty regions, a solid highlight over
/// the selected time range (clipped to the visible window).
pub fn draw_time_gutter_overlay(
    ctx: &CanvasRenderingContext2d,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    visible_start: f64,
    visible_end: f64,
    selection: Option<(f64, f64)>,
) {
    draw_fog(ctx, x, y, w, h, 1.0);

    if let Some((sel_start, sel_end)) = selection {
        let vis_span = (visible_end - visible_start).max(f64::EPSILON);
        let clamped_start = sel_start.max(visible_start).min(visible_end);
        let clamped_end = sel_end.max(visible_start).min(visible_end);
        if clamped_end > clamped_start {
            let x0 = x + (clamped_start - visible_start) / vis_span * w;
            let x1 = x + (clamped_end - visible_start) / vis_span * w;
            ctx.set_fill_style_str("rgba(100,160,255,0.55)");
            ctx.fill_rect(x0, y + 1.0, x1 - x0, h - 2.0);
            ctx.set_stroke_style_str("rgba(160,200,255,0.9)");
            ctx.set_line_width(1.0);
            ctx.stroke_rect(x0 + 0.5, y + 1.5, x1 - x0 - 1.0, h - 3.0);
        }
    }

    // Separator line at top of the strip
    ctx.set_fill_style_str("rgba(0,0,0,0.6)");
    ctx.fill_rect(x, y, w, 1.0);
}

/// Space (px) between a label's right edge and the fog: a 2px gap and the
/// 4px tick.
const LABEL_TICK_SPACE: f64 = 6.0;

/// Whether `min_freq`..`max_freq` is less than the recording's whole range,
/// 0..`whole_max_freq`.
pub fn is_zoomed(min_freq: f64, max_freq: f64, whole_max_freq: f64) -> bool {
    // A thousandth of a percent of the range, which is under 1 Hz on a
    // 48 kHz file, and the same share on a strip in heard values.
    let slack = whole_max_freq * 1e-5;
    whole_max_freq > 0.0 && (min_freq > slack || max_freq < whole_max_freq - slack)
}

/// The step between labels when the strip shows the whole range: the
/// spectrogram's own rule (10, 5 or 1 kHz), or for heard values
/// `crate::heard_axis`'s.
fn usual_label_step(range: f64, h: f64, heard: bool) -> f64 {
    if heard {
        crate::heard_axis::heard_div_interval(range, h)
    } else {
        crate::canvas::overlays::freq_div_interval(range, h)
    }
}

/// The y range (px) a label's middle may sit in: clear of the strip's ends,
/// and of the unit written at the top while zoomed.
fn label_y_bounds(h: f64, zoomed: bool) -> (f64, f64) {
    (if zoomed { UNIT_ROW_H + 5.0 } else { 8.0 }, h - 6.0)
}

/// The frequencies a step puts labels at, within the y bounds.
fn label_freqs(min_freq: f64, max_freq: f64, h: f64, step: f64, zoomed: bool) -> Vec<f64> {
    let (top, bottom) = label_y_bounds(h, zoomed);
    let mut out = Vec::new();
    if step <= 0.0 || max_freq <= min_freq {
        return out;
    }
    let mut k = ((min_freq / step).ceil()).max(1.0);
    loop {
        // Multiplying, not adding, keeps 0.1 kHz steps from drifting.
        let freq = k * step;
        if freq >= max_freq {
            break;
        }
        let y = freq_to_y(freq, min_freq, max_freq, h);
        if y >= top && y <= bottom {
            out.push(freq);
        }
        k += 1.0;
    }
    out
}

/// The step between the strip's labels. Unzoomed it is the usual rule's.
/// Zoomed, when that leaves fewer than three labels, it is the largest of
/// [`FINE_STEPS`] that gives three labels at least [`MIN_LABEL_GAP`] apart
/// (a 2 kHz span gets 500 Hz steps), so the scale can still be read.
pub fn strip_label_step(min_freq: f64, max_freq: f64, h: f64, heard: bool, zoomed: bool) -> f64 {
    let range = (max_freq - min_freq).max(1.0);
    let usual = usual_label_step(range, h, heard);
    if !zoomed || label_freqs(min_freq, max_freq, h, usual, zoomed).len() >= 3 {
        return usual;
    }
    let px_per_hz = h / range;
    FINE_STEPS
        .into_iter()
        .filter(|&step| step < usual && step * px_per_hz >= MIN_LABEL_GAP)
        .find(|&step| label_freqs(min_freq, max_freq, h, step, zoomed).len() >= 3)
        // A strip too short for three labels: the finest step that keeps
        // them apart.
        .or_else(|| {
            FINE_STEPS
                .into_iter()
                .filter(|&step| step < usual && step * px_per_hz >= MIN_LABEL_GAP)
                .last()
        })
        .unwrap_or(usual)
}

/// The strip's frequency labels, laid out: each label's text and height,
/// the font that fits them, and the x of their right edges.
struct AxisLabels {
    /// Text, y and frequency of each label.
    rows: Vec<(String, f64, f64)>,
    font: &'static str,
    right_x: f64,
    step: f64,
    zoomed: bool,
}

impl AxisLabels {
    /// Lays out the labels at `step`. They are right-aligned at the label
    /// column's usual edge; when the widest is too wide for the column, a
    /// 9px font is tried, then the edge moves right.
    fn measure(
        ctx: &CanvasRenderingContext2d,
        h: f64,
        min_freq: f64,
        max_freq: f64,
        step: f64,
        zoomed: bool,
        floor: Option<Floor>,
    ) -> Self {
        let rows: Vec<(String, f64, f64)> = label_freqs(min_freq, max_freq, h, step, zoomed)
            .into_iter()
            .map(|freq| {
                (
                    crate::heard_axis::div_label(freq, step),
                    picture_y(freq_to_y(freq, min_freq, max_freq, h), floor),
                    freq,
                )
            })
            .collect();
        let usual_right = LABEL_COL_X + LABEL_COL_WIDTH - LABEL_TICK_SPACE;
        // A label may reach into the gap beside the bar, to 1px from it:
        // three digits ("240") need about 17px.
        let left_limit = OVERVIEW_BAR_WIDTH + 1.0;
        let room = usual_right - left_limit;
        let widest = |font: &str| -> f64 {
            ctx.set_font(font);
            rows.iter()
                .filter_map(|(text, _, _)| ctx.measure_text(text).ok())
                .map(|m| m.width())
                .fold(0.0, f64::max)
        };
        let mut font = "10px sans-serif";
        let mut width = widest(font);
        if width > room {
            font = "9px sans-serif";
            width = widest(font);
        }
        Self {
            rows,
            font,
            right_x: usual_right.max(left_limit + width),
            step,
            zoomed,
        }
    }

    /// Draws the labels and their ticks, which end at `tick_end_x` (the
    /// fog's left edge), and the unit at the top while zoomed. Leaves out the
    /// labels that the marked peak's, at `mark_y`, would cover.
    fn draw(
        &self,
        ctx: &CanvasRenderingContext2d,
        tick_end_x: f64,
        label_rgb: &str,
        mark_y: Option<f64>,
    ) {
        ctx.save();
        ctx.set_text_baseline("middle");
        ctx.set_text_align("right");
        for (label, y, freq) in &self.rows {
            let y = *y;
            if mark_y.is_some_and(|m| (m - y).abs() < MARK_LABEL_H) {
                continue;
            }
            // Tick: colour-tinted by the shield resistor colour, lightened
            // so it reads against the dark label column.
            let c = freq_shield_color(*freq, self.step);
            let r = 160 + (c[0] as u16 * 95 / 255) as u8;
            let g = 160 + (c[1] as u16 * 95 / 255) as u8;
            let b = 160 + (c[2] as u16 * 95 / 255) as u8;
            ctx.set_stroke_style_str(&format!("rgba({},{},{},0.85)", r, g, b));
            ctx.set_line_width(1.0);
            ctx.begin_path();
            ctx.move_to(tick_end_x - 4.0, y + 0.5);
            ctx.line_to(tick_end_x, y + 0.5);
            ctx.stroke();

            // Shadow first (for contrast), then the label in soft white.
            ctx.set_font(self.font);
            ctx.set_fill_style_str("rgba(0,0,0,0.85)");
            let _ = ctx.fill_text(label, self.right_x + 0.5, y + 0.5);
            ctx.set_fill_style_str(&format!("rgba({label_rgb},0.92)"));
            let _ = ctx.fill_text(label, self.right_x, y);
        }
        // The unit. Unzoomed the scale is the familiar whole range; zoomed
        // it may have decimals ("0.5"), where Hz and kHz are easy to mix up.
        if self.zoomed {
            ctx.set_font("9px sans-serif");
            ctx.set_text_baseline("top");
            ctx.set_fill_style_str(&format!("rgba({label_rgb},0.85)"));
            let _ = ctx.fill_text("kHz", self.right_x, 3.0);
        }
        ctx.restore();
    }
}

/// Draws the overview bar at the strip's left edge: the recording's whole
/// frequency range, 0..`whole_max_freq`, with the part the picture shows,
/// `min_freq`..`max_freq`, in light blue. Unzoomed the bar is plain, since
/// a segment filling it would look like a selection.
fn draw_overview_bar(
    ctx: &CanvasRenderingContext2d,
    h: f64,
    min_freq: f64,
    max_freq: f64,
    whole_max_freq: f64,
    zoomed: bool,
    band: Option<(f64, f64, bool)>,
) {
    ctx.set_fill_style_str("#2a2a2a");
    ctx.fill_rect(0.0, 0.0, OVERVIEW_BAR_WIDTH, h);
    if !zoomed || whole_max_freq <= 0.0 {
        return;
    }
    let (top, bottom) = shown_part_y(min_freq, max_freq, whole_max_freq, h);
    ctx.set_fill_style_str(SHOWN_PART_COLOUR);
    ctx.fill_rect(
        BAR_BAND_WIDTH,
        top,
        OVERVIEW_BAR_WIDTH - BAR_BAND_WIDTH,
        bottom - top,
    );
    // The band, in a 2px column down the bar's outer edge: bright while HFR
    // is on or the band is being dragged, faint when it is the last band
    // with HFR off, as on the rest of the strip.
    if let Some((lo, hi, bright)) = band {
        let (top, bottom) = shown_part_y(lo, hi, whole_max_freq, h);
        ctx.set_fill_style_str(if bright {
            "rgba(255,255,255,0.9)"
        } else {
            "rgba(255,255,255,0.4)"
        });
        ctx.fill_rect(0.0, top, BAR_BAND_WIDTH, bottom - top);
    }
}

/// Width (px) of the band's column at the outer edge of the overview bar.
const BAR_BAND_WIDTH: f64 = 2.0;

/// The top and bottom y (px) of the overview bar's shown part, at least 3px
/// tall so a far zoom still shows where it is.
pub fn shown_part_y(min_freq: f64, max_freq: f64, whole_max_freq: f64, h: f64) -> (f64, f64) {
    let top = freq_to_y(max_freq, 0.0, whole_max_freq, h);
    let bottom = freq_to_y(min_freq, 0.0, whole_max_freq, h);
    let min_h = 3.0_f64.min(h);
    if bottom - top >= min_h {
        return (top, bottom);
    }
    let mid = ((top + bottom) / 2.0).clamp(min_h / 2.0, h - min_h / 2.0);
    (mid - min_h / 2.0, mid + min_h / 2.0)
}

/// Draw small coloured tick stubs on the right edge at each major division
/// and faint 1 kHz minor ticks below 20 kHz. Colour tint hints at the
/// resistor-band digit so the user can orient themselves without reading
/// labels. Always drawn (independent of selection).
fn draw_right_edge_ticks(
    ctx: &CanvasRenderingContext2d,
    w: f64,
    h: f64,
    min_freq: f64,
    max_freq: f64,
    div_interval: f64,
    floor: Option<Floor>,
) {
    let range = (max_freq - min_freq).max(1.0);
    if h <= 0.0 || range <= 0.0 {
        return;
    }

    // Major ticks — 4 px, 70% alpha, tinted with the frequency's marker colour.
    let first_div = ((min_freq / div_interval).ceil() * div_interval).max(div_interval);
    let mut freq = first_div;
    while freq < max_freq {
        let y = picture_y(freq_to_y(freq, min_freq, max_freq, h), floor);
        let c = freq_shield_color(freq, div_interval);
        // Lighten toward white so ticks read against dark fog.
        let r = 160 + (c[0] as u16 * 95 / 255) as u8;
        let g = 160 + (c[1] as u16 * 95 / 255) as u8;
        let b = 160 + (c[2] as u16 * 95 / 255) as u8;
        ctx.set_fill_style_str(&format!("rgba({r},{g},{b},0.7)"));
        ctx.fill_rect(w - 4.0, y - 0.5, 4.0, 1.0);
        freq += div_interval;
    }

    // Minor 1 kHz ticks below 20 kHz (only when major interval is coarse).
    if div_interval >= 5_000.0 {
        let minor_start = (min_freq / 1_000.0).ceil().max(1.0) * 1_000.0;
        let minor_end = max_freq.min(20_000.0);
        let mut mf = minor_start;
        while mf < minor_end {
            // Skip where a major tick already sits
            let ratio = mf / div_interval;
            let is_major = (ratio - ratio.round()).abs() < 0.001;
            if !is_major {
                let y = picture_y(freq_to_y(mf, min_freq, max_freq, h), floor);
                ctx.set_fill_style_str("rgba(180,180,180,0.3)");
                ctx.fill_rect(w - 2.0, y - 0.5, 2.0, 1.0);
            }
            mf += 1_000.0;
        }
    }
}

/// A height on the flat picture moved to where the 3D picture's floor has it.
fn picture_y(y: f64, floor: Option<Floor>) -> f64 {
    floor.map_or(y, |f| f.project_y(y))
}

/// Px on the 3D picture for one px of the flat picture, at the back edge.
fn far_scale(floor: &Floor, h: f64) -> f64 {
    let step = h / 100.0;
    (floor.project_y(step) - floor.project_y(0.0)) / step
}

/// Map a frequency (Hz) to a Y pixel in a gutter of height `h` where
/// `max_freq` is at the top (y=0) and `min_freq` is at the bottom (y=h).
pub fn freq_to_y(freq: f64, min_freq: f64, max_freq: f64, h: f64) -> f64 {
    let range = (max_freq - min_freq).max(1.0);
    let f = freq.clamp(min_freq, max_freq);
    h - ((f - min_freq) / range) * h
}

/// Inverse of `freq_to_y`: map a Y pixel to a frequency (Hz) within the
/// visible range.
pub fn y_to_freq(y: f64, min_freq: f64, max_freq: f64, h: f64) -> f64 {
    if h <= 0.0 {
        return min_freq;
    }
    let range = (max_freq - min_freq).max(0.0);
    let frac = (1.0 - (y / h)).clamp(0.0, 1.0);
    min_freq + frac * range
}
