//! Measure pitch, formants and voice summary measures of one recording.
//!
//! Prints one JSON object: the file, the settings used, the summary, jitter
//! and shimmer, the times of the syllables and pauses, and every frame (time,
//! level, f0, voicing, hnr, formants as [Hz, bandwidth] pairs, centroid,
//! tilt). The whole file is measured, as the loader's mono
//! mix (the channels averaged). Silence is judged against the loudest frame
//! of the whole file; `params.reference_level_db` in the output is that
//! level. A file that cannot be read or decoded gives
//! `{"path": ..., "error": ...}` and exit code 1.
//!
//! The pauses are found by loudness and pitch. With `--speech FILE` (the
//! weights, `research/silero-vad/silero-vad-6.3-16k.bin`) they come from the
//! speech network when the voice is speech, as in the app. `pauses_by` in the
//! output is the one used.
//!
//! Not part of the shipping app: for scripts that measure synthetic scenes.
//!
//! Build: `cargo build --release -p oversample-core --example voice_measure`
//! Run:   `target/release/examples/voice_measure file.wav --ceiling 5000 \
//!         --f0-min 75 --f0-max 500 --formants 5 --formant-f0-limit 350`
//!
//! The gates against wrong marks take their defaults unless set:
//! `--min-voiced-hnr DB`, `--formant-max-bw HZ`, `--tail-drop DB`,
//! `--tail-rise DB`, `--bridge FRAMES`, `--pitch-tail-drop DB`,
//! `--pitch-tail-rise DB`, `--above-range-margin R`, `--above-range-multiples N`,
//! `--harmonic-min-db DB`, `--formant-min-harmonics N` (see `VoiceParams`).
//! `--no-gates` turns them all off.
//! `--frame S`, `--hop S` and `--min-pause S` set those lengths in seconds.
//! `--scale F` starts from `VoiceParams::default().scaled(F)`; give it before
//! other options.

use oversample_core::audio::loader;
use oversample_core::dsp::voice::{
    analyze_voice, summarize_voice, voice_cycles, voice_rhythm, PausesBy, Speech, SpeechModel,
    VoiceParams,
};
use serde_json::{json, Value};

const USAGE: &str = "usage: voice_measure <audio file> [--ceiling HZ] [--f0-min HZ] \
                     [--f0-max HZ] [--formants N] [--formant-f0-limit HZ] \
                     [--min-voiced-hnr DB] [--formant-max-bw HZ] [--tail-drop DB] \
                     [--tail-rise DB] [--bridge FRAMES] [--pitch-tail-drop DB] \
                     [--pitch-tail-rise DB] [--above-range-margin R] \
                     [--above-range-multiples N] [--harmonic-min-db DB] \
                     [--formant-min-harmonics N] [--no-gates] \
                     [--frame S] [--hop S] [--min-pause S] [--scale F] [--speech FILE]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, params, speech) = match parse_args(&args) {
        Ok(x) => x,
        Err(msg) => {
            eprintln!("{msg}\n{USAGE}");
            std::process::exit(2);
        }
    };
    match measure(&path, &params, speech.as_deref()) {
        Ok(v) => println!("{v}"),
        Err(e) => {
            println!("{}", json!({ "path": path, "error": e }));
            std::process::exit(1);
        }
    }
}

