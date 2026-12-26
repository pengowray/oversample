//! Load: downloads a result row (or a pasted link) and adds it to the
//! library as the current file, then closes the dialog.

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::file_sidebar::{load_named_bytes_id, SourceFactor};
use crate::fetch_progress::{self, Progress};
use crate::search_client::{self as search, RecordingItem};
use crate::source_site::{SiteMetadata, SourceSite};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::synth_render::{Render, RenderError};
use crate::xc_client::{self, XcSource};

use super::model::{Find, Link};
use super::preview::relay_url;
use super::preview_download::Fetched;
use super::text::*;

/// What a Load in progress is doing, for its row's button and the status line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum LoadStage {
    /// Downloading. No bytes yet while a Xeno-canto recording's details are fetched,
    /// and none at all in the native app, whose download reports no progress.
    Downloading(Progress),
    /// A synthesizer is making the sound.
    Making,
    /// Downloaded; the file is being decoded.
    Opening,
    /// A pasted Wikimedia Commons or A2O link, which reports no stages, or a
    /// synthesizer's sound that the preview has made already.
    Link,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct LoadStatus {
    /// The row's name ("XC928094, Common Pipistrelle"), or for a pasted link its kind
    /// ("Wikimedia Commons file").
    pub name: String,
    pub stage: LoadStage,
}

/// Why a Load or a preview failed.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Failure {
    /// The server refused for now (HTTP 429), the same for every source: the seconds
    /// it asked to wait, when it said.
    TooMany(Option<u64>),
    /// Oversample's server has reached its download limit for `source` (the source's
    /// name, such as "iNaturalist"), for all users together: the seconds to wait.
    DownloadLimit {
        source: String,
        retry_after: Option<u64>,
    },
    /// A synthesizer could not make the sound, and why.
    Synth(String),
    /// A synthesizer's sound was made but does not open, and why.
    SynthOpen(String),
    /// Anything else, as a reason for the error bar's message.
    Other(String),
}

impl From<String> for Failure {
    fn from(m: String) -> Self {
        Failure::Other(m)
    }
}

impl From<RenderError> for Failure {
    fn from(e: RenderError) -> Self {
        Failure::Synth(match e {
            RenderError::Stopped => "stopped".to_string(),
            RenderError::Failed(reason) => reason,
        })
    }
}

impl From<&str> for Failure {
    fn from(m: &str) -> Self {
        Failure::Other(m.to_string())
    }
}

impl Failure {
    /// A failed download of a recording from `source` ("iNaturalist").
    pub fn fetch(e: fetch_progress::FetchError, source: &str) -> Self {
        match e {
            fetch_progress::FetchError::TooManyRequests(r) => Failure::refused(r, source),
            fetch_progress::FetchError::Failed(m) => Failure::Other(m),
        }
    }

    /// A refusal for now (HTTP 429) of a recording from `source`.
    pub fn refused(r: fetch_progress::Refused, source: &str) -> Self {
        if r.download_limit {
            Failure::DownloadLimit {
                source: source.to_string(),
                retry_after: r.retry_after,
            }
        } else {
            Failure::TooMany(r.retry_after)
        }
    }

    /// A Xeno-canto error, worded for the source as the Xeno-canto browser words it.
    pub fn xc(e: &xc_client::XcError, src: &XcSource) -> Self {
        match e {
            xc_client::XcError::RateLimited(secs) => Failure::TooMany(*secs),
            xc_client::XcError::DownloadLimit(secs) => Failure::DownloadLimit {
                source: SourceSite::XenoCanto.name().to_string(),
                retry_after: *secs,
            },
            xc_client::XcError::Other(m) if m == fetch_progress::STOPPED => {
                Failure::Other(m.clone())
            }
            e => Failure::Other(crate::components::xc_browser::error_text(e, src)),
        }
    }

