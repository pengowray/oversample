use crate::annotations::AudioFileMetadata;
use crate::components::icons::Icon;
use crate::components::off_button::OffButton;
use crate::format_time::format_duration_compact;
use crate::off::Off;
use crate::opfs;
use crate::project::BatProject;
use crate::project_store;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

/// Helper: build AudioFileMetadata from a LoadedFile.
/// The rate and duration the file opens with, as in its annotation files,
/// also while the user has changed its time-expansion correction
/// ([`crate::te_correction`]).
fn audio_meta_from_loaded(f: &crate::state::LoadedFile) -> AudioFileMetadata {
    let mut meta = AudioFileMetadata::from_audio(&f.audio, f.cached_peak_db, f.cached_full_peak_db);
    if let Some(rc) = crate::te_correction::to_file_rate(f) {
        rc.audio_metadata(&mut meta);
    }
    meta
}

/// Index in `open` of the open file that is the same file as `pf`
/// ([`crate::annotations::FileIdentity::is_same_file`]), or None when it is not open.
fn open_file_index(
    open: &[crate::state::LoadedFile],
    pf: &crate::project::ProjectFile,
) -> Option<usize> {
    open.iter().position(|lf| {
        let is_same = lf
            .identity
            .as_ref()
            .is_some_and(|id| pf.identity.is_same_file(id))
            // An A2O clip fetched again is the same clip, whatever bytes
            // the server sent this time.
            || (pf.origin_clip.is_some() && lf.origin_clip == pf.origin_clip);
        is_same && lf.closing.is_none()
    })
}

/// Add open files that are not in the project to it, with where each came
/// from when it is an A2O clip: every open file, or only the one with id
/// `only`. Returns how many were added. A file whose identity is not worked
/// out yet is left for the next call.
pub(crate) fn add_open_files_to_project(state: AppState, only: Option<u64>) -> usize {
    let loaded = state.library.files().get_untracked();
    let mut added = 0;
    state.project.current().update(|p| {
        let Some(proj) = p else { return };
        let wanted =
            |f: &&crate::state::LoadedFile| f.closing.is_none() && only.is_none_or(|id| f.id == id);
        for f in loaded.iter().filter(wanted) {
            let Some(identity) = &f.identity else {
                continue;
            };
            if proj
                .find_open_file(Some(identity), f.origin_clip.as_ref())
                .is_some()
            {
                continue;
            }
            let idx = proj.add_file(identity.clone(), Some(audio_meta_from_loaded(f)));
            proj.files[idx].origin_clip = f.origin_clip.clone();
            added += 1;
        }
    });
    if added > 0 {
        state.project.dirty().set(true);
    }
    added
}

/// Put the open A2O clip with id `file_id` in a project, and save it:
///
/// - with no project open, a new project named `name` that holds the clip;
/// - with a project open that already has an A2O clip, that project;
/// - with any other project open, nothing. That project is the user's own,
///   and the panel's "Add to project" banner offers the clip instead.
///
/// The clip's identity must be worked out already.
pub(crate) fn put_a2o_clip_in_project(state: AppState, file_id: u64, name: String) {
    let open = state.project.current().with_untracked(|p| {
        p.as_ref()
            .map(|proj| proj.files.iter().any(|f| f.origin_clip.is_some()))
    });
    match open {
        None => {
            let mut proj = BatProject::new();
            proj.name = Some(name);
            state.project.current().set(Some(proj));
        }
        Some(true) => {}
        Some(false) => return,
    }
    if add_open_files_to_project(state, Some(file_id)) > 0 || open.is_none() {
        state.project.dirty().set(true);
        save_project_async(state);
    }
}

