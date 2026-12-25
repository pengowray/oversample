//! Measures speech and other vocalizations frame by frame: pitch (F0),
//! harmonics-to-noise ratio, formants, level, spectral centroid and spectral
//! tilt, and a short summary of a whole track.
//!
//! The defaults in [`VoiceParams`] are for adult human speech. Every
//! frequency limit is a parameter, so other mammals and frogs are measured by
//! scaling the limits (see [`VoiceParams::scaled`]).
//!
//! Method:
//! 1. Analysis rate. The samples are low-pass filtered and decimated by the
//!    largest whole factor that keeps the rate at or above
//!    2 x `formant_ceiling_hz`, with [`super::filters::decimate`]. Its
//!    low-pass is -3 dB at 0.45 x the new rate, so at a rate of exactly
//!    2 x the ceiling the top 10% below the ceiling is slightly cut. Pitch,
//!    formants and levels are all measured at this rate. Decimation runs in
//!    fixed blocks of the output with a warm-up before each block, so a
//!    sample of the decimated signal does not depend on which frames were
//!    asked for.
//! 2. Frames. Frame `i` is centred at `half + i * hop_s` seconds, where
//!    `half` is half the longest analysis window. A frame exists only where
//!    every window fits inside the samples.
//! 3. Level: RMS of the analysis-rate signal over `frame_s`, after removing
//!    the window's mean, in dBFS (20 log10 of the RMS). Each frame is
//!    compared with a reference level: the loudest frame of the whole input
//!    in [`analyze_voice`], or `reference_level_db` when it is set, or else
//!    the loudest frame within [`REFERENCE_S`] seconds either side.
//! 4. Pitch candidates (Boersma 1993, as in Praat's "To Pitch (ac)"): a Hann
//!    window of 3 periods of `f0_min_hz`, mean removed; its autocorrelation
//!    divided by the window's own autocorrelation. Local maxima between the
//!    lags of `f0_max_hz` and `f0_min_hz` (widened by [`RANGE_TOLERANCE`])
//!    are refined by windowed-sinc
//!    interpolation. A candidate's strength is its correlation plus a small
//!    bonus per octave upwards ([`OCTAVE_COST`]). The unvoiced candidate's
//!    strength is `voicing_threshold`, plus up to 2 more as the frame falls
//!    below `silence_db` under the reference level.
//! 5. Path: Viterbi across frames with Praat's costs for octave jumps and
//!    for changes between voiced and unvoiced. The path is solved in fixed
//!    blocks of [`VITERBI_BLOCK`] frames, each with [`VITERBI_MARGIN`] frames
//!    either side, so a long recording can be measured in pieces with the
//!    same result. Block `b` has the frames centred from `b` to `b + 1`
//!    times `VITERBI_BLOCK * hop_s` seconds.
//! 6. HNR from the chosen candidate's correlation r: 10 log10(r / (1 - r)).
//!    Then, in this order, a frame on the path becomes unvoiced when:
//!    its pitch is a subharmonic of a pitch above `f0_max_hz`
//!    (`above_range_margin`); its HNR is below `min_voiced_hnr_db`, unless
//!    passing frames within `voiced_bridge_frames` on both sides agree with
//!    its pitch; the sound is dying away (`pitch_tail_drop_db`). At the
//!    ends of a path block the bridging looks at the block's margins.
//! 7. Formants (Praat's "To Formant (burg)"): pre-emphasis from
//!    `pre_emphasis_hz`, a Gaussian window that spans 2 x `frame_s` (so
//!    `frame_s` is its effective length), Burg LPC, roots of the predictor
//!    polynomial. Roots outside the unit circle are reflected inside. A root
//!    is a formant when its frequency is between 50 Hz and the ceiling minus
//!    50 Hz and its bandwidth is below [`MAX_BANDWIDTH_OF_CEILING`] x the
//!    ceiling. The lowest `max_formants` are kept, and the list stops before
//!    the first one wider than `formant_max_bandwidth_hz`. The LPC order is
//!    2 x `max_formants` when the analysis rate is exactly 2 x the ceiling,
//!    and grows in proportion when the rate is higher (see step 1), so the
//!    extra band above the ceiling gets its own poles.
//! 8. Formants are measured only on voiced frames that pass
//!    `min_voiced_hnr_db` themselves, are no more than
//!    `silence_db` below the reference level and whose pitch is no higher
//!    than `formant_f0_limit_hz`, that have at least
//!    `formant_min_harmonics` harmonics (step 9), and not while a sound is
//!    dying away (see `formant_tail_drop_db`; this looks back
//!    [`TAIL_WINDOW_S`] at the levels, which depend only on the samples).
//!    Other frames have none. Nothing is smoothed or carried across gaps.
//! 9. Centroid, tilt and harmonic count, on voiced frames: the power
//!    spectrum of the Gaussian-windowed frame, without pre-emphasis. The
//!    centroid is taken over `f0_min_hz` to the ceiling. Each harmonic's
//!    peak is the strongest bin within a quarter of f0 of it. The tilt is a
//!    straight-line fit of the harmonic peaks' levels (dB) against log2 of
//!    frequency, up to the ceiling, with each harmonic weighted by 1 / its
//!    number so that every octave counts equally. A harmonic counts when its
//!    peak is inside that range (not at either end) and at least
//!    `harmonic_min_db` above the noise per bin, which is the frame's power
//!    times 1 - r (r: the pitch correlation, at most
//!    [`HARMONIC_FLOOR_MAX_R`]) spread evenly over the bins.
//! 10. First harmonic over second (H1-H2), on frames with F1 to F3: the
//!    difference of the first two harmonic peaks of step 9, less what
//!    formants of the measured frequencies and typical bandwidths add. In
//!    synthetic vowels of 85 to 300 Hz it is within 2 dB of the source's, and
//!    without that step it was up to 19 dB off.
//!
//! Limits, from the synthetic vowels in `tests/voice.rs`: LPC pulls each
//! formant towards the nearest harmonic. Up to F0 100 Hz, F1 to F3 are
//! within 6%. Up to F0 300 Hz, F2 and F3 stay within 6% and F1 is within
//! 0.4 x F0. From F0 400 Hz, F1 of /i/ and /u/ (below F0) is off by 35% to
//! 170%, F1 of /a/ by 9% to 20%, and F2 and F3 by up to 40%. That is why
//! frames above `formant_f0_limit_hz` (350 Hz by default) get no formants.
//!
//! The pitch path is solved in blocks, so it can differ from a path solved
//! over the whole recording at once. [`analyze_voice`] uses the same blocks,
//! so it gives the same frames as any split into pieces with
//! [`analyze_voice_range`].