    /// The error bar's message for a Load of `name` that failed.
    pub fn load_message(&self, name: &str) -> String {
        match self {
            Failure::TooMany(secs) => fill(LOAD_TOO_MANY, &[("retry", &retry_text(*secs))]),
            Failure::DownloadLimit {
                source,
                retry_after,
            } => fill(
                LOAD_DOWNLOAD_LIMIT,
                &[("source", source), ("retry", &retry_text(*retry_after))],
            ),
            Failure::Synth(reason) => fill(SYNTH_FAILED, &[("name", name), ("reason", reason)]),
            Failure::SynthOpen(reason) => {
                crate::components::synth_options::open_failed(name, reason)
            }
            Failure::Other(reason) => fill(LOAD_FAILED, &[("name", name), ("reason", reason)]),
        }
    }
}

/// Moves the dialog's [`LoadStatus`] on as a load goes. Does nothing once the dialog
/// has closed.
#[derive(Clone, Copy)]
struct Reporter {
    status: RwSignal<Option<LoadStatus>>,
}

impl Reporter {
    /// A download callback. The status changes only when its text would: a large file
    /// arrives in thousands of chunks.
    fn on_progress(self) -> impl FnMut(Progress) {
        move |p| {
            let changed = self
                .status
                .try_with_untracked(|s| match s.as_ref().map(|s| s.stage) {
                    Some(LoadStage::Downloading(old)) => {
                        amount_text(old) != amount_text(p) || old.percent() != p.percent()
                    }
                    _ => false,
                })
                .unwrap_or(false);
            if changed {
                self.set(LoadStage::Downloading(p));
            }
        }
    }

    fn set(self, stage: LoadStage) {
        self.status.try_update(|s| {
            if let Some(s) = s {
                s.stage = stage;
            }
        });
    }

    /// The download is done: shows "Opening", and waits long enough for the browser
    /// to draw it (three frames) before the decode, which holds the page until it
    /// ends. A timer rather than `after_next_paint`, whose frame callback never comes
    /// in a hidden tab, which would hold the load until the tab is shown.
    async fn opening(self) {
        self.set(LoadStage::Opening);
        crate::web_util::sleep_ms(50).await;
    }
}

/// Opens the default sound of a synthesizer's line. `fetched` is the sound the preview
/// made, if it is done, and `running` the preview's render, if it is not.
async fn load_synth(
    state: AppState,
    item: RecordingItem,
    rep: Reporter,
    fetched: Option<Fetched>,
    running: Option<Render>,
) -> Result<(), Failure> {
    let sound = match fetched {
        Some(Fetched::Synth(sound)) => {
            rep.set(LoadStage::Link);
            // As in `Reporter::opening`: time to draw the status before the decode.
            crate::web_util::sleep_ms(50).await;
            sound
        }
        _ => super::synth::render_for_load(&item, running).await?,
    };
    let site = SourceSite::from_search_key(&item.source);
    crate::components::synth_options::open_sound(state, site, sound.file_name, &sound.wav)
        .await
        .map_err(Failure::SynthOpen)
}

