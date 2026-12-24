//! What a file's metadata says about its recorder, and two facts about
//! recorders that the tests in `dsp` need.
//!
//! Which recorders write which kind of file is in [`crate::devices`], the one
//! table of known devices. The Data analysis report (`data_report.rs`)
//! compares a file with that table.

use crate::dsp::float_grid::{FloatGridResult, FloatGridVerdict};

/// Pipistrelle-family member devices. Used for the user-facing list when
/// the firmware signature matches.
pub const PIPISTRELLE_FAMILY: &[&str] = &[
    "Pipistrelle (Omenie)",
    "Pippyg",
    "Pipmini",
    "Pipnano",
    "Pipistrelle USB Microphone",
    "Batsynth",
];

/// A fine step within 0.01% of 2^-21, but not exactly 2^-21. An exact value is
/// reported as an integer source, which other devices also produce.
pub fn has_x8_fine_step(result: &FloatGridResult) -> bool {
    matches!(
        result.verdict,
        FloatGridVerdict::OneStep | FloatGridVerdict::TwoSteps
    ) && result
        .fine
        .is_some_and(|fine| (fine.step * 2f64.powi(21) - 1.0).abs() < 1e-4)
}

/// Where a device claim was read from, so the UI can name its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimSource {
    /// The file's GUANO `Make` and `Model`.
    Guano,
    /// The rows of the site the file came from, such as Xeno-canto's Device
    /// and Microphone.
    Site,
}

/// Best-effort device claim from metadata. Prefers GUANO `Make`+`Model`
/// (most authoritative), falls back to Xeno-canto's device and microphone.
///
/// `xc_metadata` is either the app's site metadata rows, labelled "Device" and
/// "Microphone" (`xc_lib::metadata`), or raw Xeno-canto JSON keys, `dvc` and
/// `mic`. Both are read.
pub fn extract_device_claim(
    xc_metadata: Option<&[(String, String)]>,
    guano: Option<&[(String, String)]>,
) -> Option<String> {
    extract_device_claim_with_source(xc_metadata, guano).map(|(claim, _)| claim)
}

/// [`extract_device_claim`], with where the claim was read from.
pub fn extract_device_claim_with_source(
    xc_metadata: Option<&[(String, String)]>,
    guano: Option<&[(String, String)]>,
) -> Option<(String, ClaimSource)> {
    if let Some(g) = guano {
        let make = g
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("Make"))
            .map(|(_, v)| v.trim())
            .unwrap_or("");
        let model = g
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("Model"))
            .map(|(_, v)| v.trim())
            .unwrap_or("");
        let combined = match (make.is_empty(), model.is_empty()) {
            (false, false) => format!("{} {}", make, model),
            (true, false) => model.to_string(),
            (false, true) => make.to_string(),
            (true, true) => String::new(),
        };
        if !combined.is_empty() {
            return Some((combined, ClaimSource::Guano));
        }
    }
    if let Some(xc) = xc_metadata {
        // The first non-empty value under either name.
        let field = |names: [&str; 2]| {
            xc.iter()
                .filter(|(k, _)| names.contains(&k.as_str()))
                .map(|(_, v)| v.trim())
                .find(|v| !v.is_empty())
                .unwrap_or("")
        };
        let dvc = field(["Device", "dvc"]);
        let mic = field(["Microphone", "mic"]);
        let claim = if !dvc.is_empty() && !mic.is_empty() && !mic_subsumed_by_dvc(dvc, mic) {
            format!("{} ({})", dvc, mic)
        } else if !dvc.is_empty() {
            dvc.to_string()
        } else {
            mic.to_string()
        };
        if !claim.is_empty() {
            return Some((claim, ClaimSource::Site));
        }
    }
    None
}

fn mic_subsumed_by_dvc(dvc: &str, mic: &str) -> bool {
    let dvc_l = dvc.to_lowercase();
    let mic_l = mic.to_lowercase();
    dvc_l.contains(&mic_l) || mic_l.contains(&dvc_l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(make: &str, model: &str) -> Vec<(String, String)> {
        let mut v = Vec::new();
        if !make.is_empty() {
            v.push(("Make".into(), make.into()));
        }
        if !model.is_empty() {
            v.push(("Model".into(), model.into()));
        }
        v
    }

    #[test]
    fn extract_prefers_guano() {
        let g = claim("Wildlife Acoustics", "Song Meter Mini Bat");
        let x = vec![("dvc".into(), "Other".into())];
        assert_eq!(
            extract_device_claim(Some(&x), Some(&g)).as_deref(),
            Some("Wildlife Acoustics Song Meter Mini Bat"),
        );
    }

    #[test]
    fn extract_falls_back_to_xc() {
        let x = vec![
            ("dvc".into(), "Pettersson D500x".into()),
            ("mic".into(), "Advanced electret".into()),
        ];
        assert_eq!(
            extract_device_claim(Some(&x), None).as_deref(),
            Some("Pettersson D500x (Advanced electret)"),
        );
    }

    #[test]
    fn extract_reads_site_metadata_labels() {
        // The rows the app builds from Xeno-canto (xc_lib::metadata) are
        // labelled, not keyed by the API's field names.
        let x = vec![
            ("Species".into(), "Common Pipistrelle".into()),
            ("Device".into(), "Pettersson D500x".into()),
            ("Microphone".into(), "Advanced electret".into()),
        ];
        assert_eq!(
            extract_device_claim(Some(&x), None).as_deref(),
            Some("Pettersson D500x (Advanced electret)"),
        );
        assert_eq!(
            extract_device_claim_with_source(Some(&x), None).map(|(_, source)| source),
            Some(ClaimSource::Site),
        );
        // GUANO Make and Model win over the site rows, and say so.
        let g = claim("Pettersson", "D500x");
        assert_eq!(
            extract_device_claim_with_source(Some(&x), Some(&g)),
            Some(("Pettersson D500x".to_string(), ClaimSource::Guano)),
        );
    }

    #[test]
    fn extract_collapses_redundant_mic() {
        let x = vec![
            ("dvc".into(), "Pettersson Ultrasound Microphone u384".into()),
            ("mic".into(), "Pettersson Ultrasound Microphone u384".into()),
        ];
        assert_eq!(
            extract_device_claim(Some(&x), None).as_deref(),
            Some("Pettersson Ultrasound Microphone u384"),
        );
    }
}
