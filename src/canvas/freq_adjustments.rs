use crate::canvas::display_dc::{self, DcTarget};
use crate::canvas::xform_picture::tiles_are_plain;
use crate::dsp::dc_offset::floor_without_offset;
use crate::dsp::filters::harmonics_band_bounds;
use crate::dsp::spectral_sub::NoiseFloor;
use crate::state::store_fields::*;
use crate::state::{AppState, DisplayFilterMode};
use leptos::prelude::*;
use std::cell::RefCell;

/// The offset the display removes from the current file in the current
/// channel view: 0 for live and in-app recordings, `None` until measured.
fn current_display_offset(state: &AppState) -> Option<f32> {
    let idx = state.library.current_index().get_untracked()?;
    let view = state.viewmode.channel_view().get_untracked();
    let (target, view) = state.library.files().with_untracked(|files| {
        files
            .get(idx)
            .map(|f| (DcTarget::of(f), f.audio.source.shown_view(view)))
    })?;
    display_dc::known_offset(target, view)
}

/// Maps a frequency of the picture to the recording's frequency drawn there.
/// They differ under XForm with pitch shift, where the picture is of the
/// shifted audio: at ÷8, the row at 2.5 kHz shows the recording's 20 kHz.
/// The PASS band and the notch bands are set in the recording's Hz, so each
/// row is compared with them by its recording frequency. Without this the
/// band 18 to 25 kHz was left uncut at 18 to 24 kHz of the shifted picture,
/// which showed as a solid band of noise.
fn row_to_recording(state: &AppState) -> impl Fn(f64) -> f64 {
    let axis = crate::heard_axis::heard_axis_untracked(state);
    move |picture_hz| axis.map_or(picture_hz, |a| a.recording_hz(picture_hz))
}

thread_local! {
    /// Cache for freq_adjustments: (fingerprint, result).
    /// Avoids recomputing on every scroll when only the viewport changed.
    static FREQ_ADJ_CACHE: RefCell<Option<(u64, Option<Vec<f32>>)>> = const { RefCell::new(None) };
}

/// Build a fingerprint of all inputs that affect freq_adjustments.
fn freq_adj_fingerprint(state: &AppState, file_max_freq: f64, tile_height: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    file_max_freq.to_bits().hash(&mut h);
    tile_height.hash(&mut h);
    state.display.eq().get_untracked().hash(&mut h);
    state.display.noise_filter().get_untracked().hash(&mut h);
    state.filter.enabled().get_untracked().hash(&mut h);
    state
        .filter
        .freq_low()
        .get_untracked()
        .to_bits()
        .hash(&mut h);
    state
        .filter
        .freq_high()
        .get_untracked()
        .to_bits()
        .hash(&mut h);
    (state.filter.db_below().get_untracked() as i32).hash(&mut h);
    (state.filter.db_selected().get_untracked() as i32).hash(&mut h);
    (state.filter.db_harmonics().get_untracked() as i32).hash(&mut h);
    (state.filter.db_above().get_untracked() as i32).hash(&mut h);
    state.filter.band_mode().get_untracked().hash(&mut h);
    state.notch.enabled().get_untracked().hash(&mut h);
    let bands = state.notch.bands().get_untracked();
    bands.len().hash(&mut h);
    for b in &bands {
        b.center_hz.to_bits().hash(&mut h);
        b.bandwidth_hz.to_bits().hash(&mut h);
        b.enabled.hash(&mut h);
        (b.strength_db as i32).hash(&mut h);
    }
    state.display.xform_enabled().get_untracked().hash(&mut h);
    // Which recording frequency each row of the picture is (`row_to_recording`).
    let to_recording = row_to_recording(state);
    to_recording(0.0).to_bits().hash(&mut h);
    to_recording(1000.0).to_bits().hash(&mut h);
    (state.display.filter_nr().get_untracked() as u8).hash(&mut h);
    (state.display.filter_notch().get_untracked() as u8).hash(&mut h);
    state.noise_reduce.enabled().get_untracked().hash(&mut h);
    state
        .noise_reduce
        .strength()
        .get_untracked()
        .to_bits()
        .hash(&mut h);
    let mut noise_floor = |floor: &Option<NoiseFloor>| match floor {
        Some(f) => {
            f.bin_magnitudes.len().hash(&mut h);
            f.bin_magnitudes
                .iter()
                .for_each(|m| m.to_bits().hash(&mut h));
        }
        None => 0usize.hash(&mut h),
    };
    state.noise_reduce.floor().with_untracked(&mut noise_floor);
    state
        .display
        .auto_noise_floor()
        .with_untracked(&mut noise_floor);
    // The playback floor's lowest bins depend on the offset the display removes.
    current_display_offset(state).map(f32::to_bits).hash(&mut h);
    h.finish()
}

/// Compute per-row dB adjustments for display EQ and noise filtering.
/// Returns None if no adjustments are needed (both checkboxes off), and in the
/// Abstract view.
/// Row 0 = highest frequency, row (tile_height-1) = 0 Hz.
/// Results are cached and only recomputed when filter settings change.
pub fn compute_freq_adjustments(
    state: &AppState,
    file_max_freq: f64,
    tile_height: usize,
) -> Option<Vec<f32>> {
    if untrack(|| tiles_are_plain(*state)) {
        return None;
    }
    let fp = freq_adj_fingerprint(state, file_max_freq, tile_height);
    let cached = FREQ_ADJ_CACHE.with(|c| {
        let cache = c.borrow();
        if let Some((cached_fp, ref result)) = *cache {
            if cached_fp == fp {
                return Some(result.clone());
            }
        }
        None
    });
    if let Some(result) = cached {
        return result;
    }
    let result = compute_freq_adjustments_inner(state, file_max_freq, tile_height);
    FREQ_ADJ_CACHE.with(|c| {
        *c.borrow_mut() = Some((fp, result.clone()));
    });
    result
}

