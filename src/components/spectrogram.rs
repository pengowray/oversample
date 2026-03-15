use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use js_sys;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};
use crate::canvas::freq_adjustments::compute_freq_adjustments;
use crate::canvas::spectrogram_renderer::{self, Colormap, ColormapMode, FreqMarkerState, FreqShiftMode, FlowAlgo, PreRendered, SpectDisplaySettings};
use crate::components::spectrogram_events::{self, SpectInteraction, LABEL_AREA_WIDTH};
use crate::state::{AppState, CanvasTool, SpectrogramHandle, MainView, PlaybackMode, SpectrogramDisplay};

#[component]
pub fn Spectrogram() -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();

    let pre_rendered: RwSignal<Option<PreRendered>> = RwSignal::new(None);
    let _flow_cache_removed = (); // flow tiles are now in tile_cache::MV_CACHE

    // Interaction state for event handlers (drag, pinch, axis drag, etc.)
    let ix = SpectInteraction::new();
    let label_hover_target = ix.label_hover_target;
    let time_axis_tooltip = ix.time_axis_tooltip;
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
        let current = state.label_hover_opacity.get();
        if (current - target).abs() < 0.01 {
            // Close enough — schedule a final snap via rAF to avoid
            // setting the signal inside this Effect (which would recurse).
            if current != target {
                let generation = anim_gen.get().wrapping_add(1);
                anim_gen.set(generation);
                let ag = anim_gen.clone();
                let disposed_rc = disposed.clone();
                let cb = Closure::once(move || {
                    if disposed_rc.load(Ordering::Relaxed) || ag.get() != generation { return; }
                    let Some(tgt) = label_hover_target.try_get_untracked() else { return; };
                    state.label_hover_opacity.set(tgt);
                });
                let _ = web_sys::window().unwrap().request_animation_frame(
                    cb.as_ref().unchecked_ref(),
                );
                cb.forget();
            }
            return;
        }
        let generation = anim_gen.get().wrapping_add(1);
        anim_gen.set(generation);
        let ag = anim_gen.clone();
        let disposed_rc = disposed.clone();
        let cb = Closure::once(move || {
            if disposed_rc.load(Ordering::Relaxed) || ag.get() != generation { return; }
            let Some(cur) = state.label_hover_opacity.try_get_untracked() else { return; };
            let Some(tgt) = label_hover_target.try_get_untracked() else { return; };
            let speed = if tgt > cur { 0.35 } else { 0.20 };
            let next = cur + (tgt - cur) * speed;
            let next = if (next - tgt).abs() < 0.01 { tgt } else { next };
            state.label_hover_opacity.set(next);
        });
        let _ = web_sys::window().unwrap().request_animation_frame(
            cb.as_ref().unchecked_ref(),
        );
        cb.forget();
    }});

    // Effect 1: pre-render small files (when columns are in memory and not in flow mode)
    Effect::new(move || {
        let files = state.files.get();
        let idx = state.current_file_index.get();
        let enabled = state.flow_enabled.get();
        if let Some(i) = idx {
            if let Some(file) = files.get(i) {
                if file.spectrogram.columns.is_empty() || enabled {
                    // Tile-based rendering (normal or flow) — no monolithic pre-render
                    pre_rendered.set(None);
                } else {
                    pre_rendered.set(Some(spectrogram_renderer::pre_render(&file.spectrogram)));
                }
            }
        } else {
            pre_rendered.set(None);
        }
    });

    // Cache-clearing effects: invalidate tile caches when FFT mode, flow, transform, or reassignment changes
    crate::canvas::tile_scheduler::setup_cache_clearing_effects(state);

    // Effect 3: redraw when pre-rendered data, scroll, zoom, selection, playhead, overlays, hover, or new tile change
    Effect::new({
        let disposed = disposed.clone();
        move || {
        let _tile_ready = state.tile_ready_signal.get(); // trigger redraw when tiles arrive
        let scroll = state.scroll_offset.get();
        let zoom = state.zoom_level.get();
        let bookmarks = state.bookmarks.get();
        let canvas_tool = state.canvas_tool.get();
        let selection = state.selection.get();
        let is_playing = state.is_playing.get();
        let het_interacting = state.het_interacting.get();
        let dragging = state.is_dragging.get();
        let het_freq = state.het_frequency.get();
        let het_cutoff = state.het_cutoff.get();
        let te_factor = state.te_factor.get();
        let ps_factor = state.ps_factor.get();
        let pv_factor = state.pv_factor.get();
        let playback_mode = state.playback_mode.get();
        let min_display_freq = state.min_display_freq.get();
        let max_display_freq = state.max_display_freq.get();
        let mouse_freq = state.mouse_freq.get();
        let mouse_cx = state.mouse_canvas_x.get();
        let label_opacity = state.label_hover_opacity.get();
        let filter_hovering = state.filter_hovering_band.get();
        let filter_enabled = state.filter_enabled.get();
        let spec_hover = state.spec_hover_handle.get();
        let spec_drag = state.spec_drag_handle.get();
        let ff_lo = state.ff_freq_lo.get();
        let ff_hi = state.ff_freq_hi.get();
        let het_freq_auto = state.het_freq_auto.get();
        let het_cutoff_auto = state.het_cutoff_auto.get();
        let hfr_enabled = state.hfr_enabled.get();
        let flow_on = state.flow_enabled.get_untracked();
        let _flow_ig = state.flow_intensity_gate.get(); // trigger redraw on flow setting change
        let _flow_mg = state.flow_gate.get();
        let _flow_sg = state.flow_shift_gain.get();
        let _flow_cg = state.flow_color_gamma.get();
        let _flow_scheme = state.flow_color_scheme.get(); // trigger redraw on color scheme change
        let colormap_pref = state.colormap_preference.get();
        let hfr_colormap_pref = state.hfr_colormap_preference.get();
        let axis_drag_start = state.axis_drag_start_freq.get();
        let axis_drag_current = state.axis_drag_current_freq.get();
        let notch_bands = state.notch_bands.get();
        let notch_enabled = state.notch_enabled.get();
        let notch_hovering = state.notch_hovering_band.get();
        let harmonic_suppression = state.notch_harmonic_suppression.get();
        let pulse_store = state.pulse_store.get();
        let pulse_overlay = state.pulse_overlay_enabled.get();
        let selected_pulse = state.selected_pulse_index.get();
        let main_view = state.main_view.get();
        let (spect_floor, spect_range, spect_gamma, spect_gain) = if main_view == MainView::XformedSpec {
            (state.xform_spect_floor_db.get(), state.xform_spect_range_db.get(), state.xform_spect_gamma.get(), state.xform_spect_gain_db.get())
        } else {
            (state.spect_floor_db.get(), state.spect_range_db.get(), state.spect_gamma.get(), state.spect_gain_db.get())
        };
        let debug_tiles = state.debug_tiles.get();
        let reassign_on = state.reassign_enabled.get();
        // Display-affecting checkbox subscriptions
        let display_auto_gain = state.display_auto_gain.get();
        let _display_eq = state.display_eq.get();
        let _display_noise_filter = state.display_noise_filter.get();
        let _f_freq_lo = state.filter_freq_low.get();
        let _f_freq_hi = state.filter_freq_high.get();
        let _f_db_below = state.filter_db_below.get();
        let _f_db_selected = state.filter_db_selected.get();
        let _f_db_harmonics = state.filter_db_harmonics.get();
        let _f_db_above = state.filter_db_above.get();
        let _f_band_mode = state.filter_band_mode.get();
        let _nr_enabled = state.noise_reduce_enabled.get();
        let _nr_strength = state.noise_reduce_strength.get();
        let _nr_floor_v = state.noise_reduce_floor.get();
        // Display DSP filter subscriptions
        let _dsp_enabled = state.display_filter_enabled.get();
        let _dsp_nr = state.display_filter_nr.get();
        let _dsp_eq = state.display_filter_eq.get();
        let _dsp_notch = state.display_filter_notch.get();
        let _dsp_gain = state.display_filter_gain.get();
        let _dsp_nr_strength = state.display_nr_strength.get();
        let _dsp_auto_floor = state.display_auto_noise_floor.get();
        let _dsp_transform = state.display_transform.get();
        let _dsp_decimate = state.display_decimate_effective.get();
        let annotation_store = state.annotation_store.get();
        let selected_annotation_ids = state.selected_annotation_ids.get();
        let _pre = pre_rendered.track();

        let Some(canvas_el) = canvas_ref.get() else { return };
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
        // Keep overview in sync with actual canvas width
        state.spectrogram_canvas_width.set(display_w as f64);

        let ctx = canvas
            .get_context("2d")
            .unwrap()
            .unwrap()
            .dyn_into::<CanvasRenderingContext2d>()
            .unwrap();

        let files = state.files.get_untracked();
        let idx = state.current_file_index.get_untracked();
        let time_res = idx
            .and_then(|i| files.get(i))
            .map(|f| f.spectrogram.time_resolution)
            .unwrap_or(1.0);
        let render_scroll = crate::sequence_timeline::local_scroll_for_current(state, scroll);
        let scroll_col = render_scroll / time_res;
        let original_max_freq = idx
            .and_then(|i| files.get(i))
            .map(|f| f.spectrogram.max_freq)
            .unwrap_or(96_000.0);
        let decim_effective = state.display_decimate_effective.get_untracked();
        let original_sample_rate = idx
            .and_then(|i| files.get(i))
            .map(|f| f.spectrogram.sample_rate)
            .unwrap_or(192_000);
        let file_max_freq = if decim_effective > 0 && decim_effective < original_sample_rate {
            let effective_rate = crate::dsp::filters::decimated_rate(original_sample_rate, decim_effective);
            effective_rate as f64 / 2.0
        } else {
            original_max_freq
        };
        let max_freq = max_display_freq.unwrap_or(file_max_freq).min(file_max_freq);
        let min_freq = min_display_freq.unwrap_or(0.0);
        let freq_crop_lo = min_freq / file_max_freq;
        let freq_crop_hi = (max_freq / file_max_freq).min(1.0);

        // --- Normal spectrogram mode ---

        // Build colormap
        let xform_or_decim = state.display_transform.get_untracked()
            || main_view == MainView::XformedSpec
            || decim_effective > 0;
        let colormap = if flow_on {
            ColormapMode::Uniform(Colormap::Greyscale)
        } else if hfr_enabled && ff_hi > ff_lo && !xform_or_decim {
            ColormapMode::HfrFocus {
                colormap: hfr_colormap_pref,
                ff_lo_frac: ff_lo / file_max_freq,
                ff_hi_frac: ff_hi / file_max_freq,
            }
        } else if hfr_enabled {
            ColormapMode::Uniform(hfr_colormap_pref)
        } else {
            ColormapMode::Uniform(colormap_pref)
        };

        let file = idx.and_then(|i| files.get(i));
        let total_cols = file.map(|f| {
            let tc = f.spectrogram.total_columns;
            if tc > 0 { tc } else { f.spectrogram.columns.len() }
        }).unwrap_or(0);
        let file_idx_val = idx.unwrap_or(0);
        let visible_time = (display_w as f64 / zoom) * time_res;
        let duration = file.map(|f| f.audio.duration_secs).unwrap_or(0.0);
        let sequence_slices = crate::sequence_timeline::visible_slices_for_current(
            state,
            scroll,
            visible_time,
            display_w as f64,
        );
        let stitched_sequence = state.sequence_mode_enabled.get_untracked() && sequence_slices.len() > 1;
        let current_sequence_offset = idx
            .and_then(|file_index| crate::sequence_timeline::member_global_offset_for_file(state, file_index))
            .unwrap_or(0.0);
        let overlay_scroll = if state.sequence_mode_enabled.get_untracked() {
            scroll
        } else {
            render_scroll
        };

        // Compute reference dB level for mapping absolute-dB tile data to display.
        // When display_auto_gain is ON: peak-normalize using the file's running
        // max magnitude (ref_db shifts 0 dB to the file's loudest point).
        // When OFF: use a fixed reference based on FFT size so brightness is
        // independent of file content and stable during progressive loading.
        // Fixed ref ≈ 20*log10(fft_size/4) accounts for the Hann window's
        // coherent gain (~0.5) on the one-sided spectrum, giving ~dBFS values.
        let fft_size = state.spect_fft_mode.get_untracked().max_fft_size() as f32;
        let fixed_ref_db = 20.0 * (fft_size / 4.0).log10();

        let ref_db = if display_auto_gain && total_cols > 0 {
            use crate::canvas::spectral_store;
            let max_mag = spectral_store::get_max_magnitude(file_idx_val);
            if max_mag > 0.0 { 20.0 * max_mag.log10() } else { fixed_ref_db }
        } else {
            fixed_ref_db
        };

        // Extra dB boost from Auto/Same gain modes (computed in app.rs Effect)
        let display_boost = state.display_gain_boost.get();

        let display_settings = SpectDisplaySettings {
            floor_db: spect_floor,
            range_db: spect_range,
            gamma: spect_gamma,
            gain_db: spect_gain - ref_db + display_boost,
        };

        // During recording, clip the canvas so partial tiles don't show black padding.
        // The clipping region ends at the rightmost column with actual data.
        let is_recording = state.mic_recording.get_untracked();
        let live_data_cols = state.mic_live_data_cols.get_untracked();
        if is_recording && live_data_cols > 0 {
            ctx.save();
            let data_end_col = live_data_cols as f64;
            let data_end_px = (data_end_col - scroll_col) * zoom;
            // Clip to [0, 0, data_end_px, canvas_height]
            ctx.begin_path();
            ctx.rect(0.0, 0.0, data_end_px.max(0.0), display_h as f64);
            ctx.clip();
        }
        // Pre-compute per-frequency dB adjustments for display EQ / noise filter
        let tile_height = state.spect_fft_mode.get_untracked().max_fft_size() / 2 + 1;
        let freq_adjustments = compute_freq_adjustments(&state, file_max_freq, tile_height);

        // Step 1: Render base spectrogram.
        // Priority: flow tiles | normal tiles > pre_rendered > preview > black
        let base_drawn = if stitched_sequence {
            let mut any_drawn = false;
            let mut prev_end_x = 0.0;
            for slice in sequence_slices.iter() {
                let Some(slice_file) = files.get(slice.file_index) else { continue; };
                let slice_time_res = slice_file.spectrogram.time_resolution;
                let slice_total_cols = if slice_file.spectrogram.total_columns > 0 {
                    slice_file.spectrogram.total_columns
                } else {
                    slice_file.spectrogram.columns.len()
                };
                let slice_duration = slice_file.audio.duration_secs;
                let slice_scroll_col = slice.local_start_secs / slice_time_res;
                let overlap_alpha = if slice.x_offset_px + 0.5 < prev_end_x { 0.68 } else { 1.0 };
                prev_end_x = prev_end_x.max(slice.x_offset_px + slice.width_px);

                let slice_ref_db = if display_auto_gain && slice_total_cols > 0 {
                    use crate::canvas::spectral_store;
                    let max_mag = spectral_store::get_max_magnitude(slice.file_index);
                    if max_mag > 0.0 { 20.0 * max_mag.log10() } else { fixed_ref_db }
                } else {
                    fixed_ref_db
                };
                let slice_display_settings = SpectDisplaySettings {
                    floor_db: spect_floor,
                    range_db: spect_range,
                    gamma: spect_gamma,
                    gain_db: spect_gain - slice_ref_db + display_boost,
                };

                if flow_on && slice_total_cols > 0 {
                    let ig = state.flow_intensity_gate.get_untracked();
                    let mg = state.flow_gate.get_untracked();
                    let op = 1.0_f32;
                    let sg = state.flow_shift_gain.get_untracked();
                    let cg = state.flow_color_gamma.get_untracked();
                    let display = state.spectrogram_display.get_untracked();
                    let algo = match display {
                        SpectrogramDisplay::FlowOptical => FlowAlgo::Optical,
                        SpectrogramDisplay::PhaseCoherence => FlowAlgo::PhaseCoherence,
                        SpectrogramDisplay::FlowCentroid => FlowAlgo::Centroid,
                        SpectrogramDisplay::FlowGradient => FlowAlgo::Gradient,
                        SpectrogramDisplay::Phase => FlowAlgo::Phase,
                    };
                    let flow_scheme = state.flow_color_scheme.get_untracked();
                    let drawn = spectrogram_renderer::blit_flow_tiles_viewport_segment(
                        &ctx,
                        slice.file_index,
                        slice_total_cols,
                        slice_scroll_col,
                        zoom,
                        freq_crop_lo,
                        freq_crop_hi,
                        &slice_display_settings,
                        freq_adjustments.as_deref(),
                        ig,
                        mg,
                        op,
                        sg,
                        cg,
                        algo,
                        flow_scheme,
                        slice_file.preview.as_ref(),
                        slice.local_start_secs,
                        slice.visible_duration_secs,
                        slice_duration,
                        slice.x_offset_px,
                        slice.width_px,
                        display_h as f64,
                        overlap_alpha,
                    );
                    crate::canvas::tile_scheduler::schedule_flow_tiles(
                        state,
                        slice.file_index,
                        slice_total_cols,
                        slice_scroll_col,
                        zoom,
                        slice.width_px,
                        algo,
                    );
                    any_drawn |= drawn;
                } else if slice_total_cols > 0 {
                    let ideal_lod_for_source = crate::canvas::tile_cache::select_lod(zoom);
                    let tile_source = if reassign_on && ideal_lod_for_source > 0 {
                        spectrogram_renderer::TileSource::Reassigned
                    } else {
                        spectrogram_renderer::TileSource::Normal
                    };
                    let xform_on = state.display_transform.get_untracked();
                    let preview_ref = if xform_on || decim_effective > 0 {
                        None
                    } else {
                        slice_file.preview.as_ref()
                    };
                    let drawn = spectrogram_renderer::blit_tiles_viewport_segment(
                        &ctx,
                        slice.file_index,
                        slice_total_cols,
                        slice_scroll_col,
                        zoom,
                        freq_crop_lo,
                        freq_crop_hi,
                        colormap,
                        &slice_display_settings,
                        freq_adjustments.as_deref(),
                        preview_ref,
                        slice.local_start_secs,
                        slice.visible_duration_secs,
                        slice_duration,
                        tile_source,
                        slice.x_offset_px,
                        slice.width_px,
                        display_h as f64,
                        overlap_alpha,
                    );
                    crate::canvas::tile_scheduler::schedule_normal_tiles(
                        state,
                        slice.file_index,
                        slice_total_cols,
                        slice_scroll_col,
                        zoom,
                        slice.width_px,
                        slice_time_res,
                        is_playing,
                        reassign_on,
                        &disposed,
                    );
                    any_drawn |= drawn;
                } else if let Some(pre) = pre_rendered.with_untracked(|pr| pr.as_ref().map(|p| p as *const _)) {
                    if slice.file_index == file_idx_val {
                        pre_rendered.with_untracked(|pr| {
                            if let Some(rendered) = pr {
                                spectrogram_renderer::blit_viewport_segment(
                                    &ctx,
                                    rendered,
                                    slice_scroll_col,
                                    zoom,
                                    freq_crop_lo,
                                    freq_crop_hi,
                                    colormap,
                                    slice.x_offset_px,
                                    slice.width_px,
                                    display_h as f64,
                                    overlap_alpha,
                                );
                            }
                        });
                        let _ = pre;
                        any_drawn = true;
                    }
                } else if let Some(pv) = slice_file.preview.as_ref() {
                    spectrogram_renderer::blit_preview_as_background_segment(
                        &ctx,
                        pv,
                        slice.local_start_secs,
                        slice.visible_duration_secs,
                        slice_duration,
                        freq_crop_lo,
                        freq_crop_hi,
                        colormap,
                        slice.x_offset_px,
                        slice.width_px,
                        display_h as f64,
                        overlap_alpha,
                    );
                    any_drawn = true;
                }
            }
            any_drawn
        } else if flow_on && total_cols > 0 {
            // Flow mode (includes phase coherence): composite dB+shift tiles at render time
            let ig = state.flow_intensity_gate.get_untracked();
            let mg = state.flow_gate.get_untracked();
            let op = 1.0_f32; // opacity consolidated into color gain
            let sg = state.flow_shift_gain.get_untracked();
            let cg = state.flow_color_gamma.get_untracked();
            let display = state.spectrogram_display.get_untracked();
            let algo = match display {
                SpectrogramDisplay::FlowOptical => FlowAlgo::Optical,
                SpectrogramDisplay::PhaseCoherence => FlowAlgo::PhaseCoherence,
                SpectrogramDisplay::FlowCentroid => FlowAlgo::Centroid,
                SpectrogramDisplay::FlowGradient => FlowAlgo::Gradient,
                SpectrogramDisplay::Phase => FlowAlgo::Phase,
            };
            let flow_scheme = state.flow_color_scheme.get_untracked();
            let drawn = spectrogram_renderer::blit_flow_tiles_viewport(
                &ctx, canvas, file_idx_val, total_cols,
                scroll_col, zoom, freq_crop_lo, freq_crop_hi,
                &display_settings, freq_adjustments.as_deref(),
                ig, mg, op, sg, cg, algo, flow_scheme,
                file.and_then(|f| f.preview.as_ref()),
                render_scroll, visible_time, duration,
            );

            // Schedule missing flow tiles
            crate::canvas::tile_scheduler::schedule_flow_tiles(
                state, file_idx_val, total_cols, scroll_col, zoom, display_w as f64, algo,
            );

            drawn
        } else if !flow_on && total_cols > 0 {
            // Normal or reassignment tile-based rendering
            let ideal_lod_for_source = crate::canvas::tile_cache::select_lod(zoom);
            let tile_source = if reassign_on && ideal_lod_for_source > 0 {
                spectrogram_renderer::TileSource::Reassigned
            } else {
                spectrogram_renderer::TileSource::Normal
            };
            // Skip preview fallback when xform/decimation is active (preview shows original untransformed data)
            let xform_on = state.display_transform.get_untracked();
            let preview_ref = if xform_on || decim_effective > 0 {
                None
            } else {
                file.and_then(|f| f.preview.as_ref())
            };
            let drawn = spectrogram_renderer::blit_tiles_viewport(
                &ctx, canvas, file_idx_val, total_cols,
                scroll_col, zoom, freq_crop_lo, freq_crop_hi, colormap,
                &display_settings,
                freq_adjustments.as_deref(),
                preview_ref,
                render_scroll, visible_time, duration,
                tile_source,
            );

            // Schedule missing tiles
            crate::canvas::tile_scheduler::schedule_normal_tiles(
                state, file_idx_val, total_cols, scroll_col, zoom,
                display_w as f64, time_res, is_playing, reassign_on, &disposed,
            );

            drawn
        } else if pre_rendered.with_untracked(|pr| pr.is_some()) {
            // Small file with columns in memory — use monolithic pre_rendered
            pre_rendered.with_untracked(|pr| {
                if let Some(rendered) = pr {
                    spectrogram_renderer::blit_viewport(
                        &ctx, rendered, canvas, scroll_col, zoom,
                        freq_crop_lo, freq_crop_hi, colormap,
                    );
                }
            });
            true
        } else if let Some(pv) = file.and_then(|f| f.preview.as_ref()) {
            spectrogram_renderer::blit_preview_as_background(
                &ctx, pv, canvas,
                render_scroll, visible_time, duration,
                freq_crop_lo, freq_crop_hi,
                colormap,
            );
            true
        } else {
            ctx.set_fill_style_str("#000");
            ctx.fill_rect(0.0, 0.0, display_w as f64, display_h as f64);
            false
        };

        // Restore canvas state if we clipped for recording
        if is_recording && live_data_cols > 0 {
            ctx.restore();
        }

        // Tile debug overlay (drawn on top of tiles, under other overlays)
        if debug_tiles && total_cols > 0 && !stitched_sequence {
            spectrogram_renderer::draw_tile_debug_overlay(
                &ctx, canvas, file_idx_val, total_cols, scroll_col, zoom,
                state.spect_fft_mode.get_untracked().max_fft_size(), flow_on,
            );
        }

        // Step 2: Draw overlays on top of the base spectrogram
        if base_drawn {
            let show_het = het_interacting
                || playback_mode == PlaybackMode::Heterodyne;
            let shift_mode = if show_het {
                FreqShiftMode::Heterodyne(het_freq)
            } else {
                match playback_mode {
                    PlaybackMode::TimeExpansion if te_factor > 1.0 => FreqShiftMode::Divide(te_factor),
                    PlaybackMode::TimeExpansion if te_factor < -1.0 => FreqShiftMode::Multiply(te_factor.abs()),
                    PlaybackMode::PitchShift if ps_factor > 1.0 => FreqShiftMode::Divide(ps_factor),
                    PlaybackMode::PitchShift if ps_factor < -1.0 => FreqShiftMode::Multiply(ps_factor.abs()),
                    PlaybackMode::PhaseVocoder if pv_factor > 1.0 => FreqShiftMode::Divide(pv_factor),
                    PlaybackMode::PhaseVocoder if pv_factor < -1.0 => FreqShiftMode::Multiply(pv_factor.abs()),
                    PlaybackMode::ZeroCrossing => FreqShiftMode::Divide(state.zc_factor.get()),
                    _ => FreqShiftMode::None,
                }
            };

            let (adl2, adh2) = match (axis_drag_start, axis_drag_current) {
                (Some(a), Some(b)) => (Some(a.min(b)), Some(a.max(b))),
                _ => (None, None),
            };
            let ff_drag_active2 = matches!(spec_drag, Some(SpectrogramHandle::FfUpper) | Some(SpectrogramHandle::FfLower) | Some(SpectrogramHandle::FfMiddle));
            let marker_state = FreqMarkerState {
                mouse_freq,
                mouse_in_label_area: mouse_freq.is_some() && mouse_cx < LABEL_AREA_WIDTH,
                label_hover_opacity: label_opacity,
                has_selection: selection.is_some() || (dragging && axis_drag_start.is_none()),
                file_max_freq,
                axis_drag_lo: adl2,
                axis_drag_hi: adh2,
                ff_drag_active: ff_drag_active2,
                ff_lo,
                ff_hi,
                ff_handles_active: spec_hover.is_some() || spec_drag.is_some(),
            };

            let xform_on = state.display_transform.get_untracked()
                || main_view == MainView::XformedSpec;
            // When xform/decim is on, adjust marker state: right-side labels, hide focus handles
            let marker_state = if xform_on || decim_effective > 0 {
                FreqMarkerState {
                    mouse_in_label_area: mouse_freq.is_some() && mouse_cx > (display_w as f64 - LABEL_AREA_WIDTH),
                    ff_lo: 0.0,
                    ff_hi: 0.0,
                    ff_drag_active: false,
                    ff_handles_active: false,
                    ..marker_state
                }
            } else {
                marker_state
            };
            spectrogram_renderer::draw_freq_markers(
                &ctx,
                min_freq,
                max_freq,
                display_h as f64,
                display_w as f64,
                if xform_on { FreqShiftMode::None } else { shift_mode },
                &marker_state,
                het_cutoff,
                xform_on,
            );

            // Time scale along the bottom edge
            {
                let sequence_timeline = crate::sequence_timeline::timeline_view_for_current(state);
                let clock_cfg = sequence_timeline.as_ref()
                    .and_then(|timeline| timeline.sequence_start_epoch_ms)
                    .or_else(|| state.current_file().and_then(|f| f.recording_start_epoch_ms()))
                    .map(|ms| crate::canvas::time_markers::ClockTimeConfig {
                        recording_start_epoch_ms: ms,
                    });
                let time_scale = if xform_on && playback_mode == PlaybackMode::TimeExpansion && te_factor.abs() > 1.0 {
                    te_factor.abs()
                } else {
                    1.0
                };
                let marker_scroll = scroll;
                let marker_duration = sequence_timeline.as_ref().map(|timeline| timeline.total_duration_secs).unwrap_or(duration);
                spectrogram_renderer::draw_time_markers(
                    &ctx,
                    marker_scroll,
                    visible_time,
                    display_w as f64,
                    display_h as f64,
                    marker_duration,
                    clock_cfg,
                    state.show_clock_time.get(),
                    time_scale,
                );
            }

            // Pulse detection overlay
            if pulse_overlay {
                if state.sequence_mode_enabled.get_untracked() {
                    let mut drawn_files = std::collections::HashSet::new();
                    for slice in &sequence_slices {
                        if !drawn_files.insert(slice.file_index) {
                            continue;
                        }
                        let Some(Some(pulses)) = pulse_store.sets.get(slice.file_index) else {
                            continue;
                        };
                        let slice_offset = crate::sequence_timeline::member_global_offset_for_file(state, slice.file_index)
                            .unwrap_or(0.0);
                        let slice_selected = if Some(slice.file_index) == idx {
                            selected_pulse
                        } else {
                            None
                        };
                        spectrogram_renderer::draw_pulses_shifted(
                            &ctx,
                            pulses,
                            slice_selected,
                            slice_offset,
                            overlay_scroll,
                            time_res,
                            zoom,
                            display_w as f64,
                            display_h as f64,
                        );
                    }
                } else if let Some(file_idx_val) = idx {
                    if let Some(Some(pulses)) = pulse_store.sets.get(file_idx_val) {
                        spectrogram_renderer::draw_pulses_shifted(
                            &ctx,
                            pulses,
                            selected_pulse,
                            current_sequence_offset,
                            overlay_scroll,
                            time_res,
                            zoom,
                            display_w as f64,
                            display_h as f64,
                        );
                    }
                }
            }

            // Notch filter band markers
            if !notch_bands.is_empty() {
                spectrogram_renderer::draw_notch_bands(
                    &ctx,
                    min_freq, max_freq,
                    display_h as f64, display_w as f64,
                    &notch_bands, notch_enabled,
                    notch_hovering,
                    harmonic_suppression,
                );
            }

            // FF overlay (dim outside focus range) — skip in xform view
            if ff_hi > ff_lo && !xform_on {
                spectrogram_renderer::draw_ff_overlay(
                    &ctx,
                    ff_lo, ff_hi,
                    min_freq, max_freq,
                    display_h as f64, display_w as f64,
                    spec_hover, spec_drag,
                );
            }

            // HET overlay (cyan lines on top, no dimming) — skip in xform view
            if show_het && !xform_on {
                let het_interactive = !het_freq_auto || !het_cutoff_auto;
                spectrogram_renderer::draw_het_overlay(
                    &ctx,
                    het_freq,
                    het_cutoff,
                    min_freq,
                    max_freq,
                    display_h as f64,
                    display_w as f64,
                    spec_hover,
                    spec_drag,
                    het_interactive,
                );
            }

            // Draw selection overlay
            if let Some(sel) = selection {
                spectrogram_renderer::draw_selection_shifted(
                    &ctx,
                    &sel,
                    current_sequence_offset,
                    min_freq,
                    max_freq,
                    overlay_scroll,
                    time_res,
                    zoom,
                    display_w as f64,
                    display_h as f64,
                );
                if dragging {
                    spectrogram_renderer::draw_harmonic_shadows_shifted(
                        &ctx,
                        &sel,
                        current_sequence_offset,
                        min_freq,
                        max_freq,
                        overlay_scroll,
                        time_res,
                        zoom,
                        display_w as f64,
                        display_h as f64,
                    );
                }
            }

            // Draw saved annotation selections (skip in xform view)
            if !xform_on {
                if state.sequence_mode_enabled.get_untracked() {
                    let mut drawn_files = std::collections::HashSet::new();
                    for slice in &sequence_slices {
                        if !drawn_files.insert(slice.file_index) {
                            continue;
                        }
                        let Some(Some(set)) = annotation_store.sets.get(slice.file_index) else {
                            continue;
                        };
                        let slice_offset = crate::sequence_timeline::member_global_offset_for_file(state, slice.file_index)
                            .unwrap_or(0.0);
                        spectrogram_renderer::draw_annotations_shifted(
                            &ctx,
                            set,
                            &selected_annotation_ids,
                            slice_offset,
                            min_freq,
                            max_freq,
                            overlay_scroll,
                            time_res,
                            zoom,
                            display_w as f64,
                            display_h as f64,
                        );
                    }
                } else if let Some(file_idx_val) = idx {
                    if let Some(Some(set)) = annotation_store.sets.get(file_idx_val) {
                        spectrogram_renderer::draw_annotations_shifted(
                            &ctx,
                            set,
                            &selected_annotation_ids,
                            current_sequence_offset,
                            min_freq,
                            max_freq,
                            overlay_scroll,
                            time_res,
                            zoom,
                            display_w as f64,
                            display_h as f64,
                        );
                    }
                }
            }

            // Draw filter band overlay when hovering a slider
            if filter_enabled {
                if let Some(band) = filter_hovering {
                    spectrogram_renderer::draw_filter_overlay(
                        &ctx,
                        band,
                        state.filter_freq_low.get_untracked(),
                        state.filter_freq_high.get_untracked(),
                        state.filter_band_mode.get_untracked(),
                        min_freq,
                        max_freq,
                        display_w as f64,
                        display_h as f64,
                    );
                }
            }

            // Draw PSD hover frequency overlays
            {
                let psd_hovers = state.psd_hover_freqs.get();
                if !psd_hovers.is_empty() && max_freq > min_freq {
                    let dh = display_h as f64;
                    let dw = display_w as f64;
                    for (freq, label, color) in &psd_hovers {
                        if *freq < min_freq || *freq > max_freq { continue; }
                        let y = dh * (1.0 - (freq - min_freq) / (max_freq - min_freq));
                        // Horizontal line
                        ctx.set_stroke_style_str(color);
                        ctx.set_line_width(1.5);
                        let _ = ctx.set_line_dash(&js_sys::Array::of2(
                            &JsValue::from(4.0),
                            &JsValue::from(3.0),
                        ));
                        ctx.begin_path();
                        ctx.move_to(0.0, y);
                        ctx.line_to(dw, y);
                        ctx.stroke();
                        let _ = ctx.set_line_dash(&js_sys::Array::new());
                        // Label
                        ctx.set_fill_style_str(color);
                        ctx.set_font("10px monospace");
                        let _ = ctx.fill_text(label, 4.0, y - 3.0);
                    }
                }
            }

            if visible_time <= 0.0 { return; }
            let px_per_sec = display_w as f64 / visible_time;

            // Draw static position marker when not playing
            if !is_playing && canvas_tool == CanvasTool::Hand {
                let here_x = display_w as f64 * 0.10;
                let here_time = crate::sequence_timeline::global_time_for_current(
                    state,
                    render_scroll + visible_time * 0.10,
                );
                state.play_from_here_time.set(here_time);
                ctx.set_stroke_style_str("rgba(100, 160, 255, 0.35)");
                ctx.set_line_width(1.5);
                let _ = ctx.set_line_dash(&js_sys::Array::of2(
                    &wasm_bindgen::JsValue::from_f64(4.0),
                    &wasm_bindgen::JsValue::from_f64(3.0),
                ));
                ctx.begin_path();
                ctx.move_to(here_x, 0.0);
                ctx.line_to(here_x, display_h as f64);
                ctx.stroke();
                let _ = ctx.set_line_dash(&js_sys::Array::new());
            }

            // Draw bookmark dots (yellow circles at top edge)
            ctx.set_fill_style_str("rgba(255, 200, 50, 0.9)");
            for bm in &bookmarks {
                let x = (bm.time - scroll) * px_per_sec;
                if x >= 0.0 && x <= display_w as f64 {
                    ctx.begin_path();
                    let _ = ctx.arc(x, 6.0, 4.0, 0.0, std::f64::consts::TAU);
                    let _ = ctx.fill();
                }
            }
        }
    }});

    // Effect 4: auto-scroll to follow playhead during playback
    // Supports temporary suspension: when the user manually scrolls, following
    // pauses until the playhead is back on-screen for 500 ms continuously.
    Effect::new(move || {
        let playhead = state.playhead_time.get();
        let is_playing = state.is_playing.get();
        let follow = state.follow_cursor.get();
        // Use get_untracked to avoid recursive Effect invocation — this Effect
        // already re-runs via playhead_time / is_playing / follow_cursor changes.
        let suspended = state.follow_suspended.get_untracked();

        if !follow {
            return;
        }
        if !is_playing {
            // Reset suspension when playback stops so next play starts fresh
            if suspended {
                state.follow_suspended.set(false);
                state.follow_visible_since.set(None);
            }
            return;
        }

        let Some(canvas_el) = canvas_ref.get() else { return };
        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
        let display_w = canvas.width() as f64;
        if display_w == 0.0 { return; }

        let files = state.files.get_untracked();
        let idx = state.current_file_index.get_untracked();
        let (time_res, _) = idx
            .and_then(|i| files.get(i))
            .map(|f| (f.spectrogram.time_resolution, f.audio.duration_secs))
            .unwrap_or((1.0, 0.0));
        let zoom = state.zoom_level.get_untracked();
        let scroll = state.scroll_offset.get_untracked();
        let duration = crate::sequence_timeline::effective_total_duration_for_current(state);

        let visible_time = (display_w / zoom) * time_res;
        let playhead_rel = playhead - scroll;

        if suspended {
            let playhead_visible = playhead_rel >= 0.0 && playhead_rel <= visible_time;
            if playhead_visible {
                let now = js_sys::Date::now(); // milliseconds
                match state.follow_visible_since.get_untracked() {
                    None => {
                        state.follow_visible_since.set(Some(now));
                    }
                    Some(since) if now - since >= 500.0 => {
                        // Playhead has been on-screen for 500 ms — resume following
                        state.follow_suspended.set(false);
                        state.follow_visible_since.set(None);
                    }
                    _ => {}
                }
            } else {
                // Playhead wandered off-screen; reset the visibility timer
                state.follow_visible_since.set(None);
            }
            return;
        }

        // Normal follow: scroll when playhead nears the edge
        if playhead_rel > visible_time * 0.8 || playhead_rel < 0.0 {
            let max_scroll = (duration - visible_time).max(0.0);
            state.scroll_offset.set((playhead - visible_time * 0.2).max(0.0).min(max_scroll));
        }
    });

    // Effect 5: pre-fetch tiles ahead of the viewport and at the start of the file.
    // Debounced at 200ms so it doesn't fire at 60fps during playback.
    {
        let prefetch_handle: Rc<Cell<Option<i32>>> = Rc::new(Cell::new(None));

        Effect::new({
            let disposed = disposed.clone();
            move || {
            // Subscribe to coarse-grained signals (NOT playhead_time)
            let _scroll = state.scroll_offset.get();
            let _zoom = state.zoom_level.get();
            let _playing = state.is_playing.get();
            let _file_idx = state.current_file_index.get();
            let _main_view = state.main_view.get();
            let _reassign = state.reassign_enabled.get();
            let _flow = state.flow_enabled.get();
            // NOTE: intentionally NOT subscribing to tile_ready_signal here —
            // that would create a feedback loop (tile completes -> prefetch fires -> schedules more).
            // Scroll/zoom/playing changes are sufficient triggers for prefetch.

            // Cancel previous debounce timer
            if let Some(h) = prefetch_handle.get() {
                let _ = web_sys::window().unwrap().clear_timeout_with_handle(h);
            }

            let handle_rc = prefetch_handle.clone();
            let disposed_rc = disposed.clone();
            let cb = Closure::once(move || {
                if disposed_rc.load(Ordering::Relaxed) { return; }
                use crate::canvas::tile_cache;

                handle_rc.set(None);

                let main_view = state.main_view.get_untracked();
                if matches!(main_view, MainView::Waveform | MainView::ZcChart) {
                    return;
                }

                let Some(file_idx) = state.current_file_index.get_untracked() else { return };
                let (total_samples, sample_rate, time_res) = state.files.with_untracked(|files| {
                    files.get(file_idx).map(|f| {
                        (f.audio.source.total_samples() as usize, f.audio.sample_rate, f.spectrogram.time_resolution)
                    })
                }).unwrap_or((0, 44100, 0.01));
                if total_samples == 0 { return; }

                let zoom = state.zoom_level.get_untracked();
                let scroll = state.scroll_offset.get_untracked();
                let canvas_w = state.spectrogram_canvas_width.get_untracked();
                let visible_time = if zoom > 0.0 { (canvas_w / zoom) * time_res } else { 1.0 };
                let render_scroll = crate::sequence_timeline::local_scroll_for_current(state, scroll);
                let viewport_right = render_scroll + visible_time;

                let is_playing = state.is_playing.get_untracked();
                let center = if is_playing {
                    let playhead = state.playhead_time.get_untracked();
                    crate::sequence_timeline::local_time_for_current(state, playhead).max(viewport_right)
                } else {
                    viewport_right
                };

                let flow_on = state.flow_enabled.get_untracked();
                let flow_algo = if flow_on {
                    let display = state.spectrogram_display.get_untracked();
                    Some(match display {
                        SpectrogramDisplay::FlowOptical => FlowAlgo::Optical,
                        SpectrogramDisplay::PhaseCoherence => FlowAlgo::PhaseCoherence,
                        SpectrogramDisplay::FlowCentroid => FlowAlgo::Centroid,
                        SpectrogramDisplay::FlowGradient => FlowAlgo::Gradient,
                        SpectrogramDisplay::Phase => FlowAlgo::Phase,
                    })
                } else {
                    None
                };

                let reassign = state.reassign_enabled.get_untracked();

                let (ahead_secs, max_prefetch) = if is_playing {
                    (15.0, 60)  // aggressive prefetch during playback
                } else {
                    (5.0, 30)
                };

                tile_cache::schedule_prefetch_tiles(
                    state,
                    file_idx,
                    total_samples,
                    sample_rate,
                    center,
                    ahead_secs,
                    3.0,  // keep first 3 seconds ready
                    zoom,
                    flow_algo,
                    reassign,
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
            prefetch_handle.set(Some(h));
        }});

        // Note: pending prefetch timeout (200ms) is not explicitly cancelled on
        // disposal — the callback checks the `disposed` flag and exits early.
    }

    // Effect 6: background preload — progressively pre-compute tiles for the whole file
    // at the current LOD, expanding outward from the viewport center.
    Effect::new(move || {
        let _file_idx = state.current_file_index.get();
        let _zoom = state.zoom_level.get();
        let _loading = state.loading_files.get();
        let _fft = state.spect_fft_mode.get();

        use crate::canvas::tile_cache;

        // Don't preload while still loading a file
        if state.loading_files.with_untracked(|v| !v.is_empty()) {
            return;
        }

        let Some(file_idx) = state.current_file_index.get_untracked() else {
            tile_cache::stop_background_preload();
            return;
        };

        let total_samples = state.files.with_untracked(|files| {
            files.get(file_idx).map(|f| f.audio.source.total_samples() as usize).unwrap_or(0)
        });
        if total_samples == 0 {
            tile_cache::stop_background_preload();
            return;
        }

        let zoom = state.zoom_level.get_untracked();
        let lod = tile_cache::select_lod(zoom);
        let max_tiles = tile_cache::tile_count_for_samples(total_samples, lod);
        if max_tiles == 0 { return; }

        // Compute center tile from current viewport
        let scroll = crate::sequence_timeline::local_scroll_for_current(state, state.scroll_offset.get_untracked());
        let time_res = state.files.with_untracked(|files| {
            files.get(file_idx).map(|f| f.spectrogram.time_resolution).unwrap_or(0.01)
        });
        let canvas_w = state.spectrogram_canvas_width.get_untracked();
        let visible_time = if zoom > 0.0 { (canvas_w / zoom) * time_res } else { 1.0 };
        let center_time = scroll + visible_time / 2.0;
        let ratio = tile_cache::lod_ratio(lod);
        let center_col = (center_time / time_res) as f64 * ratio;
        let center_tile = (center_col / tile_cache::TILE_COLS as f64) as usize;

        // Bump generation to cancel any stale preload
        state.bg_preload_gen.update(|g| *g = g.wrapping_add(1));
        let generation = state.bg_preload_gen.get_untracked();

        tile_cache::start_background_preload(state, file_idx, lod, center_tile, max_tiles, generation);
    });

    // Stop background preload on component disposal
    on_cleanup(move || {
        state.bg_preload_gen.update(|g| *g = g.wrapping_add(1));
        crate::canvas::tile_cache::stop_background_preload();
    });

    // ── Event handler delegates ────────────────────────────────────────────────
    let on_mousedown = move |ev: web_sys::MouseEvent| {
        spectrogram_events::on_mousedown(ev, ix, &canvas_ref, state);
    };
    let on_mousemove = move |ev: web_sys::MouseEvent| {
        spectrogram_events::on_mousemove(ev, ix, &canvas_ref, state);
    };
    let on_mouseleave = move |ev: web_sys::MouseEvent| {
        spectrogram_events::on_mouseleave(ev, ix, state);
    };
    let on_mouseup = move |ev: web_sys::MouseEvent| {
        spectrogram_events::on_mouseup(ev, ix, &canvas_ref, state);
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

    view! {
        <div class="spectrogram-container"
            style=move || {
                if state.axis_drag_start_freq.get().is_some() || state.mouse_in_label_area.get() {
                    return "cursor: crosshair; touch-action: none;".to_string();
                }
                if state.spec_drag_handle.get().is_some() || state.spec_hover_handle.get().is_some() {
                    return "cursor: ns-resize; touch-action: none;".to_string();
                }
                match state.canvas_tool.get() {
                    CanvasTool::Hand => if state.is_dragging.get() {
                        "cursor: grabbing; touch-action: none;".to_string()
                    } else {
                        "cursor: grab; touch-action: none;".to_string()
                    },
                    CanvasTool::Selection => "cursor: crosshair; touch-action: none;".to_string(),
                }
            }
        >
            <canvas
                node_ref=canvas_ref
                on:wheel=on_wheel
                on:mousedown=on_mousedown
                on:mousemove=on_mousemove
                on:mouseup=on_mouseup
                on:mouseleave=on_mouseleave
                on:dblclick=on_dblclick
                on:touchstart=on_touchstart
                on:touchmove=on_touchmove
                on:touchend=on_touchend
            />
            // DOM playhead overlay — decoupled from heavy canvas redraws
            <div
                class="playhead-line"
                style:transform=move || {
                    let playhead = state.playhead_time.get();
                    let scroll = state.scroll_offset.get();
                    let zoom = state.zoom_level.get();
                    let cw = state.spectrogram_canvas_width.get();
                    let files = state.files.get_untracked();
                    let idx = state.current_file_index.get_untracked();
                    let time_res = idx.and_then(|i| files.get(i))
                        .map(|f| f.spectrogram.time_resolution)
                        .unwrap_or(1.0);
                    let visible_time = (cw / zoom) * time_res;
                    let px_per_sec = if visible_time > 0.0 { cw / visible_time } else { 0.0 };
                    let x = (playhead - scroll) * px_per_sec;
                    format!("translateX({:.1}px)", x)
                }
                style:display=move || if state.is_playing.get() { "block" } else { "none" }
            />
            // Time-axis hover tooltip (shows full date/time/timezone + source)
            {move || {
                time_axis_tooltip.get().map(|(x, text)| {
                    view! {
                        <div
                            class="time-axis-tooltip"
                            style:left=format!("{}px", x)
                        >
                            {text}
                        </div>
                    }
                })
            }}
        </div>
    }
}

