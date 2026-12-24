//! The power spectrum's chart: the curve, its peaks, the HFR band with its
//! marked peak, the readout under the pointer, and the double-click that sets
//! the HFR band around a peak.

use super::{hex_to_rgba, peak_color};
use crate::canvas::overlays::BAND_RGB;
use crate::dsp::psd::{self, PsdPeak, PsdResult};
use crate::format_units::khz;
use crate::listen;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Height of the chart in CSS px, as in `.psd-chart-stage`.
const HEIGHT: f64 = 200.0;
const MARGIN_LEFT: f64 = 36.0;
const MARGIN_RIGHT: f64 = 8.0;
const MARGIN_TOP: f64 = 18.0;
const MARGIN_BOTTOM: f64 = 24.0;

/// Lowest frequency on the logarithmic axis.
const MIN_LOG_HZ: f64 = 100.0;

/// How far sideways from a peak, in CSS px, a double-click still means it.
const REACH_PX: f64 = 12.0;

/// Where frequencies and levels are on the chart, in CSS px.
#[derive(Clone, Copy, Debug)]
struct Axes {
    width: f64,
    nyquist: f64,
    db_min: f64,
    db_max: f64,
    log: bool,
}

impl Axes {
    /// None when the spectrum has nothing to draw.
    fn new(psd: &PsdResult, width: f64, log: bool) -> Option<Self> {
        let db_max = psd
            .power_db
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let db_min = (db_max - 80.0).max(-200.0);
        (db_max > db_min).then_some(Self {
            width,
            nyquist: f64::from(psd.sample_rate) / 2.0,
            db_min,
            db_max,
            log,
        })
    }

    fn plot_w(&self) -> f64 {
        self.width - MARGIN_LEFT - MARGIN_RIGHT
    }

    fn plot_h(&self) -> f64 {
        HEIGHT - MARGIN_TOP - MARGIN_BOTTOM
    }

    fn x(&self, hz: f64) -> f64 {
        let part = if self.log {
            (hz.max(MIN_LOG_HZ) / MIN_LOG_HZ).ln() / (self.nyquist / MIN_LOG_HZ).ln()
        } else {
            hz / self.nyquist
        };
        MARGIN_LEFT + part.clamp(0.0, 1.0) * self.plot_w()
    }

    /// The frequency at `x`, or at the nearest end of the axis.
    fn hz(&self, x: f64) -> f64 {
        let part = ((x - MARGIN_LEFT) / self.plot_w()).clamp(0.0, 1.0);
        if self.log {
            MIN_LOG_HZ * (self.nyquist / MIN_LOG_HZ).powf(part)
        } else {
            part * self.nyquist
        }
    }

    fn y(&self, db: f64) -> f64 {
        let part = (db - self.db_min) / (self.db_max - self.db_min);
        MARGIN_TOP + (1.0 - part.clamp(0.0, 1.0)) * self.plot_h()
    }
}

fn nearest_bin(psd: &PsdResult, hz: f64) -> usize {
    let bin = (hz / psd.freq_resolution).round() as usize;
    bin.min(psd.power_db.len().saturating_sub(1))
}

/// The peak that a double-click at `x` means: the nearest listed one within
/// [`REACH_PX`], else the highest bump of the curve in that reach, else the
/// highest point.
fn peak_near(psd: &PsdResult, axes: &Axes, x: f64) -> Option<PsdPeak> {
    let away = |p: &PsdPeak| (axes.x(p.freq_hz) - x).abs();
    let listed = psd
        .peaks
        .iter()
        .min_by(|a, b| away(a).total_cmp(&away(b)))
        .filter(|p| away(p) <= REACH_PX);
    if let Some(peak) = listed {
        return Some(peak.clone());
    }
    let level = |bin: usize| psd.power_db.get(bin).copied().unwrap_or(f64::MIN);
    // The two lowest bins hold the recording's DC offset, as in
    // `psd::compute_psd`'s own search.
    let first = nearest_bin(psd, axes.hz(x - REACH_PX)).max(2);
    let last = nearest_bin(psd, axes.hz(x + REACH_PX)).max(first);
    let higher = |a: &usize, b: &usize| level(*a).total_cmp(&level(*b));
    let bin = (first..=last)
        .filter(|&b| level(b) > level(b - 1) && level(b) >= level(b + 1))
        .max_by(higher)
        .or_else(|| (first..=last).max_by(higher))?;
    psd::peak_at(&psd.power_db, bin, psd.freq_resolution)
}

