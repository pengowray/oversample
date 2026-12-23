//! Syllables and pauses, from the levels and voicing of a finished track.
//!
//! Syllables follow de Jong and Wempe (2009, "Praat script to detect syllable
//! nuclei and measure speech rate automatically"): a syllable is a peak in
//! the level that is voiced and has a dip on each side. A pause is a gap in
//! the voicing that is also quiet. No words are recognised: fast speech runs
//! syllables together and they are counted as one.
//!
//! Checked on 47 stretches of recorded English speech with known words: 13%
//! fewer syllables than the words have, and half of the stretches within 12%.
//! In 30 of them noise 20 dB below the voice took away 4% of the syllables and
//! changed the pauses little. At 15 dB there were 11% fewer syllables and 12%
//! more pauses, and at 10 dB 29% fewer and 49% more.
//!
//! With [`Speech`], the network's result for the same stretch, the pauses are
//! the gaps in the speech instead: see [`PausesBy`].

use super::{Speech, VoiceFrame, VoiceTrack};

/// Width of the Hann window that smooths the levels, in `frame_s` (62.5 ms
/// at the default 25 ms). The level window holds only 2 or 3 periods of a low
/// pitch, so without smoothing the level of a steady 70 Hz vowel ripples.
pub(super) const SMOOTH_FRAMES: f64 = 2.5;
/// How far the level must fall between two peaks, below the lower of them,
/// for them to be two syllables.
const DIP_DB: f64 = 2.0;
/// Two voiced peaks with at least this much time without voicing between them
/// are two syllables whatever the level does, in `frame_s` (50 ms at the
/// default): an "s" can be as loud as the vowels round it.
const SPLIT_GAP_FRAMES: f64 = 2.0;
/// Voiced stretches shorter than this are not counted as sound, in `frame_s`
/// (37.5 ms at the default). Noise gives short ones.
const MIN_SOUND_FRAMES: f64 = 1.5;
/// Quiet is this far below the voice's loud frames (their 95th percentile).
/// Without a limit on the level half of the gaps in the voicing of recorded
/// speech were voiceless or breathy speech, not pauses.
const QUIET_DB: f64 = 25.0;
/// In background noise, quiet is up to this far above the quietest frames
/// without voicing (their 5th percentile).
const NOISE_MARGIN_DB: f64 = 3.0;
/// Quiet moments shorter than this are not part of a pause, in seconds (or
/// shorter than `min_pause_s`, when that is less).
const MIN_QUIET_S: f64 = 0.1;
/// With the background closer to the voice than this, in dB, the syllables and
/// pauses are likely wrong. Measured on 87 clean recordings of speech, and on
/// 1,760 made from half of them with 8 kinds of noise 10 to 30 dB below the
/// voice. This warns of 63% of the noisy recordings with a pause missed or
/// added, 84% of those with the syllables 20% or more off, 22% of those with
/// neither, and 2% of the clean recordings. It misses many recordings where the
/// noise rises and falls (crickets, wind, traffic) 20 dB below the voice: about
/// 80% of those have a wrong pause, and 11 to 32% are warned of.
const CLEAR_OVER_BACKGROUND_DB: f64 = 20.0;
/// The same when the pauses are the network's, which noise changes little.
/// Measured on 48 recordings of speech in 12 languages, and on 960 made from
/// them with 5 kinds of noise 5 to 20 dB below the voice: this warns of 83% of
/// those with the syllables more than 20% off, 18% of those with nothing
/// wrong, and none of the clean recordings.
const CLEAR_OVER_BACKGROUND_SPEECH_DB: f64 = 12.0;
/// The quietest moments between voiced sounds: the level that this share of
/// the frames there is under.
const QUIETEST_SHARE: f64 = 0.05;
/// The background is the level that this share of the frames between voiced
/// sounds is under. The quietest moments alone are too low when the noise rises
/// and falls: with them, 39% (not 63%) and 67% (not 84%) were warned of.
const BACKGROUND_SHARE: f64 = 0.25;
/// In a shorter stretch, in seconds, much of the time between voiced sounds is
/// consonants, so its background is the quietest moments. With
/// [`BACKGROUND_SHARE`], 10% of clean 2 s stretches were warned of, and 5% of
/// 3 s ones.
const MIN_BACKGROUND_SHARE_S: f64 = 3.0;
/// The shortest stretch to warn of, in seconds: a clean one can have no quiet
/// moment at all (24% of 0.5 s stretches, 6% of 1 s, 2% of 2 s).
const MIN_BACKGROUND_S: f64 = 1.0;
/// With fewer syllables than this there is no rate and no average length.
pub const MIN_SYLLABLES_FOR_RATE: usize = 3;
/// With the speech network, syllables this long before the first speech or
/// after the last are still counted, in seconds: 2 of its steps, because its
/// result can change a little later than the voice does.
const SPEECH_EDGE_S: f64 = 0.064;

