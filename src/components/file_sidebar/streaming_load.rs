use crate::audio::loader::{
    id3v2_tag_size, is_m4a, is_mp3, is_ogg, parse_flac_header, parse_m4a_chapters,
    parse_mp3_header, parse_ogg_header, parse_wav_header_with_file_size,
};
use crate::audio::streaming_source::{
    FileHandle, StreamingFlacSource, StreamingM4aSource, StreamingMp3Source, StreamingOggSource,
    StreamingWavSource,
};
use crate::dsp::fft::compute_preview;
use crate::state::store_fields::*;
use crate::state::{AppState, FileSettings, LoadedFile};
use crate::types::{AudioData, SpectrogramData};
use crate::web_util::sleep_ms;
use leptos::prelude::*;
use std::sync::Arc;
use web_sys::File;

pub(super) enum SilenceCheck {
    Silent,
    HighGain(f64),
}

/// Decoded size threshold for streaming (512 MB of f32 samples).
const STREAMING_DECODED_THRESHOLD: u64 = 512 * 1024 * 1024;

fn should_stream_from_decoded_size(
    decoded_bytes: u64,
    force_streaming: bool,
) -> Result<(), String> {
    if force_streaming || decoded_bytes >= STREAMING_DECODED_THRESHOLD {
        Ok(())
    } else {
        Err(format!(
            "Decoded size {:.0} MB below streaming threshold",
            decoded_bytes as f64 / 1_048_576.0
        ))
    }
}

/// The per-decoder data for registering a freshly-decoded streaming file.
/// Everything else about the post-decode finalize is shared — see
/// `push_streaming_file` / `prefetch_window` / `finish_streaming_file`, which
/// replace what used to be ~90 copy-pasted lines in each of the 5 decoders.
pub(super) struct NewStreamingFile {
    pub name: String,
    pub audio: AudioData,
    pub spectrogram: SpectrogramData,
    pub preview: crate::types::PreviewImage,
    pub cached_peak_db: Option<f64>,
    pub wav_markers: Vec<crate::types::WavMarker>,
    /// Where the audio is read from: a file the browser gave, or a path.
    pub handle: FileHandle,
    pub load_id: u64,
    pub total_cols: usize,
    pub fft_size: usize,
    pub silence_check: Option<SilenceCheck>,
    /// The mono mix's offset, from [`crate::canvas::display_dc::head_offset`].
    pub display_dc: f32,
}

/// Push a freshly-decoded streaming file into the library, select it, and run the
/// shared post-load work (full-file peak scan, silent/quiet toast, spectral-store
/// init). Returns the new file's index.
/// Hop size (samples) used for streaming-file spectrogram column counts.
/// Mirrors the `HOP_SIZE` used in the per-format setup paths.
const STREAM_HOP_SIZE: usize = 512;

/// Number of STFT columns for `total_frames` at the given FFT size
/// (Hann window, hop = [`STREAM_HOP_SIZE`]). Used by the post-decode
/// reconciliation so its width math matches the setup paths exactly.
fn streaming_total_cols(total_frames: u64, fft_size: usize) -> usize {
    let total_len = total_frames as usize;
    if total_len >= fft_size {
        (total_len - fft_size) / STREAM_HOP_SIZE + 1
    } else {
        0
    }
}

/// After a streaming MP3/OGG background decode finishes, `real_total` is the
/// exact decoded per-channel frame count. Until then the file's duration and
/// spectrogram width were driven by a bitrate *estimate* (see loader.rs), so the
/// timeline length, scrubbing map, and spectrogram width could be wrong (audit
/// lows #8/#12). Reconcile the cached values to the truth and repaint. No-op
/// when the estimate already matched.
fn reconcile_streaming_length(
    state: &AppState,
    expected_id: u64,
    real_total: u64,
    sample_rate: u32,
) {
    let Some(file_index) = state.file_idx_for_id(expected_id) else {
        return;
    };
    // FFT size the spectrogram was built with (recover from the store so the
    // width formula matches the setup path's).
    let Some(fft_size) = crate::canvas::spectral_store::fft_size(file_index) else {
        return;
    };
    let real_cols = streaming_total_cols(real_total, fft_size);
    let real_duration = real_total as f64 / sample_rate.max(1) as f64;

    let changed = state.library.files().with_untracked(|files| {
        files.get(file_index).is_some_and(|f| {
            f.spectrogram.total_columns != real_cols
                || (f.audio.duration_secs - real_duration).abs() > 1e-3
        })
    });
    if !changed {
        return;
    }

    // Grow the spectral store if the true length exceeds the estimate (grows
    // only; an over-estimate just leaves unused trailing column slots).
    crate::canvas::spectral_store::ensure_capacity(file_index, real_cols);
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(file_index) {
            f.spectrogram.total_columns = real_cols;
            f.audio.duration_secs = real_duration;
        }
    });
    state
        .viewmode
        .tile_ready_signal()
        .update(|n| *n = n.wrapping_add(1));
    log::info!(
        "Reconciled streaming length (file {}): {} cols, {:.3}s (was bitrate-estimated)",
        file_index,
        real_cols,
        real_duration,
    );
}

pub(super) fn push_streaming_file(state: AppState, f: NewStreamingFile) -> usize {
    let NewStreamingFile {
        name,
        audio,
        spectrogram,
        preview,
        cached_peak_db,
        wav_markers,
        handle,
        load_id,
        total_cols,
        fft_size,
        silence_check,
        display_dc,
    } = f;
    let id = crate::state::next_file_id();
    let opened_time_expansion = audio.metadata.time_expansion;
    let mut new_file = LoadedFile {
        id,
        name,
        audio,
        spectrogram,
        preview: Some(preview),
        overview_image: None,
        site_metadata: None,
        heterodyne_hint: None,
        species_range: None,
        xc_hashes: None,
        is_demo: false,
        is_recording: false,
        is_live_listen: false,
        settings: FileSettings::default(),
        add_order: 0,
        last_modified_ms: None,
        origin_clip: None,
        identity: None,
        file_handle: Some(handle),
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
    };
    // A local file's GUANO can name the species.
    new_file.species_range = crate::species_check::file_finding(&new_file);
    let file_index;
    {
        let mut idx = 0;
        state.library.files().update(|files| {
            idx = files.len();
            new_file.add_order = idx;
            files.push(new_file);
        });
        // A denoised copy (or its original) opens on its partner's view.
        state.adopt_shared_settings(idx);
        // Set current_index OUTSIDE the files().update() closure — they are
        // siblings in the `library` store; an inner set can't acquire the write
        // guard (files() holds it) and silently no-ops in reactive_stores.
        state.library.current_index().set(Some(idx));
        file_index = idx;
    }
    crate::canvas::display_dc::seed_mono(id, display_dc);

    crate::audio::peak::start_full_peak_scan(state, file_index);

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

    crate::canvas::spectral_store::init(file_index, total_cols, fft_size);
    file_index
}

/// The (start_sample, sample_count) window to prefetch for the initial viewport.
pub(crate) fn prefetch_window(state: AppState, sample_rate: u32, fft_size: usize) -> (u64, usize) {
    const HOP_SIZE: usize = 512; // baseline LOD hop (matches each decoder's local)
    let scroll = state.view.scroll_offset().get_untracked();
    let zoom = state.view.zoom_level().get_untracked();
    let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
    let time_res = HOP_SIZE as f64 / sample_rate as f64;
    let visible_time = if zoom > 0.0 {
        canvas_w / zoom * time_res
    } else {
        1.0
    };
    let start_sample = (scroll / time_res * HOP_SIZE as f64) as u64;
    let visible_samples = (visible_time * sample_rate as f64) as usize;
    (start_sample, visible_samples + fft_size)
}

/// Schedule the initial visible tiles, bump the tile-ready signal, and spawn the
/// background overview build. Call after the per-decoder prefetch.
pub(super) fn finish_streaming_file(
    state: AppState,
    file_index: usize,
    name: &str,
    total_cols: usize,
) {
    crate::canvas::tile_cache::schedule_visible_tiles_from_store(state, file_index, total_cols);
    state
        .viewmode
        .tile_ready_signal()
        .update(|n| *n = n.wrapping_add(1));
    wasm_bindgen_futures::spawn_local(build_streaming_overview(
        state,
        file_index,
        name.to_string(),
    ));
}

