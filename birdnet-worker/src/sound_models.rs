//! Small networks: Basic Pitch hears notes, the first layer of Whisper tiny hears
//! speech sounds, EfficientAT hears voices and instruments, and Beat This! hears beats. `oversample_ipc::sound_models` has what they read
//! and what they give.

use crate::resample::StreamResampler;
use oversample_ipc::sound_models::{SoundModel, NOTES};
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use std::io::Cursor;
use std::sync::Arc;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::internal::*;

/// Mel bands of the speech network, and how many columns a window has.
const MELS: usize = 80;
const COLUMNS: usize = 200;
/// The spectrum behind a column: samples in it, and from one to the next.
const FFT: usize = 400;
const HOP: usize = 160;
/// The same for the network that hears beats.
const BEAT_MELS: usize = 128;
const BEAT_COLUMNS: usize = 500;
const BEAT_FFT: usize = 1024;
const BEAT_HOP: usize = 441;
/// And for the one that hears voices and instruments.
const PLAYER_MELS: usize = 128;
const PLAYER_COLUMNS: usize = 300;
const PLAYER_FFT: usize = 1024;
const PLAYER_HOP: usize = 320;
/// Samples of a column's sound that count.
const PLAYER_HANN: usize = 800;

type Net = Arc<TypedRunnableModel>;

#[derive(Default)]
pub struct SoundModels {
    notes: Option<Net>,
    speech: Option<(Net, LogMel)>,
    beats: Option<(Net, Mel)>,
    players: Option<(Net, Mel)>,
}

impl SoundModels {
    pub fn load(&mut self, model: SoundModel, bytes: &[u8]) -> TractResult<()> {
        let shape: &[usize] = match model {
            SoundModel::Notes => &[1, SoundModel::Notes.window(), 1],
            SoundModel::Speech => &[1, MELS, COLUMNS],
            SoundModel::Beats => &[1, BEAT_COLUMNS, BEAT_MELS],
            SoundModel::Players => &[1, 1, PLAYER_MELS, PLAYER_COLUMNS],
        };
        let mut m = tract_onnx::onnx()
            .model_for_read(&mut Cursor::new(bytes))?
            .with_input_fact(0, f32::fact(shape).into())?;
        if model == SoundModel::Notes {
            // Its third output, a finer pitch line, is not used.
            m = m.with_outputs_by_name(["StatefulPartitionedCall:1", "StatefulPartitionedCall:2"])?;
        }
        let net = m.into_optimized()?.into_runnable()?;
        match model {
            SoundModel::Notes => self.notes = Some(net),
            SoundModel::Speech => self.speech = Some((net, LogMel::new())),
            SoundModel::Beats => self.beats = Some((net, beat_mel())),
            SoundModel::Players => self.players = Some((net, player_mel())),
        }
        Ok(())
    }

    /// `ToWorker::Hear`.
    pub fn hear(
        &mut self,
        model: SoundModel,
        samples: &[f32],
        source_rate: u32,
        lead: i32,
        windows: u32,
        late: u32,
    ) -> TractResult<Vec<f32>> {
        if source_rate == 0 {
            bail!("no sample rate");
        }
        let mut sound = Vec::new();
        let mut resampler = StreamResampler::new(source_rate, model.rate());
        resampler.push(samples, &mut sound);
        resampler.finish(&mut sound);
        let origin = f64::from(lead) * f64::from(model.rate()) / f64::from(source_rate);
        let late = (late as usize).min(model.latest());
        let first = origin.round() as isize - (model.before() + late * model.hop()) as isize;
        let mut out = Vec::new();
        for w in 0..windows as usize {
            let at = first + (w * model.step()) as isize;
            let window: Vec<f32> = (at..at + model.window() as isize)
                .map(|i| usize::try_from(i).ok().and_then(|i| sound.get(i)))
                .map(|x| x.copied().unwrap_or(0.0))
                .collect();
            out.extend(self.window(model, &window, late)?);
        }
        Ok(out)
    }

