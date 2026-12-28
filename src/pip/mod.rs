//! Picture-in-picture boxes: small floating boxes over the main view, each
//! with its own picture of the sound at one moment ([`focus`]). They are
//! switched on and off in the Layers menu (`components::pip::PipMenu`) and
//! closed with their own close button.
//!
//! They are not `crate::overlays`: an overlay is marks on the spectrogram
//! from data the app has, listed only when there is something to draw. A box
//! is always offered.

pub mod focus;
pub mod place;
pub mod scale;

use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// The part of the main view that the pulse box shows enlarged: its seconds
/// there, and Hz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marked {
    pub from_s: f64,
    pub to_s: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
}

/// Every box, in menu order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PipBox {
    /// The newest pulse, enlarged, beside the Bat book's typical call.
    Pulse,
    /// Level against frequency at the play position.
    Spectrum,
    /// Where BirdNET places the last 3 s of sound among its species.
    Map,
    /// First against second formant of a voice.
    Formants,
    /// Lines that move with the kind of sound BirdNET+ V3.0 hears.
    Drawing,
    /// Plants in water that grow and move with the sound.
    Garden,
    /// The birds that the live mic heard (`crate::birds_heard`).
    Birds,
}

/// The drawings of the Line drawing box (`js/line-styles.js`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineStyle {
    /// Rings for what the model takes the sound for, and Traces for the sound
    /// itself, one above or beside the other.
    #[default]
    RingsTraces,
    /// A ring for each 1/3 s, the newest in the middle.
    Rings,
    /// Spectra one behind the other, the newest in front.
    Traces,
    /// The lines, slides and clicks of the last 3 s, as the model's 2nd stage
    /// has them.
    Strokes,
    /// The waveform against itself, as on an oscilloscope in XY mode.
    Scope,
}

impl LineStyle {
    pub const ALL: [LineStyle; 5] = [
        Self::RingsTraces,
        Self::Rings,
        Self::Traces,
        Self::Strokes,
        Self::Scope,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::RingsTraces => "Rings + Traces",
            Self::Rings => "Rings",
            Self::Traces => "Traces",
            Self::Strokes => "Strokes",
            Self::Scope => "Scope",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::RingsTraces => "rings-traces",
            Self::Rings => "rings",
            Self::Traces => "traces",
            Self::Strokes => "strokes",
            Self::Scope => "scope",
        }
    }

    pub fn from_key(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|l| l.key() == s)
            .unwrap_or_default()
    }
}

/// A part of the line drawings that the box's Show menu turns on and off. The
/// line of the moment itself is always there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinePart {
    /// In Strokes: the strokes of each kind, with their particles.
    Rising,
    Falling,
    Level,
    Click,
    /// The lines of the moments before.
    Older,
    /// The shapes of the uncommon sounds.
    Shapes,
    /// Harmonics, pulses, noise and starts, from the model's 4th stage.
    Textures,
    /// The sound's own frequencies or samples: a long line for a tone, loose
    /// pieces for noise.
    ToneOrNoise,
    /// The colours of the frequency flags on the strongest frequencies.
    FlagColours,
    /// The strokes over the traces, from the 2nd stage.
    NoteLines,
    Particles,
    /// A dot for each sudden sound, in the region of rain.
    RainDots,
    /// The line fades in the silence between calls, more the larger the share
    /// of the region of calls.
    CallGaps,
    /// The rings swell with the beat of music, and with 2 to 8 even sounds a second.
    Beats,
    /// The notes that the note network hears (`crate::sound_models`).
    Played,
}

impl LinePart {
    pub const ALL: [LinePart; 15] = [
        Self::Rising,
        Self::Falling,
        Self::Level,
        Self::Click,
        Self::Older,
        Self::Shapes,
        Self::Textures,
        Self::ToneOrNoise,
        Self::FlagColours,
        Self::NoteLines,
        Self::Particles,
        Self::RainDots,
        Self::CallGaps,
        Self::Beats,
        Self::Played,
    ];

    /// The part's name in js/line-*.js, in the stored setting and in
    /// scenes.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Rising => "up",
            Self::Falling => "down",
            Self::Level => "level",
            Self::Click => "click",
            Self::Older => "older",
            Self::Shapes => "shapes",
            Self::Textures => "textures",
            Self::ToneOrNoise => "tone",
            Self::FlagColours => "flags",
            Self::NoteLines => "notes",
            Self::Particles => "particles",
            Self::RainDots => "rain",
            Self::CallGaps => "gaps",
            Self::Beats => "beats",
            Self::Played => "played",
        }
    }

    /// Whether drawings of this style have the part.
    pub fn is_in(self, style: LineStyle) -> bool {
        use LineStyle::*;
        match self {
            Self::Rising | Self::Falling | Self::Level | Self::Click => style == Strokes,
            Self::Older | Self::Shapes | Self::RainDots | Self::ToneOrNoise | Self::FlagColours => {
                style != Strokes
            }
            Self::Textures | Self::Particles | Self::Played => style != Scope,
            Self::NoteLines => matches!(style, RingsTraces | Traces),
            Self::CallGaps => matches!(style, RingsTraces | Rings | Scope),
            Self::Beats => matches!(style, RingsTraces | Rings),
        }
    }

    pub fn of(style: LineStyle) -> impl Iterator<Item = LinePart> {
        Self::ALL.into_iter().filter(move |p| p.is_in(style))
    }
}

