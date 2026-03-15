use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use leptos::prelude::{GetUntracked, Set, Update};

use crate::annotations::{generate_uuid, now_iso8601, AnnotationSet, FileIdentity};
use crate::state::{AppState, LoadedFile};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BatProjectSharedSettings {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sequence_gap_limit_secs: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BatProjectMergeLogEntry {
    pub when: String,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatProjectFile {
    pub entry_id: String,
    pub annotation_set: AnnotationSet,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub date_override_epoch_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub date_adjust_secs: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sequence_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sequence_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub gap_from_previous_secs: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub track_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub recording_key: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ActiveProjectFileMetadata {
    pub entry_id: String,
    pub file_identity: FileIdentity,
    pub date_override_epoch_ms: Option<f64>,
    pub date_adjust_secs: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatProject {
    pub version: u32,
    pub id: String,
    #[serde(default)]
    pub app_version: String,
    pub created_at: String,
    pub modified_at: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
    #[serde(default)]
    pub shared_settings: BatProjectSharedSettings,
    #[serde(default)]
    pub merge_log: Vec<BatProjectMergeLogEntry>,
    #[serde(default)]
    pub files: Vec<BatProjectFile>,
}

impl BatProject {
    pub fn new(name: Option<String>) -> Self {
        let now = now_iso8601();
        Self {
            version: 1,
            id: generate_uuid(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            created_at: now.clone(),
            modified_at: now,
            name,
            shared_settings: BatProjectSharedSettings {
                sequence_gap_limit_secs: Some(60.0),
            },
            merge_log: Vec::new(),
            files: Vec::new(),
        }
    }

    pub fn touch(&mut self) {
        self.modified_at = now_iso8601();
        self.app_version = env!("CARGO_PKG_VERSION").to_string();
    }
}

impl Default for BatProject {
    fn default() -> Self {
        Self::new(None)
    }
}

fn fallback_identity(file: &LoadedFile) -> FileIdentity {
    file.identity.clone().unwrap_or_else(|| crate::file_identity::identity_layer1(&file.name, 0))
}

fn annotation_set_for_file(file: &LoadedFile, set: Option<&AnnotationSet>) -> AnnotationSet {
    set.cloned().unwrap_or_else(|| AnnotationSet::new_with_metadata(fallback_identity(file), &file.audio))
}

fn source_path_for_file(file: &LoadedFile, set: &AnnotationSet) -> Option<String> {
    set.file_identity.file_path.clone().or_else(|| match file.file_handle.as_ref() {
        Some(crate::audio::streaming_source::FileHandle::TauriPath(path)) => Some(path.clone()),
        _ => None,
    })
}

fn project_file_from_loaded_file(
    state: AppState,
    idx: usize,
    file: &LoadedFile,
    existing_entry_id: Option<String>,
    existing_date_override_epoch_ms: Option<f64>,
    existing_date_adjust_secs: Option<f64>,
) -> BatProjectFile {
    let files = state.files.get_untracked();
    let groups = compute_file_groupings_for_state(state, &files);
    let store = state.annotation_store.get_untracked();
    let set = annotation_set_for_file(
        file,
        store.sets.get(idx).and_then(|entry: &Option<AnnotationSet>| entry.as_ref()),
    );
    let grouping = groups.get(idx).cloned().unwrap_or_default();
    BatProjectFile {
        entry_id: existing_entry_id.unwrap_or_else(generate_uuid),
        annotation_set: set.clone(),
        source_path: source_path_for_file(file, &set),
        date_override_epoch_ms: existing_date_override_epoch_ms,
        date_adjust_secs: existing_date_adjust_secs,
        sequence_family: grouping.sequence.as_ref().map(|s| s.family_key.clone()),
        sequence_index: grouping.sequence.as_ref().map(|s| s.member_index),
        gap_from_previous_secs: grouping.sequence.as_ref().and_then(|s| s.gap_from_previous_secs),
        track_label: grouping.track.as_ref().map(|t| t.label.clone()),
        recording_key: grouping.recording_key.clone(),
    }
}

fn project_file_metadata_from_files(files: &[BatProjectFile]) -> Vec<ActiveProjectFileMetadata> {
    files.iter().map(|file| ActiveProjectFileMetadata {
        entry_id: file.entry_id.clone(),
        file_identity: file.annotation_set.file_identity.clone(),
        date_override_epoch_ms: file.date_override_epoch_ms,
        date_adjust_secs: file.date_adjust_secs,
    }).collect()
}

fn match_project_metadata_by_identity<'a>(
    metadata: &'a [ActiveProjectFileMetadata],
    identity: &FileIdentity,
) -> Option<&'a ActiveProjectFileMetadata> {
    let mut best: Option<(&ActiveProjectFileMetadata, crate::annotations::MatchConfidence)> = None;
    for entry in metadata {
        let confidence = entry.file_identity.match_confidence(identity);
        if confidence > crate::annotations::MatchConfidence::None {
            match best {
                Some((_, best_confidence)) if confidence <= best_confidence => {}
                _ => best = Some((entry, confidence)),
            }
        }
    }
    best.map(|(entry, _)| entry)
}

fn project_files_from_loaded_files(state: AppState) -> Vec<BatProjectFile> {
    let files = state.files.get_untracked();
    files.iter().enumerate().map(|(idx, file)| {
        project_file_from_loaded_file(state, idx, file, None, None, None)
    }).collect()
}

pub fn active_project_metadata_for_file(
    state: AppState,
    file: &LoadedFile,
) -> Option<ActiveProjectFileMetadata> {
    let identity = fallback_identity(file);
    let metadata = state.current_project_file_metadata.get_untracked();
    match_project_metadata_by_identity(&metadata, &identity).cloned()
}

pub fn effective_recording_start_epoch_ms_for_file(
    state: AppState,
    file: &LoadedFile,
) -> Option<f64> {
    let base = file.recording_start_epoch_ms();
    let metadata = active_project_metadata_for_file(state, file);
    if let Some(override_ms) = metadata.as_ref().and_then(|entry| entry.date_override_epoch_ms) {
        return Some(override_ms);
    }
    if let Some(adjust_secs) = metadata.as_ref().and_then(|entry| entry.date_adjust_secs) {
        return base.map(|ms| ms + adjust_secs * 1000.0);
    }
    base
}

pub fn effective_recording_start_info_for_file(
    state: AppState,
    file: &LoadedFile,
) -> Option<(f64, String)> {
    let base = file.recording_start_info();
    let metadata = active_project_metadata_for_file(state, file);
    if let Some(override_ms) = metadata.as_ref().and_then(|entry| entry.date_override_epoch_ms) {
        return Some((override_ms, "File date override from project metadata".to_string()));
    }
    if let Some(adjust_secs) = metadata.as_ref().and_then(|entry| entry.date_adjust_secs) {
        let (base_ms, base_source) = base?;
        return Some((
            base_ms + adjust_secs * 1000.0,
            format!("File date adjustment from project metadata ({adjust_secs:+.1}s) based on {base_source}"),
        ));
    }
    base.map(|(ms, source)| (ms, source.to_string()))
}

pub fn effective_recording_start_times(state: AppState, files: &[LoadedFile]) -> Vec<Option<f64>> {
    files.iter()
        .map(|file| effective_recording_start_epoch_ms_for_file(state, file))
        .collect()
}

pub fn compute_file_groupings_for_state(
    state: AppState,
    files: &[LoadedFile],
) -> Vec<crate::components::file_sidebar::file_groups::FileGrouping> {
    if state.current_project_file_metadata.get_untracked().is_empty()
        && state.current_project_key.get_untracked().is_none()
        && state.current_project_name.get_untracked().is_none()
    {
        return crate::components::file_sidebar::file_groups::compute_file_groupings(files);
    }
    let start_times = effective_recording_start_times(state, files);
    crate::components::file_sidebar::file_groups::compute_file_groupings_with_start_times(files, &start_times)
}

pub fn derive_project_name(state: AppState) -> String {
    let files = state.files.get_untracked();
    if files.is_empty() {
        return format!("Project {}", now_iso8601().replace(':', "-"));
    }
    let groups = compute_file_groupings_for_state(state, &files);
    let mut recording_keys: Vec<String> = groups.iter().filter_map(|g| g.recording_key.clone()).collect();
    recording_keys.sort();
    recording_keys.dedup();
    if recording_keys.len() == 1 {
        return recording_keys.remove(0);
    }
    let first = &files[0];
    if let Some((stem, _ext)) = first.name.rsplit_once('.') {
        stem.to_string()
    } else {
        first.name.clone()
    }
}

pub fn sanitize_project_key(name: &str) -> String {
    let base: String = name.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let trimmed = base.trim_matches('_');
    let safe = if trimmed.is_empty() { "project" } else { trimmed };
    format!("{}.batproj", safe)
}

pub fn active_project_key(state: AppState) -> Option<String> {
    state.current_project_key.get_untracked().or_else(|| {
        state.current_project_name.get_untracked().map(|name| sanitize_project_key(&name))
    })
}

pub fn build_project_snapshot(state: AppState) -> Result<BatProject, String> {
    let files = state.files.get_untracked();
    let has_active_project = active_project_key(state).is_some();
    if files.is_empty() && !has_active_project {
        return Err("No files loaded".to_string());
    }

    let mut project = BatProject::new(state.current_project_name.get_untracked().or_else(|| Some(derive_project_name(state))));
    if let Some(shared) = state.current_project_shared_settings.get_untracked() {
        project.shared_settings = shared;
    }
    project.merge_log = state.current_project_merge_log.get_untracked();
    let active_files = state.current_project_files.get_untracked();
    if active_files.is_empty() {
        project.files = project_files_from_loaded_files(state);
    } else {
        project.files = active_files.iter().map(|project_file| {
            match match_project_file_index(state, project_file)
                .and_then(|idx| files.get(idx).map(|file| (idx, file)))
            {
                Some((idx, file)) => project_file_from_loaded_file(
                    state,
                    idx,
                    file,
                    Some(project_file.entry_id.clone()),
                    project_file.date_override_epoch_ms,
                    project_file.date_adjust_secs,
                ),
                None => project_file.clone(),
            }
        }).collect();
    }

    project.touch();
    Ok(project)
}

pub fn set_active_project(
    state: AppState,
    name: Option<String>,
    key: Option<String>,
    shared_settings: Option<BatProjectSharedSettings>,
    merge_log: Vec<BatProjectMergeLogEntry>,
    project_files: Vec<BatProjectFile>,
) {
    state.current_project_name.set(name);
    state.current_project_key.set(key);
    state.current_project_shared_settings.set(shared_settings);
    state.current_project_merge_log.set(merge_log);
    state.current_project_files.set(project_files.clone());
    state.current_project_file_metadata.set(project_file_metadata_from_files(&project_files));
}

pub fn append_active_project_log(
    state: AppState,
    action: &str,
    source: Option<String>,
    note: Option<String>,
) {
    if state.current_project_name.get_untracked().is_none() && state.current_project_key.get_untracked().is_none() {
        return;
    }
    state.current_project_merge_log.update(|entries| {
        entries.push(BatProjectMergeLogEntry {
            when: now_iso8601(),
            action: action.to_string(),
            source,
            note,
        });
    });
}

fn update_current_file_project_metadata(
    state: AppState,
    mutator: impl FnOnce(&mut ActiveProjectFileMetadata),
) -> Result<(), String> {
    if active_project_key(state).is_none() {
        return Err("No active project".to_string());
    }
    let idx = state.current_file_index.get_untracked().ok_or_else(|| "No file selected".to_string())?;
    let file = state.files.get_untracked()
        .get(idx)
        .cloned()
        .ok_or_else(|| "Current file is no longer loaded".to_string())?;
    let identity = fallback_identity(&file);
    let current_files = state.current_project_files.get_untracked();
    let existing_index = current_files.iter().position(|entry| {
        entry.annotation_set.file_identity.match_confidence(&identity) > crate::annotations::MatchConfidence::None
    });
    state.current_project_files.update(|entries| {
        if let Some(index) = existing_index {
            let entry = &mut entries[index];
            let mut metadata = ActiveProjectFileMetadata {
                entry_id: entry.entry_id.clone(),
                file_identity: entry.annotation_set.file_identity.clone(),
                date_override_epoch_ms: entry.date_override_epoch_ms,
                date_adjust_secs: entry.date_adjust_secs,
            };
            mutator(&mut metadata);
            entry.date_override_epoch_ms = metadata.date_override_epoch_ms;
            entry.date_adjust_secs = metadata.date_adjust_secs;
        } else {
            let mut metadata = ActiveProjectFileMetadata {
                entry_id: generate_uuid(),
                file_identity: identity.clone(),
                date_override_epoch_ms: None,
                date_adjust_secs: None,
            };
            mutator(&mut metadata);
            entries.push(project_file_from_loaded_file(
                state,
                idx,
                &file,
                Some(metadata.entry_id),
                metadata.date_override_epoch_ms,
                metadata.date_adjust_secs,
            ));
        }
    });
    let project_files = state.current_project_files.get_untracked();
    state.current_project_file_metadata.set(project_file_metadata_from_files(&project_files));
    save_active_project_snapshot(state);
    Ok(())
}

pub fn current_file_in_active_project(state: AppState) -> bool {
    let Some(idx) = state.current_file_index.get_untracked() else {
        return false;
    };
    let files = state.files.get_untracked();
    let Some(file) = files.get(idx) else {
        return false;
    };
    let identity = fallback_identity(file);
    state.current_project_files.get_untracked().iter().any(|entry| {
        entry.annotation_set.file_identity.match_confidence(&identity) > crate::annotations::MatchConfidence::None
    })
}

pub fn add_current_file_to_active_project(state: AppState) -> Result<(), String> {
    if active_project_key(state).is_none() {
        return Err("No active project".to_string());
    }
    if current_file_in_active_project(state) {
        return Ok(());
    }
    let idx = state.current_file_index.get_untracked().ok_or_else(|| "No file selected".to_string())?;
    let files = state.files.get_untracked();
    let file = files.get(idx).ok_or_else(|| "Current file is no longer loaded".to_string())?;
    state.current_project_files.update(|entries| {
        entries.push(project_file_from_loaded_file(state, idx, file, None, None, None));
    });
    let project_files = state.current_project_files.get_untracked();
    state.current_project_file_metadata.set(project_file_metadata_from_files(&project_files));
    append_active_project_log(
        state,
        "project-file-added",
        None,
        Some(format!("Added {} to the active project", file.name)),
    );
    save_active_project_snapshot(state);
    Ok(())
}

pub fn remove_current_file_from_active_project(state: AppState) -> Result<(), String> {
    if active_project_key(state).is_none() {
        return Err("No active project".to_string());
    }
    let idx = state.current_file_index.get_untracked().ok_or_else(|| "No file selected".to_string())?;
    let files = state.files.get_untracked();
    let file = files.get(idx).ok_or_else(|| "Current file is no longer loaded".to_string())?;
    let identity = fallback_identity(file);
    state.current_project_files.update(|entries| {
        entries.retain(|entry| {
            entry.annotation_set.file_identity.match_confidence(&identity) == crate::annotations::MatchConfidence::None
        });
    });
    let project_files = state.current_project_files.get_untracked();
    state.current_project_file_metadata.set(project_file_metadata_from_files(&project_files));
    append_active_project_log(
        state,
        "project-file-removed",
        None,
        Some(format!("Removed {} from the active project", file.name)),
    );
    save_active_project_snapshot(state);
    Ok(())
}

pub fn set_current_file_date_override(state: AppState, value: Option<f64>) -> Result<(), String> {
    update_current_file_project_metadata(state, |entry| {
        entry.date_override_epoch_ms = value;
    })
}

pub fn set_current_file_date_adjust_secs(state: AppState, value: Option<f64>) -> Result<(), String> {
    update_current_file_project_metadata(state, |entry| {
        entry.date_adjust_secs = value;
    })
}

pub fn clear_current_file_date_settings(state: AppState) -> Result<(), String> {
    update_current_file_project_metadata(state, |entry| {
        entry.date_override_epoch_ms = None;
        entry.date_adjust_secs = None;
    })
}

async fn persist_project_yaml(state: AppState, project_key: String, yaml: String) -> Result<(), String> {
    if state.is_tauri {
        crate::tauri_bridge::write_central_project(&project_key, &yaml).await
    } else {
        crate::opfs::save_project_to_opfs(&project_key, &yaml).await
    }
}

async fn load_project_yaml(state: AppState, project_key: &str) -> Result<Option<String>, String> {
    if state.is_tauri {
        crate::tauri_bridge::read_central_project(project_key).await
    } else {
        crate::opfs::load_project_from_opfs(project_key).await
    }
}

fn match_project_file_by_identity<'a>(project: &'a BatProject, identity: &FileIdentity) -> Option<&'a BatProjectFile> {
    let mut best: Option<(&BatProjectFile, crate::annotations::MatchConfidence)> = None;
    for project_file in &project.files {
        let confidence = project_file.annotation_set.file_identity.match_confidence(identity);
        if confidence > crate::annotations::MatchConfidence::None {
            match best {
                Some((_, best_confidence)) if confidence <= best_confidence => {}
                _ => best = Some((project_file, confidence)),
            }
        }
    }
    best.map(|(project_file, _)| project_file)
}

pub async fn find_related_projects_for_identity(
    state: AppState,
    identity: &FileIdentity,
) -> Result<Vec<String>, String> {
    let mut related = if state.is_tauri {
        crate::tauri_bridge::find_projects_for_file(&identity.filename, identity.file_path.as_deref()).await?
    } else {
        let mut matches = Vec::new();
        for project_key in crate::opfs::list_projects_from_opfs().await? {
            let Some(yaml) = load_project_yaml(state, &project_key).await? else {
                continue;
            };
            match yaml_serde::from_str::<BatProject>(&yaml) {
                Ok(project) => {
                    if match_project_file_by_identity(&project, identity).is_some() {
                        matches.push(project_key);
                    }
                }
                Err(e) => log::warn!("Project parse error during OPFS lookup for {project_key}: {e}"),
            }
        }
        matches
    };

    related.sort();
    related.dedup();
    Ok(related)
}

pub async fn load_annotations_from_active_project(
    state: AppState,
    file_idx: usize,
    identity: FileIdentity,
) -> Result<bool, String> {
    use leptos::prelude::GetUntracked;

    let Some(project_key) = active_project_key(state) else {
        return Ok(false);
    };

    let Some(yaml) = load_project_yaml(state, &project_key).await? else {
        return Ok(false);
    };

    let project = yaml_serde::from_str::<BatProject>(&yaml)
        .map_err(|e| format!("Project parse error for {project_key}: {e}"))?;

    let Some(project_file) = match_project_file_by_identity(&project, &identity) else {
        return Ok(false);
    };

    let already_has = state.annotation_store.get_untracked()
        .sets.get(file_idx)
        .and_then(|s| s.as_ref())
        .is_some();
    if !already_has {
        crate::opfs::apply_loaded_annotation_set(state, file_idx, project_file.annotation_set.clone());
        if state.current_project_name.get_untracked().is_none() || state.current_project_shared_settings.get_untracked().is_none() {
            set_active_project(
                state,
                project.name.clone(),
                Some(project_key),
                Some(project.shared_settings.clone()),
                project.merge_log.clone(),
                project.files.clone(),
            );
        }
    }

    Ok(true)
}

pub fn save_active_project_snapshot(state: AppState) {
    let Some(project_key) = active_project_key(state) else { return };
    let Ok(project) = build_project_snapshot(state) else { return };
    let Ok(yaml) = yaml_serde::to_string(&project) else { return };
    wasm_bindgen_futures::spawn_local(async move {
        if let Err(e) = persist_project_yaml(state, project_key, yaml).await {
            log::warn!("Failed to save project: {e}");
        }
    });
}

fn loaded_annotation_sets(state: AppState) -> Vec<AnnotationSet> {
    let files = state.files.get_untracked();
    let store = state.annotation_store.get_untracked();
    files.iter().enumerate().map(|(idx, file)| {
        annotation_set_for_file(
            file,
            store.sets.get(idx).and_then(|entry: &Option<AnnotationSet>| entry.as_ref()),
        )
    }).collect()
}

fn central_annotation_key(identity: &FileIdentity) -> String {
    crate::opfs::opfs_key(identity)
        .trim_end_matches(".batm")
        .to_string()
}

async fn write_annotation_set_to_sidecar(state: AppState, set: &AnnotationSet) -> Result<(), String> {
    let yaml = yaml_serde::to_string(set).map_err(|e| format!("Serialize error: {e}"))?;
    if state.is_tauri {
        if let Some(path) = set.file_identity.file_path.as_deref() {
            crate::tauri_bridge::write_sidecar(path, &yaml).await
        } else {
            crate::tauri_bridge::write_central_annotations(&central_annotation_key(&set.file_identity), &yaml).await
        }
    } else {
        crate::opfs::opfs_save(&crate::opfs::opfs_key(&set.file_identity), &yaml).await
    }
}

async fn delete_annotation_sidecars_for_identity(state: AppState, identity: &FileIdentity) -> Result<(), String> {
    if state.is_tauri {
        if let Some(path) = identity.file_path.as_deref() {
            crate::tauri_bridge::delete_sidecar(path).await?;
        }
        crate::tauri_bridge::delete_central_annotations(&central_annotation_key(identity)).await?;
        return Ok(());
    }

    let mut keys = vec![crate::opfs::opfs_key(identity)];
    if identity.spot_hash_b3.is_some() {
        if let Some(ref legacy) = identity.legacy_spot_hash {
            let legacy_key = format!("{}.batm", legacy);
            if !keys.contains(&legacy_key) {
                keys.push(legacy_key);
            }
        }
    }
    let fallback = format!(
        "{}_{}.batm",
        identity.filename.chars()
            .map(|c| if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
            .collect::<String>(),
        identity.file_size
    );
    if !keys.contains(&fallback) {
        keys.push(fallback);
    }
    for key in keys {
        if let Err(e) = crate::opfs::opfs_delete(&key).await {
            log::debug!("Ignoring OPFS sidecar delete error for {key}: {e}");
        }
    }
    Ok(())
}

pub fn extract_project_sidecars(state: AppState) {
    if active_project_key(state).is_none() {
        state.show_error_toast("No active project");
        return;
    }
    let sets = loaded_annotation_sets(state);
    if sets.is_empty() {
        state.show_error_toast("No loaded files to extract");
        return;
    }

    wasm_bindgen_futures::spawn_local(async move {
        let mut exported = 0usize;
        for set in &sets {
            match write_annotation_set_to_sidecar(state, set).await {
                Ok(()) => exported += 1,
                Err(e) => log::warn!("Failed to extract sidecar for {}: {e}", set.file_identity.filename),
            }
        }
        if exported == 0 {
            state.show_error_toast("No sidecars were extracted");
            return;
        }
        append_active_project_log(
            state,
            "batm-extracted",
            None,
            Some(format!("Extracted standalone .batm sidecars for {exported} loaded files")),
        );
        state.show_info_toast(format!("Extracted .batm sidecars for {exported} loaded files"));
    });
}

pub fn delete_project_sidecars(state: AppState) {
    if active_project_key(state).is_none() {
        state.show_error_toast("No active project");
        return;
    }
    let identities: Vec<FileIdentity> = loaded_annotation_sets(state)
        .into_iter()
        .map(|set| set.file_identity)
        .collect();
    if identities.is_empty() {
        state.show_error_toast("No loaded files to clean up");
        return;
    }

    wasm_bindgen_futures::spawn_local(async move {
        let mut deleted = 0usize;
        for identity in &identities {
            match delete_annotation_sidecars_for_identity(state, identity).await {
                Ok(()) => deleted += 1,
                Err(e) => log::warn!("Failed to delete sidecar for {}: {e}", identity.filename),
            }
        }
        if deleted == 0 {
            state.show_error_toast("No standalone .batm sidecars were deleted");
            return;
        }
        append_active_project_log(
            state,
            "batm-deleted",
            None,
            Some(format!("Deleted standalone .batm sidecars for {deleted} loaded files")),
        );
        state.show_info_toast(format!("Deleted standalone .batm sidecars for {deleted} loaded files"));
    });
}

pub fn start_project_from_loaded_files(state: AppState) {
    if state.files.get_untracked().len() < 2 {
        state.show_error_toast("Load at least two files to start a project");
        return;
    }
    let name = derive_project_name(state);
    let key = sanitize_project_key(&name);
    set_active_project(
        state,
        Some(name.clone()),
        Some(key),
        Some(BatProjectSharedSettings {
            sequence_gap_limit_secs: Some(60.0),
        }),
        vec![BatProjectMergeLogEntry {
            when: now_iso8601(),
            action: "project-created".to_string(),
            source: None,
            note: Some("Created from currently loaded files".to_string()),
        }],
        project_files_from_loaded_files(state),
    );
    save_active_project_snapshot(state);
    state.show_info_toast(format!("Project started: {name}"));
}

pub fn export_project(state: AppState) {
    let mut project = match build_project_snapshot(state) {
        Ok(project) => project,
        Err(e) => {
            state.show_error_toast(e);
            return;
        }
    };
    if project.name.is_none() {
        project.name = Some(derive_project_name(state));
    }

    let yaml = match yaml_serde::to_string(&project) {
        Ok(y) => y,
        Err(e) => {
            state.show_error_toast(format!("Serialize error: {e}"));
            return;
        }
    };

    let arr = js_sys::Array::of1(&wasm_bindgen::JsValue::from_str(&yaml));
    let Ok(blob) = web_sys::Blob::new_with_str_sequence(&arr) else { return };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else { return };

    let doc = web_sys::window().unwrap().document().unwrap();
    let a: web_sys::HtmlAnchorElement = doc.create_element("a").unwrap().unchecked_into();
    a.set_href(&url);
    let base_name = project.name.clone().unwrap_or_else(|| "project".to_string());
    a.set_download(&sanitize_project_key(&base_name));
    a.click();
    let _ = web_sys::Url::revoke_object_url(&url);

    state.show_info_toast("Project exported");
}

fn match_project_file_index(state: AppState, project_file: &BatProjectFile) -> Option<usize> {
    let files = state.files.get_untracked();
    let target = &project_file.annotation_set.file_identity;
    let mut best: Option<(usize, crate::annotations::MatchConfidence)> = None;
    for (idx, file) in files.iter().enumerate() {
        let Some(ref identity) = file.identity else { continue };
        let confidence = identity.match_confidence(target);
        if confidence > crate::annotations::MatchConfidence::None {
            match best {
                Some((_, best_conf)) if confidence <= best_conf => {}
                _ => best = Some((idx, confidence)),
            }
        }
    }
    best.map(|(idx, _)| idx).or_else(|| files.iter().position(|file| file.name == target.filename))
}

async fn load_missing_tauri_project_member(state: AppState, project_file: &BatProjectFile) -> Result<(), String> {
    let Some(path) = project_file.source_path.clone() else {
        return Err(format!("{} has no saved source path", project_file.annotation_set.file_identity.filename));
    };

    let filename = project_file.annotation_set.file_identity.filename.clone();
    let load_id = state.loading_start(&filename);
    let bytes = match crate::tauri_bridge::read_native_file_bytes(&path).await {
        Ok(bytes) => bytes,
        Err(e) => {
            state.loading_done(load_id);
            return Err(e);
        }
    };

    let result = crate::components::file_sidebar::load_named_bytes(filename.clone(), &bytes, None, state, load_id).await;
    state.loading_done(load_id);
    result?;

    let new_idx = state.files.get_untracked().len().saturating_sub(1);
    state.files.update(|files| {
        if let Some(file) = files.get_mut(new_idx) {
            file.file_handle = Some(crate::audio::streaming_source::FileHandle::TauriPath(path.clone()));
            if let Some(ref mut id) = file.identity {
                id.file_path = Some(path.clone());
            }
        }
    });

    Ok(())
}

pub fn open_active_project_member(state: AppState, entry_id: String) {
    let Some(project_file) = state.current_project_files.get_untracked()
        .into_iter()
        .find(|entry| entry.entry_id == entry_id) else {
        state.show_error_toast("Project member not found");
        return;
    };

    if let Some(idx) = match_project_file_index(state, &project_file) {
        state.current_file_index.set(Some(idx));
        return;
    }

    if !state.is_tauri {
        state.show_info_toast("Closed project members can only be reopened automatically in Tauri");
        return;
    }

    if project_file.source_path.is_none() {
        state.show_error_toast(format!(
            "{} has no saved source path",
            project_file.annotation_set.file_identity.filename
        ));
        return;
    }

    wasm_bindgen_futures::spawn_local(async move {
        let filename = project_file.annotation_set.file_identity.filename.clone();
        match load_missing_tauri_project_member(state, &project_file).await {
            Ok(()) => {
                if let Some(idx) = match_project_file_index(state, &project_file) {
                    state.current_file_index.set(Some(idx));
                }
                state.show_info_toast(format!("Opened {filename}"));
            }
            Err(e) => {
                state.show_error_toast(format!("Could not open {filename}: {e}"));
            }
        }
    });
}

pub fn import_project_with_rehydration(state: AppState, project: BatProject, project_key: Option<String>) {
    if state.is_tauri {
        wasm_bindgen_futures::spawn_local(async move {
            let mut unresolved = Vec::new();
            for project_file in &project.files {
                if match_project_file_index(state, project_file).is_none() {
                    if let Err(e) = load_missing_tauri_project_member(state, project_file).await {
                        unresolved.push(format!("{} ({e})", project_file.annotation_set.file_identity.filename));
                    }
                }
            }
            apply_imported_project(state, project, project_key, unresolved);
        });
    } else {
        let unresolved: Vec<String> = project.files.iter()
            .filter(|project_file| match_project_file_index(state, project_file).is_none())
            .map(|project_file| project_file.annotation_set.file_identity.filename.clone())
            .collect();
        apply_imported_project(state, project, project_key, unresolved);
    }
}

pub fn apply_imported_project(
    state: AppState,
    mut project: BatProject,
    project_key: Option<String>,
    unresolved: Vec<String>,
) {
    let mut matched = 0usize;
    for project_file in &project.files {
        if let Some(idx) = match_project_file_index(state, project_file) {
            matched += 1;
            state.annotation_store.update(|store| {
                store.ensure_len(idx + 1);
                store.sets[idx] = Some(project_file.annotation_set.clone());
            });
        }
    }

    project.touch();
    set_active_project(
        state,
        project.name.clone(),
        project_key,
        Some(project.shared_settings.clone()),
        project.merge_log.clone(),
        project.files.clone(),
    );
    save_active_project_snapshot(state);

    let total = project.files.len();
    if matched == 0 {
        state.show_error_toast("Project imported, but none of its files match the currently loaded audio");
    } else if !unresolved.is_empty() {
        state.show_info_toast(format!(
            "Project imported for {matched}/{total} files; unresolved: {}",
            unresolved.join(", ")
        ));
    } else if matched < total {
        state.show_info_toast(format!("Project imported for {matched}/{total} loaded files"));
    } else {
        state.show_info_toast("Project imported");
    }
}

pub fn import_project(state: AppState) {
    let doc = web_sys::window().unwrap().document().unwrap();
    let input: web_sys::HtmlInputElement = doc.create_element("input").unwrap().unchecked_into();
    input.set_type("file");
    input.set_attribute("accept", ".batproj,.yaml,.yml").unwrap();

    let on_change = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
        let target: web_sys::HtmlInputElement = ev.target().unwrap().unchecked_into();
        let Some(file_list) = target.files() else { return };
        let Some(file) = file_list.get(0) else { return };
        let file_name = file.name();

        let reader = web_sys::FileReader::new().unwrap();
        let reader_clone = reader.clone();
        let on_load = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
            let result = reader_clone.result().unwrap();
            let text = result.as_string().unwrap_or_default();
            match yaml_serde::from_str::<BatProject>(&text) {
                Ok(project) => import_project_with_rehydration(state, project, Some(file_name.clone())),
                Err(e) => state.show_error_toast(format!("Project import error: {e}")),
            }
        });
        reader.set_onload(Some(on_load.as_ref().unchecked_ref()));
        on_load.forget();
        reader.read_as_text(&file).unwrap();
    });
    input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    on_change.forget();
    input.click();
}

pub fn open_saved_project(state: AppState, project_key: String) {
    wasm_bindgen_futures::spawn_local(async move {
        match load_project_yaml(state, &project_key).await {
            Ok(Some(text)) => match yaml_serde::from_str::<BatProject>(&text) {
                Ok(project) => import_project_with_rehydration(state, project, Some(project_key)),
                Err(e) => state.show_error_toast(format!("Project parse error: {e}")),
            },
            Ok(None) => state.show_error_toast("Saved project not found"),
            Err(e) => state.show_error_toast(format!("Open project error: {e}")),
        }
    });
}