/// Save the current project to OPFS (fire-and-forget).
pub(crate) fn save_project_async(state: AppState) {
    use std::cell::Cell;
    // Single-flight guard. Without it, the 2s autosave timer and a manual Save
    // (or a second autosave) can run two concurrent writes to the SAME project
    // file — last finisher wins, possibly with stale data. While a save is in
    // flight we just record that another is wanted and coalesce it afterward.
    thread_local! {
        static SAVING: Cell<bool> = const { Cell::new(false) };
        static PENDING: Cell<bool> = const { Cell::new(false) };
    }
    if SAVING.with(|s| s.get()) {
        PENDING.with(|p| p.set(true));
        return;
    }

    let proj = match state.project.current().get_untracked() {
        Some(p) => p,
        None => return,
    };
    SAVING.with(|s| s.set(true));
    // Clear `dirty` BEFORE the await, not after. The snapshot `proj` is frozen
    // here; any edit made DURING the write re-marks dirty, and the follow-up
    // pass below saves that newer state — so edits during a save are never lost.
    state.project.dirty().set(false);
    state.project.save_status().set("Saving...");
    spawn_local(async move {
        let result = project_store::save_project(&proj).await;
        SAVING.with(|s| s.set(false));
        let ok = result.is_ok();
        match result {
            Ok(()) => {
                state.project.save_status().set("Saved");
                // Clear "Saved" after 3 seconds
                let cb = wasm_bindgen::closure::Closure::once(move || {
                    if state.project.save_status().get_untracked() == "Saved" {
                        state.project.save_status().set("");
                    }
                });
                let _ = web_sys::window()
                    .unwrap()
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        cb.as_ref().unchecked_ref(),
                        3000,
                    );
                cb.forget();
            }
            Err(e) => {
                log::error!("Failed to save project: {e}");
                // The write didn't land — restore dirty so the next autosave
                // (2s debounce) retries instead of leaving it falsely "clean".
                state.project.dirty().set(true);
                state.project.save_status().set("");
            }
        }
        // Coalesced follow-up: a save requested while busy (PENDING), or an edit
        // that arrived during the write (dirty re-set), needs one more pass.
        // Only chain after a SUCCESSFUL save — on failure dirty is already true
        // and the 2s autosave retries, so recursing here would tight-loop.
        let pending = PENDING.with(|p| p.replace(false));
        if ok
            && (pending || state.project.dirty().get_untracked())
            && state.project.current().with_untracked(|p| p.is_some())
        {
            save_project_async(state);
        }
    });
}

#[component]
pub fn ProjectPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    view! {
        <div class="project-panel">
            {move || {
                let project = state.project.current().get();
                match project {
                    Some(proj) => view! { <ProjectView project=proj /> }.into_any(),
                    None => view! { <NoProjectView /> }.into_any(),
                }
            }}
        </div>
    }
}

// ─── No project open ────────────────────────────────────────────────────────

