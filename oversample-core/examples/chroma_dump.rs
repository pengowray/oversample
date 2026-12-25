//! Writes the Chromagram's picture of a recording:
//! `cargo run --release -p oversample-core --example chroma_dump -- <recording>
//! <picture.ppm> [first octave] [octaves] [12]`. Without octaves, those with
//! notes are drawn. With 12, the rows are the 12 note names. A name that ends in `.f32` gets the levels in place of the
//! picture: the number of rows and columns as `u32`, then each row's levels in
//! dB as `f32`, the lowest row first, all little-endian.

use oversample_core::canvas::note_picture::{note_picture, NoteColours, NoteLayout, NoteLook};
use oversample_core::dsp::note_survey::{self, Survey};
use oversample_core::dsp::notes::{octaves_below_nyquist, NotePlan, SILENT_DB};
use std::io::Write;

const HOP: usize = 512;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("the recording can't be read");
    let audio = oversample_core::audio::loader::load_audio(&bytes).expect("not a known format");
    let number = |i: usize, or| args.get(i).map_or(or, |a| a.parse().expect("not a number"));
    let cols = audio.samples.len() / HOP;

    let there = octaves_below_nyquist(audio.sample_rate);
    let began = std::time::Instant::now();
    let plan = Survey::plan(audio.sample_rate);
    let mut survey = Survey::new(audio.sample_rate);
    for place in note_survey::places(audio.samples.len()) {
        let read = plan.samples_for(place.start, place.len(), audio.samples.len());
        let part = audio.samples[read.clone()].to_vec();
        survey.add_pitches(&part);
        let start = place.start * note_survey::HOP - read.start;
        let levels = plan.run(part, start, place.len()).into_picture();
        survey.add_levels(&levels, place.len());
    }
    let cents = survey.tuning();
    let lowest = if audio.sample_rate > 100_000 { 8 } else { 1 };
    let octaves = survey.octaves(lowest..there).unwrap_or(lowest..there);
    let ms = began.elapsed().as_secs_f64() * 1e3;
    eprintln!("survey: {cents:+} cents, octaves {octaves:?}, {ms:.0} ms");
    if args.len() < 3 {
        return;
    }

    let began = std::time::Instant::now();
    let plan = NotePlan::new(audio.sample_rate, HOP, cents);
    let levels = plan.run(audio.samples.to_vec(), 0, cols).into_picture();
    let ms = began.elapsed().as_secs_f64() * 1e3;
    eprintln!("{cols} columns: {:.1} ms for 256", ms * 256.0 / cols as f64);

    if args[2].ends_with(".f32") {
        let mut out: Vec<u8> = Vec::new();
        for n in [levels.len() / cols, cols] {
            out.extend((n as u32).to_le_bytes());
        }
        for level in levels.chunks_exact(cols).rev().flatten() {
            out.extend(level.to_le_bytes());
        }
        std::fs::write(&args[2], out).expect("the levels can't be written");
        return;
    }

    let first_octave = number(3, octaves.start);
    let look = NoteLook {
        layout: match number(5, 0) {
            12 => NoteLayout::TwelveNotes,
            _ => NoteLayout::PianoRoll,
        },
        colours: NoteColours::Name,
        first_octave,
        octaves: number(4, octaves.len()).min(there - first_octave),
        cents,
        floor_db: -35.0,
        gamma: 1.0,
        overtones_db: -12.0,
    };
    let loudest = levels.iter().copied().fold(SILENT_DB, f32::max);
    let picture = note_picture(
        &levels,
        cols,
        HOP as f64 / f64::from(audio.sample_rate),
        &vec![loudest; cols],
        &look,
    );
    let mut out = std::fs::File::create(&args[2]).expect("the picture can't be written");
    write!(out, "P6 {cols} {} 255\n", look.rows()).unwrap();
    let rgb: Vec<u8> = picture.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    out.write_all(&rgb).unwrap();
}
