//! Sends the scripts of the line drawings (`js/line-*.js`) the sound and what
//! BirdNET+ V3.0 heard in it (`classifier::moments`), for the Line drawing box
//! (`components::pip::drawing`), its pictures in a video and the Abstract view
//! (`abstract_view`).

use crate::classifier::moments;
use crate::pip::focus::{Focus, SoundId, Why};
use crate::state::AppState;
use crate::web_util::call_js;
use leptos::prelude::*;
use oversample_ipc::layers::Layers;
use oversample_ipc::moments::DETAILS;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsValue;

/// How often sound and readings are sent on.
pub const TICK_MS: i32 = 50;
/// Length of a piece of sound, and how many the script keeps (`PIECE_S`,
/// `PIECES` in `js/line-sound.js`).
pub const PIECE_S: f64 = 0.1;
const PIECES: usize = 160;
/// Pieces sent before and after the moment shown: what the drawings use, 8.7 s,
/// and what a paused or slow page needs ahead. A file has silent pieces after
/// its end.
const PIECES_BEHIND: u32 = 90;
const PIECES_AHEAD: u32 = 12;
/// Most pieces read at once.
const PIECES_AT_ONCE: u32 = 10;
/// The script's sample rate is at least this: BirdNET hears up to 15 kHz.
const LEAST_RATE: u32 = 32_000;
/// The same for a picture of 1 to 150 kHz.
const LEAST_RATE_HIGH: u32 = 300_000;
/// The live buffer drops its oldest sound all the time. The first piece sent
/// is this many after the oldest one, so it is still there when it is read.
const PIECES_SPARE: u32 = 3;
/// The same in seconds, with the part of a piece that is lost.
pub const SPARE_S: f64 = (PIECES_SPARE + 1) as f64 * PIECE_S;

/// The script gets every so many samples of a sound of `rate` Hz. `high`: for a picture of 1
/// to 150 kHz, and not of 100 Hz to 15 kHz.
pub fn every_nth(rate: u32, high: bool) -> u32 {
    let least = if high { LEAST_RATE_HIGH } else { LEAST_RATE };
    (rate / least).max(1)
}

/// The moments before one without a reading of its own whose reading is used
/// for it. The microphone's readings come some time after its sound; the part
/// of a moment at a file's end has none.
pub fn late(live: bool) -> u32 {
    if live {
        moments::BEHIND
    } else {
        1
    }
}

/// The open recording has only a part of its sound until it is saved.
pub fn is_partial(state: AppState, focus: &Focus) -> bool {
    focus.key.file.is_some() && untrack(|| crate::off::sound_is_partial(state))
}

/// What the scripts have been sent for one drawing, which `el` stands for: a box's
/// element, or any object of its own.
#[derive(Default)]
pub struct Feed {
    sound: Option<SoundId>,
    /// The picture is of 1 to 150 kHz: see [`every_nth`].
    high: bool,
    /// Sounds the script has been told of.
    starts: u32,
    /// The first piece of the sound that is sent.
    first: u32,
    /// The piece in each of the script's places.
    pieces: Vec<Option<u32>>,
    /// The readings as last sent, for each moment around the one shown.
    readings: HashMap<u32, [f32; DETAILS]>,
    /// For each of those moments, the number of the layers sent.
    layers: HashMap<u32, u32>,
}

impl Feed {
    /// How many sounds the script has been told of. It forgets the last one at each.
    pub fn starts(&self) -> u32 {
        self.starts
    }

    /// Whether the picture is of 1 to 150 kHz. When that changes, the script starts again
    /// with the sound.
    pub fn set_high(&mut self, high: bool) {
        if self.high != high {
            *self = Self {
                high,
                starts: self.starts,
                ..Self::default()
            };
        }
    }

