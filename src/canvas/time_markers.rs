use crate::format_time;
use web_sys::CanvasRenderingContext2d;

// ── Time scale ────────────────────────────────────────────────────────────

/// Seconds between labelled ticks, and between the small ticks that divide
/// them into round parts.
const TICK_INTERVALS: &[(f64, f64)] = &[
    (0.0001, 0.00002),
    (0.0002, 0.00005),
    (0.0005, 0.0001),
    (0.001, 0.0002),
    (0.002, 0.0005),
    (0.005, 0.001),
    (0.01, 0.002),
    (0.02, 0.005),
    (0.05, 0.01),
    (0.1, 0.02),
    (0.2, 0.05),
    (0.5, 0.1),
    (1.0, 0.2),
    (2.0, 0.5),
    (5.0, 1.0),
    (10.0, 2.0),
    (30.0, 5.0),
    (MINUTE, 10.0),
    (2.0 * MINUTE, 30.0),
    (5.0 * MINUTE, MINUTE),
    (10.0 * MINUTE, 2.0 * MINUTE),
    (30.0 * MINUTE, 5.0 * MINUTE),
    (HOUR, 10.0 * MINUTE),
    (2.0 * HOUR, 30.0 * MINUTE),
    (6.0 * HOUR, HOUR),
    (12.0 * HOUR, 2.0 * HOUR),
    (24.0 * HOUR, 6.0 * HOUR),
];

const MINUTE: f64 = 60.0;
const HOUR: f64 = 3600.0;

/// Least distance between labelled ticks, px. The widest usual label
/// ("10h30m00s") is about 55 px.
const LABEL_SPACING_PX: f64 = 100.0;

/// Configuration for clock-time display on the timeline.
#[derive(Clone, Copy, Debug)]
pub struct ClockTimeConfig {
    /// Recording start time as milliseconds since Unix epoch.
    pub recording_start_epoch_ms: f64,
}

/// Format a clock time (epoch ms + file offset) as HH:MM:SS with sub-second precision.
fn format_clock_time(epoch_ms: f64, file_offset_secs: f64, interval: f64) -> String {
    let total_ms = epoch_ms + file_offset_secs * 1000.0;
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(total_ms));
    let h = date.get_hours();
    let m = date.get_minutes();
    let s = date.get_seconds();
    let ms = date.get_milliseconds();

    if interval >= 1.0 {
        format!("{:02}:{:02}:{:02}", h, m, s)
    } else if interval >= 0.1 {
        format!("{:02}:{:02}:{:02}.{}", h, m, s, ms / 100)
    } else if interval >= 0.01 {
        format!("{:02}:{:02}:{:02}.{:02}", h, m, s, ms / 10)
    } else {
        format!("{:02}:{:02}:{:02}.{:03}", h, m, s, ms)
    }
}

/// Format a full datetime string for tooltip display, including the source.
///
/// `source` should describe where the timestamp came from, e.g.
/// "GUANO Timestamp" or "File modified date".
pub fn format_clock_time_full(epoch_ms: f64, file_offset_secs: f64, source: &str) -> String {
    let total_ms = epoch_ms + file_offset_secs * 1000.0;
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(total_ms));
    let tz_offset_min = date.get_timezone_offset(); // positive = west of UTC
    let tz_h = -(tz_offset_min / 60.0).trunc() as i32;
    let tz_m = (tz_offset_min.abs() % 60.0) as u32;
    let tz_sign = if tz_h >= 0 { "+" } else { "-" };

    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} UTC{}{:02}:{:02} ({})",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date(),
        date.get_hours(),
        date.get_minutes(),
        date.get_seconds(),
        date.get_milliseconds(),
        tz_sign,
        tz_h.unsigned_abs(),
        tz_m,
        source,
    )
}

// ── Key marker logic ─────────────────────────────────────────────────────

