//! The tooltips of controls that are off (dimmed): why, and what turns them
//! on. A control that has a tooltip of its own shows it on the first line and
//! the reason on the second (`with_reason`).

macro_rules! no_recording {
    () => {
        "No recording is open. Click \"Open files\"."
    };
}

macro_rules! mic_off {
    () => {
        "The mic is off. Click \"Off\" to choose a mic."
    };
}

/// Nothing to play or show: no recording and no timeline is open.
pub(crate) const NO_RECORDING: &str = no_recording!();
/// A Play button with nothing open.
pub(crate) const PLAY_NO_RECORDING: &str =
    "Can't play until a recording is open. Click \"Open files\".";
/// A Play button while listening live (one sound at a time).
pub(crate) const PLAY_WHILE_LISTENING: &str =
    "Can't play while listening. Press L to stop listening.";
/// The Play button's start position, with nothing open.
pub(crate) const PLAY_START_NO_RECORDING: &str = concat!("Play start position\n", no_recording!());
/// XForm in the Wave or Dots view. `first_view_button` is the spectrogram
/// kind the View bar's first button names.
pub(crate) fn xform_needs_spectrogram(first_view_button: crate::state::MainView) -> &'static str {
    use crate::state::MainView;
    match first_view_button {
        MainView::Flow => "XForm needs a spectrogram view. Click Flow.",
        MainView::Chromagram => "XForm needs a spectrogram view. Click Chroma.",
        MainView::Resonators => "XForm needs a spectrogram view. Click Reson.",
        _ => "XForm needs a spectrogram view. Click Spec.",
    }
}
/// Record when the mic chip is set to None.
pub(crate) const RECORD_MIC_OFF: &str = concat!("Record\n", mic_off!());
/// Record when the Record menu is set to "Listen only".
pub(crate) const RECORD_LISTEN_ONLY: &str = "Record\nThe Record menu is set to \"Listen only\".";
/// Listen when the mic chip is set to None.
pub(crate) const LISTEN_MIC_OFF: &str = concat!("Toggle live listening (L)\n", mic_off!());

/// `title`, with `reason` on a second line.
pub(crate) fn with_reason(title: &str, reason: &str) -> String {
    format!("{title}\n{reason}")
}

/// The tooltip of a Play button: `title` when it can play or is playing,
/// else why it can't.
pub(crate) fn play_title(
    off: Option<crate::audio::playback::PlayOff>,
    title: &'static str,
) -> &'static str {
    use crate::audio::playback::PlayOff;
    match off {
        None => title,
        Some(PlayOff::NoRecording) => PLAY_NO_RECORDING,
        Some(PlayOff::Listening) => PLAY_WHILE_LISTENING,
    }
}
