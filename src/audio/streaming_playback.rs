//! Streaming playback engine.
//!
//! Instead of processing the entire selection through DSP before any audio
//! plays, this module processes and schedules audio in small chunks (~0.5s).
//! The user hears sound almost immediately while subsequent chunks are
//! processed in the background.

use std::cell::RefCell;
use std::sync::Arc;
use wasm_bindgen_futures::JsFuture;
use web_sys::AudioContext;

use crate::after_mode::AfterMode;
use crate::audio::playback::{apply_bandpass, apply_gain};
use crate::audio::source::{AudioSource, ChannelView};
use crate::audio::streaming_source;
use crate::dsp::agc::{AgcConfig, AgcProcessor};
use crate::dsp::band_shift::{BandMoves, LiveBandMover};
use crate::dsp::filters::{apply_eq_filter, apply_eq_filter_fast, BandMode};
use crate::dsp::heterodyne::{heterodyne_comb_mix, CombBands, CombTuning, RealtimeCombHet};
use crate::dsp::pitch_shift::{pitch_shift_realtime, PitchFactor};
use crate::dsp::zc_divide::{zc_divide_with_level, ClickLevel};
use crate::state::{FilterQuality, GainMode, PlaybackMode};

// Chunk size (~0.5s at 192kHz, ~2s at 44.1kHz) + filter warmup (lets the
// heterodyne lowpass / bandpass settle before the audible region, avoiding
// boundary clicks) are shared with offline export. See audio::chunk_params.
use super::chunk_params::{CHUNK_SAMPLES, FILTER_WARMUP};

/// Samples by which each chunk runs past its nominal end, to be crossfaded
/// with the start of the next chunk. 0 when chunks are trimmed and placed
/// end to end.
///
/// The pitch shifter's chunks are crossfaded over one grain: two chunks line
/// their grains up differently, so their waveforms differ where they meet,
/// and placed end to end they would click.
pub(crate) fn chunk_overlap(params: &PlaybackParams) -> usize {
    if params.pitch().is_bypass() {
        0
    } else {
        crate::dsp::pitch_shift::GRAIN
    }
}

/// Where a chunk that nominally ends at `chunk_end` stops being kept and
/// stops being read: `(keep_end, read_end)`. Samples from `chunk_end` to
/// `keep_end` are the crossfade overlap. Samples from `keep_end` to
/// `read_end` are read so the pitch shifter and the band mover have audio
/// after the part that is kept, and are cut off after processing.
pub(crate) fn chunk_tail(
    params: &PlaybackParams,
    chunk_end: usize,
    end_sample: usize,
) -> (usize, usize) {
    let keep_end = (chunk_end + chunk_overlap(params)).min(end_sample);
    let read_end = if params.needs_audio_after() {
        (keep_end + FILTER_WARMUP).min(end_sample)
    } else {
        keep_end
    };
    (keep_end, read_end)
}

/// One chunk of a range that is played or exported, in source samples:
/// `pos..chunk_end` is the audio the chunk adds, and
/// `warmup_start..trailing_end` is what is read for it.
pub(crate) struct ChunkPlan {
    pub pos: usize,
    pub chunk_end: usize,
    /// Start of the read: `pos` less the filter warmup.
    pub warmup_start: usize,
    /// With crossfaded chunks the chunk is kept past its nominal end by the
    /// overlap, up to here.
    pub keep_end: usize,
    /// End of the read. Anything after `keep_end` is cut off once processed.
    pub trailing_end: usize,
}

impl ChunkPlan {
    /// The chunk that starts at `pos` in a range that ends at `end_sample`.
    pub(crate) fn at(params: &PlaybackParams, pos: usize, end_sample: usize) -> Self {
        let chunk_end = (pos + CHUNK_SAMPLES).min(end_sample);
        let (keep_end, trailing_end) = chunk_tail(params, chunk_end, end_sample);
        ChunkPlan {
            pos,
            chunk_end,
            warmup_start: pos.saturating_sub(FILTER_WARMUP),
            keep_end,
            trailing_end,
        }
    }

    /// Samples to read for the chunk, from `warmup_start`.
    pub(crate) fn read_len(&self) -> usize {
        self.trailing_end - self.warmup_start
    }
}

/// One chunk's samples (`raw`, read from `plan.warmup_start` to
/// `plan.trailing_end`) through the filters and the playback mode, with the
/// warmup and the read-ahead cut off. With crossfaded chunks (`overlap` above
/// 0) the result runs `plan.keep_end - plan.chunk_end` samples past the
/// chunk's nominal end and has Hann fades: a fade-in over its first `overlap`
/// samples unless it is the range's first chunk, and a fade-out over the part
/// past its nominal end. Playback and export both add the faded parts of
/// neighbouring chunks together.
///
/// `side` is the output channel the chunk is for: 0 left, 1 right. `keep_every` is [`BufferRate::keep_every`] for playback. Export keeps every
/// sample (1).
pub(crate) fn process_chunk(
    raw: &[f32],
    plan: &ChunkPlan,
    sample_rate: u32,
    params: &PlaybackParams,
    side: usize,
    overlap: usize,
    is_first_chunk: bool,
    keep_every: usize,
) -> Vec<f32> {
    let warmup_len = plan.pos - plan.warmup_start;
    let trailing_len = plan.keep_end - plan.chunk_end;
    let discard_len = plan.trailing_end - plan.keep_end;

    let filtered = apply_filters(raw, sample_rate, params);
    let mut processed = apply_dsp_mode(
        &filtered,
        sample_rate,
        params,
        plan.warmup_start as u64,
        side,
    );
    if keep_every > 1 {
        // Before the warmup is cut off, so the filter has settled where the
        // chunk starts and chunks join without a click.
        crate::dsp::filters::Butterworth::lowpass(8, 1.0, 0.4 / keep_every as f32)
            .process_in_place(&mut processed);
    }
    // Trim the warmup and what was read past the part that is kept.
    let trim_end = processed.len().saturating_sub(discard_len);
    let mut out = if warmup_len < trim_end {
        processed[warmup_len..trim_end].to_vec()
    } else {
        processed
    };
    if overlap > 0 {
        if !is_first_chunk {
            let core_len = plan.chunk_end - plan.pos;
            let fade_in_len = overlap.min(core_len).min(out.len());
            for (i, sample) in out.iter_mut().enumerate().take(fade_in_len) {
                let t = i as f32 / fade_in_len as f32;
                *sample *= 0.5 * (1.0 - (std::f32::consts::PI * t).cos());
            }
        }
        if trailing_len > 0 {
            let fade_out_start = out.len().saturating_sub(trailing_len);
            let fade_out_len = out.len() - fade_out_start;
            for i in 0..fade_out_len {
                let t = i as f32 / fade_out_len as f32;
                out[fade_out_start + i] *= 0.5 * (1.0 + (std::f32::consts::PI * t).cos());
            }
        }
    }
    if keep_every > 1 {
        out = out.into_iter().step_by(keep_every).collect();
    }
    out
}

/// How far ahead (in seconds) to stay buffered beyond current playback time.
const LOOKAHEAD_SECS: f64 = 1.5;

/// Number of chunks to pre-buffer before starting playback.
/// This prevents initial skips/gaps while the first chunks are being processed.
const PREBUFFER_CHUNKS: usize = 5; // 3 might be enough

/// How long the audio context keeps the sound device after the last sound. Playing
/// again within this time starts at once.
const RELEASE_AFTER_MS: f64 = 5000.0;
/// The same for a context that was prepared for a download and has played nothing: the
/// download can fail or be cancelled. When it takes longer, the user presses Play.
const RELEASE_PREPARED_AFTER_MS: f64 = 120_000.0;

thread_local! {
    static STREAM_CTX: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
    /// Goes up each time the context is about to play, or stops playing. For
    /// [`release_when_unused`].
    static CTX_USES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Master gain node for fade-out on stop (avoids clicks).
    static STREAM_GAIN: RefCell<Option<web_sys::GainNode>> = const { RefCell::new(None) };
    /// Monotonically increasing generation counter to detect stale streams.
    static STREAM_GEN: RefCell<u32> = const { RefCell::new(0) };
    /// Web Audio time at which the most recently scheduled buffer ends.
    /// Compared against the audio context's current_time() from the playhead
    /// animation to detect buffer underruns.
    static SCHEDULED_END: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// Set once the chunk loop has scheduled the final chunk of the selection.
    /// While this is true the already-scheduled tail is draining normally and
    /// `audio_buffer_ahead_secs` should not be interpreted as an underrun.
    static SCHEDULER_DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Web Audio time at which the current stream's first chunk starts; 0 until
    /// the first chunk is scheduled. For [`stream_clock`].
    static FIRST_SCHEDULED: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// Called once per stream with the peak level of what it played (see
    /// [`OutputLevelReport`]). Set by the "quiet playback" card.
    static OUTPUT_LEVEL_HOOK: RefCell<Option<std::rc::Rc<dyn Fn(OutputLevelReport)>>> =
        const { RefCell::new(None) };
    /// The last report, for the test hook.
    static LAST_OUTPUT_LEVEL: std::cell::Cell<Option<OutputLevelReport>> =
        const { std::cell::Cell::new(None) };
    /// The Auto (Peak) gain in dB that the current stream's chunks are made
    /// with. `None` when the stream does not use Peak gain, or there is no
    /// stream.
    static STREAM_AUTO_DB: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
    /// Linear gain the master gain node applies on top of the chunks' own
    /// gain: 1 until [`retarget_auto_gain`] changes it.
    static STREAM_TRIM: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    /// How well the current stream keeps ahead of the audio clock.
    static STREAM_HEALTH: std::cell::Cell<StreamHealth> =
        const { std::cell::Cell::new(StreamHealth::NEW) };
}

/// How well the current stream keeps ahead of the audio clock, measured each
/// time a chunk is scheduled after the first ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StreamHealth {
    /// Chunks scheduled after the first ones.
    pub chunks: u32,
    /// Least audio, in seconds, that was still waiting to play when a chunk
    /// was scheduled. `f64::INFINITY` until a chunk is scheduled.
    pub min_lead_secs: f64,
    /// Chunks scheduled to start before the audio clock had reached them.
    /// Each one leaves a gap in the sound.
    pub late_chunks: u32,
}

impl StreamHealth {
    const NEW: StreamHealth = StreamHealth {
        chunks: 0,
        min_lead_secs: f64::INFINITY,
        late_chunks: 0,
    };
}

/// How the current stream keeps ahead of the audio clock. For the test hook.
pub(crate) fn stream_health() -> StreamHealth {
    STREAM_HEALTH.with(|h| h.get())
}

/// Time constant of a change of the stream's Auto gain, in seconds: the gain
/// is 95% of the way there after three of these.
const RETARGET_TIME_CONSTANT: f64 = 0.03;

