use crate::audio::guano::LostIn;
use crate::audio::live_recompute::{ColumnKind, Recompute};
use crate::audio::long_recording::{LongFile, StoredRecording, StoredSound};
use crate::audio::long_recovery::{About, Recovered};
use crate::audio::unsaved_list;
use crate::audio::mic_backend::{trim_live_samples, with_live_samples, WebRecordingMeta};
use crate::audio::source::{AudioSource, InMemorySource, TimelineAudioSource};
use crate::audio::streaming_source::FileHandle;
use crate::audio::wav::WavWriteFormat;
use crate::cloud::recordings::{self, ForDrive};
use crate::dsp::fft::{
    compute_centred_stft_columns, compute_preview, compute_spectrogram_partial,
    compute_stft_columns,
};
use crate::dsp::resonators::{
    adaptive_fast_bw, adaptive_tonal_fft, apply_adaptive_blend, bandwidth_without_gaps,
    hold_to_ffts, live_clean_fft, middle_bandwidth_hz, warmup_samples, ResonatorAlphaMode,
    ResonatorGrid, ResonatorHybridMode, StreamingResonators,
};
use crate::file_status::FileStatus;
use crate::live_state::{BeingSavedMark, EntryPart, LiveViewMark};
use crate::opfs_audio::{keep_copy_for_entry, keep_for_entry, StoredFiles};
use crate::record_to::{self, AtStop, RecordTo};
use crate::state::store_fields::*;
use crate::state::MainView;
use crate::state::{file_with_id, AppState, LoadedFile};
use crate::types::{AudioData, AudioFormat, FileMetadata, SpectrogramData};
use leptos::prelude::*;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// FFT and hop sizes for live waterfall rendering.
/// FFT=1024 gives 513 frequency bins for good resolution; hop=256 for smooth scrolling.
const LIVE_FFT: usize = 1024;
const LIVE_HOP: usize = 256;

/// Config key for the persistent live resonator bank: (sample_rate, fft, hop,
/// bandwidth bits, alpha-mode, Q bits, layout, viewport-range bits, density
/// bits). A change rebuilds the bank.
type ResoKey = (u32, usize, usize, u32, u8, u32, u8, Option<(u32, u32)>, u32);

/// What a save needs to know about the recording that has just stopped, read
/// from the app's state at the stop. Monitor or Record pressed during the save can
/// change all of it there.
pub(crate) struct StoppedRecording {
    /// Id of the recording's entry in the file list. `None`: it has no entry.
    entry: Option<u64>,
    /// Frames of pre-roll at the start of the recording.
    preroll_samples: usize,
    /// See `MicState::pending_shared_uri`.
    shared_uri: Option<String>,
    /// The recording was made "To memory". Native mics only.
    to_memory: bool,
    /// It was made in memory, and has to be written to a file
    /// (`record_to::needs_file`). Dropped when it is.
    file_write: Option<FileWriteMark>,
    for_drive: ForDrive,
    /// `MicState::processing_gen` of the recording's live view.
    live_gen: u32,
    /// The times stored on the entry in its live view's seconds. `None`: the
    /// recording had no live view, or where it started in it is not known.
    times: Option<crate::live_times::StoppedTimes>,
    /// Kept until the recording's entry shows the saved recording.
    _saving: Option<SavingMark>,
    _being_saved: Option<BeingSavedMark>,
    _live_view: Option<LiveViewMark>,
    /// Recovered after the app stopped, not recorded now.
    recovered: bool,
    /// It is opened from the list of unsaved recordings
    /// ([`crate::audio::unsaved_list`]): the id of its entry, and whether it becomes the
    /// open file.
    listed: Option<(u64, bool)>,
    /// It is a sound that was kept while monitoring ([`save_clip`]).
    clip: Option<ClipFacts>,
}

/// A short sound of the live mic that becomes a recording of its own.
pub(crate) struct Clip {
    /// Mono, 16 bits.
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub facts: ClipFacts,
}

/// What is known of a [`Clip`] besides its sound.
#[derive(Clone)]
pub(crate) struct ClipFacts {
    /// When it began (ms since 1970).
    pub started_ms: f64,
    /// The start of its file name, before the date and time. The Files list cuts
    /// off the end of a long name.
    pub name_start: String,
    /// More GUANO fields.
    pub guano: Vec<(&'static str, String)>,
}

/// Counts a recording in `MicState::file_writes` until it is dropped.
struct FileWriteMark(AppState);

impl FileWriteMark {
    fn new(state: &AppState) -> Self {
        state.mic.file_writes().update(|n| *n += 1);
        Self(*state)
    }
}

impl Drop for FileWriteMark {
    fn drop(&mut self) {
        let writes = self.0.mic.file_writes();
        writes.update(|n| *n = n.saturating_sub(1));
    }
}

/// The place in the file list for a recording whose save has finished.
enum SavedPlace {
    /// Its own entry, now at this position.
    Entry(usize),
    /// It has no entry yet.
    New,
    /// Its entry was closed during the save.
    Closed,
}

impl StoppedRecording {
    /// The recording in the live entry. Its pre-roll length is taken out of the
    /// state, so that the next recording starts with none.
    pub(crate) fn take(
        state: &AppState,
        at_stop: AtStop,
        being_saved: Option<BeingSavedMark>,
        live_view: Option<LiveViewMark>,
        times: Option<crate::live_times::StoppedTimes>,
    ) -> Self {
        let entry = state.live_entry_untracked();
        let preroll_samples = state.mic.preroll_samples().get_untracked();
        if preroll_samples > 0 {
            state.mic.preroll_samples().set(0);
        }
        let to_memory = state.recording_to_memory_untracked();
        let needs_file = record_to::needs_file(at_stop.to, to_memory, state.is_tauri);
        Self {
            entry,
            preroll_samples,
            shared_uri: state.mic.pending_shared_uri().get_untracked(),
            to_memory,
            file_write: needs_file.then(|| FileWriteMark::new(state)),
            for_drive: at_stop.for_drive,
            live_gen: state.mic.processing_gen().get_untracked(),
            times,
            _saving: entry.map(|id| SavingMark::new(*state, id)),
            _being_saved: being_saved,
            _live_view: live_view,
            recovered: false,
            listed: None,
            clip: None,
        }
    }

    /// A recording of an earlier page, which has no entry.
    fn recovered() -> Self {
        Self {
            entry: None,
            preroll_samples: 0,
            shared_uri: None,
            to_memory: false,
            file_write: None,
            for_drive: recordings::choice_now(),
            // That of no live view.
            live_gen: u32::MAX,
            times: None,
            _saving: None,
            _being_saved: None,
            _live_view: None,
            recovered: true,
            listed: None,
            clip: None,
        }
    }

    /// `clip`, kept as the Record menu's choice `at` says. In the apps it is
    /// written to a file, except with "To memory".
    fn of_clip(state: &AppState, clip: ClipFacts, at: AtStop) -> Self {
        let to_file = state.is_tauri && at.to != RecordTo::Memory;
        Self {
            file_write: to_file.then(|| FileWriteMark::new(state)),
            for_drive: at.for_drive,
            recovered: false,
            clip: Some(clip),
            ..Self::recovered()
        }
    }

    fn place(&self, state: &AppState) -> SavedPlace {
        match self.entry {
            None => SavedPlace::New,
            Some(id) => match state.file_idx_for_id(id) {
                Some(idx) => SavedPlace::Entry(idx),
                None => SavedPlace::Closed,
            },
        }
    }

    /// The recording is no longer the live entry. A live session that began
    /// since the stop keeps its own.
    fn end_live(&self, state: &AppState) {
        let live = state.live_entry_untracked();
        if live.is_some() && live == self.entry {
            crate::live_state::set_entry(state, None);
        }
    }

    /// The entry has just been given the saved sound, `duration` seconds long:
    /// the times stored on it in its live view's seconds are moved to the
    /// file's ([`crate::live_times`]), its live picture is cleared, and playback
    /// of it goes on in the saved sound. Run in the same task step as the
    /// entry's update. Returns whether it has annotations, to be saved again.
    fn entry_has_sound(&self, state: &AppState, duration: f64) -> bool {
        if let Some(times) = &self.times {
            times.entry_has_sound(*state, duration);
        }
        clear_live_picture(state, self.live_gen);
        if let Some(id) = self.entry {
            crate::audio::playback::go_on_in_saved_sound(state, id);
        }
        self.entry.is_some_and(|id| {
            state.file_idx_for_id(id).is_some()
                && state
                    .annotations
                    .store()
                    .with_untracked(|store| store.get(id).is_some())
        })
    }

    /// Takes the recording's entry out of the file list, if it is still there.
    fn remove_entry(&self, state: &AppState) {
        if let SavedPlace::Entry(idx) = self.place(state) {
            crate::components::file_sidebar::files_panel::remove_file_at(state, idx);
        }
    }
}

/// Clears the live picture of the session `gen`: its waterfall, the number of
/// its columns the main view draws, its scroll target and, when no sound comes
/// in, the live ring. A session that began since keeps its own.
pub(crate) fn clear_live_picture(state: &AppState, gen: u32) {
    if state.mic.processing_gen().get_untracked() != gen {
        return;
    }
    crate::canvas::live_waterfall::clear();
    if !state.sound_in_untracked() {
        crate::audio::mic_backend::clear_live_ring(state.is_tauri);
    }
    state.mic.live_data_cols().set(0);
    state.mic.recording_target_scroll().set(0.0);
    state
        .viewmode
        .tile_ready_signal()
        .update(|n| *n = n.wrapping_add(1));
}

/// Opens the entry at `idx` in the views. An open timeline is closed, as when the
/// entry is clicked in the Files list.
pub(crate) fn open_entry(state: &AppState, idx: usize) {
    if state.timeline.active().with_untracked(Option::is_some) {
        crate::timeline::close(state);
    }
    state.library.current_index().set(Some(idx));
}

/// Marks a file as being saved (its Save button is busy) until it is dropped.
struct SavingMark {
    state: AppState,
    id: u64,
}

impl SavingMark {
    fn new(state: AppState, id: u64) -> Self {
        state.library.saving_recordings().update(|ids| ids.push(id));
        Self { state, id }
    }
}

impl Drop for SavingMark {
    fn drop(&mut self) {
        self.state
            .library
            .saving_recordings()
            .update(|ids| ids.retain(|&id| id != self.id));
    }
}

/// Removes the entry of a recording that the mic gave no sound for. Sound that the entry
/// has is Monitor's, from before the recording.
pub(crate) fn remove_recording_without_sound(state: &AppState, stopped: StoppedRecording) {
    stopped.end_live(state);
    stopped.remove_entry(state);
}

/// Clean up the live recording file when finalization fails (empty samples,
/// command error, etc.).  If the file has no audio data and no preview,
/// removes it entirely.  Otherwise it stays.
pub(crate) fn cleanup_failed_recording(state: &AppState, stopped: StoppedRecording) {
    stopped.end_live(state);
    let SavedPlace::Entry(idx) = stopped.place(state) else {
        return;
    };
    let is_empty = state.library.files().with_untracked(|files| {
        files
            .get(idx)
            .map_or(true, |f| f.audio.samples.is_empty() && f.preview.is_none())
    });
    if is_empty {
        stopped.remove_entry(state);
    } else {
        // The sound that the entry has is in no file, and can still be saved.
        // Not that of a "To file" recording: the entry has only its last
        // seconds, and the native side has been writing all of it to a file.
        let status = if state.is_tauri && !stopped.to_memory {
            FileStatus::Saved
        } else {
            FileStatus::Unsaved
        };
        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(idx) {
                f.status = status;
                // Without the silence before the received sound
                // (`live_view_source`): the entry is a file of its own now.
                let samples = f.audio.samples.clone();
                if f.audio.source.total_samples() != samples.len() as u64 {
                    f.audio.duration_secs = samples.len() as f64 / f.audio.sample_rate as f64;
                    f.audio.source = live_view_source(samples, f.audio.sample_rate, 0);
                }
            }
        });
        show_unsaved_entry(state, idx);
    }
}

/// Gives the entry of the recording that has just stopped all of the sound that
/// has reached the page, for playback until it gets the saved sound. Until now it
/// had the last copy that the live loop made, which can be some seconds old and
/// more than that in a long recording. Does nothing for a "To file" recording
/// ([`EntryPart::LastSeconds`]).
pub(crate) fn give_received_sound(state: &AppState) {
    let Some(id) = state.live_entry_untracked() else {
        return;
    };
    let received = with_live_samples(state.is_tauri, |s| s.len());
    if state.saved_part_untracked(id) != Some(EntryPart::Received) || received == 0 {
        return;
    }
    let starts_at = crate::audio::mic_backend::live_ring_base();
    state.library.files().update(|files| {
        let Some(f) = files.iter_mut().find(|f| f.id == id) else {
            return;
        };
        let rate = f.audio.sample_rate;
        // The old copy goes first, so that a long recording is not in memory
        // once more than before.
        f.audio.samples = Arc::new(Vec::new());
        f.audio.source = live_view_source(f.audio.samples.clone(), rate, 0);
        let samples = Arc::new(with_live_samples(state.is_tauri, <[f32]>::to_vec));
        f.audio.samples = samples.clone();
        f.audio.source = live_view_source(samples, rate, starts_at);
        f.audio.duration_secs = (starts_at + received as u64) as f64 / rate as f64;
    });
}

/// A copy of the live buffer as a source with the times of the live view:
/// `starts_at` is the place of the first sample there. The sound before it is no
/// longer in the buffer, and reads as silence.
fn live_view_source(
    samples: Arc<Vec<f32>>,
    sample_rate: u32,
    starts_at: u64,
) -> Arc<dyn AudioSource> {
    let rate = f64::from(sample_rate);
    let secs = samples.len() as f64 / rate;
    let received = Arc::new(InMemorySource {
        samples,
        raw_samples: None,
        sample_rate,
        channels: 1,
    });
    if starts_at == 0 {
        return received;
    }
    Arc::new(TimelineAudioSource::new(
        vec![(received, starts_at as f64 / rate, secs)],
        sample_rate,
    ))
}

