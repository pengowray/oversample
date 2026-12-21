use crate::audio::source::{AudioSource, ChannelView};
use crate::audio::streaming_source::is_streaming;
use crate::canvas::waveform_renderer;
use crate::components::gutter::{BandGutter, TimeGutter};
use crate::components::playhead::Playhead;
use crate::components::shift_extend::{self, SelectionExtend};
use crate::dsp::filters::{apply_eq_filter, apply_eq_filter_fast, split_three_bands_fft};
use crate::dsp::zc_divide::zc_rate_per_bin;
use crate::state::store_fields::*;
use crate::state::{AppState, CanvasTool, FilterQuality, PlaybackMode, WaveformView};
use crate::viewport;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

const ZC_BIN_DURATION: f64 = crate::canvas::wave_cells::ZC_BIN_SECS;

/// Longest in-memory file, in samples, whose band split (Band wave with HFR,
/// Triple) is made for the whole file in one go: about 0.4 s of work. For a
/// longer one the part in view is split in slices, as for a streamed file. The
/// whole split of a 340 s file at 384 kHz froze the page for 13 s and then
/// ran out of memory.
const WHOLE_SPLIT_MAX: usize = 1 << 22;

/// Length of the Stacked bands animation between per-lane and shared scale,
/// in ms: long enough to follow a lane changing size, short enough that the
/// switch still feels immediate.
const LANE_ANIM_MS: f64 = 300.0;

/// Whether the system asks for reduced motion (`prefers-reduced-motion`).
fn prefers_reduced_motion() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Ok(match_media) = js_sys::Reflect::get(&window, &"matchMedia".into()) else {
        return false;
    };
    let Some(match_media) = match_media.dyn_ref::<js_sys::Function>() else {
        return false;
    };
    match_media
        .call1(&window, &"(prefers-reduced-motion: reduce)".into())
        .ok()
        .and_then(|mql| js_sys::Reflect::get(&mql, &"matches".into()).ok())
        .and_then(|m| m.as_bool())
        .unwrap_or(false)
}

/// Waits for the browser's next animation frame.
async fn next_animation_frame() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.request_animation_frame(&resolve);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// What the Wave view shows of a streamed file.
struct StreamedMode {
    /// ZC playback: the zero-crossing chart, with the EQ, the lowest bat
    /// frequency and the top of the chart in kHz.
    zc: Option<(crate::components::zc_chart::ZcFilter, f32, f64)>,
    view: WaveformView,
    /// Left and right overlaid (Simple mode, two channels).
    overlay_lr: bool,
    hfr_on: bool,
    /// The band of Band wave and Triple, in Hz.
    band: (f64, f64),
    /// Triple's lanes for `band`.
    lanes: Vec<waveform_renderer::TripleLane>,
    cv: ChannelView,
    /// Stacked bands: the gain over each lane's own scale, and how far the
    /// lanes are scaled each on its own.
    lane_gain: f64,
    per_lane: f64,
}

/// Draw the Wave view of a streamed file from what has been read of it.
fn draw_streamed(
    ctx: &CanvasRenderingContext2d,
    canvas: &HtmlCanvasElement,
    s: &crate::canvas::wave_streamed::Streamed,
    v: &crate::canvas::wave_cells::WaveView,
    m: StreamedMode,
) {
    use crate::canvas::wave_cells::{self, CellKey, CellKind, WaveView};
    use crate::canvas::wave_streamed as ws;
    if let Some((filter, lowest_bat_hz, max_freq_khz)) = m.zc {
        ws::draw_zc(ctx, s, v, m.cv, filter, lowest_bat_hz, max_freq_khz);
        return;
    }
    match m.view {
        WaveformView::Simple if m.overlay_lr => {
            let key = CellKey::new(s.source, s.sample_rate, CellKind::LeftRight);
            wave_cells::request(s.source, &key, s.vis.0, s.vis.1, s.spp, s.tick);
            if !wave_cells::draw_left_right(ctx, &key, v) {
                ws::draw_nothing_read(ctx, s, v, "left-right");
            }
        }
        WaveformView::Simple => ws::draw_wave(ctx, s, v, m.cv, waveform_renderer::WAVEFORM_GREEN),
        WaveformView::Frequency if !m.hfr_on => {
            ws::draw_wave(ctx, s, v, m.cv, waveform_renderer::WAVEFORM_BLUE)
        }
        WaveformView::Frequency => ws::draw_split(ctx, s, v, m.cv, m.band, None),
        WaveformView::Triple => ws::draw_split(ctx, s, v, m.cv, m.band, Some(&m.lanes)),
        WaveformView::Lanes => {
            let edges = crate::dsp::band_lanes::band_lane_edges(s.sample_rate as f64 / 2.0);
            let key = CellKey::new(
                s.source,
                s.sample_rate,
                CellKind::Lanes { edges, view: m.cv },
            );
            wave_cells::request(s.source, &key, s.vis.0, s.vis.1, s.spp, s.tick);
            let lane_view = WaveView {
                gain_db: m.lane_gain,
                ..v.clone()
            };
            let boosts = wave_cells::draw_lanes(ctx, &key, &lane_view, m.per_lane);
            let _ = canvas.set_attribute("data-lane-db", &boosts.join(","));
        }
    }
}

/// The whole file's samples of `cv` when they are in one buffer: the mono mix,
/// or `view_buffer`, which files with more than 2 channels have for every view
/// (`AudioSource::view_buffer`). `cv` is as `shown_view` gives it.
fn whole_buffer<'a>(
    source: &'a dyn AudioSource,
    cv: ChannelView,
    view_buffer: Option<&'a Vec<f32>>,
) -> Option<&'a [f32]> {
    match (view_buffer, cv) {
        (Some(buffer), _) => Some(buffer),
        (None, ChannelView::MonoMix) => source.as_contiguous(),
        (None, _) => None,
    }
}

