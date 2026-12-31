//! What the apps do with their mics and recordings when the page loads.
//!
//! A mic and its recording are native, so they outlive the page: it can be
//! reloaded, and Android can open the app's screen anew. Nothing in the new page
//! controls them. [`start`] closes such mics, brings back the recordings that were
//! not saved (also those of an app that crashed or was closed by the system), and
//! adds them to the file list.

use oversample_ipc::mic::RecoveredRecording;

use crate::audio::live_recording::{open_recovered, shared_handle};
use crate::audio::mic_backend::{self, SharedEntry};
use crate::audio::streaming_source::FileHandle;
use crate::state::{AppState, LoadingStage};
use crate::tauri_bridge::{command_error_message, tauri_invoke_args, tauri_invoke_typed_no_args};

/// Call once, before anything can open a mic.
pub fn start(state: AppState) {
    if !state.is_tauri {
        return;
    }
    if state.is_mobile_app() {
        wasm_bindgen_futures::spawn_local(delete_hidden_entries());
    }
    // A mic opens after this turn.
    let turn = mic_backend::queue_turn(&state);
    wasm_bindgen_futures::spawn_local(async move {
        let turn = turn.await;
        mic_backend::close_left_open(&state).await;
        drop(turn);
        bring_back(state).await;
        crate::cloud::recordings::after_recovery();
        // It ran for what the last page was doing.
        crate::audio::microphone::stop_foreground_service(&state).await;
    });
}

/// Android: deletes the entries in shared storage that nothing will finish. They
/// are hidden, and recovery has the recordings' own files. Nothing waits for it. Call
/// it before anything can make an entry: it keeps the entries made after the call.
async fn delete_hidden_entries() {
    let deleted = tauri_invoke_typed_no_args::<oversample_ipc::plugins::CleanupResult>(
        "plugin:media-store|cleanupPendingEntries",
    );
    match deleted.await {
        Ok(result) if result.deleted > 0 => {
            log::info!("Deleted {} unfinished shared entries", result.deleted);
        }
        Ok(_) => {}
        Err(e) => log::warn!("cleanupPendingEntries failed: {e}"),
    }
}

