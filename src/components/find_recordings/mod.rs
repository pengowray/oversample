//! Find recordings: one dialog to find a species and load a recording of it, from every
//! source the server's combined search indexes.
//!
//! Replaces the separate "Load demo", "Explore XC" and "From Wikipedia" buttons. The
//! older Xeno-canto and Commons browsers stay reachable from the footer, and are offered
//! in the list's place when the server has no combined search (an older server, or
//! offline).
//!
//! Layout: search box, filter row (group, sample rate, where + radius), then a
//! species list (left) and the selected entry's recordings (right). With the search box
//! empty, two fixed rows head the list: Soundscapes (Xeno-canto's "Sonus naturalis") and
//! All recordings, which is selected at first. On a phone the two panes show one at a
//! time. Both lists load their next page as they are scrolled near
//! the end; the server sorts them (column headings), since it sends them a page at a time.
//!
//! Files:
//! - `model.rs`: [`model::Find`], every signal of the open dialog (search text, filters,
//!   selection, the two paged lists); `Memory`, the choices kept between openings;
//!   pasted-link detection.
//! - `text.rs`: the strings, and helpers that build text from them.
//! - `filters.rs`: the filter row, and the location lookup for "Near me".
//! - `species_pane.rs`, `detail_pane.rs`: the left and right panes.
//! - `preview.rs`: the rows' preview buttons, and playing a preview.
//! - `preview_download.rs`: previews of ultrasonic recordings, downloaded and played
//!   in a mode (1:1, pitch shift, time expansion).
//! - `player.rs`: the player bar at the bottom, for the preview and for Load's
//!   progress.
//! - `random.rs`: Random species and Random recording.
//! - `load.rs`: Load, for result rows and pasted links.
//! - `synth.rs`: the synthesizers of a species, listed above its recordings;
//!   their Options are in `components/synth_options.rs`.
//! - `obs_link.rs`: pasted iNaturalist, observation.org and GBIF links, whose
//!   recordings the right pane lists.
//! - `favourites.rs`: favourite species and countries and saved searches, kept in
//!   localStorage; `saved_view.rs`: their stars, buttons and lists.
//! - `admin.rs`: site admins only: Hide from search, and the Hidden recordings, Likely
//!   talking and Silent or faint lists.

mod admin;
mod detail_pane;
mod favourites;
mod filters;
mod load;
mod model;
mod obs_link;
mod player;
mod preview;
mod preview_download;
mod random;
mod saved_view;
mod species_pane;
mod synth;
mod text;
mod votes;
/// The "Try again in ..." sentence, for the Xeno-canto browser's errors too.
pub(crate) use text::retry_text;

use std::collections::BTreeMap;

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::modal::Modal;
use crate::search_client::{
    self as search, Facets, Filter, RecSort, RecordingItem, SearchError, SpeciesHit, SpeciesSort,
    DEFAULT_KM,
};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::sleep_ms;

pub use admin::watch_site_admin;
pub use model::open_with_search;
use model::{
    detect_link, narrow_screen, near_end, AdminLists, Availability, FavCounts, Find, Link, Memory,
    NearMode, Pages, Selected, MEMORY, NEXT_QUERY,
};
use preview::{silence_preview, Preview, PreviewState, SESSION};
pub(crate) use preview_download::last_played as last_preview_played;
use text::*;

/// The end of a list: how many rows are listed out of how many, and the state of the
/// next page.
fn list_end(
    text: Option<String>,
    loading_more: RwSignal<bool>,
    more_error: RwSignal<Option<String>>,
    retry_more: Box<dyn Fn() + Send + Sync>,
) -> Option<impl IntoView> {
    text.map(|text| {
        view! {
            <div class="find-list-end">
                <span>{text}</span>
                {move || loading_more.get().then(|| view! { <span>{LOADING_MORE}</span> })}
                {more_error.get().map(|reason| view! {
                    <span class="find-more-error">{fill(MORE_FAILED, &[("reason", &reason)])}</span>
                    <button class="find-more" on:click=move |_| retry_more()>{TRY_AGAIN}</button>
                })}
            </div>
        }
    })
}

