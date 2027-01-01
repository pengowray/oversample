//! Figures and names for bat calls, clicks and other short sounds: the Calls
//! tab with the in-built method (`components::file_sidebar::call_figures_panel`)
//! and the marks over the spectrogram (`canvas::call_marks`).
//!
//! The calls are those of the in-built call detector, with its settings.
//!
//! Both come from the same pieces of [`CallsOfPart`] (`crate::measure`), so a
//! call has the same figures in the tab and in the picture. The pieces in
//! view are measured while "Call measurements" is on in the Layers menu, also
//! while another tab is shown: see [`CallStrip`].

use crate::canvas::call_marks::Measured;
use crate::canvas::xform_picture::PictureXform;
use crate::dsp::call_shape::groups::steady_hz;
use crate::dsp::call_shape::sequence::counted;
use crate::dsp::call_shape::{CallFigures, CallPiece, CallSettings, CallsOfPart};
use crate::measure::{ahead, Priority, StripWanted};
use crate::pip::focus::{Bands, SoundId};
use crate::region::{pulses, tabs, Sound};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::{open_recording, view_secs};
use leptos::prelude::*;
use std::sync::Arc;

pub mod book;
pub mod compared;
pub mod csv;
mod keep;
pub mod link;
pub mod text;

/// The calls that the tab lists, in time order.
#[derive(Clone, Debug)]
pub struct Listed {
    pub sound: SoundId,
    pub calls: Arc<Vec<CallFigures>>,
}

/// A call starts at most this far from where it was when it was chosen. Its start
/// is measured a little differently in another band.
const SAME_S: f64 = 0.002;

/// The call that starts at `start_s` seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Chosen {
    pub sound: SoundId,
    pub start_s: f64,
    /// Where it is flattest.
    pub hz: f32,
    /// Where the calls start that were open before it, the last one first.
    pub before: Vec<f64>,
}

impl Chosen {
    /// More than the user can remember having opened.
    const MOST_BEFORE: usize = 32;

    /// `call` after the calls that start at `was_open`, the last one first.
    fn new(sound: SoundId, call: &CallFigures, was_open: impl Iterator<Item = f64>) -> Self {
        let mut before: Vec<f64> = Vec::new();
        for t in was_open.filter(|t| *t != call.start_s) {
            if !before.contains(&t) {
                before.push(t);
            }
        }
        before.truncate(Self::MOST_BEFORE);
        Self {
            sound,
            start_s: call.start_s,
            hz: steady_hz(call),
            before,
        }
    }
}

/// The call that the tab shows, for the picture.
#[derive(Clone, Debug)]
pub struct ShownCall {
    pub sound: SoundId,
    pub call: CallFigures,
    /// The typical call of the bat book species it is compared with.
    pub typical: Option<book::Placed>,
    /// Calls of other bats, which are compared with another species.
    pub beside: Vec<ComparedCall>,
}

/// A call with a species' typical call over it.
#[derive(Clone, Debug)]
pub struct ComparedCall {
    pub call: CallFigures,
    pub typical: book::Placed,
}

/// The figure that the pointer is on in the tab, for the picture.
#[derive(Clone, Debug)]
pub struct Pointed {
    pub sound: SoundId,
    pub what: PointedAt,
}

#[derive(Clone, Debug)]
pub enum PointedAt {
    Call(Arc<CallFigures>, Measured),
    /// A row of the medians: the figure on each of these calls.
    Calls {
        calls: Vec<CallFigures>,
        figure: Measured,
        /// For a frequency.
        median_khz: Option<f64>,
        usual_khz: Option<(f64, f64)>,
    },
    /// Intervals and feeding buzzes.
    Times {
        /// From and to in seconds, and the text of each.
        each: Vec<(f64, f64, String)>,
        /// They are drawn under this frequency: the lowest of the calls.
        under_hz: f32,
    },
}