    /// The readings of one window that are used, or those `late` later.
    fn window(&mut self, model: SoundModel, x: &[f32], late: usize) -> TractResult<Vec<f32>> {
        if x.iter().all(|x| *x == 0.0) {
            return Ok(vec![0.0; model.frames() * model.values()]);
        }
        let skip = model.before() / model.hop() + late;
        let used = skip..skip + model.frames();
        match model {
            SoundModel::Notes => {
                let net = self.notes.as_ref().context("no network for notes")?;
                let r = net.run(tvec!(Tensor::from_shape(&[1, x.len(), 1], x)?.into()))?;
                let (held, starts) = (r[0].to_plain_array_view::<f32>()?, r[1].to_plain_array_view::<f32>()?);
                let (held, starts) = (held.as_slice(), starts.as_slice());
                let (held, starts) = held.zip(starts).context("notes: not one block")?;
                let row = |of: &[f32], t: usize| of[t * NOTES..(t + 1) * NOTES].to_vec();
                Ok(used
                    .flat_map(|t| [row(held, t), row(starts, t)].concat())
                    .collect())
            }
            SoundModel::Speech => {
                let (net, mel) = (self.speech.as_mut()).context("no network for speech")?;
                let mel = Tensor::from_shape(&[1, MELS, COLUMNS], &mel.of(x))?;
                let r = net.run(tvec!(mel.into()))?;
                let r = r[0].to_plain_array_view::<f32>()?;
                let r = r.as_slice().context("speech: not one block")?;
                let n = model.values();
                Ok(r[used.start * n..used.end * n].to_vec())
            }
            SoundModel::Beats => {
                let (net, mel) = (self.beats.as_mut()).context("no network for beats")?;
                let mut columns = Vec::with_capacity(BEAT_COLUMNS * BEAT_MELS);
                mel.of(x, BEAT_COLUMNS, |bin| bin.norm(), |v| columns.push((1000.0 * v).ln_1p()));
                let columns = Tensor::from_shape(&[1, BEAT_COLUMNS, BEAT_MELS], &columns)?;
                let r = net.run(tvec!(columns.into()))?;
                let r = r[0].to_plain_array_view::<f32>()?;
                let r = r.as_slice().context("beats: not one block")?;
                let n = model.values();
                Ok(r[used.start * n..used.end * n].to_vec())
            }
            SoundModel::Players => {
                let (net, mel) = (self.players.as_mut()).context("no network for players")?;
                let columns = Tensor::from_shape(&[1, 1, PLAYER_MELS, PLAYER_COLUMNS], &player_columns(mel, x))?;
                let r = net.run(tvec!(columns.into()))?;
                let r = r[0].to_plain_array_view::<f32>()?;
                let r = r.as_slice().context("players: not one block")?;
                let n = model.values();
                Ok(r[used.start * n..used.end * n].to_vec())
            }
        }
    }
}

/// Sound as mel bands, with a Hann window around each column's time.
struct Mel {
    fft: Arc<dyn RealToComplex<f32>>,
    hann: Vec<f32>,
    hop: usize,
    /// For each band its first bin and the weights from there on.
    bands: Vec<(usize, Vec<f32>)>,
}

