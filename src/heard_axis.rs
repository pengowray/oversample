//! Axis labels that give the values heard in playback.
//!
//! With XForm on and its Xform row applied, the spectrogram is meant to look
//! like a recording of what the speakers play, and its axes give the values
//! heard.
//!
//! Time expansion (TE) only plays the recording at another speed. Its
//! picture is the recording's own, and the frequency and time axes are
//! labelled with the values heard: at ×10, each frequency is the recording's
//! divided by 10 and each time is the recording's multiplied by 10. Only the
//! labels are scaled. Pointer positions, the HFR band, selections and
//! annotations stay in the recording's Hz and seconds.
//!
//! Pitch shift (PS) changes the audio: the picture is
//! of the shifted audio, so a 50 kHz call is drawn at 5 kHz at ÷10. The
//! frequency labels are the picture's own, marked as heard values. Time is
//! unchanged and its strip stays the recording's.
//!
//! A pitch shift can be added to TE, and a time expansion to PS, HET and ZC
//! (`crate::after_mode`). The picture is then of the audio before the time
//! expansion, and the labels are scaled by that.

use crate::dsp::pitch_shift::PitchFactor;
use crate::state::store_fields::*;
use crate::state::{AppState, MainView, PlaybackMode};
use leptos::prelude::*;

/// "r,g,b" of labels and notes that give heard values: the green of the
/// HEAR bar's selected mode button (`.layer-btn.active`, #8fc), also used
/// for the heard values in "Fine output adjustment". Not the amber of the HFR band's text beside it, which gives
/// frequencies of the recording. The recording's own values are white.
pub const HEARD_RGB: &str = "136,255,204";
/// "r,g,b" of labels that give the recording's own values.
pub const RECORDING_RGB: &str = "255,255,255";

/// Which audio the spectrogram is a picture of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Picture {
    /// The recording (TE).
    Recording,
    /// The recording with each frequency moved to another one (PS, or a pitch
    /// shift added to TE).
    Shifted,
    /// What HET or ZC make of the recording. A frequency of the picture can
    /// be from several frequencies of the recording.
    ModeOutput,
}

/// The axis labels when they give heard values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeardAxis {
    /// Heard time / recording time (10 at TE ×10, 1 without TE).
    pub time_scale: f64,
    /// Which audio the picture is of.
    pub picture: Picture,
    /// The picture's frequency / the recording's: 0.1 at PS ÷10, 1 without a
    /// pitch shift.
    pitch_scale: f64,
    /// Added to the picture's frequencies after that, in Hz: the PS shift.
    offset_hz: f64,
    mode: PlaybackMode,
    /// The factor that was asked for, when playback cannot play at it and
    /// `time_scale` is of the factor it plays at instead.
    asked_factor: Option<f64>,
}

impl HeardAxis {
    /// The axis of `mode` with the pitch shift `pitch`, `offset_hz` added to
    /// every frequency, and the time factor `te`, played from a file at
    /// `sample_rate` when there is one. `None` when the labels are the
    /// recording's or the picture's own.
    ///
    /// The time scale is of the factor playback really applies
    /// (`te_applied_factor`), which is smaller than `te` past the largest
    /// factor there is.
    fn new(
        mode: PlaybackMode,
        (pitch, offset_hz): (PitchFactor, f64),
        te: f64,
        sample_rate: Option<u32>,
    ) -> Option<Self> {
        use crate::audio::streaming_playback::{te_applied_factor, te_speed_ratio};
        let applied = match sample_rate {
            Some(rate) => te_applied_factor(rate, te),
            None if te.is_finite() => te,
            None => 1.0,
        };
        let time_scale = 1.0 / te_speed_ratio(applied);
        let slowed = (time_scale - 1.0).abs() > 1e-9;
        let offset_hz = if offset_hz.abs() >= 1.0 { offset_hz } else { 0.0 };
        let (picture, labelled) = match mode {
            PlaybackMode::Normal => return None,
            PlaybackMode::Heterodyne | PlaybackMode::ZeroCrossing => (Picture::ModeOutput, slowed),
            _ if !pitch.is_bypass() || offset_hz != 0.0 => (Picture::Shifted, true),
            _ => (Picture::Recording, slowed),
        };
        labelled.then(|| Self {
            time_scale,
            picture,
            pitch_scale: pitch.scale(),
            offset_hz,
            mode,
            asked_factor: ((applied - te).abs() > 0.005 * te.abs()).then_some(te.abs()),
        })
    }