/// The longest view whose calls are measured. In a longer one a call is less
/// than a pixel wide.
const LONGEST_VIEW_S: f64 = 60.0;
/// Sound after the view that is measured too, at least.
const AHEAD_S: f64 = 2.0;

pub type CallPieces = Vec<(oversample_core::measure::Span, Arc<CallPiece>)>;

/// The calls in view. In the context of the main view.
#[derive(Clone, Copy)]
pub struct CallStrip {
    pub pieces: Signal<CallPieces, LocalStorage>,
    /// The marks are on, and the picture is of the recording's own sound.
    pub shows: Memo<bool>,
    /// The figure under the pointer, also while the marks are off.
    pub pointed: Signal<Option<Arc<Pointed>>>,
    pub others: Memo<OtherMarks>,
}

/// The open recording with the channels the tab measures. Tracked.
pub fn open_sound(state: AppState) -> Option<Sound> {
    open_recording(state, tabs::bat_calls().view(state))
}

/// What the calls of `sound` are found with: the settings of the call detector
/// and the frequencies on screen. `None` until the cutoff of a lossy file is
/// known, which [`find_settings`] looks for. Tracked.
pub fn settings(state: AppState, sound: &Sound) -> Option<CallSettings> {
    let params = state.call_detection_params();
    let search = crate::call_scan::settings_of(state, sound, &params)?;
    let rate = sound.key.rate;
    let seen = pulses::band_of(state, Bands::tracked(state), rate);
    Some(CallSettings::new(search, seen, rate))
}

/// [`settings`], after looking for the cutoff if it is not known yet. `None`
/// when it is not `wanted` any more or the recording was closed.
pub async fn settings_known(
    state: AppState,
    sound: &Sound,
    wanted: &dyn Fn() -> bool,
) -> Option<CallSettings> {
    let params = untrack(|| state.call_detection_params());
    let asked = || Priority::Asked;
    crate::call_scan::find_cutoff(state, sound, &params, asked, wanted).await?;
    untrack(|| settings(state, sound))
}

/// Looks for the cutoff of a lossy file, so that there are [`settings`].
/// Tracked.
pub fn find_settings(state: AppState, sound: &Sound) {
    if settings(state, sound).is_none() {
        let sound = sound.clone();
        leptos::task::spawn_local(async move {
            settings_known(state, &sound, &|| true).await;
        });
    }
}

/// The marks of sounds that are no bat calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherMarks {
    Hidden,
    /// The user wants them beside the bat calls.
    Grey,
    /// The tab lists them as its calls, because it found no bat call.
    AsCalls,
}

/// Tracked.
pub fn marks_others(state: AppState) -> OtherMarks {
    let instead = state
        .call_figures
        .without_bats()
        .with(|no_bats| no_bats.is_some() && *no_bats == open_sound(state).map(|s| s.id()));
    match (instead, state.call_figures.others().get()) {
        (true, _) => OtherMarks::AsCalls,
        (false, true) => OtherMarks::Grey,
        (false, false) => OtherMarks::Hidden,
    }
}

/// Starts measuring what is in view while the marks are on. Call once.
pub fn install(state: AppState) {
    let sound = Memo::new(move |_| open_sound(state));
    let is_own_sound =
        Memo::new(move |_| sound.with(Option::is_some) && !PictureXform::of_tiles(state).on);
    let shows =
        Memo::new(move |_| state.call_figures.show_on_spectrogram().get() && is_own_sound.get());
    let pointed = Signal::derive(move || {
        let pointed = state.call_figures.pointed().get()?;
        let is_open = sound.with(|s| s.as_ref().is_some_and(|s| s.id() == pointed.sound));
        (is_open && is_own_sound.get()).then_some(pointed)
    });
    let measured = ahead::<CallsOfPart>(state, move || {
        if !shows.get() {
            return None;
        }
        let sound = sound.get()?;
        let (from, to) = view_secs(state)?;
        if to - from > LONGEST_VIEW_S {
            return None;
        }
        let settings = settings(state, &sound)?;
        let view = (sound.sample(from), sound.sample(to));
        let ahead = sound.sample((to - from).max(AHEAD_S));
        Some(StripWanted {
            sound,
            settings,
            view,
            before: 0,
            ahead,
        })
    });
    provide_context(CallStrip {
        pieces: measured.pieces.into(),
        shows,
        pointed,
        others: Memo::new(move |_| marks_others(state)),
    });
    Effect::new(move |_| {
        if let Some(sound) = sound.get().filter(|_| shows.get()) {
            find_settings(state, &sound);
        }
    });
}

