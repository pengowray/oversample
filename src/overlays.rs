//! The marks the app draws over the spectrogram from data it has made or
//! read: one list, so the View bar's Layers menu, the Annotations tab and
//! each panel that makes marks show the same switch for each kind
//! (`components::overlay_row::OverlayRow`).
//!
//! "Shown" maps onto the state each overlay already had; nothing here is
//! saved. Holding the backtick key (`viewmode.clean_view`) still hides them
//! all for as long as it is held.
//!
//! Not overlays: the selection, the HET lines, the filter band on hover, the
//! playhead, bookmarks and the frequency focus dimming.

use crate::state::store_fields::*;
use crate::state::{
    ActiveFocus, AppState, DetectionMethod, LayerPanel, MainView, MethodKind, RightSidebarTab,
};
use leptos::prelude::*;

/// Every overlay, in the order the Layers menu lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Overlay {
    /// The user's annotations, and those imported or made by a detector.
    Annotations,
    /// Cue points (WAV) or chapters (M4A) read from the audio file.
    CuePoints,
    /// What the method picked in the Calls tab found: call and
    /// train boxes, bird boxes, the species strip, the rows of pinned
    /// species above the spectrogram (`components::score_strips`), and under
    /// Birds and bats the noise and digital-signal boxes.
    Detections,
    /// Where a dual-ADC recorder was on its low-gain ADC (`low_gain_scan`).
    LowGain,
    /// The Voice tab's pitch line and formant dots.
    Voice,
    /// The path, points and name of each call (`crate::call_figures`).
    CallFigures,
    /// The notes a small network hears, over the Chromagram
    /// (`crate::sound_models`).
    Notes,
    /// Lines at the notch filter's bands.
    NotchBands,
    /// The View menu's loudest-frequency line.
    LoudestLine,
    /// Echo separation, `crate::source_layers`.
    SourceLayers,
    /// The Bat book's typical calls, beside the frequency scale.
    BatBook,
}

/// Where an overlay's settings are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SettingsPlace {
    /// A tab of the right sidebar.
    Tab(RightSidebarTab),
    /// The Calls tab, with the method that measures the calls.
    BatCalls,
    /// A menu in one of the bars.
    Menu(LayerPanel),
}

impl SettingsPlace {
    /// Tooltip and accessible name of the button that opens it.
    pub fn open_label(self) -> &'static str {
        match self {
            SettingsPlace::Tab(RightSidebarTab::Selection) => "Open the Annotations tab",
            SettingsPlace::Tab(RightSidebarTab::CallDetection) => "Open the Calls tab",
            SettingsPlace::BatCalls => "Open the Calls tab with the in-built method",
            SettingsPlace::Tab(RightSidebarTab::Analysis) => "Open the Data analysis tab",
            SettingsPlace::Tab(RightSidebarTab::Voice) => "Open the Voice (beta) tab",
            SettingsPlace::Tab(RightSidebarTab::BatBook) => "Open the Bat book tab",
            SettingsPlace::Tab(RightSidebarTab::Psd) => "Open the Power spectrum tab",
            SettingsPlace::Tab(RightSidebarTab::LatentSpace) => "Open the Latent space (beta) tab",
            SettingsPlace::Tab(_) => "Open its tab",
            SettingsPlace::Menu(LayerPanel::BatBook) => "Choose species or region",
            SettingsPlace::Menu(LayerPanel::Noise) => "Open the Noise menu",
            SettingsPlace::Menu(_) => "Open the View menu",
        }
    }

    /// Open it. A menu replaces the menu that is open (one at a time).
    pub fn open(self, state: AppState) {
        match self {
            SettingsPlace::Tab(tab) => {
                state.panels.layer_panel_open().set(None);
                state.panels.right_tab().set(tab);
                state.panels.right_collapsed().set(false);
            }
            SettingsPlace::BatCalls => {
                crate::detection_method::pick(state, DetectionMethod::Inbuilt);
                SettingsPlace::Tab(RightSidebarTab::CallDetection).open(state);
            }
            SettingsPlace::Menu(panel) => {
                // On a phone the sidebar would cover the menu.
                if state.status.is_mobile().get_untracked() {
                    state.panels.right_collapsed().set(true);
                }
                state.panels.layer_panel_open().set(Some(panel));
            }
        }
    }
}

