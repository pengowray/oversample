//! Min/max cells for two Wave view displays that need more than the mono
//! buffer: "Stacked bands" (one lane per frequency band) and the left/right
//! overlay in Simple mode.
//!
//! A cell holds the lowest and highest value of a run of `cell` samples, per
//! band or channel, so drawing folds a few cells per pixel instead of
//! scanning raw samples. Cells cover the visible range plus a margin on each
//! side, so small scrolls need no new work.
//!
//! Filling the cells can take hundreds of milliseconds, so it runs in a
//! `spawn_local` task that works in slices and yields between them. The draw
//! Effect calls [`request`] each time it draws. Until the new cells are ready
//! it keeps drawing the previous ones (`done`), with the new task's finished
//! slices (`pending`) drawn over them. Each finished slice bumps the caller's
//! tick signal so the Effect redraws. A newer request that the running task
//! does not cover bumps `gen`, and the old task stops at its next slice.
//!
//! How band lanes are filled depends on how many samples are in view:
//! - Up to [`EXACT_MAX_VISIBLE`]: each slice is split into bands with
//!   [`split_bands_fft`] and the cells hold the band waveforms' min and max.
//! - More: each band's level comes from short FFT frames
//!   ([`band_peak_frames`]), and a cell holds ± that level. Filtering every
//!   sample of a long view would take seconds, and at that zoom each pixel
//!   spans several frames anyway.
//!
//! For a streamed file (`crate::canvas::wave_streamed`) the cells also hold
//! the plain wave, the band split of Band wave and Triple, and the
//! zero-crossing rate, so those are read and worked out for the part in
//! view instead of from the file's first 30 s.
//!
//! With XForm on, the cells of every display are filled from the samples
//! after XForm's stages (`crate::canvas::wave_xform`), also for a file held in
//! memory. The slices are then short, and share the time of each frame with
//! the spectrogram's tiles (`tile_work::next_other_slice`), except when the
//! wave is behind a view that moves ([`Late`]). When a setting changes, the
//! cells of the setting before are drawn until the new ones have the view, or
//! [`SWAP_MS`] later a part of it.
//!
//! Zooming in makes new, finer cells. The cells of the wider view are kept
//! beside them (`CellsState::wide`), for zooming out again.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use leptos::prelude::*;
use web_sys::CanvasRenderingContext2d;

use crate::audio::source::{AudioSource, ChannelView};
use crate::canvas::tile_work::{next_other_slice, now_ms};
use crate::canvas::wave_xform::WaveXform;
use crate::canvas::waveform_renderer::{
    compute_viewport, draw_center_line, draw_selection, WAVEFORM_GREEN,
};
use crate::dsp::band_lanes::{band_peak_frames, peak_frame_len};
use crate::dsp::filters::{split_bands_fft, split_three_bands_fft};
use crate::dsp::zc_divide::THRESHOLD_BLOCK_SAMPLES;
use crate::web_util::yield_now;

/// Most samples in view for exact band filtering. At 384 kHz this is 2.6 s.
const EXACT_MAX_VISIBLE: u64 = 1_000_000;
/// Most samples for exact band filtering, view and margins together.
const EXACT_MAX_RANGE: u64 = 2_000_000;
/// The same for the three-band split, which costs about a third as much:
/// 21 s in view at 192 kHz.
const SPLIT_EXACT_MAX_VISIBLE: u64 = 4_000_000;
const SPLIT_EXACT_MAX_RANGE: u64 = 8_000_000;
/// Zero-crossing bins, in seconds.
pub const ZC_BIN_SECS: f64 = 0.001;
/// Samples read before and after a slice of zero-crossing bins, so the
/// band-pass, the level envelope and the crossing detector have settled.
const ZC_PAD: u64 = 8192;
/// Samples per exact-filter slice: about 8 ms natively for 10 bands, so a
/// few tens of ms in WASM.
const EXACT_SLICE: u64 = 65_536;
/// Samples per slice for band levels.
const PEAKS_SLICE: u64 = 524_288;
/// Samples per slice for the left/right min/max (two channels are read and
/// de-interleaved, so a 1M slice took about 60 ms).
const MINMAX_SLICE: u64 = 262_144;
/// Extra samples filtered on each side of an exact slice, so the slice's own
/// samples see the whole 4096-sample filter frame.
const FILTER_PAD: u64 = 4096;
/// A range up to this size is filled during the draw, without a task, when
/// its samples are already in memory.
const SYNC_MAX_EXACT: u64 = 98_304;
const SYNC_MAX_MINMAX: u64 = 262_144;
/// The same for a wave after XForm, whose stages take longer for each sample.
/// ZC is never worked out during the draw: it reads whole blocks.
const SYNC_MAX_XFORM: u64 = 32_768;
/// Samples per slice after XForm.
const XFORM_SLICE: u64 = 16_384;
/// The same for ZC, which reads one or two whole blocks for it.
const XFORM_SLICE_ZC: u64 = 65_536;
/// Least samples worked out on each side of the view after ZC: they are in
/// the blocks that are read for the view.
const ZC_MARGIN_MIN: u64 = THRESHOLD_BLOCK_SAMPLES as u64;
/// Most samples per cell after XForm, so that a slice stays short.
const XFORM_CELL_MAX: u64 = XFORM_SLICE;
/// How long the wave of the settings before stays when the new wave has only
/// a part of the view.
const SWAP_MS: f64 = 250.0;
/// When a view that moves has lacked some of its wave for this long, the wave
/// after XForm gets [`LATE_SLICE_MS`] at a time and does not wait for frames.
/// A slow device then draws fewer frames, with the wave in them.
const LATE_AFTER_MS: f64 = 250.0;
/// As long as the spectrogram's tiles get when they are late.
const LATE_SLICE_MS: f64 = 24.0;
/// Slices worked out in one go then. Every read has padding on both sides, so
/// this takes less time for each sample.
const LATE_SLICES: usize = 3;
/// A view that has not moved for this long is still.
const STILL_AFTER_MS: f64 = 500.0;
/// Time between two redraws while a wave after XForm is worked out.
const XFORM_TICK_MS: f64 = 80.0;
/// Cells folded per pixel before a coarser set is computed.
const MAX_CELLS_PER_PX: f64 = 16.0;
/// When the view comes within this share of its width of the computed
/// range's edge, the next range is computed before it is needed.
const EDGE_SHARE: f64 = 0.15;

const EMPTY: (f32, f32) = (f32::INFINITY, f32::NEG_INFINITY);

/// What the cells hold.
#[derive(Clone, Debug, PartialEq)]
pub enum CellKind {
    /// One set of cells per band. `edges` are from `band_lane_edges`, lowest
    /// first; `view` is the channel view the bands are read through.
    Lanes { edges: Vec<f64>, view: ChannelView },
    /// Channel 0 (left) and channel 1 (right).
    LeftRight,
    /// One channel view's samples: a streamed file's plain wave.
    Wave { view: ChannelView },
    /// Below, inside and above the band `lo..hi` Hz, then the unfiltered
    /// wave: a streamed file's Band wave with HFR, and Triple.
    Split { lo: f64, hi: f64, view: ChannelView },
    /// Zero-crossing rate in bins of `bin` samples (see [`zc_bin_samples`]):
    /// a streamed file's ZC chart. One cell per bin, holding
    /// `(rate in Hz, 1.0 when armed else 0.0)` instead of a min and max.
    Zc {
        view: ChannelView,
        filter: crate::components::zc_chart::ZcFilter,
        lowest_bat_hz: f32,
        bin: u64,
    },
}

/// Samples per zero-crossing bin, as `zc_rate_per_bin` counts them.
pub fn zc_bin_samples(sample_rate: u32) -> u64 {
    ((sample_rate as f64 * ZC_BIN_SECS) as u64).max(1)
}

/// Band edges of a [`CellKind::Split`]: 0, `lo`, `hi`, Nyquist.
fn split_edges(lo: f64, hi: f64, sample_rate: u32) -> Vec<f64> {
    let nyquist = sample_rate as f64 / 2.0;
    let hi = hi.clamp(0.0, nyquist);
    vec![0.0, lo.clamp(0.0, hi), hi, nyquist]
}

/// Which file and display the cells belong to.
#[derive(Clone, Debug, PartialEq)]
pub struct CellKey {
    source_id: usize,
    total: u64,
    sample_rate: u32,
    kind: CellKind,
    /// What XForm does to the samples. `None` for the recording itself.
    xform: Option<Arc<WaveXform>>,
}

impl CellKey {
    pub fn new(source: &Arc<dyn AudioSource>, sample_rate: u32, kind: CellKind) -> Self {
        CellKey {
            source_id: Arc::as_ptr(source) as *const u8 as usize,
            total: source.total_samples(),
            sample_rate,
            kind,
            xform: None,
        }
    }

    /// The same display of the samples after `xform`.
    pub fn with_xform(self, xform: Option<Arc<WaveXform>>) -> Self {
        CellKey { xform, ..self }
    }

