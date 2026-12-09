//! A classifier run apart from the Call detection tab's, for a kept set's
//! Regenerate (`crate::kept::regenerate`).
//!
//! It runs in a worker of its own ([`worker::Lane::Apart`]), started for the
//! run and stopped after it, with its own run numbers. It reads the channels,
//! region and step it is given, not the tab's, and returns its results
//! instead of putting them in the store, so it neither cancels the tab's run
//! nor is cancelled by it, and the tab's results stay as they are. It never
//! downloads: a model not on this device stops it with
//! [`ClassifierError::NotDownloaded`]. It finds no bird boxes.

pub use super::worker::Stopped;
use super::worker::{self, Lane};
use super::{
    birdnet_v3_labels, catalog, labels, load_bat_heads_in, model_files, step_for, store, stream_in,
    ClassifierError, ClassifierRun, ModelChoice, WINDOWS_PER_PIECE,
};
use crate::channel_choice::MeasuredChannels;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::Cell;

thread_local! {
    /// The number of the apart worker's last pass.
    static RUN_ID: Cell<u32> = const { Cell::new(0) };
    /// The run that has the apart worker now.
    static OWNER: Cell<u32> = const { Cell::new(0) };
}

/// Stops the apart worker when run `.0` ends, however it ends, unless a
/// newer run has it by then (a stopped run can wake after the next began).
struct Stop(u32);

impl Drop for Stop {
    fn drop(&mut self) {
        if OWNER.with(Cell::get) == self.0 {
            worker::terminate_in(Lane::Apart);
        }
    }
}

/// Stop the run under way, if any: its worker stops and the run ends with
/// [`Stopped::Superseded`].
pub fn stop() {
    worker::terminate_in(Lane::Apart);
}

/// Run `choice` over `channels` of their file, with `step_secs` between
/// window starts ([`step_for`]), and return the results. `progress` gets the
/// share done, 0 to 1; the run stops once `alive` is false.
pub async fn run(
    state: AppState,
    channels: MeasuredChannels,
    choice: ModelChoice,
    step_secs: f64,
    progress: impl Fn(f64),
    alive: impl Fn() -> bool + Copy,
) -> Result<ClassifierRun, Stopped> {
    let method = choice.method();
    let file = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.id == channels.file)
            .map(|f| (f.audio.source.clone(), f.audio.sample_rate))
    });
    let (source, rate) = file.ok_or(ClassifierError::FileNotFound)?;
    if let Some(min) = method.min_source_rate() {
        if rate < min {
            return Err(ClassifierError::SampleRateTooLow { rate, min }.into());
        }
    }
    for f in choice.files() {
        if !store::is_downloaded(f).await {
            return Err(ClassifierError::NotDownloaded {
                file: f.id.to_string(),
            }
            .into());
        }
    }
    if !alive() {
        return Err(Stopped::Superseded);
    }
    let _stop = Stop(OWNER.with(|o| {
        o.set(o.get().wrapping_add(1));
        o.get()
    }));
    // A worker left by a run stopped before its guard dropped.
    worker::terminate_in(Lane::Apart);
    worker::ensure_started_in(Lane::Apart, state).await?;
    let (region, labels) = match choice {
        ModelChoice::BirdNet => {
            let labels = labels(state, &catalog::BIRDNET_LABELS).await?;
            worker::ensure_model_in(Lane::Apart, &catalog::BACKBONE).await?;
            (None, labels)
        }
        ModelChoice::Bats(scope) => {
            worker::ensure_model_in(Lane::Apart, &catalog::BACKBONE).await?;
            (
                Some(scope),
                load_bat_heads_in(Lane::Apart, state, scope).await?,
            )
        }
        ModelChoice::Perch => {
            let labels = labels(state, &catalog::PERCH_LABELS).await?;
            worker::ensure_model_in(Lane::Apart, &catalog::PERCH_EMBEDDING).await?;
            worker::ensure_model_in(Lane::Apart, &catalog::PERCH_CLASSIFIER).await?;
            (None, labels)
        }
        ModelChoice::BirdNetV3 => {
            let labels = birdnet_v3_labels().await?;
            worker::ensure_model_in(Lane::Apart, &catalog::BIRDNET_V3).await?;
            (None, labels)
        }
    };
    if !alive() {
        return Err(Stopped::Superseded);
    }
    let (backbone, head) = model_files(choice);
    let step_secs = step_for(method, step_secs);
    let model_rate = method.model_rate() as f64;
    let window = method.window_samples() as u32;
    let passes = oversample_ipc::classifier::refine_passes(
        window,
        method.step_samples(step_secs).unwrap_or(window),
    );
    let mut run = ClassifierRun::empty(method, region, backbone, head, rate, labels, step_secs);
    let mut embeddings = Vec::new();
    let key = (channels, method);
    let n = passes.len().max(1) as f64;
    for (i, pass) in passes.iter().enumerate() {
        let run_id = RUN_ID.with(|r| {
            r.set(r.get().wrapping_add(1));
            r.get()
        });
        let piece_secs = WINDOWS_PER_PIECE * method.window_secs() / pass.offsets.len() as f64;
        let piece = ((piece_secs * rate as f64) as u64).max(4096);
        worker::start_in(
            Lane::Apart,
            run_id,
            key,
            rate,
            pass.offsets.clone(),
            None,
            worker::BoxPass::None,
        )?;
        stream_in(
            Lane::Apart,
            &*source,
            channels.view,
            run_id,
            piece,
            |done| progress((i as f64 + done) / n),
            alive,
        )
        .await?;
        let (windows, sent) = worker::take_windows(Lane::Apart);
        let len = method.embedding_len();
        for (j, (start_s, end_s, top)) in windows.into_iter().enumerate() {
            let e = sent.get(j * len..(j + 1) * len).unwrap_or(&[]);
            run.insert_reading(&mut embeddings, start_s, end_s, top, e);
        }
        run.whole_file = true;
        run.spacing_secs = pass.spacing as f64 / model_rate;
    }
    run.complete = true;
    Ok(run)
}