/// The tab was opened. The first time in a session, this turns on its marks.
/// Not while a scene is open: the switch is one of the scene's settings.
pub fn tab_opened(state: AppState) {
    let in_scene = state.scenes.open().with_untracked(Option::is_some);
    if !in_scene && !state.call_figures.used().get_untracked() {
        state.call_figures.used().set(true);
        state.call_figures.show_on_spectrogram().set(true);
    }
}

/// The spectrogram was clicked at `t` seconds: the tab shows the call there.
pub fn clicked(state: AppState, t: f64) {
    let Some(list) = state.call_figures.listed().get_untracked() else {
        return;
    };
    // A few pixels beside a short call count too.
    let near = crate::pip::focus::visible_range(state).map_or(0.0, |(a, b)| (b - a) * 0.005);
    let away = |c: &CallFigures| (c.start_s - t).max(t - c.end_s).max(0.0);
    let call = list
        .calls
        .iter()
        .min_by(|a, b| away(a).total_cmp(&away(b)))
        .filter(|c| away(c) <= near);
    if let Some(c) = call {
        choose(state, &list.sound, c);
    }
}

/// Where the areas with a label start, seconds.
pub fn labelled_at(set: &crate::annotations::AnnotationSet) -> Vec<f64> {
    let all = set.annotations.iter();
    all.filter_map(|a| match &a.kind {
        crate::annotations::AnnotationKind::Region(r) => {
            let has_label = r.label.as_ref().is_some_and(|l| !l.is_empty());
            has_label.then_some(r.time_start)
        }
        _ => None,
    })
    .collect()
}

pub fn choose(state: AppState, sound: &SoundId, call: &CallFigures) {
    // The tab also opens calls that nobody pressed.
    let shown = state.call_figures.shown().get_untracked();
    let shown = shown.filter(|s| s.sound == *sound).map(|s| s.call.start_s);
    let last = state.call_figures.chosen().get_untracked();
    let last = last.filter(|c| c.sound == *sound);
    let pressed = last
        .iter()
        .flat_map(|c| [c.start_s].into_iter().chain(c.before.clone()));
    let chosen = Chosen::new(sound.clone(), call, shown.into_iter().chain(pressed));
    state.call_figures.chosen().set(Some(chosen));
}

/// The place in `calls` of the one to show: the chosen one, else the loudest
/// of those that are counted, if there is one of a call that `is_same_bat`.
pub fn index_shown(
    calls: &[CallFigures],
    chosen_start_s: Option<f64>,
    is_same_bat: impl Fn(&CallFigures) -> bool,
) -> Option<usize> {
    let chosen = chosen_start_s.and_then(|t| {
        (0..calls.len())
            .min_by(|&a, &b| {
                let away = |i: usize| (calls[i].start_s - t).abs();
                away(a).total_cmp(&away(b))
            })
            .filter(|&i| (calls[i].start_s - t).abs() < SAME_S)
    });
    chosen.or_else(|| {
        let counted = counted(calls);
        let first = |i: usize| (counted[i], is_same_bat(&calls[i]));
        let level = |i: usize| calls[i].level_db.unwrap_or(f32::MIN);
        (0..calls.len()).max_by(|&a, &b| {
            let by_level = level(a).total_cmp(&level(b));
            first(a).cmp(&first(b)).then(by_level)
        })
    })
}
