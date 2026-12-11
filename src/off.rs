//! Why a control is off (dimmed), and how it says so.
//!
//! Each control that uses this module has one rule, which gives `None` while the
//! control is on and the reason while it is off. The dimmed look,
//! `aria-disabled`, the tooltip, the bubble a tap shows and the refusal of
//! presses all come from that one rule, so they can't disagree. Most rules are
//! functions here. The HFR menu's band presets, an overlay's Keep button and
//! the test sounds work theirs out where they are drawn. Some other controls
//! (Undo, Detect, "Reset") are natively `disabled` and say nothing.
//!
//! An off control keeps the pointer and is not natively `disabled`: a
//! disabled button gets no click to answer, and WebKitGTK shows no tooltip on
//! it. Its press handlers start with [`refused`].

use crate::audio::playback;
use crate::state::store_fields::*;
use crate::state::{
    ActiveFocus, AppState, BandpassMode, LeftSidebarTab, MainView, MicStrategy, PlaybackMode,
    RecordMode, Selection,
};
use leptos::prelude::*;
use std::cell::Cell;
use wasm_bindgen::JsCast;

/// Why a control is off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Off {
    /// Nothing to play or show: no recording and no timeline is open.
    NoRecording,
    /// Live listening plays, and one sound plays at a time. `muted`: the
    /// Listen button reads "Muted".
    Listening {
        muted: bool,
    },
    /// The Mic menu is set to None.
    MicOff,
    /// The Record menu is set to "Listen only".
    ListenOnly,
    /// XForm in the Wave or Dots view. Holds the kind of spectrogram that the
    /// View bar's first button names.
    XformView(MainView),
    /// 3D in a view that has none.
    View3d,
    /// 3D while a timeline shows recordings on several rows.
    View3dRows,
    /// Ch: the recording has one channel.
    OneChannel,
    /// Ch: a timeline that is not of multitrack recordings.
    TimelineChannels,
    /// The Gain switch while live: live audio always uses the Live gain.
    LiveGain,
    /// Play menu, "Selected": no selection, and no selected annotation.
    NothingSelected,
    /// "Peak from: Sel": no time selection.
    NoSelection,
    /// Nothing with a frequency range is selected.
    NoBandSelection,
    /// Mic menu, "Selected": no mic picked in the Choose Microphone window is
    /// in use.
    NoMicPicked,
    /// Mic menu, "Browser", in the installed app.
    BrowserMic,
    /// Record menu, "To file", in a web browser.
    ToFile,
    /// HFR menu: no species range for this recording.
    FileSpecies,
    /// HFR menu: no species chosen in the bat book has a frequency range.
    BookSpecies,
    /// HFR menu, the recording's species, on a timeline.
    SpeciesTimeline,
    /// The HFR tutorial, while listening.
    TutorialListening,
    /// The HFR tutorial, while recording.
    TutorialRecording,
    /// The HFR tutorial, on a timeline.
    TutorialTimeline,
    /// Power spectrum: the sound has no PASS filter, notch filter, noise
    /// reduction or HFR band to apply. PASS on "AUTO" does not filter in HET.
    PassOff,
    PassAutoHet,
    NotchOff,
    NoiseReductionOff,
    HfrOff,
    /// "Keep" on an overlay's row: no low-gain ADC stretches, detection still
    /// running, or no detection results.
    NoLowGain,
    Detecting,
    NothingToKeep,
    /// Test sounds: the heard band is above or below what they can play.
    TooHighToHear,
    TooLowToHear,
}