fn compute_freq_adjustments_inner(
    state: &AppState,
    file_max_freq: f64,
    tile_height: usize,
) -> Option<Vec<f32>> {
    let show_eq = state.display.eq().get_untracked();
    let show_noise = state.display.noise_filter().get_untracked();
    if !show_eq && !show_noise {
        return None;
    }
    if tile_height == 0 {
        return None;
    }

    let mut adj = vec![0.0f32; tile_height];
    let to_recording = row_to_recording(state);

    // EQ: apply per-band dB offsets
    if show_eq && state.filter.enabled().get_untracked() {
        let freq_low = state.filter.freq_low().get_untracked();
        let freq_high = state.filter.freq_high().get_untracked();
        let db_below = state.filter.db_below().get_untracked() as f32;
        let db_selected = state.filter.db_selected().get_untracked() as f32;
        let db_harmonics = state.filter.db_harmonics().get_untracked() as f32;
        let db_above = state.filter.db_above().get_untracked() as f32;
        let band_mode = state.filter.band_mode().get_untracked();
        let harmonics_bounds = harmonics_band_bounds(freq_low, freq_high, band_mode);

        for (row, adj_val) in adj.iter_mut().enumerate().take(tile_height) {
            let bin = tile_height - 1 - row; // bin 0 = DC
            let freq = to_recording(file_max_freq * bin as f64 / (tile_height - 1).max(1) as f64);
            let eq_db = if freq < freq_low {
                db_below
            } else if freq <= freq_high || !band_mode.has_above_band() {
                db_selected
            } else if let Some((harmonics_lower, harmonics_upper)) = harmonics_bounds {
                if freq >= harmonics_lower && freq <= harmonics_upper {
                    db_harmonics
                } else {
                    db_above
                }
            } else {
                db_above
            };
            *adj_val += eq_db;
        }
    }

    // Noise filtering: notch bands + spectral subtraction
    if show_noise {
        // Notch bands: check DSP filter state to determine if notch should show
        let show_notch = {
            let dsp_on = state.display.xform_enabled().get_untracked();
            if dsp_on {
                // DSP panel controls notch display
                match state.display.filter_notch().get_untracked() {
                    DisplayFilterMode::Off => false,
                    DisplayFilterMode::Auto | DisplayFilterMode::Same => {
                        state.notch.enabled().get_untracked()
                    }
                    DisplayFilterMode::Custom => false,
                }
            } else {
                // Legacy: notch shows when playback notch is on
                state.notch.enabled().get_untracked()
            }
        };
        if show_notch {
            let bands = state.notch.bands().get_untracked();
            for (row, adj_val) in adj.iter_mut().enumerate().take(tile_height) {
                let bin = tile_height - 1 - row;
                let freq =
                    to_recording(file_max_freq * bin as f64 / (tile_height - 1).max(1) as f64);
                for band in &bands {
                    if !band.enabled {
                        continue;
                    }
                    let half_bw = band.bandwidth_hz / 2.0;
                    // Primary notch
                    if (freq - band.center_hz).abs() <= half_bw {
                        *adj_val -= band.strength_db as f32;
                    }
                }
            }
        }

        // Spectral subtraction: use display auto noise floor when DSP NR is Auto,
        // or playback noise floor and strength when Same/fallback.
        {
            let dsp_enabled = state.display.xform_enabled().get_untracked();
            let nr_mode = state.display.filter_nr().get_untracked();

            // The display's own floor is learned without the file's offset;
            // the playback floor (`from_playback`) still holds it.
            let (nf_opt, strength, from_playback) =
                if dsp_enabled && matches!(nr_mode, DisplayFilterMode::Auto) {
                    // Auto: the display's own auto-learned floor, at the
                    // Noise menu's Strength, so the picture follows the one
                    // strength setting there is.
                    (
                        state.display.auto_noise_floor().get_untracked(),
                        state.noise_reduce.strength().get_untracked(),
                        false,
                    )
                } else if state.noise_reduce.enabled().get_untracked() {
                    // Same/fallback: use playback noise floor
                    (
                        state.noise_reduce.floor().get_untracked(),
                        state.noise_reduce.strength().get_untracked(),
                        true,
                    )
                } else {
                    (None, 0.0, false)
                };

            if let Some(nf) = nf_opt {
                let without_offset = if from_playback {
                    current_display_offset(state)
                        .and_then(|dc| floor_without_offset(&nf.bin_magnitudes, nf.fft_size, dc))
                } else {
                    None
                };
                let floor_bins = without_offset.as_deref().unwrap_or(&nf.bin_magnitudes);
                let nf_bins = floor_bins.len();
                let nf_max_freq = nf.sample_rate as f64 / 2.0;
                for (row, adj_val) in adj.iter_mut().enumerate().take(tile_height) {
                    let bin = tile_height - 1 - row;
                    let freq = file_max_freq * bin as f64 / (tile_height - 1).max(1) as f64;
                    // The playback floor was learned from the recording.
                    let freq = if from_playback {
                        to_recording(freq)
                    } else {
                        freq
                    };
                    let nf_bin = ((freq / nf_max_freq) * (nf_bins - 1) as f64).round() as usize;
                    if nf_bin < nf_bins {
                        let noise_mag = floor_bins[nf_bin];
                        if noise_mag > 1e-15 {
                            let noise_db = 20.0 * (noise_mag as f32).log10();
                            *adj_val -= noise_db * strength as f32;
                        }
                    }
                }
            }
        }
    }

    Some(adj)
}