/// How the pauses were found. In a test with 88 pauses of known place, in
/// speech in 12 languages, each found this many (and this many false ones):
///
/// | Noise below the voice | `Loudness` | `Speech` |
/// |---|---|---|
/// | none | 98% (3) | 97% (4) |
/// | 20 dB, 5 kinds | 50% (23) | 94% (17) |
/// | 10 dB, 5 kinds | 46% (59) | 92% (37) |
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PausesBy {
    /// A gap in the voicing that is also quiet.
    #[default]
    Loudness,
    /// A gap in what the network hears as speech ([`Speech`]).
    Speech,
}

/// Where the syllables and pauses of a track are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoiceRhythm {
    pub pauses_by: PausesBy,
    /// Time of each syllable's level peak, in seconds, ascending.
    pub syllables_s: Vec<f64>,
    /// Start and end of each pause, in seconds, ascending.
    pub pauses_s: Vec<(f64, f64)>,
    /// Start of the first voiced sound (or speech, with [`PausesBy::Speech`])
    /// and end of the last.
    pub span_s: Option<(f64, f64)>,
    /// How far the background is below the voice's loud frames (their 95th
    /// percentile), in dB. `None` when every frame is voiced, and for a
    /// stretch too short to tell ([`MIN_BACKGROUND_S`]).
    pub over_background_db: Option<f64>,
}

impl VoiceRhythm {
    /// Time from the first voiced sound, or the first speech, to the end of
    /// the last.
    pub fn span_len_s(&self) -> f64 {
        self.span_s.map_or(0.0, |(a, b)| b - a)
    }

    /// How far the background is below the voice, in dB, when that is too
    /// little to trust the syllables and pauses. `None` otherwise.
    pub fn too_noisy_db(&self) -> Option<f64> {
        let clear = match self.pauses_by {
            PausesBy::Loudness => CLEAR_OVER_BACKGROUND_DB,
            PausesBy::Speech => CLEAR_OVER_BACKGROUND_SPEECH_DB,
        };
        self.over_background_db.filter(|db| *db < clear)
    }

    /// Time in pauses.
    pub fn paused_s(&self) -> f64 {
        // `sum` of no pauses would be -0.0.
        self.pauses_s.iter().fold(0.0, |s, (a, b)| s + (b - a))
    }

    /// Syllables per second of the span, pauses included.
    pub fn syllables_per_s(&self) -> Option<f64> {
        let span = self.span_len_s();
        (self.syllables_s.len() >= MIN_SYLLABLES_FOR_RATE && span > 0.0)
            .then(|| self.syllables_s.len() as f64 / span)
    }

    /// Average syllable length: the span without its pauses, shared between
    /// the syllables.
    pub fn syllable_len_s(&self) -> Option<f64> {
        let speaking = self.span_len_s() - self.paused_s();
        (self.syllables_s.len() >= MIN_SYLLABLES_FOR_RATE && speaking > 0.0)
            .then(|| speaking / self.syllables_s.len() as f64)
    }

    /// Share of the span spent in pauses.
    pub fn paused_share(&self) -> Option<f64> {
        let span = self.span_len_s();
        (span > 0.0).then(|| self.paused_s() / span)
    }

    /// Takes the span and the pauses from the stretches of speech, and leaves
    /// out syllables in a pause or outside the span: noise that the pitch
    /// search took for a voice, or another sound with a pitch.
    ///
    /// A stretch without a single voiced frame, such as a click or a breath
    /// after the last word, is not counted as speech. In the test recordings
    /// (see [`PausesBy`]) that removes a third of the false pauses and 1% of
    /// the true ones.
    fn use_speech(&mut self, stretches: &[(f64, f64)], frames: &[VoiceFrame], min_pause_s: f64) {
        let mut spoken: Vec<(f64, f64)> = Vec::new();
        for &(from, to) in stretches {
            match spoken.last_mut() {
                // The gaps are whole steps of 32 ms: 0.288 s is under a pause.
                Some(last) if from - last.1 < min_pause_s => last.1 = to,
                _ => spoken.push((from, to)),
            }
        }
        spoken.retain(|(from, to)| {
            frames
                .iter()
                .any(|f| f.f0_hz.is_some() && (*from..*to).contains(&f.time_s))
        });
        let (Some(first), Some(last)) = (spoken.first(), spoken.last()) else {
            return;
        };
        self.pauses_by = PausesBy::Speech;
        self.span_s = Some((first.0, last.1));
        self.pauses_s = spoken.windows(2).map(|w| (w[0].1, w[1].0)).collect();
        let pauses = &self.pauses_s;
        let counted = first.0 - SPEECH_EDGE_S..last.1 + SPEECH_EDGE_S;
        self.syllables_s
            .retain(|t| counted.contains(t) && !pauses.iter().any(|(a, b)| (*a..*b).contains(t)));
    }
}

