use crate::annotations::{
    build_annotation_tree, collect_descendants, now_iso8601, renumber_children, Annotation,
    AnnotationId, AnnotationKind, AnnotationNode, AnnotationSet, Group,
};
use crate::components::kept_set::{KeptSet, KeptSetTitle};
use crate::components::off_button::OffButton;
use crate::off::Off;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::state::DropPosition;
use leptos::prelude::*;
use oversample_core::erased_sort::SortErased;
use wasm_bindgen::JsCast;

/// Time the resonator hot loop over a range of bank sizes and log the
/// result to the in-app Debug panel (right sidebar). Uses
/// `performance.now()` for wall time and yields to the browser between
/// every iteration so the main thread isn't blocked during the bench.
///
/// Upstream `process_samples` autovectorizes under LLVM when the target
/// feature is enabled at compile time, so this is a single timing (no
/// SIMD-vs-scalar comparison) — useful for perf regression tracking and
/// sanity-checking that simd128 is actually on in the current build.
pub(crate) fn run_resonator_bench(state: AppState) {
    use crate::dsp::resonators::bench_resonator_bank;

    wasm_bindgen_futures::spawn_local(async move {
        let Some(perf) = web_sys::window().and_then(|w| w.performance()) else {
            state.log_debug("warn", "bench: window.performance unavailable");
            return;
        };
        let now_ms = {
            let perf = perf.clone();
            move || perf.now()
        };

        let simd128 = cfg!(target_feature = "simd128");
        state.log_debug(
            "info",
            format!(
                "Resonators bench (target-feature simd128={}): 1s of 48 kHz audio, 10 iterations",
                if simd128 { "on" } else { "off" },
            ),
        );

        let sample_rate = 48_000u32;
        let samples_per_iter = sample_rate as usize; // ~1 second
        let iterations = 10;
        let bandwidth_hz = 20.0;

        for &num_bins in &[65usize, 129, 257, 513] {
            // Yield before each size so browser can run reactive work.
            crate::canvas::tile_cache::yield_to_browser().await;

            // Sum per-iteration timings, yielding between iterations to
            // keep individual main-thread blocks short. Each call builds
            // a fresh bank — construction cost is negligible.
            let mut total_ms = 0.0;
            for _ in 0..iterations {
                crate::canvas::tile_cache::yield_to_browser().await;
                let r = bench_resonator_bank(
                    num_bins,
                    samples_per_iter,
                    1,
                    bandwidth_hz,
                    sample_rate,
                    now_ms.clone(),
                );
                total_ms += r.elapsed_ms;
            }
            state.log_debug(
                "info",
                format!(
                    "bins={:>4}: {:>7.2} ms ({} iters)",
                    num_bins, total_ms, iterations
                ),
            );
        }
    });
}

/// The Annotations tab: the switch and storage line for annotations, then
/// the annotations in groups by where they came from (yours, the audio
/// file's cue points, imported from Xeno-canto, made by a detector or
/// classifier), the annotation file buttons, and last the other overlays.
#[component]
pub(crate) fn SelectionPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    let has_annotations = move || {
        let id = state.current_file_id_tracked()?;
        let store = state.annotations.store().get();
        let set = store.get(id)?;
        if set.annotations.is_empty() {
            None
        } else {
            Some(())
        }
    };

    let has_wav_markers = move || {
        let idx = state.library.current_index().get()?;
        let files = state.library.files().get();
        let file = files.get(idx)?;
        if file.wav_markers.is_empty() {
            None
        } else {
            Some(())
        }
    };

    let has_nothing = move || has_annotations().is_none() && has_wav_markers().is_none();

    view! {
        <div class="sidebar-panel">
            {move || {
                if has_nothing() {
                    view! {
                        <div class="sidebar-panel-empty">"No annotations"</div>
                    }.into_any()
                } else {
                    view! { <span></span> }.into_any()
                }
            }}
            <AnnotationsList />
            <crate::components::overlay_row::OtherOverlays />
        </div>
    }
}

/// Where an annotation came from, for the Annotations tab's groups.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    /// Made or edited by the user (and markers copied from cue points).
    Yours,
    /// Imported from a Xeno-canto annotation set (`xc:` tags).
    Imported,
    /// Made by a detector or classifier: the value of its `auto` tag.
    Generated(String),
}

/// The origin of an annotation from its own tags. `auto` wins over `xc:`,
/// as in `cloud::rules::merge`.
fn own_origin(a: &Annotation) -> Option<Origin> {
    use oversample_core::annotation_tags::{value_of, AUTO, XC_NS};
    if let Some(v) = value_of(&a.tags, None, AUTO) {
        return Some(Origin::Generated(v));
    }
    let xc = format!("{XC_NS}:");
    a.tags
        .iter()
        .any(|t| t.starts_with(&xc))
        .then_some(Origin::Imported)
}

/// The origin of a top-level node: its own, or for a group without one, the
/// origin all its children share. Children stay with their top-level node.
fn node_origin(node: &AnnotationNode) -> Origin {
    if let Some(o) = own_origin(&node.annotation) {
        return o;
    }
    let mut kids = node.children.iter().map(node_origin);
    match kids.next() {
        Some(first) if kids.all(|o| o == first) => first,
        _ => Origin::Yours,
    }
}

/// The current file's annotation tree split by origin: yours, imported, and
/// one list per set, by program and then in the order of their parts of the
/// recording.
fn split_by_origin(
    tree: Vec<AnnotationNode>,
) -> (
    Vec<AnnotationNode>,
    Vec<AnnotationNode>,
    Vec<(String, Vec<AnnotationNode>)>,
) {
    let mut yours = Vec::new();
    let mut imported = Vec::new();
    let mut generated: std::collections::BTreeMap<String, Vec<AnnotationNode>> = Default::default();
    for node in tree {
        match node_origin(&node) {
            Origin::Yours => yours.push(node),
            Origin::Imported => imported.push(node),
            Origin::Generated(v) => generated.entry(v).or_default().push(node),
        }
    }
    let mut generated: Vec<_> = generated.into_iter().collect();
    generated.sort_erased_by(|(a, _), (b, _)| crate::part_of::id_order(a, b));
    (yours, imported, generated)
}

