//! Tells the desktop app which recordings are not saved, so it can ask
//! before the window closes (`src-tauri/src/close_warning.rs`).
//!
//! A recording that is not saved has [`FileStatus::Unsaved`] (a finished one
//! shows "* File unsaved" and Save). A "To memory" recording still running is sent
//! separately, because it has to be stopped before it can be saved.
//!
//! A browser asks before the tab closes or reloads, but only for a recording that would
//! be lost: not for one that the next page lists (`audio/unsaved_list.rs`).

use crate::file_status::FileStatus;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;

/// Whether `file` is a recording that is not saved. One that the user has closed is left
/// out: they were asked then.
fn is_unsaved(file: &LoadedFile) -> bool {
    file.status == FileStatus::Unsaved && file.closing.is_none()
}

/// The finished recordings that are not saved, and the "To memory" recording
/// still running, if any. A running "To file" recording is left out: its
/// audio is on disk and is recovered at the next start.
fn unsaved(state: AppState) -> (Vec<String>, Option<String>) {
    let live = state.live_index();
    let to_memory = !state.is_tauri || state.recording_to_memory();
    state.library.files().with(|files| {
        let names = files
            .iter()
            .enumerate()
            .filter(|(i, f)| is_unsaved(f) && Some(*i) != live)
            .map(|(_, f)| f.name.clone())
            .collect();
        let running = live
            .and_then(|i| files.get(i))
            .filter(|f| is_unsaved(f) && to_memory)
            .map(|f| f.name.clone());
        (names, running)
    })
}

/// Warn before a recording that is not saved is lost. The desktop app is
/// sent the recordings' names whenever they change, starting with the list
/// at startup. A browser shows its own "Leave site?" box when the tab is
/// closed or reloaded. Android: nothing.
pub fn watch(state: AppState) {
    if !state.is_tauri {
        watch_browser(state);
        return;
    }
    if !crate::recording_folder::is_desktop(state) {
        return;
    }
    let unsaved = Memo::new(move |_| unsaved(state));
    // Numbered, so the native side keeps the newest list if two calls arrive
    // out of order. Starts from the clock (in thousandths of a millisecond),
    // so after a page reload the new page's lists replace the old page's.
    let mut seq: u64 = (js_sys::Date::now() as u64).saturating_mul(1000);
    Effect::new(move |_| {
        let (names, running) = unsaved.get();
        seq += 1;
        let args = Args {
            names,
            running,
            seq,
        };
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(e) =
                crate::tauri_bridge::tauri_invoke_args("set_unsaved_recordings", &args).await
            {
                log::warn!("set_unsaved_recordings: {e}");
            }
        });
    });
}

/// Browser: ask before the tab closes or reloads while a recording would be lost. One
/// that is being made would be: its newest sound is not stored yet. The browser writes
/// the box's text itself.
fn watch_browser(state: AppState) {
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::JsCast;
    let Some(window) = web_sys::window() else {
        return;
    };
    let on_unload = Closure::<dyn Fn(web_sys::BeforeUnloadEvent)>::new(
        move |ev: web_sys::BeforeUnloadEvent| {
            let any = state.library.files().try_with_untracked(|files| {
                let is_kept = |f: &LoadedFile| untrack(|| crate::opfs_audio::is_kept(f.id));
                files.iter().any(|f| is_unsaved(f) && !is_kept(f))
            });
            if any == Some(true) {
                ev.prevent_default();
                ev.set_return_value("unsaved recording");
            }
        },
    );
    let _ =
        window.add_event_listener_with_callback("beforeunload", on_unload.as_ref().unchecked_ref());
    on_unload.forget();
}

#[derive(serde::Serialize)]
struct Args {
    names: Vec<String>,
    running: Option<String>,
    seq: u64,
}