/// Downloads `item` and adds it to the library as the current file. `fetched` is the
/// file the preview downloaded already, if it did: then nothing is downloaded again.
async fn load_item(
    state: AppState,
    item: RecordingItem,
    rep: Reporter,
    fetched: Option<Fetched>,
) -> Result<(), Failure> {
    let label = if item.en.is_empty() {
        format!("{} {}", item.gen, item.sp)
    } else {
        item.en.clone()
    };
    let factor = LibraryFactor::of(&item);
    match item.audio_via.as_str() {
        "xc" => {
            if let Some(Fetched::Xc { rec, dl }) = fetched {
                rep.opening().await;
                return Ok(open_xc(state, rec, dl, factor).await?);
            }
            let id = item
                .xc_number()
                .ok_or_else(|| format!("unexpected id {}", item.id))?;
            load_xc(state, id, rep, factor).await
        }
        via => {
            let url = if via == "proxy" {
                relay_url(&xc_client::proxy_base(), &item.id)
            } else {
                item.audio_url.clone()
            };
            let bytes = match fetched {
                Some(Fetched::Url { bytes }) => bytes,
                _ => {
                    let mut on_progress = rep.on_progress();
                    fetch_progress::fetch_bytes_checked(&url, &mut |p| {
                        on_progress(p);
                        true
                    })
                    .await
                    .map_err(|e| Failure::fetch(e, search::source_label(&item.source)))?
                }
            };
            rep.opening().await;
            let name = file_name(&item);
            let load_id = state.loading_start(&label);
            let site = SourceSite::from_search_key(&item.source);
            // A factor the search server read from the file's header is stated;
            // one it worked out is used only when the file states none. Commons
            // holds one as structured data (P14424), which wins.
            let mut time_expansion = factor.to_load();
            let mut fields = item_metadata(&item);
            if site == SourceSite::WikimediaCommons {
                let urls = [item.page_url.as_str(), item.audio_url.as_str()];
                if let Some(te) = crate::wikimedia::time_expansion_for_urls(&urls).await {
                    time_expansion = Some(SourceFactor::Stated(te));
                    fields.push((
                        crate::wikimedia::TIME_EXPANSION_FIELD.to_string(),
                        format!("{} (P14424)", crate::wikimedia::format_factor(te)),
                    ));
                }
            }
            let result = load_named_bytes_id(
                name,
                &bytes,
                Some(SiteMetadata::new(site, fields)),
                None,
                time_expansion,
                state,
                load_id,
                false,
            )
            .await;
            state.loading_done(load_id);
            let file_id = result?;
            select_last_file(state);
            factor.suggest(state, file_id);
            Ok(())
        }
    }
}

/// "Nathusius's Pipistrelle - Pipistrellus nathusii (RBINS).wav": the same shape as
/// Xeno-canto's names, since the sources' own file names are often codes. A source
/// with record numbers has the number too: "(iNaturalist 409816529)", see
/// [`record_number`]. The extension comes from the file URL; RBINS's ".raw" files
/// are WAV.
fn file_name(item: &RecordingItem) -> String {
    let path = item.audio_url.split(['?', '#']).next().unwrap_or("");
    let ext = path
        .rsplit('/')
        .next()
        .and_then(|f| f.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| (2..=4).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(|e| if e == "raw" { "wav".to_string() } else { e })
        .unwrap_or_else(|| "wav".to_string());
    let sci = format!("{} {}", item.gen, item.sp).trim().to_string();
    let mut source = search::source_label(&item.source).to_string();
    if let Some(number) = record_number(&item.id) {
        source = format!("{source} {number}");
    }
    let base = if item.en.is_empty() {
        format!("{sci} ({source})")
    } else {
        format!("{} - {sci} ({source})", item.en)
    };
    format!("{}.{ext}", base.replace(['/', '\\'], "-"))
}

/// The source's own number of a recording, from an id such as "inat:409816529/0":
/// "409816529", or "409816529 file 2" for the second sound file of a record. None
/// when the id is not a number, such as RBINS's long codes.
fn record_number(id: &str) -> Option<String> {
    let (_, id) = id.split_once(':')?;
    let (record, file) = id.split_once('/').unwrap_or((id, "0"));
    if record.is_empty() || !record.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // The server counts files from 0.
    Some(match file.parse::<u32>().ok()? {
        0 => record.to_string(),
        n => format!("{record} file {}", n + 1),
    })
}

/// Label/value rows for a recording from a source other than Xeno-canto. The labels
/// match the ones other parts of the app look up (Scientific name, Country,
/// Coordinates, License, Date, URL).
fn item_metadata(item: &RecordingItem) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut add = |label: &str, value: String| {
        if !value.trim().is_empty() {
            rows.push((label.to_string(), value));
        }
    };
    add("Species", item.en.clone());
    add(
        "Scientific name",
        format!("{} {}", item.gen, item.sp).trim().to_string(),
    );
    add("Recordist", item.recordist.clone());
    add("License", item.licence.clone());
    add("Attribution", item.attribution.clone().unwrap_or_default());
    add("Country", item.country.clone());
    add("Location", item.place.clone());
    if let (Some(lat), Some(lon)) = (item.lat, item.lon) {
        add("Coordinates", format!("{lat}, {lon}"));
    }
    add("Date", item.date.clone());
    add("Quality", quality_label(&item.quality));
    add("URL", item.page_url.clone());
    rows
}

