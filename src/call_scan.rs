//! The in-built call detector on a file or a part of it, for the Call detection
//! tab's search and for Regenerate of a kept set. The pieces of
//! [`DetectedCalls`] stay in the store of `crate::measure`, so going back to a
//! recording or to earlier settings needs no new search. The Call measurements
//! tab has its calls from the same detector, cut into the same pieces.

use crate::channel_choice::MeasuredChannels;
use crate::dsp::call_detect::content_top::{self, ContentTopEstimator};
use crate::dsp::call_detect::pieces::{DetectedCalls, SearchSettings};
use crate::dsp::call_detect::{CallScanParams, DetectedCall};
use crate::measure::{self, Ask, Priority};
use crate::part_of::{PartOf, Span};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::audio::source::ChannelView;
use oversample_core::erased_sort::SortErased;
use oversample_core::measure::{Block, Next, Pace, Reading, Scan};
use std::sync::Arc;

/// Samples searched between two pauses.
const RUN: usize = 1 << 12;
/// What the Calls tab's detections are of.
#[derive(Clone, Debug, PartialEq)]
pub struct Search {
    pub channels: MeasuredChannels,
    /// Train settings are left at their defaults here: changing them
    /// regroups without a new search.
    pub params: CallScanParams,
    /// The parts searched, each on its own: `[None]` is the whole file.
    pub parts: Vec<PartOf>,
}

/// What a search found.
#[derive(Clone)]
pub struct Found {
    pub calls: Arc<Vec<DetectedCall>>,
    /// The band searched, in Hz; `None` when the settings leave no band.
    pub band_hz: Option<(f32, f32)>,
    /// The highest frequency a lossy file holds, when it was measured.
    pub content_top_hz: Option<f32>,
}

/// `params` with the train settings left out: they change nothing in what a
/// search finds.
pub fn without_trains(params: &CallScanParams) -> CallScanParams {
    SearchSettings::new(params).params().clone()
}

/// Looks for the cutoff of a lossy file's encoder, in short pieces from all
/// over the file. The file holds nothing above it, and the few frames that do
/// get through read as calls, so only the frequencies below it are searched.
struct Cutoff {
    view: ChannelView,
    total: u64,
    rate: u32,
    estimator: Option<ContentTopEstimator>,
}

impl Cutoff {
    fn new(sound: &Sound) -> Self {
        Self {
            view: sound.key.view,
            total: sound.total,
            rate: sound.key.rate,
            estimator: None,
        }
    }
}

impl Scan for Cutoff {
    const NAME: &'static str = "encoder cutoff";
    const STAYS: bool = true;
    type Settings = ();
    /// Hz. `None`: there is none.
    type Out = Option<f32>;

    async fn next(&mut self, _: &impl Pace) -> Option<Next> {
        if self.estimator.is_some() {
            return Some(Next::Done);
        }
        self.estimator = Some(ContentTopEstimator::new(self.rate));
        let pieces = content_top::sample_plan(self.total, self.rate).into_iter();
        Some(Next::Read(Reading {
            views: vec![self.view],
            spans: pieces.map(|(at, len)| (at, at + len as u64)).collect(),
            share: (0.0, 1.0),
        }))
    }

    async fn block(&mut self, block: &Block<'_>, pace: &impl Pace) -> Option<()> {
        let estimator = self.estimator.as_mut()?;
        let (samples, missing) = block.view(0);
        for run in samples.chunks(RUN) {
            estimator.push(run);
            pace.rest().await?;
        }
        if missing > 0 || block.ends {
            estimator.begin_piece();
        }
        Some(())
    }

    fn finish(self) -> Option<f32> {
        self.estimator?.finish()
    }

    fn bytes(_: &Option<f32>) -> usize {
        std::mem::size_of::<Option<f32>>()
    }
}

/// Whether the cutoff has to be known before `sound` is searched. Tracked.
fn needs_cutoff(state: AppState, sound: &Sound, params: &CallScanParams) -> bool {
    let has_band = params.band_hz(sound.key.rate as f32).is_some();
    has_band
        && state.library.files().with(|files| {
            let file = files.iter().find(|f| Some(f.id) == sound.key.file);
            file.is_some_and(|f| f.audio.metadata.pcm_bits().is_none())
        })
}

fn under(params: &CallScanParams, cutoff_hz: Option<f32>) -> SearchSettings {
    let mut params = params.clone();
    if let Some(top) = cutoff_hz {
        params.band_hi_hz = Some(params.band_hi_hz.map_or(top, |hi| hi.min(top)));
    }
    SearchSettings::new(&params)
}

/// The settings that `sound` is searched with when the user's are `params`.
/// `None` until a lossy file's cutoff is known, which [`find_cutoff`] looks
/// for. Tracked.
pub fn settings_of(
    state: AppState,
    sound: &Sound,
    params: &CallScanParams,
) -> Option<SearchSettings> {
    if !needs_cutoff(state, sound, params) {
        return Some(SearchSettings::new(params));
    }
    let cutoff = measure::look::<Cutoff>(&sound.id(), &()).finished()?;
    Some(under(params, *cutoff))
}

