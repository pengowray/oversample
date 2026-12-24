//! The filter row under the search box: Group, Sample rate, Source, and Where with its
//! distance ("within") or the favourite star of its country.

use oversample_core::erased_sort::SortErased;

use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use crate::components::map_pick::{self, MapPick};
use crate::components::popup::{Align, PopupPanel, Side};
use crate::search_client::{self as search, GroupCount, GROUPS, MIN_RATES, NEWER_GROUPS, RADII_KM};

use super::model::{open_file_point, source_rank, Find, NearMode};
use super::text::*;

impl Find {
    /// Sets Where to a point choice, or to Anywhere. A point replaces the country.
    /// For "Near the current recording", Err gives why the open recording has no
    /// point; Where is then Anywhere.
    pub fn set_near_mode(self, mode: NearMode) -> Result<(), &'static str> {
        let Find {
            state,
            error,
            country,
            near_mode,
            map_point,
            locating,
            ..
        } = self;
        error.set(None);
        if mode != NearMode::Anywhere {
            country.set(None);
        }
        near_mode.set(mode);
        match mode {
            NearMode::Anywhere => self.clear_point(),
            NearMode::File => match open_file_point(state) {
                Ok((lat, lon)) => self.set_point(lat, lon),
                Err(why) => {
                    near_mode.set(NearMode::Anywhere);
                    self.clear_point();
                    return Err(why);
                }
            },
            NearMode::Map => match map_point.get_untracked() {
                Some((lat, lon)) => self.set_point(lat, lon),
                None => {
                    near_mode.set(NearMode::Anywhere);
                    self.clear_point();
                }
            },
            NearMode::Me => {
                self.clear_point();
                locating.set(true);
                spawn_local(async move {
                    let result = crate::device_location::ask(state).await;
                    locating.try_set(false);
                    // Another Where choice made while locating stands.
                    if near_mode.try_get_untracked() != Some(NearMode::Me) {
                        return;
                    }
                    match result {
                        Ok((lat, lon)) => self.set_point(lat, lon),
                        Err(e) => {
                            near_mode.try_set(NearMode::Anywhere);
                            let msg = match e {
                                crate::device_location::LocationError::Denied => {
                                    LOCATION_DENIED.to_string()
                                }
                                crate::device_location::LocationError::Unavailable(r) => {
                                    fill(LOCATION_FAILED, &[("reason", &r)])
                                }
                            };
                            error.try_set(Some(msg));
                        }
                    }
                });
            }
        }
        Ok(())
    }

    /// Sets Where to a country, or to Anywhere with None. A country replaces the
    /// point, and a "Near me" lookup still running is then ignored.
    pub fn set_country(self, cc: Option<String>) {
        self.error.set(None);
        if self.near_mode.get_untracked() != NearMode::Anywhere {
            self.near_mode.set(NearMode::Anywhere);
            self.clear_point();
        }
        self.country.set(cc);
    }

    /// A point chosen on the map, already rounded.
    pub fn use_map_point(self, p: (f64, f64)) {
        self.map_open.set(false);
        self.map_point.set(Some(p));
        let _ = self.set_near_mode(NearMode::Map);
    }
}

/// The Where menu's value for a point choice ("" for Anywhere). A country's value
/// is its ISO code, which is upper case.
fn near_value(mode: NearMode) -> &'static str {
    match mode {
        NearMode::Anywhere => "",
        NearMode::Me => "me",
        NearMode::File => "file",
        NearMode::Map => "map",
    }
}

/// The Where menu entry for a map point: "Australia · 33.9° S, 151.2° E", or
/// "At sea · 40.0° N, 30.0° W".
pub(super) fn point_label(lat: f64, lon: f64) -> String {
    // Named as the map's own line under it names the point.
    let place = crate::recording_place::country_code::country_at(lat, lon)
        .map(|c| c.name)
        .unwrap_or(map_pick::AT_SEA);
    format!("{place} \u{b7} {}", map_pick::format_lat_lon(lat, lon))
}

