//! One drawing of an open file's waveform, in every Waveform Mode: used by the
//! Wave view and the pane under the spectrogram (`waveform`), and by the MP4
//! export (`audio::video_export`).

use crate::audio::source::{AudioSource, ChannelView};
use crate::canvas::wave_streamed::OnCanvas;
use crate::canvas::wave_xform::{WaveXform, XformGain};
use crate::canvas::waveform_renderer;
use crate::components::zc_chart::ZcFilter;
use crate::state::{AppState, LoadedFile, WaveformView};
use crate::viewport;
use leptos::prelude::*;
use std::sync::Arc;
use web_sys::CanvasRenderingContext2d;

const ZC_BIN_DURATION: f64 = crate::canvas::wave_cells::ZC_BIN_SECS;

/// Longest in-memory file, in samples, whose band split (Band wave with HFR,
/// Triple) is made for the whole file in one go: about 0.4 s of work. For a
/// longer one the part in view is split in slices, as for a streamed file. The
/// whole split of a 340 s file at 384 kHz froze the page for 13 s and then
/// ran out of memory.
pub const WHOLE_SPLIT_MAX: usize = 1 << 22;

/// Whether `view` draws the wave split at the HFR band. After HET, PS or ZC
/// (`moved`) the band's sound is not in the band any more, so Band wave and
/// Triple draw one wave: what the band is heard as.
pub fn splits_at_band(view: WaveformView, hfr_on: bool, moved: bool) -> bool {
    !moved
        && match view {
            WaveformView::Triple => true,
            WaveformView::Frequency => hfr_on,
            WaveformView::Simple | WaveformView::Lanes => false,
        }
}

/// Whether XForm moves the sound to other frequencies.
pub fn moved(xform: Option<&Arc<WaveXform>>) -> bool {
    xform.is_some_and(|x| x.moves_frequencies())
}

/// A file's samples below, inside and above the HFR band.
pub type BandSplit = (Vec<f32>, Vec<f32>, Vec<f32>);

/// The zero-crossing chart that the Wave view shows in ZC playback.
pub enum ZcChart {
    /// The whole file's bins.
    Bins(Option<Vec<(f64, bool)>>),
    /// A streamed file's: the EQ and the lowest bat frequency to work the
    /// bins out with.
    Streamed(ZcFilter, f32),
}

/// What to draw, and how.
pub struct FileWave<'a> {
    pub state: AppState,
    pub file: &'a LoadedFile,
    /// Seconds at the left edge.
    pub scroll: f64,
    /// Pixels per spectrogram column.
    pub zoom: f64,
    pub width: u32,
    pub height: u32,
    pub selection: Option<(f64, f64)>,
    /// Drawn in place of the waveform.
    pub zc: Option<ZcChart>,
    pub view: WaveformView,
    pub overlay_lr: bool,
    /// The most that left and right are apart in the file, for `overlay_lr`
    /// (`level_pass::left_right_difference`).
    pub lr_difference: Option<f32>,
    pub hfr_on: bool,
    pub cv: ChannelView,
    pub gain_db: f64,
    /// `gain_db` comes from the Auto setting.
    pub auto_gain: bool,
    /// Stacked bands: 1 scales each lane on its own, 0 all lanes together.
    pub per_lane: f64,
    /// The band of Band wave and Triple, Hz.
    pub band: (f64, f64),
    /// The whole file split at `band`, for Band wave with HFR and Triple.
    /// Without it (and not `streamed`) these draw the plain wave.
    pub split: Option<&'a BandSplit>,
    /// Drawn from what has been read of the file (`canvas::wave_streamed`).
    /// Needed with `xform`.
    pub streamed: bool,
    /// What XForm does to the samples. Not for the zero-crossing chart.
    pub xform: Option<Arc<WaveXform>>,
    /// Added to `gain_db`.
    pub xform_gain: XformGain,
    /// What is drawn on the canvas now.
    pub on_canvas: OnCanvas,
    /// Live input, drawn from the microphone's buffer.
    pub live: bool,
    /// Live input in the pane under the spectrogram: the plain wave.
    pub live_pane: bool,
    /// The wave beside the view is worked out too, for a view that can move.
    pub beside: bool,
    /// Bumped when more of what the drawing needs is ready.
    pub tick: RwSignal<u32>,
}

