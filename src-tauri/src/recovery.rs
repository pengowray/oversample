//! Crash-recovery for in-progress recordings.
//!
//! During a recording, raw PCM samples are streamed to a `<name>.wav.part`
//! file with a placeholder WAV header, and a `<name>.wav.meta.json` sidecar
//! captures the GUANO-relevant context (mic info, device, location, start
//! timestamp). On a clean stop the final encode is written and the partial
//! files are deleted. If the app crashes or is killed, the partial + sidecar
//! remain on disk; `recover_leftover_recordings` is called on next launch to
//! patch the WAV header from the file size, reattach GUANO from the sidecar,
//! and move the file to the folder recordings are saved in
//! (`crate::save_folder`). The partial files stay in the app data folder's
//! `recordings/.recovery` whatever that folder is.
//!
//! The header is `oversample_core::audio::wav::header_bytes`: 80 bytes with a
//! reserved `JUNK` chunk, so a recording that passes 4 GB is rewritten as
//! RF64 when it stops, without moving the samples. `.part` files from before
//! that have a 44-byte header and are recovered with sizes capped at 4 GB.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::Manager;

use oversample_core::audio::wav::{self as wavfmt, WavWriteFormat};

use crate::recording::NativeSampleFormat;

/// Bumped whenever the sidecar schema changes.
const META_VERSION: u32 = 1;

/// Sidecar file written at recording start. Stores everything needed to
/// reconstruct a full GUANO chunk during recovery.
#[derive(Serialize, Deserialize, Clone)]
pub struct RecoveryMeta {
    pub version: u32,
    pub filename: String,
    pub start_time_iso: String,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub is_float: bool,
    pub channels: u16,
    pub connection_type: Option<String>,
    pub mic_name: Option<String>,
    pub mic_make: Option<String>,
    pub device_make: Option<String>,
    pub device_model: Option<String>,
    pub app_version: String,
    pub is_mobile: bool,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub elevation: Option<f64>,
    pub accuracy: Option<f64>,
}

impl RecoveryMeta {
    /// Build the equivalent TauriGuanoParams for reconstruction.
    pub fn to_guano_params(
        &self,
    ) -> (
        crate::recording::TauriGuanoParams,
        Option<chrono::DateTime<chrono::Local>>,
    ) {
        use crate::recording::{RecordingLocation, TauriGuanoParams};
        let location = match (self.latitude, self.longitude) {
            (Some(lat), Some(lon)) => Some(RecordingLocation {
                latitude: lat,
                longitude: lon,
                elevation: self.elevation,
                accuracy: self.accuracy,
            }),
            _ => None,
        };
        let params = TauriGuanoParams {
            connection_type: self.connection_type.clone(),
            location,
            device_make: self.device_make.clone(),
            device_model: self.device_model.clone(),
            mic_name: self.mic_name.clone(),
            mic_make: self.mic_make.clone(),
            app_version: self.app_version.clone(),
            is_mobile: self.is_mobile,
            // Crash recovery can't reconstruct the pre-roll boundary from the
            // raw .part (the cue isn't stored separately), so leave it unset.
            preroll_secs: None,
            // Nor is it known whether sound was lost.
            lost: None,
        };
        let start = chrono::DateTime::parse_from_rfc3339(&self.start_time_iso)
            .ok()
            .map(|dt| dt.with_timezone(&chrono::Local));
        (params, start)
    }
}

/// Live state for the disk writer. Held in an Arc<Mutex> so the flush thread
/// and the stop command can both reach it.
pub struct RecoveryWriter {
    pub wav_path: PathBuf,
    pub meta_path: PathBuf,
    pub wav_file: File,
    pub data_bytes_written: u64,
    pub format: WavWriteFormat,
    in_use: PartInUse,
}

/// The `.part` files that this run of the app is writing, saving or recovering.
static PARTS_IN_USE: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Claims a `.part` file until it is dropped. Recovery runs each time the page
/// loads and takes only files that nothing else has claimed. A lock file beside
/// the `.part` file claims it in other runs of the app too: the app can be open
/// twice, and one whose window is closed runs on while it saves.
struct PartInUse {
    path: PathBuf,
    lock: Option<File>,
}

impl PartInUse {
    /// `None` when the file is in use.
    fn claim(path: &Path) -> Option<Self> {
        let mut parts = PARTS_IN_USE.lock().unwrap_or_else(|e| e.into_inner());
        if parts.contains(path) {
            return None;
        }
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path(path))
            .ok();
        // Any other error: the file system has no file locks.
        if let Some(Err(TryLockError::WouldBlock)) = lock.as_ref().map(File::try_lock) {
            return None;
        }
        parts.insert(path.to_path_buf());
        Some(Self {
            path: path.to_path_buf(),
            lock,
        })
    }
}

impl Drop for PartInUse {
    fn drop(&mut self) {
        let mut parts = PARTS_IN_USE.lock().unwrap_or_else(|e| e.into_inner());
        if self.lock.take().is_some() {
            let _ = std::fs::remove_file(lock_path(&self.path));
        }
        parts.remove(&self.path);
    }
}

/// `<name>.wav.part` → `<name>.wav.lock`
fn lock_path(part: &Path) -> PathBuf {
    part.with_extension("lock")
}

