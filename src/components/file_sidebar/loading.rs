use crate::audio::loader::load_audio;
use crate::canvas::spectral_store;
use crate::dsp::fft::compute_preview;
use crate::source_site::{SiteMetadata, SourceSite};
use crate::state::store_fields::*;
use crate::state::{AppState, FileSettings, LoadedFile};
use crate::types::{AudioFormat, SpectrogramData};
use js_sys;
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{File, FileReader};

use crate::audio::streaming_source::FileHandle;

use super::streaming_load::{
    build_streaming_overview, try_streaming_flac, try_streaming_flac_handle, try_streaming_m4a,
    try_streaming_m4a_handle, try_streaming_mp3, try_streaming_mp3_handle, try_streaming_ogg,
    try_streaming_ogg_handle, try_streaming_wav, try_streaming_wav_handle, SilenceCheck,
};

/// Maximum file size the browser can handle for full in-memory decode (~2 GB).
/// Files above this MUST use the streaming path; if streaming fails, they're rejected.
const MAX_FILE_SIZE: f64 = 2_000_000_000.0;

/// Once the total size of opened files reaches this threshold, prefer streaming
/// for newly opened supported formats to avoid piling up more in-memory decodes.
const TOTAL_OPEN_FILE_STREAMING_THRESHOLD: u64 = 500_000_000;

fn total_open_file_bytes(state: AppState) -> u64 {
    state.library.files().with_untracked(|files| {
        files
            .iter()
            .map(|file| file.audio.metadata.file_size as u64)
            .sum()
    })
}

/// Open a file the browser gave: streamed from the file when it is large,
/// decoded into memory otherwise.
pub(crate) async fn read_and_load_file(
    file: File,
    state: AppState,
    load_id: u64,
) -> Result<(), String> {
    let name = file.name();
    let size = file.size();
    let last_modified_ms = Some(file.last_modified());
    let projected_total_open_bytes = total_open_file_bytes(state).saturating_add(size as u64);
    let force_streaming = projected_total_open_bytes >= TOTAL_OPEN_FILE_STREAMING_THRESHOLD;

    // Helper: set last_modified_ms and compute file identity on the most recently added file
    let name_for_identity = name.clone();
    let finalize_loaded_file = move |state: AppState, lm: Option<f64>| {
        let file_size = size as u64;
        let file_name = name_for_identity.clone();
        state.library.files().update(|files| {
            if let Some(f) = files.last_mut() {
                f.last_modified_ms = lm;
            }
        });
        // Compute file identity (Layer 1 + Layer 2 async)
        let file_index = state
            .library
            .files()
            .get_untracked()
            .len()
            .saturating_sub(1);
        // Read data_offset/data_size from the loaded file's metadata
        let (data_offset, data_size) = state.library.files().with_untracked(|files| {
            files
                .get(file_index)
                .map(|f| (f.audio.metadata.data_offset, f.audio.metadata.data_size))
                .unwrap_or((None, None))
        });
        crate::file_identity::start_identity_computation(
            state,
            file_index,
            file_name,
            file_size,
            None,
            data_offset,
            data_size,
            lm,
        );
    };

    // Always attempt the streaming path — each try_streaming_* probes only
    // the format header (a few dozen KB) and bails fast via the decoded-size
    // threshold if in-memory would fit. This catches heavily-compressed audio
    // (HE-AAC audiobooks, low-bitrate MP3) where compressed size is small but
    // decoded PCM runs into the gigabytes.
    state.loading_update(load_id, crate::state::LoadingStage::Streaming);
    match try_streaming_wav(&file, &name, state, force_streaming, load_id).await {
        Ok(()) => {
            finalize_loaded_file(state, last_modified_ms);
            return Ok(());
        }
        Err(e) => {
            log::info!("WAV streaming not applicable for {}: {}", name, e);
        }
    }
    match try_streaming_flac(&file, &name, state, force_streaming, load_id).await {
        Ok(()) => {
            finalize_loaded_file(state, last_modified_ms);
            return Ok(());
        }
        Err(e) => {
            log::info!("FLAC streaming not applicable for {}: {}", name, e);
        }
    }
    match try_streaming_mp3(&file, &name, state, force_streaming, load_id).await {
        Ok(()) => {
            finalize_loaded_file(state, last_modified_ms);
            return Ok(());
        }
        Err(e) => {
            log::info!("MP3 streaming not applicable for {}: {}", name, e);
        }
    }
    match try_streaming_ogg(&file, &name, state, force_streaming, load_id).await {
        Ok(()) => {
            finalize_loaded_file(state, last_modified_ms);
            return Ok(());
        }
        Err(e) => {
            log::info!("OGG streaming not applicable for {}: {}", name, e);
        }
    }
    match try_streaming_m4a(&file, &name, state, force_streaming, load_id).await {
        Ok(()) => {
            finalize_loaded_file(state, last_modified_ms);
            return Ok(());
        }
        Err(e) => {
            log::info!("M4A streaming not applicable for {}: {}", name, e);
        }
    }
    // Streaming didn't apply — fall through to full decode
    state.loading_update(load_id, crate::state::LoadingStage::Decoding);

    if size > MAX_FILE_SIZE {
        let msg = too_large_message(size);
        state.show_error_toast(&msg);
        return Err(msg);
    }
    let bytes = read_file_bytes(&file).await?;
    let result = load_named_bytes_id(name, &bytes, None, None, None, state, load_id, false).await;
    if let Ok(file_id) = result {
        // The decoded file keeps no bytes. Its hashes are computed from the
        // browser's file when the Info panel asks for them.
        state.library.files().update(|files| {
            if let Some(f) = files.iter_mut().find(|f| f.id == file_id) {
                f.hash_source = Some(crate::audio::streaming_source::FileHandle::WebFile(
                    file.clone(),
                ));
            }
        });
        finalize_loaded_file(state, last_modified_ms);
    }
    result.map(|_| ())
}