mod cycles;
mod formants;
mod gates;
mod part;
mod pitch;
mod rhythm;
mod signal;
mod spectrum;
mod speech;
mod summary;
mod trials;
mod variation;

use crate::measure::testing::finish;
use crate::measure::{NoPause, Pace};
use gates::{Levels, Picked, PickedFrames};
use pitch::{viterbi, Candidates};
use serde::{Deserialize, Serialize};
use signal::{Ffts, Signal, Sound};
use std::f64::consts::TAU;

pub use cycles::{voice_cycles, Cycle, VoiceCycles, MIN_CYCLES, MIN_CYCLE_MATCH};
pub use part::{
    speech_near, SpeechNet, SpeechOfPart, VoiceOfPart, VoicePart, VoicePiece, VoicePieceSettings,
};
pub use rhythm::{voice_rhythm, PausesBy, VoiceRhythm, MIN_SYLLABLES_FOR_RATE};
pub use speech::{GrowingSpeech, Speech, SpeechModel, SPEECH_MODEL_BYTES};
pub use summary::summarize_voice;
pub use trials::{VoiceTrial, VoiceTrials};
pub use variation::{voice_variation, VoiceVariation, MIN_PITCH_MOVE_ST};

/// Settings for [`analyze_voice`]. Frequencies in Hz, times in seconds.
/// Fields missing from serialized settings take their default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceParams {
    /// Formants are looked for below this frequency. 5500 suits adult
    /// speech in general (Praat's default); 5000 suits adult male voices.
    pub formant_ceiling_hz: f32,
    /// At most this many formants per frame.
    pub max_formants: usize,
    /// Lowest pitch looked for. Also sets the pitch window: 3 periods of it.
    pub f0_min_hz: f32,
    /// Highest pitch looked for.
    pub f0_max_hz: f32,
    /// Effective length of the formant window and length of the level
    /// window. The Gaussian formant window spans twice this.
    pub frame_s: f32,
    /// Time between frames.
    pub hop_s: f32,
    /// Pre-emphasis for formants: +6 dB per octave above this frequency.
    pub pre_emphasis_hz: f32,
    /// A frame is voiced when its best pitch candidate's correlation is
    /// above this, before path costs. Praat's default is 0.45.
    pub voicing_threshold: f32,
    /// Frames more than this many dB below the reference level count as
    /// silence: they lean towards unvoiced and get no formants.
    pub silence_db: f32,
    /// Level that `silence_db` is measured down from, in dBFS. `None`:
    /// [`analyze_voice`] uses the loudest frame of the whole input, and
    /// [`analyze_voice_range`] the loudest frame within [`REFERENCE_S`]
    /// either side. To measure a long input in pieces as [`analyze_voice`]
    /// does, set this to [`voice_reference_level`] of the whole input.
    pub reference_level_db: Option<f32>,
    /// Frames with a pitch above this get no formants. In the synthetic
    /// sweep (`tests/voice.rs`, ceiling 5500 Hz), F2 and F3 were within 6% up
    /// to F0 300 Hz, but from 400 Hz F1 was off by up to 169% and F2 by up
    /// to 40%, because LPC fits the widely spaced harmonics instead of the
    /// formants.
    pub formant_f0_limit_hz: f32,
    /// A frame whose chosen pitch has an HNR below this is unvoiced: no
    /// pitch and no formants. Applied after the pitch path is chosen.
    /// `voicing_threshold` 0.45 alone lets frames through down to about
    /// -1 dB, and noise reaches 0 to 3 dB: with no voice in a file the
    /// silence test passes every frame, and bat recordings read 10% voiced
    /// on average. At 3 dB that fell to 3%, while synthetic vowels kept their
    /// pitch down to 10 dB SNR (at 0 dB SNR they kept 9 to 31% of it).
    pub min_voiced_hnr_db: f32,
    /// The formant list stops before the first formant wider than this
    /// (-3 dB bandwidth). In noisy synthetic vowels (pitch 80 to 300 Hz), F2
    /// and F3 under 300 Hz wide were within 10% of the truth in 91 to 100%
    /// of frames and F1 under 150 Hz wide in 82 to 94%, but formants 400 to
    /// 600 Hz wide in 21 to 51%. Stopping the list keeps the later formants'
    /// numbers right.
    pub formant_max_bandwidth_hz: f32,
    /// Echo tails: a frame gets no formants when it is more than this many dB
    /// below the loudest frame of the previous [`TAIL_WINDOW_S`] and has risen
    /// less than `formant_tail_rise_db` above the quietest frame since that
    /// loudest one, that is, while the sound is still dying away.
    pub formant_tail_drop_db: f32,
    /// See `formant_tail_drop_db`.
    pub formant_tail_rise_db: f32,
    /// A frame that fails `min_voiced_hnr_db` stays voiced when, within this
    /// many frames on each side, the pitch path reaches a frame that passes,
    /// through voiced frames only, and both of those frames' pitch is within
    /// 10% of its own. Without it the limit splits voiced stretches: on
    /// synthetic vowels 2.7 stretches per clip against 1.4 with no limit; at
    /// 16 frames 1.3, with bat recordings voiced 3.3% of the time against
    /// 2.7%. 0 turns it off, and [`VITERBI_MARGIN`] is the most.
    pub voiced_bridge_frames: usize,
    /// Echo tails: a frame is unvoiced when it is more than this many dB
    /// below the loudest frame of the previous [`TAIL_WINDOW_S`] and has risen
    /// less than `pitch_tail_rise_db` above the quietest frame since that
    /// loudest one. Real speech dies away at the ends of words too, so this is
    /// looser than `formant_tail_drop_db`. At 15 dB, in synthetic vowels in
    /// measured places, 28% of the frames after the voice stopped were still
    /// voiced (58% without the rule), the voice lost 46 of 45,000 frames,
    /// and four talking clips lost 2% of their voiced frames; at 10 dB, 19%
    /// and 410 frames, and the clips 7%.
    pub pitch_tail_drop_db: f32,
    /// See `pitch_tail_drop_db`.
    pub pitch_tail_rise_db: f32,
    /// A frame is unvoiced when its pitch is a subharmonic of a pitch above
    /// `f0_max_hz`: the correlation at half or a third of its period, where
    /// that is a frequency above `f0_max_hz`, is within this much of the
    /// correlation at the period itself. A steady 1 kHz tone otherwise reads
    /// 500 Hz. At 0.02 it halved the voiced frames of bat recordings (3.3% to
    /// 1.4%) and cost synthetic vowels 0.9% of their voiced frames, mostly at
    /// 0 dB SNR. At 0 a pure tone still read at half its frequency in 40% of
    /// frames. Negative turns the check off.
    pub above_range_margin: f32,
    /// The subharmonic check of `above_range_margin` looks at the pitch
    /// times 2, 3, and so on up to this many times. At 3 a steady 1 kHz tone
    /// still read 250 Hz (a quarter); at 4 bat recordings lost 2,195 more
    /// voiced frames (13% of what was left) and synthetic vowels 519 (0.3%),
    /// mostly at 0 dB SNR.
    pub above_range_multiples: usize,
    /// A harmonic counts (see [`VoiceFrame::harmonics`]) when its peak stands
    /// at least this many dB above the noise per bin, which is taken from the
    /// frame's HNR.
    pub harmonic_min_db: f32,
    /// Frames with fewer harmonics than this get no formants. A formant is a
    /// resonance that shapes several harmonics; a pure tone or a pair of
    /// harmonics has none, though LPC still puts poles on them. At 3 (with
    /// `harmonic_min_db` 10), tones of one or two harmonics in noise lost
    /// 99.6% of their formant marks, and synthetic vowels lost 936 right and
    /// 1,273 wrong F1 to F3 marks of 258,577 and 43,982. Counting at 15 dB
    /// cleared the tones completely but cost the vowels more right marks
    /// (6,631) than wrong (4,583).
    pub formant_min_harmonics: usize,
    /// The shortest pause, in seconds: of quiet, or of no speech. Voiceless
    /// consonants and the closure of a "t" or "k" are mostly under 0.2 s.
    pub min_pause_s: f32,
}

