//! Which part of the sound the sidebar's tabs are about.
//!
//! There is one choice for all tabs ([`RegionState`]), made in the bar at the
//! top of the sidebar (`components::part_bar`). [`find`] is the only place
//! that turns it into samples: a [`Part`]. Each tab says in [`tabs`] which
//! parts it can use and which one it shows by itself.
//!
//! Results for a part are in `crate::measure`.

pub mod pulses;
pub mod sound;
pub mod step;
pub mod tabs;
pub mod text;

use crate::audio::source::ChannelView;
use crate::dsp::pulse_find::PulseBand;
use crate::off;
use crate::pip::focus::{view_scales, SoundId};

use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState, Selection};
use leptos::prelude::*;
use reactive_stores::Store;
pub use sound::Sound;
pub use step::Dir;
pub use tabs::{Auto, Channels, Needs};

/// What the user can choose in the bar's menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Pick {
    /// What the tab shows by itself ([`Auto`]).
    #[default]
    Auto,
    WholeFile,
    /// What the main view shows.
    InView,
    Selection,
    /// The selected annotations.
    Annotation,
    /// The pulse at the play position, or the one that was clicked.
    Pulse,
    /// The same for the calls in the Call detection tab.
    Call,
    /// The last moment before the play position.
    PlayPosition,
}

impl Pick {
    /// Menu order.
    pub const ALL: [Pick; 8] = [
        Self::Auto,
        Self::WholeFile,
        Self::InView,
        Self::Selection,
        Self::Annotation,
        Self::Pulse,
        Self::Call,
        Self::PlayPosition,
    ];

    /// What it stands for. `None` for Auto.
    pub fn kind(self) -> Option<Kind> {
        Some(match self {
            Self::Auto => return None,
            Self::WholeFile => Kind::WholeFile,
            Self::InView => Kind::InView,
            Self::Selection => Kind::Selection,
            Self::Annotation => Kind::Annotation,
            Self::Pulse => Kind::Pulse,
            Self::Call => Kind::Call,
            Self::PlayPosition => Kind::PlayPosition,
        })
    }
}

/// What a part is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    WholeFile,
    InView,
    Selection,
    Annotation,
    Pulse,
    Call,
    PlayPosition,
    /// The newest sound while the microphone is on. It cannot be chosen: it
    /// is used by itself.
    Microphone,
}

impl Kind {
    /// One of several in the recording, with a next and a previous one.
    pub fn is_item(self) -> bool {
        matches!(self, Self::Annotation | Self::Pulse | Self::Call)
    }

    /// It moves on with the sound, several times a second. Results for it are
    /// not kept.
    pub fn is_moment(self) -> bool {
        matches!(self, Self::PlayPosition | Self::Microphone)
    }
}

/// A part of a sound: samples `start..end`.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub kind: Kind,
    pub sound: Sound,
    pub start: u64,
    pub end: u64,
    /// The frequencies it is limited to, Hz: those of a selection, an
    /// annotation, a pulse or a call.
    pub band: Option<(f64, f64)>,
}

impl Part {
    /// Start and end in seconds.
    pub fn secs(&self) -> (f64, f64) {
        let rate = self.sound.rate();
        (self.start as f64 / rate, self.end as f64 / rate)
    }

    pub fn len_secs(&self) -> f64 {
        self.len() as f64 / self.sound.rate()
    }

    /// Samples.
    pub fn len(&self) -> u64 {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }

    pub fn is_whole(&self) -> bool {
        self.start == 0 && self.end >= self.sound.total
    }

    /// The first `samples` samples of it, or all.
    pub fn first(&self, samples: u64) -> Self {
        Self {
            end: self.end.min(self.start + samples),
            ..self.clone()
        }
    }

    /// As a selection in the main view.
    pub fn selection(&self) -> Selection {
        let (time_start, time_end) = self.secs();
        Selection {
            time_start,
            time_end,
            freq_low: self.band.map(|b| b.0),
            freq_high: self.band.map(|b| b.1),
        }
    }

    fn new(kind: Kind, sound: Sound, (from, to): (f64, f64), band: Option<(f64, f64)>) -> Self {
        let (start, end) = (sound.sample(from), sound.sample(to));
        Self {
            kind,
            sound,
            start,
            end: end.max(start),
            band,
        }
    }

    fn of_item(kind: Kind, sound: Sound, item: &Item) -> Self {
        Self::new(kind, sound, (item.start_s, item.end_s), item.band)
    }