/// Audio with no sound in it yet, at the mic's sample format.
fn no_audio(state: &AppState, sample_rate: u32, format: AudioFormat) -> AudioData {
    let samples: Arc<Vec<f32>> = Arc::new(Vec::new());
    AudioData {
        source: Arc::new(InMemorySource {
            samples: samples.clone(),
            raw_samples: None,
            sample_rate,
            channels: 1,
        }),
        samples,
        sample_rate,
        channels: 1,
        duration_secs: 0.0,
        metadata: FileMetadata {
            file_size: 0,
            format,
            bits_per_sample: state.mic.bits_per_sample().get_untracked(),
            is_float: state.mic.is_float().get_untracked(),
            guano: None,
            data_offset: None,
            data_size: None,
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    }
}

/// A live entry's spectrogram before it has any columns.
fn no_columns(sample_rate: u32) -> SpectrogramData {
    SpectrogramData {
        columns: Arc::new(Vec::new()),
        total_columns: 0,
        freq_resolution: sample_rate as f64 / LIVE_FFT as f64,
        time_resolution: LIVE_HOP as f64 / sample_rate as f64,
        max_freq: sample_rate as f64 / 2.0,
        sample_rate,
    }
}

/// The format a live entry shows: MIC, and REC once it is recorded.
fn live_format(status: FileStatus) -> AudioFormat {
    if status.is_mic_only() {
        AudioFormat::Mic
    } else {
        AudioFormat::Rec
    }
}

/// Gives an entry without sound the sample rate and format of the open mic. It can have
/// been made for another format.
fn use_mic_format(state: &AppState, file: &mut LoadedFile) {
    let sr = state.mic.sample_rate().get_untracked();
    if sr == 0 || !file.audio.samples.is_empty() {
        return;
    }
    file.audio = no_audio(state, sr, live_format(file.status));
    file.spectrogram = no_columns(sr);
}

/// Changes what a live entry is, and the format it shows with it.
fn set_live_status(file: &mut LoadedFile, status: FileStatus) {
    file.status = status;
    file.audio.metadata.format = live_format(status);
}

/// Adds an entry with no sound yet to the file list and makes it the live entry. `opens`:
/// it becomes the open file. Returns its place in the list.
fn add_live_entry(
    state: &AppState,
    name: String,
    sample_rate: u32,
    status: FileStatus,
    opens: bool,
) -> usize {
    let mut file = LoadedFile::new(
        name,
        no_audio(state, sample_rate, live_format(status)),
        no_columns(sample_rate),
        status,
    );
    let mut file_index = 0;
    state.library.files().update(|files| {
        file_index = files.len();
        file.add_order = file_index;
        files.push(file);
    });
    if opens {
        open_entry(state, file_index);
    }
    crate::live_state::set_entry(state, state.file_id_at(file_index));
    if opens {
        set_live_recording_zoom(state, sample_rate);
    }
    file_index
}

/// Create a live LoadedFile at recording start for real-time visualization.
/// Returns the file index where the live file was inserted.
pub(crate) fn start_live_recording(state: &AppState, sample_rate: u32) -> usize {
    add_live_entry(
        state,
        generate_recording_name(),
        sample_rate,
        FileStatus::Unsaved,
        true,
    )
}

/// Create an empty "armed" live document — mic is open and ready, but no
/// streaming has started yet. Lets the user configure HFR mode/range/bandpass
/// before they press Monitor or Record. The file persists in the list until
/// closed, listened-to, or recorded-into. Returns the file index.
pub(crate) fn start_live_armed(state: &AppState, sample_rate: u32) -> usize {
    let file_index = add_live_entry(state, empty_entry_name(), sample_rate, FileStatus::Empty, true);
    // Reset display so the gutter immediately picks up the mic Nyquist.
    state.view.min_display_freq().set(None);
    state.view.max_display_freq().set(None);
    file_index
}

/// Create a transient listening file — appears in the file list, shows the
/// waterfall / waveform, and is auto-removed when listening stops.
/// `opens`: it becomes the open file. Returns the file index.
pub(crate) fn start_live_listening(state: &AppState, sample_rate: u32, opens: bool) -> usize {
    add_live_entry(
        state,
        "Live mic".to_string(),
        sample_rate,
        FileStatus::Listening,
        opens,
    )
}

/// Apply the standard live-recording zoom (~recording_zoom) and reset
/// scroll_offset, for a new live entry and for an armed one that starts.
/// It uses the hop of spawn_live_processing_loop.
pub(crate) fn set_live_recording_zoom(state: &AppState, sample_rate: u32) {
    let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
    let live_time_res = LIVE_HOP as f64 / sample_rate as f64;
    state
        .view
        .zoom_level()
        .set(crate::viewport::recording_zoom(canvas_w, live_time_res));
    state.view.scroll_offset().set(0.0);
}

/// True when `f` is a throwaway live-mic placeholder with no recorded content
/// behind it — an armed doc OR a (possibly stale) listen entry with no sound
/// yet. Such entries are safe to reuse or prune.
pub(crate) fn is_empty_live_placeholder(f: &crate::state::LoadedFile) -> bool {
    f.status.is_mic_only() && f.audio.samples.is_empty()
}

/// True when the file at `idx` is a reusable live-mic placeholder — an armed
/// (idle, empty) doc OR a stale listen entry with no sound. Used to
/// decide whether Monitor/Record/+New can reuse the existing live entry rather
/// than spawning a second one.
pub(crate) fn is_reusable_live_doc(state: &AppState, idx: usize) -> bool {
    state
        .library
        .files()
        .with_untracked(|files| files.get(idx).map_or(false, is_empty_live_placeholder))
}

/// Remove stale, empty live-mic placeholders from the file list, keeping at
/// most the one at `keep_idx` (the active live entry / reuse candidate). This
/// stops the list from accumulating more than one empty "Live mic" / stopped
/// "Live mic" entry. Real recordings and loaded files are never touched
/// (they have samples or a backing file). `current_file_index` is fixed up
/// for the removals, and a removed live entry is no longer live.
pub(crate) fn prune_empty_live_placeholders(state: &AppState, keep_idx: Option<usize>) {
    let (victims, victim_ids): (Vec<usize>, Vec<u64>) =
        state.library.files().with_untracked(|files| {
            files
                .iter()
                .enumerate()
                .filter(|&(i, f)| Some(i) != keep_idx && is_empty_live_placeholder(f))
                .map(|(i, f)| (i, f.id))
                .unzip()
        });
    if victims.is_empty() {
        return;
    }

    // Remove from the back so earlier indices stay valid mid-loop.
    state.library.files().update(|files| {
        for &i in victims.iter().rev() {
            if i < files.len() {
                files.remove(i);
            }
        }
    });

    // How many removed entries sat strictly below `idx` (so it shifts down).
    let below = |idx: usize| victims.iter().filter(|&&v| v < idx).count();
    let new_len = state.library.files().with_untracked(|f| f.len());

    if let Some(c) = state.library.current_index().get_untracked() {
        let moved = c - below(c);
        let now = if victims.contains(&c) {
            // The viewed file itself was pruned — clamp into range.
            crate::closing::nearest_open(*state, moved.min(new_len.max(1) - 1), None)
        } else {
            Some(moved)
        };
        state.library.current_index().set(now);
    }
    for id in victim_ids {
        crate::forget::closed(*state, id);
    }
}

/// Promote an armed live doc to a listening file, without altering the file's
/// position or name. Use only on a file that satisfies `is_reusable_live_doc`.
/// `opens`: it becomes the open file.
pub(crate) fn promote_armed_to_listening(state: &AppState, idx: usize, opens: bool) {
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            set_live_status(f, FileStatus::Listening);
            use_mic_format(state, f);
        }
    });
    if !opens {
        return;
    }
    open_entry(state, idx);
    let sr = state.library.files().with_untracked(|files| {
        files
            .get(idx)
            .map(|f| f.audio.sample_rate)
            .unwrap_or(48_000)
    });
    set_live_recording_zoom(state, sr);
}

/// Promote an armed live doc to a recording file. Renames it to the standard
/// recording filename and resets metadata so the recovery sidecar/wav-part
/// uses the right filename. Use only on a file that satisfies `is_reusable_live_doc`.
///
/// MUST be called BEFORE `mic_backend::start_recording` so the recovery
/// sidecar/.wav.part filename (built by `build_start_recording_args` from the
/// live entry) picks up the new name.
pub(crate) fn promote_armed_to_recording(state: &AppState, idx: usize) {
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            f.name = generate_recording_name();
            set_live_status(f, FileStatus::Unsaved);
            use_mic_format(state, f);
        }
    });
    open_entry(state, idx);
}

/// Roll back a recording-promoted file to its armed state. Used when
/// `start_recording` fails after we've already renamed the armed file.
pub(crate) fn revert_recording_to_armed(state: &AppState, idx: usize) {
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            f.name = empty_entry_name();
            set_live_status(f, FileStatus::Empty);
        }
    });
}

fn is_listening_entry(state: &AppState, idx: usize) -> bool {
    state.library.files().with_untracked(|files| {
        files
            .get(idx)
            .is_some_and(|f| f.status == FileStatus::Listening)
    })
}

/// Convert the transient listening file into an empty "armed" live doc.
/// Keeps the entry in the file list (so the user isn't dropped back into "no
/// file") and resets it to the same shape `start_live_armed` produces, so a
/// subsequent Monitor/Record can reuse it via the armed-doc promotion path.
/// Another file that is open stays open, with its view.
/// No-op if there's no live file or the file isn't a listen entry.
pub(crate) fn convert_listen_to_armed(state: &AppState) {
    let Some(idx) = state.live_index_untracked() else {
        return;
    };
    if !is_listening_entry(state, idx) {
        return;
    }

    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            let sr = f.audio.sample_rate;
            let empty = no_audio(state, sr, live_format(FileStatus::Empty));
            f.name = empty_entry_name();
            set_live_status(f, FileStatus::Empty);
            f.audio.samples = empty.samples;
            f.audio.source = empty.source;
            f.audio.duration_secs = 0.0;
            f.spectrogram = no_columns(sr);
            f.preview = None;
            f.overview_image = None;
            f.wav_markers.clear();
        }
    });

    if (state.current_file_id()).is_none_or(|open| Some(open) == state.live_entry_untracked()) {
        state.library.current_index().set(Some(idx));
        state.view.min_display_freq().set(None);
        state.view.max_display_freq().set(None);
    }
}

/// Remove the transient listening file and fix indices.
pub(crate) fn cleanup_listen_file(state: &AppState) {
    let live_idx = state.live_index_untracked();
    crate::live_state::set_entry(state, None);

    let Some(idx) = live_idx else { return };

    if !is_listening_entry(state, idx) {
        return;
    }

    let closed = state.file_id_at(idx);
    state.library.files().update(|files| {
        if idx < files.len() {
            files.remove(idx);
        }
    });
    if let Some(id) = closed {
        crate::forget::closed(*state, id);
    }

    // A file may have been loaded while listening, putting the transient listen
    // doc mid-list; reconcile the multi-select and the timeline
    // the same way the close-button path does.
    crate::components::file_sidebar::files_panel::reconcile_after_file_removed(state, idx);

    // Fix current_file_index after removal
    let len = state.library.files().with_untracked(|f| f.len());
    match state.library.current_index().get_untracked() {
        Some(ci) if ci == idx => {
            let instead = crate::closing::nearest_open(*state, idx.min(len.max(1) - 1), None);
            state.library.current_index().set(instead);
        }
        Some(ci) if ci > idx => {
            state.library.current_index().set(Some(ci - 1));
        }
        _ => {}
    }
}

/// Rename the listening file to its final `batcap_*.wav` name, keeping the
/// rest of the listening state intact (its status is still Listening).
///
/// MUST be called BEFORE `mic_backend::start_recording` so the recovery
/// sidecar/.wav.part filename and any shared-storage MediaStore entry (built
/// by `build_start_recording_args` / `try_create_shared_fd` from the live
/// entry) pick up the new name. If we wait until after the
/// IPC, the MediaStore entry ends up with `DISPLAY_NAME="Live mic"` (no
/// `.wav`) which Android either rejects outright or hides from file managers
/// — surfacing as "record succeeded but no file appeared".
///
/// Mirrors `promote_armed_to_recording` for the armed-doc path.
pub(crate) fn rename_listen_to_recording(state: &AppState, sample_rate: u32) {
    let Some(file_index) = state.live_index_untracked() else {
        return;
    };

    // When pre-roll is active, backdate the filename to reflect the actual
    // start of audio data (i.e. the beginning of the pre-roll buffer).
    let preroll = state.mic.preroll_samples().get_untracked();
    let preroll_ms = if preroll > 0 && sample_rate > 0 {
        (preroll as f64 / sample_rate as f64) * 1000.0
    } else {
        0.0
    };
    let name = recording_name_at(js_sys::Date::now() - preroll_ms);

    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(file_index) {
            f.name = name;
        }
    });
}

/// Convert the listening file into a recording file (listen → record transition).
/// Returns the existing file index.  Does NOT clear the audio buffer so the
/// last ≤10 s of listened audio becomes pre-roll in the recording.
///
/// Assumes `rename_listen_to_recording` has already run — this only changes the
/// status and updates metadata. Call it in the same task step as
/// `live_state::recording_on`: during an await between the two, a Stop would
/// find an entry that is not marked as a recording. `None` when the listening entry
/// was closed while the recording started: the recording then has no entry,
/// as when its entry is closed during a recording, and gets a new one at the
/// stop.
pub(crate) fn convert_listen_to_recording(state: &AppState, _sample_rate: u32) -> Option<usize> {
    let file_index = state.live_index_untracked()?;

    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(file_index) {
            set_live_status(f, FileStatus::Unsaved);
            f.audio.metadata.bits_per_sample = state.mic.bits_per_sample().get_untracked();
            f.audio.metadata.is_float = state.mic.is_float().get_untracked();
        }
    });

    open_entry(state, file_index);

    // Don't reset scroll_offset — the smooth scroll animation is already
    // running from the listen phase and will keep the view at the right edge.
    // Resetting to 0 causes a visible jump to the beginning.

    Some(file_index)
}

