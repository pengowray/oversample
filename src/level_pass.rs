//! The levels of each open file, measured over the whole file: every channel
//! and the mono mix. The app reads each file once, from when it is opened, and
//! keeps the figures until it is closed.
//!
//! The reading is a scan ([`Levels`], `measure::Ask::scan_opened`):
//! one file is read at a time, the current file first, and while audio plays
//! too.
//!
//! - A streamed file's reading and its playback share the file's chunk cache;
//!   playback holds the chunks it is reading, so the reading can only make it
//!   read a chunk again.
//! - Figures for the part read so far are there while the reading runs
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
//! - For a file with more than 2 channels it does the same for every choice
//!   of the channel menu, so another choice needs no new reading: its peak
//!   ([`FileLevels::played_peak`]), its envelope and its Spectrogram overview
//!   ([`show_view`] changes which one is drawn).
//!
//! - For a file with a sample rate above 48 kHz the reading also looks for
//!   sound above hearing range ([`has_ultrasound`]): such a rate alone does
//!   not mean that there is any.

use crate::canvas::display_dc::DcTarget;
use crate::measure::{self, Ask, Going};
use crate::pip::focus::{SoundId, SoundKey};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::types::PreviewImage;
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::audio::channel_layout::choices;
use oversample_core::audio::source::{view_read, AudioSource, ChannelView, ViewRead};
use oversample_core::dsp::level_stats::{LevelAccumulator, LevelStats};
use oversample_core::dsp::overview_spectrogram::{
    image_columns_done, overview_column_count, overview_image, overview_image_or_black,
    OverviewColumns,
};
use oversample_core::dsp::ultrasonic::{is_ultrasonic_rate, UltrasoundCheck};
use oversample_core::dsp::wave_envelope::{WaveEnvelope, OVERVIEW_BUCKETS};
use oversample_core::measure::{Block, Next, Pace, Reading, Scan};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The figures for one file at one sample rate.
#[derive(Clone, Debug)]
pub struct FileLevels {
    /// Per channel. A mono file has one, the same as `mono`.
    pub channels: Vec<LevelStats>,
    /// The mono mix, as the rest of the app mixes it (`ChannelView::MonoMix`).
    pub mono: Option<LevelStats>,
    /// For a file with more than 2 channels, the highest sample value of each
    /// choice that is heard in stereo: the larger of its two sides.
    pub stereo_peaks: Vec<(ChannelView, f32)>,
    /// For a file with 2 channels, the highest `|left - right|` of any frame.
    pub left_right_difference: Option<f32>,
    /// The part read so far has sound above hearing range.
    pub ultrasound: bool,
    /// Frames read so far, from the start of the file, counting any that
    /// could not be read.
    pub frames_read: u64,
    /// Frames in the file.
    pub total: u64,
    /// Frames that could not be read.
    pub missing: u64,
    /// The reading has reached the end of the file.
    pub done: bool,
    /// Milliseconds from the start of the reading to these figures.
    pub elapsed_ms: f64,
}

impl FileLevels {
    /// Every frame of the file was read.
    pub fn whole_file(&self) -> bool {
        self.done && self.missing == 0
    }

    /// The highest sample value that playing `view` of a file with more than
    /// 2 channels sends to either speaker, before the playback filters.
    /// `view` is as `shown_view` gives it.
    pub fn played_peak(&self, view: ChannelView) -> Option<f32> {
        match view {
            ChannelView::MonoMix => self.mono.as_ref().map(|m| m.raw_peak()),
            ChannelView::Channel(c) => self.channels.get(c as usize).map(|s| s.raw_peak()),
            view => self
                .stereo_peaks
                .iter()
                .find(|(v, _)| *v == view)
                .map(|(_, peak)| *peak),
        }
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
    /// Left minus right, for files with 2 channels.
    pub difference: Option<WaveEnvelope>,
    /// For files with more than 2 channels: each choice that is heard in
    /// stereo, as the average of its two sides.
    pub stereo: Vec<(ChannelView, WaveEnvelope)>,
}

impl FileWaves {
    fn new(total: u64, channels: u32, stereo: &[StereoChannels]) -> Self {
        let env = || WaveEnvelope::new(total, OVERVIEW_BUCKETS);
        FileWaves {
            mono: env(),
            channels: if channels > 1 {
                (0..channels).map(|_| env()).collect()
            } else {
                Vec::new()
            },
            difference: (channels == 2).then(env),
            stereo: stereo.iter().map(|s| (s.view, env())).collect(),
        }
    }

