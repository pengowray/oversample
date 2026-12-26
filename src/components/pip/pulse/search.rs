//! Which pulse the pulse box shows.
//!
//! In a recording the pulses are the kept ones of the sidebar (`Pulses`), which
//! the box has measured ahead. So the next pulse is known before the play
//! position reaches it, and its picture can be made ([`Search::next`]). Where
//! they are not measured yet, and in live sound, the box looks for pulses in
//! the stretch round the moment itself.

use super::super::near::{recording, Near, IN_VIEW_S};
use crate::dsp::pulse_find::{Pulse, PulseBand, PulseColumns, Pulses};
use crate::format_time::format_time_display;
use crate::pip::focus::{visible_range, Bands, Focus, Opened, SoundId, Why};
use crate::pip::scale::{Scale, Steady, FEW};
use crate::region::pulses::{band_of, sample};
use crate::region::{Part, Sound};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::measure::Span;
use std::sync::Arc;

/// While sound goes on, a picture stays at least this long: calls in a
/// feeding buzz come up to 200 a second.
const SHOW_MS: f64 = 300.0;
/// While sound goes on, the stretch is searched this often.
const SEARCH_MS: f64 = 110.0;
/// How far past the play position a recording is read, so a pulse is shown
/// whole when the play position reaches it.
const AHEAD_S: f64 = 0.12;
/// A live pulse is shown once there is sound for the rest of the picture, but
/// at least and at most this long after its end.
const LIVE_AFTER_S: f64 = 0.02;
const LIVE_AFTER_MOST_S: f64 = 0.12;
/// Times closer than this are of the same pulse, seconds.
const SAME_S: f64 = 0.004;
/// Longest part of a sound that is drawn: its last 2 s.
const LONGEST_S: f64 = 2.0;
/// The scale is chosen again when the band searched has been another one for
/// this long.
const BAND_SETTLE_MS: f64 = 400.0;
/// A pulse that begins this long after the present picture can go is waited
/// for, instead of showing one that was heard before.
const SOON_MS: f64 = 150.0;
/// How far after the play position the pulses are known, in seconds of the
/// recording.
const COMING_S: f64 = 2.0;

/// The part of a recording to measure ahead for `focus`.
pub(super) fn near(state: AppState, focus: &Focus) -> Option<Near> {
    let stretch = stretch_s(focus.key.rate);
    let needs = match focus.why {
        Why::Playing => (stretch, COMING_S),
        _ => (stretch / 2.0, stretch / 2.0),
    };
    Near::of(state, focus, needs)
}

/// The stretch searched for pulses, seconds: at high rates 0.8 s, which holds
/// several bat calls; else 2 s, for a bird's syllables.
fn stretch_s(rate: u32) -> f64 {
    if rate > 96_000 {
        0.8
    } else {
        LONGEST_S
    }
}

/// Seconds of sound kept each side of a pulse: enough to fill the picture,
/// also when a long typical call on the pulse makes it wider.
fn room_s(scale: Scale) -> f64 {
    scale.span_s.max(0.06)
}

/// The pulse shown, with the samples round it.
pub(in crate::components::pip) struct Shot {
    pub(super) sound: SoundId,
    pub(super) pulse: Pulse,
    pub(super) view_offset_s: f64,
    /// Where `samples` start, seconds.
    pub(super) from_s: f64,
    pub(super) samples: Arc<Vec<f32>>,
    pub(super) scale: Scale,
}

impl Shot {
    /// A pulse of the sound that `focus` is in.
    async fn read(state: AppState, focus: &Focus, pulse: Pulse, scale: Scale) -> Option<Self> {
        let sound = match focus.recording() {
            Some(sound) => sound,
            None => Sound::live(state).filter(|s| s.id() == focus.sound())?,
        };
        let shot = Self::of(state, &sound, pulse, scale).await?;
        Some(Self {
            view_offset_s: focus.view_offset_s,
            ..shot
        })
    }