/// Spawns an async processing loop that incrementally computes STFT columns
/// and pushes them to the live waterfall for direct canvas rendering.
/// No tile cache or spectral store is used — the waterfall renders directly.
pub(crate) fn spawn_live_processing_loop(state: AppState, file_index: usize, sample_rate: u32) {
    use crate::canvas::live_waterfall;
    use crate::dsp::two_size;

    let (fft_size, hop_size) = (LIVE_FFT, LIVE_HOP);
    const PROCESS_INTERVAL_MS: i32 = 50;
    // fps governor (auto-quality) thresholds, on the smoothed per-tick resonator
    // compute time. Step density down above DOWN, back up below UP (the gap is
    // the hysteresis band); COOLDOWN ticks between changes (12 × 50 ms ≈ 600 ms).
    const GOV_DOWN_MS: f64 = 22.0;
    const GOV_UP_MS: f64 = 8.0;
    const GOV_COOLDOWN_TICKS: i32 = 12;

    // Bump the generation counter so any previous processing loop will exit.
    let gen = state.mic.processing_gen().get_untracked().wrapping_add(1);
    state.mic.processing_gen().set(gen);

    // Initialize waterfall synchronously so the renderer sees it immediately
    // (before any async yield that could allow a spectrogram draw)
    live_waterfall::create(fft_size, hop_size, sample_rate, state.is_mobile_platform);

    // Pin to the live file's STABLE id, not its current index. Closing another
    // file shifts this file's index, so the loop re-resolves the index each
    // tick from the id (see the guard below).
    let live_id = state
        .library
        .files()
        .with_untracked(|f| f.get(file_index).map(|x| x.id));
    // Stopped recordings whose entries showed the old live view now show their
    // own sound: their times move to their files' seconds.
    crate::live_times::session_begins(state, gen, live_id);

    wasm_bindgen_futures::spawn_local(async move {
        let mut last_processed_col: usize = 0;
        let mut last_snapshot_len: usize = 0;
        let is_tauri = state.is_tauri;
        // Persistent streaming resonator bank for the Resonators view, kept
        // across ticks so each sample is processed once. Rebuilt when the key
        // (rate/fft/hop/bandwidth/layout/viewport) changes. Lives for this
        // session only — a new spawn starts fresh (None).
        let mut reso: Option<(ResoKey, StreamingResonators)> = None;
        // Absolute column index of buffer column 0 (sum of all trimmed columns).
        // `last_processed_col` is buffer-relative; adding this gives the absolute
        // column so emitted `time_offset`s stay monotonic across buffer trims.
        let mut col_base: usize = 0;
        // Fresh session: reset the published ring base (see set_live_ring_base).
        crate::audio::mic_backend::set_live_ring_base(0);
        // fps-governor state (live Resonators auto-quality), kept across ticks:
        // `comp_ema` = smoothed per-tick resonator compute ms; `gov_density` =
        // the governor's current density; `gov_cooldown` = ticks until the next
        // allowed change. `perf` gives wall time for the measurement.
        let perf = web_sys::window().and_then(|w| w.performance());
        let mut comp_ema = 0.0f64;
        let mut gov_density = 1.0f32;
        let mut gov_cooldown = 0i32;
        // Second persistent bank for the live Adaptive hybrid (fast bank).
        // `fast_fed_last` tracks whether it was fed on the previous tick so a
        // gap (mode toggled off then on) forces a rebuild+warm.
        let mut reso_fast: Option<(ResoKey, StreamingResonators)> = None;
        let mut fast_fed_last = false;
        // Kept columns still to be computed again after a change of FFT
        // size (see `live_recompute`).
        let mut recompute: Option<Recompute> = None;
        // Time spent on it per tick, at most.
        const RECOMPUTE_BUDGET_MS: f64 = 12.0;
        // Columns computed in one step: 8 MB at most.
        const COLUMNS_AT_ONCE: usize = 2048;
        // While the page is seen, a tick starts no other step after this time,
        // and the next tick comes at once. The rest of the page needs the time
        // too: writing a long recording to storage waits for it at each step. A
        // hidden page has a tick each second or minute, so it does all steps.
        const STEPS_MS: f64 = 100.0;
        let mut behind = false;

        loop {
            let p = js_sys::Promise::new(&mut |resolve, _| {
                if let Some(w) = web_sys::window() {
                    let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(
                        &resolve,
                        if behind { 0 } else { PROCESS_INTERVAL_MS },
                    );
                }
            });
            let _ = JsFuture::from(p).await;

            // A newer processing loop has started — this one is stale.
            if state.mic.processing_gen().get_untracked() != gen {
                log::info!(
                    "Processing loop superseded (gen {} vs {}), exiting",
                    gen,
                    state.mic.processing_gen().get_untracked()
                );
                break;
            }

            // Check if still recording/listening
            let is_recording = state.recording_now_untracked();
            let is_listening = state.hearing_live_untracked();
            if !is_recording && !is_listening {
                break;
            }
            // Re-resolve our file by its stable id every tick. Closing an
            // earlier file shifts the live doc's index down, so a captured index
            // would start writing recording data into the wrong file. Returns
            // None once our file itself is closed -> stop the loop.
            let Some(file_index) = live_id.and_then(|id| state.file_idx_for_id(id)) else {
                break;
            };
            // It must still be the live-capture slot.
            if state.live_entry_untracked() != live_id {
                break;
            }

            // FFT size "Dual FFT" in any view but Resonators: each column is
            // made from a 2048 FFT and a 512 one (`two_size`). A column is
            // added once the later columns that its click rule reads have
            // arrived (`settled_columns`), so the newest Dual FFT column is
            // `margin_cols(512, hop) - 1` hops older than the newest plain
            // one. Column k is drawn over samples k * hop_size .. (k + 1) *
            // hop_size either way, so a change of FFT Size or view
            // mid-session neither skips nor repeats a column. When the number
            // of rows changes, the waterfall resamples the columns it holds to
            // the new count, and `recompute` then computes them again at the
            // new size where the buffer still holds their audio. When the new
            // view is Resonators, the columns are only resampled.
            //
            // The FFT columns' windows are centred on their columns
            // (`fft::compute_centred_stft_columns`). This loop counts whole
            // frames (`total_possible_cols` below), not the display count
            // that reaches the last sample (`fft::display_column_count`), so
            // the newest column's window ends at least half a window less
            // half a hop before the newest sample, no column is drawn before
            // all its samples have arrived, and buffer trims (seconds of
            // audio kept) never remove samples a new column reads. A stopped
            // recording is drawn again from its file with the display count,
            // to its end (`finalize_recording`). The Resonators view and its
            // FFT gates are not changed.
            let dual = state.spect.fft_mode().get_untracked().is_two_size()
                && state.viewmode.main_view().get_untracked() != MainView::Resonators;
            let dual_short = two_size::short_size_for_hop(hop_size);
            if let Some(change) =
                live_waterfall::set_fft_size(if dual { two_size::LONG } else { fft_size })
            {
                let resonators = state.viewmode.main_view().get_untracked() == MainView::Resonators;
                // Waterfall column = buffer column + col_base. If they do not
                // match, the columns cannot be placed, so keep them resampled.
                let aligned = change.end == col_base + last_processed_col;
                if !aligned {
                    log::warn!(
                        "Live view: {} columns shown but {} computed; not computing them again",
                        change.end,
                        col_base + last_processed_col
                    );
                }
                recompute = (aligned && !resonators).then(|| {
                    let kind = if dual {
                        ColumnKind::TwoSize { short: dual_short }
                    } else {
                        ColumnKind::Plain { fft_size }
                    };
                    Recompute::new(change, kind)
                });
            }

            // Compute new FFT columns from the live buffer
            // in steps: a page that had no time for a while (a hidden tab) has many
            // to compute, and they must not all be in memory at once.
            let (mut any_update, mut peak_normalized) = (false, 0.0);
            let now = || perf.as_ref().map_or(0.0, |p| p.now());
            let steps_from = now();
            let hidden = web_sys::window()
                .and_then(|w| w.document())
                .is_some_and(|d| d.hidden());
            loop {
                let (updated, peak, more) =
                    with_live_samples(is_tauri, |samples| -> (bool, f32, bool) {
                        let frame = if dual { two_size::LONG } else { fft_size };
                        if samples.len() < frame {
                            return (false, 0.0, false);
                        }

                        let settled_cols = if dual {
                            two_size::settled_columns(samples.len(), hop_size, dual_short)
                        } else {
                            (samples.len() - fft_size) / hop_size + 1
                        };
                        if settled_cols <= last_processed_col {
                            return (false, 0.0, false);
                        }
                        // Columns that would leave the waterfall again before they
                        // are drawn are not computed.
                        let skipped = (settled_cols - last_processed_col)
                            .saturating_sub(live_waterfall::capacity());
                        if skipped > 0 {
                            live_waterfall::skip_columns(skipped);
                            last_processed_col += skipped;
                            reso = None;
                            reso_fast = None;
                        }
                        let total_possible_cols =
                            settled_cols.min(last_processed_col + COLUMNS_AT_ONCE);

                        let new_col_count = total_possible_cols - last_processed_col;

                        // Compute new spectral columns using the currently selected view.
                        // Resonators are stateful: a PERSISTENT streaming bank processes
                        // each incoming sample exactly once (no per-tick re-create or
                        // re-warm — the dominant cost at high sample rates). It's rebuilt
                        // only when the config (bandwidth / layout / viewport / rate)
                        // changes, warming once from recent buffer history so the first
                        // columns are converged. The hop-aligned buffer trim below keeps
                        // the column↔sample mapping exact across trims.
                        let new_cols = if state.viewmode.main_view().get_untracked()
                            == MainView::Resonators
                        {
                            let bandwidth_hz = state
                                .resonator_bandwidth_hz_untracked(sample_rate as f64)
                                .max(1.0);
                            let alpha_mode = state.resonator.alpha_mode().get_untracked();
                            let hybrid_mode = state.resonator.hybrid_mode().get_untracked();
                            // Adaptive defines its own tradeoff via the sharp+fast banks,
                            // so the sharp bank uses ConstBandwidth regardless of alpha_mode.
                            let sharp_alpha = if hybrid_mode == ResonatorHybridMode::Adaptive {
                                ResonatorAlphaMode::ConstBandwidth
                            } else {
                                alpha_mode
                            };
                            let q = state.resonator.q().get_untracked();
                            let layout = state.resonator.layout().get_untracked();
                            let freq_range = state
                                .resonator
                                .viewport_range()
                                .get_untracked()
                                .map(|(lo, hi)| (lo as f32, hi as f32));
                            // Density lever (100/50/25%): fewer resonators, still 513
                            // rows — what makes Resonators usable at high sample rates.
                            // The fps governor (auto-quality) may dial density BELOW the
                            // user's chosen density (treated as a ceiling) under load.
                            let ceiling = state.resonator.fft_mode().get_untracked().bank_density();
                            let auto = state.resonator.auto_quality().get_untracked();
                            let density = if auto {
                                gov_density.min(ceiling)
                            } else {
                                ceiling
                            };
                            let rows = fft_size / 2 + 1;
                            let bandwidth_hz = bandwidth_without_gaps(
                                bandwidth_hz,
                                sample_rate,
                                layout,
                                freq_range,
                                (rows as f32 * density) as usize,
                            );
                            let grid = ResonatorGrid {
                                sample_rate,
                                fft_size,
                                hop_size,
                                layout,
                                freq_range,
                                bandwidth_hz: middle_bandwidth_hz(
                                    sample_rate,
                                    bandwidth_hz,
                                    sharp_alpha,
                                    q,
                                    layout,
                                    freq_range,
                                ),
                            };
                            let key: ResoKey = (
                                sample_rate,
                                fft_size,
                                hop_size,
                                bandwidth_hz.to_bits(),
                                sharp_alpha as u8,
                                q.to_bits(),
                                layout as u8,
                                freq_range.map(|(a, b)| (a.to_bits(), b.to_bits())),
                                density.to_bits(),
                            );
                            let need_rebuild = reso.as_ref().map_or(true, |(k, _)| *k != key);
                            if need_rebuild {
                                let mut s = StreamingResonators::new(
                                    sample_rate,
                                    fft_size,
                                    hop_size,
                                    bandwidth_hz,
                                    sharp_alpha,
                                    q,
                                    layout,
                                    freq_range,
                                    density,
                                );
                                // Warm from the most-recent ~5τ of already-consumed audio
                                // so the rebuilt bank's first emitted columns are settled.
                                let warm_end = (last_processed_col * hop_size).min(samples.len());
                                let warm_start = warm_end
                                    .saturating_sub(warmup_samples(sample_rate, bandwidth_hz));
                                s.warm(&samples[warm_start..warm_end]);
                                reso = Some((key, s));
                            }
                            let s = &mut reso.as_mut().unwrap().1;
                            let feed_start = last_processed_col * hop_size;
                            let feed_end = total_possible_cols * hop_size;
                            let mut cols = if feed_end > feed_start && feed_end <= samples.len() {
                                // first_col is ABSOLUTE (buffer-relative + col_base) so the
                                // emitted time_offsets are monotonic across trims. Time the
                                // compute to feed the fps governor.
                                let t0 = perf.as_ref().map(|p| p.now());
                                let c = s.push_hops(
                                    &samples[feed_start..feed_end],
                                    last_processed_col + col_base,
                                );
                                if let (Some(p), Some(t0)) = (perf.as_ref(), t0) {
                                    let dt = p.now() - t0;
                                    comp_ema = if comp_ema <= 0.0 {
                                        dt
                                    } else {
                                        comp_ema * 0.8 + dt * 0.2
                                    };
                                }
                                c
                            } else {
                                Vec::new()
                            };
                            // fps governor (auto mode): hysteresis + cooldown. Step density
                            // down when the smoothed per-tick compute is heavy, back up
                            // toward the ceiling when there's headroom. Density is part of
                            // ResoKey, so a change rebuilds the bank next tick (cheap warm,
                            // no flash).
                            if auto {
                                if gov_cooldown > 0 {
                                    gov_cooldown -= 1;
                                } else if comp_ema > GOV_DOWN_MS && gov_density > 0.25 {
                                    gov_density = if gov_density > 0.5 { 0.5 } else { 0.25 };
                                    gov_cooldown = GOV_COOLDOWN_TICKS;
                                } else if comp_ema < GOV_UP_MS && gov_density < ceiling {
                                    gov_density = if gov_density < 0.5 { 0.5 } else { 1.0 };
                                    gov_cooldown = GOV_COOLDOWN_TICKS;
                                }
                            }
                            // FFT-steered hybrid (live): same per-pixel math as the tile
                            // path, applied to the persistent bank's new columns.
                            let n_new = total_possible_cols.saturating_sub(last_processed_col);
                            let valid =
                                n_new > 0 && feed_end > feed_start && feed_end <= samples.len();
                            match hybrid_mode {
                                ResonatorHybridMode::Off => fast_fed_last = false,
                                ResonatorHybridMode::Clean => {
                                    fast_fed_last = false;
                                    if valid {
                                        let size = live_clean_fft(sample_rate, grid.bandwidth_hz);
                                        hold_to_ffts(
                                            &mut cols,
                                            samples,
                                            &grid,
                                            last_processed_col,
                                            &[size],
                                        );
                                    }
                                }
                                ResonatorHybridMode::Adaptive if valid => {
                                    let fast_bw = adaptive_fast_bw(bandwidth_hz);
                                    let fast_key: ResoKey = (
                                        sample_rate,
                                        fft_size,
                                        hop_size,
                                        fast_bw.to_bits(),
                                        ResonatorAlphaMode::ConstBandwidth as u8,
                                        q.to_bits(),
                                        layout as u8,
                                        freq_range.map(|(a, b)| (a.to_bits(), b.to_bits())),
                                        density.to_bits(),
                                    );
                                    // Rebuild on key change OR after a gap (mode toggled).
                                    if !fast_fed_last
                                        || reso_fast.as_ref().map_or(true, |(k, _)| *k != fast_key)
                                    {
                                        let mut s = StreamingResonators::new(
                                            sample_rate,
                                            fft_size,
                                            hop_size,
                                            fast_bw,
                                            ResonatorAlphaMode::ConstBandwidth,
                                            q,
                                            layout,
                                            freq_range,
                                            density,
                                        );
                                        let warm_end =
                                            (last_processed_col * hop_size).min(samples.len());
                                        let warm_start = warm_end.saturating_sub(warmup_samples(
                                            sample_rate,
                                            fast_bw.max(1.0),
                                        ));
                                        s.warm(&samples[warm_start..warm_end]);
                                        reso_fast = Some((fast_key, s));
                                    }
                                    let fast_cols = reso_fast.as_mut().unwrap().1.push_hops(
                                        &samples[feed_start..feed_end],
                                        last_processed_col + col_base,
                                    );
                                    let tonal_fft = adaptive_tonal_fft(fft_size);
                                    let tonal = compute_stft_columns(
                                        samples,
                                        sample_rate,
                                        tonal_fft,
                                        hop_size,
                                        last_processed_col,
                                        n_new,
                                    );
                                    apply_adaptive_blend(
                                        &mut cols, &fast_cols, &tonal, &grid, tonal_fft,
                                    );
                                    fast_fed_last = true;
                                }
                                ResonatorHybridMode::Adaptive => fast_fed_last = false,
                            }
                            cols
                        } else if dual {
                            two_size::compute_centred_two_size_columns(
                                samples,
                                sample_rate,
                                hop_size,
                                dual_short,
                                last_processed_col,
                                new_col_count,
                            )
                        } else {
                            compute_centred_stft_columns(
                                samples,
                                sample_rate,
                                fft_size,
                                hop_size,
                                last_processed_col,
                                new_col_count,
                            )
                        };

                        if new_cols.is_empty() {
                            return (false, 0.0, false);
                        }

                        // Push to waterfall for direct rendering
                        live_waterfall::push_columns(&new_cols);

                        // Update file metadata (recording OR listening with a live file)
                        let has_live_file = state.live_entry_untracked() == live_id;
                        // A stopped recording keeps the sound it was given at the
                        // stop (`give_received_sound`), also when listening goes on.
                        let takes_sound = has_live_file
                            && live_id.and_then(|id| state.saved_part_untracked(id))
                                != Some(EntryPart::Received);
                        if has_live_file {
                            // In the live view's seconds, with the sound that was
                            // removed from the start of the buffer.
                            let duration =
                                (col_base as u64 * hop_size as u64 + samples.len() as u64) as f64
                                    / sample_rate as f64;
                            state.library.files().update(|files| {
                                if let Some(f) = files.get_mut(file_index) {
                                    f.spectrogram.total_columns = col_base + total_possible_cols;
                                    if takes_sound {
                                        f.audio.duration_secs = duration;
                                    }
                                }
                            });
                        }

                        // Periodically snapshot for waveform rendering.
                        //
                        // A fixed ~1s interval is O(N²) in total copy cost and blew the
                        // Android heap for multi-minute high-SR recordings. Instead we
                        // scale the interval with the current buffer length so each
                        // snapshot does at most ~25% new work — amortized O(N) total,
                        // while still giving frequent updates at the start.
                        if takes_sound {
                            let base = (sample_rate as usize).max(44100);
                            let adaptive = (samples.len() / 4).max(base);
                            let do_snapshot = last_snapshot_len == 0
                                || samples.len().saturating_sub(last_snapshot_len) >= adaptive;
                            if do_snapshot {
                                let snapshot = Arc::new(samples.to_vec());
                                // `source` has the times of the live view, `samples`
                                // begins with the buffer.
                                let new_source = live_view_source(
                                    snapshot.clone(),
                                    sample_rate,
                                    col_base as u64 * hop_size as u64,
                                );
                                state.library.files().update(|files| {
                                    if let Some(f) = files.get_mut(file_index) {
                                        f.audio.samples = snapshot;
                                        f.audio.source = new_source;
                                    }
                                });
                                last_snapshot_len = samples.len();
                            }
                        }

                        // Compute peak of recent samples for VU meter
                        let vu_start = samples.len().saturating_sub(2048);
                        let peak = samples[vu_start..]
                            .iter()
                            .fold(0.0f32, |max, &s| max.max(s.abs()));
                        let peak_db = if peak > 0.0 {
                            20.0 * peak.log10()
                        } else {
                            -96.0
                        };
                        let normalized = ((peak_db + 60.0) / 60.0).clamp(0.0, 1.0);

                        last_processed_col = total_possible_cols;
                        (true, normalized, last_processed_col < settled_cols)
                    });
                if updated {
                    any_update = true;
                    peak_normalized = peak;
                }
                behind = more && !hidden && now() - steps_from > STEPS_MS;
                if !more || behind {
                    break;
                }
            }

            // Trim the WASM-side circular buffer.
            //
            // We do this while listening, AND while recording whenever the
            // Tauri side is streaming to disk, which is the default. In such a
            // recording the WASM buffer is purely for the live waterfall + a
            // recent-samples waveform strip — the full recording lives on
            // disk via the .wav.part file. Keeping the full recording in
            // WASM would blow the heap for long / high-SR captures.
            //
            // A recording that needs the full buffer in WASM RAM is not trimmed,
            // also when Monitor is turned on during it:
            //   - In the browser, where this buffer IS the recording. A long one
            //     loses the sound that is in pieces (`long_recording`).
            //   - To-memory mode: user explicitly opted out of disk writes.
            let to_memory = state.recording_to_memory_untracked();
            // Pre-roll now streams to disk natively (seeded from the native
            // listening ring), so on Tauri the WASM buffer is just the live
            // display for pre-roll captures and can be trimmed like a normal
            // streaming recording.
            let wasm_is_authoritative = to_memory || !is_tauri;
            let disposable = if is_recording {
                !wasm_is_authoritative
            } else {
                is_listening
            };
            let in_pieces = is_recording
                .then(crate::audio::mic_backend::long_frames_in_buffers)
                .flatten();
            if let Some(in_pieces) = in_pieces.filter(|_| any_update) {
                let kept = crate::audio::long_recording::kept_frames(sample_rate);
                let buffered = with_live_samples(is_tauri, |samples| samples.len());
                // Not sound that has no columns yet.
                let trim = buffered
                    .saturating_sub(kept)
                    .min(in_pieces)
                    .min(last_processed_col * hop_size)
                    / hop_size;
                // Not at each tick: what stays is copied to the start of the buffer.
                if trim * hop_size >= kept / 4 {
                    trim_live_samples(is_tauri, trim * hop_size);
                    last_processed_col -= trim;
                    col_base += trim;
                    // A new copy for the waveform, with the new times.
                    last_snapshot_len = 0;
                }
            }
            let should_trim = any_update && disposable;
            if should_trim {
                // Keep an extra 2 s of headroom beyond the user-requested
                // pre-roll duration. `toggle_record_with_preroll` subtracts
                // the long-press gesture time (typically 400–700 ms, but
                // up to a few seconds if the user holds) from the buffer
                // length to work out where the "press moment" was — if the
                // buffer were exactly the requested length, the subtracted
                // gesture-time would eat into the actual pre-roll the
                // user asked for. With headroom the cap below ends up at
                // exactly the user's setting.
                const GESTURE_HEADROOM_SECS: u32 = 2;
                let buf_secs = state
                    .mic
                    .preroll_buffer_secs()
                    .get_untracked()
                    .max(2)
                    .saturating_add(GESTURE_HEADROOM_SECS) as usize;
                let max_samples = (sample_rate as usize) * buf_secs;
                let buffered = with_live_samples(is_tauri, |samples| samples.len());
                if buffered > max_samples {
                    // Hop-align the trim so the column index ↔ sample index
                    // mapping stays exact across trims — required by the
                    // persistent streaming resonator bank, which feeds new
                    // samples addressed by column. (A non-aligned trim would
                    // skip up to hop-1 unconsumed samples each tick.)
                    // Sound without columns stays for the next tick.
                    let trim =
                        ((buffered - max_samples) / hop_size).min(last_processed_col) * hop_size;
                    if trim > 0 {
                        trim_live_samples(is_tauri, trim);
                        let trimmed_cols = trim / hop_size;
                        last_processed_col -= trimmed_cols;
                        col_base += trimmed_cols; // keep absolute column index intact
                        last_snapshot_len = last_snapshot_len.saturating_sub(trim);
                    }
                }
            }
            // Publish the ring's absolute base (= total trimmed samples) so the
            // live waveform maps ring samples to absolute positions WITHOUT the
            // lagging waterfall clock. col_base advances only on a hop-aligned
            // trim, so this is exact across trims.
            crate::audio::mic_backend::set_live_ring_base(col_base as u64 * hop_size as u64);

            // Compute kept columns again after a change of FFT size, after
            // the trim so the buffer and `col_base` agree.
            let mut recomputed = false;
            if let Some(job) = recompute.as_mut() {
                let step = with_live_samples(is_tauri, |samples| {
                    job.step(
                        samples,
                        col_base,
                        sample_rate,
                        hop_size,
                        || perf.as_ref().map(|p| p.now()),
                        RECOMPUTE_BUDGET_MS,
                    )
                });
                recomputed = step.replaced;
                if !step.pending {
                    recompute = None;
                }
            }
            if recomputed && !any_update {
                state
                    .viewmode
                    .tile_ready_signal()
                    .update(|n| *n = n.wrapping_add(1));
            }

            if any_update {
                state.mic.peak_level().set(peak_normalized);
                let total_cols = live_waterfall::total_columns();
                state.mic.live_data_cols().set(total_cols);

                // Trigger spectrogram redraw
                state
                    .viewmode
                    .tile_ready_signal()
                    .update(|n| *n = n.wrapping_add(1));

                // Set target scroll for waterfall effect
                if total_cols > 0 {
                    let time_res = hop_size as f64 / sample_rate as f64;
                    let recording_time = total_cols as f64 * time_res;
                    let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
                    let zoom = state.view.zoom_level().get_untracked();
                    if zoom > 0.0 && canvas_w > 0.0 {
                        let visible_cols = canvas_w / zoom;
                        let visible_time = visible_cols * time_res;
                        let target_scroll = (recording_time - visible_time).max(0.0);
                        state.mic.recording_target_scroll().set(target_scroll);
                    }
                }
            } else if is_recording && last_processed_col == 0 {
                // No audio chunks have arrived yet — update file duration from
                // wall-clock time so the overview can show elapsed recording time
                // instead of static "Recording…" text.
                if let Some(start) = state.recording_started_ms_untracked() {
                    let elapsed = (js_sys::Date::now() - start) / 1000.0;
                    state.library.files().update(|files| {
                        if let Some(f) = files.get_mut(file_index) {
                            f.audio.duration_secs = elapsed;
                        }
                    });
                }
            }
        }

        // Processing loop exited — clean up. But if a NEWER loop has already
        // taken over (gen bumped — e.g. a rapid stop→start / listen→record, or
        // a synth-test restart), it now owns the waterfall + live signals it
        // just created. This (stale) loop must NOT clear them, or the new loop
        // would push columns into a destroyed waterfall and render nothing.
        let superseded = state.mic.processing_gen().get_untracked() != gen;
        state.mic.peak_level().set(0.0);
        // A stopped recording's entry shows this session's picture until it has
        // the saved sound (`live_state::LiveViewMark`).
        if !superseded && !state.live_picture_kept() {
            if !state.recording_now_untracked() {
                // Only clear waterfall when fully done (not when switching from listen to record)
                live_waterfall::clear();
            }
            // Note: do NOT clear the live entry here — finalize_recording() is
            // responsible for that. Clearing it here causes a race: this loop exits
            // as soon as the recording is off, but the async stop command hasn't
            // returned yet, so finalize_recording sees no live entry and
            // creates a duplicate file.
            state.mic.live_data_cols().set(0);
            state.mic.recording_target_scroll().set(0.0);
        }
        if !superseded {
            state.mic.scroll_user_pan_until().set(0.0);
        }
    });
}

