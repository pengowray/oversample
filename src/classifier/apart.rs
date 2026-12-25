//! A classifier run apart from the Call detection tab's, for a kept set's
//! Regenerate (`crate::kept::regenerate`).
//!
//! It runs in a worker of its own ([`worker::Lane::Apart`]), started for the
//! run and stopped after it, with its own run numbers. It reads the channels,
//! region and step it is given, not the tab's, and returns its results
//! instead of putting them in the store, so it neither cancels the tab's run
//! nor is cancelled by it, and the tab's results stay as they are. It never
//! downloads: a model not on this device stops it with
//! [`ClassifierError::NotDownloaded`]. With [`run_with_boxes`], BirdNET+
//! V3.0 also finds the bird boxes, returned with the results.

use super::boxes::BoxRun;
use super::parts::Length;
pub use super::worker::Stopped;
use super::worker::{self, Lane};
use super::{
    birdnet_v3_labels, catalog, labels, load_bat_heads_in, model_files, part_for, passes_for,
    step_for, store, stream_in, ClassifierError, ClassifierRun, ModelChoice, WINDOWS_PER_PIECE,
};
use crate::channel_choice::MeasuredChannels;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_ipc::classifier::WindowFilter;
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

/// What [`run`] scores.
#[derive(Clone, Copy, Debug)]
pub struct What {
    pub channels: MeasuredChannels,
    pub choice: ModelChoice,
    /// The step between window starts ([`step_for`]).
    pub step_secs: f64,
    /// Only the windows that overlap this part, in seconds, as
    /// `super::analyse_range`.
    pub part: Option<(f64, f64)>,
}

/// Run `what.choice` and return the results. `progress` gets the share done,
/// 0 to 1; the run stops once `alive` is false.
pub async fn run(
    state: AppState,
    what: What,
    progress: impl Fn(f64),
    alive: impl Fn() -> bool + Copy,
) -> Result<ClassifierRun, Stopped> {
    run_with_boxes(state, what, false, progress, alive)
        .await
        .map(|(run, _)| run)
}

/// [`run`], and for BirdNET+ V3.0 with `boxes`, the bird boxes too, as a
/// BirdNET+ V3.0 Analyse with them finds them (`super::run_task`): Just-Bird
/// over the whole recording first, then the windows, with the windows on
/// the 1.5 s grid that name the boxes added.
pub async fn run_with_boxes(
    state: AppState,
    what: What,
    boxes: bool,
    progress: impl Fn(f64),
    alive: impl Fn() -> bool + Copy,
) -> Result<(ClassifierRun, Option<BoxRun>), Stopped> {
    let What {
        channels,
        choice,
        step_secs,
        ..
    } = what;
    let boxes = boxes && choice == ModelChoice::BirdNetV3;
    let method = choice.method();
    let mut needed = choice.files();
    if boxes {
        needed.push(&catalog::JUST_BIRD);
    }
    let (source, rate, _stop) = prepare(state, channels, method, &needed, alive).await?;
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
            if boxes {
                worker::ensure_model_in(Lane::Apart, &catalog::JUST_BIRD).await?;
            }
            (None, labels)
        }
    };
    if !alive() {
        return Err(Stopped::Superseded);
    }
    let (backbone, head) = model_files(choice);
    let step_secs = step_for(method, step_secs);
    let model_rate = method.model_rate() as f64;
    // As `super::run_task`: the windows on the 1.5 s grid name the boxes, in
    // a pass of their own when the step does not give them.
    let (passes, naming_pass) = passes_for(method, step_secs, boxes);
    let key = (channels, method);
    // The box pass counts as one more pass for the progress.
    let n = (passes.len() + usize::from(boxes)).max(1) as f64;
    let found = if boxes {
        let progress = |done| progress(done / n);
        Some(box_pass(&*source, channels, rate, what.part, progress, alive).await?)
    } else {
        None
    };
    let filter = what.part.map(|span| WindowFilter {
        // The windows that name a box reach out of the part with it.
        spans: found
            .as_ref()
            .map_or_else(Vec::new, |b| b.spans_over(span))
            .into_iter()
            .chain([span])
            .collect(),
        inside: true,
    });
    let first = usize::from(boxes);
    let mut run = ClassifierRun::empty(method, region, backbone, head, rate, labels, step_secs);
    let mut embeddings = Vec::new();
    for (i, pass) in passes.iter().enumerate() {
        let naming = naming_pass && i == 1;
        let Some(part) = part_for(
            method,
            rate,
            source.total_samples(),
            source.length_is_estimated(),
            &pass.offsets,
            filter.as_ref(),
            |_| false,
        ) else {
            continue;
        };
        let run_id = next_run_id();
        let piece_secs = WINDOWS_PER_PIECE * method.window_secs() / pass.offsets.len() as f64;
        let piece = ((piece_secs * rate as f64) as u64).max(4096);
        worker::start_in(
            Lane::Apart,
            run_id,
            key,
            rate,
            part.pass,
            worker::BoxPass::None,
        )?;
        stream_in(
            Lane::Apart,
            &*source,
            channels.view,
            run_id,
            piece,
            (part.from, part.to),
            |done| progress(((first + i) as f64 + done) / n),
            alive,
        )
        .await?;
        let (windows, sent) = worker::take_windows(Lane::Apart);
        let len = method.embedding_len();
        for (j, (start_s, end_s, top)) in windows.into_iter().enumerate() {
            let e = sent.get(j * len..(j + 1) * len).unwrap_or(&[]);
            run.insert_reading(&mut embeddings, start_s, end_s, top, e);
        }
        run.whole_file = what.part.is_none();
        // The pass for the bird boxes does not change the spacing.
        if !naming {
            run.spacing_secs = pass.spacing as f64 / model_rate;
        }
    }
    run.complete = true;
    Ok((run, found))
}

