//! Measuring a piece in a worker beside the page: how a measure's settings and
//! pieces get there and back.
//!
//! A measure can be done there when its settings and its pieces can be written
//! as bytes. It needs two lines:
//!
//! - `const WIRE: Option<Wire<Self>> = Some(Wire::new());` in its [`Measure`];
//! - its name in [`answer`].
//!
//! The app does the rest (`src/measure/worker.rs` there). It measures a piece
//! on the page while the worker is starting, and when there is none, so the
//! result must be the same in both places.

use super::{finish, Measure, NoPause, PieceSound};
use crate::dsp::pulse_find::Pulses;
use crate::dsp::pulse_picture::PulsePictures;
use serde::de::DeserializeOwned;
use serde::Serialize;

/// Writes a measure's settings as bytes, and reads its pieces from bytes.
pub struct Wire<M: Measure> {
    settings: fn(&M::Settings) -> Option<Vec<u8>>,
    piece: fn(&[u8]) -> Option<M::Piece>,
}

impl<M: Measure> Wire<M>
where
    M::Settings: Serialize + DeserializeOwned,
    M::Piece: Serialize + DeserializeOwned,
{
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self {
            settings: |s| postcard::to_allocvec(s).ok(),
            piece: |bytes| postcard::from_bytes(bytes).ok(),
        }
    }
}

impl<M: Measure> Wire<M> {
    pub fn settings(&self, settings: &M::Settings) -> Option<Vec<u8>> {
        (self.settings)(settings)
    }

    /// A piece from what [`answer`] gave.
    pub fn piece(&self, bytes: &[u8]) -> Option<M::Piece> {
        (self.piece)(bytes)
    }
}

/// Measures a piece for the measure with this [`Measure::NAME`]. Runs in the
/// worker. `None`: this measure is not done there.
pub fn answer(name: &str, settings: &[u8], sound: &PieceSound<'_>) -> Option<Vec<u8>> {
    match name {
        Pulses::NAME => piece::<Pulses>(settings, sound),
        PulsePictures::NAME => piece::<PulsePictures>(settings, sound),
        _ => None,
    }
}

fn piece<M: Measure>(settings: &[u8], sound: &PieceSound<'_>) -> Option<Vec<u8>>
where
    M::Settings: DeserializeOwned,
    M::Piece: Serialize,
{
    let settings: M::Settings = postcard::from_bytes(settings).ok()?;
    let made = finish(M::piece(&settings, sound, &NoPause))?;
    postcard::to_allocvec(&made).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::pulse_find::{Frame, PulseBand};
    use crate::dsp::pulse_picture::PulsePicture;
    use crate::measure::Span;
    use std::f64::consts::TAU;
    use std::fmt::Debug;

    const RATE: u32 = 256_000;

    /// 5 ms calls that fall from 80 to 40 kHz, one every 100 ms, over noise.
    fn calls(secs: f64) -> Vec<f32> {
        let mut noise = 1u32;
        (0..(secs * f64::from(RATE)) as usize)
            .map(|i| {
                noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let quiet = 0.001 * (f64::from(noise >> 16) / 32_768.0 - 1.0);
                let at = (i as f64 / f64::from(RATE)) % 0.1 - 0.05;
                let u = at / 0.005;
                if !(0.0..1.0).contains(&u) {
                    return quiet as f32;
                }
                let phase = TAU * (80_000.0 * at - 20_000.0 * u * at);
                (quiet + phase.sin() * (std::f64::consts::PI * u).sin() * 0.5) as f32
            })
            .collect()
    }

    /// What the worker gives is what the page gives, for each piece of `part`.
    fn same_in_both<M: Measure>(settings: &M::Settings, part: (u64, u64))
    where
        M::Piece: PartialEq + Debug,
    {
        let all = calls(3.0);
        let total = all.len() as u64;
        let wire = M::WIRE.expect("a measure for the worker");
        let sent = wire.settings(settings).unwrap();
        let spans = M::cut(settings, RATE, total).plan(part.0, part.1, total);
        assert!(!spans.is_empty());
        for span in spans {
            let views = [all[span.from as usize..span.to as usize].to_vec()];
            let sound = PieceSound {
                rate: RATE,
                total,
                span,
                alone: false,
                views: &views,
            };
            let here = finish(M::piece(settings, &sound, &NoPause)).unwrap();
            let there = answer(M::NAME, &sent, &sound).expect(M::NAME);
            assert_eq!(wire.piece(&there).unwrap(), here, "{span:?}");
        }
    }

    #[test]
    fn a_piece_is_the_same_in_both_places() {
        let band = PulseBand {
            lo_hz: 15_000.0,
            hi_hz: 120_000.0,
        };
        same_in_both::<Pulses>(&band, (0, 3 * u64::from(RATE)));
        let frame = Frame {
            start_s: 0.13,
            span_s: 0.04,
            lo_hz: 20_000.0,
            hi_hz: 100_000.0,
        };
        let asked = PulsePicture::new(frame, RATE, (260, 160));
        same_in_both::<PulsePictures>(&asked, asked.span(3 * u64::from(RATE)));
    }

    #[test]
    fn a_measure_that_is_not_done_there_has_no_answer() {
        let sound = PieceSound {
            rate: RATE,
            total: 0,
            span: Span {
                start: 0,
                end: 0,
                from: 0,
                to: 0,
            },
            alone: true,
            views: &[],
        };
        assert_eq!(answer("no such measure", &[], &sound), None);
        // Settings that can't be read, as from another version of the app.
        assert_eq!(answer(Pulses::NAME, &[1], &sound), None);
    }
}
