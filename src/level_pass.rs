//! The levels of each open file, measured over the whole file: every channel
//! and the mono mix. The app reads each file once, a piece at a time, from
//! when it is opened, and keeps the figures for this session.
//!
//! - One file is read at a time; the current file goes first.
//! - The reading goes on while audio plays. A streamed file's reading and its
//!   playback share the file's chunk cache; playback holds the chunks it is
//!   reading, so the reading can only make it read a chunk again.
//! - Figures for the part read so far are published while the reading runs
//!   ([`levels`]). Only the display uses them.
//! - When the whole file has been read, the mono mix's peak becomes the
//!   file's `cached_full_peak_db`: the peak that Full-wave auto gain uses and
//!   that is saved with the file's annotations, GUANO and Annota files. If
//!   the file is playing, a lower gain applies then and a higher one from
//!   the next play.
//!
//! - For a streamed file (one not held in memory) the reading also fills a
//!   min/max waveform envelope for each view the overview can show
//!   ([`waves`]), and computes the Spectrogram overview's columns from the
//!   mono mix it reads ([`spectrogram`]); the overview draws both as they
//!   fill. When every column is computed, the image becomes the file's
//!   `overview_image`. So the file is read once for both overviews and the
//!   levels.
//!
//! Replaces a peak scan that used `read_region`, which reads silence for the
//! chunks of a streamed file that are not loaded, so long streamed files got
//! the peak of their first 30 s or so.

use crate::canvas::display_dc::DcTarget;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::types::PreviewImage;
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::audio::source::{AudioSource, ChannelView};
use oversample_core::dsp::level_stats::{LevelAccumulator, LevelStats};
use oversample_core::dsp::overview_spectrogram::{
    image_columns_done, overview_image, OverviewColumns,
};
use oversample_core::dsp::wave_envelope::{WaveEnvelope, OVERVIEW_BUCKETS};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Frames read per piece.
const PIECE: u64 = 1 << 19;
/// Shortest time between published figures, in ms.
const PUBLISH_MS: f64 = 500.0;

/// The figures for one file at one sample rate.
#[derive(Clone, Debug)]
pub struct FileLevels {
    /// Per channel. A mono file has one, the same as `mono`.
    pub channels: Vec<LevelStats>,
    /// The mono mix, as the rest of the app mixes it (`ChannelView::MonoMix`).
    pub mono: Option<LevelStats>,
    /// Frames read so far, from the start of the file, counting any that
    /// could not be read.
    pub frames_read: u64,
    /// Frames in the file.
    pub total: u64,
    /// Frames that could not be read.
    pub missing: u64,
    /// The reading has reached the end of the file.
    pub done: bool,
    /// The file's length was estimated (some compressed files), so "the end"
    /// may not be the end.
    pub length_estimated: bool,
    /// Milliseconds from the start of the reading to these figures.
    pub elapsed_ms: f64,
}

impl FileLevels {
    /// Every frame of the file was read.
    pub fn whole_file(&self) -> bool {
        self.done && self.missing == 0 && !self.length_estimated
    }
}

/// The waveform envelope of a streamed file, for the overview: one per view,
/// filled from the start of the file as it is read. Frames that could not be
/// read leave their buckets empty, like frames not read yet.
#[derive(Clone, Debug)]
pub struct FileWaves {
    /// The mono mix (the Stereo and Mono views).
    pub mono: WaveEnvelope,
    /// Per channel; empty for a mono file.
    pub channels: Vec<WaveEnvelope>,
    /// Left minus right, for files with two or more channels.
    pub difference: Option<WaveEnvelope>,
}

impl FileWaves {
    fn new(total: u64, channels: u32) -> Self {
        let env = || WaveEnvelope::new(total, OVERVIEW_BUCKETS);
        FileWaves {
            mono: env(),
            channels: if channels > 1 {
                (0..channels).map(|_| env()).collect()
            } else {
                Vec::new()
            },
            difference: (channels > 1).then(env),
        }
    }

    /// The envelope the overview draws for channel view `view`, as
    /// `read_region` reads that view. `None` for left minus right of a mono
    /// file, which is silence.
    pub fn view(&self, view: ChannelView) -> Option<&WaveEnvelope> {
        match view {
            ChannelView::Stereo | ChannelView::MonoMix => Some(&self.mono),
            ChannelView::Channel(c) if self.channels.is_empty() => (c == 0).then_some(&self.mono),
            ChannelView::Channel(c) => self.channels.get(c as usize),
            ChannelView::Difference => self.difference.as_ref(),
        }
    }
}

