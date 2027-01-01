//! "Stereo image" sidebar tab: a polar level plot of the left and the right
//! channel of the part chosen in the bar above it (`crate::region`), and the
//! correlation of the two.
//!
//! While the recording plays, or the microphone is on in stereo, the part is
//! the sound just heard, and the plot follows it with some smoothing.
//!
//! It reads the file's own samples, so playback modes, filters and gain do not
//! change it. A part with a frequency range limits the plot to that range, so
//! that a call is not hidden by louder sound at other frequencies.

use crate::audio::mic_backend::live_input_is_stereo;
use crate::components::track_size::track_size;
use crate::dsp::stereo_image::{PolarLevels, StereoImage, StereoSettings};
use crate::measure::{follow, Wanted};
use crate::region::{self, tabs, Kind, RegionStateStoreFields};
use crate::state::{AppState, PlaybackStateStoreFields, RightSidebarTab};
use leptos::prelude::*;
use std::f64::consts::PI;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Angle bins across the half circle (about 2 degrees each). Odd, so equal
/// channels fall in the middle of a bin.
const BINS: usize = 91;

/// While the sound moves, each 1/60 s the outline of recent peaks shrinks by
/// this factor.
const HOLD_DECAY: f32 = 0.985;
/// Each 1/60 s, the level that fills the plot's radius falls by this factor,
/// so a loud moment does not leave quieter audio as a dot for long.
const NORM_DECAY: f32 = 0.998;
/// Each 1/60 s, this share of the old shape and correlation stays.
const SHAPE_KEPT: f32 = 0.5;
const CORRELATION_KEPT: f32 = 0.85;
/// Amplitudes below this (-100 dBFS) draw nothing.
const SILENCE: f32 = 1e-5;

const FILL_COLOR: &str = "#2fb4e9";
const HOLD_COLOR: &str = "rgba(47,180,233,0.55)";
const GUIDE_COLOR: &str = "rgba(255,255,255,0.14)";
const GUIDE_FAINT: &str = "rgba(255,255,255,0.07)";
const LABEL_COLOR: &str = "#9a9a9a";

/// What is drawn.
#[derive(Clone, Default)]
struct Plot {
    /// Smoothed amplitude per angle bin.
    shape: Vec<f32>,
    /// Slowly shrinking outline of recent peaks. Empty unless the sound moves.
    hold: Vec<f32>,
    /// Unsmoothed mean square per bin, for the hover readout.
    mean_square: Vec<f32>,
    /// The amplitude drawn at the full radius.
    norm: f32,
    correlation: Option<f32>,
    /// Left and right are the same, sample for sample.
    identical: bool,
    /// When it was measured, ms.
    at_ms: f64,
}

impl Plot {
    fn of(levels: &PolarLevels) -> Self {
        let shape = smoothed_amplitudes(levels);
        Self {
            norm: max_of(&shape),
            shape,
            hold: Vec::new(),
            mean_square: levels.mean_square.clone(),
            correlation: levels.correlation,
            identical: levels.identical,
            at_ms: 0.0,
        }
    }

    /// The plot after this one, `now_ms`, for sound that moves.
    fn next(&self, levels: &PolarLevels, now_ms: f64) -> Self {
        let new = Self::of(levels);
        // In sixtieths of a second. After a stop it starts again.
        let steps = ((now_ms - self.at_ms) * 0.06) as f32;
        if self.shape.len() != new.shape.len() || steps > 30.0 {
            return Self {
                hold: new.shape.clone(),
                at_ms: now_ms,
                ..new
            };
        }
        let mix = |old: f32, new: f32, kept: f32| {
            let kept = kept.powf(steps);
            kept * old + (1.0 - kept) * new
        };
        let shape: Vec<f32> = (self.shape.iter().zip(&new.shape))
            .map(|(a, b)| mix(*a, *b, SHAPE_KEPT))
            .collect();
        let hold = if self.hold.len() == shape.len() {
            &self.hold
        } else {
            &shape
        };
        Self {
            hold: (hold.iter().zip(&shape))
                .map(|(h, s)| (h * HOLD_DECAY.powf(steps)).max(*s))
                .collect(),
            norm: (self.norm * NORM_DECAY.powf(steps)).max(max_of(&shape)),
            correlation: match (self.correlation, new.correlation) {
                (Some(a), Some(b)) => Some(mix(a, b, CORRELATION_KEPT)),
                (_, b) => b,
            },
            identical: new.identical,
            shape,
            mean_square: new.mean_square,
            at_ms: now_ms,
        }
    }
}