/// Changes the Auto (Peak) gain of the stream that is playing to `auto_db`,
/// smoothly, from now on: the master gain node moves to the difference from
/// the gain the chunks were made with. The chunks already scheduled and those
/// still to come keep their own gain. Does nothing when the stream does not
/// use Peak gain. Returns true when the gain changed.
pub(crate) fn retarget_auto_gain(auto_db: f64) -> bool {
    let Some(base_db) = STREAM_AUTO_DB.with(|b| b.get()) else {
        return false;
    };
    let trim = 10f64.powf((auto_db - base_db) / 20.0) as f32;
    if (trim - STREAM_TRIM.with(|t| t.get())).abs() < 1e-4 {
        return false;
    }
    STREAM_TRIM.with(|t| t.set(trim));
    // Before the first chunk is scheduled, the fade-in ramps to the trim.
    let first = FIRST_SCHEDULED.with(|f| f.get());
    if first <= 0.0 {
        return true;
    }
    let gain = STREAM_GAIN.with(|g| g.borrow().clone());
    let ctx = STREAM_CTX.with(|c| c.borrow().clone());
    if let (Some(gain), Some(ctx)) = (gain, ctx) {
        // After the fade-in's last point, so the fade-in is kept.
        let at = ctx.current_time().max(first + FADE_IN_MS / 1000.0 + 0.001);
        let param = gain.gain();
        let _ = param.cancel_scheduled_values(at);
        let _ = param.set_target_at_time(trim, at, RETARGET_TIME_CONSTANT);
    }
    true
}

/// The current stream's Auto gain: what its chunks were made with and the
/// change since, in dB, and the master gain node's value now (linear). For
/// the test hook. `None` when the stream does not use Peak gain.
pub(crate) fn stream_auto_gain() -> Option<(f64, f64, f32)> {
    let base_db = STREAM_AUTO_DB.with(|b| b.get())?;
    let trim = STREAM_TRIM.with(|t| t.get());
    let value = STREAM_GAIN.with(|g| g.borrow().as_ref().map(|g| g.gain().value()))?;
    Some((base_db, 20.0 * (trim as f64).log10(), value))
}

/// Seconds of output measured before the level is reported. A stream that
/// ends sooner reports what it played, if it played at least
/// [`OUTPUT_LEVEL_MIN_SECS`].
const OUTPUT_LEVEL_SECS: f64 = 3.0;
const OUTPUT_LEVEL_MIN_SECS: f64 = 0.3;

/// The peak level of the start of a stream played with gain off: after the
/// filters and the playback mode, so it is the level the user hears. It is
/// the true peak (between the samples too), which is what the browser's
/// resampler and the speaker get: a recording clipped at 0 dBFS reads above
/// 0 dB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OutputLevelReport {
    /// Peak in dBFS; `None` when the output was digital silence.
    pub peak_db: Option<f64>,
    /// Seconds of output measured.
    pub secs: f64,
}

/// Set (or clear) the function told each stream's output level.
pub(crate) fn set_output_level_hook(hook: Option<std::rc::Rc<dyn Fn(OutputLevelReport)>>) {
    OUTPUT_LEVEL_HOOK.with(|h| *h.borrow_mut() = hook);
}

/// The output level of the current stream, once measured.
pub(crate) fn last_output_level() -> Option<OutputLevelReport> {
    LAST_OUTPUT_LEVEL.with(|l| l.get())
}

/// Running true peak of a stream's output while gain is off. Each chunk is
/// measured on its own: gaps near its ends are read at their sample values.
struct OutputLevelMeter {
    rate: u32,
    peak: f32,
    frames: usize,
    done: bool,
}

impl OutputLevelMeter {
    fn new(rate: u32, gain_mode: GainMode) -> Self {
        Self {
            rate,
            peak: 0.0,
            frames: 0,
            // With gain on the output is not the pre-gain level.
            done: gain_mode != GainMode::Off,
        }
    }

    fn add(&mut self, chunk: &ChunkAudio) {
        if self.done {
            return;
        }
        let peak_of = crate::dsp::true_peak::true_peak;
        let p = match chunk {
            ChunkAudio::Mono(s) => peak_of(s),
            ChunkAudio::Stereo { left, right } => peak_of(left).max(peak_of(right)),
        };
        self.peak = self.peak.max(p);
        self.frames += chunk.frames();
    }

    fn secs(&self) -> f64 {
        self.frames as f64 / self.rate.max(1) as f64
    }

    /// Report once enough is measured, or (`ended`) at the end of a short
    /// stream. Only for the current stream.
    fn maybe_report(&mut self, generation: u32, ended: bool) {
        if self.done {
            return;
        }
        let secs = self.secs();
        if secs < OUTPUT_LEVEL_SECS && !(ended && secs >= OUTPUT_LEVEL_MIN_SECS) {
            return;
        }
        self.done = true;
        if STREAM_GEN.with(|g| *g.borrow()) != generation {
            return;
        }
        let report = OutputLevelReport {
            peak_db: (self.peak > 1e-10).then(|| 20.0 * (self.peak as f64).log10()),
            secs,
        };
        LAST_OUTPUT_LEVEL.with(|l| l.set(Some(report)));
        if let Some(hook) = OUTPUT_LEVEL_HOOK.with(|h| h.borrow().clone()) {
            hook(report);
        }
    }
}

/// Upper sample bound for the scheduler this iteration.
///
/// For a play-to-EOF stream (estimated-length MP3/OGG, no bounded selection) we
/// follow the decode frontier: `total_samples()` grows as on-demand prefetch
/// advances and is finalized to the true count at real EOF, so playback covers
/// the whole file even before the background decode has reconciled the length
/// (audit lows #8/#12). For an exact length or a bounded selection, clamp to
/// `end_sample`, re-reading `total_samples()` so an over-estimated tail trims to
/// real EOF instead of scheduling trailing zeros.
fn playback_end_bound(
    source: &Arc<dyn AudioSource>,
    end_sample: usize,
    play_to_eof: bool,
) -> usize {
    if play_to_eof {
        source.total_samples() as usize
    } else {
        end_sample.min(source.total_samples() as usize)
    }
}

/// True once the scheduler has finished (reached the real end of the stream) AND
/// all scheduled audio has played out. The play-to-EOF playhead uses this to stop
/// when the audio actually ends, since the true duration of an estimated-length
/// streaming file isn't known up front.
pub fn playback_drained() -> bool {
    if !SCHEDULER_DONE.with(|d| d.get()) {
        return false;
    }
    STREAM_CTX.with(|ctx| match ctx.borrow().as_ref() {
        Some(audio_ctx) => audio_ctx.current_time() >= SCHEDULED_END.with(|s| s.get()),
        None => true,
    })
}

/// How many seconds of audio are scheduled beyond the audio context's
/// current_time. Returns None if no stream is active. Negative means the
/// scheduler has fallen behind and audio is running out (buffer underrun).
pub fn audio_buffer_ahead_secs() -> Option<f64> {
    // Once the scheduler has queued the final chunk, the remaining lead time
    // only shrinks — that's expected end-of-stream drain, not an underrun.
    if SCHEDULER_DONE.with(|d| d.get()) {
        return None;
    }
    STREAM_CTX.with(|ctx| {
        let borrow = ctx.borrow();
        let audio_ctx = borrow.as_ref()?;
        let sched = SCHEDULED_END.with(|s| s.get());
        if sched <= 0.0 {
            return None;
        }
        Some(sched - audio_ctx.current_time())
    })
}

/// Snapshot of all playback parameters, frozen at play start so that
/// parameter changes mid-playback don't cause glitches.
#[derive(Debug)]
pub(crate) struct PlaybackParams {
    pub mode: PlaybackMode,
    pub het_freq: f64,
    pub het_cutoff: f64,
    /// Number of carriers picked by hand: 1, or 2 to 5 for the double-sideband
    /// comb. Not used while `ssb_comb_band` is set and the recording has that
    /// band.
    pub het_comb_count: u32,
    /// Spacing (Hz) between those carriers.
    pub het_comb_spacing: f64,
    /// Set when HET uses the comb of bands ([`CombBands`]): the band it
    /// covers, from [`ssb_comb_band`].
    pub ssb_comb_band: Option<(f64, f64)>,
    /// The tuning of that comb.
    pub het_comb: CombTuning,
    /// Factor of the TE mode. See [`Self::time_factor`].
    pub te_factor: f64,
    /// Factor of the PS mode. See [`Self::pitch`].
    pub ps_factor: PitchFactor,
    /// Added to every frequency after the pitch shift in PS mode, in Hz.
    /// Negative lowers.
    pub ps_offset_hz: f64,
    pub zc_factor: f64,
    /// The pitch shift and time expansion added to `mode`.
    pub after: AfterMode,
    /// Lowest bat frequency (Hz): ZC division filters from 1 kHz below it.
    pub zc_lowest_bat_hz: f32,
    /// Peak of the file's samples (linear, 0 when unknown): ZC clicks are
    /// compressed below it (see [`ClickLevel::playback`]).
    pub zc_reference: f32,
    pub gain_db: f64,
    pub gain_mode: GainMode,
    pub auto_peak_gain_db: f64,
    /// Manual gain (dB) for live monitoring. Applied at the tail of the
    /// live DSP pipeline; ignored by file playback.
    pub live_gain_db: f64,
    pub filter_enabled: bool,
    pub filter_freq_low: f64,
    pub filter_freq_high: f64,
    pub filter_db_below: f64,
    pub filter_db_selected: f64,
    pub filter_db_harmonics: f64,
    pub filter_db_above: f64,
    pub filter_band_mode: BandMode,
    pub filter_quality: FilterQuality,
    /// The filter whose bands move with the formants, in place of the one
    /// above. Playback and export of a recording apply it as they read.
    pub formants: Option<crate::formant_pass::Follower>,
    pub sel_freq_low: f64,
    pub sel_freq_high: f64,
    pub has_selection: bool,
    pub notch_enabled: bool,
    pub notch_bands: Vec<crate::dsp::notch::NoiseBand>,
    pub noise_reduce_enabled: bool,
    pub noise_reduce_strength: f64,
    pub noise_reduce_floor: Option<crate::dsp::spectral_sub::NoiseFloor>,
}

impl PlaybackParams {
    /// How much slower playback runs than the recording, in `te_factor`'s
    /// convention. 1 when it keeps the recording's speed.
    pub(crate) fn time_factor(&self) -> f64 {
        match self.mode {
            PlaybackMode::TimeExpansion => self.te_factor,
            _ => self.after.te,
        }
    }

    /// The pitch shift in what is played: PS's own, or the one added to
    /// another mode.
    pub(crate) fn pitch(&self) -> PitchFactor {
        match self.mode {
            PlaybackMode::PitchShift => self.ps_factor,
            _ => self.after.pitch,
        }
    }

    /// What is added to every frequency at the end, in Hz.
    pub(crate) fn offset_hz(&self) -> f64 {
        match self.mode {
            PlaybackMode::PitchShift => self.ps_offset_hz,
            _ => 0.0,
        }
    }

    /// Where a frequency of the recording is heard, as `apply_dsp_mode` and
    /// the time expansion play a file at `sample_rate` (None: no file, the
    /// factor as it is): ZC's division, the pitch shift, PS's offset, then the
    /// time expansion. For HET, what is done to the difference from the
    /// carrier.
    pub(crate) fn heard_map(&self, sample_rate: Option<u32>) -> crate::heard_map::HeardMap {
        let divide = match self.mode {
            PlaybackMode::ZeroCrossing => 1.0 / (self.zc_factor as u32).max(1) as f64,
            _ => 1.0,
        };
        let te = self.time_factor();
        let speed = te_speed_ratio(sample_rate.map_or(te, |rate| te_applied_factor(rate, te)));
        crate::heard_map::HeardMap {
            scale: divide * self.pitch().scale(),
            offset_hz: self.offset_hz(),
        }
        .then(speed)
    }

