//! The filter row under the search box: Group, Country, Sample rate, Near and its radius.

use oversample_core::erased_sort::SortErased;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::search_client::{self as search, GROUPS, MIN_RATES, RADII_KM};

use super::model::{open_file_point, Find, NearMode};
use super::text::*;

impl Find {
    pub fn set_near_mode(self, mode: NearMode) {
        let Find {
            state,
            error,
            near_mode,
            near_point,
            locating,
            ..
        } = self;
        error.set(None);
        near_mode.set(mode);
        match mode {
            NearMode::Anywhere => near_point.set(None),
            NearMode::File => match open_file_point(state) {
                Ok((lat, lon)) => near_point.set(Some(search::round_point(lat, lon))),
                Err(_) => {
                    near_mode.set(NearMode::Anywhere);
                    near_point.set(None);
                }
            },
            NearMode::Me => {
                near_point.set(None);
                locating.set(true);
                spawn_local(async move {
                    let result = crate::device_location::ask(state).await;
                    locating.try_set(false);
                    match result {
                        Ok((lat, lon)) => {
                            near_point.try_set(Some(search::round_point(lat, lon)));
                        }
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
    }
}

pub(super) fn filters(f: Find) -> impl IntoView {
    let Find {
        state,
        group,
        country,
        near_mode,
        km,
        min_smp,
        facets,
        locating,
        supports_sort,
        ..
    } = f;

    let group_menu = move || {
        let counts = facets.get().map(|f| f.groups).unwrap_or_default();
        let current = group.get();
        let options = GROUPS
            .iter()
            .filter(|(key, _)| {
                counts.is_empty()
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

    let country_menu = move || {
        let mut list = facets.get().map(|f| f.countries).unwrap_or_default();
        list.sort_erased_by(|a, b| a.name.cmp(&b.name));
        let current = country.get();
        let mut options: Vec<_> = list
            .iter()
            .map(|c| {
                let text = format!("{} ({})", c.name, with_commas(c.n));
                let is = current.as_deref() == Some(c.cc.as_str());
                view! { <option value=c.cc.clone() selected=is>{text}</option> }
            })
            .collect();
        if let Some(cur) = current.clone() {
            if !list.iter().any(|c| c.cc == cur) {
                let name = crate::search_client::country_name(&cur);
                options.insert(
                    0,
                    view! { <option value=cur.clone() selected=true>{name}</option> },
                );
            }
        }
        view! {
            <option value="" selected=current.is_none()>{ALL_COUNTRIES}</option>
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

    view! {
        <div class="find-filters">
            <label>
                "Group "
                <select class="xc-select" on:change=move |ev| {
                    let v = event_target_value(&ev);
                    group.set((!v.is_empty()).then_some(v));
                }>{group_menu}</select>
            </label>
            <label>
                "Country "
                <select class="xc-select" on:change=move |ev| {
                    let v = event_target_value(&ev);
                    country.set((!v.is_empty()).then_some(v));
                }>{country_menu}</select>
            </label>
            // Before Near, whose radius menu comes and goes beside it.
            {move || (supports_sort.get() || min_smp.get().is_some()).then(|| view! {
                <label>
                    {RATE_LABEL}" "
                    <select class="xc-select find-rate-select" on:change=move |ev| {
                        min_smp.set(event_target_value(&ev).parse::<u32>().ok());
                    }>{rate_menu}</select>
                </label>
            })}
            <label>
                "Near "
                <select class="xc-select" on:change=move |ev| {
                    let mode = match event_target_value(&ev).as_str() {
                        "me" => NearMode::Me,
                        "file" => NearMode::File,
                        _ => NearMode::Anywhere,
                    };
                    f.set_near_mode(mode);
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
                </select>
            </label>
            {move || (near_mode.get() != NearMode::Anywhere).then(|| view! {
                <label>
                    "within "
                    <select class="xc-select" on:change=move |ev| {
                        if let Ok(v) = event_target_value(&ev).parse::<u32>() {
                            km.set(v);
                        }
                    }>
                        {RADII_KM.iter().map(|r| view! {
                            <option value=r.to_string() selected=move || km.get() == *r>{format!("{r} km")}</option>
                        }).collect::<Vec<_>>()}
                    </select>
                </label>
            })}
            {move || locating.get().then(|| view! { <span class="find-locating">{LOCATING}</span> })}
        </div>
    }
}