    /// The envelope the overview draws for channel view `view`, which is as
    /// `shown_view` gives it.
    pub fn view(&self, view: ChannelView) -> Option<&WaveEnvelope> {
        match view {
            ChannelView::Stereo | ChannelView::MonoMix => Some(&self.mono),
            ChannelView::Channel(c) if self.channels.is_empty() => (c == 0).then_some(&self.mono),
            ChannelView::Channel(c) => self.channels.get(c as usize),
            ChannelView::Difference => self.difference.as_ref(),
            view => self
                .stereo
                .iter()
                .find(|(v, _)| *v == view)
                .map(|(_, env)| env),
        }
    }
}

/// A choice heard in stereo of a file with more than 2 channels, and the
/// channels that make up its left and right, each with how much of it.
struct StereoChannels {
    view: ChannelView,
    sides: [Vec<(u32, f32)>; 2],
}

impl StereoChannels {
    /// Every choice heard in stereo of `source`; none for a file with 1 or 2
    /// channels.
    fn all(source: &dyn AudioSource) -> Vec<Self> {
        let channels = source.channel_count();
        if channels <= 2 {
            return Vec::new();
        }
        let parts = |view| match view_read(source, view) {
            ViewRead::Mixed(parts) => parts,
            ViewRead::Direct(_) => Vec::new(),
        };
        choices(channels, source.channel_layout().as_ref())
            .0
            .into_iter()
            .filter_map(|view| match source.played_views(view)[..] {
                [left, right] => Some(StereoChannels {
                    view,
                    sides: [parts(left), parts(right)],
                }),
                _ => None,
            })
            .collect()
    }

    /// Left and right of the first `len` frames of `channels`.
    fn mix(&self, channels: &[Vec<f32>], len: usize) -> [Vec<f32>; 2] {
        [0, 1].map(|side| {
            let mut out = vec![0.0f32; len];
            for &(channel, part) in &self.sides[side] {
                for (sum, sample) in out.iter_mut().zip(&channels[channel as usize]) {
                    *sum += sample * part;
                }
            }
            out
        })
    }
}

/// The Spectrogram overview of a streamed file, computed from the samples as
/// the reading reads them.
struct SpectOverview {
    /// The mono mix, and for a file with more than 2 channels each other
    /// choice of the channel menu.
    views: Vec<(ChannelView, OverviewColumns)>,
    /// Which of `views` the display shows.
    shown: usize,
    /// The file's bit depth, which sets the image's darkest level.
    bits_per_sample: u16,
    is_float: bool,
    /// The image of the columns computed when the figures were last
    /// published, and how many of its pixel columns show them. `None` while
    /// those columns are all silent.
    image: Option<(PreviewImage, u32)>,
    /// Every column has been computed, and `image` shows them.
    finished: bool,
}

impl SpectOverview {
    /// The columns of the view the display shows.
    fn columns(&self) -> &OverviewColumns {
        &self.views[self.shown].1
    }

    /// The columns of `view`, when it is one of `views`.
    fn of_view(&mut self, view: ChannelView) -> Option<&mut OverviewColumns> {
        self.views
            .iter_mut()
            .find(|(v, _)| *v == view)
            .map(|(_, columns)| columns)
    }

