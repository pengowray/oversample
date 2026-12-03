//! Favourite species, favourite countries and saved searches: the data, its JSON in
//! localStorage (`settings::keys::FIND_SAVED`), and the names of saved searches.
//!
//! Stored as `{"v":1,"species":[...],"countries":[...],"searches":[...]}`. Reading is
//! lenient: an entry that does not parse is dropped and the rest are kept, and
//! anything unreadable gives empty lists, so the dialog works without storage.
//!
//! A saved search set to "Near me" or "Near the current recording" keeps only the
//! choice, never the position or its country: the position is found again when the
//! search is applied. A point chosen on the map is kept, rounded as the search sends
//! it.
//!
//! A search has a country or a point, never both. Searches saved by earlier versions
//! may have both; reading them keeps the point and drops the country.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::search_client::{RecSort, SpeciesHit, SpeciesSort, DEFAULT_KM};

use super::text::*;

const VERSION: u32 = 1;

/// A favourite species: what the list needs to show and select it with no request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct FavSpecies {
    pub key: String,
    pub gen: String,
    #[serde(default)]
    pub sp: String,
    #[serde(default)]
    pub grp: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub en: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iucn_taxon_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wiki_en: Option<String>,
    /// "cycad": shown under the scientific name of a species with no common name.
    /// Favourites stored before servers sent it have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

impl FavSpecies {
    pub fn from_hit(h: &SpeciesHit) -> Self {
        FavSpecies {
            key: h.key.clone(),
            gen: h.gen.clone(),
            sp: h.sp.clone(),
            grp: h.grp.clone(),
            en: h.en.clone(),
            local: h.local.clone().filter(|s| !s.is_empty()),
            iucn_taxon_id: h.iucn_taxon_id,
            wiki_en: h.wiki_en.clone(),
            kind: h.kind.clone().filter(|s| !s.is_empty()),
        }
    }

    /// The species as the list gives it. Its count is unknown (0): the right pane
    /// asks for its recordings under the filters of the moment.
    pub fn to_hit(&self) -> SpeciesHit {
        SpeciesHit {
            key: self.key.clone(),
            gen: self.gen.clone(),
            sp: self.sp.clone(),
            rank: if self.sp.is_empty() { 1 } else { 0 },
            grp: self.grp.clone(),
            en: self.en.clone(),
            local: self.local.clone(),
            local_lang: None,
            n: 0,
            sources: Default::default(),
            iucn_taxon_id: self.iucn_taxon_id,
            wikidata: None,
            wiki_en: self.wiki_en.clone(),
            matched: None,
            kind: self.kind.clone(),
        }
    }
}

/// The point choice of a saved search's Where filter; a country is
/// `SavedSearch::country`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub(super) enum SavedNear {
    Anywhere,
    Me,
    File,
    /// A map point, rounded to 0.1 degree.
    Map {
        lat: f64,
        lon: f64,
    },
}

/// What the right pane shows for a saved search.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "show", rename_all = "lowercase")]
pub(super) enum SavedPick {
    All,
    Soundscapes,
    Species { species: FavSpecies },
}

