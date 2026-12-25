//! AudioSource trait and implementations for sample access abstraction.
//!
//! This module provides the foundation for streaming large audio files.
//! Instead of requiring all samples in memory as `Arc<Vec<f32>>`, consumers
//! can use the `AudioSource` trait to read samples on demand.
//!
//! Currently only `InMemorySource` is implemented (wrapping the existing
//! `Arc<Vec<f32>>`). Future phases will add `StreamingWavSource` for files
//! that are too large to fit in WASM memory.

use super::channel_layout::{self, ChannelLayout};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct TimelineSourceSegment {
    source: Arc<dyn AudioSource>,
    timeline_start_sample: u64,
    duration_samples: u64,
}

/// One clip for [`TimelineAudioSource::at_highest_rate`].
pub struct TimelineClip {
    pub source: Arc<dyn AudioSource>,
    /// The rate the clip's samples are played at. Passed in, not read from
    /// the source: a file read at a corrected rate (time expansion) keeps
    /// the stored rate in its source.
    pub sample_rate: u32,
    /// Where the clip starts on the timeline, in seconds.
    pub start_secs: f64,
    pub duration_secs: f64,
    /// The row the clip is on. Rows play at the same time.
    pub row: usize,
}

/// Virtual source that stitches multiple files onto one timeline-local sample axis.
/// Gaps between segments read as silence.
pub struct TimelineAudioSource {
    segments: Vec<TimelineSourceSegment>,
    sample_rate: u32,
    channels: u32,
    layout: Option<ChannelLayout>,
    total_samples: u64,
}

impl std::fmt::Debug for TimelineAudioSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimelineAudioSource")
            .field("segments", &self.segments.len())
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("total_samples", &self.total_samples)
            .finish()
    }
}

impl TimelineAudioSource {
    /// A timeline of clips at the highest sample rate among them. A clip
    /// with a lower rate is resampled up to it, so clips with different
    /// rates play on one timeline. `None` when there are no clips.
    ///
    /// Clips on one row play in turn; where two of them overlap, the earlier
    /// one is heard. Rows play at the same time and are averaged
    /// ([`AveragedSource`]).
    ///
    /// The result is at least `min_duration_secs` long, with silence after
    /// the last clip: the timeline's length when only some of its rows are
    /// passed in.
    pub fn at_highest_rate(
        clips: Vec<TimelineClip>,
        min_duration_secs: f64,
    ) -> Option<Arc<dyn AudioSource>> {
        let sample_rate = clips.iter().map(|c| c.sample_rate).max()?;
        let total_secs = clips
            .iter()
            .map(|c| c.start_secs + c.duration_secs)
            .fold(min_duration_secs.max(0.0), f64::max);
        let row_count = clips.iter().map(|c| c.row).max()? + 1;
        let mut rows: Vec<Vec<(Arc<dyn AudioSource>, f64, f64)>> = vec![Vec::new(); row_count];
        for clip in clips {
            let source: Arc<dyn AudioSource> = if clip.sample_rate == sample_rate {
                clip.source
            } else {
                Arc::new(ResampledSource::new(
                    clip.source,
                    clip.sample_rate,
                    sample_rate,
                ))
            };
            rows[clip.row].push((source, clip.start_secs, clip.duration_secs));
        }
        let mut sources: Vec<Arc<dyn AudioSource>> = Vec::new();
        for row in rows.into_iter().filter(|row| !row.is_empty()) {
            let mut source = Self::new(row, sample_rate);
            // Every row is as long as the timeline.
            source.total_samples = (total_secs * f64::from(sample_rate)).round() as u64;
            sources.push(Arc::new(source));
        }
        if sources.len() == 1 {
            return sources.pop();
        }
        Some(Arc::new(AveragedSource::new(sources)?))
    }

    /// Every source must already have `sample_rate`: see
    /// [`TimelineAudioSource::at_highest_rate`].
    pub fn new(segments: Vec<(Arc<dyn AudioSource>, f64, f64)>, sample_rate: u32) -> Self {
        let mut mapped_segments = Vec::with_capacity(segments.len());
        let mut channels = 1u32;
        let mut total_samples = 0u64;

        for (source, timeline_offset_secs, duration_secs) in segments {
            let timeline_start_sample =
                (timeline_offset_secs * sample_rate as f64).round().max(0.0) as u64;
            let duration_samples = (duration_secs * sample_rate as f64).round().max(0.0) as u64;
            channels = channels.max(source.channel_count());
            total_samples =
                total_samples.max(timeline_start_sample.saturating_add(duration_samples));
            mapped_segments.push(TimelineSourceSegment {
                source,
                timeline_start_sample,
                duration_samples,
            });
        }
        let layout = common_layout(mapped_segments.iter().map(|s| s.source.as_ref()), channels);

        Self {
            segments: mapped_segments,
            sample_rate,
            channels,
            layout,
            total_samples,
        }
    }
}