    /// Whether a piece of a recording has to be read past its end, so that
    /// its last samples come out right.
    pub(crate) fn needs_audio_after(&self) -> bool {
        !self.pitch().is_bypass()
            || self.offset_hz() != 0.0
            || self.formants.is_some()
            || (self.mode == PlaybackMode::Heterodyne && self.ssb_comb_band.is_some())
    }

    /// The selection's frequency band, when it has one.
    fn selection_band(&self, sample_rate: u32) -> Option<(f64, f64)> {
        selection_freq_band(
            self.sel_freq_low,
            self.sel_freq_high,
            self.has_selection,
            sample_rate as f64 / 2.0,
        )
    }

    /// Whether one channel of a recording at `sample_rate` is played as
    /// left and right with different sound: HET's comb with its bands spread
    /// from left to right.
    pub(crate) fn makes_stereo(&self, sample_rate: u32) -> bool {
        self.mode == PlaybackMode::Heterodyne
            && matches!(
                HetTuning::for_params(self, self.selection_band(sample_rate), sample_rate),
                HetTuning::Comb(bands) if bands.tuning().left_to_right && bands.count() > 1
            )
    }

    /// A preview of a recording outside the main player (Find recordings): `mode`
    /// with `te_factor` or `ps_factor`, gain `gain_db` (Manual, so the "quiet
    /// playback" card stays out of it), the user's filters off. With `band` the
    /// audio is band-passed to it (the bat band), so audible noise below the calls
    /// is dropped.
    pub(crate) fn preview(
        mode: PlaybackMode,
        te_factor: f64,
        ps_factor: PitchFactor,
        band: Option<(f64, f64)>,
        gain_db: f64,
    ) -> Self {
        let (sel_freq_low, sel_freq_high) = band.unwrap_or((0.0, 0.0));
        PlaybackParams {
            mode,
            het_freq: 0.0,
            het_cutoff: 0.0,
            het_comb_count: 1,
            het_comb_spacing: 0.0,
            ssb_comb_band: None,
            het_comb: CombTuning::default(),
            te_factor,
            ps_factor,
            ps_offset_hz: 0.0,
            zc_factor: 1.0,
            after: AfterMode::NONE,
            zc_lowest_bat_hz: 0.0,
            zc_reference: 0.0,
            gain_db,
            gain_mode: GainMode::Manual,
            auto_peak_gain_db: 0.0,
            live_gain_db: 0.0,
            filter_enabled: false,
            filter_freq_low: 0.0,
            filter_freq_high: 0.0,
            filter_db_below: 0.0,
            filter_db_selected: 0.0,
            filter_db_harmonics: 0.0,
            filter_db_above: 0.0,
            filter_band_mode: BandMode::default(),
            filter_quality: FilterQuality::Fast,
            formants: None,
            sel_freq_low,
            sel_freq_high,
            has_selection: band.is_some(),
            notch_enabled: false,
            notch_bands: Vec::new(),
            noise_reduce_enabled: false,
            noise_reduce_strength: 0.0,
            noise_reduce_floor: None,
        }
    }
}

/// The channel view each output channel is made from: left and right, or one.
///
/// With [`PlaybackParams::makes_stereo`] left and right are both made from one
/// view. What is otherwise heard in stereo is mixed to mono for it, because
/// the place of a sound between left and right then gives its frequency band.
pub(crate) fn output_views(
    source: &dyn AudioSource,
    view: ChannelView,
    sample_rate: u32,
    params: &PlaybackParams,
) -> Vec<ChannelView> {
    if params.makes_stereo(sample_rate) {
        vec![source.shown_view(view); 2]
    } else {
        source.played_views(view)
    }
}

fn selection_bandpass_active(sample_rate: u32, params: &PlaybackParams) -> bool {
    params.has_selection
        && params.formants.is_none()
        && matches!(
            params.mode,
            PlaybackMode::Normal
                | PlaybackMode::TimeExpansion
                | PlaybackMode::PitchShift
                | PlaybackMode::ZeroCrossing
        )
        && (params.sel_freq_low > 0.0 || params.sel_freq_high < (sample_rate as f64 / 2.0))
}

/// The fixed gain (dB) of playback and export, before any AGC: none when
/// gain is Off, the slider for Manual and Adaptive, the measured peak gain
/// plus the slider for Peak.
pub(crate) fn fixed_gain_db(gain_mode: GainMode, slider_db: f64, auto_peak_db: f64) -> f64 {
    match gain_mode {
        GainMode::Off => 0.0,
        GainMode::Manual | GainMode::Adaptive => slider_db,
        GainMode::AutoPeak => auto_peak_db + slider_db,
    }
}

/// What PS playback adds to every frequency: `stored` (negative lowers), or
/// less of a lowering when the low edge of the band would go below 0 Hz. With
/// no band (`band_lo` 0) nothing is limited.
pub(crate) fn effective_ps_offset(stored: f64, band_lo: f64, factor: PitchFactor) -> f64 {
    if band_lo > 0.0 {
        stored.max(-band_lo * factor.scale())
    } else {
        stored
    }
}

/// Duration of fade-in when starting playback (milliseconds).
const FADE_IN_MS: f64 = 30.0;

fn note_context_use() {
    CTX_USES.with(|u| u.set(u.get().wrapping_add(1)));
}

/// Suspends the audio context `after_ms` after its last sound, unless it is used again
/// before then ([`start_stream`] and [`prepare_context`] resume it). A running context
/// keeps the sound device open also when it plays nothing. On Linux that can keep the
/// mic of the same USB interface open too, so that no program can record from it
/// directly.
fn release_when_unused(after_ms: f64) {
    let Some(ctx) = STREAM_CTX.with(|c| c.borrow().clone()) else {
        return;
    };
    let uses = CTX_USES.with(|u| u.get());
    let left_secs =
        move |ctx: &AudioContext| (SCHEDULED_END.with(|s| s.get()) - ctx.current_time()).max(0.0);
    wasm_bindgen_futures::spawn_local(async move {
        loop {
            sleep((left_secs(&ctx) * 1000.0 + after_ms) as u32).await;
            if CTX_USES.with(|u| u.get()) != uses {
                return;
            }
            // The context's clock stops while the system holds audio back (a phone
            // call), and the rest of the sound plays after that.
            if left_secs(&ctx) == 0.0 {
                let _ = ctx.suspend();
                return;
            }
        }
    });
}

/// Stop any active streaming playback with a short fade-out to avoid clicks.
///
/// The AudioContext is kept alive for reuse — only the gain node is disconnected.
/// This avoids exhausting the browser's AudioContext limit (~6 in Chrome) when
/// the user presses play repeatedly.
pub(crate) fn stop_stream() {
    STREAM_GEN.with(|g| {
        let mut generation = g.borrow_mut();
        *generation = generation.wrapping_add(1);
    });
    SCHEDULED_END.with(|s| s.set(0.0));
    SCHEDULER_DONE.with(|d| d.set(false));
    FIRST_SCHEDULED.with(|f| f.set(0.0));
    STREAM_AUTO_DB.with(|b| b.set(None));
    STREAM_TRIM.with(|t| t.set(1.0));

    // Take the gain node but keep the context alive for reuse.
    let gain = STREAM_GAIN.with(|g| g.borrow_mut().take());
    let ctx = STREAM_CTX.with(|c| c.borrow().clone());

    if let (Some(gain_node), Some(ref old_ctx)) = (gain, ctx) {
        let now = old_ctx.current_time();
        let param = gain_node.gain();
        // Mute immediately to avoid overlap with new stream
        let _ = param.cancel_scheduled_values(now);
        let _ = param.set_value_at_time(0.0, now);
        // Disconnect gain node to release all scheduled buffer sources.
        // The generation counter prevents the chunk loop from scheduling more.
        let _ = gain_node.disconnect();
    }
    note_context_use();
    release_when_unused(RELEASE_AFTER_MS);
}

/// Returns true if streaming playback is currently active.
#[allow(dead_code)]
pub(crate) fn is_streaming() -> bool {
    STREAM_CTX.with(|c| c.borrow().is_some())
}

/// Where the current stream is, for a playhead that is not the main player's (the
/// Find recordings preview).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StreamClock {
    /// The stream's generation: another stream, or a stop, changes it.
    pub generation: u32,
    /// Seconds of output played since the first chunk started; 0 before it starts.
    pub played_secs: f64,
    /// The whole stream has been scheduled and has played out.
    pub drained: bool,
}

/// The current stream's clock, or None when there is no audio context.
pub(crate) fn stream_clock() -> Option<StreamClock> {
    let now = STREAM_CTX.with(|c| c.borrow().as_ref().map(|ctx| ctx.current_time()))?;
    let first = FIRST_SCHEDULED.with(|f| f.get());
    Some(StreamClock {
        generation: STREAM_GEN.with(|g| *g.borrow()),
        played_secs: if first > 0.0 {
            (now - first).max(0.0)
        } else {
            0.0
        },
        drained: playback_drained(),
    })
}

/// The generation of the newest stream, as [`StreamClock::generation`].
pub(crate) fn stream_generation() -> u32 {
    STREAM_GEN.with(|g| *g.borrow())
}

/// Makes the stream's audio context ready for buffers at `buffer_rate`, and asks it
/// to start. Called from a click, so the browser lets the context start even when the
/// audio follows after a download (autoplay rules). [`start_stream`] then reuses it.
pub(crate) fn prepare_context(buffer_rate: u32) {
    note_context_use();
    let rate = super::context::context_rate(buffer_rate);
    STREAM_CTX.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(ctx) = c.as_ref() {
            if (ctx.sample_rate() - rate as f32).abs() < 1.0 {
                let _ = ctx.resume();
                return;
            }
            let _ = ctx.close();
            *c = None;
        }
        if let Ok(ctx) = super::context::new_context(buffer_rate) {
            let _ = ctx.resume();
            *c = Some(ctx);
        }
    });
    release_when_unused(RELEASE_PREPARED_AFTER_MS);
}

/// Whether the stream's audio context is running (not held back by the browser).
pub(crate) fn context_running() -> bool {
    STREAM_CTX.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|ctx| ctx.state() == web_sys::AudioContextState::Running)
    })
}

/// The state of the stream's audio context ("running", "suspended", "closed"), or
/// None with no context. For the test hook.
pub(crate) fn context_state() -> Option<String> {
    STREAM_CTX.with(|c| {
        c.borrow()
            .as_ref()
            .map(|ctx| format!("{:?}", ctx.state()).to_lowercase())
    })
}

/// Playback-speed multiplier for a sign-encoded time-expansion factor.
///
/// Positive factors slow playback down (expand time); negative speed it up;
/// `|factor| <= 1` is full speed. `te_factor` stays a raw `f64` (it crosses the
/// IPC boundary as a plain number); this just centralizes the decode that
/// `playback.rs` and `start_stream` previously re-derived by hand.
pub(crate) fn te_speed_ratio(te_factor: f64) -> f64 {
    let abs_f = te_factor.abs().max(1.0);
    if te_factor > 0.0 {
        1.0 / abs_f
    } else {
        abs_f
    }
}

/// The largest TE factor, slower or faster. Time-expansion recordings and
/// detectors go up to ×256 (the owner's example, 2026-11-22).
pub(crate) const TE_MAX_FACTOR: f64 = 256.0;

