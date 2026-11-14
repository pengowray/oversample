//! Bat book species call ranges used as HFR bands.
//!
//! Three places set a species' call range against the current recording:
//! the species rows in the Band presets menu (`components/hfr_button.rs`),
//! the bat book's automatic band (Settings > "Auto-band: Bat Book"), which is
//! set when a species is selected in the bat book, and the species panel's
//! note (`components/species_panel.rs`). All three use [`SpeciesBand`], so
//! they agree on which ranges a recording can use
//! ([`FocusRange::usable_in`]).
//!
//! When the recording can't use a range, the menu row says why and the
//! species panel says why. The bat book's automatic band has no message of
//! its own: the species panel opens with the selection and shows the note.
//! An earlier version showed a toast instead. A toast describes the moment it
//! was shown: it stayed up after the next selection had changed the band,
//! and a second toast within 3 seconds replaced it, so a reason could be
//! shown for under a second.

use crate::bat_book::auto_resolve;
use crate::bat_book::data::get_manifest;
use crate::bat_book::types::{BatBookEntry, BatBookRegion};
use crate::focus_stack::{FocusRange, MIN_CUT_BAND_HZ};
use crate::format_units;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;

/// A species' call range set against the current file's highest frequency.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeciesBand {
    /// The species' name, or "3 species" for several.
    pub name: String,
    /// The bat book ids of the species, in the order they were selected.
    pub ids: Vec<String>,
    /// The species' own call range, or the range that covers all of the
    /// selected species' ranges.
    pub range: FocusRange,
    /// The file's highest frequency (half its sample rate), Hz.
    pub nyquist: f64,
    /// The band to set: `range` cut to the file, or `None` when the file
    /// can't use it.
    pub band: Option<FocusRange>,
}

impl SpeciesBand {
    pub fn new(name: impl Into<String>, ids: Vec<String>, range: FocusRange, nyquist: f64) -> Self {
        Self {
            name: name.into(),
            ids,
            range,
            nyquist,
            band: range.usable_in(nyquist),
        }
    }

    /// True when the band is only the part of the range below the file's
    /// highest frequency.
    pub fn is_cut(&self) -> bool {
        self.band.is_some_and(|b| b != self.range)
    }

    /// "Serotine (22–55 kHz)": the name and the species' own range.
    pub fn label(&self) -> String {
        format!("{} ({})", self.name, range_text(self.range))
    }

    /// The line under a species row in Band presets, when the recording
    /// can't hold the whole range: the band the row sets, or why the row is
    /// off. The species' own range is on the line above, and the recording's
    /// range is on the menu's All row, so the line needs neither.
    pub fn menu_note(&self) -> Option<String> {
        match self.band {
            None => unusable_note(self.range, self.nyquist),
            Some(b) if self.is_cut() => Some(format!("Sets the band to {}", range_text(b))),
            Some(_) => None,
        }
    }

    /// The species panel's note when the recording can't use the species'
    /// range, or `None` when it can. The panel shows one species, and its
    /// call range is the one on its chip in the bat book.
    pub fn panel_note(&self) -> Option<String> {
        if self.band.is_some() {
            return None;
        }
        let calls = spoken_range(self.range);
        let inside = self.range.clip_to(self.nyquist);
        Some(if inside.is_active() {
            // Serotine (22-55 kHz) in a 44.1 kHz file: "above the highest
            // frequency" would be wrong for the 50 Hz that is inside.
            format!(
                "Calls are at {calls}. Only {} of that range is in this recording.",
                spoken_range(inside)
            )
        } else {
            format!(
                "Calls are at {calls}, {}",
                above_recording_sentences(self.nyquist)
            )
        })
    }
}

/// "above the highest frequency in this recording (22.05 kHz). Zooming will
/// not show them.": the end of the species panel's note for calls above the
/// recording, as the drawn calls' note also ends.
pub fn above_recording_sentences(nyquist: f64) -> String {
    format!(
        "above the highest frequency in this recording ({}). Zooming will not show them.",
        top_text(nyquist)
    )
}