/// A `.part` file that is a complete WAV, ready to be moved or copied. Recovery
/// leaves it alone until this is dropped.
pub struct FinishedPart {
    pub path: PathBuf,
    _in_use: PartInUse,
}

/// Container for recovery state that lives on MicState. Cloning bumps the Arc
/// ref count — used to hand a handle to the emitter thread while keeping the
/// same one on MicState for stop-path cleanup.
#[derive(Clone)]
pub struct RecoveryHandle {
    pub writer: Arc<Mutex<Option<RecoveryWriter>>>,
}

pub fn recovery_dir(app_data: &Path) -> PathBuf {
    app_data.join("recordings").join(".recovery")
}

pub fn recordings_dir(app_data: &Path) -> PathBuf {
    app_data.join("recordings")
}

/// Raw `Option<_>` args passed from the WASM side at recording start. Both
/// `mic_start_recording` and `usb_start_recording` accept the same set so the
/// shared recovery-writer construction can live in one place. `shared_fd` is
/// handled at the call site (buffer ownership) rather than here.
pub struct StartArgs {
    pub filename: Option<String>,
    pub connection_type: Option<String>,
    pub mic_name: Option<String>,
    pub mic_make: Option<String>,
    pub device_make: Option<String>,
    pub device_model: Option<String>,
    pub app_version: Option<String>,
    pub loc_latitude: Option<f64>,
    pub loc_longitude: Option<f64>,
    pub loc_elevation: Option<f64>,
    pub loc_accuracy: Option<f64>,
    pub enable_recovery: Option<bool>,
}

/// Build a sidecar `RecoveryMeta` from the flat IPC args + stream info.
pub fn build_meta(
    args: &StartArgs,
    filename: &str,
    format: NativeSampleFormat,
    sample_rate: u32,
    channels: u16,
) -> RecoveryMeta {
    RecoveryMeta {
        version: META_VERSION,
        filename: filename.to_string(),
        start_time_iso: chrono::Local::now()
            .format("%Y-%m-%dT%H:%M:%S%:z")
            .to_string(),
        sample_rate,
        bits_per_sample: format.bits_per_sample(),
        is_float: format.is_float(),
        channels,
        connection_type: args.connection_type.clone(),
        mic_name: args.mic_name.clone(),
        mic_make: args.mic_make.clone(),
        device_make: args.device_make.clone(),
        device_model: args.device_model.clone(),
        app_version: args
            .app_version
            .clone()
            .unwrap_or_else(|| env!("OVERSAMPLE_VERSION").to_string()),
        is_mobile: cfg!(target_os = "android"),
        latitude: args.loc_latitude,
        longitude: args.loc_longitude,
        elevation: args.loc_elevation,
        accuracy: args.loc_accuracy,
    }
}

/// Create the recovery writer + sidecar for a starting recording. Returns
/// `None` when recovery is disabled, when the app_data_dir is unreachable, or
/// when file creation fails. Failures are logged but non-fatal — recording
/// always proceeds, with or without crash safety.
pub fn start_writer(
    app: &tauri::AppHandle,
    args: &StartArgs,
    format: NativeSampleFormat,
    sample_rate: u32,
    channels: u16,
    default_filename_prefix: &str,
) -> Option<RecoveryWriter> {
    if !args.enable_recovery.unwrap_or(false) {
        return None;
    }

    let app_data = match app.path().app_data_dir() {
        Ok(p) => p,
        Err(e) => {
            eprintln!(
                "recovery: no app_data_dir ({}); recording continues without crash safety",
                e
            );
            return None;
        }
    };

    let filename = args.filename.clone().unwrap_or_else(|| {
        chrono::Local::now()
            .format(&format!("{}_%Y%m%d_%H%M%S.wav", default_filename_prefix))
            .to_string()
    });
    let meta = build_meta(args, &filename, format, sample_rate, channels);

    match create(&app_data, &filename, format, sample_rate, channels, &meta) {
        Ok(writer) => {
            eprintln!("recovery: writer installed for {}", filename);
            Some(writer)
        }
        Err(e) => {
            eprintln!(
                "recovery: failed to create writer ({}); recording continues without crash safety",
                e
            );
            None
        }
    }
}

/// Create the partial WAV + sidecar files, write the placeholder header, and
/// return a writer ready to receive appended samples.
pub fn create(
    app_data: &Path,
    filename: &str,
    format: NativeSampleFormat,
    sample_rate: u32,
    channels: u16,
    meta: &RecoveryMeta,
) -> std::io::Result<RecoveryWriter> {
    let dir = recovery_dir(app_data);
    std::fs::create_dir_all(&dir)?;

    let wav_path = dir.join(format!("{}.part", filename));
    let meta_path = dir.join(format!("{}.meta.json", filename));
    let in_use = PartInUse::claim(&wav_path).ok_or(std::io::ErrorKind::AlreadyExists)?;

    // Write the sidecar first so a crash between header write and samples still
    // leaves us with enough context to attempt recovery.
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(&meta_path, json)?;

    let mut wav_file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&wav_path)?;
    let format = WavWriteFormat {
        sample_rate,
        channels,
        bits_per_sample: format.bits_per_sample(),
        is_float: format.is_float(),
    };
    // Sizes stay 0 until the recording stops (or is recovered).
    wav_file.write_all(&wavfmt::header_bytes(&format, 0, 0))?;
    wav_file.flush()?;

    Ok(RecoveryWriter {
        wav_path,
        meta_path,
        wav_file,
        data_bytes_written: 0,
        format,
        in_use,
    })
}

