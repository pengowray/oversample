//! MP4 video export: render spectrogram frames + DSP-processed audio into an MP4 file
//! using the WebCodecs API and mp4-muxer JS library.

pub mod calls;
pub mod formants;
pub mod wave_pane;

use crate::state::store_fields::*;
use std::cell::RefCell;
use std::rc::Rc;

use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

use crate::abstract_view;
use crate::audio::export::{
    build_export_params, export_output_rate, get_selected_regions, not_loaded_text,
    save_export_bytes, show_export_failed, video_file_name, RegionError, RegionProcessor,
};
use crate::audio::webcodecs_bindings as wc;
use crate::canvas::freq_adjustments::compute_freq_adjustments;
use crate::canvas::spectrogram_renderer::{
    self, Colormap, ColormapMode, SpectDisplaySettings, TileSource,
};
use crate::canvas::voice_marks::{FormantDots, MarksView};
use crate::canvas::xform_picture;
use crate::components::pip::video as pip_video;
use crate::state::{
    AppState, AudioCodecOption, MainView, VideoCodec, VideoFreqRange, VideoViewMode,
};
use crate::web_util::yield_now;

/// Video bitrate (bits per second) of a flat picture at 30 fps.
const DEFAULT_VIDEO_BITRATE: u32 = 2_000_000;

/// More bits, for each pixel of a part whose whole picture changes in every
/// frame.
const BITS_PER_MOVING_PIXEL: f64 = 0.25;

/// Bits per second for the video. A 3D picture has shading that changes
/// across every call, and 60 fps has twice the frames. `moving`: pixels of the
/// Garden box.
fn video_bitrate(fps: f64, in_3d: bool, moving: f64) -> u32 {
    let mut rate = f64::from(DEFAULT_VIDEO_BITRATE);
    if in_3d {
        rate *= 2.0;
    }
    rate += moving * 30.0 * BITS_PER_MOVING_PIXEL;
    if fps > 30.0 {
        rate *= 1.5;
    }
    rate as u32
}

/// An MP4 export has the Abstract view when the main view is that. In the other
/// views it has the spectrogram. Tracked.
pub fn is_abstract(state: AppState) -> bool {
    state.viewmode.main_view().get() == MainView::Abstract
}

/// Whether an MP4 export is in 3D: the user's own tick of "3D", else what
/// the main view shows. Tracked.
pub fn in_3d(state: AppState) -> bool {
    let own = state.export.video_3d().get();
    !is_abstract(state) && own.unwrap_or_else(|| crate::view_3d::shown(state))
}

/// The 3D picture of a video and how it is set.
struct ThreeD {
    surface: crate::view_3d::ExportSurface,
    /// Height of the loudest sound, in percent of the picture's height.
    height_pct: f64,
    see_through_pct: f64,
    front_opacity_pct: f64,
}

/// Default audio bitrate (bits per second).
const DEFAULT_AUDIO_BITRATE: u32 = 128_000;

/// Seconds between keyframes of a fixed picture.
const KEYFRAME_SECS: f64 = 2.0;
/// Seconds between keyframes of a scrolling picture, where every pixel
/// changes.
const SCROLLING_KEYFRAME_SECS: f64 = 0.5;

/// Snapshot of all rendering parameters captured at export start.
struct RenderParams {
    file_id: u64,
    total_cols: usize,
    time_res: f64,
    duration: f64,
    start_time: f64,
    /// The frequency at the top of the tiles.
    file_max_freq: f64,
    freq_crop_lo: f64,
    freq_crop_hi: f64,
    colormap: ColormapMode,
    display_settings: SpectDisplaySettings,
    /// What PASS, the notch filter and noise reduction change in XForm's
    /// picture, in dB for each row of a tile.
    freq_adjustments: Option<Vec<f32>>,
    min_freq: f64,
    max_freq: f64,
    canvas_w: u32,
    /// Height of the spectrogram.
    canvas_h: u32,
    /// How far the spectrogram goes on past each side of the view in 3D, whole px
    /// ([`crate::view_3d::Floor::side`]). 0 in a flat video.
    side: f64,
    /// Height of the whole picture: more than `canvas_h` with a waveform
    /// under the spectrogram.
    frame_h: u32,
    /// The waveform under the spectrogram.
    pane: Option<wave_pane::WavePane>,
    shield_style: crate::state::ShieldStyle,
    /// The annotations to draw, already filtered. `None` draws none.
    annotations: Option<crate::annotations::AnnotationSet>,
    /// The source layers to draw, computed for the whole video. `None`
    /// draws none.
    layers: Option<crate::source_layers::export::ExportLayers>,
    /// The Abstract view's pictures, over a grey spectrogram.
    strokes: Option<abstract_view::ForVideo>,
    formants: Option<formants::ForVideo>,
    calls: Option<calls::ForVideo>,
}

impl RenderParams {
    /// Width of the spectrogram with both its sides, px.
    fn drawn_w(&self) -> f64 {
        f64::from(self.canvas_w) + 2.0 * self.side
    }

    /// Where the drawn spectrogram of a frame that starts at `scroll` s starts, and how
    /// long it is, in seconds.
    fn drawn_times(&self, zoom: f64, scroll: f64) -> (f64, f64) {
        let secs = |px: f64| px / zoom * self.time_res;
        (scroll - secs(self.side), secs(self.drawn_w()))
    }

    /// The part of the recording in a frame that starts at `scroll` s, for marks
    /// over the spectrogram.
    fn marks_view(&self, zoom: f64, scroll: f64) -> MarksView {
        MarksView {
            scroll_s: scroll,
            px_per_sec: zoom / self.time_res,
            min_freq: self.min_freq,
            max_freq: self.max_freq,
            width: f64::from(self.canvas_w),
            height: f64::from(self.canvas_h),
            axis_width: 0.0,
        }
    }

    /// Where the Abstract view draws a frame that starts at `scroll` s.
    fn abstract_place(&self, scroll: f64, zoom: f64) -> abstract_view::Place {
        let px_per_s = zoom / self.time_res;
        abstract_view::Place {
            start_x: -scroll * px_per_s,
            left: 0.0,
            right: f64::from(self.canvas_w),
            top: 0.0,
            height: f64::from(self.canvas_h),
            px_per_s,
            min_freq: self.min_freq,
            max_freq: self.max_freq,
        }
    }

    /// Makes the Abstract view's pictures for a frame.
    async fn make_strokes(&mut self, scroll: f64, zoom: f64, analysed: impl Fn(f64)) {
        let place = self.abstract_place(scroll, zoom);
        if let Some(strokes) = &mut self.strokes {
            strokes.step(place, analysed).await;
        }
    }
}

/// What an MP4 export covers, chosen the way the export chooses it: the
/// first selected region annotation, else the selection, else the whole
/// file. Tracks the signals it reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoSource {
    pub start: f64,
    pub end: f64,
    /// The annotation's or selection's low and high frequency, when it has
    /// both.
    pub band: Option<(f64, f64)>,
    /// The range comes from an annotation.
    pub annotation: bool,
}

pub fn video_source(state: &AppState) -> Option<VideoSource> {
    use crate::annotations::AnnotationKind;
    fn band(lo: Option<f64>, hi: Option<f64>) -> Option<(f64, f64)> {
        match (lo, hi) {
            (Some(lo), Some(hi)) if hi > lo => Some((lo, hi)),
            _ => None,
        }
    }
    let id = state.current_file_id_tracked()?;
    let selected = state.annotations.selected_ids().get();
    if !selected.is_empty() {
        let region = state.annotations.store().with(|store| {
            store
                .get(id)?
                .annotations
                .iter()
                .filter(|a| selected.contains(&a.id))
                .find_map(|a| match &a.kind {
                    AnnotationKind::Region(r) => Some(r.clone()),
                    _ => None,
                })
        });
        if let Some(r) = region {
            return Some(VideoSource {
                start: r.time_start,
                end: r.time_end,
                band: band(r.freq_low, r.freq_high),
                annotation: true,
            });
        }
    }
    if let Some(sel) = state.interaction.selection().get() {
        return Some(VideoSource {
            start: sel.time_start,
            end: sel.time_end,
            band: band(sel.freq_low, sel.freq_high),
            annotation: false,
        });
    }
    let index = state.library.current_index().get()?;
    let duration = state
        .library
        .files()
        .with(|files| files.get(index).map(|f| f.audio.source.duration_secs()))?;
    Some(VideoSource {
        start: 0.0,
        end: duration,
        band: None,
        annotation: false,
    })
}