/// Why a Band presets row is off: the line under the row when the recording
/// can't use `range` ([`FocusRange::usable_in`]), or `None` when it can.
///
/// The recording's highest frequency is on the menu's All row, so these
/// lines don't repeat it. For a range that starts below it but has under
/// 2 kHz inside, the line names the 2 kHz: without it, a row with 1.5 kHz of
/// its range in the recording would be off for no reason given.
pub fn unusable_note(range: FocusRange, nyquist: f64) -> Option<String> {
    if range.usable_in(nyquist).is_some() {
        return None;
    }
    Some(if range.clip_to(nyquist).is_active() {
        format!(
            "Under {} of this range is in this recording, too little for a band",
            format_units::khz(MIN_CUT_BAND_HZ as i64, 0)
        )
    } else {
        "Above the highest frequency in this recording".to_string()
    })
}

/// A range in kHz: "35–48 kHz". Up to 3 decimals, which is exact for whole
/// Hz: a 44.1 kHz file goes up to 22.05 kHz, which reads as 22.1 kHz with 1
/// decimal, above the file's highest frequency, and a whale's 10-200 Hz read
/// as "0–0.2 kHz".
pub fn range_text(r: FocusRange) -> String {
    format_units::khz_range(r.lo.round() as i64, r.hi.round() as i64, 3)
}

/// A range in kHz for a sentence: "22 to 55 kHz".
fn spoken_range(r: FocusRange) -> String {
    format!(
        "{} to {}",
        format_units::khz_value(r.lo.round() as i64, 3),
        format_units::khz(r.hi.round() as i64, 3)
    )
}

/// A recording's highest frequency in kHz, exactly: "22.05 kHz",
/// "11.025 kHz".
pub fn top_text(nyquist: f64) -> String {
    format_units::khz(nyquist.round() as i64, 3)
}

/// An entry's call range, when it has one. Species that don't echolocate
/// have 0–0 in the bat book.
pub fn entry_range(entry: &BatBookEntry) -> Option<FocusRange> {
    let r = FocusRange::new(entry.freq_lo_hz, entry.freq_hi_hz);
    (entry.freq_lo_hz > 0.0 && r.is_active()).then_some(r)
}

/// The bat book id of the species a file is labelled with (from its site
/// metadata or GUANO).
pub fn file_species_id(file: &LoadedFile, favourites: &[BatBookRegion]) -> Option<String> {
    auto_resolve::resolve_auto(Some(file), favourites).matched_species_id
}

/// The species a file is labelled with (from its site metadata or GUANO) and
/// its call range, from the bat book the file's region resolves to, or any
/// book. `nyquist` is the file's highest frequency.
pub fn file_species(
    file: &LoadedFile,
    favourites: &[BatBookRegion],
    nyquist: f64,
) -> Option<SpeciesBand> {
    let resolved = auto_resolve::resolve_auto(Some(file), favourites);
    let species_id = resolved.matched_species_id?;
    let entry = auto_resolve::find_entry_in_manifest(resolved.region, &species_id)
        .or_else(|| auto_resolve::find_entry_any_book(&species_id))?;
    let range = entry_range(&entry)?;
    Some(SpeciesBand::new(
        entry.name,
        vec![species_id],
        range,
        nyquist,
    ))
}

/// The species selected in the bat book: the species' name when one is
/// selected, else "N species", and the range that covers all their call
/// ranges. Each species is looked up in the shown region's book first, then
/// in any book, as the species panel does, so the range matches the one the
/// bat book shows.
///
/// Reads the selection untracked: the bat book's auto-select effect calls
/// this through [`apply_selection_band`] right after it sets the selection.
/// Views that show the result track the bat book's signals themselves.
pub fn selection(state: AppState, nyquist: f64) -> Option<SpeciesBand> {
    let ids = state.bat_book.selected_ids().get_untracked();
    let manifest = get_manifest(state.bat_book.region().get_untracked());
    covering_band(
        &ids,
        |id| region_first(&manifest.entries, id, auto_resolve::find_entry_any_book),
        nyquist,
    )
}