/// "1 annotation", "3 annotations".
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

impl Overlay {
    pub const ALL: [Overlay; 11] = [
        Overlay::Annotations,
        Overlay::CuePoints,
        Overlay::Detections,
        Overlay::CallFigures,
        Overlay::LowGain,
        Overlay::Voice,
        Overlay::Notes,
        Overlay::NotchBands,
        Overlay::LoudestLine,
        Overlay::SourceLayers,
        Overlay::BatBook,
    ];

    /// The overlay's name on its row. Cue points are "Chapters" in an M4A
    /// file. Reactive.
    pub fn name(self, state: AppState) -> &'static str {
        match self {
            Overlay::Annotations => "Annotations",
            Overlay::CuePoints if chapters(state) => "Chapters",
            Overlay::CuePoints => "Cue points",
            Overlay::Detections => "Call detection results",
            Overlay::CallFigures => "Call measurements",
            Overlay::LowGain => "Low-gain ADC",
            Overlay::Voice => "Pitch and formants",
            Overlay::Notes => "Music notes",
            Overlay::NotchBands => "Notch filter bands",
            Overlay::LoudestLine => "Loudest-frequency line",
            Overlay::SourceLayers => "Echo separation",
            Overlay::BatBook => "Bat book",
        }
    }

    /// True when the overlay has something to draw for the current file (the
    /// Bat book: always). Reactive.
    pub fn available(self, state: AppState) -> bool {
        match self {
            Overlay::Annotations => annotation_count(state) > 0,
            Overlay::CuePoints => cue_count(state) > 0,
            Overlay::Detections => detections_available(state),
            Overlay::LowGain => !crate::classifier::noise_scan::low_gain_boxes(state).is_empty(),
            Overlay::CallFigures => crate::call_figures::open_sound(state).is_some(),
            Overlay::Voice => crate::voice::has_sound(state),
            Overlay::Notes => {
                state.viewmode.main_view().get() == MainView::Chromagram
                    && crate::voice::has_sound(state)
            }
            Overlay::NotchBands => state.notch.bands().with(|b| !b.is_empty()),
            Overlay::SourceLayers => {
                state.current_file_id_tracked().is_some()
                    && crate::source_layers::has_layers(state.viewmode.main_view().get())
            }
            Overlay::LoudestLine => {
                state.current_file_id_tracked().is_some()
                    && state.viewmode.main_view().get() == MainView::Spectrogram
            }
            Overlay::BatBook => true,
        }
    }

    /// Whether the overlay is switched on (it may still be hidden while the
    /// backtick key is held). Reactive.
    pub fn shown(self, state: AppState) -> bool {
        match self {
            Overlay::Annotations => state.annotations.visible().get(),
            Overlay::CuePoints => state.annotations.cues_shown().get(),
            Overlay::Detections => state.boxes_on(),
            Overlay::LowGain => state.viewmode.low_gain_shown().get(),
            Overlay::CallFigures => state.call_figures.show_on_spectrogram().get(),
            Overlay::Voice => state.voice.show_on_spectrogram().get(),
            Overlay::Notes => state.chroma.notes().get(),
            Overlay::NotchBands => state.notch.shown().get(),
            Overlay::LoudestLine => state.spect.loudest_freq_line().get(),
            Overlay::SourceLayers => state.source_layers.enabled().get(),
            Overlay::BatBook => state.bat_book.open().get(),
        }
    }

    /// [`Self::shown`] without tracking.
    pub fn shown_untracked(self, state: AppState) -> bool {
        untrack(|| self.shown(state))
    }

    /// Switch the overlay on or off, with what each switch did before it
    /// moved here (hiding annotations drops their selection and editing).
    pub fn set_shown(self, state: AppState, on: bool) {
        match self {
            Overlay::Annotations => set_annotations_visible(state, on),
            Overlay::CuePoints => state.annotations.cues_shown().set(on),
            Overlay::Detections => state.call_detection.boxes_shown().set(Some(on)),
            Overlay::LowGain => state.viewmode.low_gain_shown().set(on),
            Overlay::CallFigures => state.call_figures.show_on_spectrogram().set(on),
            Overlay::Voice => state.voice.show_on_spectrogram().set(on),
            Overlay::Notes => state.chroma.notes().set(on),
            Overlay::NotchBands => state.notch.shown().set(on),
            Overlay::LoudestLine => state.spect.loudest_freq_line().set(on),
            Overlay::SourceLayers => state.source_layers.enabled().set(on),
            Overlay::BatBook => crate::components::bat_book_menu::set_open(state, on),
        }
    }

    /// The muted line under the name: how many marks, where known, and what
    /// made them. Reactive.
    pub fn note(self, state: AppState) -> Option<String> {
        match self {
            Overlay::Annotations => {
                Some(count(annotation_count(state), "annotation", "annotations"))
            }
            Overlay::CuePoints => {
                let n = cue_count(state);
                Some(if chapters(state) {
                    count(n, "chapter", "chapters")
                } else {
                    count(n, "cue point", "cue points")
                })
            }
            Overlay::Detections => {
                let method = state.call_detection.method().get();
                let name = method_name(method);
                // The in-built detector's counts in the Call detection
                // tab's own words, so the two agree: its heading, and the
                // other detections, which are drawn too.
                use crate::components::file_sidebar::call_detection_panel as panel;
                let found = (method == DetectionMethod::Inbuilt)
                    .then(|| panel::found_summary(state))
                    .flatten()
                    .map(|f| match panel::others_summary(state) {
                        Some(o) => format!("{f}, {o}"),
                        None => f,
                    });
                Some(match found {
                    Some(f) => format!("{f} \u{00B7} {name}"),
                    None => name.to_string(),
                })
            }
            Overlay::LowGain => {
                let n = crate::classifier::noise_scan::low_gain_boxes(state).len();
                Some(format!(
                    "{} \u{00B7} Data analysis",
                    count(n, "stretch", "stretches")
                ))
            }
            // The gear says where it comes from; inside the Voice tab a
            // note naming the tab says nothing.
            Overlay::Voice | Overlay::CallFigures => None,
            Overlay::Notes => crate::sound_models::notes_note(state),
            Overlay::NotchBands => state.notch.bands().with(|b| {
                let on = b.iter().filter(|b| b.enabled).count();
                Some(match b.len() {
                    1 if on == 1 => "1 band, on".to_string(),
                    1 => "1 band, off".to_string(),
                    n => format!("{on} of {n} bands on"),
                })
            }),
            Overlay::LoudestLine | Overlay::SourceLayers => None,
            Overlay::BatBook => Some(crate::components::bat_book_menu::value_text(state)),
        }
    }

    /// Where the overlay's settings are. `None` for the loudest-frequency
    /// line and the detected notes, which have none.
    pub fn settings(self) -> Option<SettingsPlace> {
        match self {
            Overlay::Annotations | Overlay::CuePoints => {
                Some(SettingsPlace::Tab(RightSidebarTab::Selection))
            }
            Overlay::Detections => Some(SettingsPlace::Tab(RightSidebarTab::CallDetection)),
            Overlay::LowGain => Some(SettingsPlace::Tab(RightSidebarTab::Analysis)),
            Overlay::CallFigures => Some(SettingsPlace::BatCalls),
            Overlay::Voice => Some(SettingsPlace::Tab(RightSidebarTab::Voice)),
            Overlay::NotchBands => Some(SettingsPlace::Menu(LayerPanel::Noise)),
            Overlay::LoudestLine | Overlay::Notes => None,
            Overlay::SourceLayers => Some(SettingsPlace::Menu(LayerPanel::MainView)),
            Overlay::BatBook => Some(SettingsPlace::Menu(LayerPanel::BatBook)),
        }
    }

    /// The overlays with something to draw for the current file, in menu
    /// order. Reactive.
    pub fn available_list(state: AppState) -> Vec<Overlay> {
        Self::ALL
            .into_iter()
            .filter(|o| o.available(state))
            .collect()
    }
}

