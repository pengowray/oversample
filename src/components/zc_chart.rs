use crate::canvas::spectrogram_renderer::{self, FreqMarkerState, FreqShiftMode};
use crate::components::gutter::{BandGutter, TimeGutter};
use crate::components::playhead::Playhead;
use crate::components::spectrogram_events::{apply_band_handle_drag, apply_hand_pan};
use crate::components::spectrogram_timeline::{self, TimelineFrame};
use crate::dsp::filters::{apply_eq_filter, apply_eq_filter_fast, BandMode};
use crate::dsp::zc_divide::zc_rate_per_bin;
use crate::state::store_fields::*;
use crate::state::{AppState, CanvasTool, FilterQuality, SpectrogramHandle};
use crate::viewport;
use leptos::ev::MouseEvent;
use leptos::prelude::*;
use oversample_core::erased_sort::SortErased;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

const ZC_BIN_DURATION: f64 = 0.001; // 1ms bins
const TAU: f64 = std::f64::consts::TAU;
/// Width (px) of the chart's left edge where hovering shows the frequency
/// labels with their unit and, in ZC playback, the frequency heard ("50 kHz
/// → 5 kHz"). The chart has no label column of its own: the frequency strip
/// beside it (`BandGutter`) gives the scale, so the dots use the whole width.
const LABEL_AREA_WIDTH: f64 = 60.0;
/// Dots closer together than this (seconds) count as one group when the
/// chart looks for the nearest dots to an empty view.
const DOT_RUN_JOIN_SECS: f64 = 0.05;
/// "Go to the first dots" puts the dots this fraction of the view after the
/// "play here" mark, so the dashed mark does not cover them and Play starts
/// just before them.
const GO_TO_LEAD_FRACTION: f64 = 0.03;
/// Files whose zero-crossing bins are kept in the cache (one entry per
/// file). A timeline of more clips than this computes the ones in view again
/// when it comes back to them.
const BINS_CACHE_MAX: usize = 48;

/// The chart's frequency range: the stored view, or the whole file up to
/// `file_max_freq`, with the top kept inside the file as the spectrogram
/// and the frequency strip keep it.
fn dots_freq_range(lo: Option<f64>, hi: Option<f64>, file_max_freq: f64) -> (f64, f64) {
    let hi = hi.unwrap_or(file_max_freq).min(file_max_freq);
    let lo = lo.unwrap_or(0.0).max(0.0);
    if hi - lo < 1.0 {
        (0.0, file_max_freq)
    } else {
        (lo, hi)
    }
}

/// Pick a nice grid interval (in kHz) for the visible frequency range.
fn grid_interval_khz(range_khz: f64) -> f64 {
    if range_khz <= 10.0 {
        2.0
    } else if range_khz <= 25.0 {
        5.0
    } else if range_khz <= 60.0 {
        10.0
    } else if range_khz <= 150.0 {
        20.0
    } else {
        50.0
    }
}

// ── Zero-crossing bins, cached per file ──────────────────────────────────
//
// Each file's bins are computed once for the EQ settings and the file's
// lowest bat frequency, by a task that does one file at a time and yields
// between files, and kept here, outside the component: the chart is
// remounted on every switch of view, and a timeline has several files.

/// The EQ settings the bins depend on.
#[derive(Clone, Debug, PartialEq)]
pub struct ZcFilter {
    enabled: bool,
    freq_low: f64,
    freq_high: f64,
    db_below: f64,
    db_selected: f64,
    db_harmonics: f64,
    db_above: f64,
    band_mode: BandMode,
    quality: FilterQuality,
}

/// One file's bins for one set of settings. The length and rate change when
/// a live recording grows or a file is corrected for time expansion.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct BinsKey {
    file_id: u64,
    sample_rate: u32,
    len: usize,
    settings: String,
}

type Bins = Arc<Vec<(f64, bool)>>;

struct BinsJob {
    key: BinsKey,
    filter: ZcFilter,
    lowest_bat_hz: f32,
}

thread_local! {
    static BINS_CACHE: RefCell<HashMap<BinsKey, Bins>> = RefCell::new(HashMap::new());
    /// Files waiting for their bins, most wanted first.
    static BINS_QUEUE: RefCell<Vec<BinsJob>> = const { RefCell::new(Vec::new()) };
    static BINS_WORKER_RUNNING: Cell<bool> = const { Cell::new(false) };
    /// Bumped when bins are ready: the open chart's redraw signal.
    static BINS_READY: Cell<Option<RwSignal<u32>>> = const { Cell::new(None) };
}

fn cached_bins(key: &BinsKey) -> Option<Bins> {
    BINS_CACHE.with(|c| c.borrow().get(key).cloned())
}

/// The bins for `key`, or while they are being computed, the file's bins for
/// its previous settings, so the chart does not go blank during an EQ or
/// band change. For drawing only: where the dots are is worked out from
/// exact bins.
fn bins_to_draw(key: &BinsKey) -> Option<Bins> {
    BINS_CACHE.with(|c| {
        let c = c.borrow();
        c.get(key).cloned().or_else(|| {
            c.iter()
                .find(|(k, _)| k.file_id == key.file_id && k.sample_rate == key.sample_rate)
                .map(|(_, b)| b.clone())
        })
    })
}

impl ZcFilter {
    /// The present EQ settings. Reactive.
    pub(crate) fn current(state: &AppState) -> Self {
        ZcFilter {
            enabled: state.filter.enabled().get(),
            freq_low: state.filter.freq_low().get(),
            freq_high: state.filter.freq_high().get(),
            db_below: state.filter.db_below().get(),
            db_selected: state.filter.db_selected().get(),
            db_harmonics: state.filter.db_harmonics().get(),
            db_above: state.filter.db_above().get(),
            band_mode: state.filter.band_mode().get(),
            quality: state.filter.quality().get(),
        }
    }

    /// The EQ off, for tests.
    #[cfg(test)]
    pub(crate) fn off() -> Self {
        ZcFilter {
            enabled: false,
            freq_low: 0.0,
            freq_high: 0.0,
            db_below: 0.0,
            db_selected: 0.0,
            db_harmonics: 0.0,
            db_above: 0.0,
            band_mode: BandMode::ThreeBand,
            quality: FilterQuality::default(),
        }
    }
}

/// Zero-crossing rate per bin of `samples`, as the Dots view and the Wave
/// view's ZC chart show it: through the EQ when it is on, else through the
/// bat band-pass.
pub(crate) fn compute_bins(
    samples: &[f32],
    sr: u32,
    f: &ZcFilter,
    lowest_bat_hz: f32,
) -> Vec<(f64, bool)> {
    if f.enabled {
        let filtered = match f.quality {
            FilterQuality::Fast => apply_eq_filter_fast(
                samples,
                sr,
                f.freq_low,
                f.freq_high,
                f.db_below,
                f.db_selected,
                f.db_harmonics,
                f.db_above,
                f.band_mode,
            ),
            FilterQuality::Spectral => apply_eq_filter(
                samples,
                sr,
                f.freq_low,
                f.freq_high,
                f.db_below,
                f.db_selected,
                f.db_harmonics,
                f.db_above,
                f.band_mode,
            ),
        };
        zc_rate_per_bin(&filtered, sr, ZC_BIN_DURATION, true, lowest_bat_hz)
    } else {
        zc_rate_per_bin(samples, sr, ZC_BIN_DURATION, false, lowest_bat_hz)
    }
}