impl RecoveryWriter {
    /// Append already-encoded little-endian PCM bytes. Used by both the cpal
    /// and USB paths after they compute the new-samples slice under their
    /// respective buffer locks. Keeping the disk write here (and not inside
    /// the lock) means the audio callback is never blocked by I/O.
    pub fn append_bytes(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        if let Err(e) = self.wav_file.write_all(bytes) {
            // A full disk can have taken a part of them, which can end in the middle
            // of a sample. The next samples would follow it there, all shifted.
            use std::io::{Seek, SeekFrom};
            let end = wavfmt::WRITE_HEADER_LEN as u64 + self.data_bytes_written;
            self.wav_file.set_len(end)?;
            self.wav_file.seek(SeekFrom::Start(end))?;
            return Err(e);
        }
        self.data_bytes_written += bytes.len() as u64;
        Ok(())
    }
}

/// Encode a slice of native-format samples to little-endian PCM bytes for the
/// WAV data chunk. Shared by both backends so the on-disk byte layout is
/// guaranteed consistent. Cheap for typical flush sizes (<1 MB).
#[cfg(test)]
pub fn encode_samples_i16(samples: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

pub fn encode_samples_i24(samples: &[i32]) -> Vec<u8> {
    // cpal delivers 24-bit audio as i32 with zeros in the low byte. WAV i24
    // is packed, little-endian — take the top 3 bytes.
    let mut out = Vec::with_capacity(samples.len() * 3);
    for &s in samples {
        let v = (s >> 8) as i32;
        let b = v.to_le_bytes();
        out.extend_from_slice(&b[0..3]);
    }
    out
}

pub fn encode_samples_i32(samples: &[i32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 4);
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

pub fn encode_samples_f32(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 4);
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Format-aware helper for the `RecordingBuffer` that the cpal mic and USB
/// streams share. Takes
/// everything in the native-format tail buffer, encodes it as little-endian
/// WAV PCM bytes, and leaves the buffer empty. Caller holds the buffer lock
/// during this call and is expected to drop the lock before writing the
/// returned bytes to disk (so the audio callback is not blocked by I/O).
///
/// In streaming-to-disk mode this is called every emitter tick, so the
/// buffer only holds whatever arrived since the last tick (~240 ms worth at
/// steady state). In to-memory mode this is not called and samples
/// accumulate as before.
pub fn drain_buffer_bytes(buf: &mut crate::recording::RecordingBuffer) -> Vec<u8> {
    let bytes = buf.data_bytes();
    buf.samples_i16.clear();
    buf.samples_i32.clear();
    buf.samples_f32.clear();
    bytes
}

/// Consume the writer: append any remaining tail bytes + the GUANO chunk,
/// patch the RIFF + data sizes, sync, and close. Returns the now-complete
/// `.wav.part` file so the caller can rename / stream it to the final
/// destination. The sidecar is deleted (we've succeeded), so a failure
/// between this returning and the file being renamed would leave an
/// unrecognizable orphan — callers should do the rename immediately.
pub fn finalize_in_place_and_take(
    mut writer: RecoveryWriter,
    final_tail_bytes: &[u8],
    guano_text: &str,
) -> std::io::Result<FinishedPart> {
    if !final_tail_bytes.is_empty() {
        writer.append_bytes(final_tail_bytes)?;
    }

    // Append the GUANO chunk at the end of file, then patch the header sizes
    // (the RIFF size counts the guan chunk too).
    writer.wav_file.seek(SeekFrom::End(0))?;
    finish_file(
        &mut writer.wav_file,
        &writer.format,
        wavfmt::WRITE_HEADER_LEN as u64,
        writer.data_bytes_written,
        guano_text,
    )?;

    let RecoveryWriter {
        wav_path,
        meta_path,
        wav_file,
        in_use,
        ..
    } = writer;
    drop(wav_file);
    let _ = std::fs::remove_file(&meta_path);
    Ok(FinishedPart {
        path: wav_path,
        _in_use: in_use,
    })
}

/// Delete both the partial WAV and the sidecar. Called from the stop path
/// after the final, properly-encoded WAV has been written elsewhere.
pub fn cleanup(writer: RecoveryWriter) {
    // Drop the file handle before deleting (on Windows a held handle blocks
    // remove). Explicit drop of File via scope end.
    let RecoveryWriter {
        wav_path,
        meta_path,
        ..
    } = writer;
    let _ = std::fs::remove_file(&wav_path);
    let _ = std::fs::remove_file(&meta_path);
}

/// Append the GUANO chunk at the end of the file (where `f` is), write the final
/// sizes into the header, and have the system write it all to the disk, so that a
/// crash right after this does not lose the recording. Returns the number of bytes
/// after the samples.
///
/// When a write fails, the file is cut back to its samples. Its sizes are still 0,
/// and recovery would take a part of the chunk for samples.
fn finish_file(
    f: &mut File,
    format: &WavWriteFormat,
    data_offset: u64,
    data_bytes: u64,
    guano_text: &str,
) -> std::io::Result<u64> {
    let finished = append_guano(f, data_bytes, guano_text).and_then(|after_data| {
        patch_sizes(f, format, data_offset, data_bytes, after_data)?;
        Ok(after_data)
    });
    if finished.is_err() {
        let _ = f.set_len(data_offset + data_bytes);
        return finished;
    }
    f.sync_data()?;
    finished
}

/// Write the data pad byte (when the sample data has an odd length) and a
/// GUANO chunk at the current position. Returns the bytes written, which the
/// RIFF size has to count.
fn append_guano(f: &mut File, data_bytes: u64, guano_text: &str) -> std::io::Result<u64> {
    let text_bytes = guano_text.as_bytes();
    let data_pad = wavfmt::data_pad_len(data_bytes);
    let text_pad = (text_bytes.len() % 2) as u64;
    if data_pad == 1 {
        f.write_all(&[0u8])?;
    }
    f.write_all(b"guan")?;
    f.write_all(&(text_bytes.len() as u32).to_le_bytes())?;
    f.write_all(text_bytes)?;
    if text_pad == 1 {
        f.write_all(&[0u8])?;
    }
    Ok(data_pad + 8 + text_bytes.len() as u64 + text_pad)
}

/// Write the final sizes into a recording's header. `data_offset` says which
/// header the file has: the current 80-byte one is rewritten whole (as RF64
/// past 4 GB); the old 44-byte one gets its two size fields patched, capped
/// at 4 GB because it has no room for a `ds64` chunk.
fn patch_sizes(
    f: &mut File,
    format: &WavWriteFormat,
    data_offset: u64,
    data_bytes: u64,
    bytes_after_data: u64,
) -> std::io::Result<()> {
    if data_offset == wavfmt::WRITE_HEADER_LEN as u64 {
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&wavfmt::header_bytes(format, data_bytes, bytes_after_data))?;
    } else {
        let riff_size = (data_offset - 8 + data_bytes + bytes_after_data).min(u32::MAX as u64);
        f.seek(SeekFrom::Start(4))?;
        f.write_all(&(riff_size as u32).to_le_bytes())?;
        f.seek(SeekFrom::Start(data_offset - 4))?;
        f.write_all(&(data_bytes.min(u32::MAX as u64) as u32).to_le_bytes())?;
    }
    f.flush()
}

/// Recovered-recording report — returned to the WASM frontend. Canonical
/// definition lives in `oversample_ipc::mic` (shared with the frontend).
pub use oversample_ipc::mic::RecoveredRecording;

/// Scan the recovery directory and finalize any leftover `.wav.part` files.
/// Returns a list of recovered recordings, now moved into the first of
/// `target_dirs` that takes them (`crate::save_folder::dirs`).
pub fn recover_leftover_recordings(
    app_data: &Path,
    target_dirs: &[PathBuf],
) -> Vec<RecoveredRecording> {
    let rec_dir = recovery_dir(app_data);
    let mut out = Vec::new();

    if !rec_dir.exists() {
        return out;
    }

    let entries = match std::fs::read_dir(&rec_dir) {
        Ok(e) => e,
        Err(_) => return out,
    };

    // Collect .part paths first; we'll delete sidecars as we go.
    let mut parts: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_part = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.ends_with(".wav.part"))
            .unwrap_or(false);
        if is_part {
            parts.push(path);
        }
    }

    for part_path in parts {
        let Some(_in_use) = PartInUse::claim(&part_path) else {
            continue;
        };
        // Another run of the app can have moved it since the folder was read.
        if !part_path.exists() {
            continue;
        }
        match recover_one(&part_path, &rec_dir, target_dirs) {
            Ok(Some(r)) => out.push(r),
            Ok(None) => {}
            Err(e) => {
                eprintln!("recovery: {} failed: {}", part_path.display(), e);
            }
        }
    }

    out
}

