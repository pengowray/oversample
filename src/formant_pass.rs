//! PASS with the range "Follow formants": a band-pass filter whose bands move
//! with F1 to F4 of the voice in the recording.
//!
//! The filter is `dsp::formant_follow`, and the formants are the kept pieces
//! of [`VoiceOfPart`], the same as the dots on the spectrogram. Playback and
//! export filter each chunk before anything else ([`Follower::filter`]), so
//! it works in every playback mode. Live sound has no such filter.
//!
//! It is on while PASS is On and its range is [`BandpassRange::Formants`].
//! Then `filter.enabled`, which stands for the filter with fixed bands, is
//! off (Effect D in `components/mode_button.rs`).

use crate::dsp::formant_follow::{
    frame_len, FormantPass, FormantPath, FORMANTS, FRAMES_AFTER_S, FRAMES_BEFORE_S,
};
use crate::dsp::voice::{VoiceOfPart, VoicePieceSettings};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::{AppState, BandpassMode, BandpassRange, RightSidebarTab};
use crate::voice::{open_sound, VoicePieces};
use leptos::prelude::*;

/// The formants' names, F1 first.
pub const NAMES: [&str; FORMANTS] = ["F1", "F2", "F3", "F4"];

/// PASS follows formants now. Tracked.
pub fn following(state: AppState) -> bool {
    state.filter.bandpass_mode().get() == BandpassMode::On
        && state.filter.bandpass_range().get() == BandpassRange::Formants
}

/// Whether the PASS menu offers it: while formants are on screen, or it is in
/// use. Tracked.
pub fn offered(state: AppState) -> bool {
    following(state)
        || state.voice.show_on_spectrogram().get()
        || state.viewmode.pip_formants().get()
        || (state.panels.right_tab().get() == RightSidebarTab::Voice
            && !state.panels.right_collapsed().get())
}

/// Adds formant `k` to those that PASS follows, or takes it away. The first
/// one turns following on, and without the last one PASS is off.
pub fn toggle(state: AppState, k: usize) {
    let on = untrack(|| following(state));
    let mut pass = state.filter.formants().get_untracked();
    if !on {
        pass.picks = [false; FORMANTS];
    }
    pass.picks[k] = !pass.picks[k];
    if pass.picks.contains(&true) {
        state.filter.formants().set(pass);
        state.filter.bandpass_range().set(BandpassRange::Formants);
        state.filter.bandpass_mode().set(BandpassMode::On);
    } else {
        // The choice stays, for when the PASS switch is turned on again.
        state.filter.bandpass_mode().set(BandpassMode::Off);
    }
}

/// PASS filters a fixed band again. Its mode stays.
pub fn leave(state: AppState) {
    if state.filter.bandpass_range().get_untracked() == BandpassRange::Formants {
        state
            .filter
            .bandpass_range()
            .set(BandpassRange::FollowFocus);
    }
}

/// The picked formants: "F1 F3", or "F1–F3" for three or more in a row.
pub fn picks_text(picks: [bool; FORMANTS]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut k = 0;
    while k < FORMANTS {
        let run = picks[k..].iter().take_while(|on| **on).count();
        match run {
            0 => k += 1,
            1 | 2 => parts.extend(NAMES[k..k + run].iter().map(|n| n.to_string())),
            _ => parts.push(format!("{}\u{2013}{}", NAMES[k], NAMES[k + run - 1])),
        }
        k += run;
    }
    parts.join(" ")
}

/// The bands from pieces in time order.
pub fn path_of(
    pass: FormantPass,
    settings: &VoicePieceSettings,
    pieces: &VoicePieces,
) -> FormantPath {
    FormantPath::new(
        pass,
        f64::from(settings.params.hop_s),
        pieces.iter().flat_map(|(_, piece)| piece.frames()),
    )
}

/// What playback and export need to follow the formants of one recording.
#[derive(Clone)]
pub struct Follower {
    state: AppState,
    sound: Sound,
    settings: VoicePieceSettings,
    pass: FormantPass,
}

impl std::fmt::Debug for Follower {
    /// The choices that change the sound: a peak measured after the filters is
    /// kept under this text.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} {:?}", self.pass, self.settings)
    }
}

impl Follower {
    /// For the open recording. `None` when PASS follows no formants, or there
    /// is no recording that they can be measured in. Not tracked.
    pub fn now(state: AppState, sample_rate: u32) -> Option<Self> {
        untrack(|| {
            if !following(state) || crate::off::follow_formants(state).is_some() {
                return None;
            }
            Some(Self {
                state,
                sound: open_sound(state).filter(|s| s.key.rate == sample_rate)?,
                settings: state.voice.settings().get().of_pieces(),
                pass: state.filter.formants().get(),
            })
        })
    }

    /// Filters `views`, whose first samples are sample `first` of the
    /// recording. Measures the formants there first when they are not kept
    /// yet. Where they can't be measured, or when `wanted` turns false, the
    /// sound stays as it is.
    pub async fn filter(&self, views: &mut [Vec<f32>], first: u64, wanted: &dyn Fn() -> bool) {
        let len = views.iter().map(Vec::len).max().unwrap_or(0) as u64;
        if len == 0 {
            return;
        }
        let rate = self.sound.rate();
        let half = frame_len(self.sound.key.rate) as f64 / 2.0 / rate;
        let (from, to) = (first as f64 / rate, (first + len) as f64 / rate);
        let span = (
            self.sound.sample(from - half - FRAMES_BEFORE_S),
            self.sound.sample(to + half + FRAMES_AFTER_S),
        );
        let pieces = crate::measure::pieces::<VoiceOfPart>(
            self.state,
            &self.sound,
            &self.settings,
            span,
            wanted,
            &|_| (),
        )
        .await;
        let Some(pieces) = pieces else {
            return;
        };
        let path = path_of(self.pass, &self.settings, &pieces);
        for view in views {
            *view = path.filter(view, first, self.sound.key.rate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::picks_text;

    #[test]
    fn picked_formants_are_named_shortly() {
        assert_eq!(picks_text([true, false, false, false]), "F1");
        assert_eq!(picks_text([true, true, false, false]), "F1 F2");
        assert_eq!(picks_text([true, false, true, true]), "F1 F3 F4");
        assert_eq!(picks_text([true, true, true, true]), "F1\u{2013}F4");
        assert_eq!(picks_text([false, true, true, true]), "F2\u{2013}F4");
        assert_eq!(picks_text([false; 4]), "");
    }
}