/// Determine a "key interval" — a larger, rounder interval for primary labels.
/// When zoomed in with sub-second ticks deep into a file, key markers appear at
/// round second/minute boundaries while intermediate ticks show "+X ms" offsets.
fn key_interval_for(interval: f64) -> f64 {
    if interval >= 1.0 {
        return interval;
    }
    let min_key = (interval * 5.0).max(1.0);
    TICK_INTERVALS
        .iter()
        .map(|t| t.0)
        .find(|&i| i >= min_key)
        .unwrap_or(interval)
}

/// Returns true if `t` falls on a key interval boundary.
fn is_key_tick(t: f64, key_interval: f64) -> bool {
    let remainder = (t % key_interval).abs();
    remainder < key_interval * 0.001 || (key_interval - remainder) < key_interval * 0.001
}

// ── Drawing ──────────────────────────────────────────────────────────────

/// Draw time tick marks and labels along the bottom of a canvas.
///
/// When `show_clock_time` is true and a `ClockTimeConfig` is provided, labels
/// display wall-clock time (HH:MM:SS) instead of file-relative time.
///
/// When zoomed in with sub-second tick intervals and the view is deep into the
/// file (>10 s), a key-marker system kicks in: "round" boundaries (e.g. every
/// second) get prominent absolute labels while intermediate ticks show compact
/// relative offsets like "+50 ms". With two or more key ticks on screen, each
/// offset counts from the key tick before it; with only one, ticks before it
/// count down to it ("−200 ms") so every offset refers to a visible label.
pub fn draw_time_markers(
    ctx: &CanvasRenderingContext2d,
    scroll_offset: f64,
    visible_time: f64,
    canvas_width: f64,
    canvas_height: f64,
    duration: f64,
    clock: Option<ClockTimeConfig>,
    show_clock_time: bool,
    time_scale: f64,
) {
    draw_time_markers_styled(
        ctx,
        scroll_offset,
        visible_time,
        canvas_width,
        canvas_height,
        duration,
        clock,
        show_clock_time,
        time_scale,
        TimeLabelStyle::default(),
    );
}

/// The colour of the tick labels and how far right they may reach.
#[derive(Clone, Copy)]
pub struct TimeLabelStyle {
    /// "r,g,b" of the label text.
    pub rgb: &'static str,
    /// Labels that would reach past this x are left out. `None` means the
    /// canvas width. The time strip keeps its right end clear for a note.
    pub labels_end_x: Option<f64>,
}

impl Default for TimeLabelStyle {
    fn default() -> Self {
        Self {
            rgb: crate::heard_axis::RECORDING_RGB,
            labels_end_x: None,
        }
    }
}

/// Seconds between labelled ticks and between small ticks: the smallest nice
/// intervals that keep labels at least [`LABEL_SPACING_PX`] apart.
fn tick_intervals(px_per_sec: f64) -> (f64, f64) {
    let min_interval = LABEL_SPACING_PX / px_per_sec;
    TICK_INTERVALS
        .iter()
        .copied()
        .find(|t| t.0 >= min_interval)
        .unwrap_or_else(|| {
            let day = 24.0 * HOUR;
            let days = (min_interval / day).ceil();
            (days * day, day)
        })
}

/// The x of each labelled tick that [`draw_time_markers`] draws, for lines
/// across the 3D spectrogram.
pub fn labelled_ticks_x(
    scroll_offset: f64,
    visible_time: f64,
    canvas_width: f64,
    duration: f64,
    time_scale: f64,
) -> Vec<f64> {
    if visible_time <= 0.0 || canvas_width <= 0.0 {
        return Vec::new();
    }
    let px_per_sec = canvas_width / (visible_time * time_scale);
    let (interval, _) = tick_intervals(px_per_sec);
    let start = scroll_offset * time_scale;
    let end = ((scroll_offset + visible_time).min(duration)) * time_scale;
    let first = (start / interval).ceil().max(0.0) as u64;
    let last = (end / interval).floor();
    if last < first as f64 {
        return Vec::new();
    }
    (first..=last as u64)
        .map(|n| (n as f64 * interval - start) * px_per_sec)
        .collect()
}