/// Finds the syllables and pauses of `track`. With `speech`, the network's
/// result for the same samples, the pauses come from it when the voice is a
/// person speaking.
pub fn voice_rhythm(track: &VoiceTrack, speech: Option<&Speech>) -> VoiceRhythm {
    let frames = &track.frames;
    let hop = track.hop_s as f64;
    let frame_s = track.params.frame_s as f64;
    let min_pause_s = track.params.min_pause_s as f64;
    let min_quiet_s = MIN_QUIET_S.min(min_pause_s);
    if frames.is_empty() || hop <= 0.0 {
        return VoiceRhythm::default();
    }
    let count = |x: f64| ((x * frame_s / hop).round() as usize).max(1);

    let sounds = voiced_runs(frames, count(MIN_SOUND_FRAMES));
    let (Some(first), Some(last)) = (sounds.first(), sounds.last()) else {
        return VoiceRhythm::default();
    };
    let start = |i: usize| frames[i].time_s - hop / 2.0;
    let end = |i: usize| frames[i].time_s + hop / 2.0;
    let span_s = Some((start(first.0), end(last.1)));

    let smooth = count(SMOOTH_FRAMES);
    let level = smoothed_db(frames, smooth);
    let (loud, rest) = voice_and_rest(&level, &sounds);
    let quietest = percentile(&rest, QUIETEST_SHARE);
    let quiet_db = (loud - QUIET_DB).max(quietest.map_or(f64::MIN, |b| b + NOISE_MARGIN_DB));
    let background = if track.duration_s < MIN_BACKGROUND_S {
        None
    } else if track.duration_s < MIN_BACKGROUND_SHARE_S {
        quietest
    } else {
        percentile(&rest, BACKGROUND_SHARE)
    };
    let pauses_s = sounds
        .windows(2)
        .filter_map(|w| {
            let (lo, hi) = (w[0].1 + 1, w[1].0);
            let quiet: Vec<(usize, usize)> = runs_of(level[lo..hi].iter().map(|l| *l < quiet_db))
                .into_iter()
                .filter(|(a, b)| (b - a + 1) as f64 * hop >= min_quiet_s)
                .collect();
            let total: usize = quiet.iter().map(|(a, b)| b - a + 1).sum();
            let (first, last) = (quiet.first()?, quiet.last()?);
            // The smoothing raises the level of the frames next to a sound:
            // give them back to the pause.
            let from = (lo + first.0).saturating_sub(smooth / 2).max(lo);
            let to = (lo + last.1 + smooth / 2).min(hi - 1);
            (total as f64 * hop >= min_pause_s).then(|| (start(from), end(to)))
        })
        .collect();

    let split_gap = count(SPLIT_GAP_FRAMES);
    // Peaks kept so far: frame, and the sound it is in.
    let mut peaks: Vec<(usize, usize)> = Vec::new();
    for (s, &(lo, hi)) in sounds.iter().enumerate() {
        for i in lo..=hi {
            let is_peak =
                (i == lo || level[i] > level[i - 1]) && (i == hi || level[i] >= level[i + 1]);
            if !is_peak {
                continue;
            }
            let Some(&(p, ps)) = peaks.last() else {
                peaks.push((i, s));
                continue;
            };
            let low = level[p..=i].iter().copied().fold(f64::INFINITY, f64::min);
            let dip = level[p].min(level[i]) - low;
            let apart = ps != s && sounds[s].0 - sounds[s - 1].1 > split_gap;
            if dip >= DIP_DB || apart {
                peaks.push((i, s));
            } else if level[i] > level[p] {
                // The same syllable, still rising.
                *peaks.last_mut().expect("not empty") = (i, s);
            }
        }
    }
    let mut rhythm = VoiceRhythm {
        pauses_by: PausesBy::Loudness,
        syllables_s: peaks.iter().map(|&(i, _)| frames[i].time_s).collect(),
        pauses_s,
        span_s,
        over_background_db: background.map(|b| loud - b),
    };
    if let Some(speech) = speech.filter(|s| s.covers(track)) {
        rhythm.use_speech(&speech.stretches(), frames, min_pause_s);
    }
    rhythm
}