/// True when the "Frequency range" select offers `choice`: "Up to 24 kHz"
/// when a 1:1 video's sound stops below the file's top (`sound_top`, from
/// [`crop_hz`]), and the two selection choices when the export's range has
/// both frequencies (`band`).
pub fn freq_range_offered(
    choice: VideoFreqRange,
    sound_top: Option<f64>,
    band: Option<(f64, f64)>,
) -> bool {
    match choice {
        VideoFreqRange::View => true,
        VideoFreqRange::Sound => sound_top.is_some(),
        VideoFreqRange::Selection | VideoFreqRange::SelectionTop => band.is_some(),
    }
}

/// The choice an export uses: the saved one when it is offered, else "Same
/// as the view". The saved choice is kept for later exports.
pub fn effective_freq_range(
    saved: VideoFreqRange,
    sound_top: Option<f64>,
    band: Option<(f64, f64)>,
) -> VideoFreqRange {
    if freq_range_offered(saved, sound_top, band) {
        saved
    } else {
        VideoFreqRange::View
    }
}

/// The low and high frequency (Hz) of the video's picture for `choice`.
/// `view` is what the spectrogram shows now, `nyquist` the top of its tiles.
pub fn picture_freq_range(
    choice: VideoFreqRange,
    view: (f64, f64),
    nyquist: f64,
    sound_top: Option<f64>,
    band: Option<(f64, f64)>,
) -> (f64, f64) {
    let view = (view.0.max(0.0), view.1.min(nyquist));
    // A view above the top of resampled tiles, where there is no picture.
    let view = if view.0 < view.1 {
        view
    } else {
        (0.0, nyquist)
    };
    match (
        effective_freq_range(choice, sound_top, band),
        sound_top,
        band,
    ) {
        // Left as the view when the view starts above the sound.
        (VideoFreqRange::Sound, Some(top), _) if view.0 < top => (view.0, view.1.min(top)),
        (VideoFreqRange::Selection, _, Some((lo, hi))) if lo < nyquist => {
            (lo.max(0.0), hi.min(nyquist))
        }
        (VideoFreqRange::SelectionTop, _, Some((_, hi))) => (0.0, hi.min(nyquist)),
        _ => view,
    }
}

/// Where a scrolling video's view starts when its playhead is at
/// `spect_time`: a quarter of the way in, inside the file.
fn scroll_at(spect_time: f64, visible: f64, duration: f64) -> f64 {
    (spect_time - visible * 0.25)
        .max(0.0)
        .min((duration - visible).max(0.0))
}

/// The zoom (pixels per spectrogram column) and the seconds in view of a
/// scrolling video `vid_w` pixels wide: the app's view, scaled to the
/// video's width.
pub fn scrolling_view(app_zoom: f64, app_canvas_w: f64, vid_w: f64, time_res: f64) -> (f64, f64) {
    let zoom = if app_canvas_w > 0.0 {
        app_zoom * (vid_w / app_canvas_w)
    } else {
        app_zoom
    };
    (zoom, (vid_w / zoom) * time_res)
}

/// The times (s) the video's pictures show: the export's range, or for a
/// scrolling video, from the first frame's left edge to the last frame's
/// right edge, `visible` seconds wide.
pub fn picture_time_range(
    mode: VideoViewMode,
    start: f64,
    end: f64,
    visible: f64,
    duration: f64,
) -> (f64, f64) {
    match mode {
        VideoViewMode::StaticPlayhead => (start, end),
        VideoViewMode::ScrollingView => (
            scroll_at(start, visible, duration),
            scroll_at(end, visible, duration) + visible,
        ),
    }
}

/// Check if video export is available in this browser.
pub fn is_available() -> bool {
    wc::has_video_encoder() && wc::has_mp4_muxer()
}

/// Launch the async video export. Call from a button click handler.
pub fn start_export(state: &AppState) {
    let state = *state;
    leptos::task::spawn_local(async move {
        state.export.cancel().set(false);
        state.export.progress().set(Some(0.0));
        state.export.status().set(Some("Preparing...".to_string()));

        match export_video_impl(&state).await {
            Ok(note) => {
                state.export.progress().set(None);
                state.export.status().set(None);
                if state.export.cancel().get_untracked() {
                    log::info!("Video export cancelled");
                } else {
                    log::info!("Video export complete");
                    if let Some(note) = note {
                        show_export_note(&state, note);
                    }
                }
            }
            // A cancel while the audio was read.
            Err(e) if e.is_null() => {
                state.export.progress().set(None);
                state.export.status().set(None);
            }
            Err(e) => {
                let msg = e.as_string().unwrap_or_else(|| format!("{e:?}"));
                show_export_failed(&state, &msg);
            }
        }
    });
}

/// Shows `text` in the export status line for 10 s, after an export that
/// was saved.
fn show_export_note(state: &AppState, text: String) {
    let state = *state;
    state.export.status().set(Some(text.clone()));
    leptos::task::spawn_local(async move {
        crate::web_util::sleep_ms(10_000).await;
        if state.export.status().try_get_untracked().flatten().as_ref() == Some(&text) {
            let _ = state.export.status().try_set(None);
        }
    });
}

