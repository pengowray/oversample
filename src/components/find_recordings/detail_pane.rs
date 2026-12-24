//! The right pane: the selected entry's heading and its recordings table.

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::components::icons::Icon;
use crate::components::popup::{Align, PopupPanel, Side};
use crate::search_client::{self as search, AdminItem, AdminList, RecSort, RecordingItem};
use crate::source_site::SourceSite;

use super::admin;
use super::list_end;
use super::load::load_button;
use super::model::{Availability, Find, ListState, NearMode, Selected, SOUNDSCAPES_KEY};
use super::random::random_recording_button;
use super::synth::{synth_lines, synth_rows};
use super::text::*;

pub(super) fn detail_pane(find: Find) -> impl IntoView {
    let Find {
        km,
        near_mode,
        rec_sort,
        selected,
        show_detail,
        availability,
        status,
        recs,
        recs_loaded,
        recs_exact,
        recs_truncated,
        no_rate,
        filter,
        supports_sort,
        supports_sources,
        rec_sort_sent,
        show_hidden,
        obs_unsupported,
        ..
    } = find;
    let near_on = move || find.near_on();

    // Admins only: the hidden recordings of the selected species (or Soundscapes),
    // matched by name (`Selected::hidden_of`), for "Show hidden recordings".
    let species_hidden = Memo::new(move |_| {
        if !find.admin_tools.get() {
            return Vec::new();
        }
        find.lists
            .hidden
            .with(|h| selected.with(|s| s.hidden_of(h)))
            .unwrap_or_default()
    });
    let hidden_rows_on = move || show_hidden.get() && species_hidden.with(|h| !h.is_empty());
    let has_rows = Memo::new(move |_| recs.total.get() > 0 || hidden_rows_on());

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
    // on the sorted heading gives `second` (the other direction). A list in a `fixed`
    // order (the admin lists) has plain headings.
    let rec_sort_button = move |label: &'static str,
                                first: RecSort,
                                second: RecSort,
                                fixed: bool| {
        move || {
            if fixed || !supports_sort.get() {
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

    // The Quality heading. On a server with the source-grade order it opens a menu of
    // the two quality orders: best first over every source (the default), or by
    // source, then each source's own grade. On older servers it sorts best first.
    let quality_heading = move |fixed: bool| {
        if fixed {
            return view! { <span>"Quality"</span> }.into_any();
        }
        let plain = rec_sort_button("Quality", RecSort::Best, RecSort::Best, false);
        let open = RwSignal::new(false);
        let anchor = NodeRef::<leptos::html::Div>::new();
        // A press outside the menu and its heading closes the menu. The menu is drawn
        // under <body>, outside the dialog. `try_` reads: the listener can run while
        // the heading is being removed.
        let outside = window_event_listener(leptos::ev::pointerdown, move |ev| {
            if open.try_get_untracked() != Some(true) {
                return;
            }
            let inside = ev
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                .and_then(|el| {
                    el.closest(".find-quality-menu, .find-quality-btn")
                        .ok()
                        .flatten()
                })
                .is_some();
            if !inside {
                open.try_set(false);
            }
        });
        on_cleanup(move || outside.remove());
        let current = move || rec_sort_sent.get().resolved(near_on());
        let close_on_escape = move |ev: web_sys::KeyboardEvent| {
            if ev.key() == "Escape" && open.get_untracked() {
                ev.stop_propagation();
                open.set(false);
            }
        };
        let option = move |sort: RecSort, label: &'static str, note: Option<&'static str>| {
            let chosen = move || current() == sort;
            view! {
                <button
                    role="menuitemradio"
                    aria-checked=move || if chosen() { "true" } else { "false" }
                    class=move || if chosen() { "layer-panel-opt sel" } else { "layer-panel-opt" }
                    on:click=move |_| {
                        rec_sort.set(sort);
                        open.set(false);
                    }
                    on:keydown=close_on_escape
                >
                    <span class="preset-main">{label}</span>
                    {note.map(|n| view! { <span class="preset-sub">{n}</span> })}
                </button>
            }
        };
        view! {
            {move || if supports_sources.get() {
                let active = move || matches!(current(), RecSort::Best | RecSort::SourceGrade);
                view! {
                    <div node_ref=anchor class="find-quality-anchor">
                        <button
                            class="find-sort find-quality-btn"
                            class:active=active
                            title=QUALITY_SORT_TIP
                            aria-haspopup="menu"
                            aria-expanded=move || if open.get() { "true" } else { "false" }
                            on:click=move |_| open.update(|o| *o = !*o)
                            on:keydown=close_on_escape
                        >
                            "Quality"
                            {move || active().then(|| view! { <span class="find-sort-arrow">{sort_arrow(RecSort::Best)}</span> })}
                        </button>
                    </div>
                }
                .into_any()
            } else {
                plain().into_any()
            }}
            // Above the dialog, which is at z-index 1000.
            <PopupPanel
                is_open=Signal::derive(move || open.get())
                anchor=anchor
                preferred_side=Side::Below
                preferred_align=Align::Start
                class="layer-panel find-quality-menu"
                extra_style="z-index: 1100; min-width: 190px;"
            >
                <div role="menu" aria-label="Quality order">
                    {option(RecSort::Best, SORT_BEST, Some(SORT_BEST_NOTE))}
                    {option(RecSort::SourceGrade, SORT_SOURCE_GRADE, None)}
                </div>
            </PopupPanel>
        }
        .into_any()
    };

    // `fixed`: an admin list, in the server's order with no distance.
    let rec_head = move |show_species: bool, fixed: bool| {
        let dist = move || !fixed && near_on();
        view! {
            <div
                class="find-rec-head"
                class:with-species=show_species
                class:with-dist=dist
                class:sortable=move || !fixed && supports_sort.get()
            >
                <span class="find-sort-label">{SORT_BY}</span>
                <span class="find-head-plain">{TYPE_HEADING}</span>
                {show_species.then(|| view! { <span class="find-head-plain find-head-species">"Species"</span> })}
                // With a distance, Distance and Place are two columns on a desktop
                // (style.css).
                <span class="find-head-place">
                    {move || if dist() {
                        view! {
                            <span class="find-rec-num">{rec_sort_button("Distance", RecSort::Nearest, RecSort::Nearest, fixed)}</span>
                            <span class="find-head-plain">"Place"</span>
                        }
                        .into_any()
                    } else {
                        view! { <span class="find-head-plain">"Place"</span> }.into_any()
                    }}
                </span>
                <span>{rec_sort_button("Date", RecSort::Newest, RecSort::Oldest, fixed)}</span>
                <span class="find-rec-num">{rec_sort_button("Length", RecSort::Longest, RecSort::Shortest, fixed)}</span>
                <span class="find-rec-num">{rec_sort_button("Sample rate", RecSort::RateHigh, RecSort::RateLow, fixed)}</span>
                <span>{quality_heading(fixed)}</span>
                // Sorted by source, then grade: the Source heading is lit too, so the
                // closed headings show which of the two quality orders is in use.
                <span
                    class="find-head-plain"
                    class:find-head-sorted=move || !fixed && rec_sort_sent.get() == RecSort::SourceGrade
                >
                    "Source"
                    {move || (!fixed && rec_sort_sent.get() == RecSort::SourceGrade).then(|| view! {
                        <span class="find-sort-arrow">{sort_arrow(RecSort::SourceGrade)}</span>
                    })}
                </span>
                <span class="find-head-plain"></span>
            </div>
        }
    };

    // `listed`: a row of an admin list, or a hidden row under a species, with the list's
    // fact about the recording and its actions (`admin::list_row_end`) in place of the
    // hover-only "Hide from search". `greyed`: a hidden row under a species. A row
    // removed from Likely talking or Silent is greyed too.
    let rec_row = move |item: RecordingItem,
                        show_species: bool,
                        listed: Option<(AdminList, AdminItem)>,
                        greyed: bool| {
        // The admin lists have no distance column; hidden rows under a species keep it,
        // empty, so they line up with the rows above.
        let dist_col = selected.with_untracked(|s| s.admin_list().is_none());
        let dist_on = move || dist_col && near_on();
        let id = item.id.clone();
        let off = {
            let list_state = listed.as_ref().map(|(l, _)| find.lists.get(*l));
            let id = id.clone();
            Memo::new(move |_| greyed || list_state.is_some_and(|s| s.with(|s| s.is_removed(&id))))
        };
        let admin_action = match &listed {
            Some((list, h)) => admin::list_row_end(find, *list, h).into_any(),
            None => admin::row_actions(find, id.clone()).into_any(),
        };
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
        // The rate the recording was made at: a time-expanded file's own rate times
        // the factor. The method label's tooltip gives the file's own rate.
        let rate = row_rate_text(&item).unwrap_or_default();
        let source = search::source_label(&item.source).to_string();
        let source_tip = source.clone();
        let detail = recordist_and_licence(&item);
        // How a bat recording was made, when the file is not full spectrum: first on the
        // second line, which says what the file is and whose it is (style.css).
        let label = method_label(&item);
        // The sample rate of a row with a method label takes the label's colour and
        // tooltip, which explain the rate (a 44 kHz heterodyne file, a time-expanded file
        // at 38 kHz).
        let rate_detector = label.as_ref().is_some_and(|m| m.detector);
        let rate_labelled = label.is_some();
        let rate_tip = label.as_ref().map(|m| m.tip.clone());
        let voice = item.voice.then(|| {
            view! {
                <span class="find-rec-voice" title=VOICE_TIP role="img" aria-label=VOICE_LABEL>
                    <Icon kind=Icon::Speech />
                </span>
            }
        });
        let method = label.map(|m| {
            view! {
                <span
                    class="find-rec-method"
                    class:detector=m.detector
                    class:guess=m.guess
                    title=m.tip
                >{m.text}</span>
            }
        });
        // An admin's phone cuts it to make room for the quality tag (style.css).
        let detail_title = detail.clone();
        // Under Soundscapes, a recording filed under a plant or a fungus shows that name
        // on a line above its row; Xeno-canto's own soundscapes have no name to show.
        let named = !show_species
            && listed.is_none()
            // Also when the list was opened from the species list's "Sonus naturalis".
            && selected.with_untracked(|s| s.species_key().as_deref() == Some(SOUNDSCAPES_KEY))
            && !item.is_soundscape_name();
        // A species with no common name: the scientific name, and its kind under it.
        let species_cell = (show_species || named).then(|| match item.common_name() {
            Some(name) => view! { <span class="find-rec-species">{name.to_string()}</span> }.into_any(),
            None => view! {
                <span class="find-rec-species">
                    <i>{item.scientific()}</i>
                    {kind_text(item.kind.as_deref()).map(|k| view! { <span class="find-rec-kind">{k.to_string()}</span> })}
                </span>
            }
            .into_any(),
        });
        let grp = find.listed_group();
        let preview_btn = find.preview_button(&item, grp.as_deref());
        let load = load_button(find, item.clone());
        view! {
            <div class="find-rec-row" class:with-species=show_species class:named=named class:with-dist=dist_on class:find-rec-off=move || off.get()>
                <span class="find-rec-type">{item.file_type_text()}</span>
                {species_cell}
                // The distance is drawn also when empty, since it is a column of its own
                // on a desktop.
                <span class="find-rec-place-cell">
                    {move || dist_on().then(|| view! { <span class="find-rec-dist">{dist.clone().unwrap_or_default()}</span> })}
                    <span class="find-rec-place" title=place_title>{place}</span>
                </span>
                <span class="find-rec-date">{item.date.clone()}</span>
                <span class="find-rec-num">{length}</span>
                <span
                    class="find-rec-num find-rec-rate"
                    class:method=rate_labelled
                    class:detector=rate_detector
                    title=rate_tip
                >
                    {rate}
                    {voice}
                </span>
                <span class="find-rec-q">{quality_label(&item.quality)}</span>
                <a class="find-rec-source" href=item.page_url.clone() title=source_tip target="_blank" rel="noopener">{source}</a>
                <span class="find-rec-actions">
                    {preview_btn}
                    {load}
                </span>
                <span class="find-rec-detail">
                    {method}
                    <span class="find-rec-who" title=detail_title>{detail}</span>
                    {admin::quality_tag(find, item.id.clone())}
                    {admin_action}
                </span>
            </div>
        }
    };

    // Random recording's pick, the first row of the table.
    let random_pick = move |show_species: bool| {
        move || {
            find.random_rec.get().map(|item| {
                view! {
                    <div class="find-random-pick" role="group" aria-label=RANDOM_PICK>
                        <p class="find-random-head">{RANDOM_PICK}</p>
                        {rec_row(item, show_species, None, false)}
                    </div>
                }
            })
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

    let listed_rows = move |show_species: bool| {
        view! {
            <For
                each=move || {
                    let e = recs.epoch.get();
                    recs.items.get().into_iter().map(move |i| (e, i)).collect::<Vec<_>>()
                }
                key=|(e, i)| (*e, i.id.clone())
                children=move |(_, item)| rec_row(item, show_species, None, false)
            />
            // Admins, with "Show hidden recordings" on: the species' hidden recordings,
            // greyed, after the others. Putting one back takes it from here and reloads
            // the list above.
            {move || hidden_rows_on().then(|| view! {
                <For
                    each=move || species_hidden.get()
                    key=|h| h.item.id.clone()
                    children=move |h| rec_row(h.item.clone(), show_species, Some((AdminList::Hidden, h)), true)
                />
            })}
            {move || (recs_truncated.get() && near_on()).then(|| view! {
                <p class="find-empty">{fill(TRUNCATED, &[("km", &km.get().to_string())])}</p>
            })}
            {recs_end}
        }
    };

    // The headings and the rows, while `has_rows`. The random pick between them stays when
    // the list has none, as while a new page loads.
    let recordings_table = move |show_species: bool, has_rows: Memo<bool>| {
        view! {
            {move || has_rows.get().then(|| rec_head(show_species, false))}
            {random_pick(show_species)}
            {move || has_rows.get().then(|| listed_rows(show_species))}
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
        if !f.sources.is_empty() {
            let names: Vec<String> = f
                .sources
                .iter()
                .map(|k| search::source_label(k).to_string())
                .collect();
            s.push_str(&format!(" from {}", join_list(&names, "and")));
        }
        if let Some((lat, lon)) = f.near {
            let whom = match near_mode.get() {
                NearMode::Me => "you".to_string(),
                NearMode::Map => crate::components::map_pick::format_lat_lon(lat, lon),
                _ => "the current recording".to_string(),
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

    // With a filter set, no recordings may only mean none under the filter; without
    // one, there are none in any indexed source: `none_text` says so.
    let any_filter = move || {
        let f = filter.get();
        f.group.is_some()
            || f.country.is_some()
            || f.near.is_some()
            || f.min_smp.is_some()
            || !f.sources.is_empty()
    };
    let empty_text = move |none_template: &'static str| {
        move || {
            (recs_loaded.get() && recs.total.get() == 0).then(|| {
                if any_filter() {
                    return filtered_empty().into_any();
                }
                let sources = sources_in(&status.get(), &["ready", "indexing"])
                    .unwrap_or_else(|| vec![SourceSite::XenoCanto.name().to_string()]);
                let text = fill(none_template, &[("sources", &join_list(&sources, "or"))]);
                view! { <p class="find-empty">{text}</p> }.into_any()
            })
        }
    };
    let count_line = move || {
        recs_loaded.get().then(|| {
            format!(
                "{}{}",
                count_text(recs.total.get(), recs_exact.get()),
                filter_summary()
            )
        })
    };
    // Admins only, under a species' heading when some of its recordings are hidden.
    let show_hidden_box = move || {
        let n = species_hidden.with(Vec::len);
        (n > 0).then(|| {
            view! {
                <label class="find-show-hidden">
                    <input
                        type="checkbox"
                        prop:checked=move || show_hidden.get()
                        on:change=move |ev| show_hidden.set(event_target_checked(&ev))
                    />
                    {fill(SHOW_HIDDEN, &[("count", &n.to_string())])}
                </label>
            }
        })
    };

    let loading_line = move || {
        recs.loading
            .get()
            .then(|| view! { <p class="xc-loading">"Loading\u{2026}"</p> })
    };

    // Site admins only: an admin list, in the server's order. Its rows are keyed, so
    // a hide or put back removes one row and leaves the rest.
    let admin_list = move |list: AdminList| {
        #[derive(Clone, PartialEq)]
        enum Shown {
            Loading,
            Failed(String),
            Empty,
            Rows,
            Missing,
        }
        let state = find.lists.get(list);
        let shown = Memo::new(move |_| {
            state.with(|s| match s {
                ListState::Loading => Shown::Loading,
                ListState::Failed(r) => Shown::Failed(r.clone()),
                ListState::Loaded { items, .. } if items.is_empty() => Shown::Empty,
                ListState::Loaded { .. } => Shown::Rows,
                ListState::Missing => Shown::Missing,
            })
        });
        let count_line = move || {
            state.with(|s| match s {
                ListState::Loaded { capped, .. } => list_count_line(list, s.count(), *capped),
                _ => None,
            })
        };
        let body = move || {
            match shown.get() {
            Shown::Loading => view! { <p class="xc-loading">"Loading\u{2026}"</p> }.into_any(),
            Shown::Failed(reason) => view! {
                <p class="find-empty">
                    {list_failed(list, &reason)}" "
                    <button class="xc-btn xc-btn-small" on:click=move |_| find.load_list(list)>{TRY_AGAIN}</button>
                </p>
            }
            .into_any(),
            Shown::Empty => view! { <p class="find-empty">{list_none(list)}</p> }.into_any(),
            Shown::Rows => view! {
                {rec_head(true, true)}
                <For
                    each=move || state.with(|s| match s {
                        ListState::Loaded { items, .. } => items.clone(),
                        _ => Vec::new(),
                    })
                    key=|h| h.item.id.clone()
                    children=move |h| rec_row(h.item.clone(), true, Some((list, h)), false)
                />
            }
            .into_any(),
            // The selection goes back to All recordings (`admin.rs`).
            Shown::Missing => ().into_any(),
        }
        };
        view! {
            <div class="find-detail-head">
                <h3>{list_title(list)}</h3>
                <p class="find-detail-sub">{count_line}</p>
            </div>
            {body}
        }
    };

    move || {
        let sel = selected.get();
        let back = view! {
            <button class="xc-btn xc-btn-small find-back" on:click=move |_| show_detail.set(false)>
                {"\u{2190} Species"}
            </button>
        };
        // The list on the left says why and offers the other browsers.
        if availability.get() == Availability::Unavailable {
            return back.into_any();
        }
        match sel {
            Selected::Soundscapes => view! {
                {back}
                <div class="find-detail-head">
                    <h3>{SOUNDSCAPES}</h3>
                    {random_recording_button(find, true)}
                    <p class="find-detail-sub">{SOUNDSCAPES_NOTE}</p>
                    <p class="find-detail-sub">{count_line}</p>
                    {no_rate_note}
                    {show_hidden_box}
                </div>
                {empty_text(NO_SOUNDSCAPES)}
                {recordings_table(false, has_rows)}
                {loading_line}
            }
            .into_any(),
            Selected::Admin(list) => view! {
                {back}
                {admin_list(list)}
            }
            .into_any(),
            Selected::All => view! {
                {back}
                <div class="find-detail-head">
                    <h3>{ALL_RECORDINGS}</h3>
                    {random_recording_button(find, true)}
                    <p class="find-detail-sub">{count_line}</p>
                    {no_rate_note}
                </div>
                {move || (recs_loaded.get() && recs.total.get() == 0).then(filtered_empty)}
                // No column headings under "No recordings match", as in a
                // species' list.
                {recordings_table(true, all_has_rows)}
                {loading_line}
            }
            .into_any(),
            Selected::Observation(obs) => {
                let none = fill(OBS_NOT_INDEXED, &[("record", obs.site.record_word())]);
                // The count is on the link's row on the left and at the list's end.
                view! {
                    {back}
                    <div class="find-detail-head">
                        <h3>{obs.name()}</h3>
                        <p class="find-detail-sub">
                            <a href=obs.page_url() target="_blank" rel="noopener">
                                {fill(OBS_OPEN, &[("site", obs.site.name())])}
                            </a>
                        </p>
                    </div>
                    {move || {
                        let unsupported = obs_unsupported.get();
                        let empty = recs_loaded.get() && recs.total.get() == 0;
                        (unsupported || empty).then(|| view! {
                            <p class="find-empty">
                                {if unsupported { OBS_UNSUPPORTED.to_string() } else { none.clone() }}
                            </p>
                        })
                    }}
                    {recordings_table(true, has_rows)}
                    {loading_line}
                }
                .into_any()
            }
            Selected::Species(hit) => {
                let synths = synth_lines(find, hit.clone());
                let has_table =
                    Memo::new(move |_| has_rows.get() || synths.with(|s| !s.is_empty()));
                let sci = hit.scientific();
                let wiki = hit.wikipedia_url();
                let bb = hit.beastiebot_url();
                // A species with no common name: the scientific name is the heading,
                // with its kind on the line under it.
                let (title, kind) = match hit.common_name() {
                    Some(name) => (
                        view! { {name.to_string()}" "<i class="find-detail-sci">{sci}</i> }
                            .into_any(),
                        None,
                    ),
                    None => (
                        view! { <i>{sci}</i> }.into_any(),
                        kind_text(hit.kind.as_deref()).map(str::to_string),
                    ),
                };
                view! {
                    {back}
                    <div class="find-detail-head">
                        <h3>{title}{super::saved_view::species_star(find, hit.clone())}</h3>
                        {random_recording_button(find, hit.n > 0)}
                        {kind.map(|k| view! { <p class="find-detail-kind">{k}</p> })}
                        <p class="find-detail-sub">
                            {move || count_line().filter(|_| recs.total.get() > 0).map(|c| format!("{c} \u{00B7} "))}
                            <a href=wiki target="_blank" rel="noopener">"Wikipedia"</a>
                            " \u{00B7} "
                            <a href=bb target="_blank" rel="noopener">"BeastieBot"</a>
                        </p>
                        {no_rate_note}
                        {show_hidden_box}
                    </div>
                    {empty_text(NO_RECORDINGS_SPECIES)}
                    {move || has_table.get().then(|| rec_head(false, false))}
                    {random_pick(false)}
                    {synth_rows(find, synths, near_on)}
                    {move || has_rows.get().then(|| listed_rows(false))}
                    {loading_line}
                }
                .into_any()
            }
        }
    }
}
