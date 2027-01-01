//! What live sound goes through before it is played: the filters, the playback mode, the
//! pitch shift and the gain. Each channel has its own state, which is kept from one
//! chunk to the next.

use crate::audio::playback::apply_gain;
use crate::audio::streaming_playback::{apply_filters, live_mover, LiveHet, PlaybackParams};
use crate::dsp::band_shift::{BandMoves, LiveBandMover};
use crate::dsp::pitch_shift::pitch_shift_realtime;
use crate::dsp::zc_divide::{zc_divide_with_level, ClickLevel};
use crate::state::PlaybackMode;
use oversample_core::audio::stereo::mix_stereo;

/// Crossfade length (samples) between consecutive output chunks to
/// eliminate any residual boundary discontinuity after overlap-save.
const LISTEN_CROSSFADE: usize = 256;
/// Samples of earlier audio the pitch shifter is given before each new live
/// chunk: 8 grains, by which its grains have lined up with each other.
const PS_LISTEN_WARMUP: usize = 2048;

/// How many recent input samples to prepend to each chunk before applying
/// the bandpass/EQ filter. The IIR filters are stateless across calls, so
/// without warmup the per-chunk transients click at chunk boundaries.
const FILTER_WARMUP_SAMPLES: usize = 1024;

/// Persistent state for live pitch shift and the live filter.
struct ListenDspState {
    /// The newest input samples: the last chunk and the
    /// [`PS_LISTEN_WARMUP`] samples before it.
    context: Vec<f32>,
    /// Tail of the previous returned chunk, used for crossfade.
    prev_tail: Vec<f32>,
    /// Recent input samples kept around to seed the IIR bandpass filter
    /// at the start of each chunk so its transient settles before the
    /// audible portion. Up to FILTER_WARMUP_SAMPLES long.
    filter_tail: Vec<f32>,
    /// Highest input sample level since listening started: live ZC
    /// compresses its clicks below it, as file playback does below the
    /// file's peak.
    zc_peak: f32,
}

impl ListenDspState {
    const fn new() -> Self {
        Self {
            context: Vec::new(),
            prev_tail: Vec::new(),
            filter_tail: Vec::new(),
            zc_peak: 0.0,
        }
    }

    fn clear(&mut self) {
        self.context.clear();
        self.prev_tail.clear();
        self.filter_tail.clear();
        self.zc_peak = 0.0;
    }
}

/// Stateful live DSP for one channel. Heterodyne oscillators and filters, and
/// the pitch shifter's earlier samples, all carry over between chunks, so each channel
/// needs its own or the channels would feed into each other.
pub(super) struct LiveChannelDsp {
    het: LiveHet,
    listen: ListenDspState,
    /// Raises or lowers the PS output. None while the offset is 0.
    offset: Option<LiveBandMover>,
}

impl LiveChannelDsp {
    fn new() -> Self {
        Self {
            het: LiveHet::new(),
            listen: ListenDspState::new(),
            offset: None,
        }
    }

    pub(super) fn reset(&mut self) {
        self.het.reset();
        self.listen.clear();
        self.offset = None;
    }
}

/// Left and right DSP state. Mono output uses only the first entry.
pub(super) type LiveDsp = [LiveChannelDsp; 2];

pub(super) fn new_live_dsp() -> LiveDsp {
    [LiveChannelDsp::new(), LiveChannelDsp::new()]
}

/// Apply the bandpass/EQ filter step with warmup-tail continuity so IIR
/// transients don't click at chunk boundaries. Returns input unchanged when
/// no filter is active.
fn apply_live_filter(
    input: &[f32],
    sample_rate: u32,
    params: &PlaybackParams,
    dsp_state: &mut ListenDspState,
) -> Vec<f32> {
    // Fast path: no filter / notch / spectral subtraction enabled at all.
    if !params.filter_enabled && !params.notch_enabled && !params.noise_reduce_enabled {
        // Still update the warmup tail in case the filter gets enabled later.
        let take = input.len().min(FILTER_WARMUP_SAMPLES);
        dsp_state.filter_tail = input[input.len() - take..].to_vec();
        return input.to_vec();
    }

    let warmup_len = dsp_state.filter_tail.len().min(FILTER_WARMUP_SAMPLES);
    let mut buf = Vec::with_capacity(warmup_len + input.len());
    if warmup_len > 0 {
        let start = dsp_state.filter_tail.len() - warmup_len;
        buf.extend_from_slice(&dsp_state.filter_tail[start..]);
    }
    buf.extend_from_slice(input);

    let filtered = apply_filters(&buf, sample_rate, params);

    // Save the new tail (raw input, not filtered — we want the IIR transient
    // recomputed with each chunk's actual recent past).
    let take = input.len().min(FILTER_WARMUP_SAMPLES);
    dsp_state.filter_tail = input[input.len() - take..].to_vec();

    if filtered.len() > warmup_len {
        filtered[warmup_len..].to_vec()
    } else {
        filtered
    }
}

