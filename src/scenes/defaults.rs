//! The value of each setting that a scene does not state, for format
//! version 4 (`docs/scenes-format-draft.md` rule 1).
//!
//! These are part of the file format. Once version 4 is released they do not
//! change, also when the app starts with another value: a scene leaves out
//! what is at its default, so a changed default would change every saved
//! scene. A setting added later gets the value here that keeps the picture
//! and sound of older scenes (rule 9).

use crate::abstract_view::Hears;
use crate::audio::source::ChannelView;
use crate::bat_book::call_sketch::{FormKey, FormKind};
use crate::canvas::spectrogram_renderer::Colormap;
use crate::classifier::strips::StripSpecies;
use crate::dsp::filters::BandMode;
use crate::dsp::formant_follow::FormantGaps;
use crate::dsp::pitch_shift::PitchFactor;
use crate::dsp::resonators::{ResonatorAlphaMode, ResonatorHybridMode, ResonatorLayout};
use crate::focus_stack::FocusRange;
use crate::pip::{LinePart, LinePartsOff, LineStyle};
use crate::setting_table::{SettingValue, Snapshot, Value};
use crate::state::*;
use crate::types::FlowColorScheme;

pub fn format_defaults() -> Snapshot {
    let mut out = Snapshot::default();
    let mut d = Defaults(&mut out);

    d.is("view.main_view", MainView::Spectrogram);
    d.is("view.freq_range_hz", (None::<f64>, None::<f64>));
    d.is("view.follow_cursor", true);
    d.is("view.playhead_position", PlayheadPosition::Left);
    d.is("view.clock_time", false);
    d.is("view.colormap", Colormap::Viridis);
    d.is("view.colormap_hfr", Colormap::Inferno);
    d.is("view.gain_db", 0.0_f32);
    d.is("view.range_db", 120.0_f32);
    d.is("view.range_auto", true);
    d.is("view.contrast", 1.0_f32);
    d.is("view.fft", FftMode::TwoSize);
    d.is("view.freq_flags", ShieldStyle::Solid);
    d.is("view.smear", SmearShown::Smooth);
    d.is("view.three_d", false);
    d.is("view.three_d_tilt_deg", 45.0_f64);
    d.is("view.three_d_height_pct", 30.0_f64);
    d.is("view.three_d_see_through_pct", 0.0_f64);
    d.is("view.three_d_front_opacity_pct", 10.0_f64);
    d.is("view.overview", OverviewView::Waveform);
    d.is("view.wave.mode", WaveformView::Frequency);
    d.is("view.wave.overlay_lr", false);
    d.is("view.wave.same_gain", false);
    d.is("view.wave_below", false);
    d.is("view.wave_below_height_pct", 30.0_f64);
    d.is("view.pip.pulse", false);
    d.is("view.pip.spectrum", false);
    d.is("view.pip.map", false);
    d.is("view.pip.formants", false);
    d.is("view.pip.drawing", false);
    d.is("view.pip.garden", false);
    d.is("view.pip.drawing_style", LineStyle::Rings);
    // These parts came after v0.5.605: older scenes were
    // saved when the drawings did not have them (`line_drawing_added`).
    d.is(
        "view.pip.drawing_off",
        LinePartsOff::from_iter([
            LinePart::ToneOrNoise,
            LinePart::FlagColours,
            LinePart::Played,
        ]),
    );
    d.is("view.pip.call_on_pulse", false);
    d.is("view.abstract.off", LinePartsOff::default());
    d.is("view.abstract.hears", Hears::Auto);
    d.is("view.wave.gain_db", 0.0_f64);
    d.is("view.wave.gain_auto", false);
    d.is("view.flow.algorithm", SpectrogramDisplay::FlowOptical);
    d.is("view.flow.intensity_gate", 0.5_f32);
    d.is("view.flow.gate", 0.75_f32);
    d.is("view.flow.color_gain", 3.0_f32);
    d.is("view.flow.contrast", 1.0_f32);
    d.is("view.flow.colors", FlowColorScheme::RedBlue);
    d.is("view.chroma.colors", ChromaColormap::Name);
    // Scenes from before this key had the notes of one name together.
    d.is("view.chroma.layout", ChromaLayout::TwelveNotes);
    d.is("view.chroma.range", ChromaRange::Full);
    d.is("view.chroma.tuning", ChromaTuning::A440);
    d.is("view.chroma.gain_db", 0.0_f32);
    d.is("view.chroma.contrast", 1.0_f32);
    d.is("view.chroma.adapt", 0.0_f32);
    d.is("view.chroma.overtones_db", 0.0_f32);
    d.is("view.chroma.floor_db", -80.0_f32);
    d.is("view.resonators.bandwidth_hz", 20.0_f32);
    d.is("view.resonators.bandwidth_auto", true);
    d.is("view.resonators.bins", ResonatorFftMode::Single(512));
    d.is("view.resonators.layout", ResonatorLayout::Linear);
    d.is("view.resonators.alpha", ResonatorAlphaMode::ConstBandwidth);
    d.is("view.resonators.q", 200.0_f32);
    d.is("view.resonators.hybrid", ResonatorHybridMode::Off);
    d.is("view.resonators.viewport_bins", true);
    d.is("view.xform.on", false);
    d.is("view.xform.pass", DisplayFilterMode::Same);
    d.is("view.xform.notch", DisplayFilterMode::Same);
    d.is("view.xform.noise_reduction", DisplayFilterMode::Same);
    d.is("view.xform.mode", DisplayFilterMode::Same);
    d.is("view.xform.gain", DisplayFilterMode::Same);
    d.is("view.xform.resampling", DisplayFilterMode::Same);
    d.is("view.xform.resampling_hz", 48_000_u32);

    d.is("overlays.annotations", true);
    d.is("overlays.cue_points", true);
    d.is("overlays.detections", None::<bool>);
    d.is("overlays.detections.method", DetectionMethod::BirdNetV3);
    d.is("overlays.detections.min_confidence_birdnet", 0.05_f32);
    d.is("overlays.detections.min_confidence_perch", 0.3_f32);
    d.is("overlays.detections.min_confidence_v3", 0.25_f32);
    d.is("overlays.detections.min_box_confidence", 0.3_f32);
    d.is("overlays.detections.box_per_call", false);
    d.is("overlays.strips.species", Vec::<StripSpecies>::new());
    d.is("overlays.strips.hidden", Vec::<StripSpecies>::new());
    d.is("overlays.strips.components", Vec::<usize>::new());
    d.is("overlays.strips.sound_groups", false);
    d.is("overlays.strips.sound_group_count", 2_usize);
    d.is("overlays.low_gain", true);
    // Scenes from before this key had no marks on the calls.
    d.is("overlays.call_figures", false);
    d.is("overlays.voice", true);
    d.is("overlays.voice.formants_up_to", Some(5500.0_f32));
    d.is("overlays.voice.pitch_hz", (60.0_f32, 600.0_f32));
    d.is("overlays.voice.min_pause_s", 0.3_f32);
    d.is("overlays.notch_bands", true);
    // Scenes from before this key had no notes over the Chromagram.
    d.is("overlays.notes", false);
    d.is("overlays.loudest_line", false);
    d.is("overlays.bat_book", false);
    d.is(
        "overlays.bat_book.call_form",
        FormKey {
            kind: FormKind::Search,
            label: None,
        },
    );

    d.is("hear.mode", PlaybackMode::Normal);
    d.is("hear.modes_extra", Vec::<PlaybackMode>::new());
    d.is("hear.het.carriers_auto", true);
    d.is("hear.het.carrier_count", 1_u32);
    d.is("hear.het.comb", false);
    d.is("hear.het.carrier_auto", true);
    d.is("hear.het.carrier_hz", 45_000.0_f64);
    d.is("hear.het.range_auto", true);
    d.is("hear.het.range_hz", 15_000.0_f64);
    d.is("hear.het.spacing_hz", 30_000.0_f64);
    d.is("hear.het.comb.band_width_hz", 8_000.0_f64);
    d.is("hear.het.comb.edge_hz", 500.0_f64);
    d.is("hear.het.comb.heard_low_hz", 1_500.0_f64);
    d.is("hear.het.comb.step_hz", 0.0_f64);
    d.is("hear.het.comb.left_to_right", false);
    d.is("hear.te.factor_auto", true);
    d.is("hear.te.factor", 10.0_f64);
    d.is("hear.ps.factor_auto", true);
    d.is("hear.ps.factor", PitchFactor::down(10.0));
    d.is("hear.ps.offset_hz", 0.0_f64);
    d.is("hear.zc.division", 8.0_f64);
    d.is("hear.het.then_pitch_auto", true);
    d.is("hear.het.then_pitch", PitchFactor::NONE);
    d.is("hear.het.then_te", 1.0_f64);
    d.is("hear.te.then_pitch", PitchFactor::NONE);
    d.is("hear.ps.then_te", 1.0_f64);
    d.is("hear.zc.then_pitch", PitchFactor::NONE);
    d.is("hear.zc.then_te", 1.0_f64);

    d.is("hear.hfr_band_hz", FocusRange::inactive());
    d.is("hear.hfr", false);
    d.is("hear.mode_saved", None::<PlaybackMode>);
    d.is("hear.band_pass_saved", None::<BandpassMode>);
    d.is("hear.band_pass", BandpassMode::Off);
    d.is("hear.band_pass_follows", BandpassRange::FollowFocus);
    d.is("hear.formants.picks", [true, true, false, false]);
    d.is("hear.formants.width_hz", 400.0_f64);
    d.is("hear.formants.gaps", FormantGaps::Hold);
    d.is("hear.band_hz", (20_000.0_f64, 60_000.0_f64));
    d.is("hear.band_pass_quality", FilterQuality::Spectral);
    d.is("hear.eq.bands", BandMode::ThreeBand);
    d.is("hear.eq.above_db", -60.0_f64);
    d.is("hear.eq.harmonics_db", -30.0_f64);
    d.is("hear.eq.band_db", 0.0_f64);
    d.is("hear.eq.below_db", -60.0_f64);

    d.is("hear.gain.mode", GainMode::Off);
    d.is("hear.gain.last_auto_mode", GainMode::AutoPeak);
    d.is("hear.gain.db_hfr_off", 0.0_f64);
    d.is("hear.gain.db_hfr_on", 0.0_f64);
    d.is("hear.gain.peak_from", PeakSource::First30s);
    d.is("hear.noise.notch", false);
    d.is("hear.noise.reduction", false);
    d.is("hear.noise.reduction_strength", 1.0_f64);
    d.is("hear.channels", ChannelView::Stereo);
    out
}

struct Defaults<'a>(&'a mut Snapshot);

impl Defaults<'_> {
    fn is<T: SettingValue>(&mut self, key: &'static str, v: T) {
        self.0.insert(key, Value::new(v));
    }
}
