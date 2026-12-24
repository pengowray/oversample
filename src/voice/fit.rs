//! Which "Voice of" preset suits a part better than the one chosen, from what
//! each preset of its group gives for the part ([`VoiceTrial`]).
//!
//! People and animals are never compared: [`VoiceGroup`] is an argument, and
//! the answer is one of its presets.
//!
//! People: the limits below were chosen on half of the test sounds, and on the
//! other half 261 of 264 suggestions were right ([`CHILD_SPACING_ABOVE`] was
//! raised after that half was seen). Most of the sounds are synthetic voices,
//! where the formants are known, some with recorded noise.
//! Recordings of adults mostly get no suggestion (39 of 45), and never got
//! `Child`. One of 262 recordings without a person's voice got one: music.
//! A wrong suggestion is worse than none, so the limits are strict.
//!
//! Animals: there is no guess. In 59 recordings of mammals and birds, the
//! preset that finds the most pitch was the wrong one in 74 of 107 cases, and
//! a rule strict enough to be right spoke for 1 to 4 of them, and for more
//! recordings of insects, bats and noise. `SmallMammal` and `Bird` find the
//! same pitch, and often it is that of an insect. Scripts: `voice_fit_*.py` in
//! `../batchi-extras/synth-scenes`.

use super::settings::{VoiceGroup, VoicePreset};
use crate::dsp::voice::{VoiceParams, VoiceTrack, VoiceTrial};

/// With less voice than this under the preset chosen, in seconds, the others
/// are not tried.
const MIN_VOICED_S: f32 = 0.5;
/// No suggestion with less time than this with F1 to F3, in seconds.
const MIN_FORMANTS_S: f32 = 1.0;
/// Enough for one: with this much, the rest of the part is not measured.
const ENOUGH_FORMANTS_S: f32 = 8.0;
/// `DeepAdult` is suggested only for a median pitch below this, and `Child`
/// only for one above the second, in Hz, whatever the formants say: with
/// their names, anything else would look like a mistake.
const DEEP_BELOW_HZ: f32 = 160.0;
const CHILD_ABOVE_HZ: f32 = 200.0;
/// Formant spacing in Hz. In a vocal tract as long as the one a preset is for
/// it is a fifth of the preset's formant limit: 1,000, 1,100 and 1,600.
const DEEP_SPACING_BELOW: f32 = 1200.0;
const ADULT_SPACING_BELOW: f32 = 1400.0;
const CHILD_SPACING_ABOVE: f32 = 1500.0;
/// Between `AdultSpeech` and `Child`, the one suggested has F1 to F3 for this
/// many times as long as the other.
const CLEARLY_MORE: f32 = 1.1;

/// The settings to try for a group, in the order of its presets. `None` for a
/// group without a guess.
pub fn trials(group: VoiceGroup) -> Option<Vec<VoiceParams>> {
    match group {
        VoiceGroup::People => {
            let params = |p: &VoicePreset| p.settings().params();
            Some(group.presets().iter().map(params).collect())
        }
        VoiceGroup::Animals => None,
    }
}

/// Whether the track has enough voice for trials to be worth their time.
pub fn has_voice(track: &VoiceTrack) -> bool {
    let voiced = track.frames.iter().filter(|f| f.f0_hz.is_some()).count();
    voiced as f32 * track.hop_s >= MIN_VOICED_S
}

/// More of the part would not change the answer much.
pub fn enough(trials: &[VoiceTrial]) -> bool {
    trials.iter().any(|t| t.formants_s >= ENOUGH_FORMANTS_S)
}

/// The preset of `group` that suits the sound better than `now`. `None` when
/// `now` is as good, or the sound does not tell.
pub fn better(group: VoiceGroup, now: VoicePreset, trials: &[VoiceTrial]) -> Option<VoicePreset> {
    if now.group() != group {
        return None;
    }
    let preset = match (group, trials) {
        (VoiceGroup::People, [deep, adult, child]) => best_of_people(now, deep, adult, child),
        _ => None,
    };
    preset.filter(|p| *p != now && group.presets().contains(p))
}

