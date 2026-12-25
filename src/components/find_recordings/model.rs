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
use super::obs_link::ObsLink;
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
    /// Site admins only: Hidden recordings, Likely talking or Silent or faint (`admin.rs`).
    Admin(AdminList),
    /// The recordings of an observation whose link is in the search box.
    Observation(ObsLink),
}

impl Selected {
    /// The `species` parameter of the recordings request: None lists every species.
    /// The admin lists make no recordings request.
    pub fn species_key(&self) -> Option<String> {
        match self {
            Selected::Soundscapes => Some(SOUNDSCAPES_KEY.to_string()),
            Selected::All | Selected::Admin(_) | Selected::Observation(_) => None,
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
        /// Ids of the rows taken off Likely talking or Silent or faint with Remove from list.
        /// They stay in `items`, greyed with Undo, until the list is opened again, and
        /// are not counted.
        removed: HashSet<String>,
    },
    /// Why it could not be listed.
    Failed(String),
    /// The server does not have this list (one older than the list): its row is not
    /// shown.
    Missing,
}

impl ListState {
    /// A list as the server sent it.
    pub fn loaded(items: Vec<AdminItem>, capped: bool) -> Self {
        ListState::Loaded {
            items,
            capped,
            removed: HashSet::new(),
        }
    }

    /// How many recordings the list has, leaving out the rows taken off with Remove
    /// from list.
    pub fn count(&self) -> usize {
        match self {
            ListState::Loaded { items, removed, .. } => items.len().saturating_sub(removed.len()),
            _ => 0,
        }
    }

    /// The count on the list's row in the left pane: nothing until the list has
    /// arrived, and "500+" when the server sent as many as it lists.
    pub fn row_count(&self) -> Option<String> {
        match self {
            ListState::Loaded { capped, .. } => Some(if *capped {
                format!("{}+", self.count())
            } else {
                self.count().to_string()
            }),
            _ => None,
        }
    }

    /// Takes a recording out of the list; true if it was there.
    pub fn remove(&mut self, id: &str) -> bool {
        match self {
            ListState::Loaded { items, removed, .. } => {
                removed.remove(id);
                let before = items.len();
                items.retain(|i| i.item.id != id);
                items.len() < before
            }
            _ => false,
        }
    }

    /// Whether the row was taken off the list with Remove from list.
    pub fn is_removed(&self, id: &str) -> bool {
        matches!(self, ListState::Loaded { removed, .. } if removed.contains(id))
    }

    /// Marks a row as taken off the list (`off`), or as back on it. Rows the list does
    /// not have are left alone.
    pub fn set_removed(&mut self, id: &str, off: bool) {
        if let ListState::Loaded { items, removed, .. } = self {
            if off && items.iter().any(|i| i.item.id == id) {
                removed.insert(id.to_string());
            } else if !off {
                removed.remove(id);
            }
        }
    }

