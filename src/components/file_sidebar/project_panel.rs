use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::state::AppState;

#[derive(Clone)]
struct ProjectMemberView {
    entry_id: String,
    filename: String,
    loaded_index: Option<usize>,
    can_reopen: bool,
    sequence_index: Option<usize>,
    gap_from_previous_secs: Option<f64>,
}

#[derive(Clone)]
struct ProjectSequenceGroup {
    label: String,
    sort_key: String,
    members: Vec<ProjectMemberView>,
}

#[derive(Clone)]
struct ProjectPeriodGroup {
    label: String,
    sequences: Vec<ProjectSequenceGroup>,
}

fn format_project_period_label(period_key: &str) -> String {
    format!("Recording period {period_key}")
}

fn project_period_key(project_file: &crate::batproj::BatProjectFile) -> Option<String> {
    if let Some(family) = project_file.sequence_family.as_deref() {
        let trimmed = family.strip_prefix("seq:").unwrap_or(family);
        return trimmed.split(':').next().map(|part| part.to_string());
    }
    project_file.recording_key.as_ref().and_then(|key| {
        let prefix = key.split('_').next().unwrap_or(key);
        (prefix.len() == 6 && prefix.chars().all(|ch| ch.is_ascii_digit())).then(|| prefix.to_string())
    })
}

fn project_sequence_label(project_file: &crate::batproj::BatProjectFile) -> String {
    if let Some(track) = project_file.track_label.as_deref() {
        return format!("Track {track}");
    }
    if project_file.sequence_family.is_some() {
        return "Main track".to_string();
    }
    "Unsequenced files".to_string()
}

fn format_datetime_local(epoch_ms: Option<f64>) -> String {
    let Some(ms) = epoch_ms else { return String::new(); };
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms));
    let year = date.get_full_year();
    let month = date.get_month() + 1;
    let day = date.get_date();
    let hours = date.get_hours();
    let minutes = date.get_minutes();
    format!("{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}")
}

fn parse_datetime_local(value: &str) -> Option<f64> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = js_sys::Date::parse(trimmed);
    if parsed.is_nan() { None } else { Some(parsed) }
}

fn format_sequence_gap_label(gap_secs: f64) -> String {
    if gap_secs.abs() <= 0.05 {
        "joined".to_string()
    } else if gap_secs > 0.0 {
        format!("+{}", crate::format_time::format_duration(gap_secs, 1))
    } else {
        format!("overlap {}", crate::format_time::format_duration((-gap_secs).max(0.0), 1))
    }
}

