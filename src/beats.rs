//! The beats in a part of the sound, found by aubio (`js/beat-finder.js`).
//!
//! aubio hears about two beats a second in any sound, also in rain, so show them
//! only while something else hears music. It has no first beat of the bar.
//!
//! Each piece is found on its own, from the sound of the piece and `LEAD_S`
//! before it, so the beats at a moment are the same however the play position
//! came to it. On 24 made pieces of music this also gives better beats (F 0.66
//! within 70 ms) than one run over the whole piece (0.56): `research/small-models`.

use crate::dsp::filters::Butterworth;
use crate::web_util::call_js;
use oversample_core::measure::{Cut, Edges, Measure, Pace, PieceSound, Pieces};
use std::cell::Cell;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

const PIECE_S: f64 = 10.0;
/// aubio finds the tempo in the last 6 s.
const LEAD_S: f64 = 6.0;
/// aubio's rate. A sound of a higher one is brought near it.
const RATE: u32 = 44_100;
/// Samples given to aubio at once: about 1 ms of work.
const AT_ONCE: usize = 2048;
/// Two beats nearer than this are one, found in two pieces.
const APART_S: f64 = 0.2;

pub struct BeatsHeard;

thread_local! {
    /// When aubio could not be loaded.
    static FAILED: Cell<f64> = const { Cell::new(f64::NEG_INFINITY) };
}

/// After aubio could not be loaded, this long until the next try.
const RETRY_MS: f64 = 30_000.0;

/// aubio is there, as far as is known.
pub fn can_find() -> bool {
    js_sys::Date::now() - FAILED.get() > RETRY_MS
}

fn method(of: &JsValue, name: &str, arg: Option<&JsValue>) -> Option<JsValue> {
    let f: js_sys::Function = js_sys::Reflect::get(of, &name.into())
        .ok()?
        .dyn_into()
        .ok()?;
    match arg {
        Some(a) => f.call1(of, a),
        None => f.call0(of),
    }
    .ok()
}

/// aubio's state for one piece. Its memory is not freed by itself.
struct Finder(JsValue);

impl Finder {
    fn new(rate: f64) -> Option<Self> {
        let finder = call_js("oversampleBeats", "start", &[&JsValue::from(rate)])?;
        finder.is_object().then_some(Self(finder))
    }

    /// The beats in the next samples, s from the first one.
    fn hear(&self, samples: &[f32]) -> Vec<f64> {
        method(&self.0, "hear", Some(&js_sys::Float32Array::from(samples)))
            .and_then(|b| b.dyn_into::<js_sys::Float64Array>().ok())
            .map_or_else(Vec::new, |b| b.to_vec())
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        method(&self.0, "end", None);
    }
}

async fn load() -> bool {
    let Some(loading) =
        call_js("oversampleBeats", "load", &[]).and_then(|p| p.dyn_into::<js_sys::Promise>().ok())
    else {
        return false;
    };
    match JsFuture::from(loading).await {
        Ok(_) => true,
        Err(e) => {
            web_sys::console::warn_2(&"Beats:".into(), &e);
            false
        }
    }
}

/// `times` in time order, without the second of two that are nearly the same.
fn apart(times: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for t in times {
        if out.last().is_none_or(|last| t - last >= APART_S) {
            out.push(t);
        }
    }
    out
}

impl Measure for BeatsHeard {
    const NAME: &'static str = "beats";
    type Settings = ();
    type Join = ();
    /// Seconds from the sound's first sample.
    type Piece = Vec<f64>;
    type Out = Vec<f64>;

    fn cut(_: &(), rate: u32, _: u64) -> Cut {
        let samples = |s: f64| (s * f64::from(rate)).round() as u64;
        Cut {
            len: samples(PIECE_S),
            lead: samples(LEAD_S),
            trail: 0,
            edges: Edges::Whole,
        }
    }

    async fn piece(_: &(), sound: &PieceSound<'_>, pace: &impl Pace) -> Option<Vec<f64>> {
        pace.rest().await?;
        if !pace.lend(load()).await {
            FAILED.set(js_sys::Date::now());
            return None;
        }
        // Every `by`th sample, after a low-pass filter: as `filters::decimate`, in
        // short steps.
        let by = (f64::from(sound.rate) / f64::from(RATE)).round().max(1.0);
        let rate = f64::from(sound.rate) / by;
        let mut filter =
            (by > 1.0).then(|| Butterworth::lowpass(8, sound.rate as f32, (0.45 * rate) as f32));
        let finder = Finder::new(rate)?;
        let from_s = sound.span.from as f64 / f64::from(sound.rate);
        let own_s = sound.span.start as f64 / f64::from(sound.rate);
        let mut beats = Vec::new();
        for some in sound.views.first()?.chunks(AT_ONCE * by as usize) {
            pace.rest().await?;
            let mut some = some.to_vec();
            if let Some(f) = &mut filter {
                f.process_in_place(&mut some);
                some = some.into_iter().step_by(by as usize).collect();
            }
            beats.extend(finder.hear(&some).into_iter().map(|b| from_s + b));
        }
        beats.retain(|b| *b >= own_s);
        Some(beats)
    }

    fn bytes(piece: &Vec<f64>) -> usize {
        std::mem::size_of_val(&piece[..])
    }

    fn join(_: &(), _: &(), pieces: &Pieces<'_, Vec<f64>>) -> Vec<f64> {
        let (from_s, to_s) = pieces.secs();
        let mut beats = apart(pieces.pieces.iter().flat_map(|(_, p)| p.iter().copied()));
        beats.retain(|b| (from_s..to_s).contains(b));
        beats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beat_found_in_two_pieces_is_one() {
        let found = [9.4, 9.98, 10.03, 10.6];
        assert_eq!(apart(found.into_iter()), [9.4, 9.98, 10.6]);
    }
}