impl Find {
    fn more_species(self) {
        let species = self.species;
        if !species.can_load_more() {
            return;
        }
        let Some(cursor) = species.cursor.get_untracked() else {
            return;
        };
        let q = self.query.get_untracked();
        let f = self.filter.get_untracked();
        let sort = self.species_sort_sent.get_untracked();
        let my = species.gen.get_value();
        species.loading_more.set(true);
        spawn_local(async move {
            let result = search::species(&q, &f, sort, Some(&cursor)).await;
            if !species.is_current(my) {
                return;
            }
            match result {
                Ok(page) => species.extend(page.species, page.cursor, |h| h.key.as_str()),
                Err(e) => {
                    species.more_error.try_set(Some(failure_text(e)));
                }
            }
            species.loading_more.try_set(false);
        });
    }

    fn more_recs(self) {
        let (recs, recs_truncated) = (self.recs, self.recs_truncated);
        if !recs.can_load_more() {
            return;
        }
        let Some(cursor) = recs.cursor.get_untracked() else {
            return;
        };
        let key = self.selected.with_untracked(Selected::species_key);
        let f = self.filter.get_untracked();
        let sort = self.rec_sort_sent.get_untracked();
        let my = recs.gen.get_value();
        recs.loading_more.set(true);
        spawn_local(async move {
            let fresh = self.fresh_recs();
            let result = search::recordings(key.as_deref(), &f, sort, Some(&cursor), fresh).await;
            if !recs.is_current(my) {
                return;
            }
            match result {
                Ok(mut page) => {
                    recs_truncated.try_set(page.truncated);
                    page.items.retain(|r| !admin::hidden_now(&r.id));
                    recs.extend(page.items, page.cursor, |r| r.id.as_str());
                }
                Err(e) => {
                    recs.more_error.try_set(Some(failure_text(e)));
                }
            }
            recs.loading_more.try_set(false);
        });
    }

    /// Whether the recordings are asked for past the browser's HTTP cache, which keeps an
    /// answer for 10 minutes: for an admin, whose votes and hides change the lists.
    fn fresh_recs(self) -> bool {
        self.admin_tools.try_get_untracked() == Some(true)
    }

    // The next page loads when a pane is scrolled near its end.
    fn check_species_end(self) {
        if let Some(el) = self.species_el.try_get_untracked().flatten() {
            if near_end(&el) {
                self.more_species();
            }
        }
    }

    fn check_recs_end(self) {
        if let Some(el) = self.detail_el.try_get_untracked().flatten() {
            if near_end(&el) {
                self.more_recs();
            }
        }
    }
}