/// Makes and saves the video. Gives a note to show once it is saved, when
/// it was made without something the user asked for.
async fn export_video_impl(state: &AppState) -> Result<Option<String>, JsValue> {
    log::info!("Video export: starting...");

    // Gather file info
    let file =
        untrack(|| state.current_file()).ok_or_else(|| JsValue::from_str("No file loaded"))?;
    // Not deleted when the file is closed during the export.
    let _stored = crate::opfs_audio::files_of(file.id);
    let file_id = file.id;
    let sample_rate = file.audio.sample_rate;
    let source = &file.audio.source;

    // Determine time range (same logic as WAV export)
    let regions = get_selected_regions(state);
    let use_region_focus = state.annotations.export_use_region_focus().get_untracked();

    let VideoSource {
        start: start_time,
        end: end_time,
        band,
        ..
    } = untrack(|| video_source(state)).ok_or_else(|| JsValue::from_str("No file loaded"))?;

    log::info!("Video export: time range {start_time:.2}s - {end_time:.2}s");

    if end_time <= start_time {
        return Err(JsValue::from_str("Invalid time range"));
    }

    // Video resolution
    let resolution = state.export.video_resolution().get_untracked();
    let canvas_w_hint = state
        .viewmode
        .spectrogram_canvas_width()
        .get_untracked()
        .max(320.0) as u32;
    let canvas_h_hint = 400u32; // reasonable default for spectrogram height
    let (vid_w, vid_h) = resolution.dimensions(canvas_w_hint, canvas_h_hint);
    // Ensure even dimensions (required by most codecs)
    let vid_w = ((vid_w + 1) & !1).max(2);
    let vid_h = ((vid_h + 1) & !1).max(2);

    // The spectrogram's part of the height, above the waveform.
    let wants_wave = untrack(|| wave_pane::wanted(*state));
    let spec_h = if wants_wave {
        vid_h - wave_pane::height(*state, vid_h)
    } else {
        vid_h
    };

    let fps = state.export.video_fps().get_untracked().per_second();
    let wants_3d = untrack(|| in_3d(*state));

    // Codec
    let codec_str = match state.export.video_codec().get_untracked() {
        VideoCodec::H264 => wc::h264_codec(vid_w, vid_h, fps),
        VideoCodec::Av1 => wc::AV1_CODEC,
    };

    log::info!("Video export: {vid_w}x{vid_h} codec={codec_str}");
    log::info!(
        "Video export: has_video_encoder={}, has_audio_encoder={}, has_mp4_muxer={}",
        wc::has_video_encoder(),
        wc::has_audio_encoder(),
        wc::has_mp4_muxer()
    );

    // Check codec support
    if !wc::is_video_config_supported(codec_str, vid_w, vid_h, fps).await {
        return Err(JsValue::from_str(&format!(
            "Video codec {} not supported at {}x{}, {} fps",
            codec_str, vid_w, vid_h, fps
        )));
    }
    log::info!("Video export: codec supported");

    // Snapshot rendering parameters from current state
    let time_res = file.spectrogram.time_resolution;
    let xform = xform_picture::PictureXform::of_tiles_now(*state);
    let file_max_freq =
        xform_picture::tiles_top(file.spectrogram.max_freq, sample_rate, xform.resample);
    let max_display_freq = state.view.max_display_freq().get_untracked();
    let min_display_freq = state.view.min_display_freq().get_untracked();
    let view_freqs = (
        min_display_freq.unwrap_or(0.0),
        max_display_freq.unwrap_or(file_max_freq).min(file_max_freq),
    );
    // "Frequency range". The frequency axis, the annotation boxes and the
    // source layers all take these two numbers, so they stay lined up.
    let (min_freq, max_freq) = picture_freq_range(
        state.export.video_freq_range().get_untracked(),
        view_freqs,
        file_max_freq,
        crop_hz(state.playback.mode().get_untracked(), sample_rate),
        band,
    );
    let freq_crop_lo = min_freq / file_max_freq;
    let freq_crop_hi = (max_freq / file_max_freq).min(1.0);

    let hfr_enabled = state.viewmode.hfr_enabled().get_untracked();
    let colormap_pref = state.spect.colormap_preference().get_untracked();
    let hfr_colormap_pref = state.spect.hfr_colormap_preference().get_untracked();
    let band_ff_lo = state.filter.band_ff_freq_lo().get_untracked();
    let band_ff_hi = state.filter.band_ff_freq_hi().get_untracked();

    let colormap = xform_picture::colours(
        colormap_pref,
        hfr_enabled.then_some((hfr_colormap_pref, (band_ff_lo, band_ff_hi))),
        file_max_freq,
        xform.on,
    );

    let (spect_floor, spect_range) = untrack(|| state.spect_floor_range());
    let spect_gamma = state.spect.gamma().get_untracked();
    let spect_gain = state.spect.gain_db().get_untracked();

    // As the spectrogram component does it: tiles are drawn in dBFS.
    let (display_boost, _) = untrack(|| xform_picture::gain(*state));
    let total_cols = {
        let tc = file.spectrogram.total_columns;
        if tc > 0 {
            tc
        } else {
            file.spectrogram.columns.len()
        }
    };

    let display_settings = SpectDisplaySettings {
        floor_db: spect_floor,
        range_db: spect_range,
        gamma: spect_gamma,
        gain_db: spect_gain + display_boost,
        smear_tint: state.spect.smear().get_untracked() == crate::state::SmearShown::Rose,
    };

    // The view of each kind of video: its zoom (pixels per spectrogram
    // column) and the seconds it shows.
    let view_mode = state.export.video_view_mode().get_untracked();
    let export_duration = end_time - start_time;
    let duration = file.audio.source.duration_secs();
    let (zoom, visible_time) = match view_mode {
        // The whole export range across the video.
        VideoViewMode::StaticPlayhead => {
            (vid_w as f64 / (export_duration / time_res), export_duration)
        }
        VideoViewMode::ScrollingView => scrolling_view(
            state.view.zoom_level().get_untracked(),
            state.viewmode.spectrogram_canvas_width().get_untracked(),
            vid_w as f64,
            time_res,
        ),
    };

    let annotations = shown_annotations(state);
    let pane = wants_wave
        .then(|| {
            wave_pane::WavePane::new(
                *state,
                file.clone(),
                vid_w,
                vid_h - spec_h,
                view_mode == VideoViewMode::StaticPlayhead,
                annotations.as_ref(),
            )
        })
        .transpose()?;
    // In 3D the pictures go on past both sides of the view.
    let floor = wants_3d.then(|| {
        let tilt = state.spect.tilt_3d().get_untracked();
        crate::view_3d::Floor::new(f64::from(vid_w), f64::from(spec_h), tilt)
    });
    let side = floor.map_or(0.0, |f| f.side());
    let drawn_times = {
        let (from, to) =
            picture_time_range(view_mode, start_time, end_time, visible_time, duration);
        let beside = side * time_res / zoom;
        ((from - beside).max(0.0), (to + beside).min(duration))
    };
    let mut render = RenderParams {
        file_id,
        total_cols,
        time_res,
        duration: file.audio.source.duration_secs(),
        start_time,
        file_max_freq,
        freq_crop_lo,
        freq_crop_hi,
        colormap,
        display_settings,
        freq_adjustments: compute_freq_adjustments(
            state,
            file_max_freq,
            state.spect.fft_mode().get_untracked().max_fft_size() / 2 + 1,
        ),
        min_freq,
        max_freq,
        canvas_w: vid_w,
        canvas_h: spec_h,
        side,
        frame_h: vid_h,
        pane,
        shield_style: state.viewmode.shield_style().get_untracked(),
        annotations,
        layers: None,
        strokes: None,
        formants: None,
        calls: None,
    };

    // ── Audio settings ───────────────────────────────────────────────────────
    let region = if !regions.is_empty() {
        Some(&regions[0].1)
    } else {
        None
    };
    let audio_params = build_export_params(state, region, use_region_focus, sample_rate);
    let views = crate::audio::streaming_playback::output_views(
        source.as_ref(),
        state.viewmode.channel_view().get_untracked(),
        sample_rate,
        &audio_params,
    );
    // The audio is processed a piece at a time once the encoders are set up
    // (see "Encode audio"), so a long video's audio is never held whole.
    let new_region = || {
        RegionProcessor::new(
            source.as_ref(),
            &views,
            sample_rate,
            start_time,
            end_time,
            &audio_params,
        )
        .for_listening()
    };
    let region_error = |e: RegionError| match e {
        RegionError::Cancelled => JsValue::NULL,
        RegionError::NotLoaded { at_secs } => JsValue::from_str(&not_loaded_text(at_secs)),
    };
    let output_rate = export_output_rate(sample_rate, &audio_params);
    // A standard rate: many players struggle with high rates.
    let final_rate = normalized_rate(output_rate);
    let n_channels = views.len().max(1) as u32;
    // Every mode gives one output sample for each source sample.
    let audio_duration = new_region().frames() as f64 / output_rate.max(1) as f64;
    // In time expansion mode, the audio is longer than the original time range.
    // Maps video (wall-clock) time back to spectrogram (original) time.
    let playback_speed = if audio_duration > 0.0 {
        export_duration / audio_duration
    } else {
        1.0
    };

    // ── Create offscreen canvas ──────────────────────────────────────────────
    let document = web_sys::window().unwrap().document().unwrap();
    let canvas: HtmlCanvasElement = document.create_element("canvas")?.dyn_into()?;
    canvas.set_width(vid_w);
    canvas.set_height(vid_h);
    let ctx: CanvasRenderingContext2d = canvas.get_context("2d")?.unwrap().dyn_into()?;

    // ── Set up encoders and muxer ────────────────────────────────────────────
    state
        .export
        .status()
        .set(Some("Setting up encoders...".to_string()));
    yield_now().await;

    // Resolve audio codec: (webcodecs_codec_str, muxer_codec_str) or None
    let audio_codec_choice = state.export.video_audio_codec().get_untracked();
    let resolved_audio: Option<(&str, &str)> = match audio_codec_choice {
        AudioCodecOption::NoAudio => {
            log::info!("Video export: audio disabled by user");
            None
        }
        AudioCodecOption::Aac => {
            if !wc::has_audio_encoder() {
                return Err(JsValue::from_str(
                    "AudioEncoder API not available in this browser",
                ));
            }
            log::info!("Video export: checking AAC support at {}Hz...", final_rate);
            if !wc::is_audio_config_supported(wc::AAC_WEBCODECS_CODEC, final_rate, n_channels).await
            {
                return Err(JsValue::from_str(&format!(
                    "AAC audio not supported at {}Hz in this browser",
                    final_rate
                )));
            }
            Some((wc::AAC_WEBCODECS_CODEC, wc::AAC_MUXER_CODEC))
        }
        AudioCodecOption::Opus => {
            if !wc::has_audio_encoder() {
                return Err(JsValue::from_str(
                    "AudioEncoder API not available in this browser",
                ));
            }
            log::info!("Video export: checking Opus support at {}Hz...", final_rate);
            if !wc::is_audio_config_supported(wc::OPUS_WEBCODECS_CODEC, final_rate, n_channels)
                .await
            {
                return Err(JsValue::from_str(&format!(
                    "Opus audio not supported at {}Hz in this browser",
                    final_rate
                )));
            }
            Some((wc::OPUS_WEBCODECS_CODEC, wc::OPUS_MUXER_CODEC))
        }
        AudioCodecOption::Auto => {
            if !wc::has_audio_encoder() {
                return Err(JsValue::from_str(
                    "AudioEncoder API not available. Select 'No audio' to export video without audio."
                ));
            }
            // Try AAC first, then Opus
            log::info!(
                "Video export: auto-detecting audio codec at {}Hz...",
                final_rate
            );
            if wc::is_audio_config_supported(wc::AAC_WEBCODECS_CODEC, final_rate, n_channels).await
            {
                log::info!("Video export: using AAC");
                Some((wc::AAC_WEBCODECS_CODEC, wc::AAC_MUXER_CODEC))
            } else if wc::is_audio_config_supported(
                wc::OPUS_WEBCODECS_CODEC,
                final_rate,
                n_channels,
            )
            .await
            {
                log::info!("Video export: AAC not supported, using Opus");
                Some((wc::OPUS_WEBCODECS_CODEC, wc::OPUS_MUXER_CODEC))
            } else {
                return Err(JsValue::from_str(
                    "No supported audio codec found (tried AAC and Opus). Select 'No audio' to export video without audio."
                ));
            }
        }
    };
    // ── Source layers ────────────────────────────────────────────────────────
    // Computed once the audio codec is known to work and before the encoders
    // are made, since this can take minutes.
    let mut note = None;
    render.layers = match untrack(|| crate::source_layers::export::wanted(*state)) {
        Some((target, shown)) => {
            let (from, to) = drawn_times;
            let place = crate::source_layers::overlay::Placement {
                rate: f64::from(target.rate),
                min_freq,
                max_freq,
                height: f64::from(spec_h),
                px_per_sec: zoom / time_res,
            };
            use crate::source_layers::export::Prepared;
            match crate::source_layers::export::prepare(
                *state, target, zoom, from, to, place, shown,
            )
            .await
            {
                Prepared::Layers(layers) => Some(layers),
                Prepared::Cancelled => return Ok(None),
                Prepared::Failed(text) => {
                    note = Some(text);
                    None
                }
            }
        }
        None => None,
    };

    if untrack(|| is_abstract(*state)) {
        let place = render.abstract_place(start_time, zoom);
        match abstract_view::ForVideo::new(*state, &file, place, view_mode).await {
            Ok(strokes) => render.strokes = Some(strokes),
            Err(why) => add_note(
                &mut note,
                format!("The Abstract view is not in the video: {why}."),
            ),
        }
        if state.export.cancel().get_untracked() {
            return Ok(None);
        }
    }
    if untrack(|| formants::wanted(*state)) {
        // As on screen, but the video can lack the strokes or the layers.
        let dots = FormantDots::over(render.strokes.is_some() || render.layers.is_some());
        render.formants = formants::ForVideo::new(*state, drawn_times, dots, |done| {
            state.export.status().set(Some(format!(
                "Measuring formants\u{2026} {}%",
                (done * 100.0) as u32
            )));
        })
        .await;
        if state.export.cancel().get_untracked() {
            return Ok(None);
        }
        if render.formants.is_none() {
            add_note(
                &mut note,
                "The formants are not in the video: the recording could not be read.".to_string(),
            );
        }
    }
    if untrack(|| calls::wanted(*state)) {
        // An annotation in the video has its own label.
        let labelled = render
            .annotations
            .as_ref()
            .map(crate::call_figures::labelled_at)
            .unwrap_or_default();
        render.calls = calls::ForVideo::new(*state, drawn_times, labelled, |done| {
            state.export.status().set(Some(format!(
                "Measuring calls\u{2026} {}%",
                (done * 100.0) as u32
            )));
        })
        .await;
        if state.export.cancel().get_untracked() {
            return Ok(None);
        }
        if render.calls.is_none() {
            add_note(
                &mut note,
                "The call measurements are not in the video: the recording could not be read."
                    .to_string(),
            );
        }
    }
    let analysed_status = |done: f64| {
        state.export.status().set(Some(format!(
            "Analysing the sound\u{2026} {}%",
            (done * 100.0) as u32
        )));
    };

    let wave_status = |done: f64| {
        state.export.status().set(Some(format!(
            "Reading the waveform... {}%",
            (done * 100.0) as u32
        )));
    };
    if let Some(pane) = &render.pane {
        pane.read_file(wave_status).await;
        if state.export.cancel().get_untracked() {
            return Ok(None);
        }
    }

    let mut boxes = if untrack(|| pip_video::wanted(*state)) {
        let size = (f64::from(vid_w), f64::from(vid_h));
        let made = pip_video::VideoBoxes::new(
            *state,
            file.clone(),
            size,
            (min_freq, max_freq),
            (start_time, end_time),
            playback_speed,
            render.layers.as_ref().map(|l| l.inset()),
        )
        .await;
        let Some((boxes, left_out)) = made else {
            return Ok(None);
        };
        if let Some(text) = left_out {
            add_note(&mut note, text);
        }
        Some(boxes)
    } else {
        None
    };

    // Made after the waits above and kept to the end: browsers allow only
    // a few WebGL pictures at once.
    let three = if let Some(floor) = floor {
        let surface = crate::view_3d::ExportSurface::new(floor);
        if surface.is_none() {
            render.side = 0.0;
            add_note(
                &mut note,
                "The video is flat: 3D needs WebGL 2, which is turned off or unavailable here."
                    .to_string(),
            );
        }
        surface.map(|surface| ThreeD {
            surface,
            height_pct: state.spect.height_3d().get_untracked(),
            see_through_pct: state.spect.see_through_3d().get_untracked(),
            front_opacity_pct: state.spect.front_opacity_3d().get_untracked(),
        })
    } else {
        None
    };

    log::info!("Video export: creating muxer target...");
    let target = wc::create_array_buffer_target()?;
    log::info!(
        "Video export: creating muxer (audio={:?})...",
        resolved_audio.map(|a| a.1)
    );
    let muxer = wc::create_muxer(
        &target,
        codec_str,
        vid_w,
        vid_h,
        resolved_audio.map(|(_, muxer_codec)| (muxer_codec, final_rate, n_channels)),
    )?;

    // Shared muxer reference for closures
    let muxer_rc = Rc::new(RefCell::new(muxer));
    let video_error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    // Video encoder
    let muxer_v = muxer_rc.clone();
    let on_video_chunk = Closure::new(move |chunk: JsValue, meta: JsValue| {
        let m = muxer_v.borrow();
        let _ = wc::muxer_add_video_chunk(&m, &chunk, &meta);
    });
    let ve = video_error.clone();
    let on_video_error = Closure::new(move |err: JsValue| {
        let msg = format!("{:?}", err);
        log::error!("VideoEncoder error: {msg}");
        *ve.borrow_mut() = Some(msg);
    });
    log::info!("Video export: creating video encoder...");
    let video_encoder = wc::create_video_encoder(&on_video_chunk, &on_video_error)?;
    log::info!("Video export: configuring video encoder...");
    wc::configure_video_encoder(
        &video_encoder,
        codec_str,
        vid_w,
        vid_h,
        video_bitrate(
            fps,
            three.is_some(),
            boxes.as_ref().map_or(0.0, |b| b.moving_pixels()),
        ),
        fps,
    )?;
    log::info!("Video export: video encoder configured");

    // Audio encoder (optional — AAC support varies by browser/platform)
    let audio_encoder;
    let _on_audio_chunk;
    let _on_audio_error;

    if let Some((webcodecs_codec, _)) = resolved_audio {
        log::info!("Video export: creating audio encoder ({webcodecs_codec})...");
        let muxer_a = muxer_rc.clone();
        let cb = Closure::new(move |chunk: JsValue, meta: JsValue| {
            let m = muxer_a.borrow();
            let _ = wc::muxer_add_audio_chunk(&m, &chunk, &meta);
        });
        let eb = Closure::new(move |err: JsValue| {
            let msg = format!("{:?}", err);
            log::error!("AudioEncoder error: {msg}");
        });
        let enc = wc::create_audio_encoder(&cb, &eb)?;
        wc::configure_audio_encoder(
            &enc,
            webcodecs_codec,
            final_rate,
            n_channels,
            DEFAULT_AUDIO_BITRATE,
        )?;
        audio_encoder = Some(enc);
        _on_audio_chunk = Some(cb);
        _on_audio_error = Some(eb);
    } else {
        audio_encoder = None;
        _on_audio_chunk = None;
        _on_audio_error = None;
    }

    // ── Encode audio ─────────────────────────────────────────────────────────
    if let Some(ref enc) = audio_encoder {
        let audio_status = |done: f64| {
            state.export.status().set(Some(format!(
                "Processing audio... {}%",
                (done * 100.0) as u32
            )));
        };
        audio_status(0.0);
        yield_now().await;

        // Normalize needs the peak before anything is encoded, so the audio
        // is processed twice.
        let normalize = state.export.normalize().get_untracked();
        let passes = if normalize { 2.0 } else { 1.0 };
        let mut factor = 1.0f32;
        if normalize {
            let mut measured = new_region();
            let mut peak = 0.0f32;
            while let Some(piece) = measured.next_piece().await.map_err(region_error)? {
                peak = piece.iter().flatten().fold(peak, |p, s| p.max(s.abs()));
                audio_status(measured.progress() / passes);
                if state.export.cancel().get_untracked() {
                    return Ok(None);
                }
                yield_now().await;
            }
            if peak > 0.0 {
                factor = 10f64.powf(crate::audio::export::NORMALIZE_DBFS / 20.0) as f32 / peak;
            }
        }

        let encode_fn: js_sys::Function =
            js_sys::Reflect::get(enc, &"encode".into())?.dyn_into()?;
        // Frames sent to the encoder so far, at `final_rate`.
        let mut sent = 0usize;
        let mut send = |chunk: &[&[f32]]| -> Result<(), JsValue> {
            let timestamp_us = (sent as f64 / final_rate as f64 * 1_000_000.0) as i64;
            let audio_data = wc::create_audio_data(chunk, final_rate, timestamp_us)?;
            encode_fn.call1(enc, &audio_data)?;
            wc::close_audio_data(&audio_data)?;
            sent += chunk.first().map_or(0, |c| c.len());
            Ok(())
        };
        // Audio goes to the encoder 1024 frames at a time (AAC's frame
        // size). `waiting` is resampled audio not sent yet.
        const AUDIO_CHUNK: usize = 1024;
        let mut resampler = Resampler::new(output_rate, final_rate, n_channels as usize);
        let mut waiting: Vec<Vec<f32>> = vec![Vec::new(); n_channels as usize];
        let mut region = new_region();
        while let Some(mut piece) = region.next_piece().await.map_err(region_error)? {
            if factor != 1.0 {
                piece.iter_mut().flatten().for_each(|s| *s *= factor);
            }
            resampler.push(&piece, &mut waiting);
            let whole = waiting[0].len() / AUDIO_CHUNK * AUDIO_CHUNK;
            for at in (0..whole).step_by(AUDIO_CHUNK) {
                let chunk: Vec<&[f32]> =
                    waiting.iter().map(|ch| &ch[at..at + AUDIO_CHUNK]).collect();
                send(&chunk)?;
            }
            waiting.iter_mut().for_each(|ch| {
                ch.drain(..whole);
            });
            audio_status((passes - 1.0 + region.progress()) / passes);
            if state.export.cancel().get_untracked() {
                let _ = wc::close_encoder(enc);
                let _ = wc::close_encoder(&video_encoder);
                return Ok(None);
            }
            // Let the encoder catch up, so its queue does not grow with the
            // length of the video.
            yield_now().await;
            while encode_queue_size(enc) > 64 {
                crate::web_util::sleep_ms(4).await;
            }
        }
        resampler.finish(&mut waiting);
        if !waiting[0].is_empty() {
            let chunk: Vec<&[f32]> = waiting.iter().map(|ch| &ch[..]).collect();
            send(&chunk)?;
        }

        log::info!("Video export: flushing audio encoder ({sent} frames)...");
        wc::flush_encoder(enc).await?;
        log::info!("Video export: audio encoding complete");
    } else {
        log::info!("Video export: skipping audio (no AudioEncoder available)");
    }

    // ── Encode video frames ──────────────────────────────────────────────────
    let total_frames = (audio_duration * fps).ceil() as u32;
    log::info!(
        "Video export: encoding {total_frames} video frames ({audio_duration:.2}s at {fps}fps)..."
    );
    state
        .export
        .status()
        .set(Some("Encoding video...".to_string()));

    match view_mode {
        VideoViewMode::StaticPlayhead => {
            let scroll = render.start_time;
            let scroll_col = scroll / render.time_res;

            // Render background spectrogram once onto a separate canvas
            let document = web_sys::window().unwrap().document().unwrap();
            let bg_canvas: HtmlCanvasElement = document.create_element("canvas")?.dyn_into()?;
            bg_canvas.set_width(vid_w);
            bg_canvas.set_height(vid_h);
            let bg_ctx: CanvasRenderingContext2d =
                bg_canvas.get_context("2d")?.unwrap().dyn_into()?;
            ensure_tiles(state, &render, scroll_col, zoom).await;
            render.make_strokes(scroll, zoom, analysed_status).await;
            if let Some(pane) = &render.pane {
                pane.draw(scroll, zoom, wave_status).await;
            }
            match &three {
                Some(three) => render_frame_3d(
                    three,
                    &render,
                    scroll_col,
                    zoom,
                    visible_time,
                    scroll,
                    NO_PLAYHEAD,
                ),
                None => render_frame(&bg_ctx, &render, scroll_col, zoom, visible_time, scroll),
            }
            // Drawn into the background once: free the layers' tiles and
            // canvases, and the model, while the frames are encoded.
            render.layers = None;
            if let Some(text) = render.strokes.take().and_then(|s| s.note()) {
                add_note(&mut note, text);
            }
            let keyframe_interval = ((KEYFRAME_SECS * fps) as u32).max(1);

            log::info!("Video export: static playhead mode, {total_frames} frames");

            for frame_idx in 0..total_frames {
                if state.export.cancel().get_untracked() {
                    break;
                }
                if let Some(ref e) = *video_error.borrow() {
                    return Err(JsValue::from_str(e));
                }

                let t = frame_idx as f64 / fps;
                let playhead_x = (t * playback_speed / export_duration) * vid_w as f64;
                // Before the 3D surface is drawn: no wait between that and
                // copying it.
                if let Some(boxes) = &mut boxes {
                    let at_s = render.start_time + t * playback_speed;
                    boxes.step(t * 1000.0, at_s).await;
                }
                if let Some(three) = &three {
                    // Only the playhead moves: the surface is drawn again
                    // from the same pictures.
                    three.surface.move_playhead(playhead_x);
                    copy_3d(three, &ctx, &render, visible_time, scroll);
                    draw_pulse_mark(&ctx, &render, &boxes, scroll, visible_time, Some(three));
                    draw_pane_playhead(&ctx, &render, playhead_x);
                } else {
                    // Blit cached background
                    ctx.draw_image_with_html_canvas_element(&bg_canvas, 0.0, 0.0)
                        .map_err(|e| JsValue::from_str(&format!("draw_image failed: {:?}", e)))?;
                    draw_pulse_mark(&ctx, &render, &boxes, scroll, visible_time, None);
                    draw_playhead(&ctx, playhead_x, vid_h as f64);
                }
                if let Some(boxes) = &boxes {
                    boxes.draw(&ctx);
                }

                // Encode frame (every frame is nearly identical → P-frames compress well)
                let timestamp_us = (t * 1_000_000.0) as i64;
                let frame = wc::create_video_frame(&canvas, timestamp_us)?;
                let is_key = frame_idx % keyframe_interval == 0;
                wc::encode_video_frame(&video_encoder, &frame, is_key)?;
                wc::close_video_frame(&frame)?;

                let progress = (frame_idx + 1) as f64 / total_frames as f64;
                state.export.progress().set(Some(progress));
                if frame_idx % 5 == 0 {
                    state.export.status().set(Some(format!(
                        "Encoding video... {}%",
                        (progress * 100.0) as u32
                    )));
                    yield_now().await;
                }
            }
        }
        VideoViewMode::ScrollingView => {
            // More frequent keyframes for scrolling (every pixel changes)
            let scrolling_keyframe_interval = ((SCROLLING_KEYFRAME_SECS * fps) as u32).max(1);

            for frame_idx in 0..total_frames {
                if state.export.cancel().get_untracked() {
                    break;
                }
                if let Some(ref e) = *video_error.borrow() {
                    return Err(JsValue::from_str(e));
                }

                let t = frame_idx as f64 / fps;
                let spect_t = t * playback_speed; // position in original timeline
                let scroll = scroll_at(render.start_time + spect_t, visible_time, render.duration);
                let scroll = crate::viewport::whole_px_scroll(scroll, zoom / render.time_res);
                let scroll_col = scroll / render.time_res;
                let playhead_x =
                    ((render.start_time + spect_t - scroll) / visible_time) * vid_w as f64;
                let playhead_shown = playhead_x >= 0.0 && playhead_x <= vid_w as f64;

                ensure_tiles(state, &render, scroll_col, zoom).await;
                // Later frames need little more of the readings and the
                // waveform, and the status has the share of the frames then.
                let first = frame_idx == 0;
                let analysed = |done| {
                    if first {
                        analysed_status(done);
                    }
                };
                render.make_strokes(scroll, zoom, analysed).await;
                if let Some(pane) = &render.pane {
                    pane.draw(scroll, zoom, |done| {
                        if first {
                            wave_status(done);
                        }
                    })
                    .await;
                }
                if let Some(boxes) = &mut boxes {
                    boxes.step(t * 1000.0, render.start_time + spect_t).await;
                }
                if let Some(three) = &three {
                    let x = if playhead_shown {
                        playhead_x
                    } else {
                        NO_PLAYHEAD
                    };
                    render_frame_3d(three, &render, scroll_col, zoom, visible_time, scroll, x);
                    copy_3d(three, &ctx, &render, visible_time, scroll);
                    draw_pulse_mark(&ctx, &render, &boxes, scroll, visible_time, Some(three));
                    if playhead_shown {
                        draw_pane_playhead(&ctx, &render, playhead_x);
                    }
                } else {
                    render_frame(&ctx, &render, scroll_col, zoom, visible_time, scroll);
                    draw_pulse_mark(&ctx, &render, &boxes, scroll, visible_time, None);
                    if playhead_shown {
                        draw_playhead(&ctx, playhead_x, vid_h as f64);
                    }
                }
                if let Some(boxes) = &boxes {
                    boxes.draw(&ctx);
                }

                let timestamp_us = (t * 1_000_000.0) as i64;
                let frame = wc::create_video_frame(&canvas, timestamp_us)?;
                let is_key = frame_idx % scrolling_keyframe_interval == 0;
                wc::encode_video_frame(&video_encoder, &frame, is_key)?;
                wc::close_video_frame(&frame)?;

                let progress = (frame_idx + 1) as f64 / total_frames as f64;
                state.export.progress().set(Some(progress));
                if frame_idx % 5 == 0 {
                    state.export.status().set(Some(format!(
                        "Encoding video... {}%",
                        (progress * 100.0) as u32
                    )));
                    yield_now().await;
                }
            }
        }
    }

    // If cancelled, close encoders and return early (skip finalize/download)
    if state.export.cancel().get_untracked() {
        let _ = wc::close_encoder(&video_encoder);
        if let Some(ref enc) = audio_encoder {
            let _ = wc::close_encoder(enc);
        }
        return Ok(None);
    }

    // Flush video encoder
    state.export.status().set(Some("Finalizing...".to_string()));
    yield_now().await;
    wc::flush_encoder(&video_encoder).await?;
    wc::close_encoder(&video_encoder)?;
    if let Some(ref enc) = audio_encoder {
        wc::close_encoder(enc)?;
    }

    // Finalize muxer and download
    log::info!("Video export: finalizing muxer...");
    let muxer = muxer_rc.borrow();
    let mp4_bytes = wc::muxer_finalize(&muxer, &target)?;
    log::info!("Video export: MP4 size = {} bytes", mp4_bytes.len());

    let filename = video_file_name(&file, &views, &audio_params);

    save_export_bytes(
        state,
        mp4_bytes,
        filename,
        crate::audio::export::Exported::Video,
    );
    let of_strokes = render.strokes.as_ref().and_then(|s| s.note());
    let of_boxes = boxes.as_ref().and_then(|b| b.note());
    for text in [of_strokes, of_boxes].into_iter().flatten() {
        add_note(&mut note, text);
    }
    Ok(note)
}

