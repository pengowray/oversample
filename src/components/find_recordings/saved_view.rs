//! The stars, buttons and lists for favourites and saved searches (`favourites.rs`):
//! the star on a species heading and after the Where menu, the Save search button,
//! and the Saved searches and Favourite species sections at the top of the left pane.

use leptos::prelude::*;

use crate::components::icons::Icon;
use crate::search_client::{self as search, SpeciesHit, SpeciesSort};

use super::favourites::{self, FavSpecies, Saved, SavedNear, SavedPick, SavedSearch};
use super::model::{FavCounts, Find, NearMode, Selected};
use super::text::*;

impl Find {
    /// Changes the saved lists and writes them to storage.
    fn update_saved(self, change: impl FnOnce(&mut Saved)) {
        self.saved.update(change);
        self.saved.with_untracked(favourites::store);
    }

    /// The current search, as it would be saved. "Near me" and "Near the current
    /// recording" keep only the choice, never the position. A country and a point
    /// are never both set.
    pub fn current_search(self) -> SavedSearch {
        let near = match self.near_mode.get() {
            NearMode::Anywhere => SavedNear::Anywhere,
            NearMode::Me => SavedNear::Me,
            NearMode::File => SavedNear::File,
            NearMode::Map => match self.map_point.get() {
                Some((lat, lon)) => SavedNear::Map { lat, lon },
                None => SavedNear::Anywhere,
            },
        };
        let whole_country = near != SavedNear::Anywhere && self.whole_country.get();
        SavedSearch {
            query: self.query.get().trim().to_string(),
            group: self.group.get(),
            country: if near == SavedNear::Anywhere {
                self.country.get()
            } else {
                None
            },
            min_smp: self.min_smp.get(),
            sources: self.sources.get(),
            near,
            km: self.km.get(),
            whole_country,
            pick: match self.selected.get() {
                // The admin lists are not searches; an observation is its link, which
                // is the search text.
                Selected::All | Selected::Admin(_) | Selected::Observation(_) => SavedPick::All,
                Selected::Soundscapes => SavedPick::Soundscapes,
                Selected::Species(h) => SavedPick::Species {
                    species: FavSpecies::from_hit(&h),
                },
            },
            rec_sort: self.rec_sort.get().param().map(str::to_string),
            species_sort: (self.species_sort.get() == SpeciesSort::Name).then(|| "name".into()),
        }
    }

    /// Sets every filter and the selection from a saved search. "Near me" finds the
    /// location again. A search saved by an older version with both a country and a
    /// point keeps the point (`Saved::parse` has already dropped the country).
    pub fn apply_search(self, s: &SavedSearch) {
        self.query.set(s.query.clone());
        self.group.set(s.group.clone());
        self.country.set(s.country.clone());
        self.min_smp.set(s.min_smp);
        self.sources.set(s.sources.clone());
        self.km.set(s.km);
        self.whole_country.set(s.whole_country);
        self.rec_sort.set(s.rec_sort());
        self.species_sort.set(s.species_sort());
        let mode = match s.near {
            SavedNear::Anywhere => NearMode::Anywhere,
            SavedNear::Me => NearMode::Me,
            SavedNear::File => NearMode::File,
            SavedNear::Map { lat, lon } => {
                self.map_point.set(Some((lat, lon)));
                NearMode::Map
            }
        };
        if let Err(why) = self.set_near_mode(mode) {
            self.error.set(Some(
                if why == NEAR_FILE_NONE_OPEN {
                    APPLIED_NO_FILE_OPEN
                } else {
                    APPLIED_FILE_NO_GPS
                }
                .to_string(),
            ));
        }
        self.select(match &s.pick {
            SavedPick::All => Selected::All,
            SavedPick::Soundscapes => Selected::Soundscapes,
            SavedPick::Species { species } => Selected::Species(species.to_hit()),
        });
    }
}

/// A saved search's name, with country names as the dialog gives them.
fn search_name(s: &SavedSearch) -> String {
    s.name(&search::country_name, &|lat, lon| {
        crate::recording_place::country_code::country_code_at(lat, lon)
            .map(|(cc, _)| search::country_name(cc))
    })
}