    /// Whether both are the same display of the same file, with other
    /// settings.
    fn akin(&self, other: &CellKey) -> bool {
        self.source_id == other.source_id
            && self.total == other.total
            && self.sample_rate == other.sample_rate
            && std::mem::discriminant(&self.kind) == std::mem::discriminant(&other.kind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Method {
    /// Raw min/max of each channel.
    MinMax,
    /// Band waveforms from `split_bands_fft`.
    Exact,
    /// ± band level from `band_peak_frames` with this frame length.
    Peaks { frame: usize },
    /// Zero-crossing rate per bin.
    Zc,
}

#[derive(Clone, Debug, PartialEq)]
struct Plan {
    key: CellKey,
    /// First sample of cell 0 (a multiple of `cell`).
    start: u64,
    /// End of the range, at most the file's length.
    end: u64,
    /// Samples per cell.
    cell: u64,
    method: Method,
    /// Middle of the view when planned: slices nearest it are done first.
    focus: u64,
}

/// Most samples in view, and in view and margins together, for exact band
/// filtering of `kind`.
fn exact_limits(kind: &CellKind) -> (u64, u64) {
    match kind {
        CellKind::Split { .. } => (SPLIT_EXACT_MAX_VISIBLE, SPLIT_EXACT_MAX_RANGE),
        _ => (EXACT_MAX_VISIBLE, EXACT_MAX_RANGE),
    }
}

fn method_for(key: &CellKey, vis_len: u64) -> Method {
    let banded = |edges: &[f64]| {
        if vis_len <= exact_limits(&key.kind).0 {
            Method::Exact
        } else {
            Method::Peaks {
                frame: peak_frame_len(key.sample_rate, edges),
            }
        }
    };
    match &key.kind {
        CellKind::LeftRight | CellKind::Wave { .. } => Method::MinMax,
        CellKind::Lanes { edges, .. } => banded(edges),
        CellKind::Split { lo, hi, .. } => banded(&split_edges(*lo, *hi, key.sample_rate)),
        CellKind::Zc { .. } => Method::Zc,
    }
}

impl CellKey {
    /// The least margin on each side of the view, in samples.
    fn margin_min(&self) -> u64 {
        match &self.xform {
            Some(x) if x.is_zc() => ZC_MARGIN_MIN,
            _ => 0,
        }
    }
}

/// The cells for the view `vis_start..vis_end`, and with `beside` for a margin
/// on each side of it.
fn make_plan(key: &CellKey, vis_start: u64, vis_end: u64, spp: f64, beside: bool) -> Plan {
    let vis_len = vis_end.saturating_sub(vis_start).max(1);
    let method = method_for(key, vis_len);
    let mut cell = ((spp / 2.0).floor() as u64).max(1);
    if key.xform.is_some() {
        // A power of two, so that zooming out can use the cells there are
        // (`CellSet::take_from`).
        cell = (1 << cell.ilog2()).min(XFORM_CELL_MAX);
    }
    // A whole view width on each side where the work allows: following the
    // playhead turns the page by one view width, and the next page is then
    // already computed (and the one after starts, as the view is near the
    // range's edge).
    let margin = match method {
        Method::Exact => {
            let range = exact_limits(&key.kind).1;
            vis_len.min(range.saturating_sub(vis_len) / 2)
        }
        Method::Peaks { frame } => {
            // Every cell must hold at least one frame centre.
            let hop = (frame as u64 / 2).max(1);
            cell = cell.div_ceil(hop) * hop;
            vis_len / 2
        }
        Method::MinMax => vis_len,
        Method::Zc => {
            // One cell per bin, so the bins line up with the file's.
            if let CellKind::Zc { bin, .. } = key.kind {
                cell = bin;
            }
            vis_len / 2
        }
    };
    let margin = if beside {
        margin.max(key.margin_min())
    } else {
        0
    };
    let start = vis_start.saturating_sub(margin) / cell * cell;
    let end = (vis_end + margin).min(key.total).max(start);
    Plan {
        key: key.clone(),
        start,
        end,
        cell,
        method,
        focus: vis_start + vis_len / 2,
    }
}

/// Cells for one plan, filled slice by slice.
struct CellSet {
    plan: Plan,
    /// `[band or channel][cell]`; `EMPTY` until filled.
    bands: Vec<Vec<(f32, f32)>>,
    /// Largest absolute value seen so far.
    peak: f32,
    /// The same for each band or channel.
    band_peaks: Vec<f32>,
    /// Slice starts not yet taken, nearest the view first.
    slices_left: Vec<u64>,
    slices_total: usize,
    /// Slices taken but not yet filled.
    in_flight: usize,
}

enum Fold {
    Full((f32, f32)),
    Partial((f32, f32)),
    Missing,
}

impl CellSet {
    fn new(plan: Plan) -> Self {
        let n_bands = match &plan.key.kind {
            CellKind::Lanes { edges, .. } => edges.len().saturating_sub(1).max(1),
            CellKind::LeftRight => 2,
            CellKind::Wave { .. } | CellKind::Zc { .. } => 1,
            CellKind::Split { .. } => 4,
        };
        let n_cells = (plan.end - plan.start).div_ceil(plan.cell) as usize;
        let slice = slice_len(&plan);
        let slices: Vec<u64> = (plan.start..plan.end).step_by(slice as usize).collect();
        let slices_total = slices.len();
        let mut set = CellSet {
            plan,
            bands: vec![vec![EMPTY; n_cells]; n_bands],
            peak: 0.0,
            band_peaks: vec![0.0; n_bands],
            slices_left: slices,
            slices_total,
            in_flight: 0,
        };
        set.sort_slices();
        set
    }

    /// Puts the slices nearest the plan's focus last, where they are taken
    /// from.
    fn sort_slices(&mut self) {
        let middle = slice_len(&self.plan) / 2;
        let focus = self.plan.focus;
        self.slices_left
            .sort_by_key(|&s| std::cmp::Reverse((s + middle).abs_diff(focus)));
    }

    /// The view has moved to be around `focus`: the slices there go next.
    fn aim(&mut self, focus: u64) {
        if focus.abs_diff(self.plan.focus) >= slice_len(&self.plan) {
            self.plan.focus = focus;
            self.sort_slices();
        }
    }

    /// The slices filled, and all slices.
    fn slices_done(&self) -> (usize, usize) {
        let left = self.slices_left.len() + self.in_flight;
        (self.slices_total - left, self.slices_total)
    }

    /// How many samples have been worked out.
    fn filled(&self) -> u64 {
        self.slices_done().0 as u64 * slice_len(&self.plan)
    }

    /// Whether these cells are of all the samples that `other`'s are of.
    fn covers(&self, other: &CellSet) -> bool {
        self.plan.start <= other.plan.start && self.plan.end >= other.plan.end
    }

    fn end(&self) -> u64 {
        self.plan.end
    }

    fn is_complete(&self) -> bool {
        self.slices_left.is_empty() && self.in_flight == 0
    }

    /// Whether these cells can draw the view without recomputing.
    fn suits(&self, want: &Plan, vis_start: u64, vis_end: u64, spp: f64) -> bool {
        let p = &self.plan;
        p.key == want.key
            && p.method == want.method
            && p.start <= vis_start
            && (p.end >= vis_end || p.end >= p.key.total)
            // The planned cell size always suits its own view (band levels
            // round the cell up to a whole number of frame hops, which can
            // exceed the samples per pixel).
            && (p.cell == want.cell
                || (p.cell as f64 <= spp.max(1.0) && p.cell as f64 * MAX_CELLS_PER_PX >= spp))
    }

    /// Whether the view is close enough to an edge of the range to compute
    /// the next range now.
    fn near_edge(&self, vis_start: u64, vis_end: u64) -> bool {
        let p = &self.plan;
        let slack = (vis_end.saturating_sub(vis_start) as f64 * EDGE_SHARE) as u64;
        let slack = slack.max(p.key.margin_min() / 2);
        (p.start > 0 && vis_start < p.start + slack)
            || (p.end < p.key.total && vis_end + slack > p.end)
    }

    /// Take the next slice: its start and the samples to read for it.
    fn take_slice(&mut self) -> Option<SliceRead> {
        self.take_slices(1)
    }

    /// The next slice, and of the ones that go on from it on either side as
    /// many as make `most` together.
    fn take_slices(&mut self, most: usize) -> Option<SliceRead> {
        let len = slice_len(&self.plan);
        let mut start = self.slices_left.pop()?;
        let mut n = 1;
        while n < most {
            let end = start + n as u64 * len;
            let beside = |&s: &u64| s == end || s + len == start;
            let Some(i) = self.slices_left.iter().rposition(beside) else {
                break;
            };
            start = start.min(self.slices_left.remove(i));
            n += 1;
        }
        self.in_flight += n;
        Some(slice_read(&self.plan, start, n))
    }

    /// Copies the cells that `old` has of the same display, and leaves out the
    /// slices that are then filled. Its cells can be shorter than these.
    fn take_from(&mut self, old: &CellSet) {
        let (p, q) = (&self.plan, &old.plan);
        if p.key != q.key || p.method != q.method || !p.cell.is_multiple_of(q.cell) {
            return;
        }
        let slice = slice_len(p);
        let bands = &mut self.bands;
        let (peak, band_peaks) = (&mut self.peak, &mut self.band_peaks);
        self.slices_left.retain(|&s| {
            let e = (s + slice).min(p.end);
            if s < q.start || e > q.end || !(s - q.start).is_multiple_of(q.cell) {
                return true;
            }
            let from = ((s - q.start) / q.cell) as usize;
            let to = (e - q.start).div_ceil(q.cell) as usize;
            if old.bands.iter().any(|b| b[from..to].contains(&EMPTY)) {
                return true;
            }
            let first = ((s - p.start) / p.cell) as usize;
            let step = (p.cell / q.cell) as usize;
            for (b, (band, had)) in bands.iter_mut().zip(&old.bands).enumerate() {
                for (into, cells) in band[first..].iter_mut().zip(had[from..to].chunks(step)) {
                    for &(lo, hi) in cells {
                        *into = (into.0.min(lo), into.1.max(hi));
                    }
                    let top = into.0.abs().max(into.1.abs());
                    *peak = peak.max(top);
                    band_peaks[b] = band_peaks[b].max(top);
                }
            }
            false
        });
    }

    /// Whether these cells can take the place of other ones in a view of
    /// samples `a0..a1`: they have all of it, or `part` is enough.
    fn has(&self, a0: u64, a1: u64, part: bool) -> bool {
        let p = &self.plan;
        let (from, to) = (a0.max(p.start), a1.min(p.end));
        if from >= to {
            return false;
        }
        let whole = p.start <= a0 && p.end >= a1.min(p.key.total);
        if whole && self.is_complete() {
            // Also when some of its samples could not be read.
            return true;
        }
        let cells = &self.bands[0][((from - p.start) / p.cell) as usize..]
            [..((to - 1 - p.start) / p.cell - (from - p.start) / p.cell) as usize + 1];
        let filled = |c: &(f32, f32)| c.0.is_finite();
        if part {
            cells.iter().any(filled)
        } else {
            whole && cells.iter().all(filled)
        }
    }

    /// Fill the cells of one slice from what was read for it (`None` when
    /// the samples could not be loaded; its cells stay empty).
    fn fill(&mut self, read: &SliceRead, data: Option<Vec<Vec<f32>>>) {
        self.in_flight = self.in_flight.saturating_sub(read.slices);
        let Some(mut data) = data else { return };
        let plan = &self.plan;
        if let Some(xform) = &plan.key.xform {
            let total = plan.key.total;
            let (start, _) = read.file_span(total);
            // The samples that the display needs, out of what was read.
            let (a, n) = read.display_span(total);
            let from = (a - start) as usize;
            for (side, buf) in data.iter_mut().enumerate() {
                let out = xform.apply(buf, start, plan.key.sample_rate, side);
                *buf = out[from.min(out.len())..(from + n).min(out.len())].to_vec();
            }
        }
        let (s, e) = (read.slice_start, read.slice_end);
        let cell_of = |abs: u64| ((abs - plan.start) / plan.cell) as usize;
        let mut peak = self.peak;
        let band_peaks = &mut self.band_peaks;
        let mut fold_in = |b: usize, band: &mut Vec<(f32, f32)>, abs: u64, lo: f32, hi: f32| {
            let c = &mut band[cell_of(abs)];
            c.0 = c.0.min(lo);
            c.1 = c.1.max(hi);
            let top = lo.abs().max(hi.abs());
            peak = peak.max(top);
            band_peaks[b] = band_peaks[b].max(top);
        };
        match plan.method {
            Method::MinMax => {
                for (b, (band, buf)) in self.bands.iter_mut().zip(&data).enumerate() {
                    let padded = padded(buf, read, plan.key.total);
                    for (i, &v) in padded.iter().enumerate().take((e - s) as usize) {
                        fold_in(b, band, s + i as u64, v, v);
                    }
                }
            }
            Method::Exact => {
                let buf = padded(&data[0], read, plan.key.total);
                let sr = plan.key.sample_rate;
                let split = match &plan.key.kind {
                    CellKind::Lanes { edges, .. } => {
                        split_bands_fft(&buf, sr, &edges[1..edges.len() - 1])
                    }
                    CellKind::Split { lo, hi, .. } => {
                        let edges = split_edges(*lo, *hi, sr);
                        let (below, inside, above) =
                            split_three_bands_fft(&buf, sr, edges[1], edges[2]);
                        vec![below, inside, above, buf.clone()]
                    }
                    _ => return,
                };
                let off = (s as i64 - read.read_start) as usize;
                for (b, (band, out)) in self.bands.iter_mut().zip(&split).enumerate() {
                    for i in 0..(e - s) as usize {
                        let v = out[off + i];
                        fold_in(b, band, s + i as u64, v, v);
                    }
                }
            }
            Method::Peaks { frame } => {
                let edges = match &plan.key.kind {
                    CellKind::Lanes { edges, .. } => edges.clone(),
                    CellKind::Split { lo, hi, .. } => split_edges(*lo, *hi, plan.key.sample_rate),
                    _ => return,
                };
                let buf = padded(&data[0], read, plan.key.total);
                let frames = band_peak_frames(&buf, plan.key.sample_rate, &edges, frame);
                let hop = (frame / 2) as u64;
                for (b, (band, levels)) in self.bands.iter_mut().zip(&frames).enumerate() {
                    for (k, &level) in levels.iter().enumerate() {
                        let centre = s + k as u64 * hop;
                        if centre >= e {
                            break;
                        }
                        fold_in(b, band, centre, -level, level);
                    }
                }
                // The split's fourth band is the unfiltered wave.
                if let (CellKind::Split { .. }, Some(full)) =
                    (&plan.key.kind, self.bands.get_mut(3))
                {
                    let off = (s as i64 - read.read_start) as usize;
                    for i in 0..(e - s) as usize {
                        let v = buf[off + i];
                        fold_in(3, full, s + i as u64, v, v);
                    }
                }
            }
            Method::Zc => {
                let CellKind::Zc {
                    filter,
                    lowest_bat_hz,
                    bin,
                    ..
                } = &plan.key.kind
                else {
                    return;
                };
                let buf = padded(&data[0], read, plan.key.total);
                let bins = crate::components::zc_chart::compute_bins(
                    &buf,
                    plan.key.sample_rate,
                    filter,
                    *lowest_bat_hz,
                );
                // The read starts on a bin edge, so its bin j is the file's
                // bin `read_start / bin + j`.
                let band = &mut self.bands[0];
                for (j, &(hz, armed)) in bins.iter().enumerate() {
                    let at = read.read_start + (j as u64 * bin) as i64;
                    if at < s as i64 {
                        continue;
                    }
                    if at >= e as i64 {
                        break;
                    }
                    band[cell_of(at as u64)] = (hz as f32, if armed { 1.0 } else { 0.0 });
                }
            }
        }
        self.peak = peak;
    }

    /// Zero-crossing bin `(rate, armed)` starting at sample `at`, if filled.
    fn zc_bin(&self, at: u64) -> Option<(f64, bool)> {
        let p = &self.plan;
        if at < p.start || at >= p.end {
            return None;
        }
        let (hz, armed) = *self.bands[0].get(((at - p.start) / p.cell) as usize)?;
        hz.is_finite().then_some((hz as f64, armed > 0.5))
    }

    /// Min and max of `band` over samples `[a0, a1)`.
    fn fold(&self, band: usize, a0: u64, a1: u64) -> Fold {
        let p = &self.plan;
        let end = self.end();
        if end <= p.start || a1 <= p.start || a0 >= end || a1 <= a0 {
            return Fold::Missing;
        }
        let mut whole = a0 >= p.start && (a1 <= end || end >= p.key.total);
        let c0 = ((a0.max(p.start) - p.start) / p.cell) as usize;
        let c1 = ((a1.min(end) - 1 - p.start) / p.cell) as usize;
        let cells = &self.bands[band];
        let (mut lo, mut hi) = EMPTY;
        for &(clo, chi) in &cells[c0..=c1.min(cells.len() - 1)] {
            if clo > chi {
                whole = false;
                continue;
            }
            lo = lo.min(clo);
            hi = hi.max(chi);
        }
        if lo > hi {
            Fold::Missing
        } else if whole {
            Fold::Full((lo, hi))
        } else {
            Fold::Partial((lo, hi))
        }
    }
}

fn slice_len(plan: &Plan) -> u64 {
    let base = match plan.method {
        _ if plan.key.xform.as_ref().is_some_and(|x| x.is_zc()) => XFORM_SLICE_ZC,
        _ if plan.key.xform.is_some() => XFORM_SLICE,
        Method::Exact => EXACT_SLICE,
        Method::Peaks { .. } => PEAKS_SLICE,
        Method::MinMax | Method::Zc => MINMAX_SLICE,
    };
    base.div_ceil(plan.cell).max(1) * plan.cell
}

/// One slice or `slices` in a row: the samples they fill, and the samples the
/// display needs for them (`read_start` may be before 0; the part outside the file reads as zeros).
struct SliceRead {
    slices: usize,
    slice_start: u64,
    slice_end: u64,
    read_start: i64,
    read_len: usize,
    views: Vec<ChannelView>,
    /// The longer part `(first, end)` that is read for XForm's stages.
    for_xform: Option<(u64, u64)>,
}

fn slice_read(plan: &Plan, s: u64, slices: usize) -> SliceRead {
    let e = (s + slices as u64 * slice_len(plan)).min(plan.end);
    let xform = plan.key.xform.as_ref();
    let (pad, views) = match (&plan.key.kind, plan.method) {
        // HET's comb spread from left to right is played from the channels
        // mixed (`streaming_playback::output_views`).
        (CellKind::LeftRight, _) if xform.is_some_and(|x| x.makes_stereo(plan.key.sample_rate)) => {
            (0, vec![ChannelView::MonoMix; 2])
        }
        (CellKind::LeftRight, _) => (0, vec![ChannelView::Channel(0), ChannelView::Channel(1)]),
        (CellKind::Wave { view }, _) => (0, vec![*view]),
        // A whole number of bins, so the read starts on a bin edge.
        (CellKind::Zc { view, bin, .. }, _) => (ZC_PAD.div_ceil(*bin) * bin, vec![*view]),
        (CellKind::Lanes { view, .. } | CellKind::Split { view, .. }, Method::Peaks { frame }) => {
            (frame as u64 / 2, vec![*view])
        }
        (CellKind::Lanes { view, .. } | CellKind::Split { view, .. }, _) => {
            (FILTER_PAD, vec![*view])
        }
    };
    let total = plan.key.total;
    SliceRead {
        slices,
        slice_start: s,
        slice_end: e,
        read_start: s as i64 - pad as i64,
        read_len: (e - s + 2 * pad) as usize,
        views,
        for_xform: xform.map(|x| x.read_range(s.saturating_sub(pad), (e + pad).min(total), total)),
    }
}

impl SliceRead {
    /// The first sample and the number of samples to read from the file.
    fn file_span(&self, total: u64) -> (u64, usize) {
        match self.for_xform {
            Some((a, b)) => (a, (b - a) as usize),
            None => self.display_span(total),
        }
    }

    /// The part of what the display needs that is inside the file.
    fn display_span(&self, total: u64) -> (u64, usize) {
        let a = self.read_start.max(0) as u64;
        let b = ((self.read_start + self.read_len as i64).max(0) as u64).min(total);
        (a, b.saturating_sub(a) as usize)
    }
}

/// `buf` (the samples of `display_span`) placed in a zero buffer of `read_len`.
fn padded(buf: &[f32], read: &SliceRead, total: u64) -> Vec<f32> {
    let (a, _) = read.display_span(total);
    let mut out = vec![0.0f32; read.read_len];
    let off = (a as i64 - read.read_start) as usize;
    let n = buf.len().min(read.read_len - off);
    out[off..off + n].copy_from_slice(&buf[..n]);
    out
}

/// Whether the wave is behind a view that moves.
#[derive(Default)]
struct Late {
    /// The samples in view, and when they last changed, in ms.
    view: (u64, u64),
    moved: f64,
    /// Since when the view has lacked some of its wave, in ms.
    lacking: Option<f64>,
    /// Stays on until the cells for the view and beside it are ready.
    late: bool,
}

impl Late {
    /// Notes a draw of `view`, which `lacks` some of its wave or not.
    fn note(&mut self, view: (u64, u64), lacks: bool, now: f64) {
        if view != self.view {
            self.view = view;
            self.moved = now;
        }
        self.lacking = lacks.then(|| self.lacking.unwrap_or(now));
        self.late |= self.lacking.is_some_and(|t| now - t >= LATE_AFTER_MS);
    }

    fn is_late(&self, now: f64) -> bool {
        self.late && now - self.moved < STILL_AFTER_MS
    }

    /// The cells are ready.
    fn caught_up(&mut self) {
        self.lacking = None;
        self.late = false;
    }
}

#[derive(Default)]
struct CellsState {
    /// The last complete set.
    done: Option<CellSet>,
    /// The set being filled, if any.
    pending: Option<CellSet>,
    /// The set of the settings before, drawn until the new ones are ready.
    before: Option<CellSet>,
    /// Cells of a longer part than those above, from before the view was
    /// zoomed in or moved. Drawn where the others have nothing, and copied
    /// from. Some of it can be missing.
    wide: Option<CellSet>,
    /// When `pending` was begun, in ms.
    since: f64,
    late: Late,
    /// Bumped to stop the running task.
    gen: u64,
    /// Bumped by the running task as cells are filled: of the waveform that
    /// asked for them last.
    tick: Option<RwSignal<u32>>,
}

impl CellsState {
    /// Makes `key` the wave on screen once its cells have samples `a0..a1`,
    /// or [`SWAP_MS`] after they were begun, a part of them.
    fn swap_when_ready(&mut self, key: &CellKey, a0: u64, a1: u64, now: f64) {
        // Changed back before the other wave was ready.
        if let Some(b) = self
            .before
            .take_if(|b| b.plan.key == *key && b.is_complete())
        {
            self.finish(b);
        }
        let part = now - self.since >= SWAP_MS;
        let ready = [&self.pending, &self.done]
            .into_iter()
            .flatten()
            .any(|s| s.plan.key == *key && s.has(a0, a1, part));
        if ready {
            self.before = None;
            self.done.take_if(|d| d.plan.key != *key);
        }
    }

    /// The set of other settings that is drawn in place of `key`'s.
    fn stand_in(&self, key: &CellKey) -> Option<&CellSet> {
        [&self.done, &self.before]
            .into_iter()
            .flatten()
            .find(|s| s.plan.key != *key && s.plan.key.akin(key))
    }

    /// Whether `key` is to wait for the running task: while a setting is
    /// dragged, the wave of a moment ago gets a little time to be finished and
    /// shown, else none ever would be.
    fn lets_finish(&self, key: &CellKey, a0: u64, a1: u64, now: f64) -> bool {
        self.pending.as_ref().is_some_and(|p| {
            let p = &p.plan;
            p.key != *key
                && p.key.akin(key)
                && p.start <= a0
                && p.end >= a1.min(key.total)
                && now - self.since < SWAP_MS
        })
    }

    /// Replaces the running task's set with `set`, which gets the cells that
    /// are there already. The wave of other settings that is on screen is
    /// kept.
    fn begin(&mut self, mut set: CellSet, now: f64) {
        for old in [&self.done, &self.pending, &self.before, &self.wide] {
            if let Some(old) = old {
                set.take_from(old);
            }
        }
        let key = &set.plan.key;
        let same = self.pending.as_ref().is_some_and(|p| p.plan.key == *key);
        if let Some(p) = self.pending.take_if(|_| !same) {
            // A part of a wave that has been on screen.
            if now - self.since >= SWAP_MS && self.stand_in(&p.plan.key).is_none() {
                self.before = Some(p);
            }
        }
        if let Some(d) = self.done.take_if(|d| d.plan.key != *key) {
            self.before = Some(d);
        }
        self.before
            .take_if(|b| b.plan.key == *key || !b.plan.key.akin(key));
        self.wide.take_if(|w| w.plan.key != *key);
        if !same {
            self.since = now;
        }
        self.gen += 1;
        if let Some(old) = self.pending.replace(set) {
            self.keep_wide(old);
        }
        self.settle();
    }

    /// Moves the set being filled to `done` when it is.
    fn settle(&mut self) {
        if let Some(set) = self.pending.take_if(|p| p.is_complete()) {
            self.finish(set);
        }
    }

    /// Makes `set` the last complete one.
    fn finish(&mut self, set: CellSet) {
        self.wide.take_if(|w| w.plan.key != set.plan.key);
        let same = |d: &CellSet| d.plan.key == set.plan.key;
        let old = self.done.take().filter(same);
        self.done = Some(set);
        self.late.caught_up();
        if let Some(old) = old {
            self.keep_wide(old);
        }
    }

    /// Keeps `old`, which another set of the same wave has replaced, unless
    /// `wide` has all of it already or has much more than it.
    fn keep_wide(&mut self, old: CellSet) {
        let better = self.wide.as_ref().is_some_and(|w| {
            w.filled() > 2 * old.filled() || (w.covers(&old) && w.filled() >= old.filled())
        });
        if !better && old.filled() > 0 {
            self.wide = Some(old);
        }
    }

    /// Ends the running task.
    fn stop(&mut self) {
        if let Some(p) = self.pending.take() {
            self.gen += 1;
            if self.done.as_ref().is_some_and(|d| d.plan.key == p.plan.key) {
                self.keep_wide(p);
            }
        }
    }

    /// The sets to draw samples `a0..a1` of `key` from, newest first: its own,
    /// or while they are not ready the one of the settings before.
    fn shown(&self, key: &CellKey, (a0, a1): (u64, u64)) -> Sets<'_> {
        if let Some(before) = self.stand_in(key) {
            return Sets {
                all: vec![before],
                near: 1,
            };
        }
        let of_key = |s: &&CellSet| s.plan.key == *key;
        let mut all: Vec<&CellSet> = [&self.pending, &self.done]
            .into_iter()
            .flatten()
            .filter(of_key)
            .collect();
        let near = all.len();
        if !all.iter().any(|s| s.has(a0, a1, false)) {
            all.extend(self.wide.as_ref().filter(of_key));
        }
        Sets { all, near }
    }

    /// Drops all cells.
    fn clear(&mut self) {
        *self = CellsState {
            gen: self.gen + 1,
            ..CellsState::default()
        };
    }
}

/// What a view is drawn from: see [`CellsState::shown`].
struct Sets<'a> {
    all: Vec<&'a CellSet>,
    /// How many of them, from the first, were made for this view. The other
    /// one is `CellsState::wide`.
    near: usize,
}

impl<'a> std::ops::Deref for Sets<'a> {
    type Target = [&'a CellSet];

    fn deref(&self) -> &Self::Target {
        &self.all
    }
}

impl<'a> Sets<'a> {
    /// The sets whose loudest part Stacked bands is scaled by.
    fn for_scale(&self) -> &[&'a CellSet] {
        let near = &self.all[..self.near];
        if near.iter().any(|s| s.peak > 0.0) {
            near
        } else {
            &self.all
        }
    }
}

/// Whose cells are used: the picture on screen's, or a video export's. Each
/// has cells of its own, so an export leaves the ones on screen alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Screen,
    Export,
}

thread_local! {
    static SCREEN: RefCell<CellsState> = RefCell::new(CellsState::default());
    static EXPORT: RefCell<CellsState> = RefCell::new(CellsState::default());
    static OWNER: Cell<Owner> = const { Cell::new(Owner::Screen) };
}

impl Owner {
    fn now() -> Self {
        OWNER.with(Cell::get)
    }

