use crate::state::store_fields::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemWritableFileStream, WritableStream,
};

const OPFS_DIR: &str = "oversample-annotations";

/// Get the OPFS oversample-annotations directory, creating it if needed.
async fn get_opfs_dir() -> Result<FileSystemDirectoryHandle, String> {
    get_opfs_subdir(OPFS_DIR).await
}

/// Get (creating if needed) an OPFS directory by its path from the root
/// (`a` or `a/b/c`).
pub(crate) async fn get_opfs_subdir(name: &str) -> Result<FileSystemDirectoryHandle, String> {
    let window = web_sys::window().ok_or("no window")?;
    let navigator = window.navigator();
    let storage = navigator.storage();
    let root: FileSystemDirectoryHandle = JsFuture::from(storage.get_directory())
        .await
        .map_err(|e| format!("OPFS root: {e:?}"))?
        .unchecked_into();

    let opts = web_sys::FileSystemGetDirectoryOptions::new();
    opts.set_create(true);
    let mut dir = root;
    for part in name.split('/').filter(|p| !p.is_empty()) {
        dir = JsFuture::from(dir.get_directory_handle_with_options(part, &opts))
            .await
            .map_err(|e| format!("OPFS dir: {e:?}"))?
            .unchecked_into();
    }
    Ok(dir)
}

