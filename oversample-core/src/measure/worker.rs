//! Measuring a piece in a worker beside the page: how a measure's settings and
//! pieces get there and back.
//!
//! A measure can be done there when its settings and its pieces can be written
//! as bytes. It needs two lines:
//!
//! - `const WIRE: Option<Wire<Self>> = Some(Wire::short());` in its [`Measure`],
//!   or `Wire::long()`;
//! - its name in [`answer`].
//!
//! The app does the rest (`src/measure/worker.rs` there). It measures short
//! pieces on the page while the worker is starting, and all of them when there is
//! none, so the result must be the same in both places.

use super::{Measure, NoPause, Pace, PieceSound};
use crate::dsp::call_detect::DetectedCalls;
use crate::dsp::call_shape::CallsOfPart;
use crate::dsp::garden::Beds;
use crate::dsp::pulse_find::Pulses;
use crate::dsp::pulse_picture::PulsePictures;
use crate::dsp::voice::{SpeechOfPart, VoiceOfPart, VoiceTrials};
use serde::de::DeserializeOwned;
use serde::Serialize;

/// Writes a measure's settings as bytes, and reads its pieces from bytes.
pub struct Wire<M: Measure> {
    settings: fn(&M::Settings) -> Option<Vec<u8>>,
    piece: fn(&[u8]) -> Option<M::Piece>,
    long: bool,
}

