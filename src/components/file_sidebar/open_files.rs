//! Opening the files the user picked or dropped, and giving each audio file
//! the settings from its TASCAM X8 project file (`oversample_core::audio::
//! x8_project`), the 268-byte `.bin` file the recorder saves beside a take's
//! WAV files.
//!
//! In the browser the `.bin` file has to be picked or dropped with the audio
//! files, or in their folder: a web page cannot read other files. In the
//! desktop app the `.bin` file beside an audio file is read from disk
//! ([`read_x8_project_beside`]). An Android file picker gives no path, so
//! there it works as in the browser.

use super::file_groups::x8_project_stems;
use super::loading::{load_native_file, read_and_load_file, read_file_bytes};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::audio::x8_project::{parse_x8_project, X8Project, X8_PROJECT_LEN};
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DataTransfer, File, FileSystemDirectoryEntry, FileSystemDirectoryReader, FileSystemEntry,
    FileSystemFileEntry,
};

/// File name extensions of the audio files Oversample opens.
const AUDIO_EXTENSIONS: [&str; 8] = ["wav", "w4v", "flac", "mp3", "ogg", "m4a", "m4b", "zc"];

/// The file input's `accept` list: the audio files, and X8 project files.
///
/// Android's file picker goes by the type that a file's owner gives it, and makes
/// one type out of each extension here: audio/x-wav out of .wav. Recordings in
/// Google Drive are audio/wav, and could not be selected. So on Android the list
/// also has all audio types, and the type of files with an unknown extension.
pub(super) fn accept_list(android: bool) -> String {
    let mut list: Vec<String> = AUDIO_EXTENSIONS
        .iter()
        .chain(&["bin"])
        .map(|ext| format!(".{ext}"))
        .collect();
    if android {
        list.extend(["audio/*".to_string(), UNKNOWN_TYPE.to_string()]);
    }
    list.join(",")
}

/// The type of a file whose extension Android does not know, such as .batm.
const UNKNOWN_TYPE: &str = "application/octet-stream";

/// The `accept` list for annotation and project files: `extensions`, and on
/// Android the types that these files have in Google Drive and on the phone.
pub(super) fn accept_text_files(extensions: &str, android: bool) -> String {
    if !android {
        return extensions.to_string();
    }
    format!(
        "{extensions},text/yaml,text/x-yaml,application/yaml,application/x-yaml,\
         application/json,text/plain,{UNKNOWN_TYPE}"
    )
}

/// A file to open.
pub(super) enum Source {
    /// A file from the browser (or the webview).
    Web(File),
    /// A path on this computer, from the desktop app's file dialog.
    Native(String),
}

impl Source {
    fn name(&self) -> String {
        match self {
            Source::Web(file) => file.name(),
            Source::Native(path) => split_path(path).1.to_string(),
        }
    }

    async fn load(self, state: AppState, load_id: u64) -> Result<(), String> {
        match self {
            Source::Web(file) => read_and_load_file(file, state, load_id).await,
            Source::Native(path) => load_native_file(path, state, load_id).await,
        }
    }

    async fn read_x8_project(&self) -> Option<X8Project> {
        match self {
            Source::Web(file) if file.size() == X8_PROJECT_LEN as f64 => {
                parse_x8_project(&read_file_bytes(file).await.ok()?)
            }
            Source::Web(_) => None,
            Source::Native(path) => read_native_x8_project(path).await,
        }
    }
}

/// Where the files to open came from, which decides how a file that cannot
/// be opened is reported.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum OpenedFrom {
    /// The browser's file picker: errors go to the log.
    Picker,
    /// Files dropped on the list, or the desktop app's file dialog: errors
    /// are shown.
    Files,
    /// The files in a dropped folder: errors are shown, and a `.bin` file
    /// that is not an X8 project file is skipped like the folder's other
    /// files.
    Folder,
}

/// The file name's extension in lower case.
fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_audio_name(name: &str) -> bool {
    !name.starts_with('.') && AUDIO_EXTENSIONS.contains(&extension(name).as_str())
}

/// A path's folder, with its last separator, and file name.
fn split_path(path: &str) -> (&str, &str) {
    path.split_at(path.rfind(['/', '\\']).map_or(0, |i| i + 1))
}

