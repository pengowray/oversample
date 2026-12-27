//! Why a control is off (dimmed), and how it says so.
//!
//! Each control that uses this module has one rule, which gives `None` while the
//! control is on and the reason while it is off. The dimmed look,
//! `aria-disabled`, the tooltip, the bubble a tap shows and the refusal of
//! presses all come from that one rule, so they can't disagree. Most rules are
//! functions here. A rule that needs what only one panel knows is written
//! where its control is drawn (an overlay's Keep button, "Reset", "Snap to
//! band").
//!
//! [`OffButton`](crate::components::off_button::OffButton) is a plain button
//! that does all of this. A button whose label or the text beside it already
//! says why it is off ("Detecting…", the ends of a list) is natively
//! `disabled` instead.
//!
//! An off control keeps the pointer and is not natively `disabled`: a
//! disabled button gets no click to answer, and WebKitGTK shows no tooltip on
//! it. Its press handlers start with [`refused`].

use crate::audio::playback;
use crate::live_state::{EntryPart, Live};
use crate::region::Work;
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
    /// Play: the open recording has stopped and is being saved. Until then its
    /// entry has only the last seconds of a recording made to a file.
    BeingSaved,
    /// The Mic menu is set to None.
    MicOff,
    /// The Record menu is set to "Listen only".
    ListenOnly,
    /// XForm in the Dots view. Holds the kind of spectrogram that the View
    /// bar's first button names, as does the one in ZC mode.
    XformView(MainView),
    /// XForm in the Abstract view, which is always of the recording's own sound,
    /// without the waveform under it.
    XformAbstract,
    /// XForm in the Wave view in ZC mode: the zero-crossing chart is of the
    /// recording.
    XformZcChart(MainView),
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
    /// Power spectrum, "Peak kHz: Part": the part has no frequency range of
    /// its own.
    NoPartBand,
    /// Its "Keep peaks as annotations": there are none.
    NoPeaks,
    /// The Voice tab's Keep: no pitch was found.
    NoVoice,
    /// Keep, while the part is still being measured.
    NotAllMeasured,
    /// Keep, while measuring is paused after a minute of work.
    MeasuringPaused,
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
    /// A timeline is open, and the control works on one recording.
    Timeline,
    /// The HFR tutorial while listening, and Analyse for the live sound.
    StopListening,
    /// The HFR tutorial while recording, and Analyse for the recording that is
    /// running.
    Recording,
    /// The HFR tutorial, on a timeline.
    TutorialTimeline,
    /// PASS, "Follow formants": "Voice of" looks for no formants.
    NoFormants,
    /// Power spectrum: PASS follows formants, and the spectrum is worked out
    /// without that.
    PassFormants,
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
    /// A pin in the Call detection tab: the "Call detection results" overlay,
    /// which has the rows above the spectrogram, is switched off.
    ResultsHidden,
    /// Test sounds: the heard band is above or below what they can play.
    TooHighToHear,
    TooLowToHear,
    /// Undo and Redo, which cover changes to annotations only.
    NothingToUndo,
    NothingToRedo,
    /// Saving annotations to a file: the recording has none.
    NoAnnotations,
    /// "Save .batm": where the recording is on this computer is not known.
    NoFolder,
    /// "Group" and "Ungroup", under the annotation list.
    NoAnnotationPicked,
    NoGroupPicked,
    /// The sidebar's choice of a part: no annotation is selected, the in-built
    /// call detection has not run or has found nothing, or the tab has no
    /// part now.
    NoAnnotationSelected,
    /// The annotations selected are groups, markers or measurements.
    NoAnnotationTimes,
    CallsNotSearched,
    NoCalls,
    NoPart,
    /// "Analyse this part": there are results for all of it.
    PartAnalysed,
    /// The pulse box has not found a pulse yet.
    NoPulseShown,
    /// The buttons for the previous and next annotation, pulse or call.
    NoMoreItems,
    /// A project with no unsaved changes.
    ProjectSaved,
    /// The recording is still being read.
    StillLoading,
    /// "Reset" of a playback mode's settings.
    AtDefaults,
    /// "Snap to band": the range is this band already, in Hz.
    AtBand(f64, f64),
    /// "Full frequency range": there are no bounds to remove.
    FullRange,
    /// Keep for Birds and bats, with "Include noise" off.
    NoiseLeftOut,
    /// Saving a new scene: the recording has as many as it can.
    ScenesFull,
    /// The bit charts' "Flipped", for a 32-bit float recording.
    FloatFlip,
    /// An admin's up and down buttons in the Recordings library.
    HighestVote,
    LowestVote,
}