    /// Makes the image of the columns computed so far.
    fn publish(&mut self) {
        let columns = self.columns();
        // A silent channel of a file with more than 2 is drawn black.
        let image = if self.views.len() > 1 {
            overview_image_or_black
        } else {
            overview_image
        };
        self.image = image(
            columns.mags(),
            columns.cols(),
            self.bits_per_sample,
            self.is_float,
        )
        .map(|image| {
            let read = image_columns_done(image.width, columns.cols(), columns.done());
            (image, read)
        });
    }
}

/// The views a Spectrogram overview is computed for: the mono mix, then the
/// other choices of a file with more than 2 channels.
fn overview_views(source: &dyn AudioSource) -> Vec<ChannelView> {
    let mut views = vec![ChannelView::MonoMix];
    let channels = source.channel_count();
    if channels > 2 {
        let (stereo, mono) = choices(channels, source.channel_layout().as_ref());
        views.extend(stereo);
        views.extend(mono.into_iter().filter(|v| *v != ChannelView::MonoMix));
    }
    views
}

/// Reads a file for its levels, and a streamed one for its overviews.
struct Levels {
    source: Arc<dyn AudioSource>,
    total: u64,
    /// Frames read, or found to be unreadable.
    at: u64,
    /// Empty for a mono file.
    per_channel: Vec<LevelAccumulator>,
    mono: LevelAccumulator,
    /// The choices heard in stereo of a file with more than 2 channels, and
    /// the highest sample value of each so far.
    stereo: Vec<(StereoChannels, f32)>,
    /// See [`FileLevels::left_right_difference`].
    left_right_difference: f32,
    /// Looks for sound above hearing range in the mono mix. `None` for a file
    /// whose sample rate can't hold any.
    ultrasound: Option<UltrasoundCheck>,
    /// When the first block was read (ms).
    started: Option<f64>,
    /// Filled for streamed files only.
    waves: Option<FileWaves>,
    /// For streamed files only; shared with what the readers get.
    spect: Option<Rc<RefCell<SpectOverview>>>,
    /// The file whose display DC offset is subtracted from the samples of
    /// its Spectrogram overview.
    dc_target: DcTarget,
}

/// What the reading of a file gives.
struct LevelsOut {
    levels: Rc<FileLevels>,
    waves: Option<Rc<FileWaves>>,
    /// Stays after the reading, so that another view can be shown
    /// ([`show_view`]) and the finished image given to the file again
    /// ([`takes_overview`]).
    spect: Option<Rc<RefCell<SpectOverview>>>,
}

/// How a streamed file's samples are drawn in its Spectrogram overview.
struct Drawn {
    /// The view the display shows, as `shown_view` gives it.
    shown: ChannelView,
    bits_per_sample: u16,
    is_float: bool,
}

impl Levels {
    fn new(source: Arc<dyn AudioSource>, rate: u32, dc_target: DcTarget, drawn: Drawn) -> Self {
        let total = source.total_samples();
        let channels = source.channel_count();
        let streamed = !source.is_fully_loaded();
        // The DC offset is looked up before the first block.
        let spect = streamed
            .then(|| OverviewColumns::new(total, rate, 0.0))
            .flatten()
            .map(|columns| {
                let views: Vec<_> = overview_views(source.as_ref())
                    .into_iter()
                    .map(|view| (view, columns.clone()))
                    .collect();
                Rc::new(RefCell::new(SpectOverview {
                    // Files with 1 or 2 channels always show the mono mix.
                    shown: (views.iter().position(|(v, _)| *v == drawn.shown)).unwrap_or(0),
                    views,
                    bits_per_sample: drawn.bits_per_sample,
                    is_float: drawn.is_float,
                    image: None,
                    finished: false,
                }))
            });
        let stereo = StereoChannels::all(source.as_ref());
        let accumulators = if channels > 1 { channels } else { 0 };
        Self {
            total,
            at: 0,
            per_channel: (0..accumulators).map(|_| LevelAccumulator::new()).collect(),
            mono: LevelAccumulator::new(),
            left_right_difference: 0.0,
            ultrasound: is_ultrasonic_rate(rate)
                .then(|| UltrasoundCheck::new(rate, drawn.bits_per_sample, drawn.is_float)),
            started: None,
            waves: streamed.then(|| FileWaves::new(total, channels, &stereo)),
            stereo: stereo.into_iter().map(|s| (s, 0.0)).collect(),
            spect,
            dc_target,
            source,
        }
    }