/// Pitch shift one chunk of live audio by `factor`, continuing from the
/// chunks before it (kept in `dsp_state`). Used by PS, and by the other modes
/// when a pitch shift is added to them.
fn listen_pitch_shift(
    dsp_state: &mut ListenDspState,
    new_samples: &[f32],
    factor: crate::dsp::pitch_shift::PitchFactor,
) -> Vec<f32> {
    // The pitch shifter's cost grows with the audio it is given and
    // it needs only a few grains before the new samples, so it gets
    // the new samples and PS_LISTEN_WARMUP before them.
    dsp_state.context.extend_from_slice(new_samples);
    let needed = new_samples.len() + PS_LISTEN_WARMUP;
    if dsp_state.context.len() > needed {
        let excess = dsp_state.context.len() - needed;
        dsp_state.context.drain(..excess);
    }
    let full_output = pitch_shift_realtime(&dsp_state.context, factor);

    // Keep the output for the new samples
    let chunk_len = new_samples.len();
    let extracted = if full_output.len() >= chunk_len {
        &full_output[full_output.len() - chunk_len..]
    } else {
        &full_output[..]
    };
    let mut result = extracted.to_vec();

    // Crossfade start of this chunk with end of previous chunk
    let fade = LISTEN_CROSSFADE
        .min(result.len())
        .min(dsp_state.prev_tail.len());
    for i in 0..fade {
        let t = i as f32 / fade as f32; // 0→1
        result[i] = dsp_state.prev_tail[i] * (1.0 - t) + result[i] * t;
    }

    // Save tail of current result for next crossfade
    dsp_state.prev_tail.clear();
    let tail_start = result.len().saturating_sub(LISTEN_CROSSFADE);
    dsp_state.prev_tail.extend_from_slice(&result[tail_start..]);

    result
}

/// One buffer of one input channel through the filters and the playback mode,
/// for one output channel, or for left and right (`sides` 1 or 2).
///
/// Reads everything from the unified HFR signals via `params`. Live audio
/// can't be slowed down, so a time expansion is left out (the UI shows a toast
/// when TE is selected during live listening).
fn process_live_mode(
    input: &[f32],
    sample_rate: u32,
    channel_dsp: &mut LiveChannelDsp,
    params: &PlaybackParams,
    sides: usize,
) -> Vec<Vec<f32>> {
    let filtered = apply_live_filter(input, sample_rate, params, &mut channel_dsp.listen);
    match params.mode {
        PlaybackMode::Heterodyne => channel_dsp
            .het
            .process(&filtered, sample_rate, params, sides),
        PlaybackMode::ZeroCrossing => {
            let dsp_state = &mut channel_dsp.listen;
            let input_peak = input.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            dsp_state.zc_peak = dsp_state.zc_peak.max(input_peak);
            let out = zc_divide_with_level(
                &filtered,
                sample_rate,
                params.zc_factor as u32,
                params.filter_enabled,
                params.zc_lowest_bat_hz,
                ClickLevel::playback(dsp_state.zc_peak),
            );
            vec![out; sides]
        }
        PlaybackMode::Normal | PlaybackMode::TimeExpansion | PlaybackMode::PitchShift => {
            vec![filtered; sides]
        }
    }
}

/// The rest of the live pipeline for one output channel: the pitch shift, the
/// PS offset and the gain.
fn finish_live_output(
    mut out: Vec<f32>,
    sample_rate: u32,
    channel_dsp: &mut LiveChannelDsp,
    params: &PlaybackParams,
) -> Vec<f32> {
    let pitch = params.pitch();
    let listen = &mut channel_dsp.listen;
    if pitch.is_bypass() {
        listen.context.clear();
        listen.prev_tail.clear();
    } else {
        out = listen_pitch_shift(listen, &out, pitch);
    }
    let offset = params.offset_hz();
    if offset == 0.0 {
        channel_dsp.offset = None;
    } else {
        out = live_mover(&mut channel_dsp.offset, sample_rate, 1)
            .process(&out, &BandMoves::whole(offset, sample_rate))
            .remove(0);
    }
    // Live monitoring gain — separate from playback gain so the user can
    // tune live volume independently. AGC/AutoPeak don't apply here (no
    // file to scan, and a live AGC pass would be a future feature).
    apply_gain(&mut out, params.live_gain_db);
    out
}

