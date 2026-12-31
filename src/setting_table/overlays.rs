//! Inventory 2.2: the overlays and the settings of what they draw.

use super::{plain, Entry, Role, Stage, Typed, Unit};
use crate::bat_book::call_sketch::{FormKey, FormKind};
use crate::bat_book::types::{BatBookMode, BatBookRegion};
use crate::classifier::method_info::MethodFacts;
use crate::classifier::strips::StripSpecies;
use crate::classifier::Method;
use crate::settings::keys;
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod};
use crate::voice::VoiceSettings;
use leptos::prelude::*;

/// One of the Voice tab's settings (`voice.settings`).
macro_rules! voice_part {
    ($part:ident, $sample:expr) => {
        Typed {
            get: |s: AppState| s.voice.settings().get_untracked().$part,
            set: |s: AppState, v| s.voice.settings().update(|x| x.$part = v),
            default: || VoiceSettings::default().$part,
            sample: || $sample,
        }
    };
}

pub(super) fn entries() -> Vec<Entry> {
    vec![
        Entry::new(
            "overlays.annotations",
            "Annotations",
            // Inventory 5.1 step 4: hiding annotations clears the annotation
            // selection, which can take an annotation band off the HFR band,
            // so this comes before the band.
            Stage::Selections,
            // Through `Overlay::set_shown`, as the Layers menu does: hiding
            // annotations also clears the annotation selection and any edit
            // (inventory 4.10). A raw write would leave a selected annotation
            // hidden, which Delete would still remove. Showing them again
            // does not bring the selection back; the selection is not a
            // setting.
            Typed {
                get: |s| s.annotations.visible().get_untracked(),
                set: |s, on: bool| crate::overlays::Overlay::Annotations.set_shown(s, on),
                default: || true,
                sample: || false,
            },
        ),
        Entry::new(
            "overlays.cue_points",
            "Cue points or Chapters",
            Stage::Overlays,
            plain!(annotations.cues_shown, true, false),
        ),
        Entry::new(
            "overlays.detections",
            "Call detection results",
            Stage::Overlays,
            // `None` until the user uses the switch: each method then has its
            // own default (`AppState::boxes_on`).
            plain!(call_detection.boxes_shown, None, Some(true)),
        ),
        Entry::new(
            "overlays.detections.method",
            "Call detection method",
            Stage::Overlays,
            // BirdNET as the sample: picking it starts nothing. The in-built
            // detector runs on its own when picked.
            plain!(
                call_detection.method,
                DetectionMethod::BirdNetV3,
                DetectionMethod::BirdNet
            ),
        ),
        Entry::new(
            "overlays.detections.min_confidence_birdnet",
            "Minimum confidence (BirdNET and BattyBirdNET)",
            Stage::Overlays,
            plain!(
                call_detection.min_confidence,
                Method::BirdNet.info().default_min_confidence,
                0.55
            ),
        ),
        Entry::new(
            "overlays.detections.min_confidence_perch",
            "Minimum confidence (Perch)",
            Stage::Overlays,
            plain!(
                call_detection.perch_min_confidence,
                Method::Perch.info().default_min_confidence,
                0.55
            ),
        ),
        Entry::new(
            "overlays.detections.min_confidence_v3",
            "Minimum confidence (BirdNET+ V3.0)",
            Stage::Overlays,
            plain!(
                call_detection.v3_min_confidence,
                Method::BirdNetV3.info().default_min_confidence,
                0.55
            ),
        ),
        Entry::new(
            "overlays.detections.min_box_confidence",
            "Minimum box confidence",
            Stage::Overlays,
            plain!(call_detection.box_min_confidence, 0.3_f32, 0.5),
        ),
        Entry::new(
            "overlays.detections.box_per_call",
            "One box per: Call, Phrase",
            Stage::Overlays,
            plain!(call_detection.box_calls, false, true),
        ),
        Entry::new(
            "overlays.strips.species",
            "Score strips",
            Stage::Overlays,
            plain!(
                call_detection.strip_species,
                Vec::new(),
                vec![StripSpecies {
                    method: Method::BirdNet,
                    scientific: "Pipistrellus pipistrellus".to_string(),
                }]
            ),
        )
        .stored(keys::SCORE_STRIPS),
        Entry::new(
            "overlays.strips.hidden",
            "Score strips removed by the user",
            Stage::Overlays,
            plain!(
                call_detection.strip_hidden,
                Vec::new(),
                vec![StripSpecies {
                    method: Method::BirdNet,
                    scientific: "Nyctalus noctula".to_string(),
                }]
            ),
        )
        .stored(keys::SCORE_STRIPS)
        .role(Role::Companion),
        Entry::new(
            "overlays.strips.components",
            "Score strips: principal components",
            Stage::Overlays,
            plain!(call_detection.strip_components, Vec::new(), vec![0_usize]),
        )
        .stored(keys::SCORE_STRIPS),
        Entry::new(
            "overlays.strips.sound_groups",
            "Sound groups",
            Stage::Overlays,
            plain!(call_detection.sound_groups, false, true),
        )
        .stored(keys::SCORE_STRIPS),
        Entry::new(
            "overlays.strips.sound_group_count",
            "Sound groups: number of groups",
            Stage::Overlays,
            plain!(
                call_detection.sound_group_count,
                crate::classifier::sound_groups::DEFAULT_GROUPS,
                4
            ),
        )
        .stored(keys::SCORE_STRIPS),
        Entry::new(
            "overlays.low_gain",
            "Low-gain ADC",
            Stage::Overlays,
            plain!(viewmode.low_gain_shown, true, false),
        ),
        Entry::new(
            "overlays.call_figures",
            "Call measurements",
            Stage::Overlays,
            plain!(call_figures.show_on_spectrogram, false, true),
        ),
        Entry::new(
            "overlays.voice",
            "Pitch and formants",
            Stage::Overlays,
            plain!(voice.show_on_spectrogram, false, true),
        ),
        Entry::new(
            "overlays.voice.formants_up_to",
            "Voice: Formants up to",
            Stage::Overlays,
            voice_part!(formants_up_to_hz, Some(8000.0)),
        )
        .stored(keys::VOICE_SETTINGS)
        .unit(Unit::RecordingHz),
        Entry::new(
            "overlays.voice.pitch_hz",
            "Voice: Look for pitch",
            Stage::Overlays,
            voice_part!(pitch_hz, (500.0, 4000.0)),
        )
        .stored(keys::VOICE_SETTINGS)
        .unit(Unit::RecordingHz),
        Entry::new(
            "overlays.voice.min_pause_s",
            "Voice: Shortest pause",
            Stage::Overlays,
            voice_part!(min_pause_s, 0.05),
        )
        .stored(keys::VOICE_SETTINGS)
        .unit(Unit::RecordingSecs),
        Entry::new(
            "overlays.notch_bands",
            "Notch filter bands",
            Stage::Overlays,
            plain!(notch.shown, true, false),
        ),
        Entry::new(
            "overlays.notes",
            "Music notes",
            Stage::Overlays,
            plain!(chroma.notes, true, false),
        ),
        Entry::new(
            "overlays.loudest_line",
            "Loudest-frequency line",
            Stage::Overlays,
            plain!(spect.loudest_freq_line, false, true),
        ),
        Entry::new(
            "overlays.bat_book",
            "Bat book",
            Stage::Overlays,
            // A raw write. The switch's handler (`bat_book_menu::set_open`)
            // also opens the species menu when no species is chosen
            // (inventory 4.10), and applying settings must not open menus.
            plain!(bat_book.open, false, true),
        ),
        Entry::new(
            "overlays.bat_book.region",
            "Bat book: Region",
            Stage::Overlays,
            plain!(
                bat_book.mode,
                BatBookMode::Auto,
                BatBookMode::Manual(BatBookRegion::Europe)
            ),
        )
        .stored(keys::BAT_BOOK_MODE)
        .role(Role::OutsideScenes),
        Entry::new(
            "overlays.bat_book.call_form",
            "Bat book: Kind of call",
            Stage::Overlays,
            plain!(
                bat_book.call_form,
                FormKey::default(),
                FormKey {
                    kind: FormKind::Approach,
                    label: None,
                }
            ),
        ),
    ]
}
