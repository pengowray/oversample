//! Where a recording has speech, from Silero VAD 6.3 (MIT), a small network.
//!
//! [`rhythm`](super::rhythm) takes the pauses from it. The app's own rule
//! (quiet gaps in the voicing) finds half of the pauses in noise that rises
//! and falls; the network finds 9 of 10. Scores: [`VoiceRhythm::pauses_by`].
//!
//! The network is written out here because the ways to run its ONNX file cost
//! far more to download than its 0.5 MB of weights: 3.2 MB for
//! onnxruntime-web, 4.4 MB for the tract worker. The weights are made by
//! `research/silero-vad/export.py` and served as a file of the app.
//!
//! For every 512 samples at 16 kHz (32 ms), with the 64 before them: 4
//! spectra of 256 samples, 4 convolutions over them, one LSTM step, and one
//! number from 0 to 1. The 16-bit weights change a few results by up to 0.05;
//! 1,002 of 1,008 test recordings got the same pauses as from the original.
//!
//! [`VoiceRhythm::pauses_by`]: super::VoiceRhythm::pauses_by

use super::signal::{decimation_lead, Sound, DECIM_BLOCK};
use super::VoiceTrack;
use std::f64::consts::{PI, TAU};

/// The size of the file of weights.
pub const SPEECH_MODEL_BYTES: usize = WEIGHTS * 2;
const WEIGHTS: usize = 243_585;

const RATE: u32 = 16_000;
/// Samples per result.
const STEP: usize = 512;
/// Samples from the step before that the network sees again.
const CONTEXT: usize = 64;
const WINDOW: usize = 256;
const WINDOW_STEP: usize = 128;
const SPECTRA: usize = 4;
const BINS: usize = WINDOW / 2 + 1;
/// Values that the LSTM keeps from one step to the next, twice.
const CELLS: usize = 128;

/// Results over this are speech.
pub(super) const SPEECH: f32 = 0.5;
/// Less speech than this in the voiced frames, as a share, and the recording
/// is not speech. The lowest of 528 speech recordings, most of them with noise
/// 10 or 20 dB below the voice, had 0.58. Of 7 animal voices, 5 had
/// 0.0 and 2 bats had 0.84 and 0.93.
const MIN_SPEECH_SHARE: f64 = 0.5;

/// Half the width of the resampling filter, in samples of the lower rate.
const SINC_HALF: f64 = 24.0;
/// The resampling filter's cut-off, as a share of the lower Nyquist.
const SINC_CUT: f64 = 0.94;

/// A convolution of width 3 with one zero at each end, then `max(0, x)`.
struct Conv {
    weights: Vec<f32>,
    bias: Vec<f32>,
    rows_in: usize,
    stride: usize,
}

impl Conv {
    /// `x` is `rows_in` rows of `cols` values. So is the answer, with
    /// `bias.len()` rows.
    fn run(&self, x: &[f32], cols: usize) -> (Vec<f32>, usize) {
        let rows = self.bias.len();
        let cols_out = (cols - 1) / self.stride + 1;
        let mut out = vec![0.0; rows * cols_out];
        let mut part = vec![0.0; self.rows_in * 3];
        for c in 0..cols_out {
            for (row, p) in x.chunks_exact(cols).zip(part.chunks_exact_mut(3)) {
                for (k, v) in p.iter_mut().enumerate() {
                    let at = (c * self.stride + k).wrapping_sub(1);
                    *v = row.get(at).copied().unwrap_or(0.0);
                }
            }
            for (r, w) in self.weights.chunks_exact(part.len()).enumerate() {
                out[r * cols_out + c] = (dot(w, &part) + self.bias[r]).max(0.0);
            }
        }
        (out, cols_out)
    }
}

/// The network's weights.
pub struct SpeechModel {
    /// The file they are from.
    file: Vec<u8>,
    /// The Fourier transform's window x cosine and window x sine, a row of
    /// [`WINDOW`] values for each bin.
    cos: Vec<f32>,
    sin: Vec<f32>,
    convs: [Conv; 4],
    /// The LSTM: its input's and its own last output's weights, and the sum of
    /// the two biases. Rows: input gate, forget gate, new values, output gate.
    from_input: Vec<f32>,
    from_last: Vec<f32>,
    lstm_bias: Vec<f32>,
    last_weights: Vec<f32>,
    last_bias: f32,
}

