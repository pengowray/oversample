//! The keys of `show`: `docs/settings-inventory.md` 2.1 and 2.2.

use super::parts::{choice, field, float, float32, from_name, name_of, or_auto, set, switch};
use super::{Control, Field};
use crate::abstract_view::Hears;
use crate::canvas::spectrogram_renderer::Colormap;
use crate::dsp::resonators::{ResonatorAlphaMode, ResonatorHybridMode, ResonatorLayout};
use crate::pip::{LinePart, LinePartsOff, LineStyle};
use crate::scenes::codec::{num, number, pair, read};
use crate::state::*;
use crate::types::FlowColorScheme;
use yaml_serde::Value as Yaml;

const VIEW: Option<Control> = Some(Control::View);
const THREE_D: Option<Control> = Some(Control::ThreeD);
const XFORM: Option<Control> = Some(Control::Xform);
const OVERLAYS: Option<Control> = Some(Control::Overlays);

const COLORS: &[(Colormap, &str)] = &[
    (Colormap::Viridis, "viridis"),
    (Colormap::Inferno, "inferno"),
    (Colormap::Magma, "magma"),
    (Colormap::Plasma, "plasma"),
    (Colormap::Cividis, "cividis"),
    (Colormap::Turbo, "turbo"),
    (Colormap::Greyscale, "greyscale"),
];

const XFORM_ROW: &[(DisplayFilterMode, &str)] = &[
    (DisplayFilterMode::Same, "as_heard"),
    (DisplayFilterMode::Off, "none"),
    (DisplayFilterMode::Auto, "auto"),
    (DisplayFilterMode::Custom, "custom"),
];

/// The rates in the XForm menu's "Custom resampling rate".
const RESAMPLING_HZ: [u32; 4] = [44_100, 48_000, 96_000, 192_000];

const FFT_WORDS: &[(FftMode, &str)] = &[
    (FftMode::TwoSize, "dual"),
    (FftMode::AdaptiveXS, "adaptive_xs"),
    (FftMode::AdaptiveS, "adaptive_s"),
    (FftMode::AdaptiveM, "adaptive_m"),
    (FftMode::AdaptiveL, "adaptive_l"),
];

const BINS_WORDS: &[(ResonatorFftMode, &str)] = &[
    (
        ResonatorFftMode::Adaptive(ResonatorDensity::Full),
        "adaptive",
    ),
    (
        ResonatorFftMode::Adaptive(ResonatorDensity::Half),
        "adaptive_50",
    ),
    (
        ResonatorFftMode::Adaptive(ResonatorDensity::Quarter),
        "adaptive_25",
    ),
];

/// The FFT sizes behind the numbers of bins in the Resonators menu: 33 bins
/// is an FFT of 64.
const RESONATOR_SIZES: [usize; 5] = [64, 128, 256, 512, 1024];

pub(super) fn fields() -> Vec<Field> {
    let mut out = picture();
    out.extend(other_views());
    out.extend(xform());
    out.extend(super::overlays::fields());
    out
}