/// The time expansion factor of a Recordings library row, and what Load does with it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LibraryFactor {
    None,
    /// The search server read it from the file's header: the file opens corrected.
    Header(f64),
    /// The server worked it out from the file's rate or text: the file opens
    /// corrected unless it states a factor itself.
    Estimated(f64),
    /// The server guessed it: the file opens at its own rate, and the Info panel
    /// offers the correction.
    Guess(f64),
}

impl LibraryFactor {
    fn of(item: &RecordingItem) -> Self {
        match (item.header_te(), item.estimated_te()) {
            (Some(f), _) => LibraryFactor::Header(f),
            (None, Some(f)) if item.method_is_guess() => LibraryFactor::Guess(f),
            (None, Some(f)) => LibraryFactor::Estimated(f),
            (None, None) => LibraryFactor::None,
        }
    }

    /// The factor for the loader.
    fn to_load(self) -> Option<SourceFactor> {
        match self {
            LibraryFactor::Header(f) => Some(SourceFactor::Stated(f)),
            LibraryFactor::Estimated(f) => Some(SourceFactor::Estimated(f)),
            LibraryFactor::Guess(_) | LibraryFactor::None => None,
        }
    }

    /// After the load: a guessed factor is offered in the Info panel of file
    /// `file_id`, unless the file states a factor itself (it then opened corrected).
    fn suggest(self, state: AppState, file_id: u64) {
        let LibraryFactor::Guess(f) = self else {
            return;
        };
        state.library.files().update(|files| {
            if let Some(file) = files.iter_mut().find(|file| file.id == file_id) {
                if file.audio.metadata.declared_time_expansion().is_none() {
                    file.suggested_time_expansion = Some(f);
                }
            }
        });
    }
}

async fn load_xc(
    state: AppState,
    id: u64,
    rep: Reporter,
    factor: LibraryFactor,
) -> Result<(), Failure> {
    let src = xc_client::resolve_source(state.is_tauri)
        .await
        .unwrap_or(XcSource::Proxy);
    let rec = xc_client::recording_by_id(&src, id)
        .await
        .map_err(|e| Failure::xc(&e, &src))?;
    let dl = xc_client::download_with_progress(&src, &rec, &mut rep.on_progress())
        .await
        .map_err(|e| Failure::xc(&e, &src))?;
    rep.opening().await;
    Ok(open_xc(state, rec, dl, factor).await?)
}

/// Adds a downloaded Xeno-canto recording to the library as the current file, with
/// its annotations. `factor` is the Recordings library row's time expansion factor
/// (XC itself gives none).
async fn open_xc(
    state: AppState,
    rec: oversample_ipc::xc::XcRecording,
    dl: xc_client::DownloadedRecording,
    factor: LibraryFactor,
) -> Result<(), String> {
    let load_id = state.loading_start(&dl.filename);
    let result = crate::components::file_sidebar::load_named_bytes_id(
        dl.filename.clone(),
        &dl.bytes,
        Some(SiteMetadata::new(SourceSite::XenoCanto, dl.metadata)),
        dl.hashes,
        factor.to_load(),
        state,
        load_id,
        false,
    )
    .await;
    state.loading_done(load_id);
    let file_id = result?;
    factor.suggest(state, file_id);
    // The recording is found by its id, not as "the last file in the list".
    if let Some(idx) = state.file_idx_for_id(file_id) {
        state.library.current_index().set(Some(idx));
    }
    if let Some(set) = rec.annotation_set {
        crate::annota::attach_xc_set(state, file_id, set);
    }
    Ok(())
}

