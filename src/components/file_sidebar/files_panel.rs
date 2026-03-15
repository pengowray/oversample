use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::{Clamped, JsCast};
use web_sys::{CanvasRenderingContext2d, DragEvent, HtmlCanvasElement, HtmlInputElement, ImageData, MouseEvent};
use crate::audio::playback;
use crate::audio::microphone;
use crate::audio::streaming_source;
use crate::canvas::tile_cache;
use crate::format_time;
use crate::state::{AppState, FileSortMode, LoadedFile};
use crate::types::PreviewImage;

use super::file_groups;

use super::loading::{read_and_load_file, DemoEntry, fetch_demo_index, load_single_demo};

fn format_sequence_gap_label(gap_secs: f64) -> String {
    if gap_secs.abs() <= 0.05 {
        "joined".to_string()
    } else if gap_secs > 0.0 {
        format!("+{}", format_time::format_duration(gap_secs, 1))
    } else {
        format!("overlap {}", format_time::format_duration((-gap_secs).max(0.0), 1))
    }
}

fn sequence_neighbor_text(
    groups: &[file_groups::FileGrouping],
    names: &[String],
    project_membership: Option<&[bool]>,
    file_index: usize,
) -> (Option<String>, Option<String>) {
    if project_membership.is_some_and(|membership| !membership.get(file_index).copied().unwrap_or(false)) {
        return (None, None);
    }
    let Some(sequence) = groups.get(file_index).and_then(|group| group.sequence.as_ref()) else {
        return (None, None);
    };
    let family_key = &sequence.family_key;
    let prev = groups.iter().enumerate()
        .find(|(idx, group)| {
            group.sequence.as_ref().is_some_and(|seq| {
                seq.family_key == *family_key
                    && seq.member_index + 1 == sequence.member_index
                    && project_membership.is_none_or(|membership| membership.get(*idx).copied().unwrap_or(false))
            })
        })
        .map(|(idx, _)| {
            let gap = sequence.gap_from_previous_secs.unwrap_or(0.0);
            format!("Prev: {} ({})", names[idx], format_sequence_gap_label(gap))
        });
    let next = groups.iter().enumerate()
        .find(|(idx, group)| {
            group.sequence.as_ref().is_some_and(|seq| {
                seq.family_key == *family_key
                    && seq.member_index == sequence.member_index + 1
                    && project_membership.is_none_or(|membership| membership.get(*idx).copied().unwrap_or(false))
            })
        })
        .map(|(idx, group)| {
            let gap = group.sequence.as_ref()
                .and_then(|seq| seq.gap_from_previous_secs)
                .unwrap_or(0.0);
            format!("Next: {} ({})", names[idx], format_sequence_gap_label(gap))
        });
    (prev, next)
}

#[derive(Clone)]
struct SequenceStripItem {
    file_index: usize,
    member_index: usize,
    name: String,
    gap_from_previous_secs: Option<f64>,
}

fn sequence_strip_items(
    groups: &[file_groups::FileGrouping],
    names: &[String],
    project_membership: Option<&[bool]>,
    file_index: usize,
) -> Vec<SequenceStripItem> {
    if project_membership.is_some_and(|membership| !membership.get(file_index).copied().unwrap_or(false)) {
        return Vec::new();
    }
    let Some(sequence) = groups.get(file_index).and_then(|group| group.sequence.as_ref()) else {
        return Vec::new();
    };
    let family_key = &sequence.family_key;
    let mut items: Vec<_> = groups.iter().enumerate()
        .filter_map(|(idx, group)| {
            if project_membership.is_some_and(|membership| !membership.get(idx).copied().unwrap_or(false)) {
                return None;
            }
            let seq = group.sequence.as_ref()?;
            if seq.family_key != *family_key {
                return None;
            }
            Some(SequenceStripItem {
                file_index: idx,
                member_index: seq.member_index,
                name: names.get(idx).cloned().unwrap_or_default(),
                gap_from_previous_secs: seq.gap_from_previous_secs,
            })
        })
        .collect();
    items.sort_by_key(|item| item.member_index);
    items
}

