//! The sound that a part belongs to: the open recording, or what the
//! microphone gives.

use crate::audio::mic_backend::{live_ring_base, live_stereo_tail, with_live_samples};
use crate::audio::piece_read::{read_views_in_pieces, PIECE_FRAMES};
use crate::audio::source::{AudioSource, ChannelView};
use crate::audio::streaming_source::read_views_ready;
use crate::pip::focus::{SoundId, SoundKey};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::sync::Arc;

#[derive(Clone)]
pub struct Sound {
    /// Its `view` is what the user chose and what the source displays for it
    /// ([`AudioSource::shown_view`]).
    pub key: SoundKey,
    /// Samples there are, from the sound's first.
    pub total: u64,
    pub channels: u32,
    /// `None`: the microphone.
    pub source: Option<Arc<dyn AudioSource>>,
}

impl PartialEq for Sound {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl std::fmt::Debug for Sound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} of {} samples", self.key, self.total)
    }
}

impl Sound {
    /// The open recording with the channels `view`. Tracked. `None` when no
    /// recording is open.
    pub fn open(state: AppState, view: ChannelView) -> Option<Self> {
        let index = state.library.current_index().get()?;
        state.library.files().with(|files| {
            let file = files.get(index)?;
            let source = file.audio.source.clone();
            let rate = file.audio.sample_rate;
            (rate > 0).then(|| Self {
                key: SoundKey {
                    file: Some(file.id),
                    session: 0,
                    rate,
                    view: source.shown_view(view),
                },
                total: source.total_samples(),
                channels: source.channel_count(),
                source: Some(source),
            })
        })
    }

    /// The recording `file`, open or not, with the channels that `view` gives
    /// for its source. Not tracked.
    pub fn of_file(
        state: AppState,
        file: u64,
        view: impl Fn(&dyn AudioSource) -> Option<ChannelView>,
    ) -> Option<Self> {
        state.library.files().with_untracked(|files| {
            let f = files.iter().find(|f| f.id == file)?;
            let source = f.audio.source.clone();
            Some(Self {
                key: SoundKey {
                    file: Some(file),
                    session: 0,
                    rate: f.audio.sample_rate,
                    view: source.shown_view(view(&*source)?),
                },
                total: source.total_samples(),
                channels: source.channel_count(),
                source: Some(source),
            })
        })
    }

    /// What the microphone has given so far. Reads no signals reactively.
    pub fn live(state: AppState) -> Option<Self> {
        let rate = state.mic.sample_rate().get_untracked();
        (rate > 0).then(|| Self {
            key: SoundKey {
                file: None,
                session: state.mic.processing_gen().get_untracked(),
                rate,
                view: ChannelView::MonoMix,
            },
            total: live_ring_base() + with_live_samples(state.is_tauri, |s| s.len()) as u64,
            channels: 1,
            source: None,
        })
    }

    pub fn id(&self) -> SoundId {
        SoundId::new(self.key, self.source.as_ref())
    }

    pub fn rate(&self) -> f64 {
        f64::from(self.key.rate)
    }

    /// The sample at `s` seconds, within the sound.
    pub fn sample(&self, s: f64) -> u64 {
        ((s.max(0.0) * self.rate()).round() as u64).min(self.total)
    }

    /// The sound is still the one of its file or live session: a recording's
    /// entry gets another one when it is saved. Not tracked.
    pub fn is_open(&self, state: AppState) -> bool {
        match (&self.source, self.key.file) {
            (Some(source), Some(file)) => state.file_has_source(file, source),
            _ => self.key.session == state.mic.processing_gen().get_untracked(),
        }
    }

    /// Read samples `from..to` of each of `views`. `None` when they cannot be
    /// read: the file is gone, or the microphone's oldest sound was dropped.
    pub async fn read(
        &self,
        state: AppState,
        views: &[ChannelView],
        from: u64,
        to: u64,
    ) -> Option<Vec<Vec<f32>>> {
        let len = to.saturating_sub(from) as usize;
        if let Some(source) = &self.source {
            let mut read = if len <= PIECE_FRAMES {
                read_views_ready(&**source, views, from, len).await.views?
            } else {
                let live = || self.is_open(state);
                read_views_in_pieces(&**source, views, from, len, live).await?
            };
            // Shorter when a part of the file cannot be read. The end of a
            // file can also have a few samples less than its header says.
            let got = read.iter().map(Vec::len).min()?;
            let missing = len.saturating_sub(got);
            if missing > 0 && (to < self.total || got == 0 || missing > self.key.rate as usize) {
                return None;
            }
            for view in &mut read {
                view.resize(len, 0.0);
            }
            return Some(read);
        }
        let start = from.checked_sub(live_ring_base())? as usize;
        if views.len() == 2 {
            // The newest sound only: that is all the stereo buffer is read for.
            let (left, right) = live_stereo_tail(state.is_tauri, len);
            return (!left.is_empty()).then(|| vec![left, right]);
        }
        let one = with_live_samples(state.is_tauri, |s| {
            s.get(start..start + len).map(<[f32]>::to_vec)
        })?;
        Some(vec![one; views.len()])
    }
}