impl Off {
    /// The reason, as shown to the user. `touch`: for a finger, which taps and
    /// has no keyboard. `files_hidden`: the "Open files" button, on the sidebar's
    /// Files tab, is not on the screen.
    fn text(self, touch: bool, files_hidden: bool) -> String {
        let press = if touch { "Tap" } else { "Click" };
        match self {
            Off::NoRecording if files_hidden => {
                format!("No recording is open. {press} \"Files\", then \"Open files\".")
            }
            Off::NoRecording => format!("No recording is open. {press} \"Open files\"."),
            Off::Listening { muted } if touch => format!(
                "Can't play while \"Listen\" is on. Tap \"{}\" to turn it off.",
                if muted { "Muted" } else { "Listen" }
            ),
            Off::Listening { .. } => {
                "Can't play while \"Listen\" is on. Press L to turn it off.".into()
            }
            Off::MicOff => {
                format!("The mic is off. {press} the mic button (\"Off\") to choose a mic.")
            }
            Off::ListenOnly => {
                "The Record menu is set to \"Listen only\". Choose another option.".into()
            }
            Off::XformView(first) => format!(
                "XForm works only in a spectrogram view. {press} \"{}\".",
                first.short_label()
            ),
            Off::View3d => "3D works only in the Spectrogram and Resonators views.".into(),
            Off::View3dRows => {
                "3D isn't available while recordings are shown one above the other.".into()
            }
            Off::OneChannel => "This recording has only one channel.".into(),
            Off::TimelineChannels => {
                "On a timeline, Ch works only when each channel is a separate file.".into()
            }
            Off::LiveGain => {
                "Gain is always on for the mic. Set it with \"Live\" in the Gain menu.".into()
            }
            Off::NothingSelected => "Select part of the recording or an annotation first.".into(),
            Off::NoSelection => "Select part of the recording first.".into(),
            Off::NoBandSelection => {
                "First select an area or annotation that has a frequency range.".into()
            }
            Off::NoMicPicked => format!("{press} the mic button to choose a mic."),
            Off::BrowserMic => "\"Browser\" works only on the Oversample website.".into(),
            Off::ToFile => "\"To file\" works only in the desktop and Android apps.".into(),
            Off::FileSpecies => {
                "This recording has no species with a frequency range in the bat book.".into()
            }
            Off::BookSpecies => {
                "First choose a bat book species that has a frequency range.".into()
            }
            Off::SpeciesTimeline => {
                "This doesn't work with a timeline. Open a single recording.".into()
            }
            Off::TutorialListening => "Stop listening first.".into(),
            Off::TutorialRecording => "Stop recording first.".into(),
            Off::TutorialTimeline => {
                "The tutorial doesn't work with a timeline. Open a single recording.".into()
            }
            Off::PassOff => "Turn on PASS first.".into(),
            Off::PassAutoHet => {
                "PASS on \"AUTO\" does nothing in HET. Choose \"ON\" in the PASS menu.".into()
            }
            Off::NotchOff => "Turn on the notch filter first.".into(),
            Off::NoiseReductionOff => "Turn on noise reduction first.".into(),
            Off::HfrOff => "Turn on HFR first.".into(),
            Off::NoLowGain => "No low-gain ADC stretches in this recording.".into(),
            Off::Detecting => "Call detection is still running.".into(),
            Off::NothingToKeep => "No results to keep.".into(),
            Off::TooHighToHear => "The heard range is above 20 kHz, too high to hear.".into(),
            Off::TooLowToHear => {
                "The heard range is below 100 Hz, too low for these sounds.".into()
            }
        }
    }
}

/// A control's tooltip: its own `title`, with the reason on a second line
/// while the control is off. Tracked.
pub fn title(state: AppState, title: impl Into<String>, off: Option<Off>) -> String {
    let title = title.into();
    let Some(off) = off else {
        return title;
    };
    let reason = off.text(false, files_hidden(state));
    if title.is_empty() {
        reason
    } else {
        format!("{title}\n{reason}")
    }
}

/// Whether the "Open files" button is off the screen: the sidebar is closed, or
/// shows its Project tab. Tracked.
fn files_hidden(state: AppState) -> bool {
    state.panels.left_collapsed().get() || state.panels.left_tab().get() != LeftSidebarTab::Files
}

/// What to add to a control's class while it is off.
pub fn class(off: Option<Off>) -> &'static str {
    if off.is_some() {
        " disabled"
    } else {
        ""
    }
}

/// `aria-disabled` for a control.
pub fn aria(off: Option<Off>) -> Option<&'static str> {
    off.is_some().then_some("true")
}

// ── The rules. All tracked. ─────────────────────────────────────────────