#[component]
pub(super) fn FilesPanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_mobile = state.is_mobile.get_untracked();
    let drag_over = RwSignal::new(false);
    let files = state.files;
    let current_idx = state.current_file_index;
    let loading_files = state.loading_files;

    let on_dragenter = move |ev: DragEvent| {
        ev.prevent_default();
        drag_over.set(true);
    };

    let on_dragover = move |ev: DragEvent| {
        ev.prevent_default();
        drag_over.set(true);
    };

    let on_dragleave = move |_: DragEvent| {
        drag_over.set(false);
    };

    let file_input_ref = NodeRef::<leptos::html::Input>::new();

    let state_for_upload = state.clone();
    let on_upload_click = move |_: web_sys::MouseEvent| {
        if let Some(input) = file_input_ref.get() {
            let el: &HtmlInputElement = input.as_ref();
            el.click();
        }
    };

    let on_file_input_change = move |ev: web_sys::Event| {
        let target = ev.target().unwrap();
        let input: HtmlInputElement = target.unchecked_into();
        let Some(file_list) = input.files() else { return };

        for i in 0..file_list.length() {
            let Some(file) = file_list.get(i) else { continue };
            let state = state_for_upload.clone();
            let load_id = state.loading_start(&file.name());
            spawn_local(async move {
                match read_and_load_file(file, state.clone(), load_id).await {
                    Ok(()) => {}
                    Err(e) => log::error!("Failed to load file: {e}"),
                }
                state.loading_done(load_id);
            });
        }

        // Reset the input so the same file can be re-selected
        input.set_value("");
    };

    let demo_entries: RwSignal<Vec<DemoEntry>> = RwSignal::new(Vec::new());
    let demo_picker_open = RwSignal::new(false);
    let demo_loading = RwSignal::new(false);
    let on_start_project = move |_: web_sys::MouseEvent| {
        crate::batproj::start_project_from_loaded_files(state);
    };
    let related_projects: RwSignal<Vec<String>> = RwSignal::new(Vec::new());

    Effect::new(move |_| {
        let current = current_idx.get();
        let files_now = files.get();
        let Some(idx) = current else {
            related_projects.set(Vec::new());
            return;
        };
        let Some(file) = files_now.get(idx) else {
            related_projects.set(Vec::new());
            return;
        };
        let Some(identity) = file.identity.clone() else {
            related_projects.set(Vec::new());
            return;
        };
        let current_project = state.current_project_key.get();
        spawn_local(async move {
            match crate::batproj::find_related_projects_for_identity(state, &identity).await {
                Ok(mut projects) => {
                    if let Some(active) = current_project {
                        projects.retain(|p| p != &active);
                    }
                    related_projects.set(projects);
                }
                Err(e) => {
                    log::warn!("Project lookup failed: {e}");
                    related_projects.set(Vec::new());
                }
            }
        });
    });

    let on_demo_click = move |_: web_sys::MouseEvent| {
        if demo_picker_open.get_untracked() {
            demo_picker_open.set(false);
            return;
        }
        if !demo_entries.get_untracked().is_empty() {
            demo_picker_open.set(true);
            return;
        }
        // Fetch the index
        demo_loading.set(true);
        spawn_local(async move {
            match fetch_demo_index().await {
                Ok(entries) => {
                    demo_entries.set(entries);
                    demo_picker_open.set(true);
                }
                Err(e) => log::error!("Failed to fetch demo index: {e}"),
            }
            demo_loading.set(false);
        });
    };


    let state_for_drop = state.clone();
    let on_drop = move |ev: DragEvent| {
        ev.prevent_default();
        drag_over.set(false);

        let Some(dt) = ev.data_transfer() else {
            log::warn!("Drop: no DataTransfer");
            return;
        };
        let Some(file_list) = dt.files() else {
            log::warn!("Drop: no files in DataTransfer");
            return;
        };

        log::info!("Drop: {} file(s)", file_list.length());

        for i in 0..file_list.length() {
            let Some(file) = file_list.get(i) else { continue };
            let state = state_for_drop.clone();
            let load_id = state.loading_start(&file.name());
            spawn_local(async move {
                match read_and_load_file(file, state.clone(), load_id).await {
                    Ok(()) => {}
                    Err(e) => log::error!("Failed to load file: {e}"),
                }
                state.loading_done(load_id);
            });
        }
    };

    view! {
        <div
            class=move || if drag_over.get() { "drop-zone drag-over" } else { "drop-zone" }
            on:dragenter=on_dragenter
            on:dragover=on_dragover
            on:dragleave=on_dragleave
            on:drop=on_drop
        >
            <input
                node_ref=file_input_ref
                type="file"
                accept=".wav,.flac,.mp3,.ogg"
                multiple=true
                style="display:none"
                on:change=on_file_input_change
            />
            {move || {
                let file_vec = files.get();
                let loading_empty = loading_files.with(|v| v.is_empty());
                if file_vec.is_empty() && loading_empty {
                    view! {
                        <div class="drop-hint">
                            {if !is_mobile { Some("Drop audio files here") } else { None }}
                            <button class="upload-btn" on:click=on_upload_click>"Browse files"</button>
                            <button class="upload-btn demo-btn" on:click=on_demo_click>
                                {move || if demo_loading.get() { "Loading..." } else { "Load demo" }}
                            </button>
                            {if state.is_tauri {
                                Some(view! {
                                    <button class="upload-btn xc-btn" on:click=move |_| {
                                        state.xc_browser_open.set(true);
                                    }>"Explore XC"</button>
                                })
                            } else {
                                None
                            }}
                            {move || {
                                if demo_picker_open.get() {
                                    let entries = demo_entries.get();
                                    let items: Vec<_> = entries.iter().map(|entry| {
                                        let entry_clone = entry.clone();
                                        let display_name = entry.filename
                                            .trim_end_matches(".wav")
                                            .trim_end_matches(".flac")
                                            .to_string();
                                        view! {
                                            <button
                                                class="demo-item"
                                                on:click=move |_| {
                                                    let entry = entry_clone.clone();
                                                    let load_id = state.loading_start(&entry.filename);
                                                    spawn_local(async move {
                                                        match load_single_demo(&entry, state, load_id).await {
                                                            Ok(()) => {}
                                                            Err(e) => log::error!("Failed to load demo sound: {e}"),
                                                        }
                                                        state.loading_done(load_id);
                                                    });
                                                }
                                            >
                                                {display_name}
                                            </button>
                                        }
                                    }).collect();
                                    view! {
                                        <div class="demo-picker">{items}</div>
                                    }.into_any()
                                } else {
                                    view! { <span></span> }.into_any()
                                }
                            }}
                        </div>
                    }.into_any()
                } else {
                    let is_tauri = state.is_tauri;
                    let names: Vec<String> = file_vec.iter().map(|f| f.name.clone()).collect();
                    let _project_metadata = state.current_project_file_metadata.get();
                    let project_active = state.current_project_key.get().is_some() || state.current_project_name.get().is_some();
                    let project_membership: Vec<bool> = if project_active {
                        file_vec.iter().map(|file| crate::batproj::active_project_metadata_for_file(state, file).is_some()).collect()
                    } else {
                        Vec::new()
                    };
                    let groups = crate::batproj::compute_file_groupings_for_state(state, &file_vec);
                    let effective_start_times = crate::batproj::effective_recording_start_times(state, &file_vec);
                    let active_group_key: Option<String> = current_idx.get()
                        .and_then(|idx| groups.get(idx))
                        .and_then(|g| g.highlight_group_key())
                        .map(|key| key.to_string());

                    // Compute sorted display order
                    let sort_mode = state.file_sort_mode.get();
                    let sorted_indices = compute_sorted_indices(&file_vec, sort_mode, &names, &groups, &effective_start_times);

                    let items: Vec<_> = sorted_indices.iter().map(|&i| {
                        let f = &file_vec[i];
                        let name = f.name.clone();
                        let dur = f.audio.duration_secs;
                        let sr = f.audio.sample_rate;
                        let preview = f.preview.clone();
                        let is_rec = f.is_recording;
                        let grouping = groups.get(i).cloned().unwrap_or_default();
                        let in_project = project_active && crate::batproj::active_project_metadata_for_file(state, f).is_some();
                        let track_badge = grouping.track.clone();
                        let gap_badge = grouping.sequence.as_ref()
                            .and_then(|seq| seq.gap_from_previous_secs)
                            .filter(|gap| gap.abs() > 0.05)
                            .map(|gap| format!("+{}", format_time::format_duration(gap, 1)));
                        let (prev_sequence_text, next_sequence_text) = sequence_neighbor_text(
                            &groups,
                            &names,
                            if project_active { Some(&project_membership) } else { None },
                            i,
                        );
                        let sequence_items = sequence_strip_items(
                            &groups,
                            &names,
                            if project_active { Some(&project_membership) } else { None },
                            i,
                        );
                        let is_group_highlighted = grouping.highlight_group_key()
                            .map(|key| Some(key) == active_group_key.as_deref())
                            .unwrap_or(false);
                        let is_streaming = streaming_source::is_streaming(f.audio.source.as_ref());
                        let is_active = move || current_idx.get() == Some(i);
                        let on_click = move |_| {
                            // Clear navigation history and bookmarks when switching files
                            state.nav_history.set(vec![]);
                            state.nav_index.set(0);
                            state.bookmarks.set(vec![]);
                            current_idx.set(Some(i));
                        };
                        let on_close = move |ev: MouseEvent| {
                            ev.stop_propagation();
                            if state.is_playing.get_untracked() && state.current_file_index.get_untracked() == Some(i) {
                                playback::stop(&state);
                            }
                            tile_cache::clear_file(i);
                            state.annotation_store.update(|store| store.remove(i));
                            state.pulse_store.update(|store| store.remove(i));
                            state.files.update(|files| { files.remove(i); });
                            state.selected_pulse_index.set(None);
                            state.current_file_index.update(|idx| {
                                *idx = match *idx {
                                    Some(cur) if cur == i => {
                                        let new_len = state.files.get_untracked().len();
                                        if new_len == 0 { None }
                                        else if i > 0 { Some(i - 1) }
                                        else { Some(0) }
                                    },
                                    Some(cur) if cur > i => Some(cur - 1),
                                    other => other,
                                };
                            });
                        };
                        let name_dl = name.clone();
                        let on_download = move |ev: MouseEvent| {
                            ev.stop_propagation();
                            let files = state.files.get_untracked();
                            if let Some(f) = files.get(i) {
                                let total = f.audio.source.total_samples() as usize;
                                let samples = f.audio.source.read_region(crate::audio::source::ChannelView::MonoMix, 0, total);
                                microphone::download_wav(&samples, f.audio.sample_rate, &name_dl);
                            }
                        };
                        let on_mark_saved = move |ev: MouseEvent| {
                            ev.stop_propagation();
                            state.files.update(|files| {
                                if let Some(f) = files.get_mut(i) {
                                    f.is_recording = false;
                                }
                            });
                        };
                        // Show unsaved badge on web recordings only
                        let show_unsaved = is_rec && !is_tauri;
                        view! {
                            <div
                                class=move || if is_active() { "file-item active" } else { "file-item" }
                                on:click=on_click
                            >
                                {preview.map(|pv| view! { <PreviewCanvas preview=pv /> })}
                                <div class="file-item-header">
                                    <div class="file-item-name">
                                        {if show_unsaved {
                                            Some(view! { <span class="file-unsaved-badge" title="Unsaved recording"></span> })
                                        } else {
                                            None
                                        }}
                                        {if project_active {
                                            Some(view! {
                                                <span
                                                    class=if in_project {
                                                        "file-badge file-badge-project-in"
                                                    } else {
                                                        "file-badge file-badge-project-out"
                                                    }
                                                    title=if in_project {
                                                        "This open file belongs to the active project"
                                                    } else {
                                                        "This file is open, but not part of the active project"
                                                    }
                                                >
                                                    {if in_project { "[P]" } else { "[O]" }}
                                                </span>
                                            })
                                        } else {
                                            None
                                        }}
                                        {track_badge.map(|ti| {
                                            let cls = if is_group_highlighted {
                                                "file-badge file-badge-track highlighted"
                                            } else {
                                                "file-badge file-badge-track"
                                            };
                                            view! { <span class=cls>{format!("[{}]", ti.label)}</span> }
                                        })}
                                        {gap_badge.map(|gap| {
                                            let cls = if is_group_highlighted {
                                                "file-badge file-badge-gap highlighted"
                                            } else {
                                                "file-badge file-badge-gap"
                                            };
                                            view! { <span class=cls title="Gap since previous sequential file of the same track type">{gap}</span> }
                                        })}
                                        {if is_streaming {
                                            Some(view! { <span class="file-badge file-badge-streaming" title="Streaming (large file)">"[~]"</span> })
                                        } else {
                                            None
                                        }}
                                        {name}
                                    </div>
                                    {if show_unsaved {
                                        Some(view! {
                                            <button class="file-download-btn" on:click=on_download title="Download WAV"
                                            >"\u{2B73}"</button>
                                            <button class="file-mark-saved-btn" on:click=on_mark_saved title="Mark as saved"
                                            >"\u{2713}"</button>
                                        })
                                    } else {
                                        None
                                    }}
                                    <button class="file-item-close" on:click=on_close title="Close file">"×"</button>
                                </div>
                                <div class="file-item-info">
                                    {format!("{:.1}s  {}kHz", dur, sr / 1000)}
                                </div>
                                {move || {
                                    if !is_active() {
                                        return None;
                                    }
                                    if prev_sequence_text.is_none() && next_sequence_text.is_none() && sequence_items.len() < 2 {
                                        return None;
                                    }
                                    Some(view! {
                                        <div class="file-sequence-links">
                                            {prev_sequence_text.clone().map(|text| view! {
                                                <div class="file-sequence-link">{text}</div>
                                            })}
                                            {next_sequence_text.clone().map(|text| view! {
                                                <div class="file-sequence-link">{text}</div>
                                            })}
                                            {if sequence_items.len() >= 2 {
                                                let strip_nodes: Vec<_> = sequence_items.iter().map(|item| {
                                                    let target_index = item.file_index;
                                                    let label = item.name.clone();
                                                    let title = label.clone();
                                                    let gap_label = item.gap_from_previous_secs.map(format_sequence_gap_label);
                                                    let is_current = target_index == i;
                                                    let state = state.clone();
                                                    view! {
                                                        <>
                                                            {gap_label.map(|gap| view! {
                                                                <div class="file-sequence-gap-label">{gap}</div>
                                                            })}
                                                            <button
                                                                class=move || {
                                                                    if is_current {
                                                                        "file-sequence-node active"
                                                                    } else {
                                                                        "file-sequence-node"
                                                                    }
                                                                }
                                                                on:click=move |ev: MouseEvent| {
                                                                    ev.stop_propagation();
                                                                    state.nav_history.set(vec![]);
                                                                    state.nav_index.set(0);
                                                                    state.bookmarks.set(vec![]);
                                                                    let offset = crate::sequence_timeline::member_global_offset_for_file(state, target_index).unwrap_or(0.0);
                                                                    state.scroll_offset.set(offset);
                                                                    state.current_file_index.set(Some(target_index));
                                                                }
                                                                title=title
                                                            >
                                                                <span class="file-sequence-node-index">{item.member_index + 1}</span>
                                                                <span class="file-sequence-node-name">{label}</span>
                                                            </button>
                                                        </>
                                                    }
                                                }).collect();
                                                Some(view! {
                                                    <div class="file-sequence-strip">
                                                        <div class="file-sequence-strip-title">"Sequence"</div>
                                                        <div class="file-sequence-strip-track">{strip_nodes}</div>
                                                    </div>
                                                })
                                            } else {
                                                None
                                            }}
                                        </div>
                                    })
                                }}
                            </div>
                        }
                    }).collect();
                    let on_add_click = move |_: web_sys::MouseEvent| {
                        if let Some(input) = file_input_ref.get() {
                            let el: &HtmlInputElement = input.as_ref();
                            el.click();
                        }
                    };
                    let show_sort = file_vec.len() > 1;
                    view! {
                        <div class="file-list">
                            {move || {
                                if file_vec.len() > 1 && state.current_project_key.get().is_none() {
                                    view! {
                                        <button class="upload-btn add-files-btn" on:click=on_start_project>
                                            "+ Start project"
                                        </button>
                                    }.into_any()
                                } else {
                                    view! { <span></span> }.into_any()
                                }
                            }}
                            {if show_sort {
                                Some(view! { <SortBar sort_mode=sort_mode /> })
                            } else {
                                None
                            }}
                            {items}
                            {move || {
                                let entries = loading_files.get();
                                if entries.is_empty() {
                                    return view! { <span></span> }.into_any();
                                }
                                let items: Vec<_> = entries.iter().map(|entry| {
                                    let stage_text = match &entry.stage {
                                        crate::state::LoadingStage::Decoding => "Decoding\u{2026}".to_string(),
                                        crate::state::LoadingStage::Preview => "Preview\u{2026}".to_string(),
                                        crate::state::LoadingStage::Spectrogram(pct) => format!("Spectrogram {pct}%"),
                                        crate::state::LoadingStage::Finalizing => "Finalizing\u{2026}".to_string(),
                                        crate::state::LoadingStage::Streaming => "Streaming\u{2026}".to_string(),
                                    };
                                    let pct = if let crate::state::LoadingStage::Spectrogram(p) = entry.stage { p } else { 0 };
                                    let show_bar = matches!(entry.stage, crate::state::LoadingStage::Spectrogram(_));
                                    let short_name = if entry.name.len() > 28 {
                                        format!("{}\u{2026}", &entry.name[..27])
                                    } else {
                                        entry.name.clone()
                                    };
                                    view! {
                                        <div class="file-item loading">
                                            <div class="loading-spinner"></div>
                                            <div class="loading-info">
                                                <span class="loading-name">{short_name}</span>
                                                <span class="loading-stage">{stage_text}</span>
                                                {if show_bar {
                                                    Some(view! {
                                                        <div class="loading-bar">
                                                            <div class="loading-bar-fill"
                                                                 style=format!("width:{}%", pct)></div>
                                                        </div>
                                                    })
                                                } else {
                                                    None
                                                }}
                                            </div>
                                        </div>
                                    }
                                }).collect::<Vec<_>>();
                                view! { <div>{items}</div> }.into_any()
                            }}
                            {move || {
                                let projects = related_projects.get();
                                if projects.is_empty() {
                                    return view! { <span></span> }.into_any();
                                }
                                let items: Vec<_> = projects.into_iter().map(|project_key| {
                                    let button_key = project_key.clone();
                                    let label = project_key.trim_end_matches(".batproj").to_string();
                                    view! {
                                        <button
                                            class="upload-btn add-files-btn"
                                            on:click=move |_| crate::batproj::open_saved_project(state, button_key.clone())
                                        >
                                            {format!("Open project: {label}")}
                                        </button>
                                    }
                                }).collect();
                                view! { <div class="file-project-suggestions">{items}</div> }.into_any()
                            }}
                            <button class="upload-btn add-files-btn" on:click=on_add_click>"+ Open files"</button>
                        </div>
                    }.into_any()
                }
            }}
        </div>
    }
}

