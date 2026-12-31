//! Notes, beats, speech sounds, instruments and pitch of the sound that comes in from the
//! microphone, up to about half a second behind it.
//!
//! A recording is measured in pieces (`crate::measure`). Live sound goes on coming
//! in, so here each kind of result ([`Heard`]) goes along with it and reads each
//! moment once. It does so while something asks for it ([`want`]), and stops soon
//! after. `AppState::sound_models` has a count that goes up with each new result.
//!
//! Times are the live view's: seconds from the session's first sample. When the
//! recording is saved, [`entry_has_sound`] keeps the results for its file. They are
//! shown where the file is not measured yet, so nothing blinks after Stop.

use crate::audio::mic_backend::live_ring_base;
use crate::beats::{self, LiveBeats};
use crate::canvas::tile_work::now_ms;
use crate::dsp::detected_notes::{Detected, GrowingNotes, NoteReadings};
use crate::dsp::speech_sounds::{SpeechReadings, Timed};
use crate::dsp::voice::{
    voice_frames_in_turns, GrowingSpeech, VoiceFrame, VoiceParams, VoicePiece, REFERENCE_S,
};
use crate::pip::focus::SoundKey;
use crate::region::Sound;
use crate::sound_models::{hear_live, ready, SoundModelsStateStoreFields, NEAR_S};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::{speech_net, LONGEST_VIEW_S};
use crate::web_util::{sleep_ms, yield_now};
use leptos::prelude::*;
use oversample_core::measure::{Pace, Span};
use oversample_ipc::sound_models::{player_bytes, SoundModel};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

/// What can be heard in live sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Notes,
    Beats,
    /// The kinds of speech sound, where there is speech.
    Speech,
    /// The pitch and the formants.
    Pitch,
    /// The voices and instruments.
    Players,
}

const KINDS: usize = 5;
/// It stops when nothing has asked for this long.
const WANTED_MS: f64 = 2000.0;
/// From the start of one step to the next, unless a step takes longer than half of
/// it: then the pause is as long as the step.
const EVERY_MS: f64 = 250.0;
/// With nothing new, the next look is after this.
const LOOK_MS: f64 = 100.0;
/// At the start, and after a long pause, this much older sound is heard first.
const BACK_S: f64 = 10.0;
/// The speech finder reads up to this much again before what is new.
const BEHIND_S: f64 = 0.5;
/// The least new sound that a network is asked about.
const LEAST_S: f64 = 0.2;
/// Sound after the last reading that is used: with less, the networks are less often
/// right (`research/small-models/late.txt`).
const AFTER_S: f64 = 0.045;

type Pieces = Vec<(Span, Arc<VoicePiece>)>;

struct Live {
    key: SoundKey,
    notes: GrowingNotes,
    /// `None` while a step has it.
    beats: Option<LiveBeats>,
    beats_at: Vec<f64>,
    speech: LiveSpeech,
    voice: LiveVoice,
    players: LivePlayers,
}

/// What was heard while a recording was made. Times are the file's.
struct Kept {
    file: u64,
    notes: Vec<Detected>,
    sounds: Vec<Timed>,
    voice: Pieces,
}