/// The layout of the sources that have `channels` channels, when they all
/// have the same one.
fn common_layout<'a>(
    sources: impl Iterator<Item = &'a dyn AudioSource>,
    channels: u32,
) -> Option<ChannelLayout> {
    let mut layouts = sources
        .filter(|s| s.channel_count() == channels)
        .map(|s| s.channel_layout());
    let first = layouts.next()??;
    layouts.all(|l| l == Some(first)).then_some(first)
}

impl AudioSource for TimelineAudioSource {
    fn total_samples(&self) -> u64 {
        self.total_samples
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channel_count(&self) -> u32 {
        self.channels
    }

    fn channel_layout(&self) -> Option<ChannelLayout> {
        self.layout
    }

    fn read_samples(&self, channel: ChannelView, start: u64, buf: &mut [f32]) -> usize {
        if start >= self.total_samples || buf.is_empty() {
            return 0;
        }

        let n = buf.len().min((self.total_samples - start) as usize);
        buf[..n].fill(0.0);
        let request_end = start + n as u64;

        // Reverse iteration preserves TimelineView::file_at_time semantics: if
        // segments overlap, the earlier timeline segment wins.
        for seg in self.segments.iter().rev() {
            let seg_start = seg.timeline_start_sample;
            let seg_end = seg_start.saturating_add(seg.duration_samples);
            let overlap_start = start.max(seg_start);
            let overlap_end = request_end.min(seg_end);
            if overlap_end <= overlap_start {
                continue;
            }

            let dst_start = (overlap_start - start) as usize;
            let len = (overlap_end - overlap_start) as usize;
            let local_start = overlap_start - seg_start;
            let _ =
                seg.source
                    .read_samples(channel, local_start, &mut buf[dst_start..dst_start + len]);
        }

        n
    }

    fn is_fully_loaded(&self) -> bool {
        self.segments.iter().all(|seg| seg.source.is_fully_loaded())
    }

    fn as_contiguous(&self) -> Option<&[f32]> {
        None
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Several sources with one sample rate, played at the same time. Each
/// sample is the average of the sources' samples, so the result is never
/// louder than the loudest source. A source that has ended, or is silent,
/// counts as silence in the average.
pub struct AveragedSource {
    sources: Vec<Arc<dyn AudioSource>>,
    sample_rate: u32,
    channels: u32,
    layout: Option<ChannelLayout>,
    total_samples: u64,
}

impl AveragedSource {
    /// `None` when `sources` is empty or the sources have different sample
    /// rates.
    pub fn new(sources: Vec<Arc<dyn AudioSource>>) -> Option<Self> {
        let sample_rate = sources.first()?.sample_rate();
        if sources.iter().any(|s| s.sample_rate() != sample_rate) {
            return None;
        }
        let channels = sources.iter().map(|s| s.channel_count()).max().unwrap_or(1);
        Some(Self {
            sample_rate,
            channels,
            layout: common_layout(sources.iter().map(|s| s.as_ref()), channels),
            total_samples: sources.iter().map(|s| s.total_samples()).max().unwrap_or(0),
            sources,
        })
    }
}

impl AudioSource for AveragedSource {
    fn total_samples(&self) -> u64 {
        self.total_samples
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channel_count(&self) -> u32 {
        self.channels
    }

    fn channel_layout(&self) -> Option<ChannelLayout> {
        self.layout
    }

    fn read_samples(&self, channel: ChannelView, start: u64, buf: &mut [f32]) -> usize {
        if start >= self.total_samples || buf.is_empty() {
            return 0;
        }
        let n = buf.len().min((self.total_samples - start) as usize);
        buf[..n].fill(0.0);
        let mut one = vec![0.0f32; n];
        for source in &self.sources {
            let got = source.read_samples(channel, start, &mut one).min(n);
            for (sum, &sample) in buf[..got].iter_mut().zip(&one[..got]) {
                *sum += sample;
            }
        }
        let scale = 1.0 / self.sources.len() as f32;
        for sample in &mut buf[..n] {
            *sample *= scale;
        }
        n
    }

    fn is_fully_loaded(&self) -> bool {
        self.sources.iter().all(|s| s.is_fully_loaded())
    }

    fn as_contiguous(&self) -> Option<&[f32]> {
        None
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Taps on each side of the windowed-sinc filter in [`ResampledSource`].
const RESAMPLE_HALF_TAPS: i64 = 12;

/// A source read at another sample rate. Each output sample is worked out
/// when it is read, from the input samples around it (windowed-sinc
/// interpolation), so nothing is stored.
pub struct ResampledSource {
    inner: Arc<dyn AudioSource>,
    /// The rate `inner`'s samples are played at. It can differ from
    /// `inner.sample_rate()`: see [`TimelineAudioSource::at_highest_rate`].
    from_rate: u32,
    sample_rate: u32,
    total_samples: u64,
}

impl ResampledSource {
    /// `inner`, whose samples are played at `from_rate`, read at `sample_rate`.
    pub fn new(inner: Arc<dyn AudioSource>, from_rate: u32, sample_rate: u32) -> Self {
        let from_rate = from_rate.max(1);
        let total_samples = (inner.total_samples() as f64 * f64::from(sample_rate)
            / f64::from(from_rate))
        .round() as u64;
        Self {
            inner,
            from_rate,
            sample_rate,
            total_samples,
        }
    }
}

impl AudioSource for ResampledSource {
    fn total_samples(&self) -> u64 {
        self.total_samples
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channel_count(&self) -> u32 {
        self.inner.channel_count()
    }

    fn channel_layout(&self) -> Option<ChannelLayout> {
        self.inner.channel_layout()
    }

    fn read_samples(&self, channel: ChannelView, start: u64, buf: &mut [f32]) -> usize {
        if start >= self.total_samples || buf.is_empty() {
            return 0;
        }
        let n = buf.len().min((self.total_samples - start) as usize);
        // Input samples per output sample.
        let step = f64::from(self.from_rate) / f64::from(self.sample_rate.max(1));
        // Reading at a lower rate needs a lower cutoff, and so a wider filter.
        let cutoff = (1.0 / step).min(1.0);
        let half = (RESAMPLE_HALF_TAPS as f64 / cutoff).ceil() as i64;

        // The input samples the filter reaches, with zeros past either end.
        let first = (start as f64 * step).floor() as i64 - half + 1;
        let last = ((start + n as u64 - 1) as f64 * step).floor() as i64 + half;
        let mut input = vec![0.0f32; (last - first + 1) as usize];
        let read_from = first.max(0);
        let skip = (read_from - first) as usize;
        if skip < input.len() {
            let _ = self
                .inner
                .read_samples(channel, read_from as u64, &mut input[skip..]);
        }

        // The filter's two angles (sinc and window) each grow by a fixed
        // amount from one tap to the next, so each tap turns the previous
        // tap's sine and cosine instead of calling sin and cos again.
        let sinc_step = std::f64::consts::PI * cutoff;
        let window_step = std::f64::consts::PI / half as f64;
        let (sinc_step_sin, sinc_step_cos) = sinc_step.sin_cos();
        let (window_step_sin, window_step_cos) = window_step.sin_cos();
        for (i, out) in buf[..n].iter_mut().enumerate() {
            let pos = (start + i as u64) as f64 * step;
            let centre = pos.floor() as i64;
            let frac = pos - centre as f64;
            let t0 = (1 - half) as f64 - frac;
            let (mut sinc_sin, mut sinc_cos) = (sinc_step * t0).sin_cos();
            let (mut window_sin, mut window_cos) = (window_step * t0).sin_cos();
            let base = (centre + 1 - half - first) as usize;
            let mut sum = 0.0f64;
            for (tap, &sample) in input[base..base + 2 * half as usize].iter().enumerate() {
                let x = sinc_step * (t0 + tap as f64);
                let sinc = if x.abs() < 1e-9 { 1.0 } else { sinc_sin / x };
                sum += f64::from(sample) * sinc * (0.5 + 0.5 * window_cos);
                (sinc_sin, sinc_cos) = (
                    sinc_sin * sinc_step_cos + sinc_cos * sinc_step_sin,
                    sinc_cos * sinc_step_cos - sinc_sin * sinc_step_sin,
                );
                (window_sin, window_cos) = (
                    window_sin * window_step_cos + window_cos * window_step_sin,
                    window_cos * window_step_cos - window_sin * window_step_sin,
                );
            }
            *out = (sum * cutoff) as f32;
        }
        n
    }

    fn is_fully_loaded(&self) -> bool {
        self.inner.is_fully_loaded()
    }

    fn as_contiguous(&self) -> Option<&[f32]> {
        None
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Default analysis window in seconds.
/// Whole-file analysis operations (auto-gain, wSNR, bit analysis) should
/// default to scanning only this many seconds from the start of the file,
/// unless the user explicitly requests full-file analysis.
pub const DEFAULT_ANALYSIS_WINDOW_SECS: f64 = 30.0;

/// 64-bit sample position for large file support.
/// On wasm32, `usize` is 32 bits and cannot address more than ~4 billion
/// samples. Use `SamplePos` for all global sample position arithmetic.
pub type SamplePos = u64;

/// Channel selection for multi-channel files.
///
/// The app keeps one choice for all files. [`AudioSource::resolve_view`] gives
/// what the choice is for a file that does not have the channels it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ChannelView {
    /// Heard in stereo, and displayed as the average of the two sides. For a
    /// file with 2 channels these are left and right. For a file with more
    /// channels, the stereo mix when it is known which speaker each channel
    /// is for, else channels 1 and 2.
    #[default]
    Stereo,
    /// Mono downmix of all channels (single channel for both display and playback).
    MonoMix,
    /// A specific channel by index (0 = first/left, 1 = second/right, etc.).
    Channel(u32),
    /// Left minus Right difference (stereo only).
    Difference,
    /// All channels mixed to stereo ([`channel_layout::stereo_mix`]), for
    /// files with more than 2 channels. Displayed like `Stereo`.
    StereoMix,
    /// Two channels of a file with more than 2, heard left and right.
    /// Displayed like `Stereo`.
    Pair(u32, u32),
    /// The left side of a view that is heard in stereo, for files with more
    /// than 2 channels. Playback and export read these; the app's choice is
    /// never one of them.
    Left(StereoChoice),
    /// The right side.
    Right(StereoChoice),
}

/// The views that are heard in stereo, for [`ChannelView::Left`] and
/// [`ChannelView::Right`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StereoChoice {
    /// [`ChannelView::Stereo`]
    Standard,
    /// [`ChannelView::StereoMix`]
    Mix,
    /// [`ChannelView::Pair`]
    Pair(u32, u32),
}

impl StereoChoice {
    /// The view this is a side of.
    pub fn view(self) -> ChannelView {
        match self {
            StereoChoice::Standard => ChannelView::Stereo,
            StereoChoice::Mix => ChannelView::StereoMix,
            StereoChoice::Pair(a, b) => ChannelView::Pair(a, b),
        }
    }
}

/// Trait abstracting sample access for audio data.
///
/// All consumers should eventually target this instead of `Arc<Vec<f32>>`.
/// During the migration period, `AudioData` carries both `samples` (legacy)
/// and `source` (new) fields.
pub trait AudioSource: Send + Sync {
    /// Total number of per-channel sample frames.
    fn total_samples(&self) -> u64;

    /// Sample rate in Hz.
    fn sample_rate(&self) -> u32;

    /// Number of channels in the original file.
    fn channel_count(&self) -> u32;

    /// Which speaker each channel is for, when the file says. Always `None`
    /// for files with 1 or 2 channels.
    fn channel_layout(&self) -> Option<ChannelLayout> {
        None
    }

    /// `view` as this source can use it ([`channel_layout::resolve`]).
    fn resolve_view(&self, view: ChannelView) -> ChannelView {
        channel_layout::resolve(view, self.channel_count(), self.channel_layout().as_ref())
    }

    /// What the display reads for `view`: never `Stereo`. For a file with 1
    /// or 2 channels, `Stereo` is displayed as the mono mix, so only for
    /// `MonoMix` are the samples the ones [`AudioSource::as_contiguous`] has.
    fn shown_view(&self, view: ChannelView) -> ChannelView {
        let layout = self.channel_layout();
        match channel_layout::explicit(view, self.channel_count(), layout.as_ref()) {
            ChannelView::Stereo => ChannelView::MonoMix,
            view => view,
        }
    }

    /// What playback and export read for `view`: the left and the right side
    /// of a view that is heard in stereo, else the one view.
    fn played_views(&self, view: ChannelView) -> Vec<ChannelView> {
        let choice = match self.resolve_view(view) {
            ChannelView::Stereo if self.channel_count() == 2 => {
                return vec![ChannelView::Channel(0), ChannelView::Channel(1)];
            }
            ChannelView::Stereo => StereoChoice::Standard,
            ChannelView::StereoMix => StereoChoice::Mix,
            ChannelView::Pair(a, b) => StereoChoice::Pair(a, b),
            view => return vec![view],
        };
        vec![ChannelView::Left(choice), ChannelView::Right(choice)]
    }

    /// What measurements read that use the mono mix of a file with 1 or 2
    /// channels whichever channel is chosen. For a file with more channels,
    /// the channels chosen in `view`.
    fn measured_view(&self, view: ChannelView) -> ChannelView {
        if self.channel_count() <= 2 {
            ChannelView::MonoMix
        } else {
            self.shown_view(view)
        }
    }

    /// All the samples of `view` in one buffer, for a display that reads a
    /// large part of the file on each draw. `None` for a source that has to
    /// be read in parts, and for the sources of files with 1 or 2 channels.
    fn view_buffer(&self, _view: ChannelView) -> Option<Arc<Vec<f32>>> {
        None
    }

    /// Duration in seconds.
    fn duration_secs(&self) -> f64 {
        self.total_samples() as f64 / self.sample_rate() as f64
    }

    /// Read decoded f32 samples for the given channel view into `buf`.
    ///
    /// `start` is a sample-frame index (not a byte offset).
    /// Returns the number of samples actually written to `buf` (may be less
    /// than `buf.len()` if the region extends past the end of the file).
    fn read_samples(&self, channel: ChannelView, start: u64, buf: &mut [f32]) -> usize;

    /// Convenience: read a region and return a Vec.
    fn read_region(&self, channel: ChannelView, start: u64, len: usize) -> Vec<f32> {
        let mut buf = vec![0.0f32; len];
        let n = self.read_samples(channel, start, &mut buf);
        buf.truncate(n);
        buf
    }

    /// Whether all samples are available in memory (small file / legacy mode).
    fn is_fully_loaded(&self) -> bool;

    /// Whether `total_samples()` is still an estimate (`true`) rather than the
    /// exact decoded length (`false`). Streaming MP3/OGG return `true` until
    /// decode reaches real EOF (their length starts as a bitrate guess);
    /// in-memory / fully-decoded sources are always exact.
    fn length_is_estimated(&self) -> bool {
        false
    }

    /// For backward compatibility: get a direct reference to in-memory mono samples.
    /// Returns `None` for streaming sources.
    fn as_contiguous(&self) -> Option<&[f32]>;

    /// Downcast support for accessing implementation-specific methods (e.g. prefetch).
    fn as_any(&self) -> &dyn std::any::Any;

    /// A source that reads the same samples as this one and gives `rate` as
    /// its sample rate, for a time-expansion correction
    /// ([`crate::types::AudioData::set_time_expansion`]). `None` for a source
    /// whose rate can't be changed this way. Cheap: the samples are shared,
    /// not copied.
    fn with_sample_rate(&self, _rate: u32) -> Option<Arc<dyn AudioSource>> {
        None
    }

    /// The samples that this source shares with those that
    /// [`AudioSource::with_sample_rate`] makes from it. Two sources with the
    /// same ones have the same sound. `None` for a source whose rate can't be
    /// changed.
    fn shared_samples(&self) -> Option<&Arc<Vec<f32>>> {
        None
    }

    /// Whether [`AudioSource::with_sample_rate`] gives a source. A source
    /// that implements one implements both. This one builds nothing, so the
    /// Info panel can ask it each time it is drawn.
    fn can_change_rate(&self) -> bool {
        false
    }
}

/// How a source reads a view: see [`view_read`].
pub enum ViewRead {
    /// The mono mix, one of the source's channels, or left minus right.
    Direct(ChannelView),
    /// Channels to add up, each with how much of it.
    Mixed(Vec<(u32, f32)>),
}

/// How `source` reads `view`. Every source's `read_samples` starts with this,
/// so that it only has to read the views of [`ViewRead::Direct`].
pub fn view_read<S: AudioSource + ?Sized>(source: &S, view: ChannelView) -> ViewRead {
    let channels = source.channel_count();
    let layout = source.channel_layout();
    let view = channel_layout::resolve(view, channels, layout.as_ref());
    match channel_layout::channel_parts(view, channels, layout.as_ref()) {
        Some(parts) => ViewRead::Mixed(parts),
        None if view == ChannelView::Stereo => ViewRead::Direct(ChannelView::MonoMix),
        None => ViewRead::Direct(view),
    }
}

/// Read the sum of `parts` ([`ViewRead::Mixed`]), one channel at a time.
pub fn read_mixed<S: AudioSource + ?Sized>(
    source: &S,
    parts: &[(u32, f32)],
    start: u64,
    buf: &mut [f32],
) -> usize {
    buf.fill(0.0);
    let mut one = vec![0.0f32; buf.len()];
    let mut read = 0;
    for &(channel, part) in parts {
        read = source.read_samples(ChannelView::Channel(channel), start, &mut one);
        for (sum, sample) in buf[..read].iter_mut().zip(&one) {
            *sum += sample * part;
        }
    }
    read
}

/// In-memory audio source wrapping `Arc<Vec<f32>>`.
///
/// This is the zero-cost migration path: the existing mono-mixed sample
/// buffer is wrapped and exposed through the `AudioSource` trait. All
/// existing code can continue using `audio.samples` directly during the
/// transition period.
pub struct InMemorySource {
    /// Mono-mixed samples (current format, always populated).
    pub samples: Arc<Vec<f32>>,
    /// Original interleaved samples (for multi-channel access).
    /// `None` for mono files (where `samples` already contains the single channel).
    pub raw_samples: Option<Arc<Vec<f32>>>,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Original channel count before mono mixing.
    pub channels: u32,
}

impl std::fmt::Debug for InMemorySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InMemorySource")
            .field("len", &self.samples.len())
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("has_raw", &self.raw_samples.is_some())
            .finish()
    }
}

impl InMemorySource {
    /// Get the number of per-channel frames.
    fn frame_count(&self) -> usize {
        self.samples.len()
    }

    /// Extract a single channel from raw interleaved samples.
    fn extract_channel(&self, ch: u32, start: u64, buf: &mut [f32]) -> usize {
        let raw = match &self.raw_samples {
            Some(r) => r,
            None => {
                // Mono file — Channel(0) is the same as MonoMix
                return self.read_mono(start, buf);
            }
        };
        let ch = ch as usize;
        let channels = self.channels as usize;
        // Bound the read in u64 so a `start` past the buffer (or, on wasm32,
        // past usize::MAX) saturates to 0 instead of truncating into a
        // valid-looking offset. Only the final, provably in-range index is cast.
        let frames = self.frame_count() as u64;
        let avail = frames.saturating_sub(start);
        if ch >= channels {
            // Invalid channel index — return silence
            for s in buf.iter_mut() {
                *s = 0.0;
            }
            return (buf.len() as u64).min(avail) as usize;
        }
        let n = (buf.len() as u64).min(avail) as usize;
        if n == 0 {
            return 0;
        }
        let start = start as usize; // lossless: start < frames <= usize::MAX
        for i in 0..n {
            buf[i] = raw[(start + i) * channels + ch];
        }
        n
    }

    /// Read from the mono-mixed buffer.
    fn read_mono(&self, start: u64, buf: &mut [f32]) -> usize {
        // Bound the read in u64 (see `extract_channel`): a `start` at/after the
        // end saturates to 0 rather than wrapping on a 32-bit `usize`.
        let len = self.samples.len() as u64;
        let avail = len.saturating_sub(start);
        let n = (buf.len() as u64).min(avail) as usize;
        if n == 0 {
            return 0;
        }
        let start = start as usize; // lossless: start < len <= usize::MAX
        buf[..n].copy_from_slice(&self.samples[start..start + n]);
        n
    }
}

impl AudioSource for InMemorySource {
    fn total_samples(&self) -> u64 {
        self.samples.len() as u64
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn with_sample_rate(&self, rate: u32) -> Option<Arc<dyn AudioSource>> {
        Some(Arc::new(InMemorySource {
            samples: self.samples.clone(),
            raw_samples: self.raw_samples.clone(),
            sample_rate: rate,
            channels: self.channels,
        }))
    }

    fn shared_samples(&self) -> Option<&Arc<Vec<f32>>> {
        Some(&self.samples)
    }

    fn can_change_rate(&self) -> bool {
        true
    }

    fn channel_count(&self) -> u32 {
        self.channels
    }

    fn is_fully_loaded(&self) -> bool {
        true
    }

    fn read_samples(&self, channel: ChannelView, start: u64, buf: &mut [f32]) -> usize {
        let channel = match view_read(self, channel) {
            ViewRead::Direct(view) => view,
            ViewRead::Mixed(parts) => return read_mixed(self, &parts, start, buf),
        };
        match channel {
            ChannelView::Channel(ch) => self.extract_channel(ch, start, buf),
            ChannelView::Difference => {
                if self.raw_samples.is_none() {
                    // Mono: difference is silence
                    let n = buf
                        .len()
                        .min(self.frame_count().saturating_sub(start as usize));
                    for s in buf[..n].iter_mut() {
                        *s = 0.0;
                    }
                    return n;
                }
                let raw = self.raw_samples.as_ref().unwrap();
                let start = start as usize;
                let channels = self.channels as usize;
                let frames = self.frame_count();
                let avail = frames.saturating_sub(start);
                let n = buf.len().min(avail);
                for (i, sample) in buf.iter_mut().enumerate().take(n) {
                    let base = (start + i) * channels;
                    *sample = raw[base] - raw[base + 1];
                }
                n
            }
            _ => self.read_mono(start, buf),
        }
    }

    fn as_contiguous(&self) -> Option<&[f32]> {
        Some(&self.samples)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// A file with more than 2 channels, decoded into memory.
pub struct MultichannelSource {
    /// Reads the mono mix and each channel.
    inner: InMemorySource,
    layout: Option<ChannelLayout>,
    /// The last view asked for with `view_buffer`, and its samples. One view
    /// only: for a file with 3 channels it is a third of the file's size.
    buffer: Mutex<Option<(ChannelView, Arc<Vec<f32>>)>>,
}

impl MultichannelSource {
    /// `samples` is the mono mix and `raw` the interleaved channels.
    pub fn new(
        samples: Arc<Vec<f32>>,
        raw: Arc<Vec<f32>>,
        sample_rate: u32,
        channels: u32,
        layout: Option<ChannelLayout>,
    ) -> Self {
        Self {
            inner: InMemorySource {
                samples,
                raw_samples: Some(raw),
                sample_rate,
                channels,
            },
            layout,
            buffer: Mutex::new(None),
        }
    }
}

impl AudioSource for MultichannelSource {
    fn total_samples(&self) -> u64 {
        self.inner.total_samples()
    }

    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate
    }

    fn with_sample_rate(&self, rate: u32) -> Option<Arc<dyn AudioSource>> {
        Some(Arc::new(Self::new(
            self.inner.samples.clone(),
            self.inner.raw_samples.clone()?,
            rate,
            self.inner.channels,
            self.layout,
        )))
    }

    fn shared_samples(&self) -> Option<&Arc<Vec<f32>>> {
        self.inner.shared_samples()
    }

    fn can_change_rate(&self) -> bool {
        true
    }

    fn channel_count(&self) -> u32 {
        self.inner.channels
    }

    fn channel_layout(&self) -> Option<ChannelLayout> {
        self.layout
    }

    fn view_buffer(&self, view: ChannelView) -> Option<Arc<Vec<f32>>> {
        let view = self.shown_view(view);
        if view == ChannelView::MonoMix {
            return Some(self.inner.samples.clone());
        }
        let mut buffer = self.buffer.lock().ok()?;
        if let Some((_, samples)) = buffer.as_ref().filter(|(v, _)| *v == view) {
            return Some(samples.clone());
        }
        // Drop the old view's samples before making the new ones.
        *buffer = None;
        let samples = Arc::new(self.read_region(view, 0, self.inner.samples.len()));
        *buffer = Some((view, samples.clone()));
        Some(samples)
    }

    fn is_fully_loaded(&self) -> bool {
        true
    }

    fn read_samples(&self, channel: ChannelView, start: u64, buf: &mut [f32]) -> usize {
        let parts = match view_read(self, channel) {
            ViewRead::Direct(view) => return self.inner.read_samples(view, start, buf),
            ViewRead::Mixed(parts) => parts,
        };
        let Some(raw) = &self.inner.raw_samples else {
            return 0;
        };
        let channels = self.inner.channels as usize;
        let frames = (raw.len() / channels) as u64;
        let n = (buf.len() as u64).min(frames.saturating_sub(start)) as usize;
        if n == 0 {
            return 0;
        }
        let from = start as usize * channels;
        for (out, frame) in buf[..n].iter_mut().zip(raw[from..].chunks_exact(channels)) {
            *out = parts
                .iter()
                .map(|&(c, part)| frame[c as usize] * part)
                .sum();
        }
        n
    }

    fn as_contiguous(&self) -> Option<&[f32]> {
        Some(&self.inner.samples)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// The mono mix of decoded interleaved samples, and a source that holds both.
/// A mono file's samples are kept once. `layout` is for files with more than
/// 2 channels.
pub fn decoded_source(
    all_samples: Vec<f32>,
    channels: u32,
    sample_rate: u32,
    layout: Option<ChannelLayout>,
) -> (Arc<Vec<f32>>, Arc<dyn AudioSource>) {
    let all = Arc::new(all_samples);
    if channels == 1 {
        let source = InMemorySource {
            samples: all.clone(),
            raw_samples: None,
            sample_rate,
            channels,
        };
        return (all, Arc::new(source));
    }
    let mono: Vec<f32> = all
        .chunks_exact(channels as usize)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    let samples = Arc::new(mono);
    if channels > 2 {
        let source = MultichannelSource::new(samples.clone(), all, sample_rate, channels, layout);
        return (samples, Arc::new(source));
    }
    let source = InMemorySource {
        samples: samples.clone(),
        raw_samples: Some(all),
        sample_rate,
        channels,
    };
    (samples, Arc::new(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Channel `c` holds `(c + 1) / 100` in every frame, plus `frame / 1e6`.
    fn source(channels: u32, layout: Option<ChannelLayout>) -> Arc<dyn AudioSource> {
        let samples = (0..500u32)
            .flat_map(|f| (0..channels).map(move |c| (c + 1) as f32 / 100.0 + f as f32 / 1e6))
            .collect();
        decoded_source(samples, channels, 48_000, layout).1
    }

    /// The first sample of `view`, after checking that parts of the file read
    /// the same as the whole.
    fn first(source: &dyn AudioSource, view: ChannelView) -> f32 {
        let all = source.read_region(view, 0, 500);
        assert_eq!(all.len(), 500, "{view:?}");
        assert_eq!(source.read_region(view, 100, 50), all[100..150]);
        assert_eq!(source.read_region(view, 490, 50), all[490..]);
        assert!(source.read_region(view, 500, 50).is_empty());
        all[0]
    }

    fn close(got: f32, want: f32) {
        assert!((got - want).abs() < 1e-6, "{got} is not {want}");
    }

    #[test]
    fn a_5_1_file_plays_the_mix_and_shows_the_same() {
        let s = source(6, ChannelLayout::flac(6, None));
        assert_eq!(s.shown_view(ChannelView::Stereo), ChannelView::StereoMix);
        let sides = s.played_views(ChannelView::Stereo);
        assert_eq!(
            sides,
            [
                ChannelView::Left(StereoChoice::Standard),
                ChannelView::Right(StereoChoice::Standard)
            ]
        );
        let k = std::f32::consts::FRAC_1_SQRT_2;
        let scale = 1.0 / (1.0 + 2.0 * k);
        let left = (0.01 + k * 0.03 + k * 0.05) * scale;
        let right = (0.02 + k * 0.03 + k * 0.06) * scale;
        close(first(&*s, sides[0]), left);
        close(first(&*s, sides[1]), right);
        for view in [ChannelView::Stereo, ChannelView::StereoMix] {
            close(first(&*s, view), (left + right) / 2.0);
        }
        // The mono mix still has every channel in it, the LFE too.
        close(first(&*s, ChannelView::MonoMix), 0.035);
        close(first(&*s, ChannelView::Channel(3)), 0.04);
    }

    #[test]
    fn a_pair_plays_its_two_channels() {
        let s = source(8, None);
        // Channels 1 and 2 until something else is chosen.
        assert_eq!(s.shown_view(ChannelView::Stereo), ChannelView::Pair(0, 1));
        let sides = s.played_views(ChannelView::Stereo);
        close(first(&*s, sides[0]), 0.01);
        close(first(&*s, sides[1]), 0.02);
        close(first(&*s, ChannelView::Stereo), 0.015);
        let sides = s.played_views(ChannelView::Pair(6, 7));
        close(first(&*s, sides[0]), 0.07);
        close(first(&*s, sides[1]), 0.08);
        close(first(&*s, ChannelView::Pair(6, 7)), 0.075);
        // Odd channels left, even channels right.
        let sides = s.played_views(ChannelView::StereoMix);
        close(first(&*s, sides[0]), 0.04);
        close(first(&*s, sides[1]), 0.05);
        assert_eq!(
            s.played_views(ChannelView::Channel(4)),
            [ChannelView::Channel(4)]
        );
    }

    #[test]
    fn files_with_1_and_2_channels_read_as_before() {
        let stereo = source(2, None);
        assert_eq!(
            stereo.played_views(ChannelView::Stereo),
            [ChannelView::Channel(0), ChannelView::Channel(1)]
        );
        for view in [ChannelView::MonoMix, ChannelView::Difference] {
            assert_eq!(stereo.played_views(view), [view]);
            assert_eq!(stereo.shown_view(view), view);
            assert_eq!(stereo.measured_view(view), ChannelView::MonoMix);
        }
        assert_eq!(stereo.shown_view(ChannelView::Stereo), ChannelView::MonoMix);
        close(first(&*stereo, ChannelView::Stereo), 0.015);
        close(first(&*stereo, ChannelView::Channel(1)), 0.02);
        close(first(&*stereo, ChannelView::Difference), -0.01);
        assert!(stereo.view_buffer(ChannelView::Channel(1)).is_none());
        let mono = source(1, None);
        close(first(&*mono, ChannelView::Stereo), 0.01);
        assert_eq!(mono.played_views(ChannelView::Stereo).len(), 1);
    }

    #[test]
    fn a_choice_from_another_file_is_not_silent() {
        let stereo = source(2, None);
        assert_eq!(
            stereo.played_views(ChannelView::Channel(5)),
            [ChannelView::Channel(0), ChannelView::Channel(1)]
        );
        for view in [
            ChannelView::Channel(5),
            ChannelView::Pair(4, 5),
            ChannelView::StereoMix,
        ] {
            close(first(&*stereo, view), 0.015);
        }
        let mono = source(1, None);
        close(first(&*mono, ChannelView::Channel(5)), 0.01);
        close(first(&*mono, ChannelView::Difference), 0.01);
        let six = source(6, None);
        close(first(&*six, ChannelView::Difference), 0.015);
        close(first(&*six, ChannelView::Pair(6, 7)), 0.015);
    }

    #[test]
    fn the_view_buffer_is_the_view_s_samples() {
        let s = source(6, ChannelLayout::flac(6, None));
        for view in [
            ChannelView::Stereo,
            ChannelView::Pair(4, 5),
            ChannelView::MonoMix,
            ChannelView::Channel(2),
        ] {
            let buffer = s.view_buffer(view).unwrap();
            assert_eq!(*buffer, s.read_region(view, 0, 500), "{view:?}");
            // Asked again, the same buffer is given.
            assert!(Arc::ptr_eq(&buffer, &s.view_buffer(view).unwrap()));
        }
        let faster = s.with_sample_rate(96_000).unwrap();
        assert_eq!(faster.channel_layout(), s.channel_layout());
        assert_eq!(faster.sample_rate(), 96_000);
    }

    #[test]
    fn a_timeline_gives_each_clip_the_choice() {
        let layout = ChannelLayout::flac(6, None);
        let clips = |sources: Vec<Arc<dyn AudioSource>>| {
            let secs = 500.0 / 48_000.0;
            let at = |(i, s)| (s, i as f64 * secs, secs);
            TimelineAudioSource::new(sources.into_iter().enumerate().map(at).collect(), 48_000)
        };
        let tl = clips(vec![source(6, layout), source(2, None), source(6, None)]);
        assert_eq!(tl.channel_layout(), None);
        let sides = tl.played_views(ChannelView::Stereo);
        let clip = |view, i: u64| tl.read_region(view, i * 500, 1)[0];
        let mix = source(6, layout).read_region(ChannelView::Left(StereoChoice::Mix), 0, 1);
        close(clip(sides[0], 0), mix[0]);
        close(clip(sides[0], 1), 0.01);
        close(clip(sides[1], 1), 0.02);
        close(clip(sides[0], 2), 0.01);
        let sides = tl.played_views(ChannelView::Pair(4, 5));
        close(clip(sides[0], 2), 0.05);
        close(clip(sides[1], 1), 0.02);
        assert_eq!(
            clips(vec![source(6, layout), source(2, None)]).channel_layout(),
            layout
        );
    }
}
