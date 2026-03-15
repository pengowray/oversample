use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemWritableFileStream, WritableStream};

const OPFS_DIR: &str = "batmonic-annotations";
const OPFS_PROJECTS_DIR: &str = "batmonic-projects";

/// Get the OPFS batmonic-annotations directory, creating it if needed.
async fn get_opfs_subdir(dir_name: &str) -> Result<FileSystemDirectoryHandle, String> {
    let window = web_sys::window().ok_or("no window")?;
    let navigator = window.navigator();
    let storage = navigator.storage();
    let root: FileSystemDirectoryHandle = JsFuture::from(storage.get_directory())
        .await
        .map_err(|e| format!("OPFS root: {e:?}"))?
        .unchecked_into();

    let opts = web_sys::FileSystemGetDirectoryOptions::new();
    opts.set_create(true);
    let dir: FileSystemDirectoryHandle =
        JsFuture::from(root.get_directory_handle_with_options(dir_name, &opts))
            .await
            .map_err(|e| format!("OPFS dir: {e:?}"))?
            .unchecked_into();
    Ok(dir)
}

async fn get_opfs_dir() -> Result<FileSystemDirectoryHandle, String> {
    get_opfs_subdir(OPFS_DIR).await
}

async fn get_opfs_projects_dir() -> Result<FileSystemDirectoryHandle, String> {
    get_opfs_subdir(OPFS_PROJECTS_DIR).await
}

/// Build a storage key for a file. Uses spot_hash_b3 if available, else legacy_spot_hash, else filename+size.
pub fn opfs_key(identity: &crate::annotations::FileIdentity) -> String {
    if let Some(ref hash) = identity.spot_hash_b3 {
        format!("b3_{}.batm", hash)
    } else if let Some(ref hash) = identity.legacy_spot_hash {
        format!("{}.batm", hash)
    } else {
        opfs_fallback_key(&identity.filename, identity.file_size)
    }
}