/// Read-only list of file-embedded time markers — WAV cue points or
/// M4A/M4B chapters — parsed from the current file, with their overlay
/// switch and a button that copies them into the annotations as markers.
#[component]
fn WavMarkersList() -> impl IntoView {
    let state = expect_context::<AppState>();

    let markers = move || {
        let idx = state.library.current_index().get()?;
        let files = state.library.files().get();
        let file = files.get(idx)?;
        if file.wav_markers.is_empty() {
            return None;
        }
        let sr = file.audio.sample_rate;
        // Heading adapts to what kind of markers these are based on the
        // file format. Same underlying field, different source semantics.
        let (heading, tip) = match file.audio.metadata.format {
            crate::types::AudioFormat::M4a => (
                "Chapters in the audio file",
                "Copy these chapters into your annotations as markers. Chapters already copied are skipped.",
            ),
            _ => (
                "Cue points in the audio file",
                "Copy these cue points into your annotations as markers. Cue points already copied are skipped.",
            ),
        };
        Some((
            heading,
            tip,
            file.wav_markers
                .iter()
                .map(|m| {
                    let time_secs = m.position as f64 / sr as f64;
                    let time_str = crate::format_time::format_time_display(time_secs, 3);
                    let label = m
                        .label
                        .clone()
                        .unwrap_or_else(|| format!("Marker {}", m.id));
                    (m.position, time_str, label)
                })
                .collect::<Vec<_>>(),
        ))
    };

    view! {
        {move || {
            if let Some((heading, tip, items)) = markers() {
                view! {
                    <div class="setting-group cue-points-group">
                        <div class="setting-group-title">{heading}</div>
                        <crate::components::overlay_row::OverlayRow
                            overlay=crate::overlays::Overlay::CuePoints
                            no_settings=true
                        />
                        <div class="annotation-tree">
                            {items.into_iter().map(|(pos, time_str, label)| {
                                let state2 = state;
                                view! {
                                    <div
                                        class="annotation-tree-item wav-marker-item"
                                        title=format!("Sample {}", pos)
                                        on:click=move |_| {
                                            let sr = state2.library.files().with_untracked(|files| {
                                                state2.library.current_index().get_untracked()
                                                    .and_then(|i| files.get(i))
                                                    .map(|f| f.audio.sample_rate)
                                                    .unwrap_or(1)
                                            });
                                            let time = pos as f64 / sr as f64;
                                            // 1) Remember this as the "play from here" position
                                            //    so the play button picks up from the marker
                                            //    instead of the previous scroll position.
                                            state2.playback.from_here_time().set(time);
                                            // 2) Update the visual playhead.
                                            state2.playback.playhead_time().set(time);
                                            // 3) Scroll viewport to center on the marker.
                                            jump_to_time(state2, time);
                                            // 4) If playback is active, restart from here so
                                            //    the audio actually jumps.
                                            if state2.playback.is_playing().get_untracked() {
                                                crate::audio::playback::play_from_time(&state2, time);
                                            }
                                        }
                                    >
                                        <span class="annotation-icon">{"\u{25C6} "}</span>
                                        <span class="annotation-label">{label}</span>
                                        <span class="annotation-time">{time_str}</span>
                                    </div>
                                }
                            }).collect::<Vec<_>>()}
                        </div>
                        <div class="setting-row annotation-group-actions">
                            <button class="sidebar-btn annotation-toolbar-btn cue-copy-btn"
                                title=tip
                                on:click=move |_| copy_cues_as_markers(state)
                            >"Copy as markers"</button>
                        </div>
                    </div>
                }.into_any()
            } else {
                view! { <div></div> }.into_any()
            }
        }}
    }
}