/// The name the Calls tab's method menu shows.
pub fn method_name(method: DetectionMethod) -> &'static str {
    match method.kind() {
        MethodKind::Combined => "Birds and bats",
        MethodKind::Off => "None",
        MethodKind::Inbuilt => "In-built bat call detection",
        MethodKind::Classifier(m) => {
            use crate::classifier::MethodFacts;
            m.info().name
        }
    }
}

/// Show or hide the annotations. Hiding them also drops the annotation
/// selection, focus and any edit in progress, as nothing on screen shows them.
fn set_annotations_visible(state: AppState, on: bool) {
    state.annotations.visible().set(on);
    if on {
        return;
    }
    if state.interaction.active_focus().get_untracked() == Some(ActiveFocus::Annotations) {
        state.interaction.active_focus().set(None);
    }
    if !state.annotations.selected_ids().get_untracked().is_empty() {
        state.annotations.selected_ids().set(Vec::new());
    }
    state.annotations.hover_handle().set(None);
    state.annotations.drag_handle().set(None);
    state.annotations.editing().set(false);
    state.annotations.is_new_edit().set(false);
}

/// The current file's annotations. Reactive.
fn annotation_count(state: AppState) -> usize {
    let Some(id) = state.current_file_id_tracked() else {
        return 0;
    };
    state
        .annotations
        .store()
        .with(|s| s.get(id).map_or(0, |set| set.annotations.len()))
}

