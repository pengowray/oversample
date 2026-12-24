//! The Wave view of a streamed file: one too large to hold in memory, whose
//! samples past its first 30 s are read from the file when asked for.
//!
//! A plain read of a part that is not loaded gives silence, so nothing here
//! reads that way. Where the samples for a pixel have not been read yet (or
//! could not be read), the pixel is drawn as not read, with the same grey
//! hatching as the overview, and is drawn again when they arrive.
//!
//! - Zoomed out so far that a pixel covers more than one bucket of the level
//!   pass's whole-file envelope (`crate::level_pass::waves`), the plain wave
//!   is drawn from that envelope, as the overview is. Nothing is read for
//!   the view; the level pass fills the envelope from the start of the file.
//! - Closer in, the samples in and around the view are read in slices and
//!   kept as min/max cells (`crate::canvas::wave_cells`), as are the band
//!   split (Band wave with HFR, Triple) and the zero-crossing rate.
//!
//! Files held in memory come here while XForm changes their samples
//! (`crate::canvas::wave_xform`): the wave is then worked out in slices too,
//! and the parts still to do are drawn as not read. The level pass's envelope
//! is of the recording itself, so it is not used then.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use leptos::prelude::*;
use web_sys::CanvasRenderingContext2d;

use crate::audio::source::{AudioSource, ChannelView};
use crate::canvas::wave_cells::{self, CellKey, CellKind, WaveView};
use crate::canvas::wave_xform::WaveXform;
use crate::canvas::waveform_renderer::{
    band_label, compute_viewport, draw_center_line, draw_not_read, draw_selection,
    draw_triple_dividers, draw_triple_labels, TripleLane, TRIPLE_COLORS,
};
use crate::state::AppState;
use oversample_core::dsp::wave_envelope::OVERVIEW_BUCKETS;

/// What the canvas has when the wave is drawn again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnCanvas {
    /// Nothing, or a picture of another file or size.
    #[default]
    Nothing,
    /// This file with the view elsewhere or at another zoom.
    OtherView,
    /// This file, at the same place and zoom.
    SameView,
}

/// The streamed file being drawn and the part of it in view.
pub struct Streamed<'a> {
    pub state: AppState,
    pub source: &'a Arc<dyn AudioSource>,
    pub file_id: u64,
    pub sample_rate: u32,
    /// First and last sample in view.
    pub vis: (u64, u64),
    /// Samples per pixel.
    pub spp: f64,
    /// The wave beside the view is worked out too, for a view that can move.
    pub beside: bool,
    /// Bumped as slices of cells are filled, to redraw.
    pub tick: RwSignal<u32>,
    /// What XForm does to the samples.
    pub xform: Option<Arc<WaveXform>>,
    pub on_canvas: OnCanvas,
}

impl Streamed<'_> {
    /// Asks for the cells of `kind` for the view. `None` when none are ready
    /// and the picture on the canvas is to stay until they are.
    pub fn cells(&self, kind: CellKind) -> Option<CellKey> {
        let key = CellKey::new(self.source, self.sample_rate, kind).with_xform(self.xform.clone());
        let (a0, a1) = self.vis;
        wave_cells::request(
            self.source,
            &key,
            self.vis,
            self.spp,
            self.beside,
            self.tick,
        );
        let stays = match (self.on_canvas, wave_cells::waiting(&key, a0, a1)) {
            (_, None) | (OnCanvas::Nothing, _) => false,
            (OnCanvas::SameView, Some(_)) => true,
            (OnCanvas::OtherView, Some(ms)) => !wave_cells::long_wait(ms),
        };
        (!stays).then_some(key)
    }
}