/// Copy the current file's cue points or chapters into its annotations as
/// markers, with their labels. A cue point that already has a marker at the
/// same sample with the same label is skipped, so a second press adds only
/// what is missing. Undo takes the whole copy back.
fn copy_cues_as_markers(state: AppState) {
    let Some(idx) = state.library.current_index().get_untracked() else {
        return;
    };
    let Some(file_id) = state.file_id_at(idx) else {
        return;
    };
    let found = state.library.files().with_untracked(|files| {
        files.get(idx).map(|f| {
            let sr = f.audio.sample_rate.max(1) as f64;
            let cues: Vec<(f64, Option<String>)> = f
                .wav_markers
                .iter()
                .map(|m| (m.position as f64 / sr, m.label.clone()))
                .collect();
            let id = f.identity.clone().unwrap_or_else(|| {
                crate::file_identity::identity_layer1(&f.name, f.audio.metadata.file_size as u64)
            });
            let set = AnnotationSet::new_with_metadata(
                id,
                &f.audio,
                f.cached_peak_db,
                f.cached_full_peak_db,
            );
            let chapters = f.audio.metadata.format == crate::types::AudioFormat::M4a;
            (cues, sr, set, chapters)
        })
    });
    let Some((cues, sr, new_set, chapters)) = found else {
        return;
    };
    let half_sample = 0.5 / sr;
    let existing: Vec<(f64, Option<String>)> = state.annotations.store().with_untracked(|s| {
        s.get(file_id)
            .map(|set| {
                set.annotations
                    .iter()
                    .filter_map(|a| match &a.kind {
                        AnnotationKind::Marker(m) => Some((m.time, m.label.clone())),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    let missing: Vec<(f64, Option<String>)> = cues
        .iter()
        .filter(|(t, label)| {
            !existing
                .iter()
                .any(|(et, el)| (et - t).abs() <= half_sample && el == label)
        })
        .cloned()
        .collect();
    let (one, many) = if chapters {
        ("chapter", "chapters")
    } else {
        ("cue point", "cue points")
    };
    let skipped = cues.len() - missing.len();
    if missing.is_empty() {
        state.show_info_toast(if cues.len() == 1 {
            format!("The {one} is already in your annotations")
        } else {
            format!("All {many} are already in your annotations")
        });
        return;
    }
    state.snapshot_annotations();
    let added = missing.len();
    state.annotations.store().update(|store| {
        let set = store.entry_or_insert_with(file_id, || new_set);
        for (time, label) in missing {
            let mut kind = AnnotationKind::Marker(crate::annotations::Marker {
                time,
                label: label.clone(),
                color: None,
            });
            let label_default = label.is_none();
            if label_default {
                let default_label =
                    crate::annotations::generate_default_label(&set.annotations, &kind, None);
                if let AnnotationKind::Marker(ref mut m) = kind {
                    m.label = Some(default_label);
                }
            }
            set.annotations.push(Annotation {
                id: AnnotationId::new(),
                kind,
                created_at: now_iso8601(),
                modified_at: now_iso8601(),
                notes: None,
                parent_id: None,
                sort_order: None,
                tags: Vec::new(),
                label_default: Some(label_default),
                play: None,
                unknown: Default::default(),
            });
        }
    });
    state.annotations.dirty().set(true);
    state.annotations.visible().set(true);
    let copied = if added == 1 {
        format!("Copied 1 {one} as a marker")
    } else {
        format!("Copied {added} {many} as markers")
    };
    state.show_info_toast(if skipped > 0 {
        format!("{copied}. {skipped} were already in your annotations.")
    } else {
        copied
    });
}

/// Get the display label for an annotation.
/// Returns (display_text, stored_label, is_default).
/// is_default is true when the label was auto-generated (render italic).
fn annotation_display(a: &Annotation) -> (String, Option<String>, bool) {
    let is_default = a.label_default.unwrap_or(false);
    match &a.kind {
        AnnotationKind::Region(reg) => {
            let auto_label = match (reg.freq_low, reg.freq_high) {
                (Some(fl), Some(fh)) => format!(
                    "{}, {:.0}–{:.0} kHz",
                    crate::format_time::format_time_range(reg.time_start, reg.time_end, 3),
                    fl / 1000.0,
                    fh / 1000.0
                ),
                _ => crate::format_time::format_time_range(reg.time_start, reg.time_end, 3),
            };
            let (display, italic) = match &reg.label {
                Some(l) => (l.clone(), is_default),
                None => (auto_label, true),
            };
            (display, reg.label.clone(), italic)
        }
        AnnotationKind::Marker(m) => {
            let auto_label = crate::format_time::format_time_display(m.time, 3);
            let (display, italic) = match &m.label {
                Some(l) => (l.clone(), is_default),
                None => (auto_label, true),
            };
            (display, m.label.clone(), italic)
        }
        AnnotationKind::Group(g) => {
            let (display, italic) = match &g.label {
                Some(l) => (l.clone(), is_default),
                None => ("Group".to_string(), true),
            };
            (display, g.label.clone(), italic)
        }
        AnnotationKind::Measurement(m) => {
            let auto_label = crate::format_time::format_time_range(m.start_time, m.end_time, 3);
            let (display, italic) = match &m.label {
                Some(l) => (l.clone(), is_default),
                None => (auto_label, true),
            };
            (display, m.label.clone(), italic)
        }
    }
}

/// Icon prefix for annotation kind.
fn annotation_icon(kind: &AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Region(r) if r.freq_low.is_some() => "\u{25AD} ", // rectangle (region)
        AnnotationKind::Region(_) => "\u{2500} ", // horizontal line (segment)
        AnnotationKind::Marker(_) => "\u{25C6} ", // diamond
        AnnotationKind::Group(_) => "",           // handled by collapse toggle
        AnnotationKind::Measurement(_) => "\u{21D4} ", // double arrow
    }
}

/// One group of the annotation list: its heading and its tree. Dropping on
/// it moves the dragged annotation as anywhere else in the list.
fn annotation_group(
    state: AppState,
    heading: String,
    class: &'static str,
    nodes: Vec<AnnotationNode>,
    sub_groups: Vec<(String, String, Vec<AnnotationNode>)>,
) -> impl IntoView {
    let tree = move |nodes: Vec<AnnotationNode>| {
        view! {
            <div class="annotation-tree"
                on:dragover=move |ev: web_sys::DragEvent| {
                    ev.prevent_default();
                }
                on:drop=move |_ev: web_sys::DragEvent| {
                    perform_drop(state);
                }
            >
                {render_tree_nodes(nodes, state)}
            </div>
        }
    };
    view! {
        <div class=format!("setting-group annotation-origin-group {class}")>
            <div class="setting-group-title">{heading}</div>
            {(!nodes.is_empty()).then(|| tree(nodes))}
            // A program's annotations: its name and their part, the record of
            // how they were made, then the list.
            {sub_groups.into_iter().map(|(name, id, nodes)| view! {
                <KeptSetTitle name=name id=id.clone() />
                <KeptSet id=id />
                {tree(nodes)}
            }).collect::<Vec<_>>()}
        </div>
    }
}

#[component]
fn AnnotationsList() -> impl IntoView {
    let state = expect_context::<AppState>();

    let annotation_tree = move || {
        let id = state.current_file_id_tracked()?;
        let store = state.annotations.store().get();
        let set = store.get(id)?;
        if set.annotations.is_empty() {
            return None;
        }
        Some(build_annotation_tree(&set.annotations))
    };

    let on_group = move |_: web_sys::MouseEvent| {
        group_selected(state);
    };

    let on_ungroup = move |_: web_sys::MouseEvent| {
        ungroup_selected(state);
    };

    let has_annotations = move || {
        let id = state.current_file_id_tracked()?;
        let store = state.annotations.store().get();
        let set = store.get(id)?;
        if set.annotations.is_empty() {
            None
        } else {
            Some(true)
        }
    };

    let selected_is_group = move || {
        let sel_id = state.selected_annotation_id()?;
        let id = state.current_file_id_tracked()?;
        let store = state.annotations.store().get();
        let set = store.get(id)?;
        set.annotations
            .iter()
            .find(|a| a.id == sel_id)
            .filter(|a| matches!(a.kind, AnnotationKind::Group(_)))
            .map(|_| true)
    };

    // The switch and where the annotations are saved, over every group: all
    // of them are drawn by the one switch and saved in the same place.
    let header = move || {
        has_annotations().map(|_| {
            view! {
                <div class="setting-group annotations-head">
                    <crate::components::overlay_row::OverlayRow
                        overlay=crate::overlays::Overlay::Annotations
                        no_settings=true
                    />
                    <crate::components::annotation_storage::AnnotationStorage />
                    <crate::components::merge_notice::MergeNoticeView />
                </div>
            }
        })
    };

    let groups = move || annotation_tree().map(split_by_origin);

    view! {
        {header}
        {move || {
            groups().and_then(|(yours, _, _)| (!yours.is_empty()).then(|| {
                annotation_group(state, "Your annotations".to_string(), "origin-yours", yours, Vec::new())
            }))
        }}
        {move || {
            groups().and_then(|(_, imported, _)| (!imported.is_empty()).then(|| {
                annotation_group(state, "Xeno-canto annotations".to_string(), "origin-imported", imported, Vec::new())
            }))
        }}
        {move || {
            groups().and_then(|(_, _, generated)| (!generated.is_empty()).then(|| {
                let subs = generated
                    .into_iter()
                    .map(|(value, nodes)| {
                        (crate::components::merge_notice::run_name(&format!("auto={value}")), value, nodes)
                    })
                    .collect();
                annotation_group(state, "Automatic annotations".to_string(), "origin-generated", Vec::new(), subs)
            }))
        }}
        {move || has_annotations().map(|_| view! {
            <div class="setting-row" style="gap: 2px; padding: 2px 8px; justify-content: flex-end;">
                <OffButton class="sidebar-btn annotation-toolbar-btn"
                    title="Put the selected annotations in a new group"
                    on_press=Callback::new(on_group)
                    off=Signal::derive(move || {
                        let none = state.annotations.selected_ids().with(|ids| ids.is_empty());
                        none.then_some(Off::NoAnnotationPicked)
                    })
                >"Group"</OffButton>
                <OffButton class="sidebar-btn annotation-toolbar-btn"
                    title="Remove the selected group and keep its annotations"
                    on_press=Callback::new(on_ungroup)
                    off=Signal::derive(move || {
                        selected_is_group().is_none().then_some(Off::NoGroupPicked)
                    })
                >"Ungroup"</OffButton>
            </div>
        })}
        // After Group and Ungroup, which act on the annotations above: cue
        // points are not annotations until copied.
        <WavMarkersList />
        <super::export_section::AnnotationFilesSection
            on_export_batm=Callback::new(move |()| export_annotations(state))
            on_save_sidecar=Callback::new(move |()| {
                if let Some(idx) = state.library.current_index().get_untracked() {
                    crate::opfs::save_sidecar_explicit(state, idx);
                }
            })
            on_import_batm=Callback::new(move |()| import_annotations(state))
        />
    }
}

fn render_tree_nodes(nodes: Vec<AnnotationNode>, state: AppState) -> impl IntoView {
    nodes.into_iter().map(move |node| {
        let id = node.annotation.id.clone();
        let (display, existing_label, label_is_default) = annotation_display(&node.annotation);
        let icon = annotation_icon(&node.annotation.kind);
        let is_group = matches!(node.annotation.kind, AnnotationKind::Group(_));
        let is_collapsed = match &node.annotation.kind {
            AnnotationKind::Group(g) => g.collapsed.unwrap_or(false),
            _ => false,
        };
        let existing_tags = node.annotation.tags.clone();
        let depth = node.depth;
        let children = node.children;

        let is_region = matches!(node.annotation.kind, AnnotationKind::Region(_));
        let initial_locked = match &node.annotation.kind {
            AnnotationKind::Region(r) => r.is_locked(),
            _ => false,
        };
        let locked_signal = RwSignal::new(initial_locked);

        let id_click = id.clone();
        let id_delete = id.clone();
        let id_edit = id.clone();
        let id_tags = id.clone();
        let id_lock = id.clone();
        let id_drag = id.clone();
        let id_dragover = id.clone();
        let id_dragover2 = id.clone();

        let editing = RwSignal::new(false);
        // Start the input blank when the current label is auto-generated, so hitting
        // Enter keeps it as a default (with a freshly generated number). If the user
        // starts typing, their input becomes the user-authored label.
        let initial_edit = if label_is_default { String::new() } else { existing_label.unwrap_or_default() };
        let edit_value = RwSignal::new(initial_edit);
        let tags_value = RwSignal::new(oversample_core::annotation_tags::display_all(&existing_tags));
        let tags_error = RwSignal::new(None::<String>);

        let indent_px = depth * 16;

        // Tags displayed as pills (non-editing mode)
        let tags_display = existing_tags.clone();

        view! {
            <div
                class="annotation-tree-item"
                class:annotation-selected=move || state.annotations.selected_ids().get().contains(&id_click)
                class:annotation-drop-target=move || {
                    state.annotations.drop_target().get().as_ref().map(|(tid, _)| tid.as_str()) == Some(id_dragover.as_str())
                }
                class:annotation-group-item=is_group
                style:padding-left=format!("{}px", 8 + indent_px)
                draggable="true"
                on:click=move |ev: web_sys::MouseEvent| {
                    let click_id = id.clone();
                    let ctrl = ev.ctrl_key() || ev.meta_key();
                    let shift = ev.shift_key();

                    if is_group && !ctrl && !shift {
                        toggle_group_collapsed(state, &click_id);
                    }

                    if ctrl {
                        // Toggle this annotation in/out of selection
                        state.annotations.selected_ids().update(|ids| {
                            if let Some(pos) = ids.iter().position(|x| x == &click_id) {
                                ids.remove(pos);
                            } else {
                                ids.push(click_id.clone());
                            }
                        });
                    } else if shift {
                        // Range select from last-clicked to this one
                        if let Some(anchor) = state.annotations.last_clicked_id().get_untracked() {
                            if let Some(id) = state.current_file_id() {
                                let store = state.annotations.store().get_untracked();
                                if let Some(set) = store.get(id) {
                                    let flat_ids: Vec<AnnotationId> = set.annotations.iter().map(|a| a.id.clone()).collect();
                                    let anchor_pos = flat_ids.iter().position(|x| x == &anchor);
                                    let click_pos = flat_ids.iter().position(|x| x == &click_id);
                                    if let (Some(a), Some(b)) = (anchor_pos, click_pos) {
                                        let lo = a.min(b);
                                        let hi = a.max(b);
                                        let range_ids: Vec<AnnotationId> = flat_ids[lo..=hi].to_vec();
                                        if ev.ctrl_key() || ev.meta_key() {
                                            // Add range to existing selection
                                            state.annotations.selected_ids().update(|ids| {
                                                for rid in &range_ids {
                                                    if !ids.contains(rid) {
                                                        ids.push(rid.clone());
                                                    }
                                                }
                                            });
                                        } else {
                                            state.annotations.selected_ids().set(range_ids);
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        // Plain click: select only this one
                        state.annotations.selected_ids().set(vec![click_id.clone()]);
                    }

                    state.annotations.last_clicked_id().set(Some(click_id.clone()));

                    // Restore selection for last-clicked non-group annotation
                    if !is_group {
                        restore_selection(state, &click_id);
                    }
                }
                on:dragstart=move |ev: web_sys::DragEvent| {
                    state.annotations.dragging_id().set(Some(id_drag.clone()));
                    if let Some(dt) = ev.data_transfer() {
                        let _ = dt.set_data("text/plain", id_drag.as_str());
                        dt.set_effect_allowed("move");
                    }
                }
                on:dragover=move |ev: web_sys::DragEvent| {
                    ev.prevent_default();
                    if let Some(dt) = ev.data_transfer() {
                        dt.set_drop_effect("move");
                    }
                    // Determine drop position based on mouse Y within element
                    let target: web_sys::HtmlElement = ev.current_target().unwrap().unchecked_into();
                    let rect = target.get_bounding_client_rect();
                    let y = ev.client_y() as f64 - rect.top();
                    let h = rect.height();
                    let position = if is_group && y > h * 0.25 && y < h * 0.75 {
                        DropPosition::Inside
                    } else if y < h * 0.5 {
                        DropPosition::Before
                    } else {
                        DropPosition::After
                    };
                    state.annotations.drop_target().set(Some((id_dragover2.clone(), position)));
                }
                on:dragleave=move |_: web_sys::DragEvent| {
                    // Only clear if we're leaving the tree item
                    state.annotations.drop_target().set(None);
                }
                on:drop=move |ev: web_sys::DragEvent| {
                    ev.prevent_default();
                    ev.stop_propagation();
                    perform_drop(state);
                }
            >
                {if is_group {
                    let collapse_char = if is_collapsed { "\u{25B6}" } else { "\u{25BC}" };
                    view! { <span class="annotation-collapse-toggle">{collapse_char}" "</span> }.into_any()
                } else {
                    view! { <span class="annotation-icon">{icon}</span> }.into_any()
                }}
                {move || {
                    if editing.try_get().unwrap_or(false) {
                        let id_save = id_edit.clone();
                        let id_save2 = id_edit.clone();
                        let id_tags_save = id_tags.clone();
                        let id_tags_save2 = id_tags.clone();
                        let input_ref = NodeRef::<leptos::html::Input>::new();
                        Effect::new(move |_| {
                            if let Some(el) = input_ref.get() {
                                let _ = el.focus();
                            }
                        });
                        // Saves the label and tags. Returns false (and keeps the
                        // editor open) when the tags can't be read.
                        let save_all = move |id_l: &AnnotationId, id_t: &AnnotationId| -> bool {
                            let val = match edit_value.try_get_untracked() {
                                Some(v) => v,
                                None => return true,
                            };
                            let label = sanitize_label(&val);
                            update_annotation_label(state, id_l, label);
                            let tags_str = match tags_value.try_get_untracked() {
                                Some(v) => v,
                                None => return true,
                            };
                            match oversample_core::annotation_tags::parse_tag_input(&tags_str) {
                                Ok(tags) => {
                                    let _ = tags_error.try_set(None);
                                    update_annotation_tags(
                                        state,
                                        id_t,
                                        oversample_core::annotation_tags::to_stored(&tags),
                                    );
                                    true
                                }
                                Err(e) => {
                                    let _ = tags_error.try_set(Some(e.to_string()));
                                    false
                                }
                            }
                        };
                        let id_l_enter = id_save.clone();
                        let id_t_enter = id_tags_save.clone();
                        let id_l_blur = id_save2.clone();
                        let id_t_blur = id_tags_save2.clone();
                        let id_l_focusout = id_save.clone();
                        let id_t_focusout = id_tags_save.clone();
                        view! {
                            <div class="annotation-edit-fields"
                                on:click=move |e| { e.stop_propagation(); }
                                on:focusout=move |ev: web_sys::FocusEvent| {
                                    // Save when focus leaves the editing area entirely
                                    let target = ev.current_target().unwrap();
                                    let related = ev.related_target();
                                    let container: web_sys::HtmlElement = target.unchecked_into();
                                    let still_inside = related.map(|r| {
                                        let node: web_sys::Node = r.unchecked_into();
                                        container.contains(Some(&node))
                                    }).unwrap_or(false);
                                    if !still_inside && save_all(&id_l_focusout, &id_t_focusout) {
                                        let _ = editing.try_set(false);
                                    }
                                }
                            >
                                <input
                                    class="annotation-label-input"
                                    type="text"
                                    prop:value=move || edit_value.try_get().unwrap_or_default()
                                    placeholder="Label..."
                                    node_ref=input_ref
                                    on:input=move |ev| {
                                        let _ = edit_value.try_set(leptos::prelude::event_target_value(&ev));
                                    }
                                    on:keydown=move |ev| {
                                        if ev.key() == "Enter" {
                                            if save_all(&id_l_enter, &id_t_enter) {
                                                let _ = editing.try_set(false);
                                            }
                                        } else if ev.key() == "Escape" {
                                            let _ = editing.try_set(false);
                                        }
                                    }
                                />
                                <input
                                    class="annotation-label-input annotation-tags-input"
                                    type="text"
                                    prop:value=move || tags_value.try_get().unwrap_or_default()
                                    placeholder="#call #species=Myotis_daubentonii"
                                    title="Start each tag with #, for example #call.\nAdd a value with =: #species=Myotis_daubentonii (use _ for spaces in species names).\nPut a value with spaces in double quotes: #note=\"near the pond\"."
                                    on:input=move |ev| {
                                        let _ = tags_value.try_set(leptos::prelude::event_target_value(&ev));
                                    }
                                    on:keydown=move |ev| {
                                        if ev.key() == "Enter" {
                                            if save_all(&id_l_blur, &id_t_blur) {
                                                let _ = editing.try_set(false);
                                            }
                                        } else if ev.key() == "Escape" {
                                            let _ = editing.try_set(false);
                                        }
                                    }
                                />
                                {move || tags_error.try_get().flatten().map(|msg| view! {
                                    <div class="annotation-tags-error">{msg}</div>
                                })}
                            </div>
                        }.into_any()
                    } else {
                        let tags_pills = tags_display.clone();
                        let label_class = if label_is_default { "annotation-label default" } else { "annotation-label" };
                        // Both can be cut off in a narrow sidebar.
                        let tags: Vec<String> = (tags_pills.iter())
                            .map(|t| oversample_core::annotation_tags::Tag::from_stored(t).display())
                            .collect();
                        let title = match tags.is_empty() {
                            true => display.clone(),
                            false => format!("{display}\n{}", tags.join(" ")),
                        };
                        view! {
                            <span class=label_class title=title>
                                {display.clone()}
                                {if !tags_pills.is_empty() {
                                    view! {
                                        <span class="annotation-tags">
                                            {tags_pills.into_iter().map(|tag| {
                                                let tag_click = tag.clone();
                                                let tag_title = tag.clone();
                                                let tag_display = oversample_core::annotation_tags::Tag::from_stored(&tag).display();
                                                view! {
                                                    <span class="annotation-tag"
                                                        title=format!("Select all with {}", oversample_core::annotation_tags::Tag::from_stored(&tag_title).display())
                                                        on:click=move |ev: web_sys::MouseEvent| {
                                                            ev.stop_propagation();
                                                            let target_tag = tag_click.clone();
                                                            if let Some(id) = state.current_file_id() {
                                                                let store = state.annotations.store().get_untracked();
                                                                if let Some(set) = store.get(id) {
                                                                    let matching: Vec<AnnotationId> = set.annotations.iter()
                                                                        .filter(|a| a.tags.contains(&target_tag))
                                                                        .map(|a| a.id.clone())
                                                                        .collect();
                                                                    state.annotations.selected_ids().set(matching);
                                                                }
                                                            }
                                                        }
                                                    >{tag_display}</span>
                                                }
                                            }).collect_view()}
                                        </span>
                                    }.into_any()
                                } else {
                                    view! { <span></span> }.into_any()
                                }}
                            </span>
                        }.into_any()
                    }
                }}
                <button class="annotation-edit"
                    title="Edit label & tags"
                    on:click=move |e| {
                        e.stop_propagation();
                        let _ = editing.try_set(true);
                    }
                >"\u{270E}"</button>
                {if is_region {
                    view! {
                        <button
                            class=move || if locked_signal.get() { "annotation-lock locked" } else { "annotation-lock unlocked" }
                            title=move || if locked_signal.get() { "Unlock (allow resize)" } else { "Lock (prevent resize)" }
                            on:click=move |e| {
                                e.stop_propagation();
                                let new_locked = !locked_signal.get_untracked();
                                locked_signal.set(new_locked);
                                toggle_annotation_lock(state, &id_lock, new_locked);
                            }
                        >
                            {move || if locked_signal.get() { "\u{1F512}" } else { "\u{1F513}" }}
                        </button>
                    }.into_any()
                } else {
                    view! { <span></span> }.into_any()
                }}
                <button class="annotation-delete"
                    title="Delete"
                    aria-label="Delete"
                    on:click=move |e| {
                        e.stop_propagation();
                        delete_annotation(state, &id_delete);
                    }
                >"\u{00d7}"</button>
            </div>
            // Groups can be collapsed. A region can hold child annotations
            // too (a call train holds its calls); those are always shown.
            {if !is_collapsed && !children.is_empty() {
                view! { <div class="annotation-group-children">{render_tree_nodes(children, state)}</div> }.into_any()
            } else {
                view! { <span></span> }.into_any()
            }}
        }
    }).collect_view()
}

// --- Helper functions ---

fn restore_selection(state: AppState, annotation_id: &AnnotationId) {
    let id = match state.current_file_id() {
        Some(i) => i,
        None => return,
    };
    let store = state.annotations.store().get_untracked();
    let set = match store.get(id) {
        Some(s) => s,
        None => return,
    };
    for a in &set.annotations {
        if &a.id == annotation_id {
            let jump_time = match &a.kind {
                AnnotationKind::Region(reg) => {
                    state
                        .interaction
                        .selection()
                        .set(Some(crate::state::Selection {
                            time_start: reg.time_start,
                            time_end: reg.time_end,
                            freq_low: reg.freq_low,
                            freq_high: reg.freq_high,
                        }));
                    Some((reg.time_start + reg.time_end) / 2.0)
                }
                AnnotationKind::Marker(m) => Some(m.time),
                AnnotationKind::Measurement(m) => Some((m.start_time + m.end_time) / 2.0),
                _ => None,
            };
            if let Some(t) = jump_time {
                jump_to_time(state, t);
            }
            return;
        }
    }
}

/// Push nav history, then scroll so that `time` is centered in the spectrogram view.
fn jump_to_time(state: AppState, time: f64) {
    state.push_nav();
    state.suspend_follow();

    let files = state.library.files().get_untracked();
    let idx = state.library.current_index().get_untracked();
    if let Some(file) = idx.and_then(|i| files.get(i)) {
        let zoom = state.view.zoom_level().get_untracked();
        let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
        let half_visible = (canvas_w / zoom) * file.spectrogram.time_resolution / 2.0;
        let visible = half_visible * 2.0;
        let max_scroll = (file.audio.duration_secs - visible).max(0.0);
        let centered = (time - half_visible).clamp(0.0, max_scroll);
        state.view.scroll_offset().set(centered);
    }
}

pub(crate) fn toggle_annotation_lock(state: AppState, annotation_id: &AnnotationId, locked: bool) {
    let id = match state.current_file_id() {
        Some(i) => i,
        None => return,
    };
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(id) {
            if let Some(ann) = set.annotations.iter_mut().find(|a| &a.id == annotation_id) {
                if let AnnotationKind::Region(ref mut r) = ann.kind {
                    r.locked = if locked { Some(true) } else { None };
                    ann.modified_at = js_sys::Date::new_0()
                        .to_iso_string()
                        .as_string()
                        .unwrap_or_default();
                }
            }
        }
    });
    state.annotations.dirty().set(true);
}

pub(crate) fn delete_annotation(state: AppState, annotation_id: &AnnotationId) {
    let id = match state.current_file_id() {
        Some(i) => i,
        None => return,
    };
    state.snapshot_annotations();
    // Also delete all descendants
    let descendants = {
        let store = state.annotations.store().get_untracked();
        let set = match store.get(id) {
            Some(s) => s,
            None => return,
        };
        collect_descendants(&set.annotations, annotation_id)
    };
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(id) {
            set.annotations
                .retain(|a| &a.id != annotation_id && !descendants.contains(&a.id));
        }
    });
    let was_selected = state
        .annotations
        .selected_ids()
        .get_untracked()
        .iter()
        .any(|x| x == annotation_id);
    if was_selected {
        state
            .annotations
            .selected_ids()
            .update(|ids| ids.retain(|x| x != annotation_id));
    }
    state.annotations.dirty().set(true);
}

pub(crate) fn update_annotation_label(
    state: AppState,
    annotation_id: &AnnotationId,
    label: Option<String>,
) {
    let id = match state.current_file_id() {
        Some(i) => i,
        None => return,
    };
    state.snapshot_annotations();
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(id) {
            // If user cleared the label, regenerate a default ("Region 4" etc.)
            // and mark it so the UI renders it in italic.
            let (new_label, is_default) = if label.is_none() {
                let kind = match set.annotations.iter().find(|a| &a.id == annotation_id) {
                    Some(a) => a.kind.clone(),
                    None => return,
                };
                let default_label = crate::annotations::generate_default_label(
                    &set.annotations,
                    &kind,
                    Some(annotation_id.as_str()),
                );
                (Some(default_label), true)
            } else {
                (label, false)
            };
            if let Some(a) = set.annotations.iter_mut().find(|a| &a.id == annotation_id) {
                match a.kind {
                    AnnotationKind::Region(ref mut reg) => {
                        reg.label = new_label;
                    }
                    AnnotationKind::Marker(ref mut m) => {
                        m.label = new_label;
                    }
                    AnnotationKind::Group(ref mut g) => {
                        g.label = new_label;
                    }
                    AnnotationKind::Measurement(ref mut m) => {
                        m.label = new_label;
                    }
                }
                a.label_default = if is_default { Some(true) } else { None };
                a.modified_at = now_iso8601();
            }
        }
    });
    state.annotations.dirty().set(true);
}

/// A label as typed, with line breaks and other control characters removed.
/// None when nothing is left.
pub(crate) fn sanitize_label(text: &str) -> Option<String> {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(crate) fn update_annotation_tags(
    state: AppState,
    annotation_id: &AnnotationId,
    tags: Vec<String>,
) {
    let id = match state.current_file_id() {
        Some(i) => i,
        None => return,
    };
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(id) {
            if let Some(a) = set.annotations.iter_mut().find(|a| &a.id == annotation_id) {
                a.tags = tags;
                a.modified_at = now_iso8601();
            }
        }
    });
    state.annotations.dirty().set(true);
}

fn toggle_group_collapsed(state: AppState, annotation_id: &AnnotationId) {
    let id = match state.current_file_id() {
        Some(i) => i,
        None => return,
    };
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(id) {
            if let Some(a) = set.annotations.iter_mut().find(|a| &a.id == annotation_id) {
                if let AnnotationKind::Group(ref mut g) = a.kind {
                    let cur = g.collapsed.unwrap_or(false);
                    g.collapsed = Some(!cur);
                }
            }
        }
    });
    state.annotations.dirty().set(true);
}

fn group_selected(state: AppState) {
    let sel_ids = state.annotations.selected_ids().get_untracked();
    if sel_ids.is_empty() {
        return;
    }
    let id = match state.current_file_id() {
        Some(i) => i,
        None => return,
    };

    state.snapshot_annotations();

    // Create a new group and move all selected annotations into it
    let group_id = AnnotationId::new();
    let now = now_iso8601();

    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(id) {
            // Use the first selected annotation's parent and sort_order for the group
            let (parent, order) = set
                .annotations
                .iter()
                .find(|a| sel_ids.contains(&a.id))
                .map(|a| (a.parent_id.clone(), a.sort_order))
                .unwrap_or((None, None));

            // Create group at the same level as the first selected item
            let kind = AnnotationKind::Group(Group {
                label: Some(crate::annotations::generate_default_label(
                    &set.annotations,
                    &AnnotationKind::Group(Group {
                        label: None,
                        color: None,
                        collapsed: None,
                    }),
                    None,
                )),
                color: None,
                collapsed: Some(false),
            });
            let group = Annotation {
                id: group_id.clone(),
                kind,
                created_at: now.clone(),
                modified_at: now,
                notes: None,
                parent_id: parent,
                sort_order: order,
                tags: Vec::new(),
                label_default: Some(true),
                play: None,
                unknown: Default::default(),
            };
            set.annotations.push(group);

            // Move all selected annotations into the group
            for (i, a) in set.annotations.iter_mut().enumerate() {
                if sel_ids.contains(&a.id) {
                    a.parent_id = Some(group_id.clone());
                    a.sort_order = Some(i as f64);
                }
            }

            // Renumber siblings at the old level
            let parent_key = set
                .annotations
                .iter()
                .find(|a| a.id == group_id)
                .and_then(|a| a.parent_id.clone());
            renumber_children(&mut set.annotations, parent_key.as_ref());
        }
    });
    state.annotations.selected_ids().set(vec![group_id]);
    state.annotations.dirty().set(true);
    state.annotations.visible().set(true);
}

