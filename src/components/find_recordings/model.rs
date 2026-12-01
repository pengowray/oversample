//! The dialog's state: what is selected, the filters, the paged lists, and the choices
//! kept between openings.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};

use leptos::html;
use leptos::prelude::*;

use crate::search_client::{
    AdminItem, AdminList, CountryCount, Facets, Filter, RecSort, RecordingItem, SpeciesHit,
    SpeciesSort,
};
use crate::state::store_fields::*;
use crate::state::AppState;

use super::load::LoadStatus;
use super::preview::Preview;
use super::text::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NearMode {
    Anywhere,
    Me,
    File,
    /// A point chosen on the map (`Find::map_point`).
    Map,
}

/// Xeno-canto files soundscapes (recordings of a place, with no single target
/// species) under this placeholder species. The server lists them with the
/// species key, across every group.
pub(super) const SOUNDSCAPES_KEY: &str = "b:Sonus naturalis";

/// What the right pane shows.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Selected {
    Soundscapes,
    All,
    Species(SpeciesHit),
    /// Site admins only: Hidden recordings, Likely talking or Silent (`admin.rs`).
    Admin(AdminList),
}

impl Selected {
    /// The `species` parameter of the recordings request: None lists every species.
    /// The admin lists make no recordings request.
    pub fn species_key(&self) -> Option<String> {
        match self {
            Selected::Soundscapes => Some(SOUNDSCAPES_KEY.to_string()),
            Selected::All | Selected::Admin(_) => None,
            Selected::Species(hit) => Some(hit.key.clone()),
        }
    }

    /// The admin list shown, if one is.
    pub fn admin_list(&self) -> Option<AdminList> {
        match self {
            Selected::Admin(list) => Some(*list),
            _ => None,
        }
    }
}

/// An admin list's state (site admins only).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ListState {
    /// Asked for, with no answer yet; or asked again on opening the list.
    Loading,
    Loaded {
        items: Vec<AdminItem>,
        /// The server sent as many as it lists, so there may be more. Kept from the
        /// answer, since rows hidden or put back here leave the list.
        capped: bool,
    },
    /// Why it could not be listed.
    Failed(String),
    /// The server does not have this list (one older than the list): its row is not
    /// shown.
    Missing,
}

impl ListState {
    /// The count on the list's row in the left pane: nothing until the list has
    /// arrived, and "500+" when the server sent as many as it lists.
    pub fn row_count(&self) -> Option<String> {
        match self {
            ListState::Loaded { items, capped } => Some(if *capped {
                format!("{}+", items.len())
            } else {
                items.len().to_string()
            }),
            _ => None,
        }
    }

    /// Takes a recording out of the list; true if it was there.
    pub fn remove(&mut self, id: &str) -> bool {
        match self {
            ListState::Loaded { items, .. } => {
                let before = items.len();
                items.retain(|i| i.item.id != id);
                items.len() < before
            }
            _ => false,
        }
    }
}

/// The three admin lists.
#[derive(Clone, Copy)]
pub(super) struct AdminLists {
    pub hidden: RwSignal<ListState>,
    pub talking: RwSignal<ListState>,
    pub silent: RwSignal<ListState>,
}

impl AdminLists {
    pub fn new() -> Self {
        AdminLists {
            hidden: RwSignal::new(ListState::Loading),
            talking: RwSignal::new(ListState::Loading),
            silent: RwSignal::new(ListState::Loading),
        }
    }