fn picture() -> Vec<Field> {
    vec![
        choice(
            "show.view",
            "view.main_view",
            VIEW,
            &[
                (MainView::Spectrogram, "spectrogram"),
                (MainView::Waveform, "waveform"),
                (MainView::ZcChart, "dots"),
                (MainView::Abstract, "abstract"),
                (MainView::Flow, "flow"),
                (MainView::Chromagram, "chromagram"),
                (MainView::Resonators, "resonators"),
            ],
        ),
        freq_hz(),
        switch("show.follow_playhead", "view.follow_cursor", None),
        choice(
            "show.playhead",
            "view.playhead_position",
            None,
            &[
                (PlayheadPosition::Left, "left"),
                (PlayheadPosition::Centre, "centre"),
                (PlayheadPosition::Right, "right"),
            ],
        ),
        switch("show.clock_time", "view.clock_time", None),
        choice("show.colors", "view.colormap", None, COLORS),
        choice("show.colors_hfr", "view.colormap_hfr", None, COLORS),
        // XForm holds the Gain at 0 while its own Gain row is off.
        float32("show.gain_db", "view.gain_db", VIEW, (-40.0, 40.0)).when(|s| {
            !(read::<bool>(s, "view.xform.on")
                && read::<DisplayFilterMode>(s, "view.xform.gain") == DisplayFilterMode::Off)
        }),
        or_auto(
            "view.range_auto",
            float32("show.range_db", "view.range_db", VIEW, (20.0, 170.0)),
        ),
        float32("show.contrast", "view.contrast", VIEW, (0.2, 3.0)),
        fft(),
        choice(
            "show.freq_flags",
            "view.freq_flags",
            None,
            &[
                (ShieldStyle::Solid, "solid"),
                (ShieldStyle::Resistor, "resistor"),
                (ShieldStyle::Off, "none"),
            ],
        ),
        choice(
            "show.smear",
            "view.smear",
            VIEW,
            &[
                (SmearShown::Plain, "plain"),
                (SmearShown::Rose, "rose"),
                (SmearShown::Smooth, "smooth"),
            ],
        ),
        switch("show.three_d.enabled", "view.three_d", THREE_D),
        float(
            "show.three_d.tilt_deg",
            "view.three_d_tilt_deg",
            THREE_D,
            (20.0, 70.0),
        ),
        float(
            "show.three_d.height_pct",
            "view.three_d_height_pct",
            THREE_D,
            (5.0, 80.0),
        ),
        float(
            "show.three_d.see_through_pct",
            "view.three_d_see_through_pct",
            THREE_D,
            (0.0, 100.0),
        ),
        float(
            "show.three_d.front_opacity_pct",
            "view.three_d_front_opacity_pct",
            THREE_D,
            (0.0, 90.0),
        ),
        choice(
            "show.overview",
            "view.overview",
            None,
            &[
                (OverviewView::Spectrogram, "spectrogram"),
                (OverviewView::Waveform, "waveform"),
            ],
        ),
        choice(
            "show.wave.mode",
            "view.wave.mode",
            VIEW,
            &[
                (WaveformView::Simple, "simple"),
                (WaveformView::Frequency, "band"),
                (WaveformView::Triple, "triple"),
                (WaveformView::Lanes, "stacked"),
            ],
        ),
        switch("show.wave.overlay_lr", "view.wave.overlay_lr", VIEW),
        switch("show.wave.same_gain", "view.wave.same_gain", VIEW),
        or_auto(
            "view.wave.gain_auto",
            float(
                "show.wave.gain_db",
                "view.wave.gain_db",
                VIEW,
                (-12.0, 60.0),
            ),
        ),
        switch("show.wave.below.enabled", "view.wave_below", VIEW),
        float(
            "show.wave.below.height_pct",
            "view.wave_below_height_pct",
            VIEW,
            (10.0, 75.0),
        ),
        switch(
            "show.picture_in_picture.pulse_close_up",
            "view.pip.pulse",
            OVERLAYS,
        ),
        switch(
            "show.picture_in_picture.power_spectrum",
            "view.pip.spectrum",
            OVERLAYS,
        ),
        switch(
            "show.picture_in_picture.formants",
            "view.pip.formants",
            OVERLAYS,
        ),
        switch(
            "show.picture_in_picture.latent_space",
            "view.pip.map",
            OVERLAYS,
        ),
        switch(
            "show.picture_in_picture.line_drawing",
            "view.pip.drawing",
            OVERLAYS,
        ),
        switch(
            "show.picture_in_picture.garden",
            "view.pip.garden",
            OVERLAYS,
        ),
        choice(
            "show.picture_in_picture.line_drawing_style",
            "view.pip.drawing_style",
            OVERLAYS,
            &[
                (LineStyle::RingsTraces, "rings_and_traces"),
                (LineStyle::Rings, "rings"),
                (LineStyle::Traces, "traces"),
                (LineStyle::Strokes, "strokes"),
                (LineStyle::Scope, "scope"),
            ],
        ),
        line_drawing_hidden(),
        line_drawing_added(),
        choice(
            "show.picture_in_picture.typical_call",
            "view.pip.call_on_pulse",
            OVERLAYS,
            &[(false, "beside"), (true, "on_top")],
        ),
    ]
}

const DRAWING_OFF: &str = "view.pip.drawing_off";

/// The parts of the line drawings that came after v0.5.605. Scenes from before
/// them can have a list in `line_drawing_hidden`, which can't name them, so they
/// are in a list of their own: the ones that are turned on.
const ADDED: &[(LinePart, &str)] = &[
    (LinePart::ToneOrNoise, "tone_or_noise"),
    (LinePart::FlagColours, "frequency_colours"),
    (LinePart::Played, "notes"),
];