fn best_of_people(
    now: VoicePreset,
    deep: &VoiceTrial,
    adult: &VoiceTrial,
    child: &VoiceTrial,
) -> Option<VoicePreset> {
    let all = [adult, deep, child];
    let pitch = all.iter().find_map(|t| t.pitch_median_hz)?;
    if all.iter().all(|t| t.formants_s < MIN_FORMANTS_S) {
        return None;
    }
    let below = |t: &VoiceTrial, hz: f32| t.formant_spacing_hz.is_some_and(|s| s < hz);
    let above = |t: &VoiceTrial, hz: f32| t.formant_spacing_hz.is_some_and(|s| s > hz);
    let adult_counts = adult.formants_s >= MIN_FORMANTS_S / 2.0;
    if pitch > CHILD_ABOVE_HZ
        && adult_counts
        && above(adult, CHILD_SPACING_ABOVE)
        && child.formants_s >= CLEARLY_MORE * adult.formants_s
    {
        return Some(VoicePreset::Child);
    }
    if pitch < DEEP_BELOW_HZ
        && deep.formants_s >= MIN_FORMANTS_S.max(adult.formants_s)
        && below(deep, DEEP_SPACING_BELOW)
    {
        return Some(VoicePreset::DeepAdult);
    }
    // Not when `DeepAdult` is chosen: it finds the formants of most adult
    // voices as well.
    (now == VoicePreset::Child
        && adult_counts
        && below(adult, ADULT_SPACING_BELOW)
        && adult.formants_s >= CLEARLY_MORE * child.formants_s)
        .then_some(VoicePreset::AdultSpeech)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trial(formants_s: f32, pitch: Option<f32>, spacing: Option<f32>) -> VoiceTrial {
        VoiceTrial {
            voiced_s: formants_s * 2.0,
            formants_s,
            pitch_median_hz: pitch,
            formant_spacing_hz: spacing,
        }
    }

    const GROUPS: [VoiceGroup; 2] = [VoiceGroup::People, VoiceGroup::Animals];

    #[test]
    fn a_guess_never_leaves_its_group() {
        for group in GROUPS {
            for p in group.presets() {
                assert_eq!(p.group(), group, "{p:?}");
            }
        }
        // Every mix of these gives a preset of the same group or none.
        let mut some = Vec::new();
        for formants_s in [0.0, 0.6, 1.0, 3.0] {
            for spacing in [None, Some(900.0), Some(1300.0), Some(1600.0)] {
                some.push((formants_s, spacing));
            }
        }
        let mut seen = Vec::new();
        for pitch in [None, Some(100.0), Some(180.0), Some(300.0), Some(5000.0)] {
            for a in &some {
                for b in &some {
                    for c in &some {
                        let trials = [a, b, c].map(|t| trial(t.0, pitch, t.1));
                        for group in GROUPS {
                            for now in GROUPS.iter().flat_map(|g| g.presets()) {
                                let Some(p) = better(group, *now, &trials) else {
                                    continue;
                                };
                                assert_eq!((p.group(), now.group()), (group, group));
                                assert_ne!(p, *now);
                                seen.push(p);
                            }
                        }
                    }
                }
            }
        }
        for p in VoicePreset::PEOPLE {
            assert!(seen.contains(&p), "{p:?} is never suggested");
        }
        // Animals have no guess, so nothing is measured for one.
        assert_eq!(trials(VoiceGroup::Animals), None);
        assert_eq!(trials(VoiceGroup::People).unwrap().len(), 3);
    }

    /// Trials of recordings and of synthetic voices.
    #[test]
    fn people_presets() {
        use VoicePreset::{AdultSpeech, Child, DeepAdult};
        let say = |pitch, t: [(f32, f32); 3]| {
            let t = t.map(|(s, spacing)| trial(s, Some(pitch), Some(spacing)));
            VoicePreset::PEOPLE.map(|now| better(VoiceGroup::People, now, &t))
        };
        // A low voice: 81 Hz.
        assert_eq!(
            say(81.0, [(1.60, 1182.0), (1.25, 1256.0), (1.32, 1463.0)]),
            [None, Some(DeepAdult), Some(DeepAdult)]
        );
        // The same formants with a higher pitch: "Deep" would be wrong.
        assert_eq!(
            say(173.0, [(5.12, 1060.0), (4.62, 1184.0), (3.92, 1597.0)]),
            [None, None, Some(AdultSpeech)]
        );
        // Little difference between the presets.
        assert_eq!(
            say(177.0, [(6.65, 1203.0), (5.72, 1278.0), (5.80, 1560.0)]),
            [None; 3]
        );
        // A tract 1.6 times shorter than an adult's.
        assert_eq!(
            say(300.0, [(1.2, 1500.0), (2.0, 1530.0), (3.1, 1610.0)]),
            [Some(Child), Some(Child), None]
        );
        // Too little to go by.
        assert_eq!(
            say(81.0, [(0.9, 1100.0), (0.5, 1200.0), (0.3, 1463.0)]),
            [None; 3]
        );
    }
}
