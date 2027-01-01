//! What each sidebar tab needs to know about the part it shows.
//!
//! A new tab about a part of the sound gets a line in [`needs`]. The bar at
//! the top of the sidebar then has the right menu for it.

use super::Kind;
use crate::audio::channel_layout::resolve;
use crate::audio::source::ChannelView;
use crate::power_spectrum::PeakRange;
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, RightSidebarTab};
use leptos::prelude::*;

/// The part a tab shows when the user has chosen none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auto {
    WholeFile,
    /// The selection or selected annotations, else the whole file.
    SelectedElseWhole,
    SelectedElseInView,
    /// The play position while the recording plays. For a picture that moves
    /// with the sound.
    PlayingElseSelectedElseInView,
}

/// The channels a tab can measure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channels {
    /// Any one channel, or channels averaged. The bar has a menu for them.
    Any,
    /// One channel as it is in the file. A mean of two has sample values that
    /// neither of them has.
    One,
    /// The left and the right one. For a recording with more than 2
    /// channels, what a stereo choice of the Ch menu plays left and right:
    /// the bar has a menu for those.
    LeftAndRight,
    /// What the detectors read (`channel_choice`): the mono mix, or for a
    /// recording with more than 2 channels the choice of the Ch menu.
    Detectors,
}

#[derive(Debug)]
pub struct Needs {
    /// The kinds of part it can show, in menu order.
    pub kinds: &'static [Kind],
    pub auto: Auto,
    pub channels: Channels,
    /// It can show the microphone's sound.
    pub microphone: bool,
    /// Seconds before the play position, or of the newest sound of the
    /// microphone, that it measures.
    pub moment_s: f64,
    /// The least samples of a moment.
    pub moment_samples: u64,
    /// The play position, and the microphone's newest sound, are measured
    /// this often.
    pub moment_every_ms: i32,
    /// Whether it measures only the frequencies of a part that has some.
    /// Tracked.
    pub uses_band: fn(AppState) -> bool,
    /// It lists results for the part, and measures nothing itself.
    pub lists: bool,
    /// It has something to show without a part too: with the microphone on,
    /// in a timeline, or with nothing open. The bar is left out then.
    pub works_without: bool,
    /// It has something to show of a zero-crossing file, about all of it. The
    /// bar is left out then.
    pub zero_crossing: bool,
}

const SPANS: &[Kind] = &[
    Kind::WholeFile,
    Kind::InView,
    Kind::Selection,
    Kind::Annotation,
    Kind::Pulse,
    Kind::Call,
    Kind::PlayPosition,
];

/// All but the play position: a moment is too short for these.
const LONGER_SPANS: &[Kind] = &[
    Kind::WholeFile,
    Kind::InView,
    Kind::Selection,
    Kind::Annotation,
    Kind::Pulse,
    Kind::Call,
];

static POWER_SPECTRUM: Needs = Needs {
    kinds: SPANS,
    auto: Auto::SelectedElseWhole,
    channels: Channels::Any,
    microphone: true,
    moment_s: 0.1,
    moment_samples: 16_384,
    moment_every_ms: 100,
    uses_band: |state| {
        let range = state.psd.peak_range().get();
        matches!(range, PeakRange::Auto | PeakRange::Part)
    },
    lists: false,
    works_without: false,
    zero_crossing: false,
};

static STEREO_IMAGE: Needs = Needs {
    kinds: SPANS,
    auto: Auto::PlayingElseSelectedElseInView,
    channels: Channels::LeftAndRight,
    microphone: true,
    moment_s: 0.05,
    moment_samples: 2_048,
    // The plot moves with the sound.
    moment_every_ms: 33,
    uses_band: |_| true,
    lists: false,
    works_without: false,
    zero_crossing: false,
};

static VOICE: Needs = Needs {
    kinds: &[
        Kind::WholeFile,
        Kind::InView,
        Kind::Selection,
        Kind::Annotation,
        Kind::Pulse,
        Kind::Call,
    ],
    auto: Auto::SelectedElseInView,
    channels: Channels::Any,
    microphone: false,
    moment_s: 0.0,
    moment_samples: 0,
    moment_every_ms: 100,
    uses_band: |_| false,
    lists: false,
    works_without: false,
    zero_crossing: false,
};

/// The Calls tab with the in-built detector, which measures the calls.
static BAT_CALLS: Needs = Needs {
    kinds: LONGER_SPANS,
    auto: Auto::SelectedElseInView,
    channels: Channels::Any,
    microphone: false,
    moment_s: 0.0,
    moment_samples: 0,
    moment_every_ms: 100,
    uses_band: |_| true,
    lists: false,
    works_without: false,
    zero_crossing: false,
};

static DATA_ANALYSIS: Needs = Needs {
    kinds: LONGER_SPANS,
    auto: Auto::WholeFile,
    channels: Channels::One,
    microphone: false,
    moment_s: 0.0,
    moment_samples: 0,
    moment_every_ms: 100,
    uses_band: |_| false,
    lists: false,
    works_without: false,
    zero_crossing: true,
};

/// The Calls tab with the other methods.
static CALL_DETECTION: Needs = Needs {
    kinds: &[
        Kind::WholeFile,
        Kind::InView,
        Kind::Selection,
        Kind::Annotation,
        Kind::Pulse,
    ],
    auto: Auto::WholeFile,
    channels: Channels::Detectors,
    microphone: false,
    moment_s: 0.0,
    moment_samples: 0,
    moment_every_ms: 100,
    uses_band: |_| false,
    lists: true,
    works_without: true,
    zero_crossing: true,
};

/// What the Calls tab needs to measure calls, whatever its method is now.
pub fn bat_calls() -> &'static Needs {
    &BAT_CALLS
}