impl Mel {
    /// `count` bands of Slaney's scale between two frequencies. `even`: a band's weights have the
    /// same sum whatever its width; if not, each has 1 in the middle. `scale` is a
    /// factor on all weights.
    fn new(rate: u32, fft: usize, hop: usize, count: usize, range: [f64; 2], even: bool, scale: f64) -> Self {
        // Even steps up to 1 kHz, then even ratios.
        let ratio = 6.4f64.ln() / 27.0;
        let hz = |mel: f64| {
            if mel < 15.0 {
                mel * 200.0 / 3.0
            } else {
                1000.0 * (ratio * (mel - 15.0)).exp()
            }
        };
        let mel = |hz: f64| {
            if hz < 1000.0 {
                hz * 3.0 / 200.0
            } else {
                15.0 + (hz / 1000.0).ln() / ratio
            }
        };
        let [low, high] = range.map(mel);
        let edge = |i: usize| hz(low + (high - low) * i as f64 / (count + 1) as f64);
        let bands = (0..count)
            .map(|b| {
                let (low, top, high) = (edge(b), edge(b + 1), edge(b + 2));
                let size = scale * if even { 2.0 / (high - low) } else { 1.0 };
                let weight = |bin: usize| {
                    let f = bin as f64 * f64::from(rate) / fft as f64;
                    let w = ((f - low) / (top - low)).min((high - f) / (high - top));
                    (w.max(0.0) * size) as f32
                };
                let bins: Vec<usize> = (0..=fft / 2).filter(|&k| weight(k) > 0.0).collect();
                let first = bins.first().copied().unwrap_or(0);
                (first, bins.into_iter().map(weight).collect())
            })
            .collect();
        let turn = std::f32::consts::TAU / fft as f32;
        let hann = (0..fft).map(|i| 0.5 - 0.5 * (turn * i as f32).cos()).collect();
        Self::with(hann, hop, bands)
    }

    fn with(hann: Vec<f32>, hop: usize, bands: Vec<(usize, Vec<f32>)>) -> Self {
        Self {
            fft: RealFftPlanner::new().plan_fft_forward(hann.len()),
            hann,
            hop,
            bands,
        }
    }

    /// Gives `out` the bands of the first column, then of the next, up to `columns`.
    /// `size` is what a bin counts as.
    fn of(&self, x: &[f32], columns: usize, size: impl Fn(&Complex<f32>) -> f32, mut out: impl FnMut(f32)) {
        let mut frame = self.fft.make_input_vec();
        let mut spectrum = self.fft.make_output_vec();
        // At the ends the sound is read backwards again.
        let last = x.len() as isize - 1;
        let at = |i: isize| x[if i > last { 2 * last - i } else { i.abs() } as usize];
        for t in 0..columns {
            let from = (t * self.hop) as isize - self.hann.len() as isize / 2;
            for (i, (f, w)) in frame.iter_mut().zip(&self.hann).enumerate() {
                *f = at(from + i as isize) * w;
            }
            self.fft
                .process(&mut frame, &mut spectrum)
                .expect("buffers made for this transform");
            for (first, weights) in &self.bands {
                let bins = weights.iter().zip(&spectrum[*first..]);
                out(bins.map(|(w, s)| w * size(s)).sum());
            }
        }
    }
}

/// Whisper's input: the levels of 80 mel bands every 10 ms, from the loudest
/// down to 80 dB under it.
struct LogMel(Mel);

impl LogMel {
    fn new() -> Self {
        let rate = SoundModel::Speech.rate();
        Self(Mel::new(rate, FFT, HOP, MELS, [0.0, 8000.0], true, 1.0))
    }

    /// One band after another, [`COLUMNS`] values each.
    fn of(&self, x: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0f32; MELS * COLUMNS];
        let mut i = 0;
        self.0.of(x, COLUMNS, Complex::norm_sqr, |power| {
            out[i % MELS * COLUMNS + i / MELS] = power.max(1e-10).log10();
            i += 1;
        });
        let loudest = out.iter().copied().fold(f32::MIN, f32::max);
        for v in &mut out {
            *v = (v.max(loudest - 8.0) + 4.0) / 4.0;
        }
        out
    }
}

/// The mel bands that Beat This! reads, before the logarithm.
fn beat_mel() -> Mel {
    let rate = SoundModel::Beats.rate();
    let scale = 1.0 / (BEAT_FFT as f64).sqrt();
    Mel::new(rate, BEAT_FFT, BEAT_HOP, BEAT_MELS, [30.0, 11_000.0], false, scale)
}