/// [`draw_time_markers`] with the label colour and right limit given.
pub fn draw_time_markers_styled(
    ctx: &CanvasRenderingContext2d,
    scroll_offset: f64,
    visible_time: f64,
    canvas_width: f64,
    canvas_height: f64,
    duration: f64,
    clock: Option<ClockTimeConfig>,
    show_clock_time: bool,
    time_scale: f64,
    style: TimeLabelStyle,
) {
    let label_rgb = style.rgb;
    let labels_end_x = style.labels_end_x.unwrap_or(canvas_width);
    if visible_time <= 0.0 || canvas_width <= 0.0 {
        return;
    }

    // Scale times for display (e.g. TE mode: labels show expanded time)
    let scaled_visible = visible_time * time_scale;
    let scaled_scroll = scroll_offset * time_scale;
    let scaled_duration = duration * time_scale;

    let px_per_sec = canvas_width / scaled_visible;

    let (interval, minor_interval) = tick_intervals(px_per_sec);

    let end_time = (scaled_scroll + scaled_visible).min(scaled_duration);

    // Only use ms format when the max visible time is ≤ 100 ms; otherwise
    // prefer seconds ("0.5s" instead of "500 ms").
    let use_ms = end_time <= 0.1;

    // Key marker system: when sub-second ticks are deep into the file,
    // use primary/secondary label hierarchy
    let key_interval = key_interval_for(interval);
    let first_tick = (scaled_scroll / interval).ceil() * interval;
    let use_relative = interval < 1.0 && first_tick > 10.0;
    let use_clock = show_clock_time && clock.is_some();
    // The only key tick on screen, if there is exactly one.
    let lone_key = {
        let first_key = (scaled_scroll / key_interval - 1e-9).ceil();
        let last_key = (end_time / key_interval + 1e-9).floor();
        (last_key == first_key).then_some(first_key * key_interval)
    };

    // ── Minor ticks (no labels) ──
    let minor_px = minor_interval * px_per_sec;
    if minor_px >= 4.0 {
        let first_minor = (scaled_scroll / minor_interval).ceil() * minor_interval;
        ctx.set_stroke_style_str("rgba(255,255,255,0.15)");
        ctx.set_line_width(1.0);
        let mut t = first_minor;
        while t <= end_time + minor_interval * 0.5 {
            // Skip major-tick positions
            if ((t / interval).round() * interval - t).abs() < minor_interval * 0.01 {
                t += minor_interval;
                continue;
            }
            let x = (t - scaled_scroll) * px_per_sec;
            if x >= 0.0 && x <= canvas_width {
                ctx.begin_path();
                ctx.move_to(x, canvas_height - 6.0);
                ctx.line_to(x, canvas_height);
                ctx.stroke();
            }
            t += minor_interval;
        }
    }

    // ── Major ticks + labels ──
    let tick_h = 12.0;
    let key_tick_h = 16.0;
    ctx.set_text_baseline("bottom");

    let mut key_drawn = false;

    let mut t = first_tick;
    while t <= end_time + interval * 0.01 {
        let x = (t - scaled_scroll) * px_per_sec;
        if x >= 0.0 && x <= canvas_width {
            let is_key = !use_relative || is_key_tick(t, key_interval);
            if is_key {
                key_drawn = true;
            }
            let current_tick_h = if use_relative && is_key {
                key_tick_h
            } else {
                tick_h
            };

            // Bottom tick
            let tick_alpha = if is_key { "0.5" } else { "0.3" };
            ctx.set_stroke_style_str(&format!("rgba(255,255,255,{})", tick_alpha));
            ctx.set_line_width(1.0);
            ctx.begin_path();
            ctx.move_to(x, canvas_height - current_tick_h);
            ctx.line_to(x, canvas_height);
            ctx.stroke();

            // Subtle top tick
            ctx.set_stroke_style_str("rgba(255,255,255,0.10)");
            ctx.begin_path();
            ctx.move_to(x, 0.0);
            ctx.line_to(x, 4.0);
            ctx.stroke();

            // Label
            let label = if use_clock {
                let clk = clock.unwrap();
                format_clock_time(clk.recording_start_epoch_ms, t, interval)
            } else if use_relative && !is_key {
                let reference =
                    lone_key.unwrap_or_else(|| (t / key_interval).floor() * key_interval);
                format_time::format_relative_label(t - reference, interval)
            } else {
                format_time::format_time_label(t, interval, use_ms)
            };

            if label.is_empty() {
                t += interval;
                continue;
            }

            let font = if use_relative && is_key {
                "bold 10px sans-serif"
            } else {
                "10px sans-serif"
            };
            ctx.set_font(font);

            if let Ok(metrics) = ctx.measure_text(&label) {
                let tw = metrics.width();
                let lx = x + 3.0;
                if lx + tw < labels_end_x - 2.0 {
                    let label_top = label_top(canvas_height, current_tick_h);
                    // Dark background for readability
                    ctx.set_fill_style_str("rgba(0,0,0,0.6)");
                    ctx.fill_rect(lx - 1.0, label_top, tw + 2.0, LABEL_H);
                    // Text with emphasis for key markers
                    let text_alpha = if use_relative && is_key { "0.9" } else { "0.7" };
                    ctx.set_fill_style_str(&format!("rgba({label_rgb},{text_alpha})"));
                    let _ = ctx.fill_text(&label, lx, label_top + LABEL_H - 1.0);
                }
            }
        }
        t += interval;
    }

    // ── Guarantee at least one key marker is always visible ──
    // When using relative labels and no key tick fell in the visible range,
    // draw the nearest preceding key tick's label pinned to the left edge.
    if use_relative && !key_drawn && !use_clock {
        let preceding_key = (scaled_scroll / key_interval).floor() * key_interval;
        if preceding_key >= 0.0 {
            let label =
                format_time::format_time_label(preceding_key, key_interval.max(interval), use_ms);
            ctx.set_font("bold 10px sans-serif");
            if let Ok(metrics) = ctx.measure_text(&label) {
                let tw = metrics.width();
                let lx = 3.0;
                if lx + tw < labels_end_x - 2.0 {
                    let label_top = label_top(canvas_height, key_tick_h);
                    ctx.set_fill_style_str("rgba(0,0,0,0.75)");
                    ctx.fill_rect(lx - 1.0, label_top, tw + 2.0, LABEL_H);
                    ctx.set_fill_style_str(&format!("rgba({label_rgb},0.9)"));
                    let _ = ctx.fill_text(&label, lx, label_top + LABEL_H - 1.0);
                }
            }
            // Draw the key tick line at left edge
            ctx.set_stroke_style_str("rgba(255,255,255,0.5)");
            ctx.set_line_width(1.0);
            ctx.begin_path();
            ctx.move_to(0.0, canvas_height - key_tick_h);
            ctx.line_to(0.0, canvas_height);
            ctx.stroke();
        }
    }

    ctx.set_text_baseline("alphabetic"); // reset
    ctx.set_font("10px sans-serif"); // reset
}

/// Height of a tick label's background box, px.
const LABEL_H: f64 = 12.0;

/// Top of a tick label's box: just above its tick, but never above the
/// canvas top. The time gutter is only 24 px tall, so the label of a tall
/// key tick would otherwise be cut off.
fn label_top(canvas_height: f64, tick_h: f64) -> f64 {
    (canvas_height - tick_h - LABEL_H).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_have_room_at_any_length() {
        // 10 ms to 60 days, in a strip 1850 px wide and one 360 px wide.
        for width in [1850.0, 360.0] {
            let mut secs = 0.01;
            while secs < 60.0 * 24.0 * HOUR {
                let (label, small) = tick_intervals(width / secs);
                assert!(label * width / secs >= LABEL_SPACING_PX, "{secs} s");
                let parts = label / small;
                assert!((parts - parts.round()).abs() < 1e-6 && parts >= 1.0);
                secs *= 1.3;
            }
        }
    }

    #[test]
    fn a_ten_hour_file_has_a_label_each_hour() {
        let file = 10.5 * HOUR;
        assert_eq!(tick_intervals(1850.0 / file).0, HOUR);
        assert_eq!(labelled_ticks_x(0.0, file, 1850.0, file, 1.0).len(), 11);
    }
}