/// The error for a file above [`MAX_FILE_SIZE`] that no streamed open accepted.
fn too_large_message(size: f64) -> String {
    format!(
        "File too large ({:.1} GB) — only WAV, FLAC, MP3, OGG, and M4A files can be streamed above 2 GB",
        size / 1_000_000_000.0
    )
}

/// Try the streamed opens in turn (WAV, FLAC, MP3, OGG, M4A), the same order
/// [`read_and_load_file`] uses. Returns true when one of them opened the file.
/// Each one reads only the start of the file before it rejects another format.
async fn try_streaming_any(
    handle: &FileHandle,
    size: u64,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> bool {
    match try_streaming_wav_handle(handle.clone(), size, name, state, force_streaming, load_id)
        .await
    {
        Ok(()) => return true,
        Err(e) => log::info!("WAV streaming not applicable for {name}: {e}"),
    }
    match try_streaming_flac_handle(handle.clone(), size, name, state, force_streaming, load_id)
        .await
    {
        Ok(()) => return true,
        Err(e) => log::info!("FLAC streaming not applicable for {name}: {e}"),
    }
    match try_streaming_mp3_handle(handle.clone(), size, name, state, force_streaming, load_id)
        .await
    {
        Ok(()) => return true,
        Err(e) => log::info!("MP3 streaming not applicable for {name}: {e}"),
    }
    match try_streaming_ogg_handle(handle.clone(), size, name, state, force_streaming, load_id)
        .await
    {
        Ok(()) => return true,
        Err(e) => log::info!("OGG streaming not applicable for {name}: {e}"),
    }
    match try_streaming_m4a_handle(handle.clone(), size, name, state, force_streaming, load_id)
        .await
    {
        Ok(()) => return true,
        Err(e) => log::info!("M4A streaming not applicable for {name}: {e}"),
    }
    false
}

/// Open the file of `size` bytes at `path` on disk (Tauri): streamed from
/// disk when it is a large WAV, FLAC, MP3, OGG or M4A, as
/// [`read_and_load_file`] does for a file the browser gave, and read into
/// memory otherwise. A file above [`MAX_FILE_SIZE`] that cannot be streamed
/// is refused with an error.
async fn load_native_file_sized(
    path: String,
    size: u64,
    state: AppState,
    load_id: u64,
) -> Result<(), String> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string();
    let force_streaming =
        total_open_file_bytes(state).saturating_add(size) >= TOTAL_OPEN_FILE_STREAMING_THRESHOLD;
    state.loading_update(load_id, crate::state::LoadingStage::Streaming);
    let handle = FileHandle::TauriPath(path.clone());
    if !try_streaming_any(&handle, size, &name, state, force_streaming, load_id).await {
        if size as f64 > MAX_FILE_SIZE {
            return Err(too_large_message(size as f64));
        }
        return load_native_file_in_memory(path, state, load_id).await;
    }

    // The streaming path leaves the file's identity to its caller.
    let file_index = state
        .library
        .files()
        .get_untracked()
        .len()
        .saturating_sub(1);
    let (data_offset, data_size) = state.library.files().with_untracked(|files| {
        files
            .get(file_index)
            .map(|f| (f.audio.metadata.data_offset, f.audio.metadata.data_size))
            .unwrap_or((None, None))
    });
    crate::file_identity::start_identity_computation(
        state,
        file_index,
        name,
        size,
        None,
        data_offset,
        data_size,
        None,
    );
    attach_native_path(state, file_index, &path);
    Ok(())
}