fn ungroup_selected(state: AppState) {
    let group_id = match state.selected_annotation_id() {
        Some(id) => id,
        None => return,
    };
    let id = match state.current_file_id() {
        Some(i) => i,
        None => return,
    };

    state.snapshot_annotations();
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(id) {
            // Verify it's a group
            let group_parent = match set.annotations.iter().find(|a| a.id == group_id) {
                Some(a) if matches!(a.kind, AnnotationKind::Group(_)) => a.parent_id.clone(),
                _ => return,
            };

            // Move all direct children to the group's parent level
            for a in set.annotations.iter_mut() {
                if a.parent_id.as_ref() == Some(&group_id) {
                    a.parent_id = group_parent.clone();
                }
            }

            // Remove the group itself
            set.annotations.retain(|a| a.id != group_id);

            // Renumber at the parent level
            renumber_children(&mut set.annotations, group_parent.as_ref());
        }
    });
    state.annotations.selected_ids().set(Vec::new());
    state.annotations.dirty().set(true);
}

fn perform_drop(state: AppState) {
    let dragged_id = match state.annotations.dragging_id().get_untracked() {
        Some(id) => id,
        None => return,
    };
    let (target_id, position) = match state.annotations.drop_target().get_untracked() {
        Some(t) => t,
        None => {
            state.annotations.dragging_id().set(None);
            return;
        }
    };

    // Clear drag state
    state.annotations.dragging_id().set(None);
    state.annotations.drop_target().set(None);

    if dragged_id == target_id {
        return;
    }

    let id = match state.current_file_id() {
        Some(i) => i,
        None => return,
    };

    state.snapshot_annotations();
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(id) {
            // Don't allow dropping into own descendants
            let descendants = collect_descendants(&set.annotations, &dragged_id);
            if descendants.contains(&target_id) {
                return;
            }

            // Find target's parent and sort_order
            let target_info = set.annotations.iter().find(|a| a.id == target_id).map(|a| {
                (
                    a.parent_id.clone(),
                    a.sort_order.unwrap_or(0.0),
                    matches!(a.kind, AnnotationKind::Group(_)),
                )
            });
            let (target_parent, target_order, target_is_group) = match target_info {
                Some(info) => info,
                None => return,
            };

            match position {
                DropPosition::Inside if target_is_group => {
                    // Drop inside a group
                    if let Some(a) = set.annotations.iter_mut().find(|a| a.id == dragged_id) {
                        a.parent_id = Some(target_id.clone());
                        a.sort_order = Some(f64::MAX); // append to end
                    }
                    renumber_children(&mut set.annotations, Some(&target_id));
                }
                DropPosition::Before => {
                    if let Some(a) = set.annotations.iter_mut().find(|a| a.id == dragged_id) {
                        a.parent_id = target_parent.clone();
                        a.sort_order = Some(target_order - 0.5);
                    }
                    renumber_children(&mut set.annotations, target_parent.as_ref());
                }
                _ => {
                    if let Some(a) = set.annotations.iter_mut().find(|a| a.id == dragged_id) {
                        a.parent_id = target_parent.clone();
                        a.sort_order = Some(target_order + 0.5);
                    }
                    renumber_children(&mut set.annotations, target_parent.as_ref());
                }
            }
        }
    });
    state.annotations.dirty().set(true);
}