    /// The top of the frequency view for a file at `sample_rate`, when the
    /// picture is of shifted audio. An offset down does not lower it: the view
    /// would move while the offset is dragged, with nothing out of sight.
    fn view_top(self, sample_rate: u32) -> Option<f64> {
        let recording_top = f64::from(sample_rate) / 2.0;
        heard_view_top(recording_top * self.pitch_scale + self.offset_hz.max(0.0))
    }

    /// What a frequency of the picture is multiplied by to give its label.
    pub fn label_scale(self) -> f64 {
        1.0 / self.time_scale
    }

    /// Where a frequency of the recording is drawn in the picture, in Hz.
    /// The recording's own under TE. Under PS the picture is of the shifted
    /// audio, so a 50 kHz call is at 5 kHz at ÷10.
    pub fn picture_hz(self, recording_hz: f64) -> f64 {
        match self.picture {
            Picture::Recording | Picture::ModeOutput => recording_hz,
            Picture::Shifted => recording_hz * self.pitch_scale + self.offset_hz,
        }
    }

    /// The frequency of the recording that the picture draws at
    /// `picture_hz`: the inverse of [`Self::picture_hz`].
    pub fn recording_hz(self, picture_hz: f64) -> f64 {
        match self.picture {
            Picture::Recording | Picture::ModeOutput => picture_hz,
            Picture::Shifted => (picture_hz - self.offset_hz) / self.pitch_scale,
        }
    }

    /// True when the time labels differ from the recording's.
    pub fn scales_time(self) -> bool {
        (self.time_scale - 1.0).abs() > 1e-9
    }

    /// Heard frequency / recording frequency, before the offset.
    fn freq_scale(self) -> f64 {
        self.pitch_scale * self.label_scale()
    }

    /// "recording ÷10", or "(recording ÷10) − 1.5" when 1.5 kHz is taken off
    /// after it: a heard frequency in kHz, from the recording's. The brackets
    /// keep it from reading as ÷(10 − 1.5).
    fn heard_from_recording(self) -> String {
        let scale = self.freq_scale();
        let unscaled = (scale - 1.0).abs() < 1e-9;
        let offset = (self.offset_hz * self.label_scale()).round() as i64;
        let scaled = if unscaled {
            "recording".to_string()
        } else {
            format!("recording {}", op(scale))
        };
        if offset == 0 {
            return scaled;
        }
        let sign = if offset < 0 { '\u{2212}' } else { '+' };
        let khz = crate::format_units::khz_value(offset.abs(), 2);
        if unscaled {
            format!("{scaled} {sign} {khz}")
        } else {
            format!("({scaled}) {sign} {khz}")
        }
    }

    /// "×10" or "÷10": what a recording's time is changed by.
    fn time_op(self) -> String {
        op(self.time_scale)
    }

    /// The note in the spectrogram's top left corner, beside the frequency
    /// strip. It gives the unit, which the axis labels leave out.
    pub fn freq_caption(self) -> String {
        match self.picture {
            Picture::ModeOutput => "heard kHz".to_string(),
            _ => format!("heard kHz = {}", self.heard_from_recording()),
        }
    }

    /// The note at the end of the time strip. `None` when the times are the
    /// recording's own.
    pub fn time_caption(self) -> Option<String> {
        self.scales_time()
            .then(|| format!("heard time = recording {}", self.time_op()))
    }

    /// Why the labels are not of the factor that was set, when they are not.
    fn limit_blurb(self) -> String {
        self.asked_factor.map_or(String::new(), |asked| {
            let (limit, factor) = if self.time_scale > 1.0 {
                ("time expansion", self.time_scale)
            } else {
                ("speed-up", 1.0 / self.time_scale)
            };
            format!(
                "This file plays at {}\u{00D7}, not {}\u{00D7}: the largest {limit} is 256\u{00D7}. ",
                number(factor),
                number(asked)
            )
        })
    }

