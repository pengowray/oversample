//! How XForm changes the way the spectrogram's tiles are drawn. The main view
//! and the MP4 export both draw by these rules.

use crate::canvas::spectrogram_renderer::{Colormap, ColormapMode};
use crate::dsp::filters::decimated_rate;
use crate::state::store_fields::*;
use crate::state::{AppState, MainView};
use leptos::prelude::*;

/// The frequency at the top of a file's tiles, in Hz. `file_top` is the top
/// of the file at `sample_rate`. `resample` is the rate that XForm resamples
/// the sound to before the tiles are made, 0 for none.
pub fn tiles_top(file_top: f64, sample_rate: u32, resample: u32) -> f64 {
    match decimated_rate(sample_rate, resample) {
        rate if rate < sample_rate => f64::from(rate) / 2.0,
        _ => file_top,
    }
}

/// What XForm does to a picture of the sound's frequencies. All code that needs
/// to know asks here, because it depends on the view as well as on XForm's
/// switch. What XForm does to a waveform is in `wave_xform`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PictureXform {
    /// XForm is on for the picture, so that a frequency of the picture can be
    /// another one of the recording.
    pub on: bool,
    /// The picture is of the sound after the playback mode.
    pub mode: bool,
    /// The rate the sound is resampled to, 0 for none.
    pub resample: u32,
}

/// Whether the spectrogram's tiles are of the recording itself, also while XForm
/// is on: the Abstract view draws over them. Tracked.
pub fn tiles_are_plain(state: AppState) -> bool {
    state.viewmode.main_view().get() == MainView::Abstract
}

impl PictureXform {
    /// Of the spectrogram's tiles. In a view without tiles this is as for the spectrogram, so that
    /// the tiles are there when the user goes back to it, and for an MP4
    /// export, which has the spectrogram in every view. Tracked.
    pub fn of_tiles(state: AppState) -> Self {
        let (on, mode, resample) = (
            state.display.xform_enabled().get(),
            state.display.transform().get(),
            state.display.decimate_effective().get(),
        );
        if tiles_are_plain(state) {
            Self::default()
        } else {
            Self { on, mode, resample }
        }
    }

    /// Of the main view: nothing in a view that XForm doesn't change
    /// (`MainView::has_xform`). Tracked.
    pub fn of_view(state: AppState) -> Self {
        let tiles = Self::of_tiles(state);
        if state.viewmode.main_view().get().has_xform() {
            tiles
        } else {
            Self::default()
        }
    }

    /// [`PictureXform::of_tiles`], not tracked.
    pub fn of_tiles_now(state: AppState) -> Self {
        untrack(|| Self::of_tiles(state))
    }

    /// [`PictureXform::of_view`], not tracked.
    pub fn of_view_now(state: AppState) -> Self {
        untrack(|| Self::of_view(state))
    }
}

/// XForm's gain for the picture in dB, and whether the picture is scaled by the
/// level of the file. Tracked.
pub fn gain(state: AppState) -> (f32, bool) {
    let gain = (
        state.display.gain_boost().get(),
        state.display.auto_gain().get(),
    );
    if tiles_are_plain(state) {
        (0.0, false)
    } else {
        gain
    }
}

/// The colours of the spectrogram: `normal`, or with HFR on the colours and
/// the band (Hz) of `hfr`. Outside the band the picture is grey, except when
/// XForm has `changed` it ([`PictureXform::on`]). `top` is from [`tiles_top`].
pub fn colours(
    normal: Colormap,
    hfr: Option<(Colormap, (f64, f64))>,
    top: f64,
    changed: bool,
) -> ColormapMode {
    match hfr {
        None => ColormapMode::Uniform(normal),
        Some((colormap, (lo, hi))) if hi > lo && !changed => ColormapMode::HfrFocus {
            colormap,
            band_ff_lo_frac: lo / top,
            band_ff_hi_frac: hi / top,
        },
        Some((colormap, _)) => ColormapMode::Uniform(colormap),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampled_tiles_end_at_half_the_rate_they_are_resampled_to() {
        let top = |rate: u32, resample| tiles_top(f64::from(rate) / 2.0, rate, resample);
        assert_eq!(top(384_000, 0), 192_000.0);
        assert_eq!(top(384_000, 48_000), 24_000.0);
        // Every 5th sample of 250 kHz is kept.
        assert_eq!(top(250_000, 48_000), 25_000.0);
        // Not resampled up, nor by less than half.
        assert_eq!(top(44_100, 48_000), 22_050.0);
        assert_eq!(top(48_000, 44_100), 24_000.0);
    }

    #[test]
    fn the_hfr_band_has_its_own_colours_only_in_a_picture_of_the_recording() {
        let hfr = Some((Colormap::Viridis, (24_000.0, 48_000.0)));
        let of = |hfr, changed| colours(Colormap::Inferno, hfr, 96_000.0, changed);
        assert!(matches!(
            of(hfr, false),
            ColormapMode::HfrFocus { band_ff_lo_frac, band_ff_hi_frac, .. }
                if band_ff_lo_frac == 0.25 && band_ff_hi_frac == 0.5
        ));
        for mode in [of(hfr, true), of(hfr.map(|(c, _)| (c, (0.0, 0.0))), false)] {
            assert!(matches!(mode, ColormapMode::Uniform(Colormap::Viridis)));
        }
        assert!(matches!(
            of(None, false),
            ColormapMode::Uniform(Colormap::Inferno)
        ));
    }
}