fn project_sequence_groups(state: AppState) -> Vec<ProjectPeriodGroup> {
    let files = state.files.get_untracked();
    let mut grouped: std::collections::BTreeMap<String, std::collections::BTreeMap<String, ProjectSequenceGroup>> = std::collections::BTreeMap::new();
    let mut ungrouped: std::collections::BTreeMap<String, ProjectSequenceGroup> = std::collections::BTreeMap::new();

    for project_file in state.current_project_files.get_untracked() {
        let filename = project_file.annotation_set.file_identity.filename.clone();
        let loaded_index = files.iter().enumerate().find_map(|(idx, file)| {
            let matched = file.identity.as_ref().is_some_and(|identity| {
                identity.match_confidence(&project_file.annotation_set.file_identity) > crate::annotations::MatchConfidence::None
            }) || file.name == filename;
            matched.then_some(idx)
        });
        let member = ProjectMemberView {
            entry_id: project_file.entry_id.clone(),
            filename,
            loaded_index,
            can_reopen: state.is_tauri && project_file.source_path.is_some(),
            sequence_index: project_file.sequence_index,
            gap_from_previous_secs: project_file.gap_from_previous_secs,
        };
        let sequence_label = project_sequence_label(&project_file);
        let sort_key = project_file.track_label.clone().unwrap_or_else(|| sequence_label.clone());
        let sequence_key = project_file.sequence_family.clone()
            .or_else(|| project_file.track_label.clone())
            .unwrap_or_else(|| format!("file:{}", member.filename));

        if let Some(period_key) = project_period_key(&project_file) {
            grouped.entry(period_key).or_default()
                .entry(sequence_key)
                .or_insert_with(|| ProjectSequenceGroup {
                    label: sequence_label.clone(),
                    sort_key: sort_key.clone(),
                    members: Vec::new(),
                })
                .members
                .push(member);
        } else {
            ungrouped.entry(sequence_key)
                .or_insert_with(|| ProjectSequenceGroup {
                    label: sequence_label,
                    sort_key,
                    members: Vec::new(),
                })
                .members
                .push(member);
        }
    }

    let mut periods: Vec<ProjectPeriodGroup> = grouped.into_iter().map(|(period_key, sequences)| {
        let mut sequences: Vec<ProjectSequenceGroup> = sequences.into_values().map(|mut group| {
            group.members.sort_by(|a, b| a.sequence_index.cmp(&b.sequence_index).then_with(|| a.filename.cmp(&b.filename)));
            group
        }).collect();
        sequences.sort_by(|a, b| a.sort_key.cmp(&b.sort_key).then_with(|| a.label.cmp(&b.label)));
        ProjectPeriodGroup {
            label: format_project_period_label(&period_key),
            sequences,
        }
    }).collect();

    if !ungrouped.is_empty() {
        let mut sequences: Vec<ProjectSequenceGroup> = ungrouped.into_values().map(|mut group| {
            group.members.sort_by(|a, b| a.filename.cmp(&b.filename));
            group
        }).collect();
        sequences.sort_by(|a, b| a.sort_key.cmp(&b.sort_key).then_with(|| a.label.cmp(&b.label)));
        periods.push(ProjectPeriodGroup {
            label: "Project files without an inferred recording period".to_string(),
            sequences,
        });
    }

    periods
}