    fn with<R>(self, f: impl FnOnce(&RefCell<CellsState>) -> R) -> R {
        match self {
            Owner::Screen => SCREEN.with(f),
            Owner::Export => EXPORT.with(f),
        }
    }
}

/// Runs `draw` with the export's cells in place of the screen's. `draw` can't
/// wait, so nothing on screen is drawn meanwhile.
pub fn for_export<R>(draw: impl FnOnce() -> R) -> R {
    OWNER.with(|o| o.set(Owner::Export));
    let out = draw();
    OWNER.with(|o| o.set(Owner::Screen));
    out
}

/// Whether an export is drawing.
pub fn exporting() -> bool {
    Owner::now() == Owner::Export
}

/// Whether no cells are being filled.
pub fn settled() -> bool {
    Owner::now().with(|c| c.borrow().pending.is_none())
}

/// The time that slices after XForm get beside the spectrogram's tiles.
struct Pace {
    /// When the present stretch of work ends (ms).
    end: f64,
    /// How long the last slice took (ms).
    took: f64,
}

impl Pace {
    fn new() -> Self {
        Pace {
            end: f64::NEG_INFINITY,
            took: 0.0,
        }
    }

    /// Waits for the next stretch, unless a slice as long as the last one
    /// still fits in this one. `late` is [`Late::is_late`].
    async fn rest(&mut self, late: bool) {
        if now_ms() + self.took > self.end {
            let ms = if late {
                yield_now().await;
                LATE_SLICE_MS
            } else {
                next_other_slice().await
            };
            self.end = now_ms() + ms;
        }
    }

