//! Bat book species call ranges used as HFR bands.
//!
//! Two places turn a species' call range into a band: the species rows in
//! the Band presets menu (`components/hfr_button.rs`) and the bat book's
//! automatic band (Settings > "Auto-band: Bat Book"), which is set when a
//! species is selected in the bat book. Both use [`SpeciesBand`], so they
//! agree on which ranges a file can use ([`FocusRange::usable_in`]) and say
//! the same thing about the file's highest frequency when it can't.

use crate::bat_book::auto_resolve;
use crate::bat_book::data::get_manifest;
use crate::bat_book::types::{BatBookEntry, BatBookRegion};
use crate::focus_stack::FocusRange;
use crate::format_units;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;

/// A species' call range set against the current file's highest frequency.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeciesBand {
    /// The species' name, or "3 species" for several.
    pub name: String,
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
    pub fn new(name: impl Into<String>, range: FocusRange, nyquist: f64) -> Self {
        Self {
            name: name.into(),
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
        format!("{} ({})", self.name, range_text(self.range, 1))
    }

    /// The line under a species row in Band presets, when the recording
    /// can't hold the whole range: the band the row sets, or why the row is
    /// off. The species' own range is on the line above, so "this range"
    /// names it.
    pub fn menu_note(&self) -> Option<String> {
        match self.band {
            None => Some(unusable_reason(self.range, self.nyquist, true)),
            Some(b) if self.is_cut() => Some(format!(
                "Band {}: {}",
                range_text(b, 2),
                self.top_sentence()
            )),
            Some(_) => None,
        }
    }

    /// The toast after the bat book sets its band automatically, when the
    /// recording can't hold the whole range. None when the whole range fits.
    pub fn toast(&self) -> Option<String> {
        match self.band {
            None => Some(format!(
                "Band not set for {}: {}",
                self.label(),
                unusable_reason(self.range, self.nyquist, false)
            )),
            Some(b) if self.is_cut() => Some(format!(
                "Band cut to {}: {}",
                range_text(b, 2),
                self.top_sentence()
            )),
            Some(_) => None,
        }
    }

    /// "48 kHz is the highest frequency in this recording".
    fn top_sentence(&self) -> String {
        format!(
            "{} is the highest frequency in this recording",
            khz_text(self.nyquist)
        )
    }
}

/// Why a Band presets row is off: the line under the row when the recording
/// can't use `range` ([`FocusRange::usable_in`]), or `None` when it can. For
/// a species row, [`SpeciesBand::menu_note`] gives this line and also the one
/// for a cut range.
pub fn unusable_note(range: FocusRange, nyquist: f64) -> Option<String> {
    range
        .usable_in(nyquist)
        .is_none()
        .then(|| unusable_reason(range, nyquist, true))
}

/// Why `range` gives no band, as a sentence or as a clause after a colon.
/// A range that starts at or above the recording's highest frequency is
/// "above" it. A range that starts below it names the small part that is
/// inside: for Serotine (22–55 kHz) in a 44.1 kHz file, "above" would be
/// wrong, since 22 kHz is below 22.05 kHz. "Above the highest frequency in
/// this recording" is the species panel's wording (species_panel.rs,
/// `out_of_view_text`).
fn unusable_reason(range: FocusRange, nyquist: f64, sentence: bool) -> String {
    let inside = range.clip_to(nyquist);
    let (first, rest) = if inside.is_active() {
        (
            if sentence { "Only" } else { "only" },
            format!(
                " {} of this range is in this recording",
                range_text(inside, 2)
            ),
        )
    } else {
        (
            if sentence { "Above" } else { "above" },
            format!(
                " the highest frequency in this recording ({})",
                khz_text(nyquist)
            ),
        )
    };
    format!("{first}{rest}")
}

/// A range in kHz, with up to `decimals` decimals. Ranges that end at a
/// recording's highest frequency need 2: a 44.1 kHz file goes up to
/// 22.05 kHz, which reads as 22.1 kHz with 1 decimal, above the file's
/// highest frequency. The old toast cut each end to whole kHz, which gave
/// "22–22 kHz" for Serotine (22-55 kHz) in a 44.1 kHz file.
fn range_text(r: FocusRange, decimals: u32) -> String {
    format_units::khz_range(r.lo.round() as i64, r.hi.round() as i64, decimals)
}