impl<M: Measure> Wire<M>
where
    M::Settings: Serialize + DeserializeOwned,
    M::Piece: Serialize + DeserializeOwned,
{
    /// For pieces that take up to some 50 ms. The worker makes each in one go.
    pub const fn short() -> Self {
        Self::new(false)
    }

    /// For pieces that take longer. Short ones that come later go first.
    pub const fn long() -> Self {
        Self::new(true)
    }

    const fn new(long: bool) -> Self {
        Self {
            settings: |s| postcard::to_allocvec(s).ok(),
            piece: |bytes| postcard::from_bytes(bytes).ok(),
            long,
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

    pub fn is_long(&self) -> bool {
        self.long
    }
}

/// Measures a piece for the measure with this [`Measure::NAME`]. Runs in the
/// worker. A long piece uses `pace`. `None`: this measure is not done there, or
/// `pace` ended the work.
pub async fn answer(
    name: &str,
    settings: &[u8],
    sound: &PieceSound<'_>,
    pace: &impl Pace,
) -> Option<Vec<u8>> {
    match name {
        CallsOfPart::NAME => piece::<CallsOfPart>(settings, sound, pace).await,
        DetectedCalls::NAME => piece::<DetectedCalls>(settings, sound, pace).await,
        Beds::NAME => piece::<Beds>(settings, sound, pace).await,
        Pulses::NAME => piece::<Pulses>(settings, sound, pace).await,
        PulsePictures::NAME => piece::<PulsePictures>(settings, sound, pace).await,
        VoiceOfPart::NAME => piece::<VoiceOfPart>(settings, sound, pace).await,
        SpeechOfPart::NAME => piece::<SpeechOfPart>(settings, sound, pace).await,
        VoiceTrials::NAME => piece::<VoiceTrials>(settings, sound, pace).await,
        _ => None,
    }
}

async fn piece<M: Measure>(
    settings: &[u8],
    sound: &PieceSound<'_>,
    pace: &impl Pace,
) -> Option<Vec<u8>>
where
    M::Settings: DeserializeOwned,
    M::Piece: Serialize,
{
    let settings: M::Settings = postcard::from_bytes(settings).ok()?;
    let made = match M::WIRE?.long {
        true => M::piece(&settings, sound, pace).await?,
        false => M::piece(&settings, sound, &NoPause).await?,
    };
    postcard::to_allocvec(&made).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::{CallScanParams, SearchSettings};
    use crate::dsp::call_shape::CallSettings;
    use crate::dsp::pulse_find::{Frame, PulseBand};
    use crate::dsp::pulse_picture::PulsePicture;
    use crate::dsp::voice::{SpeechModel, SpeechNet, VoiceParams, VoicePieceSettings};
    use crate::measure::{finish, Span};
    use std::f64::consts::TAU;
    use std::fmt::Debug;
    use std::sync::Arc;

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

    /// Syllables of 0.3 s with a pitch of about 140 Hz and a formant at 700 Hz,
    /// and silences of 0.2 s.
    fn voice(secs: f64) -> Vec<f32> {
        let rate = f64::from(RATE);
        (0..(secs * rate) as usize)
            .map(|i| {
                let t = i as f64 / rate;
                if t % 0.5 > 0.3 {
                    return 0.0;
                }
                let f0 = 140.0;
                let one = |k: usize| {
                    let f = f0 * k as f64;
                    (TAU * f * t + 0.2 * (TAU * 3.0 * t).sin()).sin()
                        / (1.0 + ((f - 700.0) / 150.0).powi(2))
                };
                (0.2 * (1..=30).map(one).sum::<f64>()) as f32
            })
            .collect()
    }

    /// What the worker gives is what the page gives, for each piece of `part`
    /// of `all`.
    fn same_in_both<M: Measure>(all: &[f32], settings: &M::Settings, part: (u64, u64))
    where
        M::Piece: PartialEq + Debug,
    {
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
            let there = finish(answer(M::NAME, &sent, &sound, &NoPause)).expect(M::NAME);
            assert_eq!(wire.piece(&there).unwrap(), here, "{span:?}");
        }
    }

    #[test]
    fn a_piece_is_the_same_in_both_places() {
        let band = PulseBand {
            lo_hz: 15_000.0,
            hi_hz: 120_000.0,
        };
        let all = calls(3.0);
        same_in_both::<Pulses>(&all, &band, (0, 3 * u64::from(RATE)));
        let search = SearchSettings::new(&CallScanParams::default());
        same_in_both::<DetectedCalls>(&all, &search, (0, 3 * u64::from(RATE)));
        let low = PulseBand {
            lo_hz: 300.0,
            ..band
        };
        let settings = CallSettings::new(search, low, RATE);
        same_in_both::<CallsOfPart>(&all, &settings, (0, 3 * u64::from(RATE)));
        let frame = Frame {
            start_s: 0.13,
            span_s: 0.04,
            lo_hz: 20_000.0,
            hi_hz: 100_000.0,
        };
        let asked = PulsePicture::new(frame, RATE, (260, 160));
        same_in_both::<PulsePictures>(&all, &asked, asked.span(3 * u64::from(RATE)));
    }

    #[test]
    fn a_piece_of_a_voice_is_the_same_in_both_places() {
        let all = voice(8.0);
        let part = (0, all.len() as u64);
        let settings = VoicePieceSettings {
            params: VoiceParams::default(),
            cycles: true,
        };
        same_in_both::<VoiceOfPart>(&all, &settings, part);
        let trials = vec![
            VoiceParams::default(),
            VoiceParams {
                formant_ceiling_hz: 8000.0,
                ..VoiceParams::default()
            },
        ];
        same_in_both::<VoiceTrials>(&all, &trials, part);
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../research/silero-vad/silero-vad-6.3-16k.bin"
        );
        let net = SpeechModel::from_bytes(&std::fs::read(file).unwrap()).unwrap();
        same_in_both::<SpeechOfPart>(&all, &SpeechNet(Arc::new(net)), part);
    }

    /// Ends the work at the second rest.
    struct Ends(std::cell::Cell<u32>);

    impl Pace for Ends {
        async fn rest(&self) -> Option<()> {
            self.0.set(self.0.get() + 1);
            (self.0.get() < 2).then_some(())
        }
    }

    #[test]
    fn only_a_long_piece_rests() {
        let all = voice(1.0);
        let total = all.len() as u64;
        let sound = PieceSound {
            rate: RATE,
            total,
            span: Span {
                start: 0,
                end: total,
                from: 0,
                to: total,
            },
            alone: true,
            views: &[all],
        };
        let settings = VoicePieceSettings {
            params: VoiceParams::default(),
            cycles: true,
        };
        let pace = Ends(Default::default());
        let sent = VoiceOfPart::WIRE.unwrap().settings(&settings).unwrap();
        assert_eq!(
            finish(answer(VoiceOfPart::NAME, &sent, &sound, &pace)),
            None
        );
        assert_eq!(pace.0.get(), 2);
        let band = PulseBand {
            lo_hz: 15_000.0,
            hi_hz: 120_000.0,
        };
        let sent = Pulses::WIRE.unwrap().settings(&band).unwrap();
        assert!(finish(answer(Pulses::NAME, &sent, &sound, &pace)).is_some());
        assert_eq!(pace.0.get(), 2);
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
        let ask = |name, settings: &[u8]| finish(answer(name, settings, &sound, &NoPause));
        assert_eq!(ask("no such measure", &[]), None);
        // Settings that can't be read, as from another version of the app.
        assert_eq!(ask(Pulses::NAME, &[1]), None);
        assert_eq!(ask(SpeechOfPart::NAME, &[2, 0, 0]), None);
    }
}
