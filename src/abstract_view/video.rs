//! The Abstract view in an MP4 export (`crate::audio::video_export`): pictures of
//! its own, which are all made before a frame is drawn.

use super::{Clip, Made, Painter, Place, View};
use crate::classifier::moments;
use crate::components::line_model::VideoModel;
use crate::pip::focus::Focus;
use crate::pip::LinePartsOff;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile, VideoViewMode};
use crate::web_util::yield_now;
use leptos::prelude::*;
use web_sys::CanvasRenderingContext2d;

/// The most time for making pictures before the page gets a turn, ms.
const WORK_MS: f64 = 30.0;

pub struct ForVideo {
    state: AppState,
    /// The sound and the parts turned off, as when the export was started.
    focus: Focus,
    off: LinePartsOff,
    view: View,
    painter: Painter,
    model: VideoModel,
}

impl ForVideo {
    /// For a video of `file` whose frames are at `place`. An error says why the
    /// video can't have the Abstract view.
    pub async fn new(
        state: AppState,
        file: &LoadedFile,
        place: Place,
        mode: VideoViewMode,
    ) -> Result<Self, String> {
        let channels = state.viewmode.channel_view().get_untracked();
        let focus = Focus::playing(file, channels, 0.0).ok_or("the file has no sound")?;
        let clip = Clip::new(state, focus, place);
        if clip.is_too_far_out() {
            return Err(match mode {
                VideoViewMode::StaticPlayhead => {
                    "the sound is too long for one picture. Choose \"Scrolling\" or export a \
                     shorter part"
                }
                VideoViewMode::ScrollingView => "zoom in before the export",
            }
            .to_string());
        }
        let model = VideoModel::new();
        VideoModel::ready(state).await?;
        Ok(Self {
            state,
            focus: clip.focus,
            off: clip.off,
            view: View::default(),
            painter: Painter::new(),
            model,
        })
    }

    /// Makes all pictures that a frame at `place` shows. `analysed` is told how
    /// much of the frame's sound the model has read, 0 to 1. With the model
    /// stopped, only the parts that it had read.
    pub async fn step(&mut self, place: Place, analysed: impl Fn(f64)) {
        let clip = Clip {
            focus: self.focus.clone(),
            place,
            off: self.off,
        };
        self.view.show(&clip);
        self.view.clips = vec![clip.clone()];
        if let Some((from, to)) = clip.moments() {
            let key = clip.focus.key;
            let wanted = || {
                let read = (from..=to).filter(|&m| moments::is_read(key, m)).count();
                analysed(read as f64 / f64::from(to - from + 1));
                moments::wanted_between(&clip.focus, from, from, to)
            };
            self.model.read(self.state, &clip.focus, 0.0, wanted).await;
        }
        let cancelled = || self.state.export.cancel().get_untracked();
        let now = crate::canvas::tile_work::now_ms;
        let mut since = now();
        // A picture stays as it is, also when the model reads its sound again for
        // a box in the video: it would change while it is in view.
        while let Some(job) = self.view.next(None, false) {
            if cancelled() || !self.painter.has_sound(self.state, &job).await {
                return;
            }
            match self.painter.draw(&mut self.view, &job) {
                Some(Made::Slice | Made::Picture) => {}
                Some(Made::Nothing) | None => return,
            }
            if now() - since > WORK_MS {
                yield_now().await;
                since = now();
            }
        }
    }

    /// Draws the frame of the last [`ForVideo::step`] over the grey spectrogram.
    pub fn draw(&self, ctx: &CanvasRenderingContext2d) {
        for clip in &self.view.clips {
            self.view.draw(ctx, clip);
        }
    }

    /// What to tell the user about the video once it is made.
    pub fn note(&self) -> Option<String> {
        let (why, _) = self.model.stopped()?;
        Some(format!(
            "The Abstract view in the video is not complete: BirdNET+ V3.0 stopped{why}."
        ))
    }
}
