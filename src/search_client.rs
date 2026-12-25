//! Client for oversample-api's combined search (`/search/species`, `/search/recordings`,
//! `/search/facets`): species and recordings from every source the server indexes
//! (Xeno-canto and GBIF's sound datasets; Wikimedia Commons and iNaturalist directly
//! later), filtered by group, country, sample rate and distance from a point.
//!
//! The JSON shapes are fixed by the server's contract (batchi-backend DESIGN.md,
//! "Combined search"), so a new source adds values, not fields.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::xc_client::{self, ServerReply, XcError};

/// Radius choices for "near", in km. The server caps the radius at 500.
pub const RADII_KM: [u32; 5] = [25, 50, 100, 250, 500];
pub const DEFAULT_KM: u32 = 100;

/// Groups the search knows, in menu order, with their menu labels.
/// The Group menu leaves out groups the server's facets do not list, so a group the
/// server does not have yet (marine mammals before the server update) stays hidden.
pub const GROUPS: [(&str, &str); 8] = [
    ("bats", "Bats"),
    ("birds", "Birds"),
    ("frogs", "Frogs"),
    ("grasshoppers", "Grasshoppers"),
    ("insects", "Other insects"),
    ("land mammals", "Land mammals"),
    ("marine mammals", "Marine mammals"),
    ("other", "Other animals"),
];

/// Groups the server lists only under Soundscapes (December 2026), kept for their
/// labels: favourite species, saved searches and species rows may still name them. The
/// Group menu offers one only while it is the current choice (a saved search); the
/// server answers such a search with no results, except under Soundscapes.
pub const RETIRED_GROUPS: [(&str, &str); 2] = [("plants", "Plants"), ("fungi", "Fungi")];

/// Groups that servers before November 2026 refuse (400 "Unknown group"). Until the
/// facets arrive, the Group menu shows only the other groups; after that, every group
/// the facets list.
pub const NEWER_GROUPS: [&str; 1] = ["marine mammals"];

/// Sample-rate filter choices, in Hz: recordings at this rate or more. 96 kHz holds
/// sound up to 48 kHz, 192 kHz up to 96 kHz (most bat calls).
pub const MIN_RATES: [u32; 2] = [96_000, 192_000];

/// The filters every search request takes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// `None` is every group.
    pub group: Option<String>,
    /// ISO 3166-1 alpha-2 code.
    pub country: Option<String>,
    /// Latitude and longitude, already rounded by [`round_point`].
    pub near: Option<(f64, f64)>,
    pub km: u32,
    /// Only recordings at this sample rate (Hz) or more, one of [`MIN_RATES`]. Sent only
    /// to a server whose facets list `rates` (see [`Facets::supports_sorting`]); older
    /// servers reject the parameter.
    pub min_smp: Option<u32>,
    /// Only these sources (`xc`, `inat`, ...); empty for every source. Sent only to a
    /// server whose facets list the `source_grade` sort (see
    /// [`Facets::supports_sources`]); older servers reject the parameter.
    pub sources: Vec<String>,
}

impl Filter {
    fn push_params(&self, url: &mut String) {
        if let Some(g) = &self.group {
            push(url, "group", g);
        }
        if let Some(c) = &self.country {
            push(url, "country", c);
        }
        if let Some((lat, lon)) = self.near {
            push(url, "near", &format!("{lat:.1},{lon:.1}"));
            push(url, "km", &self.km.to_string());
        }
        if let Some(r) = self.min_smp {
            push(url, "min_smp", &r.to_string());
        }
        if !self.sources.is_empty() {
            push(url, "sources", &self.sources.join(","));
        }
    }
}

/// Order of the recordings list. The server sorts, since the list arrives a page at a
/// time; [`RecSort::Default`] is best first, or nearest first with `near`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecSort {
    #[default]
    Default,
    /// One order over every source: the source's grade plus the server's measured
    /// tier, then newest (the server's `ord`).
    Best,
    /// By source (Xeno-canto first), then the source's own grade, then newest. Only
    /// servers whose facets list `source_grade` take it.
    SourceGrade,
    Nearest,
    Newest,
    Oldest,
    Longest,
    Shortest,
    RateHigh,
    RateLow,
}

impl RecSort {
    /// The `sort` parameter; `None` for the server's default order, which older
    /// servers also give.
    pub fn param(self) -> Option<&'static str> {
        match self {
            RecSort::Default => None,
            RecSort::Best => Some("best"),
            RecSort::SourceGrade => Some("source_grade"),
            RecSort::Nearest => Some("nearest"),
            RecSort::Newest => Some("newest"),
            RecSort::Oldest => Some("oldest"),
            RecSort::Longest => Some("longest"),
            RecSort::Shortest => Some("shortest"),
            RecSort::RateHigh => Some("rate_high"),
            RecSort::RateLow => Some("rate_low"),
        }
    }

    /// The order for a `sort` parameter; [`RecSort::Default`] for anything else.
    pub fn from_param(p: &str) -> RecSort {
        [
            RecSort::Best,
            RecSort::SourceGrade,
            RecSort::Nearest,
            RecSort::Newest,
            RecSort::Oldest,
            RecSort::Longest,
            RecSort::Shortest,
            RecSort::RateHigh,
            RecSort::RateLow,
        ]
        .into_iter()
        .find(|s| s.param() == Some(p))
        .unwrap_or_default()
    }

    /// The order the server applies: [`RecSort::Default`] resolved.
    pub fn resolved(self, near: bool) -> RecSort {
        match (self, near) {
            (RecSort::Default, true) => RecSort::Nearest,
            (RecSort::Default, false) | (RecSort::Nearest, false) => RecSort::Best,
            (other, _) => other,
        }
    }
}

/// Order of the species list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpeciesSort {
    /// Most recordings first; with a name search, exact name matches first.
    #[default]
    Count,
    /// By scientific name, A to Z.
    Name,
}