impl Default for VoiceParams {
    fn default() -> Self {
        Self {
            formant_ceiling_hz: 5500.0,
            max_formants: 5,
            f0_min_hz: 60.0,
            f0_max_hz: 600.0,
            frame_s: 0.025,
            hop_s: 0.00625,
            pre_emphasis_hz: 50.0,
            voicing_threshold: 0.45,
            silence_db: 30.0,
            reference_level_db: None,
            formant_f0_limit_hz: 350.0,
            min_voiced_hnr_db: 3.0,
            formant_max_bandwidth_hz: 500.0,
            formant_tail_drop_db: 10.0,
            formant_tail_rise_db: 3.0,
            voiced_bridge_frames: 16,
            pitch_tail_drop_db: 15.0,
            pitch_tail_rise_db: 3.0,
            above_range_margin: 0.02,
            above_range_multiples: 4,
            harmonic_min_db: 10.0,
            formant_min_harmonics: 3,
            min_pause_s: 0.3,
        }
    }
}

impl VoiceParams {
    /// These settings with every frequency multiplied by `factor`, for an
    /// animal whose vocal tract is `1 / factor` the length of this one's.
    /// The window lengths are divided by `factor` but kept to at least 5 ms
    /// (frame) and 1.25 ms (hop).
    pub fn scaled(&self, factor: f32) -> Self {
        Self {
            formant_ceiling_hz: self.formant_ceiling_hz * factor,
            f0_min_hz: self.f0_min_hz * factor,
            f0_max_hz: self.f0_max_hz * factor,
            pre_emphasis_hz: self.pre_emphasis_hz * factor,
            formant_f0_limit_hz: self.formant_f0_limit_hz * factor,
            formant_max_bandwidth_hz: self.formant_max_bandwidth_hz * factor,
            frame_s: (self.frame_s / factor).max(0.005),
            hop_s: (self.hop_s / factor).max(0.00125),
            ..self.clone()
        }
    }
}

