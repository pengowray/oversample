//! The names and texts for parts of a sound, the same wherever they are shown.

use super::{Kind, Part, Why, Work};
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
    pub fn detail(self, touch: bool) -> Option<&'static str> {
        Some(match self {
            Self::Pulse if touch => "Newest while playing, or the one you tap in the spectrogram",
            Self::Pulse => "Newest while playing, or the one you click in the spectrogram",
            Self::Call => "From the Call detection tab",
            _ => return None,
        })
    }
}

impl Why {
    pub fn text(self) -> &'static str {
        match self {
            Self::NoRecording => "No recording is open.",
            Self::Timeline => "Not available for a timeline. Open one of its recordings.",
            Self::MicOn => "Not available while the mic is on.",
            Self::BeingSaved => crate::off::BEING_SAVED,
            Self::NothingRecorded => "Nothing is recorded yet.",
            Self::LookingForPulse => "Looking for a pulse\u{2026}",
            Self::NoPulse => "No pulse within 1\u{a0}s of the play position.",
            Self::NotSearched => crate::off::CALLS_NOT_SEARCHED,
            Self::NoCall => crate::off::NO_CALLS,
            Self::ZeroCrossing => "Not available for a zero-crossing file: it has no waveform.",
        }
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
        // Narrower than this, both ends can be the same with 1 decimal.
        let decimals = if hi - lo < 1000.0 { 2 } else { 1 };
        all.push(khz_range(lo as i64, hi as i64, decimals));
    }
    // A line may end with the dot, not begin with it.
    all.join("\u{a0}\u{b7} ")
}

/// How far the measurement of a part is that is not done: "42.0s measured".
/// Or that the part can't be measured.
pub fn so_far(part: &Part, work: Work) -> Option<String> {
    let samples = match work {
        Work::Failed => return Some("Couldn't read the audio".to_string()),
        Work::Measuring(0) => return Some("Measuring\u{2026}".to_string()),
        Work::Measuring(n) | Work::Paused(n) => n,
        Work::None | Work::Done => return None,
    };
    let secs = samples as f64 / part.sound.rate();
    Some(format!("{} measured", format_duration_compact(secs)))
}

/// Why a tab shows its own choice although the user has chosen `kind`.
/// `takes`: the tab can show that kind.
pub fn why_auto(kind: Kind, takes: bool) -> String {
    match kind {
        _ if !takes => format!("\"{}\" is not available in this tab", kind.label()),
        Kind::Annotation => "No annotation selected".to_string(),
        _ => "No area selected".to_string(),
    }
}