    /// Send the script the sound around `at_s` seconds that it does not have,
    /// [`PIECES_AT_ONCE`] at most. False when it has all of it, or the rest
    /// cannot be read now.
    pub async fn send_sound(
        &mut self,
        state: AppState,
        focus: &Focus,
        at_s: f64,
        el: &JsValue,
    ) -> bool {
        let key = focus.key;
        // Every `by`th sample, after a low-pass filter.
        let by = every_nth(key.rate, self.high);
        let rate = f64::from(key.rate) / f64::from(by);
        // Where piece `p` starts, in the script's samples.
        let start = |p: u32| (f64::from(p) * PIECE_S * rate).round() as u64;
        // The first piece that can be read, and the end of the sound.
        let oldest = (focus.first() as f64 / f64::from(key.rate) / PIECE_S).ceil() as u32;
        let end = focus.end / u64::from(by);
        let sound = focus.sound();
        let live = focus.why == Why::Live;
        if self.sound.as_ref() != Some(&sound) {
            *self = Feed {
                sound: Some(sound),
                high: self.high,
                starts: self.starts + 1,
                first: if oldest > 0 { oldest + PIECES_SPARE } else { 0 },
                pieces: vec![None; PIECES],
                readings: HashMap::new(),
                layers: HashMap::new(),
            };
            call_js(
                "oversampleLineDrawing",
                "start",
                &[
                    el,
                    &JsValue::from_f64(f64::from(self.starts)),
                    &JsValue::from_f64(rate),
                    &JsValue::from_f64(f64::from(self.first)),
                    // A file's reading can be this late while the model runs.
                    &JsValue::from_f64(f64::from(if live { late(true) } else { 6 })),
                    // The frequency axis, against 100 Hz to 15 kHz, and how many times
                    // higher the sound is than the script gets it.
                    &JsValue::from_f64(if self.high { 10.0 } else { 1.0 }),
                    &JsValue::from_f64(f64::from(focus.slow)),
                ],
            );
        }
        // The microphone's newest piece waits until it is whole.
        let there = |p: u32| {
            if live {
                start(p + 1) <= end
            } else {
                end > 0 && start(p) < end + start(PIECES_AHEAD)
            }
        };
        let missing = |p: &u32| self.pieces[*p as usize % PIECES] != Some(*p) && there(*p);
        let now = (at_s / PIECE_S) as u32;
        let oldest = oldest.max(self.first);
        let Some(first) = (now.max(oldest)..=now + PIECES_AHEAD)
            .chain(now.saturating_sub(PIECES_BEHIND).max(oldest)..now)
            .find(missing)
        else {
            return false;
        };
        let pieces: Vec<u32> = (first..first + PIECES_AT_ONCE)
            .take_while(missing)
            .collect();
        let last = first + pieces.len() as u32;
        // The filter needs a little of the sound before.
        let by = u64::from(by);
        let lead = if by > 1 { 100.min(start(first)) } else { 0 };
        let from = (start(first) - lead) * by;
        let to = (start(last) * by).min(focus.end);
        let samples = if from < to {
            let len = (to - from) as usize;
            let Some(samples) = focus.read(state, from, len).await else {
                return false;
            };
            samples
        } else {
            Vec::new()
        };
        let samples = if by > 1 && !samples.is_empty() {
            let target = (f64::from(key.rate) / by as f64).round() as u32;
            crate::dsp::filters::decimate(&samples, key.rate, target)
        } else {
            samples
        };
        for p in pieces {
            let at = |p: u32| (start(p) - start(first) + lead) as usize;
            // A file ends in silence.
            let mut piece = samples
                .get(at(p)..at(p + 1).min(samples.len()))
                .unwrap_or_default()
                .to_vec();
            piece.resize(at(p + 1) - at(p), 0.0);
            call_js(
                "oversampleLineDrawing",
                "sound",
                &[
                    el,
                    &JsValue::from_f64(f64::from(p)),
                    &js_sys::Float32Array::from(&piece[..]),
                ],
            );
            self.pieces[p as usize % PIECES] = Some(p);
        }
        true
    }

    /// The script has all of the sound that a picture at `at_s` seconds uses, as far
    /// as the sound goes.
    pub fn has_sound(&self, focus: &Focus, at_s: f64) -> bool {
        let oldest = (focus.first() as f64 / f64::from(focus.key.rate) / PIECE_S).ceil() as u32;
        let end = focus.end as f64 / f64::from(focus.key.rate) / PIECE_S;
        let now = (at_s / PIECE_S) as u32;
        self.sound.as_ref() == Some(&focus.sound())
            && (now
                .saturating_sub(PIECES_BEHIND)
                .max(oldest)
                .max(self.first)..=now)
                .take_while(|p| f64::from(*p) + 1.0 <= end)
                .all(|p| self.pieces[p as usize % PIECES] == Some(p))
    }

    /// Send the script the readings around `at_s` seconds that are new or have
    /// changed. `read` gives the one of a moment, and `layers` its strokes and textures as
    /// `moments::layers` does.
    pub fn send_readings(
        &mut self,
        at_s: f64,
        el: &JsValue,
        read: impl Fn(u32) -> Option<[f32; DETAILS]>,
        layers: impl Fn(u32, Option<u32>) -> Option<(u32, Rc<Layers>)>,
    ) {
        let around = moments::around(moments::moment_at(at_s));
        let first = *around.start();
        let mut new = false;
        let mut all = Vec::new();
        // The script forgets old ones, so they are sent again when the play
        // position comes back.
        self.readings.retain(|m, _| around.contains(m));
        for i in around {
            let w = read(i);
            if let Some(w) = w {
                new |= self.readings.insert(i, w) != Some(w);
            }
            all.extend(w.unwrap_or([f32::NAN; DETAILS]));
        }
        if new {
            call_js(
                "oversampleLineDrawing",
                "readings",
                &[
                    el,
                    &JsValue::from_f64(f64::from(first)),
                    &js_sys::Float32Array::from(&all[..]),
                ],
            );
        }
        let around = moments::around(moments::moment_at(at_s));
        self.layers.retain(|m, _| around.contains(m));
        for i in around {
            let sent = self.layers.get(&i).copied();
            if let Some((number, layers)) = layers(i, sent) {
                self.layers.insert(i, number);
                call_js(
                    "oversampleLineDrawing",
                    "layers",
                    &[
                        el,
                        &JsValue::from_f64(f64::from(i)),
                        &js_sys::Float32Array::from(&layers.strokes[..]),
                        &js_sys::Float32Array::from(&layers.textures[..]),
                    ],
                );
            }
        }
    }
}
