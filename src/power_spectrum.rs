//! The power spectrum of a part of the sound, as the Power spectrum tab
//! measures it: of the recording as it is, or after the playback filters that
//! the tab was asked to include.

use crate::dsp::filters::apply_eq_filter;
use crate::dsp::filters::BandMode;
use crate::dsp::notch::{apply_notch_filters, NoiseBand};
use crate::dsp::psd::{Psd, PsdResult, PsdSum};
use crate::dsp::spectral_sub::{apply_spectral_subtraction, NoiseFloor};
use crate::format_units::khz_range;
use crate::kept::makers::Row;
use crate::kept::measured::{Again, KeptMeasure, Measured, NewSet};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::measure::{Cut, Measure, Pace, PieceSound, Pieces};
use serde::{Deserialize, Serialize};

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

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Eq {
    low_hz: f64,
    high_hz: f64,
    below_db: f64,
    selected_db: f64,
    harmonics_db: f64,
    above_db: f64,
    #[serde(with = "band_count")]
    mode: BandMode,
}

/// The EQ's number of bands: 2, 3 or 4.
mod band_count {
    use super::BandMode;
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(m: &BandMode, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(match m {
            BandMode::TwoBand => 2,
            BandMode::ThreeBand => 3,
            BandMode::FourBand => 4,
        })
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<BandMode, D::Error> {
        match u8::deserialize(d)? {
            2 => Ok(BandMode::TwoBand),
            3 => Ok(BandMode::ThreeBand),
            4 => Ok(BandMode::FourBand),
            n => Err(D::Error::custom(format!("{n} bands"))),
        }
    }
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

/// "Peak kHz" in the Power spectrum tab: the frequencies that peaks are looked
/// for in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeakRange {
    /// The part's own when it has some, else the HFR band.
    Auto,
    All,
    /// The part's own: of a selection, an annotation, a pulse or a call.
    Part,
    /// The HFR band.
    Band,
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

/// Colours of the peaks, the highest first.
const PEAK_COLOURS: [&str; 8] = [
    "#ff4444", "#ff8844", "#ffaa44", "#44aaff", "#aa44ff", "#44ffaa", "#ff44aa", "#88ff44",
];

pub fn peak_colour(i: usize) -> &'static str {
    PEAK_COLOURS[i.min(PEAK_COLOURS.len() - 1)]
}

/// [`Settings`] and the range of the peaks, in a `.batm` file. Hz are of the
/// rate the recording was read at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    nfft: usize,
    /// Peaks were looked for in these frequencies only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    peaks_in_hz: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notch: Option<Vec<NoiseBand>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    eq: Option<Eq>,
    /// The strength of the noise reduction. The noise floor it used is not in
    /// the record, so such a set can't be regenerated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    noise_reduction: Option<f64>,
}

impl KeptMeasure for PowerSpectrum {
    const ID: &'static str = "power-peaks-1";
    const TITLE: &'static str = "Power spectrum peaks";
    type Saved = Saved;
    type Extra = ();

    async fn extra(_: &Saved, _: &Again, _: &Measured, _: impl Fn(f64)) -> Option<()> {
        Some(())
    }

    fn save(s: &Settings, range: &Self::Join, _: &()) -> Saved {
        Saved {
            nfft: s.nfft,
            peaks_in_hz: *range,
            notch: s.notch.clone(),
            eq: s.eq,
            noise_reduction: s.noise.as_ref().map(|n| n.1),
        }
    }

    fn load(saved: Saved) -> Result<(Settings, Self::Join), String> {
        if saved.noise_reduction.is_some() {
            return Err(
                "made with noise reduction, and its noise floor is not in the record".to_string(),
            );
        }
        let settings = Settings {
            nfft: saved.nfft,
            notch: saved.notch,
            noise: None,
            eq: saved.eq,
        };
        Ok((settings, saved.peaks_in_hz))
    }

    fn rows(saved: &Saved) -> Vec<Row> {
        let mut rows = vec![("NFFT", saved.nfft.to_string())];
        if let Some((lo, hi)) = saved.peaks_in_hz {
            rows.push(("Peaks from", khz_range(lo as i64, hi as i64, 1)));
        }
        if saved.eq.is_some() {
            rows.push(("EQ", "On".to_string()));
        }
        if let Some(bands) = &saved.notch {
            let s = if bands.len() == 1 { "" } else { "s" };
            rows.push(("Notch", format!("{} band{s}", bands.len())));
        }
        if saved.noise_reduction.is_some() {
            rows.push(("Noise reduction", "On".to_string()));
        }
        rows
    }

    /// For each peak a line at its frequency, and its two bandwidths.
    fn annotate(psd: &PsdResult, _: &(), set: &mut NewSet) {
        if psd.peaks.is_empty() {
            return;
        }
        let part = set.part;
        set.group(Self::TITLE);
        for (i, peak) in psd.peaks.iter().enumerate() {
            let n = i + 1;
            let (hz, half) = (peak.freq_hz, psd.freq_resolution);
            set.region(
                part,
                Some(((hz - half).max(0.0), hz + half)),
                format!("F{n} {:.1} kHz ({:.1} dB)", hz / 1000.0, peak.power_db),
                Some(peak_colour(i)),
            );
            for (range, name, colour) in [
                (peak.bw_6db, "-6 dB", "#44aa66"),
                (peak.bw_10db, "-10 dB", "#aaaa44"),
            ] {
                if let Some((lo, hi)) = range {
                    let label = format!("F{n} {name}: {:.1} kHz", (hi - lo) / 1000.0);
                    set.region(part, Some((lo, hi)), label, Some(colour));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_settings_are_read_back() {
        let settings = Settings {
            nfft: 2048,
            notch: Some(vec![]),
            noise: None,
            eq: Some(Eq {
                low_hz: 20_000.0,
                high_hz: 60_000.0,
                below_db: -60.0,
                selected_db: 0.0,
                harmonics_db: -30.0,
                above_db: -40.0,
                mode: BandMode::FourBand,
            }),
        };
        let range = Some((15_000.0, 96_000.0));
        let value =
            crate::kept::record::to_file_value(&PowerSpectrum::save(&settings, &range, &()));
        let back: Saved = crate::kept::makers::read(&value).unwrap();
        assert_eq!(PowerSpectrum::load(back), Ok((settings, range)));
        let old: Saved = yaml_serde::from_str("nfft: 512").unwrap();
        assert_eq!(PowerSpectrum::rows(&old), [("NFFT", "512".to_string())]);
    }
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
        // The filter is in it. Its FFT frames do not reach the 40 dB set.
        let below = level(40_000) - level(100_000);
        assert!(below > 20.0, "{below}");
    }
}