/// The star after a species' name in the right pane's heading.
pub(super) fn species_star(f: Find, hit: SpeciesHit) -> impl IntoView {
    let key = hit.key.clone();
    let starred = Memo::new(move |_| f.saved.with(|s| s.has_species(&key)));
    let label = move || {
        if starred.get() {
            REMOVE_FAVOURITE
        } else {
            ADD_FAVOURITE
        }
    };
    view! {
        <button
            class="find-star"
            class:active=move || starred.get()
            title=label
            aria-label=label
            on:click=move |_| f.update_saved(|s| s.toggle_species(FavSpecies::from_hit(&hit)))
        >
            {move || if starred.get() {
                view! { <Icon kind=Icon::StarFilled /> }
            } else {
                view! { <Icon kind=Icon::Star /> }
            }}
        </button>
    }
}

/// The star after the Where menu, for the country chosen in it. Shown only while
/// Where is set to a country.
pub(super) fn country_star(f: Find) -> impl IntoView {
    let current = Memo::new(move |_| f.country.get());
    let starred = Memo::new(move |_| {
        current.with(|c| {
            c.as_ref()
                .is_some_and(|c| f.saved.with(|s| s.has_country(c)))
        })
    });
    let label = move || {
        fill(
            if starred.get() {
                REMOVE_COUNTRY_FAVOURITE
            } else {
                ADD_COUNTRY_FAVOURITE
            },
            &[(
                "country",
                &current
                    .get()
                    .map(|c| search::country_name(&c))
                    .unwrap_or_default(),
            )],
        )
    };
    view! {
        <button
            class="find-star"
            class:active=move || starred.get()
            title=label
            aria-label=label
            on:click=move |_| {
                if let Some(c) = current.get_untracked() {
                    f.update_saved(|s| s.toggle_country(&c));
                }
            }
        >
            {move || if starred.get() {
                view! { <Icon kind=Icon::StarFilled /> }
            } else {
                view! { <Icon kind=Icon::Star /> }
            }}
        </button>
    }
}

/// "Save search" at the end of the filter row, or "Search saved" (disabled) when the
/// search is in Saved searches.
pub(super) fn save_button(f: Find) -> impl IntoView {
    let current = Memo::new(move |_| f.current_search());
    let is_saved =
        Memo::new(move |_| current.with(|c| f.saved.with(|s| s.find_search(c).is_some())));
    view! {
        <button
            class="xc-btn xc-btn-small find-save-search"
            disabled=move || is_saved.get()
            on:click=move |_| {
                let search = current.get_untracked();
                f.update_saved(|s| s.add_search(search));
            }
        >
            {move || if is_saved.get() { SEARCH_SAVED } else { SAVE_SEARCH }}
        </button>
    }
}

/// The Saved searches section: one row per search, which applies it, and a remove
/// button. Nothing when there are none.
pub(super) fn saved_searches(f: Find) -> impl IntoView {
    let current = Memo::new(move |_| f.current_search());
    move || {
        let list = f.saved.with(|s| s.searches.clone());
        (!list.is_empty()).then(|| {
            let rows = list
                .into_iter()
                .enumerate()
                .map(|(i, s)| {
                    let name = search_name(&s);
                    let remove_label = format!("{REMOVE_SAVED_SEARCH}: {name}");
                    let for_click = s.clone();
                    view! {
                        <div class="find-saved-item">
                            <button
                                class="find-species-row find-saved-row"
                                class:selected=move || current.with(|c| c.same_as(&s))
                                on:click=move |_| f.apply_search(&for_click)
                            >
                                <span class="find-sp-name">{name}</span>
                            </button>
                            <button
                                class="find-saved-remove"
                                title=REMOVE_SAVED_SEARCH
                                aria-label=remove_label
                                on:click=move |_| f.update_saved(|s| s.remove_search(i))
                            >
                                {"\u{00D7}"}
                            </button>
                        </div>
                    }
                })
                .collect::<Vec<_>>();
            view! {
                <div class="find-list-subhead">{SAVED_SEARCHES}</div>
                {rows}
            }
        })
    }
}

/// Whether the Favourite species section was left folded.
pub(super) fn fav_folded_stored() -> bool {
    crate::settings::get_raw(crate::settings::keys::FIND_FAV_FOLDED).as_deref() == Some("true")
}

