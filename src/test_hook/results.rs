//! `window.__oversample_results()`: what the readings of a whole recording
//! gave for the open file, as JSON: the levels, envelopes and overview
//! columns of `level_pass`, the low-gain stretches, the noise scan, and the
//! in-built detector's calls.
//!
//! Each result is given as a hash of every bit of it, so that two builds, or a
//! file in memory and the same one streamed, can be compared exactly. A result
//! that is not there is null. For `e2e/scan_results.spec.ts` and
//! `scripts/scan-results.mjs`.

use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use serde_json::{json, Value};
use std::fmt::{self, Write};
use wasm_bindgen::prelude::*;

/// FNV-1a, 64 bits.
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

impl Write for Hash {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.bytes(s.as_bytes());
        Ok(())
    }
}

/// The hash of `x` written out. Rust writes a number with the digits that
/// tell it from every other one, so equal hashes mean equal bits.
fn hash(x: &impl fmt::Debug) -> String {
    let mut h = Hash::new();
    let _ = write!(h, "{x:?}");
    format!("{:016x}", h.0)
}

fn hash_floats<'a>(rows: impl Iterator<Item = &'a [f32]>) -> String {
    let mut h = Hash::new();
    for v in rows.flatten() {
        h.bytes(&v.to_bits().to_le_bytes());
    }
    format!("{:016x}", h.0)
}

type Source = std::sync::Arc<dyn oversample_core::audio::source::AudioSource>;

fn levels(file: u64, rate: u32, source: &Source) -> Value {
    let Some(l) = crate::level_pass::levels(file, rate, source) else {
        return Value::Null;
    };
    json!({
        "done": l.done,
        "framesRead": l.frames_read,
        "missing": l.missing,
        "channels": l.channels.iter().map(hash).collect::<Vec<_>>(),
        "mono": hash(&l.mono),
        "stereoPeaks": hash(&l.stereo_peaks),
        "peak": l.mono.as_ref().map(|m| m.raw_peak()),
        "ms": l.elapsed_ms,
    })
}

fn waves(file: u64, rate: u32, source: &Source) -> Value {
    let Some(w) = crate::level_pass::waves(file, rate, source) else {
        return Value::Null;
    };
    json!({
        "mono": hash(&w.mono),
        "channels": w.channels.iter().map(hash).collect::<Vec<_>>(),
        "difference": w.difference.as_ref().map(hash),
        "stereo": w.stereo.iter().map(|(v, e)| format!("{v:?} {}", hash(e))).collect::<Vec<_>>(),
    })
}

fn columns(file: u64, rate: u32, source: &Source) -> Value {
    crate::level_pass::with_overview_columns(file, rate, source, |view, c| {
        json!({
            "view": format!("{view:?}"),
            "columns": c.cols(),
            "done": c.done(),
            "hash": hash_floats(c.mags().iter().map(Vec::as_slice)),
        })
    })
    .map_or(Value::Null, Value::from)
}

fn results(state: AppState) -> Option<Value> {
    let index = state.library.current_index().get()?;
    let (file, rate, source, image, peak, float_file) = state.library.files().with(|files| {
        let f = files.get(index)?;
        let image = f.overview_image.as_ref().map(|i| {
            let mut h = Hash::new();
            h.bytes(&i.pixels);
            format!("{}x{} {:016x}", i.width, i.height, h.0)
        });
        Some((
            f.id,
            f.audio.sample_rate,
            f.audio.source.clone(),
            image,
            f.cached_full_peak_db,
            crate::low_gain_scan::applies(f),
        ))
    })?;
    let channels = crate::channel_choice::measured(state, file);
    let low_gain = crate::low_gain_scan::result(state, file);
    let noise = crate::classifier::noise_scan::events(channels, rate);
    let digital = crate::classifier::noise_scan::digital(channels, rate);
    let detected = (state.detected_on() == Some(file)).then(|| {
        let d = state.call_detection;
        json!({
            "calls": d.detected().with(|c| c.len()),
            "hash": d.detected().with(|c| hash(c)),
            "trains": d.trains().with(|t| hash(t)),
            "band": format!("{:?}", d.band_hz().get()),
            "top": format!("{:?}", d.content_top_hz().get()),
        })
    });
    Some(json!({
        "rate": rate,
        "fullPeakDb": peak,
        "floatFile": float_file,
        "levels": levels(file, rate, &source),
        "waves": waves(file, rate, &source),
        "columns": columns(file, rate, &source),
        "overviewImage": image,
        "lowGain": low_gain.map(|each| {
            json!({
                "stretches": each
                    .iter()
                    .map(|c| c.stretches.as_ref().map(Vec::len))
                    .collect::<Vec<_>>(),
                "hash": hash(&each),
            })
        }),
        "noise": noise.map(|n| json!({ "events": n.len(), "hash": hash(&n) })),
        "digital": digital.map(|d| json!({ "events": d.len(), "hash": hash(&d) })),
        "detected": detected,
    }))
}

pub(super) fn install(state: AppState, window: &web_sys::Window) {
    let cb = Closure::wrap(Box::new(move || -> String {
        untrack(|| results(state))
            .unwrap_or(Value::Null)
            .to_string()
    }) as Box<dyn Fn() -> String>);
    let _ = js_sys::Reflect::set(
        window,
        &JsValue::from_str("__oversample_results"),
        cb.as_ref(),
    );
    cb.forget(); // keep the closure alive for the page lifetime
}