/// The Spectrogram overview of a streamed file, computed from the mono mix
/// as the reading reads it.
struct SpectOverview {
    columns: OverviewColumns,
    /// The file's bit depth, which sets the image's darkest level.
    bits_per_sample: u16,
    is_float: bool,
    /// The display DC offset has been looked up and given to `columns`.
    dc_known: bool,
    /// The image of the columns computed when the figures were last
    /// published, and how many of its pixel columns show them. `None` while
    /// those columns are all silent.
    image: Option<(PreviewImage, u32)>,
    /// Every column has been computed and the image given to the file.
    finished: bool,
}

impl SpectOverview {
    /// Makes the image of the columns computed so far.
    fn publish(&mut self) {
        self.image = overview_image(
            self.columns.mags(),
            self.columns.cols(),
            self.bits_per_sample,
            self.is_float,
        )
        .map(|image| {
            let read = image_columns_done(image.width, self.columns.cols(), self.columns.done());
            (image, read)
        });
    }
}

type Key = (u64, u32);

struct Job {
    key: Key,
    source: Arc<dyn AudioSource>,
    channels: u32,
    total: u64,
    at: u64,
    per_channel: Vec<LevelAccumulator>,
    mono: LevelAccumulator,
    last_publish: f64,
    /// When the first piece was read (`Date.now()` ms).
    started: Option<f64>,
    /// Longest time, in ms, spent measuring one piece after reading it and
    /// publishing the figures, without giving the browser a turn.
    longest_block_ms: f64,
    /// Pieces read while audio was playing.
    pieces_while_playing: u32,
    /// Filled for streamed files only.
    waves: Option<FileWaves>,
    /// For streamed files only; shared with [`SPECTS`].
    spect: Option<Rc<RefCell<SpectOverview>>>,
    /// The file whose display DC offset is subtracted from the samples of
    /// its Spectrogram overview.
    dc_target: DcTarget,
}

impl Job {
    fn views(&self) -> Vec<ChannelView> {
        if self.channels <= 1 {
            vec![ChannelView::MonoMix]
        } else {
            (0..self.channels)
                .map(ChannelView::Channel)
                .chain([ChannelView::MonoMix])
                .collect()
        }
    }

    fn snapshot(&self, done: bool) -> FileLevels {
        let mono = self.mono.stats();
        let channels = if self.channels <= 1 {
            mono.iter().cloned().collect()
        } else {
            self.per_channel.iter().filter_map(|a| a.stats()).collect()
        };
        FileLevels {
            channels,
            mono,
            frames_read: self.at,
            total: self.total,
            missing: self.mono.missing(),
            done,
            length_estimated: self.source.length_is_estimated(),
            elapsed_ms: self
                .started
                .map_or(0.0, |started| js_sys::Date::now() - started),
        }
    }
}

thread_local! {
    static RESULTS: RefCell<HashMap<Key, Rc<FileLevels>>> = RefCell::new(HashMap::new());
    static WAVES: RefCell<HashMap<Key, Rc<FileWaves>>> = RefCell::new(HashMap::new());
    /// Kept after the reading ends, so the finished image can be given to
    /// the file again ([`takes_overview`]). Dropped when the file closes, or
    /// when its rate changes before the image is finished.
    static SPECTS: RefCell<HashMap<Key, Rc<RefCell<SpectOverview>>>> =
        RefCell::new(HashMap::new());
    /// Files waiting to be read, or part-read.
    static JOBS: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    static WORKER: Cell<bool> = const { Cell::new(false) };
    /// The job taken out of `JOBS` while its piece is read.
    static READING: Cell<Option<Key>> = const { Cell::new(None) };
    /// Bumped when figures are published.
    static VERSION: ArcRwSignal<u32> = ArcRwSignal::new(0);
}

fn bump() {
    VERSION.with(|v| v.update(|n| *n = n.wrapping_add(1)));
}

/// The figures for file `file` at sample rate `rate`: the part read so far,
/// or the whole file once `done`. Reactive.
pub fn levels(file: u64, rate: u32) -> Option<Rc<FileLevels>> {
    VERSION.with(|v| v.track());
    RESULTS.with(|r| r.borrow().get(&(file, rate)).cloned())
}

