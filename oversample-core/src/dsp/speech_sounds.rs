//! Kinds of speech sound and the place of a vowel, from the readings of a small
//! network (`oversample_ipc::sound_models`): one for every 20 ms.
//!
//! On made speech in a language left out of the fit, the kind is right for 90%
//! of the moments. On people talking, how open a vowel is follows the first
//! formant (rank correlation 0.86), and how far back it is follows the second one
//! less well (0.64, 8 clips). The network gives a kind for any sound: use the
//! readings only where there is speech (`research/small-models/README.md`).

use crate::measure::Span;
use std::sync::Arc;

/// Numbers in a reading: a logit for each kind, openness, how far back.
pub const VALUES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SoundKind {
    Vowel,
    /// s, sh, f, h, z and the like.
    Hiss,
    /// p, t, k, b, d, g.
    Stop,
    /// m, n, ng.
    Nasal,
    /// l, r, w, y.
    Glide,
    Silence,
}

impl SoundKind {
    /// In the order of their logits.
    pub const ALL: [Self; 6] = [
        Self::Vowel,
        Self::Hiss,
        Self::Stop,
        Self::Nasal,
        Self::Glide,
        Self::Silence,
    ];
}

/// The reading of one 20 ms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeechSound {
    pub kind: SoundKind,
    /// How sure the kind is, 0 to 1.
    pub sure: f32,
    /// Where a vowel is: 0 for a closed one (see, too) to 1 for an open one
    /// (father). Means nothing for other kinds.
    pub open: f32,
    /// 0 for a front vowel (see) to 1 for a back one (too).
    pub back: f32,
}

/// The readings of one piece of a sound. `None` where the sound is digital
/// silence.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpeechReadings(pub Vec<Option<SpeechSound>>);

impl SpeechReadings {
    /// From the network's numbers, [`VALUES`] for each reading.
    pub fn new(readings: &[f32]) -> Self {
        Self(readings.chunks_exact(VALUES).map(sound_of).collect())
    }

    pub fn bytes(&self) -> usize {
        self.0.len() * size_of::<Option<SpeechSound>>()
    }
}

fn sound_of(reading: &[f32]) -> Option<SpeechSound> {
    let (logits, place) = reading.split_at(SoundKind::ALL.len());
    if reading.iter().all(|v| *v == 0.0) {
        return None;
    }
    let best = (0..logits.len()).max_by(|a, b| logits[*a].total_cmp(&logits[*b]))?;
    let all: f32 = logits.iter().map(|l| (l - logits[best]).exp()).sum();
    Some(SpeechSound {
        kind: SoundKind::ALL[best],
        sure: 1.0 / all,
        open: (place[0] / 2.0).clamp(0.0, 1.0),
        back: (place[1] / 2.0).clamp(0.0, 1.0),
    })
}

/// The frequency of F1 for the most closed vowel and the most open one, and of F2
/// for the front one and the back one: fitted to the app's own formants in clips
/// of people talking (`speech.py places` in `research/small-models/`). For the
/// "Adult speech" setting.
const F1_HZ: (f32, f32) = (350.0, 825.0);
const F2_HZ: (f32, f32) = (2540.0, 1080.0);

/// (F1, F2) in Hz for a place of a vowel. `scale`: how many times higher the
/// formants of this kind of voice are.
pub fn place_hz(open: f32, back: f32, scale: f32) -> (f32, f32) {
    let between = |(a, b): (f32, f32), t: f32| a * (b / a).powf(t) * scale;
    (between(F1_HZ, open), between(F2_HZ, back))
}

/// How open a vowel with these formants is, and how far back: the opposite of
/// [`place_hz`], 0 to 1.
pub fn place_of(f1: f32, f2: f32, scale: f32) -> (f32, f32) {
    let place =
        |(a, b): (f32, f32), hz: f32| ((hz / scale / a).ln() / (b / a).ln()).clamp(0.0, 1.0);
    (place(F1_HZ, f1), place(F2_HZ, f2))
}

/// A stretch of one kind of sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub kind: SoundKind,
    pub start_s: f64,
    pub end_s: f64,
    /// The mean over the stretch.
    pub sure: f32,
}

/// A reading, and the time of its middle.
pub type Timed = (f64, SpeechSound);