    /// The recording the pulse is in, while it is open.
    pub(super) fn recording(&self, state: AppState) -> Option<Sound> {
        Sound::of_file(state, self.sound.file()?, |_| Some(self.sound.view()))
            .filter(|s| s.id() == self.sound)
    }

    /// The pulse `pulse` of `sound`. `None` when the sound cannot be read.
    pub(super) async fn of(
        state: AppState,
        sound: &Sound,
        pulse: Pulse,
        scale: Scale,
    ) -> Option<Self> {
        let room = room_s(scale);
        // The live buffer drops its oldest sound.
        let first = match sound.source {
            Some(_) => 0,
            None => crate::audio::mic_backend::live_ring_base(),
        };
        let from = sound.sample(pulse.start_s - room).max(first);
        let to = sound.sample(pulse.end_s + room);
        let read = sound.read(state, &[sound.key.view], from, to).await?;
        Some(Self {
            sound: sound.id(),
            pulse,
            view_offset_s: 0.0,
            from_s: from as f64 / sound.rate(),
            samples: Arc::new(read.into_iter().next()?),
            scale,
        })
    }

    /// The same pulse with another scale. When its start is no longer in the
    /// live buffer, the picture has only the samples read before.
    async fn at_scale(&self, state: AppState, scale: Scale) -> Self {
        let sound = match self.sound.file() {
            Some(_) => self.recording(state),
            None => Sound::live(state).filter(|s| s.id() == self.sound),
        };
        let again = match sound {
            Some(sound) => Self::of(state, &sound, self.pulse, scale).await,
            None => None,
        };
        let (from_s, samples) = again
            .filter(|a| a.from_s <= self.pulse.start_s)
            .map_or_else(
                || (self.from_s, self.samples.clone()),
                |a| (a.from_s, a.samples),
            );
        Self {
            sound: self.sound.clone(),
            pulse: self.pulse,
            view_offset_s: self.view_offset_s,
            from_s,
            samples,
            scale,
        }
    }

    pub(super) fn shows(&self, part: &Part) -> bool {
        let (start, end) = part.secs();
        self.sound == part.sound.id()
            && (self.pulse.start_s - start).abs() < SAME_S
            && (self.pulse.end_s - end).abs() < SAME_S
    }

    /// `new` goes on after the end this picture was made with.
    fn grew(&self, new: &Pulse) -> bool {
        self.pulse.unfinished && new.end_s > self.pulse.end_s + SAME_S
    }

    /// `new` has more of the pulse in this one, which had not ended.
    pub(super) fn goes_on_in(&self, new: &Self) -> bool {
        self.sound == new.sound
            && self.scale == new.scale
            && self.grew(&new.pulse)
            && self.pulse.end_s > new.pulse.start_s
    }

    /// `new` is the pulse shown, found again. Its ends are then a little
    /// different: the noise floor is that of the stretch searched.
    fn is_again(&self, new: &Pulse) -> bool {
        let old = &self.pulse;
        let both = old.end_s.min(new.end_s) - old.start_s.max(new.start_s);
        let either = old.end_s.max(new.end_s) - old.start_s.min(new.start_s);
        both >= 0.6 * either || either - both < SAME_S
    }

    /// `new` is whole in the picture.
    fn has(&self, new: &Pulse) -> bool {
        let left = self.scale.left_s(self.pulse.start_s, self.pulse.end_s);
        let read_to = self.from_s + self.samples.len() as f64 / f64::from(self.sound.rate());
        new.start_s >= left && new.end_s <= (left + self.scale.span_s).min(read_to)
    }

    /// When the pulse starts, in the main view's time.
    pub(in crate::components::pip) fn when(&self) -> String {
        format_time_display(self.pulse.start_s + self.view_offset_s, 2)
    }
}

/// What a search gave.
pub(in crate::components::pip) enum Found {
    Pulse(Shot),
    /// No pulse, or the one already shown.
    Nothing,
    /// Not searched now.
    NotYet,
}

