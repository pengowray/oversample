//! Brings back recordings that were not saved, when a page loads: see
//! `crate::recovery`.
//!
//! On Android they also get into shared storage, as a saved recording does. The
//! app's own `recordings/` folder is one that the user can't open, so it only
//! holds a recording until its copy in shared storage is visible. The page makes
//! that entry with the media-store plugin, and for each recording calls
//! [`copy_to_shared_storage`], then [`delete_app_folder_recording`].

use std::path::{Path, PathBuf};

use tauri::Manager;

use crate::recovery;

/// Scan the crash-recovery directory and finalize any leftover `.wav.part`
/// files. Call once on app startup. Returns the list of recovered recordings;
/// files have already been moved into the save folder (`save_folder`).
///
/// Waits for a recording that is being saved: the page has then been reloaded
/// during the save, and nothing finishes the recording's shared-storage entry.
#[tauri::command]
pub async fn mic_recover_recordings(
    app: tauri::AppHandle,
    saves: tauri::State<'_, crate::cmd_stop::Saves>,
    kept: tauri::State<'_, crate::cmd_stop::KeptParts>,
) -> Result<Vec<recovery::RecoveredRecording>, String> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let (saves, kept) = (saves.inner().clone(), kept.inner().clone());
    let page = kept.new_page();
    tauri::async_runtime::spawn_blocking(move || {
        saves.wait(crate::cmd_stop::SAVE_LIMIT);
        let _turn = ONE_AT_A_TIME.lock();
        // Reloaded again: the list is for the page that is open now.
        if kept.page() != page {
            return Vec::new();
        }
        recover_recordings(&app)
    })
    .await
    .map_err(|e| e.to_string())
}

fn recover_recordings(app: &tauri::AppHandle) -> Vec<recovery::RecoveredRecording> {
    let app_data = match app.path().app_data_dir() {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let dirs =
        crate::save_folder::dirs(app).unwrap_or_else(|_| vec![recovery::recordings_dir(&app_data)]);
    recovery::recover_leftover_recordings(&app_data, &dirs)
}

/// The names of the recordings in the app's own `recordings/` folder. Android only:
/// on the desktop it is a folder that the user can open.
#[tauri::command]
pub fn app_folder_recordings(app: tauri::AppHandle) -> Vec<String> {
    if !cfg!(target_os = "android") {
        return Vec::new();
    }
    app.path()
        .app_data_dir()
        .map(|app_data| recording_names(&recovery::recordings_dir(&app_data)))
        .unwrap_or_default()
}

fn recording_names(folder: &Path) -> Vec<String> {
    let Ok(files) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = files
        .flatten()
        .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|f| f.file_name().into_string().ok())
        .filter(|name| name.ends_with(".wav"))
        .collect();
    names.sort();
    names
}

/// The path of the recording `name` in `folder`. `name` is from the page, so it
/// must be a plain file name.
fn recording_path(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let is_plain = Path::new(name).file_name().is_some_and(|n| n == name);
    if !is_plain || !name.ends_with(".wav") {
        return Err(format!("Not the name of a recording: {name}"));
    }
    Ok(folder.join(name))
}

fn app_folder_path(app: &tauri::AppHandle, name: &str) -> Result<PathBuf, String> {
    let app_data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    recording_path(&recovery::recordings_dir(&app_data), name)
}

/// Copies a recording in the app's own folder to `fd`, a new entry in Android's
/// shared storage. Closes `fd`.
#[tauri::command]
pub async fn copy_to_shared_storage(
    app: tauri::AppHandle,
    name: String,
    fd: i32,
) -> Result<(), String> {
    let fd = crate::recording::SharedFdGuard::new(Some(fd));
    let path = app_folder_path(&app, &name)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut fd = fd;
        let fd = fd.take().ok_or("No shared-storage entry")?;
        crate::cmd_mic::stream_finalized_to_shared_fd(&path, fd).map_err(|e| {
            // Shown to the user: without " (os error 28)".
            let text = e.to_string();
            text.split(" (os error").next().unwrap_or(&text).to_string()
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Deletes a recording from the app's own folder: its copy in shared storage is
/// visible.
#[tauri::command]
pub fn delete_app_folder_recording(app: tauri::AppHandle, name: String) -> Result<(), String> {
    std::fs::remove_file(app_folder_path(&app, &name)?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_recordings_in_the_folder_only() {
        let dir = std::env::temp_dir().join(format!("oversample-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".recovery")).unwrap();
        std::fs::create_dir_all(dir.join("folder.wav")).unwrap();
        for name in [
            "recovered_b.wav",
            "a.wav",
            "a.wav.batm",
            ".recovery/c.wav.part",
        ] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        assert_eq!(recording_names(&dir), ["a.wav", "recovered_b.wav"]);
        assert!(recording_names(&dir.join("missing")).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_path_outside_the_folder_is_refused() {
        let folder = Path::new("/data/app/recordings");
        assert_eq!(
            recording_path(folder, "recovered_a.wav").unwrap(),
            Path::new("/data/app/recordings/recovered_a.wav")
        );
        for name in ["../a.wav", "/etc/a.wav", "b/a.wav", "a.db", "..", ""] {
            assert!(recording_path(folder, name).is_err(), "{name}");
        }
    }
}
