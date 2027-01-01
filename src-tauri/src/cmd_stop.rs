//! Stops a recording from either kind of mic (cpal or USB) and saves it.
//!
//! [`stop_recording`] has two parts. [`take`] holds the mic's locks and is
//! quick: it moves the recording out of the mic. [`save`] finishes the file and
//! copies or moves it, which takes long for a big recording, so it runs on a
//! thread of its own. A plain command would do it in the call itself, and the
//! page stands still on Android, and the window on the desktop, until a plain
//! command returns.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use chrono::{DateTime, Local};
use oversample_ipc::mic::{LostSound, RecordingSource, StopRecordingArgs, NO_SAMPLES};

use crate::lost_sound::now_ms;
use crate::recording::{
    self, RecordingBuffer, RecordingResult, SharedFdGuard, StopPlan, TauriGuanoParams,
};
use crate::recovery::{self, FinishedPart, RecoveryHandle, RecoveryWriter};
use crate::{save_folder, MicMutex, RecordedMemoryMutex, UsbStreamMutex};

/// The `saved_path` of a recording in Android's shared storage.
const SHARED_PATH: &str = "shared://recording";

/// Ends a recording that nothing will save: the page that started it is gone, and
/// its mic is being closed. Its `.part` file gets the last samples and is left
/// for recovery. A "To memory" recording has no file and is lost.
pub fn leave_for_recovery(
    is_recording: &AtomicBool,
    buffer: &Mutex<RecordingBuffer>,
    recovery: &RecoveryHandle,
) {
    is_recording.store(false, Ordering::Relaxed);
    let writer = recovery.writer.lock().ok().and_then(|mut w| w.take());
    let Ok(mut buffer) = buffer.lock() else {
        return;
    };
    // Nothing was written to it, and its shared-storage entry is deleted.
    drop(SharedFdGuard::new(buffer.shared_fd.take()));
    let Some(mut writer) = writer else {
        return;
    };
    if let Err(e) = writer.append_bytes(&recovery::drain_buffer_bytes(&mut buffer)) {
        eprintln!("recovery: the last samples were not written: {e}");
    }
}

/// A recording that has stopped, moved out of its mic.
struct Stopped {
    /// The samples that are not in a file yet: the last ones of a recording
    /// streamed to a `.part` file, or else the whole recording.
    buffer: RecordingBuffer,
    /// The `.part` file, for a recording streamed to disk.
    writer: Option<RecoveryWriter>,
    /// Android's shared-storage file. Closed when this is dropped.
    shared_fd: SharedFdGuard,
    ended: DateTime<Local>,
    lost: Option<LostSound>,
}

/// Ends the recording in `buffer` and moves it out, with its `.part` file.
fn take(
    source: RecordingSource,
    is_recording: &AtomicBool,
    buffer: &Mutex<RecordingBuffer>,
    recovery: &RecoveryHandle,
) -> Result<Stopped, String> {
    is_recording.store(false, Ordering::Relaxed);
    // Before the locks: a slow disk can hold the first one.
    let stopped_at = now_ms();
    // Taken before the buffer: while it has this lock, the emitter thread can't be
    // half way through writing samples to the file.
    let writer = recovery.writer.lock().ok().and_then(|mut w| w.take());
    let (buffer, shared_fd) = {
        let mut buf = buffer.lock().map_err(|e| e.to_string())?;
        buf.warn_if_write_format_dropped_bits("stop_recording");
        let shared_fd = SharedFdGuard::new(buf.shared_fd.take());
        (buf.take_recording(), shared_fd)
    };
    if buffer.total_samples == 0 {
        if let Some(writer) = writer {
            recovery::cleanup(writer);
        }
        return Err(NO_SAMPLES.into());
    }
    let since_end =
        chrono::Duration::milliseconds(buffer.loss.ended_before(now_ms()).round() as i64);
    let lost = buffer
        .loss
        .at_stop(source, buffer.sample_rate, stopped_at);
    if let Some(lost) = lost {
        eprintln!("The recording lacks sound: {lost:?}");
    }
    Ok(Stopped {
        buffer,
        writer,
        shared_fd,
        ended: Local::now() - since_end,
        lost,
    })
}

