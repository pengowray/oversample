//! What a voice does, for the plants of people in the Garden: the pitch, the formants,
//! the kind of speech sound and the syllables, joined on one grid of 20 ms.
//!
//! All of it is measured elsewhere: pitch and formants by [`super::voice`], the speech
//! sounds by a small network ([`super::speech_sounds`]).

use super::speech_sounds::{place_of, SoundKind, Timed};
use super::voice::{voice_rhythm, VoiceFrame, VoiceParams, VoiceTrack};

/// Readings a second.
pub const PER_SECOND: usize = 50;
/// Numbers for each reading: the level (dB), the pitch (Hz), the first three formants
/// (Hz), the kind of speech sound (1 vowel, 2 hiss, 3 stop, 4 nasal, 5 glide), how sure
/// it is, and how open and how far back a vowel is (0 to 1). What isn't known is 0.
pub const VALUES: usize = 9;

/// The voice between two times.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Told {
    /// [`VALUES`] for each reading. The first is of the 20 ms from the start.
    pub readings: Vec<f32>,
    /// When each syllable is loudest, begins and ends, seconds.
    pub syllables: Vec<[f32; 3]>,
}

/// The voice from `from_s` to `to_s`. `frames` are in time order, and were measured
/// with `params`. `scale`: how many times higher the formants of this kind of voice are.
///
/// Where no speech sounds are known, as at the end of live sound, the formants say which
/// vowel it is.
pub fn told(
    frames: Vec<VoiceFrame>,
    params: &VoiceParams,
    scale: f32,
    sounds: &[Timed],
    (from_s, to_s): (f64, f64),
) -> Told {
    let rate = PER_SECOND as f64;
    let count = ((to_s - from_s) * rate).round().max(0.0) as usize;
    let mut readings = vec![0.0; count * VALUES];
    let middle = |i: usize| from_s + (i as f64 + 0.5) / rate;
    let reading_at = |t: f64| ((t - from_s) * rate).floor();
    // The frame nearest to the middle of each reading, of those that have a pitch if
    // there are any.
    let mut nearest = vec![(false, f64::MAX); count];
    for f in &frames {
        let i = reading_at(f.time_s);
        if i < 0.0 || i as usize >= count {
            continue;
        }
        let i = i as usize;
        let new = (f.f0_hz.is_some(), (f.time_s - middle(i)).abs());
        let old = nearest[i];
        if (old.0, -old.1) > (new.0, -new.1) {
            continue;
        }
        nearest[i] = new;
        let r = &mut readings[i * VALUES..][..VALUES];
        r[0] = f.level_db;
        r[1] = f.f0_hz.unwrap_or(0.0);
        for (k, to) in r[2..5].iter_mut().enumerate() {
            *to = f.formants.get(k).map_or(0.0, |f| f.freq_hz);
        }
    }
    for (t, s) in sounds {
        let i = reading_at(*t);
        if i < 0.0 || i as usize >= count {
            continue;
        }
        let kind = match s.kind {
            SoundKind::Vowel => 1.0,
            SoundKind::Hiss => 2.0,
            SoundKind::Stop => 3.0,
            SoundKind::Nasal => 4.0,
            SoundKind::Glide => 5.0,
            SoundKind::Silence => 0.0,
        };
        readings[i as usize * VALUES..][5..VALUES].copy_from_slice(&[kind, s.sure, s.open, s.back]);
    }
    for r in readings.chunks_exact_mut(VALUES) {
        if r[6] == 0.0 && r[2] > 0.0 && r[3] > 0.0 {
            let (open, back) = place_of(r[2], r[3], scale);
            r[5..].copy_from_slice(&[1.0, 0.5, open, back]);
        }
    }
    Told {
        syllables: syllables(frames, params, to_s),
        readings,
    }
}

