//! Writes the Chromagram's picture of a recording:
//! `cargo run --release -p oversample-core --example chroma_dump -- <recording>
//! <picture.ppm> [first octave] [octaves] [12]`. With 12, the rows are the 12
//! note names.

use oversample_core::canvas::note_picture::{note_picture, NoteColours, NoteLayout, NoteLook};
use oversample_core::dsp::notes::{octaves_below_nyquist, NotePlan, SILENT_DB};
use std::io::Write;

const HOP: usize = 512;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("the recording can't be read");
    let audio = oversample_core::audio::loader::load_audio(&bytes).expect("not a known format");
    let number = |i: usize, or| args.get(i).map_or(or, |a| a.parse().expect("not a number"));
    let cols = audio.samples.len() / HOP;

    let began = std::time::Instant::now();
    let plan = NotePlan::new(audio.sample_rate, HOP);
    let levels = plan.run(audio.samples.to_vec(), 0, cols).into_picture();
    let ms = began.elapsed().as_secs_f64() * 1e3;
    eprintln!("{cols} columns: {:.1} ms for 256", ms * 256.0 / cols as f64);

    let first_octave = number(3, 1);
    let look = NoteLook {
        layout: match number(5, 0) {
            12 => NoteLayout::TwelveNotes,
            _ => NoteLayout::PianoRoll,
        },
        colours: NoteColours::Name,
        first_octave,
        octaves: number(4, 7).min(octaves_below_nyquist(audio.sample_rate) - first_octave),
        floor_db: -35.0,
        gamma: 1.0,
    };
    let loudest = levels.iter().copied().fold(SILENT_DB, f32::max);
    let picture = note_picture(&levels, cols, &vec![loudest; cols], &look);
    let mut out = std::fs::File::create(&args[2]).expect("the picture can't be written");
    write!(out, "P6 {cols} {} 255\n", look.rows()).unwrap();
    let rgb: Vec<u8> = picture.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    out.write_all(&rgb).unwrap();
}