/// The waveform: the Wave view, or with `pane` the canvas alone, for the pane
/// under the spectrogram (`wave_below`). The spectrogram around the pane has
/// the kHz strip, the time axis and the zoom corner for both, writes the
/// shared canvas width, and scrolls to follow the playhead.
#[component]
pub fn Waveform(#[prop(optional)] pane: bool) -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let hand_drag_start = RwSignal::new((0.0f64, 0.0f64));
    let pinch_state: RwSignal<Option<crate::components::pinch::PinchState>> = RwSignal::new(None);
    let velocity_tracker = StoredValue::new(crate::components::inertia::VelocityTracker::new());
    let inertia_generation = StoredValue::new(0u32);

    // Cache ZC bins — recompute when the file, channel, or EQ settings change.
    let zc_bins = Memo::new(move |_| {
        let files = state.library.files().get();
        let idx = state.library.current_index().get();
        let filter_enabled = state.filter.enabled().get();
        let lowest_bat_hz = state.lowest_bat_hz();
        let cv = state.viewmode.channel_view().get();
        // Subscribe to EQ params so memo recomputes when they change
        let freq_low = state.filter.freq_low().get();
        let freq_high = state.filter.freq_high().get();
        let db_below = state.filter.db_below().get();
        let db_selected = state.filter.db_selected().get();
        let db_harmonics = state.filter.db_harmonics().get();
        let db_above = state.filter.db_above().get();
        let band_mode = state.filter.band_mode().get();
        let quality = state.filter.quality().get();

        // A streamed file's bins are worked out for the part in view
        // (canvas::wave_streamed), not here.
        let file = idx
            .and_then(|i| files.get(i).cloned())
            .filter(|f| !is_streaming(f.audio.source.as_ref()));
        file.map(|file| {
            let sr = file.audio.sample_rate;
            let ch_samples = file.audio.samples_of(cv);
            let samples = if filter_enabled {
                match quality {
                    FilterQuality::Fast => apply_eq_filter_fast(
                        &ch_samples,
                        sr,
                        freq_low,
                        freq_high,
                        db_below,
                        db_selected,
                        db_harmonics,
                        db_above,
                        band_mode,
                    ),
                    FilterQuality::Spectral => apply_eq_filter(
                        &ch_samples,
                        sr,
                        freq_low,
                        freq_high,
                        db_below,
                        db_selected,
                        db_harmonics,
                        db_above,
                        band_mode,
                    ),
                }
            } else {
                ch_samples.to_vec()
            };
            zc_rate_per_bin(&samples, sr, ZC_BIN_DURATION, filter_enabled, lowest_bat_hz)
        })
    });

    // Band-split samples for Frequency and Triple waveform views.
    // Returns (below, selected, above) bands using brick-wall FFT separation.
    //
    // The FFT runs over full-file samples — for multi-minute files this
    // takes tens of milliseconds, so running it on every `pointermove`
    // during a band-gutter drag makes the drag visibly laggy. While the
    // user is actively dragging, we return the last computed split
    // unchanged; a fresh split fires once when the drag ends.
    let band_split_cache: StoredValue<Option<(Vec<f32>, Vec<f32>, Vec<f32>)>> =
        StoredValue::new(None);
    // Identity of the last computed split's inputs. During live capture the
    // processing loop bumps file metadata via `files().update()` every ~50 ms,
    // which invalidates this Memo every tick — but the actual samples only change
    // on the adaptive snapshot (~1 Hz). Without this guard the O(N·log N) FFT
    // re-ran ~20×/s over identical data (and unbounded for a growing recording).
    let band_split_key: StoredValue<Option<(usize, usize, u64, u64, ChannelView)>> =
        StoredValue::new(None);
    // The band of Band wave and Triple: the band HFR plays once it is on
    // (`hfr_band`), which the HFR control shows dimmed while HFR is off. So
    // Triple splits the wave at the same band with HFR on or off, and turning
    // HFR on or off leaves it as it is.
    let split_band = Memo::new(move |_| {
        let wv = state.viewmode.waveform_view().get();
        if !matches!(wv, WaveformView::Frequency | WaveformView::Triple) {
            return None;
        }
        crate::components::hfr_switch::hfr_band(state).map(|r| (r.lo, r.hi))
    });
    let band_split = Memo::new(move |_| {
        let wv = state.viewmode.waveform_view().get();
        if matches!(wv, WaveformView::Simple | WaveformView::Lanes) {
            band_split_cache.set_value(None);
            band_split_key.set_value(None);
            return None;
        }
        // Early-return while dragging. This must happen BEFORE reading
        // focus_stack so the memo un-subscribes from it during the drag
        // and doesn't re-fire on every band-range tweak.
        if state.filter.band_ff_dragging().get() {
            return band_split_cache.get_value();
        }
        let files = state.library.files().get();
        let idx = state.library.current_index().get();
        let cv = state.viewmode.channel_view().get();
        let (freq_low, freq_high) = split_band.get().unwrap_or((0.0, 0.0));

        // Skip the FFT when nothing that affects it changed (samples buffer
        // identity + length + band range + channel). `samples` is swapped to a
        // fresh Arc on each snapshot, so its data pointer tracks real changes.
        let key = idx.and_then(|i| files.get(i)).map(|f| {
            (
                f.audio.samples.as_ptr() as usize,
                f.audio.samples.len(),
                freq_low.to_bits(),
                freq_high.to_bits(),
                cv,
            )
        });
        if key.is_some() && band_split_key.get_value() == key {
            if let Some(cached) = band_split_cache.get_value() {
                return Some(cached);
            }
        }

        // A streamed file's split is worked out for the part in view
        // (canvas::wave_streamed), not here.
        let file = idx
            .and_then(|i| files.get(i).cloned())
            .filter(|f| !is_streaming(f.audio.source.as_ref()));
        let result = file.map(|file| {
            let sr = file.audio.sample_rate;
            let ch_samples = file.audio.samples_of(cv);

            // Brick-wall band separation via overlap-add FFT. Cascaded IIR
            // lowpasses had poor passband flatness so content from the middle
            // band leaked heavily into the 'above' lane.
            split_three_bands_fft(&ch_samples, sr, freq_low, freq_high)
        });
        band_split_key.set_value(key);
        band_split_cache.set_value(result.clone());
        result
    });

    // Bumped by the Stacked bands / left-right cell tasks after each finished
    // slice, so the Effect below redraws as results come in.
    let cells_tick = RwSignal::new(0u32);
    // The band a streamed file's split was last drawn for: kept while the
    // band is dragged, as `band_split` keeps its split.
    let streamed_band: StoredValue<Option<(f64, f64)>> = StoredValue::new(None);
    // The timeline clip region last asked to load, so a clip of a streamed
    // file that is not loaded asks once, not on every draw.
    let clip_load: StoredValue<Option<(usize, u64, usize)>> = StoredValue::new(None);

    // How Stacked bands scales its lanes: 1.0 each lane on its own, 0.0 one
    // shared scale. Moves between the two over LANE_ANIM_MS when the setting
    // changes, so each lane is seen growing or shrinking to its new scale;
    // it changes only during that short animation.
    let lanes_per_lane = RwSignal::new(if state.viewmode.wave_lanes_shared().get_untracked() {
        0.0
    } else {
        1.0
    });
    let lanes_anim_gen = StoredValue::new(0u32);
    Effect::new(move |prev: Option<bool>| {
        let shared = state.viewmode.wave_lanes_shared().get();
        if prev.is_none() || prev == Some(shared) {
            return shared;
        }
        let target = if shared { 0.0 } else { 1.0 };
        lanes_anim_gen.update_value(|g| *g = g.wrapping_add(1));
        let anim_gen = lanes_anim_gen.get_value();
        let perf = web_sys::window().and_then(|w| w.performance());
        let animate = state.viewmode.waveform_view().get_untracked() == WaveformView::Lanes
            && !prefers_reduced_motion();
        let Some(perf) = perf.filter(|_| animate) else {
            lanes_per_lane.set(target);
            return shared;
        };
        let from = lanes_per_lane.get_untracked();
        let t0 = perf.now();
        leptos::task::spawn_local(async move {
            loop {
                next_animation_frame().await;
                if lanes_anim_gen.try_get_value() != Some(anim_gen) {
                    return;
                }
                let p = ((perf.now() - t0) / LANE_ANIM_MS).clamp(0.0, 1.0);
                // Ease-out (cubic): quick at first, settling into place.
                let eased = 1.0 - (1.0 - p).powi(3);
                lanes_per_lane.try_set(from + (target - from) * eased);
                if p >= 1.0 {
                    return;
                }
            }
        });
        shared
    });

    // Bumped when the canvas's box changes size (window, sidebars, the
    // divider over the pane), so the Effect below redraws.
    let size_tick = RwSignal::new(0u32);
    Effect::new(move |_| {
        let Some(canvas) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas.as_ref();
        let Some(parent) = canvas.parent_element() else {
            return;
        };
        let cb = wasm_bindgen::closure::Closure::<dyn Fn(js_sys::Array)>::new(move |_| {
            // None once the component is gone.
            if let Some(v) = size_tick.try_get_untracked() {
                size_tick.set(v.wrapping_add(1));
            }
        });
        if let Ok(observer) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
            observer.observe(&parent);
            // Keeps the observer alive as long as the element.
            let _ = js_sys::Reflect::set(
                &parent,
                &wasm_bindgen::JsValue::from_str("__waveform_obs"),
                &observer,
            );
        }
        cb.forget();
    });

    Effect::new(move || {
        size_tick.track();
        // Diagnostic: time the WHOLE Effect body, incl. the top signal reads and
        // band_split (which is above the canvas draw), recorded at the end.
        let _eperf = web_sys::window().and_then(|w| w.performance());
        let _et0 = _eperf.as_ref().map(|p| p.now());
        let scroll = state.view.scroll_offset().get();
        let zoom = state.view.zoom_level().get();
        let selection = state.interaction.selection().get();
        // Subscribe to file changes for reactivity, then get data without
        // re-subscribing (avoids redundant signal subscription in compute_auto_gain).
        state.library.files().track();
        let files = state.library.files().get_untracked();
        let timeline_on = state.timeline.active().with(|t| t.is_some()); // trigger redraw on timeline change
        let idx = state.library.current_index().get();
        // ZC playback turns the Wave view into the zero-crossing chart. The
        // pane keeps the waveform: the spectrogram above it has the frequencies.
        let mode = if pane {
            PlaybackMode::Normal
        } else {
            state.playback.mode().get()
        };
        let waveform_view = state.viewmode.waveform_view().get();
        let overlay_lr = state.viewmode.wave_overlay_lr().get();
        let hfr_on = state.viewmode.focus_stack().get().hfr_enabled();
        // Whether the wave is drawn split at the HFR band.
        let split_shown = mode != PlaybackMode::ZeroCrossing
            && (waveform_view == WaveformView::Triple
                || (waveform_view == WaveformView::Frequency && hfr_on));
        // A streamed file (not held in memory) draws from what has been read
        // of it (canvas::wave_streamed); a live recording never is one. The
        // split of a long file held in memory is drawn the same way, also of a
        // finished recording that is not saved yet (`is_recording`).
        let live = state.live_view_shown_tracked();
        let streamed = !timeline_on
            && idx.and_then(|i| files.get(i)).is_some_and(|f| {
                if is_streaming(f.audio.source.as_ref()) {
                    !(f.is_live_listen || f.is_recording)
                } else {
                    split_shown && !live && f.audio.samples.len() > WHOLE_SPLIT_MAX
                }
            });
        // Stacked bands, the left/right overlay and a streamed file draw from
        // cells filled by a task (canvas::wave_cells); redraw when it reports
        // progress. A timeline clip of a streamed file being loaded bumps it
        // too.
        let uses_cells = waveform_view == WaveformView::Lanes
            || (waveform_view == WaveformView::Simple && overlay_lr)
            || streamed;
        if uses_cells || timeline_on {
            cells_tick.track();
        }
        if !uses_cells {
            crate::canvas::wave_cells::clear();
        }
        // Read only in Stacked bands, so the scale animation redraws nothing
        // in other modes.
        let per_lane = if waveform_view == WaveformView::Lanes {
            lanes_per_lane.get()
        } else {
            1.0
        };
        let is_playing = state.playback.is_playing().get();
        let canvas_tool = state.interaction.canvas_tool().get();
        let cv = state.viewmode.channel_view().get();
        let _tile_ready = state.viewmode.tile_ready_signal().get();
        // During live capture, refresh every capture tick (not just on scroll)
        // so the waveform tracks the live ring smoothly instead of the ~1 Hz
        // source-snapshot cadence.
        let _live_cols = state.mic.live_data_cols().get();
        let wave_auto = state.gain.wave_view_auto().get();
        let gain_db = if wave_auto {
            state.compute_auto_gain_untracked()
        } else {
            state.gain.wave_view_db().get()
        };
        // Re-read canvas dimensions when sidebar layout changes
        let _sidebar = state.panels.left_collapsed().get();
        let _sidebar_width = state.panels.left_width().get();
        let _rsidebar = state.panels.right_collapsed().get();
        let _rsidebar_width = state.panels.right_width().get();
        let clean_view = state.viewmode.clean_view().get();
        // Only the band-split views actually consume the FFT split: Triple always,
        // and Frequency only when HFR routes audio through the band. Simple and
        // Frequency-without-HFR draw a single full-band wave, so reading band_split
        // there just burns a full-file split_three_bands_fft (O(N·log N)) every
        // recompute — a waveform-only cost the spectrogram never pays. Gate it.
        // Switching INTO a band view re-runs this Effect (it reads waveform_view +
        // hfr), which then subscribes to band_split, so reactivity is preserved.
        //
        // The pane shows the plain wave of live input in every mode. The band
        // split is made from a copy of the input that is up to 1 s old, so its
        // sounds would not be under the same sounds in the spectrogram.
        let live_pane = pane && live;
        let needs_band = !live_pane
            && (matches!(waveform_view, WaveformView::Triple)
                || (waveform_view == WaveformView::Frequency && hfr_on));
        let band_data = if needs_band && !streamed {
            band_split.get()
        } else {
            None
        };
        // The band of Band wave and Triple.
        let (band_freq_low, band_freq_high) = split_band.get().unwrap_or((0.0, 0.0));

        let Some(canvas_el) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
        if waveform_view != WaveformView::Lanes {
            let _ = canvas.remove_attribute("data-lane-db");
        }
        if waveform_view != WaveformView::Triple || timeline_on {
            let _ = canvas.remove_attribute("data-triple-lanes");
        }

        let rect = canvas.get_bounding_client_rect();
        let display_w = rect.width() as u32;
        let display_h = rect.height() as u32;
        if display_w == 0 || display_h == 0 {
            // Canvas not yet laid out (e.g. just remounted) — schedule
            // a retry on the next animation frame so the waveform draws
            // once the browser has computed layout.
            let state_retry = state;
            let cb = wasm_bindgen::closure::Closure::once(move || {
                state_retry
                    .viewmode
                    .tile_ready_signal()
                    .update(|n| *n = n.wrapping_add(1));
            });
            let _ = web_sys::window()
                .unwrap()
                .request_animation_frame(cb.as_ref().unchecked_ref());
            cb.forget();
            return;
        }
        if canvas.width() != display_w || canvas.height() != display_h {
            canvas.set_width(display_w);
            canvas.set_height(display_h);
        }
        // Guarded so a redraw doesn't churn canvas_width subscribers every frame.
        if !pane && state.viewmode.spectrogram_canvas_width().get_untracked() != display_w as f64 {
            state
                .viewmode
                .spectrogram_canvas_width()
                .set(display_w as f64);
        }

        // The time axis / selection lives in a sibling <TimeGutter/> strip
        // now, so the waveform paints into the full canvas height.
        let wave_h = display_h as f64;

        let ctx = canvas
            .get_context("2d")
            .unwrap()
            .unwrap()
            .dyn_into::<CanvasRenderingContext2d>()
            .unwrap();

        let timeline = state.timeline.active().get_untracked();

        if let Some(ref tl) = timeline {
            // ── Timeline mode: render waveform for each visible segment ──
            let primary_file = tl.primary_segment().and_then(|s| files.get(s.file_index));
            let time_res = primary_file
                .map(|f| f.spectrogram.time_resolution)
                .unwrap_or(1.0);
            let _total_duration = tl.total_duration_secs;
            let px_per_sec = zoom / time_res;
            let visible_time = (display_w as f64 / zoom) * time_res;
            let visible_start = scroll;
            let visible_end = scroll + visible_time;
            let sel_time = selection.map(|s| (s.time_start, s.time_end));

            // Clear canvas
            ctx.set_fill_style_str("#111");
            ctx.fill_rect(0.0, 0.0, display_w as f64, display_h as f64);

            for seg in tl.segments_in_range(visible_start, visible_end) {
                let seg_file = match files.get(seg.file_index) {
                    Some(f) => f,
                    None => continue,
                };
                let sr = seg_file.audio.sample_rate;
                // Canvas pixel range for this segment
                let seg_canvas_start = (seg.timeline_offset_secs - scroll) * px_per_sec;
                let seg_canvas_end =
                    ((seg.timeline_offset_secs + seg.duration_secs) - scroll) * px_per_sec;
                let clip_left = seg_canvas_start.max(0.0);
                let clip_right = seg_canvas_end.min(display_w as f64);
                if clip_left >= clip_right {
                    continue;
                }

                // File-local scroll offset
                let file_scroll = (scroll - seg.timeline_offset_secs).max(0.0);
                let vis_start_time = file_scroll;
                let vis_end_time = (file_scroll + visible_time).min(seg.duration_secs);

                let margin_samples = 64usize;
                let region_start =
                    ((vis_start_time * sr as f64) as usize).saturating_sub(margin_samples);
                let region_end = ((vis_end_time * sr as f64) as usize) + margin_samples;
                let region_len = region_end.saturating_sub(region_start);
                // A clip of a streamed file whose samples here are not loaded:
                // a plain read would give silence. Draw it as not read and
                // ask for the samples; `cells_tick` redraws when they are in.
                let source = &seg_file.audio.source;
                let len_in_file =
                    region_len.min((source.total_samples() as usize).saturating_sub(region_start));
                if is_streaming(source.as_ref())
                    && !crate::audio::streaming_source::region_ready(
                        source.as_ref(),
                        region_start as u64,
                        len_in_file,
                    )
                {
                    let (row_top, row_h) = crate::timeline::row_rect(seg.row, tl.row_count, wave_h);
                    waveform_renderer::draw_not_read(
                        &ctx,
                        clip_left,
                        row_top,
                        clip_right - clip_left,
                        row_h,
                    );
                    let want = (
                        std::sync::Arc::as_ptr(source) as *const u8 as usize,
                        region_start as u64,
                        len_in_file,
                    );
                    // A longer region would not stay in the file's chunk
                    // cache (128 MB), so it is only asked for when closer in.
                    const CLIP_LOAD_MAX: usize = 1 << 23;
                    if len_in_file <= CLIP_LOAD_MAX && clip_load.get_value() != Some(want) {
                        clip_load.set_value(Some(want));
                        let source = source.clone();
                        leptos::task::spawn_local(async move {
                            crate::audio::streaming_source::prefetch_streaming(
                                source.as_ref(),
                                want.1,
                                want.2,
                            )
                            .await;
                            cells_tick.try_update(|n| *n = n.wrapping_add(1));
                        });
                    }
                    continue;
                }
                // Borrow the visible window zero-copy for Stereo/MonoMix (mirrors the
                // single-file path) instead of read_region's per-frame Vec alloc.
                let cv = source.shown_view(cv);
                let view_buffer = source.view_buffer(cv);
                let waveform_buf: std::borrow::Cow<[f32]> =
                    match whole_buffer(source.as_ref(), cv, view_buffer.as_deref()) {
                        Some(all) => {
                            let end = (region_start + region_len).min(all.len());
                            std::borrow::Cow::Borrowed(if region_start < end {
                                &all[region_start..end]
                            } else {
                                &[]
                            })
                        }
                        None => std::borrow::Cow::Owned(seg_file.audio.source.read_region(
                            cv,
                            region_start as u64,
                            region_len,
                        )),
                    };

                // The row this clip is on: the same rows as the spectrogram.
                // Inside the loop `wave_h` is the row's height.
                let (row_top, wave_h) = crate::timeline::row_rect(seg.row, tl.row_count, wave_h);
                ctx.save();
                ctx.begin_path();
                ctx.rect(clip_left, row_top, clip_right - clip_left, wave_h);
                ctx.clip();
                ctx.translate(clip_left, row_top).unwrap_or(());

                waveform_renderer::draw_waveform(
                    &ctx,
                    &waveform_buf[..],
                    sr,
                    file_scroll,
                    zoom,
                    // The timeline's scale, not the clip's own: the two differ
                    // for a clip with another sample rate.
                    time_res,
                    clip_right - clip_left,
                    wave_h,
                    // The selection is in the timeline's seconds.
                    sel_time.map(|(a, b)| {
                        (a - seg.timeline_offset_secs, b - seg.timeline_offset_secs)
                    }),
                    gain_db,
                    seg.duration_secs,
                    region_start,
                    waveform_renderer::WAVEFORM_GREEN,
                );

                ctx.restore();
            }

            // Time labels moved to the sibling <TimeGutter/> strip.
        } else if let Some(file) = idx.and_then(|i| files.get(i)) {
            let sel_time = selection.map(|s| (s.time_start, s.time_end));
            let max_freq_khz = file.spectrogram.max_freq / 1000.0;
            let buf_duration = file.audio.duration_secs;
            let sr = file.audio.sample_rate;
            let cv = file.audio.source.shown_view(cv);

            // During live listening, scroll_offset is in waterfall time (grows
            // forever) but the sample buffer only holds the last ~10s.  Map scroll
            // into the buffer's coordinate space for sample access / waveform draw.
            let is_live = state.live_view_shown_tracked();
            let (buf_scroll, _wf_total_duration) = if is_live {
                let wf_total = crate::canvas::live_waterfall::total_time();
                let offset = (wf_total - buf_duration).max(0.0);
                ((scroll - offset).clamp(0.0, buf_duration), wf_total)
            } else {
                (scroll, buf_duration)
            };

            // Calculate visible sample range and read from source
            let visible_time =
                viewport::visible_time(display_w as f64, zoom, file.spectrogram.time_resolution);
            let (vis_start_time, vis_end_time) =
                viewport::data_window(buf_scroll, visible_time, buf_duration).unwrap_or((0.0, 0.0));
            // Add a small margin for edge rendering
            let margin_samples = 64usize;
            let region_start =
                ((vis_start_time * sr as f64) as usize).saturating_sub(margin_samples);
            let region_end = ((vis_end_time * sr as f64) as usize) + margin_samples;
            let region_len = region_end.saturating_sub(region_start);
            // Borrow the visible window straight from the contiguous sample
            // buffer instead of allocating + copying it every scroll frame —
            // `read_region` always allocates a fresh Vec. See `whole_buffer`
            // for the views that have a buffer. The other views of a stereo
            // file and streaming sources still go through read_region.
            let _rp = web_sys::window().and_then(|w| w.performance());
            let _rt0 = _rp.as_ref().map(|p| p.now());
            let view_buffer = file.audio.source.view_buffer(cv);
            let whole = whole_buffer(file.audio.source.as_ref(), cv, view_buffer.as_deref());
            let waveform_buf: std::borrow::Cow<[f32]> = match whole {
                // Read in slices by canvas::wave_streamed instead.
                _ if streamed => std::borrow::Cow::Borrowed(&[]),
                Some(all) => {
                    let end = (region_start + region_len).min(all.len());
                    std::borrow::Cow::Borrowed(if region_start < end {
                        &all[region_start..end]
                    } else {
                        &[]
                    })
                }
                None => std::borrow::Cow::Owned(file.audio.source.read_region(
                    cv,
                    region_start as u64,
                    region_len,
                )),
            };
            if let (Some(p), Some(t0)) = (_rp.as_ref(), _rt0) {
                waveform_renderer::wf_diag_record_read(p.now() - t0);
            }

            use crate::canvas::wave_streamed;
            let streamed_draw = streamed.then(|| {
                let spp = if display_w > 0 {
                    visible_time * sr as f64 / display_w as f64
                } else {
                    0.0
                };
                wave_streamed::Streamed {
                    state,
                    source: &file.audio.source,
                    file_id: file.id,
                    sample_rate: sr,
                    vis: (
                        (vis_start_time * sr as f64) as u64,
                        (vis_end_time * sr as f64).ceil() as u64,
                    ),
                    spp,
                    tick: cells_tick,
                }
            });
            let streamed_view = |gain_db: f64| crate::canvas::wave_cells::WaveView {
                sample_rate: sr,
                scroll: buf_scroll,
                zoom,
                time_resolution: file.spectrogram.time_resolution,
                width: display_w as f64,
                height: wave_h,
                selection: sel_time,
                gain_db,
                total_duration: buf_duration,
                streamed_file: Some(file.id),
            };

            // Triple's lanes. A streamed file keeps the band its split was
            // last drawn for while the band is dragged, as `band_split` does.
            let band = {
                let fresh = (band_freq_low, band_freq_high);
                if !streamed {
                    fresh
                } else if state.filter.band_ff_dragging().get() {
                    streamed_band.get_value().unwrap_or(fresh)
                } else {
                    streamed_band.set_value(Some(fresh));
                    fresh
                }
            };
            let lanes = waveform_renderer::triple_lanes(band.0, band.1, sr);
            if waveform_view == WaveformView::Triple && mode != PlaybackMode::ZeroCrossing {
                // The lane labels, top lane first, for tests (the canvas has
                // no text to query).
                let labels: Vec<String> = lanes
                    .iter()
                    .map(|l| waveform_renderer::band_label(l.lo, l.hi, sr))
                    .collect();
                let _ = canvas.set_attribute("data-triple-lanes", &labels.join("|"));
            } else {
                let _ = canvas.remove_attribute("data-triple-lanes");
            }

            if let Some(s) = streamed_draw.as_ref() {
                draw_streamed(
                    &ctx,
                    &canvas,
                    s,
                    &streamed_view(gain_db),
                    StreamedMode {
                        zc: (mode == PlaybackMode::ZeroCrossing).then(|| {
                            (
                                crate::components::zc_chart::ZcFilter::current(&state),
                                state.lowest_bat_hz(),
                                max_freq_khz,
                            )
                        }),
                        view: waveform_view,
                        overlay_lr: overlay_lr && file.audio.source.channel_count() == 2,
                        hfr_on,
                        band,
                        lanes: lanes.clone(),
                        cv,
                        lane_gain: if wave_auto { 0.0 } else { gain_db },
                        per_lane,
                    },
                );
            } else if mode == PlaybackMode::ZeroCrossing {
                if let Some(bins) = zc_bins.get().as_ref() {
                    waveform_renderer::draw_zc_rate(
                        &ctx,
                        bins,
                        ZC_BIN_DURATION,
                        buf_duration,
                        buf_scroll,
                        zoom,
                        file.spectrogram.time_resolution,
                        display_w as f64,
                        wave_h,
                        sel_time,
                        max_freq_khz,
                    );
                }
            } else {
                // Helper to window a full-file band buffer to the visible region
                let window_band = |full: &[f32]| -> Vec<f32> {
                    if region_start < full.len() {
                        let end = (region_start + region_len).min(full.len());
                        full[region_start..end].to_vec()
                    } else {
                        Vec::new()
                    }
                };

                // Band wave shows the selected band in blue over a dim green
                // backdrop — but only makes sense when HFR is actually routing
                // audio through that band. When HFR is off, collapse to a
                // single blue wave (same shape as Simple, just tinted blue)
                // so the view still reads as "band mode" without implying an
                // active filter split. (`hfr_on` computed at the top of the Effect.)

                // Full-band single-wave draw. When zoomed out enough (spp >= MIP_D)
                // on a whole-file buffer in memory, render from the decimated min/max
                // mip — folded incrementally, indexes ~spp/MIP_D cells per pixel —
                // instead of re-scanning the whole visible window every frame. Else
                // the raw windowed path (zoomed-in needs sub-cell resolution, and
                // streaming / non-mono sources have no contiguous buffer to mip).
                let spp = if display_w > 0 {
                    visible_time * sr as f64 / display_w as f64
                } else {
                    0.0
                };
                let mip_buf = whole;
                let mip_d = waveform_renderer::MIP_D as f64;
                let draw_full_wave = |color: &str| {
                    let _perf = web_sys::window().and_then(|w| w.performance());
                    let _t0 = _perf.as_ref().map(|p| p.now());
                    let mut used_mip = false;
                    // ── Live: read the raw capture ring DIRECTLY (the file source is
                    // only a ~1 Hz snapshot, so reading it makes the wave look frozen
                    // between updates). The ring slides every tick; the mip folds the
                    // new samples incrementally (abs-anchored) so it stays cheap and
                    // refreshes at frame rate.
                    let live_drew = if is_live {
                        let cap_cells = ((crate::canvas::live_waterfall::capacity_time()
                            * sr as f64) as usize
                            / waveform_renderer::MIP_D)
                            + 8;
                        // True absolute base of the ring (total samples trimmed off
                        // the front), published by the live loop. Deriving this from
                        // the waterfall's processed clock lagged the capture ring by a
                        // fluctuating amount and made the wave jump — this is exact.
                        let abs_offset = crate::audio::mic_backend::live_ring_base();
                        crate::audio::mic_backend::with_live_samples(state.is_tauri, |ring| {
                            if ring.is_empty() {
                                return false;
                            }
                            let ring_dur = ring.len() as f64 / sr as f64;
                            let ring_offset = abs_offset as f64 / sr as f64; // abs time of ring[0]
                            // Below 0 when the view starts before the ring's
                            // oldest sample: that part stays empty, and the rest
                            // is under the same times of the live waterfall.
                            let ring_scroll = scroll - ring_offset;
                            // The selection is in live seconds.
                            let sel_time =
                                sel_time.map(|(a, b)| (a - ring_offset, b - ring_offset));
                            if spp < mip_d {
                                let (t0, t1) =
                                    viewport::data_window(ring_scroll, visible_time, ring_dur)
                                        .unwrap_or((0.0, 0.0));
                                let start = ((t0 * sr as f64) as usize)
                                    .saturating_sub(margin_samples)
                                    .min(ring.len());
                                let end = ((t1 * sr as f64) as usize + margin_samples)
                                    .clamp(start, ring.len());
                                waveform_renderer::draw_waveform(
                                    &ctx,
                                    &ring[start..end],
                                    sr,
                                    ring_scroll,
                                    zoom,
                                    file.spectrogram.time_resolution,
                                    display_w as f64,
                                    wave_h,
                                    sel_time,
                                    gain_db,
                                    ring_dur,
                                    start,
                                    color,
                                );
                                return true;
                            }
                            waveform_renderer::draw_waveform_mipped_live(
                                &ctx,
                                ring,
                                abs_offset,
                                cap_cells,
                                sr,
                                ring_scroll,
                                zoom,
                                file.spectrogram.time_resolution,
                                display_w as f64,
                                wave_h,
                                sel_time,
                                gain_db,
                                ring_dur,
                                color,
                            );
                            true
                        })
                    } else {
                        false
                    };
                    if live_drew {
                        used_mip = spp >= mip_d;
                    } else {
                        match mip_buf {
                            // Static file (or live with a too-small window): the whole
                            // contiguous buffer is a plain [0, len) buffer (abs_offset 0).
                            Some(all) if spp >= mip_d => {
                                waveform_renderer::draw_waveform_mipped(
                                    &ctx,
                                    all,
                                    0,
                                    0,
                                    sr,
                                    buf_scroll,
                                    zoom,
                                    file.spectrogram.time_resolution,
                                    display_w as f64,
                                    wave_h,
                                    sel_time,
                                    gain_db,
                                    buf_duration,
                                    color,
                                );
                                used_mip = true;
                            }
                            // Zoomed-in (sub-cell detail) or non-contiguous → raw window.
                            _ => {
                                waveform_renderer::draw_waveform(
                                    &ctx,
                                    &waveform_buf[..],
                                    sr,
                                    buf_scroll,
                                    zoom,
                                    file.spectrogram.time_resolution,
                                    display_w as f64,
                                    wave_h,
                                    sel_time,
                                    gain_db,
                                    buf_duration,
                                    region_start,
                                    color,
                                );
                            }
                        }
                    }
                    if let (Some(p), Some(t0)) = (_perf.as_ref(), _t0) {
                        waveform_renderer::wf_diag_record(p.now() - t0, used_mip, spp);
                    }
                };

                use crate::canvas::wave_cells::{self, CellKey, CellKind, WaveView};
                let vis_start_sample = (vis_start_time * sr as f64) as u64;
                let vis_end_sample = (vis_end_time * sr as f64).ceil() as u64;
                let cell_view = |gain_db: f64| WaveView {
                    sample_rate: sr,
                    scroll: buf_scroll,
                    zoom,
                    time_resolution: file.spectrogram.time_resolution,
                    width: display_w as f64,
                    height: wave_h,
                    selection: sel_time,
                    gain_db,
                    total_duration: buf_duration,
                    streamed_file: None,
                };
                let is_stereo = file.audio.source.channel_count() == 2;
                match waveform_view {
                    WaveformView::Simple if overlay_lr && is_stereo && !is_live => {
                        let key = CellKey::new(&file.audio.source, sr, CellKind::LeftRight);
                        wave_cells::request(
                            &file.audio.source,
                            &key,
                            vis_start_sample,
                            vis_end_sample,
                            spp,
                            cells_tick,
                        );
                        if !wave_cells::draw_left_right(&ctx, &key, &cell_view(gain_db)) {
                            draw_full_wave(waveform_renderer::WAVEFORM_GREEN);
                        }
                    }
                    WaveformView::Simple => {
                        draw_full_wave(waveform_renderer::WAVEFORM_GREEN);
                    }
                    // Live input changes every frame; band lanes need a
                    // stable buffer, so live shows the plain wave.
                    WaveformView::Lanes if is_live => {
                        draw_full_wave(waveform_renderer::WAVEFORM_GREEN);
                    }
                    WaveformView::Lanes => {
                        let edges = crate::dsp::band_lanes::band_lane_edges(sr as f64 / 2.0);
                        let key = CellKey::new(
                            &file.audio.source,
                            sr,
                            CellKind::Lanes { edges, view: cv },
                        );
                        wave_cells::request(
                            &file.audio.source,
                            &key,
                            vis_start_sample,
                            vis_end_sample,
                            spp,
                            cells_tick,
                        );
                        // Lanes are scaled from the loudest part in and
                        // around the view: each lane its own, or all from the
                        // loudest lane (the scale setting). A manual Waveform
                        // Gain magnifies all lanes from there; Auto gain adds
                        // nothing.
                        let lane_gain = if wave_auto { 0.0 } else { gain_db };
                        let boosts =
                            wave_cells::draw_lanes(&ctx, &key, &cell_view(lane_gain), per_lane);
                        // The dB texts on the lanes, for tests (the canvas
                        // has no text to query).
                        let _ = canvas.set_attribute("data-lane-db", &boosts.join(","));
                    }
                    WaveformView::Frequency if !hfr_on || live_pane => {
                        draw_full_wave(waveform_renderer::WAVEFORM_BLUE);
                    }
                    WaveformView::Frequency => {
                        if let Some((ref _below, ref selected, ref _above)) = band_data.as_ref() {
                            let selected_region = window_band(selected);
                            waveform_renderer::draw_waveform_freq(
                                &ctx,
                                &waveform_buf[..],
                                &selected_region,
                                sr,
                                buf_scroll,
                                zoom,
                                file.spectrogram.time_resolution,
                                display_w as f64,
                                wave_h,
                                sel_time,
                                gain_db,
                                buf_duration,
                                region_start,
                                band_freq_low,
                                band_freq_high,
                            );
                        } else {
                            draw_full_wave(waveform_renderer::WAVEFORM_GREEN);
                        }
                    }
                    WaveformView::Triple => {
                        if let Some((ref below, ref selected, ref above)) = band_data.as_ref() {
                            let below_region = window_band(below);
                            let selected_region = window_band(selected);
                            let above_region = window_band(above);
                            waveform_renderer::draw_waveform_triple(
                                &ctx,
                                [&below_region, &selected_region, &above_region],
                                &lanes,
                                sr,
                                buf_scroll,
                                zoom,
                                file.spectrogram.time_resolution,
                                display_w as f64,
                                wave_h,
                                sel_time,
                                gain_db,
                                buf_duration,
                                region_start,
                            );
                        } else {
                            draw_full_wave(waveform_renderer::WAVEFORM_GREEN);
                        }
                    }
                }
            }

            // Time labels moved to the sibling <TimeGutter/> strip.

            // File-embedded time markers (WAV cue points, M4A chapters)
            // and user annotation markers.
            // Each follows its overlay's switch, as on the spectrogram.
            if !clean_view {
                if state.annotations.cues_shown().get() && !file.wav_markers.is_empty() {
                    let sr = file.audio.sample_rate as f64;
                    let markers: Vec<(f64, Option<String>)> = file
                        .wav_markers
                        .iter()
                        .map(|m| (m.position as f64 / sr, m.label.clone()))
                        .collect();
                    crate::canvas::overlays::draw_time_marker_lines(
                        &ctx,
                        &markers,
                        crate::canvas::overlays::TimeMarkerStyle::FileEmbedded,
                        scroll,
                        file.spectrogram.time_resolution,
                        zoom,
                        display_w as f64,
                        display_h as f64,
                    );
                }
                let annotations_visible = state.annotations.visible().get();
                if let Some(file_id_val) = state
                    .current_file_id_tracked()
                    .filter(|_| annotations_visible)
                {
                    let store = state.annotations.store().get();
                    if let Some(set) = store.get(file_id_val) {
                        let ann_markers: Vec<(f64, Option<String>)> = set
                            .annotations
                            .iter()
                            .filter_map(|a| match &a.kind {
                                crate::annotations::AnnotationKind::Marker(m) => {
                                    Some((m.time, m.label.clone()))
                                }
                                _ => None,
                            })
                            .collect();
                        if !ann_markers.is_empty() {
                            crate::canvas::overlays::draw_time_marker_lines(
                                &ctx,
                                &ann_markers,
                                crate::canvas::overlays::TimeMarkerStyle::Annotation,
                                scroll,
                                file.spectrogram.time_resolution,
                                zoom,
                                display_w as f64,
                                display_h as f64,
                            );
                        }
                    }
                }
            }

            // Draw "play here" marker when not playing
            if !clean_view && !is_playing && canvas_tool == CanvasTool::Hand {
                crate::canvas::overlays::draw_play_mark(
                    &ctx,
                    &state,
                    display_w as f64,
                    wave_h,
                    scroll,
                    viewport::visible_time(
                        display_w as f64,
                        zoom,
                        file.spectrogram.time_resolution,
                    ),
                );
            }
        } else {
            ctx.set_fill_style_str("#0a0a0a");
            ctx.fill_rect(0.0, 0.0, display_w as f64, display_h as f64);
        }

        if let (Some(p), Some(t0)) = (_eperf.as_ref(), _et0) {
            waveform_renderer::wf_diag_record_effect(p.now() - t0);
        }

        // Time gutter + selection highlight now live in a sibling
        // <TimeGutter/> strip (mounted below the chart-row).
    });

    // Auto-scroll to follow playhead during playback (with suspension support)
    if !pane {
        Effect::new(move || {
            crate::components::spectrogram_events::follow_playhead(&state, canvas_ref);
        });
    }

    // Time-selection drags / taps now live on the sibling <TimeGutter/>
    // strip — this component's canvas only handles hand-pan + inertia.

    let on_wheel = move |ev: web_sys::WheelEvent| {
        ev.prevent_default();
        if ev.ctrl_key() {
            crate::view_zoom::wheel_zoom_time(state, &ev);
        } else {
            let raw_delta = ev.delta_y() + ev.delta_x();
            let files = state.library.files().get_untracked();
            let idx = state.library.current_index().get_untracked().unwrap_or(0);
            let (visible_time, duration) = if let Some(file) = files.get(idx) {
                let zoom = state.view.zoom_level().get_untracked();
                let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
                (
                    viewport::visible_time(canvas_w, zoom, file.spectrogram.time_resolution),
                    file.audio.duration_secs,
                )
            } else {
                return;
            };
            let delta =
                raw_delta.signum() * visible_time * 0.1 * (raw_delta.abs() / 100.0).min(3.0);
            let here_fraction = state.here_fraction_untracked();
            state.suspend_follow();
            state.view.scroll_offset().update(|s| {
                *s = viewport::clamp_scroll_for_mode(
                    *s + delta,
                    duration,
                    visible_time,
                    here_fraction,
                );
            });
        }
    };

    // The time edge that a Shift+press is moving. None for any other press.
    let extending: StoredValue<Option<SelectionExtend>> = StoredValue::new(None);
    let shown_time_res = move || {
        if state.live_view_shown() {
            return crate::canvas::live_waterfall::time_resolution();
        }
        let files = state.library.files().get_untracked();
        let idx = state.library.current_index().get_untracked();
        idx.and_then(|i| files.get(i))
            .map(|f| f.spectrogram.time_resolution)
            .unwrap_or(1.0)
    };
    let pointer_time = move |ev: &web_sys::PointerEvent| -> Option<f64> {
        let canvas_el = canvas_ref.get_untracked()?;
        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
        let rect = canvas.get_bounding_client_rect();
        let zoom = state.view.zoom_level().get_untracked();
        let x = (ev.client_x() as f64 - rect.left()).clamp(0.0, rect.width());
        Some(state.view.scroll_offset().get_untracked() + x / zoom * shown_time_res())
    };
    // Captures the pointer so a drag continues when it leaves the canvas.
    let capture = |ev: &web_sys::PointerEvent| {
        if let Some(target) = ev.target() {
            if let Ok(el) = target.dyn_into::<web_sys::Element>() {
                let _ = el.set_pointer_capture(ev.pointer_id());
            }
        }
    };

    let on_pointerdown = move |ev: web_sys::PointerEvent| {
        if ev.button() != 0 {
            return;
        }
        if state.status.viewport_zoomed().get_untracked() {
            return;
        }

        // Shift+press moves the nearest time edge of the selection.
        if let Some(sel) = shift_extend::selection_for_press(state, &ev) {
            if let Some(t) = pointer_time(&ev) {
                let extend = SelectionExtend::time_only(sel, t);
                extending.set_value(Some(extend));
                shift_extend::show(state, extend.to(t, 0.0));
                state.interaction.is_dragging().set(true);
                capture(&ev);
                return;
            }
        }

        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        // Always start pan drag (bookmark on click is handled in pointerup)
        state.interaction.is_dragging().set(true);
        hand_drag_start.set((
            ev.client_x() as f64,
            state.view.scroll_offset().get_untracked(),
        ));
        capture(&ev);
    };

    let on_pointermove = move |ev: web_sys::PointerEvent| {
        if !state.interaction.is_dragging().get_untracked() {
            return;
        }
        if let Some(extend) = extending.get_value() {
            if let Some(t) = pointer_time(&ev) {
                shift_extend::show(state, extend.to(t, 0.0));
            }
            return;
        }
        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        let (start_client_x, start_scroll) = hand_drag_start.get_untracked();
        let dx = ev.client_x() as f64 - start_client_x;
        let cw = state.viewmode.spectrogram_canvas_width().get_untracked();
        if cw == 0.0 {
            return;
        }
        let files = state.library.files().get_untracked();
        let idx = state.library.current_index().get_untracked();
        let file = idx.and_then(|i| files.get(i));
        let waterfall_active = state.live_view_shown();
        let time_res = if waterfall_active {
            crate::canvas::live_waterfall::time_resolution()
        } else {
            file.as_ref()
                .map(|f| f.spectrogram.time_resolution)
                .unwrap_or(1.0)
        };
        let zoom = state.view.zoom_level().get_untracked();
        let visible_time = viewport::visible_time(cw, zoom, time_res);
        let dt = -(dx / cw) * visible_time;
        state.suspend_follow();
        state.suspend_waterfall_follow(2000.0);
        let new_scroll = if waterfall_active {
            let total_time = crate::canvas::live_waterfall::total_time();
            let oldest = crate::canvas::live_waterfall::oldest_time();
            let max_scroll = (total_time - visible_time).max(oldest);
            (start_scroll + dt).clamp(oldest, max_scroll)
        } else {
            let duration = file.as_ref().map(|f| f.audio.duration_secs).unwrap_or(0.0);
            let here_fraction = state.here_fraction_untracked();
            viewport::clamp_scroll_for_mode(
                start_scroll + dt,
                duration,
                visible_time,
                here_fraction,
            )
        };
        state.view.scroll_offset().set(new_scroll);
    };

    let on_pointerup = move |ev: web_sys::PointerEvent| {
        if extending.get_value().is_some() {
            extending.set_value(None);
            state.interaction.is_dragging().set(false);
            return;
        }
        if state.interaction.is_dragging().get_untracked()
            && state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand
        {
            let (start_x, _) = hand_drag_start.get_untracked();
            let dx = (ev.client_x() as f64 - start_x).abs();
            if dx < 3.0 && state.playback.is_playing().get_untracked() {
                let t = state.playback.playhead_time().get_untracked();
                state
                    .viewmode
                    .bookmarks()
                    .update(|bm| bm.push(crate::state::Bookmark { time: t }));
            }
        }
        state.interaction.is_dragging().set(false);
    };

    let on_pointerleave = move |_ev: web_sys::PointerEvent| {
        // Pointer capture keeps drag events flowing even when the cursor
        // leaves the canvas, so there's nothing to reset here.
    };

    // ── Touch event handlers (mobile) ──────────────────────────────────────────
    let on_touchstart = move |ev: web_sys::TouchEvent| {
        if state.status.viewport_zoomed().get_untracked() {
            return;
        }

        // Cancel any ongoing inertia animation immediately
        crate::components::inertia::cancel_inertia(inertia_generation);
        velocity_tracker.update_value(|t| t.reset());

        let touches = ev.touches();
        let n = touches.length();

        // Two-finger: initialize pinch-to-zoom
        if n == 2 {
            ev.prevent_default();
            use crate::components::pinch::{two_finger_geometry, PinchState};
            if let Some((mid_x, dist)) = two_finger_geometry(&touches) {
                let files = state.library.files().get_untracked();
                let idx = state.library.current_index().get_untracked();
                let file = idx.and_then(|i| files.get(i));
                let time_res = file
                    .as_ref()
                    .map(|f| f.spectrogram.time_resolution)
                    .unwrap_or(1.0);
                let duration = file
                    .as_ref()
                    .map(|f| f.audio.duration_secs)
                    .unwrap_or(f64::MAX);
                pinch_state.set(Some(PinchState::horizontal(
                    dist,
                    state.view.zoom_level().get_untracked(),
                    state.view.scroll_offset().get_untracked(),
                    mid_x,
                    time_res,
                    duration,
                    state.here_fraction_untracked(),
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
        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        // Always start pan drag (bookmark on tap handled in touchend)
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

        // Two-finger pinch/pan
        if n == 2 {
            if let Some(ps) = pinch_state.get_untracked() {
                ev.prevent_default();
                use crate::components::pinch::{apply_pinch, two_finger_geometry};
                if let Some((mid_x, dist)) = two_finger_geometry(&touches) {
                    let Some(canvas_el) = canvas_ref.get() else {
                        return;
                    };
                    let canvas: &web_sys::HtmlCanvasElement = canvas_el.as_ref();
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
        if !state.interaction.is_dragging().get_untracked() {
            return;
        }
        if state.interaction.canvas_tool().get_untracked() != CanvasTool::Hand {
            return;
        }
        ev.prevent_default();
        let (start_client_x, start_scroll) = hand_drag_start.get_untracked();
        let dx = touch.client_x() as f64 - start_client_x;
        let cw = state.viewmode.spectrogram_canvas_width().get_untracked();
        if cw == 0.0 {
            return;
        }
        let files = state.library.files().get_untracked();
        let idx = state.library.current_index().get_untracked();
        let file = idx.and_then(|i| files.get(i));
        let waterfall_active = state.live_view_shown();
        let time_res = if waterfall_active {
            crate::canvas::live_waterfall::time_resolution()
        } else {
            file.as_ref()
                .map(|f| f.spectrogram.time_resolution)
                .unwrap_or(1.0)
        };
        let zoom = state.view.zoom_level().get_untracked();
        let visible_time = viewport::visible_time(cw, zoom, time_res);
        let dt = -(dx / cw) * visible_time;
        state.suspend_follow();
        state.suspend_waterfall_follow(2000.0);
        let new_scroll = if waterfall_active {
            let total_time = crate::canvas::live_waterfall::total_time();
            let oldest = crate::canvas::live_waterfall::oldest_time();
            let max_scroll = (total_time - visible_time).max(oldest);
            (start_scroll + dt).clamp(oldest, max_scroll)
        } else {
            let duration = file.as_ref().map(|f| f.audio.duration_secs).unwrap_or(0.0);
            let here_fraction = state.here_fraction_untracked();
            viewport::clamp_scroll_for_mode(
                start_scroll + dt,
                duration,
                visible_time,
                here_fraction,
            )
        };
        state.view.scroll_offset().set(new_scroll);
        // Record velocity sample for inertia
        let now = web_sys::window().unwrap().performance().unwrap().now();
        velocity_tracker.update_value(|t| t.push(now, touch.client_x() as f64));
    };

    let on_touchend = move |_ev: web_sys::TouchEvent| {
        let remaining = _ev.touches().length();
        if remaining < 2 {
            pinch_state.set(None);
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
            // Hand tool: bookmark on tap (no significant drag) while playing, or launch inertia
            if state.interaction.canvas_tool().get_untracked() == CanvasTool::Hand {
                if let Some(touch) = _ev.changed_touches().get(0) {
                    let (start_x, _) = hand_drag_start.get_untracked();
                    let dx = (touch.client_x() as f64 - start_x).abs();
                    if dx < 5.0 && state.playback.is_playing().get_untracked() {
                        let t = state.playback.playhead_time().get_untracked();
                        state
                            .viewmode
                            .bookmarks()
                            .update(|bm| bm.push(crate::state::Bookmark { time: t }));
                    } else if dx >= 5.0 {
                        // Flick → launch inertia
                        let vel = velocity_tracker.with_value(|t| t.velocity_px_per_sec());
                        let cw = state.viewmode.spectrogram_canvas_width().get_untracked();
                        let files = state.library.files().get_untracked();
                        let idx = state.library.current_index().get_untracked();
                        let file = idx.and_then(|i| files.get(i));
                        let waterfall_active = state.live_view_shown();
                        let time_res = if waterfall_active {
                            crate::canvas::live_waterfall::time_resolution()
                        } else {
                            file.as_ref()
                                .map(|f| f.spectrogram.time_resolution)
                                .unwrap_or(1.0)
                        };
                        let duration = if waterfall_active {
                            crate::canvas::live_waterfall::total_time()
                        } else {
                            file.as_ref()
                                .map(|f| f.audio.duration_secs)
                                .unwrap_or(f64::MAX)
                        };
                        let here_fraction = state.here_fraction_untracked();
                        crate::components::inertia::start_inertia(
                            state,
                            vel,
                            cw,
                            time_res,
                            duration,
                            here_fraction,
                            inertia_generation,
                        );
                    }
                }
            }
            state.interaction.is_dragging().set(false);
        }
    };

    let canvas = view! {
        <canvas
            node_ref=canvas_ref
            style:pointer-events=move || if state.status.viewport_zoomed().get() { "none" } else { "auto" }
            on:wheel=on_wheel
            on:pointerdown=on_pointerdown
            on:pointermove=on_pointermove
            on:pointerup=on_pointerup
            on:pointerleave=on_pointerleave
            on:touchstart=on_touchstart
            on:touchmove=on_touchmove
            on:touchend=on_touchend
        />
    };
    if pane {
        return canvas.into_any();
    }

    view! {
        <div class="waveform-container"
            style=move || {
                let ta = if state.status.viewport_zoomed().get() { "pinch-zoom" } else { "none" };
                // Time-gutter hover or active drag → `cell` cursor, mirroring
                // the spectrogram axes.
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
            // The waveform has no frequency scale: the strip keeps the
            // whole range whatever the spectrogram's zoom.
            <BandGutter follow_view=false/>
            <div class="chart-stage">
                {canvas}
                <crate::components::timeline_rows::TimelineRowLabels/>
                <Playhead/>
            </div>
            </div>
            <div class="view-bottom-row">
                // The waveform has no frequency scale: time zoom only.
                <crate::components::zoom_corner::ZoomCorner khz=false/>
                <TimeGutter/>
            </div>
        </div>
    }
    .into_any()
}
