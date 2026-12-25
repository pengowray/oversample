//! The waveform under the spectrogram in an MP4 export: "Waveform below" of
//! the main view (`components::wave_below`), with the same Waveform Mode,
//! gain, band and share of the picture's height.

use crate::annotations::{AnnotationKind, AnnotationSet};
use crate::audio::source::ChannelView;
use crate::audio::streaming_source::is_streaming;
use crate::canvas::overlays::{draw_time_marker_lines, TimeMarkerStyle};
use crate::canvas::wave_cells;
use crate::canvas::wave_streamed::OnCanvas;
use crate::canvas::wave_xform::{self, WaveXform, XformGain};
use crate::components::file_wave::{
    draw_file_wave, moved, splits_at_band, BandSplit, FileWave, WHOLE_SPLIT_MAX,
};
use crate::components::hfr_switch::hfr_band;
use crate::components::wave_below;
use crate::dsp::filters::split_three_bands_fft;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile, WaveformView};
use crate::web_util::sleep_ms;
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Whether the main view has the waveform below it, so a video can. Tracked.
pub fn offered(state: AppState) -> bool {
    state.viewmode.wave_below().get() && wave_below::offered(state)
}

/// Whether an MP4 export has the waveform: the user's own tick, else as the
/// main view. Tracked.
pub fn wanted(state: AppState) -> bool {
    offered(state) && state.export.video_wave_below().get().unwrap_or(true)
}

/// The line between the spectrogram and the waveform, px.
const DIVIDER_H: f64 = 2.0;

/// Longest wait for more of the samples that a frame's waveform needs. The
/// rest is then drawn as not read.
const MOST_WAIT_MS: f64 = 20_000.0;

/// How the main view draws the waveform, read when the export starts.
struct Look {
    view: WaveformView,
    overlay_lr: bool,
    lr_difference: Option<f32>,
    hfr_on: bool,
    cv: ChannelView,
    gain_db: f64,
    auto_gain: bool,
    per_lane: f64,
    band: (f64, f64),
    xform: Option<Arc<WaveXform>>,
    xform_gain: XformGain,
}

impl Look {
    fn now(state: AppState, file: &LoadedFile) -> Self {
        let view = state.viewmode.waveform_view().get_untracked();
        let auto_gain = state.gain.wave_view_auto().get_untracked();
        let banded = matches!(view, WaveformView::Frequency | WaveformView::Triple);
        let overlay_lr = state.viewmode.wave_overlay_lr().get_untracked();
        let left_right =
            view == WaveformView::Simple && overlay_lr && file.audio.source.channel_count() == 2;
        Self {
            view,
            overlay_lr,
            lr_difference: untrack(|| {
                let audio = &file.audio;
                crate::level_pass::left_right_difference(file.id, audio.sample_rate, &audio.source)
            }),
            xform: untrack(|| {
                let selection = wave_xform::selection_band_now(state);
                wave_xform::current(state, file.audio.sample_rate, selection, left_right)
            }),
            xform_gain: untrack(|| XformGain::current(state)),
            hfr_on: state
                .viewmode
                .focus_stack()
                .with_untracked(|s| s.hfr_enabled()),
            cv: state.viewmode.channel_view().get_untracked(),
            gain_db: if auto_gain {
                untrack(|| state.compute_auto_gain_untracked())
            } else {
                state.gain.wave_view_db().get_untracked()
            },
            auto_gain,
            per_lane: if state.viewmode.wave_lanes_shared().get_untracked() {
                0.0
            } else {
                1.0
            },
            band: untrack(|| banded.then(|| hfr_band(state)).flatten())
                .map_or((0.0, 0.0), |r| (r.lo, r.hi)),
        }
    }

    /// The wave is drawn split at the HFR band.
    fn split(&self) -> bool {
        splits_at_band(self.view, self.hfr_on, moved(self.xform.as_ref()))
    }

    /// One plain wave, which a long file's level pass has when zoomed out.
    fn plain(&self, channels: u32) -> bool {
        self.xform.is_none()
            && match self.view {
                WaveformView::Simple => !(self.overlay_lr && channels == 2),
                WaveformView::Frequency => !self.hfr_on,
                WaveformView::Triple | WaveformView::Lanes => false,
            }
    }
}

pub(super) struct WavePane {
    state: AppState,
    file: LoadedFile,
    look: Look,
    split: Option<BandSplit>,
    streamed: bool,
    /// Every frame has the same picture.
    fixed: bool,
    /// Marker annotations, as lines.
    markers: Vec<(f64, Option<String>)>,
    canvas: HtmlCanvasElement,
    ctx: CanvasRenderingContext2d,
    tick: RwSignal<u32>,
}

/// Height of the pane in a video `vid_h` px high: even, since the encoders
/// and the 3D surface above it work in pairs of rows.
pub(super) fn height(state: AppState, vid_h: u32) -> u32 {
    let pct = state.viewmode.wave_below_pct().get_untracked();
    let pct = pct.clamp(wave_below::MIN_PCT, wave_below::MAX_PCT);
    ((f64::from(vid_h) * pct / 200.0).round() as u32 * 2).min(vid_h.saturating_sub(2))
}