    pub fn whole(sound: Sound) -> Self {
        Self {
            kind: Kind::WholeFile,
            start: 0,
            end: sound.total,
            band: None,
            sound,
        }
    }
}

/// One annotation, pulse or call. Seconds from the recording's first sample.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub start_s: f64,
    pub end_s: f64,
    pub band: Option<(f64, f64)>,
}

/// A part kept with the bar's Lock button.
#[derive(Clone, Debug, PartialEq)]
pub struct Locked {
    sound: SoundId,
    kind: Kind,
    start: u64,
    end: u64,
    band: Option<(f64, f64)>,
}

/// A pulse, and the recording it is in.
#[derive(Clone, Debug, PartialEq)]
pub struct PulseAt {
    pub sound: SoundId,
    pub item: Item,
}

/// The recording has no pulse `dir` of the one that starts at sample `start`,
/// in these channels and this band.
#[derive(Clone, Debug, PartialEq)]
pub struct NoMore {
    sound: SoundId,
    start: u64,
    dir: Dir,
    band: PulseBand,
}

/// Why there is no part to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NoRecording,
    Timeline,
    /// The microphone is on, and the tab works with recordings only.
    MicOn,
    BeingSaved,
    /// The live entry is open, and nothing has been recorded into it.
    NothingRecorded,
    LookingForPulse,
    NoPulse,
    /// The in-built call detection has not run on this recording.
    NotSearched,
    /// It has found nothing.
    NoCall,
    /// A zero-crossing file, which has the times of dots and no waveform.
    ZeroCrossing,
}

impl Why {
    /// There is a recording, but nothing of the kind chosen in it.
    pub fn is_no_item(self) -> bool {
        matches!(
            self,
            Self::LookingForPulse | Self::NoPulse | Self::NotSearched | Self::NoCall
        )
    }
}

/// The state of the search for a pulse ([`pulses`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PulseSearch {
    #[default]
    Idle,
    Looking,
    NoneFound,
}

/// What the measurement in the open tab is doing, for the bar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Work {
    /// Nothing to measure, or the tab measures nothing itself.
    #[default]
    None,
    /// Measured so far, in samples from the part's start.
    Measuring(u64),
    /// Stopped after a minute of work. Goes on when the user asks for it.
    Paused(u64),
    Done,
    /// The recording could not be read.
    Failed,
}

impl Work {
    /// For a tab with two measurements of the same part: as much as both have
    /// done.
    pub fn and(self, other: Self) -> Self {
        let samples = |w| match w {
            Self::Measuring(n) | Self::Paused(n) => n,
            _ => u64::MAX,
        };
        let both = samples(self).min(samples(other));
        match (self, other) {
            (Self::Failed, _) | (_, Self::Failed) => Self::Failed,
            (Self::Paused(_), _) | (_, Self::Paused(_)) => Self::Paused(both),
            (Self::Measuring(_), _) | (_, Self::Measuring(_)) => Self::Measuring(both),
            (Self::None, w) | (w, Self::None) => w,
            (Self::Done, Self::Done) => Self::Done,
        }
    }
}

/// The part all tabs are about, and what the bar shows of the open tab's
/// measurement. Not kept between sessions.
#[derive(Clone, Debug, Default, Store)]
pub struct RegionState {
    pub pick: Pick,
    /// The channels the sidebar measures. `None`: those of the Ch menu.
    pub channels: Option<ChannelView>,
    pub locked: Option<Locked>,
    /// The pulse shown last, or stepped to.
    pub pulse: Option<PulseAt>,
    pub pulse_search: PulseSearch,
    /// The next or previous pulse is being looked for.
    pub stepping: Option<Dir>,
    /// There is no pulse on this side of this one.
    pub no_more: Option<NoMore>,
    /// The play position while a recording plays, seconds. It changes as often
    /// as the open tab needs ([`Needs::moment_every_ms`]); `playhead_time`
    /// changes with each frame.
    pub moment_s: Option<f64>,
    /// Counts the microphone's moments, in the same way.
    pub live_tick: u32,
    pub work: Work,
    /// Goes up when the user asks a paused measurement to go on.
    pub go_on: u32,
}

/// A part, and how it was chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub part: Part,
    /// The tab chose it, not the user.
    pub auto: bool,
    pub locked: bool,
}

