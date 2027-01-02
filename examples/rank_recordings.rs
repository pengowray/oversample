//! The species that the Calls tab lists for recordings, for
//! `research/call-figures/against_batty.py`:
//!
//!   cargo run --profile quick --example rank_recordings -- sweden folder > ranks.jsonl
//!
//! For each WAV file, a line of JSON: the calls found, and the region's species for the
//! call that the app compares with the bat book ("whole file"), closest first. "each"
//! has the first 5 species for every bat call, and "passes" those for each bat pass
//! (calls with less than [`PASS_GAP_S`] between them), for `research/call-figures/by_call.py`.

use oversample::bat_book::types::BatBookRegion;
use oversample::call_figures::{book, index_shown};
use oversample::dsp::call_shape::sequence::counted;
use oversample::dsp::call_shape::{calls_in, CallFigures, CallSettings};
use oversample_core::audio::{loader, source::ChannelView};
use oversample_core::dsp::call_detect::{scan_params_for, CallScanParams, SearchSettings};
use oversample_core::dsp::pulse_find::PulseBand;
use serde_json::{json, Value};

fn calls(path: &std::path::Path) -> Result<(u32, Vec<CallFigures>), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let audio = loader::load_audio(&bytes)?;
    let rate = audio.sample_rate;
    let frames = (audio.duration_secs * f64::from(rate)).ceil() as usize;
    let samples = audio.source.read_region(ChannelView::Channel(0), 0, frames);
    let params = scan_params_for(&samples, rate, false, &CallScanParams::default());
    let seen = PulseBand {
        lo_hz: 10_000.0,
        hi_hz: rate as f32 / 2.0,
    };
    let settings = CallSettings::new(SearchSettings::new(&params), seen, rate);
    let mut calls = calls_in(samples, rate, &settings);
    // As the tab: other sounds are listed only when there is no bat call.
    if calls.iter().any(CallFigures::is_bat_call) {
        calls.retain(|c| !c.is_other());
    }
    Ok((rate, calls))
}

/// Every bat call, compared with the species alone.
fn each(calls: &[CallFigures], species: &[book::Candidate]) -> Vec<Value> {
    let counted = counted(calls);
    let bats = calls
        .iter()
        .zip(counted)
        .filter(|(_, is_counted)| *is_counted);
    bats.map(|(c, _)| {
        let fits = match book::has_typical(c) {
            true => book::ranked(c, species),
            false => Vec::new(),
        };
        let first = fits.iter().take(5);
        json!({
            "start_s": c.start_s,
            "end_s": c.end_s,
            "peak_hz": c.peak_hz,
            "over_noise_db": c.over_noise_db,
            "ends_in_noise": c.ends_in_noise,
            "ranked": first.map(|f| &f.species.scientific_name).collect::<Vec<_>>(),
        })
    })
    .collect()
}

/// Usual in surveys: a longer silence starts a new pass.
const PASS_GAP_S: f64 = 1.0;

/// Each pass as if it were a recording of its own.
fn passes(calls: &[CallFigures], species: &[book::Candidate]) -> Vec<Value> {
    let counted = counted(calls);
    let bats = calls
        .iter()
        .zip(counted)
        .filter(|(_, is_counted)| *is_counted);
    let bats: Vec<CallFigures> = bats.map(|(c, _)| c.clone()).collect();
    let passes = bats.chunk_by(|a, b| b.start_s - a.end_s < PASS_GAP_S);
    passes
        .map(|pass| {
            let call = index_shown(pass, None, |_| true).map(|i| &pass[i]);
            let call = call.filter(|c| book::has_typical(c));
            let fits = call.map_or(Vec::new(), |c| book::ranked(c, species));
            let first = fits.iter().take(5);
            json!({
                "start_s": pass[0].start_s,
                "end_s": pass[pass.len() - 1].end_s,
                "calls": pass.len(),
                "ranked": first.map(|f| &f.species.scientific_name).collect::<Vec<_>>(),
            })
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [key, folder] = &args[..] else {
        panic!("usage: rank_recordings region folder");
    };
    let region = BatBookRegion::ALL.iter().find(|r| r.key() == key);
    let species = book::species_of(*region.expect("no such region"));
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .collect();
    files.sort();
    for path in files {
        let (rate, calls) = match calls(&path) {
            Ok(found) => found,
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                continue;
            }
        };
        let bats = calls.iter().filter(|c| c.is_bat_call()).count();
        let call = index_shown(&calls, None, |_| true).map(|i| &calls[i]);
        let call = call.filter(|c| book::has_typical(c));
        let ranked = call.map_or(Vec::new(), |c| book::ranked(c, &species));
        let names = ranked.iter().map(|f| &f.species.scientific_name);
        let close = ranked.iter().filter(|f| f.is_close()).count();
        println!(
            "{}",
            json!({
                "file": path.file_name().unwrap().to_string_lossy(),
                "rate": rate,
                "bat_calls": bats,
                "calls": calls.len(),
                "call": call,
                "ranked": names.collect::<Vec<_>>(),
                "close": close,
                "each": each(&calls, &species),
                "passes": passes(&calls, &species),
            })
        );
    }
}