/// Amplitude per bin, smoothed over neighbouring bins. The first and last bins
/// are neighbours: both hold audio where the channels have opposite polarity.
fn smoothed_amplitudes(levels: &PolarLevels) -> Vec<f32> {
    let amp: Vec<f32> = levels.mean_square.iter().map(|v| v.sqrt()).collect();
    let n = amp.len();
    (0..n)
        .map(|i| 0.25 * amp[(i + n - 1) % n] + 0.5 * amp[i] + 0.25 * amp[(i + 1) % n])
        .collect()
}

fn max_of(values: &[f32]) -> f32 {
    values.iter().copied().fold(0.0, f32::max)
}

/// Plot geometry in CSS pixels: centre x, centre y, radius.
fn geometry(width: f64, height: f64) -> (f64, f64, f64) {
    let cy = height - 6.0;
    let radius = (width / 2.0 - 16.0).min(cy - 16.0).max(10.0);
    (width / 2.0, cy, radius)
}

/// Text for the hover readout: the direction under the pointer and its level.
fn hover_readout(plot: &Plot, hover: (f64, f64), width: f64, height: f64) -> Option<String> {
    let (cx, cy, radius) = geometry(width, height);
    let (dx, dy) = (hover.0 - cx, cy - hover.1);
    if dy < 0.0 || dx.hypot(dy) > radius + 12.0 || plot.mean_square.is_empty() {
        return None;
    }
    let angle = dy.atan2(dx);
    let bins = plot.mean_square.len();
    let bin = ((angle / PI * bins as f64) as usize).min(bins - 1);
    let from_centre = (angle.to_degrees() - 90.0).round();
    let side = if from_centre > 0.0 { "left" } else { "right" };
    let degrees = from_centre.abs();
    let direction = if degrees < 1.5 {
        "Centre".to_string()
    } else if degrees <= 46.0 {
        format!("{degrees:.0}\u{00B0} {side}")
    } else {
        format!("{degrees:.0}\u{00B0} {side}, opposite polarity")
    };
    // The level is given against the loudest direction: one bin's share of
    // the signal has no dBFS value that matches a level shown elsewhere.
    let mean_square = plot.mean_square[bin];
    let loudest = max_of(&plot.mean_square);
    if mean_square <= 0.0 || loudest <= 0.0 {
        return Some(format!("{direction}: no signal"));
    }
    let below = (10.0 * (loudest / mean_square).log10()).round();
    Some(if below < 0.5 {
        format!("{direction}: loudest")
    } else {
        format!("{direction}: {below:.0}\u{00A0}dB below loudest")
    })
}