/// The recording's GUANO fields from the app, with the mic's own
/// (`guano_mic_fields`): interface, name and make.
fn guano_params(
    args: StopRecordingArgs,
    (connection_type, mic_name, mic_make): (Option<String>, Option<String>, Option<String>),
    stopped: &Stopped,
) -> TauriGuanoParams {
    let buffer = &stopped.buffer;
    let location = match (args.loc_latitude, args.loc_longitude) {
        (Some(latitude), Some(longitude)) => Some(recording::RecordingLocation {
            latitude,
            longitude,
            elevation: args.loc_elevation,
            accuracy: args.loc_accuracy,
        }),
        _ => None,
    };
    TauriGuanoParams {
        connection_type,
        location,
        device_make: args.device_make,
        device_model: args.device_model,
        mic_name,
        mic_make,
        app_version: args.app_version,
        is_mobile: cfg!(target_os = "android"),
        preroll_secs: (buffer.preroll_seeded > 0 && buffer.sample_rate > 0)
            .then(|| buffer.preroll_seeded as f64 / buffer.sample_rate as f64),
        lost: stopped.lost,
    }
}

/// What [`save`] gives.
struct Saved {
    result: RecordingResult,
    /// The samples, interleaved, of a recording that was in memory.
    samples: Vec<f32>,
    /// The `.part` file of a recording whose copy in shared storage is hidden
    /// until the page finishes its entry there ([`KeptParts`]).
    part: Option<FinishedPart>,
}

/// Saves a stopped recording as [`StopPlan`] says. `folders` gives the folders
/// to try for a plan that writes a file, when it does not go to shared storage.
/// `shared_hidden`: see [`StopRecordingArgs`].
fn save(
    stopped: Stopped,
    params: &TauriGuanoParams,
    shared_hidden: bool,
    folders: impl FnOnce(StopPlan) -> Result<Vec<PathBuf>, String>,
) -> Result<Saved, String> {
    let Stopped {
        mut buffer,
        writer,
        mut shared_fd,
        ended,
        lost,
    } = stopped;
    let plan = recording::stop_plan(writer.is_some(), buffer.to_memory);
    let num_samples = buffer.total_samples;
    let sample_rate = buffer.sample_rate;
    let mut result = RecordingResult {
        filename: String::new(),
        saved_path: String::new(),
        sample_rate,
        bits_per_sample: buffer.write_format.bits_per_sample(),
        is_float: buffer.write_format.is_float(),
        duration_secs: num_samples as f64 / sample_rate as f64,
        num_samples: num_samples as u64,
        channels: buffer.channels,
        has_memory_samples: false,
        file_size_bytes: 0,
        mic: Some(recording::guano_mic(params)),
        preroll_frames: buffer.preroll_seeded,
        kept_part: None,
        lost,
    };

    // Named for when the recording began, the time its GUANO timestamp gives
    // and the name the app shows while recording.
    let name = recording::recording_file_name(&recording::recording_start(
        &ended,
        sample_rate,
        num_samples,
    ));
    let guano =
        || recording::build_tauri_guano(sample_rate, num_samples, &name, &ended, params).to_text();

    let mut kept_part = None;
    let samples = match writer {
        Some(writer) => {
            let last_bytes = recovery::drain_buffer_bytes(&mut buffer);
            let part = recovery::finalize_in_place_and_take(writer, &last_bytes, &guano())
                .map_err(|e| format!("recovery finalize failed: {e}"))?;
            result.file_size_bytes = part.path.metadata().map_or(0, |m| m.len());
            if let Some(fd) = shared_fd.take() {
                crate::cmd_mic::stream_finalized_to_shared_fd(&part.path, fd)
                    .map_err(|e| format!("recovery: copy to shared fd: {e}"))?;
                if shared_hidden {
                    kept_part = Some(part);
                } else {
                    let _ = std::fs::remove_file(&part.path);
                }
                (result.filename, result.saved_path) = (name, SHARED_PATH.into());
            } else {
                let path = save_folder::place_in(&folders(plan)?, &part.path, &name)?;
                result.saved_path = path.to_string_lossy().to_string();
                result.filename = save_folder::file_name_of(&path, name);
            }
            Vec::new()
        }
        // Any shared-storage file is closed unwritten (the app asks for none).
        None if plan == StopPlan::KeepInMemory => recording::memory_samples(&buffer),
        None => {
            let mut wav = recording::encode_native_wav(&buffer)?;
            oversample_core::audio::guano::append_guano_chunk(&mut wav, &guano());
            result.file_size_bytes = wav.len() as u64;
            if let Some(fd) = shared_fd.take() {
                recording::write_wav_to_fd(fd, &wav)?;
                (result.filename, result.saved_path) = (name, SHARED_PATH.into());
            } else {
                let path = save_folder::write_in(&folders(plan)?, &name, &wav)?;
                result.saved_path = path.to_string_lossy().to_string();
                result.filename = save_folder::file_name_of(&path, name);
            }
            recording::get_samples_f32(&buffer)
        }
    };
    result.has_memory_samples = !samples.is_empty();
    Ok(Saved {
        result,
        samples,
        part: kept_part,
    })
}