/// The plain wave per pixel from the level pass's envelope, when the view is
/// zoomed out so far that a pixel covers more than one of its buckets.
fn envelope_columns(s: &Streamed, v: &WaveView, cv: ChannelView) -> Option<wave_cells::Columns> {
    let total = s.source.total_samples();
    // The envelope's bucket size before reading it, so a zoomed-in view
    // does not subscribe to the level pass's progress.
    let planned = total.div_ceil(OVERVIEW_BUCKETS as u64).max(1);
    if s.spp < planned as f64 {
        return None;
    }
    crate::level_pass::ensure(s.state, s.file_id);
    let spans = wave_cells::pixel_spans(v).0;
    let values = match crate::level_pass::waves(s.file_id, s.sample_rate, &s.source) {
        Some(waves) => match waves.view(cv) {
            Some(env) if s.spp < env.frames_per_bucket() as f64 => return None,
            Some(env) => spans.iter().map(|&(_, a0, a1)| env.range(a0, a1)).collect(),
            // Left minus right of a mono file is silence.
            None => vec![Some((0.0, 0.0)); spans.len()],
        },
        None => vec![None; spans.len()],
    };
    Some(wave_cells::Columns {
        spans,
        line_mode: false,
        values: vec![values],
        stand_in: false,
    })
}

/// One wave as min/max bars per pixel (a line through single samples in
/// `line_mode`), centred on `mid` with `half` pixels for full scale. The
/// same strokes as `waveform_renderer` draws for a file in memory.
#[allow(clippy::too_many_arguments)]
fn paint_layer(
    ctx: &CanvasRenderingContext2d,
    spans: &[(f64, u64, u64)],
    values: &[Option<(f32, f32)>],
    line_mode: bool,
    mid: f64,
    half: f64,
    gain: f64,
    color: &str,
) {
    ctx.set_stroke_style_str(color);
    ctx.set_line_width(1.0);
    ctx.begin_path();
    let y = |v: f32| mid - v as f64 * gain * half * 0.9;
    let mut pen_down = false;
    for (&(x, _, _), value) in spans.iter().zip(values) {
        let Some((lo, hi)) = *value else {
            pen_down = false;
            continue;
        };
        if line_mode {
            if pen_down {
                ctx.line_to(x, y(lo));
            } else {
                ctx.move_to(x, y(lo));
                pen_down = true;
            }
        } else {
            ctx.move_to(x, y(hi));
            ctx.line_to(x, y(lo));
        }
    }
    ctx.stroke();
}

/// Hatch the runs of pixels where `missing` is true, from `top` for
/// `height` pixels.
fn hatch(
    ctx: &CanvasRenderingContext2d,
    spans: &[(f64, u64, u64)],
    missing: impl Fn(usize) -> bool,
    top: f64,
    height: f64,
) {
    let mut k = 0;
    while k < spans.len() {
        if !missing(k) {
            k += 1;
            continue;
        }
        let start = k;
        while k < spans.len() && missing(k) {
            k += 1;
        }
        let x0 = spans[start].0;
        let x1 = spans[k - 1].0 + 1.0;
        draw_not_read(ctx, x0, top, x1 - x0, height);
    }
}

/// Hatch the pixels where any of `bands` has no value.
pub(crate) fn hatch_columns(
    ctx: &CanvasRenderingContext2d,
    cols: &wave_cells::Columns,
    bands: &[usize],
    v: &WaveView,
) {
    hatch(
        ctx,
        &cols.spans,
        |k| bands.iter().any(|&b| cols.values[b][k].is_none()),
        0.0,
        v.height,
    );
}

/// Background and selection, as the in-memory renderer draws them.
fn background(ctx: &CanvasRenderingContext2d, v: &WaveView) {
    ctx.set_fill_style_str("#0a0a0a");
    ctx.fill_rect(0.0, 0.0, v.width, v.height);
    let vp = viewport(v);
    draw_selection(ctx, v.selection, &vp, v.width, v.height);
}

fn viewport(v: &WaveView) -> crate::canvas::waveform_renderer::WaveViewport {
    compute_viewport(
        v.total_duration,
        v.sample_rate,
        v.scroll,
        v.zoom,
        v.time_resolution,
        v.width,
        v.height,
        0,
    )
}

/// The whole view as not read: the left/right overlay before any of its
/// cells are ready.
pub fn draw_nothing_read(
    ctx: &CanvasRenderingContext2d,
    s: &Streamed,
    v: &WaveView,
    mode: &'static str,
) {
    background(ctx, v);
    let spans = wave_cells::pixel_spans(v).0;
    let cols = wave_cells::Columns {
        values: vec![vec![None; spans.len()]],
        spans,
        line_mode: false,
        stand_in: false,
    };
    hatch_columns(ctx, &cols, &[0], v);
    record(s.file_id, mode, v, &cols);
}