    pub fn get(self, list: AdminList) -> RwSignal<ListState> {
        match list {
            AdminList::Hidden => self.hidden,
            AdminList::Talking => self.talking,
            AdminList::Silent => self.silent,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Availability {
    Unknown,
    Ready,
    Unavailable,
}

/// The dialog's choices, kept while the app runs so reopening the dialog shows the same
/// search. Not saved across reloads: "All species" and "Anywhere" is the starting point.
#[derive(Clone)]
pub(super) struct Memory {
    pub query: String,
    pub group: Option<String>,
    pub country: Option<String>,
    pub near_mode: NearMode,
    pub near_point: Option<(f64, f64)>,
    pub point_cc: Option<&'static str>,
    pub map_point: Option<(f64, f64)>,
    pub km: u32,
    pub whole_country: bool,
    pub min_smp: Option<u32>,
    pub rec_sort: RecSort,
    pub species_sort: SpeciesSort,
    pub selected: Selected,
}

thread_local! {
    pub(super) static MEMORY: RefCell<Option<Memory>> = const { RefCell::new(None) };
}

thread_local! {
    /// Search text for the next time the dialog opens, set by [`open_with_search`].
    pub(super) static NEXT_QUERY: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Open the dialog with `text` in the search box, keeping the other choices.
pub fn open_with_search(state: AppState, text: &str) {
    NEXT_QUERY.with(|q| *q.borrow_mut() = Some(text.to_string()));
    // Closed first, so a dialog that is already open is built again with the text.
    state.dialogs.find_recordings_open().set(false);
    state.dialogs.find_recordings_open().set(true);
}

/// A pasted link that loads one recording directly.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Link {
    Xc(u64),
    /// A Commons or Wikipedia file: loads directly.
    Wikimedia(String),
    /// A Wikipedia article, which may have several audio files: listed in the
    /// Commons dialog.
    WikiPage(String),
    /// An Australian Acoustic Observatory event or clip link.
    A2o(crate::a2o::A2oLink),
}

pub(super) fn detect_link(text: &str) -> Option<Link> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    // A bare number is not taken as an XC number: it could be a typo in a name.
    if lower.starts_with("xc") || lower.contains("xeno-canto.org/") {
        if let Ok(n) = xc_lib::api::parse_xc_number(&t.replace(' ', "")) {
            return Some(Link::Xc(n));
        }
    }
    if let Some(link) = crate::a2o::parse_link(t) {
        return Some(Link::A2o(link));
    }
    match crate::wikimedia::parse_input(t) {
        Ok(crate::wikimedia::WikiTarget::File { .. }) => Some(Link::Wikimedia(t.to_string())),
        Ok(crate::wikimedia::WikiTarget::Page { .. }) => Some(Link::WikiPage(t.to_string())),
        _ => None,
    }
}

/// How far from the end of a pane (px) the next page starts loading: about ten rows.
const LOAD_AHEAD_PX: i32 = 600;

/// Whether a pane is scrolled near its end, so its next page should load. A hidden pane
/// (the other pane on a phone) has no height and never asks.
pub(super) fn near_end(el: &web_sys::Element) -> bool {
    let h = el.client_height();
    h > 0 && el.scroll_top() + h >= el.scroll_height() - LOAD_AHEAD_PX
}

/// The open recording's position, from its GUANO or source metadata.
pub(super) fn open_file_point(state: AppState) -> Result<(f64, f64), &'static str> {
    let idx = state
        .library
        .current_index()
        .get()
        .ok_or(NEAR_FILE_NONE_OPEN)?;
    state
        .library
        .files()
        .with(|files| {
            files
                .get(idx)
                .and_then(crate::recording_place::file_place)
                .map(|p| (p.lat as f64, p.lon as f64))
        })
        .ok_or(NEAR_FILE_NO_LOCATION)
}

/// Whether the window is phone-width, where the long search placeholder is cut off.
pub(super) fn narrow_screen() -> bool {
    web_sys::window()
        .and_then(|w| w.inner_width().ok())
        .and_then(|w| w.as_f64())
        .is_some_and(|w| w < 600.0)
}

// ── Paged lists ─────────────────────────────────────────────────────────────

/// A list the server sends a page at a time: species, or recordings.
pub(super) struct Pages<T: Send + Sync + 'static> {
    pub items: RwSignal<Vec<T>>,
    pub total: RwSignal<u64>,
    pub cursor: RwSignal<Option<String>>,
    /// The first page is loading.
    pub loading: RwSignal<bool>,
    /// A later page is loading.
    pub loading_more: RwSignal<bool>,
    /// Why the last later page failed to load; the list end offers Try again.
    pub more_error: RwSignal<Option<String>>,
    /// Bumped each time the list is replaced, so its rows are built again rather than
    /// reused: a species keeps its key under new filters, but not its count.
    pub epoch: RwSignal<u64>,
    /// Request generation: an answer to an older request is dropped.
    pub gen: StoredValue<u64>,
}

impl<T: Send + Sync + 'static> Clone for Pages<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Copy for Pages<T> {}