/// The entry for `id` in `book` (the shown region's book), else the one
/// `any_book` finds.
fn region_first(
    book: &[BatBookEntry],
    id: &str,
    any_book: impl Fn(&str) -> Option<BatBookEntry>,
) -> Option<BatBookEntry> {
    book.iter()
        .find(|e| e.id == id)
        .cloned()
        .or_else(|| any_book(id))
}

/// The band for the species `ids`, each looked up with `lookup`: the
/// species' name when one has a call range, else "N species", and the range
/// that covers all of their call ranges. Species without a call range are
/// left out of the name, the count and the range. `None` when none has one.
pub fn covering_band(
    ids: &[String],
    lookup: impl Fn(&str) -> Option<BatBookEntry>,
    nyquist: f64,
) -> Option<SpeciesBand> {
    let mut covering: Option<FocusRange> = None;
    let mut first_name = "";
    let mut used = Vec::new();
    for id in ids {
        let Some((entry, r)) = lookup(id).and_then(|e| entry_range(&e).map(|r| (e, r))) else {
            continue;
        };
        covering = Some(match covering {
            Some(c) => FocusRange::new(c.lo.min(r.lo), c.hi.max(r.hi)),
            None => r,
        });
        if used.is_empty() {
            first_name = entry.name;
        }
        used.push(id.clone());
    }
    let name = if used.len() == 1 {
        first_name.to_string()
    } else {
        format!("{} species", used.len())
    };
    Some(SpeciesBand::new(name, used, covering?, nyquist))
}