/// A TE factor kept inside ×[`TE_MAX_FACTOR`] slower to ×[`TE_MAX_FACTOR`]
/// faster.
pub(crate) fn te_factor_in_range(te_factor: f64) -> f64 {
    te_factor.clamp(-TE_MAX_FACTOR, TE_MAX_FACTOR)
}

/// The lowest sample rate TE playback gives its audio buffers. It only stops a
/// rate of 0: buffers under [`MIN_BUFFER_RATE`] are raised to a rate the
/// browser takes in `make_buffer`, so a 384 kHz file at ×256 plays at 1.5 kHz.
const TE_MIN_OUTPUT_RATE: f64 = 50.0;

/// The audio buffers playback makes of a recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BufferRate {
    /// The buffers' sample rate.
    pub rate: u32,
    /// One of every this many samples of the recording goes into a buffer. 1
    /// unless playback is faster than the recording and the buffers' rate
    /// would be over [`SAFE_BUFFER_RATE`].
    pub keep_every: usize,
}

/// The buffers for a file at `sample_rate` played with the TE factor
/// `te_factor`.
///
/// Played at twice the speed, a 384 kHz file would need 768 kHz buffers. One
/// in 8 of its samples in 96 kHz buffers last as long, and only lose what
/// would be heard above 38 kHz (the low-pass in [`process_chunk`]).
pub(crate) fn te_buffer_rate(sample_rate: u32, te_factor: f64) -> BufferRate {
    let speed = te_speed_ratio(te_factor_in_range(te_factor));
    let rate = sample_rate as f64 * speed;
    let keep_every = if speed > 1.0 {
        // A divisor of the chunk length, so that every chunk has a whole
        // number of kept samples.
        (1..=CHUNK_SAMPLES)
            .filter(|n| CHUNK_SAMPLES.is_multiple_of(*n))
            .find(|n| rate / *n as f64 <= SAFE_BUFFER_RATE as f64)
            .unwrap_or(1)
    } else {
        1
    };
    BufferRate {
        rate: (rate / keep_every as f64).max(TE_MIN_OUTPUT_RATE).round() as u32,
        keep_every,
    }
}

/// The TE factor playback really applies to a file at `sample_rate`, in
/// `te_factor`'s convention (above 1 slower, below -1 faster, 1 unchanged).
/// It is `te_factor` unless [`te_buffer_rate`] had to limit the rate.
/// Playback, the playhead and the axis labels (`crate::heard_axis`) all take
/// the factor from the output rate, so they cannot disagree.
pub(crate) fn te_applied_factor(sample_rate: u32, te_factor: f64) -> f64 {
    let buffer = te_buffer_rate(sample_rate, te_factor);
    let out = buffer.rate as f64 * buffer.keep_every as f64;
    let rate = sample_rate as f64;
    if out < rate {
        rate / out
    } else if out > rate {
        -(out / rate)
    } else {
        1.0
    }
}

/// How fast TE playback of a file at `sample_rate` runs, as a multiple of
/// the recording's own speed: [`te_speed_ratio`] of [`te_applied_factor`].
pub(crate) fn te_playback_speed(sample_rate: u32, te_factor: f64) -> f64 {
    te_speed_ratio(te_applied_factor(sample_rate, te_factor))
}

/// Start streaming playback of a sample range.
///
/// `source` provides sample data; `channel_view` selects which channel(s) to play.
/// Returns the final playback sample rate (may differ from source for TE mode),
/// or `None` if AudioContext creation failed.
pub(crate) fn start_stream(
    source: Arc<dyn AudioSource>,
    channel_view: ChannelView,
    sample_rate: u32,
    start_sample: usize,
    end_sample: usize,
    params: PlaybackParams,
    play_to_eof: bool,
) -> Option<u32> {
    stop_stream();
    note_context_use();
    LAST_OUTPUT_LEVEL.with(|l| l.set(None));
    STREAM_AUTO_DB.with(|b| {
        b.set((params.gain_mode == GainMode::AutoPeak).then_some(params.auto_peak_gain_db))
    });
    STREAM_HEALTH.with(|h| h.set(StreamHealth::NEW));

    let buffer_rate = te_buffer_rate(sample_rate, params.time_factor());
    let final_rate = buffer_rate.rate;

    let views = output_views(source.as_ref(), channel_view, sample_rate, &params);

    // The rate asked of the audio context. Buffers keep `final_rate`; the
    // browser resamples them when the context runs at another rate.
    let context_rate = super::context::context_rate(final_rate);

    // Reuse existing AudioContext if its sample rate matches; otherwise create new.
    let ctx = STREAM_CTX.with(|c| {
        let existing = c.borrow().clone();
        if let Some(ref ctx) = existing {
            if (ctx.sample_rate() - context_rate as f32).abs() < 1.0 {
                let _ = ctx.resume();
                return Some(ctx.clone());
            }
            // Sample rate changed — must close old and create new
            let _ = ctx.close();
            *c.borrow_mut() = None;
        }
        let new_ctx = super::context::new_context(final_rate).ok()?;
        *c.borrow_mut() = Some(new_ctx.clone());
        Some(new_ctx)
    });
    let Some(ctx) = ctx else {
        web_sys::console::warn_1(&"Playback failed: could not create AudioContext".into());
        return None;
    };

    // Create a master gain node for fade-out on stop
    let gain_node = ctx.create_gain().unwrap();
    let _ = gain_node.connect_with_audio_node(&ctx.destination());

    let generation = STREAM_GEN.with(|g| *g.borrow());
    STREAM_GAIN.with(|g| *g.borrow_mut() = Some(gain_node.clone()));

    // Spawn the async chunk-processing loop
    wasm_bindgen_futures::spawn_local(chunk_loop(
        ctx,
        gain_node,
        generation,
        source,
        views,
        sample_rate,
        buffer_rate,
        start_sample,
        end_sample,
        params,
        play_to_eof,
    ));

    Some(final_rate)
}

/// Async loop that processes and schedules audio chunks.
async fn chunk_loop(
    ctx: AudioContext,
    gain_node: web_sys::GainNode,
    generation: u32,
    source: Arc<dyn AudioSource>,
    views: Vec<ChannelView>,
    source_rate: u32,
    buffer_rate: BufferRate,
    start_sample: usize,
    end_sample: usize,
    params: PlaybackParams,
    play_to_eof: bool,
) {
    let BufferRate {
        rate: final_rate,
        keep_every,
    } = buffer_rate;
    let mut pos = start_sample;
    let crossfade_mode = chunk_overlap(&params) > 0;

    // Gain computation depends on mode:
    // - Off: no gain at all (0 dB)
    // - Manual: gain_db slider only
    // - AutoPeak: pre-scan peak normalization + gain_db slider on top
    // - Adaptive: AGC leveler with smooth envelope following (applied in process_one_chunk)
    let is_adaptive = params.gain_mode == GainMode::Adaptive;
    let manual_boost = params.gain_db; // slider value, additive for all modes

    let auto_peak_gain: f64 = params.auto_peak_gain_db;

    // AGC processor for Adaptive mode — persists across chunks for smooth gain transitions
    let agc = if is_adaptive {
        Some(RefCell::new(AgcProcessor::for_listening(
            AgcConfig::default(),
            final_rate,
        )))
    } else {
        None
    };

    // AGC (Adaptive) is applied per-sample in process_one_chunk, after this.
    let global_gain = fixed_gain_db(params.gain_mode, manual_boost, auto_peak_gain);

    // ── Pre-buffer phase ─────────────────────────────────────────────────────
    // Process PREBUFFER_CHUNKS chunks before scheduling anything, so Web Audio
    // has a comfortable lead and the first audible chunk doesn't skip.
    let mut prebuf: Vec<ChunkAudio> = Vec::with_capacity(PREBUFFER_CHUNKS);
    let mut level = OutputLevelMeter::new(final_rate, params.gain_mode);

    for _ in 0..PREBUFFER_CHUNKS {
        let effective_end = playback_end_bound(&source, end_sample, play_to_eof);
        if pos >= effective_end {
            break;
        }
        let current_gen = STREAM_GEN.with(|g| *g.borrow());
        if current_gen != generation {
            return;
        }

        let (chunk, new_pos) = process_one_chunk(
            generation,
            &source,
            &views,
            source_rate,
            &params,
            global_gain,
            agc.as_ref(),
            pos,
            start_sample,
            effective_end,
            keep_every,
        )
        .await;
        pos = new_pos;

        prebuf.push(chunk);

        // Yield between pre-buffer chunks so the UI stays responsive
        yield_to_browser().await;
    }

    // A context that has not started by now plays nothing. If one at the
    // browser's default rate does start, play through that one.
    let Some((ctx, gain_node)) = started_context(ctx, gain_node, generation).await else {
        return;
    };

    // Now schedule all pre-buffered chunks at once, starting slightly in the future
    let mut scheduled_time = ctx.current_time() + 0.02;
    SCHEDULED_END.with(|s| s.set(scheduled_time));
    FIRST_SCHEDULED.with(|f| f.set(scheduled_time));

    // Fade in from silence to avoid click when crossfading with old stream,
    // to the Auto gain change made while the first chunks were made, if any.
    {
        let param = gain_node.gain();
        let trim = STREAM_TRIM.with(|t| t.get());
        let _ = param.set_value_at_time(0.0, scheduled_time);
        let _ = param.linear_ramp_to_value_at_time(trim, scheduled_time + FADE_IN_MS / 1000.0);
    }

    // With crossfaded chunks, the stride is the chunk without its overlap,
    // which blends with the next chunk's start.
    let stride_duration = (CHUNK_SAMPLES / keep_every) as f64 / final_rate as f64;

    let advance = |chunk: &ChunkAudio| {
        if crossfade_mode {
            // Advance by stride only; the trailing overlap is summed with the
            // next chunk's fade-in by Web Audio.
            stride_duration
        } else {
            chunk.frames() as f64 / final_rate as f64
        }
    };

    for chunk in prebuf {
        if chunk.frames() > 0 {
            chunk.schedule(&ctx, &gain_node, final_rate, scheduled_time);
            scheduled_time += advance(&chunk);
            SCHEDULED_END.with(|s| s.set(scheduled_time));
        }
        // Measured after scheduling, so it never delays the first sound.
        level.add(&chunk);
    }
    level.maybe_report(
        generation,
        pos >= playback_end_bound(&source, end_sample, play_to_eof),
    );

    // ── Streaming phase ──────────────────────────────────────────────────────
    // Continue processing remaining chunks with lookahead throttling.
    loop {
        // Recompute the bound each iteration: follow the decode frontier for a
        // play-to-EOF stream, or clamp to end_sample otherwise (see
        // `playback_end_bound`). No-op for exact-length sources.
        let effective_end = playback_end_bound(&source, end_sample, play_to_eof);
        if pos >= effective_end {
            break;
        }
        let current_gen = STREAM_GEN.with(|g| *g.borrow());
        if current_gen != generation {
            break;
        }

        let (chunk, new_pos) = process_one_chunk(
            generation,
            &source,
            &views,
            source_rate,
            &params,
            global_gain,
            agc.as_ref(),
            pos,
            start_sample,
            effective_end,
            keep_every,
        )
        .await;
        pos = new_pos;

        if chunk.frames() > 0 {
            let lead = scheduled_time - ctx.current_time();
            STREAM_HEALTH.with(|h| {
                let mut health = h.get();
                health.chunks += 1;
                health.min_lead_secs = health.min_lead_secs.min(lead);
                if lead < 0.0 {
                    health.late_chunks += 1;
                }
                h.set(health);
            });
            chunk.schedule(&ctx, &gain_node, final_rate, scheduled_time);
            scheduled_time += advance(&chunk);
            SCHEDULED_END.with(|s| s.set(scheduled_time));
        }
        level.add(&chunk);
        level.maybe_report(generation, false);

        // Yield to browser so UI stays responsive
        yield_to_browser().await;

        // If we're well ahead of playback, sleep before processing next chunk
        let now = ctx.current_time();
        if scheduled_time - now > LOOKAHEAD_SECS {
            let sleep_ms = ((scheduled_time - now - LOOKAHEAD_SECS * 0.5) * 1000.0) as u32;
            if sleep_ms > 10 {
                sleep(sleep_ms).await;
            }
        }
    }

    // Scheduler finished naturally — mark so the playhead animation treats the
    // draining tail as healthy rather than an underrun. Guard on generation so
    // a concurrent stop_stream (which already reset the flag) wins.
    level.maybe_report(generation, true);
    let current_gen = STREAM_GEN.with(|g| *g.borrow());
    if current_gen == generation {
        SCHEDULER_DONE.with(|d| d.set(true));
        release_when_unused(RELEASE_AFTER_MS);
    }
}

