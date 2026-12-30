use crate::annotations::AnnotationId;
use crate::canvas::colors::{
    freq_marker_color, freq_marker_label, freq_resistor_bands, freq_shield_color, RESISTOR_BANDS,
};
use crate::canvas::spectrogram_renderer::freq_to_y;
use crate::dsp::filters::{harmonics_band_bounds, BandMode};
use crate::dsp::heterodyne::CombBands;
use crate::heard_map::HeardMap;
use crate::state::ShieldStyle;
use crate::state::{FftMode, ResizeHandlePosition, Selection, SpectrogramHandle};
use web_sys::CanvasRenderingContext2d;

// Time markers extracted to crate::canvas::time_markers
pub use crate::canvas::time_markers::draw_time_markers;

/// Describes how frequency markers should show shifted output frequencies.
#[derive(Clone, Copy)]
pub enum FreqShiftMode {
    /// No shift annotation.
    None,
    /// Heterodyne: |freq - `carrier_hz`| for markers within the LP cutoff.
    /// `after` is what the pitch shift and time expansion added to HET
    /// multiply it by.
    Heterodyne { carrier_hz: f64, after: f64 },
    /// The HET comb.
    HetComb { bands: CombBands, after: f64 },
    /// TE, PS and ZC: every frequency is moved by the same rule.
    All(HeardMap),
}

impl FreqShiftMode {
    /// Where `hz` is heard. None where it isn't, and with no shift.
    fn heard_hz(self, hz: f64, het_cutoff: f64) -> Option<f64> {
        match self {
            Self::None => None,
            Self::Heterodyne { carrier_hz, after } => {
                let heard = (hz - carrier_hz).abs();
                (heard <= het_cutoff).then_some(heard * after)
            }
            Self::HetComb { bands, after } => bands.heard_hz(hz).map(|heard| heard * after),
            Self::All(map) => Some(map.heard(hz)),
        }
    }
}

/// "5 kHz", "3.1 kHz" or "800 Hz", for the frequency a label is heard at.
fn heard_label(hz: f64) -> String {
    if hz < 995.0 {
        format!("{:.0} Hz", (hz / 10.0).round() * 10.0)
    } else {
        format!("{} kHz", (hz / 100.0).round() / 10.0)
    }
}

/// Frequency marker hover/interaction state passed to drawing functions.
pub struct FreqMarkerState {
    pub mouse_freq: Option<f64>,
    pub mouse_in_label_area: bool,
    pub label_hover_opacity: f64,
    pub file_max_freq: f64,
    /// Axis drag range for lighting up color bars
    pub axis_drag_lo: Option<f64>,
    pub axis_drag_hi: Option<f64>,
    /// BandFF handle drag is active (light up BandFF range bars)
    pub band_ff_drag_active: bool,
    pub band_ff_lo: f64,
    pub band_ff_hi: f64,
    /// BandFF handles are hovered or being dragged (hide cursor indicator)
    pub band_ff_handles_active: bool,
    /// Shield/flag color bar style
    pub shield_style: ShieldStyle,
    /// The current file's heterodyne detector tuning in Hz, when its text
    /// gives one (`HeterodyneHint::tuned_hz`). With `FreqShiftMode::None`,
    /// hovered labels then show the call frequencies ("10 → 21.9 or 41.9 kHz")
    /// instead of "10 kHz". `None` wherever the axis shows other frequencies
    /// than the file's own.
    pub tuned_hz: Option<u32>,
    /// Set when the axis is drawn in heard values (`crate::heard_axis`): the
    /// note written at the top of the axis ("heard = recording ÷10"). The
    /// labels are then green and their step is
    /// `crate::heard_axis::heard_div_interval`'s. Every frequency passed to the drawing function is then a
    /// heard frequency.
    pub heard_caption: Option<String>,
}

/// Returns true if two RGB colors are perceptually similar enough to need fimbriation.
fn colors_similar(a: [u8; 3], b: [u8; 3]) -> bool {
    let dr = (a[0] as i32 - b[0] as i32).abs();
    let dg = (a[1] as i32 - b[1] as i32).abs();
    let db = (a[2] as i32 - b[2] as i32).abs();
    // Weighted distance (human eye is more sensitive to green)
    let dist_sq = 2 * dr * dr + 4 * dg * dg + 3 * db * db;
    dist_sq < 12000
}

/// Draw a "bend" heraldic shield for 3-color resistor bands.
/// The rectangle is divided diagonally: 1st color top-left, 2nd color as a diagonal
/// bend across the middle, 3rd color bottom-right. A thin fimbriation line is drawn
/// between adjacent bands when their colors are too similar.
pub fn draw_bend_shield(
    ctx: &CanvasRenderingContext2d,
    x: f64,
    y_top: f64,
    w: f64,
    h: f64,
    bands: [[u8; 3]; 3],
    alpha: f64,
) {
    if h < 1.0 {
        return;
    } // too small to draw

    // Clip to the shield rectangle so nothing renders outside the range
    ctx.save();
    ctx.begin_path();
    ctx.rect(x, y_top, w, h);
    ctx.clip();

    // Two parallel diagonal lines divide the rectangle into 3 regions.
    // `diag_slope` controls the diagonal tilt (how far the midline deviates
    // from horizontal at each edge); `band_frac` controls the middle band's
    // vertical thickness. These MUST be independent — if they're equal the
    // two boundary lines collapse into one and the bend vanishes.
    let band_frac = 0.28_f64; // middle band vertical thickness (fraction of h)
    let diag_slope = 0.15_f64; // diagonal midline half-range (fraction of h)

    let half = band_frac / 2.0;

    // Upper boundary of bend (separates region 1 from region 2)
    let u_l = 0.5 + diag_slope - half; // left edge y-fraction
    let u_r = 0.5 - diag_slope - half; // right edge y-fraction

    // Lower boundary of bend (separates region 2 from region 3)
    let l_l = 0.5 + diag_slope + half; // left edge y-fraction
    let l_r = 0.5 - diag_slope + half; // right edge y-fraction

    let fmt = |c: [u8; 3]| format!("rgba({},{},{},{:.2})", c[0], c[1], c[2], alpha);
    let fim_color = format!("rgba(0,0,0,{:.2})", alpha * 0.5);
    let fim_w = 1.0_f64; // fimbriation width

    // Region 1 (top-left): above the upper diagonal
    ctx.begin_path();
    ctx.move_to(x, y_top);
    ctx.line_to(x + w, y_top);
    ctx.line_to(x + w, y_top + u_r * h);
    ctx.line_to(x, y_top + u_l * h);
    ctx.close_path();
    ctx.set_fill_style_str(&fmt(bands[0]));
    ctx.fill();

    // Region 2 (bend / diagonal band): the middle stripe
    ctx.begin_path();
    ctx.move_to(x, y_top + u_l * h);
    ctx.line_to(x + w, y_top + u_r * h);
    ctx.line_to(x + w, y_top + l_r * h);
    ctx.line_to(x, y_top + l_l * h);
    ctx.close_path();
    ctx.set_fill_style_str(&fmt(bands[1]));
    ctx.fill();

    // Region 3 (bottom-right): below the lower diagonal
    ctx.begin_path();
    ctx.move_to(x, y_top + l_l * h);
    ctx.line_to(x + w, y_top + l_r * h);
    ctx.line_to(x + w, y_top + h);
    ctx.line_to(x, y_top + h);
    ctx.close_path();
    ctx.set_fill_style_str(&fmt(bands[2]));
    ctx.fill();

    // Fimbriation: thin dark lines between similar adjacent colors
    ctx.set_stroke_style_str(&fim_color);
    ctx.set_line_width(fim_w);
    if colors_similar(bands[0], bands[1]) {
        ctx.begin_path();
        ctx.move_to(x, y_top + u_l * h);
        ctx.line_to(x + w, y_top + u_r * h);
        ctx.stroke();
    }
    if colors_similar(bands[1], bands[2]) {
        ctx.begin_path();
        ctx.move_to(x, y_top + l_l * h);
        ctx.line_to(x + w, y_top + l_r * h);
        ctx.stroke();
    }

    // Bordure: dark outline around the shield (vexillological border)
    ctx.set_stroke_style_str(&format!("rgba(0,0,0,{:.2})", alpha * 0.7));
    ctx.set_line_width(1.0);
    ctx.stroke_rect(x + 0.5, y_top + 0.5, w - 1.0, h - 1.0);

    ctx.restore();
}

/// Draw a solid-color shield (single color fill with dark border).
pub fn draw_solid_shield(
    ctx: &CanvasRenderingContext2d,
    x: f64,
    y_top: f64,
    w: f64,
    h: f64,
    color: [u8; 3],
    alpha: f64,
) {
    if h < 1.0 {
        return;
    }
    ctx.set_fill_style_str(&format!(
        "rgba({},{},{},{:.2})",
        color[0], color[1], color[2], alpha
    ));
    ctx.fill_rect(x, y_top, w, h);
    ctx.set_stroke_style_str(&format!("rgba(0,0,0,{:.2})", alpha * 0.7));
    ctx.set_line_width(1.0);
    ctx.stroke_rect(x + 0.5, y_top + 0.5, w - 1.0, h - 1.0);
}

/// Height of a frequency label's dark background box.
const FREQ_LABEL_BOX_H: f64 = 14.0;
/// Height of a 9 px minor frequency label's text.
const MINOR_LABEL_H: f64 = 10.0;

/// The y of a frequency label's bottom edge (the text baseline is "bottom")
/// for a division line at `y`: 2 px above the line, or 2 px below it when a
/// label `height` px tall would run past the canvas top.
fn freq_label_bottom(y: f64, height: f64) -> f64 {
    if y - 2.0 - height < 0.0 {
        y + 2.0 + height
    } else {
        y - 2.0
    }
}

/// The step in Hz between the frequency divisions of a visible range of
/// `range_hz`, drawn `height_px` tall: 1 kHz for a range up to 5 kHz, 5 kHz
/// up to 25 kHz, and 10 kHz above that.
///
/// A file read at several MHz (a 44.1 kHz file corrected for ×256 time
/// expansion is at 11.3 MHz) would get hundreds of 10 kHz divisions with
/// their labels on top of each other. So when 10 kHz divisions would be
/// closer than a label is tall, the step is the smallest of 20, 50, 100,
/// 200, 500 kHz, 1 MHz and so on that keeps them a label's height apart.
pub fn freq_div_interval(range_hz: f64, height_px: f64) -> f64 {
    if range_hz <= 5_000.0 {
        return 1_000.0;
    }
    if range_hz <= 25_000.0 {
        return 5_000.0;
    }
    let min_gap = FREQ_LABEL_BOX_H + 1.0;
    let px_per_hz = height_px.max(1.0) / range_hz;
    let mut step = 10_000.0;
    for factor in [2.0, 2.5, 2.0].into_iter().cycle() {
        if step * px_per_hz >= min_gap || step >= 1e9 {
            break;
        }
        step *= factor;
    }
    step
}

/// One coloured block of the frequency flags: `lo` to `hi` in Hz, in the
/// colours of `lo`, which is a multiple of `step`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlagBlock {
    pub lo: f64,
    pub hi: f64,
    pub step: f64,
    /// A 1 kHz block below 20 kHz, where the divisions are 5 kHz or more.
    pub minor: bool,
}

impl FlagBlock {
    /// Draws the part of the block that is `h` px tall from `y_top`, in the
    /// colours of the whole block. A black block has a light outline, or it
    /// would look like a part of the strip that is not in the band.
    pub fn draw(
        &self,
        ctx: &CanvasRenderingContext2d,
        style: ShieldStyle,
        x: f64,
        y_top: f64,
        w: f64,
        h: f64,
        alpha: f64,
    ) {
        match style {
            ShieldStyle::Resistor => {
                draw_bend_shield(ctx, x, y_top, w, h, freq_resistor_bands(self.lo), alpha)
            }
            ShieldStyle::Solid => {
                let colour = freq_shield_color(self.lo, self.step);
                draw_solid_shield(ctx, x, y_top, w, h, colour, alpha)
            }
            ShieldStyle::Off => {}
        }
        if self.is_black(style) && w > 2.0 && h > 2.0 {
            ctx.set_stroke_style_str(&format!("rgba(190,190,190,{alpha:.2})"));
            ctx.set_line_width(1.0);
            ctx.stroke_rect(x + 0.5, y_top + 0.5, w - 1.0, h - 1.0);
        }
    }

    /// Whether the whole block is black, the colour of the digit 0.
    fn is_black(&self, style: ShieldStyle) -> bool {
        match style {
            ShieldStyle::Resistor => self.lo == 0.0,
            ShieldStyle::Solid => freq_shield_color(self.lo, self.step) == RESISTOR_BANDS[0],
            ShieldStyle::Off => false,
        }
    }
}

/// The coloured blocks in view, for divisions `div_interval` apart: one for
/// each division, and below 20 kHz one for each kHz when the divisions are 5
/// kHz or more. The lowest block can start below `min_freq`: its division is
/// out of view, but its upper part is not.
pub fn flag_blocks(min_freq: f64, max_freq: f64, div_interval: f64) -> Vec<FlagBlock> {
    const MINOR_STEP: f64 = 1_000.0;
    const MINOR_TOP: f64 = 20_000.0;
    let has_minor = div_interval >= 5_000.0;
    let mut out = Vec::new();
    let mut add = |step: f64, top: f64, minor: bool| {
        let mut k = (min_freq / step).floor().max(0.0);
        while k * step < top {
            let lo = k * step;
            if minor || !has_minor || lo >= MINOR_TOP {
                let hi = (lo + step).min(top);
                out.push(FlagBlock {
                    lo,
                    hi,
                    step,
                    minor,
                });
            }
            k += 1.0;
        }
    };
    add(div_interval, max_freq, false);
    if has_minor {
        add(MINOR_STEP, max_freq.min(MINOR_TOP), true);
    }
    out
}