/// Sets the bat book's band from the species selected in it, or removes the
/// band when nothing with a call range is selected or the recording can't
/// use the selection's range. Callers check that auto-band is on.
///
/// Removing the band means the band shown is never one left over from the
/// species selected before. If HFR was off before the bat book turned it on,
/// removing the band turns HFR off again, as deselecting the species does.
/// The species panel says why the recording can't use the range.
pub fn apply_selection_band(state: AppState) {
    if state.current_file_id().is_none() {
        return;
    }
    let nyquist = crate::components::hfr_button::nyquist_for_current(state);
    match selection(state, nyquist).and_then(|s| s.band) {
        Some(b) => state.push_bat_book_ff(b.lo, b.hi),
        None => state.pop_bat_book_ff(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `s` with the no-break space before each "kHz" and the word joiner
    /// after each range's en dash.
    fn spaced(s: &str) -> String {
        s.replace(" kHz", "\u{a0}kHz")
            .replace('\u{2013}', "\u{2013}\u{2060}")
    }

    fn band(name: &str, lo: f64, hi: f64, nyquist: f64) -> SpeciesBand {
        SpeciesBand::new(name, vec![], FocusRange::new(lo, hi), nyquist)
    }

    fn entry(id: &'static str, name: &'static str, lo: f64, hi: f64) -> BatBookEntry {
        BatBookEntry {
            id,
            name,
            scientific_name: "",
            family: "",
            call_type: "",
            freq_lo_hz: lo,
            freq_hi_hz: hi,
            description: "",
            commonness: None,
            echolocates: lo > 0.0,
        }
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_range_above_the_file_has_no_band_and_says_why() {
        // Myotis fimbriatus (35-80 kHz) in a 44.1 kHz file.
        let b = band("Fringed Long-footed Myotis", 35_000.0, 80_000.0, 22_050.0);
        assert_eq!(b.band, None);
        assert!(!b.is_cut());
        assert_eq!(b.label(), spaced("Fringed Long-footed Myotis (35–80 kHz)"));
        assert_eq!(
            b.menu_note(),
            Some("Above the highest frequency in this recording".to_string())
        );
        assert_eq!(
            b.panel_note(),
            Some(spaced(
                "Calls are at 35 to 80 kHz, above the highest frequency in this recording \
                 (22.05 kHz). Zooming will not show them."
            ))
        );
        // A range that starts exactly at the recording's highest frequency.
        let b = band("Test bat", 48_000.0, 60_000.0, 48_000.0);
        assert_eq!(
            b.menu_note(),
            Some("Above the highest frequency in this recording".to_string())
        );
    }

    #[test]
    fn a_range_cut_to_a_sliver_names_the_minimum_and_the_part_inside() {
        // Eptesicus serotinus (22-55 kHz) in a 44.1 kHz file: 50 Hz left.
        let b = band("Serotine", 22_000.0, 55_000.0, 22_050.0);
        assert_eq!(b.band, None);
        assert_eq!(b.label(), spaced("Serotine (22–55 kHz)"));
        assert_eq!(
            b.menu_note(),
            Some(spaced(
                "Under 2 kHz of this range is in this recording, too little for a band"
            ))
        );
        assert_eq!(
            b.panel_note(),
            Some(spaced(
                "Calls are at 22 to 55 kHz. Only 22 to 22.05 kHz of that range is in this \
                 recording."
            ))
        );
        // Chalinolobus morio (46.5-56 kHz) in a 96 kHz file: 1.5 kHz left.
        let b = band("Chocolate Wattled Bat", 46_500.0, 56_000.0, 48_000.0);
        assert_eq!(
            b.menu_note(),
            Some(spaced(
                "Under 2 kHz of this range is in this recording, too little for a band"
            ))
        );
        assert_eq!(
            b.panel_note(),
            Some(spaced(
                "Calls are at 46.5 to 56 kHz. Only 46.5 to 48 kHz of that range is in this \
                 recording."
            ))
        );
    }

    #[test]
    fn a_cut_range_names_the_band() {
        // Myotis fimbriatus (35-80 kHz) in a 96 kHz file.
        let b = band("Fringed Long-footed Myotis", 35_000.0, 80_000.0, 48_000.0);
        assert_eq!(b.band, Some(FocusRange::new(35_000.0, 48_000.0)));
        assert!(b.is_cut());
        assert_eq!(b.label(), spaced("Fringed Long-footed Myotis (35–80 kHz)"));
        assert_eq!(b.menu_note(), Some(spaced("Sets the band to 35–48 kHz")));
        // The species panel has nothing to add: the band is on the Range
        // button, and the spectrogram's top is the recording's.
        assert_eq!(b.panel_note(), None);
    }

    #[test]
    fn a_cut_band_never_reads_as_one_frequency() {
        // A range cut at a 44.1 kHz file's 22.05 kHz with the minimum 2 kHz
        // left. Whole kHz at each end would give "20–22 kHz".
        let b = band("Test bat", 20_050.0, 25_000.0, 22_050.0);
        assert_eq!(
            b.menu_note(),
            Some(spaced("Sets the band to 20.05–22.05 kHz"))
        );
    }

    #[test]
    fn a_range_that_fits_needs_no_note() {
        // Myotis fimbriatus (35-80 kHz) in a 384 kHz file.
        let b = band("Fringed Long-footed Myotis", 35_000.0, 80_000.0, 192_000.0);
        assert_eq!(b.band, Some(FocusRange::new(35_000.0, 80_000.0)));
        assert!(!b.is_cut());
        assert_eq!(b.menu_note(), None);
        assert_eq!(b.panel_note(), None);
        // A range that ends exactly at the recording's highest frequency.
        let b = band("Test bat", 16_000.0, 48_000.0, 48_000.0);
        assert!(!b.is_cut());
        assert_eq!(b.menu_note(), None);
        assert_eq!(b.panel_note(), None);
    }

    #[test]
    fn the_lowest_bat_frequency_row_says_why_it_is_off() {
        let range = FocusRange::lowest_bat_band(16_000.0);
        assert_eq!(unusable_note(range, 22_050.0), None);
        // A 33 kHz file: 500 Hz left.
        assert_eq!(
            unusable_note(range, 16_500.0),
            Some(spaced(
                "Under 2 kHz of this range is in this recording, too little for a band"
            ))
        );
        // A 16 kHz file.
        assert_eq!(
            unusable_note(range, 8_000.0),
            Some("Above the highest frequency in this recording".to_string())
        );
    }

    #[test]
    fn ranges_and_highest_frequencies_are_exact_to_the_hertz() {
        // Chalinolobus morio (46.5-56 kHz).
        let b = band("Chocolate Wattled Bat", 46_500.0, 56_000.0, 192_000.0);
        assert_eq!(b.label(), spaced("Chocolate Wattled Bat (46.5–56 kHz)"));
        // A blue whale's 10-200 Hz: 1 decimal gave "0–0.2 kHz".
        let b = band("Blue Whale", 10.0, 200.0, 22_050.0);
        assert_eq!(b.label(), spaced("Blue Whale (0.01–0.2 kHz)"));
        // A 22.05 kHz file goes up to 11,025 Hz. 2 decimals, rounded half
        // up, gave 11.03 kHz, above the file's highest frequency.
        assert_eq!(top_text(11_025.0), spaced("11.025 kHz"));
        assert_eq!(top_text(22_050.0), spaced("22.05 kHz"));
        assert_eq!(top_text(192_000.0), spaced("192 kHz"));
    }

    #[test]
    fn one_selected_species_is_named() {
        let lookup = |id: &str| match id {
            "eptesicus_serotinus" => {
                Some(entry("eptesicus_serotinus", "Serotine", 22_000.0, 55_000.0))
            }
            _ => None,
        };
        let b = covering_band(&ids(&["eptesicus_serotinus"]), lookup, 22_050.0).unwrap();
        assert_eq!(b.name, "Serotine");
        assert_eq!(b.ids, ids(&["eptesicus_serotinus"]));
        assert_eq!(b.range, FocusRange::new(22_000.0, 55_000.0));
        assert_eq!(b.band, None);
    }

    #[test]
    fn several_selected_species_cover_all_their_ranges() {
        let lookup = |id: &str| match id {
            "a" => Some(entry("a", "Serotine", 22_000.0, 55_000.0)),
            "b" => Some(entry("b", "Common Vampire Bat", 25_000.0, 110_000.0)),
            "c" => Some(entry("c", "Mexican Free-tailed Bat", 18_000.0, 75_000.0)),
            _ => None,
        };
        let b = covering_band(&ids(&["a", "b"]), lookup, 22_050.0).unwrap();
        assert_eq!(b.label(), spaced("2 species (22–110 kHz)"));
        assert_eq!(b.band, None);
        let b = covering_band(&ids(&["a", "b", "c"]), lookup, 22_050.0).unwrap();
        assert_eq!(b.label(), spaced("3 species (18–110 kHz)"));
        assert_eq!(b.band, Some(FocusRange::new(18_000.0, 22_050.0)));
        assert_eq!(b.menu_note(), Some(spaced("Sets the band to 18–22.05 kHz")));
    }

    #[test]
    fn species_without_a_call_range_are_left_out() {
        let lookup = |id: &str| match id {
            "bat" => Some(entry("bat", "Serotine", 22_000.0, 55_000.0)),
            "fruit_bat" => Some(entry("fruit_bat", "Fruit Bat", 0.0, 0.0)),
            _ => None,
        };
        // A species that doesn't echolocate, and an id no book has.
        let b = covering_band(&ids(&["fruit_bat", "bat", "missing"]), lookup, 96_000.0).unwrap();
        assert_eq!(b.name, "Serotine");
        assert_eq!(b.ids, ids(&["bat"]));
        assert_eq!(covering_band(&ids(&["fruit_bat"]), lookup, 96_000.0), None);
        assert_eq!(covering_band(&[], lookup, 96_000.0), None);
    }

    #[test]
    fn the_shown_regions_book_is_looked_in_first() {
        // No regional book gives a species its own range today, so this
        // can't be checked with the bundled books.
        let regional = [entry("x", "Test bat", 40_000.0, 60_000.0)];
        let any_book = |id: &str| (id == "x").then(|| entry("x", "Test bat", 30_000.0, 70_000.0));
        let found = region_first(&regional, "x", any_book).unwrap();
        assert_eq!(found.freq_lo_hz, 40_000.0);
        // A species the shown book doesn't have comes from any book.
        let found = region_first(&[], "x", any_book).unwrap();
        assert_eq!(found.freq_lo_hz, 30_000.0);
        let b = covering_band(
            &ids(&["x"]),
            |id| region_first(&regional, id, any_book),
            192_000.0,
        )
        .unwrap();
        assert_eq!(b.range, FocusRange::new(40_000.0, 60_000.0));
    }
}