/// The favourites the section lists, each with its recordings under the filters, and
/// how many it leaves out for having none. `None` while the counts are on their way.
/// With no counts (an older server) every favourite is listed, with no count.
pub(super) fn fav_rows(
    list: &[FavSpecies],
    counts: &FavCounts,
) -> Option<(Vec<(FavSpecies, Option<u64>)>, usize)> {
    let rows: Vec<(FavSpecies, Option<u64>)> = match counts {
        FavCounts::Waiting => return None,
        FavCounts::Unknown => list.iter().map(|fav| (fav.clone(), None)).collect(),
        FavCounts::Known(c) => list
            .iter()
            .filter_map(|fav| {
                let n = c.get(&fav.key).copied().unwrap_or(0);
                (n > 0).then(|| (fav.clone(), Some(n)))
            })
            .collect(),
    };
    let left_out = list.len() - rows.len();
    Some((rows, left_out))
}

/// The Favourite species section: the favourites with recordings under the filters,
/// with their counts (one request for all, `FavCounts`). Its heading folds it; when no
/// favourite has recordings, the heading shows alone, with the number filtered out.
pub(super) fn favourite_species(f: Find) -> impl IntoView {
    let folded = f.fav_folded;
    move || {
        let list = f.saved.with(|s| s.species.clone());
        if list.is_empty() {
            return None;
        }
        let (rows, left_out) = f.fav_counts.with(|c| fav_rows(&list, c))?;
        let note = (left_out > 0).then(|| {
            let text = fill(
                FAVOURITES_FILTERED,
                &[
                    ("n", &left_out.to_string()),
                    ("total", &list.len().to_string()),
                ],
            );
            view! { <span class="find-fav-note">{format!(" \u{00B7} {text}")}</span> }
        });
        if rows.is_empty() {
            return Some(
                view! {
                    <div class="find-list-subhead find-fav-head">{FAVOURITE_SPECIES}{note}</div>
                }
                .into_any(),
            );
        }
        let is_folded = folded.get();
        let rows = rows
            .into_iter()
            .filter(|_| !is_folded)
            .map(|(fav, n)| {
                let hit = fav.to_hit();
                let key = hit.key.clone();
                let (first, second) = super::species_pane::species_lines(&hit, false);
                view! {
                    <button
                        class="find-species-row"
                        class:selected=move || f.selected.with(|s| matches!(s, Selected::Species(h) if h.key == key))
                        on:click={
                            let hit = hit.clone();
                            move |_| f.select(Selected::Species(hit.clone()))
                        }
                    >
                        <span class="find-sp-name">{first}</span>
                        {n.map(|n| view! { <span class="find-sp-count">{with_commas(n)}</span> })}
                        <span class="find-sp-sci">{second}</span>
                    </button>
                }
            })
            .collect::<Vec<_>>();
        Some(
            view! {
                <button
                    class="find-list-subhead find-fav-head find-fav-toggle"
                    aria-expanded=if is_folded { "false" } else { "true" }
                    on:click=move |_| {
                        let now = !folded.get_untracked();
                        folded.set(now);
                        crate::settings::set_raw(
                            crate::settings::keys::FIND_FAV_FOLDED,
                            if now { "true" } else { "false" },
                        );
                    }
                >
                    <span class="find-fav-chevron" class:open=!is_folded>
                        <Icon kind=Icon::ChevronRight />
                    </span>
                    {FAVOURITE_SPECIES}
                    {note}
                </button>
                {rows}
            }
            .into_any(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fav(key: &str) -> FavSpecies {
        FavSpecies {
            key: key.into(),
            gen: "G".into(),
            sp: "s".into(),
            grp: "frogs".into(),
            en: String::new(),
            local: None,
            iucn_taxon_id: None,
            wiki_en: None,
            kind: None,
        }
    }

    #[test]
    fn favourites_without_recordings_are_left_out() {
        let list = vec![fav("b:A a"), fav("b:B b"), fav("b:C c")];
        assert_eq!(fav_rows(&list, &FavCounts::Waiting), None);
        let (rows, left_out) = fav_rows(&list, &FavCounts::Unknown).unwrap();
        assert_eq!((rows.len(), left_out), (3, 0));
        assert!(rows.iter().all(|(_, n)| n.is_none()));
        let counts = FavCounts::Known([("b:A a".to_string(), 4), ("b:B b".to_string(), 0)].into());
        let (rows, left_out) = fav_rows(&list, &counts).unwrap();
        let keys: Vec<(&str, Option<u64>)> =
            rows.iter().map(|(f, n)| (f.key.as_str(), *n)).collect();
        assert_eq!(keys, [("b:A a", Some(4))]);
        assert_eq!(left_out, 2);
    }
}