/// Queue the files in `jobs` (most wanted first), replacing what was queued,
/// and start the task that computes them if it is not running.
fn request_bins(state: AppState, jobs: Vec<BinsJob>) {
    BINS_QUEUE.with(|q| *q.borrow_mut() = jobs);
    if BINS_WORKER_RUNNING.with(|w| w.replace(true)) {
        return;
    }
    leptos::task::spawn_local(async move {
        loop {
            // Let the page draw and take input between files.
            crate::web_util::yield_now().await;
            let job = BINS_QUEUE.with(|q| {
                let mut q = q.borrow_mut();
                (!q.is_empty()).then(|| q.remove(0))
            });
            let Some(job) = job else { break };
            if cached_bins(&job.key).is_some() {
                continue;
            }
            // Use audio.samples directly: read_region would allocate a
            // duplicate Vec, which for multi-hour M4A files runs the WASM
            // heap out of memory. For a streamed file this is its head.
            let samples = state.library.files().try_with_untracked(|files| {
                files
                    .iter()
                    .find(|f| {
                        f.id == job.key.file_id
                            && f.audio.sample_rate == job.key.sample_rate
                            && f.audio.samples.len() == job.key.len
                    })
                    .map(|f| f.audio.samples.clone())
            });
            let Some(Some(samples)) = samples else {
                continue;
            };
            let bins = compute_bins(
                &samples,
                job.key.sample_rate,
                &job.filter,
                job.lowest_bat_hz,
            );
            BINS_CACHE.with(|c| {
                let mut c = c.borrow_mut();
                // One entry per file: its bins for older settings, or for an
                // older length of a growing recording, are replaced.
                c.retain(|k, _| k.file_id != job.key.file_id);
                if c.len() >= BINS_CACHE_MAX {
                    if let Some(k) = c.keys().next().cloned() {
                        c.remove(&k);
                    }
                }
                c.insert(job.key, Arc::new(bins));
            });
            if let Some(tick) = BINS_READY.with(|t| t.get()) {
                tick.try_update(|n| *n = n.wrapping_add(1));
            }
        }
        BINS_WORKER_RUNNING.with(|w| w.set(false));
    });
}

// ── What the chart shows ─────────────────────────────────────────────────

/// One recording drawn in the chart: the open file, or a clip of the open
/// timeline.
#[derive(Clone, Debug, PartialEq)]
struct DotsClip {
    file_index: usize,
    file_id: u64,
    sample_rate: u32,
    /// Samples in memory: the whole file, or the decoded head of a streamed one.
    len: usize,
    /// Start on the timeline (0 for a single file), and length, in seconds.
    offset: f64,
    duration: f64,
    row: usize,
    /// The file's top frequency in Hz. Above it the clip has no dots.
    max_freq: f64,
    lowest_bat_hz: f32,
    /// An Anabat .zc file: its dots are the file's own.
    is_zc: bool,
    /// Seconds from the clip's start that have been read into memory: all of
    /// it, or the head of a streamed file.
    known_secs: f64,
}

impl DotsClip {
    fn key(&self, filter: &ZcFilter) -> BinsKey {
        BinsKey {
            file_id: self.file_id,
            sample_rate: self.sample_rate,
            len: self.len,
            // With the filter off its settings do not change the bins.
            settings: if filter.enabled {
                format!("{filter:?}|{}", self.lowest_bat_hz)
            } else {
                format!("off|{}", self.lowest_bat_hz)
            },
        }
    }
}

/// The recordings in the chart and the time and frequency axes they share.
#[derive(Clone, Debug, PartialEq)]
struct DotsLayout {
    clips: Vec<DotsClip>,
    row_count: usize,
    /// Seconds per spectrogram column of the file the zoom is counted in
    /// (on a timeline, the clip with the highest sample rate).
    time_res: f64,
    /// Top of the frequency axis, in Hz.
    file_max_freq: f64,
    /// Length of the file or of the timeline, in seconds.
    duration: f64,
    is_timeline: bool,
}

/// Where the dots are, in timeline seconds, for the frequency range shown.
#[derive(Clone, Debug, PartialEq)]
struct DotRuns {
    /// Groups of dots as (start, end), in time order.
    runs: Vec<(f64, f64)>,
    /// Some dots are outside the frequency range shown.
    any_outside: bool,
    /// Where the chart stops knowing where the dots are: the start of a clip
    /// whose dots are not computed yet, or the end of a streamed file's head.
    /// `None` when every clip is known to its end.
    known_until: Option<f64>,
}

/// The line in the middle of a chart with no dots in view.
#[derive(Clone, Debug, PartialEq)]
enum EmptyLine {
    /// Dots later on: the first in the recording, or the next after the view.
    Later { first: bool, at: f64 },
    /// Dots only before the view: the start of the last group.
    Earlier { at: f64 },
    /// No dots at all.
    NoDots,
    /// Dots, but all outside the frequency range shown (lo, hi in Hz).
    OutsideRange { lo: f64, hi: f64 },
}

fn dot_runs(
    layout: &DotsLayout,
    filter: &ZcFilter,
    files: &[crate::state::LoadedFile],
    min_freq: f64,
    max_freq: f64,
) -> DotRuns {
    let mut runs: Vec<(f64, f64)> = Vec::new();
    let mut any_outside = false;
    let mut known_until: Option<f64> = None;
    let push = |t: f64, runs: &mut Vec<(f64, f64)>| match runs.last_mut() {
        Some(last) if t - last.1 <= DOT_RUN_JOIN_SECS && t >= last.0 => last.1 = last.1.max(t),
        _ => runs.push((t, t)),
    };
    let forget_after = |t: f64, known: &mut Option<f64>| {
        *known = Some(known.map_or(t, |k: f64| k.min(t)));
    };
    for clip in &layout.clips {
        let mut clip_runs = Vec::new();
        if clip.is_zc {
            let Some(zc) = files
                .get(clip.file_index)
                .and_then(|f| f.audio.metadata.zc_data.as_ref())
            else {
                continue;
            };
            for (&t, &f) in zc.times_s.iter().zip(&zc.freqs_hz) {
                if f <= 0.0 {
                    continue;
                }
                if f < min_freq || f > max_freq {
                    any_outside = true;
                    continue;
                }
                push(clip.offset + t, &mut clip_runs);
            }
        } else {
            let Some(bins) = cached_bins(&clip.key(filter)) else {
                forget_after(clip.offset, &mut known_until);
                continue;
            };
            for (i, &(hz, _)) in bins.iter().enumerate() {
                if hz <= 0.0 {
                    continue;
                }
                if hz < min_freq || hz > max_freq {
                    any_outside = true;
                    continue;
                }
                push(clip.offset + i as f64 * ZC_BIN_DURATION, &mut clip_runs);
            }
            if clip.known_secs < clip.duration - 0.01 {
                forget_after(clip.offset + clip.known_secs, &mut known_until);
            }
        }
        runs.extend(clip_runs);
    }
    // Clips on several rows overlap in time: put the groups in time order.
    runs.sort_erased_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(runs.len());
    for r in runs {
        match merged.last_mut() {
            Some(last) if r.0 - last.1 <= DOT_RUN_JOIN_SECS => last.1 = last.1.max(r.1),
            _ => merged.push(r),
        }
    }
    DotRuns {
        runs: merged,
        any_outside,
        known_until,
    }
}