/// The `style` of the readout for the pointer at `x`. It is beside the pointer
/// at the ends of the plot and moves over to its other side in between, so the
/// whole text is always on the chart, however narrow the chart is.
fn readout_place(axes: &Axes, x: f64) -> String {
    let part = ((x - MARGIN_LEFT) / axes.plot_w()).clamp(0.0, 1.0);
    format!("left:{x:.1}px;transform:translateX({:.1}%)", -100.0 * part)
}

/// The frequency and level of the curve at `x`.
fn readout(psd: &PsdResult, axes: &Axes, x: f64) -> String {
    let hz = axes.hz(x);
    let db = psd
        .power_db
        .get(nearest_bin(psd, hz))
        .copied()
        .unwrap_or(axes.db_min);
    format!(
        "{:.2}\u{a0}kHz \u{b7} {}\u{a0}dB",
        hz / 1000.0,
        super::db_text(db)
    )
}

#[component]
pub(super) fn PsdChart(
    psd: PsdResult,
    log_scale: bool,
    /// See `is_of_another_file`.
    stale: Memo<bool>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let psd = Arc::new(psd);
    // Bumped when the chart's box changes size.
    let size_tick = RwSignal::new(0u32);
    // Where the pointer is, in CSS px from the chart's left edge.
    let hover: RwSignal<Option<f64>> = RwSignal::new(None);
    let double = super::DoublePress::new();

    let draw_psd = psd.clone();
    Effect::new(move |_| {
        size_tick.track();
        let band = state.band_ff_range();
        let mark = state.filter.band_ff_mark().get();
        let Some(el) = canvas_ref.get() else { return };
        draw(&el, &draw_psd, log_scale, band, mark);
    });

    Effect::new(move |_| {
        let Some(el) = canvas_ref.get() else { return };
        let canvas: &HtmlCanvasElement = el.as_ref();
        let Some(stage) = canvas.parent_element() else {
            return;
        };
        let cb = Closure::<dyn Fn(js_sys::Array)>::new(move |_| {
            if let Some(v) = size_tick.try_get_untracked() {
                size_tick.set(v.wrapping_add(1));
            }
        });
        if let Ok(observer) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
            observer.observe(&stage);
            // Kept on the element, so it lives as long as the element does.
            let _ = js_sys::Reflect::set(&stage, &JsValue::from_str("__psd_resize_obs"), &observer);
        }
        cb.forget();
    });

    // The pointer's x and the width of the chart, in CSS px.
    let place = move |ev: &web_sys::MouseEvent| -> Option<(f64, f64)> {
        let el = canvas_ref.get_untracked()?;
        let canvas: &HtmlCanvasElement = el.as_ref();
        let rect = canvas.get_bounding_client_rect();
        (rect.width() > 0.0).then(|| (f64::from(ev.client_x()) - rect.left(), rect.width()))
    };
    let on_move = move |ev: web_sys::PointerEvent| {
        hover.set(place(&ev).map(|(x, w)| x.clamp(MARGIN_LEFT, w - MARGIN_RIGHT)));
    };
    let on_leave = move |ev: web_sys::PointerEvent| {
        // The readout stays after a tap.
        if ev.pointer_type() != "touch" {
            hover.set(None);
        }
    };

    let click_psd = psd.clone();
    let on_click = move |ev: web_sys::MouseEvent| {
        if !double.is_second(&ev) || stale.get_untracked() {
            return;
        }
        let Some((x, width)) = place(&ev) else { return };
        let peak = Axes::new(&click_psd, width, log_scale)
            .and_then(|axes| peak_near(&click_psd, &axes, x));
        if let Some(peak) = peak {
            listen::around_peak(state, super::band_of(&click_psd, &peak));
        }
    };

    let tip = move || {
        let x = hover.get()?;
        let el = canvas_ref.get_untracked()?;
        let canvas: &HtmlCanvasElement = el.as_ref();
        let width = canvas.get_bounding_client_rect().width();
        let axes = Axes::new(&psd, width, log_scale)?;
        Some(view! {
            <div class="psd-chart-line" style=format!("left:{x:.1}px")></div>
            <span class="score-strips-tip psd-chart-tip" style=readout_place(&axes, x)>
                {readout(&psd, &axes, x)}
            </span>
        })
    };

    view! {
        <div class="psd-chart-wrap" class:stale=stale>
            <div class="psd-chart-stage">
                <canvas
                    node_ref=canvas_ref
                    on:pointermove=on_move
                    on:pointerdown=on_move
                    on:pointerleave=on_leave
                    on:pointercancel=move |_| hover.set(None)
                    on:mousedown=super::no_text_selection
                    on:click=on_click
                />
                {tip}
            </div>
        </div>
    }
}