/// When each syllable is loudest, begins and ends: at the ends of the voiced sound it is
/// in, or at the quietest moment between two of them.
fn syllables(frames: Vec<VoiceFrame>, params: &VoiceParams, to_s: f64) -> Vec<[f32; 3]> {
    let track = VoiceTrack {
        frames,
        hop_s: params.hop_s,
        analysis_rate: 0,
        lpc_order: 0,
        duration_s: to_s,
        params: params.clone(),
    };
    let peaks = voice_rhythm(&track, None).syllables_s;
    let frames = &track.frames;
    let at: Vec<usize> = (peaks.iter())
        .map(|t| frames.partition_point(|f| f.time_s < *t))
        .collect();
    let gap_s = f64::from(params.hop_s) * 3.5;
    // From frame `i` on while there is a voice, but not past `end`.
    let edge = |i: usize, end: usize| {
        let mut last = i;
        let mut k = i;
        while k != end {
            k = if end > i { k + 1 } else { k - 1 };
            let f = &frames[k];
            if (f.time_s - frames[last].time_s).abs() > gap_s {
                break;
            }
            if f.f0_hz.is_some() {
                last = k;
            }
        }
        last
    };
    // The quietest frame between two syllables.
    let between = |a: usize, b: usize| {
        (a..=b)
            .min_by(|i, k| frames[*i].level_db.total_cmp(&frames[*k].level_db))
            .unwrap_or(a)
    };
    (at.iter().enumerate())
        .map(|(n, &i)| {
            let first = n.checked_sub(1).map_or(0, |p| between(at[p], i));
            let last = at
                .get(n + 1)
                .map_or(frames.len() - 1, |&next| between(i, next));
            let secs = |i: usize| frames[i].time_s as f32;
            [secs(i), secs(edge(i, first)), secs(edge(i, last))]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::speech_sounds::SpeechSound;
    use super::super::voice::analyze_voice;
    use super::*;

    /// Three bursts of a buzz of 150 Hz, 0.2 s each, 0.1 s apart, the first at 0.3 s.
    fn buzz(rate: u32) -> Vec<f32> {
        (0..rate as usize * 13 / 10)
            .map(|i| {
                let t = i as f64 / f64::from(rate);
                let on = (0..3).any(|k| {
                    let a = 0.3 + 0.3 * f64::from(k);
                    (a..a + 0.2).contains(&t)
                });
                let wave: f64 = (1..12)
                    .map(|h| {
                        (std::f64::consts::TAU * 150.0 * f64::from(h) * t).sin() / f64::from(h)
                    })
                    .sum();
                if on {
                    0.2 * wave as f32
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[test]
    fn syllables_have_a_start_and_an_end() {
        let rate = 16_000;
        let params = VoiceParams::default();
        let track = analyze_voice(&buzz(rate), rate, &params);
        let told = told(track.frames, &params, 1.0, &[], (0.0, 1.3));
        assert_eq!(told.readings.len(), 65 * VALUES);
        assert_eq!(told.syllables.len(), 3, "{:?}", told.syllables);
        for (k, [peak, start, end]) in told.syllables.iter().enumerate() {
            let from = 0.3 + 0.3 * k as f32;
            assert!((start - from).abs() < 0.03, "{start} {from}");
            assert!((end - from - 0.2).abs() < 0.03, "{end} {from}");
            assert!((start..=end).contains(&peak));
        }
        let pitch = told.readings[20 * VALUES + 1];
        assert!((pitch - 150.0).abs() < 2.0, "{pitch}");
        assert_eq!(told.readings[5 * VALUES + 1], 0.0);
    }

    #[test]
    fn formants_say_the_vowel_where_no_speech_sound_is_known() {
        let formant = |freq_hz| super::super::voice::Formant {
            freq_hz,
            bandwidth_hz: 80.0,
        };
        let frame = VoiceFrame {
            time_s: 0.05,
            f0_hz: Some(120.0),
            formants: vec![formant(350.0), formant(2540.0)],
            ..Default::default()
        };
        let quiet = SpeechSound {
            kind: SoundKind::Silence,
            sure: 0.8,
            open: 0.5,
            back: 0.5,
        };
        let params = VoiceParams::default();
        let vowel = |sounds: &[Timed]| {
            told(vec![frame.clone()], &params, 1.0, sounds, (0.0, 0.1)).readings[2 * VALUES + 5..]
                [..4]
                .to_vec()
        };
        assert_eq!(vowel(&[]), [1.0, 0.5, 0.0, 0.0]);
        assert_eq!(vowel(&[(0.05, quiet)])[0], 0.0);
    }

    #[test]
    fn speech_sounds_are_on_the_same_grid() {
        let vowel = SpeechSound {
            kind: SoundKind::Vowel,
            sure: 0.9,
            open: 0.25,
            back: 1.0,
        };
        let told = told(
            Vec::new(),
            &VoiceParams::default(),
            1.0,
            &[(2.11, vowel), (9.0, vowel)],
            (2.0, 3.0),
        );
        assert_eq!(told.syllables, Vec::<[f32; 3]>::new());
        assert_eq!(told.readings[5 * VALUES + 5..][..4], [1.0, 0.9, 0.25, 1.0]);
        assert_eq!(told.readings.iter().filter(|v| **v != 0.0).count(), 4);
    }
}
