//! The right pane: the selected entry's heading and its recordings table.

use leptos::prelude::*;

use crate::components::file_sidebar::{find_open_demo, DemoEntry};
use crate::search_client::{self as search, RecSort, RecordingItem};
use crate::source_site::SourceSite;

use super::list_end;
use super::model::{Find, NearMode, Selected};
use super::text::*;

pub(super) fn detail_pane(find: Find) -> impl IntoView {
    let Find {
        state,
        km,
        near_mode,
        rec_sort,
        selected,
        show_detail,
        status,
        recs,
        recs_exact,
        recs_truncated,
        no_rate,
        demos,
        demos_error,
        loading,
        filter,
        supports_sort,
        rec_sort_sent,
        ..
    } = find;
    let near_on = move || find.near_on();

    // "All recordings" lists rows, or is loading them; false while it shows
    // "No recordings match the filters above".
    let all_has_rows = Memo::new(move |_| recs.total.get() > 0 || recs.loading.get());
    let filtered_empty = move || {
        view! {
            <p class="find-empty">
                {NO_RECORDINGS_FILTERS}" "
                <button class="xc-btn xc-btn-small" on:click=move |_| find.clear_filters()>{CLEAR_FILTERS}</button>
            </p>
        }
    };

    // A column heading that sorts the recordings: the first click gives `first`, a click
    // on the sorted heading gives `second` (the other direction).
    let rec_sort_button = move |label: &'static str, first: RecSort, second: RecSort| {
        move || {
            if !supports_sort.get() {
                return view! { <span>{label}</span> }.into_any();
            }
            let current = rec_sort_sent.get().resolved(near_on());
            let active = current == first || current == second;
            let next = if active && current == first {
                second
            } else {
                first
            };
            view! {
                <button class="find-sort" class:active=active title=sort_tip(next) on:click=move |_| rec_sort.set(next)>
                    {label}
                    {active.then(|| view! { <span class="find-sort-arrow">{sort_arrow(current)}</span> })}
                </button>
            }
            .into_any()
        }
    };

    let rec_head = move |show_species: bool| {
        view! {
            <div class="find-rec-head" class:with-species=show_species class:sortable=move || supports_sort.get()>
                <span class="find-sort-label">{SORT_BY}</span>
                {show_species.then(|| view! { <span class="find-head-plain">"Species"</span> })}
                <span class="find-head-place">
                    {move || if near_on() {
                        view! {
                            {rec_sort_button("Distance", RecSort::Nearest, RecSort::Nearest)}
                            <span class="find-head-plain">", place"</span>
                        }
                        .into_any()
                    } else {
                        view! { <span class="find-head-plain">"Place"</span> }.into_any()
                    }}
                </span>
                <span>{rec_sort_button("Date", RecSort::Newest, RecSort::Oldest)}</span>
                <span class="find-rec-num">{rec_sort_button("Length", RecSort::Longest, RecSort::Shortest)}</span>
                <span class="find-rec-num">{rec_sort_button("Sample rate", RecSort::RateHigh, RecSort::RateLow)}</span>
                <span>{rec_sort_button("Quality", RecSort::Best, RecSort::Best)}</span>
                <span class="find-head-plain">"Source"</span>
                <span class="find-head-plain"></span>
            </div>
        }
    };

    let rec_row = move |item: RecordingItem, show_species: bool| {
        let id = item.id.clone();
        let id_for_btn = id.clone();
        let for_click = item.clone();
        let place = {
            let mut parts = Vec::new();
            if !item.country.is_empty() {
                parts.push(item.country.clone());
            }
            if !item.place.is_empty() {
                parts.push(item.place.clone());
            }
            parts.join(", ")
        };
        let place_title = place.clone();
        let dist = item.km.map(|k| {
            if k < 10.0 {
                format!("{k:.1} km")
            } else {
                format!("{} km", k.round() as i64)
            }
        });
        // Xeno-canto gives whole seconds, so 0 is a recording under a second.
        let length = item
            .len_s
            .map(|s| {
                if s < 1.0 {
                    "<1s".to_string()
                } else {
                    crate::format_time::format_duration(s, 0)
                }
            })
            .unwrap_or_default();
        let rate = item
            .smp
            .map(|r| format!("{} kHz", (r as f64 / 1000.0).round() as i64))
            .unwrap_or_default();
        let source = search::source_label(&item.source).to_string();
        let detail = recordist_and_licence(&item);
        let species_cell = show_species.then(|| {
            let name = if item.en.is_empty() {
                format!("{} {}", item.gen, item.sp)
            } else {
                item.en.clone()
            };
            view! { <span class="find-rec-species">{name}</span> }
        });
        let grp = match selected.get_untracked() {
            Selected::Species(hit) => Some(hit.grp),
            _ => filter.with_untracked(|f| f.group.clone()),
        };
        let preview_btn = find.preview_button(&item, grp.as_deref());
        view! {
            <div class="find-rec-row" class:with-species=show_species>
                {species_cell}
                <span class="find-rec-place-cell">
                    {move || near_on().then(|| dist.clone().map(|d| view! { <span class="find-rec-dist">{d}</span> }))}
                    <span class="find-rec-place" title=place_title>{place}</span>
                </span>
                <span class="find-rec-date">{item.date.clone()}</span>
                <span class="find-rec-num">{length}</span>
                <span class="find-rec-num">{rate}</span>
                <span class="find-rec-q">{quality_label(&item.quality)}</span>
                <a class="find-rec-source" href=item.page_url.clone() target="_blank" rel="noopener">{source}</a>
                <span class="find-rec-actions">
                    {preview_btn}
                    <button
                        class="xc-btn xc-btn-small find-rec-load"
                        disabled=move || loading.get().is_some()
                        on:click=move |_| find.start_load(id_for_btn.clone(), for_click.clone())
                    >
                        {move || if loading.get().as_deref() == Some(id.as_str()) { "Loading\u{2026}" } else { "Load" }}
                    </button>
                </span>
                <span class="find-rec-detail">{detail}</span>
            </div>
        }
    };

    let recs_end = move || {
        list_end(
            recs.end_text("recording", "recordings", recs_exact.get()),
            recs.loading_more,
            recs.more_error,
            Box::new(move || {
                recs.more_error.set(None);
                find.more_recs();
            }),
        )
    };

    let recordings_table = move |show_species: bool| {
        view! {
            {rec_head(show_species)}
            <For
                each=move || {
                    let e = recs.epoch.get();
                    recs.items.get().into_iter().map(move |i| (e, i)).collect::<Vec<_>>()
                }
                key=|(e, i)| (*e, i.id.clone())
                children=move |(_, item)| rec_row(item, show_species)
            />
            {move || (recs_truncated.get() && near_on()).then(|| view! {
                <p class="find-empty">{fill(TRUNCATED, &[("km", &km.get().to_string())])}</p>
            })}
            {recs_end}
        }
    };

    let filter_summary = move || {
        let f = filter.get();
        let mut s = String::new();
        if let Some(g) = &f.group {
            s.push_str(&format!(" of {}", group_label(g).to_lowercase()));
        }
        if let Some(c) = &f.country {
            let the = if COUNTRIES_WITH_THE.contains(&c.as_str()) {
                "the "
            } else {
                ""
            };
            s.push_str(&format!(" in {the}{}", search::country_name(c)));
        }
        if let Some(r) = f.min_smp {
            s.push_str(&format!(" at {}", rate_label(r)));
        }
        if f.near.is_some() {
            let whom = match near_mode.get() {
                NearMode::Me => "you",
                _ => "the current recording",
            };
            s.push_str(&format!(" within {} km of {whom}", f.km));
        }
        s
    };

    // With the sample-rate filter on, the recordings it left out for having no known rate.
    let no_rate_note = move || {
        no_rate.with(|nr| {
            let n: u64 = nr.values().sum();
            (n > 0).then(|| {
                let sources: Vec<String> = nr
                    .keys()
                    .map(|k| search::source_label(k).to_string())
                    .collect();
                view! {
                    <p class="find-detail-sub">
                        {fill(
                            NO_RATE_NOTE,
                            &[
                                ("count", &plural(n, "recording", "recordings")),
                                ("sources", &join_list(&sources, "and")),
                            ],
                        )}
                    </p>
                }
            })
        })
    };

    move || {
        let sel = selected.get();
        let back = view! {
            <button class="xc-btn xc-btn-small find-back" on:click=move |_| show_detail.set(false)>
                {"\u{2190} Species"}
            </button>
        };
        match sel {
            Selected::Demos => {
                let entries = demos.get();
                let bats: Vec<DemoEntry> = entries.iter().filter(|e| e.is_bat()).cloned().collect();
                let random = (!bats.is_empty()).then(|| {
                    view! {
                        <button
                            class="xc-btn demo-random-bat"
                            disabled=move || loading.get().is_some()
                            on:click=move |_| {
                                let unopened: Vec<DemoEntry> = bats
                                    .iter()
                                    .filter(|e| find_open_demo(state, &e.filename).is_none())
                                    .cloned()
                                    .collect();
                                let pool = if unopened.is_empty() { bats.clone() } else { unopened };
                                let idx = (js_sys::Math::random() * pool.len() as f64) as usize;
                                find.load_demo(pool[idx.min(pool.len() - 1)].clone());
                            }
                        >"Random bat"</button>
                    }
                });
                let rows = entries
                    .into_iter()
                    .map(|entry| {
                        let name = entry.en.clone().unwrap_or_else(|| entry.filename.clone());
                        let sci = entry.species.clone().unwrap_or_default();
                        let file = entry.filename.clone();
                        view! {
                            <div class="find-demo-row">
                                <span class="find-sp-name">{name}</span>
                                <span class="find-sp-sci"><i>{sci}</i></span>
                                <button
                                    class="xc-btn xc-btn-small find-rec-load"
                                    disabled=move || loading.get().is_some()
                                    on:click=move |_| find.load_demo(entry.clone())
                                >
                                    {move || if loading.get().as_deref() == Some(file.as_str()) { "Loading\u{2026}" } else { "Load" }}
                                </button>
                            </div>
                        }
                    })
                    .collect::<Vec<_>>();
                view! {
                    {back}
                    <div class="find-detail-head">
                        <h3>{DEMOS_HEADING}</h3>
                        <p class="find-detail-sub">{DEMOS_NOTE}</p>
                        {random}
                    </div>
                    {demos_error.get().map(|e| view! { <p class="find-empty">{e}</p> })}
                    <div class="find-demo-list">{rows}</div>
                }
                .into_any()
            }
            Selected::All => view! {
                {back}
                <div class="find-detail-head">
                    <h3>{ALL_RECORDINGS}</h3>
                    <p class="find-detail-sub">
                        {move || format!("{}{}", count_text(recs.total.get(), recs_exact.get()), filter_summary())}
                    </p>
                    {no_rate_note}
                </div>
                {move || (recs.total.get() == 0 && !recs.loading.get()).then(filtered_empty)}
                // No column headings under "No recordings match", as in a
                // species' list.
                {move || all_has_rows.get().then(|| recordings_table(true))}
                {move || recs.loading.get().then(|| view! { <p class="xc-loading">"Loading\u{2026}"</p> })}
            }
            .into_any(),
            Selected::Species(hit) => {
                let name = hit.display_name();
                let sci = hit.scientific();
                let wiki = hit.wikipedia_url();
                let bb = hit.beastiebot_url();
                let any_filter = move || {
                    let f = filter.get();
                    f.group.is_some() || f.country.is_some() || f.near.is_some() || f.min_smp.is_some()
                };
                view! {
                    {back}
                    <div class="find-detail-head">
                        <h3>{name}" "<i class="find-detail-sci">{sci}</i></h3>
                        <p class="find-detail-sub">
                            {move || match recs.total.get() {
                                0 => String::new(),
                                t => format!("{}{} \u{00B7} ", count_text(t, recs_exact.get()), filter_summary()),
                            }}
                            <a href=wiki target="_blank" rel="noopener">"Wikipedia"</a>
                            " \u{00B7} "
                            <a href=bb target="_blank" rel="noopener">"BeastieBot"</a>
                        </p>
                        {no_rate_note}
                    </div>
                    // With a filter set, no recordings may only mean none under the
                    // filter; without one, the species has none in any indexed source.
                    {move || (recs.total.get() == 0 && !recs.loading.get()).then(|| {
                        if any_filter() {
                            return filtered_empty().into_any();
                        }
                        let text = {
                            let sources = sources_in(&status.get(), &["ready", "indexing"])
                                .unwrap_or_else(|| vec![SourceSite::XenoCanto.name().to_string()]);
                            fill(NO_RECORDINGS_SPECIES, &[("sources", &join_list(&sources, "or"))])
                        };
                        view! { <p class="find-empty">{text}</p> }.into_any()
                    })}
                    {move || (recs.total.get() > 0).then(|| recordings_table(false))}
                    {move || recs.loading.get().then(|| view! { <p class="xc-loading">"Loading\u{2026}"</p> })}
                }
                .into_any()
            }
        }
    }
}