/// The data size in the header of a `.part` file that was already finished
/// (sizes written and GUANO added) but not moved, as when the app stopped
/// while moving it to another file system. `None` for one whose sizes are
/// still the placeholder 0.
fn finished_data_bytes(header: &[u8], data_offset: u64) -> Option<u64> {
    if header.len() >= 36 && &header[0..4] == b"RF64" && &header[12..16] == b"ds64" {
        let n = u64::from_le_bytes(header[28..36].try_into().ok()?);
        return (n > 0).then_some(n);
    }
    let at = usize::try_from(data_offset).ok()?;
    let field = header.get(at.checked_sub(4)?..at)?;
    let n = u32::from_le_bytes(field.try_into().ok()?) as u64;
    (n > 0).then_some(n)
}

fn recover_one(
    part_path: &Path,
    rec_dir: &Path,
    target_dirs: &[PathBuf],
) -> std::io::Result<Option<RecoveredRecording>> {
    let file_size = part_path.metadata()?.len();
    let part_name = part_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "bad name"))?
        .to_string();
    // Strip ".part" → "<name>.wav"
    let wav_name = part_name.trim_end_matches(".part").to_string();
    let meta_path = rec_dir.join(format!("{}.meta.json", wav_name));

    // Find the format and where the samples start. A file no bigger than a
    // header holds nothing useful: delete it and move on.
    let header = {
        use std::io::Read;
        let mut buf = Vec::new();
        File::open(part_path)?.take(512).read_to_end(&mut buf)?;
        buf
    };
    let located = wavfmt::locate_samples(&header).filter(|&(_, offset)| file_size > offset);
    let Some((format, data_offset)) = located else {
        if file_size <= wavfmt::WRITE_HEADER_LEN as u64 {
            let _ = std::fs::remove_file(part_path);
            let _ = std::fs::remove_file(&meta_path);
        } else {
            // Samples may be there behind a damaged header: keep the files.
            eprintln!(
                "recovery: {} has no readable WAV header; left in place",
                part_path.display()
            );
        }
        return Ok(None);
    };

    // Already finished: only the move is left to do.
    if let Some(data_bytes) =
        finished_data_bytes(&header, data_offset).filter(|n| data_offset + n <= file_size)
    {
        let block_align = format.block_align().max(1) as u64;
        let sample_count = data_bytes / block_align;
        let (final_path, final_name) = place_recovered(part_path, &wav_name, target_dirs)?;
        let _ = std::fs::remove_file(&meta_path);
        return Ok(Some(RecoveredRecording {
            path: final_path.to_string_lossy().to_string(),
            filename: final_name,
            had_sidecar: false,
            sample_count,
            sample_rate: format.sample_rate,
            duration_secs: if format.sample_rate > 0 {
                sample_count as f64 / format.sample_rate as f64
            } else {
                0.0
            },
            file_size_bytes: file_size,
        }));
    }

    // Load sidecar if present.
    let meta: Option<RecoveryMeta> = if meta_path.exists() {
        std::fs::read_to_string(&meta_path)
            .ok()
            .and_then(|s| serde_json::from_str::<RecoveryMeta>(&s).ok())
            .filter(|m| m.version == META_VERSION)
    } else {
        None
    };

    // Round the captured byte count down to a whole frame. A crash in the
    // middle of a write can leave a torn last sample (e.g. 1 byte of a 2-byte
    // i16, or 3 bytes of a 4-byte f32). Playing that would produce a single
    // garbled sample at the end.
    let raw_data_bytes = file_size - data_offset;
    let block_align = format.block_align().max(1) as u64;
    let data_bytes = (raw_data_bytes / block_align) * block_align;
    if data_bytes < raw_data_bytes {
        eprintln!(
            "recovery: {} had torn last sample ({} extra bytes), trimming to whole-sample boundary",
            part_path.display(),
            raw_data_bytes - data_bytes,
        );
    }

    let sample_count = data_bytes / block_align;
    let sample_rate = meta.as_ref().map_or(format.sample_rate, |m| m.sample_rate);
    let bits_per_sample = format.bits_per_sample;

    let duration_secs = if sample_rate > 0 {
        sample_count as f64 / sample_rate as f64
    } else {
        0.0
    };

    // Build GUANO. If we have a sidecar, use the real values; otherwise write a
    // minimal "recovered" note so the user can tell this file was reconstructed.
    let had_sidecar = meta.is_some();
    let guano_text = if let Some(m) = meta.as_ref() {
        let (params, start) = m.to_guano_params();
        // Reconstruct the stop-time timestamp from the recorded start + duration
        // so build_tauri_guano's "start_time = stop_time - duration" math
        // reproduces the original Timestamp value.
        let stop_time = start
            .map(|s| s + chrono::Duration::milliseconds((duration_secs * 1000.0) as i64))
            .unwrap_or_else(chrono::Local::now);
        let guano = crate::recording::build_tauri_guano(
            sample_rate,
            sample_count as usize,
            &wav_name,
            &stop_time,
            &params,
        );
        guano.to_text()
    } else {
        format!(
            "GUANO|Version: 1.0\nNote: Recovered after crash (no metadata sidecar)\nSamplerate: {}\nLength: {:.3}\nBits Per Sample: {}\n",
            sample_rate, duration_secs, bits_per_sample,
        )
    };
    // Trim the torn tail (if any), append GUANO, and write the final sizes,
    // in place: a long recording may not fit in memory.
    let after_data = {
        let mut f = OpenOptions::new().read(true).write(true).open(part_path)?;
        f.set_len(data_offset + data_bytes)?;
        f.seek(SeekFrom::End(0))?;
        finish_file(&mut f, &format, data_offset, data_bytes, &guano_text)?
    };
    let final_size = data_offset + data_bytes + after_data;

    let (final_path, final_name) = place_recovered(part_path, &wav_name, target_dirs)?;
    let _ = std::fs::remove_file(&meta_path);

    Ok(Some(RecoveredRecording {
        path: final_path.to_string_lossy().to_string(),
        filename: final_name,
        had_sidecar,
        sample_count,
        sample_rate,
        duration_secs,
        file_size_bytes: final_size,
    }))
}

