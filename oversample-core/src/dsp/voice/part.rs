//! The voice of a part of a recording, measured in pieces that are kept
//! (`crate::measure`).
//!
//! The frames lie on one grid from the recording's first sample, and each is
//! compared with the loudest frame within [`REFERENCE_S`] of it, so a moment
//! has the same pitch in every part it is in. The syllables, pauses and
//! summary of a part are worked out from its frames, without the sound:
//! [`super::voice_rhythm`] and [`super::summarize_voice`].

use super::cycles::voiced_pieces;
use super::signal::{decimation_lead, Sound};
use super::speech::{kept_every, reach_s, SpeechMeter, SPEECH, STEP_S, WARM_UP_S};
use super::{
    decimation_factor, Cycle, Reference, Run, Setup, Speech, SpeechModel, VoiceCycles, VoiceFrame,
    VoiceParams, VoiceTrack, Windows, REFERENCE_S, VITERBI_BLOCK, VITERBI_MARGIN,
};
use crate::measure::worker::Wire;
use crate::measure::{Cut, Edges, Measure, Pace, PieceSound, Pieces, Span};
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::sync::Arc;

/// About how long a piece is, seconds. It is a whole number of path blocks.
const PIECE_S: f64 = 6.4;

/// The decimated signal is dropped with [`Run`], so a piece is only this.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoicePiece {
    /// Times from the recording's start.
    frames: Vec<VoiceFrame>,
    cycles: Vec<Cycle>,
    analysis_rate: u32,
    lpc_order: usize,
}

impl VoicePiece {
    /// In time order. Times are seconds from the recording's start.
    pub fn frames(&self) -> &[VoiceFrame] {
        &self.frames
    }

    /// Frames that were measured another way, for a picture: they have no cycles.
    /// Don't join it with other pieces.
    pub fn of_frames(frames: Vec<VoiceFrame>) -> Self {
        Self {
            frames,
            cycles: Vec::new(),
            analysis_rate: 0,
            lpc_order: 0,
        }
    }
}

/// What [`VoiceOfPart`]'s pieces depend on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoicePieceSettings {
    /// `min_pause_s` changes nothing in a piece. Leave it at its default, and
    /// give the shortest pause when joining.
    pub params: VoiceParams,
    /// Measure jitter and shimmer too.
    pub cycles: bool,
}

/// Pitch, formants, and jitter and shimmer. Joined with the shortest pause,
/// in seconds, which is put in the track's settings.
pub struct VoiceOfPart;

/// The result of [`VoiceOfPart`].
pub struct VoicePart {
    /// Frame times are seconds from the part's start.
    pub track: VoiceTrack,
    pub cycles: VoiceCycles,
}

/// The frames centred in samples `span.start..span.end`.
fn frames_in(setup: &Setup, span: &Span, rate: u32) -> (usize, usize) {
    let from = |sample: u64| {
        let t = sample as f64 / f64::from(rate);
        ((t - setup.half_s) / setup.hop_s).ceil().max(0.0) as usize
    };
    (from(span.start), from(span.end).min(setup.n_frames))
}

impl Measure for VoiceOfPart {
    const NAME: &'static str = "voice";
    const WIRE: Option<Wire<Self>> = Some(Wire::long());
    type Settings = VoicePieceSettings;
    type Join = f32;
    type Piece = VoicePiece;
    type Out = VoicePart;

    fn cut(s: &VoicePieceSettings, rate: u32, _total: u64) -> Cut {
        let p = &s.params;
        let rate_f = f64::from(rate.max(1));
        let hop = f64::from(p.hop_s).max(1e-4);
        let block = VITERBI_BLOCK as f64 * hop;
        let blocks = (PIECE_S / block).round().max(1.0);
        let m = decimation_factor(rate.max(1), f64::from(p.formant_ceiling_hz));
        let half = Windows::new(p, rate_f / m as f64).half_s;
        // At a rate where a block is no whole number of samples, a piece can
        // have a frame of the block before or after its own.
        let around = REFERENCE_S + (VITERBI_BLOCK + VITERBI_MARGIN + 2) as f64 * hop + 2.0 * half;
        let around = (around * rate_f).ceil() as u64;
        Cut {
            len: ((blocks * block * rate_f).round() as u64).max(1),
            lead: around + decimation_lead(m) as u64,
            trail: around + 4 * m as u64,
            edges: Edges::Whole,
        }
    }