/// Adds a sentence to the note shown when the video is saved.
fn add_note(note: &mut Option<String>, text: String) {
    *note = Some(match note.take() {
        Some(other) => format!("{other} {text}"),
        None => text,
    });
}

/// The outline of the pulse in the pulse box, over the spectrogram.
fn draw_pulse_mark(
    ctx: &CanvasRenderingContext2d,
    r: &RenderParams,
    boxes: &Option<pip_video::VideoBoxes>,
    scroll: f64,
    visible_time: f64,
    three: Option<&ThreeD>,
) {
    if let Some(boxes) = boxes {
        boxes.draw_pulse_mark(
            ctx,
            (f64::from(r.canvas_w), f64::from(r.canvas_h)),
            (scroll, scroll + visible_time),
            three.map(|t| &t.surface.floor),
        );
    }
}

/// The current file's annotations that the "Annotations" export option
/// shows, or `None` when it shows none.
fn shown_annotations(state: &AppState) -> Option<crate::annotations::AnnotationSet> {
    let choice = state.export.video_annotations().get_untracked();
    let id = state.current_file_id()?;
    let mut set = state
        .annotations
        .store()
        .with_untracked(|store| store.get(id).cloned())?;
    set.annotations.retain(|a| choice.shows(&a.tags));
    (!set.annotations.is_empty()).then_some(set)
}