/// Draw horizontal frequency marker lines with subtle, interactive UI.
/// Labels are white; colored range bars indicate the resistor-band color.
pub fn draw_freq_markers(
    ctx: &CanvasRenderingContext2d,
    min_freq: f64,
    max_freq: f64,
    canvas_height: f64,
    canvas_width: f64,
    shift_mode: FreqShiftMode,
    ms: &FreqMarkerState,
    het_cutoff: f64,
    labels_on_right: bool,
) {
    let cutoff = het_cutoff;
    // On the 3D surface the labels are drawn flat in front of it, with an
    // outline of their own. A box behind each label would be on the surface,
    // away from its label, and the colour bar would lie along the surface's
    // left edge, where it leans away from the labels.
    let on_surface = crate::view_3d::drawing_marks();
    let color_bar_w = 10.0;
    let (color_bar_x, tick_len, right_tick_len) = if labels_on_right {
        (canvas_width - color_bar_w, 15.0, 22.0)
    } else {
        (0.0, 22.0, 15.0)
    };
    // The ends of the view, and where the labels start (or end, on the right).
    let ends = |y: f64| crate::view_3d::seen_at(canvas_width, y);
    let label_x_at = |y: f64| {
        let (left, right) = ends(y);
        if labels_on_right {
            right - color_bar_w - 3.0
        } else {
            left + color_bar_w + 3.0
        }
    };

    // Collect all division freqs within visible range.
    // Adapt division interval to visible range so we always get ~3-12 markers.
    let range = max_freq - min_freq;
    let div_interval = if ms.heard_caption.is_some() {
        crate::heard_axis::heard_div_interval(range, canvas_height)
    } else {
        freq_div_interval(range, canvas_height)
    };
    // Green for heard values, white for the recording's own.
    let label_rgb = if ms.heard_caption.is_some() {
        crate::heard_axis::HEARD_RGB
    } else {
        crate::heard_axis::RECORDING_RGB
    };
    let mut divisions: Vec<f64> = Vec::new();
    let first_div = ((min_freq / div_interval).ceil() * div_interval).max(div_interval);
    let mut freq = first_div;
    while freq < max_freq {
        divisions.push(freq);
        freq += div_interval;
    }

    // Check if top of display is nyquist
    let is_nyquist_top = (max_freq - ms.file_max_freq).abs() < 1.0;
    // Find topmost division for nyquist overlap check
    let topmost_div = divisions.last().copied().unwrap_or(0.0);
    let topmost_div_y_frac = if max_freq > min_freq {
        (topmost_div - min_freq) / (max_freq - min_freq)
    } else {
        0.0
    };
    let hide_topmost_for_nyquist = is_nyquist_top && topmost_div_y_frac > 0.95;
    // The bottom edge of each main label drawn, so a minor label that would
    // overlap one is left out.
    let mut label_bottoms: Vec<f64> = Vec::new();
    // For a heterodyne detector recording with a known tuning, each label's
    // hover text: the call frequencies (" → 21.9 or 41.9 kHz"), decided for
    // the whole axis at once so the labels all keep or all drop the unit.
    let call_suffixes = ms
        .tuned_hz
        .map(|tuned| crate::heterodyne::axis_call_suffixes(&divisions, tuned));

    // --- Colour bar, for the part of each block in the band being dragged on
    // the axis, or else in the HFR band ---
    if !on_surface {
        let axis_drag = ms.axis_drag_lo.zip(ms.axis_drag_hi);
        let band = (ms.band_ff_hi > ms.band_ff_lo).then_some((ms.band_ff_lo, ms.band_ff_hi));
        for block in flag_blocks(min_freq, max_freq, div_interval) {
            let overlaps = |(lo, hi): &(f64, f64)| block.hi > *lo && block.lo < *hi;
            let dragged = axis_drag.filter(overlaps);
            let Some((range_lo, range_hi)) = dragged.or(band.filter(overlaps)) else {
                continue;
            };
            let alpha = match (dragged.is_some() || ms.band_ff_drag_active, block.minor) {
                (true, false) => 0.8,
                (true, true) | (false, false) => 0.6,
                (false, true) => 0.4,
            };
            let y_of = |hz: f64| {
                freq_to_y(
                    hz.clamp(min_freq, max_freq),
                    min_freq,
                    max_freq,
                    canvas_height,
                )
            };
            let y_top = y_of(block.hi.min(range_hi));
            let bar_h = y_of(block.lo.max(range_lo)) - y_top;
            block.draw(
                ctx,
                ms.shield_style,
                color_bar_x,
                y_top,
                color_bar_w,
                bar_h,
                alpha,
            );
        }
    }

    for (div_index, &freq) in divisions.iter().enumerate() {
        let y = freq_to_y(freq, min_freq, max_freq, canvas_height);
        let ((left, right), label_x) = (ends(y), label_x_at(y));

        // Skip topmost division if it would overlap nyquist marker
        if hide_topmost_for_nyquist && freq == topmost_div && !ms.mouse_in_label_area {
            continue;
        }

        let color = freq_marker_color(freq);

        // Determine alpha based on HET audible band
        let heard = shift_mode.heard_hz(freq, cutoff);
        let base_alpha = match shift_mode {
            FreqShiftMode::Heterodyne { .. } | FreqShiftMode::HetComb { .. } => {
                if heard.is_some() {
                    0.8
                } else {
                    0.3
                }
            }
            _ => 0.7,
        };

        // --- White text label (drawn ABOVE the division line, or below it
        // when there is no room above) ---
        let label_y = freq_label_bottom(y, FREQ_LABEL_BOX_H);
        label_bottoms.push(label_y);
        ctx.set_font("11px sans-serif");
        ctx.set_text_baseline("bottom"); // the text's bottom edge is at label_y
        let base_label = crate::heard_axis::div_label(freq, div_interval);
        let label_alpha = base_alpha;

        // Build label with optional kHz suffix and shift info
        let label = if matches!(shift_mode, FreqShiftMode::None) || ms.label_hover_opacity <= 0.01 {
            // For FreqShiftMode::None, never include " kHz" here;
            // it's drawn separately below with a smooth fade.
            base_label.clone()
        } else if let Some(heard) = heard {
            format!("{base_label} kHz \u{2192} {}", heard_label(heard))
        } else {
            format!("{base_label} kHz")
        };

        // kHz fade: use opacity^2 for faster visual fade
        let khz_fade = ms.label_hover_opacity * ms.label_hover_opacity;
        if matches!(shift_mode, FreqShiftMode::None) && ms.label_hover_opacity > 0.001 {
            // Split rendering: number at full alpha, suffix fading. The suffix
            // is " kHz", or for a heterodyne detector recording with a known
            // tuning, the call frequencies (" → 21.9 or 41.9 kHz").
            let suffix = match &call_suffixes {
                Some(suffixes) => suffixes[div_index].clone(),
                None => " kHz".to_string(),
            };
            let full_label_for_measure = if khz_fade > 0.01 {
                format!("{base_label}{suffix}")
            } else {
                base_label.clone()
            };
            let bg_metrics = ctx.measure_text(&full_label_for_measure).unwrap();
            let bg_w = bg_metrics.width() + 4.0;
            let bg_h = FREQ_LABEL_BOX_H;
            let text_x = if labels_on_right {
                label_x - bg_metrics.width()
            } else {
                label_x
            };
            let bg_x = text_x - 2.0;
            if !on_surface {
                ctx.set_fill_style_str("rgba(0,0,0,0.6)");
                ctx.fill_rect(bg_x, label_y - bg_h, bg_w, bg_h);
            }

            ctx.set_fill_style_str(&format!("rgba({label_rgb},{:.2})", label_alpha));
            crate::view_3d::fill_text(ctx, &base_label, text_x, label_y);
            let khz_alpha = label_alpha * khz_fade;
            if khz_alpha > 0.002 {
                let metrics = ctx.measure_text(&base_label).unwrap();
                let num_w = metrics.width();
                ctx.set_fill_style_str(&format!("rgba({label_rgb},{:.2})", khz_alpha));
                crate::view_3d::fill_text(ctx, &suffix, text_x + num_w, label_y);
            }
        } else {
            let bg_metrics = ctx.measure_text(&label).unwrap();
            let bg_w = bg_metrics.width() + 4.0;
            let bg_h = FREQ_LABEL_BOX_H;
            let text_x = if labels_on_right {
                label_x - bg_metrics.width()
            } else {
                label_x
            };
            let bg_x = text_x - 2.0;
            if !on_surface {
                ctx.set_fill_style_str("rgba(0,0,0,0.6)");
                ctx.fill_rect(bg_x, label_y - bg_h, bg_w, bg_h);
            }

            ctx.set_fill_style_str(&format!("rgba({label_rgb},{:.2})", label_alpha));
            crate::view_3d::fill_text(ctx, &label, text_x, label_y);
        }

        // --- Short left tick line (lightly colored, under the label) ---
        // Blend: mostly white with a hint of the marker color
        let tr = 200 + (color[0] as u16 * 55 / 255) as u8;
        let tg = 200 + (color[1] as u16 * 55 / 255) as u8;
        let tb = 200 + (color[2] as u16 * 55 / 255) as u8;
        ctx.set_stroke_style_str(&format!(
            "rgba({},{},{},{:.2})",
            tr,
            tg,
            tb,
            base_alpha * 0.5
        ));
        ctx.set_line_width(1.0);
        ctx.begin_path();
        ctx.move_to(left, y);
        ctx.line_to(left + tick_len, y);
        ctx.stroke();

        // --- Short right tick line (same tint) ---
        ctx.begin_path();
        ctx.move_to(right - right_tick_len, y);
        ctx.line_to(right, y);
        ctx.stroke();

        // --- Full-width line (fades in when hovering label area, white) ---
        if ms.label_hover_opacity > 0.001 {
            let full_alpha = ms.label_hover_opacity * 0.7 * base_alpha;
            ctx.set_stroke_style_str(&format!("rgba(255,255,255,{:.3})", full_alpha));
            ctx.set_line_width(1.0);
            ctx.begin_path();
            ctx.move_to(left + tick_len, y);
            ctx.line_to(right - right_tick_len, y);
            ctx.stroke();
        }
    }

    // --- Sub-20kHz 1kHz minor dividers ---
    if div_interval >= 5_000.0 {
        let minor_interval = 1_000.0;
        let minor_start = ((min_freq / minor_interval).ceil() * minor_interval).max(minor_interval);
        let minor_end = max_freq.min(20_000.0);
        let mut mf = minor_start;
        while mf < minor_end {
            // Check if this minor freq coincides with a main division
            let ratio = mf / div_interval;
            let is_major = (ratio - ratio.round()).abs() < 0.001;

            // Draw tick marks and labels only for non-major frequencies
            if !is_major {
                let y = freq_to_y(mf, min_freq, max_freq, canvas_height);
                let ((left, right), label_x) = (ends(y), label_x_at(y));
                let minor_color = freq_marker_color(mf);
                let minor_alpha = 0.3;

                // Short left tick
                let tr = minor_color[0];
                let tg = minor_color[1];
                let tb = minor_color[2];
                ctx.set_stroke_style_str(&format!("rgba({},{},{},{:.2})", tr, tg, tb, minor_alpha));
                ctx.set_line_width(1.0);
                ctx.begin_path();
                ctx.move_to(left, y);
                ctx.line_to(left + tick_len * 0.5, y);
                ctx.stroke();

                // Short right tick
                ctx.begin_path();
                ctx.move_to(right - right_tick_len * 0.5, y);
                ctx.line_to(right, y);
                ctx.stroke();

                // Small label (only when hovering label area), left out where
                // it would overlap a main label: both start at the same x.
                let mlabel_y = freq_label_bottom(y, MINOR_LABEL_H);
                let hits_main_label = label_bottoms.iter().any(|&bottom| {
                    mlabel_y > bottom - FREQ_LABEL_BOX_H && mlabel_y - MINOR_LABEL_H < bottom
                });
                if ms.label_hover_opacity > 0.01 && !hits_main_label {
                    let mlabel = freq_marker_label(mf);
                    ctx.set_font("9px sans-serif");
                    ctx.set_text_baseline("bottom");
                    let label_alpha_m = 0.4 * ms.label_hover_opacity;
                    ctx.set_fill_style_str(&format!("rgba({label_rgb},{:.2})", label_alpha_m));
                    let text_x = if labels_on_right {
                        let m = ctx.measure_text(&mlabel).unwrap();
                        label_x - m.width()
                    } else {
                        label_x
                    };
                    crate::view_3d::fill_text(ctx, &mlabel, text_x, mlabel_y);
                }
            }

            mf += minor_interval;
        }
    }

    // --- Note that the axis gives heard values ---
    // In the corner away from the labels: with the labels on the right (as
    // XForm draws them) that is the top left, beside the frequency strip and
    // over the start of the picture, where it is read first. No label is
    // drawn there, so the note covers none. Coloured like the labels.
    let ((left, right), label_x) = (ends(0.0), label_x_at(0.0));
    let show_max = is_nyquist_top && !ms.mouse_in_label_area;
    if let Some(caption) = &ms.heard_caption {
        ctx.set_font("11px sans-serif");
        ctx.set_text_baseline("top");
        let caption_w = ctx.measure_text(caption).unwrap().width();
        let caption_x = if labels_on_right {
            left + right_tick_len + 4.0
        } else {
            right - tick_len - 4.0 - caption_w
        };
        ctx.set_fill_style_str("rgba(0,0,0,0.7)");
        ctx.fill_rect(caption_x - 4.0, 0.0, caption_w + 8.0, 16.0);
        ctx.set_fill_style_str(&format!("rgba({},0.95)", crate::heard_axis::HEARD_RGB));
        crate::view_3d::fill_text(ctx, caption, caption_x, 2.0);
    }

    // --- Nyquist / MAX marker ---
    if show_max {
        let ny_y = 2.0; // just below top edge
        let ny_khz = ms.file_max_freq / 1000.0;
        let ny_label = if ny_khz == ny_khz.round() {
            format!("{:.0}k MAX", ny_khz)
        } else {
            format!("{:.1}k MAX", ny_khz)
        };
        ctx.set_fill_style_str(&format!("rgba({label_rgb},0.45)"));
        ctx.set_font("10px sans-serif");
        ctx.set_text_baseline("top");
        let ny_text_x = if labels_on_right {
            let m = ctx.measure_text(&ny_label).unwrap();
            label_x - m.width()
        } else {
            label_x
        };
        crate::view_3d::fill_text(ctx, &ny_label, ny_text_x, ny_y);
        ctx.set_stroke_style_str("rgba(255,255,255,0.3)");
        ctx.set_line_width(1.0);
        ctx.begin_path();
        ctx.move_to(left, 0.5);
        ctx.line_to(left + tick_len, 0.5);
        ctx.stroke();
        // Right tick
        ctx.begin_path();
        ctx.move_to(right - right_tick_len, 0.5);
        ctx.line_to(right, 0.5);
        ctx.stroke();
    }

    ctx.set_text_baseline("alphabetic"); // reset
}

/// Draw the Frequency Focus overlay: dim outside the BandFF range, amber edge lines with drag handles.
/// Handles are diamond-shaped and centered horizontally. They appear on hover, pointer-down,
/// or always on mobile.
pub fn draw_band_ff_overlay(
    ctx: &CanvasRenderingContext2d,
    band_ff_lo: f64,
    band_ff_hi: f64,
    min_freq: f64,
    max_freq: f64,
    canvas_height: f64,
    canvas_width: f64,
    hover_handle: Option<SpectrogramHandle>,
    drag_handle: Option<SpectrogramHandle>,
    is_mobile: bool,
    band_ff_focused: bool,
    pointer_down: bool,
    mouse_freq: Option<f64>,
) {
    if band_ff_hi <= band_ff_lo {
        return;
    }

    let y_top = freq_to_y(band_ff_hi.min(max_freq), min_freq, max_freq, canvas_height);
    let y_bottom = freq_to_y(band_ff_lo.max(min_freq), min_freq, max_freq, canvas_height);

    // Dim outside the BandFF range
    let (left, right) = crate::view_3d::across(canvas_width);
    ctx.set_fill_style_str("rgba(0, 0, 0, 0.45)");
    if y_top > 0.0 {
        ctx.fill_rect(left, 0.0, right - left, y_top);
    }
    if y_bottom < canvas_height {
        ctx.fill_rect(left, y_bottom, right - left, canvas_height - y_bottom);
    }

    let any_band_ff_active = matches!(
        hover_handle,
        Some(
            SpectrogramHandle::BandFfUpper
                | SpectrogramHandle::BandFfLower
                | SpectrogramHandle::BandFfMiddle
        )
    ) || matches!(
        drag_handle,
        Some(
            SpectrogramHandle::BandFfUpper
                | SpectrogramHandle::BandFfLower
                | SpectrogramHandle::BandFfMiddle
        )
    );

    let is_active = |handle: SpectrogramHandle| -> bool {
        drag_handle == Some(handle) || hover_handle == Some(handle)
    };

    let center_x = canvas_width / 2.0;
    let handle_zone_half = crate::canvas::hit_test::FF_HANDLE_HALF_WIDTH;

    // Mouse Y position in canvas pixels (for proximity checks)
    let mouse_y = mouse_freq.map(|f| {
        freq_to_y(
            f.clamp(min_freq, max_freq),
            min_freq,
            max_freq,
            canvas_height,
        )
    });

    // Edge lines (full width) + centered diamond drag handles
    // Focused: dotted yellow lines; Unfocused: solid muted blue-gray lines
    for &(y, handle) in &[
        (y_top, SpectrogramHandle::BandFfUpper),
        (y_bottom, SpectrogramHandle::BandFfLower),
    ] {
        let active = is_active(handle);
        if band_ff_focused {
            // Focused: dotted yellow/amber lines
            let line_alpha = if active { 0.9 } else { 0.5 };
            let width = if active { 2.0 } else { 1.5 };
            ctx.set_stroke_style_str(&format!("rgba(255, 220, 60, {:.2})", line_alpha));
            ctx.set_line_width(width);
            let dash = js_sys::Array::new();
            dash.push(&wasm_bindgen::JsValue::from_f64(6.0));
            dash.push(&wasm_bindgen::JsValue::from_f64(4.0));
            let _ = ctx.set_line_dash(&dash);
        } else {
            // Unfocused: solid muted teal/blue-gray lines
            let line_alpha = if active { 0.7 } else { 0.35 };
            let width = if active { 1.5 } else { 1.0 };
            ctx.set_stroke_style_str(&format!("rgba(140, 180, 200, {:.2})", line_alpha));
            ctx.set_line_width(width);
            let _ = ctx.set_line_dash(&js_sys::Array::new());
        }
        ctx.begin_path();
        ctx.move_to(left, y);
        ctx.line_to(right, y);
        ctx.stroke();
        // Reset line dash
        let _ = ctx.set_line_dash(&js_sys::Array::new());

        // Diamond handle at center — visible when BandFF is focused and
        // hovering/dragging any BandFF handle, pointer is held down, or on mobile
        let show_handle =
            band_ff_focused && (active || any_band_ff_active || is_mobile || pointer_down);
        if show_handle {
            let handle_size = if active {
                8.0
            } else if is_mobile {
                6.0
            } else {
                5.0
            };
            let handle_alpha = if active {
                0.9
            } else if is_mobile {
                0.5
            } else {
                0.45
            };
            ctx.set_fill_style_str(&format!("rgba(255, 180, 60, {:.2})", handle_alpha));
            ctx.begin_path();
            ctx.move_to(center_x, y - handle_size); // top
            ctx.line_to(center_x + handle_size, y); // right
            ctx.line_to(center_x, y + handle_size); // bottom
            ctx.line_to(center_x - handle_size, y); // left
            ctx.close_path();
            ctx.fill();

            // Short horizontal line through handle zone for visual affordance
            let line_half = handle_zone_half * 0.6;
            ctx.set_stroke_style_str(&format!("rgba(255, 180, 60, {:.2})", handle_alpha * 0.6));
            ctx.set_line_width(1.0);
            ctx.begin_path();
            ctx.move_to(center_x - line_half, y);
            ctx.line_to(center_x + line_half, y);
            ctx.stroke();
        }
    }

    // Middle handle (diamond at midpoint, centered)
    // Only shown when mouse is within ~100px of the midpoint (or mobile/actively dragging)
    let mid_y = (y_top + y_bottom) / 2.0;
    let mid_active = is_active(SpectrogramHandle::BandFfMiddle);
    let mid_near = mouse_y.map_or(false, |my| (my - mid_y).abs() < 100.0);
    let show_mid = band_ff_focused
        && (mid_active || is_mobile || ((any_band_ff_active || pointer_down) && mid_near));
    if show_mid {
        let mid_size = if mid_active {
            7.0
        } else if is_mobile {
            5.0
        } else {
            4.0
        };
        let mid_alpha = if mid_active {
            0.9
        } else if is_mobile {
            0.4
        } else {
            0.35
        };
        ctx.set_fill_style_str(&format!("rgba(255, 180, 60, {:.2})", mid_alpha));
        ctx.begin_path();
        ctx.move_to(center_x, mid_y - mid_size);
        ctx.line_to(center_x + mid_size, mid_y);
        ctx.line_to(center_x, mid_y + mid_size);
        ctx.line_to(center_x - mid_size, mid_y);
        ctx.close_path();
        ctx.fill();
    }

    // BandFF range labels — only when hovering/dragging BandFF handles specifically
    let band_ff_handle_active = any_band_ff_active
        || matches!(
            drag_handle,
            Some(
                SpectrogramHandle::BandFfUpper
                    | SpectrogramHandle::BandFfLower
                    | SpectrogramHandle::BandFfMiddle
            )
        );
    if band_ff_focused && band_ff_handle_active {
        ctx.set_font("11px sans-serif");
        let label_x = center_x + handle_zone_half + 8.0;

        // Top frequency label: just above the upper BandFF line
        let top_label = format!("{:.1} kHz", band_ff_hi / 1000.0);
        ctx.set_text_baseline("bottom");
        let top_metrics = ctx.measure_text(&top_label).unwrap();
        let bg_w = top_metrics.width() + 6.0;
        let bg_h = 15.0;
        ctx.set_fill_style_str("rgba(0, 0, 0, 0.7)");
        ctx.fill_rect(label_x - 3.0, y_top - 4.0 - bg_h, bg_w, bg_h);
        ctx.set_fill_style_str("rgba(255, 180, 60, 0.9)");
        crate::view_3d::fill_text(ctx, &top_label, label_x, y_top - 4.0);

        // Bottom frequency label: just below the lower BandFF line
        let bottom_label = format!("{:.1} kHz", band_ff_lo / 1000.0);
        ctx.set_text_baseline("top");
        let bot_metrics = ctx.measure_text(&bottom_label).unwrap();
        let bg_w = bot_metrics.width() + 6.0;
        ctx.set_fill_style_str("rgba(0, 0, 0, 0.7)");
        ctx.fill_rect(label_x - 3.0, y_bottom + 4.0, bg_w, bg_h);
        ctx.set_fill_style_str("rgba(255, 180, 60, 0.9)");
        crate::view_3d::fill_text(ctx, &bottom_label, label_x, y_bottom + 4.0);

        ctx.set_text_baseline("alphabetic");
    }
}

