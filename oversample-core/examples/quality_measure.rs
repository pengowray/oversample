//! Measure the audio quality of recordings, for ranking search results.
//!
//! Reads file paths from stdin, one per line, and prints one JSON line per
//! file to stdout, flushed after each, so a script can keep one process open
//! and send it paths as it downloads them. A file that cannot be read or
//! decoded gives `{"path": ..., "format": ..., "error": ...}`, and a panic
//! while measuring one file is reported the same way.
//!
//! Every measurement uses the loader's mono mix (the channels averaged),
//! except `true_peak_db` (the highest channel) and `effective_bits` (the
//! first channel). Only the first [`MAX_SECONDS`] are measured; `len_s` and
//! `kbps` are for the whole file, and `truncated` says when it was cut.
//!
//! Files at 96 kHz or more (after a time expansion the file's header states)
//! are scanned for bat calls with the app's call detector; see the `calls`
//! module for the `call*` fields.
//!
//! Not part of the shipping app: used by
//! `batchi-extras/talking-clips/score_all.py`.
//!
//! Build: `cargo build --release -p oversample-core --example quality_measure`
//! Run:   `ls *.wav | target/release/examples/quality_measure`

use oversample_core::audio::loader;
use oversample_core::audio::source::ChannelView;
use oversample_core::dsp::noise_events::{scan_noise, NoiseKind};
use oversample_core::dsp::{bit_analysis, true_peak, wsnr};
use oversample_core::types::{AudioData, AudioFormat};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::time::Instant;

/// Only this much of each recording is measured.
const MAX_SECONDS: f64 = 600.0;

/// Window for the `p95_db` and `p10_db` levels.
const LEVEL_WINDOW_S: f64 = 0.05;

fn main() {
    // A panic is reported as that file's error line; keep stderr quiet.
    std::panic::set_hook(Box::new(|_| {}));

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let path = line.trim_end_matches(['\r', '\n']);
        if path.is_empty() {
            continue;
        }
        let start = Instant::now();
        let mut out = match std::panic::catch_unwind(|| measure_file(path)) {
            Ok(Ok(map)) => map,
            Ok(Err(map)) => map,
            Err(panic) => {
                let msg = panic
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown".into());
                error_line(path, None, format!("panic: {msg}"))
            }
        };
        out.insert("ms".into(), json!(start.elapsed().as_millis() as u64));
        let mut lock = stdout.lock();
        let _ = writeln!(lock, "{}", Value::Object(out));
        let _ = lock.flush();
    }
}

fn error_line(path: &str, format: Option<&str>, error: String) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("path".into(), json!(path));
    if let Some(f) = format {
        m.insert("format".into(), json!(f));
    }
    m.insert("error".into(), json!(error));
    m
}

/// The container and codec, from the file's first bytes. Covers formats the
/// loader cannot decode too, so an error line still says what the file was.
fn sniff(bytes: &[u8]) -> (&'static str, Option<&'static str>) {
    let head = |n: usize| bytes.get(..n).unwrap_or(&[]);
    let find = |needle: &[u8]| {
        bytes[..bytes.len().min(512)]
            .windows(needle.len())
            .any(|w| w == needle)
    };
    if loader::is_w4v(bytes) {
        ("w4v", Some("w4v"))
    } else if matches!(head(4), b"RIFF" | b"RF64") {
        ("wav", None)
    } else if head(4) == b"fLaC" {
        ("flac", Some("flac"))
    } else if head(4) == b"OggS" {
        let codec = if find(b"OpusHead") {
            Some("opus")
        } else if find(b"\x01vorbis") {
            Some("vorbis")
        } else if find(b"\x7fFLAC") {
            Some("flac")
        } else {
            None
        };
        ("ogg", codec)
    } else if loader::is_m4a(bytes) {
        ("m4a", None)
    } else if head(5) == b"#!AMR" {
        ("amr", Some("amr"))
    } else if head(4) == b"FORM" {
        ("aiff", None)
    } else if head(4) == [0x1A, 0x45, 0xDF, 0xA3] {
        ("webm", None)
    } else if head(4) == b"caff" {
        ("caf", None)
    } else if loader::is_mp3(bytes) {
        ("mp3", Some("mp3"))
    } else {
        ("unknown", None)
    }
}