#[component]
fn NoProjectView() -> impl IntoView {
    let state = expect_context::<AppState>();
    let project_list: RwSignal<Option<Vec<project_store::ProjectSummary>>> = RwSignal::new(None);
    let loading_list = RwSignal::new(false);

    // A project arrived from Google Drive: reload the list if it is shown.
    Effect::new(move |prev: Option<u32>| {
        let n = state.drive.projects_changed().get();
        if prev.is_some_and(|p| p != n) && project_list.get_untracked().is_some() {
            spawn_local(async move {
                if let Ok(projects) = project_store::list_projects().await {
                    if project_list.try_get_untracked().flatten().is_some() {
                        project_list.set(Some(projects));
                    }
                }
            });
        }
        n
    });

    let on_create = move |_: web_sys::MouseEvent| {
        let files = state.library.files().get_untracked();
        let mut proj = BatProject::new();
        for f in files.iter().filter(|f| f.closing.is_none()) {
            if let Some(ref identity) = f.identity {
                let idx = proj.add_file(identity.clone(), Some(audio_meta_from_loaded(f)));
                proj.files[idx].origin_clip = f.origin_clip.clone();
            }
        }
        state.project.current().set(Some(proj.clone()));
        state.project.dirty().set(true);
        save_project_async(state);
    };

    let on_load_click = move |_: web_sys::MouseEvent| {
        // Toggle the project list picker
        if project_list.get_untracked().is_some() {
            project_list.set(None);
            return;
        }
        loading_list.set(true);
        spawn_local(async move {
            match project_store::list_projects().await {
                Ok(projects) => {
                    if projects.is_empty() {
                        log::info!("No saved projects found");
                        project_list.set(Some(Vec::new()));
                    } else {
                        project_list.set(Some(projects));
                    }
                }
                Err(e) => log::error!("Failed to list projects: {e}"),
            }
            loading_list.set(false);
        });
    };

    // Import .batproj from file
    let import_ref = NodeRef::<leptos::html::Input>::new();
    let on_import_click = move |_: web_sys::MouseEvent| {
        if let Some(input) = import_ref.get() {
            let el: &web_sys::HtmlInputElement = input.as_ref();
            el.click();
        }
    };
    let on_import_change = move |ev: web_sys::Event| {
        let target = ev.target().unwrap();
        let input: web_sys::HtmlInputElement = target.unchecked_into();
        let Some(file_list) = input.files() else {
            return;
        };
        let Some(file) = file_list.get(0) else { return };
        spawn_local(async move {
            let text_promise = file.text();
            let text = wasm_bindgen_futures::JsFuture::from(text_promise).await;
            match text {
                Ok(val) => {
                    if let Some(yaml_str) = val.as_string() {
                        match yaml_serde::from_str::<BatProject>(&yaml_str) {
                            Ok(proj) => {
                                state.project.current().set(Some(proj));
                                // Unsaved until the write to this app's
                                // storage succeeds.
                                state.project.dirty().set(true);
                                save_project_async(state);
                            }
                            Err(e) => log::error!("Failed to parse .batproj: {e}"),
                        }
                    }
                }
                Err(e) => log::error!("Failed to read file: {e:?}"),
            }
        });
        input.set_value("");
    };

    view! {
        <div class="project-panel-empty">
            <p>"No project open"</p>
            <p class="project-panel-hint">"Create a project to group files, define sequences, and share settings."</p>
            <input
                node_ref=import_ref
                type="file"
                accept=super::open_files::accept_text_files(
                    ".batproj,.yaml,.yml",
                    crate::tauri_bridge::is_android(),
                )
                style="display:none"
                on:change=on_import_change
            />
            <div class="project-panel-actions">
                <OffButton class="project-btn"
                    on_press=Callback::new(on_create)
                    off=Signal::derive(move || {
                        let none = state
                            .library
                            .files()
                            .with(|files| files.iter().all(|f| f.closing.is_some()));
                        none.then_some(Off::NoRecording)
                    })
                    title="Create a new project from loaded files"
                >"Create project"</OffButton>
                <button class="project-btn project-btn-secondary" on:click=on_load_click
                    title="Load a previously saved project"
                >{move || if loading_list.get() { "Loading..." } else { "Load project" }}</button>
                <button class="project-btn project-btn-secondary" on:click=on_import_click
                    title="Import a .batproj file"
                >"Import .batproj"</button>
            </div>
            {move || {
                let list = project_list.get();
                match list {
                    None => view! { <span></span> }.into_any(),
                    Some(projects) if projects.is_empty() => {
                        view! { <p class="project-panel-hint">"No saved projects found."</p> }.into_any()
                    }
                    Some(projects) => {
                        let items: Vec<_> = projects.iter().map(|summary| {
                            let id = summary.id.clone();
                            let id_load = id.clone();
                            let id_del = id.clone();
                            let display = summary.name.clone().unwrap_or_else(|| format!("Untitled ({}...)", &id[..8.min(id.len())]));
                            let file_count = summary.file_count;
                            let date = summary.modified_at.as_deref()
                                .or(summary.created_at.as_deref())
                                .and_then(|d: &str| d.get(..10))
                                .unwrap_or("")
                                .to_string();
                            let on_load = move |_: web_sys::MouseEvent| {
                                let id = id_load.clone();
                                spawn_local(async move {
                                    match project_store::load_project(&id).await {
                                        Ok(Some(proj)) => {
                                            state.project.current().set(Some(proj));
                                            state.project.dirty().set(false);
                                            project_list.set(None);
                                        }
                                        Ok(None) => log::warn!("Project {id} not found"),
                                        Err(e) => log::error!("Failed to load project: {e}"),
                                    }
                                });
                            };
                            let on_delete = move |ev: web_sys::MouseEvent| {
                                ev.stop_propagation();
                                let id = id_del.clone();
                                spawn_local(async move {
                                    match project_store::delete_project(&id).await {
                                        Ok(()) => {
                                            // Refresh list
                                            match project_store::list_projects().await {
                                                Ok(updated) => project_list.set(Some(updated)),
                                                Err(e) => log::error!("Failed to refresh list: {e}"),
                                            }
                                        }
                                        Err(e) => log::error!("Failed to delete project: {e}"),
                                    }
                                });
                            };
                            view! {
                                <div class="project-list-item" on:click=on_load>
                                    <div class="project-list-item-name">{display}</div>
                                    <div class="project-list-item-meta">
                                        <span>{format!("{file_count} file(s)")}</span>
                                        {if !date.is_empty() {
                                            Some(view! { <span class="project-list-item-date">{date}</span> })
                                        } else {
                                            None
                                        }}
                                        <button class="project-list-item-delete" on:click=on_delete
                                            title="Delete this project"
                                        ><Icon kind=Icon::Trash /></button>
                                    </div>
                                </div>
                            }
                        }).collect();
                        view! { <div class="project-list-picker">{items}</div> }.into_any()
                    }
                }
            }}
        </div>
    }
}