/// The flat picture's playhead line.
fn draw_playhead(ctx: &CanvasRenderingContext2d, x: f64, height: f64) {
    ctx.set_stroke_style_str("#ffffff");
    ctx.set_line_width(2.0);
    ctx.begin_path();
    ctx.move_to(x, 0.0);
    ctx.line_to(x, height);
    ctx.stroke();
}

/// The playhead over the waveform under a 3D spectrogram. The spectrogram's
/// own part is on the surface, in this colour (`js/spectrogram-3d.js`).
fn draw_pane_playhead(ctx: &CanvasRenderingContext2d, r: &RenderParams, x: f64) {
    if let Some(pane) = &r.pane {
        ctx.set_fill_style_str("rgb(255, 80, 80)");
        ctx.fill_rect(x - 1.0, f64::from(r.canvas_h), 2.0, pane.height());
    }
}

/// A playhead position that draws no playhead on the 3D surface.
const NO_PLAYHEAD: f64 = -1e6;

/// Render a single flat frame to the offscreen canvas.
fn render_frame(
    ctx: &CanvasRenderingContext2d,
    r: &RenderParams,
    scroll_col: f64,
    zoom: f64,
    visible_time: f64,
    scroll_offset: f64,
) {
    // Under the source layers the spectrogram is grey and dimmed, as on
    // screen (`.source-layers-canvas` in style.css), so the only colours in
    // the picture are the layers' own.
    draw_spectrogram(
        ctx,
        r,
        match r.strokes {
            Some(_) => ColormapMode::Uniform(Colormap::Greyscale),
            None => r.colormap,
        },
        r.layers.as_ref().map(|l| l.background),
        scroll_col,
        zoom,
        scroll_offset,
    );
    // Over the spectrogram, under the axes and annotations.
    if let Some(strokes) = &r.strokes {
        strokes.draw(ctx);
    }
    if let Some(layers) = &r.layers {
        layers.draw(ctx, scroll_offset, visible_time);
    }
    if let Some(pane) = &r.pane {
        pane.copy_to(ctx, f64::from(r.canvas_h));
    }
    draw_time_markers(ctx, r, visible_time, scroll_offset);
    if r.pane.is_some() {
        // A label at the spectrogram's lower edge stays off the waveform.
        ctx.save();
        ctx.begin_path();
        ctx.rect(0.0, 0.0, f64::from(r.canvas_w), f64::from(r.canvas_h));
        ctx.clip();
        draw_marks(ctx, r, zoom, scroll_offset);
        ctx.restore();
    } else {
        draw_marks(ctx, r, zoom, scroll_offset);
    }
}

