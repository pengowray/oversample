//! The moment the picture-in-picture boxes show: the newest sound while the
//! microphone is on, the play position while a recording plays, and while it
//! is paused the mouse pointer's place on the spectrogram.

use crate::audio::source::{AudioSource, ChannelView};
use crate::audio::streaming_source::read_region_ready;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;
use std::sync::{Arc, Weak};

/// Why [`Focus::at_s`] is where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The newest sound from the microphone.
    Live,
    /// The play position of a playing recording.
    Playing,
    /// The mouse pointer on the spectrogram, nothing playing. Over a box that hides the
    /// spectrogram: the play position, which the box's slider moves.
    Pointer,
    /// Nothing playing and no pointer: the middle of the sound in view.
    Rest,
}

/// Which file or live session is read, and how. A recording's file has the same
/// key and another sound once it is saved: to tell whether something is still of
/// the sound that is open, compare [`SoundId`]s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundKey {
    /// `None`: the live buffer.
    pub file: Option<u64>,
    /// Counts live sessions, whose buffers all start at time 0.
    pub session: u32,
    pub rate: u32,
    pub view: ChannelView,
}

/// The files open in the main view, with their sample rates: one, or those of
/// the timeline. A live session has a file too.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opened(Vec<(u64, u32)>);

impl Opened {
    /// Tracked.
    pub fn now(state: AppState) -> Self {
        let clips = state.timeline.active().with(|tl| {
            let tl = tl.as_ref()?;
            Some(tl.segments.iter().map(|s| s.file_index).collect())
        });
        let shown: Vec<usize> =
            clips.unwrap_or_else(|| state.library.current_index().get().into_iter().collect());
        Self(state.library.files().with(|files| {
            let of = |&i: &usize| files.get(i).map(|f| (f.id, f.audio.sample_rate));
            shown.iter().filter_map(of).collect()
        }))
    }
}

/// A moment in a recording or in the live buffer.
#[derive(Clone)]
pub struct Focus {
    /// Two channels are heard, left and right.
    pub in_stereo: bool,
    pub why: Why,
    pub key: SoundKey,
    /// Seconds from the sound's first sample.
    pub at_s: f64,
    /// Seconds to add for the main view's time: where the clip starts in a
    /// timeline, else 0.
    pub view_offset_s: f64,
    /// Samples there are, from the sound's first.
    pub end: u64,
    /// How many times slower than it is the sound is read ([`Focus::slowed`]):
    /// 1, except for sound over what BirdNET hears.
    pub slow: u32,
    source: Option<Arc<dyn AudioSource>>,
}

/// Which sound a [`Focus`] reads. What a picture-in-picture box remembers of a
/// sound has this with it, so that the box starts again with another sound. Two
/// focuses with the same id read the same samples for the same times. Does not
/// keep the sound in memory.
#[derive(Clone)]
pub struct SoundId {
    key: SoundKey,
    samples: Samples,
}

/// Whose samples a sound has.
#[derive(Clone)]
enum Samples {
    /// The live buffer.
    Live,
    /// A file whose rate can be corrected. It gets a new source then, with
    /// the same samples, and again when the correction is removed: what was
    /// found at that rate is found again.
    Shared(Weak<Vec<f32>>),
    Of(Weak<dyn AudioSource>),
}

