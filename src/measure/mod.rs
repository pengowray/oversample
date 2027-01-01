//! Runs the calculations that give a result for a part of the sound
//! (`oversample_core::measure::Measure`), and keeps their pieces.
//!
//! - A panel calls [`follow`] with a closure that gives the part and the
//!   settings, and draws [`Following::shown`]. That is all it needs for
//!   measuring in steps, progress, stopping, streamed files, the store, and
//!   the play position or microphone as the part.
//! - A strip under the spectrogram calls [`ahead`], which measures what is in
//!   view and the seconds after it.
//! - [`get`] is for a single answer, such as the next pulse, and [`stored`] for
//!   a picture that is drawn many times a second from what there is.
//! - [`Ask`] is for a calculation that reads a recording from start to end
//!   (`oversample_core::measure::Scan`): for a tab or a button, or for every
//!   recording that is opened. [`look`] gives what there is of its result, and
//!   [`going`] how far it is.
//!
//! The page measures one piece at a time ([`queue`]), between the frames the main
//! view draws. A [`worker`] measures the pieces of some measures. Pieces are kept in
//! one [`store`] for all measures.
//! [`forget_file`] drops those of a file that was closed, or whose sound
//! changed, with the results of its scans. Pieces of another sound, rate, channel choice or setting have
//! another key, so an old result is never shown for new sound.

mod clock;
mod follow;
mod queue;
mod scan;
mod store;
mod strip;
pub(crate) mod worker;

pub(crate) use clock::now_ms;
pub use follow::{follow, work_in_bar, Following, Shown, Wanted};
pub use queue::Priority;
pub use scan::{of_tab, Ask};
pub use store::{finished, forget_file, going, look, result_changed, size, Going, Looked};
pub use strip::{ahead, Strip, StripWanted};

use crate::pip::focus::SoundId;
use crate::region::Sound;
use crate::state::AppState;
use oversample_core::measure::{Edges, Measure, Pace, PieceSound, Pieces, Span};
use queue::{PieceKey, Slices, Urgency};
use scan::on_screen;
use std::sync::Arc;

/// Why a piece was not measured.
enum Ended {
    /// It is not needed any more.
    NotWanted,
    /// The sound could not be read.
    Unreadable,
}

/// Which piece of which measure it is.
struct Which<M: Measure> {
    sound: SoundId,
    settings: M::Settings,
    span: Span,
    alone: bool,
}

impl<M: Measure> PartialEq for Which<M> {
    fn eq(&self, other: &Self) -> bool {
        self.sound == other.sound
            && self.settings == other.settings
            && (self.span, self.alone) == (other.span, other.alone)
    }
}

/// One piece, from the store or measured now.
async fn piece<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    (span, alone): (Span, bool),
    slices: &Slices<'_>,
) -> Result<Arc<M::Piece>, Ended> {
    let id = sound.id();
    if let Some(p) = store::get::<M>(&id, settings, span, alone) {
        return Ok(p);
    }
    let which = Which::<M> {
        sound: id.clone(),
        settings: settings.clone(),
        span,
        alone,
    };
    let _turn = queue::take_turn(slices, PieceKey::new(which)).await?;
    // Measured by another panel while this one waited.
    if let Some(p) = store::get::<M>(&id, settings, span, alone) {
        return Ok(p);
    }
    let keep = |made: &Arc<M::Piece>| {
        if sound.is_open(state) {
            store::put::<M>(id.clone(), settings, span, alone, made.clone());
        }
    };
    measured_now::<M>(state, sound, settings, (span, alone), slices, keep).await
}