/// The Group menu's groups, in menu order: those the facets list with recordings (before
/// the facets arrive, the groups every server takes), and the current choice also when
/// it has no recordings. A current group the menu no longer lists (a saved search of
/// plants) comes last, so the menu still shows what the search is filtered by.
pub(super) fn group_menu_keys(counts: &[GroupCount], current: Option<&str>) -> Vec<String> {
    let mut keys: Vec<String> = GROUPS
        .iter()
        .filter(|(key, _)| {
            (counts.is_empty() && !NEWER_GROUPS.contains(key))
                || counts.iter().any(|c| c.grp == *key && c.n > 0)
                || current == Some(*key)
        })
        .map(|(key, _)| key.to_string())
        .collect();
    if let Some(cur) = current {
        if !keys.iter().any(|k| k == cur) {
            keys.push(cur.to_string());
        }
    }
    keys
}

/// The sources the Source filter lists, in [`super::model::SOURCE_ORDER`]: those with
/// recordings under the other filters (`facets`, which leave out the Source filter's
/// own choice), with their counts, and any chosen source with none.
pub(super) fn source_entries(
    counts: &[search::SourceCount],
    chosen: &[String],
) -> Vec<(String, Option<u64>)> {
    let mut list: Vec<(String, Option<u64>)> = counts
        .iter()
        .filter(|c| c.n > 0)
        .map(|c| (c.source.clone(), Some(c.n)))
        .collect();
    for k in chosen {
        if !list.iter().any(|(s, _)| s == k) {
            list.push((k.clone(), None));
        }
    }
    list.sort_by_key(|(k, _)| source_rank(k));
    list
}

/// The Source filter's choice after ticking or unticking `key` in a list of `listed`
/// sources. `chosen` empty means every source, all ticked; a choice of every listed
/// source becomes empty again. The last ticked source stays ticked.
pub(super) fn toggle_source(chosen: &[String], listed: &[String], key: &str) -> Vec<String> {
    let mut ticked: Vec<String> = if chosen.is_empty() {
        listed.to_vec()
    } else {
        chosen.to_vec()
    };
    if ticked.iter().any(|k| k == key) {
        if ticked.len() > 1 {
            ticked.retain(|k| k != key);
        }
    } else {
        ticked.push(key.to_string());
    }
    ticked.sort_by_key(|k| source_rank(k));
    ticked.dedup();
    if listed.iter().all(|k| ticked.contains(k)) {
        Vec::new()
    } else {
        ticked
    }
}

/// The Source filter's button text. `chosen` is the ticked sources (empty for every one),
/// `listed` how many sources the list has, and `synths` whether Synths, which counts as
/// one more source, is ticked too.
pub(super) fn source_text(chosen: &[String], listed: usize, synths: bool) -> String {
    let ticked = if chosen.is_empty() {
        listed
    } else {
        chosen.len()
    };
    match (chosen, synths) {
        ([], _) if synths || listed == 0 => ALL_SOURCES.to_string(),
        ([one], false) => search::source_label(one).to_string(),
        _ => sources_chosen(ticked + usize::from(synths), listed + 1),
    }
}