fn export_annotations(state: AppState) {
    let id = match state.current_file_id() {
        Some(i) => i,
        None => {
            state.show_error_toast("No file selected");
            return;
        }
    };
    let Some(set) = state
        .annotations
        .store()
        .with_untracked(|store| store.get(id).cloned())
    else {
        state.show_error_toast("No annotations to export");
        return;
    };
    // Like autosave, the exported file uses the file's own seconds and Hz.
    let set = match state.file_idx_for_id(id) {
        Some(idx) => {
            let mut set = crate::te_correction::to_file_units_at(state, idx, set);
            crate::opfs::sync_source_from_file(state, idx, &mut set);
            crate::opfs::sync_peaks_from_file(state, idx, &mut set);
            crate::te_correction::sync_saved_from_file(state, idx, &mut set);
            set
        }
        None => set,
    };
    let mut set = set;
    set.generated.prune(&set.annotations);

    let yaml = match yaml_serde::to_string(&set) {
        Ok(y) => y,
        Err(e) => {
            state.show_error_toast(format!("Serialize error: {e}"));
            return;
        }
    };

    let filename = format!("{}.batm", set.file_identity.filename);

    if state.is_tauri {
        // Tauri: export via IPC command to app data exports directory
        wasm_bindgen_futures::spawn_local(async move {
            #[derive(serde::Serialize)]
            struct ExportArgs<'a> {
                filename: &'a str,
                yaml: &'a str,
            }
            let args = ExportArgs {
                filename: &filename,
                yaml: &yaml,
            };
            match crate::tauri_bridge::tauri_invoke_typed_args::<_, String>(
                "export_annotations_file",
                &args,
            )
            .await
            {
                Ok(path_str) => {
                    if !path_str.is_empty() {
                        state.show_info_toast(format!("Exported to {path_str}"));
                    }
                    // empty = user cancelled, no toast needed
                }
                Err(e) => state.show_error_toast(format!("Export failed: {e}")),
            }
        });
    } else {
        // Browser: download via blob URL
        let arr = js_sys::Array::of1(&wasm_bindgen::JsValue::from_str(&yaml));
        let Ok(blob) = web_sys::Blob::new_with_str_sequence(&arr) else {
            return;
        };
        let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
            return;
        };

        let doc = web_sys::window().unwrap().document().unwrap();
        let a: web_sys::HtmlAnchorElement = doc.create_element("a").unwrap().unchecked_into();
        a.set_href(&url);
        a.set_download(&filename);
        a.click();
        let _ = web_sys::Url::revoke_object_url(&url);

        state.show_info_toast("Annotations exported");
    }
}

