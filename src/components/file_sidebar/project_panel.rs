use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::state::AppState;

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
                                <div class="sidebar-panel-empty">"Open files are no longer auto-added to a project. Start or import a project when you want explicit membership."</div>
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
                                <div class="setting-group-title">"App"</div>
                                <div class="sidebar-panel-empty">"Use the App tab for recording and display preferences."</div>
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
                let loaded_member_count = project_files.iter().filter(|project_file| {
                    let target = &project_file.annotation_set.file_identity;
                    files.iter().any(|file| {
                        file.identity.as_ref().is_some_and(|identity| {
                            identity.match_confidence(target) > crate::annotations::MatchConfidence::None
                        }) || file.name == target.filename
                    })
                }).count();

                let member_items: Vec<_> = project_files.iter().map(|project_file| {
                    let filename = project_file.annotation_set.file_identity.filename.clone();
                    let is_loaded = files.iter().any(|file| {
                        file.identity.as_ref().is_some_and(|identity| {
                            identity.match_confidence(&project_file.annotation_set.file_identity) > crate::annotations::MatchConfidence::None
                        }) || file.name == filename
                    });
                    let cls = if is_loaded {
                        "project-member-chip loaded"
                    } else {
                        "project-member-chip"
                    };
                    view! { <span class=cls>{filename}</span> }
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
                            <div class="project-member-list">{member_items}</div>
                        </div>

                        {project_date_view.map(|(_, file)| {
                            let project_meta = crate::batproj::active_project_metadata_for_file(state, &file);
                            let override_value = project_meta.as_ref().and_then(|entry| entry.date_override_epoch_ms);
                            let adjust_value = project_meta.as_ref().and_then(|entry| entry.date_adjust_secs);
                            let effective_info = crate::batproj::effective_recording_start_info_for_file(state, &file);
                            view! {
                                <div class="setting-group">
                                    <div class="setting-group-title">"Project Date"</div>
                                    <div class="setting-row" style="padding: 0 8px; font-size: 11px; color: #8fa0b0;">
                                        {match effective_info {
                                            Some((ms, source)) => format!("Effective: {} ({source})", format_datetime_local(Some(ms)).replace('T', " ")),
                                            None => "Effective: unavailable".to_string(),
                                        }}
                                    </div>
                                    <div class="setting-row" style="gap: 6px; align-items: center; padding: 0 8px;">
                                        <span class="setting-label" style="min-width: 84px;">"Override"</span>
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
                                        >"Clear project date"</button>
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