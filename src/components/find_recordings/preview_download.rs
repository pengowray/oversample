//! Previews of ultrasonic recordings: the file is downloaded whole (with the same
//! progress display as Load), decoded with the app's decoder and played through the
//! main player's Web Audio engine (`streaming_playback`) in a [`PreviewMode`]. A
//! synthesizer's sound is made in place of the download (`synth.rs`).
//!
//! Only one downloaded preview is kept, in [`DOWNLOADED`]: its bytes, its decoded
//! audio and what Load needs to open it without downloading it again. Starting another
//! preview or closing the dialog drops it. Bytes and decoded samples together take
//! about three times the file's size.
//!
//! The preview and the main player share one audio stream: playing one stops the
//! other. The dialog is modal, so the main player is stopped before a preview starts.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::audio::source::{AudioSource, ChannelView};
use crate::audio::streaming_playback::{self as engine, PlaybackParams};
use crate::canvas::spectrogram_renderer::Colormap;
use crate::dsp::fft::PeakStrip;
use crate::dsp::pitch_shift::PitchFactor;
use crate::fetch_progress::{self, Progress};
use crate::search_client::RecordingItem;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::synth_render::Sound;
use crate::types::PreviewImage;
use crate::xc_client::{self, XcSource};

use super::load::Failure;

use super::model::Find;
use super::preview::{
    preview_url, PreviewMode, PreviewState, WebStream, SESSION, TE_FACTOR, ULTRASONIC_SMP,
};

/// The sample rate assumed for a bat recording whose rate the source does not give.
pub(super) const ASSUMED_BAT_SMP: u32 = 384_000;

/// The largest file downloaded for a preview: about 60 s of 16-bit mono at 384 kHz.
/// A longer recording is opened with Load.
pub(super) const LIMIT_BYTES: u64 = 48_000_000;

/// The size of a 16-bit mono WAV of the row's rate and length, when both are known.
pub(super) fn estimate_bytes(item: &RecordingItem) -> Option<u64> {
    let (smp, len) = (item.preview_smp()?, item.len_s?);
    Some((smp as f64 * len * 2.0) as u64)
}

/// Whether the row's recording is known to be too large to download for a preview.
pub(super) fn too_long(item: &RecordingItem) -> bool {
    estimate_bytes(item).is_some_and(|b| b > LIMIT_BYTES)
}

/// The band the preview plays in pitch shift and time expansion: from the lowest bat
/// frequency (the app's setting) to the file's Nyquist frequency, as the main player's
/// HFR picks with no species range.
pub(super) fn band_for(rate: u32) -> (f64, f64) {
    let nyquist = rate as f64 / 2.0;
    let lowest = crate::settings::get_lowest_bat_hz() as f64;
    crate::focus_stack::FocusRange::hfr_default(None, lowest, nyquist)
        .map(|r| (r.lo, r.hi))
        .unwrap_or((0.0, nyquist))
}

/// The pitch shift factor for a file at `rate`: the main player's automatic factor for
/// [`band_for`]'s band, so the preview sounds as the file will after Load with HFR on.
pub(super) fn ps_factor_for(rate: u32) -> f64 {
    ps_factor_with(rate, crate::settings::get_lowest_bat_hz() as f64)
}

fn ps_factor_with(rate: u32, lowest_bat_hz: f64) -> f64 {
    let nyquist = rate as f64 / 2.0;
    let (lo, hi) = crate::focus_stack::FocusRange::hfr_default(None, lowest_bat_hz, nyquist)
        .map(|r| (r.lo, r.hi))
        .unwrap_or((0.0, nyquist));
    crate::components::mode_button::smart_auto_factor(
        lo,
        hi,
        crate::components::mode_button::PS_AUTO_MAX,
    )
    .max(1.0)
}

/// The sample rate the audio output runs at for `mode`.
fn output_rate(mode: PreviewMode, rate: u32) -> u32 {
    match mode {
        PreviewMode::TimeExpansion => engine::te_buffer_rate(rate, TE_FACTOR).rate,
        _ => rate,
    }
}

