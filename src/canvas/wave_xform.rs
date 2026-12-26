//! What XForm does to the samples that a waveform is drawn from.
//!
//! The stages that are on in the XForm menu run on the samples with the
//! functions playback uses, in playback's order: PASS filter, notch filter
//! and noise reduction, then the playback mode. The low-pass of Resampling
//! comes last. `wave_cells` runs them on each slice it reads and keeps the
//! result, so Gain is left out here and applied when the wave is drawn. A
//! time expansion leaves the samples as they are: it changes the time labels
//! (`crate::heard_axis`).

use std::sync::Arc;

use leptos::prelude::*;

use crate::audio::playback::{effective_selection, snapshot_dsp_params};
use crate::audio::streaming_playback::{apply_dsp_mode, apply_filters, PlaybackParams};
use crate::components::app::resolve_display_stages;
use crate::dsp::filters::{decimated_rate, decimation_lowpass, BandMode};
use crate::dsp::heterodyne::CombTuning;
use crate::dsp::pitch_shift::PitchFactor;
use crate::dsp::zc_divide::THRESHOLD_BLOCK_SAMPLES;
use crate::state::store_fields::*;
use crate::state::{AppState, DisplayFilterMode, FilterQuality, PlaybackMode, Selection};

/// Samples read before and after a piece, so that the filters have settled
/// and the pitch shifter, HET's comb and the noise reduction know the sound
/// around it.
const PAD: u64 = 8192;
/// Reads start at a multiple of this many samples. The noise reduction's and
/// the pitch shifter's blocks are then at the same samples in every read.
const GRID: u64 = 4096;

/// The XForm stages that change a wave's samples.
#[derive(Debug)]
pub struct WaveXform {
    /// Playback's settings, with the stages that are off taken out.
    params: PlaybackParams,
    /// The rate the sound is resampled to, 0 for none.
    resample: u32,
    /// `params` without the learned noise floor, and `resample`, as text.
    id: String,
}

impl PartialEq for WaveXform {
    /// Whether both give the same samples.
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
            || (self.id == other.id
                && self.params.noise_reduce_floor == other.params.noise_reduce_floor)
    }
}

impl WaveXform {
    /// `None` when no stage changes the samples of a file at `sample_rate`.
    pub(crate) fn new(mut params: PlaybackParams, resample: u32, sample_rate: u32) -> Option<Self> {
        keep_used(&mut params, sample_rate);
        let resample = match decimated_rate(sample_rate, resample) {
            rate if rate < sample_rate => rate,
            _ => 0,
        };
        let changes = params.filter_enabled
            || params.notch_enabled
            || params.noise_reduce_enabled
            || params.mode != PlaybackMode::Normal
            || !params.pitch().is_bypass()
            || resample > 0;
        if !changes {
            return None;
        }
        let floor = params.noise_reduce_floor.take();
        let id = format!("{params:?} {resample}");
        params.noise_reduce_floor = floor;
        Some(Self {
            params,
            resample,
            id,
        })
    }

    /// Whether left and right are both made from the two channels mixed: HET's
    /// comb with its bands spread from left to right.
    pub fn makes_stereo(&self, sample_rate: u32) -> bool {
        self.params.makes_stereo(sample_rate)
    }

    /// Whether the sound is at other frequencies than in the recording, so
    /// that the HFR band does not say where it is.
    pub fn moves_frequencies(&self) -> bool {
        self.params.mode != PlaybackMode::Normal || !self.params.pitch().is_bypass()
    }

    /// Whether the wave is made of clicks (ZC).
    pub fn is_zc(&self) -> bool {
        self.params.mode == PlaybackMode::ZeroCrossing
    }