/// One piece, measured now. `keep` is called before other tasks go on.
async fn measured_now<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    (span, alone): (Span, bool),
    slices: &Slices<'_>,
    keep: impl Fn(&Arc<M::Piece>),
) -> Result<Arc<M::Piece>, Ended> {
    let views = M::views(settings, sound.key.view, sound.channels);
    let read = || async {
        let read = sound.read(state, &views, span.from, span.to).await;
        read.ok_or(Ended::Unreadable)
    };
    fn input<'a>(sound: &Sound, span: Span, alone: bool, views: &'a [Vec<f32>]) -> PieceSound<'a> {
        PieceSound {
            rate: sound.key.rate,
            total: sound.total,
            span,
            alone,
            views,
        }
    }
    let mut samples = read().await?;
    if worker::takes::<M>() {
        slices.rest().await.ok_or(Ended::NotWanted)?;
        let in_worker = async {
            let needed = || slices.needed_as();
            let sent = input(sound, span, alone, &samples);
            let sent = worker::ask::<M>(settings, &sent, &needed).await;
            // Several long pieces can be in the worker, for a second or more.
            samples = Vec::new();
            let made = match sent {
                Ok(sent) => worker::answer(sent, &needed).await,
                Err(why) => Err(why),
            };
            match made {
                Ok(made) => {
                    let piece = Arc::new(made.piece);
                    keep(&piece);
                    slices.add_worker_ms(made.ms);
                    Some(Ok(piece))
                }
                Err(worker::NotMade::NotNeeded) => Some(Err(Ended::NotWanted)),
                Err(worker::NotMade::NoWorker) => None,
            }
        };
        if let Some(done) = slices.give(in_worker).await {
            return done;
        }
        samples = read().await?;
    }
    let input = input(sound, span, alone, &samples);
    let made = M::piece(settings, &input, slices).await;
    slices.end();
    let made = Arc::new(made.ok_or(Ended::NotWanted)?);
    keep(&made);
    Ok(made)
}

/// The pieces of `sound` for samples `start..end`.
fn plan<M: Measure>(
    sound: &Sound,
    settings: &M::Settings,
    (start, end): (u64, u64),
) -> Vec<(Span, bool)> {
    let cut = M::cut(settings, sound.key.rate, sound.total);
    let spans = cut.plan(start, end, sound.total);
    // A whole piece is the same one in every part.
    let alone = spans.len() == 1 && cut.edges == Edges::Exact;
    spans.into_iter().map(|s| (s, alone)).collect()
}

/// The pieces for samples `start..end` of `sound`, when all of them are in the
/// store. Measures nothing.
pub fn stored<M: Measure>(
    sound: &Sound,
    settings: &M::Settings,
    span: (u64, u64),
) -> Option<Vec<(Span, Arc<M::Piece>)>> {
    let id = sound.id();
    plan::<M>(sound, settings, span)
        .into_iter()
        .map(|(s, alone)| Some((s, store::get::<M>(&id, settings, s, alone)?)))
        .collect()
}

/// The pieces for samples `start..end` of `sound` that are in the store, in
/// time order. Measures nothing.
pub fn there<M: Measure>(
    sound: &Sound,
    settings: &M::Settings,
    span: (u64, u64),
) -> Vec<(Span, Arc<M::Piece>)> {
    let id = sound.id();
    plan::<M>(sound, settings, span)
        .into_iter()
        .filter_map(|(s, alone)| Some((s, store::get::<M>(&id, settings, s, alone)?)))
        .collect()
}

fn join<M: Measure>(
    sound: &Sound,
    settings: &M::Settings,
    how: &M::Join,
    (start, end): (u64, u64),
    pieces: &[(Span, Arc<M::Piece>)],
) -> M::Out {
    M::join(
        settings,
        how,
        &Pieces {
            rate: sound.key.rate,
            total: sound.total,
            start,
            end,
            pieces,
        },
    )
}

/// The result for samples `start..end` of `sound`. `None` when `wanted` turns
/// false first, or the sound cannot be read.
pub async fn get<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    how: &M::Join,
    span: (u64, u64),
    wanted: &dyn Fn() -> bool,
) -> Option<M::Out> {
    get_with_progress::<M>(state, sound, settings, how, span, wanted, &|_| ()).await
}

/// [`get`] for a picture on screen: it waits for what the user asked for.
pub async fn get_in_view<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    how: &M::Join,
    span: (u64, u64),
    wanted: &dyn Fn() -> bool,
) -> Option<M::Out> {
    let priority = Priority::InView;
    joined::<M>(state, sound, settings, how, span, priority, wanted, &|_| ()).await
}

/// How long the work on pieces took, in ms, without the waits.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Worked {
    pub page_ms: f64,
    pub worker_ms: f64,
}