/// Gets the audio output ready for `mode`, from a click, so the browser lets the audio
/// start when the download ends (autoplay rules).
pub(super) fn prepare_audio(mode: PreviewMode, smp: Option<u32>) {
    engine::prepare_context(output_rate(mode, smp.unwrap_or(ASSUMED_BAT_SMP)));
}

/// Where a downloaded preview's file came from, for Load.
pub(super) enum Fetched {
    /// Through Load's own Xeno-canto path, with the recording's details.
    Xc {
        rec: oversample_ipc::xc::XcRecording,
        dl: xc_client::DownloadedRecording,
    },
    Url {
        bytes: Vec<u8>,
    },
    /// Made by a synthesizer (`synth.rs`).
    Synth(Sound),
}

impl Fetched {
    fn bytes(&self) -> &[u8] {
        match self {
            Fetched::Xc { dl, .. } => &dl.bytes,
            Fetched::Url { bytes } => bytes,
            Fetched::Synth(sound) => &sound.wav,
        }
    }
}

/// The downloaded preview.
pub(super) struct Downloaded {
    id: String,
    fetched: Fetched,
    source: Arc<dyn AudioSource>,
    rate: u32,
    band: (f64, f64),
    ps_factor: f64,
    /// Gain (dB) that brings the peak to -1 dBFS: of the whole file for 1:1, of the
    /// band for the other modes.
    gain_full_db: f64,
    gain_band_db: f64,
}

thread_local! {
    static DOWNLOADED: RefCell<Option<Downloaded>> = const { RefCell::new(None) };
    /// What the last downloaded preview played, for the test hook.
    static LAST_PLAYED: Cell<Option<PlayedInfo>> = const { Cell::new(None) };
}

/// Takes the downloaded file of row `id`, for Load, and drops the rest of the preview
/// (its decoded audio), since Load decodes the file again.
pub(super) fn take_for(id: &str) -> Option<Fetched> {
    DOWNLOADED.with(|d| {
        let mut d = d.borrow_mut();
        if d.as_ref().is_some_and(|x| x.id == id) {
            d.take().map(|x| x.fetched)
        } else {
            None
        }
    })
}

/// Drops the downloaded preview.
pub(super) fn forget() {
    DOWNLOADED.with(|d| d.borrow_mut().take());
}

/// What a downloaded preview last played: its mode, the factor of that mode and where
/// it started. Read by `test_hook` as `findPreview`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlayedInfo {
    pub mode: &'static str,
    pub factor: f64,
    pub start_secs: f64,
}

pub(crate) fn last_played() -> Option<PlayedInfo> {
    LAST_PLAYED.with(Cell::get)
}

/// What the player bar shows while a downloaded preview gets ready.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PreviewStage {
    Downloading(Progress),
    /// A synthesizer is making the sound.
    Making,
    Decoding,
}

/// Plays the downloaded preview from `secs` in `mode`.
pub(super) fn play(mode: PreviewMode, secs: f64) -> Result<(), String> {
    DOWNLOADED.with(|d| {
        let d = d.borrow();
        let d = d.as_ref().ok_or("the downloaded file is gone")?;
        let total = d.source.total_samples() as usize;
        let mut start = ((secs.max(0.0) * d.rate as f64) as usize).min(total);
        if start >= total {
            start = 0;
        }
        let (band, gain_db) = match mode {
            PreviewMode::Normal => (None, d.gain_full_db),
            _ => (Some(d.band), d.gain_band_db),
        };
        let params = PlaybackParams::preview(
            mode.playback_mode(),
            TE_FACTOR,
            PitchFactor::down(d.ps_factor),
            band,
            gain_db,
        );
        engine::start_stream(
            d.source.clone(),
            ChannelView::MonoMix,
            d.rate,
            start,
            total,
            params,
            false,
        )
        .ok_or("the browser could not start audio")?;
        let offset = start as f64 / d.rate as f64;
        let speed = match mode {
            PreviewMode::TimeExpansion => engine::te_playback_speed(d.rate, TE_FACTOR),
            _ => 1.0,
        };
        SESSION.with(|s| {
            let mut s = s.borrow_mut();
            s.web = Some(WebStream {
                generation: engine::stream_generation(),
                offset,
                speed,
            });
            s.playing = true;
            s.position = offset;
        });
        LAST_PLAYED.with(|l| {
            l.set(Some(PlayedInfo {
                mode: mode.key(),
                factor: match mode {
                    PreviewMode::Normal => 1.0,
                    PreviewMode::PitchShift => d.ps_factor,
                    PreviewMode::TimeExpansion => TE_FACTOR,
                },
                start_secs: offset,
            }))
        });
        Ok(())
    })
}