/// Open a WAV of `size` bytes at `path` on disk (Tauri), for callers that
/// wrote the file and know its size. Same as [`load_native_file_sized`].
pub(crate) async fn load_native_wav(
    path: String,
    size: u64,
    state: AppState,
    load_id: u64,
) -> Result<(), String> {
    load_native_file_sized(path, size, state, load_id).await
}

/// A time expansion factor that the site a file came from gives for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SourceFactor {
    /// The site states the factor: Wikimedia Commons' P14424 statement, or the search
    /// server's reading of the file's header. It is used even when the file states
    /// another.
    Stated(f64),
    /// The Recordings library worked the factor out from the file's sample rate or the
    /// recording's text. It is used only when the file states no factor itself.
    Estimated(f64),
}

impl SourceFactor {
    /// The factor to correct the file with, given the factor the file states.
    pub(crate) fn to_apply(self, declared: Option<f64>) -> Option<f64> {
        match self {
            SourceFactor::Stated(f) => Some(f),
            SourceFactor::Estimated(f) => declared.is_none().then_some(f),
        }
    }
}

/// Decode `bytes` and add them to the library as a new file.
///
/// `site_metadata` is the site the file came from (Xeno-canto, Wikimedia
/// Commons, ...) with its label/value rows for the metadata panel.
/// `time_expansion` reinterprets the decoded samples at their true rate for
/// recordings stored time-expanded (see `AudioData::apply_time_expansion`); `None`
/// uses the factor the file itself states, if any.
pub(crate) async fn load_named_bytes(
    name: String,
    bytes: &[u8],
    site_metadata: Option<SiteMetadata>,
    xc_hashes: Option<crate::state::SidecarHashes>,
    time_expansion: Option<SourceFactor>,
    state: AppState,
    load_id: u64,
    is_demo: bool,
) -> Result<(), String> {
    load_named_bytes_id(
        name,
        bytes,
        site_metadata,
        xc_hashes,
        time_expansion,
        state,
        load_id,
        is_demo,
    )
    .await
    .map(|_| ())
}