fn parse_args(args: &[String]) -> Result<(String, VoiceParams, Option<String>), String> {
    let mut params = VoiceParams::default();
    let mut path = None;
    let mut speech = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .ok_or_else(|| format!("{name} needs a value"))
                .and_then(|v| {
                    v.parse::<f64>()
                        .map_err(|_| format!("{name}: not a number: {v}"))
                })
        };
        match a.as_str() {
            "--ceiling" => params.formant_ceiling_hz = value(a)? as f32,
            "--f0-min" => params.f0_min_hz = value(a)? as f32,
            "--f0-max" => params.f0_max_hz = value(a)? as f32,
            "--formants" => params.max_formants = value(a)? as usize,
            "--formant-f0-limit" => params.formant_f0_limit_hz = value(a)? as f32,
            "--scale" => params = VoiceParams::default().scaled(value(a)? as f32),
            "--min-voiced-hnr" => params.min_voiced_hnr_db = value(a)? as f32,
            "--formant-max-bw" => params.formant_max_bandwidth_hz = value(a)? as f32,
            "--tail-drop" => params.formant_tail_drop_db = value(a)? as f32,
            "--tail-rise" => params.formant_tail_rise_db = value(a)? as f32,
            "--bridge" => params.voiced_bridge_frames = value(a)? as usize,
            "--pitch-tail-drop" => params.pitch_tail_drop_db = value(a)? as f32,
            "--pitch-tail-rise" => params.pitch_tail_rise_db = value(a)? as f32,
            "--above-range-margin" => params.above_range_margin = value(a)? as f32,
            "--above-range-multiples" => params.above_range_multiples = value(a)? as usize,
            "--harmonic-min-db" => params.harmonic_min_db = value(a)? as f32,
            "--formant-min-harmonics" => params.formant_min_harmonics = value(a)? as usize,
            "--frame" => params.frame_s = value(a)? as f32,
            "--hop" => params.hop_s = value(a)? as f32,
            "--min-pause" => params.min_pause_s = value(a)? as f32,
            "--no-gates" => {
                params.min_voiced_hnr_db = -1e6;
                params.formant_max_bandwidth_hz = 1e6;
                params.formant_tail_drop_db = 1e6;
                params.voiced_bridge_frames = 0;
                params.pitch_tail_drop_db = 1e6;
                params.above_range_margin = -1.0;
                params.formant_min_harmonics = 0;
            }
            "--speech" => speech = Some(it.next().ok_or("--speech needs a file")?.clone()),
            "-h" | "--help" => return Err(String::new()),
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            s if path.is_none() => path = Some(s.to_string()),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    let path = path.ok_or_else(|| "no audio file given".to_string())?;
    Ok((path, params, speech))
}

fn measure(path: &str, params: &VoiceParams, speech: Option<&str>) -> Result<Value, String> {
    let model = speech
        .map(|file| {
            let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            SpeechModel::from_bytes(&bytes).ok_or_else(|| format!("{file}: not the weights"))
        })
        .transpose()?;
    let bytes = std::fs::read(path).map_err(|e| format!("read: {e}"))?;
    let audio = loader::load_audio(&bytes).map_err(|e| e.to_string())?;
    drop(bytes);
    if audio.sample_rate == 0 || audio.samples.is_empty() {
        return Err("no audio decoded".into());
    }
    let track = analyze_voice(&audio.samples, audio.sample_rate, params);
    let speech = model.map(|m| Speech::measure(&m, &audio.samples, audio.sample_rate));
    let rhythm = voice_rhythm(&track, speech.as_ref());
    let summary = summarize_voice(&track, &rhythm);
    let cycles = voice_cycles(&audio.samples, audio.sample_rate, &track);
    let frames: Vec<Value> = track
        .frames
        .iter()
        .map(|f| {
            json!({
                "t": round(f.time_s, 5),
                "level_db": round(f.level_db as f64, 2),
                "f0": f.f0_hz.map(|v| round(v as f64, 2)),
                "voicing": round(f.voicing as f64, 3),
                "hnr_db": f.hnr_db.map(|v| round(v as f64, 2)),
                "formants": f
                    .formants
                    .iter()
                    .map(|x| json!([round(x.freq_hz as f64, 1), round(x.bandwidth_hz as f64, 1)]))
                    .collect::<Vec<_>>(),
                "centroid_hz": f.centroid_hz.map(|v| round(v as f64, 1)),
                "tilt_db_per_octave": f.tilt_db_per_octave.map(|v| round(v as f64, 2)),
                "harmonics": f.harmonics,
                "h1_h2_db": f.h1_h2_db.map(|v| round(v as f64, 2)),
            })
        })
        .collect();
    Ok(json!({
        "path": path,
        "sample_rate": audio.sample_rate,
        "channels": audio.channels,
        "analysis_rate": track.analysis_rate,
        "lpc_order": track.lpc_order,
        "hop_s": track.hop_s,
        "params": track.params,
        "summary": summary,
        "cycles": {
            "followed": cycles.followed,
            "measured": cycles.measured,
            "measured_shimmer": cycles.measured_shimmer,
            "jitter": cycles.jitter,
            "shimmer": cycles.shimmer,
        },
        "pauses_by": match rhythm.pauses_by {
            PausesBy::Loudness => "loudness",
            PausesBy::Speech => "speech",
        },
        "span_s": rhythm.span_s,
        "syllables_s": rhythm.syllables_s,
        "pauses_s": rhythm.pauses_s,
        "frames": frames,
    }))
}

fn round(x: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (x * k).round() / k
}
