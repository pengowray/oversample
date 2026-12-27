//! The voice of a part under several settings at once, with few frames: what
//! the app compares to say which settings suit a sound.

use super::part::{VoiceOfPart, VoicePiece, VoicePieceSettings};
use super::summary::percentile;
use super::{summarize_voice, VoiceParams, VoiceRhythm, VoiceSummary};
use crate::measure::worker::Wire;
use crate::measure::{Cut, Edges, Measure, Pace, PieceSound, Pieces, Span};
use std::sync::Arc;

/// Time between the frames of a trial, in seconds: 4 times that of
/// [`VoiceParams`]' default.
const TRIAL_HOP_S: f32 = 0.025;

impl VoiceParams {
    /// These settings with [`TRIAL_HOP_S`] between frames. Limits counted in
    /// frames stay about the same time.
    fn for_trial(&self) -> Self {
        let fewer = (TRIAL_HOP_S / self.hop_s).max(1.0);
        Self {
            hop_s: self.hop_s * fewer,
            voiced_bridge_frames: (self.voiced_bridge_frames as f32 / fewer).round() as usize,
            ..self.clone()
        }
    }
}

/// What one of the settings gives for the part.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VoiceTrial {
    /// Time with a pitch, in seconds.
    pub voiced_s: f32,
    /// Time with F1 to F3, in seconds.
    pub formants_s: f32,
    /// Median pitch of the frames with F1 to F3. A hum in the background also
    /// has a pitch, and can last longer than the voice.
    pub pitch_median_hz: Option<f32>,
    /// See [`VoiceSummary::formant_spacing_hz`].
    pub formant_spacing_hz: Option<f32>,
}

/// The settings are measured one after the other on each piece of sound. The
/// results are in the order of the settings.
pub struct VoiceTrials;

fn of_piece(params: &VoiceParams) -> VoicePieceSettings {
    VoicePieceSettings {
        params: params.for_trial(),
        cycles: false,
    }
}

impl Measure for VoiceTrials {
    const NAME: &'static str = "voice trials";
    const WIRE: Option<Wire<Self>> = Some(Wire::long());
    type Settings = Vec<VoiceParams>;
    type Join = ();
    type Piece = Vec<Arc<VoicePiece>>;
    type Out = Vec<VoiceTrial>;

    fn cut(settings: &Vec<VoiceParams>, rate: u32, total: u64) -> Cut {
        let cuts = settings
            .iter()
            .map(|p| VoiceOfPart::cut(&of_piece(p), rate, total));
        let widest = |a: Cut, b: Cut| Cut {
            len: a.len.max(b.len),
            lead: a.lead.max(b.lead),
            trail: a.trail.max(b.trail),
            edges: Edges::Whole,
        };
        cuts.reduce(widest).unwrap_or(Cut {
            len: u64::from(rate.max(1)),
            lead: 0,
            trail: 0,
            edges: Edges::Whole,
        })
    }

    async fn piece(
        settings: &Vec<VoiceParams>,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<Self::Piece> {
        let mut all = Vec::with_capacity(settings.len());
        for p in settings {
            all.push(Arc::new(
                VoiceOfPart::piece(&of_piece(p), sound, pace).await?,
            ));
        }
        Some(all)
    }

    fn bytes(piece: &Self::Piece) -> usize {
        piece.iter().map(|p| VoiceOfPart::bytes(p)).sum()
    }

    fn join(
        settings: &Vec<VoiceParams>,
        (): &(),
        pieces: &Pieces<'_, Self::Piece>,
    ) -> Vec<VoiceTrial> {
        let one = |(i, p): (usize, &VoiceParams)| {
            let own: Vec<(Span, Arc<VoicePiece>)> = pieces
                .pieces
                .iter()
                .map(|(span, piece)| (*span, piece[i].clone()))
                .collect();
            let part = VoiceOfPart::join(
                &of_piece(p),
                &p.min_pause_s,
                &Pieces {
                    rate: pieces.rate,
                    total: pieces.total,
                    start: pieces.start,
                    end: pieces.end,
                    pieces: &own,
                },
            );
            let track = part.track;
            let voiced = track.frames.iter().filter(|f| f.f0_hz.is_some()).count();
            let mut pitches: Vec<f32> = (track.frames.iter())
                .filter(|f| f.formants.len() >= 3)
                .filter_map(|f| f.f0_hz)
                .collect();
            pitches.sort_by(f32::total_cmp);
            let VoiceSummary {
                formant_spacing_hz,
                frames_with_f1_to_f3,
                ..
            } = summarize_voice(&track, &VoiceRhythm::default());
            VoiceTrial {
                voiced_s: voiced as f32 * track.hop_s,
                formants_s: frames_with_f1_to_f3 as f32 * track.hop_s,
                pitch_median_hz: percentile(&pitches, 50.0),
                formant_spacing_hz,
            }
        };
        settings.iter().enumerate().map(one).collect()
    }
}
