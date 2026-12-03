//! Measure the audio quality of recordings, for ranking search results.
//!
//! Reads file paths from stdin, one per line, and prints one JSON line per
//! file to stdout, flushed after each, so a script can keep one process open
//! and send it paths as it downloads them. A file that cannot be read or
//! decoded gives `{"path": ..., "format": ..., "error": ...}`, and a panic
//! while measuring one file is reported the same way.
//!
//! A line can also give the species' echolocation call range, for the
//! recording method (see the `method` module): `path<TAB>lo_khz<TAB>hi_khz`,
//! or `path<TAB>none` for a species that does not echolocate. A range that
//! cannot be read gives an error line. Run with `--capabilities` to print
//! `{"call_range_input": true, "method_rules": ...}` and exit; older builds
//! print nothing.
//!
//! Every measurement uses the loader's mono mix (the channels averaged),
//! except `true_peak_db` (the highest channel), `effective_bits` (the first
//! channel) and the `method` module's fields (each channel, first 60 s).
//! Only the first [`MAX_SECONDS`] are measured; `len_s` and `kbps` are for
//! the whole file, and `truncated` says when it was cut.
//!
//! Files at 96 kHz or more (after a time expansion the file's header states)
//! are scanned for bat calls with the app's call detector; see the `calls`
//! module for the `call*` fields. Files under 192 kHz get a likely recording
//! method (heterodyne, time expansion, frequency division or real time), and
//! files at 192 kHz or more are checked for sound above 16 kHz; see the
//! `method` module.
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

    if std::env::args().any(|a| a == "--capabilities") {
        println!(
            "{}",
            json!({"call_range_input": true, "method_rules": method::RULES_ID})
        );
        return;
    }

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim_end_matches(['\r', '\n']);
        let mut fields = line.split('\t');
        let path = fields.next().unwrap_or("");
        if path.is_empty() {
            continue;
        }
        let rest: Vec<&str> = fields.collect();
        let start = Instant::now();
        let range = match method::parse_range(&rest) {
            Ok(r) => r,
            Err(e) => {
                let mut out = error_line(path, None, e);
                out.insert("ms".into(), json!(0));
                let mut lock = stdout.lock();
                let _ = writeln!(lock, "{}", Value::Object(out));
                let _ = lock.flush();
                continue;
            }
        };
        let mut out = match std::panic::catch_unwind(|| measure_file(path, range)) {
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

fn measure_file(
    path: &str,
    range: Option<method::CallRange>,
) -> Result<Map<String, Value>, Map<String, Value>> {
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

    // Recording method, or sound above 16 kHz.
    method::insert_fields(&mut m, &chans, sr, range);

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

/// How a recording under 192 kHz was likely made, from its audio: the rules
/// of `batchi-extras/recording-method` (REPORT.md section 3, `classify.py`),
/// ported from `features.py`. Files at 192 kHz or more are full spectrum by
/// their rate; for them only `no_ultrasound` is measured.
///
/// Each channel is measured on its own (a detector can put a different method
/// on each side), over its first [`MAX_SECONDS`] at the file's header rate.
/// Channels with the same samples are measured once.
///
/// Measurements: a spectrogram with Hann windows of about 3 ms (a power of two
/// in samples) and a hop of a quarter window. Each bin's noise floor is its
/// 25th percentile over time. Only bins from 800 Hz up count (9 kHz up for
/// files over 100 kHz). A frame's excess is the sum over those bins of the
/// power above 3 times the floor. The loud frames are those whose excess is
/// at least the 97th percentile of all frames and at least 10 times the summed
/// floor. Fewer than 5 loud frames: `unknown`.
/// - `loud_sound_ms`: how long loud sounds last. The lag at which the
///   autocorrelation of the frames' excess (capped at its 99.8th percentile,
///   minus its median, negatives set to zero) falls below half, up to 1 s.
/// - `loud_tone_share`: median over loud frames of the share of the frame's
///   excess within one bin of its peak bin. Near 1 for a pure tone.
/// - `loud_peak_khz`, `loud_centre_khz`, `loud_spread_khz`: medians over loud
///   frames of the peak bin's frequency, the excess-weighted mean frequency
///   and the standard deviation about that mean.
/// - `loud_h3_db`: the third harmonic against the fundamental, median over
///   the 200 strongest sound events (runs of active frames with gaps under
///   3 ms): the strongest bin within 7% of three times the event's peak
///   frequency, against the peak. Null with fewer than 3 events.
///
/// Rules, in order (the rule id is in `method_audio_rule`):
/// - U1 too short (under 4 windows), U2 no loud sound: `unknown`.
/// - S1 the species does not echolocate: `real_time`.
/// - A3 loud sound centred at 7 kHz or more: `real_time`.
/// - Long tonal sound (`loud_sound_ms` 8 or more, `loud_tone_share` 0.7 or
///   more): A4 `te`. With a call range: S3 `te` when the peak times 10, or
///   S3b times 8 or 20, is within 0.6 times the lowest to 1.5 times the
///   highest call frequency, otherwise S4 `real_time`.
/// - `loud_sound_ms` under 6: A5 `fd` when the tone share is 0.8 or more,
///   `loud_h3_db` over -14 and the spread over 1.5 kHz, otherwise A6 `het`.
/// - A7 `fd` when the tone share is 0.8 or more and `loud_h3_db` over -14.
/// - A8 `real_time`.
///
/// So a call range changes only S1 and the `te` outcome: a caller that learns
/// the range later can finish the rule from `method_audio`,
/// `method_audio_rule` and `loud_peak_khz`.
///
/// `method_audio_confidence` is the share of files given that rule in the
/// research sample (275 labelled recordings) whose label was right, rounded
/// to 0.1 and at most 0.9: S rules from the run with call ranges, A rules
/// from the run without. A5 and A7 (`fd`) never fired on a real recording
/// there and get 0.3. The thresholds were tuned on the same sample, so these
/// are optimistic. When two channels give different labels (not
/// counting `unknown`), the top-level label is the channel with the higher
/// confidence (the first on a tie) and its confidence is halved;
/// `method_audio_by_channel` then lists every channel's label, comma
/// separated, and `method_channels` each channel's label and measurements.
/// The top-level measurements are those of the chosen channel.
///
/// `no_ultrasound`, files at 192 kHz or more: a spectrogram of each channel's
/// first [`MAX_SECONDS`] with Hann windows of about 4 ms (a power of two in
/// samples: 1024 at 192 to 256 kHz, 2048 at 384 to 500 kHz) and no overlap.
/// A frame has ultrasound when a bin from 16 kHz to 98% of the Nyquist
/// frequency is at least [`US_RISE_DB`] over that bin's 25th percentile and
/// at least [`US_MIN_DB`] (0 dB is a full-scale sine). `ultrasound_ms` is the
/// time in such frames, in the channel with the most; `no_ultrasound` is true
/// when every channel has fewer than [`US_MIN_FRAMES`] such frames. Sound
/// resampled from a rate of 32 kHz or more can reach past 16 kHz, so it
/// counts as ultrasound here.
mod method {
    use super::round1;
    use realfft::RealFftPlanner;
    use serde_json::{json, Map, Value};

    /// Written to `method_rules` for every file under [`FULL_RATE`]. Change it
    /// when the measurements or rules change.
    pub const RULES_ID: &str = "method-1";
    /// Files at this rate or more are full spectrum by their rate.
    pub const FULL_RATE: u32 = 192_000;
    /// Only this much of each channel is measured.
    const MAX_SECONDS: f64 = 60.0;
    /// Least rise of a bin over its floor, for `no_ultrasound`.
    const US_RISE_DB: i32 = 20;
    /// Least level of such a bin, in dB relative to a full-scale sine.
    const US_MIN_DB: i32 = -90;
    /// Fewer frames with ultrasound than this is none.
    const US_MIN_FRAMES: usize = 2;
    /// Lowest frequency counted as ultrasound, in Hz.
    const US_LO_HZ: f64 = 16_000.0;

    /// Always written; `method_channels` is written only when channels differ.
    const FIELDS: [&str; 14] = [
        "method_rules",
        "method_call_range_khz",
        "method_audio",
        "method_audio_confidence",
        "method_audio_rule",
        "method_audio_by_channel",
        "loud_sound_ms",
        "loud_tone_share",
        "loud_peak_khz",
        "loud_centre_khz",
        "loud_spread_khz",
        "loud_h3_db",
        "no_ultrasound",
        "ultrasound_ms",
    ];

    /// The species' echolocation calls, from the input line.
    #[derive(Clone, Copy, Debug)]
    pub enum CallRange {
        /// The species does not echolocate.
        None,
        /// Lowest and highest call frequency, in Hz.
        Hz(f64, f64),
    }

    /// The fields after the path: none, `none`, or `lo_khz`, `hi_khz`.
    pub fn parse_range(fields: &[&str]) -> Result<Option<CallRange>, String> {
        let f: Vec<&str> = fields.iter().map(|s| s.trim()).collect();
        match f.as_slice() {
            [] | [""] => Ok(None),
            ["none"] => Ok(Some(CallRange::None)),
            [lo, hi] => {
                let lo: f64 = lo
                    .parse()
                    .map_err(|_| format!("call range: {lo:?} is not a number"))?;
                let hi: f64 = hi
                    .parse()
                    .map_err(|_| format!("call range: {hi:?} is not a number"))?;
                if !(lo > 0.0 && hi >= lo && hi.is_finite()) {
                    return Err(format!("call range: {lo} to {hi} kHz"));
                }
                Ok(Some(CallRange::Hz(lo * 1000.0, hi * 1000.0)))
            }
            _ => Err("call range: give lo_khz<TAB>hi_khz, or none".into()),
        }
    }

    /// One channel's measurements.
    #[derive(Clone, Copy, Debug)]
    struct Feats {
        acf_ms: f64,
        tonal: f64,
        pk_hz: f64,
        cen_hz: f64,
        spread_hz: f64,
        h3_db: Option<f64>,
    }

    #[derive(Clone, Copy, Debug)]
    struct Verdict {
        label: &'static str,
        rule: &'static str,
        feats: Option<Feats>,
    }

    impl Verdict {
        /// Share right for this rule in the research sample, rounded.
        fn confidence(&self) -> Option<f64> {
            // Right / given, in the research sample: S1 30/30, A3 39/42,
            // A4 40/70, S3 34/42, S3b 6/7 (few, so as S3), S4 0/4, A6 54/76,
            // A8 15/25. A5 and A7 were never given there.
            Some(match self.rule {
                "S1" | "A3" => 0.9,
                "S3" | "S3b" => 0.8,
                "A6" => 0.7,
                "A4" | "A8" => 0.6,
                "A5" | "A7" => 0.3,
                "S4" => 0.2,
                _ => return None,
            })
        }

        fn fields(&self, m: &mut Map<String, Value>) {
            let f = self.feats;
            let g = |v: fn(&Feats) -> f64, r: fn(f64) -> f64| json!(f.as_ref().map(|f| r(v(f))));
            m.insert("loud_sound_ms".into(), g(|f| f.acf_ms, round1));
            m.insert("loud_tone_share".into(), g(|f| f.tonal, round3));
            m.insert("loud_peak_khz".into(), g(|f| f.pk_hz / 1000.0, round2));
            m.insert("loud_centre_khz".into(), g(|f| f.cen_hz / 1000.0, round2));
            m.insert(
                "loud_spread_khz".into(),
                g(|f| f.spread_hz / 1000.0, round2),
            );
            m.insert(
                "loud_h3_db".into(),
                json!(f.and_then(|f| f.h3_db).map(round1)),
            );
        }
    }

    fn round2(x: f64) -> f64 {
        (x * 100.0).round() / 100.0
    }

    fn round3(x: f64) -> f64 {
        (x * 1000.0).round() / 1000.0
    }

    /// Adds the fields to `m`. `chans` hold the same stretch of each channel,
    /// at the file's header rate `sr`.
    pub fn insert_fields(
        m: &mut Map<String, Value>,
        chans: &[Vec<f32>],
        sr: u32,
        range: Option<CallRange>,
    ) {
        for f in FIELDS {
            m.insert(f.into(), Value::Null);
        }
        let n = chans
            .iter()
            .map(|c| c.len())
            .min()
            .unwrap_or(0)
            .min((MAX_SECONDS * sr as f64) as usize);
        // Channels with the same samples are measured once.
        let mut distinct: Vec<usize> = Vec::new();
        let mut same_as: Vec<usize> = Vec::new();
        for (c, ch) in chans.iter().enumerate() {
            match distinct.iter().find(|&&d| chans[d][..n] == ch[..n]) {
                Some(&d) => same_as.push(d),
                None => {
                    distinct.push(c);
                    same_as.push(c);
                }
            }
        }

        if sr >= FULL_RATE {
            let (frames, frame_ms) = distinct
                .iter()
                .map(|&c| ultrasound_frames(&chans[c][..n], sr))
                .fold((0, 0.0), |a, b| if b.0 > a.0 { b } else { a });
            m.insert(
                "ultrasound_ms".into(),
                json!(round1(frames as f64 * frame_ms)),
            );
            m.insert("no_ultrasound".into(), json!(frames < US_MIN_FRAMES));
            return;
        }

        m.insert("method_rules".into(), json!(RULES_ID));
        m.insert(
            "method_call_range_khz".into(),
            match range {
                None => Value::Null,
                Some(CallRange::None) => json!("none"),
                Some(CallRange::Hz(lo, hi)) => json!(format!("{}-{}", lo / 1000.0, hi / 1000.0)),
            },
        );
        let verdicts: Vec<Verdict> = distinct
            .iter()
            .map(|&c| classify(measure(&chans[c][..n], sr), range))
            .collect();
        // Per channel, in channel order.
        let per: Vec<&Verdict> = same_as
            .iter()
            .map(|d| &verdicts[distinct.iter().position(|x| x == d).unwrap()])
            .collect();
        let known: Vec<&Verdict> = verdicts.iter().filter(|v| v.label != "unknown").collect();
        let disagree = known.iter().any(|v| v.label != known[0].label);
        // The first channel with the highest confidence; the first channel
        // when none is known.
        let best = known
            .iter()
            .copied()
            .fold(None::<&Verdict>, |acc, v| match acc {
                Some(a) if a.confidence() >= v.confidence() => Some(a),
                _ => Some(v),
            })
            .unwrap_or(&verdicts[0]);
        let mut conf = best.confidence();
        if disagree {
            conf = conf.map(|c| round1(c / 2.0));
        }
        m.insert("method_audio".into(), json!(best.label));
        m.insert("method_audio_confidence".into(), json!(conf));
        m.insert("method_audio_rule".into(), json!(best.rule));
        best.fields(m);
        if per.iter().any(|v| v.label != per[0].label) {
            m.insert(
                "method_audio_by_channel".into(),
                json!(per.iter().map(|v| v.label).collect::<Vec<_>>().join(",")),
            );
            let list: Vec<Value> = per
                .iter()
                .map(|v| {
                    let mut c = Map::new();
                    c.insert("method_audio".into(), json!(v.label));
                    c.insert("method_audio_confidence".into(), json!(v.confidence()));
                    c.insert("method_audio_rule".into(), json!(v.rule));
                    v.fields(&mut c);
                    Value::Object(c)
                })
                .collect();
            m.insert("method_channels".into(), Value::Array(list));
        }
    }

    /// The rules of `classify.py`, for a file under [`FULL_RATE`].
    fn classify(f: Result<Feats, &'static str>, range: Option<CallRange>) -> Verdict {
        let v = |label, rule, feats| Verdict { label, rule, feats };
        let f = match f {
            Ok(f) => f,
            Err(rule) => return v("unknown", rule, None),
        };
        let feats = Some(f);
        if matches!(range, Some(CallRange::None)) {
            return v("real_time", "S1", feats);
        }
        if f.cen_hz >= 7000.0 {
            return v("real_time", "A3", feats);
        }
        let te_like = f.acf_ms >= 8.0 && f.tonal >= 0.7;
        if te_like {
            if let Some(CallRange::Hz(lo, hi)) = range {
                let fits = |x: f64| x * f.pk_hz >= lo * 0.6 && x * f.pk_hz <= hi * 1.5;
                if fits(10.0) {
                    return v("te", "S3", feats);
                }
                if fits(20.0) || fits(8.0) {
                    return v("te", "S3b", feats);
                }
                return v("real_time", "S4", feats);
            }
            return v("te", "A4", feats);
        }
        let h3 = f.h3_db.unwrap_or(-99.0);
        if f.acf_ms < 6.0 {
            if f.tonal >= 0.8 && h3 > -14.0 && f.spread_hz > 1500.0 {
                return v("fd", "A5", feats);
            }
            return v("het", "A6", feats);
        }
        if f.tonal >= 0.8 && h3 > -14.0 {
            return v("fd", "A7", feats);
        }
        v("real_time", "A8", feats)
    }

    /// Linear interpolation between ranks, as numpy's default. Reorders `v`.
    fn pct(v: &mut [f64], q: f64) -> f64 {
        let pos = q / 100.0 * (v.len() - 1) as f64;
        let lo = pos.floor() as usize;
        let (_, a, rest) = v.select_nth_unstable_by(lo, |a, b| a.total_cmp(b));
        let a = *a;
        if pos == lo as f64 || rest.is_empty() {
            return a;
        }
        let b = rest.iter().copied().fold(f64::INFINITY, f64::min);
        a + (b - a) * (pos - lo as f64)
    }

    /// Symmetric Hann window, as numpy's `hanning`.
    fn hann(n: usize) -> Vec<f64> {
        (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos())
            .collect()
    }

    /// Power spectra of frames of `n` samples every `hop`: frame-major, `n/2+1`
    /// bins each.
    fn spectrogram(x: &[f32], n: usize, hop: usize) -> (Vec<f32>, usize) {
        let frames = 1 + (x.len() - n) / hop;
        let nb = n / 2 + 1;
        let win = hann(n);
        let fft = RealFftPlanner::<f64>::new().plan_fft_forward(n);
        let mut inp = fft.make_input_vec();
        let mut out = fft.make_output_vec();
        let mut scratch = fft.make_scratch_vec();
        let mut s = vec![0f32; frames * nb];
        for f in 0..frames {
            let seg = &x[f * hop..f * hop + n];
            for i in 0..n {
                inp[i] = seg[i] as f64 * win[i];
            }
            let _ = fft.process_with_scratch(&mut inp, &mut out, &mut scratch);
            for (d, c) in s[f * nb..(f + 1) * nb].iter_mut().zip(&out) {
                *d = c.norm_sqr() as f32;
            }
        }
        (s, frames)
    }

    /// `features_from` of `features.py`, the parts the rules use.
    fn measure(x: &[f32], sr: u32) -> Result<Feats, &'static str> {
        let srf = sr as f64;
        let n = (2f64.powf((srf * 0.003).log2().round()) as usize).max(64);
        let hop = n / 4;
        if x.len() < n * 4 {
            return Err("U1");
        }
        let (s, frames) = spectrogram(x, n, hop);
        let nb = n / 2 + 1;
        let dt = hop as f64 / srf;
        let nyq = srf / 2.0;
        let fmin = if sr <= 100_000 { 800.0 } else { 9000.0 };
        let b0 = (0..nb)
            .find(|&b| b as f64 * srf / n as f64 >= fmin)
            .unwrap_or(nb);
        let nbb = nb - b0;
        if nbb == 0 {
            return Err("U1");
        }
        let fb: Vec<f64> = (b0..nb).map(|b| b as f64 * srf / n as f64).collect();
        let at = |f: usize, i: usize| s[f * nb + b0 + i] as f64;

        // Each bin's noise floor.
        let mut col = vec![0f64; frames];
        let floor: Vec<f64> = (0..nbb)
            .map(|i| {
                for (f, c) in col.iter_mut().enumerate() {
                    *c = at(f, i);
                }
                pct(&mut col, 25.0) + 1e-14
            })
            .collect();
        let reff: f64 = floor.iter().sum();
        let ex: Vec<f64> = (0..frames)
            .map(|f| (0..nbb).map(|i| (at(f, i) - 3.0 * floor[i]).max(0.0)).sum())
            .collect();

        let mut tmp = ex.clone();
        let thr = pct(&mut tmp, 97.0).max(10.0 * reff);
        let loud: Vec<usize> = (0..frames).filter(|&f| ex[f] >= thr).collect();
        if loud.len() < 5 {
            return Err("U2");
        }
        let mut tonal = Vec::with_capacity(loud.len());
        let mut pk = Vec::with_capacity(loud.len());
        let mut cen = Vec::with_capacity(loud.len());
        let mut spread = Vec::with_capacity(loud.len());
        let mut row = vec![0f64; nbb];
        for &f in &loud {
            for (i, r) in row.iter_mut().enumerate() {
                *r = (at(f, i) - 3.0 * floor[i]).max(0.0);
            }
            let mut p = 0;
            for i in 1..nbb {
                if row[i] > row[p] {
                    p = i;
                }
            }
            let tot = row.iter().sum::<f64>() + 1e-20;
            let near: f64 = row[p.saturating_sub(1)..(p + 2).min(nbb)].iter().sum();
            tonal.push(near / tot);
            pk.push(fb[p]);
            let c = row.iter().zip(&fb).map(|(r, f)| r * f).sum::<f64>() / tot;
            cen.push(c);
            let var = row
                .iter()
                .zip(&fb)
                .map(|(r, f)| r * (f - c) * (f - c))
                .sum::<f64>()
                / tot;
            spread.push(var.sqrt());
        }

        // How long loud sounds last.
        let mut tmp = ex.clone();
        let cap = pct(&mut tmp, 99.8);
        let mut e: Vec<f64> = ex.iter().map(|&v| v.min(cap)).collect();
        let mut tmp = e.clone();
        let med = pct(&mut tmp, 50.0);
        for v in &mut e {
            *v = (*v - med).max(0.0);
        }
        let m = (e.len() - 1).min((1.0 / dt) as usize);
        let ac0: f64 = e.iter().map(|v| v * v).sum();
        let mut lag = m;
        for k in 0..m {
            let ac: f64 = e[..e.len() - k]
                .iter()
                .zip(&e[k..])
                .map(|(a, b)| a * b)
                .sum();
            if ac / (ac0 + 1e-20) < 0.5 {
                lag = k;
                break;
            }
        }
        let acf_ms = lag as f64 * dt * 1000.0;

        // Sound events, for the third harmonic.
        let act: Vec<bool> = (0..frames)
            .map(|f| {
                let peakex = (0..nbb)
                    .map(|i| at(f, i) / floor[i])
                    .fold(f64::NEG_INFINITY, f64::max);
                ex[f] > 12.0 * reff || (peakex > 60.0 && ex[f] > 2.0 * reff)
            })
            .collect();
        let gap = ((0.003 / dt) as usize).max(1);
        let mut ev: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < frames {
            if !act[i] {
                i += 1;
                continue;
            }
            let mut j = i;
            loop {
                while j + 1 < frames && act[j + 1] {
                    j += 1;
                }
                let mut nxt = j + 1;
                while nxt < frames && nxt <= j + gap && !act[nxt] {
                    nxt += 1;
                }
                if nxt < frames && nxt <= j + gap && act[nxt] {
                    j = nxt;
                } else {
                    break;
                }
            }
            ev.push((i, j));
            i = j + 1;
        }
        let h3_db = if ev.len() < 3 {
            None
        } else {
            let en: Vec<f64> = ev.iter().map(|&(a, b)| ex[a..=b].iter().sum()).collect();
            let mut order: Vec<usize> = (0..ev.len()).collect();
            order.sort_by(|&a, &b| en[b].total_cmp(&en[a]));
            order.truncate(200);
            let mut h3 = Vec::new();
            let mut msum = vec![0f64; nbb];
            for &q in &order {
                let (a, b) = ev[q];
                msum.iter_mut().for_each(|v| *v = 0.0);
                for f in a..=b {
                    for (i, v) in msum.iter_mut().enumerate() {
                        *v += (at(f, i) - floor[i]).max(0.0);
                    }
                }
                let mut pi = 0;
                for i in 1..nbb {
                    if msum[i] > msum[pi] {
                        pi = i;
                    }
                }
                let p = msum[pi] + 1e-20;
                let c = fb[pi] * 3.0;
                if c > nyq * 0.97 {
                    continue;
                }
                let best = fb
                    .iter()
                    .zip(&msum)
                    .filter(|(f, _)| **f > c * 0.93 && **f < c * 1.07)
                    .map(|(_, v)| *v)
                    .fold(None, |acc: Option<f64>, v| {
                        Some(acc.map_or(v, |a| a.max(v)))
                    });
                if let Some(best) = best {
                    h3.push(10.0 * (best / p + 1e-9).log10());
                }
            }
            (!h3.is_empty()).then(|| pct(&mut h3, 50.0))
        };

        Ok(Feats {
            acf_ms,
            tonal: pct(&mut tonal, 50.0),
            pk_hz: pct(&mut pk, 50.0),
            cen_hz: pct(&mut cen, 50.0),
            spread_hz: pct(&mut spread, 50.0),
            h3_db,
        })
    }

    /// Frames with sound above 16 kHz, and the length of a frame in ms; see
    /// the module notes.
    fn ultrasound_frames(x: &[f32], sr: u32) -> (usize, f64) {
        let srf = sr as f64;
        let n = (2f64.powf((srf * 0.004).log2().round()) as usize).max(64);
        let frame_ms = n as f64 / srf * 1000.0;
        if x.len() < n {
            return (0, frame_ms);
        }
        let (s, frames) = spectrogram(x, n, n);
        let nb = n / 2 + 1;
        let lo = (US_LO_HZ * n as f64 / srf).ceil() as usize;
        let hi = ((0.98 * srf / 2.0 * n as f64 / srf).floor() as usize).min(nb - 1);
        if lo > hi {
            return (0, frame_ms);
        }
        // A full-scale sine's power in its peak bin.
        let full = (n as f64 / 4.0).powi(2);
        // Levels in whole dB, offset so that 0 is -200 dB or less.
        let width = hi - lo + 1;
        let mut q = vec![0u8; frames * width];
        let mut hist = vec![[0u32; 256]; width];
        for f in 0..frames {
            for i in 0..width {
                let p = s[f * nb + lo + i] as f64 / full;
                let d = if p > 0.0 { 10.0 * p.log10() } else { -300.0 };
                let v = (d.round() + 200.0).clamp(0.0, 255.0) as u8;
                q[f * width + i] = v;
                hist[i][v as usize] += 1;
            }
        }
        // Each bin's 25th percentile, to the nearest dB.
        let rank = frames / 4;
        let floor: Vec<i32> = hist
            .iter()
            .map(|h| {
                let mut seen = 0usize;
                for (v, &c) in h.iter().enumerate() {
                    seen += c as usize;
                    if seen > rank {
                        return v as i32;
                    }
                }
                255
            })
            .collect();
        let min_level = 200 + US_MIN_DB;
        let hits = (0..frames)
            .filter(|&f| {
                (0..width).any(|i| {
                    let v = q[f * width + i] as i32;
                    v >= min_level && v >= floor[i] + US_RISE_DB
                })
            })
            .count();
        (hits, frame_ms)
    }
}