/// The part a tab with `needs` shows now. Tracked.
pub fn find(state: AppState, needs: &Needs) -> Result<Found, Why> {
    if state.timeline.active().with(Option::is_some) {
        return Err(Why::Timeline);
    }
    if state.live_view_shown_tracked() && state.sound_in() {
        if !needs.microphone {
            return Err(Why::MicOn);
        }
        state.region.live_tick().track();
        let sound = Sound::live(state).ok_or(Why::NoRecording)?;
        let end = sound.total;
        return Ok(Found {
            part: Part {
                kind: Kind::Microphone,
                start: end.saturating_sub(needs.moment(sound.key.rate)),
                end,
                band: None,
                sound,
            },
            auto: true,
            locked: false,
        });
    }
    if off::nothing_recorded(state) {
        return Err(Why::NothingRecorded);
    }
    if off::sound_is_partial(state) {
        return Err(Why::BeingSaved);
    }
    let sound = Sound::open(state, needs.view(state)).ok_or(Why::NoRecording)?;
    if is_zero_crossing(state) {
        return Err(Why::ZeroCrossing);
    }

    let locked = state.region.locked().get();
    if let Some(l) = locked.filter(|l| needs.takes(l.kind) && l.sound.same_recording(&sound.id())) {
        return Ok(Found {
            part: Part {
                kind: l.kind,
                sound,
                start: l.start,
                end: l.end,
                band: l.band,
            },
            auto: false,
            locked: true,
        });
    }

    let chosen = state.region.pick().get().kind().filter(|&k| needs.takes(k));
    if let Some(kind) = chosen {
        match of_kind(state, needs, &sound, kind) {
            Ok(Some(part)) => {
                return Ok(Found {
                    part,
                    auto: false,
                    locked: false,
                })
            }
            // Nothing is selected: the tab's own choice, until there is.
            Ok(None) => {}
            Err(why) => return Err(why),
        }
    }
    auto(state, needs, &sound).map(|part| Found {
        part,
        auto: true,
        locked: false,
    })
}

/// The open file holds the times of zero crossings. Its waveform is silent.
/// Tracked.
fn is_zero_crossing(state: AppState) -> bool {
    let index = state.library.current_index().get();
    state.library.files().with(|files| {
        index
            .and_then(|i| files.get(i))
            .is_some_and(|f| f.audio.metadata.zc_data.is_some())
    })
}

/// The part the tab chooses.
fn auto(state: AppState, needs: &Needs, sound: &Sound) -> Result<Part, Why> {
    let kinds: &[Kind] = match needs.auto {
        Auto::WholeFile => &[Kind::WholeFile],
        Auto::SelectedElseWhole => &[Kind::Selection, Kind::WholeFile],
        Auto::SelectedElseInView => &[Kind::Selection, Kind::InView],
        Auto::PlayingElseSelectedElseInView if state.playback.is_playing().get() => {
            &[Kind::PlayPosition]
        }
        Auto::PlayingElseSelectedElseInView => &[Kind::Selection, Kind::InView],
    };
    for &kind in kinds {
        let part = if kind == Kind::Selection {
            selected(state, sound)
        } else {
            of_kind(state, needs, sound, kind)?
        };
        if let Some(part) = part {
            return Ok(part);
        }
    }
    Ok(Part::whole(sound.clone()))
}

/// The selection or the selected annotations: the ones that have the focus,
/// else what is still on the screen (`playback::focused_or_on_screen`).
fn selected(state: AppState, sound: &Sound) -> Option<Part> {
    let (focus, sel) = off::selected(state)?;
    let kind = match focus {
        ActiveFocus::Annotations => Kind::Annotation,
        _ => Kind::Selection,
    };
    of_selection(kind, sound, &sel)
}

fn of_selection(kind: Kind, sound: &Sound, sel: &Selection) -> Option<Part> {
    let band = sel.freq_low.zip(sel.freq_high).filter(|(lo, hi)| lo < hi);
    let part = Part::new(kind, sound.clone(), (sel.time_start, sel.time_end), band);
    (!part.is_empty()).then_some(part)
}

/// From the start to the end of the annotations selected. `None` also when
/// they are only groups, markers or measurements. Tracked.
pub fn annotated_selection(state: AppState) -> Option<Selection> {
    state.annotations.selected_ids().track();
    state.annotations.store().track();
    crate::audio::playback::selection_with_focus(&state, ActiveFocus::Annotations)
}