/// Open `sources`. An audio file whose X8 project file is among them gets
/// that project file's settings.
pub(super) fn open_files(state: AppState, sources: Vec<Source>, from: OpenedFrom) {
    let (bins, others): (Vec<_>, Vec<_>) = sources
        .into_iter()
        .partition(|s| extension(&s.name()) == "bin");
    // Started before the project files are read, so the file list shows them
    // at once.
    let others: Vec<_> = others
        .into_iter()
        .map(|s| (state.loading_start(&s.name()), s))
        .collect();
    if bins.is_empty() {
        for (load_id, source) in others {
            spawn_local(open_one(state, source, load_id, None, from));
        }
        return;
    }
    spawn_local(async move {
        let mut projects: HashMap<String, X8Project> = HashMap::new();
        for bin in bins {
            let name = bin.name();
            if let Some(project) = bin.read_x8_project().await {
                let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
                projects.insert(stem.to_string(), project);
            } else if from != OpenedFrom::Folder {
                // Not an X8 project file: reported like any other file that
                // is not audio.
                let load_id = state.loading_start(&name);
                spawn_local(open_one(state, bin, load_id, None, from));
            }
        }
        let mut unused: Vec<String> = projects.keys().cloned().collect();
        let only_projects = others.is_empty();
        for (load_id, source) in others {
            let stems = x8_project_stems(&source.name());
            unused.retain(|stem| !stems.contains(stem));
            let project = stems.iter().find_map(|s| projects.get(s)).cloned();
            spawn_local(open_one(state, source, load_id, project, from));
        }
        for stem in unused {
            if !set_on_open_files(state, &stem, &projects[&stem]) && only_projects {
                state.show_error_toast(format!(
                    "Couldn't open {stem}.bin: X8 project files contain no audio. \
                     Open it together with the take's audio files."
                ));
            }
        }
    });
}

async fn open_one(
    state: AppState,
    source: Source,
    load_id: u64,
    project: Option<X8Project>,
    from: OpenedFrom,
) {
    let name = source.name();
    match source.load(state, load_id).await {
        // `loading_id` finds the file this load added: other files may have
        // been added since, so it is not always the last one.
        Ok(()) if project.is_some() => state.library.files().update(|files| {
            if let Some(f) = files.iter_mut().find(|f| f.loading_id == Some(load_id)) {
                f.x8_project = project;
            }
        }),
        Ok(()) => {}
        Err(e) => {
            log::error!("Failed to load {name}: {e}");
            if from != OpenedFrom::Picker {
                state.show_error_toast(format!("Couldn't open {name}: {e}"));
            }
        }
    }
    state.loading_done(load_id);
}

/// Give the project file `stem`.bin's settings to the take's audio files that
/// are already open. Returns whether there are any.
fn set_on_open_files(state: AppState, stem: &str, project: &X8Project) -> bool {
    let is_of_take =
        |f: &crate::state::LoadedFile| x8_project_stems(&f.name).iter().any(|s| s == stem);
    let any = state
        .library
        .files()
        .with_untracked(|files| files.iter().any(is_of_take));
    if any {
        state.library.files().update(|files| {
            for f in files.iter_mut().filter(|f| is_of_take(f)) {
                f.x8_project = Some(project.clone());
            }
        });
    }
    any
}

/// Read the file at `path` as an X8 project file. `None` when there is no
/// such file or it is something else. Reads at most one byte more than a
/// project file has.
async fn read_native_x8_project(path: &str) -> Option<X8Project> {
    let bytes = crate::tauri_bridge::read_file_range(path, 0, X8_PROJECT_LEN as u64 + 1)
        .await
        .ok()?;
    parse_x8_project(&bytes)
}

/// Look for an X8 project file beside the audio file at `path` (desktop app),
/// and give its settings to the open file with the id `file_id`.
pub(super) fn read_x8_project_beside(state: AppState, file_id: u64, path: &str) {
    if path.contains("://") {
        return;
    }
    let (folder, name) = split_path(path);
    let candidates: Vec<String> = x8_project_stems(name)
        .into_iter()
        .map(|stem| format!("{folder}{stem}.bin"))
        .collect();
    spawn_local(async move {
        for candidate in candidates {
            let Some(project) = read_native_x8_project(&candidate).await else {
                continue;
            };
            state.library.files().update(|files| {
                if let Some(f) = files.iter_mut().find(|f| f.id == file_id) {
                    f.x8_project = Some(project);
                }
            });
            return;
        }
    });
}

