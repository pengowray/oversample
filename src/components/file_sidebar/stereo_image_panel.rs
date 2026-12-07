//! "Stereo image" sidebar tab: a polar level plot of the current file's first
//! two channels, and the correlation of those channels.
//!
//! While the file plays, the plot shows the audio just before the playhead and
//! is redrawn from a `requestAnimationFrame` loop that reads the playhead
//! untracked. An Effect on `playhead_time` would re-run every frame. While
//! paused, the plot shows the selection, or the part of the file in view when
//! there is no selection.
//!
//! While listening or recording, the plot shows the mic's most recent audio,
//! when the mic is open in stereo.
//!
//! A selection with a frequency range limits the plot to that range, paused or
//! playing, so that a call is not hidden by louder sound at other frequencies.
//!
//! It reads the file's own samples, so playback modes, filters and gain do not
//! change it.

use crate::audio::channel_layout::choice_name;
use crate::audio::mic_backend::{live_input_is_stereo, live_stereo_tail};
use crate::audio::source::{AudioSource, ChannelView};
use crate::audio::streaming_source::{read_views_ready, region_ready};
use crate::dsp::filters::butterworth_bandpass;
use crate::dsp::stereo_image::{polar_levels, PolarLevels};
use crate::state::store_fields::*;
use crate::state::{AppState, Selection};
use leptos::prelude::*;
use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Angle bins across the half circle (about 2 degrees each). Odd, so equal
/// channels fall in the middle of a bin.
const BINS: usize = 91;

/// Length of audio before the playhead that the plot shows during playback.
const PLAYING_WINDOW_SECS: f64 = 0.05;
/// The playback window is at least this many frames, for low sample rates.
const PLAYING_MIN_FRAMES: usize = 2048;

/// The most frames read for the paused plot (two channels of f32 is 16 MB).
/// A longer selection or view is measured from its start up to this length,
/// and the caption says so.
const MAX_STATIC_FRAMES: usize = 2_000_000;

/// Wait this long after the selection or view last changed before measuring,
/// so a drag or scroll does not measure at every step.
const STATIC_DEBOUNCE_MS: i32 = 120;

/// Frames read before the measured audio when the plot is limited to a
/// frequency range, so the filter has settled by the first measured frame.
const FILTER_WARMUP_FRAMES: usize = 4096;

/// Each animation frame, the outline of recent peaks shrinks by this factor.
const HOLD_DECAY: f32 = 0.985;
/// Each animation frame, the level that fills the plot's radius falls by this
/// factor, so a loud moment does not leave quieter audio as a dot for long.
const NORM_DECAY: f32 = 0.998;
/// Amplitudes below this (-100 dBFS) draw nothing.
const SILENCE: f32 = 1e-5;

const FILL_COLOR: &str = "#2fb4e9";
const HOLD_COLOR: &str = "rgba(47,180,233,0.55)";
const GUIDE_COLOR: &str = "rgba(255,255,255,0.14)";
const GUIDE_FAINT: &str = "rgba(255,255,255,0.07)";
const LABEL_COLOR: &str = "#9a9a9a";

/// Whether the current file can be plotted.
#[derive(Clone, Copy, PartialEq)]
enum FileKind {
    NoFile,
    /// The file being listened to or recorded now. The plot shows the mic.
    Live,
    Timeline,
    OneChannel,
    /// A file with more than 2 channels, and a choice heard in mono.
    MonoChosen,
    /// Two channels, or more with two of them or the stereo mix chosen.
    Stereo {
        /// For a file with more than 2 channels, the choice plotted.
        chosen: Option<ChannelView>,
    },
}

/// The views plotted as left and right: the two channels of a stereo file, or
/// what plays left and right for a file with more channels.
fn sides(source: &dyn AudioSource, view: ChannelView) -> Option<[ChannelView; 2]> {
    if source.channel_count() == 2 {
        return Some([ChannelView::Channel(0), ChannelView::Channel(1)]);
    }
    source.played_views(view).try_into().ok()
}