    /// The sentences in the XForm menu for the Wave view, which has no
    /// frequency axis.
    pub fn time_blurb(self) -> String {
        format!(
            "{}The time axis shows heard time: recording {}.",
            self.limit_blurb(),
            self.time_op()
        )
    }

    /// The sentences in the XForm menu.
    pub fn blurb(self) -> String {
        let time = self.time_op();
        let limit = self.limit_blurb();
        match self.picture {
            _ if !self.scales_time() => format!(
                "The frequency axis shows heard kHz: {}.",
                self.heard_from_recording()
            ),
            Picture::Recording if limit.is_empty() => {
                let freq = op(self.freq_scale());
                if self.time_scale > 1.0 {
                    format!(
                        "Axes show what is heard at {}\u{00D7} time-expansion: frequency {freq}, time {time}.",
                        number(self.time_scale)
                    )
                } else {
                    format!(
                        "Axes show what is heard at {}\u{00D7} speed: frequency {freq}, time {time}.",
                        number(1.0 / self.time_scale)
                    )
                }
            }
            Picture::Recording => format!(
                "{limit}Axes show what is heard: frequency {}, time {time}.",
                op(self.freq_scale())
            ),
            Picture::Shifted => format!(
                "{limit}Axes show what is heard: kHz is {}, time {time}.",
                self.heard_from_recording()
            ),
            Picture::ModeOutput => {
                let mode = if self.mode == PlaybackMode::Heterodyne {
                    "HET"
                } else {
                    "ZC"
                };
                format!(
                    "{limit}Axes show what is heard: {mode} output with frequency {}, time {time}.",
                    op(self.label_scale())
                )
            }
        }
    }
}

/// A factor with no trailing ".0": 10 gives "10", 2.5 gives "2.5".
fn number(factor: f64) -> String {
    if (factor - factor.round()).abs() < 0.005 {
        format!("{factor:.0}")
    } else {
        format!("{factor:.1}")
    }
}

/// "×10" for a scale of 10, "÷10" for a scale of 0.1.
fn op(scale: f64) -> String {
    if scale >= 1.0 {
        format!("\u{00D7}{}", number(scale))
    } else {
        format!("\u{00F7}{}", number(1.0 / scale))
    }
}

/// What a caller of [`mode_axis`] subscribes to.
#[derive(Clone, Copy, PartialEq)]
enum Track {
    /// Nothing.
    No,
    /// The settings and which file is open.
    Settings,
    /// Those and the list of files, which changes whenever any file's
    /// details do. For callers that only redraw labels.
    SettingsAndFiles,
}

/// The open file's sample rate.
fn current_sample_rate(state: &AppState, track: Track) -> Option<u32> {
    let rate_at = |idx: usize, files: &Vec<crate::state::LoadedFile>| {
        files.get(idx).map(|f| f.audio.sample_rate)
    };
    let idx = if track == Track::No {
        state.library.current_index().get_untracked()
    } else {
        state.library.current_index().get()
    };
    if track == Track::SettingsAndFiles {
        state.library.files().with(|files| rate_at(idx?, files))
    } else {
        state
            .library
            .files()
            .with_untracked(|files| rate_at(idx?, files))
    }
}

/// The heard axis of the playback mode, whether or not XForm is on. Every
/// signal is read on each run, so a tracking caller is subscribed to all of
/// them.
fn mode_axis(state: &AppState, track: Track) -> Option<HeardAxis> {
    macro_rules! read {
        ($signal:expr) => {
            if track != Track::No {
                $signal.get()
            } else {
                $signal.get_untracked()
            }
        };
    }
    let mode = read!(state.playback.mode());
    let te_factor = read!(state.transform.te_factor());
    let ps_factor = read!(state.transform.ps_factor());
    let stored_offset = read!(state.transform.ps_offset_hz());
    let after = read!(state.transform.after()).of(mode);
    let band_lo = read!(state.filter.band_ff_freq_lo());
    let sample_rate = current_sample_rate(state, track);
    let (shift, te) = match mode {
        PlaybackMode::TimeExpansion => ((after.pitch, 0.0), te_factor),
        PlaybackMode::PitchShift => {
            let offset = crate::audio::streaming_playback::effective_ps_offset(
                stored_offset,
                band_lo,
                ps_factor,
            );
            ((ps_factor, offset), after.te)
        }
        _ => ((after.pitch, 0.0), after.te),
    };
    HeardAxis::new(mode, shift, te, sample_rate)
}