/// `load_named_bytes`, returning the new file's id (`LoadedFile.id`). A
/// caller that goes on to work with the file finds it by this id: its
/// position in the list changes when other files are closed.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn load_named_bytes_id(
    name: String,
    bytes: &[u8],
    site_metadata: Option<SiteMetadata>,
    xc_hashes: Option<crate::state::SidecarHashes>,
    time_expansion: Option<SourceFactor>,
    state: AppState,
    load_id: u64,
    is_demo: bool,
) -> Result<u64, String> {
    let mut wav_markers = crate::audio::loader::parse_wav_markers(bytes);
    let is_m4a = crate::audio::loader::is_m4a(bytes);
    // For M4A, prefer the browser's AudioContext decoder: it handles every AAC
    // variant the OS media stack supports (HE-AAC, PS, ELD, and odd ffmpeg
    // outputs where symphonia can't extract channel info). Fall back to
    // symphonia only if the browser refuses the file.
    let mut audio = if is_m4a {
        let native_rate = crate::audio::loader::parse_m4a_sample_rate(bytes);
        match crate::audio::browser_decode::decode_via_audio_context(
            bytes,
            AudioFormat::M4a,
            native_rate,
        )
        .await
        {
            Ok(a) => a,
            Err(browser_err) => {
                log::info!("browser AudioContext rejected m4a ({browser_err}); trying symphonia");
                match load_audio(bytes) {
                    Ok(a) => a,
                    Err(sym_err) => {
                        return Err(format!("browser: {browser_err}; symphonia: {sym_err}"));
                    }
                }
            }
        }
    } else {
        load_audio(bytes)?
    };
    if is_m4a {
        if wav_markers.is_empty() {
            wav_markers = crate::audio::loader::parse_m4a_chapters(bytes, audio.sample_rate);
        }
        // Browser decode path yields no tags; parse ilst from raw bytes so the
        // metadata panel still shows title/artist/etc. for m4a.
        if audio.metadata.guano.is_none() {
            let tags = crate::audio::loader::parse_m4a_tags(bytes);
            if !tags.is_empty() {
                let mut guano = crate::audio::guano::GuanoMetadata::new();
                for (k, v) in tags {
                    guano.add(&k, &v);
                }
                audio.metadata.guano = Some(guano);
            }
        }
    }
    // Correct the rate before anything derived from it - preview, silence
    // scan, spectrogram geometry - is computed below. The factor is the one the
    // source gave, else the one the file itself states (a bat detector's GUANO
    // `TE` field or `wamd` chunk).
    let from_source =
        time_expansion.and_then(|f| f.to_apply(audio.metadata.declared_time_expansion()));
    if let Some((te, origin)) = crate::types::time_expansion_to_apply(from_source, &audio.metadata)
    {
        if audio.apply_time_expansion(te, origin) {
            log::info!(
                "{name}: time expansion {te}x applied, true rate {} Hz",
                audio.sample_rate
            );
        } else {
            log::warn!("{name}: ignoring unusable time expansion factor {te}");
        }
    }

    log::info!(
        "Loaded {}: {} samples, {} Hz, {:.2}s",
        name,
        audio.source.total_samples(),
        audio.sample_rate,
        audio.duration_secs
    );

    // Phase 1: fast preview
    state.loading_update(load_id, crate::state::LoadingStage::Preview);
    let display_dc = crate::canvas::display_dc::head_offset(&audio);
    let preview = compute_preview(&audio, 256, 128, display_dc);
    let audio_for_stft = audio.clone();
    let name_check = name.clone();

    const HOP_SIZE: usize = 512; // baseline LOD hop
    let fft_size: usize = state
        .spect
        .fft_mode()
        .get_untracked()
        .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);

    // Check for silent/quiet files — scan first 30s only
    let (silence_check, cached_peak_db) = {
        use crate::audio::source::{ChannelView, DEFAULT_ANALYSIS_WINDOW_SECS};
        let total_len = audio.source.total_samples() as usize;
        let scan_end =
            total_len.min((DEFAULT_ANALYSIS_WINDOW_SECS * audio.sample_rate as f64) as usize);
        let scan_samples = audio.source.read_region(ChannelView::MonoMix, 0, scan_end);
        let peak = scan_samples.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        if peak < 0.002 {
            (Some(SilenceCheck::Silent), None)
        } else if peak > 1e-10 {
            let peak_db = 20.0 * (peak as f64).log10();
            let auto_db = -3.0 - peak_db;
            let sc = if auto_db > 30.0 {
                Some(SilenceCheck::HighGain(auto_db))
            } else {
                None
            };
            (sc, Some(peak_db))
        } else {
            (None, None)
        }
    };

    let total_len = audio.source.total_samples() as usize;
    let total_cols = crate::dsp::fft::display_column_count(total_len, HOP_SIZE);

    let placeholder_spec = SpectrogramData {
        columns: Arc::new(Vec::new()),
        total_columns: total_cols,
        freq_resolution: audio.sample_rate as f64 / fft_size as f64,
        time_resolution: HOP_SIZE as f64 / audio.sample_rate as f64,
        max_freq: audio.sample_rate as f64 / 2.0,
        sample_rate: audio.sample_rate,
    };

    let heterodyne_hint = site_metadata.as_ref().and_then(|m| {
        crate::heterodyne::file_hint(&m.fields, audio.metadata.time_expansion, audio.sample_rate)
    });

    let opened_time_expansion = audio.metadata.time_expansion;
    let new_id = crate::state::next_file_id();
    let mut file = LoadedFile {
        id: new_id,
        name,
        audio,
        spectrogram: placeholder_spec,
        preview: Some(preview),
        overview_image: None,
        site_metadata,
        heterodyne_hint,
        species_range: None,
        xc_hashes,
        is_demo,
        is_recording: false,
        is_live_listen: false,
        settings: FileSettings::default(),
        add_order: 0,
        last_modified_ms: None,
        origin_clip: None,
        identity: None,
        file_handle: None,
        cached_peak_db,
        cached_full_peak_db: None,
        read_only: false,
        had_sidecar: false,
        beside_only: false,
        saved_hashes: None,
        hash_source: None,
        wav_markers,
        loading_id: Some(load_id),
        min_display_freq: None,
        max_display_freq: None,
        opened_time_expansion,
        hfr_on_at_correction: None,
        suggested_time_expansion: None,
        x8_project: None,
    };
    // Needs the built file: the species is looked up as the typical-calls
    // strip does, by the recording's country as well as its name.
    file.species_range = crate::species_check::file_finding(&file);
    let file_index;
    {
        let mut idx = 0;
        state.library.files().update(|files| {
            idx = files.len();
            file.add_order = idx;
            files.push(file);
        });
        // A denoised copy (or its original) opens on its partner's view.
        state.adopt_shared_settings(idx);
        // NB: must be OUTSIDE the files().update() closure — current_index and
        // files are siblings in the `library` store, so setting one while the
        // other's write guard is held silently no-ops (reactive_stores).
        state.library.current_index().set(Some(idx));
        file_index = idx;
    }
    crate::canvas::display_dc::seed_mono(new_id, display_dc);

    // Stable id of the file we just pushed. Background/async writes below guard on
    // this rather than the (positional index, name) pair — removing a file shifts
    // indices and a duplicate-named file could otherwise pass a name check and get
    // someone else's decoded data written into it.
    let expected_id = state
        .library
        .files()
        .get_untracked()
        .get(file_index)
        .map(|f| f.id);

    // Auto-switch main_view to ZcChart for Anabat .zc files. The
    // recording has no continuous waveform, so the Spectrogram view
    // would render a blank canvas; the dot plot is the only correct
    // visualisation. Honour an existing ZcChart selection too.
    let is_zc_file = state.library.files().with_untracked(|files| {
        files
            .get(file_index)
            .and_then(|f| f.audio.metadata.zc_data.as_ref())
            .is_some()
    });
    let shown = state.viewmode.main_view().get_untracked();
    if is_zc_file && shown != crate::state::MainView::ZcChart {
        if state.viewmode.zc_auto_from().get_untracked().is_none() {
            state.viewmode.zc_auto_from().set(Some(shown));
        }
        state
            .viewmode
            .main_view()
            .set(crate::state::MainView::ZcChart);
    }

    // Compute file identity (Layer 1 + Layer 2 with bytes available)
    let (data_offset, data_size) = state.library.files().with_untracked(|files| {
        files
            .get(file_index)
            .map(|f| (f.audio.metadata.data_offset, f.audio.metadata.data_size))
            .unwrap_or((None, None))
    });
    crate::file_identity::start_identity_computation(
        state,
        file_index,
        name_check.clone(),
        bytes.len() as u64,
        Some(bytes.to_vec()),
        data_offset,
        data_size,
        None,
    );

    // Measure the whole file's levels, including its whole-file peak.
    crate::level_pass::start(state, file_index);

    // Notify user about silent/quiet files
    if let Some(check) = silence_check {
        match check {
            SilenceCheck::Silent => {
                state.gain.auto().set(false);
                state.gain.db().set(0.0);
                state.show_info_toast("File appears silent \u{2014} auto-gain disabled");
            }
            SilenceCheck::HighGain(db) => {
                state.show_info_toast(format!("Quiet file \u{2014} auto-gain: +{:.0} dB", db));
            }
        }
    }

    state.loading_update(load_id, crate::state::LoadingStage::Finalizing);

    // Set spectrogram metadata — tiles are computed on-demand by the tile
    // cache (schedule_tile_lod / schedule_tile_on_demand) as the user
    // scrolls, so no upfront full-file STFT is needed.
    let time_resolution = HOP_SIZE as f64 / audio_for_stft.sample_rate as f64;
    let freq_resolution = audio_for_stft.sample_rate as f64 / fft_size as f64;
    let max_freq = audio_for_stft.sample_rate as f64 / 2.0;

    let spectrogram = SpectrogramData {
        columns: Arc::new(Vec::new()),
        total_columns: total_cols,
        freq_resolution,
        time_resolution,
        max_freq,
        sample_rate: audio_for_stft.sample_rate,
    };
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(file_index) {
            if Some(f.id) == expected_id {
                f.spectrogram = spectrogram;
            }
        }
    });

    // Initialise spectral store so on-demand tile computation can cache
    // STFT columns for chromagram and other consumers.
    spectral_store::init(file_index, total_cols, fft_size);

    // Build waveform overview in the background
    let name_for_overview = name_check.clone();
    wasm_bindgen_futures::spawn_local(build_streaming_overview(
        state,
        file_index,
        name_for_overview,
    ));

    // Signal the spectrogram canvas to start rendering visible tiles on-demand
    state
        .viewmode
        .tile_ready_signal()
        .update(|n| *n = n.wrapping_add(1));

    Ok(new_id)
}