pub const BEING_SAVED: &str = "This recording is still being saved.";
pub const CALLS_NOT_SEARCHED: &str = "First pick the in-built detector in the Call detection tab.";
pub const NO_CALLS: &str = "The in-built detector found no calls in this recording.";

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
            Off::BeingSaved => BEING_SAVED.into(),
            Off::MicOff => {
                format!("The mic is off. {press} the mic button (\"Off\") to choose a mic.")
            }
            Off::ListenOnly => {
                "The Record menu is set to \"Listen only\". Choose another option.".into()
            }
            Off::XformView(first) => format!(
                "XForm doesn't work in the Dots view. {press} \"{}\".",
                first.short_label()
            ),
            Off::XformAbstract => {
                "XForm doesn't change the Abstract view, only \"Waveform below\".".into()
            }
            Off::XformZcChart(first) => format!(
                "In ZC mode, XForm works only in a spectrogram view. {press} \"{}\".",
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
            Off::NoPartBand => {
                "This part has no frequency range. A selection or a pulse has one.".into()
            }
            Off::NoPeaks => "No peaks were found in this part.".into(),
            Off::NoVoice => "No voiced sound was found in this part.".into(),
            Off::NotAllMeasured => "Wait until the whole part is measured.".into(),
            Off::MeasuringPaused => format!("{press} \"Measure the rest\" first."),
            Off::NoMicPicked => format!("{press} the mic button to choose a mic."),
            Off::BrowserMic => "\"Browser\" works only on the Oversample website.".into(),
            Off::ToFile => "\"To file\" works only in the desktop and Android apps.".into(),
            Off::FileSpecies => {
                "This recording has no species with a frequency range in the bat book.".into()
            }
            Off::BookSpecies => {
                "First choose a bat book species that has a frequency range.".into()
            }
            Off::Timeline if files_hidden => {
                format!("Not available for timelines. {press} \"Files\", then a recording.")
            }
            Off::Timeline => {
                format!("Not available for timelines. {press} a recording in the Files list.")
            }
            Off::StopListening => "Stop listening first.".into(),
            Off::Recording => "Stop recording first.".into(),
            Off::TutorialTimeline => Off::Timeline.text(touch, files_hidden),
            Off::PassOff => "Turn on PASS first.".into(),
            Off::PassAutoHet => {
                "PASS on \"AUTO\" does nothing in HET. Choose \"ON\" in the PASS menu.".into()
            }
            Off::NoFormants => "Formants are off in the Voice tab, in \"Formants up to\".".into(),
            Off::PassFormants => {
                "PASS follows formants. The power spectrum can't show that.".into()
            }
            Off::NotchOff => "Turn on the notch filter first.".into(),
            Off::NoiseReductionOff => "Turn on noise reduction first.".into(),
            Off::HfrOff => "Turn on HFR first.".into(),
            Off::NoLowGain => "No low-gain ADC stretches in this recording.".into(),
            Off::Detecting => "Call detection is still running.".into(),
            Off::NothingToKeep => "No results to keep.".into(),
            Off::ResultsHidden => "\"Call detection results\" is off.".into(),
            Off::TooHighToHear => "The heard range is above 20 kHz, too high to hear.".into(),
            Off::TooLowToHear => {
                "The heard range is below 100 Hz, too low for these sounds.".into()
            }
            Off::NothingToUndo => "No annotation changes to undo.".into(),
            Off::NothingToRedo => "No annotation changes to redo.".into(),
            Off::NoAnnotations => "This recording has no annotations.".into(),
            Off::NoFolder => format!(
                "Oversample doesn't know the recording's folder. {press} \"Save as\u{2026}\"."
            ),
            Off::NoAnnotationSelected => "Select an annotation first.".into(),
            Off::NoAnnotationTimes => "Select an annotation that has a start and an end.".into(),
            Off::PartAnalysed => "This part is already analysed.".into(),
            Off::CallsNotSearched => CALLS_NOT_SEARCHED.into(),
            Off::NoCalls => NO_CALLS.into(),
            Off::NoPart => "No part of a recording is shown now.".into(),
            Off::NoPulseShown => "No pulse is shown now.".into(),
            Off::NoMoreItems => "There are no more in this direction.".into(),
            Off::NoAnnotationPicked => {
                "First select one or more annotations in the list above.".into()
            }
            Off::NoGroupPicked => {
                "First select one group in the list above, and nothing else.".into()
            }
            Off::ProjectSaved => "All changes to this project are saved.".into(),
            Off::StillLoading => "The recording is still loading.".into(),
            Off::AtDefaults => "These settings are at their defaults.".into(),
            Off::AtBand(lo, hi) => format!(
                "The frequency range is already {}.",
                crate::format_units::khz_range(lo.round() as i64, hi.round() as i64, 0)
            ),
            Off::FullRange => "The frequency range is already the full range.".into(),
            Off::NoiseLeftOut => {
                "Only noise to keep. Turn on \"Include noise\" in the Call detection tab.".into()
            }
            Off::ScenesFull => format!(
                "This recording has {} scenes, the most it can have.",
                crate::scenes::MAX_SCENES
            ),
            Off::FloatFlip => {
                "Not needed for 32-bit float, which stores the sign separately.".into()
            }
            Off::HighestVote => {
                format!("+{} is the highest vote.", crate::search_client::MAX_VOTE)
            }
            Off::LowestVote => {
                format!(
                    "\u{2212}{} is the lowest vote.",
                    crate::search_client::MAX_VOTE
                )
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

/// A control that works on one open recording, not on a timeline.
pub fn one_recording(state: AppState) -> Option<Off> {
    if state.library.current_index().get().is_some() {
        None
    } else if state.timeline.active().with(Option::is_some) {
        Some(Off::Timeline)
    } else {
        Some(Off::NoRecording)
    }
}

/// Noise menu, "Detect" and "Learn", which measure the live sound, or else the
/// open recording.
pub fn measure_noise(state: AppState) -> Option<Off> {
    if state.sound_in() {
        None
    } else {
        one_recording(state)
    }
}

/// Noise menu, "Noise reduction". Turning it on needs a noise floor: the one
/// learned before, or else one measured now. It can always be turned off.
pub fn noise_reduction(state: AppState) -> Option<Off> {
    let ready =
        state.noise_reduce.enabled().get() || state.noise_reduce.floor().with(Option::is_some);
    (!ready).then(|| measure_noise(state)).flatten()
}

/// Noise menu, "Notch filter". As [`noise_reduction`], with the noise bands.
pub fn notch_filter(state: AppState) -> Option<Off> {
    let ready = state.notch.enabled().get() || state.notch.bands().with(|b| !b.is_empty());
    (!ready).then(|| measure_noise(state)).flatten()
}

/// The Noise switch, which turns the filters used last on again: noise reduction
/// when `nr`, the notch filter when `notch`. Off when neither can be turned on.
/// With nothing open the whole control is off ([`no_recording`]).
pub fn noise_switch(state: AppState, nr: bool, notch: bool) -> Option<Off> {
    let any_on = state.noise_reduce.enabled().get() || state.notch.enabled().get();
    if any_on || no_recording(state).is_some() {
        return None;
    }
    let nr = nr.then(|| noise_reduction(state));
    let notch = notch.then(|| notch_filter(state));
    match (nr, notch) {
        (Some(nr), Some(notch)) => nr.and(notch),
        (one, other) => one.or(other).flatten(),
    }
}

/// Saving the settings on screen as a new scene.
pub fn new_scene(state: AppState) -> Option<Off> {
    (!crate::scenes::edit::has_room(state)).then_some(Off::ScenesFull)
}

/// Saving the open recording's annotations and scenes to a .batm file.
pub fn save_annotations(state: AppState) -> Option<Off> {
    has_in_set(state, |s| !s.annotations.is_empty() || !s.scenes.is_empty())
}

/// "Export for XC", which has annotations only.
pub fn export_xc(state: AppState) -> Option<Off> {
    has_in_set(state, |s| !s.annotations.is_empty())
}

fn has_in_set(
    state: AppState,
    has: impl Fn(&crate::annotations::AnnotationSet) -> bool,
) -> Option<Off> {
    one_recording(state).or_else(|| {
        let has_some = state.current_file_id_tracked().is_some_and(|id| {
            state
                .annotations
                .store()
                .with(|store| store.get(id).is_some_and(has))
        });
        (!has_some).then_some(Off::NoAnnotations)
    })
}

/// "Save .batm", which saves them beside the recording.
pub fn save_beside(state: AppState) -> Option<Off> {
    save_annotations(state).or_else(|| {
        let index = state.library.current_index().get();
        let known = state.library.files().with(|files| {
            index
                .and_then(|i| files.get(i))
                .is_some_and(|f| f.batm_beside().is_some())
        });
        (!known).then_some(Off::NoFolder)
    })
}

/// Starting playback, from any play control or with Space. Not off while
/// recording without listening: the recording goes on and a play control plays
/// the open file (Space stops the recording). Not off either for a stopped
/// recording that has the sound received so far ([`EntryPart::Received`]):
/// playback waits at its end for the saved sound.
pub fn start_playback(state: AppState) -> Option<Off> {
    if state.no_recording_open() {
        Some(Off::NoRecording)
    } else if crate::heard_map::hearing_live(state) {
        Some(Off::Listening {
            muted: state.mic.mute_output().get(),
        })
    } else if saved_part(state) == Some(EntryPart::LastSeconds) {
        Some(Off::BeingSaved)
    } else {
        None
    }
}

/// The part of its sound that the open recording has, when it has stopped and
/// its entry does not have the saved sound yet.
fn saved_part(state: AppState) -> Option<EntryPart> {
    if !state.any_being_saved() || state.timeline.active().get().is_some() {
        return None;
    }
    let open = state.library.current_index().get()?;
    state.saved_part(state.file_id_at(open)?)
}

/// The open recording has stopped, and its entry does not have the saved sound
/// yet.
fn being_saved(state: AppState) -> bool {
    saved_part(state).is_some()
}

/// The open recording's entry has only a part of its sound: the mic is adding to
/// it, or it has stopped and the saved sound is not in the entry yet. What runs by
/// itself on a whole recording waits for it. Tracked.
pub fn sound_is_partial(state: AppState) -> bool {
    let open = state.library.current_index().get();
    (open.is_some() && state.live_index() == open) || being_saved(state)
}

/// The open recording's entry is empty: it waits for Listen or Record. Tracked.
pub fn nothing_recorded(state: AppState) -> bool {
    matches!(state.mic.live().get(), Live::Armed { entry }
        if state.current_file_id_tracked() == Some(entry) && !state.being_saved(entry))
}

/// The open recording is being made or saved, and the app has only a part of its
/// sound in memory.
fn being_made(state: AppState) -> Option<Off> {
    let open = state.library.current_index().get();
    if state.recording_now() && open.is_some() && state.live_index() == open {
        Some(Off::Recording)
    } else {
        being_saved(state).then_some(Off::BeingSaved)
    }
}

/// Export and "Make denoised copy", which write a new file from the open
/// recording, not from a timeline.
pub fn copy_recording(state: AppState) -> Option<Off> {
    one_recording(state).or_else(|| being_made(state))
}

/// A pin in the Call detection tab, which shows or removes a row above the
/// spectrogram. The rows are part of the "Call detection results" overlay.
pub fn pin(state: AppState) -> Option<Off> {
    (!state.boxes_on()).then_some(Off::ResultsHidden)
}

/// Analyse in the Call detection tab, which reads the whole open recording.
pub fn analyse(state: AppState) -> Option<Off> {
    being_made(state).or_else(|| {
        let open = state.library.current_index().get();
        let live = open.is_some() && state.live_index() == open;
        (live && state.hearing_live()).then_some(Off::StopListening)
    })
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
    if state.recording_now() {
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
    let live = state.sound_in();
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

/// XForm, which changes what the spectrogram and the waveform show.
pub fn xform(state: AppState) -> Option<Off> {
    no_recording(state).or_else(|| {
        let view = state.viewmode.main_view().get();
        let why = if view.has_xform() {
            return None;
        } else if view == MainView::Abstract {
            // XForm still changes the waveform under it.
            return (!state.viewmode.wave_below().get()).then_some(Off::XformAbstract);
        } else if view != MainView::Waveform {
            Off::XformView
        } else if state.playback.mode().get() == PlaybackMode::ZeroCrossing {
            Off::XformZcChart
        } else {
            return None;
        };
        Some(why(crate::components::view_button::first_view_kind(state)))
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
    state.sound_in().then_some(Off::LiveGain)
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

/// Play menu, "Selected".
pub fn play_selected(state: AppState) -> Option<Off> {
    selected(state).is_none().then_some(Off::NothingSelected)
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
        } else if crate::formant_pass::following(state) {
            Off::PassFormants
        } else if state.playback.mode().get() == PlaybackMode::Heterodyne {
            Off::PassAutoHet
        } else {
            Off::HfrOff
        })
    })
}

/// PASS, "Follow formants": they are measured in one recording that is
/// complete.
pub fn follow_formants(state: AppState) -> Option<Off> {
    no_recording(state).or_else(|| {
        if state.timeline.active().with(Option::is_some) {
            Some(Off::Timeline)
        } else if state.recording_now() {
            Some(Off::Recording)
        } else if state.hearing_live() {
            Some(Off::StopListening)
        } else if crate::voice::open_sound(state).is_none() {
            Some(Off::StillLoading)
        } else if state.voice.settings().get().formants_up_to_hz.is_none() {
            Some(Off::NoFormants)
        } else {
            None
        }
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

/// Keep, for a part that is not measured to its end.
pub fn not_all_measured(state: AppState) -> Off {
    match state.region.work().get() {
        Work::Paused(_) => Off::MeasuringPaused,
        _ => Off::NotAllMeasured,
    }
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
    if state.recording_now() {
        Some(Off::Recording)
    } else if state.hearing_live() {
        Some(Off::StopListening)
    } else if state.timeline.active().with(Option::is_some) {
        Some(Off::TutorialTimeline)
    } else if state.library.current_index().get().is_none() {
        Some(Off::NoRecording)
    } else {
        None
    }
}

// ── Presses on an off control ───────────────────────────────────────────

/// The bubble that says why a control is off, beside the control.
#[derive(Clone, Debug, PartialEq)]
pub struct Bubble {
    pub text: String,
    /// The control, as (left, top, right, bottom) in the window.
    pub anchor: (f64, f64, f64, f64),
}

/// Whether a press must be refused because the control is off. Every press
/// handler of such a control starts with it. Fingers and keys can't show a
/// tooltip, so after one of those it shows the reason beside the control.
pub fn refused(
    state: AppState,
    ev: &web_sys::MouseEvent,
    rule: impl FnOnce() -> Option<Off>,
) -> bool {
    let Some(off) = untrack(rule) else {
        return false;
    };
    // `detail` is 0 for a click made with the keyboard.
    let touch = ev.detail() > 0 && LAST_PRESS_TOUCH.get();
    if touch || ev.detail() == 0 {
        let control = ev
            .current_target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        if let Some(control) = control {
            show(state, off, touch, &control);
        }
    }
    true
}

/// As [`refused`], for a control's shortcut key. `control` is the control's CSS
/// selector.
pub fn key_refused(state: AppState, control: &str, rule: impl FnOnce() -> Option<Off>) -> bool {
    let Some(off) = untrack(rule) else {
        return false;
    };
    if let Ok(Some(control)) = document().query_selector(control) {
        show(state, off, false, &control);
    }
    true
}

/// Shows `text` in the bubble beside the button that was pressed: for a short
/// label whose explanation is a tooltip, which touch screens don't show.
pub fn explain(state: AppState, ev: &web_sys::MouseEvent, text: String) {
    let button = ev
        .current_target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
    if let Some(button) = button {
        show_text(state, text, &button);
    }
}

/// Shows the reason beside `control`.
fn show(state: AppState, off: Off, touch: bool, control: &web_sys::Element) {
    let text = off.text(touch, untrack(|| files_hidden(state)));
    show_text(state, text, control);
}

fn show_text(state: AppState, text: String, control: &web_sys::Element) {
    let r = control.get_bounding_client_rect();
    state.status.off_bubble().set(Some(Bubble {
        text,
        anchor: (r.left(), r.top(), r.right(), r.bottom()),
    }));
}

thread_local! {
    /// Whether the last press was made with a finger or a pen. A click says so
    /// itself only in some browsers.
    static LAST_PRESS_TOUCH: Cell<bool> = const { Cell::new(false) };
}

/// Called for every press in the window, before the controls' own handlers.
pub fn note_press(ev: &web_sys::PointerEvent) {
    LAST_PRESS_TOUCH.set(ev.pointer_type() != "mouse");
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
            | Off::BeingSaved
            | Off::MicOff
            | Off::ListenOnly
            | Off::XformView(_)
            | Off::XformAbstract
            | Off::XformZcChart(_)
            | Off::View3d
            | Off::View3dRows
            | Off::OneChannel
            | Off::TimelineChannels
            | Off::LiveGain
            | Off::NothingSelected
            | Off::NoSelection
            | Off::NoBandSelection
            | Off::NoPartBand
            | Off::NoPeaks
            | Off::NoVoice
            | Off::NotAllMeasured
            | Off::MeasuringPaused
            | Off::NoMicPicked
            | Off::BrowserMic
            | Off::ToFile
            | Off::FileSpecies
            | Off::BookSpecies
            | Off::Timeline
            | Off::StopListening
            | Off::Recording
            | Off::TutorialTimeline
            | Off::PassOff
            | Off::PassAutoHet
            | Off::NotchOff
            | Off::NoiseReductionOff
            | Off::HfrOff
            | Off::NoLowGain
            | Off::Detecting
            | Off::NothingToKeep
            | Off::ResultsHidden
            | Off::TooHighToHear
            | Off::TooLowToHear
            | Off::NothingToUndo
            | Off::NothingToRedo
            | Off::NoAnnotations
            | Off::NoFolder
            | Off::NoAnnotationPicked
            | Off::NoAnnotationSelected
            | Off::NoAnnotationTimes
            | Off::PartAnalysed
            | Off::CallsNotSearched
            | Off::NoCalls
            | Off::NoPart
            | Off::NoPulseShown
            | Off::NoMoreItems
            | Off::NoGroupPicked
            | Off::ProjectSaved
            | Off::StillLoading
            | Off::AtDefaults
            | Off::AtBand(..)
            | Off::FullRange
            | Off::NoiseLeftOut
            | Off::ScenesFull
            | Off::FloatFlip
            | Off::HighestVote
            | Off::LowestVote
            | Off::NoFormants
            | Off::PassFormants => {}
        }
        vec![
            Off::NoRecording,
            Off::Listening { muted: false },
            Off::Listening { muted: true },
            Off::BeingSaved,
            Off::MicOff,
            Off::ListenOnly,
            Off::XformView(MainView::Spectrogram),
            Off::XformView(MainView::Chromagram),
            Off::XformAbstract,
            Off::XformZcChart(MainView::Spectrogram),
            Off::View3d,
            Off::View3dRows,
            Off::OneChannel,
            Off::TimelineChannels,
            Off::LiveGain,
            Off::NothingSelected,
            Off::NoSelection,
            Off::NoBandSelection,
            Off::NoPartBand,
            Off::NoPeaks,
            Off::NoVoice,
            Off::NotAllMeasured,
            Off::MeasuringPaused,
            Off::NoMicPicked,
            Off::BrowserMic,
            Off::ToFile,
            Off::FileSpecies,
            Off::NoFormants,
            Off::PassFormants,
            Off::BookSpecies,
            Off::Timeline,
            Off::StopListening,
            Off::Recording,
            Off::TutorialTimeline,
            Off::PassOff,
            Off::PassAutoHet,
            Off::NotchOff,
            Off::NoiseReductionOff,
            Off::HfrOff,
            Off::NoLowGain,
            Off::Detecting,
            Off::NothingToKeep,
            Off::ResultsHidden,
            Off::TooHighToHear,
            Off::TooLowToHear,
            Off::NothingToUndo,
            Off::NothingToRedo,
            Off::NoAnnotations,
            Off::NoFolder,
            Off::NoAnnotationPicked,
            Off::NoAnnotationSelected,
            Off::NoAnnotationTimes,
            Off::PartAnalysed,
            Off::CallsNotSearched,
            Off::NoCalls,
            Off::NoPart,
            Off::NoPulseShown,
            Off::NoMoreItems,
            Off::NoGroupPicked,
            Off::ProjectSaved,
            Off::StillLoading,
            Off::AtDefaults,
            Off::AtBand(112_500.0, 187_500.0),
            Off::FullRange,
            Off::NoiseLeftOut,
            Off::ScenesFull,
            Off::FloatFlip,
            Off::HighestVote,
            Off::LowestVote,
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
