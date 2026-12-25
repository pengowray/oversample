//! The speech sounds in a part of the sound.

use super::worker::{cut, hear};
use crate::dsp::speech_sounds::{timed, SpeechReadings, Timed};
use oversample_core::measure::{Cut, Measure, Pace, PieceSound, Pieces};
use oversample_ipc::sound_models::SoundModel;

/// The network's readings. They mean something only where there is speech.
pub struct SpeechHeard;

impl SpeechHeard {
    pub fn per_second() -> f64 {
        SoundModel::Speech.per_second()
    }
}

impl Measure for SpeechHeard {
    const NAME: &'static str = "speech sounds";
    type Settings = ();
    type Join = ();
    type Piece = SpeechReadings;
    type Out = Vec<Timed>;

    /// 4 s.
    fn cut(_: &(), rate: u32, _: u64) -> Cut {
        cut(SoundModel::Speech, 4, rate)
    }

    async fn piece(_: &(), sound: &PieceSound<'_>, pace: &impl Pace) -> Option<SpeechReadings> {
        let readings = hear(SoundModel::Speech, sound, pace).await?;
        Some(SpeechReadings::new(&readings))
    }

    fn bytes(piece: &SpeechReadings) -> usize {
        piece.bytes()
    }

    /// The readings in the part, speech or not.
    fn join(_: &(), _: &(), pieces: &Pieces<'_, SpeechReadings>) -> Vec<Timed> {
        let (from, to) = pieces.secs();
        timed(pieces.pieces, pieces.rate, Self::per_second(), |t| {
            (from..to).contains(&t)
        })
    }
}