fn dashed(ctx: &CanvasRenderingContext2d, dash: f64) {
    let _ = ctx.set_line_dash(&js_sys::Array::of2(&dash.into(), &dash.into()));
}

fn solid(ctx: &CanvasRenderingContext2d) {
    let _ = ctx.set_line_dash(&js_sys::Array::new());
}

/// A line over the plot's whole height at `x`.
fn vertical(ctx: &CanvasRenderingContext2d, x: f64) {
    ctx.begin_path();
    ctx.move_to(x, MARGIN_TOP);
    ctx.line_to(x, HEIGHT - MARGIN_BOTTOM);
    ctx.stroke();
}

fn draw(
    canvas: &HtmlCanvasElement,
    psd: &PsdResult,
    log_scale: bool,
    band: Option<(f64, f64)>,
    mark: Option<f64>,
) {
    let width = canvas
        .parent_element()
        .map_or(0.0, |p| f64::from(p.client_width()));
    // Skip drawing while the sidebar is still opening.
    if width < 50.0 {
        return;
    }
    let dpr = web_sys::window().map_or(1.0, |w| w.device_pixel_ratio());
    canvas.set_width((width * dpr).round() as u32);
    canvas.set_height((HEIGHT * dpr).round() as u32);
    let Some(ctx) = canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|c| c.dyn_into::<CanvasRenderingContext2d>().ok())
    else {
        return;
    };
    let _ = ctx.scale(dpr, dpr);

    ctx.set_fill_style_str("#111");
    ctx.fill_rect(0.0, 0.0, width, HEIGHT);
    let Some(axes) = Axes::new(psd, width, log_scale) else {
        return;
    };

    draw_grid(&ctx, &axes);

    // The part of the spectrum that peaks were looked for in: the rest is
    // lighter, with a dashed line at each end.
    if let Some((lo, hi)) = psd.peak_freq_range {
        let (x_lo, x_hi) = (axes.x(lo), axes.x(hi));
        ctx.set_fill_style_str("rgba(255,255,255,0.05)");
        ctx.fill_rect(MARGIN_LEFT, MARGIN_TOP, x_lo - MARGIN_LEFT, axes.plot_h());
        ctx.fill_rect(x_hi, MARGIN_TOP, width - MARGIN_RIGHT - x_hi, axes.plot_h());
        ctx.set_stroke_style_str("rgba(255,200,50,0.4)");
        ctx.set_line_width(1.0);
        dashed(&ctx, 2.0);
        vertical(&ctx, x_lo);
        vertical(&ctx, x_hi);
        solid(&ctx);
    }

    // Bandwidth shading for the primary peak only (to keep chart clean)
    if let Some(peak) = psd.peaks.first() {
        for (range, colour) in [
            (peak.bw_10db, "rgba(170,170,68,0.15)"),
            (peak.bw_6db, "rgba(68,170,102,0.2)"),
        ] {
            if let Some((lo, hi)) = range {
                let (x_lo, x_hi) = (axes.x(lo), axes.x(hi));
                ctx.set_fill_style_str(colour);
                ctx.fill_rect(x_lo, MARGIN_TOP, x_hi - x_lo, axes.plot_h());
            }
        }
    }

    // PSD curve
    ctx.set_stroke_style_str("#4dd");
    ctx.set_line_width(1.5);
    ctx.begin_path();
    let mut started = false;
    for (bin, &db) in psd.power_db.iter().enumerate() {
        let hz = bin as f64 * psd.freq_resolution;
        if log_scale && hz < MIN_LOG_HZ {
            continue;
        }
        let (x, y) = (axes.x(hz), axes.y(db));
        if started {
            ctx.line_to(x, y);
        } else {
            ctx.move_to(x, y);
            started = true;
        }
    }
    ctx.stroke();

    for (i, peak) in psd.peaks.iter().enumerate() {
        draw_peak(&ctx, &axes, i, peak);
    }
    let mut labels = Labels::default();
    if let Some(band) = band {
        draw_hfr_band(&ctx, &axes, band, mark, &mut labels);
    }
    // Label (only for first 3 to avoid clutter)
    ctx.set_font("9px monospace");
    for (i, peak) in psd.peaks.iter().enumerate().take(3) {
        let text = format!("{:.1}k", peak.freq_hz / 1000.0);
        let (x, y) = (axes.x(peak.freq_hz) + 5.0, axes.y(peak.power_db) - 4.0);
        ctx.set_fill_style_str(peak_color(i));
        labels.draw(&ctx, &text, x, y);
    }

    // Chart border
    ctx.set_stroke_style_str("rgba(255,255,255,0.2)");
    ctx.set_line_width(1.0);
    ctx.stroke_rect(MARGIN_LEFT, MARGIN_TOP, axes.plot_w(), axes.plot_h());
}