/// Draws a 3D frame's surface, with the playhead at `playhead_x` px
/// ([`NO_PLAYHEAD`] for none). [`copy_3d`] then copies it to the video's
/// canvas. No `await` in here: see `view_3d::ExportSurface::labels`.
fn render_frame_3d(
    three: &ThreeD,
    r: &RenderParams,
    scroll_col: f64,
    zoom: f64,
    visible_time: f64,
    scroll_offset: f64,
    playhead_x: f64,
) {
    let (w, h) = (r.canvas_w as f64, r.canvas_h as f64);
    // Grey and not dimmed: the brightness is the height. The surface takes
    // its colours from `r.colormap` and is dimmed under the source layers.
    let _height_picture = spectrogram_renderer::height_picture();
    draw_spectrogram(
        three.surface.level_ctx(),
        r,
        ColormapMode::Uniform(Colormap::Greyscale),
        None,
        scroll_col,
        zoom,
        scroll_offset,
    );
    let marks = three.surface.start_marks();
    let (scroll, visible) = r.drawn_times(zoom, scroll_offset);
    let balls;
    {
        let _labels = three.surface.labels();
        if let Some(layers) = &r.layers {
            crate::view_3d::from_left_end(marks, r.side, || layers.draw(marks, scroll, visible));
        }
        // The time labels are right for the front edge only, so their
        // ticks go on as lines to the back, as in the main view.
        marks.set_fill_style_str("rgba(255, 255, 255, 0.22)");
        for x in crate::canvas::time_markers::labelled_ticks_x(
            scroll,
            visible,
            r.drawn_w(),
            r.duration,
            1.0,
        ) {
            marks.fill_rect(x - r.side - 0.75, 0.0, 1.5, h);
        }
        balls = draw_marks(marks, r, zoom, scroll_offset);
    }
    let px_per_sec = w / visible_time;
    three.surface.draw(
        &crate::view_3d::Frame {
            floor: three.surface.floor,
            start_px: -scroll_offset * px_per_sec,
            end_px: (r.duration - scroll_offset) * px_per_sec,
            height_pct: three.height_pct,
            see_through_pct: three.see_through_pct,
            front_opacity_pct: three.front_opacity_pct,
            colormap: r.colormap,
            behind_layers: r.layers.as_ref().map(|l| l.background),
            crop_lo: r.freq_crop_lo,
            crop_hi: r.freq_crop_hi,
            mobile: false,
            balls,
        },
        playhead_x,
    );
}