    async fn piece(
        s: &VoicePieceSettings,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<VoicePiece> {
        let none = VoicePiece {
            frames: Vec::new(),
            cycles: Vec::new(),
            analysis_rate: 0,
            lpc_order: 0,
        };
        let Some(setup) = Setup::new(sound.total as usize, sound.rate, &s.params) else {
            return Some(none);
        };
        let samples = Sound::part(&sound.views[0], sound.span.from, sound.total, sound.rate);
        let (first, last) = frames_in(&setup, &sound.span, sound.rate);
        let Run { frames, signal, .. } = setup
            .run(
                &samples,
                first,
                last.saturating_sub(first),
                Reference::Local,
                pace,
            )
            .await?;
        let mut cycles = Vec::new();
        if let Some(signal) = signal.filter(|_| s.cycles) {
            for piece in voiced_pieces(&frames, setup.hop_s) {
                cycles.extend(setup.cycles(&frames, first, piece, |a, b| signal.slice(a, b)));
                pace.rest().await?;
            }
        }
        Some(VoicePiece {
            frames,
            cycles,
            analysis_rate: setup.fs as u32,
            lpc_order: setup.order,
        })
    }

    fn bytes(p: &VoicePiece) -> usize {
        let formants: usize = p.frames.iter().map(|f| f.formants.capacity()).sum();
        p.frames.capacity() * std::mem::size_of::<VoiceFrame>()
            + p.cycles.capacity() * std::mem::size_of::<Cycle>()
            + formants * std::mem::size_of::<super::Formant>()
    }

    fn join(
        s: &VoicePieceSettings,
        min_pause_s: &f32,
        pieces: &Pieces<'_, VoicePiece>,
    ) -> VoicePart {
        let (start, end) = pieces.secs();
        let inside = |t: f64| (start..end).contains(&t);
        let all = || pieces.pieces.iter().map(|(_, p)| p);
        let mut frames: Vec<VoiceFrame> = all()
            .flat_map(|p| &p.frames)
            .filter(|f| inside(f.time_s))
            .cloned()
            .collect();
        for f in &mut frames {
            f.time_s -= start;
        }
        let first = pieces.pieces.first().map(|(_, p)| p);
        VoicePart {
            track: VoiceTrack {
                frames,
                hop_s: s.params.hop_s,
                analysis_rate: first.map_or(0, |p| p.analysis_rate),
                lpc_order: first.map_or(0, |p| p.lpc_order),
                duration_s: end - start,
                params: VoiceParams {
                    min_pause_s: *min_pause_s,
                    ..s.params.clone()
                },
            },
            cycles: VoiceCycles::of(all().flat_map(|p| &p.cycles).filter(|c| inside(c.time_s))),
        }
    }
}

/// The speech network, as the settings of [`SpeechOfPart`].
#[derive(Clone)]
pub struct SpeechNet(pub Arc<SpeechModel>);

impl std::fmt::Debug for SpeechNet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SpeechNet")
    }
}

impl PartialEq for SpeechNet {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Serialize for SpeechNet {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_bytes(self.0.file())
    }
}

impl<'de> Deserialize<'de> for SpeechNet {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct File;
        impl de::Visitor<'_> for File {
            type Value = SpeechNet;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("the speech network's file")
            }
            fn visit_bytes<E: de::Error>(self, bytes: &[u8]) -> Result<SpeechNet, E> {
                let model = SpeechModel::from_bytes(bytes);
                model
                    .map(|m| SpeechNet(Arc::new(m)))
                    .ok_or_else(|| E::invalid_length(bytes.len(), &self))
            }
        }
        from.deserialize_bytes(File)
    }
}

/// Where a part has speech.
pub struct SpeechOfPart;

/// The network's steps that start in `start..end`.
fn steps_in(start: u64, end: u64, rate: u32) -> (usize, usize) {
    let at = |sample: u64| (sample as f64 / f64::from(rate) / STEP_S - 1e-9).ceil() as usize;
    (at(start), at(end))
}

/// Whether there is speech at most `near_s` from the time `t`, by the `pieces`
/// there are of [`SpeechOfPart`] in a sound at `rate`.
pub fn speech_near(pieces: &[(Span, Arc<Vec<f32>>)], rate: u32, t: f64, near_s: f64) -> bool {
    let from = ((t - near_s).max(0.0) / STEP_S) as usize;
    let to = ((t + near_s).max(0.0) / STEP_S) as usize + 1;
    pieces.iter().any(|(span, results)| {
        let (first, _) = steps_in(span.start, span.end, rate);
        let hi = to.saturating_sub(first).min(results.len());
        let lo = from.saturating_sub(first).min(hi);
        results[lo..hi].iter().any(|r| *r > SPEECH)
    })
}

impl Measure for SpeechOfPart {
    const NAME: &'static str = "speech";
    const WIRE: Option<Wire<Self>> = Some(Wire::long());
    type Settings = SpeechNet;
    type Join = ();
    type Piece = Vec<f32>;
    type Out = Speech;

    fn cut(_: &SpeechNet, rate: u32, _total: u64) -> Cut {
        let samples = |s: f64| (s * f64::from(rate)).ceil() as u64;
        let m = kept_every(rate);
        Cut {
            len: samples(PIECE_S).max(1),
            lead: samples(WARM_UP_S + STEP_S + reach_s(rate)) + decimation_lead(m) as u64,
            trail: samples(STEP_S + reach_s(rate)) + 4 * m as u64,
            edges: Edges::Whole,
        }
    }

    async fn piece(net: &SpeechNet, sound: &PieceSound<'_>, pace: &impl Pace) -> Option<Vec<f32>> {
        let samples = Sound::part(&sound.views[0], sound.span.from, sound.total, sound.rate);
        let (first, last) = steps_in(sound.span.start, sound.span.end, sound.rate);
        let warm = first.min((WARM_UP_S / STEP_S).ceil() as usize);
        let mut meter = SpeechMeter::new(sound.rate, first - warm);
        while meter.step(&net.0, &samples, last) {
            pace.rest().await?;
        }
        let mut results = meter.results();
        results.drain(..warm.min(results.len()));
        Some(results)
    }

    fn bytes(piece: &Vec<f32>) -> usize {
        piece.capacity() * 4
    }

    fn join(_: &SpeechNet, _: &(), pieces: &Pieces<'_, Vec<f32>>) -> Speech {
        let (start, end) = pieces.secs();
        // The step that the part starts in.
        let from = (start / STEP_S + 1e-9) as usize;
        let to = (end / STEP_S - 1e-9).ceil() as usize;
        let mut results = Vec::new();
        for (span, piece) in pieces.pieces {
            let (first, _) = steps_in(span.start, span.end, pieces.rate);
            let lo = from.saturating_sub(first).min(piece.len());
            let hi = to.saturating_sub(first).min(piece.len()).max(lo);
            results.extend_from_slice(&piece[lo..hi]);
        }
        Speech {
            results,
            offset_s: from as f64 * STEP_S - start,
            duration_s: end - start,
        }
    }
}