/// Yellow of the HFR band's edges while it has the focus, and of the peak it
/// was set around, in every view.
pub const BAND_RGB: &str = "255, 220, 60";

/// A band drawn at least this high has room for a line between its edges.
const MARK_LINE_MIN_BAND_PX: f64 = 8.0;

/// Draw the peak that the HFR band was set around: a line at `mark`, with its
/// frequency at the right. In a band too low for a line between its edges,
/// the line is only as long as the label.
pub fn draw_band_mark(
    ctx: &CanvasRenderingContext2d,
    mark: f64,
    (band_lo, band_hi): (f64, f64),
    (min_freq, max_freq): (f64, f64),
    (canvas_width, canvas_height): (f64, f64),
) {
    if !(min_freq..=max_freq).contains(&mark) {
        return;
    }
    let y_of = |hz: f64| {
        freq_to_y(
            hz.clamp(min_freq, max_freq),
            min_freq,
            max_freq,
            canvas_height,
        )
    };
    let (y, y_top, y_bottom) = (y_of(mark), y_of(band_hi), y_of(band_lo));

    let label = crate::format_units::khz(mark.round() as i64, 2);
    ctx.set_font("11px sans-serif");
    let label_w = ctx.measure_text(&label).map_or(50.0, |m| m.width());
    let (left, end) = crate::view_3d::seen_at(canvas_width, y);
    let right = end - 8.0;
    let x0 = if y_bottom - y_top >= MARK_LINE_MIN_BAND_PX {
        left
    } else {
        right - label_w - 6.0
    };
    ctx.set_stroke_style_str(&format!("rgba({BAND_RGB}, 0.85)"));
    ctx.set_line_width(1.0);
    ctx.begin_path();
    ctx.move_to(x0, y);
    ctx.line_to(end, y);
    ctx.stroke();

    // The label is above the line, or above the band when the band's top
    // edge would run through it, or below when there is no room above.
    const LABEL_H: f64 = 15.0;
    let above = if y - y_top > LABEL_H + 3.0 { y } else { y_top };
    let bottom = if above - 3.0 - LABEL_H >= 0.0 {
        above - 3.0
    } else {
        y_bottom.max(y) + 3.0 + LABEL_H
    };
    ctx.set_text_align("right");
    ctx.set_text_baseline("bottom");
    if !crate::view_3d::drawing_marks() {
        ctx.set_fill_style_str("rgba(0, 0, 0, 0.7)");
        ctx.fill_rect(
            right - label_w - 3.0,
            bottom - LABEL_H,
            label_w + 6.0,
            LABEL_H,
        );
    }
    ctx.set_fill_style_str(&format!("rgba({BAND_RGB}, 0.95)"));
    crate::view_3d::fill_text(ctx, &label, right, bottom - 1.0);
    ctx.set_text_align("start");
    ctx.set_text_baseline("alphabetic");
}

/// How high one of the comb's bands is drawn, in pixels.
pub fn comb_band_px(bands: CombBands, min_freq: f64, max_freq: f64, canvas_height: f64) -> f64 {
    bands.tuning().width_hz / (max_freq - min_freq).max(1.0) * canvas_height
}

/// Closer together than this, the edges of the comb's bands can't be told
/// apart and are not drawn.
pub const COMB_MIN_BAND_PX: f64 = 5.0;

/// How high a band has to be drawn for its label to fit between its edges.
/// (The bands at the back of the 3D surface are under half as high.)
pub fn comb_label_min_px() -> f64 {
    if crate::view_3d::drawing_marks() {
        32.0
    } else {
        14.0
    }
}

/// The lowest edge between two of the comb's bands with both of them in view: its number
/// (1 is the upper edge of the lowest band). The handle for the width is on it, because the
/// lowest one follows the pointer best, and the label is in the band over it, clear of the
/// handle of the HFR band's lower edge.
fn handle_edge(bands: CombBands, (min_freq, max_freq): (f64, f64)) -> Option<u32> {
    let shown = |(lo, hi): (f64, f64)| lo >= min_freq && hi <= max_freq;
    let lowest = bands.edges_hz().position(shown)?;
    bands.edges_hz().nth(lowest + 1).filter(|b| shown(*b))?;
    Some(lowest as u32 + 1)
}

/// The band of the comb that has the label: `(its number from 0, its edges)`. Zoomed in to
/// less than two bands, the one in the middle of the view.
pub fn labelled_band(
    bands: CombBands,
    (min_freq, max_freq): (f64, f64),
) -> Option<(usize, (f64, f64))> {
    let mut all = bands.edges_hz().enumerate();
    match handle_edge(bands, (min_freq, max_freq)) {
        Some(edge) => all.nth(edge as usize),
        None => {
            let middle = (min_freq + max_freq) / 2.0;
            all.find(|(_, (lo, hi))| (*lo..*hi).contains(&middle))
        }
    }
}

/// From the right edge of the view to the middle of the comb's handle.
pub const COMB_KNOB_PX: f64 = 13.0;

/// The handle for the width of the comb's bands: `(the edge it is on, that edge's Hz)`.
pub fn comb_knob(bands: CombBands, view: (f64, f64)) -> Option<(SpectrogramHandle, f64)> {
    let (lowest_hz, _) = bands.edges_hz().next()?;
    let index = handle_edge(bands, view)?;
    let hz = lowest_hz + f64::from(index) * bands.tuning().width_hz;
    Some((SpectrogramHandle::HetCombEdge { lowest_hz, index }, hz))
}

/// Draw the edges of the HET comb's bands. Where a call crosses one, the note
/// heard jumps. They are short marks at the right edge, with one handle for
/// the width; how many there are and how wide is in `CombLabel`. While they
/// are changed (`active` is the handle that the pointer is on or drags) or
/// HET's settings are open (`lines`), they are lines over the whole view.
pub fn draw_het_comb_overlay(
    ctx: &CanvasRenderingContext2d,
    bands: CombBands,
    (min_freq, max_freq): (f64, f64),
    (canvas_width, canvas_height): (f64, f64),
    active: Option<SpectrogramHandle>,
    lines: bool,
) {
    const MARK_PX: f64 = 9.0;
    let band_px = comb_band_px(bands, min_freq, max_freq, canvas_height);
    if band_px < COMB_MIN_BAND_PX {
        return;
    }
    let width = bands.tuning().width_hz;
    let active = active.filter(|a| {
        matches!(
            a,
            SpectrogramHandle::HetCombEdge { .. } | SpectrogramHandle::HetCombMove { .. }
        )
    });
    let y_of = |hz: f64| freq_to_y(hz, min_freq, max_freq, canvas_height);
    let ends = |y: f64| crate::view_3d::seen_at(canvas_width, y);
    let line_at = |hz: f64| {
        if hz <= min_freq || hz >= max_freq {
            return;
        }
        let lit = match active {
            Some(SpectrogramHandle::HetCombMove { .. }) => true,
            Some(SpectrogramHandle::HetCombEdge { lowest_hz, index }) => {
                (hz - lowest_hz - index as f64 * width).abs() < 1.0
            }
            _ => false,
        };
        let whole = lines || active.is_some();
        let alpha = match (lit, whole) {
            (true, _) => 0.7,
            (_, true) => 0.3,
            _ => 0.6,
        };
        ctx.set_stroke_style_str(&format!("rgba(0, 200, 255, {alpha})"));
        ctx.set_line_width(if lit { 2.0 } else { 1.0 });
        let (left, right) = ends(y_of(hz));
        ctx.begin_path();
        ctx.move_to(if whole { left } else { right - MARK_PX }, y_of(hz));
        ctx.line_to(right, y_of(hz));
        ctx.stroke();
    };
    let labelled = labelled_band(bands, (min_freq, max_freq)).map(|(number, _)| number);
    // A label gives both edges of its band and is drawn between them. One
    // frequency at a line would look like a carrier of the other HET overlay.
    let labels = active.is_some() && band_px >= comb_label_min_px();
    ctx.set_font("10px sans-serif");
    ctx.set_text_align("right");
    ctx.set_fill_style_str("rgba(0, 230, 255, 0.8)");
    for (number, (lo, hi)) in bands.edges_hz().enumerate() {
        line_at(lo);
        let middle = (lo + hi) / 2.0;
        // `CombLabel` is on that one.
        if labels && Some(number) != labelled && middle > min_freq && middle < max_freq {
            let label = format!("{:.1}\u{2013}{:.1} kHz", lo / 1000.0, hi / 1000.0);
            let (_, right) = ends(y_of(middle));
            crate::view_3d::fill_text(ctx, &label, right - 26.0, y_of(middle) + 3.5);
        }
    }
    ctx.set_text_align("start");
    if let Some((_, hi)) = bands.edges_hz().last() {
        line_at(hi);
    }
    if let Some((knob, hz)) = comb_knob(bands, (min_freq, max_freq)) {
        let lit = active == Some(knob);
        let size = if lit { 9.0 } else { 7.0 };
        let y = y_of(hz);
        let x = ends(y).1 - COMB_KNOB_PX;
        ctx.set_fill_style_str(if lit {
            "rgb(120, 235, 255)"
        } else {
            "rgb(0, 200, 255)"
        });
        ctx.begin_path();
        ctx.move_to(x, y - size);
        ctx.line_to(x + size, y);
        ctx.line_to(x, y + size);
        ctx.line_to(x - size, y);
        ctx.close_path();
        ctx.fill();
    }
}

/// The triangle at the right edge of a line that can be dragged there.
fn draw_right_edge_handle(ctx: &CanvasRenderingContext2d, right: f64, y: f64, active: bool) {
    let size = if active { 10.0 } else { 6.0 };
    ctx.set_fill_style_str(&format!(
        "rgba(0, 200, 255, {})",
        if active { 0.9 } else { 0.4 }
    ));
    ctx.begin_path();
    ctx.move_to(right, y - size);
    ctx.line_to(right - size, y);
    ctx.line_to(right, y + size);
    ctx.close_path();
    ctx.fill();
}

/// Draw the heterodyne frequency overlay: cyan center + band edge lines (no dimming — BandFF handles that).
/// When `comb_count > 1`, secondary carriers (everything except `het_freq` itself)
/// are drawn as thinner dim lines at `het_freq ± k·spacing`.
pub fn draw_het_overlay(
    ctx: &CanvasRenderingContext2d,
    het_freq: f64,
    het_cutoff: f64,
    comb_count: u32,
    comb_spacing: f64,
    min_freq: f64,
    max_freq: f64,
    canvas_height: f64,
    canvas_width: f64,
    hover_handle: Option<SpectrogramHandle>,
    drag_handle: Option<SpectrogramHandle>,
    by_hand: bool,
) {
    let cutoff = het_cutoff;
    let (left, right) = crate::view_3d::across(canvas_width);
    let ends = |y: f64| crate::view_3d::seen_at(canvas_width, y);
    let n = comb_count.max(1);
    let spacing = comb_spacing;

    // Fainter while Auto sets both the carrier and the cutoff. They can be
    // dragged then too, at the right edge, which turns their Auto off.
    let op = if by_hand { 1.0 } else { 0.5 };

    let is_active = |handle: SpectrogramHandle| -> bool {
        drag_handle == Some(handle) || hover_handle == Some(handle)
    };

    // Small, right-aligned cyan frequency label drawn for EVERY carrier (anchor
    // and comb teeth alike) so single- and multi-carrier HET read identically.
    // For a comb it also shows the ± half-spacing (spacing/2) each carrier owns.
    let draw_label = |freq: f64, y: f64| {
        let label = if n > 1 && spacing > 0.0 {
            format!("{:.0} ±{:.0} kHz", freq / 1000.0, spacing / 2000.0)
        } else {
            format!("{:.1} kHz", freq / 1000.0)
        };
        ctx.set_fill_style_str(&format!("rgba(0, 230, 255, {:.2})", 0.85 * op));
        ctx.set_font("10px sans-serif");
        ctx.set_text_align("right");
        crate::view_3d::fill_text(ctx, &label, ends(y).1 - 6.0, y - 3.0);
        ctx.set_text_align("start");
    };

    // Draw one carrier exactly like every other: faint LP-cutoff edges + a
    // dashed cyan centre line + a small kHz label. Used for the comb teeth so
    // the whole comb reads as one uniform structure. The anchor below reuses
    // this same styling and only adds the interactive handles + text label.
    let draw_carrier = |freq: f64| {
        if freq < min_freq || freq > max_freq {
            return;
        }
        let y = freq_to_y(freq, min_freq, max_freq, canvas_height);
        let y_top = freq_to_y(
            (freq + cutoff).min(max_freq),
            min_freq,
            max_freq,
            canvas_height,
        );
        let y_bot = freq_to_y(
            (freq - cutoff).max(min_freq),
            min_freq,
            max_freq,
            canvas_height,
        );

        // LP cutoff edges
        ctx.set_stroke_style_str(&format!("rgba(0, 200, 255, {:.2})", 0.3 * op));
        ctx.set_line_width(1.0);
        ctx.begin_path();
        ctx.move_to(left, y_top);
        ctx.line_to(right, y_top);
        ctx.move_to(left, y_bot);
        ctx.line_to(right, y_bot);
        ctx.stroke();

        // Dashed centre line
        ctx.set_stroke_style_str(&format!("rgba(0, 230, 255, {:.2})", 0.8 * op));
        ctx.set_line_width(1.5);
        let _ = ctx.set_line_dash(&js_sys::Array::of2(
            &wasm_bindgen::JsValue::from_f64(6.0),
            &wasm_bindgen::JsValue::from_f64(4.0),
        ));
        ctx.begin_path();
        ctx.move_to(left, y);
        ctx.line_to(right, y);
        ctx.stroke();
        let _ = ctx.set_line_dash(&js_sys::Array::new());

        // Small kHz label at the right edge (uniform for anchor + teeth)
        draw_label(freq, y);
    };

    // ── Comb teeth ──
    // The comb tiles UPWARD from het_freq (the anchor / lowest carrier):
    // het_freq, het_freq + spacing, … . Drawn before the anchor so the
    // anchor's handles render on top. Every tooth uses identical styling —
    // no tooth is visually privileged.
    if n > 1 && spacing > 0.0 {
        for i in 1..n {
            draw_carrier(het_freq + i as f64 * spacing);
        }
    }

    // ── Anchor carrier (het_freq) ──
    // Same band + centre styling as the teeth, plus the interactive drag
    // handles and the text label, because this is the carrier the user tunes.
    let band_low = (het_freq - cutoff).max(min_freq);
    let band_high = (het_freq + cutoff).min(max_freq);
    let y_center = freq_to_y(het_freq, min_freq, max_freq, canvas_height);
    let y_band_top = freq_to_y(band_high, min_freq, max_freq, canvas_height);
    let y_band_bottom = freq_to_y(band_low, min_freq, max_freq, canvas_height);

    // Anchor band edge lines (brighten + thicken when their handle is active)
    for &(y, handle) in &[
        (y_band_top, SpectrogramHandle::HetBandUpper),
        (y_band_bottom, SpectrogramHandle::HetBandLower),
    ] {
        let active = is_active(handle);
        let alpha = (if active { 0.7 } else { 0.3 }) * op;
        let width = if active { 2.0 } else { 1.0 };
        ctx.set_stroke_style_str(&format!("rgba(0, 200, 255, {:.2})", alpha));
        ctx.set_line_width(width);
        ctx.begin_path();
        ctx.move_to(left, y);
        ctx.line_to(right, y);
        ctx.stroke();

        draw_right_edge_handle(ctx, ends(y).1, y, active);
    }

    // Anchor centre line — same dashed cyan as the teeth, brighter/thicker
    // when hovered or dragged.
    let center_active = is_active(SpectrogramHandle::HetCenter);
    if center_active {
        ctx.set_stroke_style_str("rgba(0, 230, 255, 1.0)");
        ctx.set_line_width(2.0);
    } else {
        ctx.set_stroke_style_str(&format!("rgba(0, 230, 255, {:.2})", 0.8 * op));
        ctx.set_line_width(1.5);
    }
    let _ = ctx.set_line_dash(&js_sys::Array::of2(
        &wasm_bindgen::JsValue::from_f64(6.0),
        &wasm_bindgen::JsValue::from_f64(4.0),
    ));
    ctx.begin_path();
    ctx.move_to(left, y_center);
    ctx.line_to(right, y_center);
    ctx.stroke();
    let _ = ctx.set_line_dash(&js_sys::Array::new());

    draw_right_edge_handle(ctx, ends(y_center).1, y_center, center_active);

    // Anchor frequency label — same small, right-aligned style as the teeth,
    // so single- and multi-carrier HET read identically (no large left label).
    draw_label(het_freq, y_center);

    // The range around the carrier, near the band edges (show when any HET handle is active)
    if hover_handle.is_some() || drag_handle.is_some() {
        ctx.set_fill_style_str("rgba(0, 200, 255, 0.7)");
        ctx.set_font("11px sans-serif");
        let range = format!("Range ±{:.1} kHz", het_cutoff / 1000.0);
        let x = ends(y_band_bottom).0 + 55.0;
        crate::view_3d::fill_text(ctx, &range, x, y_band_bottom + 14.0);
    }
}