/// Measures what the store does not have of samples `start..end`, for a picture
/// that is drawn with [`stored`]. Stops when `wanted` turns false.
pub async fn prepare<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    span: (u64, u64),
    priority: Priority,
    wanted: &dyn Fn() -> bool,
) -> Worked {
    let slices = Slices::new(Urgency::new(priority), wanted);
    let _ = in_order::<M>(state, sound, settings, span, &slices, &|_| ()).await;
    slices.worked()
}

/// [`get`], with `done` called with the share measured, 0 to 1.
pub async fn get_with_progress<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    how: &M::Join,
    span: (u64, u64),
    wanted: &dyn Fn() -> bool,
    done: &dyn Fn(f64),
) -> Option<M::Out> {
    joined::<M>(
        state,
        sound,
        settings,
        how,
        span,
        Priority::Asked,
        wanted,
        done,
    )
    .await
}

/// The result for samples `start..end` of a recording that is searched as a
/// whole, for a tab or a button. Pieces whose sound can't be read are left out.
/// `priority` is asked for again and again, and counts while the recording is
/// the one on screen. `done` is called with the share measured, 0 to 1. `None`:
/// it is not `wanted` any more, or the recording was closed.
#[allow(clippy::too_many_arguments)]
pub async fn get_readable<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    how: &M::Join,
    span: (u64, u64),
    priority: impl Fn() -> Priority + 'static,
    wanted: &dyn Fn() -> bool,
    done: &dyn Fn(f64),
) -> Option<M::Out> {
    let wanted = || wanted() && sound.is_open(state);
    let slices = Slices::new(on_screen(state, sound.key.file, priority), &wanted);
    let plan = plan::<M>(sound, settings, span);
    let count = plan.len() as f64;
    let mut pieces = Vec::new();
    for (i, (s, alone)) in plan.into_iter().enumerate() {
        match piece::<M>(state, sound, settings, (s, alone), &slices).await {
            Ok(made) => pieces.push((s, made)),
            Err(Ended::Unreadable) if wanted() => {}
            Err(_) => return None,
        }
        done((i + 1) as f64 / count);
    }
    Some(join::<M>(sound, settings, how, span, &pieces))
}

#[allow(clippy::too_many_arguments)]
async fn joined<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    how: &M::Join,
    span: (u64, u64),
    priority: Priority,
    wanted: &dyn Fn() -> bool,
    done: &dyn Fn(f64),
) -> Option<M::Out> {
    let pieces = measured::<M>(state, sound, settings, span, priority, wanted, done).await?;
    Some(join::<M>(sound, settings, how, span, &pieces))
}

/// The pieces for samples `start..end` of `sound`, in time order, for a
/// picture. `done` is called with the share measured, 0 to 1. `None` as with
/// [`get`].
pub async fn pieces<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    span: (u64, u64),
    wanted: &dyn Fn() -> bool,
    done: &dyn Fn(f64),
) -> Option<Vec<(Span, Arc<M::Piece>)>> {
    measured::<M>(state, sound, settings, span, Priority::Asked, wanted, done).await
}

async fn measured<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    span: (u64, u64),
    priority: Priority,
    wanted: &dyn Fn() -> bool,
    done: &dyn Fn(f64),
) -> Option<Vec<(Span, Arc<M::Piece>)>> {
    let slices = Slices::new(Urgency::new(priority), wanted);
    in_order::<M>(state, sound, settings, span, &slices, done).await
}

async fn in_order<M: Measure>(
    state: AppState,
    sound: &Sound,
    settings: &M::Settings,
    span: (u64, u64),
    slices: &Slices<'_>,
    done: &dyn Fn(f64),
) -> Option<Vec<(Span, Arc<M::Piece>)>> {
    let mut pieces = Vec::new();
    let plan = plan::<M>(sound, settings, span);
    let count = plan.len() as f64;
    for (s, alone) in plan {
        let made = piece::<M>(state, sound, settings, (s, alone), slices)
            .await
            .ok()?;
        pieces.push((s, made));
        done(pieces.len() as f64 / count);
    }
    Some(pieces)
}
