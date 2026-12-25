//! Notes and speech sounds, heard by two small networks
//! (`oversample_ipc::sound_models`). They run in a BirdNET worker of their own,
//! and each is a [`Measure`](oversample_core::measure::Measure), so
//! `crate::measure` runs it, keeps its pieces and drops them with the file:
//!
//! - [`NotesHeard`]: the notes, for the Chromagram and the Line drawing.
//! - [`SpeechHeard`]: the speech sounds, for the pitch strip and the Formants box.
//!
//! Ask for one only while [`ready`] is true: a measurement without its network
//! has no result.

mod notes;
mod speech;
mod spoken;
mod strips;
mod worker;

pub use notes::NotesHeard;
pub use speech::SpeechHeard;
pub use spoken::{speech_strip, Spoken, NEAR_S};
pub use strips::{notes_note, notes_strip, while_live};
pub(crate) use worker::hear_live;
pub use worker::{get_ready, ready, trouble, SoundModelsState, SoundModelsStateStoreFields};
