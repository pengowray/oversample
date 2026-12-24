//! The names and texts for parts of a sound, the same wherever they are shown.

use super::{Found, Kind, Part, Why, Work};
use crate::components::icons::Icon;
use crate::format_time::{format_duration_compact, format_time_display, format_time_range};
use crate::format_units::khz_range;

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::WholeFile => "Whole file",
            Self::InView => "In view",
            Self::Selection => "Selection",
            Self::Annotation => "Annotation",
            Self::Pulse => "Pulse",
            Self::Call => "Detected call",
            Self::PlayPosition => "Play position",
            Self::Microphone => "Microphone",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::WholeFile => Icon::Wave,
            Self::InView => Icon::Window,
            Self::Selection => Icon::Select,
            Self::Annotation => Icon::Flag,
            Self::Pulse => Icon::Pulse,
            Self::Call => Icon::Bat,
            Self::PlayPosition => Icon::Play,
            Self::Microphone => Icon::Mic,
        }
    }

    /// The end of the class names that give it its colour (`style.css`,
    /// `.part-selection` and so on): that of its marks in the main view.
    pub fn class(self) -> &'static str {
        match self {
            Self::WholeFile => "part-whole",
            Self::InView => "part-view",
            Self::Selection => "part-selection",
            Self::Annotation => "part-annotation",
            Self::Pulse => "part-pulse",
            Self::Call => "part-call",
            Self::PlayPosition | Self::Microphone => "part-play",
        }
    }

    /// What the menu says under a kind whose name does not say it.
    pub fn detail(self) -> Option<&'static str> {
        Some(match self {
            Self::Pulse => "Newest while playing, or the one you click",
            Self::Call => "From the Call detection tab",
            _ => return None,
        })
    }
}

impl Why {
    pub fn text(self, touch: bool) -> &'static str {
        match self {
            Self::NoRecording => "No recording is open.",
            Self::Timeline => "Not available for a timeline. Open one of its recordings.",
            Self::MicOn => "Not available while the mic is on.",
            Self::BeingSaved => crate::off::BEING_SAVED,
            Self::LookingForPulse => "Looking for a pulse\u{2026}",
            Self::NoPulse if touch => "No pulse found here. Tap a pulse in the spectrogram.",
            Self::NoPulse => "No pulse found here. Click a pulse in the spectrogram.",
            Self::NoCall => "No detected calls. Find them in the Call detection tab.",
        }
    }
}

/// "Selection (auto)", "Whole file"
pub fn name(found: &Found) -> String {
    let label = found.part.kind.label();
    if found.auto && found.part.kind != Kind::Microphone {
        format!("{label} (auto)")
    } else {
        label.to_string()
    }
}

/// Decimals for times of a part of this length, seconds.
fn precision(len_s: f64) -> u8 {
    if len_s < 10.0 {
        3
    } else {
        1
    }
}

/// "1.250–2.900s", or for the whole file its length.
pub fn times(part: &Part) -> String {
    let (from, to) = part.secs();
    match part.kind {
        Kind::WholeFile => format_duration_compact(to),
        Kind::Microphone => format!("Newest {}", length(part.len_secs())),
        _ => format_time_range(from, to, precision(to - from)),
    }
}

/// "4.2 ms", "1.650s"
pub fn length(s: f64) -> String {
    if s < 0.1 {
        format!("{:.1}\u{a0}ms", s * 1000.0)
    } else {
        format_time_display(s, precision(s).min(2))
    }
}

/// The facts under the part's name: its times, length and frequencies.
/// `uses_band`: the tab measures those frequencies only.
pub fn facts(part: &Part, uses_band: bool) -> String {
    let mut all = vec![times(part)];
    if !matches!(part.kind, Kind::WholeFile | Kind::Microphone) {
        all.push(length(part.len_secs()));
    }
    if let Some((lo, hi)) = part.band.filter(|_| uses_band) {
        all.push(khz_range(lo as i64, hi as i64, 1));
    }
    all.join(" \u{b7} ")
}

/// What is measured so far of a part that is not done: "First 42.0s of
/// 2m10s". Or that it can't be measured.
pub fn so_far(part: &Part, work: Work) -> Option<String> {
    let samples = match work {
        Work::Failed => return Some("Couldn't read the audio".to_string()),
        Work::Measuring(n) | Work::Paused(n) if n > 0 => n,
        _ => return None,
    };
    let rate = part.sound.rate();
    Some(format!(
        "First {} of {}",
        format_duration_compact(samples as f64 / rate),
        format_duration_compact(part.len_secs())
    ))
}