impl WavePane {
    pub(super) fn new(
        state: AppState,
        file: LoadedFile,
        width: u32,
        height: u32,
        fixed: bool,
        annotations: Option<&AnnotationSet>,
    ) -> Result<Self, JsValue> {
        let canvas: HtmlCanvasElement = web_sys::window()
            .and_then(|w| w.document())
            .ok_or_else(|| JsValue::from_str("No document"))?
            .create_element("canvas")?
            .dyn_into()?;
        canvas.set_width(width);
        canvas.set_height(height);
        let ctx = canvas
            .get_context("2d")?
            .ok_or_else(|| JsValue::from_str("No canvas context"))?
            .dyn_into()?;
        let look = Look::now(state, &file);
        let source = &file.audio.source;
        let len = file.audio.samples.len();
        let streamed = is_streaming(source.as_ref())
            || look.xform.is_some()
            || (look.split() && len > WHOLE_SPLIT_MAX);
        let split = (look.split() && !streamed).then(|| {
            split_three_bands_fft(
                &file.audio.samples_of(look.cv),
                file.audio.sample_rate,
                look.band.0,
                look.band.1,
            )
        });
        let markers = annotations
            .into_iter()
            .flat_map(|set| &set.annotations)
            .filter_map(|a| match &a.kind {
                AnnotationKind::Marker(m) => Some((m.time, m.label.clone())),
                _ => None,
            })
            .collect();
        Ok(Self {
            state,
            look,
            split,
            streamed,
            fixed,
            markers,
            canvas,
            ctx,
            tick: RwSignal::new(0),
            file,
        })
    }

    pub(super) fn height(&self) -> f64 {
        f64::from(self.canvas.height())
    }

    /// Draws the waveform from `scroll` seconds, `zoom` pixels for each
    /// spectrogram column, once the samples it needs have been read. While
    /// it waits for them, `progress` gets the share that is ready, 0 to 1.
    pub(super) async fn draw(&self, scroll: f64, zoom: f64, progress: impl Fn(f64)) {
        self.draw_now(scroll, zoom);
        let mut last = 0;
        let mut since = js_sys::Date::now();
        while let Some((done, all)) = wave_cells::for_export(wave_cells::slices_done) {
            if self.cancelled() {
                return;
            }
            // Running XForm's stages over a long file can take longer than
            // MOST_WAIT_MS, so the wait starts again after each slice.
            if done != last {
                last = done;
                since = js_sys::Date::now();
                progress(done as f64 / all.max(1) as f64);
            }
            if js_sys::Date::now() - since > MOST_WAIT_MS {
                self.draw_now(scroll, zoom);
                return;
            }
            sleep_ms(2).await;
            if wave_cells::for_export(wave_cells::settled) {
                self.draw_now(scroll, zoom);
            }
        }
    }

    fn cancelled(&self) -> bool {
        self.state.export.cancel().get_untracked()
    }

    /// Waits until the whole of a streamed file has been read, when its wave
    /// is drawn zoomed out. `progress` gets the share read, 0 to 1.
    pub(super) async fn read_file(&self, progress: impl Fn(f64)) {
        let channels = self.file.audio.source.channel_count();
        if !(is_streaming(self.file.audio.source.as_ref()) && self.look.plain(channels)) {
            return;
        }
        crate::level_pass::ensure(self.state, self.file.id);
        let mut read = 0;
        let mut since = js_sys::Date::now();
        while !self.cancelled() {
            let audio = &self.file.audio;
            let levels = untrack(|| {
                crate::level_pass::levels(self.file.id, audio.sample_rate, &audio.source)
            });
            if let Some(l) = levels {
                if l.done {
                    return;
                }
                progress(l.frames_read as f64 / l.total.max(1) as f64);
                if l.frames_read != read {
                    read = l.frames_read;
                    since = js_sys::Date::now();
                }
            }
            if js_sys::Date::now() - since > MOST_WAIT_MS {
                return;
            }
            sleep_ms(50).await;
        }
    }

    fn draw_now(&self, scroll: f64, zoom: f64) {
        let look = &self.look;
        let (width, height) = (self.canvas.width(), self.canvas.height());
        self.ctx.save();
        untrack(|| {
            wave_cells::for_export(|| {
                draw_file_wave(
                    &self.ctx,
                    &FileWave {
                        state: self.state,
                        file: &self.file,
                        scroll,
                        zoom,
                        width,
                        height,
                        selection: None,
                        zc: None,
                        view: look.view,
                        overlay_lr: look.overlay_lr,
                        lr_difference: look.lr_difference,
                        hfr_on: look.hfr_on,
                        cv: look.cv,
                        gain_db: look.gain_db,
                        auto_gain: look.auto_gain,
                        per_lane: look.per_lane,
                        band: look.band,
                        split: self.split.as_ref(),
                        streamed: self.streamed,
                        xform: look.xform.clone(),
                        xform_gain: look.xform_gain,
                        on_canvas: OnCanvas::Nothing,
                        live: false,
                        live_pane: false,
                        beside: !self.fixed,
                        tick: self.tick,
                    },
                )
            })
        });
        if !self.markers.is_empty() {
            draw_time_marker_lines(
                &self.ctx,
                &self.markers,
                TimeMarkerStyle::Annotation,
                scroll,
                self.file.spectrogram.time_resolution,
                zoom,
                f64::from(width),
                f64::from(height),
            );
        }
        self.ctx.restore();
    }

    /// Copies the last drawing to the video's picture, `top` px down.
    pub(super) fn copy_to(&self, ctx: &CanvasRenderingContext2d, top: f64) {
        let _ = ctx.draw_image_with_html_canvas_element(&self.canvas, 0.0, top);
        ctx.set_fill_style_str("#222");
        ctx.fill_rect(0.0, top, f64::from(self.canvas.width()), DIVIDER_H);
    }
}

impl Drop for WavePane {
    fn drop(&mut self) {
        wave_cells::for_export(wave_cells::clear);
        self.tick.dispose();
    }
}