/// The search's memory between steps.
pub(in crate::components::pip) struct Search {
    columns: Option<(SoundId, PulseColumns)>,
    /// The last search's moment and band, to skip searching again while
    /// paused.
    last: Option<(SoundId, f64, PulseBand)>,
    searched_ms: f64,
    shown_ms: f64,
    scale: Option<Chosen>,
    /// The band now, and since when.
    band: Option<(PulseBand, f64)>,
    /// The seconds across the picture that the user has chosen.
    pub(super) zoom: Option<f64>,
    /// The pulse of a playing recording to show next.
    next: Option<Pulse>,
    /// How fast the play position moves.
    speed: Speed,
    /// Wait until the pulses are measured: for a video, which has to be the
    /// same each time.
    waits: bool,
}

/// The play position's speed, from its places at different times.
struct Speed {
    /// Where it was, in seconds, and when, in ms.
    from: Option<(f64, f64)>,
    last_s: f64,
    /// Seconds of the recording for each ms.
    per_ms: f64,
}

impl Speed {
    /// The play position is at `at_s` now. Gives whether it has jumped there.
    fn moved(&mut self, at_s: f64, now: f64) -> bool {
        let jumped = !(0.0..0.5).contains(&(at_s - self.last_s));
        self.last_s = at_s;
        match self.from.filter(|_| !jumped) {
            Some((from_s, since)) if now - since >= 100.0 => {
                self.per_ms = (at_s - from_s) / (now - since);
                // From here again, so that a new speed is noticed.
                if now - since >= 500.0 {
                    self.from = Some((at_s, now));
                }
            }
            Some(_) => {}
            None => self.from = Some((at_s, now)),
        }
        jumped
    }
}

/// The seconds across the picture that the user has chosen for what is open.
/// Tracked.
pub(super) fn zoom_now(state: AppState) -> Option<f64> {
    let open = Opened::now(state);
    state
        .viewmode
        .pip_pulse_zoom()
        .with(|z| z.as_ref().filter(|(at, _)| *at == open).map(|z| z.1))
}

/// The scale of a recording or a live session, chosen from its pulses in
/// `band`.
struct Chosen {
    sound: SoundId,
    band: PulseBand,
    steady: Steady,
}

/// The highest frequency there can be, Hz.
pub(super) fn top_hz(rate: u32) -> f64 {
    f64::from(rate) / 2.0
}

impl Default for Search {
    fn default() -> Self {
        Self {
            columns: None,
            last: None,
            searched_ms: f64::NEG_INFINITY,
            shown_ms: f64::NEG_INFINITY,
            scale: None,
            band: None,
            zoom: None,
            next: None,
            speed: Speed {
                from: None,
                last_s: f64::NEG_INFINITY,
                per_ms: 0.001,
            },
            waits: false,
        }
    }
}

impl Search {
    /// For a video, with the user's zoom. Not tracked.
    pub(in crate::components::pip) fn on(state: AppState) -> Self {
        Self {
            zoom: untrack(|| zoom_now(state)),
            waits: true,
            ..Self::default()
        }
    }

    /// `auto` with the user's zoom.
    fn zoomed(&self, auto: Scale) -> Scale {
        self.zoom.map_or(auto, |span_s| auto.at_span(span_s))
    }

    /// `shot` with the zoom now. `None` when it has that already.
    pub(super) async fn with_zoom(&self, state: AppState, shot: &Shot) -> Option<Shot> {
        let now = shot.scale.by_user.then_some(shot.scale.span_s);
        if now == self.zoom {
            return None;
        }
        let chosen = self.scale.as_ref().filter(|c| c.sound == shot.sound)?;
        let scale = self.zoomed(chosen.steady.scale());
        Some(shot.at_scale(state, scale).await)
    }

    /// The pulse of a playing recording that is shown next, for its picture.
    pub(super) fn next(&self) -> Option<Pulse> {
        self.next
    }

    /// The scale of `sound` now, with the user's zoom.
    pub(super) fn scale_now(&self, sound: &SoundId) -> Option<Scale> {
        let chosen = self.scale.as_ref().filter(|c| c.sound == *sound)?;
        Some(self.zoomed(chosen.steady.scale()))
    }