/// The parts of the line drawings that are turned off, as a list of words,
/// without the ones in `ADDED`.
fn line_drawing_hidden() -> Field {
    const NAMES: &[(LinePart, &str)] = &[
        (LinePart::Rising, "rising"),
        (LinePart::Falling, "falling"),
        (LinePart::Level, "level"),
        (LinePart::Click, "clicks"),
        (LinePart::Older, "older_lines"),
        (LinePart::Shapes, "shapes"),
        (LinePart::Textures, "textures"),
        (LinePart::NoteLines, "note_lines"),
        (LinePart::Particles, "particles"),
        (LinePart::RainDots, "rain_dots"),
        (LinePart::CallGaps, "call_gaps"),
        // Up to and including v0.5.605 separate calls had two rings, with these
        // names: read, not written.
        (LinePart::CallGaps, "split_rings"),
        (LinePart::CallGaps, "double_image"),
        (LinePart::Beats, "slow_beats"),
    ];
    field(
        "show.picture_in_picture.line_drawing_hidden",
        &[DRAWING_OFF],
        OVERLAYS,
        |s| {
            let off = read::<LinePartsOff>(s, DRAWING_OFF);
            Some(Yaml::Sequence(
                off.iter().filter_map(|p| name_of(NAMES, &p)).collect(),
            ))
        },
        |y, s| {
            let list = y.as_sequence().ok_or("not a list")?;
            let parts = list.iter().take(NAMES.len()).map(|x| from_name(NAMES, x));
            let off = parts.collect::<Result<LinePartsOff, _>>()?;
            let now = read::<LinePartsOff>(s, DRAWING_OFF);
            let keep = |off: LinePartsOff, (p, _): &(LinePart, _)| off.with(*p, now.has(*p));
            set(s, DRAWING_OFF, ADDED.iter().fold(off, keep));
            Ok(())
        },
    )
}

/// The parts in `ADDED` that are turned on, as a list of words.
fn line_drawing_added() -> Field {
    field(
        "show.picture_in_picture.line_drawing_added",
        &[DRAWING_OFF],
        OVERLAYS,
        |s| {
            let off = read::<LinePartsOff>(s, DRAWING_OFF);
            let on = ADDED.iter().filter(|(p, _)| !off.has(*p));
            Some(Yaml::Sequence(
                on.map(|(_, word)| Yaml::from(*word)).collect(),
            ))
        },
        |y, s| {
            let list = y.as_sequence().ok_or("not a list")?;
            let parts = list.iter().take(ADDED.len()).map(|x| from_name(ADDED, x));
            let on = parts.collect::<Result<Vec<_>, _>>()?;
            let off = read::<LinePartsOff>(s, DRAWING_OFF);
            let put = |off: LinePartsOff, (p, _): &(LinePart, _)| off.with(*p, !on.contains(p));
            set(s, DRAWING_OFF, ADDED.iter().fold(off, put));
            Ok(())
        },
    )
}

/// The parts of the Abstract view that are turned off, as a list of words.
fn abstract_hidden() -> Field {
    const KEY: &str = "view.abstract.off";
    const NAMES: &[(LinePart, &str)] = &[
        (LinePart::Rising, "rising"),
        (LinePart::Falling, "falling"),
        (LinePart::Level, "level"),
        (LinePart::Click, "clicks"),
        (LinePart::Textures, "textures"),
    ];
    field(
        "show.abstract.hidden",
        &[KEY],
        VIEW,
        |s| {
            let off = read::<LinePartsOff>(s, KEY);
            Some(Yaml::Sequence(
                off.iter().filter_map(|p| name_of(NAMES, &p)).collect(),
            ))
        },
        |y, s| {
            let list = y.as_sequence().ok_or("not a list")?;
            let parts = list.iter().take(NAMES.len()).map(|x| from_name(NAMES, x));
            set(s, KEY, parts.collect::<Result<LinePartsOff, _>>()?);
            Ok(())
        },
    )
}

/// `[low, high]` in Hz, or `full`. `none` in place of an edge is the
/// recording's own: 0 Hz, or its highest frequency.
fn freq_hz() -> Field {
    const KEY: &str = "view.freq_range_hz";
    field(
        "show.freq_hz",
        &[KEY],
        VIEW,
        |s| {
            let (lo, hi) = read::<(Option<f64>, Option<f64>)>(s, KEY);
            if hi.is_none() && lo.unwrap_or(0.0) <= 0.0 {
                return Some(Yaml::from("full"));
            }
            let hi = hi.map_or_else(|| Yaml::from("none"), num);
            Some(Yaml::Sequence(vec![num(lo.unwrap_or(0.0)), hi]))
        },
        |y, s| {
            let range = if y.as_str() == Some("full") {
                (None, None)
            } else {
                let (lo, hi) = pair(y)?;
                let edge = |v: &Yaml| match v.as_str() {
                    Some("none") => Ok(None),
                    _ => number(v, 0.0, MAX_HZ).map(Some),
                };
                (edge(lo)?, edge(hi)?)
            };
            if let (Some(lo), Some(hi)) = range {
                if hi <= lo {
                    return Err("the high edge is not above the low edge".into());
                }
            }
            set(s, KEY, range);
            Ok(())
        },
    )
    .hz()
}