/// The `.part` files of recordings copied to Android's shared storage, each kept
/// until the page has made the copy visible. A page that was left or reloaded
/// during the save never does: recovery then takes the file.
#[derive(Clone, Default)]
pub struct KeptParts(Arc<Mutex<Kept>>);

#[derive(Default)]
struct Kept {
    /// Counts the pages that were loaded.
    page: u64,
    /// By file name.
    parts: BTreeMap<String, FinishedPart>,
}

impl KeptParts {
    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The number of the page that is open.
    pub fn page(&self) -> u64 {
        self.kept().page
    }

    /// A page has loaded. The files kept for the one before are free for
    /// recovery. Returns the new page's number.
    pub fn new_page(&self) -> u64 {
        let mut kept = self.kept();
        kept.parts.clear();
        kept.page += 1;
        kept.page
    }

    /// Keeps `part` for `page`. Returns the name for [`shared_copy_is_visible`],
    /// or `None` when another page has loaded since: recovery can have the file.
    fn keep(&self, page: u64, part: FinishedPart) -> Option<String> {
        let mut kept = self.kept();
        if kept.page != page {
            return None;
        }
        let name = part.path.file_name()?.to_string_lossy().to_string();
        kept.parts.insert(name.clone(), part);
        Some(name)
    }

    fn delete(&self, name: &str) {
        let part = self.kept().parts.remove(name);
        if let Some(part) = part {
            let _ = std::fs::remove_file(&part.path);
        }
    }
}

/// The page has made a recording's copy in shared storage visible: deletes its
/// `.part` file, `RecordingResult::kept_part`.
#[tauri::command]
pub fn shared_copy_is_visible(kept: tauri::State<'_, KeptParts>, part: String) {
    kept.delete(&part);
}

/// The longest wait for a recording that is being saved.
pub const SAVE_LIMIT: Duration = Duration::from_secs(10 * 60);

/// Counts the recordings that are being saved, so that the app can wait for
/// them before it ends.
#[derive(Clone, Default)]
pub struct Saves(Arc<SaveCount>);

#[derive(Default)]
struct SaveCount {
    under_way: Mutex<usize>,
    one_ended: Condvar,
}

/// One recording being saved, until it is dropped.
struct SaveUnderWay(Saves);

impl Saves {
    fn begin(&self) -> SaveUnderWay {
        *self.count() += 1;
        SaveUnderWay(self.clone())
    }

    fn count(&self) -> std::sync::MutexGuard<'_, usize> {
        self.0.under_way.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits until nothing is being saved, for `limit` at most. False: the limit
    /// ended the wait.
    pub fn wait(&self, limit: Duration) -> bool {
        self.0
            .one_ended
            .wait_timeout_while(self.count(), limit, |n| *n > 0)
            .is_ok_and(|(_, waited)| !waited.timed_out())
    }
}