const DEMO_SOUNDS_BASE: &str = "https://archive.oversample.com";
const DEMO_SOUNDS_FALLBACK_BASE: &str =
    "https://cdn.jsdelivr.net/gh/pengowray/bat-demo-sounds@main";

async fn fetch_demo_bytes(url: &str) -> Result<Vec<u8>, String> {
    match fetch_bytes(url).await {
        Ok(b) => Ok(b),
        Err(e) => {
            let fb = url.replacen(DEMO_SOUNDS_BASE, DEMO_SOUNDS_FALLBACK_BASE, 1);
            if fb == url {
                return Err(e);
            }
            log::warn!("Demo fetch failed ({e}), retrying via jsDelivr");
            fetch_bytes(&fb).await
        }
    }
}

async fn fetch_demo_text(url: &str) -> Result<String, String> {
    match fetch_text(url).await {
        Ok(t) => Ok(t),
        Err(e) => {
            let fb = url.replacen(DEMO_SOUNDS_BASE, DEMO_SOUNDS_FALLBACK_BASE, 1);
            if fb == url {
                return Err(e);
            }
            log::warn!("Demo fetch failed ({e}), retrying via jsDelivr");
            fetch_text(&fb).await
        }
    }
}

pub(crate) async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or("No window")?;
    let resp_value = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| format!("fetch error: {e:?}"))?;
    let resp: web_sys::Response = resp_value
        .dyn_into()
        .map_err(|_| "Response cast failed".to_string())?;
    if !resp.ok() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let buf = JsFuture::from(resp.array_buffer().map_err(|e| format!("{e:?}"))?)
        .await
        .map_err(|e| format!("array_buffer: {e:?}"))?;
    let uint8 = js_sys::Uint8Array::new(&buf);
    Ok(uint8.to_vec())
}