impl SpeechModel {
    /// `None` when `bytes` is not the file that `export.py` writes.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != SPEECH_MODEL_BYTES {
            return None;
        }
        let mut values = bytes
            .chunks_exact(2)
            .map(|b| half_to_f32(u16::from_le_bytes([b[0], b[1]])));
        let mut take = |n: usize| values.by_ref().take(n).collect::<Vec<f32>>();
        let mut conv = |rows: usize, rows_in: usize, stride: usize| Conv {
            weights: take(rows * rows_in * 3),
            bias: take(rows),
            rows_in,
            stride,
        };
        let convs = [
            conv(128, BINS, 1),
            conv(64, 128, 2),
            conv(64, 64, 2),
            conv(CELLS, 64, 1),
        ];
        let from_input = take(4 * CELLS * CELLS);
        let input_bias = take(4 * CELLS);
        let from_last = take(4 * CELLS * CELLS);
        let own_bias = take(4 * CELLS);
        let last_weights = take(CELLS);
        let last_bias = take(1)[0];
        let table = |f: fn(f64) -> f64| {
            (0..BINS * WINDOW)
                .map(|i| {
                    let (bin, t) = ((i / WINDOW) as f64, (i % WINDOW) as f64);
                    let turn = TAU / WINDOW as f64;
                    ((0.5 - 0.5 * (turn * t).cos()) * f(turn * bin * t)) as f32
                })
                .collect()
        };
        Some(Self {
            file: bytes.to_vec(),
            cos: table(f64::cos),
            sin: table(f64::sin),
            convs,
            from_input,
            from_last,
            lstm_bias: input_bias
                .iter()
                .zip(&own_bias)
                .map(|(a, b)| a + b)
                .collect(),
            last_weights,
            last_bias,
        })
    }

    /// What [`Self::from_bytes`] was given.
    pub(super) fn file(&self) -> &[u8] {
        &self.file
    }

    /// The result for the next `samples`, at most [`STEP`] of them. Fewer are
    /// followed by silence.
    fn next(&self, memory: &mut Memory, samples: &[f32]) -> f32 {
        let mut x = [0f32; CONTEXT + STEP + CONTEXT];
        x[..CONTEXT].copy_from_slice(&memory.context);
        x[CONTEXT..CONTEXT + samples.len()].copy_from_slice(samples);
        memory.context.copy_from_slice(&x[STEP..STEP + CONTEXT]);
        // The end is mirrored, so that the last spectrum is a full one.
        let end = CONTEXT + STEP;
        for i in 0..CONTEXT {
            x[end + i] = x[end - 2 - i];
        }

        let mut y = vec![0f32; BINS * SPECTRA];
        for (bin, row) in y.chunks_exact_mut(SPECTRA).enumerate() {
            let at = bin * WINDOW..(bin + 1) * WINDOW;
            for (s, v) in row.iter_mut().enumerate() {
                let part = &x[s * WINDOW_STEP..][..WINDOW];
                let re = dot(&self.cos[at.clone()], part);
                let im = dot(&self.sin[at.clone()], part);
                *v = (re * re + im * im).sqrt();
            }
        }
        let mut cols = SPECTRA;
        for conv in &self.convs {
            (y, cols) = conv.run(&y, cols);
        }
        debug_assert_eq!((y.len(), cols), (CELLS, 1));

        let gates: Vec<f32> = (0..4 * CELLS)
            .map(|i| {
                let row = i * CELLS..(i + 1) * CELLS;
                dot(&self.from_input[row.clone()], &y)
                    + dot(&self.from_last[row], &memory.last)
                    + self.lstm_bias[i]
            })
            .collect();
        let mut sum = self.last_bias;
        for i in 0..CELLS {
            let [add, keep, new, show] = [0, 1, 2, 3].map(|g| gates[g * CELLS + i]);
            memory.cells[i] = sigmoid(keep) * memory.cells[i] + sigmoid(add) * new.tanh();
            memory.last[i] = sigmoid(show) * memory.cells[i].tanh();
            sum += self.last_weights[i] * memory.last[i].max(0.0);
        }
        sigmoid(sum)
    }
}