/// The level of the voice's loud frames (their 95th percentile), and the
/// levels of the frames outside `sounds`, lowest first.
fn voice_and_rest(level: &[f64], sounds: &[(usize, usize)]) -> (f64, Vec<f64>) {
    let (mut voice, mut rest) = (Vec::new(), Vec::new());
    let mut next = 0;
    for &(lo, hi) in sounds {
        rest.extend_from_slice(&level[next..lo]);
        voice.extend_from_slice(&level[lo..=hi]);
        next = hi + 1;
    }
    rest.extend_from_slice(&level[next..]);
    voice.sort_by(f64::total_cmp);
    rest.sort_by(f64::total_cmp);
    (percentile(&voice, 0.95).unwrap_or(f64::MIN), rest)
}

/// The value that `share` of `sorted` is under.
fn percentile(sorted: &[f64], share: f64) -> Option<f64> {
    let i = (share * sorted.len() as f64) as usize;
    sorted.get(i.min(sorted.len().saturating_sub(1))).copied()
}

/// First and last frame of each run of at least `min_len` voiced frames.
pub(super) fn voiced_runs(frames: &[VoiceFrame], min_len: usize) -> Vec<(usize, usize)> {
    let mut runs = runs_of(frames.iter().map(|f| f.f0_hz.is_some()));
    runs.retain(|(a, b)| b - a + 1 >= min_len);
    runs
}

/// First and last index of each run of `true`.
pub(super) fn runs_of(flags: impl Iterator<Item = bool>) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut from = None;
    for (i, on) in flags.chain(std::iter::once(false)).enumerate() {
        match (on, from) {
            (true, None) => from = Some(i),
            (false, Some(a)) => {
                runs.push((a, i - 1));
                from = None;
            }
            _ => {}
        }
    }
    runs
}

/// The frames' levels as mean power under a Hann window of about `len`
/// frames, in dB.
pub(super) fn smoothed_db(frames: &[VoiceFrame], len: usize) -> Vec<f64> {
    let half = (len / 2) as isize;
    let weights: Vec<f64> = (-half..=half)
        .map(|k| 0.5 + 0.5 * (std::f64::consts::PI * k as f64 / (half + 1) as f64).cos())
        .collect();
    let power: Vec<f64> = frames
        .iter()
        .map(|f| 10f64.powf(f.level_db as f64 / 10.0))
        .collect();
    (0..power.len() as isize)
        .map(|i| {
            let (mut sum, mut total) = (0.0, 0.0);
            for (k, w) in (-half..=half).zip(&weights) {
                if let Some(p) = usize::try_from(i + k).ok().and_then(|j| power.get(j)) {
                    sum += w * p;
                    total += w;
                }
            }
            10.0 * (sum / total).log10()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Voice from 0 to 1 s and from 2 to 3 s, and a click at 4 s that the
    /// network took for speech.
    #[test]
    fn sounds_that_are_not_speech_are_left_out() {
        let frames: Vec<VoiceFrame> = (0..500)
            .map(|i| VoiceFrame {
                time_s: i as f64 * 0.01,
                level_db: -20.0,
                f0_hz: (i < 200 || (300..400).contains(&i) || i > 470).then_some(120.0),
                voicing: 1.0,
                hnr_db: None,
                formants: Vec::new(),
                centroid_hz: None,
                tilt_db_per_octave: None,
                harmonics: None,
                h1_h2_db: None,
            })
            .collect();
        let mut r = VoiceRhythm {
            // In a hum before the speech, just before the speech, in the first
            // voice, in the pause, in the second voice, and in a hum after it.
            syllables_s: vec![0.5, 0.95, 1.5, 2.5, 3.5, 4.8],
            ..VoiceRhythm::default()
        };
        // The gap of 0.2 s in the second voice is no pause.
        r.use_speech(
            &[(1.0, 2.0), (3.0, 3.4), (3.6, 4.0), (4.35, 4.6)],
            &frames,
            0.3,
        );
        assert_eq!(r.pauses_by, PausesBy::Speech);
        assert_eq!(r.span_s, Some((1.0, 4.0)));
        assert_eq!(r.pauses_s, [(2.0, 3.0)]);
        assert_eq!(r.syllables_s, [0.95, 1.5, 3.5]);
    }
}