    fn out(&self, done: bool) -> LevelsOut {
        let mono = self.mono.stats();
        let channel_count = self.per_channel.len();
        let channels = if self.per_channel.is_empty() {
            mono.iter().cloned().collect()
        } else {
            self.per_channel.iter().filter_map(|a| a.stats()).collect()
        };
        LevelsOut {
            levels: Rc::new(FileLevels {
                channels,
                mono,
                stereo_peaks: (self.stereo.iter())
                    .map(|(s, peak)| (s.view, *peak))
                    .collect(),
                left_right_difference: (channel_count == 2).then_some(self.left_right_difference),
                ultrasound: self.ultrasound.as_ref().is_some_and(|u| u.found()),
                frames_read: self.at,
                total: self.total,
                missing: self.mono.missing(),
                done,
                elapsed_ms: self.started.map_or(0.0, |at| measure::now_ms() - at),
            }),
            waves: self.waves.clone().map(Rc::new),
            spect: self.spect.clone(),
        }
    }
}

impl Scan for Levels {
    const NAME: &'static str = "levels";
    /// Other results can't push it out: the whole file would be read again
    /// for its peak.
    const STAYS: bool = true;
    type Settings = ();
    type Out = LevelsOut;

    /// Each channel, then the mono mix.
    async fn next(&mut self, _: &impl Pace) -> Option<Next> {
        if self.started.is_some() {
            return Some(Next::Done);
        }
        self.started = Some(measure::now_ms());
        if let Some(spect) = &self.spect {
            // The same offsets the main view removes. Loaders record the mono
            // mix's offset with the file, so this reads nothing for them. The
            // other views' offsets are measured from the part of the file held
            // in memory.
            let views: Vec<ChannelView> = spect.borrow().views.iter().map(|(v, _)| *v).collect();
            for view in views {
                let dc =
                    crate::canvas::display_dc::offset(self.dc_target, self.source.as_ref(), view)
                        .await
                        .unwrap_or(0.0);
                if let Some(columns) = spect.borrow_mut().of_view(view) {
                    columns.set_dc(dc);
                }
            }
        }
        let views = (0..self.per_channel.len() as u32)
            .map(ChannelView::Channel)
            .chain([ChannelView::MonoMix])
            .collect();
        Some(Next::Read(Reading::whole(views, self.total)))
    }

    async fn block(&mut self, block: &Block<'_>, pace: &impl Pace) -> Option<()> {
        let channels = self.per_channel.len();
        let (mono, missing) = block.view(channels);
        self.mono.push(mono);
        self.mono.gap(missing);
        if let Some(ultrasound) = self.ultrasound.as_mut() {
            ultrasound.push(mono);
            if missing > 0 {
                ultrasound.gap();
            }
        }
        for (c, acc) in self.per_channel.iter_mut().enumerate() {
            let (samples, missing) = block.view(c);
            acc.push(samples);
            acc.gap(missing);
        }
        if channels == 2 {
            let (left, right) = (block.view(0).0, block.view(1).0);
            self.left_right_difference = (left.iter().zip(right))
                .fold(self.left_right_difference, |most, (l, r)| {
                    most.max((l - r).abs())
                });
        }
        // Frames that could not be read stay empty in the envelopes.
        if let Some(waves) = self.waves.as_mut() {
            waves.mono.push(block.at, mono);
            for (c, env) in waves.channels.iter_mut().enumerate() {
                env.push(block.at, block.view(c).0);
            }
            if let Some(env) = waves.difference.as_mut() {
                let (left, right) = (block.view(0).0, block.view(1).0);
                let n = left.len().min(right.len());
                env.push_with(block.at, n, |i| left[i] - right[i]);
            }
        }
        if let Some(spect) = self.spect.as_ref() {
            for (view, columns) in spect.borrow_mut().views.iter_mut() {
                let (samples, missing) = match view {
                    ChannelView::MonoMix => (mono, missing),
                    ChannelView::Channel(c) => block.view(*c as usize),
                    // Heard in stereo: below.
                    _ => continue,
                };
                columns.push(block.at, samples);
                columns.gap(block.at + samples.len() as u64, missing);
            }
        }
        let read = block.views.map_or(&[][..], |v| &v[..channels]);
        let have = (0..channels).map(|c| block.view(c).0.len()).min();
        let have = have.unwrap_or(0);
        for (i, (stereo, peak)) in self.stereo.iter_mut().enumerate() {
            // Adding up the channels takes a few ms for each choice.
            pace.rest().await?;
            let [mut left, right] = match read {
                [] => [Vec::new(), Vec::new()],
                read => stereo.mix(read, have),
            };
            *peak = left.iter().chain(&right).fold(*peak, |p, s| p.max(s.abs()));
            for (l, r) in left.iter_mut().zip(&right) {
                *l = (*l + r) / 2.0;
            }
            if let Some(waves) = self.waves.as_mut() {
                waves.stereo[i].1.push(block.at, &left);
            }
            if let Some(spect) = self.spect.as_ref() {
                if let Some(columns) = spect.borrow_mut().of_view(stereo.view) {
                    columns.push(block.at, &left);
                    columns.gap(block.at + have as u64, (block.len - have) as u64);
                }
            }
        }
        self.at = block.at + block.len as u64;
        Some(())
    }

