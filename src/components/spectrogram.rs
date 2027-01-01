use crate::abstract_view;
use crate::canvas::freq_adjustments::compute_freq_adjustments;
use crate::canvas::spectrogram_renderer::{
    self, Colormap, ColormapMode, FreqMarkerState, FreqShiftMode, PreRendered, SpectDisplaySettings,
};
use crate::canvas::xform_picture::{self, PictureXform};
use crate::components::gutter::{BandGutter, TimeGutter};
use crate::components::playhead::Playhead;
use crate::components::spectrogram_events::{self, SpectInteraction, LABEL_AREA_WIDTH};
use crate::state::store_fields::*;
use crate::state::{AppState, CanvasTool, MainView, PlaybackMode, SpectrogramHandle};
use js_sys;
use leptos::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

thread_local! {
    /// Diagnostic: (effect_runs, total_effect_ms) for the main spectrogram render
    /// Effect body. Compared against `live_waterfall::take_render_timing()` in the
    /// benchmark to split per-frame cost into render vs the rest (overlays,
    /// markers, signal reads, axis).
    static SPEC_DIAG: std::cell::RefCell<(u32, f64)> = const { std::cell::RefCell::new((0, 0.0)) };
}

fn spec_diag_record(ms: f64) {
    SPEC_DIAG.with(|c| {
        let mut d = c.borrow_mut();
        d.0 += 1;
        d.1 += ms;
    });
}

/// Take + reset the spectrogram Effect-body diagnostic: (effect_runs, total_ms).
pub fn take_spec_diag() -> (u32, f64) {
    SPEC_DIAG.with(|c| {
        let mut d = c.borrow_mut();
        let r = *d;
        *d = (0, 0.0);
        r
    })
}

/// What the BirdNET / BattyBirdNET overlay draws for the current file.
struct SpeciesStrip {
    /// Rows of stretches of neighbouring windows with the same top class,
    /// from the top. One row, or two for the combined scan.
    rows: Vec<Vec<spectrogram_renderer::StripSpan>>,
    /// The selected window's start and end.
    selected: Option<(f64, f64)>,
    /// Windows whose top class is a species, for colouring call boxes. A call
    /// outside them is grey. `None` where no species has a colour: the calls
    /// keep the colour of their kind.
    windows: Option<Vec<spectrogram_renderer::SpeciesWindow>>,
}

impl SpeciesStrip {
    /// Height of the rows, in canvas pixels.
    fn height(&self) -> f64 {
        self.rows.len() as f64 * spectrogram_renderer::SPECIES_STRIP_H
    }
}

/// One row of the label strip for `method`'s results on `file`, the
/// species' colour windows (for colouring call boxes) and the selected
/// window. With `colours` off, every span takes its class's colour (lime or
/// grey) rather than a species colour. Windows whose best match is below the
/// minimum confidence are shown in grey. `keep` picks the top classes shown.
/// Reactive.
fn strip_row(
    state: AppState,
    file: u64,
    method: crate::classifier::Method,
    colours: bool,
    keep: &dyn Fn(&crate::classifier::ClassifierRun, u16) -> bool,
) -> Option<(
    Vec<spectrogram_renderer::StripSpan>,
    Vec<spectrogram_renderer::SpeciesWindow>,
    Option<(f64, f64)>,
)> {
    use crate::classifier::summary::{
        confidence_text, heard_times, low_match, merge_times, window_kind, WindowKind,
    };
    let min = crate::classifier::min_confidence(state, method);
    let selected = state.call_detection.selected_window().get();
    let key = crate::classifier::run_key(state, file, method);
    state.classifier.results().with(|m| {
        let run = m.get(&key)?;
        let order = crate::classifier::kept_order::colour_order(key, run, min);
        // Each window is drawn over its cell, so overlapping windows give one
        // box per stretch, not a stack. Ticks mark the window boundaries
        // inside a stretch only for windows end to end; with a shorter step
        // they would be a comb.
        let cells = run.cells();
        let ticks = !run.overlapping();
        let mut spans: Vec<spectrogram_renderer::StripSpan> = Vec::new();
        let mut windows = Vec::new();
        let mut last: Option<(usize, u16, bool)> = None;
        // The best confidence of the stretch being made.
        let mut best = 0.0f32;
        for (i, w) in run.windows.iter().enumerate() {
            let kind = window_kind(run, i, min);
            let is_low = kind == WindowKind::Below;
            let top = if is_low {
                low_match(run, i, min)
            } else {
                w.top.first().copied()
            };
            let (start_s, end_s) = cells[i];
            let hidden = |class: u16| {
                (run.labels.get(class as usize))
                    .is_some_and(|l| crate::classifier::location::hidden(state, file, method, l))
            };
            let Some(top) = top.filter(|t| keep(run, t.class) && !hidden(t.class)) else {
                continue;
            };
            let colour = (colours && kind == WindowKind::Species)
                .then(|| order.iter().position(|&c| c == top.class))
                .flatten();
            if let Some(slot) = colour {
                windows.push(spectrogram_renderer::SpeciesWindow {
                    start_s,
                    end_s,
                    slot,
                });
            }
            // A low window never joins one at the minimum or above.
            let joins = last.is_some_and(|(j, c, l)| j + 1 == i && c == top.class && l == is_low);
            match spans.last_mut() {
                Some(s) if joins => {
                    if ticks {
                        s.inner_bounds.push(start_s);
                    }
                    s.end_s = end_s;
                    s.heard.extend(heard_times(w, &top));
                    if top.confidence > best {
                        best = top.confidence;
                        s.confidence = confidence_text(best, min);
                    }
                }
                _ => {
                    best = top.confidence;
                    let label = run.label(&top);
                    let name = label.map_or("Unknown", |l| l.common.as_str());
                    spans.push(spectrogram_renderer::StripSpan {
                        start_s,
                        end_s,
                        name: name.to_string(),
                        confidence: confidence_text(top.confidence, min),
                        low: is_low,
                        colour,
                        noise: label.is_some_and(|l| !l.is_species || l.is_sound),
                        inner_bounds: Vec::new(),
                        heard: heard_times(w, &top),
                        unlikely: label.is_some_and(|l| {
                            crate::classifier::location::unlikely_at(state, file, method, l)
                        }),
                    });
                }
            }
            last = Some((i, top.class, is_low));
        }
        // Windows overlap, so a stretch can hear its class where the row has
        // another one. A low one gives way, so that a species' name is over
        // its box; not where a click in the row picks a window.
        if !colours {
            spectrogram_renderer::low_gives_way(&mut spans);
        }
        for s in &mut spans {
            s.heard = merge_times(std::mem::take(&mut s.heard))
                .into_iter()
                .map(|(a, b)| (a.max(s.start_s), b.min(s.end_s)))
                .filter(|(a, b)| a < b)
                .collect();
        }
        // The audio the selected window heard: its whole window, so it can
        // be found in the sound.
        let selected = selected
            .and_then(|t| run.window_at_start(t))
            .and_then(|i| run.windows.get(i))
            .map(|w| (w.start_s, w.end_s));
        Some((spans, windows, selected))
    })
}

/// The label strip for the current file, for the method picked in the Call
/// detection tab: stretches of neighbouring windows with the same top class,
/// each species in its own colour, and in grey where the confidence is below
/// the minimum.
///
/// The combined scan has up to two rows: BattyBirdNET's bats, in species
/// colours that the bat call boxes share, then BirdNET+ V3.0's insects,
/// frogs, mammals and named sounds, in their class's colour. Birds have
/// boxes of their own, so they are left out of the row while the boxes
/// apply. Reactive: call inside the draw effect.
fn species_strip(state: AppState, method: crate::state::DetectionMethod) -> Option<SpeciesStrip> {
    use crate::classifier::Method;
    let file = state.current_file_id_tracked()?;
    if method == crate::state::DetectionMethod::Combined {
        let mut rows = Vec::new();
        let mut windows = Vec::new();
        if let Some((spans, w, _)) = strip_row(state, file, Method::Bats, true, &|_, _| true) {
            if !spans.is_empty() {
                rows.push(spans);
                windows = w;
            }
        }
        let boxes = crate::classifier::boxes::found_for(state, file);
        // Left out: birds while their boxes name them. The other animals and
        // sounds stay, also those with a box of their own (`sound_boxes`): with
        // only the low windows of a species here, the row does not agree with
        // the list.
        let not_birds = |run: &crate::classifier::ClassifierRun, class: u16| {
            !boxes || !crate::classifier::boxes::bird_test(&run.labels)(class)
        };
        if let Some((spans, _, _)) = strip_row(state, file, Method::BirdNetV3, false, &not_birds) {
            if !spans.is_empty() {
                rows.push(spans);
            }
        }
        return (!rows.is_empty()).then_some(SpeciesStrip {
            rows,
            selected: None,
            // Low matches have no colour, and must not turn every call grey.
            windows: (!windows.is_empty()).then_some(windows),
        });
    }
    let method = method.classifier()?;
    let (spans, windows, selected) = strip_row(state, file, method, true, &|_, _| true)?;
    Some(SpeciesStrip {
        rows: vec![spans],
        selected,
        windows: Some(windows),
    })
}

/// Pick the right `DebugTileKind` so the debug-tiles overlay reads from the
/// cache that's actually being rendered — magnitude/flow for STFT-based views,
/// resonator for the Resonators view (which uses its own FFT-mode enum).
fn debug_tile_kind(
    state: AppState,
    flow_on: bool,
    main_view: MainView,
) -> spectrogram_renderer::DebugTileKind {
    if main_view == MainView::Resonators {
        spectrogram_renderer::DebugTileKind::Resonators {
            mode: state.resonator.fft_mode().get_untracked(),
        }
    } else if flow_on {
        spectrogram_renderer::DebugTileKind::Flow {
            fft_mode: state.spect.fft_mode().get_untracked(),
        }
    } else {
        spectrogram_renderer::DebugTileKind::Magnitude {
            fft_mode: state.spect.fft_mode().get_untracked(),
        }
    }
}

/// The colour of the marks in 3D: `--mark` in style.css.
const MARK_COLOUR: &str = "#ffcb3d";