/// The parts that are turned off, in all styles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinePartsOff(u16);

impl LinePartsOff {
    pub fn has(self, part: LinePart) -> bool {
        self.0 & (1 << part as u16) != 0
    }

    pub fn with(self, part: LinePart, off: bool) -> Self {
        let bit = 1 << part as u16;
        Self(if off { self.0 | bit } else { self.0 & !bit })
    }

    pub fn iter(self) -> impl Iterator<Item = LinePart> {
        LinePart::ALL.into_iter().filter(move |p| self.has(*p))
    }

    /// The parts' keys with spaces between them, for the script and the stored
    /// setting.
    pub fn text(self) -> String {
        self.iter().map(LinePart::key).collect::<Vec<_>>().join(" ")
    }

    pub fn from_text(s: &str) -> Self {
        LinePart::ALL
            .into_iter()
            .filter(|p| s.split(' ').any(|k| k == p.key()))
            .collect()
    }
}

impl FromIterator<LinePart> for LinePartsOff {
    fn from_iter<I: IntoIterator<Item = LinePart>>(parts: I) -> Self {
        parts
            .into_iter()
            .fold(Self::default(), |off, p| off.with(p, true))
    }
}

impl PipBox {
    pub const ALL: [PipBox; 7] = [
        PipBox::Pulse,
        PipBox::Spectrum,
        PipBox::Formants,
        PipBox::Map,
        PipBox::Drawing,
        PipBox::Garden,
        PipBox::Birds,
    ];

    /// The box's place in `PipPlaces`.
    pub fn index(self) -> usize {
        self as usize
    }

    /// The box's name in saved places and in the page.
    pub fn key(self) -> &'static str {
        match self {
            PipBox::Pulse => "pulse",
            PipBox::Spectrum => "spectrum",
            PipBox::Map => "map",
            PipBox::Formants => "formants",
            PipBox::Drawing => "drawing",
            PipBox::Garden => "garden",
            PipBox::Birds => "birds",
        }
    }

    /// Whether the Layers menu lists the box. Phones don't have the Garden yet: its
    /// speed has not been measured there. Reactive.
    pub fn offered(self, state: AppState) -> bool {
        self != PipBox::Garden || !state.status.is_mobile().get()
    }

    /// Whether the box is switched on. Reactive.
    pub fn shown(self, state: AppState) -> bool {
        match self {
            PipBox::Pulse => state.viewmode.pip_pulse().get(),
            PipBox::Spectrum => state.viewmode.pip_spectrum().get(),
            PipBox::Map => state.viewmode.pip_map().get(),
            PipBox::Formants => state.viewmode.pip_formants().get(),
            PipBox::Drawing => state.viewmode.pip_drawing().get(),
            PipBox::Garden => state.viewmode.pip_garden().get() && self.offered(state),
            PipBox::Birds => state.viewmode.pip_birds().get(),
        }
    }

    pub fn set_shown(self, state: AppState, on: bool) {
        match self {
            PipBox::Pulse => {
                state.viewmode.pip_pulse().set(on);
                settings::set_bool(keys::PIP_PULSE, on);
            }
            PipBox::Spectrum => {
                state.viewmode.pip_spectrum().set(on);
                settings::set_bool(keys::PIP_SPECTRUM, on);
            }
            PipBox::Map => {
                state.viewmode.pip_map().set(on);
                settings::set_bool(keys::PIP_MAP, on);
            }
            PipBox::Formants => {
                state.viewmode.pip_formants().set(on);
                settings::set_bool(keys::PIP_FORMANTS, on);
            }
            PipBox::Drawing => {
                state.viewmode.pip_drawing().set(on);
                settings::set_bool(keys::PIP_DRAWING, on);
            }
            PipBox::Garden => {
                state.viewmode.pip_garden().set(on);
                settings::set_bool(keys::PIP_GARDEN, on);
            }
            PipBox::Birds => {
                state.viewmode.pip_birds().set(on);
                settings::set_bool(keys::PIP_BIRDS, on);
            }
        }
    }
}