/// What the network keeps from one step to the next.
struct Memory {
    context: [f32; CONTEXT],
    last: [f32; CELLS],
    cells: [f32; CELLS],
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// The sum of the products. Nearly all of the network's time is spent here.
/// The app is built for size (`opt-level = "s"`), where a loop over an array
/// stays a loop, so the eight products are written out: the compiler then
/// turns them into SIMD. 9 s of sound then takes 97 ms in WebAssembly, not 210.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (a, b) = (&a[..n], &b[..n]);
    let (mut p, mut q) = ([0f32; 4], [0f32; 4]);
    let (a8, b8) = (a.chunks_exact(8), b.chunks_exact(8));
    let mut rest = 0.0;
    for (x, y) in a8.remainder().iter().zip(b8.remainder()) {
        rest += x * y;
    }
    for (x, y) in a8.zip(b8) {
        let (Ok(x), Ok(y)) = (<&[f32; 8]>::try_from(x), <&[f32; 8]>::try_from(y)) else {
            continue;
        };
        p = [
            p[0] + x[0] * y[0],
            p[1] + x[1] * y[1],
            p[2] + x[2] * y[2],
            p[3] + x[3] * y[3],
        ];
        q = [
            q[0] + x[4] * y[4],
            q[1] + x[5] * y[5],
            q[2] + x[6] * y[6],
            q[3] + x[7] * y[7],
        ];
    }
    rest + (p[0] + q[0]) + (p[1] + q[1]) + (p[2] + q[2]) + (p[3] + q[3])
}

fn half_to_f32(h: u16) -> f32 {
    let exponent = ((h >> 10) & 31) as i32;
    let fraction = (h & 1023) as f32 / 1024.0;
    let size = if exponent == 0 {
        fraction * 2f32.powi(-14)
    } else {
        (1.0 + fraction) * 2f32.powi(exponent - 15)
    };
    if h >> 15 == 1 {
        -size
    } else {
        size
    }
}

/// Seconds of a step.
pub(super) const STEP_S: f64 = STEP as f64 / RATE as f64;
/// The network is run over this much sound before the first result that is
/// kept of a piece, in seconds. In a test of 17 s, 5 of 522 steps then come
/// out the other way (speech or not) than in one run from the start; with
/// 0.5 s 3 did, and with 1 s 5.
pub(super) const WARM_UP_S: f64 = 2.0;

/// Every how many samples one is kept before the resampling to 16 kHz.
pub(super) fn kept_every(sample_rate: u32) -> usize {
    (sample_rate / RATE).max(1) as usize
}

/// Seconds round a step that the resampling reads.
pub(super) fn reach_s(sample_rate: u32) -> f64 {
    let kept_rate = f64::from(sample_rate) / kept_every(sample_rate) as f64;
    let ratio = kept_rate / f64::from(RATE);
    (SINC_HALF * ratio.max(1.0) / SINC_CUT + 2.0) / kept_rate
}

/// Runs the network over a recording, a step at a time.
pub(super) struct SpeechMeter {
    /// The step it starts with. Step 0 starts with the recording.
    first: usize,
    /// Every `factor`-th sample is kept, after a low-pass.
    factor: usize,
    /// Kept samples per 16 kHz sample. Under 1 when the rate is under 16 kHz.
    ratio: f64,
    /// Kept samples of the recording from `kept_from`.
    kept: Vec<f32>,
    kept_from: usize,
    memory: Memory,
    results: Vec<f32>,
}

impl SpeechMeter {
    pub(super) fn new(sample_rate: u32, first: usize) -> Self {
        let factor = kept_every(sample_rate);
        let ratio = sample_rate as f64 / factor as f64 / RATE as f64;
        let reach = SINC_HALF * ratio.max(1.0) / SINC_CUT;
        Self {
            first,
            factor,
            ratio,
            kept: Vec::new(),
            kept_from: ((first * STEP) as f64 * ratio - reach).max(0.0) as usize,
            memory: Memory {
                context: [0.0; CONTEXT],
                last: [0.0; CELLS],
                cells: [0.0; CELLS],
            },
            results: Vec::new(),
        }
    }