    /// The samples to read, `(first, end)`, for the wave of `start..end` of a
    /// recording of `total` samples.
    pub fn read_range(&self, start: u64, end: u64, total: u64) -> (u64, u64) {
        if self.is_zc() {
            // ZC takes its trigger level from each block of the recording.
            // With whole blocks the clicks are the same at every zoom, and
            // the same as in the Dots view. A last block shorter than half a
            // block is part of the one before it.
            let block = THRESHOLD_BLOCK_SAMPLES as u64;
            let count = ((total + block / 2) / block).max(1);
            let block_of = |at: u64| (at / block).min(count - 1);
            let last = block_of(end.saturating_sub(1));
            let read_end = if last + 1 == count {
                total
            } else {
                (last + 1) * block
            };
            return (block_of(start.saturating_sub(PAD)) * block, read_end);
        }
        (
            start.saturating_sub(PAD) / GRID * GRID,
            (end + PAD).min(total),
        )
    }

    /// `samples`, read from sample `start` of the recording, after the stages.
    /// `side` is 0 for left and 1 for right.
    pub fn apply(&self, samples: &[f32], start: u64, sample_rate: u32, side: usize) -> Vec<f32> {
        let filtered = apply_filters(samples, sample_rate, &self.params);
        let mut out = apply_dsp_mode(&filtered, sample_rate, &self.params, start, side);
        decimation_lowpass(&mut out, sample_rate, self.resample);
        out
    }
}

/// Sets every setting of `params` that has no effect on the samples to a fixed
/// value, so that changing it does not work the wave out again.
fn keep_used(params: &mut PlaybackParams, sample_rate: u32) {
    params.te_factor = 1.0;
    params.after.te = 1.0;
    if params.mode != PlaybackMode::Heterodyne {
        params.het_freq = 0.0;
        params.het_cutoff = 0.0;
        params.het_comb_count = 1;
        params.het_comb_spacing = 0.0;
        params.ssb_comb_band = None;
        params.het_comb = CombTuning::default();
        // The selection's band tunes HET. In the other modes it is a filter
        // for playing the selection alone, and the wave is of the file.
        params.sel_freq_low = 0.0;
        params.sel_freq_high = 0.0;
        params.has_selection = false;
    }
    if params.mode != PlaybackMode::PitchShift {
        params.ps_factor = PitchFactor::NONE;
        params.ps_offset_hz = 0.0;
    }
    if params.mode != PlaybackMode::ZeroCrossing {
        params.zc_factor = 1.0;
        params.zc_lowest_bat_hz = 0.0;
        params.zc_reference = 0.0;
    }
    match params.mode {
        PlaybackMode::TimeExpansion => params.mode = PlaybackMode::Normal,
        PlaybackMode::PitchShift if params.ps_factor.is_bypass() && params.ps_offset_hz == 0.0 => {
            params.mode = PlaybackMode::Normal;
        }
        _ => {}
    }
    if !params.filter_enabled {
        params.filter_freq_low = 0.0;
        params.filter_freq_high = 0.0;
        params.filter_db_below = 0.0;
        params.filter_db_selected = 0.0;
        params.filter_db_harmonics = 0.0;
        params.filter_db_above = 0.0;
        params.filter_band_mode = BandMode::default();
        params.filter_quality = FilterQuality::Fast;
    }
    if !params.notch_enabled {
        params.notch_bands.clear();
    }
    params.notch_bands.retain(|b| b.enabled);
    params.notch_enabled = !params.notch_bands.is_empty();
    // A floor learned at another rate is not applied to the sound either.
    params.noise_reduce_enabled = params.noise_reduce_enabled
        && params.noise_reduce_strength > 0.0
        && params
            .noise_reduce_floor
            .as_ref()
            .is_some_and(|f| f.sample_rate == sample_rate);
    if !params.noise_reduce_enabled {
        params.noise_reduce_strength = 0.0;
        params.noise_reduce_floor = None;
    }
}

/// The frequencies that HET is tuned to by the selection, when it has any.
pub type SelectionBand = (Option<f64>, Option<f64>);