/// Build the filename+size fallback key.
fn opfs_fallback_key(filename: &str, file_size: u64) -> String {
    let safe_name: String = filename.chars()
        .map(|c| if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    format!("{}_{}.batm", safe_name, file_size)
}

/// Save annotation YAML to OPFS.
pub async fn opfs_save(key: &str, yaml: &str) -> Result<(), String> {
    let dir = get_opfs_dir().await?;

    let opts = web_sys::FileSystemGetFileOptions::new();
    opts.set_create(true);
    let file_handle: FileSystemFileHandle =
        JsFuture::from(dir.get_file_handle_with_options(key, &opts))
            .await
            .map_err(|e| format!("OPFS get file: {e:?}"))?
            .unchecked_into();

    let writable: FileSystemWritableFileStream =
        JsFuture::from(file_handle.create_writable())
            .await
            .map_err(|e| format!("OPFS create writable: {e:?}"))?
            .unchecked_into();

    JsFuture::from(
        writable.write_with_str(yaml).map_err(|e| format!("OPFS write: {e:?}"))?,
    )
    .await
    .map_err(|e| format!("OPFS write await: {e:?}"))?;

    let ws: &WritableStream = writable.unchecked_ref();
    JsFuture::from(ws.close())
        .await
        .map_err(|e| format!("OPFS close: {e:?}"))?;

    Ok(())
}

pub async fn save_project_to_opfs(key: &str, yaml: &str) -> Result<(), String> {
    let dir = get_opfs_projects_dir().await?;

    let opts = web_sys::FileSystemGetFileOptions::new();
    opts.set_create(true);
    let file_handle: FileSystemFileHandle =
        JsFuture::from(dir.get_file_handle_with_options(key, &opts))
            .await
            .map_err(|e| format!("OPFS get project file: {e:?}"))?
            .unchecked_into();

    let writable: FileSystemWritableFileStream =
        JsFuture::from(file_handle.create_writable())
            .await
            .map_err(|e| format!("OPFS create project writable: {e:?}"))?
            .unchecked_into();

    JsFuture::from(
        writable.write_with_str(yaml).map_err(|e| format!("OPFS project write: {e:?}"))?,
    )
    .await
    .map_err(|e| format!("OPFS project write await: {e:?}"))?;

    let ws: &WritableStream = writable.unchecked_ref();
    JsFuture::from(ws.close())
        .await
        .map_err(|e| format!("OPFS project close: {e:?}"))?;

    Ok(())
}

pub async fn load_project_from_opfs(key: &str) -> Result<Option<String>, String> {
    let dir = get_opfs_projects_dir().await?;

    let file_handle_result = JsFuture::from(dir.get_file_handle(key)).await;
    let file_handle: FileSystemFileHandle = match file_handle_result {
        Ok(h) => h.unchecked_into(),
        Err(_) => return Ok(None),
    };

    let file: web_sys::File = JsFuture::from(file_handle.get_file())
        .await
        .map_err(|e| format!("OPFS get project file: {e:?}"))?
        .unchecked_into();

    let text = JsFuture::from(file.text())
        .await
        .map_err(|e| format!("OPFS read project text: {e:?}"))?;

    Ok(text.as_string())
}

pub async fn list_projects_from_opfs() -> Result<Vec<String>, String> {
    let dir = get_opfs_projects_dir().await?;
    let dir_js = wasm_bindgen::JsValue::from(dir.clone());
    let keys_fn = js_sys::Reflect::get(&dir_js, &wasm_bindgen::JsValue::from_str("keys"))
        .map_err(|e| format!("OPFS keys lookup: {e:?}"))?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| "OPFS keys is not a function".to_string())?;
    let iterator = keys_fn
        .call0(&dir_js)
        .map_err(|e| format!("OPFS keys call: {e:?}"))?;
    let next_fn = js_sys::Reflect::get(&iterator, &wasm_bindgen::JsValue::from_str("next"))
        .map_err(|e| format!("OPFS iterator next lookup: {e:?}"))?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| "OPFS iterator next is not a function".to_string())?;

    let mut keys = Vec::new();
    loop {
        let promise = next_fn
            .call0(&iterator)
            .map_err(|e| format!("OPFS iterator next call: {e:?}"))?
            .dyn_into::<js_sys::Promise>()
            .map_err(|_| "OPFS iterator next did not return a Promise".to_string())?;
        let step = JsFuture::from(promise)
            .await
            .map_err(|e| format!("OPFS iterator next await: {e:?}"))?;
        let done = js_sys::Reflect::get(&step, &wasm_bindgen::JsValue::from_str("done"))
            .map_err(|e| format!("OPFS iterator done read: {e:?}"))?
            .as_bool()
            .unwrap_or(false);
        if done {
            break;
        }
        let value = js_sys::Reflect::get(&step, &wasm_bindgen::JsValue::from_str("value"))
            .map_err(|e| format!("OPFS iterator value read: {e:?}"))?;
        if let Some(key) = value.as_string() {
            keys.push(key);
        }
    }

    keys.sort();
    Ok(keys)
}

pub async fn opfs_delete(key: &str) -> Result<(), String> {
    let dir = get_opfs_dir().await?;
    let dir_js = wasm_bindgen::JsValue::from(dir);
    let remove_fn = js_sys::Reflect::get(&dir_js, &wasm_bindgen::JsValue::from_str("removeEntry"))
        .map_err(|e| format!("OPFS removeEntry lookup: {e:?}"))?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| "OPFS removeEntry is not a function".to_string())?;
    let promise = remove_fn
        .call1(&dir_js, &wasm_bindgen::JsValue::from_str(key))
        .map_err(|e| format!("OPFS removeEntry call: {e:?}"))?
        .dyn_into::<js_sys::Promise>()
        .map_err(|_| "OPFS removeEntry did not return a Promise".to_string())?;
    JsFuture::from(promise)
        .await
        .map_err(|e| format!("OPFS removeEntry await: {e:?}"))?;
    Ok(())
}

/// Load annotation YAML from OPFS. Returns None if file doesn't exist.
pub async fn opfs_load(key: &str) -> Result<Option<String>, String> {
    let dir = get_opfs_dir().await?;

    // Try to get file handle without create — returns error if not found
    let file_handle_result = JsFuture::from(dir.get_file_handle(key)).await;
    let file_handle: FileSystemFileHandle = match file_handle_result {
        Ok(h) => h.unchecked_into(),
        Err(_) => return Ok(None), // file doesn't exist
    };

    let file: web_sys::File = JsFuture::from(file_handle.get_file())
        .await
        .map_err(|e| format!("OPFS get file: {e:?}"))?
        .unchecked_into();

    let text = JsFuture::from(file.text())
        .await
        .map_err(|e| format!("OPFS read text: {e:?}"))?;

    Ok(text.as_string())
}

