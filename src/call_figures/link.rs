//! One species for the Calls tab and the Bat book: a species chosen in one is
//! the chosen one in the other too. Also where a species' name comes from.

use super::compared::{Compared, Label};
use super::{book, open_sound};
use crate::bat_book::auto_resolve::{
    country_region, find_species, get_scientific_name, is_auto_id, NamedBy,
};
use crate::bat_book::call_sketch;
use crate::bat_book::types::{BatSpecies, Commonness};
use crate::components::bat_book_menu::{detected_species, follow_calls};
use crate::dsp::call_shape::CallFigures;
use crate::pip::focus::SoundId;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::sync::Arc;

/// Medians of the calls that are like the open one, for what needs more than one call.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Medians {
    pub interval_ms: Option<f64>,
    /// kHz per ms, negative when the frequency falls.
    pub sweep_rate: Option<f64>,
    /// The share of the time that the calls take up.
    pub duty_cycle: Option<f64>,
}

/// The call that is open in the Calls tab. Kept while another tab is shown.
#[derive(Clone, Debug)]
pub struct OpenCall {
    pub sound: SoundId,
    /// The recording's id. `None`: live sound.
    pub file: Option<u64>,
    pub rate: u32,
    /// Its number in the tab's list, from 1.
    pub number: usize,
    pub call: CallFigures,
    pub medians: Medians,
}

/// The open call, when it is one of the open recording and can be compared with
/// the bat book. Tracked.
pub fn open_call(state: AppState) -> Option<Arc<OpenCall>> {
    let open = state.call_figures.open_call().get()?;
    let is_here = open_sound(state).is_some_and(|s| s.id() == open.sound);
    (is_here && book::has_typical(&open.call)).then_some(open)
}

/// The bat book species that the open recording's metadata names, and whether
/// a person or software named it. Tracked.
fn named_in_metadata(state: AppState) -> Option<(&'static BatSpecies, NamedBy)> {
    let index = state.library.current_index().get()?;
    state.library.files().with(|files| {
        let file = files.get(index)?;
        let species = find_species(&get_scientific_name(file)?, country_region(file))?;
        let by = match is_auto_id(file) {
            true => NamedBy::Software,
            false => NamedBy::Person,
        };
        Some((species, by))
    })
}

/// The bat book species that the open recording's metadata names. Tracked.
pub fn in_metadata(state: AppState) -> Option<&'static BatSpecies> {
    named_in_metadata(state).map(|(species, _)| species)
}

/// The species that the user chose for the calls of the recording. Tracked.
pub fn chosen(state: AppState, file: Option<u64>, rate: u32) -> Option<Compared> {
    let chosen = state.call_figures.species().get();
    Some(chosen.filter(|c| c.file == file)?.at_rate(rate))
}

/// The species that the user chose in the Bat book for the open recording.
/// Tracked.
pub fn picked_in_book(state: AppState) -> Option<&'static str> {
    let file = state.current_file_id_tracked()?;
    if state.bat_book.picked_for_file().get() != Some(file) {
        return None;
    }
    let id = crate::components::species_panel::shown_id(state)?;
    call_sketch::for_species(&id).map(|s| s.id.as_str())
}

/// Compares the calls that are like `open` with `species`. `None`: with none.
fn set_compared(state: AppState, open: &OpenCall, species: Option<&'static str>) {
    let named = untrack(|| in_metadata(state));
    let named = named.and_then(|s| call_sketch::for_species(&s.id));
    let named = named.filter(|s| book::fit(&open.call, s).is_some());
    let label = named.map(|s| Label {
        species: s.id.as_str(),
        hz: book::typical_hz(s),
    });
    let before = untrack(|| chosen(state, open.file, open.rate));
    let mut all = before.unwrap_or_else(|| Compared::new(open.file, open.rate));
    match species {
        Some(s) => all.choose(&open.call, s, label.as_ref()),
        None => all.close(&open.call, label.as_ref()),
    }
    state.call_figures.species().set(Some(all));
}

/// The user chose `species` in the Calls tab, or closed the comparison.
pub fn compare(state: AppState, open: &OpenCall, species: Option<&'static str>) {
    set_compared(state, open, species);
    if let Some(species) = species {
        follow_calls(state, species, true);
    }
}

/// The user chose a species in the Bat book.
pub fn chosen_in_book(state: AppState, id: &str) {
    let Some(open) = untrack(|| open_call(state)) else {
        return;
    };
    let species = call_sketch::for_species(id);
    if let Some(s) = species.filter(|s| book::fit(&open.call, s).is_some()) {
        set_compared(state, &open, Some(s.id.as_str()));
    }
}

/// What is known about a species in this recording and region, beside how its
/// calls fit: how common it is, and what named it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub commonness: Option<Commonness>,
    /// The metadata names it.
    pub in_metadata: Option<NamedBy>,
    /// The classifiers that found it.
    pub found_by: Vec<&'static str>,
}

impl Known {
    /// "Named in the metadata, detected by BattyBirdNET". `None`: neither.
    pub fn sentence(&self) -> Option<String> {
        let found = (!self.found_by.is_empty())
            .then(|| format!("etected by {}", self.found_by.join(" and ")));
        let named = self.in_metadata.map(|by| match by {
            NamedBy::Person => "Named in the metadata",
            NamedBy::Software => "Named in the metadata (auto ID)",
        });
        match (named, found) {
            (Some(named), Some(found)) => Some(format!("{named}, d{found}")),
            (Some(named), None) => Some(named.to_string()),
            (None, found) => found.map(|found| format!("D{found}")),
        }
    }

    /// "common · metadata"
    pub fn text(&self) -> String {
        let common = self.commonness.map(|c| c.label().to_lowercase());
        let named = self.in_metadata.map(|by| match by {
            NamedBy::Person => "metadata".to_string(),
            NamedBy::Software => "metadata (auto ID)".to_string(),
        });
        let found = self.found_by.iter().map(|m| m.to_string());
        let all: Vec<String> = common.into_iter().chain(named).chain(found).collect();
        all.join(" \u{b7} ")
    }
}

/// For a list of species. Tracked.
pub struct Names {
    metadata: Option<(&'static str, NamedBy)>,
    found: Vec<(String, Vec<&'static str>)>,
}

impl Names {
    pub fn of(state: AppState) -> Self {
        Self {
            metadata: named_in_metadata(state).map(|(s, by)| (s.id.as_str(), by)),
            found: detected_species(state),
        }
    }

    pub fn known(&self, id: &str, commonness: Option<Commonness>) -> Known {
        let found = self.found.iter().find(|(s, _)| s == id);
        Known {
            commonness,
            in_metadata: self.metadata.filter(|(s, _)| *s == id).map(|(_, by)| by),
            found_by: found.map_or_else(Vec::new, |(_, by)| by.clone()),
        }
    }
}
