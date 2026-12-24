//! What a synthesizer's WAV file says about itself, in its GUANO metadata:
//! - `Oversample|Synth|Name`: "Batsune" or "BirdNET dream";
//! - `Oversample|Synth|Imitates`: the species ("Common Blackbird (Turdus merula)"),
//!   when the sound is of one;
//! - `Oversample|Synth|Settings`: JSON with everything the sound was made from, and the
//!   versions of the synthesizer and of Oversample.
//!
//! The synthesizers write them (`engine/wav_file.js` in bat-voice-synth,
//! `research/latent-dream/page/save.js`), and an export keeps them.
//!
//! The scientific name is in these fields only. It is not in a Species field, the note or
//! the file name, so that a program that collects recordings by species, for example to
//! train a classifier, does not take the sound for one. Keep it that way: read the species
//! with [`imitated_species`], and don't write it to another field.

use crate::source_site::{SiteMetadata, SourceSite};
use oversample_core::audio::guano::GuanoMetadata;

pub const NAME: &str = "Oversample|Synth|Name";
pub const IMITATES: &str = "Oversample|Synth|Imitates";
pub const SETTINGS: &str = "Oversample|Synth|Settings";

/// The label of the species in the Info panel and in a `.batm` file's `source` block.
pub const IMITATES_LABEL: &str = "Imitates";
pub const TYPE_LABEL: &str = "Type";
/// What a synthesizer's sound is, in the Info panel and in the tooltip of "Synth" in the
/// Files list. Where the text is formatted, [`NOT_A_RECORDING`] follows in grey.
pub const SYNTHETIC: &str = "Synthetic sound";
pub const NOT_A_RECORDING: &str = "(not a recording)";
/// The GUANO `Note` of an exported synthetic sound, for other programs. It is the start
/// of the note that the synthesizers write.
pub const EXPORT_NOTE: &str = "Synthetic sound (not a recording).";

fn field<'a>(guano: &'a GuanoMetadata, key: &str) -> Option<&'a str> {
    guano
        .fields
        .iter()
        .find(|(k, v)| k == key && !v.trim().is_empty())
        .map(|(_, v)| v.trim())
}

/// Whether the metadata is a synthetic sound's.
pub fn is_synth(guano: &GuanoMetadata) -> bool {
    field(guano, NAME).is_some()
}

/// The settings that the sound was made from, as JSON.
pub fn settings(guano: &GuanoMetadata) -> Option<&str> {
    field(guano, SETTINGS)
}

/// The rows for a sound of `site`, a synthesizer. Nothing here is a place, a date or a
/// person: the sound is not a recording.
pub fn rows(site: SourceSite, imitates: Option<&str>) -> SiteMetadata {
    let row = |label: &str, value: &str| (label.to_string(), value.to_string());
    let mut fields = vec![row(TYPE_LABEL, SYNTHETIC)];
    fields.extend(imitates.map(|species| row(IMITATES_LABEL, species)));
    SiteMetadata::new(site, fields)
}

/// The synthesizer and the species of a file with this metadata, also when it is opened
/// from disk. None for a file that is not from a synthesizer this build knows.
pub fn site_metadata(guano: Option<&GuanoMetadata>) -> Option<SiteMetadata> {
    let guano = guano?;
    let name = field(guano, NAME)?;
    let site = [SourceSite::Batsune, SourceSite::BirdnetDream]
        .into_iter()
        .find(|site| site.name() == name)?;
    Some(rows(site, field(guano, IMITATES)))
}

/// The scientific name of the species that a synthetic sound imitates: "Turdus merula" of
/// "Common Blackbird (Turdus merula)", or the whole text when it has no brackets. For the
/// bat book, and for the synthesizer's own page.
pub fn imitated_species(meta: &SiteMetadata) -> Option<&str> {
    imitated_names(meta).map(|(_, scientific)| scientific)
}

/// The English name, which can be empty, and the scientific name of that species.
pub fn imitated_names(meta: &SiteMetadata) -> Option<(&str, &str)> {
    if !meta.site.is_synth() {
        return None;
    }
    let (_, text) = meta.fields.iter().find(|(k, _)| k == IMITATES_LABEL)?;
    let names = text
        .strip_suffix(')')
        .and_then(|t| t.rsplit_once(" ("))
        .unwrap_or(("", text));
    (!names.1.is_empty()).then_some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guano(fields: &[(&str, &str)]) -> GuanoMetadata {
        let mut g = GuanoMetadata::new();
        for (k, v) in fields {
            g.add(k, v);
        }
        g
    }

    #[test]
    fn a_synth_file_is_known_by_its_metadata() {
        let file = guano(&[
            ("Note", "Synthetic sound (not a recording)."),
            (NAME, "BirdNET dream"),
            (IMITATES, "Common Blackbird (Turdus merula)"),
        ]);
        assert!(is_synth(&file));
        let meta = site_metadata(Some(&file)).unwrap();
        assert_eq!(meta.site, SourceSite::BirdnetDream);
        let fields: Vec<_> = meta.fields.iter().map(|(k, v)| (&**k, &**v)).collect();
        assert_eq!(
            fields,
            [
                ("Type", "Synthetic sound"),
                ("Imitates", "Common Blackbird (Turdus merula)")
            ]
        );
        assert_eq!(imitated_species(&meta), Some("Turdus merula"));
        assert_eq!(meta.credited_person(), None);

        // A changed song imitates no species.
        let changed = site_metadata(Some(&guano(&[(NAME, "Batsune")]))).unwrap();
        assert_eq!(changed, rows(SourceSite::Batsune, None));
        assert_eq!(imitated_species(&changed), None);
    }

    #[test]
    fn other_files_are_not_synths() {
        assert_eq!(site_metadata(None), None);
        for fields in [
            &[("Note", "Synthetic sound (not a recording).")][..],
            &[(NAME, " ")],
            &[(NAME, "Another synth")],
        ] {
            assert_eq!(site_metadata(Some(&guano(fields))), None);
        }
        let xc = SiteMetadata::new(
            SourceSite::XenoCanto,
            vec![("Imitates".into(), "Turdus merula".into())],
        );
        assert_eq!(imitated_species(&xc), None);
    }

    #[test]
    fn a_species_without_an_english_name_is_its_scientific_name() {
        let meta = rows(SourceSite::BirdnetDream, Some("Anaxipha latipennis"));
        assert_eq!(imitated_species(&meta), Some("Anaxipha latipennis"));
    }
}
