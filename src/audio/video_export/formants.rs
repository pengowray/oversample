//! The formants in an MP4 export: the dots over the spectrogram, or the balls
//! on the 3D surface, as the main view draws them. They are measured for the
//! whole video before its first frame.

use super::RenderParams;
use crate::canvas::voice_marks::{draw_voice_marks, FormantDots, MarksView};
use crate::canvas::xform_picture::PictureXform;
use crate::dsp::voice::VoiceOfPart;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::view_3d::Ball;
use crate::voice::{open_sound, VoicePieces};
use leptos::prelude::*;
use web_sys::CanvasRenderingContext2d;

/// Whether the main view can show the formants, so a video can: "Pitch and
/// formants" is on, and the picture is of the recording's own sound. Tracked.
pub fn offered(state: AppState) -> bool {
    state.voice.show_on_spectrogram().get()
        && !PictureXform::of_tiles(state).on
        && open_sound(state).is_some()
}

/// Whether an MP4 export has the formants: the user's own tick, else as the
/// main view. Tracked.
pub fn wanted(state: AppState) -> bool {
    offered(state) && state.export.video_formants().get().unwrap_or(true)
}

/// The formants of a video.
pub struct ForVideo {
    pieces: VoicePieces,
    hop_s: f64,
    dots: FormantDots,
}

impl ForVideo {
    /// Measures `from` to `to` seconds. `done` gets the share that is done, 0
    /// to 1. `dots`: how they look over the video's picture. `None` when the export is cancelled or the sound can't be read.
    pub async fn new(
        state: AppState,
        (from, to): (f64, f64),
        dots: FormantDots,
        done: impl Fn(f64),
    ) -> Option<Self> {
        let sound = untrack(|| open_sound(state))?;
        let settings = state.voice.settings().get_untracked();
        let pieces = crate::measure::pieces::<VoiceOfPart>(
            state,
            &sound,
            &settings.of_pieces(),
            (sound.sample(from), sound.sample(to)),
            &|| state.export.cancel().try_get_untracked() == Some(false),
            &done,
        )
        .await?;
        Some(Self {
            pieces,
            hop_s: f64::from(settings.params().hop_s),
            dots,
        })
    }

    /// Draws the dots of a frame that starts at `scroll` s. For a 3D frame it
    /// gives them as balls.
    pub(super) fn draw(
        &self,
        ctx: &CanvasRenderingContext2d,
        r: &RenderParams,
        zoom: f64,
        scroll: f64,
    ) -> Vec<Ball> {
        let view = MarksView {
            scroll_s: scroll,
            px_per_sec: zoom / r.time_res,
            min_freq: r.min_freq,
            max_freq: r.max_freq,
            width: f64::from(r.canvas_w),
            height: f64::from(r.canvas_h),
            axis_width: 0.0,
        };
        draw_voice_marks(ctx, &self.pieces, self.hop_s, None, &view, self.dots)
    }
}