    fn time<R>(&mut self, slice: impl FnOnce() -> R) -> R {
        let began = now_ms();
        let out = slice();
        self.took = now_ms() - began;
        out
    }
}

/// Make sure cells for this view exist or are being computed. Call from the
/// draw Effect before drawing. `beside` is whether the wave beside the view is
/// computed too, for a view that can move. `tick` is bumped after each
/// finished slice.
pub fn request(
    source: &Arc<dyn AudioSource>,
    key: &CellKey,
    (vis_start, vis_end): (u64, u64),
    spp: f64,
    beside: bool,
    tick: RwSignal<u32>,
) {
    let want = make_plan(key, vis_start, vis_end, spp, beside);
    let now = js_sys::Date::now();
    // The task below runs later, when `Owner::now` can be another one.
    let owner = Owner::now();
    let start_job = owner.with(|c| {
        let mut st = c.borrow_mut();
        st.tick = Some(tick);
        st.swap_when_ready(key, vis_start, vis_end, now);
        let view = (vis_start, vis_end);
        let lacks = !st
            .shown(key, view)
            .iter()
            .any(|s| s.has(vis_start, vis_end, false));
        st.late.note(view, lacks, now);
        let suits = |p: &&mut CellSet| p.suits(&want, vis_start, vis_end, spp);
        if let Some(p) = st.pending.as_mut().filter(suits) {
            p.aim(want.focus);
            return false;
        }
        let done_ok = st
            .done
            .as_ref()
            .is_some_and(|d| d.suits(&want, vis_start, vis_end, spp));
        if done_ok {
            // The running task is for a view that is gone.
            st.stop();
            return beside
                && st
                    .done
                    .as_ref()
                    .is_some_and(|d| d.near_edge(vis_start, vis_end));
        }
        !st.lets_finish(key, vis_start, vis_end, now)
    });
    if !start_job {
        return;
    }

    let mut set = CellSet::new(want);
    let range_len = set.plan.end - set.plan.start;
    let xformed = key.xform.is_some();
    let sync_max = match set.plan.method {
        _ if key.xform.as_ref().is_some_and(|x| x.is_zc()) => 0,
        _ if xformed => SYNC_MAX_XFORM,
        Method::Exact => SYNC_MAX_EXACT,
        Method::MinMax => SYNC_MAX_MINMAX,
        Method::Peaks { .. } | Method::Zc => 0,
    };
    let in_memory = |set: &CellSet| {
        set.slices_left.iter().all(|&s| {
            let (a, n) = slice_read(&set.plan, s, 1).file_span(key.total);
            crate::audio::streaming_source::region_ready(&**source, a, n)
        })
    };
    if range_len <= sync_max && in_memory(&set) {
        // Small and in memory: fill it now.
        while let Some(read) = set.take_slice() {
            let (a, n) = read.file_span(key.total);
            let data = read
                .views
                .iter()
                .map(|&v| source.read_region(v, a, n))
                .collect();
            set.fill(&read, Some(data));
        }
        owner.with(|c| {
            let mut st = c.borrow_mut();
            st.stop();
            st.before = None;
            st.finish(set);
        });
        return;
    }

    let gen = owner.with(|c| {
        let mut st = c.borrow_mut();
        st.begin(set, now);
        // All of it can have been there already.
        st.pending.is_some().then_some(st.gen)
    });
    let Some(gen) = gen else { return };
    let source = source.clone();
    leptos::task::spawn_local(async move {
        let mut ticked = 0.0;
        let mut pace = Pace::new();
        loop {
            let late = xformed && owner.with(|c| c.borrow().late.is_late(js_sys::Date::now()));
            if xformed {
                pace.rest(late).await;
            }
            let most = if late { LATE_SLICES } else { 1 };
            let next = owner.with(|c| {
                let mut st = c.borrow_mut();
                if st.gen != gen {
                    return None;
                }
                st.pending
                    .as_mut()
                    .and_then(|p| p.take_slices(most).map(|r| (r, p.plan.key.total)))
            });
            let Some((read, total)) = next else { return };
            let (a, n) = read.file_span(total);
            let data =
                crate::audio::streaming_source::read_views_ready(&*source, &read.views, a, n)
                    .await
                    .views;
            // The state is not borrowed while the tick is bumped, which can
            // draw.
            let tick = owner.with(|c| {
                let mut st = c.borrow_mut();
                if st.gen != gen {
                    return None;
                }
                if let Some(p) = st.pending.as_mut() {
                    pace.time(|| p.fill(&read, data));
                }
                st.settle();
                Some((st.tick, st.pending.is_none()))
            });
            let Some((tick, all)) = tick else { return };
            let now = js_sys::Date::now();
            if all || !xformed || now - ticked >= XFORM_TICK_MS {
                ticked = now;
                let shown =
                    tick.is_some_and(|t| t.try_update(|n| *n = n.wrapping_add(1)).is_some());
                if !shown {
                    // The waveform is gone from the screen, and no other has
                    // asked for these cells.
                    owner.with(|c| {
                        let mut st = c.borrow_mut();
                        if st.gen == gen && st.tick == tick {
                            st.clear();
                        }
                    });
                    return;
                }
            }
            if all {
                return;
            }
            if !xformed {
                yield_now().await;
            }
        }
    });
}

/// Drop all cells, for when the view no longer needs them.
pub fn clear() {
    Owner::now().with(|c| {
        let mut st = c.borrow_mut();
        if st.done.is_some() || st.pending.is_some() {
            st.clear();
        }
    });
}

/// Ends the running task, for when the view is drawn without cells.
pub fn stop() {
    Owner::now().with(|c| c.borrow_mut().stop());
}

/// How long the first cells of `key` have been worked on, in ms, while there
/// are none to draw: neither its own nor those of the settings before.
/// `None` when there are, and when only another part of the wave is in view.
pub fn waiting(key: &CellKey, vis_start: u64, vis_end: u64) -> Option<f64> {
    Owner::now().with(|c| {
        let st = c.borrow();
        if st.stand_in(key).is_some() || st.done.as_ref().is_some_and(|d| d.plan.key == *key) {
            return None;
        }
        let ms = js_sys::Date::now() - st.since;
        st.pending.as_ref()?;
        let ready = [&st.pending, &st.wide]
            .into_iter()
            .flatten()
            .any(|s| s.plan.key == *key && s.has(vis_start, vis_end, ms >= SWAP_MS));
        (!ready).then_some(ms)
    })
}

/// Whether `waiting` has lasted so long that a view that has moved is drawn
/// without the wave.
pub fn long_wait(ms: f64) -> bool {
    ms >= SWAP_MS
}

/// The slices filled and all slices of the cells being filled. `None` when no
/// cells are.
pub fn slices_done() -> Option<(usize, usize)> {
    Owner::now().with(|c| {
        let st = c.borrow();
        st.pending.as_ref().map(CellSet::slices_done)
    })
}

/// The samples under all of `spans`.
fn under(spans: &[(f64, u64, u64)]) -> (u64, u64) {
    match (spans.first(), spans.last()) {
        (Some(&(_, a0, _)), Some(&(_, _, a1))) => (a0, a1),
        _ => (0, 0),
    }
}

/// [`CellsState::shown`] for the samples `view`.
fn with_sets<R>(key: &CellKey, view: (u64, u64), f: impl FnOnce(&Sets) -> R) -> R {
    Owner::now().with(|c| f(&c.borrow().shown(key, view)))
}

/// Min and max of `band` over `[a0, a1)` from the newest set that has all
/// of it, else from the first that has some of it.
fn px_value(sets: &[&CellSet], band: usize, a0: u64, a1: u64) -> Option<(f32, f32)> {
    let mut partial = None;
    for set in sets {
        match set.fold(band, a0, a1) {
            Fold::Full(v) => return Some(v),
            Fold::Partial(v) if partial.is_none() => partial = Some(v),
            _ => {}
        }
    }
    partial
}

/// Per pixel of the view, the min and max of each band or channel.
pub struct Columns {
    /// Each pixel's x and the samples `[a0, a1)` under it.
    pub spans: Vec<(f64, u64, u64)>,
    /// Zoomed in to single samples, so a band is drawn as a line.
    pub line_mode: bool,
    /// `[band][pixel]`, `None` where no cells are filled.
    pub values: Vec<Vec<Option<(f32, f32)>>>,
    /// The values are of the settings before, while the wave of the present
    /// ones is worked out.
    pub stand_in: bool,
}

/// The first `bands` bands or channels of `key`'s cells per pixel of `v`.
pub fn columns(key: &CellKey, v: &WaveView, bands: usize) -> Columns {
    let (spans, spp) = pixel_spans(v);
    with_sets(key, under(&spans), |sets| {
        let line_mode = spp <= 2.0 && sets.first().is_some_and(|s| s.plan.cell == 1);
        let values = (0..bands)
            .map(|b| {
                spans
                    .iter()
                    .map(|&(_, a0, a1)| px_value(sets, b, a0, a1))
                    .collect()
            })
            .collect();
        Columns {
            spans,
            line_mode,
            values,
            stand_in: sets.first().is_some_and(|s| s.plan.key != *key),
        }
    })
}

/// Zero-crossing bins `first..last` of `key` (a [`CellKind::Zc`]): `(rate,
/// armed)`, or `None` for a bin not worked out yet.
pub fn zc_bins(key: &CellKey, first: usize, last: usize) -> Vec<Option<(f64, bool)>> {
    let CellKind::Zc { bin, .. } = key.kind else {
        return vec![None; last.saturating_sub(first)];
    };
    with_sets(key, (first as u64 * bin, last as u64 * bin), |sets| {
        (first..last)
            .map(|b| sets.iter().find_map(|s| s.zc_bin(b as u64 * bin)))
            .collect()
    })
}

/// Hatch the pixels with no value as not read, and keep what was drawn for
/// the test hook, when `v` has a `streamed_file`.
fn mark_streamed(
    ctx: &CanvasRenderingContext2d,
    key: &CellKey,
    v: &WaveView,
    sets: &[&CellSet],
    spans: &[(f64, u64, u64)],
    bands: usize,
    mode: &'static str,
) {
    let Some(file_id) = v.streamed_file else {
        return;
    };
    let cols = Columns {
        spans: spans.to_vec(),
        line_mode: false,
        values: (0..bands)
            .map(|b| {
                spans
                    .iter()
                    .map(|&(_, a0, a1)| px_value(sets, b, a0, a1))
                    .collect()
            })
            .collect(),
        stand_in: sets.first().is_some_and(|s| s.plan.key != *key),
    };
    crate::canvas::wave_streamed::hatch_columns(ctx, &cols, &[0], v);
    crate::canvas::wave_streamed::record(file_id, mode, v, &cols);
}

/// Share of the visible samples the newest set has not filled yet, as a
/// whole percentage done, or `None` when nothing is pending for this view.
fn pending_percent(sets: &[&CellSet]) -> Option<u32> {
    let p = sets.first().filter(|s| !s.is_complete())?;
    let (done, all) = p.slices_done();
    Some((100 * done / all.max(1)) as u32)
}

/// What one draw needs to know about the view.
#[derive(Clone)]
pub struct WaveView {
    pub sample_rate: u32,
    pub scroll: f64,
    pub zoom: f64,
    pub time_resolution: f64,
    pub width: f64,
    pub height: f64,
    pub selection: Option<(f64, f64)>,
    pub gain_db: f64,
    pub total_duration: f64,
    /// The file's id when it is streamed or drawn after XForm: pixels whose
    /// samples have not been read or worked out are then drawn as not read.
    pub streamed_file: Option<u64>,
}

/// Visible pixels and the sample range `[a0, a1)` under each, and the
/// samples per pixel.
pub fn pixel_spans(v: &WaveView) -> (Vec<(f64, u64, u64)>, f64) {
    let vp = compute_viewport(
        v.total_duration,
        v.sample_rate,
        v.scroll,
        v.zoom,
        v.time_resolution,
        v.width,
        v.height,
        0,
    );
    if vp.data_width <= 0.0 || vp.px_per_sec <= 0.0 {
        return (Vec::new(), 0.0);
    }
    let sr = v.sample_rate as f64;
    let px_start = vp.data_x.floor().max(0.0) as usize;
    let px_end = (vp.data_x + vp.data_width)
        .ceil()
        .min(v.width)
        .max(vp.data_x) as usize;
    let spans = (px_start..px_end)
        .filter_map(|px| {
            let x = px as f64;
            let t0 = vp.start_time + (x - vp.data_x) / vp.px_per_sec;
            let t1 = vp.start_time + (x + 1.0 - vp.data_x) / vp.px_per_sec;
            let a0 = (t0 * sr).max(0.0) as u64;
            let a1 = ((t1 * sr).max(0.0) as u64).max(a0 + 1);
            (t1 > 0.0).then_some((x, a0, a1))
        })
        .collect();
    (spans, vp.samples_per_pixel)
}

/// Background, selection and the pixel spans shared by both displays.
fn begin(ctx: &CanvasRenderingContext2d, v: &WaveView) -> (Vec<(f64, u64, u64)>, f64) {
    ctx.set_fill_style_str("#0a0a0a");
    ctx.fill_rect(0.0, 0.0, v.width, v.height);
    let vp = compute_viewport(
        v.total_duration,
        v.sample_rate,
        v.scroll,
        v.zoom,
        v.time_resolution,
        v.width,
        v.height,
        0,
    );
    draw_selection(ctx, v.selection, &vp, v.width, v.height);
    pixel_spans(v)
}

/// Draw one band or channel as min/max bars (or a line when zoomed in to
/// single samples) centred on `mid`, `scale` pixels per unit, clipped to
/// `half` pixels above and below `mid` so a loud band stays in its lane.
#[allow(clippy::too_many_arguments)]
fn trace(
    ctx: &CanvasRenderingContext2d,
    sets: &[&CellSet],
    band: usize,
    spans: &[(f64, u64, u64)],
    line_mode: bool,
    mid: f64,
    half: f64,
    scale: f64,
    color: &str,
    width: f64,
) {
    ctx.set_stroke_style_str(color);
    ctx.set_line_width(width);
    ctx.begin_path();
    let y_at = |v: f32| (mid - v as f64 * scale).clamp(mid - half, mid + half);
    let mut pen_down = false;
    for &(x, a0, a1) in spans {
        let Some((lo, hi)) = px_value(sets, band, a0, a1) else {
            pen_down = false;
            continue;
        };
        if line_mode {
            let y = y_at(lo);
            if pen_down {
                ctx.line_to(x, y);
            } else {
                ctx.move_to(x, y);
                pen_down = true;
            }
        } else {
            let y_top = y_at(hi);
            // At least 1 px tall, so silence still shows as a flat line.
            let y_bot = y_at(lo).max(y_top + 1.0);
            ctx.move_to(x + 0.5, y_top);
            ctx.line_to(x + 0.5, y_bot);
        }
    }
    ctx.stroke();
}

/// Small text in a dark box, so it stays readable over a trace.
fn boxed_label(ctx: &CanvasRenderingContext2d, text: &str, x: f64, top: f64) -> f64 {
    boxed_label_in(ctx, text, x, top, "rgba(255, 255, 255, 0.65)")
}

/// [`boxed_label`] with its own text colour.
fn boxed_label_in(
    ctx: &CanvasRenderingContext2d,
    text: &str,
    x: f64,
    top: f64,
    color: &str,
) -> f64 {
    let w = label_width(ctx, text);
    ctx.set_fill_style_str("rgba(10, 10, 10, 0.8)");
    ctx.fill_rect(x, top, w, 13.0);
    ctx.set_fill_style_str(color);
    let _ = ctx.fill_text(text, x + 3.0, top + 10.0);
    w
}

/// Width of a [`boxed_label`], box included.
fn label_width(ctx: &CanvasRenderingContext2d, text: &str) -> f64 {
    ctx.set_font("10px sans-serif");
    ctx.measure_text(text).map(|m| m.width()).unwrap_or(40.0) + 6.0
}

/// "Working" note at the top right while cells in view are still missing.
fn progress_note(ctx: &CanvasRenderingContext2d, v: &WaveView, text: &str) {
    ctx.set_font("10px sans-serif");
    let w = ctx.measure_text(text).map(|m| m.width()).unwrap_or(80.0);
    boxed_label(ctx, text, v.width - w - 10.0, 2.0);
}

/// Trace colour of every band lane. One colour for all lanes, as in a
/// ridgeline plot; the lane's position and label say which band it is.
const LANE_TRACE: &str = "rgba(205, 205, 205, 0.85)";

/// Most a lane is magnified over the loudest lane when lanes are scaled one
/// by one, in dB.
const LANE_MAX_BOOST_DB: f64 = 40.0;

/// How many dB a lane whose loudest part is `own` is magnified over the
/// loudest lane (`loudest`) when lanes are scaled one by one: 0 to
/// [`LANE_MAX_BOOST_DB`].
fn lane_boost_db(own: f64, loudest: f64) -> f64 {
    if loudest <= 1e-9 {
        return 0.0;
    }
    (20.0 * (loudest / own.max(1e-12)).log10()).clamp(0.0, LANE_MAX_BOOST_DB)
}

/// The text beside a lane's range saying how many dB it is magnified:
/// "0 dB gain" on the loudest lane, "+24 dB gain" on a quieter one. The word
/// "gain" is there because a bare "+24 dB" beside a band reads as the band's
/// level, which is the opposite (that band is 24 dB quieter). With `at_cap`,
/// "(max)" follows, since that band may be quieter still: "+40 dB gain (max)".
fn boost_text(db: f64, at_cap: bool) -> String {
    let whole = db.round();
    let mut text = if whole <= 0.0 {
        "0 dB gain".to_string()
    } else {
        format!("+{whole:.0} dB gain")
    };
    if at_cap {
        text.push_str(" (max)");
    }
    text
}

/// A lane's range: "5\u{2013}10 kHz", or "heard 5\u{2013}10 kHz" for the frequencies heard.
/// `heard` is as in [`draw_lanes`].
fn lane_label(lo: f64, hi: f64, heard: Option<f64>) -> String {
    let scale = heard.unwrap_or(1.0);
    let hz = |edge: f64| (edge * scale).round() as i64;
    let range = crate::format_units::khz_range(hz(lo), hz(hi), 2).replace('\u{2060}', "");
    match heard {
        Some(_) => format!("heard {range}"),
        None => range,
    }
}

/// Text colour of the dB magnification beside a lane's range, so it reads
/// as a different kind of value from the kHz range.
const BOOST_TEXT: &str = "rgba(150, 205, 235, 0.9)";

/// Draw the Stacked bands display: one equal-height lane per band, lowest band
/// at the bottom (as on the spectrogram's frequency axis), each with a label
/// giving its range.
///
/// `per_lane` sets how lanes are scaled. At 0 all lanes share the loudest
/// lane's scale: the loudest part computed so far (the view and one view's
/// width each side) fills its lane, and a quieter band is drawn smaller. At 1
/// each lane is scaled so its own loudest part fills the lane, but by no more
/// than [`LANE_MAX_BOOST_DB`] over the loudest lane's scale, so a band with
/// nothing in it stays flat; each labelled lane then also shows that
/// magnification in dB. Values between move each lane's scale part of the way
/// in dB, for the animation when the setting changes. `gain_db` magnifies all
/// lanes on top.
///
/// The labels are the recording's frequencies, or with `heard` the ones heard:
/// what a frequency of the wave is multiplied by.
///
/// Louder parts are clipped at the lane edges rather than drawn over the
/// neighbouring lanes. Returns the dB texts drawn, top lane first.
pub fn draw_lanes(
    ctx: &CanvasRenderingContext2d,
    key: &CellKey,
    v: &WaveView,
    per_lane: f64,
    heard: Option<f64>,
) -> Vec<String> {
    let CellKind::Lanes { edges, .. } = &key.kind else {
        return Vec::new();
    };
    let per_lane = per_lane.clamp(0.0, 1.0);
    let (spans, spp) = begin(ctx, v);
    let n = edges.len().saturating_sub(1).max(1);
    let lane_h = v.height / n as f64;
    with_sets(key, under(&spans), |sets| {
        let around = sets.for_scale();
        let loudest = around.iter().map(|s| s.peak).fold(0.0f32, f32::max) as f64;
        let gain = 10f64.powf(v.gain_db / 20.0);
        let full = lane_h / 2.0 * 0.9;
        // The magnification each lane gets when scaled on its own.
        let boost: Vec<f64> = (0..n)
            .map(|band| {
                let own = around
                    .iter()
                    .filter_map(|s| s.band_peaks.get(band))
                    .fold(0.0f32, |a, &b| a.max(b)) as f64;
                lane_boost_db(own, loudest)
            })
            .collect();
        let shared = gain * full / loudest.max(1e-9);
        let scale_of = |band: usize| shared * 10f64.powf(per_lane * boost[band] / 20.0);
        let line_mode = spp <= 2.0 && sets.first().is_some_and(|s| s.plan.cell == 1);
        // Dividers between lanes, so full lanes stay apart.
        ctx.set_stroke_style_str("#2a2a2a");
        ctx.set_line_width(1.0);
        ctx.begin_path();
        for k in 1..n {
            let y = (k as f64 * lane_h).round() + 0.5;
            ctx.move_to(0.0, y);
            ctx.line_to(v.width, y);
        }
        ctx.stroke();
        for band in 0..n {
            let top = (n - 1 - band) as f64 * lane_h;
            trace(
                ctx,
                sets,
                band,
                &spans,
                line_mode,
                top + lane_h / 2.0,
                // 1 px short of the lane edge, so the divider stays visible.
                (lane_h / 2.0 - 1.0).max(1.0),
                scale_of(band),
                LANE_TRACE,
                1.0,
            );
        }
        mark_streamed(ctx, key, v, sets, &spans, n, "lanes");
        // Labels: every lane when there is room, else every 2nd or 3rd
        // lane counting from the bottom, so labels never overlap.
        let every = (15.0 / lane_h).ceil().max(1.0) as usize;
        let heard_colour = format!("rgba({}, 0.85)", crate::heard_axis::HEARD_RGB);
        let mut boost_texts = Vec::new();
        for band in (0..n).step_by(every) {
            let top = (n - 1 - band) as f64 * lane_h;
            let text = lane_label(edges[band], edges[band + 1], heard);
            let w = match heard {
                Some(_) => boxed_label_in(ctx, &text, 4.0, top + 1.0, &heard_colour),
                None => boxed_label(ctx, &text, 4.0, top + 1.0),
            };
            // The magnification, in its own box beside the range. Counts
            // along with the scale while the setting animates, and is gone
            // once all lanes share one scale.
            // "(max)" shows once the animation has ended, and is the first
            // part dropped when the text would come within 4 px of the right
            // edge; then the whole figure is.
            if per_lane > 0.0 && loudest > 0.0 {
                let at_cap = per_lane >= 1.0 && boost[band] >= LANE_MAX_BOOST_DB;
                let x = 4.0 + w + 2.0;
                let fits = |text: &str| x + label_width(ctx, text) <= v.width - 4.0;
                let boost = [at_cap, false]
                    .into_iter()
                    .map(|cap| boost_text(per_lane * boost[band], cap))
                    .find(|t| fits(t));
                if let Some(boost) = boost {
                    boxed_label_in(ctx, &boost, x, top + 1.0, BOOST_TEXT);
                    boost_texts.push(boost);
                }
            }
        }
        boost_texts.reverse();
        if let Some(pct) = pending_percent(sets) {
            if spans.iter().any(|&(_, a0, a1)| {
                !matches!(sets[0].fold(0, a0, a1), Fold::Full(_))
                    && !sets
                        .get(1)
                        .is_some_and(|d| matches!(d.fold(0, a0, a1), Fold::Full(_)))
            }) {
                progress_note(ctx, v, &format!("Splitting into bands: {pct}%"));
            }
        }
        boost_texts
    })
}

/// Colours of the left and right overlay: what only the left channel covers,
/// what only the right one covers, and what both do. Grey and not green for
/// both, because green and this orange look alike to many colour-blind people.
const LEFT_COLOUR: &str = "#3f8fe8";
const RIGHT_COLOUR: &str = "#f08a2c";
const BOTH_COLOUR: &str = "#9aa0a6";

/// Line width of the overlay, and the least height of a channel in a column.
const LR_LINE: f64 = 1.5;

/// Pixels that left and right can be apart and still be drawn as one wave.
const SAME_PX: f64 = 0.5;

/// The legend of a wave that is drawn once for left and right, or `None` when
/// both are drawn. `difference` is the highest `|left - right|` in the file
/// (`level_pass::left_right_difference`) and `scale` the pixels per unit.
fn one_wave_legend(
    xform: Option<&WaveXform>,
    sample_rate: u32,
    difference: Option<f32>,
    scale: f64,
) -> Option<&'static str> {
    let difference = difference?;
    if difference == 0.0 {
        // HET's comb can put its bands on different sides.
        let split = xform.is_some_and(|x| x.makes_stereo(sample_rate));
        return (!split).then_some("Left and right are identical");
    }
    // XForm can make a small difference larger.
    (xform.is_none() && f64::from(difference) * scale < SAME_PX)
        .then_some("Left and right are nearly identical")
}