/// Strip and call-box colours for the species in BirdNET / BattyBirdNET
/// results, as (stroke, fill). Kept clear of the selection's amber and the
/// in-built detector's green. Checked with the dataviz palette validator on
/// viridis' dark purple: all pairs pass the normal-vision floor; sky blue and
/// violet are 7.1 apart for deuteranopia, which is allowed because the strip
/// label names the species. Species past the third share `SPECIES_OTHER`.
pub const SPECIES_COLOURS: [(&str, &str); 3] = [
    ("rgba(255, 110, 180, 0.9)", "rgba(255, 110, 180, 0.12)"), // pink #ff6eb4
    ("rgba(79, 195, 247, 0.9)", "rgba(79, 195, 247, 0.12)"),   // sky blue #4fc3f7
    ("rgba(179, 136, 255, 0.9)", "rgba(179, 136, 255, 0.12)"), // violet #b388ff
];
pub const SPECIES_OTHER: (&str, &str) = ("rgba(220, 220, 220, 0.8)", "rgba(220, 220, 220, 0.10)");
/// Strip border for BattyBirdNET's classes that are not a species ("Noise").
pub const NOT_SPECIES_COLOUR: &str = "rgba(160, 160, 160, 0.6)";
/// A bat call outside every species window, while species colours are shown.
const UNLABELLED_CALL: (&str, &str) = ("rgba(170, 170, 170, 0.6)", "rgba(170, 170, 170, 0.06)");

/// The colours of `SPECIES_COLOURS` and `SPECIES_OTHER` as red, green, blue,
/// for cells whose opacity follows the score.
const SPECIES_RGB: [(u8, u8, u8); 3] = [(255, 110, 180), (79, 195, 247), (179, 136, 255)];
const SPECIES_OTHER_RGB: (u8, u8, u8) = (220, 220, 220);

/// A species score cell's fill: the species' colour (grey without a slot) at
/// opacity `alpha`.
fn species_cell_fill(slot: Option<usize>, alpha: f64) -> String {
    let (r, g, b) = slot
        .and_then(|s| SPECIES_RGB.get(s).copied())
        .unwrap_or(SPECIES_OTHER_RGB);
    format!("rgba({r}, {g}, {b}, {alpha:.3})")
}

/// Stroke and fill for a species' colour slot (see `SPECIES_COLOURS`).
pub fn species_colour(slot: usize) -> (&'static str, &'static str) {
    SPECIES_COLOURS.get(slot).copied().unwrap_or(SPECIES_OTHER)
}

/// A BattyBirdNET window at or above the minimum confidence whose top class
/// is a species, with that species' colour slot, over the window's cell
/// (`ClassifierRun::cells`). Call boxes whose middle falls in one take its
/// colour, so each box matches the strip label above it.
pub struct SpeciesWindow {
    pub start_s: f64,
    pub end_s: f64,
    pub slot: usize,
}

/// Draw the call detector's results on the spectrogram: a box around each
/// detection (time by frequency range) and a line along the top for each
/// train. Bat calls are animal boxes (`box_class`), lime and solid; other
/// detections are noise boxes, dashed grey, so they stay visible without
/// competing with the bat calls.
///
/// With `species_windows` (BattyBirdNET's results shown), colour means
/// species: a bat call whose middle falls in one of those windows is drawn in
/// that species' colour, and other bat calls are drawn solid grey.
///
/// Each box is labelled above with its number in the Call detection tab's
/// list, or with `kind_labels` (no list shown) a noise box with its kind
/// ("Tone"), when the label fits the box's width.
///
/// `as_noise[i]` true draws detection `i` as noise whatever its kind: a
/// "bat call" inside a modulated carrier (Birds and bats). Unlabelled, as
/// the carrier's own box names it.
///
/// With `groups` (Birds and bats; `classifier::combined::box_groups`), a
/// group of bat calls or of noise detections whose boxes would be less than
/// [`CROWDED_SPACING_PX`] apart is drawn as one box round all of them,
/// labelled with its kind and count ("Bat calls (12)", "Periodic pulse
/// (140)"). Zooming in brings the single boxes back. The selected and
/// hovered detections are always drawn.
///
/// `hovered_index` is the call under the pointer in the Call detection tab's
/// list, outlined in white. With `only_hovered` (the boxes are switched off)
/// it is the only thing drawn.
/// The part of a recording a canvas shows, for placing boxes on it.
#[derive(Clone, Copy, Debug)]
pub struct BoxView {
    /// Frequency at the bottom and top of the canvas, in Hz.
    pub min_freq: f64,
    pub max_freq: f64,
    /// Time at the left edge, in seconds.
    pub scroll_offset: f64,
    pub time_resolution: f64,
    pub zoom: f64,
    pub canvas_width: f64,
    pub canvas_height: f64,
}

impl BoxView {
    fn visible_time(&self) -> f64 {
        (self.canvas_width / self.zoom) * self.time_resolution
    }
    /// The left and right end of what is drawn ([`crate::view_3d::across`]), px.
    fn ends(&self) -> (f64, f64) {
        crate::view_3d::across(self.canvas_width)
    }
    /// Time at these ends, in seconds.
    fn start(&self) -> f64 {
        self.scroll_offset + self.ends().0 / self.px_per_sec()
    }
    fn end(&self) -> f64 {
        self.scroll_offset + self.ends().1 / self.px_per_sec()
    }
    fn px_per_sec(&self) -> f64 {
        self.canvas_width / self.visible_time()
    }
    fn x_of(&self, t: f64) -> f64 {
        (t - self.scroll_offset) * self.px_per_sec()
    }
    /// The y of frequency `f`, kept on the canvas.
    fn y_of(&self, f: f64) -> f64 {
        freq_to_y(f, self.min_freq, self.max_freq, self.canvas_height)
            .clamp(0.0, self.canvas_height)
    }
    /// True when the view has no frequency range to draw in.
    fn is_empty(&self) -> bool {
        self.max_freq <= self.min_freq
    }
}

/// How a box's line, fill and label look (`box_class`).
#[derive(Clone, Copy)]
struct BoxLook {
    class: crate::canvas::box_class::BoxClass,
    /// Colour of the line and of the label's text.
    stroke: &'static str,
    label: &'static str,
    fill: Option<&'static str>,
    /// A heavier line: the box under the pointer, or the one picked.
    bold: bool,
}

impl BoxLook {
    /// An animal box: a solid line in `stroke` over a dark edge.
    fn animal(stroke: &'static str, fill: Option<&'static str>) -> Self {
        Self {
            class: crate::canvas::box_class::BoxClass::Animal,
            stroke,
            label: stroke,
            fill,
            bold: false,
        }
    }
    /// A noise box: a dashed grey line.
    fn noise() -> Self {
        use crate::canvas::box_class as bc;
        Self {
            class: bc::BoxClass::Noise,
            stroke: bc::NOISE_STROKE,
            label: bc::NOISE_LABEL,
            fill: None,
            bold: false,
        }
    }
}

/// Draw one box's fill and line. An animal box gets a dark edge under its
/// line, so the line shows on every colour map. Leaves the line solid.
fn outline_box(ctx: &CanvasRenderingContext2d, x0: f64, y0: f64, w: f64, h: f64, look: BoxLook) {
    use crate::canvas::box_class::{self as bc, BoxClass};
    if let Some(fill) = look.fill {
        ctx.set_fill_style_str(fill);
        ctx.fill_rect(x0, y0, w, h);
    }
    if look.class == BoxClass::Animal {
        bc::set_dash(ctx, BoxClass::Animal);
        ctx.set_stroke_style_str("rgba(0, 0, 0, 0.6)");
        ctx.set_line_width(if look.bold { 4.0 } else { 3.0 });
        ctx.stroke_rect(x0, y0, w, h);
    }
    bc::set_dash(ctx, look.class);
    ctx.set_stroke_style_str(look.stroke);
    ctx.set_line_width(if look.bold { 2.0 } else { 1.25 });
    ctx.stroke_rect(x0, y0, w, h);
    bc::set_dash(ctx, BoxClass::Animal);
}

/// Places box labels so that none covers another: above its box's top left
/// corner, or just inside it when a label is there already, or not at all.
/// One of these serves every kind of box drawn in a frame (call groups,
/// bird boxes, noise boxes), so their labels keep clear of each other; the
/// kinds drawn first get the places.
pub struct BoxLabels {
    /// Labels drawn so far, as x0, y0, x1, y1.
    placed: Vec<[f64; 4]>,
    /// Labels stay below this y (the label strip along the top).
    top: f64,
    canvas_width: f64,
}

impl BoxLabels {
    const HEIGHT: f64 = 13.0;

    /// `top`: labels stay below this y (the label strip along the top).
    pub fn new(top: f64, canvas_width: f64) -> Self {
        Self {
            placed: Vec::new(),
            top,
            canvas_width,
        }
    }

    /// Draw `text` for the box from `x0` to `x1` whose top is at `y0`, when
    /// it fits the box's width and a free place.
    fn draw(
        &mut self,
        ctx: &CanvasRenderingContext2d,
        text: &str,
        x0: f64,
        x1: f64,
        y0: f64,
        colour: &str,
    ) {
        if Self::width(ctx, text) <= x1 - x0 {
            self.place(ctx, text, x0, y0, colour, false);
        }
    }

    /// The width of a label `text` with its ground.
    fn width(ctx: &CanvasRenderingContext2d, text: &str) -> f64 {
        ctx.set_font("11px sans-serif");
        ctx.measure_text(text).map_or(0.0, |m| m.width()) + 6.0
    }

    /// [`Self::draw`] whatever the width of the box; with `always` (the box
    /// under the pointer, or the one picked) also where another label is. True
    /// when the label is drawn.
    fn place(
        &mut self,
        ctx: &CanvasRenderingContext2d,
        text: &str,
        x0: f64,
        y0: f64,
        colour: &str,
        always: bool,
    ) -> bool {
        let w = Self::width(ctx, text);
        ctx.set_text_baseline("bottom");
        let (left, right) = crate::view_3d::seen_at(self.canvas_width, y0);
        let lx = x0.min(right - w).max(left);
        let floor = self.top + Self::HEIGHT + 1.0;
        let above = (y0 - 1.0).max(floor);
        let inside = (y0 + Self::HEIGHT + 1.0).max(floor);
        let free = |ly: f64| {
            !self
                .placed
                .iter()
                .any(|p| lx < p[2] && lx + w > p[0] && ly - Self::HEIGHT < p[3] && ly > p[1])
        };
        let ly = match [above, inside].into_iter().find(|&ly| free(ly)) {
            Some(ly) => ly,
            None if always => above,
            None => return false,
        };
        self.placed.push([lx, ly - Self::HEIGHT, lx + w, ly]);
        ctx.set_fill_style_str(BIRD_BOX_LABEL_BG);
        ctx.fill_rect(lx, ly - Self::HEIGHT, w, Self::HEIGHT);
        ctx.set_fill_style_str(colour);
        crate::view_3d::fill_text(ctx, text, lx + 3.0, ly - 1.0);
        true
    }
}

/// Boxes of one group closer together than this, start to start, are drawn
/// as one box: at 12 px a 2 ms call is a sliver with no
/// room for a gap that reads as a gap.
const CROWDED_SPACING_PX: f64 = 12.0;
/// The same for noise detections. Wider, because one tone or click among
/// many says less than one bat call does, and dashed boxes side by side
/// run together sooner than solid ones.
const NOISE_CROWDED_SPACING_PX: f64 = 24.0;

#[allow(clippy::too_many_arguments)]
pub fn draw_calls(
    ctx: &CanvasRenderingContext2d,
    calls: &[crate::dsp::call_detect::DetectedCall],
    trains: &[crate::dsp::call_detect::CallTrain],
    species_windows: Option<&[SpeciesWindow]>,
    selected_index: Option<usize>,
    hovered_index: Option<usize>,
    only_hovered: bool,
    kind_labels: bool,
    as_noise: &[bool],
    groups: Option<&[crate::dsp::call_detect::DetectionRun]>,
    view: &BoxView,
    labels: &mut BoxLabels,
) {
    use crate::canvas::box_class::{self as bc, call_class, BoxClass};
    use crate::dsp::call_detect::CallKind;
    if calls.is_empty() || view.is_empty() {
        return;
    }
    let BoxView {
        min_freq,
        max_freq,
        canvas_height,
        ..
    } = *view;
    let (left, right) = view.ends();
    let (start_time, end_time) = (view.start(), view.end());
    let px_per_sec = view.px_per_sec();
    let x_of = |t: f64| view.x_of(t);
    // A 2 ms call is under a pixel wide when zoomed out; keep it visible.
    const MIN_BOX_PX: f64 = 2.0;

    // Trains: a line along the top edge.
    ctx.set_stroke_style_str(bc::TRAIN_STROKE);
    ctx.set_line_width(2.0);
    for train in trains {
        if only_hovered || train.end_s < start_time || train.start_s > end_time {
            continue;
        }
        let x0 = x_of(train.start_s).max(left);
        let x1 = x_of(train.end_s).min(right).max(x0 + MIN_BOX_PX);
        ctx.begin_path();
        ctx.move_to(x0, 2.0);
        ctx.line_to(x1, 2.0);
        ctx.stroke();
    }

    let no_dashes = js_sys::Array::new();
    ctx.set_text_baseline("bottom");

    // Crowded trains and runs: one box each, and their detections left out.
    let mut in_group_box = vec![false; calls.len()];
    if let Some(groups) = groups.filter(|_| !only_hovered) {
        // Crowded: the group's usual step from one box to the next
        // (`DetectionRun::median_step_s`) is under the limit. A property of
        // the group and the zoom only, so a group does not change between
        // one box and many as the view scrolls.
        let crowded = |g: &crate::dsp::call_detect::DetectionRun| {
            let limit = if matches!(g.kind, CallKind::Bat | CallKind::Single) {
                CROWDED_SPACING_PX
            } else {
                NOISE_CROWDED_SPACING_PX
            };
            g.calls.len() >= 2 && g.median_step_s * px_per_sec < limit
        };
        let mut hide = |members: &[usize]| {
            for &i in members {
                if let Some(h) = in_group_box.get_mut(i) {
                    *h = true;
                }
            }
        };
        let mut group_box =
            |g: &crate::dsp::call_detect::DetectionRun, look: BoxLook, label: Option<String>| {
                // Past the canvas edges, so a box that runs off screen has no
                // side line there.
                let x0 = x_of(g.start_s).max(left - 4.0);
                let x1 = x_of(g.end_s).min(right + 4.0).max(x0 + MIN_BOX_PX);
                let (y0, y1) = (
                    view.y_of(g.max_freq_hz as f64),
                    view.y_of(g.min_freq_hz as f64),
                );
                if y1 <= y0 {
                    return;
                }
                outline_box(ctx, x0, y0, x1 - x0, y1 - y0, look);
                if let Some(label) = label {
                    let seen = crate::view_3d::seen_at(view.canvas_width, y0);
                    labels.draw(ctx, &label, x0.max(seen.0), x1.min(seen.1), y0, look.label);
                }
            };
        for g in groups {
            if g.end_s < start_time || g.start_s > end_time || !crowded(g) {
                continue;
            }
            hide(&g.calls);
            let n = g.calls.len();
            let (look, label) = if g.kind == CallKind::Bat {
                // Mostly inside a modulated carrier: noise, and the
                // carrier's own box names it.
                let forced = g
                    .calls
                    .iter()
                    .filter(|&&i| as_noise.get(i).copied().unwrap_or(false))
                    .count();
                if forced * 2 > n {
                    (BoxLook::noise(), None)
                } else {
                    let mid = 0.5 * (g.start_s + g.end_s);
                    let (stroke, fill) =
                        species_windows.map_or((bc::ANIMAL_STROKE, bc::ANIMAL_FILL), |ws| {
                            ws.iter()
                                .find(|w| w.start_s <= mid && mid < w.end_s)
                                .map_or(UNLABELLED_CALL, |w| species_colour(w.slot))
                        });
                    // The count is of bat calls, as in the Call detection
                    // tab's "Bat call" row; the single calls inside the box
                    // are in its "Single call" row.
                    let bats = g
                        .calls
                        .iter()
                        .filter(|&&i| calls.get(i).is_some_and(|c| c.kind == CallKind::Bat))
                        .count();
                    (
                        BoxLook::animal(stroke, Some(fill)),
                        Some(format!("Bat calls ({bats})")),
                    )
                }
            } else if g.kind == CallKind::Single {
                // Bat calls with no train: the fainter line of a single
                // call, and no fill.
                (
                    BoxLook::animal(bc::ANIMAL_UNSURE_STROKE, None),
                    Some(format!("Single calls ({n})")),
                )
            } else {
                let kind = crate::call_annotations::kind_label(g.kind);
                (BoxLook::noise(), Some(format!("{kind} ({n})")))
            };
            group_box(g, look, label);
        }
    }

    ctx.set_font("9px sans-serif");
    ctx.set_text_baseline("bottom");
    for (i, call) in calls.iter().enumerate() {
        if call.end_s < start_time || call.start_s > end_time {
            continue;
        }
        let is_hovered = hovered_index == Some(i);
        if only_hovered && !is_hovered {
            continue;
        }
        if in_group_box[i] && !is_hovered && selected_index != Some(i) {
            continue;
        }
        let x0 = x_of(call.start_s).max(left);
        let x1 = x_of(call.end_s).min(right).max(x0 + MIN_BOX_PX);
        let y0 = freq_to_y(
            call.event.max_freq_hz as f64,
            min_freq,
            max_freq,
            canvas_height,
        )
        .clamp(0.0, canvas_height);
        let y1 = freq_to_y(
            call.event.min_freq_hz as f64,
            min_freq,
            max_freq,
            canvas_height,
        )
        .clamp(0.0, canvas_height);
        if y1 <= y0 {
            continue;
        }
        let is_selected = selected_index == Some(i);
        let forced_noise = as_noise.get(i).copied().unwrap_or(false);
        let class = if forced_noise {
            BoxClass::Noise
        } else {
            call_class(call.kind)
        };
        let is_bat = call.kind == CallKind::Bat && !forced_noise;
        let mid = 0.5 * (call.start_s + call.end_s);
        // Other detections stay as they are: likely noise, not the species.
        let species = species_windows.filter(|_| is_bat).map(|ws| {
            ws.iter()
                .find(|w| w.start_s <= mid && mid < w.end_s)
                .map_or(UNLABELLED_CALL, |w| species_colour(w.slot))
        });

        if is_selected {
            ctx.set_fill_style_str("rgba(255, 180, 50, 0.20)");
            ctx.fill_rect(x0, y0, x1 - x0, y1 - y0);
            ctx.set_stroke_style_str("rgba(255, 200, 80, 0.9)");
            ctx.set_line_width(1.5);
        } else if let Some((stroke, fill)) = species {
            ctx.set_fill_style_str(fill);
            ctx.fill_rect(x0, y0, x1 - x0, y1 - y0);
            ctx.set_stroke_style_str(stroke);
            ctx.set_line_width(1.0);
        } else if is_bat {
            ctx.set_fill_style_str(bc::ANIMAL_FILL);
            ctx.fill_rect(x0, y0, x1 - x0, y1 - y0);
            ctx.set_stroke_style_str(bc::ANIMAL_STROKE);
            ctx.set_line_width(1.0);
        } else if class == BoxClass::Animal {
            ctx.set_stroke_style_str(bc::ANIMAL_UNSURE_STROKE);
            ctx.set_line_width(1.0);
        } else {
            ctx.set_stroke_style_str(bc::NOISE_STROKE);
            ctx.set_line_width(1.0);
        }
        bc::set_dash(ctx, if is_selected { BoxClass::Animal } else { class });
        if class == BoxClass::Animal && !is_selected {
            // A dark edge under the coloured line, so the species colour stays
            // visible on every colour map: Turbo's cyan is close to the sky
            // blue, and Greyscale's light greys hide the grey boxes.
            ctx.save();
            ctx.set_stroke_style_str("rgba(0, 0, 0, 0.6)");
            ctx.set_line_width(3.0);
            ctx.stroke_rect(x0, y0, x1 - x0, y1 - y0);
            ctx.restore();
        }
        ctx.stroke_rect(x0, y0, x1 - x0, y1 - y0);
        if is_hovered {
            // A white line round the box, with a dark one under it so it
            // shows on every colour map. Outside the box's own line, so a
            // selected box keeps its amber.
            let _ = ctx.set_line_dash(&no_dashes);
            let (hx, hy, hw, hh) = (x0 - 2.5, y0 - 2.5, x1 - x0 + 5.0, y1 - y0 + 5.0);
            ctx.set_stroke_style_str("rgba(0, 0, 0, 0.7)");
            ctx.set_line_width(3.5);
            ctx.stroke_rect(hx, hy, hw, hh);
            ctx.set_stroke_style_str("rgba(255, 255, 255, 0.95)");
            ctx.set_line_width(1.5);
            ctx.stroke_rect(hx, hy, hw, hh);
        }

        // The detection's number in the list, or a noise box's kind,
        // above the box when there is room.
        let label = if kind_labels {
            (class == BoxClass::Noise && !forced_noise)
                .then(|| crate::call_annotations::kind_label(call.kind).to_string())
        } else {
            Some(format!("{}", i + 1))
        };
        if let Some(label) = label {
            let fits = ctx
                .measure_text(&label)
                .map_or(false, |m| m.width() + 2.0 <= x1 - x0);
            if fits && y0 > 12.0 {
                ctx.set_fill_style_str(if is_selected {
                    "rgba(255, 200, 80, 0.9)"
                } else if let Some((stroke, _)) = species {
                    stroke
                } else if class == BoxClass::Animal {
                    bc::ANIMAL_STROKE
                } else {
                    bc::NOISE_LABEL
                });
                crate::view_3d::fill_text(ctx, &label, x0, y0 - 1.0);
            }
        }
    }
    let _ = ctx.set_line_dash(&no_dashes);
}

