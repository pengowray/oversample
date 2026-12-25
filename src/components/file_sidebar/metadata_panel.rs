//! The Info tab: what the current file's name, headers, embedded metadata and
//! source site say about it, and its size and hashes. This file has the
//! panel, its File section and the notes about a WAV file's structure. Each
//! other section is in a file of its own in `metadata_panel/`.

mod chimes;
mod dates;
mod guano;
mod identity;
mod position;
mod recorder;
mod rows;
mod site;
mod values;
mod x8_project;
mod zero_crossing;

use super::rate_notes_view::{note_selector, GuanoControls, RateNotes, TimeExpansionRow};
use crate::components::device_drawing::{DeviceDialog, DevicePictures};
use crate::file_status::FileStatus;
use crate::rate_notes::{file_rate_notes, NoteKind};
use crate::state::store_fields::*;
use crate::state::{AppState, MetadataView, RightSidebarTab};
use chimes::{chime_section, start_chime_search, ChimeSearch};
pub(crate) use dates::date_from_filename;
use dates::date_section;
use guano::{guano_action, guano_section};
use identity::file_identity_section;
use leptos::prelude::*;
use recorder::recorder_section;
use rows::{inline_row, path_row};
use site::site_section;
use values::{bit_depth_text, format_file_size, format_text, sample_rate_row_value};
use x8_project::x8_project_section;
use zero_crossing::zc_header_section;

/// One note about a WAV file's structure: amber when it changes which audio is
/// read, grey otherwise. A note with more detail opens on a click or tap to
/// show it (a tooltip would not show on a phone).
pub(super) fn wav_note_view(n: &crate::types::WavNote) -> impl IntoView {
    let class = if n.warning {
        "analysis-warning"
    } else {
        "metadata-note"
    };
    match n.detail.clone() {
        None => view! { <div class=class>{n.text.clone()}</div> }.into_any(),
        Some(detail) => view! {
            <details class=format!("{class} note-with-detail")>
                <summary>{n.text.clone()}</summary>
                <div class="note-detail">{detail}</div>
            </details>
        }
        .into_any(),
    }
}

/// Open the right sidebar on the Info tab, as the "Heterodyne recording" and
/// "Corrected ×10" badges do. On a phone the two sidebars are overlays, so
/// the Files sidebar is closed, as the toolbar's Show info panel button does.
/// If the panel is scrolled down, the note of kind `note` under the Sample
/// rate row is scrolled into view once drawn.
pub(crate) fn open_info_panel(state: AppState, note: NoteKind) {
    state.panels.right_tab().set(RightSidebarTab::Metadata);
    state.panels.right_collapsed().set(false);
    if state.status.is_mobile().get_untracked() {
        state.panels.left_collapsed().set(true);
    }
    request_animation_frame(move || {
        if let Some(el) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.query_selector(&note_selector(note)).ok().flatten())
        {
            let opts = web_sys::ScrollIntoViewOptions::new();
            opts.set_block(web_sys::ScrollLogicalPosition::Nearest);
            // The note annotates the Sample rate row above it, so bring that
            // row into view first. Then the note: "nearest" leaves it alone
            // when the first scroll already showed it.
            if let Some(row) = el.previous_element_sibling() {
                row.scroll_into_view_with_scroll_into_view_options(&opts);
            }
            el.scroll_into_view_with_scroll_into_view_options(&opts);
        }
    });
}