/// The band of the selection that HET follows, as for the spectrogram's tiles
/// (`tile_scheduler`): while the pointer is down the band stays as it was, so
/// the wave is worked out once the selection is drawn.
pub fn selection_band(state: AppState) -> Memo<Option<SelectionBand>> {
    Memo::new(move |before: Option<&Option<SelectionBand>>| {
        let _ = (
            state.interaction.selection().get(),
            state.interaction.active_focus().get(),
            state.annotations.selected_ids().get(),
        );
        // The band of a selected annotation can change.
        state.annotations.store().track();
        match before {
            Some(before) if state.interaction.pointer_is_down().get() => *before,
            _ => selection_band_now(state),
        }
    })
}

/// [`selection_band`] now. Not tracked.
pub fn selection_band_now(state: AppState) -> Option<SelectionBand> {
    effective_selection(&state)
        .map(|sel| (sel.freq_low, sel.freq_high))
        .filter(|(lo, hi)| lo.is_some() || hi.is_some())
}

/// What XForm does to the samples of a file at `sample_rate`: `None` while
/// XForm is off or no stage changes them. `left_right` is for a wave of both
/// channels: the bands of HET's comb are then on the sides they are played
/// from, and not all in one wave. Tracked.
pub fn current(
    state: AppState,
    sample_rate: u32,
    selection: Option<SelectionBand>,
    left_right: bool,
) -> Option<Arc<WaveXform>> {
    if !state.display.xform_enabled().get() {
        return None;
    }
    track_settings(state);
    let stages = resolve_display_stages(&state);
    let selection = selection.map(|(freq_low, freq_high)| Selection {
        freq_low,
        freq_high,
        ..Default::default()
    });
    let mut params = snapshot_dsp_params(&state, selection, sample_rate);
    params.filter_enabled &= stages.pass;
    params.notch_enabled &= stages.notch;
    params.noise_reduce_enabled = stages.noise_reduction;
    if state.display.filter_nr().get() != DisplayFilterMode::Same {
        // Learned by `app.rs` while the row is on Auto.
        params.noise_reduce_floor = state.display.auto_noise_floor().get();
    }
    if !stages.mode {
        params.mode = PlaybackMode::Normal;
        params.after = crate::after_mode::AfterMode::NONE;
    }
    params.het_comb.left_to_right &= left_right;
    let resample = state.display.decimate_effective().get();
    WaveXform::new(params, resample, sample_rate).map(Arc::new)
}

/// The gain of XForm in dB, on top of Waveform Gain.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct XformGain {
    pub db: f64,
    /// `db` is from the level of the file.
    pub auto: bool,
}

impl XformGain {
    /// 0 dB while XForm is off. Tracked.
    pub fn current(state: AppState) -> Self {
        Self {
            db: f64::from(state.display.gain_boost().get()),
            auto: state.display.auto_gain().get(),
        }
    }

    /// Waveform Gain, `gain_db`, with this added. `auto_gain` is whether
    /// `gain_db` is from its Auto setting: when both are from the level of the
    /// file, the file is raised once.
    pub fn over(self, gain_db: f64, auto_gain: bool) -> f64 {
        if auto_gain && self.auto {
            self.db
        } else {
            gain_db + self.db
        }
    }
}

