//! Load: downloads a result row (or a pasted link, or a demo) and adds it to the
//! library as the current file, then closes the dialog.

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::file_sidebar::{
    fetch_bytes, find_open_demo, load_named_bytes, load_single_demo, DemoEntry,
};
use crate::search_client::{self as search, RecordingItem};
use crate::source_site::{SiteMetadata, SourceSite};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::xc_client::{self, XcSource};

use super::model::{Find, Link};
use super::preview::relay_url;
use super::text::*;

/// Downloads `item` and adds it to the library as the current file.
async fn load_item(state: AppState, item: RecordingItem) -> Result<(), String> {
    let label = if item.en.is_empty() {
        format!("{} {}", item.gen, item.sp)
    } else {
        item.en.clone()
    };
    match item.audio_via.as_str() {
        "xc" => {
            let id = item
                .xc_number()
                .ok_or_else(|| format!("unexpected id {}", item.id))?;
            load_xc(state, id).await
        }
        via => {
            let url = if via == "proxy" {
                relay_url(&xc_client::proxy_base(), &item.id)
            } else {
                item.audio_url.clone()
            };
            let bytes = fetch_bytes(&url).await?;
            let name = file_name(&item);
            let load_id = state.loading_start(&label);
            let site = SourceSite::from_search_key(&item.source);
            // The search server reads a factor from the file's header only.
            // Commons holds one as structured data (P14424), which wins.
            let mut time_expansion = item.time_expansion;
            let mut fields = item_metadata(&item);
            if site == SourceSite::WikimediaCommons {
                let urls = [item.page_url.as_str(), item.audio_url.as_str()];
                if let Some(te) = crate::wikimedia::time_expansion_for_urls(&urls).await {
                    time_expansion = Some(te);
                    fields.push((
                        crate::wikimedia::TIME_EXPANSION_FIELD.to_string(),
                        format!("{} (P14424)", crate::wikimedia::format_factor(te)),
                    ));
                }
            }
            let result = load_named_bytes(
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
            result?;
            select_last_file(state);
            Ok(())
        }
    }
}

/// "Nathusius's Pipistrelle - Pipistrellus nathusii (RBINS).wav": the same shape as
/// Xeno-canto's names, since the sources' own file names are often codes. The
/// extension comes from the file URL; RBINS's ".raw" files are WAV.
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
    let source = search::source_label(&item.source);
    let base = if item.en.is_empty() {
        format!("{sci} ({source})")
    } else {
        format!("{} - {sci} ({source})", item.en)
    };
    format!("{}.{ext}", base.replace(['/', '\\'], "-"))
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

async fn load_xc(state: AppState, id: u64) -> Result<(), String> {
    let src = xc_client::resolve_source(state.is_tauri)
        .await
        .unwrap_or(XcSource::Proxy);
    let rec = xc_client::recording_by_id(&src, id)
        .await
        .map_err(|e| crate::components::xc_browser::error_text(&e, &src))?;
    let dl = xc_client::download(&src, &rec)
        .await
        .map_err(|e| crate::components::xc_browser::error_text(&e, &src))?;
    let load_id = state.loading_start(&dl.filename);
    let result = crate::components::file_sidebar::load_named_bytes_id(
        dl.filename.clone(),
        &dl.bytes,
        Some(SiteMetadata::new(SourceSite::XenoCanto, dl.metadata)),
        dl.hashes,
        None,
        state,
        load_id,
        false,
    )
    .await;
    state.loading_done(load_id);
    let file_id = result?;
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

impl Find {
    /// A result row's Load button.
    pub fn start_load(self, id: String, item: RecordingItem) {
        let (state, loading, error) = (self.state, self.loading, self.error);
        if loading.get_untracked().is_some() {
            return;
        }
        self.stop_preview();
        loading.set(Some(id));
        let name = row_name(&item);
        spawn_local(async move {
            let result = load_item(state, item).await;
            loading.try_set(None);
            match result {
                Ok(()) => self.close(),
                Err(reason) => {
                    log::error!("Find recordings: {name}: {reason}");
                    error.try_set(Some(fill(
                        LOAD_FAILED,
                        &[("name", &name), ("reason", &reason)],
                    )));
                }
            }
        });
    }

    pub fn load_demo(self, entry: DemoEntry) {
        let (state, loading, error) = (self.state, self.loading, self.error);
        if let Some(idx) = find_open_demo(state, &entry.filename) {
            state.library.current_index().set(Some(idx));
            self.close();
            return;
        }
        if loading.get_untracked().is_some() {
            return;
        }
        self.stop_preview();
        loading.set(Some(entry.filename.clone()));
        spawn_local(async move {
            let load_id = state.loading_start(&entry.filename);
            let result = load_single_demo(&entry, state, load_id).await;
            state.loading_done(load_id);
            loading.try_set(None);
            match result {
                Ok(()) => self.close(),
                Err(reason) => {
                    let name = entry.en.clone().unwrap_or_else(|| entry.filename.clone());
                    error.try_set(Some(fill(
                        LOAD_FAILED,
                        &[("name", &name), ("reason", &reason)],
                    )));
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
        if loading.get_untracked().is_some() {
            return;
        }
        self.stop_preview();
        loading.set(Some("link".into()));
        spawn_local(async move {
            let result = match link {
                Link::Xc(id) => load_xc(state, id).await,
                Link::Wikimedia(text) => {
                    crate::wikimedia::load_from_input(state, &text).await;
                    Ok(())
                }
                Link::WikiPage(_) => Ok(()),
                Link::A2o(link) => crate::a2o::load_link(state, &link).await.map(|_| ()),
            };
            loading.try_set(None);
            match result {
                Ok(()) => self.close(),
                Err(reason) => {
                    error.try_set(Some(fill(
                        LOAD_FAILED,
                        &[("name", "the link"), ("reason", &reason)],
                    )));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(file_name(&item), "Myotis (iNaturalist).m4a");
    }
}