impl PartialEq for Samples {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Live, Self::Live) => true,
            (Self::Shared(a), Self::Shared(b)) => Weak::ptr_eq(a, b),
            (Self::Of(a), Self::Of(b)) => Weak::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl SoundId {
    pub fn new(key: SoundKey, source: Option<&Arc<dyn AudioSource>>) -> Self {
        let samples = source.map_or(Samples::Live, |source| match source.shared_samples() {
            Some(samples) => Samples::Shared(Arc::downgrade(samples)),
            None => Samples::Of(Arc::downgrade(source)),
        });
        Self { key, samples }
    }

    /// The file, or `None` for sound from the microphone.
    pub fn file(&self) -> Option<u64> {
        self.key.file
    }

    /// The live session (`MicState::processing_gen`), or `None` for a file.
    pub fn session(&self) -> Option<u32> {
        self.key.file.is_none().then_some(self.key.session)
    }

    pub fn rate(&self) -> u32 {
        self.key.rate
    }

    pub fn view(&self) -> ChannelView {
        self.key.view
    }

    /// The sound is still the one of its file or live session: a recording's
    /// file gets another one when it is saved, and the file's rate can be
    /// corrected. Not tracked.
    pub fn is_open(&self, state: AppState) -> bool {
        self.is_open_slowed(state, 1)
    }

    /// The same for a sound that is read `slow` times slower
    /// ([`Focus::slowed`]).
    pub fn is_open_slowed(&self, state: AppState, slow: u32) -> bool {
        let Some(id) = self.key.file else {
            return self.key.session == state.mic.processing_gen().get_untracked();
        };
        state.library.files().with_untracked(|files| {
            files.iter().find(|f| f.id == id).is_some_and(|f| {
                let rate = f.audio.sample_rate / slow;
                *self == Self::new(SoundKey { rate, ..self.key }, Some(&f.audio.source))
            })
        })
    }

    /// The same recording at the same rate, whichever channels are read.
    pub fn same_recording(&self, other: &Self) -> bool {
        let view = self.key.view;
        let other = Self {
            key: SoundKey { view, ..other.key },
            samples: other.samples.clone(),
        };
        *self == other
    }
}

impl std::fmt::Debug for SoundId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.key.fmt(f)
    }
}

impl PartialEq for SoundId {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.samples == other.samples
    }
}

impl Focus {
    /// The focus now, or `None` with no sound to show. Reads no signals
    /// reactively.
    pub fn now(state: AppState) -> Option<Self> {
        if state.sound_in_untracked() && state.live_view_shown() {
            return Self::live(state);
        }
        let playing = state.playback.is_playing().get_untracked();
        let playhead = state.playback.playhead_time().get_untracked();
        let pointer = match state.viewmode.pip_covers().get_untracked() {
            None => state.interaction.cursor_time().get_untracked(),
            // A box that becomes large goes on with what it showed until the user moves on.
            Some(at) => (playhead != at).then_some(playhead),
        };
        let (why, t) = match pointer {
            _ if playing => (Why::Playing, playhead),
            Some(t) => (Why::Pointer, t),
            None => {
                let (from, to) = visible_range(state)?;
                let to = to.min(length_s(state)?);
                (Why::Rest, ((from + to) / 2.0).max(0.0))
            }
        };
        Self::at(state, why, t)
    }

    /// The focus at `t` seconds of the main view's time. Reads no signals reactively.
    pub fn at(state: AppState, why: Why, t: f64) -> Option<Self> {
        let (index, at_s) = match state
            .timeline
            .active()
            .with_untracked(|tl| tl.as_ref().map(|tl| tl.file_at_time(t)))
        {
            // Between two clips of a timeline.
            Some(None) => return None,
            Some(Some(found)) => found,
            None => (state.library.current_index().get_untracked()?, t),
        };
        let view = state.viewmode.channel_view().get_untracked();
        state.library.files().with_untracked(|files| {
            Some(Self {
                why,
                view_offset_s: t - at_s,
                ..Self::playing(files.get(index)?, view, at_s)?
            })
        })
    }

    /// The focus while `file` plays and the play position is at `at_s`. A
    /// video export makes one for each picture of a box.
    pub fn playing(file: &LoadedFile, view: ChannelView, at_s: f64) -> Option<Self> {
        let rate = file.audio.sample_rate;
        let source = file.audio.source.clone();
        let in_stereo =
            source.channel_count() == 2 && source.resolve_view(view) == ChannelView::Stereo;
        (rate > 0).then(|| Self {
            in_stereo,
            why: Why::Playing,
            key: SoundKey {
                file: Some(file.id),
                session: 0,
                rate,
                view: source.shown_view(view),
            },
            at_s,
            view_offset_s: 0.0,
            end: source.total_samples(),
            slow: 1,
            source: Some(source),
        })
    }