#[component]
pub fn FindRecordings() -> impl IntoView {
    let state = expect_context::<AppState>();
    let memory = MEMORY.with(|m| m.borrow().clone());

    let next_query = NEXT_QUERY.with(|q| q.borrow_mut().take());
    let query = RwSignal::new(
        next_query.unwrap_or_else(|| memory.as_ref().map(|m| m.query.clone()).unwrap_or_default()),
    );
    let group = RwSignal::new(memory.as_ref().and_then(|m| m.group.clone()));
    let country = RwSignal::new(memory.as_ref().and_then(|m| m.country.clone()));
    let near_mode = RwSignal::new(
        memory
            .as_ref()
            .map(|m| m.near_mode)
            .unwrap_or(NearMode::Anywhere),
    );
    let near_point = RwSignal::new(memory.as_ref().and_then(|m| m.near_point));
    let point_cc = RwSignal::new(memory.as_ref().and_then(|m| m.point_cc));
    // The point chosen on a map here or in the Call detection tab's Location
    // menu, which have the same one.
    let shared_point = (state.classifier.map_point().get_untracked())
        .map(|(lat, lon)| (f64::from(lat), f64::from(lon)));
    let map_point = RwSignal::new(shared_point.or(memory.as_ref().and_then(|m| m.map_point)));
    let km = RwSignal::new(memory.as_ref().map(|m| m.km).unwrap_or(DEFAULT_KM));
    let whole_country = RwSignal::new(memory.as_ref().is_some_and(|m| m.whole_country));
    let min_smp = RwSignal::new(memory.as_ref().and_then(|m| m.min_smp));
    let sources = RwSignal::new(
        memory
            .as_ref()
            .map(|m| m.sources.clone())
            .unwrap_or_default(),
    );
    let rec_sort = RwSignal::new(memory.as_ref().map(|m| m.rec_sort).unwrap_or_default());
    let species_sort = RwSignal::new(memory.as_ref().map(|m| m.species_sort).unwrap_or_default());
    let selected = RwSignal::new(
        memory
            .as_ref()
            .map(|m| m.selected.clone())
            .unwrap_or(Selected::All),
    );

    // "within <country>" sends the point's country in place of the point and distance.
    let scope_cc = Memo::new(move |_| {
        (near_mode.get() != NearMode::Anywhere && whole_country.get())
            .then(|| point_cc.get())
            .flatten()
    });
    let facets: RwSignal<Option<Facets>> = RwSignal::new(None);
    let supports_sources =
        Memo::new(move |_| facets.with(|f| f.as_ref().is_some_and(Facets::supports_sources)));
    let filter = Memo::new(move |_| {
        let scope = scope_cc.get();
        Filter {
            group: group.get(),
            country: scope.map(str::to_string).or_else(|| country.get()),
            near: if near_mode.get() == NearMode::Anywhere || scope.is_some() {
                None
            } else {
                near_point.get()
            },
            km: km.get(),
            min_smp: min_smp.get(),
            // Older servers answer 400 to `sources`.
            sources: if supports_sources.get() {
                sources.get()
            } else {
                Vec::new()
            },
        }
    });
    let supports_sort =
        Memo::new(move |_| facets.with(|f| f.as_ref().is_some_and(Facets::supports_sorting)));
    let species_sort_sent = Memo::new(move |_| {
        if supports_sort.get() {
            species_sort.get()
        } else {
            SpeciesSort::Count
        }
    });
    let rec_sort_sent = Memo::new(move |_| {
        if !supports_sort.get() {
            return RecSort::Default;
        }
        match (rec_sort.get(), filter.with(|f| f.near.is_some())) {
            (RecSort::Default | RecSort::Nearest, _) | (RecSort::Best, false) => RecSort::Default,
            (RecSort::SourceGrade, _) if !supports_sources.get() => RecSort::Default,
            (s, _) => s,
        }
    });

    let f = Find {
        state,
        query,
        group,
        country,
        near_mode,
        near_point,
        point_cc,
        map_point,
        km,
        whole_country,
        min_smp,
        sources,
        rec_sort,
        species_sort,
        selected,
        show_detail: RwSignal::new(false),
        availability: RwSignal::new(Availability::Unknown),
        status: RwSignal::new(BTreeMap::new()),
        error: RwSignal::new(None),
        locating: RwSignal::new(false),
        map_open: RwSignal::new(false),
        retry: RwSignal::new(0),
        species: Pages::<SpeciesHit>::new(),
        species_approx: RwSignal::new(false),
        recs: Pages::<RecordingItem>::new(),
        recs_loaded: RwSignal::new(false),
        recs_exact: RwSignal::new(true),
        recs_truncated: RwSignal::new(false),
        no_rate: RwSignal::new(BTreeMap::new()),
        facets,
        supports_random: Memo::new(move |_| {
            facets.with(|f| f.as_ref().is_some_and(|f| f.supports_random))
        }),
        random_busy: RwSignal::new(None),
        random_gen: StoredValue::new(0),
        random_rec: RwSignal::new(None),
        random_sp: RwSignal::new(None),
        where_countries: RwSignal::new(None),
        loading: RwSignal::new(None),
        load_status: RwSignal::new(None),
        preview: RwSignal::new(None::<Preview>),
        preview_stage: RwSignal::new(None),
        preview_image: RwSignal::new(None),
        synths_on: RwSignal::new(crate::settings::get_bool(
            crate::settings::keys::FIND_SYNTHS,
            true,
        )),
        dream_names: RwSignal::new(None),
        synth_options: RwSignal::new(None),
        saved: RwSignal::new(favourites::load()),
        fav_counts: RwSignal::new(FavCounts::Waiting),
        fav_folded: RwSignal::new(saved_view::fav_folded_stored()),
        obs_unsupported: RwSignal::new(false),
        admin_tools: Memo::new(move |_| {
            state.drive.search_admin().get() && state.drive.admin_tools_on().get()
        }),
        lists: AdminLists::new(),
        admin_busy: RwSignal::new(None),
        admin_error: RwSignal::new(None),
        show_hidden: RwSignal::new(false),
        recs_reload: RwSignal::new(0),
        quality_rev: RwSignal::new(0),
        votes_rev: RwSignal::new(0),
        species_el: NodeRef::<html::Div>::new(),
        detail_el: NodeRef::<html::Div>::new(),
        scope_cc,
        filter,
        supports_sort,
        supports_sources,
        species_sort_sent,
        rec_sort_sent,
    };

    // "Current recording" from the last time the dialog was open may be another file
    // now: take its position again, or go back to Anywhere if it has none.
    if near_mode.get_untracked() == NearMode::File {
        let _ = f.set_near_mode(NearMode::File);
    }
    f.watch_admin();
    f.watch_quality();
    f.watch_votes();
    f.watch_random();
    f.watch_dream_names();
    let Find {
        show_detail,
        availability,
        status,
        error,
        retry,
        species,
        species_approx,
        recs,
        recs_loaded,
        recs_exact,
        recs_truncated,
        no_rate,
        species_el,
        detail_el,
        recs_reload,
        fav_counts,
        obs_unsupported,
        ..
    } = f;
    let facets_gen = StoredValue::new(0u64);
    // The `recs_reload` count, selection, filters and order of the last recordings
    // request: a run with a new count and the same list is a reload.
    let recs_asked: StoredValue<Option<(u32, Selected, Filter, RecSort)>> = StoredValue::new(None);

    // ── Preview ─────────────────────────────────────────────────────────
    // One audio element for the dialog: starting a row's preview stops the one before.
    // The preview stays in the player bar when the list changes (another species,
    // filter or order): the bar has its own Stop and Load.

    let audio_el = NodeRef::<html::Audio>::new();
    Effect::new(move |_| {
        if let Some(el) = audio_el.get() {
            SESSION.with(|s| s.borrow_mut().audio = Some(el));
        }
    });
    on_cleanup(|| {
        silence_preview();
        // The generation carries on, so a download from this dialog that is still
        // waiting on the network never takes it for the next dialog's preview.
        SESSION.with(|s| {
            let mut s = s.borrow_mut();
            let gen = s.gen + 1;
            *s = Default::default();
            s.gen = gen;
        });
    });

    // Remember the choices on every change, so closing by Escape or the overlay keeps them.
    Effect::new(move |_| {
        let mem = Memory {
            query: query.get(),
            group: group.get(),
            country: country.get(),
            near_mode: near_mode.get(),
            near_point: near_point.get(),
            point_cc: point_cc.get(),
            map_point: map_point.get(),
            km: km.get(),
            whole_country: whole_country.get(),
            min_smp: min_smp.get(),
            sources: sources.get(),
            rec_sort: rec_sort.get(),
            species_sort: species_sort.get(),
            // The next opening does not know yet whether the account is an admin.
            selected: match selected.get() {
                Selected::Admin(_) => Selected::All,
                s => s,
            },
        };
        MEMORY.with(|m| *m.borrow_mut() = Some(mem));
    });

    let note_status = move |s: &BTreeMap<String, String>| {
        status.try_set(s.clone());
    };

    // Species list: runs on every change of the query, filters or order; typing waits
    // 250 ms.
    Effect::new(move |_| {
        retry.track();
        let q = query.get();
        let flt = filter.get();
        let sort = species_sort_sent.get();
        // Near with no point yet (still locating) has nothing to search.
        if f.waiting_for_point() {
            return;
        }
        let my = species.start();
        let link = detect_link(&q);
        // The box no longer holds the observation's link, so its row is gone from the
        // left: the right pane goes back to All recordings.
        let obs_in_box = match &link {
            Some(Link::Observation(obs)) => Some(*obs),
            _ => None,
        };
        if selected
            .with_untracked(|s| matches!(s, Selected::Observation(o) if Some(*o) != obs_in_box))
        {
            selected.set(Selected::All);
        }
        if let Some(link) = link {
            species.clear();
            species.loading.set(false);
            // An observation link lists its recordings at once.
            if let Link::Observation(obs) = link {
                if selected.with_untracked(|s| *s != Selected::Observation(obs)) {
                    f.select(Selected::Observation(obs));
                }
            }
            return;
        }
        spawn_local(async move {
            if !q.trim().is_empty() {
                sleep_ms(250).await;
            }
            if !species.is_current(my) {
                return;
            }
            let result = search::species(&q, &flt, sort, None).await;
            if !species.is_current(my) {
                return;
            }
            match result {
                Ok(page) => {
                    availability.try_set(Availability::Ready);
                    note_status(&page.status);
                    species_approx.try_set(page.approx);
                    species.replace(page.species, page.total, page.cursor);
                    if let Some(el) = species_el.try_get_untracked().flatten() {
                        el.set_scroll_top(0);
                    }
                }
                Err(SearchError::Unavailable) => {
                    availability.try_set(Availability::Unavailable);
                    species.replace(Vec::new(), 0, None);
                }
                Err(SearchError::Indexing) => {
                    availability.try_set(Availability::Ready);
                    status.try_set([("xc".to_string(), "indexing".to_string())].into());
                    species.replace(Vec::new(), 0, None);
                }
                Err(SearchError::Other(m)) => {
                    error.try_set(Some(m));
                }
            }
            species.loading.try_set(false);
        });
    });

    // Facets for the Group, Where and Sample rate menus.
    let where_countries = f.where_countries;
    Effect::new(move |_| {
        retry.track();
        let flt = filter.get();
        facets_gen.update_value(|g| *g += 1);
        let my = facets_gen.get_value();
        // With a point, the server counts only the countries round it. Choosing a
        // country replaces the point, so the Where menu lists the countries as
        // they are with no point.
        let wide = flt.near.is_some().then(|| Filter {
            near: None,
            ..flt.clone()
        });
        if wide.is_none() {
            where_countries.set(None);
        }
        spawn_local(async move {
            let result = search::facets(&flt).await;
            if facets_gen.try_get_value() != Some(my) {
                return;
            }
            if let Ok(fc) = result {
                facets.try_set(Some(fc));
            }
        });
        if let Some(wide) = wide {
            spawn_local(async move {
                let result = search::facets(&wide).await;
                if facets_gen.try_get_value() != Some(my) {
                    return;
                }
                if let Ok(fc) = result {
                    where_countries.try_set(Some(fc.countries));
                }
            });
        }
    });

    // Recordings of each favourite species under the filters, in one request, so the
    // Favourite species section lists only those with recordings. Asked only while the
    // section shows (search box empty).
    let fav_gen = StoredValue::new(0u64);
    Effect::new(move |_| {
        retry.track();
        let keys: Vec<String> = f
            .saved
            .with(|s| s.species.iter().map(|fav| fav.key.clone()).collect());
        let shown = query.with(|q| q.trim().is_empty());
        let flt = filter.get();
        fav_gen.update_value(|g| *g += 1);
        let my = fav_gen.get_value();
        if keys.is_empty() || !shown || f.waiting_for_point() {
            return;
        }
        // The last counts stay until the new ones come, as the species list's rows do,
        // so the section does not vanish and come back on each change.
        spawn_local(async move {
            let result = search::species_counts(&keys, &flt).await;
            if fav_gen.try_get_value() != Some(my) {
                return;
            }
            fav_counts.try_set(match result {
                Ok(counts) => FavCounts::Known(counts),
                Err(_) => FavCounts::Unknown,
            });
        });
    });

    // Recordings of the selected species, or of every species under the filters.
    // `recs_reload` asks again for the same list (after a recording was put back in
    // search): the old rows stay until the new page arrives, and the pane keeps its
    // scroll position.
    Effect::new(move |_| {
        let count = recs_reload.get();
        let sel = selected.get();
        let flt = filter.get();
        let sort = rec_sort_sent.get();
        let reload = recs_asked.with_value(|a| {
            a.as_ref().is_some_and(|(n, s, f, o)| {
                *n != count && *s == sel && *f == flt && *o == sort
            })
        });
        recs_asked.set_value(Some((count, sel.clone(), flt.clone(), sort)));
        let my = recs.start();
        if !reload {
            recs.clear();
            recs_loaded.set(false);
            no_rate.set(BTreeMap::new());
        }
        // The admin lists have their own requests (`admin.rs`).
        if sel.admin_list().is_some() {
            recs.loading.set(false);
            return;
        }
        // A pasted observation link: its recordings, whatever the filters.
        if let Selected::Observation(obs) = sel {
            obs_unsupported.set(false);
            spawn_local(async move {
                // A link typed by hand is a link at each digit: ask once typing stops,
                // as the species list does, since a GBIF lookup can ask GBIF.
                sleep_ms(250).await;
                if !recs.is_current(my) {
                    return;
                }
                let result = search::observation(obs.site.key(), obs.id).await;
                if !recs.is_current(my) {
                    return;
                }
                match result {
                    Ok(mut items) => {
                        items.retain(|r| !admin::hidden_now(&r.id));
                        let n = items.len() as u64;
                        recs_exact.try_set(true);
                        recs_truncated.try_set(false);
                        recs.replace(items, n, None);
                        recs_loaded.try_set(true);
                    }
                    Err(SearchError::Unavailable) => {
                        obs_unsupported.try_set(true);
                    }
                    Err(SearchError::Indexing) => {}
                    Err(SearchError::Other(m)) => {
                        error.try_set(Some(m));
                    }
                }
                recs.loading.try_set(false);
            });
            return;
        }
        // A species is always asked: its count in the list was taken under the
        // filters at the time, which may have changed since.
        let key = sel.species_key();
        // Near with no point yet (still locating): wait. Tracked, so that going back to
        // Anywhere (location refused) asks again; the filter does not change then.
        if f.waiting_for_point() {
            return;
        }
        if !reload {
            if let Some(el) = detail_el.get_untracked() {
                el.set_scroll_top(0);
            }
        }
        spawn_local(async move {
            let fresh = reload || f.fresh_recs();
            let result = search::recordings(key.as_deref(), &flt, sort, None, fresh).await;
            if !recs.is_current(my) {
                return;
            }
            match result {
                Ok(mut page) => {
                    page.items.retain(|r| !admin::hidden_now(&r.id));
                    recs_exact.try_set(page.total_exact);
                    recs_truncated.try_set(page.truncated);
                    no_rate.try_set(page.no_rate);
                    recs.replace(page.items, page.total, page.cursor);
                    recs_loaded.try_set(true);
                }
                Err(SearchError::Unavailable) => {
                    availability.try_set(Availability::Unavailable);
                }
                Err(SearchError::Indexing) => {}
                Err(SearchError::Other(m)) => {
                    error.try_set(Some(m));
                }
            }
            recs.loading.try_set(false);
        });
    });

    // After a page lands (or the phone swaps panes), the pane may still end within view: a
    // tall window, or a short page. Check again once the rows are drawn.
    Effect::new(move |_| {
        species.items.track();
        show_detail.track();
        spawn_local(async move {
            sleep_ms(50).await;
            f.check_species_end();
        });
    });
    Effect::new(move |_| {
        recs.items.track();
        show_detail.track();
        spawn_local(async move {
            sleep_ms(50).await;
            f.check_recs_end();
        });
    });

    view! {
        <Modal title=TITLE on_close=move |_| f.close() class="find-modal">

                <div class="find-controls">
                    <div class="find-search-row">
                        <input
                            class="xc-input find-search"
                            r#type="search"
                            placeholder=if narrow_screen() { SEARCH_PLACEHOLDER_SHORT } else { SEARCH_PLACEHOLDER }
                            title=SEARCH_TIP
                            prop:value=move || query.get()
                            on:input=move |ev| query.set(event_target_value(&ev))
                            on:keydown=move |ev: web_sys::KeyboardEvent| {
                                if ev.key() == "Enter" {
                                    if let Some(l) = detect_link(&query.get_untracked()) {
                                        f.load_link(l);
                                    }
                                }
                            }
                        />
                        {random::random_species_button(f)}
                    </div>
                    {filters::filters(f)}
                </div>

                {move || error.get().map(|msg| view! {
                    <div class="xc-error">
                        <span>{msg}</span>
                        <button class="xc-error-dismiss" title="Dismiss" on:click=move |_| error.set(None)>{"\u{00D7}"}</button>
                    </div>
                })}

                <div class="find-body" class:show-detail=move || show_detail.get()>
                    <div class="find-species" node_ref=species_el on:scroll=move |_| f.check_species_end()>
                        {species_pane::species_pane(f)}
                    </div>
                    <div class="find-detail" node_ref=detail_el on:scroll=move |_| f.check_recs_end()>
                        {detail_pane::detail_pane(f)}
                    </div>
                </div>

                {player::player_bar(f)}
                {move || f.synth_options.get().map(|page| crate::components::synth_options::synth_options(
                    f.state,
                    page,
                    Callback::new(move |()| f.synth_options.set(None)),
                    Callback::new(move |()| f.close()),
                ))}
                // The unavailable notice shows the same two buttons, so the footer hides then.
                {move || (availability.get() != Availability::Unavailable).then(|| view! {
                    <div class="find-footer">
                        <button class="xc-link-btn" on:click=move |_| f.open_xc_browser()>{XC_BROWSER}</button>
                        <button class="xc-link-btn" on:click=move |_| f.open_wiki_browser()>{COMMONS_BROWSER}</button>
                    </div>
                })}
                <audio
                    node_ref=audio_el
                    preload="none"
                    on:playing=move |_| f.on_audio_state(PreviewState::Playing)
                    on:waiting=move |_| f.on_audio_state(PreviewState::Loading)
                    on:ended=move |_| f.on_audio_ended()
                    on:error=move |_| f.on_preview_error()
                ></audio>
        </Modal>
    }
}

#[cfg(test)]
mod test_items {
    use crate::search_client::RecordingItem;

    /// A Xeno-canto result row, with `json`'s fields on top.
    pub(super) fn rec(json: serde_json::Value) -> RecordingItem {
        let mut base = serde_json::json!({
            "id": "xc:928094", "source": "xc", "gen": "Myotis", "sp": "daubentonii",
            "en": "Daubenton's Bat", "audio_url": "https://xeno-canto.org/928094/download",
            "audio_via": "xc",
        });
        base.as_object_mut()
            .unwrap()
            .extend(json.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }
}