/// The bird boxes of `channels` in `part` (seconds; `None` is the whole
/// recording) from Just-Bird alone, as the Call detection tab finds them
/// before an Analyse (`super::find_boxes`).
pub async fn find_boxes(
    state: AppState,
    channels: MeasuredChannels,
    part: Option<(f64, f64)>,
    progress: impl Fn(f64),
    alive: impl Fn() -> bool + Copy,
) -> Result<BoxRun, Stopped> {
    let method = super::Method::BirdNetV3;
    let (source, rate, _stop) =
        prepare(state, channels, method, &[&catalog::JUST_BIRD], alive).await?;
    worker::ensure_model_in(Lane::Apart, &catalog::JUST_BIRD).await?;
    if !alive() {
        return Err(Stopped::Superseded);
    }
    box_pass(&*source, channels, rate, part, progress, alive).await
}

/// The file of `channels` and its sample rate, once `needed` are all on
/// this device, with the apart worker started. The worker stops when the
/// guard returned is dropped.
async fn prepare(
    state: AppState,
    channels: MeasuredChannels,
    method: super::Method,
    needed: &[&'static catalog::ModelFile],
    alive: impl Fn() -> bool,
) -> Result<(std::sync::Arc<dyn oversample_core::audio::source::AudioSource>, u32, Stop), Stopped> {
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
    for f in needed {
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
    let stop = Stop(OWNER.with(|o| {
        o.set(o.get().wrapping_add(1));
        o.get()
    }));
    // A worker left by a run stopped before its guard dropped.
    worker::terminate_in(Lane::Apart);
    worker::ensure_started_in(Lane::Apart, state).await?;
    Ok((source, rate, stop))
}

/// Just-Bird over `part` (seconds; `None` is the whole recording) of
/// `channels` of `source` (at sample rate `rate`), as the tab's box pass
/// (`super::box_pass`). Just-Bird must be loaded in the apart worker.
async fn box_pass(
    source: &dyn oversample_core::audio::source::AudioSource,
    channels: MeasuredChannels,
    rate: u32,
    part: Option<(f64, f64)>,
    progress: impl Fn(f64),
    alive: impl Fn() -> bool + Copy,
) -> Result<BoxRun, Stopped> {
    let method = super::Method::BirdNetV3;
    let mut b = BoxRun::new(rate);
    let length = Length {
        rate,
        total: source.total_samples(),
    };
    let Some(missing) = b.missing(part, length, source.length_is_estimated()) else {
        return Ok(b);
    };
    let run_id = next_run_id();
    let piece_secs = WINDOWS_PER_PIECE * method.window_secs();
    let piece = ((piece_secs * rate as f64) as u64).max(4096);
    worker::start_in(
        Lane::Apart,
        run_id,
        (channels, method),
        rate,
        missing.pass,
        worker::BoxPass::Only {
            to_end: missing.to == length.total,
        },
    )?;
    stream_in(
        Lane::Apart,
        source,
        channels.view,
        run_id,
        piece,
        (missing.from, missing.to),
        progress,
        alive,
    )
    .await?;
    // `BoxesDone` comes before the pass's `Done`, which `stream_in` waits for.
    let (windows, samples) = worker::take_boxes(Lane::Apart);
    for (index, boxes) in windows {
        b.add(index, boxes);
    }
    b.samples = samples;
    Ok(b)
}

/// The number of the apart worker's next pass.
fn next_run_id() -> u32 {
    RUN_ID.with(|r| {
        r.set(r.get().wrapping_add(1));
        r.get()
    })
}
