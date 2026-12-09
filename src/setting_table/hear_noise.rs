//! Inventory 2.6: the notch filter, noise reduction and the denoised copy.

use super::{plain, Entry, Kept, Role, Stage, Unit};
use crate::dsp::notch::NoiseBand;
use crate::dsp::spectral_sub::NoiseFloor;
use crate::settings::keys;
use crate::state::store_fields::*;
use crate::state::{DenoiseStateStoreFields, DenoiseStrength};
use leptos::prelude::*;

pub(super) fn entries() -> Vec<Entry> {
    vec![
        Entry::new(
            "hear.noise.notch",
            "Notch filter",
            Stage::Noise,
            // A raw write. The Noise menu's switch runs Detect first when the
            // file has no notch bands (inventory 4.10); the bands are their
            // own entry.
            plain!(notch.enabled, false, true),
        )
        .per_file(),
        Entry::new(
            "hear.noise.notch_bands",
            "Notch filter bands (N kHz checkboxes)",
            Stage::Noise,
            plain!(
                notch.bands,
                Vec::new(),
                vec![NoiseBand {
                    center_hz: 6_000.0,
                    bandwidth_hz: 200.0,
                    q: 30.0,
                    enabled: true,
                    strength_db: 12.0,
                }]
            ),
        )
        .per_file()
        .kept(Kept::Batm)
        .unit(Unit::RecordingHz)
        .role(Role::OutsideScenes),
        Entry::new(
            "hear.noise.profile_name",
            "Noise profile name",
            Stage::Noise,
            // Not in the inventory. `FileSettings` keeps it with the notch
            // bands.
            plain!(
                notch.profile_name,
                String::new(),
                "Test profile".to_string()
            ),
        )
        .per_file()
        .role(Role::Companion),
        Entry::new(
            "hear.noise.reduction",
            "Noise reduction",
            Stage::Noise,
            // A raw write. The Noise menu's switch runs Learn first when the
            // file has no learned noise floor; the floor is its own entry.
            plain!(noise_reduce.enabled, false, true),
        )
        .per_file(),
        Entry::new(
            "hear.noise.reduction_strength",
            "Noise reduction: Strength",
            Stage::Noise,
            plain!(noise_reduce.strength, 1.0, 0.5),
        )
        .per_file(),
        Entry::new(
            "hear.noise.floor",
            "Learned noise floor (Learn, Clear)",
            Stage::Noise,
            plain!(
                noise_reduce.floor,
                None,
                Some(NoiseFloor {
                    bin_magnitudes: vec![0.001; 257],
                    fft_size: 512,
                    sample_rate: 96_000,
                    analysis_duration_secs: 1.0,
                    frame_count: 100,
                })
            ),
        )
        .per_file()
        .kept(Kept::Batm)
        .unit(Unit::RecordingHz)
        .role(Role::OutsideScenes),
        Entry::new(
            "hear.noise.denoised_copy_strength",
            "Denoised copy: Strength",
            Stage::Other,
            plain!(
                denoise.strength,
                DenoiseStrength::Normal,
                DenoiseStrength::Heavy
            ),
        )
        .stored(keys::DENOISE_STRENGTH)
        .role(Role::OutsideScenes),
    ]
}