/// The waveform envelopes of streamed file `file` at sample rate `rate`, as
/// far as it has been read. Updated with [`levels`]. Reactive.
pub fn waves(file: u64, rate: u32) -> Option<Rc<FileWaves>> {
    VERSION.with(|v| v.track());
    WAVES.with(|w| w.borrow().get(&(file, rate)).cloned())
}

/// The Spectrogram overview of streamed file `file` at sample rate `rate` as
/// far as it has been read: the image, and how many of its pixel columns,
/// from the left, show the part read. The other pixel columns are empty.
/// `None` before anything above silence has been read. Updated with
/// [`levels`]. Reactive.
pub fn spectrogram(file: u64, rate: u32) -> Option<(PreviewImage, u32)> {
    VERSION.with(|v| v.track());
    SPECTS.with(|s| s.borrow().get(&(file, rate))?.borrow().image.clone())
}

/// True when the reading computes the Spectrogram overview of streamed file
/// `file` at its present sample rate: it is computing it, or has finished it,
/// in which case the finished image is given to the file again if the file
/// has none. False when the reading does not cover the file, so the caller
/// builds the overview itself.
pub fn takes_overview(state: AppState, file: u64) -> bool {
    let Some(idx) = state.file_idx_for_id(file) else {
        return false;
    };
    let Some(rate) = state
        .library
        .files()
        .with_untracked(|files| files.get(idx).map(|f| f.audio.sample_rate))
    else {
        return false;
    };
    let Some(spect) = SPECTS.with(|s| s.borrow().get(&(file, rate)).cloned()) else {
        return false;
    };
    if spect.borrow().finished {
        give_overview(state, (file, rate), &spect);
    }
    true
}

/// Makes the finished Spectrogram overview, once every column has been
/// computed, and gives it to the file if it is still open at the same sample
/// rate.
fn give_overview(state: AppState, (id, rate): Key, spect: &RefCell<SpectOverview>) {
    if !spect.borrow().finished {
        let mut spect = spect.borrow_mut();
        spect.finished = true;
        spect.publish();
    }
    let Some(idx) = state.file_idx_for_id(id) else {
        return;
    };
    let image = spect.borrow().image.clone();
    let Some((image, _)) = image else {
        log::info!("level pass: file {id} is silent, no Spectrogram overview");
        return;
    };
    let cols = spect.borrow().columns.cols();
    let mut given = false;
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            if f.audio.sample_rate == rate {
                f.overview_image = Some(image);
                given = true;
            }
        }
    });
    if given {
        state
            .viewmode
            .tile_ready_signal()
            .update(|n| *n = n.wrapping_add(1));
        log::info!("level pass: file {id} Spectrogram overview complete ({cols} columns)");
    }
}

/// Queue the file with id `file` to be read, unless it has been read or is
/// waiting at its present sample rate.
pub fn ensure(state: AppState, file: u64) {
    let found = state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file).map(|f| {
            (
                f.audio.source.clone(),
                f.audio.sample_rate,
                f.audio.channels,
                f.audio.metadata.zc_data.is_some() || f.is_recording || f.is_live_listen,
                DcTarget::of(f),
                (f.audio.metadata.bits_per_sample, f.audio.metadata.is_float),
            )
        })
    });
    let Some((source, rate, channels, skip, dc_target, (bits_per_sample, is_float))) = found else {
        return;
    };
    let total = source.total_samples();
    // Zero-crossing files have no waveform to measure, and a recording still
    // being made has no end yet.
    if skip || total == 0 {
        return;
    }
    let key = (file, rate);
    if RESULTS.with(|r| {
        r.borrow()
            .get(&key)
            .is_some_and(|l| l.done && l.total == total)
    }) || READING.with(|r| r.get()) == Some(key)
        || JOBS.with(|j| j.borrow().iter().any(|job| job.key == key))
    {
        return;
    }
    let streamed = !source.is_fully_loaded();
    // The DC offset is looked up before the first piece is measured.
    let spect = streamed
        .then(|| OverviewColumns::new(total, rate, 0.0))
        .flatten()
        .map(|columns| {
            Rc::new(RefCell::new(SpectOverview {
                columns,
                bits_per_sample,
                is_float,
                dc_known: false,
                image: None,
                finished: false,
            }))
        });
    if let Some(spect) = spect.as_ref() {
        SPECTS.with(|s| s.borrow_mut().insert(key, spect.clone()));
    }
    JOBS.with(|j| {
        j.borrow_mut().push(Job {
            key,
            channels,
            total,
            at: 0,
            per_channel: (0..channels.max(1))
                .map(|_| LevelAccumulator::new())
                .collect(),
            mono: LevelAccumulator::new(),
            last_publish: 0.0,
            started: None,
            longest_block_ms: 0.0,
            pieces_while_playing: 0,
            waves: streamed.then(|| FileWaves::new(total, channels)),
            spect,
            dc_target,
            source,
        })
    });
    if !WORKER.with(|w| w.replace(true)) {
        spawn_local(work(state));
    }
}