fn draw(canvas: &HtmlCanvasElement, plot: &Plot, hover: Option<(f64, f64)>) {
    let width = canvas.client_width() as f64;
    let height = canvas.client_height() as f64;
    let Some(ctx) = canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|c| c.dyn_into::<CanvasRenderingContext2d>().ok())
    else {
        return;
    };
    let dpr = web_sys::window()
        .map(|w| w.device_pixel_ratio())
        .unwrap_or(1.0);
    let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
    ctx.clear_rect(0.0, 0.0, width, height);
    let (cx, cy, radius) = geometry(width, height);
    let point = |angle: f64, r: f64| (cx + r * angle.cos(), cy - r * angle.sin());

    // Guides: outer and half-radius arcs, the baseline, the centre line, and
    // the two lines where audio in one channel only is drawn.
    ctx.set_line_width(1.0);
    ctx.set_stroke_style_str(GUIDE_COLOR);
    ctx.begin_path();
    let _ = ctx.arc(cx, cy, radius, PI, 2.0 * PI);
    ctx.move_to(cx - radius, cy);
    ctx.line_to(cx + radius, cy);
    for angle in [PI / 4.0, 3.0 * PI / 4.0] {
        let (x, y) = point(angle, radius);
        ctx.move_to(cx, cy);
        ctx.line_to(x, y);
    }
    ctx.stroke();
    ctx.set_stroke_style_str(GUIDE_FAINT);
    ctx.begin_path();
    let _ = ctx.arc(cx, cy, radius / 2.0, PI, 2.0 * PI);
    ctx.move_to(cx, cy);
    ctx.line_to(cx, cy - radius);
    ctx.stroke();

    ctx.set_fill_style_str(LABEL_COLOR);
    ctx.set_font("11px \"Segoe UI\", system-ui, sans-serif");
    ctx.set_text_align("center");
    ctx.set_text_baseline("middle");
    let (lx, ly) = point(3.0 * PI / 4.0, radius + 9.0);
    let _ = ctx.fill_text("L", lx, ly);
    let (rx, ry) = point(PI / 4.0, radius + 9.0);
    let _ = ctx.fill_text("R", rx, ry);

    let norm = plot.norm.max(SILENCE);
    let trace = |values: &[f32]| {
        let bins = values.len();
        ctx.begin_path();
        ctx.move_to(cx, cy);
        for (i, &v) in values.iter().enumerate() {
            let angle = (i as f64 + 0.5) / bins as f64 * PI;
            let (x, y) = point(angle, (v / norm).min(1.0) as f64 * radius);
            ctx.line_to(x, y);
        }
        ctx.close_path();
    };
    if max_of(&plot.hold) > SILENCE {
        trace(&plot.hold);
        ctx.set_stroke_style_str(HOLD_COLOR);
        ctx.stroke();
    }
    if max_of(&plot.shape) > SILENCE {
        trace(&plot.shape);
        ctx.set_fill_style_str(FILL_COLOR);
        ctx.fill();
        // The outline keeps a shape with no area visible: channels of
        // opposite polarity draw a flat line along the baseline.
        ctx.set_stroke_style_str(FILL_COLOR);
        ctx.set_line_width(1.5);
        ctx.stroke();
    }

    if let Some((hx, hy)) = hover {
        let (dx, dy) = (hx - cx, cy - hy);
        if dy >= 0.0 && dx.hypot(dy) <= radius + 12.0 {
            let (x, y) = point(dy.atan2(dx), radius);
            ctx.set_stroke_style_str("rgba(255,255,255,0.45)");
            ctx.begin_path();
            ctx.move_to(cx, cy);
            ctx.line_to(x, y);
            ctx.stroke();
        }
    }
}

/// Matches the canvas backing store to its CSS size.
fn fit_canvas(canvas: &HtmlCanvasElement) {
    let dpr = web_sys::window()
        .map(|w| w.device_pixel_ratio())
        .unwrap_or(1.0);
    let w = (canvas.client_width() as f64 * dpr).round().max(1.0) as u32;
    let h = (canvas.client_height() as f64 * dpr).round().max(1.0) as u32;
    if canvas.width() != w || canvas.height() != h {
        canvas.set_width(w);
        canvas.set_height(h);
    }
}

