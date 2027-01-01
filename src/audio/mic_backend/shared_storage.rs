//! Android's shared storage: the entry that a recording is written to. It is hidden until
//! the recording is finished.

use crate::state::store_fields::*;
use crate::state::AppState;
use crate::tauri_bridge::{tauri_invoke_args, tauri_invoke_typed_args};
use leptos::prelude::*;

/// The shared-storage fd to record into: none for a "To memory" recording,
/// which writes no file, so no MediaStore entry is made for it.
pub(super) async fn shared_fd_for_recording(state: &AppState, to_memory: bool) -> Option<i32> {
    if to_memory {
        state.mic.pending_shared_uri().set(None);
        return None;
    }
    try_create_shared_fd(state).await
}

/// On mobile Tauri, ask the MediaStore plugin to create a pending recording entry
/// and return the raw POSIX fd. Returns `None` on non-mobile, or if the call fails.
async fn try_create_shared_fd(state: &AppState) -> Option<i32> {
    if !state.is_mobile_app() {
        return None;
    }
    // Build filename from the live file if available, otherwise generate one
    let filename = state
        .live_index_untracked()
        .and_then(|idx| {
            state
                .library
                .files()
                .with_untracked(|f| f.get(idx).map(|f| f.name.clone()))
        })
        .unwrap_or_else(crate::audio::live_recording::generate_recording_name);

    match create_shared_entry(filename.clone()).await {
        Ok(result) => {
            log::info!(
                "Got shared storage fd={} uri={} for {}",
                result.fd,
                result.uri,
                filename
            );
            // Keep the content:// URI so the finalizer can read the saved file
            // back for display (the recording lives only in public storage).
            state.mic.pending_shared_uri().set(Some(result.uri));
            Some(result.fd)
        }
        Err(e) => {
            log::warn!(
                "createRecordingEntry failed (will fall back to internal storage): {}",
                e
            );
            state.mic.pending_shared_uri().set(None);
            None
        }
    }
}

/// A new MediaStore entry for a recording, which stays hidden until
/// [`finalize_shared_entry`].
pub(crate) struct SharedEntry {
    /// What the native side writes the file through, and closes.
    pub fd: i32,
    pub uri: String,
    /// The folder in shared storage, for the user.
    pub folder: String,
}

/// Makes a [`SharedEntry`]. On an error, the message is one for the user.
pub(crate) async fn create_shared_entry(filename: String) -> Result<SharedEntry, String> {
    let args = oversample_ipc::plugins::CreateRecordingEntryArgs { filename };
    // Android 8 and 9: the first answer can be that the user has just allowed
    // storage access, with no entry made.
    for _ in 0..2 {
        let made: oversample_ipc::plugins::CreateRecordingEntryResult =
            tauri_invoke_typed_args("plugin:media-store|createRecordingEntry", &args)
                .await
                .map_err(|e| crate::tauri_bridge::command_error_message(&e))?;
        if let Some(fd) = made.fd {
            return Ok(SharedEntry {
                fd,
                uri: made.uri,
                folder: made.folder,
            });
        }
    }
    Err("Storage permission denied".to_string())
}

/// After a stop: make the recording's MediaStore entry `uri` visible when the
/// recording was written to it, and delete the entry when it was not. `kept_part`:
/// the native side's own copy, which it keeps for recovery until the entry is
/// visible. Returns false when that copy will be recovered.
pub(super) async fn finish_shared_entry(
    uri: Option<String>,
    saved_path: &str,
    kept_part: Option<String>,
) -> bool {
    if !saved_path.starts_with("shared://") {
        cancel_shared_entry(uri).await;
        return true;
    }
    let visible = finalize_shared_entry(uri.unwrap_or_default()).await;
    let done = visible || kept_part.is_none();
    if let Some(part) = kept_part.filter(|_| visible) {
        #[derive(serde::Serialize)]
        struct Args {
            part: String,
        }
        let args = Args { part };
        if let Err(e) = tauri_invoke_args("shared_copy_is_visible", &args).await {
            log::warn!("shared_copy_is_visible failed: {e}");
        }
    }
    done
}

/// Tell the MediaStore plugin to finalize (set IS_PENDING=0) the recording entry.
/// Returns whether the recording is now visible in shared storage.
pub(crate) async fn finalize_shared_entry(uri: String) -> bool {
    use oversample_ipc::plugins::{FinalizeRecordingEntryResult, RecordingEntryArgs};
    match tauri_invoke_typed_args::<_, FinalizeRecordingEntryResult>(
        "plugin:media-store|finalizeRecordingEntry",
        &RecordingEntryArgs { uri },
    )
    .await
    {
        Ok(result) => result.ok,
        Err(e) => {
            log::warn!("finalizeRecordingEntry failed: {}", e);
            false
        }
    }
}

/// Takes the recording's MediaStore entry out of the app's state, so that only
/// the caller finishes or deletes it.
pub(crate) fn take_shared_uri(state: &AppState) -> Option<String> {
    let uri = state.mic.pending_shared_uri().get_untracked();
    if uri.is_some() {
        state.mic.pending_shared_uri().set(None);
    }
    uri
}

/// Delete a recording's MediaStore entry that nothing was written to, or only a
/// part. Does nothing without an entry.
pub(crate) async fn cancel_shared_entry(uri: Option<String>) {
    let Some(uri) = uri else {
        return;
    };
    let args = oversample_ipc::plugins::RecordingEntryArgs { uri };
    match tauri_invoke_args("plugin:media-store|cancelRecordingEntry", &args).await {
        Ok(_) => log::info!("Cancelled pending shared storage entry"),
        Err(e) => log::warn!("cancelRecordingEntry failed: {}", e),
    }
}