    fn so_far(&mut self) -> Option<LevelsOut> {
        if let Some(spect) = &self.spect {
            spect.borrow_mut().publish();
        }
        Some(self.out(false))
    }

    fn finish(self) -> LevelsOut {
        if let Some(spect) = &self.spect {
            let mut spect = spect.borrow_mut();
            for (_, columns) in spect.views.iter_mut() {
                columns.finish();
            }
            spect.finished = true;
            spect.publish();
        }
        self.out(true)
    }

    fn bytes(out: &LevelsOut) -> usize {
        let of_wave = |w: &WaveEnvelope| w.bytes();
        let waves = out.waves.as_ref().map_or(0, |w| {
            let channels = w.channels.iter().chain(&w.difference);
            let all = channels.chain(w.stereo.iter().map(|(_, e)| e));
            of_wave(&w.mono) + all.map(of_wave).sum::<usize>()
        });
        let spect = out.spect.as_ref().map_or(0, |s| {
            let s = s.borrow();
            let image = s.image.as_ref().map_or(0, |(i, _)| i.pixels.len());
            image + s.views.iter().map(|(_, c)| c.bytes()).sum::<usize>()
        });
        std::mem::size_of::<FileLevels>() + waves + spect
    }
}

/// Which sound is read. Every channel is, whichever the user has chosen.
fn sound_id(file: u64, rate: u32, source: &Arc<dyn AudioSource>) -> SoundId {
    let key = SoundKey {
        file: Some(file),
        session: 0,
        rate,
        view: ChannelView::MonoMix,
    };
    SoundId::new(key, Some(source))
}

/// What there is now, `None` before anything has been read. Reactive.
fn out(file: u64, rate: u32, source: &Arc<dyn AudioSource>) -> Option<Rc<LevelsOut>> {
    let looked = measure::look::<Levels>(&sound_id(file, rate, source), &());
    looked.out.filter(|out| out.levels.frames_read > 0)
}

/// The figures for file `file`, whose sound is `source` at sample rate `rate`:
/// the part read so far, or the whole file once `done`. Reactive.
pub fn levels(file: u64, rate: u32, source: &Arc<dyn AudioSource>) -> Option<Rc<FileLevels>> {
    out(file, rate, source).map(|out| out.levels.clone())
}

/// The highest `|left - right|` of any frame of file `file`, which has 2
/// channels: 0 when they are identical. `None` until the whole file has been
/// read. Reactive.
pub fn left_right_difference(file: u64, rate: u32, source: &Arc<dyn AudioSource>) -> Option<f32> {
    levels(file, rate, source)
        .filter(|l| l.whole_file())?
        .left_right_difference
}

/// File `file` has sound above hearing range in the part read so far. `None`
/// before any of it has been read. Reactive.
pub fn has_ultrasound(file: u64, rate: u32, source: &Arc<dyn AudioSource>) -> Option<bool> {
    levels(file, rate, source).map(|l| l.ultrasound)
}

/// [`left_right_difference`] of the current file. Reactive.
pub fn current_left_right_difference(state: AppState) -> Option<f32> {
    let id = state.current_file_id_tracked()?;
    let (rate, source) = state.library.files().with(|files| {
        let audio = &files.iter().find(|f| f.id == id)?.audio;
        Some((audio.sample_rate, audio.source.clone()))
    })?;
    left_right_difference(id, rate, &source)
}

/// The current file has 2 channels that are the same in every frame. False
/// until the whole file has been read. Reactive.
pub fn current_channels_identical(state: AppState) -> bool {
    current_left_right_difference(state) == Some(0.0)
}

/// The waveform envelopes of a streamed file, as far as it has been read.
/// Updated with [`levels`]. Reactive.
pub fn waves(file: u64, rate: u32, source: &Arc<dyn AudioSource>) -> Option<Rc<FileWaves>> {
    out(file, rate, source)?.waves.clone()
}

/// The Spectrogram overview of a streamed file as far as it has been read: the
/// image, and how many of its pixel columns, from the left, show the part
/// read. The other pixel columns are empty. `None` before anything above
/// silence has been read. Updated with [`levels`]. Reactive.
pub fn spectrogram(
    file: u64,
    rate: u32,
    source: &Arc<dyn AudioSource>,
) -> Option<(PreviewImage, u32)> {
    let out = out(file, rate, source)?;
    let image = out.spect.as_ref()?.borrow().image.clone();
    image
}

/// `f` of the columns of each view of [`spectrogram`]. For the end-to-end
/// tests.
pub fn with_overview_columns<T>(
    file: u64,
    rate: u32,
    source: &Arc<dyn AudioSource>,
    f: impl Fn(ChannelView, &OverviewColumns) -> T,
) -> Option<Vec<T>> {
    let out = out(file, rate, source)?;
    let spect = out.spect.as_ref()?.borrow();
    Some(spect.views.iter().map(|(v, c)| f(*v, c)).collect())
}

/// The sound of file `file` at its present rate.
fn sound(state: AppState, file: u64) -> Option<Sound> {
    Sound::of_file(state, file, |_| Some(ChannelView::MonoMix))
}

/// True when the reading computes the Spectrogram overview of streamed file
/// `file` at its present sample rate: it is computing it, or has finished it,
/// in which case the finished image is given to the file again if the file
/// has none. False when the reading does not cover the file, so the caller
/// builds the overview itself.
pub fn takes_overview(state: AppState, file: u64) -> bool {
    let Some(sound) = sound(state, file).filter(|s| overview_column_count(s.total) > 0) else {
        return false;
    };
    let id = sound.id();
    match untrack(|| measure::look::<Levels>(&id, &()).finished()) {
        Some(out) => {
            give_overview(state, &sound, &out);
            out.spect.is_some()
        }
        None => untrack(|| measure::going::<Levels>(&id, &())) != Going::No,
    }
}

/// Gives the finished Spectrogram overview to the file, if it is still open at
/// the same sample rate.
fn give_overview(state: AppState, sound: &Sound, out: &LevelsOut) {
    let (Some(spect), Some(id)) = (&out.spect, sound.key.file) else {
        return;
    };
    let Some(idx) = state.file_idx_for_id(id) else {
        return;
    };
    let Some((image, _)) = spect.borrow().image.clone() else {
        log::info!("level pass: file {id} is silent, no Spectrogram overview");
        return;
    };
    let mut given = false;
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(idx) {
            if f.audio.sample_rate == sound.key.rate {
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
    }
}

/// Show `view` in the Spectrogram overview of streamed file `file`, a file
/// with more than 2 channels. `view` is as `shown_view` gives it. The columns
/// computed so far are drawn at once. Before the reading begins there is
/// nothing to do: it takes the view shown then.
pub fn show_view(state: AppState, file: u64, view: ChannelView) {
    let Some(sound) = sound(state, file) else {
        return;
    };
    let looked = untrack(|| measure::look::<Levels>(&sound.id(), &()));
    let Some(out) = looked.out else {
        return;
    };
    {
        let Some(mut spect) = out.spect.as_ref().map(|s| s.borrow_mut()) else {
            return;
        };
        let Some(shown) = spect.views.iter().position(|(v, _)| *v == view) else {
            return;
        };
        if spect.shown == shown {
            return;
        }
        spect.shown = shown;
        spect.publish();
    }
    if looked.finished {
        give_overview(state, &sound, &out);
    }
    measure::result_changed::<Levels>();
}

/// Queue the file with id `file` to be read, unless it has been read or is
/// waiting at its present sample rate.
pub fn ensure(state: AppState, file: u64) {
    let being_made =
        state.live_entry_untracked() == Some(file) || state.being_saved_untracked(file);
    let found = state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file).map(|f| {
            (
                f.audio.metadata.zc_data.is_some() || being_made || f.status.is_mic_only(),
                DcTarget::of(f),
                (f.audio.metadata.bits_per_sample, f.audio.metadata.is_float),
            )
        })
    });
    let Some((skip, dc_target, (bits_per_sample, is_float))) = found else {
        return;
    };
    // Zero-crossing files have no waveform to measure, and a recording still
    // being made has no end yet.
    let Some(sound) = sound(state, file).filter(|s| !skip && s.total > 0) else {
        return;
    };
    let id = sound.id();
    let there = untrack(|| {
        measure::look::<Levels>(&id, &()).finished
            || measure::going::<Levels>(&id, &()) != Going::No
    });
    if there {
        return;
    }
    let ask = Ask::new(sound.clone(), (), |_| ());
    spawn_local(async move {
        let new = || {
            let source = sound.source.clone().expect("a file has a source");
            let shown = source.shown_view(state.viewmode.channel_view().get_untracked());
            let drawn = Drawn {
                shown,
                bits_per_sample,
                is_float,
            };
            Levels::new(source, sound.key.rate, dc_target, drawn)
        };
        // In the store before `finish`, which can make the gain be read again.
        if let Some(out) = ask.scan_opened(state, new).await {
            finish(state, (file, sound.key.rate), &out.levels);
            give_overview(state, &sound, &out);
        }
    });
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