/// Above any recording's highest frequency.
pub(super) const MAX_HZ: f64 = 100_000_000.0;

/// The highest frequency the model hears in the Abstract view, kHz, or `auto`.
fn abstract_top() -> Field {
    const KEY: &str = "view.abstract.hears";
    const WORDS: &[(Hears, &str)] = &[(Hears::Auto, "auto")];
    field(
        "show.abstract.top_khz",
        &[KEY],
        VIEW,
        |s| match read::<Hears>(s, KEY) {
            Hears::Low => Some(Yaml::from(15)),
            Hears::High => Some(Yaml::from(150)),
            Hears::Auto => name_of(WORDS, &Hears::Auto),
        },
        |y, s| {
            let hears = match y.as_u64() {
                Some(15) => Hears::Low,
                Some(150) => Hears::High,
                Some(_) => return Err("not 15 or 150".into()),
                None => from_name(WORDS, y)?,
            };
            set(s, KEY, hears);
            Ok(())
        },
    )
}

fn fft() -> Field {
    const KEY: &str = "view.fft";
    field(
        "show.fft",
        &[KEY],
        VIEW,
        |s| match read::<FftMode>(s, KEY) {
            FftMode::Single(size) => Some(Yaml::from(size as u64)),
            other => name_of(FFT_WORDS, &other),
        },
        |y, s| {
            let mode = match y.as_u64() {
                Some(size) => FftMode::SINGLE_SIZES
                    .into_iter()
                    .find(|x| *x as u64 == size)
                    .map(FftMode::Single)
                    .ok_or("not a size in the FFT Size list")?,
                None => from_name(FFT_WORDS, y)?,
            };
            set(s, KEY, mode);
            Ok(())
        },
    )
}

fn other_views() -> Vec<Field> {
    vec![
        choice(
            "show.flow.algorithm",
            "view.flow.algorithm",
            VIEW,
            &[
                (SpectrogramDisplay::FlowOptical, "optical"),
                (SpectrogramDisplay::PhaseCoherence, "phase_coherence"),
                (SpectrogramDisplay::FlowCentroid, "centroid"),
                (SpectrogramDisplay::FlowGradient, "gradient"),
                (SpectrogramDisplay::Phase, "phase"),
            ],
        ),
        float32(
            "show.flow.intensity_gate",
            "view.flow.intensity_gate",
            VIEW,
            (0.0, 1.0),
        ),
        float32("show.flow.gate", "view.flow.gate", VIEW, (0.0, 1.0)),
        float32(
            "show.flow.color_gain",
            "view.flow.color_gain",
            VIEW,
            (0.5, 10.0),
        ),
        float32("show.flow.contrast", "view.flow.contrast", VIEW, (0.2, 3.0)),
        choice(
            "show.flow.colors",
            "view.flow.colors",
            VIEW,
            &[
                (FlowColorScheme::RedBlue, "red_blue"),
                (FlowColorScheme::CoolWarm, "cool_warm"),
                (FlowColorScheme::TealOrange, "teal_orange"),
                (FlowColorScheme::PurpleGreen, "purple_green"),
                (FlowColorScheme::Spectral, "spectral"),
            ],
        ),
        abstract_hidden(),
        abstract_top(),
        choice(
            "show.chroma.colors",
            "view.chroma.colors",
            VIEW,
            &[
                (ChromaColormap::Name, "pitch_class"),
                (ChromaColormap::Warm, "warm"),
                (ChromaColormap::Octave, "octave"),
                // Colours that earlier versions also had.
                (ChromaColormap::Name, "solid"),
                (ChromaColormap::Name, "flow"),
            ],
        ),
        choice(
            "show.chroma.layout",
            "view.chroma.layout",
            VIEW,
            &[
                (ChromaLayout::PianoRoll, "piano_roll"),
                (ChromaLayout::TwelveNotes, "twelve_notes"),
            ],
        ),
        choice(
            "show.chroma.range",
            "view.chroma.range",
            VIEW,
            &[
                (ChromaRange::Auto, "auto"),
                (ChromaRange::Full, "full"),
                (ChromaRange::Audible, "audible"),
                (ChromaRange::Musical, "musical"),
                (ChromaRange::Ultrasound, "ultrasound"),
            ],
        ),
        choice(
            "show.chroma.tuning",
            "view.chroma.tuning",
            VIEW,
            &[
                (ChromaTuning::Recording, "recording"),
                (ChromaTuning::A440, "a440"),
            ],
        ),
        float32(
            "show.chroma.gain_db",
            "view.chroma.gain_db",
            VIEW,
            (-20.0, 60.0),
        ),
        float32(
            "show.chroma.contrast",
            "view.chroma.contrast",
            VIEW,
            (0.2, 3.0),
        ),
        float32("show.chroma.adapt", "view.chroma.adapt", VIEW, (0.0, 1.0)),
        float32(
            "show.chroma.overtones_db",
            "view.chroma.overtones_db",
            VIEW,
            (-20.0, 0.0),
        ),
        float32(
            "show.chroma.floor_db",
            "view.chroma.floor_db",
            VIEW,
            (-80.0, 0.0),
        ),
        or_auto(
            "view.resonators.bandwidth_auto",
            float32(
                "show.resonators.bandwidth_hz",
                "view.resonators.bandwidth_hz",
                VIEW,
                (RESONATOR_BW_MIN as f64, RESONATOR_BW_MAX as f64),
            )
            .hz(),
        ),
        resonator_bins(),
        choice(
            "show.resonators.layout",
            "view.resonators.layout",
            VIEW,
            &[
                (ResonatorLayout::Linear, "linear"),
                (ResonatorLayout::Log, "log"),
            ],
        ),
        choice(
            "show.resonators.alpha",
            "view.resonators.alpha",
            VIEW,
            &[
                (ResonatorAlphaMode::ConstBandwidth, "constant_bandwidth"),
                (ResonatorAlphaMode::ConstQ, "constant_q"),
            ],
        ),
        float32(
            "show.resonators.q",
            "view.resonators.q",
            VIEW,
            (10.0, 1000.0),
        ),
        choice(
            "show.resonators.hybrid",
            "view.resonators.hybrid",
            VIEW,
            &[
                (ResonatorHybridMode::Off, "none"),
                (ResonatorHybridMode::Clean, "clean"),
                (ResonatorHybridMode::Adaptive, "adaptive"),
            ],
        ),
        switch(
            "show.resonators.viewport_bins",
            "view.resonators.viewport_bins",
            VIEW,
        ),
    ]
}