/// What `tab` needs, or `None` for a tab that is not about a part of the
/// sound. Tracked: the Calls tab's depend on its method.
pub fn needs(state: AppState, tab: RightSidebarTab) -> Option<&'static Needs> {
    let method = || state.call_detection.method().get();
    match tab {
        RightSidebarTab::CallDetection if method() == DetectionMethod::Inbuilt => Some(&BAT_CALLS),
        RightSidebarTab::Psd => Some(&POWER_SPECTRUM),
        RightSidebarTab::StereoImage => Some(&STEREO_IMAGE),
        RightSidebarTab::Voice => Some(&VOICE),
        RightSidebarTab::Analysis => Some(&DATA_ANALYSIS),
        RightSidebarTab::CallDetection => Some(&CALL_DETECTION),
        RightSidebarTab::Metadata
        | RightSidebarTab::Selection
        | RightSidebarTab::Export
        | RightSidebarTab::LatentSpace
        | RightSidebarTab::LiveExplorer
        | RightSidebarTab::BatBook
        | RightSidebarTab::DebugLog => None,
    }
}

/// A choice of one channel of the file.
fn is_one(view: &ChannelView) -> bool {
    matches!(view, ChannelView::Channel(_))
}

/// A choice that is heard in stereo.
pub fn in_stereo(view: &ChannelView) -> bool {
    use ChannelView::{Pair, Stereo, StereoMix};
    matches!(view, Stereo | StereoMix | Pair(..))
}

impl Channels {
    /// From the bar's own choice and that of the Ch menu. `has`: the file has
    /// these channels.
    fn choose(
        self,
        own: Option<ChannelView>,
        same: ChannelView,
        has: impl Fn(ChannelView) -> bool,
    ) -> ChannelView {
        let own = own.filter(|&v| has(v));
        let either = |fits: fn(&ChannelView) -> bool| {
            own.filter(fits)
                .or(Some(same).filter(|v| has(*v) && fits(v)))
        };
        match self {
            Self::Any | Self::Detectors => own.unwrap_or(same),
            Self::One => either(is_one).unwrap_or(ChannelView::Channel(0)),
            Self::LeftAndRight => either(in_stereo).unwrap_or(ChannelView::StereoMix),
        }
    }
}

impl Needs {
    pub fn takes(&self, kind: Kind) -> bool {
        self.kinds.contains(&kind)
    }

    /// Samples of a moment at `rate`.
    pub fn moment(&self, rate: u32) -> u64 {
        ((self.moment_s * f64::from(rate)) as u64).max(self.moment_samples)
    }

    /// The channel choice to read. Tracked.
    pub fn view(&self, state: AppState) -> ChannelView {
        self.view_with(state, state.region.channels().get())
    }

    /// The one to read when the bar's choice is `own`. A choice that the open
    /// file doesn't have was made for another file, and counts as none.
    /// Tracked.
    pub fn view_with(&self, state: AppState, own: Option<ChannelView>) -> ChannelView {
        let same = state.viewmode.channel_view().get();
        let index = state.library.current_index().get();
        state.library.files().with(|files| {
            let Some(file) = index.and_then(|i| files.get(i)) else {
                return own.unwrap_or(same);
            };
            let source = &file.audio.source;
            if self.channels == Channels::Detectors {
                return source.measured_view(same);
            }
            let (count, layout) = (source.channel_count(), source.channel_layout());
            self.channels
                .choose(own, same, |v| resolve(v, count, layout.as_ref()) == v)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_can_show_what_it_chooses_itself() {
        for n in [
            &POWER_SPECTRUM,
            &STEREO_IMAGE,
            &VOICE,
            &BAT_CALLS,
            &DATA_ANALYSIS,
            &CALL_DETECTION,
        ] {
            let own: &[Kind] = match n.auto {
                Auto::WholeFile => &[Kind::WholeFile],
                Auto::SelectedElseWhole => &[Kind::Selection, Kind::WholeFile],
                Auto::SelectedElseInView => &[Kind::Selection, Kind::InView],
                Auto::PlayingElseSelectedElseInView => {
                    &[Kind::PlayPosition, Kind::Selection, Kind::InView]
                }
            };
            for &kind in own {
                assert!(n.takes(kind), "{n:?} {kind:?}");
            }
            assert_eq!(n.takes(Kind::PlayPosition), n.moment_s > 0.0, "{n:?}");
        }
    }

    #[test]
    fn channels_that_the_file_does_not_have_are_not_measured() {
        use ChannelView::{Channel, Difference, MonoMix, Stereo, StereoMix};
        let in_two = |v| resolve(v, 2, None) == v;
        // "Channel 4", chosen for a file with 4 channels.
        let four = Some(Channel(3));
        assert_eq!(Channels::One.choose(four, Stereo, in_two), Channel(0));
        assert_eq!(Channels::One.choose(four, Channel(1), in_two), Channel(1));
        assert_eq!(Channels::One.choose(None, Channel(3), in_two), Channel(0));
        assert_eq!(Channels::Any.choose(four, Channel(0), in_two), Channel(0));
        assert_eq!(
            Channels::LeftAndRight.choose(four, MonoMix, in_two),
            StereoMix
        );
        // Those it has are.
        assert_eq!(
            Channels::One.choose(Some(Channel(1)), Stereo, in_two),
            Channel(1)
        );
        assert_eq!(
            Channels::Any.choose(Some(Difference), Stereo, in_two),
            Difference
        );
        // A mix is not one channel.
        assert_eq!(
            Channels::One.choose(Some(MonoMix), Difference, in_two),
            Channel(0)
        );
    }
}