impl<T: Clone + Send + Sync + 'static> Pages<T> {
    pub fn new() -> Self {
        Pages {
            items: RwSignal::new(Vec::new()),
            total: RwSignal::new(0),
            cursor: RwSignal::new(None),
            loading: RwSignal::new(false),
            loading_more: RwSignal::new(false),
            more_error: RwSignal::new(None),
            epoch: RwSignal::new(0),
            gen: StoredValue::new(0),
        }
    }

    /// Starts a request for a new first page; returns its generation.
    pub fn start(&self) -> u64 {
        self.gen.update_value(|g| *g += 1);
        self.loading.set(true);
        self.loading_more.set(false);
        self.more_error.set(None);
        self.gen.get_value()
    }

    pub fn is_current(&self, gen: u64) -> bool {
        self.gen.try_get_value() == Some(gen)
    }

    /// Empties the list, for a request whose old rows no longer apply.
    pub fn clear(&self) {
        self.epoch.update(|e| *e += 1);
        self.items.set(Vec::new());
        self.total.set(0);
        self.cursor.set(None);
    }

    /// Replaces the list with a first page.
    pub fn replace(&self, items: Vec<T>, total: u64, cursor: Option<String>) {
        self.epoch.try_update(|e| *e += 1);
        self.total.try_set(total);
        self.cursor.try_set(cursor);
        self.items.try_set(items);
    }

    /// Adds a later page, leaving out rows already listed: species pages are offsets,
    /// which repeat a species when the server's counts change between pages.
    pub fn extend(&self, more: Vec<T>, cursor: Option<String>, key: impl Fn(&T) -> &str) {
        self.cursor.try_set(cursor);
        self.items.try_update(|items| {
            let seen: HashSet<String> = items.iter().map(|i| key(i).to_string()).collect();
            items.extend(more.into_iter().filter(|i| !seen.contains(key(i))));
        });
    }

    /// Whether a later page can be asked for now.
    pub fn can_load_more(&self) -> bool {
        self.gen.try_get_value().is_some()
            && self.cursor.with_untracked(Option::is_some)
            && !self.loading.get_untracked()
            && !self.loading_more.get_untracked()
            && self.more_error.with_untracked(Option::is_none)
    }

    /// The text at the end of the list: "100 of 848 species", or "848 species" when
    /// every row is listed.
    pub fn end_text(&self, one: &str, many: &str, exact: bool) -> Option<String> {
        let shown = self.items.with(Vec::len) as u64;
        let total = self.total.get();
        if shown == 0 {
            return None;
        }
        let more = self.cursor.with(Option::is_some);
        Some(if !more || (exact && shown >= total) {
            plural(shown, one, many)
        } else if total <= shown {
            // An estimated total the list has already passed.
            format!("{} so far", plural(shown, one, many))
        } else {
            let template = if exact { SHOWN_OF } else { SHOWN_OF_ABOUT };
            format!(
                "{} {}",
                fill(
                    template,
                    &[
                        ("shown", &with_commas(shown)),
                        ("total", &with_commas(total)),
                    ],
                ),
                if total == 1 { one } else { many }
            )
        })
    }
}

// ── The dialog ──────────────────────────────────────────────────────────────

/// Every signal of one open dialog. `Copy`, so each pane and handler takes its own
/// copy; the panes are functions of it (`species_pane`, `detail_pane`, `filters`).
#[derive(Clone, Copy)]
pub(super) struct Find {
    pub state: AppState,

    // Search and filters, kept in [`Memory`].
    pub query: RwSignal<String>,
    pub group: RwSignal<Option<String>>,
    /// The country chosen in the Where menu. Never set together with a point
    /// (`near_mode` other than Anywhere): [`Find::set_country`] and
    /// [`Find::set_near_mode`] each clear the other.
    pub country: RwSignal<Option<String>>,
    pub near_mode: RwSignal<NearMode>,
    /// The point Near searches round: the device's or the open file's position, rounded.
    /// None while locating, and with Near set to Anywhere.
    pub near_point: RwSignal<Option<(f64, f64)>>,
    /// The ISO code of the country `near_point` is in, found from the exact position
    /// (a rounded point near a border can fall in the next country). None at sea.
    pub point_cc: RwSignal<Option<&'static str>>,
    /// The last point chosen on the map, kept so the Near menu can offer it again
    /// after another choice.
    pub map_point: RwSignal<Option<(f64, f64)>>,
    pub km: RwSignal<u32>,
    /// "within <country>": search the whole country `point_cc` instead of `km` round
    /// the point. Has no effect while `point_cc` is None.
    pub whole_country: RwSignal<bool>,
    pub min_smp: RwSignal<Option<u32>>,
    pub rec_sort: RwSignal<RecSort>,
    pub species_sort: RwSignal<SpeciesSort>,
    pub selected: RwSignal<Selected>,

    /// On a phone, whether the right pane (recordings) is showing instead of the list.
    pub show_detail: RwSignal<bool>,
    pub availability: RwSignal<Availability>,
    pub status: RwSignal<BTreeMap<String, String>>,
    pub error: RwSignal<Option<String>>,
    pub locating: RwSignal<bool>,
    /// The location map is open.
    pub map_open: RwSignal<bool>,
    /// Bumped by "Try again" to repeat the requests after the server was unavailable.
    pub retry: RwSignal<u32>,