/// The plain wave: Simple, and Band wave without HFR. False when the picture
/// on the canvas stays (see [`Streamed::cells`]).
pub fn draw_wave(
    ctx: &CanvasRenderingContext2d,
    s: &Streamed,
    v: &WaveView,
    cv: ChannelView,
    color: &str,
) -> bool {
    let envelope = match s.xform {
        None => envelope_columns(s, v, cv),
        Some(_) => None,
    };
    let cols = match envelope {
        Some(cols) => {
            wave_cells::stop();
            cols
        }
        None => {
            let Some(key) = s.cells(CellKind::Wave { view: cv }) else {
                return false;
            };
            wave_cells::columns(&key, v, 1)
        }
    };
    background(ctx, v);
    let mid = v.height / 2.0;
    draw_center_line(ctx, mid, v.width);
    let gain = 10f64.powf(v.gain_db / 20.0);
    paint_layer(
        ctx,
        &cols.spans,
        &cols.values[0],
        cols.line_mode,
        mid,
        mid,
        gain,
        color,
    );
    hatch_columns(ctx, &cols, &[0], v);
    record(s.file_id, "wave", v, &cols);
    true
}

/// Band wave with HFR (`lanes` `None`): the whole wave dimmed with the band
/// `lo..hi` Hz over it. Triple: the `lanes` from
/// `waveform_renderer::triple_lanes` for that band, top first. False when the
/// picture on the canvas stays.
pub fn draw_split(
    ctx: &CanvasRenderingContext2d,
    s: &Streamed,
    v: &WaveView,
    cv: ChannelView,
    (lo, hi): (f64, f64),
    lanes: Option<&[TripleLane]>,
) -> bool {
    let Some(key) = s.cells(CellKind::Split { lo, hi, view: cv }) else {
        return false;
    };
    let cols = wave_cells::columns(&key, v, 4);
    background(ctx, v);
    let gain = 10f64.powf(v.gain_db / 20.0);
    let (spans, line) = (&cols.spans, cols.line_mode);
    ctx.set_font("10px sans-serif");
    if let Some(lanes) = lanes {
        // The lanes and colours of `waveform_renderer::draw_waveform_triple`.
        let lane = v.height / lanes.len().max(1) as f64;
        draw_triple_dividers(ctx, lanes.len(), v.width, v.height);
        for (row, l) in lanes.iter().enumerate() {
            let mid = row as f64 * lane + lane / 2.0;
            paint_layer(
                ctx,
                spans,
                &cols.values[l.band],
                line,
                mid,
                lane / 2.0,
                gain,
                TRIPLE_COLORS[l.band],
            );
        }
        let bands: Vec<usize> = lanes.iter().map(|l| l.band).collect();
        hatch_columns(ctx, &cols, &bands, v);
        draw_triple_labels(ctx, lanes, v.height, v.sample_rate);
    } else {
        let mid = v.height / 2.0;
        draw_center_line(ctx, mid, v.width);
        paint_layer(
            ctx,
            spans,
            &cols.values[3],
            line,
            mid,
            mid,
            gain,
            "rgba(100, 170, 100, 0.35)",
        );
        paint_layer(
            ctx,
            spans,
            &cols.values[1],
            line,
            mid,
            mid,
            gain,
            "rgba(80, 140, 255, 0.7)",
        );
        hatch_columns(ctx, &cols, &[1, 3], v);
        ctx.set_fill_style_str("rgba(255, 255, 255, 0.35)");
        ctx.set_font("10px sans-serif");
        let _ = ctx.fill_text(&band_label(lo, hi, v.sample_rate), 4.0, 12.0);
    }
    record(s.file_id, "split", v, &cols);
    true
}