fn heard_axis_inner(state: &AppState, tracked: bool) -> Option<HeardAxis> {
    // Everything is read before the early return, so a tracked caller is
    // subscribed to every signal on each run.
    let (view, transform) = if tracked {
        (
            state.viewmode.main_view().get(),
            state.display.transform().get(),
        )
    } else {
        (
            state.viewmode.main_view().get_untracked(),
            state.display.transform().get_untracked(),
        )
    };
    let track = if tracked {
        Track::SettingsAndFiles
    } else {
        Track::No
    };
    let axis = mode_axis(state, track).filter(|_| transform)?;
    // XForm does nothing on the Dots view or on the live waterfall, and the
    // Wave view has only a time axis (`heard_time_axis`).
    let live = state.live_view_shown();
    (view.is_spectrogram() && !live).then_some(axis)
}

/// The scale of the axis labels when they give heard values, or `None` when
/// they give the recording's own. Subscribes the calling Effect or Memo.
pub fn heard_axis(state: &AppState) -> Option<HeardAxis> {
    heard_axis_inner(state, true)
}

/// [`heard_axis`] for the time strip, which the Wave view has too.
pub fn heard_time_axis(state: &AppState) -> Option<HeardAxis> {
    if state.viewmode.main_view().get() != MainView::Waveform {
        return heard_axis(state);
    }
    let shown = state.display.transform().get()
        && crate::off::xform(*state).is_none()
        && !state.live_view_shown_tracked();
    mode_axis(state, Track::SettingsAndFiles).filter(|axis| shown && axis.scales_time())
}

/// [`heard_axis`] without subscribing.
pub fn heard_axis_untracked(state: &AppState) -> Option<HeardAxis> {
    heard_axis_inner(state, false)
}

/// The tops the frequency view can snap to when the picture is of pitch-
/// shifted audio, in Hz, smallest first.
const HEARD_VIEW_TOPS: [f64; 3] = [11_000.0, 22_000.0, 44_000.0];

/// The top of the frequency view for a picture whose audio reaches
/// `heard_top_hz`: the smallest of 11, 22 and 44 kHz that holds all of it.
/// `None` when it reaches over 44 kHz, where the view is left as it is.
pub fn heard_view_top(heard_top_hz: f64) -> Option<f64> {
    HEARD_VIEW_TOPS.into_iter().find(|top| heard_top_hz <= *top)
}

/// The frequency view of a picture of pitch-shifted audio: see
/// [`heard_view`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeardView {
    /// The top of the view, in Hz of the picture. Its bottom is 0.
    pub top_hz: f64,
    /// What the view was chosen for. A change in either chooses it again.
    pitch_scale: f64,
    file_id: Option<u64>,
}

/// Under XForm with a pitch shift the picture is of the shifted audio, which
/// fills only the bottom of the recording's frequency range (the bottom
/// sixteenth at ÷16). This is the view that shows it: from 0 to
/// [`heard_view_top`] of the recording's top frequency after the shift.
/// `None` in every other state, and when the shifted audio reaches over
/// 44 kHz.
///
/// The top is taken from the recording's top frequency, not from the HFR
/// band's: the Xform row draws the whole shifted recording, whether or not
/// the EQ row has cut it to the band.
///
/// The value changes only when the state is entered or left, the factor or
/// the open file changes, or a PS offset moves the audio past the top or back
/// under it. `app.rs` sets the view to it on each change and
/// does not save it to the file, so the user's own zoom in between is kept
/// and the file's stored range is what comes back on leaving.
/// Subscribes the calling Memo.
pub fn heard_view(state: &AppState) -> Option<HeardView> {
    let axis = heard_axis(state);
    let sample_rate = current_sample_rate(state, Track::SettingsAndFiles);
    let file_id = state.current_file_id_tracked();
    let axis = axis.filter(|a| a.picture == Picture::Shifted)?;
    let top_hz = axis.view_top(sample_rate?)?;
    Some(HeardView {
        top_hz,
        pitch_scale: axis.pitch_scale,
        file_id,
    })
}