/// Copies the 3D picture drawn last to the video's canvas and adds the
/// waveform under it and the time labels, which are flat along the front edge.
fn copy_3d(
    three: &ThreeD,
    ctx: &CanvasRenderingContext2d,
    r: &RenderParams,
    visible_time: f64,
    scroll_offset: f64,
) {
    three.surface.copy_to(ctx);
    if let Some(pane) = &r.pane {
        pane.copy_to(ctx, f64::from(r.canvas_h));
    }
    draw_time_markers(ctx, r, visible_time, scroll_offset);
}

/// The spectrogram on a black background, in `colormap`'s colours.
#[allow(clippy::too_many_arguments)]
fn draw_spectrogram(
    ctx: &CanvasRenderingContext2d,
    r: &RenderParams,
    colormap: ColormapMode,
    behind_layers: Option<f64>,
    scroll_col: f64,
    zoom: f64,
    scroll_offset: f64,
) {
    // Clear canvas
    ctx.set_fill_style_str("#000");
    ctx.fill_rect(0.0, 0.0, r.drawn_w(), r.canvas_h as f64);

    let grey = behind_layers.is_some();
    if let Some(brightness) = behind_layers {
        ctx.set_filter(&format!("grayscale(1) brightness({brightness})"));
    }

    // Blit spectrogram tiles
    let (scroll, visible) = r.drawn_times(zoom, scroll_offset);
    spectrogram_renderer::blit_tiles_viewport(
        ctx,
        r.drawn_w(),
        r.canvas_h as f64,
        r.file_id,
        r.total_cols,
        scroll_col - r.side / zoom,
        zoom,
        r.freq_crop_lo,
        r.freq_crop_hi,
        spectrogram_renderer::TileRenderMode::Spectrogram(colormap),
        &r.display_settings,
        r.freq_adjustments.as_deref(),
        None, // preview fallback — not needed, tiles should be cached
        scroll,
        visible,
        r.duration,
        TileSource::Normal,
        false, // no cell edges in a video
    );
    if grey {
        ctx.set_filter("none");
    }
}

fn draw_time_markers(
    ctx: &CanvasRenderingContext2d,
    r: &RenderParams,
    visible_time: f64,
    scroll_offset: f64,
) {
    crate::canvas::time_markers::draw_time_markers(
        ctx,
        scroll_offset,
        visible_time,
        r.canvas_w as f64,
        r.frame_h as f64,
        r.duration,
        None,  // no clock time config
        false, // don't show clock time
        1.0,   // time_scale = 1.0 (normal)
    );
}

/// The frequency markers and the annotations.
/// Gives the formants of a 3D frame, which are not drawn on `ctx`.
fn draw_marks(
    ctx: &CanvasRenderingContext2d,
    r: &RenderParams,
    zoom: f64,
    scroll_offset: f64,
) -> Vec<crate::view_3d::Ball> {
    // Draw frequency markers
    use crate::canvas::overlays::{FreqMarkerState, FreqShiftMode};
    let ms = FreqMarkerState {
        mouse_freq: None,
        mouse_in_label_area: false,
        label_hover_opacity: 1.0,
        file_max_freq: r.file_max_freq,
        axis_drag_lo: None,
        axis_drag_hi: None,
        band_ff_drag_active: false,
        band_ff_lo: r.min_freq,
        band_ff_hi: r.max_freq,
        band_ff_handles_active: false,
        shield_style: r.shield_style,
        tuned_hz: None,
        heard_caption: None,
    };
    crate::canvas::overlays::draw_freq_markers(
        ctx,
        r.min_freq,
        r.max_freq,
        r.canvas_h as f64,
        r.canvas_w as f64,
        FreqShiftMode::None,
        &ms,
        0.0,   // het_cutoff (not relevant for video)
        false, // labels on left
    );

    let balls = r
        .formants
        .as_ref()
        .map_or_else(Vec::new, |f| f.draw(ctx, r, zoom, scroll_offset));
    if let Some(calls) = &r.calls {
        calls.draw(ctx, r, zoom, scroll_offset);
    }

    if let Some(set) = &r.annotations {
        spectrogram_renderer::draw_annotations(
            ctx,
            set,
            &[],  // none drawn as selected
            None, // no resize handles
            r.min_freq,
            r.max_freq,
            scroll_offset,
            r.time_res,
            zoom,
            r.canvas_w as f64,
            r.canvas_h as f64,
            false, // desktop label sizes
            false,
            0.0,
        );
    }
    balls
}

/// The top of a video's sound, in Hz, when the file's spectrogram goes above
/// it: half the video's 48 kHz audio rate, for a file above 48 kHz played
/// 1:1. `None` in the other modes, which bring the ultrasound down into the
/// sound, and for files that do not go higher.
pub fn crop_hz(mode: crate::state::PlaybackMode, sample_rate: u32) -> Option<f64> {
    (mode == crate::state::PlaybackMode::Normal && sample_rate > VIDEO_AUDIO_RATE)
        .then_some(VIDEO_AUDIO_RATE as f64 / 2.0)
}

/// The highest audio rate a video is given.
const VIDEO_AUDIO_RATE: u32 = 48_000;

/// Audio rate for the video: rates above 48 kHz drop to 48 kHz (high sample
/// rates often cause playback issues in video players).
fn normalized_rate(rate: u32) -> u32 {
    rate.min(VIDEO_AUDIO_RATE)
}

/// Frames waiting in an encoder's queue (0 if the browser does not say).
fn encode_queue_size(encoder: &JsValue) -> u32 {
    js_sys::Reflect::get(encoder, &"encodeQueueSize".into())
        .ok()
        .and_then(|v| v.as_f64())
        .map_or(0, |n| n as u32)
}

/// Waits until the spectrogram tiles that a frame at `scroll_col` and `zoom`
/// draws are computed, and the tiles beside them that its source layers
/// depend on. A frame draws only tiles that are ready, and a long video
/// passes over parts of the file that were never on screen. Gives up after
/// 20 s and lets the frame be drawn with what there is.
async fn ensure_tiles(state: &AppState, r: &RenderParams, scroll_col: f64, zoom: f64) {
    use crate::canvas::tile_cache;
    let lod = tile_cache::select_lod(zoom);
    let scroll_col = scroll_col - r.side / zoom;
    let Some((vis_start, vis_end)) =
        crate::canvas::tile_scheduler::visible_columns(scroll_col, r.drawn_w(), zoom, r.total_cols)
    else {
        return;
    };
    let (first, last) = tile_cache::tiles_over(lod, vis_start, vis_end);
    let beside = r
        .layers
        .as_ref()
        .map_or(0, |l| l.spectrogram_tiles_beside());
    let total_samples = tile_cache::file_total_samples(state, r.file_id);
    let tile_count = tile_cache::tile_count_for_samples(total_samples, lod);
    let first = first.saturating_sub(beside);
    let last = (last + beside).min(tile_count.saturating_sub(1));
    let ready = || (first..=last).all(|t| tile_cache::has_full_tile(r.file_id, lod, t));
    let never_disposed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = js_sys::Date::now();
    while !ready() && js_sys::Date::now() - started < 20_000.0 {
        crate::canvas::tile_scheduler::schedule_normal_tiles(
            *state,
            r.file_id,
            r.total_cols,
            scroll_col,
            zoom,
            r.drawn_w(),
            r.time_res,
            false,
            false,
            crate::canvas::tile_scheduler::TilesFor::Export,
            &never_disposed,
        );
        if beside > 0 {
            for t in first..=last {
                if !tile_cache::has_full_tile(r.file_id, lod, t) {
                    tile_cache::schedule_tile_lod(*state, r.file_id, lod, t);
                }
            }
        }
        crate::web_util::sleep_ms(8).await;
    }
}