/// Spawns a requestAnimationFrame loop that smoothly interpolates
/// `scroll_offset` toward `mic_recording_target_scroll` for waterfall scrolling.
/// Automatically stops when recording and listening both end, or a new live session
/// begins (`spawn_live_processing_loop`, which the caller runs first), which has its own.
pub(crate) fn spawn_smooth_scroll_animation(state: AppState) {
    use std::cell::RefCell;
    use std::rc::Rc;

    let cb: Rc<RefCell<Option<Closure<dyn FnMut()>>>> = Rc::new(RefCell::new(None));
    let cb_clone = cb.clone();
    let gen = state.mic.processing_gen().get_untracked();

    *cb.borrow_mut() = Some(Closure::new(move || {
        if !state.recording_now_untracked() && !state.hearing_live_untracked() {
            // Neither recording nor listening — exit the animation loop
            return;
        }
        if state.mic.processing_gen().get_untracked() != gen {
            return;
        }
        // If the user is panning (or just released a pan within the grace
        // window), leave scroll_offset alone so they can look at earlier
        // material without fighting the auto-scroll.
        let pan_until = state.mic.scroll_user_pan_until().get_untracked();
        let suspended = pan_until > 0.0 && js_sys::Date::now() < pan_until;
        // Another open file keeps its own scroll position.
        if !suspended && state.live_view_shown() {
            let target = state.mic.recording_target_scroll().get_untracked();
            let current = state.view.scroll_offset().get_untracked();
            let diff = target - current;
            if diff.abs() > 0.0001 {
                // Exponential ease: move 30% of remaining distance each frame (~60fps)
                let new_scroll = current + diff * 0.3;
                state.view.scroll_offset().set(new_scroll);
            }
        }
        // Re-register for next frame
        if let Some(w) = web_sys::window() {
            if let Some(ref c) = *cb_clone.borrow() {
                let _ = w.request_animation_frame(c.as_ref().unchecked_ref());
            }
        }
    }));

    // Start the animation loop
    if let Some(w) = web_sys::window() {
        if let Some(ref c) = *cb.borrow() {
            let _ = w.request_animation_frame(c.as_ref().unchecked_ref());
        }
    }

    // Prevent the closure from being dropped by leaking it.
    // It will self-terminate when no sound comes in (the callback checks it).
    std::mem::forget(cb);
}

