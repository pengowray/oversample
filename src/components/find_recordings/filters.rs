//! The filter row under the search box: Group, Country, Sample rate, Near and its radius.

use oversample_core::erased_sort::SortErased;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::map_pick::{self, MapPick};
use crate::search_client::{self as search, GROUPS, MIN_RATES, NEWER_GROUPS, RADII_KM};

use super::model::{open_file_point, Find, NearMode};
use super::text::*;

impl Find {
    /// Sets the Near filter. For "Current recording", Err gives why the open recording
    /// has no point; Near is then Anywhere.
    pub fn set_near_mode(self, mode: NearMode) -> Result<(), &'static str> {
        let Find {
            state,
            error,
            near_mode,
            map_point,
            locating,
            ..
        } = self;
        error.set(None);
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
                    // Another Near choice made while locating stands.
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

    /// A point chosen on the map, already rounded.
    pub fn use_map_point(self, p: (f64, f64)) {
        self.map_open.set(false);
        self.map_point.set(Some(p));
        let _ = self.set_near_mode(NearMode::Map);
    }
}

/// The Near menu's value for a mode.
fn near_value(mode: NearMode) -> &'static str {
    match mode {
        NearMode::Anywhere => "",
        NearMode::Me => "me",
        NearMode::File => "file",
        NearMode::Map => "map",
    }
}