/// The settings that `sound` is searched with, and the cutoff when there is
/// one. `None` when it is not `wanted` any more or the sound was closed.
pub async fn find_cutoff(
    state: AppState,
    sound: &Sound,
    params: &CallScanParams,
    priority: impl Fn() -> Priority + 'static,
    wanted: &dyn Fn() -> bool,
) -> Option<(SearchSettings, Option<f32>)> {
    if !untrack(|| needs_cutoff(state, sound, params)) {
        return Some((SearchSettings::new(params), None));
    }
    let ask = Ask::new(sound.clone(), (), |_| ());
    let cutoff = ask.scan(state, priority, wanted, || Cutoff::new(sound));
    let cutoff = *cutoff.await?;
    Some((under(params, cutoff), cutoff))
}

/// The calls that are at least partly in `part` of `channels`, found with
/// `params`. They are joined from the pieces of [`DetectedCalls`], so a part
/// has the same calls as the whole, and those of the Calls tab.
/// `progress` gets the share done, 0 to 1. `None` when it is not `wanted` any
/// more or the sound was closed.
pub async fn read(
    state: AppState,
    channels: MeasuredChannels,
    (params, part): (&CallScanParams, PartOf),
    priority: impl Fn() -> Priority + Clone + 'static,
    wanted: &dyn Fn() -> bool,
    progress: impl Fn(f64) + 'static,
) -> Option<Found> {
    let sound = untrack(|| channels.sound(state))?;
    let found = find_cutoff(state, &sound, params, priority.clone(), wanted).await;
    let (settings, content_top_hz) = found?;
    let span = part.unwrap_or((0, sound.total));
    let calls = measure::get_readable::<DetectedCalls>(
        state,
        &sound,
        &settings,
        &(),
        span,
        priority,
        wanted,
        &progress,
    );
    Some(Found {
        calls: Arc::new(calls.await?),
        band_hz: settings.params().band_hz(sound.key.rate as f32),
        content_top_hz,
    })
}

/// True when [`read`] has nothing to search.
pub fn is_found(
    state: AppState,
    channels: MeasuredChannels,
    (params, part): (&CallScanParams, PartOf),
) -> bool {
    untrack(|| {
        let Some(sound) = channels.sound(state) else {
            return false;
        };
        let span = part.unwrap_or((0, sound.total));
        settings_of(state, &sound, params)
            .is_some_and(|s| measure::stored::<DetectedCalls>(&sound, &s, span).is_some())
    })
}

/// The calls of searches of `parts`, in time order. A call across the edge of
/// two parts was found in both: it is taken from the one it starts in.
pub fn joined<'a>(
    parts: impl IntoIterator<Item = (Span, &'a [DetectedCall])>,
) -> Vec<DetectedCall> {
    let parts: Vec<_> = parts.into_iter().collect();
    let mut out: Vec<DetectedCall> = Vec::new();
    for (i, (_, calls)) in parts.iter().enumerate() {
        out.extend(
            calls
                .iter()
                .filter(|c| {
                    let at = c.event.start_sample;
                    let mut others = parts.iter().enumerate().filter(|(j, _)| *j != i);
                    !others.any(|(_, ((a, b), _))| (*a..*b).contains(&at))
                })
                .cloned(),
        );
    }
    out.sort_erased_by_key(|c| c.event.start_sample);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::{CallEvent, CallKind};

    const RATE: u64 = 250_000;

    fn call(at_ms: u64) -> DetectedCall {
        let start = at_ms * RATE / 1000;
        let end = start + RATE / 100;
        DetectedCall {
            event: CallEvent {
                start_sample: start,
                end_sample: end,
                peak_freq_hz: 45_000.0,
                peak_db_above_floor: 30.0,
                audible_db_above_floor: 0.0,
                min_freq_hz: 40_000.0,
                max_freq_hz: 50_000.0,
            },
            start_s: start as f64 / RATE as f64,
            end_s: end as f64 / RATE as f64,
            kind: CallKind::Bat,
            contour: Vec::new(),
            steady_s: 0.0,
            gaps: Vec::new(),
            quiet: false,
        }
    }

    #[test]
    fn a_cutoff_lowers_the_top_of_the_band_only() {
        let own = CallScanParams {
            band_hi_hz: Some(60_000.0),
            ..Default::default()
        };
        assert_eq!(under(&own, None).params(), &own);
        assert_eq!(under(&own, Some(90e3)).params().band_hi_hz, Some(60e3));
        assert_eq!(under(&own, Some(19e3)).params().band_hi_hz, Some(19e3));
        let start = CallScanParams::default();
        assert_eq!(under(&start, Some(19e3)).params().band_hi_hz, Some(19e3));
    }

    /// The call from 1.995 to 2.005 s is in both parts.
    #[test]
    fn a_call_across_two_parts_is_there_once() {
        let first = [call(1500), call(1995)];
        let second = [call(1995), call(2500)];
        let parts = [
            ((2 * RATE, 3 * RATE), &second[..]),
            ((RATE, 2 * RATE), &first[..]),
        ];
        let starts: Vec<f64> = joined(parts).iter().map(|c| c.start_s).collect();
        assert_eq!(starts, [1.5, 1.995, 2.5]);
        // Alone, the second part keeps it.
        let starts: Vec<f64> = joined(parts.into_iter().take(1))
            .iter()
            .map(|c| c.start_s)
            .collect();
        assert_eq!(starts, [1.995, 2.5]);
    }
}