#[component]
pub(super) fn ProjectPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    let on_start_project = move |_: web_sys::MouseEvent| {
        crate::batproj::start_project_from_loaded_files(state);
    };

    let on_add_current = move |_: web_sys::MouseEvent| {
        if let Err(e) = crate::batproj::add_current_file_to_active_project(state) {
            state.show_error_toast(e);
        }
    };

    let on_remove_current = move |_: web_sys::MouseEvent| {
        if let Err(e) = crate::batproj::remove_current_file_from_active_project(state) {
            state.show_error_toast(e);
        }
    };

    let on_project_export = move |_: web_sys::MouseEvent| {
        crate::batproj::export_project(state);
    };

    let on_project_import = move |_: web_sys::MouseEvent| {
        crate::batproj::import_project(state);
    };

    let on_project_extract_batm = move |_: web_sys::MouseEvent| {
        crate::batproj::extract_project_sidecars(state);
    };

    let on_project_delete_batm = move |_: web_sys::MouseEvent| {
        crate::batproj::delete_project_sidecars(state);
    };

    view! {
        <div class="sidebar-panel">
            {move || {
                let project_active = state.current_project_key.get().is_some() || state.current_project_name.get().is_some();
                let files = state.files.get();
                if !project_active {
                    return view! {
                        <>
                            <div class="setting-group">
                                <div class="setting-group-title">"Project"</div>
                                <div class="sidebar-panel-empty">"No project open."</div>
                                <div class="setting-row" style="gap: 4px;">
                                    <button
                                        class="sidebar-btn"
                                        style="flex: 1;"
                                        on:click=on_start_project
                                        disabled=move || state.files.get().len() < 2
                                    >"Start from open files"</button>
                                    <button
                                        class="sidebar-btn"
                                        style="flex: 1;"
                                        on:click=on_project_import
                                    >"Import .batproj"</button>
                                </div>
                            </div>
                            <div class="setting-group">
                                <div class="setting-group-title">""</div>
                                <div class="sidebar-panel-empty">""</div>
                            </div>
                        </>
                    }.into_any();
                }

                let project_files = state.current_project_files.get();
                let project_name = state.current_project_name.get().unwrap_or_else(|| "Project".to_string());
                let current_in_project = crate::batproj::current_file_in_active_project(state);
                let current_file_name = state.current_file_index.get()
                    .and_then(|idx| files.get(idx))
                    .map(|file| file.name.clone());
                let current_loaded_index = state.current_file_index.get();
                let loaded_member_count = project_files.iter().filter(|project_file| {
                    let target = &project_file.annotation_set.file_identity;
                    files.iter().any(|file| {
                        file.identity.as_ref().is_some_and(|identity| {
                            identity.match_confidence(target) > crate::annotations::MatchConfidence::None
                        }) || file.name == target.filename
                    })
                }).count();
                let sequence_groups = project_sequence_groups(state);

                let sequence_views: Vec<_> = sequence_groups.into_iter().map(|period| {
                    let sequence_blocks: Vec<_> = period.sequences.into_iter().map(|group| {
                        let members: Vec<_> = group.members.into_iter().map(|member| {
                            let is_loaded = member.loaded_index.is_some();
                            let is_current = member.loaded_index == current_loaded_index;
                            let can_open = is_loaded || member.can_reopen;
                            let button_class = if is_current {
                                "project-sequence-member active"
                            } else if is_loaded {
                                "project-sequence-member loaded"
                            } else if member.can_reopen {
                                "project-sequence-member reopenable"
                            } else {
                                "project-sequence-member"
                            };
                            let member_title = if is_loaded {
                                "Click to switch to this open file"
                            } else if member.can_reopen {
                                "Click to reopen this project member from its saved path"
                            } else {
                                "This project member is not currently open"
                            };
                            let entry_id = member.entry_id.clone();
                            let filename = member.filename.clone();
                            let gap = member.gap_from_previous_secs;
                            let sequence_number = member.sequence_index.map(|idx| idx + 1).unwrap_or(0);
                            let loaded_index = member.loaded_index;
                            let state = state;
                            view! {
                                <>
                                    {gap.filter(|value| value.abs() > 0.0).map(|value| view! {
                                        <div class="project-sequence-gap">{format_sequence_gap_label(value)}</div>
                                    })}
                                    <button
                                        class=button_class
                                        disabled=!can_open
                                        title=member_title
                                        on:click=move |_| {
                                            if let Some(idx) = loaded_index {
                                                state.current_file_index.set(Some(idx));
                                            } else {
                                                crate::batproj::open_active_project_member(state, entry_id.clone());
                                            }
                                        }
                                    >
                                        <span class="project-sequence-index">{sequence_number}</span>
                                        <span class="project-sequence-name">{filename}</span>
                                        <span class="project-sequence-state">{
                                            if is_loaded {
                                                "open"
                                            } else if member.can_reopen {
                                                "reopen"
                                            } else {
                                                "closed"
                                            }
                                        }</span>
                                    </button>
                                </>
                            }
                        }).collect();
                        view! {
                            <div class="project-sequence-group">
                                <div class="project-sequence-title">{group.label}</div>
                                <div class="project-sequence-track">{members}</div>
                            </div>
                        }
                    }).collect();
                    view! {
                        <div class="project-period-group">
                            <div class="project-period-title">{period.label}</div>
                            <div class="project-period-note">"Tracks under the same recording period are inferred to cover the same capture window."</div>
                            <div class="project-period-sequences">{sequence_blocks}</div>
                        </div>
                    }
                }).collect();

                let project_date_view = state.current_file_index.get().and_then(|idx| files.get(idx).map(|file| (idx, file.clone())));

                view! {
                    <>
                        <div class="setting-group">
                            <div class="setting-group-title">{project_name.clone()}</div>
                            <div class="setting-row project-summary-row">
                                <span class="setting-label">"Members"</span>
                                <span class="setting-value">{format!("{}/{} loaded", loaded_member_count, project_files.len())}</span>
                            </div>
                            <div class="setting-row project-current-row">
                                "Recording periods are inferred from filename date blocks, and track groups such as 3-4 or 5 are shown underneath them."
                            </div>
                            <div class="setting-row" style="gap: 4px;">
                                {move || {
                                    if current_in_project {
                                        view! {
                                            <button class="sidebar-btn" style="flex: 1;" on:click=on_remove_current>
                                                "Remove current from project"
                                            </button>
                                        }.into_any()
                                    } else {
                                        view! {
                                            <button
                                                class="sidebar-btn"
                                                style="flex: 1;"
                                                on:click=on_add_current
                                                disabled=move || state.current_file_index.get().is_none()
                                            >"Add current to project"</button>
                                        }.into_any()
                                    }
                                }}
                            </div>
                            <div class="project-sequence-list">{sequence_views}</div>
                        </div>

                        {project_date_view.map(|(_, file)| {
                            let project_meta = crate::batproj::active_project_metadata_for_file(state, &file);
                            let override_value = project_meta.as_ref().and_then(|entry| entry.date_override_epoch_ms);
                            let adjust_value = project_meta.as_ref().and_then(|entry| entry.date_adjust_secs);
                            let effective_info = crate::batproj::effective_recording_start_info_for_file(state, &file);
                            view! {
                                <div class="setting-group">
                                    <div class="setting-group-title">"Selected File Date In Project"</div>
                                    <div class="setting-row" style="padding: 0 8px; font-size: 11px; color: #8fa0b0;">
                                        {match effective_info {
                                            Some((ms, source)) => format!("Effective: {} ({source})", format_datetime_local(Some(ms)).replace('T', " ")),
                                            None => "Effective: unavailable".to_string(),
                                        }}
                                    </div>
                                    <div class="setting-row" style="gap: 6px; align-items: center; padding: 0 8px;">
                                        <span class="setting-label" style="min-width: 84px;">"Date override"</span>
                                        <input
                                            type="datetime-local"
                                            style="flex: 1; min-width: 0;"
                                            prop:value=move || format_datetime_local(override_value)
                                            on:change=move |ev: web_sys::Event| {
                                                let target = ev.target().unwrap();
                                                let input: web_sys::HtmlInputElement = target.unchecked_into();
                                                if let Err(e) = crate::batproj::set_current_file_date_override(state, parse_datetime_local(&input.value())) {
                                                    state.show_error_toast(e);
                                                }
                                            }
                                        />
                                    </div>
                                    <div class="setting-row" style="gap: 6px; align-items: center; padding: 0 8px;">
                                        <span class="setting-label" style="min-width: 84px;">"Adjust secs"</span>
                                        <input
                                            type="number"
                                            style="flex: 1; min-width: 0;"
                                            step="0.1"
                                            prop:value=move || adjust_value.map(|v| format!("{v:.1}")).unwrap_or_default()
                                            on:change=move |ev: web_sys::Event| {
                                                let target = ev.target().unwrap();
                                                let input: web_sys::HtmlInputElement = target.unchecked_into();
                                                let value = input.value();
                                                let parsed = if value.trim().is_empty() { None } else { value.parse::<f64>().ok() };
                                                if let Err(e) = crate::batproj::set_current_file_date_adjust_secs(state, parsed) {
                                                    state.show_error_toast(e);
                                                }
                                            }
                                        />
                                    </div>
                                    <div class="setting-row" style="gap: 4px; padding: 0 8px; justify-content: flex-end;">
                                        <button
                                            class="sidebar-btn"
                                            on:click=move |_| {
                                                if let Err(e) = crate::batproj::clear_current_file_date_settings(state) {
                                                    state.show_error_toast(e);
                                                }
                                            }
                                        >"Clear file date override"</button>
                                    </div>
                                </div>
                            }
                        })}

                        <div class="setting-row" style="gap: 4px;">
                            <button class="sidebar-btn" style="flex: 1;" on:click=on_project_export>
                                "Export .batproj"
                            </button>
                            <button class="sidebar-btn" style="flex: 1;" on:click=on_project_import>
                                "Import .batproj"
                            </button>
                        </div>
                        <div class="setting-row" style="gap: 4px;">
                            <button class="sidebar-btn" style="flex: 1;" on:click=on_project_extract_batm>
                                "Extract .batm"
                            </button>
                            <button class="sidebar-btn" style="flex: 1;" on:click=on_project_delete_batm>
                                "Delete .batm"
                            </button>
                        </div>
                        {current_file_name.map(|name| view! {
                            <div class="setting-row project-current-row">
                                {if current_in_project {
                                    format!("{} is part of this project", name)
                                } else {
                                    format!("{} is open but not part of this project", name)
                                }}
                            </div>
                        })}
                    </>
                }.into_any()
            }}
        </div>
    }
}