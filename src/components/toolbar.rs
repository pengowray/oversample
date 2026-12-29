use crate::audio::streaming_source;
use crate::components::file_sidebar::export_section::open_export_panel;
use crate::components::file_sidebar::file_badges::{
    self, get_xc_field, FileBadgeData, FileBadgeRow,
};
use crate::components::file_sidebar::file_groups;
use crate::components::icons::Icon;
use crate::components::modal::Modal;
use crate::components::off_button::OffButton;
use crate::components::recording_uploads::{
    heading_save, heading_upload, save_from_heading, SAVE_TO_DRIVE,
};
use crate::file_status::FileStatus;
use crate::license::{license_dialog_title, license_label, license_name_row, parse_cc_license};
use crate::off::Off;
use crate::state::store_fields::*;
use crate::state::{
    AppState, MicAcquisitionState, PlaybackMode, RecordReadyState, RightSidebarTab,
};
use leptos::prelude::*;
use oversample_core::erased_sort::SortErased;
use wasm_bindgen::JsCast;

/// CSS selectors for the sequence and track menus and the heading buttons
/// that open them. A press on one of these does not close an open menu; the
/// element's own click handler decides what happens.
const BADGE_MENU_PARTS: &str = ".badge-dropdown-panel, \
     .toolbar-badge-row button.file-badge-seq, \
     .toolbar-badge-row button.file-badge-track";

/// Show the heading's licence label whole, or not at all, when the heading
/// has the "Corrected ×10" badge. On a phone the badge leaves the licence
/// button about 70px, and "BY-NC-SA 4.0" cut to "BY-NC…" reads as another
/// licence. With the label hidden the button shows the licence icon, and
/// opens the licence dialog as before.
///
/// The label is also hidden when it would move the licence to a line below
/// the badge but the icon alone fits beside the badge, as for a 24-bit file
/// on a phone: the heading keeps one line of badges. When even the icon
/// moves down, the licence has a line of its own, where the whole label
/// fits. Other headings keep a long label cut with an ellipsis, which keeps
/// a heterodyne file's heading on a phone at two badge lines (style.css,
/// `.toolbar-cc-badge`).
///
/// Changing the class can change the toolbar's height, so the toolbar's
/// ResizeObserver calls this in an animation frame, not in its callback.
fn fit_licence_label(toolbar: &web_sys::Element) {
    const ICON_ONLY: &str = "toolbar-cc-icon-only";
    let Ok(Some(button)) = toolbar.query_selector(".toolbar-badge-row .toolbar-cc-badge") else {
        return;
    };
    let classes = button.class_list();
    let _ = classes.remove_1(ICON_ONLY);
    let Ok(Some(badge)) = toolbar.query_selector(".toolbar-badge-row .file-badge-corrected") else {
        return;
    };
    let Ok(Some(label)) = button.query_selector(".toolbar-cc-label") else {
        return;
    };
    let below_badge = || {
        button.get_bounding_client_rect().top() >= badge.get_bounding_client_rect().bottom() - 1.0
    };
    if label.scroll_width() <= label.client_width() && !below_badge() {
        return;
    }
    let _ = classes.add_1(ICON_ONLY);
    if below_badge() {
        let _ = classes.remove_1(ICON_ONLY);
    }
}