/// A recording's highest frequency in kHz, with up to 2 decimals: "22.05 kHz".
fn khz_text(hz: f64) -> String {
    format_units::khz(hz.round() as i64, 2)
}

/// An entry's call range, when it has one. Species that don't echolocate
/// have 0–0 in the bat book.
fn entry_range(entry: &BatBookEntry) -> Option<FocusRange> {
    let r = FocusRange::new(entry.freq_lo_hz, entry.freq_hi_hz);
    (entry.freq_lo_hz > 0.0 && r.is_active()).then_some(r)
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
    Some(SpeciesBand::new(entry.name, range, nyquist))
}

/// The species selected in the bat book: the species' name when one is
/// selected, else "N species", and the range that covers all their call
/// ranges. Each species is looked up in the shown region's book first, then
/// in any book, as the species panel does, so the range matches the one the
/// bat book shows. Species without a call range are left out.
pub fn selection(state: AppState, nyquist: f64) -> Option<SpeciesBand> {
    let ids = state.bat_book.selected_ids().get_untracked();
    if ids.is_empty() {
        return None;
    }
    let manifest = get_manifest(state.bat_book.region().get_untracked());
    let mut covering: Option<FocusRange> = None;
    let mut first_name = "";
    let mut count = 0usize;
    for id in &ids {
        let entry = manifest
            .entries
            .iter()
            .find(|e| e.id == id.as_str())
            .cloned()
            .or_else(|| auto_resolve::find_entry_any_book(id));
        let Some((entry, r)) = entry.and_then(|e| entry_range(&e).map(|r| (e, r))) else {
            continue;
        };
        covering = Some(match covering {
            Some(c) => FocusRange::new(c.lo.min(r.lo), c.hi.max(r.hi)),
            None => r,
        });
        if count == 0 {
            first_name = entry.name;
        }
        count += 1;
    }
    let name = if count == 1 {
        first_name.to_string()
    } else {
        format!("{count} species")
    };
    Some(SpeciesBand::new(name, covering?, nyquist))
}

/// Sets the bat book's band from the species selected in it, or removes the
/// band when nothing with a call range is selected. Callers check that
/// auto-band is on.
///
/// When the recording can't use the species' range, the bat book's band is
/// removed, so the band shown is never one left over from the species
/// selected before. If HFR was off before the bat book turned it on, that
/// turns HFR off again, as deselecting the species does.
///
/// A toast says why the band was not set, or that it was cut to fit. Each
/// toast is shown once per file: opening the bat book, switching back to a
/// file and clicking the same species again select the species again, and
/// would otherwise repeat it.
pub fn apply_selection_band(state: AppState) {
    let Some(file_id) = state.current_file_id() else {
        return;
    };
    let nyquist = crate::components::hfr_button::nyquist_for_current(state);
    let Some(species) = selection(state, nyquist) else {
        state.pop_bat_book_ff();
        return;
    };
    match species.band {
        Some(b) => state.push_bat_book_ff(b.lo, b.hi),
        None => state.pop_bat_book_ff(),
    }
    if let Some(msg) = species.toast() {
        let first_time =
            TOASTS_SHOWN.with(|shown| shown.borrow_mut().insert((file_id, msg.clone())));
        if first_time {
            state.show_info_toast(msg);
        }
    }
}