    /// Does a small part of the work on `sound`, up to step `end`. `false`
    /// when there is no more.
    pub(super) fn step(&mut self, model: &SpeechModel, sound: &Sound, end: usize) -> bool {
        let n_kept = sound.total.div_ceil(self.factor);
        let n_out = (n_kept as f64 / self.ratio) as usize;
        let n_out = n_out.min(end.saturating_mul(STEP));
        let from = (self.first + self.results.len()) * STEP;
        if from >= n_out {
            return false;
        }
        let to = (from + STEP).min(n_out);
        let reach = SINC_HALF * self.ratio.max(1.0) / SINC_CUT;
        let needed = ((to as f64 * self.ratio + reach) as usize + 2).min(n_kept);
        let have = self.kept_from + self.kept.len();
        if have < needed {
            // Not past the end of the steps asked for: it is not read.
            let last = ((n_out as f64 * self.ratio + reach) as usize + 2).min(n_kept);
            let more = sound.decimated(self.factor, have, (have + DECIM_BLOCK).min(last));
            self.kept.extend(more);
            return true;
        }
        let result = if self.ratio == 1.0 {
            let part = from - self.kept_from..to - self.kept_from;
            model.next(&mut self.memory, &self.kept[part])
        } else {
            let part: Vec<f32> = (from..to).map(|i| self.resampled(i, reach)).collect();
            model.next(&mut self.memory, &part)
        };
        self.results.push(result);
        to < n_out
    }

    /// Sample `i` at 16 kHz: a sinc with a Hann window over the kept samples.
    fn resampled(&self, i: usize, reach: f64) -> f32 {
        let cut = SINC_CUT / self.ratio.max(1.0);
        let centre = i as f64 * self.ratio;
        let lo = ((centre - reach).ceil().max(0.0) as usize).max(self.kept_from);
        let hi = ((centre + reach) as usize + 1).min(self.kept_from + self.kept.len());
        let sum: f64 = (lo..hi)
            .map(|j| {
                let d = j as f64 - centre;
                let x = PI * d * cut;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
                self.kept[j - self.kept_from] as f64
                    * cut
                    * sinc
                    * (0.5 + 0.5 * (PI * d / reach).cos())
            })
            .sum();
        sum as f32
    }

    /// The results so far, from step `first` on.
    pub(super) fn results(self) -> Vec<f32> {
        self.results
    }

    /// Gives the results so far and goes on without them and without the samples
    /// that the next steps don't read.
    fn hand_over(&mut self) -> Vec<f32> {
        let done = std::mem::take(&mut self.results);
        self.first += done.len();
        let reach = SINC_HALF * self.ratio.max(1.0) / SINC_CUT;
        let from = (((self.first * STEP) as f64 * self.ratio - reach).max(0.0)) as usize;
        let old = from.saturating_sub(self.kept_from).min(self.kept.len());
        self.kept.drain(..old);
        self.kept_from += old;
        done
    }
}

/// Whether there is speech in sound that goes on coming in, from the microphone.
/// The network runs once over it. The first [`WARM_UP_S`] are less sure.
pub struct GrowingSpeech {
    meter: SpeechMeter,
    rate: u32,
    /// How likely each step is speech, from step `first` on.
    results: Vec<f32>,
    first: usize,
}

impl GrowingSpeech {
    /// Results kept: 5 minutes.
    const KEPT: usize = (300.0 / STEP_S) as usize;

    /// For sound at `rate`, from about `from_s` on.
    pub fn new(rate: u32, from_s: f64) -> Self {
        // What is read before the first step.
        let before_s = reach_s(rate) + decimation_lead(kept_every(rate)) as f64 / f64::from(rate);
        let from_s = if from_s > 0.0 { from_s + before_s } else { 0.0 };
        let first = (from_s / STEP_S).ceil() as usize;
        Self {
            meter: SpeechMeter::new(rate, first),
            rate,
            results: Vec::new(),
            first,
        }
    }

    /// The first sample that [`Self::hear`] still reads.
    pub fn from(&self) -> u64 {
        let kept = self.meter.kept_from + self.meter.kept.len();
        ((kept * self.meter.factor) as u64)
            .saturating_sub(decimation_lead(self.meter.factor) as u64)
    }

    /// The time up to which there are results, s.
    pub fn until_s(&self) -> f64 {
        (self.first + self.results.len()) as f64 * STEP_S
    }