/// Sets the file's whole-file peak from the mono mix once every frame has
/// been read, replacing any earlier value (including one restored from a
/// saved annotation file), and saves it with the file's annotations when it
/// changed.
fn finish(state: AppState, (id, rate): (u64, u32), levels: &FileLevels) {
    if !levels.whole_file() {
        log::info!(
            "level pass: file {id} not read in full ({} of {} frames missing), whole-file peak not set",
            levels.missing,
            levels.total,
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
    // Auto gain for a file with more than 2 channels uses the peak of the
    // channels chosen, which can be new when the mono mix's is not.
    if !changed && levels.stereo_peaks.is_empty() {
        return;
    }
    if changed {
        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(idx) {
                f.cached_full_peak_db = peak_db;
            }
        });
    }
    // Playing with Full-wave Auto gain: a lower gain applies now, a higher
    // one from the next play.
    if state.current_file_id() == Some(id) {
        crate::audio::playback::whole_file_peak_changed(&state, id);
    }
    if crate::opfs::saved_full_peak_differs(state, idx, peak_db) {
        crate::opfs::save_annotations(state, idx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oversample_core::audio::channel_layout::ChannelLayout;
    use oversample_core::audio::source::MultichannelSource;
    use oversample_core::measure::testing::scan_in_blocks;

    /// As long as three windows of the Spectrogram overview and a bit.
    const FRAMES: usize = 9_001;

    /// A file that is not held in memory.
    struct Streamed(MultichannelSource);

    impl AudioSource for Streamed {
        fn total_samples(&self) -> u64 {
            self.0.total_samples()
        }
        fn sample_rate(&self) -> u32 {
            self.0.sample_rate()
        }
        fn channel_count(&self) -> u32 {
            self.0.channel_count()
        }
        fn channel_layout(&self) -> Option<ChannelLayout> {
            self.0.channel_layout()
        }
        fn read_samples(&self, view: ChannelView, start: u64, buf: &mut [f32]) -> usize {
            self.0.read_samples(view, start, buf)
        }
        fn is_fully_loaded(&self) -> bool {
            false
        }
        fn as_contiguous(&self) -> Option<&[f32]> {
            None
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    fn file(channels: u32, rate: u32) -> Arc<dyn AudioSource> {
        let mut x = 0x2545_f491_u32;
        let raw: Vec<f32> = (0..FRAMES * channels as usize)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32 - 0.5) * (i % 977) as f32 / 977.0 + 0.01
            })
            .collect();
        let mono = raw
            .chunks(channels as usize)
            .map(|f| f.iter().sum::<f32>() / channels as f32)
            .collect();
        let (mono, raw) = (Arc::new(mono), Arc::new(raw));
        Arc::new(Streamed(MultichannelSource::new(
            mono, raw, rate, channels, None,
        )))
    }

    /// All that a reading in blocks of `len` frames gives, with every digit.
    fn read(source: &Arc<dyn AudioSource>, len: usize, missing: &[(u64, u64)]) -> String {
        let target = DcTarget::as_it_is();
        let drawn = Drawn {
            shown: ChannelView::MonoMix,
            bits_per_sample: 16,
            is_float: false,
        };
        let scan = Levels::new(source.clone(), source.sample_rate(), target, drawn);
        let view = |view| source.read_region(view, 0, FRAMES);
        let out = scan_in_blocks(scan, view, len, missing);
        assert!(out.levels.done && Levels::bytes(&out) > 1000);
        let levels = FileLevels {
            elapsed_ms: 0.0,
            ..(*out.levels).clone()
        };
        let spect = out.spect.as_ref().unwrap().borrow();
        let columns: Vec<_> = spect.views.iter().map(|(v, c)| (v, c.mags())).collect();
        assert!(spect.finished && spect.views.iter().all(|(_, c)| c.is_complete()));
        format!("{levels:?} {:?} {columns:?}", out.waves)
    }

    #[test]
    fn the_figures_do_not_depend_on_the_blocks_to_the_last_bit() {
        // At 192 kHz the noise in it reaches above hearing range.
        for (channels, rate) in [(1, 48_000), (2, 48_000), (5, 48_000), (1, 192_000)] {
            let source = file(channels, rate);
            let whole = read(&source, 1 << 19, &[]);
            assert!(whole.contains(&format!("ultrasound: {}", rate > 48_000)));
            for len in [1, 777, 4096] {
                let same = read(&source, len, &[]) == whole;
                assert!(same, "{channels} channels at {rate} Hz, blocks of {len}");
            }
            // With frames that could not be read.
            let lost = [(4096, 5120)];
            let gap = read(&source, 1024, &lost);
            assert!(gap.contains("missing: 1024") && gap != whole);
            for len in [1, 512] {
                let same = read(&source, len, &lost) == gap;
                assert!(
                    same,
                    "{channels} channels at {rate} Hz, blocks of {len}, some lost"
                );
            }
        }
    }

    #[test]
    fn a_file_in_memory_gets_its_levels_only() {
        let samples = Arc::new(vec![0.5, -0.25, 0.125, 0.0]);
        let source: Arc<dyn AudioSource> =
            Arc::new(oversample_core::audio::source::InMemorySource {
                samples,
                raw_samples: None,
                sample_rate: 48_000,
                channels: 1,
            });
        let target = DcTarget::as_it_is();
        let drawn = Drawn {
            shown: ChannelView::MonoMix,
            bits_per_sample: 16,
            is_float: false,
        };
        let scan = Levels::new(source.clone(), 48_000, target, drawn);
        let out = scan_in_blocks(scan, |v| source.read_region(v, 0, 4), 3, &[]);
        assert!(out.waves.is_none() && out.spect.is_none());
        assert!(out.levels.whole_file());
        assert_eq!(out.levels.channels.len(), 1);
        assert_eq!(out.levels.played_peak(ChannelView::MonoMix), Some(0.5));
    }
}