/// What the line in the middle of the chart says for the view
/// `view_start`..`view_end`, or `None` for no line: dots are in view, or
/// the chart does not know yet.
fn empty_line(
    runs: &DotRuns,
    view_start: f64,
    view_end: f64,
    freq: (f64, f64),
) -> Option<EmptyLine> {
    // The first group that does not end before the view.
    let idx = runs.runs.partition_point(|r| r.1 < view_start);
    if let Some(r) = runs.runs.get(idx) {
        if r.0 <= view_end {
            return None; // dots in view
        }
    }
    let known_until = runs.known_until.unwrap_or(f64::INFINITY);
    if known_until < view_end {
        return None;
    }
    match runs.runs.get(idx) {
        Some(next) if next.0 < known_until => Some(EmptyLine::Later {
            first: idx == 0,
            at: next.0,
        }),
        Some(_) => None,
        None if runs.known_until.is_some() => None,
        None if idx > 0 => Some(EmptyLine::Earlier {
            at: runs.runs[idx - 1].0,
        }),
        None if runs.any_outside => Some(EmptyLine::OutsideRange {
            lo: freq.0,
            hi: freq.1,
        }),
        None => Some(EmptyLine::NoDots),
    }
}

#[component]
pub fn ZcDotChart() -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let hand_drag_start = RwSignal::new((0.0f64, 0.0f64));
    let pinch_state: RwSignal<Option<crate::components::pinch::PinchState>> = RwSignal::new(None);
    // Bumped when a file's bins are ready.
    let bins_tick = RwSignal::new(0u32);
    BINS_READY.with(|t| t.set(Some(bins_tick)));

    // The open file, or the open timeline's clips.
    let layout = Memo::new(move |_| {
        let tl = state.timeline.active().get();
        let idx = state.library.current_index().get();
        // A file's lowest bat frequency comes from its .batm or the setting.
        let _setting = state.lowest_bat_hz_setting();
        state.annotations.store().track();
        state.library.files().with(|files| {
            let clip = |file_index: usize, offset: f64, duration: f64, row: usize| {
                let f = files.get(file_index)?;
                let sr = f.audio.sample_rate.max(1);
                let len = f.audio.samples.len();
                let is_zc = f.audio.metadata.zc_data.is_some();
                let streamed = crate::audio::streaming_source::is_streaming(&*f.audio.source);
                Some(DotsClip {
                    file_index,
                    file_id: f.id,
                    sample_rate: sr,
                    len,
                    offset,
                    duration,
                    row,
                    max_freq: f.spectrogram.max_freq,
                    lowest_bat_hz: state.lowest_bat_hz_for(file_index),
                    is_zc,
                    known_secs: if streamed && !is_zc {
                        len as f64 / sr as f64
                    } else {
                        duration
                    },
                })
            };
            // Anabat ZC files have no per-sample time_resolution; fall back
            // to a sensible default so the viewport math doesn't divide by zero.
            let time_res = |f: &crate::state::LoadedFile| {
                let tr = f.spectrogram.time_resolution;
                if tr > 0.0 {
                    tr
                } else {
                    1e-4
                }
            };
            if let Some(tl) = tl.as_ref() {
                let primary = tl.primary_segment().and_then(|s| files.get(s.file_index))?;
                Some(DotsLayout {
                    clips: tl
                        .segments
                        .iter()
                        .filter_map(|s| {
                            clip(s.file_index, s.timeline_offset_secs, s.duration_secs, s.row)
                        })
                        .collect(),
                    row_count: tl.row_count.max(1),
                    time_res: time_res(primary),
                    file_max_freq: primary.spectrogram.max_freq,
                    duration: tl.total_duration_secs,
                    is_timeline: true,
                })
            } else {
                let i = idx?;
                let f = files.get(i)?;
                Some(DotsLayout {
                    clips: vec![clip(i, 0.0, f.audio.duration_secs, 0)?],
                    row_count: 1,
                    time_res: time_res(f),
                    file_max_freq: f.spectrogram.max_freq,
                    duration: f.audio.duration_secs,
                    is_timeline: false,
                })
            }
        })
    });

    let filter = Memo::new(move |_| ZcFilter::current(&state));

    // Ask for the bins of every clip that does not have them: the clips in
    // view first, then the rest in time order, so the chart can say where
    // the nearest dots are.
    Effect::new(move || {
        let Some(layout) = layout.get() else { return };
        let filter = filter.get();
        let scroll = state.view.scroll_offset().get();
        let zoom = state.view.zoom_level().get();
        let cw = state.viewmode.spectrogram_canvas_width().get();
        let visible_time = viewport::visible_time(cw, zoom, layout.time_res);
        let in_view =
            |c: &DotsClip| c.offset < scroll + visible_time && c.offset + c.duration > scroll;
        let mut order: Vec<&DotsClip> = layout.clips.iter().filter(|c| !c.is_zc).collect();
        order.sort_erased_by(|a, b| {
            in_view(b).cmp(&in_view(a)).then(
                a.offset
                    .partial_cmp(&b.offset)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        });
        let jobs: Vec<BinsJob> = order
            .into_iter()
            .map(|c| BinsJob {
                key: c.key(&filter),
                filter: filter.clone(),
                lowest_bat_hz: c.lowest_bat_hz,
            })
            .filter(|j| cached_bins(&j.key).is_none())
            .collect();
        if !jobs.is_empty() {
            request_bins(state, jobs);
        }
    });

    // Where the dots are in the whole file or timeline, for the line shown
    // when none are in view.
    let runs = Memo::new(move |_| {
        let layout = layout.get()?;
        let filter = filter.get();
        bins_tick.track();
        let (min_freq, max_freq) = dots_freq_range(
            state.view.min_display_freq().get(),
            state.view.max_display_freq().get(),
            layout.file_max_freq,
        );
        Some(
            state
                .library
                .files()
                .with_untracked(|files| dot_runs(&layout, &filter, files, min_freq, max_freq)),
        )
    });

    let empty = Memo::new(move |_| {
        if state.playback.is_playing().get() {
            return None;
        }
        let layout = layout.get()?;
        let runs = runs.get()?;
        let cw = state.viewmode.spectrogram_canvas_width().get();
        let zoom = state.view.zoom_level().get();
        let scroll = state.view.scroll_offset().get();
        let visible_time = viewport::visible_time(cw, zoom, layout.time_res);
        if visible_time <= 0.0 {
            return None;
        }
        let freq = dots_freq_range(
            state.view.min_display_freq().get(),
            state.view.max_display_freq().get(),
            layout.file_max_freq,
        );
        empty_line(&runs, scroll, scroll + visible_time, freq)
            .map(|line| (line, layout.is_timeline))
    });

    // Scroll so the dots at `t` are in view, just after the "play here"
    // mark (which would cover them if they were on it), with the zoom kept.
    let go_to = move |t: f64| {
        let Some(layout) = layout.get_untracked() else {
            return;
        };
        let cw = state.viewmode.spectrogram_canvas_width().get_untracked();
        let zoom = state.view.zoom_level().get_untracked();
        let visible_time = viewport::visible_time(cw, zoom, layout.time_res);
        let from_here_mode = state.playback.start_mode().get_untracked().uses_from_here();
        state.suspend_follow();
        state
            .view
            .scroll_offset()
            .set(viewport::clamp_scroll_for_mode(
                viewport::scroll_for_play_from_here(
                    t - visible_time * GO_TO_LEAD_FRACTION,
                    visible_time,
                ),
                layout.duration,
                visible_time,
                from_here_mode,
            ));
    };

    // BandFF handle hit-test (BandFF-only, no HET)
    let hit_test_band_ff_handles = move |mouse_y: f64,
                                         min_freq: f64,
                                         max_freq: f64,
                                         canvas_height: f64,
                                         threshold: f64|
          -> Option<SpectrogramHandle> {
        let band_ff_lo = state.filter.band_ff_freq_lo().get_untracked();
        let band_ff_hi = state.filter.band_ff_freq_hi().get_untracked();
        if band_ff_hi <= band_ff_lo {
            return None;
        }

        let mut candidates: Vec<(SpectrogramHandle, f64)> = Vec::new();
        let y_upper = spectrogram_renderer::freq_to_y(
            band_ff_hi.min(max_freq),
            min_freq,
            max_freq,
            canvas_height,
        );
        let y_lower = spectrogram_renderer::freq_to_y(
            band_ff_lo.max(min_freq),
            min_freq,
            max_freq,
            canvas_height,
        );
        let d_upper = (mouse_y - y_upper).abs();
        let d_lower = (mouse_y - y_lower).abs();
        if d_upper <= threshold {
            candidates.push((SpectrogramHandle::BandFfUpper, d_upper));
        }
        if d_lower <= threshold {
            candidates.push((SpectrogramHandle::BandFfLower, d_lower));
        }

        let mid_freq = (band_ff_lo + band_ff_hi) / 2.0;
        let y_mid = spectrogram_renderer::freq_to_y(
            mid_freq.clamp(min_freq, max_freq),
            min_freq,
            max_freq,
            canvas_height,
        );
        let d_mid = (mouse_y - y_mid).abs();
        if d_mid <= threshold {
            candidates.push((SpectrogramHandle::BandFfMiddle, d_mid));
        }

        if candidates.is_empty() {
            return None;
        }
        candidates
            .sort_erased_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        Some(candidates[0].0)
    };

    // Main render effect
    Effect::new(move || {
        let scroll = state.view.scroll_offset().get();
        let zoom = state.view.zoom_level().get();
        let selection = state.interaction.selection().get();
        let layout = layout.get();
        let filter = filter.get();
        bins_tick.track();
        let is_playing = state.playback.is_playing().get();
        let canvas_tool = state.interaction.canvas_tool().get();
        let display_min_freq = state.view.min_display_freq().get();
        let display_max_freq = state.view.max_display_freq().get();
        let band_ff_lo = state.filter.band_ff_freq_lo().get();
        let band_ff_hi = state.filter.band_ff_freq_hi().get();
        let axis_drag_start = state.interaction.axis_drag_start_freq().get();
        let axis_drag_current = state.interaction.axis_drag_current_freq().get();
        let spec_hover = state.interaction.spec_hover_handle().get();
        let spec_drag = state.interaction.spec_drag_handle().get();
        let mouse_freq = state.interaction.mouse_freq().get();
        let mouse_cx = state.interaction.mouse_canvas_x().get();
        // Re-read canvas dimensions when sidebar layout changes
        let _sidebar = state.panels.left_collapsed().get();
        let _sidebar_width = state.panels.left_width().get();
        let _rsidebar = state.panels.right_collapsed().get();
        let _rsidebar_width = state.panels.right_width().get();

        let Some(canvas_el) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas_el.as_ref();

        let rect = canvas.get_bounding_client_rect();
        let display_w = rect.width() as u32;
        let display_h = rect.height() as u32;
        if display_w == 0 || display_h == 0 {
            return;
        }
        if canvas.width() != display_w || canvas.height() != display_h {
            canvas.set_width(display_w);
            canvas.set_height(display_h);
        }
        if state.viewmode.spectrogram_canvas_width().get_untracked() != display_w as f64 {
            state
                .viewmode
                .spectrogram_canvas_width()
                .set(display_w as f64);
        }

        let ctx = canvas
            .get_context("2d")
            .unwrap()
            .unwrap()
            .dyn_into::<CanvasRenderingContext2d>()
            .unwrap();

        let cw = display_w as f64;
        let ch = display_h as f64;

        // Black outside the recordings: before the start, in the gaps of a
        // timeline and above a clip's own top frequency, as the spectrogram.
        ctx.set_fill_style_str("#000");
        ctx.fill_rect(0.0, 0.0, cw, ch);

        let Some(layout) = layout else {
            return;
        };
        let file_max_freq = layout.file_max_freq;

        // Display frequency range (respects zoom/focus)
        // The same range as the spectrogram and the frequency strip: up to
        // the file's Nyquist. (A 120 kHz floor here dated from when ZC files
        // had a silent placeholder; they are now synthesised at 384 kHz, and
        // a WAV's zero-crossing rate never passes its Nyquist.)
        let (min_freq, max_freq) =
            dots_freq_range(display_min_freq, display_max_freq, file_max_freq);
        if max_freq - min_freq <= 0.0 {
            return;
        }

        let visible_time = viewport::visible_time(cw, zoom, layout.time_res);
        if visible_time <= 0.0 {
            return;
        }
        let px_per_sec = cw / visible_time;
        // The same placement and rows as the spectrogram and the waveform.
        let frame = TimelineFrame {
            display_w: cw,
            display_h: ch,
            scroll,
            px_per_sec,
            row_count: layout.row_count,
        };

        // The frequencies of the horizontal grid lines, in kHz.
        let min_freq_khz = min_freq / 1000.0;
        let max_freq_khz = max_freq / 1000.0;
        let interval = grid_interval_khz(max_freq_khz - min_freq_khz);
        let first_grid = (min_freq_khz / interval).ceil() * interval;

        // Each clip's background and grid lines, up to the clip's own top
        // frequency.
        for clip in &layout.clips {
            let Some(r) = frame.clip_rect(clip.offset, clip.duration, clip.row) else {
                continue;
            };
            let top = if clip.max_freq < max_freq {
                spectrogram_renderer::freq_to_y(
                    clip.max_freq.max(min_freq),
                    min_freq,
                    max_freq,
                    r.row_h,
                )
            } else {
                0.0
            };
            ctx.set_fill_style_str("#0a0a0a");
            ctx.fill_rect(r.left, r.row_top + top, r.right - r.left, r.row_h - top);
            ctx.set_stroke_style_str("#222");
            ctx.set_line_width(1.0);
            let mut freq_khz = first_grid;
            while freq_khz < max_freq_khz {
                let y =
                    spectrogram_renderer::freq_to_y(freq_khz * 1000.0, min_freq, max_freq, r.row_h);
                if y >= top {
                    ctx.begin_path();
                    ctx.move_to(r.left, r.row_top + y);
                    ctx.line_to(r.right, r.row_top + y);
                    ctx.stroke();
                }
                freq_khz += interval;
            }
        }

        // Selection highlight
        if let Some(sel) = selection {
            let x0 = ((sel.time_start - scroll) * px_per_sec).max(0.0);
            let x1 = ((sel.time_end - scroll) * px_per_sec).min(cw);
            if x1 > x0 {
                ctx.set_fill_style_str("rgba(50, 120, 200, 0.2)");
                ctx.fill_rect(x0, 0.0, x1 - x0, ch);
            }
        }

        // Dot size scaling based on zoom
        let dot_spacing_px = ZC_BIN_DURATION * px_per_sec;
        let radius_armed = (dot_spacing_px * 0.4).clamp(0.7, 3.0);
        let radius_unarmed = (dot_spacing_px * 0.3).clamp(0.5, 2.5);
        // Brightness boost when dots are small: 0.0 at full size, 1.0 at minimum
        let small_t = (1.0 - (radius_armed - 0.7) / 2.3).clamp(0.0, 1.0);
        let armed_alpha = 0.9 + small_t * 0.1;
        let armed_g = (200.0 + small_t * 55.0) as u32;
        let armed_style = format!("rgba(100, {armed_g}, 100, {armed_alpha:.2})");
        let unarmed_alpha = 0.35 + small_t * 0.35;
        let unarmed_g = (130.0 + small_t * 50.0) as u32;
        let unarmed_style = format!("rgba(60, {unarmed_g}, 60, {unarmed_alpha:.2})");

        state.library.files().with_untracked(|files| {
            for clip in &layout.clips {
                let Some(r) = frame.clip_rect(clip.offset, clip.duration, clip.row) else {
                    continue;
                };
                // The clip's own seconds that are in view.
                let start_time = (r.left - r.start_x) / px_per_sec;
                let end_time = (r.right - r.start_x) / px_per_sec;
                let x_of = |t: f64| r.start_x + t * px_per_sec;
                let y_of = |f: f64| {
                    r.row_top + spectrogram_renderer::freq_to_y(f, min_freq, max_freq, r.row_h)
                };
                ctx.save();
                ctx.begin_path();
                ctx.rect(r.left, r.row_top, r.right - r.left, r.row_h);
                ctx.clip();

                // ── Native Anabat .zc dot rendering ────────────────────
                // Plot one dot per zero-crossing event from the parsed .zc
                // file. Frequencies of 0 (out-of-band periods) are skipped.
                // Dot size doesn't scale with zoom for ZC — each dot is a
                // single discrete event, not a rate bin. ON dots bright
                // green; OFF dots dim grey-green, so the user can see them
                // but they're visually deprioritised.
                if let Some(zc) = files
                    .get(clip.file_index)
                    .and_then(|f| f.audio.metadata.zc_data.as_ref())
                {
                    for (off, style, radius) in [
                        (false, "rgba(120, 220, 120, 0.95)", 1.5_f64),
                        (true, "rgba(80, 110, 80, 0.40)", 0.8_f64),
                    ] {
                        ctx.set_fill_style_str(style);
                        ctx.begin_path();
                        for (i, (&t, &f)) in zc.times_s.iter().zip(&zc.freqs_hz).enumerate() {
                            if zc.off_mask.get(i).copied().unwrap_or(false) != off {
                                continue;
                            }
                            if f <= 0.0 || t < start_time || t > end_time {
                                continue;
                            }
                            if f < min_freq || f > max_freq {
                                continue;
                            }
                            let (x, y) = (x_of(t), y_of(f));
                            ctx.move_to(x + radius, y);
                            let _ = ctx.arc(x, y, radius, 0.0, TAU);
                        }
                        ctx.fill();
                    }
                } else if let Some(bins) = bins_to_draw(&clip.key(&filter)) {
                    // Only iterate visible bins
                    let first_bin = ((start_time / ZC_BIN_DURATION) as usize).saturating_sub(1);
                    let last_bin = ((end_time / ZC_BIN_DURATION) as usize + 2).min(bins.len());
                    for (armed_pass, style, radius) in [
                        (true, armed_style.as_str(), radius_armed),
                        (false, unarmed_style.as_str(), radius_unarmed),
                    ] {
                        ctx.set_fill_style_str(style);
                        ctx.begin_path();
                        for (bin_idx, &(rate_hz, armed)) in
                            bins.iter().enumerate().take(last_bin).skip(first_bin)
                        {
                            if rate_hz <= 0.0 || armed != armed_pass {
                                continue;
                            }
                            if rate_hz < min_freq || rate_hz > max_freq {
                                continue;
                            }
                            let (x, y) = (x_of(bin_idx as f64 * ZC_BIN_DURATION), y_of(rate_hz));
                            ctx.move_to(x + radius, y);
                            let _ = ctx.arc(x, y, radius, 0.0, TAU);
                        }
                        ctx.fill();
                    }
                }
                ctx.restore();
            }
        });

        // A timeline's gaps, missing channel files and row lines, drawn as
        // the spectrogram draws them.
        if layout.is_timeline {
            state.timeline.active().with_untracked(|tl| {
                if let Some(tl) = tl.as_ref() {
                    spectrogram_timeline::draw_gaps(&ctx, tl, &frame);
                    spectrogram_timeline::draw_missing(&ctx, tl, &frame);
                }
            });
            spectrogram_timeline::draw_row_lines(&ctx, &frame);
        }

        // Draw "play here" marker when not playing
        if state.playback.start_mode().get().uses_from_here()
            && !is_playing
            && canvas_tool == CanvasTool::Hand
        {
            let here_x = cw * viewport::PLAY_FROM_HERE_FRACTION;
            let here_time = viewport::play_from_here_time(scroll, visible_time);
            state.playback.from_here_time().set(here_time);
            ctx.set_stroke_style_str("rgba(100, 160, 255, 0.35)");
            ctx.set_line_width(1.5);
            let _ = ctx.set_line_dash(&js_sys::Array::of2(
                &wasm_bindgen::JsValue::from_f64(4.0),
                &wasm_bindgen::JsValue::from_f64(3.0),
            ));
            ctx.begin_path();
            ctx.move_to(here_x, 0.0);
            ctx.line_to(here_x, ch);
            ctx.stroke();
            let _ = ctx.set_line_dash(&js_sys::Array::new());
        }

        // The overlays below are placed by frequency. A timeline whose clips
        // are on several rows gets them once per row: each row has the whole
        // frequency range, as in the spectrogram.
        let in_label = mouse_freq.is_some() && mouse_cx < LABEL_AREA_WIDTH;
        for row in 0..layout.row_count {
            let (row_top, row_h) = crate::timeline::row_rect(row, layout.row_count, ch);
            ctx.save();
            ctx.begin_path();
            ctx.rect(0.0, row_top, cw, row_h);
            ctx.clip();
            let _ = ctx.translate(0.0, row_top);

            // BandFF overlay (dimming outside BandFF range + amber handles)
            if band_ff_hi > band_ff_lo {
                spectrogram_renderer::draw_band_ff_overlay(
                    &ctx,
                    band_ff_lo,
                    band_ff_hi,
                    min_freq,
                    max_freq,
                    row_h,
                    cw,
                    spec_hover,
                    spec_drag,
                    state.status.is_mobile().get_untracked(),
                    state.interaction.active_focus().get_untracked()
                        == Some(crate::state::ActiveFocus::FrequencyFocus),
                    state.interaction.pointer_is_down().get_untracked(),
                    state.interaction.mouse_freq().get_untracked(),
                );
            }

            // ── Hover readout at the left edge ─────────────────────────
            // No numbers at rest: the frequency strip beside the chart gives
            // the scale, at the same heights. With the pointer over the left
            // edge the labels show with their unit and the ZC playback
            // frequency, as the spectrogram's left edge does.
            if in_label {
                let shift_mode = FreqShiftMode::Divide(state.transform.zc_factor().get());
                let (adl, adh) = match (axis_drag_start, axis_drag_current) {
                    (Some(a), Some(b)) => (Some(a.min(b)), Some(a.max(b))),
                    _ => (None, None),
                };
                let band_ff_drag_active = matches!(
                    spec_drag,
                    Some(SpectrogramHandle::BandFfUpper)
                        | Some(SpectrogramHandle::BandFfLower)
                        | Some(SpectrogramHandle::BandFfMiddle)
                );
                let marker_state = FreqMarkerState {
                    mouse_freq,
                    mouse_in_label_area: in_label,
                    label_hover_opacity: 1.0,
                    file_max_freq,
                    axis_drag_lo: adl,
                    axis_drag_hi: adh,
                    band_ff_drag_active,
                    band_ff_lo,
                    band_ff_hi,
                    band_ff_handles_active: spec_hover.is_some() || spec_drag.is_some(),
                    shield_style: state.viewmode.shield_style().get_untracked(),
                    // The ZC chart's axis is always in its divided playback mode.
                    tuned_hz: None,
                    heard_caption: None,
                };
                spectrogram_renderer::draw_freq_markers(
                    &ctx,
                    min_freq,
                    max_freq,
                    row_h,
                    cw,
                    shift_mode,
                    &marker_state,
                    0.0, // no HET in ZC view
                    false,
                );
            }
            ctx.restore();
        }
    });

    // Auto-scroll to follow playhead during playback (with suspension support)
    Effect::new(move || {
        let playhead = state.playback.playhead_time().get();
        let is_playing = state.playback.is_playing().get();
        let follow = state.view.follow_cursor().get();
        let suspended = state.view.follow_suspended().get_untracked();

        if !follow {
            return;
        }
        if !is_playing {
            if suspended {
                state.view.follow_suspended().set(false);
                state.view.follow_visible_since().set(None);
            }
            return;
        }

        let Some(canvas_el) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
        let display_w = canvas.width() as f64;
        if display_w == 0.0 {
            return;
        }

        let Some(layout) = layout.get_untracked() else {
            return;
        };
        let (time_res, duration) = (layout.time_res, layout.duration);
        let zoom = state.view.zoom_level().get_untracked();
        let scroll = state.view.scroll_offset().get_untracked();
        let from_here_mode = state.playback.start_mode().get_untracked().uses_from_here();

        let visible_time = viewport::visible_time(display_w, zoom, time_res);
        let playhead_rel = playhead - scroll;

        if suspended {
            let playhead_visible = playhead_rel >= 0.0 && playhead_rel <= visible_time;
            if playhead_visible {
                let resume = match state.view.follow_visible_since().get_untracked() {
                    Some(since) => js_sys::Date::now() - since >= 200.0,
                    None => true,
                };
                if resume {
                    state.view.follow_suspended().set(false);
                    state.view.follow_visible_since().set(None);
                }
            }
            return;
        }

        if visible_time < viewport::FOLLOW_EXACT_THRESHOLD_SECS
            || playhead_rel > visible_time * viewport::FOLLOW_CURSOR_EDGE_FRACTION
            || playhead_rel < 0.0
        {
            let target_scroll = playhead - visible_time * viewport::FOLLOW_CURSOR_FRACTION;
            state
                .view
                .scroll_offset()
                .set(viewport::clamp_scroll_for_mode(
                    target_scroll,
                    duration,
                    visible_time,
                    from_here_mode,
                ));
        }
    });

    // Helper: get display freq range from canvas + state (untracked)
    let get_freq_range = move || -> (f64, f64) {
        let file_max = layout.get_untracked().map_or(96_000.0, |l| l.file_max_freq);
        dots_freq_range(
            state.view.min_display_freq().get_untracked(),
            state.view.max_display_freq().get_untracked(),
            file_max,
        )
    };
    let file_max_freq = move || layout.get_untracked().map_or(96_000.0, |l| l.file_max_freq);

    // Helper: a pointer position as (px_x, px_y, row height, freq). On a
    // timeline with several rows, px_y is measured from the top of the
    // pointer's row, as the spectrogram measures it.
    let client_to_xf = move |client_x: f64, client_y: f64| -> Option<(f64, f64, f64, f64)> {
        let canvas_el = canvas_ref.get()?;
        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
        let rect = canvas.get_bounding_client_rect();
        let px_x = client_x - rect.left();
        let ch = canvas.height() as f64;
        if ch <= 0.0 {
            return None;
        }
        let (px_y, row_h) = crate::canvas::coord::y_in_row(&state, client_y - rect.top(), ch);
        let (min_freq, max_freq) = get_freq_range();
        let freq = spectrogram_renderer::y_to_freq(px_y, min_freq, max_freq, row_h);
        Some((px_x, px_y, row_h, freq))
    };

    let on_wheel = move |ev: web_sys::WheelEvent| {
        ev.prevent_default();
        if ev.ctrl_key() {
            let delta = if ev.delta_y() > 0.0 { 0.9 } else { 1.1 };
            state
                .view
                .zoom_level()
                .update(|z| *z = (*z * delta).clamp(0.02, 100.0));
        } else {
            let raw_delta = ev.delta_y() + ev.delta_x();
            let Some(layout) = layout.get_untracked() else {
                return;
            };
            let zoom = state.view.zoom_level().get_untracked();
            let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
            let visible_time = viewport::visible_time(canvas_w, zoom, layout.time_res);
            let delta =
                raw_delta.signum() * visible_time * 0.1 * (raw_delta.abs() / 100.0).min(3.0);
            let from_here_mode = state.playback.start_mode().get_untracked().uses_from_here();
            state.suspend_follow();
            state.view.scroll_offset().update(|s| {
                *s = viewport::clamp_scroll_for_mode(
                    *s + delta,
                    layout.duration,
                    visible_time,
                    from_here_mode,
                )
            });
        }
    };

    let on_mousedown = move |ev: MouseEvent| {
        if ev.button() != 0 {
            return;
        }
        if state.status.viewport_zoomed().get_untracked() {
            return;
        }

        // BandFF handle drag takes priority over everything
        if let Some(handle) = state.interaction.spec_hover_handle().get_untracked() {
            state.interaction.spec_drag_handle().set(Some(handle));
            state.interaction.is_dragging().set(true);
            ev.prevent_default();
            return;
        }

        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        if state.playback.is_playing().get_untracked() {
            let t = state.playback.playhead_time().get_untracked();
            state
                .viewmode
                .bookmarks()
                .update(|bm| bm.push(crate::state::Bookmark { time: t }));
            return;
        }
        state.interaction.is_dragging().set(true);
        hand_drag_start.set((
            ev.client_x() as f64,
            state.view.scroll_offset().get_untracked(),
        ));
    };

    let on_mousemove = move |ev: MouseEvent| {
        if let Some((px_x, px_y, row_h, freq)) =
            client_to_xf(ev.client_x() as f64, ev.client_y() as f64)
        {
            // Always track mouse position for frequency display
            state.interaction.mouse_freq().set(Some(freq));
            state.interaction.mouse_canvas_x().set(px_x);
            let in_label_area = px_x < LABEL_AREA_WIDTH;
            state.interaction.mouse_in_label_area().set(in_label_area);
            state
                .interaction
                .label_hover_opacity()
                .set(if in_label_area { 1.0 } else { 0.0 });

            if state.interaction.is_dragging().get_untracked() {
                // BandFF handle drag takes highest priority
                if let Some(handle) = state.interaction.spec_drag_handle().get_untracked() {
                    // No HET handles in ZC view, so only band handles move.
                    apply_band_handle_drag(state, handle, freq, file_max_freq());
                    return;
                }

                // Hand panning
                if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
                    return;
                }
                apply_hand_pan(
                    state,
                    ev.client_x() as f64,
                    &canvas_ref,
                    hand_drag_start.get_untracked(),
                );
            } else {
                // Not dragging: BandFF handle hover detection, except over
                // the left edge, where hovering shows the frequency labels.
                if !in_label_area {
                    let (min_freq, max_freq) = get_freq_range();
                    let handle = hit_test_band_ff_handles(px_y, min_freq, max_freq, row_h, 8.0);
                    state.interaction.spec_hover_handle().set(handle);
                } else {
                    state.interaction.spec_hover_handle().set(None);
                }
            }
        }
    };

    let on_mouseup = move |_ev: MouseEvent| {
        // End BandFF handle drag
        if state
            .interaction
            .spec_drag_handle()
            .get_untracked()
            .is_some()
        {
            state.interaction.spec_drag_handle().set(None);
            state.interaction.is_dragging().set(false);
            return;
        }
        state.interaction.is_dragging().set(false);
    };

    let on_mouseleave = move |_ev: MouseEvent| {
        state.interaction.mouse_freq().set(None);
        state.interaction.mouse_in_label_area().set(false);
        state.interaction.label_hover_opacity().set(0.0);
        state.interaction.spec_hover_handle().set(None);
        state.interaction.spec_drag_handle().set(None);
        if state
            .interaction
            .axis_drag_start_freq()
            .get_untracked()
            .is_some()
        {
            state.interaction.axis_drag_start_freq().set(None);
            state.interaction.axis_drag_current_freq().set(None);
        }
        state.interaction.is_dragging().set(false);
    };

    // Touch event handlers (mobile)
    let on_touchstart = move |ev: web_sys::TouchEvent| {
        if state.status.viewport_zoomed().get_untracked() {
            return;
        }
        let touches = ev.touches();
        let n = touches.length();

        if n == 2 {
            ev.prevent_default();
            use crate::components::pinch::{two_finger_geometry, PinchState};
            if let Some((mid_x, dist)) = two_finger_geometry(&touches) {
                let (time_res, duration) = layout
                    .get_untracked()
                    .map_or((1.0, f64::MAX), |l| (l.time_res, l.duration));
                pinch_state.set(Some(PinchState::horizontal(
                    dist,
                    state.view.zoom_level().get_untracked(),
                    state.view.scroll_offset().get_untracked(),
                    mid_x,
                    time_res,
                    duration,
                    state.playback.start_mode().get_untracked().uses_from_here(),
                )));
            }
            state.interaction.is_dragging().set(false);
            return;
        }

        if n != 1 {
            return;
        }
        pinch_state.set(None);

        let touch = touches.get(0).unwrap();

        // BandFF handle drag via touch (wider threshold)
        if let Some((_px_x, px_y, row_h, _freq)) =
            client_to_xf(touch.client_x() as f64, touch.client_y() as f64)
        {
            let (min_freq, max_freq) = get_freq_range();
            if let Some(handle) = hit_test_band_ff_handles(px_y, min_freq, max_freq, row_h, 16.0) {
                state.interaction.spec_drag_handle().set(Some(handle));
                state.interaction.is_dragging().set(true);
                ev.prevent_default();
                return;
            }
        }

        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        if state.playback.is_playing().get_untracked() {
            let t = state.playback.playhead_time().get_untracked();
            state
                .viewmode
                .bookmarks()
                .update(|bm| bm.push(crate::state::Bookmark { time: t }));
            return;
        }
        ev.prevent_default();
        state.interaction.is_dragging().set(true);
        hand_drag_start.set((
            touch.client_x() as f64,
            state.view.scroll_offset().get_untracked(),
        ));
    };

    let on_touchmove = move |ev: web_sys::TouchEvent| {
        if state.status.viewport_zoomed().get_untracked() {
            return;
        }
        let touches = ev.touches();
        let n = touches.length();

        if n == 2 {
            if let Some(ps) = pinch_state.get_untracked() {
                ev.prevent_default();
                use crate::components::pinch::{apply_pinch, two_finger_geometry};
                if let Some((mid_x, dist)) = two_finger_geometry(&touches) {
                    let Some(canvas_el) = canvas_ref.get() else {
                        return;
                    };
                    let canvas: &HtmlCanvasElement = canvas_el.as_ref();
                    let rect = canvas.get_bounding_client_rect();
                    let cw = canvas.width() as f64;
                    let (new_zoom, new_scroll) = apply_pinch(&ps, dist, mid_x, rect.left(), cw);
                    state.suspend_follow();
                    state.view.zoom_level().set(new_zoom);
                    state.view.scroll_offset().set(new_scroll);
                }
            }
            return;
        }

        if n != 1 {
            return;
        }
        let touch = touches.get(0).unwrap();

        // BandFF handle drag via touch
        if let Some(handle) = state.interaction.spec_drag_handle().get_untracked() {
            if let Some((_px_x, _px_y, _row_h, freq_at_touch)) =
                client_to_xf(touch.client_x() as f64, touch.client_y() as f64)
            {
                apply_band_handle_drag(state, handle, freq_at_touch, file_max_freq());
            }
            ev.prevent_default();
            return;
        }

        if !state.interaction.is_dragging().get_untracked() {
            return;
        }
        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        ev.prevent_default();
        apply_hand_pan(
            state,
            touch.client_x() as f64,
            &canvas_ref,
            hand_drag_start.get_untracked(),
        );
    };

    let on_touchend = move |_ev: web_sys::TouchEvent| {
        let remaining = _ev.touches().length();
        if remaining < 2 {
            pinch_state.set(None);
        }
        // End BandFF handle drag
        if state
            .interaction
            .spec_drag_handle()
            .get_untracked()
            .is_some()
        {
            state.interaction.spec_drag_handle().set(None);
            state.interaction.is_dragging().set(false);
            return;
        }
        if remaining == 1 {
            if let Some(touch) = _ev.touches().get(0) {
                hand_drag_start.set((
                    touch.client_x() as f64,
                    state.view.scroll_offset().get_untracked(),
                ));
                if state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand {
                    state.interaction.is_dragging().set(true);
                }
            }
            return;
        }
        if remaining == 0 {
            state.interaction.is_dragging().set(false);
        }
    };

    // The line in the middle of a chart with no dots in view. The button is
    // the action: it scrolls to the dots and keeps the zoom, so Spec, Wave
    // and Dots still show the same stretch when the view is switched.
    let empty_view = move || {
        let (line, is_timeline) = empty.get()?;
        let at = |t: f64| crate::format_time::format_time_display(t.max(0.0), 1);
        let (text, button): (String, Option<(String, Box<dyn Fn() + Send + Sync>)>) = match line {
            EmptyLine::Later { first, at: t } => (
                "No dots in view.".into(),
                Some((
                    format!(
                        "Go to the {} dots at {}",
                        if first { "first" } else { "next" },
                        at(t)
                    ),
                    Box::new(move || go_to(t)),
                )),
            ),
            EmptyLine::Earlier { at: t } => (
                "No dots in view.".into(),
                Some((
                    format!("Go back to the last dots at {}", at(t)),
                    Box::new(move || go_to(t)),
                )),
            ),
            EmptyLine::NoDots => (
                if is_timeline {
                    "No dots anywhere on this timeline.".into()
                } else {
                    "No dots anywhere in this recording.".into()
                },
                None,
            ),
            EmptyLine::OutsideRange { lo, hi } => (
                format!(
                    "All dots are outside {}.",
                    crate::format_units::khz_range(lo.round() as i64, hi.round() as i64, 1)
                ),
                Some((
                    "Show all frequencies".into(),
                    Box::new(move || {
                        crate::components::spectrogram_events::reset_freq_axis_view(state)
                    }),
                )),
            ),
        };
        Some(view! {
            <div class="dots-empty">
                <p class="dots-empty-line">
                    {text}
                    {button.map(|(label, act)| view! {
                        " "
                        <button class="dots-empty-btn" on:click=move |_| act()>{label}</button>
                    })}
                </p>
            </div>
        })
    };

    view! {
        <div class="waveform-container"
            style=move || {
                // When viewport is pinch-zoomed, allow native pinch so user can zoom back out
                let ta = if state.status.viewport_zoomed().get() { "pinch-zoom" } else { "none" };
                // Handle hover: show resize cursor only when over the drag zone
                if state.interaction.spec_drag_handle().get().is_some() {
                    return format!("cursor: ns-resize; touch-action: {ta};");
                }
                if let Some(handle) = state.interaction.spec_hover_handle().get() {
                    let is_ff = matches!(handle, SpectrogramHandle::BandFfUpper | SpectrogramHandle::BandFfLower | SpectrogramHandle::BandFfMiddle);
                    if !is_ff || crate::canvas::hit_test::is_in_band_ff_drag_zone(
                        state.interaction.mouse_canvas_x().get(),
                        state.viewmode.spectrogram_canvas_width().get(),
                    ) {
                        return format!("cursor: ns-resize; touch-action: {ta};");
                    }
                }
                match state.interaction.canvas_tool().get() {
                    CanvasTool::Hand => if state.interaction.is_dragging().get() {
                        format!("cursor: grabbing; touch-action: {ta};")
                    } else {
                        format!("cursor: grab; touch-action: {ta};")
                    },
                    CanvasTool::Selection => format!("cursor: crosshair; touch-action: {ta};"),
                }
            }
        >
            <div class="chart-row">
            <BandGutter/>
            <div class="chart-stage">
                <canvas
                    node_ref=canvas_ref
                    style:pointer-events=move || if state.status.viewport_zoomed().get() { "none" } else { "auto" }
                    on:wheel=on_wheel
                    on:mousedown=on_mousedown
                    on:mousemove=on_mousemove
                    on:mouseup=on_mouseup
                    on:mouseleave=on_mouseleave
                    on:touchstart=on_touchstart
                    on:touchmove=on_touchmove
                    on:touchend=on_touchend
                />
                {empty_view}
                <crate::components::timeline_rows::TimelineRowLabels/>
                <Playhead/>
            </div>
            </div>
            <div class="view-bottom-row">
                <div class="view-bottom-corner"></div>
                <TimeGutter/>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(runs: &[(f64, f64)], known_until: Option<f64>, any_outside: bool) -> DotRuns {
        DotRuns {
            runs: runs.to_vec(),
            any_outside,
            known_until,
        }
    }
    const FREQ: (f64, f64) = (0.0, 96_000.0);

    #[test]
    fn dots_in_view_need_no_line() {
        let r = runs(&[(2.3, 2.5)], None, false);
        assert_eq!(empty_line(&r, 2.0, 3.0, FREQ), None);
        assert_eq!(empty_line(&r, 2.4, 3.0, FREQ), None);
    }

    #[test]
    fn an_empty_start_points_to_the_first_dots() {
        let r = runs(&[(2.3, 2.5), (4.0, 4.1)], None, false);
        assert_eq!(
            empty_line(&r, 0.0, 1.5, FREQ),
            Some(EmptyLine::Later {
                first: true,
                at: 2.3
            })
        );
        assert_eq!(
            empty_line(&r, 2.6, 3.5, FREQ),
            Some(EmptyLine::Later {
                first: false,
                at: 4.0
            })
        );
        assert_eq!(
            empty_line(&r, 5.0, 6.0, FREQ),
            Some(EmptyLine::Earlier { at: 4.0 })
        );
    }

    #[test]
    fn nothing_is_claimed_where_the_dots_are_not_known() {
        // A clip not computed yet starts at 1 s.
        let r = runs(&[], Some(1.0), false);
        assert_eq!(empty_line(&r, 0.0, 0.5, FREQ), None);
        // Dots known before the unknown part are offered.
        let r = runs(&[(0.8, 0.9)], Some(1.0), false);
        assert_eq!(
            empty_line(&r, 0.0, 0.5, FREQ),
            Some(EmptyLine::Later {
                first: true,
                at: 0.8
            })
        );
        // The view runs into the unknown part.
        assert_eq!(empty_line(&r, 0.95, 1.5, FREQ), None);
    }

    #[test]
    fn no_dots_or_dots_outside_the_range() {
        assert_eq!(
            empty_line(&runs(&[], None, false), 0.0, 1.0, FREQ),
            Some(EmptyLine::NoDots)
        );
        assert_eq!(
            empty_line(&runs(&[], None, true), 0.0, 1.0, (30_000.0, 60_000.0)),
            Some(EmptyLine::OutsideRange {
                lo: 30_000.0,
                hi: 60_000.0
            })
        );
    }
}