    /// Goes on with the sound, whose samples from [`Self::from`] to the newest are
    /// `samples`.
    pub fn hear(&mut self, model: &SpeechModel, samples: &[f32]) {
        let from = self.from();
        let total = from + samples.len() as u64;
        // Whole steps, with what the resampling reads after them.
        let end_s = total as f64 / f64::from(self.rate) - reach_s(self.rate);
        let end = (end_s.max(0.0) / STEP_S) as usize;
        let sound = Sound::part(samples, from, total, self.rate);
        while self.meter.first + self.meter.results.len() < end
            && self.meter.step(model, &sound, end)
        {}
        self.results.extend(self.meter.hand_over());
        let extra = self.results.len().saturating_sub(Self::KEPT);
        if extra > Self::KEPT / 10 {
            self.results.drain(..extra);
            self.first += extra;
        }
    }

    /// Whether there is speech at most `near_s` from the time `t`.
    pub fn near(&self, t: f64, near_s: f64) -> bool {
        let step = |t: f64| (t.max(0.0) / STEP_S) as usize;
        let end = (step(t + near_s) + 1).saturating_sub(self.first);
        let hi = end.min(self.results.len());
        let lo = step(t - near_s).saturating_sub(self.first).min(hi);
        self.results[lo..hi].iter().any(|r| *r > SPEECH)
    }
}

/// How likely each 32 ms of a stretch is speech.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Speech {
    /// 0 to 1.
    pub results: Vec<f32>,
    /// Where the first result starts, in seconds from the stretch's start: 0,
    /// or a little before it.
    pub offset_s: f64,
    pub duration_s: f64,
}

impl Speech {
    /// Runs `model` over the whole of `samples`.
    pub fn measure(model: &SpeechModel, samples: &[f32], sample_rate: u32) -> Self {
        let sound = Sound::whole(samples, sample_rate);
        let mut meter = SpeechMeter::new(sample_rate, 0);
        while meter.step(model, &sound, usize::MAX) {}
        Self {
            results: meter.results(),
            offset_s: 0.0,
            duration_s: samples.len() as f64 / sample_rate.max(1) as f64,
        }
    }

    /// Seconds from the stretch's start that there are results for.
    pub fn measured_s(&self) -> f64 {
        (self.results.len() as f64 * STEP_S + self.offset_s).clamp(0.0, self.duration_s)
    }

    /// Start and end of each stretch of speech, in seconds.
    pub(super) fn stretches(&self) -> Vec<(f64, f64)> {
        super::rhythm::runs_of(self.results.iter().map(|r| *r > SPEECH))
            .into_iter()
            .map(|(a, b)| {
                (
                    (a as f64 * STEP_S + self.offset_s).max(0.0),
                    ((b + 1) as f64 * STEP_S + self.offset_s).min(self.duration_s),
                )
            })
            .filter(|(a, b)| b > a)
            .collect()
    }

    /// Whether there is speech anywhere.
    pub fn any(&self) -> bool {
        self.results.iter().any(|r| *r > SPEECH)
    }

    /// Whether there is speech at most `near_s` from `t`, in seconds from the
    /// stretch's start.
    pub fn near(&self, t: f64, near_s: f64) -> bool {
        let step = |t: f64| ((t - self.offset_s).max(0.0) / STEP_S) as usize;
        let to = (step(t + near_s) + 1).min(self.results.len());
        let from = step(t - near_s).min(to);
        self.results[from..to].iter().any(|r| *r > SPEECH)
    }

    /// Whether the voice in `track` is a person speaking: the network was
    /// trained on speech and hears nothing in most animal voices.
    pub(super) fn covers(&self, track: &VoiceTrack) -> bool {
        let (mut voiced, mut speech) = (0usize, 0usize);
        for frame in track.frames.iter().filter(|f| f.f0_hz.is_some()) {
            voiced += 1;
            let step = (frame.time_s - self.offset_s) / STEP_S;
            let result = self.results.get(step as usize);
            speech += usize::from(result.is_some_and(|r| *r > SPEECH));
        }
        voiced > 0 && speech as f64 >= MIN_SPEECH_SHARE * voiced as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats() {
        for (h, f) in [
            (0x0000, 0.0),
            (0x3c00, 1.0),
            (0xc000, -2.0),
            (0x3555, 0.333_251_95),
            (0x7bff, 65_504.0),
            (0x0001, 5.960_464_5e-8),
            (0x0400, 6.103_515_6e-5),
        ] {
            assert_eq!(half_to_f32(h), f, "{h:#06x}");
        }
    }

    #[test]
    fn other_files_are_refused() {
        assert!(SpeechModel::from_bytes(&[]).is_none());
        assert!(SpeechModel::from_bytes(b"<!DOCTYPE html>").is_none());
    }
}