fn draw_grid(ctx: &CanvasRenderingContext2d, axes: &Axes) {
    let right = axes.width - MARGIN_RIGHT;

    // Levels
    ctx.set_stroke_style_str("rgba(255,255,255,0.1)");
    ctx.set_fill_style_str("#666");
    ctx.set_font("9px monospace");
    ctx.set_line_width(0.5);
    let db_step = if axes.db_max - axes.db_min > 60.0 {
        20.0
    } else {
        10.0
    };
    let mut db = (axes.db_min / db_step).ceil() * db_step;
    while db <= axes.db_max {
        let y = axes.y(db);
        ctx.begin_path();
        ctx.move_to(MARGIN_LEFT, y);
        ctx.line_to(right, y);
        ctx.stroke();
        let _ = ctx.fill_text(&format!("{db:.0}"), 2.0, y + 3.0);
        db += db_step;
    }

    // Frequencies: (Hz, has a number)
    let nyquist = axes.nyquist;
    let ticks: Vec<(f64, bool)> = if axes.log {
        [100.0, 1_000.0, 10_000.0, 100_000.0]
            .iter()
            .flat_map(|base| (1..10).map(move |n| (base * f64::from(n), n == 1)))
            .filter(|(hz, _)| *hz <= nyquist)
            .collect()
    } else {
        let step = if nyquist > 100_000.0 {
            50_000.0
        } else if nyquist > 50_000.0 {
            25_000.0
        } else if nyquist > 20_000.0 {
            10_000.0
        } else {
            5_000.0
        };
        (1..)
            .map(|n| f64::from(n) * step)
            .take_while(|hz| *hz < nyquist)
            .map(|hz| (hz, true))
            .collect()
    };
    for (hz, numbered) in ticks {
        let x = axes.x(hz);
        ctx.set_stroke_style_str(if numbered {
            "rgba(255,255,255,0.12)"
        } else {
            "rgba(255,255,255,0.04)"
        });
        vertical(ctx, x);
        if numbered {
            ctx.set_fill_style_str("#666");
            let label = if hz >= 1_000.0 {
                format!("{:.0}k", hz / 1_000.0)
            } else {
                format!("{hz:.0}")
            };
            let _ = ctx.fill_text(&label, x - 8.0, HEIGHT - 6.0);
        }
    }
}