#[component]
fn PreviewCanvas(preview: PreviewImage) -> impl IntoView {
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let pv = preview.clone();

    Effect::new(move || {
        let Some(el) = canvas_ref.get() else { return };
        let canvas: &HtmlCanvasElement = el.as_ref();
        canvas.set_width(pv.width);
        canvas.set_height(pv.height);
        let ctx = canvas
            .get_context("2d")
            .unwrap()
            .unwrap()
            .dyn_into::<CanvasRenderingContext2d>()
            .unwrap();
        let clamped = Clamped(pv.pixels.as_slice());
        if let Ok(img) = ImageData::new_with_u8_clamped_array_and_sh(clamped, pv.width, pv.height) {
            let _ = ctx.put_image_data(&img, 0.0, 0.0);
        }
    });

    view! {
        <canvas
            node_ref=canvas_ref
            class="file-preview-canvas"
        />
    }
}

#[component]
fn SortBar(sort_mode: FileSortMode) -> impl IntoView {
    let state = expect_context::<AppState>();
    let sort_signal = state.file_sort_mode;

    let options: Vec<_> = FileSortMode::ALL.iter().map(|&mode| {
        let label = mode.label();
        let is_selected = mode == sort_mode;
        view! {
            <option value=label selected=is_selected>{label}</option>
        }
    }).collect();

    let on_change = move |ev: web_sys::Event| {
        let target = ev.target().unwrap();
        let select: web_sys::HtmlSelectElement = target.unchecked_into();
        let val = select.value();
        let mode = FileSortMode::ALL.iter().find(|m| m.label() == val).copied().unwrap_or_default();
        sort_signal.set(mode);
    };

    view! {
        <div class="file-sort-bar">
            <span class="file-sort-label">"Sort:"</span>
            <select class="file-sort-select" on:change=on_change>
                {options}
            </select>
        </div>
    }
}