/// One formant: centre frequency and -3 dB bandwidth.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Formant {
    pub freq_hz: f32,
    pub bandwidth_hz: f32,
}

/// Measurements for one frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VoiceFrame {
    /// Frame centre, seconds from the start of the samples given.
    pub time_s: f64,
    /// RMS of the analysis-rate signal (below about the formant ceiling)
    /// over `frame_s`, mean removed, in dBFS. [`LEVEL_FLOOR_DB`] for digital
    /// silence.
    pub level_db: f32,
    /// Pitch. `None` when unvoiced.
    pub f0_hz: Option<f32>,
    /// Correlation of the chosen pitch candidate, or of the best candidate
    /// when the frame is unvoiced. 0 to 1.
    pub voicing: f32,
    /// Harmonics-to-noise ratio. Voiced frames only.
    pub hnr_db: Option<f32>,
    /// Ascending. Empty when the frame gives no trustworthy formants:
    /// unvoiced, quiet, pitch above `formant_f0_limit_hz`, dying away, or no
    /// root passed the limits.
    pub formants: Vec<Formant>,
    /// Spectral centroid from `f0_min_hz` to the ceiling. Voiced frames only.
    pub centroid_hz: Option<f32>,
    /// Slope of the harmonic peaks' levels, dB per octave. Voiced frames with
    /// at least 3 harmonics below the ceiling only.
    pub tilt_db_per_octave: Option<f32>,
    /// Harmonics of the pitch below the ceiling whose peak stands at least
    /// `harmonic_min_db` above the noise per bin (from the HNR). Voiced
    /// frames only.
    pub harmonics: Option<u32>,
    /// Level of the first harmonic over the second, in dB, without what the
    /// formants F1 to F3 add to each. High in a breathy voice, low in a creaky one.
    /// Only on frames with F1 to F3 and with F1 well above the second
    /// harmonic.
    pub h1_h2_db: Option<f32>,
}

/// Result of [`analyze_voice`] or [`analyze_voice_range`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceTrack {
    pub frames: Vec<VoiceFrame>,
    pub hop_s: f32,
    /// Rate the measurements were made at, rounded down to whole Hz.
    pub analysis_rate: u32,
    /// LPC order used for formants.
    pub lpc_order: usize,
    /// Length of the samples given.
    pub duration_s: f64,
    /// The settings used. When [`analyze_voice`] measured the reference
    /// level itself, `reference_level_db` holds it.
    pub params: VoiceParams,
}

/// Summary of a [`VoiceTrack`]. Values that need voiced frames are `None`
/// when there are none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceSummary {
    pub duration_s: f64,
    /// Share of frames that are voiced. `None` when there are no frames.
    pub voiced_fraction: Option<f32>,
    pub f0_median_hz: Option<f32>,
    pub f0_p5_hz: Option<f32>,
    pub f0_p95_hz: Option<f32>,
    pub hnr_median_db: Option<f32>,
    /// F1 to F4: median frequency and median bandwidth over the frames that
    /// have that formant.
    pub formant_medians: [Option<Formant>; 4],
    /// Least-squares fit of F_i = spacing x (2i - 1) / 2 to the median
    /// formants. Needs at least 2 of them.
    pub formant_spacing_hz: Option<f32>,
    /// Length of a uniform tube, closed at one end, with that spacing:
    /// 35000 / (2 x spacing), with the speed of sound 350 m/s.
    pub vocal_tract_cm: Option<f32>,
    /// Median of the voiced frames' centroids.
    pub centroid_hz: Option<f32>,
    /// Median of the voiced frames' tilts.
    pub tilt_db_per_octave: Option<f32>,
    /// Median of the frames' [`VoiceFrame::h1_h2_db`]. `None` when under
    /// [`MIN_H1_H2_S`] of sound has one.
    pub h1_h2_db: Option<f32>,
    pub variation: VoiceVariation,
    /// Runs of consecutive voiced frames.
    pub voiced_stretches: usize,
    /// `voiced_stretches` per second of `duration_s`.
    pub voiced_stretches_per_s: Option<f32>,
    /// Syllables counted from the level's peaks (see [`voice_rhythm`]).
    pub syllables: usize,
    /// Syllables per second, pauses included, over the time of
    /// [`VoiceRhythm::span_s`]. `None` below [`MIN_SYLLABLES_FOR_RATE`] syllables.
    pub syllables_per_s: Option<f32>,
    /// Average syllable length, pauses left out. `None` below
    /// [`MIN_SYLLABLES_FOR_RATE`] syllables.
    pub syllable_len_s: Option<f32>,
    /// Gaps of at least `min_pause_s` (see [`PausesBy`]).
    pub pauses: usize,
    /// Share of [`VoiceRhythm::span_s`] that is in pauses. `None` with no
    /// voiced sound.
    pub paused_share: Option<f32>,
    /// Median length of the pauses.
    pub pause_median_s: Option<f32>,
    /// Frames with at least three formants (F1 to F3), from which
    /// `formant_spacing_hz` and `vocal_tract_cm` mostly come.
    pub frames_with_f1_to_f3: usize,
    /// `frames_with_f1_to_f3` over all frames. `None` when there are none.
    pub share_with_f1_to_f3: Option<f32>,
}

/// Level given to frames of digital silence.
pub const LEVEL_FLOOR_DB: f32 = -150.0;

