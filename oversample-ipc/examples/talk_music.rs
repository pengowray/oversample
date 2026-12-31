//! How often the Line drawing box takes people for music, and music for people, before and
//! after `moments::tell_apart`:
//!
//!   cargo run --release -p oversample-ipc --example talk_music -- [FOLDER]
//!
//! The folder has ID.f32 (`garden_who` in birdnet-worker/examples) and ID.tags
//! (`garden_players`) for each recording, with IDs such as `read-01`: what is before the `-`
//! is its kind. research/salience/README.md says how to make them.

use oversample_ipc::classifier::V3_STEPS;
use oversample_ipc::moments::{tell_apart, DETAILS, FIRST_MARK, MUSIC, PEOPLE, REGIONS};
use oversample_ipc::sound_models::{SoundModel, MUSIC_AT, SPEECH_AT};
use oversample_ipc::{layers, who};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Values of a step, and of a window with the moment it starts at.
const STEP: usize = DETAILS + layers::STEP_TEXTURES;
const EACH: usize = 1 + who::LEN + V3_STEPS * STEP;

/// The reading of each moment, from the window that has it nearest its middle.
fn readings(bytes: &[u8]) -> BTreeMap<u32, [f32; DETAILS]> {
    let all: Vec<f32> = (bytes.chunks_exact(4))
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    let mut out = BTreeMap::new();
    for window in all.chunks_exact(EACH) {
        for (step, values) in window[1 + who::LEN..].chunks_exact(STEP).enumerate() {
            let off = step.abs_diff(V3_STEPS / 2);
            let m = window[0] as u32 + step as u32;
            if out.get(&m).is_none_or(|&(old, _)| off < old) {
                out.insert(m, (off, values[..DETAILS].try_into().unwrap()));
            }
        }
    }
    out.into_iter().map(|(m, (_, r))| (m, r)).collect()
}

/// Whether the text under the drawing says people, and music (`sounds_like` in
/// src/components/pip/drawing.rs): the largest region, and the largest mark from 0.3.
fn says(r: &[f32; DETAILS]) -> (bool, bool) {
    let largest = |v: &[f32]| (0..v.len()).max_by(|&a, &b| v[a].total_cmp(&v[b])).unwrap();
    let (region, mark) = (largest(&r[..REGIONS]), largest(&r[FIRST_MARK..]));
    match mark {
        _ if r[FIRST_MARK + mark] < 0.3 => (region == PEOPLE, region == MUSIC),
        4 => (true, region == MUSIC),
        6 => (region == PEOPLE, true),
        _ => (region == PEOPLE, region == MUSIC),
    }
}

fn main() {
    let folder = std::env::args().nth(1).map_or_else(
        || {
            let home = std::env::var("HOME").expect("HOME is not set");
            PathBuf::from(home).join(".cache/oversample-research/salience/who")
        },
        PathBuf::from,
    );
    // For each kind: seconds, then people and music before and after.
    let mut kinds: BTreeMap<String, [u32; 5]> = BTreeMap::new();
    for entry in std::fs::read_dir(&folder).unwrap() {
        let path = entry.unwrap().path();
        let tags = std::fs::read(path.with_extension("tags"));
        let (Some("f32"), Ok(tags)) = (path.extension().and_then(|e| e.to_str()), tags) else {
            continue;
        };
        let name = path.file_stem().unwrap().to_string_lossy();
        let kind = name.split('-').next().unwrap().to_string();
        let n = kinds.entry(kind).or_default();
        let heard = readings(&std::fs::read(&path).unwrap());
        let told = |m: u32| {
            let at = ((f64::from(m) + 0.5) / 3.0 * SoundModel::Players.per_second()) as usize;
            let reading = tags.chunks_exact(SoundModel::Players.values()).nth(at)?;
            Some([SPEECH_AT, MUSIC_AT].map(|i| f32::from(reading[i]) / 255.0))
        };
        for second in 0..=heard.keys().max().map_or(0, |m| m / 3) {
            let of_second: Vec<_> = (second * 3..second * 3 + 3)
                .filter_map(|m| Some((m, *heard.get(&m)?)))
                .filter(|(_, r)| r[..REGIONS].iter().sum::<f32>() > 0.0)
                .collect();
            if of_second.is_empty() {
                continue;
            }
            let mean = |f: &dyn Fn(u32, &[f32; DETAILS]) -> [f32; DETAILS]| {
                let all: Vec<_> = of_second.iter().map(|(m, r)| f(*m, r)).collect();
                std::array::from_fn(|i| all.iter().map(|r| r[i]).sum::<f32>() / all.len() as f32)
            };
            let before = says(&mean(&|_, r| *r));
            let after = says(&mean(&|m, r| {
                told(m).map_or(*r, |[speech, music]| tell_apart(r, speech, music))
            }));
            let new = [true, before.0, before.1, after.0, after.1];
            n.iter_mut().zip(new).for_each(|(n, on)| *n += u32::from(on));
        }
    }
    println!("{:12} seconds   people         music", "");
    for (kind, [all, a, b, c, d]) in kinds {
        let share = |n: u32| 100 * n / all.max(1);
        println!(
            "{kind:12} {all:7}   {:3}% -> {:3}%   {:3}% -> {:3}%",
            share(a),
            share(c),
            share(b),
            share(d)
        );
    }
}