#[component]
pub fn Spectrogram() -> impl IntoView {
    let state = expect_context::<AppState>();
    let voice_strip = expect_context::<crate::voice::VoiceStrip>();
    let call_strip = expect_context::<crate::call_figures::CallStrip>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let marks_canvas_ref = NodeRef::<leptos::html::Canvas>::new();

    // Bumped by a ResizeObserver whenever the canvas' CSS box changes size.
    // The main render Effect subscribes to this so initial layout races and
    // container resizes both re-trigger a redraw at the correct dimensions.
    let canvas_size_tick: RwSignal<u32> = RwSignal::new(0);

    let pre_rendered: RwSignal<Option<PreRendered>> = RwSignal::new(None);
    let _flow_cache_removed = (); // flow tiles are now in tile_cache::MV_CACHE

    // Interaction state for event handlers (drag, pinch, axis drag, etc.)
    let ix = SpectInteraction::new();
    let label_hover_target = ix.label_hover_target;
    let anim_gen: Rc<Cell<u32>> = Rc::new(Cell::new(0));

    // Disposal guard: async callbacks (rAF, setTimeout) check this before
    // accessing any reactive state, preventing panics after component unmount.
    let disposed = Arc::new(AtomicBool::new(false));
    {
        let d = disposed.clone();
        on_cleanup(move || d.store(true, Ordering::Relaxed));
    }

    // Label hover animation: lerp label_hover_opacity toward target via rAF.
    // IMPORTANT: The Effect must NOT call .set() on label_hover_opacity directly,
    // since it subscribes to it via .get() — that would cause "closure invoked
    // recursively". Instead, ALL writes go through rAF callbacks (which run
    // outside the Effect scope) and convergence snapping also uses rAF.
    Effect::new({
        let disposed = disposed.clone();
        move || {
            let target = label_hover_target.get();
            let current = state.interaction.label_hover_opacity().get();
            if (current - target).abs() < 0.01 {
                // Close enough — schedule a final snap via rAF to avoid
                // setting the signal inside this Effect (which would recurse).
                if current != target {
                    let generation = anim_gen.get().wrapping_add(1);
                    anim_gen.set(generation);
                    let ag = anim_gen.clone();
                    let disposed_rc = disposed.clone();
                    let cb = Closure::once(move || {
                        if disposed_rc.load(Ordering::Relaxed) || ag.get() != generation {
                            return;
                        }
                        let Some(tgt) = label_hover_target.try_get_untracked() else {
                            return;
                        };
                        state.interaction.label_hover_opacity().set(tgt);
                    });
                    let _ = web_sys::window()
                        .unwrap()
                        .request_animation_frame(cb.as_ref().unchecked_ref());
                    cb.forget();
                }
                return;
            }
            let generation = anim_gen.get().wrapping_add(1);
            anim_gen.set(generation);
            let ag = anim_gen.clone();
            let disposed_rc = disposed.clone();
            let cb = Closure::once(move || {
                if disposed_rc.load(Ordering::Relaxed) || ag.get() != generation {
                    return;
                }
                let Some(cur) = state.interaction.label_hover_opacity().try_get_untracked() else {
                    return;
                };
                let Some(tgt) = label_hover_target.try_get_untracked() else {
                    return;
                };
                let speed = if tgt > cur { 0.35 } else { 0.20 };
                let next = cur + (tgt - cur) * speed;
                let next = if (next - tgt).abs() < 0.01 { tgt } else { next };
                state.interaction.label_hover_opacity().set(next);
            });
            let _ = web_sys::window()
                .unwrap()
                .request_animation_frame(cb.as_ref().unchecked_ref());
            cb.forget();
        }
    });

    // Effect 1: keep legacy pre-render state cleared.
    // The active draw path is tile-based for normal spectrogram rendering, so
    // building a full-image pre-render here only duplicates load-time work.
    Effect::new(move || {
        // Subscribe to the file list without cloning the whole Vec<LoadedFile>
        // — this Effect only needs to re-run when it changes, not read it.
        state.library.files().track();
        let _idx = state.library.current_index().get();
        let _enabled = state.flow.enabled().get();
        pre_rendered.set(None);
    });

    // ResizeObserver: watch the parent .chart-stage's CSS box and bump the
    // render tick whenever it changes. Observing the parent (which flex sizes
    // correctly) rather than the canvas (which may be stuck at its intrinsic
    // dimensions when height:100% doesn't resolve through nested flex) means
    // we actually notice when the container is laid out or resized.
    Effect::new(move || {
        let Some(el) = canvas_ref.get() else { return };
        let canvas: &HtmlCanvasElement = el.as_ref();
        let Some(parent) = canvas.parent_element() else {
            return;
        };
        let parent_cb = parent.clone();
        let cb = Closure::<dyn Fn(js_sys::Array)>::new(move |_entries: js_sys::Array| {
            // Bail if the component (and this signal) was disposed between
            // the DOM mutation and the observer firing — otherwise
            // `get_untracked` on a disposed signal panics.
            let Some(cur) = canvas_size_tick.try_get_untracked() else {
                return;
            };
            canvas_size_tick.set(cur.wrapping_add(1));
            // Keep canvas_width fresh on every layout change, independent of
            // whether a redraw has happened — so consumers (scroll-clamp,
            // keyboard nav, switch_view) never read a stale width. Matches the
            // render's `display_w` (parent box width as integer px).
            let w = (parent_cb.get_bounding_client_rect().width() as u32) as f64;
            if w > 0.0 && state.viewmode.spectrogram_canvas_width().get_untracked() != w {
                state.viewmode.spectrogram_canvas_width().set(w);
            }
        });
        if let Ok(observer) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
            observer.observe(&parent);
            // Keep the observer alive for the parent's lifetime.
            let _ =
                js_sys::Reflect::set(&parent, &JsValue::from_str("__spec_resize_obs"), &observer);
        }
        cb.forget();
    });

    // Effect 3: redraw when pre-rendered data, scroll, zoom, selection, playhead, overlays, hover, or new tile change
    //
    // rAF-coalesced: the full render is ~4–5 ms and its triggers — chiefly
    // scroll_offset from the follow animation — change several times per painted
    // frame when zoomed in, so without coalescing it re-rendered 3–4× per frame
    // (benchmark ×8 @384k: 198 effect runs for 49 painted frames, ~51% of wall
    // time wasted on never-seen redraws). The Effect still SUBSCRIBES to every
    // signal (the reads up top are cheap), but defers the expensive DRAW to one
    // rAF per frame: a real trigger schedules a single rAF that flips
    // `should_draw` + bumps `redraw_gate`, and only that gate-driven run paints.
    let should_draw = StoredValue::new(false);
    let raf_pending = StoredValue::new(false);
    let redraw_gate = RwSignal::new(0u32);
    // ONE persistent rAF callback, created here rather than a fresh
    // Closure::once per deferred frame (which would leak ~60 closures/sec under
    // sustained scroll/live). `disposed` makes it a no-op after unmount; this is
    // a single per-mount cost, not per-frame. Reused via the stored Function.
    let raf_fn = StoredValue::new_local(None::<js_sys::Function>);
    {
        let d = disposed.clone();
        let cb = Closure::wrap(Box::new(move || {
            if d.load(Ordering::Relaxed) {
                return;
            }
            raf_pending.set_value(false);
            should_draw.set_value(true);
            redraw_gate.update(|n| *n = n.wrapping_add(1));
        }) as Box<dyn FnMut()>);
        raf_fn.set_value(Some(
            cb.as_ref().unchecked_ref::<js_sys::Function>().clone(),
        ));
        cb.forget();
    }
    // The bird sound boxes, merged and named once per change of their inputs,
    // not on every frame.
    let bird_boxes = Memo::new(move |_| crate::classifier::boxes::drawn(state));
    // Birds and bats: the detector's calls inside a modulated carrier,
    // drawn as noise.
    let calls_as_noise = Memo::new(move |_| {
        if state.call_detection.method().get() != crate::state::DetectionMethod::Combined {
            return Vec::new();
        }
        state
            .current_file_id_tracked()
            .map(|f| crate::classifier::combined::calls_in_modulated(state, f))
            .unwrap_or_default()
    });
    // Birds and bats: the detector's detections in groups, so a crowded
    // group is drawn as one box.
    let box_groups = Memo::new(move |_| {
        (state.call_detection.method().get() == crate::state::DetectionMethod::Combined)
            .then(|| crate::classifier::combined::box_groups(state))
    });
    // Birds and bats' other boxes: wind and handling noise.
    let labelled_boxes = Memo::new(move |_| {
        if state.call_detection.method().get() != crate::state::DetectionMethod::Combined {
            return Vec::new();
        }
        let mut b = crate::classifier::noise_scan::noise_boxes(state);
        b.extend(crate::classifier::sound_boxes::boxes(state));
        b
    });
    // The "Low-gain ADC" overlay: drawn whenever the low-gain scan has
    // finished for the current file, whichever method is picked.
    let low_gain_boxes = Memo::new(move |_| crate::classifier::noise_scan::low_gain_boxes(state));
    // Where what is heard puts each frequency, for the frequency labels: live
    // audio while listening (no time expansion), a play button's own setting
    // while its sound plays, else the app's mode.
    let heard = Memo::new(move |_| crate::heard_map::heard_now(state));
    // The app's HET, for the labels while the pointer is on its carrier rows.
    let het_after =
        Memo::new(move |_| crate::heard_map::played_scale_after(state, PlaybackMode::Heterodyne));
    // The view as it was last drawn here, for the source layers' canvas.
    let layers_view = RwSignal::new(None);
    Effect::new({
        let disposed = disposed.clone();
        move || {
            // Diagnostic: time the whole render Effect body (recorded at the end).
            let _sperf = web_sys::window().and_then(|w| w.performance());
            let _st0 = _sperf.as_ref().map(|p| p.now());
            if state.viewmode.pip_covers().get().is_some() {
                return;
            }
            let _gate = redraw_gate.get(); // re-run when the coalesced rAF fires
            let _tile_ready = state.viewmode.tile_ready_signal().get(); // trigger redraw when tiles arrive
            let _size_tick = canvas_size_tick.get(); // trigger redraw when canvas resizes
            let scroll = state.view.scroll_offset().get();
            let zoom = state.view.zoom_level().get();
            let marks = state.viewmode.bookmarks().get();
            let canvas_tool = state.interaction.canvas_tool().get();
            let selection = state.interaction.selection().get();
            let is_playing = state.playback.is_playing().get();
            // The playhead line shows where Play goes on: no "here" line then.
            let held = state.playback.held().with(Option::is_some);
            let het_interacting = state.transform.het_interacting().get();
            let dragging = state.interaction.is_dragging().get();
            let het_freq = state.transform.het_frequency().get();
            let het_cutoff = state.transform.het_cutoff().get();
            let het_comb_count = state.transform.het_comb_count().get();
            let het_comb_spacing = state.transform.het_comb_spacing().get();
            let ssb_bands = crate::components::mode_button::ssb_bands(state);
            let het_settings_open =
                state.panels.layer_panel_open().get() == Some(crate::state::LayerPanel::HfrMode);
            let playback_mode = state.playback.mode().get();
            let heard = heard.get();
            let het_after = het_after.get();
            let min_display_freq = state.view.min_display_freq().get();
            let max_display_freq = state.view.max_display_freq().get();
            let mouse_freq = state.interaction.mouse_freq().get();
            let mouse_cx = state.interaction.mouse_canvas_x().get();
            let label_opacity = state.interaction.label_hover_opacity().get();
            let filter_hovering = state.filter.hovering_band().get();
            let filter_enabled = state.filter.enabled().get();
            let spec_hover = state.interaction.spec_hover_handle().get();
            let spec_drag = state.interaction.spec_drag_handle().get();
            let pointer_down = state.interaction.pointer_is_down().get();
            let band_ff_lo = state.filter.band_ff_freq_lo().get();
            let band_ff_hi = state.filter.band_ff_freq_hi().get();
            let band_ff_mark = state.filter.band_ff_mark().get();
            let het_freq_auto = state.transform.het_freq_auto().get();
            let het_cutoff_auto = state.transform.het_cutoff_auto().get();
            let hfr_enabled = state.viewmode.hfr_enabled().get();
            let output_freq_hl = state.viewmode.output_freq_highlight().get();
            let flow_on = state.flow.enabled().get_untracked();
            let _flow_ig = state.flow.intensity_gate().get(); // trigger redraw on flow setting change
            let _flow_mg = state.flow.gate().get();
            let _flow_sg = state.flow.shift_gain().get();
            let _flow_cg = state.flow.color_gamma().get();
            let _flow_scheme = state.flow.color_scheme().get(); // trigger redraw on color scheme change
            let colormap_pref = state.spect.colormap_preference().get();
            let hfr_colormap_pref = state.spect.hfr_colormap_preference().get();
            let axis_drag_start = state.interaction.axis_drag_start_freq().get();
            let axis_drag_current = state.interaction.axis_drag_current_freq().get();
            let notch_bands = state.notch.bands().get();
            let notch_enabled = state.notch.enabled().get();
            let notch_hovering = state.notch.hovering_band().get();
            let notch_shown = state.notch.shown().get();
            let cues_shown = state.annotations.cues_shown().get();
            let low_gain_shown = state.viewmode.low_gain_shown().get();
            low_gain_boxes.track();
            // Detected calls are drawn by reference below; only subscribe here.
            state.call_detection.detected().with(|_| ());
            state.call_detection.trains().with(|_| ());
            box_groups.track();
            let selected_detection = state.call_detection.selected_index().get();
            let hovered_detection = state.call_detection.hovered_index().get();
            // The method picked in the Calls tab decides which
            // results the overlay shows.
            let detection_method = state.call_detection.method().get();
            let detection_overlay = state.boxes_on();
            let species_strip = species_strip(state, detection_method);
            let bird_box_focus = state
                .call_detection
                .hover_box()
                .get()
                .or(state.call_detection.picked_box().get());
            bird_boxes.track();
            labelled_boxes.track();
            calls_as_noise.track();
            let detection_file = state.detected_on();
            let annotate_preview = state.call_detection.preview().get();
            // The formant dots, and the Voice tab's result for their labels.
            let voice_marks = (voice_strip.shows.get() == crate::voice::StripShows::Pitch)
                .then(|| (voice_strip.pieces.get(), state.voice.result().get()));
            let voice_followed = voice_strip.followed.get();
            let call_marks = call_strip.shows.get().then(|| {
                let shown = state.call_figures.shown().get();
                (call_strip.pieces.get(), shown, call_strip.others.get())
            });
            let pointed_figure = call_strip.pointed.get();
            let voice_hop_s = f64::from(state.voice.settings().get().params().hop_s);
            let main_view = state.viewmode.main_view().get();
            // Intensity is always a spectrogram setting (shared by the XForm view) —
            // the XForm toggle reuses the Spectrogram menu's intensity sliders.
            let ((spect_floor, spect_range), spect_gamma, spect_gain) = (
                state.spect_floor_range(),
                state.spect.gamma().get(),
                state.spect.gain_db().get(),
            );
            let debug_tiles = state.spect.debug_tiles().get();
            // The Abstract view is drawn over a grey spectrogram of the recording's
            // own sound, so XForm and the line are left out.
            let abstract_on = main_view == MainView::Abstract;
            state.viewmode.abstract_off().track();
            state.viewmode.abstract_hears().track();
            let line_on = state.spect.loudest_freq_line().get() && !abstract_on;
            // Display-affecting checkbox subscriptions
            // XForm's gain (computed in an Effect of app.rs).
            let (display_boost, display_auto_gain) = xform_picture::gain(state);
            let _display_eq = state.display.eq().get();
            let _display_noise_filter = state.display.noise_filter().get();
            let _f_freq_lo = state.filter.freq_low().get();
            let _f_freq_hi = state.filter.freq_high().get();
            let _f_db_below = state.filter.db_below().get();
            let _f_db_selected = state.filter.db_selected().get();
            let _f_db_harmonics = state.filter.db_harmonics().get();
            let _f_db_above = state.filter.db_above().get();
            let _f_band_mode = state.filter.band_mode().get();
            let _nr_enabled = state.noise_reduce.enabled().get();
            let _nr_strength = state.noise_reduce.strength().get();
            let _nr_floor_v = state.noise_reduce.floor().get();
            // Display DSP filter subscriptions
            let _dsp_enabled = state.display.xform_enabled().get();
            let _dsp_nr = state.display.filter_nr().get();
            let _dsp_eq = state.display.filter_eq().get();
            let _dsp_notch = state.display.filter_notch().get();
            let _dsp_gain = state.display.filter_gain().get();
            let _dsp_auto_floor = state.display.auto_noise_floor().get();
            let _dsp_transform = state.display.transform().get();
            let _dsp_decimate = state.display.decimate_effective().get();
            let annotation_store = state.annotations.store().get();
            let selected_annotation_ids = state.annotations.selected_ids().get();
            let annotation_hover_handle = state.annotations.hover_handle().get();
            let annotations_visible = state.annotations.visible().get();
            let active_focus = state.interaction.active_focus().get();
            let _timeline = state.timeline.active().get(); // trigger redraw on timeline change
            pre_rendered.track();
            // Re-read canvas dimensions when sidebar layout changes
            let _sidebar = state.panels.left_collapsed().get();
            let _sidebar_width = state.panels.left_width().get();
            let _rsidebar = state.panels.right_collapsed().get();
            let _rsidebar_width = state.panels.right_width().get();
            let clean_view = state.viewmode.clean_view().get();
            let shown_3d = crate::view_3d::shown(state);
            // In 3D the source layers are drawn on this canvas. In the flat
            // view they have a canvas and an Effect of their own.
            let layers_3d = shown_3d
                .then(|| crate::source_layers::overlay::wanted(state))
                .flatten();
            let layers_on = crate::source_layers::overlay::on(state);
            let behind_layers =
                (shown_3d && layers_on).then(|| crate::source_layers::background(state));
            // In the flat view the layers cover this canvas, so the marks go
            // on a canvas above them.
            let marks_canvas = (layers_on && !shown_3d)
                .then(|| marks_canvas_ref.get())
                .flatten();
            let _tilt_3d = state.spect.tilt_3d().get();
            let _height_3d = state.spect.height_3d().get();
            let _see_through_3d = state.spect.see_through_3d().get();
            let _front_opacity_3d = state.spect.front_opacity_3d().get();

            // Coalesce to one paint per animation frame. Every run above subscribed
            // to its signals (cheap); only a gate-driven run falls through to draw.
            // A real trigger schedules a single rAF (deduped by `raf_pending`) that
            // sets `should_draw` and bumps `redraw_gate`, re-running this Effect to
            // paint with the latest values. Multiple triggers between frames collapse
            // into that one draw.
            if should_draw.get_value() {
                should_draw.set_value(false);
            } else {
                if !raf_pending.get_value() {
                    raf_pending.set_value(true);
                    if let (Some(f), Some(w)) = (raf_fn.get_value(), web_sys::window()) {
                        let _ = w.request_animation_frame(&f);
                    }
                }
                return;
            }

            let Some(canvas_el) = canvas_ref.get() else {
                return;
            };
            let canvas: &HtmlCanvasElement = canvas_el.as_ref();

            // Measure the parent .chart-stage, not the canvas itself. In nested
            // flex-column/flex-row layouts, `height: 100%` on the canvas can fail
            // to resolve (the flex chain doesn't always provide a definite height
            // for %-based children), in which case the canvas falls back to its
            // intrinsic dimensions and produces a rect that's smaller than the
            // visible container. The parent's box is flex-sized correctly.
            let (display_w, display_h) = match canvas.parent_element() {
                Some(parent) => {
                    let r = parent.get_bounding_client_rect();
                    (r.width() as u32, r.height() as u32)
                }
                None => {
                    let r = canvas.get_bounding_client_rect();
                    (r.width() as u32, r.height() as u32)
                }
            };
            if display_w == 0 || display_h == 0 {
                return;
            }
            if canvas.width() != display_w || canvas.height() != display_h {
                canvas.set_width(display_w);
                canvas.set_height(display_h);
            }
            // Keep overview in sync with actual canvas width — guarded so a redraw
            // doesn't churn canvas_width subscribers every frame (the ResizeObserver
            // above keeps it fresh on layout changes; this is just a fallback).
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

            // In 3D the spectrogram goes to a canvas of its own, in grey, and what is
            // drawn over it to another: see `view_3d`.
            let floor_3d = crate::view_3d::floor(state, display_w as f64, display_h as f64);
            let height_3d = state.spect.height_3d().get();
            let canvases_3d = floor_3d.as_ref().and_then(crate::view_3d::canvases);
            let in_3d = canvases_3d.is_some();
            let _height_picture = in_3d.then(spectrogram_renderer::height_picture);
            // From here on `ctx` is for what is drawn over the spectrogram.
            let (base_ctx, ctx) = match canvases_3d {
                Some(c) => {
                    ctx.clear_rect(0.0, 0.0, display_w as f64, display_h as f64);
                    (c.level, c.marks)
                }
                None => {
                    let marks =
                        marks_canvas.and_then(|c| cleared_context(&c, display_w, display_h));
                    (ctx.clone(), marks.unwrap_or(ctx))
                }
            };
            let _flat_labels =
                floor_3d.and_then(|floor| crate::view_3d::flat_labels(floor, display_w, display_h));

            let files = state.library.files().get_untracked();
            let timeline = state.timeline.active().get_untracked();
            let idx = if timeline.is_some() {
                None
            } else {
                state.library.current_index().get_untracked()
            };

            // In timeline mode, the frequency range and resolution defaults come
            // from the clip whose file has the highest sample rate.
            let primary_file_idx = if let Some(ref tl) = timeline {
                tl.primary_segment().map(|s| s.file_index)
            } else {
                idx
            };
            // Check for active waterfall early — when active, use waterfall
            // parameters so listening/recording works identically with or without
            // a file open.
            let waterfall_active = state.live_view_shown();

            let (time_res, original_max_freq) = if waterfall_active {
                (
                    crate::canvas::live_waterfall::time_resolution(),
                    crate::canvas::live_waterfall::max_freq(),
                )
            } else {
                let tr = primary_file_idx
                    .and_then(|i| files.get(i))
                    .map(|f| f.spectrogram.time_resolution)
                    .unwrap_or(1.0);
                let mf = primary_file_idx
                    .and_then(|i| files.get(i))
                    .map(|f| f.spectrogram.max_freq)
                    .unwrap_or(96_000.0);
                (tr, mf)
            };
            let scroll = crate::viewport::whole_px_scroll(scroll, zoom / time_res);
            let view = Some((scroll, zoom, min_display_freq, max_display_freq));
            if layers_on && layers_view.get_untracked() != view {
                layers_view.set(view);
            }
            let scroll_col = scroll / time_res;
            // The spectrogram itself. In 3D it goes on past both sides of the view, by
            // whole pixels.
            let side = floor_3d.filter(|_| in_3d).map_or(0.0, |floor| floor.side());
            let base_w = display_w as f64 + 2.0 * side;
            let base_scroll = scroll - side * time_res / zoom;
            let base_col = base_scroll / time_res;
            let base_time = base_w / zoom * time_res;
            let xform = PictureXform::of_view_now(state);
            let decim_effective = xform.resample;
            let original_sample_rate = primary_file_idx
                .and_then(|i| files.get(i))
                .map(|f| f.spectrogram.sample_rate)
                .unwrap_or(192_000);
            let file_max_freq = if waterfall_active {
                original_max_freq
            } else {
                xform_picture::tiles_top(original_max_freq, original_sample_rate, decim_effective)
            };
            let max_freq = max_display_freq.unwrap_or(file_max_freq).min(file_max_freq);
            let min_freq = min_display_freq.unwrap_or(0.0);
            let freq_crop_lo = min_freq / file_max_freq;
            let freq_crop_hi = (max_freq / file_max_freq).min(1.0);

            // In viewport-zoom Resonators mode, tiles don't cover [0, file_max_freq].
            // Their frequency axis is the committed `resonator_viewport_range`,
            // so blitting needs a different (fc_lo, fc_hi) — expressed as
            // fractions of the tile's own range — to map tile rows to canvas y.
            let resonator_tile_range = if main_view == MainView::Resonators {
                state.resonator.viewport_range().get()
            } else {
                None
            };
            let (reson_freq_crop_lo, reson_freq_crop_hi) =
                if let Some((tlo, thi)) = resonator_tile_range {
                    let span = (thi - tlo).max(1.0);
                    let lo = ((min_freq - tlo) / span).clamp(-1.0, 2.0);
                    let hi = ((max_freq - tlo) / span).clamp(-1.0, 2.0);
                    (lo, hi)
                } else {
                    (freq_crop_lo, freq_crop_hi)
                };

            // --- Normal spectrogram mode ---

            // Build colormap
            let colormap = if flow_on || abstract_on {
                ColormapMode::Uniform(Colormap::Greyscale)
            } else {
                xform_picture::colours(
                    colormap_pref,
                    hfr_enabled.then_some((hfr_colormap_pref, (band_ff_lo, band_ff_hi))),
                    file_max_freq,
                    xform.on,
                )
            };
            let colormap_3d = colormap;
            let colormap = if in_3d {
                ColormapMode::Uniform(Colormap::Greyscale)
            } else {
                colormap
            };

            // Timeline or single-file duration and rendering setup
            let duration = if waterfall_active {
                crate::canvas::live_waterfall::total_columns() as f64 * time_res
            } else if let Some(ref tl) = timeline {
                tl.total_duration_secs
            } else {
                idx.and_then(|i| files.get(i))
                    .map(|f| f.audio.duration_secs)
                    .unwrap_or(0.0)
            };
            let visible_time = (display_w as f64 / zoom) * time_res;

            if let (true, Some(layers)) = (in_3d, &layers_3d) {
                let view = crate::source_layers::overlay::View {
                    width: base_w,
                    height: display_h as f64,
                    scroll: base_scroll,
                    zoom,
                    time_res,
                    min_display: min_display_freq,
                    max_display: max_display_freq,
                };
                crate::view_3d::from_left_end(&ctx, side, || {
                    crate::source_layers::overlay::draw(state, &ctx, layers, &view);
                });
            }

            // The time strip below is right for the front edge of the 3D
            // surface only, so its ticks go on as lines to the back.
            if in_3d && !state.viewmode.clean_view().get_untracked() {
                let time_scale = crate::heard_axis::heard_axis_untracked(&state)
                    .filter(|h| h.scales_time())
                    .map_or(1.0, |h| h.time_scale);
                ctx.set_fill_style_str("rgba(255, 255, 255, 0.22)");
                for x in crate::canvas::time_markers::labelled_ticks_x(
                    base_scroll,
                    base_time,
                    base_w,
                    duration,
                    time_scale,
                ) {
                    ctx.fill_rect(x - side - 0.75, 0.0, 1.5, display_h as f64);
                }
            }

            // In timeline mode, use primary segment for ref_db/auto-gain/debug;
            // in single-file mode, use the current file index.
            let effective_idx = if timeline.is_some() {
                primary_file_idx
            } else {
                idx
            };
            let file = effective_idx.and_then(|i| files.get(i));
            // The time the preview covers, for drawing it where tiles are
            // missing. A streamed file's preview is only its first 30 s or so.
            let preview_duration = file.and_then(|f| f.preview_secs()).unwrap_or(duration);
            let total_cols = file
                .map(|f| {
                    let tc = f.spectrogram.total_columns;
                    if tc > 0 {
                        tc
                    } else {
                        f.spectrogram.columns.len()
                    }
                })
                .unwrap_or(0);
            // 0: no file. Ids begin at 1.
            let file_id_val = file.map_or(0, |f| f.id);
            if timeline.is_none() && !waterfall_active && total_cols > 0 {
                let after_stop = if is_playing {
                    state.view.pre_play_scroll().get_untracked() / time_res - side / zoom
                } else {
                    base_col
                };
                let width = base_w / zoom.max(1e-9);
                crate::canvas::tile_work::note_shown(file_id_val, base_col, after_stop, width);
            }

            // Tiles are converted to dBFS as they are drawn (0 dB = a full-scale
            // tone at any FFT size), so brightness doesn't depend on the file's
            // content or on how much has loaded. With XForm's gain on Auto,
            // `display_boost` has the gain for the file's peak.
            let display_settings = SpectDisplaySettings {
                floor_db: spect_floor,
                range_db: spect_range,
                gamma: spect_gamma,
                gain_db: spect_gain + display_boost,
                smear_tint: state.spect.smear().get() == crate::state::SmearShown::Rose,
            };

            // ── Live waterfall rendering (recording / listening) ──
            // When the waterfall is active, render directly from it and skip the
            // tile-based pipeline entirely.
            let live_data_cols = state.mic.live_data_cols().get_untracked();

            // The formants in 3D.
            let mut balls = Vec::new();
            let base_drawn = if waterfall_active {
                // Use waterfall's own time_res and max_freq for correct viewport mapping
                let wf_time_res = crate::canvas::live_waterfall::time_resolution();
                let wf_max_freq = crate::canvas::live_waterfall::max_freq();
                let wf_scroll_col = base_scroll / wf_time_res;
                let wf_freq_crop_lo = min_freq / wf_max_freq;
                let wf_freq_crop_hi = (max_display_freq.unwrap_or(wf_max_freq).min(wf_max_freq)
                    / wf_max_freq)
                    .min(1.0);

                // The waterfall draws raw FFT magnitudes, so its reference is in
                // the same raw dB: a full-scale tone at its FFT size, or its
                // running max with auto-gain on.
                let wf_fixed_ref_db = oversample_core::dsp::spectrum_level::full_scale_db(
                    crate::canvas::live_waterfall::fft_size(),
                );
                let wf_ref_db = if display_auto_gain {
                    let max_mag = crate::canvas::live_waterfall::get_max_magnitude();
                    if max_mag > 0.0 {
                        20.0 * max_mag.log10()
                    } else {
                        wf_fixed_ref_db
                    }
                } else {
                    wf_fixed_ref_db
                };
                let wf_display_settings = SpectDisplaySettings {
                    floor_db: spect_floor,
                    range_db: spect_range,
                    gamma: spect_gamma,
                    gain_db: spect_gain - wf_ref_db + display_boost,
                    smear_tint: false,
                };

                {
                    let rendered = crate::canvas::live_waterfall::render_viewport(
                        &base_ctx,
                        base_w,
                        display_h as f64,
                        wf_scroll_col,
                        zoom,
                        wf_freq_crop_lo,
                        wf_freq_crop_hi,
                        &wf_display_settings,
                        colormap,
                        live_data_cols,
                        !in_3d && !abstract_on,
                    );
                    if !rendered {
                        // No waterfall data yet — clear to black so the old file's
                        // spectrogram doesn't remain visible.
                        base_ctx.set_fill_style_str("#000");
                        base_ctx.fill_rect(0.0, 0.0, base_w, display_h as f64);
                    }
                    rendered
                }
            } else {
                // Pre-compute per-frequency dB adjustments for display EQ / noise filter
                let tile_height = state.spect.fft_mode().get_untracked().max_fft_size() / 2 + 1;
                let freq_adjustments = compute_freq_adjustments(&state, file_max_freq, tile_height);

                // Render base spectrogram.
                // Priority: timeline | flow tiles | normal tiles > pre_rendered > preview > black
                if let Some(tl) = timeline.as_ref() {
                    // ── Timeline mode: render each visible segment ──
                    crate::canvas::tile_work::forget_view();
                    let draw = crate::components::spectrogram_timeline::TimelineDraw {
                        state,
                        timeline: tl,
                        files: &files,
                        display_w: base_w,
                        display_h: display_h as f64,
                        scroll: base_scroll,
                        zoom,
                        time_res,
                        visible_time: base_time,
                        min_freq,
                        max_freq,
                        file_max_freq,
                        freq_crop_lo,
                        freq_crop_hi,
                        waterfall_active,
                        decim_effective,
                        main_view,
                        line_on,
                        is_playing,
                        colormap,
                        display_settings: &display_settings,
                        freq_adjustments: freq_adjustments.as_deref(),
                        disposed: &disposed,
                        cell_edges: !in_3d && !abstract_on,
                    };
                    crate::view_3d::from_left_end(&ctx, side, || {
                        crate::components::spectrogram_timeline::draw_timeline(
                            &base_ctx, &ctx, &draw,
                        )
                    })
                } else if flow_on && total_cols > 0 {
                    // Flow mode (includes phase coherence): composite dB+shift tiles at render time
                    let ig = state.flow.intensity_gate().get_untracked();
                    let mg = state.flow.gate().get_untracked();
                    let op = 1.0_f32; // opacity consolidated into color gain
                    let sg = state.flow.shift_gain().get_untracked();
                    let cg = state.flow.color_gamma().get_untracked();
                    let algo = state.spect.display().get_untracked().flow_algo();
                    let flow_scheme = state.flow.color_scheme().get_untracked();
                    let flow_render_mode = spectrogram_renderer::TileRenderMode::Flow {
                        intensity_gate: ig,
                        flow_gate: mg,
                        opacity: op,
                        shift_gain: sg,
                        color_gamma: cg,
                        algo,
                        scheme: flow_scheme,
                    };
                    let drawn = spectrogram_renderer::blit_tiles_viewport(
                        &base_ctx,
                        base_w,
                        display_h as f64,
                        file_id_val,
                        total_cols,
                        base_col,
                        zoom,
                        freq_crop_lo,
                        freq_crop_hi,
                        flow_render_mode,
                        &display_settings,
                        freq_adjustments.as_deref(),
                        file.and_then(|f| f.preview.as_ref()),
                        base_scroll,
                        base_time,
                        preview_duration,
                        spectrogram_renderer::TileSource::Flow,
                        !in_3d,
                    );

                    // Schedule missing flow tiles
                    crate::canvas::tile_scheduler::schedule_flow_tiles(
                        state,
                        file_id_val,
                        total_cols,
                        base_col,
                        zoom,
                        base_w,
                        algo,
                    );

                    drawn
                } else if !flow_on && total_cols > 0 {
                    // Normal / reassignment / resonator tile-based rendering.
                    let resonators_on = main_view == MainView::Resonators;
                    let ideal_lod_for_source = crate::canvas::tile_cache::select_lod(zoom);
                    let tile_source = if resonators_on {
                        spectrogram_renderer::TileSource::Resonators
                    } else {
                        spectrogram_renderer::TileSource::Normal
                    };
                    // Skip preview fallback when xform/decimation/resonators is active
                    // (preview shows the original untransformed FFT).
                    let xform_on = xform.mode;
                    let preview_ref = if xform_on || decim_effective > 0 || resonators_on {
                        None
                    } else {
                        file.and_then(|f| f.preview.as_ref())
                    };
                    // Viewport-zoom resonator tiles cover [tile_lo, tile_hi] rather
                    // than [0, file_max_freq], so pass the tile-relative fractions.
                    let (blit_fc_lo, blit_fc_hi) =
                        if resonators_on && resonator_tile_range.is_some() {
                            (reson_freq_crop_lo, reson_freq_crop_hi)
                        } else {
                            (freq_crop_lo, freq_crop_hi)
                        };
                    let drawn = spectrogram_renderer::blit_tiles_viewport(
                        &base_ctx,
                        base_w,
                        display_h as f64,
                        file_id_val,
                        total_cols,
                        base_col,
                        zoom,
                        blit_fc_lo,
                        blit_fc_hi,
                        spectrogram_renderer::TileRenderMode::Spectrogram(colormap),
                        &display_settings,
                        freq_adjustments.as_deref(),
                        preview_ref,
                        base_scroll,
                        base_time,
                        preview_duration,
                        tile_source,
                        // In 3D the picture is the surface's heights.
                        !in_3d && !abstract_on,
                    );

                    // Reassignment: the main-frequency line over the plain
                    // tiles. It is measured on the original audio, so it is
                    // left off when XForm or decimation changes the tiles.
                    if line_on
                        && !resonators_on
                        && !xform_on
                        && decim_effective == 0
                        && ideal_lod_for_source > 1
                    {
                        if let Some(vg) = crate::canvas::tile_blit::ViewportGeometry::new(
                            base_w,
                            display_h as f64,
                            total_cols,
                            base_col,
                            zoom,
                            freq_crop_lo,
                            freq_crop_hi,
                        ) {
                            let line = crate::canvas::reassign_line::LineView {
                                file_id: file_id_val,
                                lod: vg.ideal_lod,
                                first_tile: vg.first_tile,
                                last_tile: vg.last_tile,
                                scroll_s: base_scroll,
                                px_per_sec: zoom / time_res,
                                min_freq,
                                max_freq,
                                width: base_w,
                                height: display_h as f64,
                            };
                            crate::view_3d::from_left_end(&ctx, side, || {
                                crate::canvas::reassign_line::draw_main_frequency_line(&ctx, &line);
                            });
                        }
                    }

                    // Tile work is sliced more finely while the view
                    // moves, and the tiles in view are computed first.
                    crate::canvas::tile_work::note_view(
                        file_id_val,
                        crate::canvas::tile_cache::select_lod(zoom),
                        base_col,
                        base_col + base_w / zoom.max(1e-9),
                    );
                    // Schedule missing tiles for the active source.
                    if resonators_on {
                        crate::canvas::tile_scheduler::schedule_resonator_tiles(
                            state,
                            file_id_val,
                            total_cols,
                            base_col,
                            zoom,
                            base_w,
                            true,
                        );
                    } else {
                        crate::canvas::tile_scheduler::schedule_normal_tiles(
                            state,
                            file_id_val,
                            total_cols,
                            base_col,
                            zoom,
                            base_w,
                            time_res,
                            is_playing,
                            // The line is left off with XForm or decimation.
                            line_on && !xform_on && decim_effective == 0,
                            crate::canvas::tile_scheduler::TilesFor::MainView,
                            &disposed,
                        );
                    }

                    drawn
                } else if pre_rendered.with_untracked(|pr| pr.is_some()) {
                    // Small file with columns in memory — use monolithic pre_rendered
                    pre_rendered.with_untracked(|pr| {
                        if let Some(rendered) = pr {
                            spectrogram_renderer::blit_viewport(
                                &base_ctx,
                                rendered,
                                base_w,
                                display_h as f64,
                                base_col,
                                zoom,
                                freq_crop_lo,
                                freq_crop_hi,
                                colormap,
                            );
                        }
                    });
                    true
                } else if let Some(pv) = file.and_then(|f| f.preview.as_ref()) {
                    spectrogram_renderer::blit_preview_as_background(
                        &base_ctx,
                        pv,
                        base_w,
                        display_h as f64,
                        base_scroll,
                        base_time,
                        preview_duration,
                        freq_crop_lo,
                        freq_crop_hi,
                        colormap,
                    );
                    true
                } else {
                    base_ctx.set_fill_style_str("#000");
                    base_ctx.fill_rect(0.0, 0.0, base_w, display_h as f64);
                    false
                }
            }; // end of waterfall-or-tile if/else

            if abstract_on {
                let px_per_s = zoom / time_res;
                let place = abstract_view::Place {
                    start_x: -scroll * px_per_s,
                    left: 0.0,
                    right: display_w as f64,
                    top: 0.0,
                    height: display_h as f64,
                    px_per_s,
                    min_freq,
                    max_freq,
                };
                abstract_view::begin();
                if waterfall_active {
                    abstract_view::draw_live(state, &base_ctx, place);
                } else if let Some(tl) = &timeline {
                    abstract_view::draw_timeline(state, &base_ctx, tl, &files, place);
                } else {
                    abstract_view::draw_file(state, &base_ctx, file, place);
                }
            }

            // Tile debug overlay (drawn on top of tiles, under other overlays)
            if debug_tiles {
                if let Some(ref tl) = timeline {
                    // Timeline mode: draw debug overlay per segment
                    let px_per_sec = zoom / time_res;
                    let visible_start = scroll;
                    let visible_end = scroll + visible_time;
                    for seg in tl.segments_in_range(visible_start, visible_end) {
                        let seg_file = match files.get(seg.file_index) {
                            Some(f) => f,
                            None => continue,
                        };
                        let seg_time_res = seg_file.spectrogram.time_resolution;
                        let seg_tc = {
                            let tc = seg_file.spectrogram.total_columns;
                            if tc > 0 {
                                tc
                            } else {
                                seg_file.spectrogram.columns.len()
                            }
                        };
                        if seg_tc == 0 {
                            continue;
                        }
                        let seg_canvas_start = (seg.timeline_offset_secs - scroll) * px_per_sec;
                        let seg_canvas_end =
                            ((seg.timeline_offset_secs + seg.duration_secs) - scroll) * px_per_sec;
                        let clip_left = seg_canvas_start.max(0.0);
                        let clip_right = seg_canvas_end.min(display_w as f64);
                        if clip_left >= clip_right {
                            continue;
                        }
                        let file_scroll = (scroll - seg.timeline_offset_secs).max(0.0);
                        let file_scroll_col = file_scroll / seg_time_res;
                        let seg_zoom = px_per_sec * seg_time_res;
                        ctx.save();
                        ctx.begin_path();
                        ctx.rect(clip_left, 0.0, clip_right - clip_left, display_h as f64);
                        ctx.clip();
                        ctx.translate(clip_left, 0.0).unwrap_or(());
                        spectrogram_renderer::draw_tile_debug_overlay(
                            &ctx,
                            clip_right - clip_left,
                            display_h as f64,
                            seg_file.id,
                            seg_tc,
                            file_scroll_col,
                            seg_zoom,
                            debug_tile_kind(state, flow_on, main_view),
                        );
                        ctx.restore();
                    }
                } else if total_cols > 0 {
                    spectrogram_renderer::draw_tile_debug_overlay(
                        &ctx,
                        display_w as f64,
                        display_h as f64,
                        file_id_val,
                        total_cols,
                        scroll_col,
                        zoom,
                        debug_tile_kind(state, flow_on, main_view),
                    );
                }
            }

            // Step 2: Draw overlays on top of the base spectrogram
            if base_drawn && !clean_view {
                // The HET overlay and its handles: the app's HET settings.
                let show_het = het_interacting || playback_mode == PlaybackMode::Heterodyne;
                // The labels: what is heard, or the app's HET while its rows
                // are under the pointer.
                let app_het = |after| match ssb_bands {
                    Some(bands) => FreqShiftMode::HetComb { bands, after },
                    None => FreqShiftMode::Heterodyne {
                        carrier_hz: het_freq,
                        after,
                    },
                };
                let shift_mode = if het_interacting {
                    app_het(het_after)
                } else if heard.mode == PlaybackMode::Heterodyne {
                    match heard.het_carrier_hz {
                        // A play button's own HET: one carrier, nothing added.
                        Some(carrier_hz) => FreqShiftMode::Heterodyne {
                            carrier_hz,
                            after: heard.map.scale,
                        },
                        None => app_het(heard.map.scale),
                    }
                } else if heard.map.is_none() {
                    FreqShiftMode::None
                } else {
                    FreqShiftMode::All(heard.map)
                };

                let (adl2, adh2) = match (axis_drag_start, axis_drag_current) {
                    (Some(a), Some(b)) => (Some(a.min(b)), Some(a.max(b))),
                    _ => (None, None),
                };
                let band_ff_drag_active2 = matches!(
                    spec_drag,
                    Some(SpectrogramHandle::BandFfUpper)
                        | Some(SpectrogramHandle::BandFfLower)
                        | Some(SpectrogramHandle::BandFfMiddle)
                );
                // Only pass BandFF range to markers when HFR is on (or during axis drag which is
                // handled separately by axis_drag_lo/hi). This prevents color bands from showing
                // for a hidden/inactive BandFF range.
                let (marker_band_ff_lo, marker_band_ff_hi) = if hfr_enabled || band_ff_drag_active2
                {
                    (band_ff_lo, band_ff_hi)
                } else {
                    (0.0, 0.0)
                };
                // The current file's heterodyne detector tuning, for the
                // axis hover labels. Not under XForm, whose display shows
                // transformed audio, in timeline mode (no current file: `idx`
                // is None) or over the live waterfall.
                let tuned_hz = if xform.on || waterfall_active {
                    None
                } else {
                    idx.and_then(|i| files.get(i))
                        .and_then(|f| f.heterodyne_hint.as_ref())
                        .and_then(|h| h.tuned_hz)
                };
                let marker_state = FreqMarkerState {
                    mouse_freq,
                    mouse_in_label_area: mouse_freq.is_some() && mouse_cx < LABEL_AREA_WIDTH,
                    label_hover_opacity: label_opacity,
                    file_max_freq,
                    axis_drag_lo: adl2,
                    axis_drag_hi: adh2,
                    band_ff_drag_active: band_ff_drag_active2,
                    band_ff_lo: marker_band_ff_lo,
                    band_ff_hi: marker_band_ff_hi,
                    band_ff_handles_active: spec_hover.is_some() || spec_drag.is_some(),
                    shield_style: state.viewmode.shield_style().get_untracked(),
                    tuned_hz,
                    heard_caption: None,
                };

                // When xform/decim is on, adjust marker state: right-side labels, hide focus handles
                let marker_state = if xform.on || decim_effective > 0 {
                    FreqMarkerState {
                        mouse_in_label_area: mouse_freq.is_some()
                            && mouse_cx > (display_w as f64 - LABEL_AREA_WIDTH),
                        band_ff_lo: 0.0,
                        band_ff_hi: 0.0,
                        band_ff_drag_active: false,
                        band_ff_handles_active: false,
                        ..marker_state
                    }
                } else {
                    marker_state
                };
                // No frequency numbers over the picture: the sibling
                // <BandGutter/> gives the picture's scale, zoomed or not, and
                // its thin bar shows which part of the range is in view.
                // (Numbers drawn here as well, beside a strip of other
                // numbers, gave two scales side by side.) The axis is drawn
                // only for the transform/decimation label column, on the
                // right, whose picture can have a scale of its own.
                // Note: hovering near the gutter no longer pops up the freq
                // markers/values/het-conversions when the whole range is
                // shown — that hover readout was removed as no longer needed.
                let vertically_zoomed = {
                    let nyq = file_max_freq;
                    let lo = min_display_freq.unwrap_or(0.0);
                    let hi = max_display_freq.unwrap_or(nyq);
                    lo > 1.0 || (nyq - hi).abs() > 1.0
                };
                let show_freq_axis = xform.on || decim_effective > 0;
                // Zoomed, the hover readout stays: with the pointer over the
                // picture's left edge (`LABEL_AREA_WIDTH`) the labels fade in
                // with their unit, the HET/TE/PS conversions ("50 kHz → 5 kHz")
                // and, for a tuned heterodyne recording, the call frequencies
                // ("10 → 21.9 or 41.9 kHz"). They sit at the strip's heights.
                let hover_freq_axis = !show_freq_axis && vertically_zoomed && label_opacity > 0.001;
                // Under XForm with TE the picture is the recording's own and
                // the axis gives the frequencies heard: every frequency handed
                // to the axis is scaled, so its steps are round heard values.
                let heard = crate::heard_axis::heard_axis_untracked(&state);
                // Under XForm with PS the picture is of the audio heard: the
                // axis is marked as heard values and not scaled.
                let axis_scale = heard.map_or(1.0, |h| h.label_scale());
                let marker_state = match heard {
                    Some(h) => FreqMarkerState {
                        mouse_freq: marker_state.mouse_freq.map(|f| f * axis_scale),
                        file_max_freq: marker_state.file_max_freq * axis_scale,
                        axis_drag_lo: marker_state.axis_drag_lo.map(|f| f * axis_scale),
                        axis_drag_hi: marker_state.axis_drag_hi.map(|f| f * axis_scale),
                        heard_caption: Some(h.freq_caption()),
                        ..marker_state
                    },
                    None => marker_state,
                };
                // The overlays below are placed by frequency. A timeline whose
                // clips are on several rows gets them once per row: each row
                // has the whole frequency range. One row is the whole view.
                let overlay_rows: Vec<(f64, f64)> = {
                    let row_count = timeline.as_ref().map_or(1, |tl| tl.row_count);
                    (0..row_count)
                        .map(|row| crate::timeline::row_rect(row, row_count, display_h as f64))
                        .collect()
                };
                for &(row_top, row_height) in &overlay_rows {
                    ctx.save();
                    ctx.begin_path();
                    let (left, right) = crate::view_3d::across(display_w as f64);
                    ctx.rect(left, row_top, right - left, row_height);
                    ctx.clip();
                    let _ = ctx.translate(0.0, row_top);
                    // Inside the loop `display_h` is the row's height.
                    let display_h = row_height;
                    if show_freq_axis || hover_freq_axis {
                        if hover_freq_axis {
                            ctx.set_global_alpha(label_opacity.clamp(0.0, 1.0));
                        }
                        spectrogram_renderer::draw_freq_markers(
                            &ctx,
                            min_freq * axis_scale,
                            max_freq * axis_scale,
                            display_h as f64,
                            display_w as f64,
                            if xform.on {
                                FreqShiftMode::None
                            } else {
                                shift_mode
                            },
                            &marker_state,
                            het_cutoff,
                            xform.on,
                        );
                        ctx.set_global_alpha(1.0);
                    }

                    // Time scale moved out of the canvas — it now lives in the
                    // <TimeGutter/> strip below, which keeps the bottom rows of
                    // the spectrogram readable for low frequencies.

                    let box_view = crate::canvas::overlays::BoxView {
                        min_freq,
                        max_freq,
                        scroll_offset: scroll,
                        time_resolution: time_res,
                        zoom,
                        canvas_width: display_w as f64,
                        canvas_height: display_h as f64,
                    };
                    // One label placer for every kind of box in this frame, so
                    // their labels keep clear of each other. Labels stay under
                    // the species strip, and under the train line along the top.
                    let mut box_labels = crate::canvas::overlays::BoxLabels::new(
                        species_strip
                            .as_ref()
                            .map_or(0.0, SpeciesStrip::height)
                            .max(4.0),
                        display_w as f64,
                    );
                    // Call detection overlay, for the file and channels the calls
                    // came from.
                    // Also under the classifiers with `MethodInfo::call_boxes`
                    // (BattyBirdNET), so each call box sits under the species
                    // label of its window; BirdNET and Perch (mostly not bats)
                    // hide them.
                    // The call hovered in the list is drawn also with the boxes
                    // switched off.
                    if (detection_overlay || hovered_detection.is_some())
                        && match detection_method.kind() {
                            crate::state::MethodKind::Off => false,
                            crate::state::MethodKind::Inbuilt
                            | crate::state::MethodKind::Combined => true,
                            crate::state::MethodKind::Classifier(m) => {
                                use crate::classifier::MethodFacts;
                                m.info().call_boxes
                            }
                        }
                        && detection_file.is_some()
                        && detection_file == state.current_file_id()
                    {
                        state.call_detection.detected().with_untracked(|calls| {
                            state.call_detection.trains().with_untracked(|trains| {
                                spectrogram_renderer::draw_calls(
                                    &ctx,
                                    calls,
                                    trains,
                                    species_strip.as_ref().and_then(|s| s.windows.as_deref()),
                                    selected_detection,
                                    hovered_detection,
                                    !detection_overlay,
                                    detection_method == crate::state::DetectionMethod::Combined,
                                    &calls_as_noise.read_untracked(),
                                    box_groups.read_untracked().as_deref(),
                                    &box_view,
                                    &mut box_labels,
                                );
                            })
                        });
                    }
                    if detection_overlay {
                        bird_boxes.with_untracked(|boxes| {
                            use crate::classifier::boxes as bb;
                            spectrogram_renderer::draw_bird_boxes(
                                &ctx,
                                boxes,
                                bird_box_focus,
                                &bb::card_first,
                                &box_view,
                                &mut box_labels,
                            );
                        });
                        labelled_boxes.with_untracked(|boxes| {
                            spectrogram_renderer::draw_labelled_boxes(
                                &ctx,
                                boxes,
                                &box_view,
                                &mut box_labels,
                            );
                        });
                        if let Some(strip) = &species_strip {
                            for (row, spans) in strip.rows.iter().enumerate() {
                                spectrogram_renderer::draw_species_strip(
                                    &ctx,
                                    spans,
                                    strip.selected,
                                    row as f64 * spectrogram_renderer::SPECIES_STRIP_H,
                                    scroll,
                                    time_res,
                                    zoom,
                                    display_w as f64,
                                    display_h as f64,
                                );
                            }
                        }
                    }

                    if low_gain_shown {
                        low_gain_boxes.with_untracked(|boxes| {
                            spectrogram_renderer::draw_labelled_boxes(
                                &ctx,
                                boxes,
                                &box_view,
                                &mut box_labels,
                            );
                        });
                    }

                    let marks_view = || crate::canvas::voice_marks::MarksView {
                        scroll_s: scroll,
                        px_per_sec: zoom / time_res,
                        min_freq,
                        max_freq,
                        width: display_w as f64,
                        height: display_h as f64,
                        axis_width: if show_freq_axis {
                            LABEL_AREA_WIDTH
                        } else {
                            0.0
                        },
                    };

                    // The formant dots. They are off for XForm and decimated
                    // sound (`voice::StripShows`).
                    if let Some((pieces, counted)) = voice_marks.as_ref() {
                        let view = marks_view();
                        if let Some(path) = &voice_followed {
                            crate::canvas::voice_marks::dim_filtered_out(&ctx, path, &view);
                        }
                        balls = crate::canvas::voice_marks::draw_voice_marks(
                            &ctx,
                            pieces,
                            voice_hop_s,
                            counted.as_deref(),
                            &view,
                            crate::canvas::voice_marks::FormantDots::over(abstract_on || layers_on),
                        );
                    }

                    // The calls' paths and names.
                    if let Some((pieces, shown, others)) = call_marks.as_ref() {
                        let labelled: Vec<f64> = files
                            .get(idx.unwrap_or(usize::MAX))
                            .filter(|_| annotations_visible)
                            .and_then(|f| annotation_store.get(f.id))
                            .map(|set| crate::call_figures::labelled_at(set))
                            .unwrap_or_default();
                        crate::canvas::call_marks::draw_call_marks(
                            &ctx,
                            &crate::canvas::call_marks::CallMarks {
                                pieces,
                                rate: files
                                    .get(idx.unwrap_or(usize::MAX))
                                    .map_or(1, |f| f.audio.sample_rate),
                                others: *others,
                                labelled: &labelled,
                                shown: shown.as_deref(),
                            },
                            &marks_view(),
                        );
                    }

                    if let Some(pointed) = &pointed_figure {
                        crate::canvas::call_marks::draw_pointed(&ctx, pointed, &marks_view());
                    }

                    // Notch filter band markers
                    if notch_shown && !notch_bands.is_empty() {
                        spectrogram_renderer::draw_notch_bands(
                            &ctx,
                            min_freq,
                            max_freq,
                            display_h as f64,
                            display_w as f64,
                            &notch_bands,
                            notch_enabled,
                            notch_hovering,
                        );
                    }

                    // BandFF overlay (dim outside focus range) — skip in xform view
                    // During axis drag with HFR off, show the overlay using the drag range
                    // so the user gets visual feedback of their selection
                    let (overlay_lo, overlay_hi) = if band_ff_hi > band_ff_lo {
                        (band_ff_lo, band_ff_hi)
                    } else if let (Some(a), Some(b)) = (axis_drag_start, axis_drag_current) {
                        let lo = a.min(b);
                        let hi = a.max(b);
                        if hi - lo > 500.0 {
                            (lo, hi)
                        } else {
                            (0.0, 0.0)
                        }
                    } else {
                        (0.0, 0.0)
                    };
                    if overlay_hi > overlay_lo && !xform.on {
                        spectrogram_renderer::draw_band_ff_overlay(
                            &ctx,
                            overlay_lo,
                            overlay_hi,
                            min_freq,
                            max_freq,
                            display_h as f64,
                            display_w as f64,
                            spec_hover,
                            spec_drag,
                            state.status.is_mobile().get_untracked(),
                            active_focus == Some(crate::state::ActiveFocus::FrequencyFocus),
                            pointer_down,
                            mouse_freq,
                        );
                        if let Some(mark) = band_ff_mark {
                            spectrogram_renderer::draw_band_mark(
                                &ctx,
                                mark,
                                (overlay_lo, overlay_hi),
                                (min_freq, max_freq),
                                (display_w as f64, display_h as f64),
                            );
                        }
                    }

                    // Output frequency highlight (from HFR panel hover)
                    if let Some((hl_lo, hl_hi)) = output_freq_hl {
                        if hl_hi > hl_lo && !xform.on {
                            let ch = display_h as f64;
                            let freq_range = max_freq - min_freq;
                            if freq_range > 0.0 {
                                let y_top = ch * (1.0 - (hl_hi - min_freq) / freq_range);
                                let y_bot = ch * (1.0 - (hl_lo - min_freq) / freq_range);
                                // Semi-transparent blue band
                                ctx.set_fill_style_str("rgba(100, 180, 255, 0.15)");
                                ctx.fill_rect(left, y_top, right - left, y_bot - y_top);
                                // Edge lines
                                ctx.set_stroke_style_str("rgba(100, 180, 255, 0.5)");
                                ctx.set_line_width(1.0);
                                ctx.begin_path();
                                ctx.move_to(left, y_top);
                                ctx.line_to(right, y_top);
                                ctx.move_to(left, y_bot);
                                ctx.line_to(right, y_bot);
                                ctx.stroke();
                            }
                        }
                    }

                    // HET overlay (cyan lines on top, no dimming) — skip in xform view
                    if let (true, false, Some(bands)) = (show_het, xform.on, ssb_bands) {
                        spectrogram_renderer::draw_het_comb_overlay(
                            &ctx,
                            bands,
                            (min_freq, max_freq),
                            (display_w as f64, display_h as f64),
                            spec_drag.or(spec_hover),
                            het_interacting || het_settings_open,
                        );
                    } else if show_het && !xform.on {
                        let by_hand = !het_freq_auto || !het_cutoff_auto;
                        spectrogram_renderer::draw_het_overlay(
                            &ctx,
                            het_freq,
                            het_cutoff,
                            het_comb_count,
                            het_comb_spacing,
                            min_freq,
                            max_freq,
                            display_h as f64,
                            display_w as f64,
                            spec_hover,
                            spec_drag,
                            by_hand,
                        );
                    }

                    // Draw selection overlay
                    if let Some(sel) = selection {
                        spectrogram_renderer::draw_selection(
                            &ctx,
                            &sel,
                            min_freq,
                            max_freq,
                            scroll,
                            time_res,
                            zoom,
                            display_w as f64,
                            display_h as f64,
                        );
                        if dragging {
                            spectrogram_renderer::draw_harmonic_shadows(
                                &ctx,
                                &sel,
                                min_freq,
                                max_freq,
                                scroll,
                                time_res,
                                zoom,
                                display_w as f64,
                                display_h as f64,
                            );
                        }
                    }

                    // Draw saved annotation selections (skip in xform view or when hidden via toolbar toggle)
                    if !xform.on && annotations_visible {
                        if let Some(file_idx_val) = idx {
                            if let Some(set) = state
                                .file_id_at(file_idx_val)
                                .and_then(|id| annotation_store.get(id))
                            {
                                let hover_ref =
                                    annotation_hover_handle.as_ref().map(|(id, pos)| (id, *pos));
                                spectrogram_renderer::draw_annotations(
                                    &ctx,
                                    set,
                                    &selected_annotation_ids,
                                    hover_ref,
                                    min_freq,
                                    max_freq,
                                    scroll,
                                    time_res,
                                    zoom,
                                    display_w as f64,
                                    display_h as f64,
                                    state.status.is_mobile().get_untracked(),
                                    active_focus == Some(crate::state::ActiveFocus::Annotations),
                                    species_strip
                                        .as_ref()
                                        .filter(|_| detection_overlay)
                                        .map_or(0.0, SpeciesStrip::height),
                                );
                            }
                        }
                    }

                    // The regions an "Annotate Calls and Trains" choice would add,
                    // while the pointer or keyboard focus is on that choice.
                    if let Some(p) = annotate_preview.filter(|_| {
                        !xform.on
                            && detection_file.is_some()
                            && detection_file == state.current_file_id()
                    }) {
                        let regions = state.call_detection.detected().with_untracked(|calls| {
                            state.call_detection.trains().with_untracked(|trains| {
                                crate::call_annotations::plan_call_regions(
                                    calls,
                                    trains,
                                    p.what,
                                    p.bat_calls_only,
                                )
                            })
                        });
                        crate::canvas::overlays::draw_annotate_preview(
                            &ctx,
                            &regions,
                            min_freq,
                            max_freq,
                            scroll,
                            time_res,
                            zoom,
                            display_w as f64,
                            display_h as f64,
                        );
                    }

                    // File-embedded time markers (WAV cue points, M4A chapters).
                    // Rendered on top of annotations so a label on the line is visible.
                    if !xform.on && cues_shown {
                        if let Some(file_idx_val) = idx {
                            if let Some(file) = files.get(file_idx_val) {
                                if !file.wav_markers.is_empty() {
                                    let sr = file.audio.sample_rate as f64;
                                    let markers: Vec<(f64, Option<String>)> = file
                                        .wav_markers
                                        .iter()
                                        .map(|m| (m.position as f64 / sr, m.label.clone()))
                                        .collect();
                                    spectrogram_renderer::draw_time_marker_lines(
                                        &ctx,
                                        &markers,
                                        spectrogram_renderer::TimeMarkerStyle::FileEmbedded,
                                        scroll,
                                        time_res,
                                        zoom,
                                        display_w as f64,
                                        display_h as f64,
                                    );
                                }
                            }
                        }
                    }
                    if !xform.on && annotations_visible {
                        if let Some(file_idx_val) = idx {
                            // User annotation markers (AnnotationKind::Marker).
                            if let Some(set) = state
                                .file_id_at(file_idx_val)
                                .and_then(|id| annotation_store.get(id))
                            {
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
                                    spectrogram_renderer::draw_time_marker_lines(
                                        &ctx,
                                        &ann_markers,
                                        spectrogram_renderer::TimeMarkerStyle::Annotation,
                                        scroll,
                                        time_res,
                                        zoom,
                                        display_w as f64,
                                        display_h as f64,
                                    );
                                }
                            }
                        }
                    }

                    // Draw filter band overlay when hovering a slider
                    if filter_enabled {
                        if let Some(band) = filter_hovering {
                            spectrogram_renderer::draw_filter_overlay(
                                &ctx,
                                band,
                                state.filter.freq_low().get_untracked(),
                                state.filter.freq_high().get_untracked(),
                                state.filter.band_mode().get_untracked(),
                                min_freq,
                                max_freq,
                                display_w as f64,
                                display_h as f64,
                            );
                        }
                    }

                    // Draw PSD hover frequency overlays
                    {
                        let psd_hovers = state.psd.hover_freqs().get();
                        if !psd_hovers.is_empty() && max_freq > min_freq {
                            let dh = display_h as f64;
                            for (freq, label, color) in &psd_hovers {
                                if *freq < min_freq || *freq > max_freq {
                                    continue;
                                }
                                let y = dh * (1.0 - (freq - min_freq) / (max_freq - min_freq));
                                // Horizontal line
                                ctx.set_stroke_style_str(color);
                                ctx.set_line_width(1.5);
                                let _ = ctx.set_line_dash(&js_sys::Array::of2(
                                    &JsValue::from(4.0),
                                    &JsValue::from(3.0),
                                ));
                                ctx.begin_path();
                                ctx.move_to(left, y);
                                ctx.line_to(right, y);
                                ctx.stroke();
                                let _ = ctx.set_line_dash(&js_sys::Array::new());
                                // Label
                                ctx.set_fill_style_str(color);
                                ctx.set_font("10px monospace");
                                let (seen, _) = crate::view_3d::seen_at(display_w as f64, y);
                                crate::view_3d::fill_text(&ctx, label, seen + 4.0, y - 3.0);
                            }
                        }
                    }
                    ctx.restore();
                }

                if visible_time <= 0.0 {
                    return;
                }
                let px_per_sec = display_w as f64 / visible_time;

                // Draw static position marker when not playing in FromHere mode
                if !is_playing && !held && canvas_tool == CanvasTool::Hand {
                    crate::canvas::overlays::draw_play_mark(
                        &ctx,
                        &state,
                        display_w as f64,
                        display_h as f64,
                        scroll,
                        visible_time,
                    );
                }

                // The marks. The flat view has `MarkFlags` for them, which can't lie
                // on the 3D surface.
                if in_3d {
                    ctx.set_fill_style_str(MARK_COLOUR);
                    ctx.set_font("bold 12px sans-serif");
                    for (i, mark) in marks.iter().enumerate() {
                        let x = (mark.time - scroll) * px_per_sec;
                        if x >= -side && x <= display_w as f64 + side {
                            ctx.fill_rect(x - 0.75, 0.0, 1.5, display_h as f64);
                            crate::view_3d::fill_text(&ctx, &(i + 1).to_string(), x + 4.0, 12.0);
                        }
                    }
                }
            }
            if let (Some(floor), true) = (floor_3d, in_3d) {
                let px_per_sec = zoom / time_res;
                crate::view_3d::draw(&crate::view_3d::Frame {
                    floor,
                    start_px: -scroll * px_per_sec,
                    end_px: (duration - scroll) * px_per_sec,
                    height_pct: height_3d,
                    see_through_pct: state.spect.see_through_3d().get_untracked(),
                    front_opacity_pct: state.spect.front_opacity_3d().get_untracked(),
                    colormap: colormap_3d,
                    behind_layers,
                    crop_lo: freq_crop_lo,
                    crop_hi: freq_crop_hi,
                    mobile: state.status.is_mobile().get_untracked(),
                    balls,
                });
            }
            if let (Some(p), Some(t0)) = (_sperf.as_ref(), _st0) {
                spec_diag_record(p.now() - t0);
            }
        }
    });

    // Effect 4: auto-scroll to follow playhead during playback
    // Supports temporary suspension: when the user manually scrolls, following
    // pauses until the playhead is on-screen and 200ms have passed since the
    // last scroll action — so it resumes even when very zoomed in.
    Effect::new(move || {
        spectrogram_events::follow_playhead(&state, canvas_ref);
    });

    // Effect 5: pre-fetch tiles ahead of the viewport and at the start of the file.
    // Debounced at 200ms so it doesn't fire at 60fps during playback.
    {
        // StoredValue (Copy + Send) rather than Rc<Cell> so the handle can also
        // be reached from on_cleanup (which requires Send) below.
        let prefetch_handle: StoredValue<Option<i32>> = StoredValue::new(None);

        // Cancel any pending debounce timer on disposal, so a stale prefetch
        // can't fire (and leak its closure + handle) after the component is gone,
        // rather than relying solely on the `disposed` flag check in the callback.
        on_cleanup(move || {
            if let Some(Some(h)) = prefetch_handle.try_get_value() {
                if let Some(w) = web_sys::window() {
                    w.clear_timeout_with_handle(h);
                }
            }
        });

        Effect::new({
            let disposed = disposed.clone();
            move || {
                // Subscribe to coarse-grained signals (NOT playhead_time)
                let _scroll = state.view.scroll_offset().get();
                let _zoom = state.view.zoom_level().get();
                let _playing = state.playback.is_playing().get();
                let _file_idx = state.library.current_index().get();
                let _main_view = state.viewmode.main_view().get();
                let _line = state.spect.loudest_freq_line().get();
                let _flow = state.flow.enabled().get();
                // NOTE: intentionally NOT subscribing to tile_ready_signal here —
                // that would create a feedback loop (tile completes -> prefetch fires -> schedules more).
                // Scroll/zoom/playing changes are sufficient triggers for prefetch.

                // Cancel previous debounce timer
                if let Some(h) = prefetch_handle.get_value() {
                    web_sys::window().unwrap().clear_timeout_with_handle(h);
                }

                let handle = prefetch_handle;
                let disposed_rc = disposed.clone();
                let cb = Closure::once(move || {
                    if disposed_rc.load(Ordering::Relaxed) {
                        return;
                    }
                    use crate::canvas::tile_cache;

                    handle.set_value(None);

                    let main_view = state.viewmode.main_view().get_untracked();
                    if matches!(main_view, MainView::Waveform | MainView::ZcChart) {
                        return;
                    }

                    let Some(file_idx) = state.library.current_index().get_untracked() else {
                        return;
                    };
                    let (file_id, total_samples, sample_rate, time_res) = state
                        .library
                        .files()
                        .with_untracked(|files| {
                            files.get(file_idx).map(|f| {
                                (
                                    f.id,
                                    f.audio.source.total_samples() as usize,
                                    f.audio.sample_rate,
                                    f.spectrogram.time_resolution,
                                )
                            })
                        })
                        .unwrap_or((0, 0, 44100, 0.01));
                    if total_samples == 0 {
                        return;
                    }

                    let zoom = state.view.zoom_level().get_untracked();
                    let scroll = state.view.scroll_offset().get_untracked();
                    let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
                    let visible_time = if zoom > 0.0 {
                        (canvas_w / zoom) * time_res
                    } else {
                        1.0
                    };
                    let viewport_right = scroll + visible_time;

                    let is_playing = state.playback.is_playing().get_untracked();
                    let center = if is_playing {
                        let playhead = state.playback.playhead_time().get_untracked();
                        playhead.max(viewport_right)
                    } else {
                        viewport_right
                    };

                    let flow_on = state.flow.enabled().get_untracked();
                    let flow_algo = if flow_on {
                        Some(state.spect.display().get_untracked().flow_algo())
                    } else {
                        None
                    };

                    let line_on = state.spect.loudest_freq_line().get_untracked();

                    let (ahead_secs, max_prefetch) = if is_playing {
                        (15.0, 60) // aggressive prefetch during playback
                    } else {
                        (5.0, 30)
                    };

                    tile_cache::schedule_prefetch_tiles(
                        state,
                        file_id,
                        total_samples,
                        sample_rate,
                        center,
                        ahead_secs,
                        3.0, // keep first 3 seconds ready
                        zoom,
                        flow_algo,
                        line_on,
                        max_prefetch,
                    );
                });

                let h = web_sys::window()
                    .unwrap()
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        cb.as_ref().unchecked_ref(),
                        200,
                    )
                    .unwrap_or(0);
                cb.forget();
                prefetch_handle.set_value(Some(h));
            }
        });

        // Note: pending prefetch timeout (200ms) is not explicitly cancelled on
        // disposal — the callback checks the `disposed` flag and exits early.
    }

    // Effect 6: background preload — progressively pre-compute tiles for the whole file
    // at the current LOD, expanding outward from the viewport center.
    Effect::new(move || {
        let _file_idx = state.library.current_index().get();
        let _scroll = state.view.scroll_offset().get();
        let _zoom = state.view.zoom_level().get();
        let _loading = state.library.loading().get();
        let _fft = state.spect.fft_mode().get();
        // The preload's reach depends on the view's width in tiles.
        let _width = state.viewmode.spectrogram_canvas_width().get();

        use crate::canvas::tile_cache;

        // Don't preload while still loading a file
        if state.is_opening_file() {
            return;
        }

        let Some(file_id) = state.current_file_id() else {
            tile_cache::stop_background_preload();
            return;
        };

        let total_samples = tile_cache::file_total_samples(&state, file_id);
        if total_samples == 0 {
            tile_cache::stop_background_preload();
            return;
        }

        let zoom = state.view.zoom_level().get_untracked();
        let lod = tile_cache::select_lod(zoom);
        let max_tiles = tile_cache::tile_count_for_samples(total_samples, lod);
        if max_tiles == 0 {
            return;
        }

        // Compute center tile from current viewport
        let scroll = state.view.scroll_offset().get_untracked();
        let time_res = state.library.files().with_untracked(|files| {
            crate::state::file_with_id(files, file_id)
                .map(|f| f.spectrogram.time_resolution)
                .unwrap_or(0.01)
        });
        let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
        let visible_time = if zoom > 0.0 {
            (canvas_w / zoom) * time_res
        } else {
            1.0
        };
        let center_time = scroll + visible_time / 2.0;
        let ratio = tile_cache::lod_ratio(lod);
        let center_col = (center_time / time_res) as f64 * ratio;
        let center_tile = (center_col / tile_cache::TILE_COLS as f64) as usize;
        let view_tiles = if zoom > 0.0 {
            canvas_w / zoom * ratio / tile_cache::TILE_COLS as f64
        } else {
            0.0
        };

        // Bump generation to cancel any stale preload
        state
            .viewmode
            .bg_preload_gen()
            .update(|g| *g = g.wrapping_add(1));
        let generation = state.viewmode.bg_preload_gen().get_untracked();

        tile_cache::start_background_preload(
            state,
            file_id,
            lod,
            center_tile,
            max_tiles,
            view_tiles,
            generation,
        );
    });

    // Stop background preload on component disposal
    on_cleanup(move || {
        state
            .viewmode
            .bg_preload_gen()
            .update(|g| *g = g.wrapping_add(1));
        crate::canvas::tile_cache::stop_background_preload();
    });

    // ── Event handler delegates ────────────────────────────────────────────────
    let on_pointerdown = move |ev: web_sys::PointerEvent| {
        spectrogram_events::on_pointerdown(ev, ix, &canvas_ref, state);
    };
    let on_pointermove = move |ev: web_sys::PointerEvent| {
        spectrogram_events::on_pointermove(ev, ix, &canvas_ref, state);
    };
    let on_pointerleave = move |ev: web_sys::PointerEvent| {
        spectrogram_events::on_pointerleave(ev, ix, state);
    };
    let on_pointerup = move |ev: web_sys::PointerEvent| {
        spectrogram_events::on_pointerup(ev, ix, &canvas_ref, state);
    };
    let on_dblclick = move |ev: web_sys::MouseEvent| {
        spectrogram_events::on_dblclick(ev, &canvas_ref, state);
    };
    let on_touchstart = move |ev: web_sys::TouchEvent| {
        spectrogram_events::on_touchstart(ev, ix, &canvas_ref, state);
    };
    let on_touchmove = move |ev: web_sys::TouchEvent| {
        spectrogram_events::on_touchmove(ev, ix, &canvas_ref, state);
    };
    let on_touchend = move |ev: web_sys::TouchEvent| {
        spectrogram_events::on_touchend(ev, ix, &canvas_ref, state);
    };
    let on_wheel = move |ev: web_sys::WheelEvent| {
        spectrogram_events::on_wheel(ev, state);
    };

    let cursor_style = move || container_cursor_style(state, ix);
    // The Bat book's drawn calls: in a lane beside the spectrogram, or
    // floating over it on phones.
    let body_ref = NodeRef::<leptos::html::Div>::new();
    let sketch = crate::components::species_panel::sketch_model(state, canvas_ref, body_ref);

    view! {
        <div class="spectrogram-container"
            // The Bat book lane's width, for the rows over and under the
            // spectrogram (score strips, pitch strip, time axis) to line up.
            style=move || format!("{} --bat-lane-w: {}px;", cursor_style(), state.bat_book.lane_px().get())
        >
            <crate::components::score_strips::ScoreStripsRow/>
            <div class="chart-row">
            <BandGutter/>
            <div class="chart-body" node_ref=body_ref>
            <crate::components::species_panel::SpeciesLane model=sketch/>
            <div
                class="chart-stage"
                style=("--behind-layers", move || crate::source_layers::background(state).to_string())
            >
            <canvas
                node_ref=canvas_ref
                style:pointer-events=move || if state.status.viewport_zoomed().get() { "none" } else { "auto" }
                on:wheel=on_wheel
                on:pointerdown=on_pointerdown
                on:pointermove=on_pointermove
                on:pointerup=on_pointerup
                on:pointerleave=on_pointerleave
                on:lostpointercapture=move |_| spectrogram_events::on_lostpointercapture(ix, state)
                on:dblclick=on_dblclick
                on:touchstart=on_touchstart
                on:touchmove=on_touchmove
                on:touchend=on_touchend
                on:touchcancel=move |_| spectrogram_events::on_touchcancel(ix)
            />
            // After the spectrogram's canvas: other code finds that one as the
            // stage's first canvas.
            {move || crate::view_3d::shown(state).then(|| view! {
                <crate::view_3d::View3dCanvas redraw=canvas_size_tick/>
            })}
            <crate::source_layers::overlay::SourceLayersCanvas size_tick=canvas_size_tick view=layers_view/>
            <Show when=move || crate::source_layers::overlay::on(state) && !crate::view_3d::shown(state)>
                <canvas class="marks-canvas" node_ref=marks_canvas_ref/>
            </Show>
            <crate::source_layers::overlay::SourceLayersNote/>
            {move || (state.viewmode.main_view().get() == MainView::Abstract).then(|| view! {
                <crate::components::abstract_view::AbstractStage/>
            })}
            <crate::components::species_panel::SpeciesFloat model=sketch/>
            <crate::components::timeline_rows::TimelineRowLabels/>
            <crate::components::zoom_corner::FullRangeButton/>
            <crate::components::comb_label::CombLabel/>
            <crate::components::pip::PulseMark/>
            <crate::components::part_bar::PartMark/>
            <Playhead/>
            <crate::components::playhead::PlayheadAway/>
            <crate::components::mark_flags::MarkFlags/>
            </div>
            </div>
            </div>
            // The Voice tab's pitch, on the spectrogram's time scale. Takes
            // its height from the chart row above, so the time axis stays put.
            <crate::components::pitch_strip::PitchStrip/>
            <crate::components::wave_below::WaveBelow/>
            <div class="view-bottom-row">
                <crate::components::zoom_corner::ZoomCorner/>
                <TimeGutter/>
            </div>
        </div>
    }
}