pub(crate) async fn fetch_text(url: &str) -> Result<String, String> {
    let window = web_sys::window().ok_or("No window")?;
    let resp_value = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| format!("fetch error: {e:?}"))?;
    let resp: web_sys::Response = resp_value
        .dyn_into()
        .map_err(|_| "Response cast failed".to_string())?;
    if !resp.ok() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let text = JsFuture::from(resp.text().map_err(|e| format!("{e:?}"))?)
        .await
        .map_err(|e| format!("text: {e:?}"))?;
    text.as_string().ok_or("Not a string".to_string())
}

/// Extract hash data from an XC sidecar JSON.
/// Tries `json["_app"]` first (new format), then falls back to top-level keys (legacy).
fn extract_sidecar_hashes(json: &serde_json::Value) -> crate::state::SidecarHashes {
    let src = if json["_app"].is_object() {
        &json["_app"]
    } else {
        json
    };
    crate::state::SidecarHashes {
        blake3: src["blake3"].as_str().map(|s| s.to_string()),
        sha256: src["sha256"].as_str().map(|s| s.to_string()),
        file_size: src["file_size"].as_u64(),
        spot_hash_b3: src["spot_hash_b3"].as_str().map(|s| s.to_string()),
        content_hash: src["content_hash"].as_str().map(|s| s.to_string()),
        data_offset: src["data_offset"].as_u64(),
        data_size: src["data_size"].as_u64(),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DemoEntry {
    pub filename: String,
    pub metadata_file: Option<String>,
    /// English common name (e.g. "Pond Myotis")
    pub en: Option<String>,
    /// Scientific name (e.g. "Myotis dasycneme")
    pub species: Option<String>,
    /// XC group if known (e.g. "bats")
    pub group: Option<String>,
}

impl DemoEntry {
    /// Heuristic: is this entry a bat recording?
    /// Checks group field, then falls back to known bat family name patterns in the species.
    pub fn is_bat(&self) -> bool {
        if let Some(grp) = &self.group {
            return grp == "bats";
        }
        // Check filename prefix pattern — bat recordings from XC batch download
        // will have bat species names. We also check known bat families by genus.
        // For demo sounds, we check the metadata species or filename.
        if let Some(sp) = &self.species {
            return is_bat_species(sp);
        }
        false
    }
}

/// Known bat family genera patterns (non-exhaustive but covers XC bat listings).
fn is_bat_species(species: &str) -> bool {
    // If the filename/species contains known bat genera or family indicators
    let lower = species.to_lowercase();
    // Common bat genera/family fragments
    const BAT_HINTS: &[&str] = &[
        "myotis",
        "eptesicus",
        "pipistrellus",
        "nyctalus",
        "vespertilio",
        "plecotus",
        "rhinolophus",
        "hipposideros",
        "miniopterus",
        "barbastella",
        "tadarida",
        "molossus",
        "pteropus",
        "rousettus",
        "nyctimene",
        "austronomus",
        "chalinolobus",
        "vespadelus",
        "scotophilus",
        "lasiurus",
        "artibeus",
        "carollia",
        "desmodus",
        "glossophaga",
        "phyllostomus",
        "noctilio",
        "mormoops",
        "pteronotus",
        "emballonura",
        "taphozous",
        "saccolaimus",
        "coleura",
        "nycteris",
        "megaderma",
        "rhinopoma",
        "craseonycteris",
        "thyroptera",
        "furipterus",
        "natalus",
    ];
    BAT_HINTS.iter().any(|hint| lower.contains(hint))
}

pub(crate) async fn fetch_demo_index() -> Result<Vec<DemoEntry>, String> {
    let index_url = format!("{}/index.json", DEMO_SOUNDS_BASE);
    let index_text = fetch_demo_text(&index_url).await?;
    let index: serde_json::Value =
        serde_json::from_str(&index_text).map_err(|e| format!("index parse: {e}"))?;

    let sounds = index["sounds"]
        .as_array()
        .ok_or("No sounds array in index")?;

    let entries = sounds
        .iter()
        .filter_map(|sound| {
            let filename = sound["filename"].as_str()?.to_string();
            let metadata_file = sound["metadata"].as_str().map(|s| s.to_string());
            let en = sound["en"].as_str().map(|s| s.to_string());
            let species = sound["species"].as_str().map(|s| s.to_string());
            let group = sound["group"].as_str().map(|s| s.to_string());
            Some(DemoEntry {
                filename,
                metadata_file,
                en,
                species,
                group,
            })
        })
        .collect();

    Ok(entries)
}

/// Details fetched from an XC metadata sidecar — length + sample rate.
/// Used by the "Bats For You" suggestions to show duration and max frequency
/// without decoding the audio file.
#[derive(Clone, Debug, Default)]
pub(crate) struct DemoDetails {
    pub duration_secs: Option<f64>,
    pub sample_rate_hz: Option<u64>,
}

fn parse_xc_length(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.split(':').collect();
    let nums: Option<Vec<f64>> = parts.iter().map(|p| p.trim().parse::<f64>().ok()).collect();
    let nums = nums?;
    match nums.len() {
        1 => Some(nums[0]),
        2 => Some(nums[0] * 60.0 + nums[1]),
        3 => Some(nums[0] * 3600.0 + nums[1] * 60.0 + nums[2]),
        _ => None,
    }
}

/// Fetch the XC metadata sidecar for a demo entry and extract length + sample rate.
/// Silently returns defaults on failure so callers can render what they have.
pub(crate) async fn fetch_demo_details(metadata_file: &str) -> DemoDetails {
    let encoded = js_sys::encode_uri_component(metadata_file);
    let meta_url = format!(
        "{}/sounds/{}",
        DEMO_SOUNDS_BASE,
        encoded.as_string().unwrap_or_default()
    );
    let Ok(text) = fetch_demo_text(&meta_url).await else {
        return DemoDetails::default();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return DemoDetails::default();
    };
    let duration_secs = json["length"].as_str().and_then(parse_xc_length);
    let sample_rate_hz = json["smp"]
        .as_u64()
        .or_else(|| json["smp"].as_f64().map(|f| f as u64));
    DemoDetails {
        duration_secs,
        sample_rate_hz,
    }
}

/// If a demo with this filename is already open, return its index in `state.library.files()`.
/// Used to jump-to-existing instead of opening a duplicate when the user clicks
/// the same demo bat suggestion twice.
pub(crate) fn find_open_demo(state: AppState, filename: &str) -> Option<usize> {
    state
        .library
        .files()
        .with_untracked(|files| files.iter().position(|f| f.is_demo && f.name == filename))
}

pub(crate) async fn load_single_demo(
    entry: &DemoEntry,
    state: AppState,
    load_id: u64,
) -> Result<(), String> {
    // Fetch XC metadata sidecar if available
    let (site_metadata, xc_hashes) = if let Some(meta_file) = &entry.metadata_file {
        let encoded = js_sys::encode_uri_component(meta_file);
        let meta_url = format!(
            "{}/sounds/{}",
            DEMO_SOUNDS_BASE,
            encoded.as_string().unwrap_or_default()
        );
        match fetch_demo_text(&meta_url).await {
            Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(json) => {
                    let hashes = extract_sidecar_hashes(&json);
                    let hashes = if hashes.is_empty() {
                        None
                    } else {
                        Some(hashes)
                    };
                    let fields = xc_lib::metadata::parse_xc_json_metadata(&json);
                    (
                        Some(SiteMetadata::new(SourceSite::XenoCanto, fields)),
                        hashes,
                    )
                }
                Err(e) => {
                    log::warn!("Failed to parse XC metadata for {}: {}", entry.filename, e);
                    (None, None)
                }
            },
            Err(e) => {
                log::warn!("Failed to fetch XC metadata for {}: {}", entry.filename, e);
                (None, None)
            }
        }
    } else {
        (None, None)
    };

    let encoded = js_sys::encode_uri_component(&entry.filename);
    let audio_url = format!(
        "{}/sounds/{}",
        DEMO_SOUNDS_BASE,
        encoded.as_string().unwrap_or_default()
    );
    log::info!("Fetching demo: {}", entry.filename);
    let bytes = fetch_demo_bytes(&audio_url).await?;
    load_named_bytes(
        entry.filename.clone(),
        &bytes,
        site_metadata,
        xc_hashes,
        None,
        state,
        load_id,
        true,
    )
    .await
}

pub(crate) async fn read_file_bytes(file: &File) -> Result<Vec<u8>, String> {
    let reader = FileReader::new().map_err(|e| format!("FileReader: {e:?}"))?;
    let reader_clone = reader.clone();

    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let resolve_clone = resolve.clone();
        let reject_clone = reject.clone();

        let onload = Closure::once(move |_: web_sys::Event| {
            resolve_clone.call0(&JsValue::NULL).unwrap();
        });
        let onerror = Closure::once(move |_: web_sys::Event| {
            reject_clone.call0(&JsValue::NULL).unwrap();
        });

        reader_clone.set_onloadend(Some(onload.as_ref().unchecked_ref()));
        reader_clone.set_onerror(Some(onerror.as_ref().unchecked_ref()));

        onload.forget();
        onerror.forget();
    });

    reader
        .read_as_array_buffer(file)
        .map_err(|e| format!("read_as_array_buffer: {e:?}"))?;

    JsFuture::from(promise)
        .await
        .map_err(|e| format!("FileReader await: {e:?}"))?;

    let result = reader.result().map_err(|e| format!("result: {e:?}"))?;
    let array_buffer = result
        .dyn_into::<js_sys::ArrayBuffer>()
        .map_err(|_| "Expected ArrayBuffer".to_string())?;
    let uint8_array = js_sys::Uint8Array::new(&array_buffer);
    Ok(uint8_array.to_vec())
}