/// Top and bottom of a channel in one pixel column, in pixels.
type Extent = (f64, f64);

/// The extent of a channel in each pixel column, from its min and max there.
/// Each is made to touch the column before it, so that a steep wave is one
/// line and not separate dashes, and is at least [`LR_LINE`] tall.
fn extents(
    values: impl Iterator<Item = Option<(f32, f32)>>,
    mid: f64,
    scale: f64,
) -> Vec<Option<Extent>> {
    let mut before: Option<(f32, f32)> = None;
    values
        .map(|value| {
            let Some((mut lo, mut hi)) = value else {
                before = None;
                return None;
            };
            if let Some((lo_before, hi_before)) = before.replace((lo, hi)) {
                lo = lo.min(hi_before);
                hi = hi.max(lo_before);
            }
            let (top, bottom) = (mid - f64::from(hi) * scale, mid - f64::from(lo) * scale);
            let more = (LR_LINE - (bottom - top)).max(0.0) / 2.0;
            Some((top - more, bottom + more))
        })
        .collect()
}

/// What only `a` covers, above and below `b`, and what both cover. A part
/// that is not there has no height.
fn compare(a: Extent, b: Extent) -> ([Extent; 2], Extent) {
    let both = (a.0.max(b.0), a.1.min(b.1));
    if both.0 >= both.1 {
        return ([a, (0.0, 0.0)], (0.0, 0.0));
    }
    ([(a.0, both.0), (both.1, a.1)], both)
}