/// A Resampling target rate, given as the rate of the audio heard, as a rate of
/// the picture's audio, for a display whose Xform row is applied. Under TE
/// ×10 the picture is the recording's, and the output's 48 kHz holds what
/// the recording has up to 480 kHz. Other modes keep the rate (a PS picture
/// is already of the audio heard), and 0 (no resampling) stays 0. Reads the
/// mode, the factor of the time expansion and which file is open tracked. It
/// does not subscribe to anything else (the list of files, the PS settings),
/// since every run of the calling Effect redraws the whole picture, and it
/// does not read `display.transform`, which that Effect writes.
pub fn resample_target_in_recording(state: &AppState, heard_rate: u32) -> u32 {
    let mode = state.playback.mode().get();
    let factor = if mode == PlaybackMode::TimeExpansion {
        state.transform.te_factor().get()
    } else {
        state.transform.after().get().of(mode).te
    };
    let sample_rate = current_sample_rate(state, Track::Settings);
    let scale = HeardAxis::new(mode, (PitchFactor::NONE, 0.0), factor, sample_rate)
        .map_or(1.0, |axis| axis.label_scale());
    (f64::from(heard_rate) / scale)
        .round()
        .clamp(0.0, f64::from(u32::MAX)) as u32
}

/// Steps between the frequency labels of an axis in heard values, in Hz.
const HEARD_STEPS: [f64; 8] = [
    100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0, 20_000.0,
];

/// The step between frequency labels on an axis in heard values: the
/// smallest of [`HEARD_STEPS`] that keeps labels at least 40 px apart.
///
/// The recording's own axes step by 10 kHz over a bat recording's range. A
/// heard range is a fraction of that (12.8 kHz for a 256 kHz file at ×10),
/// where those axes' rule (5 kHz steps up to 25 kHz, never under 1 kHz)
/// would leave two labels, or none.
pub fn heard_div_interval(range_hz: f64, height_px: f64) -> f64 {
    let hz_per_px = range_hz.max(1.0) / height_px.max(1.0);
    HEARD_STEPS
        .into_iter()
        .find(|step| step / hz_per_px >= 40.0)
        .unwrap_or(HEARD_STEPS[HEARD_STEPS.len() - 1])
}