/// Makes the newest file current; returns the number of files.
fn select_last_file(state: AppState) -> usize {
    let count = state.library.files().with_untracked(|f| f.len());
    if count > 0 {
        state.library.current_index().set(Some(count - 1));
    }
    count
}

/// A row's Load button. While its recording loads it shows how far the load is. On a
/// synthesizer's line it is a secondary button, as Options beside it.
pub(super) fn load_button(f: Find, item: RecordingItem) -> impl IntoView {
    let Find {
        loading,
        load_status,
        ..
    } = f;
    let id = item.id.clone();
    let busy = {
        let id = id.clone();
        Memo::new(move |_| loading.with(|l| l.as_deref() == Some(id.as_str())))
    };
    view! {
        <button
            class="xc-btn xc-btn-small find-rec-load"
            class:secondary=item.is_synth()
            class:busy=move || busy.get()
            disabled=move || loading.get().is_some()
            aria-busy=move || busy.get().then_some("true")
            title=move || busy.get().then(|| load_status.with(|s| s.as_ref().map(status_head))).flatten()
            on:click=move |_| f.start_load(id.clone(), item.clone())
        >
            // Only the loading row reads the status, so a download's progress
            // redraws one button.
            {move || {
                if !busy.get() {
                    return LOAD.into_any();
                }
                match load_status.with(|s| s.as_ref().and_then(load_button_text)) {
                    Some(text) => text.into_any(),
                    None => view! { <span class="find-spinner" aria-hidden="true"></span> }.into_any(),
                }
            }}
        </button>
    }
}

impl Find {
    fn start_status(self, name: String, stage: LoadStage) -> Reporter {
        self.load_status.set(Some(LoadStatus { name, stage }));
        Reporter {
            status: self.load_status,
        }
    }

    /// A result row's Load button.
    pub fn start_load(self, id: String, item: RecordingItem) {
        let (state, loading, error) = (self.state, self.loading, self.error);
        if loading.get_untracked().is_some() {
            return;
        }
        // The preview's download, taken before the preview is closed (which drops it).
        let fetched = super::preview_download::take_for(&id);
        let running = super::synth::take_preview_render(&id);
        self.close_preview();
        loading.set(Some(id));
        let name = row_name(&item);
        let stage = if item.is_synth() {
            LoadStage::Making
        } else {
            LoadStage::Downloading(Progress::new(0, None))
        };
        let rep = self.start_status(name.clone(), stage);
        spawn_local(async move {
            let result = if item.is_synth() {
                load_synth(state, item, rep, fetched, running).await
            } else {
                load_item(state, item, rep, fetched).await
            };
            loading.try_set(None);
            rep.status.try_set(None);
            match result {
                Ok(()) => self.close(),
                Err(failure) => {
                    log::error!("Find recordings: {name}: {failure:?}");
                    error.try_set(Some(failure.load_message(&name)));
                }
            }
        });
    }