/// The readings in pieces of a sound at `rate`, in time order, where `is_speech`
/// says so of their time.
pub fn timed(
    pieces: &[(Span, Arc<SpeechReadings>)],
    rate: u32,
    per_second: f64,
    is_speech: impl Fn(f64) -> bool,
) -> Vec<Timed> {
    (pieces.iter())
        .flat_map(|(span, r)| {
            let from_s = span.start as f64 / f64::from(rate.max(1));
            (r.0.iter().enumerate())
                .map(move |(i, s)| (from_s + (i as f64 + 0.5) / per_second, s))
                .filter_map(|(t, s)| Some((t, (*s)?)))
        })
        .filter(|(t, _)| is_speech(*t))
        .collect()
}

/// Neighbouring readings of one kind, joined. A single one between two of the
/// same other kind goes with them.
pub fn stretches(readings: &[Timed], per_second: f64) -> Vec<Stretch> {
    let step = 1.0 / per_second;
    let next_to = |a: &Timed, b: &Timed| b.0 - a.0 < 1.5 * step;
    let kind = |i: usize| {
        let own = readings[i].1.kind;
        let (Some(before), Some(after)) = (i.checked_sub(1), readings.get(i + 1)) else {
            return own;
        };
        let before = &readings[before];
        let alone = next_to(before, &readings[i]) && next_to(&readings[i], after);
        // A stop can be this short.
        if alone && own != SoundKind::Stop && before.1.kind == after.1.kind {
            after.1.kind
        } else {
            own
        }
    };
    let mut out: Vec<(Stretch, usize)> = Vec::new();
    for (i, (t, s)) in readings.iter().enumerate() {
        let (kind, start_s, end_s) = (kind(i), t - step / 2.0, t + step / 2.0);
        match out.last_mut() {
            Some((l, n)) if l.kind == kind && start_s - l.end_s < step / 2.0 => {
                l.end_s = end_s;
                l.sure += (s.sure - l.sure) / (*n + 1) as f32;
                *n += 1;
            }
            _ => out.push((
                Stretch {
                    kind,
                    start_s,
                    end_s,
                    sure: s.sure,
                },
                1,
            )),
        }
    }
    out.into_iter().map(|(s, _)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use SoundKind::*;

    fn reading(kind: SoundKind) -> [f32; VALUES] {
        let mut r = [0.0; VALUES];
        r[SoundKind::ALL.iter().position(|k| *k == kind).unwrap()] = 5.0;
        r[6..].copy_from_slice(&[2.4, 1.0]);
        r
    }

    fn all(kinds: &[SoundKind]) -> Vec<Timed> {
        let numbers: Vec<f32> = kinds.iter().flat_map(|k| reading(*k)).collect();
        let span = Span {
            start: 1000,
            end: 2000,
            from: 0,
            to: 0,
        };
        let piece = (span, Arc::new(SpeechReadings::new(&numbers)));
        timed(&[piece], 1000, 50.0, |_| true)
    }

    #[test]
    fn a_place_is_found_again_from_its_formants() {
        for (open, back) in [(0.0, 0.0), (0.3, 0.9), (1.0, 0.7)] {
            for scale in [0.9, 1.5] {
                let (f1, f2) = place_hz(open, back, scale);
                let (o, b) = place_of(f1, f2, scale);
                assert!((o - open).abs() < 1e-4 && (b - back).abs() < 1e-4);
            }
        }
        assert_eq!(place_of(100.0, 5000.0, 1.0), (0.0, 0.0));
    }

    #[test]
    fn a_reading_has_the_likeliest_kind_and_a_place_from_0_to_1() {
        let r = SpeechReadings::new(&[reading(Hiss), [0.0; VALUES]].concat()).0;
        let s = r[0].unwrap();
        assert_eq!((s.kind, s.open, s.back), (Hiss, 1.0, 0.5));
        assert!((s.sure - 0.967).abs() < 0.001);
        assert_eq!(r[1], None);
    }

    #[test]
    fn neighbours_of_one_kind_are_one_stretch() {
        let r = all(&[Hiss, Hiss, Vowel, Vowel, Nasal, Vowel, Stop, Vowel]);
        let got: Vec<_> = (stretches(&r, 50.0).iter())
            .map(|s| {
                (
                    s.kind,
                    (s.start_s * 1000.0).round(),
                    (s.end_s * 1000.0).round(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (Hiss, 1000.0, 1040.0),
                (Vowel, 1040.0, 1120.0),
                (Stop, 1120.0, 1140.0),
                (Vowel, 1140.0, 1160.0)
            ]
        );
    }

    #[test]
    fn a_gap_ends_a_stretch() {
        let mut r = all(&[Vowel; 6]);
        r.drain(2..4);
        assert_eq!(stretches(&r, 50.0).len(), 2);
    }
}