/// Subscribes to everything `snapshot_dsp_params` reads.
fn track_settings(state: AppState) {
    let (t, f) = (state.transform, state.filter);
    let mode = state.playback.mode().get();
    let _ = (
        t.het_frequency().get(),
        t.het_cutoff().get(),
        t.het_comb_count().get(),
        t.het_comb_spacing().get(),
        t.het_ssb_comb().get(),
        t.het_comb().get(),
        t.ps_factor().get(),
        t.ps_offset_hz().get(),
        t.zc_factor().get(),
        t.after().get(),
    );
    let _ = (
        f.enabled().get(),
        f.freq_low().get(),
        f.freq_high().get(),
        f.db_below().get(),
        f.db_selected().get(),
        f.db_harmonics().get(),
        f.db_above().get(),
        f.band_mode().get(),
        f.quality().get(),
        f.band_ff_freq_lo().get(),
        f.band_ff_freq_hi().get(),
    );
    state.notch.enabled().track();
    state.notch.bands().track();
    state.noise_reduce.enabled().track();
    state.noise_reduce.strength().track();
    state.noise_reduce.floor().track();
    if mode == PlaybackMode::ZeroCrossing {
        let _ = (state.lowest_bat_hz(), state.zc_reference());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::after_mode::AfterMode;

    const RATE: u32 = 256_000;

    fn params(mode: PlaybackMode) -> PlaybackParams {
        PlaybackParams {
            het_freq: 40_000.0,
            het_cutoff: 15_000.0,
            zc_factor: 8.0,
            ..PlaybackParams::preview(mode, 10.0, PitchFactor::down(10.0), None, 0.0)
        }
    }

    fn of(params: PlaybackParams) -> Option<WaveXform> {
        WaveXform::new(params, 0, RATE)
    }

    #[test]
    fn time_expansion_and_one_to_one_leave_the_samples_alone() {
        assert!(of(params(PlaybackMode::Normal)).is_none());
        assert!(of(params(PlaybackMode::TimeExpansion)).is_none());
        let none = PlaybackParams {
            ps_factor: PitchFactor::NONE,
            ..params(PlaybackMode::PitchShift)
        };
        assert!(of(none).is_none());
        // A pitch shift added to TE does change them.
        let shifted = PlaybackParams {
            after: AfterMode {
                pitch: PitchFactor::down(2.0),
                te: 1.0,
            },
            ..params(PlaybackMode::TimeExpansion)
        };
        assert!(of(shifted).is_some_and(|x| x.moves_frequencies()));
        // Resampling to the file's own rate or above does nothing.
        let resampled = |rate| WaveXform::new(params(PlaybackMode::Normal), rate, RATE).is_some();
        assert!(resampled(48_000));
        assert!(!resampled(RATE) && !resampled(384_000));
        let low = WaveXform::new(params(PlaybackMode::Normal), 48_000, RATE);
        assert!(low.is_some_and(|x| !x.moves_frequencies()));
    }

    #[test]
    fn only_settings_in_use_make_a_new_wave() {
        let pass = |filter_freq_high| PlaybackParams {
            filter_enabled: true,
            filter_freq_low: 20_000.0,
            filter_freq_high,
            ..params(PlaybackMode::Normal)
        };
        // The HET frequency and the TE factor are not heard in 1:1.
        let tuned = PlaybackParams {
            het_freq: 55_000.0,
            te_factor: 20.0,
            ..pass(60_000.0)
        };
        assert_eq!(of(pass(60_000.0)), of(tuned));
        assert_ne!(of(pass(60_000.0)), of(pass(70_000.0)));
        let het = |het_freq| PlaybackParams {
            het_freq,
            ..params(PlaybackMode::Heterodyne)
        };
        assert_ne!(of(het(40_000.0)), of(het(41_000.0)));
    }

    #[test]
    fn reads_have_room_for_the_filters_and_start_on_the_grid() {
        let x = of(params(PlaybackMode::PitchShift)).unwrap();
        assert_eq!(x.read_range(0, 65_536, 1_000_000), (0, 73_728));
        let (a, b) = x.read_range(100_000, 165_536, 1_000_000);
        assert!(a % GRID == 0 && a + PAD <= 100_000 && b == 165_536 + PAD);
        assert_eq!(x.read_range(900_000, 1_000_000, 1_000_000).1, 1_000_000);
    }

    #[test]
    fn zc_reads_whole_blocks() {
        let x = of(params(PlaybackMode::ZeroCrossing)).unwrap();
        assert_eq!(x.read_range(0, 1_000, 1_000_000), (0, 96_000));
        assert_eq!(x.read_range(100_000, 200_000, 1_000_000), (0, 288_000));
        assert_eq!(x.read_range(110_000, 192_000, 1_000_000), (96_000, 192_000));
        // The last 40,000 samples are part of the block before them.
        assert_eq!(
            x.read_range(985_000, 1_000_000, 1_000_000),
            (960_000 - 96_000, 1_000_000)
        );
        assert_eq!(x.read_range(10, 20, 30), (0, 30));
    }
}