/// Build a NoiseProfile from current app state, or None if there's nothing to save.
fn sync_noise_profile_from_state(state: crate::state::AppState) -> Option<crate::dsp::notch::NoiseProfile> {
    use leptos::prelude::GetUntracked;

    let bands = state.notch_bands.get_untracked();
    let noise_floor = state.noise_reduce_floor.get_untracked();
    if bands.is_empty() && noise_floor.is_none() {
        return None;
    }

    let files = state.files.get_untracked();
    let idx = state.current_file_index.get_untracked();
    let sample_rate = idx
        .and_then(|i| files.get(i))
        .map(|f| f.audio.sample_rate)
        .unwrap_or(0);

    let name = state.notch_profile_name.get_untracked();
    let profile_name = if name.is_empty() {
        idx.and_then(|i| files.get(i))
            .map(|f| {
                let base = f.name.rsplit('/').next().unwrap_or(&f.name);
                let base = base.rsplit('\\').next().unwrap_or(base);
                base.rsplit_once('.').map(|(n, _)| n).unwrap_or(base).to_string()
            })
            .unwrap_or_else(|| "Noise Profile".to_string())
    } else {
        name
    };

    Some(crate::dsp::notch::NoiseProfile {
        name: profile_name,
        bands,
        source_sample_rate: sample_rate,
        created: crate::annotations::now_iso8601(),
        noise_floor,
        harmonic_suppression: state.notch_harmonic_suppression.get_untracked(),
    })
}

/// Save annotations for a specific file index to OPFS.
pub fn save_annotations_to_opfs(state: crate::state::AppState, file_idx: usize) {
    use leptos::prelude::{GetUntracked, Update};

    // Sync noise profile and touch modified_at before saving
    state.annotation_store.update(|store| {
        if let Some(Some(ref mut set)) = store.sets.get_mut(file_idx) {
            // Capture current NR state into the sidecar
            set.noise_profile = sync_noise_profile_from_state(state);
            set.touch();
        }
    });

    let store = state.annotation_store.get_untracked();
    let set = match store.sets.get(file_idx).and_then(|s| s.as_ref()) {
        Some(s) => s.clone(),
        None => return,
    };

    let key = opfs_key(&set.file_identity);
    let yaml = match yaml_serde::to_string(&set) {
        Ok(y) => y,
        Err(e) => {
            log::warn!("OPFS serialize error: {e}");
            return;
        }
    };

    wasm_bindgen_futures::spawn_local(async move {
        if let Err(e) = opfs_save(&key, &yaml).await {
            log::warn!("OPFS save error: {e}");
        } else {
            log::debug!("OPFS saved annotations: {key}");
        }
    });
}

/// Apply loaded annotations to the annotation store and restore NR profile to file settings.
pub(crate) fn apply_loaded_annotation_set(state: crate::state::AppState, file_idx: usize, loaded: crate::annotations::AnnotationSet) {
    use leptos::prelude::Update;

    // If the sidecar has a noise profile, store it in the file's per-file settings
    if let Some(ref profile) = loaded.noise_profile {
        state.files.update(|files| {
            if let Some(f) = files.get_mut(file_idx) {
                f.settings.notch_bands = profile.bands.clone();
                f.settings.notch_profile_name = profile.name.clone();
                f.settings.notch_harmonic_suppression = profile.harmonic_suppression;
                if !profile.bands.is_empty() {
                    f.settings.notch_enabled = true;
                }
                if let Some(ref floor) = profile.noise_floor {
                    f.settings.noise_reduce_floor = Some(floor.clone());
                    f.settings.noise_reduce_enabled = true;
                }
            }
        });
    }

    state.annotation_store.update(|store| {
        store.ensure_len(file_idx + 1);
        store.sets[file_idx] = Some(loaded);
    });
}