/// A control that needs an open recording or timeline, and nothing else.
pub fn no_recording(state: AppState) -> Option<Off> {
    state.no_recording_open().then_some(Off::NoRecording)
}

/// Starting playback, from any play control or with Space. Not off while
/// recording without listening: the recording goes on and a play control plays
/// the open file (Space stops the recording).
pub fn start_playback(state: AppState) -> Option<Off> {
    if state.no_recording_open() {
        Some(Off::NoRecording)
    } else if crate::heard_map::hearing_live(state) {
        Some(Off::Listening {
            muted: state.mic.mute_output().get(),
        })
    } else {
        None
    }
}

/// A play button. `playing`: the button's own sound plays, and a press stops
/// it, which is always possible.
pub fn play(state: AppState, playing: bool) -> Option<Off> {
    if playing {
        None
    } else {
        start_playback(state)
    }
}

/// Record. A recording can always be stopped, whatever the menus say now.
pub fn record(state: AppState) -> Option<Off> {
    if state.mic.recording().get() {
        None
    } else if state.mic.strategy().get() == MicStrategy::None {
        Some(Off::MicOff)
    } else if state.playback.record_mode().get() == RecordMode::ListenOnly {
        Some(Off::ListenOnly)
    } else {
        None
    }
}

/// Listen. Off only while the mic is not in use: listening can always be
/// stopped, and during a recording the button turns its sound on and off.
pub fn listen(state: AppState) -> Option<Off> {
    let live = state.mic.listening().get() || state.mic.recording().get();
    (!live && state.mic.strategy().get() == MicStrategy::None).then_some(Off::MicOff)
}

/// Ch, the channel button.
pub fn channel(state: AppState) -> Option<Off> {
    let timeline_has_tracks = state
        .timeline
        .active()
        .with(|t| t.as_ref().map(|tl| !tl.tracks.is_empty()));
    let index = state.library.current_index().get();
    let channels = state.library.files().with(|files| {
        index
            .and_then(|i| files.get(i))
            .map_or(1, |f| f.audio.channels)
    });
    if channels > 1 || timeline_has_tracks == Some(true) {
        None
    } else if state.no_recording_open() {
        Some(Off::NoRecording)
    } else if timeline_has_tracks.is_some() {
        Some(Off::TimelineChannels)
    } else {
        Some(Off::OneChannel)
    }
}

/// XForm, which changes only what a spectrogram shows.
pub fn xform(state: AppState) -> Option<Off> {
    no_recording(state).or_else(|| {
        (!state.viewmode.main_view().get().is_spectrogram())
            .then(|| Off::XformView(crate::components::view_button::first_view_kind(state)))
    })
}

/// 3D. With a recording open this is `view_3d::available`.
pub fn view_3d(state: AppState) -> Option<Off> {
    no_recording(state).or_else(|| {
        if crate::view_3d::available(state) {
            None
        } else if crate::view_3d::view_has_3d(state) {
            Some(Off::View3dRows)
        } else {
            Some(Off::View3d)
        }
    })
}

/// The Gain switch. Its menu, with the Live slider, still opens.
pub fn gain_switch(state: AppState) -> Option<Off> {
    (state.mic.listening().get() || state.mic.recording().get()).then_some(Off::LiveGain)
}

/// What [`playback::focused_or_on_screen`] gives, tracked.
pub fn on_screen<T>(
    state: AppState,
    find: impl Fn(ActiveFocus) -> Option<T>,
) -> Option<(ActiveFocus, T)> {
    state.interaction.selection().track();
    state.interaction.active_focus().track();
    state.annotations.selected_ids().track();
    state.annotations.store().track();
    state.library.current_index().track();
    state.timeline.active().track();
    playback::focused_or_on_screen(&state, find)
}

/// The selection that Play menu, "Selected" is about, and what has to have the
/// focus for it to play. Tracked.
pub fn selected(state: AppState) -> Option<(ActiveFocus, Selection)> {
    on_screen(state, |kind| playback::selection_with_focus(&state, kind))
}