    /// The kept pulses of `sound` that overlap `from` to `to` seconds. `None`
    /// while some of that part is not measured.
    async fn kept(
        &self,
        state: AppState,
        sound: &Sound,
        band: &PulseBand,
        (from, to): (f64, f64),
    ) -> Option<Vec<Pulse>> {
        let span = (sound.sample(from), sound.sample(to));
        let pieces = if self.waits {
            let wanted = || !state.export.cancel().get_untracked();
            crate::measure::pieces::<Pulses>(state, sound, band, span, &wanted, &|_| ()).await?
        } else {
            crate::measure::stored::<Pulses>(sound, band, span)?
        };
        Some(within(&pieces, (from, to)))
    }

    /// Chooses [`Search::next`] from `pulses` while a recording plays at `at_s`:
    /// the first one that begins after the picture shown has been there for
    /// [`SHOW_MS`], so that it is shown when it is heard. If none begins soon
    /// after that, the newest one that has begun by then. It stays the next one
    /// until it is shown or the play position jumps, so that its picture is the
    /// one that was made.
    fn plan(&mut self, pulses: &[Pulse], at_s: f64, now: f64, old: Option<&Shot>) {
        if self.speed.moved(at_s, now) {
            self.next = None;
        }
        let show_s = SHOW_MS * self.speed.per_ms;
        let on_time = |n: &Pulse| {
            (n.start_s - COMING_S..n.start_s + show_s).contains(&at_s) && pulses.contains(n)
        };
        if self.next.as_ref().is_some_and(on_time) {
            return;
        }
        let left_ms = (self.shown_ms + SHOW_MS - now).max(0.0);
        let then = at_s + left_ms * self.speed.per_ms;
        let is_new = |p: &&Pulse| {
            old.is_none_or(|o| {
                let before = p.start_s < o.pulse.start_s && o.pulse.start_s <= at_s;
                !before && !o.is_again(p) && !o.has(p)
            })
        };
        let coming = pulses.iter().find(|p| p.start_s > then && is_new(p));
        let begun = pulses.iter().rev().find(|p| p.start_s <= then);
        self.next = coming
            .filter(|p| p.start_s <= then + SOON_MS * self.speed.per_ms)
            .or(begun.filter(is_new))
            .or(coming)
            .copied();
    }