fn db(linear: f64) -> Option<f64> {
    (linear > 0.0 && linear.is_finite()).then(|| round1(20.0 * linear.log10()))
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

fn measure_file(path: &str) -> Result<Map<String, Value>, Map<String, Value>> {
    let bytes = std::fs::read(path).map_err(|e| error_line(path, None, format!("read: {e}")))?;
    let (sniffed, sniffed_codec) = sniff(&bytes);
    let audio =
        loader::load_audio(&bytes).map_err(|e| error_line(path, Some(sniffed), e.to_string()))?;
    let file_bytes = bytes.len();
    drop(bytes);
    if audio.sample_rate == 0 || audio.samples.is_empty() {
        return Err(error_line(path, Some(sniffed), "no audio decoded".into()));
    }

    let meta = &audio.metadata;
    let pcm_bits = meta.pcm_bits();
    let (format, codec, lossless) = match meta.format {
        AudioFormat::Wav => ("wav", if meta.is_float { "float" } else { "pcm" }, true),
        AudioFormat::Flac => ("flac", "flac", true),
        AudioFormat::W4v => ("w4v", "w4v", false),
        AudioFormat::Ogg => ("ogg", sniffed_codec.unwrap_or("vorbis"), false),
        AudioFormat::Mp3 => ("mp3", "mp3", false),
        AudioFormat::M4a if pcm_bits.is_some() => ("m4a", "alac", true),
        AudioFormat::M4a => ("m4a", "aac", false),
        AudioFormat::Zc => ("zc", "zc", false),
        _ => (sniffed, sniffed_codec.unwrap_or(""), false),
    };
    let bits = match meta.format {
        AudioFormat::W4v | AudioFormat::Zc => None,
        _ => pcm_bits,
    };

    let sr = audio.sample_rate;
    let len_s = audio.samples.len() as f64 / sr as f64;
    let n = audio.samples.len().min((MAX_SECONDS * sr as f64) as usize);
    let mono = &audio.samples[..n];
    let analysed_s = n as f64 / sr as f64;

    let mut m = Map::new();
    m.insert("path".into(), json!(path));
    m.insert("format".into(), json!(format));
    m.insert("codec".into(), json!(codec));
    m.insert("lossless".into(), json!(lossless));
    m.insert("sample_rate".into(), json!(sr));
    m.insert("channels".into(), json!(audio.channels));
    m.insert("bits".into(), json!(bits));
    m.insert("float".into(), json!(meta.is_float));
    m.insert("len_s".into(), json!(round2(len_s)));
    m.insert("file_bytes".into(), json!(file_bytes));
    m.insert(
        "kbps".into(),
        json!((len_s > 0.0).then(|| round1(file_bytes as f64 * 8.0 / len_s / 1000.0))),
    );
    m.insert("analysed_s".into(), json!(round2(analysed_s)));
    m.insert("truncated".into(), json!(n < audio.samples.len()));

    // wSNR. Its guards for short and low-rate files return before clipping
    // is checked, so `clipped` is null for those.
    let w = wsnr::analyze_wsnr(mono, sr);
    let clip_checked = len_s >= 0.6 && sr >= 30_000;
    match &w.measurement {
        Ok(meas) => {
            m.insert("wsnr_db".into(), json!(round1(meas.snr_db)));
            m.insert("signal_db".into(), json!(round1(meas.signal_db)));
            m.insert("noise_db".into(), json!(round1(meas.noise_db)));
        }
        Err(reason) => {
            m.insert("wsnr_db".into(), Value::Null);
            m.insert("signal_db".into(), Value::Null);
            m.insert("noise_db".into(), Value::Null);
            m.insert("wsnr_reason".into(), json!(reason));
        }
    }
    m.insert("ultrasonic".into(), json!(w.is_ultrasonic));
    m.insert(
        "clipped".into(),
        json!(clip_checked.then_some(w.is_clipped)),
    );

    // Sample peak of the mono mix, and true peak of the loudest channel.
    let peak = mono.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    m.insert("peak_db".into(), json!(db(peak as f64)));
    let chans = channel_slices(&audio, n);
    let tp = chans
        .iter()
        .filter_map(|ch| true_peak::true_peak_db(ch.as_slice()))
        .fold(None, |acc: Option<f64>, v| {
            Some(acc.map_or(v, |a| a.max(v)))
        });
    m.insert("true_peak_db".into(), json!(tp.map(round1)));

    // Wind and handling.
    let events = scan_noise(mono, sr);
    let share = |kind: NoiseKind| {
        let spans: Vec<(f64, f64)> = events
            .iter()
            .filter(|e| e.kind == kind)
            .map(|e| (e.start_s.max(0.0), e.end_s.min(analysed_s)))
            .collect();
        let covered = merged_length(spans);
        (analysed_s > 0.0).then(|| round4((covered / analysed_s).clamp(0.0, 1.0)))
    };
    m.insert("wind_share".into(), json!(share(NoiseKind::Wind)));
    m.insert("handling_share".into(), json!(share(NoiseKind::Handling)));
    m.insert(
        "handling_count".into(),
        json!(events
            .iter()
            .filter(|e| e.kind == NoiseKind::Handling)
            .count()),
    );

    // Levels of 50 ms windows.
    let levels = window_levels(mono, sr);
    m.insert("p95_db".into(), json!(levels.p95_db));
    m.insert("p10_db".into(), json!(levels.p10_db));
    m.insert("silent_share".into(), json!(levels.silent_share));

    // Bits that carry signal, for PCM files: on the first channel, since a
    // mono mix of two channels adds a half step below the last bit.
    if let (Some(b), true) = (bits, lossless) {
        let first: Vec<f32> = if audio.channels <= 1 {
            mono.to_vec()
        } else {
            audio.source.read_region(ChannelView::Channel(0), 0, n)
        };
        let ba = bit_analysis::analyze_bits(&first, b, meta.is_float, analysed_s);
        m.insert("effective_bits".into(), json!(ba.effective_bits));
    }

    // Bat calls.
    let te = meta.declared_time_expansion();
    let lossy = meta.pcm_bits().is_none();
    calls::insert_fields(&mut m, mono, &chans, sr, te, lossy);

    Ok(m)
}

/// Each channel's first `n` samples; the mono buffer when there is one channel.
fn channel_slices(audio: &AudioData, n: usize) -> Vec<Vec<f32>> {
    if audio.channels <= 1 {
        return vec![audio.samples[..n].to_vec()];
    }
    (0..audio.channels)
        .map(|c| audio.source.read_region(ChannelView::Channel(c), 0, n))
        .collect()
}

/// Total length covered by possibly overlapping spans.
fn merged_length(mut spans: Vec<(f64, f64)>) -> f64 {
    spans.retain(|(a, b)| b > a);
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut total = 0.0;
    let mut cur: Option<(f64, f64)> = None;
    for (a, b) in spans {
        cur = match cur {
            Some((ca, cb)) if a <= cb => Some((ca, cb.max(b))),
            Some((ca, cb)) => {
                total += cb - ca;
                Some((a, b))
            }
            None => Some((a, b)),
        };
    }
    if let Some((ca, cb)) = cur {
        total += cb - ca;
    }
    total
}

struct Levels {
    p95_db: Option<f64>,
    p10_db: Option<f64>,
    silent_share: Option<f64>,
}

/// RMS of 50 ms windows after removing each window's mean, in dBFS. A window
/// whose samples are all equal is digital silence. It counts towards
/// `p95_db` with a level of zero, so `p95_db` is null only when about 95% or
/// more of the file is silent, and it is left out of `p10_db`. A file shorter
/// than 50 ms is measured as a single window.
fn window_levels(x: &[f32], sr: u32) -> Levels {
    let win = ((LEVEL_WINDOW_S * sr as f64).round() as usize).max(1);
    let mut all: Vec<f64> = Vec::new();
    let mut sounding: Vec<f64> = Vec::new();
    let chunks: Vec<&[f32]> = if x.len() < win {
        vec![x]
    } else {
        x.chunks_exact(win).collect()
    };
    for w in chunks {
        if w.is_empty() {
            continue;
        }
        let first = w[0];
        let silent = w.iter().all(|&v| v == first);
        let mean = w.iter().map(|&v| v as f64).sum::<f64>() / w.len() as f64;
        let power = w
            .iter()
            .map(|&v| {
                let d = v as f64 - mean;
                d * d
            })
            .sum::<f64>()
            / w.len() as f64;
        let p = if silent { 0.0 } else { power };
        all.push(p);
        if !silent {
            sounding.push(p);
        }
    }
    let pct = |v: &mut Vec<f64>, q: f64| -> Option<f64> {
        if v.is_empty() {
            return None;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        // Linear interpolation between ranks, as numpy's default.
        let pos = q / 100.0 * (v.len() - 1) as f64;
        let lo = pos.floor() as usize;
        let hi = pos.ceil() as usize;
        let p = v[lo] + (v[hi] - v[lo]) * (pos - lo as f64);
        db(p.sqrt())
    };
    let n_all = all.len();
    let n_silent = n_all - sounding.len();
    Levels {
        p95_db: pct(&mut all, 95.0),
        p10_db: pct(&mut sounding, 10.0),
        silent_share: (n_all > 0).then(|| round4(n_silent as f64 / n_all as f64)),
    }
}

/// Bat call fields, from the app's call detector (`dsp::call_detect`).
///
/// A file is scanned when its rate, times the time expansion factor its GUANO
/// `TE` field or `wamd` chunk states, is [`MIN_RATE`] or more. That factor is
/// written to `time_expansion`; a factor that only the site the file came from
/// knows cannot be seen here. The scan is the app's: `scan_params_for` (a
/// lossy file is searched below its encoder's cutoff), then `scan_calls` with
/// the default settings, over the mono mix. Only detections the classifier
/// calls bat calls count.
///
/// Each bat call is measured again with the detector's FFT size and hop
/// (375 Hz bins, 1 ms columns, Hann window), over the call's own band: the
/// bins from its lowest to its highest frequency, as the detector gives them
/// (the stretch within 20 dB of its peak).
/// - Level: the band's power in the call's loudest column, in dB relative to
///   a full-scale sine.
/// - Background: the median of the band's power over the columns up to
///   [`BG_REACH_S`] either side of the call that are more than half a window
///   plus [`BG_PAD_S`] from any detection, of any kind, and are not digital
///   silence.
/// - SNR: level minus background. A call with fewer than [`MIN_BG_COLUMNS`]
///   background columns has none.
///
/// Fields, all null when the file was not scanned (`call_detector` is then
/// null too):
/// - `calls`: bat calls found; `calls_per_s`: per second of real time.
/// - `call_snr_db`, `call_snr_p90_db`: median and 90th percentile of the
///   calls' SNRs. Null when no call has one.
/// - `call_peak_db`: median of the calls' levels.
/// - `call_lo_khz`, `call_hi_khz`: medians of the calls' lowest and highest
///   frequencies.
/// - `call_clipped_share`: share of the calls where one channel has
///   [`CLIP_SAMPLES`] or more samples at [`CLIP_LEVEL`] of full scale or
///   above, from half a window before the call to half a window after it.
///
/// What they cannot show: a call is found only when it rises 12 dB above the
/// detector's floor, so a faint recording shows as few calls, not as a low
/// SNR. A fainter call also gets a narrower band. The band's power includes
/// its noise, so sound with no call at all reads a few dB, and a wide band
/// holds more noise than a narrow one, which lowers the SNR of broadband
/// calls against constant-frequency ones of the same strength.
mod calls {
    use super::{round1, round2, round4};
    use oversample_core::dsp::call_detect::{
        scan_calls, scan_params_for, CallKind, CallScanParams, SpectrumAnalyzer, DETECTOR_ID,
    };
    use serde_json::{json, Map, Value};

    /// Files read at a lower rate are not scanned.
    pub const MIN_RATE: u32 = 96_000;
    /// Background columns are taken this far either side of a call, in seconds.
    const BG_REACH_S: f64 = 0.1;
    /// Columns this close to a detection, beyond half the FFT window, are not
    /// background, in seconds.
    const BG_PAD_S: f64 = 0.003;
    /// A call with fewer background columns gets no SNR.
    const MIN_BG_COLUMNS: usize = 10;
    /// A sample at or above this is at full scale.
    const CLIP_LEVEL: f32 = 0.999;
    /// A call is clipped when one channel has this many samples at full scale.
    const CLIP_SAMPLES: usize = 2;
    /// Noise bandwidth of the Hann window, in bins: a sine's power, summed over
    /// the bins it spreads into, is this many times its power in its own bin.
    const HANN_ENBW: f64 = 1.5;

    const FIELDS: [&str; 10] = [
        "call_detector",
        "time_expansion",
        "calls",
        "calls_per_s",
        "call_snr_db",
        "call_snr_p90_db",
        "call_peak_db",
        "call_lo_khz",
        "call_hi_khz",
        "call_clipped_share",
    ];

    /// One bat call's measurement, built up column by column.
    struct Acc {
        start: u64,
        end: u64,
        /// The call's band, in bins.
        lo: usize,
        hi: usize,
        /// Highest band power in a column of the call.
        best: f64,
        /// Band power in each background column.
        bg: Vec<f64>,
    }

    /// Linear interpolation between ranks, as numpy's default. Sorts `v`.
    fn percentile(v: &mut [f64], q: f64) -> Option<f64> {
        if v.is_empty() {
            return None;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        let pos = q / 100.0 * (v.len() - 1) as f64;
        let lo = pos.floor() as usize;
        let hi = pos.ceil() as usize;
        Some(v[lo] + (v[hi] - v[lo]) * (pos - lo as f64))
    }

    fn db10(p: f64) -> f64 {
        10.0 * p.max(1e-30).log10()
    }

    /// Adds the fields to `m`. `mono` and each of `chans` hold the same
    /// stretch of the file, at its stored rate `sr`.
    pub fn insert_fields(
        m: &mut Map<String, Value>,
        mono: &[f32],
        chans: &[Vec<f32>],
        sr: u32,
        te: Option<f64>,
        lossy: bool,
    ) {
        for f in FIELDS {
            m.insert(f.into(), Value::Null);
        }
        m.insert("time_expansion".into(), json!(te));
        let rate = (sr as f64 * te.unwrap_or(1.0)).round() as u32;
        if rate < MIN_RATE || mono.is_empty() {
            return;
        }
        m.insert("call_detector".into(), json!(DETECTOR_ID));
        let params = scan_params_for(mono, rate, lossy, &CallScanParams::default());
        let result = scan_calls(mono, rate, &params);
        let real_s = mono.len() as f64 / rate as f64;
        let bats: Vec<_> = result
            .calls
            .iter()
            .filter(|c| c.kind == CallKind::Bat)
            .collect();
        m.insert("calls".into(), json!(bats.len()));
        m.insert(
            "calls_per_s".into(),
            json!(round2(bats.len() as f64 / real_s)),
        );
        if bats.is_empty() {
            return;
        }

        // A second pass, over the stretches near bat calls only.
        let frame = result.frame;
        let half = (frame.fft_size / 2) as u64;
        let mut an = SpectrumAnalyzer::new(rate as f32, frame.fft_size);
        an.set_hop(frame.hop);
        let bin_hz = an.bin_hz() as f64;
        let last_bin = frame.fft_size / 2;
        let bin = |hz: f32| ((hz as f64 / bin_hz).round().max(0.0) as usize).min(last_bin);
        let reach = (BG_REACH_S * rate as f64) as u64;
        let pad = half + (BG_PAD_S * rate as f64) as u64;
        let mut accs: Vec<Acc> = bats
            .iter()
            .map(|c| {
                let lo = bin(c.event.min_freq_hz);
                Acc {
                    start: c.event.start_sample,
                    end: c.event.end_sample,
                    lo,
                    hi: bin(c.event.max_freq_hz).max(lo),
                    best: 0.0,
                    bg: Vec::new(),
                }
            })
            .collect();
        // Spans that are not background, in time order.
        let busy: Vec<(u64, u64)> = result
            .calls
            .iter()
            .map(|c| {
                (
                    c.event.start_sample.saturating_sub(pad),
                    c.event.end_sample + pad,
                )
            })
            .collect();
        let len = mono.len() as u64;
        let mut stretches: Vec<(u64, u64)> = Vec::new();
        for a in &accs {
            let s = a.start.saturating_sub(reach + 2 * half);
            let e = (a.end + reach + 2 * half).min(len);
            match stretches.last_mut() {
                Some(r) if s <= r.1 => r.1 = r.1.max(e),
                _ => stretches.push((s, e)),
            }
        }
        // Calls and busy spans before these indices have ended.
        let mut first_acc = 0usize;
        let mut first_busy = 0usize;
        let mut pos = 0u64;
        for (s, e) in stretches {
            if s > pos {
                an.skip(s - pos);
            }
            an.push(&mono[s as usize..e as usize], |col| {
                let c = col.centre_sample;
                while first_busy < busy.len() && busy[first_busy].1 < c {
                    first_busy += 1;
                }
                // Digital silence is not background either: against it, a
                // call's SNR would be well over 100 dB.
                let is_busy = col.is_silent()
                    || busy[first_busy..]
                        .iter()
                        .take_while(|b| b.0 <= c)
                        .any(|b| b.1 >= c);
                while first_acc < accs.len() && accs[first_acc].end + reach < c {
                    first_acc += 1;
                }
                for a in accs[first_acc..]
                    .iter_mut()
                    .take_while(|a| a.start <= c + reach)
                {
                    let in_call = (a.start..=a.end).contains(&c);
                    if !in_call && is_busy {
                        continue;
                    }
                    let band: f64 = col.db[a.lo..=a.hi]
                        .iter()
                        .map(|&d| 10f64.powf(d as f64 / 10.0))
                        .sum();
                    if in_call {
                        a.best = a.best.max(band);
                    } else {
                        a.bg.push(band);
                    }
                }
            });
            pos = e;
        }

        let mut snr = Vec::new();
        let mut level = Vec::new();
        for a in &mut accs {
            if a.best <= 0.0 {
                continue;
            }
            level.push(db10(a.best / HANN_ENBW));
            if a.bg.len() >= MIN_BG_COLUMNS {
                let bg = percentile(&mut a.bg, 50.0).unwrap_or(0.0);
                snr.push(db10(a.best) - db10(bg));
            }
        }
        let r1 = |v: Option<f64>| v.map(round1);
        m.insert("call_snr_db".into(), json!(r1(percentile(&mut snr, 50.0))));
        m.insert(
            "call_snr_p90_db".into(),
            json!(r1(percentile(&mut snr, 90.0))),
        );
        m.insert(
            "call_peak_db".into(),
            json!(r1(percentile(&mut level, 50.0))),
        );
        let khz = |f: fn(&oversample_core::dsp::call_detect::CallEvent) -> f32| {
            let mut v: Vec<f64> = bats.iter().map(|c| f(&c.event) as f64).collect();
            json!(percentile(&mut v, 50.0).map(|hz| round1(hz / 1000.0)))
        };
        m.insert("call_lo_khz".into(), khz(|e| e.min_freq_hz));
        m.insert("call_hi_khz".into(), khz(|e| e.max_freq_hz));

        // Per channel: the mono mix hides a clipped channel.
        let clipped = bats
            .iter()
            .filter(|c| {
                let s = c.event.start_sample.saturating_sub(half) as usize;
                let e = (c.event.end_sample + half) as usize;
                chans.iter().any(|ch| {
                    let e = e.min(ch.len());
                    s < e
                        && ch[s..e].iter().filter(|v| v.abs() >= CLIP_LEVEL).count() >= CLIP_SAMPLES
                })
            })
            .count();
        m.insert(
            "call_clipped_share".into(),
            json!(round4(clipped as f64 / bats.len() as f64)),
        );
    }
}