/// Parameters for the unified recording finalization.
pub(crate) struct FinalizeParams {
    /// Mono mix of the recording.
    pub samples: Vec<f32>,
    /// Interleaved L/R of the recording when it is stereo.
    pub interleaved: Option<Vec<f32>>,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub is_float: bool,
    /// Path where native backend already saved the file. Empty when it saved
    /// none: a browser recording, or a Tauri "To memory" recording.
    pub saved_path: String,
    /// Actual file size from native backend (overrides WASM-side estimate).
    pub file_size: Option<u64>,
    /// See [`TauriRecordingResult::to_be_recovered`](crate::audio::mic_backend::TauriRecordingResult::to_be_recovered).
    pub to_be_recovered: bool,
    /// The native side's mic fields and pre-roll, for the GUANO metadata.
    /// `None` for a browser recording.
    pub native: Option<NativeRecordingMeta>,
    /// Set for a recording from the browser or WebUSB mic.
    pub web: Option<WebRecordingMeta>,
    /// The same sound in the browser's storage.
    pub copy: Option<StoredSound>,
}

/// What the native side (cpal or USB) reports about a recording, so that the
/// GUANO metadata the frontend builds for it has the fields the native side
/// writes into the files it saves.
pub(crate) struct NativeRecordingMeta {
    pub mic: oversample_ipc::mic::RecordingMic,
    /// Frames of pre-roll at the start of the recording.
    pub preroll_frames: usize,
    pub lost: Option<oversample_ipc::mic::LostSound>,
}

/// Where sound was lost that is cut out of a recording, and about how many
/// seconds, for the GUANO metadata.
fn cut_out_sound(
    native: Option<&NativeRecordingMeta>,
    web: Option<&WebRecordingMeta>,
) -> Option<(LostIn, f64)> {
    use oversample_ipc::mic::RecordingSource;
    if let Some(lost) = native.and_then(|n| n.lost) {
        let place = match lost.source {
            RecordingSource::Cpal => LostIn::AudioSystem,
            RecordingSource::Usb => LostIn::Usb,
        };
        return Some((place, lost.secs));
    }
    Some((LostIn::Browser, web?.lost_in_browser_secs?))
}

/// Collected recording metadata (GUANO, markers, naming) built from AppState.
struct RecordingMeta {
    guano: crate::audio::guano::GuanoMetadata,
    wav_markers: Vec<crate::types::WavMarker>,
}

/// Read mic info, location, device model, and preroll from state to build
/// GUANO metadata and WAV cue markers. Pure state-read, no mutations.
/// `native` (cpal and USB recordings) gives the mic fields in place of the ones
/// in state, and the pre-roll in place of `preroll_samples`. `web` gives what only
/// the browser and WebUSB mics have.
fn build_recording_meta(
    state: &AppState,
    sample_rate: u32,
    duration_secs: f64,
    filename: &str,
    preroll_samples: usize,
    native: Option<&NativeRecordingMeta>,
    web: Option<&WebRecordingMeta>,
) -> RecordingMeta {
    let mic_name = state.mic.device_name().get_untracked();
    let mic_manufacturer = state.mic.manufacturer().get_untracked();
    let conn_type = state.mic.connection_type().get_untracked();
    let loc = state.recording_meta.location().get_untracked();
    let is_mobile = state.is_mobile_platform;
    let (dev_make, dev_model) =
        if state.recording_meta.device_model_enabled().get_untracked() && is_mobile {
            (
                state.recording_meta.cached_make().get_untracked(),
                state.recording_meta.cached_model().get_untracked(),
            )
        } else {
            (None, None)
        };

    // Determine mic_name for GUANO: USB gets the device name, internal gets "Internal".
    // Web Audio API uses a separate "Audio Device" field instead of "Name".
    let is_usb = conn_type
        .as_deref()
        .map(|c| c.contains("USB"))
        .unwrap_or(false);
    let is_web_audio = conn_type.as_deref() == Some("Web Audio API");
    let (guano_mic_name, guano_mic_audio_device) = if is_web_audio {
        (None, mic_name.clone())
    } else if is_usb {
        (mic_name.clone(), None)
    } else if conn_type.is_some() {
        (Some("Internal".to_string()), None)
    } else {
        (mic_name.clone(), None)
    };
    let (mic_interface, guano_mic_name, mic_make) = match native {
        Some(n) => (
            n.mic.interface.clone(),
            n.mic.name.clone(),
            n.mic.make.clone(),
        ),
        None => (conn_type, guano_mic_name, mic_manufacturer),
    };

    let preroll = match native {
        Some(n) => n.preroll_frames,
        None => preroll_samples,
    };
    let preroll_secs = if preroll > 0 && sample_rate > 0 {
        Some(preroll as f64 / sample_rate as f64)
    } else {
        None
    };

    let guano_extra = crate::audio::guano::RecordingGuanoExtra {
        mic_interface,
        mic_name: guano_mic_name,
        mic_audio_device: guano_mic_audio_device,
        mic_make,
        loc_position: loc.as_ref().map(|l| (l.latitude, l.longitude)),
        loc_elevation: loc.as_ref().and_then(|l| l.elevation),
        loc_accuracy: loc.as_ref().and_then(|l| l.accuracy),
        device_make: dev_make,
        device_model: dev_model,
        preroll_secs,
        mic_highpass_hz: web.and_then(|w| w.highpass_hz),
        lost_secs: web.map(|w| w.lost_over_usb as f64 / sample_rate as f64),
        cut_out: cut_out_sound(native, web),
    };
    let guano = crate::audio::guano::build_recording_guano(
        sample_rate,
        duration_secs,
        filename,
        state.is_tauri,
        is_mobile,
        &guano_extra,
        &crate::format_time::recording_timestamp(duration_secs),
        crate::version::APP_VERSION,
    );

    let wav_markers = crate::audio::wav_encoder::recording_start_marker(preroll);

    RecordingMeta { guano, wav_markers }
}

/// The spectrogram of an entry with `samples` of sound, before it has columns: the
/// FFT size and hop of the tiles at the baseline level. The live view's (1024 and
/// 256) would put the tiles at half their place in time.
fn baseline_columns(state: &AppState, samples: usize, sample_rate: u32) -> SpectrogramData {
    let baseline_fft = state
        .spect
        .fft_mode()
        .get_untracked()
        .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);
    SpectrogramData {
        columns: Vec::new().into(),
        total_columns: crate::dsp::fft::display_column_count(samples, 512),
        freq_resolution: sample_rate as f64 / baseline_fft as f64,
        time_resolution: 512.0 / sample_rate as f64,
        max_freq: sample_rate as f64 / 2.0,
        sample_rate,
    }
}

/// Makes the entry at `idx`, whose recording could not be saved, a file of its own:
/// it is no longer drawn as live sound.
fn show_unsaved_entry(state: &AppState, idx: usize) {
    let mut shown = None;
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            let (samples, rate) = (f.audio.source.total_samples(), f.audio.sample_rate);
            f.spectrogram = baseline_columns(state, samples as usize, rate);
            shown = Some((f.id, f.spectrogram.time_resolution, f.audio.duration_secs));
        }
    });
    if let Some((id, time_resolution, duration_secs)) = shown {
        // Some can have been made while the entry had less sound.
        crate::canvas::tile_cache::clear_file(id);
        fit_view_to_recording(state, idx, time_resolution, duration_secs);
    }
}

/// Create or update the LoadedFile in state. Returns (file_index, filename).
/// A new entry is called `new_name`. `select_new`: it becomes the open file.
fn update_or_create_file(
    state: AppState,
    live_idx: Option<usize>,
    new_name: &str,
    select_new: bool,
    // The id of a new entry, when it has one already.
    new_id: Option<u64>,
    audio: AudioData,
    preview: crate::types::PreviewImage,
    wav_markers: Vec<crate::types::WavMarker>,
    sample_rate: u32,
) -> (usize, String) {
    use crate::canvas::{spectral_store, tile_cache};

    let placeholder_spec = baseline_columns(&state, audio.samples.len(), sample_rate);

    let (file_index, name) = if let Some(idx) = live_idx {
        let name = state
            .library
            .files()
            .with_untracked(|files| files.get(idx).map(|f| f.name.clone()).unwrap_or_default());

        if let Some(id) = state.file_id_at(idx) {
            // Until now the entry had only the last seconds of a recording made to
            // a file, and they can be playing. Playback of any other recording goes
            // on (`StoppedRecording::entry_has_sound`).
            if state.saved_part_untracked(id) == Some(EntryPart::LastSeconds)
                && state.library.current_index().get_untracked() == Some(idx)
            {
                crate::audio::playback::stop_any(&state);
            }
            // What was found and measured during the recording is of a part of it.
            crate::forget::new_sound(state, id);
            tile_cache::clear_file(id);
            spectral_store::clear_file(id);
        }

        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(idx) {
                f.audio = audio;
                f.status = FileStatus::Unsaved;
                f.preview = Some(preview);
                // Replace the live (1024/256) placeholder with one at the final
                // baseline resolution so progressive tiles render under matching
                // metadata instead of the stale live-waterfall resolution.
                f.spectrogram = placeholder_spec;
            }
        });
        if let Some(id) = state.file_id_at(idx) {
            crate::live_state::entry_has_sound(&state, id);
        }

        (idx, name)
    } else {
        let name = new_name.to_string();

        let mut idx = 0;
        let name_clone = name.clone();
        state.library.files().update(|files| {
            idx = files.len();
            let mut file =
                LoadedFile::new(name_clone, audio, placeholder_spec, FileStatus::Unsaved);
            file.id = new_id.unwrap_or(file.id);
            file.preview = Some(preview);
            file.add_order = idx;
            files.push(file);
        });
        if select_new {
            state.library.current_index().set(Some(idx));
        }
        (idx, name)
    };

    // Store WAV markers (preroll cue point) on the file
    if !wav_markers.is_empty() {
        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(file_index) {
                f.wav_markers = wav_markers;
            }
        });
    }

    (file_index, name)
}

/// Compute the recording's identity hashes. `wav_bytes`: the WAV, when the native
/// side has not written it to a file (a recording kept in memory). `None` hashes
/// the file, through the entry's file handle.
fn identify(
    state: AppState,
    file_id: Option<u64>,
    filename: String,
    wav_bytes: Option<Vec<u8>>,
    exact_file_size: u64,
    audio_data_size: u64,
) {
    let Some(file_id) = file_id else { return };
    crate::file_identity::start_identity_computation(
        state,
        file_id,
        filename,
        exact_file_size,
        wav_bytes,
        Some(crate::audio::wav::WRITE_HEADER_LEN as u64),
        Some(audio_data_size),
        None,
    );
}

/// Save a finished recording that is shown as unsaved (Tauri, "To memory"):
/// to the recordings folder on the desktop, to shared storage on Android.
/// Clears the unsaved mark only once the file is written, and tells the user
/// how it went. A second call for the same recording while one is running
/// does nothing, so pressing Save twice writes one file.
pub(crate) async fn save_unsaved_recording(state: AppState, file_id: u64) {
    // Check and mark before any await, so a second press in the same tick
    // sees the mark.
    let already_saving = state
        .library
        .saving_recordings()
        .with_untracked(|ids| ids.contains(&file_id));
    if already_saving {
        return;
    }
    let _saving = SavingMark::new(state, file_id);
    // Let the busy Save button paint before the WAV is built.
    crate::web_util::yield_now().await;
    write_unsaved_recording(state, file_id).await;
}

async fn write_unsaved_recording(state: AppState, file_id: u64) {
    let live_idx = state.live_index_untracked();
    let Some((wav, name)) = state.library.files().with_untracked(|files| {
        let idx = files.iter().position(|f| f.id == file_id)?;
        // A recording still in progress has no finished audio yet.
        if live_idx == Some(idx) {
            return None;
        }
        files.get(idx).map(|f| {
            (
                crate::audio::wav_encoder::recording_wav_bytes(&f.audio, &f.wav_markers),
                f.name.clone(),
            )
        })
    }) else {
        return;
    };
    if let Ok(handle) = write_recording(state, &wav, &name).await {
        recordings::now_in_file(file_id, &handle, wav.len() as u64);
        mark_saved(state, file_id, handle);
        state.show_info_toast("Recording saved");
    }
}

/// Writes a recording's WAV: to the recordings folder on the desktop, and to
/// shared storage on Android. `Err`: it is not saved, and the user has been told
/// why.
async fn write_recording(state: AppState, wav: &[u8], name: &str) -> Result<FileHandle, ()> {
    use crate::native_save::{save_recording, save_to_shared_storage, SharedSave};

    // Android, not `is_mobile`: a narrow desktop window counts as mobile.
    let saved = if crate::recording_folder::is_desktop(state) {
        save_recording(wav, name).await.map(FileHandle::TauriPath)
    } else {
        match save_to_shared_storage(wav, name, "Recordings/Oversample", "audio/wav").await {
            Ok(SharedSave::Saved { path, .. }) => Ok(shared_handle(path)),
            Ok(SharedSave::NeedsRetry) => {
                state.show_info_toast(
                    "Recording not saved. Allow storage access, then press Save again",
                );
                return Err(());
            }
            Err(e) => Err(e),
        }
    };
    saved.map_err(|e| {
        state.show_error_toast(format!(
            "Recording not saved: {}",
            crate::tauri_bridge::command_error_message(&e)
        ));
    })
}

/// Clears a recording's unsaved mark. `handle`: from [`write_recording`].
fn mark_saved(state: AppState, file_id: u64, handle: FileHandle) {
    state.library.files().update(|files| {
        if let Some(f) = files.iter_mut().find(|f| f.id == file_id) {
            f.status = FileStatus::Saved;
            // Hashes can be read from it again, and an upload to Drive reads it.
            // Desktop: the Info panel shows where it is.
            if f.file_handle.is_none() {
                f.hash_source = Some(handle);
            }
        }
    });
}