/// Start reading the file at list position `file_index` when it is opened.
/// A file of 30 s or less gets the peak of its first 30 s as its whole-file
/// peak straight away; the reading replaces it with the same value.
pub fn start(state: AppState, file_index: usize) {
    let Some((id, short, peak)) = state.library.files().with_untracked(|files| {
        files
            .get(file_index)
            .map(|f| (f.id, f.audio.duration_secs <= 30.0, f.cached_peak_db))
    }) else {
        return;
    };
    if short {
        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(file_index) {
                f.cached_full_peak_db = peak;
            }
        });
    }
    ensure(state, id);
}

/// The key of the file the worker should read next: the current file if it
/// is waiting, otherwise the one queued first. Drops jobs for files that were
/// closed or whose sample rate changed.
fn next_job(state: AppState) -> Option<Key> {
    let open: HashMap<u64, u32> = state
        .library
        .files()
        .with_untracked(|files| files.iter().map(|f| (f.id, f.audio.sample_rate)).collect());
    let current = state.current_file_id();
    // A finished overview at another rate is kept, for when the file's rate
    // is changed back.
    SPECTS.with(|s| {
        s.borrow_mut().retain(|key, spect| {
            open.get(&key.0)
                .is_some_and(|rate| *rate == key.1 || spect.borrow().finished)
        })
    });
    JOBS.with(|j| {
        let mut jobs = j.borrow_mut();
        jobs.retain(|job| open.get(&job.key.0) == Some(&job.key.1));
        jobs.iter()
            .find(|job| Some(job.key.0) == current)
            .or_else(|| jobs.first())
            .map(|job| job.key)
    })
}