/// With less sound than this that has a [`VoiceFrame::h1_h2_db`], in seconds,
/// the summary has none.
pub const MIN_H1_H2_S: f64 = 0.1;
/// When no reference level is given to [`analyze_voice_range`], each frame's
/// level is compared with the loudest frame within this many seconds either
/// side. After a pause longer than this, a quiet sound becomes its own
/// reference: a hum 40 dB below a vowel gets pitch and formants when it is
/// further than this from it. [`analyze_voice`] does not use this.
pub const REFERENCE_S: f64 = 3.0;
/// Formant roots wider than this fraction of the ceiling are not formants
/// (825 Hz at the default 5500 Hz). Wide poles model the slope of the
/// spectrum rather than a resonance, and counting them puts later formants
/// in the wrong place in the list. Speech formant bandwidths are mostly 40
/// to 300 Hz, but LPC overestimates them when the pitch is high: in the
/// synthetic F0 sweep (tests/voice.rs) a limit of 0.1 dropped F3 of /u/ at
/// F0 300 Hz, so F4 was listed as F3. 0.15 and 0.2 gave the same results
/// up to F0 300 Hz; with no limit, F2 and F3 were often wide poles.
pub const MAX_BANDWIDTH_OF_CEILING: f32 = 0.15;
/// How far back `formant_tail_drop_db` looks for the loudest frame, in
/// seconds. In the synthetic echoes (measured places, 16 kHz), frames from
/// 60 ms after the voice stopped were 15 dB below the loudest frame of the
/// previous 0.5 s (median), and voice frames 1.6 dB.
pub const TAIL_WINDOW_S: f64 = 0.5;
/// The highest correlation [`VoiceFrame::harmonics`] takes the noise from:
/// an HNR of 30 dB. Above it a tone 40 dB over the noise counted dozens of
/// harmonics, because the correlation was a little too high.
pub const HARMONIC_FLOOR_MAX_R: f64 = 0.999;
/// Pitch window length in periods of `f0_min_hz`.
const PITCH_PERIODS: f64 = 3.0;
/// Pitch candidates up to this fraction outside `f0_min_hz..f0_max_hz` are
/// kept. Without it, a pitch exactly at a limit can be refined to just
/// outside and dropped, and its octave below then wins (seen with /i/ at
/// F0 600 Hz and `f0_max_hz` 600).
pub const RANGE_TOLERANCE: f64 = 0.01;
/// Praat's "octave cost": strength bonus per octave of candidate frequency
/// above `f0_min_hz`, so a pitch is preferred over its subharmonics.
pub const OCTAVE_COST: f64 = 0.01;
/// Praat's "octave-jump cost" per octave between consecutive voiced frames.
pub const OCTAVE_JUMP_COST: f64 = 0.35;
/// Praat's "voiced / unvoiced cost" for a change between them.
pub const VOICED_UNVOICED_COST: f64 = 0.14;
/// Frames per block of the pitch path.
pub const VITERBI_BLOCK: usize = 256;
/// Frames either side of a block that the path also sees.
pub const VITERBI_MARGIN: usize = 64;
/// Half-width, in lags, of the windowed sinc used to refine pitch peaks.
const SINC_DEPTH: isize = 24;

/// Number of frames [`analyze_voice`] gives for `n_samples` samples.
pub fn voice_frame_count(n_samples: usize, sample_rate: u32, params: &VoiceParams) -> usize {
    Setup::new(n_samples, sample_rate, params).map_or(0, |s| s.n_frames)
}

/// Measures the whole of `samples`. When `params.reference_level_db` is
/// `None`, frames are compared with the loudest frame of the whole input
/// ([`voice_reference_level`]), and the track's params hold that level.
pub fn analyze_voice(samples: &[f32], sample_rate: u32, params: &VoiceParams) -> VoiceTrack {
    let reference = match params.reference_level_db {
        Some(level) => Reference::Fixed(level),
        None => Reference::WholeInput,
    };
    analyze(samples, sample_rate, params, 0, usize::MAX, reference)
}

/// The frames of [`analyze_voice`], with pauses. `None` when `pace` ends it.
pub async fn voice_frames_in_turns(
    samples: &[f32],
    sample_rate: u32,
    params: &VoiceParams,
    pace: &impl Pace,
) -> Option<Vec<VoiceFrame>> {
    let Some(setup) = Setup::new(samples.len(), sample_rate, params) else {
        return Some(Vec::new());
    };
    let reference = match params.reference_level_db {
        Some(level) => Reference::Fixed(level),
        None => Reference::WholeInput,
    };
    let sound = Sound::whole(samples, sample_rate);
    let run = setup.run(&sound, 0, usize::MAX, reference, pace).await?;
    Some(run.frames)
}

/// Level of the loudest frame of `samples`, measured as
/// [`VoiceFrame::level_db`]. `None` when there are no frames.
pub fn voice_reference_level(
    samples: &[f32],
    sample_rate: u32,
    params: &VoiceParams,
) -> Option<f32> {
    voice_reference_level_range(samples, sample_rate, params, 0, usize::MAX)
}

/// Level of the loudest of frames `first_frame .. first_frame + frame_count`,
/// as [`voice_reference_level`] measures it. `samples` is the whole input.
/// For a long input, call this for each piece and take the largest result:
/// that equals [`voice_reference_level`] of the whole input. `None` when the
/// range has no frames.
pub fn voice_reference_level_range(
    samples: &[f32],
    sample_rate: u32,
    params: &VoiceParams,
    first_frame: usize,
    frame_count: usize,
) -> Option<f32> {
    let setup = Setup::new(samples.len(), sample_rate, params)?;
    let first = first_frame.min(setup.n_frames);
    let last = first.saturating_add(frame_count).min(setup.n_frames);
    (first < last).then(|| {
        let sound = Sound::whole(samples, sample_rate);
        let sig = finish(setup.signal(&sound, first, last, setup.level_len, &NoPause))
            .expect("nothing stops it");
        (first..last)
            .map(|i| setup.level(&sig, i))
            .fold(LEVEL_FLOOR_DB, f32::max)
    })
}

