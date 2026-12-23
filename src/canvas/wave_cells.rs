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

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use leptos::prelude::*;
use web_sys::CanvasRenderingContext2d;

use crate::audio::source::{AudioSource, ChannelView};
use crate::canvas::waveform_renderer::{compute_viewport, draw_center_line, draw_selection};
use crate::dsp::band_lanes::{band_peak_frames, peak_frame_len};
use crate::dsp::filters::{split_bands_fft, split_three_bands_fft};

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
}

impl CellKey {
    pub fn new(source: &Arc<dyn AudioSource>, sample_rate: u32, kind: CellKind) -> Self {
        CellKey {
            source_id: Arc::as_ptr(source) as *const u8 as usize,
            total: source.total_samples(),
            sample_rate,
            kind,
        }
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

fn make_plan(key: &CellKey, vis_start: u64, vis_end: u64, spp: f64) -> Plan {
    let vis_len = vis_end.saturating_sub(vis_start).max(1);
    let method = method_for(key, vis_len);
    let mut cell = ((spp / 2.0).floor() as u64).max(1);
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
        let mut slices: Vec<u64> = (plan.start..plan.end).step_by(slice as usize).collect();
        let focus = plan.focus as i64;
        slices.sort_by_key(|&s| (s as i64 + slice as i64 / 2 - focus).abs());
        // Taken from the back.
        slices.reverse();
        let slices_total = slices.len();
        CellSet {
            plan,
            bands: vec![vec![EMPTY; n_cells]; n_bands],
            peak: 0.0,
            band_peaks: vec![0.0; n_bands],
            slices_left: slices,
            slices_total,
            in_flight: 0,
        }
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
        (p.start > 0 && vis_start < p.start + slack)
            || (p.end < p.key.total && vis_end + slack > p.end)
    }

    /// Take the next slice: its start and the samples to read for it.
    fn take_slice(&mut self) -> Option<SliceRead> {
        let s = self.slices_left.pop()?;
        self.in_flight += 1;
        Some(slice_read(&self.plan, s))
    }

    /// Fill the cells of one slice from what was read for it (`None` when
    /// the samples could not be loaded; its cells stay empty).
    fn fill(&mut self, read: &SliceRead, data: Option<Vec<Vec<f32>>>) {
        self.in_flight = self.in_flight.saturating_sub(1);
        let Some(data) = data else { return };
        let plan = &self.plan;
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
        Method::Exact => EXACT_SLICE,
        Method::Peaks { .. } => PEAKS_SLICE,
        Method::MinMax | Method::Zc => MINMAX_SLICE,
    };
    base.div_ceil(plan.cell).max(1) * plan.cell
}

/// One slice: the samples it fills, and the samples to read for it
/// (`read_start` may be before 0; the part outside the file reads as zeros).
struct SliceRead {
    slice_start: u64,
    slice_end: u64,
    read_start: i64,
    read_len: usize,
    views: Vec<ChannelView>,
}

fn slice_read(plan: &Plan, s: u64) -> SliceRead {
    let e = (s + slice_len(plan)).min(plan.end);
    let (pad, views) = match (&plan.key.kind, plan.method) {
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
    SliceRead {
        slice_start: s,
        slice_end: e,
        read_start: s as i64 - pad as i64,
        read_len: (e - s + 2 * pad) as usize,
        views,
    }
}

impl SliceRead {
    /// The part of the read inside the file.
    fn file_span(&self, total: u64) -> (u64, usize) {
        let a = self.read_start.max(0) as u64;
        let b = ((self.read_start + self.read_len as i64).max(0) as u64).min(total);
        (a, b.saturating_sub(a) as usize)
    }
}

/// `buf` (read from `file_span`) placed in a zero buffer of `read_len`.
fn padded(buf: &[f32], read: &SliceRead, total: u64) -> Vec<f32> {
    let (a, _) = read.file_span(total);
    let mut out = vec![0.0f32; read.read_len];
    let off = (a as i64 - read.read_start) as usize;
    let n = buf.len().min(read.read_len - off);
    out[off..off + n].copy_from_slice(&buf[..n]);
    out
}

#[derive(Default)]
struct CellsState {
    /// The last complete set.
    done: Option<CellSet>,
    /// The set being filled, if any.
    pending: Option<CellSet>,
    /// Bumped to stop the running task.
    gen: u64,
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

/// Make sure cells for this view exist or are being computed. Call from the
/// draw Effect before drawing. `tick` is bumped after each finished slice.
pub fn request(
    source: &Arc<dyn AudioSource>,
    key: &CellKey,
    vis_start: u64,
    vis_end: u64,
    spp: f64,
    tick: RwSignal<u32>,
) {
    let want = make_plan(key, vis_start, vis_end, spp);
    // The task below runs later, when `Owner::now` can be another one.
    let owner = Owner::now();
    let start_job = owner.with(|c| {
        let mut st = c.borrow_mut();
        let pending_ok = st
            .pending
            .as_ref()
            .is_some_and(|p| p.suits(&want, vis_start, vis_end, spp));
        if pending_ok {
            return false;
        }
        let done_ok = st
            .done
            .as_ref()
            .is_some_and(|d| d.suits(&want, vis_start, vis_end, spp));
        if done_ok {
            if st.pending.is_some() {
                // The running task is for a view that is gone.
                st.gen += 1;
                st.pending = None;
            }
            return st
                .done
                .as_ref()
                .is_some_and(|d| d.near_edge(vis_start, vis_end));
        }
        true
    });
    if !start_job {
        return;
    }

    let mut set = CellSet::new(want);
    let range_len = set.plan.end - set.plan.start;
    let sync_max = match set.plan.method {
        Method::Exact => SYNC_MAX_EXACT,
        Method::MinMax => SYNC_MAX_MINMAX,
        Method::Peaks { .. } | Method::Zc => 0,
    };
    if range_len <= sync_max
        && crate::audio::streaming_source::region_ready(
            &**source,
            set.plan.start,
            range_len as usize,
        )
    {
        // Small and in memory: fill it now.
        while let Some(read) = set.take_slice() {
            let (a, n) = read.file_span(set.plan.key.total);
            let data = read
                .views
                .iter()
                .map(|&v| source.read_region(v, a, n))
                .collect();
            set.fill(&read, Some(data));
        }
        owner.with(|c| {
            let mut st = c.borrow_mut();
            st.gen += 1;
            st.pending = None;
            st.done = Some(set);
        });
        return;
    }

    let gen = owner.with(|c| {
        let mut st = c.borrow_mut();
        st.gen += 1;
        st.pending = Some(set);
        st.gen
    });
    let source = source.clone();
    leptos::task::spawn_local(async move {
        loop {
            let next = owner.with(|c| {
                let mut st = c.borrow_mut();
                if st.gen != gen {
                    return None;
                }
                st.pending
                    .as_mut()
                    .and_then(|p| p.take_slice().map(|r| (r, p.plan.key.total)))
            });
            let Some((read, total)) = next else { break };
            let (a, n) = read.file_span(total);
            let data =
                crate::audio::streaming_source::read_views_ready(&*source, &read.views, a, n)
                    .await
                    .views;
            let live = owner.with(|c| {
                let mut st = c.borrow_mut();
                if st.gen != gen {
                    return false;
                }
                if let Some(p) = st.pending.as_mut() {
                    p.fill(&read, data);
                }
                true
            });
            if !live {
                return;
            }
            tick.try_update(|n| *n = n.wrapping_add(1));
            crate::web_util::yield_now().await;
        }
        owner.with(|c| {
            let mut st = c.borrow_mut();
            if st.gen == gen && st.pending.as_ref().is_some_and(|p| p.is_complete()) {
                st.done = st.pending.take();
            }
        });
        tick.try_update(|n| *n = n.wrapping_add(1));
    });
}

/// Drop all cells, for when the view no longer needs them.
pub fn clear() {
    Owner::now().with(|c| {
        let mut st = c.borrow_mut();
        if st.done.is_some() || st.pending.is_some() {
            st.gen += 1;
            st.done = None;
            st.pending = None;
        }
    });
}

/// The sets to draw for `key`, newest first.
fn with_sets<R>(key: &CellKey, f: impl FnOnce(&[&CellSet]) -> R) -> R {
    Owner::now().with(|c| {
        let st = c.borrow();
        let sets: Vec<&CellSet> = [st.pending.as_ref(), st.done.as_ref()]
            .into_iter()
            .flatten()
            .filter(|s| s.plan.key == *key)
            .collect();
        f(&sets)
    })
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
}

/// The first `bands` bands or channels of `key`'s cells per pixel of `v`.
pub fn columns(key: &CellKey, v: &WaveView, bands: usize) -> Columns {
    let (spans, spp) = pixel_spans(v);
    with_sets(key, |sets| {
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
        }
    })
}

/// Zero-crossing bins `first..last` of `key` (a [`CellKind::Zc`]): `(rate,
/// armed)`, or `None` for a bin not worked out yet.
pub fn zc_bins(key: &CellKey, first: usize, last: usize) -> Vec<Option<(f64, bool)>> {
    let CellKind::Zc { bin, .. } = key.kind else {
        return vec![None; last.saturating_sub(first)];
    };
    with_sets(key, |sets| {
        (first..last)
            .map(|b| sets.iter().find_map(|s| s.zc_bin(b as u64 * bin)))
            .collect()
    })
}

/// Hatch the pixels with no value as not read, and keep what was drawn for
/// the test hook, when `v` is a streamed file's.
fn mark_streamed(
    ctx: &CanvasRenderingContext2d,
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
    };
    crate::canvas::wave_streamed::hatch_columns(ctx, &cols, &[0], v);
    crate::canvas::wave_streamed::record(file_id, mode, v, &cols);
}

/// Share of the visible samples the newest set has not filled yet, as a
/// whole percentage done, or `None` when nothing is pending for this view.
fn pending_percent(sets: &[&CellSet]) -> Option<u32> {
    let p = sets.first().filter(|s| !s.is_complete())?;
    let left = p.slices_left.len() + p.in_flight;
    Some((100 * (p.slices_total - left) / p.slices_total.max(1)) as u32)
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
    /// The file's id when it is streamed: pixels whose samples have not been
    /// read are then drawn as not read.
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

/// Upper and lower edges of one channel's min/max as two lines.
fn outline(
    ctx: &CanvasRenderingContext2d,
    sets: &[&CellSet],
    band: usize,
    spans: &[(f64, u64, u64)],
    mid: f64,
    scale: f64,
    color: &str,
) {
    ctx.set_stroke_style_str(color);
    ctx.set_line_width(1.25);
    for upper in [true, false] {
        ctx.begin_path();
        let mut pen_down = false;
        for &(x, a0, a1) in spans {
            let Some((lo, hi)) = px_value(sets, band, a0, a1) else {
                pen_down = false;
                continue;
            };
            let y = mid - (if upper { hi } else { lo }) as f64 * scale;
            if pen_down {
                ctx.line_to(x + 0.5, y);
            } else {
                ctx.move_to(x + 0.5, y);
                pen_down = true;
            }
        }
        ctx.stroke();
    }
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
/// Louder parts are clipped at the lane edges rather than drawn over the
/// neighbouring lanes. Returns the dB texts drawn, top lane first.
pub fn draw_lanes(
    ctx: &CanvasRenderingContext2d,
    key: &CellKey,
    v: &WaveView,
    per_lane: f64,
) -> Vec<String> {
    let CellKind::Lanes { edges, .. } = &key.kind else {
        return Vec::new();
    };
    let per_lane = per_lane.clamp(0.0, 1.0);
    let (spans, spp) = begin(ctx, v);
    let n = edges.len().saturating_sub(1).max(1);
    let lane_h = v.height / n as f64;
    with_sets(key, |sets| {
        let loudest = sets.iter().map(|s| s.peak).fold(0.0f32, f32::max) as f64;
        let gain = 10f64.powf(v.gain_db / 20.0);
        let full = lane_h / 2.0 * 0.9;
        // The magnification each lane gets when scaled on its own.
        let boost: Vec<f64> = (0..n)
            .map(|band| {
                let own = sets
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
        mark_streamed(ctx, v, sets, &spans, n, "lanes");
        // Labels: every lane when there is room, else every 2nd or 3rd
        // lane counting from the bottom, so labels never overlap.
        let every = (15.0 / lane_h).ceil().max(1.0) as usize;
        let mut boost_texts = Vec::new();
        for band in (0..n).step_by(every) {
            let top = (n - 1 - band) as f64 * lane_h;
            let text = crate::format_units::khz_range(
                edges[band].round() as i64,
                edges[band + 1].round() as i64,
                2,
            )
            .replace('\u{2060}', "");
            let w = boxed_label(ctx, &text, 4.0, top + 1.0);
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

/// Left channel: filled bars. Right channel: an outline over them. Where the
/// two match, the orange outline sits on the edge of the blue fill.
const LEFT_FILL: &str = "rgba(70, 160, 255, 0.6)";
const RIGHT_LINE: &str = "rgba(255, 150, 50, 0.95)";
/// Left channel when zoomed in to single samples, where it is a line, not a fill.
const LEFT_LINE: &str = "rgba(70, 160, 255, 0.95)";

/// Draw the left and right channels overlaid in one lane, with a legend.
/// Returns false when no cells are ready yet, so the caller can draw the
/// mono wave instead.
pub fn draw_left_right(ctx: &CanvasRenderingContext2d, key: &CellKey, v: &WaveView) -> bool {
    let ready = with_sets(key, |sets| {
        !sets.is_empty() && sets.iter().any(|s| s.peak > 0.0 || s.is_complete())
    });
    if !ready {
        return false;
    }
    let (spans, spp) = begin(ctx, v);
    let mid = v.height / 2.0;
    draw_center_line(ctx, mid, v.width);
    let scale = 10f64.powf(v.gain_db / 20.0) * mid * 0.9;
    with_sets(key, |sets| {
        let line_mode = spp <= 2.0 && sets.first().is_some_and(|s| s.plan.cell == 1);
        if line_mode {
            trace(ctx, sets, 0, &spans, true, mid, mid, scale, LEFT_LINE, 1.5);
            trace(ctx, sets, 1, &spans, true, mid, mid, scale, RIGHT_LINE, 1.0);
        } else {
            trace(ctx, sets, 0, &spans, false, mid, mid, scale, LEFT_FILL, 1.0);
            outline(ctx, sets, 1, &spans, mid, scale, RIGHT_LINE);
        }
        mark_streamed(ctx, v, sets, &spans, 2, "left-right");
        if let Some(pct) = pending_percent(sets) {
            if spans
                .iter()
                .any(|&(_, a0, a1)| px_value(sets, 0, a0, a1).is_none())
            {
                progress_note(ctx, v, &format!("Loading both channels: {pct}%"));
            }
        }
    });
    // Legend: a filled swatch for Left, an outlined one for Right.
    ctx.set_font("10px sans-serif");
    let lw = ctx.measure_text("Left").map(|m| m.width()).unwrap_or(20.0);
    let rw = ctx.measure_text("Right").map(|m| m.width()).unwrap_or(24.0);
    let (x, top, h) = (4.0, 2.0, 15.0);
    let box_w = 6.0 + 10.0 + 4.0 + lw + 10.0 + 10.0 + 4.0 + rw + 6.0;
    ctx.set_fill_style_str("rgba(10, 10, 10, 0.85)");
    ctx.fill_rect(x, top, box_w, h);
    let mut cx = x + 6.0;
    ctx.set_fill_style_str(LEFT_FILL);
    ctx.fill_rect(cx, top + 3.0, 10.0, 9.0);
    cx += 14.0;
    ctx.set_fill_style_str("rgba(255, 255, 255, 0.75)");
    let _ = ctx.fill_text("Left", cx, top + 11.0);
    cx += lw + 10.0;
    ctx.set_stroke_style_str(RIGHT_LINE);
    ctx.set_line_width(1.25);
    ctx.stroke_rect(cx + 0.5, top + 3.5, 9.0, 8.0);
    cx += 14.0;
    let _ = ctx.fill_text("Right", cx, top + 11.0);
    true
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
                        let plan = make_plan(&k, vs, ve, spp);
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
        let plan = make_plan(&k, 100_000, 400_000, 300.0);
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
        let plan = make_plan(&k, 50_000, 300_000, 200.0);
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
                        let plan = make_plan(&k, vs, ve, spp);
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
            let plan = make_plan(&k, 50_000, 50_000 + vis, vis as f64 / 1200.0);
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
        let plan = make_plan(&k, 300_000, 600_000, 300.0);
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
        let plan = make_plan(&k, 0, n as u64, n as f64 / 1200.0);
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
}