fn draw_peak(ctx: &CanvasRenderingContext2d, axes: &Axes, i: usize, peak: &PsdPeak) {
    let color = peak_color(i);
    let (x, y) = (axes.x(peak.freq_hz), axes.y(peak.power_db));

    let alpha = if i == 0 { 0.6 } else { 0.35 };
    ctx.set_stroke_style_str(&hex_to_rgba(color, alpha));
    ctx.set_line_width(1.0);
    dashed(ctx, 3.0);
    vertical(ctx, x);
    solid(ctx);

    ctx.set_fill_style_str(color);
    ctx.begin_path();
    let radius = if i == 0 { 3.0 } else { 2.5 };
    let _ = ctx.arc(x, y, radius, 0.0, std::f64::consts::TAU);
    ctx.fill();
}

/// The labels drawn so far, so that no label is drawn over another.
#[derive(Default)]
struct Labels(Vec<[f64; 4]>);

impl Labels {
    /// Draws `text` from `x`, on the baseline `y`, in the font that is set,
    /// unless an earlier label is there.
    fn draw(&mut self, ctx: &CanvasRenderingContext2d, text: &str, x: f64, y: f64) {
        let width = ctx.measure_text(text).map_or(30.0, |m| m.width());
        let spot = [x, y - 8.0, x + width, y + 1.0];
        let taken = |other: &[f64; 4]| {
            spot[0] < other[2] + 3.0
                && spot[2] > other[0] - 3.0
                && spot[1] < other[3]
                && spot[3] > other[1]
        };
        if !self.0.iter().any(taken) {
            let _ = ctx.fill_text(text, x, y);
            self.0.push(spot);
        }
    }
}