/// Measures frames `first_frame .. first_frame + frame_count` of `samples`
/// (clamped to [`voice_frame_count`]). `samples` is the whole recording;
/// only the stretch these frames need, plus context, is read. The frames are
/// identical to the same frames from [`analyze_voice`], so a long recording
/// can be measured in pieces.
///
/// To get the same frames as [`analyze_voice`] with
/// `reference_level_db: None`, set `reference_level_db` to
/// [`voice_reference_level`] of the whole input (or the largest
/// [`voice_reference_level_range`] over the pieces). When it is `None`, each
/// frame is compared with the loudest frame within [`REFERENCE_S`] either
/// side instead.
///
/// Each call measures whole path blocks of [`VITERBI_BLOCK`] frames and
/// their margins. Pieces that start on a multiple of [`VITERBI_BLOCK`] and
/// are a multiple of it long measure each frame's pitch candidates about
/// once; other pieces repeat work.
pub fn analyze_voice_range(
    samples: &[f32],
    sample_rate: u32,
    params: &VoiceParams,
    first_frame: usize,
    frame_count: usize,
) -> VoiceTrack {
    let reference = match params.reference_level_db {
        Some(level) => Reference::Fixed(level),
        None => Reference::Local,
    };
    analyze(
        samples,
        sample_rate,
        params,
        first_frame,
        frame_count,
        reference,
    )
}

/// What each frame's level is compared with.
#[derive(Clone, Copy)]
enum Reference {
    /// The loudest frame within [`REFERENCE_S`] either side.
    Local,
    /// A level given by the caller.
    Fixed(f32),
    /// The loudest frame of the whole input; only for a call that measures
    /// every frame.
    WholeInput,
}

fn analyze(
    samples: &[f32],
    sample_rate: u32,
    params: &VoiceParams,
    first_frame: usize,
    frame_count: usize,
    reference: Reference,
) -> VoiceTrack {
    let duration_s = if sample_rate > 0 {
        samples.len() as f64 / sample_rate as f64
    } else {
        0.0
    };
    let Some(setup) = Setup::new(samples.len(), sample_rate, params) else {
        return VoiceTrack {
            frames: Vec::new(),
            hop_s: params.hop_s,
            analysis_rate: 0,
            lpc_order: 0,
            duration_s,
            params: params.clone(),
        };
    };
    let sound = Sound::whole(samples, sample_rate);
    let run = setup.run(&sound, first_frame, frame_count, reference, &NoPause);
    let Run {
        frames, measured, ..
    } = finish(run).expect("nothing stops it");
    let mut params = params.clone();
    if matches!(reference, Reference::WholeInput) {
        params.reference_level_db = measured;
    }
    VoiceTrack {
        frames,
        hop_s: params.hop_s,
        analysis_rate: setup.fs as u32,
        lpc_order: setup.order,
        duration_s,
        params,
    }
}

/// Largest whole factor that keeps the rate at or above 2 x `ceiling`.
/// `decimate` rounds the rate over its target to find its factor, so step
/// down until that rounding gives the factor back.
fn decimation_factor(sample_rate: u32, ceiling: f64) -> usize {
    let sr = f64::from(sample_rate);
    let mut m = ((sr / (2.0 * ceiling)).floor() as usize).max(1);
    while m > 1 && (sr / (sample_rate / m as u32) as f64).round() as usize != m {
        m -= 1;
    }
    m
}

/// Lengths of the analysis windows, in samples at the analysis rate.
struct Windows {
    gauss_len: usize,
    level_len: usize,
    pitch_len: usize,
    /// Half the longest one, in seconds, and one sample more.
    half_s: f64,
}

impl Windows {
    fn new(p: &VoiceParams, fs: f64) -> Self {
        let gauss_len = (2.0 * p.frame_s as f64 * fs).round() as usize;
        let level_len = ((p.frame_s as f64 * fs).round() as usize).max(1);
        let pitch_len = (PITCH_PERIODS / p.f0_min_hz as f64 * fs).round() as usize;
        let longest = gauss_len.max(pitch_len).max(level_len);
        Self {
            gauss_len,
            level_len,
            pitch_len,
            half_s: (longest as f64 / 2.0 + 1.0) / fs,
        }
    }
}

/// What [`Setup::run`] gives.
#[derive(Default)]
struct Run {
    frames: Vec<VoiceFrame>,
    /// The reference level when it was the whole input's.
    measured: Option<f32>,
    /// The decimated signal round the frames.
    signal: Option<Signal>,
}

/// Everything fixed for one call: rates, window shapes, frame grid.
struct Setup {
    params: VoiceParams,
    /// Decimation factor.
    m: usize,
    /// Analysis rate.
    fs: f64,
    /// Length of the decimated signal.
    n_dec: usize,
    n_frames: usize,
    half_s: f64,
    hop_s: f64,
    /// Whole hops before the first frame. See [`Setup::block_of`].
    hops_before: usize,
    order: usize,
    top_hz: f64,
    max_bw_hz: f64,
    pre_alpha: f64,
    gauss: Vec<f64>,
    level_len: usize,
    hann: Vec<f64>,
    /// Hann window's autocorrelation, divided by its value at lag 0.
    window_ac: Vec<f64>,
    lag_lo: usize,
    lag_hi: usize,
    pitch_fft_len: usize,
    spec_fft_len: usize,
}

