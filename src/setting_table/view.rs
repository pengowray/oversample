//! Inventory 2.1: the main view, the picture, 3D, the overview strip, the
//! Wave view, the options of the Flow, Chromagram and Resonators views, and
//! XForm.

use super::{plain, Entry, Governor, Role, Stage, Typed, Unit};
use crate::abstract_view::Hears;
use crate::canvas::spectrogram_renderer::Colormap;
use crate::dsp::resonators::{ResonatorAlphaMode, ResonatorHybridMode, ResonatorLayout};
use crate::pip::{LinePart, LinePartsOff, LineStyle};
use crate::settings::keys;
use crate::state::store_fields::*;
use crate::state::{
    AppState, CanvasTool, ChromaColormap, ChromaLayout, ChromaRange, ChromaTuning, DisplayFilterMode, FftMode,
    MainView, OverviewView, PlayheadPosition, ResonatorFftMode, ShieldStyle, SmearShown,
    SpectrogramDisplay, WaveformView,
};
use crate::types::FlowColorScheme;
use leptos::prelude::*;

fn view_range_auto_on(s: AppState) -> bool {
    s.spect.auto_range().get_untracked()
}

/// The XForm Effect in `components/app.rs` holds the spectrogram's Gain at 0
/// while XForm is on with its Gain row set to Off.
fn xform_holds_gain(s: AppState) -> bool {
    s.display.xform_enabled().get_untracked()
        && s.display.filter_gain().get_untracked() == DisplayFilterMode::Off
}

/// One of the XForm rows. They all start at "As heard" (`Same`).
macro_rules! xform_row {
    ($key:literal, $label:literal, $field:ident, $sample:expr) => {
        Entry::new(
            $key,
            $label,
            Stage::Xform,
            plain!(display.$field, DisplayFilterMode::Same, $sample),
        )
    };
}