/// Bird sound boxes (BirdBox's Just-Bird, `crate::classifier::boxes`) are
/// animal boxes (`box_class`), lime like bat calls. A dark edge under the
/// line keeps it visible on every colour map.
const BIRD_BOX_STROKE: &str = crate::canvas::box_class::ANIMAL_STROKE;
const BIRD_BOX_FILL: &str = crate::canvas::box_class::ANIMAL_FILL;
const BIRD_BOX_LABEL_BG: &str = "rgba(0, 0, 0, 0.65)";
const BIRD_BOX_CARD_BG: &str = "rgba(16, 18, 14, 0.92)";
const BIRD_BOX_CARD_MUTED: &str = "rgba(220, 225, 210, 0.85)";

/// Draw the bird sound boxes: an outline round each, its label above it
/// (`DrawnBox::label`) when the label fits the box's width, and for `focus`
/// (the box under the pointer or picked) a filled box and a card with the
/// box confidence and its species (`DrawnBox::card_none` when it has none).
/// `top` is the height of the label strip along the top, which labels stay
/// under.
pub fn draw_bird_boxes(
    ctx: &CanvasRenderingContext2d,
    boxes: &[crate::classifier::boxes::DrawnBox],
    focus: Option<(f64, f64)>,
    card_first: &dyn Fn(f32) -> String,
    view: &BoxView,
    labels: &mut BoxLabels,
) {
    if boxes.is_empty() || view.is_empty() {
        return;
    }
    let BoxView {
        canvas_width,
        canvas_height,
        ..
    } = *view;
    let top = labels.top;
    const MIN_BOX_PX: f64 = 2.0;
    let mut focused = None;
    for b in boxes {
        if b.t1 < view.start() || b.t0 > view.end() || b.f1 < view.min_freq || b.f0 > view.max_freq
        {
            continue;
        }
        let x0 = view.x_of(b.t0);
        let x1 = view.x_of(b.t1).max(x0 + MIN_BOX_PX);
        let (y0, y1) = (view.y_of(b.f1), view.y_of(b.f0));
        if y1 <= y0 {
            continue;
        }
        let is_focus = focus == Some(b.key());
        if is_focus {
            focused = Some((b, x0, x1, y0, y1));
        }
        let look = BoxLook {
            bold: is_focus,
            ..BoxLook::animal(BIRD_BOX_STROKE, is_focus.then_some(BIRD_BOX_FILL))
        };
        outline_box(ctx, x0, y0, x1 - x0, y1 - y0, look);
        // The label over the box's top edge, when it fits the box's width
        // and no other label is there; always for the box in focus.
        if is_focus {
            labels.place(ctx, b.label(), x0, y0, look.label, true);
        } else {
            labels.draw(ctx, b.label(), x0, x1, y0, look.label);
        }
    }
    let Some((b, x0, x1, y0, y1)) = focused else {
        return;
    };
    // The card: box confidence, a rule, then the species and their scores.
    let first = card_first(b.confidence);
    let lines: Vec<String> = if b.species.is_empty() {
        vec![b.card_none().to_string()]
    } else {
        b.species
            .iter()
            .map(|(name, score)| format!("{name} {score:.2}"))
            .collect()
    };
    ctx.set_font("12px sans-serif");
    let width = std::iter::once(&first)
        .chain(&lines)
        .map(|l| ctx.measure_text(l).map_or(0.0, |m| m.width()))
        .fold(0.0, f64::max)
        + 12.0;
    let line_h = 16.0;
    let height = line_h * (lines.len() + 1) as f64 + 11.0;
    // Right of the box, level with its top; else left of it; else (a box
    // nearly as wide as the canvas, or a narrow phone canvas) above it with
    // its label, or below it. Kept on the canvas.
    let level = y0.clamp(top + 2.0, (canvas_height - height).max(top + 2.0));
    let (left, right) = crate::view_3d::seen_at(canvas_width, y0);
    let (cx, cy) = if x1 + 6.0 + width <= right {
        (x1 + 6.0, level)
    } else if x0 - 6.0 - width >= left {
        (x0 - 6.0 - width, level)
    } else {
        let x = x0.clamp(left, (right - width).max(left));
        let above = y0 - 16.0 - height;
        if above >= top + 2.0 {
            (x, above)
        } else {
            (x, (y1 + 4.0).min((canvas_height - height).max(top + 2.0)))
        }
    };
    ctx.set_fill_style_str(BIRD_BOX_CARD_BG);
    ctx.fill_rect(cx, cy, width, height);
    ctx.set_stroke_style_str(BIRD_BOX_STROKE);
    ctx.set_line_width(1.0);
    ctx.stroke_rect(cx + 0.5, cy + 0.5, width - 1.0, height - 1.0);
    ctx.set_text_baseline("top");
    ctx.set_fill_style_str(BIRD_BOX_CARD_MUTED);
    crate::view_3d::fill_text(ctx, &first, cx + 6.0, cy + 4.0);
    ctx.set_stroke_style_str("rgba(220, 225, 210, 0.35)");
    ctx.begin_path();
    ctx.move_to(cx + 6.0, cy + line_h + 6.5);
    ctx.line_to(cx + width - 6.0, cy + line_h + 6.5);
    ctx.stroke();
    ctx.set_fill_style_str(if b.species.is_empty() {
        BIRD_BOX_CARD_MUTED
    } else {
        "rgba(255, 255, 255, 0.95)"
    });
    for (i, l) in lines.iter().enumerate() {
        crate::view_3d::fill_text(ctx, l, cx + 6.0, cy + 10.0 + line_h * (i + 1) as f64);
    }
    ctx.set_text_baseline("bottom");
}

/// A box with a label, drawn in its class's style (`box_class`): the
/// insects, frogs and named sounds BirdNET+ V3.0 found, and wind and
/// handling noise.
#[derive(Clone, Debug, PartialEq)]
pub struct LabelledBox {
    pub t0: f64,
    pub t1: f64,
    pub f0: f64,
    pub f1: f64,
    pub label: String,
    pub class: crate::canvas::box_class::BoxClass,
}

/// Draw `boxes`: an outline in the class's style, with a dark edge under an
/// animal box's line, and the label above the box. A box can be narrower than
/// its label, as round a short call: then the label is drawn when there is
/// none with the same text just before it.
pub fn draw_labelled_boxes(
    ctx: &CanvasRenderingContext2d,
    boxes: &[LabelledBox],
    view: &BoxView,
    labels: &mut BoxLabels,
) {
    use crate::canvas::box_class::{self as bc, BoxClass};
    if boxes.is_empty() || view.is_empty() {
        return;
    }
    // The text and right edge of the last label.
    let mut last: Option<(&str, f64)> = None;
    for b in boxes {
        if b.t1 < view.start() || b.t0 > view.end() || b.f1 < view.min_freq || b.f0 > view.max_freq
        {
            continue;
        }
        let x0 = view.x_of(b.t0);
        let x1 = view.x_of(b.t1).max(x0 + 2.0);
        let (y0, y1) = (view.y_of(b.f1), view.y_of(b.f0));
        if y1 <= y0 {
            continue;
        }
        let look = match b.class {
            BoxClass::Animal => BoxLook::animal(bc::ANIMAL_STROKE, None),
            BoxClass::Noise => BoxLook::noise(),
        };
        outline_box(ctx, x0, y0, x1 - x0, y1 - y0, look);
        let w = BoxLabels::width(ctx, &b.label);
        let again = last.is_some_and(|(text, end)| text == b.label && x0 <= end + 40.0);
        if (w <= x1 - x0 || !again) && labels.place(ctx, &b.label, x0, y0, look.label, false) {
            last = Some((&b.label, x0 + w));
        }
    }
}

/// One stretch of the BirdNET / BattyBirdNET label strip: neighbouring windows
/// with the same top class, all at or above the minimum confidence or all
/// below it (`low`).
pub struct StripSpan {
    pub start_s: f64,
    pub end_s: f64,
    pub name: String,
    /// The highest confidence of the windows: "0.91"
    pub confidence: String,
    /// Below the minimum confidence: drawn in grey and marked "low".
    pub low: bool,
    /// The species' colour slot (`species_colour`); None for a span drawn
    /// in its class's colour (`box_class`): lime for an animal, grey for
    /// noise.
    pub colour: Option<usize>,
    /// Noise, not an animal: BattyBirdNET's classes that are not a species
    /// ("Noise"), and named sounds such as Engine. Drawn dashed and grey.
    pub noise: bool,
    /// Window boundaries inside the span, in seconds, drawn as ticks.
    pub inner_bounds: Vec<f64>,
    /// When in the span the class is heard, in seconds, drawn as a bar along
    /// the bottom. Empty when it is not known.
    pub heard: Vec<(f64, f64)>,
    /// A bird the location list says is unlikely at the recording's place
    /// and month: a small flag is drawn before the label.
    pub unlikely: bool,
}

/// Make each stretch of a row that is not low long enough for all the times its
/// class is heard, where the stretch beside it is low.
pub fn low_gives_way(spans: &mut Vec<StripSpan>) {
    for i in 0..spans.len() {
        let s = &spans[i];
        if s.low || s.heard.is_empty() {
            continue;
        }
        let from = s.heard.iter().map(|h| h.0).fold(s.start_s, f64::min);
        let to = s.heard.iter().map(|h| h.1).fold(s.end_s, f64::max);
        if i > 0 && spans[i - 1].low && spans[i - 1].end_s >= spans[i].start_s - 1e-6 {
            let at = from.max(spans[i - 1].start_s);
            (spans[i - 1].end_s, spans[i].start_s) = (at, at);
        }
        if i + 1 < spans.len() && spans[i + 1].low && spans[i + 1].start_s <= spans[i].end_s + 1e-6
        {
            let at = to.min(spans[i + 1].end_s);
            (spans[i].end_s, spans[i + 1].start_s) = (at, at);
        }
    }
    spans.retain(|s| s.end_s > s.start_s + 1e-6);
    for s in spans {
        let (from, to) = (s.start_s, s.end_s);
        s.inner_bounds.retain(|b| *b > from && *b < to);
    }
}

/// Height of the label strip along the top of the spectrogram, in canvas
/// pixels. Clicks in this band select a window (spectrogram_events).
pub const SPECIES_STRIP_H: f64 = 16.0;
/// Height of the bar in it at the times a species is heard.
const HEARD_H: f64 = 3.0;

/// Colour of the flag on a bird unlikely at the recording's place.
const UNLIKELY_FLAG_COLOUR: &str = "#ffcc88";

/// The flag before the name of a bird unlikely at the recording's place and
/// month: 10 px tall from `top`, 8 px wide from `x`. Same colour as
/// `.unlikely-flag` in the lists.
fn draw_unlikely_flag(ctx: &CanvasRenderingContext2d, x: f64, top: f64) {
    ctx.set_fill_style_str(UNLIKELY_FLAG_COLOUR);
    ctx.fill_rect(x, top, 1.25, 10.0);
    ctx.begin_path();
    ctx.move_to(x + 1.0, top);
    ctx.line_to(x + 7.0, top + 2.5);
    ctx.line_to(x + 1.0, top + 5.0);
    ctx.close_path();
    ctx.fill();
}

/// Height of one score strip row, in CSS pixels (the live view's strip rows
/// are 18 px too).
pub const SCORE_ROW_H: f64 = 18.0;

/// Colours of the five fifths of a component, lowest to highest: blue, grey
/// in the middle, orange. The same as `PC_COLOURS` in `live-embedding.js`,
/// so a component row reads like the live view's component graphs.
const PC_FIFTH_COLOURS: [&str; 5] = ["#4a8ee0", "#2f66b8", "#6a6963", "#b25e18", "#e8843c"];