    /// Replaces the list with a new answer from the server, keeping the rows taken off
    /// in the old one at their old places, so asking again in the background (after a
    /// hide) does not move the rows or take away their Undo.
    pub fn replace_keeping_removed(&mut self, mut new: ListState) {
        if let (
            ListState::Loaded {
                items: old_items,
                removed: old_removed,
                ..
            },
            ListState::Loaded { items, removed, .. },
        ) = (&*self, &mut new)
        {
            for (at, old) in old_items.iter().enumerate() {
                let id = &old.item.id;
                if !old_removed.contains(id) {
                    continue;
                }
                if !items.iter().any(|i| i.item.id == *id) {
                    items.insert(at.min(items.len()), old.clone());
                }
                removed.insert(id.clone());
            }
        }
        *self = new;
    }
}

/// Whether a recording is filed under a species, or under the genus alone when `sp` is
/// empty. Recordings carry no species key, so names are compared, ignoring letter case.
/// A species whose key covers other names (synonyms) is matched by its own name only.
pub(super) fn same_species(gen: &str, sp: &str, item: &RecordingItem) -> bool {
    gen.trim().eq_ignore_ascii_case(item.gen.trim())
        && sp.trim().eq_ignore_ascii_case(item.sp.trim())
}

impl Selected {
    /// The hidden recordings filed under the selected species (or Soundscapes), in the
    /// Hidden recordings list's order. None for a selection that is not one species.
    pub fn hidden_of(&self, hidden: &ListState) -> Option<Vec<AdminItem>> {
        let (gen, sp) = match self {
            Selected::Species(hit) => (hit.gen.as_str(), hit.sp.as_str()),
            Selected::Soundscapes => SOUNDSCAPES_KEY
                .strip_prefix("b:")
                .and_then(|n| n.split_once(' '))
                .unwrap_or_default(),
            Selected::All | Selected::Admin(_) | Selected::Observation(_) => return None,
        };
        Some(match hidden {
            ListState::Loaded { items, .. } => items
                .iter()
                .filter(|h| same_species(gen, sp, &h.item))
                .cloned()
                .collect(),
            _ => Vec::new(),
        })
    }
}

/// An admin's action on one recording (`admin.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AdminAct {
    Hide,
    Unhide,
    /// Remove from list (Likely talking and Silent or faint).
    Remove,
    /// Undo after Remove from list.
    Restore,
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
/// The search server's sources in the order the Source filter lists them and the
/// source-grade order puts them: Xeno-canto first, as the server's `SOURCES` lists them.
pub(super) const SOURCE_ORDER: [&str; 7] = [
    "xc", "inat", "obsorg", "rbins", "borror", "humboldt", "gbif",
];

/// A source's place in [`SOURCE_ORDER`]; sources not listed come after them.
pub(super) fn source_rank(key: &str) -> usize {
    SOURCE_ORDER
        .iter()
        .position(|s| *s == key)
        .unwrap_or(SOURCE_ORDER.len())
}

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
    pub sources: Vec<String>,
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
    /// An iNaturalist or observation.org observation, or a GBIF occurrence: its
    /// recordings are listed in the right pane, not loaded at once.
    Observation(ObsLink),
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
    if let Some(link) = super::obs_link::parse(t) {
        return Some(Link::Observation(link));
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

/// What the Favourite species section knows of its species' recordings under the
/// filters.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum FavCounts {
    /// Asked for; the section waits rather than list species it may take away.
    Waiting,
    /// Recordings per species key.
    Known(BTreeMap<String, u64>),
    /// The server cannot count them (an older server) or did not answer: every
    /// favourite is listed, with no count.
    Unknown,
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
    /// The Source filter: search keys of the sources chosen (`xc`, `inat`, ...), in
    /// [`SOURCE_ORDER`]; empty for every source.
    pub sources: RwSignal<Vec<String>>,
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

    /// The server chooses random species and recordings (`random.rs`). Until the facets
    /// arrive there are no random buttons.
    pub supports_random: Memo<bool>,
    /// The random button whose request is running.
    pub random_busy: RwSignal<Option<super::random::Random>>,
    /// Number of the last press on a random button: an answer to an earlier one is
    /// dropped.
    pub random_gen: StoredValue<u64>,
    /// The random recording, listed as the first row of the selected list.
    pub random_rec: RwSignal<Option<RecordingItem>>,
    /// The random species, listed as the first row of the species list.
    pub random_sp: RwSignal<Option<super::random::SpeciesPick>>,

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
    /// Synths is ticked in the Source filter: a species' synthesizers are listed
    /// (`synth.rs`). Kept in localStorage, and not part of [`Filter`]: the server does
    /// not know the synthesizers.
    pub synths_on: RwSignal<bool>,
    /// The species that have a BirdNET dream, once their list has arrived.
    pub dream_names: RwSignal<Option<std::sync::Arc<crate::birdnet_dream::Names>>>,
    /// The synthesizer whose Options dialog is open over the library.
    pub synth_options: RwSignal<Option<crate::components::synth_options::SynthPage>>,
    /// Favourite species and countries and saved searches, as in localStorage.
    pub saved: RwSignal<super::favourites::Saved>,
    /// Recordings of each favourite species under the filters, for the Favourite
    /// species section (`saved_view.rs`).
    pub fav_counts: RwSignal<FavCounts>,
    /// The Favourite species section is folded; kept in localStorage.
    pub fav_folded: RwSignal<bool>,
    /// The search server has no observation lookup (an older server), so the
    /// observation of a pasted link cannot be listed.
    pub obs_unsupported: RwSignal<bool>,

    /// The admin rows, buttons and quality tags show, and admin requests are sent:
    /// the server says the signed-in account is a site admin, and the "Admin tools"
    /// setting is on (`admin.rs`). Every admin view and request checks this, except
    /// the `/search/admin/me` request that asks whether the account is an admin.
    pub admin_tools: Memo<bool>,
    pub lists: AdminLists,
    /// The recording being hidden, put back, removed from a list or restored, and
    /// which of these. While it is set, the other admin buttons are disabled.
    pub admin_busy: RwSignal<Option<(String, AdminAct)>>,
    /// The recording whose last admin action failed, and why.
    pub admin_error: RwSignal<Option<(String, String)>>,
    /// Under a species' heading: list its hidden recordings after the others. Kept
    /// while the dialog is open.
    pub show_hidden: RwSignal<bool>,
    /// Bumped to ask for the recordings list again with the same selection and filters,
    /// after a recording was put back in search.
    pub recs_reload: RwSignal<u32>,
    /// Admins only: bumped when measured quality tags arrive for some rows
    /// (`admin.rs`, `watch_quality`).
    pub quality_rev: RwSignal<u32>,
    /// Admins only: bumped when a vote changes or the votes arrive (`votes.rs`).
    pub votes_rev: RwSignal<u32>,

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
    /// Servers before the source-grade order refuse `sources` and that `sort`; their
    /// facets list no `sorts`. Until the facets arrive the Source filter stays hidden
    /// and neither is sent.
    pub supports_sources: Memo<bool>,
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

    /// The group of the listed recordings, when they are of one species or the Group
    /// filter is set.
    pub fn listed_group(self) -> Option<String> {
        match self.selected.get_untracked() {
            Selected::Species(hit) => Some(hit.grp),
            _ => self.filter.with_untracked(|f| f.group.clone()),
        }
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
        self.sources.set(Vec::new());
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

#[cfg(test)]
mod tests {
    use super::*;

    fn admin_item(id: &str, gen: &str, sp: &str) -> AdminItem {
        serde_json::from_value(serde_json::json!({
            "id": id, "source": "xc", "gen": gen, "sp": sp, "audio_url": "",
        }))
        .unwrap()
    }

    #[test]
    fn removed_rows_stay_through_a_new_answer() {
        let a = admin_item("xc:1", "Homo", "sapiens");
        let b = admin_item("xc:2", "Homo", "sapiens");
        let c = admin_item("xc:3", "Homo", "sapiens");
        let mut list = ListState::loaded(vec![a.clone(), b.clone(), c.clone()], false);
        list.set_removed("xc:2", true);
        list.set_removed("xc:9", true);
        assert_eq!(
            (list.count(), list.row_count().unwrap()),
            (2, "2".to_string())
        );
        assert!(list.is_removed("xc:2") && !list.is_removed("xc:9"));

        // The server leaves out the row taken off; it keeps its place.
        list.replace_keeping_removed(ListState::loaded(vec![a.clone(), c.clone()], false));
        let ListState::Loaded { items, .. } = &list else {
            panic!()
        };
        let ids: Vec<&str> = items.iter().map(|i| i.item.id.as_str()).collect();
        assert_eq!(ids, ["xc:1", "xc:2", "xc:3"]);
        assert!(list.is_removed("xc:2"));
        assert_eq!(list.count(), 2);

        // An answer asked for before the removal still has it: still greyed.
        list.replace_keeping_removed(ListState::loaded(
            vec![a.clone(), b.clone(), c.clone()],
            false,
        ));
        assert!(list.is_removed("xc:2"));
        assert_eq!(list.count(), 2);

        list.set_removed("xc:2", false);
        assert_eq!(list.count(), 3);
        assert!(list.remove("xc:2"));
        assert_eq!(list.count(), 2);
    }

    #[test]
    fn hidden_recordings_of_a_species() {
        let hidden = ListState::loaded(
            vec![
                admin_item("xc:1", "Myotis", "daubentonii"),
                admin_item("xc:2", "myotis", "Daubentonii"),
                admin_item("xc:3", "Myotis", ""),
                admin_item("xc:4", "Sonus", "naturalis"),
            ],
            false,
        );
        let hit: SpeciesHit = serde_json::from_value(serde_json::json!({
            "key": "t:1", "gen": "Myotis", "sp": "daubentonii", "grp": "bats", "n": 1,
        }))
        .unwrap();
        let ids = |sel: Selected| -> Vec<String> {
            sel.hidden_of(&hidden)
                .unwrap()
                .into_iter()
                .map(|h| h.item.id)
                .collect()
        };
        assert_eq!(ids(Selected::Species(hit.clone())), ["xc:1", "xc:2"]);
        let genus = SpeciesHit {
            sp: String::new(),
            rank: 1,
            ..hit
        };
        assert_eq!(ids(Selected::Species(genus)), ["xc:3"]);
        assert_eq!(ids(Selected::Soundscapes), ["xc:4"]);
        assert!(Selected::All.hidden_of(&hidden).is_none());
        assert_eq!(
            Selected::Soundscapes.hidden_of(&ListState::Loading),
            Some(vec![])
        );
    }
}