pub(super) fn entries() -> Vec<Entry> {
    vec![
        // Main view, frequency range, time position and zoom.
        Entry::new(
            "view.main_view",
            "View bar: Spec, Wave, Dots; View menu: Spectrogram, Flow, Chromagram, Resonators",
            Stage::MainView,
            plain!(
                viewmode.main_view,
                MainView::Spectrogram,
                MainView::Waveform
            ),
        ),
        Entry::new(
            "view.freq_range_hz",
            "Freq Range",
            Stage::FreqRange,
            // One entry for the two edges: the View menu, Shift+wheel and the
            // gutter set them together. `None` is 0 Hz or the file's Nyquist.
            Typed {
                get: |s| {
                    (
                        s.view.min_display_freq().get_untracked(),
                        s.view.max_display_freq().get_untracked(),
                    )
                },
                set: |s, (lo, hi): (Option<f64>, Option<f64>)| {
                    s.view.min_display_freq().set(lo);
                    s.view.max_display_freq().set(hi);
                },
                default: || (None, None),
                sample: || (Some(1_000.0), Some(10_000.0)),
            },
        )
        .per_file()
        .unit(Unit::RecordingHz),
        Entry::new(
            "view.zoom",
            "Zoom (Ctrl+wheel, pinch)",
            Stage::Zoom,
            plain!(view.zoom_level, 1.0, 2.0),
        )
        .unit(Unit::Screen),
        Entry::new(
            "view.scroll_secs",
            "Scroll position (drag, wheel, overview)",
            Stage::Scroll,
            plain!(view.scroll_offset, 0.0, 0.25),
        )
        .per_file()
        .unit(Unit::RecordingSecs),
        Entry::new(
            "view.follow_cursor",
            "Follow cursor",
            Stage::Picture,
            plain!(view.follow_cursor, true, false),
        ),
        Entry::new(
            "view.playhead_position",
            "Playhead position",
            Stage::Picture,
            plain!(
                view.playhead_position,
                PlayheadPosition::Left,
                PlayheadPosition::Right
            ),
        )
        .stored(keys::PLAYHEAD_POSITION)
        .unit(Unit::Screen),
        Entry::new(
            "view.canvas_tool",
            "Tool: Hand (pan), Selection",
            Stage::Picture,
            plain!(
                interaction.canvas_tool,
                CanvasTool::Hand,
                CanvasTool::Selection
            ),
        )
        .role(Role::OutsideScenes),
        Entry::new(
            "view.clock_time",
            "Show clock time",
            Stage::Picture,
            plain!(timeline.show_clock_time, false, true),
        ),
        // The spectrogram picture: colours, levels, FFT.
        Entry::new(
            "view.colormap",
            "Color scheme",
            Stage::Picture,
            plain!(
                spect.colormap_preference,
                Colormap::Viridis,
                Colormap::Magma
            ),
        ),
        Entry::new(
            "view.colormap_hfr",
            "HFR color scheme",
            Stage::Picture,
            plain!(
                spect.hfr_colormap_preference,
                Colormap::Inferno,
                Colormap::Viridis
            ),
        ),
        Entry::new(
            "view.gain_db",
            "Intensity: Gain",
            Stage::Picture,
            plain!(spect.gain_db, 0.0_f32, 6.0),
        )
        .unit(Unit::Db)
        .governed(Governor {
            by: &["view.xform.on", "view.xform.gain"],
            active: xform_holds_gain,
            release: |s| s.display.filter_gain().set(DisplayFilterMode::Same),
        }),
        Entry::new(
            "view.range_db",
            "Intensity: Range",
            Stage::Picture,
            // The Range slider also sets the floor to minus the range
            // (`spect.floor_db`); this entry writes both, as the slider does.
            Typed {
                get: |s| s.spect.range_db().get_untracked(),
                set: |s, v: f32| {
                    s.spect.range_db().set(v);
                    s.spect.floor_db().set(-v);
                },
                default: || 120.0,
                sample: || 80.0,
            },
        )
        .unit(Unit::Db)
        .governed(Governor {
            by: &["view.range_auto"],
            active: view_range_auto_on,
            release: |s| s.spect.auto_range().set(false),
        }),
        Entry::new(
            "view.range_auto",
            "Intensity: Range Auto",
            Stage::PictureAuto,
            plain!(spect.auto_range, true, false),
        ),
        Entry::new(
            "view.contrast",
            "Intensity: Contrast",
            Stage::Picture,
            plain!(spect.gamma, 1.0_f32, 1.5),
        ),
        Entry::new(
            "view.fft",
            "FFT Size",
            Stage::Picture,
            plain!(spect.fft_mode, FftMode::TwoSize, FftMode::Single(1024)),
        )
        .stored(keys::FFT_MODE),
        Entry::new(
            "view.freq_flags",
            "Freq flags",
            Stage::Picture,
            plain!(
                viewmode.shield_style,
                ShieldStyle::Solid,
                ShieldStyle::Resistor
            ),
        )
        .stored(keys::SHIELD_STYLE),
        Entry::new(
            "view.debug_tiles",
            "Debug tiles",
            Stage::Picture,
            plain!(spect.debug_tiles, false, true),
        )
        .role(Role::OutsideScenes),
        Entry::new(
            "view.smear",
            "Smear",
            Stage::Picture,
            plain!(spect.smear, SmearShown::Smooth, SmearShown::Rose),
        )
        .stored(keys::SMEAR),
        // 3D, overview strip, Wave view.
        Entry::new(
            "view.three_d",
            "3D",
            Stage::Picture,
            plain!(spect.view_3d, false, true),
        )
        .stored(keys::VIEW_3D),
        Entry::new(
            "view.three_d_tilt_deg",
            "3D: Tilt",
            Stage::Picture,
            plain!(spect.tilt_3d, crate::view_3d::DEFAULT_TILT_DEG, 30.0),
        )
        .stored(keys::TILT_3D)
        .unit(Unit::Screen),
        Entry::new(
            "view.three_d_height_pct",
            "3D: Height",
            Stage::Picture,
            plain!(spect.height_3d, crate::view_3d::DEFAULT_HEIGHT_PCT, 50.0),
        )
        .stored(keys::HEIGHT_3D)
        .unit(Unit::Screen),
        Entry::new(
            "view.three_d_see_through_pct",
            "3D: See-through",
            Stage::Picture,
            plain!(spect.see_through_3d, 0.0, 50.0),
        )
        .stored(keys::SEE_THROUGH_3D)
        .unit(Unit::Screen),
        Entry::new(
            "view.three_d_front_opacity_pct",
            "3D: Front opacity",
            Stage::Picture,
            plain!(
                spect.front_opacity_3d,
                crate::view_3d::DEFAULT_FRONT_OPACITY_PCT,
                40.0
            ),
        )
        .stored(keys::FRONT_OPACITY_3D)
        .unit(Unit::Screen),
        Entry::new(
            "view.overview",
            "Overview strip: Spectrogram, Waveform",
            Stage::Picture,
            plain!(
                viewmode.overview_view,
                OverviewView::Waveform,
                OverviewView::Spectrogram
            ),
        ),
        Entry::new(
            "view.wave.mode",
            "Waveform Mode",
            Stage::Picture,
            plain!(
                viewmode.waveform_view,
                WaveformView::Frequency,
                WaveformView::Simple
            ),
        )
        .stored(keys::WAVE_MODE),
        Entry::new(
            "view.wave.overlay_lr",
            "Overlay left and right channels",
            Stage::Picture,
            plain!(viewmode.wave_overlay_lr, false, true),
        )
        .stored(keys::WAVE_OVERLAY_LR),
        Entry::new(
            "view.wave.same_gain",
            "Same gain for all bands",
            Stage::Picture,
            plain!(viewmode.wave_lanes_shared, false, true),
        )
        .stored(keys::WAVE_LANES_SHARED),
        Entry::new(
            "view.wave_below",
            "Waveform below",
            Stage::Picture,
            plain!(viewmode.wave_below, false, true),
        )
        .stored(keys::WAVE_BELOW),
        Entry::new(
            "view.wave_below_height_pct",
            "Waveform below: height",
            Stage::Picture,
            plain!(
                viewmode.wave_below_pct,
                crate::components::wave_below::DEFAULT_PCT,
                50.0
            ),
        )
        .stored(keys::WAVE_BELOW_PCT)
        .unit(Unit::Screen),
        Entry::new(
            "view.pip.pulse",
            "Picture in picture: Pulse close-up",
            Stage::Picture,
            plain!(viewmode.pip_pulse, false, true),
        )
        .stored(keys::PIP_PULSE),
        Entry::new(
            "view.pip.spectrum",
            "Picture in picture: Power spectrum",
            Stage::Picture,
            plain!(viewmode.pip_spectrum, false, true),
        )
        .stored(keys::PIP_SPECTRUM),
        Entry::new(
            "view.pip.map",
            "Picture in picture: Latent space",
            Stage::Picture,
            plain!(viewmode.pip_map, false, true),
        )
        .stored(keys::PIP_MAP),
        Entry::new(
            "view.pip.formants",
            "Picture in picture: Formants",
            Stage::Picture,
            plain!(viewmode.pip_formants, false, true),
        )
        .stored(keys::PIP_FORMANTS),
        Entry::new(
            "view.pip.drawing",
            "Picture in picture: Line drawing",
            Stage::Picture,
            plain!(viewmode.pip_drawing, false, true),
        )
        .stored(keys::PIP_DRAWING),
        Entry::new(
            "view.pip.garden",
            "Picture in picture: Garden",
            Stage::Picture,
            plain!(viewmode.pip_garden, false, true),
        )
        .stored(keys::PIP_GARDEN),
        Entry::new(
            "view.pip.drawing_style",
            "Line drawing: Rings + Traces, Rings, Traces, Strokes, Scope",
            Stage::Picture,
            plain!(
                viewmode.pip_drawing_style,
                LineStyle::RingsTraces,
                LineStyle::Strokes
            ),
        )
        .stored(keys::PIP_DRAWING_STYLE),
        Entry::new(
            "view.pip.drawing_off",
            "Line drawing, Show menu: the parts that are off",
            Stage::Picture,
            plain!(
                viewmode.pip_drawing_off,
                LinePartsOff::default(),
                LinePartsOff::from_iter([LinePart::Particles, LinePart::Beats])
            ),
        )
        .stored(keys::PIP_DRAWING_OFF),
        Entry::new(
            "view.abstract.off",
            "Abstract view, Show: the parts that are off",
            Stage::Picture,
            plain!(
                viewmode.abstract_off,
                LinePartsOff::default(),
                LinePartsOff::from_iter([LinePart::Textures])
            ),
        )
        .stored(keys::ABSTRACT_OFF),
        Entry::new(
            "view.abstract.hears",
            "Abstract view, BirdNET+ hears up to: Auto, 15 kHz, 150 kHz",
            Stage::Picture,
            plain!(viewmode.abstract_hears, Hears::Auto, Hears::High),
        )
        .stored(keys::ABSTRACT_HEARS),
        Entry::new(
            "view.pip.call_on_pulse",
            "Pulse close-up: typical call on top of the pulse",
            Stage::Picture,
            plain!(viewmode.pip_call_on_pulse, false, true),
        )
        .stored(keys::PIP_CALL_ON_PULSE),
        Entry::new(
            "view.wave.gain_db",
            "Waveform Gain",
            Stage::Picture,
            plain!(gain.wave_view_db, 0.0, 12.0),
        )
        .unit(Unit::Db)
        .governed(Governor {
            by: &["view.wave.gain_auto"],
            active: |s| s.gain.wave_view_auto().get_untracked(),
            release: |s| s.gain.wave_view_auto().set(false),
        }),
        Entry::new(
            "view.wave.gain_auto",
            "Waveform Gain: Auto",
            Stage::PictureAuto,
            plain!(gain.wave_view_auto, false, true),
        ),
        // Flow view.
        Entry::new(
            "view.flow.algorithm",
            "Flow: Algorithm",
            Stage::Picture,
            plain!(
                spect.display,
                SpectrogramDisplay::FlowOptical,
                SpectrogramDisplay::FlowCentroid
            ),
        ),
        Entry::new(
            "view.flow.intensity_gate",
            "Flow: Intensity gate",
            Stage::Picture,
            plain!(flow.intensity_gate, 0.5_f32, 0.25),
        ),
        Entry::new(
            "view.flow.gate",
            "Flow: Flow gate",
            Stage::Picture,
            plain!(flow.gate, 0.75_f32, 0.5),
        ),
        Entry::new(
            "view.flow.color_gain",
            "Flow: Color gain",
            Stage::Picture,
            plain!(flow.shift_gain, 3.0_f32, 5.0),
        ),
        Entry::new(
            "view.flow.contrast",
            "Flow: Contrast",
            Stage::Picture,
            plain!(flow.color_gamma, 1.0_f32, 1.5),
        ),
        Entry::new(
            "view.flow.colors",
            "Flow: Color Scheme",
            Stage::Picture,
            plain!(
                flow.color_scheme,
                FlowColorScheme::RedBlue,
                FlowColorScheme::TealOrange
            ),
        ),
        // Chromagram view.
        Entry::new(
            "view.chroma.colors",
            "Chromagram: Colormap",
            Stage::Picture,
            plain!(
                chroma.colormap,
                ChromaColormap::Name,
                ChromaColormap::Warm
            ),
        ),
        Entry::new(
            "view.chroma.layout",
            "Chromagram: Layout",
            Stage::Picture,
            plain!(
                chroma.layout,
                ChromaLayout::PianoRoll,
                ChromaLayout::TwelveNotes
            ),
        ),
        Entry::new(
            "view.chroma.range",
            "Chromagram: Freq Range",
            Stage::Picture,
            plain!(chroma.range, ChromaRange::Auto, ChromaRange::Musical),
        ),
        Entry::new(
            "view.chroma.tuning",
            "Chromagram: Tuning",
            Stage::Picture,
            plain!(
                chroma.tuning,
                ChromaTuning::Recording,
                ChromaTuning::A440
            ),
        ),
        Entry::new(
            "view.chroma.gain_db",
            "Chromagram: Gain",
            Stage::Picture,
            plain!(chroma.gain, 0.0_f32, 10.0),
        )
        .unit(Unit::Db),
        Entry::new(
            "view.chroma.contrast",
            "Chromagram: Contrast",
            Stage::Picture,
            plain!(chroma.gamma, 1.0_f32, 1.5),
        ),
        Entry::new(
            "view.chroma.adapt",
            "Chromagram: Lift quiet parts",
            Stage::Picture,
            plain!(chroma.adapt, 0.5_f32, 0.0),
        ),
        Entry::new(
            "view.chroma.overtones_db",
            "Chromagram: Overtones",
            Stage::Picture,
            plain!(chroma.overtones_db, -12.0_f32, -6.0),
        )
        .unit(Unit::Db),
        Entry::new(
            "view.chroma.floor_db",
            "Chromagram: Floor",
            Stage::Picture,
            plain!(chroma.floor_db, -35.0_f32, -60.0),
        )
        .unit(Unit::Db),
        // Resonators view.
        Entry::new(
            "view.resonators.bandwidth_hz",
            "Resonators: Bandwidth",
            Stage::Picture,
            plain!(resonator.bandwidth_hz, 20.0_f32, 50.0),
        )
        // Bandwidth of each resonator on the recording's frequency axis. The
        // inventory does not say whether a time-expansion correction should
        // convert it; the Auto value follows the rate.
        .unit(Unit::RecordingHz)
        .governed(Governor {
            by: &["view.resonators.bandwidth_auto"],
            active: |s| s.resonator.bandwidth_auto().get_untracked(),
            release: |s| s.resonator.bandwidth_auto().set(false),
        }),
        Entry::new(
            "view.resonators.bandwidth_auto",
            "Resonators: Bandwidth Auto",
            Stage::PictureAuto,
            plain!(resonator.bandwidth_auto, true, false),
        ),
        Entry::new(
            "view.resonators.bins",
            "Resonators: Bins",
            Stage::Picture,
            plain!(
                resonator.fft_mode,
                ResonatorFftMode::Single(512),
                ResonatorFftMode::Single(256)
            ),
        ),
        Entry::new(
            "view.resonators.layout",
            "Resonators: Layout",
            Stage::Picture,
            plain!(
                resonator.layout,
                ResonatorLayout::Linear,
                ResonatorLayout::Log
            ),
        ),
        Entry::new(
            "view.resonators.alpha",
            "Resonators: Alpha",
            Stage::Picture,
            plain!(
                resonator.alpha_mode,
                ResonatorAlphaMode::ConstBandwidth,
                ResonatorAlphaMode::ConstQ
            ),
        ),
        Entry::new(
            "view.resonators.q",
            "Resonators: Q",
            Stage::Picture,
            plain!(resonator.q, 200.0_f32, 100.0),
        ),
        Entry::new(
            "view.resonators.hybrid",
            "Resonators: Combine with FFT",
            Stage::Picture,
            plain!(
                resonator.hybrid_mode,
                ResonatorHybridMode::Clean,
                ResonatorHybridMode::Off
            ),
        ),
        Entry::new(
            "view.resonators.viewport_bins",
            "Resonators: Viewport zoom",
            Stage::Picture,
            plain!(resonator.viewport_bins, true, false),
        ),
        Entry::new(
            "view.resonators.auto_quality",
            "Resonators: Auto quality (fps, live)",
            Stage::Picture,
            plain!(resonator.auto_quality, false, true),
        )
        .role(Role::OutsideScenes),
        // XForm.
        Entry::new(
            "view.xform.on",
            "XForm",
            Stage::XformOn,
            // Through `enable_xform` and `disable_xform`, as the XForm switch
            // does: they set the display switches that the XForm Effect
            // otherwise sets later, so the picture never draws with
            // XForm on and those switches still off.
            Typed {
                get: |s| s.display.xform_enabled().get_untracked(),
                set: |s, on: bool| {
                    if on {
                        crate::components::app::enable_xform(&s)
                    } else {
                        crate::components::app::disable_xform(&s)
                    }
                },
                default: || false,
                sample: || true,
            },
        ),
        xform_row!(
            "view.xform.pass",
            "XForm: PASS filter",
            filter_eq,
            DisplayFilterMode::Off
        ),
        xform_row!(
            "view.xform.notch",
            "XForm: Notch filter",
            filter_notch,
            DisplayFilterMode::Off
        ),
        xform_row!(
            "view.xform.noise_reduction",
            "XForm: Noise reduction",
            filter_nr,
            DisplayFilterMode::Auto
        ),
        xform_row!(
            "view.xform.mode",
            "XForm: Playback mode",
            filter_transform,
            DisplayFilterMode::Off
        ),
        xform_row!(
            "view.xform.gain",
            "XForm: Gain",
            filter_gain,
            DisplayFilterMode::Custom
        ),
        xform_row!(
            "view.xform.resampling",
            "XForm: Resampling",
            filter_decimate,
            DisplayFilterMode::Custom
        ),
        Entry::new(
            "view.xform.resampling_hz",
            "XForm: Custom resampling rate",
            Stage::Xform,
            plain!(display.decimate_rate, 48_000_u32, 96_000),
        ),
    ]
}