/// The same for the options that use its frequency range. Tracked.
pub fn selected_band(state: AppState) -> Option<(ActiveFocus, (f64, f64))> {
    on_screen(state, |kind| {
        playback::selection_with_focus(&state, kind)
            .and_then(|s| s.freq_low.zip(s.freq_high))
            .filter(|(lo, hi)| lo < hi)
    })
}

/// Play menu, "Selected".
pub fn play_selected(state: AppState) -> Option<Off> {
    selected(state).is_none().then_some(Off::NothingSelected)
}

/// Power spectrum, "Sel": the selection's frequency range.
pub fn psd_selection(state: AppState) -> Option<Off> {
    if selected_band(state).is_some() {
        None
    } else {
        no_recording(state).or(Some(Off::NoBandSelection))
    }
}

/// A power spectrum button for a setting: `off`, unless the setting is on. The
/// setting's own control is off too while nothing is open.
fn unless_on(state: AppState, on: bool, off: Off) -> Option<Off> {
    if on {
        None
    } else {
        no_recording(state).or(Some(off))
    }
}

/// Power spectrum, "EQ".
pub fn psd_eq(state: AppState) -> Option<Off> {
    if state.filter.enabled().get() {
        return None;
    }
    no_recording(state).or_else(|| {
        // "ON" always filters. "AUTO" filters the HFR band, but not in HET.
        Some(if state.filter.bandpass_mode().get() == BandpassMode::Off {
            Off::PassOff
        } else if state.playback.mode().get() == PlaybackMode::Heterodyne {
            Off::PassAutoHet
        } else {
            Off::HfrOff
        })
    })
}

/// Power spectrum, "Notch".
pub fn psd_notch(state: AppState) -> Option<Off> {
    unless_on(state, state.notch.enabled().get(), Off::NotchOff)
}

/// Power spectrum, "NR".
pub fn psd_noise_reduction(state: AppState) -> Option<Off> {
    unless_on(
        state,
        state.noise_reduce.enabled().get(),
        Off::NoiseReductionOff,
    )
}

/// Power spectrum, "Band".
pub fn psd_band(state: AppState) -> Option<Off> {
    unless_on(state, state.viewmode.hfr_enabled().get(), Off::HfrOff)
}

/// "Peak from: Sel".
pub fn peak_selection(state: AppState) -> Option<Off> {
    state
        .interaction
        .selection()
        .with(Option::is_none)
        .then_some(Off::NoSelection)
}

/// Mic menu, "Selected": on while a mic picked in the Choose Microphone window
/// is in use.
pub fn mic_selected(state: AppState) -> Option<Off> {
    (state.mic.strategy().get() != MicStrategy::Selected).then_some(Off::NoMicPicked)
}

/// Mic menu, "Browser".
pub fn browser_mic(state: AppState) -> Option<Off> {
    state.is_tauri.then_some(Off::BrowserMic)
}

/// Record menu, "To file".
pub fn record_to_file(state: AppState) -> Option<Off> {
    (!state.is_tauri).then_some(Off::ToFile)
}

/// The HFR tutorial. Its last step, pressing Play, needs one open recording
/// and has no meaning while the mic is live.
pub fn tutorial(state: AppState) -> Option<Off> {
    if state.mic.recording().get() {
        Some(Off::TutorialRecording)
    } else if state.mic.listening().get() {
        Some(Off::TutorialListening)
    } else if state.timeline.active().with(Option::is_some) {
        Some(Off::TutorialTimeline)
    } else if state.library.current_index().get().is_none() {
        Some(Off::NoRecording)
    } else {
        None
    }
}

// ── Presses on an off control ───────────────────────────────────────────

/// The bubble a tap on an off control shows beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Bubble {
    pub text: String,
    /// The control, as (left, top, right, bottom) in the window.
    pub anchor: (f64, f64, f64, f64),
}