impl Setup {
    fn new(n_samples: usize, sample_rate: u32, p: &VoiceParams) -> Option<Self> {
        let finite_pos = |x: f32| x.is_finite() && x > 0.0;
        if sample_rate == 0
            || !finite_pos(p.formant_ceiling_hz)
            || !finite_pos(p.f0_min_hz)
            || !finite_pos(p.f0_max_hz)
            || p.f0_max_hz <= p.f0_min_hz
            || !finite_pos(p.frame_s)
            || !finite_pos(p.hop_s)
            || !p.pre_emphasis_hz.is_finite()
            || !p.voicing_threshold.is_finite()
            || !p.silence_db.is_finite()
            || !p.formant_f0_limit_hz.is_finite()
            || !p.min_voiced_hnr_db.is_finite()
            || !finite_pos(p.formant_max_bandwidth_hz)
            || !p.formant_tail_drop_db.is_finite()
            || !p.formant_tail_rise_db.is_finite()
            || !p.pitch_tail_drop_db.is_finite()
            || !p.pitch_tail_rise_db.is_finite()
            || !p.above_range_margin.is_finite()
            || !p.harmonic_min_db.is_finite()
            || p.reference_level_db.is_some_and(|r| !r.is_finite())
            || p.max_formants == 0
        {
            return None;
        }
        let sr = sample_rate as f64;
        let ceiling = p.formant_ceiling_hz as f64;

        let m = decimation_factor(sample_rate, ceiling);
        let fs = sr / m as f64;
        let nyquist = fs / 2.0;
        let top_hz = ceiling.min(nyquist);
        let order = 2 * ((p.max_formants as f64 * nyquist / ceiling).round() as usize).max(1);

        let Windows {
            gauss_len,
            level_len,
            pitch_len,
            half_s,
        } = Windows::new(p, fs);
        let lag_lo =
            ((fs / (p.f0_max_hz as f64 * (1.0 + RANGE_TOLERANCE))).floor() as usize).max(2);
        let lag_hi = (fs / (p.f0_min_hz as f64 / (1.0 + RANGE_TOLERANCE))).ceil() as usize;
        if gauss_len < order + 2 || pitch_len < lag_hi + 2 || lag_lo >= lag_hi {
            return None;
        }

        let hop_s = p.hop_s as f64;
        let duration = n_samples as f64 / sr;
        let n_frames = if duration >= 2.0 * half_s {
            ((duration - 2.0 * half_s) / hop_s + 1e-9).floor() as usize + 1
        } else {
            0
        };

        // Praat's Gaussian window: exp(-48 (i - mid)^2 / (n + 1)^2), lifted
        // so it ends at 0.
        let edge = (-12.0f64).exp();
        let gauss: Vec<f64> = (1..=gauss_len)
            .map(|i| {
                let mid = 0.5 * (gauss_len as f64 + 1.0);
                let d = (i as f64 - mid) / (gauss_len as f64 + 1.0);
                ((-48.0 * d * d).exp() - edge) / (1.0 - edge)
            })
            .collect();
        let hann: Vec<f64> = (0..pitch_len)
            .map(|i| 0.5 - 0.5 * (TAU * (i as f64 + 0.5) / pitch_len as f64).cos())
            .collect();

        let pitch_fft_len = (pitch_len + lag_hi + SINC_DEPTH as usize + 2).next_power_of_two();
        let spec_fft_len = gauss_len.next_power_of_two() * 2;

        let mut setup = Self {
            params: p.clone(),
            m,
            fs,
            n_dec: n_samples.div_ceil(m),
            n_frames,
            half_s,
            hop_s,
            hops_before: (half_s / hop_s).floor() as usize,
            order,
            top_hz,
            max_bw_hz: MAX_BANDWIDTH_OF_CEILING as f64 * ceiling,
            pre_alpha: (-TAU * p.pre_emphasis_hz.max(0.0) as f64 / fs).exp(),
            gauss,
            level_len,
            hann,
            window_ac: Vec::new(),
            lag_lo,
            lag_hi,
            pitch_fft_len,
            spec_fft_len,
        };
        let mut ffts = Ffts::new(&setup);
        let mut ac = ffts.autocorrelation(&setup.hann);
        let r0 = ac[0];
        ac.iter_mut().for_each(|v| *v /= r0);
        setup.window_ac = ac;
        Some(setup)
    }

    fn time(&self, frame: usize) -> f64 {
        self.half_s + frame as f64 * self.hop_s
    }

    /// First decimated index of a window of `len` centred on `frame`.
    fn window_start(&self, frame: usize, len: usize) -> isize {
        (self.time(frame) * self.fs - (len as f64 - 1.0) / 2.0).round() as isize
    }

    /// The path block that `frame` is in.
    fn block_of(&self, frame: usize) -> usize {
        (frame + self.hops_before) / VITERBI_BLOCK
    }

    /// The frames of path block `block`, with `margin` more either side.
    fn block(&self, block: usize, margin: usize) -> (usize, usize) {
        let lo = (block * VITERBI_BLOCK).saturating_sub(self.hops_before + margin);
        let hi = ((block + 1) * VITERBI_BLOCK + margin).saturating_sub(self.hops_before);
        (lo, hi.min(self.n_frames))
    }

    /// Decimated signal covering windows of `len` centred on frames
    /// `lo..hi`.
    async fn signal(
        &self,
        sound: &Sound<'_>,
        lo: usize,
        hi: usize,
        len: usize,
        pace: &impl Pace,
    ) -> Option<Signal> {
        let d0 = (self.window_start(lo, len) - 2).max(0) as usize;
        let d1 =
            ((self.window_start(hi - 1, len) + len as isize + 2).max(0) as usize).min(self.n_dec);
        Some(Signal {
            start: d0,
            data: sound
                .decimated_in_turns(self.m, d0, d1.max(d0), pace)
                .await?,
            n_dec: self.n_dec,
        })
    }

