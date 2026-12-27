//! Writes what BirdNET+ V3.0 hears in a WAV file as the app gives it to the Garden, for
//! `research/salience/viewer` and the tests of `js/garden/listen.js`:
//!
//!   BIRDNET_V3_MODEL=... cargo run --release -p birdnet-worker --example garden_who -- \
//!     in.wav out.f32
//!
//! The WAV file must be at 32 kHz. For each window of 3 s, one every 5/3 s, there are f32
//! values, little-endian: the moment it starts at (3 a second), `oversample_ipc::who::LEN`
//! values, and for each of its 9 steps the values of `moments::Table::details` and
//! `layers::STEP_TEXTURES` textures.

use oversample_ipc::classifier::{V3_EMBEDDING_LEN, V3_STEPS};
use oversample_ipc::{layers, moments, who};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, from, to] = &args[..] else {
        panic!("usage: garden_who in.wav out.f32");
    };
    let model = std::env::var("BIRDNET_V3_MODEL").expect("BIRDNET_V3_MODEL is not set");
    let model = birdnet_worker::v3::Model::load(&std::fs::read(model).unwrap()).unwrap();
    let table = moments::Table::parse(include_bytes!(
        "../../research/latent-decode/v3-moments.bin"
    ))
    .unwrap();
    let audio =
        oversample_core::audio::loader::load_audio(&std::fs::read(from).unwrap()).unwrap();
    assert_eq!(audio.sample_rate, 32_000);
    let x = &audio.samples[..];
    // As `window_at_end` in src/classifier/moments.rs.
    let last = ((x.len() as f64 / 32_000.0 - 3.0) * 3.0 - 0.03).ceil().max(0.0) as usize;
    let mut out: Vec<f32> = Vec::new();
    let starts = (0..last).step_by(5).chain([last]);
    for m in starts {
        let at = m * 32_000 / 3;
        let mut window = x[at..x.len().min(at + 96_000)].to_vec();
        window.resize(96_000, 0.0);
        let heard = model.run_steps(&window, true).unwrap();
        out.push(m as f32);
        out.extend(heard.who.unwrap());
        for k in 0..V3_STEPS {
            let reading = &heard.steps[k * V3_EMBEDDING_LEN..][..V3_EMBEDDING_LEN];
            let details = table.place(k, reading).map(|p| table.details(&p));
            out.extend(details.unwrap_or([0.0; moments::DETAILS]));
            out.extend(&heard.layers.textures[k * layers::STEP_TEXTURES..][..layers::STEP_TEXTURES]);
        }
    }
    let each = 1 + who::LEN + V3_STEPS * (moments::DETAILS + layers::STEP_TEXTURES);
    println!("{} windows of {each} values", out.len() / each);
    let bytes: Vec<u8> = out.iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(to, bytes).unwrap();
}