/// Whether a press must be refused because the control is off. Every press
/// handler of such a control starts with it. After a tap, which can't show a
/// tooltip, it shows the reason beside the control.
pub fn refused(
    state: AppState,
    ev: &web_sys::MouseEvent,
    rule: impl FnOnce() -> Option<Off>,
) -> bool {
    let Some(off) = untrack(rule) else {
        return false;
    };
    if by_touch(ev) {
        let control = ev
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        if let Some(control) = control {
            let r = control.get_bounding_client_rect();
            state.status.off_bubble().set(Some(Bubble {
                text: off.text(true, untrack(|| files_hidden(state))),
                anchor: (r.left(), r.top(), r.right(), r.bottom()),
            }));
        }
    }
    true
}

thread_local! {
    /// Whether the last press was made with a finger or a pen.
    static LAST_PRESS_TOUCH: Cell<bool> = const { Cell::new(false) };
}

/// Called for every press in the window, before the controls' own handlers.
pub fn note_press(ev: &web_sys::PointerEvent) {
    LAST_PRESS_TOUCH.set(ev.pointer_type() != "mouse");
}

/// Whether a click came from a finger or a pen. The click itself says so only
/// in some browsers, so this is how the press before it was made. `detail` is 0
/// for a click made with the keyboard, which has no press.
fn by_touch(ev: &web_sys::MouseEvent) -> bool {
    ev.detail() > 0 && LAST_PRESS_TOUCH.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every reason. The match makes a new variant fail to compile here until
    /// it is added to the list.
    fn all() -> Vec<Off> {
        match Off::NoRecording {
            Off::NoRecording
            | Off::Listening { .. }
            | Off::MicOff
            | Off::ListenOnly
            | Off::XformView(_)
            | Off::View3d
            | Off::View3dRows
            | Off::OneChannel
            | Off::TimelineChannels
            | Off::LiveGain
            | Off::NothingSelected
            | Off::NoSelection
            | Off::NoBandSelection
            | Off::NoMicPicked
            | Off::BrowserMic
            | Off::ToFile
            | Off::FileSpecies
            | Off::BookSpecies
            | Off::SpeciesTimeline
            | Off::TutorialListening
            | Off::TutorialRecording
            | Off::TutorialTimeline
            | Off::PassOff
            | Off::PassAutoHet
            | Off::NotchOff
            | Off::NoiseReductionOff
            | Off::HfrOff
            | Off::NoLowGain
            | Off::Detecting
            | Off::NothingToKeep
            | Off::TooHighToHear
            | Off::TooLowToHear => {}
        }
        vec![
            Off::NoRecording,
            Off::Listening { muted: false },
            Off::Listening { muted: true },
            Off::MicOff,
            Off::ListenOnly,
            Off::XformView(MainView::Spectrogram),
            Off::XformView(MainView::Chromagram),
            Off::View3d,
            Off::View3dRows,
            Off::OneChannel,
            Off::TimelineChannels,
            Off::LiveGain,
            Off::NothingSelected,
            Off::NoSelection,
            Off::NoBandSelection,
            Off::NoMicPicked,
            Off::BrowserMic,
            Off::ToFile,
            Off::FileSpecies,
            Off::BookSpecies,
            Off::SpeciesTimeline,
            Off::TutorialListening,
            Off::TutorialRecording,
            Off::TutorialTimeline,
            Off::PassOff,
            Off::PassAutoHet,
            Off::NotchOff,
            Off::NoiseReductionOff,
            Off::HfrOff,
            Off::NoLowGain,
            Off::Detecting,
            Off::NothingToKeep,
            Off::TooHighToHear,
            Off::TooLowToHear,
        ]
    }

    #[test]
    fn reasons_for_a_finger_name_no_mouse_or_key() {
        for off in all() {
            for files_hidden in [false, true] {
                let finger = off.text(true, files_hidden);
                assert!(!finger.contains("Click"), "{finger}");
                assert!(!finger.contains("Press L"), "{finger}");
                assert!(!off.text(false, files_hidden).contains("Tap"), "{off:?}");
            }
        }
    }

    #[test]
    fn reasons_are_short_sentences() {
        for off in all() {
            for (touch, files_hidden) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let text = off.text(touch, files_hidden);
                assert!(text.ends_with('.'), "{text}");
                assert!(
                    text.chars().count() <= 70,
                    "{} {text}",
                    text.chars().count()
                );
            }
        }
    }
}