/// Run each input channel through the live DSP using that channel's own state.
/// One input gives left and right when the mode makes them
/// ([`PlaybackParams::makes_stereo`]), and two inputs are then mixed first.
/// `mute_output` gives silence (the "Mic warm-up / Ready" state).
pub(super) fn process_live_channels(
    inputs: &[&[f32]],
    sample_rate: u32,
    dsp: &mut LiveDsp,
    params: &PlaybackParams,
    mute_output: bool,
) -> Vec<Vec<f32>> {
    if mute_output {
        dsp.iter_mut().for_each(LiveChannelDsp::reset);
        return inputs.iter().map(|input| vec![0.0; input.len()]).collect();
    }
    let outputs = if params.makes_stereo(sample_rate) {
        match *inputs {
            [left, right, ..] => {
                let mono = mix_stereo(left, right);
                process_live_mode(&mono, sample_rate, &mut dsp[0], params, 2)
            }
            [input] => process_live_mode(input, sample_rate, &mut dsp[0], params, 2),
            [] => Vec::new(),
        }
    } else {
        inputs
            .iter()
            .zip(dsp.iter_mut())
            .flat_map(|(input, d)| process_live_mode(input, sample_rate, d, params, 1))
            .collect()
    };
    outputs
        .into_iter()
        .zip(dsp.iter_mut())
        .map(|(out, d)| finish_live_output(out, sample_rate, d, params))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::pitch_shift::PitchFactor;
    use crate::state::GainMode;

    const SAMPLE_RATE: u32 = 192_000;
    const CHUNK: usize = 4096;

    fn params(mode: PlaybackMode) -> PlaybackParams {
        PlaybackParams {
            het_freq: 40_000.0,
            het_cutoff: 15_000.0,
            zc_factor: 8.0,
            zc_lowest_bat_hz: crate::dsp::ultrasonic::DEFAULT_LOWEST_BAT_HZ,
            gain_mode: GainMode::Off,
            ..PlaybackParams::preview(mode, 10.0, PitchFactor::down(10.0), None, 0.0)
        }
    }

    fn tone(freq: f64, start: usize, len: usize) -> Vec<f32> {
        (start..start + len)
            .map(|i| {
                let t = i as f64 / SAMPLE_RATE as f64;
                (0.5 * (std::f64::consts::TAU * freq * t).sin()) as f32
            })
            .collect()
    }

    /// Runs `chunks` chunks of a tone through one channel on its own.
    fn run_mono(mode: PlaybackMode, freq: f64, chunks: usize) -> Vec<Vec<f32>> {
        let params = params(mode);
        let mut dsp = new_live_dsp();
        (0..chunks)
            .map(|c| {
                let input = tone(freq, c * CHUNK, CHUNK);
                let inputs: [&[f32]; 1] = [&input];
                process_live_channels(&inputs, SAMPLE_RATE, &mut dsp, &params, false).remove(0)
            })
            .collect()
    }

    /// The frequency of each output after a 48 kHz tone has been heard live
    /// for a while, and its level (RMS).
    fn heard_live(params: &PlaybackParams, freq: f64) -> Vec<(f64, f64)> {
        let mut dsp = new_live_dsp();
        let mut outs: Vec<Vec<f32>> = Vec::new();
        for c in 0..12 {
            let input = tone(freq, c * CHUNK, CHUNK);
            let got = process_live_channels(&[&input], SAMPLE_RATE, &mut dsp, params, false);
            outs.resize(got.len(), Vec::new());
            for (out, got) in outs.iter_mut().zip(got) {
                assert_eq!(got.len(), CHUNK);
                out.extend(got);
            }
        }
        outs.iter()
            .map(|out| {
                let rest = &out[CHUNK * 4..];
                let crossings = rest
                    .windows(2)
                    .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                    .count();
                let power: f64 = rest.iter().map(|v| (*v as f64).powi(2)).sum();
                (
                    crossings as f64 / 2.0 * SAMPLE_RATE as f64 / rest.len() as f64,
                    (power / rest.len() as f64).sqrt(),
                )
            })
            .collect()
    }

    /// Live HET at 40 kHz turns a 48 kHz tone into 8 kHz, and a pitch shift of
    /// 2 brings it to 4 kHz.
    #[test]
    fn live_het_output_can_be_pitch_shifted() {
        for (factor, heard) in [(1.0, 8_000.0), (2.0, 4_000.0)] {
            let params = PlaybackParams {
                after: crate::after_mode::AfterMode {
                    pitch: PitchFactor::from_signed(factor),
                    te: 1.0,
                },
                ..params(PlaybackMode::Heterodyne)
            };
            let out = heard_live(&params, 48_000.0);
            assert_eq!(out.len(), 1);
            assert!((out[0].0 - heard).abs() < 300.0, "{factor}: {out:?}");
        }
    }

    #[test]
    fn the_ps_offset_raises_or_lowers_live_audio() {
        for (offset, heard) in [(2_000.0, 6_800.0), (-2_000.0, 2_800.0)] {
            let params = PlaybackParams {
                ps_offset_hz: offset,
                ..params(PlaybackMode::PitchShift)
            };
            let out = heard_live(&params, 48_000.0);
            assert!((out[0].0 - heard).abs() < 200.0, "{offset}: {out:?}");
        }
    }

    #[test]
    fn a_mono_mic_gives_left_and_right_with_the_comb_spread() {
        let params = PlaybackParams {
            ssb_comb_band: Some((16_000.0, 96_000.0)),
            het_comb: crate::dsp::heterodyne::CombTuning {
                left_to_right: true,
                ..Default::default()
            },
            ..params(PlaybackMode::Heterodyne)
        };
        // In the lowest band and in the highest.
        let low = heard_live(&params, 20_500.0);
        let high = heard_live(&params, 92_500.0);
        assert_eq!((low.len(), high.len()), (2, 2));
        assert!(low[0].1 > 100.0 * low[1].1, "{low:?}");
        assert!(high[1].1 > 100.0 * high[0].1, "{high:?}");
    }

    /// Runs two different tones through left and right. Each channel must come out
    /// exactly as it does when processed alone, which fails if the channels share
    /// any oscillator, filter or context state.
    fn assert_channels_independent(mode: PlaybackMode) {
        let chunks = 6;
        let (left_freq, right_freq) = (38_000.0, 44_000.0);
        let params = params(mode);
        let mut dsp = new_live_dsp();
        let mut left_out = Vec::new();
        let mut right_out = Vec::new();
        for c in 0..chunks {
            let left = tone(left_freq, c * CHUNK, CHUNK);
            let right = tone(right_freq, c * CHUNK, CHUNK);
            let inputs: [&[f32]; 2] = [&left, &right];
            let mut out = process_live_channels(&inputs, SAMPLE_RATE, &mut dsp, &params, false);
            right_out.push(out.remove(1));
            left_out.push(out.remove(0));
        }
        assert_eq!(left_out, run_mono(mode, left_freq, chunks), "left channel");
        assert_eq!(
            right_out,
            run_mono(mode, right_freq, chunks),
            "right channel"
        );
        assert_ne!(left_out, right_out);
        assert!(left_out[chunks - 1].iter().any(|s| s.abs() > 1e-3));
    }

    #[test]
    fn heterodyne_channels_are_independent() {
        assert_channels_independent(PlaybackMode::Heterodyne);
    }

    #[test]
    fn pitch_shift_channels_are_independent() {
        assert_channels_independent(PlaybackMode::PitchShift);
    }

    #[test]
    fn silence_on_one_channel_stays_silent() {
        let params = params(PlaybackMode::Heterodyne);
        let mut dsp = new_live_dsp();
        let left = tone(38_000.0, 0, CHUNK);
        let right = vec![0.0f32; CHUNK];
        let inputs: [&[f32]; 2] = [&left, &right];
        let out = process_live_channels(&inputs, SAMPLE_RATE, &mut dsp, &params, false);
        assert!(out[0].iter().any(|s| s.abs() > 1e-3));
        assert!(out[1].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn mono_input_uses_one_channel() {
        let out = run_mono(PlaybackMode::Heterodyne, 38_000.0, 1);
        assert_eq!(out[0].len(), CHUNK);
    }
}