/// A frequency label in kHz for a division step: whole kHz for steps of
/// 1 kHz or more ("12"), one decimal for finer steps ("0.5").
pub fn div_label(freq_hz: f64, div_interval: f64) -> String {
    if div_interval < 1_000.0 {
        crate::format_units::khz_value(freq_hz.round() as i64, 1)
    } else {
        crate::canvas::colors::freq_marker_label(freq_hz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn te(factor: f64) -> Option<HeardAxis> {
        HeardAxis::new(
            PlaybackMode::TimeExpansion,
            (PitchFactor::NONE, 0.0),
            factor,
            None,
        )
    }

    fn te_of(rate: u32, factor: f64) -> HeardAxis {
        HeardAxis::new(
            PlaybackMode::TimeExpansion,
            (PitchFactor::NONE, 0.0),
            factor,
            Some(rate),
        )
        .unwrap()
    }

    fn ps(factor: PitchFactor, offset_hz: f64) -> Option<HeardAxis> {
        HeardAxis::new(
            PlaybackMode::PitchShift,
            (factor, offset_hz),
            1.0,
            Some(256_000),
        )
    }

    #[test]
    fn te_slower_divides_frequency_and_multiplies_time() {
        let axis = te(10.0).unwrap();
        assert_eq!(axis.time_scale, 10.0);
        assert_eq!(axis.freq_caption(), "heard kHz = recording ÷10");
        assert_eq!(
            axis.time_caption().as_deref(),
            Some("heard time = recording ×10")
        );
        assert_eq!(axis.picture, Picture::Recording);
        assert!((axis.label_scale() - 0.1).abs() < 1e-12);
        assert_eq!(
            axis.blurb(),
            "Axes show what is heard at 10× time-expansion: frequency ÷10, time ×10."
        );
    }

    #[test]
    fn te_faster_multiplies_frequency_and_divides_time() {
        let axis = te(-4.0).unwrap();
        assert_eq!(axis.label_scale(), 4.0);
        assert_eq!(axis.time_scale, 0.25);
        assert_eq!(axis.freq_caption(), "heard kHz = recording ×4");
        assert_eq!(
            axis.time_caption().as_deref(),
            Some("heard time = recording ÷4")
        );
    }

    /// Pitch shift: the picture is of the shifted audio, so its labels are
    /// not scaled again, and the times are the recording's.
    #[test]
    fn pitch_shift_keeps_the_pictures_frequencies_and_the_recordings_times() {
        let axis = ps(PitchFactor::down(10.0), 0.0).unwrap();
        assert_eq!(axis.time_scale, 1.0);
        assert_eq!(axis.picture, Picture::Shifted);
        assert_eq!(axis.label_scale(), 1.0);
        assert!((axis.picture_hz(50_000.0) - 5_000.0).abs() < 1e-6);
        assert_eq!(axis.freq_caption(), "heard kHz = recording ÷10");
        assert_eq!(axis.time_caption(), None);
        assert_eq!(
            axis.blurb(),
            "The frequency axis shows heard kHz: recording ÷10."
        );

        let up = ps(PitchFactor::up(4.0), 0.0).unwrap();
        assert_eq!(up.freq_caption(), "heard kHz = recording ×4");

        assert_eq!(ps(PitchFactor::NONE, 0.0), None);
    }

    /// The PS shift is added after the division.
    #[test]
    fn pitch_shift_with_a_shift_names_it() {
        let lower = ps(PitchFactor::down(10.0), -1_500.0).unwrap();
        assert_eq!(
            lower.freq_caption(),
            "heard kHz = (recording ÷10) \u{2212} 1.5"
        );
        let higher = ps(PitchFactor::down(10.0), 2_000.0).unwrap();
        assert_eq!(higher.freq_caption(), "heard kHz = (recording ÷10) + 2");
        assert!((higher.picture_hz(50_000.0) - 7_000.0).abs() < 1e-6);
        assert!((higher.recording_hz(7_000.0) - 50_000.0).abs() < 1e-6);
        // The shift alone.
        let only = ps(PitchFactor::NONE, -40_000.0).unwrap();
        assert_eq!(only.freq_caption(), "heard kHz = recording \u{2212} 40");
        assert_eq!(only.picture, Picture::Shifted);
    }

    /// A time expansion added to another mode scales the labels of the
    /// picture that mode makes.
    #[test]
    fn a_time_expansion_after_another_mode_scales_the_labels() {
        let slowed = |mode, pitch, offset| {
            HeardAxis::new(mode, (pitch, offset), 2.0, Some(256_000)).unwrap()
        };
        let ps = slowed(
            PlaybackMode::PitchShift,
            PitchFactor::down(10.0),
            2_000.0,
        );
        assert_eq!(ps.picture, Picture::Shifted);
        assert!((ps.picture_hz(50_000.0) - 7_000.0).abs() < 1e-6);
        assert_eq!(ps.label_scale(), 0.5);
        assert_eq!(ps.freq_caption(), "heard kHz = (recording ÷20) + 1");
        assert_eq!(
            ps.blurb(),
            "Axes show what is heard: kHz is (recording ÷20) + 1, time ×2."
        );
        let het = slowed(PlaybackMode::Heterodyne, PitchFactor::down(4.0), 0.0);
        assert_eq!(het.picture, Picture::ModeOutput);
        assert_eq!(het.picture_hz(50_000.0), 50_000.0);
        assert_eq!(het.freq_caption(), "heard kHz");
        assert_eq!(
            het.blurb(),
            "Axes show what is heard: HET output with frequency ÷2, time ×2."
        );
        // At the recording's speed a HET picture's labels are its own.
        assert_eq!(
            HeardAxis::new(
                PlaybackMode::Heterodyne,
                (PitchFactor::down(4.0), 0.0),
                1.0,
                None
            ),
            None
        );
        // TE with a pitch shift: the picture is of the shifted audio.
        let te = slowed(PlaybackMode::TimeExpansion, PitchFactor::down(4.0), 0.0);
        assert_eq!(te.picture, Picture::Shifted);
        assert_eq!(te.freq_caption(), "heard kHz = recording ÷8");
    }

    /// TE labels use the factor playback really applies, which is 256 at
    /// most, slower or faster.
    #[test]
    fn te_labels_use_the_factor_playback_applies() {
        let slow = te_of(44_100, 10.0);
        assert_eq!(slow.freq_caption(), "heard kHz = recording ÷10");
        assert!(!slow.blurb().contains("This file"));

        let fast = te_of(384_000, -2.0);
        assert_eq!(fast.freq_caption(), "heard kHz = recording ×2");
        assert_eq!(fast.time_caption().unwrap(), "heard time = recording ÷2");
        assert_eq!(
            fast.blurb(),
            "Axes show what is heard at 2× speed: frequency ×2, time ÷2."
        );
        let limited = te_of(384_000, 1_000.0);
        assert_eq!(
            limited.blurb(),
            "This file plays at 256×, not 1000×: the largest time expansion is 256×. \
             Axes show what is heard: frequency ÷256, time ×256."
        );
        // 192 kHz at ×7 is 27 428.57 Hz, cut to 27 428: still "÷7".
        let cut = te_of(192_000, 7.0);
        assert_eq!(cut.freq_caption(), "heard kHz = recording ÷7");
        assert!(!cut.blurb().contains("This file"));
    }

    /// The view's top is the smallest of 11, 22 and 44 kHz that holds the
    /// shifted audio.
    #[test]
    fn heard_view_top_is_the_smallest_that_holds_the_audio() {
        // A 256 kHz file (128 kHz top) at ÷10 and ÷16.
        assert_eq!(heard_view_top(12_800.0), Some(22_000.0));
        assert_eq!(heard_view_top(8_000.0), Some(11_000.0));
        // Never closer than 11 kHz: a 44.1 kHz file at ÷10.
        assert_eq!(heard_view_top(2_205.0), Some(11_000.0));
        assert_eq!(heard_view_top(11_000.0), Some(11_000.0));
        // A 384 kHz file at ÷8 and at ÷4.
        assert_eq!(heard_view_top(24_000.0), Some(44_000.0));
        assert_eq!(heard_view_top(48_000.0), None);
    }

    /// PS ÷16 of a 256 kHz file reaches 8 kHz without an offset.
    #[test]
    fn an_offset_up_raises_the_views_top() {
        let top = |offset_hz| {
            let pitch = (PitchFactor::from_signed(16.0), offset_hz);
            HeardAxis::new(PlaybackMode::PitchShift, pitch, 1.0, Some(256_000))
                .and_then(|axis| axis.view_top(256_000))
        };
        assert_eq!(top(0.0), Some(11_000.0));
        assert_eq!(top(2_500.0), Some(11_000.0));
        assert_eq!(top(10_000.0), Some(22_000.0));
        assert_eq!(top(-1_000.0), Some(11_000.0));
    }

    #[test]
    fn a_factor_of_one_keeps_the_recordings_values() {
        assert_eq!(te(1.0), None);
        assert_eq!(te(-1.0), None);
        assert_eq!(te(0.0), None);
    }

    #[test]
    fn fractional_factors_keep_one_decimal() {
        let axis = te(2.5).unwrap();
        assert_eq!(axis.freq_caption(), "heard kHz = recording ÷2.5");
    }

    #[test]
    fn heard_steps_keep_labels_apart() {
        // A 256 kHz file at ×10 on a 530 px axis: 1 kHz steps, 41 px apart.
        assert_eq!(heard_div_interval(12_800.0, 530.0), 1_000.0);
        // A 384 kHz file at ×10: 1 kHz steps would be 27 px apart.
        assert_eq!(heard_div_interval(19_200.0, 530.0), 2_000.0);
        // Zoomed in to 2 kHz heard.
        assert_eq!(heard_div_interval(2_000.0, 530.0), 200.0);
        assert_eq!(heard_div_interval(300.0, 530.0), 100.0);
        // The recording's range at ÷2, as heard after speeding up.
        assert_eq!(heard_div_interval(192_000.0, 530.0), 20_000.0);
        assert_eq!(div_label(1_500.0, 500.0), "1.5");
        assert_eq!(div_label(2_000.0, 500.0), "2");
        assert_eq!(div_label(12_000.0, 1_000.0), "12");
    }
}