/// Unified recording finalization. Handles both browser (WASM-side save) and
/// native/Tauri (already-saved) recordings. Updates the recording's own entry in
/// the file list, or makes one when it has none.
pub(crate) fn finalize_recording(
    params: FinalizeParams,
    stopped: StoppedRecording,
    state: AppState,
) {
    stopped.end_live(&state);

    // Streaming-to-disk mode: Tauri wrote the file during recording and
    // returned only metadata (no samples in RAM). Hand off to the streaming
    // loader so we only decode the head ~30 s for display and keep the rest
    // on disk. Avoids the multi-GB memory spike that the old "load all
    // samples into f.audio.samples" path would cause for long/high-SR
    // recordings.
    let shared = params.saved_path.starts_with("shared://");
    if params.samples.is_empty() && !params.saved_path.is_empty() {
        let (handle, name) = if shared {
            // Shared storage (Android MediaStore): the file lives only under a
            // content:// URI in public storage. Read it back via the media-store
            // plugin and display the full recording (streamed on demand) — no
            // on-device duplication. A pre-Q "shared" path is a real filesystem
            // path, so it uses TauriPath.
            let has_audio =
                params.file_size.unwrap_or(0) > crate::audio::wav::WRITE_HEADER_LEN as u64;
            let Some(uri) = stopped.shared_uri.clone().filter(|_| has_audio) else {
                // No URI to read back (unexpected) — drop the placeholder.
                stopped.remove_entry(&state);
                state.show_info_toast("Recording saved to device storage");
                return;
            };
            (shared_handle(uri), stopped_name(&stopped, &state))
        } else {
            let path = params.saved_path.clone();
            let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string();
            (FileHandle::TauriPath(path), name)
        };
        // Also when the recording can't be opened, or its entry was closed.
        // One that is recovered at the next start is uploaded then.
        let upload = (!params.to_be_recovered)
            .then(|| {
                let size = params.file_size.unwrap_or(0);
                recordings::saved(&stopped.for_drive, &name, size, &handle)
            })
            .flatten();
        wasm_bindgen_futures::spawn_local(async move {
            // The native side's count is the pre-roll in the file, which can be
            // less than was asked for.
            let preroll = params
                .native
                .as_ref()
                .map_or(stopped.preroll_samples, |n| n.preroll_frames);
            let recording = StreamedRecording {
                handle,
                name,
                size: params.file_size.unwrap_or(0),
                data_end: None,
                sample_rate: params.sample_rate,
                preroll,
                upload,
                pieces: None,
            };
            if let Err(e) = finalize_streamed_recording(recording, &stopped, state).await {
                log::error!("Streaming finalize failed: {}", e);
                stopped.remove_entry(&state);
                state.show_error_toast(format!("Recording saved but load failed: {}", e));
            }
        });
        return;
    }

    if params.samples.is_empty() {
        log::warn!("Empty recording");
        stopped.remove_entry(&state);
        return;
    }

    // The WAV encode below is O(N) over the whole recording and, for a long
    // pre-roll capture, blocked the UI thread for seconds at Stop. Defer the
    // encode + preview + file update + identity + spectrogram into a yielding
    // async task so the UI stays responsive.
    // A recording with no file is kept in memory: the heading shows it as
    // unsaved, with a Save or Download button.
    // Read now: the entry can be closed before the task runs.
    let name = stopped_name(&stopped, &state);
    wasm_bindgen_futures::spawn_local(async move {
        finalize_in_memory_recording(params, stopped, name, state).await;
    });
}

/// Makes `clip` a recording in the file list, which is not opened. Returns the id
/// of its entry.
pub(crate) async fn save_clip(state: AppState, clip: Clip) -> Option<u64> {
    let name = recording_name_at(clip.facts.started_ms);
    let name = name.replacen("batcap", &clip.facts.name_start, 1);
    let stopped = StoppedRecording::of_clip(&state, clip.facts, AtStop::now(state));
    // The browser keeps it like any other recording.
    let copy = (!state.is_tauri).then(|| {
        let fmt = WavWriteFormat::for_f32_samples(clip.sample_rate, 1, 16, false);
        let about = About {
            name: name.clone(),
            ..About::of(&fmt)
        };
        StoredRecording::new(about).stop(&clip.samples, &[])
    });
    let params = FinalizeParams {
        samples: clip.samples,
        interleaved: None,
        sample_rate: clip.sample_rate,
        bits_per_sample: 16,
        is_float: false,
        saved_path: String::new(),
        file_size: None,
        to_be_recovered: false,
        native: None,
        web: None,
        copy,
    };
    finalize_in_memory_recording(params, stopped, name, state).await
}

/// Puts a long recording of the browser's or the WebUSB mic in its entry
/// ([`crate::audio::long_recording`]). Its file is made at once, before anything is
/// awaited, and the entry reads its sound from it like a large file from disk.
pub(crate) fn finalize_long_recording(
    sound: StoredSound,
    web: WebRecordingMeta,
    stopped: StoppedRecording,
    state: AppState,
) {
    stopped.end_live(&state);
    if matches!(stopped.place(&state), SavedPlace::Closed) {
        sound.discard();
        return;
    }
    let name = stopped_name(&stopped, &state);
    let rate = sound.format().sample_rate;
    let meta = build_recording_meta(
        &state,
        rate,
        sound.duration_secs(),
        &name,
        stopped.preroll_samples,
        None,
        Some(&web),
    );
    let LongFile {
        file,
        data_end,
        pieces,
    } = match sound.into_file(
        state,
        &name,
        meta.guano,
        &meta.wav_markers,
        stopped.for_drive.account(),
    ) {
        Ok(long) => long,
        Err(e) => {
            log::error!("Long recording: {e}");
            say_recording_failed(&state, &e);
            cleanup_failed_recording(&state, stopped);
            return;
        }
    };
    if let Some(id) = stopped.entry {
        keep_for_entry(id, pieces.clone());
    }
    let recording = StreamedRecording {
        handle: FileHandle::WebFile(file.clone()),
        name: name.clone(),
        size: file.size() as u64,
        data_end: Some(data_end),
        sample_rate: rate,
        preroll: stopped.preroll_samples,
        upload: None,
        pieces: Some(pieces.clone()),
    };
    wasm_bindgen_futures::spawn_local(async move {
        let done = finalize_streamed_recording(recording, &stopped, state).await;
        let Err(e) = done else {
            return;
        };
        log::error!("Long recording: {e}");
        // The file is the only copy of the recording.
        match stopped.place(&state) {
            SavedPlace::Entry(idx) => {
                state.library.files().update(|files| {
                    if let Some(f) = files.get_mut(idx) {
                        f.file_handle = Some(FileHandle::WebFile(file));
                        f.status = FileStatus::Unsaved;
                    }
                });
                show_unsaved_entry(&state, idx);
                state.show_error_toast(format!(
                    "The recording can't be shown. Download it to keep it. {e}"
                ));
            }
            SavedPlace::New => {
                crate::audio::export::trigger_blob_download(&file, &name);
                state.show_error_toast(format!(
                    "The recording can't be shown. It was downloaded. {e}"
                ));
                pieces.settle();
                // The download reads the pieces.
                crate::opfs_audio::keep_for_download(pieces);
            }
            SavedPlace::Closed => {}
        }
    });
}

/// Tells the user why a recording failed.
pub(crate) fn say_recording_failed(state: &AppState, error: &str) {
    state.status.message().set(Some(format!(
        "Recording failed: {}",
        crate::tauri_bridge::command_error_message(error)
    )));
}

/// A "To memory" recording as the native side had it, when its samples could not
/// be fetched.
pub(crate) struct NativeSound {
    pub duration_secs: f64,
    pub stereo: bool,
    /// Why they could not be fetched.
    pub error: String,
}

/// Finalizes a "To memory" recording whose samples could not be fetched, with
/// the sound that reached the page while it was recorded
/// ([`give_received_sound`]). That is a mono mix, and lacks the newest sound and
/// any pre-roll from before the live view began. `params` has no samples.
pub(crate) fn finalize_received_sound(
    native: NativeSound,
    mut params: FinalizeParams,
    stopped: StoppedRecording,
    state: AppState,
) {
    let received = match stopped.place(&state) {
        SavedPlace::Closed => {
            stopped.end_live(&state);
            return;
        }
        SavedPlace::New => None,
        SavedPlace::Entry(idx) => state.library.files().with_untracked(|files| {
            files.get(idx).map(|f| {
                let samples = f.audio.samples.clone();
                // The silence before it (`live_view_source`).
                let starts_at = f
                    .audio
                    .source
                    .total_samples()
                    .saturating_sub(samples.len() as u64);
                (samples, starts_at, f.audio.sample_rate)
            })
        }),
    };
    let origin = stopped.times.as_ref().map(|t| t.origin);
    if let Some((samples, starts_at, rate)) = received {
        let (from, cut) = recorded_part(starts_at, rate, origin);
        params.samples = samples.get(from..).unwrap_or_default().to_vec();
        params.sample_rate = rate;
        if let Some(meta) = &mut params.native {
            meta.preroll_frames = meta.preroll_frames.saturating_sub(cut);
        }
        if let Some(times) = &stopped.times {
            times.starts_later(cut as f64 / f64::from(rate));
        }
    }
    if params.samples.is_empty() {
        say_recording_failed(&state, &native.error);
        stopped.end_live(&state);
        stopped.remove_entry(&state);
        return;
    }
    let kept_secs = params.samples.len() as f64 / f64::from(params.sample_rate);
    if let Some(text) = missing_sound_text(native.duration_secs - kept_secs, native.stereo) {
        state.show_error_toast(text);
    }
    finalize_recording(params, stopped, state);
}

/// Where a recording is in the received sound, whose first sample is at
/// `starts_at` in the live view: the index of the recording's first sample, and
/// how many samples of the recording's start are not there. `origin`: where the
/// recording starts, in the live view's seconds. When that is not known, all of
/// the received sound counts as the recording.
fn recorded_part(starts_at: u64, sample_rate: u32, origin: Option<f64>) -> (usize, usize) {
    let Some(origin) = origin else {
        return (0, 0);
    };
    let first = (origin * f64::from(sample_rate)).round() as i64 - starts_at as i64;
    if first >= 0 {
        (first as usize, 0)
    } else {
        (0, first.unsigned_abs() as usize)
    }
}

/// What the user is told about a recording that has only the received sound.
/// `None` when it lacks less than 0.05 s and was mono anyway.
fn missing_sound_text(missing_secs: f64, was_stereo: bool) -> Option<String> {
    let missing = (missing_secs >= 0.05)
        .then(|| format!("About {missing_secs:.1} s of sound is missing from this recording."));
    match (missing, was_stereo) {
        (missing, false) => missing,
        (None, true) => {
            Some("This recording is mono: its stereo sound couldn't be loaded.".to_string())
        }
        (Some(missing), true) => Some(format!(
            "{missing} It is mono: its stereo sound couldn't be loaded."
        )),
    }
}

/// The name of the recording's entry, or a new name when it has no entry.
fn stopped_name(stopped: &StoppedRecording, state: &AppState) -> String {
    let SavedPlace::Entry(idx) = stopped.place(state) else {
        return generate_recording_name();
    };
    state
        .library
        .files()
        .with_untracked(|files| files.get(idx).map(|f| f.name.clone()))
        .unwrap_or_else(generate_recording_name)
}

/// What the next page has to know about the recording that is being made in the browser,
/// of which the live buffers have the first `frames` frames.
pub(crate) fn about_recording(state: &AppState, fmt: &WavWriteFormat, frames: usize) -> About {
    let entry = state.live_entry_untracked();
    let name = state.library.files().with_untracked(|files| {
        let entry = files.iter().find(|f| Some(f.id) == entry);
        entry.map(|f| f.name.clone())
    });
    let name = name.unwrap_or_else(generate_recording_name);
    let preroll = state.mic.preroll_samples().get_untracked();
    let web = WebRecordingMeta {
        highpass_hz: crate::audio::webusb_mic::highpass_hz(),
        ..Default::default()
    };
    let rate = fmt.sample_rate;
    let secs = frames as f64 / f64::from(rate);
    let meta = build_recording_meta(state, rate, secs, &name, preroll, None, Some(&web));
    About {
        name,
        preroll,
        guano: meta.guano.fields,
        drive: recordings::choice_now().account(),
        ..About::of(fmt)
    }
}

/// Adds a recording of a closed tab to the file list. It is not saved, and reads
/// its sound from `pieces`. `for_drive`: whether it is uploaded.
/// `id`: of its entry. `show`: make it the open file.
pub(super) async fn open_left_recording(
    state: AppState,
    recording: Recovered,
    pieces: Rc<StoredFiles>,
    id: u64,
    show: bool,
) -> Result<(), String> {
    let recording = StreamedRecording {
        size: recording.file.size() as u64,
        handle: FileHandle::WebFile(recording.file),
        name: recording.name,
        data_end: Some(recording.data_end),
        sample_rate: recording.sample_rate,
        preroll: recording.preroll,
        upload: None,
        pieces: Some(pieces),
    };
    let stopped = StoppedRecording {
        listed: Some((id, show)),
        ..StoppedRecording::recovered()
    };
    finalize_streamed_recording(recording, &stopped, state).await
}

/// Adds a recovered recording to the file list. `handle`: the saved file.
pub(crate) async fn open_recovered(
    state: AppState,
    handle: crate::audio::streaming_source::FileHandle,
    recording: &oversample_ipc::mic::RecoveredRecording,
) -> Result<(), String> {
    let name = recording.filename.clone();
    let stopped = StoppedRecording::recovered();
    let size = recording.file_size_bytes;
    let upload = recordings::saved(&stopped.for_drive, &name, size, &handle);
    let recording = StreamedRecording {
        handle,
        name,
        size,
        data_end: None,
        sample_rate: recording.sample_rate,
        preroll: stopped.preroll_samples,
        upload,
        pieces: None,
    };
    finalize_streamed_recording(recording, &stopped, state).await
}

/// The handle of a recording in Android's shared storage.
pub(crate) fn shared_handle(uri: String) -> crate::audio::streaming_source::FileHandle {
    use crate::audio::streaming_source::FileHandle;
    if uri.starts_with("content://") {
        FileHandle::MediaStoreUri(uri)
    } else {
        FileHandle::TauriPath(uri)
    }
}

/// Fit the view to a finished recording, if it is the open file. After a
/// recording stops while listening, the new listening session is open
/// instead, and the view follows its newest sound.
///
/// The zoom is the same for every file. The scroll is the recording's own: in
/// the view signals when its view is there
/// ([`crate::components::app::view_file_id`]), and otherwise stored for it,
/// for the file-switch Effect to bring back.
fn fit_view_to_recording(
    state: &AppState,
    file_index: usize,
    time_resolution: f64,
    duration_secs: f64,
) {
    if state.library.current_index().get_untracked() != Some(file_index) {
        return;
    }
    let Some(file_id) = state.file_id_at(file_index) else {
        return;
    };
    let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
    let zoom = crate::viewport::fit_zoom(canvas_w, time_resolution, duration_secs);
    state.view.zoom_level().set(zoom);
    if crate::components::app::view_file_id() == Some(file_id) {
        state.view.scroll_offset().set(0.0);
        // The end of playback leaves the view fitted.
        if crate::audio::playback::has_position(&state) {
            state.view.pre_play_scroll().set(0.0);
        }
    } else {
        state.library.per_file_view().update(|m| {
            m.entry(file_id).or_default().view = Some(crate::state::ViewPos {
                scroll_offset: 0.0,
                zoom_level: zoom,
            });
        });
    }
}