    /// Looks for the pulse at `focus`. `now` is the time in ms since any
    /// fixed moment: a video export counts from the video's first frame.
    pub(in crate::components::pip) async fn step(
        &mut self,
        state: AppState,
        focus: &Focus,
        bands: Bands,
        now: f64,
        old: Option<Arc<Shot>>,
    ) -> Found {
        let going = matches!(focus.why, Why::Playing | Why::Live);
        let (sound, rate) = (focus.sound(), focus.key.rate);
        let band = untrack(|| band_of(state, bands, rate));
        let stretch = stretch_s(rate);
        let of_file = recording(state, focus);
        // The pulses of a playing recording, when they are measured.
        let mut planned = None;
        if focus.why == Why::Playing {
            if let Some(of_file) = &of_file {
                let range = (focus.at_s - stretch, focus.at_s + COMING_S);
                if let Some(pulses) = self.kept(state, of_file, &band, range).await {
                    self.plan(&pulses, focus.at_s, now, old.as_deref());
                    planned = Some(pulses);
                }
            }
        }
        if planned.is_none() {
            self.next = None;
        }
        let wait = if going && planned.is_none() {
            SEARCH_MS
        } else {
            0.0
        };
        if now - self.searched_ms < wait || (going && now - self.shown_ms < SHOW_MS) {
            return Found::NotYet;
        }
        if let Some((old, scale)) = old
            .as_ref()
            .zip(self.rescaled(state, focus, band, now).await)
        {
            let again = Shot::read(state, focus, old.pulse, scale).await;
            return again.map_or(Found::NotYet, Found::Pulse);
        }
        if focus.why == Why::Rest {
            // The pulse shown stays while it is in view.
            let seen = visible_range(state)
                .zip(old.as_ref())
                .is_some_and(|((a, b), o)| {
                    let at = o.pulse.start_s + o.view_offset_s;
                    (a..=b).contains(&at)
                });
            if seen {
                return Found::NotYet;
            }
        }
        let now_at = Some((sound.clone(), focus.at_s, band));
        if !going && self.last == now_at {
            return Found::NotYet;
        }
        let (mut pulse, pulses) = if let Some(pulses) = planned {
            match self.next.filter(|p| p.start_s <= focus.at_s) {
                Some(next) => (next, pulses),
                None => return Found::Nothing,
            }
        } else {
            self.searched_ms = now;
            let (from, to) = match focus.why {
                Why::Live => (focus.at_s - stretch, focus.at_s),
                Why::Playing => (focus.at_s - stretch, focus.at_s + AHEAD_S),
                // In steps of an eighth, so a pointer that moves a little has
                // the same stretch.
                Why::Pointer | Why::Rest => {
                    let step = stretch / 8.0;
                    let mid = (focus.at_s / step).round() * step;
                    (mid - stretch / 2.0, mid + stretch / 2.0)
                }
            };
            let kept = match of_file.as_ref().filter(|_| !going) {
                Some(of_file) => self.kept(state, of_file, &band, (from, to)).await,
                None => None,
            };
            let pulses = match kept {
                Some(pulses) => pulses,
                None => match self.look(state, focus, &band, (from, to)).await {
                    Some(pulses) => pulses,
                    None => {
                        // The samples may be on their way: not again at once.
                        self.searched_ms = now + 400.0;
                        return Found::NotYet;
                    }
                },
            };
            self.last = now_at;
            let scale = self.scale_now(&sound);
            // Live, the sound after the pulse has to come first.
            let after = |p: &Pulse| {
                let right =
                    scale.map_or(0.0, |s| s.left_s(p.start_s, p.end_s) + s.span_s - p.end_s);
                right.clamp(LIVE_AFTER_S, LIVE_AFTER_MOST_S)
            };
            let Some(mut pulse) = choose(&pulses, focus, after) else {
                return Found::Nothing;
            };
            if let Some(old) = &old {
                if old.grew(&pulse) && old.pulse.end_s > pulse.start_s {
                    pulse.start_s = old.pulse.start_s;
                } else if old.is_again(&pulse) || (going && old.has(&pulse)) {
                    return Found::Nothing;
                } else if going
                    && pulse.start_s < old.pulse.start_s
                    && old.pulse.start_s <= focus.at_s
                {
                    // The newest pulse was not found this time.
                    return Found::Nothing;
                }
            }
            (pulse, pulses)
        };
        pulse.start_s = pulse.start_s.max(pulse.end_s - LONGEST_S);
        let Some(scale) = self
            .scale_for(
                state,
                sound,
                focus.recording().as_ref(),
                band,
                &pulse,
                &pulses,
            )
            .await
        else {
            return Found::NotYet;
        };
        let Some(shot) = Shot::read(state, focus, pulse, scale).await else {
            return Found::NotYet;
        };
        self.shown_ms = now;
        self.next = None;
        Found::Pulse(shot)
    }

    /// The pulses from `from` to `to` seconds, found now. `None` when the sound
    /// cannot be read.
    async fn look(
        &mut self,
        state: AppState,
        focus: &Focus,
        band: &PulseBand,
        (from, to): (f64, f64),
    ) -> Option<Vec<Pulse>> {
        let (sound, rate) = (focus.sound(), focus.key.rate);
        let (from, to) = (focus.sample(from), focus.sample(to));
        if self.columns.as_ref().is_none_or(|(s, _)| *s != sound) {
            self.columns = Some((sound, PulseColumns::new(rate)));
        }
        let (_, columns) = self.columns.as_mut()?;
        if let Some((start, len)) = columns.move_to(from, to) {
            let Some(samples) = focus.read(state, start, len).await else {
                self.columns = None;
                return None;
            };
            columns.add(start, &samples);
        }
        Some(columns.find((band.lo_hz, band.hi_hz)))
    }