async fn work(state: AppState) {
    loop {
        crate::web_util::yield_now().await;
        let Some(key) = next_job(state) else {
            WORKER.with(|w| w.set(false));
            return;
        };
        // Take the job out while its piece is read, so `ensure` and
        // `next_job` can run meanwhile.
        let Some(mut job) = JOBS.with(|j| {
            let mut jobs = j.borrow_mut();
            let at = jobs.iter().position(|job| job.key == key)?;
            Some(jobs.remove(at))
        }) else {
            continue;
        };
        READING.with(|r| r.set(Some(key)));
        job.started.get_or_insert_with(js_sys::Date::now);
        if let Some(spect) = job.spect.clone() {
            if !spect.borrow().dc_known {
                // The same offset the main view removes. Loaders record the
                // mono mix's offset with the file, so this reads nothing for
                // them.
                let dc = crate::canvas::display_dc::offset(
                    job.dc_target,
                    job.source.as_ref(),
                    ChannelView::MonoMix,
                )
                .await
                .unwrap_or(0.0);
                let mut spect = spect.borrow_mut();
                spect.columns.set_dc(dc);
                spect.dc_known = true;
            }
        }
        if state.playback.is_playing().get_untracked() {
            job.pieces_while_playing += 1;
        }
        // An MP3 or Ogg file's length is an estimate until its end has been
        // decoded, and is corrected then.
        job.total = job.source.total_samples().max(1);
        let len = PIECE.min(job.total.saturating_sub(job.at)) as usize;
        let views = job.views();
        let read = crate::audio::streaming_source::read_views_ready(
            job.source.as_ref(),
            &views,
            job.at,
            len,
        )
        .await
        .views;
        let block_start = js_sys::Date::now();
        // Decoding the last piece of an MP3 or Ogg file can find its end
        // before the estimated length: the frames after the end do not count
        // as missing.
        job.total = job.source.total_samples().max(1);
        let len = len.min(job.total.saturating_sub(job.at) as usize);
        match read {
            Some(read) => {
                let (mono, channels) = read.split_last().expect("at least one view");
                let mono = &mono[..mono.len().min(len)];
                job.mono.push(mono);
                job.mono.gap((len - mono.len()) as u64);
                if job.channels > 1 {
                    for (acc, samples) in job.per_channel.iter_mut().zip(channels) {
                        let samples = &samples[..samples.len().min(len)];
                        acc.push(samples);
                        acc.gap((len - samples.len()) as u64);
                    }
                }
                if let Some(waves) = job.waves.as_mut() {
                    waves.mono.push(job.at, mono);
                    for (env, samples) in waves.channels.iter_mut().zip(channels) {
                        env.push(job.at, &samples[..samples.len().min(len)]);
                    }
                    if let (Some(env), [left, right, ..]) = (waves.difference.as_mut(), channels) {
                        let n = left.len().min(right.len()).min(len);
                        env.push_with(job.at, n, |i| left[i] - right[i]);
                    }
                }
                if let Some(spect) = job.spect.as_ref() {
                    let mut spect = spect.borrow_mut();
                    spect.columns.push(job.at, mono);
                    spect
                        .columns
                        .gap(job.at + mono.len() as u64, (len - mono.len()) as u64);
                }
            }
            None => {
                job.mono.gap(len as u64);
                for acc in &mut job.per_channel {
                    acc.gap(len as u64);
                }
                if let Some(spect) = job.spect.as_ref() {
                    spect.borrow_mut().columns.gap(job.at, len as u64);
                }
            }
        }
        job.at += len as u64;

        let done = job.at >= job.total;
        if let Some(spect) = job.spect.as_ref() {
            if done {
                // If the file turned out shorter than when its columns were
                // planned, the columns past its end are drawn as silence.
                spect.borrow_mut().columns.finish();
            }
            let complete = {
                let s = spect.borrow();
                s.columns.is_complete() && !s.finished
            };
            if complete {
                give_overview(state, job.key, spect);
            }
        }
        let now = js_sys::Date::now();
        if done || now - job.last_publish >= PUBLISH_MS {
            job.last_publish = now;
            let levels = job.snapshot(done);
            if done {
                log::info!(
                    "level pass: file {} read in {:.0} ms, {} of its pieces while playing, longest piece {:.1} ms",
                    job.key.0,
                    levels.elapsed_ms,
                    job.pieces_while_playing,
                    job.longest_block_ms,
                );
                finish(state, job.key, &levels);
            }
            RESULTS.with(|r| r.borrow_mut().insert(job.key, Rc::new(levels)));
            if let Some(waves) = job.waves.as_ref() {
                WAVES.with(|w| w.borrow_mut().insert(job.key, Rc::new(waves.clone())));
            }
            if let Some(spect) = job.spect.as_ref() {
                let mut spect = spect.borrow_mut();
                if !spect.finished {
                    spect.publish();
                }
            }
            bump();
        }
        job.longest_block_ms = job.longest_block_ms.max(js_sys::Date::now() - block_start);
        if !done {
            JOBS.with(|j| j.borrow_mut().insert(0, job));
        }
        READING.with(|r| r.set(None));
    }
}

/// Sets the file's whole-file peak from the mono mix once every frame has
/// been read, replacing any earlier value (including one restored from a
/// saved annotation file), and saves it with the file's annotations when it
/// changed.
fn finish(state: AppState, (id, rate): Key, levels: &FileLevels) {
    if !levels.whole_file() {
        log::info!(
            "level pass: file {id} not read in full ({} of {} frames missing{}), whole-file peak not set",
            levels.missing,
            levels.total,
            if levels.length_estimated { ", length estimated" } else { "" },
        );
        return;
    }
    let Some(mono) = levels.mono.as_ref() else {
        return;
    };
    let peak = mono.raw_peak();
    let peak_db = (peak > 1e-10).then(|| 20.0 * (peak as f64).log10());
    let Some(idx) = state.file_idx_for_id(id) else {
        return;
    };
    let changed = state.library.files().with_untracked(|files| {
        files
            .get(idx)
            .is_some_and(|f| f.audio.sample_rate == rate && f.cached_full_peak_db != peak_db)
    });
    if !changed {
        return;
    }
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            f.cached_full_peak_db = peak_db;
        }
    });
    // Playing with Full-wave Auto gain: a lower gain applies now, a higher
    // one from the next play.
    if state.current_file_id() == Some(id) {
        crate::audio::playback::whole_file_peak_changed(&state, id);
    }
    if crate::opfs::saved_full_peak_differs(state, idx, peak_db) {
        crate::opfs::save_annotations(state, idx);
    }
}