#[component]
pub(crate) fn MetadataPanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    let view_mode = state.panels.metadata_view();
    let chime_search: RwSignal<Option<ChimeSearch>> = RwSignal::new(None);
    let chime_generation = RwSignal::new(0u32);
    let device_dialog = RwSignal::new(None);
    Effect::new(move || start_chime_search(state, chime_search, chime_generation));
    let identical = Memo::new(move |_| crate::level_pass::current_channels_identical(state));

    view! {
        <div class="sidebar-panel">
            <div class="metadata-view-toggle">
                <button
                    class=move || if view_mode.get() == MetadataView::Formatted {
                        "psd-btn psd-btn-active"
                    } else {
                        "psd-btn"
                    }
                    on:click=move |_| view_mode.set(MetadataView::Formatted)
                    title="Pretty-print JSON, localize dates, show \u{00B0}F"
                >
                    "Formatted"
                </button>
                <button
                    class=move || if view_mode.get() == MetadataView::Original {
                        "psd-btn psd-btn-active"
                    } else {
                        "psd-btn"
                    }
                    on:click=move |_| view_mode.set(MetadataView::Original)
                    title="Show raw values as stored in the file"
                >
                    "Original"
                </button>
            </div>
            {move || {
                let files = state.library.files().get();
                let idx = state.library.current_index().get();
                let file = idx.and_then(|i| files.get(i));
                let view_mode = view_mode.get();

                match file {
                    None => view! {
                        <div class="sidebar-panel-empty">"No file selected"</div>
                    }.into_any(),
                    Some(f) => {
                        let meta = &f.audio.metadata;
                        let (size_str, size_label) = if meta.file_size > 0 {
                            (format_file_size(meta.file_size), "File size".to_string())
                        } else if f.audio.duration_secs > 0.0 {
                            let bytes_per_sample = u64::from(meta.bits_per_sample).max(16) / 8;
                            let num_samples = (f.audio.duration_secs * f.audio.sample_rate as f64).ceil() as u64;
                            let estimated = 44 + num_samples * u64::from(f.audio.channels) * bytes_per_sample;
                            (format!("~{}", format_file_size(estimated)), "File size (est.)".to_string())
                        } else {
                            ("0 B".to_string(), "File size".to_string())
                        };
                        let guano_fields: Vec<_> = meta.guano.as_ref()
                            .map(|g| g.fields.clone())
                            .unwrap_or_default();
                        let wav = meta.wav.clone().unwrap_or_default();
                        // Only the notes that change which audio is read. Data
                        // analysis lists every note, under File structure.
                        let structure_warnings: Vec<_> = wav.notes.iter()
                            .filter(|n| n.warning)
                            .map(wav_note_view)
                            .collect();
                        let recorder_block = wav.recorder_block.clone();
                        let wamd = wav.wamd.clone();
                        // Given out from the top of the panel down, so the
                        // sections below are built in the order they are shown.
                        let mut pictures = DevicePictures::new(view_mode, device_dialog);
                        let saved = f.status == FileStatus::Saved;

                        view! {
                            <div class="setting-group">
                                <div class="setting-group-title setting-group-title-major">"File"</div>
                                {inline_row("Name".into(), f.name.clone(), None)}
                                // Not while a recording is shown as unsaved
                                // (in progress, or "To memory").
                                {(crate::recording_folder::is_desktop(state) && saved)
                                    .then(|| f.disk_path().map(|p| path_row(state, p.to_string())))
                                    .flatten()}
                                {inline_row("Format".into(), format_text(meta), None)}
                                {inline_row("Duration".into(), crate::format_time::format_duration(f.audio.duration_secs, 3), None)}
                                // Not for a live recording: its length is still growing, and
                                // its rate is the microphone's.
                                {(f.audio.can_set_time_expansion() && saved).then(|| view! {
                                    <TimeExpansionRow
                                        file_id=f.id
                                        factor=f.audio.metadata.time_expansion.map_or(1.0, |te| te.factor)
                                        stored_rate=f.audio.stored_rate()
                                        loading=f.loading_id.is_some()
                                        saved=!f.read_only
                                    />
                                })}
                                {inline_row("Sample rate".into(), sample_rate_row_value(f.audio.sample_rate), None)}
                                <RateNotes
                                    notes=file_rate_notes(f)
                                    file_id=f.id
                                    stored_rate=f.audio.stored_rate()
                                    loading=f.loading_id.is_some()
                                    kept=crate::rate_notes::Kept::of(f)
                                />
                                // Writing the factor to the file goes with the
                                // factor. Restoring a changed file is under
                                // File Identity, beside the hashes it changes.
                                <GuanoControls
                                    file_id=f.id
                                    name=f.name.clone()
                                    action=guano_action(state, f).filter(|a| !a.is_undo())
                                    loading=f.loading_id.is_some()
                                />
                                // Known once the whole file has been read.
                                {
                                    let channels = f.audio.channels;
                                    move || {
                                        let same = if identical.get() { " (identical)" } else { "" };
                                        inline_row("Channels".into(), format!("{channels}{same}"), None)
                                    }
                                }
                                {inline_row("Bit depth".into(), bit_depth_text(meta), None)}
                                {inline_row(size_label, size_str, None)}
                                {crate::components::recording_uploads::info_row(state, f)}
                                {structure_warnings}
                            </div>
                            {date_section(f, view_mode)}
                            {chime_section(chime_search.get(), f, view_mode)}
                            {zc_header_section(f, view_mode)}
                            {site_section(state, f, view_mode, &mut pictures)}
                            {guano_section(&guano_fields, meta.format, view_mode, &mut pictures)}
                            {recorder_section(recorder_block, &[], view_mode, &mut pictures)}
                            {recorder_section(wamd, &guano_fields, view_mode, &mut pictures)}
                            {x8_project_section(f, &mut pictures)}
                            {if saved {
                                file_identity_section(f).into_any()
                            } else {
                                view! { <span></span> }.into_any()
                            }}
                        }.into_any()
                    }
                }
            }}
            <DeviceDialog open=device_dialog />
        </div>
    }
}