/// Attempt to open a large WAV file using the streaming path.
/// Returns Ok(()) if successful, Err if the file is not suitable for streaming
/// (not WAV, decoded size below threshold, unsupported format).
pub(super) async fn try_streaming_wav(
    file: &File,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    try_streaming_wav_handle(
        FileHandle::WebFile(file.clone()),
        file.size() as u64,
        name,
        state,
        force_streaming,
        load_id,
    )
    .await
}

/// [`try_streaming_wav`] for a file of `file_size` bytes behind any handle: a
/// file the browser gave, or a path on disk that Tauri reads.
pub(super) async fn try_streaming_wav_handle(
    handle: FileHandle,
    file_size: u64,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    // Read first 64KB for header parsing
    let header_size = 65536u64.min(file_size);
    let header_bytes = handle.read_range(0, header_size).await?;

    if header_bytes.len() < 12 {
        return Err("Header too small".into());
    }
    let magic = &header_bytes[0..4];
    if magic != b"RIFF" && magic != b"RF64" {
        return Err("Not a RIFF/RF64 file".into());
    }

    let header = parse_wav_header_with_file_size(&header_bytes, Some(file_size))?;
    // Streaming reads one contiguous run of samples. Files with several data
    // chunks or a wave list are rare and small: load them in memory.
    if header.segments.len() > 1 || header.details.wave_list {
        return Err("audio is split across chunks; loading in memory".into());
    }

    // Check if decoded size warrants streaming
    let decoded_bytes = header.total_frames * header.channels as u64 * 4; // f32 per sample
    should_stream_from_decoded_size(decoded_bytes, force_streaming)?;

    log::info!(
        "Streaming WAV: {} — {} frames, {} ch, {} Hz, {:.1}s, decoded {:.0} MB",
        name,
        header.total_frames,
        header.channels,
        header.sample_rate,
        header.total_frames as f64 / header.sample_rate as f64,
        decoded_bytes as f64 / 1_048_576.0,
    );

    if force_streaming && decoded_bytes < STREAMING_DECODED_THRESHOLD {
        state.show_info_toast(format!(
            "Streaming file to keep total open files under control ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    } else {
        state.show_info_toast(format!(
            "Streaming large file ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    }

    // Decode first 30s for head samples
    use crate::audio::source::DEFAULT_ANALYSIS_WINDOW_SECS;
    let head_frames = ((DEFAULT_ANALYSIS_WINDOW_SECS * header.sample_rate as f64) as u64)
        .min(header.total_frames);
    let bytes_per_frame = header.block_align as u64;
    let head_byte_len = head_frames * bytes_per_frame;
    let head_byte_start = header.data_offset;

    let head_pcm_bytes = handle.read_range(head_byte_start, head_byte_len).await?;

    // Decode PCM to f32
    let head_interleaved = crate::audio::wav::decode_pcm(&head_pcm_bytes, header.encoding);

    let channels = header.channels as usize;
    let (head_mono, head_raw) = if channels == 1 {
        (head_interleaved, None)
    } else {
        let mono: Vec<f32> = head_interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect();
        (mono, Some(head_interleaved))
    };

    // GUANO and Wildlife Acoustics metadata are often after the data chunk,
    // past the header bytes read so far: read the file's tail for them.
    let mut guano = header.guano.clone();
    let mut details = header.details.clone();
    if guano.is_none() || details.wamd.is_none() {
        let data_end = header.data_offset + header.data_size;
        if data_end < file_size {
            // Read up to 64KB from after the data chunk
            let tail_len = (file_size - data_end).min(65536);
            if let Ok(tail_bytes) = handle.read_range(data_end, tail_len).await {
                if guano.is_none() {
                    guano = scan_tail_for_guano(&tail_bytes, header.data_size);
                }
                if details.wamd.is_none() {
                    details.wamd =
                        crate::audio::wamd::parse_wamd_after_data(&tail_bytes, header.data_size);
                }
            }
        }
    }

    // A file stored time-expanded is read at its true rate: same bytes, a different
    // rate, so the correction is the header's rate times the factor. Correcting the
    // header before the source is built gives the source, the duration and every
    // seek the same rate. The head samples are already decoded, so they cover less
    // time than the 30 seconds asked for above, which costs only overview detail.
    let mut header = header;
    let time_expansion = crate::types::declared_time_expansion(
        crate::types::AudioFormat::Wav,
        guano.as_ref(),
        details.wamd.as_ref(),
    )
    .and_then(|factor| {
        let corrected = (header.sample_rate as f64 * factor).round();
        (1.0..=crate::types::MAX_CORRECTED_SAMPLE_RATE)
            .contains(&corrected)
            .then_some((factor, corrected as u32))
    });
    let time_expansion = time_expansion.map(|(factor, corrected)| {
        log::info!("{name}: time expansion {factor}x applied, true rate {corrected} Hz",);
        let stored_rate = header.sample_rate;
        header.sample_rate = corrected;
        crate::types::TimeExpansion {
            factor,
            stored_rate,
            origin: crate::types::TimeExpansionOrigin::File,
        }
    });

    // Create StreamingWavSource
    let source = Arc::new(StreamingWavSource::new(
        handle.clone(),
        &header,
        head_mono.clone(),
        head_raw,
    ));

    let sample_rate = header.sample_rate;
    let total_frames = header.total_frames;
    let duration_secs = total_frames as f64 / sample_rate as f64;

    // For backward compat: audio.samples = head_mono
    let samples = Arc::new(head_mono);

    let audio = AudioData {
        samples,
        source,
        sample_rate,
        channels: header.channels as u32,
        duration_secs,
        metadata: crate::types::FileMetadata {
            file_size: file_size as usize,
            format: crate::types::AudioFormat::Wav,
            bits_per_sample: header.bits_per_sample,
            is_float: header.is_float,
            guano,
            data_offset: Some(header.data_offset),
            data_size: Some(header.data_size),
            zc_data: None,
            time_expansion,
            wav: Some(details),
        },
    };

    // Compute preview from head samples (fast)
    let display_dc = crate::canvas::display_dc::head_offset(&audio);
    let preview = compute_preview(&audio, 256, 128, display_dc);

    // Check for silence/quiet in head
    let (silence_check, cached_peak_db) = {
        use crate::audio::source::ChannelView;
        let scan = audio.source.read_region(
            ChannelView::MonoMix,
            0,
            audio
                .source
                .total_samples()
                .min((DEFAULT_ANALYSIS_WINDOW_SECS * sample_rate as f64) as u64)
                as usize,
        );
        let peak = scan.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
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

    // Build placeholder spectrogram metadata (tiles computed on demand)
    const HOP_SIZE: usize = 512;
    let fft_size: usize = state
        .spect
        .fft_mode()
        .get_untracked()
        .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);
    let total_len = total_frames as usize;
    let total_cols = if total_len >= fft_size {
        (total_len - fft_size) / HOP_SIZE + 1
    } else {
        0
    };

    let spectrogram = SpectrogramData {
        columns: Arc::new(Vec::new()),
        total_columns: total_cols,
        freq_resolution: sample_rate as f64 / fft_size as f64,
        time_resolution: HOP_SIZE as f64 / sample_rate as f64,
        max_freq: sample_rate as f64 / 2.0,
        sample_rate,
    };

    let wav_markers = header.wav_markers.clone();
    let file_index = push_streaming_file(
        state,
        NewStreamingFile {
            name: name.to_string(),
            audio,
            spectrogram,
            preview,
            cached_peak_db,
            wav_markers,
            handle,
            load_id,
            total_cols,
            fft_size,
            silence_check,
            display_dc,
        },
    );

    // WAV is random-access: prefetch the initial viewport via the file's source.
    let (start_sample, count) = prefetch_window(state, sample_rate, fft_size);
    let audio_ref = state
        .library
        .files()
        .get_untracked()
        .get(file_index)
        .cloned();
    if let Some(f) = audio_ref {
        if let Some(streaming) = f.audio.source.as_any().downcast_ref::<StreamingWavSource>() {
            streaming.prefetch_region(start_sample, count).await;
        }
    }
    finish_streaming_file(state, file_index, name, total_cols);

    Ok(())
}

/// Attempt to open a large FLAC file using the streaming path.
/// Returns Ok(()) if successful, Err if the file is not suitable for streaming.
pub(super) async fn try_streaming_flac(
    file: &File,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    try_streaming_flac_handle(
        FileHandle::WebFile(file.clone()),
        file.size() as u64,
        name,
        state,
        force_streaming,
        load_id,
    )
    .await
}

/// [`try_streaming_flac`] for a file of `file_size` bytes behind any handle: a
/// file the browser gave, or a path on disk that Tauri reads.
pub(super) async fn try_streaming_flac_handle(
    handle: FileHandle,
    file_size: u64,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    // Read first 64KB for header parsing
    let header_size = 65536u64.min(file_size);
    let header_bytes = handle.read_range(0, header_size).await?;

    if header_bytes.len() < 42 {
        return Err("Header too small".into());
    }
    if &header_bytes[0..4] != b"fLaC" {
        return Err("Not a FLAC file".into());
    }

    let header = parse_flac_header(&header_bytes)?;

    // Check if decoded size warrants streaming
    let decoded_bytes = header.total_frames * header.channels as u64 * 4; // f32 per sample
    should_stream_from_decoded_size(decoded_bytes, force_streaming)?;

    log::info!(
        "Streaming FLAC: {} — {} frames, {} ch, {} Hz, {:.1}s, decoded {:.0} MB",
        name,
        header.total_frames,
        header.channels,
        header.sample_rate,
        header.total_frames as f64 / header.sample_rate as f64,
        decoded_bytes as f64 / 1_048_576.0,
    );

    if force_streaming && decoded_bytes < STREAMING_DECODED_THRESHOLD {
        state.show_info_toast(format!(
            "Streaming FLAC to keep total open files under control ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    } else {
        state.show_info_toast(format!(
            "Streaming large FLAC ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    }

    // Decode first 30s by reading a generous initial chunk.
    // Estimate: at 1411 kbps (CD quality) FLAC compresses ~50-70%, so 30s ≈ ~3 MB.
    // At 384 kHz 24-bit stereo, 30s uncompressed ≈ 66 MB, compressed ≈ ~40 MB.
    // Read 48 MB to be safe for high sample-rate files.
    use crate::audio::source::DEFAULT_ANALYSIS_WINDOW_SECS;
    let head_target_frames = ((DEFAULT_ANALYSIS_WINDOW_SECS * header.sample_rate as f64) as u64)
        .min(header.total_frames);
    let initial_read_size = (48 * 1024 * 1024u64).min(file_size);
    let initial_bytes = handle.read_range(0, initial_read_size).await?;

    // Decode using FlacReader (which parses the STREAMINFO from the beginning)
    let cursor = std::io::Cursor::new(&initial_bytes[..]);
    let mut reader =
        claxon::FlacReader::new(cursor).map_err(|e| format!("FLAC reader error: {}", e))?;

    let channels = header.channels as usize;
    let max_val = (1u32 << (header.bits_per_sample - 1)) as f32;
    let mut head_interleaved: Vec<f32> = Vec::new();
    let mut head_frame_count: u64 = 0;
    let mut frames_since_yield: u64 = 0;

    {
        let mut blocks = reader.blocks();
        let mut block_buf = Vec::new();
        loop {
            match blocks.read_next_or_eof(block_buf) {
                Ok(Some(block)) => {
                    let n_frames = block.duration() as usize;
                    for frame_idx in 0..n_frames {
                        for ch in 0..channels {
                            let sample = block.sample(ch as u32, frame_idx as u32);
                            head_interleaved.push(sample as f32 / max_val);
                        }
                    }
                    head_frame_count += n_frames as u64;
                    frames_since_yield += n_frames as u64;
                    block_buf = block.into_buffer();

                    if frames_since_yield >= 65_536 {
                        frames_since_yield = 0;
                        crate::canvas::tile_cache::yield_to_browser().await;
                    }

                    if head_frame_count >= head_target_frames {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    if head_frame_count == 0 {
                        return Err(format!("FLAC decode error: {}", e));
                    }
                    // Partial decode — we have some head samples, proceed
                    break;
                }
            }
        }
    }

    if head_frame_count == 0 {
        return Err("No FLAC frames decoded".into());
    }

    // Truncate to exact head target
    let actual_head_frames = head_frame_count.min(head_target_frames) as usize;
    head_interleaved.truncate(actual_head_frames * channels);

    let (head_mono, head_raw) = if channels == 1 {
        (head_interleaved, None)
    } else {
        let mono: Vec<f32> = head_interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect();
        (mono, Some(head_interleaved))
    };

    // Estimate byte cursor position after head decode.
    // We can't get the exact position from claxon, so estimate from compression ratio.
    // Use the ratio of frames decoded vs total, applied to file size.
    let ratio = head_frame_count as f64 / header.total_frames.max(1) as f64;
    let estimated_byte_cursor = ((file_size as f64 * ratio) as u64)
        .max(header.first_frame_offset)
        .min(file_size);

    // Create StreamingFlacSource
    let source = Arc::new(StreamingFlacSource::new(
        handle.clone(),
        &header,
        head_mono.clone(),
        head_raw,
        estimated_byte_cursor,
        head_frame_count,
    ));

    let sample_rate = header.sample_rate;
    let total_frames = header.total_frames;
    let duration_secs = total_frames as f64 / sample_rate as f64;

    let samples = Arc::new(head_mono);

    let audio = AudioData {
        samples,
        source: source.clone(),
        sample_rate,
        channels: header.channels as u32,
        duration_secs,
        metadata: crate::types::FileMetadata {
            file_size: file_size as usize,
            format: crate::types::AudioFormat::Flac,
            bits_per_sample: header.bits_per_sample,
            is_float: false,
            guano: None,
            data_offset: Some(header.first_frame_offset),
            data_size: Some(file_size.saturating_sub(header.first_frame_offset)),
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    };

    // Compute preview from head samples
    let display_dc = crate::canvas::display_dc::head_offset(&audio);
    let preview = compute_preview(&audio, 256, 128, display_dc);

    // Check for silence/quiet in head
    let (silence_check, cached_peak_db) = {
        use crate::audio::source::ChannelView;
        let scan = audio.source.read_region(
            ChannelView::MonoMix,
            0,
            audio
                .source
                .total_samples()
                .min((DEFAULT_ANALYSIS_WINDOW_SECS * sample_rate as f64) as u64)
                as usize,
        );
        let peak = scan.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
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

    // Build placeholder spectrogram metadata
    const HOP_SIZE: usize = 512;
    let fft_size: usize = state
        .spect
        .fft_mode()
        .get_untracked()
        .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);
    let total_len = total_frames as usize;
    let total_cols = if total_len >= fft_size {
        (total_len - fft_size) / HOP_SIZE + 1
    } else {
        0
    };

    let spectrogram = SpectrogramData {
        columns: Arc::new(Vec::new()),
        total_columns: total_cols,
        freq_resolution: sample_rate as f64 / fft_size as f64,
        time_resolution: HOP_SIZE as f64 / sample_rate as f64,
        max_freq: sample_rate as f64 / 2.0,
        sample_rate,
    };

    let file_index = push_streaming_file(
        state,
        NewStreamingFile {
            name: name.to_string(),
            audio,
            spectrogram,
            preview,
            cached_peak_db,
            wav_markers: Vec::new(),
            handle: handle.clone(),
            load_id,
            total_cols,
            fft_size,
            silence_check,
            display_dc,
        },
    );

    let (start_sample, count) = prefetch_window(state, sample_rate, fft_size);
    source.prefetch_region(start_sample, count).await;
    finish_streaming_file(state, file_index, name, total_cols);

    // Background progressive decode of the remaining chunks.
    wasm_bindgen_futures::spawn_local(background_flac_decode(
        state,
        file_index,
        name.to_string(),
        source.clone(),
    ));

    Ok(())
}

/// Progressively decode the rest of a streaming FLAC file in the background.
async fn background_flac_decode(
    state: AppState,
    file_index: usize,
    expected_name: String,
    source: Arc<StreamingFlacSource>,
) {
    // Pin to the file's stable id: duplicate filenames are common in bat
    // datasets and the index shifts if another file is closed mid-decode, so a
    // name/index check could bind to the wrong file. Decoding writes into the
    // shared `source` Arc, so we only need a liveness check here.
    let Some(expected_id) = state
        .library
        .files()
        .get_untracked()
        .get(file_index)
        .map(|f| f.id)
    else {
        return;
    };

    // Initial delay — let the UI settle
    sleep_ms(200).await;

    while !source.is_fully_decoded() {
        // Still loaded?
        if state.file_idx_for_id(expected_id).is_none() {
            return;
        }

        // Defer while playing or loading
        let is_busy = state.playback.is_playing().get_untracked()
            || state.library.loading().with_untracked(|v| !v.is_empty());
        if is_busy {
            sleep_ms(500).await;
            continue;
        }

        // Decode one window worth of frames
        let cursor = source.decode_frame_cursor_value();
        source.prefetch_region(cursor, 262_144).await;

        // Yield to browser
        sleep_ms(20).await;
    }

    log::info!("Background FLAC decode complete for {}", expected_name);
}

/// Attempt to open a large MP3 file using the streaming path.
/// Returns Ok(()) if successful, Err if the file is not suitable for streaming.
pub(super) async fn try_streaming_mp3(
    file: &File,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    try_streaming_mp3_handle(
        FileHandle::WebFile(file.clone()),
        file.size() as u64,
        name,
        state,
        force_streaming,
        load_id,
    )
    .await
}

/// [`try_streaming_mp3`] for a file of `file_size` bytes behind any handle: a
/// file the browser gave, or a path on disk that Tauri reads.
pub(super) async fn try_streaming_mp3_handle(
    handle: FileHandle,
    file_size: u64,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    // Read first 64KB for initial detection
    let initial_size = 65536u64.min(file_size);
    let initial_bytes = handle.read_range(0, initial_size).await?;

    if !is_mp3(&initial_bytes) {
        return Err("Not an MP3 file".into());
    }

    // MP3 files can have large ID3v2 tags (artwork, etc.) that push the first
    // audio frame far into the file.  Read enough to cover the tag + some audio.
    let id3_size = id3v2_tag_size(&initial_bytes);
    let header_size = (id3_size + 65536).min(file_size);
    let header_bytes = if header_size > initial_size {
        handle.read_range(0, header_size).await?
    } else {
        initial_bytes
    };

    let header = parse_mp3_header(&header_bytes, file_size)?;

    // Check if decoded size warrants streaming
    let decoded_bytes = header.estimated_total_frames * header.channels as u64 * 4;
    should_stream_from_decoded_size(decoded_bytes, force_streaming)?;

    log::info!(
        "Streaming MP3: {} — ~{} frames, {} ch, {} Hz, ~{:.1}s, decoded ~{:.0} MB",
        name,
        header.estimated_total_frames,
        header.channels,
        header.sample_rate,
        header.estimated_total_frames as f64 / header.sample_rate as f64,
        decoded_bytes as f64 / 1_048_576.0,
    );

    if force_streaming && decoded_bytes < STREAMING_DECODED_THRESHOLD {
        state.show_info_toast(format!(
            "Streaming MP3 to keep total open files under control ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    } else {
        state.show_info_toast(format!(
            "Streaming large MP3 ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    }

    // Decode first 30s by reading a generous initial chunk.
    // MP3 at 320 kbps: 30s ≈ 1.2 MB. At lower bitrates even less.
    // Read 48 MB to be safe for any bitrate.
    use crate::audio::source::DEFAULT_ANALYSIS_WINDOW_SECS;
    let head_target_frames = ((DEFAULT_ANALYSIS_WINDOW_SECS * header.sample_rate as f64) as u64)
        .min(header.estimated_total_frames);
    let initial_read_size = (48 * 1024 * 1024u64).min(file_size);
    let initial_bytes = handle.read_range(0, initial_read_size).await?;

    // Decode head using symphonia
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error as SymphoniaError;
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let cursor = std::io::Cursor::new(initial_bytes);
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());

    let mut hint = Hint::new();
    hint.with_extension("mp3");

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("MP3 probe error: {e}"))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or("No audio track found in MP3")?;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or("MP3 missing audio codec parameters")?;

    let sample_rate = audio_params.sample_rate.ok_or("MP3 missing sample rate")?;
    let channels = audio_params
        .channels
        .as_ref()
        .ok_or("MP3 missing channel info")?
        .count();
    let track_id = track.id;

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(audio_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("MP3 decoder error: {e}"))?;

    let mut head_interleaved: Vec<f32> = Vec::new();
    let mut head_frame_count: u64 = 0;
    let mut frames_since_yield: u64 = 0;
    let mut scratch: Vec<f32> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };

        if packet.track_id != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                decoded.copy_to_vec_interleaved(&mut scratch);
                let n_frames = scratch.len() / channels;
                head_interleaved.extend_from_slice(&scratch);
                head_frame_count += n_frames as u64;
                frames_since_yield += n_frames as u64;

                // Yield periodically so the browser stays responsive during head decode
                if frames_since_yield >= 65_536 {
                    frames_since_yield = 0;
                    crate::canvas::tile_cache::yield_to_browser().await;
                }

                if head_frame_count >= head_target_frames {
                    break;
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }

    if head_frame_count == 0 {
        return Err("No MP3 frames decoded".into());
    }

    // Truncate to exact head target
    let actual_head_frames = head_frame_count.min(head_target_frames) as usize;
    head_interleaved.truncate(actual_head_frames * channels);

    let (head_mono, head_raw) = if channels == 1 {
        (head_interleaved, None)
    } else {
        let mono: Vec<f32> = head_interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect();
        (mono, Some(head_interleaved))
    };

    // Estimate byte cursor position after head decode
    let ratio = head_frame_count as f64 / header.estimated_total_frames.max(1) as f64;
    let estimated_byte_cursor = ((file_size as f64 * ratio) as u64).min(file_size);

    // Create StreamingMp3Source
    let source = Arc::new(StreamingMp3Source::new(
        handle.clone(),
        &header,
        head_mono.clone(),
        head_raw,
        file_size,
        estimated_byte_cursor,
        head_frame_count,
    ));

    let total_frames = header.estimated_total_frames;
    let duration_secs = total_frames as f64 / sample_rate as f64;

    let samples = Arc::new(head_mono);

    let audio = AudioData {
        samples,
        source: source.clone(),
        sample_rate,
        channels: channels as u32,
        duration_secs,
        metadata: crate::types::FileMetadata {
            file_size: file_size as usize,
            format: crate::types::AudioFormat::Mp3,
            bits_per_sample: crate::types::FileMetadata::LOSSY_BITS,
            is_float: false,
            guano: None,
            data_offset: Some(header.data_offset),
            data_size: Some(file_size.saturating_sub(header.data_offset)),
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    };

    // Compute preview from head samples
    let display_dc = crate::canvas::display_dc::head_offset(&audio);
    let preview = compute_preview(&audio, 256, 128, display_dc);

    // Check for silence/quiet in head
    let (silence_check, cached_peak_db) = {
        use crate::audio::source::ChannelView;
        let scan = audio.source.read_region(
            ChannelView::MonoMix,
            0,
            audio
                .source
                .total_samples()
                .min((DEFAULT_ANALYSIS_WINDOW_SECS * sample_rate as f64) as u64)
                as usize,
        );
        let peak = scan.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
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

    // Build placeholder spectrogram metadata
    const HOP_SIZE: usize = 512;
    let fft_size: usize = state
        .spect
        .fft_mode()
        .get_untracked()
        .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);
    let total_len = total_frames as usize;
    let total_cols = if total_len >= fft_size {
        (total_len - fft_size) / HOP_SIZE + 1
    } else {
        0
    };

    let spectrogram = SpectrogramData {
        columns: Arc::new(Vec::new()),
        total_columns: total_cols,
        freq_resolution: sample_rate as f64 / fft_size as f64,
        time_resolution: HOP_SIZE as f64 / sample_rate as f64,
        max_freq: sample_rate as f64 / 2.0,
        sample_rate,
    };

    let file_index = push_streaming_file(
        state,
        NewStreamingFile {
            name: name.to_string(),
            audio,
            spectrogram,
            preview,
            cached_peak_db,
            wav_markers: Vec::new(),
            handle: handle.clone(),
            load_id,
            total_cols,
            fft_size,
            silence_check,
            display_dc,
        },
    );

    let (start_sample, count) = prefetch_window(state, sample_rate, fft_size);
    source.prefetch_region(start_sample, count).await;
    finish_streaming_file(state, file_index, name, total_cols);

    // Background progressive decode of the remaining chunks.
    wasm_bindgen_futures::spawn_local(background_mp3_decode(
        state,
        file_index,
        name.to_string(),
        source.clone(),
    ));

    Ok(())
}

/// Progressively decode the rest of a streaming MP3 file in the background.
async fn background_mp3_decode(
    state: AppState,
    file_index: usize,
    expected_name: String,
    source: Arc<StreamingMp3Source>,
) {
    use crate::canvas::tile_cache::{self, TILE_COLS};

    // Pin to the file's stable id; this decode schedules tiles by index, so
    // re-resolve the index from the id each hop (duplicate names / index shift
    // would otherwise schedule tiles against the wrong file).
    let Some(expected_id) = state
        .library
        .files()
        .get_untracked()
        .get(file_index)
        .map(|f| f.id)
    else {
        return;
    };

    // Initial delay — let the UI settle
    sleep_ms(200).await;

    let hop_size = 512usize;
    let tile_samples = TILE_COLS * hop_size;
    let mut last_tile_scheduled: Option<usize> = None;

    while !source.is_fully_decoded() {
        // Re-resolve our index by id (used below for tile scheduling).
        let Some(file_index) = state.file_idx_for_id(expected_id) else {
            return;
        };

        // Defer while playing or loading
        let is_busy = state.playback.is_playing().get_untracked()
            || state.library.loading().with_untracked(|v| !v.is_empty());
        if is_busy {
            sleep_ms(500).await;
            continue;
        }

        // Decode one window worth of frames
        let cursor_before = source.decode_frame_cursor_value();
        source.prefetch_region(cursor_before, 262_144).await;
        let cursor_after = source.decode_frame_cursor_value();

        // Schedule tiles left-to-right for newly decoded regions
        if cursor_after > cursor_before && tile_samples > 0 {
            let first_tile = cursor_before as usize / tile_samples;
            let last_tile = cursor_after as usize / tile_samples;
            let start = last_tile_scheduled.map(|t| t + 1).unwrap_or(first_tile);
            for t in start..=last_tile {
                tile_cache::schedule_tile_on_demand(state, file_index, t);
            }
            last_tile_scheduled = Some(last_tile);
            state
                .viewmode
                .tile_ready_signal()
                .update(|n| *n = n.wrapping_add(1));
        }

        // Yield to browser
        sleep_ms(20).await;
    }

    log::info!("Background MP3 decode complete for {}", expected_name);

    // Length was a bitrate estimate until decode reached EOF — reconcile the
    // cached duration + spectrogram width to the true frame count (lows #8/#12).
    use crate::audio::source::AudioSource;
    reconcile_streaming_length(
        &state,
        expected_id,
        source.total_samples(),
        source.sample_rate(),
    );
}

/// Attempt to open a large OGG file using the streaming path.
/// Returns Ok(()) if successful, Err if the file is not suitable for streaming.
pub(super) async fn try_streaming_ogg(
    file: &File,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    try_streaming_ogg_handle(
        FileHandle::WebFile(file.clone()),
        file.size() as u64,
        name,
        state,
        force_streaming,
        load_id,
    )
    .await
}

/// [`try_streaming_ogg`] for a file of `file_size` bytes behind any handle: a
/// file the browser gave, or a path on disk that Tauri reads.
pub(super) async fn try_streaming_ogg_handle(
    handle: FileHandle,
    file_size: u64,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    // Read first 64KB for header probing
    let header_size = 65536u64.min(file_size);
    let header_bytes = handle.read_range(0, header_size).await?;

    if !is_ogg(&header_bytes) {
        return Err("Not an OGG file".into());
    }

    let mut header = parse_ogg_header(&header_bytes, file_size)?;

    // The start of the file does not say how long it is, and the estimate
    // assumes 160 kbps: a 2-hour file at 12 kbps counted as 9 minutes and
    // was decoded into memory. The last page gives the real frame count.
    let tail_len = 65536u64.min(file_size);
    if let Ok(tail) = handle.read_range(file_size - tail_len, tail_len).await {
        if let Some(frames) = crate::audio::loader::ogg_last_granule(&tail) {
            header.estimated_total_frames = frames;
        }
    }

    // Check if decoded size warrants streaming
    let decoded_bytes = header.estimated_total_frames * header.channels as u64 * 4;
    should_stream_from_decoded_size(decoded_bytes, force_streaming)?;

    log::info!(
        "Streaming OGG: {} — ~{} frames, {} ch, {} Hz, ~{:.1}s, decoded ~{:.0} MB",
        name,
        header.estimated_total_frames,
        header.channels,
        header.sample_rate,
        header.estimated_total_frames as f64 / header.sample_rate as f64,
        decoded_bytes as f64 / 1_048_576.0,
    );

    if force_streaming && decoded_bytes < STREAMING_DECODED_THRESHOLD {
        state.show_info_toast(format!(
            "Streaming OGG to keep total open files under control ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    } else {
        state.show_info_toast(format!(
            "Streaming large OGG ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    }

    // Decode first 30s by reading a generous initial chunk.
    // Vorbis at ~192 kbps: 30s ≈ 720 KB. Read 48 MB to be safe.
    use crate::audio::source::DEFAULT_ANALYSIS_WINDOW_SECS;
    let head_target_frames = ((DEFAULT_ANALYSIS_WINDOW_SECS * header.sample_rate as f64) as u64)
        .min(header.estimated_total_frames);
    let initial_read_size = (48 * 1024 * 1024u64).min(file_size);
    let initial_bytes = handle.read_range(0, initial_read_size).await?;

    // Decode head using symphonia
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error as SymphoniaError;
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let cursor = std::io::Cursor::new(initial_bytes);
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());

    let mut hint = Hint::new();
    hint.with_extension("ogg");

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("OGG probe error: {e}"))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or("No audio track found in OGG")?;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or("OGG missing audio codec parameters")?;

    let sample_rate = audio_params.sample_rate.ok_or("OGG missing sample rate")?;
    let channels = audio_params
        .channels
        .as_ref()
        .ok_or("OGG missing channel info")?
        .count();
    let track_id = track.id;

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(audio_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("OGG decoder error: {e}"))?;

    let mut head_interleaved: Vec<f32> = Vec::new();
    let mut head_frame_count: u64 = 0;
    let mut frames_since_yield: u64 = 0;
    let mut scratch: Vec<f32> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };

        if packet.track_id != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                decoded.copy_to_vec_interleaved(&mut scratch);
                let n_frames = scratch.len() / channels;
                head_interleaved.extend_from_slice(&scratch);
                head_frame_count += n_frames as u64;
                frames_since_yield += n_frames as u64;

                if frames_since_yield >= 65_536 {
                    frames_since_yield = 0;
                    crate::canvas::tile_cache::yield_to_browser().await;
                }

                if head_frame_count >= head_target_frames {
                    break;
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }

    if head_frame_count == 0 {
        return Err("No OGG frames decoded".into());
    }

    // Truncate to exact head target
    let actual_head_frames = head_frame_count.min(head_target_frames) as usize;
    head_interleaved.truncate(actual_head_frames * channels);

    let (head_mono, head_raw) = if channels == 1 {
        (head_interleaved, None)
    } else {
        let mono: Vec<f32> = head_interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect();
        (mono, Some(head_interleaved))
    };

    // Estimate byte cursor position after head decode
    let ratio = head_frame_count as f64 / header.estimated_total_frames.max(1) as f64;
    let estimated_byte_cursor = ((file_size as f64 * ratio) as u64).min(file_size);

    // Create StreamingOggSource
    let source = Arc::new(StreamingOggSource::new(
        handle.clone(),
        &header,
        head_mono.clone(),
        head_raw,
        file_size,
        estimated_byte_cursor,
        head_frame_count,
    ));

    let total_frames = header.estimated_total_frames;
    let duration_secs = total_frames as f64 / sample_rate as f64;

    let samples = Arc::new(head_mono);

    let audio = AudioData {
        samples,
        source: source.clone(),
        sample_rate,
        channels: channels as u32,
        duration_secs,
        metadata: crate::types::FileMetadata {
            file_size: file_size as usize,
            format: crate::types::AudioFormat::Ogg,
            bits_per_sample: crate::types::FileMetadata::LOSSY_BITS,
            is_float: false,
            guano: None,
            data_offset: None,
            data_size: None,
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    };

    // Compute preview from head samples
    let display_dc = crate::canvas::display_dc::head_offset(&audio);
    let preview = compute_preview(&audio, 256, 128, display_dc);

    // Check for silence/quiet in head
    let (silence_check, cached_peak_db) = {
        use crate::audio::source::ChannelView;
        let scan = audio.source.read_region(
            ChannelView::MonoMix,
            0,
            audio
                .source
                .total_samples()
                .min((DEFAULT_ANALYSIS_WINDOW_SECS * sample_rate as f64) as u64)
                as usize,
        );
        let peak = scan.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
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

    // Build placeholder spectrogram metadata
    const HOP_SIZE: usize = 512;
    let fft_size: usize = state
        .spect
        .fft_mode()
        .get_untracked()
        .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);
    let total_len = total_frames as usize;
    let total_cols = if total_len >= fft_size {
        (total_len - fft_size) / HOP_SIZE + 1
    } else {
        0
    };

    let spectrogram = SpectrogramData {
        columns: Arc::new(Vec::new()),
        total_columns: total_cols,
        freq_resolution: sample_rate as f64 / fft_size as f64,
        time_resolution: HOP_SIZE as f64 / sample_rate as f64,
        max_freq: sample_rate as f64 / 2.0,
        sample_rate,
    };

    let file_index = push_streaming_file(
        state,
        NewStreamingFile {
            name: name.to_string(),
            audio,
            spectrogram,
            preview,
            cached_peak_db,
            wav_markers: Vec::new(),
            handle: handle.clone(),
            load_id,
            total_cols,
            fft_size,
            silence_check,
            display_dc,
        },
    );

    let (start_sample, count) = prefetch_window(state, sample_rate, fft_size);
    source.prefetch_region(start_sample, count).await;
    finish_streaming_file(state, file_index, name, total_cols);

    // Background progressive decode of the remaining chunks.
    wasm_bindgen_futures::spawn_local(background_ogg_decode(
        state,
        file_index,
        name.to_string(),
        source.clone(),
    ));

    Ok(())
}

async fn background_ogg_decode(
    state: AppState,
    file_index: usize,
    expected_name: String,
    source: Arc<StreamingOggSource>,
) {
    // Pin to the file's stable id (see background_flac_decode); decoding writes
    // into the shared `source` Arc, so a liveness check is all we need.
    let Some(expected_id) = state
        .library
        .files()
        .get_untracked()
        .get(file_index)
        .map(|f| f.id)
    else {
        return;
    };

    // Initial delay — let the UI settle
    sleep_ms(200).await;

    while !source.is_fully_decoded() {
        // Still loaded?
        if state.file_idx_for_id(expected_id).is_none() {
            return;
        }

        // Defer while playing or loading
        let is_busy = state.playback.is_playing().get_untracked()
            || state.library.loading().with_untracked(|v| !v.is_empty());
        if is_busy {
            sleep_ms(500).await;
            continue;
        }

        // Decode one window worth of frames
        let cursor = source.decode_frame_cursor_value();
        source.prefetch_region(cursor, 262_144).await;

        // Yield to browser
        sleep_ms(20).await;
    }

    log::info!("Background OGG decode complete for {}", expected_name);

    // Length was a bitrate estimate until decode reached EOF — reconcile the
    // cached duration + spectrogram width to the true frame count (lows #8/#12).
    use crate::audio::source::AudioSource;
    reconcile_streaming_length(
        &state,
        expected_id,
        source.total_samples(),
        source.sample_rate(),
    );
}

/// Build a high-res overview spectrogram image for a streaming file in the background.
///
/// Reads samples progressively from the streaming source with a large hop to produce
/// ~1024 FFT columns. Yields frequently and defers when the system is busy (playing
/// audio or computing main-view tiles).
pub(crate) async fn build_streaming_overview(
    state: AppState,
    file_index: usize,
    expected_name: String,
) {
    use crate::audio::source::ChannelView;
    use crate::canvas::colors::{dbfs_to_greyscale, magnitude_to_db};
    use crate::dsp::depth_range::max_display_range_db;
    use crate::dsp::spectrum_level::{auto_range_db, full_scale_db, noise_floor_dbfs_by};
    use crate::types::PreviewImage;

    // Pin to the file's stable id before any await: the index shifts if another
    // file is closed, and duplicate filenames (common in bat datasets) make a
    // name check ambiguous. Re-resolve the index from the id at each use.
    let Some(expected_id) = state
        .library
        .files()
        .get_untracked()
        .get(file_index)
        .map(|f| f.id)
    else {
        return;
    };

    // Initial delay — let the UI settle after loading
    sleep_ms(500).await;

    let Some(file_index) = state.file_idx_for_id(expected_id) else {
        return;
    };
    let file = match state
        .library
        .files()
        .get_untracked()
        .get(file_index)
        .cloned()
    {
        Some(f) => f,
        _ => return,
    };

    // Skip if an overview already exists (non-streaming path already built one)
    if file.overview_image.is_some() {
        return;
    }

    let source = &file.audio.source;
    let sample_rate = file.audio.sample_rate;
    let total_samples = source.total_samples() as usize;

    // The same offset the main view removes. Loaders record the mono mix's
    // offset with the file, so this reads nothing for them.
    let dc = crate::canvas::display_dc::offset(
        crate::canvas::display_dc::DcTarget::of(&file),
        source.as_ref(),
        ChannelView::MonoMix,
    )
    .await
    .unwrap_or(0.0);

    const FFT_SIZE: usize = 512;
    const TARGET_COLS: usize = 1024;
    const TARGET_HEIGHT: u32 = 256;
    const COLS_PER_BATCH: usize = 8;

    let hop = (total_samples / TARGET_COLS).max(FFT_SIZE);
    let n_cols = if total_samples >= FFT_SIZE {
        (total_samples - FFT_SIZE) / hop + 1
    } else {
        0
    };
    if n_cols == 0 {
        state.log_debug(
            "rec",
            format!(
                "overview skipped: n_cols=0 (total_samples={})",
                total_samples
            ),
        );
        return;
    }

    let out_w = (n_cols as u32).min(TARGET_COLS as u32);
    let freq_bins = FFT_SIZE / 2 + 1;
    let out_h = (freq_bins as u32).min(TARGET_HEIGHT);

    // Accumulate magnitudes column by column
    let mut all_mags: Vec<Vec<f32>> = Vec::with_capacity(n_cols);
    let mut global_max: f32 = 0.0;

    let is_streaming_source = crate::audio::streaming_source::is_streaming(source.as_ref());

    let mut col = 0;
    while col < n_cols {
        // Re-resolve our index by id (the file can be closed or shift mid-build).
        let Some(file_index) = state.file_idx_for_id(expected_id) else {
            return;
        };

        // Defer while playing, loading new files, or if this isn't the current file
        let is_busy = state.playback.is_playing().get_untracked()
            || state.library.loading().with_untracked(|v| !v.is_empty())
            || state.library.current_index().get_untracked() != Some(file_index);
        if is_busy {
            // Sleep 500ms and retry
            sleep_ms(500).await;
            continue;
        }

        // Process a batch of columns
        let batch_end = (col + COLS_PER_BATCH).min(n_cols);
        for c in col..batch_end {
            let sample_start = c * hop;
            let sample_end = (sample_start + FFT_SIZE).min(total_samples);
            let read_len = sample_end - sample_start;
            if read_len < FFT_SIZE {
                break;
            }

            // Prefetch for streaming source (WAV, FLAC, or MP3)
            if is_streaming_source {
                crate::audio::streaming_source::prefetch_streaming(
                    source.as_ref(),
                    sample_start as u64,
                    read_len,
                )
                .await;
            }

            let mut samples =
                source.read_region(ChannelView::MonoMix, sample_start as u64, read_len);
            crate::canvas::display_dc::subtract_dc(&mut samples, dc);
            let cols = crate::dsp::fft::compute_stft_columns(
                &samples,
                sample_rate,
                FFT_SIZE,
                FFT_SIZE,
                0,
                1,
            );
            if let Some(column) = cols.into_iter().next() {
                let col_max = column.magnitudes.iter().copied().fold(0.0f32, f32::max);
                if col_max > global_max {
                    global_max = col_max;
                }
                all_mags.push(column.magnitudes);
            }
        }

        col = batch_end;

        // Yield to browser between batches
        sleep_ms(20).await;
    }

    if all_mags.is_empty() || global_max <= 0.0 {
        state.log_debug(
            "rec",
            format!(
                "overview aborted: cols={}, global_max={:.4} (streaming source reads empty?)",
                all_mags.len(),
                global_max,
            ),
        );
        return;
    }

    // Build the overview image, mapped like the other previews and overviews:
    // dBFS, down to the Auto range for its own noise floor and the file's
    // bit depth.
    let src_w = all_mags.len();
    let src_h = all_mags[0].len();
    let full_scale = full_scale_db(FFT_SIZE);
    let noise_floor = noise_floor_dbfs_by(src_w, src_h, |c, b| {
        all_mags[c].get(b).copied().unwrap_or(0.0)
    });
    let meta = &file.audio.metadata;
    let range = auto_range_db(
        noise_floor,
        max_display_range_db(meta.bits_per_sample, meta.is_float),
    );
    let mut pixels = vec![0u8; (out_w * out_h * 4) as usize];

    for x in 0..out_w {
        let src_col = (x as usize * src_w) / out_w as usize;
        let mags = &all_mags[src_col.min(src_w - 1)];
        for y in 0..out_h {
            let src_bin = src_h - 1 - ((y as usize * src_h) / out_h as usize).min(src_h - 1);
            let mag = if src_bin < mags.len() {
                mags[src_bin]
            } else {
                0.0
            };
            let grey = dbfs_to_greyscale(magnitude_to_db(mag) - full_scale, range);
            let idx = (y * out_w + x) as usize * 4;
            pixels[idx] = grey;
            pixels[idx + 1] = grey;
            pixels[idx + 2] = grey;
            pixels[idx + 3] = 255;
        }
    }

    let overview = PreviewImage {
        width: out_w,
        height: out_h,
        pixels: Arc::new(pixels),
    };

    // Update the file's overview image (re-resolve by id).
    let Some(file_index) = state.file_idx_for_id(expected_id) else {
        return;
    };
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(file_index) {
            f.overview_image = Some(overview);
        }
    });

    // Signal redraw so the overview panel picks up the new image
    state
        .viewmode
        .tile_ready_signal()
        .update(|n| *n = n.wrapping_add(1));
    state.log_debug(
        "rec",
        format!("overview built: {} cols for {}", src_w, expected_name),
    );
    log::info!(
        "Background overview complete for {} ({} columns)",
        expected_name,
        src_w
    );
}

/// Scan raw bytes (from after the data chunk) for a GUANO "guan" chunk.
/// `data_size` is the `data` chunk's size, for the pad byte after odd-sized audio.
pub(crate) fn scan_tail_for_guano(
    tail_bytes: &[u8],
    data_size: u64,
) -> Option<crate::audio::guano::GuanoMetadata> {
    crate::audio::guano::parse_guano_after_data(tail_bytes, data_size)
}

/// Attempt to open a large M4A file using the streaming path.
/// Unlike MP3/OGG, M4A streaming requires the full compressed bytes in RAM
/// (moov sample table). Refuses files larger than ~1.5 GB compressed.
pub(super) async fn try_streaming_m4a(
    file: &File,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    try_streaming_m4a_handle(
        FileHandle::WebFile(file.clone()),
        file.size() as u64,
        name,
        state,
        force_streaming,
        load_id,
    )
    .await
}

/// [`try_streaming_m4a`] for a file of `file_size` bytes behind any handle: a
/// file the browser gave, or a path on disk that Tauri reads.
pub(super) async fn try_streaming_m4a_handle(
    handle: FileHandle,
    file_size: u64,
    name: &str,
    state: AppState,
    force_streaming: bool,
    load_id: u64,
) -> Result<(), String> {
    // Check the `ftyp` box from the first bytes before the larger probe below,
    // so a file of another format costs one small read.
    let magic_bytes = handle.read_range(0, 64u64.min(file_size)).await?;
    if !is_m4a(&magic_bytes) {
        return Err("Not an M4A file".into());
    }

    // Fast-path probe: read up to 2 MB to find moov at the start of the file.
    // If we can estimate decoded size and it's below the streaming threshold
    // (and we aren't being forced), bail out without reading the whole file.
    // For Audible/ffmpeg moov-at-end files moov won't be in this peek; we
    // fall through to the full-file read and the same check happens there.
    let peek_size = (2 * 1024 * 1024u64).min(file_size);
    let peek_bytes = handle.read_range(0, peek_size).await?;
    if let Some(est_decoded) = crate::audio::loader::estimate_m4a_decoded_bytes(&peek_bytes) {
        should_stream_from_decoded_size(est_decoded, force_streaming)?;
    }

    // Cap compressed size to stay within WASM's 4 GB address space (we keep
    // the full compressed file in RAM for the streaming reader).
    const MAX_COMPRESSED: u64 = 1_500_000_000;
    if file_size > MAX_COMPRESSED {
        return Err(format!(
            "M4A too large to stream in WASM: {:.1} GB > {:.1} GB cap",
            file_size as f64 / 1_073_741_824.0,
            MAX_COMPRESSED as f64 / 1_073_741_824.0,
        ));
    }

    // Load the whole compressed file.
    let all_bytes = handle.read_range(0, file_size).await?;

    use symphonia::core::audio::Channels;
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let cursor = std::io::Cursor::new(all_bytes.clone());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("m4a");
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("M4A probe error: {e}"))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or("No audio track in M4A")?;
    let track_audio = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or("M4A missing audio codec parameters")?;

    // Some ffmpeg/Audible-encoded files leave symphonia's codec_params.channels
    // (and sometimes sample_rate) unset. Fall back to reading the mp4a sample
    // entry directly so we can still stream them.
    let atom_entry = crate::audio::loader::parse_m4a_audio_entry(&all_bytes);
    let sample_rate = track_audio
        .sample_rate
        .or_else(|| atom_entry.map(|(_, sr)| sr).filter(|&sr| sr > 0))
        .or_else(|| crate::audio::loader::parse_m4a_sample_rate(&all_bytes))
        .ok_or("M4A missing sample rate")?;
    let channels = match track_audio.channels.as_ref() {
        Some(c) => c.count(),
        None => atom_entry
            .map(|(c, _)| c as usize)
            .filter(|&c| c >= 1 && c <= 8)
            .ok_or("M4A missing channel info (not in codec_params nor mp4a atom)")?,
    };
    let track_id = track.id;
    let total_frames = track
        .num_frames
        .ok_or("M4A missing total frame count (sample table incomplete)")?;

    // Decoded size check — only stream if the decoded PCM would be large.
    let decoded_bytes = total_frames * channels as u64 * 4;
    should_stream_from_decoded_size(decoded_bytes, force_streaming)?;

    log::info!(
        "Streaming M4A: {} — {} frames, {} ch, {} Hz, {:.1}s, decoded {:.0} MB",
        name,
        total_frames,
        channels,
        sample_rate,
        total_frames as f64 / sample_rate as f64,
        decoded_bytes as f64 / 1_048_576.0,
    );

    if force_streaming && decoded_bytes < STREAMING_DECODED_THRESHOLD {
        state.show_info_toast(format!(
            "Streaming M4A to keep total open files under control ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    } else {
        state.show_info_toast(format!(
            "Streaming large M4A ({:.0} MB)",
            file_size as f64 / 1_000_000.0
        ));
    }

    // Collect tags for the metadata panel — same path the in-memory decode
    // takes, so streaming and non-streaming M4A files show the same
    // iTunes-style keys (Title/Artist/Album/etc.) and any Nero chapters live
    // under the same "Audio file metadata" heading.
    let mut tags = crate::audio::guano::GuanoMetadata::new();
    for (k, v) in crate::audio::loader::parse_m4a_tags(&all_bytes) {
        tags.add(&k, &v);
    }

    // If symphonia's codec_params are missing channels/sample_rate (Audible,
    // some ffmpeg outputs), inject our mp4a-parsed values before creating the
    // decoder — many AAC decoder implementations refuse to initialize without.
    let mut audio_params = track_audio.clone();
    if audio_params.channels.is_none() {
        audio_params.channels = Some(Channels::Discrete(channels as u16));
    }
    if audio_params.sample_rate.is_none() {
        audio_params.sample_rate = Some(sample_rate);
    }
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("M4A decoder error: {e}"))?;

    // Decode head (first ~30s).
    use crate::audio::source::DEFAULT_ANALYSIS_WINDOW_SECS;
    let head_target_frames =
        ((DEFAULT_ANALYSIS_WINDOW_SECS * sample_rate as f64) as u64).min(total_frames);

    use symphonia::core::errors::Error as SymphoniaError;

    let mut head_interleaved: Vec<f32> = Vec::new();
    let mut head_frame_count: u64 = 0;
    let mut next_frame: u64 = 0;
    let mut frames_since_yield: u64 = 0;
    let mut scratch: Vec<f32> = Vec::new();
    // Authoritative spec filled in from the first successful packet — the
    // mp4a atom sometimes reports pre-SBR / pre-PS values that don't match
    // what symphonia's AAC decoder actually outputs.
    let mut actual_rate: Option<u32> = None;
    let mut actual_channels: Option<usize> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                if actual_rate.is_none() {
                    let spec = decoded.spec();
                    let dec_ch = spec.channels().count();
                    if spec.rate() != sample_rate as u32 || dec_ch != channels {
                        log::info!(
                            "M4A spec mismatch — container said {} ch @ {} Hz, decoder outputs {} ch @ {} Hz",
                            channels, sample_rate, dec_ch, spec.rate(),
                        );
                    }
                    actual_rate = Some(spec.rate());
                    actual_channels = Some(dec_ch);
                }
                let ch = actual_channels.unwrap();
                decoded.copy_to_vec_interleaved(&mut scratch);
                let n_frames = scratch.len() / ch;
                head_interleaved.extend_from_slice(&scratch);
                head_frame_count += n_frames as u64;
                next_frame += n_frames as u64;
                frames_since_yield += n_frames as u64;

                if frames_since_yield >= 65_536 {
                    frames_since_yield = 0;
                    crate::canvas::tile_cache::yield_to_browser().await;
                }
                if head_frame_count >= head_target_frames {
                    break;
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }

    if head_frame_count == 0 {
        return Err("No M4A frames decoded".into());
    }

    // Authoritative values from the decoder, now that we've seen real output.
    // If the container reported a different rate (e.g. mp4a sample_rate of
    // 22050 for a file the decoder outputs at 44100, or vice versa), scale
    // total_frames to match actual_rate so duration and seeking stay consistent.
    let pre_decode_rate = sample_rate;
    let sample_rate = actual_rate.unwrap_or(sample_rate);
    let channels = actual_channels.unwrap_or(channels);
    if pre_decode_rate > sample_rate && pre_decode_rate == sample_rate * 2 {
        // Container rate is twice the decoder's output rate — classic HE-AAC
        // SBR signature. symphonia doesn't implement SBR, so content above
        // ~sample_rate/2 is missing. For voice/audiobooks this is mostly OK.
        state.show_info_toast(format!(
            "HE-AAC detected: decoded at {} kHz without SBR (container reports {} kHz).",
            sample_rate / 1000,
            pre_decode_rate / 1000,
        ));
    }
    let total_frames = if pre_decode_rate > 0 && pre_decode_rate != sample_rate {
        ((total_frames as u128 * sample_rate as u128) / pre_decode_rate as u128) as u64
    } else {
        total_frames
    };

    let actual_head_frames = head_frame_count.min(head_target_frames) as usize;
    head_interleaved.truncate(actual_head_frames * channels);

    let (head_mono, head_raw) = if channels == 1 {
        (head_interleaved, None)
    } else {
        let mono: Vec<f32> = head_interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect();
        (mono, Some(head_interleaved))
    };

    // Parse Nero chapters from the compressed bytes.
    let wav_markers = parse_m4a_chapters(&all_bytes, sample_rate);

    let source = Arc::new(StreamingM4aSource::new(
        handle.clone(),
        format,
        decoder,
        track_id,
        sample_rate,
        channels as u32,
        total_frames,
        file_size,
        head_mono.clone(),
        head_raw,
        next_frame,
    ));

    let duration_secs = total_frames as f64 / sample_rate as f64;
    let samples = Arc::new(head_mono);

    let audio = AudioData {
        samples,
        source: source.clone(),
        sample_rate,
        channels: channels as u32,
        duration_secs,
        metadata: crate::types::FileMetadata {
            file_size: file_size as usize,
            format: crate::types::AudioFormat::M4a,
            bits_per_sample: crate::audio::loader::symphonia_pcm_bits(&audio_params),
            is_float: false,
            guano: if tags.fields.is_empty() {
                None
            } else {
                Some(tags)
            },
            data_offset: None,
            data_size: None,
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    };

    let display_dc = crate::canvas::display_dc::head_offset(&audio);
    let preview = compute_preview(&audio, 256, 128, display_dc);

    let (silence_check, cached_peak_db) = {
        use crate::audio::source::ChannelView;
        let scan = audio.source.read_region(
            ChannelView::MonoMix,
            0,
            audio
                .source
                .total_samples()
                .min((DEFAULT_ANALYSIS_WINDOW_SECS * sample_rate as f64) as u64)
                as usize,
        );
        let peak = scan.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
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

    const HOP_SIZE: usize = 512;
    let fft_size: usize = state
        .spect
        .fft_mode()
        .get_untracked()
        .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);
    let total_len = total_frames as usize;
    let total_cols = if total_len >= fft_size {
        (total_len - fft_size) / HOP_SIZE + 1
    } else {
        0
    };

    let spectrogram = SpectrogramData {
        columns: Arc::new(Vec::new()),
        total_columns: total_cols,
        freq_resolution: sample_rate as f64 / fft_size as f64,
        time_resolution: HOP_SIZE as f64 / sample_rate as f64,
        max_freq: sample_rate as f64 / 2.0,
        sample_rate,
    };

    let file_index = push_streaming_file(
        state,
        NewStreamingFile {
            name: name.to_string(),
            audio,
            spectrogram,
            preview,
            cached_peak_db,
            wav_markers,
            handle: handle.clone(),
            load_id,
            total_cols,
            fft_size,
            silence_check,
            display_dc,
        },
    );

    let (start_sample, count) = prefetch_window(state, sample_rate, fft_size);
    source.prefetch_region(start_sample, count).await;
    finish_streaming_file(state, file_index, name, total_cols);

    // Background progressive decode of the remaining chunks.
    wasm_bindgen_futures::spawn_local(background_m4a_decode(
        state,
        file_index,
        name.to_string(),
        source.clone(),
    ));

    Ok(())
}

/// Progressively decode remaining chunks of a streaming M4A in the background.
async fn background_m4a_decode(
    state: AppState,
    file_index: usize,
    expected_name: String,
    source: Arc<StreamingM4aSource>,
) {
    use crate::canvas::tile_cache::{self, TILE_COLS};

    // Pin to the file's stable id before any await; this decode schedules tiles
    // by index, so re-resolve the index from the id each hop (see
    // background_mp3_decode).
    let Some(expected_id) = state
        .library
        .files()
        .get_untracked()
        .get(file_index)
        .map(|f| f.id)
    else {
        return;
    };

    // Initial delay.
    sleep_ms(200).await;

    let hop_size = 512usize;
    let tile_samples = TILE_COLS * hop_size;
    let mut last_tile_scheduled: Option<usize> = None;
    // Local cursor — advances regardless of whether prefetch_region actually
    // decoded (it may be a no-op if the range is already cached, or bail out
    // because another task is mid-decode). Using source.decode_frame_cursor
    // as a "still making progress" signal caused bg to give up permanently
    // the first time a viewport prefetch raced it.
    use crate::audio::source::AudioSource;
    let total_frames = source.total_samples();
    let mut bg_cursor: u64 = source.decode_frame_cursor_value();

    while bg_cursor < total_frames && !source.is_fully_decoded() {
        // Re-resolve our index by id (used below for tile scheduling).
        let Some(file_index) = state.file_idx_for_id(expected_id) else {
            return;
        };

        let is_busy = state.playback.is_playing().get_untracked()
            || state.library.loading().with_untracked(|v| !v.is_empty());
        if is_busy {
            sleep_ms(500).await;
            continue;
        }

        let cursor_before = bg_cursor;
        source.prefetch_region(bg_cursor, 262_144).await;
        bg_cursor = (bg_cursor + 262_144).min(total_frames);

        if tile_samples > 0 && bg_cursor > cursor_before {
            let first_tile = cursor_before as usize / tile_samples;
            let last_tile = (bg_cursor - 1) as usize / tile_samples;
            let start = last_tile_scheduled.map(|t| t + 1).unwrap_or(first_tile);
            if start <= last_tile {
                for t in start..=last_tile {
                    tile_cache::schedule_tile_on_demand(state, file_index, t);
                }
                last_tile_scheduled = Some(last_tile);
                state
                    .viewmode
                    .tile_ready_signal()
                    .update(|n| *n = n.wrapping_add(1));
            }
        }

        sleep_ms(20).await;
    }

    log::info!("Background M4A decode complete for {}", expected_name);
}
