//! The left pane: Random species' pick, the link row, the fixed rows, and the species list.

use leptos::prelude::*;

use crate::search_client::{AdminList, SpeciesHit, SpeciesSort};

use super::list_end;
use super::model::{detect_link, Availability, Find, Link, ListState, Selected};
use super::saved_view;
use super::text::*;

/// A species row's two lines: the common name, then the scientific name and group.
/// A species with no common name leads with its scientific name, with its kind and
/// group under it ("cycad · Plants"). Sorted by scientific name (`by_name`), every
/// row leads with the scientific name, so the order can be read.
pub(super) fn species_lines(hit: &SpeciesHit, by_name: bool) -> (AnyView, AnyView) {
    let sci = hit.scientific();
    let grp = group_label(&hit.grp).to_string();
    match (hit.common_name().map(str::to_string), by_name) {
        (Some(name), false) => (
            view! { {name} }.into_any(),
            view! { <i>{sci}</i>" \u{00B7} "{grp} }.into_any(),
        ),
        (Some(name), true) => (
            view! { <i>{sci}</i> }.into_any(),
            format!("{name} \u{00B7} {grp}").into_any(),
        ),
        (None, _) => (
            view! { <i>{sci}</i> }.into_any(),
            kind_and_group(hit.kind.as_deref(), &hit.grp).into_any(),
        ),
    }
}