/// The current file's cue points or chapters. Reactive.
fn cue_count(state: AppState) -> usize {
    let Some(idx) = state.library.current_index().get() else {
        return 0;
    };
    state
        .library
        .files()
        .with(|files| files.get(idx).map_or(0, |f| f.wav_markers.len()))
}

/// True when the current file is an M4A, whose markers are chapters.
/// Reactive.
pub fn chapters(state: AppState) -> bool {
    let Some(idx) = state.library.current_index().get() else {
        return false;
    };
    state.library.files().with(|files| {
        files
            .get(idx)
            .is_some_and(|f| f.audio.metadata.format == crate::types::AudioFormat::M4a)
    })
}

/// True when the method picked in the Calls tab has results for the
/// current file. Everything that the spectrogram draws for a method must count
/// here, or the user can't hide it. Reactive.
fn detections_available(state: AppState) -> bool {
    use crate::classifier::{Method, MethodFacts};
    let Some(file) = state.current_file_id_tracked() else {
        return false;
    };
    let calls = || {
        state.detected_on() == Some(file) && state.call_detection.detected().with(|d| !d.is_empty())
    };
    let has_run = |m: Method| {
        let key = crate::classifier::run_key(state, file, m);
        state
            .classifier
            .results()
            .with(|r| r.get(&key).is_some_and(|run| !run.windows.is_empty()))
    };
    match state.call_detection.method().get() {
        DetectionMethod::Off => false,
        DetectionMethod::Inbuilt => calls(),
        DetectionMethod::Combined => {
            calls()
                || has_run(Method::Bats)
                || has_run(Method::BirdNetV3)
                || crate::classifier::boxes::any_for(state, file)
                || !crate::classifier::noise_scan::noise_boxes(state).is_empty()
        }
        method => method.classifier().is_some_and(|m| {
            has_run(m)
                || (m.info().call_boxes && calls())
                || crate::classifier::boxes::any_for(state, file)
        }),
    }
}