/// Open what was dropped on the file list: files, and the audio files in each
/// dropped folder. Call it in the drop event, while the browser still gives
/// access to the dropped items.
pub(super) fn open_dropped(state: AppState, dropped: &DataTransfer) {
    let items = dropped.items();
    let mut files = Vec::new();
    for item in (0..items.length()).filter_map(|i| items.get(i)) {
        match item.webkit_get_as_entry() {
            Ok(Some(entry)) if entry.is_directory() => {
                spawn_local(open_folder(state, entry));
            }
            _ => files.extend(item.get_as_file().ok().flatten().map(Source::Web)),
        }
    }
    log::info!("Drop: {} file(s)", files.len());
    open_files(state, files, OpenedFrom::Files);
}

/// Open the audio files in a dropped folder, with the X8 project files there.
/// Files in its subfolders are not opened.
async fn open_folder(state: AppState, folder: FileSystemEntry) {
    let name = folder.name();
    let mut files = match files_in(folder.unchecked_into()).await {
        Ok(files) => files,
        Err(e) => {
            log::error!("Failed to read the folder {name}: {e:?}");
            state.show_error_toast(format!("Couldn't read the folder \"{name}\"."));
            return;
        }
    };
    files.retain(|f| is_audio_name(&f.name()) || extension(&f.name()) == "bin");
    if !files.iter().any(|f| is_audio_name(&f.name())) {
        state.show_error_toast(format!(
            "No audio files directly in the folder \"{name}\". Subfolders are not searched."
        ));
        return;
    }
    files.sort_by_key(|f| f.name());
    open_files(
        state,
        files.into_iter().map(Source::Web).collect(),
        OpenedFrom::Folder,
    );
}

async fn files_in(folder: FileSystemDirectoryEntry) -> Result<Vec<File>, JsValue> {
    let reader: FileSystemDirectoryReader = folder.create_reader();
    let mut files = Vec::new();
    // Each call gives some of the entries (100 in Chrome), and the last call
    // gives none.
    loop {
        let entries = JsFuture::from(js_sys::Promise::new(&mut |resolve, reject| {
            if let Err(e) = reader.read_entries_with_callback_and_callback(&resolve, &reject) {
                let _ = reject.call1(&JsValue::NULL, &e);
            }
        }))
        .await?;
        let entries: js_sys::Array = entries.unchecked_into();
        if entries.length() == 0 {
            return Ok(files);
        }
        for entry in entries.iter() {
            let entry: FileSystemEntry = entry.unchecked_into();
            if !entry.is_file() {
                continue;
            }
            let entry: FileSystemFileEntry = entry.unchecked_into();
            let file = JsFuture::from(js_sys::Promise::new(&mut |resolve, reject| {
                entry.file_with_callback_and_callback(&resolve, &reject);
            }))
            .await?;
            files.push(file.unchecked_into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{accept_list, accept_text_files, extension, is_audio_name, split_path};

    #[test]
    fn the_picker_offers_audio_and_project_files() {
        assert_eq!(
            accept_list(false),
            ".wav,.w4v,.flac,.mp3,.ogg,.m4a,.m4b,.zc,.bin"
        );
    }

    #[test]
    fn androids_picker_offers_files_by_their_type_too() {
        assert_eq!(
            accept_list(true),
            ".wav,.w4v,.flac,.mp3,.ogg,.m4a,.m4b,.zc,.bin,audio/*,application/octet-stream"
        );
        assert_eq!(accept_text_files(".batproj,.yaml", false), ".batproj,.yaml");
        assert_eq!(
            accept_text_files(".batproj,.yaml", true),
            ".batproj,.yaml,text/yaml,text/x-yaml,application/yaml,application/x-yaml,\
             application/json,text/plain,application/octet-stream"
        );
    }

    #[test]
    fn names_and_paths() {
        assert_eq!(extension("TASCAM_0001.BIN"), "bin");
        assert_eq!(extension("README"), "");
        assert!(is_audio_name("261207_0179_3.WAV"));
        assert!(!is_audio_name("._261207_0179_3.wav"));
        assert!(!is_audio_name("261207_0179.bin"));
        assert_eq!(split_path("/card/SOUND/a.wav"), ("/card/SOUND/", "a.wav"));
        assert_eq!(split_path("E:\\SOUND\\a.wav"), ("E:\\SOUND\\", "a.wav"));
        assert_eq!(split_path("a.wav"), ("", "a.wav"));
    }
}