thread_local! {
    /// Saved files being read or written in this tab, with the reads and
    /// writes waiting for each.
    static FILES_IN_USE: std::cell::RefCell<
        std::collections::HashMap<String, std::collections::VecDeque<futures_channel::oneshot::Sender<()>>>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Held while one read or write of an OPFS file is under way.
struct FileInUse {
    path: String,
}

/// Wait until no other read or write of `dir_name/key` in this tab is under
/// way. Chrome refuses to read a file while it is being written
/// (`NotReadableError`), so a file opened twice could otherwise come up
/// without its saved annotations.
async fn use_file(dir_name: &str, key: &str) -> FileInUse {
    let path = format!("{dir_name}/{key}");
    let wait = FILES_IN_USE.with(|m| {
        let mut m = m.borrow_mut();
        match m.get_mut(&path) {
            Some(queue) => {
                let (tx, rx) = futures_channel::oneshot::channel();
                queue.push_back(tx);
                Some(rx)
            }
            None => {
                m.insert(path.clone(), Default::default());
                None
            }
        }
    });
    if let Some(rx) = wait {
        let _ = rx.await;
    }
    FileInUse { path }
}

impl Drop for FileInUse {
    fn drop(&mut self) {
        FILES_IN_USE.with(|m| {
            let mut m = m.borrow_mut();
            let Some(queue) = m.get_mut(&self.path) else {
                return;
            };
            // Hand the file to the next waiter that is still waiting.
            while let Some(tx) = queue.pop_front() {
                if tx.send(()).is_ok() {
                    return;
                }
            }
            m.remove(&self.path);
        });
    }
}

/// Delete `key` from the OPFS directory `dir_name` (no error if it is not
/// there).
pub(crate) async fn opfs_remove_in(dir_name: &str, key: &str) -> Result<(), String> {
    let _in_use = use_file(dir_name, key).await;
    let dir = get_opfs_subdir(dir_name).await?;
    if JsFuture::from(dir.get_file_handle(key)).await.is_err() {
        return Ok(());
    }
    JsFuture::from(dir.remove_entry(key))
        .await
        .map_err(|e| format!("OPFS delete: {e:?}"))?;
    Ok(())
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
pub(crate) fn opfs_fallback_key(filename: &str, file_size: u64) -> String {
    let safe_name: String = filename
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{}_{}.batm", safe_name, file_size)
}

// ── Saves wait until a file's saved annotations have been read ──────────

/// For one file: how many `SaveHold`s exist, and whether a save was asked
/// for while they did.
#[derive(Default)]
struct HeldSaves {
    holds: usize,
    save_wanted: bool,
}

thread_local! {
    /// Files (by `LoadedFile.id`) whose saves are held.
    static HELD_SAVES: std::cell::RefCell<std::collections::HashMap<u64, HeldSaves>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// Files (by `LoadedFile.id`) whose saved annotations have been put in
    /// the annotation store. A file's saved annotations are read more than
    /// once while it opens; only the first read that finds them is used.
    static SAVED_SET_APPLIED: std::cell::RefCell<std::collections::HashSet<u64>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
    /// Files (by `LoadedFile.id`): fingerprint (`cloud::rules`) of the
    /// annotation set last read or written. A browser save whose content
    /// matches it keeps the set's `modified_at`, so that the time means
    /// "last changed" and not "last saved". Google Drive copies compare it.
    static LAST_SAVED_FINGERPRINT: std::cell::RefCell<std::collections::HashMap<u64, String>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Note the fingerprint of the set file `file_id` now has on disk.
fn remember_fingerprint(file_id: u64, fingerprint: String) {
    LAST_SAVED_FINGERPRINT.with(|m| m.borrow_mut().insert(file_id, fingerprint));
}

/// Whether `fingerprint` is what file `file_id` was last read or saved with.
fn fingerprint_unchanged(file_id: u64, fingerprint: &str) -> bool {
    LAST_SAVED_FINGERPRINT.with(|m| m.borrow().get(&file_id).is_some_and(|f| f == fingerprint))
}

thread_local! {
    /// Files whose saved annotations exist but could not be read. Their
    /// annotations are not saved (to this device or Google Drive) until a
    /// read succeeds, so a save can't replace the saved file with fewer
    /// annotations than it holds.
    static UNREADABLE: leptos::prelude::ArcRwSignal<std::collections::HashSet<u64>> =
        leptos::prelude::ArcRwSignal::new(std::collections::HashSet::new());
}

/// Whether file `file_id`'s saved annotations could not be read (tracked:
/// for the UI).
pub fn saved_annotations_unreadable(file_id: u64) -> bool {
    use leptos::prelude::With;
    UNREADABLE.with(|s| s.with(|set| set.contains(&file_id)))
}

/// Same as `saved_annotations_unreadable`, without tracking.
pub fn saved_annotations_unreadable_untracked(file_id: u64) -> bool {
    use leptos::prelude::WithUntracked;
    UNREADABLE.with(|s| s.with_untracked(|set| set.contains(&file_id)))
}

fn set_saved_annotations_unreadable(file_id: u64, unreadable: bool) {
    use leptos::prelude::Update;
    if saved_annotations_unreadable_untracked(file_id) == unreadable {
        return;
    }
    UNREADABLE.with(|s| {
        s.update(|set| {
            if unreadable {
                set.insert(file_id);
            } else {
                set.remove(&file_id);
            }
        })
    });
}

/// After reading file `file_id`'s saved annotations: block or unblock its
/// saves. Called while the read's `SaveHold` is still held, so a save asked
/// for here runs when the hold is released.
fn note_read_result(state: crate::state::AppState, file_id: u64, unreadable: bool) {
    let was = saved_annotations_unreadable_untracked(file_id);
    set_saved_annotations_unreadable(file_id, unreadable);
    if unreadable {
        use leptos::prelude::WithUntracked;
        let name = state.file_idx_for_id(file_id).and_then(|idx| {
            state.library.files().with_untracked(|files| {
                let f = files.get(idx)?;
                Some(
                    f.name
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or(&f.name)
                        .to_string(),
                )
            })
        });
        state.show_error_toast(match name {
            Some(name) => {
                format!("Not saving annotations for {name}: its saved annotations can't be read")
            }
            None => "Not saving annotations: the saved annotations can't be read".to_string(),
        });
    } else if was {
        // Read at last: save the changes made while saves were blocked.
        if let Some(idx) = state.file_idx_for_id(file_id) {
            save_annotations(state, idx);
        }
    }
}

/// Read file `idx`'s saved annotations again, after a failed read.
pub fn retry_saved_annotations(state: crate::state::AppState, idx: usize) {
    use leptos::prelude::WithUntracked;
    let identity = state
        .library
        .files()
        .with_untracked(|files| files.get(idx).and_then(|f| f.identity.clone()));
    if let Some(identity) = identity {
        load_annotations(state, idx, identity);
    }
}

/// While one of these exists for a file, `save_annotations` does not write
/// the file's annotations. It writes them when the last one is dropped, if a
/// save was asked for in the meantime.
///
/// A file's saved annotations are read in the background after it opens.
/// Until that read is done, the store holds only what was added since the
/// file opened (for example the annotations a Xeno-canto recording arrives
/// with), and saving that would replace the saved file and lose the rest.
///
/// Dropping releases the hold, so a hold moved into an async block is
/// released on every way out of the block.
pub struct SaveHold {
    state: crate::state::AppState,
    file_id: u64,
}

/// Hold the saves of file `file_id` (see `SaveHold`).
pub fn hold_saves(state: crate::state::AppState, file_id: u64) -> SaveHold {
    HELD_SAVES.with(|m| m.borrow_mut().entry(file_id).or_default().holds += 1);
    SaveHold { state, file_id }
}

impl Drop for SaveHold {
    fn drop(&mut self) {
        let save_now = HELD_SAVES.with(|m| {
            let mut m = m.borrow_mut();
            let Some(held) = m.get_mut(&self.file_id) else {
                return false;
            };
            held.holds = held.holds.saturating_sub(1);
            if held.holds > 0 {
                return false;
            }
            m.remove(&self.file_id).is_some_and(|h| h.save_wanted)
        });
        if save_now {
            if let Some(idx) = self.state.file_idx_for_id(self.file_id) {
                save_annotations(self.state, idx);
            }
        }
    }
}

/// If saves of `file_id` are held, note that one is wanted and return true.
fn defer_save_if_held(file_id: u64) -> bool {
    HELD_SAVES.with(|m| match m.borrow_mut().get_mut(&file_id) {
        Some(held) => {
            held.save_wanted = true;
            true
        }
        None => false,
    })
}

/// Save annotation YAML to OPFS.
pub async fn opfs_save(key: &str, yaml: &str) -> Result<(), String> {
    opfs_save_in(OPFS_DIR, key, yaml).await
}

/// Save a text file to the OPFS directory `dir_name`, replacing any old copy.
pub async fn opfs_save_in(dir_name: &str, key: &str, yaml: &str) -> Result<(), String> {
    let _in_use = use_file(dir_name, key).await;
    let dir = get_opfs_subdir(dir_name).await?;

    let opts = web_sys::FileSystemGetFileOptions::new();
    opts.set_create(true);
    let file_handle: FileSystemFileHandle =
        JsFuture::from(dir.get_file_handle_with_options(key, &opts))
            .await
            .map_err(|e| format!("OPFS get file: {e:?}"))?
            .unchecked_into();

    let writable: FileSystemWritableFileStream = JsFuture::from(file_handle.create_writable())
        .await
        .map_err(|e| format!("OPFS create writable: {e:?}"))?
        .unchecked_into();

    JsFuture::from(
        writable
            .write_with_str(yaml)
            .map_err(|e| format!("OPFS write: {e:?}"))?,
    )
    .await
    .map_err(|e| format!("OPFS write await: {e:?}"))?;

    let ws: &WritableStream = writable.unchecked_ref();
    JsFuture::from(ws.close())
        .await
        .map_err(|e| format!("OPFS close: {e:?}"))?;

    Ok(())
}

/// Load annotation YAML from OPFS. Returns None if file doesn't exist.
pub async fn opfs_load(key: &str) -> Result<Option<String>, String> {
    opfs_load_in(OPFS_DIR, key).await
}

/// Load a text file from the OPFS directory `dir_name`. Returns None if the
/// file doesn't exist.
pub async fn opfs_load_in(dir_name: &str, key: &str) -> Result<Option<String>, String> {
    let _in_use = use_file(dir_name, key).await;
    let dir = get_opfs_subdir(dir_name).await?;

    // Try to get file handle without create — returns error if not found
    let file_handle_result = JsFuture::from(dir.get_file_handle(key)).await;
    let file_handle: FileSystemFileHandle = match file_handle_result {
        Ok(h) => h.unchecked_into(),
        Err(_) => return Ok(None), // file doesn't exist
    };

    // Another tab writing the file makes the read fail for a moment.
    const TRIES: u32 = 5;
    let mut attempt = 1;
    loop {
        match read_file_text(&file_handle).await {
            Ok(text) => return Ok(text),
            Err(e) if attempt < TRIES => {
                log::debug!("OPFS read of {key} failed, trying again: {e}");
                crate::web_util::sleep_ms(100 * attempt as i32).await;
                attempt += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

async fn read_file_text(file_handle: &FileSystemFileHandle) -> Result<Option<String>, String> {
    let file: web_sys::File = JsFuture::from(file_handle.get_file())
        .await
        .map_err(|e| format!("OPFS get file: {e:?}"))?
        .unchecked_into();

    let text = JsFuture::from(file.text())
        .await
        .map_err(|e| format!("OPFS read text: {e:?}"))?;

    Ok(text.as_string())
}

/// Delete a file from OPFS by key.
pub async fn opfs_delete(key: &str) -> Result<(), String> {
    let dir = get_opfs_dir().await?;
    JsFuture::from(dir.remove_entry(key))
        .await
        .map_err(|e| format!("OPFS delete: {e:?}"))?;
    Ok(())
}

/// Load and parse a .batm sidecar by its OPFS key.
pub async fn load_batm_by_key(
    key: &str,
) -> Result<Option<crate::annotations::AnnotationSet>, String> {
    match opfs_load(key).await? {
        Some(yaml) => {
            let set: crate::annotations::AnnotationSet =
                yaml_serde::from_str(&yaml).map_err(|e| format!("YAML parse: {e}"))?;
            set.warn_if_future_version();
            Ok(Some(set))
        }
        None => Ok(None),
    }
}

/// `id`, the open file's identity, with the keys of the saved identity of the
/// same file (`saved`) that this version does not know.
fn with_unknown_of(
    mut id: crate::annotations::FileIdentity,
    saved: &mut crate::annotations::FileIdentity,
) -> crate::annotations::FileIdentity {
    if id.unknown.is_empty() {
        id.unknown = std::mem::take(&mut saved.unknown);
    }
    id
}

/// Build a NoiseProfile from current app state, or None if there's nothing to save.
fn sync_noise_profile_from_state(
    state: crate::state::AppState,
) -> Option<crate::dsp::notch::NoiseProfile> {
    use leptos::prelude::GetUntracked;

    let bands = state.notch.bands().get_untracked();
    let noise_floor = state.noise_reduce.floor().get_untracked();
    if bands.is_empty() && noise_floor.is_none() {
        return None;
    }

    let files = state.library.files().get_untracked();
    let idx = state.library.current_index().get_untracked();
    let sample_rate = idx
        .and_then(|i| files.get(i))
        .map(|f| f.audio.sample_rate)
        .unwrap_or(0);

    let name = state.notch.profile_name().get_untracked();
    let profile_name = if name.is_empty() {
        idx.and_then(|i| files.get(i))
            .map(|f| {
                let base = f.name.rsplit('/').next().unwrap_or(&f.name);
                let base = base.rsplit('\\').next().unwrap_or(base);
                base.rsplit_once('.')
                    .map(|(n, _)| n)
                    .unwrap_or(base)
                    .to_string()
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
    })
}

/// Produce YAML for a file-adjacent sidecar with `file_path` stripped from the identity.
/// The sidecar sits next to the audio file, so the full path is redundant (and `filename` already
/// stores the basename). Central annotations keep the full path for re-finding.
pub(crate) fn sidecar_yaml_without_full_path(set: &crate::annotations::AnnotationSet) -> String {
    let mut sidecar_set = set.clone();
    sidecar_set.file_identity.file_path = None;
    yaml_serde::to_string(&sidecar_set).unwrap_or_default()
}

/// Put the file's site metadata (where it was downloaded from) in its
/// annotation set, keeping the saved fetch time when the data is the same.
pub fn sync_source_from_file(
    state: crate::state::AppState,
    file_idx: usize,
    set: &mut crate::annotations::AnnotationSet,
) {
    use leptos::prelude::WithUntracked;
    let meta = state
        .library
        .files()
        .with_untracked(|files| files.get(file_idx).and_then(|f| f.site_metadata.clone()));
    set.source = crate::source_site::RecordingSource::to_save(
        set.source.as_ref(),
        meta.as_ref(),
        crate::annotations::now_iso8601,
    );
}

/// Put the file's whole-file peak in its annotation set's audio details,
/// once the whole file has been measured ([`crate::level_pass`]). Replaces
/// a saved value, which versions before 0.5.452 could have measured wrongly
/// on streamed files.
pub fn sync_peaks_from_file(
    state: crate::state::AppState,
    file_idx: usize,
    set: &mut crate::annotations::AnnotationSet,
) {
    use leptos::prelude::WithUntracked;
    let full = state
        .library
        .files()
        .with_untracked(|files| files.get(file_idx).and_then(|f| f.cached_full_peak_db));
    if let (Some(full), Some(meta)) = (full, set.audio_metadata.as_mut()) {
        meta.peak_db_full = Some(full);
    }
}

/// True when the file has an annotation set whose saved whole-file peak is
/// not `peak_db`.
pub fn saved_full_peak_differs(
    state: crate::state::AppState,
    file_idx: usize,
    peak_db: Option<f64>,
) -> bool {
    use leptos::prelude::WithUntracked;
    let Some(file_id) = state.file_id_at(file_idx) else {
        return false;
    };
    state.annotations.store().with_untracked(|store| {
        store
            .get(file_id)
            .and_then(|set| set.audio_metadata.as_ref())
            .is_some_and(|meta| meta.peak_db_full != peak_db)
    })
}

/// Save annotations for a specific file index (OPFS on browser, central store on Tauri).
/// Respects read_only (skips all saves) and had_sidecar (only writes file-adjacent if it existed).
pub fn save_annotations(state: crate::state::AppState, file_idx: usize) {
    use leptos::prelude::{Update, WithUntracked};

    // Check read_only flag — skip all saves
    let (read_only, had_sidecar, beside_only) =
        state
            .library
            .files()
            .with_untracked(|files: &Vec<crate::state::LoadedFile>| {
                files
                    .get(file_idx)
                    .map(|f| (f.read_only, f.had_sidecar, f.beside_only))
                    .unwrap_or((false, false, false))
            });
    if read_only {
        return;
    }

    // Resolve the in-memory list index to the file's stable id (untracked).
    let file_id = match state.file_id_at(file_idx) {
        Some(id) => id,
        None => return,
    };

    // The file's saved annotations are still being read: save after that.
    if defer_save_if_held(file_id) {
        return;
    }

    // Its saved annotations could not be read: saving would replace them.
    if saved_annotations_unreadable_untracked(file_id) {
        log::warn!(
            "Not saving annotations of file id {file_id}: its saved annotations could not be read"
        );
        return;
    }

    // Sync file identity and noise profile before saving
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(file_id) {
            // Sync file identity from the LoadedFile (may have been updated after AnnotationSet creation)
            if let Some(id) = state.library.files().with_untracked(|files| {
                files
                    .get(file_idx)
                    .and_then(crate::file_identity::identity_to_save)
            }) {
                set.file_identity = with_unknown_of(id, &mut set.file_identity);
            }
            sync_source_from_file(state, file_idx, set);
            sync_peaks_from_file(state, file_idx, set);
            crate::te_correction::sync_saved_from_file(state, file_idx, set);
            // Capture current NR state into the sidecar
            set.noise_profile = sync_noise_profile_from_state(state);
            set.generated.prune(&set.annotations);
        }
    });

    let set = match state
        .annotations
        .store()
        .with_untracked(|store| store.get(file_id).cloned())
    {
        Some(s) => s,
        None => return,
    };
    let mut set = crate::te_correction::to_file_units_at(state, file_idx, set);

    // Touch modified_at only when the content changed since the file was
    // read or last saved: saves on file switch, after a hash is computed or
    // under a new key are not edits, and a later time would let an
    // untouched copy win over a Google Drive copy. On the desktop the
    // central copy and the .batm beside the recording are written together
    // with the same time, and the one read at load is the later one
    // (`newer_of_central_and_beside`), which this does not change.
    let fingerprint = crate::cloud::rules::annotation_fingerprint(&set);
    if !fingerprint_unchanged(file_id, &fingerprint) {
        state.annotations.store().update(|store| {
            if let Some(stored) = store.get_mut(file_id) {
                stored.touch();
            }
        });
        set.touch();
    }
    remember_fingerprint(file_id, fingerprint);

    let key = opfs_key(&set.file_identity);
    let yaml = match yaml_serde::to_string(&set) {
        Ok(y) => y,
        Err(e) => {
            log::warn!("Annotation serialize error: {e}");
            return;
        }
    };
    // What goes to the Google Drive copy: the same set without the
    // recording's path.
    let drive_text = crate::cloud::rules::drive_text(&set);
    let audio_name = set.file_identity.filename.clone();
    let seq = crate::cloud::sync::next_save_seq();
    // The Android app saves like the browser (its device store is its own
    // annotations folder; see `cloud::store`).
    let beside_path = set.file_identity.file_path.clone().filter(|_| beside_only);
    if let (true, Some(path)) = (state.is_tauri, beside_path) {
        // Desktop, folder set to keep annotations beside the recordings: the
        // .batm there is the only copy. A copy in the app's folder (from
        // before the setting) is removed once the .batm is written.
        wasm_bindgen_futures::spawn_local(async move {
            let sidecar_yaml = sidecar_yaml_without_full_path(&set);
            match tauri_save_sidecar(&path, &sidecar_yaml).await {
                Ok(()) => {
                    log::debug!("Tauri saved annotations beside the recording: {path}.batm");
                    if let Err(e) = tauri_delete_central(&key).await {
                        log::debug!("Tauri central copy of {key} not removed: {e}");
                    }
                }
                Err(e) => log::warn!("Tauri save beside the recording failed for {path}: {e}"),
            }
        });
    } else if state.is_tauri && !crate::cloud::store::android_app() {
        // Desktop: always save to central annotations directory
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(e) = tauri_save_central(&key, &yaml).await {
                log::warn!("Tauri central save error: {e}");
            } else {
                log::debug!("Tauri saved annotations: {key}");
                if let Some(text) = drive_text {
                    crate::cloud::sync::annotation_saved(&key, &audio_name, text, seq);
                }
            }
            // Only auto-save file-adjacent sidecar if one already existed on load
            if had_sidecar {
                if let Some(ref path) = set.file_identity.file_path {
                    let sidecar_yaml = sidecar_yaml_without_full_path(&set);
                    if let Err(e) = tauri_save_sidecar(path, &sidecar_yaml).await {
                        log::debug!("Tauri sidecar save skipped for {path}: {e}");
                    } else {
                        log::debug!("Tauri saved sidecar: {path}.batm");
                    }
                }
            }
        });
    } else {
        // Browser: save to the file's home (the device store or the signed-in
        // account's cache), under the file's lock. A save queued before the
        // file was removed or reloaded there skips its write. Only a set in
        // the account's cache goes to the Google Drive copy.
        use crate::cloud::store;
        let home = store::home_of(file_id);
        let dir = home.annotations_dir();
        let epoch = store::epoch(&dir, &key);
        let to_account = matches!(home, store::Store::Account(_));
        wasm_bindgen_futures::spawn_local(async move {
            let lock = store::file_lock(&dir, &key);
            let (dir2, key2) = (dir.clone(), key.clone());
            let written = store::with_lock(&lock, move || {
                Box::pin(async move {
                    if store::epoch(&dir2, &key2) != epoch {
                        return Ok(false);
                    }
                    store::write(&dir2, &key2, &yaml).await.map(|()| true)
                })
            })
            .await;
            match written {
                Some(Ok(true)) => {
                    // Not `dir`, which can have the Google account's id in it.
                    log::debug!("OPFS saved annotations: {key}");
                    if let (true, Some(text)) = (to_account, drive_text) {
                        crate::cloud::sync::annotation_saved(&key, &audio_name, text, seq);
                    } else if !to_account {
                        crate::cloud::sync::device_store_changed();
                    }
                }
                Some(Ok(false)) => log::debug!("OPFS save of {key} skipped: removed or reloaded"),
                Some(Err(e)) => log::warn!("OPFS save error: {e}"),
                None => {}
            }
        });
    }
}

/// Use a Google Drive copy of the annotations of open file `file_id`, through
/// the same path as a set read from local storage (identity check, file
/// units, Xeno-canto annotations), then save it locally.
///
/// `keep_local`: also keep the annotations the file has now that the Drive
/// copy lacks (a first comparison, see `cloud::rules`). Otherwise the Drive
/// copy replaces them.
///
/// The file's undo and redo steps are dropped: they hold whole sets from
/// before, and undoing one would put the old set back and upload it.
pub(crate) fn adopt_drive_copy(
    state: crate::state::AppState,
    file_id: u64,
    drive_set: crate::annotations::AnnotationSet,
    keep_local: bool,
) -> bool {
    use leptos::prelude::{Update, WithUntracked};

    let Some(file_idx) = state.file_idx_for_id(file_id) else {
        return false;
    };
    let identity = state
        .library
        .files()
        .with_untracked(|files| files.get(file_idx).and_then(|f| f.identity.clone()));
    let Some(identity) = identity else {
        return false;
    };
    if !crate::file_identity::saved_identity_agrees(&drive_set.file_identity, &identity) {
        return false;
    }
    if !keep_local {
        state.annotations.store().update(|store| {
            store.remove(file_id);
        });
    }
    state.annotations.undo_stack().update(|u| {
        u.undo.retain(|e| e.file_id != file_id);
        u.redo.retain(|e| e.file_id != file_id);
    });
    SAVED_SET_APPLIED.with(|s| s.borrow_mut().insert(file_id));
    apply_loaded_sidecar(state, file_id, drive_set);
    if let Some(idx) = state.file_idx_for_id(file_id) {
        save_annotations(state, idx);
    }
    true
}

/// Forget open file `file_id`'s annotation set in memory: the set, its undo
/// and redo steps, and the marks that it was read and saved. Writes of it
/// that were queued to `old_home` are skipped (its epoch goes up).
fn forget_open_set(state: crate::state::AppState, file_id: u64, key: &str) {
    use crate::cloud::store;
    use leptos::prelude::Update;
    store::bump_epoch(&store::home_of(file_id).annotations_dir(), key);
    state.annotations.store().update(|s| {
        s.remove(file_id);
    });
    state.annotations.undo_stack().update(|u| {
        u.undo.retain(|e| e.file_id != file_id);
        u.redo.retain(|e| e.file_id != file_id);
    });
    SAVED_SET_APPLIED.with(|s| s.borrow_mut().remove(&file_id));
    LAST_SAVED_FINGERPRINT.with(|m| m.borrow_mut().remove(&file_id));
}

/// The key and identity of open file `file_id`.
fn open_file_identity(
    state: crate::state::AppState,
    file_id: u64,
) -> Option<(usize, crate::annotations::FileIdentity)> {
    use leptos::prelude::WithUntracked;
    let idx = state.file_idx_for_id(file_id)?;
    let identity = state
        .library
        .files()
        .with_untracked(|f| f.get(idx).and_then(|f| f.identity.clone()))?;
    Some((idx, identity))
}

/// Read open file `file_id`'s annotations again, from the store that holds
/// them now (after the active store changed). What it had in memory is
/// dropped first, with its undo steps; saves wait until the read is done.
pub(crate) fn reload_annotations(state: crate::state::AppState, file_id: u64) {
    let Some((idx, identity)) = open_file_identity(state, file_id) else {
        return;
    };
    forget_open_set(state, file_id, &opfs_key(&identity));
    crate::cloud::store::forget_home(file_id);
    load_annotations(state, idx, identity);
}

/// Drop open file `file_id`'s annotations from memory after its copy in the
/// store was removed (it was deleted on Google Drive). The file then shows
/// no annotations.
pub(crate) fn drop_annotations(state: crate::state::AppState, file_id: u64) {
    let Some((_, identity)) = open_file_identity(state, file_id) else {
        return;
    };
    forget_open_set(state, file_id, &opfs_key(&identity));
}

/// Keys of every annotation set in local storage.
pub async fn annotation_keys() -> Result<Vec<String>, String> {
    let mut keys = list_names_in(OPFS_DIR).await?;
    keys.retain(|k| k.ends_with(".batm"));
    Ok(keys)
}

/// Names of the files in the OPFS directory `dir_name`.
pub(crate) async fn list_names_in(dir_name: &str) -> Result<Vec<String>, String> {
    let dir = get_opfs_subdir(dir_name).await?;
    let entries = dir.keys();
    let mut names = Vec::new();
    loop {
        let next = JsFuture::from(entries.next().map_err(|e| format!("iter: {e:?}"))?)
            .await
            .map_err(|e| format!("iter next: {e:?}"))?;
        let done = js_sys::Reflect::get(&next, &"done".into())
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if done {
            break;
        }
        if let Some(name) = js_sys::Reflect::get(&next, &"value".into())
            .ok()
            .and_then(|v| v.as_string())
        {
            names.push(name);
        }
    }
    Ok(names)
}

/// Explicitly save a file-adjacent .batm sidecar (Tauri only).
/// Called when the user clicks "Save .batm" (desktop). Sets had_sidecar so future auto-saves update it.
pub fn save_sidecar_explicit(state: crate::state::AppState, file_idx: usize) {
    use leptos::prelude::{GetUntracked, Update, WithUntracked};

    let path = state
        .library
        .files()
        .with_untracked(|files| files.get(file_idx).and_then(|f| f.batm_beside()));
    let Some(path) = path else {
        return; // "Save .batm" is off: `off::save_beside`.
    };

    // Resolve the in-memory list index to the file's stable id (untracked).
    let file_id = match state.file_id_at(file_idx) {
        Some(id) => id,
        None => {
            state.show_error_toast("Failed to create annotation set");
            return;
        }
    };

    // Ensure an AnnotationSet exists, creating one if needed
    state.annotations.store().update(|store| {
        // Build a fresh set from the LoadedFile only if one isn't already stored.
        let new_set = if store.contains(file_id) {
            None
        } else {
            state.library.files().with_untracked(|files| {
                files.get(file_idx).map(|f| {
                    let id = f.identity.clone().unwrap_or_else(|| {
                        crate::file_identity::identity_layer1(
                            &f.name,
                            f.audio.metadata.file_size as u64,
                        )
                    });
                    crate::annotations::AnnotationSet::new_with_metadata(
                        id,
                        &f.audio,
                        f.cached_peak_db,
                        f.cached_full_peak_db,
                    )
                })
            })
        };
        if let Some(set) = new_set {
            store.insert(file_id, set);
        }
        // Sync file identity and noise profile, touch modified_at
        if let Some(set) = store.get_mut(file_id) {
            if let Some(id) = state.library.files().with_untracked(|files| {
                files
                    .get(file_idx)
                    .and_then(crate::file_identity::identity_to_save)
            }) {
                set.file_identity = with_unknown_of(id, &mut set.file_identity);
            }
            sync_source_from_file(state, file_idx, set);
            sync_peaks_from_file(state, file_idx, set);
            crate::te_correction::sync_saved_from_file(state, file_idx, set);
            set.noise_profile = sync_noise_profile_from_state(state);
            set.generated.prune(&set.annotations);
            set.touch();
        }
    });

    let store = state.annotations.store().get_untracked();
    let set = match store.get(file_id) {
        Some(s) => s.clone(),
        None => {
            state.show_error_toast("Failed to create annotation set");
            return;
        }
    };

    let set = crate::te_correction::to_file_units_at(state, file_idx, set);
    let sidecar_yaml = sidecar_yaml_without_full_path(&set);

    // Later auto-saves update this .batm too. They need its path, which a
    // recording made in the app does not have in its identity yet.
    let mut path_is_new = false;
    state.library.files().update(|files| {
        if let Some(f) = files.get_mut(file_idx) {
            f.had_sidecar = true;
            if let Some(id) = &mut f.identity {
                path_is_new = id.file_path.is_none();
                id.file_path.get_or_insert_with(|| path.clone());
            }
        }
    });

    wasm_bindgen_futures::spawn_local(async move {
        match tauri_save_sidecar(&path, &sidecar_yaml).await {
            Ok(()) => state.show_info_toast(format!("Saved {path}.batm")),
            Err(e) => {
                state
                    .show_error_toast(format!("Couldn't save the .batm beside the recording: {e}"));
                return;
            }
        }
        // "Keep .batm beside recordings in this folder" could not be read when
        // the recording was added to the list: its path was not known.
        if !path_is_new || !tauri_folder_beside(&path).await {
            return;
        }
        if let Some(idx) = state.file_idx_for_id(file_id) {
            state.library.files().update(|files| {
                if let Some(f) = files.get_mut(idx) {
                    f.beside_only = true;
                }
            });
            // Writes the .batm, then removes the copy in the app's folder.
            save_annotations(state, idx);
        }
    });
}

/// Legacy alias — use `save_annotations` instead.
pub fn save_annotations_to_opfs(state: crate::state::AppState, file_idx: usize) {
    save_annotations(state, file_idx);
}

/// Put a file's saved annotations in the store, unless a saved set was put
/// there before (the saved annotations are read more than once while a file
/// opens). Returns whether `loaded` was used.
fn apply_saved_set(
    state: crate::state::AppState,
    file_id: u64,
    loaded: crate::annotations::AnnotationSet,
) -> bool {
    if !SAVED_SET_APPLIED.with(|s| s.borrow_mut().insert(file_id)) {
        return false;
    }
    apply_loaded_sidecar(state, file_id, loaded);
    true
}

/// Whether a saved set has been put in the store for `file_id`.
fn saved_set_applied(file_id: u64) -> bool {
    SAVED_SET_APPLIED.with(|s| s.borrow().contains(&file_id))
}

/// Apply a loaded sidecar to the annotation store and restore NR profile to file settings.
/// Keyed by the file's STABLE id; the list position is re-resolved here because
/// an async load may have completed after the list changed.
///
/// Annotations added to the file since it opened are kept: the saved set is
/// the base and they are added to it.
fn apply_loaded_sidecar(
    state: crate::state::AppState,
    file_id: u64,
    loaded: crate::annotations::AnnotationSet,
) {
    use leptos::prelude::{Update, WithUntracked};

    // Re-resolve the file's CURRENT position from its stable id. If it's gone
    // (closed during the load), drop the loaded set rather than applying it to
    // whatever file now sits at the old index.
    let Some(file_idx) = state.file_idx_for_id(file_id) else {
        return;
    };
    crate::file_identity::remember_saved_hashes(state, file_id, &loaded.file_identity);
    // What is on disk now; a save with the same content keeps its time.
    remember_fingerprint(
        file_id,
        crate::cloud::rules::annotation_fingerprint(&loaded),
    );
    let saved_te = loaded.time_expansion;
    crate::te_correction::restore_source_factor(state, file_id, saved_te);
    // The file on disk is in the file's own seconds and Hz. If the user
    // corrected the file's rate before it finished loading, convert it.
    let mut loaded = crate::te_correction::from_file_units_at(state, file_idx, loaded);

    // What the file got while its saved annotations were being read: the
    // user's own new annotations, and the ones a Xeno-canto recording came
    // with. The user's are added to the saved set here. The Xeno-canto ones
    // are added below by `merge_xc_set`, which leaves out those the saved
    // set already holds.
    let since_open = state
        .annotations
        .store()
        .with_untracked(|store| store.get(file_id).cloned());
    let mut carried = 0;
    let mut scenes_added = 0;
    if let Some(since_open) = since_open {
        if loaded.lowest_bat_hz.is_none() {
            loaded.lowest_bat_hz = since_open.lowest_bat_hz;
        }
        let scenes_before = loaded.scenes.entries.len();
        loaded.scenes.add_missing(since_open.scenes);
        if loaded.open_with.is_none() {
            loaded.open_with = since_open.open_with;
        }
        loaded.set_scenes_version();
        scenes_added = loaded.scenes.entries.len() - scenes_before;
        carried =
            crate::annota::carry_over_unsaved(&mut loaded.annotations, since_open.annotations);
    }

    // If the sidecar has a noise profile, store it in the file's per-file settings.
    // Also restore cached peak values from sidecar metadata if not yet computed.
    let has_noise_profile = loaded.noise_profile.is_some();
    let peak_30s = loaded.audio_metadata.as_ref().and_then(|m| m.peak_db_30s);
    let peak_full = loaded.audio_metadata.as_ref().and_then(|m| m.peak_db_full);

    // A file opened without its site's data (saved earlier and now opened
    // from disk) shows the source saved with its annotations.
    let lacks_site_data = state.library.files().with_untracked(|files| {
        files
            .get(file_idx)
            .is_some_and(|f| f.site_metadata.is_none())
    });
    if let Some(source) = loaded.source.as_ref().filter(|_| lacks_site_data) {
        let meta = source.to_site_metadata();
        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(file_idx) {
                if f.site_metadata.is_none() {
                    f.heterodyne_hint = crate::heterodyne::file_hint(
                        &meta.fields,
                        f.audio.metadata.time_expansion,
                        f.audio.sample_rate,
                    );
                    f.site_metadata = Some(meta);
                    f.species_range = crate::species_check::file_finding(f);
                }
            }
        });
    }

    if has_noise_profile || peak_30s.is_some() || peak_full.is_some() {
        state.library.files().update(|files| {
            if let Some(f) = files.get_mut(file_idx) {
                // Restore peak values from sidecar if not yet computed
                if f.cached_peak_db.is_none() {
                    f.cached_peak_db = peak_30s;
                }
                if f.cached_full_peak_db.is_none() {
                    f.cached_full_peak_db = peak_full;
                }
                // Restore noise profile settings
                if let Some(ref profile) = loaded.noise_profile {
                    f.settings.notch_bands = profile.bands.clone();
                    f.settings.notch_profile_name = profile.name.clone();
                    if !profile.bands.is_empty() {
                        f.settings.notch_enabled = true;
                    }
                    if let Some(ref floor) = profile.noise_floor {
                        f.settings.noise_reduce_floor = Some(floor.clone());
                        f.settings.noise_reduce_enabled = true;
                    }
                }
            }
        });
    }

    state.annotations.store().update(|store| {
        store.insert(file_id, loaded);
    });
    // Read the file at the rate saved with the set. This converts the set
    // just stored along with everything else the app holds for the file.
    crate::te_correction::apply_saved(state, file_id, saved_te);
    crate::scenes::watch::annotations_read(state, file_id);
    // Add any XC annotations that came with the recording and aren't in the
    // saved file (`merge_xc_set` saves if it adds any).
    let from_xc = crate::annota::merge_xc_set(state, file_id, false);
    if carried + scenes_added > 0 && from_xc == 0 {
        save_annotations(state, file_idx);
    }
}

/// Try to load annotations for a file (OPFS on browser, central store + sidecar on Tauri).
/// If found, merges into the annotation store for that file.
pub fn load_annotations(
    state: crate::state::AppState,
    file_idx: usize,
    identity: crate::annotations::FileIdentity,
) {
    // Bind to the file's STABLE id at call time. The async load below can
    // outlive list changes; resolving the id only at completion would risk
    // applying these annotations to whatever file later occupies `file_idx`.
    let Some(file_id) = state.file_id_at(file_idx) else {
        return;
    };
    // The file's hash is still being computed: the lookup is done when it
    // is known, with the hash (see `file_identity::spot_hash_pending`).
    if crate::file_identity::spot_hash_pending(file_id) {
        return;
    }
    // The Android app loads like the browser (see `cloud::store`).
    if state.is_tauri && !crate::cloud::store::android_app() {
        load_annotations_tauri(state, file_id, identity);
    } else {
        load_annotations_opfs(state, file_id, identity);
    }
}

/// Legacy alias — use `load_annotations` instead.
pub fn load_annotations_from_opfs(
    state: crate::state::AppState,
    file_idx: usize,
    identity: crate::annotations::FileIdentity,
) {
    load_annotations(state, file_idx, identity);
}

/// Browser: try OPFS with fallback key chain.
///
/// A set is used only if the identity stored in it agrees with the file's
/// (`file_identity::saved_identity_agrees`). The name-and-size key can hold
/// the set of a different file with the same name and size; that set is left
/// where it is, and this file's annotations are saved under its own hash.
///
/// A set with no hash stored in it (saved before the file's hash was known,
/// or by an old version) cannot be told apart this way. It is given to any
/// file of its name and size, as before, and that file saves its copy under
/// its own hash. The set itself is never rewritten, so the file it was made
/// for still gets it.
fn load_annotations_opfs(
    state: crate::state::AppState,
    file_id: u64,
    identity: crate::annotations::FileIdentity,
) {
    let key = opfs_key(&identity);
    let hold = hold_saves(state, file_id);

    wasm_bindgen_futures::spawn_local(async move {
        // Saves of this file wait until this read is done.
        let _hold = hold;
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

        // Signed in: the account's cache first, then the device store (a set
        // made while signed out stays there until the user moves it).
        // The store it is found in becomes the file's home.
        use crate::cloud::store;
        let mut stores = vec![store::active()];
        if stores[0] != store::Store::Device {
            stores.push(store::Store::Device);
        }
        let mut found_in = None;
        'stores: for st in &stores {
            for try_key in &keys_to_try {
                if store::read(&st.annotations_dir(), try_key).await.is_some() {
                    found_in = Some(st.clone());
                    break 'stores;
                }
            }
        }
        let home = found_in.unwrap_or_else(store::active);
        store::set_home(file_id, home.clone());
        let dir = home.annotations_dir();

        let mut unreadable = false;
        for (i, try_key) in keys_to_try.iter().enumerate() {
            match store::read_result(&dir, try_key).await {
                Ok(Some(yaml)) => {
                    match yaml_serde::from_str::<crate::annotations::AnnotationSet>(&yaml) {
                        Ok(loaded) => {
                            loaded.warn_if_future_version();
                            // Another file's set (same name and size, or an
                            // old-style key): leave it alone and look on.
                            if !crate::file_identity::saved_identity_agrees(
                                &loaded.file_identity,
                                &identity,
                            ) {
                                log::info!(
                                    "Saved annotations under {try_key} belong to another file; not used"
                                );
                                continue;
                            }
                            if apply_saved_set(state, file_id, loaded) {
                                log::debug!(
                                    "OPFS loaded annotations for file id {file_id}: {try_key}"
                                );
                                // If found via fallback key, re-save under primary key.
                                // The set under the fallback key stays as it is.
                                if i > 0 {
                                    if let Some(idx) = state.file_idx_for_id(file_id) {
                                        save_annotations(state, idx);
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            log::warn!("OPFS deserialize error for {try_key}: {e}");
                            unreadable = true;
                        }
                    }
                    break; // Found it, stop trying
                }
                Ok(None) => {} // Not found, try next key
                Err(e) => {
                    // The file is there but can't be read. Looking on could
                    // find an older set under a fallback key.
                    log::warn!("OPFS load error for {try_key}: {e}");
                    unreadable = true;
                    break;
                }
            }
        }
        // Before the hold is released, so the save it may start is skipped.
        note_read_result(state, file_id, unreadable);
        if unreadable {
            return;
        }
        // Compare with the Google Drive copy, if signed in (found or not).
        crate::cloud::sync::annotations_loaded(state, file_id);
    });
}

/// Tauri: try central annotations store, then file-adjacent sidecar.
/// Also probes for file-adjacent sidecar existence and sets `had_sidecar` flag.
fn load_annotations_tauri(
    state: crate::state::AppState,
    file_id: u64,
    identity: crate::annotations::FileIdentity,
) {
    use leptos::prelude::Update;

    let key = opfs_key(&identity);
    let file_path = identity.file_path.clone();
    let hold = hold_saves(state, file_id);

    wasm_bindgen_futures::spawn_local(async move {
        // Saves of this file wait until this read is done.
        let _hold = hold;
        // (An inner block, so that the Drive comparison below runs after
        // every way out of it.)
        async {
        // Read file-adjacent sidecar once (if path known) for both existence check and fallback
        let sidecar_yaml = if let Some(ref path) = file_path {
            match tauri_load_sidecar(path).await {
                Ok(yaml) => yaml,
                Err(e) => {
                    log::debug!("Tauri sidecar probe for {path}: {e}");
                    None
                }
            }
        } else {
            None
        };
        let beside_only = match file_path {
            Some(ref path) => tauri_folder_beside(path).await,
            None => false,
        };
        if sidecar_yaml.is_some() || beside_only {
            if let Some(idx) = state.file_idx_for_id(file_id) {
                state.library.files().update(|files| {
                    if let Some(f) = files.get_mut(idx) {
                        f.had_sidecar |= sidecar_yaml.is_some();
                        f.beside_only = beside_only;
                    }
                });
            }
        }

        // An earlier read already found this file's saved annotations.
        // (Annotations added since the file opened do not stop the read:
        // `apply_loaded_sidecar` adds them to the saved ones.)
        if saved_set_applied(file_id) {
            return;
        }

        // Gather BOTH persisted copies, then apply the NEWER one (by
        // modified_at). Previously central was always tried first and won on any
        // hit, so an externally-newer file-adjacent .batm sidecar was ignored —
        // and the next autosave then overwrote it with the stale central copy,
        // silently losing the external edit. Reconcile by timestamp instead.
        let mut keys_to_try = vec![key.clone()];
        let fallback = opfs_fallback_key(&identity.filename, identity.file_size);
        if fallback != key {
            keys_to_try.push(fallback);
        }

        // Best central copy: first hit across the primary then fallback key.
        let mut central: Option<crate::annotations::AnnotationSet> = None;
        let mut central_via_fallback = false;
        let mut central_unreadable = false;
        for (i, try_key) in keys_to_try.iter().enumerate() {
            match tauri_load_central(try_key).await {
                Ok(Some(yaml)) => {
                    match yaml_serde::from_str::<crate::annotations::AnnotationSet>(&yaml) {
                        Ok(loaded) => {
                            loaded.warn_if_future_version();
                            // Another file's set (same name and size): leave
                            // it alone and look on.
                            if !crate::file_identity::saved_identity_agrees(
                                &loaded.file_identity,
                                &identity,
                            ) {
                                log::info!(
                                    "Saved annotations under {try_key} belong to another file; not used"
                                );
                                continue;
                            }
                            central = Some(loaded);
                            central_via_fallback = i > 0;
                        }
                        Err(e) => {
                            log::warn!("Tauri central deserialize error for {try_key}: {e}");
                            central_unreadable = true;
                        }
                    }
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    log::warn!("Tauri central load error for {try_key}: {e}");
                    central_unreadable = true;
                    break;
                }
            }
        }
        // Before the hold is released, so the save it may start is skipped.
        note_read_result(state, file_id, central_unreadable);
        if central_unreadable {
            return;
        }

        let sidecar = sidecar_yaml.as_ref().and_then(|yaml| {
            match yaml_serde::from_str::<crate::annotations::AnnotationSet>(yaml) {
                Ok(loaded) => {
                    loaded.warn_if_future_version();
                    Some(loaded)
                }
                Err(e) => {
                    log::warn!("Tauri sidecar deserialize error: {e}");
                    None
                }
            }
        });

        // A Google Drive copy downloaded while this recording's place was
        // unknown: the central copy is the newer content, whatever the time
        // on the .batm beside the recording says; both get it.
        let drive_copy_first = crate::cloud::sync::local::take_unplaced(&key);
        let (winner, needs_resave) = if beside_only {
            // The .batm beside the recording is the copy. One in the app's
            // folder only (from before the setting) is used and moved there.
            match (sidecar, central) {
                (Some(b), _) => (Some(b), false),
                (None, Some(c)) => (Some(c), true),
                (None, None) => (None, false),
            }
        } else if drive_copy_first && central.is_some() && sidecar.is_some() {
            (central, true)
        } else {
            newer_of_central_and_beside(central, sidecar, central_via_fallback)
        };

        if let Some(loaded) = winner {
            if !apply_saved_set(state, file_id, loaded) {
                return;
            }
            log::debug!("Tauri loaded annotations for file id {file_id} (resave={needs_resave})");
            // Promote to the primary central key when we loaded from the sidecar
            // or a fallback key, so it's found directly next time.
            if needs_resave {
                if let Some(idx) = state.file_idx_for_id(file_id) {
                    save_annotations(state, idx);
                }
            }
        }
        }
        .await;
        // Compare with the Google Drive copy, if signed in.
        crate::cloud::sync::annotations_loaded(state, file_id);
    });
}

/// Desktop: which saved copy of a file's annotations to use, the central
/// copy or the .batm beside the recording, and whether to save it again
/// (to the central copy under the primary key).
///
/// The one with the later `modified_at` wins; the central copy wins ties
/// (equal or absent times), so it stays the source when there is no reason
/// to prefer the other. Both are written together on each save, with the
/// same time. The later time decides only when one was changed alone: the
/// .batm edited outside the app, or the central copy replaced by a Google
/// Drive copy. That is why a Drive copy is also written to the .batm beside
/// the recording when there is one (`cloud::sync`): otherwise the old .batm
/// could carry the later time and be chosen.
pub(crate) fn newer_of_central_and_beside(
    central: Option<crate::annotations::AnnotationSet>,
    beside: Option<crate::annotations::AnnotationSet>,
    central_via_fallback: bool,
) -> (Option<crate::annotations::AnnotationSet>, bool) {
    match (central, beside) {
        (Some(c), Some(b)) => {
            if annotation_is_newer(&b, &c) {
                (Some(b), true)
            } else {
                (Some(c), central_via_fallback)
            }
        }
        (Some(c), None) => (Some(c), central_via_fallback),
        (None, Some(b)) => (Some(b), true),
        (None, None) => (None, false),
    }
}

/// True if `a` has a strictly newer `modified_at` than `b`. `modified_at` is an
/// ISO-8601 string (lexicographic order == chronological). A set with a
/// timestamp beats one without; absent-vs-absent is "not newer" (caller's tie
/// rule applies).
fn annotation_is_newer(
    a: &crate::annotations::AnnotationSet,
    b: &crate::annotations::AnnotationSet,
) -> bool {
    match (&a.modified_at, &b.modified_at) {
        (Some(ta), Some(tb)) => ta > tb,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

// ── Tauri IPC helpers for annotation persistence ──────────────────────

/// Arguments of the annotation commands: a central file key or a sidecar's
/// audio path, and the YAML to write.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AnnotationArgs<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    file_key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    yaml: Option<&'a str>,
}

/// Save annotations to the Tauri central annotations directory.
pub(crate) async fn tauri_save_central(file_key: &str, yaml: &str) -> Result<(), String> {
    crate::tauri_bridge::tauri_invoke_args(
        "write_central_annotations",
        &AnnotationArgs {
            file_key: Some(file_key),
            path: None,
            yaml: Some(yaml),
        },
    )
    .await
}

/// Desktop: whether the folder of the recording at `audio_path` keeps
/// annotations beside its recordings (its `.oversample` file).
pub(crate) async fn tauri_folder_beside(audio_path: &str) -> bool {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Args<'a> {
        audio_path: &'a str,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Reply {
        annotations_beside: bool,
    }
    crate::tauri_bridge::tauri_invoke_typed_args::<_, Reply>(
        "read_folder_settings",
        &Args { audio_path },
    )
    .await
    .map(|r| r.annotations_beside)
    .unwrap_or(false)
}

/// Desktop: turn "annotations beside the recordings" on or off for the
/// folder of the recording at `audio_path` (writes its `.oversample`).
pub(crate) async fn tauri_set_folder_beside(audio_path: &str, beside: bool) -> Result<(), String> {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Args<'a> {
        audio_path: &'a str,
        beside: bool,
    }
    crate::tauri_bridge::tauri_invoke_args(
        "set_folder_annotations_beside",
        &Args { audio_path, beside },
    )
    .await
}

/// Delete a set from the Tauri central annotations directory (no error when
/// it is not there).
pub(crate) async fn tauri_delete_central(file_key: &str) -> Result<(), String> {
    crate::tauri_bridge::tauri_invoke_args(
        "delete_central_annotations",
        &AnnotationArgs {
            file_key: Some(file_key),
            path: None,
            yaml: None,
        },
    )
    .await
}

/// Load annotations from the Tauri central annotations directory.
pub(crate) async fn tauri_load_central(file_key: &str) -> Result<Option<String>, String> {
    crate::tauri_bridge::tauri_invoke_typed_args(
        "read_central_annotations",
        &AnnotationArgs {
            file_key: Some(file_key),
            path: None,
            yaml: None,
        },
    )
    .await
}

/// Save a file-adjacent sidecar via Tauri IPC.
pub(crate) async fn tauri_save_sidecar(path: &str, yaml: &str) -> Result<(), String> {
    crate::tauri_bridge::tauri_invoke_args(
        "write_sidecar",
        &AnnotationArgs {
            file_key: None,
            path: Some(path),
            yaml: Some(yaml),
        },
    )
    .await
}

/// Load a file-adjacent sidecar via Tauri IPC.
pub(crate) async fn tauri_load_sidecar(path: &str) -> Result<Option<String>, String> {
    crate::tauri_bridge::tauri_invoke_typed_args(
        "read_sidecar",
        &AnnotationArgs {
            file_key: None,
            path: Some(path),
            yaml: None,
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::newer_of_central_and_beside;
    use crate::annotations::AnnotationSet;

    fn set(at: &str, region: &str) -> AnnotationSet {
        yaml_serde::from_str(&format!(
            "version: 3\nid: s\nmodified_at: {at}\nfile_identity:\n  filename: a.wav\n  file_size: 1\n\
             annotations:\n- id: {region}\n  type: Region\n  time_start: 1.0\n  time_end: 2.0\n  \
             created_at: {at}\n  modified_at: {at}\n"
        ))
        .unwrap()
    }

    fn region(s: &Option<AnnotationSet>) -> &str {
        s.as_ref().unwrap().annotations[0].id.as_str()
    }

    /// A Google Drive copy (an edit made on another device at 10:00) replaced
    /// the central copy. The .batm beside the recording still holds the old
    /// set, saved here at 11:00. If only the central copy were rewritten,
    /// the old .batm would be chosen at the next open and uploaded back over
    /// the Drive edit; written to both, the Drive copy is chosen.
    #[test]
    fn a_drive_copy_must_also_replace_the_batm_beside_the_recording() {
        let drive = set("2026-11-18T10:00:00.000Z", "from-drive");
        let old_beside = set("2026-11-18T11:00:00.000Z", "old");
        let (chosen, _) = newer_of_central_and_beside(Some(drive.clone()), Some(old_beside), false);
        assert_eq!(
            region(&chosen),
            "old",
            "the hazard: central alone is not enough"
        );
        let (chosen, resave) = newer_of_central_and_beside(Some(drive.clone()), Some(drive), false);
        assert_eq!(region(&chosen), "from-drive");
        assert!(!resave);
    }

    #[test]
    fn central_wins_ties_and_an_edited_batm_wins_when_later() {
        let c = set("2026-11-18T10:00:00.000Z", "central");
        let b = set("2026-11-18T10:00:00.000Z", "beside");
        assert_eq!(
            region(&newer_of_central_and_beside(Some(c.clone()), Some(b), false).0),
            "central"
        );
        let later = set("2026-11-18T12:00:00.000Z", "edited");
        let (chosen, resave) = newer_of_central_and_beside(Some(c), Some(later), false);
        assert_eq!(region(&chosen), "edited");
        assert!(resave);
    }
}