/// The Source filter: a button like the other menus that opens a list of the sources,
/// each with a tick box and its count, after an "All sources" entry. More than one
/// source can be ticked, so it is not a native menu. Its last entry is Synths, the
/// species' synthesizers (`synth.rs`), which the server is not told about. Shown only by
/// servers that take `sources` (`supports_sources`).
fn source_filter(f: Find) -> impl IntoView {
    let Find {
        sources,
        facets,
        synths_on,
        ..
    } = f;
    let open = RwSignal::new(false);
    let anchor = NodeRef::<leptos::html::Div>::new();
    let entries = Memo::new(move |_| {
        let counts = facets.with(|f| f.as_ref().map(|f| f.sources.clone()).unwrap_or_default());
        sources.with(|chosen| source_entries(&counts, chosen))
    });
    let listed = move || entries.with(|e| e.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>());
    let button_text =
        move || sources.with(|chosen| source_text(chosen, entries.with(Vec::len), synths_on.get()));
    // A press outside the list and its button closes the list. The list is drawn
    // under <body>, outside the dialog. `try_` reads: the listener can run while the
    // filter row is being removed.
    let outside = window_event_listener(leptos::ev::pointerdown, move |ev| {
        if open.try_get_untracked() != Some(true) {
            return;
        }
        let inside = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .and_then(|el| {
                el.closest(".find-source-menu, .find-source-select")
                    .ok()
                    .flatten()
            })
            .is_some();
        if !inside {
            open.try_set(false);
        }
    });
    on_cleanup(move || outside.remove());
    let close_on_escape = move |ev: web_sys::KeyboardEvent| {
        if ev.key() == "Escape" && open.get_untracked() {
            ev.stop_propagation();
            open.set(false);
        }
    };
    let total = move || entries.with(|e| e.iter().filter_map(|(_, n)| *n).sum::<u64>());
    view! {
        // A div, not a label: a label may hold only one control and no div.
        <div class="find-source-field">
            <span id="find-source-label">{SOURCE_LABEL}</span>
            <div node_ref=anchor class="find-source-anchor">
                <button
                    class="xc-select find-source-select"
                    aria-haspopup="true"
                    aria-labelledby="find-source-label"
                    aria-expanded=move || if open.get() { "true" } else { "false" }
                    on:click=move |_| open.update(|o| *o = !*o)
                    on:keydown=close_on_escape
                >
                    <span class="find-source-text">{button_text}</span>
                    <span class="find-source-caret" aria-hidden="true"></span>
                </button>
            </div>
        </div>
        // Above the dialog, which is at z-index 1000.
        <PopupPanel
            is_open=Signal::derive(move || open.get())
            anchor=anchor
            preferred_side=Side::Below
            preferred_align=Align::Start
            class="layer-panel find-source-menu"
            extra_style="z-index: 1100; min-width: 200px;"
        >
            <div role="group" aria-label=SOURCE_LABEL on:keydown=close_on_escape>
                <label class="layer-panel-opt find-source-opt">
                    <input
                        type="checkbox"
                        prop:checked=move || sources.with(Vec::is_empty) && synths_on.get()
                        on:change=move |_| {
                            sources.set(Vec::new());
                            f.set_synths_on(true);
                        }
                    />
                    <span class="find-source-name">{ALL_SOURCES}</span>
                    <span class="find-source-n">{move || with_commas(total())}</span>
                </label>
                {move || entries.get().into_iter().map(|(key, n)| {
                    let k = key.clone();
                    let ticked = move || sources.with(|c| c.is_empty() || c.contains(&k));
                    let toggle = key.clone();
                    view! {
                        <label class="layer-panel-opt find-source-opt">
                            <input
                                type="checkbox"
                                prop:checked=ticked
                                on:change=move |_| {
                                    let next = sources.with_untracked(|c| toggle_source(c, &listed(), &toggle));
                                    sources.set(next);
                                }
                            />
                            <span class="find-source-name">{search::source_label(&key).to_string()}</span>
                            <span class="find-source-n">{n.map(with_commas).unwrap_or_default()}</span>
                        </label>
                    }
                }).collect::<Vec<_>>()}
                // No count: the counts are of recordings.
                <label class="layer-panel-opt find-source-opt">
                    <input
                        type="checkbox"
                        prop:checked=move || synths_on.get()
                        on:change=move |ev| f.set_synths_on(event_target_checked(&ev))
                    />
                    <span class="find-source-name">{SYNTHS}</span>
                </label>
            </div>
        </PopupPanel>
    }
}

