//! Measures a WAV file for the Garden without the app, for the page in
//! `research/salience/viewer`:
//!
//!   cargo run --release -p oversample-core --example garden_dump -- in.wav out.bin [out.side]
//!
//! The file has, for each piece of 2 s, little-endian: its columns and starts (u32), the
//! levels, the semitones, five f32 for each start (its time from the piece's, strength,
//! place, tonal, band), and its samples at 32 kHz (i16). The second file is only written for a
//! stereo sound: where each level is heard (`Bed::side`), one piece after another.

use oversample_core::audio::source::ChannelView;
use oversample_core::dsp::garden::Beds;
use oversample_core::measure::{testing, Measure};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (from, to, sides) = match &args[..] {
        [_, from, to] => (from, to, None),
        [_, from, to, sides] => (from, to, Some(sides)),
        _ => panic!("usage: garden_dump in.wav out.bin [out.side]"),
    };
    let bytes = std::fs::read(from).expect("can't read the WAV file");
    let audio = oversample_core::audio::loader::load_audio(&bytes).expect("not a sound file");
    let rate = audio.sample_rate;
    let end = audio.samples.len() as u64;
    let views: Vec<Vec<f32>> = Beds::views(&(), ChannelView::Stereo, audio.channels)
        .into_iter()
        .map(|view| audio.source.read_region(view, 0, end as usize))
        .collect();
    let now = std::time::Instant::now();
    let pieces = testing::run::<Beds>(&(), &(), &views, rate, (0, end));
    let secs = end as f64 / f64::from(rate);
    println!(
        "{secs:.1} s of sound in {:.0} ms",
        now.elapsed().as_secs_f64() * 1e3
    );
    if let Some(sides) = sides {
        let all: Vec<u8> = pieces.iter().flat_map(|(_, p)| p.side.clone()).collect();
        if !all.is_empty() {
            assert!(pieces.iter().all(|(_, p)| p.side.len() == p.level.len()));
            std::fs::write(sides, all).expect("can't write");
        }
    }
    let mut out = Vec::new();
    for (span, p) in pieces {
        let begins = span.start as f64 / f64::from(rate);
        out.extend((p.cols as u32).to_le_bytes());
        out.extend((p.starts.len() as u32).to_le_bytes());
        out.extend(&p.level);
        out.extend(&p.keys);
        for s in &p.starts {
            let at = (s.at_s - begins) as f32;
            for v in [at, s.strength, s.place, s.tonal, f32::from(s.band)] {
                out.extend(v.to_le_bytes());
            }
        }
        out.extend(p.wave.iter().flat_map(|v| v.to_le_bytes()));
    }
    std::fs::write(to, out).expect("can't write");
}