/// A position rounded to 0.1 degree (about 11 km), so the server never sees the user's
/// exact location.
pub fn round_point(lat: f64, lon: f64) -> (f64, f64) {
    ((lat * 10.0).round() / 10.0, (lon * 10.0).round() / 10.0)
}

fn push(url: &mut String, name: &str, value: &str) {
    url.push(if url.contains('?') { '&' } else { '?' });
    url.push_str(name);
    url.push('=');
    url.push_str(&String::from(js_sys::encode_uri_component(value)));
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct NameMatch {
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub exact: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SpeciesHit {
    /// Pass back as `species=` to list its recordings.
    pub key: String,
    pub gen: String,
    pub sp: String,
    /// 0 species, 1 genus only.
    #[serde(default)]
    pub rank: u8,
    pub grp: String,
    #[serde(default)]
    pub en: String,
    #[serde(default)]
    pub local: Option<String>,
    #[serde(default)]
    pub local_lang: Option<String>,
    /// Recordings under the current filters; 0 for a name match with none.
    pub n: u64,
    #[serde(default)]
    pub sources: BTreeMap<String, u64>,
    #[serde(default)]
    pub iucn_taxon_id: Option<i64>,
    #[serde(default)]
    pub wikidata: Option<String>,
    #[serde(default)]
    pub wiki_en: Option<String>,
    #[serde(default)]
    pub matched: Option<NameMatch>,
    /// What the species is in everyday words, lower case: "pine", "cycad", "gecko".
    /// Sent by newer servers.
    #[serde(default)]
    pub kind: Option<String>,
}

impl SpeciesHit {
    /// "Pipistrellus pipistrellus", or "Myotis sp." for a genus-only row.
    pub fn scientific(&self) -> String {
        if self.sp.is_empty() {
            format!("{} sp.", self.gen)
        } else {
            format!("{} {}", self.gen, self.sp)
        }
    }

    /// The name in the user's language, else the English name; None when the species
    /// has neither (many plants have only a scientific name).
    pub fn common_name(&self) -> Option<&str> {
        self.local
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| Some(self.en.as_str()).filter(|s| !s.is_empty()))
    }

    /// The name to show first: the name in the user's language, else English, else
    /// the scientific name.
    pub fn display_name(&self) -> String {
        self.local
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| Some(self.en.clone()).filter(|s| !s.is_empty()))
            .unwrap_or_else(|| self.scientific())
    }

    /// The species' Wikipedia article: the stored English title when the server has
    /// one, else Wikipedia's "go" search, which opens the article whose title or
    /// redirect is the scientific name.
    pub fn wikipedia_url(&self) -> String {
        if let Some(title) = self.wiki_en.as_deref().filter(|t| !t.is_empty()) {
            return format!(
                "https://en.wikipedia.org/wiki/{}",
                String::from(js_sys::encode_uri_component(&title.replace(' ', "_")))
            );
        }
        let name = if self.sp.is_empty() {
            self.gen.clone()
        } else {
            format!("{} {}", self.gen, self.sp)
        };
        format!(
            "https://en.wikipedia.org/wiki/Special:Search?go=Go&search={}",
            String::from(js_sys::encode_uri_component(&name))
        )
    }

    /// The species' page on BeastieBot's species site.
    pub fn beastiebot_url(&self) -> String {
        match self.iucn_taxon_id.filter(|id| *id > 0) {
            Some(id) => format!("https://species.pengowray.com/species/{id}"),
            None => {
                let name = if self.sp.is_empty() {
                    self.gen.clone()
                } else {
                    format!("{}_{}", self.gen, self.sp)
                };
                format!(
                    "https://species.pengowray.com/name/{}",
                    String::from(js_sys::encode_uri_component(&name))
                )
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SpeciesPage {
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub cursor: Option<String>,
    pub species: Vec<SpeciesHit>,
    #[serde(default)]
    pub status: BTreeMap<String, String>,
    /// Counts under `near` are summed over whole map cells, so they are close, not exact.
    #[serde(default)]
    pub approx: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RecordingItem {
    /// Origin-prefixed id: "xc:928094", "inat:123/0".
    pub id: String,
    pub source: String,
    pub gen: String,
    pub sp: String,
    #[serde(default)]
    pub en: String,
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub place: String,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lon: Option<f64>,
    /// Distance from the "near" point, only when one was given.
    #[serde(default)]
    pub km: Option<f64>,
    /// The sample rate the recording was made at. For a time-expanded file it is the
    /// file's own rate times the factor, except from servers before 2026-12-04, which
    /// gave the file's own rate when the factor was not in the header: read it with
    /// [`Self::real_smp`].
    #[serde(default)]
    pub smp: Option<u32>,
    /// The file's own rate, when it differs from `smp`: a time-expanded file. Servers
    /// before 2026-12-04 do not send it.
    #[serde(default)]
    pub smp_stored: Option<u32>,
    /// Real time for a file whose header gives the factor (`time_expansion`); otherwise
    /// the file's own length.
    #[serde(default)]
    pub len_s: Option<f64>,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub recordist: String,
    #[serde(default)]
    pub licence: String,
    #[serde(default)]
    pub attribution: Option<String>,
    #[serde(default)]
    pub quality: String,
    #[serde(default)]
    pub demo: bool,
    /// The factor a time-expanded file was slowed down by, from the file's header.
    #[serde(default)]
    pub time_expansion: Option<f64>,
    /// How a bat recording was made, when it is not full spectrum: "time_expansion",
    /// "heterodyne", "frequency_division", "detector_speaker" or "real_time_audible".
    /// None for full spectrum, unknown, other groups, and servers before 2026-12-03.
    #[serde(default)]
    pub method: Option<String>,
    /// The time expansion factor, with `method` "time_expansion", when known.
    #[serde(default)]
    pub te_factor: Option<f64>,
    /// "low" when the method is a guess (from the sound, or a detector model alone).
    #[serde(default)]
    pub method_confidence: Option<String>,
    /// A person talks in at least half of the recording (the server's speech score).
    /// False from servers before 2026-12-04.
    #[serde(default)]
    pub voice: bool,
    /// The type of the audio file, "wav" or "mp3". None when the server does not know, and
    /// from servers before 2026-12-26: read it with [`Self::file_type_text`].
    #[serde(default)]
    pub file_type: Option<String>,
    #[serde(default)]
    pub page_url: String,
    #[serde(default)]
    pub audio_url: String,
    /// "xc": load by XC number; "direct": fetch `audio_url`; "proxy": fetch through
    /// the server; [`AUDIO_VIA_SYNTH`]: made in the app.
    #[serde(default)]
    pub audio_via: String,
    /// What the species is in everyday words, as [`SpeciesHit::kind`].
    #[serde(default)]
    pub kind: Option<String>,
}

/// `audio_via` of an entry that a synthesizer makes in the app
/// (`components/find_recordings/synth.rs`). Never sent by the server.
pub const AUDIO_VIA_SYNTH: &str = "synth";

impl RecordingItem {
    /// Whether the entry is a synthesizer's sound, not a recording.
    pub fn is_synth(&self) -> bool {
        self.audio_via == AUDIO_VIA_SYNTH
    }

    /// "WAV": the server's type, or else the end of the audio's address. None when neither
    /// says, as for Xeno-canto's addresses.
    pub fn file_type_text(&self) -> Option<String> {
        const TYPES: [&str; 8] = ["wav", "mp3", "m4a", "ogg", "flac", "aac", "amr", "webm"];
        let from_address = || {
            let path = self.audio_url.split(['?', '#']).next()?;
            let end = path.rsplit_once('.')?.1.to_ascii_lowercase();
            TYPES.contains(&end.as_str()).then_some(end)
        };
        let known = self.file_type.clone().filter(|t| !t.is_empty());
        known.or_else(from_address).map(|t| t.to_uppercase())
    }

    /// "Myotis daubentonii", or the genus alone.
    pub fn scientific(&self) -> String {
        format!("{} {}", self.gen, self.sp).trim().to_string()
    }

    /// The English name, or None when the recording's species has none.
    pub fn common_name(&self) -> Option<&str> {
        Some(self.en.as_str()).filter(|s| !s.is_empty())
    }

    /// Whether the recording is filed under Xeno-canto's soundscape name, "Sonus
    /// naturalis", and not under a species.
    pub fn is_soundscape_name(&self) -> bool {
        self.gen.eq_ignore_ascii_case("Sonus") && self.sp.eq_ignore_ascii_case("naturalis")
    }

    /// The XC number of an "xc:" recording.
    pub fn xc_number(&self) -> Option<u64> {
        self.id.strip_prefix("xc:")?.parse().ok()
    }

    /// The time expansion factor the file's header gives, as the server read it.
    pub fn header_te(&self) -> Option<f64> {
        self.time_expansion.filter(|f| *f > 1.0)
    }

    /// The time expansion factor of a time-expanded bat recording whose header does not
    /// give one: the server worked it out from the file's rate or the recording's text.
    pub fn estimated_te(&self) -> Option<f64> {
        if self.header_te().is_some() || self.method.as_deref() != Some("time_expansion") {
            return None;
        }
        self.te_factor.filter(|f| f.is_finite() && *f > 1.0)
    }

    /// Whether the server's recording method is a guess (`method_confidence` "low").
    pub fn method_is_guess(&self) -> bool {
        self.method_confidence.as_deref() == Some("low")
    }

    /// The sample rate the recording was made at. A server before 2026-12-04 sent the
    /// file's own rate for a file with an [estimated](Self::estimated_te) factor, and no
    /// `smp_stored`: that rate is multiplied here.
    pub fn real_smp(&self) -> Option<u32> {
        match self.estimated_te() {
            Some(f) if self.smp_stored.is_none() => {
                self.smp.map(|s| (f64::from(s) * f).round() as u32)
            }
            _ => self.smp,
        }
    }

    /// The file's own sample rate.
    pub fn file_smp(&self) -> Option<u32> {
        if self.smp_stored.is_some() {
            return self.smp_stored;
        }
        match self.header_te() {
            Some(te) => self.smp.map(|s| (f64::from(s) / te).round() as u32),
            // From an older server, `smp` is the file's rate.
            None => self.smp,
        }
    }

    /// The rate the preview plays a row at: the file's own rate, except for a file
    /// whose header gives the factor, which the preview treats at real time (as `len_s`
    /// is). So `rate * len_s` is the number of samples either way.
    pub fn preview_smp(&self) -> Option<u32> {
        if self.header_te().is_some() {
            self.smp
        } else {
            self.file_smp()
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RecordingsPage {
    #[serde(default)]
    pub total: u64,
    #[serde(default = "yes")]
    pub total_exact: bool,
    #[serde(default)]
    pub by_source: BTreeMap<String, u64>,
    #[serde(default)]
    pub cursor: Option<String>,
    /// The "near" search stopped after its candidate limit; more recordings may exist
    /// further out.
    #[serde(default)]
    pub truncated: bool,
    pub items: Vec<RecordingItem>,
    #[serde(default)]
    pub status: BTreeMap<String, String>,
    /// With `min_smp`: recordings left out because their source gives no sample rate,
    /// per source, under the other filters.
    #[serde(default)]
    pub no_rate: BTreeMap<String, u64>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct GroupCount {
    pub grp: String,
    pub n: u64,
    #[serde(default)]
    pub species: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct CountryCount {
    pub cc: String,
    pub name: String,
    pub n: u64,
    #[serde(default)]
    pub species: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SourceCount {
    pub source: String,
    pub n: u64,
}

/// Recordings at `min_smp` Hz or more, under the other filters.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RateCount {
    pub min_smp: u32,
    pub n: u64,
    #[serde(default)]
    pub species: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Facets {
    #[serde(default)]
    pub groups: Vec<GroupCount>,
    #[serde(default)]
    pub countries: Vec<CountryCount>,
    #[serde(default)]
    pub sources: Vec<SourceCount>,
    /// Absent from servers without the sample-rate filter and sorting.
    #[serde(default)]
    pub rates: Option<Vec<RateCount>>,
    /// The `sort` values `/search/recordings` takes. Absent from servers before the
    /// source-grade order and the `sources` filter.
    #[serde(default)]
    pub sorts: Option<Vec<String>>,
    /// The server has `/search/random/species` and `/search/random/recording`.
    #[serde(default)]
    pub supports_random: bool,
    #[serde(default)]
    pub status: BTreeMap<String, String>,
}

impl Facets {
    /// Whether the server takes `min_smp` and `sort`.
    pub fn supports_sorting(&self) -> bool {
        self.rates.is_some()
    }

    /// Whether the server takes the `source_grade` sort and the `sources` filter.
    pub fn supports_sources(&self) -> bool {
        self.sorts
            .as_ref()
            .is_some_and(|s| s.iter().any(|x| x == "source_grade"))
    }
}

/// Why a search request gave no result.
#[derive(Clone, Debug, PartialEq)]
pub enum SearchError {
    /// The server has no combined search (an older server: 404), or could not be
    /// reached. The app falls back to the separate Xeno-canto and Commons browsers.
    Unavailable,
    /// The server is still building its index; ask again later.
    Indexing,
    Other(String),
}

impl From<XcError> for SearchError {
    fn from(e: XcError) -> Self {
        match e {
            XcError::Network | XcError::Http { status: 404, .. } => SearchError::Unavailable,
            XcError::Http {
                message: Some(m), ..
            }
            | XcError::Busy(Some(m))
            | XcError::Upstream(Some(m)) => SearchError::Other(m),
            XcError::RateLimited(_) => {
                SearchError::Other("Too many searches. Wait a few seconds.".into())
            }
            other => SearchError::Other(format!("{other:?}")),
        }
    }
}

async fn get<T: for<'de> Deserialize<'de>>(url: &str) -> Result<T, SearchError> {
    get_with(url, false).await
}

/// `fresh`: skip the browser's HTTP cache (`xc_client::server_get_fresh`).
async fn get_with<T: for<'de> Deserialize<'de>>(url: &str, fresh: bool) -> Result<T, SearchError> {
    let reply = if fresh {
        xc_client::server_get_fresh(url).await?
    } else {
        xc_client::server_get(url, false).await?
    };
    match reply {
        ServerReply::Ready(body) => serde_json::from_str(&body)
            .map_err(|e| SearchError::Other(format!("unexpected reply: {e}"))),
        ServerReply::Indexing { .. } => Err(SearchError::Indexing),
    }
}

fn base(path: &str) -> String {
    format!("{}/search/{path}", xc_client::proxy_base())
}

/// The languages for the species' names.
fn push_languages(url: &mut String) {
    let langs = xc_client::names_language().codes();
    if !langs.is_empty() {
        push(url, "lang", &langs.join(","));
    }
}

/// Species matching `q` (any name, any language), or with no `q` the species with
/// recordings under `filter`; most recordings first, or by name.
pub async fn species(
    q: &str,
    filter: &Filter,
    sort: SpeciesSort,
    cursor: Option<&str>,
) -> Result<SpeciesPage, SearchError> {
    let mut url = base("species");
    if !q.trim().is_empty() {
        push(&mut url, "q", q.trim());
    }
    filter.push_params(&mut url);
    if sort == SpeciesSort::Name {
        push(&mut url, "sort", "name");
    }
    push_languages(&mut url);
    if let Some(c) = cursor {
        push(&mut url, "cursor", c);
    }
    get(&url).await
}

/// Recordings under `filter`, of one species when `species` is a key from
/// [`species`]. `fresh`: skip the browser's HTTP cache, for an answer that must show a
/// change on the server (a recording put back in search, or an admin's vote).
pub async fn recordings(
    species: Option<&str>,
    filter: &Filter,
    sort: RecSort,
    cursor: Option<&str>,
    fresh: bool,
) -> Result<RecordingsPage, SearchError> {
    let mut url = base("recordings");
    if let Some(s) = species {
        push(&mut url, "species", s);
    }
    filter.push_params(&mut url);
    if let Some(s) = sort.param() {
        push(&mut url, "sort", s);
    }
    if let Some(c) = cursor {
        push(&mut url, "cursor", c);
    }
    get_with(&url, fresh).await
}

/// The server's random choice among `total` species or recordings; no item when there
/// are none.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RandomPick<T> {
    #[serde(alias = "species")]
    pub item: Option<T>,
    #[serde(default)]
    pub total: u64,
}

/// A random species of those with recordings under `filter`, each with the same chance.
/// Never a genus alone. Only for a server with [`Facets::supports_random`].
pub async fn random_species(filter: &Filter) -> Result<RandomPick<SpeciesHit>, SearchError> {
    let mut url = base("random/species");
    filter.push_params(&mut url);
    push_languages(&mut url);
    get(&url).await
}

/// A random recording of those that [`recordings`] lists for `species` and `filter`,
/// each with the same chance. Only for a server with [`Facets::supports_random`].
pub async fn random_recording(
    species: Option<&str>,
    filter: &Filter,
) -> Result<RandomPick<RecordingItem>, SearchError> {
    let mut url = base("random/recording");
    if let Some(s) = species {
        push(&mut url, "species", s);
    }
    filter.push_params(&mut url);
    get(&url).await
}

#[derive(Deserialize)]
struct CountsReply {
    counts: BTreeMap<String, u64>,
}

/// Recordings of each species key under `filter`, in one request: the counts of the
/// favourite species. Keys the server does not send count as 0.
/// [`SearchError::Unavailable`] from a server older than the request.
pub async fn species_counts(
    keys: &[String],
    filter: &Filter,
) -> Result<BTreeMap<String, u64>, SearchError> {
    let mut url = base("species/counts");
    push(&mut url, "keys", &keys.join(","));
    filter.push_params(&mut url);
    let reply: CountsReply = get(&url).await?;
    Ok(reply.counts)
}

#[derive(Deserialize)]
struct ObservationReply {
    items: Vec<RecordingItem>,
}

/// The recordings of an observation, one per sound file, from the server's index:
/// `site` is `inat`, `obsorg` or `gbif`. Empty when the index does not have it.
/// [`SearchError::Unavailable`] from a server older than the request.
pub async fn observation(site: &str, id: u64) -> Result<Vec<RecordingItem>, SearchError> {
    let url = base(&format!("observation/{site}/{id}"));
    let reply: ObservationReply = get(&url).await?;
    Ok(reply.items)
}

/// Counts per group, country, source and sample rate under `filter`, for the filter
/// menus.
pub async fn facets(filter: &Filter) -> Result<Facets, SearchError> {
    let mut url = base("facets");
    filter.push_params(&mut url);
    get(&url).await
}

// ── Site admin: hiding recordings from the listings ─────────────────────────
//
// The server decides who is an admin, from the Google account behind the access token
// the app already holds for Drive copies (`cloud::google_auth`). The app keeps no list
// of admins.

/// A row of an admin list: a `/search/recordings` item, with the fields of its list.
/// Hidden recordings have who hid them and when; the review lists have the measure
/// they are sorted by. Every extra field may be missing.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AdminItem {
    #[serde(flatten)]
    pub item: RecordingItem,
    #[serde(default)]
    pub hidden_by: String,
    /// Unix seconds.
    #[serde(default)]
    pub hidden_at: i64,
    /// Likely talking: the share (0 to 1) of the clip in which the server's classifier
    /// hears speech.
    #[serde(default)]
    pub speech: Option<f64>,
    /// Silent: the peak and 95th percentile levels, in dB.
    #[serde(default)]
    pub peak_db: Option<f64>,
    #[serde(default)]
    pub p95_db: Option<f64>,
    /// Silent: "none" (every sample is silent), "faint" (faint noise only), "quiet" (very
    /// quiet, servers before 2026-12-04), or None. Other
    /// values from a newer server are kept and not shown.
    #[serde(default)]
    pub level: Option<String>,
}

#[derive(Deserialize)]
struct ItemsReply {
    items: Vec<AdminItem>,
}

/// The lists only site admins see, for finding recordings to hide or to put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdminList {
    /// Recordings hidden from the listings, most recently hidden first.
    Hidden,
    /// Recordings that are mainly a person talking, most speech first.
    Talking,
    /// Recordings that are digital silence or faint noise only, lowest peak first.
    Silent,
}

impl AdminList {
    pub const ALL: [AdminList; 3] = [AdminList::Hidden, AdminList::Talking, AdminList::Silent];

    /// The request path under `/search/`.
    fn path(self) -> &'static str {
        match self {
            AdminList::Hidden => "admin/hidden",
            AdminList::Talking => "admin/review?list=talking",
            AdminList::Silent => "admin/review?list=silent",
        }
    }
}

/// Why an admin request failed.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminError {
    /// No Google sign-in, so no token to send.
    SignedOut,
    /// The server answered 401 or 403: the account is not an admin.
    NotAdmin,
    /// The server has no recording with that id: a 404 with the server's JSON error.
    NotFound,
    /// The server does not have the request's route: a 404 with no JSON error, from a
    /// server older than the action.
    Outdated,
    /// No answer from the server, or no token from the sign-in server.
    Unreachable,
    Other(String),
}

fn admin_error(status: u16, body: &str) -> AdminError {
    match status {
        401 | 403 => AdminError::NotAdmin,
        // The server's own 404s carry `{"error": ...}`; an unknown route has none.
        404 if xc_client::error_body_message(body).is_some() => AdminError::NotFound,
        404 => AdminError::Outdated,
        _ => AdminError::Other(
            xc_client::error_body_message(body).unwrap_or_else(|| format!("HTTP {status}")),
        ),
    }
}

/// `/search/admin/me`'s answer: true only for a 200 that says `"admin": true`. A 404
/// (a server without admin routes) or anything else is not an admin.
fn parse_admin_me(status: u16, body: &str) -> bool {
    #[derive(Deserialize)]
    struct Me {
        #[serde(default)]
        admin: bool,
    }
    status == 200 && serde_json::from_str::<Me>(body).is_ok_and(|m| m.admin)
}

/// An admin list's reply: None when the server has no such list (a 404 from a server
/// older than the list).
fn parse_admin_list(status: u16, body: &str) -> Result<Option<Vec<AdminItem>>, AdminError> {
    match status {
        404 => Ok(None),
        200..=299 => serde_json::from_str::<ItemsReply>(body)
            .map(|l| Some(l.items))
            .map_err(|e| AdminError::Other(format!("unexpected reply: {e}"))),
        _ => Err(admin_error(status, body)),
    }
}

/// Sends an admin request with the Google access token; returns the status and body.
/// A 401 drops the cached token and tries once more with a new one.
async fn admin_send(
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> Result<(u16, String), AdminError> {
    use crate::cloud::{google_auth, http};
    let url = base(path);
    let body = body.map(|b| b.to_string());
    for attempt in 0..2 {
        let token = google_auth::access_token().await.map_err(|e| match e {
            google_auth::TokenError::SignedOut => AdminError::SignedOut,
            google_auth::TokenError::Unreachable => AdminError::Unreachable,
        })?;
        let mut req =
            http::Request::new(method, &url).header("Authorization", format!("Bearer {token}"));
        if let Some(b) = &body {
            req = req
                .header("Content-Type", "application/json")
                .body(b.clone());
        }
        let reply = http::send(req).await.map_err(|_| AdminError::Unreachable)?;
        if reply.status == 401 && attempt == 0 {
            google_auth::forget_token(&token);
            continue;
        }
        return Ok((reply.status, reply.body));
    }
    Err(AdminError::NotAdmin)
}

/// Whether the signed-in account is a site admin. Any failure counts as no.
pub async fn admin_me() -> bool {
    match admin_send("GET", "admin/me", None).await {
        Ok((status, body)) => parse_admin_me(status, &body),
        Err(_) => false,
    }
}

async fn admin_post(path: &str, id: &str) -> Result<(), AdminError> {
    let body = serde_json::json!({ "id": id });
    let (status, body) = admin_send("POST", path, Some(body)).await?;
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(admin_error(status, &body))
    }
}

/// Hides a recording (its origin-prefixed `id`) from the listings. The server's counts
/// catch up a few seconds later.
pub async fn hide(id: &str) -> Result<(), AdminError> {
    admin_post("admin/hide", id).await
}

/// Puts a hidden recording back in the listings.
pub async fn unhide(id: &str) -> Result<(), AdminError> {
    admin_post("admin/unhide", id).await
}

/// Takes a recording off the Likely talking and Silent lists without hiding it, for a
/// score that is a false alarm.
pub async fn dismiss(id: &str) -> Result<(), AdminError> {
    admin_post("admin/review/dismiss", id).await
}

/// Puts a recording taken off the Likely talking and Silent lists back on them.
pub async fn restore(id: &str) -> Result<(), AdminError> {
    admin_post("admin/review/restore", id).await
}

/// The highest vote on a recording; the lowest is this one negative.
pub const MAX_VOTE: i8 = 6;

/// An admins' vote on a recording: points added to its score in the server's `best`
/// order. A recording that is not in the list of votes has 0.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AdminVote {
    pub id: String,
    pub vote: i8,
}

/// `/search/admin/votes`'s reply: None when the server does not have the route (a 404
/// from a server older than it).
fn parse_admin_votes(status: u16, body: &str) -> Result<Option<Vec<AdminVote>>, AdminError> {
    #[derive(Deserialize)]
    struct Reply {
        items: Vec<AdminVote>,
    }
    match status {
        404 => Ok(None),
        200..=299 => serde_json::from_str::<Reply>(body)
            .map(|r| Some(r.items))
            .map_err(|e| AdminError::Other(format!("unexpected reply: {e}"))),
        _ => Err(admin_error(status, body)),
    }
}

/// Every vote. None when the server has no votes.
pub async fn admin_votes() -> Result<Option<Vec<AdminVote>>, AdminError> {
    let (status, body) = admin_send("GET", "admin/votes", None).await?;
    parse_admin_votes(status, &body)
}

/// Sets a recording's vote (0 removes it); returns the vote as the server saved it.
pub async fn admin_vote(id: &str, vote: i8) -> Result<i8, AdminError> {
    #[derive(Deserialize)]
    struct Reply {
        vote: i8,
    }
    let body = serde_json::json!({ "id": id, "vote": vote });
    let (status, body) = admin_send("POST", "admin/vote", Some(body)).await?;
    if !(200..300).contains(&status) {
        return Err(admin_error(status, &body));
    }
    serde_json::from_str::<Reply>(&body)
        .map(|r| r.vote)
        .map_err(|e| AdminError::Other(format!("unexpected reply: {e}")))
}

/// Most recordings the server sends in an admin list.
pub const ADMIN_LIST_MAX: usize = 500;

/// An admin list, in the server's order (at most [`ADMIN_LIST_MAX`]). None when the
/// server does not have the list yet.
pub async fn admin_list(list: AdminList) -> Result<Option<Vec<AdminItem>>, AdminError> {
    let (status, body) = admin_send("GET", list.path(), None).await?;
    parse_admin_list(status, &body)
}

/// `/search/admin/quality`'s answer for one recording: where it sorts among recordings
/// of the same grade, why, and the measurements behind that. A value that was not
/// measured is None.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct QualityTag {
    pub id: String,
    /// "better", "normal", "lower" (a voice over bat calls) or "worse".
    pub tier: String,
    /// For "worse": "talking", "silent", "quiet", "wind", "handling", "clipped",
    /// "low_bit_rate", "low_snr", "low_sample_rate". For "better": "lossless" and
    /// "high_sample_rate" or "high_snr". Keys from a newer server are kept and not shown.
    #[serde(default)]
    pub reasons: Vec<String>,
    /// Container, such as "wav", "flac", "mp3" or "m4a".
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub lossless: Option<bool>,
    /// Hz.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// kbit/s.
    #[serde(default)]
    pub kbps: Option<f64>,
    /// Weighted signal-to-noise ratio in dB; None for ultrasonic recordings.
    #[serde(default)]
    pub wsnr_db: Option<f64>,
    /// Share (0 to 1) of the recording with wind noise.
    #[serde(default)]
    pub wind_share: Option<f64>,
    /// Share (0 to 1) of the recording with handling noise.
    #[serde(default)]
    pub handling_share: Option<f64>,
    #[serde(default)]
    pub clipped: Option<bool>,
    /// The recording method of a bat recording, as [`RecordingItem::method`] but also
    /// "full_spectrum" and "unknown". None for other groups and older servers.
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub te_factor: Option<f64>,
    /// "high", "medium" or "low".
    #[serde(default)]
    pub method_confidence: Option<String>,
    /// What the method was decided from: keys such as "remarks", "het_tuned",
    /// "rate_te_detector" (a detector's time expansion, saved at the real rate).
    #[serde(default)]
    pub method_evidence: Vec<String>,
    /// A bat recording with a person talking over 5 or more detected bat calls, whatever
    /// its tier (tier "lower" when nothing makes it "worse").
    #[serde(default)]
    pub voice_over_calls: bool,
}

/// Most ids one `/search/admin/quality` request may carry.
pub const QUALITY_MAX_IDS: usize = 200;

/// `/search/admin/quality`'s reply: None when the server does not have the route (a
/// 404 from a server older than it). Unmeasured recordings are not in the list.
fn parse_admin_quality(status: u16, body: &str) -> Result<Option<Vec<QualityTag>>, AdminError> {
    #[derive(Deserialize)]
    struct Reply {
        items: Vec<QualityTag>,
    }
    match status {
        404 => Ok(None),
        200..=299 => serde_json::from_str::<Reply>(body)
            .map(|r| Some(r.items))
            .map_err(|e| AdminError::Other(format!("unexpected reply: {e}"))),
        _ => Err(admin_error(status, body)),
    }
}

/// The measured quality of up to [`QUALITY_MAX_IDS`] recordings, for site admins.
/// None when the server does not have the route.
pub async fn admin_quality(ids: &[String]) -> Result<Option<Vec<QualityTag>>, AdminError> {
    let mut path = "admin/quality".to_string();
    push(&mut path, "ids", &ids.join(","));
    let (status, body) = admin_send("GET", &path, None).await?;
    parse_admin_quality(status, &body)
}

/// The English name of an ISO country code: the name the location map shows
/// (`recording_place::country_code`), so the menus and the map agree; else the
/// browser's `Intl.DisplayNames`; else the code itself.
pub fn country_name(code: &str) -> String {
    use wasm_bindgen::JsValue;
    if let Some(name) = crate::recording_place::country_code::name_of_code(code) {
        return name.to_string();
    }
    let name = (|| {
        let intl = js_sys::Reflect::get(&js_sys::global(), &"Intl".into()).ok()?;
        let ctor: js_sys::Function = wasm_bindgen::JsCast::dyn_into(
            js_sys::Reflect::get(&intl, &"DisplayNames".into()).ok()?,
        )
        .ok()?;
        let opts = js_sys::Object::new();
        js_sys::Reflect::set(&opts, &"type".into(), &"region".into()).ok()?;
        let locales = js_sys::Array::of1(&JsValue::from_str("en"));
        let names = js_sys::Reflect::construct(&ctor, &js_sys::Array::of2(&locales, &opts)).ok()?;
        let of: js_sys::Function =
            wasm_bindgen::JsCast::dyn_into(js_sys::Reflect::get(&names, &"of".into()).ok()?)
                .ok()?;
        of.call1(&names, &JsValue::from_str(code)).ok()?.as_string()
    })();
    name.unwrap_or_else(|| code.to_string())
}

/// The short name of a source, for the source column.
pub fn source_label(source: &str) -> &str {
    crate::source_site::SourceSite::name_for_key(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_to_a_tenth_of_a_degree() {
        assert_eq!(round_point(51.5074, -0.1278), (51.5, -0.1));
        assert_eq!(round_point(-33.86, 151.21), (-33.9, 151.2));
    }

    #[test]
    fn parses_contract_shapes() {
        let species: SpeciesPage = serde_json::from_str(
            r#"{"query":"pip","total":1,"cursor":null,"species":[{"key":"t:17317","gen":"Pipistrellus","sp":"pipistrellus","rank":0,"grp":"bats","en":"Common Pipistrelle","local":null,"local_lang":null,"n":0,"sources":{},"iucn_taxon_id":17317,"wikidata":null,"wiki_en":null,"matched":{"name":"pipistrelle","type":"common","language":"en","exact":false}}],"status":{"xc":"ready"},"names":true}"#,
        )
        .unwrap();
        assert_eq!(species.species[0].n, 0);
        assert_eq!(species.species[0].scientific(), "Pipistrellus pipistrellus");

        let facets: Facets = serde_json::from_str(
            r#"{"groups":[],"countries":[],"sources":[],"rates":[{"min_smp":96000,"n":12,"species":3}],"status":{}}"#,
        )
        .unwrap();
        assert!(facets.supports_sorting());
        assert!(!facets.supports_sources());
        let old: Facets = serde_json::from_str(r#"{"groups":[],"status":{}}"#).unwrap();
        assert!(!old.supports_sorting());
        let new: Facets = serde_json::from_str(
            r#"{"groups":[],"rates":[],"sorts":["best","source_grade","newest"],"status":{}}"#,
        )
        .unwrap();
        assert!(new.supports_sources());
        assert!(!new.supports_random);
        let random: Facets = serde_json::from_str(r#"{"supports_random":true}"#).unwrap();
        assert!(random.supports_random);

        let recs: RecordingsPage = serde_json::from_str(
            r#"{"total":1,"total_exact":true,"by_source":{"xc":1},"cursor":null,"truncated":false,"items":[{"id":"xc:928094","source":"xc","gen":"Pipistrellus","sp":"pipistrellus","en":"Common Pipistrelle","cc":"GB","country":"United Kingdom","place":"Kew","lat":51.48,"lon":-0.29,"km":12.3,"smp":384000,"len_s":9.6,"date":"2024-06-01","recordist":"A","licence":"x","attribution":null,"quality":"A","demo":false,"time_expansion":null,"page_url":"p","audio_url":"a","audio_via":"xc"}],"status":{"xc":"ready"}}"#,
        )
        .unwrap();
        assert_eq!(recs.items[0].xc_number(), Some(928094));
        assert!(recs.no_rate.is_empty());
    }

    #[test]
    fn parses_admin_replies() {
        assert!(parse_admin_me(200, r#"{"admin":true}"#));
        assert!(!parse_admin_me(200, r#"{"admin":false}"#));
        assert!(!parse_admin_me(200, "{}"));
        assert!(!parse_admin_me(200, "<html>"));
        // A server without admin routes.
        assert!(!parse_admin_me(404, r#"{"admin":true}"#));
        assert!(!parse_admin_me(403, r#"{"admin":true}"#));

        let hidden = parse_admin_list(
            200,
            r#"{"items":[{"id":"inat:123/0","source":"inat","gen":"Myotis","sp":"","en":"","smp":44100,"quality":"needs_id","audio_url":"a","audio_via":"direct","hidden_by":"someone","hidden_at":1764547200}]}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].item.id, "inat:123/0");
        assert_eq!(hidden[0].item.smp, Some(44100));
        assert_eq!(hidden[0].hidden_by, "someone");
        assert_eq!(hidden[0].hidden_at, 1_764_547_200);
        assert_eq!(hidden[0].speech, None);
        assert_eq!(
            parse_admin_list(200, r#"{"items":[]}"#).unwrap(),
            Some(vec![])
        );
        assert!(parse_admin_list(200, "[]").is_err());
        assert_eq!(parse_admin_list(403, ""), Err(AdminError::NotAdmin));

        assert_eq!(admin_error(403, ""), AdminError::NotAdmin);
        assert_eq!(
            admin_error(404, r#"{"error":"unknown id"}"#),
            AdminError::NotFound
        );
        assert_eq!(
            admin_error(500, r#"{"error":"database locked"}"#),
            AdminError::Other("database locked".into())
        );
        assert_eq!(admin_error(502, ""), AdminError::Other("HTTP 502".into()));
        // axum's answer for a route the server does not have.
        assert_eq!(admin_error(404, ""), AdminError::Outdated);
        assert_eq!(admin_error(404, "Not Found"), AdminError::Outdated);
    }

    #[test]
    fn parses_review_lists() {
        let item = r#""id":"xc:1","source":"xc","gen":"Homo","sp":"sapiens","en":"","audio_url":"a","audio_via":"xc""#;
        let body = format!(
            r#"{{"items":[{{{item},"speech":0.9,"peak_db":-3.4,"p95_db":-17.2,"level":null}},{{{item},"speech":null,"peak_db":null,"p95_db":null,"level":"none"}},{{{item}}},{{{item},"level":"loud"}}]}}"#
        );
        let items = parse_admin_list(200, &body).unwrap().unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].speech, Some(0.9));
        assert_eq!(items[0].peak_db, Some(-3.4));
        assert_eq!(items[0].p95_db, Some(-17.2));
        assert_eq!(items[0].level, None);
        assert_eq!(items[1].speech, None);
        assert_eq!(items[1].level.as_deref(), Some("none"));
        // Missing fields, and a level this app does not know.
        assert_eq!((items[2].speech, items[2].level.clone()), (None, None));
        assert_eq!(items[3].level.as_deref(), Some("loud"));
        // A server older than the review lists.
        assert_eq!(parse_admin_list(404, "Not Found"), Ok(None));
        assert_eq!(AdminList::Talking.path(), "admin/review?list=talking");
    }

    #[test]
    fn parses_quality_tags() {
        let tags = parse_admin_quality(
            200,
            r#"{"items":[{"id":"inat:1/0","tier":"worse","reasons":["wind","low_bit_rate"],"format":"mp3","lossless":false,"sample_rate":44100,"kbps":48.0,"wsnr_db":null,"wind_share":0.67,"handling_share":0.0,"clipped":false},{"id":"inat:2/0","tier":"normal"}]}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].reasons, ["wind", "low_bit_rate"]);
        assert_eq!(tags[0].sample_rate, Some(44100));
        assert_eq!(tags[0].wsnr_db, None);
        assert_eq!((tags[1].format.clone(), tags[1].reasons.len()), (None, 0));
        // A server older than the route.
        assert_eq!(parse_admin_quality(404, "Not Found"), Ok(None));
        assert_eq!(parse_admin_quality(403, ""), Err(AdminError::NotAdmin));
    }

    #[test]
    fn parses_random_picks() {
        let species: RandomPick<SpeciesHit> = serde_json::from_str(
            r#"{"species":{"key":"t:3905","gen":"Carollia","sp":"perspicillata","grp":"bats","n":81},"total":237}"#,
        )
        .unwrap();
        assert_eq!(species.item.unwrap().key, "t:3905");
        assert_eq!(species.total, 237);
        let none: RandomPick<SpeciesHit> =
            serde_json::from_str(r#"{"species":null,"total":0}"#).unwrap();
        assert_eq!(none.item, None);
        let recording: RandomPick<RecordingItem> = serde_json::from_str(
            r#"{"item":{"id":"xc:1","source":"xc","gen":"Homo","sp":"sapiens"},"total":1}"#,
        )
        .unwrap();
        assert_eq!(recording.item.unwrap().id, "xc:1");
    }

    #[test]
    fn parses_votes() {
        let votes = parse_admin_votes(200, r#"{"items":[{"id":"inat:1/0","vote":-2}]}"#)
            .unwrap()
            .unwrap();
        assert_eq!((votes[0].id.as_str(), votes[0].vote), ("inat:1/0", -2));
        assert_eq!(parse_admin_votes(404, "Not Found"), Ok(None));
        assert_eq!(parse_admin_votes(403, ""), Err(AdminError::NotAdmin));
        assert!(parse_admin_votes(200, "[]").is_err());
    }

    #[test]
    fn source_grade_round_trips() {
        assert_eq!(RecSort::SourceGrade.param(), Some("source_grade"));
        assert_eq!(RecSort::from_param("source_grade"), RecSort::SourceGrade);
        assert_eq!(RecSort::SourceGrade.resolved(true), RecSort::SourceGrade);
    }

    #[test]
    fn sorts_resolve_to_what_the_server_applies() {
        assert_eq!(RecSort::Default.resolved(false), RecSort::Best);
        assert_eq!(RecSort::Default.resolved(true), RecSort::Nearest);
        assert_eq!(RecSort::Nearest.resolved(false), RecSort::Best);
        assert_eq!(RecSort::Newest.resolved(true), RecSort::Newest);
        assert_eq!(RecSort::Default.param(), None);
        assert_eq!(RecSort::RateHigh.param(), Some("rate_high"));
    }
}
