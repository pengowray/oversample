//! The notes in a part of the sound.

use super::worker::{cut, hear};
use crate::dsp::detected_notes::{notes_in, Detected, NoteReadings};
use oversample_core::measure::{Cut, Measure, Pace, PieceSound, Pieces};
use oversample_ipc::sound_models::SoundModel;

/// The network's readings, and the notes found in them.
pub struct NotesHeard;

impl Measure for NotesHeard {
    const NAME: &'static str = "notes heard";
    type Settings = ();
    type Join = ();
    type Piece = NoteReadings;
    type Out = Vec<Detected>;

    /// 3.3 s.
    fn cut(_: &(), rate: u32, _: u64) -> Cut {
        cut(SoundModel::Notes, 2, rate)
    }

    async fn piece(_: &(), sound: &PieceSound<'_>, pace: &impl Pace) -> Option<NoteReadings> {
        let readings = hear(SoundModel::Notes, sound, pace).await?;
        Some(NoteReadings::new(&readings))
    }

    fn bytes(piece: &NoteReadings) -> usize {
        piece.bytes()
    }

    /// Notes that sound in the part. A note that began before the first piece
    /// is missing.
    fn join(_: &(), _: &(), pieces: &Pieces<'_, NoteReadings>) -> Vec<Detected> {
        let (from_s, to_s) = pieces.secs();
        let mut notes = notes_in(pieces.pieces, pieces.rate, SoundModel::Notes.per_second());
        notes.retain(|n| n.start_s < to_s && n.end_s > from_s);
        notes
    }
}