/// Draw left and right by pixel column: grey where both are, and the colour of
/// a channel where only that one is. Neither is drawn over the other, so the
/// louder one is the one that is seen at every zoom. `one_wave`: only the left
/// channel, in green.
fn draw_lr_columns(
    ctx: &CanvasRenderingContext2d,
    sets: &[&CellSet],
    spans: &[(f64, u64, u64)],
    mid: f64,
    scale: f64,
    one_wave: bool,
) {
    let channel = |band: usize| {
        let values = spans
            .iter()
            .map(|&(_, a0, a1)| px_value(sets, band, a0, a1));
        extents(values, mid, scale)
    };
    let fill = |colour: &str, parts: &mut dyn Iterator<Item = (f64, Extent)>| {
        ctx.set_fill_style_str(colour);
        ctx.begin_path();
        for (x, (top, bottom)) in parts {
            if bottom > top {
                ctx.rect(x, top, 1.0, bottom - top);
            }
        }
        ctx.fill();
    };
    let xs = || spans.iter().map(|s| s.0);
    let left = channel(0);
    if one_wave {
        let mut parts = xs().zip(&left).filter_map(|(x, e)| Some((x, (*e)?)));
        fill(WAVEFORM_GREEN, &mut parts);
        return;
    }
    let right = channel(1);
    for (colour, one, other) in [(LEFT_COLOUR, &left, &right), (RIGHT_COLOUR, &right, &left)] {
        let mut own = xs().zip(one.iter().zip(other)).flat_map(|(x, (a, b))| {
            match (*a, *b) {
                (Some(a), Some(b)) => compare(a, b).0,
                (Some(a), None) => [a, (0.0, 0.0)],
                _ => [(0.0, 0.0); 2],
            }
            .map(|part| (x, part))
        });
        fill(colour, &mut own);
    }
    let mut both = xs()
        .zip(left.iter().zip(&right))
        .filter_map(|(x, (l, r))| Some((x, compare((*l)?, (*r)?).1)));
    fill(BOTH_COLOUR, &mut both);
}

/// Draw left and right as lines through their samples, in grey where they are
/// less than a pixel apart. For cells of one sample. `one_wave`: only the left
/// channel, in green.
fn draw_lr_lines(
    ctx: &CanvasRenderingContext2d,
    sets: &[&CellSet],
    spans: &[(f64, u64, u64)],
    v: &WaveView,
    mid: f64,
    scale: f64,
    one_wave: bool,
) {
    let vp = compute_viewport(
        v.total_duration,
        v.sample_rate,
        v.scroll,
        v.zoom,
        v.time_resolution,
        v.width,
        v.height,
        0,
    );
    // One more sample on each side, so the lines reach the edges.
    let (start, end) = under(spans);
    let samples = start.saturating_sub(1)..end + 1;
    let points: Vec<(f64, [Option<f64>; 2])> = samples
        .map(|i| {
            let t = i as f64 / f64::from(v.sample_rate);
            let y =
                |band| px_value(sets, band, i, i + 1).map(|(lo, _)| mid - f64::from(lo) * scale);
            (
                vp.data_x + (t - vp.start_time) * vp.px_per_sec,
                [y(0), y(1)],
            )
        })
        .collect();
    ctx.set_line_width(LR_LINE);
    ctx.set_line_join("round");
    let line = |colour: &str, y_of: &dyn Fn(&[Option<f64>; 2]) -> Option<f64>| {
        ctx.set_stroke_style_str(colour);
        ctx.begin_path();
        let mut pen_down = false;
        for (x, ys) in &points {
            match y_of(ys) {
                Some(y) if pen_down => ctx.line_to(*x, y),
                Some(y) => ctx.move_to(*x, y),
                None => {}
            }
            pen_down = y_of(ys).is_some();
        }
        ctx.stroke();
    };
    if one_wave {
        line(WAVEFORM_GREEN, &|ys| ys[0]);
    } else {
        line(LEFT_COLOUR, &|ys| ys[0]);
        line(RIGHT_COLOUR, &|ys| ys[1]);
        line(BOTH_COLOUR, &|ys| {
            let (l, r) = (ys[0]?, ys[1]?);
            ((l - r).abs() < 1.0).then_some((l + r) / 2.0)
        });
    }
    ctx.set_line_join("miter");
}