pub(super) fn species_pane(f: Find) -> impl IntoView {
    let Find {
        query,
        km,
        selected,
        show_detail,
        availability,
        status,
        retry,
        species,
        species_approx,
        facets,
        loading,
        filter,
        supports_sort,
        species_sort,
        species_sort_sent,
        ..
    } = f;

    // Name matches with no recordings come last; a subheading marks where they start.
    let first_zero = Memo::new(move |_| {
        species
            .items
            .with(|l| l.iter().find(|h| h.n == 0).map(|h| h.key.clone()))
    });

    let species_row = move |hit: SpeciesHit| {
        let key = hit.key.clone();
        let key_sel = key.clone();
        let n = hit.n;
        let approx = species_approx.get_untracked() && filter.with_untracked(|f| f.near.is_some());
        let count = if n == 0 {
            view! { <span class="find-sp-count find-zero">"0"</span> }.into_any()
        } else if approx {
            view! { <span class="find-sp-count" title=fill(APPROX_TIP, &[("km", &km.get_untracked().to_string())])>{format!("~{}", with_commas(n))}</span> }.into_any()
        } else {
            view! { <span class="find-sp-count">{with_commas(n)}</span> }.into_any()
        };
        let (first, second) =
            species_lines(&hit, species_sort_sent.get_untracked() == SpeciesSort::Name);
        let for_click = hit.clone();
        view! {
            {move || (first_zero.get().as_deref() == Some(key.as_str())).then(|| view! {
                <div class="find-list-subhead">{NO_RECORDINGS_HEADING}</div>
            })}
            <button
                class="find-species-row"
                class:selected=move || selected.with(|s| matches!(s, Selected::Species(h) if h.key == key_sel))
                class:find-no-recordings=n == 0
                on:click=move |_| f.select(Selected::Species(for_click.clone()))
            >
                <span class="find-sp-name">{first}</span>
                {count}
                <span class="find-sp-sci">{second}</span>
            </button>
        }
    };

    // Random species' pick, over everything else in the list. It is drawn again when the
    // order changes, since that decides which name leads.
    let random_pick = move || {
        species_sort_sent.track();
        f.random_sp.get().map(|pick| {
            view! {
                <div class="find-random-species" role="group" aria-label=RANDOM_PICK>
                    <p class="find-random-head">{RANDOM_PICK}</p>
                    {species_row(pick.hit)}
                </div>
            }
        })
    };

    // A column heading that sorts the species list.
    let species_sort_button = move |label: &'static str, sort: SpeciesSort| {
        move || {
            if !supports_sort.get() {
                return view! { <span>{label}</span> }.into_any();
            }
            let active = species_sort_sent.get() == sort;
            let (arrow, tip) = match sort {
                SpeciesSort::Name => ("\u{25B2}", "Sort: by scientific name"),
                SpeciesSort::Count => ("\u{25BC}", "Sort: most recordings first"),
            };
            view! {
                <button class="find-sort" class:active=active title=tip on:click=move |_| species_sort.set(sort)>
                    {label}
                    {active.then(|| view! { <span class="find-sort-arrow">{arrow}</span> })}
                </button>
            }
            .into_any()
        }
    };

    let link_row = move || {
        detect_link(&query.get()).map(|l| {
            // An observation's row selects its list in the right pane, as a species
            // row does, with its count once the list has come.
            if let Link::Observation(obs) = l {
                let is_sel = move || selected.with(|s| *s == Selected::Observation(obs));
                let count = move || {
                    (is_sel() && f.recs_loaded.get()).then(|| with_commas(f.recs.total.get()))
                };
                return view! {
                    <button
                        class="find-species-row find-obs-row"
                        class:selected=is_sel
                        on:click=move |_| f.select(Selected::Observation(obs))
                    >
                        <span class="find-sp-name">{obs.name()}</span>
                        <span class="find-sp-count">{count}</span>
                    </button>
                }
                .into_any();
            }
            let text = match &l {
                Link::Xc(n) => format!("Load XC{n}"),
                Link::Wikimedia(_) => "Load from Wikimedia".to_string(),
                Link::WikiPage(_) => LOAD_WIKI_PAGE.to_string(),
                Link::A2o(crate::a2o::A2oLink::Event { .. }) => "Load A2O event".to_string(),
                Link::A2o(crate::a2o::A2oLink::Clip { .. }) => "Load A2O clip".to_string(),
                Link::Observation(_) => unreachable!("listed above"),
            };
            view! {
                <button class="find-link-row" on:click=move |_| f.load_link(l.clone())>
                    {move || if loading.get().as_deref() == Some("link") { "Loading\u{2026}".to_string() } else { text.clone() }}
                </button>
            }
            .into_any()
        })
    };

    // With the search box empty: Saved searches, Soundscapes, All recordings, the admin
    // lists (site admins only: Hidden recordings, Likely talking, Silent or faint), then
    // Favourite species. All need the search server, so the unavailable notice takes
    // their place.
    let fixed_rows = move || {
        (query.with(|q| q.trim().is_empty()) && availability.get() != Availability::Unavailable)
            .then(|| {
                let all_n = facets
                    .with(|f| {
                        f.as_ref()
                            .map(|f| f.sources.iter().map(|s| s.n).sum::<u64>())
                    })
                    .filter(|n| *n > 0);
                view! {
                    {saved_view::saved_searches(f)}
                    <button
                        class="find-species-row find-fixed-row"
                        class:selected=move || selected.with(|s| *s == Selected::Soundscapes)
                        on:click=move |_| f.select(Selected::Soundscapes)
                    >
                        <span class="find-sp-name">{SOUNDSCAPES}</span>
                    </button>
                    <button
                        class="find-species-row find-fixed-row"
                        class:selected=move || selected.with(|s| *s == Selected::All)
                        on:click=move |_| f.select(Selected::All)
                    >
                        <span class="find-sp-name">{ALL_RECORDINGS}</span>
                        <span class="find-sp-count">{all_n.map(with_commas)}</span>
                    </button>
                    // Site admins only.
                    {AdminList::ALL.map(|list| admin_row(f, list))}
                    {saved_view::favourite_species(f)}
                }
            })
    };

    let unavailable_notice = move || {
        (availability.get() == Availability::Unavailable).then(|| view! {
            <div class="find-notice">
                <p>{UNAVAILABLE}</p>
                <div class="find-notice-actions">
                    <button class="xc-btn" on:click=move |_| {
                        availability.set(Availability::Unknown);
                        show_detail.set(false);
                        retry.update(|r| *r += 1);
                    }>{TRY_AGAIN}</button>
                    <button class="xc-btn" on:click=move |_| f.open_xc_browser()>{XC_BROWSER}</button>
                    <button class="xc-btn" on:click=move |_| f.open_wiki_browser()>{COMMONS_BROWSER}</button>
                </div>
            </div>
        })
    };

    let species_end = move || {
        list_end(
            species.end_text("species", "species", true),
            species.loading_more,
            species.more_error,
            Box::new(move || {
                species.more_error.set(None);
                f.more_species();
            }),
        )
    };

    let species_empty = move || {
        let q = query.get();
        (species.items.with(Vec::is_empty)
            && !species.loading.get()
            && !q.trim().is_empty()
            && detect_link(&q).is_none()
            && availability.get() != Availability::Unavailable)
            .then(|| {
                view! {
                    <p class="find-empty">{fill(NO_SPECIES_MATCH, &[("query", q.trim())])}</p>
                }
            })
    };

    view! {
        {random_pick}
        {move || sources_in(&status.get(), &["indexing"]).map(|names| view! {
            <p class="find-notice find-notice-small">{fill(INDEXING, &[("sources", &join_list(&names, "and"))])}</p>
        })}
        {link_row}
        {fixed_rows}
        {unavailable_notice}
        {move || species.items.with(|l| !l.is_empty()).then(|| view! {
            <div class="find-list-head">
                {species_sort_button(LIST_HEAD_SPECIES, SpeciesSort::Name)}
                {species_sort_button(LIST_HEAD_COUNT, SpeciesSort::Count)}
            </div>
        })}
        <For
            each=move || {
                let e = species.epoch.get();
                species.items.get().into_iter().map(move |h| (e, h)).collect::<Vec<_>>()
            }
            key=|(e, h)| (*e, h.key.clone())
            children=move |(_, hit)| species_row(hit)
        />
        {species_empty}
        {species_end}
        {move || species.loading.get().then(|| view! { <p class="xc-loading">"Searching\u{2026}"</p> })}
    }
}

/// An admin list's row, with its count. It shows once the server has answered, so a
/// server without the list (an older one) shows no row; and while the list is
/// selected, which asks for it again.
fn admin_row(f: Find, list: AdminList) -> impl IntoView {
    let state = f.lists.get(list);
    let selected = f.selected;
    let is_selected = move || selected.with(|s| s.admin_list() == Some(list));
    // A memo, so a new count redraws the count only, not the row.
    let shown = Memo::new(move |_| {
        f.admin_tools.get()
            && state.with(|s| match s {
                ListState::Loaded { .. } | ListState::Failed(_) => true,
                ListState::Loading => is_selected(),
                ListState::Missing => false,
            })
    });
    move || {
        shown.get().then(|| {
            view! {
                <button
                    class="find-species-row find-fixed-row"
                    class:selected=is_selected
                    on:click=move |_| f.select(Selected::Admin(list))
                >
                    <span class="find-sp-name">{list_title(list)}</span>
                    <span class="find-sp-count">{move || state.with(ListState::row_count)}</span>
                </button>
            }
        })
    }
}