/// The part of this kind, or `None` when nothing is selected.
fn of_kind(state: AppState, needs: &Needs, sound: &Sound, kind: Kind) -> Result<Option<Part>, Why> {
    Ok(match kind {
        Kind::WholeFile => Some(Part::whole(sound.clone())),
        Kind::InView => Some(in_view(state, sound)),
        Kind::Selection => state
            .interaction
            .selection()
            .get()
            .and_then(|sel| of_selection(kind, sound, &sel)),
        Kind::Annotation => {
            annotated_selection(state).and_then(|sel| of_selection(kind, sound, &sel))
        }
        Kind::Pulse => {
            let shown = state.region.pulse().get();
            match shown.filter(|p| p.sound.same_recording(&sound.id())) {
                Some(p) => Some(Part::of_item(kind, sound.clone(), &p.item)),
                None => {
                    return Err(match state.region.pulse_search().get() {
                        PulseSearch::NoneFound => Why::NoPulse,
                        _ => Why::LookingForPulse,
                    })
                }
            }
        }
        Kind::Call => {
            let call = step::call_now(state).ok_or_else(|| match step::searched(state) {
                true => Why::NoCall,
                false => Why::NotSearched,
            })?;
            Some(Part::of_item(kind, sound.clone(), &call))
        }
        Kind::PlayPosition => {
            let end = sound.sample(play_moment(state));
            let len = needs.moment(sound.key.rate);
            // At the recording's start: the first moment, not an empty one.
            let end = end.max(len).min(sound.total);
            Some(Part {
                kind,
                start: end.saturating_sub(len),
                end,
                // Of the call that is selected, say, while it plays.
                band: selected(state, sound).and_then(|p| p.band),
                sound: sound.clone(),
            })
        }
        Kind::Microphone => None,
    })
}

/// The play position in seconds: where the sound is while playing, else the
/// "play here" mark. Tracked: see [`RegionState::moment_s`].
pub(crate) fn play_moment(state: AppState) -> f64 {
    if let Some(t) = state.region.moment_s().get() {
        return t;
    }
    let shown = view_scales(state).map_or(0.0, |(time_res, _)| {
        crate::viewport::visible_time(
            state.viewmode.spectrogram_canvas_width().get(),
            state.view.zoom_level().get(),
            time_res,
        )
    });
    state.play_mark_time(state.view.scroll_offset().get(), shown)
}

/// What the main view shows of `sound`. The ends move in steps of 1/32 to
/// 1/16 of the view, so a view that follows playback is not a new part with
/// each frame.
fn in_view(state: AppState, sound: &Sound) -> Part {
    let from = state.view.scroll_offset().get();
    let width = state.viewmode.spectrogram_canvas_width().get();
    let zoom = state.view.zoom_level().get();
    let shown = view_scales(state).map_or(0.0, |(time_res, _)| {
        crate::viewport::visible_time(width, zoom, time_res)
    });
    if shown <= 0.0 {
        return Part {
            kind: Kind::InView,
            ..Part::whole(sound.clone())
        };
    }
    let span = in_steps(from, from + shown);
    Part::new(Kind::InView, sound.clone(), span, None)
}

/// `from` and `to` moved outwards to a step: the largest power of two of a
/// second that goes 32 times into the time between them.
fn in_steps(from: f64, to: f64) -> (f64, f64) {
    let step = ((to - from) / 32.0).log2().floor().exp2();
    ((from / step).floor() * step, (to / step).ceil() * step)
}

/// Where the search for the next or previous pulse begins when none is shown:
/// an empty part at the play position. Tracked.
pub fn before_first_pulse(state: AppState, needs: &Needs) -> Option<Part> {
    let sound = Sound::open(state, needs.view(state))?;
    let start = sound.sample(play_moment(state));
    Some(Part {
        kind: Kind::Pulse,
        start,
        end: start,
        band: None,
        sound,
    })
}

/// The part of the tab with `needs`, while the sidebar is open. Tracked. For
/// a panel's measurement: a closed sidebar measures nothing.
pub fn shown_part(state: AppState, needs: &Needs) -> Option<Part> {
    if state.panels.right_collapsed().get() {
        return None;
    }
    find(state, needs).ok().map(|f| f.part)
}

/// The open tab's needs, while the sidebar is open. Tracked.
pub fn open_tab(state: AppState) -> Option<&'static Needs> {
    if state.panels.right_collapsed().get() {
        return None;
    }
    tabs::needs(state.panels.right_tab().get())
}