/// The HFR band: a bar over the plot with a line down from each end, and the
/// peak it was set around with its frequency.
fn draw_hfr_band(
    ctx: &CanvasRenderingContext2d,
    axes: &Axes,
    (lo, hi): (f64, f64),
    mark: Option<f64>,
    labels: &mut Labels,
) {
    const BAR_H: f64 = 3.0;
    let (x_lo, x_hi) = (axes.x(lo), axes.x(hi));
    // A 1 kHz band is about a pixel wide on a 192 kHz axis.
    let bar_w = (x_hi - x_lo).max(3.0);
    let bar_x = (x_lo + x_hi - bar_w) / 2.0;
    ctx.set_fill_style_str(&format!("rgba({BAND_RGB}, 0.08)"));
    ctx.fill_rect(bar_x, MARGIN_TOP, bar_w, axes.plot_h());
    ctx.set_fill_style_str(&format!("rgba({BAND_RGB}, 0.9)"));
    ctx.fill_rect(bar_x, MARGIN_TOP - BAR_H, bar_w, BAR_H);
    ctx.set_line_width(1.0);
    ctx.set_stroke_style_str(&format!("rgba({BAND_RGB}, 0.4)"));
    vertical(ctx, x_lo);
    vertical(ctx, x_hi);

    let Some(mark) = mark else { return };
    let x = axes.x(mark);
    ctx.set_stroke_style_str(&format!("rgba({BAND_RGB}, 0.95)"));
    vertical(ctx, x);
    ctx.set_fill_style_str(&format!("rgb({BAND_RGB})"));
    ctx.set_font("10px sans-serif");
    let label = khz(mark.round() as i64, 2);
    let half = ctx.measure_text(&label).map_or(25.0, |m| m.width() / 2.0);
    let left = (x - half).min(axes.width - 2.0 - 2.0 * half).max(2.0);
    labels.draw(ctx, &label, left, MARGIN_TOP - BAR_H - 3.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 192 kHz, 187.5 Hz bins: a listed peak at 45 kHz and one at 48 kHz, and
    /// a bump at 70.5 kHz that is not in the list.
    fn result() -> PsdResult {
        let res = 187.5;
        let power_db: Vec<f64> = (0..=512)
            .map(|bin| {
                let hz = f64::from(bin) * res;
                [(45_000.0, -20.0), (48_000.0, -30.0), (70_500.0, -70.0)]
                    .iter()
                    .map(|(top, level)| level - (hz - top).abs() / 100.0)
                    .fold(-90.0, f64::max)
            })
            .collect();
        PsdResult {
            peaks: [240, 256]
                .iter()
                .filter_map(|&bin| psd::peak_at(&power_db, bin, res))
                .collect(),
            power_db,
            freq_resolution: res,
            sample_rate: 192_000,
            nfft: 1024,
            frame_count: 1,
            peak_freq_range: None,
        }
    }

    #[test]
    fn x_and_hz_are_each_others_inverse() {
        for log in [false, true] {
            let axes = Axes::new(&result(), 240.0, log).unwrap();
            for hz in [150.0, 5_000.0, 45_000.0, 95_000.0] {
                assert!((axes.hz(axes.x(hz)) - hz).abs() < 1e-6, "{hz} {log}");
            }
            // Beside the plot: the axis's end.
            assert_eq!(axes.hz(500.0), 96_000.0);
        }
    }

    #[test]
    fn a_double_click_takes_the_nearest_listed_peak() {
        let psd = result();
        for log in [false, true] {
            let axes = Axes::new(&psd, 300.0, log).unwrap();
            let at = |x: f64| peak_near(&psd, &axes, x).unwrap().freq_hz;
            assert_eq!(at(axes.x(45_000.0) - REACH_PX + 1.0), 45_000.0);
            assert_eq!(at(axes.x(45_000.0) + 1.0), 45_000.0);
            assert_eq!(at(axes.x(48_000.0) + 1.0), 48_000.0);
        }
    }

    #[test]
    fn a_double_click_elsewhere_takes_the_highest_bump_in_reach() {
        let psd = result();
        let axes = Axes::new(&psd, 300.0, false).unwrap();
        let peak = peak_near(&psd, &axes, axes.x(70_500.0) + 8.0).unwrap();
        assert_eq!(peak.freq_hz, 70_500.0);
        // On the edges of the plot there is still an answer inside the file.
        for x in [0.0, MARGIN_LEFT, 292.0, 300.0] {
            let peak = peak_near(&psd, &axes, x).unwrap();
            assert!((0.0..=96_000.0).contains(&peak.freq_hz));
        }
    }

    #[test]
    fn the_readout_stays_inside_the_plot() {
        // 203 px is the chart's width in a sidebar of the default width.
        let axes = Axes::new(&result(), 203.0, false).unwrap();
        for x in [MARGIN_LEFT, 80.0, 101.0, 132.0, 195.0] {
            let style = readout_place(&axes, x);
            let percent = style.split("translateX(").nth(1).unwrap();
            let moved: f64 = percent.trim_end_matches("%)").parse().unwrap();
            // The text is up to 120 px wide.
            let left = x + moved / 100.0 * 120.0;
            assert!(left >= MARGIN_LEFT - 0.1, "{x}: {left}");
            assert!(left + 120.0 <= 203.0 - MARGIN_RIGHT + 0.1, "{x}: {left}");
        }
    }

    #[test]
    fn the_readout_gives_the_curve_at_the_pointer() {
        let psd = result();
        let axes = Axes::new(&psd, 300.0, false).unwrap();
        assert_eq!(
            readout(&psd, &axes, axes.x(45_000.0)),
            "45.00\u{a0}kHz \u{b7} \u{2212}20.0\u{a0}dB"
        );
    }
}