/// Heavy tail of `finalize_recording`: WAV encode + preview + file update +
/// identity + spectrogram, run in a spawned task with cooperative yields so a
/// long recording's `encode_wav_complete` can't freeze the UI thread at Stop.
async fn finalize_in_memory_recording(
    params: FinalizeParams,
    mut stopped: StoppedRecording,
    recording_name: String,
    state: AppState,
) -> Option<u64> {
    let FinalizeParams {
        samples,
        interleaved,
        sample_rate,
        bits_per_sample,
        is_float,
        saved_path,
        file_size,
        to_be_recovered,
        native,
        web,
        copy,
    } = params;

    let duration_secs = samples.len() as f64 / sample_rate as f64;

    // ── Phase 1: Build metadata (GUANO + WAV markers) from state ────────
    let mut meta = build_recording_meta(
        &state,
        sample_rate,
        duration_secs,
        &recording_name,
        stopped.preroll_samples,
        native.as_ref(),
        web.as_ref(),
    );
    if let Some(clip) = &stopped.clip {
        let started = crate::format_time::timestamp_at(clip.started_ms);
        meta.guano.set("Timestamp", &started);
        for (key, value) in &clip.guano {
            meta.guano.set(key, value);
        }
    }

    // Whether the native side already wrote the file to disk (a "To file"
    // recording that could not stream writes the WAV at stop; shared storage
    // got it through the content:// fd). When it did, we hash that file from
    // disk in Phase 4 instead of re-encoding the whole WAV again here. A
    // "To memory" recording has no file, as in the browser.
    let shared_saved = saved_path.starts_with("shared://");
    let native_saved = !saved_path.is_empty();
    let has_disk_file = native_saved || shared_saved;
    let saved_in = if shared_saved {
        stopped.shared_uri.clone().map(shared_handle)
    } else {
        native_saved.then(|| FileHandle::TauriPath(saved_path.clone()))
    };
    let mut upload = saved_in.filter(|_| !to_be_recovered).and_then(|handle| {
        let size = file_size.unwrap_or(0);
        recordings::saved(&stopped.for_drive, &recording_name, size, &handle)
    });
    // One that gets a file gets it also when its entry is closed.
    if stopped.file_write.is_none() && matches!(stopped.place(&state), SavedPlace::Closed) {
        return None;
    }

    // Before the work below, which can take seconds.
    let copy = copy.map(|copy| {
        let drive = stopped.for_drive.account();
        copy.into_copy(state, &recording_name, meta.guano.clone(), drive)
    });

    // ── Phase 2: Encode WAV bytes — only when there is no on-disk file to hash
    // (browser and "To memory" recordings). When the native side saved the
    // WAV, skip this second O(N) encode and hash from disk instead. ─
    let samples: Arc<Vec<f32>> = samples.into();
    let raw_samples = interleaved.map(Arc::new);
    let channels: u32 = if raw_samples.is_some() { 2 } else { 1 };
    let source = Arc::new(InMemorySource {
        samples: samples.clone(),
        raw_samples: raw_samples.clone(),
        sample_rate,
        channels,
    });
    // The depth the file is written at (or was, by the native side): a depth the
    // encoder doesn't write, such as 12, is written as 16-bit.
    let write_format = crate::audio::wav::WavWriteFormat::for_f32_samples(
        sample_rate,
        channels as u16,
        bits_per_sample,
        is_float,
    );
    let (bits_per_sample, is_float) = (write_format.bits_per_sample, write_format.is_float);
    let wav_bytes: Option<Vec<u8>> = if has_disk_file {
        None
    } else {
        // Yield so the stopped recording paints before the heavy encode runs.
        crate::web_util::yield_now().await;
        Some(crate::audio::wav_encoder::encode_wav_complete(
            raw_samples.as_deref().unwrap_or(&samples),
            channels as u16,
            sample_rate,
            bits_per_sample,
            is_float,
            Some(&meta.guano),
            &meta.wav_markers,
        ))
    };
    // "To memory" was changed during the recording. If this fails, the recording is
    // shown as unsaved, and goes to Drive from memory.
    let mut written = None;
    if let (Some(wav), Some(mark)) = (&wav_bytes, stopped.file_write.take()) {
        written = write_recording(state, wav, &recording_name).await.ok();
        if let Some(handle) = &written {
            let size = wav.len() as u64;
            upload = recordings::saved(&stopped.for_drive, &recording_name, size, handle);
        }
        drop(mark);
    }
    let exact_file_size = file_size
        .or_else(|| wav_bytes.as_ref().map(|b| b.len() as u64))
        .unwrap_or(0);
    let num_samples = samples.len() as u64;
    let audio_data_size = num_samples * channels as u64 * (bits_per_sample as u64 / 8);

    let audio = AudioData {
        samples,
        source,
        sample_rate,
        channels,
        duration_secs,
        metadata: FileMetadata {
            file_size: exact_file_size,
            format: AudioFormat::Rec,
            bits_per_sample,
            is_float,
            guano: Some(meta.guano),
            data_offset: Some(crate::audio::wav::WRITE_HEADER_LEN as u64),
            data_size: Some(audio_data_size),
            zc_data: None,
            time_expansion: None,
            wav: None,
        },
    };

    // Recordings keep their offset on screen (see `canvas::display_dc`).
    let preview = compute_preview(&audio, 256, 128, 0.0);
    let audio_for_stft = audio.clone();

    // ── Phase 3: Update or create the file in state ─────────────────────
    let live_idx = match stopped.place(&state) {
        SavedPlace::Entry(idx) => Some(idx),
        SavedPlace::New => None,
        SavedPlace::Closed => return None,
    };
    let (file_index, name) = update_or_create_file(
        state,
        live_idx,
        &recording_name,
        stopped.clip.is_none(),
        None,
        audio,
        preview,
        meta.wav_markers,
        sample_rate,
    );
    // The entry moves in the list when another file is closed.
    let file_id = state.file_id_at(file_index);
    if let (Some(id), Some(files)) = (file_id, copy) {
        keep_copy_for_entry(id, files);
    }

    let save_shifted = stopped.entry_has_sound(&state, duration_secs);
    // In the same task step: the entry's columns are longer than the live
    // view's, so at the old zoom a frame would show the sound at half its width.
    fit_view_to_recording(
        &state,
        file_index,
        512.0 / sample_rate as f64,
        duration_secs,
    );

    // Wire up the file handle to the on-disk file so identity hashing (and any
    // later re-open) read from disk. A real path → TauriPath; an Android shared
    // recording lives only at its content:// URI → MediaStoreUri.
    if native_saved && !shared_saved {
        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(file_index) {
                f.file_handle = Some(crate::audio::streaming_source::FileHandle::TauriPath(
                    saved_path,
                ));
            }
        });
    } else if shared_saved {
        if let Some(uri) = stopped.shared_uri.clone() {
            state.library.files().update(|files| {
                if let Some(f) = files.get_mut(file_index) {
                    f.file_handle = Some(shared_handle(uri));
                }
            });
        }
    }

    // Mark saved if native backend already persisted the file
    if has_disk_file {
        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(file_index) {
                f.status = FileStatus::Saved;
            }
        });
    }

    let in_a_file = has_disk_file || written.is_some();
    if let (Some(file_id), Some(handle)) = (file_id, written) {
        mark_saved(state, file_id, handle);
    }
    match &wav_bytes {
        Some(wav) if !in_a_file => {
            recordings::made_in_memory(&stopped.for_drive, &name, file_id, wav)
        }
        _ => recordings::shown_as(upload.as_deref(), file_id),
    }

    // ── Phase 4: Hash computation ───────────────────────────────────────
    crate::web_util::yield_now().await;
    identify(
        state,
        file_id,
        name,
        wav_bytes,
        exact_file_size,
        audio_data_size,
    );
    if save_shifted {
        save_shifted_annotations(state, file_id);
    }

    // ── Phase 5: Spectrogram ────────────────────────────────────────────
    if let Some(file_id) = file_id {
        spawn_spectrogram_computation(audio_for_stft, file_id, state);
    }
    file_id
}

/// A stopped recording whose WAV is complete outside the app's memory.
struct StreamedRecording {
    /// Where it is: a file that the native side wrote during the recording, or a
    /// long recording of the browser ([`crate::audio::long_recording`]).
    handle: FileHandle,
    name: String,
    /// Bytes of the file.
    size: u64,
    /// Where the samples end in the file, when it is known.
    data_end: Option<u64>,
    /// The rate it was made at.
    sample_rate: u32,
    /// Frames of pre-roll at its start.
    preroll: usize,
    /// Its upload to Drive, for [`recordings::shown_as`].
    upload: Option<String>,
    /// A long recording of the browser: what `handle` reads.
    pieces: Option<Rc<StoredFiles>>,
}

/// Puts a recording that is in a file in its entry. We read just the header
/// + first ~30 s via range reads, build a `StreamingWavSource`, and update
/// the live file entry so the rest of the recording is streamed on demand.
/// Peak memory = head window (~30 s of f32), not the full recording.
async fn finalize_streamed_recording(
    recording: StreamedRecording,
    stopped: &StoppedRecording,
    state: AppState,
) -> Result<(), String> {
    use crate::audio::loader::parse_wav_header_with_file_size;
    use crate::audio::source::DEFAULT_ANALYSIS_WINDOW_SECS;
    use crate::audio::streaming_source::StreamingWavSource;
    use crate::canvas::{spectral_store, tile_cache};
    use crate::components::file_sidebar::streaming_load::scan_tail_for_guano;

    let StreamedRecording {
        handle,
        name,
        size: file_size,
        data_end,
        sample_rate: expected_sample_rate,
        preroll,
        upload,
        pieces,
    } = recording;
    // A file in the browser's storage is not one that the user has.
    let web_file = match &handle {
        FileHandle::WebFile(file) => Some(file.clone()),
        _ => None,
    };
    // Read first 64 KB for header parsing (covers fmt, optional fact, and
    // usually the data chunk start). Reads go through the handle, which is a
    // filesystem path (desktop / internal) or an Android MediaStore content://
    // URI (shared storage) read back via the media-store plugin.
    let header_size = 65536u64.min(file_size);
    let header_bytes = handle.read_range(0, header_size).await?;
    // With the end of the samples, the parser doesn't have to tell the chunks after
    // them from a data size that is too small.
    let header =
        parse_wav_header_with_file_size(&header_bytes, Some(data_end.unwrap_or(file_size)))?;
    if header.sample_rate != expected_sample_rate {
        log::warn!(
            "recording sample rate mismatch: file says {}, expected {}",
            header.sample_rate,
            expected_sample_rate,
        );
    }

    // Decode the first ~30 s into mono f32 for fast display + analysis.
    let head_frames = ((DEFAULT_ANALYSIS_WINDOW_SECS * header.sample_rate as f64) as u64)
        .min(header.total_frames);
    let bytes_per_frame = header.block_align as u64;
    let head_byte_len = head_frames * bytes_per_frame;
    let head_pcm_bytes = handle.read_range(header.data_offset, head_byte_len).await?;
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

    // GUANO chunk is typically after the data chunk in our writer — scan the
    // tail of the file for it.
    let mut guano = header.guano.clone();
    if guano.is_none() {
        let data_end = header.data_offset + header.data_size;
        if data_end < file_size {
            let tail_len = (file_size - data_end).min(65536);
            if let Ok(tail_bytes) = handle.read_range(data_end, tail_len).await {
                guano = scan_tail_for_guano(&tail_bytes, header.data_size);
            }
        }
    }

    let head_mono = Arc::new(head_mono);
    let source = Arc::new(StreamingWavSource::new(
        handle.clone(),
        &header,
        head_mono.clone(),
        head_raw,
    ));

    let duration_secs = header.total_frames as f64 / header.sample_rate as f64;
    let samples_arc = head_mono;
    let shown_frames = source.total_samples();
    let audio = AudioData {
        samples: samples_arc,
        source,
        sample_rate: header.sample_rate,
        channels: header.channels as u32,
        duration_secs,
        metadata: crate::types::FileMetadata {
            file_size,
            format: AudioFormat::Rec,
            bits_per_sample: header.bits_per_sample,
            is_float: header.is_float,
            guano,
            data_offset: Some(header.data_offset),
            data_size: Some(header.data_size),
            zc_data: None,
            time_expansion: None,
            wav: Some(header.details.clone()),
        },
    };
    // Recordings keep their offset on screen (see `canvas::display_dc`).
    let preview = crate::dsp::fft::compute_preview(&audio, 256, 128, 0.0);

    state.log_debug(
        "rec",
        format!(
        "finalize_streaming: head={} samples, preview {}x{}, dur={:.1}s, file_size={}, handle={:?}",
        audio.samples.len(), preview.width, preview.height, duration_secs, file_size, handle,
    ),
    );

    let live_idx = match stopped.place(&state) {
        SavedPlace::Entry(idx) => Some(idx),
        SavedPlace::New => None,
        SavedPlace::Closed => return Ok(()),
    };
    let (file_index, name_check) = update_or_create_file(
        state,
        live_idx,
        &name,
        // A recovered recording doesn't take the view from what the user has
        // opened, or is recording, since the app started.
        match stopped.listed {
            Some((_, show)) => show,
            None => !stopped.recovered || untrack(|| state.no_recording_open()),
        },
        stopped.listed.map(|(id, _)| id),
        audio,
        preview,
        Vec::new(),
        header.sample_rate,
    );
    let save_shifted = stopped.entry_has_sound(&state, duration_secs);

    // Display the FULL recording straight from the on-disk .wav — no 30 s cap.
    // Size the spectrogram + spectral store for the whole file and let the tile
    // scheduler compute baseline tiles on demand from the StreamingWavSource
    // (reading via read_file_range), exactly like a regular large streaming-WAV
    // load. The live capture's ~30 s circular window during recording/listening
    // is a separate buffer and is unaffected — this only governs the post-Stop
    // displayed file.
    const HOP_SIZE: usize = 512;
    let fft_size = state
        .spect
        .fft_mode()
        .get_untracked()
        .fft_for_lod(tile_cache::LOD_BASELINE);
    let total_len = shown_frames as usize;
    let total_cols = crate::dsp::fft::display_column_count(total_len, HOP_SIZE);

    // Rename the live entry to match the on-disk filename, wire up the file
    // handle, and install the full-length (empty) spectrogram metadata so the
    // renderer maps the whole recording.
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(file_index) {
            f.name = name.clone();
            f.file_handle = Some(handle.clone());
            // It can have been downloaded from the list.
            if web_file.is_none() || unsaved_list::is_saved(f.id) {
                f.status = FileStatus::Saved;
            }
            f.audio.metadata.bits_per_sample = header.bits_per_sample;
            f.audio.metadata.is_float = header.is_float;
            f.spectrogram = SpectrogramData {
                columns: Arc::new(Vec::new()),
                total_columns: total_cols,
                freq_resolution: header.sample_rate as f64 / fft_size as f64,
                time_resolution: HOP_SIZE as f64 / header.sample_rate as f64,
                max_freq: header.sample_rate as f64 / 2.0,
                sample_rate: header.sample_rate,
            };
        }
    });

    // The entry moves in the list when another file is closed during a read.
    let file_id = state.file_id_at(file_index);
    // Before the reads below, which take seconds for a long recording: until then
    // the heading offers to save it to Drive.
    let too_long = crate::audio::streaming_source::too_long_to_show;
    if let Some(text) = too_long(header.total_frames, header.sample_rate) {
        state.show_info_toast(text);
    }
    recordings::shown_as(upload.as_deref(), file_id);
    if let (Some(id), Some(pieces)) = (file_id, pieces) {
        keep_for_entry(id, pieces);
    }
    // One from the list was queued when the page loaded.
    if let Some(file) = web_file.filter(|_| stopped.listed.is_none()) {
        recordings::made_in_browser(&stopped.for_drive, &name, file_id, file);
    }

    fit_view_to_recording(
        &state,
        file_index,
        HOP_SIZE as f64 / header.sample_rate as f64,
        duration_secs,
    );

    // Place the "Recording start" cue marker at the pre-roll boundary. The native
    // side seeded the pre-roll from its listening ring (and recorded the duration
    // in GUANO on disk); this is the visual marker on the displayed file. Clamp to
    // the file length so a short listen can't push it past the end.
    if preroll > 0 {
        let pos = (preroll as u64).min(header.total_frames);
        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(file_index) {
                f.wav_markers = vec![crate::types::WavMarker {
                    id: 1,
                    position: pos,
                    label: Some("Recording start".to_string()),
                    note: None,
                }];
            }
        });
    }

    // Clear the provisional live tiles + store, init the store for the full
    // length, prefetch the initial viewport from disk, then schedule the
    // visible tiles. Remaining tiles stream in on demand as the user scrolls —
    // the same machinery as try_streaming_wav.
    if let Some(id) = file_id {
        tile_cache::clear_file(id);
        spectral_store::init(id, total_cols, fft_size);
    }

    let (start_sample, count) = crate::components::file_sidebar::streaming_load::prefetch_window(
        state,
        header.sample_rate,
        fft_size,
    );
    if let Some(f) = state
        .library
        .files()
        .get_untracked()
        .get(file_index)
        .cloned()
    {
        if let Some(streaming) = f.audio.source.as_any().downcast_ref::<StreamingWavSource>() {
            streaming.prefetch_region(start_sample, count).await;
        }
    }
    let Some(id) = file_id.filter(|id| state.file_idx_for_id(*id).is_some()) else {
        return Ok(());
    };
    tile_cache::schedule_visible_tiles_from_store(state, id, total_cols);
    state
        .viewmode
        .tile_ready_signal()
        .update(|n| *n = n.wrapping_add(1));
    wasm_bindgen_futures::spawn_local(
        crate::components::file_sidebar::streaming_load::build_streaming_overview(
            state, id, name_check,
        ),
    );

    // Compute identity hash from the file on disk so the Name field in GUANO
    // and future sidecar resolution stay consistent.
    crate::file_identity::start_identity_computation(
        state,
        id,
        name,
        file_size,
        None,
        Some(header.data_offset),
        Some(header.data_size),
        None,
    );
    if save_shifted {
        save_shifted_annotations(state, file_id);
    }

    Ok(())
}