fn default_km() -> u32 {
    DEFAULT_KM
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct SavedSearch {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub min_smp: Option<u32>,
    /// The Source filter's sources (`xc`, `inat`, ...); empty for every source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    pub near: SavedNear,
    #[serde(default = "default_km")]
    pub km: u32,
    /// "within <country>" in place of `km`.
    #[serde(default)]
    pub whole_country: bool,
    pub pick: SavedPick,
    /// The `sort` parameter of the recordings order; None for the default order.
    #[serde(default)]
    pub rec_sort: Option<String>,
    /// "name" for the species list by scientific name; None for most recordings first.
    #[serde(default)]
    pub species_sort: Option<String>,
}

impl SavedSearch {
    /// The settings that matter, so two searches that list the same thing compare
    /// equal: the distance does not count with Near set to Anywhere or with
    /// "within <country>", and a species is compared by its key.
    fn normalised(&self) -> SavedSearch {
        let mut s = self.clone();
        s.query = s.query.trim().to_string();
        if s.near == SavedNear::Anywhere {
            s.whole_country = false;
        }
        if s.near == SavedNear::Anywhere || s.whole_country {
            s.km = DEFAULT_KM;
        }
        if let SavedPick::Species { species } = &s.pick {
            s.pick = SavedPick::Species {
                species: FavSpecies {
                    key: species.key.clone(),
                    gen: String::new(),
                    sp: String::new(),
                    grp: String::new(),
                    en: String::new(),
                    local: None,
                    iucn_taxon_id: None,
                    wiki_en: None,
                    kind: None,
                },
            };
        }
        if s.rec_sort.as_deref().map(RecSort::from_param) == Some(RecSort::Default) {
            s.rec_sort = None;
        }
        s.sources.sort_by_key(|k| super::model::source_rank(k));
        s
    }

    pub fn same_as(&self, other: &SavedSearch) -> bool {
        self.normalised() == other.normalised()
    }

    pub fn rec_sort(&self) -> RecSort {
        self.rec_sort
            .as_deref()
            .map(RecSort::from_param)
            .unwrap_or_default()
    }

    pub fn species_sort(&self) -> SpeciesSort {
        if self.species_sort.as_deref() == Some("name") {
            SpeciesSort::Name
        } else {
            SpeciesSort::Count
        }
    }

    /// Whether the search sends a point and a distance (so "nearest first" applies).
    fn has_distance(&self) -> bool {
        self.near != SavedNear::Anywhere && !self.whole_country
    }

    /// The name shown in the list, built from the search:
    /// "“pipistrelle” · Bats · Australia · 192 kHz or more".
    /// `country_name` names an ISO code; `point_country` names the country of a
    /// map point (None at sea).
    pub fn name(
        &self,
        country_name: &dyn Fn(&str) -> String,
        point_country: &dyn Fn(f64, f64) -> Option<String>,
    ) -> String {
        let mut parts: Vec<String> = Vec::new();
        let q = self.query.trim();
        if !q.is_empty() {
            parts.push(format!("\u{201C}{q}\u{201D}"));
        }
        match &self.pick {
            SavedPick::All => {}
            SavedPick::Soundscapes => parts.push(SOUNDSCAPES.to_string()),
            SavedPick::Species { species } => {
                let hit = species.to_hit();
                parts.push(one_line_name(
                    hit.common_name(),
                    &hit.scientific(),
                    hit.kind.as_deref(),
                ));
            }
        }
        if let Some(g) = &self.group {
            parts.push(group_label(g).to_string());
        }
        if let Some(c) = &self.country {
            parts.push(country_name(c));
        }
        let km = self.km.to_string();
        let near = match (&self.near, self.whole_country) {
            (SavedNear::Anywhere, _) => None,
            (SavedNear::Me, false) => Some(fill(NAME_NEAR_ME, &[("km", &km)])),
            (SavedNear::Me, true) => Some(NAME_COUNTRY_OF_ME.to_string()),
            (SavedNear::File, false) => Some(fill(NAME_NEAR_FILE, &[("km", &km)])),
            (SavedNear::File, true) => Some(NAME_COUNTRY_OF_FILE.to_string()),
            (SavedNear::Map { lat, lon }, true) if point_country(*lat, *lon).is_some() => {
                Some(fill(
                    NAME_WITHIN_COUNTRY,
                    &[("country", &point_country(*lat, *lon).unwrap_or_default())],
                ))
            }
            (SavedNear::Map { lat, lon }, _) => Some(fill(
                NAME_NEAR_POINT,
                &[
                    ("km", &km),
                    (
                        "point",
                        &crate::components::map_pick::format_lat_lon(*lat, *lon),
                    ),
                ],
            )),
        };
        parts.extend(near);
        if let Some(r) = self.min_smp {
            parts.push(rate_label(r));
        }
        if !self.sources.is_empty() {
            let mut keys: Vec<&String> = self.sources.iter().collect();
            keys.sort_by_key(|k| super::model::source_rank(k));
            let names: Vec<&str> = keys
                .into_iter()
                .map(|k| crate::search_client::source_label(k))
                .collect();
            parts.push(names.join(", "));
        }
        let near = self.has_distance();
        let sort = self.rec_sort().resolved(near);
        if sort != RecSort::Default.resolved(near) {
            parts.push(sort_name(sort).to_string());
        }
        if self.species_sort() == SpeciesSort::Name {
            parts.push(NAME_SPECIES_BY_NAME.to_string());
        }
        if parts.is_empty() {
            return ALL_RECORDINGS.to_string();
        }
        parts.join(" \u{00B7} ")
    }
}

/// Everything kept in localStorage.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Saved {
    pub species: Vec<FavSpecies>,
    /// ISO alpha-2 codes.
    pub countries: Vec<String>,
    pub searches: Vec<SavedSearch>,
}