async fn bring_back(state: AppState) {
    // Listed first: a recording that this page saves there can be open.
    let earlier = if state.is_mobile_app() {
        tauri_invoke_typed_no_args::<Vec<String>>("app_folder_recordings")
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    // Waits for a recording that is still being saved.
    let recovered = tauri_invoke_typed_no_args::<Vec<RecoveredRecording>>("mic_recover_recordings")
        .await
        .unwrap_or_else(|e| {
            log::warn!("mic_recover_recordings failed: {e}");
            Vec::new()
        });

    let mut report = Report::default();
    for recording in &recovered {
        log::info!("Recovered {}", recording.path);
        let row = state.loading_start(&recording.filename);
        let mut handle = FileHandle::TauriPath(recording.path.clone());
        if !state.is_mobile_app() {
            count(&mut report.recovered, folder_of(&recording.path));
        } else if let Some((uri, folder)) = report.moves(&recording.filename).await {
            handle = shared_handle(uri);
            count(&mut report.recovered, folder);
        }
        state.loading_update(row, LoadingStage::Streaming);
        if let Err(e) = open_recovered(state, handle, recording).await {
            log::error!("Couldn't open {}: {e}", recording.path);
        }
        state.loading_done(row);
    }
    for name in &earlier {
        if let Some((_, folder)) = report.moves(name).await {
            count(&mut report.moved, folder);
        }
    }
    let text = report.text();
    if report.not_moved > 0 {
        state.show_error_toast(text);
    } else if !text.is_empty() {
        state.show_info_toast(text);
    }
}

/// What happened to the recordings, for the message to the user.
#[derive(Default)]
struct Report {
    /// How many were recovered into each folder.
    recovered: Vec<(String, usize)>,
    /// How many earlier ones were moved to each folder of shared storage.
    moved: Vec<(String, usize)>,
    /// How many are still in the app's own folder.
    not_moved: usize,
    /// Why, for the last one.
    reason: String,
    /// Android makes no entries in shared storage, for example because the user
    /// has not allowed storage access. It would be asked for with each recording.
    no_entries: bool,
}

/// Adds one to the count of `folder`.
fn count(counts: &mut Vec<(String, usize)>, folder: String) {
    match counts.iter_mut().find(|(f, _)| *f == folder) {
        Some((_, n)) => *n += 1,
        None => counts.push((folder, 1)),
    }
}

impl Report {
    /// Moves the recording `name` from the app's own folder, which the user can't
    /// open, to shared storage. Returns its address and its folder there. On an
    /// error it stays in the app's folder, and the next start of the app tries
    /// again.
    async fn moves(&mut self, name: &str) -> Option<(String, String)> {
        let error = if self.no_entries {
            None
        } else {
            match mic_backend::create_shared_entry(name.to_string()).await {
                Ok(entry) => {
                    let folder = entry.folder.clone();
                    match move_to(entry, name).await {
                        Ok(uri) => return Some((uri, folder)),
                        Err(e) => Some(e),
                    }
                }
                Err(e) => {
                    self.no_entries = true;
                    Some(e)
                }
            }
        };
        self.not_moved += 1;
        if let Some(e) = error {
            log::error!("{name} stays in the app's own folder: {e}");
            self.reason = e;
        }
        None
    }

    fn text(&self) -> String {
        let recordings = |n: usize| if n == 1 { "recording" } else { "recordings" };
        let them = |n: usize| if n == 1 { "it" } else { "them" };
        let mut text = Vec::new();
        for (folder, n) in &self.recovered {
            text.push(format!(
                "Recovered {n} unsaved {} and saved {} in {folder}",
                recordings(*n),
                them(*n),
            ));
        }
        for (folder, n) in &self.moved {
            text.push(format!(
                "Found {n} {} in the app's own storage and moved {} to {folder}",
                recordings(*n),
                them(*n),
            ));
        }
        if self.not_moved > 0 {
            let what = recordings(self.not_moved);
            text.push(format!(
                "Couldn't move {} {what} out of the app's own storage: {}. The app will keep the \
                 {what} and try again next time it starts.",
                self.not_moved,
                self.reason.trim_end_matches('.'),
            ));
        }
        text.join(". ")
    }
}

/// Moves the recording `name` from the app's own folder to `entry`. Returns its
/// address.
async fn move_to(entry: SharedEntry, name: &str) -> Result<String, String> {
    #[derive(serde::Serialize)]
    struct Copy<'a> {
        name: &'a str,
        fd: i32,
    }
    #[derive(serde::Serialize)]
    struct Delete<'a> {
        name: &'a str,
    }
    let copied = tauri_invoke_args("copy_to_shared_storage", &Copy { name, fd: entry.fd }).await;
    if let Err(e) = copied {
        mic_backend::cancel_shared_entry(Some(entry.uri)).await;
        return Err(command_error_message(&e));
    }
    if !mic_backend::finalize_shared_entry(entry.uri.clone()).await {
        mic_backend::cancel_shared_entry(Some(entry.uri)).await;
        return Err("Android didn't make the file visible".to_string());
    }
    // Before the deletion: the uploader could have the app's own copy open.
    crate::cloud::native_uploads::moved(name, &entry.uri).await;
    if let Err(e) = tauri_invoke_args("delete_app_folder_recording", &Delete { name }).await {
        log::warn!("The app's own copy of {name} was not deleted: {e}");
    }
    Ok(entry.uri)
}

/// The last two parts of the path of a file's folder.
fn folder_of(path: &str) -> String {
    let end = path.rfind(['/', '\\']).unwrap_or(0);
    crate::recording_folder::last_two_parts(&path[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARED: &str = "Recordings/Oversample";

    fn report(recovered: &[&str], moved: &[&str], not_moved: usize) -> String {
        let mut report = Report {
            not_moved,
            reason: "No space left on device".into(),
            ..Default::default()
        };
        for folder in recovered {
            count(&mut report.recovered, folder.to_string());
        }
        for folder in moved {
            count(&mut report.moved, folder.to_string());
        }
        report.text()
    }

    #[test]
    fn the_report_gives_the_number_and_the_folder() {
        assert_eq!(report(&[], &[], 0), "");
        let desktop = folder_of("/home/a/Music/Oversample/recovered_b.wav");
        assert_eq!(
            report(&[&desktop], &[], 0),
            "Recovered 1 unsaved recording and saved it in Music/Oversample"
        );
        assert_eq!(
            report(&[], &[SHARED; 4], 0),
            "Found 4 recordings in the app's own storage and moved them to Recordings/Oversample"
        );
        assert_eq!(
            report(&[], &[], 1),
            "Couldn't move 1 recording out of the app's own storage: No space left on device. \
             The app will keep the recording and try again next time it starts."
        );
        assert_eq!(
            report(&["usb/bats", "Music/Oversample", "usb/bats"], &[], 0),
            "Recovered 2 unsaved recordings and saved them in usb/bats. \
             Recovered 1 unsaved recording and saved it in Music/Oversample"
        );
        let all = report(&[SHARED; 2], &[SHARED], 2);
        assert!(all.starts_with(
            "Recovered 2 unsaved recordings and saved them in Recordings/Oversample. Found 1 "
        ));
        assert!(all.contains("Recordings/Oversample. Couldn't move 2 recordings"));
    }

    #[test]
    fn the_folder_of_a_windows_path() {
        assert_eq!(
            folder_of(r"C:\Users\a\Music\Oversample\r.wav"),
            r"Music\Oversample"
        );
    }
}
