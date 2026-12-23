//! Summary measures of a whole track.

use super::{
    voice_variation, Formant, VoiceFrame, VoiceRhythm, VoiceSummary, VoiceTrack, MIN_H1_H2_S,
};

/// Summary measures of a track. See [`VoiceSummary`].
pub fn summarize_voice(track: &VoiceTrack, rhythm: &VoiceRhythm) -> VoiceSummary {
    let frames = &track.frames;
    let voiced: Vec<&VoiceFrame> = frames.iter().filter(|f| f.f0_hz.is_some()).collect();
    let voiced_fraction = (!frames.is_empty()).then(|| voiced.len() as f32 / frames.len() as f32);

    let mut f0: Vec<f32> = voiced.iter().filter_map(|f| f.f0_hz).collect();
    sort_f32(&mut f0);
    let mut hnr: Vec<f32> = voiced.iter().filter_map(|f| f.hnr_db).collect();
    sort_f32(&mut hnr);

    let mut formant_medians = [None; 4];
    for (i, slot) in formant_medians.iter_mut().enumerate() {
        let mut freq: Vec<f32> = frames
            .iter()
            .filter_map(|f| f.formants.get(i).map(|x| x.freq_hz))
            .collect();
        let mut bw: Vec<f32> = frames
            .iter()
            .filter_map(|f| f.formants.get(i).map(|x| x.bandwidth_hz))
            .collect();
        sort_f32(&mut freq);
        sort_f32(&mut bw);
        if let (Some(f), Some(b)) = (percentile(&freq, 50.0), percentile(&bw, 50.0)) {
            *slot = Some(Formant {
                freq_hz: f,
                bandwidth_hz: b,
            });
        }
    }

    // F_i = spacing * c_i with c_i = (2i - 1) / 2; least squares through the
    // origin gives spacing = sum(F_i c_i) / sum(c_i^2).
    let fitted: Vec<(f64, f64)> = formant_medians
        .iter()
        .enumerate()
        .filter_map(|(i, f)| f.map(|f| ((2 * i + 1) as f64 / 2.0, f.freq_hz as f64)))
        .collect();
    let formant_spacing_hz = (fitted.len() >= 2).then(|| {
        let num: f64 = fitted.iter().map(|(c, f)| c * f).sum();
        let den: f64 = fitted.iter().map(|(c, _)| c * c).sum();
        (num / den) as f32
    });
    let vocal_tract_cm = formant_spacing_hz
        .filter(|s| *s > 0.0)
        .map(|s| (35_000.0 / (2.0 * s as f64)) as f32);

    let mut centroid: Vec<f32> = voiced.iter().filter_map(|f| f.centroid_hz).collect();
    sort_f32(&mut centroid);
    let mut tilt: Vec<f32> = voiced.iter().filter_map(|f| f.tilt_db_per_octave).collect();
    sort_f32(&mut tilt);

    let mut h1_h2: Vec<f32> = voiced.iter().filter_map(|f| f.h1_h2_db).collect();
    sort_f32(&mut h1_h2);

    let mut voiced_stretches = 0;
    let mut prev = false;
    for f in frames {
        let v = f.f0_hz.is_some();
        if v && !prev {
            voiced_stretches += 1;
        }
        prev = v;
    }
    let frames_with_f1_to_f3 = frames.iter().filter(|f| f.formants.len() >= 3).count();
    let voiced_stretches_per_s =
        (track.duration_s > 0.0).then(|| (voiced_stretches as f64 / track.duration_s) as f32);

    let mut pause_len: Vec<f32> = rhythm
        .pauses_s
        .iter()
        .map(|(a, b)| (b - a) as f32)
        .collect();
    sort_f32(&mut pause_len);

    VoiceSummary {
        duration_s: track.duration_s,
        voiced_fraction,
        f0_median_hz: percentile(&f0, 50.0),
        f0_p5_hz: percentile(&f0, 5.0),
        f0_p95_hz: percentile(&f0, 95.0),
        hnr_median_db: percentile(&hnr, 50.0),
        formant_medians,
        formant_spacing_hz,
        vocal_tract_cm,
        centroid_hz: percentile(&centroid, 50.0),
        tilt_db_per_octave: percentile(&tilt, 50.0),
        h1_h2_db: percentile(&h1_h2, 50.0)
            .filter(|_| h1_h2.len() as f64 * track.hop_s as f64 >= MIN_H1_H2_S),
        variation: voice_variation(track),
        voiced_stretches,
        voiced_stretches_per_s,
        syllables: rhythm.syllables_s.len(),
        syllables_per_s: rhythm.syllables_per_s().map(|v| v as f32),
        syllable_len_s: rhythm.syllable_len_s().map(|v| v as f32),
        pauses: rhythm.pauses_s.len(),
        paused_share: rhythm.paused_share().map(|v| v as f32),
        pause_median_s: percentile(&pause_len, 50.0),
        frames_with_f1_to_f3,
        share_with_f1_to_f3: (!frames.is_empty())
            .then(|| frames_with_f1_to_f3 as f32 / frames.len() as f32),
    }
}

fn sort_f32(v: &mut [f32]) {
    v.sort_by(|a, b| a.total_cmp(b));
}

/// Percentile `q` (0 to 100) of sorted values, interpolated between ranks.
pub(super) fn percentile(sorted: &[f32], q: f64) -> Option<f32> {
    if sorted.is_empty() {
        return None;
    }
    let pos = q / 100.0 * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let a = sorted[lo] as f64;
    let b = sorted[hi] as f64;
    Some((a + (b - a) * (pos - lo as f64)) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_interpolates() {
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 50.0), Some(2.5));
        assert_eq!(percentile(&[], 50.0), None);
    }
}