    /// The locked pulse `part`.
    pub(super) async fn locked(&mut self, state: AppState, part: &Part) -> Option<Shot> {
        let (start_s, end_s) = part.secs();
        let (sound, rate) = (part.sound.id(), part.sound.key.rate);
        let (lo, hi) = part.band.unwrap_or((0.0, top_hz(rate)));
        let pulse = Pulse {
            start_s,
            end_s,
            lo_hz: lo as f32,
            hi_hz: hi as f32,
            // The picture is measured again: these are not used.
            peak_hz: 0.0,
            peak_db: 0.0,
            unfinished: false,
        };
        let band = untrack(|| band_of(state, Bands::now(state), rate));
        let scale = self
            .scale_for(state, sound, Some(&part.sound), band, &pulse, &[pulse])
            .await?;
        Shot::of(state, &part.sound, pulse, scale).await
    }

    /// The scale for `pulse`: that of the recording it is in, or else the one
    /// that suits the pulses found with it, `near`.
    async fn scale_for(
        &mut self,
        state: AppState,
        sound: SoundId,
        recording: Option<&Sound>,
        band: PulseBand,
        pulse: &Pulse,
        near: &[Pulse],
    ) -> Option<Scale> {
        if self.scale.as_ref().is_none_or(|c| c.sound != sound) {
            let mut seen = match recording {
                Some(sound) => sample(state, sound, &band).await,
                None => Vec::new(),
            };
            // Too few in the look through the recording.
            if seen.len() < FEW {
                seen.extend_from_slice(near);
            }
            let steady = Steady::new(&seen, top_hz(sound.rate()))?;
            self.scale = Some(Chosen {
                sound,
                band,
                steady,
            });
        }
        let auto = self.scale.as_mut()?.steady.next(pulse);
        Some(self.zoomed(auto))
    }

    /// The recording's new scale after the band searched has changed: other
    /// sounds are shown now. `None` when it is the same.
    async fn rescaled(
        &mut self,
        state: AppState,
        focus: &Focus,
        band: PulseBand,
        now: f64,
    ) -> Option<Scale> {
        if self.band.is_none_or(|(b, _)| b != band) {
            self.band = Some((band, now));
        }
        let (_, since) = self.band?;
        let sound = focus.sound();
        let chosen = self.scale.as_mut().filter(|c| c.sound == sound)?;
        // Not at each step of a drag that moves the band.
        if chosen.band == band || now - since < BAND_SETTLE_MS {
            return None;
        }
        chosen.band = band;
        let seen = sample(state, &focus.recording()?, &band).await;
        let steady = Steady::new(&seen, top_hz(sound.rate()))?;
        let new = steady.scale();
        let changed = new != chosen.steady.scale();
        chosen.steady = steady;
        changed.then(|| self.zoomed(new))
    }
}

/// The pulses of `pieces` that overlap `from` to `to` seconds.
fn within(pieces: &[(Span, Arc<Vec<Pulse>>)], (from, to): (f64, f64)) -> Vec<Pulse> {
    let all = pieces.iter().flat_map(|(_, p)| p.iter().copied());
    all.filter(|p| p.end_s > from && p.start_s < to).collect()
}

/// The pulses in view of the recording that `focus` is in, those nearest to
/// the moment first, as far as they are measured.
pub(super) fn in_view(state: AppState, focus: &Focus, most: usize) -> Vec<Pulse> {
    let Some((sound, (a, b))) = recording(state, focus).zip(visible_range(state)) else {
        return Vec::new();
    };
    let at = focus.at_s;
    let from = (a - focus.view_offset_s).max(at - IN_VIEW_S);
    let to = (b - focus.view_offset_s).min(at + IN_VIEW_S);
    let band = untrack(|| band_of(state, Bands::now(state), focus.key.rate));
    let span = (sound.sample(from), sound.sample(to));
    let mut pulses = within(
        &crate::measure::there::<Pulses>(&sound, &band, span),
        (from, to),
    );
    let away = |p: &Pulse| (p.start_s - at).abs();
    pulses.sort_by(|p, q| away(p).total_cmp(&away(q)));
    pulses.truncate(most);
    pulses
}