    pub species: Pages<SpeciesHit>,
    pub species_approx: RwSignal<bool>,
    pub recs: Pages<RecordingItem>,
    /// The first page of the current recordings list has arrived, so a total of 0
    /// means there are none (and not that the request is pending or failed).
    pub recs_loaded: RwSignal<bool>,
    /// False when the server estimated the total (dense "near" searches).
    pub recs_exact: RwSignal<bool>,
    pub recs_truncated: RwSignal<bool>,
    /// With the sample-rate filter: recordings left out for having no known rate.
    pub no_rate: RwSignal<BTreeMap<String, u64>>,
    pub facets: RwSignal<Option<Facets>>,
    /// While a point is chosen: the countries and their counts without the point, for
    /// the Where menu, since choosing a country replaces the point. None otherwise,
    /// when the menu takes the countries from `facets`.
    pub where_countries: RwSignal<Option<Vec<CountryCount>>>,

    /// Id of the recording being loaded ("link" for the link row). While it is set,
    /// the other Load buttons are disabled.
    pub loading: RwSignal<Option<String>>,
    /// The stage and amount of that load, for its button and the status line. Kept
    /// apart from `loading`, so a download's progress redraws only those two.
    pub load_status: RwSignal<Option<LoadStatus>>,
    /// The recording in the player bar.
    pub preview: RwSignal<Option<Preview>>,
    /// While a downloaded preview gets ready: the download's progress, then decoding.
    /// Kept apart from `preview`, so a download's progress redraws only the bar.
    pub preview_stage: RwSignal<Option<super::preview_download::PreviewStage>>,
    /// A downloaded preview's strip: a small spectrogram of the whole recording.
    pub preview_image: RwSignal<Option<crate::types::PreviewImage>>,
    /// Favourite species and countries and saved searches, as in localStorage.
    pub saved: RwSignal<super::favourites::Saved>,

    /// The server says the signed-in account is a site admin (`admin.rs`).
    pub admin: RwSignal<bool>,
    pub lists: AdminLists,
    /// Id of the recording being hidden or put back. While it is set, the other hide
    /// buttons are disabled.
    pub admin_busy: RwSignal<Option<String>>,
    /// The recording whose hide (or put back) failed, and why.
    pub admin_error: RwSignal<Option<(String, String)>>,

    /// The two scrolling panes, watched for their end.
    pub species_el: NodeRef<html::Div>,
    pub detail_el: NodeRef<html::Div>,

    /// The country searched instead of a distance ("within <country>"), while it is
    /// in force.
    pub scope_cc: Memo<Option<&'static str>>,
    /// The filters as sent to the server.
    pub filter: Memo<Filter>,
    /// Servers before the sample-rate filter refuse `sort` and `min_smp`; their facets
    /// have no `rates`. Until the facets arrive the controls stay hidden.
    pub supports_sort: Memo<bool>,
    /// The orders sent: the server's default order goes without a `sort` parameter.
    pub species_sort_sent: Memo<SpeciesSort>,
    pub rec_sort_sent: Memo<RecSort>,
}

impl Find {
    /// Whether the Near filter is on with a distance and has its point.
    pub fn near_on(self) -> bool {
        self.filter.with(|f| f.near.is_some())
    }

    /// Near is on but has no point yet (still finding the device's location), so
    /// there is nothing to search.
    pub fn waiting_for_point(self) -> bool {
        self.near_mode.get() != NearMode::Anywhere && self.near_point.with(Option::is_none)
    }

    /// Sets the Near point from an exact position: the point is rounded, and the
    /// country is found from the exact position. A point with no country ends
    /// "within <country>".
    pub fn set_point(self, lat: f64, lon: f64) {
        let cc = crate::recording_place::country_code::country_code_at(lat, lon).map(|(c, _)| c);
        self.near_point
            .try_set(Some(crate::search_client::round_point(lat, lon)));
        self.point_cc.try_set(cc);
        if cc.is_none() {
            self.whole_country.try_set(false);
        }
    }

    pub fn clear_point(self) {
        self.near_point.set(None);
        self.point_cc.set(None);
    }

    pub fn close(self) {
        self.state.dialogs.find_recordings_open().set(false);
    }

    pub fn select(self, s: Selected) {
        self.selected.set(s);
        self.show_detail.set(true);
    }

    /// Puts every filter back to its widest setting. The search text stays.
    pub fn clear_filters(self) {
        self.group.set(None);
        self.country.set(None);
        self.min_smp.set(None);
        self.near_mode.set(NearMode::Anywhere);
        self.clear_point();
        self.whole_country.set(false);
    }

    pub fn open_xc_browser(self) {
        self.close();
        self.state.dialogs.xc_browser_open().set(true);
    }

    pub fn open_wiki_browser(self) {
        self.close();
        self.state.dialogs.wiki_browser_open().set(true);
    }
}
