//! Opening the files the user picked or dropped, and giving each audio file
//! the settings from its TASCAM X8 project file (`oversample_core::audio::
//! x8_project`), the 268-byte `.bin` file the recorder saves beside a take's
//! WAV files.
//!
//! In the browser the `.bin` file has to be picked or dropped with the audio
//! files: a web page cannot read other files. In the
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
use web_sys::{DataTransfer, File};

/// File name extensions of the audio files Oversample opens.
const AUDIO_EXTENSIONS: [&str; 8] = ["wav", "w4v", "flac", "mp3", "ogg", "m4a", "m4b", "zc"];

/// The file input's `accept` list: the audio files, and X8 project files.
pub(super) fn accept_list() -> String {
    AUDIO_EXTENSIONS
        .iter()
        .chain(&["bin"])
        .map(|ext| format!(".{ext}"))
        .collect::<Vec<_>>()
        .join(",")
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
}

/// The file name's extension in lower case.
fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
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
            } else {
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

/// Open the files that were dropped on the file list.
pub(super) fn open_dropped(state: AppState, dropped: &DataTransfer) {
    let Some(files) = dropped.files() else {
        return;
    };
    log::info!("Drop: {} file(s)", files.length());
    let sources = (0..files.length())
        .filter_map(|i| files.get(i))
        .map(Source::Web)
        .collect();
    open_files(state, sources, OpenedFrom::Files);
}

#[cfg(test)]
mod tests {
    use super::{accept_list, extension, split_path};

    #[test]
    fn the_picker_offers_audio_and_project_files() {
        assert_eq!(
            accept_list(),
            ".wav,.w4v,.flac,.mp3,.ogg,.m4a,.m4b,.zc,.bin"
        );
    }

    #[test]
    fn names_and_paths() {
        assert_eq!(extension("TASCAM_0001.BIN"), "bin");
        assert_eq!(extension("README"), "");
        assert_eq!(split_path("/card/SOUND/a.wav"), ("/card/SOUND/", "a.wav"));
        assert_eq!(split_path("E:\\SOUND\\a.wav"), ("E:\\SOUND\\", "a.wav"));
        assert_eq!(split_path("a.wav"), ("", "a.wav"));
    }
}