/// Draw the score strips (`crate::classifier::strips`): one row per picked
/// species or component, each window of the run a cell, on the spectrogram's
/// time axis (`scroll` seconds at the left edge, `visible_time` seconds across
/// `width` pixels).
///
/// A species row fills each window in the species' colour, more opaque for higher scores and
/// with a step at the minimum confidence; a window without a stored score
/// (outside its top 10) stays empty. A component row draws each window's
/// percentile as a level line (low at the bottom), in the colour of its
/// fifth. The name is written over the left end of each row, as in the live
/// view, and the selected window is shaded across all rows.
pub fn draw_score_strips(
    ctx: &CanvasRenderingContext2d,
    strips: &crate::classifier::strips::ScoreStrips,
    selected: Option<usize>,
    scroll: f64,
    visible_time: f64,
    width: f64,
) {
    use crate::classifier::strips::{column_max, fifth, species_alpha, ScoreRowKind};
    let height = strips.rows.len() as f64 * SCORE_ROW_H;
    ctx.set_fill_style_str("#0a0a0a");
    ctx.fill_rect(0.0, 0.0, width, height);
    if visible_time <= 0.0 {
        return;
    }
    let px_per_sec = width / visible_time;
    let x_of = |t: f64| (t - scroll) * px_per_sec;
    let end_time = scroll + visible_time;
    // Windows on screen: they are in time order.
    let first = strips.windows.partition_point(|&(_, e)| e <= scroll);
    let last = strips.windows.partition_point(|&(s, _)| s < end_time);
    let on_screen = first..last.max(first);
    // Width of a cell in pixels: the narrowest on screen, leaving out the
    // last window's, which can be a short padded one. Cells differ in width
    // while a run with a shorter step fills in.
    let last_cell = strips.windows.len().saturating_sub(1);
    let window_px = on_screen
        .clone()
        .filter(|&i| i != last_cell || strips.windows.len() == 1)
        .map(|i| (strips.windows[i].1 - strips.windows[i].0) * px_per_sec)
        .fold(f64::INFINITY, f64::min);
    let window_px = if window_px.is_finite() {
        window_px
    } else {
        strips
            .windows
            .first()
            .map_or(0.0, |&(s, e)| (e - s) * px_per_sec)
    };

    for (r, row) in strips.rows.iter().enumerate() {
        let y0 = r as f64 * SCORE_ROW_H;
        // Row separator.
        ctx.set_fill_style_str("#222222");
        ctx.fill_rect(0.0, y0 + SCORE_ROW_H - 1.0, width, 1.0);
        let inner_h = SCORE_ROW_H - 1.0;
        match row.kind {
            ScoreRowKind::Species if window_px < 2.0 => {
                // Zoomed out: one cell per pixel column, the highest score.
                let cols = column_max(
                    &strips.windows[on_screen.clone()],
                    row.cells.get(on_screen.clone()).unwrap_or(&[]),
                    x_of,
                    width.ceil() as usize,
                );
                for (x, score) in cols.into_iter().enumerate() {
                    let Some(score) = score else { continue };
                    let a = species_alpha(score, strips.min_confidence);
                    ctx.set_fill_style_str(&species_cell_fill(row.colour, a));
                    ctx.fill_rect(x as f64, y0 + 1.0, 1.0, inner_h - 1.0);
                }
            }
            ScoreRowKind::Species => {
                // A pixel gap between windows so neighbours stay apart, once
                // a window is wide enough to spare it.
                let gap = if window_px >= 4.0 { 1.0 } else { 0.0 };
                for i in on_screen.clone() {
                    let Some(score) = row.cells.get(i).copied().flatten() else {
                        continue;
                    };
                    let (s, e) = strips.windows[i];
                    let x0 = x_of(s).max(0.0);
                    let x1 = x_of(e).min(width);
                    let a = species_alpha(score, strips.min_confidence);
                    ctx.set_fill_style_str(&species_cell_fill(row.colour, a));
                    ctx.fill_rect(x0, y0 + 1.0, (x1 - x0 - gap).max(1.0), inner_h - 1.0);
                }
            }
            ScoreRowKind::Component => {
                // The 50th percentile.
                ctx.set_fill_style_str("#2c2c2c");
                ctx.fill_rect(0.0, (y0 + inner_h / 2.0).round(), width, 1.0);
                let y_of = |p: f32| y0 + 2.0 + (1.0 - p as f64) * (inner_h - 4.0);
                ctx.set_line_width(1.5);
                let mut prev: Option<f64> = None;
                for i in on_screen.clone() {
                    let Some(p) = row.cells.get(i).copied().flatten() else {
                        prev = None;
                        continue;
                    };
                    let (s, e) = strips.windows[i];
                    let (x0, x1) = (x_of(s), x_of(e));
                    let y = y_of(p);
                    ctx.set_stroke_style_str(PC_FIFTH_COLOURS[fifth(p)]);
                    ctx.begin_path();
                    // Joined to the window before, so the line reads as one.
                    ctx.move_to(x0, prev.unwrap_or(y));
                    ctx.line_to(x0, y);
                    ctx.line_to(x1, y);
                    ctx.stroke();
                    prev = Some(y);
                }
            }
            ScoreRowKind::Groups => draw_group_row(
                ctx,
                strips,
                row,
                on_screen.clone(),
                (scroll, px_per_sec, width),
                y0,
                window_px,
            ),
        }
    }

    // The selected window, across all rows.
    if let Some((s, e)) = selected.and_then(|i| strips.windows.get(i)) {
        if *e >= scroll && *s <= end_time {
            let x0 = x_of(*s).max(0.0);
            let x1 = x_of(*e).min(width);
            ctx.set_fill_style_str("rgba(255, 180, 50, 0.12)");
            ctx.fill_rect(x0, 0.0, x1 - x0, height);
            ctx.set_stroke_style_str("rgba(255, 200, 80, 0.9)");
            ctx.set_line_width(1.5);
            ctx.stroke_rect(x0 + 0.75, 0.75, (x1 - x0 - 1.5).max(1.0), height - 1.5);
        }
    }

    // Names over the left end of each row, as outlined text with no box, so
    // the cells under a name stay visible.
    // Semi-bold with a solid dark outline, so the name stays readable over
    // a brightly filled cell.
    ctx.set_font("600 11px sans-serif");
    ctx.set_text_baseline("middle");
    for (r, row) in strips.rows.iter().enumerate() {
        let y0 = r as f64 * SCORE_ROW_H;
        let flag_w = if row.unlikely { 10.0 } else { 0.0 };
        let mut x = 4.0;
        if row.unlikely {
            draw_unlikely_flag(ctx, x, y0 + (SCORE_ROW_H - 1.0 - 10.0) / 2.0);
            x += flag_w;
        }
        let y = y0 + (SCORE_ROW_H - 1.0) / 2.0 + 0.5;
        ctx.set_line_join("round");
        ctx.set_line_width(3.5);
        ctx.set_stroke_style_str("#0a0a0a");
        let _ = ctx.stroke_text(&row.label, x, y);
        ctx.set_fill_style_str("#ffffff");
        crate::view_3d::fill_text(ctx, &row.label, x, y);
    }
}

/// The "Sound groups" row: each window filled with its group's colour
/// (`sound_groups::GROUP_COLOURS`); a window not grouped yet stays empty.
/// When windows are under 2 px wide, each pixel column takes the group of
/// the window under its centre, so colours are never mixed.
fn draw_group_row(
    ctx: &CanvasRenderingContext2d,
    strips: &crate::classifier::strips::ScoreStrips,
    row: &crate::classifier::strips::ScoreRow,
    on_screen: std::ops::Range<usize>,
    (scroll, px_per_sec, width): (f64, f64, f64),
    y0: f64,
    window_px: f64,
) {
    use crate::classifier::sound_groups::GROUP_COLOURS;
    let colour = |g: f32| GROUP_COLOURS[(g.max(0.0) as usize).min(GROUP_COLOURS.len() - 1)];
    let inner_h = SCORE_ROW_H - 1.0;
    if window_px < 2.0 {
        let cols = crate::classifier::strips::column_centre(
            &strips.windows,
            &row.cells,
            |x| scroll + x / px_per_sec,
            width.ceil() as usize,
        );
        // Runs of one group as one rectangle.
        let mut x = 0;
        while x < cols.len() {
            let start = x;
            while x < cols.len() && cols[x] == cols[start] {
                x += 1;
            }
            if let Some(g) = cols[start] {
                ctx.set_fill_style_str(colour(g));
                ctx.fill_rect(start as f64, y0 + 1.0, (x - start) as f64, inner_h - 1.0);
            }
        }
        return;
    }
    let gap = if window_px >= 4.0 { 1.0 } else { 0.0 };
    for i in on_screen {
        let Some(g) = row.cells.get(i).copied().flatten() else {
            continue;
        };
        let (s, e) = strips.windows[i];
        let x0 = ((s - scroll) * px_per_sec).max(0.0);
        let x1 = ((e - scroll) * px_per_sec).min(width);
        ctx.set_fill_style_str(colour(g));
        ctx.fill_rect(x0, y0 + 1.0, (x1 - x0 - gap).max(1.0), inner_h - 1.0);
    }
}

/// The label of a stretch in the strip, in `room` px: the name with its
/// confidence, the name alone, or the start of the name. A low one keeps the
/// word "low" in all of them.
fn strip_label(
    ctx: &CanvasRenderingContext2d,
    name: &str,
    confidence: &str,
    low: bool,
    room: f64,
) -> String {
    let width = |s: &str| ctx.measure_text(s).map_or(f64::MAX, |m| m.width());
    let end = if low { " low" } else { "" };
    let full = format!("{name} {confidence}{end}");
    if width(&full) <= room {
        return full;
    }
    let short = format!("{name}{end}");
    let short_px = width(&short);
    if short_px <= room {
        return short;
    }
    let letters: Vec<char> = name.chars().collect();
    // From a little over the share that fits, so few are measured.
    let most = (letters.len() as f64 * room.max(0.0) / short_px) as usize + 2;
    (2..=most.min(letters.len().saturating_sub(1)))
        .rev()
        .map(|n| {
            let start: String = letters[..n].iter().collect();
            format!("{}\u{2026}{end}", start.trim_end())
        })
        .find(|l| width(l) <= room)
        // The strip cuts it.
        .unwrap_or(full)
}

/// Draw BirdNET or BattyBirdNET results as a strip along the top of the
/// spectrogram: one box per stretch of windows with the same species, with
/// ticks at the window boundaries, and the selected window shaded down the
/// whole height so it can be found in the sound. `top` is the strip's top
/// edge: the combined scan draws a second strip under the first.
pub fn draw_species_strip(
    ctx: &CanvasRenderingContext2d,
    spans: &[StripSpan],
    selected: Option<(f64, f64)>,
    top: f64,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
) {
    let visible_time = (canvas_width / zoom) * time_resolution;
    let px_per_sec = canvas_width / visible_time;
    let x_of = |t: f64| (t - scroll_offset) * px_per_sec;
    let (left, right) = crate::view_3d::across(canvas_width);
    let in_view = |start_s: f64, end_s: f64| x_of(end_s) >= left && x_of(start_s) <= right;

    if let Some((s, e)) = selected {
        if in_view(s, e) {
            let x0 = x_of(s).max(left);
            let x1 = x_of(e).min(right);
            ctx.set_fill_style_str("rgba(255, 180, 50, 0.10)");
            ctx.fill_rect(x0, 0.0, x1 - x0, canvas_height);
        }
    }

    ctx.set_font("11px sans-serif");
    ctx.set_text_baseline("middle");
    for span in spans {
        if !in_view(span.start_s, span.end_s) {
            continue;
        }
        // Cut at the edges of the view, so that the label is in it.
        let seen = crate::view_3d::seen_at(canvas_width, top);
        let x0 = x_of(span.start_s).max(seen.0);
        let x1 = x_of(span.end_s).min(seen.1);
        let w = (x1 - x0).max(1.0);
        use crate::canvas::box_class::{self as bc, BoxClass};
        let class = if span.noise {
            BoxClass::Noise
        } else {
            BoxClass::Animal
        };
        ctx.set_fill_style_str(if span.noise && !span.low {
            "rgba(50, 50, 50, 0.80)"
        } else {
            "rgba(25, 25, 35, 0.88)"
        });
        ctx.fill_rect(x0, top, w, SPECIES_STRIP_H);
        let colour = match (span.colour, class) {
            _ if span.low => "rgba(140, 140, 146, 0.55)",
            (Some(slot), _) => species_colour(slot).0,
            (None, BoxClass::Animal) => bc::ANIMAL_STROKE,
            (None, BoxClass::Noise) => NOT_SPECIES_COLOUR,
        };
        // Under the name, not behind it.
        ctx.set_fill_style_str(colour);
        for &(from, to) in &span.heard {
            let (a, b) = (x_of(from).max(x0), x_of(to).min(x1));
            if b > a {
                let y = top + SPECIES_STRIP_H - HEARD_H;
                ctx.fill_rect(a, y, (b - a).max(1.0), HEARD_H);
            }
        }
        ctx.set_stroke_style_str(colour);
        ctx.set_line_width(1.0);
        bc::set_dash(ctx, class);
        ctx.stroke_rect(x0 + 0.5, top + 0.5, w - 1.0, SPECIES_STRIP_H - 1.0);
        bc::set_dash(ctx, BoxClass::Animal);
        // Window boundaries inside a merged stretch.
        for &b in &span.inner_bounds {
            let x = x_of(b);
            if x > x0 && x < x1 {
                ctx.begin_path();
                ctx.move_to(x.round() + 0.5, top + SPECIES_STRIP_H - 4.0);
                ctx.line_to(x.round() + 0.5, top + SPECIES_STRIP_H);
                ctx.stroke();
            }
        }
        // The label, cut to the box; too narrow for a few letters, none.
        if w > 24.0 {
            ctx.save();
            ctx.begin_path();
            ctx.rect(x0 + 1.0, top, w - 2.0, SPECIES_STRIP_H);
            ctx.clip();
            let mut text_x = x0 + 4.0;
            if span.unlikely {
                // Before the label, not after it: a label is cut to its box,
                // so a mark at the end would be the first thing lost.
                draw_unlikely_flag(ctx, text_x, top + 3.0);
                text_x += 10.0;
            }
            ctx.set_fill_style_str(if span.low {
                "rgba(165, 165, 172, 1)"
            } else if span.noise {
                "rgba(200, 200, 200, 0.9)"
            } else {
                "rgba(240, 240, 245, 0.95)"
            });
            let room = x1 - 4.0 - text_x;
            let label = strip_label(ctx, &span.name, &span.confidence, span.low, room);
            crate::view_3d::fill_text(ctx, &label, text_x, top + SPECIES_STRIP_H / 2.0 + 0.5);
            ctx.restore();
        }
    }

    if let Some((s, e)) = selected {
        if in_view(s, e) {
            let x0 = x_of(s).max(left);
            let x1 = x_of(e).min(right);
            ctx.set_stroke_style_str("rgba(255, 200, 80, 0.9)");
            ctx.set_line_width(1.5);
            ctx.stroke_rect(
                x0 + 0.75,
                top + 0.75,
                (x1 - x0 - 1.5).max(1.0),
                SPECIES_STRIP_H - 1.5,
            );
        }
    }
}

/// Draw selection rectangle overlay on spectrogram.
pub fn draw_selection(
    ctx: &CanvasRenderingContext2d,
    selection: &Selection,
    min_freq: f64,
    max_freq: f64,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
) {
    let visible_time = (canvas_width / zoom) * time_resolution;
    let start_time = scroll_offset;
    let px_per_sec = canvas_width / visible_time;

    let (left, right) = crate::view_3d::across(canvas_width);
    let x0 = ((selection.time_start - start_time) * px_per_sec).max(left);
    let x1 = ((selection.time_end - start_time) * px_per_sec).min(right);

    if x1 <= x0 {
        return;
    }

    // If frequency bounds are set, draw a bounded rectangle; otherwise full-height strip
    let (y0, y1) = match (selection.freq_high, selection.freq_low) {
        (Some(fh), Some(fl)) => {
            let y0 = freq_to_y(fh, min_freq, max_freq, canvas_height).max(0.0);
            let y1 = freq_to_y(fl, min_freq, max_freq, canvas_height).min(canvas_height);
            if y1 <= y0 {
                return;
            }
            (y0, y1)
        }
        _ => (0.0, canvas_height),
    };

    // On the 3D surface, light and shadow hide a 1 px dotted line.
    let in_3d = crate::view_3d::drawing_marks();

    // Fill
    ctx.set_fill_style_str(if in_3d {
        "rgba(110, 180, 255, 0.16)"
    } else {
        "rgba(50, 120, 200, 0.15)"
    });
    ctx.fill_rect(x0, y0, x1 - x0, y1 - y0);

    // Dotted border (distinguishes transient selection from annotations)
    let (line, dash, gap) = if in_3d {
        (2.5, 5.0, 4.0)
    } else {
        (1.0, 1.0, 3.0)
    };
    let _ = ctx.set_line_dash(&js_sys::Array::of2(
        &wasm_bindgen::JsValue::from_f64(dash),
        &wasm_bindgen::JsValue::from_f64(gap),
    ));
    ctx.set_stroke_style_str(if in_3d {
        "rgba(190, 225, 255, 1.0)"
    } else {
        "rgba(120, 190, 255, 0.95)"
    });
    ctx.set_line_width(line);
    ctx.stroke_rect(x0, y0, x1 - x0, y1 - y0);
    let _ = ctx.set_line_dash(&js_sys::Array::new());
}

/// Draw shadow selection boxes one octave higher and lower to highlight harmonics.
/// Only drawn when the selection spans less than 1 octave.
pub fn draw_harmonic_shadows(
    ctx: &CanvasRenderingContext2d,
    selection: &Selection,
    min_freq: f64,
    max_freq: f64,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
) {
    // Need frequency bounds for harmonic shadows
    let (freq_low, freq_high) = match (selection.freq_low, selection.freq_high) {
        (Some(fl), Some(fh)) => (fl, fh),
        _ => return,
    };

    // Only show shadows if selection is less than 1 octave
    if freq_low <= 0.0 || freq_high / freq_low >= 2.0 {
        return;
    }

    let visible_time = (canvas_width / zoom) * time_resolution;
    let start_time = scroll_offset;
    let px_per_sec = canvas_width / visible_time;

    let (left, right) = crate::view_3d::across(canvas_width);
    let x0 = ((selection.time_start - start_time) * px_per_sec).max(left);
    let x1 = ((selection.time_end - start_time) * px_per_sec).min(right);
    if x1 <= x0 {
        return;
    }
    let w = x1 - x0;

    // Set up dashed border style
    let _ = ctx.set_line_dash(&js_sys::Array::of2(
        &wasm_bindgen::JsValue::from_f64(4.0),
        &wasm_bindgen::JsValue::from_f64(4.0),
    ));

    // Octave higher
    let hi_low = freq_low * 2.0;
    let hi_high = freq_high * 2.0;
    if hi_low < max_freq {
        let y0 = freq_to_y(hi_high.min(max_freq), min_freq, max_freq, canvas_height).max(0.0);
        let y1 = freq_to_y(hi_low, min_freq, max_freq, canvas_height).min(canvas_height);
        if y1 > y0 {
            ctx.set_fill_style_str("rgba(50, 120, 200, 0.06)");
            ctx.fill_rect(x0, y0, w, y1 - y0);
            ctx.set_stroke_style_str("rgba(80, 160, 255, 0.3)");
            ctx.set_line_width(1.0);
            ctx.stroke_rect(x0, y0, w, y1 - y0);
        }
    }

    // Octave lower
    let lo_low = freq_low / 2.0;
    let lo_high = freq_high / 2.0;
    {
        let y0 = freq_to_y(lo_high, min_freq, max_freq, canvas_height).max(0.0);
        let y1 =
            freq_to_y(lo_low.max(min_freq), min_freq, max_freq, canvas_height).min(canvas_height);
        if y1 > y0 {
            ctx.set_fill_style_str("rgba(50, 120, 200, 0.06)");
            ctx.fill_rect(x0, y0, w, y1 - y0);
            ctx.set_stroke_style_str("rgba(80, 160, 255, 0.3)");
            ctx.set_line_width(1.0);
            ctx.stroke_rect(x0, y0, w, y1 - y0);
        }
    }

    // Reset dash
    let _ = ctx.set_line_dash(&js_sys::Array::new());
}