/// The pulse to show: the newest one the play position has reached, the
/// newest one heard with `after` seconds of sound after it, or the one nearest
/// to the pointer.
fn choose(pulses: &[Pulse], focus: &Focus, after: impl Fn(&Pulse) -> f64) -> Option<Pulse> {
    let t = focus.at_s;
    match focus.why {
        Why::Playing => pulses.iter().rev().find(|p| p.start_s <= t),
        Why::Live => pulses.iter().rev().find(|p| {
            if p.unfinished {
                t - p.start_s > 0.15
            } else {
                t - p.end_s >= after(p)
            }
        }),
        Why::Pointer | Why::Rest => {
            let away = |p: &Pulse| (p.start_s - t).max(t - p.end_s).max(0.0);
            pulses.iter().min_by(|a, b| away(a).total_cmp(&away(b)))
        }
    }
    .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::source::ChannelView;
    use crate::pip::focus::SoundKey;

    /// Pulses of 5 ms, one every `each` seconds.
    fn pulses(each: f64) -> Vec<Pulse> {
        (1..100)
            .map(|k| Pulse {
                start_s: f64::from(k) * each,
                end_s: f64::from(k) * each + 0.005,
                lo_hz: 40_000.0,
                hi_hz: 60_000.0,
                peak_hz: 45_000.0,
                peak_db: 30.0,
                unfinished: false,
            })
            .collect()
    }

    fn shot(pulse: Pulse) -> Shot {
        let key = SoundKey {
            file: Some(1),
            session: 0,
            rate: 256_000,
            view: ChannelView::MonoMix,
        };
        Shot {
            sound: SoundId::new(key, None),
            pulse,
            view_offset_s: 0.0,
            from_s: 0.0,
            samples: Arc::default(),
            scale: Scale {
                span_s: 0.02,
                lo_hz: 0.0,
                hi_hz: 100_000.0,
                window_s: 0.001,
                by_user: false,
            },
        }
    }

    /// Plays from `at_s` for `ms`, a step each 30 ms, at `speed` seconds of the
    /// recording for each second. Gives the starts of the pulses shown.
    fn play(
        s: &mut Search,
        pulses: &[Pulse],
        (at_s, now): (f64, f64),
        ms: f64,
        speed: f64,
    ) -> Vec<f64> {
        let mut shown = Vec::new();
        let mut old = None;
        for step in 0..(ms / 30.0) as u32 {
            let passed = f64::from(step) * 30.0;
            let (at, now) = (at_s + passed / 1000.0 * speed, now + passed);
            s.plan(pulses, at, now, old.as_ref());
            if let Some(next) = s
                .next
                .filter(|p| p.start_s <= at && now - s.shown_ms >= SHOW_MS)
            {
                shown.push(next.start_s);
                old = Some(shot(next));
                s.shown_ms = now;
                s.next = None;
            }
        }
        shown
    }

    #[test]
    fn each_pulse_is_shown_when_it_is_heard() {
        let shown = play(
            &mut Search::default(),
            &pulses(0.5),
            (0.4, 0.0),
            3000.0,
            1.0,
        );
        assert_eq!(shown, [0.5, 1.0, 1.5, 2.0, 2.5, 3.0]);
        // 10 times slower.
        let shown = play(
            &mut Search::default(),
            &pulses(0.05),
            (0.04, 0.0),
            3000.0,
            0.1,
        );
        assert_eq!(shown.len(), 6, "{shown:?}");
    }

    #[test]
    fn pulses_are_shown_after_the_play_position_jumps_back() {
        let (mut s, pulses) = (Search::default(), pulses(0.25));
        play(&mut s, &pulses, (10.0, 0.0), 1600.0, 1.0);
        let shown = play(&mut s, &pulses, (10.1, 1600.0), 1000.0, 1.0);
        assert_eq!(shown.first(), Some(&10.25), "{shown:?}");
    }
}