#[component]
pub fn Toolbar() -> impl IntoView {
    let state = expect_context::<AppState>();
    let show_about = state.dialogs.about();
    let seq_dropdown_open = RwSignal::new(false);
    let show_cc_modal = RwSignal::new(false);
    let track_dropdown_open = RwSignal::new(false);

    let is_tauri = state.is_tauri;
    let overflow_menu_open = RwSignal::new(false);
    let toolbar_ref = NodeRef::<leptos::html::Div>::new();

    // Set --toolbar-h CSS variable on document root so mobile overlays know toolbar height.
    // The badge row wraps onto more lines on a phone (a long licence, the
    // "Heterodyne recording" badge), so the height is measured again whenever
    // the toolbar resizes; otherwise an open sidebar would cover the lower rows.
    Effect::new(move |_| {
        let Some(el) = toolbar_ref.get() else {
            return;
        };
        let set_height = |el: &web_sys::HtmlElement| {
            if let Some(doc_el) = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.document_element())
            {
                let _ = doc_el
                    .unchecked_ref::<web_sys::HtmlElement>()
                    .style()
                    .set_property("--toolbar-h", &format!("{}px", el.offset_height()));
            }
        };
        set_height(&el);
        let observed = el.clone();
        let cb = wasm_bindgen::closure::Closure::<dyn Fn(js_sys::Array)>::new(
            move |_e: js_sys::Array| {
                set_height(&observed);
                let toolbar = observed.clone();
                request_animation_frame(move || fit_licence_label(&toolbar));
            },
        );
        if let Ok(obs) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
            obs.observe(&el);
        }
        // The toolbar lives as long as the app, so the observer is never
        // disconnected.
        cb.forget();
    });

    // Derived: current file name
    let file_name = Memo::new(move |_| {
        let files = state.library.files().get();
        let idx = state.library.current_index().get()?;
        files.get(idx).map(|f| f.name.clone())
    });

    // Derived: source-site metadata of current file
    let site_metadata = Memo::new(move |_| {
        let files = state.library.files().get();
        let idx = state.library.current_index().get()?;
        files.get(idx).and_then(|f| f.site_metadata.clone())
    });

    // Derived: the licence badge's label, the same one the search results
    // show. Licences that are not Creative Commons (GFDL, "Public domain",
    // "Fair use" from Wikimedia) show their name as sent, so their licence
    // dialog can be opened too.
    let license_badge = Memo::new(move |_| {
        let meta = site_metadata.get()?;
        license_label(&get_xc_field(&meta.fields, "License")?)
    });

    // Derived: is current file unsaved (recording not yet saved by user)
    let is_unsaved = Memo::new(move |_| {
        let idx = state.library.current_index().get();
        state.library.files().with(|files| {
            idx.and_then(|i| files.get(i))
                .is_some_and(|f| f.status == FileStatus::Unsaved)
        })
    });

    // Derived: the current file is offered for saving. In the apps a recording
    // in progress is written by the native side ("To file") or kept until it
    // stops ("To memory"), so Save is offered only once it has stopped.
    let offers_save = Memo::new(move |_| {
        let idx = state.library.current_index().get();
        let live_entry = state.live_entry();
        state.library.files().with(|files| {
            idx.and_then(|i| files.get(i))
                .is_some_and(|f| crate::file_status::shown_unsaved(state, f, live_entry))
        })
    });

    // Derived: the current file has a Download button.
    let has_download = Memo::new(move |_| {
        let idx = state.library.current_index().get();
        state.library.files().with(|files| {
            idx.and_then(|i| files.get(i))
                .is_some_and(|f| crate::file_status::has_download(state, f))
        })
    });

    let heading_upload = Memo::new(move |_| heading_upload(state));

    // Derived: the current file can be saved to Google Drive, and is not there.
    let save_to_drive = Memo::new(move |_| heading_save(state));

    // Derived: the current file is the live sound, which has nothing to export yet.
    let is_live = Memo::new(move |_| {
        let live = state.live_index();
        live.is_some() && live == state.library.current_index().get()
    });

    // Derived: a Save of the current file is running (Tauri), so Save is
    // shown busy and can't be pressed again.
    let is_saving = Memo::new(move |_| {
        let Some(id) = state.library.current_index().get().and_then(|i| {
            state
                .library
                .files()
                .with(|files| files.get(i).map(|f| f.id))
        }) else {
            return false;
        };
        state
            .library
            .saving_recordings()
            .with(|ids| ids.contains(&id))
    });

    // Derived: badge data for current file
    let current_badge_data = Memo::new(move |_| {
        let files = state.library.files().get();
        let idx = state.library.current_index().get()?;
        let f = files.get(idx)?;
        let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
        let groups = file_groups::compute_all_groups(&names, &files);
        let gi = groups.get(idx)?;

        let cc_info = f.site_metadata.as_ref().and_then(|meta| {
            let lic = get_xc_field(&meta.fields, "License")?;
            let label = parse_cc_license(&lic)?;
            Some(label)
        });

        Some(FileBadgeData {
            sample_rate: f.audio.sample_rate,
            bits_per_sample: f.audio.metadata.bits_per_sample,
            is_float: f.audio.metadata.is_float,
            duration_secs: file_badges::shown_duration_secs(state, f),
            is_streaming: streaming_source::is_streaming(f.audio.source.as_ref()),
            track: gi.track.clone(),
            sequence: gi.sequence.clone(),
            cc_license: cc_info,
            cc_tooltip: None, // toolbar renders CC separately
            heterodyne_tooltip: file_badges::heterodyne_tooltip(f),
            corrected_rate: file_badges::corrected_rate_badge(f),
            is_synth: f.site().is_some_and(|s| s.is_synth()),
            file_index: idx,
            file_id: f.id,
        })
    });

    // The badge row is drawn again when the current file, its badges or its
    // licence change, which may not resize the toolbar, so the licence label
    // is fitted again after each redraw too.
    Effect::new(move |_| {
        file_name.track();
        current_badge_data.track();
        license_badge.track();
        is_unsaved.track();
        heading_upload.track();
        save_to_drive.track();
        if let Some(el) = toolbar_ref.get() {
            request_animation_frame(move || fit_licence_label(&el));
        }
    });

    // Derived: sequence group files (for dropdown)
    let seq_group_files = Memo::new(move |_| {
        let files = state.library.files().get();
        let idx = state.library.current_index().get()?;
        let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
        let groups = file_groups::compute_all_groups(&names, &files);
        let cur_seq = groups.get(idx)?.sequence.as_ref()?;
        let key = cur_seq.sequence_key.clone();
        let tlabel = cur_seq.track_label.clone();
        let mut matches: Vec<(usize, String, u32)> = groups
            .iter()
            .enumerate()
            .filter_map(|(i, g)| {
                let s = g.sequence.as_ref().filter(|_| files[i].closing.is_none())?;
                if s.sequence_key == key && s.track_label == tlabel {
                    Some((i, files[i].name.clone(), s.sequence_number))
                } else {
                    None
                }
            })
            .collect();
        matches.sort_erased_by_key(|(_, _, n)| *n);
        Some(matches)
    });

    // Derived: track group files (for dropdown)
    let track_group_files = Memo::new(move |_| {
        let files = state.library.files().get();
        let idx = state.library.current_index().get()?;
        let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
        let groups = file_groups::compute_all_groups(&names, &files);
        let cur_track = groups.get(idx)?.track.as_ref()?;
        let key = cur_track.group_key.clone();
        let matches: Vec<(usize, String, String)> = groups
            .iter()
            .enumerate()
            .filter_map(|(i, g)| {
                let t = g.track.as_ref().filter(|_| files[i].closing.is_none())?;
                if t.group_key == key {
                    Some((i, files[i].name.clone(), t.label.clone()))
                } else {
                    None
                }
            })
            .collect();
        Some(matches)
    });

    // Derived: status prefix for document title
    let status_prefix = Memo::new(move |_| {
        let recording = state.recording_now();
        let listening = state.hearing_live();
        let playing = state.playback.is_playing().get();
        let rec_ready = state.mic.record_ready_state().get();
        let muted = state.mic.mute_output().get();
        let mode = state.playback.mode().get();
        let hfr_on = state.viewmode.focus_stack().get().hfr_enabled();
        let acq_state = state.mic.acquisition_state().get();

        let mut parts = Vec::new();

        // "Ready to record" dialog active
        if rec_ready == RecordReadyState::AwaitingConfirmation {
            return Some("\u{23F8} Rec ready\u{2026}".to_string()); // ⏸ Rec ready…
        }

        // Mic warm-up / muted listen
        if listening && muted && acq_state == MicAcquisitionState::Ready {
            return Some("\u{23F8} Mic ready\u{2026}".to_string()); // ⏸ Mic ready…
        }

        if recording {
            parts.push("\u{1F534}"); // 🔴
        }
        if listening {
            // Show plain mic when output is muted or HFR is off (1:1 passthrough),
            // bat-mic when an HFR transform is actually doing something to the audio.
            let frequency_shifted = hfr_on && !muted && mode != PlaybackMode::Normal;
            if frequency_shifted {
                parts.push("\u{1F3A4}\u{1F987}"); // 🎤🦇
            } else {
                parts.push("\u{1F3A4}"); // 🎤
            }
        } else if playing && !recording {
            parts.push("\u{25B6}\u{FE0F}"); // ▶️
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(""))
        }
    });

    // Derived: recording file name
    let recording_file_name = Memo::new(move |_| {
        let recording = state.recording_now();
        let listening = state.hearing_live();
        if recording || (recording && listening) {
            let files = state.library.files().get();
            state
                .live_index()
                .and_then(|idx| files.get(idx).map(|f| f.name.clone()))
                .or_else(|| file_name.get())
        } else {
            None
        }
    });

    // Derived: center text
    let center_text = Memo::new(move |_| {
        // The badges beside it are the open file's. The mic's sign beside
        // "Oversample" and the bottom bar say that the mic is on.
        let open = state.mic_shown();
        let recording = state.recording_now() && open;
        let listening = state.hearing_live() && open;

        if recording {
            let _ = state.mic.timer_tick().get(); // subscribe to timer ticks
            let start = state.recording_started_ms_untracked().unwrap_or(0.0);
            let now = js_sys::Date::now();
            let secs = (now - start) / 1000.0;
            let dur = crate::format_time::format_duration_compact(secs);
            let name = recording_file_name.get().unwrap_or_default();
            if name.is_empty() {
                format!("Recording ({})", dur)
            } else {
                format!("Recording ({}) \u{2014} {}", dur, name)
            }
        } else if listening {
            // The benchmark + synthetic-signal test modes drive the real listen
            // pipeline; title them as what they are rather than "Monitoring live mic".
            if crate::audio::synth_bench::is_running() {
                "Benchmarking...".to_string()
            } else if let Some(sig) = crate::audio::synthetic_mic::active_label() {
                format!("Test signal: {sig}")
            } else {
                "Monitoring live mic".to_string()
            }
        } else {
            file_name.get().unwrap_or_default()
        }
    });

    // Effect: update document title
    Effect::new(move |_| {
        let prefix = status_prefix.get();
        let name = file_name.get();
        let recording = state.recording_now();
        let listening = state.hearing_live();

        let title = if recording {
            let _ = state.mic.timer_tick().get(); // subscribe for live updates
            let start = state.recording_started_ms_untracked().unwrap_or(0.0);
            let now = js_sys::Date::now();
            let secs = (now - start) / 1000.0;
            let dur = crate::format_time::format_duration_compact(secs);
            let pfx = prefix.as_deref().unwrap_or("");
            format!("{} Recording ({}) - Oversample", pfx, dur)
        } else {
            let listen_label = if crate::audio::synth_bench::is_running() {
                "Benchmarking...".to_string()
            } else if let Some(sig) = crate::audio::synthetic_mic::active_label() {
                format!("Test signal: {sig}")
            } else {
                "Monitoring live mic".to_string()
            };
            match (prefix.as_deref(), listening, name.as_deref()) {
                (Some(pfx), true, _) => format!("{} {} - Oversample", pfx, listen_label),
                (Some(pfx), false, Some(name)) => format!("{} {} - Oversample", pfx, name),
                (Some(pfx), false, None) => format!("{} Oversample", pfx),
                (None, _, Some(name)) => format!("{} - Oversample", name),
                (None, _, None) => "Oversample".to_string(),
            }
        };

        if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
            doc.set_title(&title);
        }
    });

    // Close the sequence and track menus when the current file changes or a
    // sidebar opens or closes. The menus draw above the phone sidebars
    // (style.css, .badge-dropdown-panel), so a menu left open would cover a
    // sidebar opened after it.
    Effect::new(move |_| {
        let _ = state.library.current_index().get();
        let _ = state.panels.left_collapsed().get();
        let _ = state.panels.right_collapsed().get();
        seq_dropdown_open.set(false);
        track_dropdown_open.set(false);
    });

    // Close the sequence and track menus on Escape, and on a press anywhere
    // except the menu and the two buttons that open it. Pressing a button
    // again still closes its menu, through the button's own click handler.
    // Both listeners run in the capture phase, so they see the event before
    // any element stops it. When a menu is open, the Escape key press is
    // stopped here, because the window's Escape handler in app.rs would
    // otherwise also stop listening or recording. The Toolbar is never
    // unmounted, so the listeners stay for the life of the page;
    // `try_get_untracked` keeps them from panicking if the signals are ever
    // disposed.
    if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
        let menu_open = move || {
            seq_dropdown_open.try_get_untracked().unwrap_or(false)
                || track_dropdown_open.try_get_untracked().unwrap_or(false)
        };
        let close_menus = move || {
            seq_dropdown_open.set(false);
            track_dropdown_open.set(false);
        };
        let on_key = wasm_bindgen::closure::Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(
            move |ev: web_sys::KeyboardEvent| {
                if ev.key() == "Escape" && menu_open() {
                    close_menus();
                    ev.stop_propagation();
                    ev.prevent_default();
                }
            },
        );
        let _ = doc.add_event_listener_with_callback_and_bool(
            "keydown",
            on_key.as_ref().unchecked_ref(),
            true,
        );
        on_key.forget();
        let on_press = wasm_bindgen::closure::Closure::<dyn Fn(web_sys::PointerEvent)>::new(
            move |ev: web_sys::PointerEvent| {
                if !menu_open() {
                    return;
                }
                let on_menu_or_button = ev
                    .target()
                    .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                    .and_then(|el| el.closest(BADGE_MENU_PARTS).ok().flatten())
                    .is_some();
                if !on_menu_or_button {
                    close_menus();
                }
            },
        );
        let _ = doc.add_event_listener_with_callback_and_bool(
            "pointerdown",
            on_press.as_ref().unchecked_ref(),
            true,
        );
        on_press.forget();
    }

    // Download/save handler for toolbar
    let on_toolbar_download = move |_: web_sys::MouseEvent| {
        let Some(file_id) = state.current_file_id() else {
            return;
        };
        if is_tauri {
            // A "To memory" recording: write the file now. It counts as saved
            // once the file is written.
            wasm_bindgen_futures::spawn_local(async move {
                crate::audio::live_recording::save_unsaved_recording(state, file_id).await;
            });
        } else {
            crate::file_status::download_recording(state, file_id);
        }
    };

    view! {
        <div class="toolbar" node_ref=toolbar_ref>
            // Left: sidebar tab button
            <button
                class=move || if !state.panels.left_collapsed().get() {
                    "toolbar-sidebar-tab toolbar-sidebar-tab-left active"
                } else {
                    "toolbar-sidebar-tab toolbar-sidebar-tab-left"
                }
                on:click=move |ev: web_sys::MouseEvent| {
                    ev.stop_propagation();
                    state.panels.left_collapsed().update(|c| *c = !*c);
                    if !state.panels.left_collapsed().get_untracked() && state.status.is_mobile().get_untracked() {
                        state.panels.right_collapsed().set(true);
                    }
                }
                title=move || if state.panels.left_collapsed().get() { "Show sidebar" } else { "Hide sidebar" }
            ><Icon kind=Icon::SidebarLeft /><span class="toolbar-sidebar-tab-label">"Files"</span></button>

            // Center: brand + filename (row 1) + badges (row 2)
            <div class="toolbar-title-center">
                // Row 1: brand + status icons + filename
                <div class="toolbar-title-row">
                    <span
                        class="toolbar-brand"
                        style=move || {
                            let mut s = String::from("cursor: pointer");
                            let mobile = state.status.is_mobile().get();
                            if mobile {
                                let has_file = file_name.get().is_some();
                                let recording = state.recording_now();
                                let listening = state.hearing_live();
                                if has_file || recording || listening {
                                    s.push_str("; display: none");
                                }
                            }
                            s
                        }
                        on:click=move |_| show_about.set(true)
                        title="About"
                    ><b>"Oversample"</b>" "<span style="font-style: italic; opacity: 0.45; font-weight: 300;">"beta"</span></span>

                    <span class="toolbar-status-icons">
                        {move || state.recording_now().then(|| view! {
                            <span class="toolbar-rec-dot"></span>
                        })}
                        {move || {
                            let listening = state.hearing_live();
                            let playing = state.playback.is_playing().get();
                            let recording = state.recording_now();

                            if listening {
                                let muted = state.mic.mute_output().get();
                                let mode = state.playback.mode().get();
                                let hfr_on = state.viewmode.focus_stack().get().hfr_enabled();
                                let frequency_shifted = hfr_on && !muted && mode != PlaybackMode::Normal;
                                if frequency_shifted {
                                    Some(view! { <Icon kind=Icon::Mic /><Icon kind=Icon::Bat /> }.into_any())
                                } else {
                                    Some(view! { <Icon kind=Icon::Mic /> }.into_any())
                                }
                            } else if playing && !recording {
                                Some(view! { <Icon kind=Icon::Play /> }.into_any())
                            } else {
                                None
                            }
                        }}
                    </span>

                    <span
                        class="toolbar-title-filename"
                        title=move || {
                            let name = file_name.get().unwrap_or_default();
                            if name.is_empty() { String::new() } else { name }
                        }
                    >
                        {move || is_unsaved.get().then(|| view! {
                            <span class="file-unsaved-asterisk" title="Unsaved recording">"*"</span>
                        })}
                        {move || center_text.get()}
                    </span>

                </div>

                // Row 2: badge row (replaces old info-row)
                <div class="toolbar-badge-row">
                    {move || {
                        let has_file = file_name.get().is_some();
                        if !has_file {
                            return None;
                        }

                        let badge_data = current_badge_data.get();
                        let license = license_badge.get();
                        let unsaved = offers_save.get();

                        Some(view! {
                            // FileBadgeRow (sample rate, bit depth, duration, streaming, seq, track)
                            {badge_data.map(|data| {
                                let on_seq = Callback::new(move |()| {
                                    track_dropdown_open.set(false);
                                    seq_dropdown_open.update(|v| *v = !*v);
                                });
                                let on_track = Callback::new(move |()| {
                                    seq_dropdown_open.set(false);
                                    track_dropdown_open.update(|v| *v = !*v);
                                });
                                view! {
                                    <FileBadgeRow
                                        data=data
                                        context="toolbar"
                                        show_group_badges=Signal::derive(move || true)
                                        group_dropdowns=true
                                        on_seq_click=on_seq
                                        on_track_click=on_track
                                    />
                                }
                            })}

                            {move || heading_upload.get().map(|u| u.badge())}

                            // "* File unsaved" (a fact, amber text) and the
                            // Download or Save button (a control, amber box). Once
                            // the recording was downloaded, Download is grey.
                            {(unsaved || has_download.get()).then(|| {
                                let (btn_label, btn_title) = if is_tauri {
                                    ("Save", "Save recording")
                                } else {
                                    ("Download", "Download WAV")
                                };
                                view! {
                                    // "Uploading to Google Drive" is in its place below.
                                    {move || (unsaved && heading_upload.get().is_none()).then(|| view! {
                                        <span class="badge-fact unsaved">"* File unsaved"</span>
                                    })}
                                    <button
                                        class="badge-btn"
                                        class:unsaved=move || unsaved && heading_upload.get().is_none()
                                        title=btn_title
                                        disabled=move || is_saving.get()
                                        aria-busy=move || is_saving.get().then_some("true")
                                        on:click=on_toolbar_download
                                    ><Icon kind=Icon::Download />" "{btn_label}</button>
                                }
                            })}

                            // Grey also for an unsaved recording: Download, beside
                            // it, is the amber one. On a phone it is in the "…" menu,
                            // as Export is (style.css).
                            {move || save_to_drive.get().map(|file_id| view! {
                                <button
                                    class="badge-btn toolbar-drive-btn"
                                    on:click=move |_| save_from_heading(state, file_id)
                                ><Icon kind=Icon::CloudUp />" "{SAVE_TO_DRIVE}</button>
                            })}

                            // Licence button: opens the licence dialog. It is a
                            // box (badge-btn) like every other control in the
                            // badge row, because on 2026-11-14 the user chose
                            // badge style option A: anything that can be pressed
                            // is a box, and every fact is plain text. As plain
                            // text it looked like a fact, and on a phone, which
                            // has no hover, nothing showed that it could be pressed.
                            // CC licences show the CC icon and drop "CC " from the label.
                            {license.map(|label| {
                                let is_cc = label.is_cc;
                                let short_label = label.badge_text().to_string();
                                view! {
                                    <button
                                        class="badge-btn toolbar-cc-badge"
                                        title="License details"
                                        on:click=move |e: web_sys::MouseEvent| {
                                            e.stop_propagation();
                                            show_cc_modal.set(true);
                                        }
                                    >
                                        {if is_cc {
                                            view! { <span class="toolbar-cc-icon"></span> }.into_any()
                                        } else {
                                            view! { <Icon kind=Icon::Document class="toolbar-license-icon" /> }.into_any()
                                        }}
                                        <span class="toolbar-cc-label">{short_label}</span>
                                    </button>
                                }
                            })}

                            // How to save a file that is not on the computer, such as a
                            // recording from the library or a synthetic sound. An unsaved
                            // recording has Download in its place. On a phone, which has
                            // no room here, it is in the "…" menu (style.css).
                            {(!unsaved && !is_live.get()).then(|| view! {
                                <button
                                    class="badge-btn toolbar-export-btn"
                                    title="Save as a WAV or MP4 file"
                                    on:click=move |_| open_export_panel(state)
                                ><Icon kind=Icon::Download />" Export\u{2026}"</button>
                            })}
                        })
                    }}

                    // Sequence dropdown panel
                    {move || seq_dropdown_open.get().then(|| {
                        let items = seq_group_files.get().unwrap_or_default();
                        let current = state.library.current_index().get();
                        view! {
                            <div class="badge-dropdown-panel">
                                {items.into_iter().map(|(idx, name, seq_num)| {
                                    let is_current = current == Some(idx);
                                    let cls = if is_current { "badge-dropdown-item active" } else { "badge-dropdown-item" };
                                    view! {
                                        <div
                                            class=cls
                                            on:click=move |e: web_sys::MouseEvent| {
                                                e.stop_propagation();
                                                state.library.current_index().set(Some(idx));
                                                seq_dropdown_open.set(false);
                                            }
                                        >
                                            <span class="file-badge badge-fact">{format!("#{}", seq_num)}</span>
                                            <span>{name}</span>
                                        </div>
                                    }
                                }).collect::<Vec<_>>()}
                            </div>
                        }
                    })}

                    // Track dropdown panel
                    {move || track_dropdown_open.get().then(|| {
                        let items = track_group_files.get().unwrap_or_default();
                        let current = state.library.current_index().get();
                        view! {
                            <div class="badge-dropdown-panel">
                                {items.into_iter().map(|(idx, name, label)| {
                                    let is_current = current == Some(idx);
                                    let cls = if is_current { "badge-dropdown-item active" } else { "badge-dropdown-item" };
                                    view! {
                                        <div
                                            class=cls
                                            on:click=move |e: web_sys::MouseEvent| {
                                                e.stop_propagation();
                                                state.library.current_index().set(Some(idx));
                                                track_dropdown_open.set(false);
                                            }
                                        >
                                            <span class="file-badge badge-fact">{format!("[{}]", label)}</span>
                                            <span>{name}</span>
                                        </div>
                                    }
                                }).collect::<Vec<_>>()}
                            </div>
                        }
                    })}
                </div>
            </div>

            // Right: overflow menu + right sidebar tab
            <div class="toolbar-right-group">
                <div class="toolbar-overflow-wrap">
                    <button
                        class="toolbar-overflow-btn"
                        on:click=move |ev: web_sys::MouseEvent| {
                            ev.stop_propagation();
                            overflow_menu_open.update(|v| *v = !*v);
                        }
                        title="More actions"
                    >"\u{2026}"</button>
                    {move || overflow_menu_open.get().then(|| view! {
                        <div class="toolbar-overflow-backdrop" on:click=move |_| overflow_menu_open.set(false)></div>
                        <div class="toolbar-overflow-menu" on:click=move |_| overflow_menu_open.set(false)>
                            <OffButton
                                class="toolbar-overflow-item"
                                on_press=Callback::new(move |_| state.undo_annotations())
                                off=Signal::derive(move || (!state.can_undo()).then_some(Off::NothingToUndo))
                            >
                                <span class="toolbar-overflow-icon"><Icon kind=Icon::Undo /></span>
                                "Undo"
                            </OffButton>
                            <OffButton
                                class="toolbar-overflow-item"
                                on_press=Callback::new(move |_| state.redo_annotations())
                                off=Signal::derive(move || (!state.can_redo()).then_some(Off::NothingToRedo))
                            >
                                <span class="toolbar-overflow-icon"><Icon kind=Icon::Redo /></span>
                                "Redo"
                            </OffButton>
                            <div class="toolbar-overflow-separator"></div>
                            <button
                                class="toolbar-overflow-item"
                                on:click=move |_| {
                                    let idx = state.viewmode.nav_index().get_untracked();
                                    if idx == 0 { return; }
                                    let new_idx = idx - 1;
                                    state.viewmode.nav_index().set(new_idx);
                                    let hist = state.viewmode.nav_history().get_untracked();
                                    if let Some(entry) = hist.get(new_idx) {
                                        state.suspend_follow();
                                        state.view.scroll_offset().set(entry.scroll_offset);
                                        state.view.zoom_level().set(entry.zoom_level);
                                    }
                                }
                                disabled=move || state.viewmode.nav_index().get() == 0
                            >
                                <span class="toolbar-overflow-icon"><Icon kind=Icon::ArrowLeft /></span>
                                "Back"
                            </button>
                            <button
                                class="toolbar-overflow-item"
                                on:click=move |_| {
                                    let idx = state.viewmode.nav_index().get_untracked();
                                    let hist = state.viewmode.nav_history().get_untracked();
                                    if idx + 1 >= hist.len() { return; }
                                    let new_idx = idx + 1;
                                    state.viewmode.nav_index().set(new_idx);
                                    if let Some(entry) = hist.get(new_idx) {
                                        state.suspend_follow();
                                        state.view.scroll_offset().set(entry.scroll_offset);
                                        state.view.zoom_level().set(entry.zoom_level);
                                    }
                                }
                                disabled=move || {
                                    let idx = state.viewmode.nav_index().get();
                                    let len = state.viewmode.nav_history().get().len();
                                    idx + 1 >= len
                                }
                            >
                                <span class="toolbar-overflow-icon"><Icon kind=Icon::ArrowRight /></span>
                                "Forward"
                            </button>
                            // Phones only (style.css): Export and "Save to Google
                            // Drive" under the file name are hidden there, and the
                            // gear button when the phone is held sideways.
                            <div class="toolbar-overflow-separator toolbar-overflow-phone-only"></div>
                            {move || save_to_drive.get().map(|file_id| view! {
                                <button
                                    class="toolbar-overflow-item toolbar-overflow-phone-only"
                                    on:click=move |_| save_from_heading(state, file_id)
                                >
                                    <span class="toolbar-overflow-icon"><Icon kind=Icon::CloudUp /></span>
                                    {SAVE_TO_DRIVE}
                                </button>
                            })}
                            {file_name.get().is_some().then(|| view! {
                                <button
                                    class="toolbar-overflow-item toolbar-overflow-phone-only"
                                    on:click=move |_| open_export_panel(state)
                                >
                                    <span class="toolbar-overflow-icon"><Icon kind=Icon::Download /></span>
                                    "Export\u{2026}"
                                </button>
                            })}
                            <button
                                class="toolbar-overflow-item toolbar-overflow-settings"
                                on:click=move |_| state.dialogs.settings_open().set(true)
                            >
                                <span class="toolbar-overflow-icon"><Icon kind=Icon::Settings /></span>
                                "Settings"
                            </button>
                        </div>
                    })}
                </div>
                // Opens the Settings window. In the toolbar, not the file
                // sidebar, so it is there when the sidebar is hidden. On a
                // phone it is left of the "…" button, and on a phone held
                // sideways the "Settings" item of the menu above (style.css).
                <button
                    class="toolbar-settings-btn"
                    on:click=move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        state.dialogs.settings_open().set(true);
                    }
                    title="Settings"
                    aria-label="Settings"
                ><Icon kind=Icon::Settings /></button>
                <button
                    class=move || if !state.panels.right_collapsed().get() {
                        "toolbar-sidebar-tab toolbar-sidebar-tab-right active"
                    } else {
                        "toolbar-sidebar-tab toolbar-sidebar-tab-right"
                    }
                    on:click=move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        state.panels.right_collapsed().update(|c| *c = !*c);
                        if !state.panels.right_collapsed().get_untracked() && state.status.is_mobile().get_untracked() {
                            state.panels.left_collapsed().set(true);
                        }
                    }
                    title=move || if state.panels.right_collapsed().get() { "Show info panel" } else { "Hide info panel" }
                ><span class="toolbar-sidebar-tab-label">"Info"</span><Icon kind=Icon::SidebarRight /></button>
            </div>

            // CC License modal
            {move || show_cc_modal.get().then(|| {
                let site_meta = site_metadata.get();
                // Xeno-canto's Recordist, or Wikimedia's Author, in the same row.
                let person = site_meta.as_ref().and_then(|m| m.credited_person());
                let (meta, site) = match site_meta {
                    Some(m) => (m.fields, Some(m.site)),
                    None => (Vec::new(), None),
                };
                let field = |key: &str| get_xc_field(&meta, key);
                let species = field("Species").unwrap_or_default();
                let sci_name = field("Scientific name").unwrap_or_default();
                let date = field("Date").unwrap_or_default();
                let attribution = field("Attribution").unwrap_or_default();
                let url = field("URL").unwrap_or_default();
                let lic = field("License").unwrap_or_default();
                let is_cc = parse_cc_license(&lic).is_some();
                let title = license_dialog_title(&lic);
                let name_row = license_name_row(&lic, field("License URL").as_deref());
                let device = field("Device").unwrap_or_default();
                let mic = field("Microphone").unwrap_or_default();
                let method = field("Method").unwrap_or_default();
                let quality = field("Quality").unwrap_or_default();
                let quality_label = site
                    .as_ref()
                    .map_or("Quality", |s| s.field_label("Quality"));
                let location = field("Location").unwrap_or_default();
                let country = field("Country").unwrap_or_default();
                let loc_display = if !location.is_empty() && !country.is_empty() {
                    format!("{}, {}", location, country)
                } else if !location.is_empty() {
                    location
                } else {
                    country
                };
                let is_demo = {
                    let files = state.library.files().get();
                    let idx = state.library.current_index().get();
                    idx.and_then(|i| files.get(i))
                        .map(|f| f.is_demo)
                        .unwrap_or(false)
                };
                // The "Open on <site>" link, when the file has a page URL.
                // Non-breaking hyphen, so "Xeno-canto" stays on one line.
                let open_link = site.filter(|_| !url.is_empty()).map(|site| {
                    let label = format!("Open on {} \u{2197}", site.name().replace('-', "\u{2011}"));
                    (url, label)
                });

                let icon = move || if is_cc {
                    view! {
                        <span class="toolbar-cc-icon" style="width: 16px; height: 16px; margin-right: 6px;"></span>
                    }.into_any()
                } else {
                    view! { <Icon kind=Icon::Document class="cc-modal-license-icon" /> }.into_any()
                };
                view! {
                    <Modal title=title on_close=move |_| show_cc_modal.set(false) class="cc-modal" icon=icon>
                            <div class="modal-body">
                                // Species heading
                                {(!species.is_empty()).then(|| view! {
                                    <div class="cc-species">
                                        {species}
                                        {(!sci_name.is_empty()).then(|| view! {
                                            <span class="cc-sci-name">{format!(" ({})", sci_name)}</span>
                                        })}
                                    </div>
                                })}

                                // Key fields
                                <div class="cc-fields">
                                    {person.map(|(label, name)| view! {
                                        <div class="cc-row">
                                            <span class="cc-label">{label}</span>
                                            <span class="cc-value">{name}</span>
                                        </div>
                                    })}
                                    {(!date.is_empty()).then(|| view! {
                                        <div class="cc-row">
                                            <span class="cc-label">"Date"</span>
                                            <span class="cc-value">{date}</span>
                                        </div>
                                    })}
                                    {(!loc_display.is_empty()).then(|| view! {
                                        <div class="cc-row">
                                            <span class="cc-label">"Location"</span>
                                            <span class="cc-value">{loc_display}</span>
                                        </div>
                                    })}
                                    {(!device.is_empty()).then(|| view! {
                                        <div class="cc-row">
                                            <span class="cc-label">"Device"</span>
                                            <span class="cc-value">{device}</span>
                                        </div>
                                    })}
                                    {(!mic.is_empty()).then(|| view! {
                                        <div class="cc-row">
                                            <span class="cc-label">"Microphone"</span>
                                            <span class="cc-value">{mic}</span>
                                        </div>
                                    })}
                                    {(!method.is_empty()).then(|| view! {
                                        <div class="cc-row">
                                            <span class="cc-label">"Method"</span>
                                            <span class="cc-value">{method}</span>
                                        </div>
                                    })}
                                    {(!quality.is_empty()).then(|| view! {
                                        <div class="cc-row">
                                            <span class="cc-label">{quality_label}</span>
                                            <span class="cc-value">{quality}</span>
                                        </div>
                                    })}
                                </div>

                                // Attribution
                                {(!attribution.is_empty()).then(|| view! {
                                    <div class="cc-attribution">{attribution}</div>
                                })}

                                // The licence's full name, linked to its text when
                                // license_link finds an address for it. Left out
                                // when it would only repeat the title.
                                {name_row.map(|row| {
                                    let name = match row.href {
                                        Some(href) => view! {
                                            <a href=href target="_blank" rel="noopener">{row.text}</a>
                                        }.into_any(),
                                        None => view! { <span>{row.text}</span> }.into_any(),
                                    };
                                    view! { <div class="cc-license-link">{name}</div> }
                                })}

                                // Links row
                                <div class="cc-links">
                                    {open_link.map(|(url, open_label)| view! {
                                        <a class="cc-link-btn" href=url target="_blank" rel="noopener">{open_label}</a>
                                    })}
                                    <button class="cc-link-btn" on:click=move |e: web_sys::MouseEvent| {
                                        e.stop_propagation();
                                        show_cc_modal.set(false);
                                        state.panels.right_tab().set(RightSidebarTab::Metadata);
                                        state.panels.right_collapsed().set(false);
                                    }>"More metadata\u{2026}"</button>
                                </div>

                                // Demo archive notice
                                {is_demo.then(|| view! {
                                    <div class="cc-demo-notice">
                                        "Retrieved from the "
                                        <a href="https://github.com/pengowray/bat-demo-sounds" target="_blank" rel="noopener">"bat demo sounds archive"</a>
                                        "."
                                    </div>
                                })}
                            </div>
                    </Modal>
                }
            })}

            {move || show_about.get().then(|| {
                crate::components::modal::close_on_back(Callback::new(move |_| show_about.set(false)));
                view! {
                <div class="about-overlay" on:click=move |_| show_about.set(false)>
                    <div class="about-dialog" on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()>
                        <img src="about-icon.png" alt="Oversample" style="width: 200px; height: 200px; display: block; margin: 0 auto 12px auto;"/>
                        <div class="about-header" style="text-align: center;">
                            <span class="about-title"><b>"Oversample"</b></span>
                            <div style="font-size: 12px; color: #bbb; margin-top: 4px;">
                                {
                                    let ver = crate::version::APP_VERSION;
                                    let hash = env!("GIT_HASH");
                                    if ver.starts_with("0.") {
                                        format!("v{ver} (beta) [{hash}]")
                                    } else {
                                        format!("v{ver} [{hash}]")
                                    }
                                }
                            </div>
                            <div style="font-size: 11px; color: #aaa; margin-top: 2px;">"by Pengo Wray"</div>
                        </div>
                        <p class="about-desc">"Bat call viewer and acoustic analysis tool."</p>
                        <div style="margin-top: 12px; font-size: 11px; color: #999; line-height: 1.8;">
                            "Thanks to the libraries and code that make this possible:"
                            <div style="margin-top: 6px; columns: 2; column-gap: 16px;">
                                <div><a href="https://leptos.dev" target="_blank" style="color: #8cf; text-decoration: none;">"Leptos"</a></div>
                                <div><a href="https://tauri.app" target="_blank" style="color: #8cf; text-decoration: none;">"Tauri"</a></div>
                                <div><a href="https://crates.io/crates/realfft" target="_blank" style="color: #8cf; text-decoration: none;">"RealFFT"</a></div>
                                <div><a href="https://github.com/jhartquist/resonators" target="_blank" style="color: #8cf; text-decoration: none;">"resonators"</a></div>
                                <div><a href="https://crates.io/crates/cpal" target="_blank" style="color: #8cf; text-decoration: none;">"cpal"</a></div>
                                <div><a href="https://crates.io/crates/claxon" target="_blank" style="color: #8cf; text-decoration: none;">"Claxon"</a></div>
                                <div><a href="https://crates.io/crates/lewton" target="_blank" style="color: #8cf; text-decoration: none;">"Lewton"</a></div>
                                <div><a href="https://crates.io/crates/symphonia" target="_blank" style="color: #8cf; text-decoration: none;">"Symphonia"</a></div>
                                <div><a href="https://crates.io/crates/wasm-bindgen" target="_blank" style="color: #8cf; text-decoration: none;">"wasm-bindgen"</a></div>
                                <div><a href="https://crates.io/crates/web-sys" target="_blank" style="color: #8cf; text-decoration: none;">"web-sys"</a></div>
                            </div>
                            <div style="margin-top: 8px;">"and "<a href="https://github.com/jmears63/batgizmo-app-public" target="_blank" style="color: #8cf; text-decoration: none;">"batgizmo"</a>"."</div>
                            <div style="margin-top: 8px;">"App icon by "<a href="https://twitter.com/lordspikyfish" target="_blank" style="color: #8cf; text-decoration: none;">"spiky.fish"</a>"."</div>
                        </div>
                        <button class="about-close" on:click=move |_| show_about.set(false)>"Close"</button>
                    </div>
                </div>
            }
            })}
        </div>
    }
}