thread_local! {
    /// The toasts [`apply_selection_band`] has shown, with the file each was
    /// for.
    static TOASTS_SHOWN: std::cell::RefCell<std::collections::HashSet<(u64, String)>> =
        Default::default();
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
        SpeciesBand::new(name, FocusRange::new(lo, hi), nyquist)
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
            Some(spaced(
                "Above the highest frequency in this recording (22.05 kHz)"
            ))
        );
        assert_eq!(
            b.toast(),
            Some(spaced(
                "Band not set for Fringed Long-footed Myotis (35–80 kHz): above the highest \
                 frequency in this recording (22.05 kHz)"
            ))
        );
        // A range that starts exactly at the recording's highest frequency.
        let b = band("Test bat", 48_000.0, 60_000.0, 48_000.0);
        assert_eq!(
            b.menu_note(),
            Some(spaced(
                "Above the highest frequency in this recording (48 kHz)"
            ))
        );
    }

    #[test]
    fn a_range_cut_to_a_sliver_names_the_part_inside() {
        // Eptesicus serotinus (22-55 kHz) in a 44.1 kHz file: 50 Hz left.
        let b = band("Serotine", 22_000.0, 55_000.0, 22_050.0);
        assert_eq!(b.band, None);
        assert_eq!(b.label(), spaced("Serotine (22–55 kHz)"));
        assert_eq!(
            b.menu_note(),
            Some(spaced(
                "Only 22–22.05 kHz of this range is in this recording"
            ))
        );
        assert_eq!(
            b.toast(),
            Some(spaced(
                "Band not set for Serotine (22–55 kHz): only 22–22.05 kHz of this range is in \
                 this recording"
            ))
        );
        // Chalinolobus morio (46.5-56 kHz) in a 96 kHz file: 1.5 kHz left.
        let b = band("Chocolate Wattled Bat", 46_500.0, 56_000.0, 48_000.0);
        assert_eq!(
            b.menu_note(),
            Some(spaced(
                "Only 46.5–48 kHz of this range is in this recording"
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
        assert_eq!(
            b.menu_note(),
            Some(spaced(
                "Band 35–48 kHz: 48 kHz is the highest frequency in this recording"
            ))
        );
        assert_eq!(
            b.toast(),
            Some(spaced(
                "Band cut to 35–48 kHz: 48 kHz is the highest frequency in this recording"
            ))
        );
    }

    #[test]
    fn a_cut_band_never_reads_as_one_frequency() {
        // A range cut at a 44.1 kHz file's 22.05 kHz with the minimum 2 kHz
        // left. Whole kHz at each end would give "20–22 kHz".
        let b = band("Test bat", 20_050.0, 25_000.0, 22_050.0);
        assert_eq!(
            b.toast(),
            Some(spaced(
                "Band cut to 20.05–22.05 kHz: 22.05 kHz is the highest frequency in this \
                 recording"
            ))
        );
    }

    #[test]
    fn a_range_that_fits_needs_no_note() {
        // Myotis fimbriatus (35-80 kHz) in a 384 kHz file.
        let b = band("Fringed Long-footed Myotis", 35_000.0, 80_000.0, 192_000.0);
        assert_eq!(b.band, Some(FocusRange::new(35_000.0, 80_000.0)));
        assert!(!b.is_cut());
        assert_eq!(b.menu_note(), None);
        assert_eq!(b.toast(), None);
        // A range that ends exactly at the recording's highest frequency.
        let b = band("Test bat", 16_000.0, 48_000.0, 48_000.0);
        assert!(!b.is_cut());
        assert_eq!(b.menu_note(), None);
        assert_eq!(b.toast(), None);
    }

    #[test]
    fn the_lowest_bat_frequency_row_says_why_it_is_off() {
        let range = FocusRange::lowest_bat_band(16_000.0);
        assert_eq!(unusable_note(range, 22_050.0), None);
        // A 33 kHz file: 500 Hz left.
        assert_eq!(
            unusable_note(range, 16_500.0),
            Some(spaced(
                "Only 16–16.5 kHz of this range is in this recording"
            ))
        );
        // A 16 kHz file.
        assert_eq!(
            unusable_note(range, 8_000.0),
            Some(spaced(
                "Above the highest frequency in this recording (8 kHz)"
            ))
        );
    }

    #[test]
    fn species_ranges_keep_their_tenth_of_a_kilohertz() {
        // Chalinolobus morio (46.5-56 kHz).
        let b = band("Chocolate Wattled Bat", 46_500.0, 56_000.0, 192_000.0);
        assert_eq!(b.label(), spaced("Chocolate Wattled Bat (46.5–56 kHz)"));
    }
}