/// What the rAF loop draws. Shared with the Effect that measures the paused
/// plot.
#[derive(Default)]
struct Plot {
    /// Smoothed amplitude per angle bin.
    shape: Vec<f32>,
    /// Slowly shrinking outline of recent peaks. Empty while paused.
    hold: Vec<f32>,
    /// Unsmoothed mean square per bin, for the hover readout.
    mean_square: Vec<f32>,
    /// The amplitude drawn at the full radius.
    norm: f32,
    /// Set when the plot must be redrawn.
    dirty: bool,
    /// Canvas backing size at the last draw.
    drawn_size: (u32, u32),
    /// Hover position at the last draw.
    drawn_hover: Option<(f64, f64)>,
    correlation: Option<f32>,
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

/// Seconds with enough decimals for the length.
fn secs_text(secs: f64) -> String {
    if secs < 0.1 {
        format!("{:.0}\u{00A0}ms", secs * 1000.0)
    } else if secs < 10.0 {
        format!("{secs:.2}\u{00A0}s")
    } else {
        format!("{secs:.1}\u{00A0}s")
    }
}

/// The frequency range of a selection that has one, in Hz.
fn band_of(selection: Option<Selection>) -> Option<(f64, f64)> {
    selection.and_then(|sel| sel.freq_low.zip(sel.freq_high))
}

/// Keeps `band` of one channel, then drops the first `warmup` frames.
fn band_limited(
    mut samples: Vec<f32>,
    rate: f64,
    band: Option<(f64, f64)>,
    warmup: usize,
) -> Vec<f32> {
    if let Some((low, high)) = band {
        samples = butterworth_bandpass(&samples, rate.round() as u32, low, high);
    }
    samples.drain(..warmup.min(samples.len()));
    samples
}

/// The caption's ending for a plot limited to `band`: ", 20–40 kHz".
fn band_text(band: Option<(f64, f64)>) -> String {
    band.map(|(low, high)| {
        format!(
            ", {}",
            crate::format_units::khz_range(low.round() as i64, high.round() as i64, 1)
        )
    })
    .unwrap_or_default()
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

/// Matches the canvas backing store to its CSS size. Returns the backing size.
fn fit_canvas(canvas: &HtmlCanvasElement) -> (u32, u32) {
    let dpr = web_sys::window()
        .map(|w| w.device_pixel_ratio())
        .unwrap_or(1.0);
    let w = (canvas.client_width() as f64 * dpr).round().max(1.0) as u32;
    let h = (canvas.client_height() as f64 * dpr).round().max(1.0) as u32;
    if canvas.width() != w || canvas.height() != h {
        canvas.set_width(w);
        canvas.set_height(h);
    }
    (w, h)
}

#[component]
pub(crate) fn StereoImagePanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();

    let caption = RwSignal::new(String::new());
    let correlation: RwSignal<Option<f32>> = RwSignal::new(None);
    let hover: RwSignal<Option<(f64, f64)>> = RwSignal::new(None);
    let hover_text = RwSignal::new(String::new());
    let generation = RwSignal::new(0u32);

    let file_kind = Memo::new(move |_| {
        if state.timeline.active().get().is_some() {
            return FileKind::Timeline;
        }
        let index = state.library.current_index().get();
        let mic_live = state.mic.recording().get() || state.mic.listening().get();
        let view = state.viewmode.channel_view().get();
        state.library.files().with(|files| {
            let Some(file) = index.and_then(|i| files.get(i)) else {
                return FileKind::NoFile;
            };
            let source = file.audio.source.as_ref();
            if mic_live && (file.is_recording || file.is_live_listen) {
                return FileKind::Live;
            }
            match file.audio.channels {
                0 | 1 => FileKind::OneChannel,
                2 => FileKind::Stereo { chosen: None },
                _ if sides(source, view).is_none() => FileKind::MonoChosen,
                _ => FileKind::Stereo {
                    chosen: Some(source.shown_view(view)),
                },
            }
        })
    });

    // The current file's source, the rate its times are read at, and its
    // length in seconds.
    let current_source = move || -> Option<(Arc<dyn AudioSource>, f64, f64)> {
        let index = state.library.current_index().get_untracked()?;
        state.library.files().with_untracked(|files| {
            let file = files.get(index)?;
            (file.audio.channels >= 2).then(|| {
                (
                    file.audio.source.clone(),
                    file.audio.sample_rate as f64,
                    file.audio.duration_secs,
                )
            })
        })
    };

    // The rate the current file's times are read at.
    let current_rate = move || -> Option<f64> {
        let index = state.library.current_index().get_untracked()?;
        state
            .library
            .files()
            .with_untracked(|files| files.get(index).map(|f| f.audio.sample_rate as f64))
    };
    // True while the live mic's audio has one channel.
    let live_mono = RwSignal::new(false);

    let plot: Rc<RefCell<Plot>> = Rc::new(RefCell::new(Plot::default()));

    // Paused: measure the selection, or the part of the file in view.
    let plot_for_static = Rc::clone(&plot);
    Effect::new(move || {
        let kind = file_kind.get();
        // A different file, or a change to the file (its read rate, say),
        // measures again.
        state.library.current_index().track();
        state.library.files().track();
        if state.playback.is_playing().get() {
            return;
        }
        let this_run = generation.get_untracked().wrapping_add(1);
        generation.set(this_run);
        let plot = Rc::clone(&plot_for_static);
        // The animation loop plots the live mic. The live file changes about
        // once a second, and clearing here would blank the plot each time.
        if kind == FileKind::Live {
            return;
        }
        if !matches!(kind, FileKind::Stereo { .. }) {
            *plot.borrow_mut() = Plot {
                dirty: true,
                ..Plot::default()
            };
            correlation.set(None);
            caption.set(String::new());
            return;
        }
        let selection = state.interaction.selection().get();
        let band = band_of(selection);
        let (time_start, time_end, what) = match selection {
            Some(sel) => (sel.time_start, sel.time_end, "Selection"),
            None => {
                let scroll = state.view.scroll_offset().get();
                let zoom = state.view.zoom_level().get();
                let width = state.viewmode.spectrogram_canvas_width().get();
                let index = state.library.current_index().get_untracked();
                let time_res = state.library.files().with_untracked(|files| {
                    index
                        .and_then(|i| files.get(i))
                        .map(|f| f.spectrogram.time_resolution)
                        .unwrap_or(1.0)
                });
                let visible = if zoom > 0.0 {
                    width / zoom * time_res
                } else {
                    0.0
                };
                (scroll, scroll + visible, "In view")
            }
        };

        spawn_local(async move {
            crate::web_util::sleep_ms(STATIC_DEBOUNCE_MS).await;
            // The tab can close while this runs, which disposes these signals.
            let is_latest = move || generation.try_get_untracked() == Some(this_run);
            if !is_latest() {
                return;
            }
            let Some((source, rate, duration)) = current_source() else {
                return;
            };
            let time_start = time_start.clamp(0.0, duration);
            let time_end = time_end.clamp(time_start, duration);
            let wanted = ((time_end - time_start) * rate) as usize;
            let len = wanted.min(MAX_STATIC_FRAMES);
            let start = (time_start * rate) as u64;
            let warmup = if band.is_some() {
                FILTER_WARMUP_FRAMES.min(start as usize)
            } else {
                0
            };
            let view = state.viewmode.channel_view().get_untracked();
            let Some(views) = sides(&*source, view) else {
                return;
            };
            let read =
                read_views_ready(&*source, &views, start - warmup as u64, len + warmup).await;
            if !is_latest() {
                return;
            }
            let Some([left, right]) = read.views.and_then(|v| <[Vec<f32>; 2]>::try_from(v).ok())
            else {
                *plot.borrow_mut() = Plot {
                    dirty: true,
                    ..Plot::default()
                };
                let _ = correlation.try_set(None);
                let _ = caption.try_set("Couldn't read the audio".to_string());
                return;
            };
            let left = band_limited(left, rate, band, warmup);
            let right = band_limited(right, rate, band, warmup);
            let levels = polar_levels(&left, &right, BINS);
            let shape = smoothed_amplitudes(&levels);
            {
                let mut p = plot.borrow_mut();
                p.norm = max_of(&shape);
                p.shape = shape;
                p.hold = Vec::new();
                p.mean_square = levels.mean_square;
                p.correlation = levels.correlation;
                p.dirty = true;
            }
            let _ = correlation.try_set(levels.correlation);
            let measured = len as f64 / rate;
            let text = if len < wanted {
                format!(
                    "{what}: first {} of {}{}",
                    secs_text(measured),
                    secs_text(time_end - time_start),
                    band_text(band)
                )
            } else {
                format!("{what}: {}{}", secs_text(measured), band_text(band))
            };
            let _ = caption.try_set(text);
        });
    });

    // Animation loop: measures the audio before the playhead while playing,
    // and redraws when the plot, the canvas size or the hover position changed.
    let alive = Arc::new(AtomicBool::new(true));
    {
        let alive = Arc::clone(&alive);
        on_cleanup(move || alive.store(false, Ordering::Relaxed));
    }
    let frame: Rc<RefCell<Option<Closure<dyn FnMut()>>>> = Rc::new(RefCell::new(None));
    let frame_for_start = Rc::clone(&frame);
    let request = |f: &Closure<dyn FnMut()>| {
        if let Some(window) = web_sys::window() {
            let _ = window.request_animation_frame(f.as_ref().unchecked_ref());
        }
    };
    *frame_for_start.borrow_mut() = Some(Closure::new(move || {
        if !alive.load(Ordering::Relaxed) {
            let _ = frame.borrow_mut().take();
            return;
        }
        // Blends a new measurement into the plot of moving audio (a file
        // playing, or the live mic) and sets the caption.
        let show_moving = |levels: PolarLevels, text: String| {
            let new_shape = smoothed_amplitudes(&levels);
            let mut p = plot.borrow_mut();
            if p.shape.len() != BINS {
                p.shape = vec![0.0; BINS];
            }
            if p.hold.len() != BINS {
                p.hold = vec![0.0; BINS];
            }
            for i in 0..BINS {
                p.shape[i] = 0.5 * p.shape[i] + 0.5 * new_shape[i];
                p.hold[i] = (p.hold[i] * HOLD_DECAY).max(p.shape[i]);
            }
            p.norm = (p.norm * NORM_DECAY).max(max_of(&p.shape));
            p.mean_square = levels.mean_square;
            p.correlation = match (p.correlation, levels.correlation) {
                (Some(old), Some(new)) => Some(0.85 * old + 0.15 * new),
                (_, new) => new,
            };
            p.dirty = true;
            let shown = p.correlation;
            drop(p);
            let changed = match (correlation.try_get_untracked().flatten(), shown) {
                (Some(a), Some(b)) => (a - b).abs() >= 0.005,
                (a, b) => a.is_some() != b.is_some(),
            };
            if changed {
                let _ = correlation.try_set(shown);
            }
            if caption.try_get_untracked().as_deref() != Some(text.as_str()) {
                let _ = caption.try_set(text);
            }
        };
        // A collapsed sidebar leaves the canvas with no width.
        let shown = canvas_ref
            .get_untracked()
            .is_some_and(|c| c.client_width() > 0);
        let playing = shown
            && state.playback.is_playing().get_untracked()
            && matches!(file_kind.try_get_untracked(), Some(FileKind::Stereo { .. }));
        if matches!(file_kind.try_get_untracked(), Some(FileKind::Live)) {
            // The live file holds only the mono mix, so the plot reads the
            // mic's most recent L/R from the mic backend.
            let is_tauri = state.is_tauri;
            let stereo = live_input_is_stereo(is_tauri);
            if live_mono.try_get_untracked() != Some(!stereo) {
                let _ = live_mono.try_set(!stereo);
            }
            let rate = current_rate().filter(|_| shown && stereo);
            if let Some(rate) = rate {
                let frames = ((PLAYING_WINDOW_SECS * rate) as usize).max(PLAYING_MIN_FRAMES);
                let (left, right) = live_stereo_tail(is_tauri, frames);
                if !left.is_empty() {
                    let text = format!("Live: last {}", secs_text(left.len() as f64 / rate));
                    show_moving(polar_levels(&left, &right, BINS), text);
                }
            }
        } else if playing {
            if let Some((source, rate, _)) = current_source() {
                let end = (state.playback.playhead_time().get_untracked().max(0.0) * rate) as u64;
                let len = ((PLAYING_WINDOW_SECS * rate) as usize).max(PLAYING_MIN_FRAMES);
                let start = end.saturating_sub(len as u64);
                let len = (end - start) as usize;
                // Audio that is not loaded keeps the last plot on screen.
                let band = band_of(state.interaction.selection().get_untracked());
                let warmup = if band.is_some() {
                    FILTER_WARMUP_FRAMES.min(start as usize)
                } else {
                    0
                };
                let (read_start, read_len) = (start - warmup as u64, len + warmup);
                let view = state.viewmode.channel_view().get_untracked();
                let sides = sides(&*source, view)
                    .filter(|_| len > 0 && region_ready(&*source, read_start, read_len));
                if let Some([left, right]) = sides {
                    let read = |view| source.read_region(view, read_start, read_len);
                    let left = band_limited(read(left), rate, band, warmup);
                    let right = band_limited(read(right), rate, band, warmup);
                    let levels = polar_levels(&left, &right, BINS);
                    show_moving(
                        levels,
                        format!(
                            "Playing: last {}{}",
                            secs_text(len as f64 / rate),
                            band_text(band)
                        ),
                    );
                }
            }
        }

        if let Some(canvas) = canvas_ref.get_untracked() {
            let size = fit_canvas(&canvas);
            let pointer = hover.try_get_untracked().flatten();
            let mut p = plot.borrow_mut();
            if p.dirty || p.drawn_size != size || p.drawn_hover != pointer {
                p.dirty = false;
                p.drawn_size = size;
                p.drawn_hover = pointer;
                draw(&canvas, &p, pointer);
                let readout = pointer
                    .and_then(|h| {
                        hover_readout(
                            &p,
                            h,
                            canvas.client_width() as f64,
                            canvas.client_height() as f64,
                        )
                    })
                    .unwrap_or_default();
                drop(p);
                if hover_text.try_get_untracked().as_deref() != Some(readout.as_str()) {
                    let _ = hover_text.try_set(readout);
                }
            }
        }

        if let Some(f) = frame.borrow().as_ref() {
            request(f);
        }
    }));
    if let Some(f) = frame_for_start.borrow().as_ref() {
        request(f);
    }

    // The choice plotted of a file with more than 2 channels, as the channel
    // menu names it.
    let channel_note = move || match file_kind.get() {
        FileKind::Stereo { chosen: Some(view) } => {
            let (source, ..) = current_source()?;
            let layout = source.channel_layout();
            Some(choice_name(view, source.channel_count(), layout.as_ref()))
        }
        _ => None,
    };

    let correlation_text = move || match correlation.get() {
        Some(c) => format!("{c:+.2}"),
        None => "a channel is silent".to_string(),
    };

    move || {
        let message = match file_kind.get() {
            FileKind::NoFile => Some("No file selected"),
            FileKind::Timeline => Some("Stereo image shows one recording, not a timeline"),
            FileKind::OneChannel => Some("This recording has one channel"),
            FileKind::MonoChosen => Some(
                "A mono option is chosen in the Ch menu. To plot left and right, choose one of its stereo options.",
            ),
            FileKind::Live => live_mono.get().then_some(
                "Live input is mono. To plot it, set Channels to Stereo in Microphone options.",
            ),
            FileKind::Stereo { .. } => None,
        };
        if let Some(message) = message {
            return view! {
                <div class="sidebar-panel">
                    <div class="sidebar-panel-empty">{message}</div>
                </div>
            }
            .into_any();
        }
        view! {
            <div class="sidebar-panel stereo-image-panel">
                <canvas
                    class="stereo-image-canvas"
                    node_ref=canvas_ref
                    on:mousemove=move |ev: web_sys::MouseEvent| {
                        hover.set(Some((ev.offset_x() as f64, ev.offset_y() as f64)));
                    }
                    on:mouseleave=move |_| hover.set(None)
                ></canvas>
                <div class="stereo-image-caption">{move || caption.get()}</div>
                <div class="stereo-image-caption stereo-image-hover">{move || hover_text.get()}</div>
                {move || channel_note().map(|note| view! {
                    <div class="stereo-image-caption">{note}</div>
                })}
                <div
                    class="stereo-corr"
                    title="+1: L and R are the same. 0: L and R are unrelated. -1: L and R are the same with opposite polarity."
                >
                    <div class="stereo-corr-head">
                        <span>"Correlation"</span>
                        <span class=move || {
                            if correlation.get().is_some() { "stereo-corr-value" } else { "stereo-corr-value missing" }
                        }>{correlation_text}</span>
                    </div>
                    <div class="stereo-corr-track">
                        <div class="stereo-corr-zero"></div>
                        <div
                            class="stereo-corr-marker"
                            style:display=move || if correlation.get().is_some() { "block" } else { "none" }
                            style:left=move || {
                                format!("{:.1}%", (correlation.get().unwrap_or(0.0) + 1.0) * 50.0)
                            }
                        ></div>
                    </div>
                    <div class="stereo-corr-scale">
                        <span>"-1"</span>
                        <span>"0"</span>
                        <span>"+1"</span>
                    </div>
                </div>
            </div>
        }
        .into_any()
    }
}
