//! BirdNET+ V3.0 for the views drawn from its earlier layers (the Line drawing
//! box and the Abstract view): runs it while such a view is open, and says so in
//! the view when it can't run. [`VideoModel`] runs it for an MP4 export.

use crate::classifier::moments::{self, Status, Stopped};
use crate::classifier::{self, DownloadStatus, ModelChoice};
use crate::line_feed::{is_partial, TICK_MS};
use crate::pip::focus::Focus;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::every;
use leptos::prelude::*;
use oversample_ipc::classifier::catalog::BIRDNET_V3;
use std::cell::Cell;
use std::rc::Rc;

/// How often a view starts the model again after it has crashed.
const RESTARTS: u32 = 2;

/// Runs the model until the component that called this is gone. `wanted` gives
/// the sound and the start of the window in it that the view needs next. It is
/// asked again after each window, or every [`TICK_MS`].
pub fn run(
    state: AppState,
    wanted: impl Fn() -> Option<(Focus, u32)> + 'static,
) -> RwSignal<Status> {
    let status = RwSignal::new(Status::Loading);
    let in_use = StoredValue::new_local(Some(moments::InUse::new()));
    on_cleanup(move || {
        in_use.try_update_value(Option::take);
    });
    let start = move || {
        leptos::task::spawn_local(async move {
            let s = moments::start(state).await;
            let _ = status.try_set(s);
        });
    };
    start();
    classifier::refresh_downloads(state);
    // Start once the model has been downloaded, here or in the Call
    // detection tab.
    Effect::new(move |_| {
        let here = state
            .classifier
            .downloads()
            .with(|d| matches!(d.get(BIRDNET_V3.id), Some(DownloadStatus::Downloaded)));
        if here && status.get_untracked() == Status::NeedsDownload {
            status.set(Status::Loading);
            start();
        }
    });
    let restarts = Rc::new(Cell::new(0));
    let wanted = Rc::new(wanted);
    every(TICK_MS, move || {
        let (restarts, wanted) = (restarts.clone(), wanted.clone());
        async move {
            while status.try_get_untracked() == Some(Status::Ready) {
                // A recording that is not whole yet would give readings of other
                // windows than the whole one has.
                let Some((focus, window)) = wanted().filter(|(f, _)| !is_partial(state, f)) else {
                    return;
                };
                match moments::read(state, &focus, window).await {
                    Ok(true) => {}
                    // Its sound can't be read now.
                    Ok(false) => return,
                    Err(Stopped::Failed(e)) => {
                        let _ = status.try_set(Status::Failed(e.to_string()));
                    }
                    // Its worker is gone: it crashed while nothing waited for it
                    // here, for example in a video export.
                    Err(Stopped::Superseded) if restarts.get() < RESTARTS => {
                        restarts.set(restarts.get() + 1);
                        if status.try_set(Status::Loading).is_none() {
                            start();
                        }
                    }
                    Err(Stopped::Superseded) => {
                        let times = RESTARTS + 1;
                        let _ = status.try_set(Status::Failed(format!("it crashed {times} times")));
                    }
                }
            }
        }
    });
    status
}

/// The model for an MP4 export, which waits for the readings of each frame.
pub struct VideoModel {
    /// It has been started again after an error.
    restarted: bool,
    /// Why it stopped, and when in the video, ms.
    stopped: Option<(String, f64)>,
    _in_use: moments::InUse,
}

impl VideoModel {
    pub fn new() -> Self {
        Self {
            restarted: false,
            stopped: None,
            _in_use: moments::InUse::new(),
        }
    }

    /// Waits until the model takes requests. An error says why it does not.
    /// Never downloads anything. There must be an [`moments::InUse`] meanwhile.
    pub async fn ready(state: AppState) -> Result<(), String> {
        let name = "BirdNET+ V3.0";
        state
            .export
            .status()
            .set(Some(format!("Loading {name}\u{2026}")));
        match moments::start(state).await {
            Status::Ready => Ok(()),
            Status::NeedsDownload => Err(format!("{name} is not downloaded")),
            Status::Failed(e) => Err(format!("{name} stopped ({e})")),
            Status::Loading => Err(format!("{name} is not running")),
        }
    }

    /// Reads windows of `focus`'s sound until `wanted` gives none, `now` ms into
    /// the video. Reads nothing once the model has stopped.
    pub async fn read(
        &mut self,
        state: AppState,
        focus: &Focus,
        now: f64,
        wanted: impl Fn() -> Option<u32>,
    ) {
        while let Some(window) = wanted().filter(|_| self.stopped.is_none()) {
            match moments::read(state, focus, window).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(_) if !self.restarted => {
                    self.restarted = true;
                    moments::start(state).await;
                }
                Err(Stopped::Failed(e)) => self.stopped = Some((format!(" ({e})"), now)),
                Err(Stopped::Superseded) => self.stopped = Some((String::new(), now)),
            }
            if state.export.cancel().get_untracked() {
                break;
            }
        }
    }

    /// Why the model stopped, as " (the error)" or nothing, and when in the
    /// video, ms.
    pub fn stopped(&self) -> Option<(&str, f64)> {
        (self.stopped.as_ref()).map(|(why, at_ms)| (why.as_str(), *at_ms))
    }
}

/// What to show in place of the drawing while the model can't run: `why` with a
/// button that downloads it, or its error. Tracked.
pub fn missing(state: AppState, status: RwSignal<Status>, why: &'static str) -> Option<AnyView> {
    let downloading = state
        .classifier
        .downloads()
        .with(|d| match d.get(BIRDNET_V3.id) {
            Some(DownloadStatus::Downloading { fraction }) => Some((fraction * 100.0) as u32),
            _ => None,
        });
    match status.get() {
        Status::NeedsDownload if downloading.is_some() => {
            let percent = downloading.unwrap_or(0);
            let text = format!("Downloading BirdNET+ V3.0\u{2026} {percent}%");
            Some(view! { <span class="line-model-progress">{text}</span> }.into_any())
        }
        Status::NeedsDownload => Some(
            view! {
                <span>{why}</span>
                <button
                    class="psd-btn"
                    title="One-time download"
                    on:click=move |_| classifier::download(state, ModelChoice::BirdNetV3)
                >"Download BirdNET+"<span class="model-version">" V3.0"</span>" (72 MB)"</button>
            }
            .into_any(),
        ),
        Status::Failed(e) => Some(
            view! { <span>{format!("BirdNET+ V3.0 stopped with an error: {e}")}</span> }.into_any(),
        ),
        Status::Loading | Status::Ready => None,
    }
}
