//! The species that the Calls tab lists for recordings, for
//! `research/call-figures/against_batty.py`:
//!
//!   cargo run --profile quick --example rank_recordings -- sweden folder > ranks.jsonl
//!
//! For each WAV file, a line of JSON: the calls found, and the region's species for the
//! call that the app compares with the bat book ("whole file"), closest first.

use oversample::bat_book::types::BatBookRegion;
use oversample::call_figures::{book, index_shown};
use oversample::dsp::call_shape::{calls_in, CallFigures, CallSettings};
use oversample_core::audio::{loader, source::ChannelView};
use oversample_core::dsp::call_detect::{scan_params_for, CallScanParams, SearchSettings};
use oversample_core::dsp::pulse_find::PulseBand;
use serde_json::json;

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
            })
        );
    }
}