thread_local! {
    /// When each was last asked for, by `Date.now()`.
    static ASKED: Cell<[f64; KINDS]> = const { Cell::new([f64::NEG_INFINITY; KINDS]) };
    static RUNNING: Cell<[bool; KINDS]> = const { Cell::new([false; KINDS]) };
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

/// Hears `what` in the live sound from now on. Call it again at least once a second
/// for as long as it is needed.
pub fn want(state: AppState, what: Heard) {
    let mut asked = ASKED.get();
    asked[what as usize] = js_sys::Date::now();
    ASKED.set(asked);
    let mut running = RUNNING.get();
    if !std::mem::replace(&mut running[what as usize], true) {
        RUNNING.set(running);
        leptos::task::spawn_local(run(state, what));
    }
}

async fn run(state: AppState, what: Heard) {
    loop {
        let began = js_sys::Date::now();
        if began - ASKED.get()[what as usize] > WANTED_MS {
            let mut running = RUNNING.get();
            running[what as usize] = false;
            RUNNING.set(running);
            return;
        }
        let sound = Sound::live(state).filter(|_| state.live_view_shown());
        let new = match sound {
            Some(sound) => step(state, what, &sound).await == Some(true),
            None => false,
        };
        if new {
            state
                .sound_models
                .heard_live()
                .update(|n| *n = n.wrapping_add(1));
        }
        let took = js_sys::Date::now() - began;
        let pause = if new {
            (EVERY_MS - took).max(took)
        } else {
            LOOK_MS
        };
        sleep_ms(pause as i32).await;
    }
}

/// Hears what is new in `sound`. `Some(true)` when there are new results.
async fn step(state: AppState, what: Heard, sound: &Sound) -> Option<bool> {
    LIVE.with_borrow_mut(|live| {
        if live.as_ref().is_none_or(|l| l.key != sound.key) {
            *live = Some(Live {
                key: sound.key,
                notes: GrowingNotes::new(SoundModel::Notes.per_second()),
                beats: Some(LiveBeats::default()),
                beats_at: Vec::new(),
                speech: LiveSpeech::default(),
                voice: LiveVoice::default(),
                players: LivePlayers::default(),
            });
        }
    });
    match what {
        Heard::Notes => notes_step(state, sound).await,
        Heard::Beats => beats_step(state, sound).await,
        Heard::Speech => speech_step(state, sound).await,
        Heard::Pitch => voice_step(state, sound).await,
        Heard::Players => players_step(state, sound).await,
    }
}

/// Lets the browser draw and play between two turns of work.
#[derive(Default)]
pub struct Turns {
    end_ms: Cell<f64>,
}

impl Pace for Turns {
    async fn rest(&self) -> Option<()> {
        // Not after each part of the work: while the page is drawn, a pause can be
        // longer than the sound that was heard in it.
        const TURN_MS: f64 = 6.0;
        if now_ms() >= self.end_ms.get() {
            yield_now().await;
            self.end_ms.set(now_ms() + TURN_MS);
        }
        Some(())
    }
}

/// The results for the sound `key`, if they still are.
fn with<T>(key: SoundKey, f: impl FnOnce(&mut Live) -> T) -> Option<T> {
    LIVE.with_borrow_mut(|live| live.as_mut().filter(|l| l.key == key).map(f))
}

/// The first sample to start with.
fn start(sound: &Sound) -> u64 {
    let back = (BACK_S * sound.rate()) as u64;
    live_ring_base().max(sound.total.saturating_sub(back))
}

/// Samples `from..to`.
async fn read(state: AppState, sound: &Sound, from: u64, to: u64) -> Option<Vec<f32>> {
    let read = sound.read(state, &[sound.key.view], from, to).await?;
    read.into_iter().next()
}

/// Where the readings of a network go on.
#[derive(Debug, PartialEq)]
struct Next {
    /// The first new reading, and the one after the last.
    from: usize,
    to: usize,
    /// The first reading of the window's own part. The part ends with the sound that
    /// is read.
    own: i64,
}

/// `total_s` of sound has come in, and what is older than `first_s` can't be read.
/// Reading `next` is the first one that is missing.
fn next_window(model: SoundModel, next: usize, first_s: f64, total_s: f64) -> Option<Next> {
    let per_s = model.per_second();
    let after = (AFTER_S * per_s).round() as usize;
    let end = ((total_s * per_s) as usize).checked_sub(after)?;
    let from = next.max((first_s * per_s).ceil() as usize);
    let to = end.min(from + model.frames() - after);
    let enough = to >= from + (LEAST_S * per_s) as usize;
    enough.then(|| Next {
        from,
        to,
        own: (to + after) as i64 - model.frames() as i64,
    })
}

/// The next readings of `model`, of which `next` is the first that is missing, and
/// the number of the first. `None` when there is too little new sound.
async fn read_on(
    state: AppState,
    sound: &Sound,
    model: SoundModel,
    next: usize,
) -> Option<(usize, Vec<f32>)> {
    let rate = sound.rate();
    let first_s = start(sound) as f64 / rate;
    let n = next_window(model, next, first_s, sound.total as f64 / rate)?;
    let sample = |reading: i64| (reading as f64 / model.per_second() * rate).round() as i64;
    let lead = sample(n.own);
    // What the window has before its own part, and room for the resampling.
    let earlier = (model.before() + model.latest() * model.hop()) as f64;
    let before = (earlier / f64::from(model.rate()) + 0.02) * rate;
    let from = (lead - before as i64).max(live_ring_base() as i64);
    let to = sample(n.own + model.frames() as i64).min(sound.total as i64);
    let samples = read(state, sound, from as u64, to as u64).await?;
    let lead = (lead - from) as i32;
    let readings = hear_live(model, &samples, sound.key.rate, lead).await?;
    let values = |reading: usize| (reading as i64 - n.own) as usize * model.values();
    let new = readings.get(values(n.from)..values(n.to))?.to_vec();
    Some((n.from, new))
}

async fn notes_step(state: AppState, sound: &Sound) -> Option<bool> {
    const MODEL: SoundModel = SoundModel::Notes;
    if !untrack(|| ready(state, MODEL)) {
        return None;
    }
    let next = with(sound.key, |l| l.notes.next())?;
    let (from, readings) = read_on(state, sound, MODEL, next).await?;
    with(sound.key, |l| {
        l.notes.add(from, NoteReadings::new(&readings))
    })?;
    Some(true)
}

/// The newest readings of [`SoundModel::Players`], as bytes.
#[derive(Default)]
struct LivePlayers {
    /// The number of the first one that is kept.
    from: usize,
    readings: Vec<u8>,
}

impl LivePlayers {
    const EACH: usize = SoundModel::Players.values();
    /// Kept: more than the Garden begins with.
    const MOST: usize = 20 * 25;

    fn next(&self) -> usize {
        self.from + self.readings.len() / Self::EACH
    }

    fn add(&mut self, from: usize, readings: &[u8]) {
        if from != self.next() {
            // Some are missing before it.
            self.readings.clear();
            self.from = from;
        }
        self.readings.extend(readings);
        let old = (self.readings.len() / Self::EACH).saturating_sub(Self::MOST);
        self.readings.drain(..old * Self::EACH);
        self.from += old;
    }

    fn at(&self, n: usize) -> Option<&[u8]> {
        let at = n.checked_sub(self.from)? * Self::EACH;
        self.readings.get(at..at + Self::EACH)
    }

    fn after(&self, next: usize) -> (usize, Vec<u8>) {
        let first = next.clamp(self.from, self.next());
        (first, self.readings[(first - self.from) * Self::EACH..].to_vec())
    }
}

async fn players_step(state: AppState, sound: &Sound) -> Option<bool> {
    const MODEL: SoundModel = SoundModel::Players;
    if !untrack(|| ready(state, MODEL)) {
        return None;
    }
    let next = with(sound.key, |l| l.players.next())?;
    let (from, readings) = read_on(state, sound, MODEL, next).await?;
    with(sound.key, |l| l.players.add(from, &player_bytes(&readings)))?;
    Some(true)
}

async fn beats_step(state: AppState, sound: &Sound) -> Option<bool> {
    if !beats::can_find() {
        return None;
    }
    let mut beats = with(sound.key, |l| l.beats.take())??;
    let heard = beats.hear(state, sound, start(sound)).await;
    with(sound.key, |l| {
        let at = beats.beats();
        l.beats = Some(beats);
        let new = heard.is_some() && at != l.beats_at;
        l.beats_at = at;
        new
    })
}

/// The kinds of speech sound. The network that names them gives a name to any sound,
/// so Silero VAD says where speech is, as for recordings (`sound_models::spoken`).
#[derive(Default)]
struct LiveSpeech {
    speech: Option<GrowingSpeech>,
    /// The next reading of the sounds.
    next: usize,
    /// In time order, and all of them with speech at them.
    sounds: Vec<Timed>,
    /// Later ones, where Silero has not heard enough to say.
    open: Vec<Timed>,
}

impl LiveSpeech {
    /// Moves on those of `open` that have enough sound after them.
    fn settle(&mut self) {
        let Some(speech) = &self.speech else {
            return;
        };
        let until = speech.until_s() - NEAR_S;
        let over = self.open.partition_point(|(t, _)| *t <= until);
        let over = self
            .open
            .drain(..over)
            .filter(|(t, _)| speech.near(*t, NEAR_S));
        self.sounds.extend(over);
        let newest = self.sounds.last().map_or(0.0, |(t, _)| *t);
        let old = (self.sounds).partition_point(|(t, _)| *t < newest - LONGEST_VIEW_S);
        // Not at each step.
        if old > 1000 {
            self.sounds.drain(..old);
        }
    }

    fn all(&self) -> Vec<Timed> {
        let open = self
            .open
            .iter()
            .filter(|(t, _)| (self.speech.as_ref()).is_some_and(|speech| speech.near(*t, NEAR_S)));
        self.sounds.iter().chain(open).copied().collect()
    }
}

async fn speech_step(state: AppState, sound: &Sound) -> Option<bool> {
    const MODEL: SoundModel = SoundModel::Speech;
    let net = speech_net(state).await?;
    let (key, rate) = (sound.key, sound.rate());
    loop {
        // At most a second at a time: 10 ms of work.
        let from = with(key, |l| {
            let speech = &mut l.speech.speech;
            // Not all that came in while nobody asked: the last seconds, as the others.
            let from = start(sound);
            if (speech.as_ref()).is_none_or(|s| s.from() + ((BEHIND_S * rate) as u64) < from) {
                *speech = Some(GrowingSpeech::new(key.rate, from as f64 / rate));
            }
            speech.as_ref().map(GrowingSpeech::from)
        })??;
        // What is read again before the new sound is half a second.
        let to = sound.total.min(from + (1.5 * rate) as u64);
        if from >= to {
            break;
        }
        let samples = read(state, sound, from, to).await?;
        with(key, |l| {
            if let Some(speech) = &mut l.speech.speech {
                speech.hear(&net.0, &samples);
            }
        })?;
        if to == sound.total {
            break;
        }
        yield_now().await;
    }
    let per_s = MODEL.per_second();
    // Nothing to name: what has no speech near it is passed over.
    let (next, any) = with(key, |l| {
        let s = &mut l.speech;
        let speech = s.speech.as_ref()?;
        let (from_s, until_s) = (s.next as f64 / per_s, speech.until_s());
        let half = ((until_s - from_s) / 2.0).max(0.0);
        let any = speech.near(from_s + half, half + NEAR_S);
        if !any {
            s.next = s.next.max(((until_s - NEAR_S).max(0.0) * per_s) as usize);
        }
        Some((s.next, any))
    })??;
    if !any || !untrack(|| ready(state, MODEL)) {
        return Some(false);
    }
    let (from, readings) = read_on(state, sound, MODEL, next).await?;
    let readings = SpeechReadings::new(&readings).0;
    with(key, |l| {
        l.speech.next = from + readings.len();
        let time = |i: usize| ((from + i) as f64 + 0.5) / per_s;
        let new = (readings.into_iter().enumerate()).filter_map(|(i, s)| Some((time(i), s?)));
        l.speech.open.extend(new);
        l.speech.settle();
    })?;
    Some(true)
}

/// Pitch and formants, frame by frame.
#[derive(Default)]
struct LiveVoice {
    params: Option<VoiceParams>,
    /// Of [`PIECE_FRAMES`] each.
    done: Pieces,
    /// The frames after them, and the number of the first. Frame 0 is the first of
    /// the sound.
    open: Vec<VoiceFrame>,
    first: usize,
}

const PIECE_FRAMES: usize = 256;
/// Frames before the new ones that are measured again and not used: the pitch path
/// needs some to settle.
const SETTLE_FRAMES: usize = 24;
/// The newest frames are measured again with the sound after them: until then their
/// pitch can be an octave off.
const AGAIN_FRAMES: usize = 16;

impl LiveVoice {
    /// The first frame that is missing, or that is measured again.
    fn next(&self) -> usize {
        self.first + self.open.len().saturating_sub(AGAIN_FRAMES)
    }

    /// The level of the loudest of the last frames.
    fn loudest(&self) -> Option<f32> {
        let last = self
            .done
            .last()
            .map(|(_, p)| p.frames())
            .unwrap_or_default();
        let newest = self.open.last().or(last.last())?.time_s;
        (last.iter().chain(&self.open))
            .filter(|f| f.time_s > newest - REFERENCE_S)
            .map(|f| f.level_db)
            .max_by(f32::total_cmp)
    }

    /// Adds `frames`, of which the first has the number `from`.
    fn add(&mut self, from: usize, frames: Vec<VoiceFrame>, rate: f64) {
        if from < self.first || from > self.first + self.open.len() {
            // Some are missing before it.
            let open = std::mem::take(&mut self.open);
            self.finish(open, rate);
            self.first = from;
        }
        self.open.truncate(from - self.first);
        self.open.extend(frames);
        while self.open.len() >= PIECE_FRAMES + AGAIN_FRAMES {
            let rest = self.open.split_off(PIECE_FRAMES);
            let piece = std::mem::replace(&mut self.open, rest);
            self.finish(piece, rate);
            self.first += PIECE_FRAMES;
        }
        let newest = self.open.last().map_or(0.0, |f| f.time_s);
        let is_old = |(_, p): &(Span, Arc<VoicePiece>)| {
            (p.frames().last()).is_none_or(|f| f.time_s < newest - LONGEST_VIEW_S)
        };
        let old = self.done.iter().take_while(|p| is_old(p)).count();
        self.done.drain(..old);
    }

    fn finish(&mut self, frames: Vec<VoiceFrame>, rate: f64) {
        self.done.extend(piece_of(frames, rate));
    }

    fn pieces(&self, rate: f64) -> Pieces {
        let mut all = self.done.clone();
        all.extend(piece_of(self.open.clone(), rate));
        all
    }
}

fn piece_of(frames: Vec<VoiceFrame>, rate: f64) -> Option<(Span, Arc<VoicePiece>)> {
    let sample = |f: &VoiceFrame| (f.time_s.max(0.0) * rate).round() as u64;
    let (start, end) = (sample(frames.first()?), sample(frames.last()?) + 1);
    let span = Span {
        start,
        end,
        from: start,
        to: end,
    };
    Some((span, Arc::new(VoicePiece::of_frames(frames))))
}

async fn voice_step(state: AppState, sound: &Sound) -> Option<bool> {
    let params = state
        .voice
        .settings()
        .try_get_untracked()?
        .of_pieces()
        .params;
    let (key, rate) = (sound.key, sound.rate());
    let hop_s = f64::from(params.hop_s);
    // Frame 0 of a stretch that starts at a frame's own start has its number.
    let number = |sample: u64| (sample as f64 / rate / hop_s).ceil() as usize;
    let (next, loudest) = with(key, |l| {
        if l.voice.params.as_ref() != Some(&params) {
            l.voice = LiveVoice {
                params: Some(params.clone()),
                ..Default::default()
            };
        }
        (l.voice.next(), l.voice.loudest())
    })?;
    let next = next.max(number(start(sound)));
    let first = (next.saturating_sub(SETTLE_FRAMES)).max(number(live_ring_base()));
    let from = (first as f64 * hop_s * rate).round() as u64;
    // At most a second of new sound: the rest is for the next steps.
    let most = ((next - first) as f64 * hop_s + 1.0) * rate;
    let to = sound.total.min(from + most as u64);
    if (to.saturating_sub(from) as f64) < 0.05 * rate {
        return Some(false);
    }
    let samples = read(state, sound, from, to).await?;
    let params = VoiceParams {
        reference_level_db: loudest,
        ..params
    };
    let from_s = from as f64 / rate;
    let frames = voice_frames_in_turns(&samples, key.rate, &params, &Turns::default()).await?;
    let frames: Vec<_> = (frames.into_iter())
        .skip(next.saturating_sub(first))
        .map(|mut f| {
            f.time_s += from_s;
            f
        })
        .collect();
    if frames.is_empty() {
        return Some(false);
    }
    with(key, |l| l.voice.add(next, frames, rate))?;
    Some(true)
}

/// The results for the sound that comes in now. Until its first step there are none.
fn live<T>(state: AppState, f: impl FnOnce(&Live) -> T) -> Option<T> {
    let session = state.mic.processing_gen().try_get_untracked()?;
    LIVE.with_borrow(|live| live.as_ref().filter(|l| l.key.session == session).map(f))
}

/// The notes that begin between `from_s` and `to_s`, and the time up to which notes
/// have been listened for.
pub fn notes(state: AppState, from_s: f64, to_s: f64) -> (Vec<Detected>, f64) {
    live(state, |l| {
        let all = l.notes.notes();
        let at = |s: f64| all.partition_point(|n| n.start_s < s);
        let (from, to) = (at(from_s), at(to_s));
        (all[from..to.max(from)].to_vec(), l.notes.until_s())
    })
    .unwrap_or_default()
}

/// The times of the beats after `from_s`.
pub fn beats(state: AppState, from_s: f64) -> Vec<f64> {
    live(state, |l| {
        l.beats_at[l.beats_at.partition_point(|b| *b < from_s)..].to_vec()
    })
    .unwrap_or_default()
}

/// The speech sounds, of the last [`LONGEST_VIEW_S`].
pub fn speech(state: AppState) -> Vec<Timed> {
    live(state, |l| l.speech.all()).unwrap_or_default()
}

/// The readings of [`SoundModel::Players`] from number `next` on, and the number of the
/// first of them.
pub fn players(state: AppState, next: usize) -> (usize, Vec<u8>) {
    live(state, |l| l.players.after(next)).unwrap_or((next, Vec::new()))
}

/// Reading `n` of [`SoundModel::Players`]. `None` when it is not there yet or too old.
pub fn players_at<T>(state: AppState, n: usize, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
    live(state, |l| l.players.at(n).map(f)).flatten()
}

/// Pitch and formants, of the last [`LONGEST_VIEW_S`].
pub fn voice(state: AppState) -> Pieces {
    live(state, |l| l.voice.pieces(f64::from(l.key.rate))).unwrap_or_default()
}

/// The entry `file` has the saved sound of the live session `session`. The
/// recording's first sample is at `origin_s` of the live view, and it is `duration_s`
/// long: more can have been heard until the microphone was off.
pub fn entry_has_sound(file: u64, session: u32, origin_s: f64, duration_s: f64) {
    let kept = LIVE.with_borrow(|live| {
        let l = live.as_ref().filter(|l| l.key.session == session)?;
        let rate = f64::from(l.key.rate);
        let notes = (l.notes.notes().iter())
            .map(|n| Detected {
                start_s: (n.start_s - origin_s).max(0.0),
                end_s: (n.end_s - origin_s).min(duration_s),
                ..*n
            })
            .filter(|n| n.end_s > n.start_s)
            .collect();
        let sounds = (l.speech.all().into_iter())
            .map(|(t, s)| (t - origin_s, s))
            .filter(|(t, _)| (0.0..duration_s).contains(t))
            .collect();
        let voice = (l.voice.pieces(rate).iter())
            .filter_map(|(_, p)| {
                let frames = (p.frames().iter())
                    .filter(|f| (0.0..duration_s).contains(&(f.time_s - origin_s)))
                    .map(|f| VoiceFrame {
                        time_s: f.time_s - origin_s,
                        ..f.clone()
                    });
                piece_of(frames.collect(), rate)
            })
            .collect();
        Some(Kept {
            file,
            notes,
            sounds,
            voice,
        })
    });
    if kept.is_some() {
        KEPT.set(kept);
    }
}

/// The sound of `file` changed: what was heard while it was recorded is not kept.
pub fn sound_changed(file: u64) {
    KEPT.with_borrow_mut(|kept| {
        kept.take_if(|k| k.file == file);
    });
}

/// Adds to `found`, measured in `spans` of `file`, what was heard live elsewhere.
fn fill<T: Clone>(
    file: Option<u64>,
    rate: u32,
    spans: impl Iterator<Item = Span> + Clone,
    found: &mut Vec<T>,
    time: impl Fn(&T) -> f64,
    live: impl Fn(&Kept) -> &Vec<T>,
) {
    KEPT.with_borrow(|kept| {
        let Some(kept) = kept.as_ref().filter(|k| Some(k.file) == file) else {
            return;
        };
        let sample = |t: &T| (time(t) * f64::from(rate)) as u64;
        let is_measured = |t: &T| {
            let at = sample(t);
            spans.clone().any(|s| (s.start..s.end).contains(&at))
        };
        let missing: Vec<T> = (live(kept).iter())
            .filter(|t| !is_measured(t))
            .cloned()
            .collect();
        if !missing.is_empty() {
            found.extend(missing);
            found.sort_by(|a, b| time(a).total_cmp(&time(b)));
        }
    });
}

pub fn fill_notes(
    key: SoundKey,
    spans: impl Iterator<Item = Span> + Clone,
    to: &mut Vec<Detected>,
) {
    fill(key.file, key.rate, spans, to, |n| n.start_s, |k| &k.notes);
}

pub fn fill_speech(key: SoundKey, spans: impl Iterator<Item = Span> + Clone, to: &mut Vec<Timed>) {
    fill(key.file, key.rate, spans, to, |(t, _)| *t, |k| &k.sounds);
}

pub fn fill_voice(key: SoundKey, spans: impl Iterator<Item = Span> + Clone, to: &mut Pieces) {
    let rate = f64::from(key.rate);
    let middle = |p: &(Span, Arc<VoicePiece>)| (p.0.start + p.0.end) as f64 / 2.0 / rate;
    fill(key.file, key.rate, spans, to, middle, |k| &k.voice);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_ends_with_the_newest_sound_and_each_reading_is_used_once() {
        for model in SoundModel::IN_APP {
            let per_s = model.per_second();
            let (mut next, mut total_s) = (0, 0.0);
            for i in 0..200 {
                // A slow step now and then.
                total_s += if i % 40 == 39 { 3.0 } else { 0.27 };
                while let Some(n) = next_window(model, next, 0.0, total_s) {
                    assert_eq!(n.from, next);
                    assert!(n.to > n.from && n.from as i64 >= n.own);
                    // The window has no more than the sound there is.
                    let end = (n.own + model.frames() as i64) as f64 / per_s;
                    assert!(end <= total_s && end > n.to as f64 / per_s);
                    next = n.to;
                }
                let behind = total_s - next as f64 / per_s;
                assert!((0.0..0.3).contains(&behind), "{model:?} {behind}");
            }
            // Too long ago: it goes on with what can be read.
            let n = next_window(model, next, total_s + 5.0, total_s + 9.0).unwrap();
            assert_eq!(n.from, ((total_s + 5.0) * per_s).ceil() as usize);
        }
    }

    #[test]
    fn live_readings_are_given_once_and_old_ones_go() {
        const EACH: usize = LivePlayers::EACH;
        let mut p = LivePlayers::default();
        for i in 0..200 {
            p.add(i * 5, &[i as u8; 5 * EACH]);
        }
        assert_eq!((p.next(), p.from), (1000, 500));
        let (first, new) = p.after(990);
        assert_eq!((first, new.len(), new[0]), (990, 10 * EACH, 198));
        assert_eq!(p.after(1000).1.len(), 0);
        assert_eq!(p.after(3).0, 500);
        // After a pause.
        p.add(2000, &[7; EACH]);
        assert_eq!(p.after(0), (2000, vec![7; EACH]));
    }

    fn frame(number: usize) -> VoiceFrame {
        VoiceFrame {
            time_s: 0.02 + number as f64 * 0.00625,
            level_db: -(number as f32),
            ..Default::default()
        }
    }

    #[test]
    fn the_frames_of_live_sound_have_no_gap_and_none_twice() {
        let mut v = LiveVoice::default();
        let mut end = 0;
        while end < 2000 {
            let next = v.next();
            end += 37;
            v.add(next, (next..end).map(frame).collect(), 48_000.0);
        }
        let all: Vec<f64> = (v.pieces(48_000.0).iter())
            .flat_map(|(_, p)| p.frames().iter().map(|f| f.time_s))
            .collect();
        assert_eq!(all, (0..end).map(|i| frame(i).time_s).collect::<Vec<_>>());
        assert_eq!(
            v.done.len(),
            end.saturating_sub(AGAIN_FRAMES) / PIECE_FRAMES
        );
        // After a pause it starts a new piece.
        v.add(end + 500, vec![frame(end + 500)], 48_000.0);
        assert_eq!(v.pieces(48_000.0).last().unwrap().1.frames().len(), 1);
        assert_eq!(v.next(), end + 500);
    }
}