/// What was drawn.
#[derive(Default)]
pub struct WaveDrawn {
    /// Nothing was drawn, because no part of the new wave is ready: the
    /// picture that is on the canvas stays.
    pub kept: bool,
    /// For tests, as the fields below.
    pub texts: WaveTexts,
}

/// Texts of the last drawing, for tests.
#[derive(Default)]
pub struct WaveTexts {
    /// Triple's lane labels, top lane first.
    pub triple_lanes: Option<String>,
    /// The dB texts on the lanes of Stacked bands.
    pub lane_db: Option<String>,
    /// The legend of the left and right overlay.
    pub left_right: Option<&'static str>,
}

/// What the Wave view shows of a streamed file.
struct StreamedMode {
    /// ZC playback: the zero-crossing chart, with the EQ, the lowest bat
    /// frequency and the top of the chart in kHz.
    zc: Option<(crate::components::zc_chart::ZcFilter, f32, f64)>,
    view: WaveformView,
    /// Left and right overlaid (Simple mode, two channels).
    overlay_lr: bool,
    lr_difference: Option<f32>,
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

/// Draw the Wave view of a streamed file from what has been read of it. False
/// when the picture on the canvas stays.
fn draw_streamed(
    ctx: &CanvasRenderingContext2d,
    s: &crate::canvas::wave_streamed::Streamed,
    v: &crate::canvas::wave_cells::WaveView,
    m: StreamedMode,
    texts: &mut WaveTexts,
) -> bool {
    use crate::canvas::wave_cells::{self, CellKind, WaveView};
    use crate::canvas::wave_streamed as ws;
    let moved = moved(s.xform.as_ref());
    if let Some((filter, lowest_bat_hz, max_freq_khz)) = m.zc {
        ws::draw_zc(ctx, s, v, m.cv, filter, lowest_bat_hz, max_freq_khz)
    } else {
        match m.view {
            WaveformView::Simple if m.overlay_lr => {
                let Some(key) = s.cells(CellKind::LeftRight) else {
                    return false;
                };
                texts.left_right = wave_cells::draw_left_right(ctx, &key, v, m.lr_difference);
                if texts.left_right.is_none() {
                    ws::draw_nothing_read(ctx, s, v, "left-right");
                }
                true
            }
            WaveformView::Simple => {
                ws::draw_wave(ctx, s, v, m.cv, waveform_renderer::WAVEFORM_GREEN)
            }
            WaveformView::Frequency | WaveformView::Triple => {
                if splits_at_band(m.view, m.hfr_on, moved) {
                    let lanes = (m.view == WaveformView::Triple).then_some(&m.lanes[..]);
                    ws::draw_split(ctx, s, v, m.cv, m.band, lanes)
                } else {
                    ws::draw_wave(ctx, s, v, m.cv, waveform_renderer::WAVEFORM_BLUE)
                }
            }
            WaveformView::Lanes => {
                let edges = crate::dsp::band_lanes::band_lane_edges(s.sample_rate as f64 / 2.0);
                let Some(key) = s.cells(CellKind::Lanes { edges, view: m.cv }) else {
                    return false;
                };
                let lane_view = WaveView {
                    gain_db: m.lane_gain,
                    ..v.clone()
                };
                // A time expansion after the mode lowers what is heard once
                // more. It is not in the wave, only in the time labels.
                let heard = moved.then(|| {
                    crate::heard_axis::heard_time_axis(&s.state).map_or(1.0, |h| h.label_scale())
                });
                let boosts = wave_cells::draw_lanes(ctx, &key, &lane_view, m.per_lane, heard);
                texts.lane_db = Some(boosts.join(","));
                true
            }
        }
    }
}

/// The whole file's samples of `cv` when they are in one buffer: the mono mix,
/// or `view_buffer`, which files with more than 2 channels have for every view
/// (`AudioSource::view_buffer`). `cv` is as `shown_view` gives it.
pub(super) fn whole_buffer<'a>(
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

/// Draws the waveform of an open file over the whole of `ctx`'s canvas, or of
/// its live input.
pub fn draw_file_wave(ctx: &CanvasRenderingContext2d, w: &FileWave) -> WaveDrawn {
    let &FileWave {
        state,
        file,
        scroll,
        zoom,
        width: display_w,
        height,
        selection: sel_time,
        ref zc,
        view: waveform_view,
        overlay_lr,
        lr_difference,
        hfr_on,
        cv,
        gain_db,
        auto_gain,
        per_lane,
        band,
        split,
        streamed,
        ref xform,
        xform_gain,
        on_canvas,
        live: is_live,
        live_pane,
        beside,
        tick,
    } = w;
    // Lanes are scaled from the loudest part in and around the view: each
    // lane its own, or all from the loudest lane (the scale setting). A manual
    // gain magnifies all lanes from there; Auto gain adds nothing.
    let lane_gain =
        if auto_gain { 0.0 } else { gain_db } + if xform_gain.auto { 0.0 } else { xform_gain.db };
    let gain_db = if auto_gain && xform_gain.auto {
        // Both are from the level of the file, which is raised once.
        xform_gain.db
    } else {
        gain_db + xform_gain.db
    };
    let wave_h = f64::from(height);
    let max_freq_khz = file.spectrogram.max_freq / 1000.0;
    let sr = file.audio.sample_rate;
    // Live, the wave is drawn from the last copy of the live buffer, which has
    // only the newest sound of a long recording.
    let live_samples = is_live.then_some(&*file.audio.samples);
    let buf_duration = live_samples.map_or(file.audio.duration_secs, |s| {
        s.len() as f64 / f64::from(sr)
    });
    let cv = file.audio.source.shown_view(cv);

    // During live listening, scroll_offset is in waterfall time (grows
    // forever) but the sample buffer only holds the last ~10s.  Map scroll
    // into the buffer's coordinate space for sample access / waveform draw.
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
    let region_start = ((vis_start_time * sr as f64) as usize).saturating_sub(margin_samples);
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
    let whole = live_samples.map(Vec::as_slice).or_else(|| {
        whole_buffer(file.audio.source.as_ref(), cv, view_buffer.as_deref())
    });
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
            beside,
            tick,
            xform: xform.clone(),
            on_canvas,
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

    // Triple's lanes.
    let lanes = waveform_renderer::triple_lanes(band.0, band.1, sr);
    let mut texts = WaveTexts::default();
    if waveform_view == WaveformView::Triple && zc.is_none() && !moved(xform.as_ref()) {
        // Top lane first.
        let labels: Vec<String> = lanes
            .iter()
            .map(|l| waveform_renderer::band_label(l.lo, l.hi, sr))
            .collect();
        texts.triple_lanes = Some(labels.join("|"));
    }

    if let Some(s) = streamed_draw.as_ref() {
        let drawn = draw_streamed(
            ctx,
            s,
            &streamed_view(gain_db),
            StreamedMode {
                zc: match zc {
                    Some(ZcChart::Streamed(filter, lowest)) => {
                        Some((filter.clone(), *lowest, max_freq_khz))
                    }
                    _ => None,
                },
                view: waveform_view,
                overlay_lr: overlay_lr && file.audio.source.channel_count() == 2,
                lr_difference,
                hfr_on,
                band,
                lanes: lanes.clone(),
                cv,
                lane_gain,
                per_lane,
            },
            &mut texts,
        );
        if !drawn {
            return WaveDrawn { kept: true, texts };
        }
    } else if let Some(zc) = zc {
        if let ZcChart::Bins(Some(bins)) = zc {
            waveform_renderer::draw_zc_rate(
                ctx,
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
                let cap_cells = ((crate::canvas::live_waterfall::capacity_time() * sr as f64)
                    as usize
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
                    // The time of ring[0].
                    let ring_offset = abs_offset as f64 / sr as f64;
                    // Below 0 when the view starts before the ring's
                    // oldest sample: that part stays empty, and the rest
                    // is under the same times of the live waterfall.
                    let ring_scroll = scroll - ring_offset;
                    // The selection is in live seconds.
                    let sel_time = sel_time.map(|(a, b)| (a - ring_offset, b - ring_offset));
                    if spp < mip_d {
                        let (t0, t1) = viewport::data_window(ring_scroll, visible_time, ring_dur)
                            .unwrap_or((0.0, 0.0));
                        let start = ((t0 * sr as f64) as usize)
                            .saturating_sub(margin_samples)
                            .min(ring.len());
                        let end =
                            ((t1 * sr as f64) as usize + margin_samples).clamp(start, ring.len());
                        waveform_renderer::draw_waveform(
                            ctx,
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
                        ctx,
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
                            ctx,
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
                            ctx,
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
        let vis_samples = (
            (vis_start_time * sr as f64) as u64,
            (vis_end_time * sr as f64).ceil() as u64,
        );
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
                wave_cells::request(&file.audio.source, &key, vis_samples, spp, beside, tick);
                texts.left_right =
                    wave_cells::draw_left_right(ctx, &key, &cell_view(gain_db), lr_difference);
                if texts.left_right.is_none() {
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
                let key = CellKey::new(&file.audio.source, sr, CellKind::Lanes { edges, view: cv });
                wave_cells::request(&file.audio.source, &key, vis_samples, spp, beside, tick);
                let boosts =
                    wave_cells::draw_lanes(ctx, &key, &cell_view(lane_gain), per_lane, None);
                texts.lane_db = Some(boosts.join(","));
            }
            WaveformView::Frequency if !hfr_on || live_pane => {
                draw_full_wave(waveform_renderer::WAVEFORM_BLUE);
            }
            WaveformView::Frequency => {
                if let Some((_, selected, _)) = split {
                    let selected_region = window_band(selected);
                    waveform_renderer::draw_waveform_freq(
                        ctx,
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
                        band.0,
                        band.1,
                    );
                } else {
                    draw_full_wave(waveform_renderer::WAVEFORM_GREEN);
                }
            }
            WaveformView::Triple => {
                if let Some((below, selected, above)) = split {
                    let below_region = window_band(below);
                    let selected_region = window_band(selected);
                    let above_region = window_band(above);
                    waveform_renderer::draw_waveform_triple(
                        ctx,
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
    WaveDrawn { kept: false, texts }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::streaming_playback::PlaybackParams;
    use crate::dsp::pitch_shift::PitchFactor;
    use crate::state::PlaybackMode;

    #[test]
    fn triple_has_its_lanes_unless_xform_moves_the_sound_out_of_the_band() {
        let after = |mode| {
            let params = PlaybackParams {
                filter_enabled: true,
                filter_freq_low: 20_000.0,
                filter_freq_high: 60_000.0,
                ..PlaybackParams::preview(mode, 10.0, PitchFactor::down(10.0), None, 0.0)
            };
            WaveXform::new(params, 48_000, 384_000).map(Arc::new)
        };
        let split = |view, mode| {
            let xform = after(mode);
            assert!(xform.is_some());
            splits_at_band(view, true, moved(xform.as_ref()))
        };
        for view in [WaveformView::Triple, WaveformView::Frequency] {
            // PASS, resampling and time expansion leave a call in the band.
            assert!(split(view, PlaybackMode::Normal));
            assert!(split(view, PlaybackMode::TimeExpansion));
            assert!(!split(view, PlaybackMode::PitchShift));
            assert!(!split(view, PlaybackMode::Heterodyne));
            assert!(!split(view, PlaybackMode::ZeroCrossing));
        }
        // Without HFR only Triple is split.
        assert!(splits_at_band(WaveformView::Triple, false, moved(None)));
        assert!(!splits_at_band(WaveformView::Frequency, false, false));
        assert!(!splits_at_band(WaveformView::Lanes, true, false));
    }
}
