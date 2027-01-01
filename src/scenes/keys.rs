//! The keys of a scene's `show` and `hear`: for each, the settings it holds
//! (keys of `crate::setting_table`), the control on the View and Hear bars
//! that changes it, and how its value is written and read.
//!
//! The key names and values are file format. They come from
//! `docs/settings-inventory.md` and must not change.
//!
//! Fields are read in this order. Some depend on an earlier one:
//! `hear.factor` on `hear.mode`, `hear.gain.db` on `hear.hfr`,
//! `show.detections.min_confidence` on `show.detections.method`.

use super::codec::Recording;
use crate::setting_table::Snapshot;
use std::sync::OnceLock;
use yaml_serde::Value as Yaml;

mod hear;
mod overlays;
mod parts;
mod show;

/// A control on the View and Hear bars, in the order they stand there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Control {
    View,
    ThreeD,
    Xform,
    BatBook,
    Overlays,
    Hfr,
    Mode,
    Pass,
    Gain,
    Noise,
    Channels,
}

impl Control {
    /// Its name on screen, for "Gain change not saved."
    pub fn name(self) -> &'static str {
        match self {
            Control::View => "View",
            Control::ThreeD => "3D",
            Control::Xform => "XForm",
            Control::BatBook => "Bat book",
            Control::Overlays => "Layers",
            Control::Hfr => "HFR",
            Control::Mode => "Mode",
            Control::Pass => "PASS",
            Control::Gain => "Gain",
            Control::Noise => "Noise",
            Control::Channels => "Ch",
        }
    }

    /// Its word in the `data-scene-changed` attribute, which `style.css`
    /// uses to outline it.
    pub fn css(self) -> &'static str {
        match self {
            Control::View => "view",
            Control::ThreeD => "three-d",
            Control::Xform => "xform",
            Control::BatBook => "bat-book",
            Control::Overlays => "overlays",
            Control::Hfr => "hfr",
            Control::Mode => "mode",
            Control::Pass => "pass",
            Control::Gain => "gain",
            Control::Noise => "noise",
            Control::Channels => "channels",
        }
    }
}

type Write = Box<dyn Fn(&Snapshot, Recording) -> Option<Yaml> + Send + Sync>;
type Read = Box<dyn Fn(&Yaml, &mut Snapshot) -> Result<(), String> + Send + Sync>;

/// One key of a scene.
pub struct Field {
    /// "show.three_d.tilt_deg"
    pub path: &'static str,
    /// The settings it reads and writes.
    pub entries: Vec<&'static str>,
    /// `None` for a setting changed only in the Settings window or on the
    /// overview strip.
    pub control: Option<Control>,
    /// Its numbers are Hz of the recording, which a time-expansion
    /// correction converts.
    pub recording_hz: bool,
    /// The value for these settings, or `None` when the key does not apply.
    pub write: Write,
    /// Puts a value read from a file into the settings.
    pub read: Read,
}

pub fn fields() -> &'static [Field] {
    static FIELDS: OnceLock<Vec<Field>> = OnceLock::new();
    FIELDS.get_or_init(|| show::fields().into_iter().chain(hear::fields()).collect())
}

/// Settings that hold the scene's position, with their key. The position is
/// not a change to the scene (`super::position`).
pub const POSITION: &[(&str, &str)] = &[
    ("view.zoom", "show.time_secs"),
    ("view.scroll_secs", "show.time_secs"),
    ("play.selection", "range"),
];

const EXPORT: &str =
    "an export's own setting: it belongs to an export action, not to `show` or `hear`";

/// Settings with no key in this version, and why.
pub const LEFT_OUT: &[(&str, &str)] = &[
    ("export.format", EXPORT),
    ("export.wav_depth", EXPORT),
    ("export.normalize", EXPORT),
    ("export.video_view", EXPORT),
    ("export.video_annotations", EXPORT),
    ("export.video_freq_range", EXPORT),
    ("export.video_resolution", EXPORT),
    ("export.video_fps", EXPORT),
    ("export.video_3d", EXPORT),
    ("export.video_wave_below", EXPORT),
    ("export.video_pip", EXPORT),
    ("export.video_formants", EXPORT),
    ("export.video_calls", EXPORT),
    ("export.video_codec", EXPORT),
    ("export.video_audio_codec", EXPORT),
];