/// Draw the left and right channels in one lane, with a legend: overlaid, or
/// as one wave when no difference between them would be visible
/// ([`one_wave_legend`]). Gives the legend's text, or `None` when no cells are
/// ready yet, so the caller can draw the mono wave instead.
pub fn draw_left_right(
    ctx: &CanvasRenderingContext2d,
    key: &CellKey,
    v: &WaveView,
    difference: Option<f32>,
) -> Option<&'static str> {
    let ready = with_sets(key, under(&pixel_spans(v).0), |sets| {
        !sets.is_empty() && sets.iter().any(|s| s.peak > 0.0 || s.is_complete())
    });
    if !ready {
        return None;
    }
    let (spans, spp) = begin(ctx, v);
    let mid = v.height / 2.0;
    draw_center_line(ctx, mid, v.width);
    let scale = 10f64.powf(v.gain_db / 20.0) * mid * 0.9;
    let one_wave = one_wave_legend(key.xform.as_deref(), key.sample_rate, difference, scale);
    with_sets(key, under(&spans), |sets| {
        if spp < 4.0 && sets.first().is_some_and(|s| s.plan.cell == 1) {
            draw_lr_lines(ctx, sets, &spans, v, mid, scale, one_wave.is_some());
        } else {
            draw_lr_columns(ctx, sets, &spans, mid, scale, one_wave.is_some());
        }
        mark_streamed(ctx, key, v, sets, &spans, 2, "left-right");
        if let Some(pct) = pending_percent(sets) {
            if spans
                .iter()
                .any(|&(_, a0, a1)| px_value(sets, 0, a0, a1).is_none())
            {
                progress_note(ctx, v, &format!("Loading both channels: {pct}%"));
            }
        }
    });
    ctx.set_font("10px sans-serif");
    let text_width = |text: &str| ctx.measure_text(text).map_or(0.0, |m| m.width());
    let (x, top, h) = (4.0, 2.0, 15.0);
    if let Some(text) = one_wave {
        ctx.set_fill_style_str("rgba(10, 10, 10, 0.85)");
        ctx.fill_rect(x, top, 6.0 + 14.0 + text_width(text) + 6.0, h);
        ctx.set_fill_style_str(WAVEFORM_GREEN);
        ctx.fill_rect(x + 6.0, top + 3.0, 10.0, 9.0);
        ctx.set_fill_style_str("rgba(255, 255, 255, 0.75)");
        let _ = ctx.fill_text(text, x + 20.0, top + 11.0);
        return one_wave;
    }
    let items = [
        ("Left", LEFT_COLOUR),
        ("Right", RIGHT_COLOUR),
        ("Both", BOTH_COLOUR),
    ];
    let widths = items.map(|(text, _)| 14.0 + text_width(text) + 10.0);
    ctx.set_fill_style_str("rgba(10, 10, 10, 0.85)");
    ctx.fill_rect(x, top, 2.0 + widths.iter().sum::<f64>(), h);
    let mut cx = x + 6.0;
    for ((text, colour), width) in items.into_iter().zip(widths) {
        ctx.set_fill_style_str(colour);
        ctx.fill_rect(cx, top + 3.0, 10.0, 9.0);
        ctx.set_fill_style_str("rgba(255, 255, 255, 0.75)");
        let _ = ctx.fill_text(text, cx + 14.0, top + 11.0);
        cx += width;
    }
    Some("Left, Right, Both")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(kind: CellKind, total: u64, sample_rate: u32) -> CellKey {
        CellKey {
            source_id: 1,
            total,
            sample_rate,
            kind,
            xform: None,
        }
    }

    /// Fill every slice of `plan` from `channels` (one buffer per view).
    fn fill_all(plan: Plan, channels: &[Vec<f32>]) -> CellSet {
        let mut set = CellSet::new(plan);
        while let Some(read) = set.take_slice() {
            let (a, n) = read.file_span(set.plan.key.total);
            let data = (0..read.views.len())
                .map(|v| channels[v][a as usize..a as usize + n].to_vec())
                .collect();
            set.fill(&read, Some(data));
        }
        set
    }

    #[test]
    fn left_and_right_are_one_wave_only_when_no_difference_would_show() {
        let legend = |difference, scale| one_wave_legend(None, 48_000, difference, scale);
        let identical = Some("Left and right are identical");
        let nearly = Some("Left and right are nearly identical");
        // Not read to the end yet.
        assert_eq!(legend(None, 300.0), None);
        assert_eq!(legend(Some(0.0), 300.0), identical);
        assert_eq!(legend(Some(0.0), 1e9), identical);
        // One 16-bit step, then the same with 40 dB of gain.
        assert_eq!(legend(Some(1.0 / 32_768.0), 300.0), nearly);
        assert_eq!(legend(Some(1.0 / 32_768.0), 30_000.0), None);
        assert_eq!(legend(Some(0.5), 300.0), None);
    }

    #[test]
    fn left_and_right_are_compared_the_same_way_round() {
        // Left is louder: it is seen above and below what both cover.
        let (left, right) = ((10.0, 90.0), (30.0, 70.0));
        assert_eq!(
            compare(left, right),
            ([(10.0, 30.0), (70.0, 90.0)], (30.0, 70.0))
        );
        let (own, both) = compare(right, left);
        assert!(own.iter().all(|(top, bottom)| bottom <= top));
        assert_eq!(both, (30.0, 70.0));
        // Apart: nothing is shared, and all of each is its own.
        assert_eq!(compare((10.0, 20.0), (40.0, 50.0)).0[0], (10.0, 20.0));
        assert_eq!(compare((40.0, 50.0), (10.0, 20.0)).0[0], (40.0, 50.0));
    }

    #[test]
    fn a_steep_wave_has_no_gaps_between_columns() {
        let values = [(0.0, 0.1), (0.5, 0.6), (-0.9, -0.8), (-0.8, -0.8)];
        let all = extents(values.into_iter().map(Some), 100.0, 100.0);
        for pair in all.windows(2) {
            let (a, b) = (pair[0].unwrap(), pair[1].unwrap());
            assert!(a.0 <= b.1 + 1e-4 && b.0 <= a.1 + 1e-4, "{a:?} and {b:?}");
        }
        // A flat wave has the width of a line.
        let (top, bottom) = all[3].unwrap();
        assert!((bottom - top - LR_LINE).abs() < 1e-4);
        // A column with nothing read is not bridged.
        let gap = [Some((0.0, 0.1)), None, Some((0.5, 0.6))];
        let gap = extents(gap.into_iter(), 100.0, 100.0);
        assert_eq!(gap[1], None);
        assert!((gap[2].unwrap().1 - 50.0).abs() < 1e-4);
    }

    #[test]
    fn lane_boost_is_db_over_the_loudest_lane_up_to_the_limit() {
        assert_eq!(lane_boost_db(0.5, 0.5), 0.0);
        assert!((lane_boost_db(0.05, 0.5) - 20.0).abs() < 1e-9);
        // A silent band is held at the limit, not magnified without end.
        assert_eq!(lane_boost_db(0.0, 0.5), LANE_MAX_BOOST_DB);
        assert_eq!(lane_boost_db(1e-7, 0.5), LANE_MAX_BOOST_DB);
        // Nothing computed yet.
        assert_eq!(lane_boost_db(0.0, 0.0), 0.0);
    }

    #[test]
    fn boost_text_says_gain_in_whole_db() {
        assert_eq!(boost_text(0.0, false), "0 dB gain");
        assert_eq!(boost_text(0.4, false), "0 dB gain");
        assert_eq!(boost_text(23.6, false), "+24 dB gain");
        assert_eq!(boost_text(40.0, false), "+40 dB gain");
        assert_eq!(boost_text(40.0, true), "+40 dB gain (max)");
    }

    #[test]
    fn a_plan_suits_its_own_view() {
        // Otherwise a finished set never suits and request() restarts forever.
        for sr in [44_100u32, 192_000, 250_000, 384_000, 500_000] {
            let edges = crate::dsp::band_lanes::band_lane_edges(sr as f64 / 2.0);
            let total = sr as u64 * 600;
            for kind in [
                CellKind::LeftRight,
                CellKind::Lanes {
                    edges: edges.clone(),
                    view: ChannelView::MonoMix,
                },
            ] {
                let k = key(kind, total, sr);
                for width in [320.0f64, 1200.0, 3840.0, 7680.0] {
                    for vis_len in [500u64, 50_000, 900_000, 1_200_000, 20_000_000] {
                        let (vs, ve) = (sr as u64 * 30, sr as u64 * 30 + vis_len);
                        let spp = vis_len as f64 / width;
                        let plan = make_plan(&k, vs, ve, spp, true);
                        let set = CellSet::new(plan.clone());
                        assert!(
                            set.suits(&plan, vs, ve, spp),
                            "{sr} Hz, {width} px, {vis_len}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn left_right_cells_match_raw_min_max() {
        let n = 700_000usize;
        let left: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.013).sin() * 0.5).collect();
        let right: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.007).cos() * 0.25).collect();
        let k = key(CellKind::LeftRight, n as u64, 96_000);
        let plan = make_plan(&k, 100_000, 400_000, 300.0, true);
        assert_eq!(plan.method, Method::MinMax);
        let set = fill_all(plan, &[left.clone(), right.clone()]);
        assert!(set.is_complete());
        for (band, raw) in [(0, &left), (1, &right)] {
            let (a0, a1) = (123_457u64, 140_001u64);
            let Fold::Full((lo, hi)) = set.fold(band, a0, a1) else {
                panic!("not full");
            };
            // Cells are whole, so the fold may reach a little past [a0, a1).
            let c = set.plan.cell as usize;
            let s = (a0 as usize - set.plan.start as usize) / c * c + set.plan.start as usize;
            let e =
                ((a1 as usize - 1 - set.plan.start as usize) / c + 1) * c + set.plan.start as usize;
            let rlo = raw[s..e].iter().cloned().fold(f32::MAX, f32::min);
            let rhi = raw[s..e].iter().cloned().fold(f32::MIN, f32::max);
            assert_eq!((lo, hi), (rlo, rhi), "channel {band}");
        }
    }

    #[test]
    fn exact_lanes_put_a_tone_in_its_band() {
        let sr = 192_000u32;
        let n = 400_000usize;
        let x: Vec<f32> = (0..n)
            .map(|i| (0.5 * (std::f64::consts::TAU * 35_000.0 * i as f64 / sr as f64).sin()) as f32)
            .collect();
        let edges = crate::dsp::band_lanes::band_lane_edges(sr as f64 / 2.0);
        let k = key(
            CellKind::Lanes {
                edges: edges.clone(),
                view: ChannelView::MonoMix,
            },
            n as u64,
            sr,
        );
        let plan = make_plan(&k, 50_000, 300_000, 200.0, true);
        assert_eq!(plan.method, Method::Exact);
        let set = fill_all(plan, &[x]);
        let tone_band = edges.iter().rposition(|&e| e <= 35_000.0).unwrap();
        for band in 0..edges.len() - 1 {
            let Fold::Full((lo, hi)) = set.fold(band, 100_000, 250_000) else {
                panic!("band {band} not full");
            };
            let level = hi.max(-lo);
            if band == tone_band {
                assert!((level - 0.5).abs() < 0.02, "tone band: {level}");
            } else {
                assert!(level < 0.01, "band {band}: {level}");
            }
        }
    }

    #[test]
    fn streamed_kinds_suit_their_own_views() {
        for sr in [44_100u32, 96_000, 192_000, 384_000] {
            let total = sr as u64 * 600;
            for kind in [
                CellKind::Wave {
                    view: ChannelView::MonoMix,
                },
                CellKind::Split {
                    lo: 20_000.0,
                    hi: 40_000.0,
                    view: ChannelView::MonoMix,
                },
                CellKind::Zc {
                    view: ChannelView::MonoMix,
                    filter: crate::components::zc_chart::ZcFilter::off(),
                    lowest_bat_hz: 16_000.0,
                    bin: zc_bin_samples(sr),
                },
            ] {
                let k = key(kind, total, sr);
                for width in [320.0f64, 1440.0, 3840.0] {
                    for vis_len in [500u64, 50_000, 3_000_000, 5_000_000, 100_000_000] {
                        let (vs, ve) = (sr as u64 * 30, sr as u64 * 30 + vis_len);
                        let spp = vis_len as f64 / width;
                        let plan = make_plan(&k, vs, ve, spp, true);
                        let set = CellSet::new(plan.clone());
                        assert!(
                            set.suits(&plan, vs, ve, spp),
                            "{sr} Hz, {width} px, {vis_len}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn split_cells_hold_three_bands_and_the_whole_wave() {
        let sr = 192_000u32;
        let n = 6_000_000usize;
        let x: Vec<f32> = (0..n)
            .map(|i| (0.5 * (std::f64::consts::TAU * 30_000.0 * i as f64 / sr as f64).sin()) as f32)
            .collect();
        let k = key(
            CellKind::Split {
                lo: 20_000.0,
                hi: 40_000.0,
                view: ChannelView::MonoMix,
            },
            n as u64,
            sr,
        );
        // Exact while the view is short, band levels when it is long.
        for (vis, method_exact) in [(250_000u64, true), (5_000_000, false)] {
            let plan = make_plan(&k, 50_000, 50_000 + vis, vis as f64 / 1200.0, true);
            assert_eq!(plan.method == Method::Exact, method_exact);
            let set = fill_all(plan, &[x.clone()]);
            for band in 0..4 {
                let Fold::Full((lo, hi)) = set.fold(band, 100_000, 200_000) else {
                    panic!("band {band} not full");
                };
                let level = hi.max(-lo);
                if band == 1 || band == 3 {
                    assert!((level - 0.5).abs() < 0.05, "band {band}: {level}");
                } else {
                    assert!(level < 0.02, "band {band}: {level}");
                }
            }
        }
    }

    #[test]
    fn zc_cells_match_the_whole_file_bins() {
        let sr = 96_000u32;
        let n = 900_000usize;
        // A tone that changes every 0.1 s, quiet now and then.
        let x: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f64 / sr as f64;
                let step = (t * 10.0).floor();
                let hz = 20_000.0 + 1_000.0 * (step % 7.0);
                let amp = if step as u64 % 5 == 4 { 0.0 } else { 0.3 };
                (amp * (std::f64::consts::TAU * hz * t).sin()) as f32
            })
            .collect();
        let filter = crate::components::zc_chart::ZcFilter::off();
        let whole = crate::components::zc_chart::compute_bins(&x, sr, &filter, 16_000.0);
        let bin = zc_bin_samples(sr);
        let k = key(
            CellKind::Zc {
                view: ChannelView::MonoMix,
                filter,
                lowest_bat_hz: 16_000.0,
                bin,
            },
            n as u64,
            sr,
        );
        let plan = make_plan(&k, 300_000, 600_000, 300.0, true);
        assert_eq!(plan.cell, bin);
        let set = fill_all(plan, &[x]);
        let (mut same, mut count) = (0, 0);
        for b in (300_000 / bin as usize)..(600_000 / bin as usize) {
            let got = set.zc_bin(b as u64 * bin).expect("bin filled");
            count += 1;
            if (got.0 - whole[b].0).abs() < 1.0 && got.1 == whole[b].1 {
                same += 1;
            }
        }
        assert!(same * 100 >= count * 99, "{same} of {count} bins match");
    }

    #[test]
    fn wide_view_uses_band_levels() {
        let sr = 384_000u32;
        let n = 3_000_000usize;
        let x: Vec<f32> = (0..n)
            .map(|i| (0.4 * (std::f64::consts::TAU * 50_000.0 * i as f64 / sr as f64).sin()) as f32)
            .collect();
        let edges = crate::dsp::band_lanes::band_lane_edges(sr as f64 / 2.0);
        let k = key(
            CellKind::Lanes {
                edges: edges.clone(),
                view: ChannelView::MonoMix,
            },
            n as u64,
            sr,
        );
        let plan = make_plan(&k, 0, n as u64, n as f64 / 1200.0, true);
        assert!(matches!(plan.method, Method::Peaks { .. }));
        let set = fill_all(plan, &[x]);
        let tone_band = edges.iter().rposition(|&e| e <= 50_000.0).unwrap();
        let Fold::Full((lo, hi)) = set.fold(tone_band, 1_000_000, 1_100_000) else {
            panic!("not full");
        };
        assert!(
            (hi - 0.4).abs() < 0.04 && (lo + 0.4).abs() < 0.04,
            "{lo} {hi}"
        );
    }

    // ── After XForm ──

    use crate::audio::streaming_playback::PlaybackParams;
    use crate::dsp::pitch_shift::PitchFactor;
    use crate::state::PlaybackMode;

    const XF_RATE: u32 = 256_000;

    fn xf_params(mode: PlaybackMode) -> PlaybackParams {
        PlaybackParams {
            het_freq: 40_000.0,
            het_cutoff: 15_000.0,
            zc_factor: 8.0,
            zc_lowest_bat_hz: crate::dsp::ultrasonic::DEFAULT_LOWEST_BAT_HZ,
            ..PlaybackParams::preview(mode, 10.0, PitchFactor::down(10.0), None, 0.0)
        }
    }

    fn xf(params: PlaybackParams, resample: u32) -> Option<Arc<WaveXform>> {
        let xform = WaveXform::new(params, resample, XF_RATE);
        assert!(xform.is_some());
        xform.map(Arc::new)
    }

    fn wave_key(xform: Option<Arc<WaveXform>>, total: u64) -> CellKey {
        let view = ChannelView::MonoMix;
        key(CellKind::Wave { view }, total, XF_RATE).with_xform(xform)
    }

    /// Sweeps from 20 to 70 kHz of 20 ms, five a second, over a weak tone.
    fn calls(n: usize) -> Vec<f32> {
        let sr = f64::from(XF_RATE);
        (0..n)
            .map(|i| {
                let t = i as f64 / sr;
                let u = t % 0.2;
                let tone = 0.02 * (std::f64::consts::TAU * 9_000.0 * t).sin();
                let call = if u < 0.02 {
                    let phase = 70_000.0 * u - 0.5 * (50_000.0 / 0.02) * u * u;
                    0.5 * (std::f64::consts::PI * u / 0.02).sin()
                        * (std::f64::consts::TAU * phase).sin()
                } else {
                    0.0
                };
                (tone + call) as f32
            })
            .collect()
    }

    #[test]
    fn slices_after_xform_are_like_the_whole_file_after_it() {
        let total = 700_000usize;
        let samples = calls(total);
        let pass = || PlaybackParams {
            filter_enabled: true,
            filter_freq_low: 30_000.0,
            filter_freq_high: 50_000.0,
            filter_db_below: -60.0,
            filter_db_above: -60.0,
            ..xf_params(PlaybackMode::Normal)
        };
        let floor = crate::dsp::spectral_sub::NoiseFloor {
            bin_magnitudes: vec![2.0; 8192 / 2 + 1],
            fft_size: 8192,
            sample_rate: XF_RATE,
            analysis_duration_secs: 1.0,
            frame_count: 60,
        };
        let noise = PlaybackParams {
            noise_reduce_enabled: true,
            noise_reduce_strength: 1.0,
            noise_reduce_floor: Some(floor),
            ..xf_params(PlaybackMode::Normal)
        };
        let cases = [
            ("noise reduction", xf(noise, 0)),
            ("PASS", xf(pass(), 0)),
            ("HET", xf(xf_params(PlaybackMode::Heterodyne), 0)),
            ("PS", xf(xf_params(PlaybackMode::PitchShift), 0)),
            ("ZC", xf(xf_params(PlaybackMode::ZeroCrossing), 0)),
            ("resampling", xf(xf_params(PlaybackMode::Normal), 48_000)),
        ];
        for (name, xform) in cases {
            let whole = xform.as_ref().unwrap().apply(&samples, 0, XF_RATE, 0);
            let peak = whole.iter().fold(0f32, |m, v| m.max(v.abs()));
            assert!(peak > 0.01, "{name}: silent");
            let key = wave_key(xform, total as u64);
            // The middle third: every slice is read from inside the file.
            let plan = make_plan(&key, 250_000, 450_000, 200.0, true);
            assert_eq!(plan.cell, 64, "{name}");
            let set = fill_all(plan, std::slice::from_ref(&samples));
            assert!(set.is_complete());
            let mut worst = 0f32;
            for (i, &(lo, hi)) in set.bands[0].iter().enumerate() {
                let a = set.plan.start as usize + i * 64;
                let b = (a + 64).min(set.plan.end as usize);
                let (mut wlo, mut whi) = EMPTY;
                for &v in &whole[a..b] {
                    wlo = wlo.min(v);
                    whi = whi.max(v);
                }
                worst = worst.max((lo - wlo).abs()).max((hi - whi).abs());
            }
            assert!(worst < 0.02 * peak, "{name}: {worst} of {peak}");
        }
    }

    #[test]
    fn plans_after_xform_suit_their_own_view() {
        let xform = xf(xf_params(PlaybackMode::Heterodyne), 0);
        let lanes = CellKind::Lanes {
            edges: crate::dsp::band_lanes::band_lane_edges(f64::from(XF_RATE) / 2.0),
            view: ChannelView::MonoMix,
        };
        let total = 4_000_000_000u64;
        for kind in [CellKind::LeftRight, lanes] {
            let key = key(kind, total, XF_RATE).with_xform(xform.clone());
            for spp in [0.05, 1.0, 3.7, 40.0, 999.0, 20_000.0, 4_000_000.0] {
                let len = (spp * 1_000.0f64).max(10.0) as u64;
                let (a, b) = (total / 3, (total / 3 + len).min(total));
                let plan = make_plan(&key, a, b, spp, true);
                let set = CellSet::new(plan.clone());
                assert!(set.suits(&plan, a, b, spp), "{:?} at {spp}", key.kind);
                assert!(slice_len(&plan) <= XFORM_CELL_MAX.max(XFORM_SLICE) + plan.cell);
            }
        }
    }

    #[test]
    fn a_wider_view_takes_the_cells_there_are() {
        let samples = calls(900_000);
        let key = wave_key(xf(xf_params(PlaybackMode::Heterodyne), 0), 900_000);
        let near = fill_all(
            make_plan(&key, 300_000, 500_000, 100.0, true),
            std::slice::from_ref(&samples),
        );
        let wide = make_plan(&key, 200_000, 600_000, 400.0, true);
        let fresh = fill_all(wide.clone(), std::slice::from_ref(&samples));
        let mut set = CellSet::new(wide.clone());
        let all = set.slices_left.len();
        set.take_from(&near);
        let left = set.slices_left.len();
        assert!(left < all && left > 0, "{left} of {all}");
        while let Some(read) = set.take_slice() {
            let (a, n) = read.file_span(900_000);
            set.fill(
                &read,
                Some(vec![samples[a as usize..a as usize + n].to_vec()]),
            );
        }
        let peak = fresh.peak;
        for (got, want) in set.bands[0].iter().zip(&fresh.bands[0]) {
            assert!((got.0 - want.0).abs() < 0.02 * peak && (got.1 - want.1).abs() < 0.02 * peak);
        }
        // Not of another wave.
        let mut other = CellSet::new(make_plan(
            &wave_key(None, 900_000),
            200_000,
            600_000,
            400.0,
            true,
        ));
        let before = other.slices_left.len();
        other.take_from(&near);
        assert_eq!(other.slices_left.len(), before);
    }

    /// Works out one slice of the set being filled.
    fn one_slice(st: &mut CellsState, samples: &[f32]) {
        let p = st.pending.as_mut().unwrap();
        let read = p.take_slice().unwrap();
        let (a, n) = read.file_span(samples.len() as u64);
        let data = samples[a as usize..a as usize + n].to_vec();
        p.fill(&read, Some(vec![data]));
        st.settle();
    }

    #[test]
    fn zooming_out_again_uses_the_wide_cells() {
        let samples = calls(1_500_000);
        let key = wave_key(
            xf(xf_params(PlaybackMode::Heterodyne), 0),
            samples.len() as u64,
        );
        let plan = |from, to| make_plan(&key, from, to, (to - from) as f64 / 1_000.0, true);
        let mut st = CellsState::default();
        let show = |st: &mut CellsState, from, to| {
            st.begin(CellSet::new(plan(from, to)), 0.0);
            let mut worked = 0;
            while st.pending.is_some() {
                one_slice(st, &samples);
                worked += 1;
            }
            worked
        };
        let whole = (400_000, 1_000_000);
        assert!(show(&mut st, whole.0, whole.1) > 50);
        // Zoomed in on a call, then on a part of it.
        assert!(show(&mut st, 600_000, 640_000) > 0);
        assert!(show(&mut st, 615_000, 620_000) > 0);
        let sets = st.shown(&key, whole);
        assert_eq!((sets.near, sets.all.len()), (1, 2));
        assert!(sets.all[1].has(whole.0, whole.1, false));
        // Stacked bands is still scaled by the sound in and around the view.
        assert_eq!(sets.for_scale().len(), 1);
        // In the part that is zoomed in on, the wide cells are not used.
        assert_eq!(st.shown(&key, (615_000, 620_000)).all.len(), 1);
        assert_eq!(show(&mut st, whole.0, whole.1), 0);
        // Away and back, a view as wide.
        assert!(show(&mut st, 0, 100_000) > 0);
        assert_eq!(show(&mut st, whole.0, whole.1), 0);
        // Zoomed in before the wide view is ready: its slices are kept.
        let mut st = CellsState::default();
        st.begin(CellSet::new(plan(whole.0, whole.1)), 0.0);
        let all = st.pending.as_ref().unwrap().slices_left.len();
        for _ in 0..10 {
            one_slice(&mut st, &samples);
        }
        show(&mut st, 600_000, 610_000);
        st.begin(CellSet::new(plan(whole.0, whole.1)), 0.0);
        assert_eq!(
            st.pending.as_ref().unwrap().slices_left.len(),
            all - 10,
            "of {all}"
        );
        // Another setting drops them.
        let other = wave_key(
            xf(xf_params(PlaybackMode::PitchShift), 0),
            samples.len() as u64,
        );
        assert!(st.wide.is_some());
        st.begin(CellSet::new(make_plan(&other, 0, 1_000, 1.0, true)), 0.0);
        assert!(st.wide.is_none());
    }

    #[test]
    fn after_a_scroll_the_slices_in_view_go_first() {
        let key = wave_key(xf(xf_params(PlaybackMode::Heterodyne), 0), 100_000_000);
        let (from, len) = (20_000_000u64, 4_000_000u64);
        let mut set = CellSet::new(make_plan(&key, from, from + len, 4_000.0, true));
        let next = |set: &mut CellSet| {
            let read = set.take_slice().unwrap();
            (read.slice_start, read.slice_end)
        };
        let in_view = |(a, b): (u64, u64), from: u64| b > from && a < from + len;
        assert!(in_view(next(&mut set), from));
        // One view to the right, in the margin that was planned.
        let to = from + len;
        let all = set.slices_left.len();
        set.aim(to + len / 2);
        assert_eq!(set.slices_left.len(), all);
        let slices = (len / slice_len(&set.plan)) as usize;
        for _ in 0..slices {
            let slice = next(&mut set);
            assert!(in_view(slice, to), "{slice:?}");
        }
        // Less than a slice further, the order stays.
        let before = set.slices_left.clone();
        set.aim(to + len / 2 + 100);
        assert_eq!(set.slices_left, before);
    }

    #[test]
    fn slices_in_one_go_give_the_same_cells() {
        let samples = calls(900_000);
        for mode in [PlaybackMode::PitchShift, PlaybackMode::ZeroCrossing] {
            let key = wave_key(xf(xf_params(mode), 0), samples.len() as u64);
            let plan = make_plan(&key, 300_000, 700_000, 400.0, true);
            let one = fill_all(plan.clone(), std::slice::from_ref(&samples));
            let mut set = CellSet::new(plan);
            let mut goes = 0;
            while let Some(read) = set.take_slices(LATE_SLICES) {
                let (a, n) = read.file_span(samples.len() as u64);
                let data = samples[a as usize..a as usize + n].to_vec();
                set.fill(&read, Some(vec![data]));
                goes += 1;
            }
            assert!(set.is_complete());
            assert!(goes < set.slices_total * 2 / 3, "{goes}");
            for (x, y) in one.bands[0].iter().zip(&set.bands[0]) {
                let near = |a: f32, b: f32| (a - b).abs() < 0.02;
                assert!(near(x.0, y.0) && near(x.1, y.1), "{x:?} {y:?}");
            }
        }
    }

    #[test]
    fn the_wave_is_late_when_a_view_that_moves_lacks_it() {
        let mut late = Late::default();
        // A still view that waits for its wave.
        for now in [1_000.0, 1_400.0, 1_800.0] {
            late.note((0, 100), true, now);
        }
        assert!(!late.is_late(1_800.0));
        late.caught_up();
        // A view that moves.
        let mut late_from = |from: u64, lacks, now| {
            late.note((from, from + 100), lacks, now);
            late.is_late(now)
        };
        assert!(!late_from(1, false, 2_000.0));
        assert!(!late_from(2, true, 2_100.0));
        assert!(!late_from(3, true, 2_300.0));
        assert!(late_from(4, true, 2_400.0));
        // It goes on until the wave beside the view is there too.
        assert!(late_from(5, false, 2_500.0));
        late.caught_up();
        late.note((6, 106), false, 2_600.0);
        assert!(!late.is_late(2_600.0));
    }

    #[test]
    fn a_picture_that_stays_needs_nothing_beside_the_view() {
        for mode in [PlaybackMode::Heterodyne, PlaybackMode::ZeroCrossing] {
            let key = wave_key(xf(xf_params(mode), 0), 10_000_000);
            let view = (4_000_000, 6_000_000);
            let plan = make_plan(&key, view.0, view.1, 2_000.0, false);
            assert!(plan.start <= view.0 && view.0 - plan.start < plan.cell);
            assert_eq!(plan.end, view.1);
            assert!(CellSet::new(plan.clone()).suits(&plan, view.0, view.1, 2_000.0));
        }
    }

    #[test]
    fn zc_works_out_the_blocks_it_reads_and_goes_on_in_time() {
        let key = wave_key(xf(xf_params(PlaybackMode::ZeroCrossing), 0), 10_000_000);
        let (from, to) = (5_000_000, 5_001_000);
        let set = CellSet::new(make_plan(&key, from, to, 1.0, true));
        assert!(set.plan.start + 90_000 < from && set.plan.end > to + 90_000);
        assert!(!set.near_edge(from, to));
        assert!(!set.near_edge(from + 45_000, to + 45_000));
        assert!(set.near_edge(from + 50_000, to + 50_000));
        // A slice reads two blocks at most.
        for &s in &set.slices_left {
            assert!(slice_read(&set.plan, s, 1).file_span(10_000_000).1 <= 192_000);
        }
    }

    #[test]
    fn lane_labels_give_the_frequencies_heard() {
        assert_eq!(lane_label(5_000.0, 10_000.0, None), "5\u{2013}10\u{a0}kHz");
        let heard = |scale| lane_label(5_000.0, 10_000.0, Some(scale));
        assert_eq!(heard(1.0), "heard 5\u{2013}10\u{a0}kHz");
        assert_eq!(heard(0.1), "heard 0.5\u{2013}1\u{a0}kHz");
    }

    #[test]
    fn the_old_wave_stays_until_the_new_one_is_ready() {
        let samples = calls(900_000);
        let channels = std::slice::from_ref(&samples);
        let het = |het_freq| PlaybackParams {
            het_freq,
            ..xf_params(PlaybackMode::Heterodyne)
        };
        let (old, new) = (
            wave_key(xf(het(40_000.0), 0), 900_000),
            wave_key(xf(het(45_000.0), 0), 900_000),
        );
        let (a0, a1) = (100_000, 800_000);
        let plan = |key: &CellKey| make_plan(key, a0, a1, 700.0, true);
        let mut st = CellsState {
            done: Some(fill_all(plan(&old), channels)),
            ..CellsState::default()
        };
        st.begin(CellSet::new(plan(&new)), 1_000.0);
        one_slice(&mut st, &samples);
        // Part of the new wave is there, but not for long enough.
        st.swap_when_ready(&new, a0, a1, 1_100.0);
        assert!(st.stand_in(&new).is_some_and(|s| s.plan.key == old));
        // A third setting lets the second finish for a moment, not for ever.
        let third = wave_key(xf(het(50_000.0), 0), 900_000);
        assert!(st.lets_finish(&third, a0, a1, 1_100.0));
        assert!(!st.lets_finish(&third, a0, a1, 1_300.0));
        // After SWAP_MS a part is enough.
        st.swap_when_ready(&new, a0, a1, 1_000.0 + SWAP_MS);
        assert!(st.stand_in(&new).is_none());
        // That part then stays for the third.
        st.begin(CellSet::new(plan(&third)), 1_400.0);
        assert!(st.stand_in(&third).is_some_and(|s| s.plan.key == new));
        // Back to the second, which goes on from its part.
        let all = CellSet::new(plan(&new)).slices_left.len();
        st.begin(CellSet::new(plan(&new)), 1_410.0);
        assert_eq!(st.pending.as_ref().unwrap().slices_left.len(), all - 1);
        assert!(st.stand_in(&new).is_none());
        while st.pending.is_some() {
            one_slice(&mut st, &samples);
        }
        st.swap_when_ready(&new, a0, a1, 1_411.0);
        assert!(st.done.as_ref().is_some_and(|s| s.plan.key == new));
    }

    #[test]
    fn a_wave_of_another_file_or_mode_never_stands_in() {
        let samples = calls(200_000);
        let raw = wave_key(None, 200_000);
        let st = CellsState {
            done: Some(fill_all(
                make_plan(&raw, 0, 200_000, 200.0, true),
                std::slice::from_ref(&samples),
            )),
            ..CellsState::default()
        };
        let het = xf(xf_params(PlaybackMode::Heterodyne), 0);
        assert!(st.stand_in(&raw.clone().with_xform(het)).is_some());
        assert!(st
            .stand_in(&key(CellKind::LeftRight, 200_000, XF_RATE))
            .is_none());
        let other_file = CellKey {
            source_id: 2,
            ..raw.clone()
        };
        assert!(st.stand_in(&other_file).is_none());
        assert!(st.stand_in(&raw).is_none());
    }
}