/// The context and gain node to schedule a stream on: the ones given when
/// the context is running or starts, or a context at the browser's default
/// rate (with a new gain node) when the given one does not start and that
/// one does. `None` when the stream was stopped while waiting.
async fn started_context(
    ctx: AudioContext,
    gain_node: web_sys::GainNode,
    generation: u32,
) -> Option<(AudioContext, web_sys::GainNode)> {
    if ctx.state() == web_sys::AudioContextState::Running {
        return Some((ctx, gain_node));
    }
    let default_ctx = super::context::default_if_not_started(&ctx).await;
    let stopped = STREAM_GEN.with(|g| *g.borrow()) != generation;
    let Some(default_ctx) = default_ctx else {
        return (!stopped).then_some((ctx, gain_node));
    };
    if stopped {
        let _ = default_ctx.close();
        return None;
    }
    let new_gain = default_ctx.create_gain().ok()?;
    let _ = new_gain.connect_with_audio_node(&default_ctx.destination());
    let _ = ctx.close();
    STREAM_CTX.with(|c| *c.borrow_mut() = Some(default_ctx.clone()));
    STREAM_GAIN.with(|g| *g.borrow_mut() = Some(new_gain.clone()));
    Some((default_ctx, new_gain))
}

thread_local! {
    /// Set by the end-to-end tests: `Some(None)` waits for the next chunk
    /// made, which is then kept as a [`TestCapture`].
    static TEST_CAPTURE: RefCell<Option<Option<TestCapture>>> =
        const { RefCell::new(None) };
}

/// A chunk playback made, as read from the source before any processing.
pub(crate) struct TestCapture {
    /// The first frame it plays.
    pub pos: usize,
    pub source_rate: u32,
    /// Left and right are played: `samples` is the left channel. Otherwise
    /// it is the channel view chosen for playback.
    pub stereo: bool,
    pub samples: Vec<f32>,
}

/// Keep the next chunk playback makes, for [`take_test_capture`].
pub(crate) fn arm_test_capture() {
    TEST_CAPTURE.with(|c| *c.borrow_mut() = Some(None));
}

/// The chunk kept since [`arm_test_capture`]. `None` until one is made.
pub(crate) fn take_test_capture() -> Option<TestCapture> {
    TEST_CAPTURE.with(|c| {
        let mut c = c.borrow_mut();
        let got = c.as_mut()?.take()?;
        *c = None;
        Some(got)
    })
}

/// If a test asked for it, keep the samples this chunk plays, as read from
/// the source before any processing.
fn keep_test_capture(
    raw_views: &[Vec<f32>],
    pos: usize,
    read_start: usize,
    chunk_end: usize,
    source_rate: u32,
    stereo: bool,
) {
    TEST_CAPTURE.with(|c| {
        let mut c = c.borrow_mut();
        let Some(slot @ None) = c.as_mut() else {
            return;
        };
        let Some(first) = raw_views.first() else {
            return;
        };
        let from = pos.saturating_sub(read_start).min(first.len());
        let to = chunk_end
            .saturating_sub(read_start)
            .clamp(from, first.len());
        *slot = Some(TestCapture {
            pos,
            source_rate,
            stereo,
            samples: first[from..to].to_vec(),
        });
    });
}

/// Audio for one scheduled chunk.
enum ChunkAudio {
    Mono(Vec<f32>),
    Stereo { left: Vec<f32>, right: Vec<f32> },
}

impl ChunkAudio {
    fn frames(&self) -> usize {
        match self {
            ChunkAudio::Mono(samples) => samples.len(),
            ChunkAudio::Stereo { left, right } => left.len().min(right.len()),
        }
    }

    fn schedule(&self, ctx: &AudioContext, dest: &web_sys::GainNode, rate: u32, when: f64) {
        match self {
            ChunkAudio::Mono(samples) => schedule_buffer(ctx, dest, samples, rate, when),
            ChunkAudio::Stereo { left, right } => {
                schedule_buffer_stereo(ctx, dest, left, right, rate, when)
            }
        }
    }
}

/// Process a single chunk: prefetch, read, filter, DSP, trim, gain.
/// With two `views`, left and right each go through the whole pipeline on their
/// own. Returns the chunk and the next read position.
async fn process_one_chunk(
    generation: u32,
    source: &Arc<dyn AudioSource>,
    views: &[ChannelView],
    source_rate: u32,
    params: &PlaybackParams,
    global_gain: f64,
    agc: Option<&RefCell<AgcProcessor>>,
    pos: usize,
    start_sample: usize,
    end_sample: usize,
    keep_every: usize,
) -> (ChunkAudio, usize) {
    let overlap = chunk_overlap(params);
    let plan = ChunkPlan::at(params, pos, end_sample);
    let chunk_end = plan.chunk_end;

    let stereo_out = views.len() == 2;
    let read_len = plan.read_len();
    let raw_views = streaming_source::read_views_ready(
        source.as_ref(),
        views,
        plan.warmup_start as u64,
        read_len,
    )
    .await
    .views
    // If part of the region couldn't be loaded, play what is there (missing
    // chunks are silent) rather than stalling the chunk schedule.
    .unwrap_or_else(|| {
        views
            .iter()
            .map(|&cv| source.read_region(cv, plan.warmup_start as u64, read_len))
            .collect()
    });
    keep_test_capture(
        &raw_views,
        pos,
        plan.warmup_start,
        chunk_end,
        source_rate,
        stereo_out,
    );
    let mut raw_views = raw_views;
    if let Some(formants) = &params.formants {
        let wanted = || STREAM_GEN.with(|g| *g.borrow()) == generation;
        formants
            .filter(&mut raw_views, plan.warmup_start as u64, &wanted)
            .await;
    }
    let mut raw_views = raw_views.into_iter();

    // Read one channel view and run it through filters, DSP, trim and gain.
    // The first chunk's start is clean; later ones fade in.
    let process_view = |raw: Vec<f32>, side: usize| -> Vec<f32> {
        let mut out = process_chunk(
            &raw,
            &plan,
            source_rate,
            params,
            side,
            overlap,
            pos <= start_sample,
            keep_every,
        );
        apply_gain(&mut out, global_gain);
        out
    };

    let chunk = if stereo_out {
        let mut left = process_view(raw_views.next().unwrap_or_default(), 0);
        let mut right = process_view(raw_views.next().unwrap_or_default(), 1);
        if let Some(agc_cell) = agc {
            agc_cell.borrow_mut().process_stereo(&mut left, &mut right);
        }
        ChunkAudio::Stereo { left, right }
    } else {
        let mut samples = process_view(raw_views.next().unwrap_or_default(), 0);
        if let Some(agc_cell) = agc {
            agc_cell.borrow_mut().process(&mut samples);
        }
        ChunkAudio::Mono(samples)
    };

    (chunk, chunk_end)
}

pub(crate) fn apply_filters(
    samples: &[f32],
    sample_rate: u32,
    params: &PlaybackParams,
) -> Vec<f32> {
    let mut result = if params.filter_enabled {
        match params.filter_quality {
            FilterQuality::Fast => apply_eq_filter_fast(
                samples,
                sample_rate,
                params.filter_freq_low,
                params.filter_freq_high,
                params.filter_db_below,
                params.filter_db_selected,
                params.filter_db_harmonics,
                params.filter_db_above,
                params.filter_band_mode,
            ),
            FilterQuality::Spectral => apply_eq_filter(
                samples,
                sample_rate,
                params.filter_freq_low,
                params.filter_freq_high,
                params.filter_db_below,
                params.filter_db_selected,
                params.filter_db_harmonics,
                params.filter_db_above,
                params.filter_band_mode,
            ),
        }
    } else if selection_bandpass_active(sample_rate, params) {
        apply_bandpass(
            samples,
            sample_rate,
            params.sel_freq_low,
            params.sel_freq_high,
        )
    } else {
        samples.to_vec()
    };

    // Apply notch filters after EQ/bandpass
    if params.notch_enabled && !params.notch_bands.is_empty() {
        result = crate::dsp::notch::apply_notch_filters(&result, sample_rate, &params.notch_bands);
    }

    // Apply spectral subtraction after notch
    if params.noise_reduce_enabled {
        if let Some(ref floor) = params.noise_reduce_floor {
            result = crate::dsp::spectral_sub::apply_spectral_subtraction(
                &result,
                sample_rate,
                floor,
                params.noise_reduce_strength,
                0.05,
            );
        }
    }

    result
}

/// Compute the carrier frequencies for the heterodyne mode. `base` is the
/// LOWEST carrier; the comb tiles UPWARD from it:
/// `base, base + spacing, …, base + (count-1)·spacing`. With count = 1 this is
/// just `[base]` (classic single-carrier). Anchoring at the bottom — rather
/// than centering on `base` — lets the user tune the low edge and grow the
/// comb up to cover the focus band from below.
pub(crate) fn het_carriers(base: f64, spacing: f64, count: u32) -> Vec<f64> {
    let n = count.max(1);
    if n == 1 || spacing <= 0.0 {
        return vec![base];
    }
    (0..n).map(|i| base + i as f64 * spacing).collect()
}

/// The selection's frequency band, when it has one. A selection that only
/// covers a time range (its band is 0 Hz to Nyquist) has none, so it doesn't
/// retune HET.
pub(crate) fn selection_freq_band(
    sel_freq_low: f64,
    sel_freq_high: f64,
    has_selection: bool,
    nyquist: f64,
) -> Option<(f64, f64)> {
    (has_selection && (sel_freq_low > 0.0 || sel_freq_high < nyquist))
        .then_some((sel_freq_low, sel_freq_high))
}

/// The carriers HET mixes with, in playback and in the XForm display: one
/// carrier at `het_freq`, or a comb tiling upward from it. With a selection
/// band, a single carrier sits at the band's centre and a comb starts at its
/// low edge.
pub(crate) fn het_carriers_for(
    het_freq: f64,
    comb_count: u32,
    comb_spacing: f64,
    band: Option<(f64, f64)>,
) -> Vec<f64> {
    if comb_count <= 1 {
        vec![band.map_or(het_freq, |(lo, hi)| (lo + hi) / 2.0)]
    } else {
        het_carriers(
            band.map_or(het_freq, |(lo, _)| lo),
            comb_spacing,
            comb_count,
        )
    }
}

