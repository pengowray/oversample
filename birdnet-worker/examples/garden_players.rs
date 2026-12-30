//! Writes which voices and instruments are heard in a WAV file, as the app gives it to
//! the Garden, for `research/salience/who_check.mjs`:
//!
//!   cargo run --release -p birdnet-worker --example garden_players -- in.wav out.tags [out.notes]
//!
//! For each 40 ms there are the `SoundModel::Players.values()` numbers, one byte each. With a
//! third file, that gets the notes: start and end in s, MIDI number and how sure, as 32-bit
//! floats.

use birdnet_worker::sound_models::SoundModels;
use oversample_core::dsp::detected_notes::{notes_in, NoteReadings};
use oversample_core::measure::Span;
use oversample_ipc::sound_models::SoundModel;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, from, to, notes @ ..] = &args[..] else {
        panic!("usage: garden_players in.wav out.tags [out.notes]");
    };
    const FILE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../research/small-models/app/players.onnx"
    );
    let mut models = SoundModels::default();
    models
        .load(SoundModel::Players, &std::fs::read(FILE).unwrap())
        .unwrap();
    let audio = oversample_core::audio::loader::load_audio(&std::fs::read(from).unwrap()).unwrap();
    let secs = audio.samples.len() as f64 / f64::from(audio.sample_rate);
    let windows = secs.ceil() as u32;
    let began = std::time::Instant::now();
    let r = (models.hear(
        SoundModel::Players,
        &audio.samples,
        audio.sample_rate,
        0,
        windows,
        0,
    ))
    .unwrap();
    println!(
        "{windows} windows, {:.0} ms each",
        began.elapsed().as_secs_f64() * 1e3 / f64::from(windows)
    );
    let bytes: Vec<u8> = r.iter().map(|v| (v * 255.0).round() as u8).collect();
    std::fs::write(to, bytes).unwrap();
    let Some(to) = notes.first() else {
        return;
    };
    const NOTES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../research/small-models/app/notes.onnx"
    );
    let model = SoundModel::Notes;
    models.load(model, &std::fs::read(NOTES).unwrap()).unwrap();
    let windows = (secs / model.step_s()).ceil() as u32;
    let r = (models.hear(model, &audio.samples, audio.sample_rate, 0, windows, 0)).unwrap();
    let end = audio.samples.len() as u64;
    let whole = Span {
        start: 0,
        end,
        from: 0,
        to: end,
    };
    let pieces = [(whole, Arc::new(NoteReadings::new(&r)))];
    let found = notes_in(&pieces, audio.sample_rate, model.per_second());
    println!("{} notes", found.len());
    let flat = found
        .iter()
        .flat_map(|n| [n.start_s as f32, n.end_s as f32, f32::from(n.midi), n.sure]);
    std::fs::write(to, flat.flat_map(f32::to_le_bytes).collect::<Vec<u8>>()).unwrap();
}