/// Saves the annotations of a recording's entry, made while it showed the live
/// view, with their times moved to the file's
/// ([`StoppedRecording::entry_has_sound`]) and the saved file's audio details.
/// Called after its identity computation has begun, which holds the save until
/// the file's hash is known, so the set is saved under the key of the file.
fn save_shifted_annotations(state: AppState, file_id: Option<u64>) {
    let Some(id) = file_id else { return };
    let Some(idx) = state.file_idx_for_id(id) else {
        return;
    };
    let meta = state.library.files().with_untracked(|files| {
        files.get(idx).map(|f| {
            crate::annotations::AudioFileMetadata::from_audio(
                &f.audio,
                f.cached_peak_db,
                f.cached_full_peak_db,
            )
        })
    });
    if let Some(mut meta) = meta {
        state.annotations.store().update(|store| {
            if let Some(set) = store.get_mut(id) {
                if let Some(old) = set.audio_metadata.take() {
                    meta.unknown = old.unknown;
                }
                set.audio_metadata = Some(meta);
            }
        });
    }
    crate::opfs::save_annotations(state, idx);
}

/// The file name of a recording that starts now.
pub(crate) fn generate_recording_name() -> String {
    recording_name_at(js_sys::Date::now())
}

/// The file name of a recording that started at `ms` since the epoch, in local
/// time: "batcap_20261224_120000.wav".
fn recording_name_at(ms: f64) -> String {
    let at = js_sys::Date::new(&JsValue::from_f64(ms));
    format!(
        "batcap_{:04}{:02}{:02}_{:02}{:02}{:02}.wav",
        at.get_full_year(),
        at.get_month() + 1,
        at.get_date(),
        at.get_hours(),
        at.get_minutes(),
        at.get_seconds(),
    )
}

/// The name of an empty live entry made now.
fn empty_entry_name() -> String {
    let now = js_sys::Date::new_0();
    format!(
        "Live mic ({:02}:{:02}:{:02})",
        now.get_hours(),
        now.get_minutes(),
        now.get_seconds(),
    )
}

/// Shared async spectrogram computation (used by both web and Tauri modes).
pub(crate) fn spawn_spectrogram_computation(audio: AudioData, file_id: u64, state: AppState) {
    let is_open = move || state.file_idx_for_id(file_id).is_some();
    wasm_bindgen_futures::spawn_local(async move {
        let yield_promise = js_sys::Promise::new(&mut |resolve, _| {
            if let Some(w) = web_sys::window() {
                let _ = w.set_timeout_with_callback(&resolve);
            }
        });
        JsFuture::from(yield_promise).await.ok();
        if !is_open() {
            return;
        }

        // Match the active baseline FFT used by the regular file-load path and
        // the tile scheduler. A hard-coded 2048 here diverged from AdaptiveM's
        // baseline (1024; it was the default): the provisional store tiles rendered at
        // 1025 bins, then `schedule_all_tiles` re-rendered them on-demand at
        // 513 bins (because spectrogram_fft != baseline), so mid-finalize the
        // view showed tiles at two different resolutions (+ a brightness step).
        // Using the baseline keeps the store tiles, f.spectrogram metadata, and
        // any later baseline render all consistent — no re-render churn.
        let fft_size = state
            .spect
            .fft_mode()
            .get_untracked()
            .fft_for_lod(crate::canvas::tile_cache::LOD_BASELINE);
        const HOP_SIZE: usize = 512;
        const CHUNK_COLS: usize = 32;

        let total_cols = crate::dsp::fft::display_column_count(audio.samples.len(), HOP_SIZE);

        use crate::canvas::spectral_store;
        use crate::canvas::tile_cache::{self, TILE_COLS};

        // Initialise spectral store for progressive tile generation
        spectral_store::init(file_id, total_cols, fft_size);

        let n_tiles = total_cols.div_ceil(TILE_COLS);
        let mut tile_scheduled = vec![false; n_tiles];
        let mut chunk_start = 0;

        while chunk_start < total_cols {
            // The file can have been closed since the last wait.
            if !is_open() {
                return;
            }

            let chunk =
                compute_spectrogram_partial(&audio, fft_size, HOP_SIZE, chunk_start, CHUNK_COLS);

            // Insert into spectral store for progressive tile generation
            spectral_store::insert_columns(file_id, chunk_start, &chunk);

            // Check if any tile is now complete and render it synchronously
            // (must be sync — async schedule_tile_from_store races with drain_columns below)
            let first_tile = chunk_start / TILE_COLS;
            let last_tile = ((chunk_start + chunk.len()).saturating_sub(1)) / TILE_COLS;
            let mut any_tile_rendered = false;
            let tile_end_idx = last_tile.min(n_tiles.saturating_sub(1));
            for (tile_idx, scheduled) in tile_scheduled
                .iter_mut()
                .enumerate()
                .take(tile_end_idx + 1)
                .skip(first_tile)
            {
                if *scheduled {
                    continue;
                }
                let tile_start = tile_idx * TILE_COLS;
                let tile_end = (tile_start + TILE_COLS).min(total_cols);
                if spectral_store::tile_complete(file_id, tile_start, tile_end) {
                    if tile_cache::render_tile_from_store_sync(file_id, tile_idx, fft_size) {
                        any_tile_rendered = true;
                    }
                    *scheduled = true;
                }
            }
            if any_tile_rendered {
                state
                    .viewmode
                    .tile_ready_signal()
                    .update(|n| *n = n.wrapping_add(1));
            }

            chunk_start += CHUNK_COLS;

            let p = js_sys::Promise::new(&mut |resolve, _| {
                if let Some(w) = web_sys::window() {
                    let _ = w.set_timeout_with_callback(&resolve);
                }
            });
            JsFuture::from(p).await.ok();
        }

        // Drain store and assemble final SpectrogramData. A closed file has no store.
        let Some(final_columns) = spectral_store::drain_columns(file_id) else {
            return;
        };

        let freq_resolution = audio.sample_rate as f64 / fft_size as f64;
        let time_resolution = HOP_SIZE as f64 / audio.sample_rate as f64;
        let max_freq = audio.sample_rate as f64 / 2.0;

        let col_count = final_columns.len();
        let spectrogram = SpectrogramData {
            columns: final_columns.into(),
            total_columns: col_count,
            freq_resolution,
            time_resolution,
            max_freq,
            sample_rate: audio.sample_rate,
        };

        log::info!(
            "Recording spectrogram: {} columns, freq_res={:.1} Hz, time_res={:.4}s",
            spectrogram.columns.len(),
            spectrogram.freq_resolution,
            spectrogram.time_resolution
        );

        // Compute overview image for the recording
        let max_range = crate::dsp::depth_range::max_display_range_db(
            audio.metadata.bits_per_sample,
            audio.metadata.is_float,
        );
        let overview_img =
            crate::dsp::fft::compute_overview_from_spectrogram(&spectrogram, max_range);

        state.library.files().update(|files| {
            if let Some(f) = files.iter_mut().find(|f| f.id == file_id) {
                f.spectrogram = spectrogram;
                f.overview_image = overview_img;
            }
        });

        // Clear stale tiles (rendered with provisional max_magnitude) and
        // re-schedule with accurate final normalization.
        tile_cache::clear_magnitude_file(file_id);
        let file_for_tiles = state
            .library
            .files()
            .with_untracked(|files| file_with_id(files, file_id).cloned());
        if let Some(file) = file_for_tiles {
            tile_cache::schedule_all_tiles(state, file);
        }

        state.viewmode.tile_ready_signal().update(|n| *n += 1);
    });
}

#[cfg(test)]
mod tests {
    use super::{cut_out_sound, LostIn, NativeRecordingMeta, WebRecordingMeta};
    use super::{live_view_source, missing_sound_text, recorded_part};
    use crate::audio::source::ChannelView;
    use std::sync::Arc;

    #[test]
    fn received_sound_has_the_live_views_times() {
        let samples = Arc::new(vec![0.1, 0.2, 0.3]);
        let from_the_start = live_view_source(samples.clone(), 1000, 0);
        assert_eq!(
            from_the_start.read_region(ChannelView::MonoMix, 0, 9),
            *samples
        );
        // The live buffer has dropped its first 4 samples.
        let later = live_view_source(samples, 1000, 4);
        assert_eq!(later.total_samples(), 7);
        assert_eq!(
            later.read_region(ChannelView::MonoMix, 3, 9),
            [0.0, 0.1, 0.2, 0.3]
        );
    }

    #[test]
    fn a_recording_is_found_in_the_received_sound() {
        // Listened for 2 s, then recorded.
        assert_eq!(recorded_part(0, 1000, Some(2.0)), (2000, 0));
        // The live buffer had dropped its first 1.5 s by then.
        assert_eq!(recorded_part(1500, 1000, Some(2.0)), (500, 0));
        // It had dropped the recording's first 0.5 s too.
        assert_eq!(recorded_part(2500, 1000, Some(2.0)), (0, 500));
        // 3 s of pre-roll from before the live view began.
        assert_eq!(recorded_part(0, 1000, Some(-3.0)), (0, 3000));
        assert_eq!(recorded_part(1500, 1000, None), (0, 0));
    }

    #[test]
    fn metadata_says_where_sound_was_lost() {
        use oversample_ipc::mic::{LostSound, RecordingSource};
        let native = |lost| NativeRecordingMeta {
            mic: Default::default(),
            preroll_frames: 0,
            lost,
        };
        for (source, place) in [
            (RecordingSource::Cpal, LostIn::AudioSystem),
            (RecordingSource::Usb, LostIn::Usb),
        ] {
            let meta = native(Some(LostSound {
                source,
                secs: 1.5,
                mic_stopped: false,
            }));
            assert_eq!(cut_out_sound(Some(&meta), None), Some((place, 1.5)));
        }
        assert_eq!(cut_out_sound(Some(&native(None)), None), None);
        let mut web = WebRecordingMeta::default();
        assert_eq!(cut_out_sound(None, Some(&web)), None);
        web.lost_in_browser_secs = Some(0.4);
        assert_eq!(
            cut_out_sound(None, Some(&web)),
            Some((LostIn::Browser, 0.4))
        );
    }

    #[test]
    fn missing_sound_is_told_from_a_twentieth_of_a_second() {
        assert_eq!(missing_sound_text(0.04, false), None);
        assert_eq!(missing_sound_text(-0.2, false), None);
        assert_eq!(
            missing_sound_text(0.51, false).unwrap(),
            "About 0.5 s of sound is missing from this recording."
        );
        assert_eq!(
            missing_sound_text(0.0, true).unwrap(),
            "This recording is mono: its stereo sound couldn't be loaded."
        );
        assert_eq!(
            missing_sound_text(3.0, true).unwrap(),
            "About 3.0 s of sound is missing from this recording. \
             It is mono: its stereo sound couldn't be loaded."
        );
    }
}
