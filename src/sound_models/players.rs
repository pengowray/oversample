//! The voices and instruments in the sound, for the Garden box.

use super::worker::{cut, hear};
use oversample_core::measure::{Cut, Measure, Pace, PieceSound, Pieces};
use oversample_ipc::sound_models::SoundModel;

/// What the network gives for each 1/25 s, each number as 0 to 255
/// ([`SoundModel::Players`]).
pub struct PlayersHeard;

/// Readings from 0 to 1 as bytes.
pub fn as_bytes(readings: &[f32]) -> Vec<u8> {
    let byte = |v: &f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    readings.iter().map(byte).collect()
}

impl Measure for PlayersHeard {
    const NAME: &'static str = "voices and instruments";
    type Settings = ();
    type Join = ();
    type Piece = Vec<u8>;
    type Out = ();

    /// 2 s, as a piece of the Garden's levels.
    fn cut(_: &(), rate: u32, _: u64) -> Cut {
        cut(SoundModel::Players, 2, rate)
    }

    async fn piece(_: &(), sound: &PieceSound<'_>, pace: &impl Pace) -> Option<Vec<u8>> {
        Some(as_bytes(&hear(SoundModel::Players, sound, pace).await?))
    }

    fn bytes(piece: &Vec<u8>) -> usize {
        piece.len()
    }

    /// Only its pieces are used.
    fn join(_: &(), _: &(), _: &Pieces<'_, Vec<u8>>) {}
}