/// Choose `pick` for every tab. A locked part is given up.
pub fn choose(state: AppState, pick: Pick) {
    state.region.locked().set(None);
    state.region.pick().set(pick);
}

/// Keep `part` whatever is selected, shown or played, until [`unlock`].
pub fn lock(state: AppState, part: &Part) {
    state.region.locked().set(Some(Locked {
        sound: part.sound.id(),
        kind: part.kind,
        start: part.start,
        end: part.end,
        band: part.band,
    }));
}

/// The locked part, when it is one of the open recording. A lock stays with
/// its own recording while another one is open. Tracked.
fn locked_here(state: AppState) -> Option<Part> {
    let l = state.region.locked().get()?;
    let sound = Sound::open(state, state.viewmode.channel_view().get())?;
    l.sound.same_recording(&sound.id()).then_some(Part {
        kind: l.kind,
        sound,
        start: l.start,
        end: l.end,
        band: l.band,
    })
}

/// No part of the open recording is locked. Tracked.
pub fn is_unlocked(state: AppState) -> bool {
    locked_here(state).is_none()
}

/// The pulse that is locked, of the open recording. Tracked.
pub fn locked_pulse(state: AppState) -> Option<Part> {
    if state.timeline.active().with(Option::is_some) || state.mic_shown() {
        return None;
    }
    locked_here(state).filter(|p| p.kind == Kind::Pulse)
}

pub fn unlock(state: AppState) {
    state.region.locked().set(None);
}

/// `file` is read at another rate now. A part of it that is locked stays: it
/// has the same samples, and `freq` converts its frequencies.
pub fn rate_changed(state: AppState, file: u64, freq: impl Fn(f64) -> f64) {
    let Some(old) = state.region.locked().get_untracked() else {
        return;
    };
    if old.sound.file() != Some(file) {
        return;
    }
    let new = Sound::of_file(state, file, |s| {
        Some(s.shown_view(state.viewmode.channel_view().get_untracked()))
    });
    state.region.locked().set(new.map(|sound| Locked {
        sound: sound.id(),
        band: old.band.map(|(lo, hi)| (freq(lo), freq(hi))),
        ..old
    }));
}

/// Keeps `moment_s` and `live_tick` up to date while a tab is open that
/// shows a part, and looks for the pulse when that is the part shown.
pub fn install(state: AppState) {
    let running = StoredValue::new(0u32);
    Effect::new(move |_| {
        let run = running.with_value(|r| r.wrapping_add(1));
        running.set_value(run);
        let playing = state.playback.is_playing().get();
        let live = state.sound_in();
        if !playing {
            state.region.moment_s().set(None);
        }
        let Some(needs) = open_tab(state).filter(|_| playing || live) else {
            return;
        };
        leptos::task::spawn_local(async move {
            while running.with_value(|r| *r == run) {
                if playing {
                    let t = state.playback.playhead_time().get_untracked();
                    state.region.moment_s().set(Some(t));
                }
                if live {
                    state.region.live_tick().update(|n| *n = n.wrapping_add(1));
                }
                crate::web_util::sleep_ms(needs.moment_every_ms).await;
            }
        });
    });
    pulses::install(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_moves_in_steps() {
        // 2 s in view: steps of 1/16 s.
        assert_eq!(in_steps(1.01, 3.01), (1.0, 3.0625));
        assert_eq!(in_steps(1.03, 3.03), (1.0, 3.0625));
        let (a, b) = in_steps(0.0, 0.01);
        assert!(a == 0.0 && b >= 0.01 && b < 0.0107);
    }

    #[test]
    fn two_measurements_in_one_bar() {
        use Work::*;
        assert_eq!(Done.and(Measuring(5)), Measuring(5));
        assert_eq!(Measuring(9).and(Measuring(5)), Measuring(5));
        assert_eq!(Measuring(3).and(Paused(5)), Paused(3));
        assert_eq!(Done.and(Paused(5)), Paused(5));
        assert_eq!(None.and(Done), Done);
        assert_eq!(Measuring(3).and(None), Measuring(3));
        assert_eq!(Paused(3).and(Failed), Failed);
        assert_eq!(Done.and(Done), Done);
    }

    #[test]
    fn every_pick_but_auto_has_a_kind() {
        let kinds: Vec<_> = Pick::ALL.iter().filter_map(|p| p.kind()).collect();
        assert_eq!(kinds.len(), Pick::ALL.len() - 1);
        assert!(!kinds.contains(&Kind::Microphone));
    }
}