    /// The row above the lists when the search box holds a link, or Enter in the box.
    pub fn load_link(self, link: Link) {
        let (state, loading, error) = (self.state, self.loading, self.error);
        if let Link::WikiPage(text) = &link {
            crate::components::wiki_browser::open_with(state, text);
            state.dialogs.find_recordings_open().set(false);
            return;
        }
        // Its recordings are listed in the right pane, each with its own Load.
        if let Link::Observation(obs) = link {
            self.select(super::model::Selected::Observation(obs));
            return;
        }
        if loading.get_untracked().is_some() {
            return;
        }
        self.close_preview();
        loading.set(Some("link".into()));
        let (name, stage) = match &link {
            Link::Xc(n) => (
                format!("XC{n}"),
                LoadStage::Downloading(Progress::new(0, None)),
            ),
            Link::Wikimedia(_) => ("Wikimedia Commons file".to_string(), LoadStage::Link),
            Link::A2o(crate::a2o::A2oLink::Event { .. }) => {
                ("A2O event".to_string(), LoadStage::Link)
            }
            Link::A2o(crate::a2o::A2oLink::Clip { .. }) => {
                ("A2O clip".to_string(), LoadStage::Link)
            }
            Link::WikiPage(_) | Link::Observation(_) => (String::new(), LoadStage::Link),
        };
        let rep = self.start_status(name, stage);
        spawn_local(async move {
            let result = match link {
                Link::Xc(id) => load_xc(state, id, rep, LibraryFactor::None).await,
                Link::Wikimedia(text) => {
                    crate::wikimedia::load_from_input(state, &text).await;
                    Ok(())
                }
                Link::WikiPage(_) | Link::Observation(_) => Ok(()),
                Link::A2o(link) => crate::a2o::load_link(state, &link)
                    .await
                    .map(|_| ())
                    .map_err(Failure::from),
            };
            loading.try_set(None);
            rep.status.try_set(None);
            match result {
                Ok(()) => self.close(),
                Err(failure) => {
                    error.try_set(Some(failure.load_message("the link")));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_factors() {
        let of = |json: &str| LibraryFactor::of(&serde_json::from_str(json).unwrap());
        let base = r#""id":"inat:1/0","source":"inat","gen":"Myotis","sp":"""#;
        assert_eq!(
            of(&format!(
                r#"{{{base},"method":"time_expansion","te_factor":10.0}}"#
            )),
            LibraryFactor::Estimated(10.0)
        );
        assert_eq!(
            of(&format!(
                r#"{{{base},"method":"time_expansion","te_factor":10.0,"method_confidence":"low"}}"#
            )),
            LibraryFactor::Guess(10.0)
        );
        assert_eq!(
            of(&format!(
                r#"{{{base},"method":"time_expansion","te_factor":10.0,"time_expansion":10.0}}"#
            )),
            LibraryFactor::Header(10.0)
        );
        assert_eq!(
            of(&format!(r#"{{{base},"method":"time_expansion"}}"#)),
            LibraryFactor::None
        );
        assert_eq!(
            LibraryFactor::Estimated(10.0).to_load(),
            Some(SourceFactor::Estimated(10.0))
        );
        assert_eq!(LibraryFactor::Guess(10.0).to_load(), None);
        // An estimated factor gives way to one the file states.
        assert_eq!(SourceFactor::Estimated(10.0).to_apply(Some(8.0)), None);
        assert_eq!(SourceFactor::Estimated(10.0).to_apply(None), Some(10.0));
        assert_eq!(SourceFactor::Stated(10.0).to_apply(Some(8.0)), Some(10.0));
    }

    #[test]
    fn readable_file_names() {
        let item: RecordingItem = serde_json::from_str(
            r#"{"id":"rbins:x/0","source":"rbins","gen":"Pipistrellus","sp":"nathusii","en":"Nathusius's Pipistrelle","audio_url":"https://dasa.naturalsciences.be/a/b/2024.raw?x=1"}"#,
        )
        .unwrap();
        assert_eq!(
            file_name(&item),
            "Nathusius's Pipistrelle - Pipistrellus nathusii (RBINS).wav"
        );
        let item: RecordingItem = serde_json::from_str(
            r#"{"id":"inat:1/0","source":"inat","gen":"Myotis","sp":"","en":"","audio_url":"https://static.inaturalist.org/sounds/1.m4a?17"}"#,
        )
        .unwrap();
        assert_eq!(file_name(&item), "Myotis (iNaturalist 1).m4a");
    }

    #[test]
    fn record_numbers() {
        assert_eq!(record_number("inat:409816529/0").unwrap(), "409816529");
        assert_eq!(
            record_number("inat:409816529/1").unwrap(),
            "409816529 file 2"
        );
        assert_eq!(record_number("gbif:4046029173/0").unwrap(), "4046029173");
        assert_eq!(record_number("rbins:760dbb93-a320-4ccc/0"), None);
        assert_eq!(record_number("inat:gbif-5/0"), None);
    }
}