/// Draw filter EQ band overlay on the spectrogram.
///
/// Highlights the frequency region of the currently hovered band slider.
/// band: 0=below, 1=selected, 2=harmonics, 3=above
pub fn draw_filter_overlay(
    ctx: &CanvasRenderingContext2d,
    hovered_band: u8,
    freq_low: f64,
    freq_high: f64,
    band_mode: BandMode,
    min_freq: f64,
    max_freq: f64,
    canvas_width: f64,
    canvas_height: f64,
) {
    let harmonics_bounds = harmonics_band_bounds(freq_low, freq_high, band_mode);

    // Determine the frequency range for the hovered band
    let (band_lo, band_hi, color) = match hovered_band {
        0 => (0.0, freq_low, "rgba(255, 80, 80, 0.15)"), // below — red tint
        1 => (freq_low, freq_high, "rgba(80, 255, 120, 0.15)"), // selected — green
        2 if harmonics_bounds.is_some() => {
            let (harmonics_lower, harmonics_upper) = harmonics_bounds.expect("checked is_some");
            (harmonics_lower, harmonics_upper, "rgba(80, 120, 255, 0.15)")
        }
        3 => {
            let lo = harmonics_bounds
                .map(|(_, harmonics_upper)| harmonics_upper)
                .unwrap_or(freq_high);
            (lo, max_freq, "rgba(255, 180, 60, 0.15)") // above — orange
        }
        _ => return,
    };

    let y_top = freq_to_y(band_hi.min(max_freq), min_freq, max_freq, canvas_height).max(0.0);
    let y_bot =
        freq_to_y(band_lo.max(min_freq), min_freq, max_freq, canvas_height).min(canvas_height);

    if y_bot <= y_top {
        return;
    }

    // Fill the band region
    ctx.set_fill_style_str(color);
    let (left, right) = crate::view_3d::across(canvas_width);
    ctx.fill_rect(left, y_top, right - left, y_bot - y_top);

    // Edge lines
    let edge_color = match hovered_band {
        0 => "rgba(255, 80, 80, 0.5)",
        1 => "rgba(80, 255, 120, 0.5)",
        2 => "rgba(80, 120, 255, 0.5)",
        3 => "rgba(255, 180, 60, 0.5)",
        _ => return,
    };
    ctx.set_stroke_style_str(edge_color);
    ctx.set_line_width(1.0);
    for &y in &[y_top, y_bot] {
        ctx.begin_path();
        ctx.move_to(left, y);
        ctx.line_to(right, y);
        ctx.stroke();
    }
}

/// Convert pixel coordinates on the spectrogram canvas to (time, frequency).
pub fn pixel_to_time_freq(
    px_x: f64,
    px_y: f64,
    min_freq: f64,
    max_freq: f64,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
) -> (f64, f64) {
    let visible_time = (canvas_width / zoom) * time_resolution;
    let time = scroll_offset + (px_x / canvas_width) * visible_time;
    let freq =
        crate::canvas::spectrogram_renderer::y_to_freq(px_y, min_freq, max_freq, canvas_height);
    (time, freq)
}

/// Draw notch filter band markers as semi-transparent horizontal overlays.
pub fn draw_notch_bands(
    ctx: &web_sys::CanvasRenderingContext2d,
    min_freq: f64,
    max_freq: f64,
    canvas_height: f64,
    canvas_width: f64,
    bands: &[crate::dsp::notch::NoiseBand],
    notch_enabled: bool,
    hovered_index: Option<usize>,
) {
    let (left, right) = crate::view_3d::across(canvas_width);
    for (band_idx, band) in bands.iter().enumerate() {
        let center = band.center_hz;
        let half_bw = band.bandwidth_hz / 2.0;
        let freq_lo = center - half_bw;
        let freq_hi = center + half_bw;

        // Skip if entirely outside visible range
        if freq_hi < min_freq || freq_lo > max_freq {
            continue;
        }

        let y_top = freq_to_y(freq_hi.min(max_freq), min_freq, max_freq, canvas_height);
        let y_bot = freq_to_y(freq_lo.max(min_freq), min_freq, max_freq, canvas_height);
        let y_center = freq_to_y(center, min_freq, max_freq, canvas_height);
        let band_h = (y_bot - y_top).max(1.0);

        let is_hovered = hovered_index == Some(band_idx);

        let (fill, line, label_color, line_width) = if is_hovered {
            (
                "rgba(255, 220, 40, 0.25)",
                "rgba(255, 220, 40, 0.9)",
                "rgba(255, 240, 100, 1.0)",
                2.0,
            )
        } else if notch_enabled && band.enabled {
            (
                "rgba(255, 40, 40, 0.12)",
                "rgba(255, 60, 60, 0.6)",
                "rgba(255, 100, 100, 0.8)",
                1.0,
            )
        } else {
            (
                "rgba(128, 128, 128, 0.08)",
                "rgba(128, 128, 128, 0.3)",
                "rgba(160, 160, 160, 0.5)",
                1.0,
            )
        };

        // Band fill
        ctx.set_fill_style_str(fill);
        ctx.fill_rect(left, y_top, right - left, band_h);

        // Center line
        ctx.set_stroke_style_str(line);
        ctx.set_line_width(line_width);
        ctx.begin_path();
        ctx.move_to(left, y_center);
        ctx.line_to(right, y_center);
        ctx.stroke();

        // Frequency label
        ctx.set_fill_style_str(label_color);
        ctx.set_font(if is_hovered {
            "bold 11px sans-serif"
        } else {
            "10px sans-serif"
        });
        ctx.set_text_baseline("bottom");
        let label = if center >= 1000.0 {
            format!("{:.1}k", center / 1000.0)
        } else {
            format!("{:.0}", center)
        };
        let (_, seen) = crate::view_3d::seen_at(canvas_width, y_center);
        crate::view_3d::fill_text(ctx, &label, seen - 40.0, y_center - 2.0);
    }
}

/// Which tile cache / fft mode the debug overlay should report on.
#[derive(Clone, Copy, Debug)]
pub enum DebugTileKind {
    /// Normal (or reassigned) magnitude spectrogram tiles — resolves per-LOD
    /// FFT via `FftMode`.
    Magnitude { fft_mode: FftMode },
    /// Flow tiles — same FFT as magnitude but stats come from the flow cache.
    Flow { fft_mode: FftMode },
    /// Resonator tiles — per-LOD bins come from `ResonatorFftMode`.
    Resonators {
        mode: crate::state::ResonatorFftMode,
    },
}

impl DebugTileKind {
    fn label(self) -> &'static str {
        match self {
            Self::Magnitude { .. } => "mag",
            Self::Flow { .. } => "flow",
            Self::Resonators { .. } => "reson",
        }
    }

    fn fft_for_lod(self, lod: u8) -> usize {
        match self {
            Self::Magnitude { fft_mode } | Self::Flow { fft_mode } => fft_mode.fft_for_lod(lod),
            Self::Resonators { mode } => mode.fft_for_lod(lod),
        }
    }
}

/// Draw tile debug overlay: colored borders and LOD labels for each visible tile.
///
/// Shows the ideal LOD tile grid with colors indicating which LOD is actually
/// rendered (ideal vs fallback). Colors: LOD5 = magenta, LOD4 = cyan,
/// LOD3 = green, LOD2 = blue, LOD1 = yellow, LOD0 = orange, missing = red.
pub fn draw_tile_debug_overlay(
    ctx: &CanvasRenderingContext2d,
    viewport_width: f64,
    viewport_height: f64,
    file_id: u64,
    total_cols: usize,
    scroll_col: f64,
    zoom: f64,
    kind: DebugTileKind,
) {
    use crate::canvas::tile_cache::{self, TILE_COLS};

    let cw = viewport_width;
    let ch = viewport_height;
    if total_cols == 0 || zoom <= 0.0 {
        return;
    }

    let ideal_lod = tile_cache::select_lod(zoom);
    let ratio = tile_cache::lod_ratio(ideal_lod);

    let Some((vis_start, vis_end)) =
        crate::canvas::tile_scheduler::visible_columns(scroll_col, cw, zoom, total_cols)
    else {
        return;
    };

    let (first_tile, last_tile) = tile_cache::tiles_over(ideal_lod, vis_start, vis_end);
    let stats = match kind {
        DebugTileKind::Flow { .. } => {
            tile_cache::flow_debug_stats(file_id, ideal_lod, first_tile, last_tile)
        }
        DebugTileKind::Resonators { .. } => {
            tile_cache::resonator_debug_stats(file_id, ideal_lod, first_tile, last_tile)
        }
        DebugTileKind::Magnitude { .. } => {
            tile_cache::magnitude_debug_stats(file_id, ideal_lod, first_tile, last_tile)
        }
    };

    ctx.save();
    ctx.set_line_width(1.0);
    ctx.set_font("11px monospace");
    ctx.set_text_baseline("top");

    for tile_idx in first_tile..=last_tile {
        let tile_lod1_start = tile_idx as f64 * TILE_COLS as f64 / ratio;
        let tile_lod1_end = tile_lod1_start + TILE_COLS as f64 / ratio;

        // Determine which LOD is actually rendered for this tile
        let has_tile = |fi, lod, ti| match kind {
            DebugTileKind::Flow { .. } => tile_cache::get_flow_tile(fi, lod, ti).is_some(),
            DebugTileKind::Resonators { .. } => {
                tile_cache::get_resonator_tile(fi, lod, ti).is_some()
            }
            DebugTileKind::Magnitude { .. } => tile_cache::get_tile(fi, lod, ti).is_some(),
        };
        let (displayed_lod, displayed_tile, lod_label, color) =
            if has_tile(file_id, ideal_lod, tile_idx) {
                let quick = matches!(kind, DebugTileKind::Magnitude { .. })
                    && !tile_cache::has_full_tile(file_id, ideal_lod, tile_idx);
                let label = format!("L{ideal_lod}{}", if quick { "q" } else { "" });
                let c = match ideal_lod {
                    5 => "#f6f",
                    4 => "#0ff",
                    3 => "#0f0",
                    2 => "#48f",
                    1 => "#ff0",
                    0 => "#fa0",
                    _ => "#fff",
                };
                (ideal_lod, tile_idx, label, c)
            } else if match kind {
                DebugTileKind::Flow { .. } => {
                    tile_cache::flow_tile_active(file_id, ideal_lod, tile_idx)
                }
                DebugTileKind::Resonators { .. } => {
                    tile_cache::resonator_tile_active(file_id, ideal_lod, tile_idx)
                }
                DebugTileKind::Magnitude { .. } => {
                    tile_cache::magnitude_tile_active(file_id, ideal_lod, tile_idx)
                }
            } {
                (ideal_lod, tile_idx, "..".to_string(), "#fa0")
            } else {
                // Check fallback LODs
                let mut found = None;
                for fb_lod in (0..ideal_lod).rev() {
                    let (fb_tile, _, _) =
                        tile_cache::fallback_tile_info(ideal_lod, tile_idx, fb_lod);
                    if has_tile(file_id, fb_lod, fb_tile) {
                        found = Some((fb_lod, fb_tile));
                        break;
                    }
                }
                match found {
                    Some((l, ft)) => {
                        let label = format!("L{l}fb");
                        let c = match l {
                            0 => "#fa0",
                            1 => "#ff0",
                            2 => "#48f",
                            3 => "#0f0",
                            4 => "#0ff",
                            _ => "#f6f",
                        };
                        (l, ft, label, c)
                    }
                    None => (255, 0, "--".to_string(), "#f44"),
                }
            };

        // Tile destination rectangle on canvas
        let tile_x_start = (tile_lod1_start - vis_start) * zoom;
        let tile_x_end = (tile_lod1_end - vis_start) * zoom;
        let dx = tile_x_start.max(0.0);
        let dw = (tile_x_end.min(cw) - dx).max(0.0);
        if dw <= 0.0 {
            continue;
        }

        // Draw border
        ctx.set_stroke_style_str(color);
        ctx.stroke_rect(dx + 0.5, 0.5, dw - 1.0, ch - 1.0);

        // Actual per-LOD fft / hop for the current tile source.
        let (res_line, tex_line) = if displayed_lod < tile_cache::NUM_LODS as u8 {
            let cfg = &tile_cache::LOD_CONFIGS[displayed_lod as usize];
            let actual_fft = kind.fft_for_lod(displayed_lod);
            let res = format!("fft={} hop={}", actual_fft, cfg.hop_size);
            // Get tile texture dimensions from the matching cache.
            let tex = match kind {
                DebugTileKind::Flow { .. } => {
                    tile_cache::borrow_flow_tile(file_id, displayed_lod, displayed_tile, |t| {
                        format!("{}x{}px", t.rendered.width, t.rendered.height)
                    })
                }
                DebugTileKind::Resonators { .. } => {
                    tile_cache::borrow_resonator_tile(file_id, displayed_lod, displayed_tile, |t| {
                        format!("{}x{}px", t.rendered.width, t.rendered.height)
                    })
                }
                DebugTileKind::Magnitude { .. } => {
                    tile_cache::borrow_tile(file_id, displayed_lod, displayed_tile, |t| {
                        format!("{}x{}px", t.rendered.width, t.rendered.height)
                    })
                }
            }
            .unwrap_or_else(|| "?".to_string());
            (res, tex)
        } else {
            ("no tile".to_string(), String::new())
        };

        // Draw label background (three lines)
        let label = format!("T{tile_idx} {lod_label}");
        let label_x = dx + 3.0;
        let label_y = 20.0;
        ctx.set_fill_style_str("rgba(0,0,0,0.6)");
        ctx.fill_rect(label_x - 1.0, label_y - 1.0, 100.0, 40.0);

        // Draw label text — line 1: tile id + LOD
        ctx.set_fill_style_str(color);
        let _ = ctx.fill_text(&label, label_x, label_y);
        // Line 2: fft + hop
        ctx.set_fill_style_str("#aaa");
        let _ = ctx.fill_text(&res_line, label_x, label_y + 13.0);
        // Line 3: texture pixel size
        ctx.set_fill_style_str("#888");
        let _ = ctx.fill_text(&tex_line, label_x, label_y + 26.0);
    }

    // Draw telemetry panel in bottom-right so it doesn't overlap tile labels.
    let ideal_hop = tile_cache::LOD_CONFIGS[ideal_lod as usize].hop_size;
    let actual_fft = kind.fft_for_lod(ideal_lod);
    let src_tag = kind.label();
    let used_mb = stats.used_bytes as f64 / 1_048_576.0;
    let max_mb = stats.max_bytes as f64 / 1_048_576.0;
    let headroom_mb = stats.max_bytes.saturating_sub(stats.used_bytes) as f64 / 1_048_576.0;
    let fullness_pct = if stats.max_bytes > 0 {
        stats.used_bytes as f64 * 100.0 / stats.max_bytes as f64
    } else {
        0.0
    };
    let pressure = if fullness_pct >= 95.0 {
        "FULL"
    } else if fullness_pct >= 90.0 {
        "HIGH"
    } else if fullness_pct >= 75.0 {
        "WARM"
    } else {
        "OK"
    };
    let panel_lines = [
        format!("{src_tag} z={zoom:.1} LOD{ideal_lod} fft={actual_fft} hop={ideal_hop}"),
        format!(
            "visible c:{} f:{} m:{}",
            stats.visible_cached, stats.visible_in_flight, stats.visible_missing
        ),
        format!(
            "cache {} / {} tiles",
            stats.total_cached, stats.total_in_flight
        ),
        format!("mem {used_mb:.1} / {max_mb:.0} MB"),
        format!("headroom {headroom_mb:.1} MB  {fullness_pct:.0}%  {pressure}"),
        format!("range T{first_tile}..T{last_tile}"),
    ];
    let label_w = 248.0;
    let label_h = 14.0 * panel_lines.len() as f64 + 6.0;
    let panel_x = cw - label_w - 6.0;
    let panel_y = (ch - label_h - 6.0).max(3.0);
    ctx.set_fill_style_str("rgba(0,0,0,0.6)");
    ctx.fill_rect(panel_x, panel_y, label_w, label_h);
    for (idx, line) in panel_lines.iter().enumerate() {
        let color = if idx == 1 && stats.visible_missing > 0 {
            "#f88"
        } else if idx == 4 {
            match pressure {
                "FULL" => "#f66",
                "HIGH" => "#fa0",
                "WARM" => "#fd6",
                _ => "#9f9",
            }
        } else {
            "#fff"
        };
        ctx.set_fill_style_str(color);
        let _ = ctx.fill_text(line, panel_x + 4.0, panel_y + 3.0 + idx as f64 * 14.0);
    }

    ctx.restore();
}

