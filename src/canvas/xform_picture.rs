//! How XForm changes the way the spectrogram's tiles are drawn. The main view
//! and the MP4 export both draw by these rules.

use crate::canvas::spectrogram_renderer::{Colormap, ColormapMode};
use crate::dsp::filters::decimated_rate;
use crate::state::store_fields::*;
use crate::state::AppState;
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

/// Whether XForm is on or the sound is resampled, so that a frequency of the
/// picture can be another one of the recording. Not tracked.
pub fn changed(state: AppState) -> bool {
    state.display.transform().get_untracked()
        || state.display.xform_enabled().get_untracked()
        || state.display.decimate_effective().get_untracked() > 0
}

/// The colours of the spectrogram: `normal`, or with HFR on the colours and
/// the band (Hz) of `hfr`. Outside the band the picture is grey, except when
/// XForm has `changed` it. `top` is from [`tiles_top`].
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