/// The mel bands of EfficientAT: Kaldi's scale, up to 15 kHz.
fn player_mel() -> Mel {
    let rate = f64::from(SoundModel::Players.rate());
    let mel = |hz: f64| 1127.0 * (1.0 + hz / 700.0).ln();
    let width = mel(15_000.0) / (PLAYER_MELS + 1) as f64;
    let bands = (0..PLAYER_MELS)
        .map(|b| {
            let weight = |bin: usize| {
                let at = mel(bin as f64 * rate / PLAYER_FFT as f64) / width - b as f64;
                at.min(2.0 - at).max(0.0) as f32
            };
            let bins: Vec<usize> = (0..PLAYER_FFT / 2).filter(|&k| weight(k) > 0.0).collect();
            let first = bins.first().copied().unwrap_or(0);
            (first, bins.into_iter().map(weight).collect())
        })
        .collect();
    let edge = (PLAYER_FFT - PLAYER_HANN) / 2;
    let turn = std::f32::consts::TAU / (PLAYER_HANN - 1) as f32;
    let mut hann = vec![0.0; PLAYER_FFT];
    for (i, w) in hann[edge..edge + PLAYER_HANN].iter_mut().enumerate() {
        *w = 0.5 - 0.5 * (turn * i as f32).cos();
    }
    Mel::with(hann, PLAYER_HOP, bands)
}