/// The band the comb of bands covers: the HFR band, or the whole
/// recording from the comb's usual lowest band (16.5 kHz) up when no band is
/// set. None when HET doesn't use that comb.
pub(crate) fn ssb_comb_band(on: bool, hfr_lo: f64, hfr_hi: f64) -> Option<(f64, f64)> {
    on.then_some(if hfr_hi > hfr_lo {
        (hfr_lo, hfr_hi)
    } else {
        (16_500.0, f64::INFINITY)
    })
}

/// What HET mixes the recording with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HetTuning {
    /// One carrier, or a comb of carriers that each hear both sides.
    Carriers(Vec<f64>),
    /// The comb of bands.
    Comb(CombBands),
}

impl HetTuning {
    /// `comb` is [`PlaybackParams::ssb_comb_band`] with the comb's tuning, and
    /// `band` the selection's frequency band ([`selection_freq_band`]), which
    /// the comb then covers in place of the HFR band. Where the comb can't
    /// play the band (one that is too low, or too low a sample rate), one
    /// carrier is used.
    pub(crate) fn new(
        (comb_band, comb_tuning): (Option<(f64, f64)>, CombTuning),
        (het_freq, comb_count, comb_spacing): (f64, u32, f64),
        band: Option<(f64, f64)>,
        sample_rate: u32,
    ) -> Self {
        let mut comb_count = comb_count;
        if let Some((lo, hi)) = comb_band.map(|hfr| band.unwrap_or(hfr)) {
            if let Some(bands) = CombBands::covering(lo, hi, sample_rate, comb_tuning) {
                return Self::Comb(bands);
            }
            comb_count = 1;
        }
        Self::Carriers(het_carriers_for(het_freq, comb_count, comb_spacing, band))
    }

    fn for_params(params: &PlaybackParams, band: Option<(f64, f64)>, sample_rate: u32) -> Self {
        Self::new(
            (params.ssb_comb_band, params.het_comb),
            (
                params.het_freq,
                params.het_comb_count,
                params.het_comb_spacing,
            ),
            band,
            sample_rate,
        )
    }
}

/// HET for live audio: keeps the state of the carriers and filters between
/// buffers.
pub(crate) struct LiveHet {
    carriers: RealtimeCombHet,
    comb: Option<LiveBandMover>,
}

impl LiveHet {
    pub(crate) fn new() -> Self {
        Self {
            carriers: RealtimeCombHet::new(),
            comb: None,
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new();
    }

    /// One buffer of `input` through HET as `params` asks, for one output or
    /// for left and right (`sides` 1 or 2).
    pub(crate) fn process(
        &mut self,
        input: &[f32],
        sample_rate: u32,
        params: &PlaybackParams,
        sides: usize,
    ) -> Vec<Vec<f32>> {
        match HetTuning::for_params(params, None, sample_rate) {
            HetTuning::Comb(bands) => {
                live_mover(&mut self.comb, sample_rate, sides).process(input, &bands.moves())
            }
            HetTuning::Carriers(freqs) => {
                self.comb = None;
                let mut out = vec![0.0; input.len()];
                self.carriers
                    .process(input, &mut out, sample_rate, &freqs, params.het_cutoff);
                vec![out; sides]
            }
        }
    }
}

/// The band mover in `slot`, made anew when it is for another sample rate or
/// another number of outputs.
pub(crate) fn live_mover(
    slot: &mut Option<LiveBandMover>,
    sample_rate: u32,
    sides: usize,
) -> &mut LiveBandMover {
    if !slot.as_ref().is_some_and(|m| m.fits(sample_rate, sides)) {
        *slot = None;
    }
    slot.get_or_insert_with(|| LiveBandMover::new(sample_rate, sides))
}

/// The playback mode applied to a piece of a recording, then the pitch shift
/// added to it. A time expansion is not applied here: it only changes the
/// sample rate of the audio buffers ([`te_buffer_rate`]).
///
/// `start_sample` is the position of `samples[0]` in the recording: HET takes
/// its carriers' phases from it, so chunks join without a click. `side` is the
/// output channel, 0 left or 1 right, which matters only with
/// [`PlaybackParams::makes_stereo`].
pub(crate) fn apply_dsp_mode(
    samples: &[f32],
    sample_rate: u32,
    params: &PlaybackParams,
    start_sample: u64,
    side: usize,
) -> Vec<f32> {
    let mut out = match params.mode {
        PlaybackMode::Normal | PlaybackMode::TimeExpansion | PlaybackMode::PitchShift => {
            samples.to_vec()
        }
        PlaybackMode::Heterodyne => {
            let band = params.selection_band(sample_rate);
            match HetTuning::for_params(params, band, sample_rate) {
                HetTuning::Comb(bands) => {
                    bands
                        .moves()
                        .process(samples, sample_rate, start_sample, side)
                }
                HetTuning::Carriers(freqs) => heterodyne_comb_mix(
                    samples,
                    sample_rate,
                    &freqs,
                    params.het_cutoff,
                    start_sample,
                ),
            }
        }
        PlaybackMode::ZeroCrossing => zc_divide_with_level(
            samples,
            sample_rate,
            params.zc_factor as u32,
            params.filter_enabled,
            params.zc_lowest_bat_hz,
            ClickLevel::playback(params.zc_reference),
        ),
    };
    let pitch = params.pitch();
    if !pitch.is_bypass() {
        out = pitch_shift_realtime(&out, pitch);
    }
    let offset = params.offset_hz();
    if offset != 0.0 {
        out = BandMoves::whole(offset, sample_rate).process(&out, sample_rate, start_sample, 0);
    }
    out
}

/// The highest sample rate an audio context is asked to run at.
///
/// Firefox makes a context at 500 kHz without any error, but the context
/// never starts: its clock stays at 0 and nothing plays, so a 500 kHz
/// recording was silent in every mode but TE. At 384 kHz it runs (measured in
/// Firefox 160). Chrome runs at 500 kHz, but no sound card does, so the cap
/// costs nothing there.
pub(crate) const MAX_CONTEXT_RATE: u32 = 384_000;

/// The lowest rate asked of an audio context or given to an audio buffer:
/// the Web Audio specification requires support from 8 kHz, and no lower.
const MIN_BUFFER_RATE: u32 = 8_000;

/// The sample rate to ask of the audio context for buffers at `buffer_rate`.
pub(crate) fn context_rate_for(buffer_rate: u32) -> u32 {
    buffer_rate.clamp(MIN_BUFFER_RATE, MAX_CONTEXT_RATE)
}

/// How many times each sample of a buffer at `sample_rate` is repeated to
/// bring the buffer up to [`MIN_BUFFER_RATE`]. 1 when it is there already.
fn low_rate_multiplier(sample_rate: u32) -> u32 {
    MIN_BUFFER_RATE.div_ceil(sample_rate.max(1)).max(1)
}

/// `samples` at `sample_rate`, raised to `sample_rate * k`: each sample is
/// repeated `k` times, and a low-pass at 45% of `sample_rate` removes the
/// copies of the sound that repeating puts above half of `sample_rate`.
fn raise_rate(samples: &[f32], sample_rate: u32, k: u32) -> Vec<f32> {
    let mut out: Vec<f32> = samples
        .iter()
        .flat_map(|&v| std::iter::repeat_n(v, k as usize))
        .collect();
    crate::dsp::filters::Butterworth::lowpass(
        8,
        (sample_rate * k) as f32,
        0.45 * sample_rate as f32,
    )
    .process_in_place(&mut out);
    out
}

/// A sample rate every browser accepts for an audio buffer: the Web Audio
/// specification requires support up to 96 kHz, and no more.
const SAFE_BUFFER_RATE: u32 = 96_000;

/// How many input samples go into one output sample when a buffer at
/// `sample_rate` has to be lowered to [`SAFE_BUFFER_RATE`] or under.
fn safe_rate_divisor(sample_rate: u32) -> u32 {
    sample_rate.div_ceil(SAFE_BUFFER_RATE).max(1)
}

/// An audio buffer holding `channels` (all the same length) at `sample_rate`.
///
/// Chrome takes buffers up to 768 kHz. Firefox refuses the rates of most bat
/// recordings, and playback of a 500 kHz file was silent there in every mode
/// but TE. When the browser refuses the rate, the samples are low-passed and
/// thinned to a rate it must accept. The buffer lasts as long either way, so
/// the scheduling does not change. Sound above half the lower rate is lost,
/// which no speaker would have played.
fn make_buffer(
    ctx: &AudioContext,
    channels: &[&[f32]],
    sample_rate: u32,
) -> Option<web_sys::AudioBuffer> {
    let len = channels.iter().map(|c| c.len()).min()?;
    let count = channels.len() as u32;
    // TE at a large factor gives a rate under the lowest a browser has to
    // take. The buffer lasts as long at the raised rate.
    let k = low_rate_multiplier(sample_rate);
    if k > 1 {
        let raised: Vec<Vec<f32>> = channels
            .iter()
            .map(|ch| raise_rate(&ch[..len], sample_rate, k))
            .collect();
        let buffer = ctx
            .create_buffer(count, (len as u32) * k, (sample_rate * k) as f32)
            .ok()?;
        for (i, ch) in raised.iter().enumerate() {
            let _ = buffer.copy_to_channel(ch, i as i32);
        }
        return Some(buffer);
    }
    if let Ok(buffer) = ctx.create_buffer(count, len as u32, sample_rate as f32) {
        for (i, ch) in channels.iter().enumerate() {
            let _ = buffer.copy_to_channel(&ch[..len], i as i32);
        }
        return Some(buffer);
    }
    let m = safe_rate_divisor(sample_rate);
    if m <= 1 {
        return None;
    }
    let thinned: Vec<Vec<f32>> = channels
        .iter()
        .map(|ch| crate::dsp::filters::decimate(&ch[..len], sample_rate, sample_rate / m))
        .collect();
    let out_len = thinned.iter().map(|c| c.len()).min()?;
    let buffer = ctx
        .create_buffer(count, out_len as u32, sample_rate as f32 / m as f32)
        .ok()?;
    for (i, ch) in thinned.iter().enumerate() {
        let _ = buffer.copy_to_channel(&ch[..out_len], i as i32);
    }
    Some(buffer)
}

fn schedule_buffer(
    ctx: &AudioContext,
    dest: &web_sys::GainNode,
    samples: &[f32],
    sample_rate: u32,
    when: f64,
) {
    let Some(buffer) = make_buffer(ctx, &[samples], sample_rate) else {
        return;
    };
    let Ok(source) = ctx.create_buffer_source() else {
        return;
    };
    source.set_buffer(Some(&buffer));
    let _ = source.connect_with_audio_node(dest);
    let _ = source.start_with_when(when);
}

fn schedule_buffer_stereo(
    ctx: &AudioContext,
    dest: &web_sys::GainNode,
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    when: f64,
) {
    let Some(buffer) = make_buffer(ctx, &[left, right], sample_rate) else {
        return;
    };
    let Ok(source) = ctx.create_buffer_source() else {
        return;
    };
    source.set_buffer(Some(&buffer));
    let _ = source.connect_with_audio_node(dest);
    let _ = source.start_with_when(when);
}

async fn yield_to_browser() {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback(&resolve);
        }
    });
    let _ = JsFuture::from(promise).await;
}