// ─── Project open ───────────────────────────────────────────────────────────

#[component]
fn ProjectView(project: BatProject) -> impl IntoView {
    let state = expect_context::<AppState>();
    let proj_name = project.name.clone().unwrap_or_default();
    let file_count = project.files.len();
    let created = project.created_at.clone().unwrap_or_default();
    let has_tauri_metadata = project.files.iter().any(|f| f.metadata_from_tauri);
    let notes_text = project.notes.clone().unwrap_or_default();
    let seq_count = project.sequences.len();
    let mt_count = project.multitrack_groups.len();
    let _timeline_count = project.timelines.len();
    let timelines_clone = project.timelines.clone();

    // Track which project files are currently loaded
    let mut loaded_files = state.library.files().get_untracked();
    loaded_files.retain(|f| f.closing.is_none());
    let file_statuses: Vec<(crate::project::ProjectFile, bool)> = project
        .files
        .iter()
        .map(|pf| {
            let is_loaded = open_file_index(&loaded_files, pf).is_some();
            (pf.clone(), is_loaded)
        })
        .collect();
    let loaded_count = file_statuses.iter().filter(|(_, loaded)| *loaded).count();
    // A2O clips of the project that are not open: they can be fetched again.
    let missing_clips: Vec<crate::a2o::ClipRef> = file_statuses
        .iter()
        .filter(|(_, loaded)| !*loaded)
        .filter_map(|(pf, _)| pf.origin_clip.clone())
        .collect();
    let missing_clip_count = missing_clips.len();
    let fetching_clips = RwSignal::new(false);
    let on_fetch_clips = move |_: web_sys::MouseEvent| {
        if fetching_clips.get_untracked() {
            return;
        }
        fetching_clips.set(true);
        let clips = missing_clips.clone();
        spawn_local(async move {
            let mut failed = 0;
            for clip in &clips {
                if let Err(e) = crate::a2o::open_saved_clip(state, clip).await {
                    log::error!("A2O clip of recording {} failed: {e}", clip.recording_id);
                    failed += 1;
                }
            }
            if failed > 0 {
                state.show_error_toast(format!(
                    "Could not get {failed} of {} clips from A2O",
                    clips.len()
                ));
            }
            fetching_clips.try_set(false);
            // Draw the file list again: the clips are open now.
            state.project.current().update(|_| {});
        });
    };

    // Check for loaded files not yet in the project
    let new_files_count = {
        let proj_clone = project.clone();
        loaded_files
            .iter()
            .filter(|lf| {
                lf.identity.is_some()
                    && proj_clone
                        .find_open_file(lf.identity.as_ref(), lf.origin_clip.as_ref())
                        .is_none()
            })
            .count()
    };

    // ── Event handlers ──

    let on_name_change = move |ev: web_sys::Event| {
        let target = ev.target().unwrap();
        let input: web_sys::HtmlInputElement = target.unchecked_into();
        let new_name = input.value();
        state.project.current().update(|p| {
            if let Some(proj) = p {
                proj.name = if new_name.is_empty() {
                    None
                } else {
                    Some(new_name)
                };
                proj.touch();
            }
        });
        state.project.dirty().set(true);
    };

    let on_notes_change = move |ev: web_sys::Event| {
        let target = ev.target().unwrap();
        let textarea: web_sys::HtmlTextAreaElement = target.unchecked_into();
        let new_notes = textarea.value();
        state.project.current().update(|p| {
            if let Some(proj) = p {
                proj.notes = if new_notes.is_empty() {
                    None
                } else {
                    Some(new_notes)
                };
                proj.touch();
            }
        });
        state.project.dirty().set(true);
    };

    let on_save = move |_: web_sys::MouseEvent| {
        save_project_async(state);
    };

    let on_export = move |_: web_sys::MouseEvent| {
        let proj = state.project.current().get_untracked();
        if let Some(proj) = proj {
            match project_store::export_project_yaml(&proj) {
                Ok(yaml) => {
                    download_text(
                        &yaml,
                        &format!("{}.batproj", proj.name.as_deref().unwrap_or("project")),
                    );
                }
                Err(e) => log::error!("Failed to export project: {e}"),
            }
        }
    };

    let on_close = move |_: web_sys::MouseEvent| {
        if state.project.dirty().get_untracked() {
            let window = web_sys::window().unwrap();
            if !window
                .confirm_with_message("You have unsaved changes. Close project anyway?")
                .unwrap_or(true)
            {
                return;
            }
        }
        state.project.current().set(None);
        state.project.dirty().set(false);
        state.project.save_status().set("");
    };

    // Merge .batm sidecars from loaded files into the project
    let merge_status: RwSignal<Option<String>> = RwSignal::new(None);
    let on_merge_batm = move |_: web_sys::MouseEvent| {
        merge_status.set(Some("Scanning...".to_string()));
        spawn_local(async move {
            let loaded = state.library.files().get_untracked();
            let mut merged_count = 0u32;
            let mut skipped = 0u32;

            for f in loaded.iter().filter(|f| f.closing.is_none()) {
                let Some(ref identity) = f.identity else {
                    continue;
                };
                let key = opfs::opfs_key(identity);

                // Check if already merged (by current key OR stable identity)
                let already = state.project.current().with_untracked(|p| {
                    p.as_ref()
                        .is_some_and(|proj| proj.was_merged(&key, identity))
                });
                if already {
                    skipped += 1;
                    continue;
                }

                // Try to load the .batm
                match opfs::load_batm_by_key(&key).await {
                    Ok(Some(set)) => {
                        let did_merge = state
                            .project
                            .current()
                            .try_update(|p| {
                                p.as_mut().is_some_and(|proj| proj.merge_batm(&set, &key))
                            })
                            .unwrap_or(false);
                        if did_merge {
                            merged_count += 1;
                            state.project.dirty().set(true);
                        }
                    }
                    Ok(None) => {} // No sidecar for this file
                    Err(e) => log::warn!("Failed to load .batm {key}: {e}"),
                }
            }

            let msg = if merged_count > 0 {
                format!("Added annotations from {merged_count} file(s)")
            } else if skipped > 0 {
                "Already merged".to_string()
            } else {
                "No saved annotations found".to_string()
            };
            merge_status.set(Some(msg));
        });
    };

    let merge_count = project.merge_history.len();

    // Add new loaded files that aren't in the project yet
    let on_sync_files = move |_: web_sys::MouseEvent| {
        add_open_files_to_project(state, None);
    };

    // ── File selection for timeline creation ──

    let selected_proj_indices: RwSignal<Vec<usize>> = RwSignal::new(Vec::new());

    let file_statuses_sv = StoredValue::new(file_statuses.clone());
    // Project file index → where the file is in the list of open files now: its place
    // changes when another file is closed.
    let runtime_of = move |pi: usize| {
        file_statuses_sv.with_value(|statuses| {
            let (pf, _) = statuses.get(pi).filter(|(_, is_loaded)| *is_loaded)?;
            let files = state.library.files();
            files.with_untracked(|files| open_file_index(files, pf))
        })
    };

    let on_create_timeline = move |_: web_sys::MouseEvent| {
        let sel = selected_proj_indices.get_untracked();
        let runtime_indices: Vec<usize> = sel.iter().filter_map(|&pi| runtime_of(pi)).collect();
        if runtime_indices.len() < 2 {
            return;
        }
        if !crate::timeline::create(&state, runtime_indices) {
            return;
        }
        selected_proj_indices.set(Vec::new());
    };

    // ── Build file items ──

    // The list is rebuilt when the open timeline or its order changes: while
    // a timeline is open and its files have an order, they are listed first,
    // in that order, each with buttons that move it (as in the Files tab).
    let file_items = move || {
        let arrangement = state.timeline.arrangement().get();
        let tl_runtime: Vec<usize> = if state.timeline.active().with(|t| t.is_some())
            && !matches!(arrangement, crate::project::Arrangement::RecordingTime)
        {
            state.timeline.clip_file_indices().get()
        } else {
            Vec::new()
        };
        let statuses = file_statuses_sv.get_value();
        let first: Vec<usize> = tl_runtime
            .iter()
            .filter_map(|&ri| (0..statuses.len()).find(|&pi| runtime_of(pi) == Some(ri)))
            .collect();
        let shown: Vec<usize> = first
            .iter()
            .copied()
            .chain((0..statuses.len()).filter(|pi| !first.contains(pi)))
            .collect();
        let tl_last = tl_runtime.len().saturating_sub(1);
        shown.into_iter().map(|pi| {
        let (pf, is_loaded) = &statuses[pi];
        // This file's place on the open timeline.
        let tl_pos = runtime_of(pi).and_then(|ri| tl_runtime.iter().position(|&x| x == ri));
        let filename = pf.identity.filename.clone();
        let duration = pf.audio_metadata.as_ref().map(|m| m.duration_secs);
        let sample_rate = pf.audio_metadata.as_ref().map(|m| m.sample_rate);
        let has_annotations = !pf.annotations.is_empty();
        let has_noise = pf.noise_profile.is_some();
        let time_offset = pf.time_offset_secs;
        let from_tauri = pf.metadata_from_tauri;
        let loaded = *is_loaded;

        let is_selected = move || selected_proj_indices.with(|sel| sel.contains(&pi));
        let on_click = move |ev: web_sys::MouseEvent| {
            if !loaded { return; } // Can't select unloaded files
            let ctrl = ev.ctrl_key() || ev.meta_key();
            let shift = ev.shift_key();

            if ctrl {
                selected_proj_indices.update(|sel| {
                    if let Some(pos) = sel.iter().position(|&x| x == pi) {
                        sel.remove(pos);
                    } else {
                        sel.push(pi);
                    }
                });
            } else if shift {
                let anchor = selected_proj_indices.with_untracked(|sel| sel.first().copied().unwrap_or(0));
                let (lo, hi) = if anchor <= pi { (anchor, pi) } else { (pi, anchor) };
                selected_proj_indices.set((lo..=hi).collect());
            } else {
                selected_proj_indices.set(vec![pi]);
            }
        };

        view! {
            <div
                class=move || {
                    let mut cls = if loaded { "project-file-item".to_string() } else { "project-file-item missing".to_string() };
                    if is_selected() { cls.push_str(" selected"); }
                    cls
                }
                on:click=on_click
            >
                <div class="project-file-name">
                    {if !loaded {
                        Some(view! { <span class="project-file-status" title="Not loaded">{"\u{25CB} "}</span> })
                    } else {
                        Some(view! { <span class="project-file-status loaded" title="Loaded">{"\u{25CF} "}</span> })
                    }}
                    <span class="project-file-name-text">{filename}</span>
                    {tl_pos.map(|pos| view! {
                        <crate::components::timeline_rows::TimelineMoveButtons pos=pos last=tl_last />
                    })}
                    {if from_tauri {
                        Some(view! { <span class="file-badge badge-fact file-badge-tauri" title="Metadata from desktop">"T"</span> })
                    } else {
                        None
                    }}
                </div>
                <div class="project-file-info">
                    {duration.map(format_duration_compact).unwrap_or_default()}
                    {sample_rate.map(|sr| format!("  {}kHz", sr / 1000)).unwrap_or_default()}
                    {if has_annotations { " annot." } else { "" }}
                    {if has_noise { " NR" } else { "" }}
                    {if time_offset != 0.0 { format!("  offset {}", crate::format_time::format_relative_label(time_offset, 0.1)) } else { String::new() }}
                </div>
            </div>
        }
        }).collect::<Vec<_>>()
    };

    let created_short = created.get(..10).unwrap_or(&created).to_string();

    // ── View ──

    view! {
        <div class="project-view">
            // Name
            <div class="project-name-row">
                <input
                    type="text"
                    class="project-name-input"
                    value=proj_name
                    placeholder="Project name"
                    on:change=on_name_change
                />
            </div>

            // Meta line
            <div class="project-meta">
                <span>{format!("{file_count} file(s)")}</span>
                {if loaded_count < file_count {
                    Some(view! { <span class="project-meta-warn">{format!(" ({} missing)", file_count - loaded_count)}</span> })
                } else {
                    None
                }}
                <span class="project-meta-sep">{"\u{00B7}"}</span>
                <span title=format!("Created: {created}")>{created_short}</span>
                {move || {
                    let dirty = state.project.dirty().get();
                    let status = state.project.save_status().get();
                    if !status.is_empty() {
                        let cls = if status == "Saved" { "project-save-status saved" } else { "project-save-status" };
                        view! { <span class=cls>{format!(" {status}")}</span> }.into_any()
                    } else if dirty {
                        view! { <span class="project-unsaved">" (unsaved)"</span> }.into_any()
                    } else {
                        view! { <span></span> }.into_any()
                    }
                }}
            </div>

            // Detected groupings
            {if seq_count > 0 || mt_count > 0 {
                let parts: Vec<String> = [
                    if seq_count > 0 { Some(format!("{seq_count} sequence(s)")) } else { None },
                    if mt_count > 0 { Some(format!("{mt_count} multitrack group(s)")) } else { None },
                ].into_iter().flatten().collect();
                Some(view! {
                    <div class="project-groupings">
                        {parts.join(", ")}
                    </div>
                })
            } else {
                None
            }}

            // Tauri hint
            {if !state.is_tauri && !has_tauri_metadata {
                Some(view! {
                    <div class="project-tauri-hint">
                        "Desktop version of this app has better date-time handling for files."
                    </div>
                })
            } else {
                None
            }}

            // New files banner
            {if new_files_count > 0 {
                Some(view! {
                    <div class="project-new-files-banner">
                        <span>{format!("{new_files_count} loaded file(s) not in project")}</span>
                        <button class="project-btn-inline" on:click=on_sync_files>"Add to project"</button>
                    </div>
                })
            } else {
                None
            }}

            // A2O clips that are not open
            {(missing_clip_count > 0).then(|| view! {
                <div class="project-new-files-banner">
                    <span>{if missing_clip_count == 1 {
                        "1 A2O clip is not open".to_string()
                    } else {
                        format!("{missing_clip_count} A2O clips are not open")
                    }}</span>
                    <button class="project-btn-inline" on:click=on_fetch_clips
                        disabled=move || fetching_clips.get()
                        title="Download these clips from the Australian Acoustic Observatory again"
                    >{move || if fetching_clips.get() { "Getting\u{2026}" } else { "Get from A2O" }}</button>
                </div>
            })}

            // File list
            <div class="project-file-list">
                <div class="project-section-header">"Files"
                    <span class="project-section-hint">" (Ctrl/Shift-click to select)"</span>
                </div>
                // Timeline creation bar
                {move || {
                    let sel_count = selected_proj_indices.with(|s| s.len());
                    if sel_count >= 2 {
                        view! {
                            <div class="timeline-create-bar">
                                <span>{format!("{} files selected", sel_count)}</span>
                                <button class="timeline-create-btn" on:click=on_create_timeline
                                    title="Create a stitched timeline from selected files"
                                >"Create Timeline"</button>
                            </div>
                        }.into_any()
                    } else if sel_count == 1 {
                        view! {
                            <div class="timeline-create-bar">
                                <span>"Select more files for timeline"</span>
                            </div>
                        }.into_any()
                    } else {
                        view! { <span></span> }.into_any()
                    }
                }}
                {file_items}
            </div>

            // Timelines
            {
                let timeline_items: Vec<_> = timelines_clone.iter().map(|tl| {
                    let label = tl.label.clone().unwrap_or_else(|| format!("Timeline ({})", tl.entries.len()));
                    let entry_count = tl.entries.len();
                    let tl_entries = tl.entries.clone();
                    let tl_id = tl.id.clone();
                    let tl_id_open = tl.id.clone();
                    // A project saved before arrangements existed has none:
                    // the app then picks one and puts the files in name order.
                    let tl_arrangement = tl.arrangement;

                    // Activate this saved timeline
                    let on_activate = move |_: web_sys::MouseEvent| {
                        let files = state.library.files().get_untracked();
                        let proj = state.project.current().get_untracked();
                        let Some(proj) = proj else { return };

                        // Map project file indices → runtime file indices
                        let mut runtime_indices: Vec<usize> = Vec::new();
                        for entry in &tl_entries {
                            if let Some(pf) = proj.files.get(entry.file_index) {
                                if let Some(ri) = open_file_index(&files, pf) {
                                    if !runtime_indices.contains(&ri) {
                                        runtime_indices.push(ri);
                                    }
                                }
                            }
                        }

                        if runtime_indices.len() >= 2 {
                            crate::timeline::open(
                                &state,
                                runtime_indices,
                                tl_arrangement,
                                Some(tl_id_open.clone()),
                            );
                        }
                    };

                    // Delete this timeline from the project
                    let tl_id_del = tl_id.clone();
                    let on_delete = move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        let id = tl_id_del.clone();
                        state.project.current().update(|p| {
                            let Some(proj) = p else { return };
                            proj.timelines.retain(|t| t.id != id);
                            proj.touch();
                        });
                        state.project.dirty().set(true);
                    };

                    view! {
                        <div class="project-timeline-item clickable" on:click=on_activate
                            title="Click to activate this timeline"
                        >
                            <div class="project-timeline-name">
                                <span class="project-timeline-icon">{"\u{25B6}"}</span>
                                {label}
                            </div>
                            <div class="project-file-info">
                                {format!("{} files", entry_count)}
                                <button class="project-timeline-delete" on:click=on_delete
                                    title="Remove timeline"
                                >{"\u{00D7}"}</button>
                            </div>
                        </div>
                    }
                }).collect();
                view! {
                    <div class="project-timelines-section">
                        <div class="project-section-header">"Timelines"</div>
                        {if timeline_items.is_empty() {
                            Some(view! {
                                <div class="project-panel-hint" style="margin: 4px 0;">
                                    "Select files above and click Create Timeline."
                                </div>
                            })
                        } else {
                            None
                        }}
                        {timeline_items}
                    </div>
                }
            }

            // Notes
            <div class="project-notes-section">
                <div class="project-section-header">"Notes"</div>
                <textarea
                    class="project-notes-input"
                    placeholder="Project notes..."
                    on:change=on_notes_change
                >{notes_text}</textarea>
            </div>

            // Merge .batm sidecars
            <div class="project-merge-section">
                <div class="project-section-header">"Annotations"</div>
                <div class="project-merge-row">
                    <button class="project-btn-inline" on:click=on_merge_batm
                        title="Add the saved annotations of the loaded files to this project"
                    >"Add saved annotations"</button>
                    {if merge_count > 0 {
                        Some(view! { <span class="project-merge-count">{format!("{merge_count} merged")}</span> })
                    } else {
                        None
                    }}
                </div>
                {move || {
                    merge_status.get().map(|msg| view! {
                        <div class="project-merge-status">{msg}</div>
                    })
                }}
            </div>

            // Actions
            <div class="project-panel-actions">
                <OffButton class="project-btn"
                    on_press=Callback::new(on_save)
                    off=Signal::derive(move || {
                        let saving = state.project.save_status().with(|s| *s == "Saving...");
                        (!state.project.dirty().get() && !saving).then_some(Off::ProjectSaved)
                    })
                    // "Saving..." shows at the top of the panel.
                    disabled=Signal::derive(move || {
                        !state.project.dirty().get()
                            && state.project.save_status().with(|s| *s == "Saving...")
                    })
                >"Save"</OffButton>
                <button class="project-btn project-btn-secondary" on:click=on_export>"Export"</button>
                <button class="project-btn project-btn-danger" on:click=on_close>"Close"</button>
            </div>
        </div>
    }
}

// ─── Helpers ────────────────────────────────────────────────────────────────

/// Trigger a browser file download with text content.
fn download_text(content: &str, filename: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };

    let blob_parts = js_sys::Array::new();
    blob_parts.push(&wasm_bindgen::JsValue::from_str(content));
    let Ok(blob) = web_sys::Blob::new_with_str_sequence(&blob_parts) else {
        return;
    };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
        return;
    };

    let Ok(a) = document.create_element("a") else {
        return;
    };
    let _ = a.set_attribute("href", &url);
    let _ = a.set_attribute("download", filename);
    let _ = a.set_attribute("style", "display:none");
    let Some(body) = document.body() else { return };
    let _ = body.append_child(&a);
    if let Some(el) = a.dyn_ref::<web_sys::HtmlElement>() {
        el.click();
    }
    let _ = body.remove_child(&a);
    let _ = web_sys::Url::revoke_object_url(&url);
}