impl Drop for SaveUnderWay {
    fn drop(&mut self) {
        *self.0.count() -= 1;
        self.0 .0.one_ended.notify_all();
    }
}

/// Stops the recording of the cpal or USB mic and saves it.
#[tauri::command]
pub async fn stop_recording(
    app: tauri::AppHandle,
    mic: tauri::State<'_, MicMutex>,
    usb: tauri::State<'_, UsbStreamMutex>,
    saves: tauri::State<'_, Saves>,
    recorded: tauri::State<'_, RecordedMemoryMutex>,
    kept: tauri::State<'_, KeptParts>,
    args: StopRecordingArgs,
) -> Result<RecordingResult, String> {
    let (stopped, mic_fields) = match args.source {
        RecordingSource::Cpal => {
            let mic = mic.lock().map_err(|e| e.to_string())?;
            let m = mic.as_ref().ok_or("Microphone not open")?;
            (
                take(args.source, &m.is_recording, &m.buffer, &m.recovery)?,
                recording::guano_mic_fields(m.source.as_ref(), crate::cmd_mic::cpal_host_name()),
            )
        }
        RecordingSource::Usb => {
            let usb = usb.lock().map_err(|e| e.to_string())?;
            let s = usb.as_ref().ok_or("USB stream not open")?;
            (
                take(args.source, &s.is_recording, &s.buffer, &s.recovery)?,
                crate::usb_audio::guano_mic_fields(s),
            )
        }
    };
    let shared_hidden = args.shared_hidden;
    let params = guano_params(args, mic_fields, &stopped);
    let (kept, page) = (kept.inner().clone(), kept.page());
    let under_way = saves.begin();
    let saved = tauri::async_runtime::spawn_blocking(move || {
        // Dropped last: recovery starts when the last save ends, and by then the
        // `.part` file is either kept or free.
        let _under_way = under_way;
        let mut saved = save(stopped, &params, shared_hidden, |plan| match plan {
            StopPlan::FinishStreamedFile => save_folder::dirs(&app),
            _ => save_folder::app_data_dirs(&app),
        })?;
        saved.result.kept_part = saved.part.take().and_then(|part| kept.keep(page, part));
        Ok::<_, String>(saved)
    })
    .await
    .map_err(|e| format!("Couldn't save the recording: {e}"))??;
    *recorded.lock().map_err(|e| e.to_string())? = saved.samples;
    Ok(saved.result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::NativeSampleFormat;
    use oversample_core::audio::wav::{parse_wav_header, WRITE_HEADER_LEN};
    use std::path::Path;

    const RATE: u32 = 1000;

    /// An empty folder in the system temp folder, deleted when dropped.
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "oversample-stop-test-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        /// The number of `.part`, `.lock` and `.meta.json` files.
        fn parts(&self) -> usize {
            let Ok(files) = std::fs::read_dir(recovery::recovery_dir(&self.0)) else {
                return 0;
            };
            files.count()
        }
        /// Recovers as a page does when it loads. Returns the number of files.
        fn recover(&self) -> usize {
            let folder = recovery::recordings_dir(&self.0);
            recovery::recover_leftover_recordings(&self.0, &[folder]).len()
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An open 16-bit mic that records.
    struct Mic {
        is_recording: AtomicBool,
        buffer: Mutex<RecordingBuffer>,
        recovery: RecoveryHandle,
    }
    impl Mic {
        fn new(to_memory: bool) -> Self {
            let mut buffer = RecordingBuffer::new(NativeSampleFormat::I16, RATE, 1);
            buffer.to_memory = to_memory;
            Self {
                is_recording: AtomicBool::new(true),
                buffer: Mutex::new(buffer),
                recovery: RecoveryHandle::default(),
            }
        }
        /// Streams to a `.part` file, as a "To file" recording does.
        fn streamed(dir: &TempDir) -> Self {
            let mic = Self::new(false);
            let args = recovery::StartArgs {
                filename: None,
                connection_type: None,
                mic_name: None,
                mic_make: None,
                device_make: None,
                device_model: None,
                app_version: None,
                loc_latitude: None,
                loc_longitude: None,
                loc_elevation: None,
                loc_accuracy: None,
                enable_recovery: Some(true),
            };
            let (name, format) = ("batcap_test.wav", NativeSampleFormat::I16);
            let meta = recovery::build_meta(&args, name, format, RATE, 1);
            let writer = recovery::create(&dir.0, name, format, RATE, 1, &meta).unwrap();
            *mic.recovery.writer.lock().unwrap() = Some(writer);
            mic
        }
        fn hears(&self, samples: &[i16]) {
            let recording = self.is_recording.load(Ordering::Relaxed);
            self.buffer.lock().unwrap().push_i16(samples, recording);
        }
        /// What the emitter thread does every 240 ms.
        fn flush(&self) {
            let mut writer = self.recovery.writer.lock().unwrap();
            let bytes = recovery::drain_buffer_bytes(&mut self.buffer.lock().unwrap());
            writer.as_mut().unwrap().append_bytes(&bytes).unwrap();
        }
        fn stop(&self) -> Result<Stopped, String> {
            take(
                RecordingSource::Usb,
                &self.is_recording,
                &self.buffer,
                &self.recovery,
            )
        }
    }

    fn params(stopped: &Stopped) -> TauriGuanoParams {
        let args = StopRecordingArgs {
            source: RecordingSource::Usb,
            shared_hidden: true,
            loc_latitude: Some(-37.8),
            loc_longitude: Some(144.9),
            loc_elevation: None,
            loc_accuracy: None,
            device_make: None,
            device_model: None,
            app_version: "1.2.3".into(),
        };
        let mic = (
            Some("USB (UAC2)".to_string()),
            Some("Bat USB mic".to_string()),
            None,
        );
        guano_params(args, mic, stopped)
    }

    /// The samples and the GUANO text of a saved 16-bit file.
    fn read(path: &str) -> (Vec<i16>, String) {
        let bytes = std::fs::read(path).unwrap();
        let header = parse_wav_header(&bytes).unwrap();
        assert!(
            header.details.notes.is_empty(),
            "{:?}",
            header.details.notes
        );
        let data = &bytes[WRITE_HEADER_LEN..][..header.data_size as usize];
        let samples = data
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        (samples, header.guano.unwrap().to_text())
    }

    fn saved_whole(result: &RecordingResult, expected: &[i16]) {
        let (samples, guano) = read(&result.saved_path);
        assert_eq!(samples, expected);
        assert!(guano.contains("Bat USB mic"), "{guano}");
        assert!(guano.contains("-37.8"), "{guano}");
        assert_eq!(result.num_samples, expected.len() as u64);
        assert_eq!(
            result.file_size_bytes,
            Path::new(&result.saved_path).metadata().unwrap().len()
        );
        assert!(result.saved_path.ends_with(&result.filename));
        assert!(result.filename.starts_with("batcap_2"));
    }

    #[test]
    fn a_streamed_recording_has_its_last_samples_and_leaves_no_part_file() {
        let dir = TempDir::new("streamed");
        let mic = Mic::streamed(&dir);
        mic.hears(&[1, 2, 3]);
        mic.flush();
        mic.hears(&[4, 5]);
        let stopped = mic.stop().unwrap();
        // The mic goes on: this sound is after the recording.
        mic.hears(&[6, 7]);
        let params = params(&stopped);
        let Saved {
            result,
            samples,
            part,
        } = save(stopped, &params, false, |plan| {
            assert_eq!(plan, StopPlan::FinishStreamedFile);
            Ok(vec![dir.0.join("saved")])
        })
        .unwrap();
        saved_whole(&result, &[1, 2, 3, 4, 5]);
        assert!(!result.has_memory_samples && samples.is_empty() && part.is_none());
        assert_eq!(dir.parts(), 0);
    }

    #[test]
    fn a_recording_is_named_for_when_it_began() {
        use chrono::TimeZone;
        let dir = TempDir::new("name");
        let mic = Mic::streamed(&dir);
        mic.hears(&[1; 90 * RATE as usize]);
        let mut stopped = mic.stop().unwrap();
        stopped.ended = Local.with_ymd_and_hms(2026, 12, 11, 21, 4, 0).unwrap();
        let params = params(&stopped);
        let saved = save(stopped, &params, false, |_| Ok(vec![dir.0.clone()])).unwrap();
        assert_eq!(saved.result.filename, "batcap_20261211_210230.wav");
        let (_, guano) = read(&saved.result.saved_path);
        assert!(guano.contains("2026-12-11T21:02:30"), "{guano}");
    }

    /// The sound stops for 2 s in the middle of a recording. The page and the
    /// file's metadata say so.
    #[test]
    fn missing_sound_is_in_the_result_and_in_the_metadata() {
        let dir = TempDir::new("lost");
        for (source, key) in [
            (RecordingSource::Cpal, "Oversample|Audio|Lost in audio system"),
            (RecordingSource::Usb, "Oversample|Audio|Lost over USB"),
        ] {
            let mic = Mic::streamed(&dir);
            mic.hears(&[1, 2, 3]);
            {
                let mut buffer = mic.buffer.lock().unwrap();
                buffer.loss = Default::default();
                let start = now_ms() - 12_000.0;
                for i in 1..=100 {
                    let late = if i > 50 { 2000.0 } else { 0.0 };
                    let at = start + f64::from(i) * 100.0 + late;
                    buffer.loss.block(100, RATE, at);
                }
            }
            let stopped = take(source, &mic.is_recording, &mic.buffer, &mic.recovery).unwrap();
            let params = params(&stopped);
            let saved = save(stopped, &params, false, |_| Ok(vec![dir.0.clone()])).unwrap();
            let lost = saved.result.lost.unwrap();
            assert_eq!((lost.source, lost.mic_stopped), (source, false));
            assert!((lost.secs - 2.0).abs() < 0.05, "{lost:?}");
            let (_, guano) = read(&saved.result.saved_path);
            assert!(guano.contains(&format!("{key}: 2.0\n")), "{guano}");
        }
    }

    #[test]
    fn a_whole_recording_says_nothing_of_missing_sound() {
        let dir = TempDir::new("whole");
        let mic = Mic::streamed(&dir);
        mic.hears(&[1, 2, 3]);
        let stopped = mic.stop().unwrap();
        let params = params(&stopped);
        let saved = save(stopped, &params, false, |_| Ok(vec![dir.0.clone()])).unwrap();
        assert_eq!(saved.result.lost, None);
        let (_, guano) = read(&saved.result.saved_path);
        assert!(!guano.contains("Lost"), "{guano}");
    }

    /// The mic is unplugged during a recording, and the page's stop comes 12 s later.
    /// The recording ends when the mic is unplugged, with all its sound.
    #[test]
    fn a_recording_ends_when_its_mic_is_disconnected() {
        let dir = TempDir::new("unplugged");
        for to_memory in [false, true] {
            let mic = if to_memory {
                Mic::new(true)
            } else {
                Mic::streamed(&dir)
            };
            mic.hears(&[1, 2, 3]);
            let unplugged = now_ms() - 12_000.0;
            mic.buffer.lock().unwrap().loss = Default::default();
            for i in 1..=50 {
                let at = unplugged - 5000.0 + f64::from(i) * 100.0;
                mic.buffer.lock().unwrap().loss.block(100, RATE, at);
            }
            recording::end_with_mic(&mic.is_recording, &AtomicBool::new(false), &mic.buffer);
            // The sound server sends another mic's sound.
            mic.hears(&[4, 5]);
            let source = RecordingSource::Cpal;
            let stopped = take(source, &mic.is_recording, &mic.buffer, &mic.recovery).unwrap();
            let ago = (Local::now() - stopped.ended).num_milliseconds();
            assert!((11_900..13_000).contains(&ago), "{ago}");
            let params = params(&stopped);
            let saved = save(stopped, &params, false, |_| Ok(vec![dir.0.clone()])).unwrap();
            assert_eq!(saved.result.lost, None);
            assert_eq!(saved.result.num_samples, 3);
            if to_memory {
                assert_eq!(saved.samples.len(), 3);
            } else {
                let (samples, guano) = read(&saved.result.saved_path);
                assert_eq!(samples, [1, 2, 3]);
                assert!(!guano.contains("Lost"), "{guano}");
            }
        }
    }

    /// Saves a recording of `samples` to a shared-storage file, as on Android.
    #[cfg(unix)]
    fn save_shared(dir: &TempDir, samples: &[i16], hidden: bool) -> Option<FinishedPart> {
        use std::os::unix::io::IntoRawFd;
        let shared = dir.0.join("shared.wav");
        let mic = Mic::streamed(dir);
        mic.hears(samples);
        let fd = std::fs::File::create(&shared).unwrap().into_raw_fd();
        mic.buffer.lock().unwrap().shared_fd = Some(fd);
        let stopped = mic.stop().unwrap();
        let params = params(&stopped);
        let saved = save(stopped, &params, hidden, |_| panic!("asked for a folder")).unwrap();
        assert_eq!(saved.result.saved_path, SHARED_PATH);
        assert!(saved.result.filename.starts_with("batcap_2"));
        assert_eq!(read(shared.to_str().unwrap()).0, samples);
        saved.part
    }

    #[cfg(unix)]
    #[test]
    fn a_recording_in_shared_storage_stays_until_its_copy_is_visible() {
        let dir = TempDir::new("shared");
        let kept = KeptParts::default();
        let part = save_shared(&dir, &[1, 2, 3], true).unwrap();
        let name = kept.keep(kept.page(), part).unwrap();
        assert_eq!(dir.recover(), 0, "the page is still there");
        kept.delete("batcap_another.wav.part");
        assert_eq!(dir.parts(), 2, "the copy of another recording is visible");
        kept.delete(&name);
        assert_eq!(dir.parts(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_recording_in_shared_storage_is_recovered_by_the_next_page() {
        let dir = TempDir::new("shared-reload");
        let kept = KeptParts::default();
        // The page was reloaded after the save ended, and then during a save.
        let part = save_shared(&dir, &[1, 2, 3], true).unwrap();
        kept.keep(kept.page(), part).unwrap();
        kept.new_page();
        assert_eq!(dir.recover(), 1);
        let part = save_shared(&dir, &[4, 5], true).unwrap();
        let page = kept.page();
        kept.new_page();
        assert!(kept.keep(page, part).is_none());
        assert_eq!(dir.recover(), 1);
        assert_eq!(dir.parts(), 0);
    }

    /// Before Android 10 the copy is an ordinary file.
    #[cfg(unix)]
    #[test]
    fn a_recording_whose_shared_copy_is_visible_at_once_is_not_kept() {
        let dir = TempDir::new("shared-visible");
        assert!(save_shared(&dir, &[1, 2, 3], false).is_none());
        assert_eq!(dir.parts(), 0);
    }

    #[test]
    fn a_recording_that_could_not_be_streamed_is_written_from_memory() {
        let dir = TempDir::new("from-memory");
        let mic = Mic::new(false);
        mic.hears(&[100, -200, 300]);
        let stopped = mic.stop().unwrap();
        let params = params(&stopped);
        let Saved {
            result, samples, ..
        } = save(stopped, &params, false, |plan| {
            assert_eq!(plan, StopPlan::WriteFileFromMemory);
            Ok(vec![dir.0.clone()])
        })
        .unwrap();
        saved_whole(&result, &[100, -200, 300]);
        assert!(result.has_memory_samples);
        assert_eq!(samples, [100, -200, 300].map(|s| s as f32 / 32768.0));
    }

    #[test]
    fn a_to_memory_recording_writes_no_file() {
        let mic = Mic::new(true);
        mic.hears(&[100, -200, 300]);
        let stopped = mic.stop().unwrap();
        let params = params(&stopped);
        let Saved {
            result, samples, ..
        } = save(stopped, &params, false, |_| panic!("asked for a folder")).unwrap();
        assert_eq!(
            (result.saved_path.as_str(), result.file_size_bytes),
            ("", 0)
        );
        assert!(result.has_memory_samples);
        assert_eq!(samples, [100, -200, 300].map(|s| s as f32 / 32768.0));
        assert_eq!(result.mic.unwrap().name.as_deref(), Some("Bat USB mic"));
    }

    #[test]
    fn a_recording_with_no_samples_is_an_error_and_leaves_no_part_file() {
        let dir = TempDir::new("empty");
        let mic = Mic::streamed(&dir);
        assert!(mic.stop().is_err());
        assert_eq!(dir.parts(), 0);
    }

    #[test]
    fn the_next_recording_starts_with_none_of_the_last_one() {
        let mic = Mic::new(true);
        mic.hears(&[1, 2, 3]);
        let first = mic.stop().unwrap();
        mic.hears(&[8, 9]); // Listening between the two: the pre-roll.
        mic.buffer.lock().unwrap().seed_preroll(1);
        mic.is_recording.store(true, Ordering::Relaxed);
        mic.hears(&[10]);
        let second = mic.stop().unwrap();
        assert_eq!(first.buffer.samples_i16, [1, 2, 3]);
        assert_eq!(second.buffer.samples_i16, [9, 10]);
        assert_eq!(second.buffer.total_samples, 2);
        assert_eq!(
            (first.buffer.preroll_seeded, second.buffer.preroll_seeded),
            (0, 1)
        );
    }

    #[test]
    fn recovery_leaves_a_recording_in_use_alone() {
        let dir = TempDir::new("in-use");
        let mic = Mic::streamed(&dir);
        mic.hears(&[1, 2, 3]);
        mic.flush();
        assert_eq!(dir.recover(), 0, "while it records");
        let stopped = mic.stop().unwrap();
        let params = params(&stopped);
        let failed = save(stopped, &params, false, |_| {
            assert_eq!(dir.recover(), 0, "while its file is moved");
            Err("no folder".into())
        });
        assert!(failed.is_err());
        assert_eq!(dir.recover(), 1, "after a failed save");
    }

    #[test]
    fn a_recording_whose_page_is_gone_is_recovered_whole() {
        let dir = TempDir::new("left");
        let mic = Mic::streamed(&dir);
        mic.hears(&[1, 2, 3]);
        mic.flush();
        mic.hears(&[4, 5]);
        leave_for_recovery(&mic.is_recording, &mic.buffer, &mic.recovery);
        mic.hears(&[6, 7]);
        let folder = recovery::recordings_dir(&dir.0);
        let recovered = recovery::recover_leftover_recordings(&dir.0, &[folder]);
        assert_eq!(recovered.len(), 1);
        assert_eq!(read(&recovered[0].path).0, [1, 2, 3, 4, 5]);
        assert_eq!(dir.parts(), 0);
        // Closing the mic again, or with no recording running, does nothing.
        leave_for_recovery(&mic.is_recording, &mic.buffer, &mic.recovery);
        assert_eq!(dir.parts(), 0);
    }

    #[test]
    fn waiting_ends_when_the_last_save_ends() {
        let saves = Saves::default();
        assert!(saves.wait(Duration::ZERO), "nothing is saved");
        let first = saves.begin();
        let second = saves.begin();
        drop(first);
        assert!(!saves.wait(Duration::from_millis(20)), "one is left");
        let waiting = {
            let saves = saves.clone();
            std::thread::spawn(move || saves.wait(Duration::from_secs(60)))
        };
        std::thread::sleep(Duration::from_millis(50));
        drop(second);
        assert!(waiting.join().unwrap(), "the time limit ended the wait");
    }
}