/// Resamples audio from `rate` to `target_rate` by linear interpolation, a
/// piece at a time. Going down in rate, sound above the new rate's range is
/// filtered out first (8th-order Butterworth low-pass at 45% of
/// `target_rate`), so ultrasound is not folded down into the audible range.
struct Resampler {
    /// Source samples per output sample. 1 passes the audio through.
    ratio: f64,
    /// One filter per channel when going down in rate.
    lowpass: Vec<crate::dsp::filters::Butterworth>,
    /// Output samples made so far, and source samples taken in. Output
    /// sample `n` falls at source sample `n * ratio`, counted from the start
    /// of the audio, so pieces of any size give the same samples.
    made: u64,
    taken: u64,
    /// The final (filtered) sample of the last piece, per channel.
    last: Vec<f32>,
}

impl Resampler {
    fn new(rate: u32, target_rate: u32, channels: usize) -> Self {
        Resampler {
            ratio: rate as f64 / target_rate.max(1) as f64,
            lowpass: if target_rate < rate {
                (0..channels)
                    .map(|_| {
                        crate::dsp::filters::Butterworth::lowpass(
                            8,
                            rate as f32,
                            0.45 * target_rate as f32,
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            },
            made: 0,
            taken: 0,
            last: vec![0.0; channels],
        }
    }

    /// Adds the resampled `piece` (one buffer per channel) to `out`.
    fn push(&mut self, piece: &[Vec<f32>], out: &mut [Vec<f32>]) {
        let len = piece.first().map_or(0, Vec::len);
        if len == 0 {
            return;
        }
        if self.ratio == 1.0 {
            for (o, ch) in out.iter_mut().zip(piece) {
                o.extend_from_slice(ch);
            }
            return;
        }
        let mut made = self.made;
        for (c, (o, ch)) in out.iter_mut().zip(piece).enumerate() {
            let mut buf = ch.clone();
            if let Some(filter) = self.lowpass.get_mut(c) {
                filter.process_in_place(&mut buf);
            }
            let last = self.last[c];
            let at = |i: isize| if i < 0 { last } else { buf[i as usize] };
            // Each output needs the sample after it too, so the piece's
            // final sample waits for the next piece.
            // The position is from the start of this piece: negative when it
            // falls between the last piece's final sample and this one's first.
            let mut n = self.made;
            loop {
                let pos = n as f64 * self.ratio - self.taken as f64;
                if pos >= len as f64 - 1.0 {
                    break;
                }
                let idx = pos.floor();
                let frac = (pos - idx) as f32;
                let (s0, s1) = (at(idx as isize), at(idx as isize + 1));
                o.push(s0 + frac * (s1 - s0));
                n += 1;
            }
            made = n;
            self.last[c] = buf[len - 1];
        }
        self.made = made;
        self.taken += len as u64;
    }

    /// Adds the samples that were waiting for a next piece.
    fn finish(&mut self, out: &mut [Vec<f32>]) {
        if self.ratio == 1.0 {
            return;
        }
        while (self.made as f64 * self.ratio) < self.taken as f64 {
            for (o, last) in out.iter_mut().zip(&self.last) {
                o.push(*last);
            }
            self.made += 1;
        }
    }
}

/// [`Resampler`] over one whole channel.
#[cfg(test)]
fn resample_linear(samples: &[f32], rate: u32, target_rate: u32) -> Vec<f32> {
    let mut resampler = Resampler::new(rate, target_rate, 1);
    let mut out = vec![Vec::new()];
    resampler.push(&[samples.to_vec()], &mut out);
    resampler.finish(&mut out);
    out.remove(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: u32) -> Vec<f32> {
        (0..rate as usize)
            .map(|i| (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin() as f32)
            .collect()
    }
    fn peak_db(x: &[f32]) -> f64 {
        let peak = x[x.len() / 4..].iter().fold(0.0f32, |p, s| p.max(s.abs()));
        20.0 * (peak as f64).log10()
    }

    /// At 192 kHz a 50 kHz tone would fold down to 2 kHz at 48 kHz. It is
    /// filtered out, and a 5 kHz tone is kept.
    #[test]
    fn ultrasound_is_not_folded_into_the_video_audio() {
        let high = resample_linear(&tone(50_000.0, 192_000), 192_000, 48_000);
        assert_eq!(high.len(), 48_000);
        assert!(peak_db(&high) < -60.0, "{}", peak_db(&high));
        let low = resample_linear(&tone(5_000.0, 192_000), 192_000, 48_000);
        assert!(peak_db(&low) > -1.0, "{}", peak_db(&low));
    }

    /// Resampling in pieces gives the same samples as resampling the whole,
    /// at a whole ratio (192 to 48 kHz) and at one that is not (250 to 48).
    #[test]
    fn only_a_1_to_1_video_of_a_high_rate_file_can_be_cropped() {
        use crate::state::PlaybackMode::*;
        assert_eq!(crop_hz(Normal, 192_000), Some(24_000.0));
        assert_eq!(crop_hz(Normal, 48_000), None);
        assert_eq!(crop_hz(Heterodyne, 192_000), None);
        assert_eq!(crop_hz(TimeExpansion, 192_000), None);
    }

    #[test]
    fn frequency_range_choices() {
        use VideoFreqRange::*;
        let view = (10_000.0, 96_000.0);
        let band = Some((35_000.0, 60_000.0));
        let range = |c, top, band| picture_freq_range(c, view, 96_000.0, top, band);
        assert_eq!(range(View, Some(24_000.0), band), view);
        assert_eq!(range(Sound, Some(24_000.0), band), (10_000.0, 24_000.0));
        assert_eq!(range(Selection, None, band), (35_000.0, 60_000.0));
        assert_eq!(range(SelectionTop, None, band), (0.0, 60_000.0));
        // A choice not offered for this export gives the view, and is kept.
        assert_eq!(range(Sound, None, band), view);
        assert_eq!(range(Selection, None, None), view);
        assert_eq!(effective_freq_range(Selection, None, None), View);
        assert!(!freq_range_offered(SelectionTop, Some(24_000.0), None));
        assert!(freq_range_offered(View, None, None));
        // The view starts above the sound: nothing to crop.
        assert_eq!(
            picture_freq_range(Sound, (30_000.0, 96_000.0), 96_000.0, Some(24_000.0), None),
            (30_000.0, 96_000.0)
        );
        // Resampling has lowered the top to below the view.
        assert_eq!(
            picture_freq_range(View, (30_000.0, 96_000.0), 24_000.0, None, None),
            (0.0, 24_000.0)
        );
        // A band reaching past the file's top stops at the top.
        assert_eq!(
            range(Selection, None, Some((40_000.0, 120_000.0))),
            (40_000.0, 96_000.0)
        );
    }

    #[test]
    fn a_scrolling_video_shows_a_view_width_around_its_range() {
        use VideoViewMode::*;
        assert_eq!(
            picture_time_range(StaticPlayhead, 2.0, 3.0, 1.0, 10.0),
            (2.0, 3.0)
        );
        // The playhead sits a quarter of the way in.
        assert_eq!(
            picture_time_range(ScrollingView, 2.0, 3.0, 1.0, 10.0),
            (1.75, 3.75)
        );
        // The view stays inside the file.
        assert_eq!(
            picture_time_range(ScrollingView, 0.1, 9.9, 1.0, 10.0),
            (0.0, 10.0)
        );
        let (zoom, visible) = scrolling_view(2.0, 1000.0, 1280.0, 0.001);
        assert!((zoom - 2.56).abs() < 1e-9 && (visible - 0.5).abs() < 1e-9);
    }

    #[test]
    fn resampling_in_pieces_matches_the_whole() {
        for rate in [192_000u32, 250_000, 44_100, 48_000] {
            let whole_in = tone(3_000.0, rate);
            let whole = resample_linear(&whole_in, rate, 48_000);
            let mut resampler = Resampler::new(rate, 48_000, 1);
            let mut out = vec![Vec::new()];
            for piece in whole_in.chunks(7_001) {
                resampler.push(&[piece.to_vec()], &mut out);
            }
            resampler.finish(&mut out);
            assert_eq!(out[0].len(), whole.len(), "{rate}");
            let worst = out[0]
                .iter()
                .zip(&whole)
                .fold(0.0f32, |w, (a, b)| w.max((a - b).abs()));
            assert!(worst < 1e-5, "{rate}: {worst}");
            let expected = (rate as f64 / (rate as f64 / 48_000.0)).round() as usize;
            assert!(
                whole.len().abs_diff(expected) <= 1,
                "{rate}: {}",
                whole.len()
            );
        }
    }
}
