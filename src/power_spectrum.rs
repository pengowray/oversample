//! The power spectrum of a part of the sound, as the Power spectrum tab
//! measures it: of the recording as it is, or after the playback filters that
//! the tab was asked to include.

use crate::dsp::filters::apply_eq_filter;
use crate::dsp::filters::BandMode;
use crate::dsp::notch::{apply_notch_filters, NoiseBand};
use crate::dsp::psd::{Psd, PsdResult, PsdSum};
use crate::dsp::spectral_sub::{apply_spectral_subtraction, NoiseFloor};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::measure::{Cut, Measure, Pace, PieceSound, Pieces};

/// Samples filtered between two pauses.
const BLOCK: usize = 16_384;
/// Samples before each block that the filters settle on, as in playback.
const WARM_UP: usize = 4_096;
/// Samples after each block: the filters that work in frames need them.
const AFTER: usize = 2_048;

/// The tab's settings, with the values of the playback filters it includes.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub nfft: usize,
    notch: Option<Vec<NoiseBand>>,
    /// The learned noise and how much of it to take away.
    noise: Option<(NoiseFloor, f64)>,
    eq: Option<Eq>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Eq {
    low_hz: f64,
    high_hz: f64,
    below_db: f64,
    selected_db: f64,
    harmonics_db: f64,
    above_db: f64,
    mode: BandMode,
}

impl Settings {
    /// As the tab and the playback filters are now. Tracked, but only for
    /// the filters that are included.
    pub fn now(state: AppState) -> Self {
        let notch = (state.psd.apply_notch().get() && state.notch.enabled().get())
            .then(|| state.notch.bands().get())
            .filter(|b| !b.is_empty());
        let noise = (state.psd.apply_nr().get() && state.noise_reduce.enabled().get())
            .then(|| {
                let floor = state.noise_reduce.floor().get()?;
                Some((floor, state.noise_reduce.strength().get()))
            })
            .flatten();
        let f = state.filter;
        let eq = (state.psd.apply_eq().get() && f.enabled().get()).then(|| Eq {
            low_hz: f.freq_low().get(),
            high_hz: f.freq_high().get(),
            below_db: f.db_below().get(),
            selected_db: f.db_selected().get(),
            harmonics_db: f.db_harmonics().get(),
            above_db: f.db_above().get(),
            mode: f.band_mode().get(),
        });
        Self {
            nfft: state.psd.nfft().get(),
            notch,
            noise,
            eq,
        }
    }

    fn filters(&self) -> bool {
        self.notch.is_some() || self.noise.is_some() || self.eq.is_some()
    }

    fn filtered(&self, samples: &[f32], rate: u32) -> Vec<f32> {
        let mut out = samples.to_vec();
        if let Some(bands) = &self.notch {
            out = apply_notch_filters(&out, rate, bands);
        }
        if let Some((floor, strength)) = &self.noise {
            out = apply_spectral_subtraction(&out, rate, floor, *strength, 0.01);
        }
        if let Some(e) = self.eq {
            out = apply_eq_filter(
                &out,
                rate,
                e.low_hz,
                e.high_hz,
                e.below_db,
                e.selected_db,
                e.harmonics_db,
                e.above_db,
                e.mode,
            );
        }
        out
    }
}

/// [`Psd`] after [`Settings`]' filters. Peaks are looked for in the range of
/// `Join`, in Hz.
pub struct PowerSpectrum;

impl Measure for PowerSpectrum {
    const NAME: &'static str = "power spectrum";
    type Settings = Settings;
    type Join = Option<(f64, f64)>;
    type Piece = PsdSum;
    type Out = PsdResult;

    fn cut(s: &Settings, rate: u32, total: u64) -> Cut {
        let cut = Psd::cut(&s.nfft, rate, total);
        if !s.filters() {
            return cut;
        }
        Cut {
            lead: WARM_UP as u64,
            trail: cut.trail + AFTER as u64,
            ..cut
        }
    }

    async fn piece(s: &Settings, sound: &PieceSound<'_>, pace: &impl Pace) -> Option<PsdSum> {
        if !s.filters() {
            return Psd::piece(&s.nfft, sound, pace).await;
        }
        let read = &sound.views[0];
        let skip = (sound.span.start - sound.span.from) as usize;
        // What the last frame that starts in the piece needs.
        let end = (skip + sound.span.len() as usize + s.nfft).min(read.len());
        let mut out = Vec::with_capacity(end - skip);
        let mut at = skip;
        while at < end {
            let from = at.saturating_sub(WARM_UP);
            let to = (at + BLOCK).min(end);
            let block = s.filtered(&read[from..(to + AFTER).min(read.len())], sound.rate);
            out.extend_from_slice(&block[at - from..to - from]);
            at = to;
            pace.rest().await?;
        }
        let mut span = sound.span;
        span.from = span.start;
        span.to = span.start + out.len() as u64;
        let views = [out];
        let filtered = PieceSound {
            span,
            views: &views,
            ..*sound
        };
        Psd::piece(&s.nfft, &filtered, pace).await
    }

    fn bytes(piece: &PsdSum) -> usize {
        Psd::bytes(piece)
    }

    fn join(s: &Settings, range: &Self::Join, pieces: &Pieces<'_, PsdSum>) -> PsdResult {
        Psd::join(&s.nfft, range, pieces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oversample_core::measure::testing::{run, run_in_one};

    #[test]
    fn a_filtered_spectrum_is_the_same_in_pieces() {
        let rate = 256_000;
        let samples: Vec<f32> = (0..700_000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 16) as f32 / 65_536.0 - 0.5)
            .collect();
        let views = [samples];
        let settings = Settings {
            nfft: 1024,
            notch: None,
            noise: None,
            eq: Some(Eq {
                low_hz: 20_000.0,
                high_hz: 60_000.0,
                below_db: -60.0,
                selected_db: 0.0,
                harmonics_db: -30.0,
                above_db: -40.0,
                mode: BandMode::ThreeBand,
            }),
        };
        let part = (100_000, 700_000);
        let a = run::<PowerSpectrum>(&settings, &None, &views, rate, part);
        let b = run_in_one::<PowerSpectrum>(&settings, &None, &views, rate, part);
        // Which frames there are differs by one: the part starts inside a
        // piece.
        assert!(a.frame_count.abs_diff(b.frame_count) <= 1);
        for (hz, x, y) in (0..=512).map(|i| (i * 250, a.power_db[i], b.power_db[i])) {
            // The bins beside a band's edge are on its slope.
            if [20_000, 60_000]
                .iter()
                .all(|e: &i32| (hz as i32 - e).abs() > 1_000)
            {
                assert!((x - y).abs() < 0.2, "{hz} Hz: {x} {y}");
            }
        }
        let level = |hz: usize| a.power_db[hz / 250];
        assert!(level(40_000) - level(100_000) > 35.0);
    }
}
