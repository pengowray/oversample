//! Notes, speech sounds, instruments and beats, heard by small networks
//! (`oversample_ipc::sound_models`). They run in a BirdNET worker of their own,
//! and each is a [`Measure`](oversample_core::measure::Measure), so
//! `crate::measure` runs it, keeps its pieces and drops them with the file:
//!
//! - [`NotesHeard`]: the notes, for the Chromagram and the Line drawing.
//! - [`SpeechHeard`]: the speech sounds, for the pitch strip and the Formants box.
//! - [`PlayersHeard`]: the voices and instruments, for the Garden.
//! - [`BarsHeard`]: beats and the first beat of each bar, for the Line drawing. Its
//!   network is a download ([`bars`]). Without it, aubio finds beats (`crate::beats`).
//!
//! Ask for one only while [`ready`] is true: a measurement without its network
//! has no result.

pub mod bars;
mod notes;
mod players;
mod speech;
mod spoken;
mod strips;
mod worker;

pub use bars::BarsHeard;
pub use notes::NotesHeard;
pub use players::PlayersHeard;
pub use speech::SpeechHeard;
pub use spoken::{speech_strip, Spoken, NEAR_S};
pub use strips::{notes_note, notes_strip, while_live};
pub(crate) use worker::hear_live;
pub use worker::{
    get_ready, ready, trouble, SoundModelsState, SoundModelsStateStoreFields, Status,
};
