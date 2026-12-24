//! What the Voice tab's suggestion says for recordings, for scoring it:
//! `voice_fit_score.py` in `../batchi-extras/synth-scenes` reads the output.
//!
//!     cut -f1,2 files.tsv | cargo run --release -p oversample-core \
//!         --example voice_fit -- <seconds of each> <threads>
//!
//! Reads lines of a name, a tab and a path. Writes a line per file: name,
//! seconds, ms of work, then for each People preset voiced seconds, seconds
//! with F1 to F3, median pitch and formant spacing, then the preset suggested
//! from each of them ("-": none).

#[path = "../../src/voice/fit.rs"]
#[allow(dead_code)]
mod fit;
#[path = "../../src/voice/settings.rs"]
#[allow(dead_code)]
mod settings;
/// The two files above are the app's, and take the core crate from here.
mod dsp {
    pub use oversample_core::dsp::voice;
}

use oversample_core::audio::loader;
use oversample_core::dsp::voice::VoiceTrials;
use oversample_core::measure::testing::run;
use settings::VoiceGroup;
use std::io::{BufRead, BufReader};
use std::sync::Mutex;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let max_s: f64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(20.0);
    let threads: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(4);
    let next = Mutex::new(BufReader::new(std::io::stdin()).lines());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let line = next.lock().unwrap().next();
                let Some(Ok(line)) = line else { return };
                if let Some((name, path)) = line.split_once('\t') {
                    println!("{name}\t{}", one(path, max_s));
                }
            });
        }
    });
}

fn one(path: &str, max_s: f64) -> String {
    let audio = std::fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| loader::load_audio(&bytes).map_err(|e| e.to_string()));
    let audio = match audio {
        Ok(a) if a.sample_rate > 0 && !a.samples.is_empty() => a,
        Ok(_) => return "error: empty".to_string(),
        Err(e) => return format!("error: {e}"),
    };
    let rate = audio.sample_rate;
    let len = ((max_s * f64::from(rate)) as usize).min(audio.samples.len());
    let views = [audio.samples[..len].to_vec()];
    let group = VoiceGroup::People;
    let Some(settings) = fit::trials(group) else {
        return "error: no guess for this group".to_string();
    };
    let began = Instant::now();
    let trials = run::<VoiceTrials>(&settings, &(), &views, rate, (0, len as u64));
    let ms = began.elapsed().as_secs_f64() * 1000.0;
    let mut out = format!("{:.2}\t{ms:.0}", len as f64 / f64::from(rate));
    for t in &trials {
        out += &format!(
            "\t{:.3}\t{:.3}\t{:.1}\t{:.1}",
            t.voiced_s,
            t.formants_s,
            t.pitch_median_hz.unwrap_or(0.0),
            t.formant_spacing_hz.unwrap_or(0.0)
        );
    }
    for now in group.presets() {
        let better = fit::better(group, *now, &trials);
        out += &better.map_or("\t-".to_string(), |p| format!("\t{p:?}"));
    }
    out
}