#[component]
pub(crate) fn StereoImagePanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let hover: RwSignal<Option<(f64, f64)>> = RwSignal::new(None);
    let plot = RwSignal::new(Plot::default());

    let part =
        Memo::new(move |_| region::shown_part(state, tabs::needs(state, RightSidebarTab::StereoImage)?));
    // Why there is no plot. Without a recording, the bar above says it.
    let message = Memo::new(move |_| {
        part.with(|p| {
            let p = p.as_ref()?;
            match p.kind {
                Kind::Microphone => (!live_input_is_stereo(state.is_tauri)).then_some(
                    "Live input is mono. To plot it, set Channels to Stereo in the Mic menu.",
                ),
                _ => (p.sound.channels < 2).then_some("This recording has one channel."),
            }
        })
    });
    let measured = follow::<StereoImage>(state, move || {
        let part = part.get().filter(|_| message.get().is_none())?;
        if part.kind == Kind::Microphone {
            // The browser gives the newest left and right between the blocks
            // that make the part longer.
            state.region.live_tick().track();
        }
        Some(Wanted {
            settings: StereoSettings {
                bins: BINS,
                band: part.band,
            },
            join: (),
            part,
        })
    })
    .in_part_bar(state);
    Effect::new(move |_| {
        let Some(m) = measured.shown.get() else {
            return;
        };
        // Smooth from one moment to the next only while there is a next one.
        let moves = match m.part.kind {
            Kind::Microphone => true,
            Kind::PlayPosition => state.playback.is_playing().get() && region::is_unlocked(state),
            _ => false,
        };
        if moves {
            let now = crate::canvas::tile_work::now_ms();
            plot.update(|p| *p = p.next(&m.out, now));
        } else {
            plot.set(Plot::of(&m.out));
        }
    });

    let size = RwSignal::new((0.0, 0.0));
    track_size(
        move || {
            canvas_ref
                .get()
                .map(|c| c.unchecked_ref::<web_sys::HtmlElement>().clone())
        },
        size,
    );
    Effect::new(move |_| {
        size.track();
        if let Some(canvas) = canvas_ref.get() {
            fit_canvas(&canvas);
            plot.with(|p| draw(&canvas, p, hover.get()));
        }
    });
    let hover_text = move || {
        let (w, h) = size.get();
        hover
            .get()
            .and_then(|at| plot.with(|p| hover_readout(p, at, w, h)))
            .unwrap_or_default()
    };

    // To the two decimals shown: the plot changes 30 times a second.
    let correlation = Memo::new(move |_| {
        plot.with(|p| p.correlation)
            // Adding 0 makes -0 into 0.
            .map(|c| (c * 100.0).round() / 100.0 + 0.0)
    });
    // A correlation of +1.00 can be rounded.
    let identical = Memo::new(move |_| plot.with(|p| p.identical));
    let correlation_text = move || match correlation.get() {
        Some(_) if identical.get() => "+1.00 (identical)".to_string(),
        Some(c) => format!("{c:+.2}"),
        None if measured.shown.with(Option::is_none) => String::new(),
        None => "a channel is silent".to_string(),
    };

    view! {
        <Show when=move || message.get().is_some()>
            <div class="sidebar-panel">
                <div class="sidebar-panel-empty">{move || message.get()}</div>
            </div>
        </Show>
        <Show when=move || message.get().is_none() && measured.has_part()>
            <div
                class="sidebar-panel stereo-image-panel part-result"
                class:old=move || measured.is_old()
            >
                <canvas
                    class="stereo-image-canvas"
                    node_ref=canvas_ref
                    on:mousemove=move |ev: web_sys::MouseEvent| {
                        hover.set(Some((ev.offset_x() as f64, ev.offset_y() as f64)));
                    }
                    on:mouseleave=move |_| hover.set(None)
                ></canvas>
                <div class="stereo-image-hover">{hover_text}</div>
                // Upright, because a marker on a line across the panel looks
                // like a balance between the L and R of the plot above.
                <div class="stereo-corr">
                    <div class="stereo-corr-head">
                        <span>"Correlation"</span>
                        <span class=move || {
                            if correlation.get().is_some() { "stereo-corr-value" } else { "stereo-corr-value missing" }
                        }>{correlation_text}</span>
                    </div>
                    <div class="stereo-corr-scale">
                        <div class="stereo-corr-track">
                            <div
                                class="stereo-corr-marker"
                                style:display=move || if correlation.get().is_some() { "block" } else { "none" }
                                style:top=move || {
                                    format!("{:.1}%", (1.0 - correlation.get().unwrap_or(0.0)) * 50.0)
                                }
                            ></div>
                        </div>
                        <div class="stereo-corr-labels">
                            <div><span>"+1"</span>"L and R are the same"</div>
                            <div><span>"0"</span>"L and R are unrelated"</div>
                            <div><span>"-1"</span>"Opposite polarity"</div>
                        </div>
                    </div>
                </div>
            </div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::stereo_image::polar_levels;

    #[test]
    fn a_moving_plot_ends_at_the_sound_it_stays_on() {
        let tone: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.3).sin()).collect();
        let quiet: Vec<f32> = tone.iter().map(|x| 0.01 * x).collect();
        let left = polar_levels(&tone, &quiet, BINS);
        let right = polar_levels(&quiet, &tone, BINS);
        let loudest = |p: &Plot| (0..BINS).max_by(|&a, &b| p.shape[a].total_cmp(&p.shape[b]));
        let mut p = Plot::default().next(&left, 1000.0);
        assert_eq!(loudest(&p), loudest(&Plot::of(&left)));
        for i in 1..=30 {
            p = p.next(&right, 1000.0 + 33.0 * f64::from(i));
        }
        let still = Plot::of(&right);
        for (a, b) in p.shape.iter().zip(&still.shape) {
            assert!((a - b).abs() < 1e-3);
        }
        // The outline still shows where the sound was.
        let was = loudest(&Plot::of(&left)).unwrap();
        assert!(p.hold[was] > 0.2 * still.norm && p.shape[was] < 0.1 * still.norm);
    }
}