/// Move a recovered file to the save folder with a "recovered_" prefix so the
/// user can tell. Returns its path and file name.
fn place_recovered(
    part_path: &Path,
    wav_name: &str,
    target_dirs: &[PathBuf],
) -> std::io::Result<(PathBuf, String)> {
    let name = format!("recovered_{}", wav_name);
    let path = crate::save_folder::place_in(target_dirs, part_path, &name)
        .map_err(std::io::Error::other)?;
    let name = path
        .file_name()
        .map_or(name, |n| n.to_string_lossy().to_string());
    Ok((path, name))
}

impl Default for RecoveryHandle {
    fn default() -> Self {
        Self {
            writer: Arc::new(Mutex::new(None)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oversample_core::audio::wav::{
        parse_wav_header, parse_wav_header_with_file_size, SampleEncoding,
    };

    /// A fresh app-data directory under the system temp dir.
    fn temp_app_data(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oversample-recovery-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Recover into the app data folder's `recordings/`, as before there was a
    /// save folder.
    fn recover(app_data: &Path) -> Vec<RecoveredRecording> {
        recover_leftover_recordings(app_data, &[recordings_dir(app_data)])
    }

    fn args() -> StartArgs {
        StartArgs {
            filename: None,
            connection_type: None,
            mic_name: Some("Test mic".into()),
            mic_make: None,
            device_make: None,
            device_model: None,
            app_version: None,
            loc_latitude: None,
            loc_longitude: None,
            loc_elevation: None,
            loc_accuracy: None,
            enable_recovery: Some(true),
        }
    }

    fn start(app_data: &Path, name: &str, format: NativeSampleFormat) -> RecoveryWriter {
        let meta = build_meta(&args(), name, format, 384_000, 1);
        create(app_data, name, format, 384_000, 1, &meta).unwrap()
    }

    #[test]
    fn finalized_recording_reads_back() {
        let app_data = temp_app_data("finalize");
        // Five 24-bit samples: an odd data length, so a pad byte must come
        // before the GUANO chunk.
        let mut w = start(&app_data, "rec.wav", NativeSampleFormat::I24);
        let samples: Vec<i32> = (1..=5).map(|i| i << 16).collect();
        w.append_bytes(&encode_samples_i24(&samples)).unwrap();
        let path = finalize_in_place_and_take(w, &[], "GUANO|Version: 1.0\nMake: Test\n")
            .unwrap()
            .path;

        let bytes = std::fs::read(&path).unwrap();
        let h = parse_wav_header(&bytes).unwrap();
        assert_eq!(h.encoding, SampleEncoding::I24);
        assert_eq!(h.total_frames, 5);
        assert_eq!(h.data_offset, wavfmt::WRITE_HEADER_LEN as u64);
        assert!(h.guano.is_some());
        assert!(h.details.notes.is_empty(), "{:?}", h.details.notes);
        assert_eq!(&bytes[0..4], b"RIFF");
        let riff = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff, bytes.len() - 8);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn crashed_recording_is_recovered_with_torn_sample_trimmed() {
        let app_data = temp_app_data("crash");
        let mut w = start(&app_data, "crash.wav", NativeSampleFormat::I16);
        // Three and a half 16-bit samples, then the app "crashes".
        w.append_bytes(&[1, 0, 2, 0, 3, 0, 4]).unwrap();
        drop(w);

        let out = recover(&app_data);
        assert_eq!(out.len(), 1);
        let r = &out[0];
        assert!(r.had_sidecar);
        assert_eq!(r.sample_count, 3);
        let bytes = std::fs::read(&r.path).unwrap();
        assert_eq!(bytes.len() as u64, r.file_size_bytes);
        let h = parse_wav_header(&bytes).unwrap();
        assert_eq!(h.total_frames, 3);
        assert!(h.guano.is_some());
        assert!(h.details.notes.is_empty(), "{:?}", h.details.notes);
        assert!(!recovery_dir(&app_data).join("crash.wav.part").exists());
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn crashed_stereo_recording_is_recovered_with_torn_frame_trimmed() {
        let app_data = temp_app_data("crash-stereo");
        let meta = build_meta(&args(), "st.wav", NativeSampleFormat::I16, 48_000, 2);
        let mut w = create(
            &app_data,
            "st.wav",
            NativeSampleFormat::I16,
            48_000,
            2,
            &meta,
        )
        .unwrap();
        // Three whole L/R frames, then half a frame plus one byte: the app "crashes"
        // part way through a write.
        let samples: [i16; 6] = [10, -10, 20, -20, 30, -30];
        w.append_bytes(&encode_samples_i16(&samples)).unwrap();
        w.append_bytes(&[40, 0, 50]).unwrap();
        drop(w);

        let out = recover(&app_data);
        assert_eq!(out.len(), 1);
        let r = &out[0];
        assert!(r.had_sidecar);
        assert_eq!(r.sample_count, 3);
        assert_eq!(r.duration_secs, 3.0 / 48_000.0);
        let bytes = std::fs::read(&r.path).unwrap();
        let h = parse_wav_header(&bytes).unwrap();
        assert_eq!(h.channels, 2);
        assert_eq!(h.total_frames, 3);
        assert_eq!(h.data_size, 12);
        assert!(h.guano.is_some());
        assert!(h.details.notes.is_empty(), "{:?}", h.details.notes);
        let start = h.data_offset as usize;
        let decoded: Vec<i16> = bytes[start..start + 12]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(decoded, samples);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// Each format a mic or USB stream can be stored in: the samples pushed to the
    /// buffer, flushed in two parts, then a crash part way through a frame.
    #[test]
    fn crashed_recording_is_recovered_in_each_format() {
        use crate::recording::RecordingBuffer;
        let cases: [(NativeSampleFormat, u16, bool, &str); 4] = [
            (NativeSampleFormat::I16, 16, false, "i16"),
            (NativeSampleFormat::I24, 24, false, "i24"),
            (NativeSampleFormat::I32, 32, false, "i32"),
            (NativeSampleFormat::F32, 32, true, "f32"),
        ];
        for (format, bits, is_float, name) in cases {
            let app_data = temp_app_data(&format!("formats-{name}"));
            let file = format!("{name}.wav");
            let meta = build_meta(&args(), &file, format, 192_000, 2);
            let mut w = create(&app_data, &file, format, 192_000, 2, &meta).unwrap();

            let mut buf = RecordingBuffer::new(format, 192_000, 2);
            let push = |buf: &mut RecordingBuffer, first: i32| match format {
                NativeSampleFormat::I16 => {
                    buf.push_i16(&[first as i16, -(first as i16), 7, -7], true)
                }
                // 24-bit samples sit in the top 3 bytes of the i32.
                NativeSampleFormat::I24 => {
                    buf.push_i32(&[first << 8, -first << 8, 7 << 8, -7 << 8], true)
                }
                NativeSampleFormat::I32 => buf.push_i32(&[first, -first, i32::MAX, i32::MIN], true),
                NativeSampleFormat::F32 => {
                    buf.push_f32(&[first as f32 / 1e6, -0.5, 1.0, -1.0], true)
                }
            };
            push(&mut buf, 1000);
            let first_flush = drain_buffer_bytes(&mut buf);
            w.append_bytes(&first_flush).unwrap();
            push(&mut buf, 2000);
            let second_flush = drain_buffer_bytes(&mut buf);
            w.append_bytes(&second_flush).unwrap();
            assert!(drain_buffer_bytes(&mut buf).is_empty());
            // One byte of the next frame, then the app "crashes".
            w.append_bytes(&[0x55]).unwrap();
            drop(w);

            let out = recover(&app_data);
            assert_eq!(out.len(), 1, "{name}");
            assert_eq!(out[0].sample_count, 4, "{name}");
            let bytes = std::fs::read(&out[0].path).unwrap();
            let h = parse_wav_header(&bytes).unwrap();
            assert_eq!(
                (h.bits_per_sample, h.is_float, h.channels, h.total_frames),
                (bits, is_float, 2, 4),
                "{name}"
            );
            assert!(h.guano.is_some(), "{name}");
            assert!(h.details.notes.is_empty(), "{name}: {:?}", h.details.notes);
            let start = h.data_offset as usize;
            let expected = [first_flush, second_flush].concat();
            assert_eq!(expected.len(), 8 * bits as usize / 8, "{name}");
            assert_eq!(
                &bytes[start..start + expected.len()],
                &expected[..],
                "{name}"
            );
            let _ = std::fs::remove_dir_all(&app_data);
        }
    }

    #[test]
    fn stereo_recording_finalizes_with_a_two_channel_header() {
        let app_data = temp_app_data("finalize-stereo");
        let meta = build_meta(&args(), "st.wav", NativeSampleFormat::F32, 48_000, 2);
        let mut w = create(
            &app_data,
            "st.wav",
            NativeSampleFormat::F32,
            48_000,
            2,
            &meta,
        )
        .unwrap();
        w.append_bytes(&encode_samples_f32(&[0.5, -0.5, 0.25, -0.25]))
            .unwrap();
        let path = finalize_in_place_and_take(w, &[], "GUANO|Version: 1.0\n")
            .unwrap()
            .path;
        let h = parse_wav_header(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(h.channels, 2);
        assert_eq!(h.total_frames, 2);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn old_44_byte_part_file_is_recovered() {
        let app_data = temp_app_data("legacy");
        let dir = recovery_dir(&app_data);
        std::fs::create_dir_all(&dir).unwrap();
        let mut f = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        f.extend_from_slice(&16u32.to_le_bytes());
        f.extend_from_slice(&[1, 0, 1, 0]);
        f.extend_from_slice(&48_000u32.to_le_bytes());
        f.extend_from_slice(&96_000u32.to_le_bytes());
        f.extend_from_slice(&[2, 0, 16, 0]);
        f.extend_from_slice(b"data\0\0\0\0");
        f.extend_from_slice(&[1, 0, 2, 0, 3, 0, 4, 0]);
        std::fs::write(dir.join("old.wav.part"), &f).unwrap();

        let out = recover(&app_data);
        assert_eq!(out.len(), 1);
        let bytes = std::fs::read(&out[0].path).unwrap();
        let h = parse_wav_header(&bytes).unwrap();
        assert_eq!(h.data_offset, 44);
        assert_eq!(h.total_frames, 4);
        assert_eq!(h.sample_rate, 48_000);
        assert!(h.guano.is_some());
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn header_only_part_is_deleted_and_damaged_one_kept() {
        let app_data = temp_app_data("junk");
        let dir = recovery_dir(&app_data);
        let w = start(&app_data, "empty.wav", NativeSampleFormat::I16);
        drop(w); // header only, no samples
        let damaged = dir.join("damaged.wav.part");
        std::fs::write(&damaged, vec![0xAB; 4096]).unwrap();

        assert!(recover(&app_data).is_empty());
        assert!(!dir.join("empty.wav.part").exists());
        assert!(damaged.exists(), "a large file with a bad header is kept");
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// The app stopped after a recording was finished but before it was moved
    /// (for example part way through a copy to another file system): the
    /// `.part` is moved as it is, not given a second GUANO chunk.
    #[test]
    fn finished_but_unmoved_recording_is_moved_unchanged() {
        let app_data = temp_app_data("finished");
        let mut w = start(&app_data, "done.wav", NativeSampleFormat::I16);
        w.append_bytes(&encode_samples_i16(&[1, 2, 3])).unwrap();
        let part = finalize_in_place_and_take(w, &[], "GUANO|Version: 1.0\n")
            .unwrap()
            .path;
        let before = std::fs::read(&part).unwrap();

        let target = app_data.join("Music/Oversample");
        let out = recover_leftover_recordings(&app_data, &[target.clone()]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].sample_count, 3);
        assert_eq!(
            out[0].path,
            target.join("recovered_done.wav").to_string_lossy()
        );
        assert_eq!(std::fs::read(&out[0].path).unwrap(), before);
        assert!(!part.exists());
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn recovered_recording_goes_to_the_save_folder() {
        let app_data = temp_app_data("to-save-folder");
        let mut w = start(&app_data, "crash.wav", NativeSampleFormat::I16);
        w.append_bytes(&[1, 0, 2, 0]).unwrap();
        drop(w);
        let target = app_data.join("Music/Oversample");
        let out =
            recover_leftover_recordings(&app_data, &[target.clone(), recordings_dir(&app_data)]);
        assert_eq!(out.len(), 1);
        assert!(std::path::Path::new(&out[0].path).starts_with(&target));
        let h = parse_wav_header(&std::fs::read(&out[0].path).unwrap()).unwrap();
        assert_eq!(h.total_frames, 2);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn recording_past_4gb_is_finalized_as_rf64() {
        // A sparse file: 5 GB of logical length that takes no disk space.
        let app_data = temp_app_data("rf64");
        let mut w = start(&app_data, "long.wav", NativeSampleFormat::I16);
        let data_bytes = 5_000_000_000u64;
        w.wav_file
            .set_len(wavfmt::WRITE_HEADER_LEN as u64 + data_bytes)
            .unwrap();
        w.data_bytes_written = data_bytes;
        let path = finalize_in_place_and_take(w, &[], "GUANO|Version: 1.0\n")
            .unwrap()
            .path;

        let file_size = std::fs::metadata(&path).unwrap().len();
        let mut head = Vec::new();
        {
            use std::io::Read;
            File::open(&path)
                .unwrap()
                .take(4096)
                .read_to_end(&mut head)
                .unwrap();
        }
        assert_eq!(&head[0..4], b"RF64");
        let h = parse_wav_header_with_file_size(&head, Some(file_size)).unwrap();
        assert!(h.details.rf64);
        assert_eq!(h.data_size, data_bytes);
        assert_eq!(h.total_frames, data_bytes / 2);
        assert!(h.details.notes.is_empty(), "{:?}", h.details.notes);
        let _ = std::fs::remove_dir_all(&app_data);
    }

    /// The other run of the app has its own list of files in use: only the lock
    /// file is there for both.
    #[test]
    fn a_recording_of_another_run_of_the_app_is_left_alone() {
        let app_data = temp_app_data("other-run");
        let mut w = start(&app_data, "other.wav", NativeSampleFormat::I16);
        w.append_bytes(&encode_samples_i16(&[1, 2, 3])).unwrap();
        let part = w.wav_path.clone();
        PARTS_IN_USE.lock().unwrap().remove(&part);
        assert!(recover(&app_data).is_empty(), "the other run records");

        let mut crashed = start(&app_data, "crashed.wav", NativeSampleFormat::I16);
        crashed
            .append_bytes(&encode_samples_i16(&[4, 5, 6]))
            .unwrap();
        drop(crashed);
        let recovered = recover(&app_data);
        assert_eq!(recovered.len(), 1, "only the one that crashed");
        assert!(recovered[0].filename.contains("crashed"));
        assert!(part.exists());

        drop(w);
        assert_eq!(recover(&app_data).len(), 1, "the other run has ended");
        let left = std::fs::read_dir(recovery_dir(&app_data)).unwrap().count();
        assert_eq!(left, 0, "no lock files are left");
        let _ = std::fs::remove_dir_all(&app_data);
    }

    #[test]
    fn a_recording_does_not_replace_one_in_use_with_its_name() {
        let app_data = temp_app_data("same-name");
        let first = start(&app_data, "same.wav", NativeSampleFormat::I16);
        let (name, format) = ("same.wav", NativeSampleFormat::I16);
        let meta = build_meta(&args(), name, format, 1000, 1);
        assert!(create(&app_data, name, format, 1000, 1, &meta).is_err());
        assert!(first.wav_path.exists() && first.meta_path.exists());
        let _ = std::fs::remove_dir_all(&app_data);
    }
}