/// The number of bins as the menu shows it (257), or an adaptive choice.
fn resonator_bins() -> Field {
    const KEY: &str = "view.resonators.bins";
    field(
        "show.resonators.bins",
        &[KEY],
        VIEW,
        |s| match read::<ResonatorFftMode>(s, KEY) {
            ResonatorFftMode::Single(size) => Some(Yaml::from((size / 2 + 1) as u64)),
            other => name_of(BINS_WORDS, &other),
        },
        |y, s| {
            let mode = match y.as_u64() {
                Some(bins) => RESONATOR_SIZES
                    .into_iter()
                    .find(|size| (size / 2 + 1) as u64 == bins)
                    .map(ResonatorFftMode::Single)
                    .ok_or("not a number in the Bins list")?,
                None => from_name(BINS_WORDS, y)?,
            };
            set(s, KEY, mode);
            Ok(())
        },
    )
}

fn xform() -> Vec<Field> {
    const HZ: &str = "view.xform.resampling_hz";
    vec![
        switch("show.xform.enabled", "view.xform.on", XFORM),
        choice("show.xform.pass", "view.xform.pass", XFORM, XFORM_ROW),
        choice("show.xform.notch", "view.xform.notch", XFORM, XFORM_ROW),
        choice(
            "show.xform.noise_reduction",
            "view.xform.noise_reduction",
            XFORM,
            XFORM_ROW,
        ),
        choice("show.xform.mode", "view.xform.mode", XFORM, XFORM_ROW),
        choice("show.xform.gain", "view.xform.gain", XFORM, XFORM_ROW),
        choice(
            "show.xform.resampling",
            "view.xform.resampling",
            XFORM,
            XFORM_ROW,
        ),
        field(
            "show.xform.resampling_hz",
            &[HZ],
            XFORM,
            |s| Some(Yaml::from(read::<u32>(s, HZ))),
            |y, s| {
                let rate = RESAMPLING_HZ
                    .into_iter()
                    .find(|r| y.as_u64() == Some(u64::from(*r)))
                    .ok_or("not a rate in the XForm menu")?;
                set(s, HZ, rate);
                Ok(())
            },
        ),
    ]
}