pub(super) fn filters(f: Find) -> impl IntoView {
    let Find {
        state,
        group,
        country,
        near_mode,
        near_point,
        point_cc,
        map_point,
        km,
        whole_country,
        min_smp,
        facets,
        where_countries,
        locating,
        map_open,
        supports_sort,
        supports_sources,
        scope_cc,
        saved,
        ..
    } = f;

    let group_menu = move || {
        let counts = facets.get().map(|f| f.groups).unwrap_or_default();
        let current = group.get();
        let options = group_menu_keys(&counts, current.as_deref())
            .into_iter()
            .map(|key| {
                let n = counts.iter().find(|c| c.grp == key).map(|c| c.n);
                let label = group_label(&key);
                let text = match n {
                    Some(n) => format!("{label} ({})", with_commas(n)),
                    None => label.to_string(),
                };
                let is = current.as_deref() == Some(key.as_str());
                view! {
                    <option value=key.clone() selected=is>{text}</option>
                }
            })
            .collect::<Vec<_>>();
        view! {
            <option value="" selected=current.is_none()>{ALL_SPECIES}</option>
            {options}
        }
    };

    // Rates with no recordings under the other filters are left out, as in the Group menu.
    let rate_menu = move || {
        let counts = facets.with(|f| f.as_ref().and_then(|f| f.rates.clone()).unwrap_or_default());
        let current = min_smp.get();
        let options = MIN_RATES
            .iter()
            .filter_map(|r| {
                let n = counts.iter().find(|c| c.min_smp == *r).map(|c| c.n);
                if n == Some(0) && current != Some(*r) {
                    return None;
                }
                let text = match n {
                    Some(n) => format!("{} ({})", rate_label(*r), with_commas(n)),
                    None => rate_label(*r),
                };
                Some(view! {
                    <option value=r.to_string() selected=current == Some(*r)>{text}</option>
                })
            })
            .collect::<Vec<_>>();
        view! {
            <option value="" selected=current.is_none()>{RATE_ANY}</option>
            {options}
        }
    };

    let file_point = Memo::new(move |_| open_file_point(state));
    // The Where menu's value: the point choice, else the country, else "" (Anywhere).
    let where_value = move || match near_mode.get() {
        NearMode::Anywhere => country.get().unwrap_or_default(),
        mode => near_value(mode).to_string(),
    };

    // Anywhere, the point choices, then the countries: favourites first, as copies,
    // then every country. Countries are named by `country_name`, as the map and the
    // rest of the dialog name them, not by the server's names (which differ for a
    // few, such as Cabo Verde). With a point chosen, the countries and counts are
    // those with no point (`where_countries`).
    let where_menu = move || {
        let mode = near_mode.get();
        let current_cc = (mode == NearMode::Anywhere)
            .then(|| country.get())
            .flatten();
        let list = where_countries
            .get()
            .or_else(|| facets.get().map(|f| f.countries))
            .unwrap_or_default();
        let mut list: Vec<_> = list
            .into_iter()
            .map(|c| (search::country_name(&c.cc), c))
            .collect();
        list.sort_erased_by(|a, b| a.0.cmp(&b.0));
        let option = |cc: &str, name: &str, n: Option<u64>| {
            let text = match n {
                Some(n) => format!("{name} ({})", with_commas(n)),
                None => name.to_string(),
            };
            let is = current_cc.as_deref() == Some(cc);
            view! { <option value=cc.to_string() selected=is>{text}</option> }
        };
        let mut options: Vec<_> = list
            .iter()
            .map(|(name, c)| option(&c.cc, name, Some(c.n)))
            .collect();
        // A country with no recordings under the other filters (a saved search, or
        // the dialog opened again) is still shown as the choice.
        if let Some(cur) = current_cc.clone() {
            if !list.iter().any(|(_, c)| c.cc == cur) {
                let name = search::country_name(&cur);
                options.insert(
                    0,
                    view! { <option value=cur.clone() selected=true>{name}</option> },
                );
            }
        }
        // Starred countries are listed also with no recordings under the other
        // filters; the full list follows unchanged.
        let mut favs: Vec<(String, String)> = saved.with(|s| {
            s.countries
                .iter()
                .map(|cc| (search::country_name(cc), cc.clone()))
                .collect()
        });
        favs.sort_erased_by(|a, b| a.0.cmp(&b.0));
        let fav_options: Vec<_> = favs
            .iter()
            .map(|(name, cc)| {
                let n = list.iter().find(|(_, c)| &c.cc == cc).map(|(_, c)| c.n);
                option(cc, name, n)
            })
            .collect();
        let favourites = (!fav_options.is_empty()).then(|| {
            view! { <optgroup label=COUNTRY_GROUP_FAVOURITES>{fav_options}</optgroup> }
        });
        let file_entry = match file_point.get() {
            Ok(_) => view! {
                <option value="file" selected=mode == NearMode::File>{NEAR_FILE}</option>
            }
            .into_any(),
            Err(why) => view! { <option value="file" disabled=true>{why}</option> }.into_any(),
        };
        let map_entry = map_point.get().map(|(lat, lon)| {
            view! {
                <option value="map" selected=mode == NearMode::Map>{point_label(lat, lon)}</option>
            }
        });
        // The map point's country follows the point, so one press changes the search
        // from round the point to the whole country. Not marked selected: the same
        // country in the list below is.
        let map_country = map_point.get().and_then(|(lat, lon)| {
            let (cc, _) = crate::recording_place::country_code::country_code_at(lat, lon)?;
            let n = list.iter().find(|(_, c)| c.cc == cc).map(|(_, c)| c.n);
            let name = search::country_name(cc);
            let text = match n {
                Some(n) => format!("{name} ({})", with_commas(n)),
                None => name.to_string(),
            };
            Some(view! { <option value=cc.to_string() class="find-where-point-country">{text}</option> })
        });
        view! {
            <option value="" selected=mode == NearMode::Anywhere && current_cc.is_none()>
                {NEAR_ANYWHERE}
            </option>
            <hr />
            <option value="me" selected=mode == NearMode::Me>{NEAR_ME}</option>
            {file_entry}
            {map_entry}
            {map_country}
            <option value="choose">{NEAR_MAP_CHOOSE}</option>
            {favourites}
            <optgroup label=ALL_COUNTRIES>{options}</optgroup>
        }
    };

    let where_el = NodeRef::<leptos::html::Select>::new();
    // The Where menu shows the current choice again (after "Choose on a map…", which
    // is not a choice, or a cancelled map).
    let reset_where_menu = move || {
        if let (Some(Some(el)), Some(mode), Some(cc)) = (
            where_el.try_get_untracked(),
            near_mode.try_get_untracked(),
            country.try_get_untracked(),
        ) {
            el.set_value(&match mode {
                NearMode::Anywhere => cc.unwrap_or_default(),
                mode => near_value(mode).to_string(),
            });
        }
    };
    // After the next frame, so a map entry added by the pick is in the menu.
    let close_map = move |picked: Option<(f64, f64)>| {
        match picked {
            Some(p) => f.use_map_point(p),
            None => map_open.set(false),
        }
        request_animation_frame(reset_where_menu);
    };
    // The "within" menu's country entry: the point's country, or "Whole country"
    // (disabled) at sea, where the place has no code, or while locating.
    let scope_name = Memo::new(move |_| point_cc.get().map(search::country_name));

    view! {
        <div class="find-filters">
            // The menus wrap among themselves; Save search stays at the right of their
            // first line (style.css).
            <div class="find-filter-menus">
            <label>
                "Group "
                // `prop:value` as well as `selected` on the options: a menu the user has
                // changed ignores `selected`, so a saved search applied later would
                // not show.
                <select class="xc-select find-group-select" prop:value=move || group.get().unwrap_or_default() on:change=move |ev| {
                    let v = event_target_value(&ev);
                    group.set((!v.is_empty()).then_some(v));
                }>{group_menu}</select>
            </label>
            {move || (supports_sort.get() || min_smp.get().is_some()).then(|| view! {
                <label>
                    {RATE_LABEL}" "
                    <select class="xc-select find-rate-select" prop:value=move || min_smp.get().map(|r| r.to_string()).unwrap_or_default() on:change=move |ev| {
                        min_smp.set(event_target_value(&ev).parse::<u32>().ok());
                    }>{rate_menu}</select>
                </label>
            })}
            {move || supports_sources.get().then(|| source_filter(f))}
            // Last in the row, since the star and "within" after it come and go. Where
            // and what follows it wrap to a new line together.
            <span class="find-where-group">
            <label>
                {WHERE_LABEL}" "
                <select class="xc-select find-where-select" node_ref=where_el prop:value=where_value on:change=move |ev| {
                    let v = event_target_value(&ev);
                    let mode = match v.as_str() {
                        "me" => NearMode::Me,
                        "file" => NearMode::File,
                        "map" => NearMode::Map,
                        "choose" => {
                            map_open.set(true);
                            return;
                        }
                        "" => {
                            f.set_country(None);
                            return;
                        }
                        _ => {
                            f.set_country(Some(v));
                            return;
                        }
                    };
                    let _ = f.set_near_mode(mode);
                }>{where_menu}</select>
            </label>
            {move || country.with(Option::is_some).then(|| super::saved_view::country_star(f))}
            {move || map_open.get().then(|| {
                let initial = near_point.get_untracked().or(map_point.get_untracked());
                let radius = (scope_cc.get_untracked().is_none()).then(|| km.get_untracked());
                view! {
                    <MapPick
                        initial=initial
                        km=radius
                        on_pick=move |p| close_map(Some(p))
                        on_cancel=move |_| close_map(None)
                    />
                }
            })}
            {move || (near_mode.get() != NearMode::Anywhere).then(|| view! {
                <label>
                    "within "
                    <select
                        class="xc-select find-within-select"
                        prop:value=move || if scope_cc.get().is_some() { "country".to_string() } else { km.get().to_string() }
                        on:change=move |ev| {
                        let v = event_target_value(&ev);
                        if v == "country" {
                            whole_country.set(true);
                        } else if let Ok(v) = v.parse::<u32>() {
                            whole_country.set(false);
                            km.set(v);
                        }
                    }>
                        {RADII_KM.iter().map(|r| view! {
                            <option value=r.to_string() selected=move || scope_cc.get().is_none() && km.get() == *r>{format!("{r} km")}</option>
                        }).collect::<Vec<_>>()}
                        <option
                            value="country"
                            disabled=move || scope_name.get().is_none()
                            selected=move || scope_cc.get().is_some()
                        >
                            {move || scope_name.get().unwrap_or_else(|| {
                                let known = f.near_point.get().is_some();
                                if known { WHOLE_COUNTRY_NONE } else { WHOLE_COUNTRY }.to_string()
                            })}
                        </option>
                    </select>
                </label>
            })}
            {move || locating.get().then(|| view! { <span class="find-locating">{LOCATING}</span> })}
            </span>
            </div>
            {super::saved_view::save_button(f)}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(grp: &str, n: u64) -> GroupCount {
        GroupCount {
            grp: grp.into(),
            n,
            species: 0,
        }
    }

    #[test]
    fn group_menu_lists_retired_groups_only_when_chosen() {
        // Before the facets arrive: the groups every server takes.
        let keys = group_menu_keys(&[], None);
        assert!(keys.contains(&"bats".to_string()));
        assert!(!keys.contains(&"marine mammals".to_string()));
        assert!(!keys.iter().any(|k| k == "plants" || k == "fungi"));

        // A saved search of plants: the menu shows Plants, last.
        let counts = [count("bats", 10), count("birds", 0)];
        let keys = group_menu_keys(&counts, Some("plants"));
        assert_eq!(keys, ["bats", "plants"]);
        assert_eq!(group_label("plants"), "Plants");
        assert_eq!(group_label("fungi"), "Fungi");

        // A listed group with no recordings keeps its place in the menu.
        let keys = group_menu_keys(&counts, Some("birds"));
        assert_eq!(keys, ["bats", "birds"]);
    }

    #[test]
    fn synths_count_as_a_source() {
        let xc = ["xc".to_string()];
        let two = ["xc".to_string(), "inat".to_string()];
        assert_eq!(source_text(&[], 5, true), "All sources");
        assert_eq!(source_text(&[], 5, false), "5 of 6 sources");
        // No recording matches the other filters, so Synths is the only entry.
        assert_eq!(source_text(&[], 0, false), "All sources");
        assert_eq!(source_text(&two, 5, true), "3 of 6 sources");
        assert_eq!(source_text(&two, 5, false), "2 of 6 sources");
        assert_eq!(source_text(&xc, 5, true), "2 of 6 sources");
        assert_eq!(source_text(&xc, 5, false), "Xeno-canto");
    }

    #[test]
    fn source_choices() {
        let listed: Vec<String> = ["xc", "inat", "obsorg"].map(String::from).to_vec();
        // From every source, unticking one keeps the others.
        assert_eq!(toggle_source(&[], &listed, "inat"), ["xc", "obsorg"]);
        // Ticking it again is every source, sent as none.
        let two: Vec<String> = ["xc", "obsorg"].map(String::from).to_vec();
        assert!(toggle_source(&two, &listed, "inat").is_empty());
        // The last ticked source stays ticked.
        let one = vec!["obsorg".to_string()];
        assert_eq!(toggle_source(&one, &listed, "obsorg"), ["obsorg"]);
        assert_eq!(toggle_source(&one, &listed, "xc"), ["xc", "obsorg"]);

        // Listed in the server's order, with a chosen source that has no recordings.
        let counts = [
            search::SourceCount {
                source: "obsorg".into(),
                n: 5,
            },
            search::SourceCount {
                source: "xc".into(),
                n: 9,
            },
            search::SourceCount {
                source: "gbif".into(),
                n: 0,
            },
        ];
        let entries = source_entries(&counts, &["rbins".to_string()]);
        assert_eq!(
            entries,
            [
                ("xc".to_string(), Some(9)),
                ("obsorg".to_string(), Some(5)),
                ("rbins".to_string(), None)
            ]
        );
    }
}