/// Generate chunk indices in expanding-ring order from a center chunk.
/// Returns indices: center, center-1, center+1, center-2, center+2, ...
/// Load a file from a native filesystem path (Tauri only) through
/// [`load_native_file_sized`], which streams a large WAV, FLAC, MP3, OGG or
/// M4A from disk and reads anything else into memory.
pub(crate) async fn load_native_file(
    path: String,
    state: AppState,
    load_id: u64,
) -> Result<(), String> {
    match crate::tauri_bridge::file_size(&path).await {
        Ok(size) => load_native_file_sized(path, size, state, load_id).await,
        Err(e) => {
            log::warn!("No size for {path}, reading it into memory: {e}");
            load_native_file_in_memory(path, state, load_id).await
        }
    }
}

/// Reads the file's bytes via IPC in parts, decodes them in WASM, and stores
/// the original path in FileIdentity.
async fn load_native_file_in_memory(
    path: String,
    state: AppState,
    load_id: u64,
) -> Result<(), String> {
    // Extract filename from path
    let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string();

    // Read bytes via Tauri IPC
    state.loading_update(load_id, crate::state::LoadingStage::Decoding);
    let bytes = crate::tauri_bridge::read_whole_file(&path).await?;

    // Decode and add to state using existing pipeline
    load_named_bytes(
        name.clone(),
        &bytes,
        None,
        None,
        None,
        state,
        load_id,
        false,
    )
    .await?;

    // The file was just added — set the native path on identity
    let file_index = state
        .library
        .files()
        .get_untracked()
        .len()
        .saturating_sub(1);

    // start_identity_computation was already called inside load_named_bytes.
    attach_native_path(state, file_index, &path);

    Ok(())
}

/// Record that the file at `file_index` came from `path` on disk: saves then
/// write its annotation file beside it, its hashes are computed from the file
/// on disk when the Info panel asks for them, and an annotation file or a
/// TASCAM X8 project file already beside it is loaded.
fn attach_native_path(state: AppState, file_index: usize, path: &str) {
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(file_index) {
            if let Some(ref mut id) = f.identity {
                id.file_path = Some(path.to_string());
            }
            f.hash_source = Some(crate::audio::streaming_source::FileHandle::TauriPath(
                path.to_string(),
            ));
        }
    });

    // The central store was already tried by start_identity_computation, but
    // the identity had no path then.
    let (file_id, identity) = state.library.files().with_untracked(|files| {
        let f = files.get(file_index);
        (f.map(|f| f.id), f.and_then(|f| f.identity.clone()))
    });
    if let Some(file_id) = file_id {
        super::open_files::read_x8_project_beside(state, file_id, path);
    }
    if let Some(id) = identity {
        crate::opfs::load_annotations(state, file_index, id);
    }
}