/// Downloads the row's file. Xeno-canto rows go through Load's own path (the
/// recording's details, then its file), so in the desktop app the file lands in the
/// app's Xeno-canto folder, where Load finds it. A synthesizer's sound is made.
async fn fetch(
    state: AppState,
    item: &RecordingItem,
    on_progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<Fetched, Failure> {
    if item.is_synth() {
        let sound = super::synth::render_for_preview(&item.id).await?;
        return Ok(Fetched::Synth(sound));
    }
    if item.audio_via == "xc" {
        let id = item
            .xc_number()
            .ok_or_else(|| format!("unexpected id {}", item.id))?;
        let src = xc_client::resolve_source(state.is_tauri)
            .await
            .unwrap_or(XcSource::Proxy);
        let rec = xc_client::recording_by_id(&src, id)
            .await
            .map_err(|e| Failure::xc(&e, &src))?;
        let dl = xc_client::download_while(&src, &rec, on_progress)
            .await
            .map_err(|e| Failure::xc(&e, &src))?;
        return Ok(Fetched::Xc { rec, dl });
    }
    let url = preview_url(item, &xc_client::proxy_base()).ok_or("no audio link")?;
    let bytes = fetch_progress::fetch_bytes_checked(&url, on_progress)
        .await
        .map_err(|e| Failure::fetch(e, crate::search_client::source_label(&item.source)))?;
    Ok(Fetched::Url { bytes })
}

/// Decodes as Load does: M4A through the browser's decoder first.
async fn decode(bytes: &[u8]) -> Result<crate::types::AudioData, String> {
    use crate::audio::loader;
    if loader::is_m4a(bytes) {
        let rate = loader::parse_m4a_sample_rate(bytes);
        if let Ok(a) = crate::audio::browser_decode::decode_via_audio_context(
            bytes,
            crate::types::AudioFormat::M4a,
            rate,
        )
        .await
        {
            return Ok(a);
        }
    }
    loader::load_audio(bytes)
}

/// The strip's size in image pixels; the page scales it to the strip.
const STRIP_COLUMNS: usize = 800;
const STRIP_ROWS: u32 = 48;
/// FFT frames analysed for the strip between yields to the browser.
const STRIP_FRAMES_PER_STEP: usize = 4096;

/// `image` (greyscale) in `colormap`.
fn coloured(image: &PreviewImage, colormap: Colormap) -> PreviewImage {
    let mut pixels = image.pixels.as_ref().clone();
    for px in pixels.chunks_exact_mut(4) {
        let [r, g, b] = colormap.apply(px[0]);
        px[0] = r;
        px[1] = g;
        px[2] = b;
    }
    PreviewImage {
        width: image.width,
        height: image.height,
        pixels: Arc::new(pixels),
    }
}

/// Samples read per step of [`peaks`], between yields to the browser.
const PEAK_STEP: usize = 1 << 20;

/// The peak of the whole file and of its `band`, in dBFS (None for silence). The band
/// is filtered a step at a time, each step starting earlier by a filter warm-up that is
/// not measured. Returns None when `current` turns false.
async fn peaks(
    samples: &[f32],
    rate: u32,
    band: (f64, f64),
    current: impl Fn() -> bool,
) -> Option<(Option<f64>, Option<f64>)> {
    const WARMUP: usize = 8192;
    let mut full = 0.0f32;
    let mut in_band = 0.0f32;
    let mut pos = 0;
    while pos < samples.len() {
        let end = (pos + PEAK_STEP).min(samples.len());
        full = samples[pos..end].iter().fold(full, |m, s| m.max(s.abs()));
        let from = pos.saturating_sub(WARMUP);
        let filtered =
            crate::audio::playback::apply_bandpass(&samples[from..end], rate, band.0, band.1);
        in_band = filtered[pos - from..]
            .iter()
            .fold(in_band, |m, s| m.max(s.abs()));
        pos = end;
        crate::web_util::yield_now().await;
        if !current() {
            return None;
        }
    }
    let db = |p: f32| (p > 1e-9).then(|| 20.0 * (p as f64).log10());
    Some((db(full), db(in_band)))
}

/// The most gain a recording's preview gets, dB: more would make the noise of a quiet
/// recording loud.
const MAX_GAIN_DB: f64 = 30.0;
/// A synthesizer's sound has no noise, and Batsune's are as quiet as a bat is at the
/// microphone: down to about -50 dBFS.
const MAX_SYNTH_GAIN_DB: f64 = 60.0;

/// The gain that brings `peak_db` to -1 dBFS, at most `max_db`.
fn gain_for(peak_db: Option<f64>, max_db: f64) -> f64 {
    peak_db.map_or(0.0, |p| (-1.0 - p).clamp(-6.0, max_db))
}

impl Find {
    /// Downloads and decodes `item`, then plays it in `mode` from the start. `gen` is
    /// the preview's generation: a newer preview, Stop or closing the dialog ends the
    /// download.
    pub(super) fn download_preview(self, item: RecordingItem, mode: PreviewMode, gen: u64) {
        if too_long(&item) {
            self.set_preview_state(PreviewState::TooLong);
            return;
        }
        // In the click, so the browser lets the audio start after the download.
        prepare_audio(mode, item.preview_smp());
        let stage = self.preview_stage;
        stage.set(Some(if item.is_synth() {
            PreviewStage::Making
        } else {
            PreviewStage::Downloading(Progress::new(0, None))
        }));
        let state = self.state;
        spawn_local(async move {
            let current = move || SESSION.with(|s| s.borrow().gen) == gen;
            let too_big = Rc::new(Cell::new(false));
            let mut on_progress = {
                let too_big = too_big.clone();
                move |p: Progress| -> bool {
                    if !current() {
                        return false;
                    }
                    if p.total.is_some_and(|t| t > LIMIT_BYTES) || p.received > LIMIT_BYTES {
                        too_big.set(true);
                        return false;
                    }
                    // Only when the text would change: a large file arrives in
                    // thousands of pieces.
                    let changed = stage
                        .try_with_untracked(|s| match s {
                            Some(PreviewStage::Downloading(old)) => {
                                super::text::amount_text(*old) != super::text::amount_text(p)
                                    || old.percent() != p.percent()
                            }
                            _ => false,
                        })
                        .unwrap_or(false);
                    if changed {
                        stage.try_set(Some(PreviewStage::Downloading(p)));
                    }
                    true
                }
            };
            let fetched = fetch(state, &item, &mut on_progress).await;
            if !current() {
                return;
            }
            let fetched = match fetched {
                Ok(f) => f,
                Err(_) if too_big.get() => {
                    stage.try_set(None);
                    self.set_preview_state(PreviewState::TooLong);
                    return;
                }
                Err(failure) => {
                    self.fail_preview_with(failure);
                    return;
                }
            };
            stage.try_set(Some(PreviewStage::Decoding));
            // Long enough for the browser to draw "Decoding" before the decode holds
            // the page (a timer: a frame callback never comes in a hidden tab).
            crate::web_util::sleep_ms(50).await;
            let audio = decode(fetched.bytes()).await;
            if !current() {
                return;
            }
            let audio = match audio {
                Ok(a) => a,
                Err(e) => {
                    self.fail_preview(&e);
                    return;
                }
            };
            let rate = audio.sample_rate;
            let band = band_for(rate);
            // A bat recording of unknown rate that is not ultrasonic after all (a
            // heterodyne or time-expanded file): the bat band would be silent, so it
            // plays 1:1, as a streamed preview does. The remembered mode is kept.
            let audible = rate < ULTRASONIC_SMP;
            if audible {
                self.preview.try_update(|p| {
                    if let Some(p) = p {
                        p.mode = PreviewMode::Normal;
                        p.modes = false;
                    }
                });
            }
            let Some((peak_full, peak_band)) = peaks(&audio.samples, rate, band, current).await
            else {
                return;
            };
            // The strip: every call in the band, so the user can see where to move
            // the playhead.
            let mut strip = PeakStrip::new(audio.samples.len(), STRIP_COLUMNS);
            while !strip.step(&audio.samples, STRIP_FRAMES_PER_STEP) {
                crate::web_util::yield_now().await;
                if !current() {
                    return;
                }
            }
            let max_range = crate::dsp::depth_range::max_display_range_db(
                audio.metadata.bits_per_sample,
                audio.metadata.is_float,
            );
            // A strip of the bat band for bats; the whole range for other recordings,
            // whose sounds are mostly below it.
            let bats = self
                .preview
                .try_with_untracked(|p| p.as_ref().is_some_and(|p| p.bats))
                .unwrap_or(false);
            let lowest = if audible || !bats { 0.0 } else { band.0 };
            let image = strip.image(rate, STRIP_ROWS, lowest, max_range);
            let colormap = state.spect.hfr_colormap_preference().get_untracked();
            self.preview_image.try_set(Some(coloured(&image, colormap)));
            let ps_factor = ps_factor_for(rate);
            let max_gain_db = if item.is_synth() {
                MAX_SYNTH_GAIN_DB
            } else {
                MAX_GAIN_DB
            };
            DOWNLOADED.with(|d| {
                *d.borrow_mut() = Some(Downloaded {
                    id: item.id.clone(),
                    fetched,
                    source: audio.source.clone(),
                    rate,
                    band,
                    ps_factor,
                    gain_full_db: gain_for(peak_full, max_gain_db),
                    gain_band_db: gain_for(peak_band, max_gain_db),
                })
            });
            SESSION.with(|s| s.borrow_mut().len_s = audio.duration_secs);
            self.preview.try_update(|p| {
                if let Some(p) = p {
                    p.ps_factor = ps_factor;
                }
            });
            stage.try_set(None);
            if engine::context_running() {
                self.play_downloaded(0.0);
            } else {
                // The browser holds the audio back (no press on the page counted):
                // Play starts it.
                self.set_preview_state(PreviewState::Stopped);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_items::rec;
    use super::*;

    #[test]
    fn long_files_are_not_downloaded() {
        let at = |smp: u32, len: f64| rec(serde_json::json!({ "smp": smp, "len_s": len }));
        assert!(!too_long(&at(384_000, 60.0)));
        assert!(too_long(&at(384_000, 63.0)));
        assert!(!too_long(&at(96_000, 240.0)));
        assert!(too_long(&at(256_000, 400.0)));
        // Unknown length: checked as the bytes arrive.
        assert!(!too_long(&rec(serde_json::json!({ "smp": 384_000 }))));
        assert!(ULTRASONIC_SMP as f64 * 2.0 * 60.0 < LIMIT_BYTES as f64);
    }

    #[test]
    fn pitch_shift_factor_follows_the_rate() {
        let lowest = crate::dsp::ultrasonic::DEFAULT_LOWEST_BAT_HZ as f64;
        assert_eq!(ps_factor_with(96_000, lowest), 8.0);
        assert_eq!(ps_factor_with(256_000, lowest), 16.0);
        assert_eq!(ps_factor_with(384_000, lowest), 32.0);
    }

    #[test]
    fn gain_brings_the_peak_to_minus_1_db() {
        assert_eq!(gain_for(Some(-21.0), MAX_GAIN_DB), 20.0);
        assert_eq!(gain_for(Some(-80.0), MAX_GAIN_DB), 30.0);
        assert_eq!(gain_for(Some(0.0), MAX_GAIN_DB), -1.0);
        assert_eq!(gain_for(None, MAX_GAIN_DB), 0.0);
        assert_eq!(gain_for(Some(-48.0), MAX_SYNTH_GAIN_DB), 47.0);
    }
}