fn entries<T: for<'de> Deserialize<'de>>(v: Option<&Value>) -> Vec<T> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|e| serde_json::from_value(e.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn is_country_code(c: &str) -> bool {
    c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase())
}

impl Saved {
    pub fn parse(raw: &str) -> Saved {
        let Ok(v) = serde_json::from_str::<Value>(raw) else {
            return Saved::default();
        };
        let mut s = Saved {
            species: entries(v.get("species")),
            countries: entries::<String>(v.get("countries"))
                .into_iter()
                .filter(|c| is_country_code(c))
                .collect(),
            searches: entries::<SavedSearch>(v.get("searches"))
                .into_iter()
                .map(|mut s| {
                    // Saved by a version that allowed a country and a point together.
                    if s.near != SavedNear::Anywhere {
                        s.country = None;
                    }
                    s
                })
                .collect(),
        };
        let mut seen = std::collections::HashSet::new();
        s.species.retain(|sp| seen.insert(sp.key.clone()));
        let mut seen = std::collections::HashSet::new();
        s.countries.retain(|c| seen.insert(c.clone()));
        s
    }

    pub fn to_json(&self) -> String {
        serde_json::json!({
            "v": VERSION,
            "species": self.species,
            "countries": self.countries,
            "searches": self.searches,
        })
        .to_string()
    }

    pub fn has_species(&self, key: &str) -> bool {
        self.species.iter().any(|s| s.key == key)
    }

    /// Stars or unstars a species. A new favourite goes to the end of the list.
    pub fn toggle_species(&mut self, sp: FavSpecies) {
        if let Some(i) = self.species.iter().position(|s| s.key == sp.key) {
            self.species.remove(i);
        } else {
            self.species.push(sp);
        }
    }

    pub fn has_country(&self, cc: &str) -> bool {
        self.countries.iter().any(|c| c == cc)
    }

    pub fn toggle_country(&mut self, cc: &str) {
        if let Some(i) = self.countries.iter().position(|c| c == cc) {
            self.countries.remove(i);
        } else if is_country_code(cc) {
            self.countries.push(cc.to_string());
        }
    }

    /// The saved search that lists the same as `s`, if there is one.
    pub fn find_search(&self, s: &SavedSearch) -> Option<usize> {
        self.searches.iter().position(|x| x.same_as(s))
    }

    /// Adds a search at the end; a search already saved is left where it is.
    pub fn add_search(&mut self, s: SavedSearch) {
        if self.find_search(&s).is_none() {
            self.searches.push(s);
        }
    }

    pub fn remove_search(&mut self, i: usize) {
        if i < self.searches.len() {
            self.searches.remove(i);
        }
    }
}

/// The saved lists, or empty lists when storage is unavailable or unreadable.
pub(super) fn load() -> Saved {
    crate::settings::get_raw(crate::settings::keys::FIND_SAVED)
        .map(|raw| Saved::parse(&raw))
        .unwrap_or_default()
}

