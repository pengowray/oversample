//! Writes the voice and the speech sounds in a WAV file, as the app gives them to the
//! Garden (`oversample_core::dsp::garden_voice`), for the research page and for tests:
//!
//!   cargo run --release -p birdnet-worker --example garden_speech -- in.wav out.voice
//!
//! 32-bit floats: the number of readings, `VALUES` for each, then three times for each
//! syllable.

use birdnet_worker::sound_models::SoundModels;
use oversample_core::dsp::garden_voice::{told, VALUES};
use oversample_core::dsp::speech_sounds::{timed, SpeechReadings};
use oversample_core::dsp::voice::{analyze_voice, VoiceParams};
use oversample_core::measure::Span;
use oversample_ipc::sound_models::SoundModel;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, from, to] = &args[..] else {
        panic!("usage: garden_speech in.wav out.voice");
    };
    const FILE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../research/small-models/app/speech.onnx"
    );
    let model = SoundModel::Speech;
    let mut models = SoundModels::default();
    models.load(model, &std::fs::read(FILE).unwrap()).unwrap();
    let audio = oversample_core::audio::loader::load_audio(&std::fs::read(from).unwrap()).unwrap();
    let (samples, rate) = (&audio.samples, audio.sample_rate);
    let secs = samples.len() as f64 / f64::from(rate);
    let began = std::time::Instant::now();
    let params = VoiceParams::default();
    let track = analyze_voice(samples, rate, &params);
    let voice_ms = began.elapsed().as_secs_f64() * 1e3 / secs;
    let windows = (secs / model.step_s()).ceil() as u32;
    let r = (models.hear(model, samples, rate, 0, windows, 0)).unwrap();
    let end = samples.len() as u64;
    let whole = Span {
        start: 0,
        end,
        from: 0,
        to: end,
    };
    let sounds = timed(
        &[(whole, Arc::new(SpeechReadings::new(&r)))],
        rate,
        model.per_second(),
        |_| true,
    );
    let told = told(track.frames, &params, 1.0, &sounds, (0.0, secs));
    let count = told.readings.len() / VALUES;
    println!(
        "{count} readings, {} syllables, the voice took {voice_ms:.1} ms for each second",
        told.syllables.len()
    );
    let all = std::iter::once(count as f32)
        .chain(told.readings)
        .chain(told.syllables.into_iter().flatten());
    std::fs::write(to, all.flat_map(f32::to_le_bytes).collect::<Vec<u8>>()).unwrap();
}