/// Draw saved annotation selections as semi-transparent overlays.
pub fn draw_annotations(
    ctx: &web_sys::CanvasRenderingContext2d,
    annotation_set: &crate::annotations::AnnotationSet,
    selected_ids: &[AnnotationId],
    hover_handle: Option<(&AnnotationId, ResizeHandlePosition)>,
    min_freq: f64,
    max_freq: f64,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
    is_mobile: bool,
    annotations_focused: bool,
    // Height of anything drawn across the top of the view (the BirdNET label
    // strip). Annotation labels start below it, so the two sets of labels
    // are not drawn on top of each other.
    label_top: f64,
) {
    let visible_time = (canvas_width / zoom) * time_resolution;
    let start_time = scroll_offset;
    let px_per_sec = canvas_width / visible_time;
    let (left, right) = crate::view_3d::across(canvas_width);

    for annotation in &annotation_set.annotations {
        let sel = match &annotation.kind {
            crate::annotations::AnnotationKind::Region(s) => s,
            _ => continue,
        };

        // None when it is completely outside the picture.
        let x0 = ((sel.time_start - start_time) * px_per_sec).max(left);
        let x1 = ((sel.time_end - start_time) * px_per_sec).min(right);
        if x1 <= x0 {
            continue;
        }

        let (y0, y1) = match (sel.freq_high, sel.freq_low) {
            (Some(fh), Some(fl)) => {
                let y0 = freq_to_y(fh, min_freq, max_freq, canvas_height).max(0.0);
                let y1 = freq_to_y(fl, min_freq, max_freq, canvas_height).min(canvas_height);
                if y1 <= y0 {
                    continue;
                }
                (y0, y1)
            }
            _ => (0.0, canvas_height),
        };

        let is_selected = selected_ids.contains(&annotation.id);

        // Fill with dark-top → transparent gradient (distinguishes annotations from transient selection)
        let grad = ctx.create_linear_gradient(x0, y0, x0, y1);
        let (top_stop, bot_stop) = if is_selected {
            ("rgba(230, 170, 60, 0.42)", "rgba(230, 170, 60, 0.00)")
        } else {
            ("rgba(70, 220, 140, 0.32)", "rgba(70, 220, 140, 0.00)")
        };
        let _ = grad.add_color_stop(0.0, top_stop);
        let _ = grad.add_color_stop(1.0, bot_stop);
        ctx.set_fill_style_canvas_gradient(&grad);
        ctx.fill_rect(x0, y0, x1 - x0, y1 - y0);

        // Solid border
        let stroke_color = if is_selected {
            "rgba(255, 200, 80, 0.9)"
        } else {
            "rgba(100, 230, 160, 0.75)"
        };
        ctx.set_stroke_style_str(stroke_color);
        ctx.set_line_width(if crate::view_3d::drawing_marks() {
            2.0
        } else {
            1.0
        });
        ctx.stroke_rect(x0, y0, x1 - x0, y1 - y0);

        // Label
        if let Some(ref label) = sel.label {
            let is_default = annotation.label_default.unwrap_or(false);
            let font = if is_default {
                "italic 11px monospace"
            } else {
                "11px monospace"
            };
            ctx.set_font(font);
            let label_color = if is_default {
                "rgba(170, 200, 185, 0.55)"
            } else {
                "rgba(210, 255, 220, 0.9)"
            };
            ctx.set_fill_style_str(label_color);
            // A selected annotation has its "...", play and Zoom buttons in
            // this corner, 4 px in from it.
            let label_inset = if is_selected && annotations_focused {
                use crate::components::item_play::{play_button_width, BTN_GAP, BTN_SIZE};
                let play = annotation.play.filter(|_| selected_ids.len() == 1);
                4.0 + BTN_SIZE + BTN_GAP + play_button_width(play) + BTN_GAP + BTN_SIZE + 4.0
            } else {
                3.0
            };
            // The call detector adds annotations by the hundred, often far
            // narrower than their labels, so their labels would pile up on
            // each other. Draw those only when the label fits inside the box.
            let fits = !crate::call_annotations::is_from_detector(annotation)
                || ctx
                    .measure_text(label)
                    .map(|m| label_inset + m.width() <= x1 - x0)
                    .unwrap_or(false);
            if fits {
                // At the edge of the view for one that starts before it.
                let label_x = x0.max(crate::view_3d::seen_at(canvas_width, y0).0);
                crate::view_3d::fill_text_beside(
                    ctx,
                    label,
                    (label_x, y0.max(label_top)),
                    (label_inset, 12.0),
                );
            }
        }

        // Resize handles for selected annotations (only when annotations have focus and not locked)
        if is_selected && annotations_focused && !sel.is_locked() {
            let handles = crate::canvas::hit_test::get_annotation_handle_positions(
                sel.time_start,
                sel.time_end,
                sel.freq_low,
                sel.freq_high,
                scroll_offset,
                time_resolution,
                zoom,
                canvas_width,
                min_freq,
                max_freq,
                canvas_height,
            );

            for (pos, hx, hy) in &handles {
                let is_hovered = hover_handle
                    .as_ref()
                    .is_some_and(|(hid, hp)| **hid == annotation.id && *hp == *pos);

                let size = if is_hovered {
                    if is_mobile {
                        8.0
                    } else {
                        4.0
                    }
                } else if is_mobile {
                    6.0
                } else {
                    3.0
                };

                let fill = if is_hovered {
                    "rgba(255, 220, 100, 1.0)"
                } else {
                    "rgba(255, 200, 80, 0.9)"
                };

                ctx.set_fill_style_str(fill);
                ctx.fill_rect(hx - size, hy - size, size * 2.0, size * 2.0);
                ctx.set_stroke_style_str("rgba(180, 120, 20, 0.9)");
                ctx.set_line_width(1.0);
                ctx.stroke_rect(hx - size, hy - size, size * 2.0, size * 2.0);
            }
        }
    }
}

/// Outline the regions an "Annotate Calls and Trains" choice would add, while
/// the pointer is over that choice. White dashed boxes over a dark edge, so
/// they read as not yet added: detections are green or dashed grey, the
/// selection is dotted blue, and annotations are filled green. Trains get
/// longer dashes than calls, and the calls nested in a train sit inside it.
#[allow(clippy::too_many_arguments)]
pub fn draw_annotate_preview(
    ctx: &CanvasRenderingContext2d,
    regions: &[crate::call_annotations::PlannedRegion],
    min_freq: f64,
    max_freq: f64,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
) {
    use crate::call_annotations::RegionSource;
    if regions.is_empty() || max_freq <= min_freq {
        return;
    }
    let visible_time = (canvas_width / zoom) * time_resolution;
    let px_per_sec = canvas_width / visible_time;
    let x_of = |t: f64| (t - scroll_offset) * px_per_sec;
    let (left, right) = crate::view_3d::across(canvas_width);
    // Same as `draw_calls`: a 2 ms call is under a pixel wide when zoomed out.
    const MIN_BOX_PX: f64 = 2.0;
    let train_dashes = js_sys::Array::of2(&6.0.into(), &3.0.into());
    let call_dashes = js_sys::Array::of2(&3.0.into(), &2.0.into());

    ctx.save();
    for r in regions {
        if x_of(r.time_end) < left || x_of(r.time_start) > right {
            continue;
        }
        let x0 = x_of(r.time_start).max(left);
        let x1 = x_of(r.time_end).min(right).max(x0 + MIN_BOX_PX);
        let y0 =
            freq_to_y(r.freq_high, min_freq, max_freq, canvas_height).clamp(0.0, canvas_height);
        let y1 = freq_to_y(r.freq_low, min_freq, max_freq, canvas_height).clamp(0.0, canvas_height);
        if y1 <= y0 {
            continue;
        }
        let is_train = matches!(r.source, RegionSource::Train(_));
        if is_train {
            ctx.set_fill_style_str("rgba(255, 255, 255, 0.07)");
            ctx.fill_rect(x0, y0, x1 - x0, y1 - y0);
        }
        // A solid dark edge under the dashes, so the white shows on light
        // colour maps and the gaps between dashes are not lost on dark ones.
        let _ = ctx.set_line_dash(&js_sys::Array::new());
        ctx.set_stroke_style_str("rgba(0, 0, 0, 0.55)");
        ctx.set_line_width(3.0);
        ctx.stroke_rect(x0, y0, x1 - x0, y1 - y0);
        let _ = ctx.set_line_dash(if is_train {
            &train_dashes
        } else {
            &call_dashes
        });
        ctx.set_stroke_style_str("rgba(255, 255, 255, 0.95)");
        ctx.set_line_width(if is_train { 1.5 } else { 1.0 });
        ctx.stroke_rect(x0, y0, x1 - x0, y1 - y0);
    }
    ctx.restore();
}

/// Style for a time-position marker drawn as a vertical line + optional label.
#[derive(Clone, Copy, PartialEq)]
pub enum TimeMarkerStyle {
    /// File-embedded (WAV cue, M4A chapter) — muted cyan dashed line.
    FileEmbedded,
    /// User annotation marker — warm yellow dashed line.
    Annotation,
}

impl TimeMarkerStyle {
    fn stroke(self) -> &'static str {
        match self {
            Self::FileEmbedded => "rgba(120, 200, 220, 0.72)",
            Self::Annotation => "rgba(255, 210, 90, 0.85)",
        }
    }
    fn label_bg(self) -> &'static str {
        match self {
            Self::FileEmbedded => "rgba(20, 45, 55, 0.78)",
            Self::Annotation => "rgba(60, 45, 10, 0.85)",
        }
    }
    fn label_fg(self) -> &'static str {
        match self {
            Self::FileEmbedded => "rgba(200, 235, 245, 0.95)",
            Self::Annotation => "rgba(255, 230, 160, 0.95)",
        }
    }
}

/// Draw vertical dashed lines at a list of timestamps, with optional labels
/// at the top of the canvas. Used for WAV cue points, M4A chapters, and
/// user-created annotation markers. All inputs share the same time/zoom
/// coordinate system as the spectrogram/waveform Effects.
pub fn draw_time_marker_lines(
    ctx: &CanvasRenderingContext2d,
    markers: &[(f64, Option<String>)],
    style: TimeMarkerStyle,
    scroll_offset: f64,
    time_resolution: f64,
    zoom: f64,
    canvas_width: f64,
    canvas_height: f64,
) {
    if markers.is_empty() || canvas_width <= 0.0 || canvas_height <= 0.0 {
        return;
    }
    let visible_time = (canvas_width / zoom) * time_resolution;
    if visible_time <= 0.0 {
        return;
    }
    let px_per_sec = canvas_width / visible_time;
    // The labels are at the top.
    let (left, right) = crate::view_3d::seen_at(canvas_width, 0.0);

    let dash = js_sys::Array::new();
    dash.push(&wasm_bindgen::JsValue::from_f64(5.0));
    dash.push(&wasm_bindgen::JsValue::from_f64(4.0));

    ctx.save();
    ctx.set_stroke_style_str(style.stroke());
    ctx.set_line_width(1.0);
    let _ = ctx.set_line_dash(&dash);
    ctx.set_font("11px system-ui, -apple-system, sans-serif");

    for (time, label) in markers {
        let x = (time - scroll_offset) * px_per_sec;
        if x < left || x > right {
            continue;
        }

        ctx.begin_path();
        ctx.move_to(x + 0.5, 0.0);
        ctx.line_to(x + 0.5, canvas_height);
        ctx.stroke();

        if let Some(label) = label.as_ref().filter(|s| !s.is_empty()) {
            let tm = ctx.measure_text(label).ok();
            let text_w = tm.as_ref().map(|m| m.width()).unwrap_or(0.0);
            let pad_x = 4.0;
            let box_w = text_w + pad_x * 2.0;
            let box_h = 15.0;
            // Place label to the right of the line; if clipped, flip to the left.
            let box_x = if x + 2.0 + box_w <= right {
                x + 2.0
            } else {
                (x - 2.0 - box_w).max(left)
            };
            let text_x = box_x + pad_x;
            ctx.set_fill_style_str(style.label_bg());
            ctx.fill_rect(box_x, 2.0, box_w, box_h);
            ctx.set_fill_style_str(style.label_fg());
            crate::view_3d::fill_text(ctx, label, text_x, 13.0);
        }
    }

    let _ = ctx.set_line_dash(&js_sys::Array::new());
    ctx.restore();
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_low_stretch_gives_way_to_the_times_its_neighbour_is_heard() {
        let span = |start_s: f64, end_s: f64, low: bool, heard: &[(f64, f64)]| super::StripSpan {
            start_s,
            end_s,
            name: String::new(),
            confidence: String::new(),
            low,
            colour: None,
            noise: false,
            inner_bounds: vec![(start_s + end_s) / 2.0],
            heard: heard.to_vec(),
            unlikely: false,
        };
        let mut row = vec![
            span(0.0, 2.25, false, &[(1.0, 1.3), (2.6, 3.0)]),
            span(2.25, 3.75, true, &[]),
            span(3.75, 5.25, false, &[(3.0, 3.3)]),
            span(5.25, 6.75, false, &[(4.7, 5.0)]),
        ];
        super::low_gives_way(&mut row);
        let ends: Vec<_> = row.iter().map(|s| (s.start_s, s.end_s)).collect();
        // Nothing is left of the low one. A listed one keeps its place.
        assert_eq!(ends, [(0.0, 3.0), (3.0, 5.25), (5.25, 6.75)]);
        assert_eq!(row[1].inner_bounds, [4.5]);
    }

    #[test]
    fn a_flag_block_that_starts_below_the_view_is_drawn() {
        let spans = |min, max, step| -> Vec<(f64, f64)> {
            super::flag_blocks(min, max, step)
                .iter()
                .map(|b| (b.lo, b.hi))
                .collect()
        };
        assert_eq!(
            spans(2_100.0, 3_800.0, 1_000.0),
            [(2_000.0, 3_000.0), (3_000.0, 3_800.0)]
        );
        // A view inside one block, and one that starts at a division.
        assert_eq!(spans(2_100.0, 2_600.0, 1_000.0), [(2_000.0, 2_600.0)]);
        assert_eq!(spans(3_000.0, 3_800.0, 1_000.0), [(3_000.0, 3_800.0)]);
        assert_eq!(
            spans(43_000.0, 65_000.0, 10_000.0),
            [
                (40_000.0, 50_000.0),
                (50_000.0, 60_000.0),
                (60_000.0, 65_000.0)
            ]
        );
        // Blocks of 1 kHz below 20 kHz, and no gap or overlap there.
        assert_eq!(
            spans(18_500.0, 42_000.0, 10_000.0),
            [
                (20_000.0, 30_000.0),
                (30_000.0, 40_000.0),
                (40_000.0, 42_000.0),
                (18_000.0, 19_000.0),
                (19_000.0, 20_000.0)
            ]
        );
        // The lowest block starts at 0 Hz, for both kinds of division.
        assert_eq!(
            spans(0.0, 2_500.0, 1_000.0),
            [(0.0, 1_000.0), (1_000.0, 2_000.0), (2_000.0, 2_500.0)]
        );
        assert_eq!(
            spans(400.0, 2_500.0, 5_000.0),
            [(0.0, 1_000.0), (1_000.0, 2_000.0), (2_000.0, 2_500.0)]
        );
    }

    #[test]
    fn freq_divisions_stay_a_label_apart_on_a_file_read_at_mhz() {
        // Ranges of an ordinary bat recording keep their steps.
        assert_eq!(freq_div_interval(4_000.0, 400.0), 1_000.0);
        assert_eq!(freq_div_interval(24_000.0, 400.0), 5_000.0);
        assert_eq!(freq_div_interval(192_000.0, 400.0), 10_000.0);
        assert_eq!(freq_div_interval(250_000.0, 400.0), 10_000.0);
        // 44.1 kHz corrected for x256: 0 to 5.6448 MHz.
        assert_eq!(freq_div_interval(5_644_800.0, 400.0), 500_000.0);
        // 48 kHz corrected for x20: 0 to 480 kHz.
        assert_eq!(freq_div_interval(480_000.0, 400.0), 20_000.0);
    }

    use super::*;

    #[test]
    fn the_combs_handle_is_under_its_label() {
        use crate::dsp::heterodyne::CombTuning;
        // 16.5 to 96.5 kHz in bands of 8 kHz.
        let bands =
            CombBands::covering(16_000.0, 96_000.0, 192_000, CombTuning::default()).unwrap();
        let at = |view| {
            let knob = comb_knob(bands, view).map(|(_, hz)| hz);
            (knob, labelled_band(bands, view).map(|(_, edges)| edges))
        };
        assert_eq!(
            at((0.0, 96_000.0)),
            (Some(24_500.0), Some((24_500.0, 32_500.0)))
        );
        // Zoomed in: the lowest edge between two whole bands.
        assert_eq!(
            at((30_000.0, 60_000.0)),
            (Some(40_500.0), Some((40_500.0, 48_500.0)))
        );
        // Too few whole bands for a handle.
        assert_eq!(at((26_000.0, 36_000.0)), (None, Some((24_500.0, 32_500.0))));
        assert_eq!(at((0.0, 10_000.0)), (None, None));
    }

    #[test]
    fn freq_labels_near_the_top_go_below_their_line() {
        assert_eq!(freq_label_bottom(100.0, FREQ_LABEL_BOX_H), 98.0);
        // Exactly room above the line.
        assert_eq!(freq_label_bottom(16.0, FREQ_LABEL_BOX_H), 14.0);
        // One pixel short: below the line instead.
        assert_eq!(freq_label_bottom(15.0, FREQ_LABEL_BOX_H), 31.0);
        assert_eq!(freq_label_bottom(5.0, MINOR_LABEL_H), 17.0);
    }
}

/// The dashed line where Play starts from, drawn while stopped with the Hand
/// tool. Tracks the playhead position and the Play button's start setting.
/// `width` and `height` are the data area's size, and its left edge is x 0.
pub fn draw_play_mark(
    ctx: &CanvasRenderingContext2d,
    state: &crate::state::AppState,
    width: f64,
    height: f64,
    scroll: f64,
    visible_time: f64,
) {
    use crate::state::store_fields::*;
    use leptos::prelude::*;
    if state.here_fraction().is_none() || visible_time <= 0.0 {
        return;
    }
    let time = state.play_mark_time(scroll, visible_time);
    state.playback.from_here_time().set(time);
    let x = (time - scroll) / visible_time * width;
    ctx.set_stroke_style_str("rgba(100, 160, 255, 0.35)");
    ctx.set_line_width(1.5);
    let _ = ctx.set_line_dash(&js_sys::Array::of2(
        &wasm_bindgen::JsValue::from_f64(4.0),
        &wasm_bindgen::JsValue::from_f64(3.0),
    ));
    ctx.begin_path();
    ctx.move_to(x, 0.0);
    ctx.line_to(x, height);
    ctx.stroke();
    let _ = ctx.set_line_dash(&js_sys::Array::new());
}