/// The Near menu entry for a map point: "Australia · 33.9° S, 151.2° E", or
/// "At sea · 40.0° N, 30.0° W".
pub(super) fn point_label(lat: f64, lon: f64) -> String {
    // Named as the map's own line under it names the point.
    let place = crate::recording_place::country_code::country_at(lat, lon)
        .map(|c| c.name)
        .unwrap_or(map_pick::AT_SEA);
    format!("{place} \u{b7} {}", map_pick::format_lat_lon(lat, lon))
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
        locating,
        map_open,
        supports_sort,
        scope_cc,
        saved,
        filter,
        ..
    } = f;

    let group_menu = move || {
        let counts = facets.get().map(|f| f.groups).unwrap_or_default();
        let current = group.get();
        let options = GROUPS
            .iter()
            .filter(|(key, _)| {
                (counts.is_empty() && !NEWER_GROUPS.contains(key))
                    || counts.iter().any(|c| c.grp == *key && c.n > 0)
                    || current.as_deref() == Some(*key)
            })
            .map(|(key, label)| {
                let n = counts.iter().find(|c| c.grp == *key).map(|c| c.n);
                let text = match n {
                    Some(n) => format!("{label} ({})", with_commas(n)),
                    None => label.to_string(),
                };
                view! {
                    <option value=*key selected=current.as_deref() == Some(*key)>{text}</option>
                }
            })
            .collect::<Vec<_>>();
        view! {
            <option value="" selected=current.is_none()>{ALL_SPECIES}</option>
            {options}
        }
    };

    // Named by `country_name`, as the map and the rest of the dialog name them, not by
    // the server's names (which differ for a few, such as Cabo Verde).
    let country_menu = move || {
        let list = facets.get().map(|f| f.countries).unwrap_or_default();
        let mut list: Vec<_> = list
            .into_iter()
            .map(|c| (search::country_name(&c.cc), c))
            .collect();
        list.sort_erased_by(|a, b| a.0.cmp(&b.0));
        let current = scope_cc.get().map(str::to_string).or_else(|| country.get());
        let option = |cc: &str, name: &str, n: Option<u64>| {
            let text = match n {
                Some(n) => format!("{name} ({})", with_commas(n)),
                None => name.to_string(),
            };
            let is = current.as_deref() == Some(cc);
            view! { <option value=cc.to_string() selected=is>{text}</option> }
        };
        let mut options: Vec<_> = list
            .iter()
            .map(|(name, c)| option(&c.cc, name, Some(c.n)))
            .collect();
        // Starred countries come first in a group of their own, also with no
        // recordings under the other filters; the full list follows unchanged.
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
        if let Some(cur) = current.clone() {
            if !list.iter().any(|(_, c)| c.cc == cur) {
                let name = crate::search_client::country_name(&cur);
                options.insert(
                    0,
                    view! { <option value=cur.clone() selected=true>{name}</option> },
                );
            }
        }
        let all = view! { <option value="" selected=current.is_none()>{ALL_COUNTRIES}</option> };
        if fav_options.is_empty() {
            view! { {all} {options} }.into_any()
        } else {
            view! {
                {all}
                <optgroup label=COUNTRY_GROUP_FAVOURITES>{fav_options}</optgroup>
                <optgroup label=COUNTRY_GROUP_ALL>{options}</optgroup>
            }
            .into_any()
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
    let near_el = NodeRef::<leptos::html::Select>::new();
    // The Near menu shows the mode again (after "Choose a location…", which is not a
    // mode, or a cancelled map).
    let reset_near_menu = move || {
        if let (Some(Some(el)), Some(mode)) =
            (near_el.try_get_untracked(), near_mode.try_get_untracked())
        {
            el.set_value(near_value(mode));
        }
    };
    // After the next frame, so a map entry added by the pick is in the menu.
    let close_map = move |picked: Option<(f64, f64)>| {
        match picked {
            Some(p) => f.use_map_point(p),
            None => map_open.set(false),
        }
        request_animation_frame(reset_near_menu);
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
                <select class="xc-select" prop:value=move || group.get().unwrap_or_default() on:change=move |ev| {
                    let v = event_target_value(&ev);
                    group.set((!v.is_empty()).then_some(v));
                }>{group_menu}</select>
            </label>
            // The star stays beside the menu when the row wraps.
            <span class="find-country-group">
            // The tooltip is on the label: a disabled menu gets no pointer events in
            // some browsers. Touch screens show no tooltip.
            <label title=move || scope_cc.get().map(|_| COUNTRY_SET_BY_NEAR)>
                "Country "
                <select
                    class="xc-select"
                    prop:value=move || filter.with(|fl| fl.country.clone().unwrap_or_default())
                    disabled=move || scope_cc.get().is_some()
                    on:change=move |ev| {
                        let v = event_target_value(&ev);
                        country.set((!v.is_empty()).then_some(v));
                    }
                >{country_menu}</select>
            </label>
            {super::saved_view::country_star(f)}
            </span>
            // Before Near, whose radius menu comes and goes beside it.
            {move || (supports_sort.get() || min_smp.get().is_some()).then(|| view! {
                <label>
                    {RATE_LABEL}" "
                    <select class="xc-select find-rate-select" prop:value=move || min_smp.get().map(|r| r.to_string()).unwrap_or_default() on:change=move |ev| {
                        min_smp.set(event_target_value(&ev).parse::<u32>().ok());
                    }>{rate_menu}</select>
                </label>
            })}
            // Near and its distance wrap to a new line together.
            <span class="find-near-group">
            <label>
                "Near "
                <select class="xc-select find-near-select" node_ref=near_el prop:value=move || near_value(near_mode.get()) on:change=move |ev| {
                    let mode = match event_target_value(&ev).as_str() {
                        "me" => NearMode::Me,
                        "file" => NearMode::File,
                        "map" => NearMode::Map,
                        "choose" => {
                            map_open.set(true);
                            return;
                        }
                        _ => NearMode::Anywhere,
                    };
                    let _ = f.set_near_mode(mode);
                }>
                    <option value="" selected=move || near_mode.get() == NearMode::Anywhere>{NEAR_ANYWHERE}</option>
                    <option value="me" selected=move || near_mode.get() == NearMode::Me>{NEAR_ME}</option>
                    <option
                        value="file"
                        disabled=move || file_point.get().is_err()
                        selected=move || near_mode.get() == NearMode::File
                    >
                        {move || match file_point.get() {
                            Ok(_) => NEAR_FILE,
                            Err(why) => why,
                        }}
                    </option>
                    {move || map_point.get().map(|(lat, lon)| view! {
                        <option value="map" selected=move || near_mode.get() == NearMode::Map>
                            {point_label(lat, lon)}
                        </option>
                    })}
                    <option value="choose">{NEAR_MAP_CHOOSE}</option>
                </select>
            </label>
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
                        class="xc-select"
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
                            {move || scope_name.get().unwrap_or_else(|| WHOLE_COUNTRY.to_string())}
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