/// The zero-crossing rate chart (ZC playback): bins in and around the view,
/// computed from the samples read there. False when the picture on the canvas
/// stays.
pub fn draw_zc(
    ctx: &CanvasRenderingContext2d,
    s: &Streamed,
    v: &WaveView,
    cv: ChannelView,
    filter: crate::components::zc_chart::ZcFilter,
    lowest_bat_hz: f32,
    max_freq_khz: f64,
) -> bool {
    let bin = wave_cells::zc_bin_samples(s.sample_rate);
    let Some(key) = s.cells(CellKind::Zc {
        view: cv,
        filter,
        lowest_bat_hz,
        bin,
    }) else {
        return false;
    };
    let bin_secs = bin as f64 / s.sample_rate as f64;
    let total_bins = s.source.total_samples().div_ceil(bin) as usize;
    let first = (s.vis.0 / bin) as usize;
    let last = (s.vis.1.div_ceil(bin) as usize + 2).min(total_bins);
    let first = first.saturating_sub(1).min(last);
    let bins = wave_cells::zc_bins(&key, first, last);
    let drawn: Vec<(f64, bool)> = bins.iter().map(|b| b.unwrap_or((0.0, false))).collect();
    crate::canvas::waveform_renderer::draw_zc_rate_from(
        ctx,
        &drawn,
        first,
        bin_secs,
        v.total_duration,
        v.scroll,
        v.zoom,
        v.time_resolution,
        v.width,
        v.height,
        v.selection,
        max_freq_khz,
    );
    // Per pixel: the highest rate of its bins, `None` when none was read.
    let (spans, _) = wave_cells::pixel_spans(v);
    let rates: Vec<Option<(f32, f32)>> = spans
        .iter()
        .map(|&(_, a0, a1)| {
            let b0 = (a0 / bin) as usize;
            let b1 = (a1.div_ceil(bin) as usize).max(b0 + 1);
            let mut top: Option<f32> = None;
            for b in b0..b1 {
                let Some(i) = b.checked_sub(first) else {
                    continue;
                };
                if let Some(Some((hz, _))) = bins.get(i) {
                    top = Some(top.map_or(*hz as f32, |t: f32| t.max(*hz as f32)));
                }
            }
            top.map(|hz| (hz, hz))
        })
        .collect();
    let cols = wave_cells::Columns {
        spans,
        line_mode: false,
        values: vec![rates],
        stand_in: false,
    };
    hatch_columns(ctx, &cols, &[0], v);
    record(s.file_id, "zc", v, &cols);
    true
}

/// What the Wave view last drew for a streamed file or after XForm, for the
/// test hook.
pub struct Drawn {
    pub file_id: u64,
    pub mode: &'static str,
    /// Time at the left edge of the first column, in seconds.
    pub first_time: f64,
    pub secs_per_px: f64,
    /// Per band or channel, per pixel column: `(min, max)` without gain, or
    /// for the zero-crossing chart `(Hz, Hz)`; `None` where not read.
    pub bands: Vec<Vec<Option<(f32, f32)>>>,
    /// See [`wave_cells::Columns::stand_in`].
    pub stand_in: bool,
}

thread_local! {
    static DRAWN: RefCell<Option<Drawn>> = const { RefCell::new(None) };
    static DRAWS: Cell<u32> = const { Cell::new(0) };
}

/// Keep what was drawn on screen, for the test hook.
pub fn record(file_id: u64, mode: &'static str, v: &WaveView, cols: &wave_cells::Columns) {
    if wave_cells::exporting() {
        return;
    }
    let vp = viewport(v);
    let first_x = cols.spans.first().map_or(0.0, |s| s.0);
    let (first_time, secs_per_px) = if vp.px_per_sec > 0.0 {
        (
            vp.start_time + (first_x - vp.data_x) / vp.px_per_sec,
            1.0 / vp.px_per_sec,
        )
    } else {
        (0.0, 0.0)
    };
    DRAWN.with(|d| {
        *d.borrow_mut() = Some(Drawn {
            file_id,
            mode,
            first_time,
            secs_per_px,
            bands: cols.values.clone(),
            stand_in: cols.stand_in,
        })
    });
    DRAWS.with(|n| n.set(n.get().wrapping_add(1)));
}

/// The last drawing of a streamed file's Wave view and the number of
/// drawings so far.
pub fn with_drawn<R>(f: impl FnOnce(Option<&Drawn>, u32) -> R) -> R {
    let draws = DRAWS.with(|n| n.get());
    DRAWN.with(|d| f(d.borrow().as_ref(), draws))
}

/// Whether the last drawing has any of the wave in it.
pub fn drew_some() -> bool {
    with_drawn(|drawn, _| {
        drawn.is_some_and(|d| d.bands.iter().any(|band| band.iter().any(Option::is_some)))
    })
}