/// Saves the lists; nothing happens when storage is unavailable.
pub(super) fn store(s: &Saved) {
    crate::settings::set_raw(crate::settings::keys::FIND_SAVED, &s.to_json());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pip() -> FavSpecies {
        FavSpecies {
            key: "t:17317".into(),
            gen: "Pipistrellus".into(),
            sp: "pipistrellus".into(),
            grp: "bats".into(),
            en: "Common Pipistrelle".into(),
            local: None,
            iucn_taxon_id: Some(17317),
            wiki_en: None,
            kind: None,
        }
    }

    fn search(near: SavedNear) -> SavedSearch {
        SavedSearch {
            query: String::new(),
            group: None,
            country: None,
            min_smp: None,
            sources: Vec::new(),
            near,
            km: DEFAULT_KM,
            whole_country: false,
            pick: SavedPick::All,
            rec_sort: None,
            species_sort: None,
        }
    }

    fn name(s: &SavedSearch) -> String {
        let cn = |c: &str| match c {
            "AU" => "Australia".to_string(),
            other => other.to_string(),
        };
        let pc = |lat: f64, _lon: f64| (lat < 0.0).then(|| "Australia".to_string());
        s.name(&cn, &pc)
    }

    #[test]
    fn round_trip() {
        let mut s = Saved::default();
        s.toggle_species(pip());
        s.toggle_country("AU");
        s.add_search(SavedSearch {
            query: "pipistrelle".into(),
            group: Some("bats".into()),
            min_smp: Some(192_000),
            sources: vec!["xc".into(), "rbins".into()],
            pick: SavedPick::Species { species: pip() },
            rec_sort: Some("source_grade".into()),
            ..search(SavedNear::Map {
                lat: -33.9,
                lon: 151.2,
            })
        });
        let json = s.to_json();
        assert!(json.starts_with("{") && json.contains("\"v\":1"));
        assert_eq!(Saved::parse(&json), s);
        // A search with every source saves no `sources`, as before the filter.
        let mut all = Saved::default();
        all.add_search(search(SavedNear::Anywhere));
        assert!(!all.to_json().contains("sources"));
    }

    #[test]
    fn a_species_with_no_common_name_keeps_its_kind() {
        let cycad = FavSpecies {
            key: "b:Cycas revoluta".into(),
            gen: "Cycas".into(),
            sp: "revoluta".into(),
            grp: "plants".into(),
            en: String::new(),
            local: None,
            iucn_taxon_id: None,
            wiki_en: None,
            kind: Some("cycad".into()),
        };
        let mut s = Saved::default();
        s.toggle_species(cycad.clone());
        let json = s.to_json();
        assert!(json.contains(r#""kind":"cycad""#), "{json}");
        assert_eq!(
            Saved::parse(&json).species[0].to_hit().kind.as_deref(),
            Some("cycad")
        );
        // Stored before favourites kept a kind: read with none.
        let old = Saved::parse(
            r#"{"v":1,"species":[{"key":"b:Cycas revoluta","gen":"Cycas","sp":"revoluta","grp":"plants"}]}"#,
        );
        assert_eq!(old.species[0].kind, None);
        assert_eq!(
            name(&SavedSearch {
                pick: SavedPick::Species { species: cycad },
                ..search(SavedNear::Anywhere)
            }),
            "Cycas revoluta (cycad)"
        );
    }

    #[test]
    fn reads_what_it_can() {
        assert_eq!(Saved::parse(""), Saved::default());
        assert_eq!(Saved::parse("not json"), Saved::default());
        assert_eq!(Saved::parse("[1,2]"), Saved::default());
        let s = Saved::parse(
            r#"{"v":1,"species":[{"key":"k","gen":"Myotis"},{"gen":"no key"},5],
                "countries":["AU","au","Australia",3,"GB"],
                "searches":[{"near":{"mode":"me"},"pick":{"show":"all"}},{"near":"bad"}]}"#,
        );
        assert_eq!(s.species.len(), 1);
        assert_eq!(s.species[0].gen, "Myotis");
        assert_eq!(s.countries, ["AU", "GB"]);
        assert_eq!(s.searches.len(), 1);
        assert_eq!(s.searches[0].near, SavedNear::Me);
        assert_eq!(s.searches[0].km, DEFAULT_KM);
    }

    #[test]
    fn an_older_search_with_a_country_and_a_point_keeps_the_point() {
        let s = Saved::parse(
            r#"{"v":1,"searches":[
                {"country":"GB","near":{"mode":"me"},"km":50,"pick":{"show":"all"}},
                {"country":"AU","near":{"mode":"map","lat":-33.9,"lon":151.2},"whole_country":true,"pick":{"show":"all"}},
                {"country":"AU","near":{"mode":"anywhere"},"pick":{"show":"all"}}]}"#,
        );
        assert_eq!(s.searches[0].country, None);
        assert_eq!(s.searches[0].near, SavedNear::Me);
        assert_eq!(name(&s.searches[0]), "Within 50 km of me");
        assert_eq!(s.searches[1].country, None);
        assert_eq!(name(&s.searches[1]), "Within Australia");
        // A country with no point stays.
        assert_eq!(s.searches[2].country.as_deref(), Some("AU"));
        assert_eq!(name(&s.searches[2]), "Australia");
        // The same search as one saved now, with no country.
        assert!(s.searches[0].same_as(&SavedSearch {
            km: 50,
            ..search(SavedNear::Me)
        }));
    }

    #[test]
    fn near_me_keeps_no_position() {
        let mut s = Saved::default();
        s.add_search(search(SavedNear::Me));
        let json = s.to_json();
        assert!(json.contains(r#""near":{"mode":"me"}"#), "{json}");
        assert!(!json.contains("lat"), "{json}");
    }

    #[test]
    fn toggles() {
        let mut s = Saved::default();
        s.toggle_species(pip());
        assert!(s.has_species("t:17317"));
        s.toggle_species(pip());
        assert!(!s.has_species("t:17317"));
        s.toggle_country("AU");
        s.toggle_country("xx");
        assert_eq!(s.countries, ["AU"]);
        s.toggle_country("AU");
        assert!(s.countries.is_empty());
    }

    #[test]
    fn the_same_search_is_saved_once() {
        let mut s = Saved::default();
        let a = SavedSearch {
            query: "pip ".into(),
            km: 50,
            ..search(SavedNear::Anywhere)
        };
        s.add_search(a.clone());
        // The distance does not count with Near set to Anywhere.
        s.add_search(SavedSearch {
            query: "pip".into(),
            ..search(SavedNear::Anywhere)
        });
        assert_eq!(s.searches.len(), 1);
        // A species is the same species whatever its name.
        let mut renamed = pip();
        renamed.en = "Pipistrelle".into();
        s.add_search(SavedSearch {
            pick: SavedPick::Species { species: pip() },
            ..a.clone()
        });
        s.add_search(SavedSearch {
            pick: SavedPick::Species { species: renamed },
            ..a.clone()
        });
        assert_eq!(s.searches.len(), 2);
        s.add_search(SavedSearch {
            near: SavedNear::Me,
            ..a.clone()
        });
        assert_eq!(s.searches.len(), 3);
        s.remove_search(0);
        assert_eq!(s.searches.len(), 2);
        s.remove_search(9);
        assert_eq!(s.searches.len(), 2);
    }

    #[test]
    fn names() {
        assert_eq!(name(&search(SavedNear::Anywhere)), "All recordings");
        assert_eq!(
            name(&SavedSearch {
                sources: vec!["inat".into(), "xc".into()],
                rec_sort: Some("source_grade".into()),
                ..search(SavedNear::Anywhere)
            }),
            "Xeno-canto, iNaturalist \u{b7} By source, then grade"
        );
        assert_eq!(
            name(&SavedSearch {
                query: " pipistrelle ".into(),
                group: Some("bats".into()),
                country: Some("AU".into()),
                min_smp: Some(192_000),
                ..search(SavedNear::Anywhere)
            }),
            "\u{201C}pipistrelle\u{201D} \u{b7} Bats \u{b7} Australia \u{b7} 192 kHz or more"
        );
        assert_eq!(
            name(&SavedSearch {
                pick: SavedPick::Species { species: pip() },
                rec_sort: Some("newest".into()),
                ..search(SavedNear::Me)
            }),
            "Common Pipistrelle \u{b7} Within 100 km of me \u{b7} Newest first"
        );
        // Near me and the whole country: the country is not named.
        assert_eq!(
            name(&SavedSearch {
                whole_country: true,
                species_sort: Some("name".into()),
                ..search(SavedNear::Me)
            }),
            "Country where I am \u{b7} Sorted by scientific name"
        );
        assert_eq!(
            name(&SavedSearch {
                pick: SavedPick::Soundscapes,
                km: 50,
                ..search(SavedNear::Map {
                    lat: -33.9,
                    lon: 151.2
                })
            }),
            "Soundscapes \u{b7} Within 50 km of 33.9\u{b0}\u{a0}S, 151.2\u{b0}\u{a0}E"
        );
        assert_eq!(
            name(&SavedSearch {
                whole_country: true,
                ..search(SavedNear::Map {
                    lat: -33.9,
                    lon: 151.2
                })
            }),
            "Within Australia"
        );
        // Nearest first is the order with a distance, so it is not named; best
        // quality first is named there.
        assert_eq!(
            name(&SavedSearch {
                rec_sort: Some("nearest".into()),
                ..search(SavedNear::File)
            }),
            "Within 100 km of current recording"
        );
        assert_eq!(
            name(&SavedSearch {
                rec_sort: Some("best".into()),
                ..search(SavedNear::File)
            }),
            "Within 100 km of current recording \u{b7} Best quality first"
        );
    }
}