/// Extract a GUANO timestamp string from a file's metadata, if present.
fn guano_timestamp(f: &LoadedFile) -> Option<String> {
    let guano = f.audio.metadata.guano.as_ref()?;
    guano.fields.iter()
        .find(|(k, _)| k == "Timestamp")
        .map(|(_, v)| v.clone())
}

/// Compute display indices sorted according to the selected mode.
fn compute_sorted_indices(
    files: &[LoadedFile],
    mode: FileSortMode,
    names: &[String],
    groups: &[file_groups::FileGrouping],
    effective_start_times: &[Option<f64>],
) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..files.len()).collect();

    let mut cluster_anchor_add_order: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut cluster_anchor_date: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for (idx, file) in files.iter().enumerate() {
        let cluster_key = groups.get(idx)
            .and_then(|g| g.recording_key.clone())
            .unwrap_or_else(|| format!("file:{idx}"));
        cluster_anchor_add_order
            .entry(cluster_key.clone())
            .and_modify(|cur| *cur = (*cur).min(file.add_order))
            .or_insert(file.add_order);
        let date_key = effective_start_times.get(idx)
            .copied()
            .flatten()
            .or(file.last_modified_ms)
            .unwrap_or(f64::MAX);
        cluster_anchor_date
            .entry(cluster_key)
            .and_modify(|cur| *cur = cur.min(date_key))
            .or_insert(date_key);
    }

    let track_sort_key = |idx: usize| -> (u8, String) {
        match groups.get(idx).and_then(|g| g.track.as_ref()) {
            Some(track) => (0, track.label.clone()),
            None => (1, names[idx].to_lowercase()),
        }
    };

    match mode {
        FileSortMode::GroupedThenAdded => {
            indices.sort_by(|&a, &b| {
                let cluster_a = groups.get(a)
                    .and_then(|g| g.recording_key.clone())
                    .unwrap_or_else(|| format!("file:{a}"));
                let cluster_b = groups.get(b)
                    .and_then(|g| g.recording_key.clone())
                    .unwrap_or_else(|| format!("file:{b}"));
                cluster_anchor_add_order[&cluster_a]
                    .cmp(&cluster_anchor_add_order[&cluster_b])
                    .then_with(|| {
                        groups[a].recording_number.cmp(&groups[b].recording_number)
                    })
                    .then_with(|| track_sort_key(a).cmp(&track_sort_key(b)))
                    .then_with(|| names[a].to_lowercase().cmp(&names[b].to_lowercase()))
            });
        }
        FileSortMode::AddOrder => {
            indices.sort_by_key(|&i| files[i].add_order);
        }
        FileSortMode::ByName => {
            indices.sort_by(|&a, &b| {
                names[a].to_lowercase().cmp(&names[b].to_lowercase())
            });
        }
        FileSortMode::ByDate => {
            indices.sort_by(|&a, &b| {
                let da = effective_start_times.get(a).copied().flatten().or(files[a].last_modified_ms).unwrap_or(f64::MAX);
                let db = effective_start_times.get(b).copied().flatten().or(files[b].last_modified_ms).unwrap_or(f64::MAX);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        FileSortMode::ByDateGrouped => {
            indices.sort_by(|&a, &b| {
                let cluster_a = groups.get(a)
                    .and_then(|g| g.recording_key.clone())
                    .unwrap_or_else(|| format!("file:{a}"));
                let cluster_b = groups.get(b)
                    .and_then(|g| g.recording_key.clone())
                    .unwrap_or_else(|| format!("file:{b}"));
                cluster_anchor_date[&cluster_a]
                    .partial_cmp(&cluster_anchor_date[&cluster_b])
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| groups[a].recording_number.cmp(&groups[b].recording_number))
                    .then_with(|| track_sort_key(a).cmp(&track_sort_key(b)))
                    .then_with(|| names[a].to_lowercase().cmp(&names[b].to_lowercase()))
            });
        }
        FileSortMode::ByMetadataDate => {
            indices.sort_by(|&a, &b| {
                let ta = guano_timestamp(&files[a]).unwrap_or_default();
                let tb = guano_timestamp(&files[b]).unwrap_or_default();
                ta.cmp(&tb)
            });
        }
    }

    indices
}