    /// A moment of file `file`, which is `secs` long and has no samples.
    #[cfg(test)]
    pub fn of_test(file: u64, rate: u32, secs: f64) -> Self {
        Self {
            in_stereo: false,
            why: Why::Rest,
            key: SoundKey {
                file: Some(file),
                session: 0,
                rate,
                view: ChannelView::MonoMix,
            },
            at_s: 0.0,
            view_offset_s: 0.0,
            end: (secs * f64::from(rate)) as u64,
            slow: 1,
            source: None,
        }
    }

    /// The same samples as a sound `by` times slower: all times are `by` times as
    /// long and all frequencies `by` times as low.
    pub fn slowed(mut self, by: u32) -> Self {
        self.key.rate /= by;
        self.at_s *= f64::from(by);
        self.slow *= by;
        self
    }

    /// The microphone's sound, with the newest as its moment.
    pub fn live(state: AppState) -> Option<Self> {
        let rate = state.mic.sample_rate().get_untracked();
        if rate == 0 {
            return None;
        }
        let end = crate::audio::mic_backend::live_ring_base()
            + crate::audio::mic_backend::with_live_samples(state.is_tauri, |s| s.len()) as u64;
        Some(Self {
            in_stereo: false,
            why: Why::Live,
            key: SoundKey {
                file: None,
                session: state.mic.processing_gen().get_untracked(),
                rate,
                view: ChannelView::MonoMix,
            },
            at_s: end as f64 / f64::from(rate),
            view_offset_s: 0.0,
            end,
            slow: 1,
            source: None,
        })
    }

    /// The recording, for a measure of more of it. `None` for live sound.
    pub fn recording(&self) -> Option<crate::region::Sound> {
        let source = self.source.clone()?;
        Some(crate::region::Sound {
            key: self.key,
            total: self.end,
            channels: source.channel_count(),
            source: Some(source),
            slow: self.slow,
        })
    }

    /// The recording, for a measure of where its sound is heard. `key` has the mono mix for
    /// a recording that is heard in stereo, as the display reads it.
    pub fn recording_as_heard(&self) -> Option<crate::region::Sound> {
        let mut sound = self.recording()?;
        if self.in_stereo {
            sound.key.view = ChannelView::Stereo;
        }
        Some(sound)
    }

    pub fn sound(&self) -> SoundId {
        SoundId::new(self.key, self.source.as_ref())
    }

    /// The first sample that can be read: the live buffer drops its oldest.
    pub fn first(&self) -> u64 {
        match self.source {
            Some(_) => 0,
            None => crate::audio::mic_backend::live_ring_base(),
        }
    }

    /// See [`SoundId::is_open`].
    pub fn is_open(&self, state: AppState) -> bool {
        self.sound().is_open_slowed(state, self.slow)
    }

    /// The sample at `s` seconds, within the sound.
    pub fn sample(&self, s: f64) -> u64 {
        ((s.max(0.0) * f64::from(self.key.rate)) as u64).min(self.end)
    }

    /// Read `len` samples from `start`. `None` when they cannot be read: not
    /// loaded, or already dropped from the live buffer.
    pub async fn read(&self, state: AppState, start: u64, len: usize) -> Option<Vec<f32>> {
        match &self.source {
            Some(source) => read_region_ready(&**source, self.key.view, start, len).await,
            None => {
                let from = start.checked_sub(crate::audio::mic_backend::live_ring_base())? as usize;
                crate::audio::mic_backend::with_live_samples(state.is_tauri, |s| {
                    s.get(from..from + len).map(<[f32]>::to_vec)
                })
            }
        }
    }
}