async fn load_annotations_from_opfs_inner(
    state: crate::state::AppState,
    file_idx: usize,
    identity: crate::annotations::FileIdentity,
) {
    use leptos::prelude::GetUntracked;

    let key = opfs_key(&identity);

    // Build fallback key chain: try primary key, then legacy spot_hash, then filename+size
    let mut keys_to_try = vec![key.clone()];
    // If we searched by b3 key, also try old SHA-256 spot_hash key
    if identity.spot_hash_b3.is_some() {
        if let Some(ref legacy) = identity.legacy_spot_hash {
            let legacy_key = format!("{}.batm", legacy);
            if legacy_key != key {
                keys_to_try.push(legacy_key);
            }
        }
    }
    // Always try filename+size fallback
    let fallback = opfs_fallback_key(&identity.filename, identity.file_size);
    if !keys_to_try.contains(&fallback) {
        keys_to_try.push(fallback);
    }

    for (i, try_key) in keys_to_try.iter().enumerate() {
        match opfs_load(try_key).await {
            Ok(Some(yaml)) => {
                match yaml_serde::from_str::<crate::annotations::AnnotationSet>(&yaml) {
                    Ok(loaded) => {
                        let already_has = state.annotation_store.get_untracked()
                            .sets.get(file_idx)
                            .and_then(|s| s.as_ref())
                            .is_some();
                        if !already_has {
                            apply_loaded_annotation_set(state, file_idx, loaded);
                            log::debug!("OPFS loaded annotations for file {file_idx}: {try_key}");
                            // If found via fallback key, re-save under primary key
                            if i > 0 {
                                save_annotations_to_opfs(state, file_idx);
                            }
                        }
                    }
                    Err(e) => log::warn!("OPFS deserialize error for {try_key}: {e}"),
                }
                return;
            }
            Ok(None) => {}
            Err(e) => log::warn!("OPFS load error for {try_key}: {e}"),
        }
    }
}

async fn load_annotations_from_tauri_inner(
    state: crate::state::AppState,
    file_idx: usize,
    identity: crate::annotations::FileIdentity,
) {
    use leptos::prelude::GetUntracked;

    if let Some(path) = identity.file_path.as_deref() {
        match crate::tauri_bridge::read_sidecar(path).await {
            Ok(Some(yaml)) => match yaml_serde::from_str::<crate::annotations::AnnotationSet>(&yaml) {
                Ok(loaded) => {
                    let already_has = state.annotation_store.get_untracked()
                        .sets.get(file_idx)
                        .and_then(|s| s.as_ref())
                        .is_some();
                    if !already_has {
                        apply_loaded_annotation_set(state, file_idx, loaded);
                        log::debug!("Tauri loaded sidecar for file {file_idx}: {path}");
                    }
                    return;
                }
                Err(e) => log::warn!("Tauri sidecar deserialize error for {path}: {e}"),
            },
            Ok(None) => {}
            Err(e) => log::warn!("Tauri sidecar load error for {path}: {e}"),
        }
    }

    let key = opfs_key(&identity);
    let mut keys_to_try = vec![key.trim_end_matches(".batm").to_string()];
    if identity.spot_hash_b3.is_some() {
        if let Some(ref legacy) = identity.legacy_spot_hash {
            let legacy_key = legacy.to_string();
            if !keys_to_try.contains(&legacy_key) {
                keys_to_try.push(legacy_key);
            }
        }
    }
    let fallback = opfs_fallback_key(&identity.filename, identity.file_size)
        .trim_end_matches(".batm")
        .to_string();
    if !keys_to_try.contains(&fallback) {
        keys_to_try.push(fallback);
    }

    for try_key in keys_to_try {
        match crate::tauri_bridge::read_central_annotations(&try_key).await {
            Ok(Some(yaml)) => match yaml_serde::from_str::<crate::annotations::AnnotationSet>(&yaml) {
                Ok(loaded) => {
                    let already_has = state.annotation_store.get_untracked()
                        .sets.get(file_idx)
                        .and_then(|s| s.as_ref())
                        .is_some();
                    if !already_has {
                        apply_loaded_annotation_set(state, file_idx, loaded);
                        log::debug!("Tauri loaded central annotations for file {file_idx}: {try_key}");
                    }
                    return;
                }
                Err(e) => log::warn!("Tauri central annotation deserialize error for {try_key}: {e}"),
            },
            Ok(None) => {}
            Err(e) => log::warn!("Tauri central annotation load error for {try_key}: {e}"),
        }
    }
}

/// Try to load annotations for a file with the given identity.
/// The active project is preferred over standalone sidecars.
pub fn load_saved_annotations(
    state: crate::state::AppState,
    file_idx: usize,
    identity: crate::annotations::FileIdentity,
) {
    wasm_bindgen_futures::spawn_local(async move {
        match crate::batproj::load_annotations_from_active_project(state, file_idx, identity.clone()).await {
            Ok(true) => return,
            Ok(false) => {}
            Err(e) => log::warn!("Project annotation load error: {e}"),
        }

        if state.is_tauri {
            load_annotations_from_tauri_inner(state, file_idx, identity).await;
        } else {
            load_annotations_from_opfs_inner(state, file_idx, identity).await;
        }
    });
}
