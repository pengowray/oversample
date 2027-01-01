//! The marks of the Call measurements tab in an MP4 export: each call's line and
//! name, as over the main view's spectrogram. The calls are measured for the
//! whole video before its first frame.

use super::RenderParams;
use crate::call_figures::{
    marks_others, open_sound, settings_known, CallPieces, OtherMarks, ShownCall,
};
use crate::canvas::call_marks::{draw_call_marks, CallMarks};
use crate::canvas::xform_picture::PictureXform;
use crate::dsp::call_shape::CallsOfPart;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::sync::Arc;
use web_sys::CanvasRenderingContext2d;

/// Whether the main view can show the marks, so a video can: "Call
/// measurements" is on, and the picture is of the recording's own sound.
/// Tracked.
pub fn offered(state: AppState) -> bool {
    state.call_figures.show_on_spectrogram().get()
        && !PictureXform::of_tiles(state).on
        && open_sound(state).is_some()
}

/// Whether an MP4 export has the marks: the user's own tick, else as the main
/// view. Tracked.
pub fn wanted(state: AppState) -> bool {
    offered(state) && state.export.video_calls().get().unwrap_or(true)
}

/// The calls of a video.
pub struct ForVideo {
    pieces: CallPieces,
    rate: u32,
    others: OtherMarks,
    /// Where the annotations drawn in the video have a label.
    labelled: Vec<f64>,
    /// The call in the open tab, with the typical call it is compared with.
    shown: Option<Arc<ShownCall>>,
}

impl ForVideo {
    /// Measures `from` to `to` seconds. `done` gets the share that is done, 0
    /// to 1. `None` when the export is cancelled or the sound can't be read.
    pub async fn new(
        state: AppState,
        (from, to): (f64, f64),
        labelled: Vec<f64>,
        done: impl Fn(f64),
    ) -> Option<Self> {
        let sound = untrack(|| open_sound(state))?;
        let wanted = || state.export.cancel().try_get_untracked() == Some(false);
        let settings = settings_known(state, &sound, &wanted).await?;
        let id = sound.id();
        let shown = state.call_figures.shown().get_untracked();
        let others = untrack(|| marks_others(state));
        let pieces = crate::measure::pieces::<CallsOfPart>(
            state,
            &sound,
            &settings,
            (sound.sample(from.max(0.0)), sound.sample(to)),
            &wanted,
            &done,
        )
        .await?;
        Some(Self {
            pieces,
            rate: sound.key.rate,
            others,
            labelled,
            shown: shown.filter(|s| s.sound == id),
        })
    }

    /// Draws the marks of a frame that starts at `scroll` s.
    pub(super) fn draw(
        &self,
        ctx: &CanvasRenderingContext2d,
        r: &RenderParams,
        zoom: f64,
        scroll: f64,
    ) {
        let marks = CallMarks {
            pieces: &self.pieces,
            rate: self.rate,
            others: self.others,
            labelled: &self.labelled,
            shown: self.shown.as_deref(),
        };
        draw_call_marks(ctx, &marks, &r.marks_view(zoom, scroll));
    }
}