/// What EfficientAT reads: one band after another, [`PLAYER_COLUMNS`] values each.
fn player_columns(mel: &Mel, x: &[f32]) -> Vec<f32> {
    let sharper: Vec<f32> = x.windows(2).map(|x| x[1] - 0.97 * x[0]).collect();
    let mut out = vec![0.0f32; PLAYER_MELS * PLAYER_COLUMNS];
    let mut i = 0;
    mel.of(&sharper, PLAYER_COLUMNS, Complex::norm_sqr, |power| {
        out[i % PLAYER_MELS * PLAYER_COLUMNS + i / PLAYER_MELS] = ((power + 1e-5).ln() + 4.5) / 5.0;
        i += 1;
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../research/small-models/app/");
    const RATE: u32 = 44_100;

    fn sound() -> Vec<f32> {
        let bytes = std::fs::read(format!("{APP}test.wav")).unwrap();
        let samples = bytes[44..].chunks_exact(2);
        samples
            .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
            .collect()
    }

    /// What onnxruntime gives: held notes, starts, mel bands, speech sounds.
    fn answers() -> [Vec<f32>; 4] {
        let bytes = std::fs::read(format!("{APP}test.bin")).unwrap();
        let mut all = bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()));
        [172 * 88, 172 * 88, 80 * 200, 100 * 8].map(|n| all.by_ref().take(n).collect())
    }

    fn models() -> SoundModels {
        let mut m = SoundModels::default();
        for model in SoundModel::IN_APP {
            let bytes = std::fs::read(format!("{APP}{}", model.file())).unwrap();
            m.load(model, &bytes).unwrap();
        }
        m
    }

    fn mean_difference(a: &[f32], b: &[f32]) -> f32 {
        assert_eq!(a.len(), b.len());
        a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / a.len() as f32
    }

    #[test]
    fn notes_are_those_of_onnxruntime() {
        let [held, starts, ..] = answers();
        let (mut m, x) = (models(), sound());
        // The reference reads the first 43844 samples, so its reading 15 is this
        // one's first when the part starts 15 readings into the sound.
        let lead = (15.0 * 256.0 * f64::from(RATE) / 22_050.0) as i32;
        let r = m.hear(SoundModel::Notes, &x[..2 * RATE as usize], RATE, lead, 1, 0).unwrap();
        let rows: Vec<&[f32]> = r.chunks_exact(NOTES).collect();
        let ours = |odd: usize| rows.iter().skip(odd).step_by(2).copied().collect::<Vec<_>>().concat();
        let used = 15 * NOTES..157 * NOTES;
        assert!(mean_difference(&ours(0), &held[used.clone()]) < 2e-3);
        assert!(mean_difference(&ours(1), &starts[used]) < 2e-3);
        assert!(ours(0).iter().filter(|v| **v > 0.5).count() > 100);
    }

    #[test]
    fn speech_sounds_are_those_of_onnxruntime() {
        let [_, _, mel, sounds] = answers();
        let (mut m, x) = (models(), sound());
        let x = &x[2 * RATE as usize..];
        let mut at_16k = Vec::new();
        let mut resampler = StreamResampler::new(RATE, 16_000);
        resampler.push(x, &mut at_16k);
        resampler.finish(&mut at_16k);
        at_16k.resize(32_000, 0.0);
        let ours = LogMel::new().of(&at_16k);
        assert!(mean_difference(&ours, &mel) < 0.01, "{}", mean_difference(&ours, &mel));
        let r = m.hear(SoundModel::Speech, x, RATE, RATE as i32 / 2, 1, 0).unwrap();
        let used = &sounds[25 * 8..75 * 8];
        let kind = |r: &[f32]| (0..6).max_by(|a, b| r[*a].total_cmp(&r[*b])).unwrap();
        let same = (r.chunks_exact(8).zip(used.chunks_exact(8))).filter(|(a, b)| kind(a) == kind(b));
        assert!(same.count() >= 48);
    }

    /// Voices and instruments, from the first 3 s of the sound.
    #[test]
    fn players_are_those_of_onnxruntime() {
        let bytes = std::fs::read(format!("{APP}players.bin")).unwrap();
        let mut all = bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()));
        let mel: Vec<f32> = all.by_ref().take(PLAYER_MELS * PLAYER_COLUMNS).collect();
        let answer: Vec<f32> = all.collect();
        let (mut m, x) = (models(), sound());
        let mut at_32k = Vec::new();
        let mut resampler = StreamResampler::new(RATE, 32_000);
        resampler.push(&x, &mut at_32k);
        resampler.finish(&mut at_32k);
        at_32k.resize(SoundModel::Players.window(), 0.0);
        let ours = player_columns(&player_mel(), &at_32k);
        assert!(mean_difference(&ours, &mel) < 0.03, "{}", mean_difference(&ours, &mel));
        // The window's middle second.
        let r = m.hear(SoundModel::Players, &x, RATE, RATE as i32, 1, 0).unwrap();
        let n = SoundModel::Players.values();
        let used = &answer[25 * n..50 * n];
        assert!(mean_difference(&r, used) < 0.02, "{}", mean_difference(&r, used));
    }

    /// Live sound: the readings up to the newest sound, from a window that ends
    /// there. They are about the same as with sound after them.
    #[test]
    fn late_readings_are_of_the_same_moments() {
        let (mut m, x) = (models(), sound());
        for (model, end_s, least) in [(SoundModel::Notes, 1.9, 0.97), (SoundModel::Speech, 3.6, 0.8)] {
            let own = (end_s - model.step_s()) * f64::from(RATE);
            let usual = m.hear(model, &x, RATE, own as i32, 1, 0).unwrap();
            let late = model.latest() as u32;
            // Nothing after the last reading.
            let known = &x[..(end_s * f64::from(RATE)) as usize];
            let live = m.hear(model, known, RATE, own as i32, 1, late).unwrap();
            assert_eq!(live.len(), usual.len());
            let n = model.values();
            let same = |(a, b): &(&[f32], &[f32])| match model {
                SoundModel::Notes => mean_difference(a, b) < 0.03,
                _ => {
                    let kind = |r: &[f32]| (0..6).max_by(|a, b| r[*a].total_cmp(&r[*b]));
                    kind(a) == kind(b)
                }
            };
            let share = usual.chunks_exact(n).zip(live.chunks_exact(n)).filter(same).count();
            let share = share as f64 / model.frames() as f64;
            assert!(share >= least, "{model:?}: {share}");
        }
    }

    /// The model's file is not in the repository: put it in `dev-models/`
    /// (`research/small-models/beat_app.py export` makes it).
    #[test]
    fn beats_of_drums_are_at_the_drums() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../dev-models/beat-this-small-fp16.onnx");
        let Ok(bytes) = std::fs::read(file) else {
            eprintln!("skipped: no {file}");
            return;
        };
        assert_eq!(bytes.len() as u64, oversample_ipc::classifier::catalog::BEATS.size);
        let mut m = SoundModels::default();
        m.load(SoundModel::Beats, &bytes).unwrap();
        // Two beats a second in bars of four: a low drum at the first and third, a
        // noise at the others, and a chord that changes with the bar.
        let rate = 22_050usize;
        let mut noise = 1u32;
        let x: Vec<f32> = (0..rate * 14)
            .map(|i| {
                let t = i as f32 / rate as f32;
                let (beat, since) = ((t * 2.0) as usize, (t * 2.0).fract() / 2.0);
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = noise as f32 / u32::MAX as f32 - 0.5;
                let tau = std::f32::consts::TAU;
                let drum = match beat % 4 {
                    0 => 0.8 * (tau * 60.0 * since).sin() * (-9.0 * since).exp(),
                    2 => 0.5 * (tau * 60.0 * since).sin() * (-14.0 * since).exp(),
                    _ => 0.5 * hiss * (-22.0 * since).exp(),
                };
                let root = [220.0, 174.6, 130.8, 196.0][beat / 4 % 4];
                let chord: f32 = [1.0, 1.25, 1.5].iter().map(|f| (tau * root * f * t).sin()).sum();
                drum + 0.05 * chord
            })
            .collect();
        let r = m.hear(SoundModel::Beats, &x, rate as u32, 0, 2, 0).unwrap();
        assert_eq!(r.len(), 2 * 350 * 2);
        let heard: Vec<usize> = (0..700).filter(|t| r[2 * t] > 0.0).collect();
        let near = |t: &usize| [0, 1, 2, 23, 24].contains(&(t % 25));
        assert!(heard.len() > 26, "{heard:?}");
        assert!(heard.iter().all(near), "{heard:?}");
        let firsts: Vec<usize> = (0..700).filter(|t| r[2 * t + 1] > 0.0).collect();
        assert!(firsts.len() >= 5, "{firsts:?}");
        assert!(firsts.iter().all(|t| [0, 1, 2, 98, 99].contains(&(t % 100))), "{firsts:?}");
    }

    #[test]
    fn silence_and_missing_sound_give_zeros() {
        let mut m = models();
        for model in SoundModel::IN_APP {
            let r = m.hear(model, &vec![0.0; 30_000], 48_000, 0, 2, 0).unwrap();
            assert_eq!(r.len(), 2 * model.frames() * model.values());
            assert!(r.iter().all(|v| *v == 0.0));
        }
        assert!(SoundModels::default().hear(SoundModel::Notes, &[0.1; 9000], 48_000, 0, 1, 0).is_err());
    }

    #[test]
    fn a_window_s_reading_does_not_depend_on_what_is_asked_with_it() {
        let (mut m, x) = (models(), sound());
        for model in SoundModel::IN_APP {
            let step = (model.step_s() * f64::from(RATE)).round() as usize;
            let around = (model.around_s() * f64::from(RATE)) as usize;
            // The first window that has all the sound before it.
            let n = around.div_ceil(step);
            let all = m.hear(model, &x, RATE, 0, n as u32 + 1, 0).unwrap();
            let last = m.hear(model, &x[n * step - around..], RATE, around as i32, 1, 0).unwrap();
            let d = mean_difference(&all[all.len() / (n + 1) * n..], &last);
            assert!(d < 0.02, "{model:?}: {d}");
        }
    }
}