async fn sleep(ms: u32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms as i32);
        }
    });
    let _ = JsFuture::from(promise).await;
}

#[cfg(test)]
mod tests {

    /// The peak (dBFS) of one middle chunk of `samples` at `rate` played with
    /// `params`, after the warm-up and fades.
    fn chunk_peak_db(samples: &[f32], rate: u32, params: &super::PlaybackParams) -> f64 {
        use super::{chunk_overlap, process_chunk, ChunkPlan};
        let pos = samples.len() / 4;
        let plan = ChunkPlan::at(params, pos, samples.len());
        let raw = &samples[plan.warmup_start..plan.trailing_end];
        let out = process_chunk(raw, &plan, rate, params, 0, chunk_overlap(params), false, 1);
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        20.0 * (peak.max(1e-12) as f64).log10()
    }

    /// Find recordings' preview: a 40 kHz call at 384 kHz is heard in pitch shift
    /// (÷32 into about 1.25 kHz) and time expansion through the bat band, and so is
    /// a 4 kHz bird song at 96 kHz played 1:1. In pitch shift through the bat band
    /// (16 to 48 kHz) the bird song is lost: the measured level is printed for the
    /// report.
    #[test]
    fn preview_params_play_calls_in_the_bat_band() {
        use super::PlaybackParams;
        use crate::dsp::pitch_shift::PitchFactor;
        use crate::state::PlaybackMode;
        let tone = |rate: u32, hz: f32, secs: f32| -> Vec<f32> {
            (0..(rate as f32 * secs) as usize)
                .map(|i| 0.5 * (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin())
                .collect()
        };
        let bat = tone(384_000, 40_000.0, 2.0);
        let band = Some((16_000.0, 192_000.0));
        let ps = PlaybackParams::preview(
            PlaybackMode::PitchShift,
            8.0,
            PitchFactor::down(32.0),
            band,
            0.0,
        );
        let te = PlaybackParams::preview(
            PlaybackMode::TimeExpansion,
            8.0,
            PitchFactor::down(32.0),
            band,
            0.0,
        );
        let ps_db = chunk_peak_db(&bat, 384_000, &ps);
        let te_db = chunk_peak_db(&bat, 384_000, &te);
        assert!(ps_db > -12.0, "bat call in pitch shift: {ps_db:.1} dBFS");
        assert!(te_db > -8.0, "bat call in time expansion: {te_db:.1} dBFS");

        let bird = tone(96_000, 4_000.0, 4.0);
        let normal =
            PlaybackParams::preview(PlaybackMode::Normal, 8.0, PitchFactor::down(8.0), None, 0.0);
        let bird_ps = PlaybackParams::preview(
            PlaybackMode::PitchShift,
            8.0,
            PitchFactor::down(8.0),
            Some((16_000.0, 48_000.0)),
            0.0,
        );
        let normal_db = chunk_peak_db(&bird, 96_000, &normal);
        let bird_ps_db = chunk_peak_db(&bird, 96_000, &bird_ps);
        assert!(normal_db > -7.0, "bird song 1:1: {normal_db:.1} dBFS");
        println!("4 kHz tone at 96 kHz, pitch shift ÷8 through 16-48 kHz: {bird_ps_db:.1} dBFS (1:1: {normal_db:.1} dBFS)");
        assert!(bird_ps_db < normal_db - 40.0);
    }

    /// The factor TE applies is the one asked for, up to x256, while the
    /// output rate is under 384 kHz, and the one the limited rate gives
    /// above it.
    #[test]
    fn te_applied_factor_follows_the_output_rate() {
        use super::{te_applied_factor, te_buffer_rate, te_playback_speed, BufferRate};
        let te_output_rate = |rate, factor| te_buffer_rate(rate, factor).rate;
        assert_eq!(te_output_rate(256_000, 10.0), 25_600);
        assert_eq!(te_applied_factor(256_000, 10.0), 10.0);
        assert_eq!(te_applied_factor(256_000, 1.0), 1.0);
        assert_eq!(te_applied_factor(48_000, -4.0), -4.0);
        // Rates under 8 kHz are kept: `make_buffer` raises the buffer's rate.
        assert_eq!(te_output_rate(44_100, 10.0), 4_410);
        assert_eq!(te_applied_factor(44_100, 10.0), 10.0);
        assert!((te_playback_speed(44_100, 10.0) - 0.1).abs() < 1e-12);
        assert_eq!(te_output_rate(384_000, 256.0), 1_500);
        assert_eq!(te_applied_factor(384_000, 256.0), 256.0);
        // A factor past x256 is x256.
        assert_eq!(te_output_rate(384_000, 1_000.0), 1_500);
        // 256 kHz sped up x2 is 512 kHz: one sample in 6 at 85.3 kHz.
        assert_eq!(
            te_buffer_rate(256_000, -2.0),
            BufferRate {
                rate: 85_333,
                keep_every: 6
            }
        );
        // The fastest there is, of the highest rate there is.
        for (rate, factor) in [
            (256_000, -2.0),
            (384_000, -2.0),
            (500_000, -256.0),
            (44_100, -1.5),
            (8_000, -16.0),
        ] {
            let buffer = te_buffer_rate(rate, factor);
            assert!(buffer.rate <= 96_000, "{rate} Hz, {factor}: {buffer:?}");
            assert_eq!(96_000 % buffer.keep_every, 0);
            let applied = te_applied_factor(rate, factor);
            assert!(
                (applied / factor - 1.0).abs() < 1e-4,
                "{rate} Hz: {applied}"
            );
        }
        // At the recording's own speed every sample is kept.
        assert_eq!(te_buffer_rate(500_000, 1.0).keep_every, 1);
        assert_eq!(te_buffer_rate(500_000, 1.0).rate, 500_000);
    }

    #[test]
    fn sped_up_chunks_join_and_keep_the_tone() {
        // A 3 kHz tone in a 384 kHz file, played 4 times as fast: heard at
        // 12 kHz, with no step where two chunks meet.
        use super::{
            process_chunk, te_buffer_rate, ChunkPlan, PitchFactor, PlaybackMode, PlaybackParams,
        };
        let rate = 384_000;
        let x: Vec<f32> = (0..250_000)
            .map(|i| (std::f64::consts::TAU * 3_000.0 * i as f64 / rate as f64).sin() as f32)
            .collect();
        let params = PlaybackParams::preview(
            PlaybackMode::TimeExpansion,
            -4.0,
            PitchFactor::from_signed(1.0),
            None,
            0.0,
        );
        let buffer = te_buffer_rate(rate, params.time_factor());
        let mut out = Vec::new();
        for pos in [0, 96_000] {
            let plan = ChunkPlan::at(&params, pos, x.len());
            let raw = &x[plan.warmup_start..plan.trailing_end];
            out.extend(process_chunk(
                raw,
                &plan,
                rate,
                &params,
                0,
                0,
                pos == 0,
                buffer.keep_every,
            ));
        }
        assert_eq!(out.len(), 2 * 96_000 / buffer.keep_every);
        // Past the filter's start.
        let steady = &out[500..];
        let crossings = steady
            .windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count();
        let hz = crossings as f64 * buffer.rate as f64 / steady.len() as f64;
        assert!((hz - 12_000.0).abs() < 100.0, "{hz} Hz");
        let peak = steady.iter().fold(0.0f32, |p, v| p.max(v.abs()));
        assert!((0.95..1.02).contains(&peak), "{peak}");
        // The second difference of a sine of this pitch is at most
        // (2 pi f / rate)^2.
        let limit = (std::f64::consts::TAU * 12_000.0 / buffer.rate as f64).powi(2) as f32;
        let worst = steady
            .windows(3)
            .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(worst < 1.05 * limit, "{worst} against {limit}");
    }

    #[test]
    fn a_context_is_never_asked_to_run_above_384_khz() {
        use super::context_rate_for;
        assert_eq!(context_rate_for(500_000), 384_000);
        assert_eq!(context_rate_for(384_000), 384_000);
        assert_eq!(context_rate_for(256_000), 256_000);
        assert_eq!(context_rate_for(44_100), 44_100);
        // TE buffers under 8 kHz play in an 8 kHz context.
        assert_eq!(context_rate_for(1_500), 8_000);
    }

    /// A refused buffer rate is divided down to 96 kHz or under.
    #[test]
    fn a_refused_buffer_rate_is_divided_down_to_a_safe_one() {
        use super::{safe_rate_divisor, SAFE_BUFFER_RATE};
        for rate in [44_100, 96_000, 192_000, 256_000, 384_000, 500_000] {
            let m = safe_rate_divisor(rate);
            assert!(rate / m <= SAFE_BUFFER_RATE, "{rate} / {m}");
            assert!(m == 1 || rate / (m - 1) > SAFE_BUFFER_RATE, "{rate} / {m}");
        }
        assert_eq!(safe_rate_divisor(500_000), 6);
        assert_eq!(safe_rate_divisor(96_000), 1);
    }

    #[test]
    fn time_only_selection_does_not_retune_het() {
        use super::{het_carriers_for, selection_freq_band};
        let nyq = 192_000.0;
        assert_eq!(selection_freq_band(0.0, nyq, true, nyq), None);
        assert_eq!(selection_freq_band(30_000.0, 50_000.0, false, nyq), None);
        assert_eq!(
            selection_freq_band(30_000.0, 50_000.0, true, nyq),
            Some((30_000.0, 50_000.0))
        );
        assert_eq!(
            het_carriers_for(45_000.0, 1, 30_000.0, None),
            vec![45_000.0]
        );
        assert_eq!(
            het_carriers_for(45_000.0, 1, 30_000.0, Some((30_000.0, 50_000.0))),
            vec![40_000.0]
        );
        assert_eq!(
            het_carriers_for(31_000.0, 3, 30_000.0, None),
            vec![31_000.0, 61_000.0, 91_000.0]
        );
        assert_eq!(
            het_carriers_for(31_000.0, 2, 30_000.0, Some((20_000.0, 80_000.0))),
            vec![20_000.0, 50_000.0]
        );
    }

    use super::{
        apply_dsp_mode, effective_ps_offset, het_carriers, ssb_comb_band, te_buffer_rate,
        AfterMode, HetTuning, LiveHet, PitchFactor, PlaybackMode, PlaybackParams,
    };
    use crate::dsp::heterodyne::{CombBands, CombTuning};

    #[test]
    fn het_tuning_picks_the_comb_or_carriers() {
        let rate = 384_000;
        let carriers = (31_000.0, 3, 30_000.0);
        let tuning =
            |comb, band, rate| HetTuning::new((comb, CombTuning::default()), carriers, band, rate);
        let comb = |lo, hi| {
            let bands = CombBands::covering(lo, hi, rate, CombTuning::default());
            HetTuning::Comb(bands.unwrap())
        };
        let hfr = ssb_comb_band(true, 16_000.0, 120_000.0);
        assert_eq!(tuning(hfr, None, rate), comb(16_000.0, 120_000.0));
        // A selection's band replaces the HFR band.
        assert_eq!(
            tuning(hfr, Some((40_000.0, 60_000.0)), rate),
            comb(40_000.0, 60_000.0)
        );
        // No HFR band: the whole recording.
        assert_eq!(
            tuning(ssb_comb_band(true, 0.0, 0.0), None, rate),
            comb(16_500.0, 192_000.0)
        );
        // What the comb can't play has one carrier.
        assert_eq!(
            tuning(hfr, Some((1_000.0, 5_000.0)), rate),
            HetTuning::Carriers(vec![3_000.0])
        );
        assert_eq!(
            tuning(ssb_comb_band(true, 0.0, 8_000.0), None, 16_000),
            HetTuning::Carriers(vec![31_000.0])
        );
        // The comb is off.
        assert_eq!(
            tuning(ssb_comb_band(false, 16_000.0, 120_000.0), None, rate),
            HetTuning::Carriers(vec![31_000.0, 61_000.0, 91_000.0])
        );
    }

    /// Playback's chunks and live listening's buffers give the same audio as
    /// one pass, with the comb and with carriers that don't complete whole
    /// cycles in a chunk.
    #[test]
    fn het_chunks_and_live_buffers_join_without_a_click() {
        use super::{process_chunk, ChunkPlan, CHUNK_SAMPLES};
        use crate::state::PlaybackMode;
        for rate in [192_000u32, 250_000, 384_000] {
            let len = CHUNK_SAMPLES * 2 + 5_000;
            let x: Vec<f32> = (0..len)
                .map(|i| (std::f64::consts::TAU * 47_300.0 * i as f64 / rate as f64).sin() as f32)
                .collect();
            for comb_band in [Some((16_000.0, rate as f64 / 2.0)), None] {
                let params = PlaybackParams {
                    het_freq: 44_321.0,
                    het_cutoff: 15_000.0,
                    ssb_comb_band: comb_band,
                    ..PlaybackParams::preview(
                        PlaybackMode::Heterodyne,
                        1.0,
                        crate::dsp::pitch_shift::PitchFactor::down(1.0),
                        None,
                        0.0,
                    )
                };
                let whole = super::apply_dsp_mode(&x, rate, &params, 0, 0);
                let mut chunks = Vec::new();
                while chunks.len() < len {
                    let plan = ChunkPlan::at(&params, chunks.len(), len);
                    let raw = &x[plan.warmup_start..plan.trailing_end];
                    chunks.extend(process_chunk(raw, &plan, rate, &params, 0, 0, false, 1));
                }
                let mut live_het = LiveHet::new();
                let live: Vec<f32> = x
                    .chunks(1_021)
                    .flat_map(|buf| live_het.process(buf, rate, &params, 1).remove(0))
                    .collect();
                assert_eq!((chunks.len(), live.len()), (len, len));
                // Not the first and last samples, where one pass has silence
                // around the recording and live listening has not.
                let part = 8_192..len - 8_192;
                let furthest = |y: &[f32]| {
                    let apart = part.clone().map(|i| (whole[i] - y[i]).abs());
                    apart.fold(0.0f32, f32::max)
                };
                let worst = furthest(&chunks);
                assert!(worst < 1e-3, "{rate} Hz, {comb_band:?}, chunks: {worst}");
                if comb_band.is_none() {
                    let worst = furthest(&live);
                    assert!(worst < 1e-3, "{rate} Hz, live: {worst}");
                    continue;
                }
                // The live comb's sound comes out later, at another phase. It
                // is one steady tone at 8.3 kHz (the band is heard from 1.5
                // and begins at 40.5), where each sample follows from the two
                // before it.
                let step = std::f64::consts::TAU * 8_300.0 / rate as f64;
                let worst = part
                    .clone()
                    .map(|i| {
                        let next = 2.0 * step.cos() * live[i - 1] as f64 - live[i - 2] as f64;
                        (live[i] as f64 - next).abs()
                    })
                    .fold(0.0, f64::max);
                assert!(worst < 1e-3, "{rate} Hz, live comb: {worst}");
                let peak = live[part.clone()]
                    .iter()
                    .fold(0.0f32, |p, v| p.max(v.abs()));
                assert!((0.48..0.52).contains(&peak), "{rate} Hz, live comb: {peak}");
            }
        }
    }

    /// The frequency and level (RMS) of the middle half of `x`, one tone.
    fn tone_of(x: &[f32], rate: u32) -> (f64, f64) {
        let mid = &x[x.len() / 4..x.len() * 3 / 4];
        let crossings = mid
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        let power: f64 = mid.iter().map(|v| (*v as f64).powi(2)).sum();
        (
            crossings as f64 / 2.0 * rate as f64 / mid.len() as f64,
            (power / mid.len() as f64).sqrt(),
        )
    }

    fn tone(hz: f64, rate: u32) -> Vec<f32> {
        (0..rate as usize / 2)
            .map(|i| (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin() as f32 * 0.5)
            .collect()
    }

    fn params_of(mode: PlaybackMode) -> PlaybackParams {
        PlaybackParams::preview(mode, 10.0, PitchFactor::down(10.0), None, 0.0)
    }

    #[test]
    fn the_ps_offset_raises_or_lowers_what_is_heard() {
        let rate = 192_000;
        for (offset, heard) in [(0.0, 5_000.0), (2_000.0, 7_000.0), (-3_000.0, 2_000.0)] {
            let params = PlaybackParams {
                ps_offset_hz: offset,
                ..params_of(PlaybackMode::PitchShift)
            };
            let out = apply_dsp_mode(&tone(50_000.0, rate), rate, &params, 0, 0);
            let (hz, _) = tone_of(&out, rate);
            assert!((hz - heard).abs() < 60.0, "{offset}: {hz} Hz");
        }
        // Lowering stops where the band's low edge would go below 0 Hz.
        let ten = PitchFactor::down(10.0);
        assert_eq!(effective_ps_offset(-9_000.0, 40_000.0, ten), -4_000.0);
        assert_eq!(effective_ps_offset(9_000.0, 40_000.0, ten), 9_000.0);
        assert_eq!(effective_ps_offset(-9_000.0, 0.0, ten), -9_000.0);
    }

    #[test]
    fn a_pitch_shift_and_a_time_expansion_can_be_added_to_het() {
        let rate = 192_000;
        let params = PlaybackParams {
            het_freq: 40_000.0,
            het_cutoff: 15_000.0,
            after: AfterMode {
                pitch: PitchFactor::down(2.0),
                te: 4.0,
            },
            ..params_of(PlaybackMode::Heterodyne)
        };
        // 48 kHz is 8 kHz from the carrier, halved, and the buffers play at a
        // quarter of the recording's rate.
        let out = apply_dsp_mode(&tone(48_000.0, rate), rate, &params, 0, 0);
        assert!((tone_of(&out, rate).0 - 4_000.0).abs() < 60.0);
        assert_eq!(te_buffer_rate(rate, params.time_factor()).rate, rate / 4);
        // A mode's own factor is not used in another mode.
        assert_eq!(params.pitch(), PitchFactor::down(2.0));
        assert_eq!(params_of(PlaybackMode::ZeroCrossing).time_factor(), 1.0);
        assert!(params_of(PlaybackMode::ZeroCrossing).pitch().is_bypass());
    }

    #[test]
    fn the_comb_can_be_spread_from_left_to_right_and_by_pitch() {
        let rate = 192_000;
        let params = |tuning| PlaybackParams {
            ssb_comb_band: ssb_comb_band(true, 16_000.0, 96_000.0),
            het_comb: tuning,
            ..params_of(PlaybackMode::Heterodyne)
        };
        let spread = params(CombTuning {
            left_to_right: true,
            step_hz: 2_000.0,
            ..CombTuning::default()
        });
        // (recording, heard): in the lowest band and in the tenth, 9 steps up.
        for (hz, heard, left_is_louder) in [
            (20_500.0, 5_500.0, true),
            (92_500.0, 5_500.0 + 18_000.0, false),
        ] {
            let x = tone(hz, rate);
            let side = |side| tone_of(&apply_dsp_mode(&x, rate, &spread, 0, side), rate);
            let ((left_hz, left), (right_hz, right)) = (side(0), side(1));
            let (loud_hz, loud, quiet) = if left_is_louder {
                (left_hz, left, right)
            } else {
                (right_hz, right, left)
            };
            assert!((loud_hz - heard).abs() < 100.0, "{hz}: {loud_hz} Hz");
            assert!(loud > 100.0 * quiet, "{hz}: {loud} and {quiet}");
        }
        assert!(spread.makes_stereo(rate));
        assert!(!params(CombTuning::default()).makes_stereo(rate));

        // Both sides are made from the channels chosen, mixed to mono.
        let views = |channels: u32, view, params: &PlaybackParams| {
            let silence = vec![0.0; 8 * channels as usize];
            let (_, source) =
                oversample_core::audio::source::decoded_source(silence, channels, rate, None);
            super::output_views(source.as_ref(), view, rate, params)
        };
        use crate::audio::source::ChannelView::*;
        assert_eq!(views(2, Stereo, &spread), [MonoMix; 2]);
        assert_eq!(views(2, Channel(1), &spread), [Channel(1); 2]);
        assert_eq!(views(6, Pair(2, 3), &spread), [Pair(2, 3); 2]);
        let plain = params(CombTuning::default());
        assert_eq!(views(2, Stereo, &plain), [Channel(0), Channel(1)]);
        assert_eq!(views(6, Pair(2, 3), &plain).len(), 2);
        assert_eq!(views(6, Channel(3), &plain), [Channel(3)]);

        // One carrier has nothing to spread.
        assert!(!PlaybackParams {
            ssb_comb_band: None,
            ..spread
        }
        .makes_stereo(rate));
    }

    #[test]
    fn het_carriers_single_is_just_base() {
        assert_eq!(het_carriers(45_000.0, 30_000.0, 1), vec![45_000.0]);
        // Zero count clamps to 1; zero/non-positive spacing collapses to one carrier.
        assert_eq!(het_carriers(45_000.0, 30_000.0, 0), vec![45_000.0]);
        assert_eq!(het_carriers(45_000.0, 0.0, 4), vec![45_000.0]);
    }

    #[test]
    fn het_carriers_tile_upward_from_base() {
        // Bottom-anchored: the first carrier is the base, the rest tile upward.
        assert_eq!(
            het_carriers(20_000.0, 10_000.0, 3),
            vec![20_000.0, 30_000.0, 40_000.0]
        );
        assert_eq!(
            het_carriers(30_000.0, 12_000.0, 2),
            vec![30_000.0, 42_000.0]
        );
        // The base is always the lowest carrier — the comb never dips below it.
        let c = het_carriers(30_000.0, 12_000.0, 4);
        let lowest = c.iter().cloned().fold(f64::INFINITY, f64::min);
        assert_eq!(lowest, 30_000.0);
    }

    #[test]
    fn a_low_rate_buffer_is_raised_to_8_khz_or_more() {
        use super::{low_rate_multiplier, raise_rate};
        assert_eq!(low_rate_multiplier(8_000), 1);
        assert_eq!(low_rate_multiplier(48_000), 1);
        assert_eq!(low_rate_multiplier(4_410), 2);
        assert_eq!(low_rate_multiplier(1_500), 6);
        // A 100 Hz tone at 1.5 kHz is still a 100 Hz tone of the same size
        // at 9 kHz, six times as many samples.
        let tone: Vec<f32> = (0..1_500)
            .map(|i| (std::f32::consts::TAU * 100.0 * i as f32 / 1_500.0).sin())
            .collect();
        let raised = raise_rate(&tone, 1_500, 6);
        assert_eq!(raised.len(), tone.len() * 6);
        let peak = raised[raised.len() / 2..]
            .iter()
            .fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((0.9..=1.05).contains(&peak), "peak {peak}");
    }
}