/// Add the annotations of an Annota-JSON file (Xeno-canto's format) to the
/// open recording.
fn import_annota_json(state: AppState, text: &str) {
    let set: oversample_ipc::annota::AnnotaSet = match serde_json::from_str(text) {
        Ok(s) => s,
        Err(e) => {
            state.show_error_toast(format!("Not an Annota-JSON file: {e}"));
            return;
        }
    };
    let Some(file_id) = state.current_file_id() else {
        state.show_error_toast("Open a recording first");
        return;
    };
    let Some(file_idx) = state.file_idx_for_id(file_id) else {
        return;
    };
    let (name, metadata) = state.library.files().with_untracked(|files| {
        files
            .get(file_idx)
            .map(|f| {
                let fields = f.site_metadata.as_ref().map(|m| m.fields.clone());
                (f.name.clone(), fields)
            })
            .unwrap_or_default()
    });
    let open_nr = crate::components::file_sidebar::xc_annotation_export::xc_number_of(
        &name,
        metadata.as_deref(),
    );
    let set_nr = set.annotations.iter().find_map(|a| a.xc_nr.clone());
    // Annota-JSON is in the file's own seconds and Hz, as Xeno-canto holds it.
    let set = crate::te_correction::annota_from_file_units_at(state, file_idx, set);

    let existing: Vec<crate::annotations::Annotation> =
        state.annotations.store().with_untracked(|store| {
            store
                .get(file_id)
                .map(|s| s.annotations.clone())
                .unwrap_or_default()
        });
    let out = crate::annota::import_set(&set, &existing, AnnotationId::new, &now_iso8601());
    let added = out.regions_added();
    if !out.added.is_empty() {
        let new_set = state.library.files().with_untracked(|files| {
            files.get(file_idx).map(|f| {
                let id = f.identity.clone().unwrap_or_else(|| {
                    crate::file_identity::identity_layer1(
                        &f.name,
                        f.audio.metadata.file_size as u64,
                    )
                });
                AnnotationSet::new_with_metadata(
                    id,
                    &f.audio,
                    f.cached_peak_db,
                    f.cached_full_peak_db,
                )
            })
        });
        let Some(new_set) = new_set else { return };
        state.snapshot_annotations();
        state.annotations.store().update(|store| {
            store
                .entry_or_insert_with(file_id, || new_set)
                .annotations
                .extend(out.added);
        });
        state.annotations.dirty().set(true);
    }
    let set_name = set.meta.set_name.clone();
    let from = set_name
        .as_ref()
        .map(|n| format!(" from \"{n}\""))
        .unwrap_or_default();
    let plural = |n: usize| if n == 1 { "annotation" } else { "annotations" };
    let mut msg = if added > 0 {
        format!("Added {added} {}{from}", plural(added))
    } else if out.already_present > 0 {
        let n = out.already_present;
        match &set_name {
            Some(name) => format!(
                "All {n} {} in \"{name}\" are already in this recording",
                plural(n)
            ),
            None => format!("All {n} {} are already in this recording", plural(n)),
        }
    } else {
        "No annotations added".to_string()
    };
    if out.unusable > 0 {
        msg.push_str(&format!(
            ". Skipped {} with no start or end time.",
            out.unusable
        ));
    }
    if let (Some(a), Some(b)) = (&set_nr, &open_nr) {
        if a != b {
            msg = format!(
                "Different recording: the file's annotations are for XC{a}, but XC{b} is open. Added {added} {} anyway.",
                plural(added)
            );
        }
    }
    state.show_info_toast(msg);
}