/// The length of the open timeline or file, seconds.
pub fn length_s(state: AppState) -> Option<f64> {
    if let Some(s) = state
        .timeline
        .active()
        .with_untracked(|tl| tl.as_ref().map(|tl| tl.total_duration_secs))
    {
        return Some(s);
    }
    let index = state.library.current_index().get_untracked()?;
    state
        .library
        .files()
        .with_untracked(|files| files.get(index).map(|f| f.audio.duration_secs))
}

/// Seconds per column and the highest frequency of the main view's axes: the
/// open file's, or of a timeline's clip with the highest sample rate.
pub fn view_scales(state: AppState) -> Option<(f64, f64)> {
    state.library.files().with_untracked(|files| {
        let index = state
            .timeline
            .active()
            .with_untracked(|tl| {
                tl.as_ref()
                    .and_then(|tl| tl.primary_segment().map(|s| s.file_index))
            })
            .or(state.library.current_index().get_untracked())?;
        files
            .get(index)
            .map(|f| (f.spectrogram.time_resolution, f.spectrogram.max_freq))
    })
}

/// The times at the main view's left and right edge.
pub fn visible_range(state: AppState) -> Option<(f64, f64)> {
    let (time_res, _) = view_scales(state)?;
    let from = state.view.scroll_offset().get_untracked();
    let shown = crate::viewport::visible_time(
        state.viewmode.spectrogram_canvas_width().get_untracked(),
        state.view.zoom_level().get_untracked(),
        time_res,
    );
    (shown > 0.0).then_some((from, from + shown))
}

/// The frequencies shown and listened to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bands {
    /// The lowest and highest frequency of the frequency axis, Hz. `None`: 0,
    /// and the highest the sound has.
    pub axis: (Option<f64>, Option<f64>),
    /// The HFR band, Hz, while HFR is on.
    pub hfr: Option<(f64, f64)>,
}

impl Bands {
    /// The main view's. Reads no signals reactively.
    pub fn now(state: AppState) -> Self {
        untrack(|| Self::tracked(state))
    }

    /// The main view's. Tracked.
    pub fn tracked(state: AppState) -> Self {
        let hfr = state.viewmode.hfr_enabled().get();
        Self {
            axis: (
                state.view.min_display_freq().get(),
                state.view.max_display_freq().get(),
            ),
            hfr: hfr.then(|| state.band_ff_range()).flatten(),
        }
    }

    /// The same for finding pulses. A pulse is cut to the band searched, so an
    /// HFR band set around one peak of the power spectrum would cut every
    /// pulse to that peak. The band from before it is used instead. Tracked.
    pub fn for_pulses(self, state: AppState) -> Self {
        if state.filter.band_ff_mark().get().is_none() {
            return self;
        }
        let before = crate::listen::band_before(state);
        Self {
            hfr: before.map(|r| (r.lo, r.hi)),
            ..self
        }
    }

    /// The frequencies a sound has to be in to be shown, in Hz: the HFR band
    /// while HFR is on, as those are the sounds being listened to, else what
    /// the frequency axis shows.
    pub fn sought(&self, rate: u32) -> (f32, f32) {
        let top = f64::from(rate) / 2.0;
        let (lo, hi) = self
            .hfr
            .unwrap_or_else(|| (self.axis.0.unwrap_or(0.0), self.axis.1.unwrap_or(top)));
        // Under 300 Hz there is mostly wind and handling noise.
        (lo.max(300.0) as f32, hi.min(top) as f32)
    }

    /// The frequency axis, kHz.
    pub fn axis_khz(&self, rate: u32) -> (f64, f64) {
        let top = f64::from(rate) / 2.0;
        let lo = self.axis.0.unwrap_or(0.0);
        let hi = self.axis.1.unwrap_or(top).min(top);
        if hi - lo < 100.0 {
            return (0.0, top / 1000.0);
        }
        (lo / 1000.0, hi / 1000.0)
    }
}