/// The 2D context of `canvas`, made `width` by `height` px and cleared.
fn cleared_context(
    canvas: &HtmlCanvasElement,
    width: u32,
    height: u32,
) -> Option<CanvasRenderingContext2d> {
    if canvas.width() != width || canvas.height() != height {
        canvas.set_width(width);
        canvas.set_height(height);
    }
    let ctx = canvas
        .get_context("2d")
        .ok()??
        .dyn_into::<CanvasRenderingContext2d>()
        .ok()?;
    ctx.clear_rect(0.0, 0.0, f64::from(width), f64::from(height));
    Some(ctx)
}

/// The spectrogram container's cursor and touch-action, from the drag or
/// hover in progress and the canvas tool.
fn container_cursor_style(state: AppState, ix: SpectInteraction) -> String {
    use spectrogram_events::{Drag, Turn3d};
    // When viewport is pinch-zoomed, allow native pinch so user can zoom back out
    let ta = if state.status.viewport_zoomed().get() {
        "pinch-zoom"
    } else {
        "none"
    };
    // `cell` cursor while dragging the band gutter (axis_drag_*).
    // (The left-axis freq-pan zone was retired, so hovering the left
    // edge no longer shows a special cursor — it pans like the rest.)
    if state.interaction.axis_drag_start_freq().get().is_some() {
        return format!("cursor: cell; touch-action: {ta};");
    }
    if let Drag::Turn3d { way, .. } = ix.drag.get() {
        let cursor = match way {
            Turn3d::Undecided => "move",
            Turn3d::Tilt => "ns-resize",
            Turn3d::Spin => "grabbing",
        };
        return format!("cursor: {cursor}; touch-action: {ta};");
    }
    if state.interaction.spec_drag_handle().get().is_some() {
        return format!("cursor: ns-resize; touch-action: {ta};");
    }
    if let Some(handle) = state.interaction.spec_hover_handle().get() {
        if !handle.is_band_ff()
            || crate::canvas::hit_test::is_in_band_ff_drag_zone(
                state.interaction.mouse_canvas_x().get(),
                state.viewmode.spectrogram_canvas_width().get(),
            )
        {
            return format!("cursor: ns-resize; touch-action: {ta};");
        }
    }
    // Annotation resize handle cursor
    if let Some((_, pos)) = state.annotations.hover_handle().get() {
        use crate::state::ResizeHandlePosition::*;
        let cursor = match pos {
            TopLeft | BottomRight => "nwse-resize",
            TopRight | BottomLeft => "nesw-resize",
            Top | Bottom => "ns-resize",
            Left | Right => "ew-resize",
        };
        return format!("cursor: {cursor}; touch-action: {ta};");
    }
    // Annotation drag in progress
    if state.annotations.drag_handle().get().is_some() {
        return format!("cursor: move; touch-action: {ta};");
    }
    match state.interaction.canvas_tool().get() {
        // A label on the BirdNET / BattyBirdNET strip: a click selects its window.
        CanvasTool::Hand if ix.strip_hover.get() && !state.interaction.is_dragging().get() => {
            format!("cursor: pointer; touch-action: {ta};")
        }
        CanvasTool::Hand => {
            if state.interaction.is_dragging().get() {
                format!("cursor: grabbing; touch-action: {ta};")
            } else {
                format!("cursor: grab; touch-action: {ta};")
            }
        }
        CanvasTool::Selection => format!("cursor: crosshair; touch-action: {ta};"),
    }
}