    /// Frames of `reference` before and after a frame that its level is
    /// compared with.
    fn reference_frames(&self, reference: Reference) -> usize {
        match reference {
            Reference::Local => (REFERENCE_S / self.hop_s).ceil() as usize,
            _ => 0,
        }
    }

    /// Measures frames `first_frame .. first_frame + frame_count`. `None`
    /// when `pace` stopped it.
    async fn run(
        &self,
        sound: &Sound<'_>,
        first_frame: usize,
        frame_count: usize,
        reference: Reference,
        pace: &impl Pace,
    ) -> Option<Run> {
        let n = self.n_frames;
        let first = first_frame.min(n);
        let last = first.saturating_add(frame_count).min(n);
        if first >= last {
            return Some(Run::default());
        }

        // The path blocks that cover the range, and the frames whose pitch
        // candidates they need.
        let (b0, b1) = (self.block_of(first), self.block_of(last - 1));
        let cand_lo = self.block(b0, VITERBI_MARGIN).0;
        let cand_hi = self.block(b1, VITERBI_MARGIN).1;
        // Frames whose level is needed: those, plus the reference stretch,
        // plus the tail window before the first frame.
        let ref_frames = self.reference_frames(reference);
        let (lev_lo, lev_hi) = match reference {
            Reference::WholeInput => (0, n),
            _ => (
                cand_lo.saturating_sub(ref_frames.max(self.tail_frames())),
                (cand_hi + ref_frames).min(n),
            ),
        };

        let longest = self.gauss.len().max(self.hann.len()).max(self.level_len);
        let sig = self.signal(sound, lev_lo, lev_hi, longest, pace).await?;

        let levels = Levels::new(
            lev_lo,
            (lev_lo..lev_hi).map(|i| self.level(&sig, i)).collect(),
            reference,
            ref_frames,
        );
        pace.rest().await?;

        let mut ffts = Ffts::new(self);
        let mut cands: Vec<Candidates> = Vec::with_capacity(cand_hi - cand_lo);
        for i in cand_lo..cand_hi {
            let (level, reference) = (levels.at(i), levels.reference_at(i));
            cands.push(self.pitch_candidates(&sig, i, level, reference, &mut ffts));
            pace.rest().await?;
        }

        let bridge = self.params.voiced_bridge_frames.min(VITERBI_MARGIN);
        let mut frames = Vec::with_capacity(last - first);
        for b in b0..=b1 {
            let (s, e) = self.block(b, VITERBI_MARGIN);
            let path = viterbi(&cands[s - cand_lo..e - cand_lo], self.hop_s);
            let picked = PickedFrames::new(
                s,
                (s..e)
                    .map(|i| {
                        let chosen = &cands[i - cand_lo].list[path[i - s]];
                        Picked::new(chosen, self.params.min_voiced_hnr_db)
                    })
                    .collect(),
                bridge,
            );
            let (lo, hi) = self.block(b, 0);
            for i in lo.max(first)..hi.min(last) {
                let best_r = cands[i - cand_lo].best_r;
                frames.push(self.frame(i, &sig, &levels, &picked, best_r, &mut ffts));
                pace.rest().await?;
            }
        }
        Some(Run {
            frames,
            measured: matches!(reference, Reference::WholeInput).then_some(levels.whole),
            signal: Some(sig),
        })
    }

    /// Frame `i` with everything that is measured of it. `best_r`: the
    /// correlation of its best pitch candidate.
    fn frame(
        &self,
        i: usize,
        sig: &Signal,
        levels: &Levels,
        picked: &PickedFrames,
        best_r: f64,
        ffts: &mut Ffts,
    ) -> VoiceFrame {
        let chosen = picked.at(i);
        let voiced = self.voiced(picked, levels, i);
        let mut frame = VoiceFrame {
            time_s: self.time(i),
            level_db: levels.at(i),
            f0_hz: voiced.then_some(chosen.freq as f32),
            voicing: if voiced { chosen.r } else { best_r }.clamp(0.0, 1.0) as f32,
            hnr_db: voiced.then_some(chosen.hnr),
            formants: Vec::new(),
            centroid_hz: None,
            tilt_db_per_octave: None,
            harmonics: None,
            h1_h2_db: None,
        };
        if voiced {
            let shape = self.spectrum_shape(sig, i, chosen.freq, chosen.r, ffts);
            frame.centroid_hz = shape.centroid;
            frame.tilt_db_per_octave = shape.tilt;
            frame.harmonics = Some(shape.harmonics);
            if self.formants_allowed(chosen, shape.harmonics, levels, i) {
                frame.formants = self.formants(sig, i);
                frame.h1_h2_db = shape
                    .h1_h2
                    .and_then(|d| self.source_h1_h2(d, chosen.freq, &frame.formants));
            }
        }
        frame
    }

    fn level(&self, sig: &Signal, frame: usize) -> f32 {
        let start = self.window_start(frame, self.level_len);
        let len = self.level_len as f64;
        let mean = (0..self.level_len as isize)
            .map(|k| sig.at(start + k))
            .sum::<f64>()
            / len;
        let power = (0..self.level_len as isize)
            .map(|k| {
                let d = sig.at(start + k) - mean;
                d * d
            })
            .sum::<f64>()
            / len;
        if power > 0.0 {
            ((10.0 * power.log10()) as f32).max(LEVEL_FLOOR_DB)
        } else {
            LEVEL_FLOOR_DB
        }
    }
}