/// The message after importing a `.batm` file.
fn batm_import_text(annotations: usize, scenes: usize) -> String {
    let scenes = match scenes {
        0 => return "Annotations imported".to_string(),
        1 => "1 scene".to_string(),
        n => format!("{n} scenes"),
    };
    if annotations == 0 {
        format!("{scenes} imported")
    } else {
        format!("Annotations and {scenes} imported")
    }
}

fn import_annotations(state: AppState) {
    let doc = web_sys::window().unwrap().document().unwrap();
    let input: web_sys::HtmlInputElement = doc.create_element("input").unwrap().unchecked_into();
    input.set_type("file");
    let accept = super::open_files::accept_text_files(
        ".batm,.yaml,.yml,.json",
        crate::tauri_bridge::is_android(),
    );
    input.set_attribute("accept", &accept).unwrap();

    let on_change = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
        move |ev: web_sys::Event| {
            let target: web_sys::HtmlInputElement = ev.target().unwrap().unchecked_into();
            let Some(file_list) = target.files() else {
                return;
            };
            let Some(file) = file_list.get(0) else { return };

            let reader = web_sys::FileReader::new().unwrap();
            let reader_clone = reader.clone();
            let on_load = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                move |_: web_sys::Event| {
                    let result = reader_clone.result().unwrap();
                    let text = result.as_string().unwrap_or_default();
                    if text.trim_start().starts_with('{') {
                        import_annota_json(state, &text);
                        return;
                    }
                    match yaml_serde::from_str::<AnnotationSet>(&text) {
                        Ok(imported) => {
                            let Some(id) = state.current_file_id() else {
                                state.show_error_toast("No file selected");
                                return;
                            };
                            // A .batm is in the file's own seconds and Hz.
                            let imported = match state.file_idx_for_id(id) {
                                Some(idx) => {
                                    crate::te_correction::from_file_units_at(state, idx, imported)
                                }
                                None => imported,
                            };
                            state.snapshot_annotations();
                            let annotations = imported.annotations.len();
                            let mut scenes = 0;
                            // The scene to open now: the one the imported file
                            // opens with, unless this recording has its own.
                            let mut open_scene = None;
                            state.annotations.store().update(|store| {
                                if let Some(existing) = store.get_mut(id) {
                                    let scenes_before = existing.scenes.entries.len();
                                    existing.annotations.extend(imported.annotations);
                                    // The records of the imported kept sets come too,
                                    // unless this recording has its own of that set.
                                    existing
                                        .generated
                                        .add_missing(imported.generated, &existing.annotations);
                                    existing.scenes.add_missing(imported.scenes);
                                    if existing.open_with.is_none() {
                                        existing.open_with = imported.open_with;
                                        open_scene = existing.open_with.clone();
                                    }
                                    existing.set_scenes_version();
                                    scenes = existing.scenes.entries.len() - scenes_before;
                                } else {
                                    scenes = imported.scenes.entries.len();
                                    open_scene = imported.open_with.clone();
                                    store.insert(id, imported);
                                }
                            });
                            state.annotations.dirty().set(true);
                            state.show_info_toast(batm_import_text(annotations, scenes));
                            let none_open = state.scenes.open().with_untracked(Option::is_none);
                            if let Some(scene) = open_scene.filter(|_| none_open) {
                                crate::scenes::apply::open(state, &scene);
                            }
                        }
                        Err(e) => {
                            state.show_error_toast(format!("Import error: {e}"));
                        }
                    }
                },
            );
            reader.set_onload(Some(on_load.as_ref().unchecked_ref()));
            on_load.forget();
            reader.read_as_text(&file).unwrap();
        },
    );
    input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    on_change.forget();
    input.click();
}
